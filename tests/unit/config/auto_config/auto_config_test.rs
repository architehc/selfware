use super::*;

#[test]
fn test_detect_backend() {
    assert_eq!(detect_backend("vllm"), BackendType::Vllm);
    assert_eq!(detect_backend("sglang"), BackendType::Sglang);
    assert_eq!(detect_backend("ollama"), BackendType::Ollama);
    assert_eq!(detect_backend("openai"), BackendType::OpenAI);
    assert_eq!(
        detect_backend("selfware-rust-native"),
        BackendType::InProcessRust
    );
    assert_eq!(
        detect_backend("in-process-rust"),
        BackendType::InProcessRust
    );
    assert_eq!(detect_backend("selfware"), BackendType::InProcessRust);
    assert_eq!(detect_backend("random"), BackendType::Unknown);
}

#[test]
fn test_backend_name() {
    assert_eq!(BackendType::Vllm.name(), "vLLM");
    assert_eq!(BackendType::Sglang.name(), "SGLang");
    assert_eq!(BackendType::InProcessRust.name(), "selfware-rust-native");
}

#[test]
fn test_configurator_new() {
    let c = AutoConfigurator::new("http://localhost:8000/v1", Some("test-key"));
    assert_eq!(c.endpoint, "http://localhost:8000/v1");
    assert_eq!(c.api_key.as_deref(), Some("test-key"));
}

#[test]
fn test_configurator_strips_trailing_slash() {
    let c = AutoConfigurator::new("http://localhost:8000/v1/", None);
    assert_eq!(c.endpoint, "http://localhost:8000/v1");
}

// ── generate_config: never emit a config the loader rejects ─────────────

/// Minimal OpenAI-ish HTTP server: serves `/models` reporting the given
/// `max_model_len` and a canned non-streaming chat completion. Raw TCP in
/// a background thread — no async runtime needed on the serving side.
fn spawn_mock_server(max_model_len: u64) -> String {
    use std::io::{BufRead, BufReader, Write};

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { break };
            let mut reader = BufReader::new(stream);
            // Read the request line + headers (body not needed).
            let mut request_line = String::new();
            if reader.read_line(&mut request_line).is_err() {
                continue;
            }
            loop {
                let mut line = String::new();
                match reader.read_line(&mut line) {
                    Ok(0) => break,
                    Ok(_) => {
                        if line == "\r\n" {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
            let body = if request_line.contains("/models") {
                format!(
                    r#"{{"data":[{{"id":"m0","root":"m0","owned_by":"vllm","max_model_len":{}}}]}}"#,
                    max_model_len
                )
            } else {
                // chat/completions (streaming probe only checks the status)
                r#"{"choices":[{"message":{"content":"HELLO_SELFWARE"}}],"usage":{"prompt_tokens":1,"completion_tokens":1,"total_tokens":2}}"#.to_string()
            };
            let response = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
            let mut stream = reader.into_inner();
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.flush();
        }
    });
    format!("http://{}/v1", addr)
}

#[tokio::test]
async fn test_generate_config_zero_max_model_len_uses_conservative_context() {
    // A /models listing WITHOUT a usable max_model_len (0) used to produce
    // context_length=0 / token_budget=0 — a config the loader rejects.
    let url = spawn_mock_server(0);
    let configurator = AutoConfigurator::new(&url, None);
    let config = configurator.generate_config("m0").await.unwrap();
    assert_eq!(
        config.context_length,
        crate::config::UNKNOWN_MODEL_CONTEXT_LENGTH,
        "unknown context must fall back to the conservative default, not 0"
    );
    assert!(
        config.agent.token_budget > 0,
        "token_budget must never be 0 in a generated config"
    );
    // And the whole thing passes the same validation a disk read applies.
    config.validate().unwrap();
}

#[tokio::test]
async fn test_generate_config_uses_reported_context_length() {
    let url = spawn_mock_server(131072);
    let configurator = AutoConfigurator::new(&url, None);
    let config = configurator.generate_config("m0").await.unwrap();
    assert_eq!(config.context_length, 131072);
    // context minus output+overhead headroom, unchanged from before.
    assert_eq!(config.agent.token_budget, 131072 - (16384 + 50_000));
    config.validate().unwrap();
}

#[tokio::test]
async fn test_generate_config_applies_profile_pinned_context_and_budget() {
    // When the server advertises a 1M context window (1,048,576), generate_config
    // for a profile-pinned model (e.g. qwen38-flash-next) must NOT blindly emit 1M.
    // It must apply the deliberate operational measured window (163,840) and standard
    // 60% budget (98,304) alongside concurrency limits.
    let url = spawn_mock_server(1_048_576);
    let configurator = AutoConfigurator::new(&url, None);
    let config = configurator
        .generate_config("qwen38-flash-next")
        .await
        .unwrap();

    assert_eq!(
        config.context_length, 163_840,
        "wizard must honor profile-pinned operational context length instead of 1M"
    );
    assert_eq!(
        config.agent.token_budget, 98_304,
        "wizard must derive standard 60% budget (98,304) from 350,000 context"
    );
    assert_eq!(config.concurrency.max_streams, 8);
    assert_eq!(config.concurrency.max_global, 16);
    assert_eq!(config.agent.max_call_secs, Some(1_628));
    assert!(!config.agent.native_function_calling);
    assert!(config.agent.streaming);
    config.validate().unwrap();
}

#[tokio::test]
async fn test_fetch_models_rejects_error_status_and_redacts_endpoint() {
    use std::io::{BufRead, BufReader, Write};

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        if let Ok((stream, _)) = listener.accept() {
            let mut reader = BufReader::new(stream);
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
            }
            let body = r#"{"error":{"message":"unauthorized"}}"#;
            let resp = format!(
                "HTTP/1.1 401 Unauthorized\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let mut stream = reader.into_inner();
            let _ = stream.write_all(resp.as_bytes());
        }
    });

    let url = format!("http://user:supersecret@{}/v1?token=secret123", addr);
    let configurator = AutoConfigurator::new(&url, None);
    let err = configurator.fetch_models().await.unwrap_err().to_string();
    assert!(err.contains("401"), "unexpected error: {err}");
    assert!(!err.contains("supersecret"), "leaked userinfo in: {err}");
    assert!(!err.contains("secret123"), "leaked query token in: {err}");
}

#[tokio::test]
async fn test_run_tests_marks_chat_failed_on_error_payload_without_choices() {
    use std::io::{BufRead, BufReader, Write};

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming().take(2) {
            let Ok(stream) = stream else { break };
            let mut reader = BufReader::new(stream);
            let mut req_line = String::new();
            let _ = reader.read_line(&mut req_line);
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
            }
            let (status, body) = if req_line.contains("/models") {
                (
                    "200 OK",
                    r#"{"data":[{"id":"m0","root":"m0","owned_by":"vllm","max_model_len":32768}]}"#,
                )
            } else {
                ("500 Internal Server Error", r#"{"error":"backend down"}"#)
            };
            let resp = format!(
                "HTTP/1.1 {}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                status,
                body.len(),
                body
            );
            let mut stream = reader.into_inner();
            let _ = stream.write_all(resp.as_bytes());
        }
    });

    let configurator = AutoConfigurator::new(&format!("http://{}/v1", addr), None);
    let results = configurator.run_tests("m0").await.unwrap();
    assert!(
        !results.chat_works,
        "HTTP 500 JSON error body must not be reported as chat_works = true"
    );
    assert!(!results.streaming);
    assert!(!results.function_calling);
}

#[tokio::test]
async fn test_streaming_and_function_calling_refuse_plaintext_remote_with_api_key() {
    let configurator = AutoConfigurator::new("http://203.0.113.10:8000/v1", Some("sk-secret"));
    assert!(!configurator.test_streaming("m0").await);
    assert!(!configurator.test_function_calling("m0").await);
}

fn spawn_single_response_server(status: &'static str, body: &'static str) -> String {
    use std::io::{BufRead, BufReader, Write};

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        if let Ok((stream, _)) = listener.accept() {
            let mut reader = BufReader::new(stream);
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
            }
            let resp = format!(
                "HTTP/1.1 {}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                status,
                body.len(),
                body
            );
            let mut stream = reader.into_inner();
            let _ = stream.write_all(resp.as_bytes());
        }
    });
    format!("http://{}/v1", addr)
}

#[tokio::test]
async fn test_fetch_models_rejects_stub_harness_responses() {
    for payload in [
        r#"{"is_stub":true,"data":[{"id":"boot-assistant"}]}"#,
        r#"{"neural_inference":false,"data":[{"id":"boot-assistant"}]}"#,
        r#"{"data":[{"id":"boot-assistant","is_stub":true}]}"#,
        r#"{"data":[{"id":"real-model"},{"id":"stub-model","neural_inference":false}]}"#,
    ] {
        let url = spawn_single_response_server("200 OK", payload);
        let configurator = AutoConfigurator::new(&url, None);
        let err = configurator
            .fetch_models()
            .await
            .expect_err("StubHarness /models payload must be rejected");
        assert!(
            err.to_string().contains("StubHarness"),
            "unexpected error for {payload}: {err}"
        );
    }
}

#[tokio::test]
async fn test_fetch_models_skips_missing_or_blank_ids_without_fabricating_unknown() {
    let payload = r#"{"data":[
        {"owned_by":"vllm","max_model_len":32768},
        {"id":"","owned_by":"vllm"},
        {"id":"   ","owned_by":"vllm"},
        {"id":"valid-model","owned_by":"vllm","max_model_len":65536}
    ]}"#;
    let url = spawn_single_response_server("200 OK", payload);
    let configurator = AutoConfigurator::new(&url, None);
    let models = configurator.fetch_models().await.unwrap();
    assert_eq!(models.len(), 1, "only valid non-empty IDs should be kept");
    assert_eq!(models[0].id, "valid-model");
    assert_eq!(models[0].root, "valid-model");
    assert_eq!(models[0].max_model_len, 65536);
    assert!(
        !models.iter().any(|m| m.id == "unknown"),
        "missing id must never fabricate 'unknown'"
    );
}

#[tokio::test]
async fn test_fetch_models_connect_and_parse_errors_redact_url_in_alternate_format() {
    // 1. Connect error against a closed loopback port with credentials + query string.
    let closed_port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let secret_url = format!(
        "http://user:topsecretpass@127.0.0.1:{}/v1?api_key=querysecret999",
        closed_port
    );
    let configurator = AutoConfigurator::new(&secret_url, None);
    let err = configurator
        .fetch_models()
        .await
        .expect_err("connect to closed port must fail");
    let display = format!("{err}");
    let alternate = format!("{err:#}");
    let debug = format!("{err:?}");
    for rendered in [&display, &alternate, &debug] {
        assert!(
            !rendered.contains("topsecretpass"),
            "leaked userinfo password in: {rendered}"
        );
        assert!(
            !rendered.contains("querysecret999"),
            "leaked query secret in: {rendered}"
        );
    }

    // 2. Body-read / invalid JSON error against an endpoint carrying credentials + query string.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        use std::io::{BufRead, BufReader, Write};
        if let Ok((stream, _)) = listener.accept() {
            let mut reader = BufReader::new(stream);
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
            }
            // Advertise 512 bytes then close immediately to trigger a reqwest body-read error.
            let resp = "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 512\r\nconnection: close\r\n\r\n{\"data\":";
            let mut stream = reader.into_inner();
            let _ = stream.write_all(resp.as_bytes());
        }
    });
    let body_err_url = format!("http://user:bodypass42@{}/v1?api_key=bodyquery88", addr);
    let configurator = AutoConfigurator::new(&body_err_url, None);
    let err = configurator
        .fetch_models()
        .await
        .expect_err("truncated /models body must fail");
    let display = format!("{err}");
    let alternate = format!("{err:#}");
    let debug = format!("{err:?}");
    for rendered in [&display, &alternate, &debug] {
        assert!(
            !rendered.contains("bodypass42"),
            "leaked userinfo password in body error: {rendered}"
        );
        assert!(
            !rendered.contains("bodyquery88"),
            "leaked query secret in body error: {rendered}"
        );
    }
}

#[tokio::test]
async fn test_detect_capabilities_classifies_in_process_rust_native_server() {
    use std::io::{BufRead, BufReader, Write};

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { break };
            let mut reader = BufReader::new(stream);
            let mut request_line = String::new();
            if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
                continue;
            }
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
            }
            let body = if request_line.contains("/models") {
                r#"{"data":[{"id":"boot-fg","root":"boot-fg","owned_by":"selfware-rust-native","max_model_len":32768}]}"#.to_string()
            } else {
                r#"{"choices":[{"message":{"content":"ok"}}],"usage":{"prompt_tokens":1,"completion_tokens":1,"total_tokens":2}}"#.to_string()
            };
            let response = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let mut stream = reader.into_inner();
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.flush();
        }
    });

    let url = format!("http://{addr}/v1");
    let configurator = AutoConfigurator::new(&url, None);
    let results = configurator.run_tests("boot-fg").await.unwrap();
    assert_eq!(results.backend_type, Some(BackendType::InProcessRust));
}

#[tokio::test]
async fn test_auto_configurator_rejects_ssrf_without_connecting() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    // Bind a real loopback listener to prove nonstandard loopback (`0x7f000001`)
    // is rejected before any TCP connection attempt hits the socket.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let socket_hit = Arc::new(AtomicBool::new(false));
    let hit_bg = Arc::clone(&socket_hit);
    let accept_task = tokio::spawn(async move {
        if listener.accept().await.is_ok() {
            hit_bg.store(true, Ordering::SeqCst);
        }
    });

    let hex_loopback = format!("http://0x7f000001:{port}/v1");
    let hex_cfg = AutoConfigurator::new(&hex_loopback, None);
    let hex_err = hex_cfg
        .fetch_models()
        .await
        .expect_err("nonstandard hex loopback must fail closed before TCP connect");
    assert!(
        hex_err.to_string().contains("SSRF"),
        "expected SSRF error for nonstandard loopback, got: {hex_err:#}"
    );
    assert!(
        hex_cfg.run_tests("any-model").await.is_err(),
        "run_tests must also fail closed on nonstandard loopback"
    );
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(
        !socket_hit.load(Ordering::SeqCst),
        "SSRF guard must block http://0x7f000001:<port>/v1 before opening a socket"
    );
    accept_task.abort();

    // Link-local metadata IMDS URL with embedded credentials + query must fail closed and redact secrets.
    let imds_url = "http://user:imdssecret99@169.254.169.254/latest/meta-data/v1?api_key=imdsq77";
    let imds_cfg = AutoConfigurator::new(imds_url, None);
    let imds_err = imds_cfg
        .fetch_models()
        .await
        .expect_err("IMDS metadata URL must fail closed");
    let rendered = format!("{imds_err:#}");
    assert!(
        rendered.contains("SSRF"),
        "expected SSRF error for IMDS URL, got: {rendered}"
    );
    assert!(
        !rendered.contains("imdssecret99") && !rendered.contains("imdsq77"),
        "SSRF error must redact credentials and query secrets: {rendered}"
    );
}
