use super::*;

// =========================================================================
// extract_tool_name tests: <function=name> pattern
// =========================================================================

#[test]
fn test_extract_tool_name_function_equals_pattern() {
    let xml = r#"<function=file_read>{"path": "foo.rs"}</function>"#;
    let result = Agent::extract_tool_name(xml);
    assert_eq!(result, Some("file_read".to_string()));
}

#[test]
fn test_extract_tool_name_function_equals_with_angle_bracket() {
    let xml = "<function=shell_exec>";
    let result = Agent::extract_tool_name(xml);
    assert_eq!(result, Some("shell_exec".to_string()));
}

#[test]
fn test_extract_tool_name_function_equals_with_newline() {
    let xml = "<function=git_status\nsome other content";
    let result = Agent::extract_tool_name(xml);
    assert_eq!(result, Some("git_status".to_string()));
}

#[test]
fn test_extract_tool_name_function_equals_with_surrounding_text() {
    let xml = "some text before <function=cargo_check> and after";
    let result = Agent::extract_tool_name(xml);
    assert_eq!(result, Some("cargo_check".to_string()));
}

#[test]
fn test_extract_tool_name_function_equals_with_less_than_terminator() {
    let xml = "<function=my_tool<extra>";
    let result = Agent::extract_tool_name(xml);
    assert_eq!(result, Some("my_tool".to_string()));
}

// =========================================================================
// extract_tool_name tests: <function>name</function> pattern
// =========================================================================

#[test]
fn test_extract_tool_name_function_tag_pattern() {
    let xml = "<function>file_write</function>";
    let result = Agent::extract_tool_name(xml);
    assert_eq!(result, Some("file_write".to_string()));
}

#[test]
fn test_extract_tool_name_function_tag_with_whitespace() {
    let xml = "<function>  grep_search  </function>";
    let result = Agent::extract_tool_name(xml);
    assert_eq!(
        result,
        Some("grep_search".to_string()),
        "Whitespace around the name should be trimmed"
    );
}

#[test]
fn test_extract_tool_name_function_tag_with_surrounding_content() {
    let xml = "prefix text <function>directory_tree</function> suffix text";
    let result = Agent::extract_tool_name(xml);
    assert_eq!(result, Some("directory_tree".to_string()));
}

// =========================================================================
// extract_tool_name tests: empty / None cases
// =========================================================================

#[test]
fn test_extract_tool_name_empty_string() {
    let result = Agent::extract_tool_name("");
    assert_eq!(result, None, "Empty string should return None");
}

#[test]
fn test_extract_tool_name_no_function_tag() {
    let result = Agent::extract_tool_name("just some regular text with no tags");
    assert_eq!(
        result, None,
        "Text without function tags should return None"
    );
}

#[test]
fn test_extract_tool_name_function_equals_empty_name() {
    // <function=> followed immediately by a terminator yields an empty name
    let result = Agent::extract_tool_name("<function=>");
    assert_eq!(
        result, None,
        "Empty name after function= should return None"
    );
}

#[test]
fn test_extract_tool_name_function_tag_empty_body() {
    let result = Agent::extract_tool_name("<function></function>");
    assert_eq!(
        result, None,
        "Empty body inside <function></function> should return None"
    );
}

#[test]
fn test_extract_tool_name_function_tag_whitespace_only_body() {
    let result = Agent::extract_tool_name("<function>   </function>");
    assert_eq!(
        result, None,
        "Whitespace-only body inside <function> tags should return None"
    );
}

// =========================================================================
// extract_tool_name tests: malformed input
// =========================================================================

#[test]
fn test_extract_tool_name_unclosed_function_tag() {
    // <function>name but no closing </function>
    let result = Agent::extract_tool_name("<function>file_read");
    assert_eq!(result, None, "Unclosed <function> tag should return None");
}

#[test]
fn test_extract_tool_name_partial_function_equals() {
    // <function without = sign
    let result = Agent::extract_tool_name("<function something>");
    assert_eq!(
        result, None,
        "Partial <function without = should return None"
    );
}

#[test]
fn test_extract_tool_name_other_xml_tags() {
    let result = Agent::extract_tool_name("<tool>file_read</tool>");
    assert_eq!(result, None, "Non-function XML tags should return None");
}

#[test]
fn test_extract_tool_name_function_equals_takes_priority() {
    // When both patterns are present, <function=name> is checked first
    let xml = "<function=first_tool> <function>second_tool</function>";
    let result = Agent::extract_tool_name(xml);
    assert_eq!(
        result,
        Some("first_tool".to_string()),
        "<function=name> pattern should take priority"
    );
}

#[test]
fn test_extract_tool_name_complex_xml_content() {
    let xml = r#"<tool_call>
<function=file_edit>
{"path": "src/main.rs", "old_str": "hello", "new_str": "world"}
</function>
</tool_call>"#;
    let result = Agent::extract_tool_name(xml);
    assert_eq!(result, Some("file_edit".to_string()));
}

// =========================================================================
// Streaming display filter tests
// =========================================================================

#[test]
fn find_earliest_open_tag_tool_call() {
    let buf = "hello <tool_call>stuff";
    let result = find_earliest_open_tag(buf);
    assert_eq!(result, Some((6, 0)));
}

#[test]
fn find_earliest_open_tag_tool() {
    let buf = "hello <tool>stuff";
    let result = find_earliest_open_tag(buf);
    assert_eq!(result, Some((6, 1)));
}

#[test]
fn find_earliest_open_tag_think() {
    let buf = "text <think>reasoning here";
    let result = find_earliest_open_tag(buf);
    assert_eq!(result, Some((5, 2)));
}

#[test]
fn find_earliest_open_tag_thinking() {
    let buf = "text <thinking>reasoning here";
    let result = find_earliest_open_tag(buf);
    assert_eq!(result, Some((5, 3)));
}

#[test]
fn find_earliest_open_tag_none() {
    let buf = "just regular text no tags";
    assert_eq!(find_earliest_open_tag(buf), None);
}

#[test]
fn find_earliest_open_tag_picks_first_when_multiple() {
    let buf = "<think>reasoning</think> <tool>call</tool>";
    let result = find_earliest_open_tag(buf);
    assert_eq!(result.unwrap().0, 0); // <think> is first
}

#[test]
fn has_partial_tag_at_end_detects_partial_tool() {
    assert!(has_partial_tag_at_end("hello <too"));
    assert!(has_partial_tag_at_end("hello <tool"));
    assert!(has_partial_tag_at_end("hello <t"));
}

#[test]
fn has_partial_tag_at_end_detects_partial_think() {
    assert!(has_partial_tag_at_end("hello <thin"));
    assert!(has_partial_tag_at_end("hello <think"));
}

#[test]
fn has_partial_tag_at_end_no_partial() {
    assert!(!has_partial_tag_at_end("hello world"));
    assert!(!has_partial_tag_at_end("hello <tool>complete"));
    assert!(!has_partial_tag_at_end(""));
}

#[test]
fn extract_display_name_from_tool_block() {
    let xml = "<tool>\n<name>file_write</name>\n<arguments>{}</arguments>\n</tool>";
    assert_eq!(extract_display_name(xml), Some("file_write".to_string()));
}

#[test]
fn extract_display_name_from_function_block() {
    let xml = r#"<tool_call><function=shell_exec>{"cmd":"ls"}</function></tool_call>"#;
    assert_eq!(extract_display_name(xml), Some("shell_exec".to_string()));
}

#[test]
fn extract_display_name_from_think_block() {
    let xml = "<think>I should read the file first</think>";
    assert_eq!(extract_display_name(xml), None);
}

#[test]
fn extract_display_name_from_deepseek_dsml_and_tool_sep() {
    let dsml = "<｜DSML｜function_calls><｜DSML｜invoke name=\"file_write\"><｜DSML｜parameter name=\"path\">src/lib.rs</｜DSML｜parameter>";
    assert_eq!(extract_display_name(dsml), Some("file_write".to_string()));

    let sep = "<｜tool▁call▁begin｜>function<｜tool▁sep｜>cargo_test\n{\"package\":\"foo\"}<｜tool▁call▁end｜>";
    assert_eq!(extract_display_name(sep), Some("cargo_test".to_string()));
}

#[test]
fn suppressed_tags_covers_all_local_model_formats() {
    // Ensure all common local model XML formats are covered
    let formats = [
        "<tool_call>",
        "<tool>",
        "<think>",
        "<thinking>",
        "<function=",
        "<|open|>tools",
        "<|open|>call ",
        "<｜DSML｜function_calls>",
        "<|DSML|function_calls>",
        "<｜DSML｜invoke",
        "<|DSML|invoke",
        "<｜tool▁calls▁begin｜>",
        "<|tool_calls_begin|>",
        "<｜tool▁call▁begin｜>",
        "<|tool_call_begin|>",
    ];
    for fmt in &formats {
        assert!(
            SUPPRESSED_TAGS.iter().any(|(open, _)| open == fmt),
            "Missing suppressed tag: {}",
            fmt
        );
    }
}

// --- Runaway monologue cutoff ---
// TB 3.0 failure mode (cli-2ph-simplex, 2026-08-24): the agent burned a 2500s
// task timeout inside two giant no-tool responses (~1,059 log lines of
// analysis in the first alone) and never wrote a line of code. A mutation
// task's response that streams past the analysis budget with no tool call in
// flight must be cut so the no-action escalation fires on schedule.

#[test]
fn runaway_monologue_requires_all_three_conditions() {
    let over = MONOLOGUE_CHAR_BUDGET + 1;
    // All three: over budget, no tool call in flight, mutation task.
    assert!(is_runaway_monologue(over, false, true));
    // Under budget: fine.
    assert!(!is_runaway_monologue(MONOLOGUE_CHAR_BUDGET, false, true));
    // Tool call in flight (native or XML markup in content): don't cut —
    // a long file_write argument is legitimate content, not a monologue.
    assert!(!is_runaway_monologue(over, true, true));
    // Read-only task: long prose IS the deliverable — never cut.
    assert!(!is_runaway_monologue(over, false, false));
}

#[tokio::test]
async fn runaway_monologue_is_cut_on_mutation_task() {
    use crate::testing::mock_api::MockLlmServer;

    let big = "analysis text without any tool call. ".repeat(2000); // ~70k chars
    let server = MockLlmServer::builder().with_response(big).build().await;
    let config = crate::config::Config {
        endpoint: format!("{}/v1", server.url()),
        ..Default::default()
    };
    let mut agent = Agent::new(config).await.unwrap();
    agent.current_task_context =
        "Implement the two-phase simplex solver in /app/simplex.py".to_string();

    let (content, _reasoning, tools) = agent
        .chat_streaming(
            vec![Message::user("implement it now")],
            None,
            ThinkingMode::Enabled,
            None,
        )
        .await
        .expect("stream completes");

    assert!(
        content.contains("response truncated"),
        "runaway monologue must carry the cut marker, got: {}",
        &content[..content.len().min(200)]
    );
    assert!(
        tools.as_ref().map(|t| t.is_empty()).unwrap_or(true),
        "no tool calls in this response"
    );
    server.stop().await;
}

#[tokio::test]
async fn long_answer_is_not_cut_on_read_only_task() {
    use crate::testing::mock_api::MockLlmServer;

    let big = "thorough explanation paragraph. ".repeat(2000); // ~64k chars
    let server = MockLlmServer::builder().with_response(big).build().await;
    let config = crate::config::Config {
        endpoint: format!("{}/v1", server.url()),
        ..Default::default()
    };
    let mut agent = Agent::new(config).await.unwrap();
    agent.current_task_context = "Explain how this repository handles retries".to_string();

    let (content, _reasoning, _tools) = agent
        .chat_streaming(
            vec![Message::user("explain in detail")],
            None,
            ThinkingMode::Enabled,
            None,
        )
        .await
        .expect("stream completes");

    assert!(
        !content.contains("response truncated"),
        "read-only deliverables are never cut"
    );
    assert_eq!(
        content.len(),
        2000 * "thorough explanation paragraph. ".len()
    );
    server.stop().await;
}

#[test]
fn cumulative_stream_usage_snapshots_emit_only_new_token_deltas() {
    let mut previous = crate::api::Usage::default();
    let mut added = (0, 0);
    for (prompt, completion) in [(10, 5), (10, 7), (10, 7), (9, 6), (10, 9)] {
        let usage = crate::api::Usage {
            prompt_tokens: prompt,
            completion_tokens: completion,
            total_tokens: prompt + completion,
            cost: None,
            ..Default::default()
        };
        let delta = streaming_usage_delta(&mut previous, &usage);
        added.0 += delta.0;
        added.1 += delta.1;
    }
    assert_eq!(added, (10, 9));
    assert_eq!(previous.total_tokens, 19);
}

#[tokio::test]
async fn streaming_session_usage_events_match_run_ledger_for_repeated_snapshots() {
    #[derive(Default)]
    struct Events(std::sync::Mutex<Vec<AgentEvent>>);
    impl super::super::tui_events::EventEmitter for Events {
        fn emit(&self, event: AgentEvent) {
            self.0.lock().unwrap().push(event);
        }
    }
    const SSE: &str = "data: {\"choices\":[{\"delta\":{\"content\":\"answer\"}}],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":5,\"total_tokens\":15}}\n\ndata: {\"choices\":[],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":7,\"total_tokens\":17}}\n\ndata: {\"choices\":[],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":7,\"total_tokens\":17}}\n\ndata: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":9,\"total_tokens\":19}}\n\n";
    let (endpoint, _, server) =
        crate::api::client::review_regressions::server(vec![(200, SSE)]).await;
    let events = std::sync::Arc::new(Events::default());
    let mut config = crate::config::Config {
        endpoint,
        ..Default::default()
    };
    config.cache.enabled = false;
    let agent = Agent::new(config)
        .await
        .unwrap()
        .with_event_emitter(events.clone());
    agent
        .chat_streaming(
            vec![Message::user("Explain accounting")],
            None,
            ThinkingMode::Enabled,
            None,
        )
        .await
        .unwrap();
    let (prompt, completion, total) =
        events
            .0
            .lock()
            .unwrap()
            .iter()
            .fold((0, 0, 0), |(p, c, t), event| match event {
                AgentEvent::TokenUsageWithTotal {
                    prompt_tokens,
                    completion_tokens,
                    total_tokens,
                } => (p + prompt_tokens, c + completion_tokens, t + total_tokens),
                _ => (p, c, t),
            });
    assert_eq!((prompt, completion, total), (10, 9, 19));
    assert_eq!(agent.run_summary().total_tokens, 19);
    server.await.unwrap();
}

#[tokio::test]
async fn streaming_usage_preserves_provider_total_above_component_sum() {
    #[derive(Default)]
    struct Events(std::sync::Mutex<Vec<AgentEvent>>);
    impl super::super::tui_events::EventEmitter for Events {
        fn emit(&self, event: AgentEvent) {
            self.0.lock().unwrap().push(event);
        }
    }
    const SSE: &str = "data: {\"choices\":[{\"delta\":{\"content\":\"answer\"}}],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":5,\"total_tokens\":21}}\n\ndata: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":9,\"total_tokens\":27}}\n\n";
    let (endpoint, _, server) =
        crate::api::client::review_regressions::server(vec![(200, SSE)]).await;
    let events = std::sync::Arc::new(Events::default());
    let mut config = crate::config::Config {
        endpoint,
        ..Default::default()
    };
    config.cache.enabled = false;
    let agent = Agent::new(config)
        .await
        .unwrap()
        .with_event_emitter(events.clone());
    agent
        .chat_streaming(
            vec![Message::user("Explain reasoning excess")],
            None,
            ThinkingMode::Enabled,
            None,
        )
        .await
        .unwrap();
    let (prompt, completion, total) =
        events
            .0
            .lock()
            .unwrap()
            .iter()
            .fold((0, 0, 0), |(p, c, t), event| match event {
                AgentEvent::TokenUsageWithTotal {
                    prompt_tokens,
                    completion_tokens,
                    total_tokens,
                } => (p + prompt_tokens, c + completion_tokens, t + total_tokens),
                _ => (p, c, t),
            });
    assert_eq!((prompt, completion, total), (10, 9, 27));
    assert_eq!(agent.run_summary().total_tokens, 27);
    server.await.unwrap();
}

#[tokio::test]
async fn streaming_omitted_completion_tokens_triggers_measured_output_fallback() {
    // When a provider stream emits generated text but reports only prompt_tokens
    // (omitting completion_tokens), the agent must not treat completion as Some(0).
    // Instead, it must fall back to measured token estimation of the generated output
    // so budget caps remain honest and cannot be undercounted (AGENTS.md Rule 3 & 4).
    const SSE: &str = "data: {\"choices\":[{\"delta\":{\"content\":\"hello world generated by model\"}}]}\n\ndata: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":10}}\n\n";
    let (endpoint, _, server) =
        crate::api::client::review_regressions::server(vec![(200, SSE)]).await;
    let mut config = crate::config::Config {
        endpoint,
        ..Default::default()
    };
    config.cache.enabled = false;
    config.agent.streaming = true;
    let mut agent = Agent::new(config).await.unwrap();
    agent.messages = vec![Message::user("generate text")];

    let resp = agent.get_assistant_step_response(false).await.unwrap();

    assert_eq!(resp.content, "hello world generated by model");
    let chat_meta = resp.metadata.expect("metadata should be captured");
    assert_eq!(chat_meta.prompt_tokens, Some(10));
    assert_eq!(
        chat_meta.completion_tokens, None,
        "missing completion tokens must not deserialize/record as Some(0)"
    );

    let usage = agent.cumulative_token_usage();
    assert_eq!(usage.input, 10);
    assert!(
        usage.output > 0,
        "output tokens must be measured from generated text fallback, got: {}",
        usage.output
    );
    assert_eq!(usage.total, usage.input + usage.output);
    assert_eq!(agent.run_summary().total_tokens, usage.total);
    server.await.unwrap();
}

#[tokio::test]
async fn stream_that_closes_without_terminal_is_incomplete_not_success() {
    // Consumer-side mirror of the W2b producer contract (2026-09-21 review,
    // P2): a mock that sends CONTENT then closes without [DONE] and without a
    // provider finish_reason is a TRUNCATED stream. The consumer must fail it
    // with a typed incomplete outcome — never store it as a success by
    // promoting it with a synthesized `finish_reason: "stream_end"`.
    const SSE: &str = "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"The incomplete answer is\"},\"finish_reason\":null}]}\n\n";
    let (endpoint, _, server) =
        crate::api::client::review_regressions::server(vec![(200, SSE)]).await;
    let config = crate::config::Config {
        endpoint,
        cache: crate::session::cache::LlmCacheConfig {
            enabled: false,
            ..Default::default()
        },
        ..Default::default()
    };
    let agent = Agent::new(config).await.unwrap();

    let err = agent
        .chat_streaming(
            vec![Message::user("finish the answer")],
            None,
            ThinkingMode::Enabled,
            None,
        )
        .await
        .expect_err("a stream that closes without a terminal must not succeed");

    let text = format!("{err:#}");
    assert!(
        text.contains("accepted terminal indication"),
        "the failure must name the missing terminal, got: {text}"
    );
    assert!(
        err.downcast_ref::<crate::errors::ApiError>().is_some(),
        "the failure must be a typed ApiError (incomplete outcome), got: {text}"
    );
    server.await.unwrap();
}

#[tokio::test]
async fn stream_ending_with_finish_reason_but_no_done_is_complete() {
    // Clean-EOF providers that finish with a finish_reason chunk but send no
    // [DONE] sentinel are complete streams — the producer's collect() accepts
    // them, and the consumer must too (the terminal-indication guard accepts
    // either [DONE] or a provider finish_reason).
    const SSE: &str = "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"The complete answer\"},\"finish_reason\":null}]}\n\ndata: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n";
    let (endpoint, _, server) =
        crate::api::client::review_regressions::server(vec![(200, SSE)]).await;
    let config = crate::config::Config {
        endpoint,
        cache: crate::session::cache::LlmCacheConfig {
            enabled: false,
            ..Default::default()
        },
        ..Default::default()
    };
    let agent = Agent::new(config).await.unwrap();

    let (content, _reasoning, _tools) = agent
        .chat_streaming(
            vec![Message::user("finish the answer")],
            None,
            ThinkingMode::Enabled,
            None,
        )
        .await
        .expect("a finish_reason-without-[DONE] stream is complete");
    assert_eq!(content, "The complete answer");
    server.await.unwrap();
}

#[tokio::test]
async fn streaming_prompt_and_total_without_completion_does_not_double_count() {
    // If usage reports prompt=100, total=150 but omits completion, the ledger charges 150.
    // The agent falls back to measured output estimation for the completion tokens, but must
    // reconcile against the already-accounted total so it does NOT charge 150 + output (200),
    // which would stop prematurely at budget limits (AGENTS.md Rule 4).
    const SSE: &str = "data: {\"choices\":[{\"delta\":{\"content\":\"hello world generated by model\"}}]}\n\ndata: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":100,\"total_tokens\":150}}\n\n";
    let (endpoint, _, server) =
        crate::api::client::review_regressions::server(vec![(200, SSE)]).await;
    let mut config = crate::config::Config {
        endpoint,
        ..Default::default()
    };
    config.cache.enabled = false;
    config.agent.streaming = true;
    let mut agent = Agent::new(config).await.unwrap();
    agent.messages = vec![Message::user("generate text")];

    let resp = agent.get_assistant_step_response(false).await.unwrap();

    assert_eq!(resp.content, "hello world generated by model");
    let chat_meta = resp.metadata.expect("metadata should be captured");
    assert_eq!(chat_meta.prompt_tokens, Some(100));
    assert_eq!(chat_meta.completion_tokens, None);
    assert_eq!(chat_meta.total_tokens, Some(150));

    let usage = agent.cumulative_token_usage();
    assert_eq!(usage.input, 100);
    assert!(
        usage.output > 0,
        "output tokens should have measured estimate"
    );
    // Total must be 150 (the reported total that already accounts for output), NOT 150 + output.
    assert_eq!(
        usage.total, 150,
        "cumulative total must reconcile against reported total and not double-count: got {}",
        usage.total
    );
    assert_eq!(agent.run_summary().total_tokens, 150);
    server.await.unwrap();
}

/// Audit item 5 (review turn_0019: artifact elapsed_ms 879 ms for a 701 s
/// call). A stream whose headers arrive at once but whose body takes
/// `BODY_DELAY_MS` must report the WHOLE call as `elapsed_ms` — in the
/// metadata the turn artifact copies, in `llm_response_received` and in the
/// call shape the deadline forecast measures — with the header time as its
/// own, smaller field.
#[tokio::test]
async fn streamed_call_elapsed_is_the_whole_call_and_headers_time_is_separate() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    const BODY_DELAY_MS: u64 = 400;

    #[derive(Default)]
    struct Received(std::sync::Mutex<Vec<u64>>);
    impl super::super::progress::ProgressEmitter for Received {
        fn emit(&self, event: super::super::progress::ProgressEvent) {
            if let super::super::progress::ProgressEvent::LlmResponseReceived {
                elapsed_ms, ..
            } = event
            {
                self.0.lock().unwrap().push(elapsed_ms);
            }
        }
    }

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        loop {
            let mut chunk = [0; 8192];
            let n = socket.read(&mut chunk).await.unwrap();
            assert!(n > 0);
            request.extend_from_slice(&chunk[..n]);
            if let Some(split) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&request[..split]).to_lowercase();
                let length: usize = head
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length:"))
                    .map(|v| v.trim().parse().unwrap())
                    .unwrap_or(0);
                if request.len() >= split + 4 + length {
                    break;
                }
            }
        }
        socket
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n\
                  data: {\"choices\":[{\"delta\":{\"content\":\"part one \"}}]}\n\n",
            )
            .await
            .unwrap();
        socket.flush().await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(BODY_DELAY_MS)).await;
        socket
            .write_all(
                b"data: {\"choices\":[{\"delta\":{\"content\":\"part two\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":4,\"total_tokens\":14}}\n\n\
                  data: [DONE]\n\n",
            )
            .await
            .unwrap();
    });

    let mut config = crate::config::Config {
        endpoint,
        ..Default::default()
    };
    config.cache.enabled = false;
    let received = std::sync::Arc::new(Received::default());
    let agent = Agent::new(config)
        .await
        .unwrap()
        .with_progress_emitter(received.clone());
    let mut meta = crate::api::types::ChatMetadata::default();
    let (content, _, _) = agent
        .chat_streaming(
            vec![Message::user("say it")],
            None,
            ThinkingMode::Enabled,
            Some(&mut meta),
        )
        .await
        .expect("stream completes");
    server.await.unwrap();
    assert_eq!(content, "part one part two");

    let headers = meta
        .time_to_headers_ms
        .expect("a streamed call records its header time");
    assert!(
        meta.elapsed_ms >= BODY_DELAY_MS,
        "elapsed_ms must cover the body ({BODY_DELAY_MS} ms), got {}",
        meta.elapsed_ms
    );
    assert!(
        headers < BODY_DELAY_MS && headers <= meta.elapsed_ms,
        "headers arrived before the delayed body: {headers} vs {}",
        meta.elapsed_ms
    );
    assert_eq!(
        received.0.lock().unwrap().as_slice(),
        &[meta.elapsed_ms],
        "llm_response_received reports the same whole-call time"
    );
    let shape = agent.client.call_shapes().last().cloned().expect("shape");
    assert_eq!(
        shape.elapsed_ms, meta.elapsed_ms,
        "the deadline forecast measures the whole call"
    );
}

// --- Display filter: tool-call markup never reaches the terminal ---
// Live on 0.9.1 (qwen38-flash-next, XML tool calls inside content): a stray
// "</tool_call>" line was printed after every call, and Kimi
// `<|open|>tools…` markup was echoed verbatim.

/// Feed `chunks` through a fresh filter; returns (shown text, pieces).
fn run_filter(chunks: &[&str]) -> (String, Vec<DisplayPiece>) {
    let mut f = StreamDisplayFilter::default();
    let mut pieces = Vec::new();
    for c in chunks {
        pieces.extend(f.push(c));
    }
    pieces.extend(f.finish());
    let shown = pieces
        .iter()
        .filter_map(|p| match p {
            DisplayPiece::Text(t) => Some(t.as_str()),
            _ => None,
        })
        .collect::<String>();
    (shown, pieces)
}

/// Every split point of `raw` into two chunks, plus char-by-char.
fn all_chunkings(raw: &str) -> Vec<Vec<String>> {
    let mut out = vec![raw.chars().map(|c| c.to_string()).collect::<Vec<_>>()];
    for (i, _) in raw.char_indices() {
        out.push(vec![raw[..i].to_string(), raw[i..].to_string()]);
    }
    out
}

fn assert_shown_for_every_chunking(raw: &str, expected: &str) {
    for chunks in all_chunkings(raw) {
        let refs: Vec<&str> = chunks.iter().map(String::as_str).collect();
        let (shown, _) = run_filter(&refs);
        assert_eq!(shown, expected, "chunks: {chunks:?}");
    }
}

#[test]
fn display_filter_hides_a_whole_qwen_call_for_every_chunk_split() {
    let raw = "Reading it.\n<tool_call>\n<function=file_read>\n<parameter=path>\nsrc/lib.rs\n</parameter>\n</function>\n</tool_call>\nDone.";
    assert_shown_for_every_chunking(raw, "Reading it.\n\nDone.");
    let (_, pieces) = run_filter(&[raw]);
    assert!(pieces.contains(&DisplayPiece::ToolCall(Some("file_read".into()))));
}

#[test]
fn display_filter_drops_a_stray_closer_after_the_region() {
    // A `<tool>` block followed by the wrapper's closer, and a bare Qwen
    // call whose `<tool_call>` opener the model omitted: the observed leak.
    let raw = "a<tool>\n<name>file_read</name>\n</tool>\n</tool_call>b";
    assert_shown_for_every_chunking(raw, "a\nb");
    let raw = "x<function=file_read>\n<parameter=path>a.rs</parameter>\n</function>\n</tool_call>y";
    assert_shown_for_every_chunking(raw, "x\ny");
    // A doubled closer and a lone closer are dropped too.
    assert_shown_for_every_chunking("<tool_call>{}</tool_call></tool_call>ok", "ok");
    assert_shown_for_every_chunking("ok</tool_call>", "ok");
}

#[test]
fn display_filter_hides_kimi_tool_sections() {
    let raw = r#"I'll check.<|open|>tools<|sep|><|open|>call tool="git_diff" index="1"<|sep|><|close|>call<|sep|><|close|>tools<|sep|><|close|>message<|sep|>"#;
    assert_shown_for_every_chunking(raw, "I'll check.");
    let (_, pieces) = run_filter(&[raw]);
    assert!(pieces.contains(&DisplayPiece::ToolCall(Some("git_diff".into()))));
    // A bare call without the section wrapper.
    let raw = r#"Go <|open|>call tool="file_read" index="1"<|sep|><|open|>argument key="path" type="string"<|sep|>a.rs<|close|>argument<|close|>call"#;
    assert_shown_for_every_chunking(raw, "Go ");
}

#[test]
fn display_filter_routes_think_blocks_to_reasoning() {
    let (shown, pieces) = run_filter(&["<think>\nplan it\n</think>Answer"]);
    assert_eq!(shown, "Answer");
    assert_eq!(pieces[0], DisplayPiece::Think("plan it".into()));
    // A stray reasoning closer (the opener went to the reasoning channel).
    assert_shown_for_every_chunking("thought</think>Answer", "thoughtAnswer");
}

#[test]
fn display_filter_leaves_prose_and_near_miss_tags_alone() {
    // Text that merely starts like a tag is shown once it cannot be one.
    assert_shown_for_every_chunking("a < b and <tools> and <|x|>", "a < b and <tools> and <|x|>");
    // A trailing partial tag at end of stream is plain text after all.
    let (shown, _) = run_filter(&["see <tool"]);
    assert_eq!(shown, "see <tool");
    // An unclosed region stays hidden (the caller compares with what WAS shown).
    let (shown, _) = run_filter(&["pre<tool_call><function=x>"]);
    assert_eq!(shown, "pre");
}

#[test]
fn display_filter_region_state_is_observable() {
    let mut f = StreamDisplayFilter::default();
    f.push("x<think>abc");
    assert!(f.inside_think() && !f.inside_tool_call());
    f.push("</think><tool_call>{");
    assert!(f.inside_tool_call() && f.inside_region());
    f.push("}</tool_call>");
    assert!(!f.inside_region());
}

// ── Stray tool markup never reaches the display (0.9.1 TUI finding) ──

#[test]
fn orphan_close_tags_are_stripped_from_display_text() {
    assert_eq!(strip_orphan_close_tags("</tool_call>"), "");
    assert_eq!(
        strip_orphan_close_tags("Done.\n</tool_call>\n"),
        "Done.\n\n"
    );
    // Plain text passes through untouched (and unallocated).
    assert!(matches!(
        strip_orphan_close_tags("a < b"),
        std::borrow::Cow::Borrowed("a < b")
    ));
}

#[test]
fn partial_closing_tag_at_end_is_buffered() {
    // "</tool" + "_call>" split across chunks must not leak "</tool".
    assert!(has_partial_tag_at_end("text </tool"));
    assert!(has_partial_tag_at_end("text </think"));
    assert!(!has_partial_tag_at_end("text done."));
}

#[test]
fn visible_response_text_drops_markup_and_reasoning() {
    let content = "<think>plan it</think>Reading the file.\n<tool_call>{\"name\":\"file_read\"}</tool_call>\n</tool_call>";
    assert_eq!(visible_response_text(content), "Reading the file.");
    // An unterminated block hides the rest, as the stream filter does.
    assert_eq!(visible_response_text("Hi <tool_call>{\"a\":1"), "Hi");
    assert_eq!(visible_response_text("plain answer"), "plain answer");
}

#[test]
fn visible_response_text_strips_parameter_tags_and_malformed_xml() {
    let content = "<tool_call>\n<parameter=path>README.md</parameter>\n</tool_call>";
    assert_eq!(visible_response_text(content), "");
    let mixed = "Here is the summary.<tool_call><parameter=name>foo</parameter></tool_call>";
    assert_eq!(visible_response_text(mixed), "Here is the summary.");
}

#[test]
fn llm_cache_key_distinguishes_multimodal_content_hidden_by_display() {
    use crate::api::types::{ContentBlock, ImageUrl, MessageContent};

    let with_image = |url: &str| {
        let mut message = Message::user("");
        message.content = MessageContent::Blocks(vec![
            ContentBlock::Text {
                text: "describe this".into(),
            },
            ContentBlock::ImageUrl {
                image_url: ImageUrl {
                    url: url.into(),
                    detail: Some("high".into()),
                    measured_tokens: None,
                },
            },
            ContentBlock::Text {
                text: "include the background".into(),
            },
        ]);
        message
    };

    let first = Agent::llm_cache_request_key(
        "model",
        &[with_image("data:image/png;base64,AAAA")],
        &None,
        ThinkingMode::Enabled,
    )
    .unwrap();
    let second = Agent::llm_cache_request_key(
        "model",
        &[with_image("data:image/png;base64,BBBB")],
        &None,
        ThinkingMode::Enabled,
    )
    .unwrap();

    assert_ne!(first, second);
    assert!(first.contains("include the background"));
}

#[test]
fn display_filter_suppresses_functiongemma_thought_python_tag_and_mistral_tool_calls() {
    // 1. FunctionGemma <start_function_call>..<end_function_call>
    let fg = "Checking.\n<start_function_call>call:file_read{path:<escape>src/lib.rs<escape>}<end_function_call>\nDone.";
    assert_shown_for_every_chunking(fg, "Checking.\n\nDone.");
    let (_, pieces) = run_filter(&[fg]);
    assert!(pieces.contains(&DisplayPiece::ToolCall(Some("file_read".into()))));

    // 2. Gemma <thought>..</thought> routes to DisplayPiece::Think
    let (shown, think_pieces) = run_filter(&["<thought>\ninspect layout\n</thought>Ready."]);
    assert_eq!(shown, "Ready.");
    assert_eq!(
        think_pieces[0],
        DisplayPiece::Think("inspect layout".into())
    );

    // 3. Llama <|python_tag|>..<|eom_id|> and Mistral [TOOL_CALLS]..[/TOOL_CALLS]
    let py = "Run:<|python_tag|>{\"name\":\"shell_exec\",\"parameters\":{\"command\":\"ls\"}}<|eom_id|>ok";
    assert_shown_for_every_chunking(py, "Run:ok");
    let mistral = "Now:[TOOL_CALLS][{\"name\":\"git_status\",\"arguments\":{}}][/TOOL_CALLS]done";
    assert_shown_for_every_chunking(mistral, "Now:done");
}

#[tokio::test]
async fn chat_streaming_fails_on_prompt_floor_violation_even_without_meta_out() {
    use crate::errors::ApiError;
    use crate::testing::mock_api::MockLlmServer;

    let server = MockLlmServer::builder()
        .with_default_response(crate::testing::mock_api::MockResponse::Text(
            "shrunk prompt reply".to_string(),
        ))
        .with_usage(40, 8, 48)
        .build()
        .await;
    let mut config = crate::config::Config {
        endpoint: format!("{}/v1", server.url()),
        context_length: 65_536,
        max_tokens: 4_096,
        ..Default::default()
    };
    config.cache.enabled = false;
    let agent = Agent::new(config).await.unwrap();
    let large_messages = vec![Message::user(
        (0..1200)
            .map(|i| format!("context_chunk_{i} "))
            .collect::<String>(),
    )];

    // 1. Fails with PromptFloorViolation even when meta_out is None.
    let err_no_meta = agent
        .chat_streaming(large_messages.clone(), None, ThinkingMode::Disabled, None)
        .await
        .expect_err("chat_streaming must reject prompt-floor collapse when meta_out is None");
    assert!(
        matches!(
            err_no_meta.downcast_ref::<ApiError>(),
            Some(ApiError::PromptFloorViolation {
                effective_prompt_tokens: 40,
                ..
            })
        ),
        "expected PromptFloorViolation when meta_out is None, got: {err_no_meta:?}"
    );

    // 2. Retains telemetry in meta_out on failure when meta_out is Some.
    let mut meta = crate::api::types::ChatMetadata::default();
    let err_with_meta = agent
        .chat_streaming(
            large_messages,
            None,
            ThinkingMode::Disabled,
            Some(&mut meta),
        )
        .await
        .expect_err("chat_streaming must reject prompt-floor collapse when meta_out is Some");
    assert!(matches!(
        err_with_meta.downcast_ref::<ApiError>(),
        Some(ApiError::PromptFloorViolation {
            effective_prompt_tokens: 40,
            ..
        })
    ));
    assert_eq!(meta.prompt_floor_verified, Some(false));
    assert_eq!(meta.prompt_tokens, Some(40));

    server.stop().await;
}
