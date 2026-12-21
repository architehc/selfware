//! HTTP request tool for web/API interactions

use super::net_policy::{self, NetworkPolicy};
use super::Tool;
use crate::safety::checker::validation::contains_outbound_credential_shape;
use crate::safety::PinnedDnsResolver;
use anyhow::{Context, Result};
use async_trait::async_trait;
use reqwest::Client;
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

pub struct HttpRequest;

/// Thin alias so that call-sites inside this file don't change shape.
type HttpTargetPolicy = NetworkPolicy;

#[async_trait]
impl Tool for HttpRequest {
    fn name(&self) -> &str {
        "http_request"
    }

    fn description(&self) -> &str {
        "Make HTTP requests to APIs or web endpoints. Supports GET, POST, PUT, DELETE methods. \
         Use for fetching documentation, calling APIs, or testing endpoints. \
         Localhost/loopback URLs are allowed by default; set SELFWARE_ALLOW_PRIVATE_NETWORK=1 for private LAN hosts."
    }

    fn schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "url": {
                    "type": "string",
                    "description": "The URL to request"
                },
                "method": {
                    "type": "string",
                    "enum": ["GET", "POST", "PUT", "DELETE", "PATCH", "HEAD"],
                    "default": "GET",
                    "description": "HTTP method"
                },
                "headers": {
                    "type": "object",
                    "additionalProperties": {"type": "string"},
                    "description": "Request headers"
                },
                "body": {
                    "type": "string",
                    "description": "Request body (for POST/PUT/PATCH)"
                },
                "timeout_secs": {
                    "type": "integer",
                    "default": 30,
                    "description": "Request timeout in seconds"
                },
                "follow_redirects": {
                    "type": "boolean",
                    "default": true,
                    "description": "Whether to follow redirects"
                }
            },
            "required": ["url"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        #[derive(Deserialize)]
        struct Args {
            url: String,
            #[serde(default = "default_method")]
            method: String,
            #[serde(default)]
            headers: HashMap<String, String>,
            body: Option<String>,
            #[serde(default = "default_timeout")]
            timeout_secs: u64,
            #[serde(default = "default_true")]
            follow_redirects: bool,
        }

        fn default_method() -> String {
            "GET".to_string()
        }
        fn default_timeout() -> u64 {
            30
        }
        fn default_true() -> bool {
            true
        }

        let mut args: Args = serde_json::from_value(args)?;

        // Cap timeout to prevent indefinite hangs (5 minutes max for HTTP)
        const MAX_TIMEOUT_SECS: u64 = 300;
        args.timeout_secs = args.timeout_secs.min(MAX_TIMEOUT_SECS);

        // Enforce outbound credential-shape check inside the tool itself so
        // direct callers (and header names, not only values) are covered even
        // when SafetyChecker::check_tool_call was not on the path.
        if crate::safety::checker::validation::contains_outbound_credential_shape(&args.url)
            || args
                .body
                .as_deref()
                .is_some_and(crate::safety::checker::validation::contains_outbound_credential_shape)
            || args.headers.iter().any(|(k, v)| {
                crate::safety::checker::validation::contains_outbound_credential_shape(k)
                    || crate::safety::checker::validation::contains_outbound_credential_shape(v)
            })
        {
            anyhow::bail!(
                "Outbound HTTP request blocked: request carries a known credential prefix"
            );
        }

        // Enforce `--offline` loopback-only zero internet egress before any DNS lookup.
        crate::tools::enforce_offline_loopback_url(&args.url, "http_request")?;

        // Validate URL
        let url = reqwest::Url::parse(&args.url).context("Invalid URL")?;

        let allow_private = !crate::boot::offline_fallback::is_process_offline_mode()
            && std::env::var("SELFWARE_ALLOW_PRIVATE_NETWORK").unwrap_or_default() == "1";
        let policy = validate_http_request_target(&url, allow_private)?;

        // Outbound-content secret policy — enforced HERE at request
        // construction, not just by the safety checker on tool calls, so a
        // direct invocation can't bypass it by payload location. A
        // credential-shaped value (ghp_…, sk_live_…, …) must not leave the
        // workspace in the URL, the body, or any header value. The checker
        // alongside this tool uses the same shape oracle
        // (`contains_outbound_credential_shape`). Operator-configured
        // authentication is treated by shape, not by header name: a value
        // the operator deliberately provisions is refused only when it
        // matches a known leaked-credential prefix (whitelisting
        // `Authorization` by name would re-open the URL/body/header bypass
        // this closes); bearer tokens with no known shape (JWTs, random
        // session keys) pass.
        reject_outbound_credential_shapes(&args.url, &args.headers, args.body.as_deref())?;

        // SSRF protection: use PinnedDnsResolver to resolve DNS once and reject
        // private/internal IPs at resolution time. This prevents DNS rebinding
        // attacks where a hostname resolves to a public IP during validation but
        // to a private IP (e.g., 169.254.169.254) during the actual connection.

        let mut builder = Client::builder()
            .timeout(Duration::from_secs(args.timeout_secs))
            .dns_resolver(Arc::new(PinnedDnsResolver::with_localhost(
                policy.allow_private,
                policy.allow_localhost,
            )));
        if crate::boot::offline_fallback::is_process_offline_mode() {
            builder = builder.no_proxy();
        }

        if let Some(host) = url.host_str() {
            if net_policy::is_private_network_host(host)
                && policy.allow_private
                && !policy.allow_localhost
            {
                tracing::warn!(
                    "Allowing request to private network (SELFWARE_ALLOW_PRIVATE_NETWORK=1): {}",
                    host
                );
            }
        }

        let client = builder
            .redirect(if args.follow_redirects {
                reqwest::redirect::Policy::custom(move |attempt| {
                    if attempt.previous().len() > 10 {
                        return attempt.error("Too many redirects");
                    }
                    if let Err(err) = crate::tools::enforce_offline_loopback_url(
                        attempt.url().as_str(),
                        "http_request",
                    ) {
                        return attempt.error(err);
                    }
                    // Re-evaluate every hop. Localhost is accepted only when
                    // the request itself started at an explicit local target;
                    // otherwise a public endpoint could redirect into a local
                    // service. The resolver independently applies the same
                    // split to DNS answers at connection time.
                    match net_policy::validate_redirect_target(attempt.url(), &policy) {
                        Ok(_) => {}
                        Err(error) => return attempt.error(error),
                    }
                    attempt.follow()
                })
            } else {
                reqwest::redirect::Policy::none()
            })
            .build()
            .context("Failed to build HTTP client")?;

        // Build request
        let mut request = match args.method.to_uppercase().as_str() {
            "GET" => client.get(&args.url),
            "POST" => client.post(&args.url),
            "PUT" => client.put(&args.url),
            "DELETE" => client.delete(&args.url),
            "PATCH" => client.patch(&args.url),
            "HEAD" => client.head(&args.url),
            _ => anyhow::bail!("Unsupported HTTP method: {}", args.method),
        };

        // Add headers
        for (key, value) in &args.headers {
            request = request.header(key, value);
        }

        // Add body if present
        if let Some(body) = args.body {
            request = request.body(body);
        }

        // Execute request
        let start = std::time::Instant::now();
        let mut response = request
            .send()
            .await
            .context("Failed to send HTTP request")?;

        let duration_ms = start.elapsed().as_millis() as u64;
        let status = response.status().as_u16();
        let status_text = response.status().canonical_reason().unwrap_or("Unknown");

        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_string();
        let content_length_header = response
            .headers()
            .get(reqwest::header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok());
        let has_non_identity_encoding = response
            .headers()
            .get(reqwest::header::CONTENT_ENCODING)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|enc| {
                let e = enc.trim().to_ascii_lowercase();
                !e.is_empty() && e != "identity"
            });
        let content_length_hint = response.content_length().or_else(|| {
            (!has_non_identity_encoding)
                .then_some(content_length_header)
                .flatten()
        });

        // Collect and redact response headers at the tool boundary so leaked
        // tokens, cookies, API keys, or secret-shaped values never reach the
        // model or tool logs (§3.6).
        let response_headers = redact_response_headers(response.headers());

        // Stream the body into a bounded buffer. Display truncation is 50K
        // chars / 50 KB, and the in-memory capture buffer is capped at 50 KiB
        // so a large in-timeout response cannot exhaust memory. When the stream
        // exceeds `BODY_CAP`, drain and count remaining bytes up to a bounded
        // 4 MiB / 2s budget (combined with `Content-Length` when present) so
        // `total_bytes` and `omitted_bytes` are strictly truthful (§3.6).
        const BODY_CAP: usize = 51_200; // 50 KiB
        const DISPLAY_CHAR_CAP: usize = 50_000;
        const DISPLAY_BYTE_CAP: usize = 50_000;
        const MAX_DRAIN_ACCOUNTING_BYTES: u64 = 4 * 1024 * 1024;
        const DRAIN_ACCOUNTING_TIMEOUT: Duration = Duration::from_secs(2);

        let mut buf: Vec<u8> = Vec::new();
        let mut streamed_bytes_read: u64 = 0;
        let mut hit_cap = false;
        let mut reached_eof = false;
        loop {
            match response
                .chunk()
                .await
                .context("Failed to read response body")?
            {
                None => {
                    reached_eof = true;
                    break;
                }
                Some(chunk) => {
                    streamed_bytes_read = streamed_bytes_read.saturating_add(chunk.len() as u64);
                    let remaining_cap = BODY_CAP.saturating_sub(buf.len());
                    if chunk.len() > remaining_cap {
                        if remaining_cap > 0 {
                            buf.extend_from_slice(&chunk[..remaining_cap]);
                        }
                        hit_cap = true;
                        break;
                    }
                    buf.extend_from_slice(&chunk);
                }
            }
        }
        if hit_cap && !reached_eof && streamed_bytes_read < MAX_DRAIN_ACCOUNTING_BYTES {
            let drain_budget =
                DRAIN_ACCOUNTING_TIMEOUT.min(Duration::from_secs(args.timeout_secs.max(1)));
            let drain_deadline = tokio::time::Instant::now() + drain_budget;
            while streamed_bytes_read < MAX_DRAIN_ACCOUNTING_BYTES {
                let rem = drain_deadline.saturating_duration_since(tokio::time::Instant::now());
                if rem.is_zero() {
                    break;
                }
                match tokio::time::timeout(rem, response.chunk()).await {
                    Ok(Ok(Some(chunk))) => {
                        streamed_bytes_read =
                            streamed_bytes_read.saturating_add(chunk.len() as u64);
                    }
                    Ok(Ok(None)) => {
                        reached_eof = true;
                        break;
                    }
                    Ok(Err(_)) | Err(_) => {
                        break;
                    }
                }
            }
        }

        let decoded_slice: &[u8] = if hit_cap {
            match std::str::from_utf8(&buf) {
                Ok(_) => &buf,
                Err(err) if err.error_len().is_none() => &buf[..err.valid_up_to()],
                Err(_) => &buf,
            }
        } else {
            &buf
        };
        let raw_body = String::from_utf8_lossy(decoded_slice).into_owned();

        // Redact before truncating so secrets split across the 50K boundary are
        // sanitized cleanly; parse JSON only when the response was captured completely.
        let raw_captured_bytes = decoded_slice.len();
        let raw_total_chars = raw_body.chars().count();
        let truncated =
            hit_cap || raw_total_chars > DISPLAY_CHAR_CAP || raw_captured_bytes > DISPLAY_BYTE_CAP;
        let known_total_bytes: u64 = if hit_cap {
            streamed_bytes_read.max(content_length_hint.unwrap_or(0))
        } else {
            streamed_bytes_read
        };
        let total_bytes_exact = !hit_cap
            || reached_eof
            || content_length_hint.is_some_and(|cl| cl >= streamed_bytes_read);

        let redacted_body =
            crate::safety::redact::redact_stream_before_truncation(&raw_body, truncated);
        let body_json: Option<Value> = if !truncated && content_type.contains("application/json") {
            serde_json::from_str(&redacted_body).ok()
        } else {
            None
        };

        let (body, bytes_returned, omitted_bytes) = if truncated {
            let raw_kept_bytes =
                capped_utf8_prefix_len(&raw_body, DISPLAY_CHAR_CAP, DISPLAY_BYTE_CAP) as u64;
            let redacted_cut =
                capped_utf8_prefix_len(&redacted_body, DISPLAY_CHAR_CAP, DISPLAY_BYTE_CAP);
            let mut safe_truncate = redacted_body[..redacted_cut].to_string();
            if let Some(open_idx) = safe_truncate.rfind("[REDACTED") {
                if !safe_truncate[open_idx..].contains(']') {
                    if let Some(close_rel) = redacted_body[open_idx..].find(']') {
                        let end = (open_idx + close_rel + 1).min(redacted_body.len());
                        safe_truncate = redacted_body[..end].to_string();
                    }
                }
            }
            let kept_chars = safe_truncate.chars().count();
            let returned = safe_truncate.len();
            let omitted = known_total_bytes.saturating_sub(raw_kept_bytes);
            let formatted = if total_bytes_exact {
                format!(
                    "{safe_truncate}\n... [truncated, {omitted} omitted of {known_total_bytes} total bytes ({kept_chars} chars returned)] ..."
                )
            } else {
                format!(
                    "{safe_truncate}\n... [truncated, at least {omitted} omitted of >= {known_total_bytes} total bytes ({kept_chars} chars returned)] ..."
                )
            };
            (formatted, returned, omitted)
        } else {
            let returned = redacted_body.len();
            (redacted_body, returned, 0)
        };

        let http_error = status >= 400;
        let success = (200..400).contains(&status);

        Ok(serde_json::json!({
            "success": success,
            "http_error": http_error,
            "status": status,
            "status_text": status_text,
            "headers": response_headers,
            "body": body,
            "body_json": body_json,
            "duration_ms": duration_ms,
            "bytes_returned": bytes_returned,
            "total_bytes": known_total_bytes,
            "total_bytes_exact": total_bytes_exact,
            "omitted_bytes": omitted_bytes,
            "omitted_bytes_at_least": omitted_bytes,
            "cap_bytes": BODY_CAP,
            "truncated": truncated
        }))
    }
}

/// Return the byte index of the longest UTF-8 prefix of `s` with at most
/// `max_chars` characters and at most `max_bytes` UTF-8 bytes.
fn capped_utf8_prefix_len(s: &str, max_chars: usize, max_bytes: usize) -> usize {
    let mut end = 0usize;
    for (chars_seen, (idx, ch)) in s.char_indices().enumerate() {
        let next_end = idx + ch.len_utf8();
        if chars_seen >= max_chars || next_end > max_bytes {
            break;
        }
        end = next_end;
    }
    end
}

/// Returns `true` when an HTTP response header name inherently carries
/// credentials, session cookies, or authentication tokens that must never be
/// exposed unredacted to the model or logs (§3.6).
fn is_sensitive_response_header_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "authorization"
            | "proxy-authorization"
            | "cookie"
            | "set-cookie"
            | "set-cookie2"
            | "x-api-key"
            | "api-key"
            | "apikey"
            | "x-api-token"
            | "x-auth-token"
            | "x-access-token"
            | "x-refresh-token"
            | "x-session-token"
            | "x-csrf-token"
            | "x-xsrf-token"
            | "x-amz-security-token"
            | "x-goog-api-key"
            | "x-secret-key"
            | "x-client-secret"
    ) || lower.contains("cookie")
        || lower.ends_with("-api-key")
        || lower.ends_with("_api_key")
        || lower.ends_with("-auth-token")
        || lower.ends_with("_auth_token")
        || lower.ends_with("-access-token")
        || lower.ends_with("-refresh-token")
        || lower.ends_with("-session-token")
        || lower.ends_with("-secret")
        || lower.ends_with("-secret-key")
}

fn redact_single_response_header_value(name: &str, raw_value: &str) -> String {
    if is_sensitive_response_header_name(name) {
        return "[REDACTED]".to_string();
    }
    let trimmed = raw_value.trim_start();
    let lower_trimmed = trimmed.to_ascii_lowercase();
    for scheme in ["bearer ", "basic ", "digest "] {
        if lower_trimmed.starts_with(scheme) && trimmed.len() > scheme.len() {
            let rest = trimmed[scheme.len()..].trim();
            // Redact raw auth credentials in custom headers (e.g. `X-Upstream-Auth: Bearer <tok>`),
            // while preserving RFC 6750 / RFC 7235 challenge parameters (`Bearer realm="api"`,
            // `Bearer error="invalid_token"`, etc.); any embedded secret value still passes
            // through `redact_stream_before_truncation` + `redact_secrets` below.
            let is_challenge_param = rest.find('=').is_some_and(|eq| {
                crate::safety::redact::is_bearer_challenge_param(&rest[..eq], &rest[eq..])
            });
            if !rest.is_empty() && !is_challenge_param {
                return "[REDACTED]".to_string();
            }
        }
    }
    let model_scrubbed = crate::safety::redact::redact_stream_before_truncation(raw_value, false);
    crate::safety::redact::redact_secrets(&model_scrubbed).into_owned()
}

/// Redact all response headers at the HTTP tool boundary (§3.6):
/// - Sensitive header names (`Set-Cookie`, `Cookie`, `Authorization`, `Proxy-Authorization`,
///   `X-Api-Key`, `X-Auth-Token`, etc.) are unconditionally replaced with `"[REDACTED]"`.
/// - All other header names and values pass through `redact_stream_before_truncation`
///   and `redact_secrets` (plus scheme-prefixed `Bearer` / `Basic` token scrubbing).
fn redact_response_headers(headers: &reqwest::header::HeaderMap) -> HashMap<String, String> {
    let mut out: HashMap<String, String> = HashMap::with_capacity(headers.keys_len());
    for (k, v) in headers.iter() {
        let raw_name = k.as_str();
        let safe_name = crate::safety::redact::redact_secrets(raw_name).into_owned();
        let raw_val = String::from_utf8_lossy(v.as_bytes());
        let safe_val = redact_single_response_header_value(raw_name, &raw_val);
        match out.get_mut(&safe_name) {
            Some(existing) => {
                if is_sensitive_response_header_name(raw_name) {
                    *existing = "[REDACTED]".to_string();
                } else {
                    existing.push_str(", ");
                    existing.push_str(&safe_val);
                }
            }
            None => {
                out.insert(safe_name, safe_val);
            }
        }
    }
    out
}

/// Validate the target of an HTTP request, delegating to the shared
/// `net_policy` module.
fn validate_http_request_target(
    url: &reqwest::Url,
    allow_private: bool,
) -> Result<HttpTargetPolicy> {
    // `url::Url` and `reqwest::Url` are the same type (reqwest re-exports url).
    net_policy::validate_url_target(url, allow_private)
}

/// Refuse an outgoing request when any payload location — URL, header
/// value, or body — carries a known credential shape. This is the
/// http_request tool's half of the outbound-content policy; the safety
/// checker applies the identical oracle to tool calls, and this covers
/// direct invocations that skip the gate.
///
/// Authentication that the operator deliberately configured is honored by
/// SHAPE: values with no known leaked-credential prefix (JWT bearer tokens,
/// random keys, `Basic base64` for an internal service) pass; values that
/// match a known credential prefix are refused wherever they appear,
/// including an `Authorization` header — the model's tool-call payload is
/// attacker-controlled, and whitelisting that header name would restore the
/// URL-vs-body/header bypass this policy closes.
fn reject_outbound_credential_shapes(
    url: &str,
    headers: &HashMap<String, String>,
    body: Option<&str>,
) -> Result<()> {
    if contains_outbound_credential_shape(url) {
        anyhow::bail!("Refusing outbound request: credential-shaped value in URL");
    }
    if let Some(body) = body {
        if contains_outbound_credential_shape(body) {
            anyhow::bail!("Refusing outbound request: credential-shaped value in request body");
        }
    }
    for (name, value) in headers {
        if contains_outbound_credential_shape(name) {
            anyhow::bail!(
                "Refusing outbound request: credential-shaped value in header name {name}"
            );
        }
        if contains_outbound_credential_shape(value) {
            anyhow::bail!("Refusing outbound request: credential-shaped value in header {name}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod shard_m1_http_redaction_and_marker_tests {
    use super::*;
    use serde_json::json;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn p1_2_p3_http_request_redacts_before_truncation_uses_shared_marker_and_ignores_proxy_offline(
    ) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind loopback");
        let addr = listener.local_addr().unwrap();

        let mut payload = "a".repeat(49_985);
        payload.push_str("\nAPI_SECRET=\"HttpSplitBoundarySecret9876543210\"\n");
        payload.push_str(&"b".repeat(2_000));

        let srv = tokio::spawn(async move {
            if let Ok((mut sock, _)) = listener.accept().await {
                let mut req = [0u8; 1024];
                let _ = sock.read(&mut req).await;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    payload.len(),
                    payload
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });

        let _offline = crate::boot::offline_fallback::ScopedProcessOfflineMode::enter(true);
        let res = HttpRequest
            .execute(json!({
                "url": format!("http://127.0.0.1:{}/secret", addr.port()),
                "timeout_secs": 5
            }))
            .await
            .expect("loopback http_request must succeed in offline mode");

        assert_eq!(res["truncated"], true);
        let body = res["body"].as_str().expect("string body");
        assert!(
            body.contains("\n... [truncated, "),
            "http_request must emit shared `... [truncated, ...` marker: {body}"
        );
        assert!(
            !body.contains("HttpSplitBoundarySecret") && !body.contains("Secret9876543210"),
            "http_request leaked secret across 50K truncation boundary: {body}"
        );
        srv.abort();
    }
}

#[cfg(test)]
#[path = "../../tests/unit/tools/http/http_test.rs"]
mod tests;
