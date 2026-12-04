//! Criterion benchmarks for the Selfware Workflow CLI/Engine (Surface A)
//! and Subagent Spawn/Control & Multi-Agent Swarm Harness (Surface B).
//!
//! Run BEFORE edits with:
//! `cargo bench --bench subagent_harness -- --save-baseline before`
//! Run AFTER edits with:
//! `cargo bench --bench subagent_harness -- --baseline before`

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use criterion::{criterion_group, criterion_main, BenchmarkId, Criterion};
use selfware::agent::tui_events::{AgentEvent, BroadcastEmitter, EventEmitter};
use selfware::api::{ApiClient, Message, ThinkingMode};
use selfware::config::{AgentConfig, Config, ExecutionMode, RetrySettings, SafetyConfig};
use selfware::multiagent::{MultiAgentChat, MultiAgentConfig, MultiAgentFailurePolicy};
use selfware::supervision::RunSupervisor;
use selfware::swarm::AgentRole;
use selfware::swl::guardrails::{Condition, GuardrailContext, GuardrailEngine};
use selfware::swl::{
    lower_document, parse_document, validate_document, GuardedSwlRuntime, SwlDocument, SwlRuntime,
};
use selfware::testing::mock_api::MockLlmServer;
use selfware::tools::workspace_root::{self, WorkspaceRoot};
use selfware::workflows::{
    CheckpointStore, LlmCallOutput, LogLevel, RetryConfig, StepType, Workflow, WorkflowExecutor,
    WorkflowRun, WorkflowStep,
};

const WORKFLOW_SWL_SOURCES: &[(&str, &str)] = &[
    (
        "bug_investigation",
        include_str!("../workflows/bug_investigation.swl"),
    ),
    ("code_review", include_str!("../workflows/code_review.swl")),
    (
        "documentation_update",
        include_str!("../workflows/documentation_update.swl"),
    ),
    (
        "multi_agent_swarm",
        include_str!("../workflows/multi_agent_swarm.swl"),
    ),
    (
        "product_sprint",
        include_str!("../workflows/product_sprint.swl"),
    ),
    (
        "security_audit",
        include_str!("../workflows/security_audit.swl"),
    ),
    (
        "test_execution",
        include_str!("../workflows/test_execution.swl"),
    ),
    ("test_simple", include_str!("../workflows/test_simple.swl")),
];

fn build_mock_config(endpoint: String) -> Config {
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
        ..Default::default()
    }
}

fn build_parallel_swl_doc(branch_count: usize) -> SwlDocument {
    let mut yaml = String::from("version: \"1.0\"\nname: bench_parallel_swl\nagents:\n");
    for i in 0..branch_count {
        yaml.push_str(&format!(
            "  branch_{i}:\n    model: mock-model\n    role: specialist_{i}\n    instruction: Analyze branch {i}\n    output_key: out_{i}\n"
        ));
    }
    yaml.push_str("workflows:\n  parallel_wave:\n    type: parallel\n    steps:\n");
    for i in 0..branch_count {
        yaml.push_str(&format!("      - delegate: branch_{i}\n"));
    }
    parse_document(&yaml).expect("benchmark SWL document must parse")
}

fn build_yaml_dispatch_workflow(step_count: usize) -> Workflow {
    let mut steps = Vec::with_capacity(step_count);
    for i in 0..step_count {
        let step_type = match i % 3 {
            0 => StepType::SetVar {
                name: format!("var_{i}"),
                value: format!("val_{i}"),
            },
            1 => StepType::Log {
                message: format!("log step {i}"),
                level: LogLevel::Info,
            },
            _ => {
                let target = format!("step_{}", i.saturating_sub(1));
                StepType::Condition {
                    condition: "defined(var_0)".to_string(),
                    then_steps: vec![target],
                    else_steps: None,
                }
            }
        };
        steps.push(WorkflowStep {
            id: format!("step_{i}"),
            name: format!("Step {i}"),
            description: String::new(),
            step_type,
            required: true,
            retry: RetryConfig::default(),
            timeout_secs: None,
            depends_on: Vec::new(),
        });
    }
    Workflow {
        name: format!("yaml_dispatch_{step_count}"),
        description: "Benchmark YAML step dispatch".to_string(),
        version: "1.0.0".to_string(),
        author: "bench".to_string(),
        category: "bench".to_string(),
        inputs: Vec::new(),
        outputs: Vec::new(),
        steps,
        tags: Vec::new(),
    }
}

fn bench_swl_parse_validate_lower_all_8(c: &mut Criterion) {
    let mut group = c.benchmark_group("workflow_swl_engine");
    group.bench_function("swl_parse_validate_lower_all_8", |b| {
        b.iter(|| {
            for (name, src) in WORKFLOW_SWL_SOURCES {
                let doc = parse_document(src).unwrap_or_else(|e| panic!("{name}: {e}"));
                let issues = validate_document(&doc);
                assert!(issues.is_empty(), "{name}: unexpected issues: {issues:?}");
                let lowered = lower_document(&doc).unwrap_or_else(|e| panic!("{name}: {e}"));
                std::hint::black_box(lowered.workflows.len());
            }
        });
    });

    let engine = GuardrailEngine::new();
    let ctx = GuardrailContext::new()
        .with_state("safe_mode", true)
        .with_state("parallel_count", 8)
        .with_agent_output("security", "All checks passed cleanly");

    let inline_cond =
        Condition::Inline("state.safe_mode == true && agent_output.contains(\"passed\")".into());
    let json_logic_cond = Condition::Code {
        language: "json".into(),
        content: r#"{"and":[{"==":[{"var":"state.safe_mode"},true]},{">=":[{"var":"state.parallel_count"},4]}]}"#.into(),
    };
    let rust_cond = Condition::Code {
        language: "rust".into(),
        content: r#"
            let ok = agent_outputs.security.map_or(false, |s| !s.contains("[CRITICAL]"));
            if state.safe_mode == true {
                ok
            } else {
                true
            }
        "#
        .into(),
    };

    group.bench_function("swl_guardrail_engine_eval/inline", |b| {
        b.iter(|| {
            let res = engine.evaluate_condition(&inline_cond, &ctx);
            assert!(res.is_pass());
            std::hint::black_box(res);
        });
    });
    group.bench_function("swl_guardrail_engine_eval/json_logic", |b| {
        b.iter(|| {
            let res = engine.evaluate_condition(&json_logic_cond, &ctx);
            assert!(res.is_pass());
            std::hint::black_box(res);
        });
    });
    group.bench_function("swl_guardrail_engine_eval/rust_pseudocode", |b| {
        b.iter(|| {
            let res = engine.evaluate_condition(&rust_cond, &ctx);
            assert!(res.is_pass());
            std::hint::black_box(res);
        });
    });
    group.finish();
}

fn bench_yaml_step_dispatch(c: &mut Criterion) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let mut group = c.benchmark_group("yaml_step_dispatch");
    let temp_dir = tempfile::tempdir().unwrap();

    for &n in &[10usize, 50, 200] {
        let wf = build_yaml_dispatch_workflow(n);
        let wf_name = wf.name.clone();
        let mut executor = WorkflowExecutor::new_dry_run();
        executor.register(wf);
        let store = CheckpointStore::new(temp_dir.path().join(format!("cp_{n}")));
        let work_dir = temp_dir.path().to_path_buf();

        group.bench_with_input(BenchmarkId::from_parameter(n), &n, |b, _| {
            b.iter(|| {
                rt.block_on(async {
                    let run = WorkflowRun::fresh(store.clone(), &wf_name);
                    let res = executor
                        .execute_run(&wf_name, HashMap::new(), work_dir.clone(), run)
                        .await
                        .unwrap();
                    std::hint::black_box(res.step_results.len());
                });
            });
        });
    }
    group.finish();
}

fn bench_workflow_executor_lowered_swl_dispatch(c: &mut Criterion) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let server = rt.block_on(
        MockLlmServer::builder()
            .with_response("branch analysis ok")
            .with_latency(5)
            .build(),
    );
    let config = build_mock_config(format!("{}/v1", server.url()));
    let client = Arc::new(ApiClient::new(&config).unwrap());
    let temp_dir = tempfile::tempdir().unwrap();

    let mut group = c.benchmark_group("workflow_executor_lowered_swl_dispatch");
    group.sample_size(15);

    for &branches in &[4usize, 16] {
        let doc = build_parallel_swl_doc(branches);
        let lowered = lower_document(&doc).unwrap();
        let mut executor = WorkflowExecutor::new();
        lowered.register_into(&mut executor);
        let client_ref = Arc::clone(&client);
        executor = executor.with_async_llm_handler(Box::new(move |prompt, _ctx| {
            let client = Arc::clone(&client_ref);
            let prompt = prompt.to_string();
            Box::pin(async move {
                let resp = client
                    .chat(vec![Message::user(prompt)], None, ThinkingMode::Disabled)
                    .await?;
                let text = resp
                    .choices
                    .into_iter()
                    .next()
                    .map(|c| c.message.content.text_all())
                    .unwrap_or_default();
                Ok(LlmCallOutput::text(text))
            })
        }));

        let work_dir = temp_dir.path().to_path_buf();
        group.bench_with_input(BenchmarkId::from_parameter(branches), &branches, |b, _| {
            b.iter(|| {
                rt.block_on(async {
                    let res = executor
                        .execute("parallel_wave", HashMap::new(), work_dir.clone())
                        .await
                        .unwrap();
                    std::hint::black_box(res.step_results.len());
                });
            });
        });
    }

    group.finish();
    rt.block_on(server.stop());
}

fn bench_swl_parallel_wave_dispatch(c: &mut Criterion) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let server = rt.block_on(
        MockLlmServer::builder()
            .with_response("parallel branch ok")
            .with_latency(0)
            .build(),
    );
    let config = build_mock_config(format!("{}/v1", server.url()));
    let client = Arc::new(ApiClient::new(&config).unwrap());
    let temp_dir = tempfile::tempdir().unwrap();
    let root = WorkspaceRoot::fixed(temp_dir.path());

    let mut group = c.benchmark_group("swl_parallel_wave_dispatch");
    group.sample_size(15);

    for &branches in &[4usize, 16, 64] {
        let doc = build_parallel_swl_doc(branches);
        let swl_rt = SwlRuntime::new(Arc::clone(&client));
        let guarded_rt = GuardedSwlRuntime::new(Arc::clone(&client));

        group.bench_with_input(
            BenchmarkId::new("swl_runtime", branches),
            &branches,
            |b, _| {
                b.iter(|| {
                    rt.block_on(workspace_root::scope(root.clone(), async {
                        let res = swl_rt
                            .execute_workflow(&doc, "parallel_wave", HashMap::new())
                            .await
                            .unwrap();
                        std::hint::black_box(res.status);
                    }));
                });
            },
        );

        group.bench_with_input(
            BenchmarkId::new("guarded_swl_runtime", branches),
            &branches,
            |b, _| {
                b.iter(|| {
                    rt.block_on(workspace_root::scope(root.clone(), async {
                        let res = guarded_rt
                            .execute_workflow(&doc, "parallel_wave", HashMap::new())
                            .await
                            .unwrap();
                        std::hint::black_box(res.status);
                    }));
                });
            },
        );
    }

    group.finish();
    rt.block_on(server.stop());
}

fn bench_supervisor_spawn_complete_latency(c: &mut Criterion) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let mut group = c.benchmark_group("supervisor_spawn_complete_latency");

    for &count in &[1usize, 16, 64, 256] {
        group.bench_with_input(BenchmarkId::from_parameter(count), &count, |b, &n| {
            b.iter(|| {
                rt.block_on(async move {
                    let sup = RunSupervisor::new();
                    let mut ids = Vec::with_capacity(n);
                    let mut receivers = Vec::with_capacity(n);
                    for i in 0..n {
                        let id = sup.spawn(format!("bench-{i}"), async { Ok(()) }).await;
                        let rx = sup.attach(&id).await.unwrap();
                        ids.push(id);
                        receivers.push(rx);
                    }
                    for (id, rx) in ids.iter().zip(receivers) {
                        let st = sup.wait_for_terminal(id, rx, |_| {}).await;
                        std::hint::black_box(st);
                    }
                });
            });
        });
    }
    group.finish();
}

struct HomeEnvRestore(Option<std::ffi::OsString>);

impl Drop for HomeEnvRestore {
    fn drop(&mut self) {
        match self.0.take() {
            Some(prev) => std::env::set_var("HOME", prev),
            None => std::env::remove_var("HOME"),
        }
    }
}

fn bench_supervisor_abort_roundtrip_latency(c: &mut Criterion) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let mut group = c.benchmark_group("supervisor_abort_roundtrip_latency");
    group.sample_size(20);

    group.bench_function("spawn_abort", |b| {
        let sup = RunSupervisor::new();
        b.iter_custom(|iters| {
            rt.block_on(async {
                let mut total = Duration::ZERO;
                for i in 0..iters {
                    let id = sup
                        .spawn(format!("sleep-{i}"), async {
                            tokio::time::sleep(Duration::from_secs(60)).await;
                            Ok(())
                        })
                        .await;
                    let start = Instant::now();
                    let aborted = sup.abort(&id).await;
                    total += start.elapsed();
                    assert!(aborted);
                }
                total
            })
        });
    });

    // Isolate HOME so CheckpointManager::default_path() never writes to ~/.selfware/checkpoints.
    let home_dir = tempfile::tempdir().unwrap();
    let _home_restore = HomeEnvRestore(std::env::var_os("HOME"));
    std::env::set_var("HOME", home_dir.path());

    let server = rt.block_on(
        MockLlmServer::builder()
            .with_response("ok")
            .with_latency(5)
            .build(),
    );
    let config = build_mock_config(format!("{}/v1", server.url()));
    let sup = RunSupervisor::new();

    group.bench_function("start_cooperative_abort", |b| {
        b.iter_custom(|iters| {
            rt.block_on(async {
                let mut total = Duration::ZERO;
                for i in 0..iters {
                    let id = sup
                        .start(
                            format!("Cooperative abort benchmark task {i}"),
                            config.clone(),
                        )
                        .await;
                    let mut rx = sup.attach(&id).await.unwrap();
                    let _ = tokio::time::timeout(Duration::from_secs(5), async {
                        while let Ok(ev) = rx.recv().await {
                            if matches!(
                                ev,
                                AgentEvent::Started
                                    | AgentEvent::Completed { .. }
                                    | AgentEvent::Error { .. }
                            ) {
                                break;
                            }
                        }
                    })
                    .await;
                    let start = Instant::now();
                    let aborted = sup.abort(&id).await;
                    total += start.elapsed();
                    assert!(aborted);
                }
                total
            })
        });
    });

    group.finish();
    rt.block_on(server.stop());
}

fn bench_supervisor_event_fanout_throughput(c: &mut Criterion) {
    let mut group = c.benchmark_group("supervisor_event_fanout_throughput");

    for &events in &[100usize, 1_000] {
        for &subscribers in &[1usize, 4, 16] {
            group.bench_with_input(
                BenchmarkId::new(format!("events_{events}"), format!("subs_{subscribers}")),
                &(events, subscribers),
                |b, &(ev_count, sub_count)| {
                    b.iter(|| {
                        let (tx, _) = tokio::sync::broadcast::channel(ev_count + 64);
                        let emitter = BroadcastEmitter::new(tx.clone());
                        let mut receivers: Vec<_> =
                            (0..sub_count).map(|_| tx.subscribe()).collect();

                        for i in 0..ev_count {
                            emitter.emit(AgentEvent::Status {
                                message: format!("status-{i}"),
                            });
                        }

                        let mut total_received = 0usize;
                        for rx in &mut receivers {
                            while rx.try_recv().is_ok() {
                                total_received += 1;
                            }
                        }
                        std::hint::black_box(total_received);
                    });
                },
            );
        }
    }

    group.finish();
}

fn bench_multiagent_fanout_mock_scaling(c: &mut Criterion) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let server = rt.block_on(
        MockLlmServer::builder()
            .with_response("concise role response")
            .with_latency(0)
            .build(),
    );
    let config = build_mock_config(format!("{}/v1", server.url()));

    let all_roles = [
        AgentRole::Architect,
        AgentRole::Coder,
        AgentRole::Tester,
        AgentRole::Reviewer,
        AgentRole::Documenter,
        AgentRole::DevOps,
        AgentRole::Security,
        AgentRole::Performance,
    ];

    let mut group = c.benchmark_group("multiagent_fanout_mock_scaling");
    group.sample_size(15);

    for &role_count in &[1usize, 4, 8, 16] {
        let roles: Vec<AgentRole> = (0..role_count)
            .map(|i| all_roles[i % all_roles.len()])
            .collect();
        let agent_config = MultiAgentConfig {
            failure_policy: MultiAgentFailurePolicy::BestEffort,
            ..Default::default()
        }
        .with_roles(roles)
        .with_concurrency(role_count);

        group.bench_with_input(
            BenchmarkId::from_parameter(role_count),
            &role_count,
            |b, _| {
                b.iter(|| {
                    rt.block_on(async {
                        let chat = MultiAgentChat::new(&config, agent_config.clone()).unwrap();
                        let results = chat
                            .run_task("Summarize key tradeoffs in distributed caching.")
                            .await
                            .unwrap();
                        std::hint::black_box(results.len());
                    });
                });
            },
        );
    }

    group.finish();
    rt.block_on(server.stop());
}

criterion_group!(
    benches,
    bench_swl_parse_validate_lower_all_8,
    bench_yaml_step_dispatch,
    bench_workflow_executor_lowered_swl_dispatch,
    bench_swl_parallel_wave_dispatch,
    bench_supervisor_spawn_complete_latency,
    bench_supervisor_abort_roundtrip_latency,
    bench_supervisor_event_fanout_throughput,
    bench_multiagent_fanout_mock_scaling,
);
criterion_main!(benches);
