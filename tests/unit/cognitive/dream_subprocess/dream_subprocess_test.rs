use super::*;
use tempfile::tempdir;

#[tokio::test]
async fn test_autodream_config_default() {
    let config = AutoDreamConfig::default();
    assert_eq!(config.model, "qwen3.5-9b");
    assert_eq!(config.timeout_secs, 300);
    assert!(config.prefer_local);
}

#[tokio::test]
async fn test_orient_phase() {
    let dir = tempdir().unwrap();

    // Create some session files
    tokio::fs::create_dir(dir.path().join(".selfware"))
        .await
        .unwrap();
    tokio::fs::write(dir.path().join(".selfware").join("session_1.json"), "{}")
        .await
        .unwrap();
    tokio::fs::write(dir.path().join(".selfware").join("memory_log.jsonl"), "")
        .await
        .unwrap();

    let files = orient_phase(dir.path()).await.unwrap();
    assert_eq!(files.len(), 2);
}

#[tokio::test]
async fn test_gather_phase_empty() {
    let files: Vec<PathBuf> = Vec::new();
    let (memories, gather_errors) = gather_phase(&files, 5).await.unwrap();
    assert!(memories.is_empty());
    assert!(gather_errors.is_empty());
}

#[tokio::test]
async fn test_prune_and_index_creates_memory_file() {
    let dir = tempdir().unwrap();
    let dream_config = DreamConfig::new().with_base_dir(dir.path());

    let count = prune_and_index_phase("test_project", &dream_config, None)
        .await
        .unwrap();
    assert_eq!(count, 0);

    // MEMORY.md should be created
    let memory_path = dream_config.memory_file_path("test_project");
    assert!(memory_path.exists());
}

#[test]
fn test_dream_result_builder() {
    let result = DreamResult::success(vec![DreamPhase::Orient])
        .with_phase(DreamPhase::Gather)
        .with_consolidated(10)
        .with_pruned(5);

    assert!(result.success);
    assert_eq!(result.phases_completed.len(), 2);
    assert_eq!(result.memories_consolidated, 10);
    assert_eq!(result.memories_pruned, 5);
}

// ── /dream force backend fixes (whole-repo review, P2) ──

#[test]
fn test_from_user_config_picks_up_user_backend() {
    let _env = crate::test_support::EnvGuard::capture(&["SELFWARE_CONFIG"]);
    let dir = tempdir().unwrap();
    let config_path = dir.path().join("selfware.toml");
    std::fs::write(
        &config_path,
        "endpoint = \"http://127.0.0.1:9999/v1\"\nmodel = \"dream-test-model\"\n",
    )
    .unwrap();
    _env.set("SELFWARE_CONFIG", &config_path);

    let config = AutoDreamConfig::from_user_config();
    assert_eq!(config.endpoint, "http://127.0.0.1:9999/v1");
    assert_eq!(config.model, "dream-test-model");
}

#[test]
fn test_count_consolidated_entries() {
    let content = "# Project Memory\n\n## Facts (consolidated)\n- fact A\n- fact B\n\n## Preferences (user-defined)\n- pref C\n";
    assert_eq!(count_consolidated_entries(content), 3);
    assert_eq!(count_consolidated_entries(""), 0);
    assert_eq!(count_consolidated_entries("no sections\n- orphan\n"), 0);
}

/// A dream fixture: project with a parseable session log + a mock LLM
/// serving the consolidation response.
async fn dream_fixture(
    response: &str,
) -> (
    tempfile::TempDir,
    tempfile::TempDir,
    AutoDreamConfig,
    DreamConfig,
    crate::testing::mock_api::MockLlmServer,
) {
    let project = tempdir().unwrap();
    let memory_dir = tempdir().unwrap();
    tokio::fs::create_dir(project.path().join(".selfware"))
        .await
        .unwrap();
    tokio::fs::write(
        project.path().join(".selfware").join("session_1.json"),
        "- [2026-07-01] Project uses Rust\n- [2026-07-02] Tests are thorough\n",
    )
    .await
    .unwrap();

    let server = crate::testing::mock_api::MockLlmServer::builder()
        .with_response(response)
        .build()
        .await;
    let auto_config = AutoDreamConfig::default()
        .with_endpoint(format!("{}/v1", server.url()))
        .with_model("mock-dream-model");
    let dream_config = DreamConfig::new().with_base_dir(memory_dir.path());
    (project, memory_dir, auto_config, dream_config, server)
}

#[tokio::test]
async fn test_run_dream_consolidation_uses_configured_backend_and_keeps_content() {
    let (project, memory_dir, auto_config, dream_config, server) =
        dream_fixture("## Facts (consolidated)\n- Project uses Rust\n- Tests are thorough\n").await;

    let result =
        run_dream_consolidation(project.path(), "test_project", &auto_config, &dream_config)
            .await
            .unwrap();

    assert!(
        result.success,
        "dream should succeed against the mock backend: {:?}",
        result.errors
    );
    assert_eq!(result.memories_consolidated, 2);
    // The mock only answers /v1/chat/completions — a hit proves the
    // correct URL was used (the old code POSTed to the bare endpoint).
    assert_eq!(server.captured_request_bodies().await.len(), 1);

    // The consolidation content is NOT discarded: it lands in MEMORY.md.
    let memory_path = dream_config.memory_file_path("test_project");
    let memory = std::fs::read_to_string(&memory_path).unwrap();
    assert!(
        memory.contains("Project uses Rust"),
        "consolidated content persisted: {}",
        memory
    );
    let _ = memory_dir;
}

#[tokio::test]
async fn test_run_dream_consolidation_backend_error_reports_failure() {
    let project = tempdir().unwrap();
    let memory_dir = tempdir().unwrap();
    tokio::fs::create_dir(project.path().join(".selfware"))
        .await
        .unwrap();
    tokio::fs::write(
        project.path().join(".selfware").join("session_1.json"),
        "- [2026-07-01] Project uses Rust\n",
    )
    .await
    .unwrap();

    // 400 is terminal (no retry backoff) — the point is that ANY backend
    // error must surface as an honest failure, not a discarded-call
    // "success".
    let server = crate::testing::mock_api::MockLlmServer::builder()
        .with_error(400, "bad request")
        .build()
        .await;
    let auto_config = AutoDreamConfig::default()
        .with_endpoint(format!("{}/v1", server.url()))
        .with_model("mock-dream-model");
    let dream_config = DreamConfig::new().with_base_dir(memory_dir.path());

    let result =
        run_dream_consolidation(project.path(), "test_project", &auto_config, &dream_config)
            .await
            .unwrap();

    assert!(
        !result.success,
        "backend failure must be reported as failure, not success"
    );
    assert!(
        result.errors.iter().any(|e| e.contains("Consolidate")),
        "consolidation error recorded: {:?}",
        result.errors
    );
}

#[tokio::test]
async fn test_spawn_autodream_runs_in_process_and_returns_real_result() {
    let (project, memory_dir, auto_config, dream_config, server) =
        dream_fixture("## Facts (consolidated)\n- Project uses Rust\n").await;

    let mut handle = spawn_autodream(project.path(), "test_project", &auto_config, &dream_config)
        .await
        .unwrap();
    let result = handle
        .wait_with_timeout(Duration::from_secs(30))
        .await
        .unwrap();

    // The handle returns the REAL DreamResult — not a fabricated
    // all-phases success with a fabricated 0 consolidation count.
    assert!(result.success, "spawn result: {:?}", result.errors);
    assert_eq!(result.memories_consolidated, 1);
    assert!(!handle.is_running().await);
    let _ = (memory_dir, server);
}

#[cfg(unix)]
#[tokio::test]
async fn test_orient_and_prune_reject_symlinks() {
    let dir = tempdir().unwrap();
    let outside = tempdir().unwrap();
    let secret = outside.path().join("secret_session.json");
    std::fs::write(&secret, "- [2026-07-01] leaked secret\n").unwrap();

    // 1. Symlinked session file inside .selfware is skipped by orient_phase
    let sw_dir = dir.path().join(".selfware");
    std::fs::create_dir(&sw_dir).unwrap();
    std::os::unix::fs::symlink(&secret, sw_dir.join("session_symlink.json")).unwrap();
    std::fs::write(sw_dir.join("session_real.json"), "{}").unwrap();

    let files = orient_phase(dir.path()).await.unwrap();
    assert_eq!(files.len(), 1);
    assert!(files[0].ends_with("session_real.json"));

    // 2. Symlinked .selfware directory itself is rejected by orient_phase
    let dir2 = tempdir().unwrap();
    std::os::unix::fs::symlink(outside.path(), dir2.path().join(".selfware")).unwrap();
    let files2 = orient_phase(dir2.path()).await.unwrap();
    assert!(files2.is_empty());

    // 3. Symlinked MEMORY.md is rejected by prune_and_index_phase
    let mem_base = tempdir().unwrap();
    let dream_config = DreamConfig::new().with_base_dir(mem_base.path());
    let mem_path = dream_config.memory_file_path("test_project");
    std::fs::create_dir_all(mem_path.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&secret, &mem_path).unwrap();

    let err = prune_and_index_phase("test_project", &dream_config, Some("- fact"))
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("dream memory file"),
        "expected symlink rejection for dream memory file, got: {err}"
    );

    // 4. Full dream run with failing prune phase must report success == false (Rule 3)
    let (project, _memory_dir, auto_config, _fixture_dream_config, _server) =
        dream_fixture("## Facts (consolidated)\n- Project uses Rust\n").await;
    let res = run_dream_consolidation(project.path(), "test_project", &auto_config, &dream_config)
        .await
        .unwrap();
    assert!(
        !res.success,
        "dream must not report success when Prune & Index fails: {:?}",
        res.errors
    );
}

#[tokio::test]
async fn test_gather_phase_parses_jsonl_and_md_and_skips_empty_json() {
    let dir = tempdir().unwrap();
    let sw_dir = dir.path().join(".selfware");
    tokio::fs::create_dir(&sw_dir).await.unwrap();
    tokio::fs::write(
        sw_dir.join("session_log.jsonl"),
        "{}\n{\"date\":\"2026-07-01\",\"memory\":\"JSONL memory entry\"}\n",
    )
    .await
    .unwrap();
    tokio::fs::write(
        sw_dir.join("memory_notes.md"),
        "- [2026-07-02] Markdown memory entry\n",
    )
    .await
    .unwrap();

    let files = orient_phase(dir.path()).await.unwrap();
    assert_eq!(files.len(), 2);

    let (memories, gather_errors) = gather_phase(&files, 10).await.unwrap();
    assert!(gather_errors.is_empty(), "{gather_errors:?}");
    assert_eq!(memories.len(), 2);
    assert!(memories.iter().any(|m| m.content == "JSONL memory entry"));
    assert!(memories
        .iter()
        .any(|m| m.content == "Markdown memory entry"));
}

#[tokio::test]
async fn test_autodream_timeout_and_kill_release_consolidation_lock() {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };

    struct MarkDropped(Arc<AtomicBool>);
    impl Drop for MarkDropped {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    let project = tempdir().unwrap();
    let memory_dir = tempdir().unwrap();
    let dream_config = DreamConfig::new().with_base_dir(memory_dir.path());
    let lock_path = dream_config.state_path().join("dream.lock");

    // Acquire and transfer the lock guard just like check_and_spawn_autodream does.
    let mut state = DreamState::load(&dream_config.state_path()).unwrap();
    assert!(state.acquire_consolidation_lock());
    let lock_guard = state
        .take_consolidation_lock_guard()
        .expect("acquired DreamState must yield a DreamLockGuard");
    assert!(lock_path.exists());

    // Spawn a slow task holding the guard and trigger wait_with_timeout -> must abort,
    // await task drop, and unlink dream.lock cleanly ONCE from the guard.
    let task_dropped = Arc::new(AtomicBool::new(false));
    let task_dropped_inner = Arc::clone(&task_dropped);
    let slow_task = tokio::spawn(async move {
        let _lock_guard = lock_guard;
        let _drop_marker = MarkDropped(task_dropped_inner);
        tokio::time::sleep(Duration::from_secs(60)).await;
        Ok(DreamResult::failure("never reached"))
    });
    let mut handle = AutoDreamHandle {
        task: Some(slow_task),
        project_key: "timeout_test".to_string(),
        start_time: std::time::Instant::now(),
    };
    let res = handle
        .wait_with_timeout(Duration::from_millis(1))
        .await
        .unwrap();
    assert!(!res.success);
    assert!(
        task_dropped.load(Ordering::SeqCst),
        "timed-out autoDream must await task cancellation before returning"
    );
    assert!(
        !lock_path.exists(),
        "timed-out autoDream must remove dream.lock via its guard"
    );

    // Re-acquire + transfer guard immediately while `handle` (the timed-out old handle)
    // is STILL alive, then drop `handle` -> must NOT delete the new dream's `dream.lock`!
    let mut state2 = DreamState::load(&dream_config.state_path()).unwrap();
    assert!(
        state2.acquire_consolidation_lock(),
        "next dream must be able to acquire lock after timeout"
    );
    let lock_guard2 = state2
        .take_consolidation_lock_guard()
        .expect("re-acquired DreamState must yield a DreamLockGuard");
    assert!(lock_path.exists());
    assert!(crate::cognitive::dream::is_dream_lock_active(&lock_path));

    // Dropping the old timed-out AutoDreamHandle must NOT disturb the newer dream's lock.
    drop(handle);
    assert!(
        lock_path.exists(),
        "dropping old timed-out handle must NOT delete newer dream's dream.lock"
    );
    assert!(
        crate::cognitive::dream::is_dream_lock_active(&lock_path),
        "dropping old timed-out handle must keep newer dream's lock active"
    );

    let task2_dropped = Arc::new(AtomicBool::new(false));
    let drop_marker2 = MarkDropped(Arc::clone(&task2_dropped));
    let slow_task2 = tokio::spawn(async move {
        let _lock_guard = lock_guard2;
        let _drop_marker = drop_marker2;
        tokio::time::sleep(Duration::from_secs(60)).await;
        Ok(DreamResult::failure("never reached"))
    });
    let mut handle2 = AutoDreamHandle {
        task: Some(slow_task2),
        project_key: "kill_test".to_string(),
        start_time: std::time::Instant::now(),
    };
    handle2.kill().await.unwrap();
    assert!(
        task2_dropped.load(Ordering::SeqCst),
        "killed autoDream must await task cancellation before returning"
    );
    assert!(
        !lock_path.exists(),
        "killed autoDream must remove dream.lock via its guard"
    );
    // Calling kill() a second time on an already-stopped handle is a safe no-op.
    handle2.kill().await.unwrap();
    let _ = project;
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn test_oversized_session_file_records_gather_error_and_preserves_watermarks() {
    let _g = crate::test_support::ExecGuard::hold();
    let project = tempdir().unwrap();
    let memory_dir = tempdir().unwrap();
    let sw_dir = project.path().join(".selfware");
    tokio::fs::create_dir(&sw_dir).await.unwrap();

    // Write a > 10 MiB (`MAX_SOURCE_READ_SIZE`) session file alongside a valid small one.
    let oversized = vec![b'x'; crate::tools::file::MAX_SOURCE_READ_SIZE as usize + 1024];
    tokio::fs::write(sw_dir.join("session_big.jsonl"), &oversized)
        .await
        .unwrap();
    tokio::fs::write(
        sw_dir.join("session_small.md"),
        "- [2026-07-01] Valid fact from small session\n",
    )
    .await
    .unwrap();

    let dream_config = DreamConfig::new().with_base_dir(memory_dir.path());
    let mut initial_state = DreamState::new();
    initial_state.last_dream_timestamp = 1_700_000_000;
    initial_state.sessions_since_last_dream = 6;
    initial_state.dream_count = 3;
    initial_state.save(&dream_config.state_path()).unwrap();

    let server = crate::testing::mock_api::MockLlmServer::builder()
        .with_response("## Facts (consolidated)\n- [2026-07-01] Valid fact from small session\n")
        .build()
        .await;
    let auto_config = AutoDreamConfig::default()
        .with_endpoint(format!("{}/v1", server.url()))
        .with_model("mock-dream-model");

    let result =
        run_dream_consolidation(project.path(), "test_project", &auto_config, &dream_config)
            .await
            .unwrap();

    assert!(
        !result.success,
        "skipping a > 10 MiB session file must set success == false (PA5): {result:?}"
    );
    assert!(
        result.errors.iter().any(|e| e.starts_with("Gather:")),
        "expected Gather error for oversized file: {:?}",
        result.errors
    );

    let persisted = DreamState::load(&dream_config.state_path()).unwrap();
    assert_eq!(persisted.last_dream_timestamp, 1_700_000_000);
    assert_eq!(persisted.sessions_since_last_dream, 6);
    assert_eq!(persisted.dream_count, 3);
    server.stop().await;
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn test_consolidation_length_truncation_and_prose_only_zero_counters_and_keep_watermarks() {
    let _g = crate::test_support::ExecGuard::hold();
    for mode in ["length", "prose_only"] {
        let project = tempdir().unwrap();
        let memory_dir = tempdir().unwrap();
        let sw_dir = project.path().join(".selfware");
        tokio::fs::create_dir(&sw_dir).await.unwrap();
        tokio::fs::write(
            sw_dir.join("session_1.md"),
            "- [2026-07-01] Important architectural decision\n",
        )
        .await
        .unwrap();

        let dream_config = DreamConfig::new().with_base_dir(memory_dir.path());
        // Seed MEMORY.md with a stale fact (> 90 days old) to prove failed
        // consolidation does NOT prune stale memories or report non-zero pruned count (PA5).
        let mem_path = dream_config.memory_file_path("test_project");
        std::fs::create_dir_all(mem_path.parent().unwrap()).unwrap();
        std::fs::write(
            &mem_path,
            "# Project Memory\n\n## Facts (consolidated)\n- [2020-01-01] Ancient fact\n",
        )
        .unwrap();

        let mut initial_state = DreamState::new();
        initial_state.last_dream_timestamp = 42_000;
        initial_state.sessions_since_last_dream = 5;
        initial_state.dream_count = 1;
        initial_state.save(&dream_config.state_path()).unwrap();

        let server = if mode == "length" {
            crate::testing::mock_api::MockLlmServer::builder()
                .with_finished_response(
                    "## Facts (consolidated)\n- [2026-07-01] Truncated mid-bullet",
                    None,
                    "length",
                )
                .build()
                .await
        } else {
            crate::testing::mock_api::MockLlmServer::builder()
                .with_response("Sorry, I cannot process this consolidation request right now.")
                .build()
                .await
        };

        let auto_config = AutoDreamConfig::default()
            .with_endpoint(format!("{}/v1", server.url()))
            .with_model("mock-dream-model");

        let result =
            run_dream_consolidation(project.path(), "test_project", &auto_config, &dream_config)
                .await
                .unwrap();

        assert!(!result.success, "mode={mode}: {result:?}");
        assert_eq!(
            result.memories_consolidated, 0,
            "mode={mode}: PA5 counter zeroed"
        );
        assert_eq!(
            result.memories_pruned, 0,
            "mode={mode}: PA5 pruned counter zeroed"
        );
        assert!(
            result.errors.iter().any(|e| e.starts_with("Consolidate:")),
            "mode={mode}: {:?}",
            result.errors
        );

        // Existing stale memory was NOT pruned and watermarks did NOT advance.
        let mem_after = std::fs::read_to_string(&mem_path).unwrap();
        assert!(
            mem_after.contains("Ancient fact"),
            "mode={mode}: {mem_after}"
        );
        let persisted = DreamState::load(&dream_config.state_path()).unwrap();
        assert_eq!(persisted.last_dream_timestamp, 42_000, "mode={mode}");
        assert_eq!(persisted.sessions_since_last_dream, 5, "mode={mode}");
        assert_eq!(persisted.dream_count, 1, "mode={mode}");
        server.stop().await;
    }
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn test_dream_gathers_all_sessions_parses_session_log_events_and_rejects_unrecognized_files()
{
    let _g = crate::test_support::ExecGuard::hold();
    let project = tempdir().unwrap();
    let memory_dir = tempdir().unwrap();
    let session_logs = tempdir().unwrap();
    let sw_sub = project.path().join(".selfware").join("session_logs");
    tokio::fs::create_dir_all(&sw_sub).await.unwrap();

    // Create 6 session files (> old cap of 5) across .selfware/session_logs and session_logs_dir,
    // including real SessionLogEvent JSONL shapes (`event_type` + `input`/`result`).
    for idx in 1..=5 {
        tokio::fs::write(
            sw_sub.join(format!("s_{idx}.md")),
            format!("- [2026-07-0{idx}] Fact from session {idx}\n"),
        )
        .await
        .unwrap();
    }
    tokio::fs::write(
        session_logs.path().join("sess-6.jsonl"),
        concat!(
            "{\"timestamp\":\"2026-07-06T10:00:00Z\",\"session_id\":\"s6\",\"event_type\":\"session_start\"}\n",
            "{\"timestamp\":\"2026-07-06T10:00:05Z\",\"session_id\":\"s6\",\"event_type\":\"task_end\",\"input\":\"Audit dream watermarks\",\"result\":\"Fixed gather cap\"}\n",
            "{\"timestamp\":\"2026-07-06T10:00:10Z\",\"session_id\":\"s6\",\"event_type\":\"session_end\"}\n"
        ),
    )
    .await
    .unwrap();

    let dream_config = DreamConfig::new()
        .with_base_dir(memory_dir.path())
        .with_session_logs_dir(session_logs.path());
    let server = crate::testing::mock_api::MockLlmServer::builder()
        .with_response("## Facts (consolidated)\n- [2026-07-06] Consolidated all 6 sessions\n")
        .build()
        .await;
    let auto_config = AutoDreamConfig::default()
        .with_endpoint(format!("{}/v1", server.url()))
        .with_model("mock-dream-model");

    let ok_res =
        run_dream_consolidation(project.path(), "test_project", &auto_config, &dream_config)
            .await
            .unwrap();
    assert!(ok_res.success, "{ok_res:?}");
    let bodies = server.captured_request_bodies().await;
    assert_eq!(bodies.len(), 1);
    let body_str = bodies[0].to_string();
    for idx in 1..=5 {
        assert!(body_str.contains(&format!("Fact from session {idx}")));
    }
    assert!(body_str.contains("Audit dream watermarks"));
    server.stop().await;

    // Now test that gather_phase records an error when capped below session_files.len(),
    // and that unrecognized JSONL objects withhold the dream clock and skip MEMORY.md pruning.
    let (files, _) = orient_phase_detailed(project.path(), Some(session_logs.path()), 0)
        .await
        .unwrap();
    assert_eq!(files.len(), 6);
    let (_, capped_errs) = gather_phase(&files, 5).await.unwrap();
    assert!(capped_errs
        .iter()
        .any(|e| e.contains("exceeded max_sessions cap")));

    let bad_project = tempdir().unwrap();
    let bad_mem_dir = tempdir().unwrap();
    let bad_sw = bad_project.path().join(".selfware");
    tokio::fs::create_dir_all(&bad_sw).await.unwrap();
    tokio::fs::write(
        bad_sw.join("session_bad.jsonl"),
        "{\"unexpected_key\": 123}\n",
    )
    .await
    .unwrap();

    let bad_dream_cfg = DreamConfig::new().with_base_dir(bad_mem_dir.path());
    let mem_path = bad_dream_cfg.memory_file_path("bad_proj");
    std::fs::create_dir_all(mem_path.parent().unwrap()).unwrap();
    std::fs::write(
        &mem_path,
        "# Project Memory\n\n## Facts (consolidated)\n- [2020-01-01] Stale fact must survive failed dream\n",
    )
    .unwrap();
    let mut st = DreamState::new();
    st.last_dream_timestamp = 99_000;
    st.sessions_since_last_dream = 5;
    st.dream_count = 2;
    st.save(&bad_dream_cfg.state_path()).unwrap();

    let bad_res = run_dream_consolidation(
        bad_project.path(),
        "bad_proj",
        &AutoDreamConfig::default(),
        &bad_dream_cfg,
    )
    .await
    .unwrap();
    assert!(!bad_res.success, "{bad_res:?}");
    assert_eq!(bad_res.memories_pruned, 0);
    let after_st = DreamState::load(&bad_dream_cfg.state_path()).unwrap();
    assert_eq!(after_st.sessions_since_last_dream, 5);
    assert_eq!(after_st.last_dream_timestamp, 99_000);
    assert!(std::fs::read_to_string(&mem_path)
        .unwrap()
        .contains("Stale fact must survive failed dream"));

    // Known SessionLogEvents carrying only `arguments` or `details` are extracted with secret
    // redaction, while empty `null` / `{}` / `[]` payloads stay ignored (`Ok(None)`).
    let ev_dir = tempdir().unwrap();
    let ev_file = ev_dir.path().join("events.jsonl");
    tokio::fs::write(
        &ev_file,
        concat!(
            "{\"timestamp\":\"2026-07-07T01:00:00Z\",\"event_type\":\"session_start\",\"arguments\":\"{}\",\"details\":null}\n",
            "{\"timestamp\":\"2026-07-07T01:00:01Z\",\"event_type\":\"tool_call\",\"tool_name\":\"file_write\",\"arguments\":\"{\\\"path\\\":\\\"src/lib.rs\\\",\\\"token\\\":\\\"sk-secretkey1234567890abcdef\\\"}\"}\n",
            "{\"timestamp\":\"2026-07-07T01:00:02Z\",\"event_type\":\"context_compression\",\"details\":{\"strategy\":\"micro_compact\",\"after_tokens\":4096}}\n"
        ),
    )
    .await
    .unwrap();

    let (ev_memories, ev_errs) = gather_phase(&[ev_file], 10).await.unwrap();
    assert!(ev_errs.is_empty(), "{ev_errs:?}");
    assert_eq!(ev_memories.len(), 2);
    assert!(ev_memories[0].content.contains("[tool_call:file_write]"));
    assert!(ev_memories[0].content.contains("src/lib.rs"));
    assert!(
        !ev_memories[0]
            .content
            .contains("sk-secretkey1234567890abcdef"),
        "secrets in session arguments must be redacted: {}",
        ev_memories[0].content
    );
    assert!(ev_memories[1].content.contains("[context_compression]"));
    assert!(ev_memories[1].content.contains("micro_compact"));
}
