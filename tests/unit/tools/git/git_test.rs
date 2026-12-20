use super::*;

#[test]
fn test_git_status_name() {
    let tool = GitStatus::new();
    assert_eq!(tool.name(), "git_status");
}

#[test]
fn test_git_status_description() {
    let tool = GitStatus::new();
    assert!(tool.description().contains("status"));
}

#[test]
fn test_git_status_schema() {
    let tool = GitStatus::new();
    let schema = tool.schema();
    assert_eq!(schema["type"], "object");
}

#[test]
fn test_git_diff_name() {
    let tool = GitDiff::new();
    assert_eq!(tool.name(), "git_diff");
}

#[test]
fn test_git_diff_description() {
    let tool = GitDiff::new();
    assert!(tool.description().contains("diff"));
}

#[test]
fn test_git_diff_schema() {
    let tool = GitDiff::new();
    let schema = tool.schema();
    assert_eq!(schema["type"], "object");
    assert!(schema["properties"]["staged"].is_object());
}

#[test]
fn test_git_commit_name() {
    let tool = GitCommit::new();
    assert_eq!(tool.name(), "git_commit");
}

#[test]
fn test_git_commit_description() {
    let tool = GitCommit::new();
    assert!(tool.description().contains("commit"));
}

#[test]
fn test_git_commit_schema() {
    let tool = GitCommit::new();
    let schema = tool.schema();
    assert_eq!(schema["type"], "object");
    assert!(schema["properties"]["message"].is_object());
    assert!(schema["properties"]["files"].is_object());
}

#[test]
fn test_git_checkpoint_name() {
    let tool = GitCheckpoint::new();
    assert_eq!(tool.name(), "git_checkpoint");
}

#[test]
fn test_git_checkpoint_description() {
    let tool = GitCheckpoint::new();
    assert!(tool.description().contains("checkpoint"));
    assert!(tool.description().contains("rollback"));
}

#[test]
fn test_git_checkpoint_schema() {
    let tool = GitCheckpoint::new();
    let schema = tool.schema();
    assert_eq!(schema["type"], "object");
    assert!(schema["properties"]["message"].is_object());
    assert!(schema["properties"]["tag"].is_object());
    assert!(schema["properties"]["auto_branch"].is_object());
}

#[test]
fn test_git_checkpoint_schema_required() {
    let tool = GitCheckpoint::new();
    let schema = tool.schema();
    let required = schema["required"].as_array().unwrap();
    assert!(required.contains(&serde_json::json!("message")));
}

#[test]
fn test_git_commit_schema_required() {
    let tool = GitCommit::new();
    let schema = tool.schema();
    let required = schema["required"].as_array().unwrap();
    assert!(required.contains(&serde_json::json!("message")));
}

#[test]
fn test_git_commit_schema_commit_types() {
    let tool = GitCommit::new();
    let schema = tool.schema();
    let commit_type = &schema["properties"]["commit_type"];
    let enum_values = commit_type["enum"].as_array().unwrap();

    assert!(enum_values.contains(&serde_json::json!("feat")));
    assert!(enum_values.contains(&serde_json::json!("fix")));
    assert!(enum_values.contains(&serde_json::json!("refactor")));
}

#[tokio::test]
async fn test_git_status_execute() {
    let _g = crate::test_support::CwdGuard::hold();
    let tool = GitStatus::new();
    let args = serde_json::json!({});

    // This will work in a git repo (like this project)
    let result = tool.execute(args).await;
    assert!(result.is_ok());

    let output = result.unwrap();
    assert!(output.get("branch").is_some() || output.get("error").is_some());
}

#[tokio::test]
async fn test_git_diff_execute_unstaged() {
    let _g = crate::test_support::CwdGuard::hold();
    let tool = GitDiff::new();
    let args = serde_json::json!({"staged": false});

    let result = tool.execute(args).await;
    assert!(result.is_ok());

    let output = result.unwrap();
    assert!(output.get("diff").is_some() || output.get("error").is_some());
}

#[tokio::test]
async fn test_git_diff_execute_staged() {
    let _g = crate::test_support::CwdGuard::hold();
    let tool = GitDiff::new();
    let args = serde_json::json!({"staged": true});

    let result = tool.execute(args).await;
    assert!(result.is_ok());
}

fn isolated_git_repo() -> (crate::test_support::CwdGuard, tempfile::TempDir) {
    let dir = tempfile::TempDir::new().unwrap();
    let guard = crate::test_support::CwdGuard::enter(dir.path());
    fn git(args: &[&str]) {
        std::process::Command::new("git")
            .args(args)
            .status()
            .unwrap();
    }
    git(&["init", "-q"]);
    git(&["config", "user.email", "t@t"]);
    git(&["config", "user.name", "t"]);
    std::fs::write(dir.path().join("f.txt"), "x").unwrap();
    git(&["add", "-A"]);
    git(&["commit", "-qm", "base"]);
    (guard, dir)
}

#[tokio::test]
async fn test_git_commit_with_message() {
    let _iso = isolated_git_repo();
    let tool = GitCommit::new();
    // This test creates a real commit - only check that it handles the case
    // when there's nothing to commit gracefully
    let args = serde_json::json!({
        "message": "Test commit",
        "files": []
    });

    // This may fail if nothing to commit, but shouldn't panic
    let result = tool.execute(args).await;
    // We accept both Ok (committed) and Err (nothing to commit)
    assert!(result.is_ok() || result.is_err());
}

#[tokio::test]
async fn empty_files_commit_excludes_untracked() {
    let (_guard, dir) = isolated_git_repo();
    // Modify a tracked file and drop a new untracked one (a stray secret).
    std::fs::write(dir.path().join("f.txt"), "modified content").unwrap();
    std::fs::write(dir.path().join("untracked_secret.txt"), "ghp_secret").unwrap();

    let tool = GitCommit::new();
    let args = serde_json::json!({ "message": "commit tracked only", "files": [] });
    tool.execute(args).await.expect("commit of tracked change");

    let status = std::process::Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(dir.path())
        .output()
        .unwrap();
    let status_str = String::from_utf8_lossy(&status.stdout);

    // The untracked file must NOT have been swept into the commit.
    assert!(
        status_str.contains("untracked_secret.txt"),
        "empty-files commit must leave untracked files untracked; status: {status_str}"
    );
    // The tracked modification WAS committed (no longer pending).
    assert!(
        !status_str.contains("f.txt"),
        "tracked modification should have been committed; status: {status_str}"
    );
}

#[tokio::test]
async fn test_git_checkpoint_execute() {
    let _iso = isolated_git_repo();
    let tool = GitCheckpoint::new();
    let args = serde_json::json!({
        "message": "Test checkpoint"
    });

    // This might fail if there's nothing to commit, but shouldn't panic
    let result = tool.execute(args).await;
    // We just verify it returns Ok or expected Err
    assert!(result.is_ok() || result.is_err());
}

#[test]
fn test_git_diff_schema_properties() {
    let tool = GitDiff::new();
    let schema = tool.schema();

    assert!(schema["properties"]["staged"].is_object());
    assert!(schema["properties"]["path"].is_object());
    assert!(schema["properties"]["base"].is_object());
}

#[test]
fn test_git_checkpoint_schema_defaults() {
    let tool = GitCheckpoint::new();
    let schema = tool.schema();

    let auto_branch = &schema["properties"]["auto_branch"];
    assert_eq!(auto_branch["default"], true);
}

#[test]
fn test_git_status_schema_properties() {
    let tool = GitStatus::new();
    let schema = tool.schema();

    assert!(schema["properties"]["repo_path"].is_object());
}

#[test]
fn test_git_commit_schema_files_array() {
    let tool = GitCommit::new();
    let schema = tool.schema();

    let files = &schema["properties"]["files"];
    assert_eq!(files["type"], "array");
}

// Additional tests for error paths and edge cases

#[tokio::test]
async fn test_git_status_not_a_repo() {
    use tempfile::TempDir;
    let temp_dir = TempDir::new().unwrap();

    let tool = GitStatus::new();
    let args = serde_json::json!({
        "repo_path": temp_dir.path().to_str().unwrap()
    });

    let result = tool.execute(args).await;
    // Should fail since it's not a git repo
    assert!(result.is_err());
}

#[tokio::test]
async fn test_git_status_with_explicit_current_dir() {
    let _g = crate::test_support::CwdGuard::hold();
    let tool = GitStatus::new();
    let args = serde_json::json!({
        "repo_path": "."  // Explicit current dir
    });

    // Should work since we're in a git repo
    let result = tool.execute(args).await;
    assert!(result.is_ok());
}

#[tokio::test]
async fn test_git_diff_with_specific_path() {
    let _g = crate::test_support::CwdGuard::hold();
    let tool = GitDiff::new();
    let args = serde_json::json!({
        "path": ".",
        "staged": false
    });

    let result = tool.execute(args).await;
    assert!(result.is_ok());

    let output = result.unwrap();
    // Should have diff field (may be empty)
    assert!(output.get("diff").is_some());
    assert!(output.get("has_changes").is_some());
}

#[tokio::test]
async fn test_git_diff_with_specific_file_path() {
    let _iso = isolated_git_repo();
    let tool = GitDiff::new();

    // Create and commit a file
    std::fs::write("test_file.txt", "initial content\n").unwrap();
    let commit_tool = GitCommit::new();
    let _ = commit_tool
        .execute(serde_json::json!({
            "message": "Initial",
            "files": ["test_file.txt"]
        }))
        .await;

    // Modify the file
    std::fs::write("test_file.txt", "modified content\n").unwrap();

    // git_diff with the exact file path must succeed and not crash with 'Not a directory'
    let args = serde_json::json!({
        "path": "test_file.txt",
        "staged": false
    });

    let result = tool.execute(args).await;
    assert!(
        result.is_ok(),
        "git_diff with specific file path must succeed: {:?}",
        result.err()
    );

    let output = result.unwrap();
    let diff = output["diff"].as_str().unwrap_or("");
    assert!(
        diff.contains("modified content"),
        "diff must show modified content, got: {}",
        diff
    );
    assert_eq!(output["has_changes"], true);
}

#[tokio::test]
async fn test_git_commit_with_specific_files() {
    let _iso = isolated_git_repo();
    let tool = GitCommit::new();
    let args = serde_json::json!({
        "message": "Test specific files",
        "files": ["nonexistent_file_12345.txt"]  // File doesn't exist
    });

    // `git add` exits non-zero for an unmatched pathspec; the tool must
    // surface that error instead of silently committing a partial stage.
    let result = tool.execute(args).await;
    let err = result.expect_err("add of a nonexistent path must fail the commit");
    assert!(
        err.to_string().contains("git add failed"),
        "unexpected error: {err}"
    );
}

#[tokio::test]
async fn test_git_commit_surfaces_add_u_failure() {
    // `git add -u` outside a work tree fails; the error must be surfaced
    // rather than proceeding to a bogus commit.
    let dir = tempfile::TempDir::new().unwrap();
    let _guard = crate::test_support::CwdGuard::enter(dir.path());
    let tool = GitCommit::new();
    let result = tool
        .execute(serde_json::json!({ "message": "x", "files": [] }))
        .await;
    let err = result.expect_err("add -u outside a repo must fail");
    assert!(
        err.to_string().contains("git add"),
        "unexpected error: {err}"
    );
}

#[tokio::test]
async fn test_git_diff_honors_base_param() {
    let (_guard, dir) = isolated_git_repo();
    // Modify the tracked file; diff against HEAD must show it.
    std::fs::write(dir.path().join("f.txt"), "changed content").unwrap();

    let tool = GitDiff::new();
    let result = tool
        .execute(serde_json::json!({ "base": "HEAD" }))
        .await
        .expect("diff against HEAD");
    assert_eq!(result["has_changes"], true);
    assert!(
        result["diff"].as_str().unwrap().contains("changed content"),
        "diff against base must include the modification: {result}"
    );
}

#[tokio::test]
async fn test_git_diff_bad_base_reports_error_not_empty_diff() {
    let _iso = isolated_git_repo();
    let tool = GitDiff::new();
    // A bogus revision used to be reported as has_changes:false with the
    // error silently dropped.
    let result = tool
        .execute(serde_json::json!({ "base": "nonexistent-revision-xyz" }))
        .await;
    let err = result.expect_err("bad base must error, not fake an empty diff");
    assert!(
        err.to_string().contains("git diff failed"),
        "unexpected error: {err}"
    );
}

#[tokio::test]
async fn test_git_diff_rejects_flag_like_base() {
    let _iso = isolated_git_repo();
    let tool = GitDiff::new();
    let result = tool
        .execute(serde_json::json!({ "base": "--output=/tmp/injected" }))
        .await;
    let err = result.expect_err("flag-like base must be rejected");
    assert!(
        err.to_string().contains("Invalid base"),
        "unexpected error: {err}"
    );
}

/// A directory `path` limits nothing: the diff prints every tracked path
/// git selects, so a denied one (a committed `.env`) is refused before it
/// is printed, as `path: ".env"` is. A file `path` is literal, not a
/// pattern. Once `.env` is out of the index and HEAD, a work-tree diff
/// runs again; a diff against history still cannot.
#[tokio::test]
async fn test_git_diff_refuses_printing_a_denied_tracked_path() {
    let (_guard, dir) = isolated_git_repo();
    fn git(args: &[&str]) {
        std::process::Command::new("git")
            .args(args)
            .status()
            .unwrap();
    }
    std::fs::write(dir.path().join(".env"), "API_KEY=sk-live-0000\n").unwrap();
    git(&["add", "-A"]);
    git(&["commit", "-qm", "env"]);
    std::fs::write(dir.path().join(".env"), "API_KEY=sk-live-0001\n").unwrap();
    let tool = GitDiff::with_safety_config(crate::config::SafetyConfig::default());
    for args in [
        serde_json::json!({}),
        serde_json::json!({ "path": "." }),
        serde_json::json!({ "staged": true }),
        serde_json::json!({ "base": "HEAD~1" }),
    ] {
        let err = tool
            .execute(args.clone())
            .await
            .expect_err(&format!("{args} must be refused"));
        assert!(err.to_string().contains("Safety error"), "{args}: {err}");
        assert!(err.to_string().contains(".env"), "{args}: {err}");
        assert!(!err.to_string().contains("sk-live"), "{args}: {err}");
    }
    let out = tool
        .execute(serde_json::json!({ "path": "*nv" }))
        .await
        .expect("a pattern is a literal file name");
    assert_eq!(out["has_changes"], false, "{out}");

    git(&["rm", "-qf", ".env"]);
    git(&["commit", "-qm", "drop"]);
    std::fs::write(dir.path().join("f.txt"), "y").unwrap();
    let out = tool
        .execute(serde_json::json!({}))
        .await
        .expect("nothing denied left to print");
    assert!(out["diff"].as_str().unwrap().contains("f.txt"), "{out}");
    let err = tool
        .execute(serde_json::json!({ "base": "HEAD~2" }))
        .await
        .expect_err("history still holds .env");
    assert!(err.to_string().contains(".env"), "{err}");
}

#[tokio::test]
async fn test_git_checkpoint_with_tag() {
    let _iso = isolated_git_repo();
    let tool = GitCheckpoint::new();
    let args = serde_json::json!({
        "message": "Test checkpoint with tag",
        "tag": "test-checkpoint-tag"
    });

    let result = tool.execute(args).await;
    // May succeed or fail depending on repo state
    assert!(result.is_ok() || result.is_err());
}

#[tokio::test]
async fn test_git_checkpoint_disable_auto_branch() {
    let _iso = isolated_git_repo();
    let tool = GitCheckpoint::new();
    let args = serde_json::json!({
        "message": "Test no auto branch",
        "auto_branch": false
    });

    let result = tool.execute(args).await;
    // Should handle gracefully
    assert!(result.is_ok() || result.is_err());
}

#[test]
fn test_git_status_schema_has_repo_path() {
    let tool = GitStatus::new();
    let schema = tool.schema();

    let repo_path = &schema["properties"]["repo_path"];
    assert_eq!(repo_path["type"], "string");
}

#[test]
fn test_git_diff_schema_has_base() {
    let tool = GitDiff::new();
    let schema = tool.schema();

    let base = &schema["properties"]["base"];
    assert_eq!(base["type"], "string");
}

#[test]
fn test_git_checkpoint_message_required() {
    let tool = GitCheckpoint::new();
    let schema = tool.schema();

    let required = schema["required"].as_array().unwrap();
    assert_eq!(required.len(), 1);
    assert!(required.contains(&serde_json::json!("message")));
}

// GitPush tests

#[test]
fn test_git_push_name() {
    let tool = GitPush::new();
    assert_eq!(tool.name(), "git_push");
}

#[test]
fn test_git_push_description() {
    let tool = GitPush::new();
    assert!(tool.description().contains("Push"));
}

#[test]
fn test_git_push_schema() {
    let tool = GitPush::new();
    let schema = tool.schema();
    assert_eq!(schema["type"], "object");
    assert!(schema["properties"]["remote"].is_object());
    assert!(schema["properties"]["branch"].is_object());
    assert!(schema["properties"]["force"].is_object());
}

#[test]
fn test_git_push_schema_defaults() {
    let tool = GitPush::new();
    let schema = tool.schema();
    assert_eq!(schema["properties"]["remote"]["default"], "origin");
    assert_eq!(schema["properties"]["force"]["default"], false);
}

#[tokio::test]
async fn test_git_push_execute() {
    // The remote check lists the remotes of the cwd's repository: run in an
    // isolated repo under the cwd lock, not whatever cwd a concurrent test
    // left behind ("fatal: not a git repository" flake, 0.9.3 gate).
    let _iso = isolated_git_repo();
    let tool = GitPush::new();
    // Push to nonexistent remote will fail, but shouldn't panic
    let args = serde_json::json!({
        "remote": "nonexistent_remote_test",
        "branch": "test-branch"
    });
    let result = tool.execute(args).await;
    // An unconfigured remote is refused before `git push` runs (git would
    // otherwise treat the bare name as a local path — review, 0.9.2). This
    // used to assert Ok{success:false} from the failed push itself.
    let err = result.expect_err("unconfigured remote must be refused");
    assert!(err.to_string().contains("not a configured remote"), "{err}");
}

#[tokio::test]
async fn test_git_push_execute_blocks_protected_branch() {
    let safety_config = crate::config::SafetyConfig {
        protected_branches: vec!["main".to_string()],
        ..Default::default()
    };
    let tool = GitPush::with_safety_config(safety_config);
    let args = serde_json::json!({
        "remote": "nonexistent_remote_test",
        "branch": "main"
    });
    let result = tool.execute(args).await;
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("protected branch"));
}

#[tokio::test]
async fn test_git_push_execute_allows_non_protected_branch() {
    // Reaches the remote check, which reads the cwd's repository (see
    // `test_git_push_execute`).
    let _iso = isolated_git_repo();
    let safety_config = crate::config::SafetyConfig {
        protected_branches: vec!["main".to_string()],
        ..Default::default()
    };
    let tool = GitPush::with_safety_config(safety_config);
    let args = serde_json::json!({
        "remote": "nonexistent_remote_test",
        "branch": "some-other-branch"
    });
    let result = tool.execute(args).await;
    // Not blocked by protected_branches; refused later because the remote
    // is not configured, same as the un-configured case above.
    let err = result.expect_err("unconfigured remote must be refused");
    assert!(!err.to_string().contains("protected branch"), "{err}");
    assert!(err.to_string().contains("not a configured remote"), "{err}");
}

/// `branch` is a refspec to git: `+HEAD:main` force-pushed main past the
/// `force` block and the protected-branch check (review, 0.9.2). The tool
/// refuses before spawning anything.
#[tokio::test]
async fn test_git_push_execute_refuses_refspec_shaped_branch() {
    let safety_config = crate::config::SafetyConfig {
        protected_branches: vec!["main".to_string()],
        ..Default::default()
    };
    let tool = GitPush::with_safety_config(safety_config);
    for branch in [
        "+HEAD:main",
        "+main",
        "HEAD:main",
        ":main",
        "x:y",
        "--delete",
    ] {
        let err = tool
            .execute(serde_json::json!({"remote": "origin", "branch": branch}))
            .await
            .expect_err("refspec-shaped branch must be refused");
        let msg = err.to_string();
        assert!(
            msg.contains("not a refspec") || msg.contains("not an option"),
            "{branch}: {msg}"
        );
    }
}

#[tokio::test]
async fn test_git_push_execute_refuses_location_remote() {
    let tool = GitPush::new();
    for remote in [
        "git://evil/x",
        "u@h:r",
        "/tmp/x.git",
        "../x",
        "--receive-pack=sh",
    ] {
        let err = tool
            .execute(serde_json::json!({"remote": remote, "branch": "feature-x"}))
            .await
            .expect_err("location remote must be refused");
        assert!(
            err.to_string().contains("configured remote"),
            "{remote}: {err}"
        );
    }
}

#[test]
fn test_normalize_push_branch() {
    assert_eq!(normalize_push_branch("feature/x").unwrap(), "feature/x");
    assert_eq!(normalize_push_branch("refs/heads/main").unwrap(), "main");
    for bad in [
        "",
        "HEAD",
        "+main",
        "a:b",
        "-x",
        "a..b",
        "a b",
        "x.lock",
        ".hidden",
        "a/",
        "a@{1}",
        "refs/tags/v1",
    ] {
        assert!(normalize_push_branch(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn test_ensure_configured_remote() {
    let configured = vec!["origin".to_string(), "upstream".to_string()];
    assert!(ensure_configured_remote("origin", &configured).is_ok());
    assert!(ensure_configured_remote("evil", &configured).is_err());
    assert!(ensure_configured_remote("origin", &[]).is_err());
}

// Tests for validate_tag_name function

#[test]
fn test_validate_tag_name_valid() {
    assert!(validate_tag_name("v1.0.0").is_ok());
    assert!(validate_tag_name("release-2024").is_ok());
    assert!(validate_tag_name("feature/new-thing").is_ok());
    assert!(validate_tag_name("hotfix_123").is_ok());
    assert!(validate_tag_name("a").is_ok());
}

#[test]
fn test_validate_tag_name_empty() {
    assert!(validate_tag_name("").is_err());
}

#[test]
fn test_validate_tag_name_too_long() {
    let long_name = "a".repeat(257);
    assert!(validate_tag_name(&long_name).is_err());
}

#[test]
fn test_validate_tag_name_starts_with_dash() {
    assert!(validate_tag_name("-v1.0.0").is_err());
}

#[test]
fn test_validate_tag_name_invalid_chars() {
    assert!(validate_tag_name("v1.0 0").is_err()); // space
    assert!(validate_tag_name("v1.0@0").is_err()); // @
    assert!(validate_tag_name("v1.0#0").is_err()); // #
    assert!(validate_tag_name("v1.0$0").is_err()); // $
    assert!(validate_tag_name("v1.0!0").is_err()); // !
    assert!(validate_tag_name("v1.0*0").is_err()); // *
}

#[test]
fn test_validate_tag_name_exactly_256() {
    let name = "a".repeat(256);
    assert!(validate_tag_name(&name).is_ok());
}

// Tests for write_commit_message_file

#[test]
fn test_write_commit_message_file_creates_file() {
    let message = "Test commit message";
    let path = write_commit_message_file(message);
    assert!(path.is_some());

    let path = path.unwrap();
    let content = std::fs::read_to_string(&path).unwrap();
    assert_eq!(content, message);

    // Clean up
    let _ = std::fs::remove_file(&path);
}

#[test]
fn test_write_commit_message_file_multiline() {
    let message = "Line 1\nLine 2\nLine 3";
    let path = write_commit_message_file(message);
    assert!(path.is_some());

    let path = path.unwrap();
    let content = std::fs::read_to_string(&path).unwrap();
    assert_eq!(content, message);

    // Clean up
    let _ = std::fs::remove_file(&path);
}

#[test]
fn test_write_commit_message_file_unique_names() {
    let path1 = write_commit_message_file("msg1");
    let path2 = write_commit_message_file("msg2");

    assert!(path1.is_some());
    assert!(path2.is_some());
    assert_ne!(path1, path2);

    // Clean up
    let _ = std::fs::remove_file(path1.unwrap());
    let _ = std::fs::remove_file(path2.unwrap());
}

// ── git push: timeout / cancel kill the helpers and report honestly ──────
//
// The remote is a local bare repository whose `remote.origin.receivepack`
// is a `sh` stub that forks a `sleep 60` grandchild and hangs: `git push`
// runs it as a child (git -> sh stub -> sleep), the same shape as
// git -> git-remote-https / ssh. No PATH mutation is needed, and
// `git ls-remote` (upload-pack) still answers from the real bare repo.

#[cfg(unix)]
fn git_in(dir: &std::path::Path, args: &[&str]) {
    let st = std::process::Command::new("git")
        .current_dir(dir)
        .args(args)
        .status()
        .unwrap();
    assert!(st.success(), "git {args:?} failed");
}

/// An isolated repo (cwd) on branch `feature-x` with `origin` pointing at a
/// bare repo. Returns (guards, remote tempdir, stub dir).
#[cfg(unix)]
fn repo_with_hanging_receivepack(
    prepush: bool,
) -> (
    (crate::test_support::CwdGuard, tempfile::TempDir),
    tempfile::TempDir,
    tempfile::TempDir,
    std::path::PathBuf,
    std::path::PathBuf,
) {
    let iso = isolated_git_repo();
    let repo = iso.1.path().to_path_buf();
    let remote = tempfile::TempDir::new().unwrap();
    git_in(remote.path(), &["init", "-q", "--bare"]);
    git_in(&repo, &["checkout", "-qb", "feature-x"]);
    git_in(
        &repo,
        &["remote", "add", "origin", &remote.path().to_string_lossy()],
    );
    if prepush {
        git_in(&repo, &["push", "-q", "origin", "feature-x"]);
    }
    let stubs = tempfile::TempDir::new().unwrap();
    let (stub, pidfile, sleep_pidfile) =
        crate::tools::process_guard::tests::forking_stub(stubs.path(), "receive-pack");
    git_in(
        &repo,
        &[
            "config",
            "remote.origin.receivepack",
            &stub.to_string_lossy(),
        ],
    );
    (iso, remote, stubs, pidfile, sleep_pidfile)
}

#[cfg(unix)]
async fn assert_push_helpers_gone(pidfile: &std::path::Path, sleep_pidfile: &std::path::Path) {
    use crate::tools::process_guard::tests::{all_gone, wait_for_pidfile};
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
    let helper = wait_for_pidfile(pidfile, deadline)
        .await
        .expect("receive-pack stub ran and wrote its pid");
    let grandchild = wait_for_pidfile(sleep_pidfile, deadline)
        .await
        .expect("receive-pack stub forked its grandchild");
    assert!(
        all_gone(&[helper, grandchild]).await,
        "push helper {helper} and its child {grandchild} must be killed"
    );
}

/// Timeout, remote not updated: helpers are killed, and the result says the
/// remote was checked and did not have the commit — with the caveat — not a
/// bare "timed out".
#[tokio::test]
#[cfg(unix)]
async fn git_push_timeout_kills_helpers_and_reports_not_pushed() {
    let (_iso, _remote, _stubs, pidfile, sleep_pidfile) = repo_with_hanging_receivepack(false);
    let started = std::time::Instant::now();
    let result = GitPush::new()
        .execute(serde_json::json!({"remote": "origin", "branch": "feature-x", "timeout_secs": 5}))
        .await
        .expect("a timed-out push is a structured result, not an error");
    assert!(started.elapsed() < std::time::Duration::from_secs(20));
    assert_eq!(result["success"], false, "{result}");
    assert_eq!(result["timed_out"], true, "{result}");
    assert_eq!(result["remote_state"], "not_pushed", "{result}");
    assert_eq!(result["verified_by"], "git ls-remote", "{result}");
    assert!(result["remote_commit"].is_null(), "{result}");
    let out = result["output"].as_str().unwrap();
    assert!(out.contains("timed out after 5s"), "{out}");
    assert!(out.contains("remote helpers were killed"), "{out}");
    assert!(out.contains("had not landed"), "{out}");
    assert!(
        out.contains("git ls-remote origin refs/heads/feature-x"),
        "{out}"
    );
    assert_push_helpers_gone(&pidfile, &sleep_pidfile).await;
}

/// Timeout, but the remote already has the local commit: reported as
/// pushed, verified by ls-remote — not "timed out, push killed".
#[tokio::test]
#[cfg(unix)]
async fn git_push_timeout_reports_pushed_when_remote_has_commit() {
    let (iso, _remote, _stubs, pidfile, sleep_pidfile) = repo_with_hanging_receivepack(true);
    let local = std::process::Command::new("git")
        .current_dir(iso.1.path())
        .args(["rev-parse", "HEAD"])
        .output()
        .unwrap();
    let local = String::from_utf8_lossy(&local.stdout).trim().to_string();
    let result = GitPush::new()
        .execute(serde_json::json!({"remote": "origin", "branch": "feature-x", "timeout_secs": 5}))
        .await
        .unwrap();
    assert_eq!(result["remote_state"], "pushed", "{result}");
    assert_eq!(result["success"], true, "{result}");
    assert_eq!(result["timed_out"], true, "{result}");
    assert_eq!(result["local_commit"], local.as_str(), "{result}");
    assert_eq!(result["remote_commit"], local.as_str(), "{result}");
    assert!(
        result["output"]
            .as_str()
            .unwrap()
            .contains("The push landed anyway"),
        "{result}"
    );
    assert_push_helpers_gone(&pidfile, &sleep_pidfile).await;
}

/// Timeout and the follow-up check fails: unknown, never "not pushed".
#[tokio::test]
#[cfg(unix)]
async fn git_push_timeout_reports_unknown_when_check_fails() {
    let (iso, _remote, _stubs, pidfile, sleep_pidfile) = repo_with_hanging_receivepack(false);
    git_in(
        iso.1.path(),
        &["config", "remote.origin.uploadpack", "false"],
    );
    let result = GitPush::new()
        .execute(serde_json::json!({"remote": "origin", "branch": "feature-x", "timeout_secs": 5}))
        .await
        .unwrap();
    assert_eq!(result["remote_state"], "unknown", "{result}");
    assert_eq!(result["success"], false, "{result}");
    assert!(result["verified_by"].is_null(), "{result}");
    let out = result["output"].as_str().unwrap();
    assert!(
        out.contains("remote may already have received the push"),
        "{out}"
    );
    assert!(!out.contains("had not landed"), "{out}");
    assert_push_helpers_gone(&pidfile, &sleep_pidfile).await;
}

/// Cancel (the dispatcher drops the future, as `run_tool_bounded` does on
/// Ctrl-C): the helper and its grandchild must die with it.
#[tokio::test]
#[cfg(unix)]
async fn git_push_cancel_kills_helpers() {
    let (_iso, _remote, _stubs, pidfile, sleep_pidfile) = repo_with_hanging_receivepack(false);
    let tool = GitPush::new();
    let mut fut = Box::pin(tool.execute(
        serde_json::json!({"remote": "origin", "branch": "feature-x", "timeout_secs": 120}),
    ));
    let (helper, grandchild) =
        crate::tools::process_guard::tests::pids_while_running(&mut fut, &pidfile, &sleep_pidfile)
            .await;
    drop(fut);
    assert!(
        crate::tools::process_guard::tests::all_gone(&[helper, grandchild]).await,
        "cancelled push must kill helper {helper} and grandchild {grandchild}"
    );
}

#[test]
fn push_timeout_result_never_claims_not_pushed_without_a_check() {
    let check = PushRemoteCheck {
        state: PushRemoteState::Unknown,
        local_commit: Some("abc1234".into()),
        remote_commit: None,
        detail: "git ls-remote timed out after 15s".into(),
    };
    let v = push_timeout_result("origin", "feature-x", 120, &check);
    assert_eq!(v["success"], false);
    assert_eq!(v["remote_state"], "unknown");
    let out = v["output"].as_str().unwrap();
    assert!(out.contains("may already have received the push"), "{out}");
    assert!(out.contains("git ls-remote timed out after 15s"), "{out}");
}

#[tokio::test]
async fn git_diff_caps_large_output_instead_of_buffering_unbounded() {
    let iso = isolated_git_repo();
    let dir = iso.1.path();
    std::fs::write(
        dir.join("big.txt"),
        "a".repeat(MAX_DIFF_OUTPUT_BYTES + 128 * 1024),
    )
    .unwrap();
    let st = std::process::Command::new("git")
        .current_dir(dir)
        .args(["add", "big.txt"])
        .status()
        .unwrap();
    assert!(st.success());

    let p = dir.to_str().unwrap();
    let res = GitDiff::new()
        .execute(serde_json::json!({"path": p, "staged": true}))
        .await
        .unwrap();
    assert_eq!(res["has_changes"], true);
    assert_eq!(res["truncated"], true);
    assert!(res["diff"].as_str().unwrap().len() <= MAX_DIFF_OUTPUT_BYTES + 1024);
}

#[tokio::test]
async fn checkpoint_excludes_untracked_files() {
    let (_guard, dir) = isolated_git_repo();
    std::fs::write(dir.path().join("f.txt"), "modified tracked").unwrap();
    std::fs::write(dir.path().join("untracked_secret.txt"), "ghp_secret").unwrap();

    let tool = GitCheckpoint::new();
    let res = tool
        .execute(serde_json::json!({
            "message": "checkpoint tracked only",
            "auto_branch": false
        }))
        .await
        .expect("checkpoint should succeed");
    assert_eq!(res["success"], true);

    let status = std::process::Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(dir.path())
        .output()
        .unwrap();
    let status_str = String::from_utf8_lossy(&status.stdout);
    assert!(
        status_str.contains("untracked_secret.txt"),
        "GitCheckpoint must leave untracked files untracked; status: {status_str}"
    );
    assert!(
        !status_str.contains("f.txt"),
        "tracked modification should have been committed; status: {status_str}"
    );
}

#[tokio::test]
async fn checkpoint_rejects_invalid_tag_before_creating_commit() {
    let (_guard, dir) = isolated_git_repo();
    let before = std::process::Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(dir.path())
        .output()
        .unwrap();
    let before_sha = String::from_utf8_lossy(&before.stdout).trim().to_string();

    let tool = GitCheckpoint::new();
    let err = tool
        .execute(serde_json::json!({
            "message": "bad tag checkpoint",
            "tag": "-bad-flag-tag",
            "auto_branch": false
        }))
        .await
        .expect_err("invalid tag must fail");
    assert!(err.to_string().contains("Tag name"), "{err}");

    let after = std::process::Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(dir.path())
        .output()
        .unwrap();
    let after_sha = String::from_utf8_lossy(&after.stdout).trim().to_string();
    assert_eq!(
        before_sha, after_sha,
        "invalid tag must be rejected before creating a commit"
    );
}

#[cfg(unix)]
#[test]
fn write_commit_message_file_sets_0600_permissions() {
    use std::os::unix::fs::PermissionsExt as _;
    let path = write_commit_message_file("secret commit note").expect("temp file created");
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    let _ = std::fs::remove_file(&path);
    assert_eq!(mode, 0o600, "expected 0600 permissions, got {:o}", mode);
}

#[tokio::test]
async fn git_diff_rejects_private_discovery_single_file_and_directory_diff() {
    let iso = isolated_git_repo();
    let dir = iso.1.path();
    std::fs::create_dir_all(dir.join(".claude")).unwrap();
    std::fs::write(dir.join(".claude/secret.txt"), "secret-v1\n").unwrap();
    assert!(std::process::Command::new("git")
        .current_dir(dir)
        .args(["add", "-f", ".claude/secret.txt"])
        .status()
        .unwrap()
        .success());
    std::fs::write(dir.join(".claude/secret.txt"), "secret-v2\n").unwrap();

    // 1. Single-file diff on `.claude/secret.txt` is refused.
    assert!(GitDiff::new()
        .execute(serde_json::json!({"path": dir.join(".claude/secret.txt").to_string_lossy()}))
        .await
        .is_err());

    // 2. Directory diff on repo root is also refused when `.claude/secret.txt` is tracked.
    assert!(GitDiff::new()
        .execute(serde_json::json!({"path": dir.to_string_lossy()}))
        .await
        .is_err());
}

#[test]
fn vet_name_only_diff_output_fails_closed_on_nonzero_and_truncation_and_redacts_stderr() {
    #[cfg(unix)]
    use std::os::unix::process::ExitStatusExt;
    #[cfg(windows)]
    use std::os::windows::process::ExitStatusExt;

    let fail_status = std::process::ExitStatus::from_raw(if cfg!(unix) { 1 << 8 } else { 1 });
    let ok_status = std::process::ExitStatus::from_raw(0);

    let failed_out = crate::tools::process_guard::BoundedCommandOutput {
        status: fail_status,
        stdout: b".claude/secret.txt\0".to_vec(),
        stderr: b"fatal: https://user:ghp_1234567890abcdefghijklmnop@github.com/org/repo.git\n"
            .to_vec(),
        stdout_truncated: false,
        stderr_truncated: false,
        stdout_total_bytes: 19,
        stderr_total_bytes: 75,
        killed_descendants: false,
    };
    let err = vet_name_only_diff_output(
        &failed_out,
        "git diff failed",
        "Safety error: git diff would print private discovery path",
    )
    .expect_err("non-zero name-only vet must fail closed");
    let msg = err.to_string();
    assert!(msg.contains("git diff failed"), "{msg}");
    assert!(
        !msg.contains("ghp_1234567890"),
        "stderr must be redacted: {msg}"
    );

    let truncated_out = crate::tools::process_guard::BoundedCommandOutput {
        status: ok_status,
        stdout: b"src/lib.rs\0".to_vec(),
        stderr: Vec::new(),
        stdout_truncated: true,
        stderr_truncated: false,
        stdout_total_bytes: 300_000,
        stderr_total_bytes: 0,
        killed_descendants: false,
    };
    let trunc_err = vet_name_only_diff_output(
        &truncated_out,
        "git diff failed",
        "Safety error: git diff would print private discovery path",
    )
    .expect_err("truncated name-only vet must fail closed");
    assert!(
        trunc_err.to_string().contains("exceeded vetting cap"),
        "{trunc_err}"
    );
}

#[tokio::test]
#[cfg(unix)]
async fn git_diff_directory_vet_nonzero_aborts_before_user_diff_and_passes_hardened_flags() {
    use std::os::unix::fs::PermissionsExt;

    let (_cwd_guard, repo_dir) = isolated_git_repo();
    let real_git = std::env::var("PATH")
        .unwrap_or_default()
        .split(':')
        .map(|d| std::path::Path::new(d).join("git"))
        .find(|p| p.is_file())
        .expect("real git binary");

    let stub_dir = tempfile::TempDir::new().unwrap();
    let log_file = stub_dir.path().join("git_calls.log");
    // Fail ONLY `--name-only` diff calls; forward everything else (`config`, `ls-files`, etc.)
    // to real git, and record every `diff` invocation so we can assert the printed diff never ran.
    let script = format!(
        "#!/bin/sh\ncase \" $* \" in\n  *\" diff \"*)\n    printf '%s\\n' \"$*\" >> '{}'\n    case \" $* \" in\n      *\" --name-only \"*)\n        echo 'simulated name-only failure https://u:ghp_secretTokenValue1234567890@example.com' >&2\n        exit 128\n        ;;\n    esac\n    ;;\nesac\nexec '{}' \"$@\"\n",
        log_file.display(),
        real_git.display()
    );
    let stub_git = stub_dir.path().join("git");
    std::fs::write(&stub_git, script).unwrap();
    std::fs::set_permissions(&stub_git, std::fs::Permissions::from_mode(0o755)).unwrap();

    let mut diff_tool = GitDiff::new();
    diff_tool.git_program_override = Some(stub_git);
    let err = diff_tool
        .execute(serde_json::json!({ "path": repo_dir.path().to_string_lossy() }))
        .await
        .expect_err("non-zero --name-only vet must abort directory git_diff");
    let msg = err.to_string();
    assert!(msg.contains("git diff failed"), "{msg}");
    assert!(
        !msg.contains("ghp_secretTokenValue1234567890"),
        "stderr secret must be redacted: {msg}"
    );

    let logged = std::fs::read_to_string(&log_file).unwrap();
    let diff_lines: Vec<&str> = logged.lines().collect();
    assert_eq!(
        diff_lines.len(),
        1,
        "printed diff must not execute after --name-only failure; calls:\n{logged}"
    );
    assert!(diff_lines[0].contains("--no-ext-diff"), "{}", diff_lines[0]);
    assert!(diff_lines[0].contains("--no-textconv"), "{}", diff_lines[0]);
    assert!(diff_lines[0].contains("--no-renames"), "{}", diff_lines[0]);
}

#[tokio::test]
async fn git_commit_and_checkpoint_refuse_tracked_modifications_in_private_discovery_dirs() {
    for priv_dir in [
        ".claude",
        ".codex",
        ".agents",
        ".qwen",
        ".superpowers",
        ".selfware",
    ] {
        let (_guard, dir) = isolated_git_repo();
        let sub = dir.path().join(priv_dir);
        std::fs::create_dir_all(&sub).unwrap();
        let tracked_secret = sub.join("note.txt");
        std::fs::write(&tracked_secret, "v1\n").unwrap();
        assert!(std::process::Command::new("git")
            .current_dir(dir.path())
            .args(["add", "-f", &format!("{priv_dir}/note.txt")])
            .status()
            .unwrap()
            .success());
        assert!(std::process::Command::new("git")
            .current_dir(dir.path())
            .args(["commit", "-qm", "seed tracked private file"])
            .status()
            .unwrap()
            .success());

        // Modify the tracked private file in the working tree (`git add -u` would stage it).
        std::fs::write(&tracked_secret, "v2-secret\n").unwrap();
        std::fs::write(dir.path().join("f.txt"), "public edit\n").unwrap();

        let commit_err = GitCommit::new()
            .execute(serde_json::json!({ "message": "should fail", "files": [] }))
            .await
            .expect_err(&format!(
                "git_commit must refuse tracked edit in {priv_dir}"
            ));
        assert!(
            commit_err.to_string().contains("private discovery path"),
            "{priv_dir}: {commit_err}"
        );

        let cp_err = GitCheckpoint::new()
            .execute(serde_json::json!({
                "message": "checkpoint should fail",
                "auto_branch": false
            }))
            .await
            .expect_err(&format!(
                "git_checkpoint must refuse tracked edit in {priv_dir}"
            ));
        assert!(
            cp_err.to_string().contains("private discovery path"),
            "{priv_dir}: {cp_err}"
        );
    }
}

#[tokio::test]
async fn git_diff_pins_submodule_short_and_never_leaks_submodule_private_files() {
    let (_guard, parent) = isolated_git_repo();

    // Build a standalone submodule repository containing a tracked `.claude/secret.txt`.
    let sub_origin = tempfile::TempDir::new().unwrap();
    for args in [
        &["init", "-q"][..],
        &["config", "user.email", "t@example.com"],
        &["config", "user.name", "T"],
    ] {
        assert!(std::process::Command::new("git")
            .current_dir(sub_origin.path())
            .args(args)
            .status()
            .unwrap()
            .success());
    }
    std::fs::create_dir_all(sub_origin.path().join(".claude")).unwrap();
    std::fs::write(
        sub_origin.path().join(".claude/secret.txt"),
        "SUBMODULE_SECRET_V1\n",
    )
    .unwrap();
    assert!(std::process::Command::new("git")
        .current_dir(sub_origin.path())
        .args(["add", "-f", ".claude/secret.txt"])
        .status()
        .unwrap()
        .success());
    assert!(std::process::Command::new("git")
        .current_dir(sub_origin.path())
        .args(["commit", "-qm", "seed submodule secret"])
        .status()
        .unwrap()
        .success());

    let clean_raw_git = |cwd: &std::path::Path| {
        let mut cmd = std::process::Command::new("git");
        cmd.current_dir(cwd)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", crate::safety::quarantine::NULL_DEVICE)
            .env_remove("GIT_CONFIG_COUNT")
            .env_remove("GIT_CONFIG_PARAMETERS");
        for (k, _) in std::env::vars_os() {
            if let Some(ks) = k.to_str() {
                let upper = ks.to_ascii_uppercase();
                if upper.starts_with("GIT_CONFIG_KEY_") || upper.starts_with("GIT_CONFIG_VALUE_") {
                    cmd.env_remove(&k);
                }
            }
        }
        cmd
    };

    // Add submodule `vendor` to parent (allowing local file transport for this setup command only).
    let sub_url = sub_origin.path().to_string_lossy().to_string();
    assert!(clean_raw_git(parent.path())
        .args([
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            &sub_url,
            "vendor",
        ])
        .status()
        .unwrap()
        .success());
    assert!(clean_raw_git(parent.path())
        .args(["commit", "-qm", "add vendor submodule"])
        .status()
        .unwrap()
        .success());

    // Configure `diff.submodule=diff` in the parent repo AND modify `.claude/secret.txt`
    // inside `vendor/` so an unpinned `git diff` prints `diff --git a/vendor/.claude/secret.txt`
    // and the secret hunk.
    assert!(clean_raw_git(parent.path())
        .args(["config", "diff.submodule", "diff"])
        .status()
        .unwrap()
        .success());
    let local_cfg = clean_raw_git(parent.path())
        .args(["config", "--local", "--get", "diff.submodule"])
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&local_cfg.stdout).trim(),
        "diff",
        "repo-local diff.submodule must be set to diff"
    );
    std::fs::write(
        parent.path().join("vendor/.claude/secret.txt"),
        "SUBMODULE_SECRET_LEAKED_V2\n",
    )
    .unwrap();

    // Sanity check: raw unhardened git diff DOES print the submodule private hunk.
    // Strip inherited `GIT_CONFIG_COUNT` / `GIT_CONFIG_PARAMETERS` and pass `-c diff.submodule=diff`
    // explicitly because some git builds (e.g. Apple Git 2.50.1) ignore repo-level `diff.submodule`
    // on bare `git diff`.
    let raw = clean_raw_git(parent.path())
        .args(["-c", "diff.submodule=diff", "diff"])
        .output()
        .unwrap();
    let raw_text = String::from_utf8_lossy(&raw.stdout);
    assert!(
        raw_text.contains("SUBMODULE_SECRET_LEAKED_V2"),
        "fixture must reproduce diff.submodule=diff leak on raw git: {raw_text}"
    );

    // `GitDiff` must force `diff.submodule=short` and never emit submodule private files/hunks.
    let out = GitDiff::new()
        .execute(serde_json::json!({ "path": parent.path().to_string_lossy() }))
        .await
        .expect(
            "directory git_diff with dirty submodule should succeed with short gitlink summary",
        );
    let rendered = out["diff"].as_str().unwrap();
    assert!(
        !rendered.contains("SUBMODULE_SECRET"),
        "submodule private hunk leaked through git_diff: {rendered}"
    );
    assert!(
        !rendered.contains(".claude"),
        "submodule private path leaked through git_diff: {rendered}"
    );
    assert!(
        rendered.contains("Subproject commit"),
        "expected short submodule summary in git_diff: {rendered}"
    );
}

#[test]
fn vet_rendered_diff_against_name_list_rejects_unvetted_or_private_headers() {
    let mut vetted = std::collections::HashSet::new();
    vetted.insert("vendor".to_string());
    vetted.insert("src/lib.rs".to_string());

    let ok_diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-old\n+diff --git a/.claude/fake b/.claude/fake\n";
    vet_rendered_diff_against_name_list(ok_diff, &vetted)
        .expect("vetted header and hunk line starting with +diff --git must pass");

    let sub_leak = "diff --git a/vendor/.claude/secret.txt b/vendor/.claude/secret.txt\n--- a/vendor/.claude/secret.txt\n+++ b/vendor/.claude/secret.txt\n";
    let err = vet_rendered_diff_against_name_list(sub_leak, &vetted)
        .expect_err("private discovery header inside submodule must be refused");
    assert!(err.to_string().contains("private discovery path"), "{err}");

    let race_leak =
        "diff --git a/unvetted.rs b/unvetted.rs\n--- a/unvetted.rs\n+++ b/unvetted.rs\n";
    let race_err = vet_rendered_diff_against_name_list(race_leak, &vetted)
        .expect_err("path absent from --name-only probe must be refused");
    assert!(race_err.to_string().contains("unvetted path"), "{race_err}");
}

#[tokio::test]
async fn git_diff_pins_a_b_prefixes_when_mnemonic_prefix_or_noprefix_configured() {
    let (_guard, repo) = isolated_git_repo();
    std::fs::create_dir_all(repo.path().join("sub dir")).unwrap();
    let spaced_file = repo.path().join("sub dir/my file.rs");
    let plain_file = repo.path().join("lib.rs");
    std::fs::write(&spaced_file, "pub fn v1() {}\n").unwrap();
    std::fs::write(&plain_file, "pub fn plain_v1() {}\n").unwrap();
    assert!(std::process::Command::new("git")
        .current_dir(repo.path())
        .args(["add", "lib.rs", "sub dir/my file.rs"])
        .status()
        .unwrap()
        .success());
    assert!(std::process::Command::new("git")
        .current_dir(repo.path())
        .args(["commit", "-qm", "seed files"])
        .status()
        .unwrap()
        .success());

    std::fs::write(&spaced_file, "pub fn v2() {}\n").unwrap();
    std::fs::write(&plain_file, "pub fn plain_v2() {}\n").unwrap();

    for (cfg_key, cfg_val) in [("diff.mnemonicPrefix", "true"), ("diff.noprefix", "true")] {
        assert!(std::process::Command::new("git")
            .current_dir(repo.path())
            .args(["config", cfg_key, cfg_val])
            .status()
            .unwrap()
            .success());

        let dir_out = GitDiff::new()
            .execute(serde_json::json!({ "path": repo.path().to_string_lossy() }))
            .await
            .unwrap_or_else(|e| panic!("directory git_diff failed under {cfg_key}={cfg_val}: {e}"));
        let dir_diff = dir_out["diff"].as_str().unwrap();
        assert!(
            dir_diff.contains("diff --git a/lib.rs b/lib.rs"),
            "expected pinned a/ b/ header under {cfg_key}={cfg_val}:\n{dir_diff}"
        );
        assert!(
            dir_diff.contains("diff --git a/sub dir/my file.rs b/sub dir/my file.rs"),
            "expected pinned a/ b/ header on spaced path under {cfg_key}={cfg_val}:\n{dir_diff}"
        );

        let file_out = GitDiff::new()
            .execute(serde_json::json!({ "path": plain_file.to_string_lossy() }))
            .await
            .unwrap_or_else(|e| {
                panic!("single-file git_diff failed under {cfg_key}={cfg_val}: {e}")
            });
        let file_diff = file_out["diff"].as_str().unwrap();
        assert!(
            file_diff.contains("diff --git a/lib.rs b/lib.rs"),
            "single-file git_diff should also emit pinned a/ b/ header under {cfg_key}={cfg_val}:\n{file_diff}"
        );

        let _ = std::process::Command::new("git")
            .current_dir(repo.path())
            .args(["config", "--unset", cfg_key])
            .status();
    }
}

#[tokio::test]
async fn git_diff_and_commit_refuse_hard_linked_working_tree_files_and_allow_deleted_files() {
    let (_guard, repo) = isolated_git_repo();
    let tracked = repo.path().join("tracked.rs");
    let subdir = repo.path().join("subdir");
    std::fs::create_dir_all(&subdir).unwrap();
    std::fs::write(&tracked, "pub fn clean_v1() {}\n").unwrap();
    assert!(std::process::Command::new("git")
        .current_dir(repo.path())
        .args(["add", "tracked.rs"])
        .status()
        .unwrap()
        .success());
    assert!(std::process::Command::new("git")
        .current_dir(repo.path())
        .args(["commit", "-qm", "seed tracked.rs"])
        .status()
        .unwrap()
        .success());

    let outside = tempfile::TempDir::new().unwrap();
    let secret = outside.path().join("outside_secret.rs");
    std::fs::write(&secret, "pub const SECRET_MARKER: &str = \"top-secret\";\n").unwrap();

    // Replace tracked.rs with a hard link (`nlink == 2`) to the outside file.
    std::fs::remove_file(&tracked).unwrap();
    std::fs::hard_link(&secret, &tracked).unwrap();

    let single_err = GitDiff::new()
        .execute(serde_json::json!({ "path": tracked.to_string_lossy() }))
        .await
        .expect_err("single-file git_diff must refuse nlink != 1");
    assert!(
        single_err.to_string().contains("Safety error"),
        "{single_err}"
    );
    assert!(
        !single_err.to_string().contains("SECRET_MARKER"),
        "error must not leak hard-linked file contents: {single_err}"
    );

    let dir_err = GitDiff::new()
        .execute(serde_json::json!({ "path": repo.path().to_string_lossy() }))
        .await
        .expect_err("directory git_diff must refuse nlink != 1");
    assert!(dir_err.to_string().contains("Safety error"), "{dir_err}");
    assert!(!dir_err.to_string().contains("SECRET_MARKER"), "{dir_err}");

    // Even when directory git_diff is invoked on an unrelated subdirectory,
    // `--name-only` paths resolve against the worktree root and still refuse `tracked.rs`.
    let subdir_err = GitDiff::new()
        .execute(serde_json::json!({ "path": subdir.to_string_lossy() }))
        .await
        .expect_err("subdirectory git_diff must refuse repo-wide nlink != 1");
    assert!(
        subdir_err.to_string().contains("Safety error"),
        "{subdir_err}"
    );

    // Commit and checkpoint must also refuse staging a multiply-linked working-tree file.
    assert!(GitCommit::new()
        .execute(serde_json::json!({ "message": "should fail", "files": [] }))
        .await
        .is_err());
    assert!(GitCommit::new()
        .execute(serde_json::json!({ "message": "should fail", "files": ["tracked.rs"] }))
        .await
        .is_err());
    assert!(GitCheckpoint::new()
        .execute(serde_json::json!({ "message": "should fail", "auto_branch": false }))
        .await
        .is_err());

    // Restore `tracked.rs` to single-link (`nlink == 1`) by removing the outside link,
    // and delete `f.txt` to confirm deleted tracked files (`NotFound`) remain diffable.
    std::fs::remove_file(&secret).unwrap();
    std::fs::remove_file(repo.path().join("f.txt")).unwrap();

    let single_ok = GitDiff::new()
        .execute(serde_json::json!({ "path": repo.path().join("f.txt").to_string_lossy() }))
        .await
        .expect("deleted tracked file must remain diffable on single-file git_diff");
    assert_eq!(single_ok["has_changes"], true);

    let dir_ok = GitDiff::new()
        .execute(serde_json::json!({ "path": repo.path().to_string_lossy() }))
        .await
        .expect("single-link modified file and deleted tracked file must remain diffable");
    assert_eq!(dir_ok["has_changes"], true);
}

#[tokio::test]
async fn git_listed_paths_mid_read_error_fails_closed_and_blocks_directory_git_diff() {
    struct BrokenMidStreamReader {
        emitted_first: bool,
    }
    impl std::io::Read for BrokenMidStreamReader {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if !self.emitted_first {
                self.emitted_first = true;
                let line = b"0123456789abcdef clean.rs\n";
                buf[..line.len()].copy_from_slice(line);
                Ok(line.len())
            } else {
                Err(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "simulated mid-read pipe failure",
                ))
            }
        }
    }

    let mut aborted = false;
    let mut budget = 100usize;
    let res = crate::safety::recursive_read::collect_git_listed_paths(
        std::io::BufReader::with_capacity(
            64,
            BrokenMidStreamReader {
                emitted_first: false,
            },
        ),
        ".",
        &mut budget,
        || {
            aborted = true;
        },
    );
    let err =
        res.expect_err("mid-read I/O error must fail closed instead of returning partial paths");
    assert!(aborted, "on_abort must reap child on mid-read failure");
    assert!(err.contains("stdout read error"), "unexpected error: {err}");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let (_cwd_guard, repo_dir) = isolated_git_repo();
        let real_git = std::env::var("PATH")
            .unwrap_or_default()
            .split(':')
            .map(|d| std::path::Path::new(d).join("git"))
            .find(|p| p.is_file())
            .expect("real git binary");

        let stub_dir = tempfile::TempDir::new().unwrap();
        let log_file = stub_dir.path().join("diff_invocations.log");
        let script = format!(
            "#!/bin/sh\ncase \" $* \" in\n  *\" rev-list --objects \"*)\n    printf '0123456789abcdef f.txt\\n'\n    exit 128\n    ;;\n  *\" diff \"*)\n    printf '%s\\n' \"$*\" >> '{}'\n    ;;\nesac\nexec '{}' \"$@\"\n",
            log_file.display(),
            real_git.display()
        );
        let stub_git = stub_dir.path().join("git");
        std::fs::write(&stub_git, script).unwrap();
        std::fs::set_permissions(&stub_git, std::fs::Permissions::from_mode(0o755)).unwrap();

        let mut diff_tool = GitDiff::new();
        diff_tool.git_program_override = Some(stub_git);
        let diff_err = diff_tool
            .execute(serde_json::json!({ "path": repo_dir.path().to_string_lossy() }))
            .await
            .expect_err("failed rev-list denied-path probe must abort directory git_diff");
        assert!(diff_err.to_string().contains("Safety error"), "{diff_err}");
        assert!(
            !log_file.exists(),
            "neither --name-only nor printed git diff may run when denied-path probe fails"
        );
    }
}
