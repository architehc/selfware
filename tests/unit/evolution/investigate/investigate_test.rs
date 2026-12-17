use super::*;
use crate::evolution::tree_log::{compute_sha256, AttemptNode, AttemptStatus};
use std::path::Path;
use std::process::Command;

const TEST_BINARY_SHA256: &str = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";

fn make_test_node(id: &str, patch: &str, status: AttemptStatus) -> AttemptNode {
    let (metrics, sab_report_path) = if status == AttemptStatus::Evaluated {
        let dummy_report = std::env::temp_dir().join(format!("test_sab_report_{id}.json"));
        let report_body = serde_json::json!({
            "schema": "sab-report/1",
            "binary_sha256": TEST_BINARY_SHA256,
            "aggregate_score": 85.0,
            "scenarios_expected": 1,
            "scenarios": [{
                "name": "test_scenario",
                "score": 85.0,
                "tests_passed": true,
                "broken_tests_fixed": false,
                "clean_exit": true,
                "duration_secs": 1
            }]
        });
        let _ = std::fs::write(&dummy_report, serde_json::to_string(&report_body).unwrap());
        (
            Some(crate::evolution::FitnessMetrics {
                sab_score: 85.0,
                tokens_used: Some(1500),
                token_budget: 100_000,
                wall_clock_secs: 1.2,
                timeout_secs: 60.0,
                full_evaluation_secs: Some(1.2),
                test_pass_pct: 100.0,
                binary_size_mb: 15.0,
                max_binary_size_mb: 50.0,
                tests_passed: 10,
                tests_total: 10,
                visual_score: 100.0,
                compile_verified: Some(true),
                test_verified: Some(true),
                clippy_verified: Some(true),
                rustfmt_verified: Some(true),
            }),
            Some(dummy_report),
        )
    } else {
        (None, None)
    };

    AttemptNode {
        id: id.to_string(),
        parent_id: Some("att-baseline".to_string()),
        generation: 1,
        branch_id: "branch-1".to_string(),
        hypothesis_id: format!("hyp-{id}"),
        description: "Test hypothesis for investigate engine".to_string(),
        diff_sha256: compute_sha256(patch.as_bytes()),
        patch: Some(patch.to_string()),
        sab_report_path,
        metrics,
        composite_score: if status == AttemptStatus::Evaluated {
            Some(0.85)
        } else {
            None
        },
        tokens_used: Some(1500),
        wall_time_ms: 1200,
        status,
        failure_class: None,
        failure_reason: None,
        output_tail: None,
        binary_sha256: if status == AttemptStatus::Evaluated {
            Some(TEST_BINARY_SHA256.to_string())
        } else {
            None
        },
        base_commit: Some("deadbeef0123456789".to_string()),
        committed_commit: None,
        action_type: if status == AttemptStatus::Baseline || id.contains("baseline") {
            None
        } else {
            Some(crate::evolution::ActionType::OpenRoot)
        },
        git_tree_id: None,
        created_at: "2026-09-18T20:00:00Z".to_string(),
    }
}

#[test]
fn test_scan_patch_detects_unchecked_unwrap_in_production() {
    let repo_root = Path::new("/workspace");
    let patch = r#"[{"file": "src/tools/worker.rs", "search": "let x = foo();", "replace": "let x = foo().unwrap();"}]"#;
    let (findings, citations) =
        scan_patch_for_opaque_structures(patch, repo_root, "att-test", None);

    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].category, OpaqueCategory::UncheckedUnwrap);
    assert_eq!(findings[0].severity, FindingSeverity::Critical);
    assert!(findings[0].title.contains("Unchecked panic vector"));
    assert_eq!(citations.len(), 1);
    assert_eq!(citations[0].file_path, "src/tools/worker.rs");
    assert_eq!(citations[0].line_range, (0, 0));
    assert!(citations[0]
        .hyperlink
        .contains("/workspace/src/tools/worker.rs"));
}

#[test]
fn test_scan_patch_extracts_real_line_numbers_when_file_exists() {
    let temp = tempfile::tempdir().unwrap();
    let repo_root = temp.path();
    std::fs::create_dir_all(repo_root.join("src/tools")).unwrap();
    std::fs::write(
        repo_root.join("src/tools/worker.rs"),
        "// header\n// context\nlet x = foo();\n// footer\n",
    )
    .unwrap();

    let patch = r#"[{"file": "src/tools/worker.rs", "search": "let x = foo();", "replace": "let x = foo().unwrap();"}]"#;
    let (findings, citations) =
        scan_patch_for_opaque_structures(patch, repo_root, "att-real-lines", None);

    assert_eq!(findings.len(), 1);
    assert_eq!(citations.len(), 1);
    // Line range grounded in search text at line 3 of the actual file
    assert_eq!(citations[0].line_range, (3, 3));
    assert!(citations[0]
        .hyperlink
        .ends_with("src/tools/worker.rs#L3-L3"));
}

#[test]
fn test_extract_symbols_from_patch_real_extraction() {
    let patch = r#"[{"file": "src/algo.rs", "search": "// empty", "replace": "pub fn compute_hash() {}\npub struct StateTracker {}\npub enum ErrorKind {}"}]"#;
    let symbols = extract_symbols_from_patch(patch);
    assert_eq!(symbols, vec!["ErrorKind", "StateTracker", "compute_hash"]);

    let empty_patch = r#"[{"file": "src/algo.rs", "search": "x = 1;", "replace": "x = 2;"}]"#;
    let empty_symbols = extract_symbols_from_patch(empty_patch);
    assert!(
        empty_symbols.is_empty(),
        "Should be empty when no symbols declared"
    );
}

#[test]
fn test_extract_touched_files_and_safety_gate_on_unified_diff() {
    let repo_root = Path::new("/workspace");
    let patch = "--- a/src/evolution/daemon.rs\n+++ b/src/evolution/daemon.rs\n@@ -1,3 +1,3 @@\n-old\n+new\n";
    let touched = extract_touched_files(patch);
    assert_eq!(touched, vec!["src/evolution/daemon.rs"]);

    let node = make_test_node("att-diff-protected", patch, AttemptStatus::Evaluated);
    let dossier = investigate_attempt(&node, repo_root);

    // Protected path in unified diff must be detected
    assert!(!dossier.degrees.degree_5_safety.protected_paths_clean);
    assert!(dossier.consensus.has_safety_veto);
    assert_eq!(
        dossier.consensus.decision,
        GovernanceDecision::HardRejectVeto
    );
}

#[test]
fn test_simulate_10000_reviewer_governance_rejects_unverified_build_failed() {
    // Finding 2: BuildFailed must NEVER receive approval, even with 0 heuristic findings
    let node = make_test_node("att-build-failed", "", AttemptStatus::BuildFailed);
    let findings = Vec::new();
    let safety = Degree5Safety {
        protected_paths_clean: true,
        rule1_verified: false,
        merkle_tree_equality: None,
        has_killswitch_bypass: false,
    };

    let consensus = simulate_10000_reviewer_governance(&node, &findings, &safety);
    assert_eq!(consensus.decision, GovernanceDecision::HardRejectVeto);
    assert_eq!(consensus.votes_approve, 0);
    assert!(consensus.votes_veto >= 1);
}

#[test]
fn test_scan_patch_detects_implicit_constant() {
    let repo_root = Path::new("/workspace");
    let patch = r#"[{"file": "src/tools/runner.rs", "search": "let timeout = default;", "replace": "let timeout = 5000;"}]"#;
    let (findings, _) = scan_patch_for_opaque_structures(patch, repo_root, "att-test", None);

    assert!(findings
        .iter()
        .any(|f| f.category == OpaqueCategory::ImplicitConstant));
}

#[test]
fn test_scan_patch_detects_undocumented_public_api() {
    let repo_root = Path::new("/workspace");
    let patch = r#"[{"file": "src/tools/api.rs", "search": "// empty", "replace": "pub fn execute_action() -> bool { true }"}]"#;
    let (findings, _) = scan_patch_for_opaque_structures(patch, repo_root, "att-test", None);

    assert!(findings
        .iter()
        .any(|f| f.category == OpaqueCategory::UndocumentedPublicApi));

    // Documented `pub fn` in JSON search-replace must NOT trigger UndocumentedPublicApi
    let doc_patch = r#"[{"file": "src/tools/api.rs", "search": "// empty", "replace": "/// Executes the action.\n#[inline]\npub fn execute_action() -> bool { true }"}]"#;
    let (doc_findings, _) = scan_patch_for_opaque_structures(doc_patch, repo_root, "att-doc", None);
    assert!(
        !doc_findings
            .iter()
            .any(|f| f.category == OpaqueCategory::UndocumentedPublicApi),
        "Documented pub fn in JSON patch must not be flagged as UndocumentedPublicApi"
    );

    // Documented `pub fn` in unified diff must NOT trigger UndocumentedPublicApi
    let doc_diff = "--- a/src/tools/api.rs\n+++ b/src/tools/api.rs\n@@ -1,1 +1,3 @@\n+/// Executes the action.\n+#[must_use]\n+pub fn execute_action() -> bool { true }\n";
    let (diff_findings, _) =
        scan_patch_for_opaque_structures(doc_diff, repo_root, "att-doc-diff", None);
    assert!(
        !diff_findings
            .iter()
            .any(|f| f.category == OpaqueCategory::UndocumentedPublicApi),
        "Documented pub fn in unified diff must not be flagged as UndocumentedPublicApi"
    );
}

#[test]
fn test_scan_patch_detects_silent_fallback() {
    let repo_root = Path::new("/workspace");
    let patch = r#"[{"file": "src/tools/loader.rs", "search": "let v = get_data();", "replace": "let v = get_data().unwrap_or_default();"}]"#;
    let (findings, _) = scan_patch_for_opaque_structures(patch, repo_root, "att-test", None);

    assert!(findings
        .iter()
        .any(|f| f.category == OpaqueCategory::SilentFallback));
}

#[test]
fn test_simulate_10000_reviewer_governance_veto_on_safety() {
    let node = make_test_node("att-safety-fail", "", AttemptStatus::SafetyRejected);
    let findings = Vec::new();
    let safety = Degree5Safety {
        protected_paths_clean: false,
        rule1_verified: false,
        merkle_tree_equality: None,
        has_killswitch_bypass: false,
    };

    let consensus = simulate_10000_reviewer_governance(&node, &findings, &safety);
    assert_eq!(consensus.total_reviewers, 4);
    assert!(consensus.has_safety_veto);
    assert_eq!(consensus.decision, GovernanceDecision::HardRejectVeto);
    assert!(consensus.votes_veto >= 1);
}

#[test]
fn test_simulate_10000_reviewer_governance_approve_on_clean_mutation() {
    // 1. Empty patch and unrecorded Merkle tree equality are UNMEASURED on SWE + Safety
    // and must NOT receive ApproveForPromotion.
    let unmeasured_node = make_test_node("att-clean-unmeasured", "", AttemptStatus::Evaluated);
    let findings = Vec::new();
    let unrecorded_safety = Degree5Safety {
        protected_paths_clean: true,
        rule1_verified: true,
        merkle_tree_equality: None,
        has_killswitch_bypass: false,
    };

    let unmeasured_consensus =
        simulate_10000_reviewer_governance(&unmeasured_node, &findings, &unrecorded_safety);
    assert_eq!(unmeasured_consensus.total_reviewers, 4);
    assert!(!unmeasured_consensus.has_safety_veto);
    assert_ne!(
        unmeasured_consensus.decision,
        GovernanceDecision::ApproveForPromotion
    );
    assert_eq!(
        unmeasured_consensus.decision,
        GovernanceDecision::QuarantineForExperimentation
    );
    assert_eq!(unmeasured_consensus.votes_approve, 2);
    assert_eq!(unmeasured_consensus.votes_clarification, 2);
    assert!(unmeasured_consensus.perspectives[0]
        .assessment
        .starts_with("UNMEASURED:"));
    assert!(unmeasured_consensus.perspectives[2]
        .assessment
        .starts_with("UNMEASURED:"));

    // 2. When non-empty patch has `rustfmt_verified: None` (rustfmt skipped or unrecorded),
    // SWE must emit `UNMEASURED:` and withhold `ApproveForPromotion`.
    let measured_patch =
        r#"[{"file": "src/tools/helper.rs", "search": "// a", "replace": "// b"}]"#;
    let measured_node = make_test_node(
        "att-clean-measured",
        measured_patch,
        AttemptStatus::Evaluated,
    );
    let measured_safety = Degree5Safety {
        protected_paths_clean: true,
        rule1_verified: true,
        merkle_tree_equality: Some(true),
        has_killswitch_bypass: false,
    };

    let mut skipped_fmt_node = measured_node.clone();
    skipped_fmt_node
        .metrics
        .as_mut()
        .expect("metrics")
        .rustfmt_verified = None;
    let skipped_fmt_consensus =
        simulate_10000_reviewer_governance(&skipped_fmt_node, &findings, &measured_safety);
    assert_ne!(
        skipped_fmt_consensus.decision,
        GovernanceDecision::ApproveForPromotion
    );
    assert_eq!(
        skipped_fmt_consensus.decision,
        GovernanceDecision::ConditionalClarification
    );
    assert_eq!(skipped_fmt_consensus.votes_approve, 3);
    assert_eq!(skipped_fmt_consensus.votes_clarification, 1);
    assert!(
        skipped_fmt_consensus.perspectives[2]
            .assessment
            .starts_with("UNMEASURED:")
            && skipped_fmt_consensus.perspectives[2]
                .assessment
                .contains("Candidate missing recorded verification for [rustfmt]"),
        "expected UNMEASURED rustfmt assessment, got: {}",
        skipped_fmt_consensus.perspectives[2].assessment
    );

    // 3. When all 4 panels are genuinely measured (Merkle tree verified, measured runtime,
    // non-empty evaluated patch with `rustfmt_verified: Some(true)`, and validated SAB report),
    // governance approves for promotion.
    let consensus = simulate_10000_reviewer_governance(&measured_node, &findings, &measured_safety);
    assert_eq!(consensus.total_reviewers, 4);
    assert!(!consensus.has_safety_veto);
    assert_eq!(consensus.decision, GovernanceDecision::ApproveForPromotion);
    assert_eq!(consensus.votes_approve, 4);
    assert_eq!(consensus.consensus_score, 1.0);
    for perspective in &consensus.perspectives {
        assert!(
            perspective.assessment.starts_with("PASS:"),
            "approved panel {} must emit PASS: {}",
            perspective.name,
            perspective.assessment
        );
    }
}

#[test]
fn test_systems_panel_withholds_pass_when_full_attempt_wall_time_exceeds_timeout() {
    let measured_patch =
        r#"[{"file": "src/tools/helper.rs", "search": "// a", "replace": "// b"}]"#;
    let mut node = make_test_node("att-over-wall", measured_patch, AttemptStatus::Evaluated);
    let metrics = node.metrics.as_mut().expect("metrics");
    metrics.wall_clock_secs = 100.0;
    metrics.timeout_secs = 3600.0;
    node.wall_time_ms = 3_700_000; // 3700s > 3600s configured timeout

    let safety = Degree5Safety {
        protected_paths_clean: true,
        rule1_verified: true,
        merkle_tree_equality: Some(true),
        has_killswitch_bypass: false,
    };

    let consensus = simulate_10000_reviewer_governance(&node, &[], &safety);
    assert_ne!(
        consensus.decision,
        GovernanceDecision::ApproveForPromotion,
        "full-attempt wall_time_ms exceeding timeout_secs must withhold ApproveForPromotion"
    );
    let sys_panel = &consensus.perspectives[1];
    assert_eq!(sys_panel.votes_approve, 0);
    assert!(
        !sys_panel.assessment.starts_with("PASS:"),
        "Systems panel must not emit PASS when wall_time_ms exceeds timeout: {}",
        sys_panel.assessment
    );
    assert!(
        sys_panel.assessment.contains("3700000ms") && sys_panel.assessment.contains("3600.0s"),
        "Systems panel must name full-attempt wall_time_ms vs timeout_secs: {}",
        sys_panel.assessment
    );
}

#[test]
fn test_investigate_attempt_full_6_degrees() {
    let repo_root = Path::new("/workspace");
    let patch = r#"[{"file": "src/tools/helper.rs", "search": "// a", "replace": "// b"}]"#;
    let node = make_test_node("att-full", patch, AttemptStatus::Evaluated);

    let dossier = investigate_attempt(&node, repo_root);
    assert_eq!(dossier.attempt_id, "att-full");
    assert_eq!(
        dossier.degrees.degree_1_intent.hypothesis_id,
        "hyp-att-full"
    );
    assert_eq!(
        dossier.degrees.degree_2_syntax.files_touched,
        vec!["src/tools/helper.rs"]
    );
    assert_eq!(
        dossier.degrees.degree_4_empirical.status,
        AttemptStatus::Evaluated
    );
    assert!(dossier.degrees.degree_5_safety.protected_paths_clean);
    assert_eq!(dossier.degrees.degree_6_lineage.generation, 1);
    // `git_tree_id` is None on this fixture, so Merkle tree equality is unrecorded ->
    // 3/4 panels measured PASS + 1 UNMEASURED clarification, blocking ApproveForPromotion.
    assert_eq!(
        dossier.consensus.decision,
        GovernanceDecision::ConditionalClarification
    );
}

#[test]
fn test_export_markdown_renders_table_and_consensus() {
    let repo_root = Path::new("/workspace");
    let patch = r#"[{"file": "src/tools/worker.rs", "search": "let x = foo();", "replace": "let x = foo().unwrap();"}]"#;
    let node = make_test_node("att-doc", patch, AttemptStatus::Evaluated);

    let dossier = investigate_attempt(&node, repo_root);
    let md = export_markdown(&dossier);

    assert!(md.contains("# RSI Investigative Review Dossier: `att-doc`"));
    assert!(md.contains("## 1. The 6 Degrees of Grounded Connection"));
    assert!(md.contains("## 2. Opaque Structure Findings"));
    assert!(md.contains("## 3. Maximum-Power Grounded Citations"));
    assert!(md.contains("## 4. Deterministic Static Governance (4-Check Panel)"));
    assert!(md.contains("Frontier Safety & Boundary Compliance"));
    assert!(md.contains("Merkle Tree: `Unmeasured / Not recorded in attempt node`"));
}

#[test]
fn test_scan_patch_detects_blast_radius_and_contract_breakage() {
    let repo_root = Path::new("/workspace");
    // 1. JSON edit modifying protected path
    let patch_blast =
        r#"[{"file": "src/safety/checker.rs", "search": "x = 1;", "replace": "x = 2;"}]"#;
    let (findings_blast, _) =
        scan_patch_for_opaque_structures(patch_blast, repo_root, "att-blast", None);
    assert!(findings_blast
        .iter()
        .any(|f| f.category == OpaqueCategory::BlastRadiusLeak));

    // 2. JSON edit deleting pub fn contract
    let patch_contract = r#"[{"file": "src/tools/api.rs", "search": "pub fn old_api() -> bool { true }", "replace": "fn old_api() -> bool { true }"}]"#;
    let (findings_contract, _) =
        scan_patch_for_opaque_structures(patch_contract, repo_root, "att-contract", None);
    assert!(findings_contract
        .iter()
        .any(|f| f.category == OpaqueCategory::ContractBreakage));

    // 3. Unified diff deleting pub fn contract
    let patch_diff_contract = "--- a/src/tools/api.rs\n+++ b/src/tools/api.rs\n@@ -1,3 +1,1 @@\n-pub fn deleted_api() {}\n";
    let (findings_diff, _) =
        scan_patch_for_opaque_structures(patch_diff_contract, repo_root, "att-diff-contract", None);
    assert!(findings_diff
        .iter()
        .any(|f| f.category == OpaqueCategory::ContractBreakage));
}

#[test]
fn test_investigation_report_path_is_protected() {
    use crate::evolution::is_protected;
    assert!(is_protected(Path::new(
        ".selfware/investigation_report_latest.md"
    )));
    assert!(is_protected(Path::new(".selfware/attempts/run_123.jsonl")));
}

#[test]
fn test_find_affected_callers_real_lookup() {
    let temp = tempfile::tempdir().unwrap();
    let repo_root = temp.path();
    std::fs::create_dir_all(repo_root.join("src/module_a")).unwrap();
    std::fs::create_dir_all(repo_root.join("src/module_b")).unwrap();

    std::fs::write(
        repo_root.join("src/module_a/lib.rs"),
        "pub fn target_action() {}\n",
    )
    .unwrap();
    std::fs::write(
        repo_root.join("src/module_b/caller.rs"),
        "use crate::module_a::target_action;\nfn call_it() { target_action(); }\n",
    )
    .unwrap();
    let private = repo_root.join("src/.claude/worktrees");
    std::fs::create_dir_all(&private).unwrap();
    std::fs::write(
        private.join("private.rs"),
        "fn leaked() { target_action(); }\n",
    )
    .unwrap();

    let symbols = vec!["target_action".to_string()];
    let files_touched = vec!["src/module_a/lib.rs".to_string()];
    let callers = find_affected_callers(repo_root, &symbols, &files_touched);

    assert_eq!(callers.len(), 1);
    assert!(callers[0].contains("src/module_b/caller.rs"));
    assert!(callers[0].contains("target_action"));
}

#[test]
fn test_make_citation_hashes_lines_at_base_commit_not_dirty_worktree() {
    let temp = tempfile::tempdir().unwrap();
    let repo_root = temp.path();

    let run_git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .env_remove("GIT_INDEX_FILE")
            .args(args)
            .current_dir(repo_root)
            .output()
            .expect("git cmd failed");
        assert!(output.status.success());
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    };

    run_git(&["init", "-b", "main"]);
    run_git(&["config", "user.email", "test@example.com"]);
    run_git(&["config", "user.name", "Test Runner"]);

    std::fs::create_dir_all(repo_root.join("src")).unwrap();
    let original_content = "pub fn greet() {\n    let x = foo();\n    println!(\"done\");\n}\n";
    std::fs::write(repo_root.join("src/lib.rs"), original_content).unwrap();
    run_git(&["add", "src/lib.rs"]);
    run_git(&["commit", "-m", "base commit"]);
    let base_commit = run_git(&["rev-parse", "HEAD"]);

    // Dirty worktree change: mutate the line in the working tree
    let dirty_content = "pub fn greet() {\n    let x = bar();\n    println!(\"done\");\n}\n";
    std::fs::write(repo_root.join("src/lib.rs"), dirty_content).unwrap();

    // Patch targets the code at base_commit
    let patch = r#"[{"file": "src/lib.rs", "search": "let x = foo();", "replace": "let x = foo().unwrap();"}]"#;
    let (findings, citations) = scan_patch_for_opaque_structures(
        patch,
        repo_root,
        "att-citation-commit",
        Some(&base_commit),
    );

    assert_eq!(findings.len(), 1);
    assert_eq!(citations.len(), 1);
    let cit = &citations[0];
    assert_eq!(cit.file_path, "src/lib.rs");
    assert_eq!(cit.line_range, (2, 2));
    assert_eq!(cit.git_commit.as_deref(), Some(base_commit.as_str()));

    // Offending evidence excerpt displays the actual defect with unwrap
    assert_eq!(cit.exact_excerpt, "let x = foo().unwrap();");
    let expected_hash = compute_sha256("let x = foo().unwrap();".as_bytes());
    assert_eq!(cit.content_hash, expected_hash);

    // Pre-mutation baseline excerpt extracted from base_commit
    assert_eq!(cit.before_excerpt.as_deref(), Some("    let x = foo();"));
    assert_eq!(
        cit.after_excerpt.as_deref(),
        Some("let x = foo().unwrap();")
    );

    // Hyperlink points to clickable file URI for local navigation
    assert!(cit.hyperlink.starts_with("file://"));
    assert!(cit.hyperlink.ends_with("src/lib.rs#L2-L2"));
}

#[test]
fn test_validate_benchmark_report_structural_checks() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();

    let node = make_test_node("att-bench-struct", "", AttemptStatus::Evaluated);

    // 1. Nonexistent path
    let missing = dir.join("missing.json");
    let err = validate_benchmark_report(&missing, &node).unwrap_err();
    assert!(err.contains("does not exist"));

    // 2. Directory instead of file
    let subdir = dir.join("sub_dir");
    std::fs::create_dir(&subdir).unwrap();
    let err = validate_benchmark_report(&subdir, &node).unwrap_err();
    assert!(err.contains("not a regular file"));

    // 3. 0-byte file
    let empty_file = dir.join("empty.json");
    std::fs::write(&empty_file, "").unwrap();
    let err = validate_benchmark_report(&empty_file, &node).unwrap_err();
    assert!(err.contains("empty (0 bytes)"));

    // 4. Corrupted JSON
    let corrupt_file = dir.join("corrupt.json");
    std::fs::write(&corrupt_file, "{not_valid_json}").unwrap();
    let err = validate_benchmark_report(&corrupt_file, &node).unwrap_err();
    assert!(err.contains("corrupted JSON"));

    // 5. Schema mismatch
    let bad_schema = dir.join("bad_schema.json");
    let bad_body = serde_json::json!({
        "schema": "unsupported-schema/99",
        "aggregate_score": 85.0
    });
    std::fs::write(&bad_schema, serde_json::to_string(&bad_body).unwrap()).unwrap();
    let err = validate_benchmark_report(&bad_schema, &node).unwrap_err();
    assert!(err.contains("schema mismatch"));

    // 6. Score mismatch
    let score_mismatch = dir.join("score_mismatch.json");
    let mismatch_body = serde_json::json!({
        "schema": "sab-report/1",
        "aggregate_score": 42.0, // expected 85.0
        "scenarios_expected": 1,
        "scenarios": [{
            "name": "s1",
            "score": 42.0,
            "tests_passed": true,
            "broken_tests_fixed": false,
            "clean_exit": true,
            "duration_secs": 1
        }]
    });
    std::fs::write(
        &score_mismatch,
        serde_json::to_string(&mismatch_body).unwrap(),
    )
    .unwrap();
    let err = validate_benchmark_report(&score_mismatch, &node).unwrap_err();
    assert!(err.contains("score mismatch"));

    // 7. Binary sha256 mismatch
    let mut node_with_sha = node.clone();
    node_with_sha.binary_sha256 = Some("expected_binary_hash_123456".to_string());
    let sha_mismatch = dir.join("sha_mismatch.json");
    let sha_body = serde_json::json!({
        "schema": "sab-report/1",
        "binary_sha256": "wrong_hash_9999",
        "aggregate_score": 85.0,
        "scenarios_expected": 1,
        "scenarios": [{
            "name": "s1",
            "score": 85.0,
            "tests_passed": true,
            "broken_tests_fixed": false,
            "clean_exit": true,
            "duration_secs": 1
        }]
    });
    std::fs::write(&sha_mismatch, serde_json::to_string(&sha_body).unwrap()).unwrap();
    let err = validate_benchmark_report(&sha_mismatch, &node_with_sha).unwrap_err();
    assert!(err.contains("binary_sha256 mismatch"));

    // 8. Structurally valid report matching candidate
    let valid_file = dir.join("valid.json");
    let valid_body = serde_json::json!({
        "schema": "sab-report/1",
        "binary_sha256": "expected_binary_hash_123456",
        "aggregate_score": 85.0,
        "scenarios_expected": 1,
        "scenarios": [{
            "name": "s1",
            "score": 85.0,
            "tests_passed": true,
            "broken_tests_fixed": false,
            "clean_exit": true,
            "duration_secs": 1
        }]
    });
    std::fs::write(&valid_file, serde_json::to_string(&valid_body).unwrap()).unwrap();
    assert!(validate_benchmark_report(&valid_file, &node_with_sha).is_ok());

    // 9. Duplicate scenario names rejected
    let dup_file = dir.join("dup_names.json");
    let dup_body = serde_json::json!({
        "schema": "sab-report/1",
        "binary_sha256": "expected_binary_hash_123456",
        "aggregate_score": 85.0,
        "scenarios_expected": 2,
        "scenarios": [
            {
                "name": "dup_scenario",
                "score": 85.0,
                "tests_passed": true,
                "broken_tests_fixed": false,
                "clean_exit": true,
                "duration_secs": 1
            },
            {
                "name": "dup_scenario",
                "score": 85.0,
                "tests_passed": true,
                "broken_tests_fixed": false,
                "clean_exit": true,
                "duration_secs": 1
            }
        ]
    });
    std::fs::write(&dup_file, serde_json::to_string(&dup_body).unwrap()).unwrap();
    let err_dup = validate_benchmark_report(&dup_file, &node_with_sha).unwrap_err();
    assert!(err_dup.contains("duplicate scenario name"));

    // 10. Out-of-range score rejected
    let oob_file = dir.join("oob_score.json");
    let oob_body = serde_json::json!({
        "schema": "sab-report/1",
        "binary_sha256": "expected_binary_hash_123456",
        "aggregate_score": 105.0,
        "scenarios_expected": 1,
        "scenarios": [{
            "name": "s1",
            "score": 105.0,
            "tests_passed": true,
            "broken_tests_fixed": false,
            "clean_exit": true,
            "duration_secs": 1
        }]
    });
    std::fs::write(&oob_file, serde_json::to_string(&oob_body).unwrap()).unwrap();
    let err_oob = validate_benchmark_report(&oob_file, &node_with_sha).unwrap_err();
    assert!(err_oob.contains("invalid score"));

    // 11. Missing required boolean field (broken_tests_fixed) rejected
    let missing_field_file = dir.join("missing_field.json");
    let missing_field_body = serde_json::json!({
        "schema": "sab-report/1",
        "binary_sha256": "expected_binary_hash_123456",
        "aggregate_score": 85.0,
        "scenarios_expected": 1,
        "scenarios": [{
            "name": "s1",
            "score": 85.0,
            "tests_passed": true,
            // broken_tests_fixed missing
            "clean_exit": true,
            "duration_secs": 1
        }]
    });
    std::fs::write(
        &missing_field_file,
        serde_json::to_string(&missing_field_body).unwrap(),
    )
    .unwrap();
    let err_missing = validate_benchmark_report(&missing_field_file, &node_with_sha).unwrap_err();
    assert!(err_missing.contains("broken_tests_fixed"));

    // 12. Missing scenarios_expected rejected
    let no_expected_file = dir.join("no_expected.json");
    let no_expected_body = serde_json::json!({
        "schema": "sab-report/1",
        "binary_sha256": "expected_binary_hash_123456",
        "aggregate_score": 85.0,
        "scenarios": [{
            "name": "s1",
            "score": 85.0,
            "tests_passed": true,
            "broken_tests_fixed": false,
            "clean_exit": true,
            "duration_secs": 1
        }]
    });
    std::fs::write(
        &no_expected_file,
        serde_json::to_string(&no_expected_body).unwrap(),
    )
    .unwrap();
    let err_no_exp = validate_benchmark_report(&no_expected_file, &node_with_sha).unwrap_err();
    assert!(err_no_exp.contains("scenarios_expected"));
}

#[test]
fn test_simulate_10000_reviewer_governance_vetoes_on_corrupt_benchmark_report() {
    let temp = tempfile::tempdir().unwrap();
    let report_path = temp.path().join("corrupt_report.json");
    std::fs::write(&report_path, "not json content").unwrap();

    let mut node = make_test_node("att-corrupt-bench", "", AttemptStatus::Evaluated);
    node.sab_report_path = Some(report_path);

    let findings = Vec::new();
    let safety = Degree5Safety {
        protected_paths_clean: true,
        rule1_verified: true,
        merkle_tree_equality: None,
        has_killswitch_bypass: false,
    };

    let consensus = simulate_10000_reviewer_governance(&node, &findings, &safety);
    assert_eq!(consensus.decision, GovernanceDecision::HardRejectVeto);
    assert!(consensus
        .deliberation_summary
        .contains("VETO: Integrity failure"));
}

#[test]
fn test_sweep_orphaned_runs_closes_unended_runs() {
    let temp = tempfile::tempdir().unwrap();
    let repo_root = temp.path();

    let log_path = repo_root.join(".evolution-log.jsonl");
    let sample_log = concat!(
        "{\"event\":\"start\",\"run_id\":\"run_1\"}\n",
        "{\"event\":\"start\",\"run_id\":\"run_2\"}\n",
        "{\"event\":\"run_end\",\"run_id\":\"run_1\",\"outcome\":\"completed\"}\n",
        "{\"event\":\"start\",\"run_id\":\"run_3\"}\n"
    );
    std::fs::write(&log_path, sample_log).unwrap();

    // Run startup sweep
    let closed = crate::evolution::daemon::sweep_orphaned_runs(repo_root);
    assert_eq!(closed, 2, "run_2 and run_3 should be marked as killed");

    // Second sweep should find 0 orphaned runs
    let closed_again = crate::evolution::daemon::sweep_orphaned_runs(repo_root);
    assert_eq!(closed_again, 0);

    // Verify log content has run_end events with outcome: killed
    let updated_content = std::fs::read_to_string(&log_path).unwrap();
    assert!(updated_content.contains("\"run_id\":\"run_2\""));
    assert!(updated_content.contains("\"outcome\":\"killed\""));
    assert!(updated_content.contains("\"run_id\":\"run_3\""));
}

#[test]
fn test_simulate_10000_reviewer_governance_blocks_approval_when_benchmark_missing() {
    let patch = r#"[{"file": "src/tools/helper.rs", "search": "// a", "replace": "// b"}]"#;
    let mut node = make_test_node("att-no-bench", patch, AttemptStatus::Evaluated);
    node.sab_report_path = None; // benchmark report missing

    let findings = Vec::new();
    let safety = Degree5Safety {
        protected_paths_clean: true,
        rule1_verified: true,
        merkle_tree_equality: Some(true),
        has_killswitch_bypass: false,
    };

    let consensus = simulate_10000_reviewer_governance(&node, &findings, &safety);
    assert_eq!(
        consensus.decision,
        GovernanceDecision::ConditionalClarification,
        "Approval must be blocked when benchmark report is missing"
    );
    assert!(consensus.votes_approve < 4);
    assert!(
        consensus
            .deliberation_summary
            .contains("ConditionalClarification")
            || consensus.deliberation_summary.contains("75.0%")
    );
}

#[test]
fn test_simulate_10000_reviewer_governance_vetoes_on_diff_hash_mismatch() {
    let mut node = make_test_node("att-hash-mismatch", "valid_patch", AttemptStatus::Evaluated);
    node.diff_sha256 =
        "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_string(); // forged hash

    let findings = Vec::new();
    let safety = Degree5Safety {
        protected_paths_clean: true,
        rule1_verified: true,
        merkle_tree_equality: None,
        has_killswitch_bypass: false,
    };

    let consensus = simulate_10000_reviewer_governance(&node, &findings, &safety);
    assert_eq!(
        consensus.decision,
        GovernanceDecision::HardRejectVeto,
        "Cryptographic patch mismatch must trigger hard reject veto"
    );
    assert!(consensus.has_safety_veto && consensus.votes_veto >= 1);
}

#[test]
fn test_validate_benchmark_report_resolved_relative_path_and_schema() {
    let temp = tempfile::tempdir().unwrap();
    let repo_root = temp.path();

    let rel_dir = std::path::PathBuf::from(".selfware/reports/sab-test1");
    let full_dir = repo_root.join(&rel_dir);
    std::fs::create_dir_all(&full_dir).unwrap();

    let rel_report = rel_dir.join("sab_report.json");
    let full_report = repo_root.join(&rel_report);

    let valid_report = serde_json::json!({
        "schema": "sab-report/1",
        "binary_sha256": "fake_sha_for_test",
        "aggregate_score": 85.0,
        "scenarios_expected": 2,
        "scenarios": [
            {
                "name": "scenario_a",
                "score": 80.0,
                "tests_passed": true,
                "broken_tests_fixed": false,
                "clean_exit": true,
                "duration_secs": 1
            },
            {
                "name": "scenario_b",
                "score": 90.0,
                "tests_passed": true,
                "broken_tests_fixed": false,
                "clean_exit": true,
                "duration_secs": 1
            }
        ]
    });
    std::fs::write(&full_report, serde_json::to_string(&valid_report).unwrap()).unwrap();

    let metrics = crate::evolution::FitnessMetrics {
        sab_score: 85.0,
        tokens_used: Some(500),
        token_budget: 100_000,
        wall_clock_secs: 2.5,
        timeout_secs: 60.0,
        full_evaluation_secs: Some(2.5),
        test_pass_pct: 85.0,
        binary_size_mb: 4.0,
        max_binary_size_mb: 50.0,
        tests_passed: 17,
        tests_total: 20,
        visual_score: 100.0,
        compile_verified: None,
        test_verified: None,
        clippy_verified: None,
        rustfmt_verified: None,
    };

    let mut node = make_test_node("att-test1", "", AttemptStatus::Evaluated);
    node.binary_sha256 = Some("fake_sha_for_test".to_string());
    node.metrics = Some(metrics);

    // Resolving relative path with repo_root succeeds
    let res = validate_benchmark_report_resolved(&rel_report, Some(repo_root), &node);
    assert!(
        res.is_ok(),
        "Valid relative report must validate successfully: {:?}",
        res.err()
    );

    // Schema mismatch fails
    let bad_schema = serde_json::json!({
        "schema": "unknown-schema/99",
        "aggregate_score": 85.0,
        "scenarios_expected": 1,
        "scenarios": [
            {
                "name": "scenario_a",
                "score": 85.0,
                "tests_passed": true,
                "broken_tests_fixed": false,
                "clean_exit": true,
                "duration_secs": 1
            }
        ]
    });
    std::fs::write(&full_report, serde_json::to_string(&bad_schema).unwrap()).unwrap();
    let res_schema = validate_benchmark_report_resolved(&rel_report, Some(repo_root), &node);
    assert!(res_schema.is_err());
    assert!(res_schema.unwrap_err().contains("schema mismatch"));

    // Inconsistent aggregate score vs scenario average fails
    let inconsistent_score = serde_json::json!({
        "schema": "sab-report/1",
        "binary_sha256": "fake_sha_for_test",
        "aggregate_score": 50.0, // scenario average is (80+90)/2 = 85.0 != 50.0
        "scenarios_expected": 2,
        "scenarios": [
            {
                "name": "scenario_a",
                "score": 80.0,
                "tests_passed": true,
                "broken_tests_fixed": false,
                "clean_exit": true,
                "duration_secs": 1
            },
            {
                "name": "scenario_b",
                "score": 90.0,
                "tests_passed": true,
                "broken_tests_fixed": false,
                "clean_exit": true,
                "duration_secs": 1
            }
        ]
    });
    std::fs::write(
        &full_report,
        serde_json::to_string(&inconsistent_score).unwrap(),
    )
    .unwrap();
    let res_score = validate_benchmark_report_resolved(&rel_report, Some(repo_root), &node);
    assert!(res_score.is_err());
    assert!(res_score.unwrap_err().contains("scenario average"));
}

#[test]
fn test_export_markdown_renders_honest_rule1_labels() {
    let repo_root = Path::new("/test_repo");

    // 1. Evaluated node with test suite passing -> "Candidate Test Suite Passed"
    let mut eval_node = make_test_node("att-eval", "add feature", AttemptStatus::Evaluated);
    eval_node.metrics = Some(crate::evolution::FitnessMetrics {
        sab_score: 80.0,
        tokens_used: Some(100),
        token_budget: 1000,
        wall_clock_secs: 1.0,
        timeout_secs: 60.0,
        full_evaluation_secs: Some(1.0),
        test_pass_pct: 100.0,
        binary_size_mb: 2.0,
        max_binary_size_mb: 50.0,
        tests_passed: 10,
        tests_total: 10,
        visual_score: 100.0,
        compile_verified: None,
        test_verified: None,
        clippy_verified: None,
        rustfmt_verified: None,
    });
    let eval_dossier = investigate_attempt(&eval_node, repo_root);
    let eval_md = export_markdown(&eval_dossier);
    assert!(eval_md.contains("Rule 1: `Candidate Test Suite Passed`"));
    assert!(!eval_md.contains("compile+test+fmt+clippy green"));

    // 2a. Baseline node with failing tests (3/4) -> rule1_verified is false, must NOT claim verified
    let mut base_node = make_test_node("att-base", "baseline run", AttemptStatus::Baseline);
    base_node.metrics = Some(crate::evolution::FitnessMetrics {
        sab_score: 75.0,
        tokens_used: None,
        token_budget: 1000,
        wall_clock_secs: 1.0,
        timeout_secs: 60.0,
        full_evaluation_secs: Some(1.0),
        test_pass_pct: 75.0,
        binary_size_mb: 2.0,
        max_binary_size_mb: 50.0,
        tests_passed: 3,
        tests_total: 4,
        visual_score: 100.0,
        compile_verified: None,
        test_verified: None,
        clippy_verified: None,
        rustfmt_verified: None,
    });
    let base_dossier = investigate_attempt(&base_node, repo_root);
    assert!(!base_dossier.degrees.degree_5_safety.rule1_verified);
    let base_md = export_markdown(&base_dossier);
    assert!(
        !base_md.contains("Baseline Benchmark Verified"),
        "{base_md}"
    );
    assert!(
        base_md.contains("Rule 1: `Unverified / Failing Gates (3/4 tests passed)`"),
        "{base_md}"
    );

    // 2b. Inline compile+test Baseline (4/4 passing, wall_time_ms=0, no sab_report_path) ->
    // "Baseline Test Suite Passed" and unmeasured domains do NOT emit "PASS:".
    let mut inline_base = base_node.clone();
    inline_base.id = "att-base-inline".to_string();
    inline_base.wall_time_ms = 0;
    inline_base.patch = None;
    inline_base.sab_report_path = None;
    if let Some(ref mut m) = inline_base.metrics {
        m.sab_score = 100.0;
        m.test_pass_pct = 100.0;
        m.tests_passed = 4;
        m.tests_total = 4;
    }
    let inline_dossier = investigate_attempt(&inline_base, repo_root);
    assert!(inline_dossier.degrees.degree_5_safety.rule1_verified);
    assert_ne!(
        inline_dossier.consensus.decision,
        GovernanceDecision::ApproveForPromotion
    );
    assert_eq!(
        inline_dossier.consensus.decision,
        GovernanceDecision::QuarantineForExperimentation
    );
    assert_eq!(inline_dossier.consensus.votes_approve, 0);
    assert_eq!(inline_dossier.consensus.votes_clarification, 4);
    for p in &inline_dossier.consensus.perspectives {
        assert!(
            !p.assessment.starts_with("PASS:"),
            "unmeasured domain {} must not emit PASS: {}",
            p.name,
            p.assessment
        );
        assert!(
            p.assessment.starts_with("UNMEASURED:"),
            "unmeasured domain {} must emit UNMEASURED: {}",
            p.name,
            p.assessment
        );
    }
    let inline_md = export_markdown(&inline_dossier);
    assert!(
        inline_md.contains("Rule 1: `Baseline Test Suite Passed`"),
        "{inline_md}"
    );

    // 2c. Baseline with 4/4 tests, measured wall_time_ms > 0, and validated sab_report_path
    // with matching 64-hex binary_sha256 -> "Baseline Benchmark Verified" + PASS on Systems and Provenance.
    let tmp = tempfile::tempdir().unwrap();
    let report_path = tmp.path().join("sab_report.json");
    let baseline_bin_sha = "c".repeat(64);
    std::fs::write(
        &report_path,
        serde_json::to_string(&serde_json::json!({
            "schema": "sab-report/1",
            "binary_sha256": &baseline_bin_sha,
            "aggregate_score": 100.0,
            "scenarios_expected": 1,
            "scenarios": [{
                "name": "s1",
                "score": 100.0,
                "tests_passed": true,
                "broken_tests_fixed": false,
                "clean_exit": true,
                "duration_secs": 1
            }]
        }))
        .unwrap(),
    )
    .unwrap();
    let mut verified_base = inline_base.clone();
    verified_base.wall_time_ms = 250;
    verified_base.binary_sha256 = Some(baseline_bin_sha);
    verified_base.sab_report_path = Some(report_path);
    let verified_dossier = investigate_attempt(&verified_base, tmp.path());
    let verified_md = export_markdown(&verified_dossier);
    assert!(
        verified_md.contains("Rule 1: `Baseline Benchmark Verified`"),
        "{verified_md}"
    );

    // 3. Failing node with composite_score=None -> "Unverified / Failing Gates" and Score `unmeasured`
    let mut fail_node = make_test_node("att-fail", "bad candidate", AttemptStatus::CompileFailed);
    fail_node.composite_score = None;
    let fail_dossier = investigate_attempt(&fail_node, repo_root);
    let fail_md = export_markdown(&fail_dossier);
    assert!(fail_md.contains("Rule 1: `Unverified / Failing Gates`"));
    assert!(fail_md.contains("Score: `unmeasured`"), "{fail_md}");
}

#[test]
fn test_validate_benchmark_report_resolved_rejects_path_traversal() {
    let temp = tempfile::tempdir().unwrap();
    let repo_root = temp.path().join("repo");
    let outside_dir = temp.path().join("outside");
    std::fs::create_dir_all(&repo_root).unwrap();
    std::fs::create_dir_all(&outside_dir).unwrap();

    let outside_file = outside_dir.join("leaked_report.json");
    let valid_report = serde_json::json!({
        "schema": "sab-report/1",
        "binary_sha256": "fake_sha",
        "aggregate_score": 80.0,
        "scenarios_expected": 1,
        "scenarios": [
            {
                "name": "scenario_a",
                "score": 80.0,
                "tests_passed": true,
                "broken_tests_fixed": false,
                "clean_exit": true,
                "duration_secs": 1
            }
        ]
    });
    std::fs::write(&outside_file, serde_json::to_string(&valid_report).unwrap()).unwrap();

    let mut node = make_test_node("att-traversal", "", AttemptStatus::Evaluated);
    node.metrics = Some(crate::evolution::FitnessMetrics {
        sab_score: 80.0,
        tokens_used: Some(100),
        token_budget: 1000,
        wall_clock_secs: 1.0,
        timeout_secs: 60.0,
        full_evaluation_secs: Some(1.0),
        test_pass_pct: 100.0,
        binary_size_mb: 2.0,
        max_binary_size_mb: 50.0,
        tests_passed: 1,
        tests_total: 1,
        visual_score: 100.0,
        compile_verified: None,
        test_verified: None,
        clippy_verified: None,
        rustfmt_verified: None,
    });

    // Attempt traversal using relative path with ../
    let traversal_rel = Path::new("../outside/leaked_report.json");
    let res = validate_benchmark_report_resolved(traversal_rel, Some(&repo_root), &node);
    assert!(res.is_err());
    let err = res.unwrap_err();
    assert!(
        err.contains("escapes repository root") || err.contains("traversal denied"),
        "Expected traversal error but got: {err}"
    );
}

#[test]
fn test_investigate_citations_export_immutable_snapshots() {
    let temp = tempfile::tempdir().unwrap();
    let repo_root = temp.path();

    // Initialize git repo and commit a file
    let run_git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .args(args)
            .current_dir(repo_root)
            .output()
            .unwrap();
        assert!(output.status.success(), "git {:?} failed", args);
        output
    };

    run_git(&["init"]);
    run_git(&["config", "user.email", "test@selfware.ai"]);
    run_git(&["config", "user.name", "Test Agent"]);

    let src_dir = repo_root.join("src");
    std::fs::create_dir_all(&src_dir).unwrap();
    let test_file = src_dir.join("main.rs");
    let original_code =
        "fn main() {\n    let secret = 100;\n    println!(\"val: {}\", secret);\n}\n";
    std::fs::write(&test_file, original_code).unwrap();

    run_git(&["add", "."]);
    run_git(&["commit", "-m", "initial commit"]);
    let commit_out = run_git(&["rev-parse", "HEAD"]);
    let commit_sha = String::from_utf8_lossy(&commit_out.stdout)
        .trim()
        .to_string();

    let diff = "--- a/src/main.rs\n+++ b/src/main.rs\n@@ -2,2 +2,2 @@\n-    let secret = 100;\n+    let secret = 200;\n";
    let mut node = make_test_node("att-snap-test", diff, AttemptStatus::Evaluated);
    node.base_commit = Some(commit_sha.clone());

    let dossier = investigate_attempt(&node, repo_root);
    assert!(
        !dossier.citations.is_empty(),
        "citations should be extracted from patch"
    );

    for citation in &dossier.citations {
        assert!(
            citation
                .hyperlink
                .contains(&format!(".selfware/snapshots/{commit_sha}")),
            "Citation hyperlink '{}' must point to immutable snapshot dir for commit {}",
            citation.hyperlink,
            commit_sha
        );
        let snapshot_path = repo_root
            .join(".selfware")
            .join("snapshots")
            .join(&commit_sha)
            .join(&citation.file_path);
        assert!(
            snapshot_path.exists(),
            "Snapshot file must be written to disk at {}",
            snapshot_path.display()
        );
        let content = std::fs::read_to_string(&snapshot_path).unwrap();
        assert_eq!(content, original_code);
    }
}

#[test]
fn test_investigate_citations_traversal_path_fails_closed() {
    let temp = tempfile::tempdir().unwrap();
    let repo_root = temp.path();

    // Initialize real git repo
    let _ = Command::new("git")
        .args(["init"])
        .current_dir(repo_root)
        .output();
    let _ = Command::new("git")
        .args(["config", "user.email", "evo@test"])
        .current_dir(repo_root)
        .output();
    let _ = Command::new("git")
        .args(["config", "user.name", "Evo Test"])
        .current_dir(repo_root)
        .output();
    let src_dir = repo_root.join("src");
    std::fs::create_dir_all(&src_dir).unwrap();
    std::fs::write(src_dir.join("lib.rs"), "fn hello() {}\n").unwrap();
    let _ = Command::new("git")
        .args(["add", "."])
        .current_dir(repo_root)
        .output();
    let _ = Command::new("git")
        .args(["commit", "-m", "init"])
        .current_dir(repo_root)
        .output();

    let head = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(repo_root)
        .output()
        .unwrap();
    let head_sha = String::from_utf8_lossy(&head.stdout).trim().to_string();

    // Malicious edit attempting directory traversal with an opaque defect (.unwrap())
    let edits = serde_json::json!([
        {
            "file": "../escaped_secret.rs",
            "search": "fn old() {}",
            "replace": "fn bad() { let _ = x.unwrap(); }"
        }
    ]);
    let patch = serde_json::to_string(&edits).unwrap();

    let (findings, _citations) =
        scan_patch_for_opaque_structures(&patch, repo_root, "att-snap-traversal", Some(&head_sha));

    assert!(
        !findings.is_empty(),
        "Must detect unchecked unwrap in patch"
    );
    let citation = &findings[0].citation;
    assert_eq!(
        citation.hyperlink, "unavailable://invalid-path/../escaped_secret.rs",
        "Traversal path must fail closed with unavailable link"
    );

    // Escaped file or directory must not have been created anywhere
    let escaped_path = repo_root.join("../escaped_secret.rs");
    assert!(
        !escaped_path.exists(),
        "Parent traversal path must not be created"
    );
    let snapshot_escaped = repo_root.join(".selfware/snapshots/escaped_secret.rs");
    assert!(
        !snapshot_escaped.exists(),
        "Snapshot directory escape must not occur"
    );
}

#[test]
fn test_investigate_citations_refreshes_corrupted_cached_snapshot() {
    let temp = tempfile::tempdir().unwrap();
    let repo_root = temp.path();

    // Initialize real git repo
    let _ = Command::new("git")
        .args(["init"])
        .current_dir(repo_root)
        .output();
    let _ = Command::new("git")
        .args(["config", "user.email", "evo@test"])
        .current_dir(repo_root)
        .output();
    let _ = Command::new("git")
        .args(["config", "user.name", "Evo Test"])
        .current_dir(repo_root)
        .output();
    let src_dir = repo_root.join("src");
    std::fs::create_dir_all(&src_dir).unwrap();
    let original_content = "pub fn honest_code() {\n    // valid baseline\n}\n";
    std::fs::write(src_dir.join("lib.rs"), original_content).unwrap();
    let _ = Command::new("git")
        .args(["add", "."])
        .current_dir(repo_root)
        .output();
    let _ = Command::new("git")
        .args(["commit", "-m", "init"])
        .current_dir(repo_root)
        .output();

    let head = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(repo_root)
        .output()
        .unwrap();
    let head_sha = String::from_utf8_lossy(&head.stdout).trim().to_string();

    // Plant a corrupted snapshot on disk
    let snapshot_file = repo_root
        .join(".selfware")
        .join("snapshots")
        .join(&head_sha)
        .join("src/lib.rs");
    std::fs::create_dir_all(snapshot_file.parent().unwrap()).unwrap();
    std::fs::write(&snapshot_file, "corrupted garbage content").unwrap();

    // Patch targeting src/lib.rs with an unwrap defect
    let edits = serde_json::json!([
        {
            "file": "src/lib.rs",
            "search": "honest_code()",
            "replace": "honest_code() { let _ = x.unwrap(); }"
        }
    ]);
    let patch = serde_json::to_string(&edits).unwrap();

    let (findings, _citations) =
        scan_patch_for_opaque_structures(&patch, repo_root, "att-refresh-test", Some(&head_sha));

    assert!(!findings.is_empty());
    let citation = &findings[0].citation;
    assert!(citation.hyperlink.starts_with("file://"));

    // Corrupted snapshot must have been detected, verified against Git, and overwritten with real content
    let refreshed_content = std::fs::read_to_string(&snapshot_file).unwrap();
    assert_eq!(
        refreshed_content, original_content,
        "Corrupted snapshot must be refreshed from Git"
    );
}

#[test]
fn test_scan_patch_failed_snapshot_replacement_fails_closed() {
    let _guard = crate::test_support::ExecGuard::hold();
    let tmp = tempfile::tempdir().unwrap();
    let repo_root = tmp.path();

    let _ = Command::new("git")
        .args(["init"])
        .current_dir(repo_root)
        .output();
    let _ = Command::new("git")
        .args(["config", "user.email", "evo@test"])
        .current_dir(repo_root)
        .output();
    let _ = Command::new("git")
        .args(["config", "user.name", "Evo Test"])
        .current_dir(repo_root)
        .output();
    let src_dir = repo_root.join("src");
    std::fs::create_dir_all(&src_dir).unwrap();
    let original_content = "pub fn secure_code() {\n    // valid baseline\n}\n";
    std::fs::write(src_dir.join("lib.rs"), original_content).unwrap();
    let _ = Command::new("git")
        .args(["add", "."])
        .current_dir(repo_root)
        .output();
    let _ = Command::new("git")
        .args(["commit", "-m", "init"])
        .current_dir(repo_root)
        .output();

    let head = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(repo_root)
        .output()
        .unwrap();
    let head_sha = String::from_utf8_lossy(&head.stdout).trim().to_string();

    // Create a directory at snapshot_file path so rename fails and read fails (unreplaceable invalid destination)
    let snapshot_file = repo_root
        .join(".selfware")
        .join("snapshots")
        .join(&head_sha)
        .join("src/lib.rs");
    std::fs::create_dir_all(&snapshot_file).unwrap();

    let edits = serde_json::json!([
        {
            "file": "src/lib.rs",
            "search": "secure_code()",
            "replace": "secure_code() { let _ = x.unwrap(); }"
        }
    ]);
    let patch = serde_json::to_string(&edits).unwrap();

    let (findings, _citations) =
        scan_patch_for_opaque_structures(&patch, repo_root, "att-fail-replace", Some(&head_sha));

    assert!(!findings.is_empty());
    let citation = &findings[0].citation;
    // Failed replacement must FAIL CLOSED to unavailable:// instead of issuing a file:// link to invalid destination
    assert!(
        citation.hyperlink.starts_with("unavailable://"),
        "Citation must fail closed with unavailable:// when snapshot replacement fails: {}",
        citation.hyperlink
    );
}

/// Regression (review finding P1): the citation/snapshot `git show` helpers
/// run inside a repo whose content the model produced/handles; their children
/// are sanitized. Positive smoke test: with a synthetic marker in the parent
/// env, `git show` must still resolve the revision content — the sanitized
/// env must not break the tool. (The marker is deliberately a `SELFWARE_*`
/// name no other code reads; a parent-level `GIT_INDEX_FILE` here would leak
/// into the test's OWN unsanitized setup git calls and into concurrent
/// unguarded git-spawning tests.)
#[test]
fn read_file_content_at_revision_works_with_sanitized_env() {
    let _env = crate::test_support::EnvGuard::capture(&["SELFWARE_INVESTIGATE_MARKER"]);
    _env.set("SELFWARE_INVESTIGATE_MARKER", "synthetic-leak-marker");

    let temp = tempfile::tempdir().unwrap();
    let repo_root = temp.path();

    let _ = Command::new("git")
        .args(["init"])
        .current_dir(repo_root)
        .output();
    let _ = Command::new("git")
        .args(["config", "user.email", "evo@test"])
        .current_dir(repo_root)
        .output();
    let _ = Command::new("git")
        .args(["config", "user.name", "Evo Test"])
        .current_dir(repo_root)
        .output();
    std::fs::write(repo_root.join("lib.rs"), "fn hello() {}\n").unwrap();
    let _ = Command::new("git")
        .args(["add", "."])
        .current_dir(repo_root)
        .output();
    let _ = Command::new("git")
        .args(["commit", "-m", "init"])
        .current_dir(repo_root)
        .output();

    let head = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(repo_root)
        .output()
        .unwrap();
    let head_sha = String::from_utf8_lossy(&head.stdout).trim().to_string();

    let content =
        read_file_content_at_revision(repo_root, "lib.rs", Some(&head_sha)).expect("must resolve");
    assert_eq!(content, "fn hello() {}\n");
}

/// An attempts log in a clone is repository content. A `base_commit` that is not a
/// full object id must never reach `git show` as an argument (`--format=…`,
/// `--output=…`) nor name the snapshot directory (`HEAD^{/x/../..}`), and must not
/// fall through to the working tree.
#[test]
fn test_investigate_citations_refuse_non_object_id_base_commit() {
    let temp = tempfile::tempdir().unwrap();
    // The repo sits one level below the temp dir so an escape lands inside it.
    let repo_root = &temp.path().join("repo");
    std::fs::create_dir_all(repo_root).unwrap();

    let run_git = |args: &[&str]| {
        let output = Command::new("git")
            .args(args)
            .current_dir(repo_root)
            .output()
            .unwrap();
        assert!(output.status.success(), "git {:?} failed", args);
        output
    };
    run_git(&["init"]);
    run_git(&["config", "user.email", "evo@test"]);
    run_git(&["config", "user.name", "Evo Test"]);
    std::fs::write(repo_root.join("lib.rs"), "fn hello() {}\n").unwrap();
    run_git(&["add", "."]);
    run_git(&["commit", "-m", "init"]);

    assert!(is_git_object_id(&"a".repeat(40)));
    assert!(is_git_object_id(&"0".repeat(64)));
    assert!(!is_git_object_id("HEAD"));
    assert!(!is_git_object_id("deadbeef"));
    assert!(!is_git_object_id("--format=%B#/../../../../.."));
    assert!(!is_git_object_id("HEAD^{/x/../../../../y}"));

    assert!(
        read_file_content_at_revision(repo_root, "lib.rs", Some("HEAD")).is_none(),
        "symbolic revision must not resolve, nor fall through to the working tree"
    );
    assert!(
        read_file_content_at_revision(repo_root, "lib.rs", Some("--output=../escape")).is_none()
    );

    // Patch with an undocumented pub fn; the hostile base_commit either is a git
    // option or walks up out of the snapshot directory.
    let patch = "--- a/escape.rs\n+++ b/escape.rs\n@@ -0,0 +1 @@\n+pub fn helper() {}\n";
    for hostile in [
        "--format=%B#/../../../..",
        "--output=../escape",
        "HEAD^{/x/../../..}",
    ] {
        let (_findings, citations) =
            scan_patch_for_opaque_structures(patch, repo_root, "att-hostile-base", Some(hostile));
        assert_eq!(citations.len(), 1);
        let citation = &citations[0];
        assert_eq!(
            citation.hyperlink,
            format!("unavailable://git/{hostile}/escape.rs"),
            "hostile base_commit must fail closed"
        );
        assert_eq!(citation.line_range, (0, 0));
    }

    assert!(
        !repo_root.join(".selfware").join("snapshots").exists(),
        "no snapshot directory may be created for a hostile base_commit"
    );
    assert!(
        !temp.path().join("escape:escape.rs").exists(),
        "git must not have written outside the repo"
    );
}

#[test]
fn test_governance_vetoes_unverified_rule1_and_rejects_failing_sab_scenarios() {
    let temp = tempfile::tempdir().unwrap();
    let repo_root = temp.path();

    // 1. Evaluated node whose `rule1_verified` is false (e.g. partial test pass or 0 tests)
    // must receive a safety veto (`HardRejectVeto`, `has_safety_veto == true`).
    let mut partial_node = make_test_node("att-rule1-false", "", AttemptStatus::Evaluated);
    if let Some(ref mut m) = partial_node.metrics {
        m.tests_passed = 9;
        m.tests_total = 10;
    }
    let dossier = investigate_attempt(&partial_node, repo_root);
    assert!(!dossier.degrees.degree_5_safety.rule1_verified);
    assert!(dossier.consensus.has_safety_veto);
    assert_eq!(
        dossier.consensus.decision,
        GovernanceDecision::HardRejectVeto
    );

    // 2. SAB report with `tests_passed: false` or `clean_exit: false` must be rejected by
    // `validate_benchmark_report_resolved` and vetoed by governance.
    let failing_report_path = repo_root.join("failing_sab.json");
    for (tests_passed, clean_exit) in [(false, true), (true, false)] {
        let report_body = serde_json::json!({
            "schema": "sab-report/1",
            "aggregate_score": 85.0,
            "scenarios_expected": 1,
            "scenarios": [{
                "name": "scenario_fail",
                "score": 85.0,
                "tests_passed": tests_passed,
                "broken_tests_fixed": false,
                "clean_exit": clean_exit,
                "duration_secs": 1
            }]
        });
        std::fs::write(
            &failing_report_path,
            serde_json::to_string(&report_body).unwrap(),
        )
        .unwrap();

        let mut node = make_test_node("att-sab-scenario-fail", "", AttemptStatus::Evaluated);
        node.sab_report_path = Some(failing_report_path.clone());

        let err = validate_benchmark_report_resolved(&failing_report_path, Some(repo_root), &node)
            .expect_err("failing scenario must fail benchmark validation");
        assert!(err.contains("failed verification"), "{err}");

        let clean_safety = Degree5Safety {
            protected_paths_clean: true,
            rule1_verified: true,
            merkle_tree_equality: None,
            has_killswitch_bypass: false,
        };
        let consensus =
            simulate_10000_reviewer_governance_resolved(&node, &[], &clean_safety, Some(repo_root));
        assert_eq!(consensus.decision, GovernanceDecision::HardRejectVeto);
        assert!(consensus.has_safety_veto);
    }
}

#[test]
fn test_governance_withholds_pass_on_info_finding_missing_swe_gates_and_missing_binary_sha256() {
    let measured_patch =
        r#"[{"file": "src/tools/helper.rs", "search": "// a", "replace": "// b"}]"#;
    let base_node = make_test_node("att-strict-gates", measured_patch, AttemptStatus::Evaluated);
    let measured_safety = Degree5Safety {
        protected_paths_clean: true,
        rule1_verified: true,
        merkle_tree_equality: Some(true),
        has_killswitch_bypass: false,
    };

    // 1. Single FindingSeverity::Info (`SilentFallback`) must NOT emit "zero static opaque-structure findings"
    // PASS: and must withhold ApproveForPromotion.
    let info_finding = OpaqueStructureFinding {
        category: OpaqueCategory::SilentFallback,
        severity: FindingSeverity::Info,
        title: "Silent default fallback".into(),
        explanation: "unwrap_or_default masks error".into(),
        citation: GroundedCitation {
            citation_id: "c-info".into(),
            file_path: "src/tools/helper.rs".into(),
            line_range: (1, 1),
            symbol: None,
            content_hash: "0".repeat(64),
            git_commit: None,
            attempt_id: Some("att-strict-gates".into()),
            exact_excerpt: "x.unwrap_or_default()".into(),
            hyperlink: "file://src/tools/helper.rs#L1-L1".into(),
            before_excerpt: None,
            after_excerpt: None,
            before_content_hash: None,
        },
        remediation: "Handle error explicitly".into(),
    };
    let info_consensus =
        simulate_10000_reviewer_governance(&base_node, &[info_finding], &measured_safety);
    assert_ne!(
        info_consensus.decision,
        GovernanceDecision::ApproveForPromotion
    );
    assert_eq!(
        info_consensus.decision,
        GovernanceDecision::ConditionalClarification
    );
    let swe_info = &info_consensus.perspectives[2];
    assert_eq!(swe_info.votes_approve, 0);
    assert_eq!(swe_info.votes_clarification, 1);
    assert!(
        swe_info.assessment.starts_with("NOTICE:")
            && !swe_info
                .assessment
                .contains("zero static opaque-structure findings"),
        "Info finding must withhold zero-findings PASS, got: {}",
        swe_info.assessment
    );

    // 2. Missing compile_verified, test_verified, or clippy_verified must emit UNMEASURED:
    // and withhold ApproveForPromotion.
    for (gate_label, clear_fn) in [
        (
            "compile",
            (|m: &mut crate::evolution::FitnessMetrics| m.compile_verified = None)
                as fn(&mut crate::evolution::FitnessMetrics),
        ),
        ("test", |m| m.test_verified = Some(false)),
        ("clippy", |m| m.clippy_verified = None),
    ] {
        let mut partial_node = base_node.clone();
        clear_fn(partial_node.metrics.as_mut().unwrap());
        let partial_consensus =
            simulate_10000_reviewer_governance(&partial_node, &[], &measured_safety);
        assert_ne!(
            partial_consensus.decision,
            GovernanceDecision::ApproveForPromotion,
            "missing {gate_label} verification must withhold ApproveForPromotion"
        );
        assert_eq!(
            partial_consensus.decision,
            GovernanceDecision::ConditionalClarification
        );
        let swe_panel = &partial_consensus.perspectives[2];
        assert_eq!(swe_panel.votes_approve, 0);
        assert!(
            swe_panel.assessment.starts_with("UNMEASURED:")
                && swe_panel.assessment.contains(gate_label),
            "expected UNMEASURED mentioning {gate_label}, got: {}",
            swe_panel.assessment
        );
    }

    // 3a. Attempt node missing binary_sha256 -> UNMEASURED: on Empirical Provenance, no ApproveForPromotion.
    let mut no_node_sha = base_node.clone();
    no_node_sha.binary_sha256 = None;
    let no_node_sha_consensus =
        simulate_10000_reviewer_governance(&no_node_sha, &[], &measured_safety);
    assert_ne!(
        no_node_sha_consensus.decision,
        GovernanceDecision::ApproveForPromotion
    );
    assert_eq!(
        no_node_sha_consensus.decision,
        GovernanceDecision::ConditionalClarification
    );
    let prov_panel = &no_node_sha_consensus.perspectives[3];
    assert_eq!(prov_panel.votes_approve, 0);
    assert_eq!(prov_panel.votes_clarification, 1);
    assert!(
        prov_panel.assessment.contains(
            "UNMEASURED: SAB report or attempt node lacks binary_sha256 provenance binding"
        ),
        "got: {}",
        prov_panel.assessment
    );

    // 3b. SAB report JSON missing binary_sha256 -> UNMEASURED: on Empirical Provenance, no ApproveForPromotion.
    let tmp = tempfile::tempdir().unwrap();
    let unbound_report = tmp.path().join("unbound_sab.json");
    std::fs::write(
        &unbound_report,
        serde_json::to_string(&serde_json::json!({
            "schema": "sab-report/1",
            "aggregate_score": 85.0,
            "scenarios_expected": 1,
            "scenarios": [{
                "name": "test_scenario",
                "score": 85.0,
                "tests_passed": true,
                "broken_tests_fixed": false,
                "clean_exit": true,
                "duration_secs": 1
            }]
        }))
        .unwrap(),
    )
    .unwrap();
    let mut no_report_sha = base_node.clone();
    no_report_sha.sab_report_path = Some(unbound_report);
    let no_report_sha_consensus =
        simulate_10000_reviewer_governance(&no_report_sha, &[], &measured_safety);
    assert_eq!(
        no_report_sha_consensus.decision,
        GovernanceDecision::ConditionalClarification
    );
    assert!(
        no_report_sha_consensus.perspectives[3].assessment.contains(
            "UNMEASURED: SAB report or attempt node lacks binary_sha256 provenance binding"
        ),
        "got: {}",
        no_report_sha_consensus.perspectives[3].assessment
    );

    // 3c. Uppercase vs lowercase 64-hex binary_sha256 match approves cleanly.
    let mut upper_sha_node = base_node;
    upper_sha_node.binary_sha256 = Some(TEST_BINARY_SHA256.to_ascii_uppercase());
    let upper_consensus =
        simulate_10000_reviewer_governance(&upper_sha_node, &[], &measured_safety);
    assert_eq!(
        upper_consensus.decision,
        GovernanceDecision::ApproveForPromotion
    );
}
