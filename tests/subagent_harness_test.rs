//! Comprehensive integration tests for M7 Surface B:
//! - `RunSupervisor` panic recovery, pause/resume/abort/reap/remove, concurrency cap,
//!   128 concurrent mixed runs, and cooperative `start()` abort via `Notify`
//! - `MultiAgentChat` `FailFast` cleanup (`MultiChatView`, `BudgetGuard`, no hang) & `BestEffort`
//! - `TaskControl::begin_task` clearing directly latched `cancel_token`
//! - `SWL` runtime `workspace_root` preservation, sibling abort on error/panic,
//!   deferred tool execution (`execute_any`), `action: echo`, `step.input`, and `workflow.budget`

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use selfware::agent::tui_events::AgentEvent;
use selfware::api::ApiClient;
use selfware::config::{AgentConfig, Config, ExecutionMode, RetrySettings, SafetyConfig};
use selfware::lifecycle::TaskControl;
use selfware::multiagent::{
    AgentStatus, MultiAgentChat, MultiAgentConfig, MultiAgentEvent, MultiAgentFailurePolicy,
    MultiChatView,
};
use selfware::supervision::{RunId, RunStatus, RunSupervisor};
use selfware::swl::{parse_document, ExecutionStatus, GuardedSwlRuntime, SwlRuntime};
use selfware::testing::mock_api::{MockLlmServer, MockResponse, MockToolCall};
use selfware::tools::workspace_root::{self, WorkspaceRoot};
use selfware::workflows::VarValue;

static ENV_MUTEX: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn mock_config(endpoint: String) -> Config {
    Config {
        endpoint,
        model: "mock-model".to_string(),
        context_length: 262_144,
        max_tokens: 4096,
        temperature: 0.2,
        retry: RetrySettings {
            max_retries: 0,
            ..Default::default()
        },
        agent: AgentConfig {
            max_iterations: 8,
            step_timeout_secs: 30,
            stream_stall_timeout_secs: None,
            streaming: false,
            native_function_calling: false,
            min_completion_steps: 0,
            require_verification_before_completion: false,
            ..Default::default()
        },
        safety: SafetyConfig {
            allowed_paths: vec!["./**".to_string(), "/**".to_string()],
            ..Default::default()
        },
        execution_mode: ExecutionMode::Yolo,
        review: selfware::config::ReviewConfig {
            shard_reading: false,
            ..Default::default()
        },
        ..Default::default()
    }
}

struct EnvRestore {
    saved_home: Option<std::ffi::OsString>,
    saved_cwd: std::path::PathBuf,
}

impl Drop for EnvRestore {
    fn drop(&mut self) {
        let _ = std::env::set_current_dir(&self.saved_cwd);
        match self.saved_home.take() {
            Some(prev) => std::env::set_var("HOME", prev),
            None => std::env::remove_var("HOME"),
        }
    }
}

#[tokio::test]
async fn run_supervisor_panic_transitions_to_failed_and_unblocks_wait_for_terminal() {
    // Pre-warm std's `RUST_BACKTRACE=1` symbolication cache before starting the
    // latency stopwatch so one-time Mach-O/DWARF table loading on CI runners is
    // not charged to `RunSupervisor`'s Notify wakeup path.
    let _ = std::panic::catch_unwind(|| panic!("prewarm backtrace symbol cache"));

    let sup = RunSupervisor::new();
    let (release, ready) = tokio::sync::oneshot::channel::<()>();

    let id = sup
        .spawn("panicking-task".to_string(), async move {
            let _ = ready.await;
            panic!("simulated panic in supervised future");
        })
        .await;

    let rx = sup.attach(&id).await.expect("attach should succeed");
    release.send(()).unwrap();

    let start = Instant::now();
    let mut events = Vec::new();
    let final_status = tokio::time::timeout(
        Duration::from_millis(250),
        sup.wait_for_terminal(&id, rx, |ev| events.push(ev)),
    )
    .await
    .expect("wait_for_terminal must unblock immediately via Notify on panic")
    .expect("run id must exist");

    assert!(
        start.elapsed() < Duration::from_millis(100),
        "panic recovery took {:?}",
        start.elapsed()
    );
    assert_eq!(final_status, RunStatus::Failed);
    assert_eq!(sup.status(&id).await, Some(RunStatus::Failed));

    let error_events: Vec<_> = events
        .iter()
        .filter(|e| matches!(e, AgentEvent::Error { .. }))
        .collect();
    assert_eq!(
        error_events.len(),
        1,
        "panicked run must emit exactly one AgentEvent::Error: {events:?}"
    );
}

#[tokio::test]
async fn run_supervisor_pause_resume_abort_reap_and_concurrency() {
    let sup = RunSupervisor::new();

    // Unknown RunId error paths
    assert!(sup.pause(&RunId(999)).await.is_err());
    assert!(sup.resume(&RunId(999)).await.is_err());
    assert_eq!(sup.remove(&RunId(999)).await.unwrap(), None);

    // Pause -> Resume -> Complete via RunPauseGate
    let entered_gate = Arc::new(tokio::sync::Notify::new());
    let entered_clone = Arc::clone(&entered_gate);
    let can_finish = Arc::new(tokio::sync::Notify::new());
    let can_finish_clone = Arc::clone(&can_finish);

    let id = sup
        .spawn_controlled("controlled-run".to_string(), |gate| async move {
            entered_clone.notify_one();
            can_finish_clone.notified().await;
            if gate.wait_if_paused().await {
                anyhow::bail!("cancelled while paused");
            }
            Ok(())
        })
        .await;

    entered_gate.notified().await;
    // Resume while Running (not paused) must error
    assert!(sup.resume(&id).await.is_err());
    // Active run cannot be removed
    assert!(sup.remove(&id).await.is_err());

    sup.pause(&id).await.unwrap();
    assert_eq!(sup.status(&id).await, Some(RunStatus::Paused));
    // Pause while already paused is idempotent
    sup.pause(&id).await.unwrap();
    // Paused run still cannot be removed
    assert!(sup.remove(&id).await.is_err());

    let rx = sup.attach(&id).await.unwrap();
    can_finish.notify_one();
    tokio::time::sleep(Duration::from_millis(15)).await;
    assert_eq!(
        sup.status(&id).await,
        Some(RunStatus::Paused),
        "task must remain suspended at wait_if_paused while paused"
    );

    sup.resume(&id).await.unwrap();
    assert_eq!(
        sup.wait_for_terminal(&id, rx, |_| {}).await,
        Some(RunStatus::Completed)
    );
    assert!(sup.pause(&id).await.is_err());
    assert!(sup.resume(&id).await.is_err());

    // Abort while Paused exits cleanly to Aborted
    let paused_id = sup
        .spawn_controlled("paused-then-aborted".to_string(), |gate| async move {
            loop {
                if gate.wait_if_paused().await {
                    return Ok(());
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await;
    sup.pause(&paused_id).await.unwrap();
    assert_eq!(sup.status(&paused_id).await, Some(RunStatus::Paused));
    let rx_paused = sup.attach(&paused_id).await.unwrap();
    assert!(sup.abort(&paused_id).await);
    assert_eq!(
        tokio::time::timeout(
            Duration::from_millis(200),
            sup.wait_for_terminal(&paused_id, rx_paused, |_| {}),
        )
        .await
        .unwrap(),
        Some(RunStatus::Aborted)
    );

    // Active run kept by reap_terminal, terminal runs drained
    let active_id = sup
        .spawn("still-running".to_string(), async {
            tokio::time::sleep(Duration::from_secs(30)).await;
            Ok(())
        })
        .await;
    let reaped = sup.reap_terminal().await;
    assert_eq!(
        reaped,
        vec![(id, RunStatus::Completed), (paused_id, RunStatus::Aborted)]
    );
    assert_eq!(sup.status(&active_id).await, Some(RunStatus::Running));
    assert!(sup.abort(&active_id).await);
    assert_eq!(
        sup.remove(&active_id).await.unwrap(),
        Some(RunStatus::Aborted)
    );
    assert!(sup.list().await.is_empty());

    // Bounded concurrency: with_max_concurrent(4) across 32 tasks
    let bounded = RunSupervisor::with_max_concurrent(4);
    let active = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let mut ids = Vec::new();
    let mut rxs = Vec::new();

    for i in 0..32 {
        let active_c = Arc::clone(&active);
        let peak_c = Arc::clone(&peak);
        let run_id = bounded
            .spawn(format!("bounded-{i}"), async move {
                let cur = active_c.fetch_add(1, Ordering::SeqCst) + 1;
                peak_c.fetch_max(cur, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(5)).await;
                active_c.fetch_sub(1, Ordering::SeqCst);
                Ok(())
            })
            .await;
        rxs.push((run_id, bounded.attach(&run_id).await.unwrap()));
        ids.push(run_id);
    }

    for (run_id, rx) in rxs {
        assert_eq!(
            bounded.wait_for_terminal(&run_id, rx, |_| {}).await,
            Some(RunStatus::Completed)
        );
    }
    assert!(
        peak.load(Ordering::SeqCst) <= 4,
        "peak concurrency {} exceeded cap 4",
        peak.load(Ordering::SeqCst)
    );
}

#[tokio::test]
async fn run_supervisor_128_concurrent_runs_and_cooperative_start_abort() {
    let sup = RunSupervisor::new();
    let mut expected = Vec::with_capacity(128);

    for i in 0..128 {
        match i % 4 {
            0 => {
                let id = sup
                    .spawn(format!("ok-{i}"), async move {
                        tokio::task::yield_now().await;
                        Ok(())
                    })
                    .await;
                expected.push((id, RunStatus::Completed));
            }
            1 => {
                let id = sup
                    .spawn(format!("err-{i}"), async move {
                        anyhow::bail!("fail-{i}");
                    })
                    .await;
                expected.push((id, RunStatus::Failed));
            }
            2 => {
                let id = sup
                    .spawn(format!("panic-{i}"), async move {
                        panic!("panic-{i}");
                    })
                    .await;
                expected.push((id, RunStatus::Failed));
            }
            _ => {
                let id = sup
                    .spawn(format!("abort-{i}"), async move {
                        tokio::time::sleep(Duration::from_secs(30)).await;
                        Ok(())
                    })
                    .await;
                expected.push((id, RunStatus::Aborted));
            }
        }
    }

    for (id, want) in &expected {
        if *want == RunStatus::Aborted {
            assert!(sup.abort(id).await);
        }
    }

    for (id, want) in &expected {
        let rx = sup.attach(id).await.unwrap();
        let got = tokio::time::timeout(
            Duration::from_secs(5),
            sup.wait_for_terminal(id, rx, |_| {}),
        )
        .await
        .unwrap();
        assert_eq!(got, Some(*want), "mismatch for {id}");
    }

    let reaped = sup.reap_terminal().await;
    assert_eq!(reaped.len(), 128);

    // Cooperative RunSupervisor::start abort against MockLlmServer (with_latency(5))
    let _env_lock = ENV_MUTEX.lock().await;
    let home_dir = tempfile::tempdir().unwrap();
    let work_dir = tempfile::tempdir().unwrap();
    let _restore = EnvRestore {
        saved_home: std::env::var_os("HOME"),
        saved_cwd: std::env::current_dir().unwrap(),
    };
    std::env::set_var("HOME", home_dir.path());
    std::env::set_current_dir(work_dir.path()).unwrap();

    let server = MockLlmServer::builder()
        .with_response("ok")
        .with_latency(5)
        .build()
        .await;
    let config = mock_config(format!("{}/v1", server.url()));
    let start_sup = RunSupervisor::new();
    let start_id = start_sup
        .start("Answer 2 + 2 briefly.".to_string(), config)
        .await;
    let mut rx = start_sup.attach(&start_id).await.unwrap();

    let _ = tokio::time::timeout(Duration::from_secs(5), async {
        while let Ok(ev) = rx.recv().await {
            if matches!(
                ev,
                AgentEvent::Started
                    | AgentEvent::Completed { .. }
                    | AgentEvent::CompletedWithCaveat { .. }
                    | AgentEvent::Error { .. }
            ) {
                break;
            }
        }
    })
    .await;

    let t0 = Instant::now();
    assert!(start_sup.abort(&start_id).await);
    let elapsed = t0.elapsed();
    assert!(
        elapsed < Duration::from_millis(1200),
        "cooperative start abort took {elapsed:?}, expected well below 2000ms CANCELLATION_GRACE"
    );
    assert_eq!(start_sup.status(&start_id).await, Some(RunStatus::Aborted));

    server.stop().await;
}

#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn multiagent_failfast_settles_budget_and_updates_view_without_hanging() {
    let server = MockLlmServer::builder()
        .with_route(
            "system architect",
            vec![MockResponse::Error {
                status: 500,
                body: r#"{"error":"immediate boom"}"#.to_string(),
            }],
            MockResponse::Error {
                status: 500,
                body: r#"{"error":"immediate boom"}"#.to_string(),
            },
        )
        .with_default_response(MockResponse::DelayedText {
            text: "slow sibling".to_string(),
            latency_ms: 1500,
        })
        .build()
        .await;

    let mut config = mock_config(format!("{}/v1", server.url()));
    config.agent.max_budget_tokens = Some(100_000);

    let agent_config = MultiAgentConfig {
        failure_policy: MultiAgentFailurePolicy::FailFast,
        ..Default::default()
    }
    .with_concurrency(4);

    let (tx, mut rx) = tokio::sync::mpsc::channel(64);
    let mut view = MultiChatView::from_roles(&agent_config.roles);
    view.begin_task("Compare caching strategies.");

    let chat = MultiAgentChat::new(&config, agent_config)
        .unwrap()
        .with_events(tx);

    let start = Instant::now();
    let results = chat.run_task("Compare caching strategies.").await.unwrap();
    let elapsed = start.elapsed();

    assert!(
        elapsed < Duration::from_millis(600),
        "FailFast must abort slow siblings quickly (well under 1500ms sibling delay), took {elapsed:?}"
    );
    assert_eq!(
        results.len(),
        1,
        "FailFast must preserve single failed result"
    );
    assert!(!results[0].success);
    assert_eq!(
        chat.last_reserved_tokens(),
        0,
        "BudgetGuard reservations must settle to 0 after FailFast abort"
    );

    let mut seen_failed_events = 0usize;
    while let Ok(ev) = rx.try_recv() {
        if matches!(ev, MultiAgentEvent::AgentFailed { .. }) {
            seen_failed_events += 1;
        }
        view.apply(&ev, Instant::now());
    }
    assert!(seen_failed_events >= 1);
    for panel in view.panels() {
        assert_ne!(
            panel.status,
            AgentStatus::Working,
            "panel {} stuck in Working after FailFast",
            panel.agent_id
        );
    }

    server.stop().await;

    // BestEffort keeps all 4 results when 1 role fails and settles BudgetGuard to 0.
    let best_server = MockLlmServer::builder()
        .with_route(
            "system architect",
            vec![MockResponse::Error {
                status: 500,
                body: r#"{"error":"architect fail"}"#.to_string(),
            }],
            MockResponse::Error {
                status: 500,
                body: r#"{"error":"architect fail"}"#.to_string(),
            },
        )
        .with_default_response(MockResponse::Text("ok".to_string()))
        .build()
        .await;
    let mut best_cfg = mock_config(format!("{}/v1", best_server.url()));
    best_cfg.agent.max_budget_tokens = Some(100_000);
    let best_chat = MultiAgentChat::new(
        &best_cfg,
        MultiAgentConfig {
            failure_policy: MultiAgentFailurePolicy::BestEffort,
            ..Default::default()
        }
        .with_concurrency(4),
    )
    .unwrap();
    let best_results = best_chat
        .run_task("Compare caching strategies.")
        .await
        .unwrap();
    assert_eq!(best_results.len(), 4);
    assert_eq!(best_results.iter().filter(|r| !r.success).count(), 1);
    assert_eq!(best_results.iter().filter(|r| r.success).count(), 3);
    assert_eq!(best_chat.last_reserved_tokens(), 0);
    best_server.stop().await;
}

#[test]
fn task_control_begin_task_clears_directly_latched_cancel_token() {
    let cancel_token = Arc::new(AtomicBool::new(false));
    let control = TaskControl::new(Arc::clone(&cancel_token));

    // Simulate a caller latching `cancel_token` directly without `TaskControl::request_cancel`.
    cancel_token.store(true, Ordering::Relaxed);
    assert!(!control.cancel_requested());

    control.begin_task();

    assert!(
        !cancel_token.load(Ordering::Relaxed),
        "begin_task must unconditionally clear cancel_token"
    );
    assert!(!control.cancel_requested());
}

#[tokio::test]
async fn swl_parallel_wave_preserves_workspace_root_aborts_siblings_and_runs_deferred_tools() {
    // 1. workspace_root::CURRENT propagates into parallel branches in both SwlRuntime & GuardedSwlRuntime
    let temp = tempfile::tempdir().unwrap();
    let probe_path = temp.path().join("probe.txt");
    std::fs::write(&probe_path, "workspace-root-canary").unwrap();

    let server = MockLlmServer::builder()
        .with_route(
            "SWL branch tool",
            vec![MockResponse::ToolCalls(vec![MockToolCall {
                id: "call_1".to_string(),
                name: "file_read".to_string(),
                arguments: r#"{"path":"probe.txt"}"#.to_string(),
            }])],
            MockResponse::Text("read complete".to_string()),
        )
        .with_route(
            "Deferred context tool",
            vec![MockResponse::ToolCalls(vec![MockToolCall {
                id: "call_2".to_string(),
                name: "context_budget".to_string(),
                arguments: "{}".to_string(),
            }])],
            MockResponse::Text("deferred tool ok".to_string()),
        )
        .build()
        .await;

    let config = mock_config(format!("{}/v1", server.url()));
    let client = Arc::new(ApiClient::new(&config).unwrap());

    let ws_swl = r#"
version: "1.0"
name: ws_root_parallel
agents:
  branch_a:
    model: mock-model
    role: SWL branch tool
    instruction: Read probe.txt
    tools: [file_read]
  branch_b:
    model: mock-model
    role: Deferred context tool
    instruction: Check context budget
    tools: [context_budget]
workflows:
  main:
    type: parallel
    steps:
      - delegate: branch_a
      - delegate: branch_b
"#;
    let doc = parse_document(ws_swl).unwrap();
    let root = WorkspaceRoot::fixed(temp.path());

    for use_guarded in [false, true] {
        let result = workspace_root::scope(root.clone(), async {
            if use_guarded {
                GuardedSwlRuntime::new(Arc::clone(&client))
                    .execute_workflow(&doc, "main", HashMap::new())
                    .await
                    .unwrap()
            } else {
                SwlRuntime::new(Arc::clone(&client))
                    .execute_workflow(&doc, "main", HashMap::new())
                    .await
                    .unwrap()
            }
        })
        .await;
        assert_eq!(result.status, ExecutionStatus::Completed);
        assert_eq!(
            result.outputs.get("branch_a").map(String::as_str),
            Some("read complete")
        );
        assert_eq!(
            result.outputs.get("branch_b").map(String::as_str),
            Some("deferred tool ok")
        );
    }

    // Confirm file_read & deferred context_budget tool results actually reached the model without error
    let bodies = server.captured_request_bodies().await;
    assert!(
        bodies.iter().any(|b| b.contains("workspace-root-canary")),
        "parallel branch must read relative path under scoped WorkspaceRoot"
    );
    assert!(
        !bodies
            .iter()
            .any(|b| b.contains("Unknown tool: context_budget")),
        "deferred tool context_budget must execute via execute_any"
    );
    server.stop().await;

    // 2. Sibling abort on first error finishes well under slow sibling delay (2000ms)
    let abort_server = MockLlmServer::builder()
        .with_route(
            "fast_fail_marker",
            vec![MockResponse::Error {
                status: 500,
                body: r#"{"error":"boom"}"#.to_string(),
            }],
            MockResponse::Error {
                status: 500,
                body: r#"{"error":"boom"}"#.to_string(),
            },
        )
        .with_default_response(MockResponse::DelayedText {
            text: "too late".to_string(),
            latency_ms: 2000,
        })
        .build()
        .await;

    let abort_cfg = mock_config(format!("{}/v1", abort_server.url()));
    let abort_client = Arc::new(ApiClient::new(&abort_cfg).unwrap());
    let fail_swl = r#"
version: "1.0"
name: sibling_abort_test
agents:
  slow_sibling:
    model: mock-model
    role: slow_marker
    instruction: Wait slowly
  fast_fail:
    model: mock-model
    role: fast_fail_marker
    instruction: Fail immediately
workflows:
  race:
    type: parallel
    steps:
      - delegate: slow_sibling
      - delegate: fast_fail
"#;
    let fail_doc = parse_document(fail_swl).unwrap();
    let abort_runtime = GuardedSwlRuntime::new(abort_client);
    let t0 = Instant::now();
    let err = abort_runtime
        .execute_workflow(&fail_doc, "race", HashMap::new())
        .await
        .expect_err("fast_fail must fail the parallel wave");
    let elapsed = t0.elapsed();
    assert!(
        elapsed < Duration::from_millis(300),
        "sibling abort stalled instead of aborting slow_sibling: took {elapsed:?}, err={err}"
    );
    abort_server.stop().await;

    // 3. `action: echo` makes zero LLM calls, `step.input` renders templates, and `workflow.budget` enforces limits
    let echo_server = MockLlmServer::builder()
        .with_default_response(MockResponse::Error {
            status: 500,
            body: "must not be called".to_string(),
        })
        .build()
        .await;
    let echo_cfg = mock_config(format!("{}/v1", echo_server.url()));
    let echo_client = Arc::new(ApiClient::new(&echo_cfg).unwrap());

    let test_exec_src = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("workflows/test_execution.swl"),
    )
    .unwrap();
    let test_exec_doc = parse_document(&test_exec_src).unwrap();
    let echo_res = GuardedSwlRuntime::new(echo_client)
        .execute_workflow(&test_exec_doc, "main_flow", HashMap::new())
        .await
        .unwrap();
    assert_eq!(echo_res.status, ExecutionStatus::Completed);
    assert!(
        echo_server.captured_request_bodies().await.is_empty(),
        "action: echo must not make any LLM calls"
    );
    echo_server.stop().await;

    // step.input rendering + workflow.budget.max_tokens enforcement
    let budget_server = MockLlmServer::builder()
        .with_response("step1 output")
        .with_usage(10, 10, 20)
        .build()
        .await;
    let budget_cfg = mock_config(format!("{}/v1", budget_server.url()));
    let budget_client = Arc::new(ApiClient::new(&budget_cfg).unwrap());
    let budget_swl = r#"
version: "1.0"
name: input_and_budget
agents:
  first:
    model: mock-model
    instruction: Summarize input
    output_key: first_out
  second:
    model: mock-model
    instruction: Consume first
workflows:
  flow:
    type: sequential
    max_tokens: 15
    steps:
      - delegate: first
        input:
          topic: "{{topic}}"
      - delegate: second
        input:
          prev: "{{first_out}}"
"#;
    let budget_doc = parse_document(budget_swl).unwrap();
    let mut inputs = HashMap::new();
    inputs.insert(
        "topic".to_string(),
        VarValue::String("rendered-topic-42".to_string()),
    );
    let budget_err = GuardedSwlRuntime::new(budget_client)
        .execute_workflow(&budget_doc, "flow", inputs)
        .await
        .expect_err("step 2 must be blocked by max_tokens budget");
    assert!(
        budget_err.to_string().contains("max_tokens"),
        "unexpected error: {budget_err}"
    );
    let reqs = budget_server.captured_request_bodies().await;
    assert_eq!(
        reqs.len(),
        1,
        "step 2 must not execute after budget overrun"
    );
    assert!(
        reqs[0].contains("rendered-topic-42"),
        "step.input template must render into prompt: {}",
        reqs[0]
    );
    budget_server.stop().await;
}
