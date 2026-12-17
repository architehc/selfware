use super::*;
use crate::agent::Agent;
use crate::config::{ComputerConfig, ExecutionMode, SafetyConfig, WindowPolicy};
use crate::lifecycle::TaskControl;
use crate::safety::tool_metadata::{
    classify_tool_metadata, normal_mode_call_needs_confirmation, subagent_call_is_read_only,
};
use crate::safety::SafetyChecker;
use crate::supervision::{RunStatus, RunSupervisor};
use crate::testing::mock_api::{MockLlmServer, MockToolCall};
use crate::tools::workspace_root::WorkspaceRoot;
use crate::tools::{Tool, ToolRegistry};
use serde_json::json;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

#[test]
fn subagent_tool_schema_and_metadata_contract() {
    let tool = SubagentTool::default();
    assert_eq!(tool.name(), "subagent");
    assert!(!tool.description().is_empty());

    let schema = tool.schema();
    assert_eq!(schema["type"], "object");
    let props = schema["properties"].as_object().unwrap();
    for key in [
        "action",
        "id",
        "task",
        "role",
        "message",
        "tools",
        "read_only",
        "wait",
        "timeout_secs",
        "tail",
    ] {
        assert!(props.contains_key(key), "missing schema property {key}");
    }
    assert_eq!(schema["required"], json!(["action"]));

    // Every registered tool in ToolRegistry has explicit safety metadata.
    let registry = ToolRegistry::new();
    assert!(registry.get("subagent").is_some());
    assert!(classify_tool_metadata("subagent").is_some());
}

#[test]
fn subagent_safety_checker_and_confirmation_policy() {
    let dir = tempfile::tempdir().unwrap();
    let allowed_dir = dir.path().to_string_lossy().to_string();
    let safety_cfg = SafetyConfig {
        allowed_paths: vec![format!("{allowed_dir}/**"), "./**".to_string()],
        denied_paths: vec!["**/secret_dir/**".to_string()],
        ..Default::default()
    };
    let checker = SafetyChecker::new(&safety_cfg);

    let ok_call = crate::api::types::ToolCall {
        id: "call-1".to_string(),
        call_type: "function".to_string(),
        function: crate::api::types::ToolFunction {
            name: "subagent".to_string(),
            arguments: json!({"action": "spawn", "task": "Read src/lib.rs"}).to_string(),
        },
    };
    assert!(checker.check_tool_call(&ok_call).is_ok());

    let bad_action = crate::api::types::ToolCall {
        id: "call-2".to_string(),
        call_type: "function".to_string(),
        function: crate::api::types::ToolFunction {
            name: "subagent".to_string(),
            arguments: json!({"action": "explode"}).to_string(),
        },
    };
    assert!(checker.check_tool_call(&bad_action).is_err());

    let denied_workspace = crate::api::types::ToolCall {
        id: "call-3".to_string(),
        call_type: "function".to_string(),
        function: crate::api::types::ToolFunction {
            name: "subagent".to_string(),
            arguments: json!({
                "action": "spawn",
                "task": "Work",
                "workspace": format!("{allowed_dir}/secret_dir/sub")
            })
            .to_string(),
        },
    };
    assert!(checker.check_tool_call(&denied_workspace).is_err());

    // Normal mode: list/status/logs/wait are read-only inspections; spawn asks.
    let grants = crate::safety::permissions::PermissionStore::new();
    for ro_action in ["list", "status", "logs", "wait"] {
        let args = json!({"action": ro_action, "id": "run-1"});
        assert!(subagent_call_is_read_only("subagent", &args));
        assert!(!normal_mode_call_needs_confirmation(
            "subagent",
            &args,
            &[],
            &grants
        ));
    }
    let spawn_args = json!({"action": "spawn", "task": "Edit file"});
    assert!(!subagent_call_is_read_only("subagent", &spawn_args));
    assert!(normal_mode_call_needs_confirmation(
        "subagent",
        &spawn_args,
        &[],
        &grants
    ));
}

#[tokio::test]
async fn subagent_tool_enforces_depth_limit_before_spawn() {
    let sup = Arc::new(RunSupervisor::new());
    let mut cfg = crate::test_support::mock_agent_config("http://127.0.0.1:9/v1");
    cfg.agent.max_subagent_depth = 2;

    let tool_at_limit =
        SubagentTool::with_runtime(sup, cfg, 2, 2, WorkspaceRoot::follow_process_cwd(), None);
    let err = tool_at_limit
        .execute(json!({"action": "spawn", "task": "Should be rejected"}))
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("depth limit"),
        "expected depth limit error, got: {err}"
    );
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn subagent_tool_lifecycle_actions_with_mock_server() {
    let _g = crate::test_support::ExecGuard::hold();
    let dir = tempfile::tempdir().unwrap();
    let target_file = dir.path().join("child_output.txt");
    let server = MockLlmServer::builder()
        .with_route(
            "Say done",
            vec![crate::testing::mock_api::MockResponse::Text(
                "done-1".to_string(),
            )],
            crate::testing::mock_api::MockResponse::Text("done-1".to_string()),
        )
        .with_route(
            "Write child_output.txt",
            vec![
                crate::testing::mock_api::MockResponse::ToolCalls(vec![MockToolCall {
                    id: "call_1".to_string(),
                    name: "file_write".to_string(),
                    arguments: json!({
                        "path": target_file.to_string_lossy(),
                        "content": "hello from subagent"
                    })
                    .to_string(),
                }]),
                crate::testing::mock_api::MockResponse::Text("wrote child_output.txt".to_string()),
            ],
            crate::testing::mock_api::MockResponse::Text("wrote child_output.txt".to_string()),
        )
        .build()
        .await;

    let mut cfg = crate::test_support::mock_agent_config(&format!("{}/v1", server.url()));
    cfg.agent.native_function_calling = true;
    cfg.computer = ComputerConfig {
        window_policy: Some(WindowPolicy {
            owned_title_prefix: Some("sw-".to_string()),
            ..Default::default()
        }),
    };

    let sup = Arc::new(RunSupervisor::new());
    let tool = SubagentTool::with_runtime(
        Arc::clone(&sup),
        cfg.clone(),
        0,
        2,
        WorkspaceRoot::fixed(dir.path()),
        None,
    );

    // 1. Spawn asynchronously and inspect list/status/logs/wait/reap
    let spawned = tool
        .execute(json!({
            "action": "spawn",
            "task": "Say done",
            "role": "coder"
        }))
        .await
        .unwrap();
    let id1 = spawned["id"].as_str().unwrap().to_string();

    let waited = tool
        .execute(json!({"action": "wait", "id": id1, "timeout_secs": 60}))
        .await
        .unwrap();
    assert_eq!(waited["status"], "Completed");
    assert_eq!(waited["final_output"], "done-1");

    let listed = tool.execute(json!({"action": "list"})).await.unwrap();
    assert_eq!(listed["count"], 1);

    let status = tool
        .execute(json!({"action": "status", "id": id1}))
        .await
        .unwrap();
    assert_eq!(status["status"], "Completed");

    let logs = tool
        .execute(json!({"action": "logs", "id": id1, "tail": 20}))
        .await
        .unwrap();
    assert!(logs["count"].as_u64().unwrap() >= 1);

    // 2. Spawn synchronously with wait=true and verify child tool mutation
    let sync_spawn = tool
        .execute(json!({
            "action": "spawn",
            "task": "Write child_output.txt",
            "wait": true,
            "timeout_secs": 60
        }))
        .await
        .unwrap();
    assert_eq!(sync_spawn["status"], "CompletedWithCaveat");
    assert_eq!(sync_spawn["succeeded"], false);
    assert_eq!(sync_spawn["mutating_tool_calls"], 1);
    assert_eq!(
        std::fs::read_to_string(&target_file).unwrap(),
        "hello from subagent"
    );

    // 3. Pause / resume / steer / abort on controlled run via SubagentTool
    let held = sup
        .spawn_controlled("controlled-via-tool".into(), |gate| async move {
            loop {
                if gate.wait_if_paused().await {
                    return Ok(());
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;

    let paused = tool
        .execute(json!({"action": "pause", "id": held.0}))
        .await
        .unwrap();
    assert_eq!(paused["status"], "Paused");

    let steered = tool
        .execute(json!({"action": "send", "id": held.0, "message": "pivot"}))
        .await
        .unwrap();
    assert_eq!(steered["mode"], "queued");

    let resumed = tool
        .execute(json!({"action": "resume", "id": held.0}))
        .await
        .unwrap();
    assert_eq!(resumed["status"], "Running");

    let killed = tool
        .execute(json!({"action": "kill", "id": held.to_string()}))
        .await
        .unwrap();
    assert_eq!(killed["status"], "Aborted");
    assert_eq!(sup.status(&held).await, Some(RunStatus::Aborted));

    let reaped = tool.execute(json!({"action": "reap"})).await.unwrap();
    assert_eq!(reaped["count"], 3);
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn agent_wiring_shares_task_control_and_activates_subagent_tool() {
    let _g = crate::test_support::ExecGuard::hold();
    let server = MockLlmServer::builder().with_response("ok").build().await;
    let mut cfg = crate::test_support::mock_agent_config(&format!("{}/v1", server.url()));
    cfg.execution_mode = ExecutionMode::AutoEdit;
    cfg.agent.native_function_calling = true;
    cfg.agent.max_subagent_depth = 2;

    let cancel = Arc::new(AtomicBool::new(false));
    let tc = TaskControl::new(Arc::clone(&cancel));
    let sup = Arc::new(RunSupervisor::new());

    let mut agent = Agent::new(cfg)
        .await
        .unwrap()
        .with_task_control(tc.clone())
        .with_cancel_token(Arc::clone(&cancel))
        .with_run_supervisor(Arc::clone(&sup))
        .with_subagent_depth(0, 2);

    // with_cancel_token with the same token must preserve the shared TaskControl.
    tc.enqueue_user_message("steer message");
    assert_eq!(
        agent.task_control().list_queued_messages(),
        vec!["steer message".to_string()]
    );

    assert!(agent.activate_tool("subagent"));
    assert!(!agent.needs_confirmation("subagent"));
    assert_eq!(agent.subagent_depth(), 0);
    assert_eq!(agent.max_subagent_depth(), 2);
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn subagent_compact_context_preserves_explicit_tool_allowlist() {
    let _g = crate::test_support::ExecGuard::hold();
    let dir = tempfile::tempdir().unwrap();
    let server = MockLlmServer::builder()
        .with_route(
            "COMPACT_ALLOWLIST_PROBE",
            vec![crate::testing::mock_api::MockResponse::Text(
                "ALLOWLIST_OK".to_string(),
            )],
            crate::testing::mock_api::MockResponse::Text("ALLOWLIST_OK".to_string()),
        )
        .build()
        .await;

    let mut cfg = crate::test_support::mock_agent_config(&format!("{}/v1", server.url()));
    cfg.model = "mock-compact-16k".to_string();
    cfg.context_length = 16_384;
    cfg.max_tokens = 2_048;
    cfg.agent.native_function_calling = true;

    let sup = Arc::new(RunSupervisor::new());
    let tool = SubagentTool::with_runtime(sup, cfg, 0, 2, WorkspaceRoot::fixed(dir.path()), None);

    let out = tool
        .execute(json!({
            "action": "spawn",
            "role": "tester",
            "tools": ["cargo_test"],
            "task": "COMPACT_ALLOWLIST_PROBE",
            "wait": true,
            "timeout_secs": 60
        }))
        .await
        .unwrap();
    assert_eq!(out["status"], "Completed");

    let bodies = server.captured_request_bodies().await;
    let step_body = bodies
        .iter()
        .find(|b| b.contains("COMPACT_ALLOWLIST_PROBE") && b.contains("\"tools\""))
        .unwrap_or_else(|| panic!("expected chat request with tools array, got: {bodies:?}"));
    let req: serde_json::Value = serde_json::from_str(step_body).unwrap();
    let names: Vec<&str> = req["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .filter_map(|t| t["function"]["name"].as_str())
        .collect();
    assert_eq!(
        names,
        vec!["cargo_test"],
        "expected cargo_test to be sent under 16384 context: {req}"
    );

    server.stop().await;
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn subagent_workspace_override_rejects_denied_dir_and_symlink() {
    let _g = crate::test_support::ExecGuard::hold();
    let dir = tempfile::tempdir().unwrap();
    let allowed_sub = dir.path().join("allowed_sub");
    let secret_dir = dir.path().join("secret_dir");
    std::fs::create_dir_all(&allowed_sub).unwrap();
    std::fs::create_dir_all(&secret_dir).unwrap();
    std::fs::write(secret_dir.join("token.txt"), "TOP_SECRET").unwrap();

    #[cfg(unix)]
    let link_to_blocked = {
        let link = dir.path().join("link_to_blocked");
        std::os::unix::fs::symlink(&secret_dir, &link).unwrap();
        link
    };

    let server = MockLlmServer::builder()
        .with_default_response(crate::testing::mock_api::MockResponse::Text(
            "ALLOWED_CHILD_RAN".to_string(),
        ))
        .build()
        .await;

    let allowed_dir = dir.path().to_string_lossy().to_string();
    let mut cfg = crate::test_support::mock_agent_config(&format!("{}/v1", server.url()));
    cfg.agent.native_function_calling = true;
    cfg.safety = SafetyConfig {
        allowed_paths: vec![
            format!("{allowed_dir}/**"),
            "./**".to_string(),
            "/**".to_string(),
        ],
        denied_paths: vec!["**/secret_dir/**".to_string()],
        ..Default::default()
    };

    // SafetyChecker::check_tool_call itself rejects direct denied directory override.
    let checker = SafetyChecker::with_working_dir(&cfg.safety, dir.path().to_path_buf());
    let direct_call = crate::api::types::ToolCall {
        id: "call-denied-dir".to_string(),
        call_type: "function".to_string(),
        function: crate::api::types::ToolFunction {
            name: "subagent".to_string(),
            arguments: json!({
                "action": "spawn",
                "task": "Should be blocked",
                "workspace": secret_dir.to_string_lossy()
            })
            .to_string(),
        },
    };
    assert!(
        checker.check_tool_call(&direct_call).is_err(),
        "SafetyChecker must reject workspace matching **/secret_dir/**"
    );

    let sup = Arc::new(RunSupervisor::new());
    let tool = SubagentTool::with_runtime(sup, cfg, 0, 2, WorkspaceRoot::fixed(dir.path()), None);

    // 1. Direct denied directory override must be rejected.
    let direct_err = tool
        .execute(json!({
            "action": "spawn",
            "task": "Access secret_dir",
            "workspace": secret_dir.to_string_lossy()
        }))
        .await
        .unwrap_err();
    assert!(
        direct_err.to_string().contains("denied"),
        "expected denied error for direct secret_dir, got: {direct_err}"
    );

    // 2. Symlink (relative and absolute) pointing into secret_dir must be rejected.
    #[cfg(unix)]
    {
        for symlink_arg in [
            "link_to_blocked".to_string(),
            link_to_blocked.to_string_lossy().to_string(),
        ] {
            let link_err = tool
                .execute(json!({
                    "action": "spawn",
                    "task": "Access symlinked secret_dir",
                    "workspace": symlink_arg
                }))
                .await
                .unwrap_err();
            assert!(
                link_err.to_string().contains("denied"),
                "expected denied error for symlink {symlink_arg}, got: {link_err}"
            );
        }
    }

    // 3. Private discovery directories (including alternate case) must be rejected.
    for priv_name in [".claude", ".Claude", ".git", ".selfware"] {
        let priv_dir = dir.path().join(priv_name);
        std::fs::create_dir_all(&priv_dir).unwrap();
        let err = tool
            .execute(json!({
                "action": "spawn",
                "task": "Attempt private workspace",
                "workspace": priv_dir.to_string_lossy()
            }))
            .await
            .expect_err("private discovery workspace override must be refused");
        assert!(
            err.to_string().contains("private") || err.to_string().contains("Blocked"),
            "unexpected error for {priv_name}: {err}"
        );
    }

    // 4. Legitimate allowed subdirectory succeeds (both relative and absolute).
    for ok_arg in [
        "allowed_sub".to_string(),
        allowed_sub.to_string_lossy().to_string(),
    ] {
        let ok = tool
            .execute(json!({
                "action": "spawn",
                "task": "Work in allowed_sub",
                "workspace": ok_arg,
                "wait": true,
                "timeout_secs": 60
            }))
            .await
            .unwrap();
        assert_eq!(ok["status"], "CompletedWithCaveat");
        assert_eq!(ok["final_output"], "ALLOWED_CHILD_RAN");
    }

    server.stop().await;
}
