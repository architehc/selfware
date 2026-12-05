#![allow(dead_code, unused_imports, unused_variables)]
//! Built-in hook presets for common workflows.
//!
//! These are convenience constructors for frequently used hook configurations.

use super::{HookConfig, HookEvent};

/// Create a format-on-save hook that runs `cargo fmt` after file_write/file_edit.
pub fn format_on_save_rust() -> HookConfig {
    HookConfig {
        event: HookEvent::PostToolUse,
        command: "cargo fmt -- {path}".to_string(),
        match_tools: vec!["file_write".to_string(), "file_edit".to_string()],
        timeout_secs: 30,
    }
}

/// Create a lint-after-edit hook that runs `cargo clippy` after file changes.
pub fn lint_after_edit_rust() -> HookConfig {
    HookConfig {
        event: HookEvent::PostToolUse,
        command: "out=$(cargo clippy --quiet -- -D warnings 2>&1); rc=$?; printf '%s\\n' \"$out\" | head -20; exit $rc".to_string(),
        match_tools: vec!["file_write".to_string(), "file_edit".to_string()],
        timeout_secs: 60,
    }
}

/// Create a test-on-stop hook that runs `cargo test` when the agent finishes.
pub fn test_on_stop_rust() -> HookConfig {
    HookConfig {
        event: HookEvent::Stop,
        command:
            "out=$(cargo test --quiet 2>&1); rc=$?; printf '%s\\n' \"$out\" | tail -5; exit $rc"
                .to_string(),
        match_tools: vec![],
        timeout_secs: 120,
    }
}

/// Create an auto-commit hook for file changes.
pub fn auto_commit() -> HookConfig {
    HookConfig {
        event: HookEvent::PostToolUse,
        command: "git add -- {path} && git commit -m '[selfware] auto-commit: {tool} {path}'"
            .to_string(),
        match_tools: vec!["file_write".to_string(), "file_edit".to_string()],
        timeout_secs: 15,
    }
}

/// Create a Python format-on-save hook.
pub fn format_on_save_python() -> HookConfig {
    HookConfig {
        event: HookEvent::PostToolUse,
        command: "if command -v ruff >/dev/null 2>&1; then ruff format -- {path}; elif command -v black >/dev/null 2>&1; then black -- {path}; else echo 'neither ruff nor black found' >&2; exit 127; fi"
            .to_string(),
        match_tools: vec!["file_write".to_string(), "file_edit".to_string()],
        timeout_secs: 15,
    }
}

/// Create a Node.js format-on-save hook.
pub fn format_on_save_node() -> HookConfig {
    HookConfig {
        event: HookEvent::PostToolUse,
        command: "npx prettier --write -- {path}".to_string(),
        match_tools: vec!["file_write".to_string(), "file_edit".to_string()],
        timeout_secs: 15,
    }
}

#[cfg(test)]
#[path = "../../tests/unit/hooks/builtin/builtin_test.rs"]
mod tests;

#[cfg(test)]
mod auto_commit_quoting_regression_tests {
    use super::*;
    use crate::hooks::{HookAction, HookContext};

    #[test]
    fn test_auto_commit_and_format_hooks_include_double_dash_and_safe_quoting() {
        let hook = auto_commit();
        assert!(
            hook.command.contains("git add -- {path}"),
            "auto_commit must pass `--` before file operands: {}",
            hook.command
        );
        assert!(
            !hook.command.contains("\"[selfware]"),
            "auto_commit must not wrap {{tool}}/{{path}} inside double quotes: {}",
            hook.command
        );
        assert!(
            hook.command
                .contains("git commit -m '[selfware] auto-commit: {tool} {path}'"),
            "auto_commit must quote -m safely without --no-verify or || true: {}",
            hook.command
        );
        for preset in [
            lint_after_edit_rust(),
            test_on_stop_rust(),
            auto_commit(),
            format_on_save_python(),
            format_on_save_node(),
        ] {
            assert!(
                !preset.command.contains("|| true") && !preset.command.contains("--no-verify"),
                "builtin preset must not mask exit codes with || true or bypass hooks with --no-verify: {}",
                preset.command
            );
        }

        assert!(format_on_save_rust().command.contains("-- {path}"));
        assert!(format_on_save_python()
            .command
            .contains("ruff format -- {path}"));
        assert!(format_on_save_python().command.contains("black -- {path}"));
        assert!(format_on_save_node().command.contains("-- {path}"));
    }

    #[tokio::test]
    async fn test_auto_commit_executes_safely_with_spaces_and_metacharacters_in_path() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();

        use crate::safety::process_env::SanitizedEnvExt;
        for args in [
            &["init", "-q"][..],
            &["config", "user.email", "test@example.com"][..],
            &["config", "user.name", "Test User"][..],
        ] {
            let status = std::process::Command::new("git")
                .sanitized_env()
                .args(args)
                .current_dir(&repo)
                .status()
                .unwrap();
            assert!(status.success());
        }

        let sentinel = dir.path().join("injected_sentinel");
        let tricky_rel = format!(
            "dir with spaces/file $(touch {}) `id` 'quote'.rs",
            sentinel.display()
        );
        let tricky_full = repo.join(&tricky_rel);
        std::fs::create_dir_all(tricky_full.parent().unwrap()).unwrap();
        std::fs::write(&tricky_full, "fn main() {}\n").unwrap();

        let args_json = serde_json::json!({ "path": tricky_rel }).to_string();
        let ctx = HookContext::post_tool("file_write", &args_json, true, "ok");
        let root = crate::tools::workspace_root::WorkspaceRoot::fixed(repo.clone());

        let action =
            crate::hooks::shell_handler::execute_hook_in_root(&auto_commit(), &ctx, &root).await;
        assert!(matches!(action, HookAction::Continue));
        assert!(
            !sentinel.exists(),
            "shell metacharacters in path must not be evaluated"
        );

        let log_out = std::process::Command::new("git")
            .sanitized_env()
            .args(["log", "-1", "--pretty=%s"])
            .current_dir(&repo)
            .output()
            .unwrap();
        let subject = String::from_utf8_lossy(&log_out.stdout);
        assert!(
            subject.trim().contains(&tricky_rel),
            "commit subject should contain literal path, got: {subject}"
        );
        assert!(
            !subject.contains("--no-verify") && !subject.contains("|| true"),
            "git flags and fallback must not leak into commit message, got: {subject}"
        );
    }

    #[tokio::test]
    #[cfg(unix)]
    async fn test_auto_commit_respects_pre_commit_hooks_and_surfaces_empty_index_failure() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();

        use crate::safety::process_env::SanitizedEnvExt;
        for args in [
            &["init", "-q"][..],
            &["config", "user.email", "test@example.com"][..],
            &["config", "user.name", "Test User"][..],
        ] {
            let status = std::process::Command::new("git")
                .sanitized_env()
                .args(args)
                .current_dir(&repo)
                .status()
                .unwrap();
            assert!(status.success());
        }

        // Install a failing pre-commit hook: without `--no-verify`, the expanded
        // command itself fails under standard git hook execution (`sh -c`).
        // (`execute_hook_in_root` intentionally sets `core.hooksPath=/dev/null`
        // via `apply_shell_git_env` so untrusted repo `.git/hooks` cannot run
        // arbitrary code during agent hooks.)
        let hooks_dir = repo.join(".git").join("hooks");
        std::fs::create_dir_all(&hooks_dir).unwrap();
        let pre_commit = hooks_dir.join("pre-commit");
        std::fs::write(&pre_commit, "#!/bin/sh\nexit 1\n").unwrap();
        std::fs::set_permissions(&pre_commit, std::fs::Permissions::from_mode(0o755)).unwrap();

        let file_path = repo.join("a.rs");
        std::fs::write(&file_path, "pub fn a() {}\n").unwrap();
        let raw_cmd = auto_commit()
            .command
            .replace("{path}", "'a.rs'")
            .replace("{tool}", "file_write");
        let direct_status = std::process::Command::new("sh")
            .sanitized_env()
            .args(["-c", &raw_cmd])
            .current_dir(&repo)
            .status()
            .unwrap();
        assert!(
            !direct_status.success(),
            "failing pre-commit hook must NOT be bypassed by --no-verify in auto_commit command"
        );
        std::fs::remove_file(&pre_commit).unwrap();

        let args_json = serde_json::json!({ "path": "a.rs" }).to_string();
        let ctx = HookContext::post_tool("file_write", &args_json, true, "ok");
        let root = crate::tools::workspace_root::WorkspaceRoot::fixed(repo.clone());

        let committed =
            crate::hooks::shell_handler::execute_hook_in_root(&auto_commit(), &ctx, &root).await;
        assert!(
            matches!(committed, HookAction::Continue),
            "clean commit should succeed, got: {committed:?}"
        );

        let log_out = std::process::Command::new("git")
            .sanitized_env()
            .args(["log", "-1", "--pretty=%s"])
            .current_dir(&repo)
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&log_out.stdout).trim(),
            "[selfware] auto-commit: file_write a.rs"
        );

        // Re-running with no changes (empty index) causes `git commit` to exit non-zero;
        // without `|| true`, execute_hook_in_root reports HookAction::Error honestly.
        let second =
            crate::hooks::shell_handler::execute_hook_in_root(&auto_commit(), &ctx, &root).await;
        assert!(
            matches!(second, HookAction::Error { .. }),
            "empty-index git commit failure must surface HookAction::Error instead of Continue, got: {second:?}"
        );
    }

    #[tokio::test]
    async fn test_builtin_pipeline_wrappers_preserve_nonzero_exit_codes() {
        let dir = tempfile::tempdir().unwrap();
        let root = crate::tools::workspace_root::WorkspaceRoot::fixed(dir.path().to_path_buf());
        // Verify lint_after_edit_rust & test_on_stop_rust fail honestly in a directory without Cargo.toml
        // (previously `cargo clippy ... 2>&1 | head -20` and `cargo test ... 2>&1 | tail -5` exited 0!).
        let post_ctx = HookContext::post_tool("file_write", r#"{"path":"a.rs"}"#, true, "ok");
        let lint_res = crate::hooks::shell_handler::execute_hook_in_root(
            &lint_after_edit_rust(),
            &post_ctx,
            &root,
        )
        .await;
        assert!(
            matches!(lint_res, HookAction::Error { .. }),
            "failing cargo clippy must not be masked to Continue by head -20: {lint_res:?}"
        );

        let test_res = crate::hooks::shell_handler::execute_hook_in_root(
            &test_on_stop_rust(),
            &HookContext::stop(),
            &root,
        )
        .await;
        assert!(
            matches!(test_res, HookAction::Error { .. }),
            "failing cargo test must not be masked to Continue by tail -5: {test_res:?}"
        );
    }
}
