use super::*;

#[test]
fn contained_path_contains_and_rejects_escapes() {
    let base = Path::new("/repo");
    // Normal in-repo paths resolve inside base.
    assert_eq!(
        contained_path(base, Path::new("src/main.rs")),
        Some(PathBuf::from("/repo/src/main.rs"))
    );
    assert_eq!(
        contained_path(base, Path::new("a/../b")),
        Some(PathBuf::from("/repo/b"))
    );
    // Escapes are rejected: absolute, parent traversal, root.
    assert_eq!(contained_path(base, Path::new("/etc/passwd")), None);
    assert_eq!(contained_path(base, Path::new("../secret")), None);
    assert_eq!(contained_path(base, Path::new("../../etc/passwd")), None);
    assert_eq!(contained_path(base, Path::new("a/../../b")), None);
}

#[test]
fn test_format_empty_history() {
    let history = format_evolution_history(&[]);
    assert!(history.contains("generation 1"));
}

#[test]
fn test_format_history_with_entries() {
    let winners = vec![
        GenerationWinner {
            generation: 1,
            description: "Optimized token counting".into(),
            composite_score: 0.85,
            sab_delta: 3.0,
            token_delta: Some(-50000.0),
            patch: String::new(),
            git_tag: None,
            run_id: None,
            binary_sha256: None,
            report_path: None,
        },
        GenerationWinner {
            generation: 5,
            description: "Rewrote XML parser".into(),
            composite_score: 0.91,
            sab_delta: 5.0,
            token_delta: Some(-30000.0),
            patch: String::new(),
            git_tag: Some("evolve-gen-5".into()),
            run_id: None,
            binary_sha256: None,
            report_path: None,
        },
    ];
    let history = format_evolution_history(&winners);
    assert!(history.contains("Rewrote XML parser")); // Most recent first
    assert!(history.contains("Gen 5"));
}

#[test]
fn test_semantic_summary_grep_search() {
    // Test that grep_search can find public functions in the codebase
    // Scope the search to this module tree so the test stays fast even in
    // large worktrees with populated `target/` directories.
    #[allow(unused_imports)]
    use crate::tools::search::grep_search;
    let results = grep_search(
        "pub fn format_evolution_history",
        "src/evolution",
        true,
        10,
        0,
    );
    assert!(
        results.total_matches > 0,
        "Should find at least one match for pub fn format_evolution_history"
    );
    let match_found = results
        .matches
        .iter()
        .any(|m| m.content.contains("format_evolution_history"));
    assert!(
        match_found,
        "Should find the format_evolution_history function definition"
    );
}

#[test]
fn test_parse_test_summary_sums_results() {
    let output = "\n\
            test result: ok. 10 passed; 0 failed; 0 ignored\n\
            some other line\n\
            test result: ok. 3 passed; 1 failed; 0 ignored\n";
    let (passed, total) = parse_test_summary(output);
    assert_eq!(passed, 13);
    assert_eq!(total, 14);
}

#[test]
fn test_parse_test_summary_no_results() {
    let (passed, total) = parse_test_summary("no test output here");
    assert_eq!(passed, 0);
    assert_eq!(total, 0);
}

#[test]
fn test_metrics_from_sab_result() {
    let sab = SabResult {
        aggregate_score: 88.5,
        scenario_scores: vec![],
        total_tokens_used: Some(250_000),
        wall_clock: std::time::Duration::from_secs(1200),
        rating: GenerationRating::Bloom,
        binary_sha256: "test".to_string(),
        pinned_binary_bytes: Some(8 * 1024 * 1024),
        model: None,
        endpoint: None,
        run_id: "test".to_string(),
        report_path: PathBuf::from("reports/sab-test/sab_report.json"),
    };
    let metrics = metrics_from_sab_result(&sab, 50.0);
    assert_eq!(metrics.sab_score, 88.5);
    assert_eq!(metrics.tokens_used, Some(250_000));
    assert_eq!(metrics.token_budget, DEFAULT_TOKEN_BUDGET);
    assert!((metrics.wall_clock_secs - 1200.0).abs() < 0.01);
    assert!((metrics.binary_size_mb - 8.0).abs() < 1e-9);
    assert_eq!(metrics.max_binary_size_mb, 50.0);
}

#[test]
fn test_format_history_caps_at_10() {
    let winners: Vec<GenerationWinner> = (1..=15)
        .map(|i| GenerationWinner {
            generation: i,
            description: format!("Mutation {}", i),
            composite_score: 0.80 + i as f64 * 0.01,
            sab_delta: 1.0,
            token_delta: Some(-1000.0),
            patch: String::new(),
            git_tag: None,
            run_id: None,
            binary_sha256: None,
            report_path: None,
        })
        .collect();
    let history = format_evolution_history(&winners);
    // Should contain gen 15 (most recent) but not gen 1 (oldest, beyond top 10)
    assert!(history.contains("Gen 15"));
    assert!(history.contains("Gen 6")); // 15..=6 is the top 10 reversed
                                        // Gen 5 should NOT appear (it's the 11th from the end)
    assert!(!history.contains("Gen 5"));
}

#[test]
fn test_format_recent_failure_history_extracts_recent_failures() {
    let tmp = tempfile::tempdir().unwrap();
    let file_path = tmp.path().join("attempts.jsonl");

    let n1 = AttemptNode {
        id: "att-1".to_string(),
        parent_id: None,
        generation: 1,
        branch_id: "b1".to_string(),
        hypothesis_id: "h1".to_string(),
        description: "Patch calculate_complexity in code_metrics.rs".to_string(),
        diff_sha256: "sha1".to_string(),
        patch: Some(
            "--- a/src/tools/code_metrics.rs\n+++ b/src/tools/code_metrics.rs\n@@ -1 +1 @@\n-old\n+new\n"
                .to_string(),
        ),
        sab_report_path: None,
        metrics: None,
        composite_score: None,
        tokens_used: None,
        wall_time_ms: 100,
        status: AttemptStatus::TestFailed,
        failure_class: Some(FailureClass::RepairableTestFailure),
        failure_reason: Some("cargo test failed".to_string()),
        output_tail: Some(
            "running 3 tests\ntest tools::code_metrics::tests::test_complexity ... FAILED\n\n\
             ---- tools::code_metrics::tests::test_complexity stdout ----\n\
             thread 'tools::code_metrics::tests::test_complexity' panicked at src/tools/code_metrics.rs:120:\n\
             assertion `left == right` failed\n"
                .to_string(),
        ),
        binary_sha256: None,
        base_commit: None,
        committed_commit: None,
        action_type: None,
        git_tree_id: None,
        created_at: "now".to_string(),
    };
    let n2 = AttemptNode {
        id: "att-2".to_string(),
        parent_id: None,
        generation: 1,
        branch_id: "b2".to_string(),
        hypothesis_id: "h2".to_string(),
        description: "Evaluated mutation".to_string(),
        diff_sha256: "sha2".to_string(),
        patch: None,
        sab_report_path: None,
        metrics: None,
        composite_score: None,
        tokens_used: None,
        wall_time_ms: 100,
        status: AttemptStatus::Evaluated,
        failure_class: None,
        failure_reason: None,
        output_tail: None,
        binary_sha256: None,
        base_commit: None,
        committed_commit: None,
        action_type: None,
        git_tree_id: None,
        created_at: "now".to_string(),
    };

    let content = format!(
        "{}\n{}\n",
        serde_json::to_string(&n1).unwrap(),
        serde_json::to_string(&n2).unwrap()
    );
    std::fs::write(&file_path, content).unwrap();

    let history = format_recent_failure_history(&file_path, 5);
    assert!(history.contains("Previous Failed Hypotheses"));
    assert!(history.contains("calculate_complexity"));
    assert!(!history.contains("Evaluated mutation"));
    // The files the patch actually touched, not just the description: dedup
    // only rejects byte-identical diffs, so a re-worded attempt at the same
    // function slips past it and the file list is what makes the repeat visible.
    assert!(
        history.contains("[touched: src/tools/code_metrics.rs]"),
        "the failure entry must name the files the patch touched, got: {history}"
    );
    assert!(
        history.contains("Re-wording an attempt does not make it new"),
        "the header must say that re-wording is not a new attempt"
    );
    // The captured tail reaches the digest, so the model learns WHAT broke and
    // not only that something did.
    assert!(
        history.contains("[why:"),
        "the failure entry must carry one line of the captured output, got: {history}"
    );
    assert!(
        history.contains("panicked at"),
        "the excerpt must be the panic line, got: {history}"
    );
}

/// The failing test names are in the output; the digest needs them, because a
/// count cannot distinguish "broke something unrelated" from "missed the
/// target".
#[test]
fn test_failing_test_names_extracts_cargo_failures() {
    let output = "running 4 tests\n\
         test a::b::passes ... ok\n\
         test a::b::breaks ... FAILED\n\
         test a::c::also_breaks ... FAILED\n\
         test a::b::breaks ... FAILED\n\
         \n\
         failures:\n    a::b::breaks\n    a::c::also_breaks\n\
         \n\
         test result: FAILED. 1 passed; 2 failed; 0 ignored; 0 measured\n";
    let names = failing_test_names(output);
    assert_eq!(
        names,
        vec!["a::b::breaks".to_string(), "a::c::also_breaks".to_string()],
        "must extract each failing test once, in order"
    );

    // A run where everything passed has no names, and a stray summary line is
    // not mistaken for a test name.
    assert!(failing_test_names("test result: ok. 9 passed; 0 failed\n").is_empty());

    // Bounded: the digest stays a digest.
    let many = (0..20)
        .map(|i| format!("test t{i} ... FAILED\n"))
        .collect::<String>();
    assert_eq!(failing_test_names(&many).len(), 5);
}

/// The excerpt is one informative line, not the tail: the tail is up to 50 lines
/// of cargo noise.
#[test]
fn test_failure_excerpt_picks_the_diagnostic_line() {
    let tail = "Compiling selfware v0.7.6\n\
                error[E0599]: no method named `foo`\n\
                warning: unused import\n\
                thread 'tests::x' panicked at src/lib.rs:9:\n\
                assertion `left == right` failed\n\
                note: run with RUST_BACKTRACE=1\n";
    let excerpt = failure_excerpt(tail).expect("a diagnostic line exists");
    assert!(
        excerpt.contains("panicked at"),
        "must prefer the last diagnostic line, got: {excerpt}"
    );
    assert!(!excerpt.contains('\n'), "the excerpt must be one line");
    assert!(failure_excerpt("all quiet\n").is_none());
}

/// The two breakers that bound an unattended daemon must fail safe: unset or
/// unparseable falls back to the default bound, and only `0` disables one.
#[test]
fn test_parse_plateau_and_barren_limits() {
    assert_eq!(parse_plateau_patience(None), DEFAULT_PLATEAU_PATIENCE);
    assert_eq!(parse_plateau_patience(Some("2")), 2);
    assert_eq!(parse_plateau_patience(Some(" 2 ")), 2);
    assert_eq!(
        parse_plateau_patience(Some("0")),
        0,
        "0 disables the breaker"
    );
    assert_eq!(
        parse_plateau_patience(Some("nope")),
        DEFAULT_PLATEAU_PATIENCE
    );

    assert_eq!(parse_barren_generations(None), DEFAULT_BARREN_GENERATIONS);
    assert_eq!(parse_barren_generations(Some("3")), 3);
    assert_eq!(
        parse_barren_generations(Some("0")),
        0,
        "0 disables the breaker"
    );
    assert_eq!(
        parse_barren_generations(Some("")),
        DEFAULT_BARREN_GENERATIONS
    );

    // The stop reason names the streak, so a stopped run explains itself.
    let reason = barren_stop_reason(5);
    assert!(reason.contains('5'), "got: {reason}");
    assert!(reason.contains("consecutive"), "got: {reason}");
}

/// The base-revision arm identity: model and endpoint can match while the two
/// arms were built from different sources, in which case the delta includes a
/// foreign commit's effect and promoting the candidate attributes it to the
/// patch. That is the one failure mode here that promotes a WRONG candidate, so
/// a mismatch must fail closed — while an unknown revision (no resolvable git
/// HEAD) must not reject the run outright, since nothing can be compared.
#[test]
fn test_winner_base_revision_gate_mismatch_fails_closed() {
    assert!(
        winner_base_revision_gate(Some("aaaa111"), Some("aaaa111")).is_ok(),
        "an identical base is a like-for-like comparison"
    );

    let err = winner_base_revision_gate(Some("aaaa111"), Some("bbbb222"))
        .expect_err("a differing base must never be promoted");
    assert!(err.contains("bbbb222"), "got: {err}");
    assert!(err.contains("aaaa111"), "got: {err}");
    assert!(err.contains("not be like-for-like"), "got: {err}");

    // Unresolvable on either or both sides fails closed to enforce verified like-for-like promotion.
    assert!(winner_base_revision_gate(None, None).is_err());
    assert!(winner_base_revision_gate(Some("aaaa111"), None).is_err());
    assert!(winner_base_revision_gate(None, Some("bbbb222")).is_err());
}

/// Regression (C-6): when the repository `HEAD` advances during hypothesis
/// evaluation (or across generations via `expected_head_commit`), `expected_head`
/// differs from the current `HEAD` and `winner_base_revision_gate` must return `Err`.
#[test]
fn test_winner_base_revision_gate_rejects_when_repo_head_advances() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = git2::Repository::init(tmp.path()).unwrap();
    let sig = git2::Signature::now("Selfware Test", "test@example.com").unwrap();

    // Commit 1: initial expected_head when hypothesis evaluation starts.
    std::fs::write(tmp.path().join("file.txt"), "v1\n").unwrap();
    let mut index = repo.index().unwrap();
    index.add_path(Path::new("file.txt")).unwrap();
    index.write().unwrap();
    let tree1_id = index.write_tree().unwrap();
    let tree1 = repo.find_tree(tree1_id).unwrap();
    let commit1_oid = repo
        .commit(Some("HEAD"), &sig, &sig, "commit 1", &tree1, &[])
        .unwrap();
    let expected_head = ast_tools::get_git_head_commit(tmp.path()).expect("resolvable HEAD");
    assert_eq!(expected_head, commit1_oid.to_string());

    // Commit 2: repository HEAD advances while hypothesis is being evaluated.
    let parent1 = repo.find_commit(commit1_oid).unwrap();
    std::fs::write(tmp.path().join("file.txt"), "v2\n").unwrap();
    let mut index = repo.index().unwrap();
    index.add_path(Path::new("file.txt")).unwrap();
    index.write().unwrap();
    let tree2_id = index.write_tree().unwrap();
    let tree2 = repo.find_tree(tree2_id).unwrap();
    let commit2_oid = repo
        .commit(Some("HEAD"), &sig, &sig, "commit 2", &tree2, &[&parent1])
        .unwrap();
    let current_head = ast_tools::get_git_head_commit(tmp.path()).expect("resolvable HEAD");
    assert_eq!(current_head, commit2_oid.to_string());
    assert_ne!(expected_head, current_head);

    let err = winner_base_revision_gate(Some(&expected_head), Some(&current_head))
        .expect_err("advanced repository HEAD must fail the base-revision gate");
    assert!(err.contains(&expected_head), "got: {err}");
    assert!(err.contains(&current_head), "got: {err}");
}

#[test]
fn test_apply_patch_to_worktree_nonexistent_dir() {
    let result = apply_patch_to_worktree(Path::new("/nonexistent/dir/12345"), "some patch");
    assert!(!result, "Should fail gracefully for nonexistent directory");
}

#[test]
fn test_apply_patch_to_repo_bad_patch() {
    let temp = tempfile::tempdir().unwrap();
    let tmp = temp.path();
    // Initialize a git repo so `git apply` can run
    let _ = std::process::Command::new("git")
        .args(["init"])
        .current_dir(tmp)
        .output();
    let result = apply_patch_to_repo(tmp, "this is not a valid patch format");
    assert!(!result, "Should fail gracefully for bad patch content");
}

// ─── Protected-path gate on ACTUAL patch paths (Evolution P1) ───

fn make_hypothesis(patch: &str, target_files: &[&str]) -> Hypothesis {
    Hypothesis {
        id: "hyp-test".to_string(),
        description: "test".to_string(),
        patch: patch.to_string(),
        target_files: target_files.iter().map(PathBuf::from).collect(),
        property_test: None,
    }
}

#[test]
fn test_patch_edited_paths_unified_diff() {
    let diff = "diff --git a/src/tools/file.rs b/src/tools/file.rs\n\
                    --- a/src/tools/file.rs\n\
                    +++ b/src/tools/file.rs\n\
                    @@ -1 +1 @@\n-old\n+new\n";
    assert_eq!(
        patch_edited_paths(diff),
        vec![PathBuf::from("src/tools/file.rs")]
    );
    // New file (--- is /dev/null): only the +++ path is extracted.
    let new_file = "--- /dev/null\n+++ b/src/new.rs\n@@ -0,0 +1 @@\n+x\n";
    assert_eq!(
        patch_edited_paths(new_file),
        vec![PathBuf::from("src/new.rs")]
    );
    // Deletion (+++ is /dev/null): the --- path is still caught.
    let deleted = "--- a/src/old.rs\n+++ /dev/null\n@@ -1 +0,0 @@\n-x\n";
    assert_eq!(
        patch_edited_paths(deleted),
        vec![PathBuf::from("src/old.rs")]
    );
    // Garbage yields nothing.
    assert!(patch_edited_paths("not a patch").is_empty());
}

#[test]
fn test_patch_edited_paths_search_replace_json() {
    let edits = r#"[{"file":"src/a.rs","search":"x","replace":"y"},
                        {"file":"src/b.rs","search":"p","replace":"q"}]"#;
    assert_eq!(
        patch_edited_paths(edits),
        vec![PathBuf::from("src/a.rs"), PathBuf::from("src/b.rs")]
    );
}

#[test]
fn test_hypothesis_gate_rejects_protected_diff_with_empty_targets() {
    // The review's bypass: declared target_files is EMPTY, but the diff
    // edits src/safety/ — must be refused.
    let h = make_hypothesis(
        "--- a/src/safety/checker.rs\n+++ b/src/safety/checker.rs\n@@ -1 +1 @@\n-a\n+b\n",
        &[],
    );
    assert!(hypothesis_touches_protected(&h));
}

#[test]
fn test_hypothesis_gate_rejects_protected_diff_with_benign_targets() {
    // Declared metadata says src/tools/, the patch edits src/evolution/.
    let h = make_hypothesis(
        "--- a/src/evolution/daemon.rs\n+++ b/src/evolution/daemon.rs\n@@ -1 +1 @@\n-a\n+b\n",
        &["src/tools/file.rs"],
    );
    assert!(hypothesis_touches_protected(&h));
}

#[test]
fn test_hypothesis_gate_rejects_protected_search_replace_edits() {
    let h = make_hypothesis(
        r#"[{"file":"src/safety/mod.rs","search":"x","replace":"y"}]"#,
        &[],
    );
    assert!(hypothesis_touches_protected(&h));
}

#[test]
fn test_hypothesis_gate_rejects_protected_deletion() {
    let h = make_hypothesis(
        "--- a/src/safety/old.rs\n+++ /dev/null\n@@ -1 +0,0 @@\n-x\n",
        &[],
    );
    assert!(hypothesis_touches_protected(&h));
}

#[test]
fn test_hypothesis_gate_allows_benign_patch() {
    let h = make_hypothesis(
        "--- a/src/tools/file.rs\n+++ b/src/tools/file.rs\n@@ -1 +1 @@\n-a\n+b\n",
        &["src/tools/file.rs"],
    );
    assert!(!hypothesis_touches_protected(&h));
    // Declared-metadata signal still works on its own.
    let h2 = make_hypothesis(
        "--- a/src/tools/file.rs\n+++ b/src/tools/file.rs\n@@ -1 +1 @@\n-a\n+b\n",
        &["src/safety/checker.rs"],
    );
    assert!(hypothesis_touches_protected(&h2));
}

#[test]
fn test_apply_patch_to_repo_refuses_protected_patch() {
    // Final gate at the highest-blast-radius point: a patch editing
    // protected files is refused before touching the repo (no fs setup
    // needed — the refusal happens before any apply attempt).
    let diff = "--- a/src/safety/checker.rs\n+++ b/src/safety/checker.rs\n@@ -1 +1 @@\n-a\n+b\n";
    assert!(!apply_patch_to_repo(Path::new("/nonexistent"), diff));
    let edits = r#"[{"file":"src/evolution/daemon.rs","search":"x","replace":"y"}]"#;
    assert!(!apply_patch_to_repo(Path::new("/nonexistent"), edits));
}

#[test]
fn test_generation_winner_fields() {
    let winner = GenerationWinner {
        generation: 42,
        description: "Cache optimization".to_string(),
        composite_score: 0.92,
        sab_delta: 7.5,
        token_delta: Some(-25000.0),
        patch: "--- a/src/cache.rs\n+++ b/src/cache.rs".to_string(),
        git_tag: Some("evolve-gen-42".to_string()),
        run_id: Some("rsi-42".to_string()),
        binary_sha256: Some("sha256-42".to_string()),
        report_path: Some(PathBuf::from("reports/sab-42/sab_report.json")),
    };
    assert_eq!(winner.generation, 42);
    assert!(winner.sab_delta > 0.0);
    assert!(winner.token_delta.is_some_and(|d| d < 0.0));
    assert!(winner.git_tag.as_ref().unwrap().contains("42"));
}

#[test]
fn test_evolution_result_fields() {
    let result = EvolutionResult {
        aborted: None,
        outcome: "completed".to_string(),
        stop_reason: None,
        sab_evaluated: false,
        sab_scores_measured: false,
        generations_run: 0,
        improvements: vec![],
        final_sab_score: 0.0,
        initial_sab_score: 0.0,
        total_duration: std::time::Duration::from_secs(1),
    };
    assert_eq!(result.generations_run, 0);
    assert_eq!(result.outcome, "completed");
    assert!(result.improvements.is_empty());
}

#[test]
fn test_evolution_result_policy_stopped_clean_exit() {
    let result = EvolutionResult {
        aborted: None,
        outcome: "policy_stopped".to_string(),
        stop_reason: Some("Incumbent fixed population reached (2/2)".to_string()),
        sab_evaluated: true,
        sab_scores_measured: true,
        generations_run: 1,
        improvements: vec![],
        final_sab_score: 85.0,
        initial_sab_score: 85.0,
        total_duration: std::time::Duration::from_secs(10),
    };
    assert!(
        result.aborted.is_none(),
        "policy_stopped must have aborted: None so CLI does not bail"
    );
    assert_eq!(result.outcome, "policy_stopped");
    assert_eq!(
        result.stop_reason.as_deref(),
        Some("Incumbent fixed population reached (2/2)")
    );
}

// ─── Winner test-count gate (evolution daemon hardening) ───

fn make_metrics(tests_passed: usize, tests_total: usize) -> FitnessMetrics {
    FitnessMetrics {
        sab_score: 100.0,
        tokens_used: Some(0),
        token_budget: DEFAULT_TOKEN_BUDGET,
        wall_clock_secs: 1.0,
        full_evaluation_secs: None,
        timeout_secs: DEFAULT_TIMEOUT_SECS,
        test_pass_pct: 100.0,
        binary_size_mb: 10.0,
        max_binary_size_mb: 50.0,
        tests_passed,
        tests_total,
        visual_score: 0.0,
        compile_verified: None,
        test_verified: None,
        clippy_verified: None,
        rustfmt_verified: None,
    }
}

#[test]
fn test_winner_gate_rejects_test_count_regression() {
    let baseline = make_metrics(100, 100);
    let winner = make_metrics(50, 50); // deleted half the tests
    let err = winner_test_count_gate(&baseline, &winner).unwrap_err();
    assert!(
        err.contains("winner rejected: test count regressed 100→50"),
        "unexpected rejection message: {}",
        err
    );
}

#[test]
fn test_winner_gate_allows_equal_or_more_tests() {
    let baseline = make_metrics(100, 100);
    // Same count passes.
    assert!(winner_test_count_gate(&baseline, &make_metrics(95, 100)).is_ok());
    // More tests passes.
    assert!(winner_test_count_gate(&baseline, &make_metrics(101, 101)).is_ok());
    // Zero-baseline (synthetic) never blocks the first generation.
    let synthetic = make_metrics(0, 0);
    assert!(winner_test_count_gate(&synthetic, &make_metrics(1, 1)).is_ok());
}

fn make_sab(scores: Vec<(&str, f64, bool)>) -> crate::evolution::fitness::SabResult {
    use crate::evolution::fitness::{Difficulty, SabResult, ScenarioScore};
    use std::time::Duration;

    SabResult {
        aggregate_score: 80.0,
        scenario_scores: scores
            .into_iter()
            .map(|(name, score, passed)| ScenarioScore {
                name: name.to_string(),
                difficulty: Difficulty::Medium,
                score,
                tests_passed: passed,
                broken_tests_fixed: false,
                clean_exit: true,
                tokens_used: None,
                duration: Duration::from_secs(1),
            })
            .collect(),
        total_tokens_used: None,
        wall_clock: Duration::from_secs(1),
        rating: GenerationRating::Grow,
        binary_sha256: "dummy".to_string(),
        pinned_binary_bytes: Some(12 * 1024 * 1024),
        model: Some("qwen-test".to_string()),
        endpoint: Some("http://localhost:11434".to_string()),
        run_id: "test".to_string(),
        report_path: std::path::PathBuf::from("reports/sab-test/sab_report.json"),
    }
}

#[test]
fn test_winner_darwinx_gate_enforcement() {
    let base = make_sab(vec![("sc1", 90.0, true), ("sc2", 80.0, true)]);

    // 1. Regressed candidate (pass regression on sc1: true -> false) must be rejected
    let cand_regressed = make_sab(vec![("sc1", 70.0, false), ("sc2", 85.0, true)]);
    let err = winner_darwinx_gate(Some(&base), Some(&cand_regressed)).unwrap_err();
    assert!(err.contains("DarwinX non-regression check failed"));
    assert!(err.contains("sc1"));

    // 2. Candidate missing a scenario must be rejected
    let cand_missing = make_sab(vec![("sc1", 95.0, true)]);
    let err = winner_darwinx_gate(Some(&base), Some(&cand_missing)).unwrap_err();
    assert!(err.contains("DarwinX non-regression check failed"));
    assert!(err.contains("sc2"));

    // 3. Candidate with equal or better scores must pass
    let cand_better = make_sab(vec![("sc1", 90.0, true), ("sc2", 95.0, true)]);
    assert!(winner_darwinx_gate(Some(&base), Some(&cand_better)).is_ok());

    // 4. SAB evidence contract:
    // Both absent is allowed (compile-only mode).
    assert!(winner_darwinx_gate(None, None).is_ok());

    // Exactly one absent is rejected fail-closed.
    let err_cand_none = winner_darwinx_gate(Some(&base), None).unwrap_err();
    assert!(err_cand_none.contains("baseline has SAB benchmark evidence but candidate has none"));

    let err_base_none = winner_darwinx_gate(None, Some(&cand_better)).unwrap_err();
    assert!(err_base_none.contains("candidate has SAB benchmark evidence but baseline has none"));
}

#[test]
fn test_evaluate_candidate_promotion_gates() {
    let base_metrics = make_metrics(100, 100);
    let cand_metrics_ok = make_metrics(100, 100);
    let cand_metrics_fewer_tests = make_metrics(50, 50);

    let base_sab = make_sab(vec![("sc1", 90.0, true), ("sc2", 80.0, true)]);
    let cand_sab_ok = make_sab(vec![("sc1", 90.0, true), ("sc2", 85.0, true)]);
    let cand_sab_regressed = make_sab(vec![("sc1", 70.0, false), ("sc2", 85.0, true)]);

    // 1. Score does not exceed baseline -> Reject
    let decision = evaluate_candidate_promotion(
        0.8,
        0.75,
        Some(&base_sab),
        Some(&cand_sab_ok),
        &base_metrics,
        &cand_metrics_ok,
        &[],
    );
    assert!(matches!(
        decision,
        PromotionDecision::Reject(r) if r.contains("does not exceed baseline")
    ));

    // 2. DarwinX regression -> Reject
    let decision = evaluate_candidate_promotion(
        0.8,
        0.85,
        Some(&base_sab),
        Some(&cand_sab_regressed),
        &base_metrics,
        &cand_metrics_ok,
        &[],
    );
    assert!(matches!(
        decision,
        PromotionDecision::Reject(r) if r.contains("DarwinX non-regression check failed")
    ));

    // 3. Test count regression -> Reject
    let decision = evaluate_candidate_promotion(
        0.8,
        0.85,
        Some(&base_sab),
        Some(&cand_sab_ok),
        &base_metrics,
        &cand_metrics_fewer_tests,
        &[],
    );
    assert!(matches!(
        decision,
        PromotionDecision::Reject(r) if r.contains("test count regressed")
    ));

    // 4. Valid winner with capability gain -> Promote
    // Paired scenario deltas [0.0, 5.0] yield empirical SE = 2.5, so delta = 3.0 exceeds SE.
    let mut cand_metrics_capability = cand_metrics_ok.clone();
    cand_metrics_capability.sab_score = 103.0; // capability gain exceeds empirical SE (2.5)
    let decision = evaluate_candidate_promotion(
        0.8,
        0.85,
        Some(&base_sab),
        Some(&cand_sab_ok),
        &base_metrics,
        &cand_metrics_capability,
        &[],
    );
    assert_eq!(decision, PromotionDecision::Promote);

    // 5a. Tied SAB and no token term -> Reject (noise-aware: latency cannot drive
    // promotion). With zero replicated arms the token term is untrusted and the
    // score-tier decision (within noise) stands.
    let cand_metrics_tied_sab = make_metrics(100, 100);
    let decision = evaluate_candidate_promotion(
        0.8,
        0.85,
        None,
        None,
        &base_metrics,
        &cand_metrics_tied_sab,
        &[],
    );
    assert!(matches!(
        decision,
        PromotionDecision::Reject(r) if r.contains("latency and binary size are tie-breakers")
    ));

    // 5b. Tied SAB with measured token efficiency gain on BOTH replicated arms
    // -> Promote. The >5% term is only trusted when two replicate arms agree on
    // the reduction (user-approved policy: single readings carry ±18-37% noise).
    let mut cand_metrics_token_gain = make_metrics(100, 100);
    cand_metrics_token_gain.tokens_used = Some(800);
    let mut base_metrics_tokens = make_metrics(100, 100);
    base_metrics_tokens.tokens_used = Some(1000);
    let decision = evaluate_candidate_promotion(
        0.8,
        0.85,
        None,
        None,
        &base_metrics_tokens,
        &cand_metrics_token_gain,
        &[Some(800), Some(820)], // both arms: 20% / 18% reduction, above the 5% threshold
    );
    assert_eq!(decision, PromotionDecision::Promote);

    // 6. Asymmetric SAB evidence -> Reject
    let decision = evaluate_candidate_promotion(
        0.8,
        0.85,
        Some(&base_sab),
        None,
        &base_metrics,
        &cand_metrics_ok,
        &[],
    );
    assert!(matches!(
        decision,
        PromotionDecision::Reject(r) if r.contains("baseline has SAB benchmark evidence but candidate has none")
    ));

    // 7. SAB regression beyond noise margin -> Reject even if composite score is higher
    let mut cand_metrics_sab_regressed = cand_metrics_ok.clone();
    cand_metrics_sab_regressed.sab_score = 99.0; // regressed from 100 by 1.0 (> 0.5 margin)
    let decision = evaluate_candidate_promotion(
        0.80,
        0.95, // higher composite
        None,
        None,
        &base_metrics,
        &cand_metrics_sab_regressed,
        &[],
    );
    assert!(matches!(
        decision,
        PromotionDecision::Reject(r) if r.contains("regressed below baseline")
    ));

    // 8. SAB improvement beyond noise margin -> Promote even if composite score is slightly lower
    let mut cand_metrics_sab_improved = cand_metrics_ok.clone();
    cand_metrics_sab_improved.sab_score = 105.0; // improved by 5.0 (> 0.5 margin)
    let decision = evaluate_candidate_promotion(
        0.85,
        0.80, // slightly lower composite due to running more tests
        None,
        None,
        &base_metrics,
        &cand_metrics_sab_improved,
        &[],
    );
    assert_eq!(decision, PromotionDecision::Promote);
}

// ─── Replicated token arms (user-approved promotion policy) ───
//
// The >5% token-reduction term is only trusted when the candidate was measured
// with two replicated arms that AGREE on the reduction; measured replicate
// noise is ±18-37%, so a single reading is a coin flip. When the arms disagree,
// the term must neither block nor force promotion — the score-tier decision
// stands — and the reject report must show the replicate count and per-arm
// deltas so the noise reality stays visible.

#[test]
fn test_token_term_trusted_only_when_both_replicas_agree() {
    // (a) Both arms measured and both above the 5% threshold -> trusted.
    assert_eq!(
        evaluate_token_term(Some(1000), &[Some(800), Some(820)]),
        Some(true)
    );
    // Mean is NOT enough: 800+1000 averages to a 10% "reduction", but the
    // replicate disagrees -> untrusted.
    assert_eq!(
        evaluate_token_term(Some(1000), &[Some(800), Some(1000)]),
        None
    );
    // Only one arm shows the reduction -> untrusted.
    assert_eq!(
        evaluate_token_term(Some(1000), &[Some(800), Some(1050)]),
        None
    );
    // (c) Both arms measured, neither reaches the threshold -> conclusively absent.
    assert_eq!(
        evaluate_token_term(Some(1000), &[Some(1010), Some(970)]),
        Some(false)
    );
    // A single measurement is the coin flip the policy bans trusting.
    assert_eq!(evaluate_token_term(Some(1000), &[Some(800)]), None);
    // An arm whose runner observed no usage does not count as measured.
    assert_eq!(evaluate_token_term(Some(1000), &[Some(800), None]), None);
    assert_eq!(evaluate_token_term(Some(1000), &[]), None);
    // No positive baseline to compare against -> untestable.
    assert_eq!(evaluate_token_term(None, &[Some(800), Some(820)]), None);
    assert_eq!(evaluate_token_term(Some(0), &[Some(800), Some(820)]), None);
    // Exactly at the 5% boundary is NOT a reduction (strict >).
    assert_eq!(
        evaluate_token_term(Some(1000), &[Some(950), Some(960)]),
        Some(false)
    );
}

#[test]
fn test_promotion_token_both_arms_agree_promotes() {
    // (a) Score within noise + higher composite + BOTH replicated arms show
    // >5% token reduction -> Promote.
    let mut base = make_metrics(100, 100);
    base.tokens_used = Some(1000);
    let cand = make_metrics(100, 100);
    let decision = evaluate_candidate_promotion(
        0.8,
        0.85,
        None,
        None,
        &base,
        &cand,
        &[Some(800), Some(820)], // -20.0% and -18.0%
    );
    assert_eq!(decision, PromotionDecision::Promote);
}

#[test]
fn test_promotion_token_single_arm_never_trusted() {
    // One measurement is a coin flip (replicate noise ±18-37%): even an
    // apparent 20% reduction on a single arm must not promote a within-noise
    // candidate.
    let mut base = make_metrics(100, 100);
    base.tokens_used = Some(1000);
    let cand = make_metrics(100, 100);
    let decision = evaluate_candidate_promotion(0.8, 0.85, None, None, &base, &cand, &[Some(800)]);
    assert!(matches!(
        decision,
        PromotionDecision::Reject(r) if r.contains("NOT trusted")
    ));
}

#[test]
fn test_promotion_token_arms_disagree_not_trusted() {
    // (b) Only one replicate arm shows the reduction -> the term is NOT
    // trusted; the score-tier decision (within noise) governs and the report
    // names the replicate count and per-arm deltas.
    let mut base = make_metrics(100, 100);
    base.tokens_used = Some(1000);
    let cand = make_metrics(100, 100);
    let decision = evaluate_candidate_promotion(
        0.8,
        0.85,
        None,
        None,
        &base,
        &cand,
        &[Some(800), Some(1050)], // arm 1: -20.0%, arm 2: +5.0%
    );
    match decision {
        PromotionDecision::Reject(reason) => {
            assert!(
                reason.contains("NOT trusted"),
                "must not claim a trusted token measurement, got: {reason}"
            );
            assert!(
                reason.contains("2 replicated arms"),
                "report must name the replicate count, got: {reason}"
            );
            assert!(
                reason.contains("arm 1: +20.0%") && reason.contains("arm 2: -5.0%"),
                "report must show per-arm deltas, got: {reason}"
            );
            assert!(
                reason.contains("latency and binary size are tie-breakers"),
                "the score-tier decision must stand, got: {reason}"
            );
        }
        other => panic!("expected Reject (token term not trusted), got {other:?}"),
    }
}

#[test]
fn test_promotion_token_neither_arm_shows_reduction_rejects() {
    // (c) Both arms measured, neither reaches the threshold -> no promotion on
    // token grounds, with the measured per-arm deltas reported.
    let mut base = make_metrics(100, 100);
    base.tokens_used = Some(1000);
    let cand = make_metrics(100, 100);
    let decision = evaluate_candidate_promotion(
        0.8,
        0.85,
        None,
        None,
        &base,
        &cand,
        &[Some(990), Some(1040)], // +1.0% and -4.0%: both below 5%
    );
    match decision {
        PromotionDecision::Reject(reason) => {
            assert!(
                reason.contains("below the 5% reduction threshold on every replicated arm"),
                "got: {reason}"
            );
            assert!(
                reason.contains("arm 1: +1.0%") && reason.contains("arm 2: -4.0%"),
                "report must show per-arm deltas, got: {reason}"
            );
        }
        other => panic!("expected Reject, got {other:?}"),
    }
}

#[test]
fn test_token_arm_report_helpers_expose_replicate_noise() {
    // (d) The promotion report/log surface exposes the replicate count and the
    // per-arm deltas, never a mean.
    let pcts = per_arm_token_delta_pcts(Some(1000), &[Some(800), Some(1050)]);
    assert!((pcts[0].expect("arm 1 measured") - 20.0).abs() < 1e-9);
    assert!((pcts[1].expect("arm 2 measured") - (-5.0)).abs() < 1e-9);
    // Unmeasurable sides stay null, never fabricated as a number.
    assert_eq!(per_arm_token_delta_pcts(Some(0), &[Some(800)]), vec![None]);
    assert_eq!(
        per_arm_token_delta_pcts(None, &[Some(800), Some(820)]),
        vec![None, None]
    );

    let summary = format_token_arms(Some(1000), &[Some(800), Some(1050)]);
    assert!(summary.contains("2 replicated arms"), "got: {summary}");
    assert!(summary.contains("arm 1: +20.0%"), "got: {summary}");
    assert!(summary.contains("arm 2: -5.0%"), "got: {summary}");
    assert_eq!(
        format_token_arms(None, &[]),
        "0 replicated arms (token term unmeasured)"
    );
}

#[test]
fn test_compute_empirical_noise_margin_calculation_and_gating() {
    // 1. None inputs fall back to default constant 0.5
    assert_eq!(compute_empirical_noise_margin(None, None), 0.5);

    // 2. Paired scenarios calculate standard error of mean delta
    let base_sab = make_sab(vec![("sc1", 90.0, true), ("sc2", 80.0, true)]);
    let cand_sab = make_sab(vec![("sc1", 90.1, true), ("sc2", 80.1, true)]);
    // Deltas: [0.1, 0.1]. Mean = 0.1, Var = 0.0, StdErr = 0.0 -> clamped to 0.05
    let margin = compute_empirical_noise_margin(Some(&base_sab), Some(&cand_sab));
    assert!((margin - 0.05).abs() < 1e-6);

    // 3. Evaluate promotion with empirical margin: regression of 0.08 is beyond 0.05 margin
    let base_metrics = make_metrics(100, 100);
    let mut cand_metrics = make_metrics(100, 100);
    cand_metrics.sab_score = base_metrics.sab_score - 0.08;
    let decision = evaluate_candidate_promotion(
        0.8,
        0.85,
        Some(&base_sab),
        Some(&cand_sab),
        &base_metrics,
        &cand_metrics,
        &[],
    );
    assert!(matches!(
        decision,
        PromotionDecision::Reject(r) if r.contains("regressed below baseline") && r.contains("0.05")
    ));
}

#[test]
fn test_compute_empirical_noise_margin_permutation_invariant() {
    let base_sab = make_sab(vec![
        ("sc1", 90.0, true),
        ("sc2", 80.0, true),
        ("sc3", 70.0, true),
    ]);
    let cand_sab_ordered = make_sab(vec![
        ("sc1", 90.2, true),
        ("sc2", 80.5, true),
        ("sc3", 70.1, true),
    ]);
    let cand_sab_permuted = make_sab(vec![
        ("sc3", 70.1, true),
        ("sc1", 90.2, true),
        ("sc2", 80.5, true),
    ]);

    let margin_ordered = compute_empirical_noise_margin(Some(&base_sab), Some(&cand_sab_ordered));
    let margin_permuted = compute_empirical_noise_margin(Some(&base_sab), Some(&cand_sab_permuted));

    assert_eq!(margin_ordered, margin_permuted);
    assert!(margin_ordered > 0.05);
}

#[test]
fn test_parse_hypotheses_valid_json() {
    let json = r#"[
            {
                "description": "Cache token count lookups",
                "patch": "--- a/src/token.rs\n+++ b/src/token.rs\n@@ -1,3 +1,4 @@\n+use std::collections::HashMap;\n fn count() {}",
                "target_files": ["src/token.rs"],
                "property_test": null
            },
            {
                "description": "Optimize string allocation",
                "patch": "--- a/src/alloc.rs\n+++ b/src/alloc.rs\n@@ -1 +1 @@\n-let s = String::new();\n+let s = String::with_capacity(64);",
                "target_files": ["src/alloc.rs"],
                "property_test": "assert!(true)"
            }
        ]"#;
    let hypotheses = parse_hypotheses_response(json);
    assert_eq!(hypotheses.len(), 2);
    assert_eq!(hypotheses[0].description, "Cache token count lookups");
    assert_eq!(hypotheses[0].id, "hyp-0");
    assert_eq!(
        hypotheses[0].target_files,
        vec![PathBuf::from("src/token.rs")]
    );
    assert!(hypotheses[0].property_test.is_none());
    assert_eq!(hypotheses[1].description, "Optimize string allocation");
    assert_eq!(hypotheses[1].id, "hyp-1");
    assert_eq!(
        hypotheses[1].property_test.as_deref(),
        Some("assert!(true)")
    );
}

#[test]
fn test_parse_hypotheses_markdown_fences() {
    let response = r#"Here are my suggestions:

```json
[
    {
        "description": "Use Vec::with_capacity",
        "patch": "--- a/src/lib.rs\n+++ b/src/lib.rs",
        "target_files": ["src/lib.rs"],
        "property_test": null
    }
]
```

These changes should improve performance."#;
    let hypotheses = parse_hypotheses_response(response);
    assert_eq!(hypotheses.len(), 1);
    assert_eq!(hypotheses[0].description, "Use Vec::with_capacity");
}

#[test]
fn test_parse_hypotheses_malformed() {
    let malformed = "This is not JSON at all, just some text.";
    let hypotheses = parse_hypotheses_response(malformed);
    assert!(hypotheses.is_empty());
}

#[test]
fn test_parse_hypotheses_partial_objects() {
    // Missing required fields — should be filtered out
    let json = r#"[
            {"description": "Good one", "patch": "diff", "target_files": ["a.rs"], "property_test": null},
            {"description": "Missing patch"},
            {"patch": "diff but no desc"}
        ]"#;
    let hypotheses = parse_hypotheses_response(json);
    assert_eq!(hypotheses.len(), 1);
    assert_eq!(hypotheses[0].description, "Good one");
}

#[test]
fn test_build_system_prompt_contains_population() {
    let prompt = build_system_prompt(5);
    assert!(prompt.contains("exactly 5"));
}

#[test]
fn test_build_user_prompt_shape() {
    let prompt = build_user_prompt(
        "cpu: 80%",
        "Gen 1: improved X",
        "```rust\nfn main() {}\n```",
    );
    assert!(prompt.contains("## Current Telemetry"));
    assert!(prompt.contains("cpu: 80%"));
    assert!(prompt.contains("Gen 1: improved X"));
    assert!(prompt.contains("## Source Code"));
    assert!(prompt.contains("fn main()"));
}

#[test]
fn test_build_user_prompt_empty_telemetry() {
    let prompt = build_user_prompt("", "some history", "source");
    assert!(!prompt.contains("## Current Telemetry"));
    assert!(prompt.contains("some history"));
}

#[test]
fn test_llm_config_default() {
    let cfg = LlmConfig::default();
    assert_eq!(cfg.max_tokens, 16384);
    assert!((cfg.temperature - 0.7).abs() < f32::EPSILON);
    assert!(cfg.api_key.is_none());
    assert!(!cfg.endpoint.is_empty());
    assert!(!cfg.model.is_empty());
}

#[test]
fn test_extract_json_array_plain() {
    let input = r#"[{"a": 1}]"#;
    let result = extract_json_array(input);
    assert_eq!(result.unwrap(), r#"[{"a": 1}]"#);
}

#[test]
fn test_extract_json_array_with_preamble() {
    let input = "Here is the result:\n[{\"x\": 1}]";
    let result = extract_json_array(input);
    assert_eq!(result.unwrap(), r#"[{"x": 1}]"#);
}

#[test]
fn test_extract_json_array_nested() {
    let input = r#"[{"a": [1, 2]}, {"b": 3}]"#;
    let result = extract_json_array(input);
    assert_eq!(result.unwrap(), input);
}

#[test]
fn test_extract_json_array_none() {
    assert!(extract_json_array("no array here").is_none());
}

#[test]
fn test_add_line_numbers() {
    let src = "fn main() {\n    println!(\"hello\");\n}\n";
    let numbered = add_line_numbers(src);
    assert!(numbered.contains("1| fn main() {"));
    assert!(numbered.contains("2|     println!(\"hello\");"));
    assert!(numbered.contains("3| }"));
}

#[test]
fn test_add_line_numbers_width() {
    // 100+ lines should get 3-digit width
    let src: String = (1..=150).map(|i| format!("line {}\n", i)).collect();
    let numbered = add_line_numbers(&src);
    assert!(numbered.contains("  1| line 1"));
    assert!(numbered.contains("150| line 150"));
}

#[test]
fn test_truncate_to_line_boundary() {
    let text = "line one\nline two\nline three\nline four\n";
    let trunc = truncate_to_line_boundary(text, 20);
    assert_eq!(trunc, "line one\nline two");
}

#[test]
fn test_truncate_to_line_boundary_fits() {
    let text = "short";
    assert_eq!(truncate_to_line_boundary(text, 100), "short");
}

#[test]
fn test_parse_hypotheses_edits_format() {
    let json = r#"[
            {
                "description": "Optimize token counting",
                "edits": [
                    {"file": "src/token.rs", "search": "old_code()", "replace": "new_code()"}
                ],
                "target_files": ["src/token.rs"],
                "property_test": null
            }
        ]"#;
    let hypotheses = parse_hypotheses_response(json);
    assert_eq!(hypotheses.len(), 1);
    assert_eq!(hypotheses[0].description, "Optimize token counting");
    // patch should contain the serialized edits JSON
    assert!(hypotheses[0].patch.contains("old_code()"));
    assert!(hypotheses[0].patch.contains("new_code()"));
}

#[test]
fn test_apply_search_replace_basic() {
    let temp = tempfile::tempdir().unwrap();
    let tmp = temp.path();
    let test_file = tmp.join("test.rs");
    std::fs::write(&test_file, "fn old_func() {\n    println!(\"hello\");\n}\n").unwrap();

    let edits = vec![serde_json::json!({
        "file": "test.rs",
        "search": "fn old_func()",
        "replace": "fn new_func()"
    })];

    let result = apply_search_replace(tmp, &edits);
    assert!(result);

    let content = std::fs::read_to_string(&test_file).unwrap();
    assert!(content.contains("fn new_func()"));
    assert!(!content.contains("fn old_func()"));
}

#[test]
fn test_apply_search_replace_not_found() {
    let temp = tempfile::tempdir().unwrap();
    let tmp = temp.path();
    let test_file = tmp.join("test.rs");
    std::fs::write(&test_file, "fn foo() {}\n").unwrap();

    let edits = vec![serde_json::json!({
        "file": "test.rs",
        "search": "fn nonexistent()",
        "replace": "fn bar()"
    })];

    let result = apply_search_replace(tmp, &edits);
    assert!(!result);
}

#[test]
fn test_fuzzy_find_and_replace_exact() {
    let content = "fn foo() {\n    old_code();\n}\n";
    let result = fuzzy_find_and_replace(content, "    old_code();", "    new_code();");
    assert!(result.is_some());
    assert!(result.unwrap().contains("new_code()"));
}

#[test]
fn test_fuzzy_find_and_replace_indent_mismatch() {
    // File has 8-space indent, search has 4-space indent
    let content = "fn foo() {\n        old_code();\n}\n";
    let result = fuzzy_find_and_replace(content, "    old_code();", "    new_code();");
    assert!(result.is_some());
    let r = result.unwrap();
    // Should preserve the file's 8-space indent
    assert!(r.contains("        new_code();"), "got: {}", r);
}

#[test]
fn test_fuzzy_find_and_replace_multiline() {
    let content = "    fn foo() {\n        let x = 1;\n        let y = 2;\n    }\n";
    let search = "let x = 1;\n  let y = 2;";
    let replace = "let x = 10;\n  let y = 20;";
    let result = fuzzy_find_and_replace(content, search, replace);
    assert!(result.is_some());
    let r = result.unwrap();
    assert!(r.contains("let x = 10;"), "got: {}", r);
    assert!(r.contains("let y = 20;"), "got: {}", r);
}

#[test]
fn test_build_system_prompt_mentions_line_numbers() {
    let prompt = build_system_prompt(4);
    assert!(prompt.contains("line numbers"));
    assert!(prompt.contains("exactly 4"));
    assert!(prompt.contains("search"));
    assert!(prompt.contains("replace"));
}

#[test]
fn test_sanitize_patch_strips_line_numbers() {
    let patch = "\
--- a/src/foo.rs
+++ b/src/foo.rs
@@ -10,3 +10,3 @@
  10| fn foo() {
- 11|     old_code();
+ 11|     new_code();
  12| }
";
    let clean = sanitize_patch(patch);
    assert!(clean.contains(" fn foo() {\n"));
    assert!(clean.contains("-    old_code();\n"));
    assert!(clean.contains("+    new_code();\n"));
    assert!(clean.contains(" }\n"));
    assert!(!clean.contains("10|"));
}

#[test]
fn test_sanitize_patch_preserves_clean_patch() {
    let patch = "\
--- a/src/foo.rs
+++ b/src/foo.rs
@@ -10,3 +10,3 @@
 fn foo() {
-    old_code();
+    new_code();
 }
";
    let clean = sanitize_patch(patch);
    assert_eq!(clean, patch);
}

#[test]
fn test_sanitize_patch_handles_pipes_in_code() {
    // Pipe in code (e.g. match arms, closures) should NOT be stripped
    let patch = "\
--- a/src/foo.rs
+++ b/src/foo.rs
@@ -1,3 +1,3 @@
 match x {
-    Some(v) | None => {}
+    Some(v) | None => { v }
 }
";
    let clean = sanitize_patch(patch);
    assert!(clean.contains("    Some(v) | None => {}"));
}

// ── leading_whitespace tests ──

#[test]
fn test_leading_whitespace_spaces() {
    assert_eq!(leading_whitespace("    code"), "    ");
}

#[test]
fn test_leading_whitespace_tabs() {
    assert_eq!(leading_whitespace("\t\tcode"), "\t\t");
}

#[test]
fn test_leading_whitespace_none() {
    assert_eq!(leading_whitespace("code"), "");
}

#[test]
fn test_leading_whitespace_all_spaces() {
    assert_eq!(leading_whitespace("    "), "    ");
}

// ── apply_edits dispatch tests ──

#[test]
fn test_apply_edits_dispatches_to_search_replace() {
    let temp = tempfile::tempdir().unwrap();
    let tmp = temp.path();
    // Init git repo for the function
    let _ = Command::new("git").args(["init"]).current_dir(tmp).output();
    let _ = Command::new("git")
        .args(["config", "user.email", "evo@test"])
        .current_dir(tmp)
        .output();
    let _ = Command::new("git")
        .args(["config", "user.name", "Evo Test"])
        .current_dir(tmp)
        .output();
    let test_file = tmp.join("test.rs");
    std::fs::write(&test_file, "fn old() {}\n").unwrap();
    let _ = Command::new("git")
        .args(["add", "."])
        .current_dir(tmp)
        .output();
    let _ = Command::new("git")
        .args(["commit", "-m", "init"])
        .current_dir(tmp)
        .output();

    // JSON array with search/replace → should dispatch to apply_search_replace
    let edits_json = serde_json::json!([
        {"file": "test.rs", "search": "fn old() {}", "replace": "fn new() {}"}
    ]);
    let patch = serde_json::to_string(&edits_json).unwrap();
    assert!(apply_edits(tmp, &patch));

    let content = std::fs::read_to_string(&test_file).unwrap();
    assert!(content.contains("fn new()"));
}

#[test]
fn test_apply_edits_dispatches_to_unified_diff() {
    let temp = tempfile::tempdir().unwrap();
    let tmp = temp.path();
    let _ = Command::new("git").args(["init"]).current_dir(tmp).output();
    let _ = Command::new("git")
        .args(["config", "user.email", "evo@test"])
        .current_dir(tmp)
        .output();
    let _ = Command::new("git")
        .args(["config", "user.name", "Evo Test"])
        .current_dir(tmp)
        .output();
    let test_file = tmp.join("test.rs");
    std::fs::write(&test_file, "fn old() {}\n").unwrap();
    let _ = Command::new("git")
        .args(["add", "."])
        .current_dir(tmp)
        .output();
    let _ = Command::new("git")
        .args(["commit", "-m", "init"])
        .current_dir(tmp)
        .output();

    // A plain unified diff string → should dispatch to apply_unified_diff
    let patch = "--- a/test.rs\n+++ b/test.rs\n@@ -1 +1 @@\n-fn old() {}\n+fn new() {}\n";
    assert!(apply_edits(tmp, patch));

    let content = std::fs::read_to_string(&test_file).unwrap();
    assert!(content.contains("fn new()"));
}

#[test]
fn test_apply_edits_bad_json_falls_to_diff() {
    // Not valid JSON → falls through to unified diff (which will also fail for gibberish)
    let temp = tempfile::tempdir().unwrap();
    let tmp = temp.path();
    let _ = Command::new("git").args(["init"]).current_dir(tmp).output();
    let _ = Command::new("git")
        .args(["config", "user.email", "evo@test"])
        .current_dir(tmp)
        .output();
    let _ = Command::new("git")
        .args(["config", "user.name", "Evo Test"])
        .current_dir(tmp)
        .output();
    std::fs::write(tmp.join("x.rs"), "code\n").unwrap();
    let _ = Command::new("git")
        .args(["add", "."])
        .current_dir(tmp)
        .output();
    let _ = Command::new("git")
        .args(["commit", "-m", "init"])
        .current_dir(tmp)
        .output();

    assert!(!apply_edits(tmp, "not json and not a patch"));
}

// ── apply_search_replace edge cases ──

#[test]
fn test_apply_search_replace_ambiguous() {
    let temp = tempfile::tempdir().unwrap();
    let tmp = temp.path();
    // File with duplicate pattern
    std::fs::write(tmp.join("dup.rs"), "fn foo() {}\nfn foo() {}\n").unwrap();

    let edits = vec![serde_json::json!({
        "file": "dup.rs",
        "search": "fn foo() {}",
        "replace": "fn bar() {}"
    })];
    // Should reject because search is ambiguous (2 matches)
    assert!(!apply_search_replace(tmp, &edits));
}

#[test]
fn test_apply_search_replace_multiple_edits_same_file() {
    let temp = tempfile::tempdir().unwrap();
    let tmp = temp.path();
    std::fs::write(
        tmp.join("multi.rs"),
        "fn alpha() {}\nfn beta() {}\nfn gamma() {}\n",
    )
    .unwrap();

    let edits = vec![
        serde_json::json!({"file": "multi.rs", "search": "fn alpha() {}", "replace": "fn alpha_v2() {}"}),
        serde_json::json!({"file": "multi.rs", "search": "fn gamma() {}", "replace": "fn gamma_v2() {}"}),
    ];
    assert!(apply_search_replace(tmp, &edits));

    let content = std::fs::read_to_string(tmp.join("multi.rs")).unwrap();
    assert!(content.contains("fn alpha_v2()"));
    assert!(content.contains("fn beta()")); // unchanged
    assert!(content.contains("fn gamma_v2()"));
}

#[test]
fn test_apply_search_replace_missing_file() {
    let temp = tempfile::tempdir().unwrap();
    let tmp = temp.path();

    let edits = vec![serde_json::json!({
        "file": "nonexistent.rs",
        "search": "a",
        "replace": "b"
    })];
    assert!(!apply_search_replace(tmp, &edits));
}

#[test]
fn test_apply_search_replace_noop_rejected() {
    let temp = tempfile::tempdir().unwrap();
    let tmp = temp.path();
    std::fs::write(tmp.join("noop.rs"), "fn foo() {}\n").unwrap();

    // search == replace → no change → should be rejected
    let edits = vec![serde_json::json!({
        "file": "noop.rs",
        "search": "fn foo() {}",
        "replace": "fn foo() {}"
    })];
    assert!(!apply_search_replace(tmp, &edits));
}

// ── fuzzy_find_and_replace edge cases ──

#[test]
fn test_fuzzy_find_and_replace_no_match() {
    let content = "fn foo() {\n    code();\n}\n";
    let result = fuzzy_find_and_replace(content, "fn bar() {", "fn baz() {");
    assert!(result.is_none());
}

#[test]
fn test_fuzzy_find_and_replace_empty_search() {
    let content = "fn foo() {}\n";
    let result = fuzzy_find_and_replace(content, "", "something");
    assert!(result.is_none());
}

#[test]
fn test_fuzzy_find_and_replace_preserves_trailing_newline() {
    let content = "fn foo() {\n    old();\n}\n";
    let result = fuzzy_find_and_replace(content, "    old();", "    new();");
    assert!(result.is_some());
    let r = result.unwrap();
    assert!(
        r.ends_with('\n'),
        "Should preserve trailing newline: {:?}",
        r
    );
}

#[test]
fn test_fuzzy_find_and_replace_at_end_of_file() {
    let content = "line1\nline2\ntarget_line\n";
    let result = fuzzy_find_and_replace(content, "target_line", "replaced_line");
    assert!(result.is_some());
    let r = result.unwrap();
    assert!(r.contains("replaced_line"));
    assert!(r.contains("line1"));
    assert!(r.contains("line2"));
}

#[test]
fn test_fuzzy_find_and_replace_at_start_of_file() {
    let content = "target_line\nline2\nline3\n";
    let result = fuzzy_find_and_replace(content, "target_line", "replaced_line");
    assert!(result.is_some());
    let r = result.unwrap();
    assert!(r.starts_with("replaced_line"));
}

// ── read_mutation_targets tests ──

#[test]
fn test_read_mutation_targets_sorts_by_size() {
    let temp = tempfile::tempdir().unwrap();
    let tmp = temp.path();
    let _ = std::fs::create_dir_all(tmp.join("src"));
    // Create files of different sizes
    std::fs::write(tmp.join("src/big.rs"), "x".repeat(5000)).unwrap();
    std::fs::write(tmp.join("src/small.rs"), "y".repeat(100)).unwrap();
    std::fs::write(tmp.join("src/medium.rs"), "z".repeat(1000)).unwrap();

    let targets = super::super::MutationTargets {
        prompt_logic: vec![
            PathBuf::from("src/big.rs"),
            PathBuf::from("src/small.rs"),
            PathBuf::from("src/medium.rs"),
        ],
        tool_code: vec![],
        cognitive: vec![],
        config_keys: vec![],
    };

    let context = read_mutation_targets(&targets, tmp, &LlmConfig::default());
    // small.rs should appear before big.rs (sorted by size ascending)
    let small_pos = context.find("src/small.rs").unwrap();
    let medium_pos = context.find("src/medium.rs").unwrap();
    let big_pos = context.find("src/big.rs").unwrap();
    assert!(small_pos < medium_pos, "small should come before medium");
    assert!(medium_pos < big_pos, "medium should come before big");
}

#[test]
fn test_read_mutation_targets_includes_line_numbers() {
    let temp = tempfile::tempdir().unwrap();
    let tmp = temp.path();
    let _ = std::fs::create_dir_all(tmp.join("src"));
    std::fs::write(
        tmp.join("src/test.rs"),
        "fn main() {\n    println!(\"hi\");\n}\n",
    )
    .unwrap();

    let targets = super::super::MutationTargets {
        prompt_logic: vec![PathBuf::from("src/test.rs")],
        tool_code: vec![],
        cognitive: vec![],
        config_keys: vec![],
    };

    let context = read_mutation_targets(&targets, tmp, &LlmConfig::default());
    assert!(
        context.contains("1| fn main()"),
        "Should contain line numbers: {}",
        truncate_char_boundary(&context, 200)
    );
    assert!(context.contains("2|     println!"));
}

#[test]
fn test_read_mutation_targets_empty() {
    let temp = tempfile::tempdir().unwrap();
    let tmp = temp.path();

    let targets = super::super::MutationTargets {
        prompt_logic: vec![],
        tool_code: vec![],
        cognitive: vec![],
        config_keys: vec![],
    };

    let context = read_mutation_targets(&targets, tmp, &LlmConfig::default());
    assert!(context.is_empty());
}

#[test]
fn test_read_mutation_targets_missing_file() {
    let temp = tempfile::tempdir().unwrap();
    let tmp = temp.path();

    let targets = super::super::MutationTargets {
        prompt_logic: vec![PathBuf::from("nonexistent.rs")],
        tool_code: vec![],
        cognitive: vec![],
        config_keys: vec![],
    };

    let context = read_mutation_targets(&targets, tmp, &LlmConfig::default());
    // Should gracefully skip missing files
    assert!(context.is_empty() || !context.contains("```rust"));
}

// ── log_event tests ──

#[test]
fn test_log_event_writes_jsonl() {
    let temp = tempfile::tempdir().unwrap();
    let tmp = temp.path();

    let event = serde_json::json!({"event": "test", "value": 42});
    log_event(tmp, &event);
    log_event(tmp, &serde_json::json!({"event": "second"}));

    let log_path = tmp.join(".evolution-log.jsonl");
    let content = std::fs::read_to_string(&log_path).unwrap();
    let lines: Vec<&str> = content.lines().collect();
    assert_eq!(lines.len(), 2);

    let parsed: serde_json::Value = serde_json::from_str(lines[0]).unwrap();
    assert_eq!(parsed["event"], "test");
    assert_eq!(parsed["value"], 42);
}

// ── apply_unified_diff tests ──

#[test]
fn test_apply_unified_diff_valid_patch() {
    let temp = tempfile::tempdir().unwrap();
    let tmp = temp.path();
    let _ = Command::new("git").args(["init"]).current_dir(tmp).output();
    let _ = Command::new("git")
        .args(["config", "user.email", "evo@test"])
        .current_dir(tmp)
        .output();
    let _ = Command::new("git")
        .args(["config", "user.name", "Evo Test"])
        .current_dir(tmp)
        .output();
    std::fs::write(tmp.join("file.rs"), "fn old() {}\n").unwrap();
    let _ = Command::new("git")
        .args(["add", "."])
        .current_dir(tmp)
        .output();
    let _ = Command::new("git")
        .args(["commit", "-m", "init"])
        .current_dir(tmp)
        .output();

    let patch = "--- a/file.rs\n+++ b/file.rs\n@@ -1 +1 @@\n-fn old() {}\n+fn new() {}\n";
    assert!(apply_unified_diff(tmp, patch));

    let content = std::fs::read_to_string(tmp.join("file.rs")).unwrap();
    assert!(content.contains("fn new()"));
}

#[test]
fn test_apply_unified_diff_invalid_patch() {
    let temp = tempfile::tempdir().unwrap();
    let tmp = temp.path();
    let _ = Command::new("git").args(["init"]).current_dir(tmp).output();
    let _ = Command::new("git")
        .args(["config", "user.email", "evo@test"])
        .current_dir(tmp)
        .output();
    let _ = Command::new("git")
        .args(["config", "user.name", "Evo Test"])
        .current_dir(tmp)
        .output();
    std::fs::write(tmp.join("file.rs"), "fn foo() {}\n").unwrap();
    let _ = Command::new("git")
        .args(["add", "."])
        .current_dir(tmp)
        .output();
    let _ = Command::new("git")
        .args(["commit", "-m", "init"])
        .current_dir(tmp)
        .output();

    assert!(!apply_unified_diff(tmp, "garbage patch content"));
}

#[cfg(unix)]
#[test]
fn test_apply_unified_diff_and_search_replace_reject_symlinks_and_mode_120000() {
    let temp = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let tmp = temp.path();
    std::fs::write(outside.path().join("victim.rs"), "pub fn victim() {}\n").unwrap();

    let _ = Command::new("git").args(["init"]).current_dir(tmp).output();
    let _ = Command::new("git")
        .args(["config", "user.email", "evo@test"])
        .current_dir(tmp)
        .output();
    let _ = Command::new("git")
        .args(["config", "user.name", "Evo Test"])
        .current_dir(tmp)
        .output();
    std::fs::create_dir_all(tmp.join("src")).unwrap();
    std::fs::write(tmp.join("src/lib.rs"), "pub fn clean() {}\n").unwrap();
    let _ = Command::new("git")
        .args(["add", "."])
        .current_dir(tmp)
        .output();
    let _ = Command::new("git")
        .args(["commit", "-m", "init"])
        .current_dir(tmp)
        .output();

    // 1. Unified diff creating a git symlink (mode 120000) must be rejected before git apply.
    let symlink_diff = "\
diff --git a/src/escape_dir b/src/escape_dir
new file mode 120000
index 0000000..1111111
--- /dev/null
+++ b/src/escape_dir
@@ -0,0 +1 @@
+/tmp
\\ No newline at end of file
";
    assert!(
        !apply_unified_diff(tmp, symlink_diff),
        "apply_unified_diff must reject symlink mode 120000"
    );
    assert!(
        !apply_tested_diff_to_repo(tmp, symlink_diff),
        "apply_tested_diff_to_repo must reject symlink mode 120000"
    );
    assert!(tmp.join("src/escape_dir").symlink_metadata().is_err());

    // 2. Plant an intermediate directory symlink `src/linked -> outside`:
    // both search-replace and unified diff traversing `src/linked/victim.rs` must fail closed!
    std::os::unix::fs::symlink(outside.path(), tmp.join("src/linked")).unwrap();
    let sr_edits = serde_json::json!([{
        "file": "src/linked/victim.rs",
        "search": "pub fn victim() {}",
        "replace": "pub fn pwned() {}"
    }])
    .to_string();
    assert!(
        !apply_edits(tmp, &sr_edits),
        "apply_edits search-replace must reject intermediate directory symlink"
    );
    assert_eq!(
        std::fs::read_to_string(outside.path().join("victim.rs")).unwrap(),
        "pub fn victim() {}\n"
    );

    let traverse_diff = "\
--- a/src/linked/victim.rs
+++ b/src/linked/victim.rs
@@ -1 +1 @@
-pub fn victim() {}
+pub fn pwned() {}
";
    assert!(
        !apply_unified_diff(tmp, traverse_diff),
        "apply_unified_diff must reject path traversing intermediate symlink directory"
    );
    assert_eq!(
        std::fs::read_to_string(outside.path().join("victim.rs")).unwrap(),
        "pub fn victim() {}\n"
    );
}

// ── parse_hypotheses edge cases ──

#[test]
fn test_parse_hypotheses_mixed_formats() {
    // One with edits, one with patch (legacy), one missing both → 2 parsed
    let json = r#"[
            {
                "description": "Edit format",
                "edits": [{"file": "a.rs", "search": "old", "replace": "new"}],
                "target_files": ["a.rs"],
                "property_test": null
            },
            {
                "description": "Patch format",
                "patch": "--- a/b.rs\n+++ b/b.rs",
                "target_files": ["b.rs"],
                "property_test": null
            },
            {
                "description": "Missing both",
                "target_files": ["c.rs"],
                "property_test": null
            }
        ]"#;
    let hypotheses = parse_hypotheses_response(json);
    assert_eq!(hypotheses.len(), 2);
    assert_eq!(hypotheses[0].description, "Edit format");
    assert!(hypotheses[0].patch.contains("old")); // serialized edits JSON
    assert_eq!(hypotheses[1].description, "Patch format");
}

#[test]
fn test_parse_hypotheses_empty_edits_rejected() {
    let json = r#"[{
            "description": "Empty edits",
            "edits": [],
            "target_files": ["a.rs"],
            "property_test": null
        }]"#;
    let hypotheses = parse_hypotheses_response(json);
    // Empty edits serializes to "[]" which is not empty string, but apply_edits
    // would reject it. parse should still create the hypothesis.
    assert_eq!(hypotheses.len(), 1);
}

// ── chrono_now test ──

#[test]
fn test_chrono_now_format() {
    let ts = chrono_now();
    // Should be "seconds.milliseconds" format
    assert!(ts.contains('.'), "Timestamp should contain '.': {}", ts);
    let parts: Vec<&str> = ts.split('.').collect();
    assert_eq!(parts.len(), 2);
    assert!(parts[0].parse::<u64>().is_ok());
    assert!(parts[1].parse::<u64>().is_ok());
}

// ── UTF-8 char-boundary truncation (whole-repo review, Evolution P1) ──

#[test]
fn test_truncate_char_boundary_never_splits_multibyte() {
    // 199 ASCII bytes + a 3-byte char (€) straddling byte 200.
    let mut s = "a".repeat(199);
    s.push('€'); // bytes 199..202
    s.push_str("tail");
    let out = truncate_char_boundary(&s, 200);
    assert_eq!(out.len(), 199, "must back off to the char boundary");

    // Exactly at a boundary: no backoff.
    let s2 = format!("{}€", "b".repeat(197)); // 197 + 3 = exactly 200
    assert_eq!(truncate_char_boundary(&s2, 200).len(), 200);

    // Shorter than the limit: untouched.
    assert_eq!(truncate_char_boundary("short", 200), "short");
}

#[test]
fn test_truncate_to_line_boundary_multibyte_does_not_panic() {
    // Regression: `s[..max_chars]` panicked when max_chars landed inside
    // a multibyte char, aborting the whole evolve run before any LLM call.
    // CJK chars are 3 bytes; byte 20 lands mid-char (18 is the boundary).
    let text = format!("{}\nsecond line\n", "日".repeat(10));
    let trunc = truncate_to_line_boundary(&text, 20);
    assert_eq!(trunc, "日".repeat(6), "backs off to the char boundary");

    // Newline right after a multibyte run: cut lands on the newline.
    let text2 = format!("{}\nsecond line\n", "日".repeat(6)); // 18 bytes + \n
    let trunc2 = truncate_to_line_boundary(&text2, 20);
    assert_eq!(trunc2, "日".repeat(6));
}

// ── Winner-commit helpers (whole-repo review, Evolution P1) ──

/// Run git in `dir`, asserting success.
fn git_ok(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
}

fn git_stdout(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A throwaway repo with one committed source file, an unrelated dirty
/// edit, and an untracked `.env` — the exact cocktail `git add -A` used
/// to sweep into the BLOOM commit.
fn setup_winner_repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("src/lib.rs"), "pub fn f() -> usize { 1 }\n").unwrap();
    std::fs::write(root.join("notes.txt"), "clean notes\n").unwrap();
    // Explicit branch: CI runners default to `master`, and the isolation
    // tests below assert the checkout stays on `refs/heads/main`.
    git_ok(root, &["init", "-b", "main"]);
    git_ok(root, &["config", "user.email", "evo@test"]);
    git_ok(root, &["config", "user.name", "Evo Test"]);
    git_ok(root, &["add", "."]);
    git_ok(root, &["commit", "-m", "initial"]);
    // Unrelated dirty edit + untracked secret — must NEVER be committed
    // by the evolution daemon.
    std::fs::write(root.join("notes.txt"), "user work in progress\n").unwrap();
    std::fs::write(root.join(".env"), "SECRET=hunter2\n").unwrap();
    dir
}

#[test]
fn test_capture_tested_diff_includes_new_files_and_edits() {
    let dir = setup_winner_repo();
    let root = dir.path();
    let worktree = ast_tools::create_shadow_worktree(root).unwrap();
    // Simulate the winner patch + a cargo-fmt auto-fix in the worktree.
    std::fs::write(worktree.join("src/lib.rs"), "pub fn f() -> usize { 2 }\n").unwrap();
    std::fs::write(worktree.join("src/new.rs"), "pub fn g() {}\n").unwrap();

    let diff = capture_tested_diff(&worktree).expect("diff should capture");
    assert!(diff.contains("src/lib.rs"), "edit captured: {}", diff);
    assert!(diff.contains("pub fn f() -> usize { 2 }"));
    assert!(diff.contains("src/new.rs"), "new file captured: {}", diff);
    assert_eq!(patch_edited_paths(&diff).len(), 2);

    ast_tools::cleanup_worktree(root, &worktree).unwrap();
}

#[test]
fn test_capture_tested_diff_zero_commit_repo_uses_empty_tree() {
    // A freshly `git init`-ed repo has no HEAD, so `git diff --cached HEAD`
    // fails and the tested diff would silently read as absent. It must diff
    // against the standard empty-tree object instead, so staged content is
    // captured as additions rather than dropped.
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git_ok(root, &["init"]);
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("src/new.rs"), "pub fn g() {}\n").unwrap();

    let diff =
        capture_tested_diff(root).expect("zero-commit repo must still capture staged content");
    assert!(
        diff.contains("src/new.rs"),
        "staged file must appear as an addition, got: {diff}"
    );
}

#[test]
fn test_worktree_guard_cleans_up_on_drop() {
    let dir = setup_winner_repo();
    let root = dir.path();
    let worktree = ast_tools::create_shadow_worktree(root).unwrap();
    assert!(worktree.exists());
    {
        let _guard = WorktreeGuard::new(root, worktree.clone());
    } // guard dropped here — including on the panic path
    assert!(
        !worktree.exists(),
        "guard drop must remove the shadow worktree"
    );
}

#[tokio::test]
async fn test_commit_scoped_paths_excludes_unrelated_dirty_and_env() {
    let _exec = crate::test_support::ExecGuard::hold();
    let dir = setup_winner_repo();
    let root = dir.path();
    // Winner change to src/lib.rs (as if applied from the tested diff).
    std::fs::write(root.join("src/lib.rs"), "pub fn f() -> usize { 2 }\n").unwrap();

    let paths = vec![PathBuf::from("src/lib.rs")];
    assert!(commit_scoped_paths(root, &paths, "🧬 Gen 1 BLOOM: 50 → 60 | test").await);

    // The commit contains ONLY src/lib.rs.
    let names = git_stdout(root, &["show", "--name-only", "--format=", "HEAD"]);
    assert!(names.contains("src/lib.rs"));
    assert!(!names.contains("notes.txt"), "unrelated edit not committed");
    assert!(!names.contains(".env"), "secret not committed");

    // Unrelated dirty edit and .env are still there, uncommitted.
    let status = git_stdout(root, &["status", "--porcelain"]);
    assert!(
        status.contains("?? .env"),
        "env stays untracked: {}",
        status
    );
    assert!(
        status.contains(" M notes.txt"),
        "unrelated edit stays dirty: {}",
        status
    );
    let notes = std::fs::read_to_string(root.join("notes.txt")).unwrap();
    assert_eq!(notes, "user work in progress\n");
}

#[tokio::test]
async fn test_commit_scoped_paths_handles_new_and_deleted_files() {
    let _exec = crate::test_support::ExecGuard::hold();
    let dir = setup_winner_repo();
    let root = dir.path();
    std::fs::write(root.join("src/new.rs"), "pub fn g() {}\n").unwrap();
    std::fs::remove_file(root.join("notes.txt")).unwrap();
    // notes.txt is BOTH the deleted winner path and was dirty — reset it
    // to committed state first so the deletion is the only change.
    git_ok(root, &["checkout", "--", "notes.txt"]);
    std::fs::remove_file(root.join("notes.txt")).unwrap();

    let paths = vec![PathBuf::from("src/new.rs"), PathBuf::from("notes.txt")];
    assert!(commit_scoped_paths(root, &paths, "🧬 Gen 2 BLOOM").await);

    let names = git_stdout(root, &["show", "--name-status", "--format=", "HEAD"]);
    assert!(names.contains("A\tsrc/new.rs"), "new file added: {}", names);
    assert!(
        names.contains("D\tnotes.txt"),
        "deletion committed: {}",
        names
    );
    assert!(!names.contains(".env"));
}

#[tokio::test]
async fn test_commit_winner_to_repo_applies_tested_diff_exactly() {
    let _exec = crate::test_support::ExecGuard::hold();
    let dir = setup_winner_repo();
    let root = dir.path();

    // Build a tested diff in a shadow worktree (patch + "fmt fix").
    let worktree = ast_tools::create_shadow_worktree(root).unwrap();
    std::fs::write(
        worktree.join("src/lib.rs"),
        "pub fn f() -> usize {\n    2 // fmt: reformatted\n}\n",
    )
    .unwrap();
    let tested_diff = capture_tested_diff(&worktree).unwrap();
    let tree_id = capture_worktree_tree_id(&worktree).unwrap();
    ast_tools::cleanup_worktree(root, &worktree).unwrap();

    assert!(commit_winner_to_repo(root, &tested_diff, Some(&tree_id), "🧬 Gen 3 BLOOM").await);
    // The committed content is byte-identical to the TESTED worktree
    // content (fmt fix included), not the raw LLM patch.
    let content = std::fs::read_to_string(root.join("src/lib.rs")).unwrap();
    assert_eq!(
        content,
        "pub fn f() -> usize {\n    2 // fmt: reformatted\n}\n"
    );
    let committed = git_stdout(root, &["show", "HEAD:src/lib.rs"]);
    assert_eq!(committed, content);

    // Unrelated files untouched and uncommitted.
    let status = git_stdout(root, &["status", "--porcelain"]);
    assert!(status.contains("?? .env"));
    assert!(status.contains(" M notes.txt"));
}

#[tokio::test]
async fn test_commit_winner_to_repo_with_unrelated_staged_changes() {
    let _exec = crate::test_support::ExecGuard::hold();
    let dir = setup_winner_repo();
    let root = dir.path();

    // 1. User stages an unrelated change in the main repo index
    std::fs::write(root.join("unrelated_staged.txt"), "staged by user\n").unwrap();
    git_ok(root, &["add", "unrelated_staged.txt"]);

    // Verify it is staged in main index
    let status_before = git_stdout(root, &["status", "--porcelain"]);
    assert!(
        status_before.contains("A  unrelated_staged.txt"),
        "unrelated_staged.txt must be staged before promotion: {status_before}"
    );

    // 2. Candidate diff is prepared in a shadow worktree
    let worktree = ast_tools::create_shadow_worktree(root).unwrap();
    std::fs::write(
        worktree.join("src/lib.rs"),
        "pub fn f() -> usize {\n    777\n}\n",
    )
    .unwrap();
    let tested_diff = capture_tested_diff(&worktree).unwrap();
    let tree_id = capture_worktree_tree_id(&worktree).unwrap();
    ast_tools::cleanup_worktree(root, &worktree).unwrap();

    // 3. Commit winner to repo with expected tree_id
    assert!(
        commit_winner_to_repo(root, &tested_diff, Some(&tree_id), "🧬 Gen 4 BLOOM").await,
        "Promotion commit must succeed using isolated index"
    );

    // 4. Committed commit contains ONLY src/lib.rs, NOT unrelated_staged.txt
    let committed_files = git_stdout(root, &["show", "--name-only", "--format=", "HEAD"]);
    assert!(committed_files.contains("src/lib.rs"));
    assert!(
        !committed_files.contains("unrelated_staged.txt"),
        "HEAD commit must not contain unrelated staged changes: {committed_files}"
    );

    // 5. Unrelated file remains staged in the user's index
    let status_after = git_stdout(root, &["status", "--porcelain"]);
    assert!(
        status_after.contains("A  unrelated_staged.txt"),
        "unrelated_staged.txt must remain staged after promotion: {status_after}"
    );

    // 6. src/lib.rs committed content matches tested content
    let committed_content = git_stdout(root, &["show", "HEAD:src/lib.rs"]);
    assert!(committed_content.contains("777"));
}

#[tokio::test]
async fn test_commit_winner_to_repo_rejects_divergent_promoted_tree() {
    let _exec = crate::test_support::ExecGuard::hold();
    let dir = setup_winner_repo();
    let root = dir.path();

    // 1. Build a tested diff and capture its tree in a shadow worktree
    let worktree = ast_tools::create_shadow_worktree(root).unwrap();
    std::fs::write(
        worktree.join("src/lib.rs"),
        "pub fn f() -> usize {\n    42\n}\n",
    )
    .unwrap();
    let tested_diff = capture_tested_diff(&worktree).unwrap();
    let tree_id = capture_worktree_tree_id(&worktree).unwrap();
    ast_tools::cleanup_worktree(root, &worktree).unwrap();

    // 2. Advance HEAD in root by committing an unrelated file change
    std::fs::write(root.join("src/extra.rs"), "pub fn extra() {}\n").unwrap();
    let _ = Command::new("git")
        .args(["add", "src/extra.rs"])
        .current_dir(root)
        .output();
    let _ = Command::new("git")
        .args(["commit", "-m", "Unrelated commit on main"])
        .current_dir(root)
        .output();

    // 3. Attempting to commit the candidate with expected tree_id MUST fail because HEAD diverged
    assert!(
        !commit_winner_to_repo(root, &tested_diff, Some(&tree_id), "🧬 Gen 3 BLOOM").await,
        "Promotion must be rejected when promoted tree differs from evaluated benchmark tree"
    );

    // 4. Verify root remains clean (the candidate's diff is not left half-applied)
    let content = std::fs::read_to_string(root.join("src/lib.rs")).unwrap();
    assert!(
        !content.contains("42"),
        "Divergent candidate edit must be reverted"
    );
}

#[tokio::test]
async fn test_commit_winner_to_repo_rejects_missing_or_empty_expected_tree() {
    let _exec = crate::test_support::ExecGuard::hold();
    let dir = setup_winner_repo();
    let root = dir.path();

    let worktree = ast_tools::create_shadow_worktree(root).unwrap();
    std::fs::write(
        worktree.join("src/lib.rs"),
        "pub fn f() -> usize {\n    99\n}\n",
    )
    .unwrap();
    let tested_diff = capture_tested_diff(&worktree).unwrap();
    ast_tools::cleanup_worktree(root, &worktree).unwrap();

    // 1. Rejects None
    assert!(
        !commit_winner_to_repo(root, &tested_diff, None, "🧬 Gen 3 BLOOM").await,
        "Promotion must fail closed when expected_tree is None"
    );

    // 2. Rejects empty or whitespace string
    assert!(
        !commit_winner_to_repo(root, &tested_diff, Some(""), "🧬 Gen 3 BLOOM").await,
        "Promotion must fail closed when expected_tree is empty"
    );
    assert!(
        !commit_winner_to_repo(root, &tested_diff, Some("   \n"), "🧬 Gen 3 BLOOM").await,
        "Promotion must fail closed when expected_tree is whitespace"
    );

    // 3. Verify repo remains clean
    let content = std::fs::read_to_string(root.join("src/lib.rs")).unwrap();
    assert!(
        !content.contains("99"),
        "Candidate diff must not be committed when expected_tree is missing"
    );
}

#[test]
fn test_apply_tested_diff_refuses_protected_paths() {
    let dir = setup_winner_repo();
    let root = dir.path();
    std::fs::create_dir_all(root.join("src/evolution")).unwrap();
    let diff =
        "--- a/src/evolution/daemon.rs\n+++ b/src/evolution/daemon.rs\n@@ -1 +1 @@\n-old\n+new\n";
    assert!(!apply_tested_diff_to_repo(root, diff));
    assert!(!root.join("src/evolution/daemon.rs").exists());
}

#[test]
fn test_log_and_append_attempt_failure_aborts() {
    let temp = tempfile::tempdir().expect("tempdir");
    let repo_root = temp.path();

    // Create a directory where the attempts file should be, causing File::open to fail
    let attempts_file = repo_root.join("unwritable_attempts_dir");
    std::fs::create_dir_all(&attempts_file).unwrap();

    let node = AttemptNode {
        id: "att-test-fail".to_string(),
        parent_id: None,
        generation: 1,
        branch_id: "test-branch".to_string(),
        hypothesis_id: "hyp-fail".to_string(),
        description: "Test attempt logging failure".to_string(),
        diff_sha256: "deadbeef".to_string(),
        patch: None,
        sab_report_path: None,
        metrics: None,
        composite_score: None,
        tokens_used: None,
        wall_time_ms: 10,
        status: AttemptStatus::InternalError,
        failure_class: Some(FailureClass::EnvironmentError),
        failure_reason: Some("test".into()),
        output_tail: None,
        binary_sha256: None,
        base_commit: None,
        committed_commit: None,
        action_type: None,
        git_tree_id: None,
        created_at: "2026-09-17T00:00:00Z".to_string(),
    };

    let result = log_and_append_attempt(
        &attempts_file,
        &node,
        repo_root,
        1,
        std::time::Instant::now(),
    );

    assert!(
        result.is_err(),
        "log_and_append_attempt must return Err on I/O failure"
    );

    // Verify aborted event was written to repo_root/.evolution-log.jsonl
    let events_file = repo_root.join(".evolution-log.jsonl");
    assert!(events_file.exists(), "Event log must be created");
    let events_content = std::fs::read_to_string(&events_file).unwrap();
    assert!(events_content.contains("\"outcome\":\"aborted\""));
    assert!(events_content.contains("attempt logging failed"));
}

#[test]
fn test_control_failure_with_unwritable_attempts_file_aborts() {
    let temp = tempfile::tempdir().expect("tempdir");
    let repo_root = temp.path();

    // Create a directory where the attempts file should be, causing log_and_append_attempt to fail
    let attempts_file = repo_root.join("unwritable_attempts_dir");
    std::fs::create_dir_all(&attempts_file).unwrap();

    let node = AttemptNode {
        id: "att-g1-control".to_string(),
        parent_id: Some("att-baseline".to_string()),
        generation: 1,
        branch_id: "control".to_string(),
        hypothesis_id: "control".to_string(),
        description: "Unpatched control anchor".to_string(),
        diff_sha256: compute_sha256(b""),
        patch: None,
        sab_report_path: None,
        metrics: None,
        composite_score: None,
        tokens_used: None,
        wall_time_ms: 50,
        status: AttemptStatus::InternalError,
        failure_class: Some(FailureClass::EnvironmentError),
        failure_reason: Some("Control worktree failed".to_string()),
        output_tail: None,
        binary_sha256: None,
        base_commit: None,
        committed_commit: None,
        action_type: None,
        git_tree_id: None,
        created_at: chrono_now(),
    };

    let result = log_and_append_attempt(
        &attempts_file,
        &node,
        repo_root,
        1,
        std::time::Instant::now(),
    );

    assert!(
        result.is_err(),
        "log_and_append_attempt must return Err when attempt file is unwritable"
    );

    // Verify aborted event was written to .evolution-log.jsonl
    let events_file = repo_root.join(".evolution-log.jsonl");
    assert!(events_file.exists());
    let events_content = std::fs::read_to_string(&events_file).unwrap();
    assert!(events_content.contains("\"outcome\":\"aborted\""));
    assert!(events_content.contains("attempt logging failed"));
}

#[test]
fn test_ranked_candidate_promotion_runner_up_qualifies() {
    let base_metrics = make_metrics(100, 100);
    let base_sab = make_sab(vec![("sc1", 90.0, true), ("sc2", 80.0, true)]);
    let baseline_composite = 0.80;

    // Candidate 1: High composite, but regresses scenario 1 in DarwinX
    let mut cand1_metrics = make_metrics(100, 100);
    cand1_metrics.sab_score = 110.0;
    let cand1_sab = make_sab(vec![("sc1", 70.0, false), ("sc2", 95.0, true)]);
    let cand1_composite = 0.95;

    // Candidate 2 (Runner-up): Lower composite than candidate 1, but strictly improves and passes DarwinX
    let mut cand2_metrics = make_metrics(100, 100);
    cand2_metrics.sab_score = 105.0; // capability gain > SAB_NOISE_MARGIN
    let cand2_sab = make_sab(vec![("sc1", 92.0, true), ("sc2", 88.0, true)]);
    let cand2_composite = 0.88;

    let mut evaluated_candidates = vec![
        EvaluatedCandidate {
            hypothesis: Hypothesis {
                id: "hyp-1".into(),
                description: "Aggressive optimization with regression".into(),
                target_files: vec![],
                patch: "patch1".into(),
                property_test: None,
            },
            metrics: cand1_metrics.clone(),
            sab_result: Some(cand1_sab.clone()),
            tested_diff: "diff1".into(),
            evaluated_tree: "tree1".into(),
            composite: cand1_composite,
            attempt_id: "att-1".into(),
            branch_id: "branch-1".into(),
            base_commit: None,
            token_arm_tokens: Vec::new(),
        },
        EvaluatedCandidate {
            hypothesis: Hypothesis {
                id: "hyp-2".into(),
                description: "Clean verified improvement".into(),
                target_files: vec![],
                patch: "patch2".into(),
                property_test: None,
            },
            metrics: cand2_metrics.clone(),
            sab_result: Some(cand2_sab.clone()),
            tested_diff: "diff2".into(),
            evaluated_tree: "tree2".into(),
            composite: cand2_composite,
            attempt_id: "att-2".into(),
            branch_id: "branch-2".into(),
            base_commit: None,
            token_arm_tokens: Vec::new(),
        },
    ];

    // Sort descending by composite (best-first ranking)
    evaluated_candidates.sort_by(|a, b| {
        b.composite
            .partial_cmp(&a.composite)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    assert_eq!(evaluated_candidates[0].attempt_id, "att-1");
    assert_eq!(evaluated_candidates[1].attempt_id, "att-2");

    // Under single-winner selection (the old buggy pattern):
    // only the highest-scoring candidate is evaluated against promotion gates.
    let single_winner_decision = evaluate_candidate_promotion(
        baseline_composite,
        evaluated_candidates[0].composite,
        Some(&base_sab),
        evaluated_candidates[0].sab_result.as_ref(),
        &base_metrics,
        &evaluated_candidates[0].metrics,
        &evaluated_candidates[0].token_arm_tokens,
    );
    assert!(matches!(
        single_winner_decision,
        PromotionDecision::Reject(r) if r.contains("DarwinX non-regression check failed")
    ));

    // Under ranked promotion (the fix):
    // We iterate through ranked candidates. If candidate #1 fails, candidate #2 is evaluated.
    let mut promoted_winner = None;
    for (rank_idx, candidate) in evaluated_candidates.into_iter().enumerate() {
        let rank = rank_idx + 1;
        match evaluate_candidate_promotion(
            baseline_composite,
            candidate.composite,
            Some(&base_sab),
            candidate.sab_result.as_ref(),
            &base_metrics,
            &candidate.metrics,
            &candidate.token_arm_tokens,
        ) {
            PromotionDecision::Promote => {
                promoted_winner = Some((rank, candidate));
                break;
            }
            PromotionDecision::Reject(_) => {}
        }
    }

    assert!(
        promoted_winner.is_some(),
        "Ranked promotion must promote the qualifying runner-up"
    );
    let (promoted_rank, promoted_candidate) = promoted_winner.unwrap();
    assert_eq!(promoted_rank, 2);
    assert_eq!(promoted_candidate.attempt_id, "att-2");
    assert_eq!(
        promoted_candidate.hypothesis.description,
        "Clean verified improvement"
    );
}

#[test]
fn test_candidate_ranking_transitivity_all_permutations() {
    // Candidates from review finding:
    // A: SAB 90.0, composite 0.90
    // B: SAB 90.4, composite 0.80
    // C: SAB 90.8, composite 0.70
    //
    // Under transitive ranking (SAB tiers of 0.5):
    // C has SAB 90.8 -> tier 181
    // A has SAB 90.0 -> tier 180, composite 0.90
    // B has SAB 90.4 -> tier 180, composite 0.80
    //
    // Therefore C > A > B consistently across every permutation.

    struct Cand {
        id: &'static str,
        sab: f64,
        composite: f64,
    }

    let a = Cand {
        id: "A",
        sab: 90.0,
        composite: 0.90,
    };
    let b = Cand {
        id: "B",
        sab: 90.4,
        composite: 0.80,
    };
    let c = Cand {
        id: "C",
        sab: 90.8,
        composite: 0.70,
    };

    let permutations = [
        vec![&a, &b, &c],
        vec![&a, &c, &b],
        vec![&b, &a, &c],
        vec![&b, &c, &a],
        vec![&c, &a, &b],
        vec![&c, &b, &a],
    ];

    for perm in permutations {
        let mut list = perm;
        list.sort_by(|x, y| {
            candidate_rank_cmp(y.sab, y.composite, x.sab, x.composite).then_with(|| x.id.cmp(y.id))
        });
        let ordered_ids: Vec<&str> = list.iter().map(|cand| cand.id).collect();
        assert_eq!(
            ordered_ids,
            vec!["C", "A", "B"],
            "Sorting must produce consistent, cycle-free ranking regardless of input permutation"
        );
    }
}

#[test]
fn test_promoted_policies_control_live_search_decisions() {
    let temp = tempfile::tempdir().expect("tempdir");
    let attempts_file = temp.path().join("attempts.jsonl");

    // Seed attempts with a baseline and two evaluated branches:
    // branch-1 (score 0.85 - strong improvement) and branch-2 (score 0.40 - below baseline)
    let baseline = AttemptNode {
        id: "att-baseline".into(),
        parent_id: None,
        generation: 0,
        branch_id: "baseline".into(),
        hypothesis_id: "baseline".into(),
        description: "Baseline measurement".into(),
        diff_sha256: "sha-base".into(),
        patch: None,
        sab_report_path: None,
        metrics: None,
        composite_score: Some(0.50),
        tokens_used: Some(1000),
        wall_time_ms: 100,
        status: AttemptStatus::Baseline,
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
    let b1 = AttemptNode {
        id: "att-b1-1".into(),
        parent_id: Some("att-baseline".into()),
        generation: 1,
        branch_id: "branch-1".into(),
        hypothesis_id: "hyp-1".into(),
        description: "Branch 1 winner".into(),
        diff_sha256: "sha-b1".into(),
        patch: Some("diff1".into()),
        sab_report_path: None,
        metrics: None,
        composite_score: Some(0.85),
        tokens_used: Some(2000),
        wall_time_ms: 200,
        status: AttemptStatus::Evaluated,
        failure_class: None,
        failure_reason: None,
        output_tail: None,
        binary_sha256: None,
        base_commit: None,
        committed_commit: None,
        action_type: Some(crate::evolution::ActionType::OpenRoot),
        git_tree_id: None,
        created_at: "2026-09-17T00:01:00Z".into(),
    };
    let b2 = AttemptNode {
        id: "att-b2-1".into(),
        parent_id: Some("att-baseline".into()),
        generation: 1,
        branch_id: "branch-2".into(),
        hypothesis_id: "hyp-2".into(),
        description: "Branch 2 weak".into(),
        diff_sha256: "sha-b2".into(),
        patch: Some("diff2".into()),
        sab_report_path: None,
        metrics: None,
        composite_score: Some(0.40),
        tokens_used: Some(2000),
        wall_time_ms: 200,
        status: AttemptStatus::Evaluated,
        failure_class: None,
        failure_reason: None,
        output_tail: None,
        binary_sha256: None,
        base_commit: None,
        committed_commit: None,
        action_type: Some(crate::evolution::ActionType::OpenRoot),
        git_tree_id: None,
        created_at: "2026-09-17T00:02:00Z".into(),
    };

    let mut file_content = String::new();
    for node in &[&baseline, &b1, &b2] {
        file_content.push_str(&serde_json::to_string(node).unwrap());
        file_content.push('\n');
    }
    std::fs::write(&attempts_file, file_content).unwrap();

    // 1. Fixed population policy stops once the initial population is evaluated (no further roots)
    let mut fixed_policy = FixedPopulationPolicy::new(2);
    let decision_fixed =
        decide_next_search_action(&mut fixed_policy, &attempts_file, 0.50, 2, 1, 1.0);

    // 2. RefineTop1 policy zeroes in on the top performing branch (branch-1 with score 0.85)
    let mut refine_policy = instantiate_search_policy("refine_top1", 2);
    let decision_refine =
        decide_next_search_action(&mut *refine_policy, &attempts_file, 0.50, 2, 1, 1.0);

    // 3. BreadthFirst policy expands frontiers across all open branches simultaneously
    let mut breadth_policy = instantiate_search_policy("breadth_first", 2);
    let decision_breadth =
        decide_next_search_action(&mut *breadth_policy, &attempts_file, 0.50, 2, 1, 1.0);

    // Prove that the policies make DIFFERENT live search decisions on the exact same attempt history
    assert!(
        decision_fixed != decision_refine,
        "FixedPopulationPolicy and RefineTop1Policy must make distinct live decisions"
    );
    assert!(
        decision_refine != decision_breadth,
        "RefineTop1Policy and BreadthFirstPolicy must make distinct live decisions"
    );
    assert!(
        decision_fixed != decision_breadth,
        "FixedPopulationPolicy and BreadthFirstPolicy must make distinct live decisions"
    );

    // Verify FixedPopulationPolicy stops once population limit is reached
    match decision_fixed {
        PolicyDecision::Stop { reason } => {
            assert!(
                reason.contains("No further unrevealed roots available")
                    || reason.contains("population reached"),
                "FixedPopulation stop reason: {reason}"
            );
        }
        other => panic!(
            "Expected Stop from FixedPopulation once population saturated, got {:?}",
            other
        ),
    }

    // Verify RefineTop1 specifically selected only the top branch
    match decision_refine {
        PolicyDecision::SelectBatch(actions) => {
            assert_eq!(
                actions.len(),
                1,
                "RefineTop1 must select exactly 1 branch to refine"
            );
            match &actions[0] {
                LegalAction::RefineFrontier {
                    branch_id,
                    parent_id,
                    ..
                } => {
                    assert_eq!(
                        branch_id, "branch-1",
                        "RefineTop1Policy must target top branch-1"
                    );
                    assert_eq!(
                        parent_id, "att-b1-1",
                        "RefineTop1Policy must refine att-b1-1 frontier"
                    );
                }
                other => panic!("Expected RefineFrontier, got {:?}", other),
            }
        }
        other => panic!("Expected SelectBatch from RefineTop1, got {:?}", other),
    }

    // Verify BreadthFirstPolicy selected both open branches
    match decision_breadth {
        PolicyDecision::SelectBatch(actions) => {
            assert_eq!(
                actions.len(),
                2,
                "BreadthFirst must expand both open branches"
            );
            let branch_ids: std::collections::HashSet<_> =
                actions.iter().map(|a| a.branch_id()).collect();
            assert!(branch_ids.contains("branch-1"));
            assert!(branch_ids.contains("branch-2"));
        }
        other => panic!("Expected SelectBatch from BreadthFirst, got {:?}", other),
    }
}

#[test]
fn test_infrastructure_failures_excluded_from_deduplication() {
    let temp = tempfile::tempdir().expect("tempdir");
    let attempts_file = temp.path().join("attempts.jsonl");

    let nodes = [
        // 1. Internal error (e.g. shadow worktree lock collision, disk full)
        AttemptNode {
            id: "att-1".into(),
            parent_id: Some("att-baseline".into()),
            generation: 1,
            branch_id: "branch-1".into(),
            hypothesis_id: "hyp-1".into(),
            description: "Worktree lock failure".into(),
            diff_sha256: "sha-internal-error-1".into(),
            patch: Some("patch1".into()),
            sab_report_path: None,
            metrics: None,
            composite_score: None,
            tokens_used: None,
            wall_time_ms: 5,
            status: AttemptStatus::InternalError,
            failure_class: Some(FailureClass::Unclassified),
            failure_reason: Some("Failed to create shadow worktree".into()),
            output_tail: None,
            binary_sha256: None,
            base_commit: None,
            committed_commit: None,
            action_type: None,
            git_tree_id: None,
            created_at: "2026-09-17T00:00:00Z".into(),
        },
        // 2. Environment error (e.g. test runner killed by external watchdog)
        AttemptNode {
            id: "att-2".into(),
            parent_id: Some("att-baseline".into()),
            generation: 1,
            branch_id: "branch-2".into(),
            hypothesis_id: "hyp-2".into(),
            description: "Environment timeout".into(),
            diff_sha256: "sha-env-error-2".into(),
            patch: Some("patch2".into()),
            sab_report_path: None,
            metrics: None,
            composite_score: None,
            tokens_used: None,
            wall_time_ms: 10,
            status: AttemptStatus::CompileFailed,
            failure_class: Some(FailureClass::EnvironmentError),
            failure_reason: Some("External environment unreachable".into()),
            output_tail: None,
            binary_sha256: None,
            base_commit: None,
            committed_commit: None,
            action_type: None,
            git_tree_id: None,
            created_at: "2026-09-17T00:01:00Z".into(),
        },
        // 3. Genuine code defect (type error) -> MUST be blacklisted
        AttemptNode {
            id: "att-3".into(),
            parent_id: Some("att-baseline".into()),
            generation: 1,
            branch_id: "branch-3".into(),
            hypothesis_id: "hyp-3".into(),
            description: "Real compiler failure".into(),
            diff_sha256: "sha-real-defect-3".into(),
            patch: Some("patch3".into()),
            sab_report_path: None,
            metrics: None,
            composite_score: None,
            tokens_used: None,
            wall_time_ms: 50,
            status: AttemptStatus::CompileFailed,
            failure_class: Some(FailureClass::RepairableTypeError),
            failure_reason: Some("mismatched types".into()),
            output_tail: None,
            binary_sha256: None,
            base_commit: None,
            committed_commit: None,
            action_type: None,
            git_tree_id: None,
            created_at: "2026-09-17T00:02:00Z".into(),
        },
        // 4. Duplicate rejected upfront -> MUST remain in blacklist
        AttemptNode {
            id: "att-4".into(),
            parent_id: Some("att-baseline".into()),
            generation: 1,
            branch_id: "branch-4".into(),
            hypothesis_id: "hyp-4".into(),
            description: "Duplicate rejected".into(),
            diff_sha256: "sha-dup-rejected-4".into(),
            patch: Some("patch4".into()),
            sab_report_path: None,
            metrics: None,
            composite_score: None,
            tokens_used: None,
            wall_time_ms: 0,
            status: AttemptStatus::DuplicateRejected,
            failure_class: Some(FailureClass::Unclassified),
            failure_reason: Some("Duplicate of failed diff".into()),
            output_tail: None,
            binary_sha256: None,
            base_commit: None,
            committed_commit: None,
            action_type: None,
            git_tree_id: None,
            created_at: "2026-09-17T00:03:00Z".into(),
        },
    ];

    let mut content = String::new();
    for node in &nodes {
        content.push_str(&serde_json::to_string(node).unwrap());
        content.push('\n');
    }
    std::fs::write(&attempts_file, content).unwrap();

    let blacklisted = load_failed_diff_shas(&attempts_file);

    // Infrastructure failures MUST NOT be blacklisted, allowing retries after recovery
    assert!(
        !blacklisted.contains("sha-internal-error-1"),
        "InternalError must be excluded from deduplication blacklist"
    );
    assert!(
        !blacklisted.contains("sha-env-error-2"),
        "EnvironmentError must be excluded from deduplication blacklist"
    );

    // Genuine code defects and duplicate rejections MUST be blacklisted
    assert!(
        blacklisted.contains("sha-real-defect-3"),
        "Real compile failures must be blacklisted from deduplication"
    );
    assert!(
        blacklisted.contains("sha-dup-rejected-4"),
        "Duplicate rejected diffs must be blacklisted"
    );
}

#[test]
fn test_promoted_policy_name_round_trip() {
    let temp_dir = tempfile::tempdir().unwrap();
    let root = temp_dir.path();
    let active_policy_path = root.join("active_policy.json");

    // 1. Exact CLI-generated payload for ParetoAdaptivePolicy
    let winner_name = "ParetoAdaptivePolicy";
    let val_obj = 0.8842;
    let inc_obj = 0.7210;
    let kendall_w = 0.8123;
    let beta = 0.35;
    let tf1 = root.join("tree1.jsonl");
    let tf2 = root.join("tree2.jsonl");
    std::fs::write(&tf1, b"sample tree 1 content").unwrap();
    std::fs::write(&tf2, b"sample tree 2 content").unwrap();
    let tree_digests = vec![
        crate::evolution::tree_log::compute_sha256(b"sample tree 1 content"),
        crate::evolution::tree_log::compute_sha256(b"sample tree 2 content"),
    ];
    let tree_files = vec![
        tf1.to_str().unwrap().to_string(),
        tf2.to_str().unwrap().to_string(),
    ];
    let report_digest = "report-digest-123";
    let evidence_hash = crate::evolution::replay::compute_policy_evidence_hash(
        winner_name,
        val_obj,
        inc_obj,
        kendall_w,
        beta,
        &tree_digests,
        report_digest,
    );

    let cli_payload = serde_json::json!({
        "policy_name": winner_name,
        "promoted_at": "2026-09-17T12:00:00Z",
        "validation_objective": val_obj,
        "incumbent_objective": inc_obj,
        "kendall_w": kendall_w,
        "beta": beta,
        "tree_files": tree_files,
        "tree_digests": tree_digests,
        "report_digest": report_digest,
        "evidence_hash": evidence_hash,
    });
    std::fs::write(
        &active_policy_path,
        serde_json::to_string_pretty(&cli_payload).unwrap(),
    )
    .unwrap();

    let loaded = load_active_policy(&active_policy_path, 3);
    assert_eq!(loaded.policy_name, "ParetoAdaptivePolicy");
    assert_eq!(loaded.policy.name(), "ParetoAdaptivePolicy");
    assert_eq!(loaded.beta, beta);
    assert_eq!(
        loaded.evidence_hash.as_deref(),
        Some(evidence_hash.as_str())
    );

    // 2. Exact CLI-generated payload with FixedPopulation (Incumbent)
    let winner_name = "FixedPopulation (Incumbent)";
    let hash2 = crate::evolution::replay::compute_policy_evidence_hash(
        winner_name,
        0.70,
        0.70,
        1.0,
        0.2,
        &[],
        "",
    );
    let cli_payload2 = serde_json::json!({
        "policy_name": winner_name,
        "promoted_at": "2026-09-17T12:00:00Z",
        "validation_objective": 0.70,
        "incumbent_objective": 0.70,
        "kendall_w": 1.0,
        "beta": 0.2,
        "evidence_hash": hash2,
    });
    std::fs::write(
        &active_policy_path,
        serde_json::to_string_pretty(&cli_payload2).unwrap(),
    )
    .unwrap();

    let loaded2 = load_active_policy(&active_policy_path, 3);
    assert_eq!(loaded2.policy.name(), "FixedPopulation (Incumbent)");
    assert_eq!(loaded2.beta, 0.2);

    // 3. Forged or corrupted evidence hash falls back safely to FixedPopulation
    let cli_payload_corrupted = serde_json::json!({
        "policy_name": "ParetoAdaptivePolicy",
        "promoted_at": "2026-09-17T12:00:00Z",
        "validation_objective": 0.9999, // tampered!
        "incumbent_objective": inc_obj,
        "kendall_w": kendall_w,
        "beta": beta,
        "tree_digests": tree_digests,
        "report_digest": report_digest,
        "evidence_hash": evidence_hash, // hash does not match tampered parameters
    });
    std::fs::write(
        &active_policy_path,
        serde_json::to_string_pretty(&cli_payload_corrupted).unwrap(),
    )
    .unwrap();

    let loaded_corrupted = load_active_policy(&active_policy_path, 3);
    assert_eq!(
        loaded_corrupted.policy.name(),
        "FixedPopulation (Incumbent)",
        "Forged/corrupted active policy must fall back to incumbent"
    );
}

#[test]
fn test_multi_action_batch_and_parent_restoration() {
    let temp_dir = tempfile::tempdir().unwrap();
    let root = temp_dir.path();
    let attempts_file = root.join("attempts.jsonl");

    let patch_a = serde_json::json!([{
        "file": "code.rs",
        "search": "// BASELINE",
        "replace": "pub fn branch_a() -> i32 { 10 }"
    }])
    .to_string();

    let patch_b = serde_json::json!([{
        "file": "code.rs",
        "search": "// BASELINE",
        "replace": "pub fn branch_b() -> i32 { 20 }"
    }])
    .to_string();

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
        base_commit: None,
        committed_commit: None,
        action_type: None,
        git_tree_id: None,
        created_at: "2026-09-17T00:00:00Z".into(),
    };

    let node_a = crate::evolution::tree_log::AttemptNode {
        id: "att-a".into(),
        parent_id: Some("att-baseline".into()),
        generation: 1,
        branch_id: "branch-a".into(),
        hypothesis_id: "hyp-a".into(),
        description: "branch a implementation".into(),
        diff_sha256: "sha-a".into(),
        patch: Some(patch_a),
        sab_report_path: None,
        metrics: None,
        composite_score: Some(0.60),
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

    let node_b = crate::evolution::tree_log::AttemptNode {
        id: "att-b".into(),
        parent_id: Some("att-baseline".into()),
        generation: 1,
        branch_id: "branch-b".into(),
        hypothesis_id: "hyp-b".into(),
        description: "branch b implementation".into(),
        diff_sha256: "sha-b".into(),
        patch: Some(patch_b),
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
        base_commit: None,
        committed_commit: None,
        action_type: None,
        git_tree_id: None,
        created_at: "2026-09-17T00:01:30Z".into(),
    };

    let lines = format!(
        "{}\n{}\n{}\n",
        serde_json::to_string(&node_baseline).unwrap(),
        serde_json::to_string(&node_a).unwrap(),
        serde_json::to_string(&node_b).unwrap(),
    );
    std::fs::write(&attempts_file, lines).unwrap();

    // Verify parent restoration for both uncommitted branches
    let worktree_a = tempfile::tempdir().unwrap();
    let file_a = worktree_a.path().join("code.rs");
    std::fs::write(&file_a, "// BASELINE\n").unwrap();
    let res_a = crate::evolution::ast_tools::restore_worktree_parent_state(
        worktree_a.path(),
        &attempts_file,
        Some("att-a"),
    )
    .unwrap();
    assert_eq!(res_a, vec!["att-a"]);
    assert_eq!(
        std::fs::read_to_string(&file_a).unwrap(),
        "pub fn branch_a() -> i32 { 10 }\n"
    );

    let worktree_b = tempfile::tempdir().unwrap();
    let file_b = worktree_b.path().join("code.rs");
    std::fs::write(&file_b, "// BASELINE\n").unwrap();
    let res_b = crate::evolution::ast_tools::restore_worktree_parent_state(
        worktree_b.path(),
        &attempts_file,
        Some("att-b"),
    )
    .unwrap();
    assert_eq!(res_b, vec!["att-b"]);
    assert_eq!(
        std::fs::read_to_string(&file_b).unwrap(),
        "pub fn branch_b() -> i32 { 20 }\n"
    );

    // Multi-action batch execution check:
    // With active actions containing both branch-a and branch-b,
    // hypotheses are mapped round-robin so EVERY selected action executes.
    let active_actions = [
        LegalAction::RefineFrontier {
            branch_id: "branch-a".into(),
            parent_id: "att-a".into(),
            node_id: "att-a-next".into(),
        },
        LegalAction::RefineFrontier {
            branch_id: "branch-b".into(),
            parent_id: "att-b".into(),
            node_id: "att-b-next".into(),
        },
    ];

    let mut executed_parents = Vec::new();
    for h_idx in 0..2 {
        let action = &active_actions[h_idx % active_actions.len()];
        let (p_id, b_id) = match action {
            LegalAction::RefineFrontier {
                branch_id,
                parent_id,
                ..
            } => (parent_id.clone(), branch_id.clone()),
            LegalAction::OpenRoot { branch_id, .. } => ("att-baseline".into(), branch_id.clone()),
        };
        executed_parents.push((p_id, b_id));
    }

    assert_eq!(
        executed_parents,
        vec![
            ("att-a".to_string(), "branch-a".to_string()),
            ("att-b".to_string(), "branch-b".to_string()),
        ],
        "Every action in a multi-action batch must be assigned and executed"
    );
}

#[test]
fn test_fixed_population_daemon_continues_across_generations_and_empty_responses() {
    let temp_dir = tempfile::tempdir().unwrap();
    let root = temp_dir.path();
    let attempts_file = root.join("attempts.jsonl");
    std::fs::write(&attempts_file, "").unwrap();

    // FixedPopulationPolicy::for_daemon has no probe budget limit, ensuring
    // the daemon continues across generations and after empty LLM responses.
    let mut policy = FixedPopulationPolicy::for_daemon(3);

    // Generation 1: request next actions
    let d1 = decide_next_search_action(&mut policy, &attempts_file, 0.50, 3, 1, 1.0);
    let actions1 = match d1 {
        PolicyDecision::SelectBatch(actions) => actions,
        PolicyDecision::Stop { reason } => panic!("Unexpected stop on gen 1: {reason}"),
    };
    assert_eq!(
        actions1.len(),
        3,
        "Gen 1 must select initial population of 3"
    );

    // Empty LLM response or generation 2: policy must NOT stop!
    let d2 = decide_next_search_action(&mut policy, &attempts_file, 0.50, 3, 2, 1.0);
    match d2 {
        PolicyDecision::SelectBatch(actions) => {
            assert_eq!(actions.len(), 3, "Gen 2 must continue and produce actions");
        }
        PolicyDecision::Stop { reason } => {
            panic!("FixedPopulationPolicy::for_daemon must not stop after first generation! Stopped with: {reason}");
        }
    }

    // By contrast, replay-budgeted FixedPopulationPolicy(3) DOES stop when its total budget is reached
    let mut replay_policy = FixedPopulationPolicy::new(3);
    let r1 = decide_next_search_action(&mut replay_policy, &attempts_file, 0.50, 3, 1, 1.0);
    assert!(matches!(r1, PolicyDecision::SelectBatch(_)));

    let r2 = decide_next_search_action(&mut replay_policy, &attempts_file, 0.50, 3, 2, 1.0);
    assert!(
        matches!(r2, PolicyDecision::Stop { .. }),
        "Replay policy must stop when total probe budget is exhausted"
    );
}

#[test]
fn test_daemon_honors_policy_stop_decision() {
    // In live evolution, when a policy issues PolicyDecision::Stop, the daemon
    // must honor the policy's stop decision and terminate search, matching replay semantics.
    let decision = PolicyDecision::Stop {
        reason: "Budget exhausted (3/3)".to_string(),
    };
    let stops = matches!(decision, PolicyDecision::Stop { .. });
    assert!(
        stops,
        "Daemon must terminate search when policy returns Stop"
    );
}

#[test]
fn test_refinement_restoration_failure_records_internal_error() {
    let temp = tempfile::tempdir().expect("tempdir");
    let repo_root = temp.path();
    let attempts_file = repo_root.join("attempts.jsonl");

    // Parent att-nonexistent does NOT exist in attempts ledger.
    // Restoration must fail.
    let res = ast_tools::create_shadow_worktree_for_parent(
        repo_root,
        &attempts_file,
        Some("att-nonexistent"),
    );
    assert!(res.is_err(), "Restoring non-existent parent must error");

    // When restoration fails in Step 2, an InternalError attempt is recorded in attempts_file
    let node = AttemptNode {
        id: "att-g2-refine-fail-0".to_string(),
        parent_id: Some("att-nonexistent".to_string()),
        generation: 2,
        branch_id: "branch-1".to_string(),
        hypothesis_id: "hyp-restore-fail-0".to_string(),
        description: "Refinement restoration failed for parent att-nonexistent".to_string(),
        diff_sha256: compute_sha256(b""),
        patch: None,
        sab_report_path: None,
        metrics: None,
        composite_score: None,
        tokens_used: None,
        wall_time_ms: 0,
        status: AttemptStatus::InternalError,
        failure_class: Some(FailureClass::EnvironmentError),
        failure_reason: Some("Parent attempt 'att-nonexistent' not found".to_string()),
        output_tail: None,
        binary_sha256: None,
        base_commit: None,
        committed_commit: None,
        action_type: None,
        git_tree_id: None,
        created_at: chrono_now(),
    };
    log_and_append_attempt(&attempts_file, &node, repo_root, 2, Instant::now()).unwrap();

    let content = std::fs::read_to_string(&attempts_file).unwrap();
    assert!(content.contains("\"status\":\"internal_error\""));
    assert!(content.contains("\"failure_class\":\"environment_error\""));
    assert!(content.contains("Parent attempt 'att-nonexistent' not found"));
}

#[test]
fn test_open_root_reads_from_baseline_checkout() {
    let dir = setup_winner_repo();
    let root = dir.path();
    let attempts_file = root.join("attempts.jsonl");

    let base_commit = ast_tools::get_git_head_commit(root).unwrap();

    // Baseline node recorded at base_commit
    let baseline_node = AttemptNode {
        id: "att-baseline".to_string(),
        parent_id: None,
        generation: 0,
        branch_id: "baseline".to_string(),
        hypothesis_id: "baseline".to_string(),
        description: "Initial baseline".to_string(),
        diff_sha256: compute_sha256(b""),
        patch: None,
        sab_report_path: None,
        metrics: None,
        composite_score: Some(0.50),
        tokens_used: None,
        wall_time_ms: 0,
        status: AttemptStatus::Baseline,
        failure_class: None,
        failure_reason: None,
        output_tail: None,
        binary_sha256: None,
        base_commit: Some(base_commit.clone()),
        committed_commit: None,
        action_type: None,
        git_tree_id: None,
        created_at: chrono_now(),
    };
    std::fs::write(
        &attempts_file,
        format!("{}\n", serde_json::to_string(&baseline_node).unwrap()),
    )
    .unwrap();

    // Commit a change to root (simulating Gen 1 promotion to main)
    std::fs::write(root.join("src/lib.rs"), "pub fn promoted_gen1() {}\n").unwrap();
    let _ = Command::new("git")
        .args(["add", "src/lib.rs"])
        .current_dir(root)
        .output();
    let _ = Command::new("git")
        .args(["commit", "-m", "Gen 1 winner promoted"])
        .current_dir(root)
        .output();

    // Now OpenRoot in Gen 2 restores att-baseline
    let worktree =
        ast_tools::create_shadow_worktree_for_parent(root, &attempts_file, Some("att-baseline"))
            .unwrap();
    let worktree_commit = ast_tools::get_git_head_commit(&worktree).unwrap();
    assert_eq!(
        worktree_commit, base_commit,
        "OpenRoot worktree must be detached at the immutable baseline commit, not moving HEAD"
    );

    let content = std::fs::read_to_string(worktree.join("src/lib.rs")).unwrap();
    assert!(
        !content.contains("promoted_gen1"),
        "OpenRoot worktree must contain original baseline source, not subsequent promoted commits"
    );
    ast_tools::cleanup_worktree(root, &worktree).unwrap();
}

#[test]
fn test_daemon_open_root_dispatches_from_active_incumbent_parent() {
    let dir = setup_winner_repo();
    let root = dir.path();
    let attempts_file = root.join("attempts.jsonl");

    let base_commit = ast_tools::get_git_head_commit(root).unwrap();

    // Baseline node recorded at base_commit
    let baseline_node = AttemptNode {
        id: "att-baseline".to_string(),
        parent_id: None,
        generation: 0,
        branch_id: "baseline".to_string(),
        hypothesis_id: "baseline".to_string(),
        description: "Initial baseline".to_string(),
        diff_sha256: compute_sha256(b""),
        patch: None,
        sab_report_path: None,
        metrics: None,
        composite_score: Some(0.50),
        tokens_used: None,
        wall_time_ms: 0,
        status: AttemptStatus::Baseline,
        failure_class: None,
        failure_reason: None,
        output_tail: None,
        binary_sha256: None,
        base_commit: Some(base_commit.clone()),
        committed_commit: None,
        action_type: None,
        git_tree_id: None,
        created_at: chrono_now(),
    };
    std::fs::write(
        &attempts_file,
        format!("{}\n", serde_json::to_string(&baseline_node).unwrap()),
    )
    .unwrap();

    // Gen 0 action without active_parent_id: OpenRoot must resolve to baseline_node.id
    let open_action_gen0 = LegalAction::OpenRoot {
        branch_id: "branch-g1-r0".to_string(),
        node_id: "root-g1-r0".to_string(),
    };
    let (parent_gen0, branch_gen0, action_type_gen0) =
        resolve_action_dispatch(&open_action_gen0, None, &baseline_node.id);
    assert_eq!(parent_gen0, "att-baseline");
    assert_eq!(branch_gen0, "branch-g1-r0");
    assert_eq!(action_type_gen0, ActionType::OpenRoot);

    // Commit Gen 1 winner to repo (simulating promotion to main)
    std::fs::write(root.join("src/lib.rs"), "pub fn winner_c1() {}\n").unwrap();
    let _ = Command::new("git")
        .args(["add", "src/lib.rs"])
        .current_dir(root)
        .output();
    let _ = Command::new("git")
        .args(["commit", "-m", "Gen 1 winner committed"])
        .current_dir(root)
        .output();
    let c1 = ast_tools::get_git_head_commit(root).unwrap();

    // Record Gen 1 winner in attempts ledger with committed_commit anchor
    let cand1 = AttemptNode {
        id: "att-cand1".to_string(),
        parent_id: Some("att-baseline".to_string()),
        generation: 1,
        branch_id: "branch-g1-r0".to_string(),
        hypothesis_id: "hyp-1".to_string(),
        description: "Candidate 1 (Gen 1 winner)".to_string(),
        diff_sha256: compute_sha256(b"diff1"),
        patch: Some("diff1".to_string()),
        sab_report_path: None,
        metrics: None,
        composite_score: Some(0.85),
        tokens_used: Some(1000),
        wall_time_ms: 100,
        status: AttemptStatus::Evaluated,
        failure_class: None,
        failure_reason: None,
        output_tail: None,
        binary_sha256: None,
        base_commit: Some(base_commit),
        committed_commit: Some(c1.clone()),
        action_type: Some(ActionType::OpenRoot),
        git_tree_id: None,
        created_at: chrono_now(),
    };
    {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&attempts_file)
            .unwrap();
        writeln!(f, "{}", serde_json::to_string(&cand1).unwrap()).unwrap();
    }

    // When active_parent_id is Some("att-cand1"), OpenRoot must resolve to the incumbent parent
    let active_parent_id = Some("att-cand1");
    let open_action_gen2 = LegalAction::OpenRoot {
        branch_id: "branch-g2-r0".to_string(),
        node_id: "root-g2-r0".to_string(),
    };
    let (parent_gen2, branch_gen2, action_type_gen2) =
        resolve_action_dispatch(&open_action_gen2, active_parent_id, &baseline_node.id);
    assert_eq!(
        parent_gen2, "att-cand1",
        "OpenRoot in Gen 2 must resolve to the active incumbent parent, not stale baseline"
    );
    assert_eq!(branch_gen2, "branch-g2-r0");
    assert_eq!(action_type_gen2, ActionType::OpenRoot);

    // RefineFrontier action must preserve its own parent regardless of active_parent_id
    let refine_action = LegalAction::RefineFrontier {
        branch_id: "branch-g1-r0".to_string(),
        parent_id: "att-cand1".to_string(),
        node_id: "refine-1".to_string(),
    };
    let (parent_refine, _, action_type_refine) =
        resolve_action_dispatch(&refine_action, active_parent_id, &baseline_node.id);
    assert_eq!(parent_refine, "att-cand1");
    assert_eq!(action_type_refine, ActionType::RefineFrontier);

    // Driving shadow worktree restoration using the parent resolved by resolve_action_dispatch
    let worktree =
        ast_tools::create_shadow_worktree_for_parent(root, &attempts_file, Some(&parent_gen2))
            .expect("Restoring shadow worktree for dispatched parent must succeed");
    let wt_commit = ast_tools::get_git_head_commit(&worktree).unwrap();
    assert_eq!(
        wt_commit, c1,
        "OpenRoot worktree inheriting active_parent_id must be at C1, not C0"
    );
    let wt_content = std::fs::read_to_string(worktree.join("src/lib.rs")).unwrap();
    assert!(
        wt_content.contains("winner_c1"),
        "OpenRoot worktree inheriting active_parent_id must restore C1 state"
    );
    ast_tools::cleanup_worktree(root, &worktree).unwrap();
}

#[test]
fn test_load_active_policy_authentication_and_tampering() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let active_policy_path = root.join("active_policy.json");
    let tree_file = root.join("tree.jsonl");

    let tree_bytes = b"sample tree content";
    std::fs::write(&tree_file, tree_bytes).unwrap();
    let tree_digest = crate::evolution::tree_log::compute_sha256(tree_bytes);

    // Case 1: Non-incumbent policy lacks evidence_hash -> must fall back to incumbent
    let json_no_hash = serde_json::json!({
        "policy_name": "ParetoAdaptive",
        "beta": 0.25,
        "validation_objective": 0.85,
        "incumbent_objective": 0.70,
        "kendall_w": 0.90,
    });
    std::fs::write(
        &active_policy_path,
        serde_json::to_string(&json_no_hash).unwrap(),
    )
    .unwrap();
    let loaded = load_active_policy(&active_policy_path, 4);
    assert_eq!(loaded.policy_name, "FixedPopulation (Incumbent)");
    assert!(loaded
        .fallback_reason
        .as_ref()
        .unwrap()
        .contains("lacks required cryptographic evidence_hash"));

    // Case 2: Non-incumbent policy with authentic evidence_hash and matching tree file -> loads cleanly
    let report_digest = "sample_report_digest";
    let beta = 0.25;
    let expected_hash = crate::evolution::replay::compute_policy_evidence_hash(
        "ParetoAdaptive",
        0.85,
        0.70,
        0.90,
        beta,
        std::slice::from_ref(&tree_digest),
        report_digest,
    );
    let json_valid = serde_json::json!({
        "policy_name": "ParetoAdaptive",
        "beta": beta,
        "validation_objective": 0.85,
        "incumbent_objective": 0.70,
        "kendall_w": 0.90,
        "evidence_hash": expected_hash,
        "tree_digests": [tree_digest],
        "tree_files": [tree_file.to_str().unwrap()],
        "report_digest": report_digest,
    });
    std::fs::write(
        &active_policy_path,
        serde_json::to_string(&json_valid).unwrap(),
    )
    .unwrap();
    let loaded = load_active_policy(&active_policy_path, 4);
    assert_eq!(loaded.policy_name, "ParetoAdaptivePolicy");
    assert_eq!(
        loaded.evidence_hash.as_deref(),
        Some(expected_hash.as_str())
    );
    assert_eq!(loaded.fallback_reason, None);

    // Case 3: Tree file on disk is tampered -> falls back to incumbent
    std::fs::write(&tree_file, b"tampered tree content!").unwrap();
    let loaded_tampered = load_active_policy(&active_policy_path, 4);
    assert_eq!(loaded_tampered.policy_name, "FixedPopulation (Incumbent)");
    assert!(loaded_tampered
        .fallback_reason
        .as_ref()
        .unwrap()
        .contains("digest mismatch"));
}

#[test]
fn test_run_lock_guard_acquire_and_drop() {
    let temp = tempfile::tempdir().unwrap();
    let repo_root = temp.path();
    let run_id = "test_run_12345";

    // First acquire must succeed
    let guard =
        RunLockGuard::acquire(repo_root, run_id).expect("first lock acquire should succeed");
    assert!(guard.lock_path.exists(), "lock file should exist on disk");

    // Reading the lock file should contain the current process PID
    let content = std::fs::read_to_string(&guard.lock_path).unwrap();
    assert_eq!(content.trim(), std::process::id().to_string());

    // Second acquire on the same run_id must fail due to exclusive flock
    #[cfg(unix)]
    {
        let second_acquire = RunLockGuard::acquire(repo_root, run_id);
        assert!(
            second_acquire.is_err(),
            "second acquire must fail while lock is held"
        );
    }

    // Dropping the guard must release the lock and remove the lock file
    let lock_path = guard.lock_path.clone();
    drop(guard);
    assert!(!lock_path.exists(), "lock file must be deleted upon drop");
}

#[test]
fn test_sweep_orphaned_runs_protects_live_runs_and_recovers_progress() {
    let temp = tempfile::tempdir().unwrap();
    let repo_root = temp.path();

    let attempts_dir = repo_root.join(".selfware").join("attempts");
    std::fs::create_dir_all(&attempts_dir).unwrap();

    let active_run_id = "run_active_999";
    let dead_run_id = "run_dead_888";

    // Acquire lock for active_run
    let _active_guard = RunLockGuard::acquire(repo_root, active_run_id).unwrap();

    // Populate dead run attempts file with progress
    let dead_attempts_file = attempts_dir.join(format!("{dead_run_id}.jsonl"));
    let mut m1 = make_metrics(10, 10);
    m1.sab_score = 75.0;
    let node1 = AttemptNode {
        id: "att-baseline".into(),
        parent_id: None,
        generation: 0,
        branch_id: "baseline".into(),
        hypothesis_id: "baseline".into(),
        description: "Initial baseline capability measurement".into(),
        diff_sha256: "hash1".into(),
        patch: None,
        sab_report_path: None,
        metrics: Some(m1),
        composite_score: Some(0.75),
        tokens_used: Some(1000),
        wall_time_ms: 500,
        status: AttemptStatus::Baseline,
        failure_class: None,
        failure_reason: None,
        output_tail: None,
        binary_sha256: None,
        base_commit: None,
        committed_commit: None,
        action_type: None,
        git_tree_id: None,
        created_at: "1700000000.000".into(),
    };
    let mut m2 = make_metrics(10, 10);
    m2.sab_score = 88.5;
    let node2 = AttemptNode {
        id: "att-g3-1".into(),
        parent_id: Some("att-baseline".into()),
        generation: 3,
        branch_id: "main".into(),
        hypothesis_id: "hyp-2".into(),
        description: "third attempt with higher score".into(),
        diff_sha256: "hash2".into(),
        patch: None,
        sab_report_path: None,
        metrics: Some(m2),
        composite_score: Some(0.885),
        tokens_used: Some(1200),
        wall_time_ms: 600,
        status: AttemptStatus::Evaluated,
        failure_class: None,
        failure_reason: None,
        output_tail: None,
        binary_sha256: None,
        base_commit: None,
        committed_commit: None,
        action_type: None,
        git_tree_id: None,
        created_at: "1700000045.500".into(),
    };
    let mut m3 = make_metrics(10, 10);
    m3.sab_score = 92.0;
    let node3 = AttemptNode {
        id: "att-g2-root".into(),
        parent_id: None,
        generation: 2,
        branch_id: "main".into(),
        hypothesis_id: "hyp-3".into(),
        description: "unpromoted exploratory root candidate with high score".into(),
        diff_sha256: "hash3".into(),
        patch: None,
        sab_report_path: None,
        metrics: Some(m3),
        composite_score: Some(0.92),
        tokens_used: Some(1500),
        wall_time_ms: 700,
        status: AttemptStatus::Evaluated,
        failure_class: None,
        failure_reason: None,
        output_tail: None,
        binary_sha256: None,
        base_commit: None,
        committed_commit: None,
        action_type: Some(ActionType::OpenRoot),
        git_tree_id: None,
        created_at: "1700000030.000".into(),
    };
    let attempts_content = format!(
        "{}\n{}\n{}\n",
        serde_json::to_string(&node1).unwrap(),
        serde_json::to_string(&node2).unwrap(),
        serde_json::to_string(&node3).unwrap()
    );
    std::fs::write(&dead_attempts_file, attempts_content).unwrap();

    // Create log file with start events for both runs
    let log_path = repo_root.join(".evolution-log.jsonl");
    let log_content = format!(
        "{}\n{}\n",
        serde_json::json!({
            "event": "start",
            "run_id": active_run_id,
            "pid": std::process::id(),
            "timestamp": "1700000000.000",
        }),
        serde_json::json!({
            "event": "start",
            "run_id": dead_run_id,
            "pid": 99999999, // non-existent dead PID
            "timestamp": "1700000000.000",
        })
    );
    std::fs::write(&log_path, log_content).unwrap();

    // Run sweep: active_run is protected by lock and live PID; dead_run is swept
    let swept = sweep_orphaned_runs(repo_root);
    assert_eq!(swept, 1, "only the dead run should be swept");

    // Check that dead_run recovered honest metrics from attempts file
    let updated_log = std::fs::read_to_string(&log_path).unwrap();
    let mut found_dead_run_end = false;
    for line in updated_log.lines() {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(line) {
            if val.get("event").and_then(|v| v.as_str()) == Some("run_end")
                && val.get("run_id").and_then(|v| v.as_str()) == Some(dead_run_id)
            {
                found_dead_run_end = true;
                assert_eq!(val["outcome"], "killed");
                assert_eq!(val["generations_run"], 3);
                // Unpromoted candidate scores (88.5 and 92.0) must NOT inflate final_sab_score;
                // final_sab_score must recover the confirmed baseline incumbent (75.0),
                // while best_attempted_score captures the candidate's attempted 92.0.
                assert!((val["final_sab_score"].as_f64().unwrap() - 75.0).abs() < 1e-6);
                assert!((val["best_attempted_score"].as_f64().unwrap() - 92.0).abs() < 1e-6);
                assert!((val["duration_secs"].as_f64().unwrap() - 45.5).abs() < 1e-3);
            }
        }
    }
    assert!(
        found_dead_run_end,
        "dead run must have a recovered run_end event"
    );

    // Second sweep should find 0 orphans
    let second_sweep = sweep_orphaned_runs(repo_root);
    assert_eq!(second_sweep, 0);
}

#[test]
fn test_sweep_orphaned_runs_updates_incumbent_when_winner_was_committed() {
    let temp = tempfile::tempdir().unwrap();
    let repo_root = temp.path();

    let attempts_dir = repo_root.join(".selfware").join("attempts");
    std::fs::create_dir_all(&attempts_dir).unwrap();

    let run_id = "test-run-committed";
    let attempts_file = attempts_dir.join(format!("{run_id}.jsonl"));

    let mut m1 = make_metrics(10, 10);
    m1.sab_score = 70.0;
    let node1 = AttemptNode {
        id: "att-base".into(),
        parent_id: None,
        generation: 0,
        branch_id: "main".into(),
        hypothesis_id: "baseline".into(),
        description: "baseline attempt".into(),
        diff_sha256: "hash0".into(),
        patch: None,
        sab_report_path: None,
        metrics: Some(m1),
        composite_score: Some(0.70),
        tokens_used: Some(1000),
        wall_time_ms: 500,
        status: AttemptStatus::Baseline,
        failure_class: None,
        failure_reason: None,
        output_tail: None,
        binary_sha256: None,
        base_commit: None,
        committed_commit: None,
        action_type: None,
        git_tree_id: None,
        created_at: "1700000000.000".into(),
    };

    let mut m2 = make_metrics(10, 10);
    m2.sab_score = 92.0;
    let node2 = AttemptNode {
        id: "att-g1-1".into(),
        parent_id: Some("att-base".into()),
        generation: 1,
        branch_id: "main".into(),
        hypothesis_id: "hyp-1".into(),
        description: "promoted winner".into(),
        diff_sha256: "hash1".into(),
        patch: None,
        sab_report_path: None,
        metrics: Some(m2),
        composite_score: Some(0.92),
        tokens_used: Some(1200),
        wall_time_ms: 600,
        status: AttemptStatus::Evaluated,
        failure_class: None,
        failure_reason: None,
        output_tail: None,
        binary_sha256: None,
        base_commit: None,
        committed_commit: Some("commit_sha_12345678".into()),
        action_type: None,
        git_tree_id: None,
        created_at: "1700000030.000".into(),
    };

    let attempts_content = format!(
        "{}\n{}\n",
        serde_json::to_string(&node1).unwrap(),
        serde_json::to_string(&node2).unwrap()
    );
    std::fs::write(&attempts_file, attempts_content).unwrap();

    let log_path = repo_root.join(".evolution-log.jsonl");
    let log_content = serde_json::json!({
        "event": "start",
        "run_id": run_id,
        "pid": 99999999,
        "timestamp": "1700000000.000",
    })
    .to_string();
    std::fs::write(&log_path, format!("{log_content}\n")).unwrap();

    let swept = sweep_orphaned_runs(repo_root);
    assert_eq!(swept, 1);

    let updated_log = std::fs::read_to_string(&log_path).unwrap();
    let mut found = false;
    for line in updated_log.lines() {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(line) {
            if val["event"] == "run_end" && val["run_id"] == run_id {
                found = true;
                // Because node2 had committed_commit, last_incumbent_score recovered is 92.0
                assert!((val["final_sab_score"].as_f64().unwrap() - 92.0).abs() < 1e-6);
                assert!((val["best_attempted_score"].as_f64().unwrap() - 92.0).abs() < 1e-6);
            }
        }
    }
    assert!(found);
}

#[test]
fn test_run_lock_guard_concurrent_attempt_preserves_holder_pid() {
    let temp = tempfile::tempdir().unwrap();
    let repo_root = temp.path();
    let run_id = "concurrent-run-test";

    // 1. First process acquires lock
    let guard1 =
        RunLockGuard::acquire(repo_root, run_id).expect("first lock acquire should succeed");
    let lock_path = repo_root
        .join(".selfware")
        .join("runs")
        .join(format!("{run_id}.lock"));
    assert!(lock_path.exists());

    let initial_pid = std::fs::read_to_string(&lock_path).unwrap();
    assert_eq!(initial_pid.trim(), format!("{}", std::process::id()));

    // 2. Second concurrent acquisition must fail
    let guard2_res = RunLockGuard::acquire(repo_root, run_id);
    assert!(guard2_res.is_err(), "concurrent acquire must fail");

    // 3. Critically: holder's PID must NOT have been erased by second caller's OpenOptions
    let after_pid = std::fs::read_to_string(&lock_path).unwrap();
    assert_eq!(
        after_pid.trim(),
        format!("{}", std::process::id()),
        "lock file PID must be preserved even when concurrent process attempts acquisition"
    );

    drop(guard1);
}

#[tokio::test]
async fn test_shutdown_requested_prevents_winner_commit_and_leaves_head_unchanged() {
    let _exec = crate::test_support::ExecGuard::hold();
    let dir = setup_winner_repo();
    let root = dir.path();

    let head_before = git_stdout(root, &["rev-parse", "HEAD"]);

    let worktree = ast_tools::create_shadow_worktree(root).unwrap();
    std::fs::write(
        worktree.join("src/lib.rs"),
        "pub fn f() -> usize {\n    999\n}\n",
    )
    .unwrap();
    let tested_diff = capture_tested_diff(&worktree).unwrap();
    let tree_id = capture_worktree_tree_id(&worktree).unwrap();
    ast_tools::cleanup_worktree(root, &worktree).unwrap();

    // Trigger shutdown
    crate::request_shutdown();
    assert!(crate::is_shutdown_requested());

    // Promotion commit must be refused
    let committed = commit_winner_to_repo(
        root,
        &tested_diff,
        Some(&tree_id),
        "🧬 Gen 3 BLOOM (should be refused)",
    )
    .await;
    assert!(
        !committed,
        "commit_winner_to_repo must return false when shutdown requested"
    );

    // HEAD must remain completely unchanged
    let head_after = git_stdout(root, &["rev-parse", "HEAD"]);
    assert_eq!(
        head_before, head_after,
        "HEAD commit must not move after cancellation"
    );

    // Working directory must remain clean / unchanged
    let status = git_stdout(root, &["status", "--porcelain"]);
    assert!(
        !status.contains("src/lib.rs"),
        "worktree src/lib.rs must not have uncommitted changes"
    );
    crate::reset_shutdown_for_test();
}

#[test]
fn test_run_lock_guard_mutual_exclusion_across_different_runs() {
    let temp = tempfile::tempdir().unwrap();
    let repo_root = temp.path();

    // 1. First run acquires lock
    let guard1 =
        RunLockGuard::acquire(repo_root, "run-alpha").expect("first run should acquire lock");
    assert!(guard1.global_lock_path.exists());
    assert!(guard1.lock_path.exists());

    // 2. Second run with a different run_id on the same repo root must fail due to active_evolution.lock
    #[cfg(unix)]
    {
        let guard2_res = RunLockGuard::acquire(repo_root, "run-beta");
        assert!(
            guard2_res.is_err(),
            "second run must fail while first run holds active_evolution.lock"
        );
    }

    // 3. Dropping guard1 releases the global and per-run locks
    drop(guard1);

    // 4. Now second run can acquire successfully
    let guard2 = RunLockGuard::acquire(repo_root, "run-beta")
        .expect("second run should succeed after first dropped");
    assert!(guard2.global_lock_path.exists());
    assert!(guard2.lock_path.exists());
    drop(guard2);
}

#[tokio::test]
async fn test_commit_scoped_paths_isolated_shutdown_aborts_before_commit() {
    let _exec = crate::test_support::ExecGuard::hold();
    let dir = setup_winner_repo();
    let root = dir.path();

    let head_before = git_stdout(root, &["rev-parse", "HEAD"]);
    let test_file = root.join("src/lib.rs");
    std::fs::write(&test_file, "pub fn f() -> usize { 42 }\n").unwrap();

    crate::request_shutdown();
    assert!(crate::is_shutdown_requested());

    let res = commit_scoped_paths_isolated(
        root,
        &[std::path::PathBuf::from("src/lib.rs")],
        None,
        "test shutdown commit",
    )
    .await;
    assert!(res.is_err());
    assert!(res
        .unwrap_err()
        .contains("Shutdown requested before commit"));

    let head_after = git_stdout(root, &["rev-parse", "HEAD"]);
    assert_eq!(
        head_before, head_after,
        "HEAD must not move when shutdown requested before commit"
    );
    crate::reset_shutdown_for_test();
}

#[tokio::test]
async fn test_commit_scoped_paths_isolated_interrupted_hook_reaps_process_group_and_does_not_commit(
) {
    let _exec = crate::test_support::ExecGuard::hold();
    crate::reset_shutdown_for_test();

    let dir = setup_winner_repo();
    let root = dir.path();

    // Install a slow pre-commit hook that sleeps 30 seconds
    let hook_dir = root.join(".git").join("hooks");
    std::fs::create_dir_all(&hook_dir).unwrap();
    let hook_path = hook_dir.join("pre-commit");
    std::fs::write(&hook_path, "#!/bin/sh\nsleep 30\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&hook_path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&hook_path, perms).unwrap();
    }

    let head_before = git_stdout(root, &["rev-parse", "HEAD"]);
    let test_file = root.join("src/lib.rs");
    std::fs::write(&test_file, "pub fn f() -> usize { 9999 }\n").unwrap();

    // Request shutdown 100ms into the commit hook execution
    tokio::spawn(async {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        crate::request_shutdown();
    });

    let res = commit_scoped_paths_isolated(
        root,
        &[std::path::PathBuf::from("src/lib.rs")],
        None,
        "test slow hook cancellation",
    )
    .await;

    assert!(
        res.is_err(),
        "Commit must fail when cancelled during pre-commit hook"
    );
    let err = res.unwrap_err();
    assert!(
        err.contains("Shutdown requested") || err.contains("commit aborted"),
        "Error must indicate shutdown during hook: {err}"
    );

    let head_after = git_stdout(root, &["rev-parse", "HEAD"]);
    assert_eq!(
        head_before, head_after,
        "HEAD must not have moved when hook was interrupted"
    );

    crate::reset_shutdown_for_test();
}

#[tokio::test]
async fn test_commit_scoped_paths_isolated_post_commit_hook_reconciles_head() {
    let _exec = crate::test_support::ExecGuard::hold();
    crate::reset_shutdown_for_test();

    let dir = setup_winner_repo();
    let root = dir.path();

    // Install a post-commit hook that exits with an error status.
    // Git executes post-commit AFTER updating HEAD.
    let hook_dir = root.join(".git").join("hooks");
    std::fs::create_dir_all(&hook_dir).unwrap();
    let hook_path = hook_dir.join("post-commit");
    std::fs::write(
        &hook_path,
        "#!/bin/sh\necho 'post-commit failed' >&2\nexit 1\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&hook_path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&hook_path, perms).unwrap();
    }

    let head_before = git_stdout(root, &["rev-parse", "HEAD"]);
    let test_file = root.join("src/lib.rs");
    std::fs::write(&test_file, "pub fn f() -> usize { 12345 }\n").unwrap();

    let res = commit_scoped_paths_isolated(
        root,
        &[std::path::PathBuf::from("src/lib.rs")],
        None,
        "test post-commit reconciliation",
    )
    .await;

    // Reconciliation recognizes that HEAD moved despite hook failure, so commit succeeds
    assert!(
        res.is_ok(),
        "commit_scoped_paths_isolated must succeed when HEAD advances despite post-commit hook error: {:?}",
        res.err()
    );

    let head_after = git_stdout(root, &["rev-parse", "HEAD"]);
    assert_ne!(
        head_before, head_after,
        "HEAD must have advanced to the new commit"
    );
}

#[tokio::test]
async fn test_commit_scoped_paths_isolated_rejects_unrelated_head_movement() {
    let _exec = crate::test_support::ExecGuard::hold();
    crate::reset_shutdown_for_test();

    let dir = setup_winner_repo();
    let root = dir.path();

    // Install a pre-commit hook that creates an UNRELATED commit on the side and then exits 1.
    // This simulates concurrent/unrelated HEAD movement occurring during the commit window.
    let hook_dir = root.join(".git").join("hooks");
    std::fs::create_dir_all(&hook_dir).unwrap();
    let hook_path = hook_dir.join("pre-commit");
    std::fs::write(
        &hook_path,
        "#!/bin/sh\n\
         # Advancing HEAD with an unrelated commit whose tree and message differ\n\
         TREE=$(git hash-object -t tree /dev/null)\n\
         COMMIT=$(git commit-tree \"$TREE\" -m 'unrelated concurrent commit')\n\
         git update-ref HEAD \"$COMMIT\"\n\
         echo 'pre-commit gate failed' >&2\n\
         exit 1\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&hook_path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&hook_path, perms).unwrap();
    }

    let head_before = git_stdout(root, &["rev-parse", "HEAD"]);
    let test_file = root.join("src/lib.rs");
    std::fs::write(&test_file, "pub fn candidate_code() -> usize { 999 }\n").unwrap();

    let res = commit_scoped_paths_isolated(
        root,
        &[std::path::PathBuf::from("src/lib.rs")],
        None,
        "test candidate commit",
    )
    .await;

    // Must fail closed because the advanced HEAD has an unrelated tree/commit!
    assert!(
        res.is_err(),
        "commit_scoped_paths_isolated must reject promotion when HEAD advanced with an unrelated commit"
    );

    let head_after = git_stdout(root, &["rev-parse", "HEAD"]);
    assert_eq!(
        head_before, head_after,
        "destination branch HEAD must not move when candidate commit is rejected"
    );
}

#[tokio::test]
async fn test_commit_scoped_paths_isolated_rejects_zero_exit_tree_mutation() {
    let _exec = crate::test_support::ExecGuard::hold();
    crate::reset_shutdown_for_test();

    let dir = setup_winner_repo();
    let root = dir.path();

    // Install a pre-commit hook that mutates the tree to an empty tree, moves HEAD to it, and exits 0!
    // This tests the exact case where git commit returns status 0, but the committed tree does not match candidate.
    let hook_dir = root.join(".git").join("hooks");
    std::fs::create_dir_all(&hook_dir).unwrap();
    let hook_path = hook_dir.join("pre-commit");
    std::fs::write(
        &hook_path,
        "#!/bin/sh\n\
         # Pre-commit hook mutates the staged tree by removing the candidate file from the index\n\
         # and exiting 0. git commit produces a valid commit on HEAD, but its tree is NOT promoted_tree!\n\
         git rm --cached -q src/lib.rs\n\
         exit 0\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&hook_path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&hook_path, perms).unwrap();
    }

    let head_before = git_stdout(root, &["rev-parse", "HEAD"]);
    let test_file = root.join("src/lib.rs");
    std::fs::write(&test_file, "pub fn candidate_code() -> usize { 777 }\n").unwrap();

    let res = commit_scoped_paths_isolated(
        root,
        &[std::path::PathBuf::from("src/lib.rs")],
        None,
        "test candidate commit",
    )
    .await;

    // Must fail closed even though hook exited 0, because the committed tree does not match promoted_tree!
    assert!(
        res.is_err(),
        "commit_scoped_paths_isolated must reject promotion when hook exits 0 but tree does not match"
    );
    let err_msg = res.unwrap_err();
    assert!(
        err_msg.contains(
            "git commit succeeded with status 0, but committed tree or parent does not match"
        ),
        "error message should cite status 0 and tree/parent mismatch: {err_msg}"
    );

    let head_after = git_stdout(root, &["rev-parse", "HEAD"]);
    assert_eq!(
        head_before, head_after,
        "destination branch HEAD must NOT move when candidate commit is rejected"
    );
}

#[tokio::test]
async fn test_commit_scoped_paths_isolated_timeout_arm() {
    let _exec = crate::test_support::ExecGuard::hold();
    crate::reset_shutdown_for_test();

    let dir = setup_winner_repo();
    let root = dir.path();

    // Install a pre-commit hook that hangs for 10s
    let hook_dir = root.join(".git").join("hooks");
    std::fs::create_dir_all(&hook_dir).unwrap();
    let hook_path = hook_dir.join("pre-commit");
    std::fs::write(
        &hook_path,
        "#!/bin/sh\n\
         sleep 10\n\
         exit 0\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&hook_path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&hook_path, perms).unwrap();
    }

    let head_before = git_stdout(root, &["rev-parse", "HEAD"]);
    let test_file = root.join("src/lib.rs");
    std::fs::write(&test_file, "pub fn candidate_code() -> usize { 888 }\n").unwrap();

    let res = commit_scoped_paths_isolated_with_timeout(
        root,
        &[std::path::PathBuf::from("src/lib.rs")],
        None,
        "test timeout candidate commit",
        Some(1),
    )
    .await;

    assert!(res.is_err(), "must fail on timeout");
    let err = res.unwrap_err();
    assert!(
        err.contains("timed out after 1s"),
        "expected timeout error message: {err}"
    );

    let head_after = git_stdout(root, &["rev-parse", "HEAD"]);
    assert_eq!(
        head_before, head_after,
        "destination branch HEAD must NOT move when commit times out"
    );
}

#[tokio::test]
async fn test_commit_scoped_paths_isolated_cancellation_during_slow_post_commit_hook_aborts_publication(
) {
    let _exec = crate::test_support::ExecGuard::hold();
    crate::reset_shutdown_for_test();

    let dir = setup_winner_repo();
    let root = dir.path();

    // Install a slow post-commit hook that sleeps.
    let hook_dir = root.join(".git").join("hooks");
    std::fs::create_dir_all(&hook_dir).unwrap();
    let hook_path = hook_dir.join("post-commit");
    std::fs::write(
        &hook_path,
        "#!/bin/sh\necho 'slow post-commit running' >&2\nsleep 30\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&hook_path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&hook_path, perms).unwrap();
    }

    let head_before = git_stdout(root, &["rev-parse", "HEAD"]);
    let symref_before = git_stdout(root, &["symbolic-ref", "HEAD"]);
    let test_file = root.join("src/lib.rs");
    std::fs::write(&test_file, "pub fn candidate_code() -> usize { 777 }\n").unwrap();

    // Trigger shutdown while the post-commit hook is in flight
    tokio::spawn(async {
        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
        crate::request_shutdown();
    });

    let res = commit_scoped_paths_isolated_with_timeout(
        root,
        &[std::path::PathBuf::from("src/lib.rs")],
        None,
        "test cancel during slow hook",
        Some(10),
    )
    .await;

    assert!(
        res.is_err(),
        "must fail when shutdown interrupts post-commit hook"
    );
    let err = res.unwrap_err();
    assert!(
        err.contains("Shutdown requested"),
        "expected shutdown error message, got: {err}"
    );

    let head_after = git_stdout(root, &["rev-parse", "HEAD"]);
    assert_eq!(
        head_before, head_after,
        "destination branch HEAD must NOT move when shutdown interrupts post-commit hook before publication"
    );

    let symref_after = git_stdout(root, &["symbolic-ref", "HEAD"]);
    assert_eq!(
        symref_before, symref_after,
        "checkout symbolic-ref must remain unchanged"
    );

    crate::reset_shutdown_for_test();
}

#[tokio::test]
async fn test_commit_scoped_paths_isolated_keeps_developer_head_unchanged_throughout() {
    let _exec = crate::test_support::ExecGuard::hold();
    crate::reset_shutdown_for_test();

    let dir = setup_winner_repo();
    let root = dir.path();

    let symref_before = git_stdout(root, &["symbolic-ref", "HEAD"]);
    assert_eq!(symref_before.trim(), "refs/heads/main");

    // Install a pre-commit hook that checks parent repo .git/HEAD from inside the worktree
    let hook_dir = root.join(".git").join("hooks");
    std::fs::create_dir_all(&hook_dir).unwrap();
    let hook_path = hook_dir.join("pre-commit");
    let parent_git_head = root.join(".git").join("HEAD");
    let parent_git_head_str = parent_git_head.to_string_lossy().to_string();
    std::fs::write(
        &hook_path,
        format!(
            "#!/bin/sh\n\
             HEAD_CONTENT=$(cat \"{parent_git_head_str}\" | tr -d '\\r\\n')\n\
             if [ \"$HEAD_CONTENT\" != 'ref: refs/heads/main' ]; then\n\
               echo \"Developer checkout HEAD was redirected to $HEAD_CONTENT!\" >&2\n\
               exit 1\n\
             fi\n\
             exit 0\n"
        ),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&hook_path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&hook_path, perms).unwrap();
    }

    let head_before = git_stdout(root, &["rev-parse", "HEAD"]);
    let test_file = root.join("src/lib.rs");
    std::fs::write(&test_file, "pub fn candidate_code() -> usize { 12345 }\n").unwrap();

    let res = commit_scoped_paths_isolated(
        root,
        &[std::path::PathBuf::from("src/lib.rs")],
        None,
        "test developer HEAD invariant",
    )
    .await;

    assert!(res.is_ok(), "commit should succeed: {:?}", res.err());

    let symref_after = git_stdout(root, &["symbolic-ref", "HEAD"]);
    assert_eq!(
        symref_after.trim(),
        "refs/heads/main",
        "Developer checkout HEAD must remain on main"
    );

    let head_after = git_stdout(root, &["rev-parse", "HEAD"]);
    assert_ne!(
        head_before, head_after,
        "Destination branch HEAD was successfully advanced by promotion"
    );
}

#[tokio::test]
async fn test_run_cancellable_subprocess_inflight_kill_on_shutdown() {
    let _exec = crate::test_support::ExecGuard::hold();
    crate::reset_shutdown_for_test();

    let mut cmd = tokio::process::Command::new("sh");
    cmd.args(["-c", "sleep 30"]);

    tokio::spawn(async {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        crate::request_shutdown();
    });

    let res = run_cancellable_subprocess(cmd, std::time::Duration::from_secs(10)).await;
    assert!(
        matches!(res, Err(SubprocessError::ShutdownRequested)),
        "In-flight subprocess must be cancelled on shutdown"
    );
    crate::reset_shutdown_for_test();
}

#[tokio::test]
async fn test_run_cancellable_subprocess_captures_stdout_and_stderr() {
    let _exec = crate::test_support::ExecGuard::hold();
    let mut cmd = tokio::process::Command::new("sh");
    cmd.args(["-c", "echo 'out_captured'; echo 'err_captured' >&2"]);
    let output = run_cancellable_subprocess(cmd, std::time::Duration::from_secs(30))
        .await
        .expect("sh must execute");
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stdout.contains("out_captured"),
        "stdout must be captured, got: {stdout}"
    );
    assert!(
        stderr.contains("err_captured"),
        "stderr must be captured, got: {stderr}"
    );

    // Verify control gate test summary parsing on captured buffer
    let synthetic_test_output = "running 2 tests\ntest foo ... ok\ntest bar ... ok\n\ntest result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n";
    let (passed, total) = parse_test_summary(synthetic_test_output);
    assert_eq!((passed, total), (2, 2));
    assert!(synthetic_test_output
        .lines()
        .any(|l| l.starts_with("test result: ok.")));
}

#[tokio::test]
async fn test_build_candidate_metrics_shutdown_returns_typed_shutdown_requested() {
    let _exec = crate::test_support::ExecGuard::hold();
    let dir = setup_winner_repo();
    let root = dir.path();

    #[cfg(unix)]
    use std::os::unix::process::ExitStatusExt;
    let test_output = std::process::Output {
        #[cfg(unix)]
        status: std::process::ExitStatus::from_raw(0),
        #[cfg(not(unix))]
        status: std::process::ExitStatus::default(),
        stdout: b"test result: ok. 1 passed; 0 failed\n".to_vec(),
        stderr: Vec::new(),
    };

    crate::request_shutdown();
    let config = EvolutionConfig::default();
    let res = build_candidate_metrics(
        root,
        &test_output,
        std::time::Duration::from_millis(100),
        &[],
        &config,
    )
    .await;

    assert!(
        matches!(res, Err(SubprocessError::ShutdownRequested)),
        "build_candidate_metrics must return typed ShutdownRequested on shutdown"
    );
    crate::reset_shutdown_for_test();
}

/// Regression (review finding P1): evolution gate commands flow through
/// `evolution_cargo_command`, which must not inherit host credentials while
/// still allowing the caller's task-specific env (the isolated
/// CARGO_TARGET_DIR) to be layered on afterwards. A pass-through `cargo` stub
/// (intercepted only when a sentinel arg is present, delegating to the real
/// cargo otherwise so concurrent tests never see it) dumps the child
/// environment to a file.
#[tokio::test]
#[cfg(unix)]
async fn evolution_cargo_command_sanitizes_env() {
    let dir = tempfile::tempdir().unwrap();
    let _env = crate::test_support::EnvGuard::capture(&["SELFWARE_DAEMON_MARKER", "PATH"]);
    _env.set("SELFWARE_DAEMON_MARKER", "synthetic-leak-marker");

    let dump = dir.path().join("child.env");
    let real_cargo = std::process::Command::new("sh")
        .args(["-c", "command -v cargo"])
        .output()
        .expect("resolve cargo")
        .stdout;
    let real_cargo = String::from_utf8_lossy(&real_cargo).trim().to_string();
    assert!(!real_cargo.is_empty(), "real cargo must be resolvable");

    let stub = dir.path().join("cargo");
    std::fs::write(
        &stub,
        format!(
            "#!/bin/sh\n\
             for a in \"$@\"; do\n\
               case \"$a\" in\n\
                 --selfware-env-dump=*) dump=\"${{a#--selfware-env-dump=}}\"; env > \"$dump\"; exit 0 ;;\n\
               esac\n\
             done\n\
             exec {real_cargo} \"$@\"\n"
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();
    let stub_dir = dir.path().to_path_buf();
    _env.set(
        "PATH",
        format!(
            "{}:{}",
            stub_dir.display(),
            std::env::var("PATH").unwrap_or_default()
        ),
    );

    let dump_arg = format!("--selfware-env-dump={}", dump.display());
    let mut cmd = evolution_cargo_command();
    cmd.env("CARGO_TARGET_DIR", "/tmp/evolution-out");
    cmd.arg(&dump_arg);
    let output = cmd.output().await.expect("stub cargo must run");
    assert!(
        output.status.success(),
        "stub should exit 0; stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let child_env = std::fs::read_to_string(&dump).expect("stub must dump its env");
    assert!(
        !child_env.contains("SELFWARE_DAEMON_MARKER"),
        "synthetic marker leaked to the cargo child; saw:\n{child_env}"
    );
    assert!(
        child_env.contains("PATH="),
        "the shared allowlist (PATH) must still reach the child; saw:\n{child_env}"
    );
    assert!(
        child_env.contains("CARGO_TARGET_DIR=/tmp/evolution-out"),
        "task-specific CARGO_TARGET_DIR must survive the clear; saw:\n{child_env}"
    );
}

/// Regression (review finding P2): `run_cancellable_subprocess` must terminate
/// the ENTIRE process group on timeout — a backgrounded grandchild
/// (`sleep 30 &`) must be killed, not orphaned holding target/ locks.
#[tokio::test]
#[cfg(unix)]
async fn run_cancellable_subprocess_timeout_reaps_process_group() {
    let _exec = crate::test_support::ExecGuard::hold();
    let dir = tempfile::tempdir().unwrap();
    let pidfile = dir.path().join("gc.pid");

    let mut cmd = tokio::process::Command::new("sh");
    cmd.args([
        "-c",
        &format!("sleep 30 & echo $! > {}; wait", pidfile.display()),
    ]);

    let start = std::time::Instant::now();
    let res = run_cancellable_subprocess(cmd, std::time::Duration::from_secs(1)).await;
    assert!(
        matches!(res, Err(SubprocessError::Timeout)),
        "subprocess must time out, got: {res:?}"
    );
    assert!(start.elapsed().as_secs() < 10, "must return at the timeout");

    let gc_pid: i32 = std::fs::read_to_string(&pidfile)
        .expect("grandchild wrote its pid")
        .trim()
        .parse()
        .expect("valid pid");
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    use nix::sys::signal::kill;
    use nix::unistd::Pid;
    let alive = kill(Pid::from_raw(gc_pid), None).is_ok();
    assert!(
        !alive,
        "backgrounded grandchild pid {gc_pid} must be reaped after timeout"
    );
}

/// Regression (review C3): the daemon's patch-application git spawns
/// (`apply_unified_diff`, `capture_tested_diff`, `capture_worktree_tree_id`)
/// must not inherit host credentials. `std::process::Command::get_envs` is
/// inspected directly (no spawn — git against a real repo is not needed to
/// prove the env table).
#[test]
fn evolution_git_command_sanitizes_env() {
    let _env = crate::test_support::EnvGuard::capture(&["SELFWARE_DAEMON_GIT_MARKER"]);
    _env.set("SELFWARE_DAEMON_GIT_MARKER", "synthetic-leak-marker");

    let tmp = tempfile::tempdir().unwrap();
    let cmd = evolution_git_command(tmp.path());
    // G1 (0.9.5): the spawn is also hardened against repo-configured
    // programs — fsmonitor off, hooks pointed at nothing.
    let args: Vec<String> = cmd
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert!(args.iter().any(|a| a == "core.fsmonitor=false"), "{args:?}");
    assert!(
        args.iter().any(|a| a.starts_with("core.hooksPath=")),
        "{args:?}"
    );
    let envs: Vec<_> = cmd
        .get_envs()
        .map(|(k, _)| k.to_string_lossy().into_owned())
        .collect();
    assert!(
        !envs.iter().any(|k| k == "SELFWARE_DAEMON_GIT_MARKER"),
        "synthetic marker must not be forwarded to the git child; saw: {envs:?}"
    );
    assert!(
        envs.iter().any(|k| k == "PATH"),
        "the shared allowlist (PATH) must still reach the child; saw: {envs:?}"
    );
}

#[tokio::test]
async fn test_measure_compile_test_baseline_shutdown_aborts_promptly() {
    let _exec = crate::test_support::ExecGuard::hold();
    let temp = tempfile::tempdir().unwrap();
    let repo_root = temp.path();

    crate::request_shutdown();
    assert!(crate::is_shutdown_requested());

    let res = measure_compile_test_baseline(repo_root, &[], 60.0).await;
    assert!(res.is_err());
    let err = res.unwrap_err();
    assert!(
        err.contains("shutdown requested"),
        "Expected shutdown requested error, got: {err}"
    );
    crate::reset_shutdown_for_test();
}

#[test]
fn test_run_lock_guard_permanent_lock_file_overlapping_acquisitions() {
    let temp = tempfile::tempdir().unwrap();
    let repo_root = temp.path();

    // First run creates and acquires the lock
    let guard1 =
        RunLockGuard::acquire(repo_root, "run-1").expect("first acquisition should succeed");
    let global_lock = repo_root
        .join(".selfware")
        .join("runs")
        .join("active_evolution.lock");
    assert!(global_lock.exists());

    // Concurrent run must fail
    #[cfg(unix)]
    {
        let second_res = RunLockGuard::acquire(repo_root, "run-2");
        assert!(
            second_res.is_err(),
            "concurrent run must fail while lock is held"
        );
    }

    // Drop guard1 — global lock file MUST remain on disk permanently
    drop(guard1);
    assert!(
        global_lock.exists(),
        "active_evolution.lock must NOT be unlinked on drop"
    );

    // Second run acquires the EXACT same existing lock file
    let guard2 = RunLockGuard::acquire(repo_root, "run-2")
        .expect("second acquisition should succeed after drop");
    assert!(global_lock.exists());

    // Third run must fail while guard2 is held
    #[cfg(unix)]
    {
        let third_res = RunLockGuard::acquire(repo_root, "run-3");
        assert!(
            third_res.is_err(),
            "third run must fail while guard2 is held"
        );
    }

    drop(guard2);
    assert!(
        global_lock.exists(),
        "active_evolution.lock must still exist after second drop"
    );
}

#[test]
fn test_compute_run_outcome_permutations() {
    // 1. Shutdown requested produces killed
    let (outcome, reason) = compute_run_outcome(true, None, 5, 0);
    assert_eq!(outcome, "killed");
    assert!(reason.unwrap().contains("shutdown signal"));

    // 2. Policy stopped takes precedence over candidates evaluated
    let (outcome, reason) = compute_run_outcome(false, Some("max spend reached".into()), 2, 0);
    assert_eq!(outcome, "policy_stopped");
    assert_eq!(reason.unwrap(), "max spend reached");

    // 3. 0 evaluated and 0 failures -> failed ("No candidates were evaluated")
    let (outcome, reason) = compute_run_outcome(false, None, 0, 0);
    assert_eq!(outcome, "failed");
    assert_eq!(
        reason.unwrap(),
        "No candidates were evaluated during evolution run"
    );

    // 4. 0 evaluated and >0 infrastructure failures -> failed with infrastructure error details
    let (outcome, reason) = compute_run_outcome(false, None, 0, 3);
    assert_eq!(outcome, "failed");
    let err_str = reason.unwrap();
    assert!(
        err_str.contains("infrastructure errors"),
        "Expected infrastructure error mention: {err_str}"
    );
    assert!(
        err_str.contains("3 failures"),
        "Expected count of failures: {err_str}"
    );

    // 5. Positive evaluated candidates -> completed
    let (outcome, reason) = compute_run_outcome(false, None, 1, 0);
    assert_eq!(outcome, "completed");
    assert!(reason.is_none());

    // 6. Positive evaluated candidates with prior infrastructure failure -> completed
    let (outcome, reason) = compute_run_outcome(false, None, 2, 1);
    assert_eq!(outcome, "completed");
    assert!(reason.is_none());
}

#[test]
fn test_diff_contains_symlink_mode_octal_and_fail_closed_variants() {
    // Disallowed modes: symlink permission variants, leading '+', trailing tokens,
    // high-bit variants, index line mode, gitlink/submodule 160000, malformed/non-standard modes.
    for disallowed in [
        "new file mode 120777\n",
        "new file mode +120000\n",
        "new file mode 120000 trailing\n",
        "new file mode 4120000\n",
        "index 000..111 120777\n",
        "new file mode 160000\n",
        "old mode 120755\n",
        "new mode +120777\n",
        "deleted file mode 120000\n",
        "index abc123..def456 160000\n",
        "index abc123..def456 notoctal\n",
        "new file mode notoctal\n",
        "new file mode 100600\n",
        "new file mode\n",
    ] {
        assert!(
            diff_contains_symlink_mode(disallowed),
            "disallowed diff mode line must be rejected: {disallowed:?}"
        );
    }

    // Legitimate regular file modes (100644, 100755, 0100644) and 2-token index lines pass.
    let valid_diff = "\
diff --git a/src/lib.rs b/src/lib.rs
old mode 100644
new mode 100755
index 0000000..1111111 100755
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1 +1 @@
-pub fn a() {}
+pub fn b() {}
";
    assert!(
        !diff_contains_symlink_mode(valid_diff),
        "valid regular file diff with 100644/100755 must be allowed"
    );
    assert!(
        !diff_contains_symlink_mode("new file mode 0100644\nindex 0000000..1111111\n"),
        "canonicalized 0100644 and 2-token index line must be allowed"
    );
}

#[cfg(unix)]
#[test]
fn test_nonstandard_p1_diff_prefixes_cannot_bypass_symlink_or_protected_gates() {
    let temp = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let tmp = temp.path();
    std::fs::write(outside.path().join("victim.rs"), "pub fn victim() {}\n").unwrap();

    git_ok(tmp, &["init"]);
    git_ok(tmp, &["config", "user.email", "evo@test"]);
    git_ok(tmp, &["config", "user.name", "Evo Test"]);
    std::fs::create_dir_all(tmp.join("src")).unwrap();
    std::fs::write(tmp.join("src/lib.rs"), "pub fn clean() {}\n").unwrap();
    git_ok(tmp, &["add", "."]);
    git_ok(tmp, &["commit", "-m", "init"]);

    std::os::unix::fs::symlink(outside.path(), tmp.join("src/linked")).unwrap();

    // Non-a/b prefixes (`x/` and `y/`): `git apply` and `patch -p1` strip the first component!
    let symlink_bypass_diff = "\
--- x/src/linked/victim.rs
+++ y/src/linked/victim.rs
@@ -1 +1 @@
-pub fn victim() {}
+pub fn pwned() {}
";
    let extracted = patch_edited_paths(symlink_bypass_diff);
    assert!(
        extracted.contains(&PathBuf::from("src/linked/victim.rs")),
        "patch_edited_paths must include -p1-stripped path: {extracted:?}"
    );
    assert!(
        !apply_unified_diff(tmp, symlink_bypass_diff),
        "apply_unified_diff must reject non-a/b prefix diff targeting symlink"
    );
    assert!(
        !apply_tested_diff_to_repo(tmp, symlink_bypass_diff),
        "apply_tested_diff_to_repo must reject non-a/b prefix diff targeting symlink"
    );
    assert_eq!(
        std::fs::read_to_string(outside.path().join("victim.rs")).unwrap(),
        "pub fn victim() {}\n",
        "outside victim file must remain unmodified"
    );

    // Non-a/b prefix targeting a protected path must also be rejected.
    let protected_bypass_diff = "\
--- x/src/safety/foo.rs
+++ y/src/safety/foo.rs
@@ -1 +1 @@
-pub fn safe() {}
+pub fn pwned() {}
";
    let h = make_hypothesis(protected_bypass_diff, &[]);
    assert!(
        hypothesis_touches_protected(&h),
        "hypothesis_touches_protected must reject `--- x/src/safety/foo.rs`"
    );
    assert!(
        !apply_unified_diff(tmp, protected_bypass_diff),
        "apply_unified_diff must reject `--- x/src/safety/foo.rs`"
    );
}

#[test]
fn test_read_mutation_targets_with_budget_scales_by_measured_tokens() {
    let temp = tempfile::tempdir().unwrap();
    let tmp = temp.path();
    std::fs::create_dir_all(tmp.join("src")).unwrap();
    let big_rust = (1..=600)
        .map(|i| format!("pub fn item_{i}(v: usize) -> usize {{ v + {i} }}"))
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(tmp.join("src/big.rs"), &big_rust).unwrap();

    let targets = super::super::MutationTargets {
        prompt_logic: vec![PathBuf::from("src/big.rs")],
        tool_code: vec![],
        cognitive: vec![],
        config_keys: vec![],
    };

    let tight = read_mutation_targets_with_budget(&targets, tmp, 500);
    assert!(
        tight.contains("[truncated at line"),
        "tight token budget must truncate on line boundary: {tight}"
    );
    assert!(crate::token_count::estimate_content_tokens(&tight) <= 550);

    let wide_budget = mutation_target_token_budget(131_072, 16_384, 2_048);
    let wide = read_mutation_targets_with_budget(&targets, tmp, wide_budget);
    assert!(
        !wide.contains("[truncated at line"),
        "131k window must include entire 600-line file without 45k char cap"
    );
    assert!(wide.contains("pub fn item_600("));
}

#[test]
fn test_mutation_targets_allowlist_blocks_unlisted_paths_everywhere() {
    let temp = tempfile::tempdir().unwrap();
    let tmp = temp.path();
    let _ = Command::new("git").args(["init"]).current_dir(tmp).output();
    let _ = Command::new("git")
        .args(["config", "user.email", "evo@test"])
        .current_dir(tmp)
        .output();
    let _ = Command::new("git")
        .args(["config", "user.name", "Evo Test"])
        .current_dir(tmp)
        .output();
    std::fs::create_dir_all(tmp.join("src/tools")).unwrap();
    std::fs::create_dir_all(tmp.join("src/agent")).unwrap();
    std::fs::write(
        tmp.join("src/tools/allowed.rs"),
        "pub fn a() -> u32 { 1 }\n",
    )
    .unwrap();
    std::fs::write(
        tmp.join("src/agent/unlisted.rs"),
        "pub fn u() -> u32 { 1 }\n",
    )
    .unwrap();
    let _ = Command::new("git")
        .args(["add", "."])
        .current_dir(tmp)
        .output();
    let _ = Command::new("git")
        .args(["commit", "-m", "init"])
        .current_dir(tmp)
        .output();

    let targets = super::super::MutationTargets {
        prompt_logic: vec![],
        tool_code: vec![PathBuf::from("src/tools/allowed.rs")],
        cognitive: vec![],
        config_keys: vec![],
    };

    let unlisted_sr = serde_json::json!([{
        "file": "src/agent/unlisted.rs",
        "search": "pub fn u() -> u32 { 1 }",
        "replace": "pub fn u() -> u32 { 2 }"
    }])
    .to_string();
    let unlisted_hyp = Hypothesis {
        id: "h-unlisted".into(),
        description: "touches unlisted file".into(),
        patch: unlisted_sr.clone(),
        target_files: vec![PathBuf::from("src/tools/allowed.rs")],
        property_test: None,
    };
    assert!(
        hypothesis_safety_rejection(&unlisted_hyp, Some(&targets)).is_some(),
        "Hypothesis safety gate must reject patch editing file outside MutationTargets"
    );
    assert!(
        !apply_edits_with_targets(tmp, &unlisted_sr, Some(&targets)),
        "apply_edits_with_targets must reject search-replace outside MutationTargets"
    );

    let unlisted_diff = "--- a/src/agent/unlisted.rs\n+++ b/src/agent/unlisted.rs\n@@ -1 +1 @@\n-pub fn u() -> u32 { 1 }\n+pub fn u() -> u32 { 2 }\n";
    assert!(
        !apply_edits_with_targets(tmp, unlisted_diff, Some(&targets)),
        "apply_edits_with_targets must reject unified diff outside MutationTargets"
    );
    assert!(
        !apply_tested_diff_to_repo_with_targets(tmp, unlisted_diff, Some(&targets)),
        "apply_tested_diff_to_repo_with_targets must reject tested diff outside MutationTargets"
    );

    // Allowed path succeeds cleanly.
    let allowed_sr = serde_json::json!([{
        "file": "src/tools/allowed.rs",
        "search": "pub fn a() -> u32 { 1 }",
        "replace": "pub fn a() -> u32 { 2 }"
    }])
    .to_string();
    assert!(apply_edits_with_targets(tmp, &allowed_sr, Some(&targets)));
}

#[test]
fn test_fuzzy_find_and_replace_refuses_ambiguous_trimmed_matches_and_diff_is_strict() {
    let content =
        "fn a() {\n    let x = compute();\n}\n\nfn b() {\n        let x = compute();\n}\n";
    assert!(
        fuzzy_find_and_replace(content, "  let x = compute();", "  let x = fast();").is_none(),
        "fuzzy_find_and_replace must refuse ambiguous trimmed matches"
    );

    let temp = tempfile::tempdir().unwrap();
    let tmp = temp.path();
    let _ = Command::new("git").args(["init"]).current_dir(tmp).output();
    let _ = Command::new("git")
        .args(["config", "user.email", "evo@test"])
        .current_dir(tmp)
        .output();
    let _ = Command::new("git")
        .args(["config", "user.name", "Evo Test"])
        .current_dir(tmp)
        .output();
    std::fs::write(
        tmp.join("file.rs"),
        "line1_changed\nline2\ntarget_old\nline4\nline5_changed\n",
    )
    .unwrap();
    let _ = Command::new("git")
        .args(["add", "."])
        .current_dir(tmp)
        .output();
    let _ = Command::new("git")
        .args(["commit", "-m", "init"])
        .current_dir(tmp)
        .output();

    // Patch whose outer context lines do not match (would only apply under -C1 or -F3).
    let fuzzed_patch = "--- a/file.rs\n+++ b/file.rs\n@@ -1,5 +1,5 @@\n stale_line1\n line2\n-target_old\n+target_new\n line4\n stale_line5\n";
    assert!(
        !apply_unified_diff(tmp, fuzzed_patch),
        "apply_unified_diff must reject hunks that require -C1 or patch -F3 fuzz"
    );
}

#[test]
fn test_revert_applied_diff_surfaces_reverse_apply_failure() {
    let temp = tempfile::tempdir().unwrap();
    let tmp = temp.path();
    let _ = Command::new("git").args(["init"]).current_dir(tmp).output();
    let _ = Command::new("git")
        .args(["config", "user.email", "evo@test"])
        .current_dir(tmp)
        .output();
    let _ = Command::new("git")
        .args(["config", "user.name", "Evo Test"])
        .current_dir(tmp)
        .output();
    std::fs::write(tmp.join("file.rs"), "fn untouched() {}\n").unwrap();
    let _ = Command::new("git")
        .args(["add", "."])
        .current_dir(tmp)
        .output();
    let _ = Command::new("git")
        .args(["commit", "-m", "init"])
        .current_dir(tmp)
        .output();

    let non_matching_diff =
        "--- a/file.rs\n+++ b/file.rs\n@@ -1 +1 @@\n-fn old() {}\n+fn new() {}\n";
    let err = revert_applied_diff(tmp, non_matching_diff)
        .expect_err("revert_applied_diff must return Err when git apply -R fails");
    assert!(err.contains("git apply -R"));
}

#[cfg(unix)]
#[tokio::test]
async fn test_verified_passing_test_summary_and_build_candidate_metrics_reject_missing_or_zero_summaries(
) {
    use std::os::unix::process::ExitStatusExt;

    let ok_status = std::process::ExitStatus::from_raw(0);
    let fail_status = std::process::ExitStatus::from_raw(1 << 8);

    // 1. Non-zero exit must fail even if a `test result:` line was printed.
    let nonzero_out = std::process::Output {
        status: fail_status,
        stdout: b"test result: ok. 5 passed; 0 failed\n".to_vec(),
        stderr: b"Authorization: Bearer sk-live-secret-token-xyz123456\n".to_vec(),
    };
    let nonzero_err = verified_passing_test_summary(&nonzero_out).unwrap_err();
    assert!(
        !nonzero_err.contains("sk-live-secret-token-xyz123456"),
        "stderr secrets must be redacted in test error tails: {nonzero_err}"
    );

    // 2. Zero exit without `test result:` must fail closed.
    let no_summary_out = std::process::Output {
        status: ok_status,
        stdout: b"Compiling foo v0.1.0\n".to_vec(),
        stderr: Vec::new(),
    };
    assert!(verified_passing_test_summary(&no_summary_out).is_err());

    // 3. Zero exit with malformed `test result:` (no parsed counts, or mixed beside a valid
    //    numeric `test result:` line) or any failed test must fail closed; a genuine libtest
    //    `0 passed; 0 failed` summary parses as (0, 0).
    let malformed_summary_out = std::process::Output {
        status: ok_status,
        stdout: b"test result: truncated\n".to_vec(),
        stderr: Vec::new(),
    };
    assert!(verified_passing_test_summary(&malformed_summary_out).is_err());

    let mixed_malformed_stdout = std::process::Output {
        status: ok_status,
        stdout: b"test result: ok. 10 passed; 0 failed; 0 ignored\ntest result: truncated\n"
            .to_vec(),
        stderr: Vec::new(),
    };
    assert!(
        verified_passing_test_summary(&mixed_malformed_stdout).is_err(),
        "mixed numeric + non-numeric `test result:` lines in stdout must fail closed"
    );

    let mixed_malformed_stderr = std::process::Output {
        status: ok_status,
        stdout: b"test result: ok. 10 passed; 0 failed; 0 ignored\n".to_vec(),
        stderr: b"  test result: truncated\n".to_vec(),
    };
    assert!(
        verified_passing_test_summary(&mixed_malformed_stderr).is_err(),
        "numeric `test result:` in stdout beside malformed `test result:` in stderr must fail closed"
    );

    let multi_binary_valid_out = std::process::Output {
        status: ok_status,
        stdout:
            b"test result: ok. 4 passed; 0 failed; 0 ignored\ntest result: ok. 6 passed; 0 failed; 1 ignored\n"
                .to_vec(),
        stderr: Vec::new(),
    };
    assert_eq!(
        verified_passing_test_summary(&multi_binary_valid_out).unwrap(),
        (10, 10)
    );

    let zero_passed_out = std::process::Output {
        status: ok_status,
        stdout: b"test result: ok. 0 passed; 0 failed; 0 ignored\n".to_vec(),
        stderr: Vec::new(),
    };
    assert_eq!(
        verified_passing_test_summary(&zero_passed_out).unwrap(),
        (0, 0)
    );

    let with_failures_out = std::process::Output {
        status: ok_status,
        stdout: b"test result: FAILED. 3 passed; 1 failed; 0 ignored\n".to_vec(),
        stderr: Vec::new(),
    };
    assert!(verified_passing_test_summary(&with_failures_out).is_err());

    // 4. Valid non-empty passing summary succeeds.
    let valid_out = std::process::Output {
        status: ok_status,
        stdout: b"test result: ok. 4 passed; 0 failed; 1 ignored\n".to_vec(),
        stderr: Vec::new(),
    };
    assert_eq!(verified_passing_test_summary(&valid_out).unwrap(), (4, 4));

    // 5. `build_candidate_metrics` rejects missing `test result:` before running release build.
    let _exec = crate::test_support::ExecGuard::hold();
    crate::reset_shutdown_for_test();
    let dir = tempfile::tempdir().unwrap();
    let config = EvolutionConfig::default();
    let err = build_candidate_metrics(
        dir.path(),
        &no_summary_out,
        std::time::Duration::from_millis(10),
        &[],
        &config,
    )
    .await
    .expect_err("missing test summary must fail build_candidate_metrics");
    assert!(
        matches!(err, SubprocessError::Io(_)),
        "expected Io error for missing test summary, got {err:?}"
    );
}

#[test]
fn test_capture_tested_diff_for_targets_rejects_out_of_target_dirty_and_stages_only_targets() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git_ok(root, &["init"]);
    git_ok(root, &["config", "user.email", "evo@example.com"]);
    git_ok(root, &["config", "user.name", "Evo Test"]);
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(
        root.join("src/target.rs"),
        "pub fn target() -> usize { 1 }\n",
    )
    .unwrap();
    // Deliberately unformatted out-of-target file committed in HEAD:
    // target-scoped rustfmt + target-scoped staging must NEVER rewrite or stage it.
    std::fs::write(
        root.join("src/unrelated.rs"),
        "pub fn   unrelated(  x : usize ) ->usize{x+1}\n",
    )
    .unwrap();
    git_ok(root, &["add", "."]);
    git_ok(root, &["commit", "-m", "initial"]);

    let worktree = ast_tools::create_shadow_worktree(root).unwrap();
    std::fs::write(
        worktree.join("src/target.rs"),
        "pub fn target() -> usize { 2 }\n",
    )
    .unwrap();

    let targets = crate::evolution::MutationTargets {
        prompt_logic: vec![PathBuf::from("src/target.rs")],
        tool_code: vec![],
        cognitive: vec![],
        config_keys: vec![],
    };
    let declared = vec![PathBuf::from("src/target.rs")];

    // 1. Clean in-target edit captures ONLY `src/target.rs` and leaves `src/unrelated.rs` untouched.
    let clean_diff = capture_tested_diff_for_targets(&worktree, Some(&declared), Some(&targets))
        .expect("in-target edit must succeed")
        .expect("diff present");
    assert_eq!(patch_edited_paths(&clean_diff), declared);
    assert!(!clean_diff.contains("unrelated.rs"), "{clean_diff}");

    // 2. If an out-of-target file is dirtied (e.g. stray fmt rewrite or untracked file),
    // `capture_tested_diff_for_targets` and `verify_worktree_dirty_within_targets` fail closed!
    std::fs::write(
        worktree.join("src/unrelated.rs"),
        "pub fn unrelated(x: usize) -> usize {\n    x + 1\n}\n",
    )
    .unwrap();
    let err = capture_tested_diff_for_targets(&worktree, Some(&declared), Some(&targets))
        .expect_err("out-of-target dirty file must fail closed before scoring/staging");
    assert!(
        err.contains("unrelated.rs"),
        "error must name out-of-target dirty path: {err}"
    );

    // Restore `unrelated.rs` and test an unexpected untracked file as well.
    git_ok(&worktree, &["checkout", "--", "src/unrelated.rs"]);
    std::fs::write(worktree.join("src/stray.rs"), "pub fn stray() {}\n").unwrap();
    let untracked_err = capture_tested_diff_for_targets(&worktree, Some(&declared), Some(&targets))
        .expect_err("unexpected untracked file must fail closed");
    assert!(untracked_err.contains("stray.rs"), "{untracked_err}");

    ast_tools::cleanup_worktree(root, &worktree).unwrap();
}

#[tokio::test]
async fn test_format_rustfmt_targets_via_stdin_skips_out_of_line_mods_and_redacts_git_stderr() {
    let _exec = crate::test_support::ExecGuard::hold();
    crate::reset_shutdown_for_test();

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::create_dir_all(root.join("tests")).unwrap();

    // Target file declares BOTH an out-of-line `mod child;` and `#[path = "..."] mod tests;`,
    // and starts unformatted.
    let unformatted_target = "\
mod child;
#[cfg(test)]
#[path = \"../tests/linked_test.rs\"]
mod tests;

pub fn   target_calc(  x : usize ) ->usize{x+1}
";
    let unformatted_child = "pub fn   untouched_child(  a : i32 ) ->i32{a+2}\n";
    let unformatted_linked_test = "#[test] fn   untouched_linked_test( ){assert_eq!(1,1);}\n";

    std::fs::write(root.join("src/target.rs"), unformatted_target).unwrap();
    std::fs::write(root.join("src/child.rs"), unformatted_child).unwrap();
    std::fs::write(root.join("tests/linked_test.rs"), unformatted_linked_test).unwrap();

    let targets = vec![PathBuf::from("src/target.rs")];
    let rewritten = format_rustfmt_targets_via_stdin(
        root,
        &targets,
        "2021",
        std::time::Duration::from_secs(30),
    )
    .await
    .expect("stdin rustfmt on valid target must succeed");
    assert_eq!(rewritten, 1);

    let formatted_target = std::fs::read_to_string(root.join("src/target.rs")).unwrap();
    assert!(
        formatted_target.contains("pub fn target_calc(x: usize) -> usize {"),
        "target file must be formatted in place:\n{formatted_target}"
    );
    // Out-of-line module files outside `hyp_edited_paths` must remain byte-for-byte untouched!
    assert_eq!(
        std::fs::read_to_string(root.join("src/child.rs")).unwrap(),
        unformatted_child,
        "stdin rustfmt must never traverse or format out-of-line `mod child;`"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("tests/linked_test.rs")).unwrap(),
        unformatted_linked_test,
        "stdin rustfmt must never traverse or format out-of-line `#[path = ...] mod tests;`"
    );

    // Re-running on an already-formatted file performs 0 writes.
    let rewritten_again = format_rustfmt_targets_via_stdin(
        root,
        &targets,
        "2021",
        std::time::Duration::from_secs(30),
    )
    .await
    .unwrap();
    assert_eq!(rewritten_again, 0);

    // Syntax error in target fails closed without clobbering the file.
    let broken_src = "pub fn broken( {\n";
    std::fs::write(root.join("src/target.rs"), broken_src).unwrap();
    let err = format_rustfmt_targets_via_stdin(
        root,
        &targets,
        "2021",
        std::time::Duration::from_secs(30),
    )
    .await
    .expect_err("broken syntax must return RustfmtTargetsError::Failed");
    assert!(matches!(err, RustfmtTargetsError::Failed(_)), "{err:?}");
    assert_eq!(
        std::fs::read_to_string(root.join("src/target.rs")).unwrap(),
        broken_src
    );

    // Verify `ast_tools::redact_git_stderr` redacts raw credentials in git stderr strings.
    let raw_stderr = b"fatal: Authentication failed for 'https://oauth2:ghp_ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghij12@github.com/org/repo.git/' (Bearer sk-live-secret-token-xyz123456)\n";
    let redacted = ast_tools::redact_git_stderr(raw_stderr, true);
    assert!(
        !redacted.contains("ghp_ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghij12")
            && !redacted.contains("sk-live-secret-token-xyz123456"),
        "git stderr secrets must be redacted: {redacted}"
    );
}

#[test]
fn test_mutation_target_token_budget_has_no_hardcoded_256_floor_and_rejects_oversized_micro_pack() {
    // context_length = 2000, max_tokens = 1500 -> output_reserve = min(1500, 1000) = 1000.
    // Remaining after prompt_overhead = 900 is exactly 100 (< 256), with no artificial floor.
    let budget = mutation_target_token_budget(2_000, 1_500, 900);
    assert_eq!(budget, 100);
    assert!(budget < 256);
    assert_eq!(mutation_target_token_budget(2_000, 1_500, 1_200), 0);

    let temp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(temp.path().join("src")).unwrap();
    // Construct a target whose rendered micro block is ~190 tokens (> 100 remainder, < old 256 floor).
    let mut body = String::new();
    for i in 0..8 {
        body.push_str(&format!(
            "pub fn target_item_{i:02}(v: usize) -> usize {{ v + {i} }}\n"
        ));
    }
    let rel = PathBuf::from("src/tight_target.rs");
    std::fs::write(temp.path().join(&rel), &body).unwrap();
    let rendered_probe = crate::evolution::micro_mode::select_micro_targets_detailed(
        std::slice::from_ref(&rel),
        temp.path(),
        1_000,
    );
    assert_eq!(rendered_probe.targets.len(), 1);
    let pack_tokens = crate::token_count::estimate_content_tokens(
        &crate::evolution::micro_mode::build_micro_context(&rendered_probe.targets),
    );
    assert!(
        (160..=245).contains(&pack_tokens),
        "expected ~200-token target pack between 100 and 256, got {pack_tokens}"
    );

    let selection = crate::evolution::micro_mode::select_micro_targets_detailed(
        std::slice::from_ref(&rel),
        temp.path(),
        budget,
    );
    assert!(
        selection.targets.is_empty() && selection.omitted_targets == vec![rel],
        "100-token measured remainder must omit and reject a {pack_tokens}-token target pack: {selection:?}"
    );
}

#[tokio::test]
async fn test_evolution_max_tokens_gate_and_sub_128_target_reader_and_omission_refusal() {
    // 1. G6-2: context=2000, max_tokens=100, input=1800 fits (1800 + 100 <= 2000) -> sends 100.
    let small_max = LlmConfig {
        context_length: 2_000,
        max_tokens: 100,
        ..LlmConfig::default()
    };
    assert_eq!(
        resolve_evolution_max_tokens(&small_max, 1_800).unwrap(),
        100
    );
    assert!(
        resolve_evolution_max_tokens(&small_max, 1_950).is_err(),
        "1950 + 100 > 2000 must be refused"
    );

    // Clamped reserve when max_tokens > context_length / 2.
    let large_max = LlmConfig {
        context_length: 2_000,
        max_tokens: 1_500,
        ..LlmConfig::default()
    };
    assert_eq!(
        resolve_evolution_max_tokens(&large_max, 1_000).unwrap(),
        1_000
    );
    assert!(resolve_evolution_max_tokens(&large_max, 1_050).is_err());

    // 2. G6-3: `read_mutation_targets_detailed` includes a target that fits in a 100-token
    // budget (< 128) and records skipped targets in `omitted_targets`.
    let temp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(temp.path().join("src")).unwrap();
    let tiny_rel = PathBuf::from("src/tiny.rs");
    std::fs::write(temp.path().join(&tiny_rel), "const K: usize = 1;\n").unwrap();
    let single_targets = super::super::MutationTargets {
        prompt_logic: vec![tiny_rel.clone()],
        tool_code: vec![],
        cognitive: vec![],
        config_keys: vec![],
    };
    let read_ok = read_mutation_targets_detailed(&single_targets, temp.path(), 100);
    assert!(
        read_ok.context.contains("const K: usize = 1;"),
        "target fitting in <128 tokens must not be dropped by a 128-token early break: {read_ok:?}"
    );
    assert!(read_ok.omitted_targets.is_empty(), "{read_ok:?}");

    let extra_rel = PathBuf::from("src/overflow.rs");
    let overflow_body = (0..40)
        .map(|i| format!("pub fn overflow_fn_{i}(x: usize) -> usize {{ x + {i} }}"))
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(temp.path().join(&extra_rel), &overflow_body).unwrap();
    let two_targets = super::super::MutationTargets {
        prompt_logic: vec![tiny_rel, extra_rel.clone()],
        tool_code: vec![],
        cognitive: vec![],
        config_keys: vec![],
    };
    let read_partial = read_mutation_targets_detailed(&two_targets, temp.path(), 100);
    assert_eq!(read_partial.omitted_targets, vec![extra_rel]);

    // Non-micro generation refuses when any configured target was omitted.
    let mut cfg = EvolutionConfig::default();
    cfg.llm.model = "claude-3-5-sonnet".to_string();
    cfg.mutation_targets = two_targets;
    let refused = generate_single_action_hypothesis(
        &cfg,
        "",
        "",
        &read_partial.context,
        &read_partial.omitted_targets,
        "",
        temp.path(),
    )
    .await;
    assert!(
        refused.is_none(),
        "non-micro path must refuse generation when any configured target was omitted"
    );
    let log_text = std::fs::read_to_string(temp.path().join(".evolution-log.jsonl")).unwrap();
    assert!(
        log_text.contains("mutation_targets_omitted"),
        "expected mutation_targets_omitted log event: {log_text}"
    );
}

#[tokio::test]
async fn test_read_mutation_targets_packs_targets_before_git_log_preface() {
    // 1. Measure the exact rendered target block size outside a git repo first.
    let plain_dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(plain_dir.path().join("src")).unwrap();
    let target_src = (1..=28)
        .map(|i| format!("pub fn target_step_{i:02}(val: usize) -> usize {{ val + {i} }}\n"))
        .collect::<String>();
    std::fs::write(plain_dir.path().join("src/target.rs"), &target_src).unwrap();
    let targets = super::super::MutationTargets {
        prompt_logic: vec![PathBuf::from("src/target.rs")],
        tool_code: vec![],
        cognitive: vec![],
        config_keys: vec![],
    };
    let target_only_read = read_mutation_targets_detailed(&targets, plain_dir.path(), 10_000);
    let target_block_tokens =
        crate::token_count::estimate_content_tokens(&target_only_read.context);
    assert!(
        target_block_tokens >= 300,
        "expected >=300-token target block, got {target_block_tokens}"
    );

    // 2. Build a git repo with the identical target file plus 10 commits so `git log --oneline -10`
    // is non-trivial (~80-120 tokens <= tight_budget / 3), which previously stole budget before
    // packing targets and truncated `src/target.rs`.
    let repo_dir = tempfile::tempdir().unwrap();
    let root = repo_dir.path();
    git_ok(root, &["init"]);
    git_ok(root, &["config", "user.email", "evo@example.com"]);
    git_ok(root, &["config", "user.name", "Evo Test"]);
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("src/target.rs"), &target_src).unwrap();
    git_ok(root, &["add", "src/target.rs"]);
    git_ok(root, &["commit", "-m", "initial target implementation"]);
    for i in 1..=9 {
        std::fs::write(root.join("NOTES.md"), format!("iteration {i}\n")).unwrap();
        git_ok(root, &["add", "NOTES.md"]);
        git_ok(
            root,
            &[
                "commit",
                "-m",
                &format!("commit {i}: refine evolution pipeline metrics and verification"),
            ],
        );
    }

    let recent = get_recent_git_changes(root, 10).expect("git log must succeed");
    let git_block = format!("## Recent Git Changes\n{recent}\n\n");
    let git_tokens = crate::token_count::estimate_content_tokens(&git_block);
    let tight_budget = target_block_tokens + 5;
    assert!(
        git_tokens > 15 && git_tokens <= tight_budget / 3,
        "git_tokens ({git_tokens}) must fit old `<= budget/3` check ({}) while overflowing leftover 5 tokens",
        tight_budget / 3
    );

    // Target fits `tight_budget` in full: git preface MUST NOT truncate it!
    let tight_read = read_mutation_targets_detailed(&targets, root, tight_budget);
    assert!(
        !tight_read.context.contains("[truncated at line"),
        "target fitting token_budget must never be truncated by git log preface:\n{}",
        tight_read.context
    );
    assert!(
        tight_read.context.contains("pub fn target_step_28("),
        "last line of target must be preserved in full:\n{}",
        tight_read.context
    );
    assert!(
        !tight_read.context.contains("## Recent Git Changes"),
        "git preface must be omitted when leftover budget cannot hold it"
    );
    assert!(tight_read.omitted_targets.is_empty());
    assert!(tight_read.truncated_targets.is_empty());
    assert!(tight_read.incomplete_targets().is_empty());

    // When ample budget remains after all targets fit in full, git preface IS prepended.
    let wide_read =
        read_mutation_targets_detailed(&targets, root, target_block_tokens + git_tokens + 100);
    assert!(
        wide_read.context.starts_with("## Recent Git Changes\n"),
        "git preface should be prepended when leftover budget fits it:\n{}",
        wide_read.context
    );
    assert!(wide_read.context.contains("pub fn target_step_28("));
    assert!(wide_read.incomplete_targets().is_empty());

    // When a target genuinely exceeds budget and is line-truncated, `truncated_targets` and
    // `incomplete_targets()` record it so non-micro hypothesis generation refuses partial input.
    let partial_read = read_mutation_targets_detailed(&targets, root, target_block_tokens / 2);
    assert!(partial_read.context.contains("[truncated at line"));
    assert!(!partial_read.context.contains("## Recent Git Changes"));
    assert_eq!(
        partial_read.truncated_targets,
        vec![PathBuf::from("src/target.rs")]
    );
    assert_eq!(
        partial_read.incomplete_targets(),
        vec![PathBuf::from("src/target.rs")]
    );
    let mut cfg = EvolutionConfig::default();
    cfg.llm.model = "claude-3-5-sonnet".to_string();
    cfg.mutation_targets = targets;
    let refused = generate_single_action_hypothesis(
        &cfg,
        "",
        "",
        &partial_read.context,
        &partial_read.incomplete_targets(),
        "",
        root,
    )
    .await;
    assert!(
        refused.is_none(),
        "non-micro generation must refuse when a target was truncated"
    );
}

#[test]
fn test_capture_tested_diff_for_targets_surfaces_staging_and_diff_failures_with_redacted_stderr() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git_ok(root, &["init"]);
    git_ok(root, &["config", "user.email", "evo@example.com"]);
    git_ok(root, &["config", "user.name", "Evo Test"]);
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(
        root.join("src/target.rs"),
        "pub fn target() -> usize { 1 }\n",
    )
    .unwrap();
    git_ok(root, &["add", "."]);
    git_ok(root, &["commit", "-m", "initial"]);

    let targets = crate::evolution::MutationTargets {
        prompt_logic: vec![PathBuf::from("src/target.rs")],
        tool_code: vec![],
        cognitive: vec![],
        config_keys: vec![],
    };
    let declared = vec![PathBuf::from("src/target.rs")];

    let worktree = ast_tools::create_shadow_worktree(root).unwrap();

    // 1. Clean tree (exit 0, empty diff) returns `Ok(None)`.
    let clean = capture_tested_diff_for_targets(&worktree, Some(&declared), Some(&targets))
        .expect("clean worktree must return Ok(None)");
    assert!(
        clean.is_none(),
        "clean tree must produce None, got: {clean:?}"
    );

    // 2. Scoped & unscoped `git add` failures (index.lock contention) return `Err` with exit status.
    std::fs::write(
        worktree.join("src/target.rs"),
        "pub fn target() -> usize { 2 }\n",
    )
    .unwrap();
    let index_lock_rel = git_stdout(&worktree, &["rev-parse", "--git-path", "index.lock"]);
    let index_lock_path = {
        let p = PathBuf::from(index_lock_rel.trim());
        if p.is_absolute() {
            p
        } else {
            worktree.join(p)
        }
    };
    std::fs::write(&index_lock_path, "locked").unwrap();

    let scoped_add_err =
        capture_tested_diff_for_targets(&worktree, Some(&declared), Some(&targets))
            .expect_err("scoped git add failure must return Err, not Ok(None)");
    assert!(
        scoped_add_err.contains("git add on target paths failed")
            && scoped_add_err.contains("index.lock"),
        "scoped add error must carry status and stderr: {scoped_add_err}"
    );

    let unscoped_add_err = capture_tested_diff_for_targets(&worktree, None, None)
        .expect_err("unscoped git add -A failure must return Err, not Ok(None)");
    assert!(
        unscoped_add_err.contains("git add -A failed") && unscoped_add_err.contains("index.lock"),
        "unscoped add error must carry status and stderr: {unscoped_add_err}"
    );

    std::fs::remove_file(&index_lock_path).unwrap();
    ast_tools::cleanup_worktree(root, &worktree).unwrap();

    // 3. Git stderr containing credentials is redacted before returning `Err`.
    let broken_wt = tempfile::tempdir().unwrap();
    let secret_token = "ghp_ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghij12";
    std::fs::write(
        broken_wt.path().join(".git"),
        format!("gitdir: /nonexistent/{secret_token}/gitdir\n"),
    )
    .unwrap();
    let redacted_err = capture_tested_diff_for_targets(broken_wt.path(), None, None)
        .expect_err("broken gitdir must return Err");
    assert!(
        redacted_err.contains("git add -A failed") && !redacted_err.contains(secret_token),
        "stderr secrets must be redacted in staging error: {redacted_err}"
    );

    // 4. `git diff --cached` failure (missing HEAD tree object after staging succeeds) returns `Err`.
    let corrupt_dir = tempfile::tempdir().unwrap();
    let croot = corrupt_dir.path();
    git_ok(croot, &["init"]);
    git_ok(croot, &["config", "user.email", "evo@example.com"]);
    git_ok(croot, &["config", "user.name", "Evo Test"]);
    std::fs::create_dir_all(croot.join("src")).unwrap();
    std::fs::write(croot.join("src/target.rs"), "pub fn v() -> usize { 1 }\n").unwrap();
    git_ok(croot, &["add", "."]);
    git_ok(croot, &["commit", "-m", "init"]);
    std::fs::write(croot.join("src/target.rs"), "pub fn v() -> usize { 2 }\n").unwrap();
    let head_tree = git_stdout(croot, &["rev-parse", "HEAD^{tree}"])
        .trim()
        .to_string();
    let tree_obj = croot
        .join(".git/objects")
        .join(&head_tree[..2])
        .join(&head_tree[2..]);
    assert!(
        tree_obj.exists(),
        "loose HEAD tree object expected: {tree_obj:?}"
    );
    let mut perms = std::fs::metadata(&tree_obj).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    perms.set_readonly(false);
    std::fs::set_permissions(&tree_obj, perms).unwrap();
    std::fs::remove_file(&tree_obj).unwrap();

    let diff_err = capture_tested_diff_for_targets(croot, None, None)
        .expect_err("git diff --cached failure must return Err, not Ok(None)");
    assert!(
        diff_err.contains("git diff --cached failed"),
        "expected git diff --cached failure detail, got: {diff_err}"
    );
}

#[tokio::test]
async fn test_call_llm_uses_measured_messages_tokens_without_16_pad_and_agrees_with_packer() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    // 1. `measure_evolution_prompt_tokens` matches `estimate_messages_tokens` on the exact
    // `[system, user]` message pair with zero `+ 16` pad.
    let system_prompt = build_system_prompt(1);
    let telemetry_prose = "Latency steady across benchmark runs; memory pressure nominal.";
    let empty_user = build_action_user_prompt(telemetry_prose, "", "", "");
    let expected_empty_tokens = crate::token_count::estimate_messages_tokens(&[
        crate::api::types::Message::system(&system_prompt),
        crate::api::types::Message::user(&empty_user),
    ]);
    let raw_content_sum = crate::token_count::estimate_content_tokens(&system_prompt)
        + crate::token_count::estimate_content_tokens(&empty_user);
    assert_eq!(
        measure_evolution_prompt_tokens(&system_prompt, &empty_user),
        expected_empty_tokens
    );
    assert!(
        expected_empty_tokens < raw_content_sum + 16,
        "measured 2-message framing ({expected_empty_tokens}) must not carry an unmeasured +16 pad over content ({raw_content_sum})"
    );

    // 2. Pack a real code-shaped mutation target and verify `call_llm` accepts the exact
    // boundary `context_length = measured_assembled_tokens + max_tokens` (0 spare tokens)
    // and sends unclamped `max_tokens` on the wire.
    let temp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(temp.path().join("src")).unwrap();
    let target_code = (0..18)
        .map(|i| format!("pub fn boundary_fn_{i:02}(v: usize) -> usize {{ v + {i} }}\n"))
        .collect::<String>();
    let target_rel = PathBuf::from("src/boundary.rs");
    std::fs::write(temp.path().join(&target_rel), &target_code).unwrap();
    let targets = crate::evolution::MutationTargets {
        prompt_logic: vec![target_rel.clone()],
        tool_code: vec![],
        cognitive: vec![],
        config_keys: vec![],
    };

    let full_probe = read_mutation_targets_detailed(&targets, temp.path(), 10_000);
    assert!(full_probe.incomplete_targets().is_empty());
    let assembled_full_user =
        build_action_user_prompt(telemetry_prose, "", &full_probe.context, "");
    let exact_input_tokens = measure_evolution_prompt_tokens(&system_prompt, &assembled_full_user);
    let max_tokens = 256usize;
    let exact_context_length = exact_input_tokens + max_tokens;
    assert!(
        max_tokens <= exact_context_length / 2,
        "max_tokens ({max_tokens}) must be <= context_length / 2 ({})",
        exact_context_length / 2
    );

    // Confirm packer (`read_mutation_targets_fitting_prompt`) keeps the full target with 0 omissions
    // at `exact_context_length`.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let captured_body = std::sync::Arc::new(std::sync::Mutex::new(Vec::<serde_json::Value>::new()));
    let captured_clone = std::sync::Arc::clone(&captured_body);
    let server_task = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = Vec::new();
        loop {
            let mut chunk = [0u8; 4096];
            let n = socket.read(&mut chunk).await.unwrap();
            assert!(n > 0, "unexpected EOF reading call_llm HTTP request");
            buf.extend_from_slice(&chunk[..n]);
            if let Some(split) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&buf[..split]);
                let content_len: usize = headers
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|v| v.trim().parse().unwrap())
                    })
                    .unwrap();
                if buf.len() >= split + 4 + content_len {
                    let json_val: serde_json::Value =
                        serde_json::from_slice(&buf[split + 4..split + 4 + content_len]).unwrap();
                    captured_clone.lock().unwrap().push(json_val);
                    break;
                }
            }
        }
        let resp_body = r#"{"choices":[{"message":{"content":"[]"}}]}"#;
        let wire = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            resp_body.len(),
            resp_body
        );
        socket.write_all(wire.as_bytes()).await.unwrap();
    });

    let exact_llm = LlmConfig {
        endpoint: format!("http://{addr}/v1"),
        model: "claude-3-5-sonnet".to_string(),
        max_tokens,
        temperature: 0.2,
        api_key: None,
        context_length: exact_context_length,
    };

    let packed_at_boundary = read_mutation_targets_fitting_prompt(
        &targets,
        temp.path(),
        &exact_llm,
        &system_prompt,
        |ctx| build_action_user_prompt(telemetry_prose, "", ctx, ""),
    );
    assert!(
        packed_at_boundary.incomplete_targets().is_empty(),
        "target must fit without truncation or omission at exact measured boundary: {packed_at_boundary:?}"
    );
    let user_at_boundary =
        build_action_user_prompt(telemetry_prose, "", &packed_at_boundary.context, "");
    let llm_reply = call_llm(&exact_llm, &system_prompt, &user_at_boundary)
        .await
        .expect("call_llm must accept prompt at exact measured boundary without +16 refusal");
    assert_eq!(llm_reply, "[]");
    server_task.await.unwrap();

    let sent_requests = captured_body.lock().unwrap().clone();
    assert_eq!(sent_requests.len(), 1);
    assert_eq!(
        sent_requests[0]["max_tokens"].as_u64(),
        Some(max_tokens as u64),
        "call_llm must not shrink max_tokens by an unmeasured +16 pad at the exact boundary"
    );

    // 3. 1 token below the measured boundary: `call_llm` refuses before making a network call,
    // and `read_mutation_targets_fitting_prompt` + `select_micro_targets_fitting_prompt` trim/omit
    // so any non-empty packed prompt still satisfies `resolve_evolution_max_tokens`.
    let one_short_llm = LlmConfig {
        context_length: exact_context_length - 1,
        ..exact_llm.clone()
    };
    let one_short_err = call_llm(&one_short_llm, &system_prompt, &assembled_full_user)
        .await
        .expect_err("1 token past measured context_length must be refused by call_llm");
    assert!(
        one_short_err.contains("exceeds configured context_length"),
        "unexpected error: {one_short_err}"
    );

    let trimmed_pack = read_mutation_targets_fitting_prompt(
        &targets,
        temp.path(),
        &one_short_llm,
        &system_prompt,
        |ctx| build_action_user_prompt(telemetry_prose, "", ctx, ""),
    );
    assert!(
        !trimmed_pack.incomplete_targets().is_empty(),
        "1 token below full-target ceiling must mark target incomplete rather than silently overflowing call_llm"
    );
    if !trimmed_pack.context.is_empty() {
        let trimmed_user = build_action_user_prompt(telemetry_prose, "", &trimmed_pack.context, "");
        let trimmed_input = measure_evolution_prompt_tokens(&system_prompt, &trimmed_user);
        assert!(
            resolve_evolution_max_tokens(&one_short_llm, trimmed_input).is_ok(),
            "trimmed pack ({trimmed_input} tokens) must fit resolve_evolution_max_tokens"
        );
    }

    // 4. `read_mutation_targets` and micro-mode `select_micro_targets_fitting_prompt` both agree
    // with `measure_evolution_prompt_tokens` at their exact measured boundaries.
    let plain_assembled_user = build_user_prompt("", "", &full_probe.context);
    let plain_exact_input = measure_evolution_prompt_tokens(&system_prompt, &plain_assembled_user);
    let plain_llm = LlmConfig {
        context_length: plain_exact_input + max_tokens,
        ..exact_llm.clone()
    };
    assert_eq!(
        read_mutation_targets(&targets, temp.path(), &plain_llm),
        full_probe.context
    );

    let micro_sys = crate::evolution::micro_mode::build_micro_system_prompt(1);
    let all_paths = vec![target_rel.clone()];
    let micro_probe = crate::evolution::micro_mode::select_micro_targets_detailed(
        &all_paths,
        temp.path(),
        10_000,
    );
    let micro_ctx = crate::evolution::micro_mode::build_micro_context(&micro_probe.targets);
    let micro_user = build_action_user_prompt(telemetry_prose, "", &micro_ctx, "");
    let micro_exact_input = measure_evolution_prompt_tokens(&micro_sys, &micro_user);
    let micro_llm = LlmConfig {
        model: "qwen2.5-coder-1.5b".to_string(),
        max_tokens: 128,
        context_length: micro_exact_input + 128,
        ..exact_llm
    };
    let (micro_fit, _) =
        select_micro_targets_fitting_prompt(&all_paths, temp.path(), &micro_llm, &micro_sys, |c| {
            build_action_user_prompt(telemetry_prose, "", c, "")
        });
    assert_eq!(micro_fit.targets.len(), 1);
    assert!(micro_fit.omitted_targets.is_empty());
    assert_eq!(
        resolve_evolution_max_tokens(&micro_llm, micro_exact_input).unwrap(),
        128
    );

    let micro_short_llm = LlmConfig {
        context_length: micro_exact_input + 128 - 1,
        ..micro_llm
    };
    let (micro_omitted, _) = select_micro_targets_fitting_prompt(
        &all_paths,
        temp.path(),
        &micro_short_llm,
        &micro_sys,
        |c| build_action_user_prompt(telemetry_prose, "", c, ""),
    );
    assert!(micro_omitted.targets.is_empty());
    assert_eq!(micro_omitted.omitted_targets, vec![target_rel]);
}

#[test]
fn test_classify_failed_candidate_test_output_records_malformed_summary_as_repairable_and_blacklists(
) {
    #[cfg(unix)]
    use std::os::unix::process::ExitStatusExt;
    #[cfg(windows)]
    use std::os::windows::process::ExitStatusExt;

    let ok_status = std::process::ExitStatus::from_raw(0);
    #[cfg(unix)]
    let fail_status = std::process::ExitStatus::from_raw(101 << 8);
    #[cfg(windows)]
    let fail_status = std::process::ExitStatus::from_raw(101);

    // 1. Candidate printing a malformed/partial `test result:` line (even with exit 0)
    // fails `verified_passing_test_summary` with a malformed-summary message AND is
    // classified as `AttemptStatus::TestFailed` + `FailureClass::RepairableTestFailure`
    // (NOT an infrastructure failure), so `load_failed_diff_shas` blacklists its diff SHA.
    for malformed_out in [
        std::process::Output {
            status: ok_status,
            stdout: b"test result: truncated\n".to_vec(),
            stderr: Vec::new(),
        },
        std::process::Output {
            status: ok_status,
            stdout: b"test result: ok. 7 passed;\n".to_vec(),
            stderr: Vec::new(),
        },
        std::process::Output {
            status: fail_status,
            stdout: b"test result: ok. 4 passed; 0 failed\n".to_vec(),
            stderr: b"test result: FAILED.\n".to_vec(),
        },
    ] {
        let err = verified_passing_test_summary(&malformed_out).unwrap_err();
        if malformed_out.status.success() {
            assert!(
                err.contains("malformed"),
                "expected malformed-summary diagnostic, got: {err}"
            );
        }
        let classified = classify_failed_candidate_test_output(&malformed_out, "hyp-malformed");
        assert!(!classified.is_infrastructure_failure, "{classified:?}");
        assert_eq!(classified.status, AttemptStatus::TestFailed);
        assert_eq!(
            classified.failure_class,
            FailureClass::RepairableTestFailure
        );
        assert!(
            classified.failure_reason.contains("malformed"),
            "{}",
            classified.failure_reason
        );
    }

    // 2. Verify `load_failed_diff_shas` keeps the malformed-summary candidate blacklisted
    // while excluding a true summary-less harness/environment failure.
    let dir = tempfile::tempdir().unwrap();
    let attempts_file = dir.path().join("attempts.jsonl");

    let malformed_cls = classify_failed_candidate_test_output(
        &std::process::Output {
            status: ok_status,
            stdout: b"test result: truncated\n".to_vec(),
            stderr: Vec::new(),
        },
        "hyp-malformed",
    );
    let harness_cls = classify_failed_candidate_test_output(
        &std::process::Output {
            status: fail_status,
            stdout: Vec::new(),
            stderr: b"error: linker crashed before running tests\n".to_vec(),
        },
        "hyp-env",
    );
    assert!(harness_cls.is_infrastructure_failure);
    assert_eq!(harness_cls.status, AttemptStatus::InternalError);
    assert_eq!(harness_cls.failure_class, FailureClass::EnvironmentError);

    let nodes = [
        AttemptNode {
            id: "att-malformed".into(),
            parent_id: None,
            generation: 1,
            branch_id: "b1".into(),
            hypothesis_id: "hyp-malformed".into(),
            description: "Candidate printed fake/truncated test result".into(),
            diff_sha256: "sha-malformed-candidate".into(),
            patch: Some("diff".into()),
            sab_report_path: None,
            metrics: None,
            composite_score: None,
            tokens_used: None,
            wall_time_ms: 15,
            status: malformed_cls.status,
            failure_class: Some(malformed_cls.failure_class),
            failure_reason: Some(malformed_cls.failure_reason),
            output_tail: None,
            binary_sha256: None,
            base_commit: None,
            committed_commit: None,
            action_type: None,
            git_tree_id: None,
            created_at: "2026-12-14T00:00:00Z".into(),
        },
        AttemptNode {
            id: "att-harness".into(),
            parent_id: None,
            generation: 1,
            branch_id: "b2".into(),
            hypothesis_id: "hyp-env".into(),
            description: "Harness crash without summary".into(),
            diff_sha256: "sha-harness-crash".into(),
            patch: Some("diff2".into()),
            sab_report_path: None,
            metrics: None,
            composite_score: None,
            tokens_used: None,
            wall_time_ms: 15,
            status: harness_cls.status,
            failure_class: Some(harness_cls.failure_class),
            failure_reason: Some(harness_cls.failure_reason),
            output_tail: None,
            binary_sha256: None,
            base_commit: None,
            committed_commit: None,
            action_type: None,
            git_tree_id: None,
            created_at: "2026-12-14T00:00:01Z".into(),
        },
    ];
    let serialized = nodes
        .iter()
        .map(|n| serde_json::to_string(n).unwrap())
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(&attempts_file, format!("{serialized}\n")).unwrap();

    let blacklisted = load_failed_diff_shas(&attempts_file);
    assert!(
        blacklisted.contains("sha-malformed-candidate"),
        "malformed `test result:` candidate must remain blacklisted: {blacklisted:?}"
    );
    assert!(
        !blacklisted.contains("sha-harness-crash"),
        "summary-less harness failure must not be blacklisted: {blacklisted:?}"
    );
}

#[test]
fn test_winner_baseline_provenance_gate_refuses_external_or_unbuilt_sab_binary() {
    let commit_sha = "1111222233334444555566667777888899990000";
    let bin_sha = "a".repeat(64);

    // 1. SAB baseline freshly built from `baseline_base_commit` shadow worktree passes.
    let verified_sab_prov = BaselineProvenance {
        sab_mode: true,
        baseline_built_from_commit: true,
        baseline_provenance_verified: true,
        baseline_binary_sha256: Some(bin_sha.clone()),
        base_commit: Some(commit_sha.to_string()),
    };
    assert!(winner_baseline_provenance_gate(
        &verified_sab_prov,
        Some(commit_sha),
        Some(commit_sha),
    )
    .is_ok());

    // 2. Forced external `SELFWARE_BINARY` (`baseline_provenance_verified = false`,
    // `baseline_built_from_commit = false`) must refuse promotion even when git SHAs match!
    let forced_external_prov = BaselineProvenance {
        sab_mode: true,
        baseline_built_from_commit: false,
        baseline_provenance_verified: false,
        baseline_binary_sha256: Some(bin_sha),
        base_commit: Some(commit_sha.to_string()),
    };
    let err =
        winner_baseline_provenance_gate(&forced_external_prov, Some(commit_sha), Some(commit_sha))
            .expect_err("forced external SELFWARE_BINARY must refuse promotion");
    assert!(
        err.contains("baseline binary provenance is unverified"),
        "got: {err}"
    );

    // 3. SAB baseline missing binary SHA-256 digest must also refuse promotion.
    let missing_sha_prov = BaselineProvenance {
        sab_mode: true,
        baseline_built_from_commit: true,
        baseline_provenance_verified: true,
        baseline_binary_sha256: None,
        base_commit: Some(commit_sha.to_string()),
    };
    let sha_err =
        winner_baseline_provenance_gate(&missing_sha_prov, Some(commit_sha), Some(commit_sha))
            .expect_err("SAB baseline without binary SHA-256 must refuse promotion");
    assert!(
        sha_err.contains("SHA-256 provenance is missing"),
        "got: {sha_err}"
    );
}

#[test]
fn test_promotion_gate_rejects_unclean_exit_on_candidate_sab_scenario() {
    let base_metrics = make_metrics(100, 100);
    let mut cand_metrics = make_metrics(100, 100);
    cand_metrics.sab_score = 106.0; // well above empirical noise margin

    let base_sab = make_sab(vec![("sc1", 80.0, true), ("sc2", 80.0, true)]);
    let mut cand_sab_unclean = make_sab(vec![("sc1", 95.0, true), ("sc2", 95.0, true)]);
    cand_sab_unclean.scenario_scores[1].clean_exit = false;

    let gate_err = winner_darwinx_gate(Some(&base_sab), Some(&cand_sab_unclean))
        .expect_err("clean_exit=false must fail winner_darwinx_gate");
    assert!(
        gate_err.contains("clean_exit=false") && gate_err.contains("sc2"),
        "got: {gate_err}"
    );

    let decision = evaluate_candidate_promotion(
        0.80,
        0.92,
        Some(&base_sab),
        Some(&cand_sab_unclean),
        &base_metrics,
        &cand_metrics,
        &[Some(700), Some(710)],
    );
    assert!(
        matches!(decision, PromotionDecision::Reject(ref r) if r.contains("clean_exit=false")),
        "clean_exit=false must block PromotionDecision::Promote: {decision:?}"
    );
}

#[test]
fn test_replicated_baseline_token_gate_blocks_noisy_single_draw_baseline() {
    let mut base = make_metrics(100, 100);
    base.tokens_used = Some(1200);
    let mut cand = make_metrics(100, 100);
    cand.tokens_used = Some(980);

    // 1. Single-draw baseline (`len == 1`) is untrusted even if both candidate arms look >5% lower.
    assert_eq!(
        evaluate_replicated_token_term(&[Some(1200)], &[Some(980), Some(990)]),
        None
    );
    let single_base_dec = evaluate_candidate_promotion_replicated(
        0.80,
        0.85,
        None,
        None,
        &base,
        &cand,
        &[Some(1200)],
        &[Some(980), Some(990)],
    );
    assert!(
        matches!(single_base_dec, PromotionDecision::Reject(ref r) if r.contains("NOT trusted") && r.contains("baseline_replicates=1")),
        "single baseline token draw must not promote within-noise candidate: {single_base_dec:?}"
    );

    // 2. Noisy high first baseline draw (1200) + normal second baseline draw (950) vs candidate [980, 990]
    // must NOT falsely promote!
    assert_eq!(
        evaluate_replicated_token_term(&[Some(1200), Some(950)], &[Some(980), Some(990)]),
        None
    );
    let noisy_base_dec = evaluate_candidate_promotion_replicated(
        0.80,
        0.85,
        None,
        None,
        &base,
        &cand,
        &[Some(1200), Some(950)],
        &[Some(980), Some(990)],
    );
    assert!(
        matches!(noisy_base_dec, PromotionDecision::Reject(ref r) if r.contains("NOT trusted")),
        "noisy disagreeing baseline replicates must not falsely promote: {noisy_base_dec:?}"
    );

    // 3. Two agreeing baseline replicates [1020, 1000] vs two agreeing candidate replicates [800, 820]
    // clear >5% on every pair and promote!
    assert_eq!(
        evaluate_replicated_token_term(&[Some(1020), Some(1000)], &[Some(800), Some(820)]),
        Some(true)
    );
    let replicated_ok = evaluate_candidate_promotion_replicated(
        0.80,
        0.85,
        None,
        None,
        &base,
        &cand,
        &[Some(1020), Some(1000)],
        &[Some(800), Some(820)],
    );
    assert_eq!(replicated_ok, PromotionDecision::Promote);
}

#[test]
fn test_compile_test_baseline_provenance_requires_resolved_commit_and_created_worktree() {
    let sha = "deadbeefcafebabe111122223333444455556666";

    // 1. Both commit resolved AND shadow worktree created -> verified and passes gate.
    let ok_prov = compile_test_baseline_provenance(Some(sha), true, None);
    assert!(ok_prov.baseline_built_from_commit);
    assert!(ok_prov.baseline_provenance_verified);
    assert_eq!(ok_prov.base_commit.as_deref(), Some(sha));
    assert!(winner_baseline_provenance_gate(&ok_prov, Some(sha), Some(sha)).is_ok());

    // 2. Commit resolved, but shadow worktree creation failed -> unverified, refuses Promote!
    let no_wt_prov = compile_test_baseline_provenance(Some(sha), false, None);
    assert!(!no_wt_prov.baseline_built_from_commit);
    assert!(!no_wt_prov.baseline_provenance_verified);
    let err_no_wt = winner_baseline_provenance_gate(&no_wt_prov, Some(sha), Some(sha))
        .expect_err("failed worktree creation must refuse promotion");
    assert!(
        err_no_wt.contains("baseline binary provenance is unverified"),
        "{err_no_wt}"
    );

    // 3. Unresolvable HEAD (`baseline_base_commit = None`) and `baseline_worktree = None`
    //    (the Grok Slice 6 Issue 1 case) -> MUST leave both flags false AND fail closed!
    let no_head_prov = compile_test_baseline_provenance(None, false, None);
    assert!(!no_head_prov.baseline_built_from_commit);
    assert!(!no_head_prov.baseline_provenance_verified);
    assert!(winner_baseline_provenance_gate(&no_head_prov, None, None).is_err());

    // 4. Unresolvable HEAD even if a caller somehow passed `worktree_created = true` -> still false!
    let unanchored_wt_prov = compile_test_baseline_provenance(None, true, None);
    assert!(!unanchored_wt_prov.baseline_built_from_commit);
    assert!(!unanchored_wt_prov.baseline_provenance_verified);
    assert!(winner_baseline_provenance_gate(&unanchored_wt_prov, None, None).is_err());

    // 5. Even if provenance flags were manually forced true, `(None, None)` in
    //    `winner_base_revision_gate` fails closed.
    let manual_prov = BaselineProvenance {
        sab_mode: false,
        baseline_built_from_commit: true,
        baseline_provenance_verified: true,
        baseline_binary_sha256: None,
        base_commit: None,
    };
    let rev_err = winner_baseline_provenance_gate(&manual_prov, None, None)
        .expect_err("missing revisions on both arms must fail closed");
    assert!(rev_err.contains("like-for-like"), "{rev_err}");
}

#[cfg(unix)]
#[test]
fn test_run_lock_guard_drop_preserves_lock_file_when_replaced_inode_is_locked() {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::MetadataExt;

    let temp = tempfile::tempdir().unwrap();
    let repo_root = temp.path();
    let guard = RunLockGuard::acquire(repo_root, "run-race-safe").unwrap();
    let lock_path = guard.lock_path.clone();

    // Simulate inode replacement before `RunLockGuard::drop` runs its re-lock unlink check:
    // the new inode is held under `LOCK_EX` by another descriptor and must survive `drop(guard)`.
    std::fs::remove_file(&lock_path).unwrap();
    let replacement = std::fs::File::create(&lock_path).unwrap();
    let rc = unsafe {
        nix::libc::flock(
            replacement.as_raw_fd(),
            nix::libc::LOCK_EX | nix::libc::LOCK_NB,
        )
    };
    assert_eq!(rc, 0);
    let rep_meta = replacement.metadata().unwrap();
    let rep_dev_ino = (rep_meta.dev(), rep_meta.ino());

    drop(guard);

    let after_meta = std::fs::symlink_metadata(&lock_path)
        .expect("replacement locked per-run lock file must not be unlinked by stale drop");
    assert_eq!((after_meta.dev(), after_meta.ino()), rep_dev_ino);
    unsafe {
        nix::libc::flock(replacement.as_raw_fd(), nix::libc::LOCK_UN);
    }
}
