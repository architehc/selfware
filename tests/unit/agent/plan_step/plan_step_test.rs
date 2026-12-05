use super::*;
use crate::api::types::Message;
use crate::config::{Config, ExecutionMode};
use crate::testing::mock_api::{MockLlmServer, MockToolCall};

// -----------------------------------------------------------------------
// Test helpers
// -----------------------------------------------------------------------

fn mock_agent_config(endpoint: String, streaming: bool) -> Config {
    Config {
        endpoint,
        model: "mock-model".to_string(),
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
        safety: crate::config::SafetyConfig {
            allowed_paths: vec!["./**".to_string(), "/**".to_string()],
            ..Default::default()
        },
        execution_mode: ExecutionMode::Yolo,
        // Scripted mock responses: keep review tasks off the shard reader
        // (as test_support::mock_agent_config does).
        review: crate::config::ReviewConfig {
            shard_reading: false,
            ..Default::default()
        },
        ..Default::default()
    }
}

// -----------------------------------------------------------------------
// Tests for Agent::plan
// -----------------------------------------------------------------------

/// `plan` returns `Ok(true)` when the model response contains XML tool
/// calls — the agent should proceed to the execution phase.
#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_plan_returns_true_when_tool_calls_present() {
    let server = MockLlmServer::builder()
        .with_response(
            r#"<tool>
<name>file_read</name>
<arguments>{"path":"./Cargo.toml"}</arguments>
</tool>"#,
        )
        .build()
        .await;

    let config = mock_agent_config(format!("{}/v1", server.url()), false);
    let mut agent = Agent::new(config).await.unwrap();
    agent.messages.push(Message::user("Read Cargo.toml"));

    let result = agent.plan().await;
    assert!(result.is_ok(), "plan should succeed: {:?}", result.err());
    assert!(
        result.unwrap(),
        "plan should return true when tool calls are present"
    );

    // An assistant message must have been pushed.
    assert!(
        agent.messages.iter().any(|m| m.role == "assistant"),
        "an assistant message should be pushed after planning"
    );

    server.stop().await;
}

/// `plan` returns `Ok(false)` for a plain-text response with no tool
/// calls — the agent should not enter the execution phase.
#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_plan_returns_false_when_no_tool_calls() {
    let server = MockLlmServer::builder()
        .with_response("I'll analyze the codebase and provide recommendations.")
        .build()
        .await;

    let config = mock_agent_config(format!("{}/v1", server.url()), false);
    let mut agent = Agent::new(config).await.unwrap();
    agent.messages.push(Message::user("What do you think?"));

    let result = agent.plan().await;
    assert!(result.is_ok(), "plan should succeed: {:?}", result.err());
    assert!(
        !result.unwrap(),
        "plan should return false when no tool calls are present"
    );

    server.stop().await;
}

/// `plan` pushes exactly one assistant message into `self.messages`.
#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_plan_pushes_exactly_one_assistant_message() {
    let server = MockLlmServer::builder()
        .with_response("Thinking about the task...")
        .build()
        .await;

    let config = mock_agent_config(format!("{}/v1", server.url()), false);
    let mut agent = Agent::new(config).await.unwrap();
    agent.messages.push(Message::user("Hello"));
    let count_before = agent.messages.len();

    let _ = agent.plan().await;

    assert_eq!(
        agent.messages.len(),
        count_before + 1,
        "plan should push exactly one assistant message"
    );
    let last = agent.messages.last().unwrap();
    assert_eq!(last.role, "assistant");
    assert!(last.content.text().contains("Thinking about the task"));

    server.stop().await;
}

/// `plan` propagates API errors and does not push a message on failure.
/// We queue many error responses to exhaust any client-side retry logic.
#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_plan_propagates_api_error_and_no_message_added() {
    let mut builder = MockLlmServer::builder();
    // Queue 20 error responses to exhaust retries.
    for _ in 0..20 {
        builder = builder.with_error(500, r#"{"error":"internal server error"}"#);
    }
    let server = builder.build().await;

    let config = mock_agent_config(format!("{}/v1", server.url()), false);
    let mut agent = Agent::new(config).await.unwrap();
    agent.messages.push(Message::user("Hello"));
    let count_before = agent.messages.len();

    let result = agent.plan().await;
    assert!(result.is_err(), "plan should return error on API failure");

    // No new message should be added on error.
    assert_eq!(
        agent.messages.len(),
        count_before,
        "no new message should be pushed when plan fails with an API error"
    );

    server.stop().await;
}

/// `plan` increments `turn_artifact_seq` by exactly one.
#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_plan_increments_turn_artifact_seq() {
    let server = MockLlmServer::builder()
        .with_response("Planning the approach...")
        .build()
        .await;

    let config = mock_agent_config(format!("{}/v1", server.url()), false);
    let mut agent = Agent::new(config).await.unwrap();
    agent.messages.push(Message::user("Do something"));
    let seq_before = agent.turn_artifact_seq;

    let _ = agent.plan().await;

    assert_eq!(
        agent.turn_artifact_seq,
        seq_before + 1,
        "plan should increment turn_artifact_seq by exactly 1"
    );

    server.stop().await;
}

/// `plan` accumulates token-usage metadata from the API response into
/// `cumulative_token_usage`.
#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_plan_accumulates_token_usage_from_metadata() {
    let server = MockLlmServer::builder()
        .with_usage(4_200, 5, 4_205)
        .with_response("Analyzing...")
        .build()
        .await;

    let config = mock_agent_config(format!("{}/v1", server.url()), false);
    let mut agent = Agent::new(config).await.unwrap();
    agent.messages.push(Message::user("Analyze the project"));

    let input_before = agent.cumulative_token_usage.input;
    let output_before = agent.cumulative_token_usage.output;

    let _ = agent.plan().await;

    assert_eq!(
        agent.cumulative_token_usage.input,
        input_before + 4_200,
        "plan should accumulate prompt_tokens from API metadata"
    );
    assert_eq!(
        agent.cumulative_token_usage.output,
        output_before + 5,
        "plan should accumulate completion_tokens from API metadata"
    );

    server.stop().await;
}

/// `plan` handles empty model content without panicking and returns
/// `Ok(false)` since there are no tool calls.
#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_plan_handles_empty_content() {
    let server = MockLlmServer::builder().with_response("").build().await;

    let config = mock_agent_config(format!("{}/v1", server.url()), false);
    let mut agent = Agent::new(config).await.unwrap();
    agent.messages.push(Message::user("Hello"));

    let result = agent.plan().await;
    assert!(
        result.is_ok(),
        "plan should not error on empty content: {:?}",
        result.err()
    );
    assert!(
        !result.unwrap(),
        "empty content has no tool calls, should return false"
    );

    server.stop().await;
}

/// `plan` preserves all pre-existing messages and appends exactly one
/// new assistant message.  `Agent::new` already injects a system prompt,
/// so we just add user/assistant messages on top.
#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_plan_preserves_existing_messages() {
    let server = MockLlmServer::builder()
        .with_response("I will read the file.")
        .build()
        .await;

    let config = mock_agent_config(format!("{}/v1", server.url()), false);
    let mut agent = Agent::new(config).await.unwrap();

    // Agent::new already injected a system prompt; add more messages.
    agent.messages.push(Message::user("First message"));
    agent.messages.push(Message::assistant("First response"));
    agent.messages.push(Message::user("Second message"));
    let before_count = agent.messages.len();
    let system_text_before = agent.messages[0].content.text().to_string();

    let _ = agent.plan().await;

    assert_eq!(
        agent.messages.len(),
        before_count + 1,
        "plan should add exactly one message while preserving existing ones"
    );
    // First message must still be the system prompt, unchanged.
    assert_eq!(agent.messages[0].role, "system");
    assert_eq!(
        agent.messages[0].content.text(),
        system_text_before,
        "system prompt should be preserved unchanged after plan"
    );
    // The pre-existing user and assistant messages should be intact.
    assert_eq!(agent.messages[1].content.text(), "First message");
    assert_eq!(agent.messages[2].content.text(), "First response");
    assert_eq!(agent.messages[3].content.text(), "Second message");

    server.stop().await;
}

/// `plan` returns `Ok(true)` when the response contains multiple tool
/// calls in a single message.
#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_plan_with_multiple_tool_calls_returns_true() {
    let response = r#"<tool>
<name>file_read</name>
<arguments>{"path":"./src/main.rs"}</arguments>
</tool>

<tool>
<name>grep_search</name>
<arguments>{"pattern":"TODO","path":"./src"}</arguments>
</tool>"#;

    let server = MockLlmServer::builder()
        .with_response(response)
        .build()
        .await;

    let config = mock_agent_config(format!("{}/v1", server.url()), false);
    let mut agent = Agent::new(config).await.unwrap();
    agent
        .messages
        .push(Message::user("Find TODOs in the codebase"));

    let result = agent.plan().await;
    assert!(result.is_ok());
    assert!(
        result.unwrap(),
        "plan should return true when multiple tool calls are present"
    );

    server.stop().await;
}

/// `plan` returns `Ok(false)` for prose that mentions tools but does not
/// contain actual `<tool>` XML blocks.
#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_plan_returns_false_for_prose_mentioning_tools() {
    let server = MockLlmServer::builder()
        .with_response(
            "I would use the file_read tool to read the file, but let me think about it first.",
        )
        .build()
        .await;

    let config = mock_agent_config(format!("{}/v1", server.url()), false);
    let mut agent = Agent::new(config).await.unwrap();
    agent.messages.push(Message::user("What would you do?"));

    let result = agent.plan().await;
    assert!(result.is_ok());
    assert!(
        !result.unwrap(),
        "prose mentioning tools should not count as actual tool calls"
    );

    server.stop().await;
}

/// `plan` does not crash when `plan_mode` is active and the response
/// contains a structured plan — the plan text should be stored.
#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_plan_with_plan_mode_active_does_not_crash() {
    let plan_text = r#"## Plan

1. Read the file at src/main.rs
2. Identify the bug in the parser
3. Fix the bug with a targeted edit
4. Run tests to verify the fix

Let me start by reading the file."#;

    let server = MockLlmServer::builder()
        .with_response(plan_text)
        .build()
        .await;

    let config = mock_agent_config(format!("{}/v1", server.url()), false);
    let mut agent = Agent::new(config).await.unwrap();
    agent.plan_mode = true;
    agent
        .messages
        .push(Message::user("Fix a bug in the parser"));

    let result = agent.plan().await;
    assert!(
        result.is_ok(),
        "plan should succeed in plan mode: {:?}",
        result.err()
    );

    // The assistant message should still be pushed.
    assert!(
        agent.messages.iter().any(|m| m.role == "assistant"),
        "an assistant message should be pushed even in plan mode"
    );

    server.stop().await;
}

/// `plan` called twice: each call increments `turn_artifact_seq` and
/// pushes one assistant message, so two calls produce two new messages
/// and a seq delta of 2.
#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_plan_called_twice_increments_seq_and_adds_messages() {
    let server = MockLlmServer::builder()
        .with_response("First planning response.")
        .with_response("Second planning response.")
        .build()
        .await;

    let config = mock_agent_config(format!("{}/v1", server.url()), false);
    let mut agent = Agent::new(config).await.unwrap();
    agent.messages.push(Message::user("Do task"));
    let seq_before = agent.turn_artifact_seq;

    let r1 = agent.plan().await;
    assert!(r1.is_ok());
    let count_after_first = agent.messages.len();
    let seq_after_first = agent.turn_artifact_seq;

    let r2 = agent.plan().await;
    assert!(r2.is_ok());

    assert_eq!(
        agent.messages.len(),
        count_after_first + 1,
        "second plan call should add one more message"
    );
    assert_eq!(
        agent.turn_artifact_seq,
        seq_after_first + 1,
        "second plan call should increment turn_artifact_seq again"
    );
    assert_eq!(
        agent.turn_artifact_seq,
        seq_before + 2,
        "two plan calls should increment seq by 2 total"
    );

    // Verify both responses are in the message history.
    let assistant_texts: Vec<&str> = agent
        .messages
        .iter()
        .filter(|m| m.role == "assistant")
        .map(|m| m.content.text())
        .collect();
    assert_eq!(
        assistant_texts.len(),
        2,
        "should have two assistant messages"
    );
    assert_eq!(assistant_texts[0], "First planning response.");
    assert_eq!(assistant_texts[1], "Second planning response.");

    server.stop().await;
}

/// `plan` with a mock returning native tool-call JSON but
/// `native_function_calling` disabled — verifies the agent handles the
/// response without crashing.  The actual return value depends on whether
/// `extract_tool_calls` inspects the native `tool_calls` field regardless
/// of the config flag; we only verify no panic occurs and a message is
/// pushed.
#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_plan_native_tool_calls_ignored_when_disabled() {
    let server = MockLlmServer::builder()
        .with_tool_calls(vec![MockToolCall {
            id: "call_1".to_string(),
            name: "file_read".to_string(),
            arguments: r#"{"path":"test.rs"}"#.to_string(),
        }])
        .build()
        .await;

    let config = mock_agent_config(format!("{}/v1", server.url()), false);
    // native_function_calling is false in mock_agent_config
    let mut agent = Agent::new(config).await.unwrap();
    agent.messages.push(Message::user("Read a file"));

    let result = agent.plan().await;
    assert!(
            result.is_ok(),
            "plan should not crash with native tool calls when native_function_calling is disabled: {:?}",
            result.err()
        );
    // An assistant message should be pushed regardless.
    assert!(
        agent.messages.iter().any(|m| m.role == "assistant"),
        "an assistant message should be pushed even with native tool-call JSON"
    );

    server.stop().await;
}

/// `plan` correctly captures the assistant content in the pushed message,
/// matching the raw text returned by the mock server.
#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_plan_assistant_message_content_matches_response() {
    let response_text = "I will now analyze the codebase structure.";
    let server = MockLlmServer::builder()
        .with_response(response_text)
        .build()
        .await;

    let config = mock_agent_config(format!("{}/v1", server.url()), false);
    let mut agent = Agent::new(config).await.unwrap();
    agent.messages.push(Message::user("Analyze the codebase"));

    let _ = agent.plan().await;

    let assistant_msgs: Vec<&Message> = agent
        .messages
        .iter()
        .filter(|m| m.role == "assistant")
        .collect();
    assert!(
        !assistant_msgs.is_empty(),
        "should have at least one assistant message"
    );
    let last_assistant = assistant_msgs.last().unwrap();
    assert_eq!(
        last_assistant.content.text(),
        response_text,
        "assistant message content should exactly match the mock response"
    );

    server.stop().await;
}

/// `plan` must classify empty responses the same way the execution step does:
/// count toward the consecutive-empty streak, latch `force_non_streaming` so
/// the retry goes out non-streaming, and after two consecutive empties stop
/// with EMPTY_RESPONSE_LOOP instead of silently planning from nothing.
#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_plan_empty_response_latches_non_streaming_then_breaks() {
    let server = MockLlmServer::builder()
        .with_response("")
        .with_response("")
        .build()
        .await;

    let config = mock_agent_config(format!("{}/v1", server.url()), true);
    let mut agent = Agent::new(config).await.unwrap();
    agent.messages.push(Message::user("Hello"));

    // First empty planning turn: rejected as a provider hiccup, latches the
    // non-streaming retry (streaming was the path that produced nothing), and
    // returns "no tool calls" so the run can proceed — but does NOT push an
    // empty assistant message into history.
    let first = agent.plan().await;
    assert!(first.is_ok());
    assert!(!first.unwrap());
    assert_eq!(agent.consecutive_empty_responses, 1);
    assert!(
        agent.force_non_streaming,
        "an empty streamed planning response must latch the non-streaming retry"
    );
    assert!(
        !agent
            .messages
            .iter()
            .any(|m| m.role == "assistant" && m.content.text().is_empty()),
        "an empty planning turn must not push an empty assistant message into history"
    );

    // Second consecutive empty: bounded recovery is exhausted — typed reason.
    let err = agent
        .plan()
        .await
        .expect_err("a persistently empty endpoint must stop planning");
    assert!(
        err.to_string().contains("EMPTY_RESPONSE_LOOP"),
        "got: {err}"
    );

    server.stop().await;
}

/// When a streamed response delivers reasoning tokens (`reasoning_chars > 0`)
/// but empty visible content (as in Turn 5 of `55216ebe-efea-4524-af0d-ac0eedc6737c`),
/// SSE streaming is working and `force_non_streaming` must NOT be latched —
/// otherwise the retry sends a non-streaming request that proxy tunnels
/// (e.g. ngrok) cut at 300s with `ERR_NGROK_3004`.
#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_plan_empty_content_with_reasoning_does_not_latch_non_streaming() {
    let server = MockLlmServer::builder()
        .with_reasoning_response("", "ages： CHAR:, ,")
        .with_response("Recovered on next streamed call.")
        .build()
        .await;

    let config = mock_agent_config(format!("{}/v1", server.url()), true);
    let mut agent = Agent::new(config).await.unwrap();
    agent.messages.push(Message::user("Hello"));

    let first = agent.plan().await;
    assert!(first.is_ok());
    assert!(!first.unwrap());
    assert_eq!(agent.consecutive_empty_responses, 1);
    assert!(
        !agent.force_non_streaming,
        "when SSE delivered reasoning tokens, force_non_streaming must remain false"
    );

    // Next turn succeeds and resets consecutive_empty_responses.
    let second = agent.plan().await;
    assert!(second.is_ok());
    assert_eq!(agent.consecutive_empty_responses, 0);
    assert!(!agent.force_non_streaming);

    server.stop().await;
}

/// `plan` with a 503 error returns an error whose message contains the
/// status or error context.  We queue many errors to exhaust retries.
#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_plan_503_error_is_propagated() {
    let mut builder = MockLlmServer::builder();
    for _ in 0..20 {
        builder = builder.with_error(503, r#"{"error":"service unavailable"}"#);
    }
    let server = builder.build().await;

    let config = mock_agent_config(format!("{}/v1", server.url()), false);
    let mut agent = Agent::new(config).await.unwrap();
    agent.messages.push(Message::user("Hello"));

    let err = agent.plan().await.unwrap_err();
    let err_str = err.to_string();
    // The error should contain some indication of the failure.
    assert!(!err_str.is_empty(), "error message should not be empty");

    server.stop().await;
}

/// `plan` does not increment `turn_artifact_seq` when the API call fails,
/// because the increment happens after a successful response.
/// We queue many errors to exhaust any client-side retry logic.
#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_plan_no_seq_increment_on_error() {
    let mut builder = MockLlmServer::builder();
    for _ in 0..20 {
        builder = builder.with_error(500, r#"{"error":"fail"}"#);
    }
    let server = builder.build().await;

    let config = mock_agent_config(format!("{}/v1", server.url()), false);
    let mut agent = Agent::new(config).await.unwrap();
    agent.messages.push(Message::user("Hello"));
    let seq_before = agent.turn_artifact_seq;

    let _ = agent.plan().await;

    assert_eq!(
        agent.turn_artifact_seq, seq_before,
        "turn_artifact_seq should not change when plan fails"
    );

    server.stop().await;
}

/// `plan` does not accumulate token usage when the API call fails, since
/// no metadata is returned on error.  We queue many errors to exhaust retries.
#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_plan_no_token_accumulation_on_error() {
    let mut builder = MockLlmServer::builder();
    for _ in 0..20 {
        builder = builder.with_error(500, r#"{"error":"fail"}"#);
    }
    let server = builder.build().await;

    let config = mock_agent_config(format!("{}/v1", server.url()), false);
    let mut agent = Agent::new(config).await.unwrap();
    agent.messages.push(Message::user("Hello"));

    let input_before = agent.cumulative_token_usage.input;
    let output_before = agent.cumulative_token_usage.output;

    let _ = agent.plan().await;

    assert_eq!(
        agent.cumulative_token_usage.input, input_before,
        "token usage should not change on API error"
    );
    assert_eq!(
        agent.cumulative_token_usage.output, output_before,
        "token usage should not change on API error"
    );

    server.stop().await;
}

/// `plan` correctly handles a response that contains both text content
/// and an embedded tool call — the text is preserved in the assistant
/// message and `Ok(true)` is returned.
#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_plan_preserves_text_alongside_tool_call() {
    let response = r#"I'll read the file first to understand the code.

<tool>
<name>file_read</name>
<arguments>{"path":"./src/main.rs"}</arguments>
</tool>"#;

    let server = MockLlmServer::builder()
        .with_response(response)
        .build()
        .await;

    let config = mock_agent_config(format!("{}/v1", server.url()), false);
    let mut agent = Agent::new(config).await.unwrap();
    agent.messages.push(Message::user("Read main.rs"));

    let result = agent.plan().await;
    assert!(result.is_ok());
    assert!(
        result.unwrap(),
        "plan should return true when a tool call is present alongside text"
    );

    // The assistant message should contain the full response text.
    let last = agent.messages.last().unwrap();
    assert_eq!(last.role, "assistant");
    assert!(
        last.content.text().contains("I'll read the file first"),
        "assistant message should preserve the text portion of the response"
    );

    server.stop().await;
}

/// `plan` works correctly when the message history contains only a single
/// user message (no system prompt).
#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_plan_works_with_single_user_message() {
    let server = MockLlmServer::builder()
        .with_response("Response to a bare user message.")
        .build()
        .await;

    let config = mock_agent_config(format!("{}/v1", server.url()), false);
    let mut agent = Agent::new(config).await.unwrap();
    // Only one user message, no system prompt.
    agent.messages.push(Message::user("Bare message"));

    let result = agent.plan().await;
    assert!(
        result.is_ok(),
        "plan should work with a single user message: {:?}",
        result.err()
    );

    server.stop().await;
}

/// `plan` total token usage is consistent with input + output after a
/// successful call. The mock returns prompt_tokens=4000,
/// completion_tokens=5, total_tokens=4005 (above the armed prompt floor).
#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_plan_total_tokens_consistent_with_input_plus_output() {
    let server = MockLlmServer::builder()
        .with_response("Some response.")
        .with_usage(4_000, 5, 4_005)
        .build()
        .await;

    let config = mock_agent_config(format!("{}/v1", server.url()), false);
    let mut agent = Agent::new(config).await.unwrap();
    agent.messages.push(Message::user("Task"));

    let total_before = agent.cumulative_token_usage.total;

    let _ = agent.plan().await;

    // The mock returns total_tokens=4005, so total should increase by 4005.
    assert_eq!(
        agent.cumulative_token_usage.total,
        total_before + 4_005,
        "total token usage should increase by the total_tokens from metadata"
    );
    // total should equal input + output after accumulation.
    assert_eq!(
        agent.cumulative_token_usage.total,
        agent.cumulative_token_usage.input + agent.cumulative_token_usage.output,
        "total tokens should equal input + output after plan"
    );

    server.stop().await;
}

#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_plan_step_call_site_omits_reasoning_when_preserve_thinking_false() {
    let server = MockLlmServer::builder()
        .with_reasoning_response(
            "I will inspect the codebase.",
            "Planning thoughts about codebase",
        )
        .build()
        .await;

    let config = mock_agent_config(format!("{}/v1", server.url()), false);
    assert!(!config.preserve_thinking());

    let mut agent = Agent::new(config).await.unwrap();
    agent.messages.push(Message::user("Plan next steps"));

    let res = agent.plan().await;
    assert!(res.is_ok(), "plan() should succeed: {:?}", res.err());

    let last_msg = agent
        .messages
        .last()
        .expect("plan() must have pushed message to history");
    assert_eq!(last_msg.content.text(), "I will inspect the codebase.");
    assert!(
        last_msg.reasoning_content.is_none(),
        "planning history reasoning_content must be None when preserve_thinking=false"
    );
    server.stop().await;
}

#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_plan_step_call_site_preserves_reasoning_when_preserve_thinking_true() {
    let server = MockLlmServer::builder()
        .with_reasoning_response(
            "I will inspect the codebase.",
            "Planning thoughts about codebase",
        )
        .build()
        .await;

    let mut config = mock_agent_config(format!("{}/v1", server.url()), false);
    let mut extra = serde_json::Map::new();
    extra.insert(
        "chat_template_kwargs".to_string(),
        serde_json::json!({ "preserve_thinking": true }),
    );
    config.extra_body = Some(extra);
    assert!(config.preserve_thinking());

    let mut agent = Agent::new(config).await.unwrap();
    agent.messages.push(Message::user("Plan next steps"));

    let res = agent.plan().await;
    assert!(res.is_ok(), "plan() should succeed: {:?}", res.err());

    let last_msg = agent
        .messages
        .last()
        .expect("plan() must have pushed message to history");
    assert_eq!(last_msg.content.text(), "I will inspect the codebase.");
    assert_eq!(
        last_msg.reasoning_content.as_deref(),
        Some("Planning thoughts about codebase"),
        "planning history reasoning_content must be preserved when preserve_thinking=true"
    );
    server.stop().await;
}

/// The prompt from the reported chat session must classify as a read-only
/// report — the grounding gate below keys off exactly this decision.
#[test]
fn test_review_with_do_not_code_is_classified_read_only() {
    assert!(
        crate::agent::task_policy::task_is_read_only(
            "can you review the selfware core do not code"
        ),
        "a review task that forbids writing code must be classified read-only"
    );
}

/// A read-only report produced during planning with no tool calls came from the
/// prompt — the task text plus the injected input census — not from the code.
/// It must not be finalized; the harness asks for the reading instead.
#[tokio::test]
async fn test_ungrounded_read_only_report_is_not_finalized() {
    let config = mock_agent_config("http://127.0.0.1:1/v1".to_string(), false);
    let mut agent = Agent::new(config).await.unwrap();
    // The gate reads the stored task context, so wire it the way a real run
    // does (see the task_runner gates test).
    let task = "Review the codebase and report findings.";
    agent.start_learning_session("gate-ungrounded", task);
    agent.current_checkpoint = Some(TaskCheckpoint::new(
        "gate-ungrounded".to_string(),
        task.to_string(),
    ));
    agent.task_is_read_only = true;
    agent.messages.push(Message::user(task));
    agent.messages.push(Message::assistant(
        "Here is my review of the codebase: the agent loop separates planning from \
         execution, and the tool layer gates every call through the safety checker.",
    ));

    let ready = agent.planning_answer_ready_to_finalize().await;
    assert!(
        ready.is_none(),
        "an ungrounded read-only report must not be finalized"
    );
    assert!(
        agent.messages.iter().any(|m| m
            .content
            .text()
            .contains("read-only report without any read")),
        "the harness must ask for the reading at least once"
    );
}

/// General-knowledge read-only reports keep the single-request planning fast
/// path: they are not about this workspace's code, so nothing must be read
/// first.
#[tokio::test]
async fn test_general_knowledge_read_only_answer_is_still_finalized() {
    let config = mock_agent_config("http://127.0.0.1:1/v1".to_string(), false);
    let mut agent = Agent::new(config).await.unwrap();
    let task = "Explain how a hash map works";
    agent.start_learning_session("gate-general", task);
    agent.current_checkpoint = Some(TaskCheckpoint::new(
        "gate-general".to_string(),
        task.to_string(),
    ));
    agent.task_is_read_only = true;
    agent.messages.push(Message::user(task));
    agent.messages.push(Message::assistant(
        "A hash map stores key-value pairs in buckets chosen by hashing the key, so \
         lookups are O(1) on average.",
    ));

    assert!(
        !agent.messages.iter().any(|m| m
            .content
            .text()
            .contains("read-only report without any read")),
        "a general-knowledge question must not be asked to read the workspace"
    );
    assert!(
        agent.planning_answer_ready_to_finalize().await.is_some(),
        "a general-knowledge read-only answer must still finalize in the planning turn"
    );
}

/// The same answer is finalizable once the run has actually observed something,
/// which is what makes the gate a grounding requirement rather than a blanket
/// refusal of read-only planning answers.
#[tokio::test]
async fn test_grounded_read_only_report_is_finalizable() {
    let config = mock_agent_config("http://127.0.0.1:1/v1".to_string(), false);
    let mut agent = Agent::new(config).await.unwrap();
    let task = "Review the codebase and report findings.";
    agent.start_learning_session("gate-grounded", task);
    agent.current_checkpoint = Some(TaskCheckpoint::new(
        "gate-grounded".to_string(),
        task.to_string(),
    ));
    agent.task_is_read_only = true;
    agent.total_tool_call_count = 1;
    agent.messages.push(Message::user(task));
    agent.messages.push(Message::assistant(
        "Here is my review of the codebase: the agent loop separates planning from \
         execution, and the tool layer gates every call through the safety checker.",
    ));

    assert!(
        !agent.messages.iter().any(|m| m
            .content
            .text()
            .contains("read-only report without any read")),
        "a grounded run must not be asked to read again"
    );
    let ready = agent.planning_answer_ready_to_finalize().await;
    assert!(
        ready.is_some(),
        "a grounded read-only report should be finalizable during planning"
    );
}

#[tokio::test]
async fn test_markup_only_planning_response_is_rejected_from_finalization() {
    let config = mock_agent_config("http://127.0.0.1:1/v1".to_string(), false);
    let mut agent = Agent::new(config).await.unwrap();
    let task = "Explain what this project does";
    agent.start_learning_session("gate-markup", task);
    agent.current_checkpoint = Some(TaskCheckpoint::new(
        "gate-markup".to_string(),
        task.to_string(),
    ));
    agent.task_is_read_only = true;
    agent.total_tool_call_count = 1;
    agent.messages.push(Message::user(task));
    agent.messages.push(Message::assistant(
        "<tool_call>\n<parameter=path>README.md</parameter>\n</tool_call>",
    ));

    let ready = agent.planning_answer_ready_to_finalize().await;
    assert!(
        ready.is_none(),
        "a response containing raw tool call markup must never be finalized"
    );
}

#[tokio::test]
async fn test_workspace_query_without_reads_is_rejected_as_ungrounded() {
    let config = mock_agent_config("http://127.0.0.1:1/v1".to_string(), false);
    let mut agent = Agent::new(config).await.unwrap();
    let task = "What does README.md in this workspace say?";
    agent.start_learning_session("gate-query-ungrounded", task);
    agent.current_checkpoint = Some(TaskCheckpoint::new(
        "gate-query-ungrounded".to_string(),
        task.to_string(),
    ));
    // Even if task_is_read_only was not explicitly set, a non-mutation query referencing README.md must ground
    agent.task_is_read_only = false;
    agent.total_tool_call_count = 0;
    agent.messages.push(Message::user(task));
    agent.messages.push(Message::assistant(
        "README.md explains that this repository is a tool for building autonomous agents with Rust.",
    ));

    let ready = agent.planning_answer_ready_to_finalize().await;
    assert!(
        ready.is_none(),
        "a workspace query with 0 tool reads must not finalize ungrounded"
    );
    assert!(
        agent.messages.iter().any(|m| m
            .content
            .text()
            .contains("read-only report without any read")),
        "the harness must demand tool reads before answering"
    );
}

// -----------------------------------------------------------------------
// Planning request assembly: prefix-stable, same tail as execution
// -----------------------------------------------------------------------

fn plan_wire_messages(body: &str) -> Vec<serde_json::Value> {
    let v: serde_json::Value = serde_json::from_str(body).expect("request body is JSON");
    v["messages"].as_array().cloned().unwrap_or_default()
}

fn plan_wire_content(message: &serde_json::Value) -> String {
    match &message["content"] {
        serde_json::Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// The planning request must carry the SAME system message as the execution
/// requests (byte-identical, so a provider prefix cache reuses it): the
/// learning hint and the work ledger travel in the request tail, and
/// mid-conversation system banners are demoted to user notes — exactly as
/// `get_assistant_step_response` assembles them.
#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_plan_request_system_message_matches_execution_request() {
    let server = MockLlmServer::builder()
        .with_response("Plan: read the lexer.")
        .with_response("ok")
        .build()
        .await;
    let mut config = mock_agent_config(format!("{}/v1", server.url()), false);
    config.agent.native_function_calling = true;
    config.context_length = 24_000;
    let mut agent = Agent::new(config).await.unwrap();
    // Give the learner records so a learning hint exists for this context.
    for _ in 0..5 {
        agent.self_improvement.record_tool(
            "file_read",
            "general",
            crate::cognitive::self_improvement::Outcome::Success,
            5,
            None,
        );
    }
    let learning_hint = agent.build_learning_hint(agent.learning_context());
    assert!(
        learning_hint.is_some(),
        "fixture must produce a learning hint so the test covers it"
    );

    let mut call = Message::assistant("");
    call.tool_calls = Some(vec![crate::api::types::ToolCall {
        id: "r1".to_string(),
        call_type: "function".to_string(),
        function: crate::api::types::ToolFunction {
            name: "file_read".to_string(),
            arguments: serde_json::json!({ "path": "src/lexer.rs" }).to_string(),
        },
    }]);
    agent.messages = vec![
        Message::system("You are selfware. Stable system prompt."),
        Message::user("Fix the lexer bug"),
        call,
        Message::tool(
            serde_json::json!({"content": "fn lex() {}", "total_lines": 1}).to_string(),
            "r1",
        ),
        Message::system("PROGRESS BANNER: step 2 of 8"),
    ];

    agent.plan().await.unwrap();
    agent.get_assistant_step_response(false).await.unwrap();

    let bodies = server.captured_request_bodies().await;
    assert_eq!(bodies.len(), 2);
    let planning = plan_wire_messages(&bodies[0]);
    let execution = plan_wire_messages(&bodies[1]);

    assert_eq!(planning[0]["role"], "system");
    assert_eq!(execution[0]["role"], "system");
    let plan_sys = plan_wire_content(&planning[0]);
    assert_eq!(
        plan_sys,
        plan_wire_content(&execution[0]),
        "planning and execution requests must share a byte-identical system message"
    );
    assert!(!plan_sys.contains("Work ledger"));
    assert!(!plan_sys.contains("PROGRESS BANNER"));
    assert_eq!(
        planning.iter().filter(|m| m["role"] == "system").count(),
        1,
        "only the leading system prompt is sent as role=system"
    );

    // Per-turn content still reaches the model — in the tail.
    let last = planning.last().unwrap();
    assert_eq!(last["role"], "user");
    let tail = plan_wire_content(last);
    assert!(tail.contains("kind=turn_context"), "tail: {tail}");
    assert!(tail.contains("Work ledger"), "tail: {tail}");
    let hint = learning_hint.unwrap();
    assert!(
        !plan_sys.contains(&hint),
        "learning hint left the system message"
    );
    assert!(
        tail.contains(&hint),
        "learning hint travels in the tail: {tail}"
    );

    server.stop().await;
}

/// When a streaming backend omits the `usage` SSE chunk (observed on Colibri's
/// fast-path SSE response for conversational greetings like `"hi"`), `plan()`
/// must still reconcile `cumulative_token_usage` using measured token counts
/// (`estimate_messages_tokens` + `estimate_content_tokens`) rather than
/// leaving `usage: {input: 0, output: 0, total: 0}`.
#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_plan_streaming_omitted_usage_reconciles_measured_tokens() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = [0u8; 8192];
        let _ = socket.read(&mut buf).await;
        let sse_body = concat!(
            "data: {\"id\":\"chatcmpl-fast\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"Hi! What would you like to work on?\"},\"finish_reason\":null}]}\n\n",
            "data: {\"id\":\"chatcmpl-fast\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
            "data: [DONE]\n\n"
        );
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n{sse_body}"
        );
        socket.write_all(response.as_bytes()).await.unwrap();
    });

    let config = mock_agent_config(format!("http://{addr}/v1"), true);
    let mut agent = Agent::new(config).await.unwrap();
    agent.task_is_chat = true;
    agent.messages.push(Message::user("hi"));

    let has_tools = agent.plan().await.expect("streamed chat plan must succeed");
    server.await.unwrap();

    assert!(!has_tools);
    assert!(
        agent.cumulative_token_usage.input > 0,
        "input tokens must be reconciled from measured prompt tokens when SSE omits usage, got {:?}",
        agent.cumulative_token_usage
    );
    assert!(
        agent.cumulative_token_usage.output > 0,
        "output tokens must be reconciled from measured content tokens when SSE omits usage, got {:?}",
        agent.cumulative_token_usage
    );
    assert_eq!(
        agent.cumulative_token_usage.total,
        agent.cumulative_token_usage.input + agent.cumulative_token_usage.output,
        "total tokens must equal input + output when reconciled from measured fallback"
    );
}
