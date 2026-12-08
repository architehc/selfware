//! Mock LLM API Server for CI Testing
//!
//! Provides a [`MockLlmServer`] that emulates an OpenAI-compatible
//! `/v1/chat/completions` endpoint. Designed for deterministic unit and
//! integration tests that must not depend on a live model endpoint.
//!
//! # Features
//! - Canned text responses
//! - Tool-call responses (function calling)
//! - Configurable error responses (status code + body)
//! - Latency simulation
//! - Builder pattern for ergonomic test setup
//!
//! # Example
//! ```ignore
//! let server = MockLlmServer::builder()
//!     .with_response("Hello from mock!")
//!     .with_latency_ms(50)
//!     .build()
//!     .await;
//! let url = server.url(); // e.g. "http://127.0.0.1:12345"
//! // ... point your client at `url` ...
//! server.stop().await;
//! ```

use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{watch, Mutex};

// ---------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------

/// A single tool call that the mock server can include in its response.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MockToolCall {
    /// Unique call id, e.g. `"call_abc123"`.
    pub id: String,
    /// Tool function name, e.g. `"file_read"`.
    pub name: String,
    /// JSON-encoded arguments string, e.g. `"{\"path\":\"foo.rs\"}"`.
    pub arguments: String,
}

/// Describes how the mock server should respond to the next request.
#[derive(Debug, Clone)]
pub enum MockResponse {
    /// Return a plain assistant text message.
    Text(String),
    /// Return a plain assistant text message after a per-response delay.
    DelayedText { text: String, latency_ms: u64 },
    /// Return an assistant text message with reasoning content.
    TextWithReasoning { content: String, reasoning: String },
    /// Return a response containing tool calls.
    ToolCalls(Vec<MockToolCall>),
    /// Return content (possibly empty) plus optional reasoning with an
    /// explicit `finish_reason` — e.g. `"length"` for a completion cut off by
    /// the token budget. Served as SSE for streaming requests.
    Finished {
        content: String,
        reasoning: Option<String>,
        finish_reason: String,
    },
    /// Return an HTTP error with the given status code and body.
    Error { status: u16, body: String },
    /// Return an HTTP error with custom headers (e.g. Retry-After).
    ErrorWithHeaders {
        status: u16,
        body: String,
        headers: Vec<(String, String)>,
    },
}

/// Token-usage numbers embedded in every response body. Tests that assert on
/// accumulated usage can pin these; the defaults match the historical
/// hardcoded values.
#[derive(Debug, Clone, Copy)]
pub struct MockUsage {
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
    pub total_tokens: u32,
}

/// A lightweight mock HTTP server that speaks just enough of the
/// OpenAI chat-completions protocol to satisfy selfware's API client.
pub struct MockLlmServer {
    /// Local URL the server listens on, e.g. `"http://127.0.0.1:PORT"`.
    url: String,
    /// Sender half of a shutdown signal.
    shutdown_tx: watch::Sender<bool>,
    /// Join handle for the background accept loop.
    handle: Option<tokio::task::JoinHandle<()>>,
    /// Captured request bodies for assertion in tests.
    captured_requests: Arc<Mutex<Vec<String>>>,
}

impl MockLlmServer {
    /// Create a new [`MockLlmServerBuilder`] for ergonomic configuration.
    pub fn builder() -> MockLlmServerBuilder {
        MockLlmServerBuilder::default()
    }

    /// Start the mock server with the given configuration.
    ///
    /// Binds to `127.0.0.1:0` (OS-assigned port), spawns a background
    /// tokio task, and returns a handle that can be used to query the URL
    /// or stop the server.
    pub async fn start(config: MockServerConfig) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("failed to bind mock server");
        let addr = listener.local_addr().expect("failed to get local addr");
        let url = format!("http://{}", addr);
        // Warm up global BPE tokenizers and default secret/command regex tables
        // once during mock server setup so one-time debug-build initialization
        // never skews sub-second fail-fast / cancellation timing assertions.
        let _ = crate::token_count::estimate_content_tokens("warmup");
        let _ = crate::safety::scanner::SecretScanner::default_patterns();
        let _ = crate::safety::checker::types::DANGEROUS_COMMAND_PATTERNS.len();

        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let config = Arc::new(config);
        let captured_requests = Arc::new(Mutex::new(Vec::new()));

        let handle = tokio::spawn(accept_loop(
            listener,
            config,
            shutdown_rx,
            Arc::clone(&captured_requests),
        ));

        Self {
            url,
            shutdown_tx,
            handle: Some(handle),
            captured_requests,
        }
    }

    /// The base URL of this mock server (e.g. `"http://127.0.0.1:54321"`).
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Return the JSON request bodies captured so far (in order received).
    pub async fn captured_request_bodies(&self) -> Vec<String> {
        self.captured_requests.lock().await.clone()
    }

    /// Signal the server to stop accepting new connections and wait for the
    /// background task to finish.
    pub async fn stop(mut self) {
        let _ = self.shutdown_tx.send(true);
        if let Some(handle) = self.handle.take() {
            let _ = handle.await;
        }
    }
}

impl Drop for MockLlmServer {
    fn drop(&mut self) {
        let _ = self.shutdown_tx.send(true);
        if let Some(handle) = self.handle.as_ref() {
            handle.abort();
        }
    }
}

// ---------------------------------------------------------------------------
// Builder
// ---------------------------------------------------------------------------

/// Configuration produced by the builder that drives mock server behaviour.
#[derive(Debug, Clone)]
pub struct MockServerConfig {
    /// Queue of responses. Each request pops the next response; when the
    /// queue is exhausted the server falls back to `default_response`.
    pub responses: Vec<MockResponse>,
    /// Response used after the queue is empty.
    pub default_response: MockResponse,
    /// Artificial latency added before every response (milliseconds).
    pub latency_ms: u64,
    /// Model name included in the JSON response body.
    pub model: String,
    /// Usage numbers included in the JSON response body.
    pub usage: MockUsage,
    /// Whether `.with_usage(...)` was explicitly set by the test caller.
    pub usage_explicit: bool,
    /// Requests whose body contains a route's marker are answered from that
    /// route (first match), not from `responses`.
    pub routes: Vec<MockRoute>,
}

/// Responses for the requests whose body contains `marker` (e.g. a side
/// call's system prompt), served in FIFO order, then `default_response`.
#[derive(Debug, Clone)]
pub struct MockRoute {
    pub marker: String,
    pub responses: Vec<MockResponse>,
    pub default_response: MockResponse,
}

impl Default for MockServerConfig {
    fn default() -> Self {
        Self {
            responses: Vec::new(),
            default_response: MockResponse::Text("Hello from MockLlmServer".to_string()),
            latency_ms: 0,
            model: "mock-model".to_string(),
            usage: MockUsage {
                prompt_tokens: 10,
                completion_tokens: 5,
                total_tokens: 15,
            },
            usage_explicit: false,
            routes: Vec::new(),
        }
    }
}

/// Builder for [`MockLlmServer`] providing a fluent configuration API.
#[derive(Default)]
pub struct MockLlmServerBuilder {
    config: MockServerConfig,
}

impl MockLlmServerBuilder {
    /// Queue a plain text response. Responses are served in FIFO order.
    pub fn with_response(mut self, text: impl Into<String>) -> Self {
        self.config.responses.push(MockResponse::Text(text.into()));
        self
    }

    /// Queue a plain text response with a specific per-response artificial latency (ms).
    pub fn with_delayed_response(mut self, text: impl Into<String>, latency_ms: u64) -> Self {
        self.config.responses.push(MockResponse::DelayedText {
            text: text.into(),
            latency_ms,
        });
        self
    }

    /// Queue a response with reasoning content.
    pub fn with_reasoning_response(
        mut self,
        content: impl Into<String>,
        reasoning: impl Into<String>,
    ) -> Self {
        self.config.responses.push(MockResponse::TextWithReasoning {
            content: content.into(),
            reasoning: reasoning.into(),
        });
        self
    }

    /// Queue a response with an explicit `finish_reason` (e.g. a
    /// reasoning-only `"length"` truncation: empty content + reasoning).
    pub fn with_finished_response(
        mut self,
        content: impl Into<String>,
        reasoning: Option<&str>,
        finish_reason: impl Into<String>,
    ) -> Self {
        self.config.responses.push(MockResponse::Finished {
            content: content.into(),
            reasoning: reasoning.map(str::to_string),
            finish_reason: finish_reason.into(),
        });
        self
    }

    /// Queue a tool-call response.
    pub fn with_tool_calls(mut self, calls: Vec<MockToolCall>) -> Self {
        self.config.responses.push(MockResponse::ToolCalls(calls));
        self
    }

    /// Queue an error response with the specified HTTP status code and body.
    pub fn with_error(mut self, status: u16, body: impl Into<String>) -> Self {
        self.config.responses.push(MockResponse::Error {
            status,
            body: body.into(),
        });
        self
    }

    /// Queue an error with custom headers (e.g. 429 with Retry-After).
    pub fn with_error_and_headers(
        mut self,
        status: u16,
        body: impl Into<String>,
        headers: Vec<(String, String)>,
    ) -> Self {
        self.config.responses.push(MockResponse::ErrorWithHeaders {
            status,
            body: body.into(),
            headers,
        });
        self
    }

    /// Set the artificial latency (in milliseconds) applied before every
    /// response is sent.
    pub fn with_latency(mut self, ms: u64) -> Self {
        self.config.latency_ms = ms;
        self
    }

    /// Override the model name returned in response bodies.
    pub fn with_model(mut self, model: impl Into<String>) -> Self {
        self.config.model = model.into();
        self
    }

    /// Override the token-usage numbers returned in response bodies.
    pub fn with_usage(
        mut self,
        prompt_tokens: u32,
        completion_tokens: u32,
        total_tokens: u32,
    ) -> Self {
        self.config.usage = MockUsage {
            prompt_tokens,
            completion_tokens,
            total_tokens,
        };
        self.config.usage_explicit = true;
        self
    }

    /// Answer the requests whose body contains `marker` from their own
    /// queue (then `default_response`), leaving the main queue to the rest.
    pub fn with_route(
        mut self,
        marker: impl Into<String>,
        responses: Vec<MockResponse>,
        default_response: MockResponse,
    ) -> Self {
        self.config.routes.push(MockRoute {
            marker: marker.into(),
            responses,
            default_response,
        });
        self
    }

    /// Set the fallback response used once the queued responses are exhausted.
    pub fn with_default_response(mut self, resp: MockResponse) -> Self {
        self.config.default_response = resp;
        self
    }

    /// Build and start the mock server, returning a ready-to-use handle.
    pub async fn build(self) -> MockLlmServer {
        MockLlmServer::start(self.config).await
    }
}

// ---------------------------------------------------------------------------
// Internal: accept loop & request handling
// ---------------------------------------------------------------------------

/// Background accept loop. Runs until `shutdown_rx` signals true.
async fn accept_loop(
    listener: TcpListener,
    config: Arc<MockServerConfig>,
    mut shutdown_rx: watch::Receiver<bool>,
    captured_requests: Arc<Mutex<Vec<String>>>,
) {
    let response_idx = Arc::new(Mutex::new(vec![0usize; config.routes.len() + 1]));

    loop {
        tokio::select! {
            res = shutdown_rx.changed() => {
                if res.is_err() || *shutdown_rx.borrow() {
                    break;
                }
            }
            accept_result = listener.accept() => {
                match accept_result {
                    Ok((stream, _addr)) => {
                        let cfg = Arc::clone(&config);
                        let idx = Arc::clone(&response_idx);
                        let cap = Arc::clone(&captured_requests);
                        tokio::spawn(async move {
                            if let Err(e) = handle_connection(stream, cfg, idx, cap).await {
                                tracing::debug!("mock server connection error: {}", e);
                            }
                        });
                    }
                    Err(e) => {
                        tracing::debug!("mock server accept error: {}", e);
                    }
                }
            }
        }
    }
}

/// Handle a single HTTP connection. Reads the request, determines the
/// response from the config, and writes raw HTTP back.
async fn handle_connection(
    mut stream: tokio::net::TcpStream,
    config: Arc<MockServerConfig>,
    response_idx: Arc<Mutex<Vec<usize>>>,
    captured_requests: Arc<Mutex<Vec<String>>>,
) -> std::io::Result<()> {
    // Drain the full request (headers + content-length body) before responding:
    // a single `read` can return a partial request, which would truncate the
    // captured body or break the pipe on large payloads.
    let mut received = Vec::new();
    let mut buf = [0u8; 8192];
    let mut expected: Option<usize> = None;
    let mut body_start = 0usize;
    loop {
        let n = stream.read(&mut buf).await?;
        if n == 0 {
            return Ok(());
        }
        received.extend_from_slice(&buf[..n]);
        if expected.is_none() {
            if let Some(headers_end) = received.windows(4).position(|window| window == b"\r\n\r\n")
            {
                let headers = String::from_utf8_lossy(&received[..headers_end]).to_lowercase();
                let length: usize = headers
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length:"))
                    .and_then(|value| value.trim().parse().ok())
                    .unwrap_or(0);
                body_start = headers_end + 4;
                expected = Some(body_start + length);
            }
        }
        if expected.is_some_and(|total| received.len() >= total) {
            break;
        }
    }

    let request = String::from_utf8_lossy(&received);

    // Capture the JSON body (everything after the blank line separator).
    if body_start > 0 {
        let body = request[body_start..].trim().to_string();
        if !body.is_empty() {
            captured_requests.lock().await.push(body);
        }
    }

    // Handle POST /v1/chat/completions and /v1/completions
    let is_post = request.starts_with("POST");
    let is_chat = is_post && request.contains("/v1/chat/completions");
    let is_completion = is_post && request.contains("/v1/completions") && !is_chat;
    // A streaming request must be answered with SSE, not a plain JSON body —
    // otherwise the client's streaming parser gets no events and the run stalls.
    let is_streaming = request.contains("\"stream\":true") || request.contains("\"stream\": true");

    if !is_chat && !is_completion {
        let response = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n";
        stream.write_all(response.as_bytes()).await?;
        return Ok(());
    }

    // Apply configured latency
    if config.latency_ms > 0 {
        tokio::time::sleep(std::time::Duration::from_millis(config.latency_ms)).await;
    }

    // Pick the next response: from the first route whose marker is in the
    // body, else from the main queue (slot 0).
    let body = request.get(body_start..).unwrap_or_default();
    let route = config
        .routes
        .iter()
        .position(|r| body.contains(r.marker.as_str()));
    let (queue, default) = match route {
        Some(r) => (
            &config.routes[r].responses,
            &config.routes[r].default_response,
        ),
        None => (&config.responses, &config.default_response),
    };
    let slot = route.map_or(0, |r| r + 1);
    let mock_response = {
        let mut idx = response_idx.lock().await;
        if idx[slot] < queue.len() {
            let resp = queue[idx[slot]].clone();
            idx[slot] += 1;
            resp
        } else {
            default.clone()
        }
    };

    let effective_usage = if config.usage_explicit
        || body.len() < 1_024
        || matches!(
            mock_response,
            MockResponse::Error { .. } | MockResponse::ErrorWithHeaders { .. }
        ) {
        config.usage
    } else {
        // O(1) simulated prompt token count for tests without explicit `.with_usage(...)`:
        // avoids ~1.5s debug-mode BPE tokenization on 120 KB tool-schema bodies while
        // staying comfortably above the 0.60 prompt-floor check on every armed prompt.
        let approx_prompt_tokens = body.len().max(10);
        let prompt_tokens = u32::try_from(approx_prompt_tokens).unwrap_or(u32::MAX / 2);
        let completion_tokens = config.usage.completion_tokens;
        MockUsage {
            prompt_tokens,
            completion_tokens,
            total_tokens: prompt_tokens.saturating_add(completion_tokens),
        }
    };

    match mock_response {
        MockResponse::Text(text) => {
            if is_streaming {
                write_sse_text_response(&mut stream, &text, None, effective_usage).await?;
            } else {
                let body = format_chat_response(&config.model, &text, None, None, effective_usage);
                write_http_response(&mut stream, 200, &body, &[]).await?;
            }
        }
        MockResponse::DelayedText { text, latency_ms } => {
            if latency_ms > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(latency_ms)).await;
            }
            if is_streaming {
                write_sse_text_response(&mut stream, &text, None, effective_usage).await?;
            } else {
                let body = format_chat_response(&config.model, &text, None, None, effective_usage);
                write_http_response(&mut stream, 200, &body, &[]).await?;
            }
        }
        MockResponse::TextWithReasoning { content, reasoning } => {
            if is_streaming {
                write_sse_text_response(&mut stream, &content, Some(&reasoning), effective_usage)
                    .await?;
            } else {
                let body = format_chat_response(
                    &config.model,
                    &content,
                    Some(&reasoning),
                    None,
                    effective_usage,
                );
                write_http_response(&mut stream, 200, &body, &[]).await?;
            }
        }
        MockResponse::Finished {
            content,
            reasoning,
            finish_reason,
        } => {
            if is_streaming {
                write_sse_response(
                    &mut stream,
                    &content,
                    reasoning.as_deref(),
                    &finish_reason,
                    effective_usage,
                )
                .await?;
            } else {
                let body = format_chat_response_with_finish(
                    &config.model,
                    &content,
                    reasoning.as_deref(),
                    None,
                    Some(&finish_reason),
                    effective_usage,
                );
                write_http_response(&mut stream, 200, &body, &[]).await?;
            }
        }
        MockResponse::ToolCalls(calls) => {
            let tool_calls_json = format_tool_calls(&calls);
            let body = format_chat_response(
                &config.model,
                "",
                None,
                Some(&tool_calls_json),
                effective_usage,
            );
            write_http_response(&mut stream, 200, &body, &[]).await?;
        }
        MockResponse::Error { status, body } => {
            write_http_response(&mut stream, status, &body, &[]).await?;
        }
        MockResponse::ErrorWithHeaders {
            status,
            body,
            headers,
        } => {
            let header_refs: Vec<(&str, &str)> = headers
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect();
            write_http_response(&mut stream, status, &body, &header_refs).await?;
        }
    }

    Ok(())
}

/// Format a JSON body conforming to the OpenAI chat completions response
/// schema.
fn format_chat_response(
    model: &str,
    content: &str,
    reasoning: Option<&str>,
    tool_calls: Option<&str>,
    usage: MockUsage,
) -> String {
    format_chat_response_with_finish(model, content, reasoning, tool_calls, None, usage)
}

/// [`format_chat_response`] with an explicit `finish_reason` override.
fn format_chat_response_with_finish(
    model: &str,
    content: &str,
    reasoning: Option<&str>,
    tool_calls: Option<&str>,
    finish_override: Option<&str>,
    usage: MockUsage,
) -> String {
    let tool_calls_field = match tool_calls {
        Some(tc) => format!(r#","tool_calls":{}"#, tc),
        None => String::new(),
    };

    let reasoning_field = match reasoning {
        Some(r) => {
            let escaped = serde_json::to_string(r).unwrap_or_else(|_| "\"\"".to_string());
            format!(r#","reasoning_content":{}"#, escaped)
        }
        None => String::new(),
    };

    let finish_reason = finish_override.unwrap_or(if tool_calls.is_some() {
        "tool_calls"
    } else {
        "stop"
    });

    // Escape content for JSON embedding
    let escaped_content = serde_json::to_string(content).unwrap_or_else(|_| "\"\"".to_string());
    // Remove surrounding quotes since we embed it in the template
    let escaped_content = &escaped_content[1..escaped_content.len() - 1];

    format!(
        r#"{{"id":"mock-resp-1","object":"chat.completion","created":1700000000,"model":"{}","choices":[{{"index":0,"message":{{"role":"assistant","content":"{}"{}{}}},"finish_reason":"{}"}}],"usage":{{"prompt_tokens":{},"completion_tokens":{},"total_tokens":{}}}}}"#,
        model,
        escaped_content,
        reasoning_field,
        tool_calls_field,
        finish_reason,
        usage.prompt_tokens,
        usage.completion_tokens,
        usage.total_tokens,
    )
}

/// Write a Server-Sent Events (SSE) streaming chat response: the content as a
/// single delta chunk, a final `finish_reason:"stop"` chunk with usage, then
/// `[DONE]` — chunked-transfer-encoded like a real OpenAI-compatible stream.
async fn write_sse_text_response(
    stream: &mut tokio::net::TcpStream,
    content: &str,
    reasoning: Option<&str>,
    usage: MockUsage,
) -> std::io::Result<()> {
    write_sse_response(stream, content, reasoning, "stop", usage).await
}

/// [`write_sse_text_response`] with an explicit final `finish_reason`. An
/// empty `content` emits no content delta at all.
async fn write_sse_response(
    stream: &mut tokio::net::TcpStream,
    content: &str,
    reasoning: Option<&str>,
    finish_reason: &str,
    usage: MockUsage,
) -> std::io::Result<()> {
    use tokio::io::AsyncWriteExt;

    let escaped = serde_json::to_string(content).unwrap_or_else(|_| "\"\"".to_string());
    let escaped = &escaped[1..escaped.len() - 1];

    let reasoning_event = if let Some(r) = reasoning {
        let escaped_r = serde_json::to_string(r).unwrap_or_else(|_| "\"\"".to_string());
        let escaped_r = &escaped_r[1..escaped_r.len() - 1];
        format!("data: {{\"choices\":[{{\"index\":0,\"delta\":{{\"reasoning_content\":\"{}\"}},\"finish_reason\":null}}]}}\n\n", escaped_r)
    } else {
        String::new()
    };

    let content_event = if content.is_empty() && finish_reason != "stop" {
        String::new()
    } else {
        format!("data: {{\"choices\":[{{\"index\":0,\"delta\":{{\"content\":\"{}\"}},\"finish_reason\":null}}]}}\n\n", escaped)
    };
    let events = format!(
        "{}{}data: {{\"choices\":[{{\"index\":0,\"delta\":{{}},\"finish_reason\":\"{}\"}}],\"usage\":{{\"prompt_tokens\":{},\"completion_tokens\":{},\"total_tokens\":{}}}}}\n\n\
         data: [DONE]\n\n",
        reasoning_event,
        content_event,
        finish_reason,
        usage.prompt_tokens,
        usage.completion_tokens,
        usage.total_tokens,
    );
    let chunk = format!("{:X}\r\n{}\r\n", events.len(), events);
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{}0\r\n\r\n",
        chunk
    );
    stream.write_all(response.as_bytes()).await?;
    stream.shutdown().await
}

/// Serialize a list of [`MockToolCall`]s into the JSON array format expected
/// by the OpenAI API.
fn format_tool_calls(calls: &[MockToolCall]) -> String {
    let items: Vec<String> = calls
        .iter()
        .map(|c| {
            // Escape arguments string for safe JSON embedding
            let escaped_args =
                serde_json::to_string(&c.arguments).unwrap_or_else(|_| "\"{}\"".to_string());
            format!(
                r#"{{"id":"{}","type":"function","function":{{"name":"{}","arguments":{}}}}}"#,
                c.id, c.name, escaped_args,
            )
        })
        .collect();
    format!("[{}]", items.join(","))
}

/// Write a full HTTP/1.1 response to the stream.
async fn write_http_response(
    stream: &mut tokio::net::TcpStream,
    status: u16,
    body: &str,
    extra_headers: &[(&str, &str)],
) -> std::io::Result<()> {
    let status_text = match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Error",
    };

    let mut extra = String::new();
    for (key, value) in extra_headers {
        extra.push_str(&format!("{}: {}\r\n", key, value));
    }

    let response = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{}Connection: close\r\n\r\n{}",
        status,
        status_text,
        body.len(),
        extra,
        body,
    );

    stream.write_all(response.as_bytes()).await
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[path = "../../tests/unit/testing/mock_api/mock_api_test.rs"]
mod tests;
