use super::*;

#[test]
fn test_action_cost_multipliers() {
    assert!((ContextAction::Inspect.cost_multiplier() - 0.06).abs() < f64::EPSILON);
    assert!((ContextAction::ReadFull.cost_multiplier() - 1.0).abs() < f64::EPSILON);
    assert!((ContextAction::Alter.cost_multiplier() - 1.5).abs() < f64::EPSILON);
    assert!((ContextAction::BuildNew.cost_multiplier() - 2.0).abs() < f64::EPSILON);
}

#[test]
fn test_fusion_multipliers() {
    assert!((FusionLevel::Binary.multiplier() - 1.0).abs() < f64::EPSILON);
    assert!((FusionLevel::Trinary.multiplier() - 2.5).abs() < f64::EPSILON);
    assert!((FusionLevel::Quaternary.multiplier() - 4.0).abs() < f64::EPSILON);
}

#[test]
fn test_action_from_str_loose() {
    assert_eq!(
        ContextAction::from_str_loose("inspect"),
        Some(ContextAction::Inspect)
    );
    assert_eq!(
        ContextAction::from_str_loose("READ"),
        Some(ContextAction::ReadFull)
    );
    assert_eq!(
        ContextAction::from_str_loose("edit"),
        Some(ContextAction::Alter)
    );
    assert_eq!(
        ContextAction::from_str_loose("commit"),
        Some(ContextAction::Ship)
    );
    assert_eq!(ContextAction::from_str_loose("unknown"), None);
}

#[test]
fn test_is_cargo_op() {
    assert!(ContextAction::Verify.is_cargo_op());
    assert!(ContextAction::Test.is_cargo_op());
    assert!(!ContextAction::Inspect.is_cargo_op());
    assert!(!ContextAction::Alter.is_cargo_op());
}

#[test]
fn test_estimate_action_cost_nonexistent() {
    // fits_in_budget reads the global budget atomics; hold+reset them so a
    // concurrent budget-mutating test can't perturb the result.
    let _budget = crate::test_support::BudgetGuard::hold();
    let est = estimate_action_cost(
        ContextAction::ReadFull,
        Path::new("/nonexistent/file.rs"),
        FusionLevel::Binary,
    );
    // Should use fallback of 500 tokens
    assert_eq!(est.estimated_tokens, 500);
    assert!(est.fits_in_budget);
}

#[test]
fn test_estimate_action_cost_fusion_scaling() {
    let _budget = crate::test_support::BudgetGuard::hold();
    let binary = estimate_action_cost(
        ContextAction::ReadFull,
        Path::new("/nonexistent/file.rs"),
        FusionLevel::Binary,
    );
    let trinary = estimate_action_cost(
        ContextAction::ReadFull,
        Path::new("/nonexistent/file.rs"),
        FusionLevel::Trinary,
    );
    let quaternary = estimate_action_cost(
        ContextAction::ReadFull,
        Path::new("/nonexistent/file.rs"),
        FusionLevel::Quaternary,
    );

    assert!(trinary.estimated_tokens > binary.estimated_tokens);
    assert!(quaternary.estimated_tokens > trinary.estimated_tokens);
}

#[test]
fn test_cargo_op_adds_overhead() {
    let verify = estimate_action_cost(
        ContextAction::Verify,
        Path::new("/nonexistent/file.rs"),
        FusionLevel::Binary,
    );
    let inspect = estimate_action_cost(
        ContextAction::Inspect,
        Path::new("/nonexistent/file.rs"),
        FusionLevel::Binary,
    );
    // Verify should have more time due to cargo overhead
    assert!(verify.estimated_time_ms > inspect.estimated_time_ms);
}

#[test]
fn test_update_and_read_budget() {
    let _budget = crate::test_support::BudgetGuard::hold();
    update_budget(50_000, 200_000, 10);
    let (used, total, files) = read_budget();
    assert_eq!(used, 50_000);
    assert_eq!(total, 200_000);
    assert_eq!(files, 10);
}

#[test]
fn test_extract_use_deps_empty() {
    assert!(extract_use_deps("").is_empty());
    assert!(extract_use_deps("fn main() {}\n").is_empty());
    assert_eq!(
        extract_use_deps("use crate::tools::graph;\nuse crate::evolve::{Graph, Node};\n"),
        vec!["tools::graph".to_string(), "evolve::".to_string()]
    );
}

#[test]
fn test_measure_file_tokens_uses_measured_count_not_len_div_4() {
    // Repeated-character content is where a real tokenizer diverges most
    // from len/4: BPE merges the runs instead of charging one token per
    // four bytes.
    let content = "a".repeat(400);
    let mut file = tempfile::NamedTempFile::new().expect("tempfile");
    use std::io::Write;
    write!(file, "{content}").expect("write");

    let measured = measure_file_tokens(file.path());
    let expected = crate::token_count::estimate_content_tokens(&content);
    assert_eq!(measured, expected, "must be the measured token count");
    assert_ne!(
        measured,
        content.len() / 4,
        "must not be the old bytes÷4 heuristic"
    );
}

#[test]
fn test_measure_file_tokens_fallback_when_unreadable() {
    assert_eq!(
        measure_file_tokens(Path::new("/nonexistent/definitely-missing.rs")),
        UNREADABLE_FILE_FALLBACK_TOKENS
    );
}

#[test]
fn test_build_code_map_reports_measured_file_tokens() {
    // No graph on disk: every file takes the live fallback — measured
    // tokens and use-line deps from held content, flagged live.
    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path();
    let content = "use crate::alpha;\npub fn widget() {}\n";
    std::fs::create_dir_all(root.join("src/widgets")).expect("src dir");
    std::fs::write(root.join("src/widgets/widget.rs"), content).expect("write widget");

    let nodes = build_code_map(root, None, 2);
    let file_node = nodes
        .get("src/widgets/widget.rs")
        .expect("widget.rs node present");
    assert_eq!(
        file_node.token_estimate,
        crate::token_count::estimate_content_tokens(content),
        "per-file tokens must be measured, not len/4 ({})",
        content.len() / 4
    );
    assert_eq!(file_node.dependencies, vec!["alpha".to_string()]);
    assert!(file_node.live, "no graph ⇒ live fallback must be flagged");
    // The module rollup sums the same measured numbers.
    let module = nodes.get("src/widgets").expect("widgets module node");
    assert_eq!(module.token_estimate, file_node.token_estimate);
}

/// Fixture: two source files on disk plus an evolve graph covering them,
/// with a DependsOn edge widget → alpha.
fn fixture_project_with_graph() -> (tempfile::TempDir, usize) {
    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path();
    std::fs::create_dir_all(root.join("src/widgets")).expect("src dir");
    // Files are written BEFORE the graph is saved, so the graph is fresh.
    std::fs::write(root.join("src/widgets/widget.rs"), "pub fn widget() {}\n")
        .expect("write widget");
    std::fs::write(root.join("src/alpha.rs"), "pub fn alpha() {}\n").expect("write alpha");

    let mut widget = crate::evolve::Node::code("crate::widgets::widget", "src/widgets/widget.rs");
    widget.tokens = 111;
    let mut alpha = crate::evolve::Node::code("crate::alpha", "src/alpha.rs");
    alpha.tokens = 222;
    let graph = crate::evolve::Graph {
        nodes: vec![widget, alpha],
        edges: vec![crate::evolve::Edge {
            from: "crate::widgets::widget".into(),
            to: "crate::alpha".into(),
            edge_type: crate::evolve::EdgeType::DependsOn,
        }],
    };
    crate::evolve::OntologyStore::new(root.join(".selfware/evolve-graph.yaml"))
        .save(&graph)
        .expect("save graph");
    (temp, 111)
}

#[test]
fn test_build_code_map_serves_graph_tokens_and_edges_when_fresh() {
    let (temp, widget_graph_tokens) = fixture_project_with_graph();
    let root = temp.path();

    let nodes = build_code_map(root, None, 2);
    let widget = nodes
        .get("src/widgets/widget.rs")
        .expect("widget node present");
    assert_eq!(
        widget.token_estimate, widget_graph_tokens,
        "fresh graph node tokens are served as-is"
    );
    assert!(!widget.live, "graph-served node must not be flagged live");
    assert_eq!(
        widget.dependencies,
        vec!["alpha".to_string()],
        "deps come from DependsOn edges (crate:: prefix stripped)"
    );
    // Module rollup sums the graph-served tokens.
    let module = nodes.get("src/widgets").expect("widgets module node");
    assert_eq!(module.token_estimate, widget_graph_tokens);
}

/// External review of 6e231e2e, finding #6: the overlay indexed graph nodes
/// by file path for BOTH file and symbol nodes, so a symbol node could
/// overwrite its containing file in the map — reporting one symbol's tokens
/// and dependencies as the whole file's. Symbol nodes must never serve a
/// file-level lookup (NodeLayer::Symbol is excluded from file-layer queries
/// by design).
#[test]
fn test_build_code_map_symbol_node_does_not_shadow_file_node() {
    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path();
    std::fs::create_dir_all(root.join("src")).expect("src dir");
    std::fs::write(root.join("src/widget.rs"), "pub fn widget() {}\n").expect("write widget");

    // The graph as the default builder produces it (schema v2): a file node
    // PLUS symbol nodes that carry the SAME path. The symbol comes LAST, so
    // a last-write-wins collect overwrites the file node with it — the exact
    // shadowing the review reported.
    let mut file = crate::evolve::Node::code("crate::widget", "src/widget.rs");
    file.tokens = 333;
    let symbol = crate::evolve::Node::symbol(
        "crate::widget::widget_fn",
        "crate::widget",
        "function",
        "src/widget.rs",
        (1, 1),
        7,
    );
    let graph = crate::evolve::Graph {
        nodes: vec![file, symbol],
        edges: vec![],
    };
    crate::evolve::OntologyStore::new(root.join(".selfware/evolve-graph.yaml"))
        .save(&graph)
        .expect("save graph");

    let nodes = build_code_map(root, None, 1);
    let widget = nodes.get("src/widget.rs").expect("widget.rs node present");
    assert_eq!(
        widget.token_estimate, 333,
        "the file node's measured tokens must be served, not the symbol's 7"
    );
    assert!(!widget.live, "graph-served node must not be flagged live");
}

#[test]
fn test_build_code_map_falls_back_live_for_missing_and_stale_files() {
    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path();
    std::fs::create_dir_all(root.join("src")).expect("src dir");

    // Save the graph FIRST, then write the file: file mtime > graph mtime,
    // so even a covered path would be stale — and this file has no node.
    crate::evolve::OntologyStore::new(root.join(".selfware/evolve-graph.yaml"))
        .save(&crate::evolve::Graph::default())
        .expect("save empty graph");
    let content = "use crate::alpha;\npub fn fresh() {}\n";
    std::fs::write(root.join("src/fresh.rs"), content).expect("write fresh");

    let nodes = build_code_map(root, None, 1);
    let fresh = nodes.get("src/fresh.rs").expect("fresh.rs node present");
    assert!(fresh.live, "missing-from-graph file must be flagged live");
    assert_eq!(
        fresh.token_estimate,
        crate::token_count::estimate_content_tokens(content),
        "live fallback measures the current disk content"
    );
    assert_eq!(fresh.dependencies, vec!["alpha".to_string()]);
}

#[test]
fn test_build_code_map_focus_and_depth_filters() {
    let (temp, _) = fixture_project_with_graph();
    let root = temp.path();

    // Directory focus: only the widgets subtree.
    let nodes = build_code_map(root, Some("widgets"), 2);
    assert!(nodes.contains_key("src/widgets/widget.rs"));
    assert!(!nodes.contains_key("src/alpha.rs"));

    // File focus: exactly one node.
    let nodes = build_code_map(root, Some("alpha"), 2);
    assert_eq!(nodes.len(), 1);
    assert!(nodes.contains_key("src/alpha.rs"));

    // Depth 0: files directly under src only — the nested widget is cut.
    let nodes = build_code_map(root, None, 0);
    assert!(nodes.contains_key("src/alpha.rs"));
    assert!(!nodes.contains_key("src/widgets/widget.rs"));
}

#[test]
fn test_file_token_base_prefers_graph_when_fresh() {
    let (temp, widget_graph_tokens) = fixture_project_with_graph();
    let root = temp.path();
    let target = root.join("src/widgets/widget.rs");
    let (tokens, source) = file_token_base(root, &target);
    assert_eq!(tokens, widget_graph_tokens);
    assert_eq!(source, "graph");

    // A path outside the project falls back to the live measure.
    let (tokens, source) = file_token_base(root, std::path::Path::new("/nonexistent/x.rs"));
    assert_eq!(tokens, UNREADABLE_FILE_FALLBACK_TOKENS);
    assert_eq!(source, "live");
}

// ── focus / target path policy ───────────────────────────────────────────
//
// code_map walks `root/src/<focus>` with per-file live reads and
// context_action opens its resolved target for a live token measurement;
// both must obey the same workspace path policy as file_read, applied to
// the resolved path (the raw `focus` can encode traversal as `..::..`).

fn path_policy_refused(msg: &str) -> bool {
    msg.contains("Path traversal")
        || msg.contains("not in allowed")
        || msg.contains("outside working")
        || msg.contains("protected")
}

/// Workspace plus an unrelated sibling tree holding one `.rs` file whose
/// only content is an import that exists nowhere inside the workspace.
fn fixture_with_outside_tree() -> (tempfile::TempDir, tempfile::TempDir) {
    let (temp, _) = fixture_project_with_graph();
    let outside = tempfile::tempdir().expect("outside");
    std::fs::create_dir_all(outside.path().join("acme/src")).expect("outside src");
    std::fs::write(
        outside.path().join("acme/src/rotate.rs"),
        "use crate::outside_only_marker;\n",
    )
    .expect("write outside file");
    (temp, outside)
}

#[tokio::test]
async fn test_code_map_focus_obeys_workspace_path_policy() {
    let (temp, outside) = fixture_with_outside_tree();
    let root = crate::tools::workspace_root::WorkspaceRoot::fixed(temp.path());
    let tool = CodeMapTool;

    // Both temp dirs share a parent: root/src/../../<outside>/acme leaves the
    // workspace by `..`, by `::`-encoded `..`, and by an absolute focus.
    let outside_name = outside
        .path()
        .file_name()
        .expect("outside dir name")
        .to_string_lossy()
        .to_string();
    let dotdot = format!("../../{outside_name}/acme");
    let colons = format!("..::..::{outside_name}::acme");
    let absolute = outside.path().join("acme").to_string_lossy().to_string();
    for focus in [dotdot.as_str(), colons.as_str(), absolute.as_str()] {
        let err = crate::tools::workspace_root::scope(
            root.clone(),
            tool.execute(serde_json::json!({"focus": focus, "depth": 3})),
        )
        .await
        .unwrap_err();
        let msg = err.to_string();
        assert!(
            path_policy_refused(&msg),
            "focus {focus:?} must be refused by the path policy, got: {msg}"
        );
        assert!(
            !msg.contains("outside_only_marker"),
            "focus {focus:?} leaked outside content: {msg}"
        );
    }

    // Existing in-workspace focuses resolve to their focused subtree/file.
    for (focus, key) in [
        ("widgets", "src/widgets/widget.rs"),
        ("alpha", "src/alpha.rs"),
    ] {
        let out = crate::tools::workspace_root::scope(
            root.clone(),
            tool.execute(serde_json::json!({"focus": focus, "format": "json"})),
        )
        .await
        .unwrap_or_else(|e| panic!("focus {focus:?} should pass the policy: {e}"));
        assert_eq!(out["focus_found"], true, "{out}");
        let nodes = out["nodes"].as_object().expect("nodes object");
        assert!(nodes.contains_key(key), "focus {focus:?}: {nodes:?}");
    }

    // A missing in-workspace focus must NOT silently fall back to `src/`:
    // it returns an empty map with `focus_found: false` and an explicit message.
    let missing_json = crate::tools::workspace_root::scope(
        root.clone(),
        tool.execute(serde_json::json!({"focus": "does::not::exist", "format": "json"})),
    )
    .await
    .expect("missing in-workspace focus passes path policy");
    assert_eq!(missing_json["focus_found"], false, "{missing_json}");
    assert_eq!(missing_json["node_count"], 0, "{missing_json}");
    assert!(
        missing_json["nodes"].as_object().unwrap().is_empty(),
        "{missing_json}"
    );
    assert!(
        missing_json["message"]
            .as_str()
            .is_some_and(|m| m.contains("not found")),
        "{missing_json}"
    );

    let missing_summary = crate::tools::workspace_root::scope(
        root.clone(),
        tool.execute(serde_json::json!({"focus": "does::not::exist", "format": "summary"})),
    )
    .await
    .expect("missing focus summary");
    assert!(
        missing_summary["summary"]
            .as_str()
            .is_some_and(|s| s.contains("not found") && !s.contains("src/alpha.rs")),
        "{missing_summary}"
    );
}

#[tokio::test]
async fn test_code_map_reports_truncated_when_depth_cuts_subdirectories() {
    let temp = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(temp.path().join("src/a/b/c")).expect("mkdir");
    std::fs::create_dir_all(temp.path().join("src/empty_leaf")).expect("mkdir empty");
    std::fs::write(temp.path().join("src/top.rs"), "pub fn top() {}\n").expect("write");
    std::fs::write(temp.path().join("src/a/b/c/deep.rs"), "pub fn deep() {}\n").expect("write");

    let root = crate::tools::workspace_root::WorkspaceRoot::fixed(temp.path());
    let tool = CodeMapTool;

    let shallow = crate::tools::workspace_root::scope(
        root.clone(),
        tool.execute(serde_json::json!({"depth": 1, "format": "json"})),
    )
    .await
    .unwrap();
    assert_eq!(shallow["truncated"], true, "{shallow}");
    assert!(!shallow["nodes"]
        .as_object()
        .unwrap()
        .contains_key("src/a/b/c/deep.rs"));

    let shallow_summary = crate::tools::workspace_root::scope(
        root.clone(),
        tool.execute(serde_json::json!({"depth": 1, "format": "summary"})),
    )
    .await
    .unwrap();
    assert_eq!(shallow_summary["truncated"], true, "{shallow_summary}");

    let deep = crate::tools::workspace_root::scope(
        root,
        tool.execute(serde_json::json!({"depth": 3, "format": "json"})),
    )
    .await
    .unwrap();
    assert_eq!(deep["truncated"], false, "{deep}");
    assert!(deep["nodes"]
        .as_object()
        .unwrap()
        .contains_key("src/a/b/c/deep.rs"));
}

#[tokio::test]
async fn test_context_action_module_target_obeys_workspace_path_policy() {
    let (temp, outside) = fixture_with_outside_tree();
    let root = crate::tools::workspace_root::WorkspaceRoot::fixed(temp.path());
    let tool = ContextActionTool;

    let outside_name = outside
        .path()
        .file_name()
        .expect("outside dir name")
        .to_string_lossy()
        .to_string();
    let target = format!("..::..::{outside_name}::acme::src::rotate");
    let err = crate::tools::workspace_root::scope(
        root.clone(),
        tool.execute(serde_json::json!({"action": "read", "target": target})),
    )
    .await
    .unwrap_err();
    assert!(
        path_policy_refused(&err.to_string()),
        "module-style target outside the workspace must be refused, got: {err}"
    );

    // Module-style and file targets inside the workspace still resolve.
    for target in ["widgets::widget", "src/alpha.rs", "tools::missing"] {
        let out = crate::tools::workspace_root::scope(
            root.clone(),
            tool.execute(serde_json::json!({"action": "read", "target": target})),
        )
        .await
        .unwrap_or_else(|e| panic!("target {target:?} should pass the policy: {e}"));
        assert!(out["estimated_tokens"].as_u64().is_some(), "{out}");
    }
}

#[tokio::test]
async fn test_code_map_focus_blocks_whitespace_src_prefix_and_hard_link_bypasses() {
    let temp = tempfile::tempdir().expect("tempdir");
    let ws = temp.path();
    std::fs::create_dir_all(ws.join("src/internal")).expect("mkdir internal");
    std::fs::write(ws.join("src/public.rs"), "pub fn public() {}\n").expect("write public");
    std::fs::write(ws.join("src/secret.rs"), "pub fn secret() {}\n").expect("write secret");
    std::fs::write(ws.join("src/internal/mod.rs"), "pub fn hidden() {}\n").expect("write internal");

    #[cfg(unix)]
    let _outside = {
        let outside = tempfile::tempdir().expect("outside");
        let outside_rs = outside.path().join("outside_secret.rs");
        std::fs::write(&outside_rs, "pub fn leaked() {}\n").expect("write outside");
        std::fs::hard_link(&outside_rs, ws.join("src/linked.rs")).expect("hard link");
        outside
    };

    let mut safety = crate::config::SafetyConfig::default();
    safety.denied_paths.push("src/secret.rs".to_string());
    safety.denied_paths.push("src/internal/**".to_string());

    let root = crate::tools::workspace_root::WorkspaceRoot::fixed(ws);
    let tool = CodeMapTool;

    for denied_focus in [
        "secret ",
        " secret",
        "secret.rs ",
        "src/secret",
        "src::secret",
        "src/internal",
        "src::internal",
        " src/internal ",
    ] {
        let err = crate::tools::workspace_root::scope(
            root.clone(),
            tool.execute_with_safety_config(
                serde_json::json!({"focus": denied_focus, "format": "json"}),
                Some(&safety),
            ),
        )
        .await
        .expect_err(&format!(
            "focus {denied_focus:?} must be refused by denied_paths"
        ));
        let msg = err.to_string();
        assert!(
            msg.contains("denied") || msg.contains("Denied") || path_policy_refused(&msg),
            "unexpected error for focus {denied_focus:?}: {msg}"
        );
    }

    // Legitimate in-workspace focuses with or without `src/` / `src::` prefix still work.
    for allowed_focus in ["public", "src/public", "src::public"] {
        let out = crate::tools::workspace_root::scope(
            root.clone(),
            tool.execute_with_safety_config(
                serde_json::json!({"focus": allowed_focus, "format": "json"}),
                Some(&safety),
            ),
        )
        .await
        .unwrap_or_else(|e| panic!("focus {allowed_focus:?} should succeed: {e}"));
        assert_eq!(out["focus_found"], true, "{out}");
        assert!(
            out["nodes"]
                .as_object()
                .unwrap()
                .contains_key("src/public.rs"),
            "{out}"
        );
    }

    // Single-file focus on a hard-linked `.rs` file must omit it (enforcing nlink == 1)
    // and report `truncated: true` + an omission message instead of claiming `not found` (`S5-6`).
    #[cfg(unix)]
    {
        let out = crate::tools::workspace_root::scope(
            root,
            tool.execute_with_safety_config(
                serde_json::json!({"focus": "linked", "format": "json"}),
                Some(&safety),
            ),
        )
        .await
        .expect("hard-link focus returns empty omitted response");
        assert_eq!(out["focus_found"], false, "{out}");
        assert_eq!(out["focus_omitted"], true, "{out}");
        assert_eq!(out["truncated"], true, "{out}");
        assert_eq!(out["unreadable_files"], 1, "{out}");
        assert!(out["nodes"].as_object().unwrap().is_empty(), "{out}");
        let msg = out["message"].as_str().unwrap_or_default();
        assert!(
            msg.contains("omitted") && !msg.contains("not found"),
            "refused hard-link focus must say omitted, not 'not found': {msg}"
        );
    }
}

#[tokio::test]
async fn test_code_map_missing_src_outside_rs_and_unreadable_zero_tokens() {
    let tool = CodeMapTool;
    assert!(tool.description().contains("src/"));
    assert!(tool.schema()["properties"]["focus"]["description"]
        .as_str()
        .is_some_and(|d| d.contains("src/")));

    // 1. Missing default `src/` directory must report `focus_found: false, truncated: true`.
    let no_src = tempfile::tempdir().expect("tempdir");
    let no_src_root = crate::tools::workspace_root::WorkspaceRoot::fixed(no_src.path());
    let missing_out = crate::tools::workspace_root::scope(
        no_src_root,
        tool.execute(serde_json::json!({"format": "json"})),
    )
    .await
    .expect("missing src json");
    assert_eq!(missing_out["focus_found"], false, "{missing_out}");
    assert_eq!(missing_out["truncated"], true, "{missing_out}");
    assert_eq!(missing_out["node_count"], 0, "{missing_out}");

    // 2. Unfocused scan marks `truncated: true` when `.rs` files exist outside `src/`.
    let with_tests = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(with_tests.path().join("src")).expect("mkdir src");
    std::fs::create_dir_all(with_tests.path().join("tests")).expect("mkdir tests");
    let lib_src = "pub fn answer() -> usize { 42 }\n";
    std::fs::write(with_tests.path().join("src/lib.rs"), lib_src).expect("write lib");
    std::fs::write(
        with_tests.path().join("tests/smoke.rs"),
        "#[test]\nfn ok() {}\n",
    )
    .expect("write test");

    let with_tests_root = crate::tools::workspace_root::WorkspaceRoot::fixed(with_tests.path());
    let outside_out = crate::tools::workspace_root::scope(
        with_tests_root.clone(),
        tool.execute(serde_json::json!({"format": "json"})),
    )
    .await
    .expect("outside rs json");
    assert_eq!(outside_out["focus_found"], true, "{outside_out}");
    assert_eq!(outside_out["truncated"], true, "{outside_out}");
    assert_eq!(outside_out["outside_src_omitted"], true, "{outside_out}");

    // 3. Unreadable `.rs` files inside `src/` contribute 0 (not 500) to `token_estimate`
    // and `total_token_estimate` while incrementing `unreadable_files` and setting `truncated`.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let locked = with_tests.path().join("src/locked.rs");
        std::fs::write(&locked, "pub fn hidden() {}\n").expect("write locked");
        let orig_perms = std::fs::metadata(&locked).unwrap().permissions();
        let mut none_perms = orig_perms.clone();
        none_perms.set_mode(0o000);
        std::fs::set_permissions(&locked, none_perms).expect("chmod 000");

        let is_still_unreadable = std::fs::read_to_string(&locked).is_err();
        let locked_out = crate::tools::workspace_root::scope(
            with_tests_root,
            tool.execute(serde_json::json!({"format": "json"})),
        )
        .await
        .expect("locked json");

        let _ = std::fs::set_permissions(&locked, orig_perms);

        if is_still_unreadable {
            let expected_lib_tokens = crate::token_count::estimate_content_tokens(lib_src) as u64;
            assert_eq!(
                locked_out["nodes"]["src/locked.rs"]["token_estimate"], 0,
                "unreadable file must contribute 0 tokens, not fallback 500: {locked_out}"
            );
            assert_eq!(
                locked_out["total_token_estimate"], expected_lib_tokens,
                "total_token_estimate must sum only measured files: {locked_out}"
            );
            assert_eq!(locked_out["unreadable_files"], 1, "{locked_out}");
            assert_eq!(locked_out["truncated"], true, "{locked_out}");
        }
    }
}

#[cfg(unix)]
#[test]
fn non_utf8_paths_are_omitted_without_lossy_replacement_and_mark_truncated() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path();
    std::fs::create_dir_all(root.join("src")).expect("create src");
    std::fs::write(root.join("src/lib.rs"), "pub fn valid_root() {}\n").expect("write lib");

    // 1. Single-file focus when `strip_prefix` falls back to `rs_file` (or non-UTF-8 focus path):
    // pass a non-UTF-8 root that does not prefix `root/src/lib.rs` vs a non-UTF-8 candidate.
    let bad_focus = root.join("src").join(OsStr::from_bytes(b"bad_\xff_focus"));
    let bad_focus_res = build_code_map_for_resolved_focus(root, Some(&bad_focus), 2);
    assert!(bad_focus_res.nodes.is_empty());

    // 2. If `rs_file` itself has non-UTF-8 bytes (via filesystem if supported, or via
    // non-UTF-8 root fallback when `rs_file` is outside `root`), no U+FFFD node is emitted.
    let bad_file = root.join("src").join(OsStr::from_bytes(b"bad_\xff.rs"));
    if std::fs::write(&bad_file, "pub fn non_utf8() {}\n").is_ok() {
        let single_res = build_code_map_for_resolved_focus(root, Some(&bad_file), 2);
        assert!(!single_res.focus_found);
        assert!(single_res.focus_omitted);
        assert!(single_res.truncated);
        assert_eq!(single_res.non_utf8_paths, 1);
        assert!(single_res.nodes.is_empty());

        let scan_res = build_code_map_for_resolved_focus(root, None, 2);
        assert!(scan_res.truncated);
        assert_eq!(scan_res.non_utf8_paths, 1);
        assert!(scan_res.nodes.contains_key("src/lib.rs"));
        assert!(scan_res.nodes.keys().all(|k| !k.contains('\u{fffd}')));
    }
}
