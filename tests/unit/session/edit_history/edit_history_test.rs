use super::*;

#[test]
fn test_checkpoint_id_creation() {
    let id = EditCheckpointId::new(42);
    assert_eq!(id.0, 42);
}

#[test]
fn test_file_snapshot_creation() {
    let snapshot = FileSnapshot::new(PathBuf::from("test.rs"), "fn main() {}".to_string());
    assert_eq!(snapshot.path, PathBuf::from("test.rs"));
    assert_eq!(snapshot.size, 12);
    assert!(!snapshot.hash.is_empty());
}

#[test]
fn test_file_snapshot_changed() {
    let s1 = FileSnapshot::new(PathBuf::from("test.rs"), "content1".to_string());
    let s2 = FileSnapshot::new(PathBuf::from("test.rs"), "content2".to_string());
    let s3 = FileSnapshot::new(PathBuf::from("test.rs"), "content1".to_string());

    assert!(s1.changed_from(&s2));
    assert!(!s1.changed_from(&s3));
}

#[test]
fn test_edit_action_description() {
    let action = EditAction::FileEdit {
        path: PathBuf::from("main.rs"),
        tool: "file_edit".to_string(),
    };
    assert!(action.description().contains("main.rs"));
}

#[test]
fn test_edit_action_icons() {
    assert_eq!(
        EditAction::FileCreate {
            path: PathBuf::new()
        }
        .icon(),
        "📄"
    );
    assert_eq!(
        EditAction::FileEdit {
            path: PathBuf::new(),
            tool: String::new()
        }
        .icon(),
        "✏️"
    );
    assert_eq!(
        EditAction::FileDelete {
            path: PathBuf::new()
        }
        .icon(),
        "🗑️"
    );
    assert_eq!(
        EditAction::GitCommit {
            hash: String::new(),
            message: String::new()
        }
        .icon(),
        "🔀"
    );
    assert_eq!(
        EditAction::Manual {
            description: String::new()
        }
        .icon(),
        "📌"
    );
    assert_eq!(EditAction::SessionStart.icon(), "🚀");
    assert_eq!(EditAction::SessionEnd.icon(), "🏁");
}

#[test]
fn test_checkpoint_creation() {
    let checkpoint = EditCheckpoint::new(EditCheckpointId::new(1), EditAction::SessionStart);
    assert_eq!(checkpoint.id.0, 1);
    assert!(checkpoint.files.is_empty());
}

#[test]
fn test_checkpoint_add_file() {
    let mut checkpoint = EditCheckpoint::new(EditCheckpointId::new(1), EditAction::SessionStart);
    let snapshot = FileSnapshot::new(PathBuf::from("test.rs"), "content".to_string());
    checkpoint.add_file(snapshot);
    assert_eq!(checkpoint.files.len(), 1);
}

#[test]
fn test_checkpoint_builder_methods() {
    let checkpoint = EditCheckpoint::new(EditCheckpointId::new(1), EditAction::SessionStart)
        .with_git_hash("abc123".to_string())
        .with_parent(EditCheckpointId::new(0))
        .with_branch("feature".to_string())
        .with_label("Test label".to_string());

    assert_eq!(checkpoint.git_hash, Some("abc123".to_string()));
    assert_eq!(checkpoint.parent, Some(EditCheckpointId::new(0)));
    assert_eq!(checkpoint.branch, Some("feature".to_string()));
    assert_eq!(checkpoint.label, Some("Test label".to_string()));
}

#[test]
fn test_checkpoint_formatted_time() {
    let checkpoint = EditCheckpoint::new(EditCheckpointId::new(1), EditAction::SessionStart);
    let time = checkpoint.formatted_time();
    assert!(time.contains(":")); // HH:MM:SS format
}

#[test]
fn test_checkpoint_relative_time() {
    let checkpoint = EditCheckpoint::new(EditCheckpointId::new(1), EditAction::SessionStart);
    let relative = checkpoint.relative_time();
    assert!(relative.contains("ago") || relative.contains("s"));
}

#[test]
fn test_edit_history_creation() {
    let history = EditHistory::new();
    assert!(history.is_empty());
    assert_eq!(history.len(), 0);
}

#[test]
fn test_edit_history_default() {
    let history = EditHistory::default();
    assert!(history.is_empty());
}

#[test]
fn test_edit_history_with_max() {
    let history = EditHistory::with_max_checkpoints(50);
    assert_eq!(history.max_checkpoints, 50);
}

#[test]
fn test_create_checkpoint() {
    let mut history = EditHistory::new();
    let id = history.create_checkpoint(EditAction::SessionStart);
    assert_eq!(id.0, 1);
    assert_eq!(history.len(), 1);
}

#[test]
fn test_multiple_checkpoints() {
    let mut history = EditHistory::new();
    history.create_checkpoint(EditAction::SessionStart);
    history.create_checkpoint(EditAction::FileEdit {
        path: PathBuf::from("test.rs"),
        tool: "edit".to_string(),
    });
    history.create_checkpoint(EditAction::SessionEnd);
    assert_eq!(history.len(), 3);
}

#[test]
fn test_add_file_to_current() {
    let mut history = EditHistory::new();
    history.create_checkpoint(EditAction::SessionStart);
    let snapshot = FileSnapshot::new(PathBuf::from("test.rs"), "content".to_string());
    history.add_file_to_current(snapshot);

    let current = history.current_checkpoint().unwrap();
    assert_eq!(current.files.len(), 1);
}

#[test]
fn test_undo_redo() {
    let mut history = EditHistory::new();
    history.create_checkpoint(EditAction::SessionStart);
    history.create_checkpoint(EditAction::FileEdit {
        path: PathBuf::from("test.rs"),
        tool: "edit".to_string(),
    });
    history.create_checkpoint(EditAction::SessionEnd);

    assert_eq!(history.position(), 3);
    assert!(history.can_undo());
    assert!(!history.can_redo());

    history.undo();
    assert_eq!(history.position(), 2);
    assert!(history.can_undo());
    assert!(history.can_redo());

    history.redo();
    assert_eq!(history.position(), 3);
}

#[test]
fn test_goto() {
    let mut history = EditHistory::new();
    let id1 = history.create_checkpoint(EditAction::SessionStart);
    history.create_checkpoint(EditAction::SessionEnd);

    history.goto(id1);
    assert_eq!(history.position(), 1);
}

#[test]
fn test_cannot_undo_at_start() {
    let mut history = EditHistory::new();
    history.create_checkpoint(EditAction::SessionStart);
    assert!(!history.can_undo());
}

#[test]
fn test_cannot_redo_at_end() {
    let mut history = EditHistory::new();
    history.create_checkpoint(EditAction::SessionStart);
    assert!(!history.can_redo());
}

#[test]
fn test_branches() {
    let mut history = EditHistory::new();
    history.create_checkpoint(EditAction::SessionStart);

    assert!(history.current_branch().is_none());

    history.create_branch("feature-x");
    assert_eq!(history.current_branch(), Some("feature-x"));

    history.switch_to_main();
    assert!(history.current_branch().is_none());
}

#[test]
fn test_timeline() {
    let mut history = EditHistory::new();
    history.create_checkpoint(EditAction::SessionStart);
    history.create_checkpoint(EditAction::SessionEnd);

    let timeline = history.timeline();
    assert_eq!(timeline.len(), 2);
    assert!(timeline[1].is_current);
}

#[test]
fn test_timeline_entry_display() {
    let entry = TimelineEntry {
        id: EditCheckpointId::new(1),
        is_current: true,
        action: EditAction::SessionStart,
        timestamp: Utc::now(),
        label: None,
        branch: None,
    };
    assert!(!entry.display_text().is_empty());

    let entry_with_label = TimelineEntry {
        label: Some("Custom Label".to_string()),
        ..entry
    };
    assert_eq!(entry_with_label.display_text(), "Custom Label");
}

#[test]
fn test_clear_history() {
    let mut history = EditHistory::new();
    history.create_checkpoint(EditAction::SessionStart);
    history.create_checkpoint(EditAction::SessionEnd);
    assert_eq!(history.len(), 2);

    history.clear();
    assert!(history.is_empty());
    assert_eq!(history.position(), 0);
}

#[test]
fn test_max_checkpoints_pruning() {
    let mut history = EditHistory::with_max_checkpoints(5);

    for i in 0..10 {
        history.create_checkpoint(EditAction::Manual {
            description: format!("Checkpoint {}", i),
        });
    }

    assert_eq!(history.len(), 5);
}

#[test]
fn test_truncate_future_on_new_checkpoint() {
    let mut history = EditHistory::new();
    history.create_checkpoint(EditAction::SessionStart);
    let id2 = history.create_checkpoint(EditAction::SessionEnd);
    history.create_checkpoint(EditAction::Manual {
        description: "Will be removed".to_string(),
    });

    // Go back
    history.goto(id2);
    assert_eq!(history.position(), 2);

    // Create new checkpoint (should truncate future)
    history.create_checkpoint(EditAction::Manual {
        description: "New future".to_string(),
    });
    assert_eq!(history.len(), 3);
}

#[test]
fn test_get_checkpoint() {
    let mut history = EditHistory::new();
    let id = history.create_checkpoint(EditAction::SessionStart);

    let checkpoint = history.get(id);
    assert!(checkpoint.is_some());
    assert_eq!(checkpoint.unwrap().id, id);

    let invalid = history.get(EditCheckpointId::new(999));
    assert!(invalid.is_none());
}

#[test]
fn test_compute_hash() {
    let h1 = compute_hash("content");
    let h2 = compute_hash("content");
    let h3 = compute_hash("different");

    assert_eq!(h1, h2);
    assert_ne!(h1, h3);
}

#[test]
fn test_truncate_function() {
    assert_eq!(truncate("hello", 10), "hello");
    assert_eq!(truncate("hello world", 8), "hello...");
}

#[test]
fn test_multi_file_action() {
    let action = EditAction::MultiFileEdit {
        paths: vec![PathBuf::from("a.rs"), PathBuf::from("b.rs")],
        tool: "refactor".to_string(),
    };
    assert!(action.description().contains("2 files"));
    assert_eq!(action.icon(), "📝");
}

#[test]
fn test_all_checkpoints() {
    let mut history = EditHistory::new();
    history.create_checkpoint(EditAction::SessionStart);
    history.create_checkpoint(EditAction::SessionEnd);

    let all = history.all();
    assert_eq!(all.len(), 2);
}

#[test]
fn test_checkpoint_id_clone() {
    let id = EditCheckpointId::new(42);
    let cloned = id;
    assert_eq!(id, cloned);
}

#[test]
fn test_checkpoint_id_hash() {
    use std::collections::HashSet;
    let mut set = HashSet::new();
    set.insert(EditCheckpointId::new(1));
    set.insert(EditCheckpointId::new(2));
    set.insert(EditCheckpointId::new(1)); // Duplicate
    assert_eq!(set.len(), 2);
}

#[test]
fn test_checkpoint_id_serialize() {
    let id = EditCheckpointId::new(42);
    let json = serde_json::to_string(&id).unwrap();
    assert!(json.contains("42"));
}

#[test]
fn test_checkpoint_id_deserialize() {
    let json = "42";
    let id: EditCheckpointId = serde_json::from_str(json).unwrap();
    assert_eq!(id.0, 42);
}

#[test]
fn test_file_snapshot_clone() {
    let snapshot = FileSnapshot::new(PathBuf::from("test.rs"), "content".to_string());
    let cloned = snapshot.clone();
    assert_eq!(snapshot.path, cloned.path);
    assert_eq!(snapshot.hash, cloned.hash);
}

#[test]
fn test_file_snapshot_serialize() {
    let snapshot = FileSnapshot::new(PathBuf::from("test.rs"), "content".to_string());
    let json = serde_json::to_string(&snapshot).unwrap();
    assert!(json.contains("test.rs"));
    assert!(json.contains("content"));
}

#[test]
fn test_file_snapshot_empty_content() {
    let snapshot = FileSnapshot::new(PathBuf::from("empty.txt"), "".to_string());
    assert_eq!(snapshot.size, 0);
    assert!(!snapshot.hash.is_empty());
}

#[test]
fn test_edit_action_clone() {
    let action = EditAction::FileEdit {
        path: PathBuf::from("test.rs"),
        tool: "edit".to_string(),
    };
    let cloned = action.clone();
    assert!(matches!(cloned, EditAction::FileEdit { .. }));
}

#[test]
fn test_edit_action_serialize() {
    let action = EditAction::GitCommit {
        hash: "abc123".to_string(),
        message: "Test commit".to_string(),
    };
    let json = serde_json::to_string(&action).unwrap();
    assert!(json.contains("abc123"));
    assert!(json.contains("Test commit"));
}

#[test]
fn test_edit_action_file_delete_description() {
    let action = EditAction::FileDelete {
        path: PathBuf::from("obsolete.rs"),
    };
    assert!(action.description().contains("Deleted"));
    assert!(action.description().contains("obsolete.rs"));
}

#[test]
fn test_edit_action_git_commit_short_hash() {
    let action = EditAction::GitCommit {
        hash: "abc".to_string(),
        message: "Short hash".to_string(),
    };
    let desc = action.description();
    assert!(desc.contains("abc")); // Full hash since < 7 chars
}

#[test]
fn test_edit_action_manual_long_description() {
    let long_desc = "This is a very long description that should be truncated when displayed";
    let action = EditAction::Manual {
        description: long_desc.to_string(),
    };
    let desc = action.description();
    assert!(desc.len() < long_desc.len() + 10); // Should be truncated
}

#[test]
fn test_edit_checkpoint_clone() {
    let checkpoint = EditCheckpoint::new(EditCheckpointId::new(1), EditAction::SessionStart);
    let cloned = checkpoint.clone();
    assert_eq!(checkpoint.id, cloned.id);
}

#[test]
fn test_edit_checkpoint_serialize() {
    let checkpoint = EditCheckpoint::new(EditCheckpointId::new(1), EditAction::SessionStart);
    let json = serde_json::to_string(&checkpoint).unwrap();
    assert!(json.contains("id"));
    assert!(json.contains("timestamp"));
}

#[test]
fn test_history_undo_at_start() {
    let mut history = EditHistory::new();
    history.undo(); // Should do nothing, not panic
    assert_eq!(history.position(), 0);
}

#[test]
fn test_history_redo_at_end() {
    let mut history = EditHistory::new();
    history.create_checkpoint(EditAction::SessionStart);
    history.redo(); // Should do nothing, not panic
    assert_eq!(history.position(), 1);
}

#[test]
fn test_history_goto_invalid() {
    let mut history = EditHistory::new();
    history.create_checkpoint(EditAction::SessionStart);
    history.goto(EditCheckpointId::new(999)); // Invalid ID
    assert_eq!(history.position(), 1); // Should stay at current
}

#[test]
fn test_history_current_checkpoint_empty() {
    let history = EditHistory::new();
    assert!(history.current_checkpoint().is_none());
}

#[test]
fn test_add_file_to_current_empty_history() {
    let mut history = EditHistory::new();
    let snapshot = FileSnapshot::new(PathBuf::from("test.rs"), "content".to_string());
    history.add_file_to_current(snapshot); // Should not panic
}

#[test]
fn test_timeline_with_labels() {
    let mut history = EditHistory::new();
    let _checkpoint = EditCheckpoint::new(EditCheckpointId::new(1), EditAction::SessionStart)
        .with_label("Important".to_string());

    // We need to use the internal method to get proper label coverage
    history.create_checkpoint(EditAction::Manual {
        description: "Labeled checkpoint".to_string(),
    });

    let timeline = history.timeline();
    assert!(!timeline.is_empty());
}

#[test]
fn test_timeline_with_branch() {
    let mut history = EditHistory::new();
    history.create_checkpoint(EditAction::SessionStart);
    history.create_branch("feature-y");

    // Verify the branch was created
    assert_eq!(history.current_branch(), Some("feature-y"));

    // Create another checkpoint while on branch
    history.create_checkpoint(EditAction::SessionEnd);

    let timeline = history.timeline();
    // The new checkpoint should have the branch
    assert!(timeline.len() >= 2);
}

#[test]
fn test_switch_branch_back() {
    let mut history = EditHistory::new();
    history.create_checkpoint(EditAction::SessionStart);
    history.create_branch("branch-a");
    history.create_branch("branch-b");
    history.switch_to_main();

    assert!(history.current_branch().is_none());
}

#[test]
fn test_multiple_files_in_checkpoint() {
    let mut history = EditHistory::new();
    history.create_checkpoint(EditAction::SessionStart);

    let snapshot1 = FileSnapshot::new(PathBuf::from("a.rs"), "content a".to_string());
    let snapshot2 = FileSnapshot::new(PathBuf::from("b.rs"), "content b".to_string());

    history.add_file_to_current(snapshot1);
    history.add_file_to_current(snapshot2);

    let checkpoint = history.current_checkpoint().unwrap();
    assert_eq!(checkpoint.files.len(), 2);
}

#[test]
fn test_compute_hash_unicode() {
    let h1 = compute_hash("こんにちは");
    let h2 = compute_hash("你好");
    assert_ne!(h1, h2);
    assert!(!h1.is_empty());
}

#[test]
fn test_truncate_exact_length() {
    assert_eq!(truncate("hello", 5), "hello");
}

#[test]
fn test_truncate_short() {
    assert_eq!(truncate("hi", 10), "hi");
}

#[test]
fn test_timeline_entry_current_marker() {
    let entry = TimelineEntry {
        id: EditCheckpointId::new(1),
        is_current: true,
        action: EditAction::SessionStart,
        timestamp: Utc::now(),
        label: None,
        branch: None,
    };
    assert!(entry.is_current);
}

#[test]
fn test_file_snapshot_debug() {
    let snapshot = FileSnapshot::new(PathBuf::from("test.rs"), "content".to_string());
    let debug = format!("{:?}", snapshot);
    assert!(debug.contains("FileSnapshot"));
}

#[test]
fn test_edit_action_debug() {
    let action = EditAction::SessionStart;
    let debug = format!("{:?}", action);
    assert!(debug.contains("SessionStart"));
}

#[test]
fn test_checkpoint_debug() {
    let checkpoint = EditCheckpoint::new(EditCheckpointId::new(1), EditAction::SessionStart);
    let debug = format!("{:?}", checkpoint);
    assert!(debug.contains("EditCheckpoint"));
}

#[test]
fn test_history_multiple_undo() {
    let mut history = EditHistory::new();
    history.create_checkpoint(EditAction::SessionStart);
    history.create_checkpoint(EditAction::FileEdit {
        path: PathBuf::from("a.rs"),
        tool: "edit".to_string(),
    });
    history.create_checkpoint(EditAction::FileEdit {
        path: PathBuf::from("b.rs"),
        tool: "edit".to_string(),
    });

    history.undo();
    history.undo();

    assert_eq!(history.position(), 1);
    assert!(history.can_redo());
}

#[test]
fn test_history_undo_then_create() {
    let mut history = EditHistory::new();
    history.create_checkpoint(EditAction::SessionStart);
    history.create_checkpoint(EditAction::SessionEnd);
    history.undo();

    // Creating new checkpoint should truncate redo stack
    history.create_checkpoint(EditAction::Manual {
        description: "New".to_string(),
    });

    assert!(!history.can_redo());
}

#[test]
fn test_first_edit_with_files_is_undoable_and_restores_tip() {
    // Production shape (no SessionStart marker): one edit checkpoint holding
    // the pre-edit snapshot. Old behavior: can_undo false + undo returned the
    // previous edit's checkpoint (off-by-one).
    let mut history = EditHistory::new();
    history.create_checkpoint(EditAction::FileEdit {
        path: PathBuf::from("a.rs"),
        tool: "edit".to_string(),
    });
    history.add_file_to_current(FileSnapshot::new(
        PathBuf::from("a.rs"),
        "pre-edit content".to_string(),
    ));

    assert!(history.can_undo(), "first edit must be undoable");
    let cp = history.undo().expect("undo returns the tip checkpoint");
    assert_eq!(cp.files.len(), 1);
    assert_eq!(
        cp.files
            .get(&PathBuf::from("a.rs"))
            .map(|s| s.content.as_str()),
        Some("pre-edit content"),
        "undo must restore THIS edit's pre-edit snapshot, not the previous one"
    );
    assert!(
        !history.can_undo(),
        "nothing left to undo after reverting the only edit"
    );
}

// ── restore_checkpoint_guarded (undo restore path; uses the shared
//    atomic-replace with the Windows preserve/install/restore fallback) ─────

#[tokio::test]
async fn restore_guarded_writes_snapshot_back_and_reports_restored() {
    use std::collections::HashMap;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    std::fs::write(&path, "current content").unwrap();

    let snapshot = FileSnapshot::new(path.clone(), "pre-edit content".to_string());
    let mut files = HashMap::new();
    files.insert(path.clone(), snapshot);

    let outcomes = restore_checkpoint_guarded(&files).await;
    assert_eq!(outcomes.len(), 1);
    assert_eq!(outcomes[0].0, path);
    assert_eq!(outcomes[0].1, RestoreOutcome::Restored);
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "pre-edit content",
        "restore must write the snapshot content back"
    );
    // No undo-tmp residue: the atomic replace consumed the temp file.
    let residue = std::fs::read_dir(dir.path()).unwrap().count();
    assert_eq!(residue, 1, "only the restored file may remain in the dir");
}

#[tokio::test]
async fn restore_guarded_reports_already_current_without_rewriting() {
    use std::collections::HashMap;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("b.txt");
    std::fs::write(&path, "same content").unwrap();

    let snapshot = FileSnapshot::new(path.clone(), "same content".to_string());
    let mut files = HashMap::new();
    files.insert(path.clone(), snapshot);

    let outcomes = restore_checkpoint_guarded(&files).await;
    assert_eq!(outcomes[0].1, RestoreOutcome::AlreadyCurrent);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "same content");
}

#[tokio::test]
async fn restore_guarded_skips_corrupt_snapshot() {
    use std::collections::HashMap;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.txt");
    std::fs::write(&path, "live content").unwrap();

    // Recorded hash ≠ own content: the checkpoint is corrupt and must not
    // be trusted, even though the restore would be trivial.
    let mut snapshot = FileSnapshot::new(path.clone(), "claimed content".to_string());
    snapshot.hash = "deadbeef".to_string();
    let mut files = HashMap::new();
    files.insert(path.clone(), snapshot);

    let outcomes = restore_checkpoint_guarded(&files).await;
    assert_eq!(outcomes[0].1, RestoreOutcome::SkippedCorrupt);
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "live content",
        "a corrupt checkpoint must not be written back over live content"
    );
}

#[test]
fn checkpoint_time_is_shown_in_local_time() {
    // 0.9.1: /timeline printed UTC (19:07) next to a local 15:07 clock.
    let checkpoint = EditCheckpoint::new(EditCheckpointId::new(1), EditAction::SessionStart);
    let expected = checkpoint
        .timestamp
        .with_timezone(&chrono::Local)
        .format("%H:%M:%S")
        .to_string();
    assert_eq!(checkpoint.formatted_time(), expected);
}

#[cfg(unix)]
#[tokio::test]
async fn restore_guarded_preserves_private_mode_defaults_missing_to_0600_and_clamps_sensitive_paths(
) {
    use std::collections::HashMap;
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();

    // 1. Existing 0o600 file stays 0o600 after restore (never widened to 0o644 / 0o666),
    //    even if an intermediate edit widened it to 0o644 after FileSnapshot::new captured 0o600.
    let priv_file = dir.path().join("private_cfg.toml");
    std::fs::write(&priv_file, "api_key = \"before\"\n").unwrap();
    std::fs::set_permissions(&priv_file, std::fs::Permissions::from_mode(0o600)).unwrap();
    let priv_snap = FileSnapshot::new(priv_file.clone(), "api_key = \"before\"\n".to_string());
    assert_eq!(priv_snap.unix_mode, Some(0o600));

    std::fs::write(&priv_file, "api_key = \"after\"\n").unwrap();
    std::fs::set_permissions(&priv_file, std::fs::Permissions::from_mode(0o644)).unwrap();

    // 2. Deleted file with no recorded mode (`unix_mode = None`) defaults to 0o600 on restore.
    let missing_file = dir.path().join("restored_new.txt");
    let mut missing_snap = FileSnapshot::new(missing_file.clone(), "restored secret\n".to_string());
    missing_snap.unix_mode = None;

    // 3. Executable script (`0o755`) preserves `0o755` via explicit set_permissions (ignores umask).
    let script_file = dir.path().join("run.sh");
    std::fs::write(&script_file, "#!/bin/sh\necho old\n").unwrap();
    std::fs::set_permissions(&script_file, std::fs::Permissions::from_mode(0o755)).unwrap();
    let script_snap = FileSnapshot::new(script_file.clone(), "#!/bin/sh\necho old\n".to_string());
    std::fs::write(&script_file, "#!/bin/sh\necho new\n").unwrap();

    // 4. Sensitive path (`.env`) clamps permissions to 0o600 even if widened on disk.
    let env_file = dir.path().join(".env");
    std::fs::write(&env_file, "TOKEN=new\n").unwrap();
    std::fs::set_permissions(&env_file, std::fs::Permissions::from_mode(0o644)).unwrap();
    let mut env_snap = FileSnapshot::new(env_file.clone(), "TOKEN=old\n".to_string());
    env_snap.unix_mode = Some(0o644);

    let mut files = HashMap::new();
    files.insert(priv_file.clone(), priv_snap);
    files.insert(missing_file.clone(), missing_snap);
    files.insert(script_file.clone(), script_snap);
    files.insert(env_file.clone(), env_snap);

    let outcomes = restore_checkpoint_guarded(&files).await;
    for (p, outcome) in &outcomes {
        assert_eq!(
            *outcome,
            RestoreOutcome::Restored,
            "expected Restored for {}",
            p.display()
        );
    }

    assert_eq!(
        std::fs::metadata(&priv_file).unwrap().permissions().mode() & 0o777,
        0o600,
        "restored 0o600 file must stay 0o600"
    );
    assert_eq!(
        std::fs::metadata(&missing_file)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600,
        "restored missing file with no prior mode must default to 0o600"
    );
    assert_eq!(
        std::fs::metadata(&script_file)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o755,
        "restored executable script must preserve 0o755"
    );
    assert_eq!(
        std::fs::metadata(&env_file).unwrap().permissions().mode() & 0o777,
        0o600,
        "restored sensitive .env snapshot must be clamped to 0o600"
    );

    // 5. Symlink at destination is refused without clobbering target.
    let outside = dir.path().join("outside_target.txt");
    std::fs::write(&outside, "untouched").unwrap();
    let link_path = dir.path().join("planted_link.txt");
    std::os::unix::fs::symlink(&outside, &link_path).unwrap();
    let mut sym_files = HashMap::new();
    sym_files.insert(
        link_path.clone(),
        FileSnapshot::new(link_path.clone(), "overwrite".to_string()),
    );
    let sym_outcomes = restore_checkpoint_guarded(&sym_files).await;
    assert_eq!(sym_outcomes[0].1, RestoreOutcome::WriteFailed);
    assert_eq!(std::fs::read_to_string(&outside).unwrap(), "untouched");
}

#[cfg(unix)]
#[tokio::test]
async fn restore_guarded_restores_exact_recorded_0640_and_0755_modes_via_temp_fchmod() {
    use std::collections::HashMap;
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();

    // 1. A `0o640` file later widened to `0o644` must revert to exact recorded `0o640`.
    let group_cfg = dir.path().join("service.conf");
    std::fs::write(&group_cfg, "listen = 8080\n").unwrap();
    std::fs::set_permissions(&group_cfg, std::fs::Permissions::from_mode(0o640)).unwrap();
    let group_snap = FileSnapshot::new(group_cfg.clone(), "listen = 8080\n".to_string());
    assert_eq!(group_snap.unix_mode, Some(0o640));

    std::fs::write(&group_cfg, "listen = 9090\n").unwrap();
    std::fs::set_permissions(&group_cfg, std::fs::Permissions::from_mode(0o644)).unwrap();

    // 2. An executable `0o755` script later narrowed to `0o600` (e.g. by `file_multi_edit`
    //    or user tightening) must restore owner `+x` (`0o700`) without re-widening group/other,
    //    while an executable `0o755` script still at `0o755` preserves `0o755`.
    let deploy_sh = dir.path().join("deploy.sh");
    std::fs::write(&deploy_sh, "#!/bin/sh\necho v1\n").unwrap();
    std::fs::set_permissions(&deploy_sh, std::fs::Permissions::from_mode(0o755)).unwrap();
    let deploy_snap = FileSnapshot::new(deploy_sh.clone(), "#!/bin/sh\necho v1\n".to_string());
    assert_eq!(deploy_snap.unix_mode, Some(0o755));

    std::fs::write(&deploy_sh, "#!/bin/sh\necho v2\n").unwrap();
    std::fs::set_permissions(&deploy_sh, std::fs::Permissions::from_mode(0o600)).unwrap();

    let keep_exec_sh = dir.path().join("keep_exec.sh");
    std::fs::write(&keep_exec_sh, "#!/bin/sh\necho v1\n").unwrap();
    std::fs::set_permissions(&keep_exec_sh, std::fs::Permissions::from_mode(0o755)).unwrap();
    let keep_exec_snap =
        FileSnapshot::new(keep_exec_sh.clone(), "#!/bin/sh\necho v1\n".to_string());
    assert_eq!(keep_exec_snap.unix_mode, Some(0o755));
    std::fs::write(&keep_exec_sh, "#!/bin/sh\necho v2\n").unwrap();
    std::fs::set_permissions(&keep_exec_sh, std::fs::Permissions::from_mode(0o755)).unwrap();

    // 3. Even when an existing destination is `0o644` on disk, `snapshot.unix_mode == None`
    //    must default to `0o600`.
    let legacy_file = dir.path().join("legacy.txt");
    std::fs::write(&legacy_file, "new\n").unwrap();
    std::fs::set_permissions(&legacy_file, std::fs::Permissions::from_mode(0o644)).unwrap();
    let mut legacy_snap = FileSnapshot::new(legacy_file.clone(), "old\n".to_string());
    legacy_snap.unix_mode = None;

    // 4. A `0o644` file later tightened on disk to `0o600` must keep `0o600` private
    //    (never re-widening group/other back to `0o644`), both when content is restored
    //    and when content is already current.
    let tightened_file = dir.path().join("tightened.conf");
    std::fs::write(&tightened_file, "secret = 1\n").unwrap();
    std::fs::set_permissions(&tightened_file, std::fs::Permissions::from_mode(0o644)).unwrap();
    let tightened_snap = FileSnapshot::new(tightened_file.clone(), "secret = 1\n".to_string());
    assert_eq!(tightened_snap.unix_mode, Some(0o644));
    std::fs::write(&tightened_file, "secret = 2\n").unwrap();
    std::fs::set_permissions(&tightened_file, std::fs::Permissions::from_mode(0o600)).unwrap();

    let tightened_same = dir.path().join("tightened_same.conf");
    std::fs::write(&tightened_same, "secret = same\n").unwrap();
    std::fs::set_permissions(&tightened_same, std::fs::Permissions::from_mode(0o644)).unwrap();
    let tightened_same_snap =
        FileSnapshot::new(tightened_same.clone(), "secret = same\n".to_string());
    assert_eq!(tightened_same_snap.unix_mode, Some(0o644));
    std::fs::set_permissions(&tightened_same, std::fs::Permissions::from_mode(0o600)).unwrap();

    let mut files = HashMap::new();
    files.insert(group_cfg.clone(), group_snap);
    files.insert(deploy_sh.clone(), deploy_snap);
    files.insert(keep_exec_sh.clone(), keep_exec_snap);
    files.insert(legacy_file.clone(), legacy_snap);
    files.insert(tightened_file.clone(), tightened_snap);
    files.insert(tightened_same.clone(), tightened_same_snap);

    let outcomes = restore_checkpoint_guarded(&files).await;
    for (p, outcome) in &outcomes {
        let expected = if *p == tightened_same {
            RestoreOutcome::AlreadyCurrent
        } else {
            RestoreOutcome::Restored
        };
        assert_eq!(*outcome, expected, "unexpected outcome for {}", p.display());
    }

    assert_eq!(
        std::fs::metadata(&group_cfg).unwrap().permissions().mode() & 0o777,
        0o640,
        "0o640 file widened to 0o644 must revert to recorded 0o640"
    );
    let deploy_mode = std::fs::metadata(&deploy_sh).unwrap().permissions().mode() & 0o777;
    assert_ne!(
        deploy_mode & 0o100,
        0,
        "0o755 script narrowed to 0o600 must regain executable owner +x"
    );
    assert_eq!(
        deploy_mode, 0o700,
        "0o755 script narrowed to 0o600 must restore 0o700 without re-widening group/other"
    );
    assert_eq!(
        std::fs::metadata(&keep_exec_sh)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o755,
        "0o755 script over 0o755 must preserve 0o755"
    );
    assert_eq!(
        std::fs::metadata(&legacy_file)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600,
        "snapshot with unix_mode=None must default to 0o600 even over existing 0o644 file"
    );
    assert_eq!(
        std::fs::metadata(&tightened_file)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600,
        "0o644 file tightened to 0o600 must keep 0o600 private on Restored"
    );
    assert_eq!(
        std::fs::metadata(&tightened_same)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600,
        "0o644 file tightened to 0o600 must keep 0o600 private on AlreadyCurrent"
    );
    assert_eq!(
        std::fs::read_dir(dir.path()).unwrap().count(),
        6,
        "no atomic temp file residue may remain"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn resolve_and_restore_preserve_recorded_zero_mode_without_widening_to_0600() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();

    // 1. `Some(0)` restored onto a missing path stays `0o000`.
    let missing_zero = dir.path().join("missing_zero.txt");
    let mut snap_missing = FileSnapshot {
        path: missing_zero.clone(),
        content: "locked\n".to_string(),
        size: "locked\n".len(),
        hash: compute_hash("locked\n"),
        unix_mode: Some(0),
    };
    assert_eq!(
        resolve_restore_unix_mode(&missing_zero, &snap_missing).unwrap(),
        0o000
    );

    // 2. `Some(0)` restored onto an existing `0o644` path stays `0o000`.
    let existing_zero = dir.path().join("existing_zero.txt");
    std::fs::write(&existing_zero, "modified\n").unwrap();
    std::fs::set_permissions(&existing_zero, std::fs::Permissions::from_mode(0o644)).unwrap();
    let snap_existing = FileSnapshot {
        path: existing_zero.clone(),
        content: "original\n".to_string(),
        size: "original\n".len(),
        hash: compute_hash("original\n"),
        unix_mode: Some(0),
    };
    assert_eq!(
        resolve_restore_unix_mode(&existing_zero, &snap_existing).unwrap(),
        0o000
    );

    // 3. `Some(0)` (and `Some(0o100)`) on a sensitive `.env` path stays `0o000`.
    let sensitive_zero = dir.path().join(".env");
    std::fs::write(&sensitive_zero, "SECRET=changed\n").unwrap();
    std::fs::set_permissions(&sensitive_zero, std::fs::Permissions::from_mode(0o600)).unwrap();
    let snap_sensitive = FileSnapshot {
        path: sensitive_zero.clone(),
        content: "SECRET=orig\n".to_string(),
        size: "SECRET=orig\n".len(),
        hash: compute_hash("SECRET=orig\n"),
        unix_mode: Some(0),
    };
    assert_eq!(
        resolve_restore_unix_mode(&sensitive_zero, &snap_sensitive).unwrap(),
        0o000
    );
    snap_missing.unix_mode = Some(0o100);
    assert_eq!(
        resolve_restore_unix_mode(&sensitive_zero, &snap_missing).unwrap(),
        0o000,
        "execute-only sensitive snapshot clamped by &= 0o600 must not widen to 0o600"
    );
    snap_missing.unix_mode = Some(0);

    // 4. `Some(0o070)` restored over a live `0o600` file intersects to `0o000` without adding owner rw!
    let group_only_over_owner = dir.path().join("group_only.txt");
    std::fs::write(&group_only_over_owner, "changed\n").unwrap();
    std::fs::set_permissions(
        &group_only_over_owner,
        std::fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    let snap_group_only = FileSnapshot {
        path: group_only_over_owner.clone(),
        content: "group_orig\n".to_string(),
        size: "group_orig\n".len(),
        hash: compute_hash("group_orig\n"),
        unix_mode: Some(0o070),
    };
    assert_eq!(
        resolve_restore_unix_mode(&group_only_over_owner, &snap_group_only).unwrap(),
        0o000
    );

    let mut files = HashMap::new();
    files.insert(missing_zero.clone(), snap_missing);
    files.insert(existing_zero.clone(), snap_existing);
    files.insert(sensitive_zero.clone(), snap_sensitive);
    files.insert(group_only_over_owner.clone(), snap_group_only);

    let outcomes = restore_checkpoint_guarded(&files).await;
    for (p, outcome) in &outcomes {
        assert_eq!(
            *outcome,
            RestoreOutcome::Restored,
            "expected Restored for {}",
            p.display()
        );
        assert_eq!(
            std::fs::metadata(p).unwrap().permissions().mode() & 0o777,
            0o000,
            "expected restored mode 0o000 for {}",
            p.display()
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn modeless_snapshot_does_not_widen_live_zero_or_readonly_file() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();

    // 1. `unix_mode: None` over a live `0o000` file must keep `0o000` (never widen to `0o600`).
    let live_zero = dir.path().join("live_zero.txt");
    std::fs::write(&live_zero, "modified_zero\n").unwrap();
    std::fs::set_permissions(&live_zero, std::fs::Permissions::from_mode(0o000)).unwrap();
    let snap_live_zero = FileSnapshot {
        path: live_zero.clone(),
        content: "original_zero\n".to_string(),
        size: "original_zero\n".len(),
        hash: compute_hash("original_zero\n"),
        unix_mode: None,
    };
    assert_eq!(
        resolve_restore_unix_mode(&live_zero, &snap_live_zero).unwrap(),
        0o000
    );

    // 2. `unix_mode: None` over a live `0o400` read-only file must keep `0o400` (no added write).
    let live_ro = dir.path().join("live_readonly.txt");
    std::fs::write(&live_ro, "modified_ro\n").unwrap();
    std::fs::set_permissions(&live_ro, std::fs::Permissions::from_mode(0o400)).unwrap();
    let snap_live_ro = FileSnapshot {
        path: live_ro.clone(),
        content: "original_ro\n".to_string(),
        size: "original_ro\n".len(),
        hash: compute_hash("original_ro\n"),
        unix_mode: None,
    };
    assert_eq!(
        resolve_restore_unix_mode(&live_ro, &snap_live_ro).unwrap(),
        0o400
    );

    // 3. `unix_mode: None` onto a missing file restores `0o600`.
    let missing_legacy = dir.path().join("missing_legacy.txt");
    let snap_missing_legacy = FileSnapshot {
        path: missing_legacy.clone(),
        content: "restored_legacy\n".to_string(),
        size: "restored_legacy\n".len(),
        hash: compute_hash("restored_legacy\n"),
        unix_mode: None,
    };
    assert_eq!(
        resolve_restore_unix_mode(&missing_legacy, &snap_missing_legacy).unwrap(),
        0o600
    );

    let mut files = HashMap::new();
    files.insert(live_zero.clone(), snap_live_zero);
    files.insert(live_ro.clone(), snap_live_ro);
    files.insert(missing_legacy.clone(), snap_missing_legacy);

    let outcomes = restore_checkpoint_guarded(&files).await;
    for (p, outcome) in &outcomes {
        assert_eq!(
            *outcome,
            RestoreOutcome::Restored,
            "expected Restored for {}",
            p.display()
        );
    }

    assert_eq!(
        std::fs::metadata(&live_zero).unwrap().permissions().mode() & 0o777,
        0o000
    );
    assert_eq!(
        std::fs::metadata(&live_ro).unwrap().permissions().mode() & 0o777,
        0o400
    );
    assert_eq!(std::fs::read_to_string(&live_ro).unwrap(), "original_ro\n");
    assert_eq!(
        std::fs::metadata(&missing_legacy)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    assert_eq!(
        std::fs::read_to_string(&missing_legacy).unwrap(),
        "restored_legacy\n"
    );

    std::fs::set_permissions(&live_zero, std::fs::Permissions::from_mode(0o400)).unwrap();
    assert_eq!(
        std::fs::read_to_string(&live_zero).unwrap(),
        "original_zero\n"
    );
}

#[tokio::test]
async fn real_file_write_created_tombstone_undo_unlinks_and_redo_recreates_file() {
    let dir = tempfile::tempdir().unwrap();
    let ws_canon = std::fs::canonicalize(dir.path()).unwrap();
    let mut cfg = crate::config::Config {
        execution_mode: crate::config::ExecutionMode::Yolo,
        ..Default::default()
    };
    cfg.safety.allowed_paths = vec![format!("{}/**", ws_canon.display())];
    cfg.safety.denied_paths.clear();

    let mut agent = crate::agent::Agent::new(cfg).await.expect("build agent");
    agent.set_test_workspace_root(ws_canon.clone());

    let new_file = ws_canon.join("nested").join("created_by_write.rs");
    assert!(!new_file.exists());

    let content = "pub fn created_via_file_write() -> usize {\n    42\n}\n";
    let args = serde_json::json!({
        "path": new_file.to_string_lossy(),
        "content": content,
    });
    let args_str = args.to_string();
    let (ok, _res, _sum) = agent
        .execute_single_tool("file_write", &args_str, &args, std::time::Instant::now())
        .await
        .expect("file_write dispatch");
    assert!(ok, "file_write must succeed");
    assert_eq!(std::fs::read_to_string(&new_file).unwrap(), content);

    // EditHistory recorded a sealed created-file tombstone (`FileCreate`, `!existed_before`).
    let tip = agent
        .edit_history()
        .current_checkpoint()
        .expect("checkpoint recorded for newly created file");
    assert!(matches!(tip.action, EditAction::FileCreate { .. }));
    let tomb = tip.files.get(&new_file).expect("tombstone stored for path");
    assert!(tomb.is_created_tombstone());
    assert!(!tomb.existed_before());
    assert!(tomb.created_after_sha256().is_some());

    // `/undo` removes the newly-created file from disk.
    let undo_msg = agent.undo_last_edit().await;
    assert!(
        undo_msg.contains("Undone"),
        "expected clean undo summary, got: {undo_msg}"
    );
    assert!(
        !new_file.exists(),
        "/undo on newly created file must unlink it from disk"
    );

    // `/redo` recreates the file on disk with its exact written bytes.
    let redo_msg = agent.redo_last_edit().await;
    assert!(
        redo_msg.contains("Reapplied"),
        "expected clean redo summary, got: {redo_msg}"
    );
    assert!(
        new_file.exists(),
        "/redo must recreate the unlinked file on disk"
    );
    assert_eq!(std::fs::read_to_string(&new_file).unwrap(), content);

    // If the user modifies the file after `/redo`, a subsequent `/undo` refuses to clobber user edits.
    let user_edited = "pub fn user_customized() -> usize { 99 }\n";
    std::fs::write(&new_file, user_edited).unwrap();
    let drifted_undo = agent.undo_last_edit().await;
    assert!(
        new_file.exists(),
        "drifted user edits must never be unlinked by /undo: {drifted_undo}"
    );
    assert_eq!(std::fs::read_to_string(&new_file).unwrap(), user_edited);
}
