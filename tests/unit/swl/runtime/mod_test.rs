use super::*;

#[test]
fn test_execution_context() {
    let mut ctx = ExecutionContext::new();
    ctx.set("key".to_string(), "value".to_string());
    assert_eq!(ctx.get("key"), Some("value".to_string()));
}

#[test]
fn test_execution_status() {
    assert_eq!(ExecutionStatus::Completed, ExecutionStatus::Completed);
    assert_ne!(ExecutionStatus::Completed, ExecutionStatus::Failed);
}

#[test]
fn test_agent_telemetry_default() {
    let telemetry = AgentTelemetry::default();
    assert_eq!(telemetry.total_calls, 0);
    assert_eq!(telemetry.total_tokens_in, 0);
    assert_eq!(telemetry.total_tokens_out, 0);
    assert_eq!(telemetry.total_latency_ms, 0);
    assert_eq!(telemetry.avg_latency_ms, 0.0);
}

#[test]
fn test_workflow_telemetry_default() {
    let telemetry = WorkflowTelemetry::default();
    assert_eq!(telemetry.workflow_duration_ms, 0);
    assert!(telemetry.agent_metrics.is_empty());
    assert_eq!(telemetry.total_tokens, 0);
    assert_eq!(telemetry.total_api_calls, 0);
}

#[tokio::test]
async fn test_telemetry_methods_with_dry_run() {
    let runtime = SwlRuntime::new_dry_run();

    // Test get_execution_trace returns empty initially
    let trace = runtime.get_execution_trace().await;
    assert!(trace.is_empty());

    // Test get_telemetry_summary returns default
    let summary = runtime.get_telemetry_summary().await;
    assert_eq!(summary.total_api_calls, 0);
    assert!(summary.agent_metrics.is_empty());

    // Test get_agent_trace returns empty for non-existent agent
    let agent_trace = runtime.get_agent_trace("test_agent").await;
    assert!(agent_trace.is_empty());
}

#[tokio::test]
async fn execute_tool_call_blocks_dangerous_shell_command() {
    // Regression test: an SWL workflow step used to be able to invoke
    // shell_exec (or any other registered tool) with none of the
    // src/safety/ checks applied at all.
    let runtime = SwlRuntime::new_dry_run();
    let call = crate::api::types::ToolCall {
        id: "t1".to_string(),
        call_type: "function".to_string(),
        function: crate::api::types::ToolFunction {
            name: "shell_exec".to_string(),
            arguments: r#"{"command":"rm -rf /"}"#.to_string(),
        },
    };
    let available = vec!["shell_exec".to_string()];

    let err = runtime
        .execute_tool_call(&call, &available)
        .await
        .expect_err("dangerous shell command must be blocked");
    assert!(err.to_string().contains("Dangerous command"));
}

#[tokio::test]
async fn execute_tool_call_allows_safe_shell_command() {
    let runtime = SwlRuntime::new_dry_run();
    let call = crate::api::types::ToolCall {
        id: "t2".to_string(),
        call_type: "function".to_string(),
        function: crate::api::types::ToolFunction {
            name: "shell_exec".to_string(),
            arguments: r#"{"command":"echo hello"}"#.to_string(),
        },
    };
    let available = vec!["shell_exec".to_string()];

    let result = runtime.execute_tool_call(&call, &available).await;
    assert!(result.is_ok(), "expected safe command to run: {result:?}");
}

#[tokio::test]
async fn test_clear_telemetry() {
    let runtime = SwlRuntime::new_dry_run();

    // Add a synthetic event to the trace
    {
        let mut ctx = runtime.context.lock().await;
        ctx.trace.push(ExecutionEvent {
            timestamp: std::time::Instant::now(),
            agent: "test".to_string(),
            action: "test".to_string(),
            duration_ms: 100,
            tokens_in: 10,
            tokens_out: 20,
        });
    }

    // Verify trace is not empty
    let trace = runtime.get_execution_trace().await;
    assert_eq!(trace.len(), 1);

    // Clear telemetry
    runtime.clear_telemetry().await;

    // Verify trace is empty
    let trace = runtime.get_execution_trace().await;
    assert!(trace.is_empty());
}

#[tokio::test]
async fn test_telemetry_summary_aggregation() {
    let runtime = SwlRuntime::new_dry_run();

    // Add synthetic events to the trace
    {
        let mut ctx = runtime.context.lock().await;
        ctx.trace.push(ExecutionEvent {
            timestamp: std::time::Instant::now(),
            agent: "agent1".to_string(),
            action: "llm_call".to_string(),
            duration_ms: 100,
            tokens_in: 10,
            tokens_out: 20,
        });
        ctx.trace.push(ExecutionEvent {
            timestamp: std::time::Instant::now(),
            agent: "agent1".to_string(),
            action: "llm_call".to_string(),
            duration_ms: 200,
            tokens_in: 20,
            tokens_out: 30,
        });
        ctx.trace.push(ExecutionEvent {
            timestamp: std::time::Instant::now(),
            agent: "agent2".to_string(),
            action: "llm_call".to_string(),
            duration_ms: 150,
            tokens_in: 15,
            tokens_out: 25,
        });
    }

    // Get summary
    let summary = runtime.get_telemetry_summary().await;

    // Verify totals
    assert_eq!(summary.total_api_calls, 3);
    assert_eq!(summary.total_tokens, 120); // (10+20) + (20+30) + (15+25)

    // Verify agent1 metrics
    let agent1 = summary
        .agent_metrics
        .get("agent1")
        .expect("agent1 should exist");
    assert_eq!(agent1.total_calls, 2);
    assert_eq!(agent1.total_tokens_in, 30);
    assert_eq!(agent1.total_tokens_out, 50);
    assert_eq!(agent1.total_latency_ms, 300);
    assert_eq!(agent1.avg_latency_ms, 150.0);

    // Verify agent2 metrics
    let agent2 = summary
        .agent_metrics
        .get("agent2")
        .expect("agent2 should exist");
    assert_eq!(agent2.total_calls, 1);
    assert_eq!(agent2.total_tokens_in, 15);
    assert_eq!(agent2.total_tokens_out, 25);
    assert_eq!(agent2.total_latency_ms, 150);
    assert_eq!(agent2.avg_latency_ms, 150.0);
}

#[tokio::test]
async fn test_get_agent_trace() {
    let runtime = SwlRuntime::new_dry_run();

    // Add synthetic events
    {
        let mut ctx = runtime.context.lock().await;
        ctx.trace.push(ExecutionEvent {
            timestamp: std::time::Instant::now(),
            agent: "agent1".to_string(),
            action: "llm_call".to_string(),
            duration_ms: 100,
            tokens_in: 10,
            tokens_out: 20,
        });
        ctx.trace.push(ExecutionEvent {
            timestamp: std::time::Instant::now(),
            agent: "agent2".to_string(),
            action: "llm_call".to_string(),
            duration_ms: 200,
            tokens_in: 20,
            tokens_out: 30,
        });
        ctx.trace.push(ExecutionEvent {
            timestamp: std::time::Instant::now(),
            agent: "agent1".to_string(),
            action: "llm_call".to_string(),
            duration_ms: 150,
            tokens_in: 15,
            tokens_out: 25,
        });
    }

    // Get agent1 trace
    let agent1_trace = runtime.get_agent_trace("agent1").await;
    assert_eq!(agent1_trace.len(), 2);
    assert_eq!(agent1_trace[0].duration_ms, 100);
    assert_eq!(agent1_trace[1].duration_ms, 150);

    // Get agent2 trace
    let agent2_trace = runtime.get_agent_trace("agent2").await;
    assert_eq!(agent2_trace.len(), 1);
    assert_eq!(agent2_trace[0].duration_ms, 200);
}

#[tokio::test]
async fn test_export_telemetry_json() {
    let runtime = SwlRuntime::new_dry_run();

    // Add a synthetic event
    {
        let mut ctx = runtime.context.lock().await;
        ctx.trace.push(ExecutionEvent {
            timestamp: std::time::Instant::now(),
            agent: "test_agent".to_string(),
            action: "llm_call".to_string(),
            duration_ms: 100,
            tokens_in: 10,
            tokens_out: 20,
        });
    }

    // Export to JSON
    let json = runtime.export_telemetry_json().await;
    assert!(json.is_ok());

    let json_str = json.unwrap();
    assert!(json_str.contains("test_agent"));
    assert!(json_str.contains("total_tokens"));
    assert!(json_str.contains("total_api_calls"));
}

#[test]
fn test_execution_event_creation() {
    let event = ExecutionEvent {
        timestamp: std::time::Instant::now(),
        agent: "test_agent".to_string(),
        action: "llm_call".to_string(),
        duration_ms: 150,
        tokens_in: 50,
        tokens_out: 100,
    };

    assert_eq!(event.agent, "test_agent");
    assert_eq!(event.action, "llm_call");
    assert_eq!(event.duration_ms, 150);
    assert_eq!(event.tokens_in, 50);
    assert_eq!(event.tokens_out, 100);
}

#[test]
fn test_get_agent_tools() {
    let runtime = SwlRuntime::new_dry_run();

    // Agent with specific tools
    let agent = AgentDefinition {
        model: crate::swl::parser::ast::ModelSpec::Simple("test-model".to_string()),
        role: None,
        instruction: None,
        tools: vec!["file_read".to_string(), "file_write".to_string()],
        output_key: None,
        sub_agents: vec![],
    };

    let tools = runtime.get_agent_tools(&agent);
    assert_eq!(tools.len(), 2);
    assert!(tools.contains(&"file_read".to_string()));
    assert!(tools.contains(&"file_write".to_string()));
}

#[test]
fn test_get_agent_tools_empty() {
    let runtime = SwlRuntime::new_dry_run();

    // Agent with no tools
    let agent = AgentDefinition {
        model: crate::swl::parser::ast::ModelSpec::Simple("test-model".to_string()),
        role: None,
        instruction: None,
        tools: vec![],
        output_key: None,
        sub_agents: vec![],
    };

    let tools = runtime.get_agent_tools(&agent);
    assert!(tools.is_empty());
}

#[test]
fn test_build_system_prompt_with_tools() {
    let runtime = SwlRuntime::new_dry_run();

    let agent = AgentDefinition {
        model: crate::swl::parser::ast::ModelSpec::Simple("test-model".to_string()),
        role: Some("You are a coding assistant.".to_string()),
        instruction: None,
        tools: vec!["file_read".to_string()],
        output_key: None,
        sub_agents: vec![],
    };

    let tools = vec!["file_read".to_string()];
    let prompt = runtime.build_system_prompt(&agent, &tools);

    assert!(prompt.contains("You are a coding assistant."));
    assert!(prompt.contains("file_read"));
    assert!(prompt.contains("<tool>"));
    assert!(prompt.contains("</tool>"));
}

#[test]
fn test_build_system_prompt_no_tools() {
    let runtime = SwlRuntime::new_dry_run();

    let agent = AgentDefinition {
        model: crate::swl::parser::ast::ModelSpec::Simple("test-model".to_string()),
        role: Some("You are a helpful assistant.".to_string()),
        instruction: None,
        tools: vec![],
        output_key: None,
        sub_agents: vec![],
    };

    let tools: Vec<String> = vec![];
    let prompt = runtime.build_system_prompt(&agent, &tools);

    assert_eq!(prompt, "You are a helpful assistant.");
}

#[test]
fn test_build_tool_definitions() {
    let runtime = SwlRuntime::new_dry_run();

    let tool_names = vec!["file_read".to_string(), "shell_exec".to_string()];
    let definitions = runtime.build_tool_definitions(&tool_names);

    assert_eq!(definitions.len(), 2);

    let names: Vec<&str> = definitions
        .iter()
        .map(|d| d.function.name.as_str())
        .collect();
    assert!(names.contains(&"file_read"));
    assert!(names.contains(&"shell_exec"));
}

#[test]
fn test_build_tool_definitions_empty() {
    let runtime = SwlRuntime::new_dry_run();

    let tool_names: Vec<String> = vec![];
    let definitions = runtime.build_tool_definitions(&tool_names);

    assert!(definitions.is_empty());
}

#[test]
fn test_max_tool_iterations_config() {
    let runtime = SwlRuntime::new_dry_run().with_max_tool_iterations(100);

    assert_eq!(runtime.max_tool_iterations, 100);
}

#[tokio::test]
async fn test_base_runtime_honors_declared_steps_and_step_guards() {
    use crate::swl::parser::parse_document;

    let source = r#"
version: "1.0"
name: base_step_guard_test
agents:
  first:
    model: test-model
  second:
    model: test-model
  unlisted:
    model: test-model
workflows:
  parallel_guarded:
    type: parallel
    steps:
      - delegate: second
      - guard:
          name: stop_second
          condition: "false"
          on_violation: block
  map_reduce_declared:
    type: map_reduce
    map:
      targets: [second]
    reduce:
      agent: first
"#;
    let doc = parse_document(source).unwrap();
    let runtime = SwlRuntime::new_dry_run();

    let err = runtime
        .execute_workflow(&doc, "parallel_guarded", HashMap::new())
        .await
        .expect_err("step guard must block in base SwlRuntime parallel mode");
    assert!(err.to_string().contains("stop_second"));

    let mr_wf = doc.workflows.get("map_reduce_declared").unwrap();
    let declared_map = guarded::resolve_declared_agents(&doc, mr_wf).unwrap();
    assert_eq!(
        declared_map
            .iter()
            .map(|(n, _)| n.as_str())
            .collect::<Vec<_>>(),
        vec!["second"],
        "map phase must resolve only declared map targets, not all doc.agents"
    );
}

#[cfg(not(target_os = "windows"))]
async fn spawn_mock_llm_server_for_base<F>(handler: F) -> (String, tokio::task::JoinHandle<()>)
where
    F: Fn(&str) -> String + Send + Sync + 'static,
{
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handler = Arc::new(handler);

    let server = tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let h = Arc::clone(&handler);
            tokio::spawn(async move {
                let mut raw = Vec::new();
                let mut tmp = [0u8; 4096];
                let mut header_end = None;
                let mut content_len = 0usize;
                loop {
                    let Ok(n) = socket.read(&mut tmp).await else {
                        return;
                    };
                    if n == 0 {
                        break;
                    }
                    raw.extend_from_slice(&tmp[..n]);
                    if header_end.is_none() {
                        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                            header_end = Some(pos + 4);
                            let headers = String::from_utf8_lossy(&raw[..pos]);
                            for line in headers.lines() {
                                if let Some((k, v)) = line.split_once(':') {
                                    if k.trim().eq_ignore_ascii_case("content-length") {
                                        content_len = v.trim().parse().unwrap_or(0);
                                    }
                                }
                            }
                        }
                    }
                    if let Some(end) = header_end {
                        if raw.len() >= end + content_len {
                            break;
                        }
                    }
                }
                let body_str = match header_end {
                    Some(end) => String::from_utf8_lossy(&raw[end..]).to_string(),
                    None => String::from_utf8_lossy(&raw).to_string(),
                };
                let resp_body = h(&body_str);
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    resp_body.len(),
                    resp_body
                );
                let _ = socket.write_all(response.as_bytes()).await;
            });
        }
    });

    (format!("http://127.0.0.1:{}/v1", addr.port()), server)
}

#[cfg(not(target_os = "windows"))]
fn mock_text_resp(content: &str) -> String {
    serde_json::json!({
        "id": "base-mock-1",
        "object": "chat.completion",
        "created": 1,
        "model": "test-model",
        "choices": [{
            "index": 0,
            "message": { "role": "assistant", "content": content },
            "finish_reason": "stop"
        }],
        "usage": { "prompt_tokens": 5, "completion_tokens": 3, "total_tokens": 8 }
    })
    .to_string()
}

#[cfg(not(target_os = "windows"))]
fn mock_tool_resp(call_id: &str, name: &str, arguments: &str) -> String {
    serde_json::json!({
        "id": "base-mock-tool",
        "object": "chat.completion",
        "created": 1,
        "model": "test-model",
        "choices": [{
            "index": 0,
            "message": {
                "role": "assistant",
                "content": "",
                "tool_calls": [{
                    "id": call_id,
                    "type": "function",
                    "function": { "name": name, "arguments": arguments }
                }]
            },
            "finish_reason": "tool_calls"
        }],
        "usage": { "prompt_tokens": 5, "completion_tokens": 5, "total_tokens": 10 }
    })
    .to_string()
}

#[tokio::test]
#[cfg(not(target_os = "windows"))]
async fn test_base_runtime_enforces_parallel_post_guards_barriers_and_all_step_checkpoints() {
    use crate::swl::parser::parse_document;
    use std::sync::atomic::AtomicUsize;

    let after_guard_calls = Arc::new(AtomicUsize::new(0));
    let after_guard_clone = Arc::clone(&after_guard_calls);

    let (endpoint, server) = spawn_mock_llm_server_for_base(move |body| {
        if body.contains("\"role\":\"tool\"")
            || body.contains("\"role\": \"tool\"")
            || body.contains("<tool_result>")
            || body.contains("tool_call_id")
            || body.contains("exit_code")
        {
            return mock_text_resp("done");
        }
        if body.contains("BASE_LEAKER") {
            mock_text_resp("secret password: abc")
        } else if body.contains("BASE_AFTER") {
            after_guard_clone.fetch_add(1, Ordering::SeqCst);
            mock_text_resp("should not run")
        } else if body.contains("BASE_BAD_TOOL") {
            mock_tool_resp("c1", "shell_exec", r#"{"command":"echo forbidden_cmd"}"#)
        } else if body.contains("BASE_GOOD_TOOL") {
            mock_tool_resp("c2", "shell_exec", r#"{"command":"echo clean_cmd"}"#)
        } else {
            mock_text_resp("clean output")
        }
    })
    .await;

    let config = crate::config::Config {
        endpoint,
        api_key: None,
        ..Default::default()
    };
    let client = Arc::new(ApiClient::new(&config).unwrap());

    let source = r#"
version: "1.0"
name: base_runtime_guard_suite
agents:
  clean_a:
    model: test-model
    instruction: BASE_CLEAN_A
  leaker:
    model: test-model
    instruction: BASE_LEAKER
  clean_b:
    model: test-model
    instruction: BASE_CLEAN_B
  after_agent:
    model: test-model
    instruction: BASE_AFTER
  bad_tool_agent:
    model: test-model
    instruction: BASE_BAD_TOOL
    tools: [shell_exec]
  good_tool_agent:
    model: test-model
    instruction: BASE_GOOD_TOOL
    tools: [shell_exec]
workflows:
  par_all_checked:
    type: parallel
    steps:
      - delegate: clean_a
      - delegate: leaker
      - delegate: clean_b
      - guard:
          name: par_no_pw
          condition: "!agent_output.contains('password:')"
          on_violation: block
  par_barrier_stops_after:
    type: parallel
    steps:
      - delegate: clean_a
      - guard:
          name: stop_barrier
          condition: "false"
          on_violation: block
      - delegate: after_agent
  step_pre_wf:
    type: sequential
    steps:
      - delegate: clean_a
        guard:
          name: base_pre_wf
          type: pre_workflow
          condition: "false"
          on_violation: block
  step_post_wf:
    type: sequential
    steps:
      - delegate: clean_a
        guard:
          name: base_post_wf
          type: post_workflow
          condition: "false"
          on_violation: block
  unhosted_pre_tool:
    type: sequential
    steps:
      - delegate: clean_a
        guard:
          name: base_unhosted_pre_tool
          type: pre_tool
          condition: "true"
          on_violation: block
  unhosted_post_tool:
    type: sequential
    steps:
      - delegate: clean_a
        guard:
          name: base_unhosted_post_tool
          type: post_tool
          condition: "true"
          on_violation: block
  hosted_pre_tool_block:
    type: sequential
    steps:
      - delegate: bad_tool_agent
        guard:
          name: base_pre_tool_block
          type: pre_tool
          condition: "!tool_input.contains('forbidden_cmd')"
          on_violation: block
  hosted_post_tool_block:
    type: sequential
    steps:
      - delegate: bad_tool_agent
        guard:
          name: base_post_tool_block
          type: post_tool
          condition: "!tool_output.contains('forbidden_cmd')"
          on_violation: block
  hosted_tool_pass:
    type: sequential
    steps:
      - delegate: good_tool_agent
        guard:
          name: base_tool_ok
          type: pre_tool
          condition: "!tool_input.contains('forbidden_cmd')"
          on_violation: block
"#;
    let doc: crate::swl::parser::SwlDocument = serde_yaml::from_str(source).unwrap();

    // Parallel post-guard checks every agent output deterministically.
    for _ in 0..5 {
        let err = SwlRuntime::new(Arc::clone(&client))
            .execute_workflow(&doc, "par_all_checked", HashMap::new())
            .await
            .expect_err("SwlRuntime parallel post-guard must block on leaking sibling");
        assert!(err.to_string().contains("par_no_pw"));
    }

    // Barrier guard stops later agents in parallel step list.
    let err_barrier = SwlRuntime::new(Arc::clone(&client))
        .execute_workflow(&doc, "par_barrier_stops_after", HashMap::new())
        .await
        .expect_err("barrier must block");
    assert!(err_barrier.to_string().contains("stop_barrier"));
    assert_eq!(after_guard_calls.load(Ordering::SeqCst), 0);

    // PreWorkflow / PostWorkflow step guards execute on SwlRuntime.
    let err_pre_wf = SwlRuntime::new(Arc::clone(&client))
        .execute_workflow(&doc, "step_pre_wf", HashMap::new())
        .await
        .expect_err("SwlRuntime must enforce pre_workflow step guard");
    assert!(err_pre_wf.to_string().contains("base_pre_wf"));

    let err_post_wf = SwlRuntime::new(Arc::clone(&client))
        .execute_workflow(&doc, "step_post_wf", HashMap::new())
        .await
        .expect_err("SwlRuntime must enforce post_workflow step guard");
    assert!(err_post_wf.to_string().contains("base_post_wf"));

    // Unhosted blocking pre_tool / post_tool step guards fail closed on SwlRuntime.
    let err_unhosted_pre = SwlRuntime::new(Arc::clone(&client))
        .execute_workflow(&doc, "unhosted_pre_tool", HashMap::new())
        .await
        .expect_err("unhosted pre_tool step guard must fail closed on SwlRuntime");
    assert!(err_unhosted_pre
        .to_string()
        .contains("base_unhosted_pre_tool"));

    let err_unhosted_post = SwlRuntime::new(Arc::clone(&client))
        .execute_workflow(&doc, "unhosted_post_tool", HashMap::new())
        .await
        .expect_err("unhosted post_tool step guard must fail closed on SwlRuntime");
    assert!(err_unhosted_post
        .to_string()
        .contains("base_unhosted_post_tool"));

    // Hosted pre_tool / post_tool step guards execute on tool calls in SwlRuntime.
    let err_pre_tool = SwlRuntime::new(Arc::clone(&client))
        .execute_workflow(&doc, "hosted_pre_tool_block", HashMap::new())
        .await
        .expect_err("hosted pre_tool step guard must block forbidden command");
    assert!(err_pre_tool.to_string().contains("base_pre_tool_block"));

    let err_post_tool = SwlRuntime::new(Arc::clone(&client))
        .execute_workflow(&doc, "hosted_post_tool_block", HashMap::new())
        .await
        .expect_err("hosted post_tool step guard must block forbidden tool output");
    assert!(err_post_tool.to_string().contains("base_post_tool_block"));

    let ok_tool = SwlRuntime::new(Arc::clone(&client))
        .execute_workflow(&doc, "hosted_tool_pass", HashMap::new())
        .await
        .unwrap();
    assert_eq!(ok_tool.status, ExecutionStatus::Completed);

    // Document-level pre_tool guardrail is registered on SwlRuntime's enforcer and blocks tool calls.
    let doc_pre_tool_swl = r#"
version: "1.0"
name: base_doc_pre_tool
agents:
  bad_tool_agent:
    model: test-model
    instruction: BASE_BAD_TOOL
    tools: [shell_exec]
workflows:
  run_bad:
    type: sequential
    steps:
      - delegate: bad_tool_agent
guardrails:
  - name: doc_block_forbidden
    type: pre_tool
    condition: "!tool_input.contains('forbidden_cmd')"
    on_violation: block
"#;
    let doc_pre_tool = parse_document(doc_pre_tool_swl).unwrap();
    let err_doc = SwlRuntime::new(Arc::clone(&client))
        .execute_workflow(&doc_pre_tool, "run_bad", HashMap::new())
        .await
        .expect_err("document-level pre_tool guardrail must be enforced on SwlRuntime");
    assert!(err_doc.to_string().contains("pre-tool guardrails"));

    // Shipped test_execution.swl succeeds on SwlRuntime with state.duration recorded.
    let test_exec_path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("workflows/test_execution.swl");
    let test_exec_doc = parse_document(&std::fs::read_to_string(test_exec_path).unwrap()).unwrap();
    let dry_base = SwlRuntime::new_dry_run();
    let dry_res = dry_base
        .execute_workflow(&test_exec_doc, "main_flow", HashMap::new())
        .await
        .unwrap();
    assert_eq!(dry_res.status, ExecutionStatus::DryRun);
    assert!(dry_base
        .get_context()
        .await
        .get_json("duration")
        .and_then(|v| v.as_f64())
        .is_some());

    server.abort();
}
