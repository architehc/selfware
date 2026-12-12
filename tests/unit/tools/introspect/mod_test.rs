use super::*;

// ── Introspection tool path policy (2026-09-21 review sweep) ─────────────
//
// code_query.scope, code_plan.codebase_root, code_diff_plan's
// target_file/codebase_root — and code_introspect's target — walk and read
// the filesystem; each must obey the same workspace path policy as
// file_read BEFORE any filesystem access.

fn is_path_policy_error(msg: &str) -> bool {
    msg.contains("not allowed")
        || msg.contains("not in allowed")
        || msg.contains("outside working")
        || msg.contains("protected")
        || msg.contains("denied pattern")
}

#[tokio::test]
async fn test_code_query_scope_policy() {
    let tool = CodeQuery::new();
    let err = tool
        .execute(serde_json::json!({"query": "config", "scope": "/etc"}))
        .await
        .unwrap_err();
    assert!(
        is_path_policy_error(&err.to_string()),
        "code_query scope outside the workspace must be refused, got: {err}"
    );
}

#[tokio::test]
async fn test_code_plan_codebase_root_policy() {
    let tool = CodePlan::new();
    let err = tool
        .execute(serde_json::json!({"goal": "g", "codebase_root": "/etc"}))
        .await
        .unwrap_err();
    assert!(
        is_path_policy_error(&err.to_string()),
        "code_plan codebase_root outside the workspace must be refused, got: {err}"
    );
}

#[tokio::test]
async fn test_code_diff_plan_paths_policy() {
    let tool = CodeDiffPlan::new();
    for args in [
        serde_json::json!({"target_file": "/etc/passwd", "change_type": "modify"}),
        serde_json::json!({"target_file": "src/main.rs", "change_type": "modify", "codebase_root": "/etc"}),
    ] {
        let err = tool.execute(args).await.unwrap_err();
        assert!(
            is_path_policy_error(&err.to_string()),
            "code_diff_plan out-of-workspace path must be refused, got: {err}"
        );
    }
}

#[tokio::test]
async fn test_code_introspect_target_policy() {
    let tool = CodeIntrospect::new();
    let err = tool
        .execute(serde_json::json!({"target": "/etc"}))
        .await
        .unwrap_err();
    assert!(
        is_path_policy_error(&err.to_string()),
        "code_introspect target outside the workspace must be refused, got: {err}"
    );
}

#[tokio::test]
async fn test_code_query_scope_in_workspace_ok() {
    let tool = CodeQuery::new();
    // An in-workspace scope passes the path policy; any error that surfaces
    // must be a search/build error, not a path-policy refusal.
    let result = tool
        .execute(serde_json::json!({"query": "fn main", "scope": "src"}))
        .await;
    match result {
        Ok(_) => {}
        Err(e) => assert!(
            !is_path_policy_error(&e.to_string()),
            "in-workspace scope must not trip the path policy, got: {e}"
        ),
    }
}

#[tokio::test]
async fn relative_introspection_paths_follow_the_active_workspace() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("scoped_only.rs"),
        "pub fn scoped_anchor_symbol() {}\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("caller.rs"),
        "pub fn caller() { scoped_only::scoped_anchor_symbol(); }\n",
    )
    .unwrap();
    let root = crate::tools::workspace_root::WorkspaceRoot::fixed(dir.path());
    let expected_target = dir.path().join("scoped_only.rs");
    let expected_caller = dir.path().join("caller.rs");

    crate::tools::workspace_root::scope(root, async {
        let outline: IntrospectResult = serde_json::from_value(
            CodeIntrospect::new()
                .execute(json!({"target": ".", "max_tokens": 20_000}))
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(outline.coverage.files_total, 2);
        assert!(outline.content.contains("scoped_anchor_symbol"));

        let query = CodeQuery::new()
            .execute(json!({"query": "scoped_anchor_symbol", "scope": "."}))
            .await
            .unwrap();
        let query_file = std::path::Path::new(query["results"][0]["file"].as_str().unwrap());
        assert!(query_file.starts_with(dir.path()), "{query}");
        assert_eq!(query_file.file_name().unwrap(), "scoped_only.rs");

        let plan = CodePlan::new()
            .execute(json!({
                "goal": "modify scoped_anchor_symbol",
                "codebase_root": "."
            }))
            .await
            .unwrap();
        let rendered_plan = serde_json::to_string(&plan).unwrap();
        assert!(rendered_plan.contains(&dir.path().to_string_lossy().to_string()));
        assert!(rendered_plan.contains("scoped_only.rs"));

        let impact = CodeDiffPlan::new()
            .execute(json!({
                "target_file": "scoped_only.rs",
                "change_type": "modify",
                "affected_symbol": "scoped_anchor_symbol",
                "codebase_root": "."
            }))
            .await
            .unwrap();
        assert_eq!(
            impact["target_file"],
            expected_target.to_string_lossy().as_ref()
        );
        let caller = std::path::Path::new(impact["direct_callers"][0]["file"].as_str().unwrap());
        assert!(caller.starts_with(dir.path()), "{impact}");
        assert_eq!(
            caller.file_name().unwrap(),
            expected_caller.file_name().unwrap()
        );
    })
    .await;
}

// ── Recursive-walk validation (2026-09-21 review, P2) ────────────────────
//
// The introspection walkers validated only the ROOT target: denied source
// files nested under an allowed directory, and symlinks escaping the
// workspace, were discovered and READ unvalidated. Every candidate the walk
// will read must pass the same workspace path policy as the root.

fn scoped_config(allowed: String, denied: Vec<String>) -> SafetyConfig {
    SafetyConfig {
        allowed_paths: vec![allowed],
        denied_paths: denied,
        ..SafetyConfig::default()
    }
}

/// A denied source file nested under an allowed directory must be refused —
/// the walk discovers it, validation refuses it, and nothing is read.
#[tokio::test]
async fn test_code_introspect_refuses_denied_file_nested_under_allowed_dir() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("allowed");
    std::fs::create_dir_all(root.join("sub")).unwrap();
    std::fs::write(root.join("ok.rs"), "pub fn ok() {}\n").unwrap();
    let dir_str = dir.path().to_string_lossy().to_string();

    // A denied file with a source extension, two levels below the allowed
    // root: under the old walk only `target` was validated, so this would
    // have been read.
    std::fs::write(
        root.join("sub").join("secret_calc.rs"),
        "pub fn secret() {}\n",
    )
    .unwrap();

    let config = scoped_config(
        format!("{dir_str}/**"),
        vec!["**/secret_calc.rs".to_string()],
    );
    let tool = CodeIntrospect::with_safety_config(config);
    let target = root.to_string_lossy().to_string();
    let err = tool
        .execute(serde_json::json!({"target": target, "depth": "full"}))
        .await
        .unwrap_err();
    assert!(
        is_path_policy_error(&err.to_string()),
        "a denied file nested under an allowed directory must be refused, got: {err}"
    );
    assert!(
        err.to_string().contains("denied"),
        "the refusal should name the denied pattern, got: {err}"
    );
}

/// A symlink inside the allowed tree pointing OUTSIDE the workspace must be
/// refused — containment is enforced per candidate, so the target is never
/// read.
#[cfg(unix)]
#[tokio::test]
async fn test_code_introspect_refuses_symlink_escaping_workspace() {
    let dir = tempfile::tempdir().unwrap();
    let allowed = dir.path().join("allowed");
    std::fs::create_dir_all(&allowed).unwrap();
    std::fs::write(allowed.join("ok.rs"), "pub fn ok() {}\n").unwrap();

    // A real file OUTSIDE the allowed root (but inside the temp dir), plus
    // a source-extension symlink inside the allowed tree pointing at it.
    let outside = dir.path().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("leak_target.rs"), "pub fn leaked() {}\n").unwrap();
    std::os::unix::fs::symlink(outside.join("leak_target.rs"), allowed.join("evil.rs")).unwrap();

    let dir_str = dir.path().to_string_lossy().to_string();
    let config = scoped_config(format!("{dir_str}/allowed/**"), vec![]);
    let tool = CodeIntrospect::with_safety_config(config);
    let target = allowed.to_string_lossy().to_string();
    let err = tool
        .execute(serde_json::json!({"target": target, "depth": "full"}))
        .await
        .unwrap_err();
    assert!(
        is_path_policy_error(&err.to_string()),
        "a symlink escaping the allowed workspace must be refused, got: {err}"
    );
}

/// Control: an allowed directory holding only benign source files must not
/// trip the path policy — per-candidate validation must not over-block.
#[tokio::test]
async fn test_code_introspect_allowed_tree_with_benign_files_is_not_refused() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("allowed");
    std::fs::create_dir_all(root.join("sub")).unwrap();
    std::fs::write(root.join("ok.rs"), "pub fn ok() {}\n").unwrap();
    std::fs::write(root.join("sub").join("helper.rs"), "pub fn helper() {}\n").unwrap();

    let dir_str = dir.path().to_string_lossy().to_string();
    let config = scoped_config(format!("{dir_str}/**"), vec![]);
    let tool = CodeIntrospect::with_safety_config(config);
    let target = root.to_string_lossy().to_string();
    let result = tool
        .execute(serde_json::json!({"target": target, "depth": "full"}))
        .await;
    match result {
        Ok(_) => {}
        Err(e) => assert!(
            !is_path_policy_error(&e.to_string()),
            "an allowed tree must not trip the path policy, got: {e}"
        ),
    }
}

/// code_query walks the same way: a denied source file nested under an
/// allowed scope must be refused there too.
#[tokio::test]
async fn test_code_query_refuses_denied_file_nested_under_allowed_scope() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("allowed");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("ok.rs"), "pub fn ok() {}\n").unwrap();
    std::fs::write(root.join("secret_query.rs"), "pub fn secret() {}\n").unwrap();

    let dir_str = dir.path().to_string_lossy().to_string();
    let config = scoped_config(
        format!("{dir_str}/**"),
        vec!["**/secret_query.rs".to_string()],
    );
    let tool = CodeQuery::with_safety_config(config);
    let scope = root.to_string_lossy().to_string();
    let err = tool
        .execute(serde_json::json!({"query": "secret", "scope": scope}))
        .await
        .unwrap_err();
    assert!(
        is_path_policy_error(&err.to_string()),
        "code_query must refuse a denied file inside the scope, got: {err}"
    );
}

// ── Budget, auto-depth, coverage and ranking (2026-09 introspect review) ──

/// A Rust source with `n` public functions with long signatures (plus one
/// private one, so signatures and full depth differ).
fn rust_source(prefix: &str, n: usize) -> String {
    let mut s = String::from("use std::collections::HashMap;\n\n");
    for i in 0..n {
        s.push_str(&format!(
            "pub fn {prefix}_function_{i}(first_argument: HashMap<String, Vec<u64>>, \
             second_argument: Option<&str>) -> Result<Vec<String>, std::io::Error> {{ todo!() }}\n"
        ));
    }
    s.push_str(&format!("fn {prefix}_private_helper() {{}}\n"));
    s
}

fn fixture(files: &[(&str, String)]) -> (tempfile::TempDir, String, CodeIntrospect) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("src");
    std::fs::create_dir_all(&root).unwrap();
    for (name, body) in files {
        std::fs::write(root.join(name), body).unwrap();
    }
    let config = scoped_config(format!("{}/**", dir.path().to_string_lossy()), vec![]);
    let tool = CodeIntrospect::with_safety_config(config);
    (dir, root.to_string_lossy().to_string(), tool)
}

async fn introspect(tool: &CodeIntrospect, args: Value) -> IntrospectResult {
    serde_json::from_value(tool.execute(args).await.unwrap()).unwrap()
}

/// Every reported number equals what was rendered, and the content never
/// exceeds max_tokens (finding 1).
fn assert_numbers_match_render(result: &IntrospectResult, max_tokens: usize, format: &str) {
    assert!(
        result.tokens_used <= max_tokens,
        "tokens_used {} exceeds max_tokens {max_tokens}",
        result.tokens_used
    );
    assert_eq!(
        result.tokens_used,
        estimate_content_tokens(&result.content),
        "tokens_used must be the measured tokens of the returned content"
    );
    assert_eq!(result.tokens_remaining, max_tokens - result.tokens_used);
    let renderer = OutputRenderer::new(format);
    // Rebuild the entries (rendered lines are not serialized) and check
    // each file's reported tokens against its entry as it appears.
    let files: Vec<FileInfo> = result.files_included.clone();
    let flags = renderer.last_in_group_flags(&files);
    let mut entry_tokens = 0;
    for (i, f) in files.iter().enumerate() {
        let body = std::fs::read_to_string(&f.path).unwrap();
        let parsed = parser::parse(&body, Language::detect(Path::new(&f.path), None));
        let depth = Depth::parse(&f.depth).unwrap();
        let lines: Vec<String> = parser::extract_at_depth(&parsed, &depth)
            .iter()
            .map(|s| render::symbol_line(s, &depth))
            .take(f.symbols.len())
            .collect();
        let mut rebuilt = f.clone();
        rebuilt.rendered_lines = lines;
        let block = renderer.file_block(&rebuilt, i, flags[i]);
        assert!(
            result.content.contains(&block),
            "entry for {} not in content",
            f.path
        );
        assert_eq!(
            f.tokens,
            estimate_content_tokens(&block),
            "per-file tokens for {}",
            f.path
        );
        entry_tokens += f.tokens;
    }
    assert!(entry_tokens <= result.tokens_used);
    assert_eq!(
        result.coverage.symbols_included,
        files.iter().map(|f| f.symbols.len()).sum::<usize>()
    );
}

#[tokio::test]
async fn test_introspect_budget_is_a_hard_limit_on_rendered_content() {
    let files: Vec<(String, String)> = (0..6)
        .map(|i| (format!("m{i}.rs"), rust_source(&format!("m{i}"), 30)))
        .collect();
    let refs: Vec<(&str, String)> = files.iter().map(|(n, b)| (n.as_str(), b.clone())).collect();
    let (_dir, target, tool) = fixture(&refs);

    for format in ["tree", "flat"] {
        let result = introspect(
            &tool,
            json!({"target": target, "depth": "signatures", "max_tokens": 700, "format": format}),
        )
        .await;
        assert_numbers_match_render(&result, 700, format);
        // Symbols of ALL candidate files are counted — coverage is partial,
        // not structurally 100% (finding 3).
        assert_eq!(result.coverage.files_total, 6);
        assert_eq!(result.coverage.symbols_total, 6 * 30);
        assert!(result.coverage.symbols_included < result.coverage.symbols_total);
        assert!(result.coverage.symbols_coverage_pct < 100.0);
        assert!(result.coverage.is_partial());
        assert!(
            result
                .suggestions
                .iter()
                .any(|s| s.starts_with("Partial coverage")),
            "partial coverage must be named: {:?}",
            result.suggestions
        );
        assert!(result.content.contains("not a read of the files' contents"));
    }
}

#[tokio::test]
async fn test_introspect_truncates_a_file_that_does_not_fit_whole() {
    let (_dir, target, tool) = fixture(&[("big.rs", rust_source("big", 120))]);
    let file = format!("{target}/big.rs");
    let result = introspect(
        &tool,
        json!({"target": file, "depth": "signatures", "max_tokens": 600}),
    )
    .await;
    assert_numbers_match_render(&result, 600, "tree");
    assert_eq!(result.coverage.files_included, 1);
    assert_eq!(result.coverage.files_truncated, 1);
    let f = &result.files_included[0];
    assert!(f.symbols_omitted > 0);
    assert_eq!(f.symbols.len() + f.symbols_omitted, 120);
    assert!(result.content.contains(&format!(
        "… {} more symbols omitted (token budget)",
        f.symbols_omitted
    )));
}

#[tokio::test]
async fn test_introspect_rejects_a_budget_below_the_result_frame() {
    let (_dir, target, tool) = fixture(&[("a.rs", rust_source("a", 3))]);
    let err = tool
        .execute(json!({"target": target, "max_tokens": 5}))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("raise max_tokens"), "{err}");
}

/// Auto-depth is chosen from measured sizes of the collected files: a
/// small set gets signatures, a set whose signatures do not fit but whose
/// overview does gets overview (finding 2 — it was a constant Signatures).
#[tokio::test]
async fn test_introspect_auto_depth_depends_on_measured_size() {
    let (_small_dir, small, small_tool) =
        fixture(&[("a.rs", rust_source("a", 3)), ("b.rs", rust_source("b", 3))]);
    let result = introspect(&small_tool, json!({"target": small, "max_tokens": 8000})).await;
    assert!(!result.coverage.is_partial());
    assert!(result
        .files_included
        .iter()
        .all(|f| f.depth == "signatures"));

    let files: Vec<(String, String)> = (0..5)
        .map(|i| (format!("l{i}.rs"), rust_source(&format!("l{i}"), 25)))
        .collect();
    let refs: Vec<(&str, String)> = files.iter().map(|(n, b)| (n.as_str(), b.clone())).collect();
    let (_large_dir, large, large_tool) = fixture(&refs);
    let huge = 1_000_000;
    let sig = introspect(
        &large_tool,
        json!({"target": large, "depth": "signatures", "max_tokens": huge}),
    )
    .await
    .tokens_used;
    let ov = introspect(
        &large_tool,
        json!({"target": large, "depth": "overview", "max_tokens": huge}),
    )
    .await
    .tokens_used;
    assert!(
        ov < sig,
        "fixture: overview ({ov}) must be cheaper than signatures ({sig})"
    );
    let budget = ov + (sig - ov) / 2;
    let result = introspect(&large_tool, json!({"target": large, "max_tokens": budget})).await;
    assert!(result.files_included.iter().all(|f| f.depth == "overview"));
    assert!(
        !result.coverage.is_partial(),
        "overview fits whole at {budget}"
    );
    assert_numbers_match_render(&result, budget, "tree");
}

/// Partial coverage is named at overview too, and above 50% (finding 4).
#[tokio::test]
async fn test_introspect_partial_coverage_warned_at_overview() {
    let files: Vec<(String, String)> = (0..4)
        .map(|i| (format!("o{i}.rs"), rust_source(&format!("o{i}"), 40)))
        .collect();
    let refs: Vec<(&str, String)> = files.iter().map(|(n, b)| (n.as_str(), b.clone())).collect();
    let (_dir, target, tool) = fixture(&refs);
    let full = introspect(
        &tool,
        json!({"target": target, "depth": "overview", "max_tokens": 1_000_000}),
    )
    .await
    .tokens_used;
    // Just short of everything: coverage is high but not 100%.
    let result = introspect(
        &tool,
        json!({"target": target, "depth": "overview", "max_tokens": full - 10}),
    )
    .await;
    assert!(result.coverage.is_partial());
    assert!(result.coverage.symbols_coverage_pct > 50.0);
    assert!(
        result
            .suggestions
            .iter()
            .any(|s| s.starts_with("Partial coverage")
                && s.contains("symbols omitted")
                && s.contains("'overview'")),
        "{:?}",
        result.suggestions
    );
}

/// The query decides the order (finding 5): `rank_files` recomputes BM25
/// from the query, so different queries put different files first.
#[tokio::test]
async fn test_introspect_query_changes_order() {
    let a = "pub fn zebra_striping() {}\npub fn zebra_count() -> usize { 0 }\npub fn other() {}\n";
    let b = "pub fn parse_config() {}\npub fn parse_args() {}\npub fn other_b() {}\n";
    let (_dir, target, tool) = fixture(&[("a.rs", a.to_string()), ("b.rs", b.to_string())]);
    let first = |r: &IntrospectResult| {
        Path::new(&r.files_included[0].path)
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_string()
    };
    let none = introspect(&tool, json!({"target": target, "depth": "signatures"})).await;
    assert_eq!(first(&none), "a.rs");
    let parse = introspect(
        &tool,
        json!({"target": target, "depth": "signatures", "query": "parse"}),
    )
    .await;
    assert_eq!(first(&parse), "b.rs");
    let zebra = introspect(
        &tool,
        json!({"target": target, "depth": "signatures", "query": "zebra"}),
    )
    .await;
    assert_eq!(first(&zebra), "a.rs");
}

/// code_query (Rule 5 sweep): results come back most relevant first, and
/// `total_matches` counts every matching file, not just the returned ones.
#[tokio::test]
async fn test_code_query_orders_by_relevance_and_counts_all_matches() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("src");
    std::fs::create_dir_all(&root).unwrap();
    // a.rs sorts first but matches weakly; b.rs matches strongly.
    std::fs::write(root.join("a.rs"), "pub fn load() -> Config { todo!() }\n").unwrap();
    std::fs::write(
        root.join("b.rs"),
        "pub fn config_load() {}\npub fn config_save() {}\npub struct Config;\n",
    )
    .unwrap();
    let config = scoped_config(format!("{}/**", dir.path().to_string_lossy()), vec![]);
    let tool = CodeQuery::with_safety_config(config);
    let out = tool
        .execute(json!({"query": "config", "scope": root.to_string_lossy(), "max_results": 1}))
        .await
        .unwrap();
    assert_eq!(out["total_matches"], 2);
    assert_eq!(out["files_returned"], 1);
    let file = out["results"][0]["file"].as_str().unwrap();
    assert!(file.ends_with("b.rs"), "most relevant first, got {file}");
    let results = serde_json::to_string(&out["results"]).unwrap();
    assert_eq!(out["tokens_used"], estimate_content_tokens(&results));
}

// ── The walk that defines "the repo" (review 2026-09-27) ─────────────────
//
// A depth cap of 3 and a 10-extension list shrank the denominator silently:
// coverage read 100% of a subset. Deep layouts must be walked, the language
// table is the repository inventory's, and anything the bound does cut off
// is counted.

fn walk_fixture() -> (tempfile::TempDir, CodeIntrospect) {
    let dir = tempfile::tempdir().unwrap();
    let config = scoped_config(format!("{}/**", dir.path().to_string_lossy()), vec![]);
    (dir, CodeIntrospect::with_safety_config(config))
}

#[tokio::test]
async fn introspect_walks_deep_layouts_and_every_code_language() {
    let (dir, tool) = walk_fixture();
    let root = dir.path();
    let files = [
        "src/main/java/com/example/app/service/Billing.java",
        "packages/ui/src/components/button/index.tsx",
        "packages/ui/src/components/button/hooks.jsx",
        "app/src/main/kotlin/com/example/Main.kt",
        "lib/models/user.rb",
        "src/lib.rs",
    ];
    for f in files {
        let p = root.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, "fn f() {}\n").unwrap();
    }
    // Docs and config are not code.
    std::fs::write(root.join("README.md"), "# readme\n").unwrap();
    std::fs::write(root.join("Cargo.toml"), "[package]\n").unwrap();
    let result = introspect(
        &tool,
        json!({"target": root.to_string_lossy(), "max_tokens": 20000}),
    )
    .await;
    assert_eq!(
        result.coverage.files_total,
        files.len(),
        "every code file at any depth, in any inventory language, is found"
    );
    assert_eq!(result.coverage.dirs_not_walked, 0);
}

#[tokio::test]
async fn introspect_counts_directories_below_the_walk_bound() {
    let (dir, tool) = walk_fixture();
    let mut deep = dir.path().to_path_buf();
    for i in 0..(MAX_WALK_DEPTH + 2) {
        deep = deep.join(format!("d{i}"));
    }
    std::fs::create_dir_all(&deep).unwrap();
    std::fs::write(deep.join("hidden.rs"), "fn hidden() {}\n").unwrap();
    std::fs::write(dir.path().join("top.rs"), "fn top() {}\n").unwrap();
    let result = introspect(
        &tool,
        json!({"target": dir.path().to_string_lossy(), "max_tokens": 20000}),
    )
    .await;
    assert_eq!(
        result.coverage.files_total, 1,
        "only top.rs is within the bound"
    );
    assert!(result.coverage.dirs_not_walked >= 1);
    assert!(
        result.coverage.is_partial(),
        "a directory the walk did not enter makes coverage partial, never 100%"
    );
    assert!(
        result
            .suggestions
            .iter()
            .any(|s| s.contains("were not walked")),
        "the cut-off is named: {:?}",
        result.suggestions
    );
}

// ── One walk for every introspection tool (review 2026-09-27, on v0.9.4) ──
//
// The skip list only ran inside the recursive helper, so the target's own
// node_modules/.venv/target were walked; symlinked directories were
// followed with no visited set; graph output claimed symbols it never
// rendered and did not pay for its edges.

fn write_file(root: &Path, rel: &str, body: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, body).unwrap();
}

fn dependency_tree_fixture() -> (tempfile::TempDir, CodeIntrospect) {
    let (dir, tool) = walk_fixture();
    let root = dir.path();
    write_file(root, "src/lib.rs", "pub fn real() {}\n");
    // Top-level dependency / build / environment trees.
    write_file(
        root,
        "node_modules/left-pad/index.js",
        "function pad() {}\n",
    );
    write_file(root, "target/debug/build/gen.rs", "fn gen() {}\n");
    write_file(root, ".venv/pyvenv.cfg", "home = /usr\n");
    write_file(
        root,
        ".venv/lib/python3.12/site-packages/requests/api.py",
        "def get(): pass\n",
    );
    // A virtualenv under any name is recognised by its pyvenv.cfg.
    write_file(root, "env/pyvenv.cfg", "home = /usr\n");
    write_file(root, "env/lib/site-packages/six.py", "def f(): pass\n");
    write_file(root, "scratchpad/copy/src/lib.rs", "pub fn dup() {}\n");
    for (dir, function) in [
        (".claude", "claude_private"),
        (".codex", "codex_private"),
        (".agents", "agents_private"),
        (".qwen", "qwen_private"),
        (".superpowers", "superpowers_private"),
    ] {
        write_file(
            root,
            &format!("{dir}/state/private.rs"),
            &format!("pub fn {function}() {{}}\n"),
        );
    }
    (dir, tool)
}

#[test]
fn introspection_source_walk_rejects_a_root_below_private_state() {
    let parent = tempfile::tempdir().unwrap();
    let root = parent.path().join(".qwen/worktrees/project");
    write_file(&root, "src/private.rs", "pub fn private_state() {}\n");

    let walked = walk::source_files(&root, None, MAX_WALK_DEPTH).unwrap();

    assert!(walked.files.is_empty());
    assert!(walked.truncated, "private root must report walk truncation");
    assert!(
        walked.files_skipped > 0,
        "private root must count skipped root"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn introspection_omits_discovered_hard_link_content_but_reads_an_exact_file() {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    write_file(
        root.path(),
        "src/visible.rs",
        "pub fn visible_neighbor() {}\n",
    );
    let secret = outside.path().join("secret.rs");
    std::fs::write(&secret, "pub fn hard_link_secret_symbol() {}\n").unwrap();
    let linked = root.path().join("src/linked.rs");
    std::fs::hard_link(&secret, &linked).unwrap();

    let config = scoped_config(format!("{}/**", root.path().to_string_lossy()), vec![]);
    let tool = CodeIntrospect::with_safety_config(config.clone());
    let broad = introspect(
        &tool,
        json!({"target": root.path().to_string_lossy(), "max_tokens": 20000}),
    )
    .await;
    assert!(
        broad.content.contains("visible_neighbor"),
        "{}",
        broad.content
    );
    assert!(
        !broad.content.contains("hard_link_secret_symbol"),
        "{}",
        broad.content
    );
    assert!(
        broad.truncated,
        "broad walk skipping hard link must set truncated=true: {broad:?}"
    );
    assert_eq!(broad.coverage.files_skipped, 1);

    // R2-6: exact-file reads also refuse multiply-linked regular files (`nlink != 1`),
    // never exposing outside hard-linked secret bytes and reporting truncation honestly.
    let exact_tool = CodeIntrospect::with_safety_config(config);
    let exact = introspect(
        &exact_tool,
        json!({"target": linked.to_string_lossy(), "max_tokens": 8000}),
    )
    .await;
    assert!(
        !exact.content.contains("hard_link_secret_symbol"),
        "exact introspect must refuse hard-linked secret: {}",
        exact.content
    );
    assert!(
        exact.truncated,
        "refused exact hard-linked file must report truncated=true: {exact:?}"
    );
    assert_eq!(exact.coverage.files_unreadable, 1);

    let query = CodeQuery::with_safety_config(scoped_config(
        format!("{}/**", root.path().to_string_lossy()),
        vec![],
    ));
    let broad_query = query
        .execute(json!({
            "query": "visible_neighbor hard_link_secret_symbol",
            "scope": root.path().to_string_lossy(),
        }))
        .await
        .unwrap();
    let broad_rendered = serde_json::to_string(&broad_query["results"]).unwrap();
    assert!(
        broad_rendered.contains("visible_neighbor"),
        "{broad_rendered}"
    );
    assert!(
        !broad_rendered.contains("hard_link_secret_symbol"),
        "{broad_rendered}"
    );
    assert_eq!(broad_query["truncated"], true, "{broad_query}");
    assert_eq!(broad_query["files_skipped"], 1, "{broad_query}");

    let exact_query = CodeQuery::with_safety_config(scoped_config(
        format!("{}/**", root.path().to_string_lossy()),
        vec![],
    ));
    let exact_out = exact_query
        .execute(json!({
            "query": "hard_link_secret_symbol",
            "scope": linked.to_string_lossy(),
        }))
        .await
        .unwrap();
    let exact_rendered = serde_json::to_string(&exact_out["results"]).unwrap();
    assert!(
        !exact_rendered.contains("hard_link_secret_symbol"),
        "exact code_query must refuse hard-linked secret: {exact_rendered}"
    );
    assert_eq!(exact_out["truncated"], true, "{exact_out}");
    assert_eq!(exact_out["files_unreadable"], 1, "{exact_out}");
}

#[cfg(unix)]
#[test]
fn introspection_walk_omits_discovered_hard_links_but_keeps_an_exact_file() {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    write_file(root.path(), "src/visible.rs", "pub fn visible() {}\n");
    let secret = outside.path().join("secret.rs");
    std::fs::write(&secret, "pub fn hard_link_secret() {}\n").unwrap();
    let linked = root.path().join("src/linked.rs");
    std::fs::hard_link(&secret, &linked).unwrap();

    let broad = walk::source_files(root.path(), None, MAX_WALK_DEPTH).unwrap();
    assert!(broad.files.iter().any(|path| path.ends_with("visible.rs")));
    assert!(!broad.files.iter().any(|path| path.ends_with("linked.rs")));

    let exact = walk::source_files(&linked, None, MAX_WALK_DEPTH).unwrap();
    assert_eq!(exact.files, vec![linked]);
}

#[tokio::test]
async fn introspect_skips_dependency_trees_at_the_top_level() {
    let (dir, tool) = dependency_tree_fixture();
    let result = introspect(
        &tool,
        json!({"target": dir.path().to_string_lossy(), "max_tokens": 20000}),
    )
    .await;
    let paths: Vec<&str> = result
        .files_included
        .iter()
        .map(|f| f.path.as_str())
        .collect();
    assert_eq!(
        result.coverage.files_total, 1,
        "only src/lib.rs is project code, got {paths:?}"
    );
    assert!(paths[0].ends_with("src/lib.rs"));
    assert!(paths.iter().all(|path| {
        ![".claude", ".codex", ".agents", ".qwen", ".superpowers"]
            .iter()
            .any(|dir| path.contains(dir))
    }));
    assert!(!result.coverage.gitignore_applied, "not a git work tree");
}

#[tokio::test]
async fn code_query_uses_the_same_skips() {
    let (dir, _) = dependency_tree_fixture();
    let config = scoped_config(format!("{}/**", dir.path().to_string_lossy()), vec![]);
    let tool = CodeQuery::with_safety_config(config);
    let out = tool
        .execute(
            json!({
                "query": "get pad gen real dup six claude_private codex_private agents_private qwen_private superpowers_private",
                "scope": dir.path().to_string_lossy()
            }),
        )
        .await
        .unwrap();
    let results = serde_json::to_string(&out["results"]).unwrap();
    assert!(results.contains("real"), "{results}");
    for foreign in [
        "pad",
        "\"get\"",
        "gen",
        "dup",
        "six",
        "claude_private",
        "codex_private",
        "agents_private",
        "qwen_private",
        "superpowers_private",
    ] {
        assert!(
            !results.contains(foreign),
            "{foreign} comes from a skipped tree: {results}"
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn introspection_never_traverses_directory_symlinks() {
    let (dir, tool) = walk_fixture();
    let root = dir.path();
    write_file(root, "src/lib.rs", "pub fn alpha_walk() {}\n");
    write_file(root, "src/nested/b.rs", "pub fn beta_walk() {}\n");
    write_file(
        root,
        "outside/secret.rs",
        "pub fn symlink_only_secret() {}\n",
    );
    // src/nested/up -> .. (src): a cycle inside the workspace.
    std::os::unix::fs::symlink("..", root.join("src/nested/up")).unwrap();
    // A normal-looking alias to a source directory outside the selected root
    // must not make that source an implicit input.
    std::os::unix::fs::symlink("../outside", root.join("src/alias")).unwrap();
    let result = introspect(
        &tool,
        json!({"target": root.join("src").to_string_lossy(), "max_tokens": 20000}),
    )
    .await;
    assert_eq!(
        result.coverage.files_total,
        2,
        "only real files beneath the selected root: {:?}",
        result
            .files_included
            .iter()
            .map(|f| &f.path)
            .collect::<Vec<_>>()
    );
    assert_eq!(result.coverage.dirs_not_walked, 0);
    assert!(!result.content.contains("symlink_only_secret"));

    let config = scoped_config(format!("{}/**", root.to_string_lossy()), vec![]);
    let out = CodeQuery::with_safety_config(config.clone())
        .execute(json!({
            "query": "alpha_walk beta_walk symlink_only_secret",
            "scope": root.join("src").to_string_lossy()
        }))
        .await
        .unwrap();
    assert_eq!(out["total_matches"], 2, "code_query skips every symlink");
    assert!(!serde_json::to_string(&out["results"])
        .unwrap()
        .contains("symlink_only_secret"));

    let plan = CodePlan::with_safety_config(config.clone())
        .execute(json!({
            "goal": "fix symlink_only_secret",
            "codebase_root": root.join("src").to_string_lossy()
        }))
        .await
        .unwrap();
    assert!(plan["phases"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|phase| phase["target"].as_str())
        .all(|target| !target.contains("alias") && !target.contains("secret.rs")));

    let impact = CodeDiffPlan::with_safety_config(config)
        .execute(json!({
            "target_file": root.join("src/lib.rs").to_string_lossy(),
            "change_type": "modify",
            "affected_symbol": "symlink_only_secret",
            "codebase_root": root.join("src").to_string_lossy()
        }))
        .await
        .unwrap();
    assert_eq!(impact["estimated_files_to_update"], 0);
    assert_eq!(impact["direct_callers"], json!([]));
    assert_eq!(impact["tests_affected"], json!([]));
}

#[tokio::test]
async fn introspect_respects_gitignore_in_a_git_work_tree() {
    let (dir, tool) = walk_fixture();
    let root = dir.path();
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .args(args)
            .current_dir(root)
            .output()
    };
    match git(&["init", "-q"]) {
        Ok(o) if o.status.success() => {}
        _ => return, // git unavailable: nothing to assert
    }
    write_file(root, ".gitignore", "generated/\n");
    write_file(root, "src/lib.rs", "pub fn a() {}\n");
    write_file(root, "generated/big.rs", "pub fn g() {}\n");
    let result = introspect(
        &tool,
        json!({"target": root.to_string_lossy(), "max_tokens": 20000}),
    )
    .await;
    assert_eq!(result.coverage.files_total, 1);
    assert!(result.coverage.gitignore_applied);
}

#[tokio::test]
async fn graph_view_claims_no_symbols_and_pays_for_its_edges() {
    let files: Vec<(String, String)> =
        std::iter::once(("mod.rs".to_string(), rust_source("hub", 3)))
            .chain((0..30).map(|i| (format!("m{i:02}.rs"), rust_source(&format!("m{i}"), 20))))
            .collect();
    let refs: Vec<(&str, String)> = files.iter().map(|(n, b)| (n.as_str(), b.clone())).collect();
    let (_dir, target, tool) = fixture(&refs);

    let roomy = introspect(
        &tool,
        json!({"target": target, "format": "graph", "max_tokens": 20000}),
    )
    .await;
    assert_eq!(roomy.coverage.files_included, 31);
    assert_eq!(roomy.coverage.symbols_included, 0, "the graph renders none");
    assert_eq!(roomy.coverage.symbols_total, 0);
    assert!(!roomy.coverage.is_partial());
    assert!(roomy.files_included.iter().all(|f| f.symbols.is_empty()));
    assert!(roomy.content.contains(" --> "), "edges rendered");
    assert!(roomy.content.contains("no symbols rendered"));

    // Tight: the edges are charged, so the limit holds and whole files drop.
    for limit in [180, 260, 400] {
        let tight = introspect(
            &tool,
            json!({"target": target, "format": "graph", "max_tokens": limit}),
        )
        .await;
        assert!(tight.tokens_used <= limit);
        assert_eq!(tight.tokens_used, estimate_content_tokens(&tight.content));
        assert!(tight.coverage.files_included < 31);
        assert_eq!(tight.coverage.symbols_included, 0);
    }
}

/// Review 2026-09-27 (F1): code_plan's planner had its own walker with no
/// per-path validation. It now uses the shared walk with the tool's policy:
/// a denied file under an allowed root is refused, not read.
#[tokio::test]
async fn code_plan_walk_validates_every_path() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write_file(root, "src/lib.rs", "pub fn ok() {}\n");
    write_file(root, "src/secret/keys.rs", "pub const K: &str = \"x\";\n");
    write_file(root, ".venv/pyvenv.cfg", "home = /usr\n");
    write_file(root, ".venv/lib/site-packages/dep.py", "def f(): pass\n");
    let config = scoped_config(
        format!("{}/**", root.to_string_lossy()),
        vec![format!("{}/src/secret/**", root.to_string_lossy())],
    );
    let err = CodePlan::with_safety_config(config)
        .execute(json!({"goal": "improve ok", "codebase_root": root.to_string_lossy()}))
        .await
        .unwrap_err();
    assert!(is_path_policy_error(&err.to_string()), "{err}");
}

#[tokio::test]
async fn test_code_query_include_bodies_and_line_spans() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write_file(
        root,
        "src/sample.rs",
        "// header\npub fn compute_answer(x: i32) -> i32 {\n    let doubled = x * 2;\n    doubled + 1\n}\n",
    );
    let config = scoped_config(format!("{}/**", root.to_string_lossy()), vec![]);
    let tool = CodeQuery::with_safety_config(config);
    let out = tool
        .execute(json!({
            "query": "compute_answer",
            "scope": root.to_string_lossy(),
            "include_bodies": true
        }))
        .await
        .unwrap();
    let item = &out["results"][0];
    assert_eq!(item["name"], "compute_answer");
    assert_eq!(item["line"], 2);
    assert_eq!(item["line_end"], 5);
    let body = item["body"].as_str().unwrap();
    assert!(body.contains("let doubled = x * 2;"), "{body}");
    assert!(body.contains("doubled + 1"), "{body}");
}

#[tokio::test]
async fn test_code_plan_honors_strategy_override_and_rejects_unknown() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write_file(root, "src/lib.rs", "pub fn alpha() {}\n");
    let config = scoped_config(format!("{}/**", root.to_string_lossy()), vec![]);
    let tool = CodePlan::with_safety_config(config);

    // Goal "explore alpha" would normally pick Exploratory, but strategy="impact_analysis"
    // overrides it and includes an impact_analysis phase.
    let plan = tool
        .execute(json!({
            "goal": "explore alpha",
            "strategy": "impact_analysis",
            "codebase_root": root.to_string_lossy()
        }))
        .await
        .unwrap();
    let actions: Vec<&str> = plan["phases"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|p| p["action"].as_str())
        .collect();
    assert!(actions.contains(&"impact_analysis"), "{actions:?}");

    let bad = tool
        .execute(json!({
            "goal": "explore alpha",
            "strategy": "nonexistent_strategy",
            "codebase_root": root.to_string_lossy()
        }))
        .await;
    assert!(bad.is_err());
}

#[tokio::test]
async fn test_code_diff_plan_reports_caller_line_transitive_deps_and_change_type_order() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write_file(root, "src/leaf.rs", "pub fn leaf_helper() -> i32 { 42 }\n");
    write_file(
        root,
        "src/mid_service.rs",
        "// line 1\n// line 2\npub fn run_mid() -> i32 { crate::leaf::leaf_helper() }\n",
    );
    write_file(
        root,
        "src/top_consumer.rs",
        "pub fn run_top() -> i32 { crate::mid_service::run_mid() }\n",
    );
    let config = scoped_config(format!("{}/**", root.to_string_lossy()), vec![]);
    let tool = CodeDiffPlan::with_safety_config(config);
    let out = tool
        .execute(json!({
            "target_file": root.join("src/leaf.rs").to_string_lossy(),
            "change_type": "delete",
            "affected_symbol": "leaf_helper",
            "codebase_root": root.to_string_lossy()
        }))
        .await
        .unwrap();

    assert_eq!(out["direct_callers"][0]["line"], 3);
    assert!(out["direct_callers"][0]["context"]
        .as_str()
        .unwrap()
        .contains("leaf_helper"));
    let transitive: Vec<&str> = out["transitive_deps"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert!(
        transitive.iter().any(|p| p.ends_with("top_consumer.rs")),
        "{transitive:?}"
    );
    let order: Vec<&str> = out["suggested_order"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert!(order.iter().any(|step| step.contains("Delete target")));
    assert_eq!(out["match_precision"], "heuristic_lexical");
}

#[tokio::test]
async fn test_code_query_include_bodies_handles_braces_in_strings_and_comments() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write_file(
        root,
        "src/lib.rs",
        "pub fn full_span() -> &'static str {\n    let brace = \"}\";\n    // } in comment\n    let _ = brace;\n    \"complete_tail_marker\"\n}\n",
    );
    let config = scoped_config(format!("{}/**", root.to_string_lossy()), vec![]);
    let out = CodeQuery::with_safety_config(config)
        .execute(json!({
            "query": "full_span",
            "scope": root.to_string_lossy(),
            "include_bodies": true
        }))
        .await
        .unwrap();
    let results = out["results"].as_array().unwrap();
    assert_eq!(results.len(), 1, "{out}");
    assert_eq!(results[0]["line_end"], 6);
    assert!(
        results[0]["body"]
            .as_str()
            .unwrap()
            .contains("complete_tail_marker"),
        "body was truncated early at inner string/comment brace: {out}"
    );
}

#[tokio::test]
async fn test_introspect_reports_git_failure_instead_of_clean_coverage() {
    if !std::process::Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
    {
        return;
    }
    let (dir, tool) = walk_fixture();
    let root = dir.path();
    write_file(root, ".git", "gitdir: /definitely/missing/gitdir/path\n");
    write_file(root, "src/lib.rs", "pub fn broken_git_repo() {}\n");

    let result = introspect(
        &tool,
        json!({"target": root.to_string_lossy(), "max_tokens": 20000}),
    )
    .await;
    assert!(!result.coverage.gitignore_applied);
    assert!(
        result.coverage.gitignore_error.is_some(),
        "expected gitignore_error on broken .git worktree: {:?}",
        result.coverage
    );
    assert!(result.coverage.is_partial());
    assert!(
        result.content.contains("gitignore filter failed"),
        "{}",
        result.content
    );
}

#[tokio::test]
async fn test_code_query_include_bodies_marks_unresolved_span_partial_instead_of_signature() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write_file(
        root,
        "src/mixed.rs",
        "pub trait QueryTargetOps {\n    fn query_target_decl(&self) -> i32;\n}\n\npub fn query_target_complete() -> i32 {\n    42\n}\n\npub fn query_target_unclosed() -> i32 {\n    let partial_marker = 7;\n",
    );
    let config = scoped_config(format!("{}/**", root.to_string_lossy()), vec![]);
    let out = CodeQuery::with_safety_config(config)
        .execute(json!({
            "query": "query_target",
            "scope": root.to_string_lossy(),
            "include_bodies": true
        }))
        .await
        .unwrap();

    assert_eq!(out["truncated"], true, "{out}");
    assert_eq!(out["partial_bodies"], 2, "{out}");
    let results = out["results"].as_array().unwrap();
    let by_name = |name: &str| {
        results
            .iter()
            .find(|r| r["name"] == name)
            .unwrap_or_else(|| panic!("missing {name} in {results:?}"))
    };

    let complete = by_name("query_target_complete");
    assert!(complete["body"].as_str().unwrap().contains("42"));
    assert!(complete.get("body_partial").is_none());

    for unresolved_name in ["query_target_decl", "query_target_unclosed"] {
        let item = by_name(unresolved_name);
        assert!(
            item["body"].is_null(),
            "unresolved body must be null rather than signature stand-in: {item}"
        );
        assert_eq!(item["body_partial"], true, "{item}");
    }
}

#[tokio::test]
async fn test_code_query_propagates_parser_partial_to_truncated_and_emits_enum_kind() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write_file(
        root,
        "src/good.rs",
        "pub enum StatusKind { Ready, Busy }\npub fn handle_nested<T: AsRef<str>>(s: T) -> usize { s.as_ref().len() }\n",
    );
    write_file(
        root,
        "src/broken_decl.rs",
        "pub fn unparsed_target<T: AsRef<str>(s: T) {}\n",
    );
    let config = scoped_config(format!("{}/**", root.to_string_lossy()), vec![]);
    let tool = CodeQuery::with_safety_config(config);

    let out = tool
        .execute(json!({
            "query": "StatusKind handle_nested unparsed_target",
            "scope": root.to_string_lossy()
        }))
        .await
        .unwrap();
    assert_eq!(out["truncated"], true, "{out}");
    assert_eq!(out["incomplete_corpus"], true, "{out}");
    assert_eq!(out["partial_parse_files"], 1, "{out}");

    let results = out["results"].as_array().unwrap();
    let enum_hit = results
        .iter()
        .find(|r| r["name"] == "StatusKind")
        .expect("StatusKind must be returned");
    assert_eq!(enum_hit["kind"], "Enum", "{enum_hit}");
    assert_eq!(enum_hit["signature"], "enum StatusKind", "{enum_hit}");
    assert!(
        results.iter().any(|r| r["name"] == "handle_nested"),
        "nested-generic function must be indexed: {results:?}"
    );
}

#[tokio::test]
async fn test_introspect_and_query_report_unextracted_languages_partial_and_extract_ts_classes_and_inline_attrs(
) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write_file(root, "pkg/service.go", "package pkg\nfunc Serve() {}\n");
    let config = scoped_config(format!("{}/**", root.to_string_lossy()), vec![]);

    let go_introspect = introspect(
        &CodeIntrospect::with_safety_config(config.clone()),
        json!({"target": root.join("pkg").to_string_lossy(), "max_tokens": 8000}),
    )
    .await;
    assert!(
        go_introspect.truncated,
        "non-empty Go source without a symbol extractor must report truncated=true: {go_introspect:?}"
    );

    let go_query = CodeQuery::with_safety_config(config.clone())
        .execute(json!({
            "query": "Serve",
            "scope": root.join("pkg").to_string_lossy()
        }))
        .await
        .unwrap();
    assert_eq!(go_query["partial_parse_files"], 1, "{go_query}");
    assert_eq!(go_query["truncated"], true, "{go_query}");

    write_file(
        root,
        "web/widget.tsx",
        "export abstract class BaseWidget {}\nexport default class PrimaryWidget extends BaseWidget {}\n",
    );
    write_file(
        root,
        "rs/hot.rs",
        "#[inline] pub fn hot_entry() -> usize { 1 }\n#[derive(Debug)] pub struct HotState;\n",
    );

    let web_introspect = introspect(
        &CodeIntrospect::with_safety_config(config.clone()),
        json!({"target": root.join("web").to_string_lossy(), "max_tokens": 8000}),
    )
    .await;
    assert!(!web_introspect.truncated, "{web_introspect:?}");
    assert!(web_introspect.content.contains("BaseWidget"));
    assert!(web_introspect.content.contains("PrimaryWidget"));

    let rs_introspect = introspect(
        &CodeIntrospect::with_safety_config(config),
        json!({"target": root.join("rs").to_string_lossy(), "max_tokens": 8000}),
    )
    .await;
    assert!(!rs_introspect.truncated, "{rs_introspect:?}");
    assert!(rs_introspect.content.contains("hot_entry"));
    assert!(rs_introspect.content.contains("HotState"));
}

#[cfg(unix)]
#[test]
fn introspection_walk_flags_non_utf8_git_and_walked_paths_without_lossy_matching() {
    use std::ffi::OsStr;
    use std::io::Write;
    use std::os::unix::ffi::OsStrExt;

    // 1. Direct walked-path filter never matches U+FFFD lossy strings against git sets.
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let bad_path = root.join("src").join(OsStr::from_bytes(b"bad\xff.rs"));
    let mut synthetic_walk = walk::SourceWalk {
        files: vec![root.join("src/ok.rs"), bad_path],
        ..Default::default()
    };
    let mut visible = std::collections::HashSet::new();
    visible.insert("src/ok.rs".to_string());
    visible.insert("src/bad\u{fffd}.rs".to_string());
    walk::apply_git_visible_filter(
        &mut synthetic_walk,
        root,
        crate::analysis::repo_inventory::GitVisibleProbe::Visible {
            files: visible,
            invalid_utf8_paths: vec![],
        },
        false,
    );
    assert!(synthetic_walk.truncated);
    assert_eq!(synthetic_walk.files_skipped, 1);
    assert_eq!(synthetic_walk.files, vec![root.join("src/ok.rs")]);

    // 2. Real git index with non-UTF-8 path sets SourceWalk.truncated and files_skipped.
    let git_ok = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(root)
        .output()
        .is_ok_and(|o| o.status.success());
    if !git_ok {
        return;
    }
    write_file(root, "src/lib.rs", "pub fn clean_walk() {}\n");
    let hash_out = std::process::Command::new("git")
        .args(["hash-object", "-w", "src/lib.rs"])
        .current_dir(root)
        .output()
        .unwrap();
    if !hash_out.status.success() {
        return;
    }
    let blob = String::from_utf8(hash_out.stdout).unwrap();
    let blob = blob.trim();
    let mut child = std::process::Command::new("git")
        .args(["update-index", "-z", "--index-info"])
        .current_dir(root)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    {
        let stdin = child.stdin.as_mut().unwrap();
        stdin
            .write_all(format!("100644 {blob} 0\t").as_bytes())
            .unwrap();
        stdin.write_all(b"src/bad_\xff.rs\0").unwrap();
    }
    if !child.wait().unwrap().success() {
        return;
    }

    let walked = walk::source_files(root, None, MAX_WALK_DEPTH).unwrap();
    assert!(walked.truncated, "non-UTF-8 git path must set truncated");
    assert!(
        walked.files_skipped >= 1,
        "non-UTF-8 git path must increment files_skipped"
    );
    assert!(walked.files.iter().all(|p| p.to_str().is_some()));
}
