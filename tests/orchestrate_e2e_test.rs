//! Deterministic E2E tests for M9 `selfware orchestrate` CLI, bounded recursion
//! depth (`--max-depth`), and shared-supervisor `/orchestrate` + `/subagent` + `/agents`.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use assert_cmd::Command;
use selfware::cli::orchestrate_cmd::{
    build_orchestrator_agent, default_orchestrate_roles, wrap_orchestrator_task_prompt,
};
use selfware::cli::subagent_cmd::{
    agents_and_subagents_status_text, execute_subagent_slash_command, parse_subagent_slash,
};
use selfware::config::{AgentConfig, Config, ExecutionMode, RetrySettings, SafetyConfig};
use selfware::supervision::RunSupervisor;
use selfware::testing::mock_api::{MockLlmServer, MockResponse, MockToolCall};
use selfware::tools::workspace_root::{self, WorkspaceRoot};

#[allow(deprecated)]
fn isolated_selfware_cmd(workdir: &Path, home_root: &Path) -> Command {
    let home = home_root.join(".isolated_home");
    let xdg_cfg = home.join(".config");
    let xdg_data = home.join(".local/share");
    let boot_dir = home.join(".selfware/boot");
    std::fs::create_dir_all(&xdg_cfg).unwrap();
    std::fs::create_dir_all(&xdg_data).unwrap();
    std::fs::create_dir_all(&boot_dir).unwrap();
    let mut cmd = Command::cargo_bin("selfware").unwrap();
    cmd.current_dir(workdir)
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        .env("XDG_CONFIG_HOME", &xdg_cfg)
        .env("XDG_DATA_HOME", &xdg_data)
        .env("APPDATA", &xdg_cfg)
        .env("LOCALAPPDATA", &xdg_data)
        .env("SELFWARE_BOOT_DIR", &boot_dir);
    cmd
}

fn write_cli_toml(dir: &Path, endpoint_v1: &str) -> PathBuf {
    let cfg_path = dir.join("selfware.orch.toml");
    let content = format!(
        r#"endpoint = "{endpoint_v1}"
model = "mock-model"
max_tokens = 4096
context_length = 65536
temperature = 0.2

[retry]
max_retries = 0

[agent]
streaming = false
native_function_calling = true
min_completion_steps = 0
require_verification_before_completion = false
max_subagent_depth = 2

[safety]
allowed_paths = ["./**", "/**"]
"#
    );
    std::fs::write(&cfg_path, content).unwrap();
    cfg_path
}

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
            max_iterations: 10,
            step_timeout_secs: 30,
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
        review: selfware::config::ReviewConfig {
            shard_reading: false,
            ..Default::default()
        },
        ..Default::default()
    }
}

#[tokio::test]
async fn cli_orchestrate_binary_spawns_tool_bearing_subagents_and_synthesizes_json() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let arch_file = dir.path().join("arch_note.txt");
    let code_file = dir.path().join("code_note.txt");

    // First-match routing: Coordinator route matches "Selfware Multi-Agent Orchestrator"
    // before child role system prompts.
    let server = MockLlmServer::builder()
        .with_route(
            "Selfware Multi-Agent Orchestrator",
            vec![
                MockResponse::ToolCalls(vec![
                    MockToolCall {
                        id: "call_spawn_arch".to_string(),
                        name: "subagent".to_string(),
                        arguments: serde_json::json!({
                            "action": "spawn",
                            "role": "architect",
                            "task": "Write architecture note"
                        })
                        .to_string(),
                    },
                    MockToolCall {
                        id: "call_spawn_coder".to_string(),
                        name: "subagent".to_string(),
                        arguments: serde_json::json!({
                            "action": "spawn",
                            "role": "coder",
                            "task": "Write implementation note"
                        })
                        .to_string(),
                    },
                ]),
                MockResponse::ToolCalls(vec![MockToolCall {
                    id: "call_wait_all".to_string(),
                    name: "subagent".to_string(),
                    arguments: serde_json::json!({ "action": "wait", "id": "all" }).to_string(),
                }]),
                MockResponse::Text("ORCHESTRATED_FINAL_SYNTHESIS".to_string()),
            ],
            MockResponse::Text("ORCHESTRATED_FINAL_SYNTHESIS".to_string()),
        )
        .with_route(
            "You are a system architect",
            vec![
                MockResponse::ToolCalls(vec![MockToolCall {
                    id: "call_arch_write".to_string(),
                    name: "file_write".to_string(),
                    arguments: serde_json::json!({
                        "path": arch_file.to_string_lossy(),
                        "content": "architecture ok\n"
                    })
                    .to_string(),
                }]),
                MockResponse::Text("ARCHITECT_WRITTEN".to_string()),
            ],
            MockResponse::Text("ARCHITECT_WRITTEN".to_string()),
        )
        .with_route(
            "You are an expert programmer",
            vec![
                MockResponse::ToolCalls(vec![MockToolCall {
                    id: "call_code_write".to_string(),
                    name: "file_write".to_string(),
                    arguments: serde_json::json!({
                        "path": code_file.to_string_lossy(),
                        "content": "coder ok\n"
                    })
                    .to_string(),
                }]),
                MockResponse::Text("CODER_WRITTEN".to_string()),
            ],
            MockResponse::Text("CODER_WRITTEN".to_string()),
        )
        .build()
        .await;

    let endpoint_v1 = format!("{}/v1", server.url());
    let cfg_path = write_cli_toml(dir.path(), &endpoint_v1);
    let workdir = dir.path().to_path_buf();
    let home_dir = home.path().to_path_buf();

    let output = tokio::task::spawn_blocking(move || {
        isolated_selfware_cmd(&workdir, &home_dir)
            .args([
                "-c",
                cfg_path.to_str().unwrap(),
                "-C",
                workdir.to_str().unwrap(),
                "-m",
                "yolo",
                "--output-format",
                "json",
                "orchestrate",
                "--roles",
                "architect,coder",
                "-n",
                "2",
                "--max-depth",
                "2",
                "Build architecture and code notes",
            ])
            .env("SELFWARE_ENDPOINT", endpoint_v1)
            .env("SELFWARE_API_KEY", "test-key")
            .env("SELFWARE_SKIP_ENDPOINT_PREFLIGHT", "1")
            .output()
            .unwrap()
    })
    .await
    .unwrap();

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "selfware orchestrate failed: status={:?}\nstdout={stdout}\nstderr={stderr}",
        output.status
    );

    let json: serde_json::Value = serde_json::from_str(stdout.trim())
        .expect("orchestrate --output-format json must be valid JSON");
    assert_eq!(
        json["answer"].as_str(),
        Some("ORCHESTRATED_FINAL_SYNTHESIS")
    );
    assert_eq!(json["concurrency"].as_u64(), Some(2));
    assert_eq!(json["max_depth"].as_u64(), Some(2));
    let subagents = json["subagents"].as_array().expect("subagents array");
    assert_eq!(
        subagents.len(),
        2,
        "expected 2 supervised subagents in JSON summary: {json}"
    );
    assert!(
        arch_file.exists() && code_file.exists(),
        "tool-bearing subagents must write both files in tempdir"
    );

    server.stop().await;
}

#[tokio::test]
async fn orchestrate_bounded_depth_rejects_nested_spawn_beyond_max_depth() {
    let dir = tempfile::tempdir().unwrap();

    let server = MockLlmServer::builder()
        .with_route(
            "Selfware Multi-Agent Orchestrator",
            vec![
                MockResponse::ToolCalls(vec![MockToolCall {
                    id: "call_spawn_depth1".to_string(),
                    name: "subagent".to_string(),
                    arguments: serde_json::json!({
                        "action": "spawn",
                        "role": "coder",
                        "task": "Try nested depth-2 spawn",
                        "wait": true
                    })
                    .to_string(),
                }]),
                MockResponse::Text("BOUNDED_DEPTH_HANDLED".to_string()),
            ],
            MockResponse::Text("BOUNDED_DEPTH_HANDLED".to_string()),
        )
        .with_route(
            "You are an expert programmer",
            vec![
                MockResponse::ToolCalls(vec![MockToolCall {
                    id: "call_illegal_depth2".to_string(),
                    name: "subagent".to_string(),
                    arguments: serde_json::json!({
                        "action": "spawn",
                        "role": "tester",
                        "task": "Illegal nested depth-2"
                    })
                    .to_string(),
                }]),
                MockResponse::Text("NESTED_SPAWN_REJECTED".to_string()),
            ],
            MockResponse::Text("NESTED_SPAWN_REJECTED".to_string()),
        )
        .build()
        .await;

    let cfg = build_mock_config(format!("{}/v1", server.url()));
    let supervisor = Arc::new(RunSupervisor::with_max_concurrent(2));
    let roles = default_orchestrate_roles();

    workspace_root::scope(WorkspaceRoot::fixed(dir.path()), async {
        let mut agent = build_orchestrator_agent(cfg, &roles, 2, 1, None, Arc::clone(&supervisor))
            .await
            .unwrap();
        agent
            .run_task("Spawn a coder that attempts a nested spawn")
            .await
            .unwrap();
        assert_eq!(
            agent.last_assistant_response().trim(),
            "BOUNDED_DEPTH_HANDLED"
        );
    })
    .await;

    let snaps = supervisor.list_detailed().await;
    assert_eq!(
        snaps.len(),
        1,
        "depth-2 spawn must be rejected before starting a second run: {snaps:?}"
    );

    let bodies = server.captured_request_bodies().await;
    assert!(
        bodies.iter().any(|b| b.contains("depth limit")),
        "expected depth limit error sent back to depth-1 subagent: {bodies:?}"
    );

    server.stop().await;
}

#[tokio::test]
async fn interactive_orchestrate_subagent_and_agents_share_single_run_supervisor() {
    let dir = tempfile::tempdir().unwrap();
    let server = MockLlmServer::builder()
        .with_route(
            "Selfware Multi-Agent Orchestrator",
            vec![
                MockResponse::ToolCalls(vec![MockToolCall {
                    id: "call_orch_spawn".to_string(),
                    name: "subagent".to_string(),
                    arguments: serde_json::json!({
                        "action": "spawn",
                        "role": "reviewer",
                        "task": "Summarize helper output",
                        "wait": true
                    })
                    .to_string(),
                }]),
                MockResponse::Text("SHARED_SUPERVISOR_OK".to_string()),
            ],
            MockResponse::Text("SHARED_SUPERVISOR_OK".to_string()),
        )
        .with_route(
            "You are a code reviewer",
            vec![MockResponse::Text("REVIEW_DONE".to_string())],
            MockResponse::Text("REVIEW_DONE".to_string()),
        )
        .build()
        .await;

    let cfg = build_mock_config(format!("{}/v1", server.url()));
    let supervisor = Arc::new(RunSupervisor::with_max_concurrent(2));
    let roles = default_orchestrate_roles();

    workspace_root::scope(WorkspaceRoot::fixed(dir.path()), async {
        let mut agent =
            build_orchestrator_agent(cfg.clone(), &roles, 2, 2, None, Arc::clone(&supervisor))
                .await
                .unwrap();
        let prompt = wrap_orchestrator_task_prompt("Summarize helper module", &roles, 2);
        agent.run_task(&prompt).await.unwrap();
        assert_eq!(
            agent.last_assistant_response().trim(),
            "SHARED_SUPERVISOR_OK"
        );

        // The subagent spawned by the model's tool call is immediately visible via `/subagent list` and `/agents`.
        let list_out = execute_subagent_slash_command(
            parse_subagent_slash("/subagent list").unwrap(),
            &supervisor,
            &cfg,
        )
        .await;
        assert!(list_out.contains("run-1"), "{list_out}");
        assert!(
            list_out.to_ascii_lowercase().contains("reviewer"),
            "{list_out}"
        );

        let agents_out = agents_and_subagents_status_text(&supervisor).await;
        assert!(agents_out.contains("run-1"), "{agents_out}");
        assert!(agents_out.contains("REVIEW_DONE"), "{agents_out}");

        let reap_out = execute_subagent_slash_command(
            parse_subagent_slash("/subagent reap").unwrap(),
            &supervisor,
            &cfg,
        )
        .await;
        assert!(
            reap_out.contains("Reaped 1 finished subagent"),
            "{reap_out}"
        );
    })
    .await;

    server.stop().await;
}

#[tokio::test]
async fn orchestrate_compact_context_subagent_preserves_non_core_allowlist() {
    let dir = tempfile::tempdir().unwrap();
    let server = MockLlmServer::builder()
        .with_route(
            "Selfware Multi-Agent Orchestrator",
            vec![
                MockResponse::ToolCalls(vec![MockToolCall {
                    id: "call_spawn_compact".to_string(),
                    name: "subagent".to_string(),
                    arguments: serde_json::json!({
                        "action": "spawn",
                        "role": "tester",
                        "tools": ["cargo_test"],
                        "task": "COMPACT_ALLOWLIST_CHILD",
                        "wait": true
                    })
                    .to_string(),
                }]),
                MockResponse::Text("COMPACT_ORCH_DONE".to_string()),
            ],
            MockResponse::Text("COMPACT_ORCH_DONE".to_string()),
        )
        .with_route(
            "COMPACT_ALLOWLIST_CHILD",
            vec![MockResponse::Text("CHILD_TESTER_DONE".to_string())],
            MockResponse::Text("CHILD_TESTER_DONE".to_string()),
        )
        .build()
        .await;

    let mut cfg = build_mock_config(format!("{}/v1", server.url()));
    cfg.context_length = 16_384;
    cfg.max_tokens = 2_048;

    let supervisor = Arc::new(RunSupervisor::with_max_concurrent(2));
    let roles = default_orchestrate_roles();

    workspace_root::scope(WorkspaceRoot::fixed(dir.path()), async {
        let mut agent = build_orchestrator_agent(cfg, &roles, 2, 2, None, Arc::clone(&supervisor))
            .await
            .unwrap();
        agent
            .run_task("Spawn compact tester subagent")
            .await
            .unwrap();
        assert_eq!(agent.last_assistant_response().trim(), "COMPACT_ORCH_DONE");
    })
    .await;

    let bodies = server.captured_request_bodies().await;
    let child_req = bodies
        .iter()
        .find(|b| b.contains("COMPACT_ALLOWLIST_CHILD"))
        .expect("expected child request in captured bodies");
    let parsed: serde_json::Value = serde_json::from_str(child_req).expect("valid child JSON");
    let tool_names: Vec<&str> = parsed["tools"]
        .as_array()
        .expect("tools array must be present")
        .iter()
        .filter_map(|t| t["function"]["name"].as_str())
        .collect();
    assert_eq!(
        tool_names,
        vec!["cargo_test"],
        "compact-context child subagent must receive its allowed non-core tool: {parsed}"
    );

    server.stop().await;
}
