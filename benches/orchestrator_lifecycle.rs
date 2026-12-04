//! Criterion benchmarks for M9 Orchestrator & Subagent Lifecycle Surfaces.
//!
//! Benchmarks:
//! 1. `subagent_tool_dispatch_lifecycle`: `spawn`/`status`/`logs`/`list`/`wait`/`reap`
//!    through `ToolRegistry` + `SafetyChecker` against `MockLlmServer`.
//! 2. `orchestrator_parallel_subagents_mock`: `1, 2, 4, 8` parallel subagents
//!    via `RunSupervisor::start_subagent` + `wait_all` against `MockLlmServer`.
//! 3. `subagent_steer_and_pause_resume_roundtrip`: `pause` -> `steer` -> `resume`
//!    -> `abort` cooperative roundtrip latency.

use std::sync::Arc;
use std::time::Duration;

use criterion::{criterion_group, criterion_main, BenchmarkId, Criterion};
use selfware::api::types::{ToolCall, ToolFunction};
use selfware::config::{AgentConfig, Config, ExecutionMode, RetrySettings, SafetyConfig};
use selfware::safety::SafetyChecker;
use selfware::supervision::{RunSupervisor, SubagentStartSpec};
use selfware::testing::mock_api::{MockLlmServer, MockResponse};
use selfware::tools::workspace_root::{self, WorkspaceRoot};
use selfware::ToolRegistry;

fn build_mock_config(endpoint: String) -> Config {
    Config {
        endpoint,
        model: "mock-model".to_string(),
        context_length: 65_536,
        max_tokens: 4096,
        temperature: 0.2,
        retry: RetrySettings {
            max_retries: 0,
            ..Default::default()
        },
        agent: AgentConfig {
            max_iterations: 4,
            step_timeout_secs: 10,
            stream_stall_timeout_secs: None,
            streaming: false,
            native_function_calling: true,
            min_completion_steps: 0,
            require_verification_before_completion: false,
            max_subagent_depth: 2,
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

fn bench_subagent_tool_dispatch_lifecycle(c: &mut Criterion) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");

    let dir = tempfile::tempdir().expect("tempdir");
    let server = rt.block_on(async {
        MockLlmServer::builder()
            .with_default_response(MockResponse::Text("BENCH_OK".to_string()))
            .build()
            .await
    });
    let cfg = build_mock_config(format!("{}/v1", server.url()));
    let supervisor = Arc::new(RunSupervisor::with_max_concurrent(8));
    let checker = SafetyChecker::new(&cfg.safety);
    let mut registry = ToolRegistry::with_safety_config(Some(&cfg.safety));
    registry.configure_subagent_tool(Arc::clone(&supervisor), cfg.clone(), 0, 2, None);
    registry.promote_to_critical("subagent");

    c.bench_function("subagent_tool_dispatch_lifecycle", |b| {
        b.iter(|| {
            rt.block_on(async {
                workspace_root::scope(WorkspaceRoot::fixed(dir.path()), async {
                    let spawn_args = serde_json::json!({
                        "action": "spawn",
                        "role": "coder",
                        "task": "Benchmark subagent lifecycle"
                    });
                    checker
                        .check_tool_call(&ToolCall {
                            id: "bench-spawn".to_string(),
                            call_type: "function".to_string(),
                            function: ToolFunction {
                                name: "subagent".to_string(),
                                arguments: spawn_args.to_string(),
                            },
                        })
                        .unwrap();
                    let spawned = registry
                        .execute_any("subagent", spawn_args)
                        .await
                        .expect("spawn");
                    let id = spawned["id"].as_str().unwrap().to_string();

                    for action in ["status", "logs", "list", "wait"] {
                        let args = if action == "list" {
                            serde_json::json!({ "action": "list" })
                        } else {
                            serde_json::json!({ "action": action, "id": id })
                        };
                        checker
                            .check_tool_call(&ToolCall {
                                id: format!("bench-{action}"),
                                call_type: "function".to_string(),
                                function: ToolFunction {
                                    name: "subagent".to_string(),
                                    arguments: args.to_string(),
                                },
                            })
                            .unwrap();
                        let _ = registry.execute_any("subagent", args).await.expect(action);
                    }

                    let reap_args = serde_json::json!({ "action": "reap" });
                    checker
                        .check_tool_call(&ToolCall {
                            id: "bench-reap".to_string(),
                            call_type: "function".to_string(),
                            function: ToolFunction {
                                name: "subagent".to_string(),
                                arguments: reap_args.to_string(),
                            },
                        })
                        .unwrap();
                    let _ = registry
                        .execute_any("subagent", reap_args)
                        .await
                        .expect("reap");
                })
                .await;
            });
        });
    });

    rt.block_on(server.stop());
}

fn bench_orchestrator_parallel_subagents_mock(c: &mut Criterion) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");

    let dir = tempfile::tempdir().expect("tempdir");
    let server = rt.block_on(async {
        MockLlmServer::builder()
            .with_default_response(MockResponse::Text("PARALLEL_OK".to_string()))
            .build()
            .await
    });
    let cfg = build_mock_config(format!("{}/v1", server.url()));

    let mut group = c.benchmark_group("orchestrator_parallel_subagents_mock");
    for count in [1usize, 2, 4, 8] {
        let supervisor = Arc::new(RunSupervisor::with_max_concurrent(count));
        group.bench_with_input(BenchmarkId::from_parameter(count), &count, |b, &n| {
            b.iter(|| {
                rt.block_on(async {
                    workspace_root::scope(WorkspaceRoot::fixed(dir.path()), async {
                        let mut ids = Vec::with_capacity(n);
                        for i in 0..n {
                            let spec =
                                SubagentStartSpec::new(format!("Parallel task {i}"), cfg.clone())
                                    .with_role("coder")
                                    .with_workspace_root(WorkspaceRoot::fixed(dir.path()));
                            let id = supervisor
                                .start_subagent(spec)
                                .await
                                .expect("start_subagent");
                            ids.push(id);
                        }
                        let outcomes = supervisor
                            .wait_all(Some(&ids), Some(Duration::from_secs(5)))
                            .await
                            .expect("wait_all");
                        assert_eq!(outcomes.len(), n);
                        let _ = supervisor.reap_terminal().await;
                    })
                    .await;
                });
            });
        });
    }
    group.finish();

    rt.block_on(server.stop());
}

fn bench_subagent_steer_and_pause_resume_roundtrip(c: &mut Criterion) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");

    let dir = tempfile::tempdir().expect("tempdir");
    let server = rt.block_on(async {
        MockLlmServer::builder()
            .with_default_response(MockResponse::DelayedText {
                text: "DELAYED".to_string(),
                latency_ms: 2_000,
            })
            .build()
            .await
    });
    let cfg = build_mock_config(format!("{}/v1", server.url()));
    let supervisor = Arc::new(RunSupervisor::with_max_concurrent(8));

    c.bench_function("subagent_steer_and_pause_resume_roundtrip", |b| {
        b.iter(|| {
            rt.block_on(async {
                workspace_root::scope(WorkspaceRoot::fixed(dir.path()), async {
                    let spec = SubagentStartSpec::new("Controlled subagent", cfg.clone())
                        .with_role("reviewer")
                        .with_workspace_root(WorkspaceRoot::fixed(dir.path()));
                    let id = supervisor.start_subagent(spec).await.expect("start");
                    supervisor.pause(&id).await.expect("pause");
                    let _ = supervisor
                        .steer(&id, "Focus on safety checks".to_string())
                        .await
                        .expect("steer");
                    supervisor.resume(&id).await.expect("resume");
                    let _ = supervisor.abort(&id).await;
                    let _ = supervisor.reap_terminal().await;
                })
                .await;
            });
        });
    });

    rt.block_on(server.stop());
}

criterion_group!(
    benches,
    bench_subagent_tool_dispatch_lifecycle,
    bench_orchestrator_parallel_subagents_mock,
    bench_subagent_steer_and_pause_resume_roundtrip,
);
criterion_main!(benches);
