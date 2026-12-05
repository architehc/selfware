use super::*;
use std::path::Path;

#[test]
fn test_planning_strategy_detection() {
    let planner = EvolutionPlanner::new(
        "Optimize the agent loop".to_string(),
        20,
        10000,
        PathBuf::from("."),
    );

    let keywords = extract_keywords("Optimize the agent loop");
    let strategy = planner.determine_strategy(&keywords);

    // Should detect introspection-first for "optimize"
    match strategy {
        PlanningStrategy::IntrospectionFirst => (),
        _ => panic!("Expected IntrospectionFirst strategy"),
    }
}

#[test]
fn test_risk_assessment() {
    let planner = EvolutionPlanner::new("Fix bug".to_string(), 20, 10000, PathBuf::from("."));

    let phases = vec![];
    let files = vec![PathBuf::from("src/main.rs")];

    let risk = planner.assess_risk(&phases, &files);
    assert!(matches!(risk, RiskLevel::Low | RiskLevel::Medium));
}

// =========================================================================
// ActionType tests
// =========================================================================

#[test]
fn test_action_type_as_str_introspect() {
    assert_eq!(ActionType::Introspect.as_str(), "introspect");
}

#[test]
fn test_action_type_as_str_query() {
    assert_eq!(ActionType::Query.as_str(), "query");
}

#[test]
fn test_action_type_as_str_read() {
    assert_eq!(ActionType::Read.as_str(), "read");
}

#[test]
fn test_action_type_as_str_impact_analysis() {
    assert_eq!(ActionType::ImpactAnalysis.as_str(), "impact_analysis");
}

#[test]
fn test_action_type_as_str_modify() {
    assert_eq!(ActionType::Modify.as_str(), "modify");
}

#[test]
fn test_action_type_as_str_verify() {
    assert_eq!(ActionType::Verify.as_str(), "verify");
}

#[test]
fn test_action_type_as_str_test() {
    assert_eq!(ActionType::Test.as_str(), "test");
}

#[test]
fn test_action_type_as_str_complete() {
    assert_eq!(ActionType::Complete.as_str(), "complete");
}

// =========================================================================
// RiskLevel tests
// =========================================================================

#[test]
fn test_risk_level_as_str_low() {
    assert_eq!(RiskLevel::Low.as_str(), "low");
}

#[test]
fn test_risk_level_as_str_medium() {
    assert_eq!(RiskLevel::Medium.as_str(), "medium");
}

#[test]
fn test_risk_level_as_str_high() {
    assert_eq!(RiskLevel::High.as_str(), "high");
}

#[test]
fn test_risk_level_as_str_critical() {
    assert_eq!(RiskLevel::Critical.as_str(), "critical");
}

// =========================================================================
// ActionType serialization tests
// =========================================================================

#[test]
fn test_action_type_serde_roundtrip() {
    let actions = vec![
        ActionType::Introspect,
        ActionType::Query,
        ActionType::Read,
        ActionType::ImpactAnalysis,
        ActionType::Modify,
        ActionType::Verify,
        ActionType::Test,
        ActionType::Complete,
    ];
    for action in actions {
        let json = serde_json::to_string(&action).unwrap();
        let parsed: ActionType = serde_json::from_str(&json).unwrap();
        assert_eq!(action.as_str(), parsed.as_str());
    }
}

#[test]
fn test_risk_level_serde_roundtrip() {
    let levels = vec![
        RiskLevel::Low,
        RiskLevel::Medium,
        RiskLevel::High,
        RiskLevel::Critical,
    ];
    for level in levels {
        let json = serde_json::to_string(&level).unwrap();
        let parsed: RiskLevel = serde_json::from_str(&json).unwrap();
        assert_eq!(level.as_str(), parsed.as_str());
    }
}

// =========================================================================
// determine_strategy tests
// =========================================================================

#[test]
fn test_strategy_fix_bug_is_targeted() {
    let planner = EvolutionPlanner::new(
        "Fix the failing test".to_string(),
        20,
        10000,
        PathBuf::from("."),
    );
    let keywords = extract_keywords("Fix the failing test");
    let strategy = planner.determine_strategy(&keywords);
    assert!(matches!(strategy, PlanningStrategy::TargetedChange));
}

#[test]
fn test_strategy_error_is_targeted() {
    let planner = EvolutionPlanner::new(
        "Resolve error in parser".to_string(),
        20,
        10000,
        PathBuf::from("."),
    );
    let keywords = extract_keywords("Resolve error in parser");
    let strategy = planner.determine_strategy(&keywords);
    assert!(matches!(strategy, PlanningStrategy::TargetedChange));
}

#[test]
fn test_strategy_refactor_is_introspection() {
    let planner = EvolutionPlanner::new(
        "Refactor the agent module".to_string(),
        20,
        10000,
        PathBuf::from("."),
    );
    let keywords = extract_keywords("Refactor the agent module");
    let strategy = planner.determine_strategy(&keywords);
    assert!(matches!(strategy, PlanningStrategy::IntrospectionFirst));
}

#[test]
fn test_strategy_improve_is_introspection() {
    let planner = EvolutionPlanner::new(
        "Improve error handling".to_string(),
        20,
        10000,
        PathBuf::from("."),
    );
    let keywords = extract_keywords("Improve error handling");
    let strategy = planner.determine_strategy(&keywords);
    assert!(matches!(strategy, PlanningStrategy::IntrospectionFirst));
}

#[test]
fn test_strategy_add_is_exploratory() {
    let planner = EvolutionPlanner::new(
        "Add new logging module".to_string(),
        20,
        10000,
        PathBuf::from("."),
    );
    let keywords = extract_keywords("Add new logging module");
    let strategy = planner.determine_strategy(&keywords);
    assert!(matches!(strategy, PlanningStrategy::Exploratory));
}

#[test]
fn test_strategy_implement_is_exploratory() {
    let planner = EvolutionPlanner::new(
        "Implement rate limiting".to_string(),
        20,
        10000,
        PathBuf::from("."),
    );
    let keywords = extract_keywords("Implement rate limiting");
    let strategy = planner.determine_strategy(&keywords);
    assert!(matches!(strategy, PlanningStrategy::Exploratory));
}

#[test]
fn test_strategy_understand_is_exploratory() {
    let planner = EvolutionPlanner::new(
        "understand the codebase".to_string(),
        20,
        10000,
        PathBuf::from("."),
    );
    let keywords = extract_keywords("understand the codebase");
    let strategy = planner.determine_strategy(&keywords);
    assert!(matches!(strategy, PlanningStrategy::Exploratory));
}

#[test]
fn test_strategy_default_is_introspection() {
    let planner = EvolutionPlanner::new(
        "do something general".to_string(),
        20,
        10000,
        PathBuf::from("."),
    );
    let keywords = extract_keywords("do something general");
    let strategy = planner.determine_strategy(&keywords);
    assert!(matches!(strategy, PlanningStrategy::IntrospectionFirst));
}

// =========================================================================
// assess_risk tests
// =========================================================================

#[test]
fn test_risk_safety_file_is_critical() {
    let planner = EvolutionPlanner::new("change safety".to_string(), 20, 10000, PathBuf::from("."));
    let files = vec![PathBuf::from("src/safety/checker.rs")];
    let risk = planner.assess_risk(&[], &files);
    assert!(matches!(risk, RiskLevel::Critical));
}

#[test]
fn test_risk_evolution_file_is_critical() {
    let planner = EvolutionPlanner::new("edit core".to_string(), 20, 10000, PathBuf::from("."));
    let files = vec![PathBuf::from("src/evolution/mod.rs")];
    let risk = planner.assess_risk(&[], &files);
    assert!(matches!(risk, RiskLevel::Critical));
}

#[test]
fn test_risk_many_files_is_high() {
    let planner = EvolutionPlanner::new("update docs".to_string(), 20, 10000, PathBuf::from("."));
    let files: Vec<PathBuf> = (0..15)
        .map(|i| PathBuf::from(format!("src/file{}.rs", i)))
        .collect();
    let risk = planner.assess_risk(&[], &files);
    assert!(matches!(risk, RiskLevel::High));
}

#[test]
fn test_risk_api_goal_is_high() {
    let planner = EvolutionPlanner::new(
        "change the public api".to_string(),
        20,
        10000,
        PathBuf::from("."),
    );
    let files = vec![PathBuf::from("src/lib.rs")];
    let risk = planner.assess_risk(&[], &files);
    assert!(matches!(risk, RiskLevel::High));
}

#[test]
fn test_risk_modify_is_medium() {
    let planner = EvolutionPlanner::new(
        "modify config loader".to_string(),
        20,
        10000,
        PathBuf::from("."),
    );
    let files = vec![PathBuf::from("src/config.rs")];
    let risk = planner.assess_risk(&[], &files);
    assert!(matches!(risk, RiskLevel::Medium));
}

#[test]
fn test_risk_simple_task_is_low() {
    let planner = EvolutionPlanner::new("read docs".to_string(), 20, 10000, PathBuf::from("."));
    let files = vec![PathBuf::from("README.md")];
    let risk = planner.assess_risk(&[], &files);
    assert!(matches!(risk, RiskLevel::Low));
}

// =========================================================================
// define_success_criteria tests
// =========================================================================

#[test]
fn test_success_criteria_always_has_compiles() {
    let planner = EvolutionPlanner::new("anything".to_string(), 20, 10000, PathBuf::from("."));
    let criteria = planner.define_success_criteria(&[]);
    assert!(criteria.iter().any(|c| c.contains("compiles")));
}

#[test]
fn test_success_criteria_always_has_tests_pass() {
    let planner = EvolutionPlanner::new("anything".to_string(), 20, 10000, PathBuf::from("."));
    let criteria = planner.define_success_criteria(&[]);
    assert!(criteria.iter().any(|c| c.contains("tests pass")));
}

#[test]
fn test_success_criteria_fix_adds_resolved() {
    let planner = EvolutionPlanner::new("fix bug".to_string(), 20, 10000, PathBuf::from("."));
    let criteria = planner.define_success_criteria(&["fix".to_string()]);
    assert!(criteria.iter().any(|c| c.contains("resolved")));
}

#[test]
fn test_success_criteria_optimize_adds_performance() {
    let planner = EvolutionPlanner::new("optimize".to_string(), 20, 10000, PathBuf::from("."));
    let criteria = planner.define_success_criteria(&["optimize".to_string()]);
    assert!(criteria.iter().any(|c| c.contains("Performance")));
}

#[test]
fn test_success_criteria_test_adds_coverage() {
    let planner = EvolutionPlanner::new("test".to_string(), 20, 10000, PathBuf::from("."));
    let criteria = planner.define_success_criteria(&["test".to_string()]);
    assert!(criteria.iter().any(|c| c.contains("cover")));
}

// =========================================================================
// is_source_file tests
// =========================================================================

#[test]
fn test_is_source_file_rs() {
    assert!(EvolutionPlanner::is_source_file(Path::new("src/main.rs")));
}

#[test]
fn test_is_source_file_py() {
    assert!(EvolutionPlanner::is_source_file(Path::new("script.py")));
}

#[test]
fn test_is_source_file_js() {
    assert!(EvolutionPlanner::is_source_file(Path::new("app.js")));
}

#[test]
fn test_is_source_file_ts() {
    assert!(EvolutionPlanner::is_source_file(Path::new("app.ts")));
}

#[test]
fn test_is_source_file_go() {
    assert!(EvolutionPlanner::is_source_file(Path::new("main.go")));
}

#[test]
fn test_is_source_file_java() {
    assert!(EvolutionPlanner::is_source_file(Path::new("App.java")));
}

#[test]
fn test_is_source_file_txt_not() {
    assert!(!EvolutionPlanner::is_source_file(Path::new("readme.txt")));
}

#[test]
fn test_is_source_file_toml_not() {
    assert!(!EvolutionPlanner::is_source_file(Path::new("Cargo.toml")));
}

#[test]
fn test_is_source_file_no_extension_not() {
    assert!(!EvolutionPlanner::is_source_file(Path::new("Makefile")));
}

// =========================================================================
// PlanPhase struct tests
// =========================================================================

#[test]
fn test_plan_phase_serialization() {
    let phase = PlanPhase {
        phase: 1,
        action: ActionType::Introspect,
        target: "src/main.rs".to_string(),
        params: HashMap::new(),
        reason: "Understand the codebase".to_string(),
        estimated_tokens: 1000,
        dependencies: vec![],
    };
    let json = serde_json::to_string(&phase).unwrap();
    assert!(json.contains("introspect"));
    assert!(json.contains("src/main.rs"));
}

#[test]
fn test_plan_phase_with_dependencies() {
    let phase = PlanPhase {
        phase: 3,
        action: ActionType::Modify,
        target: "src/lib.rs".to_string(),
        params: HashMap::from([("goal".to_string(), "add feature".to_string())]),
        reason: "Apply changes".to_string(),
        estimated_tokens: 2000,
        dependencies: vec![1, 2],
    };
    assert_eq!(phase.dependencies, vec![1, 2]);
}

// =========================================================================
// EvolutionPlan struct tests
// =========================================================================

#[test]
fn test_evolution_plan_serialization() {
    let plan = EvolutionPlan {
        goal: "Test goal".to_string(),
        phases: vec![],
        estimated_tokens: 0,
        token_budget: 10000,
        iteration_budget: 20,
        risk: RiskLevel::Low,
        success_criteria: vec!["Code compiles".to_string()],
        truncated: false,
        ranking_truncated: false,
        incomplete_corpus: false,
        dirs_not_walked: 0,
        files_unreadable: 0,
        gitignore_error: None,
    };
    let json = serde_json::to_string(&plan).unwrap();
    assert!(json.contains("Test goal"));
    assert!(json.contains("low"));
}

// =========================================================================
// ImpactAnalysis / CallerInfo struct tests
// =========================================================================

#[test]
fn test_caller_info_serialization() {
    let info = CallerInfo {
        file: "src/main.rs".to_string(),
        line: 42,
        context: "References config".to_string(),
    };
    let json = serde_json::to_string(&info).unwrap();
    assert!(json.contains("src/main.rs"));
    assert!(json.contains("42"));
}

#[test]
fn test_impact_analysis_serialization() {
    let analysis = ImpactAnalysis {
        target_file: "src/lib.rs".to_string(),
        target_symbol: Some("my_fn".to_string()),
        direct_callers: vec![],
        transitive_deps: vec![],
        tests_affected: vec!["test_my_fn".to_string()],
        estimated_files_to_update: 0,
        suggested_order: vec!["Update callers".to_string()],
        match_precision: HEURISTIC_MATCH_PRECISION.to_string(),
        note: HEURISTIC_IMPACT_NOTE.to_string(),
        truncated: false,
        incomplete_corpus: false,
        dirs_not_walked: 0,
        files_unreadable: 0,
        gitignore_error: None,
    };
    let json = serde_json::to_string(&analysis).unwrap();
    assert!(json.contains("src/lib.rs"));
    assert!(json.contains("my_fn"));
    assert!(json.contains("test_my_fn"));
    assert!(json.contains("heuristic_lexical"));
}

/// The impact walk never reads a denied file: "contains <symbol>" would be
/// an oracle on `.env`'s content.
#[tokio::test]
async fn impact_walk_skips_denied_files() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_path_buf();
    let target = root.join("target_mod.rs");
    std::fs::write(&target, "pub fn t() {}\n").unwrap();
    std::fs::write(root.join(".env"), "SECRET=sk-live-123\n").unwrap();
    std::fs::write(root.join("user.rs"), "use target_mod; // sk-live-123\n").unwrap();
    let analysis = analyze_impact(&target, Some("sk-live-123"), &root)
        .await
        .unwrap();
    let files: Vec<&str> = analysis
        .direct_callers
        .iter()
        .map(|c| c.file.as_str())
        .collect();
    assert!(files.iter().all(|f| !f.ends_with(".env")), "{files:?}");
    assert!(files.iter().any(|f| f.ends_with("user.rs")), "{files:?}");
}

#[tokio::test]
async fn impact_analysis_uses_identifier_boundaries_and_import_syntax_not_substrings() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_path_buf();
    let target = root.join("utils.rs");
    std::fs::write(&target, "pub fn id() -> u32 { 1 }\n").unwrap();

    // False-positive candidates: substring `valid` (contains `id`), comments,
    // string literals, and unimported identifier `utils` in prose/locals.
    std::fs::write(
        root.join("unrelated.rs"),
        "// id from utils\npub fn validate(valid: bool) -> &'static str {\n    let utils = \"id in utils\";\n    if valid { utils } else { \"ok\" }\n}\n",
    )
    .unwrap();

    // True caller using identifier `id` / qualified `utils::id()`.
    std::fs::write(
        root.join("real_caller.rs"),
        "pub fn call() -> u32 {\n    crate::utils::id()\n}\n",
    )
    .unwrap();

    // False-positive transitive dep mentioning `real_caller` only in a comment/string/substring.
    std::fs::write(
        root.join("noise_downstream.rs"),
        "// real_caller note\npub fn real_caller_count() -> &'static str { \"real_caller\" }\n",
    )
    .unwrap();

    // Real transitive module consumer importing `real_caller`.
    std::fs::write(
        root.join("true_downstream.rs"),
        "use crate::real_caller;\npub fn top() -> u32 { real_caller::call() }\n",
    )
    .unwrap();

    let analysis = analyze_impact(&target, Some("id"), &root).await.unwrap();
    assert_eq!(analysis.match_precision, HEURISTIC_MATCH_PRECISION);
    assert!(analysis.note.contains("heuristic"));

    let callers: Vec<&str> = analysis
        .direct_callers
        .iter()
        .map(|c| c.file.as_str())
        .collect();
    assert_eq!(callers.len(), 1, "unexpected callers: {callers:?}");
    assert!(callers[0].ends_with("real_caller.rs"));

    assert_eq!(
        analysis.transitive_deps.len(),
        1,
        "unexpected transitive_deps: {:?}",
        analysis.transitive_deps
    );
    assert!(analysis.transitive_deps[0].ends_with("true_downstream.rs"));
}

#[test]
fn js_ts_module_stem_ignores_comments_and_non_module_strings_on_import_lines() {
    use super::super::parser::{mask_code_preserving_layout, Language};

    for lang in [Language::TypeScript, Language::JavaScript] {
        for non_match in [
            r#"import { foo } from "other"; // widget"#,
            r#"import { foo } from "other"; /* widget */"#,
            r#"import { foo } from "other"; const s = "widget";"#,
            r#"import { foo } from "other"; const s = 'from "./widget"';"#,
            r#"export { foo } from "other"; // widget"#,
            r#"export { foo } from "other"; const s = "widget";"#,
            r#"const x = require("other"); // widget"#,
            r#"const x = require("other"); const s = "widget";"#,
            r#"// import { foo } from "./widget";"#,
            r#"const msg = 'import { foo } from "./widget"';"#,
            r#"import { widget_helper } from "./other";"#,
            r#"import { foo } from "./widget_helper";"#,
        ] {
            let masked = mask_code_preserving_layout(non_match, lang);
            assert!(
                !line_references_module_stem(non_match, &masked, "widget", lang),
                "expected {lang:?} line NOT to match stem 'widget': {non_match}"
            );
        }

        for expected_match in [
            r#"import { widget } from "./other";"#,
            r#"import { foo } from "./widget";"#,
            r#"import { foo } from '../ui/widget.ts';"#,
            r#"import "./widget";"#,
            r#"export { foo } from "./widget";"#,
            r#"export { widget } from "./other";"#,
            r#"const w = require("./widget");"#,
            r#"const w = await import("./widget");"#,
        ] {
            let masked = mask_code_preserving_layout(expected_match, lang);
            assert!(
                line_references_module_stem(expected_match, &masked, "widget", lang),
                "expected {lang:?} line to match stem 'widget': {expected_match}"
            );
        }
    }
}

#[tokio::test]
async fn impact_analysis_js_ts_ignores_comment_and_string_stems_on_import_lines() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_path_buf();
    let target = root.join("widget.ts");
    std::fs::write(&target, "export function renderWidget() { return 1; }\n").unwrap();

    // Comment-only and non-module-string mentions of `widget` on import lines must not match.
    std::fs::write(
        root.join("noise.ts"),
        "import { foo } from \"other\"; // widget\nimport { bar } from \"other\"; const label = \"widget\";\n",
    )
    .unwrap();

    // Genuine module import from `./widget` must match.
    std::fs::write(
        root.join("consumer.ts"),
        "import { foo } from \"./widget\";\nexport const x = foo;\n",
    )
    .unwrap();

    let analysis = analyze_impact(&target, Some("nonexistent_sym"), &root)
        .await
        .unwrap();
    let callers: Vec<&str> = analysis
        .direct_callers
        .iter()
        .map(|c| c.file.as_str())
        .collect();
    assert_eq!(callers.len(), 1, "unexpected callers: {callers:?}");
    assert!(callers[0].ends_with("consumer.ts"), "{callers:?}");
}

#[tokio::test]
async fn planner_preserves_relevance_order_and_marks_truncated_when_caps_drop_files() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_path_buf();
    std::fs::create_dir_all(root.join("src")).unwrap();

    // Lexicographically first, but weak single signature match.
    std::fs::write(
        root.join("src/aaa_weak.rs"),
        "pub fn helper(beacon_signal: i32) -> i32 {\n    beacon_signal\n}\n",
    )
    .unwrap();
    // Intermediate matches so >3 files match `beacon_signal` (triggers `.take(3)` truncation).
    std::fs::write(
        root.join("src/mmm_mid_one.rs"),
        "pub fn beacon_signal_one() {}\n",
    )
    .unwrap();
    std::fs::write(
        root.join("src/nnn_mid_two.rs"),
        "pub fn beacon_signal_two() {}\n",
    )
    .unwrap();
    // Lexicographically last, but overwhelmingly highest BM25 relevance for `beacon_signal`.
    std::fs::write(
        root.join("src/zzz_strong.rs"),
        "//! beacon_signal core module\npub fn beacon_signal() {}\npub fn beacon_signal_dispatch() {}\npub fn beacon_signal_verify() {}\n",
    )
    .unwrap();

    let planner = EvolutionPlanner::new(
        "Refactor beacon_signal handling".to_string(),
        20,
        10_000,
        root.clone(),
    );
    let plan = planner.generate_plan().await.unwrap();
    assert!(
        plan.truncated,
        "expected truncated=true when 4 files are cut to .take(3): {plan:?}"
    );
    assert!(plan.ranking_truncated);

    // Phase 3 starts the per-file `depth=signatures` introspect steps; first must be `zzz_strong.rs`.
    let sig_targets: Vec<&str> = plan
        .phases
        .iter()
        .filter(|p| {
            matches!(p.action, ActionType::Introspect)
                && p.params.get("depth").map(String::as_str) == Some("signatures")
        })
        .map(|p| p.target.as_str())
        .collect();
    assert_eq!(sig_targets.len(), 3, "{sig_targets:?}");
    assert!(
        sig_targets[0].ends_with("zzz_strong.rs"),
        "highest-relevance file must lead instead of lexicographic sort: {sig_targets:?}"
    );
}
