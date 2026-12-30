use super::client::rand_jitter;
use super::streaming::*;
use super::*;
use std::time::Duration;

#[test]
fn test_thinking_mode_enabled() {
    let mode = ThinkingMode::Enabled;
    assert_eq!(mode, ThinkingMode::Enabled);
}

#[test]
fn test_thinking_mode_disabled() {
    let mode = ThinkingMode::Disabled;
    assert_eq!(mode, ThinkingMode::Disabled);
}

#[test]
fn test_thinking_mode_budget() {
    let mode = ThinkingMode::Budget(1024);
    assert_eq!(mode, ThinkingMode::Budget(1024));
    if let ThinkingMode::Budget(tokens) = mode {
        assert_eq!(tokens, 1024);
    }
}

#[test]
fn test_thinking_mode_debug() {
    let mode = ThinkingMode::Budget(500);
    let debug_str = format!("{:?}", mode);
    assert!(debug_str.contains("Budget"));
    assert!(debug_str.contains("500"));
}

#[test]
fn test_thinking_mode_clone() {
    let mode = ThinkingMode::Budget(2048);
    let cloned = mode;
    assert_eq!(mode, cloned);
}

#[test]
fn test_stream_chunk_content() {
    let chunk = StreamChunk::Content("Hello".to_string());
    if let StreamChunk::Content(text) = chunk {
        assert_eq!(text, "Hello");
    } else {
        panic!("Expected Content variant");
    }
}

#[test]
fn test_stream_chunk_reasoning() {
    let chunk = StreamChunk::Reasoning("Thinking...".to_string());
    if let StreamChunk::Reasoning(text) = chunk {
        assert_eq!(text, "Thinking...");
    } else {
        panic!("Expected Reasoning variant");
    }
}

#[test]
fn test_stream_chunk_done() {
    let chunk = StreamChunk::Done;
    assert!(matches!(chunk, StreamChunk::Done));
}

#[test]
fn test_stream_chunk_usage() {
    let usage = Usage {
        prompt_tokens: 100,
        completion_tokens: 50,
        total_tokens: 150,
        cost: None,
        ..Default::default()
    };
    let chunk = StreamChunk::Usage(usage.clone(), crate::api::usage::UsageCoverage::all());
    if let StreamChunk::Usage(u, _) = chunk {
        assert_eq!(u.total_tokens, 150);
    }
}

#[test]
fn test_stream_chunk_debug() {
    let chunk = StreamChunk::Content("test".to_string());
    let debug = format!("{:?}", chunk);
    assert!(debug.contains("Content"));
    assert!(debug.contains("test"));
}

#[test]
fn test_stream_chunk_clone() {
    let chunk = StreamChunk::Content("original".to_string());
    let cloned = chunk.clone();
    if let StreamChunk::Content(text) = cloned {
        assert_eq!(text, "original");
    }
}

#[test]
fn test_parse_sse_event_done() {
    let mut acc = ToolCallAccumulator::new();
    let event = "data: [DONE]";
    let results = parse_sse_event(event, &mut acc);
    assert_eq!(results.len(), 1);
    assert!(matches!(results[0], StreamChunk::Done));
}

#[test]
fn test_parse_sse_event_content() {
    let mut acc = ToolCallAccumulator::new();
    let event = r#"data: {"choices":[{"delta":{"content":"Hello"}}]}"#;
    let results = parse_sse_event(event, &mut acc);
    assert_eq!(results.len(), 1);
    assert!(matches!(&results[0], StreamChunk::Content(t) if t == "Hello"));
}

#[test]
fn test_parse_sse_event_reasoning() {
    let mut acc = ToolCallAccumulator::new();
    let event = r#"data: {"choices":[{"delta":{"reasoning_content":"Thinking about it"}}]}"#;
    let results = parse_sse_event(event, &mut acc);
    assert_eq!(results.len(), 1);
    assert!(matches!(&results[0], StreamChunk::Reasoning(_)));
}

#[test]
fn test_parse_sse_event_usage() {
    let mut acc = ToolCallAccumulator::new();
    let event = r#"data: {"usage":{"prompt_tokens":10,"completion_tokens":5,"total_tokens":15}}"#;
    let results = parse_sse_event(event, &mut acc);
    assert_eq!(results.len(), 1);
    assert!(matches!(&results[0], StreamChunk::Usage(_, _)));
}

#[test]
fn test_parse_sse_event_empty_content() {
    let mut acc = ToolCallAccumulator::new();
    let event = r#"data: {"choices":[{"delta":{"content":""}}]}"#;
    let results = parse_sse_event(event, &mut acc);
    assert!(results.is_empty());
}

#[test]
fn test_parse_sse_event_no_data_prefix() {
    let mut acc = ToolCallAccumulator::new();
    let event = "not a data line";
    let results = parse_sse_event(event, &mut acc);
    assert!(results.is_empty());
}

#[test]
fn test_parse_sse_event_invalid_json() {
    let mut acc = ToolCallAccumulator::new();
    let event = "data: {invalid json}";
    let results = parse_sse_event(event, &mut acc);
    assert!(results.is_empty());
}

#[test]
fn test_parse_sse_event_multiline() {
    let mut acc = ToolCallAccumulator::new();
    let event = "event: message\ndata: [DONE]";
    let results = parse_sse_event(event, &mut acc);
    assert_eq!(results.len(), 1);
    assert!(matches!(results[0], StreamChunk::Done));
}

#[test]
fn test_retry_config_default() {
    let config = RetryConfig::default();
    assert_eq!(config.max_retries, 3);
    assert_eq!(config.initial_delay_ms, 1000);
    assert_eq!(config.max_delay_ms, 30000);
    assert!(config.retryable_status_codes.contains(&429));
    assert!(config.retryable_status_codes.contains(&500));
    assert!(config.retryable_status_codes.contains(&503));
}

#[test]
fn test_retry_config_from_settings() {
    let settings = crate::config::RetrySettings {
        max_retries: 9,
        base_delay_ms: 250,
        max_delay_ms: 12000,
    };
    let config = RetryConfig::from_settings(&settings);

    assert_eq!(config.max_retries, 9);
    assert_eq!(config.initial_delay_ms, 250);
    assert_eq!(config.max_delay_ms, 12000);
    assert!(config.retryable_status_codes.contains(&429));
    assert!(config.retryable_status_codes.contains(&500));
}

#[test]
fn test_retry_config_clone() {
    let config = RetryConfig::default();
    let cloned = config.clone();
    assert_eq!(cloned.max_retries, config.max_retries);
}

#[test]
fn test_retry_config_debug() {
    let config = RetryConfig::default();
    let debug = format!("{:?}", config);
    assert!(debug.contains("RetryConfig"));
    assert!(debug.contains("max_retries"));
}

#[test]
fn test_rand_jitter_range() {
    // Call multiple times and verify it returns values in [0, 1)
    for _ in 0..10 {
        let jitter = rand_jitter();
        assert!(jitter >= 0.0);
        assert!(jitter < 1.0);
    }
}

// ============================================
// Retry Logic Tests
// ============================================

#[test]
fn test_retry_config_custom_values() {
    let config = RetryConfig {
        max_retries: 5,
        initial_delay_ms: 500,
        max_delay_ms: 60000,
        retryable_status_codes: vec![429, 503],
    };
    assert_eq!(config.max_retries, 5);
    assert_eq!(config.initial_delay_ms, 500);
    assert_eq!(config.max_delay_ms, 60000);
    assert_eq!(config.retryable_status_codes.len(), 2);
    assert!(config.retryable_status_codes.contains(&429));
    assert!(config.retryable_status_codes.contains(&503));
}

#[test]
fn test_retry_config_status_code_check() {
    let config = RetryConfig::default();
    // Check that all expected retryable codes are present
    assert!(config.retryable_status_codes.contains(&429)); // Too Many Requests
    assert!(config.retryable_status_codes.contains(&500)); // Internal Server Error
    assert!(config.retryable_status_codes.contains(&502)); // Bad Gateway
    assert!(config.retryable_status_codes.contains(&503)); // Service Unavailable
    assert!(config.retryable_status_codes.contains(&504)); // Gateway Timeout

    // Verify non-retryable codes are not present
    assert!(!config.retryable_status_codes.contains(&400)); // Bad Request
    assert!(!config.retryable_status_codes.contains(&401)); // Unauthorized
    assert!(!config.retryable_status_codes.contains(&403)); // Forbidden
    assert!(!config.retryable_status_codes.contains(&404)); // Not Found
}

#[test]
fn test_exponential_backoff_calculation() {
    let config = RetryConfig::default();
    let mut delay_ms = config.initial_delay_ms;

    // Simulate exponential backoff without jitter
    let expected_delays = [1000, 2000, 4000, 8000, 16000, 30000]; // capped at max_delay_ms

    for (i, expected) in expected_delays.iter().enumerate() {
        if i > 0 {
            delay_ms = (delay_ms * 2).min(config.max_delay_ms);
        }
        assert_eq!(delay_ms, *expected, "Mismatch at iteration {}", i);
    }
}

#[test]
fn test_backoff_respects_max_delay() {
    let config = RetryConfig {
        max_retries: 10,
        initial_delay_ms: 10000,
        max_delay_ms: 15000,
        retryable_status_codes: vec![500],
    };

    let mut delay_ms = config.initial_delay_ms;

    // After first backoff: 10000 * 2 = 20000, but capped at 15000
    delay_ms = (delay_ms * 2).min(config.max_delay_ms);
    assert_eq!(delay_ms, 15000);

    // Subsequent backoffs should stay at max
    delay_ms = (delay_ms * 2).min(config.max_delay_ms);
    assert_eq!(delay_ms, 15000);
}

// ============================================
// Request Construction Tests
// ============================================

#[test]
fn test_chat_request_body_construction_basic() {
    // Test that basic chat request body is constructed correctly
    let messages = vec![Message::system("You are helpful"), Message::user("Hello")];

    let body = serde_json::json!({
        "model": "test-model",
        "messages": messages,
        "temperature": 0.7,
        "max_tokens": 4096,
        "stream": false,
    });

    // Verify the structure
    assert_eq!(body["model"], "test-model");
    assert_eq!(body["temperature"], 0.7);
    assert_eq!(body["max_tokens"], 4096);
    assert_eq!(body["stream"], false);
    assert!(body["messages"].is_array());
    assert_eq!(body["messages"].as_array().unwrap().len(), 2);
}

#[test]
fn test_chat_request_body_with_tools() {
    let messages = vec![Message::user("Read a file")];

    let tools = vec![ToolDefinition {
        def_type: "function".to_string(),
        function: FunctionDefinition {
            name: "file_read".to_string(),
            description: "Read a file".to_string(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string"}
                },
                "required": ["path"]
            }),
        },
    }];

    let mut body = serde_json::json!({
        "model": "test-model",
        "messages": messages,
        "temperature": 0.7,
        "max_tokens": 4096,
        "stream": false,
    });

    body["tools"] = serde_json::json!(tools);

    // Verify tools are included
    assert!(body.get("tools").is_some());
    let tools_array = body["tools"].as_array().unwrap();
    assert_eq!(tools_array.len(), 1);
    assert_eq!(tools_array[0]["function"]["name"], "file_read");
}

#[test]
fn test_chat_request_body_with_thinking_disabled() {
    let body = serde_json::json!({
        "model": "test-model",
        "messages": [],
        "thinking": {"type": "disabled"}
    });

    assert_eq!(body["thinking"]["type"], "disabled");
}

#[test]
fn test_chat_request_body_with_thinking_budget() {
    let budget_tokens = 2048;
    let body = serde_json::json!({
        "model": "test-model",
        "messages": [],
        "thinking": {
            "type": "enabled",
            "budget_tokens": budget_tokens
        }
    });

    assert_eq!(body["thinking"]["type"], "enabled");
    assert_eq!(body["thinking"]["budget_tokens"], budget_tokens);
}

// ============================================
// Response Parsing Tests
// ============================================

#[test]
fn test_parse_chat_response_basic() {
    let json = r#"{
            "id": "chatcmpl-123",
            "object": "chat.completion",
            "created": 1677652288,
            "model": "test-model",
            "choices": [{
                "index": 0,
                "message": {
                    "role": "assistant",
                    "content": "Hello! How can I help you today?"
                },
                "finish_reason": "stop"
            }],
            "usage": {
                "prompt_tokens": 9,
                "completion_tokens": 12,
                "total_tokens": 21
            }
        }"#;

    let response: ChatResponse = serde_json::from_str(json).unwrap();

    assert_eq!(response.id, "chatcmpl-123");
    assert_eq!(response.object, "chat.completion");
    assert_eq!(response.model, "test-model");
    assert_eq!(response.choices.len(), 1);
    assert_eq!(
        response.choices[0].message.content,
        "Hello! How can I help you today?"
    );
    assert_eq!(response.usage.prompt_tokens, 9);
    assert_eq!(response.usage.completion_tokens, 12);
    assert_eq!(response.usage.total_tokens, 21);
}

#[test]
fn test_parse_chat_response_with_tool_calls() {
    let json = r#"{
            "id": "chatcmpl-456",
            "object": "chat.completion",
            "created": 1677652288,
            "model": "test-model",
            "choices": [{
                "index": 0,
                "message": {
                    "role": "assistant",
                    "content": "",
                    "tool_calls": [{
                        "id": "call_abc123",
                        "type": "function",
                        "function": {
                            "name": "file_read",
                            "arguments": "{\"path\": \"/tmp/test.txt\"}"
                        }
                    }]
                },
                "finish_reason": "tool_calls"
            }],
            "usage": {
                "prompt_tokens": 15,
                "completion_tokens": 20,
                "total_tokens": 35
            }
        }"#;

    let response: ChatResponse = serde_json::from_str(json).unwrap();

    assert_eq!(
        response.choices[0].finish_reason,
        Some("tool_calls".to_string())
    );
    let tool_calls = response.choices[0].message.tool_calls.as_ref().unwrap();
    assert_eq!(tool_calls.len(), 1);
    assert_eq!(tool_calls[0].id, "call_abc123");
    assert_eq!(tool_calls[0].function.name, "file_read");
}

#[test]
fn test_parse_chat_response_with_reasoning() {
    let json = r#"{
            "id": "chatcmpl-789",
            "object": "chat.completion",
            "created": 1677652288,
            "model": "test-model",
            "choices": [{
                "index": 0,
                "message": {
                    "role": "assistant",
                    "content": "The answer is 42.",
                    "reasoning_content": "Let me think about this step by step..."
                },
                "reasoning_content": "Let me think about this step by step...",
                "finish_reason": "stop"
            }],
            "usage": {
                "prompt_tokens": 10,
                "completion_tokens": 50,
                "total_tokens": 60
            }
        }"#;

    let response: ChatResponse = serde_json::from_str(json).unwrap();

    assert_eq!(response.choices[0].message.content, "The answer is 42.");
    assert_eq!(
        response.choices[0].message.reasoning_content,
        Some("Let me think about this step by step...".to_string())
    );
}

#[test]
fn test_parse_chat_response_invalid_json() {
    let json = r#"{ invalid json }"#;
    let result: Result<ChatResponse, _> = serde_json::from_str(json);
    assert!(result.is_err());
}

#[test]
fn test_parse_chat_response_missing_required_fields() {
    // Missing "choices" field
    let json = r#"{
            "id": "chatcmpl-123",
            "object": "chat.completion",
            "created": 1677652288,
            "model": "test-model",
            "usage": {
                "prompt_tokens": 9,
                "completion_tokens": 12,
                "total_tokens": 21
            }
        }"#;

    let result: Result<ChatResponse, _> = serde_json::from_str(json);
    assert!(result.is_err());
}

// ============================================
// Error Handling Tests
// ============================================

#[test]
fn test_http_status_code_classification() {
    // Test that we can correctly identify retryable vs non-retryable status codes
    let config = RetryConfig::default();

    // Retryable status codes
    let retryable = [429, 500, 502, 503, 504];
    for code in retryable {
        assert!(
            config.retryable_status_codes.contains(&code),
            "Status {} should be retryable",
            code
        );
    }

    // Non-retryable status codes (client errors)
    let non_retryable = [400, 401, 403, 404, 405, 422];
    for code in non_retryable {
        assert!(
            !config.retryable_status_codes.contains(&code),
            "Status {} should NOT be retryable",
            code
        );
    }
}

#[test]
fn test_error_message_format() {
    // Test that error messages are properly formatted
    let status = 429u16;
    let error_text = "Rate limit exceeded. Please retry after 60 seconds.";
    let error = format!("API error {}: {}", status, error_text);

    assert!(error.contains("429"));
    assert!(error.contains("Rate limit"));
}

#[test]
fn test_parse_sse_event_with_tool_call() {
    // A complete tool call delta is emitted immediately mid-stream.
    let mut acc = ToolCallAccumulator::new();
    let event = r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_123","type":"function","function":{"name":"file_read","arguments":"{\"path\":\"/test\"}"}}]}}]}"#;
    let results = parse_sse_event(event, &mut acc);
    assert_eq!(results.len(), 1);
    let tc = match &results[0] {
        StreamChunk::ToolCall(tc) => tc,
        other => panic!("expected ToolCall, got {:?}", other),
    };
    assert_eq!(tc.id, "call_123");
    assert_eq!(tc.function.name, "file_read");
    assert!(tc.function.arguments.contains("/test"));

    // Already-emitted calls are not buffered for a later flush.
    let calls = acc.flush();
    assert!(calls.is_empty());
}

#[test]
fn test_parse_sse_event_incremental_tool_call() {
    // Test incremental tool call argument assembly
    let mut acc = ToolCallAccumulator::new();

    // First chunk: id, name, partial args
    let event1 = r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_456","type":"function","function":{"name":"file_write","arguments":"{\"path\":"}}]}}]}"#;
    let r1 = parse_sse_event(event1, &mut acc);
    assert!(r1.is_empty());

    // Second chunk: more args
    let event2 = r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"/tmp/test\","}}]}}]}"#;
    let r2 = parse_sse_event(event2, &mut acc);
    assert!(r2.is_empty());

    // Third chunk: finish args — the accumulated JSON object is now complete
    // and the call is emitted mid-stream.
    let event3 = r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"content\":\"hello\"}"}}]}}]}"#;
    let r3 = parse_sse_event(event3, &mut acc);
    assert_eq!(r3.len(), 1);
    assert!(matches!(&r3[0], StreamChunk::ToolCall(tc) if tc.id == "call_456"));

    // Nothing remains pending after the call is emitted.
    let calls = acc.flush();
    assert!(calls.is_empty());
}

#[test]
fn test_parse_sse_event_tool_calls_flushed_on_done() {
    // Incomplete tool calls are flushed before the Done marker.
    let mut acc = ToolCallAccumulator::new();

    let event1 = r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_789","type":"function","function":{"name":"git_status","arguments":"{"}}]}}]}"#;
    parse_sse_event(event1, &mut acc);

    let done_event = "data: [DONE]";
    let results = parse_sse_event(done_event, &mut acc);
    // Should have the flushed tool call + Done
    assert_eq!(results.len(), 2);
    assert!(matches!(&results[0], StreamChunk::ToolCall(tc) if tc.id == "call_789"));
    assert!(matches!(results[1], StreamChunk::Done));
}

#[test]
fn test_parse_sse_event_finish_reason() {
    // Test SSE event with finish_reason but no content.
    //
    // The parser now propagates finish_reason as a `FinishReason` chunk so
    // the agent can record it in per-turn debug artifacts. Older versions
    // dropped it; the new behaviour is that one chunk is emitted.
    let mut acc = ToolCallAccumulator::new();
    let event = r#"data: {"choices":[{"delta":{},"finish_reason":"stop"}]}"#;
    let results = parse_sse_event(event, &mut acc);
    assert_eq!(results.len(), 1);
    assert!(matches!(&results[0], StreamChunk::FinishReason(r) if r == "stop"));
}

#[test]
fn test_process_delta_progressive_emission() {
    // Complete calls are emitted as soon as their own arguments form valid JSON,
    // even while an earlier index is still accumulating arguments.
    let mut acc = ToolCallAccumulator::new();

    // Index 0 — first tool call (partial args)
    let delta0 = serde_json::json!({
        "index": 0, "id": "call_a", "type": "function",
        "function": {"name": "file_write", "arguments": "{\"path\":\"/a\","}
    });
    let result0 = acc.process_delta(&delta0);
    assert!(result0.is_none());

    // Index 1 starts before index 0 is fully complete, but its arguments are
    // already complete, so it is emitted immediately.
    let delta1 = serde_json::json!({
        "index": 1, "id": "call_b", "type": "function",
        "function": {"name": "file_read", "arguments": "{\"path\":\"/b\"}"}
    });
    let result1 = acc.process_delta(&delta1);
    assert!(result1.is_some());

    // Index 0 receives a late continuation chunk and is now complete.
    let delta0_late = serde_json::json!({
        "index": 0,
        "function": {"arguments": "\"content\":\"hello\"}"}
    });
    let result2 = acc.process_delta(&delta0_late);
    assert!(result2.is_some());

    let calls = acc.flush();
    assert!(calls.is_empty());
}

#[test]
fn test_parse_sse_event_flushes_on_finish_reason() {
    let mut acc = ToolCallAccumulator::new();

    // Buffer an incomplete tool call.
    let event1 = r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_finish","type":"function","function":{"name":"git_status","arguments":"{"}}]}}]}"#;
    let r1 = parse_sse_event(event1, &mut acc);
    assert!(r1.is_empty());

    let finish = r#"data: {"choices":[{"delta":{},"finish_reason":"tool_calls"}]}"#;
    let r2 = parse_sse_event(finish, &mut acc);
    // The pending call is flushed before the propagated finish_reason chunk.
    assert_eq!(r2.len(), 2);
    assert!(matches!(&r2[0], StreamChunk::ToolCall(tc) if tc.id == "call_finish"));
    assert!(matches!(&r2[1], StreamChunk::FinishReason(r) if r == "tool_calls"));
}

// ============================================
// API URL Construction Tests
// ============================================

#[test]
fn test_api_url_construction() {
    let base_url = "http://localhost:8000/v1";
    let url = format!("{}/chat/completions", base_url);
    assert_eq!(url, "http://localhost:8000/v1/chat/completions");
}

#[test]
fn test_api_url_construction_with_trailing_slash() {
    let base_url = "http://localhost:8000/v1/";
    let url = format!("{}/chat/completions", base_url.trim_end_matches('/'));
    assert_eq!(url, "http://localhost:8000/v1/chat/completions");
}

#[test]
fn test_api_url_construction_https() {
    let base_url = "https://api.example.com/v1";
    let url = format!("{}/chat/completions", base_url);
    assert_eq!(url, "https://api.example.com/v1/chat/completions");
}

// ============================================
// Stream Chunk Processing Tests
// ============================================

#[test]
fn test_stream_chunk_tool_call() {
    let tool_call = ToolCall {
        id: "call_test".to_string(),
        call_type: "function".to_string(),
        function: ToolFunction {
            name: "test_function".to_string(),
            arguments: r#"{"arg": "value"}"#.to_string(),
        },
    };

    let chunk = StreamChunk::ToolCall(tool_call.clone());
    if let StreamChunk::ToolCall(tc) = chunk {
        assert_eq!(tc.id, "call_test");
        assert_eq!(tc.function.name, "test_function");
    } else {
        panic!("Expected ToolCall variant");
    }
}

#[test]
fn test_multiple_sse_events_in_buffer() {
    let mut acc = ToolCallAccumulator::new();
    // Simulate multiple SSE events in a buffer (as would happen during streaming)
    let buffer = "data: {\"choices\":[{\"delta\":{\"content\":\"Hello\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\" world\"}}]}\n\n";

    let events: Vec<&str> = buffer.split("\n\n").filter(|s| !s.is_empty()).collect();
    assert_eq!(events.len(), 2);

    // First event
    let results1 = parse_sse_event(events[0], &mut acc);
    assert_eq!(results1.len(), 1);
    assert!(matches!(&results1[0], StreamChunk::Content(t) if t == "Hello"));

    // Second event
    let results2 = parse_sse_event(events[1], &mut acc);
    assert_eq!(results2.len(), 1);
    assert!(matches!(&results2[0], StreamChunk::Content(t) if t == " world"));
}

#[test]
fn test_parse_sse_event_with_whitespace() {
    let mut acc = ToolCallAccumulator::new();
    // Test SSE event with extra whitespace
    let event = "  data: [DONE]  ";
    // The parser strips "data: " prefix, should handle this
    let results = parse_sse_event(event.trim(), &mut acc);
    assert_eq!(results.len(), 1);
    assert!(matches!(results[0], StreamChunk::Done));
}

#[test]
fn test_retry_config_empty_retryable_codes() {
    // Edge case: no retryable status codes
    let config = RetryConfig {
        max_retries: 3,
        initial_delay_ms: 1000,
        max_delay_ms: 30000,
        retryable_status_codes: vec![],
    };

    assert!(!config.retryable_status_codes.contains(&500));
    assert!(!config.retryable_status_codes.contains(&429));
}

#[test]
fn test_retry_config_with_zero_retries() {
    // Edge case: no retries allowed
    let config = RetryConfig {
        max_retries: 0,
        initial_delay_ms: 1000,
        max_delay_ms: 30000,
        retryable_status_codes: vec![500],
    };

    assert_eq!(config.max_retries, 0);
    // With max_retries = 0, only 1 attempt (the initial one) should be made
}

#[test]
fn test_retry_config_with_zero_delays() {
    // Edge case: instant retries (no delay)
    let config = RetryConfig {
        max_retries: 3,
        initial_delay_ms: 0,
        max_delay_ms: 0,
        retryable_status_codes: vec![500],
    };

    assert_eq!(config.initial_delay_ms, 0);
    assert_eq!(config.max_delay_ms, 0);
    // Even with doubling, 0 * 2 = 0
}

#[tokio::test]
async fn test_stream_timeout_flushes_buffered_tool_calls() {
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        drain_http_request(&mut socket).await;
        let sse_event = r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_timeout","type":"function","function":{"name":"git_status","arguments":"{}"}}]}}]}

"#;
        let chunk = format!("{:X}\r\n{}\r\n", sse_event.len(), sse_event);
        let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{}",
                chunk
            );
        socket.write_all(response.as_bytes()).await.unwrap();
        // Keep connection open so the client hits its chunk timeout.
        tokio::time::sleep(Duration::from_millis(250)).await;
    });

    let response = reqwest::get(format!("http://{}", addr)).await.unwrap();
    let stream = StreamingResponse::new(response, Duration::from_millis(50), None);
    let mut rx = stream.into_channel().await;

    let first = rx.recv().await.unwrap().unwrap();
    assert!(matches!(
        first,
        StreamChunk::ToolCall(ToolCall { id, .. }) if id == "call_timeout"
    ));

    let second = rx.recv().await.unwrap();
    assert!(second.is_err());
    assert!(second
        .unwrap_err()
        .to_string()
        .contains("API Request timed out"));

    let _ = server.await;
}

// ============================================
// ============================================

/// The absolute deadline must bound the WHOLE body stream, independent of the
/// per-chunk timeout. Here the chunk timeout is long (10s) but the deadline is
/// short (150ms) and the server sends headers then stalls forever. Without the
/// deadline the stream would block for 10s on the first chunk; with it, the
/// stream must yield a Timeout promptly.
#[tokio::test]
async fn test_stream_deadline_bounds_stalled_body() {
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        drain_http_request(&mut socket).await;
        // Send only the response headers, then stall with the connection open —
        // no SSE body ever arrives.
        let response =
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
        socket.write_all(response.as_bytes()).await.unwrap();
        tokio::time::sleep(Duration::from_secs(2)).await;
    });

    let response = reqwest::get(format!("http://{}", addr)).await.unwrap();
    // Long per-chunk timeout, short absolute deadline: the deadline must win.
    let deadline = Some(std::time::Instant::now() + Duration::from_millis(150));
    let stream = StreamingResponse::new(response, Duration::from_secs(10), deadline);
    let mut rx = stream.into_channel().await;

    let started = std::time::Instant::now();
    let msg = rx.recv().await.unwrap();
    let elapsed = started.elapsed();

    assert!(
        msg.is_err(),
        "stream should end with an error at the deadline"
    );
    assert!(msg
        .unwrap_err()
        .to_string()
        .contains("API Request timed out"));
    assert!(
        elapsed < Duration::from_secs(2),
        "deadline (150ms) must bound the stall, not the 10s chunk timeout — took {elapsed:?}"
    );

    let _ = server.await;
}

// ============================================
// ToolCallAccumulator Tests
// ============================================

#[test]
fn test_tool_call_accumulator_new_is_empty() {
    let mut acc = ToolCallAccumulator::new();
    let calls = acc.flush();
    assert!(calls.is_empty());
}

#[test]
fn test_tool_call_accumulator_single_delta() {
    let mut acc = ToolCallAccumulator::new();
    let delta = serde_json::json!({
        "index": 0,
        "id": "call_single",
        "type": "function",
        "function": {"name": "test_fn", "arguments": "{\"key\":\"value\"}"}
    });
    let result = acc.process_delta(&delta);
    assert!(result.is_some(), "complete deltas should emit immediately");
    let tc = result.unwrap();
    assert_eq!(tc.id, "call_single");
    assert_eq!(tc.call_type, "function");
    assert_eq!(tc.function.name, "test_fn");
    assert_eq!(tc.function.arguments, "{\"key\":\"value\"}");

    // Already-emitted calls are not buffered for a later flush.
    let calls = acc.flush();
    assert!(calls.is_empty());
}

#[test]
fn test_tool_call_accumulator_continuation_appends_args() {
    let mut acc = ToolCallAccumulator::new();

    // First delta with partial args
    let d1 = serde_json::json!({
        "index": 0,
        "id": "call_multi",
        "type": "function",
        "function": {"name": "write", "arguments": "{\"path\":"}
    });
    acc.process_delta(&d1);

    // Continuation delta: same index, only args
    let d2 = serde_json::json!({
        "index": 0,
        "function": {"arguments": "\"/tmp/f\","}
    });
    acc.process_delta(&d2);

    // Another continuation completes the JSON object.
    let d3 = serde_json::json!({
        "index": 0,
        "function": {"arguments": "\"data\":\"hi\"}"}
    });
    let result = acc.process_delta(&d3);
    assert!(result.is_some());
    let tc = result.unwrap();
    assert_eq!(tc.id, "call_multi");
    assert_eq!(tc.function.name, "write");
    assert_eq!(
        tc.function.arguments,
        "{\"path\":\"/tmp/f\",\"data\":\"hi\"}"
    );

    let calls = acc.flush();
    assert!(calls.is_empty());
}

#[test]
fn test_tool_call_accumulator_updates_id_type_name_on_continuation() {
    let mut acc = ToolCallAccumulator::new();

    // First delta with empty id/type (some backends do this)
    let d1 = serde_json::json!({
        "index": 0,
        "function": {"arguments": "{\"a\":1"}
    });
    acc.process_delta(&d1);

    // Second delta provides id, type, name and completes the JSON object.
    let d2 = serde_json::json!({
        "index": 0,
        "id": "call_late_id",
        "type": "function",
        "function": {"name": "late_fn", "arguments": "}"}
    });
    let result = acc.process_delta(&d2);
    assert!(result.is_some());
    let tc = result.unwrap();
    assert_eq!(tc.id, "call_late_id");
    assert_eq!(tc.call_type, "function");
    assert_eq!(tc.function.name, "late_fn");
    assert_eq!(tc.function.arguments, "{\"a\":1}");

    let calls = acc.flush();
    assert!(calls.is_empty());
}

#[test]
fn test_tool_call_accumulator_multiple_indices_sorted() {
    let mut acc = ToolCallAccumulator::new();

    // Insert index 2 first (incomplete args so it stays pending)
    let d2 = serde_json::json!({
        "index": 2, "id": "call_c", "type": "function",
        "function": {"name": "fn_c", "arguments": "{"}
    });
    assert!(acc.process_delta(&d2).is_none());

    // Then index 0
    let d0 = serde_json::json!({
        "index": 0, "id": "call_a", "type": "function",
        "function": {"name": "fn_a", "arguments": "{"}
    });
    assert!(acc.process_delta(&d0).is_none());

    // Then index 1
    let d1 = serde_json::json!({
        "index": 1, "id": "call_b", "type": "function",
        "function": {"name": "fn_b", "arguments": "{"}
    });
    assert!(acc.process_delta(&d1).is_none());

    let calls = acc.flush();
    assert_eq!(calls.len(), 3);
    // Should be sorted by index regardless of insertion order
    assert_eq!(calls[0].id, "call_a");
    assert_eq!(calls[1].id, "call_b");
    assert_eq!(calls[2].id, "call_c");
}

#[test]
fn test_tool_call_accumulator_delta_missing_index_returns_none() {
    let mut acc = ToolCallAccumulator::new();
    // Delta with no index field at all
    let delta = serde_json::json!({
        "id": "call_no_idx",
        "function": {"name": "fn", "arguments": "{}"}
    });
    let result = acc.process_delta(&delta);
    assert!(result.is_none());

    // Nothing was buffered because index was missing
    let calls = acc.flush();
    assert!(calls.is_empty());
}

#[test]
fn test_tool_call_accumulator_flush_clears_pending() {
    let mut acc = ToolCallAccumulator::new();
    // Use incomplete args so the call stays pending until flush.
    let delta = serde_json::json!({
        "index": 0, "id": "call_x", "type": "function",
        "function": {"name": "fn_x", "arguments": "{"}
    });
    assert!(acc.process_delta(&delta).is_none());

    let calls1 = acc.flush();
    assert_eq!(calls1.len(), 1);

    // Second flush should be empty
    let calls2 = acc.flush();
    assert!(calls2.is_empty());
}

#[test]
fn test_tool_call_accumulator_default_trait() {
    let mut acc = ToolCallAccumulator::default();
    let calls = acc.flush();
    assert!(calls.is_empty());
}

// ============================================
// Extended parse_sse_event Tests
// ============================================

#[test]
fn test_parse_sse_content_and_usage_same_event() {
    let mut acc = ToolCallAccumulator::new();
    let event = r#"data: {"choices":[{"delta":{"content":"hi"}}],"usage":{"prompt_tokens":5,"completion_tokens":2,"total_tokens":7}}"#;
    let results = parse_sse_event(event, &mut acc);
    assert_eq!(results.len(), 2);
    assert!(matches!(&results[0], StreamChunk::Content(t) if t == "hi"));
    assert!(matches!(&results[1], StreamChunk::Usage(u, _) if u.total_tokens == 7));
}

#[test]
fn test_parse_sse_reasoning_and_content_same_event() {
    let mut acc = ToolCallAccumulator::new();
    let event =
        r#"data: {"choices":[{"delta":{"content":"answer","reasoning_content":"thinking"}}]}"#;
    let results = parse_sse_event(event, &mut acc);
    assert_eq!(results.len(), 2);
    assert!(matches!(&results[0], StreamChunk::Content(t) if t == "answer"));
    assert!(matches!(&results[1], StreamChunk::Reasoning(t) if t == "thinking"));
}

#[test]
fn test_parse_sse_empty_reasoning_not_emitted() {
    let mut acc = ToolCallAccumulator::new();
    let event = r#"data: {"choices":[{"delta":{"reasoning_content":""}}]}"#;
    let results = parse_sse_event(event, &mut acc);
    assert!(results.is_empty());
}

#[test]
fn test_parse_sse_multiple_tool_call_deltas_in_one_event() {
    let mut acc = ToolCallAccumulator::new();
    // Both deltas are complete, so both are emitted immediately.
    let event = r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c1","type":"function","function":{"name":"fn1","arguments":"{}"}},{"index":1,"id":"c2","type":"function","function":{"name":"fn2","arguments":"{}"}}]}}]}"#;
    let results = parse_sse_event(event, &mut acc);
    assert_eq!(results.len(), 2);
    assert!(matches!(&results[0], StreamChunk::ToolCall(tc) if tc.function.name == "fn1"));
    assert!(matches!(&results[1], StreamChunk::ToolCall(tc) if tc.function.name == "fn2"));

    let calls = acc.flush();
    assert!(calls.is_empty());
}

#[test]
fn test_parse_sse_finish_reason_flushes_tool_calls() {
    let mut acc = ToolCallAccumulator::new();

    // First event: buffer an incomplete tool call.
    let event1 = r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c_fin","type":"function","function":{"name":"read","arguments":"{"}}]}}]}"#;
    let r1 = parse_sse_event(event1, &mut acc);
    assert!(r1.is_empty());

    // Second event with finish_reason: should flush the buffered tool call
    // and propagate the finish_reason as its own chunk.
    let event2 = r#"data: {"choices":[{"delta":{},"finish_reason":"tool_calls"}]}"#;
    let r2 = parse_sse_event(event2, &mut acc);
    assert_eq!(r2.len(), 2);
    assert!(matches!(&r2[0], StreamChunk::ToolCall(tc) if tc.id == "c_fin"));
    assert!(matches!(&r2[1], StreamChunk::FinishReason(r) if r == "tool_calls"));
}

#[test]
fn test_parse_sse_done_flushes_multiple_tool_calls() {
    let mut acc = ToolCallAccumulator::new();

    // Buffer two incomplete tool calls
    let d0 = serde_json::json!({
        "index": 0, "id": "a", "type": "function",
        "function": {"name": "fn_a", "arguments": "{"}
    });
    let d1 = serde_json::json!({
        "index": 1, "id": "b", "type": "function",
        "function": {"name": "fn_b", "arguments": "{"}
    });
    assert!(acc.process_delta(&d0).is_none());
    assert!(acc.process_delta(&d1).is_none());

    let results = parse_sse_event("data: [DONE]", &mut acc);
    // Should be: ToolCall(a), ToolCall(b), Done
    assert_eq!(results.len(), 3);
    assert!(matches!(&results[0], StreamChunk::ToolCall(tc) if tc.id == "a"));
    assert!(matches!(&results[1], StreamChunk::ToolCall(tc) if tc.id == "b"));
    assert!(matches!(&results[2], StreamChunk::Done));
}

#[test]
fn test_parse_sse_event_json_without_choices() {
    let mut acc = ToolCallAccumulator::new();
    // Valid JSON but no choices key
    let event = r#"data: {"id":"chatcmpl-123","model":"test"}"#;
    let results = parse_sse_event(event, &mut acc);
    assert!(results.is_empty());
}

#[test]
fn test_parse_sse_event_usage_with_invalid_structure() {
    let mut acc = ToolCallAccumulator::new();
    // Usage fields are serde(default) now: an object with only unknown fields
    // deserializes to a zeroed Usage instead of being dropped.
    let event = r#"data: {"usage":{"invalid":"fields"}}"#;
    let results = parse_sse_event(event, &mut acc);
    assert_eq!(results.len(), 1);
    assert!(matches!(&results[0], StreamChunk::Usage(u, _) if u.total_tokens == 0));

    // A non-object usage still cannot deserialize and is dropped (with a
    // warn! log so the undercounting is visible).
    let event = r#"data: {"usage":"not-an-object"}"#;
    let results = parse_sse_event(event, &mut acc);
    assert!(results.is_empty());
}

#[test]
fn test_parse_sse_event_multiple_data_lines() {
    let mut acc = ToolCallAccumulator::new();
    // Multiple data: lines in one SSE event (spec says to concatenate)
    // Our implementation processes each line independently
    let event = "data: {\"choices\":[{\"delta\":{\"content\":\"A\"}}]}\ndata: {\"choices\":[{\"delta\":{\"content\":\"B\"}}]}";
    let results = parse_sse_event(event, &mut acc);
    assert_eq!(results.len(), 2);
    assert!(matches!(&results[0], StreamChunk::Content(t) if t == "A"));
    assert!(matches!(&results[1], StreamChunk::Content(t) if t == "B"));
}

#[test]
fn test_parse_sse_event_choices_empty_array() {
    let mut acc = ToolCallAccumulator::new();
    let event = r#"data: {"choices":[]}"#;
    let results = parse_sse_event(event, &mut acc);
    assert!(results.is_empty());
}

#[test]
fn test_parse_sse_event_choices_no_delta() {
    let mut acc = ToolCallAccumulator::new();
    let event = r#"data: {"choices":[{"index":0}]}"#;
    let results = parse_sse_event(event, &mut acc);
    assert!(results.is_empty());
}

// ============================================
// ApiClient Construction Tests
// ============================================

#[test]
fn test_api_client_new_default_config() {
    let config = crate::config::Config::default();
    let client = ApiClient::new(&config);
    assert!(client.is_ok());
    let client = client.unwrap();
    assert_eq!(client.base_url, config.endpoint);
}

#[test]
fn test_api_client_new_custom_endpoint() {
    let config = crate::config::Config {
        endpoint: "https://api.example.com/v1".to_string(),
        ..Default::default()
    };
    let client = ApiClient::new(&config).unwrap();
    assert_eq!(client.base_url, "https://api.example.com/v1");
}

#[test]
fn test_api_client_new_respects_step_timeout() {
    let mut config = crate::config::Config::default();
    config.agent.step_timeout_secs = 120;
    let client = ApiClient::new(&config);
    assert!(client.is_ok());
}

#[test]
fn test_api_client_new_enforces_minimum_timeout() {
    let mut config = crate::config::Config::default();
    config.agent.step_timeout_secs = 10; // Below 60s minimum
    let client = ApiClient::new(&config);
    assert!(client.is_ok());
    // The timeout should be max(10, 60) = 60
}

#[test]
fn test_api_client_with_retry_config() {
    let config = crate::config::Config::default();
    let client = ApiClient::new(&config).unwrap();
    let custom_retry = RetryConfig {
        max_retries: 10,
        initial_delay_ms: 200,
        max_delay_ms: 5000,
        retryable_status_codes: vec![429],
    };
    let client = client.with_retry_config(custom_retry);
    assert_eq!(client.retry_config.max_retries, 10);
    assert_eq!(client.retry_config.initial_delay_ms, 200);
    assert_eq!(client.retry_config.max_delay_ms, 5000);
    assert_eq!(client.retry_config.retryable_status_codes, vec![429]);
}

#[test]
fn test_api_client_new_uses_retry_from_config() {
    let mut config = crate::config::Config::default();
    config.retry = crate::config::RetrySettings {
        max_retries: 7,
        base_delay_ms: 500,
        max_delay_ms: 10000,
    };
    let client = ApiClient::new(&config).unwrap();
    assert_eq!(client.retry_config.max_retries, 7);
    assert_eq!(client.retry_config.initial_delay_ms, 500);
    assert_eq!(client.retry_config.max_delay_ms, 10000);
}

#[test]
fn test_api_client_clone() {
    let config = crate::config::Config::default();
    let client = ApiClient::new(&config).unwrap();
    let cloned = client.clone();
    assert_eq!(cloned.base_url, client.base_url);
    assert_eq!(
        cloned.retry_config.max_retries,
        client.retry_config.max_retries
    );
}

// ============================================
// ApiClient HTTP Tests (with real TCP server)
// ============================================

#[tokio::test]
async fn test_api_client_chat_success() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = vec![0u8; 4096];
        let _ = socket.read(&mut buf).await.unwrap();

        let body = r#"{"id":"c-1","object":"chat.completion","created":123,"model":"test","choices":[{"index":0,"message":{"role":"assistant","content":"Hello world"},"finish_reason":"stop"}],"usage":{"prompt_tokens":5,"completion_tokens":3,"total_tokens":8}}"#;
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            body
        );
        socket.write_all(response.as_bytes()).await.unwrap();
    });

    let config = crate::config::Config {
        endpoint: format!("http://127.0.0.1:{}/v1", addr.port()),
        api_key: None,
        ..Default::default()
    };

    let client = ApiClient::new(&config).unwrap();
    let messages = vec![Message::user("Hi")];
    let result = client.chat(messages, None, ThinkingMode::Enabled).await;
    assert!(result.is_ok());
    let resp = result.unwrap();
    assert_eq!(resp.choices[0].message.content, "Hello world");
    assert_eq!(resp.usage.total_tokens, 8);

    let _ = server.await;
}

#[tokio::test]
async fn test_api_client_chat_with_api_key() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = vec![0u8; 16384];
        let n = socket.read(&mut buf).await.unwrap();
        let request = String::from_utf8_lossy(&buf[..n]);
        let request_lower = request.to_lowercase();
        // reqwest may use lowercase header names (HTTP/2 style)
        assert!(
            request_lower.contains("authorization: bearer test-key-123")
                || request.contains("Authorization: Bearer test-key-123"),
            "Expected Bearer token in request headers. Got:\n{}",
            &request[..request.len().min(500)]
        );

        let body = r#"{"id":"c-2","object":"chat.completion","created":123,"model":"test","choices":[{"index":0,"message":{"role":"assistant","content":"ok"},"finish_reason":"stop"}],"usage":{"prompt_tokens":1,"completion_tokens":1,"total_tokens":2}}"#;
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            body
        );
        socket.write_all(response.as_bytes()).await.unwrap();
    });

    let mut config = crate::config::Config::default();
    config.endpoint = format!("http://127.0.0.1:{}/v1", addr.port());
    config.api_key = Some(crate::config::RedactedString::new(
        "test-key-123".to_string(),
    ));

    let client = ApiClient::new(&config).unwrap();
    let result = client
        .chat(vec![Message::user("test")], None, ThinkingMode::Enabled)
        .await;
    assert!(
        result.is_ok(),
        "chat with api_key failed: {:?}",
        result.err()
    );

    let _ = server.await;
}

#[tokio::test]
async fn test_api_client_chat_thinking_disabled_inserts_system_msg() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = vec![0u8; 16384];
        let n = socket.read(&mut buf).await.unwrap();
        let request_str = String::from_utf8_lossy(&buf[..n]);

        // Extract body after the blank line separator
        if let Some(body_start) = request_str.find("\r\n\r\n") {
            let body = &request_str[body_start + 4..];
            // Verify the system message about disabling thinking was inserted
            assert!(
                body.contains("CRITICAL INSTRUCTION"),
                "Expected CRITICAL INSTRUCTION system message in request body"
            );
        }

        let body = r#"{"id":"c-3","object":"chat.completion","created":123,"model":"test","choices":[{"index":0,"message":{"role":"assistant","content":"direct"},"finish_reason":"stop"}],"usage":{"prompt_tokens":1,"completion_tokens":1,"total_tokens":2}}"#;
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            body
        );
        socket.write_all(response.as_bytes()).await.unwrap();
    });

    let config = crate::config::Config {
        endpoint: format!("http://127.0.0.1:{}/v1", addr.port()),
        ..Default::default()
    };

    let client = ApiClient::new(&config).unwrap();
    let result = client
        .chat(vec![Message::user("hello")], None, ThinkingMode::Disabled)
        .await;
    assert!(result.is_ok());

    let _ = server.await;
}

#[tokio::test]
async fn test_api_client_chat_thinking_budget() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = vec![0u8; 16384];
        let n = socket.read(&mut buf).await.unwrap();
        let request_str = String::from_utf8_lossy(&buf[..n]);

        // Extract body
        if let Some(body_start) = request_str.find("\r\n\r\n") {
            let body = &request_str[body_start + 4..];
            // Verify the thinking budget is present
            assert!(
                body.contains("budget_tokens"),
                "Expected budget_tokens in request body"
            );
            assert!(body.contains("4096"), "Expected budget value 4096 in body");
        }

        let body = r#"{"id":"c-4","object":"chat.completion","created":123,"model":"test","choices":[{"index":0,"message":{"role":"assistant","content":"thought"},"finish_reason":"stop"}],"usage":{"prompt_tokens":1,"completion_tokens":1,"total_tokens":2}}"#;
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            body
        );
        socket.write_all(response.as_bytes()).await.unwrap();
    });

    let config = crate::config::Config {
        endpoint: format!("http://127.0.0.1:{}/v1", addr.port()),
        model: "claude-sonnet-4".to_string(),
        ..Default::default()
    };

    let client = ApiClient::new(&config).unwrap();
    let result = client
        .chat(
            vec![Message::user("think")],
            None,
            ThinkingMode::Budget(4096),
        )
        .await;
    assert!(result.is_ok());

    let _ = server.await;
}

#[tokio::test]
async fn test_api_client_chat_thinking_budget_omitted_on_non_anthropic_endpoint() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = vec![0u8; 16384];
        let n = socket.read(&mut buf).await.unwrap();
        let request_str = String::from_utf8_lossy(&buf[..n]);

        if let Some(body_start) = request_str.find("\r\n\r\n") {
            let parsed: serde_json::Value =
                serde_json::from_str(&request_str[body_start + 4..]).unwrap();
            assert!(
                parsed.get("thinking").is_none(),
                "Anthropic-proprietary `thinking` payload must NOT be emitted on non-Anthropic endpoint/model: {parsed}"
            );
        }

        let body = r#"{"id":"c-4b","object":"chat.completion","created":123,"model":"test","choices":[{"index":0,"message":{"role":"assistant","content":"thought"},"finish_reason":"stop"}],"usage":{"prompt_tokens":1,"completion_tokens":1,"total_tokens":2}}"#;
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            body
        );
        socket.write_all(response.as_bytes()).await.unwrap();
    });

    let config = crate::config::Config {
        endpoint: format!("http://127.0.0.1:{}/v1", addr.port()),
        model: "qwen3-32b".to_string(),
        ..Default::default()
    };

    let client = ApiClient::new(&config).unwrap();
    let result = client
        .chat(
            vec![Message::user("think")],
            None,
            ThinkingMode::Budget(4096),
        )
        .await;
    assert!(result.is_ok());

    let _ = server.await;
}

#[tokio::test]
async fn test_api_client_chat_with_tools_in_body() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = vec![0u8; 16384];
        let n = socket.read(&mut buf).await.unwrap();
        let request_str = String::from_utf8_lossy(&buf[..n]);

        if let Some(body_start) = request_str.find("\r\n\r\n") {
            let body = &request_str[body_start + 4..];
            assert!(body.contains("\"tools\""), "Expected tools in request body");
            assert!(body.contains("my_tool"), "Expected my_tool name in body");
        }

        let body = r#"{"id":"c-5","object":"chat.completion","created":123,"model":"test","choices":[{"index":0,"message":{"role":"assistant","content":"done"},"finish_reason":"stop"}],"usage":{"prompt_tokens":1,"completion_tokens":1,"total_tokens":2}}"#;
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            body
        );
        socket.write_all(response.as_bytes()).await.unwrap();
    });

    let config = crate::config::Config {
        endpoint: format!("http://127.0.0.1:{}/v1", addr.port()),
        agent: crate::config::AgentConfig {
            native_function_calling: true,
            ..Default::default()
        },
        ..Default::default()
    };

    let tools = vec![ToolDefinition {
        def_type: "function".to_string(),
        function: FunctionDefinition {
            name: "my_tool".to_string(),
            description: "A tool".to_string(),
            parameters: serde_json::json!({"type": "object"}),
        },
    }];

    let client = ApiClient::new(&config).unwrap();
    let result = client
        .chat(
            vec![Message::user("use tool")],
            Some(tools),
            ThinkingMode::Enabled,
        )
        .await;
    assert!(result.is_ok());

    server.await.unwrap();
}

#[tokio::test]
async fn test_api_client_non_retryable_error() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = vec![0u8; 4096];
        let _ = socket.read(&mut buf).await.unwrap();

        let body = r#"{"error":"Unauthorized"}"#;
        let response = format!(
                "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            );
        socket.write_all(response.as_bytes()).await.unwrap();
    });

    let config = crate::config::Config {
        endpoint: format!("http://127.0.0.1:{}/v1", addr.port()),
        ..Default::default()
    };

    let client = ApiClient::new(&config).unwrap();
    let result = client
        .chat(vec![Message::user("test")], None, ThinkingMode::Enabled)
        .await;
    assert!(result.is_err());
    let err_str = result.unwrap_err().to_string();
    assert!(
        err_str.contains("401"),
        "Expected 401 in error: {}",
        err_str
    );

    let _ = server.await;
}

#[tokio::test]
async fn test_api_client_retryable_then_success() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        // First request: 500 error
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = vec![0u8; 8192];
        let _ = socket.read(&mut buf).await.unwrap();

        let body = r#"{"error":"Internal Server Error"}"#;
        let response = format!(
                "HTTP/1.1 500 Internal Server Error\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            );
        socket.write_all(response.as_bytes()).await.unwrap();
        drop(socket);

        // Second request: success
        let (mut socket2, _) = listener.accept().await.unwrap();
        let mut buf2 = vec![0u8; 8192];
        let _ = socket2.read(&mut buf2).await.unwrap();

        let body2 = r#"{"id":"c-retry","object":"chat.completion","created":123,"model":"test","choices":[{"index":0,"message":{"role":"assistant","content":"recovered"},"finish_reason":"stop"}],"usage":{"prompt_tokens":1,"completion_tokens":1,"total_tokens":2}}"#;
        let response2 = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
            body2.len(),
            body2
        );
        socket2.write_all(response2.as_bytes()).await.unwrap();
    });

    let mut config = crate::config::Config::default();
    config.endpoint = format!("http://127.0.0.1:{}/v1", addr.port());
    config.retry = crate::config::RetrySettings {
        max_retries: 3,
        base_delay_ms: 10, // Very short delay for tests
        max_delay_ms: 50,
    };

    let client = ApiClient::new(&config).unwrap();
    let result = client
        .chat(vec![Message::user("retry")], None, ThinkingMode::Enabled)
        .await;
    assert!(result.is_ok());
    assert_eq!(result.unwrap().choices[0].message.content, "recovered");

    let _ = server.await;
}

#[tokio::test]
async fn test_api_client_all_retries_exhausted() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        // Respond with 500 for every attempt (initial + 1 retry = 2 total)
        for _ in 0..2 {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 8192];
            let _ = socket.read(&mut buf).await.unwrap();

            let body = r#"{"error":"Server Error"}"#;
            let response = format!(
                    "HTTP/1.1 500 Internal Server Error\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                    body.len(),
                    body
                );
            socket.write_all(response.as_bytes()).await.unwrap();
        }
    });

    let mut config = crate::config::Config::default();
    config.endpoint = format!("http://127.0.0.1:{}/v1", addr.port());
    config.retry = crate::config::RetrySettings {
        max_retries: 1,
        base_delay_ms: 10,
        max_delay_ms: 20,
    };

    let client = ApiClient::new(&config).unwrap();
    let result = client
        .chat(vec![Message::user("fail")], None, ThinkingMode::Enabled)
        .await;
    assert!(result.is_err());
    let err_str = result.unwrap_err().to_string();
    assert!(
        err_str.contains("500") || err_str.contains("Server Error"),
        "Expected server error, got: {}",
        err_str
    );

    let _ = server.await;
}

#[tokio::test]
async fn test_api_client_completion_success() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = vec![0u8; 8192];
        let n = socket.read(&mut buf).await.unwrap();
        let request = String::from_utf8_lossy(&buf[..n]);
        // Verify it goes to /completions endpoint
        assert!(request.contains("POST") && request.contains("/completions"));

        let body = r#"{"id":"cmpl-1","object":"text_completion","created":123,"model":"test","choices":[{"text":"completed text","index":0,"finish_reason":"stop"}],"usage":{"prompt_tokens":3,"completion_tokens":4,"total_tokens":7}}"#;
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            body
        );
        socket.write_all(response.as_bytes()).await.unwrap();
    });

    let config = crate::config::Config {
        endpoint: format!("http://127.0.0.1:{}/v1", addr.port()),
        ..Default::default()
    };

    let client = ApiClient::new(&config).unwrap();
    let result = client.completion("fn main() {", Some(100), None).await;
    assert!(result.is_ok());
    let resp = result.unwrap();
    assert_eq!(resp.choices[0].text, "completed text");

    let _ = server.await;
}

#[tokio::test]
async fn test_api_client_completion_error() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = vec![0u8; 8192];
        let _ = socket.read(&mut buf).await.unwrap();

        let body = r#"{"error":"bad request"}"#;
        let response = format!(
                "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            );
        socket.write_all(response.as_bytes()).await.unwrap();
    });

    let config = crate::config::Config {
        endpoint: format!("http://127.0.0.1:{}/v1", addr.port()),
        ..Default::default()
    };

    let client = ApiClient::new(&config).unwrap();
    let result = client.completion("test", None, None).await;
    assert!(result.is_err());
    let err_str = result.unwrap_err().to_string();
    assert!(
        err_str.contains("400"),
        "Expected 400 in error: {}",
        err_str
    );

    let _ = server.await;
}

// ============================================
// Streaming Tests (with real TCP server)
// ============================================

/// Drain the HTTP request headers from the socket before sending a response.
/// On Windows, writing a response without reading the request causes
/// ConnectionAborted (OS error 10053).
async fn drain_http_request(socket: &mut tokio::net::TcpStream) {
    use tokio::io::AsyncReadExt;
    let mut buf = [0u8; 1024];
    let mut total = Vec::new();
    loop {
        let n = socket.read(&mut buf).await.unwrap_or(0);
        if n == 0 {
            break;
        }
        total.extend_from_slice(&buf[..n]);
        // End of HTTP headers is marked by \r\n\r\n
        if total.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }
}

#[tokio::test]
async fn test_streaming_response_collect() {
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        drain_http_request(&mut socket).await;
        let events = vec![
            r#"data: {"choices":[{"delta":{"content":"Hello"}}]}"#,
            r#"data: {"choices":[{"delta":{"content":" world"}}]}"#,
            r#"data: {"usage":{"prompt_tokens":5,"completion_tokens":2,"total_tokens":7}}"#,
            "data: [DONE]",
        ];

        let mut full_body = String::new();
        for event in &events {
            full_body.push_str(event);
            full_body.push_str("\n\n");
        }

        let chunk = format!("{:X}\r\n{}\r\n", full_body.len(), full_body);
        let end_chunk = "0\r\n\r\n";
        let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{}{}",
                chunk, end_chunk
            );
        socket.write_all(response.as_bytes()).await.unwrap();
    });

    let response = reqwest::get(format!("http://{}", addr)).await.unwrap();
    let stream = StreamingResponse::new(response, Duration::from_secs(5), None);
    let result = stream.collect().await;
    assert!(result.is_ok());
    let chat_resp = result.unwrap();
    assert_eq!(chat_resp.choices[0].message.content, "Hello world");
    assert_eq!(chat_resp.id, "streamed");
    assert_eq!(chat_resp.usage.total_tokens, 7);

    let _ = server.await;
}

#[tokio::test]
async fn test_streaming_response_collect_with_reasoning() {
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        drain_http_request(&mut socket).await;
        let events = vec![
            r#"data: {"choices":[{"delta":{"reasoning_content":"Let me think"}}]}"#,
            r#"data: {"choices":[{"delta":{"content":"The answer"}}]}"#,
            "data: [DONE]",
        ];

        let mut full_body = String::new();
        for event in &events {
            full_body.push_str(event);
            full_body.push_str("\n\n");
        }

        let chunk = format!("{:X}\r\n{}\r\n", full_body.len(), full_body);
        let end_chunk = "0\r\n\r\n";
        let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{}{}",
                chunk, end_chunk
            );
        socket.write_all(response.as_bytes()).await.unwrap();
    });

    let response = reqwest::get(format!("http://{}", addr)).await.unwrap();
    let stream = StreamingResponse::new(response, Duration::from_secs(5), None);
    let result = stream.collect().await;
    assert!(result.is_ok());
    let chat_resp = result.unwrap();
    assert_eq!(chat_resp.choices[0].message.content, "The answer");
    assert_eq!(
        chat_resp.choices[0].message.reasoning_content,
        Some("Let me think".to_string())
    );
    assert!(chat_resp.usage.is_estimated_reasoning());
    assert!(chat_resp.usage.estimated_reasoning_tokens.is_some());
    assert_eq!(chat_resp.usage.reported_reasoning_tokens(), None);
    assert_eq!(
        chat_resp.usage.reasoning_tokens(),
        chat_resp.usage.estimated_reasoning_tokens
    );

    let _ = server.await;
}

#[tokio::test]
async fn test_streaming_response_preserves_authoritative_reasoning() {
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        drain_http_request(&mut socket).await;
        let events = vec![
            r#"data: {"choices":[{"delta":{"reasoning_content":"Step 1..."}}]}"#,
            r#"data: {"choices":[{"delta":{"content":"Done"}}],"usage":{"prompt_tokens":10,"completion_tokens":25,"total_tokens":35,"completion_tokens_details":{"reasoning_tokens":18}}}"#,
            "data: [DONE]",
        ];

        let mut full_body = String::new();
        for event in &events {
            full_body.push_str(event);
            full_body.push_str("\n\n");
        }

        let chunk = format!("{:X}\r\n{}\r\n", full_body.len(), full_body);
        let end_chunk = "0\r\n\r\n";
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{}{}",
            chunk, end_chunk
        );
        socket.write_all(response.as_bytes()).await.unwrap();
    });

    let response = reqwest::get(format!("http://{}", addr)).await.unwrap();
    let stream = StreamingResponse::new(response, Duration::from_secs(5), None);
    let result = stream.collect().await;
    assert!(result.is_ok());
    let chat_resp = result.unwrap();
    assert_eq!(chat_resp.choices[0].message.content, "Done");
    assert_eq!(chat_resp.usage.reported_reasoning_tokens(), Some(18));
    assert_eq!(chat_resp.usage.reasoning_tokens(), Some(18));
    assert_eq!(chat_resp.usage.estimated_reasoning_tokens, None);
    assert!(!chat_resp.usage.is_estimated_reasoning());

    let _ = server.await;
}

#[tokio::test]
async fn test_streaming_response_collect_with_tool_calls() {
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        drain_http_request(&mut socket).await;
        let events = vec![
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_collect","type":"function","function":{"name":"file_read","arguments":"{\"path\":\"/test\"}"}}]}}]}"#,
            "data: [DONE]",
        ];

        let mut full_body = String::new();
        for event in &events {
            full_body.push_str(event);
            full_body.push_str("\n\n");
        }

        let chunk = format!("{:X}\r\n{}\r\n", full_body.len(), full_body);
        let end_chunk = "0\r\n\r\n";
        let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{}{}",
                chunk, end_chunk
            );
        socket.write_all(response.as_bytes()).await.unwrap();
    });

    let response = reqwest::get(format!("http://{}", addr)).await.unwrap();
    let stream = StreamingResponse::new(response, Duration::from_secs(5), None);
    let result = stream.collect().await;
    assert!(result.is_ok());
    let chat_resp = result.unwrap();
    let tool_calls = chat_resp.choices[0].message.tool_calls.as_ref().unwrap();
    assert_eq!(tool_calls.len(), 1);
    assert_eq!(tool_calls[0].id, "call_collect");
    assert_eq!(tool_calls[0].function.name, "file_read");

    let _ = server.await;
}

#[tokio::test]
async fn test_streaming_response_collect_empty_stream() {
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        drain_http_request(&mut socket).await;
        // Just send DONE immediately
        let events = "data: [DONE]\n\n";
        let chunk = format!("{:X}\r\n{}\r\n", events.len(), events);
        let end_chunk = "0\r\n\r\n";
        let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{}{}",
                chunk, end_chunk
            );
        socket.write_all(response.as_bytes()).await.unwrap();
    });

    let response = reqwest::get(format!("http://{}", addr)).await.unwrap();
    let stream = StreamingResponse::new(response, Duration::from_secs(5), None);
    let result = stream.collect().await;
    assert!(result.is_ok());
    let chat_resp = result.unwrap();
    assert!(chat_resp.choices[0].message.content.is_empty());
    assert!(chat_resp.choices[0].message.reasoning_content.is_none());
    assert!(chat_resp.choices[0].message.tool_calls.is_none());

    let _ = server.await;
}

#[tokio::test]
async fn test_streaming_response_debug_format() {
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        drain_http_request(&mut socket).await;
        let response = "HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n";
        socket.write_all(response.as_bytes()).await.unwrap();
    });

    let response = reqwest::get(format!("http://{}", addr)).await.unwrap();
    let stream = StreamingResponse::new(response, Duration::from_secs(30), None);
    let debug = format!("{:?}", stream);
    assert!(debug.contains("StreamingResponse"));
    assert!(debug.contains("status"));
    assert!(debug.contains("chunk_timeout_secs"));

    let _ = server.await;
}

#[tokio::test]
async fn test_streaming_trailing_buffer_processing() {
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        drain_http_request(&mut socket).await;
        // Send data without trailing \n\n so it goes into the trailing buffer
        let events = r#"data: {"choices":[{"delta":{"content":"trailing"}}]}"#;
        let chunk = format!("{:X}\r\n{}\r\n", events.len(), events);
        let end_chunk = "0\r\n\r\n";
        let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{}{}",
                chunk, end_chunk
            );
        socket.write_all(response.as_bytes()).await.unwrap();
    });

    let response = reqwest::get(format!("http://{}", addr)).await.unwrap();
    let stream = StreamingResponse::new(response, Duration::from_secs(5), None);
    let mut rx = stream.into_channel().await;

    let mut content = String::new();
    while let Some(chunk_result) = rx.recv().await {
        if let Ok(chunk) = chunk_result {
            match chunk {
                StreamChunk::Content(text) => content.push_str(&text),
                StreamChunk::Done => break,
                _ => {}
            }
        }
    }
    assert_eq!(content, "trailing");

    let _ = server.await;
}

#[tokio::test]
async fn test_api_client_chat_stream_success() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = vec![0u8; 16384];
        let n = socket.read(&mut buf).await.unwrap();
        let request = String::from_utf8_lossy(&buf[..n]);
        // Verify it's a streaming request
        assert!(request.contains("\"stream\":true"));
        // #98: stream_options.include_usage is standard OpenAI and must be sent
        // to EVERY streaming endpoint (this one is a plain non-OpenRouter host),
        // so usage is reported and the token/cost budgets don't undercount.
        assert!(
            request.contains("include_usage"),
            "streaming request must request usage via stream_options: {request}"
        );

        let events =
            "data: {\"choices\":[{\"delta\":{\"content\":\"streamed\"}}]}\n\ndata: [DONE]\n\n";
        let chunk = format!("{:X}\r\n{}\r\n", events.len(), events);
        let end_chunk = "0\r\n\r\n";
        let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{}{}",
                chunk, end_chunk
            );
        socket.write_all(response.as_bytes()).await.unwrap();
    });

    let config = crate::config::Config {
        endpoint: format!("http://127.0.0.1:{}/v1", addr.port()),
        ..Default::default()
    };

    let client = ApiClient::new(&config).unwrap();
    let result = client
        .chat_stream(vec![Message::user("stream")], None, ThinkingMode::Enabled)
        .await;
    assert!(result.is_ok());

    let stream = result.unwrap();
    let collected = stream.collect().await;
    assert!(collected.is_ok());
    assert_eq!(collected.unwrap().choices[0].message.content, "streamed");

    let _ = server.await;
}

#[tokio::test]
async fn test_api_client_chat_stream_error_response() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = vec![0u8; 16384];
        let _ = socket.read(&mut buf).await.unwrap();

        let body = r#"{"error":"model not found"}"#;
        let response = format!(
                "HTTP/1.1 404 Not Found\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            );
        socket.write_all(response.as_bytes()).await.unwrap();
    });

    let config = crate::config::Config {
        endpoint: format!("http://127.0.0.1:{}/v1", addr.port()),
        ..Default::default()
    };

    let client = ApiClient::new(&config).unwrap();
    let result = client
        .chat_stream(vec![Message::user("test")], None, ThinkingMode::Enabled)
        .await;
    assert!(result.is_err());
    let err_str = result.unwrap_err().to_string();
    assert!(
        err_str.contains("404"),
        "Expected 404 in error: {}",
        err_str
    );

    let _ = server.await;
}

// ============================================
// Retry-After Header Test
// ============================================

#[tokio::test]
async fn test_api_client_retry_after_header() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        // First request: 429 with Retry-After header
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = vec![0u8; 8192];
        let _ = socket.read(&mut buf).await.unwrap();

        let body = r#"{"error":"rate limited"}"#;
        let response = format!(
                "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            );
        socket.write_all(response.as_bytes()).await.unwrap();
        drop(socket);

        // Second request: success
        let (mut socket2, _) = listener.accept().await.unwrap();
        let mut buf2 = vec![0u8; 8192];
        let _ = socket2.read(&mut buf2).await.unwrap();

        let body2 = r#"{"id":"c-ra","object":"chat.completion","created":123,"model":"test","choices":[{"index":0,"message":{"role":"assistant","content":"after retry"},"finish_reason":"stop"}],"usage":{"prompt_tokens":1,"completion_tokens":1,"total_tokens":2}}"#;
        let response2 = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
            body2.len(),
            body2
        );
        socket2.write_all(response2.as_bytes()).await.unwrap();
    });

    let mut config = crate::config::Config::default();
    config.endpoint = format!("http://127.0.0.1:{}/v1", addr.port());
    config.retry = crate::config::RetrySettings {
        max_retries: 2,
        base_delay_ms: 10,
        max_delay_ms: 5000,
    };

    let client = ApiClient::new(&config).unwrap();
    let result = client
        .chat(vec![Message::user("test")], None, ThinkingMode::Enabled)
        .await;
    assert!(result.is_ok());
    assert_eq!(result.unwrap().choices[0].message.content, "after retry");

    let _ = server.await;
}

// ============================================
// CompletionRequest Serialization Tests
// ============================================

#[test]
fn test_completion_request_serialization() {
    let req = types::CompletionRequest {
        model: "test-model".to_string(),
        prompt: "fn main() {".to_string(),
        max_tokens: Some(100),
        temperature: Some(0.1),
        top_p: Some(0.9),
        stop: Some(vec!["\n".to_string()]),
    };
    let json = serde_json::to_string(&req).unwrap();
    assert!(json.contains("\"model\":\"test-model\""));
    assert!(json.contains("\"prompt\":\"fn main() {\""));
    assert!(json.contains("\"max_tokens\":100"));
    assert!(json.contains("\"temperature\":0.1"));
    assert!(json.contains("\"stop\":[\"\\n\"]"));
}

#[test]
fn test_completion_request_optional_fields_skipped() {
    let req = types::CompletionRequest {
        model: "test".to_string(),
        prompt: "hello".to_string(),
        max_tokens: None,
        temperature: None,
        top_p: None,
        stop: None,
    };
    let json = serde_json::to_string(&req).unwrap();
    assert!(!json.contains("max_tokens"));
    assert!(!json.contains("temperature"));
    assert!(!json.contains("top_p"));
    assert!(!json.contains("stop"));
}

#[test]
fn test_completion_response_deserialization() {
    let json = r#"{
            "id": "cmpl-1",
            "object": "text_completion",
            "created": 12345,
            "model": "test-model",
            "choices": [
                {"text": "completed code", "index": 0, "finish_reason": "stop"}
            ],
            "usage": {"prompt_tokens": 5, "completion_tokens": 10, "total_tokens": 15}
        }"#;
    let resp: types::CompletionResponse = serde_json::from_str(json).unwrap();
    assert_eq!(resp.id, "cmpl-1");
    assert_eq!(resp.choices[0].text, "completed code");
    assert_eq!(resp.choices[0].finish_reason, Some("stop".to_string()));
    assert!(resp.usage.is_some());
    assert_eq!(resp.usage.unwrap().total_tokens, 15);
}

#[test]
fn test_completion_response_without_usage() {
    let json = r#"{
            "id": "cmpl-2",
            "object": "text_completion",
            "created": 12345,
            "model": "test",
            "choices": [
                {"text": "code", "index": 0, "finish_reason": null}
            ],
            "usage": null
        }"#;
    let resp: types::CompletionResponse = serde_json::from_str(json).unwrap();
    assert!(resp.usage.is_none());
    assert!(resp.choices[0].finish_reason.is_none());
}

// ============================================
// LlmClient trait via ApiClient (integration)
// ============================================

#[tokio::test]
async fn test_llm_client_trait_chat() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = vec![0u8; 8192];
        let _ = socket.read(&mut buf).await.unwrap();

        let body = r#"{"id":"t-1","object":"chat.completion","created":123,"model":"test","choices":[{"index":0,"message":{"role":"assistant","content":"via trait"},"finish_reason":"stop"}],"usage":{"prompt_tokens":1,"completion_tokens":1,"total_tokens":2}}"#;
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            body
        );
        socket.write_all(response.as_bytes()).await.unwrap();
    });

    let config = crate::config::Config {
        endpoint: format!("http://127.0.0.1:{}/v1", addr.port()),
        ..Default::default()
    };

    let client = ApiClient::new(&config).unwrap();
    // Call via the trait
    let result: Result<ChatResponse> = LlmClient::chat(
        &client,
        vec![Message::user("trait test")],
        None,
        ThinkingMode::Enabled,
    )
    .await;
    assert!(result.is_ok());
    assert_eq!(result.unwrap().choices[0].message.content, "via trait");

    let _ = server.await;
}

// ============================================
// rand_jitter edge case
// ============================================

#[test]
fn test_rand_jitter_is_deterministic_within_bounds() {
    // Verify the function returns a finite number in [0, 1)
    for _ in 0..100 {
        let j = rand_jitter();
        assert!(j.is_finite());
        assert!(j >= 0.0);
        assert!(j < 1.0);
    }
}

// ============================================
// URL construction matching actual code paths
// ============================================

#[test]
fn test_completion_url_construction() {
    let base = "http://localhost:8000/v1";
    let url = format!("{}/completions", base);
    assert_eq!(url, "http://localhost:8000/v1/completions");
}

#[test]
fn test_chat_completions_url_construction() {
    let base = "https://api.openai.com/v1";
    let url = format!("{}/chat/completions", base);
    assert_eq!(url, "https://api.openai.com/v1/chat/completions");
}

// ============================================
// Jitter arithmetic in backoff
// ============================================

#[test]
fn test_jitter_arithmetic_safety() {
    // Simulate the jitter arithmetic from send_with_retry_inner
    // to ensure it doesn't overflow or underflow
    let delay_ms: u64 = 30000; // max_delay_ms
    let jitter_val = 0.5_f64; // mid-range jitter
    let jitter = (delay_ms as f64 * 0.1 * (jitter_val - 0.5)) as i64;
    let result = (delay_ms as i64).saturating_add(jitter).max(1) as u64;
    assert_eq!(result, 30000); // 0 jitter at midpoint

    // Test with extreme jitter values
    let jitter_low = (delay_ms as f64 * 0.1 * (0.0 - 0.5)) as i64;
    let result_low = (delay_ms as i64).saturating_add(jitter_low).max(1) as u64;
    assert!(result_low > 0);
    assert!(result_low <= 30000);

    let jitter_high = (delay_ms as f64 * 0.1 * (1.0 - 0.5)) as i64;
    let result_high = (delay_ms as i64).saturating_add(jitter_high).max(1) as u64;
    assert!(result_high >= 30000);
}

#[test]
fn test_jitter_with_zero_delay() {
    let delay_ms: u64 = 0;
    let jitter = (delay_ms as f64 * 0.1 * (rand_jitter() - 0.5)) as i64;
    let result = (delay_ms as i64).saturating_add(jitter).max(1) as u64;
    // With 0 delay, jitter is 0, but max(1) ensures at least 1ms
    assert_eq!(result, 1);
}

#[test]
fn test_jitter_capped_at_max_delay() {
    let delay_ms: u64 = 30000;
    let max_delay_ms: u64 = 30000;
    let jitter = (delay_ms as f64 * 0.1 * (1.0 - 0.5)) as i64; // +5% = +1500
    let result = (delay_ms as i64).saturating_add(jitter).max(1) as u64;
    let capped = result.min(max_delay_ms);
    assert_eq!(capped, 30000);
}

#[test]
fn test_merge_extra_body_allows_backend_specific_keys() {
    let mut body = serde_json::json!({
        "model": "text-model",
        "messages": [],
        "temperature": 0.0,
        "max_tokens": 128,
        "stream": false,
        "tools": [],
        "tool_choice": "auto",
        "thinking": {
            "type": "enabled",
            "budget_tokens": 64
        }
    });
    let mut extra = serde_json::Map::new();
    extra.insert(
        "chat_template_kwargs".to_string(),
        serde_json::json!({ "enable_thinking": false }),
    );
    extra.insert("top_p".to_string(), serde_json::json!(0.95));

    merge_extra_body(&mut body, Some(&extra), "default chat request", None).unwrap();

    assert_eq!(body["chat_template_kwargs"]["enable_thinking"], false);
    assert_eq!(body["top_p"], 0.95);
    assert_eq!(body["model"], "text-model");
}

#[test]
fn test_merge_extra_body_allows_openrouter_routing_keys() {
    // Regression: OpenRouter routing directives must pass the extra_body
    // allowlist so users can pin providers (e.g. full-context, tool-capable
    // ones). Previously `provider` was rejected as a disallowed key.
    let mut body = serde_json::json!({
        "model": "z-ai/glm-5.2",
        "messages": [],
        "stream": false
    });
    let mut extra = serde_json::Map::new();
    extra.insert(
        "provider".to_string(),
        serde_json::json!({ "only": ["fireworks", "morph"], "require_parameters": true }),
    );
    extra.insert("route".to_string(), serde_json::json!("fallback"));
    extra.insert(
        "models".to_string(),
        serde_json::json!(["z-ai/glm-5.2", "z-ai/glm-4.7"]),
    );

    merge_extra_body(&mut body, Some(&extra), "openrouter routing", None)
        .expect("OpenRouter routing keys must be allowed in extra_body");

    assert_eq!(body["provider"]["only"][0], "fireworks");
    assert_eq!(body["route"], "fallback");
    assert_eq!(body["models"][1], "z-ai/glm-4.7");

    // Rule 2 update: OpenRouter `transforms: ["middle-out"]` silently deletes
    // middle prompt tokens server-side and must be rejected.
    let mut with_transforms = extra.clone();
    with_transforms.insert("transforms".to_string(), serde_json::json!(["middle-out"]));
    let err = merge_extra_body(
        &mut body,
        Some(&with_transforms),
        "openrouter routing",
        None,
    )
    .expect_err("transforms must be rejected to prevent middle-out prompt deletion");
    assert!(
        err.to_string().contains("transforms") && err.to_string().contains("middle-out"),
        "unexpected error: {err}"
    );
}

#[test]
fn test_resolve_output_token_budget_uses_uncalibrated_raw_before_overflow_and_records_clamp() {
    use super::client::resolve_output_token_budget;

    // 29,500 raw tokens calibrated +10% to 32,450 on a 32,768 window must NOT false-overflow.
    let fit = resolve_output_token_budget(16_384, 29_500, 32_450, 32_768, 512, "test")
        .expect("raw tokens + 512 <= 32,768 must not trigger false ContextOverflow");
    assert_eq!(fit.requested_max_tokens, 16_384);
    assert_eq!(fit.effective_max_tokens, 3_268);
    assert!(fit.clamped);

    // True raw overflow still triggers ContextOverflow.
    let overflow = resolve_output_token_budget(16_384, 32_500, 35_750, 32_768, 512, "test")
        .expect_err("raw tokens + 512 > 32,768 must return ContextOverflow");
    assert!(
        overflow.to_string().contains("CONTEXT OVERFLOW")
            || overflow.to_string().contains("context_length")
    );

    // Ample window preserves requested_max_tokens unclamped.
    let unclamped = resolve_output_token_budget(8_192, 4_000, 4_400, 32_768, 512, "test").unwrap();
    assert_eq!(unclamped.effective_max_tokens, 8_192);
    assert!(!unclamped.clamped);
}

#[test]
fn test_attempt_guard_verifies_prompt_floor_and_cached_tokens() {
    use super::usage::{UsageCoverage, UsageLedger};

    let ledger = UsageLedger::default();
    let guard = ledger.begin("qwen3.5");
    guard.set_expected_prompt_floor(Some(5_000));
    guard.record_with_coverage(
        &Usage {
            prompt_tokens: 52,
            completion_tokens: 100,
            total_tokens: 152,
            ..Default::default()
        },
        UsageCoverage::all(),
    );
    let attempts = ledger.attempts();
    assert_eq!(attempts[0].expected_prompt_floor, Some(5_000));
    assert_eq!(attempts[0].prompt_floor_verified, Some(false));

    // Separate cached_tokens accounting satisfies the prompt floor without false alarm.
    let cached_guard = ledger.begin("claude");
    cached_guard.set_expected_prompt_floor(Some(5_000));
    cached_guard.record_with_coverage(
        &Usage {
            prompt_tokens: 300,
            completion_tokens: 100,
            total_tokens: 400,
            prompt_tokens_details: Some(crate::api::types::PromptTokensDetails {
                cached_tokens: Some(6_000),
            }),
            ..Default::default()
        },
        UsageCoverage::all(),
    );
    let attempts = ledger.attempts();
    assert_eq!(attempts[1].prompt_floor_verified, Some(true));
}

#[test]
fn test_merge_extra_body_rejects_reserved_keys_for_default_chat_request() {
    let mut body = serde_json::json!({
        "model": "text-model",
        "messages": [],
        "temperature": 0.0,
        "max_tokens": 128,
        "stream": false
    });
    let mut extra = serde_json::Map::new();
    extra.insert(
        "chat_template_kwargs".to_string(),
        serde_json::json!({ "enable_thinking": false }),
    );
    extra.insert("max_tokens".to_string(), serde_json::json!(256));

    let err = merge_extra_body(&mut body, Some(&extra), "default chat request", None)
        .expect_err("reserved top-level keys must be rejected");
    let err_text = err.to_string();

    assert!(err_text.contains("default chat request"));
    assert!(err_text.contains("max_tokens"));
    assert!(body.get("chat_template_kwargs").is_none());
}

#[test]
fn test_merge_extra_body_rejects_reserved_keys_for_profile_chat_request() {
    let mut body = serde_json::json!({
        "model": "profile-model",
        "messages": [],
        "temperature": 0.0,
        "max_tokens": 128,
        "stream": false
    });
    let mut extra = serde_json::Map::new();
    extra.insert(
        "chat_template_kwargs".to_string(),
        serde_json::json!({ "enable_thinking": false }),
    );
    extra.insert(
        "thinking".to_string(),
        serde_json::json!({ "budget_tokens": 32 }),
    );

    let err = merge_extra_body(&mut body, Some(&extra), "model profile chat request", None)
        .expect_err("reserved top-level keys must be rejected");
    let err_text = err.to_string();

    assert!(err_text.contains("model profile chat request"));
    assert!(err_text.contains("thinking"));
    assert!(body.get("chat_template_kwargs").is_none());
}

#[test]
fn test_merge_extra_body_allows_reasoning_effort_keys() {
    // Hosted reasoning models (GLM 5.3 via OpenRouter) need reasoning_effort /
    // reasoning to bound hidden reasoning spend; without them the whole
    // completion budget burns before the answer (measured: 16k tokens, zero
    // answer content, finish_reason=length).
    let mut body = serde_json::json!({
        "model": "z-ai/glm-5.3",
        "messages": [],
        "stream": false
    });
    let mut extra = serde_json::Map::new();
    extra.insert("reasoning_effort".to_string(), serde_json::json!("low"));
    extra.insert(
        "reasoning".to_string(),
        serde_json::json!({ "max_tokens": 4096 }),
    );

    merge_extra_body(&mut body, Some(&extra), "reasoning effort", None)
        .expect("reasoning effort keys must be allowed in extra_body");

    assert_eq!(body["reasoning_effort"], "low");
    assert_eq!(body["reasoning"]["max_tokens"], 4096);

    let mut native_extra = serde_json::Map::new();
    native_extra.insert("max_reasoning_tokens".to_string(), serde_json::json!(48));
    native_extra.insert("lora_adapter".to_string(), serde_json::json!("boot_hw"));
    merge_extra_body(&mut body, Some(&native_extra), "native controls", None)
        .expect("max_reasoning_tokens and lora_adapter must be allowed in extra_body");
    assert_eq!(body["max_reasoning_tokens"], 48);
    assert_eq!(body["lora_adapter"], "boot_hw");

    let mut bad_max = serde_json::Map::new();
    bad_max.insert("max_reasoning_tokens".to_string(), serde_json::json!(-5));
    assert!(merge_extra_body(&mut body, Some(&bad_max), "native controls", None).is_err());

    let mut bad_lora = serde_json::Map::new();
    bad_lora.insert("lora_adapter".to_string(), serde_json::json!("../evil"));
    assert!(merge_extra_body(&mut body, Some(&bad_lora), "native controls", None).is_err());
}

#[test]
fn test_merge_extra_body_rejects_top_level_xhigh_and_high_reasoning_effort_for_qwen() {
    let mut body = serde_json::json!({
        "model": "qwen38-flash-next",
        "messages": [],
    });

    let sglang_endpoint = "http://selfware.design:30000/v1";

    // xhigh rejected on SGLang
    let mut extra_xhigh = serde_json::Map::new();
    extra_xhigh.insert("reasoning_effort".to_string(), serde_json::json!("xhigh"));
    let err = merge_extra_body(
        &mut body,
        Some(&extra_xhigh),
        "chat request",
        Some(sglang_endpoint),
    )
    .expect_err("top-level reasoning_effort=xhigh must be rejected on sglang");
    assert!(
        err.to_string()
            .contains("cannot set reasoning_effort to 'xhigh' at top-level on SGLang"),
        "error should cite top-level xhigh rejection: {err}"
    );

    // high rejected for Qwen on SGLang AND OpenRouter
    let mut extra_high = serde_json::Map::new();
    extra_high.insert("reasoning_effort".to_string(), serde_json::json!("high"));
    let err_high = merge_extra_body(
        &mut body,
        Some(&extra_high),
        "chat request",
        Some(sglang_endpoint),
    )
    .expect_err("top-level reasoning_effort=high must be rejected on sglang");
    assert!(
        err_high
            .to_string()
            .contains("cannot set reasoning_effort to 'high' for Qwen models"),
        "error should cite top-level high rejection: {err_high}"
    );

    let err_high_openrouter = merge_extra_body(
        &mut body,
        Some(&extra_high),
        "chat request",
        Some("https://openrouter.ai/api/v1"),
    )
    .expect_err("top-level reasoning_effort=high must be rejected for Qwen everywhere");
    assert!(
        err_high_openrouter
            .to_string()
            .contains("cannot set reasoning_effort to 'high' for Qwen models"),
        "error should cite high rejection for Qwen on any endpoint: {err_high_openrouter}"
    );

    // Non-SGLang endpoint allows xhigh for Qwen
    let mut body_openrouter = serde_json::json!({
        "model": "qwen38-flash-next",
        "messages": [],
    });
    merge_extra_body(
        &mut body_openrouter,
        Some(&extra_xhigh),
        "chat request",
        Some("https://openrouter.ai/api/v1"),
    )
    .expect("non-SGLang endpoint should allow xhigh for Qwen");
    assert_eq!(body_openrouter["reasoning_effort"], "xhigh");

    // Unverified endpoint rejects xhigh
    let mut body_unverified = serde_json::json!({
        "model": "qwen38-flash-next",
        "messages": [],
    });
    let err_unverified = merge_extra_body(
        &mut body_unverified,
        Some(&extra_xhigh),
        "chat request",
        Some("http://192.168.1.50:8000/v1"),
    )
    .expect_err("unverified endpoint must reject xhigh");
    assert!(
        err_unverified
            .to_string()
            .contains("cannot set reasoning_effort to 'xhigh' at top-level on unverified endpoint"),
        "error should cite unverified endpoint: {err_unverified}"
    );

    // Lookalike endpoint spoofing (e.g. openrouter.ai.evil.example) must NOT be treated as verified cloud provider
    let mut body_lookalike = serde_json::json!({
        "model": "qwen38-flash-next",
        "messages": [],
    });
    let err_lookalike = merge_extra_body(
        &mut body_lookalike,
        Some(&extra_xhigh),
        "chat request",
        Some("https://openrouter.ai.evil.example/api/v1"),
    )
    .expect_err("lookalike endpoint must reject top-level xhigh");
    assert!(
        err_lookalike
            .to_string()
            .contains("cannot set reasoning_effort to 'xhigh' at top-level on unverified endpoint"),
        "error should reject lookalike domain as unverified: {err_lookalike}"
    );

    // low and medium accepted on SGLang
    for allowed in ["low", "medium"] {
        let mut body_ok = serde_json::json!({
            "model": "qwen38-flash-next",
            "messages": [],
        });
        let mut extra_ok = serde_json::Map::new();
        extra_ok.insert("reasoning_effort".to_string(), serde_json::json!(allowed));
        merge_extra_body(
            &mut body_ok,
            Some(&extra_ok),
            "chat request",
            Some(sglang_endpoint),
        )
        .unwrap();
        assert_eq!(body_ok["reasoning_effort"], allowed);
    }

    // Non-Qwen allows high
    let mut body_gpt = serde_json::json!({
        "model": "o3-mini",
        "messages": [],
    });
    let mut extra_gpt = serde_json::Map::new();
    extra_gpt.insert("reasoning_effort".to_string(), serde_json::json!("high"));
    merge_extra_body(
        &mut body_gpt,
        Some(&extra_gpt),
        "chat request",
        Some(sglang_endpoint),
    )
    .unwrap();
    assert_eq!(body_gpt["reasoning_effort"], "high");
}

#[test]
fn test_request_construction_matches_config_validation_for_qwen_reasoning_effort() {
    use crate::config::Config;

    // 1. Non-SGLang endpoint (e.g. OpenRouter):
    // Top-level reasoning_effort: xhigh for Qwen validates AND constructs successfully.
    let mut extra_xhigh = serde_json::Map::new();
    extra_xhigh.insert("reasoning_effort".to_string(), serde_json::json!("xhigh"));

    let config_openrouter = Config {
        endpoint: "https://openrouter.ai/api/v1".to_string(),
        model: "qwen/qwen3.8-flash-next".to_string(),
        extra_body: Some(extra_xhigh.clone()),
        ..Default::default()
    };
    config_openrouter
        .validate()
        .expect("non-SGLang config with Qwen and top-level xhigh must validate");

    let mut body_openrouter = serde_json::json!({
        "model": &config_openrouter.model,
        "messages": [],
    });
    merge_extra_body(
        &mut body_openrouter,
        config_openrouter.extra_body.as_ref(),
        "chat request",
        Some(&config_openrouter.endpoint),
    )
    .expect("request construction must succeed when config validates");
    assert_eq!(body_openrouter["reasoning_effort"], "xhigh");

    // 2. SGLang endpoint:
    // Top-level reasoning_effort: xhigh for Qwen fails validation AND fails request construction.
    let config_sglang = Config {
        endpoint: "http://selfware.design:30000/v1".to_string(),
        model: "qwen/qwen3.8-flash-next".to_string(),
        extra_body: Some(extra_xhigh),
        ..Default::default()
    };
    let val_err = config_sglang
        .validate()
        .expect_err("SGLang config with Qwen and top-level xhigh must fail validation");
    assert!(val_err
        .to_string()
        .contains("cannot be 'xhigh' at top-level on SGLang"));

    let mut body_sglang = serde_json::json!({
        "model": &config_sglang.model,
        "messages": [],
    });
    let req_err = merge_extra_body(
        &mut body_sglang,
        config_sglang.extra_body.as_ref(),
        "chat request",
        Some(&config_sglang.endpoint),
    )
    .expect_err("request construction must fail when config is invalid for SGLang");
    assert!(req_err
        .to_string()
        .contains("cannot set reasoning_effort to 'xhigh' at top-level on SGLang"));
}

#[test]
fn test_merge_extra_body_rejects_non_string_reasoning_effort() {
    let mut body = serde_json::json!({
        "model": "qwen38-flash-next",
        "messages": [],
    });
    let mut extra = serde_json::Map::new();
    extra.insert("reasoning_effort".to_string(), serde_json::json!(true));
    let err = merge_extra_body(&mut body, Some(&extra), "chat request", None).unwrap_err();
    assert!(
        err.to_string()
            .contains("reasoning_effort must be a string"),
        "error should state reasoning_effort must be a string: {err}"
    );

    let mut body2 = serde_json::json!({
        "model": "gpt-4o",
        "messages": [],
    });
    let mut extra2 = serde_json::Map::new();
    extra2.insert("reasoning_effort".to_string(), serde_json::json!(123));
    let err2 = merge_extra_body(&mut body2, Some(&extra2), "chat request", None).unwrap_err();
    assert!(
        err2.to_string()
            .contains("reasoning_effort must be a string"),
        "error should state reasoning_effort must be a string: {err2}"
    );
}

#[test]
fn test_merge_extra_body_rejects_non_allowlisted_keys() {
    let mut body = serde_json::json!({
        "model": "test",
        "messages": [],
        "stream": false
    });
    let mut extra = serde_json::Map::new();
    extra.insert(
        "unsupported_custom_key".to_string(),
        serde_json::json!(true),
    );

    let err = merge_extra_body(&mut body, Some(&extra), "test", None)
        .expect_err("non-allowlisted keys must be rejected");
    assert!(err
        .to_string()
        .contains("disallowed key 'unsupported_custom_key'"));
}

#[test]
fn test_merge_extra_body_rejects_logit_bias() {
    let mut body = serde_json::json!({ "model": "test", "messages": [] });
    let mut extra = serde_json::Map::new();
    extra.insert(
        "logit_bias".to_string(),
        serde_json::json!({ "50256": -100 }),
    );

    let err = merge_extra_body(&mut body, Some(&extra), "test", None)
        .expect_err("logit_bias must be rejected");
    assert!(err.to_string().contains("disallowed key 'logit_bias'"));
}

#[test]
fn test_merge_extra_body_rejects_n_completions() {
    let mut body = serde_json::json!({ "model": "test", "messages": [] });
    let mut extra = serde_json::Map::new();
    extra.insert("n".to_string(), serde_json::json!(5));

    let err =
        merge_extra_body(&mut body, Some(&extra), "test", None).expect_err("n must be rejected");
    assert!(err.to_string().contains("disallowed key 'n'"));
}

// ============================================
// API client with HTTP (non-local) warning path
// ============================================

#[test]
fn test_api_client_http_non_local_creates_successfully() {
    // The warning is just a log, the client should still be created
    let config = crate::config::Config {
        endpoint: "http://remote-api.example.com/v1".to_string(),
        ..Default::default()
    };
    let client = ApiClient::new(&config);
    assert!(client.is_ok());
}

#[test]
fn test_api_client_http_localhost_no_warning() {
    let config = crate::config::Config {
        endpoint: "http://localhost:8000/v1".to_string(),
        ..Default::default()
    };
    let client = ApiClient::new(&config);
    assert!(client.is_ok());
}

#[test]
fn test_api_client_https_no_warning() {
    let config = crate::config::Config {
        endpoint: "https://api.example.com/v1".to_string(),
        ..Default::default()
    };
    let client = ApiClient::new(&config);
    assert!(client.is_ok());
}

#[test]
fn test_api_client_http_127_no_warning() {
    let config = crate::config::Config {
        endpoint: "http://127.0.0.1:8000/v1".to_string(),
        ..Default::default()
    };
    let client = ApiClient::new(&config);
    assert!(client.is_ok());
}

#[test]
fn client_refuses_key_over_plaintext_remote() {
    // A remote http endpoint WITH a key must be refused at the request boundary.
    let config = crate::config::Config {
        endpoint: "http://api.example.com/v1".to_string(),
        api_key: Some(crate::config::model::RedactedString::new("secret")),
        ..Default::default()
    };
    assert!(ApiClient::new(&config).is_err());
}

#[test]
fn client_allows_key_over_https_and_local_http() {
    // https remote WITH key -> Ok
    let https_config = crate::config::Config {
        endpoint: "https://api.example.com/v1".to_string(),
        api_key: Some(crate::config::model::RedactedString::new("secret")),
        ..Default::default()
    };
    assert!(ApiClient::new(&https_config).is_ok());

    // local http WITH key -> Ok (no login for local models is fine; local
    // stays on machine)
    let local_config = crate::config::Config {
        endpoint: "http://127.0.0.1:8000/v1".to_string(),
        api_key: Some(crate::config::model::RedactedString::new("secret")),
        ..Default::default()
    };
    assert!(ApiClient::new(&local_config).is_ok());
}

// --- canonicalize_message_order tests ---

#[test]
fn test_canonicalize_already_ordered() {
    let mut msgs = vec![
        Message::system("sys".to_string()),
        Message::user("hello".to_string()),
        Message::assistant("hi".to_string()),
    ];
    // Non-Anthropic default: trailing assistant message is preserved untouched.
    canonicalize_message_order(&mut msgs);
    assert_eq!(msgs.len(), 3);
    assert_eq!(msgs[0].role, "system");
    assert_eq!(msgs[1].role, "user");
    assert_eq!(msgs[2].role, "assistant");
    assert_eq!(msgs[2].content, "hi");

    // Anthropic prefill guard: when enabled, a user continuation closes the turn.
    let mut anthropic_msgs = vec![
        Message::system("sys".to_string()),
        Message::user("hello".to_string()),
        Message::assistant("hi".to_string()),
    ];
    canonicalize_message_order_with_options(&mut anthropic_msgs, true);
    assert_eq!(anthropic_msgs.len(), 4);
    assert_eq!(anthropic_msgs[3].role, "user");
    assert_eq!(anthropic_msgs[3].content, "Continue with the task.");
}

#[test]
fn test_canonicalize_trailing_assistant_gets_user_continuation() {
    // The measured claude-fable-5/opus-5 failure: recovery left the history
    // ending on assistant and Anthropic 400'd every request ("This model does
    // not support assistant message prefill"). With guard_assistant_prefill=true,
    // Anthropic gets the user continuation; with guard_assistant_prefill=false
    // (local/OpenAI), trailing assistant is untouched.
    let mut msgs = vec![
        Message::system("sys".to_string()),
        Message::user("task".to_string()),
        Message::assistant("partial answer".to_string()),
    ];
    canonicalize_message_order_with_options(&mut msgs, true);
    assert_eq!(msgs.last().unwrap().role, "user");
    assert_eq!(msgs.last().unwrap().content, "Continue with the task.");
    // Mid-conversation assistant messages are untouched.
    assert_eq!(msgs[2].role, "assistant");
    assert_eq!(msgs[2].content, "partial answer");

    let mut non_anthropic = vec![
        Message::system("sys".to_string()),
        Message::user("task".to_string()),
        Message::assistant("partial answer".to_string()),
    ];
    canonicalize_message_order_with_options(&mut non_anthropic, false);
    assert_eq!(non_anthropic.len(), 3);
    assert_eq!(non_anthropic.last().unwrap().role, "assistant");
    assert_eq!(non_anthropic.last().unwrap().content, "partial answer");
}

#[test]
fn test_canonicalize_trailing_user_unchanged() {
    let mut msgs = vec![
        Message::system("sys".to_string()),
        Message::user("task".to_string()),
        Message::assistant("call".to_string()),
        Message::user("tool result".to_string()),
    ];
    canonicalize_message_order(&mut msgs);
    assert_eq!(msgs.len(), 4);
    assert_eq!(msgs.last().unwrap().role, "user");
    assert_eq!(msgs.last().unwrap().content, "tool result");
}

#[test]
fn test_canonicalize_system_at_end() {
    let mut msgs = vec![
        Message::system("initial prompt".to_string()),
        Message::user("do something".to_string()),
        Message::assistant("tool call".to_string()),
        Message::user("tool result".to_string()),
        Message::system("learning hint".to_string()),
    ];
    canonicalize_message_order(&mut msgs);
    // All system messages merged into one at position 0
    assert_eq!(msgs.len(), 4);
    assert_eq!(msgs[0].role, "system");
    assert_eq!(msgs[0].content, "initial prompt\n\nlearning hint");
    assert_eq!(msgs[1].role, "user");
    assert_eq!(msgs[1].content, "do something");
    assert_eq!(msgs[2].role, "assistant");
    assert_eq!(msgs[3].role, "user");
}

#[test]
fn test_canonicalize_multiple_misplaced_system() {
    let mut msgs = vec![
        Message::system("sys1".to_string()),
        Message::user("u1".to_string()),
        Message::system("sys2".to_string()),
        Message::assistant("a1".to_string()),
        Message::system("sys3".to_string()),
    ];
    canonicalize_message_order(&mut msgs);
    // All system messages merged into one at position 0; trailing assistant kept for non-Anthropic.
    assert_eq!(msgs.len(), 3);
    assert_eq!(msgs[0].role, "system");
    assert_eq!(msgs[0].content, "sys1\n\nsys2\n\nsys3");
    assert_eq!(msgs[1].role, "user");
    assert_eq!(msgs[2].role, "assistant");

    // With Anthropic prefill guard enabled, trailing assistant is closed with user continuation.
    let mut anthropic_msgs = vec![
        Message::system("sys1".to_string()),
        Message::user("u1".to_string()),
        Message::system("sys2".to_string()),
        Message::assistant("a1".to_string()),
        Message::system("sys3".to_string()),
    ];
    canonicalize_message_order_with_options(&mut anthropic_msgs, true);
    assert_eq!(anthropic_msgs.len(), 4);
    assert_eq!(anthropic_msgs[3].role, "user");
    assert_eq!(anthropic_msgs[3].content, "Continue with the task.");
}

#[test]
fn test_canonicalize_no_system_messages() {
    let mut msgs = vec![
        Message::user("hello".to_string()),
        Message::assistant("hi".to_string()),
    ];
    canonicalize_message_order(&mut msgs);
    assert_eq!(msgs[0].role, "user");
    assert_eq!(msgs[1].role, "assistant");
}

#[test]
fn test_canonicalize_all_system() {
    let mut msgs = vec![
        Message::system("s1".to_string()),
        Message::system("s2".to_string()),
        Message::system("s3".to_string()),
    ];
    canonicalize_message_order(&mut msgs);
    // All merged into one system + injected user message
    assert_eq!(msgs.len(), 2);
    assert_eq!(msgs[0].role, "system");
    assert_eq!(msgs[0].content, "s1\n\ns2\n\ns3");
    assert_eq!(msgs[1].role, "user");
}

#[test]
fn test_canonicalize_empty() {
    let mut msgs: Vec<Message> = vec![];
    canonicalize_message_order(&mut msgs);
    // Injected user message when none exists
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0].role, "user");
}

#[test]
fn test_canonicalize_thinking_disabled_plus_learning_hint() {
    let mut msgs = vec![
        Message::system("no-think instruction".to_string()),
        Message::system("initial prompt".to_string()),
        Message::user("task".to_string()),
        Message::assistant("response".to_string()),
        Message::user("tool result".to_string()),
        Message::system("learning hint".to_string()),
    ];
    canonicalize_message_order(&mut msgs);
    // All 3 system messages merged into one
    assert_eq!(msgs.len(), 4);
    assert_eq!(msgs[0].role, "system");
    assert_eq!(
        msgs[0].content,
        "no-think instruction\n\ninitial prompt\n\nlearning hint"
    );
    assert_eq!(msgs[1].role, "user");
    assert_eq!(msgs[1].content, "task");
    assert_eq!(msgs[2].role, "assistant");
    assert_eq!(msgs[3].role, "user");
    assert_eq!(msgs[3].content, "tool result");
}

#[test]
fn test_canonicalize_preserves_non_system_order() {
    let mut msgs = vec![
        Message::system("sys".to_string()),
        Message::user("u1".to_string()),
        Message::assistant("a1".to_string()),
        Message::user("u2".to_string()),
        Message::system("late sys".to_string()),
        Message::assistant("a2".to_string()),
        Message::user("u3".to_string()),
    ];
    canonicalize_message_order(&mut msgs);
    let non_system: Vec<&str> = msgs
        .iter()
        .filter(|m| m.role != "system")
        .map(|m| m.content.text())
        .collect();
    assert_eq!(non_system, vec!["u1", "a1", "u2", "a2", "u3"]);
}

#[test]
fn test_canonicalize_single_system_message() {
    let mut msgs = vec![Message::system("only".to_string())];
    canonicalize_message_order(&mut msgs);
    // System message preserved + injected user message
    assert_eq!(msgs.len(), 2);
    assert_eq!(msgs[0].content, "only");
    assert_eq!(msgs[1].role, "user");
}

#[test]
fn test_canonicalize_system_between_tool_messages() {
    let mut msgs = vec![
        Message::system("prompt".to_string()),
        Message::user("task".to_string()),
        Message::assistant("calling tool".to_string()),
        Message::user("tool result 1".to_string()),
        Message::system("injected hint".to_string()),
        Message::assistant("calling tool 2".to_string()),
        Message::user("tool result 2".to_string()),
    ];
    canonicalize_message_order(&mut msgs);
    // Both system messages merged into one at position 0
    assert_eq!(msgs.len(), 6);
    assert_eq!(msgs[0].role, "system");
    assert_eq!(msgs[0].content, "prompt\n\ninjected hint");
    assert_eq!(msgs[1].role, "user");
    assert_eq!(msgs[1].content, "task");
    assert_eq!(msgs[2].role, "assistant");
}

// ============================================
// chat_with_profile tests
// ============================================

#[tokio::test]
async fn test_chat_with_profile_normalizes_messages() {
    use crate::testing::mock_api::MockLlmServer;

    let server = MockLlmServer::builder()
        .with_response("profile response")
        .build()
        .await;

    let config = crate::config::Config {
        endpoint: format!("{}/v1", server.url()),
        ..Default::default()
    };
    let client = ApiClient::new(&config).unwrap();

    let profile = crate::config::ModelProfile {
        endpoint: format!("{}/v1", server.url()),
        model: "test-model".to_string(),
        api_key: None,
        max_tokens: 1024,
        temperature: 0.5,
        modalities: vec!["text".to_string()],
        context_length: 32768,
        extra_body: None,
        native_function_calling: None,
        max_retries: None,
        response_timeout_floor_secs: None,
    };

    // Only system + tool messages (no user message) — canonicalization
    // should inject a user message to prevent backend 400 errors.
    let messages = vec![
        Message::system("You are helpful."),
        Message::tool("tool result", "call_1"),
    ];

    let result = client
        .chat_with_profile(messages, None, ThinkingMode::Enabled, &profile)
        .await;
    assert!(
        result.is_ok(),
        "chat_with_profile failed: {:?}",
        result.err()
    );

    // Verify the request body was normalized: should contain a user message
    // injected by canonicalize_message_order (original had only system + tool).
    let bodies = server.captured_request_bodies().await;
    assert!(!bodies.is_empty(), "no request captured");
    let body: serde_json::Value = serde_json::from_str(&bodies[0]).unwrap();
    let messages = body["messages"].as_array().unwrap();
    let has_user = messages.iter().any(|m| m["role"] == "user");
    assert!(
        has_user,
        "canonicalization should have injected a user message, got: {:?}",
        messages
    );

    server.stop().await;
}

#[tokio::test]
async fn test_chat_with_profile_strips_images_for_text_only_model() {
    use crate::api::types::MessageContent;
    use crate::testing::mock_api::MockLlmServer;

    let server = MockLlmServer::builder()
        .with_response("text only response")
        .build()
        .await;

    let config = crate::config::Config {
        endpoint: format!("{}/v1", server.url()),
        ..Default::default()
    };
    let client = ApiClient::new(&config).unwrap();

    let profile = crate::config::ModelProfile {
        endpoint: format!("{}/v1", server.url()),
        model: "text-only".to_string(),
        api_key: None,
        max_tokens: 1024,
        temperature: 0.5,
        modalities: vec!["text".to_string()], // NO vision
        context_length: 32768,
        extra_body: None,
        native_function_calling: None,
        max_retries: None,
        response_timeout_floor_secs: None,
    };

    // Send a real multimodal message — strip_images should remove the image block.
    let multimodal = MessageContent::from_text("describe this image").with_image("ZmFrZV9wbmc=");
    let messages = vec![Message::user_multimodal(multimodal)];
    let result = client
        .chat_with_profile(messages, None, ThinkingMode::Enabled, &profile)
        .await;
    assert!(result.is_ok());

    // Verify the sent request has no image_url blocks in message content.
    let bodies = server.captured_request_bodies().await;
    assert!(!bodies.is_empty(), "no request captured");
    let body_str = &bodies[0];
    assert!(
        !body_str.contains("image_url"),
        "image content should have been stripped for text-only model, got: {}",
        body_str
    );

    server.stop().await;
}

#[tokio::test]
async fn test_chat_with_profile_context_overflow() {
    use crate::testing::mock_api::MockLlmServer;

    let server = MockLlmServer::builder()
        .with_response("should not reach here")
        .build()
        .await;

    let config = crate::config::Config {
        endpoint: format!("{}/v1", server.url()),
        ..Default::default()
    };
    let client = ApiClient::new(&config).unwrap();

    // Profile with tiny context window — should overflow.
    let profile = crate::config::ModelProfile {
        endpoint: format!("{}/v1", server.url()),
        model: "tiny".to_string(),
        api_key: None,
        max_tokens: 100,
        temperature: 0.5,
        modalities: vec!["text".to_string()],
        context_length: 100, // Impossibly small
        extra_body: None,
        native_function_calling: None,
        max_retries: None,
        response_timeout_floor_secs: None,
    };

    let messages = vec![
        Message::system("A".repeat(1000)),
        Message::user("B".repeat(1000)),
    ];

    let result = client
        .chat_with_profile(messages, None, ThinkingMode::Enabled, &profile)
        .await;
    assert!(result.is_err(), "should fail with context overflow");
    let err = result.unwrap_err().to_string();
    assert!(
        err.contains("context_length") || err.contains("CONTEXT OVERFLOW"),
        "error should mention context overflow, got: {}",
        err
    );

    server.stop().await;
}

// ============================================
// Retry-After header edge cases
// ============================================

#[tokio::test]
async fn test_retry_after_header_caps_at_300_seconds() {
    use crate::testing::mock_api::MockLlmServer;

    // First response: 429 with Retry-After: 9999 (should be capped to 300)
    // Second response: success
    let server = MockLlmServer::builder()
        .with_error_and_headers(
            429,
            r#"{"error":"rate limited"}"#,
            vec![("Retry-After".to_string(), "9999".to_string())],
        )
        .with_response("ok after retry")
        .build()
        .await;

    let config = crate::config::Config {
        endpoint: format!("{}/v1", server.url()),
        retry: crate::config::RetrySettings {
            max_retries: 2,
            base_delay_ms: 1, // Tiny delay so test is fast
            max_delay_ms: 1,
        },
        ..Default::default()
    };
    let client = ApiClient::new(&config)
        .unwrap()
        .with_retry_config(RetryConfig {
            max_retries: 2,
            initial_delay_ms: 1,
            max_delay_ms: 1, // Override to make test fast
            retryable_status_codes: vec![429],
        });

    let result = client
        .chat(vec![Message::user("test")], None, ThinkingMode::Enabled)
        .await;
    // The retry should succeed on the second attempt.
    // Note: this test will take ~1ms, not 9999s, because we capped.
    assert!(result.is_ok(), "retry should succeed: {:?}", result.err());

    server.stop().await;
}

// ============================================
// Context overflow on main chat path
// ============================================

#[tokio::test]
async fn test_chat_context_overflow_returns_error() {
    let config = crate::config::Config {
        context_length: 100, // Impossibly small
        ..Default::default()
    };
    let client = ApiClient::new(&config).unwrap();

    let messages = vec![
        Message::system("A".repeat(5000)),
        Message::user("B".repeat(5000)),
    ];

    let result = client.chat(messages, None, ThinkingMode::Enabled).await;
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("context_length"));
}

#[tokio::test]
async fn test_chat_stream_context_overflow_returns_error() {
    let config = crate::config::Config {
        context_length: 100,
        ..Default::default()
    };
    let client = ApiClient::new(&config).unwrap();

    let messages = vec![
        Message::system("A".repeat(5000)),
        Message::user("B".repeat(5000)),
    ];

    let result = client
        .chat_stream(messages, None, ThinkingMode::Enabled)
        .await;
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("context_length"));
}

// ============================================
// All retries exhausted gives meaningful error
// ============================================

#[tokio::test]
async fn test_all_retries_exhausted_preserves_last_error() {
    use crate::testing::mock_api::MockLlmServer;

    // All responses are 500 errors.
    let server = MockLlmServer::builder()
        .with_error(500, r#"{"error":"server down"}"#)
        .with_error(500, r#"{"error":"still down"}"#)
        .with_error(500, r#"{"error":"really down"}"#)
        .build()
        .await;

    let config = crate::config::Config {
        endpoint: format!("{}/v1", server.url()),
        ..Default::default()
    };
    let client = ApiClient::new(&config)
        .unwrap()
        .with_retry_config(RetryConfig {
            max_retries: 2,
            initial_delay_ms: 1,
            max_delay_ms: 1,
            retryable_status_codes: vec![500],
        });

    let result = client
        .chat(vec![Message::user("test")], None, ThinkingMode::Enabled)
        .await;
    assert!(result.is_err());
    // The error should be the HTTP 500, not a generic "all retries exhausted".
    let err = result.unwrap_err().to_string();
    assert!(
        err.contains("500") || err.contains("down"),
        "error should contain last HTTP status: {}",
        err
    );

    server.stop().await;
}

// ============================================
// Non-retryable status code is immediate failure
// ============================================

#[tokio::test]
async fn test_non_retryable_401_fails_immediately() {
    use crate::testing::mock_api::MockLlmServer;

    let server = MockLlmServer::builder()
        .with_error(401, r#"{"error":"unauthorized"}"#)
        .build()
        .await;

    let config = crate::config::Config {
        endpoint: format!("{}/v1", server.url()),
        ..Default::default()
    };
    let client = ApiClient::new(&config)
        .unwrap()
        .with_retry_config(RetryConfig {
            max_retries: 5,
            initial_delay_ms: 1,
            max_delay_ms: 1,
            retryable_status_codes: vec![429, 500, 502, 503],
        });

    let result = client
        .chat(vec![Message::user("test")], None, ThinkingMode::Enabled)
        .await;
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("401"));

    server.stop().await;
}
// Additional API client and streaming tests
//
// These tests cover edge cases and additional scenarios not covered
// in the main tests.rs file.

// Note: Imports are already defined at the top of tests.rs

// ============================================
// Additional Streaming Response Tests
// ============================================

#[test]
fn test_stream_chunk_usage_clone() {
    let usage = Usage {
        prompt_tokens: 100,
        completion_tokens: 50,
        total_tokens: 150,
        cost: None,
        ..Default::default()
    };
    let chunk = StreamChunk::Usage(usage, crate::api::usage::UsageCoverage::all());
    let cloned = chunk.clone();

    match (chunk, cloned) {
        (StreamChunk::Usage(u1, _), StreamChunk::Usage(u2, _)) => {
            assert_eq!(u1.total_tokens, u2.total_tokens);
        }
        _ => panic!("Expected Usage variants"),
    }
}

#[test]
fn test_parse_sse_event_reasoning_alias() {
    // Test the "reasoning" alias (used by vLLM) instead of "reasoning_content"
    let mut acc = ToolCallAccumulator::new();
    let event = r#"data: {"choices":[{"delta":{"reasoning":"vllm thinking"}}]}"#;
    let results = parse_sse_event(event, &mut acc);
    assert_eq!(results.len(), 1);
    assert!(matches!(&results[0], StreamChunk::Reasoning(t) if t == "vllm thinking"));
}

#[test]
fn test_parse_sse_event_malformed_tool_calls() {
    let mut acc = ToolCallAccumulator::new();
    // Tool call without required fields should be handled gracefully
    let event = r#"data: {"choices":[{"delta":{"tool_calls":[{"invalid":"data"}]}}]}"#;
    let results = parse_sse_event(event, &mut acc);
    // Should not panic, just return empty
    assert!(results.is_empty());
}

#[test]
fn test_parse_sse_event_negative_index_ignored() {
    let mut acc = ToolCallAccumulator::new();
    // Negative index should be ignored (can't convert to usize)
    let delta = serde_json::json!({
        "index": -1,
        "id": "call_neg",
        "function": {"name": "test", "arguments": "{}"}
    });
    let result = acc.process_delta(&delta);
    assert!(result.is_none());
    // Nothing should be in pending
    let calls = acc.flush();
    assert!(calls.is_empty());
}

#[test]
fn test_parse_sse_event_large_index() {
    let mut acc = ToolCallAccumulator::new();
    // Large index should work fine; a complete delta emits immediately.
    let delta = serde_json::json!({
        "index": 999999,
        "id": "call_large",
        "type": "function",
        "function": {"name": "test", "arguments": "{}"}
    });
    let result = acc.process_delta(&delta);
    assert!(result.is_some());
    assert_eq!(result.unwrap().id, "call_large");

    let calls = acc.flush();
    assert!(calls.is_empty());
}

// ============================================
// Additional ToolCallAccumulator Tests
// ============================================

#[test]
fn test_tool_call_accumulator_empty_function_name() {
    let mut acc = ToolCallAccumulator::new();
    let delta = serde_json::json!({
        "index": 0,
        "id": "call_empty",
        "type": "function",
        "function": {"name": "", "arguments": "{}"}
    });
    // Empty name prevents a complete tool call from being emitted.
    let result = acc.process_delta(&delta);
    assert!(result.is_none());

    // flush also filters out entries with empty names.
    let calls = acc.flush();
    assert!(calls.is_empty());
}

#[test]
fn test_tool_call_accumulator_partial_update_preserves_existing() {
    let mut acc = ToolCallAccumulator::new();

    // First delta with full info
    let d1 = serde_json::json!({
        "index": 0,
        "id": "call_1",
        "type": "function",
        "function": {"name": "original_name", "arguments": "{\"a\":1"}
    });
    acc.process_delta(&d1);

    // Second delta only updates arguments, not name, and completes the object.
    let d2 = serde_json::json!({
        "index": 0,
        "function": {"arguments": ",\"b\":2}"}
    });
    let result = acc.process_delta(&d2);
    assert!(result.is_some());
    let tc = result.unwrap();
    assert_eq!(tc.id, "call_1");
    assert_eq!(tc.function.name, "original_name");
    assert_eq!(tc.function.arguments, "{\"a\":1,\"b\":2}");

    let calls = acc.flush();
    assert!(calls.is_empty());
}

#[test]
fn test_tool_call_accumulator_multiple_flushes_idempotent() {
    let mut acc = ToolCallAccumulator::new();

    // Keep the call pending with incomplete args so flush has work to do.
    let delta = serde_json::json!({
        "index": 0,
        "id": "call_multi",
        "type": "function",
        "function": {"name": "test", "arguments": "{"}
    });
    assert!(acc.process_delta(&delta).is_none());

    // First flush
    let calls1 = acc.flush();
    assert_eq!(calls1.len(), 1);

    // Second flush should be empty
    let calls2 = acc.flush();
    assert!(calls2.is_empty());

    // Third flush still empty
    let calls3 = acc.flush();
    assert!(calls3.is_empty());
}

// ============================================
// Additional RetryConfig Tests
// ============================================

#[test]
fn test_retry_config_single_retryable_code() {
    let config = RetryConfig {
        max_retries: 3,
        initial_delay_ms: 1000,
        max_delay_ms: 30000,
        retryable_status_codes: vec![429],
    };
    assert!(config.retryable_status_codes.contains(&429));
    assert!(!config.retryable_status_codes.contains(&500));
}

#[test]
fn test_retry_config_extreme_delays() {
    let config = RetryConfig {
        max_retries: 3,
        initial_delay_ms: 1,   // 1ms
        max_delay_ms: 3600000, // 1 hour
        retryable_status_codes: vec![500],
    };
    assert_eq!(config.initial_delay_ms, 1);
    assert_eq!(config.max_delay_ms, 3600000);
}

// ============================================
// Additional Message and Content Tests
// ============================================

#[test]
fn test_message_content_text_method() {
    let content = MessageContent::Text("hello world".to_string());
    assert_eq!(content.text(), "hello world");
}

#[test]
fn test_message_content_text_all_from_blocks() {
    use crate::api::types::{ContentBlock, ImageUrl};

    let blocks = vec![
        ContentBlock::Text {
            text: "line1".to_string(),
        },
        ContentBlock::ImageUrl {
            image_url: ImageUrl {
                url: "data:image/png;base64,abc".to_string(),
                detail: None,
                measured_tokens: None,
            },
        },
        ContentBlock::Text {
            text: "line2".to_string(),
        },
    ];
    let content = MessageContent::Blocks(blocks);
    assert_eq!(content.text_all(), "line1\nline2");
}

#[test]
fn test_message_content_strip_images_to_single_text() {
    use crate::api::types::{ContentBlock, ImageUrl};

    let blocks = vec![
        ContentBlock::Text {
            text: "only text".to_string(),
        },
        ContentBlock::ImageUrl {
            image_url: ImageUrl {
                url: "data:image/png;base64,abc".to_string(),
                detail: None,
                measured_tokens: None,
            },
        },
    ];
    let content = MessageContent::Blocks(blocks);
    let stripped = content.strip_images();

    // Should collapse to single Text variant
    match stripped {
        MessageContent::Text(t) => assert_eq!(t, "only text"),
        MessageContent::Blocks(_) => panic!("Expected Text variant"),
    }
}

#[test]
fn test_message_content_with_image() {
    let content = MessageContent::Text("describe this".to_string());
    let with_image = content.with_image("base64encodeddata");

    match with_image {
        MessageContent::Blocks(blocks) => {
            assert_eq!(blocks.len(), 2);
            match &blocks[1] {
                ContentBlock::ImageUrl { image_url } => {
                    assert!(image_url
                        .url
                        .contains("data:image/png;base64,base64encodeddata"));
                }
                _ => panic!("Expected ImageUrl block"),
            }
        }
        _ => panic!("Expected Blocks variant"),
    }
}

#[test]
fn test_message_content_is_empty() {
    assert!(MessageContent::Text("".to_string()).is_empty());
    assert!(!MessageContent::Text("hello".to_string()).is_empty());
}

#[test]
fn test_message_content_contains() {
    let content = MessageContent::Text("hello world".to_string());
    assert!(content.contains("world"));
    assert!(!content.contains("foo"));
}

#[test]
fn test_message_content_len() {
    assert_eq!(MessageContent::Text("hello".to_string()).len(), 5);
    assert_eq!(MessageContent::Text("".to_string()).len(), 0);
}

#[test]
fn test_message_content_image_count() {
    use crate::api::types::{ContentBlock, ImageUrl};

    let text_only = MessageContent::Text("hello".to_string());
    assert_eq!(text_only.image_count(), 0);

    let blocks = vec![
        ContentBlock::Text {
            text: "text".to_string(),
        },
        ContentBlock::ImageUrl {
            image_url: ImageUrl {
                url: "data:image/png;base64,abc".to_string(),
                detail: None,
                measured_tokens: None,
            },
        },
        ContentBlock::ImageUrl {
            image_url: ImageUrl {
                url: "data:image/png;base64,def".to_string(),
                detail: None,
                measured_tokens: None,
            },
        },
    ];
    let with_images = MessageContent::Blocks(blocks);
    assert_eq!(with_images.image_count(), 2);
}

#[test]
fn test_message_content_has_images() {
    use crate::api::types::{ContentBlock, ImageUrl};

    let text_only = MessageContent::Text("hello".to_string());
    assert!(!text_only.has_images());

    let blocks = vec![
        ContentBlock::Text {
            text: "text".to_string(),
        },
        ContentBlock::ImageUrl {
            image_url: ImageUrl {
                url: "data:image/png;base64,abc".to_string(),
                detail: None,
                measured_tokens: None,
            },
        },
    ];
    let with_image = MessageContent::Blocks(blocks);
    assert!(with_image.has_images());
}

#[test]
fn test_message_content_default() {
    let content: MessageContent = Default::default();
    assert!(content.is_empty());
}

#[test]
fn test_message_content_partial_eq_str() {
    let content = MessageContent::Text("hello".to_string());
    assert!(content == *"hello");
    assert!(content == "hello");
}

#[test]
fn test_message_content_partial_eq_string() {
    let content = MessageContent::Text("hello".to_string());
    assert!(content == "hello");
}

#[test]
fn test_message_content_display() {
    let content = MessageContent::Text("display test".to_string());
    assert_eq!(format!("{}", content), "display test");
}

// ============================================
// Additional rand_jitter Tests
// ============================================

#[test]
fn test_rand_jitter_distribution() {
    // Call many times and verify distribution is roughly uniform
    let mut below_50 = 0;
    let mut above_50 = 0;

    for _ in 0..100 {
        let j = rand_jitter();
        if j < 0.5 {
            below_50 += 1;
        } else {
            above_50 += 1;
        }
        assert!((0.0..1.0).contains(&j));
    }

    // Roughly balanced (within reasonable bounds for randomness)
    // In 100 tries, we expect roughly 50/50 with some variance
    assert!(
        below_50 > 20 && below_50 < 80,
        "Distribution seems skewed: {} vs {}",
        below_50,
        above_50
    );
}

// ============================================
// Additional merge_extra_body Tests
// ============================================

#[test]
fn test_merge_extra_body_empty_extra() {
    let mut body = serde_json::json!({
        "model": "test",
        "messages": [],
    });

    // Empty extra_body map
    let extra = serde_json::Map::new();

    // Should succeed with no changes
    merge_extra_body(&mut body, Some(&extra), "test", None).unwrap();
    assert_eq!(body["model"], "test");
}

#[test]
fn test_merge_extra_body_null_body() {
    let mut body = serde_json::json!(null);
    let mut extra = serde_json::Map::new();
    extra.insert("top_p".to_string(), serde_json::json!(0.9));

    // Should fail because body is not an object
    let result = merge_extra_body(&mut body, Some(&extra), "test", None);
    assert!(result.is_err());
}

#[test]
fn test_merge_extra_body_guided_json() {
    let mut body = serde_json::json!({
        "model": "test",
        "messages": [],
    });

    let mut extra = serde_json::Map::new();
    extra.insert(
        "guided_json".to_string(),
        serde_json::json!({"type": "object"}),
    );

    merge_extra_body(&mut body, Some(&extra), "test", None).unwrap();
    assert!(body.get("guided_json").is_some());
}

#[test]
fn test_merge_extra_body_sampling_params() {
    let mut body = serde_json::json!({
        "model": "test",
        "messages": [],
    });

    let mut extra = serde_json::Map::new();
    extra.insert("top_k".to_string(), serde_json::json!(40));
    extra.insert("repetition_penalty".to_string(), serde_json::json!(1.1));
    extra.insert("frequency_penalty".to_string(), serde_json::json!(0.5));
    extra.insert("presence_penalty".to_string(), serde_json::json!(0.3));
    extra.insert("seed".to_string(), serde_json::json!(42));

    merge_extra_body(&mut body, Some(&extra), "test", None).unwrap();
    assert_eq!(body["top_k"], 40);
    assert_eq!(body["repetition_penalty"], 1.1);
    assert_eq!(body["frequency_penalty"], 0.5);
    assert_eq!(body["presence_penalty"], 0.3);
    assert_eq!(body["seed"], 42);
}

#[test]
fn test_merge_extra_body_rejects_user_field() {
    let mut body = serde_json::json!({
        "model": "test",
        "messages": [],
    });

    let mut extra = serde_json::Map::new();
    extra.insert("user".to_string(), serde_json::json!("username"));

    let result = merge_extra_body(&mut body, Some(&extra), "test", None);
    assert!(result.is_err());
    assert!(result
        .unwrap_err()
        .to_string()
        .contains("disallowed key 'user'"));
}

#[test]
fn test_merge_extra_body_allows_response_format_and_logprobs() {
    let mut body = serde_json::json!({
        "model": "test",
        "messages": [],
    });

    let mut extra = serde_json::Map::new();
    extra.insert(
        "response_format".to_string(),
        serde_json::json!({"type": "json_object"}),
    );
    extra.insert("logprobs".to_string(), serde_json::json!(true));
    extra.insert("top_logprobs".to_string(), serde_json::json!(5));

    let result = merge_extra_body(&mut body, Some(&extra), "test", None);
    assert!(
        result.is_ok(),
        "response_format and logprobs must be permitted: {:?}",
        result.err()
    );
    assert_eq!(body["response_format"]["type"], "json_object");
    assert_eq!(body["logprobs"], true);
    assert_eq!(body["top_logprobs"], 5);
}

// ============================================
// Additional ThinkingMode Tests
// ============================================

#[test]
fn test_thinking_mode_equality() {
    assert_eq!(ThinkingMode::Enabled, ThinkingMode::Enabled);
    assert_eq!(ThinkingMode::Disabled, ThinkingMode::Disabled);
    assert_eq!(ThinkingMode::Budget(1000), ThinkingMode::Budget(1000));

    assert_ne!(ThinkingMode::Enabled, ThinkingMode::Disabled);
    assert_ne!(ThinkingMode::Budget(1000), ThinkingMode::Budget(2000));
    assert_ne!(ThinkingMode::Enabled, ThinkingMode::Budget(1000));
}

#[test]
fn test_thinking_mode_copy() {
    let mode = ThinkingMode::Budget(4096);
    let copied = mode;
    assert_eq!(mode, copied);
}

// ============================================
// Additional canonicalize_message_order Tests
// ============================================

#[test]
fn test_canonicalize_user_at_start_single_system() {
    // Single system message after user is NOT moved (only multiple system messages are merged)
    let mut msgs = vec![Message::user("first"), Message::system("sys")];
    canonicalize_message_order(&mut msgs);
    // Order preserved when only one system message
    assert_eq!(msgs[0].role, "user");
    assert_eq!(msgs[1].role, "system");
}

#[test]
fn test_canonicalize_only_tool_messages() {
    let mut msgs = vec![
        Message::tool("result1", "call_1"),
        Message::tool("result2", "call_2"),
    ];
    canonicalize_message_order(&mut msgs);
    // Should inject user message at start
    assert_eq!(msgs[0].role, "user");
    assert_eq!(msgs[1].role, "tool");
    assert_eq!(msgs[2].role, "tool");
}

#[test]
fn test_canonicalize_skips_continuation_after_open_tool_pair() {
    // A trailing assistant that still carries `tool_calls` is an OPEN pair:
    // its role=tool results arrive on the next dispatch step. Wedging the
    // user continuation between the call and its future results would produce
    // the "messages with role 'tool' must immediately follow an assistant
    // message with 'tool_calls'" HTTP 400 on the next request — skip it.
    let mut msgs = vec![
        Message::system("sys".to_string()),
        Message::user("task".to_string()),
        Message {
            role: "assistant".to_string(),
            content: types::MessageContent::Text(String::new()),
            reasoning_content: None,
            tool_calls: Some(vec![types::ToolCall {
                id: "call_1".to_string(),
                call_type: "function".to_string(),
                function: types::ToolFunction {
                    name: "shell_exec".to_string(),
                    arguments: "{}".to_string(),
                },
            }]),
            tool_call_id: None,
            name: None,
        },
    ];
    canonicalize_message_order(&mut msgs);
    assert_eq!(
        msgs.len(),
        3,
        "no continuation may be appended after an open pair"
    );
    assert_eq!(msgs.last().unwrap().role, "assistant");
    assert!(msgs.last().unwrap().tool_calls.is_some());

    // Control: with Anthropic prefill guard enabled, a plain trailing assistant
    // gets its continuation; without it (non-Anthropic), it stays untouched.
    let mut control = vec![
        Message::system("sys".to_string()),
        Message::user("task".to_string()),
        Message::assistant("plain text".to_string()),
    ];
    canonicalize_message_order_with_options(&mut control, true);
    assert_eq!(control.len(), 4);
    assert_eq!(control.last().unwrap().role, "user");
    assert_eq!(control.last().unwrap().content, "Continue with the task.");

    let mut non_anthropic = vec![
        Message::system("sys".to_string()),
        Message::user("task".to_string()),
        Message::assistant("plain text".to_string()),
    ];
    canonicalize_message_order(&mut non_anthropic);
    assert_eq!(non_anthropic.len(), 3);
    assert_eq!(non_anthropic.last().unwrap().role, "assistant");
    assert_eq!(non_anthropic.last().unwrap().content, "plain text");
}

#[test]
fn test_canonicalize_system_after_user_single() {
    // Single system message after user/assistant is NOT moved
    let mut msgs = vec![
        Message::user("question"),
        Message::assistant("answer"),
        Message::system("feedback"),
    ];
    canonicalize_message_order(&mut msgs);
    // Order preserved when only one system message
    assert_eq!(msgs[0].role, "user");
    assert_eq!(msgs[1].role, "assistant");
    assert_eq!(msgs[2].role, "system");
}

// ============================================
// Send-time role alternation (coalesce_adjacent_plain_turns)
// ============================================

fn assistant_with_call(id: &str) -> Message {
    Message {
        role: "assistant".to_string(),
        content: types::MessageContent::Text(String::new()),
        reasoning_content: None,
        tool_calls: Some(vec![types::ToolCall {
            id: id.to_string(),
            call_type: "function".to_string(),
            function: types::ToolFunction {
                name: "shell_exec".to_string(),
                arguments: "{}".to_string(),
            },
        }]),
        tool_call_id: None,
        name: None,
    }
}

#[test]
fn test_canonicalize_user_system_user_becomes_one_user() {
    // A mid-conversation `Message::system` push between two user turns is
    // hoisted to index 0; the two user neighbours it leaves behind must be
    // folded so strict chat templates see alternating roles.
    let mut msgs = vec![
        Message::system("prompt"),
        Message::user("do the task"),
        Message::system("learning hint"),
        Message::user("more detail"),
    ];
    canonicalize_message_order(&mut msgs);
    assert_eq!(msgs.len(), 2);
    assert_eq!(msgs[0].role, "system");
    assert_eq!(msgs[0].content, "prompt\n\nlearning hint");
    assert_eq!(msgs[1].role, "user");
    assert_eq!(msgs[1].content, "do the task\n\nmore detail");
}

#[test]
fn test_canonicalize_interrupted_user_turn_merges_with_new_prompt() {
    let mut msgs = vec![
        Message::system("sys"),
        Message::user("first task"),
        Message::assistant("partial"),
        Message::assistant("more partial"),
        Message::user("interrupted prompt"),
        Message::user("new prompt"),
    ];
    canonicalize_message_order(&mut msgs);
    let roles: Vec<&str> = msgs.iter().map(|m| m.role.as_str()).collect();
    assert_eq!(roles, vec!["system", "user", "assistant", "user"]);
    assert_eq!(msgs[2].content, "partial\n\nmore partial");
    assert_eq!(msgs[3].content, "interrupted prompt\n\nnew prompt");
}

#[test]
fn test_canonicalize_never_merges_tool_results() {
    // XML tool results and role=tool messages are protocol payloads; they
    // must keep their own message even when a same-role neighbour follows.
    let mut msgs = vec![
        Message::system("sys"),
        Message::user("task"),
        Message::assistant("calling"),
        Message::user("<tool_result>ok</tool_result>"),
        Message::user("follow-up hint"),
        assistant_with_call("call_1"),
        Message::tool("r1", "call_1"),
        Message::tool("r2", "call_1"),
        Message::user("after tools"),
    ];
    let before = msgs.len();
    canonicalize_message_order(&mut msgs);
    assert_eq!(msgs.len(), before, "nothing here may be merged");
    assert_eq!(msgs[3].content, "<tool_result>ok</tool_result>");
    assert_eq!(msgs[4].content, "follow-up hint");
    assert_eq!(msgs[6].role, "tool");
    assert_eq!(msgs[7].role, "tool");

    // Two adjacent assistant messages where one carries tool_calls stay apart.
    let mut msgs = vec![
        Message::user("task"),
        Message::assistant("thinking aloud"),
        assistant_with_call("call_2"),
    ];
    canonicalize_message_order(&mut msgs);
    assert_eq!(msgs.len(), 3);
    assert!(msgs[2].tool_calls.is_some());
    assert_eq!(msgs[1].content, "thinking aloud");
}

#[test]
fn test_canonicalize_never_merges_images() {
    let image = Message::user_multimodal(
        types::MessageContent::Text("screenshot".to_string()).with_image("fakebase64"),
    );
    let mut msgs = vec![
        Message::system("sys"),
        Message::user("look"),
        image,
        Message::user("what is it?"),
    ];
    canonicalize_message_order(&mut msgs);
    assert_eq!(msgs.len(), 4);
    assert_eq!(msgs[2].content.image_count(), 1);
    assert_eq!(msgs[1].content, "look");
    assert_eq!(msgs[3].content, "what is it?");
}

#[test]
fn test_canonicalize_random_sequences_alternate_plain_turns() {
    // Property-style: across random role sequences, canonicalization never
    // leaves two adjacent plain-text user or plain-text assistant messages,
    // and it never drops text from any message.
    // Deterministic xorshift so a failure is reproducible.
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next = move |bound: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state % bound
    };
    for _ in 0..2000 {
        let len = next(12) as usize;
        let mut msgs = Vec::with_capacity(len);
        for i in 0..len {
            let m = match next(7) {
                0 => Message::system(format!("s{i}")),
                1 | 2 => Message::user(format!("u{i}")),
                3 => Message::user(format!("<tool_result>t{i}</tool_result>")),
                4 => Message::assistant(format!("a{i}")),
                5 => Message::tool(format!("r{i}"), format!("c{i}")),
                _ => Message::user_multimodal(
                    types::MessageContent::Text(format!("img{i}")).with_image("b64"),
                ),
            };
            msgs.push(m);
        }
        let texts: Vec<String> = msgs.iter().map(|m| m.content.text().to_string()).collect();
        canonicalize_message_order(&mut msgs);

        let is_plain = |m: &Message| {
            (m.role == "user" || m.role == "assistant")
                && matches!(m.content, types::MessageContent::Text(_))
                && m.tool_calls.is_none()
                && m.tool_call_id.is_none()
                && !m.content.text().contains("<tool_result>")
        };
        for pair in msgs.windows(2) {
            assert!(
                !(pair[0].role == pair[1].role && is_plain(&pair[0]) && is_plain(&pair[1])),
                "adjacent plain {} messages survived: {:?}",
                pair[0].role,
                msgs.iter()
                    .map(|m| (&m.role, m.content.text()))
                    .collect::<Vec<_>>()
            );
        }
        let joined: String = msgs
            .iter()
            .map(|m| m.content.text().to_string())
            .collect::<Vec<_>>()
            .join("\n\n");
        for t in texts {
            assert!(joined.contains(&t), "text {t:?} was lost");
        }
    }
}

// ============================================
// Additional Message Construction Tests
// ============================================

#[test]
fn test_message_strip_images() {
    use crate::api::types::MessageContent;

    let multimodal = MessageContent::Text("look at this".to_string()).with_image("fakebase64");
    let msg = Message::user_multimodal(multimodal);
    let stripped = msg.strip_images();

    match stripped.content {
        MessageContent::Text(t) => assert_eq!(t, "look at this"),
        MessageContent::Blocks(blocks) => {
            // Should only have text blocks
            assert!(!blocks
                .iter()
                .any(|b| matches!(b, ContentBlock::ImageUrl { .. })));
        }
    }
}

#[test]
fn test_message_assistant_with_reasoning() {
    let msg =
        Message::assistant_with_reasoning("The answer is 42.", "I need to calculate 6 * 7...");
    assert_eq!(msg.role, "assistant");
    assert_eq!(msg.content.text(), "The answer is 42.");
    assert_eq!(
        msg.reasoning_content,
        Some("I need to calculate 6 * 7...".to_string())
    );
}

#[test]
fn test_message_tool_construction() {
    let msg = Message::tool(r#"{"status": "ok"}"#, "call_abc123");
    assert_eq!(msg.role, "tool");
    assert_eq!(msg.tool_call_id, Some("call_abc123".to_string()));
    assert_eq!(msg.content.text(), r#"{"status": "ok"}"#);
}

// ============================================
// Additional ToolDefinition Tests
// ============================================

#[test]
fn test_tool_definition_serialization() {
    let tool = ToolDefinition {
        def_type: "function".to_string(),
        function: FunctionDefinition {
            name: "test_tool".to_string(),
            description: "A test tool".to_string(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "arg1": {"type": "string"}
                },
                "required": ["arg1"]
            }),
        },
    };

    let json = serde_json::to_string(&tool).unwrap();
    assert!(json.contains("\"type\":\"function\""));
    assert!(json.contains("test_tool"));
    assert!(json.contains("A test tool"));
}

// ============================================
// Additional CompletionRequest Tests
// ============================================

#[test]
fn test_completion_request_defaults() {
    let req = types::CompletionRequest {
        model: "test-model".to_string(),
        prompt: "Once upon a time".to_string(),
        max_tokens: None,
        temperature: None,
        top_p: None,
        stop: None,
    };

    let json = serde_json::to_string(&req).unwrap();
    assert!(!json.contains("max_tokens"));
    assert!(!json.contains("temperature"));
    assert!(!json.contains("top_p"));
    assert!(!json.contains("stop"));
}

#[test]
fn test_completion_request_with_stop_sequences() {
    let req = types::CompletionRequest {
        model: "test-model".to_string(),
        prompt: "Hello".to_string(),
        max_tokens: Some(100),
        temperature: Some(0.7),
        top_p: Some(0.9),
        stop: Some(vec!["\n".to_string(), "###".to_string()]),
    };

    let json = serde_json::to_string(&req).unwrap();
    // Newline is escaped as \\n in JSON, check for the escaped version
    assert!(json.contains("\\n"));
    assert!(json.contains("###"));
}

// ============================================
// Native function calling unification:
// chat() and chat_with_profile() must honour
// native_function_calling identically.
// ============================================

/// Helper: build a [`ToolDefinition`] for a fake `shell_exec` tool.
#[cfg(test)]
fn dummy_shell_tool() -> types::ToolDefinition {
    types::ToolDefinition {
        def_type: "function".to_string(),
        function: types::FunctionDefinition {
            name: "shell_exec".to_string(),
            description: "Execute a shell command".to_string(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {"command": {"type": "string"}},
                "required": ["command"],
            }),
        },
    }
}

/// Regression: `chat_with_profile` must honour `native_function_calling`.
///
/// Before this fix, the function hard-coded `false` when calling
/// `attach_tools_to_body`, so any swarm code routing through a
/// `ModelProfile` silently sent requests *without* `tool_choice: auto`.
/// This test verifies that when the profile sets
/// `native_function_calling = Some(true)`, the outgoing request body
/// contains `tool_choice: "auto"`.
#[tokio::test]
async fn test_chat_with_profile_honors_native_function_calling_true() {
    use crate::testing::mock_api::MockLlmServer;

    let server = MockLlmServer::builder()
        .with_response("native FC ack")
        .build()
        .await;

    let config = crate::config::Config {
        endpoint: format!("{}/v1", server.url()),
        ..Default::default()
    };
    let client = ApiClient::new(&config).unwrap();

    let profile = crate::config::ModelProfile {
        endpoint: format!("{}/v1", server.url()),
        model: "fc-model".to_string(),
        api_key: None,
        max_tokens: 1024,
        temperature: 0.5,
        modalities: vec!["text".to_string()],
        context_length: 32768,
        extra_body: None,
        native_function_calling: Some(true),
        max_retries: None,
        response_timeout_floor_secs: None,
    };

    let result = client
        .chat_with_profile(
            vec![Message::user("call a tool")],
            Some(vec![dummy_shell_tool()]),
            ThinkingMode::Enabled,
            &profile,
        )
        .await;
    assert!(
        result.is_ok(),
        "chat_with_profile failed: {:?}",
        result.err()
    );

    let bodies = server.captured_request_bodies().await;
    assert!(!bodies.is_empty(), "no request captured");
    let body: serde_json::Value = serde_json::from_str(&bodies[0]).unwrap();
    assert_eq!(
        body["tool_choice"], "auto",
        "profile native FC=true must produce tool_choice: auto, body was: {}",
        bodies[0]
    );
    assert!(body["tools"].is_array());

    server.stop().await;
}

/// Regression: profile with `native_function_calling = Some(false)`
/// must NOT send `tool_choice`.
#[tokio::test]
async fn test_chat_with_profile_honors_native_function_calling_false() {
    use crate::testing::mock_api::MockLlmServer;

    let server = MockLlmServer::builder()
        .with_response("text-mode ack")
        .build()
        .await;

    let config = crate::config::Config {
        endpoint: format!("{}/v1", server.url()),
        ..Default::default()
    };
    let client = ApiClient::new(&config).unwrap();

    let profile = crate::config::ModelProfile {
        endpoint: format!("{}/v1", server.url()),
        model: "text-mode".to_string(),
        api_key: None,
        max_tokens: 1024,
        temperature: 0.5,
        modalities: vec!["text".to_string()],
        context_length: 32768,
        extra_body: None,
        native_function_calling: Some(false),
        max_retries: None,
        response_timeout_floor_secs: None,
    };

    let result = client
        .chat_with_profile(
            vec![Message::user("call a tool")],
            Some(vec![dummy_shell_tool()]),
            ThinkingMode::Enabled,
            &profile,
        )
        .await;
    assert!(
        result.is_ok(),
        "chat_with_profile failed: {:?}",
        result.err()
    );

    let bodies = server.captured_request_bodies().await;
    let body: serde_json::Value = serde_json::from_str(&bodies[0]).unwrap();
    assert!(
        body.get("tool_choice").is_none(),
        "profile native FC=false must omit tool_choice, body was: {}",
        bodies[0]
    );

    server.stop().await;
}

/// Regression: with native function calling OFF, the main `chat()` wire body
/// must not carry the OpenAI `tools` schema — reasoning / non-FC models and
/// minimalist servers reject the field with HTTP 400. Tool definitions still
/// reach the model through the XML-protocol system prompt.
#[tokio::test]
async fn test_chat_xml_mode_wire_body_carries_no_tools_schema() {
    use crate::testing::mock_api::MockLlmServer;

    let server = MockLlmServer::builder()
        .with_response("text-mode ack")
        .build()
        .await;

    let mut config = crate::config::Config {
        endpoint: format!("{}/v1", server.url()),
        ..Default::default()
    };
    config.agent.native_function_calling = false;
    let client = ApiClient::new(&config).unwrap();

    let result = client
        .chat(
            vec![Message::user("call a tool")],
            Some(vec![dummy_shell_tool()]),
            ThinkingMode::Enabled,
        )
        .await;
    assert!(result.is_ok(), "chat failed: {:?}", result.err());

    let bodies = server.captured_request_bodies().await;
    assert!(!bodies.is_empty(), "no request captured");
    let body: serde_json::Value = serde_json::from_str(&bodies[0]).unwrap();
    assert!(
        body.get("tools").is_none(),
        "XML path must NOT carry the tools schema, body was: {}",
        bodies[0]
    );
    assert!(
        body.get("tool_choice").is_none(),
        "XML path must NOT carry tool_choice, body was: {}",
        bodies[0]
    );
    // The tool definitions still reached the model via the protocol prompt.
    let system_text = body["messages"][0]["content"].as_str().unwrap_or_default();
    assert!(
        system_text.contains("Tool protocol") && system_text.contains("shell_exec"),
        "XML protocol prompt must embed the tool schemas, system was: {}",
        system_text
    );

    server.stop().await;
}

/// Regression: with native function calling ON, the main `chat()` wire body
/// carries both `tools` and `tool_choice: "auto"`.
#[tokio::test]
async fn test_chat_native_fc_wire_body_carries_tools_and_tool_choice() {
    use crate::testing::mock_api::MockLlmServer;

    let server = MockLlmServer::builder()
        .with_response("native fc ack")
        .build()
        .await;

    let mut config = crate::config::Config {
        endpoint: format!("{}/v1", server.url()),
        ..Default::default()
    };
    config.agent.native_function_calling = true;
    let client = ApiClient::new(&config).unwrap();

    let result = client
        .chat(
            vec![Message::user("call a tool")],
            Some(vec![dummy_shell_tool()]),
            ThinkingMode::Enabled,
        )
        .await;
    assert!(result.is_ok(), "chat failed: {:?}", result.err());

    let bodies = server.captured_request_bodies().await;
    assert!(!bodies.is_empty(), "no request captured");
    let body: serde_json::Value = serde_json::from_str(&bodies[0]).unwrap();
    assert!(
        body["tools"].is_array(),
        "native FC wire body must carry tools, body was: {}",
        bodies[0]
    );
    assert_eq!(
        body["tool_choice"], "auto",
        "native FC wire body must carry tool_choice: auto, body was: {}",
        bodies[0]
    );

    server.stop().await;
}

/// Regression: when the profile leaves `native_function_calling = None`,
/// it inherits the parent client's `agent.native_function_calling`.
/// This test verifies the inheritance with the parent set to true.
#[tokio::test]
async fn test_chat_with_profile_inherits_parent_native_fc() {
    use crate::testing::mock_api::MockLlmServer;

    let server = MockLlmServer::builder()
        .with_response("inherited ack")
        .build()
        .await;

    let mut config = crate::config::Config {
        endpoint: format!("{}/v1", server.url()),
        ..Default::default()
    };
    config.agent.native_function_calling = true;
    let client = ApiClient::new(&config).unwrap();

    let profile = crate::config::ModelProfile {
        endpoint: format!("{}/v1", server.url()),
        model: "inherit".to_string(),
        api_key: None,
        max_tokens: 1024,
        temperature: 0.5,
        modalities: vec!["text".to_string()],
        context_length: 32768,
        extra_body: None,
        native_function_calling: None, // inherit from parent
        max_retries: None,
        response_timeout_floor_secs: None,
    };

    let result = client
        .chat_with_profile(
            vec![Message::user("call a tool")],
            Some(vec![dummy_shell_tool()]),
            ThinkingMode::Enabled,
            &profile,
        )
        .await;
    assert!(result.is_ok());

    let bodies = server.captured_request_bodies().await;
    let body: serde_json::Value = serde_json::from_str(&bodies[0]).unwrap();
    assert_eq!(
        body["tool_choice"], "auto",
        "profile with None must inherit parent native FC=true: {}",
        bodies[0]
    );

    server.stop().await;
}

/// Regression: `chat()` and `chat_with_profile()` must produce the same
/// `tool_choice` for the same effective `native_function_calling`. This
/// is the core invariant the unification is meant to enforce.
#[tokio::test]
async fn test_chat_and_chat_with_profile_agree_on_tool_choice() {
    use crate::testing::mock_api::MockLlmServer;

    let server = MockLlmServer::builder()
        .with_response("ack-1")
        .with_response("ack-2")
        .build()
        .await;

    let mut config = crate::config::Config {
        endpoint: format!("{}/v1", server.url()),
        ..Default::default()
    };
    config.agent.native_function_calling = true;
    let client = ApiClient::new(&config).unwrap();

    // Path 1: chat()
    let _ = client
        .chat(
            vec![Message::user("hi")],
            Some(vec![dummy_shell_tool()]),
            ThinkingMode::Enabled,
        )
        .await
        .unwrap();

    // Path 2: chat_with_profile() with explicit native FC = true
    let profile = crate::config::ModelProfile {
        endpoint: format!("{}/v1", server.url()),
        model: config.model.clone(),
        api_key: None,
        max_tokens: 1024,
        temperature: 0.5,
        modalities: vec!["text".to_string()],
        context_length: 32768,
        extra_body: None,
        native_function_calling: Some(true),
        max_retries: None,
        response_timeout_floor_secs: None,
    };
    let _ = client
        .chat_with_profile(
            vec![Message::user("hi")],
            Some(vec![dummy_shell_tool()]),
            ThinkingMode::Enabled,
            &profile,
        )
        .await
        .unwrap();

    let bodies = server.captured_request_bodies().await;
    assert_eq!(bodies.len(), 2);
    let b1: serde_json::Value = serde_json::from_str(&bodies[0]).unwrap();
    let b2: serde_json::Value = serde_json::from_str(&bodies[1]).unwrap();
    assert_eq!(
        b1["tool_choice"], b2["tool_choice"],
        "chat and chat_with_profile must agree on tool_choice when native FC matches"
    );
    assert_eq!(b1["tool_choice"], "auto");

    server.stop().await;
}

// ---------------------------------------------------------------------------
// 401 remediation hint (P0-6): a missing/wrong key must surface with the fix
// ---------------------------------------------------------------------------

#[test]
fn test_http_status_error_401_includes_remediation_hint() {
    let err = client::ApiClient::http_status_error(
        "https://api.openai.com/v1",
        reqwest::StatusCode::UNAUTHORIZED,
        "No cookie auth credentials found".to_string(),
        None,
    );
    let msg = format!("{}", err);
    assert!(msg.contains("401"), "status preserved: {}", msg);
    assert!(
        msg.contains("No cookie auth credentials found"),
        "upstream body kept: {}",
        msg
    );
    assert!(
        msg.contains("SELFWARE_API_KEY"),
        "fix hint present: {}",
        msg
    );
    assert!(
        msg.contains("config set-key"),
        "keyring path named: {}",
        msg
    );
    assert!(
        !msg.contains("OPENROUTER_API_KEY"),
        "OpenRouter var only named for OpenRouter: {}",
        msg
    );
}

#[test]
fn test_http_status_error_401_names_openrouter_var_for_openrouter() {
    let err = client::ApiClient::http_status_error(
        "https://openrouter.ai/api/v1",
        reqwest::StatusCode::UNAUTHORIZED,
        "unauthorized".to_string(),
        None,
    );
    let msg = format!("{}", err);
    assert!(msg.contains("OPENROUTER_API_KEY"), "{}", msg);
    assert!(msg.contains("SELFWARE_API_KEY"), "{}", msg);
}

#[test]
fn test_http_status_error_non_401_has_no_hint() {
    let err = client::ApiClient::http_status_error(
        "https://openrouter.ai/api/v1",
        reqwest::StatusCode::BAD_REQUEST,
        "bad request body".to_string(),
        None,
    );
    let msg = format!("{}", err);
    assert!(msg.contains("bad request body"), "{}", msg);
    assert!(
        !msg.contains("SELFWARE_API_KEY"),
        "no auth hint on non-401: {}",
        msg
    );
    // And the typed status is preserved for exit-code mapping.
    match err.downcast_ref::<crate::errors::ApiError>() {
        Some(crate::errors::ApiError::HttpStatus { status, .. }) => assert_eq!(*status, 400),
        other => panic!("expected ApiError::HttpStatus, got {:?}", other),
    }
}

#[test]
fn test_retryable_status_excludes_4xx() {
    // The don't-retry-4xx invariant across every client retry path: only
    // statuses configured in `retry_config.retryable_status_codes` may be
    // retried; auth/4xx failures and operator-excluded 5xx codes fail fast.
    let client = ApiClient::new(&crate::config::Config::default()).unwrap();
    for status in [400u16, 401, 403, 404, 405, 422, 501, 505] {
        let code = reqwest::StatusCode::from_u16(status).unwrap();
        assert!(
            !client.is_retryable_status(code),
            "{} must not be retried under default retryable_status_codes",
            status
        );
    }
    for status in [429u16, 500, 502, 503, 504] {
        let code = reqwest::StatusCode::from_u16(status).unwrap();
        assert!(
            client.is_retryable_status(code),
            "{} should be retried under default retryable_status_codes",
            status
        );
    }

    let narrowed = client.with_retry_config(RetryConfig {
        retryable_status_codes: vec![429],
        ..RetryConfig::default()
    });
    assert!(narrowed.is_retryable_status(reqwest::StatusCode::TOO_MANY_REQUESTS));
    assert!(!narrowed.is_retryable_status(reqwest::StatusCode::SERVICE_UNAVAILABLE));
    assert!(!narrowed.is_retryable_status(reqwest::StatusCode::INTERNAL_SERVER_ERROR));
}

// ============================================
// Adaptive server-speed timeout tests
// ============================================

#[test]
fn test_speed_tracker_empty_estimate_is_none() {
    let tracker = super::client::ServerSpeedTracker::new();
    assert!(tracker.estimate().is_none());
}

#[test]
fn test_speed_tracker_first_sample_sets_estimate() {
    let mut tracker = super::client::ServerSpeedTracker::new();
    tracker.record(10.0);
    assert_eq!(tracker.estimate(), Some(10.0));
}

#[test]
fn test_speed_tracker_ema_blends_samples() {
    let mut tracker = super::client::ServerSpeedTracker::new();
    tracker.record(10.0);
    tracker.record(20.0);
    // alpha = 0.4: 10 + 0.4 * (20 - 10) = 14
    let est = tracker.estimate().unwrap();
    assert!((est - 14.0).abs() < 1e-9, "unexpected EMA: {est}");
}

#[test]
fn test_speed_tracker_rejects_non_finite_and_non_positive() {
    let mut tracker = super::client::ServerSpeedTracker::new();
    tracker.record(f64::NAN);
    tracker.record(0.0);
    tracker.record(-5.0);
    assert!(tracker.estimate().is_none());
}

#[test]
fn test_adaptive_timeout_unmeasured_local_endpoint_assumes_slow_server() {
    let config = crate::config::Config {
        endpoint: "http://127.0.0.1:30000/v1".to_string(),
        max_tokens: 2048,
        ..Default::default()
    };
    let client = ApiClient::new(&config).unwrap();
    // local default 3 t/s: 2048 / 3 * 2.5 = 1706.67 -> 1707
    assert_eq!(client.adaptive_response_timeout_secs(), 1707);
}

#[test]
fn test_adaptive_timeout_unmeasured_remote_endpoint_uses_floor() {
    let config = crate::config::Config {
        endpoint: "https://api.example.com/v1".to_string(),
        max_tokens: 2048,
        ..Default::default()
    };
    let client = ApiClient::new(&config).unwrap();
    // remote default 30 t/s: 2048 / 30 * 2.5 = 171 -> floor 600
    assert_eq!(client.adaptive_response_timeout_secs(), 600);
}

#[test]
fn test_adaptive_timeout_uses_measured_speed() {
    let config = crate::config::Config {
        endpoint: "http://127.0.0.1:30000/v1".to_string(),
        max_tokens: 2048,
        ..Default::default()
    };
    let client = ApiClient::new(&config).unwrap();
    client.speed_tracker.lock().unwrap().record(4.0);
    // 2048 / 4 * 2.5 = 1280
    assert_eq!(client.adaptive_response_timeout_secs(), 1280);
}

#[test]
fn test_adaptive_timeout_respects_larger_step_timeout() {
    let config = crate::config::Config {
        endpoint: "https://api.example.com/v1".to_string(),
        max_tokens: 1024,
        agent: crate::config::AgentConfig {
            step_timeout_secs: 900,
            ..Default::default()
        },
        ..Default::default()
    };
    let client = ApiClient::new(&config).unwrap();
    // computed value is below 900 -> step timeout wins
    assert_eq!(client.adaptive_response_timeout_secs(), 900);
}

#[test]
fn test_adaptive_timeout_clamps_to_ceiling() {
    let config = crate::config::Config {
        endpoint: "http://127.0.0.1:30000/v1".to_string(),
        max_tokens: 8192,
        ..Default::default()
    };
    let client = ApiClient::new(&config).unwrap();
    client.speed_tracker.lock().unwrap().record(0.1);
    // 8192 / 0.1 * 2.5 = 204800 -> clamp 7200
    assert_eq!(client.adaptive_response_timeout_secs(), 7200);
}

// --- Reasoning-budget exhaustion (GLM 5.3 evolution review, 2026-08-23) ---
//
// Measured failure mode with hosted reasoning models: the whole completion
// budget burns on hidden reasoning, returning finish_reason=length with an
// empty answer. The client must (a) retry once with bounded reasoning when
// the user has not pinned reasoning keys, and (b) otherwise fail with a
// typed error instead of a "successful" empty answer.

/// Mock server helper: accepts `responses.len()` connections, records each
/// request body, replies with the matching JSON body.
macro_rules! reasoning_mock_server {
    ($listener:expr, $bodies:expr, $responses:expr) => {{
        // Bind outside the async move so only the cloned Arc is captured.
        let bodies = $bodies;
        tokio::spawn(async move {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            for resp_body in $responses {
                let (mut socket, _) = $listener.accept().await.unwrap();
                let mut buf = vec![0u8; 65536];
                let n = socket.read(&mut buf).await.unwrap();
                bodies
                    .lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&buf[..n]).to_string());
                let response = format!(
                    "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                    resp_body.len(),
                    resp_body
                );
                socket.write_all(response.as_bytes()).await.unwrap();
                drop(socket);
            }
        })
    }};
}

const EXHAUSTED_BODY: &str = r#"{"id":"c-x","object":"chat.completion","created":123,"model":"test","choices":[{"index":0,"message":{"role":"assistant","content":"","reasoning_content":"long hidden reasoning trace"},"finish_reason":"length"}],"usage":{"prompt_tokens":5,"completion_tokens":100,"total_tokens":105}}"#;

#[tokio::test]
async fn test_chat_retries_once_with_bounded_reasoning_on_budget_exhaustion() {
    use std::sync::{Arc, Mutex};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let bodies = Arc::new(Mutex::new(Vec::<String>::new()));

    let ok_body = r#"{"id":"c-ok","object":"chat.completion","created":123,"model":"test","choices":[{"index":0,"message":{"role":"assistant","content":"recovered answer"},"finish_reason":"stop"}],"usage":{"prompt_tokens":5,"completion_tokens":10,"total_tokens":15}}"#;
    let server = reasoning_mock_server!(listener, bodies.clone(), [EXHAUSTED_BODY, ok_body]);

    let config = crate::config::Config {
        endpoint: format!("http://127.0.0.1:{}/v1", addr.port()),
        ..Default::default()
    };
    let client = ApiClient::new(&config).unwrap();

    let result = client
        .chat(vec![Message::user("q")], None, ThinkingMode::Enabled)
        .await
        .expect("bounded-reasoning retry should recover");
    assert_eq!(result.choices[0].message.content, "recovered answer");

    let (count, first, second) = {
        let seen = bodies.lock().unwrap();
        (seen.len(), seen[0].clone(), seen[1].clone())
    };
    assert_eq!(count, 2, "exactly one bounded-reasoning retry");
    assert!(!first.contains("reasoning_effort"));
    assert!(
        second.contains("\"reasoning_effort\":\"low\""),
        "retry must pin reasoning_effort=low: {second}"
    );
    let _ = server.await;
}

#[tokio::test]
async fn test_chat_unattributed_reasoning_tokens_falls_back_to_estimate() {
    use std::sync::{Arc, Mutex};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let bodies = Arc::new(Mutex::new(Vec::<String>::new()));

    // Response with 0 reasoning_tokens reported by backend, but 72 chars of reasoning_content
    let sglang_unattributed_body = r#"{"id":"c-sglang","object":"chat.completion","created":123,"model":"test","choices":[{"index":0,"message":{"role":"assistant","content":"4","reasoning_content":"Let me calculate: Alice has 12 apples, gives 6 to Bob, then eats 2, leaving 4."},"finish_reason":"stop"}],"usage":{"prompt_tokens":20,"completion_tokens":56,"total_tokens":76,"reasoning_tokens":0}}"#;
    let server = reasoning_mock_server!(listener, bodies.clone(), [sglang_unattributed_body]);

    let config = crate::config::Config {
        endpoint: format!("http://127.0.0.1:{}/v1", addr.port()),
        ..Default::default()
    };
    let client = ApiClient::new(&config).unwrap();

    let result = client
        .chat(vec![Message::user("q")], None, ThinkingMode::Enabled)
        .await
        .expect("chat should succeed");

    assert_eq!(result.choices[0].message.content, "4");
    // Wire returned reasoning_tokens: 0, which is preserved in wire field:
    assert_eq!(result.usage.reasoning_tokens, Some(0));
    assert_eq!(result.usage.reported_reasoning_tokens(), None);
    assert!(result.usage.is_estimated_reasoning());
    assert!(result.usage.estimated_reasoning_tokens.is_some());
    // Usage::reasoning_tokens() falls back to the separately attributed estimate
    let r_tokens = result.usage.reasoning_tokens();
    assert!(
        r_tokens.is_some() && r_tokens.unwrap() > 0,
        "reasoning tokens should be estimated when wire reports 0 with non-empty reasoning content, got: {:?}",
        r_tokens
    );
    assert_eq!(r_tokens, result.usage.estimated_reasoning_tokens);
    let _ = server.await;
}

#[tokio::test]
async fn test_chat_preserves_authoritative_nested_reasoning_without_estimate() {
    use std::sync::{Arc, Mutex};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let bodies = Arc::new(Mutex::new(Vec::<String>::new()));

    // Response with authoritative nested details, no top-level flat reasoning_tokens
    let body = r#"{"id":"c-openai","object":"chat.completion","created":123,"model":"test","choices":[{"index":0,"message":{"role":"assistant","content":"4","reasoning_content":"Let me think carefully about this math problem..."},"finish_reason":"stop"}],"usage":{"prompt_tokens":20,"completion_tokens":56,"total_tokens":76,"completion_tokens_details":{"reasoning_tokens":42}}}"#;
    let server = reasoning_mock_server!(listener, bodies.clone(), [body]);

    let config = crate::config::Config {
        endpoint: format!("http://127.0.0.1:{}/v1", addr.port()),
        ..Default::default()
    };
    let client = ApiClient::new(&config).unwrap();

    let result = client
        .chat(vec![Message::user("q")], None, ThinkingMode::Enabled)
        .await
        .expect("chat should succeed");

    // Authoritative nested count MUST NOT be overwritten by a local estimate
    assert_eq!(result.usage.reported_reasoning_tokens(), Some(42));
    assert_eq!(result.usage.reasoning_tokens(), Some(42));
    assert_eq!(result.usage.estimated_reasoning_tokens, None);
    assert!(!result.usage.is_estimated_reasoning());
    assert_eq!(
        result
            .usage
            .completion_tokens_details
            .as_ref()
            .and_then(|d| d.reasoning_tokens),
        Some(42)
    );
    let _ = server.await;
}

#[tokio::test]
async fn test_chat_preserves_authoritative_nested_reasoning_when_flat_is_zero() {
    use std::sync::{Arc, Mutex};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let bodies = Arc::new(Mutex::new(Vec::<String>::new()));

    // Response with flat reasoning_tokens: 0 AND authoritative nested details: 45
    let body = r#"{"id":"c-flat-zero","object":"chat.completion","created":123,"model":"test","choices":[{"index":0,"message":{"role":"assistant","content":"4","reasoning_content":"Step 1: calculate 2+2..."},"finish_reason":"stop"}],"usage":{"prompt_tokens":20,"completion_tokens":56,"total_tokens":76,"reasoning_tokens":0,"completion_tokens_details":{"reasoning_tokens":45}}}"#;
    let server = reasoning_mock_server!(listener, bodies.clone(), [body]);

    let config = crate::config::Config {
        endpoint: format!("http://127.0.0.1:{}/v1", addr.port()),
        ..Default::default()
    };
    let client = ApiClient::new(&config).unwrap();

    let result = client
        .chat(vec![Message::user("q")], None, ThinkingMode::Enabled)
        .await
        .expect("chat should succeed");

    // Flat 0 must NOT shadow the valid nested count of 45
    assert_eq!(result.usage.reported_reasoning_tokens(), Some(45));
    assert_eq!(result.usage.reasoning_tokens(), Some(45));
    assert_eq!(result.usage.estimated_reasoning_tokens, None);
    assert!(!result.usage.is_estimated_reasoning());
    let _ = server.await;
}

#[test]
fn test_usage_reported_reasoning_tokens_flat_zero_preserves_nested() {
    use crate::api::types::{CompletionTokensDetails, Usage};

    // Case 1: Flat 0, nested 45 -> reported is Some(45), not estimated
    let u1 = Usage {
        reasoning_tokens: Some(0),
        completion_tokens_details: Some(CompletionTokensDetails {
            reasoning_tokens: Some(45),
            accepted_prediction_tokens: None,
            rejected_prediction_tokens: None,
        }),
        ..Default::default()
    };
    assert_eq!(u1.reported_reasoning_tokens(), Some(45));
    assert_eq!(u1.reasoning_tokens(), Some(45));
    assert!(!u1.is_estimated_reasoning());

    // Case 2: Flat 50, nested 45 -> flat takes precedence
    let u2 = Usage {
        reasoning_tokens: Some(50),
        completion_tokens_details: Some(CompletionTokensDetails {
            reasoning_tokens: Some(45),
            accepted_prediction_tokens: None,
            rejected_prediction_tokens: None,
        }),
        ..Default::default()
    };
    assert_eq!(u2.reported_reasoning_tokens(), Some(50));
    assert_eq!(u2.reasoning_tokens(), Some(50));

    // Case 3: Flat 0, nested 0 -> unattributed (None)
    let u3 = Usage {
        reasoning_tokens: Some(0),
        completion_tokens_details: Some(CompletionTokensDetails {
            reasoning_tokens: Some(0),
            accepted_prediction_tokens: None,
            rejected_prediction_tokens: None,
        }),
        estimated_reasoning_tokens: Some(30),
        ..Default::default()
    };
    assert_eq!(u3.reported_reasoning_tokens(), None);
    assert_eq!(u3.reasoning_tokens(), Some(30));
    assert!(u3.is_estimated_reasoning());

    // Case 4: Flat None, nested 45 -> Some(45)
    let u4 = Usage {
        reasoning_tokens: None,
        completion_tokens_details: Some(CompletionTokensDetails {
            reasoning_tokens: Some(45),
            accepted_prediction_tokens: None,
            rejected_prediction_tokens: None,
        }),
        ..Default::default()
    };
    assert_eq!(u4.reported_reasoning_tokens(), Some(45));
    assert_eq!(u4.reasoning_tokens(), Some(45));
}

#[tokio::test]
async fn test_chat_typed_error_when_reasoning_retry_also_exhausts() {
    use std::sync::{Arc, Mutex};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let bodies = Arc::new(Mutex::new(Vec::<String>::new()));

    let server = reasoning_mock_server!(listener, bodies.clone(), [EXHAUSTED_BODY, EXHAUSTED_BODY]);

    let config = crate::config::Config {
        endpoint: format!("http://127.0.0.1:{}/v1", addr.port()),
        ..Default::default()
    };
    let client = ApiClient::new(&config).unwrap();

    let err = client
        .chat(vec![Message::user("q")], None, ThinkingMode::Enabled)
        .await
        .expect_err("double exhaustion must fail");
    match err.downcast_ref::<crate::errors::ApiError>() {
        Some(crate::errors::ApiError::ReasoningBudgetExhausted { .. }) => {}
        other => panic!(
            "expected ApiError::ReasoningBudgetExhausted, got {:?}",
            other
        ),
    }
    assert_eq!(
        bodies.lock().unwrap().len(),
        2,
        "one retry, then typed error"
    );
    let _ = server.await;
}

#[tokio::test]
async fn test_chat_length_with_answer_content_does_not_retry() {
    use std::sync::{Arc, Mutex};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let bodies = Arc::new(Mutex::new(Vec::<String>::new()));

    // finish_reason=length but the answer IS present (truncated prose) — a
    // legitimate partial answer, not reasoning starvation: pass it through.
    let partial = r#"{"id":"c-p","object":"chat.completion","created":123,"model":"test","choices":[{"index":0,"message":{"role":"assistant","content":"partial answer text"},"finish_reason":"length"}],"usage":{"prompt_tokens":5,"completion_tokens":100,"total_tokens":105}}"#;
    let server = reasoning_mock_server!(listener, bodies.clone(), [partial]);

    let config = crate::config::Config {
        endpoint: format!("http://127.0.0.1:{}/v1", addr.port()),
        ..Default::default()
    };
    let client = ApiClient::new(&config).unwrap();

    let result = client
        .chat(vec![Message::user("q")], None, ThinkingMode::Enabled)
        .await
        .expect("partial answer passes through");
    assert_eq!(result.choices[0].message.content, "partial answer text");
    assert_eq!(
        bodies.lock().unwrap().len(),
        1,
        "no retry without starvation"
    );
    let _ = server.await;
}

#[tokio::test]
async fn test_chat_no_reasoning_retry_when_user_pinned_effort() {
    use std::sync::{Arc, Mutex};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let bodies = Arc::new(Mutex::new(Vec::<String>::new()));

    let server = reasoning_mock_server!(listener, bodies.clone(), [EXHAUSTED_BODY]);

    // The user already pinned a reasoning effort — the client must not
    // second-guess it, only report the typed exhaustion.
    let config = crate::config::Config {
        endpoint: format!("http://127.0.0.1:{}/v1", addr.port()),
        extra_body: Some(
            serde_json::json!({"reasoning_effort": "medium"})
                .as_object()
                .unwrap()
                .clone(),
        ),
        ..Default::default()
    };
    let client = ApiClient::new(&config).unwrap();

    let err = client
        .chat(vec![Message::user("q")], None, ThinkingMode::Enabled)
        .await
        .expect_err("pinned reasoning still exhausts -> typed error");
    match err.downcast_ref::<crate::errors::ApiError>() {
        Some(crate::errors::ApiError::ReasoningBudgetExhausted { .. }) => {}
        other => panic!(
            "expected ApiError::ReasoningBudgetExhausted, got {:?}",
            other
        ),
    }
    assert_eq!(bodies.lock().unwrap().len(), 1, "no retry when user pinned");
    let _ = server.await;
}

#[tokio::test]
async fn test_streaming_response_collect_missing_finish_reason_stays_none() {
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        drain_http_request(&mut socket).await;
        // Content but no finish_reason on any chunk: collect() must report
        // None (callers map it to "unknown"), not a fabricated "stop".
        let events = vec![
            r#"data: {"choices":[{"delta":{"content":"Hello"}}]}"#,
            "data: [DONE]",
        ];

        let mut full_body = String::new();
        for event in &events {
            full_body.push_str(event);
            full_body.push_str("\n\n");
        }

        let chunk = format!("{:X}\r\n{}\r\n", full_body.len(), full_body);
        let end_chunk = "0\r\n\r\n";
        let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{}{}",
                chunk, end_chunk
            );
        socket.write_all(response.as_bytes()).await.unwrap();
    });

    let response = reqwest::get(format!("http://{}", addr)).await.unwrap();
    let stream = StreamingResponse::new(response, Duration::from_secs(5), None);
    let result = stream.collect().await;
    assert!(result.is_ok());
    let chat_resp = result.unwrap();
    assert_eq!(chat_resp.choices[0].message.content, "Hello");
    assert!(chat_resp.choices[0].finish_reason.is_none());

    let _ = server.await;
}

#[tokio::test]
async fn test_streaming_response_collect_zero_events_without_done_is_error() {
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        drain_http_request(&mut socket).await;
        // A proxy answering 200 with an HTML error page: zero parseable SSE
        // events and no [DONE] marker must surface as a typed error, not an
        // empty "successful" completion.
        let body = "<html><body><h1>502 Bad Gateway</h1></body></html>";
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        socket.write_all(response.as_bytes()).await.unwrap();
    });

    let response = reqwest::get(format!("http://{}", addr)).await.unwrap();
    let stream = StreamingResponse::new(response, Duration::from_secs(5), None);
    let result = stream.collect().await;
    let err = result.expect_err("zero-event stream without [DONE] must fail");
    assert!(
        err.chain().any(|c| matches!(
            c.downcast_ref::<crate::errors::ApiError>(),
            Some(crate::errors::ApiError::Parse(_))
        )),
        "expected ApiError::Parse, got: {:?}",
        err
    );

    let _ = server.await;
}

#[test]
fn test_per_call_stream_deadline_merges_adaptive_and_run_wall() {
    use std::time::{Duration, Instant};
    let config = crate::config::Config {
        endpoint: "http://127.0.0.1:30000/v1".to_string(),
        max_tokens: 2048,
        ..Default::default()
    };
    let client = ApiClient::new(&config).unwrap();
    client.speed_tracker.lock().unwrap().record(4.0);
    // Adaptive budget: 2048 / 4 * 2.5 = 1280s.
    let now = Instant::now();

    // No run deadline: the per-call adaptive bound applies (~1280s out).
    let d = client.per_call_stream_deadline(None);
    let delta = d.saturating_duration_since(now);
    assert!(
        (Duration::from_secs(1279)..=Duration::from_secs(1281)).contains(&delta),
        "adaptive per-call bound expected, got {delta:?}"
    );

    // Run deadline SOONER than the adaptive bound: the run wall wins.
    let run = now + Duration::from_secs(60);
    let d = client.per_call_stream_deadline(Some(run));
    assert!(
        d.saturating_duration_since(now) <= Duration::from_secs(61),
        "sooner run wall must win"
    );

    // Run deadline LATER than the adaptive bound: the per-call bound wins —
    // this is the case that used to leave streams unbounded for hours.
    let run = now + Duration::from_secs(7200);
    let d = client.per_call_stream_deadline(Some(run));
    let delta = d.saturating_duration_since(now);
    assert!(
        (Duration::from_secs(1279)..=Duration::from_secs(1281)).contains(&delta),
        "per-call bound must win over a distant run wall, got {delta:?}"
    );
}

#[test]
fn test_usage_reconciliation_and_prompt_floor_verification() {
    // Exact reconciliation: prompt_tokens + completion_tokens == total_tokens
    let reconciled_usage = Usage {
        prompt_tokens: 1500,
        completion_tokens: 350,
        total_tokens: 1850,
        cost: None,
        ..Default::default()
    };
    assert!(
        reconciled_usage.is_reconciled(),
        "usage must be reconciled when total matches sum"
    );
    assert!(
        reconciled_usage.verifies_prompt_floor(1000),
        "prompt must satisfy lower expected floor"
    );

    // Unreconciled usage: server returns inconsistent numbers
    let unreconciled_usage = Usage {
        prompt_tokens: 1500,
        completion_tokens: 350,
        total_tokens: 2000,
        cost: None,
        ..Default::default()
    };
    assert!(
        !unreconciled_usage.is_reconciled(),
        "usage must fail reconciliation when sum differs"
    );

    // Silent prompt shrinking/compression detection:
    // When sending 11k tokens, if the backend (SGLang N-gram prefill) silently drops/compresses
    // the prompt to 52 tokens, verifies_prompt_floor must catch this dishonest accounting.
    let compressed_usage = Usage {
        prompt_tokens: 52,
        completion_tokens: 100,
        total_tokens: 152,
        cost: None,
        ..Default::default()
    };
    assert!(
        !compressed_usage.verifies_prompt_floor(5000),
        "silent prompt shrinking (52 tokens vs 5000 expected) must be caught by prompt floor check"
    );

    // Omitted or explicit all-zero `0/0/0` usage (`Usage::default()`) is never a reconciled receipt,
    // and arithmetic overflow in `prompt_tokens + completion_tokens` fails closed cleanly.
    assert!(
        !Usage::default().is_reconciled(),
        "0/0/0 Usage::default() must never report is_reconciled() == true"
    );
    let wire_zero: Usage =
        serde_json::from_str(r#"{"prompt_tokens":0,"completion_tokens":0,"total_tokens":0}"#)
            .expect("0/0/0 usage JSON should deserialize");
    assert!(
        !wire_zero.is_reconciled(),
        "explicit wire 0/0/0 usage must never report reconciled"
    );
    let overflow_usage = Usage {
        prompt_tokens: usize::MAX,
        completion_tokens: 1,
        total_tokens: usize::MAX,
        ..Default::default()
    };
    assert!(
        !overflow_usage.is_reconciled(),
        "overflowing prompt + completion must not report reconciled"
    );
    assert!(!overflow_usage.is_complete_for_budget());

    // `is_complete_for_budget` requires non-zero prompt + reconciled W5 shape,
    // while `has_any_tokens` tracks raw wire `!(0/0/0)` presence.
    assert!(reconciled_usage.is_complete_for_budget());
    assert!(reconciled_usage.has_any_tokens());
    assert!(!Usage::default().is_complete_for_budget());
    assert!(!Usage::default().has_any_tokens());
    for (p, c, t) in [(0, 20, 20), (30, 20, 0), (8, 2, 8), (30, 20, 40)] {
        let u = Usage {
            prompt_tokens: p,
            completion_tokens: c,
            total_tokens: t,
            ..Default::default()
        };
        assert!(u.has_any_tokens(), "{p}/{c}/{t} has positive wire token(s)");
        assert!(
            !u.is_complete_for_budget(),
            "{p}/{c}/{t} must not satisfy is_complete_for_budget()"
        );
    }
    let w5_with_overhead = Usage {
        prompt_tokens: 1500,
        completion_tokens: 350,
        total_tokens: 2000,
        ..Default::default()
    };
    assert!(w5_with_overhead.has_any_tokens());
    assert!(
        w5_with_overhead.is_complete_for_budget(),
        "W5 total >= prompt + completion (unsplit reasoning/overhead) satisfies is_complete_for_budget()"
    );
}

#[test]
fn test_choice_logprobs_and_usage_token_details_serde() {
    let choice_json = serde_json::json!({
        "index": 0,
        "message": {
            "role": "assistant",
            "content": "Hello world"
        },
        "finish_reason": "stop",
        "logprobs": {
            "content": [
                { "token": "Hello", "logprob": -0.01 },
                { "token": " world", "logprob": -0.05 }
            ]
        }
    });
    let choice: Choice = serde_json::from_value(choice_json).expect("choice should deserialize");
    assert!(choice.logprobs.is_some());
    let logprobs_obj = choice.logprobs.unwrap();
    assert_eq!(logprobs_obj["content"][0]["token"], "Hello");

    let usage_json = serde_json::json!({
        "prompt_tokens": 120,
        "completion_tokens": 80,
        "total_tokens": 200,
        "completion_tokens_details": {
            "reasoning_tokens": 45,
            "accepted_prediction_tokens": 0,
            "rejected_prediction_tokens": 0
        },
        "prompt_tokens_details": {
            "cached_tokens": 64
        }
    });
    let usage: Usage = serde_json::from_value(usage_json).expect("usage should deserialize");
    assert_eq!(usage.prompt_tokens, 120);
    assert_eq!(usage.completion_tokens, 80);
    assert_eq!(usage.total_tokens, 200);
    let ctd = usage.completion_tokens_details.expect("completion details");
    assert_eq!(ctd.reasoning_tokens, Some(45));
    let ptd = usage.prompt_tokens_details.expect("prompt details");
    assert_eq!(ptd.cached_tokens, Some(64));
}

#[tokio::test]
async fn test_zero_reported_total_stays_zero_on_response_and_charges_budget_ledger() {
    let server = crate::testing::mock_api::MockLlmServer::builder()
        .with_usage(100, 50, 0)
        .with_response("Hello from non-streaming")
        .build()
        .await;

    let config = crate::test_support::mock_agent_config(&format!("{}/v1", server.url()));
    let client = ApiClient::new(&config).expect("client should build");

    let (resp, meta) = client
        .chat_with_meta(vec![Message::user("Hi")], None, ThinkingMode::Disabled)
        .await
        .expect("chat should succeed");
    assert_eq!(resp.usage.prompt_tokens, 100);
    assert_eq!(resp.usage.completion_tokens, 50);
    assert_eq!(
        resp.usage.total_tokens, 0,
        "provider total_tokens: 0 must stay 0 on ChatResponse.usage"
    );
    assert!(
        !resp.usage.is_reconciled(),
        "zero total_tokens with nonzero components must not report reconciled"
    );
    assert_eq!(meta.total_tokens, None);
    let attempts = client.usage_attempts();
    assert_eq!(attempts.len(), 1);
    assert!(!attempts[0].reported_fields.total);
    assert_eq!(attempts[0].raw_usage.as_ref().unwrap().total_tokens, 0);
    assert_eq!(
        attempts[0].usage.as_ref().unwrap().total_tokens,
        150,
        "budget ledger must still charge derived prompt + completion toward token caps"
    );
    server.stop().await;

    // Streamed response with explicit total_tokens: 0 also keeps total_tokens == 0 on wire Usage.
    use tokio::io::AsyncWriteExt;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let stream_srv = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        drain_http_request(&mut socket).await;
        let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"Hi\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":100,\"completion_tokens\":50,\"total_tokens\":0}}\n\ndata: [DONE]\n\n";
        let wire = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
            sse.len(),
            sse
        );
        socket.write_all(wire.as_bytes()).await.unwrap();
    });
    let stream_cfg =
        crate::test_support::mock_agent_config(&format!("http://127.0.0.1:{}/v1", addr.port()));
    let stream_client = ApiClient::new(&stream_cfg).expect("stream client should build");
    let streamed_resp = stream_client
        .chat_stream(vec![Message::user("Hi")], None, ThinkingMode::Disabled)
        .await
        .expect("chat_stream should succeed")
        .collect()
        .await
        .expect("stream collect should succeed");
    let _ = stream_srv.await;
    assert_eq!(streamed_resp.usage.prompt_tokens, 100);
    assert_eq!(streamed_resp.usage.completion_tokens, 50);
    assert_eq!(streamed_resp.usage.total_tokens, 0);
    assert!(!streamed_resp.usage.is_reconciled());
    let stream_attempts = stream_client.usage_attempts();
    assert_eq!(stream_attempts.len(), 1);
    assert!(!stream_attempts[0].reported_fields.total);
    assert_eq!(
        stream_attempts[0].raw_usage.as_ref().unwrap().total_tokens,
        0
    );
    assert_eq!(
        stream_attempts[0].usage.as_ref().unwrap().total_tokens,
        150,
        "stream budget ledger must still charge derived 150 toward caps"
    );
}

// ============================================
// Side calls and gateway timeouts (2026-09-24 ngrok ERR_NGROK_3004 runs)
// ============================================

/// The body ngrok answers with when it cuts a request at its 300 s timer
/// (abridged from the kvstore_nat run log).
const NGROK_3004_BODY: &str = "<!DOCTYPE html><html><head><meta name=\"author\" content=\"ngrok\">\
<noscript>ngrok gateway error\nThe server returned an invalid or incomplete HTTP response. \
(ERR_NGROK_3004)</noscript></head><body id=\"ngrok\"></body></html>";

fn fast_retry_config(max_retries: u32) -> RetryConfig {
    RetryConfig {
        max_retries,
        initial_delay_ms: 1,
        max_delay_ms: 1,
        retryable_status_codes: vec![429, 500, 502, 503, 504],
    }
}

fn is_gateway_timeout(err: &anyhow::Error) -> bool {
    err.chain().any(|c| {
        matches!(
            c.downcast_ref::<crate::errors::ApiError>(),
            Some(crate::errors::ApiError::GatewayTimeout { .. })
        )
    })
}

#[test]
fn classify_gateway_timeout_needs_a_marker_or_a_long_wait() {
    use super::client::classify_gateway_timeout;
    let fast = Duration::from_millis(200);
    let slow = Duration::from_secs(300);
    // ngrok's cut page, even when it arrives fast.
    assert!(classify_gateway_timeout(503, NGROK_3004_BODY, fast).is_some());
    // A plain 5xx that arrived at a gateway's cut-off.
    assert!(classify_gateway_timeout(502, "Bad Gateway", slow).is_some());
    assert!(classify_gateway_timeout(504, "", slow).is_some());
    assert!(classify_gateway_timeout(504, "504 Gateway Time-out", fast).is_some());
    // A fast plain 503 stays an ordinary retryable error (kvstore_ext
    // recovered from exactly this on its first retry).
    assert!(classify_gateway_timeout(503, "Service Unavailable", fast).is_none());
    // Other statuses never qualify.
    assert!(classify_gateway_timeout(500, NGROK_3004_BODY, slow).is_none());
    assert!(classify_gateway_timeout(429, NGROK_3004_BODY, slow).is_none());
    // The typed error names the status and the marker, not the HTML page.
    let msg = classify_gateway_timeout(503, NGROK_3004_BODY, slow)
        .unwrap()
        .to_string();
    assert!(
        msg.contains("503") && msg.contains("ERR_NGROK_3004"),
        "{msg}"
    );
    assert!(!msg.contains("<html"), "{msg}");
}

#[test]
fn apply_side_call_bounds_lowers_pinned_effort_and_clamps_budget() {
    use super::client::apply_side_call_bounds;
    let mut body = serde_json::json!({
        "max_tokens": 65536,
        "chat_template_kwargs": {"enable_thinking": true, "reasoning_effort": "xhigh"},
        "reasoning": {"effort": "high", "max_tokens": 32000},
        "reasoning_effort": "medium",
        "thinking": {"type": "enabled", "budget_tokens": 20000},
    });
    apply_side_call_bounds(&mut body, 8192);
    assert_eq!(body["max_tokens"], 8192);
    assert_eq!(body["chat_template_kwargs"]["reasoning_effort"], "low");
    assert_eq!(body["chat_template_kwargs"]["enable_thinking"], true);
    assert_eq!(body["reasoning"]["effort"], "low");
    assert_eq!(body["reasoning"]["max_tokens"], 4096);
    assert_eq!(body["reasoning_effort"], "low");
    assert_eq!(body["thinking"]["budget_tokens"], 4096);

    // Keys the session never set are not invented; a smaller session
    // budget is kept.
    let mut plain = serde_json::json!({"max_tokens": 2048});
    apply_side_call_bounds(&mut plain, 8192);
    assert_eq!(plain, serde_json::json!({"max_tokens": 2048}));
}

#[tokio::test]
async fn side_chat_is_streamed_and_bounded_on_the_wire() {
    use crate::testing::mock_api::MockLlmServer;
    let server = MockLlmServer::builder()
        .with_response("AUDIT: ALL ADDRESSED")
        .build()
        .await;
    let mut extra = serde_json::Map::new();
    extra.insert(
        "chat_template_kwargs".into(),
        serde_json::json!({"enable_thinking": true, "reasoning_effort": "xhigh"}),
    );
    let config = crate::config::Config {
        endpoint: format!("{}/v1", server.url()),
        max_tokens: 65536,
        extra_body: Some(extra),
        ..Default::default()
    };
    let client = ApiClient::new(&config).unwrap();
    let resp = client
        .side_chat(
            vec![Message::user("audit this")],
            client::SideCall::new("requirements_audit").max_tokens(8192),
        )
        .await
        .expect("side call should succeed");
    assert_eq!(
        resp.choices[0].message.content.text(),
        "AUDIT: ALL ADDRESSED"
    );
    let bodies = server.captured_request_bodies().await;
    assert_eq!(bodies.len(), 1);
    let sent: serde_json::Value = serde_json::from_str(&bodies[0]).unwrap();
    assert_eq!(sent["stream"], true, "side calls must stream: {sent}");
    assert_eq!(sent["max_tokens"], 8192, "{sent}");
    assert_eq!(sent["chat_template_kwargs"]["reasoning_effort"], "low");
    assert!(sent.get("tools").is_none());
    server.stop().await;
}

#[tokio::test]
async fn side_chat_single_attempt_sends_once_on_retryable_failure() {
    use crate::testing::mock_api::MockLlmServer;

    async fn assert_one_request(body: &str) {
        let server = MockLlmServer::builder()
            .with_error(503, body)
            .with_response("must not be reached")
            .build()
            .await;
        let config = crate::config::Config {
            endpoint: format!("{}/v1", server.url()),
            ..Default::default()
        };
        let client = ApiClient::new(&config)
            .unwrap()
            .with_retry_config(fast_retry_config(3));

        client
            .side_chat(
                vec![Message::user("audit this")],
                client::SideCall::new("artifact_primitive").single_attempt(),
            )
            .await
            .expect_err("the first 503 must be returned without a retry");

        assert_eq!(
            server.captured_request_bodies().await.len(),
            1,
            "single_attempt must permit exactly one physical request for {body}"
        );
        server.stop().await;
    }

    // Exercise both retry layers: the ordinary transport retry policy and the
    // side-call wrapper's special reduced-budget gateway retry.
    assert_one_request("Service Unavailable").await;
    assert_one_request(NGROK_3004_BODY).await;
}

/// `reqwest::Client` does not expose its retry policy. `single_physical_request`
/// verifies that every `ApiClient` (both ordinary and artifact-harness) disables
/// reqwest's internal HTTP/2 protocol-nack / `GOAWAY NO_ERROR` retries via
/// `.retry(reqwest::retry::never())` so non-idempotent POSTs are never replayed.
#[test]
fn artifact_harness_selects_single_physical_request() {
    let remote = crate::config::Config {
        endpoint: "https://example.test/v1".to_string(),
        ..Default::default()
    };
    let local = crate::config::Config {
        endpoint: "http://127.0.0.1:9/v1".to_string(),
        ..Default::default()
    };

    let ordinary_remote = ApiClient::new(&remote).unwrap();
    let ordinary_local = ApiClient::new(&local).unwrap();
    assert!(
        ordinary_remote.single_physical_request,
        "ordinary remote clients must disable reqwest protocol-nack POST replay"
    );
    assert!(
        ordinary_local.single_physical_request,
        "ordinary local clients must disable reqwest protocol-nack POST replay"
    );

    let harness_local = ApiClient::new_for_artifact_harness(&local).unwrap();
    let harness_remote = ApiClient::new_for_artifact_harness(&remote).unwrap();
    assert!(
        harness_local.single_physical_request,
        "the harness client must also select reqwest::retry::never()"
    );
    assert!(harness_remote.single_physical_request);

    assert!(
        ordinary_remote
            .rebuild(&remote)
            .unwrap()
            .single_physical_request
    );
    assert!(
        harness_local
            .rebuild(&local)
            .unwrap()
            .single_physical_request
    );
}

#[tokio::test]
async fn artifact_client_drops_general_extra_body_authority() {
    use crate::testing::mock_api::MockLlmServer;

    let server = MockLlmServer::builder()
        .with_response("checked")
        .build()
        .await;
    let mut config = crate::config::Config {
        endpoint: format!("{}/v1", server.url()),
        ..Default::default()
    };
    config.extra_body = serde_json::json!({
        "best_of": 64,
        "use_beam_search": true,
        "guided_json": {"type": "object", "padding": "x".repeat(100_000)},
        "provider": {"order": ["untrusted-upstream"]},
        "chat_template_kwargs": {"enable_thinking": true}
    })
    .as_object()
    .cloned();

    let client = ApiClient::new_for_artifact_harness(&config).unwrap();
    client
        .side_chat(
            vec![Message::user("bounded artifact")],
            client::SideCall::new("artifact_primitive")
                .max_tokens(32)
                .single_attempt()
                .thinking_off(),
        )
        .await
        .unwrap();

    let bodies = server.captured_request_bodies().await;
    server.stop().await;
    assert_eq!(bodies.len(), 1);
    let body: serde_json::Value = serde_json::from_str(&bodies[0]).unwrap();
    for key in ["best_of", "use_beam_search", "guided_json", "provider"] {
        assert!(body.get(key).is_none(), "artifact request retained {key}");
    }
    assert_ne!(
        body.pointer("/chat_template_kwargs/enable_thinking"),
        Some(&serde_json::Value::Bool(true)),
        "artifact request re-enabled hidden thinking"
    );
}

/// A review shard's retry must switch thinking off in the request where the
/// endpoint takes the switch (a workload table sets `enable_thinking`), and
/// never send the key to an endpoint that is not known to take it.
#[tokio::test]
async fn side_chat_thinking_off_is_sent_only_where_the_endpoint_takes_it() {
    use crate::testing::mock_api::MockLlmServer;
    async fn sent_body(
        workloads: crate::config::WorkloadQuotas,
        spec: client::SideCall,
    ) -> serde_json::Value {
        let server = MockLlmServer::builder().with_response("{}").build().await;
        let config = crate::config::Config {
            endpoint: format!("{}/v1", server.url()),
            workloads,
            ..Default::default()
        };
        let client = ApiClient::new(&config).unwrap();
        client
            .side_chat(vec![Message::user("read this shard")], spec)
            .await
            .expect("side call should succeed");
        let bodies = server.captured_request_bodies().await;
        server.stop().await;
        serde_json::from_str(&bodies[0]).unwrap()
    }
    let mut table = crate::config::WorkloadQuotas::default();
    table
        .get_mut(crate::config::TurnWorkload::Planning)
        .enable_thinking = Some(false);

    let off = sent_body(table, client::SideCall::new("review_shard").thinking_off()).await;
    assert_eq!(
        off["chat_template_kwargs"]["enable_thinking"], false,
        "{off}"
    );
    // Unknown endpoint: no key it might reject.
    let plain = sent_body(
        crate::config::WorkloadQuotas::default(),
        client::SideCall::new("review_shard").thinking_off(),
    )
    .await;
    assert!(plain.get("chat_template_kwargs").is_none(), "{plain}");
    // A workload toggle set on the same call (the done-check's
    // `thinking_from`) cannot switch a thinking-off retry back on.
    let mut table = crate::config::WorkloadQuotas::default();
    table
        .get_mut(crate::config::TurnWorkload::Synthesis)
        .enable_thinking = Some(true);
    let both = sent_body(
        table,
        client::SideCall::new("review_shard")
            .thinking_from(crate::config::TurnWorkload::Synthesis)
            .thinking_off(),
    )
    .await;
    assert_eq!(
        both["chat_template_kwargs"]["enable_thinking"], false,
        "{both}"
    );
    // An ordinary side call is unchanged.
    let mut table = crate::config::WorkloadQuotas::default();
    table
        .get_mut(crate::config::TurnWorkload::Planning)
        .enable_thinking = Some(false);
    let ordinary = sent_body(table, client::SideCall::new("requirements_audit")).await;
    assert!(ordinary.get("chat_template_kwargs").is_none(), "{ordinary}");
}

#[tokio::test]
async fn side_chat_silent_server_is_cut_at_the_cap_and_typed() {
    use crate::testing::mock_api::MockLlmServer;
    // No response headers for 10 s: the shape a non-streaming xhigh call
    // has behind a gateway. The side call must give up at its 1 s cap.
    let server = MockLlmServer::builder()
        .with_response("late")
        .with_latency(10_000)
        .build()
        .await;
    let config = crate::config::Config {
        endpoint: format!("{}/v1", server.url()),
        ..Default::default()
    };
    let client = ApiClient::new(&config)
        .unwrap()
        .with_retry_config(fast_retry_config(3));
    let started = std::time::Instant::now();
    let err = client
        .side_chat(
            vec![Message::user("audit this")],
            client::SideCall::new("requirements_audit").time_cap_secs(1),
        )
        .await
        .expect_err("a side call over its cap must fail");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "cut must happen at the cap, took {:?}",
        started.elapsed()
    );
    let typed = err
        .chain()
        .find_map(|c| c.downcast_ref::<client::SideCallTimeout>())
        .unwrap_or_else(|| panic!("expected SideCallTimeout, got {err:?}"));
    assert_eq!(typed.purpose, "requirements_audit");
    assert_eq!(typed.limit_secs, 1);
    // Never the run-terminal per-call budget stop.
    assert!(err
        .chain()
        .all(|c| c.downcast_ref::<client::CallTimeBudgetExceeded>().is_none()));
    server.stop().await;
}

#[tokio::test]
async fn side_chat_dripping_stream_is_cut_at_the_cap_and_typed() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    // Headers and one chunk arrive at once, then the body drips forever:
    // bytes keep a gateway alive, so only the side-call cap can stop it.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = vec![0u8; 65536];
        let mut got = Vec::new();
        loop {
            let n = socket.read(&mut buf).await.unwrap_or(0);
            if n == 0 {
                break;
            }
            got.extend_from_slice(&buf[..n]);
            let text = String::from_utf8_lossy(&got).to_lowercase();
            if let Some(end) = text.find("\r\n\r\n") {
                let len: usize = text[..end]
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length:"))
                    .and_then(|v| v.trim().parse().ok())
                    .unwrap_or(0);
                if got.len() >= end + 4 + len {
                    break;
                }
            }
        }
        let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n";
        let _ = socket.write_all(head.as_bytes()).await;
        for _ in 0..40 {
            let chunk = "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"x\"}}]}\n\n";
            if socket.write_all(chunk.as_bytes()).await.is_err() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    });
    let config = crate::config::Config {
        endpoint: format!("http://{addr}/v1"),
        ..Default::default()
    };
    let client = ApiClient::new(&config)
        .unwrap()
        .with_retry_config(fast_retry_config(3));
    let started = std::time::Instant::now();
    let err = client
        .side_chat(
            vec![Message::user("summarize")],
            client::SideCall::new("auto_compact_summary").time_cap_secs(1),
        )
        .await
        .expect_err("a dripping side call must be cut at its cap");
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(
        err.chain()
            .any(|c| c.downcast_ref::<client::SideCallTimeout>().is_some()),
        "expected SideCallTimeout, got {err:?}"
    );
    server.abort();
}

#[tokio::test]
async fn side_chat_response_byte_limit_rejects_oversized_unterminated_sse() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let n = socket.read(&mut buf).await.unwrap_or(0);
            if n == 0 {
                break;
            }
            request.extend_from_slice(&buf[..n]);
            let text = String::from_utf8_lossy(&request).to_lowercase();
            if let Some(header_end) = text.find("\r\n\r\n") {
                let content_length: usize = text[..header_end]
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length:"))
                    .and_then(|value| value.trim().parse().ok())
                    .unwrap_or(0);
                if request.len() >= header_end + 4 + content_length {
                    break;
                }
            }
        }

        // Deliberately omit the SSE event terminator. Without a byte limit,
        // a provider can grow this parser buffer for the life of the stream.
        let body = format!("data: {}", "x".repeat(512));
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        socket.write_all(head.as_bytes()).await.unwrap();
        socket.write_all(body.as_bytes()).await.unwrap();
    });
    let config = crate::config::Config {
        endpoint: format!("http://{addr}/v1"),
        ..Default::default()
    };
    let client = ApiClient::new(&config).unwrap();

    let err = client
        .side_chat(
            vec![Message::user("read this")],
            client::SideCall::new("artifact_primitive")
                .single_attempt()
                .response_byte_limit(64),
        )
        .await
        .expect_err("an oversized unterminated SSE event must be rejected");
    let parse_message = err.chain().find_map(|cause| {
        if let crate::errors::ApiError::Parse(message) =
            cause.downcast_ref::<crate::errors::ApiError>()?
        {
            Some(message.as_str())
        } else {
            None
        }
    });
    assert_eq!(
        parse_message,
        Some("provider stream exceeded the 64-byte response limit"),
        "expected a typed byte-limit failure, got {err:?}"
    );
    server.await.unwrap();
}

#[tokio::test]
async fn side_chat_ngrok_503_is_retried_once_at_exact_caller_budget_then_typed() {
    use crate::testing::mock_api::MockLlmServer;
    let server = MockLlmServer::builder()
        .with_error(503, NGROK_3004_BODY)
        .with_error(503, NGROK_3004_BODY)
        .with_error(503, NGROK_3004_BODY)
        .with_error(503, NGROK_3004_BODY)
        .build()
        .await;
    let config = crate::config::Config {
        endpoint: format!("{}/v1", server.url()),
        max_tokens: 65536,
        ..Default::default()
    };
    let client = ApiClient::new(&config)
        .unwrap()
        .with_retry_config(fast_retry_config(3));
    let err = client
        .side_chat(
            vec![Message::user("audit this")],
            client::SideCall::new("requirements_audit").max_tokens(8192),
        )
        .await
        .expect_err("two gateway timeouts must fail the side call");
    assert!(is_gateway_timeout(&err), "expected GatewayTimeout: {err:?}");
    let bodies = server.captured_request_bodies().await;
    assert_eq!(
        bodies.len(),
        2,
        "one attempt plus ONE retry, not max_retries identical re-sends"
    );
    let first: serde_json::Value = serde_json::from_str(&bodies[0]).unwrap();
    let second: serde_json::Value = serde_json::from_str(&bodies[1]).unwrap();
    assert_eq!(first["max_tokens"], 8192);
    // Rule 2 update (Slice 7 Issue 4): gateway-timeout retry must preserve the
    // caller's configured SideCall max_tokens instead of silently halving it.
    assert_eq!(
        second["max_tokens"], 8192,
        "the retry must preserve the caller's exact max_tokens budget"
    );
    server.stop().await;
}

#[tokio::test]
async fn non_streaming_ngrok_503_is_not_retried_identically() {
    use crate::testing::mock_api::MockLlmServer;
    let server = MockLlmServer::builder()
        .with_error(503, NGROK_3004_BODY)
        .with_error(503, NGROK_3004_BODY)
        .with_error(503, NGROK_3004_BODY)
        .with_error(503, NGROK_3004_BODY)
        .build()
        .await;
    let config = crate::config::Config {
        endpoint: format!("{}/v1", server.url()),
        ..Default::default()
    };
    let client = ApiClient::new(&config)
        .unwrap()
        .with_retry_config(fast_retry_config(3));
    let err = client
        .chat(vec![Message::user("hi")], None, ThinkingMode::Disabled)
        .await
        .expect_err("gateway timeouts must surface typed");
    assert!(is_gateway_timeout(&err), "expected GatewayTimeout: {err:?}");
    // Previously 4 identical requests (1 + max_retries=3); a fast ngrok cut
    // now gets at most one retry.
    assert_eq!(server.captured_request_bodies().await.len(), 2);
    server.stop().await;
}

#[tokio::test]
async fn streaming_ngrok_503_is_not_retried_identically() {
    use crate::testing::mock_api::MockLlmServer;
    let server = MockLlmServer::builder()
        .with_error(503, NGROK_3004_BODY)
        .with_error(503, NGROK_3004_BODY)
        .with_error(503, NGROK_3004_BODY)
        .with_error(503, NGROK_3004_BODY)
        .build()
        .await;
    let config = crate::config::Config {
        endpoint: format!("{}/v1", server.url()),
        ..Default::default()
    };
    let client = ApiClient::new(&config)
        .unwrap()
        .with_retry_config(fast_retry_config(3));
    let err = client
        .chat_stream(vec![Message::user("hi")], None, ThinkingMode::Disabled)
        .await
        .expect_err("gateway timeouts must surface typed");
    assert!(is_gateway_timeout(&err), "expected GatewayTimeout: {err:?}");
    assert_eq!(server.captured_request_bodies().await.len(), 2);
    server.stop().await;
}

#[tokio::test]
async fn fast_plain_503_keeps_the_ordinary_retry_policy() {
    use crate::testing::mock_api::MockLlmServer;
    // Not a gateway cut: a fast 503 without a proxy-timeout marker is still
    // retried up to max_retries (the main streamed path recovered from one).
    let server = MockLlmServer::builder()
        .with_error(503, "Service Unavailable")
        .with_error(503, "Service Unavailable")
        .with_response("ok")
        .build()
        .await;
    let config = crate::config::Config {
        endpoint: format!("{}/v1", server.url()),
        ..Default::default()
    };
    let client = ApiClient::new(&config)
        .unwrap()
        .with_retry_config(fast_retry_config(3));
    let resp = client
        .chat(vec![Message::user("hi")], None, ThinkingMode::Disabled)
        .await
        .expect("fast plain 503s are transient");
    assert_eq!(resp.choices[0].message.content.text(), "ok");
    assert_eq!(server.captured_request_bodies().await.len(), 3);
    server.stop().await;
}

// ── Reasoning-budget recovery: client-side visibility and step-down body ──

#[tokio::test]
async fn test_chat_internal_reasoning_retry_is_visible_and_named_on_failure() {
    use std::sync::{Arc, Mutex};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let bodies = Arc::new(Mutex::new(Vec::<String>::new()));
    let server = reasoning_mock_server!(listener, bodies.clone(), [EXHAUSTED_BODY, EXHAUSTED_BODY]);

    let config = crate::config::Config {
        endpoint: format!("http://127.0.0.1:{}/v1", addr.port()),
        ..Default::default()
    };
    let mut client = ApiClient::new(&config).unwrap();
    let recorder = crate::agent::progress::RecordingProgressEmitter::new();
    client.with_progress_emitter(Arc::new(recorder.clone()));

    let err = client
        .chat(vec![Message::user("q")], None, ThinkingMode::Enabled)
        .await
        .expect_err("double exhaustion must fail");
    let (_, retry) = crate::errors::reasoning_budget_exhaustion(&err).expect("typed");
    assert!(
        retry
            .as_deref()
            .is_some_and(|n| n.contains("retried once with reasoning_effort=low")),
        "{retry:?}"
    );
    assert!(err.to_string().contains("retried once"), "{err}");
    let retry_events = recorder
        .snapshot()
        .into_iter()
        .filter(|e| {
            matches!(e, crate::agent::progress::ProgressEvent::TurnDecision { decision, .. }
                if decision == "reasoning_budget_retry")
        })
        .count();
    assert_eq!(retry_events, 1, "the internal retry must be announced");
    let _ = server.await;
}

#[tokio::test]
async fn test_step_down_request_is_not_retried_again_by_the_client() {
    use std::sync::{Arc, Mutex};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let bodies = Arc::new(Mutex::new(Vec::<String>::new()));
    let server = reasoning_mock_server!(listener, bodies.clone(), [EXHAUSTED_BODY]);

    // Unpinned config: an `Enabled` request would get the client's own
    // retry. A `StepDown` request IS the agent's retry — no second one.
    let config = crate::config::Config {
        endpoint: format!("http://127.0.0.1:{}/v1", addr.port()),
        ..Default::default()
    };
    let client = ApiClient::new(&config).unwrap();
    let err = client
        .chat(vec![Message::user("q")], None, ThinkingMode::StepDown(None))
        .await
        .expect_err("exhausted step-down request fails typed");
    assert!(matches!(
        crate::errors::reasoning_budget_exhaustion(&err),
        Some((_, None))
    ));
    let sent = bodies.lock().unwrap().clone();
    assert_eq!(sent.len(), 1, "no client retry on top of the agent's");
    assert!(
        sent[0].contains("\"reasoning_effort\":\"low\""),
        "unpinned step-down adds reasoning_effort=low: {}",
        sent[0]
    );
    let _ = server.await;
}

#[test]
fn test_apply_reasoning_step_down_ladder_and_placements() {
    use crate::api::client::{apply_reasoning_step_down, ReasoningStepDown};
    let lowered = |from: &str, to: &str| {
        Some(ReasoningStepDown::Lowered {
            from: from.into(),
            to: to.into(),
        })
    };

    // chat_template_kwargs pin, non-Qwen: xhigh -> high. max_tokens untouched.
    let mut body = serde_json::json!({
        "model": "glm", "max_tokens": 4096,
        "chat_template_kwargs": {"reasoning_effort": "xhigh", "enable_thinking": true}
    });
    assert_eq!(
        apply_reasoning_step_down(&mut body, "glm"),
        lowered("xhigh", "high")
    );
    assert_eq!(body["chat_template_kwargs"]["reasoning_effort"], "high");
    assert_eq!(body["chat_template_kwargs"]["enable_thinking"], true);
    assert_eq!(body["max_tokens"], 4096);

    // Qwen refuses "high": xhigh -> medium.
    let mut body = serde_json::json!({"chat_template_kwargs": {"reasoning_effort": "xhigh"}});
    assert_eq!(
        apply_reasoning_step_down(&mut body, "qwen3.6-27b"),
        lowered("xhigh", "medium")
    );

    // qwen38's profile measured reasoning_effort as ignored: the step-down
    // switches thinking off at once and leaves the (ineffective) pin alone.
    let mut body = serde_json::json!({
        "chat_template_kwargs": {"reasoning_effort": "xhigh", "enable_thinking": true}
    });
    assert_eq!(
        apply_reasoning_step_down(&mut body, "qwen38-flash-next"),
        Some(ReasoningStepDown::ThinkingDisabled)
    );
    assert_eq!(body["chat_template_kwargs"]["enable_thinking"], false);
    assert_eq!(body["chat_template_kwargs"]["reasoning_effort"], "xhigh");
    assert_eq!(
        apply_reasoning_step_down(&mut body, "qwen38-flash-next"),
        None
    );

    // Every placement is lowered: top-level, kwargs, OpenRouter reasoning.effort.
    let mut body = serde_json::json!({
        "reasoning_effort": "medium",
        "reasoning": {"effort": "high"}
    });
    assert_eq!(
        apply_reasoning_step_down(&mut body, "m"),
        lowered("medium", "low")
    );
    assert_eq!(body["reasoning_effort"], "low");
    assert_eq!(body["reasoning"]["effort"], "medium");

    // Already at low with a thinking toggle available: disable thinking.
    let mut body = serde_json::json!({"chat_template_kwargs": {"reasoning_effort": "low"}});
    assert_eq!(
        apply_reasoning_step_down(&mut body, "m"),
        Some(ReasoningStepDown::ThinkingDisabled)
    );
    assert_eq!(body["chat_template_kwargs"]["enable_thinking"], false);

    // Nothing pinned: add reasoning_effort=low (the client's own recovery shape).
    let mut body = serde_json::json!({"model": "m"});
    assert_eq!(
        apply_reasoning_step_down(&mut body, "m"),
        lowered("provider default", "low")
    );
    assert_eq!(body["reasoning_effort"], "low");

    // Pinned at low, no toggle: nothing left — no retry.
    let mut body = serde_json::json!({"reasoning_effort": "low"});
    assert_eq!(apply_reasoning_step_down(&mut body, "m"), None);
    // Thinking already disabled: nothing left.
    let mut body = serde_json::json!({"chat_template_kwargs": {"enable_thinking": false}});
    assert_eq!(apply_reasoning_step_down(&mut body, "m"), None);
}

#[test]
fn compacted_history_shape_is_role_alternating_at_send() {
    // Recurring external-review claim: micro_compact / auto_compact
    // (compression.rs) push the task anchor and then the summary as two user
    // messages, followed by recent turns that can also start with a user
    // message, "without coalescing", so strict alternating providers
    // (Anthropic) would 400. Coalescing happens at SEND time on every path:
    // this pins that the exact compacted shape leaves here alternating.
    let mut msgs = vec![
        Message::system("sys".to_string()),
        Message::user("[TASK ANCHOR] review the parser".to_string()),
        Message::user("[CONTEXT SUMMARY] read tool_parser.rs 1-200".to_string()),
        Message::user("continue with section 2".to_string()),
        Message::assistant("reading section 2".to_string()),
        Message::user("section 2 notes".to_string()),
        Message::user("[SYSTEM] budget note".to_string()),
    ];
    canonicalize_message_order(&mut msgs);
    assert_eq!(msgs[0].role, "system");
    for pair in msgs[1..].windows(2) {
        assert_ne!(
            pair[0].role,
            pair[1].role,
            "adjacent same-role messages reach the provider: {:?}",
            msgs.iter().map(|m| m.role.as_str()).collect::<Vec<_>>()
        );
    }
    // Nothing is lost by the merge.
    let all: String = msgs.iter().map(|m| m.content.text()).collect();
    for needle in [
        "TASK ANCHOR",
        "CONTEXT SUMMARY",
        "section 2 notes",
        "budget note",
    ] {
        assert!(all.contains(needle), "{needle} dropped");
    }
}

/// Request body of one mock-server capture (headers stripped).
fn captured_json_body(raw: &str) -> serde_json::Value {
    let body = raw.split("\r\n\r\n").nth(1).expect("HTTP body");
    serde_json::from_str(body).expect("JSON request body")
}

#[tokio::test]
async fn test_workload_quota_sets_thinking_and_max_tokens_per_turn() {
    use crate::config::{TurnWorkload, WorkloadQuota, WorkloadQuotas};
    use std::sync::{Arc, Mutex};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let bodies = Arc::new(Mutex::new(Vec::<String>::new()));
    let ok_body = r#"{"id":"c-ok","object":"chat.completion","created":123,"model":"test","choices":[{"index":0,"message":{"role":"assistant","content":"ok"},"finish_reason":"stop"}],"usage":{"prompt_tokens":5,"completion_tokens":1,"total_tokens":6}}"#;
    let server = reasoning_mock_server!(listener, bodies.clone(), [ok_body, ok_body, ok_body]);

    let mut extra = serde_json::Map::new();
    extra.insert(
        "chat_template_kwargs".into(),
        serde_json::json!({"enable_thinking": true, "preserve_thinking": false}),
    );
    let config = crate::config::Config {
        endpoint: format!("http://127.0.0.1:{}/v1", addr.port()),
        max_tokens: 4096,
        extra_body: Some(extra),
        workloads: WorkloadQuotas {
            mechanical: WorkloadQuota {
                enable_thinking: Some(false),
                max_tokens: Some(1000),
            },
            ..Default::default()
        },
        ..Default::default()
    };
    let client = ApiClient::new(&config).unwrap();
    for mode in [
        ThinkingMode::Workload(TurnWorkload::Mechanical),
        ThinkingMode::Workload(TurnWorkload::Synthesis),
        ThinkingMode::Enabled,
    ] {
        client
            .chat(vec![Message::user("q")], None, mode)
            .await
            .expect("mock answers");
    }
    let sent: Vec<serde_json::Value> = bodies
        .lock()
        .unwrap()
        .iter()
        .map(|b| captured_json_body(b))
        .collect();
    // Mechanical: its quota wins for this turn only; other kwargs kept.
    assert_eq!(sent[0]["chat_template_kwargs"]["enable_thinking"], false);
    assert_eq!(sent[0]["chat_template_kwargs"]["preserve_thinking"], false);
    assert_eq!(sent[0]["max_tokens"], 1000);
    // Synthesis has no quota: the session request, unchanged.
    assert_eq!(sent[1]["chat_template_kwargs"]["enable_thinking"], true);
    assert_eq!(sent[1]["max_tokens"], 4096);
    // A non-workload call never picks up a quota.
    assert_eq!(sent[2]["chat_template_kwargs"]["enable_thinking"], true);
    assert_eq!(sent[2]["max_tokens"], 4096);
    let _ = server.await;
}

/// Review 2026-09-27: the reasoning step-down retry fell back to the config
/// default max_tokens, overriding the turn's workload cap (synthesis
/// 16,384 / planning 12,288 under a 24,576 default).
#[tokio::test]
async fn test_step_down_retry_keeps_the_turn_workload_cap() {
    use crate::config::{TurnWorkload, WorkloadQuota, WorkloadQuotas};
    use std::sync::{Arc, Mutex};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let bodies = Arc::new(Mutex::new(Vec::<String>::new()));
    let ok_body = r#"{"id":"c-ok","object":"chat.completion","created":123,"model":"test","choices":[{"index":0,"message":{"role":"assistant","content":"ok"},"finish_reason":"stop"}],"usage":{"prompt_tokens":5,"completion_tokens":1,"total_tokens":6}}"#;
    let server = reasoning_mock_server!(listener, bodies.clone(), [ok_body, ok_body]);
    let config = crate::config::Config {
        endpoint: format!("http://127.0.0.1:{}/v1", addr.port()),
        max_tokens: 24_576,
        workloads: WorkloadQuotas {
            synthesis: WorkloadQuota {
                enable_thinking: Some(true),
                max_tokens: Some(16_384),
            },
            ..Default::default()
        },
        ..Default::default()
    };
    let client = ApiClient::new(&config).unwrap();
    for mode in [
        ThinkingMode::StepDown(Some(TurnWorkload::Synthesis)),
        ThinkingMode::StepDown(None),
    ] {
        client
            .chat(vec![Message::user("q")], None, mode)
            .await
            .expect("mock answers");
    }
    let sent: Vec<serde_json::Value> = bodies
        .lock()
        .unwrap()
        .iter()
        .map(|b| captured_json_body(b))
        .collect();
    assert_eq!(
        sent[0]["max_tokens"], 16_384,
        "the turn's cap, not the default"
    );
    // The step-down's own thinking decision is never re-enabled by the quota.
    assert!(sent[0]
        .get("chat_template_kwargs")
        .and_then(|k| k.get("enable_thinking"))
        .is_none_or(|v| v != true));
    assert_eq!(sent[1]["max_tokens"], 24_576);
    let _ = server.await;
}

#[test]
fn test_set_enable_thinking_creates_or_updates_kwargs() {
    let mut body = serde_json::json!({"model": "m"});
    crate::api::client::set_enable_thinking(&mut body, false);
    assert_eq!(body["chat_template_kwargs"]["enable_thinking"], false);
    let mut body = serde_json::json!({"chat_template_kwargs": {"enable_thinking": false, "x": 1}});
    crate::api::client::set_enable_thinking(&mut body, true);
    assert_eq!(body["chat_template_kwargs"]["enable_thinking"], true);
    assert_eq!(body["chat_template_kwargs"]["x"], 1);
}

#[tokio::test]
async fn test_chat_stream_unreachable_endpoint_includes_diagnostic_and_redacts_query() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let dead_port = listener.local_addr().unwrap().port();
    drop(listener);

    let config = crate::config::Config {
        endpoint: format!("http://127.0.0.1:{dead_port}/v1?api_key=secret-token"),
        retry: crate::config::RetrySettings {
            max_retries: 0,
            base_delay_ms: 1,
            max_delay_ms: 5,
        },
        ..Default::default()
    };
    let client = ApiClient::new(&config).unwrap();
    let err = match client
        .chat_stream(vec![Message::user("hello")], None, ThinkingMode::Disabled)
        .await
    {
        Ok(_) => panic!("closed port must fail streaming request"),
        Err(e) => e,
    };
    let msg = err.to_string();
    assert!(
        msg.contains("is unreachable") && msg.contains("selfware llm-doctor"),
        "streaming connect error must include actionable unreachable hint: {msg}"
    );
    assert!(
        !msg.contains("secret-token"),
        "streaming connect error must redact query credentials: {msg}"
    );
    #[cfg(feature = "resilience")]
    assert_eq!(
        crate::self_healing::recovery_tree::classify(&msg),
        crate::self_healing::FailureKind::LlmUnreachable,
        "streaming connect error must classify as LlmUnreachable"
    );
}

#[test]
fn test_build_chat_body_openrouter_host_check_rejects_substring_spoof() {
    let spoof_cfg = crate::config::Config {
        endpoint: "http://127.0.0.1:8000/openrouter.ai/v1".to_string(),
        ..Default::default()
    };
    let spoof_client = ApiClient::new(&spoof_cfg).unwrap();
    let spoof_body = spoof_client
        .build_chat_body(
            vec![Message::user("hi")],
            None,
            ThinkingMode::Disabled,
            false,
        )
        .unwrap();
    assert!(
        spoof_body.get("usage").is_none(),
        "non-OpenRouter host with openrouter.ai in path must not receive usage.include"
    );

    let real_cfg = crate::config::Config {
        endpoint: "https://openrouter.ai/api/v1".to_string(),
        ..Default::default()
    };
    let real_client = ApiClient::new(&real_cfg).unwrap();
    let real_body = real_client
        .build_chat_body(
            vec![Message::user("hi")],
            None,
            ThinkingMode::Disabled,
            false,
        )
        .unwrap();
    assert_eq!(
        real_body["usage"],
        serde_json::json!({ "include": true }),
        "real openrouter.ai host must receive usage.include"
    );
}

#[test]
fn test_detect_backend_returns_unknown_on_http_error_body() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            use std::io::{Read, Write};
            let mut buf = [0u8; 512];
            let _ = stream.read(&mut buf);
            let body = "500 Internal Server Error from vllm gateway";
            let resp = format!(
                "HTTP/1.1 500 Internal Server Error\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });

    let detected =
        crate::api::client::detect_backend(&format!("http://127.0.0.1:{}/v1", addr.port()))
            .unwrap();
    let _ = handle.join();
    assert_eq!(
        detected, "unknown",
        "non-2xx error body must not be misidentified as a backend"
    );
}

#[tokio::test]
async fn test_completion_network_error_redacts_query_api_key_and_userinfo() {
    let closed_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let closed_port = closed_listener.local_addr().unwrap().port();
    drop(closed_listener);

    let cfg = crate::config::Config {
        endpoint: format!("http://127.0.0.1:{closed_port}/v1?api_key=query_secret_token_7788"),
        ..Default::default()
    };
    let client = ApiClient::new(&cfg)
        .unwrap()
        .with_retry_config(fast_retry_config(0));

    let err = client
        .completion("fn main() {", Some(8), None)
        .await
        .expect_err("completion against closed port must fail");
    let msg = format!("{err:#}");
    assert!(
        !msg.contains("query_secret_token_7788"),
        "completion error leaked query-string secret: {msg}"
    );
}

#[tokio::test]
async fn test_completion_and_streaming_honor_narrowed_retryable_status_codes() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let hits = std::sync::Arc::new(AtomicUsize::new(0));
    let hits_bg = std::sync::Arc::clone(&hits);
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            hits_bg.fetch_add(1, Ordering::SeqCst);
            let mut buf = [0u8; 2048];
            let _ = stream.read(&mut buf).await;
            let body = r#"{"error":{"message":"service overloaded"}}"#;
            let resp = format!(
                "HTTP/1.1 503 Service Unavailable\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(resp.as_bytes()).await;
        }
    });

    let cfg = crate::config::Config {
        endpoint: format!("http://{addr}/v1"),
        ..Default::default()
    };
    let client = ApiClient::new(&cfg)
        .unwrap()
        .with_retry_config(RetryConfig {
            max_retries: 3,
            initial_delay_ms: 5,
            max_delay_ms: 10,
            retryable_status_codes: vec![429], // 503 excluded by operator!
        });

    assert!(client.completion("let x =", Some(8), None).await.is_err());
    assert_eq!(
        hits.load(Ordering::SeqCst),
        1,
        "completion must not retry 503 when excluded from retryable_status_codes"
    );

    let stream_res = client
        .chat_stream(vec![Message::user("hi")], None, ThinkingMode::Disabled)
        .await;
    assert!(stream_res.is_err());
    assert_eq!(
        hits.load(Ordering::SeqCst),
        2,
        "chat_stream must not retry 503 when excluded from retryable_status_codes"
    );
}

#[tokio::test]
async fn test_side_chat_aborts_promptly_on_process_shutdown() {
    use tokio::net::TcpListener;

    // Isolate the process-global `request_shutdown()` latch in a dedicated
    // single-test child process so parallel `api::tests::test_streaming_*`
    // threads never observe `is_shutdown_requested() == true`.
    if std::env::var_os("SELFWARE_SIDE_CHAT_SHUTDOWN_CHILD").is_none() {
        let exe = std::env::current_exe().expect("test binary path");
        let mut child_cmd = tokio::process::Command::new(exe);
        crate::safety::process_env::sanitize_command_env(&mut child_cmd);
        let output = child_cmd
            .args([
                "--exact",
                "api::tests::test_side_chat_aborts_promptly_on_process_shutdown",
                "--nocapture",
            ])
            .env("SELFWARE_SIDE_CHAT_SHUTDOWN_CHILD", "1")
            .output()
            .await
            .expect("spawn child test");
        assert!(
            output.status.success(),
            "child shutdown test failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    crate::reset_shutdown_for_test();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let _hold_conn = tokio::spawn(async move {
        if let Ok((_stream, _)) = listener.accept().await {
            tokio::time::sleep(Duration::from_secs(30)).await;
        }
    });

    let cfg = crate::config::Config {
        endpoint: format!("http://{addr}/v1"),
        ..Default::default()
    };
    let client = ApiClient::new(&cfg).unwrap();

    tokio::spawn(async {
        tokio::time::sleep(Duration::from_millis(80)).await;
        crate::request_shutdown();
    });

    let started = std::time::Instant::now();
    let err = client
        .side_chat(
            vec![Message::user("stalled side call")],
            client::SideCall::new("shutdown_probe")
                .time_cap_secs(30)
                .single_attempt(),
        )
        .await
        .expect_err("side_chat must abort when shutdown is requested");
    crate::reset_shutdown_for_test();

    assert!(
        started.elapsed() < Duration::from_secs(3),
        "side_chat took too long to abort on shutdown: {:?}",
        started.elapsed()
    );
    assert!(
        matches!(
            crate::errors::as_api_error(err.as_ref()),
            Some(crate::errors::ApiError::ShutdownRequested(_))
        ),
        "expected ApiError::ShutdownRequested, got: {err:#}"
    );
}

#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "raw TCP test unreliable on Windows CI"
)]
async fn test_body_read_error_redacts_query_api_key() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        if let Ok((mut socket, _)) = listener.accept().await {
            let mut buf = vec![0u8; 16384];
            let _ = socket.read(&mut buf).await;
            let _ = socket
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 500\r\n\r\n{\"partial\":",
                )
                .await;
            let _ = socket.shutdown().await;
        }
    });

    let secret = "super-secret-body-token-9911";
    let mut cfg = crate::config::Config {
        endpoint: format!("http://{addr}/v1?api_key={secret}"),
        ..Default::default()
    };
    cfg.retry.max_retries = 0;
    let client = ApiClient::new(&cfg).unwrap();

    let err = client
        .chat(vec![Message::user("hi")], None, ThinkingMode::Disabled)
        .await
        .expect_err("truncated body must error");
    let rendered = format!("{err:#}");
    assert!(
        !rendered.contains(secret),
        "body read error leaked query api_key: {rendered}"
    );
    assert!(
        matches!(
            crate::errors::as_api_error(err.as_ref()),
            Some(crate::errors::ApiError::Network(_))
        ),
        "expected sanitized ApiError::Network, got: {rendered}"
    );
    let _ = server.await;
}

#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "raw TCP test unreliable on Windows CI"
)]
async fn test_stream_chunk_error_redacts_query_api_key() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        if let Ok((mut socket, _)) = listener.accept().await {
            let mut buf = vec![0u8; 16384];
            let _ = socket.read(&mut buf).await;
            let _ = socket
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\nZZZ_INVALID_CHUNK\r\n",
                )
                .await;
            let _ = socket.shutdown().await;
        }
    });

    let secret = "super-secret-stream-token-8822";
    let mut cfg = crate::config::Config {
        endpoint: format!("http://{addr}/v1?api_key={secret}"),
        ..Default::default()
    };
    cfg.retry.max_retries = 0;
    let client = ApiClient::new(&cfg).unwrap();

    let stream = client
        .chat_stream(vec![Message::user("hi")], None, ThinkingMode::Disabled)
        .await
        .expect("stream headers should succeed before malformed chunk");
    let err = stream
        .collect()
        .await
        .expect_err("malformed chunked stream must yield an error");
    let rendered = format!("{err:#}");
    assert!(
        !rendered.contains(secret),
        "stream error leaked query api_key: {rendered}"
    );
    let _ = server.await;
}

#[test]
fn test_detect_backend_rejects_userinfo_and_strips_query() {
    let err = client::detect_backend("http://user:pass@127.0.0.1:1/v1")
        .expect_err("detect_backend must reject embedded userinfo");
    assert!(
        err.to_string().to_lowercase().contains("userinfo"),
        "expected userinfo error, got: {err}"
    );
}

#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable on Windows CI"
)]
async fn test_chat_with_profile_allows_local_http_when_base_endpoint_is_https() {
    use crate::testing::mock_api::MockLlmServer;

    let server = MockLlmServer::builder()
        .with_response("local profile ok")
        .build()
        .await;
    let config = crate::config::Config {
        endpoint: "https://api.example.com/v1".to_string(),
        ..Default::default()
    };
    let client = ApiClient::new(&config).expect("https client builds");
    let profile = crate::config::ModelProfile {
        endpoint: format!("{}/v1", server.url()),
        model: "local-profile".to_string(),
        api_key: None,
        max_tokens: 1024,
        temperature: 0.2,
        modalities: vec!["text".to_string()],
        context_length: 32768,
        extra_body: None,
        native_function_calling: None,
        max_retries: None,
        response_timeout_floor_secs: None,
    };

    let resp = client
        .chat_with_profile(
            vec![Message::user("ping")],
            None,
            ThinkingMode::Disabled,
            &profile,
        )
        .await
        .expect("https base client must still reach local http profile");
    assert!(resp.choices[0]
        .message
        .content
        .text()
        .contains("local profile ok"));
    server.stop().await;
}

#[test]
fn test_is_anthropic_endpoint_or_model_classification() {
    assert!(is_anthropic_endpoint_or_model(
        "https://api.anthropic.com/v1",
        "custom-model"
    ));
    assert!(is_anthropic_endpoint_or_model(
        "https://openrouter.ai/api/v1",
        "anthropic/claude-3.7-sonnet"
    ));
    assert!(is_anthropic_endpoint_or_model(
        "http://127.0.0.1:8080/v1",
        "claude-sonnet-4"
    ));
    assert!(!is_anthropic_endpoint_or_model(
        "http://127.0.0.1:8080/v1",
        "qwen3-32b"
    ));
    assert!(!is_anthropic_endpoint_or_model(
        "https://api.openai.com/v1",
        "gpt-4o"
    ));
    // Substring spoof must not match Anthropic host
    assert!(!is_anthropic_endpoint_or_model(
        "https://evil-anthropic.com.attacker.invalid/v1",
        "qwen3-32b"
    ));
}

#[tokio::test]
async fn test_api_client_preserves_trailing_assistant_on_local_endpoint_and_latches_on_prefill_400()
{
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};

    async fn read_http_json(socket: &mut TcpStream) -> serde_json::Value {
        let mut buf = Vec::with_capacity(4096);
        let mut tmp = [0u8; 4096];
        let header_end = loop {
            let n = socket.read(&mut tmp).await.unwrap();
            assert!(n > 0, "unexpected EOF reading HTTP request");
            buf.extend_from_slice(&tmp[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos;
            }
        };
        let headers = String::from_utf8_lossy(&buf[..header_end]).to_ascii_lowercase();
        let content_length = headers
            .lines()
            .find_map(|line| line.strip_prefix("content-length:"))
            .and_then(|v| v.trim().parse::<usize>().ok())
            .unwrap_or(0);
        let body_start = header_end + 4;
        while buf.len() < body_start + content_length {
            let n = socket.read(&mut tmp).await.unwrap();
            assert!(n > 0, "unexpected EOF reading HTTP body");
            buf.extend_from_slice(&tmp[..n]);
        }
        serde_json::from_slice(&buf[body_start..body_start + content_length]).unwrap()
    }

    // 1. Local non-Anthropic endpoint preserves trailing assistant message without mutating it.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let body = read_http_json(&mut socket).await;
        let msgs = body["messages"].as_array().unwrap();
        assert_eq!(msgs.last().unwrap()["role"], "assistant");
        assert_eq!(msgs.last().unwrap()["content"], "partial response");
        assert!(
            !msgs
                .iter()
                .any(|m| m["content"] == "Continue with the task."),
            "local endpoint must not receive Anthropic continuation: {msgs:?}"
        );
        let ok = r#"{"id":"c-local","object":"chat.completion","created":123,"model":"qwen3","choices":[{"index":0,"message":{"role":"assistant","content":"completed"},"finish_reason":"stop"}],"usage":{"prompt_tokens":1,"completion_tokens":1,"total_tokens":2}}"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
            ok.len(),
            ok
        );
        socket.write_all(resp.as_bytes()).await.unwrap();
    });

    let cfg = crate::config::Config {
        endpoint: format!("http://127.0.0.1:{}/v1", addr.port()),
        model: "qwen3-32b".to_string(),
        ..Default::default()
    };
    let client = ApiClient::new(&cfg).unwrap();
    let res = client
        .chat(
            vec![
                Message::system("sys"),
                Message::user("task"),
                Message::assistant("partial response"),
            ],
            None,
            ThinkingMode::Enabled,
        )
        .await;
    assert!(res.is_ok(), "{:?}", res.err());
    let _ = server.await;

    // 2. If a non-Anthropic gateway returns HTTP 400 prefill rejection, latch and retry once.
    let listener2 = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr2 = listener2.local_addr().unwrap();
    let server2 = tokio::spawn(async move {
        // Attempt 1: receives trailing assistant, responds 400 prefill rejection.
        let (mut s1, _) = listener2.accept().await.unwrap();
        let body1 = read_http_json(&mut s1).await;
        assert_eq!(
            body1["messages"].as_array().unwrap().last().unwrap()["role"],
            "assistant"
        );
        let err_body =
            r#"{"error":{"message":"This model does not support assistant message prefill"}}"#;
        let resp1 = format!(
            "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
            err_body.len(),
            err_body
        );
        s1.write_all(resp1.as_bytes()).await.unwrap();
        let _ = s1.shutdown().await;
        drop(s1);

        // Attempt 2 (retry): receives "Continue with the task." user continuation.
        let (mut s2, _) = listener2.accept().await.unwrap();
        let body2 = read_http_json(&mut s2).await;
        let last2 = body2["messages"].as_array().unwrap().last().unwrap();
        assert_eq!(last2["role"], "user");
        assert_eq!(last2["content"], "Continue with the task.");
        let ok = r#"{"id":"c-retry","object":"chat.completion","created":123,"model":"proxy-model","choices":[{"index":0,"message":{"role":"assistant","content":"recovered"},"finish_reason":"stop"}],"usage":{"prompt_tokens":1,"completion_tokens":1,"total_tokens":2}}"#;
        let resp2 = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
            ok.len(),
            ok
        );
        s2.write_all(resp2.as_bytes()).await.unwrap();
        let _ = s2.shutdown().await;
    });

    let cfg2 = crate::config::Config {
        endpoint: format!("http://127.0.0.1:{}/v1", addr2.port()),
        model: "proxy-model".to_string(),
        ..Default::default()
    };
    let client2 = ApiClient::new(&cfg2).unwrap();
    let res2 = client2
        .chat(
            vec![
                Message::system("sys"),
                Message::user("task"),
                Message::assistant("partial"),
            ],
            None,
            ThinkingMode::Enabled,
        )
        .await;
    assert!(res2.is_ok(), "{:?}", res2.err());
    let _ = server2.await;
}

#[tokio::test]
async fn test_thinking_disabled_preserves_system_byte0_prefix_and_uses_switch_when_supported() {
    use crate::config::{TurnWorkload, WorkloadQuotas};
    use crate::testing::mock_api::MockLlmServer;

    // 1. When endpoint_takes_thinking_switch() == true:
    //    - DISABLED_THINKING_SYSTEM_MESSAGE is NOT injected into messages (system prompt is 100% byte-identical)
    //    - chat_template_kwargs.enable_thinking = false is emitted
    let server = MockLlmServer::builder().with_response("ok").build().await;
    let mut quotas = WorkloadQuotas::default();
    quotas.get_mut(TurnWorkload::Planning).enable_thinking = Some(true);
    let cfg_switch = crate::config::Config {
        endpoint: format!("{}/v1", server.url()),
        model: "qwen3-32b".to_string(),
        workloads: quotas,
        ..Default::default()
    };
    let client_switch = ApiClient::new(&cfg_switch).unwrap();
    client_switch
        .chat(
            vec![
                Message::system("CACHED_SYSTEM_PREFIX"),
                Message::user("hello"),
            ],
            None,
            ThinkingMode::Disabled,
        )
        .await
        .unwrap();
    let bodies = server.captured_request_bodies().await;
    server.stop().await;
    let body: serde_json::Value = serde_json::from_str(&bodies[0]).unwrap();
    assert_eq!(body["chat_template_kwargs"]["enable_thinking"], false);
    assert_eq!(body["messages"][0]["content"], "CACHED_SYSTEM_PREFIX");

    // 2. When endpoint_takes_thinking_switch() == false:
    //    - DISABLED_THINKING_SYSTEM_MESSAGE is appended at the TAIL of the existing system prompt
    //      so byte 0 of messages[0] still begins with "CACHED_SYSTEM_PREFIX".
    let server2 = MockLlmServer::builder().with_response("ok").build().await;
    let cfg_plain = crate::config::Config {
        endpoint: format!("{}/v1", server2.url()),
        model: "plain-model".to_string(),
        ..Default::default()
    };
    let client_plain = ApiClient::new(&cfg_plain).unwrap();
    client_plain
        .chat(
            vec![
                Message::system("CACHED_SYSTEM_PREFIX"),
                Message::user("hello"),
            ],
            None,
            ThinkingMode::Disabled,
        )
        .await
        .unwrap();
    let bodies2 = server2.captured_request_bodies().await;
    server2.stop().await;
    let body2: serde_json::Value = serde_json::from_str(&bodies2[0]).unwrap();
    let sys_content = body2["messages"][0]["content"].as_str().unwrap();
    assert!(
        sys_content.starts_with("CACHED_SYSTEM_PREFIX"),
        "byte-0 prefix must be preserved: {sys_content}"
    );
    assert!(
        sys_content.contains("CRITICAL INSTRUCTION"),
        "tail disabled-thinking instruction expected: {sys_content}"
    );
}

// ============================================================================
// Layer 1: Pre-Send Request & Wire Non-Mutation Guards
// ============================================================================

#[tokio::test]
async fn layer1_guard_non_anthropic_never_injects_prefill_continuation_across_backends() {
    use crate::testing::mock_api::MockLlmServer;

    let non_anthropic_profiles = [
        ("vLLM", "Qwen/Qwen3-32B"),
        ("llama.cpp", "qwen3-coder-30b"),
        ("SGLang", "deepseek-v3"),
        ("Ollama", "llama3.3:70b"),
        ("native_server", "functiongemma-270m-it"),
    ];

    let tool_defs = vec![ToolDefinition {
        def_type: "function".to_string(),
        function: FunctionDefinition {
            name: "file_read".to_string(),
            description: "Read a file".to_string(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {"path": {"type": "string"}},
                "required": ["path"]
            }),
        },
    }];

    let plain_prefill = vec![
        Message::system("BASE_SYS_PROMPT"),
        Message::user("Audit src/lib.rs"),
        Message::assistant("Reading src/lib.rs..."),
    ];
    let xml_recovery = vec![
        Message::system("BASE_SYS_PROMPT"),
        Message::user("Inspect Cargo.toml"),
        Message::assistant(
            "<tool>\n<name>file_read</name>\n<arguments>{\"path\":\"Cargo.toml\"}</arguments>\n</tool>",
        ),
    ];

    for (backend, model) in non_anthropic_profiles {
        let server = MockLlmServer::builder()
            .with_default_response(crate::testing::mock_api::MockResponse::Text(
                "ok".to_string(),
            ))
            .build()
            .await;
        let endpoint = format!("{}/v1", server.url());

        for (case_name, msgs) in [
            ("plain_prefill", &plain_prefill),
            ("xml_tool_assistant", &xml_recovery),
        ] {
            // 1. Direct `prepare_request_messages_for`
            let prepared = prepare_request_messages_for(
                msgs.clone(),
                ThinkingMode::Enabled,
                &endpoint,
                model,
                false,
                false,
            );
            assert_eq!(
                prepared.last().map(|m| m.role.as_str()),
                Some("assistant"),
                "{backend}/{case_name}: prepare_request_messages_for must preserve trailing assistant"
            );
            assert!(
                !prepared
                    .iter()
                    .any(|m| m.content.text_all().contains("Continue with the task.")),
                "{backend}/{case_name}: must not inject Continue with the task."
            );

            // 2. Both native FC and XML (`convert_body_to_xml`) `build_chat_body` (non-stream + stream)
            for native_fc in [true, false] {
                let mut cfg = crate::config::Config {
                    endpoint: endpoint.clone(),
                    model: model.to_string(),
                    ..Default::default()
                };
                cfg.agent.native_function_calling = native_fc;
                let client = ApiClient::new(&cfg).unwrap();

                for stream in [false, true] {
                    let body = client
                        .build_chat_body(
                            msgs.clone(),
                            Some(tool_defs.clone()),
                            ThinkingMode::Enabled,
                            stream,
                        )
                        .unwrap();
                    let wire_msgs = body["messages"].as_array().unwrap();
                    assert_eq!(
                        wire_msgs.last().unwrap()["role"],
                        "assistant",
                        "{backend}/{case_name}/native_fc={native_fc}/stream={stream}: trailing assistant mutated"
                    );
                    assert!(
                        !wire_msgs.iter().any(|m| m["content"]
                            .as_str()
                            .is_some_and(|s| s.contains("Continue with the task."))),
                        "{backend}/{case_name}/native_fc={native_fc}/stream={stream}: injected Continue with the task."
                    );
                }

                // 3. Real `chat_stream_with_meta` wire capture
                let (stream_resp, meta) = client
                    .chat_stream_with_meta(
                        msgs.clone(),
                        Some(tool_defs.clone()),
                        ThinkingMode::Enabled,
                    )
                    .await
                    .unwrap();
                let _ = stream_resp.collect().await.unwrap();
                let meta_msgs = meta.request_body["messages"].as_array().unwrap();
                assert_eq!(
                    meta_msgs.last().unwrap()["role"],
                    "assistant",
                    "{backend}/{case_name}/native_fc={native_fc}: stream meta mutated trailing assistant"
                );
                assert!(
                    !meta_msgs.iter().any(|m| m["content"]
                        .as_str()
                        .is_some_and(|s| s.contains("Continue with the task."))),
                    "{backend}/{case_name}/native_fc={native_fc}: stream meta injected continuation"
                );
            }
        }

        let captured = server.captured_request_bodies().await;
        server.stop().await;
        assert_eq!(captured.len(), 4);
        for raw in captured {
            let body: serde_json::Value = serde_json::from_str(&raw).unwrap();
            let msgs = body["messages"].as_array().unwrap();
            assert_eq!(msgs.last().unwrap()["role"], "assistant");
            assert!(!raw.contains("Continue with the task."));
        }
    }

    // Positive control: Anthropic/Claude endpoint or model DOES apply prefill continuation.
    let anthropic_prepared = prepare_request_messages_for(
        plain_prefill.clone(),
        ThinkingMode::Enabled,
        "https://api.anthropic.com/v1",
        "claude-sonnet-4",
        false,
        false,
    );
    assert_eq!(
        anthropic_prepared.last().map(|m| m.role.as_str()),
        Some("user")
    );
    assert_eq!(
        anthropic_prepared.last().unwrap().content.text_all(),
        "Continue with the task."
    );
}

#[tokio::test]
async fn layer1_guard_non_anthropic_never_injects_anthropic_thinking_budget_json() {
    use crate::testing::mock_api::MockLlmServer;

    let non_anthropic_models = [
        ("vLLM", "Qwen/Qwen3-32B"),
        ("llama.cpp", "qwen3-coder-30b"),
        ("SGLang", "deepseek-v3"),
        ("Ollama", "llama3.3:70b"),
        ("native_server", "functiongemma-270m-it"),
    ];

    for (backend, model) in non_anthropic_models {
        let server = MockLlmServer::builder()
            .with_default_response(crate::testing::mock_api::MockResponse::Text(
                "ok".to_string(),
            ))
            .build()
            .await;
        let cfg = crate::config::Config {
            endpoint: format!("{}/v1", server.url()),
            model: model.to_string(),
            ..Default::default()
        };
        let client = ApiClient::new(&cfg).unwrap();
        let msgs = vec![Message::system("SYS"), Message::user("hello")];

        for stream in [false, true] {
            let body = client
                .build_chat_body(msgs.clone(), None, ThinkingMode::Budget(4096), stream)
                .unwrap();
            assert!(
                body.get("thinking").is_none(),
                "{backend}/stream={stream} must not receive Anthropic thinking JSON: {body}"
            );
        }

        let (stream_resp, meta) = client
            .chat_stream_with_meta(msgs, None, ThinkingMode::Budget(4096))
            .await
            .unwrap();
        let _ = stream_resp.collect().await.unwrap();
        assert!(
            meta.request_body.get("thinking").is_none(),
            "{backend} stream meta must not receive Anthropic thinking JSON"
        );

        let captured = server.captured_request_bodies().await;
        server.stop().await;
        let wire: serde_json::Value = serde_json::from_str(&captured[0]).unwrap();
        assert!(
            wire.get("thinking").is_none(),
            "{backend} wire JSON must not receive Anthropic thinking field: {wire}"
        );
    }

    // Positive control: Anthropic endpoint/model receives `thinking` JSON.
    let claude_cfg = crate::config::Config {
        endpoint: "https://api.anthropic.com/v1".to_string(),
        model: "claude-sonnet-4".to_string(),
        ..Default::default()
    };
    let claude_client = ApiClient::new(&claude_cfg).unwrap();
    let claude_body = claude_client
        .build_chat_body(
            vec![Message::user("hello")],
            None,
            ThinkingMode::Budget(4096),
            true,
        )
        .unwrap();
    assert_eq!(
        claude_body["thinking"],
        serde_json::json!({"type": "enabled", "budget_tokens": 4096})
    );
}

#[tokio::test]
async fn layer1_guard_thinking_disabled_never_mutates_system_prompt_prefix_bytes() {
    use crate::config::{TurnWorkload, WorkloadQuotas};
    use crate::testing::mock_api::MockLlmServer;

    let original_system_prompt = "You are Selfware.\nKeep KV prefix bytes 0..N exact.\nTool rules: follow repository conventions.";

    // Case A: banner suppressed via workload thinking switch (`chat_template_kwargs.enable_thinking = false`).
    let server_switch = MockLlmServer::builder()
        .with_default_response(crate::testing::mock_api::MockResponse::Text(
            "ok".to_string(),
        ))
        .build()
        .await;
    let mut quotas = WorkloadQuotas::default();
    quotas.get_mut(TurnWorkload::Planning).enable_thinking = Some(true);
    let cfg_switch = crate::config::Config {
        endpoint: format!("{}/v1", server_switch.url()),
        model: "qwen3-32b".to_string(),
        workloads: quotas,
        ..Default::default()
    };
    let client_switch = ApiClient::new(&cfg_switch).unwrap();
    let msgs = vec![
        Message::system(original_system_prompt),
        Message::user("inspect src/lib.rs"),
    ];
    for stream in [false, true] {
        let body = client_switch
            .build_chat_body(msgs.clone(), None, ThinkingMode::Disabled, stream)
            .unwrap();
        assert_eq!(body["chat_template_kwargs"]["enable_thinking"], false);
        assert_eq!(body["messages"][0]["content"], original_system_prompt);
    }
    let (stream_resp, _) = client_switch
        .chat_stream_with_meta(msgs.clone(), None, ThinkingMode::Disabled)
        .await
        .unwrap();
    let _ = stream_resp.collect().await.unwrap();
    let captured_switch = server_switch.captured_request_bodies().await;
    server_switch.stop().await;
    let wire_switch: serde_json::Value = serde_json::from_str(&captured_switch[0]).unwrap();
    assert_eq!(
        wire_switch["chat_template_kwargs"]["enable_thinking"],
        false
    );
    assert_eq!(
        wire_switch["messages"][0]["content"],
        original_system_prompt
    );

    // Case B: banner suppressed via `extra_body.chat_template_kwargs`.
    let mut extra = serde_json::Map::new();
    extra.insert(
        "chat_template_kwargs".to_string(),
        serde_json::json!({"enable_thinking": false}),
    );
    let cfg_extra = crate::config::Config {
        endpoint: "http://127.0.0.1:8080/v1".to_string(),
        model: "qwen3-coder".to_string(),
        extra_body: Some(extra),
        ..Default::default()
    };
    let client_extra = ApiClient::new(&cfg_extra).unwrap();
    let body_extra = client_extra
        .build_chat_body(msgs.clone(), None, ThinkingMode::Disabled, false)
        .unwrap();
    assert_eq!(body_extra["messages"][0]["content"], original_system_prompt);

    // Case C: plain endpoint without thinking switch tail-appends AFTER `original_system_prompt`,
    // preserving exact prefix bytes `0..original_system_prompt.len()`.
    let server_plain = MockLlmServer::builder()
        .with_default_response(crate::testing::mock_api::MockResponse::Text(
            "ok".to_string(),
        ))
        .build()
        .await;
    let cfg_plain = crate::config::Config {
        endpoint: format!("{}/v1", server_plain.url()),
        model: "llama3.3-70b".to_string(),
        ..Default::default()
    };
    let client_plain = ApiClient::new(&cfg_plain).unwrap();

    let prepared_plain = prepare_request_messages_for(
        msgs.clone(),
        ThinkingMode::Disabled,
        &cfg_plain.endpoint,
        &cfg_plain.model,
        false,
        false,
    );
    let prep_sys = prepared_plain[0].content.text_all();
    assert!(
        prep_sys.starts_with(original_system_prompt),
        "prepare_request_messages_for mutated byte 0..len of system prompt: {prep_sys}"
    );
    assert_eq!(
        &prep_sys.as_bytes()[..original_system_prompt.len()],
        original_system_prompt.as_bytes()
    );

    for stream in [false, true] {
        let body = client_plain
            .build_chat_body(msgs.clone(), None, ThinkingMode::Disabled, stream)
            .unwrap();
        let sys = body["messages"][0]["content"].as_str().unwrap();
        assert!(
            sys.starts_with(original_system_prompt),
            "build_chat_body(stream={stream}) mutated byte 0..len: {sys}"
        );
    }

    let (stream_resp, _) = client_plain
        .chat_stream_with_meta(msgs, None, ThinkingMode::Disabled)
        .await
        .unwrap();
    let _ = stream_resp.collect().await.unwrap();
    let captured_plain = server_plain.captured_request_bodies().await;
    server_plain.stop().await;
    let wire_plain: serde_json::Value = serde_json::from_str(&captured_plain[0]).unwrap();
    let wire_sys = wire_plain["messages"][0]["content"].as_str().unwrap();
    assert!(
        wire_sys.starts_with(original_system_prompt),
        "streaming wire body mutated byte 0..len: {wire_sys}"
    );
    assert_eq!(
        &wire_sys.as_bytes()[..original_system_prompt.len()],
        original_system_prompt.as_bytes()
    );
}

#[test]
fn canonicalize_system_messages_preserves_multimodal_image_blocks() {
    use crate::api::types::{ContentBlock, ImageUrl, MessageContent};

    let mut sys_multimodal = Message::system("");
    sys_multimodal.content = MessageContent::Blocks(vec![
        ContentBlock::Text {
            text: "Reference architecture diagram:".to_string(),
        },
        ContentBlock::ImageUrl {
            image_url: ImageUrl {
                url: "data:image/png;base64,iVBORw0KGgoAAAANSUhEUg==".to_string(),
                detail: Some("high".to_string()),
                measured_tokens: None,
            },
        },
    ]);

    let prepared = prepare_request_messages_for(
        vec![sys_multimodal, Message::user("explain diagram")],
        ThinkingMode::Disabled,
        "http://127.0.0.1:8080/v1",
        "vision-model",
        false,
        false,
    );
    assert_eq!(prepared.len(), 2);
    assert_eq!(prepared[0].role, "system");
    match &prepared[0].content {
        MessageContent::Blocks(blocks) => {
            assert!(
                blocks.iter().any(|b| matches!(b, ContentBlock::ImageUrl { image_url } if image_url.url.starts_with("data:image/png;base64,"))),
                "canonicalized system message must retain ImageUrl block: {blocks:?}"
            );
            assert!(
                blocks.iter().any(|b| matches!(b, ContentBlock::Text { text } if text.contains("Reference architecture diagram:"))),
                "canonicalized system message must retain original text block: {blocks:?}"
            );
        }
        other => panic!("expected MessageContent::Blocks, got {other:?}"),
    }
}

#[test]
fn usage_verifies_prompt_floor_rejects_subset_cached_tokens_double_count() {
    // OpenAI-style accounting reports cached_tokens as a subset of prompt_tokens
    // (prompt=3000, cached=2900, completion=10, total=3010). Effective prompt
    // tokens are 3000, NOT 5900, so a 5000-token floor must fail.
    let subset_cached = Usage {
        prompt_tokens: 3_000,
        completion_tokens: 10,
        total_tokens: 3_010,
        prompt_tokens_details: Some(crate::api::types::PromptTokensDetails {
            cached_tokens: Some(2_900),
        }),
        ..Default::default()
    };
    assert_eq!(subset_cached.effective_prompt_tokens_for_floor(), 3_000);
    assert!(
        !subset_cached.verifies_prompt_floor(5_000),
        "subset cached_tokens inside prompt_tokens must not double-count across the floor"
    );

    // Disjoint cached_tokens accounting (cached > prompt_tokens) still crosses the floor.
    let disjoint_cached = Usage {
        prompt_tokens: 300,
        completion_tokens: 10,
        total_tokens: 6_310,
        prompt_tokens_details: Some(crate::api::types::PromptTokensDetails {
            cached_tokens: Some(6_000),
        }),
        ..Default::default()
    };
    assert_eq!(disjoint_cached.effective_prompt_tokens_for_floor(), 6_300);
    assert!(disjoint_cached.verifies_prompt_floor(5_000));
}

#[tokio::test]
async fn prompt_floor_violation_fails_chat_stream_collect_and_side_chat_unless_degraded() {
    use crate::errors::ApiError;
    use crate::testing::mock_api::{MockLlmServer, MockResponse};

    let server = MockLlmServer::builder()
        .with_default_response(MockResponse::Text("ok".to_string()))
        .with_usage(52, 10, 62)
        .build()
        .await;
    let config = crate::config::Config {
        endpoint: format!("{}/v1", server.url()),
        context_length: 65_536,
        max_tokens: 4_096,
        ..Default::default()
    };
    let client = ApiClient::new(&config).unwrap();
    let large_prompt = vec![Message::user(
        (0..1200)
            .map(|i| format!("token_segment_{i} "))
            .collect::<String>(),
    )];

    // 1. Non-streaming chat fails closed with PromptFloorViolation.
    let chat_err = client
        .chat(large_prompt.clone(), None, ThinkingMode::Disabled)
        .await
        .expect_err("chat must fail when reported prompt tokens collapse below floor");
    assert!(
        matches!(
            chat_err.downcast_ref::<ApiError>(),
            Some(ApiError::PromptFloorViolation {
                effective_prompt_tokens: 52,
                ..
            })
        ),
        "expected PromptFloorViolation on chat, got: {chat_err:?}"
    );

    // 2. chat_with_meta_allowing_degraded_floor retains Ok with prompt_floor_verified == Some(false).
    let (_degraded_resp, degraded_meta) = client
        .chat_with_meta_allowing_degraded_floor(large_prompt.clone(), None, ThinkingMode::Disabled)
        .await
        .expect("explicit degraded-floor opt-in must retain response and metadata");
    assert_eq!(degraded_meta.prompt_floor_verified, Some(false));

    // 3. StreamingResponse::collect fails closed with PromptFloorViolation.
    let stream = client
        .chat_stream(large_prompt.clone(), None, ThinkingMode::Disabled)
        .await
        .unwrap();
    let stream_err = stream
        .collect()
        .await
        .expect_err("StreamingResponse::collect must fail on prompt-floor violation");
    assert!(
        matches!(
            stream_err.downcast_ref::<ApiError>(),
            Some(ApiError::PromptFloorViolation {
                effective_prompt_tokens: 52,
                ..
            })
        ),
        "expected PromptFloorViolation on collect, got: {stream_err:?}"
    );

    // 4. Default side_chat fails closed, while degrade_on_prompt_floor_violation retains Ok.
    let side_err = client
        .side_chat(
            large_prompt.clone(),
            client::SideCall::new("done_check").single_attempt(),
        )
        .await
        .expect_err("default side_chat must fail on prompt-floor violation");
    assert!(
        side_err.chain().any(|c| matches!(
            c.downcast_ref::<ApiError>(),
            Some(ApiError::PromptFloorViolation { .. })
        )),
        "expected PromptFloorViolation on side_chat, got: {side_err:?}"
    );

    let degraded_side = client
        .side_chat(
            large_prompt,
            client::SideCall::new("artifact_primitive")
                .single_attempt()
                .degrade_on_prompt_floor_violation(),
        )
        .await
        .expect("artifact_primitive degraded opt-in must retain Ok");
    assert_eq!(degraded_side.choices[0].message.content.text_all(), "ok");

    server.stop().await;
}

#[tokio::test]
async fn chat_response_surfaces_max_tokens_clamped_and_side_call_can_require_unclamped() {
    use crate::errors::ApiError;
    use crate::testing::mock_api::{MockLlmServer, MockResponse};

    let server = MockLlmServer::builder()
        .with_default_response(MockResponse::Text("bounded".to_string()))
        .build()
        .await;
    let config = crate::config::Config {
        endpoint: format!("{}/v1", server.url()),
        context_length: 4_096,
        max_tokens: 4_096,
        ..Default::default()
    };
    let client = ApiClient::new(&config).unwrap();
    let resp = client
        .chat(
            vec![Message::user("hello clamped budget")],
            None,
            ThinkingMode::Disabled,
        )
        .await
        .unwrap();
    assert!(
        resp.max_tokens_clamped,
        "ChatResponse must surface max_tokens_clamped when context window reduced max_tokens"
    );
    assert!(resp.effective_max_tokens.unwrap() < 4_096);

    let side_err = client
        .side_chat(
            vec![Message::user("hello clamped side call")],
            client::SideCall::new("strict_side_call")
                .max_tokens(4_096)
                .require_unclamped_max_tokens(),
        )
        .await
        .expect_err("require_unclamped_max_tokens must reject clamped side call");
    assert!(
        matches!(
            side_err.downcast_ref::<ApiError>(),
            Some(ApiError::ContextOverflow(_))
        ),
        "expected ContextOverflow when require_unclamped_max_tokens fails, got: {side_err:?}"
    );

    server.stop().await;
}

#[tokio::test]
async fn streaming_and_fim_posts_are_not_replayed_after_http2_goaway() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    // Raw RFC 9113 HTTP/2 cleartext (h2c) server that accepts the client's HTTP/2
    // connection preface + POST stream frame, then immediately sends a server
    // SETTINGS frame followed by an HTTP/2 GOAWAY (NO_ERROR = 0x0, last_stream_id = 0)
    // and closes the socket. Every physical POST connection attempt is counted.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let post_attempts = std::sync::Arc::new(AtomicUsize::new(0));
    let attempts_bg = std::sync::Arc::clone(&post_attempts);

    let server_task = tokio::spawn(async move {
        const H2_PREFACE: &[u8; 24] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut preface = [0u8; 24];
            if stream.read_exact(&mut preface).await.is_err() || &preface != H2_PREFACE {
                continue;
            }
            // Send server empty SETTINGS frame (length=0, type=0x04, flags=0x00, stream=0).
            let server_settings: [u8; 9] = [0, 0, 0, 0x04, 0x00, 0, 0, 0, 0];
            if stream.write_all(&server_settings).await.is_err() {
                continue;
            }
            // Read client frames until we observe the HEADERS frame (type=0x01) for the POST.
            let mut saw_headers = false;
            for _ in 0..16 {
                let mut hdr = [0u8; 9];
                if stream.read_exact(&mut hdr).await.is_err() {
                    break;
                }
                let payload_len =
                    ((hdr[0] as usize) << 16) | ((hdr[1] as usize) << 8) | (hdr[2] as usize);
                let frame_type = hdr[3];
                let mut payload = vec![0u8; payload_len];
                if payload_len > 0 && stream.read_exact(&mut payload).await.is_err() {
                    break;
                }
                if frame_type == 0x01 {
                    saw_headers = true;
                    break;
                }
            }
            if saw_headers {
                attempts_bg.fetch_add(1, Ordering::SeqCst);
            }
            // Send HTTP/2 GOAWAY frame: length=8, type=0x07, flags=0x00, stream_id=0,
            // last_stream_id=0 (unprocessed / indeterminate), error_code=NO_ERROR (0).
            let goaway_no_error: [u8; 17] = [
                0, 0, 8, 0x07, 0x00, 0, 0, 0, 0, // frame header
                0, 0, 0, 0, // last_stream_id = 0
                0, 0, 0, 0, // error_code = NO_ERROR (0x0)
            ];
            let _ = stream.write_all(&goaway_no_error).await;
            let _ = stream.flush().await;
            drop(stream);
        }
    });

    let cfg = crate::config::Config {
        endpoint: format!("http://{addr}/v1"),
        ..Default::default()
    };
    let client = ApiClient::new(&cfg)
        .unwrap()
        .with_http2_prior_knowledge_for_test()
        .with_retry_config(fast_retry_config(3));

    // 1. Streaming chat POST (`chat_stream`) must NOT replay after HTTP/2 GOAWAY.
    post_attempts.store(0, Ordering::SeqCst);
    let stream_res = client
        .chat_stream(
            vec![Message::user("hello h2")],
            None,
            ThinkingMode::Disabled,
        )
        .await;
    assert!(
        stream_res.is_err(),
        "chat_stream must fail closed on HTTP/2 GOAWAY without replay"
    );
    assert_eq!(
        post_attempts.load(Ordering::SeqCst),
        1,
        "chat_stream must send exactly 1 physical POST and never replay after HTTP/2 GOAWAY"
    );

    // 2. Streaming auxiliary POST (`side_chat` with max_attempts=3) must NOT replay after GOAWAY.
    post_attempts.store(0, Ordering::SeqCst);
    let mut side_spec = client::SideCall::new("goaway_probe");
    side_spec.max_attempts = 3;
    let side_res = client
        .side_chat(vec![Message::user("side h2")], side_spec)
        .await;
    assert!(
        side_res.is_err(),
        "side_chat must fail closed on HTTP/2 GOAWAY"
    );
    assert_eq!(
        post_attempts.load(Ordering::SeqCst),
        1,
        "side_chat must send exactly 1 physical POST and never replay after HTTP/2 GOAWAY"
    );

    // 3. FIM completion POST (`completion`) must NOT replay after HTTP/2 GOAWAY.
    post_attempts.store(0, Ordering::SeqCst);
    let fim_res = client.completion("fn main() {", Some(16), None).await;
    assert!(
        fim_res.is_err(),
        "FIM completion must fail closed on HTTP/2 GOAWAY"
    );
    assert_eq!(
        post_attempts.load(Ordering::SeqCst),
        1,
        "FIM completion must send exactly 1 physical POST and never replay after HTTP/2 GOAWAY"
    );

    // 4. Non-streaming chat POST (`chat`) remains aligned at 1 physical POST.
    post_attempts.store(0, Ordering::SeqCst);
    let chat_res = client
        .chat(vec![Message::user("chat h2")], None, ThinkingMode::Disabled)
        .await;
    assert!(
        chat_res.is_err(),
        "non-streaming chat must fail closed on HTTP/2 GOAWAY"
    );
    assert_eq!(
        post_attempts.load(Ordering::SeqCst),
        1,
        "non-streaming chat must send exactly 1 physical POST after HTTP/2 GOAWAY"
    );

    server_task.abort();
}

#[tokio::test]
async fn streaming_and_fim_posts_are_not_replayed_after_midflight_connection_reset() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::net::TcpListener;

    // Server accepts TCP connection, drains the HTTP/1.1 POST headers, and triggers
    // an immediate TCP RST (SO_LINGER = 0) before any HTTP status line is sent.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let post_hits = std::sync::Arc::new(AtomicUsize::new(0));
    let hits_bg = std::sync::Arc::clone(&post_hits);

    let server_task = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            drain_http_request(&mut stream).await;
            hits_bg.fetch_add(1, Ordering::SeqCst);
            #[cfg(unix)]
            {
                use std::os::fd::AsRawFd;
                let linger = libc::linger {
                    l_onoff: 1,
                    l_linger: 0,
                };
                // SAFETY: `stream` owns a valid open socket fd and `linger` is initialized.
                unsafe {
                    let _ = libc::setsockopt(
                        stream.as_raw_fd(),
                        libc::SOL_SOCKET,
                        libc::SO_LINGER,
                        (&linger as *const libc::linger).cast(),
                        std::mem::size_of::<libc::linger>() as libc::socklen_t,
                    );
                }
            }
            drop(stream);
        }
    });

    let cfg = crate::config::Config {
        endpoint: format!("http://{addr}/v1"),
        ..Default::default()
    };
    let client = ApiClient::new(&cfg)
        .unwrap()
        .with_retry_config(fast_retry_config(3));

    post_hits.store(0, Ordering::SeqCst);
    assert!(client
        .chat_stream(
            vec![Message::user("reset test")],
            None,
            ThinkingMode::Disabled
        )
        .await
        .is_err());
    assert_eq!(
        post_hits.load(Ordering::SeqCst),
        1,
        "chat_stream must NOT replay POST after mid-flight TCP connection reset"
    );

    post_hits.store(0, Ordering::SeqCst);
    assert!(client
        .completion("pub fn add(a: i32, b: i32) -> i32 {", Some(16), None)
        .await
        .is_err());
    assert_eq!(
        post_hits.load(Ordering::SeqCst),
        1,
        "FIM completion must NOT replay POST after mid-flight TCP connection reset"
    );

    post_hits.store(0, Ordering::SeqCst);
    assert!(client
        .chat(
            vec![Message::user("reset chat")],
            None,
            ThinkingMode::Disabled
        )
        .await
        .is_err());
    assert_eq!(
        post_hits.load(Ordering::SeqCst),
        1,
        "non-streaming chat must NOT replay POST after mid-flight TCP connection reset"
    );

    server_task.abort();
}
