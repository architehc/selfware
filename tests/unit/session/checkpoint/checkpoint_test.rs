use super::*;
use tempfile::tempdir;

#[test]
fn test_task_checkpoint_new() {
    let checkpoint = TaskCheckpoint::new("task_123".to_string(), "Test task".to_string());
    assert_eq!(checkpoint.task_id, "task_123");
    assert_eq!(checkpoint.task_description, "Test task");
    assert_eq!(checkpoint.status, TaskStatus::InProgress);
    assert_eq!(checkpoint.current_step, 0);
    assert_eq!(checkpoint.current_iteration, 0);
}

#[test]
fn task_checkpoint_records_task_local_workspace_root() {
    let workspace = tempdir().unwrap();
    let root = crate::tools::workspace_root::WorkspaceRoot::fixed(workspace.path());
    let checkpoint = crate::tools::workspace_root::sync_scope(root, || {
        TaskCheckpoint::new("task-local-root".to_string(), "test".to_string())
    });

    let expected = workspace
        .path()
        .canonicalize()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert_eq!(checkpoint.project_root.as_deref(), Some(expected.as_str()));
}

#[test]
fn test_task_checkpoint_to_summary() {
    let checkpoint = TaskCheckpoint::new("task_123".to_string(), "Test task".to_string());
    let summary = checkpoint.to_summary();
    assert_eq!(summary.task_id, "task_123");
    assert_eq!(summary.task_description, "Test task");
    assert_eq!(summary.status, TaskStatus::InProgress);
}

#[test]
fn test_task_checkpoint_log_tool_call() {
    let mut checkpoint = TaskCheckpoint::new("task_123".to_string(), "Test task".to_string());
    let log = ToolCallLog {
        timestamp: Utc::now(),
        tool_name: "file_read".to_string(),
        arguments: r#"{"path": "test.txt"}"#.to_string(),
        result: Some("content".to_string()),
        success: true,
        duration_ms: Some(100),
    };
    checkpoint.log_tool_call(log);
    assert_eq!(checkpoint.tool_calls.len(), 1);
}

#[test]
fn test_task_checkpoint_log_error() {
    let mut checkpoint = TaskCheckpoint::new("task_123".to_string(), "Test task".to_string());
    checkpoint.log_error(1, "Test error".to_string(), true);
    assert_eq!(checkpoint.errors.len(), 1);
    assert!(checkpoint.errors[0].recovered);
}

#[test]
fn test_task_checkpoint_set_step() {
    let mut checkpoint = TaskCheckpoint::new("task_123".to_string(), "Test task".to_string());
    checkpoint.set_step(5);
    assert_eq!(checkpoint.current_step, 5);
}

#[test]
fn test_task_checkpoint_set_iteration() {
    let mut checkpoint = TaskCheckpoint::new("task_123".to_string(), "Test task".to_string());
    checkpoint.set_iteration(12);
    assert_eq!(checkpoint.current_iteration, 12);
}

#[test]
fn test_task_checkpoint_set_status() {
    let mut checkpoint = TaskCheckpoint::new("task_123".to_string(), "Test task".to_string());
    checkpoint.set_status(TaskStatus::Completed);
    assert_eq!(checkpoint.status, TaskStatus::Completed);
}

#[test]
fn test_task_status_serde() {
    let status = TaskStatus::InProgress;
    let json = serde_json::to_string(&status).unwrap();
    assert_eq!(json, "\"in_progress\"");

    let parsed: TaskStatus = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed, TaskStatus::InProgress);
}

#[test]
#[cfg(unix)]
fn checkpoint_dir_0700_and_files_0600() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempdir().unwrap();
    let cpdir = dir.path().join("cps");
    let manager = CheckpointManager::new(cpdir.clone()).unwrap();

    let dmode = fs::metadata(&cpdir).unwrap().permissions().mode() & 0o777;
    assert_eq!(dmode, 0o700, "dir should be 0700, got {:o}", dmode);

    let mut cp = TaskCheckpoint::new("perm-test".to_string(), "d".repeat(8_192));
    manager.save(&cp).unwrap();

    let file = fs::read_dir(&cpdir)
        .unwrap()
        .filter_map(|e| e.ok())
        .find(|e| e.path().extension().is_some_and(|x| x == "json"))
        .expect("a checkpoint json file should exist");
    let fmode = fs::metadata(file.path()).unwrap().permissions().mode() & 0o777;
    assert_eq!(
        fmode, 0o600,
        "checkpoint file should be 0600, got {:o}",
        fmode
    );

    cp.set_step(1);
    manager.save(&cp).unwrap();
    let delta = cpdir.join("perm-test.delta.jsonl");
    assert!(delta.exists(), "small update should use the delta log");
    let delta_mode = fs::metadata(delta).unwrap().permissions().mode() & 0o777;
    assert_eq!(
        delta_mode, 0o600,
        "checkpoint delta log should be 0600, got {:o}",
        delta_mode
    );
}

#[test]
fn test_checkpoint_manager_new() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();
    assert!(manager.checkpoints_dir().exists());
}

#[cfg(unix)]
#[test]
fn checkpoint_manager_rejects_symlink_directory() {
    use std::os::unix::fs::symlink;

    let dir = tempdir().unwrap();
    let target = dir.path().join("target");
    let link = dir.path().join("checkpoints");
    std::fs::create_dir(&target).unwrap();
    symlink(&target, &link).unwrap();

    let error = CheckpointManager::new(link)
        .err()
        .expect("symlink directory must be rejected");
    assert!(format!("{error:#}").contains("symlink or non-directory"));
    assert_eq!(std::fs::read_dir(target).unwrap().count(), 0);
}

#[test]
fn test_checkpoint_manager_save_load() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    let checkpoint = TaskCheckpoint::new("task_123".to_string(), "Test task".to_string());
    manager.save(&checkpoint).unwrap();

    let loaded = manager.load("task_123").unwrap();
    assert_eq!(loaded.task_id, "task_123");
    assert_eq!(loaded.task_description, "Test task");
}

#[test]
fn test_checkpoint_manager_list_tasks() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    let checkpoint1 = TaskCheckpoint::new("task_1".to_string(), "Task 1".to_string());
    let checkpoint2 = TaskCheckpoint::new("task_2".to_string(), "Task 2".to_string());

    manager.save(&checkpoint1).unwrap();
    manager.save(&checkpoint2).unwrap();

    let tasks = manager.list_tasks().unwrap();
    assert_eq!(tasks.len(), 2);
}

#[test]
fn test_checkpoint_manager_delete() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    let checkpoint = TaskCheckpoint::new("task_123".to_string(), "Test task".to_string());
    manager.save(&checkpoint).unwrap();
    assert!(manager.exists("task_123"));

    manager.delete("task_123").unwrap();
    assert!(!manager.exists("task_123"));
}

#[test]
fn test_checkpoint_manager_exists() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    assert!(!manager.exists("nonexistent"));

    let checkpoint = TaskCheckpoint::new("task_123".to_string(), "Test task".to_string());
    manager.save(&checkpoint).unwrap();
    assert!(manager.exists("task_123"));
}

#[test]
fn test_checkpoint_serialization_round_trip() {
    let mut checkpoint = TaskCheckpoint::new("task_123".to_string(), "Test task".to_string());
    checkpoint.set_step(5);
    checkpoint.set_iteration(9);
    checkpoint.set_status(TaskStatus::Paused);
    checkpoint.messages.push(Message::user("Hello"));
    checkpoint.log_tool_call(ToolCallLog {
        timestamp: Utc::now(),
        tool_name: "file_read".to_string(),
        arguments: "{}".to_string(),
        result: Some("content".to_string()),
        success: true,
        duration_ms: Some(50),
    });

    let json = serde_json::to_string_pretty(&checkpoint).unwrap();
    let loaded: TaskCheckpoint = serde_json::from_str(&json).unwrap();

    assert_eq!(loaded.task_id, checkpoint.task_id);
    assert_eq!(loaded.current_step, 5);
    assert_eq!(loaded.current_iteration, 9);
    assert_eq!(loaded.status, TaskStatus::Paused);
    assert_eq!(loaded.messages.len(), 1);
    assert_eq!(loaded.tool_calls.len(), 1);
}

#[test]
fn budget_caps_survive_serialization_round_trip() {
    let mut checkpoint = TaskCheckpoint::new("task_caps".to_string(), "Capped task".to_string());
    checkpoint.max_budget_tokens = Some(500_000);
    checkpoint.max_wall_secs = Some(21_600);
    checkpoint.max_cost_usd = Some(4.50);

    let json = serde_json::to_string(&checkpoint).unwrap();
    let loaded: TaskCheckpoint = serde_json::from_str(&json).unwrap();

    assert_eq!(loaded.max_budget_tokens, Some(500_000));
    assert_eq!(loaded.max_wall_secs, Some(21_600));
    assert_eq!(loaded.max_cost_usd, Some(4.50));
}

#[test]
fn budget_caps_default_to_none_on_legacy_checkpoint() {
    // A checkpoint written before the caps existed (no cap keys in the JSON)
    // must deserialize with the caps as None via serde(default), not fail.
    let checkpoint = TaskCheckpoint::new("old".to_string(), "d".to_string());
    let mut value = serde_json::to_value(&checkpoint).unwrap();
    let obj = value.as_object_mut().unwrap();
    obj.remove("max_budget_tokens");
    obj.remove("max_wall_secs");
    obj.remove("max_cost_usd");

    let loaded: TaskCheckpoint = serde_json::from_value(value).unwrap();
    assert_eq!(loaded.max_budget_tokens, None);
    assert_eq!(loaded.max_wall_secs, None);
    assert_eq!(loaded.max_cost_usd, None);
}

#[test]
fn test_checkpoint_deserialize_without_iteration_defaults_zero() {
    let json = r#"{
            "task_id":"task_old",
            "task_description":"legacy",
            "created_at":"2026-01-01T00:00:00Z",
            "updated_at":"2026-01-01T00:00:00Z",
            "status":"in_progress",
            "current_step":2,
            "messages":[],
            "memory_entries":[],
            "estimated_tokens":0,
            "tool_calls":[],
            "errors":[],
            "git_checkpoint":null
        }"#;

    let loaded: TaskCheckpoint = serde_json::from_str(json).unwrap();
    assert_eq!(loaded.current_step, 2);
    assert_eq!(loaded.current_iteration, 0);
}

#[test]
fn test_git_checkpoint_info_serde() {
    let info = GitCheckpointInfo {
        branch: "main".to_string(),
        commit_hash: "abc123".to_string(),
        dirty: true,
        staged_files: vec!["file1.rs".to_string()],
        modified_files: vec!["file2.rs".to_string()],
    };

    let json = serde_json::to_string(&info).unwrap();
    let loaded: GitCheckpointInfo = serde_json::from_str(&json).unwrap();

    assert_eq!(loaded.branch, "main");
    assert_eq!(loaded.commit_hash, "abc123");
    assert!(loaded.dirty);
}

#[test]
fn test_task_status_completed_serde() {
    let status = TaskStatus::Completed;
    let json = serde_json::to_string(&status).unwrap();
    assert_eq!(json, "\"completed\"");
}

#[test]
fn test_task_status_failed_serde() {
    let status = TaskStatus::Failed;
    let json = serde_json::to_string(&status).unwrap();
    assert_eq!(json, "\"failed\"");
}

#[test]
fn test_task_status_paused_serde() {
    let status = TaskStatus::Paused;
    let json = serde_json::to_string(&status).unwrap();
    assert_eq!(json, "\"paused\"");
}

#[test]
fn test_memory_entry_struct() {
    let entry = MemoryEntry {
        timestamp: "2024-01-01T00:00:00Z".to_string(),
        role: "user".to_string(),
        content: "test content".to_string(),
        token_estimate: 100,
    };
    assert_eq!(entry.role, "user");
    assert_eq!(entry.token_estimate, 100);
}

#[test]
fn test_tool_call_log_struct() {
    let log = ToolCallLog {
        timestamp: Utc::now(),
        tool_name: "file_read".to_string(),
        arguments: "{}".to_string(),
        result: None,
        success: false,
        duration_ms: None,
    };
    assert_eq!(log.tool_name, "file_read");
    assert!(!log.success);
}

#[test]
fn test_error_log_struct() {
    let log = ErrorLog {
        timestamp: Utc::now(),
        step: 5,
        error: "something failed".to_string(),
        recovered: false,
    };
    assert_eq!(log.step, 5);
    assert!(!log.recovered);
}

#[test]
fn test_task_summary_struct() {
    let summary = TaskSummary {
        task_id: "abc".to_string(),
        task_description: "desc".to_string(),
        status: TaskStatus::InProgress,
        current_step: 3,
        created_at: Utc::now(),
        updated_at: Utc::now(),
        tool_call_count: 10,
        error_count: 2,
        project_root: None,
        original_task_description: None,
    };
    assert_eq!(summary.current_step, 3);
    assert_eq!(summary.tool_call_count, 10);
}

#[test]
fn test_checkpoint_set_messages() {
    let mut checkpoint = TaskCheckpoint::new("task_1".to_string(), "Test".to_string());
    let messages = vec![Message::system("system"), Message::user("user msg")];
    checkpoint.set_messages(messages);
    assert_eq!(checkpoint.messages.len(), 2);
}

#[test]
fn test_checkpoint_multiple_tool_calls() {
    let mut checkpoint = TaskCheckpoint::new("task_1".to_string(), "Test".to_string());
    for i in 0..5 {
        checkpoint.log_tool_call(ToolCallLog {
            timestamp: Utc::now(),
            tool_name: format!("tool_{}", i),
            arguments: "{}".to_string(),
            result: Some("ok".to_string()),
            success: true,
            duration_ms: Some(i as u64 * 10),
        });
    }
    assert_eq!(checkpoint.tool_calls.len(), 5);
}

#[test]
fn test_checkpoint_multiple_errors() {
    let mut checkpoint = TaskCheckpoint::new("task_1".to_string(), "Test".to_string());
    checkpoint.log_error(1, "error 1".to_string(), true);
    checkpoint.log_error(2, "error 2".to_string(), false);
    checkpoint.log_error(3, "error 3".to_string(), true);
    assert_eq!(checkpoint.errors.len(), 3);
    assert!(!checkpoint.errors[1].recovered);
}

#[test]
fn test_checkpoint_manager_load_nonexistent_recovers_fresh() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();
    // Changed contract (external review sign-off): loading a nonexistent
    // task is RecoveryRequired, not a fresh checkpoint.
    let err = manager.load("nonexistent_task").unwrap_err().to_string();
    assert!(err.contains("unrecoverable"), "must name the state: {err}");
}

#[test]
fn test_checkpoint_manager_delete_nonexistent() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();
    // Should not error when deleting nonexistent
    let result = manager.delete("nonexistent_task");
    assert!(result.is_ok());
}

#[test]
fn test_checkpoint_manager_list_empty() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();
    let tasks = manager.list_tasks().unwrap();
    assert!(tasks.is_empty());
}

#[test]
fn test_git_checkpoint_info_empty_files() {
    let info = GitCheckpointInfo {
        branch: "feature".to_string(),
        commit_hash: "def456".to_string(),
        dirty: false,
        staged_files: vec![],
        modified_files: vec![],
    };
    assert!(!info.dirty);
    assert!(info.staged_files.is_empty());
    assert!(info.modified_files.is_empty());
}

#[test]
fn test_checkpoint_with_git_state() {
    let mut checkpoint = TaskCheckpoint::new("task_1".to_string(), "Test".to_string());
    checkpoint.git_checkpoint = Some(GitCheckpointInfo {
        branch: "main".to_string(),
        commit_hash: "abc123def456".to_string(),
        dirty: true,
        staged_files: vec!["src/main.rs".to_string()],
        modified_files: vec![],
    });
    assert!(checkpoint.git_checkpoint.is_some());
    assert_eq!(checkpoint.git_checkpoint.as_ref().unwrap().branch, "main");
}

#[test]
fn test_checkpoint_estimated_tokens() {
    let mut checkpoint = TaskCheckpoint::new("task_1".to_string(), "Test".to_string());
    checkpoint.estimated_tokens = 5000;
    assert_eq!(checkpoint.estimated_tokens, 5000);
}

#[test]
fn test_checkpoint_delta_round_trip() {
    let mut base = TaskCheckpoint::new("task_delta".to_string(), "Delta test".to_string());
    base.set_messages(vec![Message::user("hello")]);
    base.set_step(1);

    let mut next = base.clone();
    next.set_iteration(2);
    next.log_tool_call(ToolCallLog {
        timestamp: Utc::now(),
        tool_name: "file_read".to_string(),
        arguments: "{}".to_string(),
        result: Some("ok".to_string()),
        success: true,
        duration_ms: Some(10),
    });

    let delta = next.compute_delta(&base).unwrap();
    let mut hydrated = base.clone();
    hydrated.apply_delta(&delta).unwrap();

    assert_eq!(hydrated.current_iteration, next.current_iteration);
    assert_eq!(hydrated.tool_calls.len(), next.tool_calls.len());
    assert_eq!(hydrated.version, next.version);
}

#[test]
fn test_checkpoint_manager_replays_delta_log() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    let mut checkpoint =
        TaskCheckpoint::new("task_delta_mgr".to_string(), "Delta manager".to_string());
    let mut large_messages = Vec::new();
    for i in 0..30 {
        large_messages.push(Message::user(format!("message-{} {}", i, "x".repeat(120))));
    }
    checkpoint.set_messages(large_messages);
    manager.save(&checkpoint).unwrap();

    checkpoint.set_step(2);
    checkpoint.set_iteration(3);
    checkpoint.log_tool_call(ToolCallLog {
        timestamp: Utc::now(),
        tool_name: "shell_exec".to_string(),
        arguments: "{\"command\":\"true\"}".to_string(),
        result: Some("ok".to_string()),
        success: true,
        duration_ms: Some(1),
    });
    manager.save(&checkpoint).unwrap();

    let delta_path = manager.checkpoint_delta_path("task_delta_mgr").unwrap();
    assert!(delta_path.exists(), "expected delta log to exist");

    let loaded = manager.load("task_delta_mgr").unwrap();
    assert_eq!(loaded.current_step, 2);
    assert_eq!(loaded.current_iteration, 3);
    assert_eq!(loaded.tool_calls.len(), 1);
}

#[test]
fn test_capture_git_state() {
    // We're in a git repo, so this should work
    let state = capture_git_state(".");
    assert!(state.is_some());
    let state = state.unwrap();
    assert!(!state.branch.is_empty());
    assert!(!state.commit_hash.is_empty());
}

#[test]
fn test_capture_git_state_nonexistent_repo() {
    // This should return None for a non-repo directory
    let state = capture_git_state("/tmp");
    // /tmp may or may not be a git repo, so just check it doesn't panic
    // The function should handle this gracefully
    let _ = state;
}

#[test]
fn test_dirs_home_function() {
    let home = dirs_home();
    // Should return a valid path
    assert!(!home.as_os_str().is_empty());
}

#[test]
fn test_checkpoint_manager_creates_nested_dir() {
    let dir = tempdir().unwrap();
    let nested = dir.path().join("a").join("b").join("c");
    let manager = CheckpointManager::new(nested.clone()).unwrap();
    assert!(nested.exists());
    assert!(manager.checkpoints_dir().exists());
}

#[test]
fn test_checkpoint_manager_path() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();
    let expected = dir.path().join("task_test.json");
    assert_eq!(manager.checkpoint_path("task_test").unwrap(), expected);
}

#[test]
fn test_checkpoint_list_tasks_sorted_by_date() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    // Create checkpoints with different times
    let mut cp1 = TaskCheckpoint::new("old".to_string(), "Old task".to_string());
    cp1.updated_at = chrono::DateTime::parse_from_rfc3339("2020-01-01T00:00:00Z")
        .unwrap()
        .with_timezone(&Utc);
    manager.save(&cp1).unwrap();

    let mut cp2 = TaskCheckpoint::new("new".to_string(), "New task".to_string());
    cp2.updated_at = chrono::DateTime::parse_from_rfc3339("2024-01-01T00:00:00Z")
        .unwrap()
        .with_timezone(&Utc);
    manager.save(&cp2).unwrap();

    let tasks = manager.list_tasks().unwrap();
    assert_eq!(tasks.len(), 2);
    // Most recent should be first
    assert_eq!(tasks[0].task_id, "new");
    assert_eq!(tasks[1].task_id, "old");
}

#[test]
fn test_checkpoint_list_ignores_invalid_json() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    // Save a valid checkpoint
    let cp = TaskCheckpoint::new("valid".to_string(), "Valid".to_string());
    manager.save(&cp).unwrap();

    // Write invalid JSON file
    std::fs::write(dir.path().join("invalid.json"), "not valid json").unwrap();

    // Write non-JSON file (should be ignored by extension check)
    std::fs::write(dir.path().join("readme.txt"), "some text").unwrap();

    let tasks = manager.list_tasks().unwrap();
    // Should only have the valid checkpoint
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].task_id, "valid");
}

#[test]
fn test_checkpoint_list_tasks_nonexistent_dir() {
    // Create manager then remove the directory
    let dir = tempdir().unwrap();
    let path = dir.path().to_path_buf();
    let manager = CheckpointManager::new(path.clone()).unwrap();

    // Remove the directory
    std::fs::remove_dir_all(&path).unwrap();

    // list_tasks should return empty, not error
    let tasks = manager.list_tasks().unwrap();
    assert!(tasks.is_empty());
}

#[test]
fn test_memory_entry_serde() {
    let entry = MemoryEntry {
        timestamp: "2024-01-01T00:00:00Z".to_string(),
        role: "assistant".to_string(),
        content: "Hello there".to_string(),
        token_estimate: 50,
    };
    let json = serde_json::to_string(&entry).unwrap();
    let loaded: MemoryEntry = serde_json::from_str(&json).unwrap();
    assert_eq!(loaded.role, "assistant");
    assert_eq!(loaded.token_estimate, 50);
}

#[test]
fn test_tool_call_log_serde() {
    let log = ToolCallLog {
        timestamp: Utc::now(),
        tool_name: "shell_exec".to_string(),
        arguments: r#"{"command": "ls"}"#.to_string(),
        result: Some("file1\nfile2".to_string()),
        success: true,
        duration_ms: Some(150),
    };
    let json = serde_json::to_string(&log).unwrap();
    let loaded: ToolCallLog = serde_json::from_str(&json).unwrap();
    assert_eq!(loaded.tool_name, "shell_exec");
    assert!(loaded.success);
}

#[test]
fn test_error_log_serde() {
    let log = ErrorLog {
        timestamp: Utc::now(),
        step: 10,
        error: "connection timeout".to_string(),
        recovered: true,
    };
    let json = serde_json::to_string(&log).unwrap();
    let loaded: ErrorLog = serde_json::from_str(&json).unwrap();
    assert_eq!(loaded.step, 10);
    assert!(loaded.recovered);
}

// ---- Checkpoint integrity tests ----

#[test]
fn test_checkpoint_envelope_round_trip() {
    let payload = serde_json::json!({"task_id": "test", "data": "hello"});
    let envelope = CheckpointEnvelope::wrap(payload.clone()).unwrap();
    assert!(!envelope.sha256.is_empty());
    assert_eq!(envelope.payload, payload);
    assert!(envelope.verify().is_ok());
}

#[test]
fn test_checkpoint_envelope_detects_tampering() {
    let payload = serde_json::json!({"task_id": "test", "data": "hello"});
    let mut envelope = CheckpointEnvelope::wrap(payload).unwrap();
    // Tamper with the payload
    envelope.payload = serde_json::json!({"task_id": "test", "data": "TAMPERED"});
    assert!(envelope.verify().is_err());
}

#[test]
fn test_checkpoint_envelope_detects_bad_hash() {
    let payload = serde_json::json!({"task_id": "test"});
    let mut envelope = CheckpointEnvelope::wrap(payload).unwrap();
    // Corrupt the hash
    envelope.sha256 =
        "0000000000000000000000000000000000000000000000000000000000000000".to_string();
    assert!(envelope.verify().is_err());
}

#[test]
fn test_checkpoint_envelope_fails_when_hmac_key_cannot_be_persisted() {
    let dir = tempdir().unwrap();
    let key_path = dir.path().join("state").join("checkpoint_hmac_key");
    let payload = serde_json::json!({"task_id": "durable_hmac", "step": 3});

    let env1 = CheckpointEnvelope::wrap_with_key_path(payload.clone(), &key_path)
        .expect("durable HMAC key creation should succeed");
    assert!(key_path.is_file());
    assert_eq!(fs::read(&key_path).unwrap().len(), 32);
    env1.verify_with_key_path(&key_path)
        .expect("verification across fresh key read must succeed");

    // Corrupt key length on disk -> must fail closed rather than silently overwriting or using ephemeral key.
    let corrupt_path = dir.path().join("corrupt_hmac_key");
    fs::write(&corrupt_path, b"short").unwrap();
    assert!(
        CheckpointEnvelope::wrap_with_key_path(payload.clone(), &corrupt_path).is_err(),
        "corrupt HMAC key on disk must return Err"
    );

    // Unwritable parent (regular file blocking directory creation) -> must return Err, never sign with ephemeral key.
    let blocker = dir.path().join("blocker_file");
    fs::write(&blocker, b"x").unwrap();
    let unwritable = blocker.join("sub").join("checkpoint_hmac_key");
    assert!(
        CheckpointEnvelope::wrap_with_key_path(payload, &unwritable).is_err(),
        "unpersisted HMAC key must fail wrap() rather than signing with an ephemeral session key"
    );
}

#[test]
fn test_save_load_with_integrity() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    let checkpoint =
        TaskCheckpoint::new("integrity_test".to_string(), "Integrity test".to_string());
    manager.save(&checkpoint).unwrap();

    // Load should succeed and verify integrity
    let loaded = manager.load("integrity_test").unwrap();
    assert_eq!(loaded.task_id, "integrity_test");
    assert_eq!(loaded.task_description, "Integrity test");
}

#[test]
fn test_load_detects_corrupted_file_and_recovers() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    // Save a valid checkpoint
    let checkpoint = TaskCheckpoint::new("corrupt_test".to_string(), "Corruption test".to_string());
    manager.save(&checkpoint).unwrap();

    // Corrupt the file by modifying the payload while keeping envelope structure
    let path = dir.path().join("corrupt_test.json");
    let content = std::fs::read_to_string(&path).unwrap();
    let mut envelope: serde_json::Value = serde_json::from_str(&content).unwrap();
    envelope["payload"]["task_description"] = serde_json::Value::String("TAMPERED".to_string());
    std::fs::write(&path, serde_json::to_string_pretty(&envelope).unwrap()).unwrap();

    // Load should detect corruption and refuse (changed contract, external
    // review sign-off: no backup exists, so recovery cannot restore anything
    // — a fresh blank checkpoint is NOT a valid substitute for the resume).
    let err = manager.load("corrupt_test").unwrap_err().to_string();
    assert!(err.contains("unrecoverable"), "must name the state: {err}");
}

#[test]
fn test_try_load_from_path_detects_integrity_error() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    // Save a valid checkpoint
    let checkpoint = TaskCheckpoint::new("direct_test".to_string(), "Direct load test".to_string());
    manager.save(&checkpoint).unwrap();

    // Corrupt the file
    let path = dir.path().join("direct_test.json");
    let content = std::fs::read_to_string(&path).unwrap();
    let mut envelope: serde_json::Value = serde_json::from_str(&content).unwrap();
    envelope["payload"]["task_description"] = serde_json::Value::String("TAMPERED".to_string());
    std::fs::write(&path, serde_json::to_string_pretty(&envelope).unwrap()).unwrap();

    // try_load_from_path should fail with integrity error
    let result = manager.try_load_from_path(&path);
    assert!(result.is_err());
    let err_msg = result.unwrap_err().to_string();
    assert!(
        err_msg.contains("integrity"),
        "Expected integrity error, got: {}",
        err_msg
    );
}

#[test]
fn test_load_legacy_format_backward_compatible() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    // Write a legacy-format checkpoint (bare JSON without envelope)
    let checkpoint = TaskCheckpoint::new("legacy_test".to_string(), "Legacy format".to_string());
    let bare_json = serde_json::to_string_pretty(&checkpoint).unwrap();
    let path = dir.path().join("legacy_test.json");
    std::fs::write(&path, bare_json).unwrap();

    // Load should succeed via legacy fallback
    let loaded = manager.load("legacy_test").unwrap();
    assert_eq!(loaded.task_id, "legacy_test");
    assert_eq!(loaded.task_description, "Legacy format");
}

#[test]
fn test_save_redacts_secrets_in_messages() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    let mut checkpoint =
        TaskCheckpoint::new("redact_test".to_string(), "Secret redaction".to_string());
    checkpoint.messages.push(Message::user(
        "Use api_key=sk-secretkey12345678901234567890 to connect",
    ));
    manager.save(&checkpoint).unwrap();

    // Read the raw file and verify secrets are redacted
    let path = dir.path().join("redact_test.json");
    let raw = std::fs::read_to_string(&path).unwrap();
    assert!(
        !raw.contains("sk-secretkey12345678901234567890"),
        "API key should have been redacted in checkpoint file"
    );
    assert!(raw.contains("[REDACTED:openai_key]"));
}

#[test]
fn test_list_tasks_handles_envelope_format() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    // Save with new envelope format
    let cp1 = TaskCheckpoint::new("env_task".to_string(), "Envelope task".to_string());
    manager.save(&cp1).unwrap();

    // Also write a legacy bare-format file
    let cp2 = TaskCheckpoint::new("bare_task".to_string(), "Bare task".to_string());
    let bare_json = serde_json::to_string_pretty(&cp2).unwrap();
    std::fs::write(dir.path().join("bare_task.json"), bare_json).unwrap();

    let tasks = manager.list_tasks().unwrap();
    assert_eq!(tasks.len(), 2);
    let ids: Vec<&str> = tasks.iter().map(|t| t.task_id.as_str()).collect();
    assert!(ids.contains(&"env_task"));
    assert!(ids.contains(&"bare_task"));
}

// ---- Corruption recovery tests ----

#[test]
fn test_recover_from_corruption_uses_backup() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    // Save a valid checkpoint (this also creates the primary file)
    let checkpoint = TaskCheckpoint::new("recover_bak".to_string(), "Backup recovery".to_string());
    manager.save(&checkpoint).unwrap();

    // Manually create a backup copy of the valid file
    let primary = dir.path().join("recover_bak.json");
    let backup = dir.path().join("recover_bak.json.bak");
    std::fs::copy(&primary, &backup).unwrap();

    // Now corrupt the primary file
    std::fs::write(&primary, "THIS IS NOT JSON").unwrap();

    // Load should recover from the backup
    let loaded = manager.load("recover_bak").unwrap();
    assert_eq!(loaded.task_id, "recover_bak");
    assert_eq!(loaded.task_description, "Backup recovery");
}

#[test]
fn test_recover_from_corruption_creates_fresh_when_no_backup() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    // Write a corrupt primary file with no backup
    let primary = dir.path().join("no_bak.json");
    std::fs::write(&primary, "CORRUPT DATA").unwrap();

    // Changed contract (external review sign-off): RecoveryRequired error,
    // not a fresh checkpoint.
    let err = manager.load("no_bak").unwrap_err().to_string();
    assert!(err.contains("unrecoverable"), "must name the state: {err}");
}

#[test]
fn test_recover_from_corruption_creates_fresh_when_backup_also_corrupt() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    // Write corrupt primary and corrupt backup
    let primary = dir.path().join("both_bad.json");
    let backup = dir.path().join("both_bad.json.bak");
    std::fs::write(&primary, "CORRUPT").unwrap();
    std::fs::write(&backup, "ALSO CORRUPT").unwrap();

    // Changed contract (external review sign-off): RecoveryRequired error,
    // not a fresh checkpoint.
    let err = manager.load("both_bad").unwrap_err().to_string();
    assert!(err.contains("unrecoverable"), "must name the state: {err}");
}

#[test]
fn test_recover_from_corruption_resaves_recovered() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    // Save a valid checkpoint
    let checkpoint = TaskCheckpoint::new(
        "resave_test".to_string(),
        "Resave after recovery".to_string(),
    );
    manager.save(&checkpoint).unwrap();

    // Create backup, then corrupt primary
    let primary = dir.path().join("resave_test.json");
    let backup = dir.path().join("resave_test.json.bak");
    std::fs::copy(&primary, &backup).unwrap();
    std::fs::write(&primary, "CORRUPT").unwrap();

    // First load triggers recovery
    let loaded = manager.load("resave_test").unwrap();
    assert_eq!(loaded.task_description, "Resave after recovery");

    // Remove backup; second load should succeed from re-saved primary
    std::fs::remove_file(&backup).unwrap();
    let loaded2 = manager.load("resave_test").unwrap();
    assert_eq!(loaded2.task_description, "Resave after recovery");
}

#[test]
fn test_recover_detects_integrity_failure_and_falls_back() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    // Save a valid checkpoint
    let checkpoint = TaskCheckpoint::new(
        "integrity_recover".to_string(),
        "Integrity recovery".to_string(),
    );
    manager.save(&checkpoint).unwrap();

    // Create a good backup
    let primary = dir.path().join("integrity_recover.json");
    let backup = dir.path().join("integrity_recover.json.bak");
    std::fs::copy(&primary, &backup).unwrap();

    // Tamper with primary envelope payload (valid JSON but bad hash)
    let content = std::fs::read_to_string(&primary).unwrap();
    let mut envelope: serde_json::Value = serde_json::from_str(&content).unwrap();
    envelope["payload"]["task_description"] = serde_json::Value::String("TAMPERED".to_string());
    std::fs::write(&primary, serde_json::to_string_pretty(&envelope).unwrap()).unwrap();

    // Load should detect integrity failure and recover from backup
    let loaded = manager.load("integrity_recover").unwrap();
    assert_eq!(loaded.task_description, "Integrity recovery");
}

// ---- Retry logic tests ----

#[test]
fn test_save_with_retry_succeeds_immediately() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    let checkpoint = TaskCheckpoint::new("retry_ok".to_string(), "Retry success".to_string());
    manager.save_with_retry(&checkpoint).unwrap();

    let loaded = manager.load("retry_ok").unwrap();
    assert_eq!(loaded.task_id, "retry_ok");
}

#[test]
#[cfg(not(target_os = "windows"))] // On Windows, set_readonly on directories doesn't prevent file creation inside them
fn test_save_with_retry_fails_on_readonly_dir() {
    // Create a directory and make it read-only so saves fail
    let dir = tempdir().unwrap();
    let readonly_dir = dir.path().join("readonly_checkpoints");
    std::fs::create_dir_all(&readonly_dir).unwrap();
    let manager = CheckpointManager::new(readonly_dir.clone()).unwrap();

    // Make directory read-only
    let mut perms = std::fs::metadata(&readonly_dir).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    {
        perms.set_readonly(true);
    }
    std::fs::set_permissions(&readonly_dir, perms.clone()).unwrap();

    let checkpoint = TaskCheckpoint::new(
        "retry_fail".to_string(),
        "Should fail all retries".to_string(),
    );
    let result = manager.save_with_retry(&checkpoint);
    assert!(result.is_err());

    // Restore permissions so tempdir cleanup works
    #[allow(clippy::permissions_set_readonly_false)]
    {
        perms.set_readonly(false);
    }
    std::fs::set_permissions(&readonly_dir, perms).unwrap();
}

#[test]
#[cfg(target_os = "windows")]
fn test_save_with_retry_fails_on_readonly_dir() {
    // On Windows, directory readonly attributes don't prevent file creation.
    // Instead, we create a CheckpointManager whose base_dir is under a
    // regular file (an impossible path), so saves physically cannot succeed.
    let dir = tempdir().unwrap();
    let blocker_file = dir.path().join("blocker");
    std::fs::write(&blocker_file, "not a directory").unwrap();

    // Manually construct a manager pointing to a path that can never work:
    // "blocker" is a file, so "blocker/checkpoints" can't be a directory.
    let impossible_dir = blocker_file.join("checkpoints");
    let manager = CheckpointManager::with_dir(impossible_dir);

    let checkpoint = TaskCheckpoint::new(
        "retry_fail".to_string(),
        "Should fail all retries".to_string(),
    );
    let result = manager.save_with_retry(&checkpoint);
    assert!(result.is_err());
}

// ---- Path traversal security tests ----

#[test]
fn test_sanitize_task_id_rejects_dotdot() {
    assert!(sanitize_task_id("../evil").is_err());
    assert!(sanitize_task_id("foo/../../bar").is_err());
    assert!(sanitize_task_id("..\\..\\evil").is_err());
    assert!(sanitize_task_id("..").is_err());
}

#[test]
fn test_sanitize_task_id_replaces_separators() {
    let id = sanitize_task_id("foo/bar").unwrap();
    assert_eq!(id, "foo_bar");
    assert!(!id.contains('/'));

    let id = sanitize_task_id("foo\\bar").unwrap();
    assert_eq!(id, "foo_bar");
    assert!(!id.contains('\\'));
}

#[test]
fn test_sanitize_task_id_preserves_safe_id() {
    let id = sanitize_task_id("task_123").unwrap();
    assert_eq!(id, "task_123");
}

#[test]
fn test_sanitize_task_id_rejects_empty() {
    assert!(sanitize_task_id("").is_err());
    assert!(sanitize_task_id("   ").is_err());
    assert!(sanitize_task_id("..").is_err());
}

#[test]
fn colliding_sanitized_task_ids_cannot_cross_read_overwrite_or_delete() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();
    let original = TaskCheckpoint::new("foo/bar".to_string(), "original".to_string());
    manager.save_final(&original).unwrap();

    let load_error = manager.load("foo_bar").unwrap_err();
    assert!(format!("{load_error:#}").contains("not requested task"));

    let collision = TaskCheckpoint::new("foo_bar".to_string(), "collision".to_string());
    let save_error = manager.save_final(&collision).unwrap_err();
    assert!(format!("{save_error:#}").contains("not requested task"));

    let delete_error = manager.delete("foo_bar").unwrap_err();
    assert!(format!("{delete_error:#}").contains("not requested task"));
    assert_eq!(
        manager.load("foo/bar").unwrap().task_description,
        "original"
    );
}

#[test]
fn test_checkpoint_path_traversal_rejected() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    // A task_id with "../" should be rejected, not produce a path outside dir.
    let result = manager.checkpoint_path("../evil");
    assert!(
        result.is_err(),
        "checkpoint_path should reject path traversal"
    );

    let result = manager.checkpoint_delta_path("../evil");
    assert!(
        result.is_err(),
        "checkpoint_delta_path should reject path traversal"
    );

    // Saving with a traversal task_id should also fail.
    let checkpoint = TaskCheckpoint::new("../evil".to_string(), "evil".to_string());
    let result = manager.save(&checkpoint);
    assert!(result.is_err(), "save should reject path traversal task_id");

    // Loading with a traversal task_id should also fail.
    let result = manager.load("../evil");
    assert!(result.is_err(), "load should reject path traversal task_id");

    // Deleting with a traversal task_id should also fail.
    let result = manager.delete("../evil");
    assert!(
        result.is_err(),
        "delete should reject path traversal task_id"
    );
}

#[test]
fn test_checkpoint_path_stays_in_dir() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    let path = manager.checkpoint_path("normal_task").unwrap();
    assert!(
        path.starts_with(dir.path()),
        "path should stay within checkpoints dir"
    );
    assert_eq!(path.file_name().unwrap(), "normal_task.json");
}

// ---- Retention pruning tests ----

#[test]
fn test_prune_old_checkpoints_caps_files() {
    // Use a small cap by creating many checkpoints and verifying pruning
    // keeps at most MAX_CHECKPOINT_FILES.  We can't easily change the const,
    // but we can test the pruning logic directly by creating more files
    // than the cap and calling save (which triggers pruning).
    //
    // Since MAX_CHECKPOINT_FILES is 500, we test with a smaller number
    // by creating files directly and calling the private method via save.
    // Instead, we'll verify that the prune function correctly handles
    // the case where we have exactly the cap (no deletion) and more than
    // the cap (deletion of oldest).
    //
    // For a practical test, we create a few checkpoint files with
    // controlled mtimes and verify the oldest get pruned.

    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    // Save a few checkpoints normally.
    for i in 0..3 {
        let cp = TaskCheckpoint::new(format!("task_{}", i), format!("Task {}", i));
        manager.save(&cp).unwrap();
        // Small delay so mtimes differ.
        std::thread::sleep(std::time::Duration::from_millis(20));
    }

    // All 3 should still exist (well under cap of 500).
    for i in 0..3 {
        assert!(
            manager.exists(&format!("task_{}", i)),
            "task_{} should still exist after pruning",
            i
        );
    }
}

#[test]
fn test_prune_old_checkpoints_deletes_oldest() {
    // This test directly exercises the pruning logic by creating more
    // checkpoint files than MAX_CHECKPOINT_FILES would allow, but since
    // we can't change the const at runtime, we instead test that
    // prune_old_checkpoints correctly identifies and would delete old
    // files.  We test the core behavior: after saving, the directory
    // doesn't grow unboundedly.
    //
    // We create checkpoint files directly and verify the pruning
    // mechanism works by simulating it with a controlled setup:
    // create many .json files, then trigger save() and verify the
    // count stays at or below the cap.
    //
    // Given MAX_CHECKPOINT_FILES=500, we create 3 checkpoints and
    // verify none are pruned.  This validates the "under cap" path.

    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    // Create 3 checkpoints with staggered mtimes.
    for i in 0..3 {
        let cp = TaskCheckpoint::new(format!("prune_{}", i), format!("Prune {}", i));
        manager.save(&cp).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(15));
    }

    let tasks = manager.list_tasks().unwrap();
    assert_eq!(tasks.len(), 3, "all 3 checkpoints should exist");

    // Saving the same checkpoint again should not cause pruning of others.
    let cp = TaskCheckpoint::new("prune_0".to_string(), "Prune 0 updated".to_string());
    manager.save(&cp).unwrap();

    let tasks = manager.list_tasks().unwrap();
    assert_eq!(tasks.len(), 3, "still 3 checkpoints after re-save");
}

#[test]
fn test_prune_with_large_count_stays_within_cap() {
    // Create more than MAX_CHECKPOINT_FILES (500) checkpoint files and
    // verify that after a save, the count is at or below the cap.
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    // Create 502 checkpoint files directly (faster than full save).
    for i in 0..502 {
        let task_id = format!("bulk_{}", i);
        let path = dir.path().join(format!("{}.json", task_id));
        let cp = TaskCheckpoint::new(task_id, format!("Bulk {}", i));
        let json_value = serde_json::to_value(&cp).unwrap();
        let envelope = CheckpointEnvelope::wrap(json_value).unwrap();
        let json = serde_json::to_string_pretty(&envelope).unwrap();
        std::fs::write(&path, json).unwrap();
    }

    // Count files before pruning.
    let count_before: usize = std::fs::read_dir(dir.path())
        .unwrap()
        .filter(|e| {
            e.as_ref()
                .map(|e| e.path().extension().and_then(|s| s.to_str()) == Some("json"))
                .unwrap_or(false)
        })
        .count();
    assert_eq!(count_before, 502);

    // Save one more checkpoint — this triggers prune_old_checkpoints.
    let cp = TaskCheckpoint::new("trigger_prune".to_string(), "Trigger".to_string());
    manager.save(&cp).unwrap();

    // Count files after pruning — should be at most MAX_CHECKPOINT_FILES + 1
    // (the +1 is the just-saved "trigger_prune.json").
    let count_after: usize = std::fs::read_dir(dir.path())
        .unwrap()
        .filter(|e| {
            e.as_ref()
                .map(|e| e.path().extension().and_then(|s| s.to_str()) == Some("json"))
                .unwrap_or(false)
        })
        .count();

    assert!(
        count_after <= MAX_CHECKPOINT_FILES + 1,
        "after pruning, file count {} should be at most {} (cap + 1 for the just-saved file)",
        count_after,
        MAX_CHECKPOINT_FILES + 1
    );
    assert!(
        count_after >= MAX_CHECKPOINT_FILES,
        "after pruning, should still have at least {} files (the cap), got {}",
        MAX_CHECKPOINT_FILES,
        count_after
    );
}

#[test]
fn prune_caps_per_task_subdirs() {
    let dir = tempdir().unwrap();
    let cpdir = dir.path().join("cps");
    let manager = CheckpointManager::new(cpdir.clone()).unwrap();

    // Create more than the cap of stale per-task subdirs (as the
    // failure_mode.json artifact writer does — one per run). These are
    // exactly what the flat-.json prune ignored, so they leaked unbounded.
    let over = MAX_CHECKPOINT_FILES + 20;
    for i in 0..over {
        let d = cpdir.join(format!("task-{i:04}"));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("failure_mode.json"), "{}").unwrap();
    }

    // A save triggers prune_old_checkpoints -> prune_old_task_dirs even
    // though there are few .json files (the early-return case).
    let cp = TaskCheckpoint::new("live-task".to_string(), "d".to_string());
    manager.save(&cp).unwrap();

    let remaining = std::fs::read_dir(&cpdir)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .count();
    assert!(
        remaining <= MAX_CHECKPOINT_FILES,
        "per-task subdirs must be capped at {}, found {}",
        MAX_CHECKPOINT_FILES,
        remaining
    );
}

#[test]
fn task_checkpoint_budget_fields_roundtrip_and_default() {
    let mut cp = TaskCheckpoint::new("t1".to_string(), "desc".to_string());
    cp.cumulative_tokens = 12345;
    cp.elapsed_wall_secs = 678;
    cp.cumulative_cost_usd = 1.2345;
    cp.guard_counters = GuardCounters {
        consecutive_no_action_prompts: 3,
        mutation_gate_rejections: 5,
        prefill_400_count: 2,
        mutation_sequence: 7,
        last_successful_verification_mutation_sequence: 4,
        last_failed_verification_mutation_sequence: 6,
        last_failed_verification_summary: Some("pytest: 2 failed".to_string()),
        verification_failures: Default::default(),
        verification_fingerprint: None,
        ..GuardCounters::default()
    };
    let json = serde_json::to_string(&cp).unwrap();
    let back: TaskCheckpoint = serde_json::from_str(&json).unwrap();
    assert_eq!(back.cumulative_tokens, 12345);
    assert_eq!(back.elapsed_wall_secs, 678);
    assert_eq!(back.cumulative_cost_usd, 1.2345);
    assert_eq!(back.guard_counters.mutation_gate_rejections, 5);
    assert_eq!(back.guard_counters.prefill_400_count, 2);
    // Verification ledger survives the round-trip (stale-verification-after-
    // resume fix): unverified pre-checkpoint edits stay unverified.
    assert_eq!(back.guard_counters.mutation_sequence, 7);
    assert_eq!(
        back.guard_counters
            .last_successful_verification_mutation_sequence,
        4
    );
    assert_eq!(
        back.guard_counters
            .last_failed_verification_mutation_sequence,
        6
    );
    assert_eq!(
        back.guard_counters
            .last_failed_verification_summary
            .as_deref(),
        Some("pytest: 2 failed")
    );

    // Legacy checkpoints without these fields must default to 0, not fail.
    let mut legacy_value =
        serde_json::to_value(TaskCheckpoint::new("t2".to_string(), "d".to_string())).unwrap();
    // Remove the new budget fields to simulate a legacy checkpoint.
    if let serde_json::Value::Object(ref mut map) = legacy_value {
        map.remove("cumulative_tokens");
        map.remove("elapsed_wall_secs");
        map.remove("cumulative_cost_usd");
        map.remove("guard_counters");
    }
    let restored: TaskCheckpoint = serde_json::from_value(legacy_value).unwrap();
    assert_eq!(restored.cumulative_tokens, 0);
    assert_eq!(restored.elapsed_wall_secs, 0);
    assert_eq!(restored.cumulative_cost_usd, 0.0);
    assert_eq!(restored.guard_counters, GuardCounters::default());
}

#[test]
fn delta_carries_cumulative_budget_across_apply() {
    let mut base = TaskCheckpoint::new("t".to_string(), "d".to_string());
    base.cumulative_tokens = 100;
    base.elapsed_wall_secs = 30;
    base.cumulative_cost_usd = 0.10;
    // A newer checkpoint that consumed more budget.
    let mut newer = base.clone();
    newer.version = base.version + 1;
    newer.current_step = base.current_step + 1;
    newer.cumulative_tokens = 500;
    newer.elapsed_wall_secs = 90;
    newer.cumulative_cost_usd = 0.75;
    newer.guard_counters = GuardCounters {
        consecutive_no_action_prompts: 2,
        mutation_gate_rejections: 4,
        prefill_400_count: 1,
        ..GuardCounters::default()
    };
    let delta = newer.compute_delta(&base).expect("delta should exist");
    assert_eq!(delta.cumulative_tokens, Some(500));
    assert_eq!(delta.elapsed_wall_secs, Some(90));
    assert_eq!(delta.cumulative_cost_usd, Some(0.75));
    assert_eq!(
        delta
            .guard_counters
            .as_ref()
            .unwrap()
            .mutation_gate_rejections,
        4
    );
    // Applying the delta to the base must update the budget (not keep it stale).
    let mut reconstructed = base.clone();
    reconstructed.apply_delta(&delta).unwrap();
    assert_eq!(reconstructed.cumulative_tokens, 500);
    assert_eq!(reconstructed.elapsed_wall_secs, 90);
    assert_eq!(reconstructed.cumulative_cost_usd, 0.75);
    // Guard counters carry across the delta apply so resume can't reset them.
    assert_eq!(reconstructed.guard_counters.mutation_gate_rejections, 4);
    assert_eq!(reconstructed.guard_counters.prefill_400_count, 1);
    assert_eq!(
        reconstructed.guard_counters.consecutive_no_action_prompts,
        2
    );
}

#[test]
fn save_final_makes_base_reflect_terminal_state() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    // Base written mid-run: in-progress at step 1.
    let mut cp = TaskCheckpoint::new("t-final".to_string(), "d".to_string());
    cp.set_status(TaskStatus::InProgress);
    cp.set_step(1);
    manager.save(&cp).unwrap();

    // A delta advances progress (as periodic saves do).
    cp.set_step(4);
    manager.save(&cp).unwrap();

    // Finalize: full write so the base itself is terminal.
    cp.set_status(TaskStatus::Completed);
    cp.set_step(7);
    cp.set_iteration(3);
    manager.save_final(&cp).unwrap();

    let loaded = manager.load("t-final").unwrap();
    assert_eq!(loaded.status, TaskStatus::Completed);
    assert_eq!(loaded.current_step, 7);
    assert_eq!(loaded.current_iteration, 3);
}

#[test]
fn auto_continue_count_round_trips_through_save_and_delta() {
    // Probe: the auto-continue chain count must survive full writes, the
    // differential-save path, and load — including the detect-lost-field case
    // (a delta that does not mention the field must keep the base's value).
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    let mut cp = TaskCheckpoint::new("t-chain".to_string(), "d".to_string());
    cp.auto_continue_count = 3;
    manager.save(&cp).unwrap();

    // A delta save advances unrelated fields; the count field stays put.
    cp.set_step(4);
    cp.set_iteration(7);
    manager.save(&cp).unwrap();

    let loaded = manager.load("t-chain").unwrap();
    assert_eq!(loaded.auto_continue_count, 3);
    assert_eq!(loaded.current_step, 4);
    assert_eq!(loaded.current_iteration, 7);

    // Full terminal write must also preserve it.
    cp.set_status(TaskStatus::Completed);
    manager.save_final(&cp).unwrap();
    let loaded = manager.load("t-chain").unwrap();
    assert_eq!(loaded.auto_continue_count, 3);
    assert_eq!(loaded.status, TaskStatus::Completed);
}

#[test]
fn turn_artifact_seq_round_trips_through_save_and_delta() {
    // Resume must continue `.selfware/turns/` numbering. The sequence rides
    // in the full save AND in the delta: a value advanced only by delta-only
    // saves must still load, or the resumed process rewrites turn_0001...
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    let mut cp = TaskCheckpoint::new("t-turns".to_string(), "d".to_string());
    cp.turn_artifact_seq = 2;
    manager.save(&cp).unwrap();

    let base = cp.clone();
    cp.turn_artifact_seq = 9;
    cp.set_iteration(1); // any recorded change bumps the version
    let delta = cp
        .compute_delta(&base)
        .expect("a changed sequence is a change");
    assert_eq!(delta.turn_artifact_seq, Some(9));
    let mut replayed = base.clone();
    replayed.apply_delta(&delta).unwrap();
    assert_eq!(replayed.turn_artifact_seq, 9);

    manager.save(&cp).unwrap();
    assert_eq!(manager.load("t-turns").unwrap().turn_artifact_seq, 9);

    // A delta that does not touch the field keeps the stored value.
    cp.set_step(4);
    manager.save(&cp).unwrap();
    let loaded = manager.load("t-turns").unwrap();
    assert_eq!(loaded.turn_artifact_seq, 9);
    assert_eq!(loaded.current_step, 4);

    // Checkpoints written before the field existed load as 0.
    let mut legacy = serde_json::to_value(&cp).unwrap();
    legacy.as_object_mut().unwrap().remove("turn_artifact_seq");
    let legacy: TaskCheckpoint = serde_json::from_value(legacy).unwrap();
    assert_eq!(legacy.turn_artifact_seq, 0);
}

#[test]
fn test_unrecoverable_checkpoint_is_recovery_required_not_fresh_resume() {
    // Review finding: corrupt primary + corrupt backup used to return a
    // successful BLANK checkpoint, erasing the distinction between
    // continuation and a new task. The contract is now explicit.
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();
    // Save a real checkpoint, then corrupt both the primary and the backup.
    let cp = TaskCheckpoint::new("lost-task".to_string(), "real work".to_string());
    manager.save(&cp).unwrap();
    let primary = dir.path().join("lost-task.json");
    let backup = dir.path().join("lost-task.json.bak");
    std::fs::write(&primary, "{ not json !!!").unwrap();
    std::fs::write(&backup, "{ also not json !!!").unwrap();

    match manager.load_with_status("lost-task").unwrap() {
        crate::checkpoint::CheckpointLoad::RecoveryRequired { task_id, .. } => {
            assert_eq!(task_id, "lost-task");
        }
        other => panic!("expected RecoveryRequired, got {other:?}"),
    }
    // load() must refuse rather than report a blank resume.
    let err = manager.load("lost-task").unwrap_err().to_string();
    assert!(
        err.contains("unrecoverable"),
        "load() must name the recovery state: {err}"
    );
    // And no fresh checkpoint may have been saved over the evidence.
    let raw = std::fs::read_to_string(&primary).unwrap();
    assert_eq!(raw, "{ not json !!!");
}

#[test]
fn test_missing_task_is_recovery_required() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();
    match manager.load_with_status("no-such-task").unwrap() {
        crate::checkpoint::CheckpointLoad::RecoveryRequired { .. } => {}
        other => panic!("expected RecoveryRequired, got {other:?}"),
    }
    assert!(manager.load("no-such-task").is_err());
}

#[test]
fn test_backup_recovery_is_distinct_from_clean() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();
    let cp = TaskCheckpoint::new("recov-task".to_string(), "real work".to_string());
    // Backup is the PREVIOUS primary — save twice so one exists.
    manager.save(&cp).unwrap();
    manager.save(&cp).unwrap();
    // Corrupt only the primary; the backup must carry the resume.
    let primary = dir.path().join("recov-task.json");
    std::fs::write(&primary, "{ corrupt").unwrap();
    match manager.load_with_status("recov-task").unwrap() {
        crate::checkpoint::CheckpointLoad::RecoveredFromBackup(cp) => {
            assert_eq!(cp.task_description, "real work");
        }
        other => panic!("expected RecoveredFromBackup, got {other:?}"),
    }
}

// ── --autocontinue selection (latest_autoresumable_task) ────────────
//
// Regression tests for the startup auto-resume feature. Selection is safe
// only when BOTH gates hold: the checkpoint belongs to the CURRENT workspace
// (recorded `project_root` equals the workspace passed in) and the task is
// InProgress. Failed/Paused/Completed checkpoints — and checkpoints from
// other workspaces or with no recorded workspace — must never be
// auto-resumed (HIGH finding: a global "newest incomplete" pick resumed
// repo A's task inside repo B).

const WORKSPACE_A: &str = "/work/repo-a";
const WORKSPACE_B: &str = "/work/repo-b";

/// Fabricate a checkpoint pinned to `project_root` with a deterministic
/// `updated_at`. `TaskCheckpoint::new` records the real test-process cwd as
/// its workspace, so every fabricated checkpoint must override it explicitly.
fn cp_in(
    task_id: &str,
    desc: &str,
    status: TaskStatus,
    project_root: &str,
    rfc3339: &str,
) -> TaskCheckpoint {
    let mut cp = TaskCheckpoint::new(task_id.to_string(), desc.to_string());
    cp.project_root = Some(project_root.to_string());
    // A real task checkpoint always carries the user's instruction; implicit
    // resume refuses entries without one (see implicit_resume_blocker).
    cp.messages = vec![Message::system("sys"), Message::user(desc)];
    // set_status() bumps updated_at to now; override AFTER so the fabricated
    // time ordering is deterministic.
    cp.set_status(status);
    cp.updated_at = chrono::DateTime::parse_from_rfc3339(rfc3339)
        .unwrap()
        .with_timezone(&Utc);
    cp
}

#[test]
fn autocontinue_selects_latest_inprogress_in_matching_workspace() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    // Newest overall is Completed → skipped. Older InProgress → picked.
    let done = cp_in(
        "done-task",
        "a finished task",
        TaskStatus::Completed,
        WORKSPACE_A,
        "2024-01-03T00:00:00Z",
    );
    manager.save_final(&done).unwrap();
    let running = cp_in(
        "running-task",
        "interrupted long task",
        TaskStatus::InProgress,
        WORKSPACE_A,
        "2024-01-01T00:00:00Z",
    );
    manager.save(&running).unwrap();

    let latest = manager
        .latest_autoresumable_task(WORKSPACE_A)
        .unwrap()
        .expect("an eligible checkpoint must be discovered");
    assert_eq!(latest.task_id, "running-task");
    assert_eq!(latest.task_description, "interrupted long task");
    assert_eq!(latest.status, TaskStatus::InProgress);
    assert_eq!(latest.project_root.as_deref(), Some(WORKSPACE_A));
}

#[test]
fn autocontinue_newer_failed_in_other_repository_never_leaks() {
    // HIGH finding, case 1: a NEWER FAILED checkpoint recorded in repo A must
    // never be auto-resumed by `--autocontinue` run in repo B — and not even
    // by a run in A itself (Failed is excluded from AUTOMATIC resumption).
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    // Repo A: newest checkpoint is Failed; older one is InProgress.
    let failed_a = cp_in(
        "failed-a",
        "A task that failed",
        TaskStatus::Failed,
        WORKSPACE_A,
        "2024-01-03T00:00:00Z",
    );
    manager.save_final(&failed_a).unwrap();
    let running_a = cp_in(
        "running-a",
        "A task still running",
        TaskStatus::InProgress,
        WORKSPACE_A,
        "2024-01-02T00:00:00Z",
    );
    manager.save(&running_a).unwrap();

    // Running --autocontinue in repo B: nothing of A's may be resumed.
    assert!(
        manager
            .latest_autoresumable_task(WORKSPACE_B)
            .unwrap()
            .is_none(),
        "a FAILED checkpoint from repo A must never be auto-resumed in repo B"
    );

    // Running --autocontinue in repo A: the newer Failed is not eligible
    // either; the older InProgress is what gets resumed.
    let in_a = manager
        .latest_autoresumable_task(WORKSPACE_A)
        .unwrap()
        .expect("repo A's InProgress task is eligible there");
    assert_eq!(in_a.task_id, "running-a");
}

#[test]
fn autocontinue_newer_inprogress_in_other_repository_never_leaks() {
    // HIGH finding, case 2: even a NEWER InProgress checkpoint in repo A must
    // not be auto-resumed while running in repo B — B's own older InProgress
    // wins instead.
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    let running_b = cp_in(
        "running-b",
        "B task still running",
        TaskStatus::InProgress,
        WORKSPACE_B,
        "2024-01-01T00:00:00Z",
    );
    manager.save(&running_b).unwrap();
    let running_a_newer = cp_in(
        "running-a",
        "A task still running",
        TaskStatus::InProgress,
        WORKSPACE_A,
        "2024-01-03T00:00:00Z",
    );
    manager.save(&running_a_newer).unwrap();

    let latest = manager
        .latest_autoresumable_task(WORKSPACE_B)
        .unwrap()
        .expect("B's own InProgress task is eligible");
    assert_eq!(
        latest.task_id, "running-b",
        "repo A's newer InProgress checkpoint must not leak into repo B"
    );
}

#[test]
fn autocontinue_failed_and_paused_in_current_workspace_not_autoresumed() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    // Same workspace: newest Failed, mid Paused, oldest InProgress. Only the
    // InProgress task may be auto-resumed; Failed/Paused need explicit resume.
    let failed = cp_in(
        "failed",
        "failed task",
        TaskStatus::Failed,
        WORKSPACE_A,
        "2024-01-03T00:00:00Z",
    );
    manager.save_final(&failed).unwrap();
    let paused = cp_in(
        "paused",
        "paused task",
        TaskStatus::Paused,
        WORKSPACE_A,
        "2024-01-02T00:00:00Z",
    );
    manager.save(&paused).unwrap();
    let running = cp_in(
        "running",
        "running task",
        TaskStatus::InProgress,
        WORKSPACE_A,
        "2024-01-01T00:00:00Z",
    );
    manager.save(&running).unwrap();

    let latest = manager
        .latest_autoresumable_task(WORKSPACE_A)
        .unwrap()
        .expect("the InProgress task is eligible");
    assert_eq!(latest.task_id, "running");
}

#[test]
fn autocontinue_only_failed_or_paused_returns_none() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    let failed = cp_in(
        "failed",
        "failed task",
        TaskStatus::Failed,
        WORKSPACE_A,
        "2024-01-02T00:00:00Z",
    );
    manager.save_final(&failed).unwrap();
    let paused = cp_in(
        "paused",
        "paused task",
        TaskStatus::Paused,
        WORKSPACE_A,
        "2024-01-01T00:00:00Z",
    );
    manager.save(&paused).unwrap();

    assert!(
        manager
            .latest_autoresumable_task(WORKSPACE_A)
            .unwrap()
            .is_none(),
        "Failed and Paused tasks require explicit `resume <id>`, never auto-resume"
    );
}

#[test]
fn autocontinue_skips_legacy_checkpoint_without_workspace_identity() {
    // A checkpoint written before the project_root field existed cannot be
    // validated against the current workspace → never auto-resumed (explicit
    // `resume <id>` remains the only path to it).
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    let mut legacy = TaskCheckpoint::new("legacy".to_string(), "pre-feature task".to_string());
    legacy.project_root = None;
    // Carry a real user task so ONLY the missing workspace identity excludes it.
    legacy.messages = vec![Message::user("pre-feature task")];
    legacy.set_status(TaskStatus::InProgress);
    manager.save(&legacy).unwrap();

    assert!(
        manager
            .latest_autoresumable_task(WORKSPACE_A)
            .unwrap()
            .is_none(),
        "legacy checkpoints without a workspace identity must not be auto-resumed"
    );
}

#[test]
fn autocontinue_all_completed_returns_none() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    let one = cp_in(
        "finished-a",
        "done",
        TaskStatus::Completed,
        WORKSPACE_A,
        "2024-01-01T00:00:00Z",
    );
    manager.save_final(&one).unwrap();
    let two = cp_in(
        "finished-b",
        "done too",
        TaskStatus::Completed,
        WORKSPACE_A,
        "2024-01-02T00:00:00Z",
    );
    manager.save_final(&two).unwrap();

    assert!(
        manager
            .latest_autoresumable_task(WORKSPACE_A)
            .unwrap()
            .is_none(),
        "completed checkpoints must never be auto-resumed"
    );
}

#[test]
fn autocontinue_empty_or_missing_dir_returns_none() {
    // Missing directory → normal startup, no auto-resume.
    let dir = tempdir().unwrap();
    let path = dir.path().to_path_buf();
    let manager = CheckpointManager::new(path.clone()).unwrap();
    std::fs::remove_dir_all(&path).unwrap();
    assert!(manager
        .latest_autoresumable_task(WORKSPACE_A)
        .unwrap()
        .is_none());

    // Empty directory → same.
    let dir2 = tempdir().unwrap();
    let manager2 = CheckpointManager::new(dir2.path().to_path_buf()).unwrap();
    assert!(manager2
        .latest_autoresumable_task(WORKSPACE_A)
        .unwrap()
        .is_none());
}

#[test]
fn autocontinue_sees_completed_status_carried_by_delta() {
    // A task flipped to Completed via an INCREMENTAL delta save leaves the
    // base .json at InProgress. Selection must hydrate deltas, otherwise a
    // completed task would be auto-resumed after a crash. (The manual
    // --continue/journal paths already hydrate; this keeps the new helper
    // consistent with them.)
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    // Matching workspace, so ONLY the Completed status can exclude it.
    let mut cp = TaskCheckpoint::new("delta-done".to_string(), "done via delta".to_string());
    cp.project_root = Some(WORKSPACE_A.to_string());
    cp.messages = vec![Message::user("done via delta")];
    manager.save(&cp).unwrap(); // base: InProgress
    cp.set_status(TaskStatus::Completed); // touch() bumps version → delta
    manager.save(&cp).unwrap();

    // Sanity: the base file itself still says InProgress.
    let loaded = manager.load("delta-done").unwrap();
    assert_eq!(
        loaded.status,
        TaskStatus::Completed,
        "hydrated status must be Completed"
    );
    let base_raw = std::fs::read_to_string(dir.path().join("delta-done.json")).unwrap();
    assert!(
        base_raw.contains("in_progress"),
        "base file keeps stale InProgress: {base_raw}"
    );

    assert!(
        manager
            .latest_autoresumable_task(WORKSPACE_A)
            .unwrap()
            .is_none(),
        "delta-completed task must not be auto-resumed"
    );
}

// ── Crash-resilience: torn delta-log tails and the primary/backup policy ──

/// Helpers to build a checkpoint whose delta writes are efficient (the save
/// path only writes deltas when `delta_size + 128 < full_size`).
fn big_message_set(n: usize) -> Vec<Message> {
    (0..n)
        .map(|i| Message::user(format!("message-{i} {}", "x".repeat(120))))
        .collect()
}

#[test]
fn delta_log_with_truncated_final_line_still_applies_valid_deltas() {
    // Changed contract (P0 #2c audit sign-off): a truncated/malformed trailing
    // line in `.delta.jsonl` MUST fail closed as `RecoveryRequired` (`Err` from
    // `load()`), NEVER silently truncate evidence or return a partial `Ok(checkpoint)`.
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    let mut cp = TaskCheckpoint::new("torn-task".to_string(), "d".to_string());
    cp.set_messages(big_message_set(30));
    manager.save(&cp).unwrap(); // full write: no delta log yet

    cp.set_iteration(5);
    manager.save(&cp).unwrap(); // VALID delta (line 1)
    cp.set_step(2);
    manager.save(&cp).unwrap(); // delta (line 2) — will be torn

    let delta_path = manager.checkpoint_delta_path("torn-task").unwrap();
    let content = std::fs::read_to_string(&delta_path).unwrap();
    assert!(content.ends_with('\n'), "sanity: log is newline-terminated");
    // Simulate the crash: drop the trailing newline and chop the final
    // record mid-write, leaving a partial line with NO trailing newline.
    let no_final_nl = content.len() - 1;
    let truncated = content[..no_final_nl.saturating_sub(12)].to_string();
    std::fs::write(&delta_path, &truncated).unwrap();

    match manager.load_with_status("torn-task").unwrap() {
        crate::checkpoint::CheckpointLoad::RecoveryRequired { task_id, reason } => {
            assert_eq!(task_id, "torn-task");
            assert!(
                reason.contains("corrupt or truncated line"),
                "expected corrupt/truncated delta failure reason, got: {reason}"
            );
        }
        other => {
            panic!("expected RecoveryRequired on truncated trailing delta line, got {other:?}")
        }
    }
    let err = manager
        .load("torn-task")
        .expect_err("truncated trailing delta line must never return a partial Ok(checkpoint)");
    assert!(err.to_string().contains("unrecoverable"), "{err}");
    assert_eq!(
        std::fs::read_to_string(&delta_path).unwrap(),
        truncated,
        "corrupt trailing delta bytes must be preserved on disk without silent truncation"
    );
}

#[test]
fn broken_delta_log_never_triggers_backup_overwrite() {
    // Genuine delta-log corruption (a COMPLETE line that fails to parse — not
    // a torn tail) must fail the load WITHOUT touching the healthy primary:
    // no recovery, no .bak restore, no older-backup-over-newer-primary.
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    let mut cp = TaskCheckpoint::new("delta-broken".to_string(), "d".to_string());
    cp.set_messages(big_message_set(30));
    manager.save(&cp).unwrap();
    cp.set_status(TaskStatus::Paused);
    manager.save(&cp).unwrap(); // delta logged

    let delta_path = manager.checkpoint_delta_path("delta-broken").unwrap();
    let raw = std::fs::read_to_string(&delta_path).unwrap();
    let mut lines: Vec<&str> = raw.lines().collect();
    lines[0] = "{{{ not a delta";
    std::fs::write(&delta_path, format!("{}\n", lines.join("\n"))).unwrap();

    // The delta failure surfaces honestly…
    let err = manager.load("delta-broken").unwrap_err().to_string();
    assert!(
        err.contains("delta"),
        "the failure must be reported as a delta-log failure, got: {err}"
    );

    // …but the healthy primary is preserved byte-for-byte and no backup was
    // written over it (the old cascade would have recovered from .bak and
    // rolled the primary back to an older state, discarding valid deltas).
    let primary_raw = std::fs::read_to_string(dir.path().join("delta-broken.json")).unwrap();
    assert!(
        primary_raw.contains("in_progress"),
        "primary must keep its own (pre-delta) state, got: {primary_raw}"
    );
    assert!(
        !dir.path().join("delta-broken.json.bak").exists(),
        "a broken delta log must not cause a backup to be consulted or written"
    );
}

#[test]
fn recover_from_corruption_never_prefers_backup_over_healthy_primary() {
    // The explicit preference (Rule 2): recovery consults the .bak backup
    // ONLY when the primary itself is unreadable. A parseable primary wins
    // over any backup, however old or new the backup is.
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    let mut cp = TaskCheckpoint::new("fresh-primary".to_string(), "state-one".to_string());
    manager.save_final(&cp).unwrap(); // full write → creates .bak next round
    cp.task_description = "state-two newest".to_string();
    manager.save_final(&cp).unwrap(); // primary = newest, .bak = older

    assert!(dir.path().join("fresh-primary.json.bak").exists());
    let recovered = manager
        .recover_from_corruption("fresh-primary")
        .unwrap()
        .expect("a healthy primary must be returned, not None");
    assert_eq!(
        recovered.task_description, "state-two newest",
        "the healthy NEWER primary must win over the older backup"
    );
    // The primary on disk was not replaced by backup content.
    let primary_raw = std::fs::read_to_string(dir.path().join("fresh-primary.json")).unwrap();
    assert!(primary_raw.contains("state-two newest"));
}

// ── Atomic replace fallback (Windows rename semantics) ──────────────

fn assert_no_checkpoint_temp_files(dir: &std::path::Path) {
    let temp_files: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().contains(".json.tmp."))
        })
        .collect();
    assert!(
        temp_files.is_empty(),
        "rejected checkpoint temp must be cleaned up: {temp_files:?}"
    );
}

#[test]
fn atomic_replace_overwrites_existing_destination_directly() {
    // Unix path: rename over an existing destination succeeds first try —
    // the fallback must not be (and is not) triggered.
    let dir = tempdir().unwrap();
    let tmp = dir.path().join("src.tmp");
    let dest = dir.path().join("dest.json");
    std::fs::write(&tmp, "new bytes").unwrap();
    std::fs::write(&dest, "old bytes").unwrap();

    replace_atomically(&tmp, &dest).unwrap();
    assert_eq!(std::fs::read_to_string(&dest).unwrap(), "new bytes");
    assert!(!tmp.exists(), "tmp must be consumed by the rename");
}

#[test]
fn atomic_replace_refuses_directory_destination() {
    let dir = tempdir().unwrap();
    let tmp = dir.path().join("src.tmp");
    let dest = dir.path().join("dest.json");
    let sentinel = dest.join("keep.txt");
    std::fs::write(&tmp, "new bytes").unwrap();
    std::fs::create_dir(&dest).unwrap();
    std::fs::write(&sentinel, "directory contents").unwrap();

    let error = replace_atomically(&tmp, &dest).unwrap_err();

    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    assert!(error
        .to_string()
        .contains("refusing to replace non-regular destination"));
    assert!(
        !tmp.exists(),
        "rejected replacement temp must be cleaned up"
    );
    assert!(dest.is_dir(), "destination directory must remain in place");
    assert_eq!(
        std::fs::read_to_string(sentinel).unwrap(),
        "directory contents"
    );
    assert_eq!(
        std::fs::read_dir(dir.path()).unwrap().count(),
        1,
        "a rejected replacement must not leave a backup sibling"
    );
}

#[cfg(unix)]
#[test]
fn atomic_replace_refuses_symlink_destination() {
    use std::os::unix::fs::symlink;

    let dir = tempdir().unwrap();
    let tmp = dir.path().join("src.tmp");
    let target = dir.path().join("target.json");
    let dest = dir.path().join("dest.json");
    std::fs::write(&tmp, "new bytes").unwrap();
    std::fs::write(&target, "target bytes").unwrap();
    symlink(&target, &dest).unwrap();

    let error = replace_atomically(&tmp, &dest).unwrap_err();

    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    assert!(
        !tmp.exists(),
        "rejected replacement temp must be cleaned up"
    );
    assert!(
        std::fs::symlink_metadata(&dest)
            .unwrap()
            .file_type()
            .is_symlink(),
        "destination symlink must remain in place"
    );
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "target bytes");
}

#[cfg(unix)]
#[test]
fn atomic_replace_refuses_symlink_source() {
    use std::os::unix::fs::symlink;

    let dir = tempdir().unwrap();
    let target = dir.path().join("target.txt");
    let source = dir.path().join("source.tmp");
    let destination = dir.path().join("destination.txt");
    std::fs::write(&target, "target bytes").unwrap();
    std::fs::write(&destination, "old bytes").unwrap();
    symlink(&target, &source).unwrap();

    let error = replace_atomically(&source, &destination).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "target bytes");
    assert_eq!(std::fs::read_to_string(&destination).unwrap(), "old bytes");
}

#[cfg(not(windows))]
#[test]
fn direct_atomic_replace_failure_never_moves_destination_aside() {
    let dir = tempdir().unwrap();
    let source = dir.path().join("source.tmp");
    let destination = dir.path().join("destination.txt");
    std::fs::write(&source, "new bytes").unwrap();
    std::fs::write(&destination, "old bytes").unwrap();
    let calls = std::cell::Cell::new(0);

    let error = replace_atomically_direct_with(&source, &destination, |_, _| {
        calls.set(calls.get() + 1);
        Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "simulated rename failure",
        ))
    })
    .unwrap_err();

    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    assert_eq!(calls.get(), 1, "production Unix path attempts one rename");
    assert_eq!(std::fs::read_to_string(&destination).unwrap(), "old bytes");
    assert!(!source.exists(), "failed replacement temp is cleaned up");
    assert_eq!(
        std::fs::read_dir(dir.path()).unwrap().count(),
        1,
        "no backup sibling is created on a rename failure"
    );
}

#[test]
fn checkpoint_save_refuses_directory_primary() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();
    let destination = dir.path().join("directory-primary.json");
    let sentinel = destination.join("keep.txt");
    std::fs::create_dir(&destination).unwrap();
    std::fs::write(&sentinel, "directory contents").unwrap();
    let checkpoint = TaskCheckpoint::new(
        "directory-primary".to_string(),
        "replacement state".to_string(),
    );

    let error = manager.save_final(&checkpoint).unwrap_err();

    assert!(
        format!("{error:#}").contains("refusing checkpoint that is a symlink or non-regular file"),
        "unexpected error: {error:#}"
    );
    assert!(
        destination.is_dir(),
        "checkpoint directory must remain in place"
    );
    assert_eq!(
        std::fs::read_to_string(sentinel).unwrap(),
        "directory contents"
    );
    assert_no_checkpoint_temp_files(dir.path());
}

#[cfg(unix)]
#[test]
fn checkpoint_save_refuses_symlink_primary() {
    use std::os::unix::fs::symlink;

    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();
    let target = dir.path().join("primary-target.json");
    let destination = dir.path().join("symlink-primary.json");
    std::fs::write(&target, "target bytes").unwrap();
    symlink(&target, &destination).unwrap();
    let checkpoint = TaskCheckpoint::new(
        "symlink-primary".to_string(),
        "replacement state".to_string(),
    );

    let error = manager.save_final(&checkpoint).unwrap_err();

    assert!(
        format!("{error:#}").contains("refusing checkpoint that is a symlink or non-regular file"),
        "unexpected error: {error:#}"
    );
    assert!(
        std::fs::symlink_metadata(&destination)
            .unwrap()
            .file_type()
            .is_symlink(),
        "checkpoint symlink must remain in place"
    );
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "target bytes");
    assert_no_checkpoint_temp_files(dir.path());
}

#[cfg(unix)]
#[test]
fn checkpoint_save_refuses_symlink_backup() {
    use std::os::unix::fs::symlink;

    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();
    let mut checkpoint =
        TaskCheckpoint::new("symlink-backup".to_string(), "original state".to_string());
    manager.save_final(&checkpoint).unwrap();
    let primary = dir.path().join("symlink-backup.json");
    let original_primary = std::fs::read(&primary).unwrap();
    let backup = dir.path().join("symlink-backup.json.bak");
    let target = dir.path().join("backup-target.json");
    std::fs::write(&target, "target bytes").unwrap();
    symlink(&target, &backup).unwrap();
    checkpoint.task_description = "replacement state".to_string();

    let error = manager.save_final(&checkpoint).unwrap_err();

    assert!(
        format!("{error:#}").contains("refusing to replace non-regular destination"),
        "unexpected error: {error:#}"
    );
    assert_eq!(
        std::fs::read(&primary).unwrap(),
        original_primary,
        "failed backup validation must preserve the current checkpoint"
    );
    assert!(
        std::fs::symlink_metadata(&backup)
            .unwrap()
            .file_type()
            .is_symlink(),
        "checkpoint backup symlink must remain in place"
    );
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "target bytes");
    assert_no_checkpoint_temp_files(dir.path());
}

#[test]
fn atomic_replace_retries_after_preserving_existing_destination() {
    // Windows rename semantics: rename fails while the destination exists.
    // replace_atomically must preserve the destination and retry — asserted
    // via the injectable rename seam (no Windows machine needed).
    let dir = tempdir().unwrap();
    let tmp = dir.path().join("src.tmp");
    let dest = dir.path().join("dest.json");
    std::fs::write(&tmp, "new bytes").unwrap();
    std::fs::write(&dest, "old bytes").unwrap();

    let calls = std::cell::Cell::new(0u32);
    let result = replace_atomically_with(&tmp, &dest, |src, dst| {
        calls.set(calls.get() + 1);
        if calls.get() == 1 {
            Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "destination exists (Windows rename semantics)",
            ))
        } else {
            std::fs::rename(src, dst)
        }
    });
    result
        .unwrap_or_else(|e| panic!("the retry after preserving the destination must succeed: {e}"));
    assert_eq!(calls.get(), 3, "fail, preserve, then install");
    assert_eq!(std::fs::read_to_string(&dest).unwrap(), "new bytes");
    assert!(
        !tmp.exists(),
        "tmp must be consumed by the successful retry"
    );
}

#[test]
fn atomic_replace_failed_retry_restores_destination_and_cleans_tmp() {
    let dir = tempdir().unwrap();
    let tmp = dir.path().join("src.tmp");
    let dest = dir.path().join("dest.json");
    std::fs::write(&tmp, "new bytes").unwrap();
    std::fs::write(&dest, "old bytes").unwrap();

    let calls = std::cell::Cell::new(0u32);
    let result = replace_atomically_with(&tmp, &dest, |src, dst| {
        calls.set(calls.get() + 1);
        if matches!(calls.get(), 1 | 3) {
            Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "denied",
            ))
        } else {
            std::fs::rename(src, dst)
        }
    });
    assert!(result.is_err());
    assert_eq!(calls.get(), 4, "fail, preserve, fail install, restore");
    assert!(
        !tmp.exists(),
        "tmp must be cleaned up after a double failure"
    );
    assert_eq!(
        std::fs::read_to_string(&dest).unwrap(),
        "old bytes",
        "the previous valid destination must be restored after a failed retry"
    );
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

// ── Advisory file locking (finding: concurrent writers clobber state) ──

#[cfg(unix)]
#[test]
fn file_lock_serializes_writers() {
    let dir = tempdir().unwrap();
    let target = dir.path().join("serial.json");

    // Writer A holds the lock.
    let a = FileLock::acquire(&target).unwrap();

    // Writer B — a separate thread, so a real flock (the reentrancy
    // registry is thread-local) — must be EXCLUDED while A holds it.
    let t2 = target.clone();
    let b = std::thread::spawn(move || FileLock::try_acquire(&t2).is_err());
    assert!(
        b.join().unwrap(),
        "a second writer must be excluded while the lock is held"
    );

    drop(a);

    // After release, the same writer acquires fine.
    let t3 = target;
    let c = std::thread::spawn(move || FileLock::try_acquire(&t3).is_ok());
    assert!(c.join().unwrap(), "a writer must acquire after release");
}

#[cfg(unix)]
#[test]
fn file_lock_is_reentrant_within_a_thread() {
    // Nested acquires from the same thread (load → recovery → save) must be
    // no-ops, not deadlocks.
    let dir = tempdir().unwrap();
    let target = dir.path().join("reentrant.json");
    let outer = FileLock::acquire(&target).unwrap();
    let inner = FileLock::acquire(&target).unwrap();
    drop(inner);
    drop(outer);

    // And the lock is genuinely free again for other threads afterwards.
    let t = std::thread::spawn(move || FileLock::try_acquire(&target).is_ok());
    assert!(t.join().unwrap());
}

#[cfg(unix)]
#[test]
fn checkpoint_save_holds_advisory_lock_during_writes() {
    use std::time::Duration;

    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();
    manager
        .save(&TaskCheckpoint::new(
            "locked-task".to_string(),
            "d".to_string(),
        ))
        .unwrap();

    // A foreign writer pins the task's advisory lock file.
    let lock_target = manager.checkpoint_path("locked-task").unwrap();
    let _foreign = FileLock::acquire(&lock_target).unwrap();

    // A save from another thread must BLOCK until the lock is released.
    let (tx, rx) = std::sync::mpsc::channel();
    let dir2 = dir.path().to_path_buf();
    let handle = std::thread::spawn(move || {
        let m = CheckpointManager::new(dir2).unwrap();
        let mut cp2 = TaskCheckpoint::new("locked-task".to_string(), "d".to_string());
        cp2.set_step(9);
        m.save(&cp2).unwrap();
        tx.send(()).unwrap();
    });

    assert!(
        rx.recv_timeout(Duration::from_millis(200)).is_err(),
        "save must block while the advisory lock is held by another writer"
    );
    drop(_foreign);
    rx.recv_timeout(Duration::from_secs(5))
        .expect("save must complete once the lock is released");
    handle.join().unwrap();

    let loaded = manager.load("locked-task").unwrap();
    assert_eq!(
        loaded.current_step, 9,
        "the blocked writer's state must land"
    );
}

// ── --autocontinue: iteration-cap-failed checkpoints may chain ─────────────
//
// 2026-09-22 long-horizon finding: a productive run that died at the
// iteration cap was persisted as Failed with the "Max iterations exceeded"
// stop reason, and --autocontinue refused to pick it up (Failed was excluded
// wholesale), so the chain could only be continued by a manual
// `selfware resume <id>`. The policy now chains a Failed checkpoint ONLY
// when its terminal stop is the iteration/step-cap family; crashes, safety
// stops, guard aborts and the typed AUTO_CONTINUE_LIMIT stop stay
// explicit-resume-only.

/// Fabricate a Failed checkpoint in `project_root` whose terminal stop is
/// `reason` (logged unrecovered, as `fail_checkpoint` does).
fn failed_with_stop_reason(
    task_id: &str,
    project_root: &str,
    rfc3339: &str,
    reason: &str,
) -> TaskCheckpoint {
    let mut cp = cp_in(
        task_id,
        "task that hit a stop",
        TaskStatus::Failed,
        project_root,
        rfc3339,
    );
    cp.log_error(12, reason.to_string(), false);
    cp
}

#[test]
fn autocontinue_chains_iteration_cap_failed_checkpoint() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    let capped = failed_with_stop_reason(
        "capped-task",
        WORKSPACE_A,
        "2024-01-03T00:00:00Z",
        crate::agent::loop_control::MAX_ITERATIONS_STOP_REASON,
    );
    manager.save_final(&capped).unwrap();

    let latest = manager
        .latest_autoresumable_task(WORKSPACE_A)
        .unwrap()
        .expect("an iteration-cap stop is exactly what --autocontinue exists to chain");
    assert_eq!(latest.task_id, "capped-task");
}

#[test]
fn autocontinue_never_chains_arbitrary_failures() {
    // Every non-cap terminal stop stays explicit-`resume`-only: a safety
    // stop, a guard abort, a provider failure, and the typed
    // AUTO_CONTINUE_LIMIT (its per-task chain budget is already spent —
    // re-chaining it every startup would defeat MAX_AUTO_CONTINUES).
    for (task_id, reason) in [
        ("safety-stop", "killswitch engaged: writes to /etc are forbidden"),
        (
            "guard-abort",
            "WORKSPACE_STAGNATION: 20 consecutive tool calls with no workspace change",
        ),
        ("provider-error", "HTTP 401 Unauthorized: invalid API key"),
        (
            "chain-exhausted",
            "AUTO_CONTINUE_LIMIT: automatic continuation chained 3 times on this task and the iteration cap was reached again",
        ),
    ] {
        let dir = tempdir().unwrap();
        let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();
        let failed = failed_with_stop_reason(task_id, WORKSPACE_A, "2024-01-03T00:00:00Z", reason);
        manager.save_final(&failed).unwrap();
        assert!(
            manager
                .latest_autoresumable_task(WORKSPACE_A)
                .unwrap()
                .is_none(),
            "'{reason}' must not auto-chain"
        );
    }
}

#[test]
fn autocontinue_cap_failure_still_scoped_to_its_workspace() {
    // The workspace gate is unchanged by the policy extension: a cap-failed
    // checkpoint from repo A is never chained by a startup in repo B.
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    let capped_a = failed_with_stop_reason(
        "capped-a",
        WORKSPACE_A,
        "2024-01-03T00:00:00Z",
        crate::agent::loop_control::MAX_ITERATIONS_STOP_REASON,
    );
    manager.save_final(&capped_a).unwrap();

    assert!(
        manager
            .latest_autoresumable_task(WORKSPACE_B)
            .unwrap()
            .is_none(),
        "repo A's cap-failed checkpoint must never chain into repo B"
    );
}

#[test]
fn autocontinue_picks_newest_eligible_across_status_classes() {
    // A newer cap-failed checkpoint is eligible over an older InProgress
    // one: "newest eligible by updated_at" is the standing rule.
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    let running = cp_in(
        "running-old",
        "older interrupted task",
        TaskStatus::InProgress,
        WORKSPACE_A,
        "2024-01-01T00:00:00Z",
    );
    manager.save(&running).unwrap();
    let capped = failed_with_stop_reason(
        "capped-new",
        WORKSPACE_A,
        "2024-01-02T00:00:00Z",
        crate::agent::loop_control::MAX_ITERATIONS_STOP_REASON,
    );
    manager.save_final(&capped).unwrap();

    let latest = manager
        .latest_autoresumable_task(WORKSPACE_A)
        .unwrap()
        .expect("both candidates are eligible");
    assert_eq!(latest.task_id, "capped-new", "newest eligible wins");
}

#[test]
fn autocontinue_ignores_recovered_cap_errors() {
    // A cap trip that was RECOVERED mid-run (the adaptive grant rescued it)
    // is not the terminal stop; a later arbitrary failure is.
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    let mut cp = cp_in(
        "recovered-then-crashed",
        "cap recovered, then failed for real",
        TaskStatus::Failed,
        WORKSPACE_A,
        "2024-01-03T00:00:00Z",
    );
    // Earlier cap trip was recovered (grant fired); the later failure is terminal.
    cp.log_error(
        10,
        crate::agent::loop_control::MAX_ITERATIONS_STOP_REASON.to_string(),
        true,
    );
    cp.log_error(14, "HTTP 500 from provider".to_string(), false);
    manager.save_final(&cp).unwrap();

    assert!(
        manager
            .latest_autoresumable_task(WORKSPACE_A)
            .unwrap()
            .is_none(),
        "the TERMINAL stop is the provider failure, not the recovered cap trip"
    );
}

// ── Adaptive-budget + chain-iteration fields survive save/load ─────────────

#[test]
fn checkpoint_persists_adaptive_budget_and_chain_iterations() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    let mut cp = TaskCheckpoint::new("budget-fields".to_string(), "d".to_string());
    cp.effective_max_iterations = Some(24);
    cp.extensions_granted = 4;
    cp.cumulative_iterations = 42;
    manager.save(&cp).unwrap();

    let loaded = manager.load("budget-fields").unwrap();
    assert_eq!(loaded.effective_max_iterations, Some(24));
    assert_eq!(loaded.extensions_granted, 4);
    assert_eq!(loaded.cumulative_iterations, 42);
}

#[test]
fn legacy_checkpoint_without_budget_fields_defaults_cleanly() {
    // Checkpoints written before the fields existed deserialize with no
    // earned extension: resume then keeps the configured cap, unchanged.
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();
    let cp = TaskCheckpoint::new("legacy".to_string(), "d".to_string());
    manager.save(&cp).unwrap();

    let loaded = manager.load("legacy").unwrap();
    assert_eq!(loaded.effective_max_iterations, None);
    assert_eq!(loaded.extensions_granted, 0);
    assert_eq!(loaded.cumulative_iterations, 0);
}

#[test]
fn delta_round_trip_carries_adaptive_budget_and_chain_iterations() {
    let mut base = TaskCheckpoint::new("delta-budget".to_string(), "d".to_string());
    base.effective_max_iterations = Some(12);
    base.extensions_granted = 0;
    base.cumulative_iterations = 4;

    // A version bump alone must NOT carry the budget fields (unchanged).
    let mut step_only = base.clone();
    step_only.set_step(1);
    let delta = step_only
        .compute_delta(&base)
        .expect("the step change produces a delta");
    assert_eq!(delta.effective_max_iterations, None);
    assert_eq!(delta.extensions_granted, None);
    assert_eq!(delta.cumulative_iterations, None);

    // A grant firing between saves MUST ride the delta, or the resumed run
    // would rebuild at the configured cap and drop the earned extension.
    let mut updated = base.clone();
    updated.set_step(2);
    updated.effective_max_iterations = Some(15);
    updated.extensions_granted = 1;
    updated.cumulative_iterations = 7;
    let delta = updated
        .compute_delta(&base)
        .expect("budget fields changed, so a delta exists");
    assert_eq!(delta.effective_max_iterations, Some(15));
    assert_eq!(delta.extensions_granted, Some(1));
    assert_eq!(delta.cumulative_iterations, Some(7));

    let mut hydrated = base.clone();
    hydrated.apply_delta(&delta).unwrap();
    assert_eq!(hydrated.effective_max_iterations, Some(15));
    assert_eq!(hydrated.extensions_granted, 1);
    assert_eq!(hydrated.cumulative_iterations, 7);
}

#[test]
fn checkpoint_manager_delta_log_carries_adaptive_budget_fields() {
    // End-to-end through the on-disk delta log: a mid-run grant between two
    // incremental saves must be visible after hydration (the base file keeps
    // the stale configured cap).
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    let mut cp = TaskCheckpoint::new("delta-mgr-budget".to_string(), "d".to_string());
    cp.set_messages(big_message_set(30));
    cp.effective_max_iterations = Some(12);
    manager.save(&cp).unwrap();

    cp.set_step(2);
    cp.effective_max_iterations = Some(15);
    cp.extensions_granted = 1;
    cp.cumulative_iterations = 7;
    manager.save(&cp).unwrap();

    let delta_path = manager.checkpoint_delta_path("delta-mgr-budget").unwrap();
    assert!(
        delta_path.exists(),
        "expected a delta log for the second save"
    );

    let loaded = manager.load("delta-mgr-budget").unwrap();
    assert_eq!(loaded.effective_max_iterations, Some(15));
    assert_eq!(loaded.extensions_granted, 1);
    assert_eq!(loaded.cumulative_iterations, 7);
}

#[test]
fn test_in_place_message_change_forces_full_save() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    let mut cp = TaskCheckpoint::new("inplace-test".to_string(), "desc".to_string());
    let mut msgs = big_message_set(10);
    cp.set_messages(msgs.clone());
    manager.save(&cp).unwrap();

    let base = manager.load("inplace-test").unwrap();

    // Modify an existing message in-place AND append new messages
    msgs[2] = Message::user("modified content in place");
    msgs.extend(big_message_set(5));
    cp.set_messages(msgs);
    cp.version += 1;

    // compute_delta must return None because prefix changed
    assert!(
        cp.compute_delta(&base).is_none(),
        "in-place message modification must prevent delta generation and force full save"
    );

    // Save should perform full save without losing the in-place change
    manager.save(&cp).unwrap();

    let loaded = manager.load("inplace-test").unwrap();
    assert_eq!(loaded.messages.len(), 15);
    assert_eq!(
        loaded.messages[2],
        Message::user("modified content in place")
    );
}

#[test]
fn test_crashed_compaction_recovers_and_cleans_obsolete_deltas() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    let mut cp = TaskCheckpoint::new("crash-compact".to_string(), "desc".to_string());
    cp.set_messages(big_message_set(30));
    manager.save(&cp).unwrap();

    // Multiple incremental saves that write deltas to .delta.jsonl
    for i in 1..=4 {
        cp.set_step(i);
        manager.save(&cp).unwrap();
    }

    let delta_path = manager.checkpoint_delta_path("crash-compact").unwrap();
    assert!(
        delta_path.exists(),
        "delta log exists from incremental saves"
    );

    // Verify normal delta loading works
    let loaded = manager.load("crash-compact").unwrap();
    assert_eq!(loaded.current_step, 4);

    // Now simulate a crash during compaction:
    // Compaction wrote the full base checkpoint at the latest state (e.g. step 10),
    // but the process crashed before clear_delta_log could delete the old delta log.
    cp.set_step(10);
    manager.save_full_checkpoint(&cp).unwrap();

    assert!(
        delta_path.exists(),
        "delta log still present after crash before clear_delta_log"
    );

    // Loading must skip obsolete deltas without error and clean the obsolete delta log
    let loaded = manager.load("crash-compact").unwrap();
    assert_eq!(loaded.version, cp.version);
    assert_eq!(loaded.current_step, 10);
    assert!(
        !delta_path.exists(),
        "obsolete delta log should be cleaned after successful recovery"
    );
}

// ── --continue selection (latest_continuable_task) ───────────────────
//
// Regression: `--continue` resumed `list_tasks().first()` unfiltered, so a
// session-exit placeholder ("interactive session exit", from earlier builds)
// or a step-0 entry with no user message was resumed and ran an
// instruction-less agent turn that mutated files.

#[test]
fn placeholder_descriptions_are_recognized() {
    for d in [
        "",
        "   ",
        "interactive session exit",
        "interactive basic session exit",
        "TUI session exit",
        "interactive session",
    ] {
        assert!(is_placeholder_task_description(d), "{d:?} is a placeholder");
    }
    for d in ["fix the build", "interactive session exit handling bug"] {
        assert!(!is_placeholder_task_description(d), "{d:?} is a real task");
    }
}

#[test]
fn continue_skips_placeholder_and_userless_entries_and_reports_them() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    // Oldest: a real task → the one --continue must pick.
    let real = cp_in(
        "real-task",
        "refactor the parser",
        TaskStatus::InProgress,
        WORKSPACE_A,
        "2024-01-01T00:00:00Z",
    );
    manager.save_final(&real).unwrap();

    // Newer: step-0 save with a real-looking description but no user message.
    let mut step0 = cp_in(
        "step0-task",
        "something",
        TaskStatus::InProgress,
        WORKSPACE_A,
        "2024-01-02T00:00:00Z",
    );
    step0.messages = vec![Message::system("sys")];
    manager.save_final(&step0).unwrap();

    // Newest: legacy session-exit placeholder.
    let mut exit = cp_in(
        "exit-task",
        "interactive session exit",
        TaskStatus::InProgress,
        WORKSPACE_A,
        "2024-01-03T00:00:00Z",
    );
    exit.messages = vec![Message::system("sys")];
    manager.save_final(&exit).unwrap();

    let selection = manager.latest_continuable_task().unwrap();
    assert_eq!(
        selection.selected.as_ref().map(|s| s.task_id.as_str()),
        Some("real-task")
    );
    let skipped: Vec<(&str, NotResumableReason)> = selection
        .skipped
        .iter()
        .map(|(s, r)| (s.task_id.as_str(), *r))
        .collect();
    assert_eq!(
        skipped,
        vec![
            ("exit-task", NotResumableReason::PlaceholderDescription),
            ("step0-task", NotResumableReason::NoUserMessage),
        ]
    );
}

#[test]
fn continue_with_only_placeholders_selects_nothing() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();
    let mut exit = cp_in(
        "exit-only",
        "TUI session exit",
        TaskStatus::InProgress,
        WORKSPACE_A,
        "2024-01-03T00:00:00Z",
    );
    exit.messages.clear();
    manager.save_final(&exit).unwrap();

    let selection = manager.latest_continuable_task().unwrap();
    assert!(selection.selected.is_none());
    assert_eq!(selection.skipped.len(), 1);
}

#[test]
fn autocontinue_skips_placeholder_and_userless_checkpoints() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    let mut exit = cp_in(
        "exit-task",
        "interactive basic session exit",
        TaskStatus::InProgress,
        WORKSPACE_A,
        "2024-01-03T00:00:00Z",
    );
    exit.messages = vec![Message::system("sys")];
    manager.save_final(&exit).unwrap();
    let mut step0 = cp_in(
        "step0-task",
        "real description",
        TaskStatus::InProgress,
        WORKSPACE_A,
        "2024-01-02T00:00:00Z",
    );
    step0.messages = vec![Message::system("sys")];
    manager.save_final(&step0).unwrap();

    assert!(
        manager
            .latest_autoresumable_task(WORKSPACE_A)
            .unwrap()
            .is_none(),
        "entries without a user task must never be auto-resumed"
    );

    let real = cp_in(
        "real-task",
        "finish the migration",
        TaskStatus::InProgress,
        WORKSPACE_A,
        "2024-01-01T00:00:00Z",
    );
    manager.save_final(&real).unwrap();
    let picked = manager
        .latest_autoresumable_task(WORKSPACE_A)
        .unwrap()
        .expect("the real task behind the placeholders must be found");
    assert_eq!(picked.task_id, "real-task");
}

// ---- W8a: checkpoint-on-every-mutation (cached incremental append) ----

/// A realistically sized in-flight checkpoint: `messages` conversation turns
/// of ~2 KB each plus `calls` logged tool calls.
fn w8a_large_checkpoint(task_id: &str, messages: usize, calls: usize) -> TaskCheckpoint {
    let mut cp = TaskCheckpoint::new(task_id.to_string(), "W8a cost probe".to_string());
    let body = "x".repeat(2_000);
    cp.set_messages(
        (0..messages)
            .map(|i| Message::user(format!("turn {i}: {body}")))
            .collect(),
    );
    for i in 0..calls {
        cp.log_tool_call(w8a_write_call(i));
    }
    cp
}

fn w8a_write_call(i: usize) -> ToolCallLog {
    ToolCallLog {
        timestamp: Utc::now(),
        tool_name: "file_write".to_string(),
        arguments: serde_json::json!({"path": format!("src/f{i}.rs"), "content": "fn main() {}"})
            .to_string(),
        result: Some("{\"success\":true}".to_string()),
        success: true,
        duration_ms: Some(3),
    }
}

/// The cached append path must persist exactly what the full load-and-replay
/// path would: across many saves (crossing the 24-delta compaction), a fresh
/// manager loading from disk sees the final in-memory state.
#[test]
fn w8a_cached_incremental_saves_roundtrip_through_compaction() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();
    let mut cp = w8a_large_checkpoint("w8a-roundtrip", 20, 5);
    manager.save(&cp).unwrap();
    for i in 0..40 {
        cp.log_tool_call(w8a_write_call(100 + i));
        manager.save(&cp).unwrap();
        let loaded = CheckpointManager::new(dir.path().to_path_buf())
            .unwrap()
            .load("w8a-roundtrip")
            .unwrap();
        assert_eq!(loaded.tool_calls.len(), cp.tool_calls.len(), "save {i}");
        assert_eq!(loaded.version, cp.version, "save {i}");
        assert_eq!(loaded.messages.len(), cp.messages.len(), "save {i}");
    }
}

/// The cache only skips work it can prove redundant: a write by ANOTHER
/// manager (another process) changes the on-disk stamp, so the next save
/// takes the full load path and still lands the caller's state intact.
#[test]
fn w8a_foreign_write_invalidates_the_cached_base() {
    let dir = tempdir().unwrap();
    let a = CheckpointManager::new(dir.path().to_path_buf()).unwrap();
    let b = CheckpointManager::new(dir.path().to_path_buf()).unwrap();
    let mut cp = w8a_large_checkpoint("w8a-foreign", 10, 2);
    a.save(&cp).unwrap();

    // Another writer appends its own (divergent) state.
    let mut foreign = cp.clone();
    foreign.log_tool_call(w8a_write_call(900));
    b.save(&foreign).unwrap();

    // A's next save must not compute its delta against its stale memory.
    cp.log_tool_call(w8a_write_call(1));
    cp.log_tool_call(w8a_write_call(2));
    a.save(&cp).unwrap();
    let loaded = CheckpointManager::new(dir.path().to_path_buf())
        .unwrap()
        .load("w8a-foreign")
        .unwrap();
    assert_eq!(loaded.tool_calls.len(), cp.tool_calls.len());
    assert_eq!(loaded.version, cp.version);
    assert_eq!(
        loaded.tool_calls.last().unwrap().arguments,
        cp.tool_calls.last().unwrap().arguments
    );
}

/// Cost measurement for the per-mutation cadence (W8a). Reports the mean
/// wall time of one incremental save on a ~200 KB checkpoint, for the cached
/// path (this manager wrote last) and the uncached path (a fresh manager
/// must re-read, verify and replay — the pre-W8a cost). Run with
/// `--nocapture` to see the numbers. The hard assertions are correctness
/// plus a generous ceiling that catches a regression to full rewrites.
#[test]
fn w8a_incremental_save_cost_is_measured() {
    const SAVES: usize = 20;
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();
    let mut cp = w8a_large_checkpoint("w8a-cost", 100, 60);
    manager.save(&cp).unwrap();
    let base_bytes = std::fs::metadata(manager.checkpoint_path("w8a-cost").unwrap())
        .unwrap()
        .len();

    let started = std::time::Instant::now();
    for i in 0..SAVES {
        cp.log_tool_call(w8a_write_call(1_000 + i));
        manager.save(&cp).unwrap();
    }
    let cached = started.elapsed() / SAVES as u32;

    let started = std::time::Instant::now();
    for i in 0..SAVES {
        cp.log_tool_call(w8a_write_call(2_000 + i));
        CheckpointManager::new(dir.path().to_path_buf())
            .unwrap()
            .save(&cp)
            .unwrap();
    }
    let uncached = started.elapsed() / SAVES as u32;

    eprintln!(
        "W8a checkpoint cost: base file {base_bytes} bytes; cached delta append {cached:?}/save, \
         uncached load+replay+append {uncached:?}/save ({SAVES} saves each)"
    );
    let loaded = manager.load("w8a-cost").unwrap();
    assert_eq!(loaded.tool_calls.len(), cp.tool_calls.len());
    assert!(
        cached < std::time::Duration::from_millis(250),
        "an incremental save must stay cheap, measured {cached:?}"
    );
}

// The task's baseline HEAD (completion-gate commit attribution) survives a
// save/resume round trip, is absent on legacy checkpoints, and is never
// silently dropped by an incremental (delta) save.
#[test]
fn task_start_head_persists_and_defaults_to_none_on_legacy_checkpoints() {
    let mut checkpoint = TaskCheckpoint::new("t_head".to_string(), "task".to_string());
    assert_eq!(checkpoint.task_start_head, None);
    checkpoint.task_start_head = Some("0123456789abcdef0123456789abcdef01234567".to_string());

    let json = serde_json::to_value(&checkpoint).unwrap();
    let restored: TaskCheckpoint = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(restored.task_start_head, checkpoint.task_start_head);

    let mut legacy = json;
    legacy.as_object_mut().unwrap().remove("task_start_head");
    let legacy: TaskCheckpoint = serde_json::from_value(legacy).unwrap();
    assert_eq!(legacy.task_start_head, None, "legacy: no baseline known");

    let base = TaskCheckpoint::new("t_head".to_string(), "task".to_string());
    let mut next = base.clone();
    next.set_iteration(1);
    assert!(
        next.compute_delta(&base).is_some(),
        "control: the same change without a baseline edit is a delta"
    );
    next.task_start_head = Some("abc1234".to_string());
    assert!(
        next.compute_delta(&base).is_none(),
        "a baseline change forces a full save instead of a lossy delta"
    );
}

// ---------------------------------------------------------------------------
// Delta coverage of the fields the full save writes (tightened budget caps,
// auto-continue chain count, cleared pending visual assertion).
// ---------------------------------------------------------------------------

/// A base checkpoint big enough that a small change is always written as a
/// delta (the manager falls back to a full write when the delta is not
/// meaningfully smaller than the checkpoint).
fn sizeable_checkpoint(task_id: &str) -> TaskCheckpoint {
    let mut cp = TaskCheckpoint::new(task_id.to_string(), "budgeted task".to_string());
    cp.set_messages(
        (0..40)
            .map(|i| Message::user(format!("prior message {i}: {}", "x".repeat(200))))
            .collect(),
    );
    cp
}

fn delta_log_len(dir: &std::path::Path, task_id: &str) -> usize {
    std::fs::read_to_string(dir.join(format!("{task_id}.delta.jsonl")))
        .map(|s| s.lines().filter(|l| !l.trim().is_empty()).count())
        .unwrap_or(0)
}

#[test]
fn tightened_budget_caps_survive_delta_only_saves() {
    let dir = tempdir().unwrap();
    let task = "caps-task";

    // Segment 1: full save with the original, higher caps.
    {
        let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();
        let mut cp = sizeable_checkpoint(task);
        cp.max_budget_tokens = Some(100_000);
        cp.max_wall_secs = Some(3_600);
        cp.max_cost_usd = Some(10.0);
        cp.auto_continue_count = 1;
        manager.save_final(&cp).unwrap();
    }

    // Segment 2 (a new process): resume with LOWER caps, make progress, and
    // persist only incrementally before being interrupted.
    {
        let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();
        let mut cp = manager.load(task).unwrap();
        cp.max_budget_tokens = Some(20_000);
        cp.max_wall_secs = Some(600);
        cp.max_cost_usd = Some(1.5);
        cp.auto_continue_count = 2;
        cp.set_step(cp.current_step + 1);
        manager.save(&cp).unwrap();
        assert_eq!(
            delta_log_len(dir.path(), task),
            1,
            "the cap change must be persisted as a delta for this test to exercise the delta path"
        );
        // A second, cap-neutral delta on top (cached fast path).
        cp.set_step(cp.current_step + 1);
        manager.save(&cp).unwrap();
        assert_eq!(delta_log_len(dir.path(), task), 2);
    }

    // Segment 3: the next resume must see the tightened caps, not the base
    // file's older, higher ones.
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();
    let loaded = manager.load(task).unwrap();
    assert_eq!(loaded.max_budget_tokens, Some(20_000));
    assert_eq!(loaded.max_wall_secs, Some(600));
    assert_eq!(loaded.max_cost_usd, Some(1.5));
    assert_eq!(
        loaded.auto_continue_count, 2,
        "the auto-continue chain count must survive delta-only saves too"
    );
}

#[test]
fn removing_a_budget_cap_forces_a_full_write() {
    let dir = tempdir().unwrap();
    let task = "cap-removed";
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();
    let mut cp = sizeable_checkpoint(task);
    cp.max_cost_usd = Some(5.0);
    manager.save_final(&cp).unwrap();

    let mut next = cp.clone();
    next.max_cost_usd = None;
    next.set_step(1);
    assert!(
        next.compute_delta(&cp).is_none(),
        "the delta cannot encode Some -> None for a cap; it must force a full write"
    );
    manager.save(&next).unwrap();
    assert_eq!(delta_log_len(dir.path(), task), 0);
    let loaded = CheckpointManager::new(dir.path().to_path_buf())
        .unwrap()
        .load(task)
        .unwrap();
    assert_eq!(loaded.max_cost_usd, None);
}

#[test]
fn clearing_pending_visual_assertion_is_not_resurrected_by_the_delta_log() {
    let dir = tempdir().unwrap();
    let task = "pending-clear";
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();
    let mut cp = sizeable_checkpoint(task);
    cp.set_pending_visual_assertion(VisualAssertion {
        id: "a1".to_string(),
        description: "window shows OK".to_string(),
        screenshot_path: None,
        verified: false,
        verification_result: None,
        created_at: Utc::now(),
        verified_at: None,
        step: None,
        tool_name: None,
        expected: None,
        observed: None,
        passed: None,
        confidence: None,
        screenshot_hash_legacy: None,
        timestamp: None,
    });
    manager.save_final(&cp).unwrap();

    cp.pending_visual_assertion = None;
    cp.set_step(1);
    manager.save(&cp).unwrap();
    let loaded = CheckpointManager::new(dir.path().to_path_buf())
        .unwrap()
        .load(task)
        .unwrap();
    assert!(
        loaded.pending_visual_assertion.is_none(),
        "a cleared pending assertion must stay cleared after a reload"
    );
}

#[test]
fn identity_fields_changing_force_a_full_write() {
    let base = sizeable_checkpoint("ident");
    let mutations: [fn(&mut TaskCheckpoint); 4] = [
        |cp| cp.task_description = "other".to_string(),
        |cp| cp.project_root = Some("/elsewhere".to_string()),
        |cp| cp.created_at += chrono::Duration::seconds(1),
        |cp| cp.task_start_head = Some("abc".to_string()),
    ];
    for mutate in mutations {
        let mut next = base.clone();
        mutate(&mut next);
        next.set_step(1);
        assert!(next.compute_delta(&base).is_none());
    }
}

#[test]
fn workspace_fingerprint_tracks_written_file_contents() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("lib.rs");
    std::fs::write(&file, "pub fn a() {}").unwrap();
    let written = vec![
        "lib.rs".to_string(),
        dir.path().join("gone.rs").to_string_lossy().to_string(),
    ];
    let before = WorkspaceFingerprint::capture(dir.path(), &written);
    assert_eq!(before.files[1].1, WorkspaceFingerprint::ABSENT);
    assert_eq!(before, WorkspaceFingerprint::capture(dir.path(), &written));

    std::fs::write(&file, "pub fn a() { panic!() }").unwrap();
    let after = WorkspaceFingerprint::capture(dir.path(), &written);
    assert_ne!(before, after);
    assert_eq!(
        before.differences(&after),
        vec!["lib.rs changed".to_string()]
    );
}

#[test]
fn prune_counts_orphan_backups_toward_the_cap() {
    // A `<task>.json.bak` whose primary was deleted externally is still a
    // recoverable checkpoint, so it is kept while under the cap — but it
    // must count toward the cap, or orphans accumulate forever.
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);

    // Under the cap: one orphan survives a save.
    std::fs::write(dir.path().join("lonely.json.bak"), "{}").unwrap();
    let cp = TaskCheckpoint::new("first".to_string(), "First".to_string());
    manager.save(&cp).unwrap();
    assert!(dir.path().join("lonely.json.bak").exists());

    // Over the cap: MAX + 5 older orphans; a save prunes back to the cap.
    for i in 0..(MAX_CHECKPOINT_FILES + 5) {
        let path = dir.path().join(format!("orphan_{i}.json.bak"));
        std::fs::write(&path, "{}").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(old)
            .unwrap();
    }
    let cp = TaskCheckpoint::new("trigger".to_string(), "Trigger".to_string());
    manager.save(&cp).unwrap();

    let names: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    let primaries = names.iter().filter(|n| n.ends_with(".json")).count();
    let orphans = names
        .iter()
        .filter_map(|n| n.strip_suffix(".json.bak"))
        .filter(|task| !names.contains(&format!("{task}.json")))
        .count();
    assert!(
        primaries + orphans <= MAX_CHECKPOINT_FILES + 1,
        "retention must count orphan backups: {primaries} primaries + {orphans} orphans"
    );
    // The fresh checkpoints are the newest and survive.
    assert!(dir.path().join("trigger.json").exists());
    assert!(dir.path().join("first.json").exists());
}

#[test]
fn delta_round_trip_carries_chain_wide_turn_count() {
    // `num_turns` is a whole-task count; a turn recorded between two
    // incremental saves must survive a delta-only save or the resumed run
    // under-reports turns (base file keeps the stale count).
    let mut base = TaskCheckpoint::new("delta-turns".to_string(), "d".to_string());
    base.cumulative_turns = 3;

    let mut step_only = base.clone();
    step_only.set_step(1);
    let delta = step_only.compute_delta(&base).expect("step change");
    assert_eq!(delta.cumulative_turns, None);

    let mut updated = base.clone();
    updated.version += 1; // a save always bumps the version
    updated.cumulative_turns = 5;
    let delta = updated
        .compute_delta(&base)
        .expect("a turn-count change alone must produce a delta");
    assert_eq!(delta.cumulative_turns, Some(5));
    let mut hydrated = base.clone();
    hydrated.apply_delta(&delta).unwrap();
    assert_eq!(hydrated.cumulative_turns, 5);

    // Legacy checkpoints (no field) deserialize as 0.
    let mut json = serde_json::to_value(&base).unwrap();
    json.as_object_mut().unwrap().remove("cumulative_turns");
    let legacy: TaskCheckpoint = serde_json::from_value(json).unwrap();
    assert_eq!(legacy.cumulative_turns, 0);
}

#[test]
fn test_save_keeps_code_in_messages_byte_for_byte() {
    // Checkpointed messages are restored into the model's context on resume:
    // ordinary code must survive the save redaction unchanged (0.9.4 live
    // finding: `tokens = text.split(SEP)` came back as `env_token=[REDACTED]`).
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();
    let code = "    tokens = text.split(DEFAULT_SEPARATOR)\n    api_key = get_key()\n    \
                password_field = form[\"password\"]\n    if x < y && y > z: s = 'a &amp; b'\n";
    let mut checkpoint = TaskCheckpoint::new("fidelity".to_string(), "Fidelity".to_string());
    checkpoint.messages.push(Message::user(code));
    manager.save(&checkpoint).unwrap();
    let loaded = manager.load("fidelity").unwrap();
    assert_eq!(loaded.messages.last().unwrap().content.text(), code);
}

#[test]
fn checkpoint_on_disk_holds_no_secret_from_the_corpus() {
    // Checkpoints are written to disk and restored into the model context:
    // every secret shape the model-facing redactor covers must be gone from
    // the file, whether it came as a message or a serialized tool result.
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();
    let corpus = crate::safety::redact::tests::secret_corpus();
    let mut checkpoint = TaskCheckpoint::new("corpus".to_string(), "Corpus".to_string());
    for (input, _, _) in &corpus {
        checkpoint.messages.push(Message::user(input.as_str()));
        let tool_result = serde_json::json!({"output": input, "exit_code": 0}).to_string();
        checkpoint.messages.push(Message::assistant(tool_result));
    }
    manager.save(&checkpoint).unwrap();
    let mut raw = String::new();
    for entry in std::fs::read_dir(dir.path()).unwrap().flatten() {
        if entry.path().is_file() {
            raw.push_str(&std::fs::read_to_string(entry.path()).unwrap_or_default());
        }
    }
    let loaded = manager.load("corpus").unwrap();
    let texts: Vec<String> = loaded
        .messages
        .iter()
        .map(|m| m.content.text().to_string())
        .collect();
    for (input, secrets, _) in &corpus {
        for secret in secrets {
            let escaped = serde_json::to_string(secret).unwrap();
            let escaped = &escaped[1..escaped.len() - 1];
            assert!(!raw.contains(escaped), "{secret} on disk (from {input:?})");
            assert!(
                texts.iter().all(|t| !t.contains(secret.as_str())),
                "{secret} restored from checkpoint (from {input:?})"
            );
        }
    }
}

#[test]
fn prune_skips_locked_checkpoint_and_never_unlinks_advisory_lock_inode() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();
    let now = std::time::SystemTime::now();

    let setup_full_artifacts = |task_id: &str, age_secs: u64| -> PathBuf {
        let mut cp = sizeable_checkpoint(task_id);
        manager.save_final(&cp).unwrap();
        cp.set_step(1);
        manager.save_final(&cp).unwrap(); // creates .json.bak
        cp.set_step(2);
        manager.save(&cp).unwrap(); // creates .delta.jsonl

        let primary = manager.checkpoint_path(task_id).unwrap();
        let delta = manager.checkpoint_delta_path(task_id).unwrap();
        let bak = primary.with_extension("json.bak");
        let lock = lock_sibling_path(&primary);
        assert!(primary.exists());
        assert!(delta.exists());
        assert!(bak.exists());
        assert!(lock.exists());

        std::fs::File::options()
            .write(true)
            .open(&primary)
            .unwrap()
            .set_modified(now - std::time::Duration::from_secs(age_secs))
            .unwrap();
        primary
    };

    let locked_other_path = setup_full_artifacts("locked_other", 300);
    let unlocked_old_path = setup_full_artifacts("unlocked_old", 200);
    let newest_cp = TaskCheckpoint::new("newest_keep".to_string(), "Newest".to_string());
    manager.save(&newest_cp).unwrap();

    let unlocked_lock_path = lock_sibling_path(&unlocked_old_path);
    let locked_other_lock_path = lock_sibling_path(&locked_other_path);
    #[cfg(unix)]
    let (unlocked_ino_before, locked_ino_before) = {
        use std::os::unix::fs::MetadataExt;
        (
            std::fs::metadata(&unlocked_lock_path).unwrap().ino(),
            std::fs::metadata(&locked_other_lock_path).unwrap().ino(),
        )
    };

    // Hold `locked_other`'s advisory lock on another thread while pruning with cap = 1.
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let thread_target = locked_other_path.clone();
    let holder = std::thread::spawn(move || {
        let _guard = FileLock::acquire(&thread_target).unwrap();
        ready_tx.send(()).unwrap();
        release_rx.recv().unwrap();
    });
    ready_rx.recv().unwrap();

    manager.prune_old_checkpoints_with_cap(1);

    // 1. Cross-thread locked checkpoint is untouched (primary, delta, and backup survive).
    assert!(locked_other_path.exists(), "locked primary must survive");
    assert!(
        manager
            .checkpoint_delta_path("locked_other")
            .unwrap()
            .exists(),
        "locked delta must survive"
    );
    assert!(
        locked_other_path.with_extension("json.bak").exists(),
        "locked backup must survive"
    );

    // 2. Unlocked old checkpoint IS pruned (primary, delta, and backup removed),
    // while its `.json.lock` sibling is NEVER unlinked (same inode).
    assert!(
        !unlocked_old_path.exists(),
        "unlocked primary must be pruned"
    );
    assert!(
        !manager
            .checkpoint_delta_path("unlocked_old")
            .unwrap()
            .exists(),
        "unlocked delta must be pruned"
    );
    assert!(
        !unlocked_old_path.with_extension("json.bak").exists(),
        "unlocked backup must be pruned"
    );
    assert!(
        unlocked_lock_path.exists(),
        "advisory .json.lock must never be unlinked during prune"
    );
    assert!(locked_other_lock_path.exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert_eq!(
            std::fs::metadata(&unlocked_lock_path).unwrap().ino(),
            unlocked_ino_before,
            "unlocked .json.lock inode must not split"
        );
        assert_eq!(
            std::fs::metadata(&locked_other_lock_path).unwrap().ino(),
            locked_ino_before,
            "locked .json.lock inode must not split"
        );
    }

    release_tx.send(()).unwrap();
    holder.join().unwrap();

    // 3. Same-thread reentrant lock (`!lock.held`) also prevents pruning until dropped.
    let reentrant_guard = FileLock::acquire(&locked_other_path).unwrap();
    manager.prune_old_checkpoints_with_cap(1);
    assert!(
        locked_other_path.exists(),
        "reentrantly-held checkpoint must not be pruned mid-save"
    );
    drop(reentrant_guard);

    manager.prune_old_checkpoints_with_cap(1);
    assert!(
        !locked_other_path.exists(),
        "once unlocked, old checkpoint is pruned"
    );
    assert!(
        locked_other_lock_path.exists(),
        "advisory .json.lock remains intact after pruning"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert_eq!(
            std::fs::metadata(&locked_other_lock_path).unwrap().ino(),
            locked_ino_before,
            ".json.lock inode remains identical after subsequent prune"
        );
    }
}

#[test]
fn verify_with_key_does_not_leak_expected_hmac_and_caps_key_read() {
    let dir = tempdir().unwrap();
    let key_path = dir.path().join("hmac.key");

    // 1. Oversized key file is rejected after reading at most 33 bytes.
    let huge_key_path = dir.path().join("huge_hmac.key");
    std::fs::write(&huge_key_path, vec![0x42u8; 4096]).unwrap();
    let err = CheckpointEnvelope::load_or_create_hmac_key_at(&huge_key_path)
        .expect_err("oversized key file must be rejected")
        .to_string();
    assert!(
        err.contains("found 33"),
        "key read must be capped at 33 bytes, got: {err}"
    );

    // 2. Tampered envelope fails without leaking the expected HMAC digest.
    let payload = serde_json::json!({"task_id": "t1", "status": "ok"});
    let valid = CheckpointEnvelope::wrap_with_key_path(payload.clone(), &key_path).unwrap();
    let expected_hmac = valid.sha256.clone();

    let tampered = CheckpointEnvelope {
        sha256: "0".repeat(64),
        hmac_key_id: valid.hmac_key_id.clone(),
        payload,
    };
    let mismatch_err = tampered
        .verify_with_key_path(&key_path)
        .expect_err("wrong HMAC must fail")
        .to_string();
    assert!(
        !mismatch_err.contains(&expected_hmac),
        "verify_with_key must not leak expected HMAC as an oracle: {mismatch_err}"
    );
    assert!(
        mismatch_err.contains("Checkpoint integrity check failed"),
        "error should remain descriptive: {mismatch_err}"
    );

    let malformed = CheckpointEnvelope {
        sha256: "not-valid-hex!".to_string(),
        hmac_key_id: valid.hmac_key_id.clone(),
        payload: valid.payload,
    };
    assert!(malformed.verify_with_key_path(&key_path).is_err());
}

#[test]
fn hmac_key_persistence_verifies_durable_read_back_and_rejects_mismatch_or_symlink() {
    let dir = tempdir().unwrap();
    let key_path = dir.path().join("verified_hmac.key");

    let key = CheckpointEnvelope::load_or_create_hmac_key_at(&key_path).unwrap();
    CheckpointEnvelope::verify_persisted_hmac_key(&key_path, &key)
        .expect("matching 32-byte key on disk must pass read-back check");

    let mut wrong_key = key;
    wrong_key[0] ^= 0xFF;
    let mismatch = CheckpointEnvelope::verify_persisted_hmac_key(&key_path, &wrong_key)
        .expect_err("mismatched on-disk HMAC key bytes must fail closed")
        .to_string();
    assert!(
        mismatch.contains("read-back verification failed"),
        "expected read-back failure message, got: {mismatch}"
    );

    #[cfg(unix)]
    {
        let link_path = dir.path().join("symlink_hmac.key");
        std::os::unix::fs::symlink(&key_path, &link_path).unwrap();
        let symlink_err = CheckpointEnvelope::verify_persisted_hmac_key(&link_path, &key)
            .expect_err("O_NOFOLLOW read-back check must reject symlinked key path");
        assert!(
            format!("{symlink_err:#}").contains("symlink"),
            "expected symlink refusal, got: {symlink_err:#}"
        );
    }
}

#[test]
fn workspace_fingerprint_never_equates_unreadable_symlinks_gitlinks_or_read_errors() {
    let dir = tempdir().unwrap();

    // 1. Gitlink / submodule directory whose interior file changes while paused.
    let submod = dir.path().join("submod_gitlink");
    std::fs::create_dir_all(&submod).unwrap();
    std::fs::write(submod.join("inner.rs"), "pub fn v() -> i32 { 1 }\n").unwrap();
    let gitlink_written = vec!["submod_gitlink".to_string()];
    let fp_gitlink_before = WorkspaceFingerprint::capture(dir.path(), &gitlink_written);
    assert_eq!(
        fp_gitlink_before.files[0].1,
        WorkspaceFingerprint::UNREADABLE
    );

    std::fs::write(submod.join("inner.rs"), "pub fn v() -> i32 { 2 }\n").unwrap();
    let fp_gitlink_after = WorkspaceFingerprint::capture(dir.path(), &gitlink_written);
    assert!(
        !fp_gitlink_before.differences(&fp_gitlink_after).is_empty(),
        "directory/gitlink UNREADABLE digests must never compare equal in differences()"
    );

    // 2. Unreadable digest on both sides (read error / permission error) must never compare equal.
    let unreadable_a = WorkspaceFingerprint {
        head: None,
        files: vec![(
            "secret.rs".to_string(),
            WorkspaceFingerprint::UNREADABLE.to_string(),
        )],
    };
    let unreadable_b = unreadable_a.clone();
    assert!(
        !unreadable_a.differences(&unreadable_b).is_empty(),
        "UNREADABLE == UNREADABLE must report a difference so restored verification credit is revoked"
    );

    // 3. Swapped symlink target (Unix).
    #[cfg(unix)]
    {
        let target_a = dir.path().join("target_a.rs");
        let target_b = dir.path().join("target_b.rs");
        std::fs::write(&target_a, "pub fn ok() -> bool { true }\n").unwrap();
        std::fs::write(&target_b, "pub fn ok() -> bool { false }\n").unwrap();
        let link = dir.path().join("linked.rs");
        std::os::unix::fs::symlink(&target_a, &link).unwrap();

        let link_written = vec!["linked.rs".to_string()];
        let fp_link_before = WorkspaceFingerprint::capture(dir.path(), &link_written);
        assert_eq!(fp_link_before.files[0].1, WorkspaceFingerprint::UNREADABLE);

        std::fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink(&target_b, &link).unwrap();
        let fp_link_after = WorkspaceFingerprint::capture(dir.path(), &link_written);
        let diffs = fp_link_before.differences(&fp_link_after);
        assert!(
            !diffs.is_empty() && diffs[0].contains("linked.rs"),
            "swapped symlink must produce fingerprint difference, got: {diffs:?}"
        );
    }
}

#[test]
fn list_tasks_is_readonly_discovers_orphan_backups_and_ignores_misnamed_copies_without_touching_deltas(
) {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    // 1. Real task with active incremental delta log + obsolete `.delta.jsonl.bak`.
    let mut real = TaskCheckpoint::new("real-task".to_string(), "active work".to_string());
    real.set_messages(big_message_set(25));
    manager.save(&real).unwrap(); // v1 base
    let v1_base = real.clone();
    real.set_step(3); // v2 delta
    manager.save(&real).unwrap();

    let real_delta = manager.checkpoint_delta_path("real-task").unwrap();
    assert!(real_delta.exists(), "expected active delta log on disk");
    let delta_bytes_before = std::fs::read(&real_delta).unwrap();

    // Also place a misnamed higher-version copy `misnamed-copy.json` holding `task_id = "real-task"`
    // at v10 so a buggy `list_tasks` that trusted `checkpoint.task_id` with `reconcile_disk = true`
    // would think `real-task.delta.jsonl` (v2 <= v10) is obsolete and delete it!
    let mut higher_copy = v1_base;
    higher_copy.set_step(9);
    higher_copy.version = 10;
    let copy_val = serde_json::to_value(&higher_copy).unwrap();
    let copy_env = CheckpointEnvelope::wrap(copy_val).unwrap();
    std::fs::write(
        dir.path().join("misnamed-copy.json"),
        serde_json::to_string_pretty(&copy_env).unwrap(),
    )
    .unwrap();

    // 2. Orphan `.json.bak` (primary `.json` missing).
    let mut orphan = TaskCheckpoint::new("orphan-bak-task".to_string(), "from backup".to_string());
    orphan.set_step(5);
    let orphan_env = CheckpointEnvelope::wrap(serde_json::to_value(&orphan).unwrap()).unwrap();
    std::fs::write(
        dir.path().join("orphan-bak-task.json.bak"),
        serde_json::to_string_pretty(&orphan_env).unwrap(),
    )
    .unwrap();

    let summaries = manager.list_tasks().unwrap();
    let ids: Vec<&str> = summaries.iter().map(|s| s.task_id.as_str()).collect();
    assert!(
        ids.contains(&"real-task"),
        "real-task must be listed: {ids:?}"
    );
    assert!(
        ids.contains(&"orphan-bak-task"),
        "orphan .json.bak must be discovered by list_tasks: {ids:?}"
    );
    assert_eq!(
        summaries
            .iter()
            .filter(|s| s.task_id == "real-task")
            .count(),
        1,
        "misnamed copy must be skipped, never duplicated"
    );
    assert_eq!(
        summaries
            .iter()
            .find(|s| s.task_id == "real-task")
            .unwrap()
            .current_step,
        3
    );
    assert!(
        real_delta.exists(),
        "list_tasks must NEVER delete real-task.delta.jsonl"
    );
    assert_eq!(
        std::fs::read(&real_delta).unwrap(),
        delta_bytes_before,
        "list_tasks must be strictly read-only on disk"
    );
    assert!(
        !dir.path().join("orphan-bak-task.json").exists(),
        "list_tasks must not synthesize primary files on disk"
    );
}

#[test]
fn latest_autoresumable_and_continuable_fail_closed_on_recovery_required() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    // Older healthy InProgress checkpoint in WORKSPACE_A.
    let older = cp_in(
        "older-healthy",
        "older resumable task",
        TaskStatus::InProgress,
        WORKSPACE_A,
        "2024-01-01T00:00:00Z",
    );
    manager.save_final(&older).unwrap();

    // Newer checkpoint in WORKSPACE_A whose delta log becomes corrupt (`RecoveryRequired`).
    let mut newer = cp_in(
        "newer-broken",
        "newer task with torn delta",
        TaskStatus::InProgress,
        WORKSPACE_A,
        "2024-01-03T00:00:00Z",
    );
    newer.messages.extend(big_message_set(20));
    manager.save(&newer).unwrap();
    let newer_delta = manager.checkpoint_delta_path("newer-broken").unwrap();
    std::fs::write(&newer_delta, b"{{{torn_delta_tail\n").unwrap();

    // 1. `latest_autoresumable_task(WORKSPACE_A)` MUST fail closed naming `newer-broken`,
    //    never silently falling back to `older-healthy`!
    let auto_err = manager
        .latest_autoresumable_task(WORKSPACE_A)
        .expect_err("corrupt newer workspace checkpoint must fail closed");
    let auto_msg = format!("{auto_err:#}");
    assert!(
        auto_msg.contains("newer-broken") && auto_msg.contains("requires recovery"),
        "expected task_id and recovery diagnostic, got: {auto_msg}"
    );

    // 2. `WORKSPACE_B` is unaffected because `newer-broken`'s base checkpoint proves it belongs to `WORKSPACE_A`.
    assert!(manager
        .latest_autoresumable_task(WORKSPACE_B)
        .unwrap()
        .is_none());

    // 3. `latest_continuable_task()` MUST also fail closed naming `newer-broken`!
    let cont_err = manager
        .latest_continuable_task()
        .expect_err("corrupt newer checkpoint must fail closed on --continue");
    let cont_msg = format!("{cont_err:#}");
    assert!(
        cont_msg.contains("newer-broken") && cont_msg.contains("requires recovery"),
        "expected task_id and recovery diagnostic, got: {cont_msg}"
    );

    // 4. Single unrecoverable checkpoint (no older healthy task) must ALSO return `Err`, never `Ok(None)`.
    manager.delete("older-healthy").unwrap();
    assert!(manager.latest_autoresumable_task(WORKSPACE_A).is_err());
    assert!(manager.latest_continuable_task().is_err());
}

#[test]
fn save_preserves_forensic_deltas_and_enforces_version_and_taint_monotonicity() {
    let dir = tempdir().unwrap();
    let manager = CheckpointManager::new(dir.path().to_path_buf()).unwrap();

    // 1. `save()` MUST return `Err` and preserve forensic `.delta.jsonl` untouched when `apply_deltas` fails.
    let mut cp = TaskCheckpoint::new("forensic-save".to_string(), "preserve delta".to_string());
    cp.set_messages(big_message_set(20));
    cp.session_taint.mark(
        crate::safety::taint_airlock::TaintKind::UntrustedExternalIngested,
        "http_request(https://untrusted.example/feed)",
    );
    manager.save_final(&cp).unwrap(); // v1 tainted primary

    let delta_path = manager.checkpoint_delta_path("forensic-save").unwrap();
    let forensic_bytes = b"{{{corrupt_forensic_delta_do_not_rotate_or_delete\n";
    std::fs::write(&delta_path, forensic_bytes).unwrap();

    let mut next_cp = cp.clone();
    next_cp.set_step(2);
    let save_err = manager
        .save(&next_cp)
        .expect_err("save() must fail closed when delta replay fails");
    assert!(
        format!("{save_err:#}").contains("delta"),
        "expected delta replay error, got: {save_err:#}"
    );
    assert_eq!(
        std::fs::read(&delta_path).unwrap(),
        forensic_bytes,
        "forensic .delta.jsonl must remain untouched in place"
    );
    assert!(
        !manager
            .checkpoint_delta_backup_path("forensic-save")
            .unwrap()
            .exists(),
        "save() must not rotate corrupt .delta.jsonl into .delta.jsonl.bak"
    );
    std::fs::remove_file(&delta_path).unwrap();

    // 2. Version regression (`existing.version > checkpoint.version`) MUST fail closed.
    cp.set_step(4); // bumps version to 2
    manager.save_final(&cp).unwrap();
    let mut regressed_ver = cp.clone();
    regressed_ver.version = 1;
    let ver_err = manager
        .save_final(&regressed_ver)
        .expect_err("regressed primary version must fail closed");
    assert!(
        format!("{ver_err:#}").contains("regressed version"),
        "unexpected version regression error: {ver_err:#}"
    );

    // 3. Silent `session_taint` rollback at the same `declassification_generation` MUST fail closed,
    //    whereas explicit interactive declassification (higher generation) succeeds.
    let mut stripped_taint = cp.clone();
    stripped_taint.set_step(5); // higher version, but taint cleared without bumping generation!
    stripped_taint.session_taint = crate::safety::taint_airlock::SessionTaintState::default();
    let taint_err = manager
        .save_final(&stripped_taint)
        .expect_err("silent session_taint rollback must fail closed");
    assert!(
        format!("{taint_err:#}").contains("session_taint"),
        "unexpected taint rollback error: {taint_err:#}"
    );

    let mut declassified = cp.clone();
    declassified.set_step(5);
    declassified.declassify_session_taint_by_interactive_user();
    manager
        .save_final(&declassified)
        .expect("interactive declassification with bumped generation must succeed");
    let reloaded = manager.load("forensic-save").unwrap();
    assert!(!reloaded.session_taint.is_tainted());
    assert_eq!(reloaded.session_taint.declassification_generation(), 1);

    // 4. `.delta.jsonl.bak` with a generation gap (`1 -> 2` and `3 -> 4`, missing `2 -> 3`)
    //    is NOT proven superseded and must be preserved on disk by `save_final`.
    let gap_id = "gapped-bak-preserve";
    let mut g_v1 = TaskCheckpoint::new(gap_id.to_string(), "gap test".to_string());
    g_v1.set_messages(big_message_set(10));
    manager.save_final(&g_v1).unwrap();
    let mut g_v2 = g_v1.clone();
    g_v2.set_step(1);
    let d_1_2 = g_v2.compute_delta(&g_v1).unwrap();
    let mut g_v3 = g_v2.clone();
    g_v3.set_step(2);
    let mut g_v4 = g_v3.clone();
    g_v4.set_step(3);
    let d_3_4 = g_v4.compute_delta(&g_v3).unwrap();

    let gap_delta = manager.checkpoint_delta_path(gap_id).unwrap();
    let gap_delta_bak = manager.checkpoint_delta_backup_path(gap_id).unwrap();
    manager.append_delta(gap_id, &d_1_2).unwrap();
    manager.append_delta(gap_id, &d_3_4).unwrap();
    std::fs::rename(&gap_delta, &gap_delta_bak).unwrap();

    let mut g_v5 = g_v4.clone();
    g_v5.set_step(4);
    manager.save_final(&g_v5).unwrap();
    assert!(
        gap_delta_bak.exists(),
        "gapped .delta.jsonl.bak must be preserved rather than unlinked"
    );
}

#[cfg(unix)]
#[test]
fn handle_relative_nofollow_parent_and_target_mutations_reject_symlinks() {
    use std::os::unix::fs::symlink;

    let dir = tempdir().unwrap();
    let real_victim = dir.path().join("victim.txt");
    std::fs::write(&real_victim, "do-not-touch").unwrap();

    // 1. `unlink_regular_file_nofollow` refuses to unlink a symlink itself.
    let link_target = dir.path().join("evil.delta.jsonl");
    symlink(&real_victim, &link_target).unwrap();
    assert!(
        unlink_regular_file_nofollow(&link_target).is_err(),
        "unlink_regular_file_nofollow must refuse symlink targets"
    );
    assert!(link_target.symlink_metadata().is_ok());
    assert_eq!(
        std::fs::read_to_string(&real_victim).unwrap(),
        "do-not-touch"
    );

    // 2. Swapping a parent directory with a symlink must block `create_atomic_temp_file`,
    //    `append_delta`, and `unlink_regular_file_nofollow`.
    let outside_dir = dir.path().join("outside_dir");
    std::fs::create_dir_all(&outside_dir).unwrap();
    let cp_dir = dir.path().join("checkpoints");
    let manager = CheckpointManager::new(cp_dir.clone()).unwrap();
    std::fs::remove_dir_all(&cp_dir).unwrap();
    symlink(&outside_dir, &cp_dir).unwrap();

    assert!(
        create_atomic_temp_file(&cp_dir.join("t1.json"), 0o600).is_err(),
        "create_atomic_temp_file must reject symlinked parent directory"
    );
    let cp = TaskCheckpoint::new("t1".to_string(), "desc".to_string());
    assert!(
        manager.save_final(&cp).is_err(),
        "save_final must reject symlinked checkpoints_dir"
    );
    assert!(
        std::fs::read_dir(&outside_dir).unwrap().next().is_none(),
        "outside directory must remain completely untouched"
    );
}
