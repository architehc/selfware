use super::*;

#[test]
fn test_completer_creation() {
    let completer = SelfwareCompleter::new(
        vec!["file_read".into(), "git_status".into()],
        vec!["/help".into(), "/status".into()],
    );
    assert_eq!(completer.tool_names.len(), 2);
    assert_eq!(completer.commands.len(), 2);
}

#[test]
fn test_command_completions() {
    let completer = SelfwareCompleter::new(
        vec![],
        vec!["/help".into(), "/status".into(), "/memory".into()],
    );

    let suggestions = completer.complete_commands("/he");
    assert!(!suggestions.is_empty());
    assert!(suggestions.iter().any(|s| s.value == "/help"));
}

#[test]
fn test_command_completions_all() {
    let completer = SelfwareCompleter::new(
        vec![],
        vec![
            "/help".into(),
            "/status".into(),
            "/memory".into(),
            "/clear".into(),
        ],
    );

    // Empty prefix should return all commands
    let suggestions = completer.complete_commands("/");
    assert_eq!(suggestions.len(), 4);
}

#[test]
fn test_fuzzy_matching() {
    let completer = SelfwareCompleter::new(
        vec!["file_read".into(), "file_write".into(), "git_status".into()],
        vec![],
    );

    // "fr" should match "file_read" (fuzzy)
    let suggestions = completer.complete_tools("fr");
    assert!(!suggestions.is_empty());
}

#[test]
fn test_fuzzy_matching_order() {
    let completer = SelfwareCompleter::new(
        vec!["file_read".into(), "file_write".into(), "git_status".into()],
        vec![],
    );

    // "file" should have file_read and file_write at top
    let suggestions = completer.complete_tools("file");
    assert!(suggestions.len() >= 2);
    assert!(suggestions[0].value.starts_with("file"));
}

#[test]
fn test_tool_completions_empty() {
    let completer = SelfwareCompleter::new(vec![], vec![]);
    let suggestions = completer.complete_tools("anything");
    assert!(suggestions.is_empty());
}

#[test]
fn test_command_description() {
    let completer = SelfwareCompleter::new(vec![], vec![]);

    assert_eq!(
        completer.command_description("/help"),
        "Show help and available commands"
    );
    assert_eq!(
        completer.command_description("/status"),
        "Show agent status and context usage"
    );
    assert_eq!(
        completer.command_description("/memory"),
        "Show memory hierarchy status"
    );
    // `/clear` clears the CONVERSATION (the REPL handler keeps only the
    // system prompt); "Clear the screen" was wrong (that is Ctrl+L).
    assert_eq!(
        completer.command_description("/clear"),
        "Clear the conversation"
    );
    assert_eq!(
        completer.command_description("/tools"),
        "List available tools"
    );
    assert_eq!(
        completer.command_description("/analyze"),
        "Analyze the current codebase"
    );
    assert_eq!(
        completer.command_description("/review"),
        "Review recent changes"
    );
    assert_eq!(
        completer.command_description("/swarm"),
        "Launch multi-agent swarm"
    );
    assert_eq!(
        completer.command_description("/queue"),
        "Enqueue a message for later processing"
    );
    assert_eq!(completer.command_description("/unknown"), "Command");
}

#[test]
fn test_detect_context_command() {
    let completer = SelfwareCompleter::new(vec![], vec!["/help".into()]);

    // Starting with / should be command context
    let ctx = completer.detect_context("/hel", 4);
    assert!(matches!(ctx, CompletionContext::Command(prefix) if prefix == "/hel"));
}

#[test]
fn test_detect_context_path_after_analyze() {
    let completer = SelfwareCompleter::new(vec![], vec![]);

    // After /analyze, should be path context
    let ctx = completer.detect_context("/analyze ./src", 14);
    assert!(matches!(ctx, CompletionContext::Path(prefix) if prefix == "./src"));
}

#[test]
fn test_detect_context_path_after_review() {
    let completer = SelfwareCompleter::new(vec![], vec![]);

    let ctx = completer.detect_context("/review main.rs", 15);
    assert!(matches!(ctx, CompletionContext::Path(prefix) if prefix == "main.rs"));
}

#[test]
fn test_detect_context_tool() {
    let completer = SelfwareCompleter::new(vec!["file_read".into()], vec![]);

    // Alphanumeric with underscore should be tool context
    let ctx = completer.detect_context("file_re", 7);
    assert!(matches!(ctx, CompletionContext::Tool(prefix) if prefix == "file_re"));
}

#[test]
fn test_detect_context_none() {
    let completer = SelfwareCompleter::new(vec![], vec![]);

    // Empty should be None
    let ctx = completer.detect_context("", 0);
    assert!(matches!(ctx, CompletionContext::None));
}

#[test]
fn test_complete_interface() {
    let mut completer = SelfwareCompleter::new(vec!["file_read".into()], vec!["/help".into()]);

    // Test the Completer trait implementation
    let suggestions = completer.complete("/he", 3);
    assert!(!suggestions.is_empty());
}

#[test]
fn test_complete_empty_line() {
    let mut completer = SelfwareCompleter::new(vec![], vec!["/help".into(), "/status".into()]);

    // Empty line should show commands
    let suggestions = completer.complete("", 0);
    assert!(!suggestions.is_empty());
}

#[test]
fn test_suggestion_has_description() {
    let completer = SelfwareCompleter::new(vec![], vec!["/help".into()]);

    let suggestions = completer.complete_commands("/help");
    assert!(!suggestions.is_empty());
    assert!(suggestions[0].description.is_some());
}

#[test]
fn test_path_completions_current_dir() {
    let completer = SelfwareCompleter::new(vec![], vec![]);

    // Should be able to complete from current directory
    let suggestions = completer.complete_paths("./");
    // May or may not have results depending on current directory
    // Just verify it doesn't panic
    let _ = suggestions;
}

#[test]
fn test_path_completions_nonexistent() {
    let completer = SelfwareCompleter::new(vec![], vec![]);

    // Nonexistent directory should return empty
    let suggestions = completer.complete_paths("/nonexistent/path/here/");
    assert!(suggestions.is_empty());
}

#[test]
fn test_q_and_slash_q_suggest_quit_before_queue() {
    let commands = crate::input::command_registry::command_names();
    let mut completer = SelfwareCompleter::new(vec!["file_read".into()], commands);

    // /q should suggest /q or /quit before /queue
    let slash_q_sugg = completer.complete("/q", 2);
    assert!(!slash_q_sugg.is_empty());
    let top_slash = &slash_q_sugg[0].value;
    assert!(
        top_slash == "/q" || top_slash == "/quit",
        "Top suggestion for /q should be /q or /quit, got: {}",
        top_slash
    );
    let queue_idx = slash_q_sugg.iter().position(|s| s.value == "/queue");
    let quit_idx = slash_q_sugg.iter().position(|s| s.value == "/quit");
    assert!(
        quit_idx.is_some() && (queue_idx.is_none() || quit_idx < queue_idx),
        "/quit should rank before /queue"
    );

    // Bare "q" should suggest quit, /q, or /quit before /queue
    let bare_q_sugg = completer.complete("q", 1);
    assert!(!bare_q_sugg.is_empty());
    let top_bare = &bare_q_sugg[0].value;
    assert!(
        top_bare == "quit" || top_bare == "/q" || top_bare == "/quit",
        "Top suggestion for bare 'q' should be quit, /q, or /quit, got: {}",
        top_bare
    );
    let bare_queue_idx = bare_q_sugg.iter().position(|s| s.value == "/queue");
    let bare_quit_idx = bare_q_sugg
        .iter()
        .position(|s| s.value == "quit" || s.value == "/quit");
    assert!(
        bare_quit_idx.is_some() && (bare_queue_idx.is_none() || bare_quit_idx < bare_queue_idx),
        "quit or /quit should rank before /queue for 'q'"
    );
}

#[test]
fn slash_menu_does_not_list_aliases_next_to_their_canonical_command() {
    let commands = crate::input::command_registry::command_names();
    let mut completer = SelfwareCompleter::new(vec![], commands);
    let values: Vec<String> = completer
        .complete("/", 1)
        .into_iter()
        .map(|s| s.value)
        .collect();
    for alias in ["/exit", "/q", "/context", "/timeline", "exit", "quit"] {
        assert!(
            !values.iter().any(|v| v == alias),
            "{alias} listed: {values:?}"
        );
    }
    for canonical in ["/quit", "/ctx", "/restore"] {
        assert!(values.iter().any(|v| v == canonical), "{canonical} missing");
    }
    // Typed out exactly, an alias is still offered (so Enter submits it).
    let exact: Vec<String> = completer
        .complete("/q", 2)
        .into_iter()
        .map(|s| s.value)
        .collect();
    assert_eq!(exact.first().map(String::as_str), Some("/q"));
}

#[test]
fn unix_absolute_path_with_second_slash_completes_as_path_not_command() {
    let commands = crate::input::command_registry::command_names();
    let completer = SelfwareCompleter::new(vec![], commands);
    assert!(
        matches!(completer.detect_context("/home/ivo", 9), CompletionContext::Path(p) if p == "/home/ivo")
    );
    assert!(
        matches!(completer.detect_context("/home/ivo /etc/", 15), CompletionContext::Path(p) if p == "/etc/")
    );
    assert!(
        matches!(completer.detect_context("/unknowncmd ./src/", 18), CompletionContext::Path(p) if p == "./src/")
    );
}

#[test]
fn slash_command_arguments_never_hijack_tool_names_while_multiword_commands_complete() {
    let commands = crate::input::command_registry::command_names();
    let tools = vec![
        "git_status".to_string(),
        "file_read".to_string(),
        "status_probe".to_string(),
    ];
    let mut completer = SelfwareCompleter::new(tools, commands);

    for non_tool_slash in [
        "/endpoint status",
        "/taint status",
        "/survey 1",
        "/upgrade gemma",
        "/mode yolo",
    ] {
        let sugg = completer.complete(non_tool_slash, non_tool_slash.len());
        assert!(
            sugg.is_empty(),
            "`{non_tool_slash}` must not hijack tool/fuzzy completions on Enter, got: {sugg:?}"
        );
    }

    let sub_sugg: Vec<String> = completer
        .complete("/subagent li", "/subagent li".len())
        .into_iter()
        .map(|s| s.value)
        .collect();
    assert_eq!(sub_sugg, vec!["/subagent list".to_string()]);

    let ctx_sugg: Vec<String> = completer
        .complete("/ctx cl", "/ctx cl".len())
        .into_iter()
        .map(|s| s.value)
        .collect();
    assert_eq!(ctx_sugg, vec!["/ctx clear".to_string()]);
}
