use super::*;

#[test]
fn test_language_from_path() {
    assert_eq!(Language::from_path("src/main.rs"), Some(Language::Rust));
    assert_eq!(Language::from_path("app.py"), Some(Language::Python));
    assert_eq!(Language::from_path("index.ts"), Some(Language::TypeScript));
    assert_eq!(Language::from_path("index.tsx"), Some(Language::TypeScript));
    assert_eq!(Language::from_path("app.js"), Some(Language::JavaScript));
    assert_eq!(Language::from_path("main.go"), Some(Language::Go));
    assert_eq!(Language::from_path("README.md"), None);
    assert_eq!(Language::from_path("Makefile"), None);
}

#[tokio::test]
async fn dominant_language_ignores_private_tool_state() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("visible.rs"), "fn visible() {}\n").unwrap();
    let private = root.path().join(".claude/worktrees");
    std::fs::create_dir_all(&private).unwrap();
    for index in 0..4 {
        std::fs::write(private.join(format!("private_{index}.py")), "pass\n").unwrap();
    }

    assert_eq!(
        detect_dominant_language(root.path()).await,
        Some(Language::Rust)
    );
}

#[test]
fn test_language_id() {
    assert_eq!(Language::Rust.id(), "rust");
    assert_eq!(Language::Python.id(), "python");
    assert_eq!(Language::TypeScript.id(), "typescript");
    assert_eq!(Language::JavaScript.id(), "javascript");
    assert_eq!(Language::Go.id(), "go");
}

#[test]
fn test_file_uri() {
    // Already a URI should pass through on all platforms
    let uri = LspClient::file_uri("file:///already/a/uri.rs");
    assert_eq!(uri, "file:///already/a/uri.rs");

    // Unix-style absolute paths only valid on non-Windows
    #[cfg(not(target_os = "windows"))]
    {
        let uri = LspClient::file_uri("/home/user/project/src/main.rs");
        assert_eq!(uri, "file:///home/user/project/src/main.rs");
    }
}

#[test]
fn test_file_uri_percent_encoding() {
    // Verify that special characters are percent-encoded.
    // We test with a path that doesn't need canonicalization by
    // using an already-absolute path that contains special chars.
    #[cfg(not(target_os = "windows"))]
    {
        // Use a temp dir with special characters in the name
        let dir = std::env::temp_dir().join("selfware test#dir%");
        // Create the directory so canonicalize works
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("test file.rs");
        let _ = std::fs::write(&file, "fn main() {}");

        let uri = LspClient::file_uri(file.to_str().unwrap());
        // The URI should contain percent-encoded versions of space,
        // #, and %
        assert!(uri.starts_with("file:///"));
        assert!(
            !uri.contains(' '),
            "URI should not contain raw spaces: {}",
            uri
        );
        assert!(!uri.contains('#'), "URI should not contain raw #: {}", uri);

        // Clean up
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn test_uri_to_path() {
    assert_eq!(LspClient::uri_to_path("/plain/path"), "/plain/path");

    #[cfg(not(target_os = "windows"))]
    assert_eq!(
        LspClient::uri_to_path("file:///home/user/main.rs"),
        "/home/user/main.rs"
    );
}

#[test]
fn test_parse_locations_null() {
    let (locs, dropped) = LspClient::parse_locations(&Value::Null).unwrap();
    assert!(locs.is_empty());
    assert_eq!(dropped, 0);
}

#[test]
fn test_parse_locations_single() {
    let val = serde_json::json!({
        "uri": "file:///src/main.rs",
        "range": {
            "start": { "line": 10, "character": 5 },
            "end": { "line": 10, "character": 15 }
        }
    });
    let (locs, dropped) = LspClient::parse_locations(&val).unwrap();
    assert_eq!(locs.len(), 1);
    assert_eq!(dropped, 0);
    assert_eq!(locs[0].file, "/src/main.rs");
    assert_eq!(locs[0].line, 10);
    assert_eq!(locs[0].column, 5);
}

#[test]
fn test_parse_locations_array() {
    let val = serde_json::json!([
        {
            "uri": "file:///a.rs",
            "range": { "start": { "line": 1, "character": 2 }, "end": { "line": 1, "character": 10 } }
        },
        {
            "uri": "file:///b.rs",
            "range": { "start": { "line": 5, "character": 0 }, "end": { "line": 5, "character": 8 } }
        }
    ]);
    let (locs, dropped) = LspClient::parse_locations(&val).unwrap();
    assert_eq!(locs.len(), 2);
    assert_eq!(dropped, 0);
    assert_eq!(locs[0].file, "/a.rs");
    assert_eq!(locs[1].file, "/b.rs");
}

#[test]
fn test_parse_locations_location_link() {
    let val = serde_json::json!([{
        "targetUri": "file:///target.rs",
        "targetSelectionRange": {
            "start": { "line": 20, "character": 4 },
            "end": { "line": 20, "character": 12 }
        },
        "targetRange": {
            "start": { "line": 18, "character": 0 },
            "end": { "line": 25, "character": 1 }
        }
    }]);
    let (locs, dropped) = LspClient::parse_locations(&val).unwrap();
    assert_eq!(locs.len(), 1);
    assert_eq!(dropped, 0);
    assert_eq!(locs[0].file, "/target.rs");
    assert_eq!(locs[0].line, 20);
    assert_eq!(locs[0].column, 4);
}

#[test]
fn test_parse_symbols_flat() {
    let val = serde_json::json!([
        {
            "name": "main",
            "kind": 12,
            "location": {
                "uri": "file:///main.rs",
                "range": { "start": { "line": 0, "character": 3 }, "end": { "line": 5, "character": 1 } }
            }
        },
        {
            "name": "Config",
            "kind": 23,
            "location": {
                "uri": "file:///main.rs",
                "range": { "start": { "line": 7, "character": 4 }, "end": { "line": 10, "character": 1 } }
            }
        }
    ]);
    let symbols = LspClient::parse_symbols(&val).unwrap();
    assert_eq!(symbols.len(), 2);
    assert_eq!(symbols[0].name, "main");
    assert_eq!(symbols[0].kind, "function");
    assert_eq!(symbols[1].name, "Config");
    assert_eq!(symbols[1].kind, "struct");
}

#[test]
fn test_parse_symbols_hierarchical() {
    let val = serde_json::json!([{
        "name": "MyStruct",
        "kind": 23,
        "selectionRange": { "start": { "line": 0, "character": 4 }, "end": { "line": 0, "character": 12 } },
        "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 10, "character": 1 } },
        "children": [
            {
                "name": "field_a",
                "kind": 8,
                "selectionRange": { "start": { "line": 1, "character": 4 }, "end": { "line": 1, "character": 11 } },
                "range": { "start": { "line": 1, "character": 0 }, "end": { "line": 1, "character": 20 } }
            },
            {
                "name": "do_thing",
                "kind": 6,
                "selectionRange": { "start": { "line": 5, "character": 7 }, "end": { "line": 5, "character": 15 } },
                "range": { "start": { "line": 5, "character": 0 }, "end": { "line": 9, "character": 1 } }
            }
        ]
    }]);
    let symbols = LspClient::parse_symbols(&val).unwrap();
    assert_eq!(symbols.len(), 3);
    assert_eq!(symbols[0].name, "MyStruct");
    assert_eq!(symbols[0].kind, "struct");
    assert_eq!(symbols[1].name, "field_a");
    assert_eq!(symbols[1].kind, "field");
    assert_eq!(symbols[2].name, "do_thing");
    assert_eq!(symbols[2].kind, "method");
}

#[test]
fn test_symbol_kind_name() {
    assert_eq!(symbol_kind_name(12), "function");
    assert_eq!(symbol_kind_name(5), "class");
    assert_eq!(symbol_kind_name(23), "struct");
    assert_eq!(symbol_kind_name(6), "method");
    assert_eq!(symbol_kind_name(999), "unknown");
}

#[test]
fn test_diagnostics_parsing() {
    let params = serde_json::json!({
        "uri": "file:///test.rs",
        "diagnostics": [
            {
                "range": { "start": { "line": 5, "character": 10 }, "end": { "line": 5, "character": 20 } },
                "severity": 1,
                "message": "expected `;`"
            },
            {
                "range": { "start": { "line": 12, "character": 0 }, "end": { "line": 12, "character": 15 } },
                "severity": 2,
                "message": "unused variable"
            }
        ]
    });

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();

    rt.block_on(async {
        let store: Arc<Mutex<HashMap<String, Vec<Diagnostic>>>> =
            Arc::new(Mutex::new(HashMap::new()));

        LspServerConnection::handle_diagnostics(&params, &store).await;

        let s = store.lock().await;
        let diags = s.get("file:///test.rs").unwrap();
        assert_eq!(diags.len(), 2);
        assert_eq!(diags[0].severity, "error");
        assert_eq!(diags[0].message, "expected `;`");
        assert_eq!(diags[0].line, 5);
        assert_eq!(diags[1].severity, "warning");
        assert_eq!(diags[1].message, "unused variable");
    });
}

#[test]
fn test_server_candidates() {
    let rust_candidates = server_candidates(Language::Rust);
    assert!(!rust_candidates.is_empty());
    assert_eq!(rust_candidates[0].0, "rust-analyzer");

    let py_candidates = server_candidates(Language::Python);
    assert!(py_candidates.len() >= 2);

    let go_candidates = server_candidates(Language::Go);
    assert_eq!(go_candidates[0].0, "gopls");
}

#[test]
fn test_location_serialization() {
    let loc = Location {
        file: "/src/main.rs".to_string(),
        line: 42,
        column: 7,
    };
    let json = serde_json::to_value(&loc).unwrap();
    assert_eq!(json["file"], "/src/main.rs");
    assert_eq!(json["line"], 42);
    assert_eq!(json["column"], 7);
}

#[test]
fn test_symbol_info_serialization() {
    let sym = SymbolInfo {
        name: "my_func".to_string(),
        kind: "function".to_string(),
        line: 10,
        column: 0,
    };
    let json = serde_json::to_value(&sym).unwrap();
    assert_eq!(json["name"], "my_func");
    assert_eq!(json["kind"], "function");
}

#[test]
fn test_diagnostic_serialization() {
    let diag = Diagnostic {
        message: "type mismatch".to_string(),
        severity: "error".to_string(),
        line: 15,
        column: 8,
    };
    let json = serde_json::to_value(&diag).unwrap();
    assert_eq!(json["severity"], "error");
    assert_eq!(json["message"], "type mismatch");
}

// ---------------------------------------------------------------------------
// Indexing state: active progress tokens are tracked as a set
// ---------------------------------------------------------------------------

async fn dispatch_progress(
    indexing: &Arc<std::sync::Mutex<IndexingState>>,
    token: serde_json::Value,
    kind: &str,
) {
    let pending: Arc<Mutex<PendingMap>> = Arc::new(Mutex::new(HashMap::new()));
    let diags = Arc::new(Mutex::new(HashMap::new()));
    let msg = serde_json::json!({
        "jsonrpc": "2.0",
        "method": "$/progress",
        "params": { "token": token, "value": { "kind": kind, "title": "x" } }
    });
    LspServerConnection::dispatch_message(msg, &pending, &diags, indexing).await;
}

#[tokio::test]
async fn indexing_stays_active_until_every_progress_stream_ends() {
    let indexing = Arc::new(std::sync::Mutex::new(IndexingState::default()));
    let is = |i: &Arc<std::sync::Mutex<IndexingState>>| i.lock().unwrap().is_indexing();

    dispatch_progress(
        &indexing,
        serde_json::json!("rustAnalyzer/Fetching"),
        "begin",
    )
    .await;
    dispatch_progress(
        &indexing,
        serde_json::json!("rustAnalyzer/Indexing"),
        "begin",
    )
    .await;
    dispatch_progress(&indexing, serde_json::json!(7), "begin").await;
    assert!(is(&indexing));

    // Ending ONE stream must not clear indexing while others still run
    // (the old AtomicBool was cleared by any `end`).
    dispatch_progress(&indexing, serde_json::json!("rustAnalyzer/Fetching"), "end").await;
    assert!(is(&indexing), "other progress streams are still active");
    dispatch_progress(&indexing, serde_json::json!(7), "report").await;
    dispatch_progress(&indexing, serde_json::json!(7), "end").await;
    assert!(is(&indexing), "Indexing stream is still active");

    dispatch_progress(&indexing, serde_json::json!("rustAnalyzer/Indexing"), "end").await;
    assert!(!is(&indexing), "all streams ended");
}

#[test]
fn server_status_busy_counts_as_indexing() {
    let mut st = IndexingState::default();
    assert!(!st.is_indexing());
    st.server_busy = true;
    assert!(st.is_indexing());
}

// ---------------------------------------------------------------------------
// query_settling_indexing: empty-while-indexing waits (bounded), retries once
// ---------------------------------------------------------------------------

#[tokio::test]
async fn empty_result_while_indexing_retries_after_indexing_finishes() {
    use std::sync::atomic::AtomicUsize;
    let indexing = Arc::new(AtomicBool::new(true));
    let calls = Arc::new(AtomicUsize::new(0));

    // Indexing finishes after 150ms.
    {
        let indexing = Arc::clone(&indexing);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(150)).await;
            indexing.store(false, Ordering::SeqCst);
        });
    }

    let probe = Arc::clone(&indexing);
    let outcome = query_settling_indexing(
        move || probe.load(Ordering::SeqCst),
        Vec::is_empty,
        Duration::from_secs(10),
        || {
            let calls = Arc::clone(&calls);
            async move {
                // First answer (mid-indexing) is empty; the retry sees results.
                if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                    Ok(vec![])
                } else {
                    Ok(vec![1u32, 2, 3])
                }
            }
        },
    )
    .await
    .unwrap();

    assert_eq!(calls.load(Ordering::SeqCst), 2, "retried exactly once");
    assert_eq!(outcome.value, vec![1, 2, 3]);
    assert!(!outcome.still_indexing);
}

#[tokio::test]
async fn empty_result_while_indexing_never_ends_is_marked_incomplete_after_bounded_wait() {
    use std::sync::atomic::AtomicUsize;
    let calls = Arc::new(AtomicUsize::new(0));
    let start = std::time::Instant::now();
    let outcome = query_settling_indexing(
        || true,
        Vec::<u32>::is_empty,
        Duration::from_millis(200),
        || {
            let calls = Arc::clone(&calls);
            async move {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(vec![])
            }
        },
    )
    .await
    .unwrap();
    let elapsed = start.elapsed();

    assert!(outcome.value.is_empty());
    assert!(
        outcome.still_indexing,
        "an empty result the index could not vouch for must be flagged"
    );
    assert_eq!(calls.load(Ordering::SeqCst), 2, "one bounded retry");
    assert!(elapsed >= Duration::from_millis(190), "waited: {elapsed:?}");
    assert!(elapsed < Duration::from_secs(3), "bounded: {elapsed:?}");
}

#[tokio::test]
async fn nonempty_or_idle_results_are_not_delayed() {
    use std::sync::atomic::AtomicUsize;
    let calls = Arc::new(AtomicUsize::new(0));
    let c = Arc::clone(&calls);
    let outcome = query_settling_indexing(
        || true,
        Vec::is_empty,
        Duration::from_secs(10),
        move || {
            let c = Arc::clone(&c);
            async move {
                c.fetch_add(1, Ordering::SeqCst);
                Ok(vec![5u32])
            }
        },
    )
    .await
    .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(outcome.value, vec![5]);
    assert!(
        outcome.still_indexing,
        "partial-results flag still reported"
    );

    let start = std::time::Instant::now();
    let outcome = query_settling_indexing(
        || false,
        Vec::<u32>::is_empty,
        Duration::from_secs(10),
        || async { Ok(vec![]) },
    )
    .await
    .unwrap();
    assert!(outcome.value.is_empty() && !outcome.still_indexing);
    assert!(start.elapsed() < Duration::from_millis(500));
}

// ---------------------------------------------------------------------------
// Child death: fail fast with the real cause
// ---------------------------------------------------------------------------

#[test]
fn remediation_hint_recognizes_missing_rustup_component() {
    let old = vec![
        "error: Unknown binary 'rust-analyzer' in official toolchain 'stable-aarch64-apple-darwin'."
            .to_string(),
    ];
    let hint = remediation_hint("rust-analyzer", &old).expect("hint");
    assert!(hint.contains("rust-analyzer is not installed for this toolchain"));
    assert!(hint.contains("rustup component add rust-analyzer"));

    let new = vec![
        "error: 'rust-analyzer' is not installed for the toolchain 'stable-x86_64-unknown-linux-gnu'."
            .to_string(),
        "To install, run `rustup component add rust-analyzer`".to_string(),
    ];
    assert!(remediation_hint("rust-analyzer", &new).is_some());

    assert!(remediation_hint("gopls", &["panic: boom".to_string()]).is_none());
}

/// A rustup-proxy-like server that prints the "Unknown binary" error and
/// exits immediately, appending to `counter` on every spawn.
#[cfg(unix)]
fn exiting_server_candidates(counter: &Path) -> Vec<(String, Vec<String>)> {
    let script = format!(
        "echo spawned >> '{}'; \
         echo \"error: Unknown binary 'rust-analyzer' in official toolchain 'stable-aarch64-apple-darwin'.\" >&2; \
         exit 1",
        counter.display()
    );
    vec![("sh".to_string(), vec!["-c".to_string(), script])]
}

#[cfg(unix)]
#[tokio::test]
async fn server_that_exits_immediately_fails_fast_with_cause_and_is_not_retried() {
    let dir = tempfile::tempdir().unwrap();
    let counter = dir.path().join("spawns.txt");
    let file = dir.path().join("lib.rs");
    std::fs::write(&file, "fn main() {}\n").unwrap();
    let file = file.to_str().unwrap().to_string();

    let client = LspClient::new(dir.path())
        .with_server_candidates(Language::Rust, exiting_server_candidates(&counter));

    let start = std::time::Instant::now();
    let err = client
        .find_references(&file, 0, 0)
        .await
        .expect_err("a dead server must fail the call");
    let elapsed = start.elapsed();
    let msg = format!("{err:#}");
    assert!(
        elapsed < Duration::from_secs(1),
        "dead server must fail well under the 5s/30s timeouts, took {elapsed:?}: {msg}"
    );
    assert!(
        msg.contains("rust-analyzer is not installed for this toolchain")
            && msg.contains("rustup component add rust-analyzer"),
        "real cause + remediation expected, got: {msg}"
    );
    assert!(
        msg.contains("Unknown binary"),
        "stderr tail expected: {msg}"
    );
    assert!(
        !msg.contains("No LSP server available"),
        "must not claim the server is missing: {msg}"
    );

    // Remembered for the session: the next call fails immediately with the
    // recorded cause and does NOT spawn the server again.
    let start = std::time::Instant::now();
    let again = client
        .goto_definition(&file, 0, 0)
        .await
        .expect_err("failed start is remembered");
    let again_msg = format!("{again:#}");
    assert!(start.elapsed() < Duration::from_millis(200), "{again_msg}");
    assert!(
        again_msg.contains("failed to start earlier") && again_msg.contains("rustup component add"),
        "{again_msg}"
    );
    let spawns = std::fs::read_to_string(&counter).unwrap();
    assert_eq!(spawns.lines().count(), 1, "server spawned once: {spawns:?}");
}

#[cfg(unix)]
#[tokio::test]
async fn missing_server_binary_still_reports_not_installed() {
    let dir = tempfile::tempdir().unwrap();
    let client = LspClient::new(dir.path()).with_server_candidates(
        Language::Go,
        vec![("selfware-no-such-lsp-binary-xyz".to_string(), vec![])],
    );
    let err = client
        .find_references(dir.path().join("main.go").to_str().unwrap(), 0, 0)
        .await
        .unwrap_err();
    assert!(
        format!("{err:#}").contains("No LSP server available"),
        "{err:#}"
    );
}

/// A server that answers `initialize` and then dies while a request is
/// pending: the pending request must fail as soon as the process exits (not
/// after the 30s request timeout), with exit status + stderr.
#[cfg(unix)]
#[tokio::test]
async fn server_dying_mid_session_fails_pending_request_fast() {
    let body = r#"{"jsonrpc":"2.0","id":1,"result":{"capabilities":{}}}"#;
    let script = format!(
        "dd bs=1 count=1 >/dev/null 2>&1; \
         printf 'Content-Length: %d\\r\\n\\r\\n%s' {} '{}'; \
         sleep 1; echo 'fatal: index corrupted' >&2; exit 3",
        body.len(),
        body
    );
    let dir = tempfile::tempdir().unwrap();
    let conn = LspServerConnection::spawn(
        "sh",
        &["-c".to_string(), script],
        dir.path(),
        Language::Rust,
    )
    .await
    .expect("spawn fake server");
    conn.initialize()
        .await
        .expect("fake server answers initialize");

    let start = std::time::Instant::now();
    let err = conn
        .request("textDocument/references", serde_json::json!({}))
        .await
        .expect_err("server dies with the request pending");
    let elapsed = start.elapsed();
    assert!(
        elapsed < Duration::from_secs(5),
        "pending request must fail when the server exits, took {elapsed:?}"
    );
    let typed = err
        .downcast_ref::<LspTransportError>()
        .unwrap_or_else(|| panic!("expected typed transport error, got {err:#}"));
    let msg = typed.to_string();
    assert!(
        matches!(typed, LspTransportError::ServerExited { .. }),
        "{msg}"
    );
    assert!(msg.contains('3'), "exit status expected: {msg}");
    assert!(msg.contains("fatal: index corrupted"), "stderr tail: {msg}");

    // Dead now: later requests and notifications fail immediately.
    let start = std::time::Instant::now();
    let again = conn
        .request("textDocument/hover", serde_json::json!({}))
        .await
        .unwrap_err();
    assert!(start.elapsed() < Duration::from_millis(200));
    assert_eq!(again.downcast_ref::<LspTransportError>(), Some(typed));
    assert!(conn
        .notify("textDocument/didClose", serde_json::json!({}))
        .await
        .is_err());
}

/// Writing to a server that closed its stdin (but keeps running, so the
/// reader sees no EOF) is a typed broken pipe that marks the connection dead.
#[cfg(unix)]
#[tokio::test]
async fn write_to_closed_stdin_is_typed_broken_pipe() {
    let dir = tempfile::tempdir().unwrap();
    let conn = LspServerConnection::spawn(
        "sh",
        &["-c".to_string(), "exec 0<&-; sleep 30".to_string()],
        dir.path(),
        Language::Rust,
    )
    .await
    .expect("spawn sh");
    tokio::time::sleep(Duration::from_millis(200)).await;

    let mut broken = None;
    for _ in 0..5 {
        let err = conn
            .request_with_timeout(
                "textDocument/hover",
                serde_json::json!({}),
                Duration::from_secs(1),
            )
            .await
            .unwrap_err();
        match err.downcast_ref::<LspTransportError>() {
            Some(e @ LspTransportError::BrokenPipe { .. }) => {
                broken = Some(e.clone());
                break;
            }
            Some(LspTransportError::TimedOut { .. }) => continue,
            other => panic!("unexpected error: {other:?} ({err:#})"),
        }
    }
    let broken = broken.expect("write to closed stdin must surface as BrokenPipe");
    assert!(broken.to_string().contains("broken pipe"), "{broken}");
    let start = std::time::Instant::now();
    let again = conn.request("x", serde_json::json!({})).await.unwrap_err();
    assert!(start.elapsed() < Duration::from_millis(200));
    assert_eq!(again.downcast_ref::<LspTransportError>(), Some(&broken));
    conn.kill_now().await;
}

/// A language server is a session-owned `process` resource (pid + start
/// time recorded), released once `kill_now` has reaped it.
#[cfg(unix)]
#[tokio::test]
async fn spawned_server_is_a_session_owned_resource_released_on_kill() {
    use crate::resources::{context, ResourceHandle, ResourceKind, ResourceRegistry};
    let dir = tempfile::tempdir().unwrap();
    let marker = format!("lsp-reg-{}", uuid::Uuid::new_v4().simple());
    let conn = context::scope(
        context::Owner::for_task("some-task"),
        LspServerConnection::spawn(
            "sh",
            &["-c".to_string(), format!("sleep 30 # {marker}")],
            dir.path(),
            Language::Rust,
        ),
    )
    .await
    .expect("spawn sh");
    let id = conn.resource_id.clone().expect("registered");
    let entry = ResourceRegistry::global().get(&id).expect("entry");
    assert_eq!(entry.kind, ResourceKind::Process);
    assert_eq!(entry.owner_task, context::session_owner());
    assert!(entry.label.starts_with("LSP server sh"), "{}", entry.label);
    assert!(matches!(
        entry.handle,
        ResourceHandle::Process {
            pid,
            pgid: Some(pgid),
            start_time: Some(_),
            ..
        } if pid == pgid
    ));
    assert!(!entry.state.is_released());
    conn.kill_now().await;
    assert!(ResourceRegistry::global()
        .get(&id)
        .expect("entry")
        .state
        .is_released());
}

#[cfg(unix)]
#[tokio::test]
async fn drop_keeps_resource_registered_when_child_lock_is_busy() {
    use crate::resources::ResourceRegistry;
    let dir = tempfile::tempdir().unwrap();
    let conn = LspServerConnection::spawn(
        "sh",
        &["-c".to_string(), "sleep 30".to_string()],
        dir.path(),
        Language::Rust,
    )
    .await
    .expect("spawn sh");
    let id = conn.resource_id.clone().expect("registered");
    let child_arc = Arc::clone(&conn.child);
    let mut guard = child_arc.lock().await;
    drop(conn);

    // Since Drop could not lock and reap the child, the ResourceRegistry entry
    // must remain unreleased so session teardown can reap it.
    assert!(
        !ResourceRegistry::global()
            .get(&id)
            .expect("entry")
            .state
            .is_released(),
        "unreaped LSP child must remain active in ResourceRegistry on Drop"
    );

    let _ = guard.kill().await;
    let _ = guard.wait().await;
    ResourceRegistry::global().release(&id, "test cleanup");
}

#[cfg(unix)]
#[tokio::test]
async fn kill_now_stops_language_server_descendants() {
    use crate::resources::driver::{probe_pid, process_start_time};
    use crate::resources::Probe;

    let dir = tempfile::tempdir().unwrap();
    let child_pid_file = dir.path().join("worker.pid");
    let script = format!("sleep 30 & echo $! > '{}' ; wait", child_pid_file.display());
    let conn = LspServerConnection::spawn(
        "sh",
        &["-c".to_string(), script],
        dir.path(),
        Language::Rust,
    )
    .await
    .expect("spawn server tree");

    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    let worker_pid = loop {
        if let Ok(text) = std::fs::read_to_string(&child_pid_file) {
            if let Ok(pid) = text.trim().parse::<u32>() {
                break pid;
            }
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "worker pid not written"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    let worker_start = process_start_time(worker_pid);
    assert!(worker_start.is_some());

    conn.kill_now().await;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    loop {
        if matches!(probe_pid(worker_pid, worker_start), Probe::Gone) {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "LSP worker {worker_pid} survived process-group shutdown"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[cfg(unix)]
#[tokio::test]
async fn rust_lsp_spawn_pins_rustup_toolchain_against_repo_override() {
    let dir = tempfile::tempdir().unwrap();
    let seen_file = dir.path().join("toolchain.seen");
    let script = format!(
        "printf '%s' \"${{RUSTUP_TOOLCHAIN-}}\" > '{}'",
        seen_file.display()
    );
    let conn = LspServerConnection::spawn(
        "sh",
        &["-c".to_string(), script],
        dir.path(),
        Language::Rust,
    )
    .await
    .expect("spawn");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    let seen = loop {
        if let Ok(text) = std::fs::read_to_string(&seen_file) {
            if !text.is_empty() {
                break text;
            }
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "RUSTUP_TOOLCHAIN not written by child"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    conn.kill_now().await;
    assert!(
        !seen.is_empty() && !seen.contains('/'),
        "Rust LSP spawn must pin a named RUSTUP_TOOLCHAIN, got {seen:?}"
    );
}

#[test]
fn test_file_uri_utf8_windows_drive_and_roundtrip_decoding() {
    // Non-ASCII UTF-8 bytes must be percent-encoded cleanly without u8 truncation,
    // and uri_to_path must decode %XX back to the original UTF-8 path.
    let dir = tempfile::tempdir().unwrap();
    let sub = dir.path().join("café 🦀 dir");
    std::fs::create_dir_all(&sub).unwrap();
    let file = sub.join("my file_é.rs");
    std::fs::write(&file, "fn main() {}\n").unwrap();

    let canon = std::fs::canonicalize(&file).unwrap();
    let uri = LspClient::file_uri(file.to_str().unwrap());
    assert!(uri.contains("%C3%A9"), "expected UTF-8 %C3%A9 in {uri}");
    assert!(
        uri.contains("%F0%9F%A6%80"),
        "expected 4-byte UTF-8 emoji encoding in {uri}"
    );
    assert!(uri.contains("my%20file_%C3%A9.rs"), "got {uri}");

    let decoded = LspClient::uri_to_path(&uri);
    let canon_expected = canon
        .display()
        .to_string()
        .strip_prefix(r"\\?\")
        .map(str::to_string)
        .unwrap_or_else(|| canon.display().to_string());
    assert_eq!(PathBuf::from(&decoded), PathBuf::from(&canon_expected));

    // Passing a `file://` URI with `..` or symlinks re-canonicalizes instead of
    // returning raw uncanonicalized text.
    let unnormalized_uri = format!(
        "{}/../caf%C3%A9%20%F0%9F%A6%80%20dir/my%20file_%C3%A9.rs",
        LspClient::file_uri(sub.to_str().unwrap())
    );
    assert_eq!(LspClient::file_uri(&unnormalized_uri), uri);

    // Windows drive-letter colon must stay unescaped (`C:`, never `C%3A`) and round-trip.
    let win_uri = LspClient::file_uri(r"C:\Users\dev\my project\main.rs");
    assert_eq!(win_uri, "file:///C:/Users/dev/my%20project/main.rs");
    assert_eq!(
        LspClient::uri_to_path(&win_uri),
        "C:/Users/dev/my project/main.rs"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn location_queries_reject_out_of_workspace_and_private_tree_locations() {
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();

    let allowed = dir.path().join("src/allowed.rs");
    std::fs::create_dir_all(allowed.parent().unwrap()).unwrap();
    std::fs::write(&allowed, "pub fn target() {}\n").unwrap();

    let private = dir.path().join(".claude/secret.rs");
    std::fs::create_dir_all(private.parent().unwrap()).unwrap();
    std::fs::write(&private, "pub fn target() {}\n").unwrap();

    let denied = dir.path().join(".env");
    std::fs::write(&denied, "API_KEY=secret\n").unwrap();

    let escaped = outside.path().join("outside.rs");
    std::fs::write(&escaped, "pub fn target() {}\n").unwrap();

    let client = LspClient::new(dir.path()).with_safety_config(crate::config::SafetyConfig {
        allowed_paths: vec![format!("{}/**", dir.path().display())],
        ..crate::config::SafetyConfig::default()
    });

    let raw_locs = vec![
        Location {
            file: std::fs::canonicalize(&allowed)
                .unwrap()
                .to_string_lossy()
                .to_string(),
            line: 0,
            column: 0,
        },
        Location {
            file: std::fs::canonicalize(&private)
                .unwrap()
                .to_string_lossy()
                .to_string(),
            line: 0,
            column: 0,
        },
        Location {
            file: std::fs::canonicalize(&denied)
                .unwrap()
                .to_string_lossy()
                .to_string(),
            line: 0,
            column: 0,
        },
        Location {
            file: std::fs::canonicalize(&escaped)
                .unwrap()
                .to_string_lossy()
                .to_string(),
            line: 0,
            column: 0,
        },
        Location {
            file: "/etc/passwd".to_string(),
            line: 0,
            column: 0,
        },
    ];

    let filtered = client.filter_trusted_locations(raw_locs);
    assert_eq!(filtered.len(), 1, "{filtered:?}");
    assert!(filtered[0].file.ends_with("src/allowed.rs"));
}

#[test]
fn uri_to_path_and_parse_locations_reject_remote_file_authorities() {
    assert_eq!(
        LspClient::uri_to_path("file://evil.host/src/main.rs"),
        "",
        "remote file:// authority must be rejected"
    );
    assert_eq!(
        LspClient::uri_to_path("FILE://evil.host/src/main.rs"),
        "",
        "case-varied remote file:// authority must be rejected"
    );
    assert_eq!(
        LspClient::uri_to_path("file://localhost/src/main.rs"),
        "/src/main.rs"
    );
    assert_eq!(
        LspClient::uri_to_path("file://LOCALHOST/src/main.rs"),
        "/src/main.rs"
    );

    let val = serde_json::json!([
        {
            "uri": "file://evil.host/src/main.rs",
            "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 4 } }
        },
        {
            "uri": "file://localhost/src/local.rs",
            "range": { "start": { "line": 1, "character": 2 }, "end": { "line": 1, "character": 6 } }
        },
        {
            "uri": "http://evil.host/src/main.rs",
            "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 4 } }
        }
    ]);
    let (locs, dropped) = LspClient::parse_locations(&val).unwrap();
    assert_eq!(locs.len(), 1, "{locs:?}");
    assert_eq!(dropped, 2);
    assert_eq!(locs[0].file, "/src/local.rs");

    // Single invalid location object and malformed array elements also count as dropped.
    let single_remote = serde_json::json!({
        "uri": "file://evil.host/src/main.rs",
        "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 4 } }
    });
    let (single_locs, single_dropped) = LspClient::parse_locations(&single_remote).unwrap();
    assert!(single_locs.is_empty());
    assert_eq!(single_dropped, 1);

    let malformed_range = serde_json::json!([
        { "uri": "file:///src/local.rs" },
        { "uri": "https://example.com/a.rs", "range": { "start": { "line": 0, "character": 0 } } }
    ]);
    let (mal_locs, mal_dropped) = LspClient::parse_locations(&malformed_range).unwrap();
    assert!(mal_locs.is_empty());
    assert_eq!(mal_dropped, 2);
}

#[test]
fn parse_hover_counts_dropped_array_parts_and_unparseable_non_null_contents() {
    assert_eq!(LspClient::parse_hover(&Value::Null), (None, 0));
    assert_eq!(
        LspClient::parse_hover(&serde_json::json!({ "contents": [] })),
        (None, 0)
    );
    assert_eq!(
        LspClient::parse_hover(&serde_json::json!({ "contents": "fn ok()" })),
        (Some("fn ok()".to_string()), 0)
    );
    assert_eq!(
        LspClient::parse_hover(&serde_json::json!({
            "contents": { "kind": "markdown", "value": "```rust\nfn ok()\n```" }
        })),
        (Some("```rust\nfn ok()\n```".to_string()), 0)
    );
    assert_eq!(
        LspClient::parse_hover(&serde_json::json!({
            "contents": ["fn ok()", 123, { "language": "rust" }]
        })),
        (Some("fn ok()".to_string()), 2)
    );
    assert_eq!(
        LspClient::parse_hover(&serde_json::json!({
            "contents": [42, { "kind": "markdown" }]
        })),
        (None, 2)
    );
    assert_eq!(
        LspClient::parse_hover(&serde_json::json!({
            "contents": { "kind": "markdown" }
        })),
        (None, 1)
    );
}

#[cfg(unix)]
#[test]
fn filter_trusted_locations_and_workspace_symbols_enforce_relative_denied_paths() {
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();

    let allowed = dir.path().join("src/allowed.rs");
    let secret = dir.path().join("src/secret.rs");
    let private = dir.path().join(".claude/private.rs");
    let escaped = outside.path().join("outside.rs");
    std::fs::create_dir_all(allowed.parent().unwrap()).unwrap();
    std::fs::create_dir_all(private.parent().unwrap()).unwrap();
    std::fs::write(&allowed, "pub fn allowed_fn() {}\n").unwrap();
    std::fs::write(&secret, "pub fn secret_fn() {}\n").unwrap();
    std::fs::write(&private, "pub fn private_fn() {}\n").unwrap();
    std::fs::write(&escaped, "pub fn escaped_fn() {}\n").unwrap();

    let mut safety = crate::config::SafetyConfig {
        allowed_paths: vec![format!("{}/**", dir.path().display())],
        ..crate::config::SafetyConfig::default()
    };
    safety.denied_paths.push("src/secret.rs".to_string());
    let client = LspClient::new(dir.path()).with_safety_config(safety);

    // Relative `denied_paths` entry (`src/secret.rs`) must be enforced even though
    // `dir.path()` is not the process cwd.
    let raw_locs = vec![
        Location {
            file: std::fs::canonicalize(&allowed)
                .unwrap()
                .to_string_lossy()
                .to_string(),
            line: 0,
            column: 0,
        },
        Location {
            file: std::fs::canonicalize(&secret)
                .unwrap()
                .to_string_lossy()
                .to_string(),
            line: 0,
            column: 0,
        },
    ];
    let filtered = client.filter_trusted_locations(raw_locs);
    assert_eq!(filtered.len(), 1, "{filtered:?}");
    assert!(filtered[0].file.ends_with("src/allowed.rs"));

    // `workspace/symbol` SymbolInformation responses must be filtered through
    // `filter_trusted_locations`, rejecting denied, private, remote-host, outside,
    // and location-less entries.
    let ws_response = serde_json::json!([
        {
            "name": "allowed_fn",
            "kind": 12,
            "location": {
                "uri": LspClient::file_uri(allowed.to_str().unwrap()),
                "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 10 } }
            }
        },
        {
            "name": "secret_fn",
            "kind": 12,
            "location": {
                "uri": LspClient::file_uri(secret.to_str().unwrap()),
                "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 9 } }
            }
        },
        {
            "name": "private_fn",
            "kind": 12,
            "location": {
                "uri": LspClient::file_uri(private.to_str().unwrap()),
                "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 10 } }
            }
        },
        {
            "name": "escaped_fn",
            "kind": 12,
            "location": {
                "uri": LspClient::file_uri(escaped.to_str().unwrap()),
                "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 10 } }
            }
        },
        {
            "name": "remote_fn",
            "kind": 12,
            "location": {
                "uri": "file://evil.host/src/allowed.rs",
                "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 9 } }
            }
        },
        {
            "name": "locationless_fn",
            "kind": 12
        }
    ]);
    let parsed = LspClient::parse_symbols_with_locations(&ws_response).unwrap();
    let (trusted, dropped) = client.filter_trusted_symbols_counted(parsed, true);
    assert_eq!(trusted.len(), 1, "{trusted:?}");
    assert_eq!(trusted[0].name, "allowed_fn");
    assert_eq!(
        dropped, 5,
        "all 5 untrusted/locationless symbols must be counted as dropped"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn lsp_queries_normalize_file_uris_before_language_detection_and_reject_remote_hosts() {
    let dir = tempfile::tempdir().unwrap();
    let client = LspClient::new(dir.path()).with_server_candidates(
        Language::Rust,
        vec![("selfware-no-such-lsp-binary-xyz".to_string(), vec![])],
    );

    // Remote `file://evil.host/...` authority must fail language detection before spawning.
    for err in [
        client
            .find_references("file://evil.host/src/main.rs", 0, 0)
            .await
            .unwrap_err(),
        client
            .document_symbols("file://evil.host/src/main.rs")
            .await
            .unwrap_err(),
        client
            .hover("file://evil.host/src/main.rs", 0, 0)
            .await
            .unwrap_err(),
        client
            .diagnostics("file://evil.host/src/main.rs")
            .await
            .unwrap_err(),
    ] {
        assert!(
            format!("{err:#}").contains("Cannot detect language"),
            "expected remote URI rejection before spawn, got: {err:#}"
        );
    }

    // Percent-encoded local `file://` URI with encoded extension/spaces must decode
    // before `Language::from_path` so language detection succeeds.
    let encoded_uri = "file:///tmp/my%20project/lib%2Ers";
    for err in [
        client.find_references(encoded_uri, 0, 0).await.unwrap_err(),
        client.document_symbols(encoded_uri).await.unwrap_err(),
        client.hover(encoded_uri, 0, 0).await.unwrap_err(),
        client.diagnostics(encoded_uri).await.unwrap_err(),
    ] {
        assert!(
            format!("{err:#}").contains("No LSP server available for Rust"),
            "expected Rust language detection after URI decoding, got: {err:#}"
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn spawn_kills_and_reaps_child_when_resource_registry_persist_fails() {
    use crate::resources::driver::{probe_pid, process_start_time};
    use crate::resources::Probe;

    let dir = tempfile::tempdir().unwrap();
    let blocker = dir.path().join("not-a-directory");
    std::fs::write(&blocker, b"blocker").unwrap();
    let failing_registry =
        crate::resources::ResourceRegistry::at_path(blocker.join("resources.json"));

    let pid_file = dir.path().join("lsp.pid");
    let script = format!("echo $$ > '{}'; exec sleep 30", pid_file.display());
    let err = LspServerConnection::spawn_with_registry(
        "sh",
        &["-c".to_string(), script],
        dir.path(),
        Language::Rust,
        &failing_registry,
    )
    .await
    .err()
    .expect("spawn must fail when resource registry persist fails");

    assert!(
        format!("{err:#}").contains("Failed to persist LSP session resource"),
        "unexpected error: {err:#}"
    );
    assert!(failing_registry.unreleased().is_empty());

    if let Ok(text) = std::fs::read_to_string(&pid_file) {
        if let Ok(pid) = text.trim().parse::<u32>() {
            let start = process_start_time(pid);
            let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
            loop {
                if matches!(probe_pid(pid, start), Probe::Gone) {
                    break;
                }
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "untracked LSP child {pid} survived registry persist failure"
                );
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
    }
}

#[cfg(unix)]
fn mock_lsp_server_candidates(
    definition_result: &str,
    workspace_symbol_result: &str,
    fail_workspace_symbol: bool,
) -> Vec<(String, Vec<String>)> {
    let ws_branch = if fail_workspace_symbol {
        "exit 2".to_string()
    } else {
        format!("reply \"$req_id\" '{}'", workspace_symbol_result)
    };
    let script = format!(
        r#"reply() {{
  resp=$(printf '{{"jsonrpc":"2.0","id":%s,"result":%s}}' "$1" "$2")
  printf 'Content-Length: %d\r\n\r\n%s' "${{#resp}}" "$resp"
}}
cr=$(printf '\r')
len=0
while IFS= read -r line; do
  line=${{line%"$cr"}}
  case "$line" in
    Content-Length:*) len=${{line#Content-Length: }} ;;
    "")
      body=$(dd bs=1 count="$len" 2>/dev/null)
      req_id=$(printf '%s' "$body" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
      case "$body" in
        *'"method":"initialize"'*) reply "$req_id" '{{"capabilities":{{}}}}' ;;
        *'"method":"textDocument/definition"'*) reply "$req_id" '{definition_result}' ;;
        *'"method":"textDocument/implementation"'*) reply "$req_id" 'null' ;;
        *'"method":"textDocument/hover"'*) reply "$req_id" 'null' ;;
        *'"method":"workspace/symbol"'*) {ws_branch} ;;
        *'"method":"shutdown"'*) reply "$req_id" 'null'; exit 0 ;;
      esac
      ;;
  esac
done"#,
    );
    vec![("sh".to_string(), vec!["-c".to_string(), script])]
}

#[cfg(unix)]
#[tokio::test]
async fn lsp_unverified_open_trust_truncation_and_multi_server_workspace_symbol_merge() {
    let dir = tempfile::tempdir().unwrap();
    let rs_file = dir.path().join("src/lib.rs");
    let py_file = dir.path().join("app.py");
    let go_file = dir.path().join("main.go");
    std::fs::create_dir_all(rs_file.parent().unwrap()).unwrap();
    std::fs::write(&rs_file, "pub fn rust_sym() {}\n").unwrap();
    std::fs::write(&py_file, "def py_sym():\n    pass\n").unwrap();

    let rs_uri = LspClient::file_uri(rs_file.to_str().unwrap());
    let py_uri = LspClient::file_uri(py_file.to_str().unwrap());

    // 1. S5-6: Empty post-didOpen outcomes without progress/diagnostics settling
    // must mark `unverified_open = true` on goto_definition, goto_implementation, and hover.
    let unverified_client = LspClient::new(dir.path())
        .with_indexing_wait(Duration::from_millis(30))
        .with_server_candidates(
            Language::Rust,
            mock_lsp_server_candidates("null", "[]", false),
        );

    let def_outcome = unverified_client
        .goto_definition(rs_file.to_str().unwrap(), 0, 0)
        .await
        .unwrap();
    assert!(def_outcome.value.is_empty());
    assert!(def_outcome.unverified_open);
    assert!(!def_outcome.truncated);

    let impl_outcome = unverified_client
        .goto_implementation(rs_file.to_str().unwrap(), 0, 0)
        .await
        .unwrap();
    assert!(impl_outcome.value.is_empty());
    assert!(impl_outcome.unverified_open);

    unverified_client
        .did_open(rs_file.to_str().unwrap(), "pub fn rust_sym() {}\n")
        .await
        .unwrap();
    let hover_outcome = unverified_client
        .hover(rs_file.to_str().unwrap(), 0, 0)
        .await
        .unwrap();
    assert!(hover_outcome.value.is_none());
    assert!(hover_outcome.unverified_open);
    let _ = unverified_client.shutdown().await;

    // 2. S5-8 + S5-7: Untrusted locations set `truncated = true`, and `workspace_symbol`
    // queries all active servers deterministically (merging symbols and marking `truncated`
    // when a secondary connection fails).
    let rs_ws_json = format!(
        r#"[{{"name":"rust_sym","kind":12,"location":{{"uri":"{rs_uri}","range":{{"start":{{"line":0,"character":0}},"end":{{"line":0,"character":8}}}}}}}}]"#
    );
    let py_ws_json = format!(
        r#"[{{"name":"py_sym","kind":12,"location":{{"uri":"{py_uri}","range":{{"start":{{"line":0,"character":0}},"end":{{"line":0,"character":6}}}}}}}}]"#
    );
    let untrusted_def_json = r#"[{"uri":"file:///etc/passwd","range":{"start":{"line":0,"character":0},"end":{"line":0,"character":4}}}]"#;

    let multi_client = LspClient::new(dir.path())
        .with_indexing_wait(Duration::from_millis(30))
        .with_safety_config(crate::config::SafetyConfig {
            allowed_paths: vec![format!("{}/**", dir.path().display())],
            ..crate::config::SafetyConfig::default()
        })
        .with_server_candidates(
            Language::Rust,
            mock_lsp_server_candidates(untrusted_def_json, &rs_ws_json, false),
        )
        .with_server_candidates(
            Language::Python,
            mock_lsp_server_candidates("null", &py_ws_json, false),
        )
        .with_server_candidates(Language::Go, mock_lsp_server_candidates("null", "[]", true));

    let filtered_def = multi_client
        .goto_definition(rs_file.to_str().unwrap(), 0, 0)
        .await
        .unwrap();
    assert!(filtered_def.value.is_empty());
    assert!(
        filtered_def.truncated,
        "dropping untrusted locations must mark the outcome truncated"
    );

    // Without manually calling `did_open` on `py_file`, `workspace_symbol` must
    // discover Python in the workspace, start its server, and merge both results
    // even though the already-running Rust server returned a hit (`S5-5`).
    let merged_ws = multi_client.workspace_symbol("sym").await.unwrap();
    let names: Vec<&str> = merged_ws.value.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, vec!["rust_sym", "py_sym"]);
    assert!(!merged_ws.truncated);

    // Add a Go file whose configured server errors on `workspace/symbol`:
    // automatic discovery must query Go and set `truncated = true`.
    std::fs::write(&go_file, "package main\n").unwrap();
    let partial_ws = multi_client.workspace_symbol("sym").await.unwrap();
    let partial_names: Vec<&str> = partial_ws.value.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(partial_names, vec!["rust_sym", "py_sym"]);
    assert!(
        partial_ws.truncated,
        "partial multi-server workspace/symbol must set truncated when one server fails"
    );
    let _ = multi_client.shutdown().await;
}

#[cfg(unix)]
#[tokio::test]
async fn workspace_progress_or_quiescent_does_not_settle_unacknowledged_uri_until_uri_diagnostics()
{
    let dir = tempfile::tempdir().unwrap();
    let a_rs = dir.path().join("src/a.rs");
    let b_rs = dir.path().join("src/b.rs");
    std::fs::create_dir_all(a_rs.parent().unwrap()).unwrap();
    std::fs::write(&a_rs, "pub fn alpha() {}\n").unwrap();
    std::fs::write(&b_rs, "pub fn beta() {}\n").unwrap();
    let a_uri = LspClient::file_uri(a_rs.to_str().unwrap());

    // Mock server emits a completed `$/progress` stream AND `quiescent: true`
    // during `initialize`, plus `publishDiagnostics` ONLY for `a.rs` when `a.rs`
    // is opened — never acknowledging `b.rs`.
    let script = format!(
        r#"send_msg() {{
  printf 'Content-Length: %d\r\n\r\n%s' "${{#1}}" "$1"
}}
reply() {{
  send_msg "$(printf '{{"jsonrpc":"2.0","id":%s,"result":%s}}' "$1" "$2")"
}}
cr=$(printf '\r')
len=0
while IFS= read -r line; do
  line=${{line%"$cr"}}
  case "$line" in
    Content-Length:*) len=${{line#Content-Length: }} ;;
    "")
      body=$(dd bs=1 count="$len" 2>/dev/null)
      req_id=$(printf '%s' "$body" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
      case "$body" in
        *'"method":"initialize"'*)
          reply "$req_id" '{{"capabilities":{{}}}}'
          send_msg '{{"jsonrpc":"2.0","method":"$/progress","params":{{"token":"boot","value":{{"kind":"begin","title":"Boot"}}}}}}'
          send_msg '{{"jsonrpc":"2.0","method":"$/progress","params":{{"token":"boot","value":{{"kind":"end"}}}}}}'
          send_msg '{{"jsonrpc":"2.0","method":"experimental/serverStatus","params":{{"quiescent":true}}}}'
          ;;
        *'"method":"textDocument/didOpen"'*)
          case "$body" in
            *"{a_uri}"*)
              send_msg '{{"jsonrpc":"2.0","method":"textDocument/publishDiagnostics","params":{{"uri":"{a_uri}","diagnostics":[]}}}}'
              ;;
          esac
          ;;
        *'"method":"textDocument/definition"'*) reply "$req_id" 'null' ;;
        *'"method":"textDocument/references"'*) reply "$req_id" '[]' ;;
        *'"method":"textDocument/documentSymbol"'*) reply "$req_id" '[]' ;;
        *'"method":"textDocument/hover"'*) reply "$req_id" 'null' ;;
        *'"method":"shutdown"'*) reply "$req_id" 'null'; exit 0 ;;
      esac
      ;;
  esac
done"#
    );

    let client = LspClient::new(dir.path())
        .with_indexing_wait(Duration::from_millis(60))
        .with_server_candidates(
            Language::Rust,
            vec![("sh".to_string(), vec!["-c".to_string(), script])],
        );

    // `a.rs` receives per-URI `publishDiagnostics` after `didOpen`, so empty
    // definition is genuinely settled (`unverified_open == false`).
    let a_def = client
        .goto_definition(a_rs.to_str().unwrap(), 0, 0)
        .await
        .unwrap();
    assert!(a_def.value.is_empty());
    assert!(
        !a_def.unverified_open,
        "URI with post-open publishDiagnostics must settle: {a_def:?}"
    );

    // `b.rs` has NO per-URI `publishDiagnostics`: prior workspace progress and
    // `quiescent: true` must NOT settle `b.rs` (`S5-4`).
    let b_def = client
        .goto_definition(b_rs.to_str().unwrap(), 0, 0)
        .await
        .unwrap();
    assert!(b_def.value.is_empty());
    assert!(
        b_def.unverified_open,
        "workspace progress/quiescent must not settle unacknowledged b.rs: {b_def:?}"
    );

    client
        .did_open(b_rs.to_str().unwrap(), "pub fn beta() {}\n")
        .await
        .unwrap();
    let b_refs = client
        .find_references(b_rs.to_str().unwrap(), 0, 0)
        .await
        .unwrap();
    assert!(b_refs.unverified_open, "{b_refs:?}");
    let b_syms = client
        .document_symbols(b_rs.to_str().unwrap())
        .await
        .unwrap();
    assert!(b_syms.unverified_open, "{b_syms:?}");
    let b_hover = client.hover(b_rs.to_str().unwrap(), 0, 0).await.unwrap();
    assert!(b_hover.unverified_open, "{b_hover:?}");

    let _ = client.shutdown().await;
}
