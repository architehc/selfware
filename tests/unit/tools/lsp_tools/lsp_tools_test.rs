use super::*;

#[test]
fn test_goto_definition_tool_metadata() {
    let (goto, _refs, _syms, _hover) = create_lsp_tools(PathBuf::from("/tmp/test"), None);
    assert_eq!(goto.name(), "lsp_goto_definition");
    assert!(!goto.description().is_empty());

    let schema = goto.schema();
    let required = schema.get("required").unwrap().as_array().unwrap();
    assert!(required.contains(&json!("file")));
    assert!(required.contains(&json!("line")));
    assert!(required.contains(&json!("column")));
}

#[test]
fn test_find_references_tool_metadata() {
    let (_goto, refs, _syms, _hover) = create_lsp_tools(PathBuf::from("/tmp/test"), None);
    assert_eq!(refs.name(), "lsp_find_references");
    assert!(!refs.description().is_empty());
}

#[test]
fn test_document_symbols_tool_metadata() {
    let (_goto, _refs, syms, _hover) = create_lsp_tools(PathBuf::from("/tmp/test"), None);
    assert_eq!(syms.name(), "lsp_document_symbols");

    let schema = syms.schema();
    let required = schema.get("required").unwrap().as_array().unwrap();
    assert!(required.contains(&json!("file")));
}

#[test]
fn test_hover_tool_metadata() {
    let (_goto, _refs, _syms, hover) = create_lsp_tools(PathBuf::from("/tmp/test"), None);
    assert_eq!(hover.name(), "lsp_hover");
    assert!(!hover.description().is_empty());
}

#[test]
fn test_all_tools_share_handle() {
    let (goto, refs, syms, hover) = create_lsp_tools(PathBuf::from("/tmp/test"), None);
    // They all share the same Arc handle.
    assert!(Arc::ptr_eq(&goto.handle, &refs.handle));
    assert!(Arc::ptr_eq(&refs.handle, &syms.handle));
    assert!(Arc::ptr_eq(&syms.handle, &hover.handle));
}

#[test]
fn test_diagnostics_tool_metadata() {
    let (diag, _ws, _impl) = create_extra_lsp_tools(PathBuf::from("/tmp/test"), None);
    assert_eq!(diag.name(), "lsp_diagnostics");
    assert!(!diag.description().is_empty());

    let schema = diag.schema();
    let required = schema.get("required").unwrap().as_array().unwrap();
    assert!(required.contains(&json!("file")));
}

#[test]
fn test_workspace_symbols_tool_metadata() {
    let (_diag, ws, _impl) = create_extra_lsp_tools(PathBuf::from("/tmp/test"), None);
    assert_eq!(ws.name(), "lsp_workspace_symbols");
    assert!(!ws.description().is_empty());

    let schema = ws.schema();
    let required = schema.get("required").unwrap().as_array().unwrap();
    assert!(required.contains(&json!("query")));
}

#[test]
fn test_goto_implementation_tool_metadata() {
    let (_diag, _ws, imp) = create_extra_lsp_tools(PathBuf::from("/tmp/test"), None);
    assert_eq!(imp.name(), "lsp_goto_implementation");
    assert!(!imp.description().is_empty());

    let schema = imp.schema();
    let required = schema.get("required").unwrap().as_array().unwrap();
    assert!(required.contains(&json!("file")));
    assert!(required.contains(&json!("line")));
    assert!(required.contains(&json!("column")));
}

fn default_test_safety_config() -> SafetyConfig {
    SafetyConfig::default()
}

#[test]
fn test_validate_lsp_file_rejects_etc_passwd() {
    let config = default_test_safety_config();
    let result = validate_lsp_file("/etc/passwd", Some(&config));
    assert!(
        result.is_err(),
        "/etc/passwd should be rejected by path validation"
    );
    let err = result.unwrap_err().to_string();
    assert!(
        err.contains("outside")
            || err.contains("traversal")
            || err.contains("system")
            || err.contains("allowed"),
        "Expected security error, got: {}",
        err
    );
}

#[test]
fn test_validate_lsp_file_allows_workspace_file() {
    // Pin the file to the crate root and hold the cwd lock: reading the
    // process cwd unguarded raced with tests that call set_current_dir.
    let _guard = crate::test_support::CwdGuard::hold();
    let config = default_test_safety_config();
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tools/lsp_tools.rs");
    let result = validate_lsp_file(file.to_str().unwrap(), Some(&config));
    assert!(
        result.is_ok(),
        "Workspace file should be allowed, got error: {:?}",
        result.err()
    );
}

#[test]
fn validate_lsp_file_returns_the_active_workspace_path() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("src")).unwrap();
    std::fs::write(dir.path().join("src/lib.rs"), "pub fn scoped() {}\n").unwrap();
    let root = crate::tools::workspace_root::WorkspaceRoot::fixed(dir.path());

    let resolved = crate::tools::workspace_root::sync_scope(root, || {
        validate_lsp_file("src/lib.rs", Some(&default_test_safety_config())).unwrap()
    });

    assert_eq!(resolved, dir.path().join("src/lib.rs").to_string_lossy());
}

#[tokio::test]
async fn test_goto_definition_rejects_etc_passwd() {
    let (goto, _, _, _) = create_lsp_tools(
        PathBuf::from("/tmp/test"),
        Some(default_test_safety_config()),
    );
    let result = goto
        .execute(json!({"file": "/etc/passwd", "line": 0, "column": 0}))
        .await;
    assert!(result.is_err(), "goto_definition should reject /etc/passwd");
}

#[tokio::test]
async fn test_find_references_rejects_etc_passwd() {
    let (_, refs, _, _) = create_lsp_tools(
        PathBuf::from("/tmp/test"),
        Some(default_test_safety_config()),
    );
    let result = refs
        .execute(json!({"file": "/etc/passwd", "line": 0, "column": 0}))
        .await;
    assert!(result.is_err(), "find_references should reject /etc/passwd");
}

#[tokio::test]
async fn test_document_symbols_rejects_etc_passwd() {
    let (_, _, syms, _) = create_lsp_tools(
        PathBuf::from("/tmp/test"),
        Some(default_test_safety_config()),
    );
    let result = syms.execute(json!({"file": "/etc/passwd"})).await;
    assert!(
        result.is_err(),
        "document_symbols should reject /etc/passwd"
    );
}

#[tokio::test]
async fn test_hover_rejects_etc_passwd() {
    let (_, _, _, hover) = create_lsp_tools(
        PathBuf::from("/tmp/test"),
        Some(default_test_safety_config()),
    );
    let result = hover
        .execute(json!({"file": "/etc/passwd", "line": 0, "column": 0}))
        .await;
    assert!(result.is_err(), "hover should reject /etc/passwd");
}

#[tokio::test]
async fn test_diagnostics_rejects_etc_passwd() {
    let (diag, _, _) = create_extra_lsp_tools(
        PathBuf::from("/tmp/test"),
        Some(default_test_safety_config()),
    );
    let result = diag.execute(json!({"file": "/etc/passwd"})).await;
    assert!(result.is_err(), "diagnostics should reject /etc/passwd");
}

#[tokio::test]
async fn test_goto_implementation_rejects_etc_passwd() {
    let (_, _, imp) = create_extra_lsp_tools(
        PathBuf::from("/tmp/test"),
        Some(default_test_safety_config()),
    );
    let result = imp
        .execute(json!({"file": "/etc/passwd", "line": 0, "column": 0}))
        .await;
    assert!(
        result.is_err(),
        "goto_implementation should reject /etc/passwd"
    );
}

// -- diagnostics_response honesty ----------------------------------------

#[test]
fn test_diagnostics_response_empty_is_unavailable_not_ok() {
    // An empty store after the didOpen wait window must NOT be reported
    // as `status: ok, 0 errors` — that falsely confirms a possibly
    // error-filled file as clean.
    let result = diagnostics_response("src/main.rs", &[], std::time::Duration::from_secs(5));
    assert_eq!(result["status"], "unavailable");
    let message = result["message"].as_str().unwrap();
    assert!(
        message.contains("do NOT treat this as confirmation"),
        "message must warn against reading it as a clean bill: {}",
        message
    );
}

#[test]
fn test_diagnostics_response_counts_severities() {
    let diags = vec![
        crate::lsp::client::Diagnostic {
            message: "mismatched types".into(),
            severity: "error".into(),
            line: 3,
            column: 5,
        },
        crate::lsp::client::Diagnostic {
            message: "unused variable".into(),
            severity: "warning".into(),
            line: 7,
            column: 9,
        },
        crate::lsp::client::Diagnostic {
            message: "missing docs".into(),
            severity: "info".into(),
            line: 1,
            column: 1,
        },
    ];
    let result = diagnostics_response("src/main.rs", &diags, std::time::Duration::from_secs(5));
    assert_eq!(result["status"], "ok");
    assert_eq!(result["count"], 3);
    assert_eq!(result["errors"], 1);
    assert_eq!(result["warnings"], 1);
    assert_eq!(result["diagnostics"].as_array().unwrap().len(), 3);
}

// -- indexing honesty (Rule 3) -------------------------------------------

fn loc(line: u32) -> crate::lsp::client::Location {
    crate::lsp::client::Location {
        file: "/w/src/lib.rs".into(),
        line,
        column: 0,
    }
}

#[test]
fn test_references_empty_while_indexing_is_incomplete_not_ok() {
    // 0 references while the server is still indexing is NOT a confirmed
    // zero: it must not be reported as a plain `ok, count 0`.
    let outcome = LspQueryOutcome::<Vec<crate::lsp::client::Location>>::new(vec![], true);
    let r = list_response("references", &outcome, None);
    assert_eq!(r["status"], "incomplete", "{r}");
    assert_eq!(r["server_indexing"], true);
    assert_eq!(r["count"], 0);
    assert!(
        r["message"].as_str().unwrap().contains("still indexing"),
        "{r}"
    );
}

#[test]
fn test_definition_empty_while_indexing_is_incomplete_not_not_found() {
    let outcome = LspQueryOutcome::<Vec<crate::lsp::client::Location>>::new(vec![], true);
    let r = list_response("definitions", &outcome, Some("No definition found"));
    assert_eq!(r["status"], "incomplete", "{r}");
}

#[test]
fn test_list_response_after_indexing_is_confirmed() {
    let done_empty = LspQueryOutcome::<Vec<crate::lsp::client::Location>>::new(vec![], false);
    // References: a confirmed zero stays `ok, count 0`.
    let r = list_response("references", &done_empty, None);
    assert_eq!(r["status"], "ok");
    assert_eq!(r["count"], 0);
    assert!(r.get("server_indexing").is_none());
    // Definition: a confirmed miss is `not_found`.
    let r = list_response("definitions", &done_empty, Some("No definition found"));
    assert_eq!(r["status"], "not_found");
    assert_eq!(r["message"], "No definition found");

    let found = LspQueryOutcome::new(vec![loc(3), loc(9)], false);
    let r = list_response("references", &found, None);
    assert_eq!(r["status"], "ok");
    assert_eq!(r["count"], 2);
    assert_eq!(r["references"].as_array().unwrap().len(), 2);
}

#[test]
fn test_list_response_nonempty_while_indexing_flags_partial() {
    let partial = LspQueryOutcome::new(vec![loc(1)], true);
    let r = list_response("references", &partial, None);
    assert_eq!(r["status"], "ok");
    assert_eq!(r["count"], 1);
    assert_eq!(r["server_indexing"], true);
    assert!(r["note"].as_str().unwrap().contains("partial"), "{r}");
}

#[test]
fn test_list_response_unverified_open_empty_is_incomplete_not_ok() {
    let mut unverified_refs =
        LspQueryOutcome::<Vec<crate::lsp::client::Location>>::new(vec![], false);
    unverified_refs.unverified_open = true;
    let r = list_response("references", &unverified_refs, None);
    assert_eq!(r["status"], "incomplete", "{r}");
    assert_eq!(r["unverified_open"], true);
    assert_eq!(r["count"], 0);
    assert!(
        r["message"]
            .as_str()
            .unwrap()
            .contains("NOT a confirmed absence"),
        "{r}"
    );

    let mut unverified_syms =
        LspQueryOutcome::<Vec<crate::lsp::client::SymbolInfo>>::new(vec![], false);
    unverified_syms.unverified_open = true;
    let s = list_response("symbols", &unverified_syms, None);
    assert_eq!(s["status"], "incomplete", "{s}");
    assert_eq!(s["unverified_open"], true);
    assert_eq!(s["count"], 0);
}

#[test]
fn test_workspace_symbols_truncated_reports_partial_and_total_matches() {
    let syms = (0..100)
        .map(|i| crate::lsp::client::SymbolInfo {
            name: format!("sym_{i}"),
            kind: "function".to_string(),
            line: i,
            column: 0,
        })
        .collect::<Vec<_>>();
    let outcome = LspQueryOutcome {
        value: syms,
        still_indexing: false,
        truncated: true,
        total_matches: Some(142),
        unverified_open: false,
    };
    let r = list_response("symbols", &outcome, Some("No workspace symbols matched"));
    assert_eq!(r["status"], "partial", "{r}");
    assert_eq!(r["truncated"], true);
    assert_eq!(r["count"], 100);
    assert_eq!(r["total_matches"], 142);
    assert!(r["note"].as_str().unwrap().contains("truncated"), "{r}");
}

#[test]
fn test_hover_response_indexing_honesty() {
    let r = hover_response(&LspQueryOutcome::new(None, true));
    assert_eq!(r["status"], "incomplete");
    let mut unverified = LspQueryOutcome::new(None, false);
    unverified.unverified_open = true;
    let r = hover_response(&unverified);
    assert_eq!(r["status"], "incomplete", "{r}");
    assert_eq!(r["unverified_open"], true, "{r}");
    let r = hover_response(&LspQueryOutcome::new(None, false));
    assert_eq!(r["status"], "not_found");
    let r = hover_response(&LspQueryOutcome::new(Some("fn f()".to_string()), false));
    assert_eq!(r["status"], "ok");
    assert_eq!(r["hover"], "fn f()");
}

#[test]
fn test_list_response_all_filtered_out_returns_partial_not_ok_zero() {
    let mut filtered_empty =
        LspQueryOutcome::<Vec<crate::lsp::client::Location>>::new(vec![], false);
    filtered_empty.truncated = true;
    let r = list_response("references", &filtered_empty, None);
    assert_eq!(r["status"], "partial", "{r}");
    assert_eq!(r["truncated"], true, "{r}");
    assert_eq!(r["count"], 0, "{r}");
}

#[tokio::test]
async fn test_lsp_client_handle_wires_safety_config_into_client() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = SafetyConfig::default();
    cfg.denied_paths.push("src/custom_secret.rs".to_string());

    let handle = LspClientHandle::new(dir.path().to_path_buf(), Some(cfg));
    let client = handle.get().await.expect("initialize client handle");
    let wired = client
        .safety_config()
        .expect("LspClientHandle::get must wire safety_config into LspClient");
    assert!(
        wired
            .denied_paths
            .iter()
            .any(|p| p == "src/custom_secret.rs"),
        "expected custom denied_paths to be forwarded: {:?}",
        wired.denied_paths
    );
}

#[tokio::test]
async fn test_all_five_lsp_tools_error_on_oversized_file_instead_of_sending_empty_text() {
    let dir = tempfile::tempdir().unwrap();
    let big_file = dir.path().join("oversized.rs");
    std::fs::File::create(&big_file)
        .unwrap()
        .set_len(crate::tools::file::MAX_SOURCE_READ_SIZE + 1)
        .unwrap();

    let safety = SafetyConfig {
        allowed_paths: vec!["/**".to_string()],
        ..SafetyConfig::default()
    };
    let (goto_def, refs, syms, hover) =
        create_lsp_tools(dir.path().to_path_buf(), Some(safety.clone()));
    let (diag, _, _) = create_extra_lsp_tools(dir.path().to_path_buf(), Some(safety));

    let file_str = big_file.to_str().unwrap();
    let pos_args = json!({"file": file_str, "line": 0, "column": 0});
    let file_args = json!({"file": file_str});

    for (label, res) in [
        ("goto_definition", goto_def.execute(pos_args.clone()).await),
        ("find_references", refs.execute(pos_args.clone()).await),
        ("document_symbols", syms.execute(file_args.clone()).await),
        ("hover", hover.execute(pos_args).await),
        ("diagnostics", diag.execute(file_args).await),
    ] {
        let err = res.expect_err(&format!("{label} must error on > 10 MiB file"));
        let msg = format!("{err:#}");
        assert!(
            msg.contains("too large") || msg.contains("Failed to read source file"),
            "{label} unexpected error: {msg}"
        );
    }
}

#[test]
fn test_hover_and_definition_responses_report_partial_when_truncated_before_not_found() {
    let mut trunc_hover = LspQueryOutcome::<Option<String>>::new(None, false);
    trunc_hover.truncated = true;
    let hr = hover_response(&trunc_hover);
    assert_eq!(hr["status"], "partial", "{hr}");
    assert_eq!(hr["truncated"], true, "{hr}");

    let mut trunc_def = LspQueryOutcome::<Vec<crate::lsp::client::Location>>::new(vec![], false);
    trunc_def.truncated = true;
    let dr = list_response(
        "definitions",
        &trunc_def,
        Some("No definition found at the given position"),
    );
    assert_eq!(dr["status"], "partial", "{dr}");
    assert_eq!(dr["truncated"], true, "{dr}");
    assert_eq!(dr["count"], 0, "{dr}");
}

#[cfg(unix)]
#[tokio::test]
async fn test_selfware_lsp_incomplete_rpc_signal_maps_to_partial_while_complete_null_stays_not_found(
) {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("src")).unwrap();
    let rs_file = root.join("src/lib.rs");
    std::fs::write(
        &rs_file,
        "pub fn entry() {\n    skipped_symbol();\n    confirmed_missing();\n}\n",
    )
    .unwrap();

    // Mock `selfware` LSP server: line 1 returns the structured incomplete JSON-RPC error,
    // line 2 returns settled `null` for a complete index.
    let script = root.join("mock_selfware_lsp.py");
    std::fs::write(
        &script,
        r#"#!/usr/bin/env python3
import json, sys

def read_msg():
    headers = {}
    while True:
        line = sys.stdin.buffer.readline()
        if not line:
            return None
        s = line.decode("utf-8").strip()
        if not s:
            break
        k, v = s.split(":", 1)
        headers[k.strip().lower()] = v.strip()
    length = int(headers.get("content-length", "0"))
    body = sys.stdin.buffer.read(length)
    return json.loads(body.decode("utf-8"))

def send_msg(obj):
    raw = json.dumps(obj).encode("utf-8")
    sys.stdout.buffer.write(f"Content-Length: {len(raw)}\r\n\r\n".encode("utf-8") + raw)
    sys.stdout.buffer.flush()

while True:
    msg = read_msg()
    if msg is None:
        break
    method = msg.get("method")
    req_id = msg.get("id")
    if req_id is None:
        if method == "exit":
            break
        continue
    if method == "initialize":
        send_msg({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {
                "capabilities": {
                    "textDocumentSync": 1,
                    "definitionProvider": True,
                    "hoverProvider": True,
                },
                "serverInfo": {"name": "selfware", "version": "0.9.18"},
            },
        })
    elif method == "shutdown":
        send_msg({"jsonrpc": "2.0", "id": req_id, "result": None})
    elif method in ("textDocument/definition", "textDocument/hover"):
        line = msg.get("params", {}).get("position", {}).get("line", 0)
        if line == 1:
            send_msg({
                "jsonrpc": "2.0",
                "id": req_id,
                "error": {
                    "code": -32603,
                    "message": "Symbol lookup missed on an incomplete workspace symbol index",
                    "data": {"truncated": True, "incomplete": True, "incomplete_index": True},
                },
            })
        else:
            send_msg({"jsonrpc": "2.0", "id": req_id, "result": None})
    else:
        send_msg({"jsonrpc": "2.0", "id": req_id, "result": None})
"#,
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    if std::process::Command::new("python3")
        .arg("--version")
        .output()
        .is_err()
    {
        return;
    }

    let client = LspClient::new(root)
        .with_indexing_wait(std::time::Duration::from_millis(50))
        .with_server_candidates(
            crate::lsp::Language::Rust,
            vec![(
                "python3".to_string(),
                vec![script.to_string_lossy().into_owned()],
            )],
        );

    let file_str = rs_file.to_str().unwrap();
    let content = std::fs::read_to_string(&rs_file).unwrap();

    // Line 1 (incomplete index error): definition and hover must map to truncated=true ("partial").
    let def_incomplete = client.goto_definition(file_str, 1, 6).await.unwrap();
    assert!(def_incomplete.truncated, "{def_incomplete:?}");
    let def_resp = list_response(
        "definitions",
        &def_incomplete,
        Some("No definition found at the given position"),
    );
    assert_eq!(def_resp["status"], "partial", "{def_resp}");

    client.did_open(file_str, &content).await.unwrap();
    let hov_incomplete = client.hover(file_str, 1, 6).await.unwrap();
    let _ = client.did_close(file_str).await;
    assert!(hov_incomplete.truncated, "{hov_incomplete:?}");
    let hov_resp = hover_response(&hov_incomplete);
    assert_eq!(hov_resp["status"], "partial", "{hov_resp}");

    // Line 2 (settled null on complete index): stays `not_found`.
    let def_complete = client.goto_definition(file_str, 2, 6).await.unwrap();
    assert!(!def_complete.truncated, "{def_complete:?}");
    let def_not_found = list_response(
        "definitions",
        &def_complete,
        Some("No definition found at the given position"),
    );
    assert_eq!(def_not_found["status"], "not_found", "{def_not_found}");

    client.did_open(file_str, &content).await.unwrap();
    let hov_complete = client.hover(file_str, 2, 6).await.unwrap();
    let _ = client.did_close(file_str).await;
    assert!(!hov_complete.truncated, "{hov_complete:?}");
    assert_eq!(hover_response(&hov_complete)["status"], "not_found");

    let _ = client.shutdown().await;
}
