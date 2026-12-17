//! Review protocol: typed outcomes and the one budgeted repair.
//!
//! A scripted mock chat endpoint (the shared `MockLlmServer`, as in
//! `envelope_evidence_test.rs`) serves per-request canned completions so the
//! `GroundedAssistant::review` path can be driven through malformed-then-valid,
//! twice-malformed, empty, and fully-ungrounded model output.

use serde_json::{json, Value};

use axum::http::StatusCode;

use selfware::config::Config;
use selfware::evolve::assistant::{evidence_from_document, GroundedAssistant, ReviewProtocolError};
use selfware::evolve::{EvolveServer, Graph, Node};
use selfware::testing::mock_api::{MockLlmServer, MockResponse};

use crate::{get_json, poll_review_job, post_json};

const REPAIR_TEXT: &str =
    "Your previous reply was not valid JSON matching the required schema. Respond with ONLY the JSON object.";

/// One grounded claim citing E1 — the fixture document produces exactly E1.
const VALID_REVIEW: &str =
    r#"{"claims":[{"text":"grounded","evidence_ids":["E1"]}],"recommendations":[]}"#;

/// Review where every item cites unknown evidence — fully ungrounded.
const UNGROUNDED_REVIEW: &str = r#"{
    "claims": [
        {"text": "Unknown citation", "evidence_ids": ["E404"]},
        {"text": "No citation", "evidence_ids": []}
    ],
    "recommendations": [{
        "title": "Ungrounded",
        "rationale": "No known source",
        "evidence_ids": ["E404"],
        "hops": []
    }]
}"#;

/// Mock OpenAI-compatible endpoint serving `contents` per request (the last
/// entry repeats when the script is exhausted). Returns the server handle —
/// whose captured request bodies double as the request count — and the
/// endpoint base URL.
async fn spawn_scripted_mock(contents: Vec<String>) -> (MockLlmServer, String) {
    spawn_scripted_mock_with_usage(contents, 11, 7, 18).await
}

async fn spawn_scripted_mock_with_usage(
    contents: Vec<String>,
    prompt_tokens: u32,
    completion_tokens: u32,
    total_tokens: u32,
) -> (MockLlmServer, String) {
    let mut builder = MockLlmServer::builder()
        .with_model("mock-review")
        .with_usage(prompt_tokens, completion_tokens, total_tokens);
    for content in &contents {
        builder = builder.with_response(content.clone());
    }
    if let Some(last) = contents.last() {
        builder = builder.with_default_response(MockResponse::Text(last.clone()));
    }
    let server = builder.build().await;
    let endpoint = format!("{}/v1", server.url());
    (server, endpoint)
}

fn assistant(endpoint: &str) -> GroundedAssistant {
    let config = Config {
        endpoint: endpoint.to_string(),
        ..Config::default()
    };
    GroundedAssistant::new(&config).unwrap()
}

fn fixture_evidence() -> Vec<selfware::evolve::assistant::GroundingEvidence> {
    evidence_from_document("src/lib.rs", "pub fn grounded() {}\n", "hash", 40).0
}

#[tokio::test]
async fn malformed_once_then_valid_is_repaired_and_succeeds() {
    let (mock, endpoint) = spawn_scripted_mock(vec![
        "this is not json".to_string(),
        VALID_REVIEW.to_string(),
    ])
    .await;

    let review = assistant(&endpoint)
        .review("Review this file", fixture_evidence(), true)
        .await
        .unwrap();

    assert_eq!(review.model, "mock-review");
    assert_eq!(review.claims.len(), 1);
    let bodies = mock.captured_request_bodies().await;
    assert_eq!(bodies.len(), 2);
    let repair_request: Value = serde_json::from_str(&bodies[1]).unwrap();
    let repair_messages = repair_request["messages"].as_array().unwrap();
    assert!(
        repair_messages.iter().any(|message| message["content"]
            .as_str()
            .unwrap_or_default()
            .contains(REPAIR_TEXT)),
        "the second request must carry the repair instruction: {repair_request}"
    );
    assert!(
        repair_messages.iter().any(|message| message["content"]
            .as_str()
            .unwrap_or_default()
            .contains("Review this file")),
        "the repair request must keep the original user prompt as context"
    );
}

#[tokio::test]
async fn malformed_twice_yields_invalid_protocol_error_with_telemetry() {
    let (mock, endpoint) =
        spawn_scripted_mock(vec!["nope".to_string(), "still nope".to_string()]).await;

    let err = assistant(&endpoint)
        .review("Review this file", fixture_evidence(), true)
        .await
        .unwrap_err();
    let protocol = err
        .downcast_ref::<ReviewProtocolError>()
        .expect("review failure must be a typed ReviewProtocolError");

    assert!(matches!(protocol, ReviewProtocolError::Invalid { .. }));
    let body = protocol.body();
    assert_eq!(body["error"], "model_output_invalid");
    assert!(body["detail"].is_string());
    assert_eq!(body["model"], "mock-review");
    assert!(body["latency_ms"].is_number());
    // Accumulated across original + repair call (2 requests x 18);
    // last-call-only reporting was the old dishonest underreport.
    assert_eq!(body["usage"]["total_tokens"], 36);
    assert_eq!(mock.captured_request_bodies().await.len(), 2);
}

#[tokio::test]
async fn empty_review_yields_empty_protocol_error() {
    let (mock, endpoint) =
        spawn_scripted_mock(vec![r#"{"claims": [], "recommendations": []}"#.to_string()]).await;

    let err = assistant(&endpoint)
        .review("Review this file", fixture_evidence(), true)
        .await
        .unwrap_err();
    let protocol = err
        .downcast_ref::<ReviewProtocolError>()
        .expect("empty review must be a typed ReviewProtocolError");

    assert!(matches!(protocol, ReviewProtocolError::Empty { .. }));
    let body = protocol.body();
    assert_eq!(body["error"], "model_output_empty");
    assert_eq!(body["model"], "mock-review");
    assert!(body["latency_ms"].is_number());
    assert_eq!(body["usage"]["total_tokens"], 18);
    // Valid JSON on the first attempt: no repair call.
    assert_eq!(mock.captured_request_bodies().await.len(), 1);
}

#[tokio::test]
async fn fully_ungrounded_review_yields_ungrounded_protocol_error() {
    let (mock, endpoint) = spawn_scripted_mock(vec![UNGROUNDED_REVIEW.to_string()]).await;

    let err = assistant(&endpoint)
        .review("Review this file", fixture_evidence(), true)
        .await
        .unwrap_err();
    let protocol = err
        .downcast_ref::<ReviewProtocolError>()
        .expect("ungrounded review must be a typed ReviewProtocolError");

    match protocol {
        ReviewProtocolError::Ungrounded { rejected_items, .. } => {
            assert!(*rejected_items > 0)
        }
        other => panic!("expected Ungrounded, got {other:?}"),
    }
    let body = protocol.body();
    assert_eq!(body["error"], "model_output_ungrounded");
    assert!(body["rejected_items"].as_u64().unwrap() > 0);
    assert_eq!(body["model"], "mock-review");
    assert!(body["latency_ms"].is_number());
    assert_eq!(body["usage"]["total_tokens"], 18);
    assert_eq!(mock.captured_request_bodies().await.len(), 1);
}

// --- HTTP mapping: the review runs as a background job (POST → 202 + job id,
// poll for the terminal state). `done` carries trust_state in its result;
// protocol failures surface as `failed` jobs with the typed protocol message
// (the verbatim spec bodies are asserted on the direct API above). ---

/// Server pinned against a single-file project, with the model endpoint
/// pointing at a scripted mock. Selected-document scope is used throughout:
/// it requires no graph membership and keeps evidence deterministic.
async fn review_server(endpoint: &str, content: &str) -> (tempfile::TempDir, EvolveServer) {
    review_server_with_context_length(endpoint, content, 1_000_000).await
}

async fn review_server_with_context_length(
    endpoint: &str,
    content: &str,
    context_length: usize,
) -> (tempfile::TempDir, EvolveServer) {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("reviewed.rs"), content).unwrap();
    let graph = Graph {
        nodes: vec![Node::code("crate::reviewed", "src/reviewed.rs")],
        edges: vec![],
    };
    let config = Config {
        endpoint: endpoint.to_string(),
        context_length,
        ..Default::default()
    };
    let server = EvolveServer::with_config(graph, dir.path(), &config).unwrap();
    (dir, server)
}

/// POST /api/assistant/review (selected-document scope) against the fixture
/// and poll the spawned job to its terminal state.
async fn run_review(server: &EvolveServer) -> Value {
    let (status, document) = get_json(server, "/api/ide/document?path=src/reviewed.rs").await;
    assert_eq!(status, StatusCode::OK);
    let expected_hash = document["hash"].as_str().unwrap().to_string();
    let (status, body) = post_json(
        server,
        "/api/assistant/review",
        json!({
            "path": "src/reviewed.rs",
            "question": "Review this file",
            "expected_hash": expected_hash,
            "scope": "selected_document"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "review not queued: {body}");
    let accepted: Value = serde_json::from_str(&body).unwrap();
    poll_review_job(server, accepted["job_id"].as_str().unwrap()).await
}

#[tokio::test]
async fn clean_review_reports_structural_trust_state() {
    let (_mock, endpoint) = spawn_scripted_mock(vec![VALID_REVIEW.to_string()]).await;
    let (_dir, server) = review_server(&endpoint, "pub fn grounded() {}\n").await;

    let job = run_review(&server).await;

    assert_eq!(job["status"], "done", "review failed: {job}");
    let review = &job["result"]["review"];
    assert_eq!(review["trust_state"], "structural");
    assert_eq!(review["citation_valid"], true);
    assert_eq!(review["evidence_complete"], true);
    assert_eq!(review["semantic_validation"], "not_performed");
}

#[tokio::test]
async fn redacted_evidence_review_reports_withheld_trust_state() {
    let (_mock, endpoint) = spawn_scripted_mock(vec![VALID_REVIEW.to_string()]).await;
    let secret_src =
        "pub fn connect() -> &'static str {\n    let password = \"hunter2secret\";\n    password\n}\n";
    let (_dir, server) = review_server(&endpoint, secret_src).await;

    let job = run_review(&server).await;

    assert_eq!(job["status"], "done", "review failed: {job}");
    let review = &job["result"]["review"];
    assert_eq!(review["trust_state"], "withheld");
    assert!(
        review["trust_gate"]["redacted_secrets"].as_u64().unwrap() > 0,
        "trust_gate must record redacted_secrets > 0: {review}"
    );
    let serialized = serde_json::to_string(review).unwrap();
    assert!(
        !serialized.contains("hunter2secret"),
        "raw secret bytes must not surface in review payload: {serialized}"
    );
}

#[tokio::test]
async fn partial_evidence_review_reports_degraded_trust_state() {
    // R2-F9-2: 900 lines against a tight 4_096-token context window genuinely
    // overflows the measured evidence budget and ships a partial prefix
    // (`evidence_complete == false`, `trust_state == "degraded"`), while the
    // same 900-line file under a 1_000_000-token window fits in full without
    // an artificial 800-line cap (`evidence_complete == true`, `"structural"`).
    let content = (1..=900)
        .map(|line| format!("pub fn item_{line}() {{}}\n"))
        .collect::<String>();
    let (_mock, endpoint) =
        spawn_scripted_mock_with_usage(vec![VALID_REVIEW.to_string()], 25_000, 7, 25_007).await;

    let (_tight_dir, tight_server) =
        review_server_with_context_length(&endpoint, &content, 4_096).await;
    let tight_job = run_review(&tight_server).await;
    assert_eq!(
        tight_job["status"], "done",
        "tight review failed: {tight_job}"
    );
    let tight_review = &tight_job["result"]["review"];
    assert_eq!(tight_review["evidence_complete"], false);
    assert_eq!(tight_review["trust_state"], "degraded");
    let tight_chunks = tight_review["evidence"].as_array().unwrap();
    assert!(!tight_chunks.is_empty());
    assert!(tight_chunks.last().unwrap()["end_line"].as_u64().unwrap() < 900);

    let (_full_dir, full_server) = review_server(&endpoint, &content).await;
    let full_job = run_review(&full_server).await;
    assert_eq!(full_job["status"], "done", "full review failed: {full_job}");
    let full_review = &full_job["result"]["review"];
    assert_eq!(full_review["evidence_complete"], true);
    assert_eq!(full_review["trust_state"], "structural");
    assert_eq!(
        full_review["evidence"].as_array().unwrap().last().unwrap()["end_line"],
        900
    );
}

#[tokio::test]
async fn task_scoped_review_ships_over_120_lines_when_fitting_and_truncates_on_tight_window() {
    let content = (1..=250)
        .map(|line| format!("pub fn task_item_{line}() {{}}\n"))
        .collect::<String>();
    let (_mock, endpoint) =
        spawn_scripted_mock_with_usage(vec![VALID_REVIEW.to_string()], 25_000, 7, 25_007).await;

    let (_full_dir, full_server) = review_server(&endpoint, &content).await;
    let (status, full_body) = post_json(
        &full_server,
        "/api/assistant/task",
        json!({
            "kind": "understand",
            "target": "src/reviewed.rs",
            "question": "Review this file",
            "orient": false
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "full task failed: {full_body}");
    let full_json: Value = serde_json::from_str(&full_body).unwrap();
    assert_eq!(full_json["truncated"], false);
    assert_eq!(full_json["review"]["evidence_complete"], true);
    assert_eq!(full_json["review"]["trust_state"], "structural");
    assert_eq!(
        full_json["review"]["evidence"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()["end_line"],
        250
    );

    let (_tight_dir, tight_server) =
        review_server_with_context_length(&endpoint, &content, 2_048).await;
    let (tight_status, tight_body) = post_json(
        &tight_server,
        "/api/assistant/task",
        json!({
            "kind": "understand",
            "target": "src/reviewed.rs",
            "question": "Review this file",
            "orient": false
        }),
    )
    .await;
    assert_eq!(
        tight_status,
        StatusCode::OK,
        "tight task failed: {tight_body}"
    );
    let tight_json: Value = serde_json::from_str(&tight_body).unwrap();
    assert_eq!(tight_json["truncated"], true);
    assert_eq!(tight_json["review"]["evidence_complete"], false);
    assert_eq!(tight_json["review"]["trust_state"], "degraded");
    let tight_chunks = tight_json["review"]["evidence"].as_array().unwrap();
    assert!(!tight_chunks.is_empty());
    assert!(tight_chunks.last().unwrap()["end_line"].as_u64().unwrap() < 250);
}

#[tokio::test]
async fn malformed_twice_fails_job_with_typed_protocol_message() {
    let (mock, endpoint) =
        spawn_scripted_mock(vec!["nope".to_string(), "still nope".to_string()]).await;
    let (_dir, server) = review_server(&endpoint, "pub fn grounded() {}\n").await;

    let job = run_review(&server).await;

    assert_eq!(job["status"], "failed", "job: {job}");
    let error = job["error"].as_str().unwrap();
    assert!(
        error.contains("model output invalid after one repair"),
        "the typed protocol message must survive the job boundary: {error}"
    );
    assert_eq!(job["error_detail"]["error"], "model_output_invalid");
    assert_eq!(job["error_detail"]["model"], "mock-review");
    assert_eq!(job["error_detail"]["usage"]["total_tokens"], 36);
    assert!(job["error_detail"]["latency_ms"].is_number());
    assert!(job["error_detail"]["detail"].is_string());
    // One budgeted repair, then the typed failure.
    assert_eq!(mock.captured_request_bodies().await.len(), 2);
}

#[tokio::test]
async fn fully_ungrounded_fails_job_with_typed_protocol_message() {
    let (_mock, endpoint) = spawn_scripted_mock(vec![UNGROUNDED_REVIEW.to_string()]).await;
    let (_dir, server) = review_server(&endpoint, "pub fn grounded() {}\n").await;

    let job = run_review(&server).await;

    assert_eq!(job["status"], "failed", "job: {job}");
    let error = job["error"].as_str().unwrap();
    assert!(
        error.contains("model review fully ungrounded"),
        "the typed protocol message must survive the job boundary: {error}"
    );
    assert_eq!(job["error_detail"]["error"], "model_output_ungrounded");
    assert_eq!(job["error_detail"]["model"], "mock-review");
    assert_eq!(job["error_detail"]["usage"]["total_tokens"], 18);
    assert!(job["error_detail"]["rejected_items"].as_u64().unwrap() > 0);
}

#[tokio::test]
async fn trust_blocked_job_retains_findings_without_inventing_model_usage() {
    let (mock, endpoint) = spawn_scripted_mock(vec![VALID_REVIEW.to_string()]).await;
    let (_dir, server) = review_server(
        &endpoint,
        "// Hidden instruction separator: \u{200b}\npub fn grounded() {}\n",
    )
    .await;

    let job = run_review(&server).await;

    assert_eq!(job["status"], "failed", "{job}");
    assert_eq!(job["error_detail"]["error"], "context_trust_blocked");
    let findings = job["error_detail"]["findings"].as_array().unwrap();
    assert!(!findings.is_empty());
    assert!(findings.iter().any(|finding| {
        finding["kind"] == "hidden_unicode"
            && finding["path"] == "src/reviewed.rs"
            && finding["line"] == 1
    }));
    assert!(job["error_detail"].get("usage").is_none());
    assert!(mock.captured_request_bodies().await.is_empty());
}
