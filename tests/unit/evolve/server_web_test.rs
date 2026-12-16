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
                Some("png") => "image/png",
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

#[test]
fn app_js_render_context_budget_surfaces_over_budget_before_zero_budget_hide() {
    let app_js = include_str!("../../../src/evolve/web/app.js");
    let start = app_js
        .find("function renderContextBudget()")
        .expect("renderContextBudget definition");
    let rest = &app_js[start..];
    let end = rest
        .find("\nfunction renderContextInspector()")
        .expect("renderContextInspector boundary");
    let fn_body = &rest[..end];

    let over_pos = fn_body
        .find("const over =")
        .expect("renderContextBudget must compute `over`");
    let hide_pos = fn_body
        .find("bar.setAttribute('aria-hidden', 'true')")
        .expect("renderContextBudget hide branch");
    assert!(
        over_pos < hide_pos,
        "renderContextBudget must evaluate over-budget conditions BEFORE hiding when total <= 0:\n{fn_body}"
    );
    assert!(
        fn_body.contains("autoFit?.fits === false")
            && fn_body.contains("state.context?.fits_context_window === false")
            && fn_body.contains("Number(state.context?.overflow_tokens) > 0")
            && fn_body.contains("Number.isFinite(used) && Number.isFinite(total) && used > total"),
        "renderContextBudget must check all four non-fit / overflow conditions before hiding:\n{fn_body}"
    );
    assert!(
        fn_body.contains("if (!over && !hasPositiveScale)")
            && fn_body.contains("bar.removeAttribute('aria-hidden')")
            && fn_body.contains("fill.classList.toggle('over', over)")
            && fn_body.contains("bar.classList.toggle('over', over)"),
        "renderContextBudget must stay visible, remove aria-hidden, and set .over even when usable/total budget is 0:\n{fn_body}"
    );
}

#[tokio::test]
async fn auto_context_uses_usable_budget_ceiling_and_tight_evidence_budget_has_no_floor() {
    // 1. G6-1: Auto mode `fits_context_window` and `overflow_tokens` must compare against
    // the usable fit ceiling (4300 on 8192 window, 2048 reserve, 0.70 ratio), not raw 8192.
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("src")).unwrap();
    let big_doc = (0..180)
        .map(|i| format!("/// Detailed module doc line {i} for map token sizing.\npub fn api_symbol_{i:03}(arg: usize) -> usize {{ arg + {i} }}\n"))
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(dir.path().join("src/big.rs"), &big_doc).unwrap();
    let mut node = crate::evolve::Node::code("crate::big", "src/big.rs");
    node.tokens = crate::token_count::estimate_content_tokens(&big_doc);
    let graph = crate::evolve::Graph {
        nodes: vec![node],
        edges: vec![],
    };

    let mut composer = crate::evolve::ContextComposer::with_root(graph.clone(), dir.path());
    composer.set_mode(crate::evolve::ContextMode::Map);
    let summary = composer.summary();
    let synthetic_fit = crate::evolve::FitOutcome {
        mode: crate::evolve::ContextMode::Map,
        measured_tokens: 5_000,
        used_fallback: false,
        budget_tokens: 4_300,
        fits: false,
    };
    let auto_json = context_json(
        &summary,
        8_192,
        4_300,
        &RequestedMode::Auto,
        Some(&synthetic_fit),
        None,
    )
    .unwrap();
    assert_eq!(auto_json["auto_fit"]["fits"], serde_json::json!(false));
    assert_eq!(
        auto_json["fits_context_window"],
        serde_json::json!(false),
        "Auto mode must not report fits_context_window=true when measured 5000 > usable 4300: {auto_json}"
    );
    assert_eq!(auto_json["overflow_tokens"], serde_json::json!(700));

    // Also verify `/api/context` Map overwrite when Auto selects Map over a tight usable budget.
    let tight_auto_cfg = Config {
        context_length: 400,
        max_tokens: 100,
        context_fit_ratio: 0.5,
        context_mode: "auto".to_string(),
        ..Default::default()
    };
    let tight_auto_server =
        EvolveServer::with_config(graph.clone(), dir.path(), &tight_auto_cfg).unwrap();
    let (status, _, ctx_body) = get(tight_auto_server.router(), "/api/context").await;
    assert_eq!(status, StatusCode::OK, "{ctx_body}");
    let ctx_val: serde_json::Value = serde_json::from_str(&ctx_body).unwrap();
    if ctx_val["auto_fit"]["fits"] == serde_json::json!(false) {
        assert_eq!(
            ctx_val["fits_context_window"],
            serde_json::json!(false),
            "/api/context Map overwrite must report fits_context_window=false when auto_fit.fits is false: {ctx_val}"
        );
    }

    // 2. G6-4: On a 300-token window, `evidence_token_budget` must be 0 (no `.max(256)` floor),
    // and selecting evidence from a 200-token document must report `complete == false`.
    let tiny_cfg = Config {
        context_length: 300,
        max_tokens: 256,
        ..Default::default()
    };
    let tiny_server = EvolveServer::with_config(graph, dir.path(), &tiny_cfg).unwrap();
    assert_eq!(
        tiny_server.evidence_token_budget, 0,
        "300-token window must not inflate evidence_token_budget to 256"
    );
    let doc_snap = tiny_server.ide.read_document("src/big.rs").unwrap();
    let tiny_ctx = tiny_server.context_summary().unwrap();
    let selection = select_review_evidence(
        &tiny_server,
        &tiny_ctx,
        doc_snap,
        ReviewScope::SelectedDocument,
    )
    .unwrap();
    assert!(
        !selection.complete,
        "200+ token document on 300-token window must never claim evidence complete"
    );

    // 3. G6-S2: `app.js` only claims "smallest tier" when `resolvedMode === 'map'`.
    let app_js = include_str!("../../../src/evolve/web/app.js");
    assert!(
        app_js.contains("if (resolvedMode === 'map')")
            && app_js.contains("unverified fallback, using ${tierLabel} tier"),
        "renderContextBudget must derive overSuffix from resolvedMode"
    );
}

#[tokio::test]
async fn measured_review_framing_overhead_eliminates_512_pad_and_single_subtracts_budget() {
    let expected_framing = crate::api::estimate_request_message_tokens(
        &super::super::assistant::build_review_messages("", &[], None).unwrap(),
        crate::api::ThinkingMode::Disabled,
    );
    let actual_framing = compute_review_framing_overhead_tokens();
    assert_eq!(
        actual_framing, expected_framing,
        "compute_review_framing_overhead_tokens must match exact request framing with no +512 pad"
    );
    let raw_system =
        crate::token_count::estimate_content_tokens(super::super::assistant::REVIEW_SYSTEM_PROMPT);
    assert!(
        actual_framing < raw_system + 512,
        "measured review framing ({actual_framing}) must be smaller than the old +512 pad ({})",
        raw_system + 512
    );

    // Construct a project whose Full tier fits beside the real framing + completion reserve,
    // but would have been falsely rejected by the old +512 constant.
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("src")).unwrap();
    let src = (0..45)
        .map(|i| format!("pub fn item_{i:02}(x: usize) -> usize {{ x + {i} }}\n"))
        .collect::<String>();
    std::fs::write(dir.path().join("src/lib.rs"), &src).unwrap();
    let full_tokens = crate::token_count::estimate_content_tokens(&src);
    assert!(
        full_tokens > 300,
        "fixture must exceed 300 tokens: {full_tokens}"
    );
    let mut node = crate::evolve::Node::code("crate::lib", "src/lib.rs");
    node.tokens = full_tokens;
    node.lines = src.lines().count();
    node.files = 1;
    let graph = crate::evolve::Graph {
        nodes: vec![node],
        edges: vec![],
    };

    // Reserve max_tokens = 1000, usable = full_tokens + 100 (within real budget, 412 below old +512 budget).
    let max_tokens = 1_000usize;
    let context_length = max_tokens + actual_framing + full_tokens + 100;
    assert!(max_tokens <= context_length / 2);
    let mut cfg = Config {
        context_length,
        max_tokens,
        context_mode: "auto".to_string(),
        ..Default::default()
    };
    cfg.sources
        .set("context_fit_ratio", crate::config::ConfigSource::Default);

    let server = EvolveServer::with_config(graph, dir.path(), &cfg).unwrap();
    assert_eq!(
        server.fit_budget.usable(),
        context_length - max_tokens - actual_framing
    );
    assert_eq!(
        server.evidence_token_budget,
        context_length
            .saturating_sub(server.assistant.effective_max_tokens())
            .saturating_sub(actual_framing)
    );

    let (status, _, body) = get(server.router(), "/api/context").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let payload: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        payload["auto_fit"]["fits"],
        serde_json::json!(true),
        "{payload}"
    );
    assert_eq!(
        payload["fits_context_window"],
        serde_json::json!(true),
        "pack fitting real framing + completion reserve must fit without +512 drop: {payload}"
    );
}

#[tokio::test]
async fn pair_suggest_sizes_against_freeform_window_without_review_overhead_or_128_pad() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("src/alpha")).unwrap();
    std::fs::create_dir_all(dir.path().join("src/beta")).unwrap();
    let alpha_src = (0..18)
        .map(|i| format!("pub fn alpha_api_{i:02}(v: usize) -> usize {{ v + {i} }}\n"))
        .collect::<String>();
    let beta_src = (0..18)
        .map(|i| format!("pub fn beta_api_{i:02}(v: usize) -> usize {{ v * {i} }}\n"))
        .collect::<String>();
    std::fs::write(dir.path().join("src/alpha/mod.rs"), &alpha_src).unwrap();
    std::fs::write(dir.path().join("src/beta/mod.rs"), &beta_src).unwrap();

    let mut node_a = crate::evolve::Node::code("alpha::mod", "src/alpha/mod.rs");
    node_a.tokens = crate::token_count::estimate_content_tokens(&alpha_src);
    let mut node_b = crate::evolve::Node::code("beta::mod", "src/beta/mod.rs");
    node_b.tokens = crate::token_count::estimate_content_tokens(&beta_src);
    let graph = crate::evolve::Graph {
        nodes: vec![node_a, node_b],
        edges: vec![crate::evolve::Edge {
            from: "alpha::mod".to_string(),
            to: "beta::mod".to_string(),
            edge_type: crate::evolve::EdgeType::DependsOn,
        }],
    };
    let pairs = crate::evolve::connected_pairs(&graph);
    assert_eq!(pairs.len(), 1);
    let canonical_root = dir.path().canonicalize().unwrap();
    let full_pair_ctx = super::super::assistant::redact_secrets(&crate::evolve::pair_context(
        &graph,
        &canonical_root,
        &pairs[0],
    ));
    let exact_freeform_tokens = GroundedAssistant::estimate_freeform_prompt_tokens(
        crate::evolve::SUGGEST_SYSTEM,
        &crate::evolve::suggest_prompt(&full_pair_ctx),
    );
    assert!(
        (256..=8_192).contains(&exact_freeform_tokens),
        "unexpected freeform prompt size: {exact_freeform_tokens}"
    );

    // Choose `context_length = 2 * exact_freeform_tokens` so `effective_max_tokens == exact_freeform_tokens`
    // and `context_length - effective_max_tokens == exact_freeform_tokens` (exact freeform fit, 0 spare tokens).
    let exact_cfg = Config {
        context_length: 2 * exact_freeform_tokens,
        max_tokens: 256,
        ..Default::default()
    };
    let exact_server = EvolveServer::with_config(graph.clone(), dir.path(), &exact_cfg).unwrap();
    assert_eq!(
        exact_server.context_length - exact_server.assistant.effective_max_tokens(),
        exact_freeform_tokens
    );

    let req = Request::builder()
        .method("POST")
        .uri("/api/evolve/pairs/suggest")
        .header("content-type", "application/json")
        .body(Body::from(
            serde_json::to_vec(&serde_json::json!({
                "a": pairs[0].a,
                "b": pairs[0].b,
                "dry_run": true
            }))
            .unwrap(),
        ))
        .unwrap();
    let resp = exact_server.router().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body_bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let exact_val: serde_json::Value = serde_json::from_slice(&body_bytes).unwrap();
    assert_eq!(
        exact_val["truncated"],
        serde_json::json!(false),
        "pair context that exact-fits freeform window must not report truncated=true: {exact_val}"
    );
    assert_eq!(exact_val["context"].as_str().unwrap(), full_pair_ctx);
    assert_eq!(
        exact_val["context_token_budget"],
        serde_json::json!(
            exact_freeform_tokens.saturating_sub(compute_pair_framing_overhead_tokens())
        )
    );

    // Shrink prompt window by 40 tokens so full_pair_ctx genuinely overflows and must be sliced.
    let tight_prompt_window = exact_freeform_tokens - 40;
    let tight_cfg = Config {
        context_length: 2 * tight_prompt_window,
        max_tokens: 256,
        ..Default::default()
    };
    let tight_server = EvolveServer::with_config(graph, dir.path(), &tight_cfg).unwrap();
    let tight_req = Request::builder()
        .method("POST")
        .uri("/api/evolve/pairs/suggest")
        .header("content-type", "application/json")
        .body(Body::from(
            serde_json::to_vec(&serde_json::json!({
                "a": pairs[0].a,
                "b": pairs[0].b,
                "dry_run": true
            }))
            .unwrap(),
        ))
        .unwrap();
    let tight_resp = tight_server.router().oneshot(tight_req).await.unwrap();
    assert_eq!(tight_resp.status(), StatusCode::OK);
    let tight_bytes = axum::body::to_bytes(tight_resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let tight_val: serde_json::Value = serde_json::from_slice(&tight_bytes).unwrap();
    assert_eq!(
        tight_val["truncated"],
        serde_json::json!(true),
        "{tight_val}"
    );
    let sliced_ctx = tight_val["context"].as_str().unwrap();
    assert!(!sliced_ctx.is_empty() && sliced_ctx.len() < full_pair_ctx.len());
    assert!(
        tight_server.assistant.freeform_fits_window(
            crate::evolve::SUGGEST_SYSTEM,
            &crate::evolve::suggest_prompt(sliced_ctx),
        ),
        "sliced pair context must pass GroundedAssistant::freeform window check"
    );
}

#[tokio::test]
async fn chunk_token_cost_and_review_selection_match_pretty_json_and_verify_window_with_question() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("src")).unwrap();
    let content = (1..=120)
        .map(|i| format!("pub fn checked_step_{i:03}(input: usize) -> usize {{ input + {i} }}\n"))
        .collect::<String>();
    std::fs::write(dir.path().join("src/target.rs"), &content).unwrap();
    let hash = format!("{:x}", sha2::Sha256::digest(content.as_bytes()));
    let (raw_chunks, raw_complete) = evidence_from_document("src/target.rs", &content, &hash, 800);
    assert!(raw_complete);
    assert_eq!(raw_chunks.len(), 3);

    // 1. chunk_token_cost measures full pretty-printed JSON GroundingEvidence, not `excerpt + path + 24`.
    let old_undercount = crate::token_count::estimate_content_tokens(&raw_chunks[0].excerpt)
        + crate::token_count::estimate_content_tokens(&raw_chunks[0].path)
        + 24;
    let pretty_chunk = serde_json::to_string_pretty(&raw_chunks[0]).unwrap();
    let measured_cost = chunk_token_cost(&raw_chunks[0]);
    assert_eq!(
        measured_cost,
        crate::token_count::estimate_content_tokens(&pretty_chunk)
    );
    assert!(
        measured_cost > old_undercount + 30,
        "pretty JSON GroundingEvidence ({measured_cost}) must account for id, lines, 64-hex hash, source, and JSON escaping above old heuristic ({old_undercount})"
    );

    let sub_budget = measured_cost - 40;
    let sliced_chunk =
        slice_chunk_to_token_budget(raw_chunks[0].clone(), sub_budget).expect("sliced chunk");
    assert!(chunk_token_cost(&sliced_chunk) <= sub_budget);
    assert!(sliced_chunk.end_line < raw_chunks[0].end_line);

    // 2. Exact window boundary with question accounted for in both select_review_evidence_with_question
    // and /api/assistant/evidence/preview.
    let short_q = "Check arithmetic overflow handling.";
    let exact_prompt = crate::api::estimate_request_message_tokens(
        &super::super::assistant::build_review_messages(short_q, &raw_chunks, None).unwrap(),
        crate::api::ThinkingMode::Disabled,
    );
    assert!(
        (256..=8_192).contains(&exact_prompt),
        "unexpected review prompt size: {exact_prompt}"
    );

    let mut node = crate::evolve::Node::code("crate::target", "src/target.rs");
    node.tokens = crate::token_count::estimate_content_tokens(&content);
    let graph = crate::evolve::Graph {
        nodes: vec![node],
        edges: vec![],
    };
    let fit_cfg = Config {
        context_length: 2 * exact_prompt,
        max_tokens: 256,
        context_mode: "full_extended".to_string(),
        ..Default::default()
    };
    let fit_server = EvolveServer::with_config(graph.clone(), dir.path(), &fit_cfg).unwrap();
    let doc_snap = fit_server.ide.read_document("src/target.rs").unwrap();
    let ctx_summary = fit_server.context_summary().unwrap();

    // Exact fit with short_q -> complete == true and verify_prompt_fits_window passes!
    let sel_ok = select_review_evidence_with_question(
        &fit_server,
        &ctx_summary,
        doc_snap.clone(),
        ReviewScope::SelectedDocument,
        short_q,
    )
    .unwrap();
    assert!(sel_ok.complete, "all 3 chunks + short_q fit exact window");
    assert_eq!(sel_ok.evidence.len(), 3);
    assert!(fit_server
        .assistant
        .verify_prompt_fits_window(
            &super::super::assistant::build_review_messages(short_q, &sel_ok.evidence, None)
                .unwrap()
        )
        .is_ok());

    // Long question on the SAME window pushes assembled messages over `context_length - effective_max_tokens`,
    // so both selection and `/api/assistant/evidence/preview` must trim and report `evidence_complete == false`.
    let long_q = format!(
        "{short_q} {}",
        "Explain every boundary condition, invariant, caller contract, and error propagation path in detail."
            .repeat(12)
    );
    let preview_req = Request::builder()
        .method("POST")
        .uri("/api/assistant/evidence/preview")
        .header("content-type", "application/json")
        .header(SESSION_HEADER, fit_server.session_token())
        .body(Body::from(
            serde_json::to_vec(&serde_json::json!({
                "path": "src/target.rs",
                "expected_hash": doc_snap.hash,
                "question": long_q,
                "mode": "full_extended",
                "scope": "selected_document"
            }))
            .unwrap(),
        ))
        .unwrap();
    let preview_resp = fit_server.router().oneshot(preview_req).await.unwrap();
    assert_eq!(preview_resp.status(), StatusCode::OK);
    let preview_bytes = axum::body::to_bytes(preview_resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let preview_val: serde_json::Value = serde_json::from_slice(&preview_bytes).unwrap();
    assert_eq!(
        preview_val["evidence_complete"],
        serde_json::json!(false),
        "preview must account for question + pretty JSON and withhold evidence_complete when window overflows: {preview_val}"
    );
    assert_eq!(preview_val["truncated"], serde_json::json!(true));
    assert_eq!(
        preview_val["evidence_chunks"],
        serde_json::json!(3),
        "small overflow slices the 3rd boundary chunk instead of dropping all 40 lines: {preview_val}"
    );

    let sel_long = select_review_evidence_with_question(
        &fit_server,
        &ctx_summary,
        doc_snap.clone(),
        ReviewScope::SelectedDocument,
        &long_q,
    )
    .unwrap();
    assert!(!sel_long.complete);
    assert_eq!(sel_long.evidence.len(), 3);
    assert!(
        sel_long.evidence[2].end_line < 120,
        "boundary chunk 3 must be sliced below line 120: {:?}",
        sel_long.evidence[2]
    );
    assert!(
        fit_server
            .assistant
            .verify_prompt_fits_window(
                &super::super::assistant::build_review_messages(&long_q, &sel_long.evidence, None)
                    .unwrap()
            )
            .is_ok(),
        "trimmed evidence selection must pass verify_prompt_fits_window"
    );

    // An overflow larger than chunk 3's full span still drops chunk 3 completely (`evidence_chunks < 3`).
    let very_long_q = format!(
        "{short_q} {}",
        "Explain every boundary condition, invariant, caller contract, and error propagation path in detail."
            .repeat(85)
    );
    let preview_req_2 = Request::builder()
        .method("POST")
        .uri("/api/assistant/evidence/preview")
        .header("content-type", "application/json")
        .header(SESSION_HEADER, fit_server.session_token())
        .body(Body::from(
            serde_json::to_vec(&serde_json::json!({
                "path": "src/target.rs",
                "expected_hash": doc_snap.hash,
                "question": very_long_q,
                "mode": "full_extended",
                "scope": "selected_document"
            }))
            .unwrap(),
        ))
        .unwrap();
    let preview_resp_2 = fit_server.router().oneshot(preview_req_2).await.unwrap();
    assert_eq!(preview_resp_2.status(), StatusCode::OK);
    let preview_bytes_2 = axum::body::to_bytes(preview_resp_2.into_body(), usize::MAX)
        .await
        .unwrap();
    let preview_val_2: serde_json::Value = serde_json::from_slice(&preview_bytes_2).unwrap();
    assert_eq!(preview_val_2["evidence_complete"], serde_json::json!(false));
    assert_eq!(preview_val_2["truncated"], serde_json::json!(true));
    assert!(
        preview_val_2["evidence_chunks"].as_u64().unwrap() < 3,
        "overflow past chunk 2 must drop chunk 3 completely: {preview_val_2}"
    );
}

#[tokio::test]
async fn ide_files_omission_envelope_context_dedup_completeness_and_distinct_assistant_400s() {
    let dir = tempfile::tempdir().unwrap();
    let src_dir = dir.path().join("src");
    std::fs::create_dir_all(&src_dir).unwrap();

    // Create 22 small files plus an empty file, a comment-only file, and a #[cfg(test)]-only file.
    let mut nodes = Vec::new();
    for idx in 1..=22 {
        let rel = format!("src/mod_{idx:02}.rs");
        std::fs::write(
            dir.path().join(&rel),
            format!("pub fn helper_{idx:02}() -> usize {{ {idx} }}\n"),
        )
        .unwrap();
        let node_id = format!("crate::mod_{idx:02}");
        nodes.push(crate::evolve::Node::code(&node_id, &rel));
    }
    std::fs::write(src_dir.join("empty.rs"), "").unwrap();
    nodes.push(crate::evolve::Node::code("crate::empty", "src/empty.rs"));

    std::fs::write(
        src_dir.join("comments_only.rs"),
        "// top comment\n/* block comment */\n",
    )
    .unwrap();
    nodes.push(crate::evolve::Node::code(
        "crate::comments_only",
        "src/comments_only.rs",
    ));

    std::fs::write(
        src_dir.join("tests_only.rs"),
        "#[cfg(test)]\nmod tests {\n    #[test]\n    fn it_works() {}\n}\n",
    )
    .unwrap();
    nodes.push(crate::evolve::Node::code(
        "crate::tests_only",
        "src/tests_only.rs",
    ));

    // Add a graph node whose file vanishes after startup to exercise unreadable accounting.
    let vanished_path = src_dir.join("vanished.rs");
    std::fs::write(&vanished_path, "pub fn transient_before_vanish() {}\n").unwrap();
    nodes.push(crate::evolve::Node::code(
        "crate::vanished",
        "src/vanished.rs",
    ));

    let graph = crate::evolve::Graph {
        nodes,
        edges: vec![],
    };
    let cfg = Config {
        context_mode: "full".to_string(),
        ..Default::default()
    };
    let server = EvolveServer::with_config(graph, dir.path(), &cfg).unwrap();
    std::fs::remove_file(&vanished_path).unwrap();

    // 1. `/api/ide/files` defaults to JSON array + omission headers, and `?include_omissions=true` returns envelope.
    let files_resp = server
        .router()
        .oneshot(
            Request::builder()
                .uri("/api/ide/files")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(files_resp.status(), StatusCode::OK);
    assert_eq!(
        files_resp
            .headers()
            .get("x-selfware-truncated")
            .and_then(|v| v.to_str().ok()),
        Some("false")
    );
    assert_eq!(
        files_resp
            .headers()
            .get("x-selfware-gitignore-bypassed")
            .and_then(|v| v.to_str().ok()),
        Some("false")
    );
    let files_arr: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(files_resp.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert!(files_arr.is_array(), "{files_arr}");

    let env_resp = server
        .router()
        .oneshot(
            Request::builder()
                .uri("/api/ide/files?include_omissions=true")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(env_resp.status(), StatusCode::OK);
    let env_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(env_resp.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert!(env_json["files"].is_array(), "{env_json}");
    assert_eq!(env_json["truncated"], serde_json::json!(false));
    assert!(env_json["omissions"].is_object(), "{env_json}");

    // 2. `/api/context/dedup` reports `selected_files`, `included_files`, `omitted_files`, and `truncated`.
    let dedup_resp = server
        .router()
        .oneshot(
            Request::builder()
                .uri("/api/context/dedup?kind=understand&target=src/")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(dedup_resp.status(), StatusCode::OK);
    let dedup_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(dedup_resp.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert!(
        dedup_json["selected_files"].as_u64().unwrap() > 20,
        "{dedup_json}"
    );
    assert!(
        dedup_json["omitted_files"].as_u64().unwrap() > 0,
        "{dedup_json}"
    );
    assert_eq!(dedup_json["truncated"], serde_json::json!(true));
    assert_eq!(dedup_json["files"], dedup_json["included_files"]);

    // 3. `/api/assistant/review` distinguishes empty selected document vs `#[cfg(test)]`-only selected document.
    let empty_doc = server.ide.read_document("src/empty.rs").unwrap();
    let empty_rev = server
        .router()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/assistant/review")
                .header("content-type", "application/json")
                .header(SESSION_HEADER, server.session_token())
                .body(Body::from(
                    serde_json::to_vec(&serde_json::json!({
                        "path": "src/empty.rs",
                        "expected_hash": empty_doc.hash,
                        "question": "Review this file.",
                        "mode": "full",
                        "scope": "selected_document"
                    }))
                    .unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(empty_rev.status(), StatusCode::BAD_REQUEST);
    let empty_rev_body = String::from_utf8(
        axum::body::to_bytes(empty_rev.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(
        empty_rev_body.contains("is empty (0 lines)"),
        "{empty_rev_body}"
    );

    let tests_doc = server.ide.read_document("src/tests_only.rs").unwrap();
    let tests_rev = server
        .router()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/assistant/review")
                .header("content-type", "application/json")
                .header(SESSION_HEADER, server.session_token())
                .body(Body::from(
                    serde_json::to_vec(&serde_json::json!({
                        "path": "src/tests_only.rs",
                        "expected_hash": tests_doc.hash,
                        "question": "Review this file.",
                        "mode": "full",
                        "scope": "selected_document"
                    }))
                    .unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(tests_rev.status(), StatusCode::BAD_REQUEST);
    let tests_rev_body = String::from_utf8(
        axum::body::to_bytes(tests_rev.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(
        tests_rev_body.contains("contains only #[cfg(test)] lines"),
        "{tests_rev_body}"
    );

    // 4. `/api/assistant/task` distinguishes 0-match selection, unreadable selection, comment-only compact stripping, and empty document.
    for (target, compact, expected_substr) in [
        ("src/nonexistent_xyz.rs", true, "matched 0 files"),
        ("src/vanished.rs", true, "no readable source evidence"),
        ("src/comments_only.rs", true, "contained only comments"),
        ("src/empty.rs", false, "are empty (0 lines)"),
    ] {
        let task_resp = server
            .router()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/assistant/task")
                    .header("content-type", "application/json")
                    .header(SESSION_HEADER, server.session_token())
                    .body(Body::from(
                        serde_json::to_vec(&serde_json::json!({
                            "kind": "understand",
                            "target": target,
                            "question": "Explain invariants.",
                            "compact": compact
                        }))
                        .unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            task_resp.status(),
            StatusCode::BAD_REQUEST,
            "target={target}"
        );
        let task_body = String::from_utf8(
            axum::body::to_bytes(task_resp.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(
            task_body.contains(expected_substr),
            "target={target}: expected `{expected_substr}` in `{task_body}`"
        );
    }
}
