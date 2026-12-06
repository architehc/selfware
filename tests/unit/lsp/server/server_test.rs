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
    // not in caller.rs) must return null rather than jumping to an arbitrary file.
    let ambig_params = serde_json::json!({
        "textDocument": { "uri": caller_uri },
        "position": { "line": 1, "character": 6 }
    });
    assert_eq!(server.definition(Some(&ambig_params)).unwrap(), Value::Null);
    assert_eq!(server.hover(Some(&ambig_params)).unwrap(), Value::Null);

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
    std::fs::create_dir_all(root.join(".claude")).unwrap();

    let public_rs = root.join("src/public.rs");
    let secret_rs = root.join("src/secret.rs");
    let private_rs = root.join(".claude/private.rs");
    let caller_rs = root.join("src/caller.rs");
    std::fs::write(&public_rs, "pub fn public_sym() {}\n").unwrap();
    std::fs::write(&secret_rs, "pub fn secret_sym() {}\n").unwrap();
    std::fs::write(&private_rs, "pub fn private_sym() {}\n").unwrap();
    std::fs::write(
        &caller_rs,
        "pub fn run() {\n    secret_sym();\n    private_sym();\n    public_sym();\n}\n",
    )
    .unwrap();

    #[cfg(unix)]
    let (_outside, linked_rs) = {
        let outside = tempfile::tempdir().unwrap();
        let outside_rs = outside.path().join("outside_secret.rs");
        std::fs::write(&outside_rs, "pub fn linked_sym() {}\n").unwrap();
        let linked = root.join("src/linked.rs");
        std::fs::hard_link(&outside_rs, &linked).unwrap();
        (outside, linked)
    };

    let mut safety = crate::config::SafetyConfig::default();
    safety.denied_paths.push("src/secret.rs".to_string());
    let server = SelfwareLspServer::with_root_and_safety_config(root.to_path_buf(), safety);

    // Relative denied_paths pattern blocks `src/secret.rs`.
    let secret_uri = Url::from_file_path(&secret_rs).unwrap().to_string();
    assert!(
        server.resolve_validated_uri(&secret_uri).is_err(),
        "relative denied_paths must block src/secret.rs"
    );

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

    // `definition` and `hover` must not resolve unique symbols living in denied/private files.
    let caller_uri = Url::from_file_path(&caller_rs).unwrap().to_string();
    let secret_call_params = serde_json::json!({
        "textDocument": { "uri": caller_uri },
        "position": { "line": 1, "character": 6 }
    });
    assert_eq!(
        server.definition(Some(&secret_call_params)).unwrap(),
        Value::Null
    );
    assert_eq!(
        server.hover(Some(&secret_call_params)).unwrap(),
        Value::Null
    );

    let private_call_params = serde_json::json!({
        "textDocument": { "uri": caller_uri },
        "position": { "line": 2, "character": 6 }
    });
    assert_eq!(
        server.definition(Some(&private_call_params)).unwrap(),
        Value::Null
    );
    assert_eq!(
        server.hover(Some(&private_call_params)).unwrap(),
        Value::Null
    );

    // `definition` and `hover` must refuse hard-linked source files (`nlink > 1`).
    #[cfg(unix)]
    {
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
