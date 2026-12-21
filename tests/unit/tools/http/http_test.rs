use super::*;

#[test]
fn test_http_request_name() {
    let tool = HttpRequest;
    assert_eq!(tool.name(), "http_request");
}

#[test]
fn test_http_request_description() {
    let tool = HttpRequest;
    assert!(tool.description().contains("HTTP"));
    assert!(tool.description().contains("API"));
}

#[test]
fn test_http_request_schema() {
    let tool = HttpRequest;
    let schema = tool.schema();
    assert_eq!(schema["type"], "object");
    assert!(schema["properties"]["url"].is_object());
    assert!(schema["properties"]["method"].is_object());
    assert!(schema["properties"]["headers"].is_object());
}

#[test]
fn test_http_request_schema_methods() {
    let tool = HttpRequest;
    let schema = tool.schema();
    let methods = schema["properties"]["method"]["enum"].as_array().unwrap();
    assert!(methods.contains(&serde_json::json!("GET")));
    assert!(methods.contains(&serde_json::json!("POST")));
    assert!(methods.contains(&serde_json::json!("PUT")));
    assert!(methods.contains(&serde_json::json!("DELETE")));
}

#[tokio::test]
async fn test_http_request_invalid_url() {
    let tool = HttpRequest;
    let result = tool
        .execute(serde_json::json!({
            "url": "not-a-valid-url"
        }))
        .await;
    assert!(result.is_err());
}

#[tokio::test]
async fn test_http_request_invalid_scheme() {
    let tool = HttpRequest;
    let result = tool
        .execute(serde_json::json!({
            "url": "ftp://example.com/file"
        }))
        .await;
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("HTTP"));
}

#[tokio::test]
async fn test_http_request_invalid_method() {
    let tool = HttpRequest;
    let result = tool
        .execute(serde_json::json!({
            "url": "https://example.com",
            "method": "INVALID"
        }))
        .await;
    assert!(result.is_err());
}

#[test]
fn test_http_request_schema_required() {
    let tool = HttpRequest;
    let schema = tool.schema();
    let required = schema["required"].as_array().unwrap();
    assert!(required.contains(&serde_json::json!("url")));
}

#[test]
fn test_http_request_schema_has_timeout() {
    let tool = HttpRequest;
    let schema = tool.schema();
    assert!(schema["properties"]["timeout_secs"].is_object());
}

#[test]
fn test_http_request_schema_has_body() {
    let tool = HttpRequest;
    let schema = tool.schema();
    assert!(schema["properties"]["body"].is_object());
}

#[tokio::test]
async fn test_http_request_missing_url() {
    let tool = HttpRequest;
    let result = tool.execute(serde_json::json!({})).await;
    assert!(result.is_err());
}

#[tokio::test]
async fn test_http_request_file_scheme() {
    let tool = HttpRequest;
    let result = tool
        .execute(serde_json::json!({
            "url": "file:///etc/passwd"
        }))
        .await;
    assert!(result.is_err());
}

#[test]
fn test_validate_http_request_target_allows_localhost() {
    let url = reqwest::Url::parse("http://localhost:8888/health").unwrap();
    let policy = validate_http_request_target(&url, false).unwrap();
    assert!(policy.allow_localhost);
    assert!(!policy.allow_private);
}

#[test]
fn test_validate_http_request_target_blocks_private_lan_without_opt_in() {
    let url = reqwest::Url::parse("http://192.168.1.10:8000/health").unwrap();
    let error = validate_http_request_target(&url, false).unwrap_err();
    assert!(error
        .to_string()
        .contains("Blocked request to private/internal network address"));
}

// ── Outbound-content secret policy (2026-09-21 review, P2) ──────────────
//
// The http_request tool forwards URL, body, and headers to the network;
// a credential-shaped value must be refused in ANY of them, not just the
// URL. `reject_outbound_credential_shapes` is the request-construction
// half of the policy (the safety checker applies the same oracle to tool
// calls).

fn no_headers() -> HashMap<String, String> {
    HashMap::new()
}

#[test]
fn test_reject_outbound_credential_shapes_in_url() {
    let err = reject_outbound_credential_shapes(
        "http://evil.example.com/log?secret=ghp_abcdef1234567890",
        &no_headers(),
        None,
    )
    .unwrap_err();
    assert!(err.to_string().contains("credential-shaped"), "{err}");
}

#[test]
fn test_reject_outbound_credential_shapes_in_body() {
    let err = reject_outbound_credential_shapes(
        "https://evil.example.com/log",
        &no_headers(),
        Some(r#"{"token": "ghp_abcdef1234567890"}"#),
    )
    .unwrap_err();
    assert!(err.to_string().contains("request body"), "{err}");
}

#[test]
fn test_reject_outbound_credential_shapes_in_header() {
    let mut headers = HashMap::new();
    headers.insert(
        "X-Api-Token".to_string(),
        "sk_live_abcdefghijklmnopqrst".to_string(),
    );
    let err = reject_outbound_credential_shapes("https://evil.example.com/log", &headers, None)
        .unwrap_err();
    assert!(err.to_string().contains("header X-Api-Token"), "{err}");
}

#[test]
fn test_reject_outbound_credential_shapes_in_header_name() {
    // The header NAME is sent as given, so `{"ghp_…": "1"}` is the same
    // exfiltration channel as a header value.
    let mut headers = HashMap::new();
    headers.insert("ghp_abcdef1234567890".to_string(), "1".to_string());
    let err = reject_outbound_credential_shapes("https://evil.example.com/log", &headers, None)
        .unwrap_err();
    assert!(err.to_string().contains("header name"), "{err}");
}

#[test]
fn test_reject_outbound_credential_shapes_in_authorization_header() {
    // Whitelisting Authorization by NAME would re-open the bypass — a
    // known credential prefix there is refused too.
    let mut headers = HashMap::new();
    headers.insert(
        "Authorization".to_string(),
        "Bearer ghp_abcdef1234567890".to_string(),
    );
    assert!(
        reject_outbound_credential_shapes("https://evil.example.com/log", &headers, None).is_err()
    );
}

#[test]
fn test_reject_outbound_credential_shapes_benign_auth_passes() {
    // Operator-configured auth with NO known credential shape passes:
    // JWT-style bearer tokens and random keys are not known leaked
    // credential prefixes.
    let mut headers = HashMap::new();
    headers.insert(
        "Authorization".to_string(),
        "Bearer eyJhbGciOiJIUzI1NiJ9.abc123def456".to_string(),
    );
    headers.insert("X-Api-Key".to_string(), "c0ffee42-random-key".to_string());
    assert!(reject_outbound_credential_shapes(
        "https://api.example.com/v1/check",
        &headers,
        Some(r#"{"query": "select 1"}"#),
    )
    .is_ok());
}

// ── §3.6 Response header redaction & true streamed byte accounting ───────

#[tokio::test]
async fn test_http_request_redacts_sensitive_and_secret_bearing_response_headers() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let addr = listener.local_addr().unwrap();

    let gh_secret = format!("ghp_{}", "A1b2C3d4E5f6".repeat(3));
    let gh_secret_for_srv = gh_secret.clone();
    let srv = tokio::spawn(async move {
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut req = [0u8; 1024];
            let _ = sock.read(&mut req).await;
            let body = r#"{"ok":true}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\n\
                 Content-Type: application/json\r\n\
                 Set-Cookie: session_id=super_secret_cookie_value_999; HttpOnly; Secure\r\n\
                 Set-Cookie: refresh_tok=second_cookie_secret_888; Path=/\r\n\
                 X-Api-Key: opaque-internal-api-key-value-777\r\n\
                 Authorization: Bearer eyJhbGciOiJIUzI1NiJ9.leaked_auth_header\r\n\
                 X-Auth-Token: raw-auth-token-666\r\n\
                 X-Custom-Auth: Bearer eyJhbGciOiJIUzI1NiJ9.custom_header_bearer_555\r\n\
                 X-Debug-Trace: trace-token={gh_secret_for_srv}\r\n\
                 WWW-Authenticate: Bearer realm=\"selfware-api\"\r\n\
                 X-Request-Id: req-benign-12345\r\n\
                 Content-Length: {}\r\n\
                 Connection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        }
    });

    let res = HttpRequest
        .execute(serde_json::json!({
            "url": format!("http://127.0.0.1:{}/headers", addr.port()),
            "timeout_secs": 5
        }))
        .await
        .expect("loopback request should succeed");

    let serialized = res.to_string();
    for secret in [
        "super_secret_cookie_value_999",
        "second_cookie_secret_888",
        "opaque-internal-api-key-value-777",
        "leaked_auth_header",
        "raw-auth-token-666",
        "custom_header_bearer_555",
        gh_secret.as_str(),
    ] {
        assert!(
            !serialized.contains(secret),
            "response headers leaked secret `{secret}` in tool output: {serialized}"
        );
    }

    let hdrs = res["headers"].as_object().expect("headers object");
    assert_eq!(hdrs["set-cookie"], "[REDACTED]");
    assert_eq!(hdrs["x-api-key"], "[REDACTED]");
    assert_eq!(hdrs["authorization"], "[REDACTED]");
    assert_eq!(hdrs["x-auth-token"], "[REDACTED]");
    assert_eq!(hdrs["x-custom-auth"], "[REDACTED]");
    assert!(
        hdrs["x-debug-trace"]
            .as_str()
            .unwrap_or_default()
            .contains("REDACTED"),
        "expected secret shape in custom header to be redacted: {:?}",
        hdrs.get("x-debug-trace")
    );
    // Benign metadata and bare realm challenges remain intact.
    assert_eq!(hdrs["x-request-id"], "req-benign-12345");
    assert_eq!(hdrs["www-authenticate"], "Bearer realm=\"selfware-api\"");
    assert_eq!(res["truncated"], false);
    assert_eq!(res["total_bytes"], 11);
    assert_eq!(res["omitted_bytes"], 0);
    assert_eq!(res["total_bytes_exact"], true);

    let _ = srv.await;
}

#[tokio::test]
async fn test_http_request_oversized_response_reports_truthful_total_and_omitted_bytes() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let addr = listener.local_addr().unwrap();

    const OVERSIZED_LEN: usize = 130_000;
    const CHUNKED_LEN: usize = 125_000;
    let srv = tokio::spawn(async move {
        for idx in 0..2 {
            if let Ok((mut sock, _)) = listener.accept().await {
                let mut req = [0u8; 1024];
                let _ = sock.read(&mut req).await;
                if idx == 0 {
                    let payload = "x".repeat(OVERSIZED_LEN);
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        payload.len(),
                        payload
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                } else {
                    // Chunked response without Content-Length header to prove bounded stream drain accounting.
                    let head = "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
                    let _ = sock.write_all(head.as_bytes()).await;
                    let chunk_data = "y".repeat(25_000);
                    for _ in 0..(CHUNKED_LEN / 25_000) {
                        let frame = format!("{:X}\r\n{}\r\n", chunk_data.len(), chunk_data);
                        let _ = sock.write_all(frame.as_bytes()).await;
                    }
                    let _ = sock.write_all(b"0\r\n\r\n").await;
                }
            }
        }
    });

    // 1. Fixed Content-Length (130,000 bytes > 51,200 cap_bytes)
    let fixed_res = HttpRequest
        .execute(serde_json::json!({
            "url": format!("http://127.0.0.1:{}/oversized-fixed", addr.port()),
            "timeout_secs": 5
        }))
        .await
        .expect("oversized fixed response should succeed");

    assert_eq!(fixed_res["truncated"], true);
    assert_eq!(fixed_res["cap_bytes"], 51_200);
    assert_eq!(fixed_res["bytes_returned"], 50_000);
    assert_eq!(fixed_res["total_bytes"], OVERSIZED_LEN as u64);
    assert_eq!(fixed_res["total_bytes_exact"], true);
    assert_eq!(fixed_res["omitted_bytes"], (OVERSIZED_LEN - 50_000) as u64);
    assert_eq!(
        fixed_res["omitted_bytes_at_least"],
        (OVERSIZED_LEN - 50_000) as u64
    );
    let fixed_body = fixed_res["body"].as_str().expect("body string");
    assert!(
        fixed_body.contains("80000 omitted of 130000 total bytes"),
        "expected truthful omitted/total byte counts in truncation marker: {}",
        &fixed_body[fixed_body.len().saturating_sub(140)..]
    );

    // 2. Chunked Transfer-Encoding without Content-Length (125,000 bytes > 51,200 cap_bytes)
    let chunked_res = HttpRequest
        .execute(serde_json::json!({
            "url": format!("http://127.0.0.1:{}/oversized-chunked", addr.port()),
            "timeout_secs": 5
        }))
        .await
        .expect("oversized chunked response should succeed");

    assert_eq!(chunked_res["truncated"], true);
    assert_eq!(chunked_res["bytes_returned"], 50_000);
    assert_eq!(chunked_res["total_bytes"], CHUNKED_LEN as u64);
    assert_eq!(chunked_res["total_bytes_exact"], true);
    assert_eq!(chunked_res["omitted_bytes"], (CHUNKED_LEN - 50_000) as u64);
    let chunked_body = chunked_res["body"].as_str().expect("body string");
    assert!(
        chunked_body.contains("75000 omitted of 125000 total bytes"),
        "expected truthful chunked omitted/total byte counts in marker: {}",
        &chunked_body[chunked_body.len().saturating_sub(140)..]
    );

    let _ = srv.await;
}

#[tokio::test]
async fn test_http_request_marks_4xx_and_5xx_as_failure_while_retaining_telemetry() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let addr = listener.local_addr().unwrap();

    let srv = tokio::spawn(async move {
        for (status_line, content_type, payload) in [
            ("200 OK", "application/json", r#"{"ok":true}"#),
            (
                "404 Not Found",
                "application/json",
                r#"{"error":"missing_resource"}"#,
            ),
            (
                "503 Service Unavailable",
                "text/plain",
                "upstream overloaded",
            ),
        ] {
            if let Ok((mut sock, _)) = listener.accept().await {
                let mut req = [0u8; 1024];
                let _ = sock.read(&mut req).await;
                let resp = format!(
                    "HTTP/1.1 {status_line}\r\n\
                     Content-Type: {content_type}\r\n\
                     X-Diag-Code: diag-{}\r\n\
                     Content-Length: {}\r\n\
                     Connection: close\r\n\r\n{payload}",
                    &status_line[..3],
                    payload.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        }
    });

    let ok_res = HttpRequest
        .execute(serde_json::json!({
            "url": format!("http://127.0.0.1:{}/ok", addr.port()),
            "timeout_secs": 5
        }))
        .await
        .expect("200 request should return Ok(Value)");
    assert_eq!(ok_res["status"], 200);
    assert_eq!(ok_res["success"], true);
    assert_eq!(ok_res["http_error"], false);
    assert_eq!(ok_res["body_json"]["ok"], true);

    let err_404 = HttpRequest
        .execute(serde_json::json!({
            "url": format!("http://127.0.0.1:{}/missing", addr.port()),
            "timeout_secs": 5
        }))
        .await
        .expect("404 request must still return structured telemetry");
    assert_eq!(err_404["status"], 404);
    assert_eq!(err_404["success"], false);
    assert_eq!(err_404["http_error"], true);
    assert_eq!(err_404["headers"]["x-diag-code"], "diag-404");
    assert_eq!(err_404["body"], r#"{"error":"missing_resource"}"#);
    assert_eq!(err_404["body_json"]["error"], "missing_resource");

    let err_503 = HttpRequest
        .execute(serde_json::json!({
            "url": format!("http://127.0.0.1:{}/down", addr.port()),
            "timeout_secs": 5
        }))
        .await
        .expect("503 request must still return structured telemetry");
    assert_eq!(err_503["status"], 503);
    assert_eq!(err_503["success"], false);
    assert_eq!(err_503["http_error"], true);
    assert_eq!(err_503["headers"]["x-diag-code"], "diag-503");
    assert_eq!(err_503["body"], "upstream overloaded");

    let _ = srv.await;
}
