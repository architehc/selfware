use super::*;
use serde_json::json;

/// The search tools now enforce the workspace path policy (they walk and read
/// the filesystem on a user-supplied path). Tests that use temp-dir fixtures
/// outside the workspace allow those fixtures explicitly, mirroring the file
/// tool tests.
fn permissive_safety_config() -> SafetyConfig {
    SafetyConfig {
        allowed_paths: vec!["/**".to_string()],
        ..SafetyConfig::default()
    }
}

// =========================================================================
// cached_regex tests
// =========================================================================

#[test]
fn test_cached_regex_simple_pattern() {
    let re = cached_regex("hello").unwrap();
    assert!(re.is_match("hello world"));
    assert!(!re.is_match("goodbye"));
}

#[test]
fn test_cached_regex_returns_same_result_on_second_call() {
    let re1 = cached_regex("test_cache_[0-9]+").unwrap();
    let re2 = cached_regex("test_cache_[0-9]+").unwrap();
    assert_eq!(re1.as_str(), re2.as_str());
}

#[test]
fn test_cached_regex_rejects_too_long_pattern() {
    let long_pattern = "a".repeat(MAX_PATTERN_LENGTH + 1);
    let result = cached_regex(&long_pattern);
    assert!(result.is_err());
    let msg = result.unwrap_err().to_string();
    assert!(msg.contains("too long"));
}

#[test]
fn test_cached_regex_exactly_max_length_ok() {
    let pattern = "a".repeat(MAX_PATTERN_LENGTH);
    assert!(cached_regex(&pattern).is_ok());
}

#[test]
fn test_cached_regex_invalid_pattern() {
    let result = cached_regex("[invalid(");
    assert!(result.is_err());
}

#[test]
fn test_cached_regex_case_insensitive_via_flag() {
    let re = cached_regex("(?i)hello").unwrap();
    assert!(re.is_match("HELLO"));
    assert!(re.is_match("Hello"));
}

#[test]
fn test_cached_regex_empty_pattern() {
    let re = cached_regex("").unwrap();
    assert!(re.is_match("anything")); // empty regex matches everything
}

#[test]
fn test_cached_regex_special_chars() {
    let re = cached_regex(r"\bfn\b").unwrap();
    assert!(re.is_match("pub fn main()"));
    assert!(!re.is_match("function_name"));
}

// =========================================================================
// build_symbol_patterns tests
// =========================================================================

#[test]
fn test_build_symbol_patterns_function() {
    let patterns = build_symbol_patterns("function", "test").unwrap();
    assert_eq!(patterns.len(), 1);
    assert_eq!(patterns[0].1, "function");
}

#[test]
fn test_build_symbol_patterns_struct() {
    let patterns = build_symbol_patterns("struct", "MyStruct").unwrap();
    assert_eq!(patterns.len(), 1);
    assert_eq!(patterns[0].1, "struct");
}

#[test]
fn test_build_symbol_patterns_enum() {
    let patterns = build_symbol_patterns("enum", "State").unwrap();
    assert_eq!(patterns.len(), 1);
    assert_eq!(patterns[0].1, "enum");
}

#[test]
fn test_build_symbol_patterns_trait() {
    let patterns = build_symbol_patterns("trait", "Handler").unwrap();
    assert_eq!(patterns.len(), 1);
    assert_eq!(patterns[0].1, "trait");
}

#[test]
fn test_build_symbol_patterns_impl() {
    let patterns = build_symbol_patterns("impl", "Config").unwrap();
    assert_eq!(patterns.len(), 1);
    assert_eq!(patterns[0].1, "impl");
}

#[test]
fn test_build_symbol_patterns_const() {
    let patterns = build_symbol_patterns("const", "MAX").unwrap();
    assert_eq!(patterns.len(), 1);
    assert_eq!(patterns[0].1, "const");
}

#[test]
fn test_build_symbol_patterns_type() {
    let patterns = build_symbol_patterns("type", "Result").unwrap();
    assert_eq!(patterns.len(), 1);
    assert_eq!(patterns[0].1, "type");
}

#[test]
fn test_build_symbol_patterns_mod() {
    let patterns = build_symbol_patterns("mod", "tests").unwrap();
    assert_eq!(patterns.len(), 1);
    assert_eq!(patterns[0].1, "mod");
}

#[test]
fn test_build_symbol_patterns_union() {
    let patterns = build_symbol_patterns("union", "Word").unwrap();
    assert_eq!(patterns.len(), 1);
    assert_eq!(patterns[0].1, "union");
}

#[test]
fn test_build_symbol_patterns_static() {
    let patterns = build_symbol_patterns("static", "GLOBAL").unwrap();
    assert_eq!(patterns.len(), 1);
    assert_eq!(patterns[0].1, "static");
}

#[test]
fn test_build_symbol_patterns_macro() {
    let patterns = build_symbol_patterns("macro", "make_it").unwrap();
    assert_eq!(patterns.len(), 1);
    assert_eq!(patterns[0].1, "macro");
}

#[test]
fn test_build_symbol_patterns_all() {
    let patterns = build_symbol_patterns("all", "anything").unwrap();
    assert_eq!(patterns.len(), 11);
    let types: Vec<&str> = patterns.iter().map(|p| p.1).collect();
    assert!(types.contains(&"function"));
    assert!(types.contains(&"struct"));
    assert!(types.contains(&"enum"));
    assert!(types.contains(&"union"));
    assert!(types.contains(&"trait"));
    assert!(types.contains(&"impl"));
    assert!(types.contains(&"const"));
    assert!(types.contains(&"static"));
    assert!(types.contains(&"type"));
    assert!(types.contains(&"mod"));
    assert!(types.contains(&"macro"));
}

#[test]
fn test_build_symbol_patterns_unknown_falls_back_to_all() {
    let patterns = build_symbol_patterns("unknown_type", "test").unwrap();
    assert_eq!(patterns.len(), 11);
}

// =========================================================================
// Symbol regex matching tests
// =========================================================================

#[test]
fn test_fn_pattern_matches_pub_fn() {
    let sr = &*SYMBOL_REGEXES;
    let caps = sr
        .fn_pattern
        .captures("pub fn my_function(x: i32)")
        .unwrap();
    assert_eq!(caps.get(1).unwrap().as_str(), "my_function");
}

#[test]
fn test_fn_pattern_matches_async_fn() {
    let sr = &*SYMBOL_REGEXES;
    let caps = sr.fn_pattern.captures("pub async fn fetch_data()").unwrap();
    assert_eq!(caps.get(1).unwrap().as_str(), "fetch_data");
}

#[test]
fn test_fn_pattern_matches_private_fn() {
    let sr = &*SYMBOL_REGEXES;
    let caps = sr.fn_pattern.captures("fn helper()").unwrap();
    assert_eq!(caps.get(1).unwrap().as_str(), "helper");
}

#[test]
fn test_struct_pattern_matches() {
    let sr = &*SYMBOL_REGEXES;
    let caps = sr.struct_pattern.captures("pub struct Config {").unwrap();
    assert_eq!(caps.get(1).unwrap().as_str(), "Config");
}

#[test]
fn test_enum_pattern_matches() {
    let sr = &*SYMBOL_REGEXES;
    let caps = sr.enum_pattern.captures("pub enum State {").unwrap();
    assert_eq!(caps.get(1).unwrap().as_str(), "State");
}

#[test]
fn test_trait_pattern_matches() {
    let sr = &*SYMBOL_REGEXES;
    let caps = sr.trait_pattern.captures("pub trait Handler {").unwrap();
    assert_eq!(caps.get(1).unwrap().as_str(), "Handler");
}

#[test]
fn test_impl_pattern_matches_simple() {
    let sr = &*SYMBOL_REGEXES;
    let caps = sr.impl_pattern.captures("impl Config {").unwrap();
    assert_eq!(caps.get(1).unwrap().as_str(), "Config");
}

#[test]
fn test_const_pattern_matches() {
    let sr = &*SYMBOL_REGEXES;
    let caps = sr
        .const_pattern
        .captures("pub const MAX_SIZE: usize = 100;")
        .unwrap();
    assert_eq!(caps.get(1).unwrap().as_str(), "MAX_SIZE");
}

#[test]
fn test_type_pattern_matches() {
    let sr = &*SYMBOL_REGEXES;
    let caps = sr
        .type_pattern
        .captures("pub type Result<T> = std::result::Result<T, Error>;")
        .unwrap();
    assert_eq!(caps.get(1).unwrap().as_str(), "Result");
}

#[test]
fn test_mod_pattern_matches() {
    let sr = &*SYMBOL_REGEXES;
    let caps = sr.mod_pattern.captures("pub mod tests {").unwrap();
    assert_eq!(caps.get(1).unwrap().as_str(), "tests");
}

#[test]
fn test_fn_pattern_pub_crate() {
    let sr = &*SYMBOL_REGEXES;
    let caps = sr
        .fn_pattern
        .captures("pub(crate) fn internal_fn()")
        .unwrap();
    assert_eq!(caps.get(1).unwrap().as_str(), "internal_fn");
}

// =========================================================================
// Tool name/schema/description tests
// =========================================================================

#[test]
fn test_grep_search_tool_name() {
    let tool = GrepSearch::new();
    assert_eq!(tool.name(), "grep_search");
}

#[test]
fn test_glob_find_tool_name() {
    let tool = GlobFind::new();
    assert_eq!(tool.name(), "glob_find");
}

#[test]
fn test_symbol_search_tool_name() {
    let tool = SymbolSearch::new();
    assert_eq!(tool.name(), "symbol_search");
}

#[test]
fn test_grep_search_description_non_empty() {
    assert!(!GrepSearch::new().description().is_empty());
}

#[test]
fn test_glob_find_description_non_empty() {
    assert!(!GlobFind::new().description().is_empty());
}

#[test]
fn test_symbol_search_description_non_empty() {
    assert!(!SymbolSearch::new().description().is_empty());
}

#[test]
fn test_grep_search_schema_has_pattern_and_path() {
    let schema = GrepSearch::new().schema();
    assert!(schema["properties"].get("pattern").is_some());
    assert!(schema["properties"].get("path").is_some());
    let required = schema["required"].as_array().unwrap();
    assert!(required.contains(&serde_json::json!("pattern")));
    assert!(required.contains(&serde_json::json!("path")));
}

#[test]
fn test_glob_find_schema_has_pattern() {
    let schema = GlobFind::new().schema();
    assert!(schema["properties"].get("pattern").is_some());
    let required = schema["required"].as_array().unwrap();
    assert!(required.contains(&serde_json::json!("pattern")));
}

#[test]
fn test_symbol_search_schema_has_name() {
    let schema = SymbolSearch::new().schema();
    assert!(schema["properties"].get("name").is_some());
    let required = schema["required"].as_array().unwrap();
    assert!(required.contains(&serde_json::json!("name")));
}

#[test]
fn test_grep_search_schema_optional_fields() {
    let schema = GrepSearch::new().schema();
    assert!(schema["properties"].get("recursive").is_some());
    assert!(schema["properties"].get("case_insensitive").is_some());
    assert!(schema["properties"].get("context_lines").is_some());
    assert!(schema["properties"].get("max_matches").is_some());
    assert!(schema["properties"].get("offset").is_some());
    assert!(schema["properties"].get("include").is_some());
    assert!(schema["properties"].get("exclude").is_some());
}

// =========================================================================
// GrepMatch / GrepSearchResult struct tests
// =========================================================================

#[test]
fn test_grep_match_serialization() {
    let m = GrepMatch {
        file: "test.rs".to_string(),
        line: 10,
        column: 5,
        content: "fn test()".to_string(),
        context_before: vec!["// comment".to_string()],
        context_after: vec!["}".to_string()],
    };
    let json = serde_json::to_string(&m).unwrap();
    assert!(json.contains("test.rs"));
    assert!(json.contains("fn test()"));
}

#[test]
fn test_grep_search_result_serialization() {
    let result = GrepSearchResult {
        matches: vec![],
        total_matches: 0,
        file_count: 0,
        skipped_large_files: 0,
        unreadable_files: 0,
        walk_errors: 0,
        first_walk_error: None,
    };
    let json = serde_json::to_string(&result).unwrap();
    assert!(json.contains("total_matches"));
}

// =========================================================================
// Metadata tests
// =========================================================================

#[test]
fn test_grep_search_metadata_read_only() {
    let meta = GrepSearch::new().metadata();
    assert!(meta.read_only);
}

#[test]
fn test_glob_find_metadata_read_only() {
    let meta = GlobFind::new().metadata();
    assert!(meta.read_only);
}

#[tokio::test]
async fn test_glob_find_starstar_recursion() {
    let dir = tempfile::tempdir().unwrap();
    let top = dir.path().join("top.rs");
    let nested = dir.path().join("src").join("nested.rs");
    let deep = dir.path().join("src").join("deep").join("bottom.rs");

    std::fs::create_dir_all(top.parent().unwrap()).unwrap();
    std::fs::write(&top, "").unwrap();
    std::fs::create_dir_all(nested.parent().unwrap()).unwrap();
    std::fs::write(&nested, "").unwrap();
    std::fs::create_dir_all(deep.parent().unwrap()).unwrap();
    std::fs::write(&deep, "").unwrap();

    let tool = GlobFind::with_safety_config(permissive_safety_config());

    // `**/*.rs` must recurse arbitrarily deep.
    let result = tool
        .execute(json!({"pattern": "**/*.rs", "path": dir.path()}))
        .await
        .unwrap();
    let files = result["files"].as_array().unwrap();
    assert_eq!(files.len(), 3, "expected all three .rs files");
    let names: Vec<&str> = files.iter().map(|v| v["path"].as_str().unwrap()).collect();
    assert!(names.iter().any(|p| p.ends_with("top.rs")));
    assert!(names.iter().any(|p| p.ends_with("nested.rs")));
    assert!(names.iter().any(|p| p.ends_with("bottom.rs")));

    // `*.rs` must match only the top-level file.
    let result = tool
        .execute(json!({"pattern": "*.rs", "path": dir.path()}))
        .await
        .unwrap();
    let files = result["files"].as_array().unwrap();
    assert_eq!(files.len(), 1, "expected only top-level .rs file");
    assert!(files[0]["path"].as_str().unwrap().ends_with("top.rs"));
}

#[test]
fn test_symbol_search_metadata_read_only() {
    let meta = SymbolSearch::new().metadata();
    assert!(meta.read_only);
}

/// glob_find must reject an out-of-workspace search root with the path-policy
/// error (regression for the search-tools bypass of path validation).
#[tokio::test]
async fn test_glob_find_rejects_out_of_workspace_path() {
    let tool = GlobFind::with_safety_config(SafetyConfig::default());
    let result = tool
        .execute(json!({"pattern": "*.conf", "path": "/etc"}))
        .await;
    let err = result.expect_err("glob_find on /etc must be rejected");
    let message = err.to_string();
    assert!(
        message.contains("outside working directory")
            || message.contains("not in allowed list")
            || message.contains("protected system path"),
        "expected a path-policy rejection, got: {}",
        message
    );
}

/// symbol_search must reject an out-of-workspace search root with the
/// path-policy error (regression for the search-tools bypass of path
/// validation).
#[tokio::test]
async fn test_symbol_search_rejects_out_of_workspace_path() {
    let tool = SymbolSearch::with_safety_config(SafetyConfig::default());
    let result = tool.execute(json!({"name": "root", "path": "/etc"})).await;
    let err = result.expect_err("symbol_search on /etc must be rejected");
    let message = err.to_string();
    assert!(
        message.contains("outside working directory")
            || message.contains("not in allowed list")
            || message.contains("protected system path"),
        "expected a path-policy rejection, got: {}",
        message
    );
}

/// symbol_search must still work on a legal in-workspace-style root (allowed
/// via the explicit permissive config).
#[tokio::test]
async fn test_symbol_search_works_inside_workspace() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("lib.rs"), "pub fn helper_symbol() {}\n").unwrap();

    let tool = SymbolSearch::with_safety_config(permissive_safety_config());
    let result = tool
        .execute(json!({"name": "helper_symbol", "path": dir.path()}))
        .await
        .unwrap();
    let symbols = result["symbols"].as_array().unwrap();
    assert_eq!(symbols.len(), 1, "expected to find helper_symbol");
    assert!(symbols[0]["name"]
        .as_str()
        .unwrap()
        .contains("helper_symbol"));
}

/// P1 regression: glob_find must not enumerate entries under a denied
/// subdirectory inside an allowed root (same per-file rule `file_read`
/// enforces).
#[tokio::test]
async fn test_glob_find_denied_child_not_enumerated() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("denied_dir")).unwrap();
    std::fs::write(dir.path().join("public.txt"), "").unwrap();
    std::fs::write(dir.path().join("denied_dir/secret.txt"), "").unwrap();

    let tool = GlobFind::with_safety_config(SafetyConfig {
        allowed_paths: vec!["/**".to_string()],
        denied_paths: vec!["denied_dir".to_string()],
        ..SafetyConfig::default()
    });
    let result = tool
        .execute(json!({"pattern": "**/*.txt", "path": dir.path()}))
        .await
        .unwrap();
    let files = result["files"].as_array().unwrap();
    assert!(!files.is_empty(), "allowed files must still be enumerated");
    for f in files {
        let path = f["path"].as_str().unwrap();
        assert!(
            !path.contains("denied_dir"),
            "denied entry leaked from glob_find: {}",
            path
        );
    }
    let public = files
        .iter()
        .any(|f| f["path"].as_str().unwrap().ends_with("public.txt"));
    assert!(public, "the allowed file must still be enumerated");
}

/// P1 regression: symbol_search reads every descendant `.rs` file — a denied
/// subdirectory inside an allowed root must not be read, so no symbol from it
/// is reported.
#[tokio::test]
async fn test_symbol_search_denied_child_excluded() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("denied_dir")).unwrap();
    std::fs::write(dir.path().join("lib.rs"), "pub fn visible_helper() {}\n").unwrap();
    std::fs::write(
        dir.path().join("denied_dir/lib.rs"),
        "pub fn hidden_helper() {}\n",
    )
    .unwrap();

    let tool = SymbolSearch::with_safety_config(SafetyConfig {
        allowed_paths: vec!["/**".to_string()],
        denied_paths: vec!["denied_dir".to_string()],
        ..SafetyConfig::default()
    });
    let result = tool
        .execute(json!({"name": "helper", "path": dir.path()}))
        .await
        .unwrap();
    let symbols = result["symbols"].as_array().unwrap();
    assert!(!symbols.is_empty(), "allowed symbols must still be found");
    for s in symbols {
        let file = s["file"].as_str().unwrap();
        assert!(
            !file.contains("denied_dir"),
            "symbol from a denied subdirectory leaked: {}",
            file
        );
    }
    let visible = symbols
        .iter()
        .any(|s| s["name"].as_str().unwrap().contains("visible_helper"));
    assert!(visible, "the allowed symbol must be present");
}

/// symbol_search reads every descendant `.rs` file whole; one committed
/// oversized file must not cost the run its memory, so a file over
/// `MAX_SOURCE_READ_SIZE` is skipped like an unreadable one (the rest of
/// the tree is still searched).
#[tokio::test]
async fn test_symbol_search_skips_oversized_files() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("lib.rs"), "pub fn small_helper() {}\n").unwrap();
    // Sparse: takes no disk, but is larger than the per-file read bound.
    std::fs::File::create(dir.path().join("big.rs"))
        .unwrap()
        .set_len(MAX_SOURCE_READ_SIZE + 1)
        .unwrap();

    let tool = SymbolSearch::with_safety_config(permissive_safety_config());
    let result = tool
        .execute(json!({"name": "helper", "path": dir.path()}))
        .await
        .unwrap();
    let symbols = result["symbols"].as_array().unwrap();
    assert_eq!(symbols.len(), 1, "{symbols:?}");
    assert_eq!(symbols[0]["name"], "small_helper");
}

#[cfg(unix)]
#[tokio::test]
async fn test_glob_find_skips_hardlinked_files() {
    let dir = tempfile::tempdir().unwrap();
    let normal = dir.path().join("normal.txt");
    let secret = dir.path().join("outside_secret.txt");
    let hardlink = dir.path().join("linked.txt");
    std::fs::write(&normal, "ok").unwrap();
    std::fs::write(&secret, "secret").unwrap();
    std::fs::hard_link(&secret, &hardlink).unwrap();

    let tool = GlobFind::with_safety_config(permissive_safety_config());
    let result = tool
        .execute(json!({"pattern": "*.txt", "path": dir.path()}))
        .await
        .unwrap();
    let files = result["files"].as_array().unwrap();
    let names: Vec<&str> = files.iter().map(|v| v["path"].as_str().unwrap()).collect();
    assert!(names.iter().any(|p| p.ends_with("normal.txt")));
    assert!(
        !names.iter().any(|p| p.ends_with("linked.txt")),
        "hard-linked files (nlink > 1) must be excluded by broad_discovery_file_is_safe: {names:?}"
    );
    assert_eq!(result["truncated"], true, "{result}");
    assert_eq!(result["incomplete_corpus"], true, "{result}");
}

#[tokio::test]
async fn test_symbol_search_matches_trait_impl_skips_comments_and_strings_and_reports_truncation() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("lib.rs"),
        r##"
// pub fn Widget() {}
/* pub struct Widget {} */
pub struct Widget;
impl std::fmt::Display for Widget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let fake = "pub fn Widget() {}";
        let raw_fake = r#"
pub fn Widget() {}
impl Clone for Widget {}
"#;
        let _ = (fake, raw_fake);
        write!(f, "Widget")
    }
}
"##,
    )
    .unwrap();
    // Add an oversized unreadable file to verify `unreadable_files` reporting.
    std::fs::File::create(dir.path().join("oversized.rs"))
        .unwrap()
        .set_len(MAX_SOURCE_READ_SIZE + 1)
        .unwrap();

    let tool = SymbolSearch::with_safety_config(permissive_safety_config());

    // `symbol_type: "impl"` must find `impl std::fmt::Display for Widget`.
    let impl_res = tool
        .execute(json!({"name": "Widget", "symbol_type": "impl", "path": dir.path()}))
        .await
        .unwrap();
    let impl_syms = impl_res["symbols"].as_array().unwrap();
    assert_eq!(impl_syms.len(), 1, "{impl_res}");
    assert_eq!(impl_syms[0]["name"], "Widget");
    assert_eq!(impl_syms[0]["symbol_type"], "impl");
    assert_eq!(impl_res["truncated"], true);
    assert_eq!(impl_res["incomplete_corpus"], true);
    assert_eq!(impl_res["skipped_large_files"], 1);
    assert_eq!(impl_res["total_matches"], 1);
    assert_eq!(impl_res["unreadable_files"], 1);

    // `symbol_type: "all"` finds only the real struct + real impl (2 matches),
    // never the commented-out or string-literal `Widget` lines.
    let all_res = tool
        .execute(json!({"name": "Widget", "symbol_type": "all", "path": dir.path()}))
        .await
        .unwrap();
    assert_eq!(all_res["count"], 2, "{all_res}");
    assert_eq!(all_res["total_matches"], 2);
    assert_eq!(all_res["truncated"], true);
    assert_eq!(all_res["incomplete_corpus"], true);
    assert_eq!(all_res["skipped_large_files"], 1);

    // Capping `max_results: 1` sets `truncated: true` while keeping `total_matches: 2`.
    let capped = tool
        .execute(
            json!({"name": "Widget", "symbol_type": "all", "max_results": 1, "path": dir.path()}),
        )
        .await
        .unwrap();
    assert_eq!(capped["count"], 1);
    assert_eq!(capped["total_matches"], 2);
    assert_eq!(capped["truncated"], true);
    assert_eq!(capped["unreadable_files"], 1);
    assert_eq!(capped["walk_errors"], 0);
}

#[cfg(unix)]
#[tokio::test]
async fn test_unreadable_subdirectory_surfaces_walk_errors_for_glob_find_and_symbol_search() {
    use std::os::unix::fs::PermissionsExt;

    if unsafe { libc::geteuid() } == 0 {
        // Root bypasses mode 000 directory permissions, so skip cleanly.
        return;
    }

    struct RestoreDirMode {
        path: std::path::PathBuf,
    }
    impl Drop for RestoreDirMode {
        fn drop(&mut self) {
            let _ = std::fs::set_permissions(&self.path, std::fs::Permissions::from_mode(0o755));
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let blocked = dir.path().join("blocked");
    std::fs::create_dir_all(&blocked).unwrap();
    std::fs::write(
        dir.path().join("visible.rs"),
        "pub fn visible_marker() {}\n",
    )
    .unwrap();
    std::fs::write(blocked.join("hidden.rs"), "pub fn hidden_marker() {}\n").unwrap();

    std::fs::set_permissions(&blocked, std::fs::Permissions::from_mode(0o000)).unwrap();
    let _restore = RestoreDirMode {
        path: blocked.clone(),
    };

    let glob = GlobFind::with_safety_config(permissive_safety_config());
    let glob_res = glob
        .execute(json!({"pattern": "**/*.rs", "path": dir.path()}))
        .await
        .unwrap();
    assert_eq!(glob_res["count"], 1, "{glob_res}");
    assert_eq!(glob_res["truncated"], true, "{glob_res}");
    assert!(
        glob_res["walk_errors"].as_u64().unwrap_or(0) >= 1,
        "glob_find must report walk errors on unreadable subdir: {glob_res}"
    );
    let glob_err = glob_res["first_walk_error"]
        .as_str()
        .expect("glob_find must record first_walk_error");
    assert!(
        !glob_err.is_empty(),
        "first_walk_error must be non-empty: {glob_res}"
    );

    let symbols = SymbolSearch::with_safety_config(permissive_safety_config());
    let sym_res = symbols
        .execute(json!({"name": "marker", "path": dir.path()}))
        .await
        .unwrap();
    assert_eq!(sym_res["count"], 1, "{sym_res}");
    assert_eq!(sym_res["truncated"], true, "{sym_res}");
    assert!(
        sym_res["walk_errors"].as_u64().unwrap_or(0) >= 1,
        "symbol_search must report walk errors on unreadable subdir: {sym_res}"
    );
    let sym_err = sym_res["first_walk_error"]
        .as_str()
        .expect("symbol_search must record first_walk_error");
    assert!(
        !sym_err.is_empty(),
        "first_walk_error must be non-empty: {sym_res}"
    );
}

#[tokio::test]
async fn test_clean_directory_is_not_truncated_and_omitted_hardlink_or_non_utf8_marks_truncated() {
    let clean = tempfile::tempdir().unwrap();
    std::fs::write(clean.path().join("clean.rs"), "pub fn clean_fn() {}\n").unwrap();

    let glob = GlobFind::with_safety_config(permissive_safety_config());
    let clean_glob = glob
        .execute(json!({"pattern": "**/*.rs", "path": clean.path()}))
        .await
        .unwrap();
    assert_eq!(clean_glob["count"], 1, "{clean_glob}");
    assert_eq!(clean_glob["truncated"], false, "{clean_glob}");
    assert_eq!(clean_glob["incomplete_corpus"], false, "{clean_glob}");

    let symbols = SymbolSearch::with_safety_config(permissive_safety_config());
    let clean_sym = symbols
        .execute(json!({"name": "clean_fn", "path": clean.path()}))
        .await
        .unwrap();
    assert_eq!(clean_sym["count"], 1, "{clean_sym}");
    assert_eq!(clean_sym["truncated"], false, "{clean_sym}");
    assert_eq!(clean_sym["incomplete_corpus"], false, "{clean_sym}");

    #[cfg(unix)]
    {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        // Hard-linked `.rs` file is omitted from `symbol_search` and forces `truncated: true`.
        let hl_dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(hl_dir.path().join("ok.rs"), "pub fn visible_ok() {}\n").unwrap();
        let secret_rs = outside.path().join("secret.rs");
        std::fs::write(&secret_rs, "pub fn linked_hidden() {}\n").unwrap();
        std::fs::hard_link(&secret_rs, hl_dir.path().join("linked.rs")).unwrap();

        let hl_sym = symbols
            .execute(json!({"name": "linked_hidden", "path": hl_dir.path()}))
            .await
            .unwrap();
        assert_eq!(hl_sym["count"], 0, "{hl_sym}");
        assert_eq!(hl_sym["truncated"], true, "{hl_sym}");
        assert_eq!(hl_sym["incomplete_corpus"], true, "{hl_sym}");
        assert!(hl_sym["unreadable_files"].as_u64().unwrap_or(0) >= 1);

        // Strict non-UTF-8 path rejection without `U+FFFD` lossy replacement (works on APFS & ext4).
        let bad_path = clean.path().join(OsStr::from_bytes(b"bad_\xff.rs"));
        let glob_pat = glob::Pattern::new("**/*.rs").unwrap();
        let glob_opts = glob::MatchOptions {
            case_sensitive: true,
            require_literal_separator: true,
            require_literal_leading_dot: false,
        };
        let safety = permissive_safety_config();
        assert!(matches!(
            evaluate_glob_file_path(clean.path(), &bad_path, &glob_pat, glob_opts, &safety),
            GlobCandidateDisposition::NonUtf8
        ));
        assert_eq!(
            classify_symbol_search_file_path(clean.path(), &bad_path, &safety),
            SymbolPathDisposition::NonUtf8
        );

        // End-to-end walk check on filesystems permitting raw non-UTF-8 filenames (e.g. ext4/tmpfs).
        let raw_dir = tempfile::tempdir().unwrap();
        std::fs::write(raw_dir.path().join("ok.rs"), "pub fn ok_utf8() {}\n").unwrap();
        let raw_bad = raw_dir.path().join(OsStr::from_bytes(b"bad_\xff.rs"));
        if std::fs::write(&raw_bad, "pub fn ok_utf8() {}\n").is_ok() {
            let g_out = glob
                .execute(json!({"pattern": "**/*.rs", "path": raw_dir.path()}))
                .await
                .unwrap();
            assert_eq!(g_out["truncated"], true, "{g_out}");
            assert_eq!(g_out["incomplete_corpus"], true, "{g_out}");
            assert!(g_out["files"]
                .as_array()
                .unwrap()
                .iter()
                .all(|f| !f["path"].as_str().unwrap().contains('\u{fffd}')));

            let s_out = symbols
                .execute(json!({"name": "ok_utf8", "path": raw_dir.path()}))
                .await
                .unwrap();
            assert_eq!(s_out["truncated"], true, "{s_out}");
            assert_eq!(s_out["incomplete_corpus"], true, "{s_out}");
            assert!(s_out["symbols"]
                .as_array()
                .unwrap()
                .iter()
                .all(|s| !s["file"].as_str().unwrap().contains('\u{fffd}')));
        }
    }
}

#[tokio::test]
async fn test_symbol_search_extracts_attributed_items_statics_unions_macros_and_flags_partial_decls(
) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("items.rs"),
        r#"
#[inline] pub fn only_decl() {}
#[cfg_attr(all(unix, not(miri)), derive(Clone, Copy))] pub struct AttrStruct;
pub static GLOBAL: u32 = 1;
pub union Word {
    pub bits: u32,
    pub float: f32,
}
macro_rules! make_it {
    () => {};
}
"#,
    )
    .unwrap();

    let tool = SymbolSearch::with_safety_config(permissive_safety_config());

    for (query, sym_type, expected_name) in [
        ("only_decl", "function", "only_decl"),
        ("AttrStruct", "struct", "AttrStruct"),
        ("GLOBAL", "static", "GLOBAL"),
        ("Word", "union", "Word"),
        ("make_it", "macro", "make_it"),
    ] {
        let res = tool
            .execute(json!({"name": query, "symbol_type": sym_type, "path": dir.path()}))
            .await
            .unwrap();
        assert_eq!(
            res["count"], 1,
            "expected {expected_name} ({sym_type}): {res}"
        );
        assert_eq!(res["symbols"][0]["name"], expected_name, "{res}");
        assert_eq!(res["symbols"][0]["symbol_type"], sym_type, "{res}");
        assert_eq!(res["truncated"], false, "{res}");
        assert_eq!(res["incomplete_corpus"], false, "{res}");
    }

    let all_res = tool
        .execute(json!({"name": "", "symbol_type": "all", "path": dir.path()}))
        .await
        .unwrap();
    assert_eq!(all_res["count"], 5, "{all_res}");
    assert_eq!(all_res["truncated"], false, "{all_res}");

    // Multi-line split signature where the declaration keyword line lacks the item name
    // must mark `partial_files > 0`, `incomplete_corpus == true`, and `truncated == true`
    // instead of claiming a complete 0-match scan.
    let partial_dir = tempfile::tempdir().unwrap();
    std::fs::write(
        partial_dir.path().join("split.rs"),
        "pub fn\nsplit_decl_name() {}\n",
    )
    .unwrap();
    let partial_res = tool
        .execute(json!({"name": "split_decl_name", "symbol_type": "function", "path": partial_dir.path()}))
        .await
        .unwrap();
    assert_eq!(partial_res["count"], 0, "{partial_res}");
    assert_eq!(partial_res["partial_files"], 1, "{partial_res}");
    assert_eq!(partial_res["incomplete_corpus"], true, "{partial_res}");
    assert_eq!(partial_res["truncated"], true, "{partial_res}");
}

#[tokio::test]
async fn test_symbol_search_extracts_multiple_rust_declarations_on_same_line_and_flags_trailing_split_decl(
) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("same_line.rs"),
        concat!(
            "impl Foo { fn bar(&self) {} }\n",
            "impl MyTrait for TargetType { pub fn trait_method(&self) {} }\n",
            "pub fn alpha_fn() {} pub fn beta_fn() {}\n",
            "mod inline_mod { pub struct InnerStruct; }\n",
            "struct UnitA; pub const LIMIT_X: i32 = 1;\n",
            "pub fn make_iter(buf: &[u8; 4]) -> impl Iterator<Item = u8> { let _ = (buf, const { 1 + 1 }); std::iter::empty() }\n",
        ),
    )
    .unwrap();

    let tool = SymbolSearch::with_safety_config(permissive_safety_config());

    for (query, sym_type, expected_line) in [
        ("Foo", "impl", 1u64),
        ("bar", "function", 1u64),
        ("TargetType", "impl", 2u64),
        ("trait_method", "function", 2u64),
        ("alpha_fn", "function", 3u64),
        ("beta_fn", "function", 3u64),
        ("inline_mod", "mod", 4u64),
        ("InnerStruct", "struct", 4u64),
        ("UnitA", "struct", 5u64),
        ("LIMIT_X", "const", 5u64),
        ("make_iter", "function", 6u64),
    ] {
        let res = tool
            .execute(json!({"name": query, "symbol_type": sym_type, "path": dir.path()}))
            .await
            .unwrap();
        assert_eq!(res["count"], 1, "expected {query} ({sym_type}): {res}");
        assert_eq!(res["symbols"][0]["name"], query, "{res}");
        assert_eq!(res["symbols"][0]["symbol_type"], sym_type, "{res}");
        assert_eq!(res["symbols"][0]["line"], expected_line, "{res}");
        assert_eq!(res["partial_files"], 0, "{res}");
        assert_eq!(res["incomplete_corpus"], false, "{res}");
        assert_eq!(res["truncated"], false, "{res}");
    }

    // Trailing incomplete declaration after `{` on the same line must set
    // `partial_files == 1`, `incomplete_corpus == true`, and `truncated == true`.
    let partial_dir = tempfile::tempdir().unwrap();
    std::fs::write(
        partial_dir.path().join("trailing_split.rs"),
        "impl Foo { pub fn\ntrailing_split_fn(&self) {}\n}\n",
    )
    .unwrap();

    let foo_res = tool
        .execute(json!({"name": "Foo", "symbol_type": "impl", "path": partial_dir.path()}))
        .await
        .unwrap();
    assert_eq!(foo_res["count"], 1, "{foo_res}");
    assert_eq!(foo_res["partial_files"], 1, "{foo_res}");
    assert_eq!(foo_res["incomplete_corpus"], true, "{foo_res}");
    assert_eq!(foo_res["truncated"], true, "{foo_res}");

    let miss_res = tool
        .execute(json!({"name": "trailing_split_fn", "symbol_type": "function", "path": partial_dir.path()}))
        .await
        .unwrap();
    assert_eq!(miss_res["count"], 0, "{miss_res}");
    assert_eq!(miss_res["partial_files"], 1, "{miss_res}");
    assert_eq!(miss_res["incomplete_corpus"], true, "{miss_res}");
    assert_eq!(miss_res["truncated"], true, "{miss_res}");
}

#[tokio::test]
async fn test_symbol_search_handles_unsafe_union_closure_in_parens_lifetime_static_and_missing_semicolon(
) {
    let clean_dir = tempfile::tempdir().unwrap();
    std::fs::write(
        clean_dir.path().join("clean_clauses.rs"),
        concat!(
            "pub unsafe union UnsafeRaw { pub bits: u64 }\n",
            "pub fn uses_static_and_closure<T: 'static>(v: usize, arr: &[u8; 4]) { let _ = (arr, std::iter::once(v).map(|x| { let y = x + 1; y })); } pub fn trailing_after_closure() {}\n",
        ),
    )
    .unwrap();

    let tool = SymbolSearch::with_safety_config(permissive_safety_config());

    for (query, sym_type) in [
        ("UnsafeRaw", "union"),
        ("uses_static_and_closure", "function"),
        ("trailing_after_closure", "function"),
    ] {
        let res = tool
            .execute(json!({"name": query, "symbol_type": sym_type, "path": clean_dir.path()}))
            .await
            .unwrap();
        assert_eq!(res["count"], 1, "expected {query}: {res}");
        assert_eq!(res["partial_files"], 0, "{res}");
        assert_eq!(res["incomplete_corpus"], false, "{res}");
        assert_eq!(res["truncated"], false, "{res}");
    }

    let missing_semi_dir = tempfile::tempdir().unwrap();
    std::fs::write(
        missing_semi_dir.path().join("missing_semi.rs"),
        "pub type AliasA = u32 pub fn hidden_after_missing_semi() {}\n",
    )
    .unwrap();
    let alias_res = tool
        .execute(json!({"name": "AliasA", "symbol_type": "type", "path": missing_semi_dir.path()}))
        .await
        .unwrap();
    assert_eq!(alias_res["count"], 1, "{alias_res}");
    assert_eq!(alias_res["partial_files"], 1, "{alias_res}");
    assert_eq!(alias_res["incomplete_corpus"], true, "{alias_res}");
    assert_eq!(alias_res["truncated"], true, "{alias_res}");
}
