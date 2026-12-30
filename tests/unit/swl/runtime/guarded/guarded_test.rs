use super::*;

#[tokio::test]
async fn test_guarded_runtime_creation() {
    let runtime = GuardedSwlRuntime::new_dry_run();
    // Should create without panicking
    let telemetry = runtime.get_guardrail_telemetry().await;
    assert!(telemetry.is_empty());
}

#[test]
fn test_runtime_builder() {
    let runtime = GuardedRuntimeBuilder::new()
        .with_dry_run()
        .with_verbose_guardrails()
        .build();
    // Should create without panicking
}

#[test]
fn test_clone_preserves_real_base_runtime() {
    // Regression: clone() used to swap in `SwlRuntime::new_dry_run()`, so
    // guarded parallel and map-reduce workflows returned `[DRY-RUN]`
    // placeholder strings from every spawned agent while reporting
    // `ExecutionStatus::Completed`.
    let client = Arc::new(ApiClient::new(&crate::config::Config::default()).unwrap());
    let runtime = GuardedSwlRuntime::new(client).with_max_tool_iterations(7);

    let cloned = runtime.clone();

    assert!(
        !cloned.base.dry_run,
        "cloning a live runtime must not produce a dry-run base"
    );
    assert_eq!(cloned.base.max_tool_iterations, 7);
    assert!(Arc::ptr_eq(&cloned.enforcer, &runtime.enforcer));
    assert!(Arc::ptr_eq(
        &cloned.current_workflow,
        &runtime.current_workflow
    ));
}

#[test]
fn test_clone_preserves_dry_run_base() {
    let runtime = GuardedSwlRuntime::new_dry_run();
    assert!(
        runtime.clone().base.dry_run,
        "cloning a dry-run runtime must stay dry-run"
    );
}

#[test]
fn test_condition_result_is_true_exact_matching() {
    assert!(condition_result_is_true("true"));
    assert!(condition_result_is_true("TRUE"));
    assert!(condition_result_is_true("  true \n"));
    assert!(condition_result_is_true("yes"));
    assert!(condition_result_is_true("1"));

    // Substring matches must NOT count (the old code used
    // `contains("true")`, so these all incorrectly ran the branch).
    assert!(!condition_result_is_true("untrue"));
    assert!(!condition_result_is_true("true_value"));
    assert!(!condition_result_is_true("The answer is true."));
    assert!(!condition_result_is_true("false"));
    assert!(!condition_result_is_true(""));
}

fn test_agent() -> AgentDefinition {
    AgentDefinition {
        model: crate::swl::parser::ast::ModelSpec::Simple("test-model".to_string()),
        role: None,
        instruction: None,
        tools: vec![],
        output_key: None,
        sub_agents: vec![],
    }
}

fn test_doc() -> SwlDocument {
    let mut agents = std::collections::BTreeMap::new();
    agents.insert("mapper".to_string(), test_agent());
    agents.insert("reducer".to_string(), test_agent());

    SwlDocument {
        version: "1.0".to_string(),
        name: "test".to_string(),
        description: None,
        metadata: None,
        agents,
        workflows: std::collections::BTreeMap::new(),
        guardrails: vec![],
        telemetry: None,
        dashboard: None,
        state: None,
    }
}

#[test]
fn test_select_reduce_agent_honors_declared_agent() {
    // Regression: the guarded map-reduce ignored the declared reduce
    // agent and always used the document's last agent.
    let doc = test_doc();
    let workflow = WorkflowDefinition {
        workflow_type: WorkflowType::MapReduce,
        description: None,
        steps: vec![],
        map: None,
        reduce: Some(ReduceStage::Aggregate(
            crate::swl::parser::ast::AggregateStage {
                agent: "reducer".to_string(),
                instruction: None,
                inputs: vec![],
            },
        )),
        merge: None,
        budget: Default::default(),
    };

    assert_eq!(
        select_reduce_agent(&workflow, &doc).as_deref(),
        Some("reducer")
    );
}

#[test]
fn test_select_reduce_agent_code_returns_none_honestly() {
    let doc = test_doc();
    let workflow = WorkflowDefinition {
        workflow_type: WorkflowType::MapReduce,
        description: None,
        steps: vec![],
        map: None,
        reduce: Some(ReduceStage::Code(crate::swl::parser::ast::CodeBlock {
            language: crate::swl::parser::ast::CodeLanguage::Rust,
            code: "true".to_string(),
        })),
        merge: None,
        budget: Default::default(),
    };

    assert_eq!(select_reduce_agent(&workflow, &doc), None);
}

#[test]
fn test_select_reduce_agent_none_without_reduce_stage() {
    let doc = test_doc();
    let workflow = WorkflowDefinition {
        workflow_type: WorkflowType::MapReduce,
        description: None,
        steps: vec![],
        map: None,
        reduce: None,
        merge: None,
        budget: Default::default(),
    };

    assert_eq!(select_reduce_agent(&workflow, &doc), None);
}

#[tokio::test]
async fn test_collect_agent_outputs_success() {
    let a: tokio::task::JoinHandle<crate::errors::Result<(String, String)>> =
        tokio::spawn(async { Ok(("a".to_string(), "1".to_string())) });
    let b: tokio::task::JoinHandle<crate::errors::Result<(String, String)>> =
        tokio::spawn(async { Ok(("b".to_string(), "2".to_string())) });

    let outputs = collect_agent_outputs(vec![a, b]).await.unwrap();
    assert_eq!(outputs.len(), 2);
    assert_eq!(outputs.get("a").map(String::as_str), Some("1"));
    assert_eq!(outputs.get("b").map(String::as_str), Some("2"));
}

#[tokio::test]
async fn test_collect_agent_outputs_propagates_agent_errors() {
    let failing: tokio::task::JoinHandle<crate::errors::Result<(String, String)>> =
        tokio::spawn(async { Err(SelfwareError::Internal("agent exploded".to_string())) });

    let result = collect_agent_outputs(vec![failing]).await;
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("agent exploded"));
}

#[tokio::test]
async fn test_collect_agent_outputs_propagates_panics() {
    // Regression: a panicked agent task was logged and dropped, and the
    // workflow went on to report Completed with partial outputs.
    let ok: tokio::task::JoinHandle<crate::errors::Result<(String, String)>> =
        tokio::spawn(async { Ok(("good".to_string(), "out".to_string())) });
    let panicky: tokio::task::JoinHandle<crate::errors::Result<(String, String)>> =
        tokio::spawn(async {
            panic!("boom");
        });

    let result = collect_agent_outputs(vec![ok, panicky]).await;
    let err = result.expect_err("a panicked agent task must fail the workflow");
    assert!(
        err.to_string().contains("panicked"),
        "unexpected error: {}",
        err
    );
}

#[tokio::test]
async fn test_guarded_runtime_honors_declared_steps_and_blocks_on_step_guards() {
    use crate::swl::parser::parse_document;

    let source = r#"
version: "1.0"
name: step_guard_test
agents:
  alpha:
    model: test-model
  beta:
    model: test-model
  unused_agent:
    model: test-model
workflows:
  par_guarded:
    type: parallel
    steps:
      - delegate: beta
      - delegate: alpha
      - guard:
          name: block_alpha
          condition: "false"
          on_violation: BLOCK
  par_subset:
    type: parallel
    steps:
      - delegate: beta
  cond_guarded:
    type: conditional
    steps:
      - guard:
          name: block_cond
          condition: "false"
          on_violation: block
      - delegate: alpha
      - delegate: beta
"#;
    let doc = parse_document(source).unwrap();
    let runtime = GuardedSwlRuntime::new_dry_run();

    // Parallel workflow with a failing step-level BLOCK guard must fail closed.
    let err = runtime
        .execute_workflow(&doc, "par_guarded", HashMap::new())
        .await
        .expect_err("step-level block guard must stop parallel workflow");
    assert!(
        err.to_string().contains("block_alpha"),
        "expected step guard name in error, got: {err}"
    );

    // Parallel workflow declaring only `beta` must NOT execute `alpha` or `unused_agent`.
    let res = runtime
        .execute_workflow(&doc, "par_subset", HashMap::new())
        .await
        .unwrap();
    assert_eq!(res.status, ExecutionStatus::DryRun);
    assert_eq!(res.outputs.len(), 1);
    assert!(res.outputs.contains_key("beta"));
    assert!(!res.outputs.contains_key("unused_agent"));

    // Conditional workflow must enforce step guard on declared condition agent.
    let cond_err = runtime
        .execute_workflow(&doc, "cond_guarded", HashMap::new())
        .await
        .expect_err("step guard on conditional workflow must block");
    assert!(cond_err.to_string().contains("block_cond"));
}

async fn spawn_mock_llm_server<F>(handler: F) -> (String, tokio::task::JoinHandle<()>)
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

fn chat_text_response(content: &str) -> String {
    serde_json::json!({
        "id": "mock-1",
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
fn chat_tool_call_response(call_id: &str, name: &str, arguments: &str) -> String {
    serde_json::json!({
        "id": "mock-tool-1",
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
                    "function": {
                        "name": name,
                        "arguments": arguments
                    }
                }]
            },
            "finish_reason": "tool_calls"
        }],
        "usage": { "prompt_tokens": 5, "completion_tokens": 5, "total_tokens": 10 }
    })
    .to_string()
}

#[tokio::test]
async fn test_parallel_post_guard_inspects_every_agent_and_blocks_later_agents() {
    use crate::swl::parser::parse_document;
    use std::sync::atomic::AtomicUsize;

    let after_guard_calls = Arc::new(AtomicUsize::new(0));
    let after_guard_clone = Arc::clone(&after_guard_calls);

    let (endpoint, server) = spawn_mock_llm_server(move |body| {
        if body.contains("INST_LEAKER") {
            chat_text_response("found secret password: leaked_value")
        } else if body.contains("INST_AFTER") {
            after_guard_clone.fetch_add(1, Ordering::SeqCst);
            chat_text_response("after guard ran")
        } else {
            chat_text_response("completely clean agent output")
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
name: parallel_guard_all_agents
agents:
  clean_a:
    model: test-model
    instruction: INST_CLEAN_A
  leaker:
    model: test-model
    instruction: INST_LEAKER
  clean_b:
    model: test-model
    instruction: INST_CLEAN_B
  after_agent:
    model: test-model
    instruction: INST_AFTER
workflows:
  par_leaker_mid:
    type: parallel
    steps:
      - delegate: clean_a
      - delegate: leaker
      - delegate: clean_b
      - guard:
          name: no_password_leak
          condition: "!agent_output.contains('password:')"
          on_violation: block
  nested_par_then_seq_guard:
    type: sequential
    steps:
      - parallel:
          branches:
            - delegate: clean_a
            - delegate: clean_b
            - delegate: leaker
      - guard:
          name: seq_no_password_leak
          condition: "!agent_output.contains('password:')"
          on_violation: block
  par_barrier_blocks_subsequent:
    type: parallel
    steps:
      - delegate: clean_a
      - guard:
          name: mid_barrier
          condition: "false"
          on_violation: block
      - delegate: after_agent
"#;
    let doc = parse_document(source).unwrap();

    // Parallel post-guard must deterministically catch the leaking sibling every time.
    for _ in 0..5 {
        let runtime = GuardedSwlRuntime::new(Arc::clone(&client));
        let err = runtime
            .execute_workflow(&doc, "par_leaker_mid", HashMap::new())
            .await
            .expect_err("parallel post-guard must block when any parallel agent leaks password:");
        assert!(err.to_string().contains("no_password_leak"));
    }

    // Nested parallel branch -> following sequential guard must inspect every branch output.
    for _ in 0..5 {
        let runtime = GuardedSwlRuntime::new(Arc::clone(&client));
        let err = runtime
            .execute_workflow(&doc, "nested_par_then_seq_guard", HashMap::new())
            .await
            .expect_err("sequential guard after nested parallel must inspect all branch outputs");
        assert!(err.to_string().contains("seq_no_password_leak"));
    }

    // Agents declared after a blocking standalone guard in a parallel step list must NOT start.
    let runtime = GuardedSwlRuntime::new(Arc::clone(&client));
    let err = runtime
        .execute_workflow(&doc, "par_barrier_blocks_subsequent", HashMap::new())
        .await
        .expect_err("blocking barrier guard must fail parallel workflow");
    assert!(err.to_string().contains("mid_barrier"));
    assert_eq!(
        after_guard_calls.load(Ordering::SeqCst),
        0,
        "agent declared after blocking guard must never be started"
    );

    server.abort();
}

#[tokio::test]
#[cfg(not(target_os = "windows"))]
async fn test_step_guards_run_at_declared_checkpoints_and_fail_closed_when_unhosted() {
    let (endpoint, server) = spawn_mock_llm_server(move |body| {
        // Second turn (after tool response) returns final text regardless of
        // native (`"role":"tool"`) or XML (`<tool_result>`) wire format.
        if body.contains("\"role\":\"tool\"")
            || body.contains("\"role\": \"tool\"")
            || body.contains("<tool_result>")
            || body.contains("tool_call_id")
            || body.contains("exit_code")
        {
            return chat_text_response("tool step completed");
        }
        if body.contains("INST_CALL_FORBIDDEN_TOOL") {
            chat_tool_call_response(
                "call-1",
                "shell_exec",
                r#"{"command":"echo forbidden_arg"}"#,
            )
        } else if body.contains("INST_CALL_SAFE_TOOL") {
            chat_tool_call_response("call-2", "shell_exec", r#"{"command":"echo safe_arg"}"#)
        } else if body.contains("INST_CALL_LEAK_TOOL") {
            chat_tool_call_response(
                "call-3",
                "shell_exec",
                r#"{"command":"echo leaked_token_xyz"}"#,
            )
        } else {
            chat_text_response("plain text response with no tool calls")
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
name: all_checkpoints_test
agents:
  plain_agent:
    model: test-model
    instruction: INST_PLAIN
  forbidden_tool_agent:
    model: test-model
    instruction: INST_CALL_FORBIDDEN_TOOL
    tools: [shell_exec]
  safe_tool_agent:
    model: test-model
    instruction: INST_CALL_SAFE_TOOL
    tools: [shell_exec]
  leak_tool_agent:
    model: test-model
    instruction: INST_CALL_LEAK_TOOL
    tools: [shell_exec]
workflows:
  step_pre_wf_blocks:
    type: sequential
    steps:
      - delegate: plain_agent
        guard:
          name: step_pre_wf
          type: pre_workflow
          condition: "false"
          on_violation: block
  step_post_wf_blocks:
    type: sequential
    steps:
      - delegate: plain_agent
        guard:
          name: step_post_wf
          type: post_workflow
          condition: "false"
          on_violation: block
  unhosted_pre_tool_blocks:
    type: sequential
    steps:
      - delegate: plain_agent
        guard:
          name: require_pre_tool
          type: pre_tool
          condition: "!tool_input.contains('forbidden_arg')"
          on_violation: block
  unhosted_post_tool_blocks:
    type: sequential
    steps:
      - delegate: plain_agent
        guard:
          name: require_post_tool
          type: post_tool
          condition: "!tool_output.contains('leaked_token')"
          on_violation: block
  hosted_pre_tool_blocks_bad:
    type: sequential
    steps:
      - delegate: forbidden_tool_agent
        guard:
          name: block_forbidden_arg
          type: pre_tool
          condition: "!tool_input.contains('forbidden_arg')"
          on_violation: block
  hosted_pre_tool_allows_good:
    type: sequential
    steps:
      - delegate: safe_tool_agent
        guard:
          name: allow_safe_arg
          type: pre_tool
          condition: "!tool_input.contains('forbidden_arg')"
          on_violation: block
  hosted_post_tool_blocks_leak:
    type: sequential
    steps:
      - delegate: leak_tool_agent
        guard:
          name: block_leaked_token
          type: post_tool
          condition: "!tool_output.contains('leaked_token')"
          on_violation: block
  hosted_post_tool_allows_clean:
    type: sequential
    steps:
      - delegate: safe_tool_agent
        guard:
          name: allow_clean_output
          type: post_tool
          condition: "!tool_output.contains('leaked_token')"
          on_violation: block
"#;
    let doc: crate::swl::parser::SwlDocument = serde_yaml::from_str(source).unwrap();

    // pre_workflow & post_workflow step guards must actually execute.
    let err_pre_wf = GuardedSwlRuntime::new(Arc::clone(&client))
        .execute_workflow(&doc, "step_pre_wf_blocks", HashMap::new())
        .await
        .expect_err("step pre_workflow guard must block");
    assert!(err_pre_wf.to_string().contains("step_pre_wf"));

    let err_post_wf = GuardedSwlRuntime::new(Arc::clone(&client))
        .execute_workflow(&doc, "step_post_wf_blocks", HashMap::new())
        .await
        .expect_err("step post_workflow guard must block");
    assert!(err_post_wf.to_string().contains("step_post_wf"));

    // Unhosted blocking pre_tool / post_tool step guards (0 tool calls) must fail closed.
    let err_unhosted_pre = GuardedSwlRuntime::new(Arc::clone(&client))
        .execute_workflow(&doc, "unhosted_pre_tool_blocks", HashMap::new())
        .await
        .expect_err("unhosted blocking pre_tool step guard must fail closed");
    assert!(err_unhosted_pre.to_string().contains("require_pre_tool"));

    let err_unhosted_post = GuardedSwlRuntime::new(Arc::clone(&client))
        .execute_workflow(&doc, "unhosted_post_tool_blocks", HashMap::new())
        .await
        .expect_err("unhosted blocking post_tool step guard must fail closed");
    assert!(err_unhosted_post.to_string().contains("require_post_tool"));

    // Hosted pre_tool blocks forbidden input and allows safe input.
    let err_pre_bad = GuardedSwlRuntime::new(Arc::clone(&client))
        .execute_workflow(&doc, "hosted_pre_tool_blocks_bad", HashMap::new())
        .await
        .expect_err("pre_tool step guard must block forbidden tool input");
    assert!(err_pre_bad.to_string().contains("block_forbidden_arg"));

    let ok_pre = GuardedSwlRuntime::new(Arc::clone(&client))
        .execute_workflow(&doc, "hosted_pre_tool_allows_good", HashMap::new())
        .await
        .unwrap();
    assert_eq!(ok_pre.status, ExecutionStatus::Completed);

    // Hosted post_tool blocks leaked tool output and allows clean output.
    let err_post_bad = GuardedSwlRuntime::new(Arc::clone(&client))
        .execute_workflow(&doc, "hosted_post_tool_blocks_leak", HashMap::new())
        .await
        .expect_err("post_tool step guard must block leaked tool output");
    assert!(err_post_bad.to_string().contains("block_leaked_token"));

    let ok_post = GuardedSwlRuntime::new(Arc::clone(&client))
        .execute_workflow(&doc, "hosted_post_tool_allows_clean", HashMap::new())
        .await
        .unwrap();
    assert_eq!(ok_post.status, ExecutionStatus::Completed);

    server.abort();
}

#[tokio::test]
async fn test_guarded_runtime_records_state_duration_before_post_workflow_guards() {
    use crate::swl::parser::parse_document;

    let full_path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("workflows/test_execution.swl");
    let source = std::fs::read_to_string(&full_path).unwrap();
    let doc = parse_document(&source).unwrap();

    let runtime = GuardedSwlRuntime::new_dry_run();
    let res = runtime
        .execute_workflow(&doc, "main_flow", HashMap::new())
        .await
        .unwrap();
    assert_eq!(res.status, ExecutionStatus::DryRun);

    let ctx = runtime.base.get_context().await;
    assert!(
        ctx.get_json("duration").and_then(|v| v.as_f64()).is_some(),
        "state.duration must be recorded by SWL runtime"
    );

    // Verify a post_workflow timeout guard with impossible bound (< 0) actually blocks.
    let tight_timeout_swl = r#"
version: "1.0"
name: tight_timeout
agents:
  worker:
    model: test-model
workflows:
  run_it:
    type: sequential
    steps:
      - delegate: worker
guardrails:
  - name: impossible_timeout
    type: post_workflow
    condition: "state.duration < 0"
    on_violation: block
"#;
    let tight_doc = parse_document(tight_timeout_swl).unwrap();
    let err = GuardedSwlRuntime::new_dry_run()
        .execute_workflow(&tight_doc, "run_it", HashMap::new())
        .await
        .expect_err("post_workflow guard must fire against recorded state.duration");
    assert!(err.to_string().contains("impossible_timeout"));
}

#[test]
fn test_plan_parallel_stages_flushes_wave_around_nested_parallel() {
    let steps = vec![
        ResolvedStep::Parallel(vec![ResolvedStep::Agent {
            name: "branch_1".to_string(),
            agent: Box::new(test_agent()),
            guard: None,
            action: None,
            input: None,
        }]),
        ResolvedStep::Agent {
            name: "aggregator".to_string(),
            agent: Box::new(test_agent()),
            guard: None,
            action: None,
            input: None,
        },
    ];
    let stages = plan_parallel_stages(&steps);
    assert_eq!(
        stages.len(),
        2,
        "trailing aggregator must form a second wave after nested Parallel"
    );
    match (&stages[0], &stages[1]) {
        (ParallelStage::Wave(w0), ParallelStage::Wave(w1)) => {
            assert_eq!(w0.len(), 1);
            assert!(matches!(w0[0], ResolvedStep::Parallel(_)));
            assert_eq!(w1.len(), 1);
            assert!(matches!(w1[0], ResolvedStep::Agent { name, .. } if name == "aggregator"));
        }
        _ => panic!("expected two Wave stages"),
    }
}

#[tokio::test]
async fn test_collect_wave_outputs_ordered_aborts_siblings_immediately_on_error() {
    use std::sync::atomic::{AtomicBool, Ordering};

    struct DropCanary(Arc<AtomicBool>);
    impl Drop for DropCanary {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    let dropped = Arc::new(AtomicBool::new(false));
    let dropped_clone = Arc::clone(&dropped);

    let slow_handle = tokio::spawn(async move {
        let _canary = DropCanary(dropped_clone);
        tokio::time::sleep(std::time::Duration::from_secs(10)).await;
        Ok::<Vec<(String, String)>, SelfwareError>(vec![("slow".to_string(), "ok".to_string())])
    });
    let fast_err_handle = tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        Err::<Vec<(String, String)>, SelfwareError>(SelfwareError::Internal("boom".to_string()))
    });

    let t0 = std::time::Instant::now();
    let err = collect_wave_outputs_ordered(vec![slow_handle, fast_err_handle])
        .await
        .expect_err("fast_err_handle must fail the wave");
    assert!(err.to_string().contains("boom"));
    assert!(
        t0.elapsed() < std::time::Duration::from_millis(150),
        "must abort slow sibling immediately, took {:?}",
        t0.elapsed()
    );
    assert!(
        dropped.load(Ordering::SeqCst),
        "slow sibling future must be dropped/aborted before collect returns"
    );
}
