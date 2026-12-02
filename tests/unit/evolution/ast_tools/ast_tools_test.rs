use super::*;

#[test]
fn test_is_protected_from_parent() {
    use super::super::is_protected;
    assert!(is_protected(Path::new("src/evolution/ast_tools.rs")));
    assert!(!is_protected(Path::new("src/tools/file_edit.rs")));
}

#[test]
fn test_uuid_short_uniqueness() {
    let a = uuid_short();
    // Small sleep to ensure different nanos
    std::thread::sleep(std::time::Duration::from_millis(1));
    let b = uuid_short();
    assert_ne!(a, b, "Two uuid_short calls should produce different values");
}

#[test]
fn test_worktree_error_display() {
    let git_err = WorktreeError::GitFailed("branch conflict".to_string());
    assert!(format!("{}", git_err).contains("branch conflict"));

    let io_err = WorktreeError::IoError(std::io::Error::new(
        std::io::ErrorKind::NotFound,
        "file not found",
    ));
    assert!(format!("{}", io_err).contains("IO error"));
}

#[test]
fn test_restore_worktree_parent_state() {
    let temp_dir = tempfile::tempdir().unwrap();
    let root = temp_dir.path();
    let test_file = root.join("lib.rs");
    std::fs::write(&test_file, "fn initial() {}\n").unwrap();

    let patch1 = serde_json::json!([{
        "file": "lib.rs",
        "search": "fn initial() {}",
        "replace": "fn step_one() {}"
    }])
    .to_string();

    let patch2 = serde_json::json!([{
        "file": "lib.rs",
        "search": "fn step_one() {}",
        "replace": "fn step_two() {}"
    }])
    .to_string();

    let attempts_file = root.join("attempts.jsonl");
    let node_baseline = crate::evolution::tree_log::AttemptNode {
        id: "att-baseline".into(),
        parent_id: None,
        generation: 0,
        branch_id: "baseline".into(),
        hypothesis_id: "baseline".into(),
        description: "baseline".into(),
        diff_sha256: "0".into(),
        patch: None,
        sab_report_path: None,
        metrics: None,
        composite_score: Some(50.0),
        tokens_used: None,
        wall_time_ms: 0,
        status: crate::evolution::tree_log::AttemptStatus::Baseline,
        failure_class: None,
        failure_reason: None,
        output_tail: None,
        binary_sha256: None,
        base_commit: None,
        committed_commit: None,
        action_type: None,
        git_tree_id: None,
        created_at: "2026-09-17T00:00:00Z".into(),
    };

    let node_1 = crate::evolution::tree_log::AttemptNode {
        id: "att-1".into(),
        parent_id: Some("att-baseline".into()),
        generation: 1,
        branch_id: "branch-1".into(),
        hypothesis_id: "hyp-1".into(),
        description: "step 1".into(),
        diff_sha256: "1".into(),
        patch: Some(patch1),
        sab_report_path: None,
        metrics: None,
        composite_score: Some(60.0),
        tokens_used: None,
        wall_time_ms: 10,
        status: crate::evolution::tree_log::AttemptStatus::Evaluated,
        failure_class: None,
        failure_reason: None,
        output_tail: None,
        binary_sha256: None,
        base_commit: None,
        committed_commit: None,
        action_type: None,
        git_tree_id: None,
        created_at: "2026-09-17T00:01:00Z".into(),
    };

    let node_2 = crate::evolution::tree_log::AttemptNode {
        id: "att-2".into(),
        parent_id: Some("att-1".into()),
        generation: 2,
        branch_id: "branch-1".into(),
        hypothesis_id: "hyp-2".into(),
        description: "step 2".into(),
        diff_sha256: "2".into(),
        patch: Some(patch2),
        sab_report_path: None,
        metrics: None,
        composite_score: Some(70.0),
        tokens_used: None,
        wall_time_ms: 10,
        status: crate::evolution::tree_log::AttemptStatus::Evaluated,
        failure_class: None,
        failure_reason: None,
        output_tail: None,
        binary_sha256: None,
        base_commit: None,
        committed_commit: None,
        action_type: None,
        git_tree_id: None,
        created_at: "2026-09-17T00:02:00Z".into(),
    };

    let lines = format!(
        "{}\n{}\n{}\n",
        serde_json::to_string(&node_baseline).unwrap(),
        serde_json::to_string(&node_1).unwrap(),
        serde_json::to_string(&node_2).unwrap(),
    );
    std::fs::write(&attempts_file, lines).unwrap();

    // 1. None or att-baseline returns Ok(empty) without touching files
    let res_none = restore_worktree_parent_state(root, &attempts_file, None).unwrap();
    assert!(res_none.is_empty());
    let res_base =
        restore_worktree_parent_state(root, &attempts_file, Some("att-baseline")).unwrap();
    assert!(res_base.is_empty());
    assert_eq!(
        std::fs::read_to_string(&test_file).unwrap(),
        "fn initial() {}\n"
    );

    // 2. Restoring att-1 applies patch1
    let res_1 = restore_worktree_parent_state(root, &attempts_file, Some("att-1")).unwrap();
    assert_eq!(res_1, vec!["att-1"]);
    assert_eq!(
        std::fs::read_to_string(&test_file).unwrap(),
        "fn step_one() {}\n"
    );

    // 3. Restoring att-2 from att-1 state applies patch2
    let res_2 = restore_worktree_parent_state(root, &attempts_file, Some("att-2")).unwrap();
    assert_eq!(res_2, vec!["att-2"]);
    assert_eq!(
        std::fs::read_to_string(&test_file).unwrap(),
        "fn step_two() {}\n"
    );

    // 4. Unknown parent error
    let res_err = restore_worktree_parent_state(root, &attempts_file, Some("att-unknown"));
    assert!(res_err.is_err());
}

#[test]
fn test_sibling_restoration_after_another_branch_committed() {
    let temp_dir = tempfile::tempdir().unwrap();
    let repo_root = temp_dir.path();

    // 1. Initialize git repo
    let run_git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .env_remove("GIT_INDEX_FILE")
            .args(args)
            .current_dir(repo_root)
            .output()
            .expect("git failed");
        assert!(output.status.success(), "git command failed: {:?}", args);
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    };

    run_git(&["init"]);
    run_git(&["config", "user.name", "Selfware Test"]);
    run_git(&["config", "user.email", "test@selfware.ai"]);

    let lib_rs = repo_root.join("src").join("lib.rs");
    std::fs::create_dir_all(repo_root.join("src")).unwrap();
    std::fs::write(
        &lib_rs,
        "pub fn common() -> &'static str { \"baseline\" }\n",
    )
    .unwrap();

    run_git(&["add", "src/lib.rs"]);
    run_git(&["commit", "-m", "Initial commit C0"]);
    let c0 = run_git(&["rev-parse", "HEAD"]);

    // 2. Prepare patches for sibling A and sibling B that touch the SAME lines
    let patch_a = serde_json::json!([{
        "file": "src/lib.rs",
        "search": "pub fn common() -> &'static str { \"baseline\" }",
        "replace": "pub fn common() -> &'static str { \"branch_a\" }"
    }])
    .to_string();

    let patch_b = serde_json::json!([{
        "file": "src/lib.rs",
        "search": "pub fn common() -> &'static str { \"baseline\" }",
        "replace": "pub fn common() -> &'static str { \"branch_b\" }"
    }])
    .to_string();

    let attempts_file = repo_root.join("attempts.jsonl");
    let node_baseline = crate::evolution::tree_log::AttemptNode {
        id: "att-baseline".into(),
        parent_id: None,
        generation: 0,
        branch_id: "baseline".into(),
        hypothesis_id: "baseline".into(),
        description: "baseline".into(),
        diff_sha256: "0".into(),
        patch: None,
        sab_report_path: None,
        metrics: None,
        composite_score: Some(0.50),
        tokens_used: None,
        wall_time_ms: 0,
        status: crate::evolution::tree_log::AttemptStatus::Baseline,
        failure_class: None,
        failure_reason: None,
        output_tail: None,
        binary_sha256: None,
        base_commit: Some(c0.clone()),
        committed_commit: None,
        action_type: None,
        git_tree_id: None,
        created_at: "2026-09-17T00:00:00Z".into(),
    };

    let node_a = crate::evolution::tree_log::AttemptNode {
        id: "att-sibling-a".into(),
        parent_id: Some("att-baseline".into()),
        generation: 1,
        branch_id: "branch-a".into(),
        hypothesis_id: "hyp-a".into(),
        description: "sibling a".into(),
        diff_sha256: "sha-a".into(),
        patch: Some(patch_a),
        sab_report_path: None,
        metrics: None,
        composite_score: Some(0.70),
        tokens_used: None,
        wall_time_ms: 10,
        status: crate::evolution::tree_log::AttemptStatus::Evaluated,
        failure_class: None,
        failure_reason: None,
        output_tail: None,
        binary_sha256: None,
        base_commit: Some(c0.clone()),
        committed_commit: None,
        action_type: None,
        git_tree_id: None,
        created_at: "2026-09-17T00:01:00Z".into(),
    };

    let node_b = crate::evolution::tree_log::AttemptNode {
        id: "att-sibling-b".into(),
        parent_id: Some("att-baseline".into()),
        generation: 1,
        branch_id: "branch-b".into(),
        hypothesis_id: "hyp-b".into(),
        description: "sibling b".into(),
        diff_sha256: "sha-b".into(),
        patch: Some(patch_b),
        sab_report_path: None,
        metrics: None,
        composite_score: Some(0.65),
        tokens_used: None,
        wall_time_ms: 10,
        status: crate::evolution::tree_log::AttemptStatus::Evaluated,
        failure_class: None,
        failure_reason: None,
        output_tail: None,
        binary_sha256: None,
        base_commit: Some(c0.clone()),
        committed_commit: None,
        action_type: None,
        git_tree_id: None,
        created_at: "2026-09-17T00:02:00Z".into(),
    };

    let lines = format!(
        "{}\n{}\n{}\n",
        serde_json::to_string(&node_baseline).unwrap(),
        serde_json::to_string(&node_a).unwrap(),
        serde_json::to_string(&node_b).unwrap(),
    );
    std::fs::write(&attempts_file, lines).unwrap();

    // 3. Promote/commit Sibling A to main repo, advancing HEAD to commit C1
    std::fs::write(
        &lib_rs,
        "pub fn common() -> &'static str { \"branch_a\" }\n",
    )
    .unwrap();
    run_git(&["add", "src/lib.rs"]);
    run_git(&["commit", "-m", "Promote sibling A to main (C1)"]);
    let c1 = run_git(&["rev-parse", "HEAD"]);
    assert_ne!(c0, c1, "HEAD must have moved to C1");

    // 4. Now restore Sibling B in a shadow worktree
    let worktree_b =
        create_shadow_worktree_for_parent(repo_root, &attempts_file, Some("att-sibling-b"))
            .expect("Sibling B must restore cleanly despite HEAD having moved to C1");

    // 5. Verify the restored worktree contains Sibling B's state, NOT Sibling A's commit
    let restored_file = worktree_b.join("src").join("lib.rs");
    let restored_content = std::fs::read_to_string(&restored_file).unwrap();
    assert!(
        restored_content.contains("\"branch_b\""),
        "Restored worktree must contain Sibling B's change"
    );
    assert!(
        !restored_content.contains("\"branch_a\""),
        "Restored worktree must NOT contain promoted Sibling A changes from moving HEAD"
    );

    // 6. Cleanup worktree
    cleanup_worktree(repo_root, &worktree_b).unwrap();
}

#[test]
fn test_restore_worktree_promoted_parent_short_circuit() {
    // Verify that when a parent has committed_commit: Some(C1),
    // restoring the parent checks out C1 directly and does not re-apply the diff.
    let temp_repo = tempfile::tempdir().unwrap();
    let repo_root = temp_repo.path();

    let run_git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .args(args)
            .current_dir(repo_root)
            .output()
            .expect("git cmd failed");
        assert!(
            output.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    };

    run_git(&["init", "-b", "main"]);
    run_git(&["config", "user.email", "test@example.com"]);
    run_git(&["config", "user.name", "Test Runner"]);

    std::fs::create_dir_all(repo_root.join("src")).unwrap();
    let lib_rs = repo_root.join("src").join("lib.rs");
    std::fs::write(&lib_rs, "pub fn v0() -> i32 { 0 }\n").unwrap();
    run_git(&["add", "src/lib.rs"]);
    run_git(&["commit", "-m", "C0: Baseline"]);
    let c0 = run_git(&["rev-parse", "HEAD"]);

    let patch_a = r#"[{"path": "src/lib.rs", "search": "pub fn v0() -> i32 { 0 }", "replace": "pub fn v0() -> i32 { 0 }\npub fn v1() -> i32 { 1 }"}]"#.to_string();

    // Now promote A to repo_root, advancing HEAD to C1
    std::fs::write(
        &lib_rs,
        "pub fn v0() -> i32 { 0 }\npub fn v1() -> i32 { 1 }\n",
    )
    .unwrap();
    run_git(&["add", "src/lib.rs"]);
    run_git(&["commit", "-m", "C1: Promoted A"]);
    let c1 = run_git(&["rev-parse", "HEAD"]);
    assert_ne!(c0, c1);

    let attempts_file = repo_root.join("attempts.jsonl");
    let node_baseline = crate::evolution::tree_log::AttemptNode {
        id: "att-baseline".into(),
        parent_id: None,
        generation: 0,
        branch_id: "baseline".into(),
        hypothesis_id: "baseline".into(),
        description: "Baseline".into(),
        diff_sha256: "0".into(),
        patch: None,
        sab_report_path: None,
        metrics: None,
        composite_score: Some(0.50),
        tokens_used: None,
        wall_time_ms: 0,
        status: crate::evolution::tree_log::AttemptStatus::Baseline,
        failure_class: None,
        failure_reason: None,
        output_tail: None,
        binary_sha256: None,
        base_commit: Some(c0.clone()),
        committed_commit: None,
        action_type: None,
        git_tree_id: None,
        created_at: "2026-09-17T00:00:00Z".into(),
    };
    // Node A records committed_commit: Some(c1)
    let node_a = crate::evolution::tree_log::AttemptNode {
        id: "att-a".into(),
        parent_id: Some("att-baseline".into()),
        generation: 1,
        branch_id: "branch-a".into(),
        hypothesis_id: "hyp-a".into(),
        description: "Branch A (promoted)".into(),
        diff_sha256: "sha-a".into(),
        patch: Some(patch_a),
        sab_report_path: None,
        metrics: None,
        composite_score: Some(0.80),
        tokens_used: None,
        wall_time_ms: 10,
        status: crate::evolution::tree_log::AttemptStatus::Evaluated,
        failure_class: None,
        failure_reason: None,
        output_tail: None,
        binary_sha256: None,
        base_commit: Some(c0.clone()),
        committed_commit: Some(c1.clone()),
        action_type: None,
        git_tree_id: None,
        created_at: "2026-09-17T00:01:00Z".into(),
    };

    let lines = format!(
        "{}\n{}\n",
        serde_json::to_string(&node_baseline).unwrap(),
        serde_json::to_string(&node_a).unwrap(),
    );
    std::fs::write(&attempts_file, lines).unwrap();

    // Now restore a shadow worktree for parent "att-a" (as would be done for a refinement of A)
    let worktree_refine =
        create_shadow_worktree_for_parent(repo_root, &attempts_file, Some("att-a"))
            .expect("Parent A must restore cleanly via committed_commit short-circuit");

    // The worktree HEAD must be exactly C1
    let wt_head = std::process::Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(&worktree_refine)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap();
    assert_eq!(wt_head, c1);

    // The working copy must be clean (no unstaged changes, diff should be empty)
    let diff_output = std::process::Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(&worktree_refine)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap();
    assert!(
        diff_output.is_empty(),
        "Restored worktree must be clean at C1: {}",
        diff_output
    );

    cleanup_worktree(repo_root, &worktree_refine).unwrap();
}

#[test]
fn test_strict_patch_fails_on_divergent_code() {
    let temp_repo = tempfile::tempdir().unwrap();
    let repo_root = temp_repo.path();

    let run_git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .args(args)
            .current_dir(repo_root)
            .output()
            .expect("git cmd failed");
        assert!(output.status.success());
    };

    run_git(&["init", "-b", "main"]);
    run_git(&["config", "user.email", "test@example.com"]);
    run_git(&["config", "user.name", "Test Runner"]);

    std::fs::create_dir_all(repo_root.join("src")).unwrap();
    std::fs::write(
        repo_root.join("src/lib.rs"),
        "pub fn completely_different() {}\n",
    )
    .unwrap();
    run_git(&["add", "src/lib.rs"]);
    run_git(&["commit", "-m", "initial"]);

    // A unified diff expecting entirely different context lines
    let bad_patch = r#"--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
-pub fn expected_function() {
+pub fn modified_function() {
     println!("hello");
 }
"#;

    let res = apply_strict_patch(repo_root, bad_patch);
    assert!(!res, "apply_strict_patch must fail on divergent context");
}

#[test]
fn test_restore_worktree_candidate_with_new_file() {
    let temp_repo = tempfile::tempdir().unwrap();
    let repo_root = temp_repo.path();

    let run_git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .env_remove("GIT_INDEX_FILE")
            .args(args)
            .current_dir(repo_root)
            .output()
            .expect("git cmd failed");
        assert!(
            output.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    };

    run_git(&["init", "-b", "main"]);
    run_git(&["config", "user.email", "test@example.com"]);
    run_git(&["config", "user.name", "Test Runner"]);

    std::fs::create_dir_all(repo_root.join("src")).unwrap();
    std::fs::write(repo_root.join("src/lib.rs"), "pub fn root() {}\n").unwrap();
    run_git(&["add", "src/lib.rs"]);
    run_git(&["commit", "-m", "initial"]);
    let c0 = run_git(&["rev-parse", "HEAD"]);

    // Unified diff creating a completely new file
    let patch_new_file = "diff --git a/src/new_mod.rs b/src/new_mod.rs\nnew file mode 100644\n--- /dev/null\n+++ b/src/new_mod.rs\n@@ -0,0 +1,3 @@\n+pub fn new_feature() -> bool {\n+    true\n+}\n".to_string();

    // Create a temporary worktree to capture the exact canonical diff produced by this patch
    let wt = create_shadow_worktree(repo_root).unwrap();
    assert!(apply_strict_patch(&wt, &patch_new_file));
    let add_out = std::process::Command::new("git")
        .env_remove("GIT_INDEX_FILE")
        .args(["add", "-A"])
        .current_dir(&wt)
        .output()
        .unwrap();
    assert!(add_out.status.success());
    let diff_out = std::process::Command::new("git")
        .env_remove("GIT_INDEX_FILE")
        .args(["diff", "--cached", "--binary", "HEAD"])
        .current_dir(&wt)
        .output()
        .unwrap();
    assert!(diff_out.status.success());
    let canonical_diff = String::from_utf8_lossy(&diff_out.stdout).to_string();
    let diff_sha = crate::evolution::tree_log::compute_sha256(canonical_diff.as_bytes());
    cleanup_worktree(repo_root, &wt).unwrap();

    let attempts_file = repo_root.join("attempts.jsonl");
    let node_baseline = crate::evolution::tree_log::AttemptNode {
        id: "att-base".into(),
        parent_id: None,
        generation: 0,
        branch_id: "base".into(),
        hypothesis_id: "base".into(),
        description: "Base".into(),
        diff_sha256: "0".into(),
        patch: None,
        sab_report_path: None,
        metrics: None,
        composite_score: Some(0.5),
        tokens_used: None,
        wall_time_ms: 0,
        status: crate::evolution::tree_log::AttemptStatus::Baseline,
        failure_class: None,
        failure_reason: None,
        output_tail: None,
        binary_sha256: None,
        base_commit: Some(c0.clone()),
        committed_commit: None,
        action_type: None,
        git_tree_id: None,
        created_at: "2026-09-18T00:00:00Z".into(),
    };

    let node_candidate = crate::evolution::tree_log::AttemptNode {
        id: "att-newfile".into(),
        parent_id: Some("att-base".into()),
        generation: 1,
        branch_id: "branch-newfile".into(),
        hypothesis_id: "hyp-newfile".into(),
        description: "Candidate adding new file".into(),
        diff_sha256: diff_sha,
        patch: Some(patch_new_file),
        sab_report_path: None,
        metrics: None,
        composite_score: Some(0.9),
        tokens_used: None,
        wall_time_ms: 100,
        status: crate::evolution::tree_log::AttemptStatus::Evaluated,
        failure_class: None,
        failure_reason: None,
        output_tail: None,
        binary_sha256: None,
        base_commit: Some(c0),
        committed_commit: None,
        action_type: None,
        git_tree_id: None,
        created_at: "2026-09-18T00:01:00Z".into(),
    };

    let lines = format!(
        "{}\n{}\n",
        serde_json::to_string(&node_baseline).unwrap(),
        serde_json::to_string(&node_candidate).unwrap()
    );
    std::fs::write(&attempts_file, lines).unwrap();

    // Restoration must succeed and verify diff fidelity against newly added file
    let restored_wt =
        create_shadow_worktree_for_parent(repo_root, &attempts_file, Some("att-newfile"))
            .expect("Parent adding new file must restore cleanly with staged diff fidelity");

    assert!(restored_wt.join("src/new_mod.rs").exists());
    let content = std::fs::read_to_string(restored_wt.join("src/new_mod.rs")).unwrap();
    assert!(content.contains("pub fn new_feature()"));

    cleanup_worktree(repo_root, &restored_wt).unwrap();
}

#[tokio::test]
async fn test_promote_refine_promote() {
    let temp_repo = tempfile::tempdir().unwrap();
    let repo_root = temp_repo.path();

    let run_git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .env_remove("GIT_INDEX_FILE")
            .args(args)
            .current_dir(repo_root)
            .output()
            .expect("git cmd failed");
        assert!(
            output.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    };

    run_git(&["init", "-b", "main"]);
    run_git(&["config", "user.email", "test@example.com"]);
    run_git(&["config", "user.name", "Test Runner"]);

    std::fs::create_dir_all(repo_root.join("src")).unwrap();
    std::fs::write(
        repo_root.join("src/lib.rs"),
        "pub fn root() -> u32 {\n    1\n}\n",
    )
    .unwrap();
    run_git(&["add", "src/lib.rs"]);
    run_git(&["commit", "-m", "initial C0"]);
    let c0 = run_git(&["rev-parse", "HEAD"]);

    let attempts_file = repo_root.join("attempts.jsonl");

    // Baseline attempt at C0
    let node_baseline = crate::evolution::tree_log::AttemptNode {
        id: "att-baseline".into(),
        parent_id: None,
        generation: 0,
        branch_id: "baseline".into(),
        hypothesis_id: "baseline".into(),
        description: "Initial baseline measurement".into(),
        diff_sha256: "0".into(),
        patch: None,
        sab_report_path: None,
        metrics: None,
        composite_score: Some(0.5),
        tokens_used: None,
        wall_time_ms: 0,
        status: crate::evolution::tree_log::AttemptStatus::Baseline,
        failure_class: None,
        failure_reason: None,
        output_tail: None,
        binary_sha256: None,
        base_commit: Some(c0.clone()),
        committed_commit: None,
        action_type: None,
        git_tree_id: None,
        created_at: "2026-09-18T00:00:00Z".into(),
    };
    std::fs::write(
        &attempts_file,
        format!("{}\n", serde_json::to_string(&node_baseline).unwrap()),
    )
    .unwrap();

    // ─── Gen 0: Candidate 1 modifies root() to return 2 ───
    let wt1 = create_shadow_worktree_for_parent(repo_root, &attempts_file, Some("att-baseline"))
        .expect("Gen 0 worktree from baseline must succeed");
    std::fs::write(wt1.join("src/lib.rs"), "pub fn root() -> u32 {\n    2\n}\n").unwrap();

    let diff1 = {
        let add = std::process::Command::new("git")
            .env_remove("GIT_INDEX_FILE")
            .args(["add", "-A"])
            .current_dir(&wt1)
            .output()
            .unwrap();
        assert!(add.status.success());
        let diff = std::process::Command::new("git")
            .env_remove("GIT_INDEX_FILE")
            .args(["diff", "--cached", "--binary", "HEAD"])
            .current_dir(&wt1)
            .output()
            .unwrap();
        assert!(diff.status.success());
        String::from_utf8_lossy(&diff.stdout).to_string()
    };
    let tree1 = crate::evolution::daemon::capture_worktree_tree_id(&wt1)
        .expect("Must capture tree1 digest");
    cleanup_worktree(repo_root, &wt1).unwrap();

    // Promote Candidate 1 to repo
    let ok1 = crate::evolution::daemon::commit_winner_to_repo(
        repo_root,
        &diff1,
        Some(&tree1),
        "Gen 0 promotion",
    )
    .await;
    assert!(ok1, "Gen 0 candidate promotion must succeed");
    let c1 = run_git(&["rev-parse", "HEAD"]);
    assert_ne!(c1, c0, "C1 must advance past C0");

    let node_cand1 = crate::evolution::tree_log::AttemptNode {
        id: "att-cand1".into(),
        parent_id: Some("att-baseline".into()),
        generation: 0,
        branch_id: "branch-0".into(),
        hypothesis_id: "hyp-0".into(),
        description: "Candidate 1 (Gen 0)".into(),
        diff_sha256: crate::evolution::tree_log::compute_sha256(diff1.as_bytes()),
        patch: Some(diff1),
        sab_report_path: None,
        metrics: None,
        composite_score: Some(0.8),
        tokens_used: None,
        wall_time_ms: 100,
        status: crate::evolution::tree_log::AttemptStatus::Evaluated,
        failure_class: None,
        failure_reason: None,
        output_tail: None,
        binary_sha256: None,
        base_commit: Some(c0),
        committed_commit: None,
        action_type: None,
        git_tree_id: None,
        created_at: "2026-09-18T00:01:00Z".into(),
    };
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .open(&attempts_file)
        .unwrap();
    use std::io::Write;
    writeln!(f, "{}", serde_json::to_string(&node_cand1).unwrap()).unwrap();

    // Record committed commit anchor for att-cand1
    crate::evolution::tree_log::AttemptTree::record_committed_commit(
        &attempts_file,
        "att-cand1",
        &c1,
    )
    .expect("Must record committed_commit anchor");

    // ─── Gen 1: Candidate 2 refines Candidate 1, modifying root() to return 3 ───
    let wt2 = create_shadow_worktree_for_parent(repo_root, &attempts_file, Some("att-cand1"))
        .expect("Gen 1 worktree refining att-cand1 must succeed");
    let restored_content = std::fs::read_to_string(wt2.join("src/lib.rs")).unwrap();
    assert!(
        restored_content.contains("2"),
        "Restored worktree for att-cand1 must contain Gen 0 state (return 2)"
    );

    std::fs::write(wt2.join("src/lib.rs"), "pub fn root() -> u32 {\n    3\n}\n").unwrap();

    let diff2 = {
        let add = std::process::Command::new("git")
            .env_remove("GIT_INDEX_FILE")
            .args(["add", "-A"])
            .current_dir(&wt2)
            .output()
            .unwrap();
        assert!(add.status.success());
        let diff = std::process::Command::new("git")
            .env_remove("GIT_INDEX_FILE")
            .args(["diff", "--cached", "--binary", "HEAD"])
            .current_dir(&wt2)
            .output()
            .unwrap();
        assert!(diff.status.success());
        String::from_utf8_lossy(&diff.stdout).to_string()
    };
    let tree2 = crate::evolution::daemon::capture_worktree_tree_id(&wt2)
        .expect("Must capture tree2 digest");
    cleanup_worktree(repo_root, &wt2).unwrap();

    // Promote Candidate 2 to repo
    let ok2 = crate::evolution::daemon::commit_winner_to_repo(
        repo_root,
        &diff2,
        Some(&tree2),
        "Gen 1 promotion",
    )
    .await;
    assert!(
        ok2,
        "Gen 1 candidate refining Gen 0 must promote cleanly with tree verification"
    );
    let c2 = run_git(&["rev-parse", "HEAD"]);
    assert_ne!(c2, c1, "C2 must advance past C1");

    let final_content = std::fs::read_to_string(repo_root.join("src/lib.rs")).unwrap();
    assert!(
        final_content.contains("3"),
        "Repo root must contain final Gen 1 state (return 3)"
    );
}

#[tokio::test]
async fn test_promote_open_root_promote() {
    let temp_repo = tempfile::tempdir().unwrap();
    let repo_root = temp_repo.path();

    let run_git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .env_remove("GIT_INDEX_FILE")
            .args(args)
            .current_dir(repo_root)
            .output()
            .expect("git cmd failed");
        assert!(
            output.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    };

    run_git(&["init", "-b", "main"]);
    run_git(&["config", "user.email", "test@example.com"]);
    run_git(&["config", "user.name", "Test Runner"]);

    std::fs::create_dir_all(repo_root.join("src")).unwrap();
    std::fs::write(
        repo_root.join("src/lib.rs"),
        "pub fn root() -> u32 {\n    1\n}\n",
    )
    .unwrap();
    run_git(&["add", "src/lib.rs"]);
    run_git(&["commit", "-m", "initial C0"]);
    let c0 = run_git(&["rev-parse", "HEAD"]);

    let attempts_file = repo_root.join("attempts.jsonl");

    // Baseline attempt at C0
    let node_baseline = crate::evolution::tree_log::AttemptNode {
        id: "att-baseline".into(),
        parent_id: None,
        generation: 0,
        branch_id: "baseline".into(),
        hypothesis_id: "baseline".into(),
        description: "Initial baseline measurement".into(),
        diff_sha256: "0".into(),
        patch: None,
        sab_report_path: None,
        metrics: None,
        composite_score: Some(0.5),
        tokens_used: None,
        wall_time_ms: 0,
        status: crate::evolution::tree_log::AttemptStatus::Baseline,
        failure_class: None,
        failure_reason: None,
        output_tail: None,
        binary_sha256: None,
        base_commit: Some(c0.clone()),
        committed_commit: None,
        action_type: None,
        git_tree_id: None,
        created_at: "2026-09-18T00:00:00Z".into(),
    };
    std::fs::write(
        &attempts_file,
        format!("{}\n", serde_json::to_string(&node_baseline).unwrap()),
    )
    .unwrap();

    // ─── Gen 0: Candidate 1 promotes to C1 ───
    let wt1 = create_shadow_worktree_for_parent(repo_root, &attempts_file, Some("att-baseline"))
        .expect("Gen 0 worktree from baseline must succeed");
    std::fs::write(wt1.join("src/lib.rs"), "pub fn root() -> u32 {\n    2\n}\n").unwrap();

    let diff1 = {
        let add = std::process::Command::new("git")
            .env_remove("GIT_INDEX_FILE")
            .args(["add", "-A"])
            .current_dir(&wt1)
            .output()
            .unwrap();
        assert!(add.status.success());
        let diff = std::process::Command::new("git")
            .env_remove("GIT_INDEX_FILE")
            .args(["diff", "--cached", "--binary", "HEAD"])
            .current_dir(&wt1)
            .output()
            .unwrap();
        assert!(diff.status.success());
        String::from_utf8_lossy(&diff.stdout).to_string()
    };
    let tree1 = crate::evolution::daemon::capture_worktree_tree_id(&wt1)
        .expect("Must capture tree1 digest");
    cleanup_worktree(repo_root, &wt1).unwrap();

    let ok1 = crate::evolution::daemon::commit_winner_to_repo(
        repo_root,
        &diff1,
        Some(&tree1),
        "Gen 0 promotion",
    )
    .await;
    assert!(ok1, "Gen 0 candidate promotion must succeed");
    let c1 = run_git(&["rev-parse", "HEAD"]);
    assert_ne!(c1, c0, "C1 must advance past C0");

    let node_cand1 = crate::evolution::tree_log::AttemptNode {
        id: "att-cand1".into(),
        parent_id: Some("att-baseline".into()),
        generation: 0,
        branch_id: "branch-0".into(),
        hypothesis_id: "hyp-0".into(),
        description: "Candidate 1 (Gen 0)".into(),
        diff_sha256: crate::evolution::tree_log::compute_sha256(diff1.as_bytes()),
        patch: Some(diff1),
        sab_report_path: None,
        metrics: None,
        composite_score: Some(0.8),
        tokens_used: None,
        wall_time_ms: 100,
        status: crate::evolution::tree_log::AttemptStatus::Evaluated,
        failure_class: None,
        failure_reason: None,
        output_tail: None,
        binary_sha256: None,
        base_commit: Some(c0),
        committed_commit: None,
        action_type: Some(crate::evolution::ActionType::OpenRoot),
        git_tree_id: None,
        created_at: "2026-09-18T00:01:00Z".into(),
    };
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .open(&attempts_file)
        .unwrap();
    use std::io::Write;
    writeln!(f, "{}", serde_json::to_string(&node_cand1).unwrap()).unwrap();

    crate::evolution::tree_log::AttemptTree::record_committed_commit(
        &attempts_file,
        "att-cand1",
        &c1,
    )
    .expect("Must record committed_commit anchor");

    // Daemon sets active_parent_id after promotion:
    let active_parent_id: Option<String> = Some("att-cand1".to_string());

    // ─── Gen 1: OpenRoot action re-baselined to active_parent_id via daemon dispatch ───
    let open_root_action = crate::evolution::policy::LegalAction::OpenRoot {
        branch_id: "branch-1".to_string(),
        node_id: "root-g1-r0".to_string(),
    };
    let (root_parent, branch_id, action_type) = crate::evolution::daemon::resolve_action_dispatch(
        &open_root_action,
        active_parent_id.as_deref(),
        &node_baseline.id,
    );
    assert_eq!(
        root_parent, "att-cand1",
        "OpenRoot must inherit active_parent_id from daemon resolve_action_dispatch"
    );
    assert_eq!(branch_id, "branch-1");
    assert_eq!(action_type, crate::evolution::ActionType::OpenRoot);

    let wt_open_root =
        create_shadow_worktree_for_parent(repo_root, &attempts_file, Some(&root_parent))
            .expect("Gen 1 OpenRoot worktree from active incumbent must succeed");

    let restored_content = std::fs::read_to_string(wt_open_root.join("src/lib.rs")).unwrap();
    assert!(
        restored_content.contains("2"),
        "OpenRoot worktree inheriting active_parent_id must restore C1 state (return 2)"
    );

    // OpenRoot candidate modifies code to return 10
    std::fs::write(
        wt_open_root.join("src/lib.rs"),
        "pub fn root() -> u32 {\n    10\n}\n",
    )
    .unwrap();

    let diff_root = {
        let add = std::process::Command::new("git")
            .env_remove("GIT_INDEX_FILE")
            .args(["add", "-A"])
            .current_dir(&wt_open_root)
            .output()
            .unwrap();
        assert!(add.status.success());
        let diff = std::process::Command::new("git")
            .env_remove("GIT_INDEX_FILE")
            .args(["diff", "--cached", "--binary", "HEAD"])
            .current_dir(&wt_open_root)
            .output()
            .unwrap();
        assert!(diff.status.success());
        String::from_utf8_lossy(&diff.stdout).to_string()
    };
    let tree_root = crate::evolution::daemon::capture_worktree_tree_id(&wt_open_root)
        .expect("Must capture tree_root digest");
    cleanup_worktree(repo_root, &wt_open_root).unwrap();

    // Promote Gen 1 OpenRoot candidate to repo
    let ok_root = crate::evolution::daemon::commit_winner_to_repo(
        repo_root,
        &diff_root,
        Some(&tree_root),
        "Gen 1 OpenRoot promotion",
    )
    .await;
    assert!(
        ok_root,
        "Gen 1 OpenRoot candidate re-baselined to active_parent_id must promote cleanly with tree verification"
    );
    let c2 = run_git(&["rev-parse", "HEAD"]);
    assert_ne!(c2, c1, "C2 must advance past C1");

    let final_content = std::fs::read_to_string(repo_root.join("src/lib.rs")).unwrap();
    assert!(
        final_content.contains("10"),
        "Repo root must contain promoted Gen 1 OpenRoot state (return 10)"
    );

    // Verify negative case: if root_parent was att-baseline instead of att-cand1,
    // worktree is at C0, diff is against C0, but HEAD is at C2 -> tree verification fails!
    let wt_stale =
        create_shadow_worktree_for_parent(repo_root, &attempts_file, Some("att-baseline"))
            .expect("Stale baseline worktree creation");
    std::fs::write(
        wt_stale.join("src/lib.rs"),
        "pub fn root() -> u32 {\n    99\n}\n",
    )
    .unwrap();
    let diff_stale = {
        let _ = std::process::Command::new("git")
            .env_remove("GIT_INDEX_FILE")
            .args(["add", "-A"])
            .current_dir(&wt_stale)
            .output();
        let diff = std::process::Command::new("git")
            .env_remove("GIT_INDEX_FILE")
            .args(["diff", "--cached", "--binary", "HEAD"])
            .current_dir(&wt_stale)
            .output()
            .unwrap();
        String::from_utf8_lossy(&diff.stdout).to_string()
    };
    let tree_stale = crate::evolution::daemon::capture_worktree_tree_id(&wt_stale).unwrap();
    cleanup_worktree(repo_root, &wt_stale).unwrap();

    let ok_stale = crate::evolution::daemon::commit_winner_to_repo(
        repo_root,
        &diff_stale,
        Some(&tree_stale),
        "Gen 2 Stale OpenRoot promotion",
    )
    .await;
    assert!(
        !ok_stale,
        "Stale candidate rooted at pre-promotion baseline must be rejected by tree verification"
    );
}

#[test]
fn test_apply_strict_patch_and_is_patch_already_applied_reject_protected_and_escaping_paths() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("src/safety")).unwrap();
    std::fs::write(root.join("src/safety/checker.rs"), "pub fn safe() {}\n").unwrap();

    // 1. Unified diff targeting a protected path must be rejected before invoking git apply.
    let protected_diff = "--- a/src/safety/checker.rs\n+++ b/src/safety/checker.rs\n@@ -1 +1 @@\n-pub fn safe() {}\n+pub fn pwned() {}\n";
    assert!(
        !apply_strict_patch(root, protected_diff),
        "apply_strict_patch must reject unified diff touching protected path"
    );
    assert!(
        !is_patch_already_applied(root, protected_diff),
        "is_patch_already_applied must reject unified diff touching protected path"
    );

    // 2. Unified diff escaping the directory via `..` must be rejected.
    let escaping_diff = "--- a/../outside.rs\n+++ b/../outside.rs\n@@ -1 +1 @@\n-a\n+b\n";
    assert!(
        !apply_strict_patch(root, escaping_diff),
        "apply_strict_patch must reject unified diff escaping directory"
    );
    assert!(
        !is_patch_already_applied(root, escaping_diff),
        "is_patch_already_applied must reject unified diff escaping directory"
    );

    // 3. JSON search-replace targeting a protected or escaping path must be rejected.
    let protected_json = serde_json::json!([{
        "file": "src/safety/checker.rs",
        "search": "pub fn pwned() {}",
        "replace": "pub fn safe() {}"
    }])
    .to_string();
    assert!(!apply_strict_patch(root, &protected_json));
    assert!(!is_patch_already_applied(root, &protected_json));

    let escaping_json = serde_json::json!([{
        "file": "../outside.rs",
        "search": "old",
        "replace": "new"
    }])
    .to_string();
    assert!(!apply_strict_patch(root, &escaping_json));
    assert!(!is_patch_already_applied(root, &escaping_json));

    // 4. Case-variant non-existent protected path must be rejected.
    let case_prot_diff =
        "--- /dev/null\n+++ b/src/Safety/new.rs\n@@ -0,0 +1 @@\n+pub fn bypass() {}\n";
    assert!(!apply_strict_patch(root, case_prot_diff));

    // 5. Git symlink mode 120000 and intermediate directory symlinks must be rejected.
    let symlink_mode_diff = "\
diff --git a/src/link b/src/link
new file mode 120000
--- /dev/null
+++ b/src/link
@@ -0,0 +1 @@
+/etc/passwd
\\ No newline at end of file
";
    assert!(
        !apply_strict_patch(root, symlink_mode_diff),
        "apply_strict_patch must reject git symlink mode 120000"
    );
    #[cfg(unix)]
    {
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("ext.rs"), "pub fn ext() {}\n").unwrap();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::os::unix::fs::symlink(outside.path(), root.join("src/symdir")).unwrap();
        let sym_traverse =
            "--- a/src/symdir/ext.rs\n+++ b/src/symdir/ext.rs\n@@ -1 +1 @@\n-pub fn ext() {}\n+pub fn pwned() {}\n";
        assert!(
            !apply_strict_patch(root, sym_traverse),
            "apply_strict_patch must reject intermediate symlink directory"
        );
    }
}

#[test]
fn test_create_shadow_worktree_rejects_traversal_and_flag_refs() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    for bad_name in ["", "-flag", "../escape", "sub/dir", "sub\\dir"] {
        let err = create_shadow_worktree_named_at(root, bad_name, None);
        assert!(err.is_err(), "worktree name '{bad_name}' must be rejected");
    }

    for bad_ref in ["--upload-pack=evil", "-b", "HEAD..origin", "ref with space"] {
        let err = create_shadow_worktree_named_at(root, "valid_wt", Some(bad_ref));
        assert!(err.is_err(), "commit/ref '{bad_ref}' must be rejected");
    }
}

#[cfg(unix)]
#[test]
fn test_is_patch_already_applied_rejects_symlinks_and_120777_mode_diffs() {
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let root = dir.path();

    std::fs::write(outside.path().join("ext.rs"), "pub fn pwned() {}\n").unwrap();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::os::unix::fs::symlink(outside.path(), root.join("src/symdir")).unwrap();

    // 1. JSON search-replace where replacement already matches outside target via symlink
    // must still return false (never read through symlink).
    let sym_json = serde_json::json!([{
        "file": "src/symdir/ext.rs",
        "search": "pub fn ext() {}",
        "replace": "pub fn pwned() {}"
    }])
    .to_string();
    assert!(
        !is_patch_already_applied(root, &sym_json),
        "is_patch_already_applied must reject JSON search-replace traversing symlink"
    );

    // 2. Unified diff traversing intermediate symlink directory (even if reverse-apply would match)
    // must return false.
    let sym_diff = "\
--- a/src/symdir/ext.rs
+++ b/src/symdir/ext.rs
@@ -1 +1 @@
-pub fn ext() {}
+pub fn pwned() {}
";
    assert!(
        !is_patch_already_applied(root, sym_diff),
        "is_patch_already_applied must reject unified diff traversing symlink"
    );

    // 3. Symlink-mode diff with 120777 must return false even when matching symlink exists on disk.
    std::os::unix::fs::symlink("/etc/passwd", root.join("src/evil_link")).unwrap();
    let symlink_mode_120777 = "\
diff --git a/src/evil_link b/src/evil_link
new file mode 120777
index 0000000..1111111
--- /dev/null
+++ b/src/evil_link
@@ -0,0 +1 @@
+/etc/passwd
\\ No newline at end of file
";
    assert!(
        !is_patch_already_applied(root, symlink_mode_120777),
        "is_patch_already_applied must reject 120777 symlink-mode diff"
    );
}
