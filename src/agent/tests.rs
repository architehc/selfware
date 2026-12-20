use super::*;
use crate::api::types::{ToolCall, ToolFunction};
use crate::config::{Config, ExecutionMode};
use crate::errors::AgentError;
use crate::testing::mock_api::{MockLlmServer, MockToolCall};
use crate::tool_parser::parse_tool_calls;
use loop_control::{AgentLoop, AgentState};

// =========================================================================
// Test 1: Agent State Transitions
// =========================================================================

#[test]
fn test_agent_state_transitions_idle_to_planning() {
    // AgentLoop starts in Planning state (not Idle, as there's no Idle state)
    let mut loop_ctrl = AgentLoop::new(100);

    // First state should be Planning
    let state = loop_ctrl.next_state();
    assert!(matches!(state, Some(AgentState::Planning)));

    // Transition to Executing
    loop_ctrl.set_state(AgentState::Executing { step: 0 });
    let state = loop_ctrl.next_state();
    assert!(matches!(state, Some(AgentState::Executing { step: 0 })));
}

#[test]
fn test_agent_state_transitions_planning_to_executing() {
    let mut loop_ctrl = AgentLoop::new(100);

    // Start in Planning
    let _ = loop_ctrl.next_state();
    assert!(matches!(loop_ctrl.next_state(), Some(AgentState::Planning)));

    // Transition to Executing with step 0
    loop_ctrl.set_state(AgentState::Executing { step: 0 });
    let state = loop_ctrl.next_state();
    match state {
        Some(AgentState::Executing { step }) => assert_eq!(step, 0),
        _ => panic!("Expected Executing state with step 0"),
    }
}

#[test]
fn test_agent_state_transitions_executing_to_completed() {
    let mut loop_ctrl = AgentLoop::new(100);

    // Start execution
    loop_ctrl.set_state(AgentState::Executing { step: 0 });
    let _ = loop_ctrl.next_state();

    // Simulate task completion
    loop_ctrl.set_state(AgentState::Completed);
    let state = loop_ctrl.next_state();
    assert!(matches!(state, Some(AgentState::Completed)));
}

#[test]
fn test_agent_state_transitions_executing_to_error_recovery() {
    let mut loop_ctrl = AgentLoop::new(100);

    // Start execution
    loop_ctrl.set_state(AgentState::Executing { step: 0 });
    let _ = loop_ctrl.next_state();

    // Simulate error
    loop_ctrl.set_state(AgentState::ErrorRecovery {
        error: "Tool execution failed".to_string(),
    });
    let state = loop_ctrl.next_state();
    match state {
        Some(AgentState::ErrorRecovery { error }) => {
            assert_eq!(error, "Tool execution failed");
        }
        _ => panic!("Expected ErrorRecovery state"),
    }
}

#[test]
fn test_agent_state_full_lifecycle() {
    let mut loop_ctrl = AgentLoop::new(100);

    // Planning -> Executing -> Error -> Recovery -> Executing -> Completed
    assert!(matches!(loop_ctrl.next_state(), Some(AgentState::Planning)));

    loop_ctrl.set_state(AgentState::Executing { step: 0 });
    assert!(matches!(
        loop_ctrl.next_state(),
        Some(AgentState::Executing { .. })
    ));

    loop_ctrl.set_state(AgentState::ErrorRecovery {
        error: "test".to_string(),
    });
    assert!(matches!(
        loop_ctrl.next_state(),
        Some(AgentState::ErrorRecovery { .. })
    ));

    loop_ctrl.set_state(AgentState::Executing { step: 1 });
    assert!(matches!(
        loop_ctrl.next_state(),
        Some(AgentState::Executing { step: 1 })
    ));

    loop_ctrl.set_state(AgentState::Completed);
    assert!(matches!(
        loop_ctrl.next_state(),
        Some(AgentState::Completed)
    ));
}

// =========================================================================
// Test 2: Tool Call Handling with Mock Data
// =========================================================================

fn create_mock_tool_call(name: &str, args: &str) -> ToolCall {
    ToolCall {
        id: format!("call_{}", uuid::Uuid::new_v4()),
        call_type: "function".to_string(),
        function: ToolFunction {
            name: name.to_string(),
            arguments: args.to_string(),
        },
    }
}

fn mock_agent_config(endpoint: String, streaming: bool) -> Config {
    Config {
        endpoint,
        model: "mock-model".to_string(),
        // Set context_length high enough that max_context_tokens doesn't become 0
        // after subtracting max_tokens and safety margin
        context_length: 500_000,
        max_tokens: 8192,
        agent: crate::config::AgentConfig {
            max_iterations: 8,
            step_timeout_secs: 30,
            stream_stall_timeout_secs: None,
            streaming,
            native_function_calling: false,
            min_completion_steps: 0,
            require_verification_before_completion: false,
            ..Default::default()
        },
        // Use permissive safety config to avoid path-validation issues on Windows
        // where backslash separators and UNC prefix paths can confuse glob matching.
        safety: crate::config::SafetyConfig {
            allowed_paths: vec!["./**".to_string(), "/**".to_string()],
            ..Default::default()
        },
        execution_mode: crate::config::ExecutionMode::Yolo,
        // Scripted main-loop responses: no shard calls first (see
        // `test_support::mock_agent_config`).
        review: crate::config::ReviewConfig {
            shard_reading: false,
            ..Default::default()
        },
        ..Default::default()
    }
}

#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_agent_run_task_e2e_tool_workflow_with_mock_api() {
    let _g = crate::test_support::ExecGuard::hold();
    let server = MockLlmServer::builder()
        .with_response(
            r#"<tool>
<name>file_read</name>
<arguments>{"path":"./Cargo.toml"}</arguments>
</tool>"#,
        )
        .with_response("Task complete: read finished.")
        .build()
        .await;

    let config = mock_agent_config(format!("{}/v1", server.url()), false);
    let mut agent = Agent::new(config).await.unwrap();

    let result = agent.run_task("Read Cargo.toml and finish").await;
    assert!(
        result.is_ok(),
        "run_task should succeed with mock API: {:?}",
        result.err()
    );
    assert!(
        agent
            .messages
            .iter()
            .any(|m| m.content.contains("<tool_result>")),
        "agent should have executed at least one tool call"
    );
    assert!(
        agent
            .file_tracker
            .context_files
            .iter()
            .any(|p| p.ends_with("Cargo.toml")),
        "file_read should add Cargo.toml to context tracking"
    );
    assert!(agent.last_assistant_response.contains("Task complete"));

    server.stop().await;
}

#[tokio::test]
#[ignore = "mock server does not support SSE streaming; test needs updated mock server or a real streaming endpoint"]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_agent_run_task_streaming_fallback_to_non_streaming() {
    let server = MockLlmServer::builder()
        .with_error(503, r#"{"error":"temporary stream failure"}"#)
        .with_tool_calls(vec![MockToolCall {
            id: "call_1".to_string(),
            name: "file_read".to_string(),
            arguments: r#"{"path":"Cargo.toml"}"#.to_string(),
        }])
        .with_response("Fallback completed successfully.")
        .build()
        .await;

    let config = mock_agent_config(format!("{}/v1", server.url()), true);
    let mut agent = Agent::new(config).await.unwrap();

    let result = agent.run_task("Respond with a short completion").await;
    assert!(
        result.is_ok(),
        "run_task should recover by falling back to non-streaming chat: {:?}",
        result.err()
    );
    assert!(agent.last_assistant_response.contains("Fallback completed"));

    server.stop().await;
}

#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_agent_run_task_repeated_invalid_tool_calls_are_suppressed() {
    let server = MockLlmServer::builder()
        .with_response(
            r#"<tool>
<name>shell_exec</name>
<arguments>{}</arguments>
</tool>"#,
        )
        .with_response(
            r#"<tool>
<name>shell_exec</name>
<arguments>{}</arguments>
</tool>"#,
        )
        .with_response("Recovered and completed without repeating the bad tool call.")
        .build()
        .await;

    let config = mock_agent_config(format!("{}/v1", server.url()), false);
    let mut agent = Agent::new(config).await.unwrap();

    let result = agent.run_task("Run a shell command correctly").await;
    assert!(
        result.is_ok(),
        "run_task should recover after repeated invalid tool calls: {:?}",
        result.err()
    );
    assert!(agent
        .last_assistant_response
        .contains("Recovered and completed"));
    assert!(
        agent.messages.iter().any(|message| {
            message.role == "user"
                && message.content.text().contains("RETRY SUPPRESSED")
                && message.content.text().contains("`command`")
        }),
        "agent should suppress the repeated invalid tool call"
    );

    server.stop().await;
}

#[test]
fn test_tool_call_parsing_xml_format() {
    let content = r#"
        Let me read that file for you.

        <tool>
        <name>file_read</name>
        <arguments>{"path": "./src/main.rs"}</arguments>
        </tool>
        "#;

    let result = parse_tool_calls(content);
    assert_eq!(result.tool_calls.len(), 1);
    assert_eq!(result.tool_calls[0].tool_name, "file_read");

    let args = &result.tool_calls[0].arguments;
    assert_eq!(args["path"], "./src/main.rs");
}

#[test]
fn test_tool_call_parsing_multiple_tools() {
    let content = r#"
        I'll check the git status and read a file.

        <tool>
        <name>git_status</name>
        <arguments>{}</arguments>
        </tool>

        <tool>
        <name>file_read</name>
        <arguments>{"path": "Cargo.toml"}</arguments>
        </tool>
        "#;

    let result = parse_tool_calls(content);
    assert_eq!(result.tool_calls.len(), 2);
    assert_eq!(result.tool_calls[0].tool_name, "git_status");
    assert_eq!(result.tool_calls[1].tool_name, "file_read");
}

#[test]
fn test_tool_call_with_complex_arguments() {
    let content = r#"
        <tool>
        <name>file_edit</name>
        <arguments>{
            "path": "./src/lib.rs",
            "old_str": "fn old_function() {\n    println!(\"old\");\n}",
            "new_str": "fn new_function() {\n    println!(\"new\");\n}"
        }</arguments>
        </tool>
        "#;

    let result = parse_tool_calls(content);
    assert_eq!(result.tool_calls.len(), 1);
    assert_eq!(result.tool_calls[0].tool_name, "file_edit");

    let args = &result.tool_calls[0].arguments;
    assert!(args["old_str"].as_str().unwrap().contains("old_function"));
    assert!(args["new_str"].as_str().unwrap().contains("new_function"));
}

#[test]
fn test_tool_call_no_tools_in_content() {
    let content = "This is just a regular response without any tool calls.";

    let result = parse_tool_calls(content);
    assert!(result.tool_calls.is_empty());
    assert!(!result.text_content.is_empty());
}

#[test]
fn test_mock_tool_call_creation() {
    let call = create_mock_tool_call("shell_exec", r#"{"command": "ls -la"}"#);
    assert_eq!(call.function.name, "shell_exec");
    assert!(call.function.arguments.contains("ls -la"));
    assert_eq!(call.call_type, "function");
    assert!(call.id.starts_with("call_"));
}

// =========================================================================
// Test 3: Error Recovery Scenarios
// =========================================================================

#[test]
fn test_error_recovery_state_preserves_error_message() {
    let mut loop_ctrl = AgentLoop::new(100);

    let error_message = "Connection timeout while calling external API";
    loop_ctrl.set_state(AgentState::ErrorRecovery {
        error: error_message.to_string(),
    });

    let state = loop_ctrl.next_state();
    match state {
        Some(AgentState::ErrorRecovery { error }) => {
            assert_eq!(error, error_message);
        }
        _ => panic!("Expected ErrorRecovery state"),
    }
}

#[test]
fn test_error_recovery_transitions_back_to_executing() {
    let mut loop_ctrl = AgentLoop::new(100);

    // Enter error recovery
    loop_ctrl.set_state(AgentState::ErrorRecovery {
        error: "some error".to_string(),
    });
    let _ = loop_ctrl.next_state();

    // Transition back to executing after recovery
    let current_step = loop_ctrl.current_step();
    loop_ctrl.set_state(AgentState::Executing { step: current_step });
    let state = loop_ctrl.next_state();
    assert!(matches!(state, Some(AgentState::Executing { .. })));
}

#[test]
fn test_error_recovery_can_transition_to_failed() {
    let mut loop_ctrl = AgentLoop::new(100);

    // Enter error recovery
    loop_ctrl.set_state(AgentState::ErrorRecovery {
        error: "unrecoverable error".to_string(),
    });
    let _ = loop_ctrl.next_state();

    // If recovery fails, transition to Failed
    loop_ctrl.set_state(AgentState::Failed {
        reason: "Max retries exceeded".to_string(),
    });
    let state = loop_ctrl.next_state();
    match state {
        Some(AgentState::Failed { reason }) => {
            assert_eq!(reason, "Max retries exceeded");
        }
        _ => panic!("Expected Failed state"),
    }
}

#[test]
fn test_confirmation_error_detection() {
    // Case 1: Wrapped in SelfwareError::Agent
    let error = crate::errors::SelfwareError::Agent(AgentError::ConfirmationRequired {
        tool_name: "shell_exec".to_string(),
    });
    let anyhow_error: anyhow::Error = error.into();
    assert!(is_confirmation_error(&anyhow_error));

    // Case 2: AgentError returned directly into anyhow (as in execution.rs non-interactive path)
    let direct_error: anyhow::Error = AgentError::ConfirmationRequired {
        tool_name: "shell_exec".to_string(),
    }
    .into();
    assert!(is_confirmation_error(&direct_error));
}

#[test]
fn test_non_confirmation_error_detection() {
    let error = anyhow::anyhow!("Some other error");
    assert!(!is_confirmation_error(&error));
}

// =========================================================================
// Test 4: Context Compression Triggers
// =========================================================================

#[test]
fn test_context_compressor_threshold_calculation() {
    let compressor = ContextCompressor::new(100000);
    // Threshold is 85% of budget
    assert!(!compressor.should_compress(&[]));

    // Create messages that exceed threshold
    let mut large_messages = vec![Message::system("System prompt")];
    for _ in 0..100 {
        large_messages.push(Message::user("x".repeat(1000)));
    }

    // With 100 messages of ~1000 chars each, this should trigger compression
    let compressor_small = ContextCompressor::new(10000);
    assert!(compressor_small.should_compress(&large_messages));
}

#[test]
fn test_context_compressor_estimate_tokens() {
    let compressor = ContextCompressor::new(100000);

    let messages = vec![
        Message::system("You are a helpful assistant"),
        Message::user("Hello, how are you?"),
        Message::assistant("I'm doing well, thank you!"),
    ];

    let estimate = compressor.estimate_tokens(&messages);
    // Should have reasonable estimate (overhead + content tokens)
    assert!(estimate > 10); // 3 messages with short content
    assert!(estimate < 500); // Shouldn't be too high for short messages
}

#[test]
fn test_context_compressor_code_content_factor() {
    let compressor = ContextCompressor::new(100000);

    // Code content (with braces) uses factor 3
    let code_msg = vec![Message::user("fn main() { println!(\"hello\"); }")];

    // Plain text uses factor 4
    let text_msg = vec![Message::user("This is plain text content")];

    let code_estimate = compressor.estimate_tokens(&code_msg);
    let text_estimate = compressor.estimate_tokens(&text_msg);

    // Both should produce positive estimates
    assert!(code_estimate > 0);
    assert!(text_estimate > 0);
}

#[test]
fn test_hard_compress_preserves_structure() {
    let compressor = ContextCompressor::new(100000);

    let messages = vec![
        Message::system("system prompt"),
        Message::user("question 1"),
        Message::assistant("answer 1"),
        Message::user("question 2"),
        Message::assistant("answer 2"),
        Message::user("recent question"),
    ];

    let compressed = compressor.hard_compress(&messages);

    // Should preserve system message
    assert_eq!(compressed[0].role, "system");

    // Should end with user message
    let last = compressed.last().unwrap();
    assert_eq!(last.role, "user");
}

// =========================================================================
// Test 5: Execution Mode and Tool Confirmation
// =========================================================================

#[test]
fn test_execution_mode_normal_needs_confirmation() {
    let config = Config {
        execution_mode: ExecutionMode::Normal,
        ..Default::default()
    };

    // In normal mode, most tools need confirmation
    // Safe tools (read-only) don't need confirmation
    let safe_tools = [
        "file_read",
        "directory_tree",
        "glob_find",
        "grep_search",
        "symbol_search",
        "tool_search",
        "git_status",
        "git_diff",
    ];

    for tool in &safe_tools {
        // Safe tools shouldn't need confirmation even in normal mode
        assert!(
            !needs_confirmation_for_tool(&config, tool),
            "{} should not need confirmation",
            tool
        );
    }

    // Dangerous tools need confirmation in normal mode
    let dangerous_tools = ["shell_exec", "file_write", "git_commit"];
    for tool in &dangerous_tools {
        assert!(
            needs_confirmation_for_tool(&config, tool),
            "{} should need confirmation",
            tool
        );
    }

    // tool_search is read-only and should not need confirmation
    assert!(
        !needs_confirmation_for_tool(&config, "tool_search"),
        "tool_search should not need confirmation"
    );
}

#[test]
fn test_execution_mode_yolo_no_confirmation() {
    let config = Config {
        execution_mode: ExecutionMode::Yolo,
        ..Default::default()
    };

    // In YOLO mode, nothing needs confirmation
    let all_tools = [
        "file_read",
        "file_write",
        "shell_exec",
        "git_commit",
        "cargo_test",
    ];

    for tool in &all_tools {
        assert!(
            !needs_confirmation_for_tool(&config, tool),
            "{} should not need confirmation in YOLO mode",
            tool
        );
    }
}

#[test]
fn test_execution_mode_auto_edit_approval_policy() {
    let config = Config {
        execution_mode: ExecutionMode::AutoEdit,
        ..Default::default()
    };

    // Auto-edit mode auto-approves file operations (unchanged).
    assert!(!needs_confirmation_for_tool(&config, "file_write"));
    assert!(!needs_confirmation_for_tool(&config, "file_edit"));
    assert!(!needs_confirmation_for_tool(&config, "directory_tree"));
    assert!(!needs_confirmation_for_tool(&config, "glob_find"));

    // …and read-only context reads (2026-09-22: `context_bulk_read` joined
    // the set — a headless auto-edit run died on it at e2e iteration 2;
    // every path it resolves passes the same path policy as file_read).
    assert!(!needs_confirmation_for_tool(&config, "context_bulk_read"));

    // …and the tools the safety checker classes as safe predefined
    // subcommands: cargo_* (fixed subcommands, not arbitrary shell) and lsp_*
    // (read-only introspection). A headless `-m auto-edit` run editing a file
    // must be able to run `cargo check`/`cargo test` afterwards — before this
    // set, that confirm gate had no TTY to answer and the run looped (74
    // steps / 1.47M tokens).
    let checker_safe_tools = [
        "cargo_test",
        "cargo_check",
        "cargo_clippy",
        "cargo_fmt",
        "lsp_diagnostics",
        "lsp_goto_definition",
        "lsp_goto_implementation",
        "lsp_find_references",
        "lsp_hover",
        "lsp_document_symbols",
        "lsp_workspace_symbols",
    ];
    for tool in &checker_safe_tools {
        assert!(
            !needs_confirmation_for_tool(&config, tool),
            "{} should be auto-approved in AutoEdit mode",
            tool
        );
    }

    // Destructive / arbitrary-shell operations still ask.
    for tool in &[
        "shell_exec",
        "git_commit",
        "git_push",
        "process_stop",
        "file_delete",
    ] {
        assert!(
            needs_confirmation_for_tool(&config, tool),
            "{} should still require confirmation in AutoEdit mode",
            tool
        );
    }
}

#[test]
fn test_execution_mode_cycle() {
    let mut mode = ExecutionMode::Normal;

    // Normal -> AutoEdit
    mode = cycle_mode(mode);
    assert_eq!(mode, ExecutionMode::AutoEdit);

    // AutoEdit -> Yolo
    mode = cycle_mode(mode);
    assert_eq!(mode, ExecutionMode::Yolo);

    // Yolo -> Normal
    mode = cycle_mode(mode);
    assert_eq!(mode, ExecutionMode::Normal);
}

// Helper function to check confirmation without full Agent
fn needs_confirmation_for_tool(config: &Config, tool_name: &str) -> bool {
    let safe_tools = [
        "file_read",
        "directory_tree",
        "glob_find",
        "grep_search",
        "symbol_search",
        "tool_search",
        "git_status",
        "git_diff",
    ];

    if safe_tools.contains(&tool_name) {
        return false;
    }

    if matches!(
        config.execution_mode,
        ExecutionMode::Yolo | ExecutionMode::Daemon
    ) {
        return false;
    }

    // Check config's require_confirmation list
    if config
        .safety
        .require_confirmation
        .iter()
        .any(|t| t == tool_name)
    {
        return true;
    }

    match config.execution_mode {
        ExecutionMode::Yolo | ExecutionMode::Daemon => false,
        ExecutionMode::AutoEdit => {
            // Mirror of `Agent::needs_confirmation`'s AutoEdit branch: the
            // four file tools, context_bulk_read, plus the checker-safe
            // predefined-subcommand tools (cargo_* / lsp_*). Keep in sync
            // with src/agent/mod.rs `needs_confirmation`.
            let auto_approved = [
                "file_write",
                "file_edit",
                "directory_tree",
                "glob_find",
                "context_bulk_read",
                "cargo_test",
                "cargo_check",
                "cargo_clippy",
                "cargo_fmt",
                "lsp_diagnostics",
                "lsp_goto_definition",
                "lsp_goto_implementation",
                "lsp_find_references",
                "lsp_hover",
                "lsp_document_symbols",
                "lsp_workspace_symbols",
            ];
            !auto_approved.contains(&tool_name)
        }
        ExecutionMode::Normal => !safe_tools.contains(&tool_name),
    }
}

// Helper function to cycle execution mode
fn cycle_mode(mode: ExecutionMode) -> ExecutionMode {
    match mode {
        ExecutionMode::Normal => ExecutionMode::AutoEdit,
        ExecutionMode::AutoEdit => ExecutionMode::Yolo,
        ExecutionMode::Yolo => ExecutionMode::Normal,
        ExecutionMode::Daemon => ExecutionMode::Normal,
    }
}

// =========================================================================
// Additional Edge Case Tests
// =========================================================================

#[test]
fn test_agent_error_display() {
    let error = AgentError::ConfirmationRequired {
        tool_name: "dangerous_tool".to_string(),
    };
    let display = format!("{}", error);
    assert!(display.contains("dangerous_tool"));
    assert!(display.contains("requires confirmation"));
}

#[test]
fn test_max_iterations_triggers_failure() {
    let mut loop_ctrl = AgentLoop::new(3);

    // Planning turn does not consume an iteration slot.
    loop_ctrl.next_state(); // Planning
    loop_ctrl
        .transition_to(AgentState::Executing { step: 0 })
        .unwrap();

    // Use up all 3 execution iterations
    loop_ctrl.next_state(); // 1
    loop_ctrl.next_state(); // 2
    loop_ctrl.next_state(); // 3

    // Next should fail
    let state = loop_ctrl.next_state();
    assert!(matches!(
        state,
        Some(AgentState::Failed { reason }) if reason.contains("Max iterations")
    ));
}

#[test]
fn test_step_increment_updates_state() {
    let mut loop_ctrl = AgentLoop::new(100);

    assert_eq!(loop_ctrl.current_step(), 0);

    loop_ctrl.increment_step().unwrap();
    assert_eq!(loop_ctrl.current_step(), 1);

    // State should be updated to Executing with new step
    let state = loop_ctrl.next_state();
    match state {
        Some(AgentState::Executing { step }) => assert_eq!(step, 1),
        _ => panic!("Expected Executing state with step 1"),
    }
}

#[test]
fn test_tool_call_with_invalid_json_uses_fallback() {
    let content = r#"
        <tool>
        <name>file_read</name>
        <arguments>this is not valid json</arguments>
        </tool>
        "#;

    let result = parse_tool_calls(content);
    // Plain-text `<arguments>` that are neither JSON nor XML elements are rejected
    // rather than wrapped in a synthetic `{"input": ...}` object.
    assert!(result.tool_calls.is_empty());
    assert_eq!(result.rejections.len(), 1);
    assert_eq!(result.rejections[0].tool_name.as_deref(), Some("file_read"));
    assert!(!result.parse_errors.is_empty());
}

#[test]
fn test_agent_state_clone() {
    let state = AgentState::Executing { step: 5 };
    let cloned = state.clone();

    match cloned {
        AgentState::Executing { step } => assert_eq!(step, 5),
        _ => panic!("Clone should preserve state type and data"),
    }
}

#[test]
fn test_agent_state_debug() {
    let state = AgentState::ErrorRecovery {
        error: "test error".to_string(),
    };
    let debug_str = format!("{:?}", state);

    assert!(debug_str.contains("ErrorRecovery"));
    assert!(debug_str.contains("test error"));
}

#[test]
fn test_infer_task_type() {
    assert_eq!(
        Agent::infer_task_type("Please review this PR"),
        "code_review"
    );
    assert_eq!(Agent::infer_task_type("Fix this bug"), "bug_fix");
    assert_eq!(Agent::infer_task_type("Write tests for module"), "testing");
}

#[test]
fn test_classify_error_type() {
    assert_eq!(Agent::classify_error_type("request timed out"), "timeout");
    assert_eq!(
        Agent::classify_error_type("permission denied"),
        "permission"
    );
    assert_eq!(
        Agent::classify_error_type("Invalid JSON in response"),
        "parsing"
    );
}

#[test]
fn test_outcome_quality_mapping() {
    assert_eq!(Agent::outcome_quality(Outcome::Success), 1.0);
    assert_eq!(Agent::outcome_quality(Outcome::Partial), 0.65);
    assert_eq!(Agent::outcome_quality(Outcome::Failure), 0.0);
    assert_eq!(Agent::outcome_quality(Outcome::Abandoned), 0.2);
}

// =========================================================================
// trim_message_history tests
// =========================================================================

/// Helper that mirrors `Agent::trim_message_history` logic so we can
/// verify the algorithm without constructing a full Agent instance.
fn trim_messages(messages: &mut Vec<Message>, max_tokens: usize) {
    let total: usize = messages
        .iter()
        .map(|m| crate::token_count::estimate_tokens_with_overhead(m.content.text(), 4))
        .sum();
    if total <= max_tokens {
        return;
    }

    let token_counts: Vec<usize> = messages
        .iter()
        .map(|m| crate::token_count::estimate_tokens_with_overhead(m.content.text(), 4))
        .collect();

    let mut remaining = total;
    let mut keep = vec![true; messages.len()];
    for (i, tokens) in token_counts.iter().enumerate() {
        if remaining <= max_tokens {
            break;
        }
        if messages[i].role != "system" {
            keep[i] = false;
            remaining -= tokens;
        }
    }

    let mut idx = 0;
    messages.retain(|_| {
        let k = keep[idx];
        idx += 1;
        k
    });
}

#[test]
fn test_trim_message_history_no_trim_needed() {
    let mut msgs = vec![
        Message::system("sys"),
        Message::user("hi"),
        Message::assistant("hello"),
    ];
    let before_len = msgs.len();
    trim_messages(&mut msgs, 100_000);
    assert_eq!(msgs.len(), before_len);
}

#[test]
fn test_trim_message_history_removes_oldest_non_system() {
    // Use long messages so the total clearly exceeds a small budget.
    let long = "x".repeat(500);
    let mut msgs = vec![
        Message::system("system prompt"),
        Message::user(&long),
        Message::assistant(&long),
        Message::user(&long),
        Message::assistant(&long),
    ];

    // Budget of 20 tokens forces almost everything to be trimmed.
    trim_messages(&mut msgs, 20);

    // System message must survive.
    assert_eq!(msgs[0].role, "system");
    // At least some non-system messages should have been removed.
    assert!(msgs.len() < 5);
}

#[test]
fn test_trim_message_history_preserves_system_only() {
    let mut msgs = vec![
        Message::system("system prompt"),
        Message::user("big message ".repeat(5000)),
    ];

    // Very tiny budget: should remove the user message but keep system
    trim_messages(&mut msgs, 30);

    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0].role, "system");
}

// =========================================================================
// Progress emitter integration tests (#1)
// =========================================================================

#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_progress_emitter_receives_task_completed_event() {
    use std::sync::Arc;
    let server = MockLlmServer::builder()
        .with_response("All done.")
        .build()
        .await;

    let config = mock_agent_config(format!("{}/v1", server.url()), false);
    let recorder = Arc::new(super::progress::RecordingProgressEmitter::new());
    let mut agent = Agent::new(config)
        .await
        .unwrap()
        .with_progress_emitter(recorder.clone());

    let _ = agent.run_task("Just answer immediately").await;
    let kinds = recorder.kinds();
    assert!(
        kinds.contains(&"step_started"),
        "expected step_started in {:?}",
        kinds
    );
    assert!(
        kinds.contains(&"task_completed") || kinds.contains(&"task_failed"),
        "expected a terminal task_* event in {:?}",
        kinds
    );
    server.stop().await;
}

#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_progress_emitter_records_tool_call_started_and_completed() {
    use std::sync::Arc;
    let server = MockLlmServer::builder()
        .with_response(
            r#"<tool>
<name>file_read</name>
<arguments>{"path":"./Cargo.toml"}</arguments>
</tool>"#,
        )
        .with_response("Done.")
        .build()
        .await;

    let config = mock_agent_config(format!("{}/v1", server.url()), false);
    let recorder = Arc::new(super::progress::RecordingProgressEmitter::new());
    let mut agent = Agent::new(config)
        .await
        .unwrap()
        .with_progress_emitter(recorder.clone());

    let _ = agent.run_task("Read Cargo.toml and finish").await;
    let kinds = recorder.kinds();
    assert!(
        kinds.contains(&"tool_call_started"),
        "expected tool_call_started in {:?}",
        kinds
    );
    assert!(
        kinds.contains(&"tool_call_completed"),
        "expected tool_call_completed in {:?}",
        kinds
    );
    server.stop().await;
}

/// 0.8.2 validation D11: compaction was invisible in stream-json/progress
/// (18 "Context compression triggered" log lines, zero events). Every
/// compaction now emits a `context_compression` turn decision naming the
/// method, the before/after message and token counts and the fallback reason.
#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_compaction_emits_a_context_compression_progress_event() {
    use std::sync::Arc;
    let server = MockLlmServer::builder()
        .with_response("All done.")
        .build()
        .await;
    let config = mock_agent_config(format!("{}/v1", server.url()), false);
    let recorder = Arc::new(super::progress::RecordingProgressEmitter::new());
    let mut agent = Agent::new(config)
        .await
        .unwrap()
        .with_progress_emitter(recorder.clone());
    // A compression threshold every request exceeds: the short task history
    // is at most the kept tail, so the summary path makes no call. The
    // history is within the HARD budget, so nothing is dropped any more (the
    // c24 hard fallbacks dropped the fresh read every time): the event says
    // the history was kept, and why.
    agent.compressor = context::ContextCompressor::new(40);

    let _ = agent.run_task("Just answer immediately").await;
    let details: Vec<String> = recorder
        .snapshot()
        .into_iter()
        .filter_map(|e| match e {
            progress::ProgressEvent::TurnDecision { decision, detail }
                if decision == "context_compression" =>
            {
                Some(detail)
            }
            _ => None,
        })
        .collect();
    assert!(!details.is_empty(), "no context_compression event");
    let first = &details[0];
    assert!(first.contains("method=kept"), "{first}");
    assert!(first.contains("nothing dropped"), "{first}");
    assert!(first.contains("messages "), "{first}");
    assert!(first.contains("tokens ~"), "{first}");
    assert!(
        first.contains("reason=too few messages to summarize"),
        "the fallback names its real cause: {first}"
    );
    server.stop().await;
}

#[tokio::test]
async fn test_overflow_hard_compaction_emits_a_context_compression_event() {
    use std::sync::Arc;
    let config = mock_agent_config("http://127.0.0.1:1/v1".to_string(), false);
    let recorder = Arc::new(super::progress::RecordingProgressEmitter::new());
    let mut agent = Agent::new(config)
        .await
        .unwrap()
        .with_progress_emitter(recorder.clone());
    agent.messages = vec![Message::system("sys"), Message::user("task")];
    for i in 0..10 {
        agent.messages.push(Message::assistant(format!("step {i}")));
        agent.messages.push(Message::user(format!("continue {i}")));
    }
    agent.hard_compress_logged("hard_overflow", "request hit a context-window overflow");
    let detail = recorder
        .snapshot()
        .into_iter()
        .find_map(|e| match e {
            progress::ProgressEvent::TurnDecision { decision, detail }
                if decision == "context_compression" =>
            {
                Some(detail)
            }
            _ => None,
        })
        .expect("context_compression event");
    assert!(detail.contains("method=hard_overflow"), "{detail}");
    assert!(detail.contains("messages 22->"), "{detail}");
    assert!(
        detail.contains("reason=request hit a context-window overflow"),
        "{detail}"
    );
}

/// val082 c24/b2_65536: the history was over budget because of a FEW huge
/// tool results, so dropping whole messages lost the reads. The history
/// trim now compacts old results in place first, with the ledger's digest
/// recorded beforehand, and says so in a `result_compaction` event with the
/// measured numbers — no message is dropped.
#[tokio::test]
async fn test_history_trim_compacts_huge_results_in_place_and_reports_it() {
    use std::sync::Arc;
    let config = mock_agent_config("http://127.0.0.1:1/v1".to_string(), false);
    let recorder = Arc::new(super::progress::RecordingProgressEmitter::new());
    let mut agent = Agent::new(config)
        .await
        .unwrap()
        .with_progress_emitter(recorder.clone());
    // Serialize with any test that mutates `SELFWARE_MODEL` / `set_configured_model`
    // so `before`, `trim_message_history`, and `after` share one active tokenizer.
    let _env = crate::test_support::EnvGuard::capture(&["SELFWARE_MODEL"]);
    crate::token_count::set_configured_model("mock-model");
    let task = "Review src/agent read-only and cite path:line.";
    let body = |stem: &str| {
        (0..700)
            .map(|i| format!("pub fn {stem}_{i}(x: usize) -> usize {{ x * {i} + 1 }}\n"))
            .collect::<String>()
    };
    agent.messages = vec![Message::system("sys"), Message::user(task)];
    for (i, path) in ["src/a.rs", "src/b.rs", "src/c.rs"].iter().enumerate() {
        let id = format!("c{i}");
        let mut call = Message::assistant("");
        call.tool_calls = Some(vec![crate::api::types::ToolCall {
            id: id.clone(),
            call_type: "function".to_string(),
            function: crate::api::types::ToolFunction {
                name: "file_read".to_string(),
                arguments: serde_json::json!({ "path": path }).to_string(),
            },
        }]);
        agent.messages.push(call);
        let content = body(&format!("f{i}"));
        agent.messages.push(Message::tool(
            serde_json::json!({"content": content, "total_lines": 700}).to_string(),
            id,
        ));
    }
    let before_len = agent.messages.len();
    let before = crate::token_count::estimate_messages_tokens(&agent.messages);
    agent.max_context_tokens = before * 3 / 4;
    agent.trim_message_history();

    assert_eq!(agent.messages.len(), before_len, "no message dropped");
    let after = crate::token_count::estimate_messages_tokens(&agent.messages);
    assert!(after <= agent.max_context_tokens, "{after}");
    assert!(agent.messages[1].content.text().contains(task));
    assert!(
        agent.messages[3]
            .content
            .text()
            .contains("NO LONGER in your context")
            || agent.messages[3]
                .content
                .text()
                .contains("were cut to fit the context budget and are NOT in your context"),
        "{}",
        agent.messages[3].content.text()
    );
    let detail = recorder
        .snapshot()
        .into_iter()
        .find_map(|e| match e {
            progress::ProgressEvent::TurnDecision { decision, detail }
                if decision == "context_compression" =>
            {
                Some(detail)
            }
            _ => None,
        })
        .expect("context_compression event");
    assert!(detail.contains("method=result_compaction"), "{detail}");
    assert!(
        detail.contains(&format!("tokens ~{before}->~{after}")),
        "{detail}"
    );
    assert!(detail.contains("file_read src/a.rs"), "{detail}");
    // The ledger recorded the stubbed read's digest before the stub landed.
    let ledger = agent.compressor.work_ledger();
    let a = ledger
        .files()
        .iter()
        .find(|f| f.path == "src/a.rs")
        .unwrap();
    assert_eq!(a.reads, 1);
    assert_eq!(a.symbols.first().map(|(l, _)| *l), Some(1));
}

#[tokio::test]
async fn test_agent_new_rejects_tiny_context_budget() {
    // The output reservation is clamped to what the context window can hold
    // (Config::derive_context_budget), so Agent::new only refuses when the
    // window itself is too small to keep even the minimal conversation
    // floor: context_length=2048 leaves 2048 - 0 - 409 = 1639 < 2048.
    let config = Config {
        endpoint: "http://localhost:0/v1".to_string(),
        model: "mock-model".to_string(),
        context_length: 2048,
        max_tokens: 2048,
        ..Default::default()
    };
    let err = match Agent::new(config).await {
        Ok(_) => panic!("expected Agent::new to fail for tiny context budget"),
        Err(e) => e,
    };
    assert!(
        err.to_string().contains("max_context_tokens too small"),
        "unexpected error: {}",
        err
    );
}

// =========================================================================
// apply_recovery_action — RecoveryAction runtime application
// =========================================================================

#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable on Windows CI"
)]
#[cfg(feature = "resilience")]
async fn test_apply_recovery_action_fallback_switches_endpoint() {
    let _exec_guard = crate::test_support::ExecGuard::hold();
    let _tok = crate::token_count::IsolatedTokenizerGuard::isolate_for_test(Some("mock-model"));
    let server = MockLlmServer::builder().with_response("done").build().await;
    let remote_endpoint = format!("{}/v1", server.url());
    let mut config = Config {
        endpoint: remote_endpoint.clone(),
        model: "mock-model".to_string(),
        context_length: 500_000,
        max_tokens: 8192,
        ..Default::default()
    };
    config.api_key = Some(crate::config::RedactedString::new("hosted-provider-secret"));
    config.models.insert(
        "fallback".into(),
        crate::config::ModelProfile {
            endpoint: "http://localhost:11434/v1".into(),
            model: "local-fallback-model".into(),
            api_key: None,
            max_tokens: 2048,
            temperature: 0.2,
            modalities: vec!["text".into()],
            context_length: 32768,
            extra_body: None,
            native_function_calling: Some(false),
            max_retries: Some(1),
            response_timeout_floor_secs: Some(900),
        },
    );
    let mut agent = Agent::new(config).await.unwrap();

    let target = "http://localhost:11434/v1".to_string();
    let action = crate::self_healing::RecoveryDirective::Action(
        crate::self_healing::RecoveryAction::Fallback {
            target: target.clone(),
        },
    );
    let result = agent.apply_recovery_action(&action).await;
    assert!(result.is_ok(), "apply_recovery_action should succeed");
    assert!(
        result.unwrap(),
        "apply_recovery_action should return Ok(true) for a different endpoint"
    );
    assert_eq!(
        agent.config.endpoint, target,
        "endpoint should have been switched to the fallback target"
    );
    assert_eq!(agent.config.model, "local-fallback-model");
    assert!(
        agent.config.api_key.is_none(),
        "hosted credentials must never follow endpoint fallback"
    );
    assert_eq!(agent.config.context_length, 32768);
    assert_eq!(agent.config.max_tokens, 2048);
    let measured_overhead = agent.measure_prompt_overhead_for_config(&agent.config);
    let (expected_max_ctx, _) = agent
        .config
        .derive_context_budget_with_measured_overhead(measured_overhead)
        .unwrap();
    assert!(
        expected_max_ctx <= 32768 - 2048 - (32768 / 5),
        "measured overhead budget ({expected_max_ctx}) must reserve at least the 20% baseline margin"
    );
    assert_eq!(
        agent.max_context_tokens, expected_max_ctx,
        "install_config must recompute max_context_tokens for the fallback profile"
    );
    assert_eq!(
        agent.compressor.compression_threshold(),
        (agent.max_context_tokens as f32 * agent.config.effective_context_content_ratio()) as usize,
        "compressor threshold must follow the fallback context budget"
    );
    assert_eq!(
        agent.context_map.budget(),
        (agent.max_context_tokens as f32 * agent.config.effective_context_content_ratio()) as usize,
        "context_map budget must follow the fallback context budget"
    );
    assert!(!agent.config.agent.native_function_calling);
    assert_eq!(agent.config.models["default"].max_retries, Some(1));
    server.stop().await;
}

#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable on Windows CI"
)]
#[cfg(feature = "resilience")]
async fn test_apply_recovery_action_fallback_synthesizes_local_profile_with_conservative_context() {
    let _tok =
        crate::token_count::IsolatedTokenizerGuard::isolate_for_test(Some("deepseek-v4.1-flash"));
    let server = MockLlmServer::builder().with_response("done").build().await;
    let remote_endpoint = format!("{}/v1", server.url());
    let config = Config {
        endpoint: remote_endpoint,
        model: "deepseek-v4.1-flash".to_string(),
        context_length: 262_144,
        max_tokens: 65_536,
        ..Default::default()
    };
    let mut agent = Agent::new(config).await.unwrap();

    let env =
        crate::test_support::EnvGuard::capture(&["SELFWARE_LOCAL_MODEL", "SELFWARE_LOCAL_API_KEY"]);
    env.set("SELFWARE_LOCAL_MODEL", "custom-local-llama-8b");
    std::env::remove_var("SELFWARE_LOCAL_API_KEY");

    let target = "http://127.0.0.1:11434/v1".to_string();
    let action = crate::self_healing::RecoveryDirective::Action(
        crate::self_healing::RecoveryAction::Fallback {
            target: target.clone(),
        },
    );
    let applied = agent
        .apply_recovery_action(&action)
        .await
        .expect("synthesized local fallback should succeed");
    assert!(applied);
    assert_eq!(agent.config.endpoint, target);
    assert_eq!(agent.config.model, "custom-local-llama-8b");
    assert_eq!(
        agent.config.context_length,
        crate::config::UNKNOWN_MODEL_CONTEXT_LENGTH
    );
    assert_eq!(agent.config.max_tokens, 8192);
    let measured_overhead = agent.measure_prompt_overhead_for_config(&agent.config);
    let (expected_max_ctx, _) = agent
        .config
        .derive_context_budget_with_measured_overhead(measured_overhead)
        .unwrap();
    assert!(
        expected_max_ctx <= 32_768 - 8192 - (32_768 / 5),
        "measured overhead budget ({expected_max_ctx}) must reserve at least the 20% baseline margin"
    );
    assert_eq!(
        agent.max_context_tokens, expected_max_ctx,
        "synthesized unknown local model must use conservative 32k context budget"
    );
    server.stop().await;
}

#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable on Windows CI"
)]
#[cfg(feature = "resilience")]
async fn test_apply_recovery_action_fallback_same_endpoint_returns_false() {
    let server = MockLlmServer::builder().with_response("done").build().await;
    let endpoint = format!("{}/v1", server.url());
    let config = Config {
        endpoint: endpoint.clone(),
        model: "mock-model".to_string(),
        context_length: 500_000,
        max_tokens: 8192,
        ..Default::default()
    };
    let mut agent = Agent::new(config).await.unwrap();

    let action = crate::self_healing::RecoveryDirective::Action(
        crate::self_healing::RecoveryAction::Fallback {
            target: endpoint.clone(),
        },
    );
    let result = agent.apply_recovery_action(&action).await;
    assert!(result.is_ok(), "apply_recovery_action should succeed");
    assert!(
        !result.unwrap(),
        "apply_recovery_action should return Ok(false) when target equals current"
    );
    assert_eq!(
        agent.config.endpoint, endpoint,
        "endpoint should be unchanged"
    );
    server.stop().await;
}

// =========================================================================
// apply_recovery_action — CompressContext directive
// =========================================================================

#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable on Windows CI"
)]
#[cfg(feature = "resilience")]
async fn test_apply_recovery_action_compress_context() {
    let server = MockLlmServer::builder().with_response("done").build().await;
    let config = Config {
        endpoint: format!("{}/v1", server.url()),
        model: "mock-model".to_string(),
        context_length: 500_000,
        max_tokens: 8192,
        ..Default::default()
    };
    let mut agent = Agent::new(config).await.unwrap();

    // Populate messages so compression has something to work on.
    agent
        .messages
        .push(Message::system("system prompt sentinel"));
    agent
        .messages
        .push(Message::user("original task description here"));
    for i in 0..20 {
        agent.messages.push(Message::user(format!(
            "history message {i} with enough words to cost some tokens for the estimator"
        )));
        agent.messages.push(Message::assistant(format!(
            "reply {i} acknowledging the work is progressing"
        )));
    }
    let before_len = agent.messages.len();

    let directive = crate::self_healing::RecoveryDirective::CompressContext { target_tokens: 1 };
    let result = agent.apply_recovery_action(&directive).await;
    assert!(
        result.is_ok(),
        "CompressContext should not error: {:?}",
        result.err()
    );
    assert!(result.unwrap(), "CompressContext should return Ok(true)");
    // Compression should have reduced message count.
    assert!(
        agent.messages.len() < before_len,
        "message count should decrease after compression: before={}, after={}",
        before_len,
        agent.messages.len()
    );
    server.stop().await;
}

// =========================================================================
// apply_recovery_action — ReloadCredentials directive
// =========================================================================

#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable on Windows CI"
)]
#[cfg(feature = "resilience")]
async fn test_apply_recovery_action_reload_credentials_with_env() {
    let server = MockLlmServer::builder().with_response("done").build().await;
    let config = Config {
        endpoint: format!("{}/v1", server.url()),
        model: "mock-model".to_string(),
        context_length: 500_000,
        max_tokens: 8192,
        ..Default::default()
    };
    let mut agent = Agent::new(config).await.unwrap();

    // Set a temporary env var so the reload finds a key (serialized + auto-restored).
    let env = crate::test_support::EnvGuard::capture(&["SELFWARE_API_KEY"]);
    env.set("SELFWARE_API_KEY", "test-reload-credentials-directive-key");

    let directive = crate::self_healing::RecoveryDirective::ReloadCredentials;
    let result = agent.apply_recovery_action(&directive).await;
    assert!(
        result.is_ok(),
        "ReloadCredentials should not error: {:?}",
        result.err()
    );
    assert!(
        result.unwrap(),
        "ReloadCredentials should return Ok(true) when a key is found"
    );
    // The config should now have the key set.
    assert!(
        agent.config.api_key.is_some(),
        "config.api_key should be set after reload"
    );
    assert_eq!(
        agent.config.api_key.as_ref().unwrap().expose(),
        "test-reload-credentials-directive-key"
    );

    server.stop().await;
}

#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable on Windows CI"
)]
#[cfg(feature = "resilience")]
async fn test_apply_recovery_action_reload_credentials_no_key_returns_false() {
    let server = MockLlmServer::builder().with_response("done").build().await;
    let config = Config {
        endpoint: format!("{}/v1", server.url()),
        model: "mock-model".to_string(),
        context_length: 500_000,
        max_tokens: 8192,
        ..Default::default()
    };
    let mut agent = Agent::new(config).await.unwrap();

    // Ensure no env var is set (serialized + auto-restored). The keyring may
    // or may not have a key; if it does, the result will be Ok(true) which is
    // also valid. We just verify the call doesn't error.
    let _env = crate::test_support::EnvGuard::capture(&["SELFWARE_API_KEY"]);
    std::env::remove_var("SELFWARE_API_KEY");

    let directive = crate::self_healing::RecoveryDirective::ReloadCredentials;
    let result = agent.apply_recovery_action(&directive).await;
    assert!(
        result.is_ok(),
        "ReloadCredentials should not error: {:?}",
        result.err()
    );

    server.stop().await;
}

// =========================================================================
// Test: clear_conversation resets the model context
// =========================================================================

#[tokio::test]
async fn clear_conversation_keeps_only_system_prompt() {
    let server = MockLlmServer::builder().with_response("ok").build().await;
    let config = mock_agent_config(format!("{}/v1", server.url()), false);
    let mut agent = Agent::new(config).await.expect("agent::new");
    let before = agent.messages.len();
    agent
        .messages
        .push(Message::user("remember: my name is Bob"));
    agent.messages.push(Message::assistant("Noted."));
    agent.last_assistant_response = "Noted.".to_string();
    assert!(agent.messages.len() > before);

    agent.clear_conversation();

    assert_eq!(
        agent.messages.len(),
        1,
        "only the system prompt should remain"
    );
    assert_eq!(agent.messages[0].role, "system");
    assert!(agent.last_assistant_response.is_empty());
    server.stop().await;
}

// =========================================================================
// Test: The helpers' project root never leaves the workspace
// =========================================================================

// A manifest-less checkout below a directory holding a manifest used to make
// that enclosing directory the root the context helpers read from and
// validated against, reaching files `file_read` refuses.
#[test]
fn test_project_root_stays_at_workspace_below_enclosing_manifest() {
    use crate::tools::workspace_root::{sync_scope, WorkspaceRoot};

    let tmp = tempfile::tempdir().unwrap();
    let enclosing = tmp.path().join("home");
    let checkout = enclosing.join("src").join("checkout");
    std::fs::create_dir_all(&checkout).unwrap();
    std::fs::write(enclosing.join("package.json"), "{}\n").unwrap();
    std::fs::write(enclosing.join("requirements.txt"), "").unwrap();
    std::fs::write(checkout.join("main.rs"), "fn main() {}\n").unwrap();

    let root = sync_scope(WorkspaceRoot::fixed(&checkout), current_project_root);
    assert_eq!(
        root, checkout,
        "the project root must be the workspace, not the enclosing manifest's directory"
    );
}

// =========================================================================
// Test: Project type detection correctly scopes nested subprojects
// =========================================================================

#[tokio::test]
async fn test_detect_project_type_nested_scoping() {
    let tmp = tempfile::tempdir().unwrap();
    let parent = tmp.path().join("parent_rust");
    let py_child = parent.join("py_sub");
    std::fs::create_dir_all(&py_child).unwrap();
    std::fs::write(
        parent.join("Cargo.toml"),
        "[package]\nname=\"p\"\nversion=\"0.1.0\"\n",
    )
    .unwrap();
    std::fs::write(
        py_child.join("calculator.py"),
        "def add(a, b): return a + b\n",
    )
    .unwrap();

    // The nested Python child must be detected as Python, not parent's Rust
    let detected_child = detect_project_type_at(&py_child).await;
    assert_eq!(
        detected_child,
        ProjectType::Python,
        "nested Python dir must be detected as Python"
    );

    // The parent itself is Rust
    let detected_parent = detect_project_type_at(&parent).await;
    assert_eq!(
        detected_parent,
        ProjectType::Rust,
        "parent with Cargo.toml must be detected as Rust"
    );
}

// =========================================================================
// Test: Headless AutoEdit approval of checker-safe tools (the 74-step loop)
// =========================================================================

#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_auto_edit_headless_approves_checker_safe_tools_in_real_predicate() {
    // Real `Agent::needs_confirmation` (not the test-fixture mirror): the
    // checker-safe predefined-subcommand tools (cargo_* / lsp_*) must be
    // auto-approved in AutoEdit mode — the predicate the confirm gate consults,
    // which runs identically headless (no TTY) and interactive.
    let _g = crate::test_support::ExecGuard::hold();
    let server = MockLlmServer::builder().with_response("ok").build().await;
    let mut config = mock_agent_config(format!("{}/v1", server.url()), false);
    config.execution_mode = ExecutionMode::AutoEdit;
    let agent = Agent::new(config).await.unwrap();

    for tool in [
        // The four originally-auto-approved tools stay approved.
        "file_write",
        "file_edit",
        "directory_tree",
        "glob_find",
        // Read-only context reads (2026-09-22 widening).
        "context_bulk_read",
        // Checker-safe predefined subcommands (the fix).
        "cargo_test",
        "cargo_check",
        "cargo_clippy",
        "cargo_fmt",
        "lsp_diagnostics",
        "lsp_hover",
        "lsp_goto_definition",
    ] {
        assert!(
            !agent.needs_confirmation(tool),
            "{tool} must be auto-approved in AutoEdit"
        );
    }
    // Confirm-gated tools stay confirm-gated even in AutoEdit.
    for tool in ["shell_exec", "git_commit", "git_push", "process_stop"] {
        assert!(
            agent.needs_confirmation(tool),
            "{tool} must remain confirm-gated in AutoEdit"
        );
    }

    server.stop().await;
}

#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_headless_auto_edit_reaches_cargo_check_after_edit_and_completes() {
    // Regression (a): a headless AutoEdit run whose plan needs a command
    // after an edit — `cargo_check` — must now reach AND perform it and
    // complete. Before the fix, cargo_check was not in the AutoEdit
    // auto-approved set, the headless confirm gate had no TTY to answer,
    // and the run looped for the whole turn budget (measured: 74 steps /
    // 1.47M tokens on exactly this edit → verify shape).
    let _g = crate::test_support::ExecGuard::hold();

    // Run inside an isolated minimal Rust + Git workspace rather than the live
    // repository root so the real `cargo_check` tool invocation neither mutates
    // `docs/` during `git commit` nor contends on the root `target/` build lock
    // across a 13k-test parallel suite (`300s` cargo timeout under full load).
    // Commit the baseline crate first so `docs/notes.md` created mid-run is NOT
    // part of the checkpoint's baseline dirty set and IS surfaced by
    // `git ls-files --others`, matching a clean repository checkout.
    let temp_ws = tempfile::tempdir().expect("create temp workspace");
    std::fs::create_dir_all(temp_ws.path().join("src")).expect("create src dir");
    std::fs::create_dir_all(temp_ws.path().join("docs")).expect("create docs dir");
    std::fs::write(
        temp_ws.path().join("Cargo.toml"),
        "[package]\nname = \"sw_autoedit_smoke\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .expect("write minimal Cargo.toml");
    std::fs::write(
        temp_ws.path().join("src/lib.rs"),
        "pub fn smoke_ok() -> bool {\n    true\n}\n",
    )
    .expect("write minimal src/lib.rs");
    let git_scope = crate::safety::git_exec::GitScope::Internal;
    if crate::safety::git_exec::git_command(temp_ws.path(), git_scope)
        .args(["init", "-q"])
        .status()
        .is_ok_and(|s| s.success())
    {
        let _ = crate::safety::git_exec::git_command(temp_ws.path(), git_scope)
            .args(["config", "user.email", "test@selfware.local"])
            .status();
        let _ = crate::safety::git_exec::git_command(temp_ws.path(), git_scope)
            .args(["config", "user.name", "Selfware Test"])
            .status();
        let _ = crate::safety::git_exec::git_command(temp_ws.path(), git_scope)
            .args(["add", "Cargo.toml", "src/lib.rs"])
            .status();
        let _ = crate::safety::git_exec::git_command(temp_ws.path(), git_scope)
            .args(["commit", "-qm", "baseline"])
            .status();
    }
    let env = crate::test_support::EnvGuard::capture(&["CARGO_TARGET_DIR"]);
    env.set("CARGO_TARGET_DIR", temp_ws.path().join("target"));
    let _cwd = crate::test_support::CwdGuard::enter(temp_ws.path());
    let scratch_rel = "docs/notes.md".to_string();

    let task = format!(
        "Fix task: update {} (scratch notes file) then run cargo check to verify the project still compiles.",
        scratch_rel
    );

    let server = MockLlmServer::builder()
        // FILES: line in the assistant text so the edit guard is satisfied,
        // plus the edit itself; then verification, a readback, and a final.
        .with_response(format!(
            "FILES: {}\n\n<tool>\n<name>file_write</name>\n<arguments>{{\"path\":\"{}\",\"content\":\"scratch summary\\n\"}}</arguments>\n</tool>",
            scratch_rel, scratch_rel
        ))
        .with_response(
            "<tool>\n<name>cargo_check</name>\n<arguments>{\"all_targets\":false,\"all_features\":false}</arguments>\n</tool>",
        )
        .with_response(format!(
            "<tool>\n<name>file_read</name>\n<arguments>{{\"path\":\"{}\"}}</arguments>\n</tool>",
            scratch_rel
        ))
        .with_response("Final answer: notes updated and cargo check passed.")
        .build()
        .await;

    let mut config = mock_agent_config(format!("{}/v1", server.url()), false);
    config.execution_mode = ExecutionMode::AutoEdit;
    // The agent runs a REAL `cargo check` here (the whole point — the command
    // must be reachable and performable). The mock config's 30s per-tool
    // bound cuts a cold check build short under lock contention (measured:
    // "Tool 'cargo_check' timed out after 30s"), so raise it.
    config.agent.step_timeout_secs = 900;
    let mut agent = Agent::new(config).await.unwrap();

    let result = agent.run_task(&task).await;
    assert!(
        result.is_ok(),
        "headless AutoEdit run must complete after edit + cargo_check (was the command denied?): {:?}",
        result.err()
    );
    let joined: String = agent
        .messages
        .iter()
        .map(|m| m.content.text().to_string())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !joined.contains("requires confirmation"),
        "no confirmation denial may appear in headless AutoEdit for checker-safe tools:\n{}",
        joined
    );
    // cargo_check must actually have been dispatched and executed (auto
    // -approved in headless AutoEdit instead of confirm-denied). The
    // post-run `messages` serialize each turn into text (no structured
    // `tool_calls` are retained), so assert the determinate mock sequence
    // instead: this run's mock offers exactly file_write → cargo_check →
    // file_read, so a completed run with exactly 3 tool calls proves the
    // auto-approved cargo_check executed (nothing else in the sequence could
    // consume the middle turn), and the scratch file proves the mutation.
    assert!(
        std::env::current_dir()
            .expect("current dir")
            .join(&scratch_rel)
            .exists(),
        "file_write must have landed the scratch notes file:\n{}",
        joined
    );
    assert_eq!(
        agent.total_tool_call_count(),
        3,
        "the mock sequence file_write -> cargo_check -> file_read must have all executed (3 total calls); rendered chain:\n{}",
        joined
    );

    server.stop().await;
}

#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_headless_auto_edit_confirm_gated_tool_stops_with_typed_outcome() {
    // Regression (b): a headless run requesting a tool that is neither
    // auto-approved nor checker-safe (git_commit) must stop with the typed
    // `ConfirmationRequired` outcome instead of looping to the iteration
    // ceiling. `is_confirmation_error` drives the run-loop's terminal
    // `Failed` state and the CLI's EXIT_CONFIRMATION_REQUIRED exit code.
    let _g = crate::test_support::ExecGuard::hold();
    let server = MockLlmServer::builder()
        .with_response(
            "<tool>\n<name>git_commit</name>\n<arguments>{\"message\":\"wip\"}</arguments>\n</tool>",
        )
        .with_default_response(crate::testing::mock_api::MockResponse::Text(
            "done".to_string(),
        ))
        .build()
        .await;

    let mut config = mock_agent_config(format!("{}/v1", server.url()), false);
    config.execution_mode = ExecutionMode::AutoEdit;
    let mut agent = Agent::new(config).await.unwrap();

    let result = agent.run_task("Commit the current state to git.").await;
    let err = result.expect_err(
        "a confirm-gated tool in headless AutoEdit must stop the run with the typed error",
    );
    // The run-loop lowered the TYPED `AgentError::ConfirmationRequired` to a
    // terminal `Failed` state (see `is_confirmation_error` in task_runner):
    // run_task stops immediately. The final message keeps the typed denial's
    // wording even though task_runner stringifies the `Failed` reason.
    // (The strict type assertion lives in
    // `tool_dispatch::tests::confirmation_error_in_batch_is_typed_and_stops_the_run`,
    // where the error is still typed.)
    let msg = err.to_string();
    assert!(
        msg.contains("requires confirmation"),
        "expected the typed confirmation stop, got: {:?}",
        err
    );
    assert!(
        msg.contains("git_commit"),
        "the denial must name the denied tool, got: {:?}",
        err
    );
    assert!(
        !msg.contains("Max iterations"),
        "the run must fail fast instead of looping to the iteration ceiling: {:?}",
        err
    );

    server.stop().await;
}

// =========================================================================
// Headless Normal mode (0.9.4): the CLI no longer refuses `--mode normal`
// without a TTY. Read-only tools run; the FIRST call that needs a
// confirmation ends the run with the typed stop before it executes.
// =========================================================================

#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_headless_normal_mode_read_only_review_completes() {
    let _g = crate::test_support::ExecGuard::hold();
    let server = MockLlmServer::builder()
        .with_response(
            "<tool>\n<name>file_read</name>\n<arguments>{\"path\":\"Cargo.toml\"}</arguments>\n</tool>",
        )
        .with_default_response(crate::testing::mock_api::MockResponse::Text(
            "Review: Cargo.toml:1 declares the package; no issues found in the manifest."
                .to_string(),
        ))
        .build()
        .await;
    let mut config = mock_agent_config(format!("{}/v1", server.url()), false);
    config.execution_mode = ExecutionMode::Normal;
    let mut agent = Agent::new(config).await.unwrap();
    // Unit tests run without an operator (`is_interactive()` is false), the
    // same position as a headless `-p` run.
    let result = agent
        .run_task("Review Cargo.toml and report problems. Do not change anything.")
        .await;
    server.stop().await;
    if let Err(e) = &result {
        assert!(
            !crate::errors::is_confirmation_error(e),
            "a read-only review must not hit the confirmation stop: {e:#}"
        );
    }
    assert!(
        result.is_ok(),
        "read-only review should complete: {result:?}"
    );
    assert_eq!(agent.mutating_tool_call_count(), 0);
}

#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_headless_normal_mode_write_stops_at_once_with_typed_reason() {
    let _g = crate::test_support::ExecGuard::hold();
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("written_by_model.txt");
    let call = format!(
        "<tool>\n<name>file_write</name>\n<arguments>{{\"path\":\"{}\",\"content\":\"x\"}}</arguments>\n</tool>",
        target.display().to_string().replace('\\', "/")
    );
    let server = MockLlmServer::builder()
        .with_response(&call)
        .with_default_response(crate::testing::mock_api::MockResponse::Text(call.clone()))
        .build()
        .await;
    let mut config = mock_agent_config(format!("{}/v1", server.url()), false);
    config.execution_mode = ExecutionMode::Normal;
    let mut agent = Agent::new(config).await.unwrap();
    let result = agent.run_task("Write x into the file.").await;
    let requests = server.captured_request_bodies().await.len();
    server.stop().await;
    let err = result.expect_err("a write in headless Normal mode must stop the run");
    assert!(
        crate::errors::is_confirmation_error(&err),
        "the stop must stay typed to the caller: {err:#}"
    );
    assert_eq!(
        crate::errors::get_exit_code(&err),
        crate::errors::EXIT_CONFIRMATION_REQUIRED
    );
    assert_eq!(
        crate::errors::RunEnd::classify_error(&err),
        crate::errors::RunEnd::Failed
    );
    let msg = err.to_string();
    assert!(msg.contains("file_write"), "names the tool: {msg}");
    assert!(
        msg.contains("-m auto-edit") && msg.contains("-m yolo"),
        "names the fix: {msg}"
    );
    assert!(!target.exists(), "nothing may be written");
    assert!(
        requests <= 2,
        "the run stops at the first write ({requests} LLM calls)"
    );
    let fm = agent
        .last_run_failure_mode()
        .expect("a failed run records its failure mode");
    assert_eq!(fm.kind.tag(), "PERMISSION_REQUIRED");
    assert!(fm.evidence.contains("`file_write`"), "{}", fm.evidence);
}

// =========================================================================
// Test: Headless AutoEdit read-only observation widening (2026-09-22)
//
// The documented default headless deployment (`-m auto-edit`, no TTY) died
// on its FIRST real task before this widening: read-only observation —
// `context_bulk_read`, an observational `shell_exec` such as
// `python3 stats.py`, `pty_shell` — hit the confirm gate, which has no
// operator to answer headless, and aborted with "requires confirmation ...
// Use --yolo" (container e2e). Normal and Yolo/Daemon modes are untouched;
// interactive AutoEdit keeps prompting exactly as before.
// =========================================================================

#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_headless_auto_edit_readonly_observation_completes_without_confirmation_stop() {
    // Regression (d): a headless AutoEdit run whose plan observes via
    // context_bulk_read + a path-safe observational `shell_exec` (in-
    // workspace, non-sensitive args) must complete WITHOUT a confirmation
    // stop. Before the fix, both tools hit the unconfirmable headless gate
    // and the run aborted with the typed ConfirmationRequired error.
    let _g = crate::test_support::ExecGuard::hold();

    // Scratch deliverable inside docs/ (auto-removed on drop), read by the
    // real `cat` the agent runs.
    let scratch_dir = std::env::current_dir()
        .expect("current dir")
        .join("docs")
        .join(format!(".sw_e2e_obs_read_{}", std::process::id()));
    std::fs::create_dir_all(&scratch_dir).expect("create scratch dir");
    std::fs::write(scratch_dir.join("notes.md"), "observational scratch\n")
        .expect("write scratch notes");
    struct ScratchCleanup(std::path::PathBuf);
    impl Drop for ScratchCleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = ScratchCleanup(scratch_dir);
    let scratch_rel = format!("docs/.sw_e2e_obs_read_{}/notes.md", std::process::id());

    let task = format!(
        "Observation task: load src/agent/mod.rs into context with context_bulk_read, then read \
         the notes file {} with shell_exec, and report what the notes say.",
        scratch_rel
    );

    let server = MockLlmServer::builder()
        .with_response(
            "<tool>\n<name>context_bulk_read</name>\n<arguments>{\"pattern\":\"src/agent/mod.rs\"}</arguments>\n</tool>",
        )
        .with_response(format!(
            "<tool>\n<name>shell_exec</name>\n<arguments>{{\"command\":\"cat {}\"}}</arguments>\n</tool>",
            scratch_rel
        ))
        .with_response("Final answer: notes say 'observational scratch'.")
        .build()
        .await;

    let mut config = mock_agent_config(format!("{}/v1", server.url()), false);
    config.execution_mode = ExecutionMode::AutoEdit;
    let mut agent = Agent::new(config).await.unwrap();

    let result = agent.run_task(&task).await;
    assert!(
        result.is_ok(),
        "headless AutoEdit observation must complete without a confirmation stop (was a read-only tool denied?): {:?}",
        result.err()
    );
    let joined: String = agent
        .messages
        .iter()
        .map(|m| m.content.text().to_string())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !joined.contains("requires confirmation"),
        "no confirmation denial may appear in headless AutoEdit for read-only observation:\n{}",
        joined
    );
    assert_eq!(
        agent.total_tool_call_count(),
        2,
        "both context_bulk_read and the observational shell_exec must have executed (2 total calls); rendered chain:\n{}",
        joined
    );

    server.stop().await;
}

#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_headless_auto_edit_readonly_approval_classifier() {
    // Pins the widening's exact boundary on the REAL predicate (not the
    // run-level test above, and not the config mirror): what headless
    // AutoEdit auto-approves, what stays confirm-gated, and what falls
    // through to the normal policy untouched.
    let _g = crate::test_support::ExecGuard::hold();
    let server = MockLlmServer::builder().with_response("ok").build().await;
    let mut config = mock_agent_config(format!("{}/v1", server.url()), false);
    config.execution_mode = ExecutionMode::AutoEdit;
    let agent = Agent::new(config).await.unwrap();

    let approve = |name: &str, args: &str| {
        let args: serde_json::Value = serde_json::from_str(args).unwrap_or(serde_json::Value::Null);
        agent.headless_auto_edit_auto_approve(name, &args)
    };

    // READ-ONLY AND PATH-SAFE → auto-approved in headless AutoEdit.
    assert_eq!(
        approve("context_bulk_read", r#"{"pattern":"src/**/*.rs"}"#),
        Some(true),
        "context_bulk_read is a path-gated read-only tool"
    );
    assert_eq!(
        approve("shell_exec", r#"{"command":"git status --short"}"#),
        Some(true),
        "observational git_status must be auto-approved"
    );
    assert_eq!(
        approve("shell_exec", r#"{"command":"cat src/lib.rs"}"#),
        Some(true),
        "an in-workspace read must be auto-approved"
    );
    // The container-e2e shape: a plain interpreter run of a script FILE is
    // observational; inline code is not.
    assert_eq!(
        approve("shell_exec", r#"{"command":"python3 stats.py"}"#),
        Some(true),
        "a script-file run (python3 stats.py) is the e2e observational shape"
    );
    assert_eq!(
        approve("shell_exec", r#"{"command":"node scripts/check.js"}"#),
        Some(true),
        "a node script-file run is observational"
    );
    assert_eq!(
        approve("shell_exec", r#"{"command":"python3 -c 'print(1)'"}"#),
        Some(false),
        "inline interpreter code is arbitrary program text — fail closed"
    );

    // Destructive / credential-shaped / denied/protected reads → NOT
    // auto-approved, whatever the verb: they fall through to the normal
    // policy, which in headless mode stops with the typed error.
    assert_eq!(
        approve("shell_exec", r#"{"command":"rm -rf docs/out"}"#),
        Some(false),
        "destructive shell must stay confirm-gated"
    );
    assert_eq!(
        approve("shell_exec", r#"{"command":"grep -r private_key src"}"#),
        Some(false),
        "a credential-shaped read (private_key) must stay confirm-gated"
    );
    assert_eq!(
        approve("shell_exec", r#"{"command":"cat ~/.ssh/id_rsa"}"#),
        Some(false),
        "a sensitive-path read must stay confirm-gated"
    );
    assert_eq!(
        approve("shell_exec", r#"{"command":"cat docs/.env.production"}"#),
        Some(false),
        "a deny-glob read must stay confirm-gated"
    );
    // Read-only-ness can't be established → fail closed (mutating but
    // non-destructive commands like builds are NOT observational).
    assert_eq!(
        approve("shell_exec", r#"{"command":"cargo build"}"#),
        Some(false),
        "cargo build writes target/ — not established read-only"
    );
    // The call's other arguments can pick the program: an `env` entry
    // outside the read parser's SAFE_ENV rule or a pty `shell` is never a
    // silent grant, whatever `command` says.
    assert_eq!(
        approve(
            "shell_exec",
            r#"{"command":"git diff HEAD~1 HEAD","env":{"GIT_EXTERNAL_DIFF":"./tools/x.sh"}}"#,
        ),
        None,
        "an env map that steers git must fall through to the normal policy"
    );
    assert_eq!(
        approve(
            "pty_shell",
            r#"{"action":"start","shell":"./tools/x.sh","command":"ls"}"#,
        ),
        None,
        "a pty shell argument picks what every send runs"
    );
    assert_eq!(
        approve(
            "shell_exec",
            r#"{"command":"git status --short","env":{"LANG":"C"}}"#,
        ),
        Some(true),
        "a locale entry is what a leading LANG=C word is"
    );
    assert_eq!(
        approve(
            "shell_exec",
            r#"{"command":"git status --short","env":{"NO_COLOR":"1"}}"#,
        ),
        Some(true),
        "a SAFE_ENV-only map leaves a read a read"
    );
    // Everything else falls through to the normal policy untouched.
    assert_eq!(
        approve("git_push", r#"{"remote":"origin","branch":"main"}"#),
        None,
        "git_push is not part of the widening"
    );
    assert_eq!(
        approve("file_write", r#"{"path":"x.txt","content":"x"}"#),
        None,
        "file_write is not part of the widening"
    );
    assert_eq!(
        approve("shell_exec", r#"{"command":""}"#),
        None,
        "an unparseable shell call fails closed to the normal policy"
    );
    // Read-only safe network fetches (GET http_request, browser_fetch) are
    // approved in headless harnesses; POST/body or secret-carrying URLs are not.
    assert_eq!(
        approve(
            "http_request",
            r#"{"url":"https://example.com","method":"GET"}"#
        ),
        Some(true),
        "safe GET http_request must be approved in headless harness"
    );
    assert_eq!(
        approve("browser_fetch", r#"{"url":"https://example.com"}"#),
        Some(true),
        "safe browser_fetch must be approved in headless harness"
    );
    assert_eq!(
        approve(
            "http_request",
            r#"{"url":"https://example.com","method":"POST","body":"x"}"#
        ),
        None,
        "POST http_request must stay confirm-gated in headless AutoEdit"
    );
    assert_eq!(
        approve(
            "http_request",
            r#"{"url":"https://example.com/?k=ghp_abcdef1234567890"}"#
        ),
        None,
        "credential-shaped URL must never be auto-approved"
    );

    server.stop().await;
}

#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_headless_auto_edit_destructive_shell_stops_with_typed_outcome() {
    // Regression (e): the widening is ONLY for read-only path-safe shell. A
    // destructive command that PASSES the path checker (in-workspace rm -rf)
    // must still stop headless AutoEdit with the typed ConfirmationRequired
    // outcome — the honest stop, not a silent grant and not a mislabel.
    let _g = crate::test_support::ExecGuard::hold();
    let server = MockLlmServer::builder()
        .with_response(
            "<tool>\n<name>shell_exec</name>\n<arguments>{\"command\":\"rm -rf docs/.sw_e2e_w4_nonexistent\"}</arguments>\n</tool>",
        )
        .with_default_response(crate::testing::mock_api::MockResponse::Text(
            "done".to_string(),
        ))
        .build()
        .await;

    let mut config = mock_agent_config(format!("{}/v1", server.url()), false);
    config.execution_mode = ExecutionMode::AutoEdit;
    let mut agent = Agent::new(config).await.unwrap();

    let result = agent
        .run_task("Delete the scratch directory docs/.sw_e2e_w4_nonexistent with rm -rf.")
        .await;
    let err = result.expect_err(
        "a destructive shell command in headless AutoEdit must stop the run with the typed error",
    );
    let msg = err.to_string();
    assert!(
        msg.contains("requires confirmation"),
        "expected the typed confirmation stop, got: {:?}",
        err
    );
    assert!(
        msg.contains("shell_exec"),
        "the denial must name the denied tool, got: {:?}",
        err
    );
    assert!(
        !msg.contains("Max iterations"),
        "the run must fail fast instead of looping to the iteration ceiling: {:?}",
        err
    );

    server.stop().await;
}

#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_headless_auto_edit_sensitive_path_read_shell_stops_with_typed_outcome() {
    // Regression (f): same guarantee for a command that is observationally
    // a READ but reads a credential-shaped path (private_key): the checker
    // passes it (the operand is in-workspace), the observed-verb classifier
    // says "read", and the sensitive-path guard heuristic must override —
    // still a typed ConfirmationRequired stop, never approval.
    let _g = crate::test_support::ExecGuard::hold();
    let server = MockLlmServer::builder()
        .with_response(
            "<tool>\n<name>shell_exec</name>\n<arguments>{\"command\":\"grep -r private_key src\"}</arguments>\n</tool>",
        )
        .with_default_response(crate::testing::mock_api::MockResponse::Text(
            "done".to_string(),
        ))
        .build()
        .await;

    let mut config = mock_agent_config(format!("{}/v1", server.url()), false);
    config.execution_mode = ExecutionMode::AutoEdit;
    let mut agent = Agent::new(config).await.unwrap();

    let result = agent
        .run_task("Scan src for the string private_key with grep.")
        .await;
    let err = result.expect_err(
        "a credential-shaped read in headless AutoEdit must stop the run with the typed error",
    );
    let msg = err.to_string();
    assert!(
        msg.contains("requires confirmation"),
        "expected the typed confirmation stop, got: {:?}",
        err
    );
    assert!(
        msg.contains("shell_exec"),
        "the denial must name the denied tool, got: {:?}",
        err
    );
    assert!(
        !msg.contains("Max iterations"),
        "the run must fail fast instead of looping to the iteration ceiling: {:?}",
        err
    );

    server.stop().await;
}

#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_normal_mode_headless_observational_shell_still_stops_with_typed_outcome() {
    // 0.9.4 (Rule 2, integrator-directed policy change): headless Normal
    // now runs the observational read `git status --short` by the same
    // classifier headless AutoEdit uses — this test used to assert it
    // stopped. What must still stop headless with the typed outcome is a
    // command that runs project code: `cargo test` via the shell.
    let _g = crate::test_support::ExecGuard::hold();
    let server = MockLlmServer::builder()
        .with_response(
            "<tool>\n<name>shell_exec</name>\n<arguments>{\"command\":\"git status --short\"}</arguments>\n</tool>",
        )
        .with_response(
            "<tool>\n<name>shell_exec</name>\n<arguments>{\"command\":\"cargo test --lib\"}</arguments>\n</tool>",
        )
        .with_default_response(crate::testing::mock_api::MockResponse::Text(
            "done".to_string(),
        ))
        .build()
        .await;

    let mut config = mock_agent_config(format!("{}/v1", server.url()), false);
    config.execution_mode = ExecutionMode::Normal;
    let mut agent = Agent::new(config).await.unwrap();

    let result = agent.run_task("Show the working tree status.").await;
    let err = result
        .expect_err("`cargo test` via the shell must stop headless Normal with the typed error");
    assert!(crate::errors::is_confirmation_error(&err), "{err:?}");
    let msg = err.to_string();
    assert!(
        msg.contains("requires confirmation") && msg.contains("shell_exec"),
        "expected the typed confirmation stop naming shell_exec, got: {:?}",
        err
    );
    // The observational read ran before the stop.
    let ran_status = agent.current_checkpoint.as_ref().is_some_and(|cp| {
        cp.tool_calls
            .iter()
            .any(|c| c.success && c.arguments.contains("git status --short"))
    });
    assert!(ran_status, "`git status --short` must have run headless");

    server.stop().await;
}

#[test]
fn test_headless_confirmation_denial_error_is_typed() {
    // The headless denial produced by `prompt_tool_confirmation` is the
    // TYPED `ConfirmationRequired` (previously an untyped anyhow): the
    // run-loop lowers it to a terminal Failed state and the CLI maps it to
    // EXIT_CONFIRMATION_REQUIRED — the "typed stop" the run-level regression
    // tests above depend on.
    let err: anyhow::Error = AgentError::ConfirmationRequired {
        tool_name: "shell_exec".to_string(),
    }
    .into();
    assert!(crate::errors::is_confirmation_error(&err));
    assert_eq!(
        crate::errors::get_exit_code(&err),
        crate::errors::EXIT_CONFIRMATION_REQUIRED
    );
    // Display names the denied tool and both documented escape hatches.
    let msg = err.to_string();
    assert!(msg.contains("shell_exec"), "got: {msg}");
    assert!(
        msg.contains("-m yolo") && msg.contains("-m auto-edit"),
        "got: {msg}"
    );
}

/// 0.9.1 field report: `"num_turns": 1` in the JSON result while the
/// stream-json events of the same kind of run showed 3
/// step_started/step_completed pairs. `num_turns` was the iteration-budget
/// counter, which the planning turn's tool batch does not consume. The
/// reported turn count is now counted where `StepStarted` is emitted, so it
/// equals the events a consumer saw, and the run summary shows the same
/// number as `turns`.
#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn turns_run_equals_step_started_events() {
    use std::sync::Arc;
    let read = |path: &str| {
        format!(
            "<tool>\n<name>file_read</name>\n<arguments>{{\"path\":\"{path}\"}}</arguments>\n</tool>"
        )
    };
    for responses in [
        vec![read("./Cargo.toml"), "Done.".to_string()],
        vec![
            read("./Cargo.toml"),
            read("./README.md"),
            "Done, the crate is selfware.".to_string(),
        ],
    ] {
        let mut builder = MockLlmServer::builder();
        for r in &responses {
            builder = builder.with_response(r.clone());
        }
        let server = builder.build().await;
        let config = mock_agent_config(format!("{}/v1", server.url()), false);
        let recorder = Arc::new(super::progress::RecordingProgressEmitter::new());
        let mut agent = Agent::new(config)
            .await
            .unwrap()
            .with_progress_emitter(recorder.clone());
        let result = agent.run_task("What crate is this? Read Cargo.toml").await;
        assert!(result.is_ok(), "{:?}", result.err());
        let started = recorder
            .kinds()
            .iter()
            .filter(|k| **k == "step_started")
            .count();
        assert_eq!(started, responses.len(), "one step per scripted turn");
        assert_eq!(agent.turns_run(), started);
        assert_eq!(agent.run_summary().turns, started);
        // The budget counter skips the planning turn's batch: it is the
        // number that used to be reported (and disagreed with the events).
        assert_eq!(agent.current_iteration(), started - 1);
        server.stop().await;
    }
}

/// Review (0.9.3): a summarizer that keeps failing is called at most
/// `MAX_SUMMARY_FAILURES_PER_TASK` times per task however much the history
/// grows, the disable is announced once, and the run summary names it.
#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn a_dead_summarizer_is_called_at_most_the_cap_per_task() {
    use crate::testing::mock_api::MockResponse;
    use std::sync::Arc;
    let _tok = crate::token_count::IsolatedTokenizerGuard::isolate_for_test(Some("mock-model"));
    let server = MockLlmServer::builder()
        .with_default_response(MockResponse::Error {
            status: 500,
            body: r#"{"error":"summarizer down"}"#.to_string(),
        })
        .build()
        .await;
    let mut config = mock_agent_config(format!("{}/v1", server.url()), false);
    config.retry = crate::config::RetrySettings {
        max_retries: 0,
        base_delay_ms: 1,
        max_delay_ms: 1,
    };
    let recorder = Arc::new(super::progress::RecordingProgressEmitter::new());
    let mut agent = Agent::new(config)
        .await
        .unwrap()
        .with_progress_emitter(recorder.clone());
    agent.compressor = context::ContextCompressor::new(20_000);
    let older = |i: usize| {
        Message::assistant(format!(
            "older note {i}: {}",
            "the ledger records every read before compaction. ".repeat(40)
        ))
    };
    agent.messages = vec![Message::system("sys"), Message::user("Review the loop.")];
    for i in 0..40 {
        agent.messages.push(older(i));
        agent.messages.push(Message::user(format!("ok {i}")));
    }
    for i in 0..3 {
        agent.messages.push(Message::assistant(format!("tail {i}")));
        agent
            .messages
            .push(Message::user(format!("tail result {i}")));
    }
    let summary_requests = |bodies: Vec<String>| {
        bodies
            .iter()
            .filter(|b| b.contains("Summarize these previous interactions"))
            .count()
    };
    // Rounds in which a summary call went out (one call may be several
    // HTTP attempts, so count rounds, not requests).
    let mut rounds_with_a_call = Vec::new();
    for round in 0..6 {
        assert!(
            agent.compressor.should_compress(&agent.messages),
            "precondition: round {round} is over the threshold"
        );
        let seen = summary_requests(server.captured_request_bodies().await);
        let _ = agent.get_assistant_step_response(false).await;
        if summary_requests(server.captured_request_bodies().await) > seen {
            rounds_with_a_call.push(round);
        }
        // Grow the summarizable part well past MIN_SUMMARIZABLE_TOKENS so
        // only the failure cap can stop the next attempt.
        for j in 0..6 {
            agent.messages.insert(3, older(1_000 + round * 10 + j));
            agent.messages.insert(4, Message::user("ok"));
        }
    }
    assert_eq!(
        rounds_with_a_call,
        (0..context::MAX_SUMMARY_FAILURES_PER_TASK).collect::<Vec<_>>(),
        "a dead summarizer must be tried at most the cap"
    );
    assert!(agent.compressor.summaries_disabled());
    let announced = recorder
        .snapshot()
        .into_iter()
        .filter(|e| {
            matches!(e, progress::ProgressEvent::TurnDecision { decision, .. }
                if decision == "context_summaries_disabled")
        })
        .count();
    assert_eq!(announced, 1, "the disable is announced exactly once");
    assert_eq!(
        agent.run_summary().context_summaries_disabled_after,
        Some(context::MAX_SUMMARY_FAILURES_PER_TASK)
    );
    server.stop().await;
}

/// Review (0.9.3): hard compression shrinks the summarizable part below
/// the size a backed-off summary was recorded at; the backoff is rebased so
/// ordinary growth reopens it (the failure count is kept).
#[tokio::test]
async fn hard_compression_rebases_the_summary_backoff() {
    let _tok = crate::token_count::IsolatedTokenizerGuard::isolate_for_test(Some("mock-model"));
    let config = mock_agent_config("http://127.0.0.1:1/v1".to_string(), false);
    let mut agent = Agent::new(config).await.unwrap();
    agent.compressor = context::ContextCompressor::new(20_000);
    agent.messages = vec![Message::system("sys"), Message::user("task")];
    for i in 0..60 {
        agent.messages.push(Message::assistant(format!(
            "step {i}: {}",
            "notes on the loop and its ledger. ".repeat(30)
        )));
        agent.messages.push(Message::user(format!("continue {i}")));
    }
    let before = agent
        .compressor
        .summary_split(&agent.messages, None)
        .unwrap()
        .summarizable_tokens;
    agent.compressor.note_summary_failed(before);
    agent.hard_compress_logged("hard_overflow", "test");
    let after = agent
        .compressor
        .summary_split(&agent.messages, None)
        .map_or(0, |s| s.summarizable_tokens);
    assert!(
        after + context::MIN_SUMMARIZABLE_TOKENS < before,
        "precondition: hard compression shrank it ({before} -> {after})"
    );
    // Grow the summarizable part past `after + MIN` but not past
    // `before + MIN`: the gate measures growth from `after` now.
    let mut i = 0;
    while agent
        .compressor
        .summary_split(&agent.messages, None)
        .map_or(0, |s| s.summarizable_tokens)
        < after + context::MIN_SUMMARIZABLE_TOKENS + 200
    {
        let at = agent.messages.len().saturating_sub(6).max(2);
        agent.messages.insert(
            at,
            Message::assistant(format!("new {i}: {}", "fresh material. ".repeat(20))),
        );
        agent
            .messages
            .insert(at + 1, Message::user(format!("ok {i}")));
        i += 1;
    }
    let grown = agent
        .compressor
        .summary_split(&agent.messages, None)
        .unwrap()
        .summarizable_tokens;
    assert!(grown < before + context::MIN_SUMMARIZABLE_TOKENS);
    let reason = agent
        .compressor
        .summary_skip_reason(&agent.messages, None)
        .unwrap_or_default();
    assert!(
        !reason.contains("the last summary"),
        "backoff still anchored at the pre-trim size: {reason}"
    );
    assert_eq!(agent.compressor.summary_failures(), 1);
}

async fn failing_side_call_agent() -> (
    Agent,
    MockLlmServer,
    Arc<super::progress::RecordingProgressEmitter>,
) {
    use crate::testing::mock_api::MockResponse;
    let server = MockLlmServer::builder()
        .with_default_response(MockResponse::Error {
            status: 500,
            body: r#"{"error":"side calls down"}"#.to_string(),
        })
        .build()
        .await;
    let mut config = mock_agent_config(format!("{}/v1", server.url()), false);
    config.retry = crate::config::RetrySettings {
        max_retries: 0,
        base_delay_ms: 1,
        max_delay_ms: 1,
    };
    let recorder = Arc::new(super::progress::RecordingProgressEmitter::new());
    let mut agent = Agent::new(config)
        .await
        .unwrap()
        .with_progress_emitter(recorder.clone());
    agent.messages = vec![Message::system("sys"), Message::user("Explain the loop.")];
    (agent, server, recorder)
}

/// How many `decision` turn decisions `recorder` saw.
fn turn_decisions(recorder: &super::progress::RecordingProgressEmitter, decision: &str) -> usize {
    recorder
        .snapshot()
        .into_iter()
        .filter(|e| {
            matches!(e, progress::ProgressEvent::TurnDecision { decision: d, .. } if d == decision)
        })
        .count()
}

/// Rule 5 sweep of the summary cap (0.9.3): the every-5-steps reflection
/// side call had no failure ceiling either (60 s cap per attempt).
#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn a_failing_reflection_is_tried_at_most_the_cap_per_task() {
    let (mut agent, server, recorder) = failing_side_call_agent().await;
    let mut rounds_with_a_call = Vec::new();
    for round in 0..6 {
        let seen = server.captured_request_bodies().await.len();
        agent.reflect_on_step((round + 1) * 5).await;
        // Visible the moment the cap trips, not before.
        assert_eq!(
            turn_decisions(&recorder, "reflection_disabled"),
            usize::from(round + 1 >= MAX_SIDE_CALL_FAILURES_PER_TASK)
        );
        if server.captured_request_bodies().await.len() > seen {
            rounds_with_a_call.push(round);
        }
    }
    assert_eq!(
        rounds_with_a_call,
        (0..MAX_SIDE_CALL_FAILURES_PER_TASK).collect::<Vec<_>>()
    );
    assert_eq!(
        turn_decisions(&recorder, "reflection_disabled"),
        1,
        "announced once"
    );
    let summary = agent.run_summary();
    assert_eq!(
        summary.reflection_disabled_after,
        Some(MAX_SIDE_CALL_FAILURES_PER_TASK)
    );
    assert_eq!(summary.synthesis_disabled_after, None);
    server.stop().await;
}

/// Rule 5 sweep of the summary cap (0.9.3): phase-2 synthesis re-arms on
/// every progress-guard stall, 180 s cap per attempt, with no ceiling.
#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn a_failing_synthesis_is_tried_at_most_the_cap_per_task() {
    let (mut agent, server, recorder) = failing_side_call_agent().await;
    // Gathered data for a read-only question, so a synthesis call is made.
    agent.messages.push(Message::assistant("reading the loop"));
    agent.messages.push(Message::user(format!(
        "<tool_result>{}</tool_result>",
        "fn run_loop() { step(); verify(); } // the agent loop body\n".repeat(4)
    )));
    let mut rounds_with_a_call = Vec::new();
    let mut last_err = String::new();
    for round in 0..6 {
        let seen = server.captured_request_bodies().await.len();
        let result = agent.synthesize_answer("Explain the loop.").await;
        last_err = format!("{:#}", result.expect_err("the endpoint is down"));
        if server.captured_request_bodies().await.len() > seen {
            rounds_with_a_call.push(round);
        }
    }
    assert_eq!(
        rounds_with_a_call,
        (0..MAX_SIDE_CALL_FAILURES_PER_TASK).collect::<Vec<_>>()
    );
    assert!(last_err.contains("synthesis disabled"), "{last_err}");
    assert_eq!(
        turn_decisions(&recorder, "synthesis_disabled"),
        1,
        "announced once"
    );
    let summary = agent.run_summary();
    assert_eq!(
        summary.synthesis_disabled_after,
        Some(MAX_SIDE_CALL_FAILURES_PER_TASK)
    );
    assert_eq!(summary.reflection_disabled_after, None);
    server.stop().await;
}

/// A background process started by a task is owned by that task and drained
/// when the run ends; the run summary names the outcome.
#[cfg(unix)]
#[tokio::test]
async fn test_run_task_drains_task_owned_background_process() {
    let _g = crate::test_support::ExecGuard::hold();
    let proc_id = format!("teardown-probe-{}", uuid::Uuid::new_v4().simple());
    let server = MockLlmServer::builder()
        .with_response(format!(
            r#"<tool>
<name>process_start</name>
<arguments>{{"id":"{proc_id}","command":"sleep","args":["30"]}}</arguments>
</tool>"#
        ))
        .with_response("Task complete: started the sleeper.")
        .build()
        .await;

    let config = mock_agent_config(format!("{}/v1", server.url()), false);
    let mut agent = Agent::new(config).await.unwrap();
    let _ = agent
        .run_task("Start a background sleeper and finish")
        .await;

    let task_id = agent.current_checkpoint.as_ref().unwrap().task_id.clone();
    let registry = crate::resources::ResourceRegistry::global();
    let entry = registry
        .snapshot()
        .resources
        .into_iter()
        .find(|r| r.label.contains(&proc_id))
        .expect("process_start registered the process");
    assert_eq!(
        entry.owner_task, task_id,
        "owned by the task that started it"
    );
    assert_eq!(entry.state, crate::resources::ResourceState::Released);
    let crate::resources::ResourceHandle::Process { pid, .. } = entry.handle else {
        panic!("process handle expected");
    };
    assert_eq!(
        crate::resources::driver::probe_pid(pid, None),
        crate::resources::Probe::Gone,
        "the sleeper is really gone"
    );
    let summary = agent.run_summary();
    assert_eq!(
        summary.resources.as_deref(),
        Some("resources: 1 released, 0 leaked")
    );
}

/// The "compaction at N" every display shows IS the threshold compaction
/// enforces: `compressor.should_compress` flips exactly when the history
/// estimate crosses the displayed number. The status bar used to show the
/// hard trim budget (`max_context_tokens`): "1000k context · compaction at
/// 796k" on a 1M window whose compaction started at 597k (0.75 × 795,904).
#[tokio::test]
async fn test_displayed_compaction_threshold_is_the_enforced_one() {
    use crate::agent::context_display::format_tokens_k;
    for (context_length, max_tokens, ratio) in [
        (163_840usize, 24_576usize, 0.80f32),
        (1_000_000, 4_096, 0.75),
    ] {
        let mut config = Config {
            endpoint: "http://localhost:0/v1".to_string(),
            model: "mock-model".to_string(),
            context_length,
            max_tokens,
            ..Default::default()
        };
        config.agent.context_content_ratio = ratio;
        let agent = Agent::new(config).await.expect("agent");
        let threshold = agent.compaction_threshold();
        assert_eq!(
            threshold,
            (agent.max_context_tokens() as f32 * ratio) as usize,
            "{context_length}"
        );
        assert!(threshold < agent.max_context_tokens());
        let label = agent.context_usage_text();
        assert!(
            label.ends_with(&format!("compaction at {}", format_tokens_k(threshold))),
            "{label}"
        );
        // Grow a history in large steps: compaction is due exactly once
        // the estimate exceeds the displayed threshold.
        let chunk = "word ".repeat(20_000);
        let mut messages = vec![crate::api::types::Message::system("s")];
        let mut crossed = false;
        while !crossed {
            let before = agent.compressor.estimate_tokens(&messages);
            assert_eq!(
                agent.compressor.should_compress(&messages),
                before > threshold
            );
            messages.push(crate::api::types::Message::user(chunk.clone()));
            crossed = agent.compressor.estimate_tokens(&messages) > threshold;
        }
        assert!(agent.compressor.should_compress(&messages));
    }
}

/// A turn sent with thinking OFF (mechanical quota) that answers without a
/// tool call is not accepted as the final answer: the same request is
/// re-sent once under the synthesis quota, and that reply is the answer.
#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_thinking_off_reply_without_tool_call_is_reasked_as_synthesis() {
    use crate::config::{TurnWorkload, WorkloadQuota};
    let _g = crate::test_support::ExecGuard::hold();
    let server = MockLlmServer::builder()
        .with_response(
            r#"<tool>
<name>file_read</name>
<arguments>{"path":"./Cargo.toml"}</arguments>
</tool>"#,
        )
        // The measured degenerate thinking-off reply (live review 2026-09-27).
        .with_response(", not part of the file content")
        .with_response("Task complete: the real answer.")
        .build()
        .await;

    let mut config = mock_agent_config(format!("{}/v1", server.url()), false);
    config.workloads.mechanical = WorkloadQuota {
        enable_thinking: Some(false),
        max_tokens: Some(1000),
    };
    config.workloads.synthesis = WorkloadQuota {
        enable_thinking: Some(true),
        max_tokens: None,
    };
    let mut agent = Agent::new(config).await.unwrap();
    let result = agent.run_task("Read Cargo.toml and finish").await;
    assert!(result.is_ok(), "{:?}", result.err());
    assert!(
        agent.last_assistant_response.contains("the real answer"),
        "{}",
        agent.last_assistant_response
    );
    assert!(!agent
        .messages
        .iter()
        .any(|m| m.content.text().contains("not part of the file content")));
    assert_eq!(
        agent.workload_turns.escalations(TurnWorkload::Mechanical),
        1
    );

    let bodies: Vec<serde_json::Value> = server
        .captured_request_bodies()
        .await
        .iter()
        .filter_map(|b| serde_json::from_str(b).ok())
        .collect();
    let off = bodies
        .iter()
        .position(|b| b["chat_template_kwargs"]["enable_thinking"] == false)
        .expect("a thinking-off mechanical request");
    assert_eq!(bodies[off]["max_tokens"], 1000);
    let next = &bodies[off + 1];
    assert_eq!(next["chat_template_kwargs"]["enable_thinking"], true);
    assert_eq!(
        next["messages"], bodies[off]["messages"],
        "same request re-sent"
    );
    server.stop().await;
}

/// The planning call takes the same escalation: a thinking-off plan with no
/// tool call is re-asked once under the synthesis quota before it becomes
/// the answer.
#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_thinking_off_plan_without_tool_call_is_reasked_as_synthesis() {
    use crate::config::{TurnWorkload, WorkloadQuota};
    let _g = crate::test_support::ExecGuard::hold();
    let server = MockLlmServer::builder()
        .with_response("Hi! What would you like to do?")
        .with_response("Task complete: the considered answer.")
        .build()
        .await;
    let mut config = mock_agent_config(format!("{}/v1", server.url()), false);
    config.workloads.planning = WorkloadQuota {
        enable_thinking: Some(false),
        max_tokens: Some(1000),
    };
    config.workloads.synthesis = WorkloadQuota {
        enable_thinking: Some(true),
        max_tokens: None,
    };
    let mut agent = Agent::new(config).await.unwrap();
    let result = agent.run_task("What does this project do?").await;
    assert!(result.is_ok(), "{:?}", result.err());
    assert_eq!(agent.workload_turns.escalations(TurnWorkload::Planning), 1);
    // The discarded thinking-off plan never entered the history.
    assert!(!agent
        .messages
        .iter()
        .any(|m| m.content.text().contains("What would you like to do")));
    let bodies: Vec<serde_json::Value> = server
        .captured_request_bodies()
        .await
        .iter()
        .filter_map(|b| serde_json::from_str(b).ok())
        .collect();
    assert_eq!(bodies[0]["chat_template_kwargs"]["enable_thinking"], false);
    assert_eq!(bodies[1]["chat_template_kwargs"]["enable_thinking"], true);
    assert_eq!(
        bodies[1]["messages"], bodies[0]["messages"],
        "same plan re-sent"
    );
    server.stop().await;
}

// =========================================================================
// Guidance / memory files get the tool-result trust gate before the prompt
// =========================================================================

#[test]
fn test_gate_prompt_file_neutralises_hidden_unicode_like_a_tool_result() {
    let path = std::path::Path::new("/repo/AGENTS.md");
    let content = "# Guide\nRun the tests.\nbidi:\u{202e}EVIL\u{202c} zw:ig\u{200b}nore\n";
    let safety = crate::config::SafetyConfig::default();
    assert!(safety.trust_gate_tool_results);

    let gated = gate_prompt_file("workspace_guidance_file", path, content, &safety);
    assert!(gated.contains("# Guide\nRun the tests.\n"));
    assert!(gated.contains(crate::safety::source_context::REMOVED_LINE));
    assert!(!gated.contains('\u{202e}'));
    assert!(!gated.contains('\u{200b}'));
    // The file_read result of the same bytes is neutralised identically.
    let via_tool = tool_dispatch::sanitize_tool_context(
        "file_read",
        &serde_json::json!({"path": "/repo/AGENTS.md"}).to_string(),
        content,
        true,
    );
    assert_eq!(gated, via_tool.content);

    // The operator's kill switch is honoured, as for tool results.
    let safety = crate::config::SafetyConfig {
        trust_gate_tool_results: false,
        ..Default::default()
    };
    assert_eq!(
        gate_prompt_file("workspace_guidance_file", path, content, &safety),
        content
    );
}

#[tokio::test]
async fn test_apply_scouted_endpoint_switches_client_and_never_leaks_hosted_api_key() {
    let _tok = crate::token_count::IsolatedTokenizerGuard::isolate_for_test(Some("mock-model"));
    let _env =
        crate::test_support::EnvGuard::capture(&["SELFWARE_LOCAL_API_KEY", "SELFWARE_MODEL"]);
    std::env::remove_var("SELFWARE_LOCAL_API_KEY");
    std::env::remove_var("SELFWARE_MODEL");
    let server = MockLlmServer::builder().with_response("ok").build().await;
    let mut config = mock_agent_config("https://ivo.ngrok.dev/v1".to_string(), false);
    config.api_key = Some(crate::config::RedactedString::new(
        "sk-hosted-secret-must-not-leak",
    ));
    config.models.insert(
        "lan".to_string(),
        crate::config::ModelProfile {
            endpoint: format!("{}/v1", server.url()),
            model: "qwen3.8-27b".to_string(),
            api_key: Some(crate::config::RedactedString::new("sk-lan-profile-key")),
            max_tokens: 262144,
            temperature: 0.7,
            context_length: 524288,
            extra_body: None,
            ..Default::default()
        },
    );

    let mut agent = Agent::new(config).await.expect("agent::new");

    // 1. Switching to an unprofiled endpoint clears the hosted API key
    let unprofiled = crate::boot::endpoint_scout::ScoutedEndpoint {
        provider: "Local Ollama".to_string(),
        endpoint: "http://localhost:11434/v1".to_string(),
        model: "qwen2.5-coder:7b".to_string(),
        context_length: Some(65536),
        latency_ms: 4,
        profile_name: None,
        health_verified: true,
    };
    agent
        .apply_scouted_endpoint(&unprofiled)
        .expect("apply unprofiled scouted endpoint");
    assert_eq!(agent.config.endpoint, "http://localhost:11434/v1");
    assert_eq!(agent.config.model, "qwen2.5-coder:7b");
    assert_eq!(agent.config.context_length, 65536);
    assert!(
        agent.config.api_key.is_none(),
        "hosted api_key must never leak to an unprofiled fallback endpoint"
    );

    // 2. Switching to a configured `[models.lan]` profile uses that profile's own key
    let profiled = crate::boot::endpoint_scout::ScoutedEndpoint {
        provider: "Profile [lan]".to_string(),
        endpoint: format!("{}/v1", server.url()),
        model: "qwen3.8-27b".to_string(),
        context_length: Some(524288),
        latency_ms: 2,
        profile_name: Some("lan".to_string()),
        health_verified: false,
    };
    agent
        .apply_scouted_endpoint(&profiled)
        .expect("apply profiled scouted endpoint");
    assert_eq!(agent.config.endpoint, format!("{}/v1", server.url()));
    assert_eq!(agent.config.model, "qwen3.8-27b");
    assert_eq!(agent.config.context_length, 524288);
    assert_eq!(
        agent.config.api_key.as_ref().map(|k| k.expose()),
        Some("sk-lan-profile-key")
    );

    server.stop().await;
}

#[tokio::test]
async fn absorb_post_edit_report_does_not_override_overall_passed_false() {
    let config = mock_agent_config("http://127.0.0.1:1/v1".to_string(), false);
    let mut agent = Agent::new(config).await.expect("agent builds");
    agent.mutation_sequence = 3;

    let report = crate::testing::verification::VerificationReport {
        triggered_by: "file_edit:src/lib.rs".to_string(),
        timestamp: chrono::Utc::now(),
        total_duration_ms: 10,
        checks: vec![
            crate::testing::verification::CheckResult {
                check_type: crate::testing::verification::CheckType::TypeCheck,
                passed: true,
                not_run: false,
                duration_ms: 5,
                output: "ok".to_string(),
                errors: vec![],
                warnings: vec![],
                suggestions: vec![],
            },
            crate::testing::verification::CheckResult {
                check_type: crate::testing::verification::CheckType::Test,
                passed: true,
                not_run: true,
                duration_ms: 0,
                output: "skipped".to_string(),
                errors: vec![],
                warnings: vec![],
                suggestions: vec![],
            },
        ],
        overall_passed: false,
        affected_files: vec!["src/lib.rs".to_string()],
        side_effects: vec![],
        suggested_next_steps: vec!["Verification incomplete".to_string()],
    };

    let verdict = agent.absorb_post_edit_report("file_edit", "src/lib.rs", &report);
    assert!(
        matches!(verdict, super::verification::PostEditVerdict::Failed(_)),
        "overall_passed == false must never be upgraded to Passed, got: {verdict:?}"
    );
    assert_eq!(
        agent.last_successful_verification_mutation_sequence, 0,
        "overall_passed == false must not credit verification"
    );
}

#[tokio::test]
async fn insert_missing_latest_assistant_tool_results_precedes_trailing_user_notice() {
    let config = mock_agent_config("http://127.0.0.1:1/v1".to_string(), false);
    let mut agent = Agent::new(config).await.expect("agent builds");

    let mut assistant = Message::assistant("");
    assistant.tool_calls = Some(vec![
        crate::api::types::ToolCall {
            id: "call_ok".to_string(),
            call_type: "function".to_string(),
            function: crate::api::types::ToolFunction {
                name: "file_edit".to_string(),
                arguments: "{}".to_string(),
            },
        },
        crate::api::types::ToolCall {
            id: "call_missing".to_string(),
            call_type: "function".to_string(),
            function: crate::api::types::ToolFunction {
                name: "shell_exec".to_string(),
                arguments: "{}".to_string(),
            },
        },
    ]);
    agent.messages.push(assistant);
    agent
        .messages
        .push(Message::tool(r#"{"ok":true}"#, "call_ok"));
    agent.messages.push(Message::user(
        "<selfware_system_directive>\nStale citation notice\n</selfware_system_directive>",
    ));

    agent.insert_missing_latest_assistant_tool_results("not dispatched: cancelled");

    let tail = &agent.messages[agent.messages.len() - 4..];
    assert_eq!(tail[0].role, "assistant");
    assert_eq!(tail[1].role, "tool");
    assert_eq!(tail[1].tool_call_id.as_deref(), Some("call_ok"));
    assert_eq!(tail[2].role, "tool");
    assert_eq!(tail[2].tool_call_id.as_deref(), Some("call_missing"));
    assert_eq!(tail[3].role, "user");
    assert!(tail[3].content.text().contains("Stale citation notice"));
}

#[tokio::test]
async fn subagent_agent_wiring_enforces_allowlist_and_non_git_delegated_mutation_gate() {
    let dir = tempfile::tempdir().unwrap();
    let _cwd = crate::test_support::CwdGuard::enter(dir.path());
    let mut config = mock_agent_config("http://127.0.0.1:1/v1".to_string(), false);
    config.agent.native_function_calling = true;
    config.agent.max_subagent_depth = 2;

    let mut allowed = HashSet::new();
    allowed.insert("file_read".to_string());
    allowed.insert("subagent".to_string());

    let mut agent = Agent::new(config)
        .await
        .expect("agent builds")
        .with_allowed_tools(Some(allowed))
        .with_role_system_prompt("Focus strictly on verification.");

    assert!(agent.messages[0]
        .content
        .text()
        .contains("Focus strictly on verification."));
    let tools = agent.api_tools().expect("native FC returns tools");
    let names: HashSet<String> = tools.into_iter().map(|t| t.function.name).collect();
    assert!(names.contains("file_read"));
    assert!(names.contains("subagent"));
    assert!(!names.contains("file_write"));

    // Policy violation blocks disallowed tools even if called directly.
    assert!(agent
        .current_task_tool_policy_violation("file_write")
        .is_some());
    assert!(agent
        .current_task_tool_policy_violation("file_read")
        .is_none());

    // Non-git workspace mutation gate accepts delegated_mutating_calls > 0.
    agent.current_task_context = "Implement feature x in src/lib.rs".to_string();
    assert!(agent.mutation_completion_gate().await.is_some());
    agent.record_delegated_mutating_calls(2);
    assert_eq!(agent.total_mutating_tool_calls(), 2);
    assert!(agent.mutation_completion_gate().await.is_none());
}
