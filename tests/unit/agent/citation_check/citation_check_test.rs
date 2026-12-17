use super::*;
use std::fs;

/// A workspace with a few real files at known lines.
fn workspace() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    let src = dir.path().join("src/agent");
    fs::create_dir_all(&src).unwrap();
    let mut lib = String::new();
    for n in 1..=40 {
        match n {
            10 => lib.push_str("pub fn alpha_helper() -> u32 {\n"),
            25 => lib.push_str("pub struct BetaState {\n"),
            _ => lib.push_str(&format!("// line {n}\n")),
        }
    }
    fs::write(src.join("widget.rs"), lib).unwrap();
    fs::write(dir.path().join("README.md"), "# title\nsecond\nthird\n").unwrap();
    dir
}

fn cite(path: &str, start: usize, end: usize, symbol: Option<&str>) -> Citation {
    Citation {
        path: path.to_string(),
        start,
        end,
        symbol: symbol.map(str::to_string),
        quote: None,
    }
}

// ── parser ───────────────────────────────────────────────────────────────

#[test]
fn parses_line_range_hash_and_dash_forms() {
    let text = "See src/a.rs:12 and `b.rs:3-9`, also c.py:4–7 (en dash), \
                d.go:5—6, docs/e.md#L8 and f.ts#L2-L4.";
    let got = parse_citations(text);
    assert_eq!(
        got,
        vec![
            cite("src/a.rs", 12, 12, None),
            cite("b.rs", 3, 9, None),
            cite("c.py", 4, 7, None),
            cite("d.go", 5, 6, None),
            cite("docs/e.md", 8, 8, None),
            cite("f.ts", 2, 4, None),
        ]
    );
}

#[test]
fn parses_symbol_next_to_citation() {
    let text = "Tested by `check_id_preserves` (`verification_scope.rs:1046-1078`) and \
                `second_test` at tests/x_test.rs:80. The `AgentDecision` enum \
                (`turn_artifacts.rs:22-36`: …), `MAX_LEN = 16_384` (`last_tool.rs:12`), \
                `FailureKind::Unknown` (`failure_mode.rs:99`), `render()` (`scope.rs:850-884`).";
    let got = parse_citations(text);
    let syms: Vec<(String, Option<String>)> = got
        .iter()
        .map(|c| (c.path.clone(), c.symbol.clone()))
        .collect();
    assert_eq!(
        syms,
        vec![
            (
                "verification_scope.rs".into(),
                Some("check_id_preserves".into())
            ),
            ("tests/x_test.rs".into(), Some("second_test".into())),
            ("turn_artifacts.rs".into(), Some("AgentDecision".into())),
            ("last_tool.rs".into(), Some("MAX_LEN".into())),
            ("failure_mode.rs".into(), Some("Unknown".into())),
            ("scope.rs".into(), Some("render".into())),
        ]
    );
}

#[test]
fn prose_and_expressions_name_no_symbol() {
    // A phrase / expression in a code span is not a checkable identifier,
    // and a code span separated from the citation by prose is not attached.
    let got = parse_citations(
        "the rule `blocked>=2 && x` (`f.rs:4`); run `cargo test --lib` (`g.rs:5`); \
         `far_away` is discussed later in text (`h.rs:6`)",
    );
    assert!(got.iter().all(|c| c.symbol.is_none()), "{got:?}");

    // Suffix shorthand and format strings (both seen in the evidence answer).
    let got = parse_citations(
        "`render_turn_decision_kv`/`_no_detail` (`progress_test.rs:44-72`); writes \
         `turn_{step:04}.json` (`turn_artifacts.rs:245`)",
    );
    assert_eq!(got.len(), 2);
    assert!(got.iter().all(|c| c.symbol.is_none()), "{got:?}");
}

#[test]
fn urls_hosts_and_non_citations_are_ignored() {
    let got = parse_citations(
        "https://example.com/src/a.rs:12 localhost:8080 example.com:443 12:30 \
         version 1.2.3 lines 1340-1400 foo.rs without line",
    );
    assert!(got.is_empty(), "{got:?}");
}

#[test]
fn duplicate_citations_are_counted_once() {
    let got = parse_citations("`a_fn` (`x.rs:1`) ... again `a_fn` (`x.rs:1`) and x.rs:1");
    assert_eq!(got.len(), 2, "{got:?}"); // with symbol, and bare
}

// ── verification verdicts ───────────────────────────────────────────────

#[test]
fn verified_wrong_line_missing_out_of_range_and_symbol_missing() {
    let ws = workspace();
    let mut r = CitationResolver::new(ws.path());

    // Verified: symbol at line 10, cited 9-12.
    assert_eq!(
        r.check(&cite("src/agent/widget.rs", 9, 12, Some("alpha_helper"))),
        CitationVerdict::Verified {
            file: "src/agent/widget.rs".into()
        }
    );
    // Within tolerance (cited 13, actual 10: 3 lines off).
    assert!(matches!(
        r.check(&cite("src/agent/widget.rs", 13, 13, Some("alpha_helper"))),
        CitationVerdict::Verified { .. }
    ));
    // Symbol moved: cited 30-35, actually at 10.
    assert_eq!(
        r.check(&cite("src/agent/widget.rs", 30, 35, Some("alpha_helper"))),
        CitationVerdict::WrongLine {
            file: "src/agent/widget.rs".into(),
            actual_line: 10
        }
    );
    // Missing file.
    assert_eq!(
        r.check(&cite("src/agent/nope.rs", 1, 2, Some("alpha_helper"))),
        CitationVerdict::MissingFile
    );
    // Out of range (file has 40 lines) and malformed range.
    assert_eq!(
        r.check(&cite("src/agent/widget.rs", 38, 90, None)),
        CitationVerdict::OutOfRange {
            file: "src/agent/widget.rs".into(),
            line_count: 40
        }
    );
    assert!(matches!(
        r.check(&cite("src/agent/widget.rs", 0, 0, None)),
        CitationVerdict::OutOfRange { .. }
    ));
    // Symbol not in the file at all.
    assert_eq!(
        r.check(&cite("src/agent/widget.rs", 1, 5, Some("gamma_missing"))),
        CitationVerdict::SymbolNotFound {
            file: "src/agent/widget.rs".into()
        }
    );
    // Range exists, no symbol: the location is checked, the content is not
    // (location-only — never counted as verified).
    assert_eq!(
        r.check(&cite("README.md", 1, 2, None)),
        CitationVerdict::LocationVerified {
            file: "README.md".into()
        }
    );
}

#[test]
fn bare_file_name_resolves_by_suffix() {
    let ws = workspace();
    let mut r = CitationResolver::new(ws.path());
    assert_eq!(
        r.check(&cite("widget.rs", 25, 25, Some("BetaState"))),
        CitationVerdict::Verified {
            file: "src/agent/widget.rs".into()
        }
    );
    assert_eq!(
        r.check(&cite("agent/widget.rs", 1, 3, Some("BetaState"))),
        CitationVerdict::WrongLine {
            file: "src/agent/widget.rs".into(),
            actual_line: 25
        }
    );
}

#[test]
fn ambiguous_bare_name_is_unverifiable_unless_the_text_names_the_path() {
    let ws = workspace();
    let other = ws.path().join("tests");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("widget.rs"), "one\ntwo\n").unwrap();

    let mut r = CitationResolver::new(ws.path());
    let report = r.verify_text("`BetaState` (`widget.rs:1-2`)", ANSWER_SOURCE);
    assert_eq!(report.unverifiable, 1, "{report:?}");
    assert_eq!(report.problem_count(), 0);

    // Naming the full path elsewhere in the answer disambiguates.
    let report = r.verify_text(
        "Area: src/agent/widget.rs. `BetaState` (`widget.rs:1-2`)",
        ANSWER_SOURCE,
    );
    assert_eq!(report.wrong_line.len(), 1, "{report:?}");
}

#[test]
fn locate_symbol_prefers_the_definition() {
    let lines: Vec<String> = ["call foo_bar();", "", "fn foo_bar() {", "}"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    assert_eq!(locate_symbol(&lines, "foo_bar"), Some(3));
    assert_eq!(locate_symbol(&lines, "foo"), None, "whole words only");
}

#[test]
fn report_counts_and_grounding_line() {
    let ws = workspace();
    let mut r = CitationResolver::new(ws.path());
    let report = r.verify_text(
        "`alpha_helper` (`widget.rs:10`), `BetaState` (`widget.rs:3`), \
         `x_fn` (`gone.rs:1`), `widget.rs:99`, `README.md:2`",
        ANSWER_SOURCE,
    );
    assert_eq!(report.total, 5);
    assert_eq!(report.verified, 1);
    assert_eq!(report.wrong_line.len(), 1);
    assert_eq!(report.missing_file.len(), 1);
    assert_eq!(report.out_of_range.len(), 1);
    assert_eq!(report.location_verified, 1, "README.md:2 exists");
    assert_eq!(report.unverifiable, 0);
    assert_eq!(report.problem_count(), 3);

    let status = GroundingStatus::from_report(&report, 2, vec![]);
    assert_eq!(status.unverified_count(), 3);
    assert_eq!(
        status.grounding_line(),
        "Grounding: 5 checked: 1 verified, 1 location-only (line exists, content not checked), 3 wrong"
    );
    assert_eq!(
        status.unverified_note(),
        "citations: 3 of 5 could not be verified (3 wrong); 1 location-only (line exists, content not checked)"
    );
    assert!(status.problems[0].contains("but found at src/agent/widget.rs:25"));
}

#[test]
fn deliverable_paths_are_doc_like_only() {
    assert!(is_deliverable_path("REVIEW.md"));
    assert!(is_deliverable_path("out/notes.TXT"));
    assert!(!is_deliverable_path("src/lib.rs"));
    assert!(!is_deliverable_path("Makefile"));
}

// ── the evidence case (context-validation run 2026-09-24) ───────────────

/// A workspace laid out like the reviewed checkout, holding fixture copies
/// (at checkout 686810b2) of the two files the wrong citations point into.
fn evidence_workspace() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    let scope = dir.path().join("src/agent");
    let fm = dir.path().join("tests/unit/agent/failure_mode");
    fs::create_dir_all(&scope).unwrap();
    fs::create_dir_all(&fm).unwrap();
    fs::write(
        scope.join("verification_scope.rs"),
        include_str!("fixtures/verification_scope.rs.txt"),
    )
    .unwrap();
    fs::write(
        fm.join("failure_mode_test.rs"),
        include_str!("fixtures/failure_mode_test.rs.txt"),
    )
    .unwrap();
    dir
}

#[test]
fn evidence_review_answer_is_flagged_with_the_actual_lines() {
    let ws = evidence_workspace();
    let answer = include_str!("fixtures/review_answer_350000.md");
    let mut r = CitationResolver::new(ws.path());
    let report = r.verify_text(answer, ANSWER_SOURCE);

    let wrong = |sym: &str| {
        report
            .wrong_line
            .iter()
            .find(|c| c.citation.symbol.as_deref() == Some(sym))
            .unwrap_or_else(|| panic!("{sym} not flagged: {:#?}", report.wrong_line))
            .clone()
    };
    let a = wrong("check_id_preserves_test_selectors_and_drops_flags");
    assert_eq!((a.citation.start, a.citation.end), (1046, 1078));
    assert_eq!(
        a.verdict,
        CitationVerdict::WrongLine {
            file: "src/agent/verification_scope.rs".into(),
            actual_line: 493
        }
    );
    let b = wrong("check_id_keeps_every_subset_selector_and_strips_redirections");
    assert_eq!((b.citation.start, b.citation.end), (1080, 1110));
    assert_eq!(
        b.verdict,
        CitationVerdict::WrongLine {
            file: "src/agent/verification_scope.rs".into(),
            actual_line: 556
        }
    );
    let c = wrong("scattered_safety_blocks_do_not_relabel_a_real_timeout");
    assert_eq!((c.citation.start, c.citation.end), (300, 326));
    assert_eq!(
        c.verdict,
        CitationVerdict::WrongLine {
            file: "tests/unit/agent/failure_mode/failure_mode_test.rs".into(),
            actual_line: 475
        }
    );
    // The directive names the correction the model must make.
    let directive = correction_directive(&report, 1);
    assert!(directive.contains(
        "`check_id_preserves_test_selectors_and_drops_flags` cited at \
         verification_scope.rs:1046-1078 but found at src/agent/verification_scope.rs:493"
    ));
    // And points at file_read's line-number prefixes instead of counting.
    assert!(
        directive.contains("take the number from a ranged read, or pass line_numbers: true"),
        "{directive}"
    );
    assert!(report.problem_count() > 0);
}

// ── gate: bounded correction rounds, then an explicit warning ───────────

async fn gate_agent(root: &Path) -> crate::agent::Agent {
    let mut config = crate::config::Config::default();
    config.agent.min_completion_steps = 0;
    let mut agent = crate::agent::Agent::new(config)
        .await
        .expect("agent should build");
    agent
        .tools
        .set_workspace_root(crate::tools::workspace_root::WorkspaceRoot::fixed(root));
    agent.task_is_read_only = true;
    agent.current_task_context =
        "Review src/agent and report findings. Do not edit files.".to_string();
    agent.current_checkpoint = Some(crate::checkpoint::TaskCheckpoint::new(
        "cite".to_string(),
        "Review src/agent and report findings. Do not edit files.".to_string(),
    ));
    agent
}

fn answer(agent: &mut crate::agent::Agent, step: usize, text: &str) {
    agent.loop_control.restore_progress(step, step);
    agent
        .messages
        .push(crate::api::types::Message::assistant(text.to_string()));
}

const WRONG_ANSWER: &str = "Findings: `alpha_helper` (`src/agent/widget.rs:30-35`) \
    returns a u32; `BetaState` (`widget.rs:25`) holds state.";
const FIXED_ANSWER: &str = "Findings: `alpha_helper` (`src/agent/widget.rs:10`) \
    returns a u32; `BetaState` (`widget.rs:25`) holds state.";

/// A greeting answered on a read-only run printed
/// "[citations] 0 checked: 0 verified, …": no citations and no code report,
/// so the marker line says nothing. The status is still recorded.
#[tokio::test]
async fn greeting_gets_no_citation_marker_but_a_code_report_does() {
    let ws = workspace();
    let mut agent = gate_agent(ws.path()).await;
    agent.current_task_context = "hi".to_string();
    answer(
        &mut agent,
        1,
        "Hello! What would you like to work on today?",
    );
    assert_eq!(agent.citation_gate(true), None);
    let status = agent.grounding_status().expect("status still recorded");
    assert_eq!(status.total, 0);
    assert!(!status.code_report);
    assert!(!status.marker_is_informative(), "greeting: no marker line");

    // A review about this workspace with no citations keeps its marker
    // (it is the "none checkable" warning).
    let mut agent = gate_agent(ws.path()).await;
    answer(
        &mut agent,
        1,
        "The agent module looks fine overall; nothing stands out.",
    );
    agent.citation_gate(true);
    let status = agent.grounding_status().expect("status recorded");
    assert!(status.code_report);
    assert!(status.marker_is_informative());

    // Any citation keeps the marker.
    let mut agent = gate_agent(ws.path()).await;
    agent.current_task_context = "hi".to_string();
    answer(&mut agent, 1, FIXED_ANSWER);
    agent.citation_gate(true);
    assert!(agent
        .grounding_status()
        .expect("status recorded")
        .marker_is_informative());
}

#[tokio::test]
async fn gate_feeds_back_wrong_citations_and_accepts_the_fix() {
    let ws = workspace();
    let mut agent = gate_agent(ws.path()).await;
    answer(&mut agent, 1, WRONG_ANSWER);
    let directive = agent
        .citation_gate(true)
        .expect("wrong citation must block");
    assert!(directive.contains("CITATION CHECK"));
    assert!(directive.contains(
        "`alpha_helper` cited at src/agent/widget.rs:30-35 but found at src/agent/widget.rs:10"
    ));
    // Repeat probes in the same turn do not spend another round.
    assert!(agent.citation_gate(true).is_some());
    assert_eq!(agent.citation_gate.lock().unwrap().rejections, 1);

    answer(&mut agent, 2, FIXED_ANSWER);
    assert_eq!(agent.citation_gate(true), None);
    let status = agent.grounding_status().expect("status recorded");
    assert_eq!(
        (status.total, status.verified, status.problem_count()),
        (2, 2, 0)
    );
    assert_eq!(status.correction_rounds, 1);
}

#[tokio::test]
async fn gate_is_bounded_then_steps_aside_with_the_count_recorded() {
    let ws = workspace();
    let mut agent = gate_agent(ws.path()).await;
    for round in 1..=CITATION_GATE_REJECTION_BOUND {
        answer(&mut agent, round, WRONG_ANSWER);
        assert!(
            agent.citation_gate(true).is_some(),
            "round {round} must still block"
        );
    }
    answer(&mut agent, CITATION_GATE_REJECTION_BOUND + 1, WRONG_ANSWER);
    assert_eq!(
        agent.citation_gate(true),
        None,
        "past the bound the gate steps aside"
    );
    let status = agent.grounding_status().expect("status recorded");
    assert_eq!(status.problem_count(), 1);
    assert_eq!(status.correction_rounds, CITATION_GATE_REJECTION_BOUND);
    assert_eq!(
        status.unverified_note(),
        "citations: 1 of 2 could not be verified (1 wrong)"
    );
    // Through the full completion gate as well: no further rejection.
    assert_eq!(agent.check_completion_gate().await, None);

    // The verdict is not a clean pass: the banner warns and names the count.
    let base = crate::agent::failure_mode::FailureMode {
        restored_files: Vec::new(),
        kind: crate::agent::failure_mode::FailureKind::NoChange,
        evidence: "completed naturally with 0 mutating tool calls".to_string(),
        advice: "-".to_string(),
    };
    let fm = crate::agent::failure_mode::with_citation_status(base, Some(&status));
    assert!(fm
        .evidence
        .contains("citations: 1 of 2 could not be verified"));
    let banner = fm.cli_banner();
    assert!(banner.starts_with("⚠️"), "{banner}");
    assert!(!banner.contains('✅'), "{banner}");

    // A new task starts clean.
    agent.reset_citation_gate();
    assert!(agent.grounding_status().is_none());
}

#[tokio::test]
async fn gate_checks_citations_in_deliverables_written_by_patch_apply() {
    // patch_apply embeds its targets in the diff; the deliverable list must
    // use the shared write-path helper, not a single `path` argument.
    let ws = workspace();
    let mut agent = gate_agent(ws.path()).await;
    fs::write(
        ws.path().join("REVIEW.md"),
        "# Review\n`BetaState` (`src/agent/widget.rs:2`) is the state.\n",
    )
    .unwrap();
    let diff = "--- /dev/null\n+++ b/REVIEW.md\n@@ -0,0 +1,2 @@\n+# Review\n+`BetaState` (`src/agent/widget.rs:2`) is the state.\n";
    agent
        .current_checkpoint
        .as_mut()
        .unwrap()
        .log_tool_call(crate::checkpoint::ToolCallLog {
            timestamp: chrono::Utc::now(),
            tool_name: "patch_apply".to_string(),
            arguments: serde_json::json!({ "diff": diff }).to_string(),
            result: Some("ok".to_string()),
            success: true,
            duration_ms: Some(1),
        });
    answer(&mut agent, 1, "Wrote the review to REVIEW.md.");
    let directive = agent
        .citation_gate(true)
        .expect("the patched deliverable's wrong citation blocks");
    assert!(directive.contains("[in REVIEW.md]"), "{directive}");
    let status = agent.grounding_status().unwrap();
    assert_eq!(status.checked_files, vec!["REVIEW.md".to_string()]);
}

#[tokio::test]
async fn gate_checks_citations_in_written_deliverables() {
    let ws = workspace();
    let mut agent = gate_agent(ws.path()).await;
    fs::write(
        ws.path().join("REVIEW.md"),
        "# Review\n`BetaState` (`src/agent/widget.rs:2`) is the state.\n",
    )
    .unwrap();
    agent
        .current_checkpoint
        .as_mut()
        .unwrap()
        .log_tool_call(crate::checkpoint::ToolCallLog {
            timestamp: chrono::Utc::now(),
            tool_name: "file_write".to_string(),
            arguments: serde_json::json!({"path": "REVIEW.md", "content": "..."}).to_string(),
            result: Some("ok".to_string()),
            success: true,
            duration_ms: Some(1),
        });
    answer(&mut agent, 1, "Wrote the review to REVIEW.md.");
    let directive = agent
        .citation_gate(true)
        .expect("the deliverable's wrong citation blocks");
    assert!(directive.contains("found at src/agent/widget.rs:25 [in REVIEW.md]"));
    let status = agent.grounding_status().unwrap();
    assert_eq!(status.checked_files, vec!["REVIEW.md".to_string()]);
}

#[tokio::test]
async fn gate_ignores_uncited_mutation_answers_but_labels_read_only_ones() {
    let ws = workspace();
    let mut agent = gate_agent(ws.path()).await;
    answer(
        &mut agent,
        1,
        "Done: the helper now returns early on empty input.",
    );
    assert_eq!(agent.citation_gate(false), None);
    assert!(agent.grounding_status().is_none());

    answer(&mut agent, 2, "The module looks fine; nothing to report.");
    assert_eq!(agent.citation_gate(true), None);
    let status = agent
        .grounding_status()
        .expect("read-only answer is labelled");
    assert_eq!(status.total, 0);
    assert!(status.grounding_line().contains("no path:line citations"));
}

// ── confinement: citations never read outside the workspace/policy ──────

/// `<base>/workspace` holding `inside.rs`, and a sibling `<base>/outside.rs`
/// the policy (allowed paths = the workspace) rejects — the external
/// review's probe layout.
fn confinement_fixture() -> (tempfile::TempDir, PathBuf, crate::config::SafetyConfig) {
    let base = tempfile::tempdir().expect("tempdir");
    let ws = base.path().join("workspace");
    fs::create_dir_all(ws.join("src")).unwrap();
    fs::write(
        base.path().join("outside.rs"),
        "pub fn outside_marker() {}\n",
    )
    .unwrap();
    fs::write(ws.join("inside.rs"), "pub fn inside_marker() {}\n").unwrap();
    fs::write(
        ws.join("src/deep.rs"),
        "// one\n// two\npub fn deep_marker() {}\n",
    )
    .unwrap();
    fs::write(ws.join("secret.rs"), "pub fn secret_marker() {}\n").unwrap();
    let policy = crate::config::SafetyConfig {
        allowed_paths: vec![format!("{}/**", ws.display())],
        denied_paths: vec!["**/secret.rs".to_string()],
        ..Default::default()
    };
    (base, ws, policy)
}

fn assert_refused_without_read(r: &CitationResolver, report: &CitationReport, label: &str) {
    assert_eq!(report.total, 1, "{label}: {report:?}");
    assert_eq!(report.verified, 0, "{label}: must not verify: {report:?}");
    assert_eq!(report.unverifiable, 1, "{label}: {report:?}");
    assert_eq!(
        report.problem_count(),
        0,
        "{label}: never missing_file/wrong_line: {report:?}"
    );
    // Nothing outside the canonical root was read into the cache.
    for (path, loaded) in &r.files {
        if matches!(loaded, Loaded::Lines(_)) {
            let real = fs::canonicalize(path).unwrap_or_else(|_| path.clone());
            assert!(
                real.starts_with(&r.root),
                "{label}: read {} outside the root",
                path.display()
            );
        }
    }
    // No feedback leaks: the correction directive lists no problem.
    let directive = correction_directive(report, 1);
    assert!(!directive.contains("outside.rs"), "{label}: {directive}");
    assert!(!directive.contains("found at"), "{label}: {directive}");
}

fn refused() -> CitationVerdict {
    CitationVerdict::Unverifiable {
        reason: OUTSIDE_POLICY_REASON.to_string(),
    }
}

#[test]
fn parent_absolute_and_symlink_escapes_are_unverifiable_and_unread() {
    let (base, ws, policy) = confinement_fixture();
    let outside = base.path().join("outside.rs");

    let mut r = CitationResolver::with_policy(&ws, &policy);
    let rep = r.verify_text("`outside_marker` (`../outside.rs:1`)", ANSWER_SOURCE);
    assert_refused_without_read(&r, &rep, "parent path");
    assert_eq!(
        r.check(&cite("../outside.rs", 1, 1, Some("outside_marker"))),
        refused()
    );

    // A missing file outside must not answer "no such file" either.
    let mut r = CitationResolver::with_policy(&ws, &policy);
    let rep = r.verify_text("`gone_marker` (`../gone.rs:1`)", ANSWER_SOURCE);
    assert_refused_without_read(&r, &rep, "missing outside");

    let mut r = CitationResolver::with_policy(&ws, &policy);
    let rep = r.verify_text(
        &format!("`outside_marker` (`{}:1`)", outside.display()),
        ANSWER_SOURCE,
    );
    assert_refused_without_read(&r, &rep, "absolute path");

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, ws.join("link.rs")).unwrap();
        std::os::unix::fs::symlink(base.path(), ws.join("linkdir")).unwrap();
        for text in [
            "`outside_marker` (`link.rs:1`)",
            "`outside_marker` (`linkdir/outside.rs:1`)",
            "`gone_marker` (`linkdir/gone.rs:1`)",
        ] {
            let mut r = CitationResolver::with_policy(&ws, &policy);
            let rep = r.verify_text(text, ANSWER_SOURCE);
            assert_refused_without_read(&r, &rep, text);
        }
        // The default policy (`./**`) confines the same way.
        let mut r = CitationResolver::new(&ws);
        let rep = r.verify_text("`outside_marker` (`link.rs:1`)", ANSWER_SOURCE);
        assert_refused_without_read(&r, &rep, "symlink, default policy");
        assert_eq!(
            r.check(&cite("link.rs", 1, 1, Some("outside_marker"))),
            refused()
        );
    }
}

#[cfg(unix)]
#[test]
fn suffix_index_excludes_symlinks_to_outside_targets() {
    let (base, ws, policy) = confinement_fixture();
    std::os::unix::fs::symlink(base.path().join("outside.rs"), ws.join("src/alias.rs")).unwrap();
    let mut r = CitationResolver::with_policy(&ws, &policy);
    // Bare name: not at the root, so only the suffix index could find it.
    let rep = r.verify_text("`outside_marker` (`alias.rs:1`)", ANSWER_SOURCE);
    assert_eq!(rep.verified, 0, "{rep:?}");
    assert!(
        r.index().iter().all(|p| !p.ends_with("alias.rs")),
        "symlink entered the suffix index"
    );
    assert!(r.files.values().all(|l| !matches!(
        l,
        Loaded::Lines(lines) if lines.iter().any(|x| x.contains("outside_marker"))
    )));
}

#[cfg(unix)]
#[test]
fn suffix_index_excludes_hard_links_but_an_exact_citation_remains_readable() {
    let (base, ws, policy) = confinement_fixture();
    let linked = ws.join("src/hard_alias.rs");
    std::fs::hard_link(base.path().join("outside.rs"), &linked).unwrap();

    let mut suffix = CitationResolver::with_policy(&ws, &policy);
    let report = suffix.verify_text("`outside_marker` (`hard_alias.rs:1`)", ANSWER_SOURCE);
    assert_eq!(report.verified, 0, "{report:?}");
    assert!(suffix
        .index()
        .iter()
        .all(|path| !path.ends_with("hard_alias.rs")));

    let mut exact = CitationResolver::with_policy(&ws, &policy);
    let report = exact.verify_text("`outside_marker` (`src/hard_alias.rs:1`)", ANSWER_SOURCE);
    assert_eq!((report.total, report.verified), (1, 0), "{report:?}");
    assert_eq!(report.unverifiable, 1, "{report:?}");
}

#[test]
fn denied_path_inside_the_workspace_is_unverifiable() {
    let (_base, ws, policy) = confinement_fixture();
    let mut r = CitationResolver::with_policy(&ws, &policy);
    let rep = r.verify_text("`secret_marker` (`secret.rs:1`)", ANSWER_SOURCE);
    assert_refused_without_read(&r, &rep, "denied path");
    assert!(r.files.values().all(|l| !matches!(l, Loaded::Lines(_))));
    assert_eq!(
        r.check(&cite("secret.rs", 1, 1, Some("secret_marker"))),
        refused()
    );
}

#[test]
fn legit_relative_absolute_inside_and_suffix_citations_still_verify() {
    let (_base, ws, policy) = confinement_fixture();
    let mut r = CitationResolver::with_policy(&ws, &policy);
    let rep = r.verify_text(
        &format!(
            "`inside_marker` (`inside.rs:1`), `deep_marker` (`src/deep.rs:3`), \
             `deep_marker` (`deep.rs:3`), `inside_marker` (`{}:1`), \
             `deep_marker` (`src/../src/deep.rs:3`)",
            ws.join("inside.rs").display()
        ),
        ANSWER_SOURCE,
    );
    assert_eq!((rep.total, rep.verified), (5, 5), "{rep:?}");
    // Wrong citations inside the workspace are still reported as such.
    let v = r.check(&cite("src/deep.rs", 1, 1, Some("inside_marker")));
    assert!(matches!(v, CitationVerdict::SymbolNotFound { .. }), "{v:?}");
    assert_eq!(
        r.check(&cite("src/nope.rs", 1, 1, Some("x"))),
        CitationVerdict::MissingFile
    );
}

/// Review P3: the note said "1 of 2 could not be verified" while two were
/// unverified (one wrong, one without a checkable symbol). Since the
/// location tier, the symbol-less one is location-only and named as such.
#[test]
fn unverified_note_count_agrees_with_the_grounding_line() {
    let (_base, ws, _policy) = confinement_fixture();
    let mut r = CitationResolver::new(&ws);
    let report = r.verify_text(
        "inside.rs:1 and `missing_symbol` (`inside.rs:1`)",
        ANSWER_SOURCE,
    );
    let status = GroundingStatus::from_report(&report, 2, vec![]);
    assert_eq!(status.unverified_count(), 1);
    assert_eq!(status.location_verified, 1);
    assert_eq!(
        status.unverified_note(),
        "citations: 1 of 2 could not be verified (1 wrong); 1 location-only (line exists, content not checked)"
    );
    assert_eq!(
        status.grounding_line(),
        "Grounding: 2 checked: 0 verified, 1 location-only (line exists, content not checked), 1 wrong"
    );
    // The failure-mode evidence carries the same note.
    let base = crate::agent::failure_mode::FailureMode {
        restored_files: Vec::new(),
        kind: crate::agent::failure_mode::FailureKind::NoChange,
        evidence: "completed".to_string(),
        advice: "-".to_string(),
    };
    let fm = crate::agent::failure_mode::with_citation_status(base, Some(&status));
    assert!(
        fm.evidence.ends_with(&status.unverified_note()),
        "{}",
        fm.evidence
    );
}

#[cfg(unix)]
#[tokio::test]
async fn gate_skips_a_deliverable_swapped_for_an_outside_symlink() {
    let (base, ws, _policy) = confinement_fixture();
    fs::write(
        base.path().join("OUT.md"),
        "`outside_marker` (`inside.rs:1`)\n",
    )
    .unwrap();
    std::os::unix::fs::symlink(base.path().join("OUT.md"), ws.join("REVIEW.md")).unwrap();
    let mut agent = gate_agent(&ws).await;
    agent
        .current_checkpoint
        .as_mut()
        .unwrap()
        .log_tool_call(crate::checkpoint::ToolCallLog {
            timestamp: chrono::Utc::now(),
            tool_name: "file_write".to_string(),
            arguments: serde_json::json!({"path": "REVIEW.md", "content": "..."}).to_string(),
            result: Some("ok".to_string()),
            success: true,
            duration_ms: Some(1),
        });
    answer(&mut agent, 1, "Wrote the review to REVIEW.md.");
    assert_eq!(agent.citation_gate(true), None);
    let status = agent.grounding_status().expect("read-only answer labelled");
    assert!(status.checked_files.is_empty(), "{status:?}");
    assert_eq!(status.total, 0);
}

// ── 0.8.2 live validation D4 / D13 ──────────────────────────────────────

/// Lines `n` of a fixture file hold `text`; the rest are comments.
fn fixture_file(lines: usize, at: &[(usize, &str)]) -> String {
    (1..=lines)
        .map(|n| {
            at.iter()
                .find(|(l, _)| *l == n)
                .map(|(_, t)| t.to_string())
                .unwrap_or_else(|| format!("// line {n}"))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn prose_workspace() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    fs::create_dir_all(dir.path().join("src/agent")).unwrap();
    fs::create_dir_all(dir.path().join("tests/unit/agent/last_tool")).unwrap();
    fs::write(
        dir.path().join("src/agent/last_tool.rs"),
        fixture_file(
            60,
            &[
                (12, "pub const MAX_FULL_OUTPUT_LEN: usize = 16_384;"),
                (22, "pub struct LastToolOutput {"),
                (37, "pub fn store_last_tool_output() {"),
            ],
        ),
    )
    .unwrap();
    fs::write(
        dir.path()
            .join("tests/unit/agent/last_tool/last_tool_test.rs"),
        fixture_file(
            60,
            &[(48, "fn storing_long_multibyte_output_does_not_panic() {")],
        ),
    )
    .unwrap();
    dir
}

/// The b2_350000 shape: the file is named only in the section heading, the
/// body cites "(line N)" / "(test file line N)".
#[test]
fn prose_line_citations_tie_to_the_section_heading_path() {
    let text =
        "## 1. `src/agent/last_tool.rs` + `tests/unit/agent/last_tool/last_tool_test.rs`\n\n\
        The `LastToolOutput` struct (line 22) stores six fields. \
        `MAX_FULL_OUTPUT_LEN = 16_384` (line 12) bounds it. \
        `store_last_tool_output` (line 30) truncates. \
        The test `storing_long_multibyte_output_does_not_panic` (test file line 48) covers it.\n";
    let cites = parse_citations(text);
    assert_eq!(cites.len(), 4, "{cites:?}");
    assert_eq!(cites[1].symbol.as_deref(), Some("MAX_FULL_OUTPUT_LEN"));
    assert_eq!(
        cites[0],
        cite("src/agent/last_tool.rs", 22, 22, Some("LastToolOutput"))
    );
    assert_eq!(
        cites[3],
        cite(
            "tests/unit/agent/last_tool/last_tool_test.rs",
            48,
            48,
            Some("storing_long_multibyte_output_does_not_panic")
        )
    );

    let ws = prose_workspace();
    let mut r = CitationResolver::new(ws.path());
    let rep = r.verify_text(text, ANSWER_SOURCE);
    assert_eq!((rep.total, rep.verified), (4, 3), "{rep:?}");
    assert_eq!(rep.wrong_line.len(), 1, "line 30 is wrong: {rep:?}");
    assert!(rep.wrong_line[0]
        .describe()
        .contains("found at src/agent/last_tool.rs:37"));
}

#[test]
fn prose_forms_tied_to_a_path_in_the_same_clause() {
    let cases = [
        (
            "`LastToolOutput` is at line 22 of src/agent/last_tool.rs.",
            22,
            22,
        ),
        ("See src/agent/last_tool.rs, line 22 for `x`.", 22, 22),
        ("src/agent/last_tool.rs (lines 20-24) defines it.", 20, 24),
        (
            "The struct lives in src/agent/last_tool.rs (line 22).",
            22,
            22,
        ),
    ];
    for (text, s, e) in cases {
        let cites = parse_citations(text);
        assert_eq!(cites.len(), 1, "{text}: {cites:?}");
        assert_eq!(cites[0].path, "src/agent/last_tool.rs", "{text}");
        assert_eq!((cites[0].start, cites[0].end), (s, e), "{text}");
    }
    assert_eq!(
        parse_citations("`LastToolOutput` is at line 22 of src/agent/last_tool.rs.")[0].symbol,
        Some("LastToolOutput".to_string())
    );
}

#[test]
fn prose_references_without_an_unambiguous_path_are_not_citations() {
    for text in [
        "The loop runs line 3 of the script twice.",
        "## `a.rs` and `b.rs`\n\nThe helper (line 4) is fine.",
        "Compare a.rs and b.rs; the helper at line 9 differs.",
    ] {
        assert!(parse_citations(text).is_empty(), "{text}");
    }
}

#[test]
fn is_defined_at_and_bold_markers_carry_the_symbol() {
    let ws = prose_workspace();
    let mut r = CitationResolver::new(ws.path());
    for text in [
        "`LastToolOutput` is defined at **src/agent/last_tool.rs:22**.",
        "**`LastToolOutput`** at src/agent/last_tool.rs:22.",
        "`LastToolOutput` lives at `src/agent/last_tool.rs:22`.",
    ] {
        let cites = parse_citations(text);
        assert_eq!(cites[0].symbol.as_deref(), Some("LastToolOutput"), "{text}");
        let rep = r.verify_text(text, ANSWER_SOURCE);
        assert_eq!(rep.verified, 1, "{text}: {rep:?}");
    }
}

/// D4(c): a review/report answer with zero checkable citations is not
/// "fully grounded": the summary, note and banner say "none checkable".
#[tokio::test]
async fn review_answer_with_no_checkable_citation_is_not_clean() {
    let ws = workspace();
    let mut agent = gate_agent(ws.path()).await;
    answer(&mut agent, 1, "The module looks fine; nothing to report.");
    assert_eq!(agent.citation_gate(true), None);
    let status = agent.grounding_status().expect("labelled");
    assert!(status.none_checkable());
    assert!(
        status
            .grounding_line()
            .contains("citations: none checkable"),
        "{}",
        status.grounding_line()
    );
    assert_eq!(
        status.warning_note().as_deref(),
        Some("citations: none checkable: no path:line citations in the answer")
    );
    let base = crate::agent::failure_mode::FailureMode {
        restored_files: Vec::new(),
        kind: crate::agent::failure_mode::FailureKind::NoChange,
        evidence: "completed naturally with 0 mutating tool calls".to_string(),
        advice: "-".to_string(),
    };
    let banner = crate::agent::failure_mode::with_citation_status(base, Some(&status)).cli_banner();
    assert!(banner.starts_with("⚠️"), "{banner}");
    assert!(banner.contains("citations: none checkable"), "{banner}");
    assert!(!banner.contains('✅'), "{banner}");

    // Only symbol-less citations to existing lines: the locations were
    // checked (location-only), so this is not "none checkable" — and the
    // Grounding line says the content was not checked.
    answer(&mut agent, 2, "See `widget.rs:10` and README.md:2.");
    assert_eq!(agent.citation_gate(true), None);
    let status = agent.grounding_status().unwrap();
    assert!(!status.none_checkable());
    assert_eq!(status.warning_note(), None);
    assert_eq!(
        status.grounding_line(),
        "Grounding: 2 checked: 0 verified, 2 location-only (line exists, content not checked), 0 wrong"
    );

    // Citations that cannot even be located (ambiguous bare name): nothing
    // was checked against the files.
    fs::create_dir_all(ws.path().join("tests")).unwrap();
    fs::write(ws.path().join("tests/widget.rs"), "one\ntwo\n").unwrap();
    answer(&mut agent, 3, "See `widget.rs:1` and `widget.rs:2`.");
    assert_eq!(agent.citation_gate(true), None);
    let status = agent.grounding_status().unwrap();
    assert_eq!(
        status.warning_note().as_deref(),
        Some(
            "citations: none checkable: 2 of 2 not checkable (ambiguous, unreadable or \
             outside-policy path)"
        )
    );
    fs::remove_dir_all(ws.path().join("tests")).unwrap();

    // A grounded answer carries no warning.
    answer(&mut agent, 4, FIXED_ANSWER);
    assert_eq!(agent.citation_gate(true), None);
    assert_eq!(agent.grounding_status().unwrap().warning_note(), None);
}

/// Review (0.9.1): 1 verified + 19 without a checkable symbol rendered a
/// clean ✅ — the boundary was "at least one checkable citation".
#[test]
fn a_mostly_uncheckable_review_answer_is_not_clean() {
    let status = GroundingStatus {
        total: 20,
        verified: 1,
        unverifiable: 19,
        code_report: true,
        ..Default::default()
    };
    assert!(!status.none_checkable());
    let note = status.warning_note().expect("warns");
    assert!(note.contains("19 of 20 could not be verified"), "{note}");
    assert!(note.contains("19 not checkable"), "{note}");
    // At least as many verified as uncheckable: grounded, no warning.
    let balanced = GroundingStatus {
        total: 20,
        verified: 10,
        unverifiable: 10,
        code_report: true,
        ..Default::default()
    };
    assert_eq!(balanced.warning_note(), None);
    // Mutation tasks are not held to the review standard.
    let mutation = GroundingStatus {
        code_report: false,
        ..status
    };
    assert_eq!(mutation.warning_note(), None);
}

/// Mutation tasks are not held to the review standard.
#[test]
fn none_checkable_applies_to_review_answers_only() {
    let status = GroundingStatus {
        total: 1,
        unverifiable: 1,
        ..Default::default()
    };
    assert!(!status.none_checkable());
    assert_eq!(status.warning_note(), None);
}

/// D13: a same-step re-evaluation of a still-wrong answer reported
/// "0 wrong" in its marker next to "N wrong" in the Grounding line.
#[tokio::test]
async fn same_step_reevaluation_marker_counts_the_wrong_citations() {
    let ws = workspace();
    let recorder = std::sync::Arc::new(crate::agent::progress::RecordingProgressEmitter::new());
    let mut agent = gate_agent(ws.path())
        .await
        .with_progress_emitter(recorder.clone());
    answer(&mut agent, 1, WRONG_ANSWER);
    assert!(agent.citation_gate(true).is_some());
    // Same step, different (still wrong) content: re-evaluated, no new round.
    agent.messages.push(crate::api::types::Message::assistant(
        "Findings: `alpha_helper` (`src/agent/widget.rs:31`) returns a u32.".to_string(),
    ));
    assert!(agent.citation_gate(true).is_some());
    let details: Vec<String> = recorder
        .snapshot()
        .into_iter()
        .filter_map(|e| match e {
            crate::agent::progress::ProgressEvent::TurnDecision { decision, detail }
                if decision == "citation_check" =>
            {
                Some(detail)
            }
            _ => None,
        })
        .collect();
    assert_eq!(details.len(), 2, "{details:?}");
    assert!(details[1].contains("1 wrong"), "{}", details[1]);
    assert!(!details[1].contains("0 wrong"), "{}", details[1]);
}

// ── deadline step-aside (val083 b2_350000: correction round → no report) ──

/// A review agent with a 900 s wall budget and no call measured yet (the
/// forecast fallbacks: window ~436 s), `elapsed_secs` into the run.
async fn deadline_gate_agent(root: &Path, elapsed_secs: u64) -> crate::agent::Agent {
    let mut agent = gate_agent(root).await;
    agent.config.agent.max_wall_secs = Some(900);
    agent.task_start_time =
        std::time::Instant::now() - std::time::Duration::from_secs(elapsed_secs);
    agent
}

#[tokio::test]
async fn gate_rejection_inside_the_deadline_reserve_accepts_the_draft_with_a_warning() {
    let ws = workspace();
    // 150 s left < ~436 s window: a correction round no longer fits.
    let mut agent = deadline_gate_agent(ws.path(), 750).await;
    answer(&mut agent, 1, WRONG_ANSWER);
    assert_eq!(
        agent.citation_gate(true),
        None,
        "inside the reserve the gate steps aside"
    );
    assert_eq!(agent.check_completion_gate().await, None);

    let status = agent.grounding_status().expect("status recorded");
    assert_eq!(status.not_corrected.as_deref(), Some("deadline"));
    assert_eq!((status.total, status.problem_count()), (2, 1));
    assert_eq!(status.correction_rounds, 0, "no round was fed back");
    assert_eq!(status.problems.len(), 1);
    assert_eq!(
        status.warning_note().as_deref(),
        Some(
            "citations: 1 of 2 could not be verified (1 wrong); citations not corrected: deadline"
        )
    );
    // The serialized grounding object carries the flag with the counts and
    // problems (the headless result adds `note` from `warning_note`).
    let g = serde_json::to_value(&status).unwrap();
    assert_eq!(g["not_corrected"], "deadline");
    assert_eq!(g["wrong_line"], 1);
    assert_eq!(g["problems"].as_array().map(Vec::len), Some(1));

    // Same non-green outcome as the "some citations could not be verified"
    // path: ⚠️, never ✅.
    let base = crate::agent::failure_mode::FailureMode {
        restored_files: Vec::new(),
        kind: crate::agent::failure_mode::FailureKind::NoChange,
        evidence: "completed naturally with 0 mutating tool calls".to_string(),
        advice: "-".to_string(),
    };
    let fm = crate::agent::failure_mode::with_citation_status(base, Some(&status));
    assert!(fm.evidence.contains("citations not corrected: deadline"));
    let banner = fm.cli_banner();
    assert!(
        banner.starts_with("⚠️") && banner.contains("some citations could not be verified"),
        "{banner}"
    );
    assert!(!banner.contains('✅'), "{banner}");
}

#[tokio::test]
async fn gate_rejection_outside_the_deadline_reserve_still_runs_a_correction_round() {
    let ws = workspace();
    // 800 s left > ~436 s window: correction round as before.
    let mut agent = deadline_gate_agent(ws.path(), 100).await;
    answer(&mut agent, 1, WRONG_ANSWER);
    let directive = agent.citation_gate(true).expect("still blocks");
    assert!(directive.contains("CITATION CHECK"), "{directive}");
    let status = agent.grounding_status().unwrap();
    assert_eq!(status.not_corrected, None);
    assert!(!status
        .warning_note()
        .unwrap()
        .contains("not corrected: deadline"));
    assert!(serde_json::to_value(&status)
        .unwrap()
        .get("not_corrected")
        .is_none());
    // The rejected draft is kept for the deadline path and the partial.
    let state = agent.citation_gate.lock().unwrap();
    let draft = state.rejected_draft.as_ref().expect("draft kept");
    assert_eq!(draft.text, WRONG_ANSWER);
    assert_eq!(draft.status.problem_count(), 1);
}

/// Review finding (wrong-answer risk): v1 rejected → v2 accepted → the
/// deadline arrives while another gate still holds completion. The limit
/// path used to deliver the stale rejected v1 over the accepted v2.
#[tokio::test]
async fn an_accepted_later_draft_retires_the_rejected_one_at_the_deadline() {
    let ws = workspace();
    // 800 s left: v1 gets a correction round, and its draft is kept.
    let mut agent = deadline_gate_agent(ws.path(), 100).await;
    answer(&mut agent, 1, WRONG_ANSWER);
    assert!(agent.citation_gate(true).is_some(), "v1 rejected");
    assert!(agent.citation_gate.lock().unwrap().rejected_draft.is_some());
    answer(&mut agent, 2, FIXED_ANSWER);
    assert_eq!(agent.citation_gate(true), None, "v2 accepted");
    assert!(
        agent.citation_gate.lock().unwrap().rejected_draft.is_none(),
        "an accepted answer retires the kept rejected draft"
    );
    agent.last_assistant_response = FIXED_ANSWER.to_string();
    // 10 s left: not even one more turn fits.
    agent.task_start_time = std::time::Instant::now() - std::time::Duration::from_secs(890);
    assert_eq!(agent.take_rejected_draft_at_limit(), None);
    assert_eq!(agent.last_assistant_response, FIXED_ANSWER, "v2 delivered");
    let status = agent.grounding_status().expect("status");
    assert_eq!(status.problem_count(), 0, "v2's clean status stands");
    assert_eq!(status.not_corrected, None);
}

/// The same for an answer with no citations at all on a mutation task
/// (the gate's early "nothing to say" return) — it still supersedes v1.
#[tokio::test]
async fn an_uncited_later_answer_retires_the_rejected_draft_too() {
    let ws = workspace();
    let mut agent = deadline_gate_agent(ws.path(), 100).await;
    answer(&mut agent, 1, WRONG_ANSWER);
    assert!(agent.citation_gate(true).is_some());
    answer(&mut agent, 2, "Done: the helper now returns a u32.");
    assert_eq!(agent.citation_gate(false), None);
    assert!(agent.citation_gate.lock().unwrap().rejected_draft.is_none());
}

/// Without a wall budget nothing changes.
#[tokio::test]
async fn gate_without_a_wall_budget_never_steps_aside_for_time() {
    let ws = workspace();
    let mut agent = gate_agent(ws.path()).await;
    agent.task_start_time = std::time::Instant::now() - std::time::Duration::from_secs(100_000);
    answer(&mut agent, 1, WRONG_ANSWER);
    assert!(agent.citation_gate(true).is_some());
}

/// The same step-aside inside the TOKEN budget reserve: accepted with ⚠️
/// and "citations not corrected: budget"; outside it, a correction round.
#[tokio::test]
async fn gate_rejection_inside_the_token_budget_reserve_accepts_with_the_budget_note() {
    let ws = workspace();
    let mut agent = gate_agent(ws.path()).await;
    agent.config.agent.max_budget_tokens = Some(3_000_000);
    agent.client.record_call_shape(95_000, 1_000, 30_000); // window ~197.5k
    agent.client.ensure_budget_floor(2_850_000, 0.0); // 150k left
    answer(&mut agent, 1, WRONG_ANSWER);
    assert_eq!(agent.citation_gate(true), None);
    let status = agent.grounding_status().unwrap();
    assert_eq!(status.not_corrected.as_deref(), Some("budget"));
    assert_eq!(
        status.warning_note().as_deref(),
        Some("citations: 1 of 2 could not be verified (1 wrong); citations not corrected: budget")
    );

    let mut agent = gate_agent(ws.path()).await;
    agent.config.agent.max_budget_tokens = Some(3_000_000);
    agent.client.record_call_shape(95_000, 1_000, 30_000);
    agent.client.ensure_budget_floor(1_000_000, 0.0);
    answer(&mut agent, 1, WRONG_ANSWER);
    assert!(agent.citation_gate(true).is_some());
}

// ── 0.9.2 live shapes (llm.selfware.design on hexyl, 0.9.1) ─────────────

/// A hexyl-shaped `src/lib.rs` (820 lines) with the lines the live answers
/// cited at their real positions.
fn hexyl_workspace() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    fs::create_dir_all(dir.path().join("src")).unwrap();
    fs::write(
        dir.path().join("src/lib.rs"),
        fixture_file(
            820,
            &[
                (120, "pub struct Printer<'a, Writer: Write> {"),
                (
                    184,
                    "            char::from_u32(0x2800 + to_braille_bits(self.bytes[i], self.bytes[i + 1])).unwrap()",
                ),
                (363, "            line_buf: vec![0x0; 8 * panels as usize],"),
                (410, "    pub fn print_all<Reader: Read>(&mut self, reader: Reader) -> io::Result<()> {"),
                (715, "            self.squeezer = Squeezer::Print;"),
                (795, "        let first = self.line_buf[0];"),
            ],
        ),
    )
    .unwrap();
    dir
}

/// Live shape 1: an accurate architecture explanation whose plain
/// `file:line` citations sit next to prose ("73 checked: 24 verified, 49
/// without a checkable symbol, 0 wrong" rendered ⚠️ under the 0.9.1
/// majority rule). Location-only citations are counted and named as such,
/// and do not trigger the majority warning.
#[tokio::test]
async fn location_only_citations_next_to_prose_do_not_warn() {
    let ws = hexyl_workspace();
    let mut agent = gate_agent(ws.path()).await;
    let text = include_str!("fixtures/hexyl_architecture_answer.md");
    answer(&mut agent, 1, text);
    assert_eq!(agent.citation_gate(true), None);
    let status = agent.grounding_status().expect("status recorded");
    assert_eq!(
        (
            status.verified,
            status.location_verified,
            status.problem_count(),
            status.unverifiable
        ),
        (2, 5, 0, 0),
        "{status:?}"
    );
    assert!(!status.mostly_uncheckable());
    assert_eq!(status.warning_note(), None);
    assert_eq!(
        status.grounding_line(),
        "Grounding: 7 checked: 2 verified, 5 location-only (line exists, content not checked), 0 wrong"
    );
    let base = crate::agent::failure_mode::FailureMode {
        restored_files: Vec::new(),
        kind: crate::agent::failure_mode::FailureKind::NoChange,
        evidence: "completed naturally with 0 mutating tool calls".to_string(),
        advice: "-".to_string(),
    };
    let fm = crate::agent::failure_mode::with_citation_status(base, Some(&status));
    assert!(!fm.cli_banner().starts_with("⚠️"), "{}", fm.cli_banner());
}

/// The majority rule still holds for citations that fail the location
/// check itself, and location-only ones count on the passing side.
#[test]
fn majority_rule_counts_location_only_as_located() {
    let located = GroundingStatus {
        total: 73,
        verified: 24,
        location_verified: 49,
        code_report: true,
        ..Default::default()
    };
    assert_eq!(located.warning_note(), None);
    let all_location = GroundingStatus {
        total: 12,
        location_verified: 12,
        code_report: true,
        ..Default::default()
    };
    assert!(!all_location.none_checkable());
    assert_eq!(all_location.warning_note(), None);
    let unlocatable = GroundingStatus {
        total: 10,
        verified: 2,
        location_verified: 2,
        unverifiable: 6,
        code_report: true,
        ..Default::default()
    };
    let note = unlocatable
        .warning_note()
        .expect("mostly not locatable warns");
    assert_eq!(
        note,
        "citations: 6 of 10 could not be verified (6 not checkable); 2 location-only \
         (line exists, content not checked)"
    );
}

/// Live shape 2: a review whose citations each quote the cited code
/// ("0 verified, 12 without a checkable symbol" on 0.9.1). The quote is the
/// content claim: found at the cited lines, the citation is verified.
#[tokio::test]
async fn quoted_code_at_the_cited_lines_verifies() {
    let text = include_str!("fixtures/hexyl_quoted_review.md");
    let parsed = parse_citations(text);
    let quotes: Vec<Option<&str>> = parsed.iter().map(|c| c.quote.as_deref()).collect();
    assert_eq!(
        quotes,
        vec![
            Some("char::from_u32(0x2800 + to_braille_bits(..)).unwrap()"),
            Some("self.line_buf[0]"),
            Some("line_buf: vec![0x0; 8 * panels as usize]"),
            Some("self.squeezer = Squeezer::Print"),
        ]
    );

    let ws = hexyl_workspace();
    let mut agent = gate_agent(ws.path()).await;
    answer(&mut agent, 1, text);
    assert_eq!(agent.citation_gate(true), None);
    let status = agent.grounding_status().expect("status recorded");
    assert_eq!(
        (status.total, status.verified, status.location_verified),
        (4, 4, 0),
        "{status:?}"
    );
    assert_eq!(status.warning_note(), None);
}

#[test]
fn quote_outcomes_are_verified_location_only_or_wrong() {
    let ws = hexyl_workspace();
    let mut r = CitationResolver::new(ws.path());
    let check = |r: &mut CitationResolver, text: &str| {
        let c = parse_citations(text)
            .into_iter()
            .next()
            .expect("one citation");
        r.check(&c)
    };
    // Nearby ±3 tolerance hit (line 795 quoted at cited line 797) is NOT on the
    // cited line, so it stays location-only rather than Verified (`R2-3`).
    assert!(matches!(
        check(&mut r, "src/lib.rs:797 `let first=self.line_buf[ 0 ];`"),
        CitationVerdict::LocationVerified { .. }
    ));
    // Exact cited line verifies, whitespace ignored.
    assert!(matches!(
        check(&mut r, "src/lib.rs:795 `let first=self.line_buf[ 0 ];`"),
        CitationVerdict::Verified { .. }
    ));
    // `...` / `…` split fragments that must appear in order.
    assert!(matches!(
        check(&mut r, "src/lib.rs:184 `char::from_u32(...).unwrap()`"),
        CitationVerdict::Verified { .. }
    ));
    assert!(matches!(
        check(&mut r, "src/lib.rs:184 `unwrap() … char::from_u32`"),
        CitationVerdict::LocationVerified { .. }
    ));
    // The exact quoted code is in the file, only at another line: the
    // citation does not point at the code it quotes — wrong, with where the
    // code is (0.9.6: before, this was location-only and a quote at the
    // wrong line never reached the correction round).
    let v = check(&mut r, "src/lib.rs:600 `self.line_buf[0]`");
    assert_eq!(
        v,
        CitationVerdict::WrongLine {
            file: "src/lib.rs".into(),
            actual_line: 795
        }
    );
    let described = CheckedCitation {
        citation: parse_citations("src/lib.rs:600 `self.line_buf[0]`").remove(0),
        verdict: v,
        source: ANSWER_SOURCE.to_string(),
    }
    .describe();
    assert!(
        described.contains("quotes code that is at src/lib.rs:795"),
        "{described}"
    );
    // Paraphrase whose names exist in the file: location-only.
    assert!(matches!(
        check(&mut r, "src/lib.rs:795 `line_buf.first()`"),
        CitationVerdict::LocationVerified { .. }
    ));
    // One name that occurs in the file (`self`) keeps a quote out of
    // "confidently absent": location-only.
    assert!(matches!(
        check(&mut r, "src/lib.rs:795 `self.render_hexagon(frame_cursor)`"),
        CitationVerdict::LocationVerified { .. }
    ));
    // Code-shaped quote none of whose names occur anywhere: wrong.
    let v = check(&mut r, "src/lib.rs:795 `render_hexagon(frame_cursor)`");
    assert_eq!(
        v,
        CitationVerdict::SymbolNotFound {
            file: "src/lib.rs".into()
        }
    );
    let c = parse_citations("src/lib.rs:795 `render_hexagon(frame_cursor)`").remove(0);
    let described = CheckedCitation {
        citation: c,
        verdict: v,
        source: ANSWER_SOURCE.to_string(),
    }
    .describe();
    assert!(
        described.contains("none of the quoted code's names occur anywhere in src/lib.rs"),
        "{described}"
    );
    // A flag or phrase is not code-shaped: never judged wrong.
    assert!(matches!(
        check(&mut r, "src/lib.rs:795 `--frozen`"),
        CitationVerdict::LocationVerified { .. }
    ));
    // Too weak to check (fewer than 3 identifier characters).
    assert!(matches!(
        check(&mut r, "src/lib.rs:795 `[0]`"),
        CitationVerdict::LocationVerified { .. }
    ));
    // Out of range stays wrong whatever is quoted.
    assert!(matches!(
        check(&mut r, "src/lib.rs:900 `self.line_buf[0]`"),
        CitationVerdict::OutOfRange { .. }
    ));
}

#[test]
fn combined_symbol_and_quote_requires_exact_cited_range_for_verified() {
    let ws = hexyl_workspace();
    let mut r = CitationResolver::new(ws.path());

    // Combined symbol + quote where the quote is at line 795 (±3 nearby of 797)
    // must NOT short-circuit to Verified via the ±3 symbol window (`E2-2`).
    let nearby = parse_citations("`line_buf` (src/lib.rs:797) `let first=self.line_buf[ 0 ];`")
        .into_iter()
        .next()
        .expect("combined citation");
    assert_eq!(nearby.symbol.as_deref(), Some("line_buf"));
    assert_eq!(
        nearby.quote.as_deref(),
        Some("let first=self.line_buf[ 0 ];")
    );
    assert!(matches!(
        r.check(&nearby),
        CitationVerdict::LocationVerified { .. }
    ));

    // Exact cited line 795 with both symbol and quote verifies.
    let exact = parse_citations("`line_buf` (src/lib.rs:795) `let first=self.line_buf[ 0 ];`")
        .into_iter()
        .next()
        .expect("exact combined citation");
    assert_eq!(exact.symbol.as_deref(), Some("line_buf"));
    assert!(matches!(r.check(&exact), CitationVerdict::Verified { .. }));

    // Symbol-only citation with NO quote still keeps the ±LINE_TOLERANCE window.
    let sym_only = parse_citations("`line_buf` (src/lib.rs:797)")
        .into_iter()
        .next()
        .expect("symbol-only citation");
    assert_eq!(sym_only.symbol.as_deref(), Some("line_buf"));
    assert!(sym_only.quote.is_none());
    assert!(matches!(
        r.check(&sym_only),
        CitationVerdict::Verified { .. }
    ));

    // Combined symbol + `..` gap-line quote (lines 14 and 18 matched, line 16
    // unmatched gap line, `upper_dict` within ±3 of 16) stays LocationVerified.
    let slug_ws = slugify_workspace();
    let mut slug_r = CitationResolver::new(slug_ws.path());
    let gapped = parse_citations(
        "`upper_dict` (slugify/special.py:16) `insertions.append(upper_dict) .. char_list.insert(0, upper_dict)`",
    )
    .remove(0);
    assert_eq!(gapped.symbol.as_deref(), Some("upper_dict"));
    assert!(gapped.quote.is_some());
    assert!(matches!(
        slug_r.check(&gapped),
        CitationVerdict::LocationVerified { .. }
    ));
}

#[test]
fn only_a_code_span_right_after_the_citation_is_its_quote() {
    let q = |text: &str| {
        parse_citations(text)
            .into_iter()
            .map(|c| c.quote)
            .collect::<Vec<_>>()
    };
    // Separated by prose or punctuation: not a quote of the cited line.
    assert_eq!(q("(`src/lib.rs:715`; see `Squeezer`)"), vec![None]);
    assert_eq!(q("`foo` (`a.rs:1`), `bar` (`a.rs:9`)"), vec![None, None]);
    assert_eq!(q("src/lib.rs:5 is where `thing` lives"), vec![None]);
    // A following citation is not a quote.
    assert_eq!(q("`a.rs:1` `b.rs:2`"), vec![None, None]);
    // Accepted separators.
    assert_eq!(
        q("**src/lib.rs:5** — `do_it()`"),
        vec![Some("do_it()".to_string())]
    );
    assert_eq!(
        q("src/lib.rs:5: `do_it()`"),
        vec![Some("do_it()".to_string())]
    );
    // Next line: not a quote.
    assert_eq!(q("src/lib.rs:5\n`do_it()`"), vec![None]);
}

/// Live shape 3: "Reply with exactly this text and nothing else:
/// PLANNING-PATH-OK" ended "⚠️ … citations: none checkable" on 0.9.1. A
/// read-only task that is not a report about the workspace's code has
/// nothing to cite: the Grounding line says so (informational), no ⚠️.
#[tokio::test]
async fn exact_response_task_without_citations_is_not_none_checkable() {
    let ws = workspace();
    let mut agent = gate_agent(ws.path()).await;
    for (step, task, reply) in [
        (
            1,
            "Reply with exactly this text and nothing else: PLANNING-PATH-OK",
            "PLANNING-PATH-OK",
        ),
        (
            2,
            "Explain how a hash map handles collisions.",
            "Collisions are resolved by chaining or open addressing.",
        ),
    ] {
        agent.current_task_context = task.to_string();
        answer(&mut agent, step, reply);
        assert_eq!(agent.citation_gate(true), None);
        let status = agent.grounding_status().expect("read-only answer labelled");
        assert!(!status.code_report, "{task}");
        assert!(!status.none_checkable(), "{task}");
        assert_eq!(status.warning_note(), None, "{task}");
        assert_eq!(
            status.grounding_line(),
            "Grounding: no path:line citations in the answer (nothing checked against files)"
        );
        let base = crate::agent::failure_mode::FailureMode {
            restored_files: Vec::new(),
            kind: crate::agent::failure_mode::FailureKind::NoChange,
            evidence: "completed naturally with 0 mutating tool calls".to_string(),
            advice: "-".to_string(),
        };
        let banner =
            crate::agent::failure_mode::with_citation_status(base, Some(&status)).cli_banner();
        assert!(!banner.starts_with("⚠️"), "{task}: {banner}");
    }

    // The same answer to a task about the workspace's code is still an
    // ungrounded report.
    agent.current_task_context = "Review the parser module and report defects.".to_string();
    answer(&mut agent, 3, "No defects found.");
    assert_eq!(agent.citation_gate(true), None);
    let status = agent.grounding_status().unwrap();
    assert!(status.code_report);
    assert!(status.none_checkable());

    // A read-only answer that cites workspace paths is judged as a code
    // report whatever the task wording.
    agent.current_task_context = "Tell me something.".to_string();
    answer(&mut agent, 4, "See `widget.rs:10`.");
    assert_eq!(agent.citation_gate(true), None);
    assert!(agent.grounding_status().unwrap().code_report);
}

/// Maintainer decision (0.9.2): an uncited answer to a workspace question
/// that did not ask for citations is informational (ℹ️), not a warning; the
/// same answer when citations/review were requested stays ⚠️.
#[test]
fn uncited_workspace_answer_is_info_unless_citations_were_requested() {
    let unrequested = GroundingStatus {
        total: 0,
        code_report: true,
        citations_requested: false,
        ..Default::default()
    };
    assert!(!unrequested.none_checkable());
    assert_eq!(unrequested.warning_note(), None);
    let info = unrequested.info_note().expect("informational note");
    assert!(info.contains("none were requested"), "{info}");

    let requested = GroundingStatus {
        citations_requested: true,
        ..unrequested.clone()
    };
    assert!(requested.none_checkable());
    assert!(requested.warning_note().is_some());
    assert_eq!(requested.info_note(), None);
}

#[test]
fn citation_requests_are_detected_from_the_task_wording() {
    use crate::agent::task_policy::task_requests_citations;
    for asks in [
        "Explain the parser. Cite file:line for each claim.",
        "Review src/agent and report findings.",
        "Audit the config loader",
        "List the handlers with line numbers",
    ] {
        assert!(task_requests_citations(asks), "{asks}");
    }
    for plain in [
        "Summarize what GNU Radio flowgraphs and Python scripts exist in this workspace in 3 bullet points.",
        "What does the --max-words option do?",
    ] {
        assert!(!task_requests_citations(plain), "{plain}");
    }
}

// ── 0.9.6 live shapes (llm.selfware.design, review-slugify) ─────────────

/// A slugify-shaped workspace with the lines the live answers cite (and the
/// lines the harness mis-pinned: a docstring naming `slugify/slugify.py` at
/// `_legacy.py:5`, the `not in` test at `special.py:13`) at their real
/// positions.
fn slugify_workspace() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    let pkg = dir.path().join("slugify");
    fs::create_dir_all(&pkg).unwrap();
    let write = |name: &str, lines: usize, at: &[(usize, &str)]| {
        fs::write(pkg.join(name), fixture_file(lines, at)).unwrap();
    };
    write(
        "_legacy.py",
        200,
        &[
            (
                5,
                "change. All improvements belong in the modern path (slugify/slugify.py).",
            ),
            (20, "DECIMAL_PATTERN = re.compile(r'&#(\\d+);')"),
            (21, "HEX_PATTERN = re.compile(r'&#x([\\da-fA-F]+);')"),
            (22, "QUOTE_PATTERN = re.compile(r\"[']+\")"),
            (
                150,
                "        excluded = [word.lower() for word in stopwords] if lowercase else stopwords",
            ),
            (
                151,
                "        words = [w for w in words if w not in excluded]",
            ),
        ],
    );
    write(
        "special.py",
        55,
        &[
            (
                4,
                "def add_uppercase_char(char_list: list[tuple[str, str]]) -> list[tuple[str, str]]:",
            ),
            (12, "        upper_dict = char.upper(), xlate.capitalize()"),
            (
                13,
                "        if upper_dict not in char_list and char != upper_dict[0]:",
            ),
            (14, "            insertions.append(upper_dict)"),
            (17, "    for upper_dict in insertions:"),
            (18, "        char_list.insert(0, upper_dict)"),
            (20, "    return char_list"),
        ],
    );
    write(
        "__main__.py",
        112,
        &[
            (53, "    args = parser.parse_args(argv[1:])"),
            (55, "    if args.input_string and args.stdin:"),
            (
                56,
                "        parser.error(\"Input strings and --stdin cannot work together\")",
            ),
        ],
    );
    write(
        "slugify.py",
        219,
        &[
            (55, "    if backend == 'auto':"),
            (
                65,
                "    result: str = getattr(module, 'anyascii' if backend == 'anyascii' else 'unidecode')(text)",
            ),
            (165, "    text = re.sub(pattern, DEFAULT_SEPARATOR, text)"),
            (
                207,
                "    allow_unicode uses NFKC without transliteration. backend='auto' prefers",
            ),
        ],
    );
    dir
}

/// Live runs 20260929T030417Z-2391 / 20260929T031448Z-6de8: every finding
/// was "**`path:line`**" with the cited code in a fenced block below it.
/// The 0.9.2 quote rule only looked at the citation's own line, so all were
/// "location-only (content not checked)" — 0 verified on correct citations.
/// The block is the citation's quote now: at the cited line → verified.
#[tokio::test]
async fn fenced_block_below_a_citation_is_its_quote_and_verifies() {
    let text = include_str!("fixtures/slugify_review_2391.md");
    let parsed = parse_citations(text);
    let quoted: Vec<(String, usize, Option<&str>)> = parsed
        .iter()
        .filter(|c| c.path.contains(".py"))
        .map(|c| (c.path.clone(), c.start, c.quote.as_deref()))
        .collect();
    assert_eq!(
        quoted,
        vec![
            (
                "slugify/_legacy.py".into(),
                150,
                Some("excluded = [word.lower() for word in stopwords] if lowercase else stopwords")
            ),
            (
                "slugify/_legacy.py".into(),
                21,
                Some("HEX_PATTERN = re.compile(r'&#x([\\da-fA-F]+);')")
            ),
            // The quoted line is 55: within the ± tolerance of 53.
            (
                "slugify/__main__.py".into(),
                53,
                Some("if args.input_string and args.stdin:")
            ),
        ],
        "{parsed:#?}"
    );

    let ws = slugify_workspace();
    for (fixture, want_verified, want_location_only) in [
        // In 2391, `__main__.py:53` quotes line 55 (±3 nearby tolerance, not on
        // line 53), so per `R2-3` it is location-only (`2` verified, `1` location-only).
        (
            include_str!("fixtures/slugify_review_2391.md"),
            2usize,
            1usize,
        ),
        (
            include_str!("fixtures/slugify_review_6de8.md"),
            2usize,
            0usize,
        ),
    ] {
        let mut agent = gate_agent(ws.path()).await;
        answer(&mut agent, 1, fixture);
        assert_eq!(agent.citation_gate(true), None);
        let status = agent.grounding_status().expect("status recorded");
        assert_eq!(status.problem_count(), 0, "{status:?}");
        let blocks = parse_citations(fixture)
            .iter()
            .filter(|c| c.quote.is_some())
            .count();
        assert_eq!(blocks, want_verified + want_location_only, "{blocks}");
        assert_eq!(status.verified, want_verified, "{status:?}");
        assert_eq!(status.location_verified, want_location_only, "{status:?}");
        assert_eq!(status.total, blocks, "{status:?}");
        assert_eq!(status.shard_verified, 0);
    }
}

/// The two harness "wrong" cases, made actually wrong: the fenced block
/// quotes code that is at another line than cited. The citation is wrong
/// ("quotes code that is at …"), goes through the bounded correction round,
/// and the corrected answer is accepted.
#[tokio::test]
async fn fenced_quote_at_another_line_is_wrong_and_corrected() {
    let ws = slugify_workspace();
    let wrong = "### Low\n\n**`slugify/_legacy.py:5`**\n```python\n\
                 HEX_PATTERN = re.compile(r'&#x([\\da-fA-F]+);')\n```\nMisses `&#X41;`.\n\n\
                 **2. `slugify/special.py:13`**\n\n```python\nchar_list.insert(0, upper_dict)\n```\n\
                 Reverses the order.\n";
    let mut agent = gate_agent(ws.path()).await;
    answer(&mut agent, 1, wrong);
    let directive = agent
        .citation_gate(true)
        .expect("a quote at another line blocks completion");
    assert!(
        directive.contains("quotes code that is at slugify/_legacy.py:21"),
        "{directive}"
    );
    assert!(
        directive.contains("quotes code that is at slugify/special.py:18"),
        "{directive}"
    );
    let status = agent.grounding_status().expect("status");
    assert_eq!((status.wrong_line, status.verified), (2, 0), "{status:?}");

    let fixed = wrong
        .replace("_legacy.py:5", "_legacy.py:21")
        .replace("special.py:13", "special.py:18");
    answer(&mut agent, 2, &fixed);
    assert_eq!(agent.citation_gate(true), None);
    let status = agent.grounding_status().expect("status");
    assert_eq!(
        (status.total, status.verified, status.problem_count()),
        (2, 2, 0),
        "{status:?}"
    );
    assert_eq!(status.correction_rounds, 1);
}

#[test]
fn fenced_quote_association_rules() {
    let q = |text: &str| {
        parse_citations(text)
            .into_iter()
            .map(|c| c.quote)
            .collect::<Vec<_>>()
    };
    let block = "```py\nreturn x / n\n```";
    // Directly below, or after one blank line; trailing prose on the
    // citation's line is fine.
    assert_eq!(
        q(&format!("- a.py:2 — divides by n:\n{block}")),
        vec![Some("return x / n".to_string())]
    );
    assert_eq!(
        q(&format!("**`a.py:2`**\n\n{block}")),
        vec![Some("return x / n".to_string())]
    );
    // Indented under a list item, `~~~` fences.
    assert_eq!(
        q("1. a.py:2\n   ~~~\n   return x / n\n   ~~~"),
        vec![Some("   return x / n".to_string())]
    );
    // Two citations on the line: the block belongs to neither.
    assert_eq!(q(&format!("a.py:2 and a.py:9\n{block}")), vec![None, None]);
    // Prose between the citation and the block, too many blank lines, an
    // unclosed fence, a diff: not a quote.
    assert_eq!(q(&format!("a.py:2\nThe code:\n{block}")), vec![None]);
    assert_eq!(q(&format!("a.py:2\n\n\n\n{block}")), vec![None]);
    assert_eq!(q("a.py:2\n```py\nreturn x / n\n"), vec![None]);
    assert_eq!(
        q("a.py:2\n```diff\n-return x / n\n+return x / (n or 1)\n```"),
        vec![None]
    );
    // Copied line-number prefixes are stripped when every line has one.
    assert_eq!(
        q("a.py:2\n```\n2\treturn x / n\n3:  pass\n```"),
        vec![Some("return x / n\n  pass".to_string())]
    );
    // An inline quote on the citation's line wins over a block below.
    assert_eq!(
        q(&format!("a.py:2 `x / n`\n{block}")),
        vec![Some("x / n".to_string())]
    );
}

/// A multi-line block whose cited line is in its middle verifies; the same
/// block cited far away is wrong at the block's first line.
#[test]
fn multi_line_fenced_quote_spans_the_cited_line() {
    let ws = slugify_workspace();
    let mut r = CitationResolver::new(ws.path());
    let block = "```python\nupper_dict = char.upper(), xlate.capitalize()\n\
                 if upper_dict not in char_list and char != upper_dict[0]:\n\n\
                 \x20   insertions.append(upper_dict)\n```";
    let check = |r: &mut CitationResolver, line: usize| {
        let c = parse_citations(&format!("slugify/special.py:{line}\n{block}")).remove(0);
        r.check(&c)
    };
    assert!(matches!(
        check(&mut r, 13),
        CitationVerdict::Verified { .. }
    ));
    assert!(matches!(
        check(&mut r, 14),
        CitationVerdict::Verified { .. }
    ));
    assert_eq!(
        check(&mut r, 40),
        CitationVerdict::WrongLine {
            file: "slugify/special.py".into(),
            actual_line: 12
        }
    );

    // An unmatched gap line strictly between two wildcard fragments (`14` and
    // `18` in `slugify/special.py`, with line `16` empty/filler in between)
    // must NOT verify as `CitationVerdict::Verified` (`R2-3`).
    let gapped = parse_citations(
        "slugify/special.py:16 `insertions.append(upper_dict) .. char_list.insert(0, upper_dict)`",
    )
    .remove(0);
    assert!(
        matches!(r.check(&gapped), CitationVerdict::LocationVerified { .. }),
        "unmatched gap line between fragments must be LocationVerified, not Verified"
    );
}

fn special_evidence(ws: &Path, line: usize, quote: &str) -> ShardEvidence {
    let mut r = CitationResolver::new(ws);
    let (path, fingerprint) = r
        .file_fingerprint("slugify/special.py")
        .expect("fixture file");
    ShardEvidence {
        path,
        line,
        quote: quote.to_string(),
        fingerprint,
    }
}

/// A plain citation (no quote of its own) of a line the shard reader
/// verified by its evidence quote is content-verified — and says so.
#[test]
fn citation_of_a_shard_verified_finding_is_credited() {
    let ws = slugify_workspace();
    let evidence = special_evidence(ws.path(), 18, "char_list.insert(0, upper_dict)");
    let mut r = CitationResolver::new(ws.path()).with_shard_evidence(vec![evidence]);
    let report = r.verify_text(
        "- slugify/special.py:18 — uppercase pairs are inserted in reverse order.",
        ANSWER_SOURCE,
    );
    assert_eq!(
        (report.total, report.verified, report.shard_verified),
        (1, 1, 1),
        "{report:?}"
    );
    let status = GroundingStatus::from_report(&report, 0, Vec::new());
    assert!(
        status
            .counts_line()
            .contains("1 verified (1 by the review shard's evidence quote)"),
        "{}",
        status.counts_line()
    );
    assert_eq!(status.shard_verified, 1);
}

/// No credit without the evidence: another line, a wide range, a finding
/// whose file was edited after the shard read (fingerprint differs, even
/// though the quoted line is still there), a quote no longer at the line,
/// and a citation carrying its own (paraphrased) quote.
#[test]
fn shard_credit_needs_the_same_line_and_the_unchanged_file() {
    let ws = slugify_workspace();
    let at18 = special_evidence(ws.path(), 18, "char_list.insert(0, upper_dict)");
    let verdict = |evidence: Vec<ShardEvidence>, text: &str| {
        let mut r = CitationResolver::new(ws.path()).with_shard_evidence(evidence);
        r.check(&parse_citations(text).remove(0))
    };
    let location_only = |v: &CitationVerdict| matches!(v, CitationVerdict::LocationVerified { .. });
    assert!(location_only(&verdict(
        vec![at18.clone()],
        "slugify/special.py:12 reversed"
    )));
    assert!(location_only(&verdict(
        vec![at18.clone()],
        "slugify/special.py:4-30 reversed"
    )));
    assert!(location_only(&verdict(
        vec![ShardEvidence {
            quote: "insertions.append(upper_dict)".into(),
            ..at18.clone()
        }],
        "slugify/special.py:18 reversed"
    )));
    assert!(location_only(&verdict(
        vec![at18.clone()],
        "slugify/special.py:18 `upper_dict.reverse()` reversed"
    )));
    assert!(matches!(
        verdict(vec![at18.clone()], "slugify/special.py:18 reversed"),
        CitationVerdict::ShardVerified { line: 18, .. }
    ));

    // The file is edited after the shard read (a comment appended; line 18
    // unchanged): the evidence no longer describes this file.
    let path = ws.path().join("slugify/special.py");
    let mut text = fs::read_to_string(&path).unwrap();
    text.push_str("\n# edited after the shard read\n");
    fs::write(&path, text).unwrap();
    assert!(location_only(&verdict(
        vec![at18],
        "slugify/special.py:18 reversed"
    )));
}

/// Only a quoted EXPRESSION that occurs exactly once pins a line: a bare
/// name is defined on one line and used on others, and an expression found
/// at several lines does not say which one was meant — neither makes the
/// citation wrong (location-only).
#[test]
fn bare_names_and_repeated_expressions_never_make_a_citation_wrong() {
    let ws = slugify_workspace();
    let mut r = CitationResolver::new(ws.path());
    let mut check = |text: &str| r.check(&parse_citations(text).remove(0));
    for text in [
        "slugify/special.py:30 `add_uppercase_char` mutates its argument",
        "slugify/special.py:30 `add_uppercase_char()` mutates its argument",
        "slugify/special.py:40 `upper_dict)` is passed on (lines 14 and 18)",
    ] {
        assert!(
            matches!(check(text), CitationVerdict::LocationVerified { .. }),
            "{text}"
        );
    }
    assert!(matches!(
        check("slugify/special.py:40 `insertions.append(upper_dict)`"),
        CitationVerdict::WrongLine {
            actual_line: 14,
            ..
        }
    ));
}

#[test]
fn finding_heading_with_inline_code_quote_on_next_line_verifies() {
    let ws = slugify_workspace();
    let mut r = CitationResolver::new(ws.path());
    let text = "**FINDING: slugify/special.py:18 — `add_uppercase_char` inserts in reverse**\n\
                `char_list.insert(0, upper_dict)` reverses the order of insertions.";
    let citations = parse_citations(text);
    assert_eq!(citations.len(), 1);
    assert_eq!(
        citations[0].quote.as_deref(),
        Some("char_list.insert(0, upper_dict)")
    );
    assert!(matches!(
        r.check(&citations[0]),
        CitationVerdict::Verified { .. }
    ));

    let same_line_bold =
        "**FINDING: slugify/special.py:18 — reverse insertion.** `char_list.insert(0, upper_dict)` reverses insertions.";
    let citations2 = parse_citations(same_line_bold);
    assert_eq!(citations2.len(), 1);
    assert_eq!(
        citations2[0].quote.as_deref(),
        Some("char_list.insert(0, upper_dict)")
    );
    assert!(matches!(
        r.check(&citations2[0]),
        CitationVerdict::Verified { .. }
    ));
}

#[test]
fn conjoined_heading_with_numbered_fenced_block_and_prose_heading_fenced_block_verify() {
    let ws = slugify_workspace();
    let mut r = CitationResolver::new(ws.path());

    // Live review-slugify shape (20261022T191649Z-review-slugify-5492):
    // conjoined citations in a bold heading followed by a numbered fenced block,
    // plus a single-citation heading with a bare-name or prose code span
    // followed by a fenced code block.
    let text = "\
**1. `slugify/slugify.py:55` + `slugify/slugify.py:65` — `backend='auto'` can call a function that doesn't exist**
```python
55:     if backend == 'auto':
65:     result: str = getattr(module, 'anyascii' if backend == 'anyascii' else 'unidecode')(text)
```
The docstring at `slugify/slugify.py:207` (`allow_unicode uses NFKC without transliteration. backend='auto' prefers`) promises fallback works.

**3. `slugify/slugify.py:165` — `regex_pattern` is handed to `re.sub` unchecked**
```python
text = re.sub(pattern, DEFAULT_SEPARATOR, text)
```
";
    let citations = parse_citations(text);
    assert_eq!(citations.len(), 4, "{citations:#?}");
    assert_eq!(
        citations[0].quote.as_deref(),
        Some("     if backend == 'auto':")
    );
    assert_eq!(
        citations[1].quote.as_deref(),
        Some("     result: str = getattr(module, 'anyascii' if backend == 'anyascii' else 'unidecode')(text)")
    );
    assert_eq!(
        citations[3].quote.as_deref(),
        Some("text = re.sub(pattern, DEFAULT_SEPARATOR, text)")
    );

    let report = r.verify_text(text, ANSWER_SOURCE);
    assert_eq!(report.total, 4, "{report:#?}");
    assert_eq!(report.verified, 3, "{report:#?}");
    assert_eq!(report.location_verified, 1, "{report:#?}");
    assert_eq!(report.problem_count(), 0, "{report:#?}");
}

#[tokio::test]
async fn truncated_citations_and_oversized_deliverables_warn_and_withhold_clean_banner() {
    let ws = tempfile::tempdir().expect("tempdir");
    let big_rs: String = (1..=500)
        .map(|n| format!("pub fn item_{n}() {{}}\n"))
        .collect();
    fs::write(ws.path().join("many.rs"), big_rs).unwrap();

    // 1. 450 distinct citations where the first 400 verify and #401..=450 are
    // past the cap: `truncated_citations == 50` and `warning_note()` withholds clean ✅.
    let mut answer_450 = String::new();
    for n in 1..=450 {
        answer_450.push_str(&format!("- `item_{n}` at `many.rs:{n}`\n"));
    }
    let mut resolver = CitationResolver::new(ws.path());
    let report = resolver.verify_text(&answer_450, ANSWER_SOURCE);
    assert_eq!(report.total, 400);
    assert_eq!(report.verified, 400);
    assert_eq!(report.truncated_citations, 50);

    let status = GroundingStatus::from_report(&report, 0, Vec::new());
    let note = status
        .warning_note()
        .expect("omitted citations past 400 must warn");
    assert!(
        note.contains("50 citation(s) over the 400-per-source cap omitted"),
        "{note}"
    );
    assert!(note.contains("could not be verified"), "{note}");

    let base = crate::agent::failure_mode::FailureMode {
        restored_files: Vec::new(),
        kind: crate::agent::failure_mode::FailureKind::NoChange,
        evidence: "completed naturally".to_string(),
        advice: "-".to_string(),
    };
    let fm = crate::agent::failure_mode::with_citation_status(base.clone(), Some(&status));
    assert!(!fm.is_clean_success(), "{}", fm.cli_banner());
    assert!(fm.cli_banner().starts_with("⚠️"), "{}", fm.cli_banner());

    // 2. Written deliverable over 8 MiB (`MAX_FILE_BYTES`) is recorded in
    // `unreadable_deliverables` and surfaces in `warning_note()`.
    let oversized_md = "a".repeat(8 * 1024 * 1024 + 1024);
    fs::write(ws.path().join("REVIEW.md"), oversized_md).unwrap();
    let mut agent = gate_agent(ws.path()).await;
    agent
        .current_checkpoint
        .as_mut()
        .unwrap()
        .log_tool_call(crate::checkpoint::ToolCallLog {
            timestamp: chrono::Utc::now(),
            tool_name: "file_write".to_string(),
            arguments: serde_json::json!({"path": "REVIEW.md", "content": "..."}).to_string(),
            result: Some("ok".to_string()),
            success: true,
            duration_ms: Some(1),
        });
    answer(&mut agent, 1, "Verified `item_1` at `many.rs:1`.");
    assert_eq!(agent.citation_gate(true), None);
    let deliv_status = agent.grounding_status().expect("status recorded");
    assert_eq!(
        deliv_status.unreadable_deliverables,
        vec!["REVIEW.md".to_string()]
    );
    let deliv_note = deliv_status
        .warning_note()
        .expect("unreadable deliverable must warn");
    assert!(deliv_note.contains("REVIEW.md"), "{deliv_note}");
    let deliv_fm = crate::agent::failure_mode::with_citation_status(base, Some(&deliv_status));
    assert!(!deliv_fm.is_clean_success(), "{}", deliv_fm.cli_banner());
}

#[test]
fn capped_bare_name_index_reports_unverifiable_instead_of_missing_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let sub = dir.path().join("src/nested");
    fs::create_dir_all(&sub).unwrap();
    fs::write(sub.join("a_first.rs"), "pub fn first_sym() {}\n").unwrap();
    fs::write(sub.join("b_second.rs"), "pub fn second_sym() {}\n").unwrap();
    fs::write(sub.join("c_third.rs"), "pub fn third_sym() {}\n").unwrap();

    // Exact cap (3 files, cap 3) completes cleanly: missing bare name is still MissingFile.
    let mut complete = CitationResolver::new(dir.path()).with_max_index_entries(3);
    assert_eq!(
        complete.check(&cite("absent.rs", 1, 1, Some("nope"))),
        CitationVerdict::MissingFile
    );

    // Overflowing cap (3 files, cap 1) marks the bare-name index incomplete:
    // whichever bare name fell past the 1-entry cap must be Unverifiable, never MissingFile,
    // while its exact relative path still resolves via `confine` -> `Verified`.
    let mut capped = CitationResolver::new(dir.path()).with_max_index_entries(1);
    let indexed = capped.index().to_vec();
    assert_eq!(indexed.len(), 1);
    let unindexed_name = ["a_first.rs", "b_second.rs", "c_third.rs"]
        .into_iter()
        .find(|name| !indexed[0].ends_with(name))
        .expect("two files excluded by cap 1");
    let expected_sym = match unindexed_name {
        "a_first.rs" => "first_sym",
        "b_second.rs" => "second_sym",
        _ => "third_sym",
    };

    let bare_verdict = capped.check(&cite(unindexed_name, 1, 1, Some(expected_sym)));
    assert!(
        matches!(bare_verdict, CitationVerdict::Unverifiable { .. }),
        "bare name excluded by capped index must be Unverifiable, not MissingFile: {bare_verdict:?}"
    );

    let full_path = format!("src/nested/{unindexed_name}");
    assert_eq!(
        capped.check(&cite(&full_path, 1, 1, Some(expected_sym))),
        CitationVerdict::Verified { file: full_path }
    );
}

#[cfg(unix)]
#[test]
fn walk_error_in_bare_name_index_reports_unverifiable_instead_of_missing_file() {
    use std::os::unix::fs::PermissionsExt;

    if unsafe { libc::geteuid() } == 0 {
        return;
    }

    let dir = tempfile::tempdir().expect("tempdir");
    let readable = dir.path().join("src/open");
    let locked = dir.path().join("src/locked");
    fs::create_dir_all(&readable).unwrap();
    fs::create_dir_all(&locked).unwrap();
    fs::write(readable.join("visible.rs"), "pub fn visible_fn() {}\n").unwrap();
    fs::write(locked.join("hidden.rs"), "pub fn hidden_fn() {}\n").unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();

    let mut resolver = CitationResolver::new(dir.path());
    let hidden_verdict = resolver.check(&cite("hidden.rs", 1, 1, Some("hidden_fn")));
    let bare_visible_verdict = resolver.check(&cite("visible.rs", 1, 1, Some("visible_fn")));
    let direct_visible_verdict =
        resolver.check(&cite("src/open/visible.rs", 1, 1, Some("visible_fn")));

    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();

    assert!(
        matches!(hidden_verdict, CitationVerdict::Unverifiable { .. }),
        "bare name behind unreadable directory must be Unverifiable, not MissingFile: {hidden_verdict:?}"
    );
    assert!(
        matches!(bare_visible_verdict, CitationVerdict::Unverifiable { .. }),
        "bare name with 1 survivor beside unreadable directory must be Unverifiable, not Verified: {bare_visible_verdict:?}"
    );
    assert_eq!(
        direct_visible_verdict,
        CitationVerdict::Verified {
            file: "src/open/visible.rs".to_string()
        }
    );
}

#[test]
fn single_line_quote_return_x_across_newline_at_line_1_is_not_verified() {
    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(dir.path().join("file.rs"), "return\nx\n").unwrap();

    let mut resolver = CitationResolver::new(dir.path());
    let report = resolver.verify_text("file.rs:1 `return x`", ANSWER_SOURCE);
    assert_eq!(report.total, 1);
    assert_eq!(
        report.verified, 0,
        "cross-line `return\\nx` must never verify one-line quote `return x`: {report:?}"
    );
    let c = parse_citations("file.rs:1 `return x`").remove(0);
    assert!(
        !matches!(resolver.check(&c), CitationVerdict::Verified { .. }),
        "file.rs:1 `return x` across `return\\nx\\n` must not be Verified"
    );

    // Wildcard multi-line match (`14` and `18`) cited only at `14` must not verify,
    // while citing the full `14-18` range containing every matched line verifies.
    let slug_ws = slugify_workspace();
    let mut slug_r = CitationResolver::new(slug_ws.path());
    let partial_cite = parse_citations(
        "slugify/special.py:14 `insertions.append(upper_dict) .. char_list.insert(0, upper_dict)`",
    )
    .remove(0);
    assert!(
        matches!(
            slug_r.check(&partial_cite),
            CitationVerdict::LocationVerified { .. }
        ),
        "citing only one endpoint of a multi-line wildcard quote must not be Verified"
    );
    let full_cite = parse_citations(
        "slugify/special.py:14-18 `insertions.append(upper_dict) .. char_list.insert(0, upper_dict)`",
    )
    .remove(0);
    assert!(
        matches!(slug_r.check(&full_cite), CitationVerdict::Verified { .. }),
        "citing the full range covering all matched lines must be Verified"
    );
}

#[cfg(unix)]
#[test]
fn bare_name_with_in_repo_symlink_or_basename_twin_beside_omitted_entries_is_unverifiable() {
    use std::os::unix::fs::symlink;

    // 1. In-repo symlink (`src/alias.rs` -> `src/real.rs`): bare `alias.rs:1`
    // must report `Unverifiable`, never `MissingFile`.
    let dir1 = tempfile::tempdir().expect("tempdir");
    fs::create_dir_all(dir1.path().join("src")).unwrap();
    fs::write(dir1.path().join("src/real.rs"), "pub fn real_fn() {}\n").unwrap();
    symlink(
        dir1.path().join("src/real.rs"),
        dir1.path().join("src/alias.rs"),
    )
    .unwrap();
    let mut r1 = CitationResolver::new(dir1.path());
    let alias_verdict = r1.check(&cite("alias.rs", 1, 1, Some("real_fn")));
    assert!(
        matches!(alias_verdict, CitationVerdict::Unverifiable { .. }),
        "bare name of in-repo symlink must be Unverifiable, never MissingFile: {alias_verdict:?}"
    );
    assert_eq!(
        r1.check(&cite("src/real.rs", 1, 1, Some("real_fn"))),
        CitationVerdict::Verified {
            file: "src/real.rs".to_string()
        }
    );

    // 2. Basename twin beside a dropped symlink (`src/twin.rs` + `other/twin.rs` symlink):
    // bare `twin.rs:1` must be `Unverifiable`, never `Verified`.
    let dir2 = tempfile::tempdir().expect("tempdir");
    fs::create_dir_all(dir2.path().join("src")).unwrap();
    fs::create_dir_all(dir2.path().join("other")).unwrap();
    fs::write(dir2.path().join("src/twin.rs"), "pub fn twin_fn() {}\n").unwrap();
    fs::write(
        dir2.path().join("src/target_other.rs"),
        "pub fn other_fn() {}\n",
    )
    .unwrap();
    symlink(
        dir2.path().join("src/target_other.rs"),
        dir2.path().join("other/twin.rs"),
    )
    .unwrap();
    let mut r2 = CitationResolver::new(dir2.path());
    let symlink_twin_verdict = r2.check(&cite("twin.rs", 1, 1, Some("twin_fn")));
    assert!(
        matches!(symlink_twin_verdict, CitationVerdict::Unverifiable { .. }),
        "basename twin beside dropped symlink must be Unverifiable, not Verified: {symlink_twin_verdict:?}"
    );
    assert_eq!(
        r2.check(&cite("src/twin.rs", 1, 1, Some("twin_fn"))),
        CitationVerdict::Verified {
            file: "src/twin.rs".to_string()
        }
    );

    // 3. Basename twin beside a pruned private/dot directory (`src/twin.rs` + `.private/twin.rs`):
    // bare `twin.rs:1` must be `Unverifiable`, never `Verified`.
    let dir3 = tempfile::tempdir().expect("tempdir");
    fs::create_dir_all(dir3.path().join("src")).unwrap();
    fs::create_dir_all(dir3.path().join(".private")).unwrap();
    fs::write(dir3.path().join("src/twin.rs"), "pub fn twin_fn() {}\n").unwrap();
    fs::write(
        dir3.path().join(".private/twin.rs"),
        "pub fn private_twin_fn() {}\n",
    )
    .unwrap();
    let mut r3 = CitationResolver::new(dir3.path());
    let dot_twin_verdict = r3.check(&cite("twin.rs", 1, 1, Some("twin_fn")));
    assert!(
        matches!(dot_twin_verdict, CitationVerdict::Unverifiable { .. }),
        "basename twin beside pruned private/dot dir must be Unverifiable, not Verified: {dot_twin_verdict:?}"
    );
    assert_eq!(
        r3.check(&cite("src/twin.rs", 1, 1, Some("twin_fn"))),
        CitationVerdict::Verified {
            file: "src/twin.rs".to_string()
        }
    );

    // 4. Exempt depth-1 `.git`, `target`, `node_modules` directories do NOT
    // mark a clean repo's bare-name index incomplete.
    let dir4 = tempfile::tempdir().expect("tempdir");
    fs::create_dir_all(dir4.path().join("src")).unwrap();
    fs::create_dir_all(dir4.path().join("target")).unwrap();
    fs::create_dir_all(dir4.path().join("node_modules")).unwrap();
    fs::write(dir4.path().join("src/clean.rs"), "pub fn clean_fn() {}\n").unwrap();
    assert!(std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(dir4.path())
        .status()
        .expect("git init")
        .success());
    let mut r4 = CitationResolver::new(dir4.path());
    assert_eq!(
        r4.check(&cite("clean.rs", 1, 1, Some("clean_fn"))),
        CitationVerdict::Verified {
            file: "src/clean.rs".to_string()
        }
    );
}
