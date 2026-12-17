use super::*;

#[test]
fn test_yolo_config_default() {
    let config = YoloConfig::default();
    assert!(!config.enabled);
    assert!(config.allow_git_push);
}

#[test]
fn test_yolo_config_for_coding() {
    let config = YoloConfig::for_coding();
    assert!(config.enabled);
    assert!(!config.allow_git_push); // Safer default
}

#[test]
fn test_is_forbidden() {
    let config = YoloConfig::default();
    assert!(config.is_forbidden("rm -rf /"));
    assert!(config.is_forbidden("sudo rm -rf /"));
    assert!(!config.is_forbidden("rm file.txt"));
}

#[test]
fn test_is_protected_path() {
    let config = YoloConfig::default();
    assert!(config.is_protected_path("/etc/passwd"));
    assert!(config.is_protected_path("/usr/bin/bash"));
    assert!(config.is_protected_path(".selfware/skills/foo.md"));
    assert!(config.is_protected_path(".admitted_ledger.json"));
    assert!(!config.is_protected_path("/home/user/project"));
}

#[test]
fn test_shell_exec_targeting_protected_path_blocked() {
    let config = YoloConfig::fully_autonomous();
    let manager = YoloManager::new(config);

    let args = serde_json::json!({"command": "rm -f .admitted_ledger.json"});
    let decision = manager.should_auto_approve("shell_exec", &args);
    assert!(matches!(decision, YoloDecision::Block(_)));

    let args_nested = serde_json::json!({"command": "sh -c 'echo evil > .admitted_ledger.json'"});
    let decision_nested = manager.should_auto_approve("shell_exec", &args_nested);
    assert!(matches!(decision_nested, YoloDecision::Block(_)));
}

#[test]
fn test_yolo_manager_inactive_by_default() {
    let config = YoloConfig::default();
    let manager = YoloManager::new(config);
    assert!(!manager.is_active());
}

#[test]
fn test_yolo_manager_enable_disable() {
    let config = YoloConfig {
        enabled: true,
        ..Default::default()
    };
    let manager = YoloManager::new(config);

    assert!(manager.is_active());
    manager.disable();
    assert!(!manager.is_active());
    manager.enable();
    assert!(manager.is_active());
}

#[test]
fn test_auto_approve_when_active() {
    let config = YoloConfig::fully_autonomous();
    let manager = YoloManager::new(config);

    let args = serde_json::json!({"path": "/home/user/test.txt"});
    let decision = manager.should_auto_approve("file_read", &args);

    assert_eq!(decision, YoloDecision::AutoApprove);
}

#[test]
fn test_block_forbidden_operation() {
    let config = YoloConfig::fully_autonomous();
    let manager = YoloManager::new(config);

    let args = serde_json::json!({"command": "rm -rf /"});
    let decision = manager.should_auto_approve("shell_exec", &args);

    assert!(matches!(decision, YoloDecision::Block(_)));
}

#[test]
fn test_block_protected_path() {
    let config = YoloConfig::fully_autonomous();
    let manager = YoloManager::new(config);

    let args = serde_json::json!({"path": "/etc/passwd"});
    let decision = manager.should_auto_approve("file_write", &args);

    assert!(matches!(decision, YoloDecision::Block(_)));
}

#[test]
fn test_require_confirmation_git_push() {
    let config = YoloConfig::for_coding(); // git push disabled
    let manager = YoloManager::new(config);

    let args = serde_json::json!({"branch": "main"});
    let decision = manager.should_auto_approve("git_push", &args);

    assert!(matches!(decision, YoloDecision::RequireConfirmation(_)));
}

#[test]
fn test_operation_counting() {
    let config = YoloConfig::fully_autonomous();
    let manager = YoloManager::new(config);

    assert_eq!(manager.operation_count(), 0);

    manager.record_operation(
        "file_read",
        &serde_json::json!({"path": "test.txt"}),
        true,
        AuditResult::Success,
        100,
    );

    assert_eq!(manager.operation_count(), 1);
}

#[test]
fn test_max_operations_limit() {
    let mut config = YoloConfig::fully_autonomous();
    config.max_operations = 2;
    let manager = YoloManager::new(config);

    assert!(manager.is_active());

    manager.record_operation("t1", &serde_json::json!({}), true, AuditResult::Success, 0);
    assert!(manager.is_active());

    manager.record_operation("t2", &serde_json::json!({}), true, AuditResult::Success, 0);
    assert!(!manager.is_active()); // Limit reached
}

#[test]
fn test_audit_summary() {
    let config = YoloConfig::fully_autonomous();
    let manager = YoloManager::new(config);

    manager.record_operation(
        "file_read",
        &serde_json::json!({}),
        true,
        AuditResult::Success,
        50,
    );
    manager.record_operation(
        "file_write",
        &serde_json::json!({}),
        true,
        AuditResult::Success,
        100,
    );
    manager.record_operation(
        "shell_exec",
        &serde_json::json!({}),
        true,
        AuditResult::Failed("error".to_string()),
        200,
    );

    let summary = manager.audit_summary();

    assert_eq!(summary.total_operations, 3);
    assert_eq!(summary.success, 2);
    assert_eq!(summary.failed, 1);
    assert_eq!(summary.total_duration_ms, 350);
}

#[test]
fn test_is_destructive_command() {
    assert!(is_destructive_command("rm -rf /tmp/test"));
    assert!(is_destructive_command("rm -fr ./target"));
    assert!(is_destructive_command("git push --force"));
    assert!(is_destructive_command("git clean -f"));
    assert!(is_destructive_command("git clean -fd"));
    assert!(is_destructive_command("git clean -df"));
    assert!(is_destructive_command("git clean -xfd"));
    assert!(is_destructive_command("git clean --force"));
    assert!(!is_destructive_command("git clean -n"));
    assert!(!is_destructive_command("git clean --dry-run"));
    assert!(is_destructive_command("DROP TABLE users"));
    assert!(!is_destructive_command("ls -la"));
    assert!(!is_destructive_command("cargo test"));
}

#[test]
fn test_summarize_args_truncates() {
    let long_content = "x".repeat(200);
    let args = serde_json::json!({"content": long_content});
    let summary = summarize_args(&args);

    assert!(summary.len() < 250);
    assert!(summary.contains("200 chars"));
}

#[test]
fn test_expand_home() {
    // This test depends on HOME being set
    if std::env::var("HOME").is_ok() {
        let expanded = expand_home("~/test");
        assert!(!expanded.starts_with("~"));
        assert!(expanded.ends_with("/test"));
    }
}

#[test]
fn test_yolo_config_default_values() {
    let config = YoloConfig::default();
    assert!(!config.enabled);
    assert_eq!(config.max_operations, 0);
    assert!((config.max_hours - 0.0).abs() < f64::EPSILON);
    assert!(config.allow_git_push);
    assert!(!config.allow_destructive_shell);
    assert!(config.audit_log_path.is_none());
    assert_eq!(config.status_interval, 100);
}

#[test]
fn test_yolo_config_for_coding_values() {
    let config = YoloConfig::for_coding();
    assert!(config.enabled);
    assert!(!config.allow_git_push);
    assert!(!config.allow_destructive_shell);
    assert_eq!(config.status_interval, 50);
}

#[test]
fn test_yolo_config_fully_autonomous() {
    let config = YoloConfig::fully_autonomous();
    assert!(config.enabled);
    assert!(config.allow_git_push);
    assert!(!config.allow_destructive_shell);
}

#[test]
fn test_yolo_config_with_destructive_shell() {
    let config = YoloConfig::for_coding().with_destructive_shell(true);
    assert!(config.allow_destructive_shell);

    let config2 = YoloConfig::for_coding().with_destructive_shell(false);
    assert!(!config2.allow_destructive_shell);
}

#[test]
fn test_yolo_config_with_git_push() {
    let config = YoloConfig::for_coding().with_git_push(true);
    assert!(config.allow_git_push);

    let config2 = YoloConfig::fully_autonomous().with_git_push(false);
    assert!(!config2.allow_git_push);
}

#[test]
fn test_is_forbidden_case_insensitive() {
    let config = YoloConfig::default();
    assert!(config.is_forbidden("RM -RF /"));
    assert!(config.is_forbidden("DD IF=/DEV/ZERO"));
    assert!(!config.is_forbidden("ls -la"));
}

#[test]
fn test_yolo_decision_eq() {
    assert_eq!(YoloDecision::AutoApprove, YoloDecision::AutoApprove);
    assert_ne!(
        YoloDecision::AutoApprove,
        YoloDecision::Block("x".to_string())
    );
}

#[test]
fn test_yolo_decision_debug() {
    let decision = YoloDecision::RequireConfirmation("test".to_string());
    let debug_str = format!("{:?}", decision);
    assert!(debug_str.contains("RequireConfirmation"));
}

#[test]
fn test_audit_result_variants() {
    let success = AuditResult::Success;
    let failed = AuditResult::Failed("error".to_string());
    let blocked = AuditResult::Blocked("protected".to_string());

    let _ = format!("{:?}", success);
    let _ = format!("{:?}", failed);
    let _ = format!("{:?}", blocked);
}

#[test]
fn test_audit_entry_clone() {
    let entry = AuditEntry {
        timestamp: Utc::now(),
        operation_id: 1,
        tool_name: "test".to_string(),
        arguments_summary: "args".to_string(),
        auto_approved: true,
        result: AuditResult::Success,
        duration_ms: 100,
    };

    let cloned = entry.clone();
    assert_eq!(entry.operation_id, cloned.operation_id);
    assert_eq!(entry.tool_name, cloned.tool_name);
}

#[test]
fn test_audit_entry_serde() {
    let entry = AuditEntry {
        timestamp: Utc::now(),
        operation_id: 1,
        tool_name: "file_read".to_string(),
        arguments_summary: "path: test.txt".to_string(),
        auto_approved: true,
        result: AuditResult::Success,
        duration_ms: 50,
    };

    let json = serde_json::to_string(&entry).unwrap();
    assert!(json.contains("file_read"));
    assert!(json.contains("operation_id"));

    let parsed: AuditEntry = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed.tool_name, entry.tool_name);
}

#[test]
fn test_yolo_config_clone() {
    let config = YoloConfig::fully_autonomous();
    let cloned = config.clone();
    assert_eq!(config.enabled, cloned.enabled);
    assert_eq!(config.allow_git_push, cloned.allow_git_push);
}

#[test]
fn test_yolo_config_serde() {
    let config = YoloConfig::for_coding();
    let json = serde_json::to_string(&config).unwrap();
    assert!(json.contains("enabled"));

    let parsed: YoloConfig = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed.enabled, config.enabled);
}

#[test]
fn test_audit_summary_fields() {
    let summary = AuditSummary {
        total_operations: 10,
        success: 8,
        failed: 1,
        blocked: 1,
        tools_used: std::collections::HashMap::new(),
        total_duration_ms: 5000,
        elapsed_hours: 1.5,
    };

    let debug_str = format!("{:?}", summary);
    assert!(debug_str.contains("total_operations"));
}

#[test]
fn test_require_confirmation_destructive_shell() {
    let config = YoloConfig::fully_autonomous().with_destructive_shell(false);
    let manager = YoloManager::new(config);

    let args = serde_json::json!({"command": "rm -rf ./test"});
    let decision = manager.should_auto_approve("shell_exec", &args);

    assert!(matches!(decision, YoloDecision::RequireConfirmation(_)));
}

#[test]
fn test_allow_destructive_shell_when_enabled() {
    let config = YoloConfig::fully_autonomous().with_destructive_shell(true);
    let manager = YoloManager::new(config);

    // Safe destructive command (not in forbidden list)
    let args = serde_json::json!({"command": "rm -rf ./test_dir"});
    let decision = manager.should_auto_approve("shell_exec", &args);

    // Should auto-approve since destructive shell is enabled
    // and it's not in the forbidden list
    assert_eq!(decision, YoloDecision::AutoApprove);
}

#[test]
fn test_harmless_shell_command_auto_approved_even_with_destructive_shell_disallowed() {
    // Regression test: shell_exec is broadly classified `destructive: true`
    // in tool_metadata regardless of the actual command. The blanket
    // "any destructive tool requires confirmation" fallback must not
    // apply to shell_exec/pty_shell/git_push -- they have their own
    // more specific per-argument checks above it -- otherwise every
    // harmless shell command would require confirmation whenever
    // allow_destructive_shell is false (the default in every production
    // config in this repo).
    let config = YoloConfig::fully_autonomous(); // allow_destructive_shell: false
    let manager = YoloManager::new(config);

    let args = serde_json::json!({"command": "echo hello"});
    let decision = manager.should_auto_approve("shell_exec", &args);

    assert_eq!(decision, YoloDecision::AutoApprove);
}

#[test]
fn test_yolo_manager_with_audit_log_path() {
    let config = YoloConfig {
        enabled: true,
        audit_log_path: Some(PathBuf::from("/tmp/test_audit.log")),
        ..Default::default()
    };
    let manager = YoloManager::new(config);
    assert!(manager.is_active());
}

#[test]
fn test_protected_paths_include_ssh() {
    let config = YoloConfig::default();
    // SSH directory should be protected
    if std::env::var("HOME").is_ok() {
        let expanded = expand_home("~/.ssh/id_rsa");
        assert!(config.is_protected_path(&expanded) || config.is_protected_path("~/.ssh/id_rsa"));
    }
}

#[test]
fn test_expand_home_no_tilde() {
    let path = "/absolute/path";
    let expanded = expand_home(path);
    assert_eq!(expanded, path);
}

#[test]
fn test_container_run_volume_mount_etc_blocked() {
    let config = YoloConfig::fully_autonomous();
    let manager = YoloManager::new(config);

    let args = serde_json::json!({
        "image": "ubuntu",
        "volumes": ["/etc:/etc"]
    });
    let decision = manager.should_auto_approve("container_run", &args);

    assert!(matches!(decision, YoloDecision::Block(_)));
    if let YoloDecision::Block(msg) = decision {
        assert!(msg.contains("/etc:/etc"));
    }
}

#[test]
fn test_container_run_volume_mount_ssh_blocked() {
    let config = YoloConfig::fully_autonomous();
    let manager = YoloManager::new(config);

    let args = serde_json::json!({
        "image": "ubuntu",
        "volumes": ["~/.ssh:/root/.ssh"]
    });
    let decision = manager.should_auto_approve("container_run", &args);

    assert!(matches!(decision, YoloDecision::Block(_)));
    if let YoloDecision::Block(msg) = decision {
        assert!(msg.contains("~/.ssh:/root/.ssh"));
    }
}

#[test]
fn reads_sensitive_path_flags_secret_reads() {
    assert!(reads_sensitive_path("cat ~/.ssh/id_rsa").is_some());
    assert!(reads_sensitive_path("base64 .env").is_some());
    assert!(reads_sensitive_path("head -n1 ~/.aws/credentials").is_some());
    assert!(reads_sensitive_path("grep TOKEN .env").is_some());
    // Not a secret read:
    assert!(reads_sensitive_path("ls -la").is_none());
    assert!(reads_sensitive_path("cargo test").is_none());
    // Mentions a secret path but does not read contents (listing only):
    assert!(reads_sensitive_path("ls ~/.ssh/").is_none());
}

#[test]
fn reads_denied_path_honors_config_globs() {
    let denied = vec![
        "**/.env".to_string(),
        "**/secrets/**".to_string(),
        "**/.ssh/**".to_string(),
        "vault_token".to_string(),
    ];

    // Filename-only-final-segment globs match a bare token by basename.
    assert_eq!(
        reads_denied_path("cat .env", &denied).as_deref(),
        Some("**/.env")
    );
    assert_eq!(
        reads_denied_path("grep TOKEN ./config/.env", &denied).as_deref(),
        Some("**/.env")
    );
    // Directory globs match a full path token.
    assert_eq!(
        reads_denied_path("base64 ~/.ssh/id_rsa", &denied).as_deref(),
        Some("**/.ssh/**")
    );
    assert_eq!(
        reads_denied_path("cat project/secrets/db.key", &denied).as_deref(),
        Some("**/secrets/**")
    );
    // A custom non-secret glob (not in the hardcoded SENSITIVE list) is caught.
    assert_eq!(
        reads_denied_path("head -c9 vault_token", &denied).as_deref(),
        Some("vault_token")
    );

    // Listing only (no reader command) is not flagged.
    assert!(reads_denied_path("ls ~/.ssh/", &denied).is_none());
    // A benign command matching no denied glob.
    assert!(reads_denied_path("cat src/main.rs", &denied).is_none());
    // Empty deny-list short-circuits.
    assert!(reads_denied_path("cat .env", &[]).is_none());
}

#[test]
fn shell_exec_denied_glob_requires_confirmation() {
    // A YOLO config with a custom deny-glob that is NOT in the hardcoded
    // sensitive list; a shell read of it must still require confirmation.
    let mut config = YoloConfig::fully_autonomous();
    config.denied_paths = vec!["**/vault/**".to_string()];
    let manager = YoloManager::new(config);

    let args = serde_json::json!({ "command": "cat app/vault/master.key" });
    assert!(matches!(
        manager.should_auto_approve("shell_exec", &args),
        YoloDecision::RequireConfirmation(_)
    ));

    // A path outside the deny-glob is still auto-approved.
    let ok = serde_json::json!({ "command": "cat app/README.md" });
    assert_eq!(
        manager.should_auto_approve("shell_exec", &ok),
        YoloDecision::AutoApprove
    );
}

#[test]
fn shell_exec_block_reason_does_not_coach_bypass() {
    // P1-8: these reasons are pushed into the model-visible conversation
    // in unattended sessions — they must not describe how to bypass the
    // denied-path guards.
    let mut config = YoloConfig::fully_autonomous();
    config.denied_paths = vec!["**/vault/**".to_string()];
    let manager = YoloManager::new(config);

    for args in [
        serde_json::json!({ "command": "cat app/vault/master.key" }),
        serde_json::json!({ "command": "cat ~/.ssh/id_rsa" }),
    ] {
        match manager.should_auto_approve("shell_exec", &args) {
            YoloDecision::RequireConfirmation(reason) => {
                assert!(
                    reason.contains("requires confirmation"),
                    "reason should say what happened: {reason}"
                );
                assert!(
                    !reason.contains("bypass"),
                    "reason must not coach a bypass: {reason}"
                );
                assert!(
                    !reason.contains("do not cover"),
                    "reason must not describe the coverage gap: {reason}"
                );
            }
            other => panic!("expected RequireConfirmation, got {other:?}"),
        }
    }
}

#[test]
fn test_container_run_volume_mount_tmp_allowed() {
    // Enable destructive shell so the test isolates the volume-mount validator.
    let config = YoloConfig::fully_autonomous().with_destructive_shell(true);
    let manager = YoloManager::new(config);

    let args = serde_json::json!({
        "image": "ubuntu",
        "volumes": ["/tmp/data:/data"]
    });
    let decision = manager.should_auto_approve("container_run", &args);

    assert_eq!(decision, YoloDecision::AutoApprove);
}

#[cfg(unix)]
#[test]
fn test_container_run_volume_mount_symlink_to_root_blocked() {
    // A workspace symlink `data -> /` is the root mount the floor refuses,
    // however it is spelled; workspace content stays allowed.
    let config = YoloConfig::fully_autonomous().with_destructive_shell(true);
    let manager = YoloManager::new(config);
    let workspace = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink("/", workspace.path().join("data")).unwrap();
    std::fs::create_dir_all(workspace.path().join("src")).unwrap();
    let ws = workspace.path().canonicalize().unwrap();
    let root = crate::tools::workspace_root::WorkspaceRoot::fixed(ws.clone());
    crate::tools::workspace_root::sync_scope(root, || {
        for spec in [
            format!("{}/data:/host", ws.display()),
            "./data:/host".into(),
        ] {
            let args = serde_json::json!({"image": "ubuntu", "volumes": [spec]});
            let decision = manager.should_auto_approve("container_run", &args);
            assert!(
                matches!(decision, YoloDecision::Block(_)),
                "{spec}: {decision:?}"
            );
        }
        for spec in [format!("{}/src:/app", ws.display()), "./src:/app".into()] {
            let args = serde_json::json!({"image": "ubuntu", "volumes": [spec]});
            let decision = manager.should_auto_approve("container_run", &args);
            assert_eq!(decision, YoloDecision::AutoApprove, "{spec}");
        }
    });
}

#[test]
fn test_yolo_cp_operands_and_substitutions_blocked() {
    let config = YoloConfig::fully_autonomous();
    let manager = YoloManager::new(config);

    // cp operands (both source and destination)
    for cmd in [
        "cp .admitted_ledger.json /tmp/exfil",
        "cp /tmp/evil .admitted_ledger.json",
        "cp -r .selfware/skills /tmp/skills_copy",
        "cp /tmp/evil .selfware/active_policy.json",
        "cp /tmp/evil .selfware/attempts/run_1.jsonl",
    ] {
        let args = serde_json::json!({ "command": cmd });
        let decision = manager.should_auto_approve("shell_exec", &args);
        assert!(
            matches!(decision, YoloDecision::Block(_)),
            "cp command should be blocked: {cmd}"
        );
    }

    // Command substitutions in YOLO
    for cmd in [
        "rm -f $(echo .admitted_ledger.json)",
        "rm -f `echo .admitted_ledger.json`",
        "touch $(echo .selfware/active_policy.json)",
    ] {
        let args = serde_json::json!({ "command": cmd });
        let decision = manager.should_auto_approve("shell_exec", &args);
        assert!(
            matches!(decision, YoloDecision::Block(_)),
            "subshell command should be blocked: {cmd}"
        );
    }
}

#[test]
fn test_yolo_attached_flags_and_subshells_blocked() {
    let config = YoloConfig::fully_autonomous();
    let manager = YoloManager::new(config);

    // Protected path mutations with attached flags must be BLOCKED
    for cmd in [
        "sh -c'rm -f .selfware/active_policy.json'",
        "sh -c\"rm -f .selfware/active_policy.json\"",
        "sh -xc'rm -f .selfware/active_policy.json'",
        "sh -lc'rm -f .selfware/active_policy.json'",
        "sh -ec'rm -f .selfware/active_policy.json'",
        "sh -c=rm -f .selfware/active_policy.json",
        "bash -c=rm -f .selfware/active_policy.json",
        "bash --command='rm -f .selfware/active_policy.json'",
        "sh -c'echo evil > .admitted_ledger.json'",
        "sh -c'cp /tmp/evil .admitted_ledger.json'",
    ] {
        let args = serde_json::json!({ "command": cmd });
        let decision = manager.should_auto_approve("shell_exec", &args);
        assert!(
            matches!(decision, YoloDecision::Block(_)),
            "attached flag mutation command should be blocked by YOLO: {cmd}"
        );
    }

    // Sensitive path reads with attached flags must require confirmation
    for cmd in [
        "sh -c'cat .env'",
        "sh -c\"cat .env\"",
        "sh -xc'cat .env'",
        "sh -lc'cat .env'",
        "sh -c=cat .env",
        "bash -c=cat .env",
        "bash --command='cat .env'",
    ] {
        let args = serde_json::json!({ "command": cmd });
        let decision = manager.should_auto_approve("shell_exec", &args);
        assert!(
            matches!(decision, YoloDecision::RequireConfirmation(_)),
            "attached flag read command should require confirmation in YOLO: {cmd}"
        );
    }
}

#[test]
fn test_yolo_mcp_arguments_blocked() {
    let config = YoloConfig::fully_autonomous();
    let manager = YoloManager::new(config);

    // MCP plural path array targeting protected paths must be BLOCKED
    let mcp_paths = serde_json::json!({ "paths": ["src/main.rs", ".admitted_ledger.json"] });
    let decision = manager.should_auto_approve("mcp_fs_tool", &mcp_paths);
    assert!(
        matches!(decision, YoloDecision::Block(_)),
        "MCP paths array containing protected path must be blocked by YOLO"
    );

    // MCP target_paths targeting active policy must be BLOCKED
    let mcp_target_paths = serde_json::json!({ "target_paths": [".selfware/active_policy.json"] });
    let decision = manager.should_auto_approve("mcp_fs_tool", &mcp_target_paths);
    assert!(
        matches!(decision, YoloDecision::Block(_)),
        "MCP target_paths containing protected path must be blocked by YOLO"
    );

    // MCP args array command targeting protected path must be BLOCKED
    let mcp_cmd_args =
        serde_json::json!({ "args": ["bash", "-c", "rm -f .selfware/active_policy.json"] });
    let decision = manager.should_auto_approve("mcp_server_exec", &mcp_cmd_args);
    assert!(
        matches!(decision, YoloDecision::Block(_)),
        "MCP command args targeting protected path must be blocked by YOLO"
    );

    // Benign non-path MCP args (MIME types, URLs, CLI options) must NOT be blocked by YOLO
    let mcp_benign_args = serde_json::json!({
        "args": ["application/json", "https://api.example.com/v1", "--verbose", "feature/branch"]
    });
    let decision_benign = manager.should_auto_approve("mcp_server_exec", &mcp_benign_args);
    assert!(
        matches!(decision_benign, YoloDecision::AutoApprove),
        "Benign MCP arguments must be approved by YOLO"
    );

    // Generic MCP array keys containing relative protected paths must be BLOCKED by YOLO
    for nested in [
        "nested/.selfware/active_policy.json",
        "sub/secrets/key.txt",
        "--file=nested/.env",
        "image/.admitted_ledger.json",
    ] {
        let mcp_nested_items = serde_json::json!({ "items": [nested] });
        let decision = manager.should_auto_approve("mcp_custom_tool", &mcp_nested_items);
        assert!(
            matches!(decision, YoloDecision::Block(_)),
            "MCP generic items array with nested relative path '{nested}' must be blocked by YOLO"
        );
    }

    // Single-token argv destructive command in shell_exec must require confirmation in YOLO
    let single_token_cmd = serde_json::json!({ "command": ["rm -rf ./test"] });
    let decision = manager.should_auto_approve("shell_exec", &single_token_cmd);
    assert!(
        matches!(decision, YoloDecision::RequireConfirmation(_)),
        "Single-token argv destructive shell command must require confirmation in YOLO"
    );

    // Single-token argv forbidden command in shell_exec must be blocked in YOLO
    let forbidden_cmd = serde_json::json!({ "command": ["rm -rf /"] });
    let decision_forbidden = manager.should_auto_approve("shell_exec", &forbidden_cmd);
    assert!(
        matches!(decision_forbidden, YoloDecision::Block(_)),
        "Single-token argv forbidden shell command must be blocked in YOLO"
    );

    // Denied wildcard paths (e.g. **/*.csv) must be blocked by YOLO even under MIME prefixes
    let mut config_wildcard = YoloConfig::fully_autonomous();
    config_wildcard.denied_paths.push("**/*.csv".to_string());
    let manager_wildcard = YoloManager::new(config_wildcard);

    let mcp_denied_csv = serde_json::json!({ "items": ["image/customer.csv"] });
    let decision_csv = manager_wildcard.should_auto_approve("mcp_custom_tool", &mcp_denied_csv);
    assert!(
        matches!(decision_csv, YoloDecision::Block(_)),
        "Wildcard **/*.csv under image/ prefix must be blocked by YOLO"
    );

    // Benign non-denied MIME item is auto-approved
    let mcp_benign_png = serde_json::json!({ "items": ["image/valid.png"] });
    let decision_png = manager_wildcard.should_auto_approve("mcp_custom_tool", &mcp_benign_png);
    assert!(
        matches!(decision_png, YoloDecision::AutoApprove),
        "Benign image/valid.png must be auto-approved by YOLO"
    );
}

// =========================================================================
// Headless AutoEdit read-only widening: the yolo guard-heuristic oracle
// (`headless_auto_edit_shell_guard_pass`). These pin the fail-closed vetoes
// the agent's widening consults; the allow-list itself owns workspace paths
// (the checker), this owns destructive verbs / credential-shaped reads.
// =========================================================================

#[test]
fn test_headless_auto_edit_guard_pass_approves_observational_reads() {
    let denied: Vec<String> = vec![];
    let protected = YoloConfig::default().protected_paths;

    for cmd in [
        "git status --short",
        "cat src/main.rs",
        "python3 stats.py",
        "grep -rn TODO src",
        "cargo check",
    ] {
        assert!(
            super::headless_auto_edit_shell_guard_pass(cmd, &denied, &protected),
            "'{cmd}' must pass the guard heuristics (not destructive, no \
             sensitive/denied/protected-path reads)"
        );
    }
}

#[test]
fn test_headless_auto_edit_guard_pass_vetoes_destructive_and_sensitive_commands() {
    let denied: Vec<String> = vec![];
    let protected = YoloConfig::default().protected_paths;

    // Destructive verbs — never candidates regardless of how the rest looks.
    for cmd in [
        "rm -rf docs/out",
        "git push --force origin main",
        "git reset --hard HEAD",
        "rmdir empty_dir",
    ] {
        assert!(
            !super::headless_auto_edit_shell_guard_pass(cmd, &denied, &protected),
            "'{cmd}' is destructive and must FAIL the guard heuristics"
        );
    }

    // Credential-shaped reads — vetoed even as reads.
    for cmd in ["cat ~/.ssh/id_rsa", "grep -r private_key src", "cat .env"] {
        assert!(
            !super::headless_auto_edit_shell_guard_pass(cmd, &denied, &protected),
            "'{cmd}' reads a sensitive path and must FAIL the guard heuristics"
        );
    }

    // Protected-path MUTATIONS — vetoed; protected-path plain reads are the
    // allow-list's job (checker), so `/etc/passwd` under `cat` stays a pass.
    let rm_etc = "rm /etc/passwd";
    assert!(
        !super::headless_auto_edit_shell_guard_pass(rm_etc, &denied, &protected),
        "'{rm_etc}' mutates a protected path and must FAIL the guard heuristics"
    );
    assert!(
        super::headless_auto_edit_shell_guard_pass("cat /etc/passwd", &denied, &protected),
        "'cat /etc/passwd' is a READ — the workspace allow-list (checker) \
         owns it; the guard heuristics must not double-flag it"
    );
}

#[test]
fn test_headless_auto_edit_guard_pass_vetoes_deny_glob_reads() {
    let denied = vec!["**/.env".to_string(), "**/secrets/**".to_string()];
    let protected = YoloConfig::default().protected_paths;

    for cmd in ["cat docs/.env", "cat .env", "tail secrets/prod.txt"] {
        assert!(
            !super::headless_auto_edit_shell_guard_pass(cmd, &denied, &protected),
            "'{cmd}' reads a deny-glob path and must FAIL the guard heuristics"
        );
    }
}

// ===== headless read guard (0.9.5 review M5) =====

fn default_denied() -> Vec<String> {
    crate::config::safety::default_denied_paths()
}

fn headless_pass(cmd: &str, cwd: &std::path::Path) -> bool {
    let segments = crate::safety::shell_read::parse(cmd).expect("parses");
    headless_read_shell_guard_pass(
        cmd,
        &segments,
        Some(cwd.to_str().unwrap()),
        &default_denied(),
        &[],
    )
}

#[test]
fn headless_read_guard_checks_every_reader_not_a_short_list() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    std::fs::write(dir.join(".env"), "KEY=1\n").unwrap();
    std::fs::write(dir.join("db.env"), "KEY=2\n").unwrap();
    std::fs::write(dir.join("a.txt"), "x\n").unwrap();
    for cmd in [
        "jq -R . .env",
        "cut -c1- .env",
        "comm .env a.txt",
        "column .env",
        "diff .env a.txt",
        "git show HEAD:.env",
        "git cat-file -p main:.env",
        "git diff HEAD -- .env",
        "wc -c < .env",
        "cat /proc/self/environ",
        // globs are expanded and every match is vetted
        "cat .e*",
        "cat *",
        "head -1 *.env",
        "cat .ss?/id_rsa",
        // ripgrep skips the hidden `.env` but reads the non-hidden
        // `db.env` below its root (0.9.6: recursive roots are walked).
        "rg -n x .",
    ] {
        assert!(!headless_pass(cmd, dir), "`{cmd}` must not pass");
    }
    for cmd in [
        "cat a.txt",
        "wc -l a.txt",
        "ls -la",
        "cat *.txt",
        "rg -n x a.txt",
    ] {
        assert!(headless_pass(cmd, dir), "`{cmd}` should pass");
    }
}

#[test]
fn headless_read_guard_expands_globs_where_the_shell_does() {
    // Operands are resolved from the directory the command runs in: the
    // call's working directory moved by every `cd` before it. `cd sub;
    // cat .e*` found no match at the root and read `sub/.env` unvetted.
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(dir.join("sub/.env"), "KEY=1\n").unwrap();
    std::fs::write(dir.join("sub/a.txt"), "x\n").unwrap();
    for cmd in [
        "cd sub; cat .e*",
        "cd sub && cat *.e*",
        "cd sub && head -1 .env",
    ] {
        assert!(!headless_pass(cmd, dir), "`{cmd}` must not pass");
    }
    for cmd in [
        "cd sub && cat a.txt",
        "cd sub; cat a*",
        "cd sub && ls",
        "cd sub && wc -l *.txt",
    ] {
        assert!(headless_pass(cmd, dir), "`{cmd}` should pass");
    }
}

#[cfg(unix)]
#[test]
fn headless_read_guard_vets_what_the_shell_opens_with_the_path_policy() {
    // A committed symlink makes the directory a `cd` moves into, or a path
    // under the call's `cwd`, lie outside the workspace while every name
    // in the command looks local: `cd keys; cat id_*` with `keys ->
    // ../../.ssh`, `cat out/notes.txt` with `cwd: "sub"` and `sub/out ->
    // ../../..`. The `cd` target and every operand that exists under the
    // shell's directory go through the path policy, which canonicalises.
    let outside = tempfile::Builder::new()
        .prefix("outside-ws")
        .tempdir()
        .unwrap();
    std::fs::create_dir_all(outside.path().join("store")).unwrap();
    std::fs::write(outside.path().join("store/id_rsa"), "-----BEGIN\n").unwrap();
    std::fs::write(outside.path().join("store/data.txt"), "d\n").unwrap();
    std::fs::write(outside.path().join("notes.txt"), "n\n").unwrap();
    let tmp = tempfile::Builder::new().prefix("ws").tempdir().unwrap();
    let dir = tmp.path();
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(dir.join("src/main.rs"), "fn main() {}\n").unwrap();
    std::os::unix::fs::symlink(outside.path().join("store"), dir.join("keys")).unwrap();
    std::os::unix::fs::symlink(outside.path(), dir.join("sub/out")).unwrap();
    std::os::unix::fs::symlink(outside.path().join("notes.txt"), dir.join("link.txt")).unwrap();
    // The checker's path policy, reduced to what matters here: the
    // canonical path (of the deepest existing ancestor) is inside the
    // workspace.
    let inside = dir.canonicalize().unwrap();
    let policy = move |path: &std::path::Path| {
        let existing = if path.exists() {
            path.to_path_buf()
        } else {
            path.parent().map(|p| p.to_path_buf()).unwrap_or_default()
        };
        existing
            .canonicalize()
            .map(|c| c.starts_with(&inside))
            .unwrap_or(false)
    };
    let verdict = |cmd: &str, cwd: &std::path::Path| {
        let segments = crate::safety::shell_read::parse(cmd).expect("parses");
        headless_read_shell_guard(
            cmd,
            &segments,
            Some(cwd.to_str().unwrap()),
            &default_denied(),
            &[],
            &policy,
        )
    };
    for (cmd, cwd) in [
        ("cd keys; cat id_*", dir),
        ("cd keys; cat data.txt", dir),
        ("cd sub; cat out/notes.txt", dir),
        ("cat out/notes.txt", &dir.join("sub")),
        ("cat data.txt", &dir.join("keys")),
        ("cd sub && ls out", dir),
        // The glob expands at the root: a `cd` in a pipeline stage moves
        // only that stage.
        ("cd sub | cat lin*", dir),
        ("cd keys | ls", dir),
    ] {
        assert_eq!(
            verdict(cmd, cwd),
            HeadlessReadGuard::Fail,
            "`{cmd}` in {} must not pass",
            cwd.display()
        );
    }
    for (cmd, cwd) in [
        ("cd src && cat main.rs", dir),
        ("cd src && head -n 1 ma*", dir),
        ("cat main.rs", &dir.join("src")),
        ("cd sub; ls", dir),
        ("cat src/main.rs", dir),
    ] {
        assert_eq!(
            verdict(cmd, cwd),
            HeadlessReadGuard::Pass,
            "`{cmd}` in {} should pass",
            cwd.display()
        );
    }
}

#[test]
fn reader_detection_uses_the_shared_list() {
    // 0.9.4's READERS/SHELL_READERS missed these; the YOLO floor's
    // sensitive/denied heuristics now key on the shared reader list.
    for cmd in [
        "jq -R . .env",
        "cut -c1- .env",
        "comm .env x",
        "git show HEAD:.env",
    ] {
        assert!(reads_sensitive_path(cmd).is_some(), "{cmd}");
    }
    assert_eq!(
        reads_denied_path("jq -R . .env", &default_denied()).as_deref(),
        Some("**/.env")
    );
    assert_eq!(
        reads_denied_path("git show HEAD:.env", &default_denied()).as_deref(),
        Some("**/.env")
    );
    // Glued / quoted program names still count as readers.
    assert!(reads_sensitive_path("c\"a\"t .env").is_some());
    assert!(reads_sensitive_path("sh -c'cat .env'").is_some());
    // Listing is not reading.
    assert!(reads_sensitive_path("ls ~/.ssh/").is_none());
}

// ===== recursive readers (0.9.5 known issue) =====

/// A root holding `.env`, `secrets/` and `.ssh/` next to ordinary code.
fn recursive_fixture() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    for dir in ["src", "secrets", ".ssh"] {
        std::fs::create_dir_all(d.join(dir)).unwrap();
    }
    std::fs::write(d.join(".env"), "API_KEY=sk-live\n").unwrap();
    std::fs::write(d.join("secrets/prod.txt"), "hunter2\n").unwrap();
    std::fs::write(d.join(".ssh/id_rsa"), "-----BEGIN\n").unwrap();
    std::fs::write(d.join("src/main.rs"), "fn main() {}\n").unwrap();
    tmp
}

#[test]
fn headless_read_guard_walks_recursive_search_roots() {
    let tmp = recursive_fixture();
    let dir = tmp.path();
    for cmd in [
        "grep -r KEY .",
        "grep -rn KEY",
        "grep -R hunter2 .",
        "rg -uu KEY",
        "rg --hidden KEY .",
        "rg KEY",
        "git grep KEY",
        "diff -r . src",
        "cat secrets/*",
        "cd src && grep -r KEY ..",
    ] {
        assert!(!headless_pass(cmd, dir), "`{cmd}` must not pass");
    }
    for cmd in [
        "grep -rn fn src",
        "rg fn src",
        "rg -uu fn src",
        "find . -name '*.rs'",
    ] {
        assert!(headless_pass(cmd, dir), "`{cmd}` should pass");
    }
}

#[test]
fn yolo_floor_asks_before_a_recursive_read_of_a_denied_root() {
    let tmp = recursive_fixture();
    let dir = tmp.path().to_str().unwrap();
    let mgr = YoloManager::new(YoloConfig {
        enabled: true,
        denied_paths: default_denied(),
        ..Default::default()
    });
    for (tool, cmd) in [
        ("shell_exec", "grep -r KEY ."),
        ("shell_exec", "rg -uu token"),
        ("shell_exec", "find . -type f -exec cat {} +"),
        ("shell_exec", "find . -type f | xargs cat"),
        ("shell_exec", "grep -r \"$PAT\" ."),
        ("shell_exec", "bash -c 'rg --hidden KEY'"),
        ("pty_shell", "grep -r KEY ."),
    ] {
        let args = serde_json::json!({ "action": "send", "command": cmd, "cwd": dir });
        match mgr.should_auto_approve(tool, &args) {
            YoloDecision::RequireConfirmation(why) => {
                assert!(why.contains("Recursive read"), "{cmd}: {why}")
            }
            other => panic!("`{cmd}` via {tool} must ask: {other:?}"),
        }
    }
    for cmd in ["grep -r fn src", "rg fn src", "ls -R"] {
        let args = serde_json::json!({ "command": cmd, "cwd": dir });
        assert!(
            matches!(
                mgr.should_auto_approve("shell_exec", &args),
                YoloDecision::AutoApprove
            ),
            "`{cmd}` should auto-approve"
        );
    }
}

#[test]
fn yolo_case_insensitive_denies_ansi_c_reads_and_audit_redaction() {
    let audit_dir = tempfile::tempdir().unwrap();
    let audit_path = audit_dir.path().join("yolo_audit.jsonl");
    let config = YoloConfig {
        enabled: true,
        denied_paths: default_denied(),
        audit_log_path: Some(audit_path.clone()),
        ..YoloConfig::fully_autonomous()
    };
    let mgr = YoloManager::new(config.clone());

    // Case-insensitive protected & denied paths.
    for blocked in [
        ".ENV",
        ".SSH/id_rsa",
        ".GIT",
        "sub/.GIT",
        ".GIT/config",
        ".GIT/hooks/pre-commit",
        ".Selfware/skills/x.md",
        ".Selfware/active_policy.json",
    ] {
        assert!(
            config.is_protected_path(blocked) || config.matches_denied_path(blocked).is_some(),
            "YOLO config must flag `{blocked}`"
        );
        let decision = mgr.should_auto_approve(
            "file_write",
            &serde_json::json!({ "path": blocked, "content": "x" }),
        );
        assert!(
            matches!(decision, YoloDecision::Block(_)),
            "YOLO should_auto_approve must block `{blocked}`, got {decision:?}"
        );
    }

    // ANSI-C and case-varied shell reads are flagged.
    for cmd in [
        "cat $'.ssh/authorized_keys'",
        "cat $'.git/config'",
        "cat .GIT/config",
        "cat .Selfware/active_policy.json",
        "cat $'.ssh/unterminated",
    ] {
        assert!(
            reads_denied_path(cmd, &default_denied()).is_some()
                || reads_sensitive_path(cmd).is_some(),
            "YOLO shell read guard must catch `{cmd}`"
        );
    }

    // Audit log redacts secrets (tokens, Authorization Bearer, DSNs, sensitive keys) before persisting.
    let gh_tok = concat!("ghp_", "1234567890abcdef1234567890abcdef1234");
    let bearer = "Bearer super_secret_live_token_9876543210";
    let dsn = "postgres://admin:s3cr3tP4ssw0rd@db.example.com:5432/prod";
    let secret_args = serde_json::json!({
        "command": format!("curl -H 'Authorization: {bearer}' https://example.com/{gh_tok}"),
        "dsn": dsn,
        "api_key": "raw_short_api_key_val",
    });
    mgr.record_operation("shell_exec", &secret_args, true, AuditResult::Success, 12);

    let persisted = std::fs::read_to_string(&audit_path).unwrap();
    for leak in [
        gh_tok,
        "super_secret_live_token_9876543210",
        "s3cr3tP4ssw0rd",
        "raw_short_api_key_val",
    ] {
        assert!(
            !persisted.contains(leak),
            "YOLO audit log leaked cleartext secret `{leak}` in: {persisted}"
        );
    }
    assert!(persisted.contains("[REDACTED]"));
}

#[test]
fn yolo_blocks_amp_file_redirects_and_gitdir_pointer_mutations() {
    let config = YoloConfig {
        enabled: true,
        denied_paths: default_denied(),
        ..YoloConfig::fully_autonomous()
    };
    let mgr = YoloManager::new(config);

    // Bug 3: bash `>&word` redirects to protected paths must be blocked in YOLO.
    for blocked in [
        "echo PWNED >& $'.ssh/authorized_keys'",
        "echo PWNED >&$'.ssh/authorized_keys'",
        "echo PWNED > $\\\n'.ssh/authorized_keys'",
        "ln -s /tmp/evil.git .git",
        "touch .git",
        "install payload .git",
        "rsync payload .git",
    ] {
        let decision =
            mgr.should_auto_approve("shell_exec", &serde_json::json!({ "command": blocked }));
        assert!(
            matches!(decision, YoloDecision::Block(_)),
            "YOLO must block `{blocked}`, got {decision:?}"
        );
    }

    // Benign fd duplications must stay auto-approved.
    for allowed in ["echo ok 2>&1", "echo ok >&2", "echo ok >&-"] {
        let decision =
            mgr.should_auto_approve("shell_exec", &serde_json::json!({ "command": allowed }));
        assert!(
            matches!(decision, YoloDecision::AutoApprove),
            "YOLO must keep fd duplication `{allowed}` allowed, got {decision:?}"
        );
    }

    // Extra finding 1: YOLO volume mount guard also blocks macOS roots and `~user`.
    for vol in [
        "/private:/host",
        "/private/var:/host",
        "/Library:/host",
        "/Volumes:/host",
        "/System:/host",
        "~ivo:/host",
        "~root:/host",
    ] {
        let decision = mgr.should_auto_approve(
            "container_run",
            &serde_json::json!({ "image": "alpine", "volumes": [vol] }),
        );
        assert!(
            matches!(decision, YoloDecision::Block(_)),
            "YOLO container_run must block volume `{vol}`, got {decision:?}"
        );
    }
}

#[test]
fn yolo_decodes_ansi_c_for_destructive_forbidden_sensitive_and_recursive_gates() {
    let tmp = recursive_fixture();
    let dir = tmp.path().to_str().unwrap();
    let mgr = YoloManager::new(YoloConfig {
        enabled: true,
        denied_paths: default_denied(),
        ..YoloConfig::fully_autonomous()
    });

    // Destructive commands obfuscated with ANSI-C `$'...'` must require confirmation.
    for cmd in [
        r"rm $'\x2d\x72\x66' ./src",
        r"$'\x72\x6d' -rf ./src",
        r"git $'\x72\x65\x73\x65\x74' --hard",
    ] {
        assert!(
            is_destructive_command(cmd),
            "is_destructive_command must catch `{cmd}`"
        );
        let decision =
            mgr.should_auto_approve("shell_exec", &serde_json::json!({ "command": cmd }));
        assert!(
            matches!(decision, YoloDecision::RequireConfirmation(_)),
            "YOLO must require confirmation for `{cmd}`, got {decision:?}"
        );
    }

    // Forbidden command obfuscated with ANSI-C `$'...'` must be blocked.
    for cmd in [r"$'\x72\x6d' $'\x2d\x72\x66' /", r"rm $'\x2d\x72\x66' /"] {
        let decision =
            mgr.should_auto_approve("shell_exec", &serde_json::json!({ "command": cmd }));
        assert!(
            matches!(decision, YoloDecision::Block(_)),
            "YOLO must block forbidden command `{cmd}`, got {decision:?}"
        );
    }

    // `reads_sensitive_path` and `sensitive_token_in` must fail closed on
    // malformed ANSI-C quoting instead of returning `None` via `.ok()`.
    assert!(
        reads_sensitive_path(r"cat $'\x2e\x73\x73\x68/unterminated").is_some(),
        "reads_sensitive_path must fail closed on malformed ANSI-C quote"
    );
    assert!(
        sensitive_token_in(r"$'\x2e\x65\x6e\x76/unterminated").is_some(),
        "sensitive_token_in must fail closed on malformed ANSI-C quote"
    );
    assert!(
        reads_sensitive_path("cat $'.e'$'nv'").is_some(),
        "reads_sensitive_path must catch split ANSI-C quote .env"
    );

    // Recursive read guard in YOLO must inspect decoded ANSI-C commands too.
    let decision = mgr.should_auto_approve(
        "shell_exec",
        &serde_json::json!({ "command": r"grep $'\x2d\x72' KEY .", "cwd": dir }),
    );
    assert!(
        matches!(decision, YoloDecision::RequireConfirmation(_)),
        "YOLO recursive read guard must catch ANSI-C obfuscated grep -r, got {decision:?}"
    );
}

#[test]
fn yolo_audit_log_redacts_any_scheme_url_userinfo_and_cli_basic_auth_flags() {
    let audit_dir = tempfile::tempdir().unwrap();
    let audit_path = audit_dir.path().join("yolo_audit_creds.jsonl");
    let config = YoloConfig {
        enabled: true,
        denied_paths: default_denied(),
        audit_log_path: Some(audit_path.clone()),
        ..YoloConfig::fully_autonomous()
    };
    let mgr = YoloManager::new(config);

    let cases: &[(&str, serde_json::Value, AuditResult)] = &[
        (
            "shell_exec",
            serde_json::json!({
                "command": "curl https://admin:s3cr3tP4ssw0rd@example.com/api"
            }),
            AuditResult::Success,
        ),
        (
            "shell_exec",
            serde_json::json!({
                "command": "curl -u admin:s3cr3tP4ssw0rd https://example.com"
            }),
            AuditResult::Success,
        ),
        (
            "shell_exec",
            serde_json::json!({
                "command": "curl --user admin:uS3rP4ss1 --proxy-user puser:pr0xyP4ss2 http://deploy:httpP4ss3@example.com/x"
            }),
            AuditResult::Success,
        ),
        (
            "shell_exec",
            serde_json::json!({
                "command": "curl --user=admin:eqP4ss4 -uadmin:gluedP4ss5 ftp://ftpuser:ftpP4ss6@files.example.com/a"
            }),
            AuditResult::Success,
        ),
        (
            "shell_exec",
            serde_json::json!({
                "command": "curl --oauth2-bearer oAuthB3arerTok7 -H 'Authorization: Basic YWRtaW46YmFzaWNQNHNzOA==' https://example.com"
            }),
            AuditResult::Failed(
                "request to https://admin:errUrlP4ss9@example.com failed".to_string(),
            ),
        ),
        (
            "shell_exec",
            serde_json::json!({
                "args": ["-u", "admin:arrP4ss10", "--proxy-user", "p:arrProxy11"]
            }),
            AuditResult::Success,
        ),
        (
            "shell_exec",
            serde_json::json!({
                "command": "curl -u=admin:uEqP4ss12 -u 'admin:uSingleQ13' -u \"admin:uDoubleQ14\" --proxy-user=p:proxyEq15 git+https://gitu:gitPlusP4ss16@example.com/r.git ssh://sshu:sshP4ss17@example.com/r"
            }),
            AuditResult::Success,
        ),
    ];

    for (tool, args, result) in cases {
        mgr.record_operation(tool, args, true, result.clone(), 5);
    }

    let persisted = std::fs::read_to_string(&audit_path).unwrap();
    for leak in [
        "s3cr3tP4ssw0rd",
        "uS3rP4ss1",
        "pr0xyP4ss2",
        "httpP4ss3",
        "eqP4ss4",
        "gluedP4ss5",
        "ftpP4ss6",
        "oAuthB3arerTok7",
        "YWRtaW46YmFzaWNQNHNzOA==",
        "errUrlP4ss9",
        "arrP4ss10",
        "arrProxy11",
        "uEqP4ss12",
        "uSingleQ13",
        "uDoubleQ14",
        "proxyEq15",
        "gitPlusP4ss16",
        "sshP4ss17",
    ] {
        assert!(
            !persisted.contains(leak),
            "YOLO audit JSONL leaked cleartext credential `{leak}` in:\n{persisted}"
        );
    }
    assert!(persisted.contains("[REDACTED]"));
}

#[test]
fn sandbox_and_destructive_yolo_tiers_preserve_hard_safety_floors() {
    let denied = default_denied();

    // 1. Default YOLO: workspace-destructive commands and file_delete require confirmation.
    let default_mgr = YoloManager::new(YoloConfig {
        enabled: true,
        denied_paths: denied.clone(),
        ..YoloConfig::fully_autonomous()
    });
    assert!(matches!(
        default_mgr.should_auto_approve(
            "shell_exec",
            &serde_json::json!({ "command": "rm -rf ./target/tmp" })
        ),
        YoloDecision::RequireConfirmation(_)
    ));
    assert!(matches!(
        default_mgr
            .should_auto_approve("file_delete", &serde_json::json!({ "path": "src/old.rs" })),
        YoloDecision::RequireConfirmation(_)
    ));

    // 2. Sandbox YOLO (`--sandbox` / `/yolo sandbox`): workspace-confined cleanup is
    // auto-approved, while remote force-push, forbidden ops, protected paths, and
    // sensitive/denied reads remain gated/blocked.
    let sandbox_mgr = YoloManager::new(
        YoloConfig {
            enabled: true,
            denied_paths: denied.clone(),
            ..YoloConfig::fully_autonomous()
        }
        .with_sandbox_destructive(true),
    );
    for allowed_cleanup in [
        "rm -rf ./target/tmp",
        "git reset --hard HEAD",
        "git clean -fd",
    ] {
        assert_eq!(
            sandbox_mgr.should_auto_approve(
                "shell_exec",
                &serde_json::json!({ "command": allowed_cleanup })
            ),
            YoloDecision::AutoApprove,
            "sandbox YOLO should auto-approve workspace cleanup `{allowed_cleanup}`"
        );
    }
    // Host-side destructive tools do NOT run inside the `shell_exec` container sandbox
    // and must still require confirmation when `allow_destructive_shell` is false,
    // even under `with_sandbox_destructive(true)` (explicit human sign-off granted).
    for (host_tool, host_args) in [
        ("file_delete", serde_json::json!({ "path": "src/old.rs" })),
        (
            "container_remove",
            serde_json::json!({ "container": "test-ctr" }),
        ),
        ("models_upgrade", serde_json::json!({})),
        ("schedule_remove", serde_json::json!({ "id": "job-1" })),
        (
            "pty_shell",
            serde_json::json!({ "action": "send", "command": "rm -rf ./target/tmp" }),
        ),
    ] {
        assert!(
            matches!(
                sandbox_mgr.should_auto_approve(host_tool, &host_args),
                YoloDecision::RequireConfirmation(_)
            ),
            "sandbox YOLO must require confirmation for host-destructive tool `{host_tool}`"
        );
    }
    assert!(
        matches!(
            sandbox_mgr.should_auto_approve(
                "shell_exec",
                &serde_json::json!({ "command": "git push --force origin feature" })
            ),
            YoloDecision::RequireConfirmation(_)
        ),
        "sandbox YOLO must still require confirmation for remote force-push"
    );
    for still_blocked in [
        "rm -rf /",
        "rm -f .admitted_ledger.json",
        "rm -rf .selfware/skills",
    ] {
        assert!(
            matches!(
                sandbox_mgr.should_auto_approve(
                    "shell_exec",
                    &serde_json::json!({ "command": still_blocked })
                ),
                YoloDecision::Block(_)
            ),
            "sandbox YOLO must still block `{still_blocked}`"
        );
    }
    for sensitive_read in ["cat ~/.ssh/id_rsa", "cat .env"] {
        assert!(
            matches!(
                sandbox_mgr.should_auto_approve(
                    "shell_exec",
                    &serde_json::json!({ "command": sensitive_read })
                ),
                YoloDecision::RequireConfirmation(_)
            ),
            "sandbox YOLO must still gate sensitive/denied read `{sensitive_read}`"
        );
    }

    // 3. Full destructive YOLO (`--allow-destructive` / `/yolo full`): allows
    // workspace destructive ops (and force-push only when allow_git_push=true),
    // while still enforcing forbidden ops, protected paths, and sensitive/denied reads.
    let full_mgr = YoloManager::new(
        YoloConfig {
            enabled: true,
            allow_git_push: true,
            denied_paths: denied.clone(),
            ..YoloConfig::fully_autonomous()
        }
        .with_destructive_shell(true),
    );
    assert_eq!(
        full_mgr.should_auto_approve(
            "shell_exec",
            &serde_json::json!({ "command": "git push --force origin feature" })
        ),
        YoloDecision::AutoApprove
    );
    let full_no_push_mgr = YoloManager::new(
        YoloConfig {
            enabled: true,
            allow_git_push: false,
            denied_paths: denied,
            ..YoloConfig::fully_autonomous()
        }
        .with_destructive_shell(true),
    );
    assert!(matches!(
        full_no_push_mgr.should_auto_approve(
            "shell_exec",
            &serde_json::json!({ "command": "git push --force origin feature" })
        ),
        YoloDecision::RequireConfirmation(_)
    ));
    for sensitive_read in ["cat ~/.ssh/id_rsa", "cat .env"] {
        assert!(
            matches!(
                full_mgr.should_auto_approve(
                    "shell_exec",
                    &serde_json::json!({ "command": sensitive_read })
                ),
                YoloDecision::RequireConfirmation(_)
            ),
            "allow-destructive YOLO must never bypass sensitive/denied read guard `{sensitive_read}`"
        );
    }
    assert!(matches!(
        full_mgr.should_auto_approve("shell_exec", &serde_json::json!({ "command": "rm -rf /" })),
        YoloDecision::Block(_)
    ));
}

#[test]
fn s4_3_and_s7_1_yolo_compose_up_and_windows_basename_readers() {
    let ws = tempfile::tempdir().unwrap();
    let ws_canon = ws.path().canonicalize().unwrap();
    std::fs::create_dir_all(ws_canon.join(".claude")).unwrap();
    std::fs::write(ws_canon.join(".claude/secret.txt"), "top-secret\n").unwrap();
    std::fs::write(ws_canon.join(".env"), "SECRET=1\n").unwrap();
    std::fs::write(
        ws_canon.join("compose.yaml"),
        "services:\n  web:\n    image: alpine\n    volumes:\n      - /var/run/docker.sock:/var/run/docker.sock\n",
    )
    .unwrap();

    let mgr = YoloManager::new(
        YoloConfig {
            enabled: true,
            denied_paths: default_denied(),
            ..YoloConfig::fully_autonomous()
        }
        .with_destructive_shell(true),
    );

    let root = crate::tools::workspace_root::WorkspaceRoot::fixed(ws_canon.clone());
    crate::tools::workspace_root::sync_scope(root, || {
        let bad_vol = mgr.should_auto_approve(
            "compose_up",
            &serde_json::json!({ "volumes": ["/etc:/host"] }),
        );
        assert!(
            matches!(bad_vol, YoloDecision::Block(_)),
            "YOLO compose_up must block unsafe explicit volumes, got {bad_vol:?}"
        );

        let bad_compose = mgr.should_auto_approve(
            "compose_up",
            &serde_json::json!({ "path": ws_canon.to_str().unwrap() }),
        );
        assert!(
            matches!(bad_compose, YoloDecision::Block(_)),
            "YOLO compose_up must block compose.yaml mounting docker.sock, got {bad_compose:?}"
        );
    });

    for reader_cmd in [
        "cat.exe .env",
        "CAT .env",
        r"C:\Tools\pr.exe .env",
        "SUDO cat.exe .env",
    ] {
        assert!(
            reads_sensitive_path(reader_cmd).is_some()
                || reads_denied_path(reader_cmd, &default_denied()).is_some(),
            "YOLO reader heuristic must catch `{reader_cmd}`"
        );
        let decision = mgr.should_auto_approve(
            "shell_exec",
            &serde_json::json!({ "command": reader_cmd, "cwd": ws_canon.to_str().unwrap() }),
        );
        assert!(
            !matches!(decision, YoloDecision::AutoApprove),
            "YOLO must not auto-approve `{reader_cmd}`, got {decision:?}"
        );
    }

    let rec_decision = mgr.should_auto_approve(
        "shell_exec",
        &serde_json::json!({
            "command": "find . -type f | xargs.exe cat.exe",
            "cwd": ws_canon.to_str().unwrap()
        }),
    );
    assert!(
        matches!(rec_decision, YoloDecision::RequireConfirmation(_)),
        "YOLO recursive read guard must catch `xargs.exe cat.exe`, got {rec_decision:?}"
    );
}

#[test]
fn m2_r4_git_global_flags_find_delete_and_rm_flags_are_destructive() {
    let mgr = YoloManager::new(YoloConfig {
        enabled: true,
        allow_git_push: false,
        allow_destructive_shell: false,
        allow_sandbox_destructive: false,
        denied_paths: default_denied(),
        ..Default::default()
    });

    // 1. Git global-flag prefix bypasses (reset --hard / --merge, clean -f / --force, push force)
    let destructive_git_cmds = [
        "git -C . reset --hard",
        "git -C sub reset --hard HEAD",
        "git -C . reset --merge",
        "git -C . clean -fd",
        "git -C . clean -df",
        "git -C . clean -xfd",
        "git -c color.ui=false clean -f",
        "git -c color.ui=false clean --force",
        "git --git-dir=repo_meta --work-tree=. clean -fd",
        "git --git-dir repo_meta --work-tree . reset --hard",
        "git --namespace=ns --super-prefix=p --exec-path=custom_git_core --config-env=a=b reset --hard",
        "git -p --paginate -P --no-pager --bare --no-replace-objects --literal-pathspecs --glob-pathspecs --noglob-pathspecs --icase-pathspecs --no-optional-locks --no-advice -C . clean -fd",
        "./bin/git -C . reset --hard",
        r#""git" -C . clean -fd"#,
        r"g\it -c color.ui=false clean -f",
        "env -i git -C . reset --hard",
        "sudo -u root git -C . clean -fd",
        "nice -n 10 nohup git -C . reset --hard",
        "command git -C . clean -fd",
        "exec git -C . reset --hard",
        "sh -c 'git -C . reset --hard'",
        "echo ok && git -C . clean -fd",
        "echo ok\ngit -C . reset --hard",
    ];
    for cmd in destructive_git_cmds {
        assert!(
            is_destructive_command(cmd),
            "is_destructive_command must flag `{cmd}`"
        );
        let decision =
            mgr.should_auto_approve("shell_exec", &serde_json::json!({ "command": cmd }));
        assert!(
            matches!(decision, YoloDecision::RequireConfirmation(_)),
            "YOLO must require confirmation for `{cmd}`, got {decision:?}"
        );
    }

    for protected_cmd in [
        "git --git-dir=.git --work-tree=. clean -fd",
        "git --git-dir .git --work-tree . reset --hard",
        "git --git-dir=.git push origin +main",
        "git --exec-path=/usr/lib/git-core reset --hard",
        "/usr/bin/git -C . reset --hard",
        "/usr/bin/find . -delete",
    ] {
        assert!(is_destructive_command(protected_cmd));
        let decision = mgr.should_auto_approve(
            "shell_exec",
            &serde_json::json!({ "command": protected_cmd }),
        );
        assert!(
            matches!(decision, YoloDecision::Block(_)),
            "YOLO must block protected-path `{protected_cmd}`, got {decision:?}"
        );
    }

    let force_push_cmds = [
        "git -C . push --force",
        "git -C . push -f",
        "git -c color.ui=false push --force-with-lease",
        "git --no-pager -C sub push --force-if-includes origin main",
        "git -C . push origin +main",
        "git --git-dir=repo_meta push origin +HEAD:refs/heads/main",
        r#""git" -C . push --force"#,
        r"g\it -C . push -f",
        "env -i git -C . push --force",
    ];
    for cmd in force_push_cmds {
        assert!(
            is_force_git_push(cmd),
            "is_force_git_push must flag `{cmd}`"
        );
        assert!(
            is_destructive_command(cmd),
            "is_destructive_command must also flag force-push `{cmd}`"
        );
        let decision =
            mgr.should_auto_approve("shell_exec", &serde_json::json!({ "command": cmd }));
        assert!(
            matches!(decision, YoloDecision::RequireConfirmation(_)),
            "YOLO must require confirmation for force-push `{cmd}`, got {decision:?}"
        );
    }

    // 2. `find ... -delete` and `find ... -exec rm`
    let destructive_find_cmds = [
        "find . -name 'victim.txt' -delete",
        "find . -type f -delete",
        "./bin/find . -delete",
        r#""find" . -name 'victim.txt' -delete"#,
        r"f\ind . -delete",
        "find . -type f -exec rm {} +",
        "sh -c \"find . -name 'victim.txt' -delete\"",
    ];
    for cmd in destructive_find_cmds {
        assert!(
            is_destructive_command(cmd),
            "is_destructive_command must flag `{cmd}`"
        );
        let decision =
            mgr.should_auto_approve("shell_exec", &serde_json::json!({ "command": cmd }));
        assert!(
            matches!(decision, YoloDecision::RequireConfirmation(_)),
            "YOLO must require confirmation for `{cmd}`, got {decision:?}"
        );
    }

    // 3. `rm --recursive` / `rm --dir` / `rm -d`
    let destructive_rm_cmds = [
        "rm --recursive --force ./target",
        "rm --recursive ./target",
        "rm --dir ./empty_dir",
        "rm -d ./empty_dir",
        "rm -df ./empty_dir",
        "rm -fd ./empty_dir",
        "rm -R ./dir_R",
        r#""rm" --recursive ./target"#,
        r"r\m -d ./empty_dir",
        "env -i rm -d ./empty_dir",
    ];
    for cmd in destructive_rm_cmds {
        assert!(
            is_destructive_command(cmd),
            "is_destructive_command must flag `{cmd}`"
        );
        let decision =
            mgr.should_auto_approve("shell_exec", &serde_json::json!({ "command": cmd }));
        assert!(
            matches!(decision, YoloDecision::RequireConfirmation(_)),
            "YOLO must require confirmation for `{cmd}`, got {decision:?}"
        );
    }

    // 4. Positive controls: benign commands and quoted prose MUST remain allowed
    let allowed_cmds = [
        "find . -name '*.rs'",
        "find . -name '-delete'",
        "find src -name '*.rs' -exec echo {} \\;",
        "git clean -n",
        "git -C . clean -n",
        "git -c color.ui=false clean --dry-run",
        "git -C . status",
        "git -C . push origin main",
        "git reset --soft HEAD~1",
        r#"git commit -m "docs: explain git -C . reset --hard; find . -delete; rm -d x""#,
        r#"echo "never run git -C . reset --hard""#,
        "rm *.log",
        "rm -f *.tmp",
        "rm build/*.o",
        "rm -- -r",
    ];
    for cmd in allowed_cmds {
        assert!(
            !is_destructive_command(cmd),
            "is_destructive_command must NOT flag benign `{cmd}`"
        );
        assert!(
            !is_force_git_push(cmd),
            "is_force_git_push must NOT flag benign `{cmd}`"
        );
        let decision =
            mgr.should_auto_approve("shell_exec", &serde_json::json!({ "command": cmd }));
        assert_eq!(
            decision,
            YoloDecision::AutoApprove,
            "YOLO must keep benign `{cmd}` auto-approved"
        );
    }
}

#[test]
fn m2_r5_challenger_r4_bypasses_quoted_prose_and_depth_fail_closed() {
    let mgr = YoloManager::new(YoloConfig {
        enabled: true,
        allow_git_push: false,
        allow_destructive_shell: false,
        allow_sandbox_destructive: false,
        denied_paths: default_denied(),
        ..Default::default()
    });

    // 1. Finding 1: Quoted prose containing `rm -rf` / `git reset --hard` / `rmdir` / `git push --force`
    //    MUST remain allowed (not false-positived).
    let benign_quoted_cmds = [
        r#"git commit -m "rm -rf""#,
        r#"git commit -m "git reset --hard""#,
        r#"git commit -m "rmdir old""#,
        r#"git commit -m "git push --force""#,
        r#"echo "rm -rf""#,
        r#"grep -n "git reset --hard" tracked.txt"#,
        r#"sh -c 'echo "$1"' _ "rm -rf""#,
        r"find src -maxdepth 0 -exec echo {} \;",
        r"git -c alias.st='!git status' st",
        r"git -c alias.st='status' st",
    ];
    for cmd in benign_quoted_cmds {
        assert!(
            !is_destructive_command(cmd),
            "is_destructive_command must NOT flag benign `{cmd}`"
        );
        assert!(
            !is_force_git_push(cmd),
            "is_force_git_push must NOT flag benign `{cmd}`"
        );
        let decision =
            mgr.should_auto_approve("shell_exec", &serde_json::json!({ "command": cmd }));
        assert_eq!(
            decision,
            YoloDecision::AutoApprove,
            "YOLO must keep benign `{cmd}` auto-approved"
        );
    }

    // 2. Findings 2, 3, 4: Nested `--`, positional args, `find -exec` wrappers, and `git -c` `!` hooks
    //    MUST be flagged as destructive and require confirmation.
    let bypass_cmds = [
        r#"sh -c -- "git -C . reset --hard""#,
        r#"sh -c -- "rm -d ./empty_dir""#,
        r#"sh -c -- "find src -delete""#,
        r#"sh -ec -- "rm -d ./empty_dir""#,
        r#"bash --command -- "rm -d ./empty_dir""#,
        r#"sh -c 'git -C . "$@"' _ reset --hard"#,
        r#"sh -c -- 'git -C . "$@"' _ reset --hard"#,
        r#"sh -c 'rm -d "$1"' _ ./empty_dir"#,
        r#"sh -c 'sh -c "$1"' _ "rm -d ./empty_dir""#,
        r"find src -maxdepth 0 -exec env rm -d ./empty_dir \;",
        r"find src -maxdepth 0 -exec env rm {} \;",
        r"find src -maxdepth 0 -exec git -C . reset --hard \;",
        r#"find src -maxdepth 0 -exec sh -c "rm -d ./empty_dir" \;"#,
        r"git -c alias.x='!rm -d ./empty_dir' x",
        r"git -c alias.x='!git -C . reset --hard' x",
        r"git -calias.x='!rm -d ./empty_dir' x",
        r"git -c core.fsmonitor='!rm -d ./empty_dir' status",
        r"git -c alias.x='reset --hard' x",
        r#""rm" -rf ./target"#,
        r#"sh -c "rm -rf ./target""#,
        "rm -rf ./target",
        "git reset --hard",
        "git clean -fd",
    ];
    for cmd in bypass_cmds {
        assert!(
            is_destructive_command(cmd),
            "is_destructive_command must catch `{cmd}`"
        );
        let decision =
            mgr.should_auto_approve("shell_exec", &serde_json::json!({ "command": cmd }));
        assert!(
            matches!(decision, YoloDecision::RequireConfirmation(_)),
            "YOLO must require confirmation for `{cmd}`, got {decision:?}"
        );
    }

    // Force-push via `find -exec` and `git -c alias` must also trigger `is_force_git_push`
    for push_cmd in [
        r"find src -maxdepth 0 -exec git -C . push --force \;",
        r"git -c alias.fp='!git push --force' fp",
        r#"sh -c -- "git -C . push --force""#,
        r#"sh -c 'git -C . "$@"' _ push --force"#,
    ] {
        assert!(
            is_force_git_push(push_cmd),
            "is_force_git_push must catch `{push_cmd}`"
        );
        assert!(
            is_destructive_command(push_cmd),
            "is_destructive_command must catch `{push_cmd}`"
        );
    }

    // 3. Grok `c5f280f2` Item 1: 8+ deep nested `sh -c` / `$(...)` must fail closed (`true` / RequireConfirmation)
    let mut deep_sh = "echo hi".to_string();
    for _ in 0..8 {
        deep_sh = format!("sh -c {}", shlex::try_quote(&deep_sh).unwrap());
    }
    assert!(
        is_destructive_command(&deep_sh),
        "8-deep nested sh -c must fail closed as destructive: {deep_sh}"
    );
    let deep_subst = "$(echo $(echo $(echo $(echo $(echo $(echo $(echo $(echo $(echo hi)))))))))";
    assert!(
        is_destructive_command(deep_subst),
        "8-deep nested $(...) must fail closed as destructive"
    );
    let sandbox_mgr = YoloManager::new(
        YoloConfig {
            enabled: true,
            allow_git_push: true,
            denied_paths: default_denied(),
            ..YoloConfig::fully_autonomous()
        }
        .with_sandbox_destructive(true),
    );
    assert!(
        matches!(
            sandbox_mgr
                .should_auto_approve("shell_exec", &serde_json::json!({ "command": deep_sh })),
            YoloDecision::RequireConfirmation(_)
        ),
        "8-deep nested sh -c must fail closed to RequireConfirmation even in sandbox YOLO"
    );
}

#[test]
fn test_yolo_blocks_in_workspace_volume_credential_segments() {
    let config = YoloConfig::fully_autonomous().with_destructive_shell(true);
    let manager = YoloManager::new(config);
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().canonicalize().unwrap();
    std::fs::create_dir_all(ws.join("data")).unwrap();
    std::fs::create_dir_all(ws.join(".azure")).unwrap();
    std::fs::create_dir_all(ws.join(".config/gcloud")).unwrap();
    std::fs::create_dir_all(ws.join("Library/Keychains")).unwrap();
    std::fs::write(ws.join(".netrc"), "machine x\n").unwrap();
    std::fs::write(ws.join(".npmrc"), "//registry/:_authToken=x\n").unwrap();
    std::fs::write(ws.join(".pypirc"), "[pypi]\n").unwrap();

    let root = crate::tools::workspace_root::WorkspaceRoot::fixed(ws.clone());
    crate::tools::workspace_root::sync_scope(root, || {
        let blocked_hosts = [
            "./.netrc".to_string(),
            "./.npmrc".to_string(),
            "./.pypirc".to_string(),
            "./.azure".to_string(),
            "./.config/gcloud".to_string(),
            "./Library/Keychains".to_string(),
            format!("{}/.netrc", ws.display()),
            format!("{}/.npmrc", ws.display()),
            format!("{}/.pypirc", ws.display()),
            format!("{}/.azure", ws.display()),
            format!("{}/.config/gcloud", ws.display()),
            format!("{}/Library/Keychains", ws.display()),
        ];

        for host in &blocked_hosts {
            let spec = format!("{host}:/mnt:ro");
            for tool in ["container_run", "compose_up"] {
                let args = serde_json::json!({
                    "image": "alpine",
                    "volumes": [spec]
                });
                let decision = manager.should_auto_approve(tool, &args);
                assert!(
                    matches!(decision, YoloDecision::Block(_)),
                    "YoloManager must block `{tool}` volume mount `{host}`, got {decision:?}"
                );
            }
        }

        let ok_args = serde_json::json!({
            "image": "alpine",
            "volumes": ["./data:/data:ro"]
        });
        assert_eq!(
            manager.should_auto_approve("container_run", &ok_args),
            YoloDecision::AutoApprove
        );
    });
}
