use super::*;

#[test]
fn extracts_token_at_cursor() {
    let source = "pub fn build_widget(widget: Widget) {}\n";
    assert_eq!(
        extract_token_at(source, 0, 8).as_deref(),
        Some("build_widget")
    );
    assert_eq!(extract_token_at(source, 0, 26).as_deref(), Some("widget"));
}

// Windows: `Url::to_file_path` parses `file:///tmp/example` as a UNC-style
// path (`\tmp\example`), not the bare absolute `/tmp/example` we assert on.
// There is no equivalent Windows literal to substitute for `/tmp` in this
// assertion, so we keep the gate scoped to non-Windows.
#[cfg(not(target_os = "windows"))]
#[test]
fn resolves_root_from_initialize_params() {
    let params = serde_json::json!({
        "workspaceFolders": [
            { "uri": "file:///tmp/example" }
        ]
    });
    assert_eq!(
        extract_root(Some(&params)),
        Some(PathBuf::from("/tmp/example"))
    );
}

#[test]
fn maps_symbol_kinds_to_lsp_numbers() {
    assert_eq!(symbol_kind_number(&SymbolKind::Function), 12);
    assert_eq!(symbol_kind_number(&SymbolKind::Struct), 23);
    assert_eq!(symbol_kind_number(&SymbolKind::Trait), 11);
}

#[test]
fn symbol_range_uses_utf16_code_units_not_utf8_byte_len() {
    // 'é' is 2 UTF-8 bytes (`0xC3 0xA9`) and 1 UTF-16 code unit;
    // "café" is 5 UTF-8 bytes and 4 UTF-16 code units.
    let sym = Symbol {
        name: "café".to_string(),
        kind: SymbolKind::Function,
        file: PathBuf::from("src/lib.rs"),
        line: 3,
        column: 5,
        signature: "pub fn café()".to_string(),
        doc: None,
        visibility: crate::cognitive::intelligence::Visibility::Pub,
        parent: None,
    };
    let range = symbol_range(&sym);
    assert_eq!(range["start"]["line"], 2);
    assert_eq!(range["start"]["character"], 4);
    assert_eq!(range["end"]["character"], 8);
}

#[test]
fn definition_and_hover_require_same_file_or_unique_global_symbol() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("src")).unwrap();
    let a = root.join("src/a.rs");
    let b = root.join("src/b.rs");
    let caller = root.join("src/caller.rs");
    std::fs::write(&a, "pub fn shared_name() {}\npub fn unique_target() {}\n").unwrap();
    std::fs::write(&b, "pub fn shared_name() {}\n").unwrap();
    std::fs::write(
        &caller,
        "pub fn run() {\n    shared_name();\n    unique_target();\n}\n",
    )
    .unwrap();

    let mut server = SelfwareLspServer::with_root_and_safety_config(
        root.to_path_buf(),
        crate::config::SafetyConfig::default(),
    );
    let root_uri = Url::from_file_path(root).unwrap().to_string();
    server
        .initialize(Some(&serde_json::json!({ "rootUri": root_uri })))
        .unwrap();

    let caller_uri = Url::from_file_path(&caller).unwrap().to_string();

    // Ambiguous cross-file symbol `shared_name` (defined in both a.rs and b.rs,
    // not in caller.rs) returns all trusted candidate locations for `definition`
    // and a structured ambiguous/incomplete error for `hover` rather than `null`.
    let ambig_params = serde_json::json!({
        "textDocument": { "uri": caller_uri },
        "position": { "line": 1, "character": 6 }
    });
    let ambig_def = server.definition(Some(&ambig_params)).unwrap();
    let ambig_locs = ambig_def
        .as_array()
        .expect("ambiguous definition must return Location array");
    assert_eq!(ambig_locs.len(), 2, "{ambig_def}");
    assert!(
        ambig_locs
            .iter()
            .any(|loc| loc["uri"].as_str().is_some_and(|u| u.ends_with("src/a.rs"))),
        "{ambig_def}"
    );
    assert!(
        ambig_locs
            .iter()
            .any(|loc| loc["uri"].as_str().is_some_and(|u| u.ends_with("src/b.rs"))),
        "{ambig_def}"
    );
    let ambig_hov_err = server
        .hover(Some(&ambig_params))
        .expect_err("ambiguous hover must return structured error rather than null");
    assert!(
        ambig_hov_err.message.contains("ambiguous definitions"),
        "{ambig_hov_err:?}"
    );
    assert_eq!(ambig_hov_err.data.as_ref().unwrap()["truncated"], true);
    assert_eq!(ambig_hov_err.data.as_ref().unwrap()["ambiguous"], true);
    assert_eq!(ambig_hov_err.data.as_ref().unwrap()["file_count"], 2);

    // Unique global symbol `unique_target` resolves cleanly to `src/a.rs`.
    let unique_params = serde_json::json!({
        "textDocument": { "uri": caller_uri },
        "position": { "line": 2, "character": 6 }
    });
    let def = server.definition(Some(&unique_params)).unwrap();
    assert!(
        def["uri"].as_str().is_some_and(|u| u.ends_with("src/a.rs")),
        "{def}"
    );
    let hov = server.hover(Some(&unique_params)).unwrap();
    assert!(
        hov["contents"]["value"]
            .as_str()
            .is_some_and(|v| v.contains("unique_target")),
        "{hov}"
    );

    // Same-file definition wins even when another file defines the same name.
    let a_uri = Url::from_file_path(&a).unwrap().to_string();
    let same_file_params = serde_json::json!({
        "textDocument": { "uri": a_uri },
        "position": { "line": 0, "character": 8 }
    });
    let same_def = server.definition(Some(&same_file_params)).unwrap();
    assert!(
        same_def["uri"]
            .as_str()
            .is_some_and(|u| u.ends_with("src/a.rs")),
        "{same_def}"
    );
}

#[test]
fn initialize_rejects_out_of_workspace_and_private_roots_without_mutating_allowed_paths() {
    let ws = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let ws_canon = ws.path().canonicalize().unwrap();
    let private_dir = ws.path().join(".claude");
    let allowed_sub = ws.path().join("crates/sub");
    std::fs::create_dir_all(&private_dir).unwrap();
    std::fs::create_dir_all(&allowed_sub).unwrap();

    let mut server = SelfwareLspServer::with_root_and_safety_config(
        ws.path().to_path_buf(),
        crate::config::SafetyConfig::default(),
    );
    let original_allowed = server.safety_config.allowed_paths.clone();
    let original_root = server.root.clone();

    let outside_uri = Url::from_file_path(outside.path()).unwrap().to_string();
    let private_uri = Url::from_file_path(&private_dir).unwrap().to_string();
    for bad_uri in [
        "file:///Users/ivo",
        outside_uri.as_str(),
        private_uri.as_str(),
        "file://evil.host/tmp/workspace",
    ] {
        let err = server
            .initialize(Some(&serde_json::json!({ "rootUri": bad_uri })))
            .expect_err(&format!("initialize must reject {bad_uri}"));
        assert_eq!(err.code, -32602, "unexpected error for {bad_uri}: {err:?}");
        assert_eq!(
            server.safety_config.allowed_paths, original_allowed,
            "initialize must never mutate allowed_paths for {bad_uri}"
        );
        assert_eq!(
            server.root, original_root,
            "initialize must not hijack self.root for {bad_uri}"
        );
    }

    // An allowed subdirectory inside the initial server root succeeds without
    // mutating `allowed_paths`, and scopes `self.root` to that subdirectory.
    let sub_uri = Url::from_file_path(&allowed_sub).unwrap().to_string();
    server
        .initialize(Some(&serde_json::json!({ "rootUri": sub_uri })))
        .expect("in-workspace subdirectory initialize should succeed");
    assert_eq!(server.safety_config.allowed_paths, original_allowed);
    assert_eq!(server.root, allowed_sub.canonicalize().unwrap());
    assert!(server.root.starts_with(&ws_canon));
}

#[test]
fn workspace_symbols_definition_and_hover_enforce_relative_denied_paths_and_hard_links() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("src")).unwrap();

    let public_rs = root.join("src/public.rs");
    let secret_rs = root.join("src/secret.rs");
    let caller_rs = root.join("src/caller.rs");
    std::fs::write(&public_rs, "pub fn public_sym() {}\n").unwrap();
    std::fs::write(&secret_rs, "pub fn secret_sym() {}\n").unwrap();
    std::fs::write(
        &caller_rs,
        "pub fn run() {\n    secret_sym();\n    private_sym();\n    public_sym();\n}\n",
    )
    .unwrap();

    let mut safety = crate::config::SafetyConfig::default();
    safety.denied_paths.push("src/secret.rs".to_string());
    let server_clean =
        SelfwareLspServer::with_root_and_safety_config(root.to_path_buf(), safety.clone());

    // Relative denied_paths pattern blocks `src/secret.rs`.
    let secret_uri = Url::from_file_path(&secret_rs).unwrap().to_string();
    assert!(
        server_clean.resolve_validated_uri(&secret_uri).is_err(),
        "relative denied_paths must block src/secret.rs"
    );

    // On a genuinely complete workspace (no pruned child private-discovery dirs),
    // `definition` and `hover` must refuse symbols living in denied files AND
    // return a trust-filtered incomplete error rather than a false `Value::Null`.
    let caller_uri = Url::from_file_path(&caller_rs).unwrap().to_string();
    let secret_call_params = serde_json::json!({
        "textDocument": { "uri": caller_uri },
        "position": { "line": 1, "character": 6 }
    });
    let secret_def_err = server_clean
        .definition(Some(&secret_call_params))
        .expect_err("trust-filtered definition must return incomplete error rather than null");
    assert!(
        secret_def_err.message.contains("trust-filtered"),
        "{secret_def_err:?}"
    );
    assert_eq!(secret_def_err.data.as_ref().unwrap()["truncated"], true);
    assert_eq!(secret_def_err.data.as_ref().unwrap()["filtered_out"], 1);
    assert_eq!(secret_def_err.data.as_ref().unwrap()["raw_matches"], 1);
    let secret_hov_err = server_clean
        .hover(Some(&secret_call_params))
        .expect_err("trust-filtered hover must return incomplete error rather than null");
    assert!(
        secret_hov_err.message.contains("trust-filtered"),
        "{secret_hov_err:?}"
    );
    assert_eq!(secret_hov_err.data.as_ref().unwrap()["truncated"], true);
    assert_eq!(secret_hov_err.data.as_ref().unwrap()["filtered_out"], 1);
    assert_eq!(secret_hov_err.data.as_ref().unwrap()["raw_matches"], 1);

    // Once a child private-discovery directory (`.claude/private.rs`) exists and is pruned,
    // the workspace symbol index is marked incomplete (Slice 5 Issue 5) so misses report
    // incomplete-index errors rather than false confirmed `Value::Null` absence.
    std::fs::create_dir_all(root.join(".claude")).unwrap();
    let private_rs = root.join(".claude/private.rs");
    std::fs::write(&private_rs, "pub fn private_sym() {}\n").unwrap();
    let server_with_private =
        SelfwareLspServer::with_root_and_safety_config(root.to_path_buf(), safety.clone());
    let private_call_params = serde_json::json!({
        "textDocument": { "uri": caller_uri },
        "position": { "line": 2, "character": 6 }
    });
    assert!(
        server_with_private
            .definition(Some(&private_call_params))
            .is_err(),
        "pruned .claude child dir must mark workspace index incomplete on definition miss"
    );
    assert!(
        server_with_private
            .hover(Some(&private_call_params))
            .is_err(),
        "pruned .claude child dir must mark workspace index incomplete on hover miss"
    );

    #[cfg(unix)]
    let (_outside, linked_rs) = {
        let outside = tempfile::tempdir().unwrap();
        let outside_rs = outside.path().join("outside_secret.rs");
        std::fs::write(&outside_rs, "pub fn linked_sym() {}\n").unwrap();
        let linked = root.join("src/linked.rs");
        std::fs::hard_link(&outside_rs, &linked).unwrap();
        (outside, linked)
    };

    let server = SelfwareLspServer::with_root_and_safety_config(root.to_path_buf(), safety);

    // `workspace/symbol` must filter out symbols from denied, private, and hard-linked files.
    let ws_syms = server
        .workspace_symbols(Some(&serde_json::json!({ "query": "sym" })))
        .unwrap();
    let arr = ws_syms.as_array().unwrap();
    let names: Vec<&str> = arr
        .iter()
        .filter_map(|v| v.get("name").and_then(Value::as_str))
        .collect();
    assert!(names.contains(&"public_sym"), "{names:?}");
    assert!(!names.contains(&"secret_sym"), "{names:?}");
    assert!(!names.contains(&"private_sym"), "{names:?}");
    #[cfg(unix)]
    assert!(!names.contains(&"linked_sym"), "{names:?}");

    // `definition` and `hover` must refuse hard-linked source files (`nlink > 1`)
    // and report incomplete-index misses rather than confirmed `Value::Null` absence.
    #[cfg(unix)]
    {
        assert!(server.definition(Some(&secret_call_params)).is_err());
        assert!(server.hover(Some(&secret_call_params)).is_err());
        let linked_uri = Url::from_file_path(&linked_rs).unwrap().to_string();
        let linked_params = serde_json::json!({
            "textDocument": { "uri": linked_uri },
            "position": { "line": 0, "character": 8 }
        });
        assert!(
            server.definition(Some(&linked_params)).is_err(),
            "definition must refuse hard-linked file"
        );
        assert!(
            server.hover(Some(&linked_params)).is_err(),
            "hover must refuse hard-linked file"
        );
    }
}

#[test]
fn workspace_symbols_propagates_incomplete_index_even_when_matches_are_empty() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(
        root.join("src/partial.rs"),
        "pub unsafe trait SafeOps {}\nimpl<T: AsRef<str>> SafeOps for () {}\npub fn\nunparsed_decl() {}\n",
    )
    .unwrap();

    let server = SelfwareLspServer::with_root_and_safety_config(
        root.to_path_buf(),
        crate::config::SafetyConfig::default(),
    );

    let hit = server
        .workspace_symbols(Some(&serde_json::json!({ "query": "SafeOps" })))
        .expect("workspace_symbols hit");
    let hit_arr = hit.as_array().expect("non-empty array");
    assert!(!hit_arr.is_empty());
    assert_eq!(hit_arr[0]["data"]["truncated"], true, "{hit}");
    assert_eq!(hit_arr[0]["data"]["incomplete_index"], true, "{hit}");

    let empty = server
        .workspace_symbols(Some(&serde_json::json!({ "query": "no_such_symbol" })))
        .expect("workspace_symbols empty");
    assert_eq!(empty["truncated"], true, "{empty}");
    assert_eq!(empty["incomplete_index"], true, "{empty}");
}

#[cfg(unix)]
#[test]
fn lsp_symlink_miss_and_unrepresentable_uri_return_incomplete_index_error_never_empty_uri() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(
        root.join("src/main.rs"),
        "fn main() {\n    symlink_only_fn();\n}\n",
    )
    .unwrap();

    let outside = tempfile::tempdir().unwrap();
    let outside_rs = outside.path().join("sym_def.rs");
    std::fs::write(&outside_rs, "pub fn symlink_only_fn() {}\n").unwrap();
    std::os::unix::fs::symlink(&outside_rs, root.join("src/sym_def.rs")).unwrap();

    let server = SelfwareLspServer::with_root_and_safety_config(
        root.to_path_buf(),
        crate::config::SafetyConfig::default(),
    );
    let main_uri = Url::from_file_path(root.join("src/main.rs").canonicalize().unwrap())
        .unwrap()
        .to_string();
    let call_params = serde_json::json!({
        "textDocument": { "uri": main_uri },
        "position": { "line": 1, "character": 6 }
    });

    assert!(
        server.definition(Some(&call_params)).is_err(),
        "definition miss on workspace with skipped symlink must return incomplete-index error, not Null"
    );
    assert!(
        server.hover(Some(&call_params)).is_err(),
        "hover miss on workspace with skipped symlink must return incomplete-index error, not Null"
    );

    // Non-UTF-8 and relative paths must never serialize to `"uri": ""`.
    let bad_path = PathBuf::from(OsStr::from_bytes(b"/tmp/lsp_bad_\xff.rs"));
    assert!(path_to_uri(&bad_path).is_none());
    let bad_sym = crate::cognitive::intelligence::Symbol::new(
        "bad_fn".to_string(),
        crate::cognitive::intelligence::SymbolKind::Function,
        bad_path,
        1,
    );
    assert!(location_value(&bad_sym).is_none());
    assert!(workspace_symbol_value(&bad_sym).is_none());

    let rel_sym = crate::cognitive::intelligence::Symbol::new(
        "rel_fn".to_string(),
        crate::cognitive::intelligence::SymbolKind::Function,
        PathBuf::from("relative_only.rs"),
        1,
    );
    assert!(location_value(&rel_sym).is_none());
}

#[test]
fn workspace_symbols_marks_non_rust_and_polyglot_workspaces_incomplete_while_pure_rust_stays_clean()
{
    // 1. Pure-Rust workspace with Cargo.toml and README.md stays complete (truncated=false).
    let pure_dir = tempfile::tempdir().unwrap();
    let pure_root = pure_dir.path();
    std::fs::create_dir_all(pure_root.join("src")).unwrap();
    std::fs::write(
        pure_root.join("Cargo.toml"),
        "[package]\nname = \"pure-lsp\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    std::fs::write(pure_root.join("README.md"), "# Pure Rust\n").unwrap();
    std::fs::write(pure_root.join("src/lib.rs"), "pub fn pure_rust_sym() {}\n").unwrap();

    let pure_server = SelfwareLspServer::with_root_and_safety_config(
        pure_root.to_path_buf(),
        crate::config::SafetyConfig::default(),
    );
    let pure_hit = pure_server
        .workspace_symbols(Some(&serde_json::json!({ "query": "pure_rust_sym" })))
        .expect("pure rust hit");
    let pure_arr = pure_hit.as_array().expect("pure rust array");
    assert_eq!(pure_arr.len(), 1);
    assert!(
        pure_arr[0].get("data").is_none(),
        "complete pure-Rust workspace must not mark truncated: {pure_hit}"
    );
    let pure_miss = pure_server
        .workspace_symbols(Some(
            &serde_json::json!({ "query": "zzzz_nonexistent_9999" }),
        ))
        .expect("pure rust miss");
    assert_eq!(pure_miss, serde_json::json!([]), "{pure_miss}");

    // 2. Python/TypeScript-only workspace returns structured truncated/incomplete envelope, never `[]`.
    let non_rust_dir = tempfile::tempdir().unwrap();
    let non_rust_root = non_rust_dir.path();
    std::fs::write(non_rust_root.join("service.py"), "def serve():\n    pass\n").unwrap();
    std::fs::write(
        non_rust_root.join("client.ts"),
        "export function connect(): void {}\n",
    )
    .unwrap();

    let non_rust_server = SelfwareLspServer::with_root_and_safety_config(
        non_rust_root.to_path_buf(),
        crate::config::SafetyConfig::default(),
    );
    let non_rust_ws = non_rust_server
        .workspace_symbols(Some(&serde_json::json!({ "query": "serve" })))
        .expect("non-rust workspace_symbols");
    assert!(
        non_rust_ws.is_object(),
        "non-Rust workspace must return structured envelope instead of bare []: {non_rust_ws}"
    );
    assert_eq!(non_rust_ws["truncated"], true, "{non_rust_ws}");
    assert_eq!(non_rust_ws["incomplete_index"], true, "{non_rust_ws}");
    assert_eq!(non_rust_ws["unsupported_symbol_files"], 2, "{non_rust_ws}");
    assert_eq!(non_rust_ws["items"], serde_json::json!([]), "{non_rust_ws}");
    assert_eq!(
        non_rust_ws["symbols"],
        serde_json::json!([]),
        "{non_rust_ws}"
    );

    // 3. Polyglot Rust + Python workspace propagates truncated + incomplete_index on hits and misses.
    let poly_dir = tempfile::tempdir().unwrap();
    let poly_root = poly_dir.path();
    std::fs::create_dir_all(poly_root.join("src")).unwrap();
    std::fs::write(
        poly_root.join("Cargo.toml"),
        "[package]\nname = \"poly-lsp\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    std::fs::write(poly_root.join("src/lib.rs"), "pub fn poly_rust_sym() {}\n").unwrap();
    std::fs::write(poly_root.join("worker.py"), "def py_worker():\n    pass\n").unwrap();

    let poly_server = SelfwareLspServer::with_root_and_safety_config(
        poly_root.to_path_buf(),
        crate::config::SafetyConfig::default(),
    );
    let poly_hit = poly_server
        .workspace_symbols(Some(&serde_json::json!({ "query": "poly_rust_sym" })))
        .expect("polyglot hit");
    let poly_arr = poly_hit.as_array().expect("polyglot hit array");
    assert_eq!(poly_arr.len(), 1);
    assert_eq!(poly_arr[0]["data"]["truncated"], true, "{poly_hit}");
    assert_eq!(poly_arr[0]["data"]["incomplete_index"], true, "{poly_hit}");
    assert_eq!(
        poly_arr[0]["data"]["unsupported_symbol_files"], 1,
        "{poly_hit}"
    );

    let poly_miss = poly_server
        .workspace_symbols(Some(&serde_json::json!({ "query": "py_worker" })))
        .expect("polyglot miss");
    assert!(poly_miss.is_object(), "{poly_miss}");
    assert_eq!(poly_miss["truncated"], true, "{poly_miss}");
    assert_eq!(poly_miss["incomplete_index"], true, "{poly_miss}");
    assert_eq!(poly_miss["unsupported_symbol_files"], 1, "{poly_miss}");
}

#[test]
fn definition_and_hover_check_completeness_on_no_token_and_attach_incomplete_index_on_hits() {
    // 1. Clean complete workspace: blank-line no-token returns Null; hit omits incomplete_index.
    let clean_dir = tempfile::tempdir().unwrap();
    let clean_root = clean_dir.path();
    std::fs::create_dir_all(clean_root.join(".git")).unwrap();
    std::fs::write(clean_root.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::write(clean_root.join(".gitignore"), "/target\n").unwrap();
    std::fs::create_dir_all(clean_root.join("src")).unwrap();
    let clean_rs = clean_root.join("src/lib.rs");
    std::fs::write(
        &clean_rs,
        "pub fn clean_target() {}\n\npub fn caller() {\n    clean_target();\n}\n",
    )
    .unwrap();

    let clean_server = SelfwareLspServer::with_root_and_safety_config(
        clean_root.to_path_buf(),
        crate::config::SafetyConfig::default(),
    );
    let clean_uri = Url::from_file_path(&clean_rs).unwrap().to_string();
    let no_token_clean = serde_json::json!({
        "textDocument": { "uri": clean_uri },
        "position": { "line": 1, "character": 0 }
    });
    assert_eq!(
        clean_server.definition(Some(&no_token_clean)).unwrap(),
        Value::Null
    );
    assert_eq!(
        clean_server.hover(Some(&no_token_clean)).unwrap(),
        Value::Null
    );

    let hit_clean = serde_json::json!({
        "textDocument": { "uri": clean_uri },
        "position": { "line": 3, "character": 6 }
    });
    let clean_def = clean_server.definition(Some(&hit_clean)).unwrap();
    assert!(clean_def.get("incomplete_index").is_none(), "{clean_def}");
    assert!(clean_def.get("truncated").is_none(), "{clean_def}");
    let clean_hov = clean_server.hover(Some(&hit_clean)).unwrap();
    assert!(clean_hov.get("incomplete_index").is_none(), "{clean_hov}");
    assert!(clean_hov.get("truncated").is_none(), "{clean_hov}");

    // 2. Workspace with unlisted nested `.git` gitfile (`gitfile_sub/.git`):
    //    - nested symbol is not indexed
    //    - no-token lookup returns incomplete-index error (not Null)
    //    - definition and hover hits attach `incomplete_index: true` and `truncated: true`
    let gitfile_dir = tempfile::tempdir().unwrap();
    let gitfile_root = gitfile_dir.path();
    std::fs::create_dir_all(gitfile_root.join("src")).unwrap();
    let main_rs = gitfile_root.join("src/lib.rs");
    std::fs::write(
        &main_rs,
        "pub fn root_target() {}\n\npub fn caller() {\n    root_target();\n    nested_only_sym();\n}\n",
    )
    .unwrap();
    std::fs::create_dir_all(gitfile_root.join("gitfile_sub")).unwrap();
    std::fs::write(
        gitfile_root.join("gitfile_sub/.git"),
        "gitdir: ../.git/modules/gitfile_sub\n",
    )
    .unwrap();
    std::fs::write(
        gitfile_root.join("gitfile_sub/sub.rs"),
        "pub fn nested_only_sym() {}\n",
    )
    .unwrap();

    let gitfile_server = SelfwareLspServer::with_root_and_safety_config(
        gitfile_root.to_path_buf(),
        crate::config::SafetyConfig::default(),
    );
    let main_uri = Url::from_file_path(&main_rs).unwrap().to_string();

    let no_token_inc = serde_json::json!({
        "textDocument": { "uri": main_uri },
        "position": { "line": 1, "character": 0 }
    });
    let def_no_tok_err = gitfile_server
        .definition(Some(&no_token_inc))
        .expect_err("no-token definition on incomplete index must return structured error");
    assert_eq!(def_no_tok_err.data.as_ref().unwrap()["truncated"], true);
    assert_eq!(
        def_no_tok_err.data.as_ref().unwrap()["incomplete_index"],
        true
    );

    let hov_no_tok_err = gitfile_server
        .hover(Some(&no_token_inc))
        .expect_err("no-token hover on incomplete index must return structured error");
    assert_eq!(hov_no_tok_err.data.as_ref().unwrap()["truncated"], true);
    assert_eq!(
        hov_no_tok_err.data.as_ref().unwrap()["incomplete_index"],
        true
    );

    let nested_miss = serde_json::json!({
        "textDocument": { "uri": main_uri },
        "position": { "line": 4, "character": 6 }
    });
    assert!(gitfile_server.definition(Some(&nested_miss)).is_err());
    assert!(gitfile_server.hover(Some(&nested_miss)).is_err());

    let hit_inc = serde_json::json!({
        "textDocument": { "uri": main_uri },
        "position": { "line": 3, "character": 6 }
    });
    let inc_def = gitfile_server.definition(Some(&hit_inc)).unwrap();
    assert_eq!(inc_def["incomplete_index"], true, "{inc_def}");
    assert_eq!(inc_def["truncated"], true, "{inc_def}");
    assert_eq!(inc_def["data"]["incomplete_index"], true, "{inc_def}");

    let inc_hov = gitfile_server.hover(Some(&hit_inc)).unwrap();
    assert_eq!(inc_hov["incomplete_index"], true, "{inc_hov}");
    assert_eq!(inc_hov["truncated"], true, "{inc_hov}");
    assert_eq!(inc_hov["data"]["incomplete_index"], true, "{inc_hov}");
}

#[test]
fn definition_and_hover_surface_trust_filtered_and_ambiguous_candidates_while_true_miss_returns_null(
) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("src")).unwrap();

    let first_rs = root.join("src/first.rs");
    let second_rs = root.join("src/second.rs");
    let secret_rs = root.join("src/secret.rs");
    let caller_rs = root.join("src/caller.rs");

    std::fs::write(
        &first_rs,
        "pub fn ambig_two_files() {}\npub fn mixed_trust_sym() {}\n",
    )
    .unwrap();
    std::fs::write(&second_rs, "pub fn ambig_two_files() {}\n").unwrap();
    std::fs::write(
        &secret_rs,
        "pub fn secret_only_sym() {}\npub fn mixed_trust_sym() {}\n",
    )
    .unwrap();
    std::fs::write(
        &caller_rs,
        "pub fn entry() {\n    secret_only_sym();\n    mixed_trust_sym();\n    ambig_two_files();\n    truly_absent_fn();\n}\n",
    )
    .unwrap();

    let mut safety = crate::config::SafetyConfig::default();
    safety.denied_paths.push("src/secret.rs".to_string());
    let server = SelfwareLspServer::with_root_and_safety_config(root.to_path_buf(), safety);
    let caller_uri = Url::from_file_path(&caller_rs).unwrap().to_string();

    // 1. All matches rejected by `is_trusted_symbol_file` (`src/secret.rs`):
    //    must return trust-filtered JSON-RPC error, never `Ok(Value::Null)`.
    let secret_params = serde_json::json!({
        "textDocument": { "uri": caller_uri },
        "position": { "line": 1, "character": 6 }
    });
    let secret_def_err = server
        .definition(Some(&secret_params))
        .expect_err("all-untrusted definition must error, not return null");
    assert!(secret_def_err.message.contains("trust-filtered"));
    assert_eq!(secret_def_err.data.as_ref().unwrap()["truncated"], true);
    assert_eq!(
        secret_def_err.data.as_ref().unwrap()["trust_filtered"],
        true
    );
    assert_eq!(secret_def_err.data.as_ref().unwrap()["raw_matches"], 1);
    assert_eq!(secret_def_err.data.as_ref().unwrap()["filtered_out"], 1);

    let secret_hov_err = server
        .hover(Some(&secret_params))
        .expect_err("all-untrusted hover must error, not return null");
    assert!(secret_hov_err.message.contains("trust-filtered"));
    assert_eq!(secret_hov_err.data.as_ref().unwrap()["truncated"], true);
    assert_eq!(secret_hov_err.data.as_ref().unwrap()["filtered_out"], 1);

    // 2. Mixed trusted (`src/first.rs`) + untrusted (`src/secret.rs`) candidates:
    //    must return trust-filtered JSON-RPC error, NEVER a silent single unmarked hit!
    let mixed_params = serde_json::json!({
        "textDocument": { "uri": caller_uri },
        "position": { "line": 2, "character": 6 }
    });
    let mixed_def_err = server
        .definition(Some(&mixed_params))
        .expect_err("partially trust-filtered definition must not return silent single hit");
    assert!(mixed_def_err.message.contains("trust-filtered"));
    assert_eq!(mixed_def_err.data.as_ref().unwrap()["truncated"], true);
    assert_eq!(mixed_def_err.data.as_ref().unwrap()["raw_matches"], 2);
    assert_eq!(mixed_def_err.data.as_ref().unwrap()["filtered_out"], 1);

    let mixed_hov_err = server
        .hover(Some(&mixed_params))
        .expect_err("partially trust-filtered hover must not return silent single hit");
    assert!(mixed_hov_err.message.contains("trust-filtered"));
    assert_eq!(mixed_hov_err.data.as_ref().unwrap()["raw_matches"], 2);
    assert_eq!(mixed_hov_err.data.as_ref().unwrap()["filtered_out"], 1);

    // 3. Ambiguous 2-file trusted symbol (`src/first.rs` and `src/second.rs`):
    //    `definition` returns JSON array of both trusted Location objects;
    //    `hover` returns structured ambiguous error naming 2 files.
    let ambig_params = serde_json::json!({
        "textDocument": { "uri": caller_uri },
        "position": { "line": 3, "character": 6 }
    });
    let ambig_def = server.definition(Some(&ambig_params)).unwrap();
    let locs = ambig_def
        .as_array()
        .expect("ambiguous trusted definition must return array of Locations");
    assert_eq!(locs.len(), 2, "{ambig_def}");
    assert!(locs[0]["uri"]
        .as_str()
        .is_some_and(|u| u.ends_with("src/first.rs")));
    assert!(locs[1]["uri"]
        .as_str()
        .is_some_and(|u| u.ends_with("src/second.rs")));

    let ambig_hov_err = server
        .hover(Some(&ambig_params))
        .expect_err("ambiguous trusted hover must return structured error, not null");
    assert!(
        ambig_hov_err.message.contains("2 files"),
        "{ambig_hov_err:?}"
    );
    assert_eq!(ambig_hov_err.data.as_ref().unwrap()["truncated"], true);
    assert_eq!(ambig_hov_err.data.as_ref().unwrap()["ambiguous"], true);
    assert_eq!(ambig_hov_err.data.as_ref().unwrap()["candidate_count"], 2);
    assert_eq!(ambig_hov_err.data.as_ref().unwrap()["file_count"], 2);

    // 4. Genuine miss (`raw_matches == 0` on complete index) still returns `Ok(Value::Null)`.
    let miss_params = serde_json::json!({
        "textDocument": { "uri": caller_uri },
        "position": { "line": 4, "character": 6 }
    });
    assert_eq!(server.definition(Some(&miss_params)).unwrap(), Value::Null);
    assert_eq!(server.hover(Some(&miss_params)).unwrap(), Value::Null);
}
