//! Deterministic E2E tests for M9 Subagent Lifecycle, Cooperative Abort/Timeout,
//! Orchestrator REPL Non-TTY Piped Fallback, and M8 Paste UX Parity.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use assert_cmd::Command;
use selfware::cli::orchestrate_cmd::{
    build_orchestrator_agent, default_orchestrate_roles, run_orchestrate_repl_with_source,
    OrchestrateOptions, ScriptedOrchestrateSource,
};
use selfware::cli::subagent_cmd::{
    agents_and_subagents_status_text, execute_subagent_slash_command, parse_subagent_slash,
};
use selfware::config::{AgentConfig, Config, ExecutionMode, RetrySettings, SafetyConfig};
use selfware::input::command_registry;
use selfware::input::paste::{normalize_paste_payload, PasteInsertion, PasteStore};
use selfware::input::{InputConfig, SelfwareEditor};
use selfware::supervision::{RunStatus, RunSupervisor, SubagentStartSpec};
use selfware::testing::mock_api::{MockLlmServer, MockResponse, MockToolCall};
use selfware::tools::workspace_root::{self, WorkspaceRoot};

fn build_mock_config(endpoint: String, workdir: &Path) -> Config {
    let _ = workdir;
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
            max_iterations: 8,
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
        ..Default::default()
    }
}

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
    let cfg_path = dir.join("selfware.test.toml");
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

#[tokio::test]
async fn subagent_slash_full_lifecycle_with_mock_server() {
    let dir = tempfile::tempdir().unwrap();
    let sample = dir.path().join("target.txt");
    std::fs::write(&sample, "hello lifecycle\n").unwrap();

    // Turn 1: delayed tool_call (gives pause + steer a deterministic window during turn 1).
    // Turn 2: final answer after receiving [Live operator update...] from steer.
    let server = MockLlmServer::builder()
        .with_latency(180)
        .with_tool_calls(vec![MockToolCall {
            id: "call_read_1".to_string(),
            name: "file_read".to_string(),
            arguments: serde_json::json!({ "path": sample.to_string_lossy() }).to_string(),
        }])
        .with_response("LIFECYCLE_COMPLETE")
        .with_default_response(MockResponse::Text("FALLBACK_DONE".to_string()))
        .build()
        .await;

    let cfg = build_mock_config(format!("{}/v1", server.url()), dir.path());
    let supervisor = Arc::new(RunSupervisor::with_max_concurrent(4));
    let root = WorkspaceRoot::fixed(dir.path());

    workspace_root::scope(root, async {
        // 1. Spawn via `/subagent spawn --role coder ...`
        let spawn_action =
            parse_subagent_slash("/subagent spawn --role coder Inspect target.txt").unwrap();
        let spawn_out = execute_subagent_slash_command(spawn_action, &supervisor, &cfg).await;
        assert!(
            spawn_out.contains("Spawned subagent run-1") && spawn_out.contains("Coder"),
            "unexpected spawn output: {spawn_out}"
        );

        // 2. List & status while active
        let list_out = execute_subagent_slash_command(
            parse_subagent_slash("/subagent list").unwrap(),
            &supervisor,
            &cfg,
        )
        .await;
        assert!(list_out.contains("run-1"), "list missing run-1: {list_out}");
        assert!(list_out.contains("Coder"), "list missing role: {list_out}");

        let status_out = execute_subagent_slash_command(
            parse_subagent_slash("/subagent status run-1").unwrap(),
            &supervisor,
            &cfg,
        )
        .await;
        assert!(
            status_out.contains("Subagent run-1"),
            "status missing run-1: {status_out}"
        );

        // 3. Pause -> steer -> resume
        let pause_out = execute_subagent_slash_command(
            parse_subagent_slash("/subagent pause run-1").unwrap(),
            &supervisor,
            &cfg,
        )
        .await;
        assert!(pause_out.contains("Paused run-1"), "{pause_out}");

        let steer_out = execute_subagent_slash_command(
            parse_subagent_slash("/subagent steer run-1 Check edge cases now").unwrap(),
            &supervisor,
            &cfg,
        )
        .await;
        assert!(steer_out.contains("Steered run-1"), "{steer_out}");

        let resume_out = execute_subagent_slash_command(
            parse_subagent_slash("/subagent resume run-1").unwrap(),
            &supervisor,
            &cfg,
        )
        .await;
        assert!(resume_out.contains("Resumed run-1"), "{resume_out}");

        // 4. Wait for completion
        let wait_out = execute_subagent_slash_command(
            parse_subagent_slash("/subagent wait run-1").unwrap(),
            &supervisor,
            &cfg,
        )
        .await;
        assert!(
            wait_out.contains("LIFECYCLE_COMPLETE") || wait_out.contains("FALLBACK_DONE"),
            "wait output missing completion text: {wait_out}"
        );

        // 5. Logs reflect events and final output
        let logs_out = execute_subagent_slash_command(
            parse_subagent_slash("/subagent logs run-1 20").unwrap(),
            &supervisor,
            &cfg,
        )
        .await;
        assert!(logs_out.contains("Logs for run-1"), "{logs_out}");

        // 6. Live `/agents` output includes live subagent + static roster
        let agents_out = agents_and_subagents_status_text(&supervisor).await;
        assert!(
            agents_out.contains("run-1") && agents_out.contains("Archie"),
            "agents_and_subagents_status_text missing expected entries: {agents_out}"
        );

        // 7. Reap finished entries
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

    let bodies = server.captured_request_bodies().await;
    assert!(
        bodies.iter().any(
            |b| b.contains("Live operator update received while running")
                && b.contains("Check edge cases now")
        ),
        "steered guidance never reached MockLlmServer: {bodies:?}"
    );

    server.stop().await;
}

#[tokio::test]
async fn subagent_cooperative_abort_and_timeout_under_500ms_without_sigterm() {
    let dir = tempfile::tempdir().unwrap();
    let server = MockLlmServer::builder()
        .with_default_response(MockResponse::DelayedText {
            text: "too slow".to_string(),
            latency_ms: 5_000,
        })
        .build()
        .await;

    let cfg = build_mock_config(format!("{}/v1", server.url()), dir.path());
    let supervisor = Arc::new(RunSupervisor::with_max_concurrent(4));
    let root = WorkspaceRoot::fixed(dir.path());

    workspace_root::scope(root, async {
        // Part A: Cooperative abort via `/subagent abort all` settles < 500ms
        let spawn_out = execute_subagent_slash_command(
            parse_subagent_slash("/subagent spawn slow task 1").unwrap(),
            &supervisor,
            &cfg,
        )
        .await;
        assert!(spawn_out.contains("run-1"), "{spawn_out}");

        let t0 = Instant::now();
        let abort_out = execute_subagent_slash_command(
            parse_subagent_slash("/subagent abort all").unwrap(),
            &supervisor,
            &cfg,
        )
        .await;
        let abort_elapsed = t0.elapsed();
        assert!(abort_out.contains("Aborted"), "{abort_out}");
        assert!(
            abort_elapsed < Duration::from_millis(500),
            "cooperative abort took {abort_elapsed:?}, expected < 500ms"
        );
        assert_eq!(
            supervisor.status(&selfware::supervision::RunId(1)).await,
            Some(RunStatus::Aborted)
        );

        // Part B: Timeout on `start_subagent` settles < 500ms once running (against 5s LLM latency)
        let spec = SubagentStartSpec::new("slow timed task", cfg.clone())
            .with_timeout(Duration::from_millis(150))
            .with_workspace_root(WorkspaceRoot::fixed(dir.path()));
        let id2 = supervisor.start_subagent(spec).await.unwrap();
        let mut rx = supervisor.attach(&id2).await.unwrap();
        let _ = tokio::time::timeout(Duration::from_secs(3), async {
            while let Ok(ev) = rx.recv().await {
                if matches!(ev, selfware::agent::tui_events::AgentEvent::Started) {
                    break;
                }
            }
        })
        .await;
        let t1 = Instant::now();
        let outcome = supervisor
            .wait_result(&id2, Some(Duration::from_secs(2)))
            .await
            .unwrap();
        let timeout_elapsed = t1.elapsed();
        assert!(
            timeout_elapsed < Duration::from_millis(500),
            "timed-out subagent took {timeout_elapsed:?} after Started, expected < 500ms"
        );
        assert_eq!(
            outcome.status,
            RunStatus::Failed,
            "timed-out subagent must settle as Failed (not Aborted), got {:?}",
            outcome.status
        );
        assert!(
            outcome
                .error
                .as_deref()
                .is_some_and(|e| e.contains("subagent timed out")),
            "expected timeout error on outcome, got: {:?}",
            outcome.error
        );
        let mut saw_timeout_error_event = false;
        while let Ok(ev) = rx.try_recv() {
            if let selfware::agent::tui_events::AgentEvent::Error { message } = ev {
                if message.contains("subagent timed out") {
                    saw_timeout_error_event = true;
                }
            }
        }
        assert!(
            saw_timeout_error_event,
            "timed-out subagent must emit AgentEvent::Error carrying the timeout reason"
        );
    })
    .await;

    server.stop().await;
}

#[tokio::test]
async fn orchestrate_repl_piped_non_tty_and_m8_paste_ux_parity() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();

    let server = MockLlmServer::builder()
        .with_default_response(MockResponse::Text("MULTILINE_TASK_OK".to_string()))
        .build()
        .await;
    let endpoint_v1 = format!("{}/v1", server.url());
    let cfg_path = write_cli_toml(dir.path(), &endpoint_v1);

    // 1. Non-TTY piped binary run with CRLF + `/help`, `/roles`, `/subagent list`, `/agents`, `/bogus`, `/quit`
    let cfg_c1 = cfg_path.clone();
    let workdir_1 = dir.path().to_path_buf();
    let home_1 = home.path().to_path_buf();
    let ep_1 = endpoint_v1.clone();
    let out1 = tokio::task::spawn_blocking(move || {
        isolated_selfware_cmd(&workdir_1, &home_1)
            .args([
                "-c",
                cfg_c1.to_str().unwrap(),
                "-C",
                workdir_1.to_str().unwrap(),
                "-m",
                "yolo",
                "orchestrate",
                "--roles",
                "architect,coder",
            ])
            .env("SELFWARE_ENDPOINT", ep_1)
            .env("SELFWARE_API_KEY", "test-key")
            .env("SELFWARE_SKIP_ENDPOINT_PREFLIGHT", "1")
            .write_stdin("/help\r\n/roles\r\n/subagent list\r\n/agents\r\n/bogus_cmd\r\n/quit\r\n")
            .output()
            .unwrap()
    })
    .await
    .unwrap();

    let stdout1 = String::from_utf8_lossy(&out1.stdout);
    let stderr1 = String::from_utf8_lossy(&out1.stderr);
    assert!(
        out1.status.success(),
        "orchestrate piped REPL failed: status={:?}\nstdout={stdout1}\nstderr={stderr1}",
        out1.status
    );
    assert!(stdout1.contains("Orchestrator REPL Commands"), "{stdout1}");
    assert!(stdout1.contains("Architect, Coder"), "{stdout1}");
    assert!(
        stdout1.contains("No active or completed subagents"),
        "{stdout1}"
    );
    assert!(stdout1.contains("Archie"), "{stdout1}");
    assert!(stdout1.contains("Unknown command"), "{stdout1}");

    // 2. Non-TTY piped binary run WITHOUT `/quit` — must exit cleanly on EOF without spinning
    let cfg_c2 = cfg_path.clone();
    let workdir_2 = dir.path().to_path_buf();
    let home_2 = home.path().to_path_buf();
    let ep_2 = endpoint_v1.clone();
    let out2 = tokio::task::spawn_blocking(move || {
        isolated_selfware_cmd(&workdir_2, &home_2)
            .args([
                "-c",
                cfg_c2.to_str().unwrap(),
                "-C",
                workdir_2.to_str().unwrap(),
                "-m",
                "yolo",
                "orch",
            ])
            .env("SELFWARE_ENDPOINT", ep_2)
            .env("SELFWARE_API_KEY", "test-key")
            .env("SELFWARE_SKIP_ENDPOINT_PREFLIGHT", "1")
            .write_stdin("/roles\r\n/agents\r\n")
            .output()
            .unwrap()
    })
    .await
    .unwrap();
    assert!(out2.status.success(), "orchestrate EOF exit failed");

    // 3. M8 PasteStore chip expansion + `\r\n` / trailing `\n` stripping + multiline slash guard
    assert_eq!(
        normalize_paste_payload("alpha\r\nbeta\r\n\n"),
        "alpha\nbeta"
    );

    let mut store = PasteStore::new();
    let pasted = "/api/v1/health\r\nline2\r\nline3\r\nline4\r\n\n";
    let outcome = store.ingest_paste(pasted);
    let chip = match outcome {
        PasteInsertion::Chip { token, .. } => {
            assert!(
                token.starts_with("[Pasted text #1 +"),
                "unexpected chip: {token}"
            );
            token
        }
        other => panic!("expected Chip for 4-line paste, got {other:?}"),
    };
    let expanded = store.expand_and_clear(&chip);
    assert_eq!(expanded, "/api/v1/health\nline2\nline3\nline4");

    // Verify SelfwareEditor::with_custom_prompt initializes with M9 commands registered.
    let editor = SelfwareEditor::with_custom_prompt(
        InputConfig {
            history_path: None,
            commands: command_registry::command_names(),
            ..Default::default()
        },
        "🎛️ ",
        "❯ ",
    );
    assert!(
        editor.is_ok(),
        "SelfwareEditor::with_custom_prompt should construct cleanly: {:?}",
        editor.err()
    );

    // Feed expanded multiline `/`-prefixed paste through orchestrator REPL:
    // must NOT be rejected as an unknown slash command; must reach MockLlmServer.
    let cfg = build_mock_config(endpoint_v1, dir.path());
    let supervisor = Arc::new(RunSupervisor::with_max_concurrent(2));
    let roles = default_orchestrate_roles();
    let opts = OrchestrateOptions::default();
    let mut agent = build_orchestrator_agent(cfg, &roles, 2, 2, None, Arc::clone(&supervisor))
        .await
        .unwrap();
    let mut source = ScriptedOrchestrateSource::from_lines([expanded.clone(), "/quit".to_string()]);
    workspace_root::scope(WorkspaceRoot::fixed(dir.path()), async {
        run_orchestrate_repl_with_source(&mut agent, &supervisor, &roles, &opts, &mut source)
            .await
            .unwrap();
    })
    .await;

    let bodies = server.captured_request_bodies().await;
    assert!(
        bodies
            .iter()
            .any(|b| b.contains("/api/v1/health") && b.contains("line4")),
        "expanded multiline paste did not reach LLM unchanged: {bodies:?}"
    );

    server.stop().await;
}

#[tokio::test]
async fn orchestrate_repl_multiline_slash_pastes_bypass_dispatch_and_logs_zero_returns_zero() {
    let dir = tempfile::tempdir().unwrap();
    let server = MockLlmServer::builder()
        .with_default_response(MockResponse::Text("MULTILINE_ORCH_OK".to_string()))
        .build()
        .await;
    let endpoint_v1 = format!("{}/v1", server.url());
    let cfg = build_mock_config(endpoint_v1, dir.path());
    let supervisor = Arc::new(RunSupervisor::with_max_concurrent(2));
    let roles = default_orchestrate_roles();
    let opts = OrchestrateOptions::default();
    let mut agent =
        build_orchestrator_agent(cfg.clone(), &roles, 2, 2, None, Arc::clone(&supervisor))
            .await
            .unwrap();

    // 1. Multiline `/subagent list\nline2\nline3\nline4`, `/orchestrate task\nline2`,
    // and `/swarm task\nline2` must NOT be intercepted as slash commands — they must
    // reach MockLlmServer verbatim.
    let multiline_subagent = "/subagent list\nline2\nline3\nline4".to_string();
    let multiline_orch = "/orchestrate inspect repo\nline2".to_string();
    let multiline_swarm = "/swarm check tests\nline2".to_string();
    let mut source = ScriptedOrchestrateSource::from_lines([
        multiline_subagent.clone(),
        multiline_orch.clone(),
        multiline_swarm.clone(),
        "/quit".to_string(),
    ]);
    workspace_root::scope(WorkspaceRoot::fixed(dir.path()), async {
        run_orchestrate_repl_with_source(&mut agent, &supervisor, &roles, &opts, &mut source)
            .await
            .unwrap();
    })
    .await;

    let bodies = server.captured_request_bodies().await;
    assert!(
        bodies
            .iter()
            .any(|b| b.contains("/subagent list\\nline2\\nline3\\nline4")),
        "multiline /subagent paste must pass through verbatim to LLM: {bodies:?}"
    );
    assert!(
        bodies.iter().any(|b| {
            b.contains("/orchestrate inspect repo\\nline2")
                && !b.contains("Orchestrate the following task using the `subagent` tool")
        }),
        "multiline /orchestrate paste must pass through verbatim without slash wrapping: {bodies:?}"
    );
    assert!(
        bodies.iter().any(|b| {
            b.contains("/swarm check tests\\nline2")
                && !b.contains("Orchestrate the following task using the `subagent` tool")
        }),
        "multiline /swarm paste must pass through verbatim without slash wrapping: {bodies:?}"
    );

    // 2. `/subagent logs <id> 0` must return 0 entries (not clamp 0 -> 1).
    workspace_root::scope(WorkspaceRoot::fixed(dir.path()), async {
        let spawn_out = execute_subagent_slash_command(
            parse_subagent_slash("/subagent spawn Say done").unwrap(),
            &supervisor,
            &cfg,
        )
        .await;
        assert!(spawn_out.contains("run-1"), "{spawn_out}");
        let _ = execute_subagent_slash_command(
            parse_subagent_slash("/subagent wait run-1").unwrap(),
            &supervisor,
            &cfg,
        )
        .await;
        let logs_zero = execute_subagent_slash_command(
            parse_subagent_slash("/subagent logs run-1 0").unwrap(),
            &supervisor,
            &cfg,
        )
        .await;
        assert!(
            logs_zero.contains("Logs for run-1 (0 entries):"),
            "expected 0 log entries for tail=0, got: {logs_zero}"
        );
    })
    .await;

    server.stop().await;
}
