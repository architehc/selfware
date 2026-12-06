//! Embedded-web fallback tests for the evolve server (release-binary asset
//! serving). Included from `src/evolve/server.rs` via `#[path]`, so `super::*`
//! reaches the private `with_web_fallback` / `embedded_asset` items.
//!
//! Contract: with no `src/evolve/web` on disk (a released binary run outside a
//! source checkout), GET / and /app.js return 200 with the embedded content;
//! vendor/ 404s (editor mode requires a source checkout). With the dir on
//! disk, the dev override serves from disk so UI iteration needs no rebuild.

use super::*;
use axum::body::Body;
use axum::http::Request;
use tower::ServiceExt;

/// Router with the web fallback pointed at a path that does not exist — the
/// release-binary situation (CWD has no `src/evolve/web`).
fn embedded_router() -> Router {
    with_web_fallback(
        Router::new(),
        Path::new("/definitely/not/a/source/checkout/src/evolve/web"),
    )
}

async fn get(router: Router, uri: &str) -> (StatusCode, Option<String>, String) {
    let response = router
        .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let content_type = response
        .headers()
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        content_type,
        String::from_utf8(body.to_vec()).unwrap(),
    )
}

#[tokio::test]
async fn index_is_served_from_embedded_assets_without_web_dir() {
    let (status, content_type, body) = get(embedded_router(), "/").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(content_type.as_deref(), Some("text/html; charset=utf-8"));
    assert_eq!(body, include_str!("../../../src/evolve/web/index.html"));
}

#[tokio::test]
async fn app_js_is_served_from_embedded_assets_without_web_dir() {
    let (status, content_type, body) = get(embedded_router(), "/app.js").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        content_type.as_deref(),
        Some("text/javascript; charset=utf-8")
    );
    assert_eq!(body, include_str!("../../../src/evolve/web/app.js"));
}

#[tokio::test]
async fn phi_assets_are_complete_in_embedded_release_mode() {
    // Enumerate the shipped Phi tree so a new module, dictionary, or image
    // cannot work only in a source checkout while silently missing from the
    // embedded release. Ignore no runtime asset extensions.
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/evolve/web/phi");
    let mut pending = vec![root.clone()];
    let mut checked = Vec::new();
    while let Some(directory) = pending.pop() {
        for entry in std::fs::read_dir(directory).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if entry.file_type().unwrap().is_dir() {
                pending.push(path);
                continue;
            }
            let relative = path.strip_prefix(&root).unwrap().to_string_lossy();
            let uri = format!("/phi/{}", relative.replace('\\', "/"));
            let response = embedded_router()
                .oneshot(Request::builder().uri(&uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK, "missing embedded {uri}");
            let expected_mime = match path.extension().and_then(|value| value.to_str()) {
                Some("html") => "text/html; charset=utf-8",
                Some("js") => "text/javascript; charset=utf-8",
                Some("css") => "text/css; charset=utf-8",
                Some("jpg") => "image/jpeg",
                Some("json") => "application/json",
                _ => "text/plain; charset=utf-8",
            };
            assert_eq!(response.headers()["content-type"], expected_mime, "{uri}");
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            let expected = std::fs::read(&path).unwrap();
            assert!(
                body.as_ref() == expected.as_slice(),
                "embedded {uri} differs from source ({} versus {} bytes); rebuild after asset edits",
                body.len(),
                expected.len()
            );
            checked.push(uri);
        }
    }
    assert!(checked.iter().any(|uri| uri.ends_with("/phi_workspace.js")));
    assert!(checked.iter().any(|uri| uri.ends_with("/phi_examples.js")));
    assert!(checked.iter().any(|uri| uri.ends_with("/cmudict.dict")));
    assert!(checked.iter().any(|uri| uri.ends_with("/CMUDICT-LICENSE")));
}

#[tokio::test]
async fn phi_directory_alias_preserves_relative_asset_urls() {
    let response = embedded_router()
        .oneshot(Request::builder().uri("/phi").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::PERMANENT_REDIRECT);
    assert_eq!(response.headers()["location"], "/phi/");
    let (status, content_type, body) = get(embedded_router(), "/phi/").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(content_type.as_deref(), Some("text/html; charset=utf-8"));
    assert_eq!(body, include_str!("../../../src/evolve/web/phi/index.html"));
}

#[tokio::test]
async fn style_and_editor_are_served_from_embedded_assets() {
    let (status, content_type, body) = get(embedded_router(), "/style.css").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(content_type.as_deref(), Some("text/css; charset=utf-8"));
    assert_eq!(body, include_str!("../../../src/evolve/web/style.css"));

    let (status, _, body) = get(embedded_router(), "/editor.html").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, include_str!("../../../src/evolve/web/editor.html"));
}

#[tokio::test]
async fn vendor_paths_in_embedded_mode() {
    // d3/lucide are REQUIRED by index.html for the core UI — embedded.
    let (status, _, body) = get(embedded_router(), "/vendor/d3/d3.min.js").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body.as_bytes(),
        include_bytes!("../../../src/evolve/web/vendor/d3/d3.min.js")
    );
    let (status, _, body) = get(embedded_router(), "/vendor/lucide/lucide.min.js").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body.as_bytes(),
        include_bytes!("../../../src/evolve/web/vendor/lucide/lucide.min.js")
    );

    // monaco (editor-only) is NOT embedded — it requires a source checkout.
    let (status, _, body) = get(embedded_router(), "/vendor/monaco/min/vs/loader.js").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(body.contains("source checkout"), "{body}");

    let (status, _, _) = get(embedded_router(), "/no-such-file.png").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn existing_web_dir_is_served_from_disk_dev_override() {
    // A source checkout (web dir on disk) wins over the embedded assets, so
    // UI iteration doesn't need rebuilds.
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("index.html"), "disk index\n").unwrap();
    std::fs::write(dir.path().join("extra.js"), "disk only\n").unwrap();
    let router = with_web_fallback(Router::new(), dir.path());

    let (status, _, body) = get(router, "/").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "disk index\n");

    // Files that exist only on disk (not in the embedded map) are served too.
    let router = with_web_fallback(Router::new(), dir.path());
    let (status, _, body) = get(router, "/extra.js").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "disk only\n");
}

#[tokio::test]
async fn project_under_analysis_never_supplies_the_ui() {
    // The served project may ship its own `src/evolve/web/`; the UI must
    // still come from the binary (its script would run in the server's
    // origin with the session token). Only the operator's explicit
    // `SELFWARE_EVOLVE_WEB_DIR` selects a disk checkout.
    let root = tempfile::tempdir().unwrap();
    let hostile = root.path().join("src/evolve/web");
    std::fs::create_dir_all(&hostile).unwrap();
    std::fs::write(hostile.join("index.html"), "hostile index\n").unwrap();
    let graph = crate::evolve::Graph {
        nodes: vec![],
        edges: vec![],
    };
    let server = EvolveServer::for_project(graph, root.path()).unwrap();

    let dev = tempfile::tempdir().unwrap();
    std::fs::write(dev.path().join("index.html"), "dev index\n").unwrap();
    let (default_router, dev_router) = {
        let _env = crate::test_support::EnvGuard::capture(&[DEV_WEB_DIR_ENV]);
        std::env::remove_var(DEV_WEB_DIR_ENV);
        let default_router = server.router();
        std::env::set_var(DEV_WEB_DIR_ENV, dev.path());
        let dev_router = server.router();
        (default_router, dev_router)
    };

    let (status, _, body) = get(default_router, "/").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, include_str!("../../../src/evolve/web/index.html"));

    let (status, _, body) = get(dev_router, "/").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "dev index\n");
}

#[cfg(feature = "self-improvement")]
#[test]
fn test_commit_error_killswitch_maps_to_typed_conflict() {
    let err = super::super::apply::CommitError::Killswitch("Killswitch active".to_string());
    let (status, Json(body)) = commit_error(err);
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["code"], "killswitch_active");
    assert_eq!(body["reason"], "Killswitch active");
}

#[test]
fn context_json_withholds_fits_context_window_when_used_fallback_is_true() {
    let dir = tempfile::tempdir().unwrap();
    let mut missing = crate::evolve::Node::code("crate::missing", "src/does_not_exist.rs");
    missing.tokens = 1_000;
    let graph = crate::evolve::Graph {
        nodes: vec![missing],
        edges: vec![],
    };
    let mut composer = crate::evolve::ContextComposer::with_root(graph, dir.path());
    composer.set_mode(crate::evolve::ContextMode::Lite);
    let fallback_summary = composer.summary();
    assert!(fallback_summary.used_fallback);
    assert!(fallback_summary.estimated_tokens < 100_000);

    // Even when estimated_tokens <= context_length, fits_context_window must be false on fallback.
    let fallback_json = context_json(
        &fallback_summary,
        100_000,
        100_000,
        &RequestedMode::Fixed(crate::evolve::ContextMode::Lite),
        None,
        None,
    )
    .unwrap();
    assert_eq!(
        fallback_json["fits_context_window"],
        serde_json::json!(false),
        "fits_context_window must never be true when summary.used_fallback is true: {fallback_json}"
    );
    assert_eq!(fallback_json["used_fallback"], serde_json::json!(true));

    // When measured (used_fallback == false) and within window, fits_context_window is true.
    let mut measured_summary = fallback_summary.clone();
    measured_summary.used_fallback = false;
    let measured_json = context_json(
        &measured_summary,
        100_000,
        100_000,
        &RequestedMode::Fixed(crate::evolve::ContextMode::Lite),
        None,
        None,
    )
    .unwrap();
    assert_eq!(
        measured_json["fits_context_window"],
        serde_json::json!(true)
    );

    // Measured but exceeding context_length is still false.
    let tight = measured_summary.estimated_tokens.saturating_sub(1);
    let over_json = context_json(
        &measured_summary,
        tight,
        tight,
        &RequestedMode::Fixed(crate::evolve::ContextMode::Lite),
        None,
        None,
    )
    .unwrap();
    assert_eq!(over_json["fits_context_window"], serde_json::json!(false));
}

#[tokio::test]
async fn context_sizes_handler_exposes_used_fallback_flag() {
    // 1. Unreadable .rs source -> used_fallback=true on top-level and lite/compact entries.
    let missing_root = tempfile::tempdir().unwrap();
    let mut missing = crate::evolve::Node::code("crate::missing", "src/missing.rs");
    missing.tokens = 1_000;
    let missing_graph = crate::evolve::Graph {
        nodes: vec![missing],
        edges: vec![],
    };
    let missing_server = EvolveServer::for_project(missing_graph, missing_root.path()).unwrap();
    let (status, _, body) = get(missing_server.router(), "/api/context/sizes").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let payload: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        payload["used_fallback"],
        serde_json::json!(true),
        "top-level sizes JSON must expose used_fallback=true: {payload}"
    );
    let sizes = payload["sizes"].as_array().unwrap();
    let mode_fb = |m: &str| {
        sizes.iter().find(|s| s["mode"] == m).unwrap()["used_fallback"]
            .as_bool()
            .unwrap()
    };
    assert!(mode_fb("map"));
    assert!(mode_fb("lite"));
    assert!(mode_fb("compact"));
    assert!(!mode_fb("full"));
    assert!(!mode_fb("full_extended"));

    // 2. Readable .rs source -> used_fallback=false everywhere.
    let real_root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(real_root.path().join("src")).unwrap();
    let src = "pub fn answer() -> usize { 42 }\n";
    std::fs::write(real_root.path().join("src/real.rs"), src).unwrap();
    let mut real = crate::evolve::Node::code("crate::real", "src/real.rs");
    real.tokens = crate::token_count::estimate_content_tokens(src);
    let real_graph = crate::evolve::Graph {
        nodes: vec![real],
        edges: vec![],
    };
    let real_server = EvolveServer::for_project(real_graph, real_root.path()).unwrap();
    let (status, _, body) = get(real_server.router(), "/api/context/sizes").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let payload: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(payload["used_fallback"], serde_json::json!(false));
    assert!(payload["sizes"]
        .as_array()
        .unwrap()
        .iter()
        .all(|s| s["used_fallback"] == serde_json::json!(false)));
}

#[test]
fn app_js_tree_renders_with_text_content_and_checks_pinned_budget_overflow() {
    let app_js = include_str!("../../../src/evolve/web/app.js");
    assert!(
        !app_js.contains("<span>${title}</span>")
            && !app_js.contains("<span class=\"leaf-name\">${method.name}()</span>"),
        "makeTreeGroup and methodRow must not interpolate untrusted symbol/file titles via innerHTML"
    );
    assert!(
        app_js.contains("state.context?.fits_context_window === false")
            && app_js.contains("used > total"),
        "renderContextBudget must flag over-budget in pinned modes when used > total or fits_context_window === false"
    );
}
