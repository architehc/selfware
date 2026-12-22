use super::*;
use crate::api::types::Message;
use crate::config::{Config, ExecutionMode};
use crate::testing::mock_api::{MockLlmServer, MockResponse};

fn http_status_err(status: u16) -> anyhow::Error {
    crate::errors::ApiError::HttpStatus {
        status,
        message: format!("body for {status}"),
    }
    .into()
}

#[test]
fn terminal_4xx_statuses_are_classified_terminal() {
    for status in [400u16, 401, 403, 404, 422] {
        let err = http_status_err(status);
        assert!(
            is_terminal_api_client_error(&err),
            "status {status} must be classified terminal"
        );
    }
}

#[test]
fn retryable_statuses_are_not_classified_terminal() {
    // 429 and 5xx stay retryable: the planning retry loop and the
    // streaming→non-streaming fallback must still apply to them.
    for status in [429u16, 500, 502, 503, 504] {
        let err = http_status_err(status);
        assert!(
            !is_terminal_api_client_error(&err),
            "status {status} must stay retryable"
        );
    }
}

#[test]
fn terminal_status_is_found_through_anyhow_context() {
    // Errors bubble up wrapped in anyhow context (e.g. "planning failed");
    // the classifier must walk the whole chain, not just the top level.
    let err = http_status_err(401).context("Streaming failed");
    assert!(is_terminal_api_client_error(&err));
}

#[test]
fn non_http_status_errors_are_not_classified_terminal() {
    let network: anyhow::Error =
        crate::errors::ApiError::Network("connection reset".to_string()).into();
    assert!(!is_terminal_api_client_error(&network));

    let timeout: anyhow::Error = crate::errors::ApiError::Timeout.into();
    assert!(!is_terminal_api_client_error(&timeout));

    let plain = anyhow::anyhow!("some other failure");
    assert!(!is_terminal_api_client_error(&plain));
}

#[test]
fn wall_clock_budget_exceeded_is_classified_terminal() {
    // The run-level wall budget is already exhausted: a planning-level
    // retry would only burn backoff sleeps (the client blocks the actual
    // billable request), so the stop must be terminal — and stay
    // classified as a budget stop rather than a transient network error.
    let err: anyhow::Error = crate::api::client::WallClockBudgetExceeded {
        elapsed_secs: 51,
        limit_secs: 8,
    }
    .into();
    assert!(is_terminal_api_client_error(&err));

    // Through anyhow context wrapping too.
    let wrapped = err.context("planning failed");
    assert!(is_terminal_api_client_error(&wrapped));
}

// -----------------------------------------------------------------------
// Streaming → non-streaming fallback behavior (mock server)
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

/// A terminal 401 from the streaming attempt must NOT trigger the
/// non-streaming fallback: the same request fails identically and the
/// duplicate hit only delays the remediation hint. Client-level retries
/// are disabled so each API attempt is exactly one HTTP request.
#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn streaming_fallback_is_skipped_on_terminal_401() {
    let server = MockLlmServer::builder()
        .with_default_response(MockResponse::Error {
            status: 401,
            body: r#"{"error":"No cookie auth credentials found"}"#.to_string(),
        })
        .build()
        .await;
    let mut config = mock_agent_config(format!("{}/v1", server.url()), true);
    config.retry = crate::config::RetrySettings {
        max_retries: 0,
        base_delay_ms: 1,
        max_delay_ms: 1,
    };
    let mut agent = Agent::new(config).await.unwrap();
    agent.messages.push(Message::user("Hello"));

    let result = agent.get_assistant_step_response(false).await;

    let err = result
        .err()
        .expect("terminal 401 must propagate as an error")
        .to_string();
    assert!(
        err.contains("Hint"),
        "expected the auth remediation hint to surface, got: {err}"
    );
    let requests = server.captured_request_bodies().await;
    assert_eq!(
        requests.len(),
        1,
        "non-streaming fallback must not re-hit a terminal 401, got {} requests",
        requests.len()
    );
    server.stop().await;
}

/// Positive control: a retryable streaming failure (500) must still fall
/// back to the non-streaming endpoint, which can then succeed.
#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn streaming_fallback_still_applies_to_retryable_failures() {
    let server = MockLlmServer::builder()
        .with_error(500, r#"{"error":"internal server error"}"#)
        .with_response("fallback answer")
        .build()
        .await;
    let mut config = mock_agent_config(format!("{}/v1", server.url()), true);
    config.retry = crate::config::RetrySettings {
        max_retries: 0,
        base_delay_ms: 1,
        max_delay_ms: 1,
    };
    let mut agent = Agent::new(config).await.unwrap();
    agent.messages.push(Message::user("Hello"));

    let result = agent.get_assistant_step_response(false).await;

    assert!(
        result.is_ok(),
        "fallback should succeed on retryable failures: {:?}",
        result.err()
    );
    assert_eq!(result.unwrap().content, "fallback answer");
    let requests = server.captured_request_bodies().await;
    assert_eq!(
        requests.len(),
        2,
        "expected one streaming attempt plus one fallback request, got {}",
        requests.len()
    );
    server.stop().await;
}

// -----------------------------------------------------------------------
// Non-streaming usage accumulation (session token totals)
// -----------------------------------------------------------------------

/// Non-streaming configs must feed the session-wide token counters too:
/// previously the totals stayed 0 for the whole run because only the
/// streaming path's SSE usage arm recorded them.
#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn non_streaming_step_accumulates_session_token_totals() {
    let _out = crate::test_support::OutputStateGuard::hold();
    let server = MockLlmServer::builder()
        .with_response("sync answer")
        .build()
        .await;
    let config = mock_agent_config(format!("{}/v1", server.url()), false);
    let mut agent = Agent::new(config).await.unwrap();
    agent.messages.push(Message::user("Hello"));

    let (before_prompt, before_completion) = crate::output::get_total_tokens();
    let result = agent.get_assistant_step_response(false).await;
    assert!(
        result.is_ok(),
        "non-streaming step should succeed: {:?}",
        result.err()
    );

    // The mock reports usage of 10 prompt / 5 completion per response.
    // Concurrent tests can only ADD to these process-global counters,
    // never subtract, so a >= assertion on the delta is race-safe.
    let (after_prompt, after_completion) = crate::output::get_total_tokens();
    assert!(
            after_prompt.saturating_sub(before_prompt) >= 10,
            "non-streaming usage must accumulate prompt tokens (before={before_prompt}, after={after_prompt})"
        );
    assert!(
            after_completion.saturating_sub(before_completion) >= 5,
            "non-streaming usage must accumulate completion tokens (before={before_completion}, after={after_completion})"
        );
    server.stop().await;
}

/// The streaming→non-streaming fallback is also a non-streaming response:
/// its usage must land in the session totals as well.
#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn streaming_fallback_accumulates_session_token_totals() {
    let _out = crate::test_support::OutputStateGuard::hold();
    let server = MockLlmServer::builder()
        .with_error(500, r#"{"error":"internal server error"}"#)
        .with_response("fallback answer")
        .build()
        .await;
    let mut config = mock_agent_config(format!("{}/v1", server.url()), true);
    config.retry = crate::config::RetrySettings {
        max_retries: 0,
        base_delay_ms: 1,
        max_delay_ms: 1,
    };
    let mut agent = Agent::new(config).await.unwrap();
    agent.messages.push(Message::user("Hello"));

    let (before_prompt, before_completion) = crate::output::get_total_tokens();
    let result = agent.get_assistant_step_response(false).await;
    assert!(
        result.is_ok(),
        "fallback step should succeed: {:?}",
        result.err()
    );

    let (after_prompt, after_completion) = crate::output::get_total_tokens();
    assert!(
            after_prompt.saturating_sub(before_prompt) >= 10,
            "fallback usage must accumulate prompt tokens (before={before_prompt}, after={after_prompt})"
        );
    assert!(
            after_completion.saturating_sub(before_completion) >= 5,
            "fallback usage must accumulate completion tokens (before={before_completion}, after={after_completion})"
        );
    server.stop().await;
}

#[tokio::test]
async fn missing_usage_nonstream_step_accounts_measured_tokens_and_stops_next_request() {
    const BODY: &str = r#"{"id":"x","object":"chat.completion","created":0,"model":"m","choices":[{"index":0,"message":{"role":"assistant","content":"Measured answer"},"finish_reason":"stop"}]}"#;
    let (endpoint, captured, server) =
        crate::api::client::review_regressions::server(vec![(200, BODY)]).await;
    let mut config = mock_agent_config(endpoint, false);
    config.agent.max_budget_tokens = Some(1);
    let mut agent = Agent::new(config).await.unwrap();
    agent
        .messages
        .push(Message::user("Explain token accounting"));
    let response = agent.get_assistant_step_response(false).await.unwrap();
    let meta = response.metadata.unwrap();
    assert!(meta.prompt_tokens.is_none());
    assert!(meta.completion_tokens.is_none());
    let measured = meta.accounted_usage.unwrap();
    assert!(measured.prompt_tokens > 0);
    assert_eq!(
        measured.completion_tokens,
        crate::token_count::estimate_content_tokens("Measured answer")
    );
    assert_eq!(
        agent.run_summary().total_tokens,
        measured.total_tokens,
        "no double accounting between API fallback and agent fallback"
    );
    assert_eq!(
        agent
            .to_checkpoint("missing-usage", "Explain token accounting")
            .cumulative_tokens,
        measured.total_tokens
    );
    let error = agent
        .get_assistant_step_response(false)
        .await
        .err()
        .expect("measured tokens must exhaust the hard cap");
    assert!(is_terminal_api_client_error(&error));
    assert!(error.to_string().contains("Token budget exhausted"));
    assert_eq!(captured.lock().unwrap().len(), 1);
    assert_eq!(agent.client.usage_attempts().len(), 1);
    server.await.unwrap();
}

#[tokio::test]
async fn explicitly_free_usage_is_displayed_as_zero_cost() {
    const BODY: &str = r#"{"id":"x","object":"chat.completion","created":0,"model":"m","choices":[{"index":0,"message":{"role":"assistant","content":"Free answer"},"finish_reason":"stop"}],"usage":{"prompt_tokens":4000,"completion_tokens":10,"total_tokens":4010,"cost":0}}"#;
    let (endpoint, _, server) =
        crate::api::client::review_regressions::server(vec![(200, BODY)]).await;
    let mut agent = Agent::new(mock_agent_config(endpoint, false))
        .await
        .unwrap();
    agent
        .messages
        .push(Message::user("Explain token accounting"));
    agent.get_assistant_step_response(false).await.unwrap();
    let summary = agent.run_summary();
    assert!(summary.cost_complete);
    assert_eq!(summary.cost_usd, Some(0.0));
    assert!(crate::agent::session_usage::cost_phrase(
        summary.cost_usd,
        summary.cost_complete,
        summary.unmetered_attempts
    )
    .contains("cost $0.0000"));
    // The session fold reads the same accumulators.
    assert_eq!(agent.session_usage().cost_usd, Some(0.0));
    assert_eq!(agent.session_usage().total_tokens, summary.total_tokens);
    server.await.unwrap();
}

// -----------------------------------------------------------------------
// Provider context-window overflow is recoverable, not terminal
// -----------------------------------------------------------------------

#[test]
fn context_overflow_http_status_is_not_terminal() {
    // A 400 whose body is a provider "maximum context length" rejection must
    // reach the compression recovery, not the terminal-4xx fast fail.
    let err: anyhow::Error = crate::errors::ApiError::HttpStatus {
        status: 400,
        message: r#"{"error":{"code":"context_length_exceeded","message":"This model's maximum context length is 8192 tokens."}}"#.to_string(),
    }
    .into();
    assert!(!is_terminal_api_client_error(&err));
    let typed: anyhow::Error =
        crate::errors::ApiError::ContextOverflow("prompt too long".into()).into();
    assert!(!is_terminal_api_client_error(&typed));
    // A genuine bad request stays terminal.
    let genuine: anyhow::Error = crate::errors::ApiError::HttpStatus {
        status: 400,
        message: r#"{"error":"Invalid value for 'temperature'"}"#.to_string(),
    }
    .into();
    assert!(is_terminal_api_client_error(&genuine));
}

/// A streamed request rejected as too long must surface as the typed
/// ContextOverflow (for the loop's compression recovery) and must NOT be
/// re-sent over the non-streaming endpoint — the payload is identical.
#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn streaming_context_overflow_is_typed_and_not_refallen_back() {
    let server = MockLlmServer::builder()
        .with_default_response(MockResponse::Error {
            status: 400,
            body: r#"{"object":"error","message":"This model's maximum context length is 4096 tokens. However, you requested 4035 tokens (3035 in the messages, 1000 in the completion). Please reduce the length of the messages or completion.","type":"BadRequestError","code":400}"#.to_string(),
        })
        .build()
        .await;
    let mut config = mock_agent_config(format!("{}/v1", server.url()), true);
    config.retry = crate::config::RetrySettings {
        max_retries: 0,
        base_delay_ms: 1,
        max_delay_ms: 1,
    };
    let mut agent = Agent::new(config).await.unwrap();
    agent.messages.push(Message::user("Hello"));

    let err = agent
        .get_assistant_step_response(false)
        .await
        .err()
        .expect("provider overflow must propagate as an error");
    assert!(
        err.chain().any(|c| matches!(
            c.downcast_ref::<crate::errors::ApiError>(),
            Some(crate::errors::ApiError::ContextOverflow(_))
        )),
        "expected typed ContextOverflow, got: {err:#}"
    );
    assert!(!is_terminal_api_client_error(&err));
    assert!(!super::super::task_runner::is_fatal_loop_error(&err));
    let requests = server.captured_request_bodies().await;
    assert_eq!(
        requests.len(),
        1,
        "an overflow must not be re-sent non-streaming, got {} requests",
        requests.len()
    );
    server.stop().await;
}

// -----------------------------------------------------------------------
// Streamed long empty / reasoning-only call outcome
// -----------------------------------------------------------------------

#[test]
fn streamed_long_reasoning_only_call_is_typed_reasoning_only() {
    let out =
        streamed_long_empty_call_outcome(90_000, 60_000, "", Some("  thinking about it  "), false);
    match out {
        Some(crate::errors::ApiError::ReasoningOnlyLongCall {
            elapsed_ms,
            reasoning_chars,
        }) => {
            assert_eq!(elapsed_ms, 90_000);
            assert_eq!(reasoning_chars, "thinking about it".len());
        }
        other => panic!("expected ReasoningOnlyLongCall, got {other:?}"),
    }
    // Inline <think> content with an empty answer is reasoning too.
    assert!(matches!(
        streamed_long_empty_call_outcome(90_000, 60_000, "<think>hmm</think>", None, false),
        Some(crate::errors::ApiError::ReasoningOnlyLongCall { .. })
    ));
}

#[test]
fn streamed_long_truly_empty_call_is_zero_content() {
    assert!(matches!(
        streamed_long_empty_call_outcome(61_000, 60_000, "  ", None, false),
        Some(crate::errors::ApiError::ZeroContentLongCall { elapsed_ms: 61_000 })
    ));
    assert!(matches!(
        streamed_long_empty_call_outcome(61_000, 60_000, "", Some("   "), false),
        Some(crate::errors::ApiError::ZeroContentLongCall { .. })
    ));
}

#[test]
fn streamed_long_call_outcome_stands_down_when_not_applicable() {
    // Short call: pass through as an ordinary empty turn.
    assert!(streamed_long_empty_call_outcome(59_999, 60_000, "", Some("r"), false).is_none());
    // A tool call is a deliverable.
    assert!(streamed_long_empty_call_outcome(90_000, 60_000, "", Some("r"), true).is_none());
    // Answer text is a deliverable.
    assert!(streamed_long_empty_call_outcome(90_000, 60_000, "done", None, false).is_none());
}
