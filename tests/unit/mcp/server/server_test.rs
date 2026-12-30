use super::*;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};

/// Helper: initialize a server so post-init methods can be tested.
async fn initialize_server(server: &McpServer) {
    let req = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(0)),
        method: "initialize".to_string(),
        params: Some(serde_json::json!({})),
    };
    server.handle_request(&req).await;
}

/// Serializes tests that mutate SELFWARE_MCP_ALLOW_DESTRUCTIVE
/// (process-wide env state) so they don't race each other.
static DESTRUCTIVE_ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Set or clear SELFWARE_MCP_ALLOW_DESTRUCTIVE. Callers must hold
/// DESTRUCTIVE_ENV_LOCK for the whole test.
fn set_destructive_opt_in(value: Option<&str>) {
    // SAFETY: every test that touches this variable serializes on
    // DESTRUCTIVE_ENV_LOCK; the code under test only reads it.
    unsafe {
        match value {
            Some(v) => std::env::set_var("SELFWARE_MCP_ALLOW_DESTRUCTIVE", v),
            None => std::env::remove_var("SELFWARE_MCP_ALLOW_DESTRUCTIVE"),
        }
    }
}

#[test]
fn test_json_rpc_request_parsing() {
    let json = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}"#;
    let request: JsonRpcRequest = serde_json::from_str(json).unwrap();

    assert_eq!(request.jsonrpc, "2.0");
    assert_eq!(request.id, Some(Value::from(1)));
    assert_eq!(request.method, "initialize");
    assert!(request.params.is_some());
}

#[test]
fn test_json_rpc_request_notification_parsing() {
    let json = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
    let request: JsonRpcRequest = serde_json::from_str(json).unwrap();

    assert_eq!(request.method, "notifications/initialized");
    assert!(request.id.is_none());
    assert!(request.params.is_none());
}

#[test]
fn test_json_rpc_response_serialization() {
    let response = JsonRpcResponse {
        jsonrpc: "2.0",
        id: Value::from(1),
        result: Some(serde_json::json!({"ok": true})),
        error: None,
    };
    let json = serde_json::to_string(&response).unwrap();
    assert!(json.contains("\"jsonrpc\":\"2.0\""));
    assert!(json.contains("\"id\":1"));
    assert!(json.contains("\"ok\":true"));
    // error field should be skipped
    assert!(!json.contains("\"error\""));
}

#[test]
fn test_json_rpc_error_response_serialization() {
    let response = JsonRpcResponse {
        jsonrpc: "2.0",
        id: Value::from(2),
        result: None,
        error: Some(JsonRpcError {
            code: METHOD_NOT_FOUND,
            message: "Method not found".to_string(),
            data: None,
        }),
    };
    let json = serde_json::to_string(&response).unwrap();
    assert!(json.contains("\"code\":-32601"));
    assert!(json.contains("\"Method not found\""));
    // result field should be skipped
    assert!(!json.contains("\"result\""));
}

#[test]
fn test_json_rpc_error_display() {
    let err = JsonRpcError {
        code: -32601,
        message: "Method not found".to_string(),
        data: None,
    };
    assert_eq!(
        format!("{}", err),
        "JSON-RPC error -32601: Method not found"
    );
}

#[tokio::test]
async fn test_handle_initialize() {
    let server = McpServer::new();

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(1)),
        method: "initialize".to_string(),
        params: Some(serde_json::json!({
            "protocolVersion": "2024-11-05",
            "clientInfo": {
                "name": "test-client",
                "version": "1.0.0"
            }
        })),
    };

    let response = server.handle_request(&request).await.unwrap();
    assert!(response.error.is_none());

    let result = response.result.unwrap();
    assert_eq!(
        result.get("protocolVersion").and_then(|v| v.as_str()),
        Some(MCP_PROTOCOL_VERSION)
    );
    assert_eq!(
        result
            .get("serverInfo")
            .and_then(|i| i.get("name"))
            .and_then(|n| n.as_str()),
        Some("selfware")
    );
    assert!(result.get("capabilities").is_some());
    assert!(server.initialized.load(Ordering::SeqCst));
}

#[tokio::test]
async fn test_handle_tools_list() {
    let server = McpServer::new();
    initialize_server(&server).await;

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(2)),
        method: "tools/list".to_string(),
        params: None,
    };

    let response = server.handle_request(&request).await.unwrap();
    assert!(response.error.is_none());

    let result = response.result.unwrap();
    let tools = result.get("tools").and_then(|t| t.as_array()).unwrap();
    // ToolRegistry::new() registers many tools; check that we got a reasonable number
    assert!(tools.len() > 10, "Expected many tools, got {}", tools.len());

    // Verify tool structure
    let first_tool = &tools[0];
    assert!(first_tool.get("name").is_some());
    assert!(first_tool.get("description").is_some());
    assert!(first_tool.get("inputSchema").is_some());
}

#[tokio::test]
async fn test_handle_tools_call_missing_params() {
    let server = McpServer::new();
    initialize_server(&server).await;

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(3)),
        method: "tools/call".to_string(),
        params: None,
    };

    let response = server.handle_request(&request).await.unwrap();
    assert!(response.error.is_some());
    assert_eq!(response.error.as_ref().unwrap().code, INVALID_PARAMS);
}

#[tokio::test]
async fn test_handle_tools_call_missing_name() {
    let server = McpServer::new();
    initialize_server(&server).await;

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(4)),
        method: "tools/call".to_string(),
        params: Some(serde_json::json!({"arguments": {}})),
    };

    let response = server.handle_request(&request).await.unwrap();
    assert!(response.error.is_some());
    assert_eq!(response.error.as_ref().unwrap().code, INVALID_PARAMS);
}

#[tokio::test]
async fn test_handle_tools_call_unknown_tool() {
    let server = McpServer::new();
    initialize_server(&server).await;

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(5)),
        method: "tools/call".to_string(),
        params: Some(serde_json::json!({
            "name": "nonexistent_tool_xyz",
            "arguments": {}
        })),
    };

    let response = server.handle_request(&request).await.unwrap();
    assert!(response.error.is_none());
    // Tool errors are returned as isError content, not JSON-RPC errors
    let result = response.result.unwrap();
    assert_eq!(result.get("isError").and_then(|v| v.as_bool()), Some(true));
}

#[tokio::test]
async fn test_handle_tools_call_blocks_dangerous_shell_command() {
    // Regression test: an MCP client (any external tool speaking the
    // protocol) used to be able to invoke any registered tool, including
    // shell_exec, with none of the src/safety/ checks applied at all.
    let server = McpServer::new();
    initialize_server(&server).await;

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(7)),
        method: "tools/call".to_string(),
        params: Some(serde_json::json!({
            "name": "shell_exec",
            "arguments": {"command": "rm -rf /"}
        })),
    };

    let response = server.handle_request(&request).await.unwrap();
    assert!(response.error.is_none());
    let result = response.result.unwrap();
    assert_eq!(result.get("isError").and_then(|v| v.as_bool()), Some(true));
    let text = result["content"][0]["text"].as_str().unwrap_or("");
    assert!(
        text.contains("Blocked by safety checker"),
        "expected the dangerous command to be blocked, got: {text}"
    );
}

#[tokio::test]
async fn test_handle_tools_call_allows_safe_shell_command() {
    // shell_exec is classified destructive, so over MCP it needs the
    // operator opt-in (see mcp_destructive_tools_allowed).
    let _guard = DESTRUCTIVE_ENV_LOCK.lock().await;
    set_destructive_opt_in(Some("1"));
    let server = McpServer::new();
    initialize_server(&server).await;

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(8)),
        method: "tools/call".to_string(),
        params: Some(serde_json::json!({
            "name": "shell_exec",
            "arguments": {"command": "echo hello"}
        })),
    };

    let response = server.handle_request(&request).await.unwrap();
    let result = response.result.unwrap();
    let text = result["content"][0]["text"].as_str().unwrap_or("");
    assert!(
        !text.contains("Blocked by safety checker"),
        "expected the safe command to run, got: {text}"
    );
    set_destructive_opt_in(None);
}

#[tokio::test]
async fn test_handle_resources_list() {
    let server = McpServer::new();
    initialize_server(&server).await;

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(6)),
        method: "resources/list".to_string(),
        params: None,
    };

    let response = server.handle_request(&request).await.unwrap();
    assert!(response.error.is_none());

    let result = response.result.unwrap();
    let resources = result.get("resources").and_then(|r| r.as_array()).unwrap();
    assert_eq!(resources.len(), 3);

    // Check URIs
    let uris: Vec<&str> = resources
        .iter()
        .filter_map(|r| r.get("uri").and_then(|u| u.as_str()))
        .collect();
    assert!(uris.contains(&"selfware://project/files"));
    assert!(uris.contains(&"selfware://project/structure"));
    assert!(uris.contains(&"selfware://config"));
}

#[tokio::test]
async fn test_handle_resources_read_missing_params() {
    let server = McpServer::new();
    initialize_server(&server).await;

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(7)),
        method: "resources/read".to_string(),
        params: None,
    };

    let response = server.handle_request(&request).await.unwrap();
    assert!(response.error.is_some());
    assert_eq!(response.error.as_ref().unwrap().code, INVALID_PARAMS);
}

#[tokio::test]
async fn test_handle_resources_read_unknown_uri() {
    let server = McpServer::new();
    initialize_server(&server).await;

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(8)),
        method: "resources/read".to_string(),
        params: Some(serde_json::json!({"uri": "selfware://unknown"})),
    };

    let response = server.handle_request(&request).await.unwrap();
    assert!(response.error.is_some());
    assert_eq!(response.error.as_ref().unwrap().code, INVALID_PARAMS);
}

#[tokio::test]
async fn test_handle_resources_read_project_files() {
    let server = McpServer::new();
    initialize_server(&server).await;

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(9)),
        method: "resources/read".to_string(),
        params: Some(serde_json::json!({"uri": "selfware://project/files"})),
    };

    let response = server.handle_request(&request).await.unwrap();
    assert!(response.error.is_none());

    let result = response.result.unwrap();
    assert!(result.get("contents").is_some());
}

#[tokio::test]
async fn test_handle_resources_read_project_structure() {
    let server = McpServer::new();
    initialize_server(&server).await;

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(10)),
        method: "resources/read".to_string(),
        params: Some(serde_json::json!({"uri": "selfware://project/structure"})),
    };

    let response = server.handle_request(&request).await.unwrap();
    assert!(response.error.is_none());

    let result = response.result.unwrap();
    let contents = result.get("contents").and_then(|c| c.as_array()).unwrap();
    assert!(!contents.is_empty());
}

#[tokio::test]
async fn test_handle_method_not_found() {
    let server = McpServer::new();
    initialize_server(&server).await;

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(11)),
        method: "unknown/method".to_string(),
        params: None,
    };

    let response = server.handle_request(&request).await.unwrap();
    assert!(response.error.is_some());
    assert_eq!(response.error.as_ref().unwrap().code, METHOD_NOT_FOUND);
}

#[tokio::test]
async fn test_handle_ping() {
    let server = McpServer::new();

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(12)),
        method: "ping".to_string(),
        params: None,
    };

    let response = server.handle_request(&request).await.unwrap();
    assert!(response.error.is_none());
    assert!(response.result.is_some());
}

#[tokio::test]
async fn test_handle_notification_no_response() {
    let server = McpServer::new();

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: None, // Notification
        method: "notifications/initialized".to_string(),
        params: None,
    };

    let response = server.handle_request(&request).await;
    assert!(
        response.is_none(),
        "Notifications should not produce a response"
    );
}

#[tokio::test]
async fn test_content_length_framing_roundtrip() {
    let message_body = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;

    // Write
    let mut buffer: Vec<u8> = Vec::new();
    write_message(&mut buffer, message_body).await.unwrap();

    let expected = format!(
        "Content-Length: {}\r\n\r\n{}",
        message_body.len(),
        message_body
    );
    assert_eq!(String::from_utf8(buffer.clone()).unwrap(), expected);

    // Read back — auto-detection must pick Content-Length framing.
    let mut reader = BufReader::new(buffer.as_slice());
    let (read_back, framing) = read_message(&mut reader).await.unwrap().unwrap();
    assert_eq!(read_back, message_body);
    assert_eq!(framing, Framing::ContentLength);
}

#[tokio::test]
async fn test_read_message_eof() {
    let empty: &[u8] = b"";
    let mut reader = BufReader::new(empty);
    let result = read_message(&mut reader).await.unwrap();
    assert!(result.is_none());
}

// -----------------------------------------------------------------------
// Wire framing: auto-detection and framing-matched responses (P0-8)
//
// The MCP stdio spec (2024-11-05) frames messages as newline-delimited
// JSON-RPC, but this server originally only spoke LSP-style
// Content-Length framing — spec-standard clients got zero bytes back and
// the server looked dead. The server now auto-detects the framing per
// message and answers in the same framing.
// -----------------------------------------------------------------------

#[tokio::test]
async fn test_newline_framing_roundtrip() {
    let message_body = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;

    let mut buffer: Vec<u8> = Vec::new();
    write_framed_message(&mut buffer, message_body, Framing::NewlineDelimited)
        .await
        .unwrap();

    // On the wire: exactly the body plus a trailing newline, no headers.
    let on_wire = String::from_utf8(buffer.clone()).unwrap();
    assert_eq!(on_wire, format!("{}\n", message_body));

    let mut reader = BufReader::new(buffer.as_slice());
    let (read_back, framing) = read_message(&mut reader).await.unwrap().unwrap();
    assert_eq!(read_back, message_body);
    assert_eq!(framing, Framing::NewlineDelimited);

    // After the message, the next read must hit clean EOF.
    let eof = read_message(&mut reader).await.unwrap();
    assert!(eof.is_none());
}

#[tokio::test]
async fn test_detect_framing_per_message() {
    // A Content-Length message followed by a newline-delimited one on the
    // same stream must each be detected correctly.
    let cl_body = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
    let nl_body = r#"{"jsonrpc":"2.0","id":2,"method":"ping"}"#;

    let mut buffer: Vec<u8> = Vec::new();
    write_message(&mut buffer, cl_body).await.unwrap();
    write_framed_message(&mut buffer, nl_body, Framing::NewlineDelimited)
        .await
        .unwrap();

    let mut reader = BufReader::new(buffer.as_slice());
    let (body1, framing1) = read_message(&mut reader).await.unwrap().unwrap();
    assert_eq!(
        (body1.as_str(), framing1),
        (cl_body, Framing::ContentLength)
    );
    let (body2, framing2) = read_message(&mut reader).await.unwrap().unwrap();
    assert_eq!(
        (body2.as_str(), framing2),
        (nl_body, Framing::NewlineDelimited)
    );
    assert!(read_message(&mut reader).await.unwrap().is_none());
}

/// A newline-delimited message that arrives byte-by-byte must still be
/// read as one message (BufReader awaits the rest of the line).
#[tokio::test]
async fn test_newline_framing_partial_writes() {
    let body = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#;

    let (client, mut server_side) = tokio::io::duplex(4096);
    let writer = tokio::spawn(async move {
        for chunk in body.as_bytes().chunks(7) {
            server_side.write_all(chunk).await.unwrap();
            server_side.flush().await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
        }
        server_side.write_all(b"\n").await.unwrap();
        server_side.flush().await.unwrap();
    });

    let mut reader = BufReader::new(client);
    let (recovered, framing) = read_message(&mut reader).await.unwrap().unwrap();
    assert_eq!(recovered, body);
    assert_eq!(framing, Framing::NewlineDelimited);
    writer.await.unwrap();
}

// -- Full serve_io sessions over in-memory duplex streams ---------------

/// Spin up `serve_io` on one end of a duplex pair; return the client end.
fn spawn_test_server() -> (tokio::io::DuplexStream, tokio::task::JoinHandle<Result<()>>) {
    let server = Arc::new(McpServer::new());
    let (client, server_side) = tokio::io::duplex(1024 * 1024);
    let (server_in, server_out) = tokio::io::split(server_side);
    let handle = tokio::spawn(serve_io(server, server_in, server_out));
    (client, handle)
}

/// Send one newline-delimited request and read the newline-delimited
/// response, asserting the wire shape (single line, no headers).
async fn newline_roundtrip(
    writer: &mut tokio::io::WriteHalf<tokio::io::DuplexStream>,
    reader: &mut BufReader<tokio::io::ReadHalf<tokio::io::DuplexStream>>,
    request: &str,
) -> Value {
    writer.write_all(request.as_bytes()).await.unwrap();
    writer.write_all(b"\n").await.unwrap();
    writer.flush().await.unwrap();

    let mut line = String::new();
    let n = reader.read_line(&mut line).await.unwrap();
    assert!(n > 0, "server must answer a newline-delimited request");
    assert!(
        !line.starts_with("Content-Length:"),
        "newline-delimited request must not get a header-framed response: {:?}",
        line
    );
    serde_json::from_str(&line).unwrap_or_else(|e| panic!("response is not JSON: {e}: {line:?}"))
}

/// Send one Content-Length framed request and read the response,
/// asserting the exact LSP-style wire shape.
async fn content_length_roundtrip(
    writer: &mut tokio::io::WriteHalf<tokio::io::DuplexStream>,
    reader: &mut BufReader<tokio::io::ReadHalf<tokio::io::DuplexStream>>,
    request: &str,
) -> Value {
    write_message(writer, request).await.unwrap();

    let mut header = String::new();
    let n = reader.read_line(&mut header).await.unwrap();
    assert!(n > 0, "server must answer a Content-Length request");
    let length: usize = header
        .strip_prefix("Content-Length: ")
        .unwrap_or_else(|| panic!("expected Content-Length header, got: {header:?}"))
        .trim()
        .parse()
        .expect("Content-Length must be a number");
    let mut blank = String::new();
    reader.read_line(&mut blank).await.unwrap();
    assert_eq!(blank, "\r\n", "expected CRLF after headers");

    let mut buf = vec![0u8; length];
    reader.read_exact(&mut buf).await.unwrap();
    serde_json::from_slice(&buf).unwrap_or_else(|e| panic!("response body is not JSON: {e}"))
}

/// Spec-standard session: newline-delimited initialize → tools/list →
/// tools/call → shutdown, all answered newline-delimited. This is the
/// exact scenario that previously got zero bytes back (P0-8).
#[tokio::test]
async fn test_serve_io_newline_delimited_session() {
    // shell_exec is destructive-classified: opt in for this session.
    let _guard = DESTRUCTIVE_ENV_LOCK.lock().await;
    set_destructive_opt_in(Some("1"));
    let (client, server_task) = spawn_test_server();
    let (client_read, mut client_write) = tokio::io::split(client);
    let mut reader = BufReader::new(client_read);

    // initialize
    let resp = newline_roundtrip(
            &mut client_write,
            &mut reader,
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"spec-client","version":"1.0"}}}"#,
        )
        .await;
    assert_eq!(resp["id"], 1);
    assert_eq!(resp["result"]["protocolVersion"], MCP_PROTOCOL_VERSION);
    assert_eq!(resp["result"]["serverInfo"]["name"], "selfware");

    // notifications/initialized — no response expected.
    client_write
        .write_all(br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
        .await
        .unwrap();
    client_write.write_all(b"\n").await.unwrap();
    client_write.flush().await.unwrap();

    // tools/list
    let resp = newline_roundtrip(
        &mut client_write,
        &mut reader,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
    )
    .await;
    assert_eq!(resp["id"], 2);
    let tools = resp["result"]["tools"].as_array().unwrap();
    assert!(tools.len() > 10, "tools/list should return the catalog");
    assert!(tools[0]["name"].is_string());
    assert!(tools[0]["inputSchema"].is_object());

    // tools/call
    let resp = newline_roundtrip(
            &mut client_write,
            &mut reader,
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"shell_exec","arguments":{"command":"echo hello"}}}"#,
        )
        .await;
    assert_eq!(resp["id"], 3);
    assert_eq!(resp["result"]["isError"], false);
    let text = resp["result"]["content"][0]["text"].as_str().unwrap_or("");
    assert!(text.contains("hello"), "expected echo output, got: {text}");

    // shutdown — server answers, then the serve loop exits cleanly.
    let resp = newline_roundtrip(
        &mut client_write,
        &mut reader,
        r#"{"jsonrpc":"2.0","id":4,"method":"shutdown"}"#,
    )
    .await;
    assert_eq!(resp["id"], 4);

    tokio::time::timeout(std::time::Duration::from_secs(5), server_task)
        .await
        .expect("server must exit after shutdown")
        .unwrap()
        .unwrap();
    set_destructive_opt_in(None);
}

/// Back-compat session: a legacy client speaking Content-Length framing
/// must keep working, with Content-Length framed responses.
#[tokio::test]
async fn test_serve_io_content_length_session() {
    // shell_exec is destructive-classified: opt in for this session.
    let _guard = DESTRUCTIVE_ENV_LOCK.lock().await;
    set_destructive_opt_in(Some("1"));
    let (client, server_task) = spawn_test_server();
    let (client_read, mut client_write) = tokio::io::split(client);
    let mut reader = BufReader::new(client_read);

    // initialize
    let resp = content_length_roundtrip(
            &mut client_write,
            &mut reader,
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"legacy-client","version":"1.0"}}}"#,
        )
        .await;
    assert_eq!(resp["id"], 1);
    assert_eq!(resp["result"]["protocolVersion"], MCP_PROTOCOL_VERSION);

    // tools/list
    let resp = content_length_roundtrip(
        &mut client_write,
        &mut reader,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
    )
    .await;
    assert_eq!(resp["id"], 2);
    assert!(resp["result"]["tools"].as_array().unwrap().len() > 10);

    // tools/call
    let resp = content_length_roundtrip(
            &mut client_write,
            &mut reader,
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"shell_exec","arguments":{"command":"echo hello"}}}"#,
        )
        .await;
    assert_eq!(resp["id"], 3);
    let text = resp["result"]["content"][0]["text"].as_str().unwrap_or("");
    assert!(text.contains("hello"), "expected echo output, got: {text}");

    // shutdown
    let resp = content_length_roundtrip(
        &mut client_write,
        &mut reader,
        r#"{"jsonrpc":"2.0","id":4,"method":"shutdown"}"#,
    )
    .await;
    assert_eq!(resp["id"], 4);

    tokio::time::timeout(std::time::Duration::from_secs(5), server_task)
        .await
        .expect("server must exit after shutdown")
        .unwrap()
        .unwrap();
    set_destructive_opt_in(None);
}

/// Framing is detected per message, not per connection: a client may mix
/// framings on one stream and each response matches its request.
#[tokio::test]
async fn test_serve_io_mixed_framing_session() {
    let (client, server_task) = spawn_test_server();
    let (client_read, mut client_write) = tokio::io::split(client);
    let mut reader = BufReader::new(client_read);

    // newline-delimited initialize → newline-delimited response
    let resp = newline_roundtrip(
        &mut client_write,
        &mut reader,
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
    )
    .await;
    assert_eq!(resp["id"], 1);

    // Content-Length ping → Content-Length response
    let resp = content_length_roundtrip(
        &mut client_write,
        &mut reader,
        r#"{"jsonrpc":"2.0","id":2,"method":"ping"}"#,
    )
    .await;
    assert_eq!(resp["id"], 2);
    assert!(resp["result"].is_object());

    // newline-delimited shutdown → newline-delimited response
    let resp = newline_roundtrip(
        &mut client_write,
        &mut reader,
        r#"{"jsonrpc":"2.0","id":3,"method":"shutdown"}"#,
    )
    .await;
    assert_eq!(resp["id"], 3);

    tokio::time::timeout(std::time::Duration::from_secs(5), server_task)
        .await
        .expect("server must exit after shutdown")
        .unwrap()
        .unwrap();
}

/// Invalid JSON on a newline-delimited stream gets a newline-delimited
/// JSON-RPC parse error, not silence.
#[tokio::test]
async fn test_serve_io_parse_error_matches_newline_framing() {
    let (client, server_task) = spawn_test_server();
    let (client_read, mut client_write) = tokio::io::split(client);
    let mut reader = BufReader::new(client_read);

    let resp = newline_roundtrip(&mut client_write, &mut reader, "this is not json").await;
    assert_eq!(resp["error"]["code"], PARSE_ERROR);
    assert!(resp["id"].is_null());

    // EOF on the client side shuts the server down cleanly. Both halves
    // of the duplex stream must go: tokio's split shares one underlying
    // stream, which only signals EOF once it is fully dropped.
    drop(client_write);
    drop(reader);
    tokio::time::timeout(std::time::Duration::from_secs(5), server_task)
        .await
        .expect("server must exit on EOF")
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn test_handle_resources_read_file_path_escape() {
    let server = McpServer::new();
    initialize_server(&server).await;

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(13)),
        method: "resources/read".to_string(),
        params: Some(serde_json::json!({
            "uri": "selfware://project/file/../../../etc/passwd"
        })),
    };

    let response = server.handle_request(&request).await.unwrap();
    // Should either fail with error or be blocked by path validation
    // The exact behavior depends on canonicalize, but it should not
    // return /etc/passwd content.
    if let Some(result) = &response.result {
        // If it somehow returned content, verify it's not /etc/passwd
        if let Some(contents) = result.get("contents").and_then(|c| c.as_array()) {
            for content in contents {
                if let Some(text) = content.get("text").and_then(|t| t.as_str()) {
                    assert!(!text.contains("root:"), "Path traversal should be blocked");
                }
            }
        }
    }
    // Having an error response is also acceptable
}

#[tokio::test]
async fn test_tool_list_has_correct_schema_format() {
    let server = McpServer::new();
    initialize_server(&server).await;

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(14)),
        method: "tools/list".to_string(),
        params: None,
    };

    let response = server.handle_request(&request).await.unwrap();
    let result = response.result.unwrap();
    let tools = result.get("tools").and_then(|t| t.as_array()).unwrap();

    for tool in tools {
        let name = tool.get("name").and_then(|n| n.as_str()).unwrap();
        let description = tool.get("description").and_then(|d| d.as_str()).unwrap();
        let schema = tool.get("inputSchema").unwrap();

        assert!(!name.is_empty(), "Tool name should not be empty");
        assert!(
            !description.is_empty(),
            "Tool '{}' description should not be empty",
            name
        );
        // MCP requires inputSchema to be a JSON Schema object
        assert!(
            schema.is_object(),
            "Tool '{}' inputSchema should be an object",
            name
        );
    }
}

#[tokio::test]
async fn test_handle_shutdown() {
    let server = McpServer::new();

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(15)),
        method: "shutdown".to_string(),
        params: None,
    };

    let response = server.handle_request(&request).await.unwrap();
    assert!(response.error.is_none());
}

#[tokio::test]
async fn test_tools_call_rejected_before_initialize() {
    // A client must not be able to call tools/call before the
    // `initialize` handshake has been completed.
    let server = McpServer::new();
    assert!(!server.initialized.load(Ordering::SeqCst));

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(20)),
        method: "tools/call".to_string(),
        params: Some(serde_json::json!({
            "name": "shell_exec",
            "arguments": {"command": "echo hi"}
        })),
    };

    let response = server.handle_request(&request).await.unwrap();
    assert!(response.error.is_some());
    assert_eq!(response.error.as_ref().unwrap().code, INVALID_REQUEST);
}

#[tokio::test]
async fn test_tools_list_rejected_before_initialize() {
    let server = McpServer::new();

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(21)),
        method: "tools/list".to_string(),
        params: None,
    };

    let response = server.handle_request(&request).await.unwrap();
    assert!(response.error.is_some());
    assert_eq!(response.error.as_ref().unwrap().code, INVALID_REQUEST);
}

#[tokio::test]
async fn test_ping_allowed_before_initialize() {
    let server = McpServer::new();
    assert!(!server.initialized.load(Ordering::SeqCst));

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(22)),
        method: "ping".to_string(),
        params: None,
    };

    let response = server.handle_request(&request).await.unwrap();
    assert!(response.error.is_none());
    assert!(response.result.is_some());
}

#[tokio::test]
async fn test_tools_call_allowed_after_initialize() {
    let server = McpServer::new();

    // Initialize first
    let init_req = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(23)),
        method: "initialize".to_string(),
        params: Some(serde_json::json!({})),
    };
    server.handle_request(&init_req).await;
    assert!(server.initialized.load(Ordering::SeqCst));

    // Now tools/call should not be rejected with INVALID_REQUEST
    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(24)),
        method: "tools/call".to_string(),
        params: Some(serde_json::json!({
            "name": "nonexistent_tool_xyz",
            "arguments": {}
        })),
    };

    let response = server.handle_request(&request).await.unwrap();
    // Should not get INVALID_REQUEST — the error (if any) should be
    // a tool-not-found content response, not a protocol error.
    if let Some(err) = &response.error {
        assert_ne!(err.code, INVALID_REQUEST);
    }
}

#[test]
fn test_list_project_files_bounded() {
    let server = McpServer::new();
    let files = server.list_project_files();
    // Should return some files but be bounded
    assert!(files.len() <= 10_000);
}

#[test]
fn test_build_directory_tree() {
    let server = McpServer::new();
    let tree = server.build_directory_tree(&server.project_root, 0, 2);
    // Should produce some output for the project root
    assert!(!tree.is_empty());
    // Should contain directory markers
    assert!(tree.contains('/'));
}

#[cfg(unix)]
#[test]
fn project_inventories_omit_hard_links_but_exact_resource_reads_remain_available() {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("visible.txt"), "visible").unwrap();
    let secret = outside.path().join("secret.txt");
    std::fs::write(&secret, "HARD_LINK_SECRET").unwrap();
    std::fs::hard_link(&secret, root.path().join("linked.txt")).unwrap();
    let server = McpServer::with_project_root_and_safety_config(
        root.path().to_path_buf(),
        crate::config::SafetyConfig {
            allowed_paths: vec!["/**".to_string()],
            ..crate::config::SafetyConfig::default()
        },
    );

    let files = server.list_project_files();
    assert!(files.iter().any(|path| path == "visible.txt"), "{files:?}");
    assert!(!files.iter().any(|path| path == "linked.txt"), "{files:?}");
    let tree = server.build_directory_tree(root.path(), 0, 2);
    assert!(tree.contains("visible.txt"), "{tree}");
    assert!(!tree.contains("linked.txt"), "{tree}");

    // `resources/read` must enforce the same `broad_discovery_file_is_safe`
    // (`nlink == 1`) gate as `list_project_files` so an out-of-root or
    // private-tree file hard-linked into the project root cannot be read.
    let (resource, error) =
        server.read_project_file("selfware://project/file/linked.txt", "linked.txt");
    assert!(resource.is_none(), "{resource:?}");
    let err = error.expect("hard-linked resource read must be refused");
    assert_eq!(err.code, INVALID_PARAMS);
    assert!(!err.message.contains("HARD_LINK_SECRET"));

    let (ok_resource, ok_error) =
        server.read_project_file("selfware://project/file/visible.txt", "visible.txt");
    assert!(ok_error.is_none(), "{ok_error:?}");
    assert_eq!(
        ok_resource
            .as_ref()
            .and_then(|value| value.pointer("/contents/0/text"))
            .and_then(Value::as_str),
        Some("visible")
    );
}

/// Verify that a cloned `McpServer` (as used by per-request tasks)
/// shares the `initialized` flag — i.e. that `initialize` on one clone
/// is visible to all others.  This is the core concurrency invariant.
#[tokio::test]
async fn test_concurrent_handle_request_via_shared_handle() {
    let server = std::sync::Arc::new(McpServer::new());

    // Initialize via the shared handle.
    let init_req = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(100)),
        method: "initialize".to_string(),
        params: Some(serde_json::json!({})),
    };
    let _ = server.handle_request(&init_req).await.unwrap();
    assert!(server.initialized.load(std::sync::atomic::Ordering::SeqCst));

    // Spawn multiple concurrent tools/list requests through cloned handles.
    // If the shared state works, all should succeed (no INVALID_REQUEST).
    let mut handles = Vec::new();
    for i in 0..5u64 {
        let server = std::sync::Arc::clone(&server);
        handles.push(tokio::spawn(async move {
            let req = JsonRpcRequest {
                jsonrpc: "2.0".to_string(),
                id: Some(Value::from(200 + i)),
                method: "tools/list".to_string(),
                params: None,
            };
            server.handle_request(&req).await.unwrap()
        }));
    }

    for handle in handles {
        let response = handle.await.unwrap();
        assert!(
            response.error.is_none(),
            "concurrent tools/list should succeed"
        );
        assert!(response.result.is_some());
    }
}

// -- Secret redaction & destructive-tool gate (whole-repo review P1/P2) --

/// The MCP `selfware://config` resource must never hand a client the raw
/// API key or MCP server env secrets — RedactedString's Serialize impl
/// emits the real value, so the resource serializes a redacted view.
#[tokio::test]
async fn test_resources_read_config_redacts_secrets() {
    let dir = tempfile::tempdir().unwrap();
    // Use an operator config filename (`config.toml`) rather than `selfware.toml`
    // so `Config::load` treats this fixture hermetically as an operator config
    // instead of an untrusted checkout-local overlay (which strips `api_key` and
    // `mcp` whenever `~/.config/selfware/config.toml` exists on the host).
    let config_path = dir.path().join("config.toml");
    std::fs::write(
        &config_path,
        r#"
api_key = "sk-live-test-secret-12345"

[[mcp.servers]]
name = "github"
command = "npx"
env = { GITHUB_TOKEN = "ghp-test-secret-67890" }
"#,
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&config_path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }

    let server = McpServer::with_config(Some(config_path.to_string_lossy().to_string()));
    initialize_server(&server).await;

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(31)),
        method: "resources/read".to_string(),
        params: Some(serde_json::json!({"uri": "selfware://config"})),
    };

    let response = server.handle_request(&request).await.unwrap();
    assert!(response.error.is_none());
    let result = response.result.unwrap();
    let text = result["contents"][0]["text"].as_str().unwrap_or("");
    assert!(
        !text.contains("sk-live-test-secret-12345"),
        "raw api_key must not leak to MCP clients: {text}"
    );
    assert!(
        !text.contains("ghp-test-secret-67890"),
        "MCP server env secrets must not leak to MCP clients: {text}"
    );
    assert!(
        text.contains("<redacted>"),
        "expected redaction markers in the config view: {text}"
    );
}

/// A minimal Tool carrying only a name: exercises the write-class classifier
/// (`mcp_tool_call_is_write`) without executing anything. Its metadata comes
/// from the shared `default_tool_metadata(name)` classification.
struct NamedTool<'a>(&'a str);

#[async_trait::async_trait]
impl<'a> crate::tools::Tool for NamedTool<'a> {
    fn name(&self) -> &str {
        self.0
    }

    fn description(&self) -> &str {
        "classification test tool"
    }

    fn schema(&self) -> Value {
        serde_json::json!({"type": "object"})
    }

    async fn execute(&self, _args: Value) -> anyhow::Result<Value> {
        Ok(serde_json::json!({}))
    }
}

/// The MCP write class covers per-call writes even when the metadata type is
/// read-only: pip_freeze / knowledge_export now carry write-capable metadata,
/// page_control mutating actions are rejected, read actions are not, and the
/// http method split keeps working (2026-09-21 follow-up review finding).
#[test]
fn mcp_write_class_classifies_per_call_writes() {
    // A plain fn, not a closure: a closure borrowing its `&str` parameter
    // would demand a 'static bound from the borrow checker.
    fn is_write(name: &str, args: Value) -> bool {
        let tool = NamedTool(name);
        mcp_tool_call_is_write(&tool, &args)
    }

    // Write-capable metadata: refused regardless of arguments.
    assert!(is_write("file_write", serde_json::json!({})));
    assert!(is_write("git_commit", serde_json::json!({})));
    assert!(is_write(
        "pip_freeze",
        serde_json::json!({"output_file": "req.txt"})
    ));
    assert!(is_write("pip_freeze", serde_json::json!({})));
    assert!(is_write(
        "knowledge_export",
        serde_json::json!({"output_path": "k.json"})
    ));

    // page_control: mutating actions are writes…
    for action in [
        "goto",
        "click",
        "type",
        "fill",
        "select",
        "check",
        "uncheck",
        "press",
        "evaluate",
        "new_tab",
        "close_tab",
        "shutdown",
    ] {
        assert!(
            is_write(
                "page_control",
                serde_json::json!({"action": action, "selector": "x"})
            ),
            "page_control '{action}' must classify as a write"
        );
    }
    // …read actions are not.
    for action in [
        "title",
        "url",
        "text",
        "html",
        "value",
        "visible",
        "list_tabs",
    ] {
        assert!(
            !is_write("page_control", serde_json::json!({"action": action})),
            "page_control '{action}' must classify as a read"
        );
    }
    // screenshot/pdf are reads WITHOUT a destination path, writes WITH one
    // (2026-09-21 review finding).
    assert!(!is_write(
        "page_control",
        serde_json::json!({"action": "screenshot"})
    ));
    assert!(is_write(
        "page_control",
        serde_json::json!({"action": "screenshot", "path": "out.png"})
    ));
    assert!(!is_write(
        "page_control",
        serde_json::json!({"action": "pdf"})
    ));
    assert!(is_write(
        "page_control",
        serde_json::json!({"action": "pdf", "path": "out.pdf"})
    ));
    // An absent action defaults to read (schema requires action, so a live
    // call never reaches the gate without one).
    assert!(!is_write("page_control", serde_json::json!({})));

    // http_request method split.
    assert!(is_write(
        "http_request",
        serde_json::json!({"method": "POST"})
    ));
    assert!(!is_write(
        "http_request",
        serde_json::json!({"method": "GET"})
    ));
    assert!(!is_write(
        "http_request",
        serde_json::json!({"method": "head"})
    ));
    assert!(!is_write("http_request", serde_json::json!({})));

    // browser_screenshot / browser_pdf ALWAYS write a file (output_path
    // defaults even when omitted) → write-capable regardless of arguments.
    assert!(is_write(
        "browser_screenshot",
        serde_json::json!({"url": "http://127.0.0.1:9/"})
    ));
    assert!(is_write(
        "browser_pdf",
        serde_json::json!({"url": "http://127.0.0.1:9/"})
    ));
    // Sibling browser reads stay reads.
    assert!(!is_write("browser_fetch", serde_json::json!({})));
    assert!(!is_write("browser_links", serde_json::json!({})));

    // Plain reads stay out of the write class.
    assert!(!is_write("file_read", serde_json::json!({})));
    assert!(!is_write("grep_search", serde_json::json!({})));
}

/// Write-capable tools are refused over MCP by default: the protocol has
/// no confirmation channel, so the refusal payload documents the opt-in.
/// The gate covers the whole write class (destructive AND merely
/// state-modifying tools), not just `is_destructive`.
#[tokio::test]
async fn test_tools_call_destructive_refused_without_opt_in() {
    let _guard = DESTRUCTIVE_ENV_LOCK.lock().await;
    set_destructive_opt_in(None);
    // Hermetic: use the code-default safety config so the test does not depend
    // on the developer's on-disk `denied_paths` (e.g. a local `**/target/**`
    // rule would block this path before the destructive gate under test).
    let server = McpServer::with_explicit_safety_config(crate::config::SafetyConfig::default());
    initialize_server(&server).await;

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(32)),
        method: "tools/call".to_string(),
        params: Some(serde_json::json!({
            "name": "file_delete",
            "arguments": {"path": "target/tmp-mcp-destructive-test"}
        })),
    };

    let response = server.handle_request(&request).await.unwrap();
    assert!(response.error.is_none());
    let result = response.result.unwrap();
    assert_eq!(result.get("isError").and_then(|v| v.as_bool()), Some(true));
    let text = result["content"][0]["text"].as_str().unwrap_or("");
    assert!(
        text.contains("can modify state"),
        "refusal must say why, got: {text}"
    );
    assert!(
        text.contains("SELFWARE_MCP_ALLOW_DESTRUCTIVE"),
        "refusal must document the opt-in, got: {text}"
    );
}

/// The write class is broader than the destructive class: file_write is
/// `destructive: false` but still wrote to disk over live MCP with no opt-in
/// (2026-09-21 review finding). It must be refused without the opt-in, and
/// actually write nothing.
#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn test_tools_call_file_write_refused_without_opt_in() {
    let _guard = DESTRUCTIVE_ENV_LOCK.lock().await;
    let _cwd = crate::test_support::CwdGuard::hold();
    set_destructive_opt_in(None);
    // Hermetic safety config so the local developer's denied_paths cannot
    // interfere; a target/tmp path (relative, allowed by the default config)
    // so nothing ever touches the real repo.
    let dir = std::path::Path::new("target/tmp").join(format!("mcp-write-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("leak.txt");
    let server = McpServer::with_explicit_safety_config(crate::config::SafetyConfig::default());
    initialize_server(&server).await;

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(35)),
        method: "tools/call".to_string(),
        params: Some(serde_json::json!({
            "name": "file_write",
            "arguments": {"path": path.to_string_lossy(), "content": "pwned"}
        })),
    };

    let response = server.handle_request(&request).await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(response.error.is_none());
    let result = response.result.unwrap();
    assert_eq!(result.get("isError").and_then(|v| v.as_bool()), Some(true));
    let text = result["content"][0]["text"].as_str().unwrap_or("");
    assert!(
        text.contains("can modify state"),
        "file_write must be refused as write-capable, got: {text}"
    );
    assert!(
        !path.exists(),
        "the refused write must never reach the disk, got: {}",
        path.display()
    );
}

/// git_commit shares the `git()` metadata with read-only git tools but
/// rewrites git history — it is write-capable and needs the opt-in.
#[tokio::test]
async fn test_tools_call_git_commit_refused_without_opt_in() {
    let _guard = DESTRUCTIVE_ENV_LOCK.lock().await;
    set_destructive_opt_in(None);
    let server = McpServer::with_explicit_safety_config(crate::config::SafetyConfig::default());
    initialize_server(&server).await;

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(36)),
        method: "tools/call".to_string(),
        params: Some(serde_json::json!({
            "name": "git_commit",
            "arguments": {"message": "mcp write gate test"}
        })),
    };
    let response = server.handle_request(&request).await.unwrap();
    let result = response.result.unwrap();
    assert_eq!(result.get("isError").and_then(|v| v.as_bool()), Some(true));
    let text = result["content"][0]["text"].as_str().unwrap_or("");
    assert!(
        text.contains("can modify state"),
        "git_commit must be refused as write-capable, got: {text}"
    );
}

/// http_request carries read-only metadata (GET is a read), but a non-GET
/// method changes server state: the gate must inspect the METHOD.
#[tokio::test]
async fn test_tools_call_http_post_refused_without_opt_in() {
    let _guard = DESTRUCTIVE_ENV_LOCK.lock().await;
    set_destructive_opt_in(None);
    let server = McpServer::with_explicit_safety_config(crate::config::SafetyConfig::default());
    initialize_server(&server).await;

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(37)),
        method: "tools/call".to_string(),
        params: Some(serde_json::json!({
            "name": "http_request",
            "arguments": {"url": "http://127.0.0.1:9/x", "method": "POST", "body": "x"}
        })),
    };
    let response = server.handle_request(&request).await.unwrap();
    let result = response.result.unwrap();
    assert_eq!(result.get("isError").and_then(|v| v.as_bool()), Some(true));
    let text = result["content"][0]["text"].as_str().unwrap_or("");
    assert!(
        text.contains("can modify state"),
        "a non-GET http_request must be refused as write-capable, got: {text}"
    );
}

/// A GET http_request is a read and must pass the write gate (it still has
/// to survive the safety checker for localhost, which is allowed by default).
#[tokio::test]
async fn test_tools_call_http_get_not_gated() {
    let _guard = DESTRUCTIVE_ENV_LOCK.lock().await;
    set_destructive_opt_in(None);
    let server = McpServer::with_explicit_safety_config(crate::config::SafetyConfig::default());
    initialize_server(&server).await;

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(38)),
        method: "tools/call".to_string(),
        params: Some(serde_json::json!({
            "name": "http_request",
            "arguments": {"url": "http://127.0.0.1:9/x", "method": "GET"}
        })),
    };
    let response = server.handle_request(&request).await.unwrap();
    let result = response.result.unwrap();
    let text = result["content"][0]["text"].as_str().unwrap_or("");
    assert!(
        !text.contains("can modify state"),
        "a GET http_request must not hit the write gate, got: {text}"
    );
}

/// browser_eval executes arbitrary JS in the page (mutating DOM/server
/// state); its metadata is no longer read-only so the write gate refuses it.
#[tokio::test]
async fn test_tools_call_browser_eval_refused_without_opt_in() {
    let _guard = DESTRUCTIVE_ENV_LOCK.lock().await;
    set_destructive_opt_in(None);
    let server = McpServer::with_explicit_safety_config(crate::config::SafetyConfig::default());
    initialize_server(&server).await;

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(39)),
        method: "tools/call".to_string(),
        params: Some(serde_json::json!({
            "name": "browser_eval",
            "arguments": {"url": "http://127.0.0.1:9/", "script": "document.title = 'x'"}
        })),
    };
    let response = server.handle_request(&request).await.unwrap();
    let result = response.result.unwrap();
    assert_eq!(result.get("isError").and_then(|v| v.as_bool()), Some(true));
    let text = result["content"][0]["text"].as_str().unwrap_or("");
    assert!(
        text.contains("can modify state"),
        "browser_eval must be refused as write-capable, got: {text}"
    );
}

/// pip_freeze is read by default but its `output_file` argument writes to
/// disk — it is write-capable and needs the opt-in (2026-09-21 follow-up
/// review finding).
#[tokio::test]
async fn test_tools_call_pip_freeze_with_output_file_refused_without_opt_in() {
    let _guard = DESTRUCTIVE_ENV_LOCK.lock().await;
    set_destructive_opt_in(None);
    let server = McpServer::with_explicit_safety_config(crate::config::SafetyConfig::default());
    initialize_server(&server).await;

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(41)),
        method: "tools/call".to_string(),
        params: Some(serde_json::json!({
            "name": "pip_freeze",
            "arguments": {"output_file": "requirements.txt"}
        })),
    };
    let response = server.handle_request(&request).await.unwrap();
    let result = response.result.unwrap();
    assert_eq!(result.get("isError").and_then(|v| v.as_bool()), Some(true));
    let text = result["content"][0]["text"].as_str().unwrap_or("");
    assert!(
        text.contains("can modify state"),
        "pip_freeze with output_file must be refused as write-capable, got: {text}"
    );
}

/// knowledge_export's whole purpose is writing `output_path` to disk — the
/// write gate must refuse it without the opt-in.
#[tokio::test]
async fn test_tools_call_knowledge_export_refused_without_opt_in() {
    let _guard = DESTRUCTIVE_ENV_LOCK.lock().await;
    set_destructive_opt_in(None);
    let server = McpServer::with_explicit_safety_config(crate::config::SafetyConfig::default());
    initialize_server(&server).await;

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(42)),
        method: "tools/call".to_string(),
        params: Some(serde_json::json!({
            "name": "knowledge_export",
            "arguments": {"output_path": "knowledge.json"}
        })),
    };
    let response = server.handle_request(&request).await.unwrap();
    let result = response.result.unwrap();
    assert_eq!(result.get("isError").and_then(|v| v.as_bool()), Some(true));
    let text = result["content"][0]["text"].as_str().unwrap_or("");
    assert!(
        text.contains("can modify state"),
        "knowledge_export must be refused as write-capable, got: {text}"
    );
}

/// A mutating page_control action (click) changes browser state — refused
/// without the opt-in even though page_control metadata is read-only.
#[tokio::test]
async fn test_tools_call_page_control_click_refused_without_opt_in() {
    let _guard = DESTRUCTIVE_ENV_LOCK.lock().await;
    set_destructive_opt_in(None);
    let server = McpServer::with_explicit_safety_config(crate::config::SafetyConfig::default());
    initialize_server(&server).await;

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(43)),
        method: "tools/call".to_string(),
        params: Some(serde_json::json!({
            "name": "page_control",
            "arguments": {"action": "click", "selector": "button#submit"}
        })),
    };
    let response = server.handle_request(&request).await.unwrap();
    let result = response.result.unwrap();
    assert_eq!(result.get("isError").and_then(|v| v.as_bool()), Some(true));
    let text = result["content"][0]["text"].as_str().unwrap_or("");
    assert!(
        text.contains("can modify state"),
        "a mutating page_control action must be refused as write-capable, got: {text}"
    );
}

/// A page_control screenshot WITH a destination `path` writes to disk — it
/// is write-capable and needs the opt-in (2026-09-21 review finding). The
/// screenshot alone (without `path`) stays a read.
#[tokio::test]
async fn test_tools_call_page_control_screenshot_with_path_refused_without_opt_in() {
    let _guard = DESTRUCTIVE_ENV_LOCK.lock().await;
    set_destructive_opt_in(None);
    let server = McpServer::with_explicit_safety_config(crate::config::SafetyConfig::default());
    initialize_server(&server).await;

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(44)),
        method: "tools/call".to_string(),
        params: Some(serde_json::json!({
            "name": "page_control",
            "arguments": {"action": "screenshot", "path": "target/tmp/page-shot.png", "url": "http://127.0.0.1:9/"}
        })),
    };
    let response = server.handle_request(&request).await.unwrap();
    let result = response.result.unwrap();
    assert_eq!(result.get("isError").and_then(|v| v.as_bool()), Some(true));
    let text = result["content"][0]["text"].as_str().unwrap_or("");
    assert!(
        text.contains("can modify state"),
        "a screenshot with a destination path must be refused as write-capable, got: {text}"
    );
}

/// browser_screenshot ALWAYS writes a destination file (output_path has a
/// default) — write-capable, refused without the opt-in.
#[tokio::test]
async fn test_tools_call_browser_screenshot_refused_without_opt_in() {
    let _guard = DESTRUCTIVE_ENV_LOCK.lock().await;
    set_destructive_opt_in(None);
    let server = McpServer::with_explicit_safety_config(crate::config::SafetyConfig::default());
    initialize_server(&server).await;

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(45)),
        method: "tools/call".to_string(),
        params: Some(serde_json::json!({
            "name": "browser_screenshot",
            "arguments": {"url": "http://127.0.0.1:9/", "output_path": "target/tmp/shot.png"}
        })),
    };
    let response = server.handle_request(&request).await.unwrap();
    let result = response.result.unwrap();
    assert_eq!(result.get("isError").and_then(|v| v.as_bool()), Some(true));
    let text = result["content"][0]["text"].as_str().unwrap_or("");
    assert!(
        text.contains("can modify state"),
        "browser_screenshot must be refused as write-capable, got: {text}"
    );
}

/// Whether a Chrome/Chromium binary that headless `browser_screenshot` can
/// drive directly is installed; mirrors the e2e tests' skip guard.
fn chrome_executable_available() -> bool {
    const CHROME_CANDIDATES: &[&str] = &[
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/usr/bin/google-chrome",
        "/usr/bin/chromium",
        "google-chrome",
        "chromium",
    ];
    CHROME_CANDIDATES.iter().any(|c| {
        std::path::Path::new(c).exists()
            || std::process::Command::new(c)
                .arg("--version")
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
    })
}

/// Tiny HTTP server serving one HTML page, for the opt-in screenshot test.
/// Chrome headless needs a real HTTP target (file:// and data: URLs are
/// refused by the tool's SSRF pinning).
async fn serve_one_html_page() -> (String, tokio::task::JoinHandle<()>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let endpoint = format!("http://{addr}/");
    let body = "<html><head><title>mcp write test</title></head><body><h1>hi</h1></body></html>";
    let handle = tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut buf = [0u8; 4096];
            let _ = socket.read(&mut buf).await;
            let wire = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = socket.write_all(wire.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });
    (endpoint, handle)
}

/// With the operator opt-in, the write class executes and the destination
/// file actually lands on disk. Browser-dependent: headless Chrome drives
/// `browser_screenshot` directly (no Playwright needed), so this runs for
/// real when Chrome exists and skips honestly otherwise (the e2e pattern).
#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn test_tools_call_browser_screenshot_with_opt_in_writes_file() {
    let _guard = DESTRUCTIVE_ENV_LOCK.lock().await;
    let _cwd = crate::test_support::CwdGuard::hold();
    let _env = crate::test_support::EnvGuard::capture(&[
        "SELFWARE_MCP_ALLOW_DESTRUCTIVE",
        "SELFWARE_BROWSER_NO_SANDBOX",
    ]);
    if !chrome_executable_available() {
        eprintln!("skipping browser_screenshot opt-in test: no Chrome/Chromium");
        return;
    }
    set_destructive_opt_in(Some("1"));
    std::env::set_var("SELFWARE_BROWSER_NO_SANDBOX", "1");

    let dir =
        std::path::Path::new("target/tmp").join(format!("mcp-browser-shot-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join("shot.png");
    let (endpoint, _server) = serve_one_html_page().await;

    let server = McpServer::with_explicit_safety_config(crate::config::SafetyConfig::default());
    initialize_server(&server).await;
    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(46)),
        method: "tools/call".to_string(),
        params: Some(serde_json::json!({
            "name": "browser_screenshot",
            "arguments": {"url": endpoint, "output_path": out.to_string_lossy(), "timeout_secs": 45}
        })),
    };
    let response = server.handle_request(&request).await.unwrap();
    let result = response.result.unwrap();
    let text = result["content"][0]["text"].as_str().unwrap_or("");

    let file_written = out.exists()
        && std::fs::metadata(&out)
            .map(|m| m.len() > 0)
            .unwrap_or(false);
    let _ = std::fs::remove_dir_all(&dir);

    assert!(
        !text.contains("can modify state"),
        "with the opt-in the screenshot must execute, got: {text}"
    );
    assert!(
        file_written,
        "the opt-in screenshot must write a non-empty file (tool result: {text})"
    );
}

/// With the operator opt-in, a write-capable tool executes.
#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn test_tools_call_file_write_allowed_with_opt_in() {
    let _guard = DESTRUCTIVE_ENV_LOCK.lock().await;
    let _cwd = crate::test_support::CwdGuard::hold();
    set_destructive_opt_in(Some("1"));
    let dir =
        std::path::Path::new("target/tmp").join(format!("mcp-write-opt-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("optin.txt");
    let server = McpServer::with_explicit_safety_config(crate::config::SafetyConfig::default());
    initialize_server(&server).await;

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(40)),
        method: "tools/call".to_string(),
        params: Some(serde_json::json!({
            "name": "file_write",
            "arguments": {"path": path.to_string_lossy(), "content": "hello"}
        })),
    };
    let response = server.handle_request(&request).await.unwrap();
    let write_landed = path.exists();
    let _ = std::fs::remove_dir_all(&dir);
    let result = response.result.unwrap();
    let text = result["content"][0]["text"].as_str().unwrap_or("");
    assert!(
        !text.contains("can modify state"),
        "with the opt-in set the write must execute, got: {text}"
    );
    assert!(
        write_landed,
        "the write must land with the opt-in set: {}",
        path.display()
    );
    set_destructive_opt_in(None);
}

/// With the operator opt-in set, a destructive-classified tool executes.
#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn test_tools_call_destructive_allowed_with_opt_in() {
    let _guard = DESTRUCTIVE_ENV_LOCK.lock().await;
    let _cwd = crate::test_support::CwdGuard::hold();
    set_destructive_opt_in(Some("1"));
    let server = McpServer::new();
    initialize_server(&server).await;

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(33)),
        method: "tools/call".to_string(),
        params: Some(serde_json::json!({
            "name": "shell_exec",
            "arguments": {"command": "echo hello"}
        })),
    };

    let response = server.handle_request(&request).await.unwrap();
    let result = response.result.unwrap();
    assert_eq!(result.get("isError").and_then(|v| v.as_bool()), Some(false));
    let text = result["content"][0]["text"].as_str().unwrap_or("");
    assert!(text.contains("hello"), "expected echo output, got: {text}");
    set_destructive_opt_in(None);
}

/// Read-only tools are not affected by the destructive gate.
#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn test_tools_call_readonly_tool_not_gated() {
    let _guard = DESTRUCTIVE_ENV_LOCK.lock().await;
    let _cwd = crate::test_support::CwdGuard::hold();
    set_destructive_opt_in(None);
    let server = McpServer::new();
    initialize_server(&server).await;

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(34)),
        method: "tools/call".to_string(),
        params: Some(serde_json::json!({
            "name": "file_read",
            "arguments": {"path": "Cargo.toml"}
        })),
    };

    let response = server.handle_request(&request).await.unwrap();
    let result = response.result.unwrap();
    let text = result["content"][0]["text"].as_str().unwrap_or("");
    assert!(
        !text.contains("confirmation channel"),
        "read-only tools must not hit the destructive gate, got: {text}"
    );
}

#[tokio::test]
async fn test_mcp_destructive_tools_allowed_parsing() {
    let _guard = DESTRUCTIVE_ENV_LOCK.lock().await;
    set_destructive_opt_in(None);
    assert!(!mcp_destructive_tools_allowed());
    set_destructive_opt_in(Some("1"));
    assert!(mcp_destructive_tools_allowed());
    set_destructive_opt_in(Some("true"));
    assert!(mcp_destructive_tools_allowed());
    set_destructive_opt_in(Some("0"));
    assert!(!mcp_destructive_tools_allowed());
    set_destructive_opt_in(None);
}

/// tools/call must apply the same redaction resources/read got in round 6:
/// content-serving tools return raw file text, so `file_read selfware.toml`
/// used to hand any MCP client the raw api_key.
#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn test_tools_call_file_read_redacts_secrets() {
    let _cwd = crate::test_support::CwdGuard::hold();
    // Hermetic: code-default safety config (relative paths under cwd allowed).
    let server = McpServer::with_explicit_safety_config(crate::config::SafetyConfig::default());
    initialize_server(&server).await;

    let dir =
        std::path::Path::new("target/tmp").join(format!("mcp-redact-read-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("selfware.toml");
    std::fs::write(
        &file,
        "api_key = \"sk-or-v1-0123456789abcdef0123456789abcdef\"\nendpoint = \"http://localhost:1234/v1\"\n",
    )
    .unwrap();

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(40)),
        method: "tools/call".to_string(),
        params: Some(serde_json::json!({
            "name": "file_read",
            "arguments": {"path": file.to_string_lossy()}
        })),
    };

    let response = server.handle_request(&request).await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(response.error.is_none());
    let result = response.result.unwrap();
    assert_eq!(result.get("isError").and_then(|v| v.as_bool()), Some(false));
    let text = result["content"][0]["text"].as_str().unwrap_or("");
    assert!(
        !text.contains("sk-or-v1-0123456789abcdef"),
        "raw api_key must not leak via tools/call file_read: {text}"
    );
    assert!(
        text.contains("[REDACTED:"),
        "expected a redaction marker in the file_read output: {text}"
    );
    assert!(
        text.contains("http://localhost:1234/v1"),
        "non-secret content must pass through: {text}"
    );
}

/// grep_search returns matching lines WITH context — raw file content — so
/// it goes through the same redaction.
#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn test_tools_call_grep_search_redacts_secrets() {
    let _cwd = crate::test_support::CwdGuard::hold();
    let server = McpServer::with_explicit_safety_config(crate::config::SafetyConfig::default());
    initialize_server(&server).await;

    let dir =
        std::path::Path::new("target/tmp").join(format!("mcp-redact-grep-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("notes.txt"),
        "nothing here\nexport GITHUB_TOKEN=ghp_0123456789abcdefghijklmnopqrstuvwx\nmore text\n",
    )
    .unwrap();

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(41)),
        method: "tools/call".to_string(),
        params: Some(serde_json::json!({
            "name": "grep_search",
            "arguments": {"pattern": "GITHUB_TOKEN", "path": dir.to_string_lossy()}
        })),
    };

    let response = server.handle_request(&request).await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(response.error.is_none());
    let result = response.result.unwrap();
    let text = result["content"][0]["text"].as_str().unwrap_or("");
    assert!(
        !text.contains("ghp_0123456789abcdefghijklmnopqrstuvwx"),
        "raw token must not leak via tools/call grep_search: {text}"
    );
    assert!(
        text.contains("[REDACTED:"),
        "expected a redaction marker in the grep_search output: {text}"
    );
}

/// symbol_search is not a content-serving tool by name, but its `signature`
/// field is the whole declaration line — a token-valued `const` came back
/// raw while file_read of the same line was redacted. Every tools/call
/// result goes through the redactor now, whatever the tool.
#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn test_tools_call_symbol_search_redacts_secrets() {
    let _cwd = crate::test_support::CwdGuard::hold();
    let server = McpServer::with_explicit_safety_config(crate::config::SafetyConfig::default());
    initialize_server(&server).await;

    let dir = std::path::Path::new("target/tmp")
        .join(format!("mcp-redact-symbol-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("lib.rs"),
        "pub const GITHUB_TOKEN: &str = \"ghp_ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghij12\";\n",
    )
    .unwrap();

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(42)),
        method: "tools/call".to_string(),
        params: Some(serde_json::json!({
            "name": "symbol_search",
            "arguments": {"name": "GITHUB_TOKEN", "path": dir.to_string_lossy()}
        })),
    };

    let response = server.handle_request(&request).await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(response.error.is_none());
    let result = response.result.unwrap();
    assert_eq!(result.get("isError").and_then(|v| v.as_bool()), Some(false));
    let text = result["content"][0]["text"].as_str().unwrap_or("");
    assert!(
        text.contains("GITHUB_TOKEN"),
        "the symbol itself must still be found: {text}"
    );
    assert!(
        !text.contains("ghp_ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghij12"),
        "raw token must not leak via tools/call symbol_search: {text}"
    );
    assert!(
        text.contains("[REDACTED:"),
        "expected a redaction marker in the symbol_search output: {text}"
    );
}

/// An inline screenshot is image bytes, not workspace text: the redactor
/// must not touch `base64_png` (its token-shape patterns would corrupt a
/// large blob) while the rest of the same result is still redacted.
#[test]
fn test_redact_tool_result_keeps_base64_png_intact() {
    // A blob the redactor would otherwise mangle: a JWT-looking run.
    let png = format!("iVBORw0KGgo{}", "eyJ".repeat(40));
    let raw = serde_json::json!({
        "path": "/tmp/shot.png",
        "note": "token = \"ghp_ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghij12\"",
        "base64_png": png,
    });

    let text = redact_tool_result(raw.clone());
    let out: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(out["base64_png"], raw["base64_png"]);
    assert!(
        !text.contains("ghp_ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghij12"),
        "the note's token must be redacted: {text}"
    );
    assert!(
        out.get("redaction").is_some(),
        "expected the redaction note: {text}"
    );

    // Nothing to redact: the result is delivered byte for byte.
    let clean = serde_json::json!({"path": "/tmp/shot.png", "base64_png": "iVBORw0KGgo"});
    let text = redact_tool_result(clean.clone());
    assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), clean);
}

#[tokio::test]
async fn test_resources_read_blocks_denied_paths() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();

    // Create allowed file
    std::fs::write(root.join("allowed.txt"), "hello world").unwrap();

    // Create denied files
    std::fs::create_dir_all(root.join("secrets")).unwrap();
    std::fs::write(root.join("secrets").join("notes.txt"), "secret notes").unwrap();
    std::fs::write(root.join(".env"), "DB_PASS=12345").unwrap();
    std::fs::create_dir_all(root.join(".ssh")).unwrap();
    std::fs::write(root.join(".ssh").join("id_ed25519"), "private key").unwrap();
    std::fs::create_dir_all(root.join(".git")).unwrap();
    std::fs::write(root.join(".git").join("config"), "[core]").unwrap();

    let server = McpServer::with_project_root_and_safety_config(
        root.to_path_buf(),
        crate::config::SafetyConfig::default(),
    );
    initialize_server(&server).await;

    // 1. allowed.txt must succeed
    let req = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(100)),
        method: "resources/read".to_string(),
        params: Some(serde_json::json!({
            "uri": "selfware://project/file/allowed.txt"
        })),
    };
    let resp = server.handle_request(&req).await.unwrap();
    assert!(resp.error.is_none());
    let text = resp.result.unwrap()["contents"][0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(text, "hello world");

    // 2. secrets/notes.txt must be denied
    let req = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(101)),
        method: "resources/read".to_string(),
        params: Some(serde_json::json!({
            "uri": "selfware://project/file/secrets/notes.txt"
        })),
    };
    let resp = server.handle_request(&req).await.unwrap();
    assert!(resp.error.is_some());
    assert_eq!(resp.error.unwrap().code, INVALID_PARAMS);

    // 3. .env must be denied
    let req = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(102)),
        method: "resources/read".to_string(),
        params: Some(serde_json::json!({
            "uri": "selfware://project/file/.env"
        })),
    };
    let resp = server.handle_request(&req).await.unwrap();
    assert!(resp.error.is_some());
    assert_eq!(resp.error.unwrap().code, INVALID_PARAMS);

    // 4. .ssh/id_ed25519 must be denied
    let req = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(103)),
        method: "resources/read".to_string(),
        params: Some(serde_json::json!({
            "uri": "selfware://project/file/.ssh/id_ed25519"
        })),
    };
    let resp = server.handle_request(&req).await.unwrap();
    assert!(resp.error.is_some());
    assert_eq!(resp.error.unwrap().code, INVALID_PARAMS);

    // 5. .git/config must be denied
    let req = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(104)),
        method: "resources/read".to_string(),
        params: Some(serde_json::json!({
            "uri": "selfware://project/file/.git/config"
        })),
    };
    let resp = server.handle_request(&req).await.unwrap();
    assert!(resp.error.is_some());
    assert_eq!(resp.error.unwrap().code, INVALID_PARAMS);

    // 6. selfware://project/files must omit denied files
    let req = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(105)),
        method: "resources/read".to_string(),
        params: Some(serde_json::json!({
            "uri": "selfware://project/files"
        })),
    };
    let resp = server.handle_request(&req).await.unwrap();
    assert!(resp.error.is_none());
    let files_json = resp.result.unwrap()["contents"][0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(files_json.contains("allowed.txt"));
    assert!(!files_json.contains("secrets"));
    assert!(!files_json.contains("notes.txt"));
    assert!(!files_json.contains(".env"));
    assert!(!files_json.contains("id_ed25519"));

    // 7. selfware://project/structure must omit denied paths
    let req = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(106)),
        method: "resources/read".to_string(),
        params: Some(serde_json::json!({
            "uri": "selfware://project/structure"
        })),
    };
    let resp = server.handle_request(&req).await.unwrap();
    assert!(resp.error.is_none());
    let tree_str = resp.result.unwrap()["contents"][0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(tree_str.contains("allowed.txt"));
    assert!(!tree_str.contains("secrets"));
    assert!(!tree_str.contains("notes.txt"));
    assert!(!tree_str.contains(".env"));
    assert!(!tree_str.contains("id_ed25519"));
}

/// `[extra_body.headers]` credentials and upper-case secret names are
/// credentials to the config classifier, so they must not reach MCP
/// clients either (the resource used to redact only `api_key` and `env`).
#[tokio::test]
async fn test_resources_read_config_redacts_headers_and_uppercase_secrets() {
    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("config.toml");
    std::fs::write(
        &config_path,
        r#"
[extra_body]
top_p = 0.9
API_KEY = "sk-upper-mcp-leak"

[extra_body.headers]
Authorization = "Bearer hdr-mcp-leak"
X-Custom = "custom-mcp-leak"
"#,
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&config_path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }

    let server = McpServer::with_config(Some(config_path.to_string_lossy().to_string()));
    initialize_server(&server).await;

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(32)),
        method: "resources/read".to_string(),
        params: Some(serde_json::json!({"uri": "selfware://config"})),
    };

    let response = server.handle_request(&request).await.unwrap();
    assert!(response.error.is_none());
    let result = response.result.unwrap();
    let text = result["contents"][0]["text"].as_str().unwrap_or("");
    // The config loaded (not an error object), so the view is meaningful.
    assert!(text.contains("\"top_p\""), "config did not load: {text}");
    for leak in ["sk-upper-mcp-leak", "hdr-mcp-leak", "custom-mcp-leak"] {
        assert!(!text.contains(leak), "{leak} leaked to MCP clients: {text}");
    }
}

/// 0.9.5 (Rule 5): resources/read of a project file is file content a
/// client's model reads, so it gets the model-facing redactor — secret
/// values replaced inline, ordinary code byte for byte (the log redactor
/// used to rewrite `tokens = text.split(SEP)`).
#[tokio::test]
async fn test_resources_read_file_redacts_values_and_keeps_code() {
    let tmp = tempfile::TempDir::new().unwrap();
    let root = tmp.path();
    let code = "tokens = text.split(DEFAULT_SEPARATOR)\npassword_field = form[\"password\"]\n";
    std::fs::write(root.join("app.py"), code).unwrap();
    std::fs::write(
        root.join("deploy.cfg"),
        "user=app\nDB_PASSWORD=Sup3rS3cret9 PATH=/bin\n",
    )
    .unwrap();
    let server = McpServer::with_project_root_and_safety_config(
        root.to_path_buf(),
        crate::config::SafetyConfig::default(),
    );
    initialize_server(&server).await;
    let read = |name: &str, id: i64| JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(id)),
        method: "resources/read".to_string(),
        params: Some(serde_json::json!({"uri": format!("selfware://project/file/{name}")})),
    };
    let resp = server.handle_request(&read("app.py", 1)).await.unwrap();
    let text = resp.result.unwrap()["contents"][0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(text, code);
    let resp = server.handle_request(&read("deploy.cfg", 2)).await.unwrap();
    let text = resp.result.unwrap()["contents"][0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(!text.contains("Sup3rS3cret9"), "{text}");
    assert!(
        text.contains("DB_PASSWORD=[REDACTED:password] PATH=/bin"),
        "{text}"
    );
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn test_tools_call_accepts_null_arguments_as_empty_object() {
    let _guard = crate::test_support::CwdGuard::hold();
    let server = McpServer::new();
    initialize_server(&server).await;

    let request = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(301)),
        method: "tools/call".to_string(),
        params: Some(serde_json::json!({
            "name": "git_status",
            "arguments": null
        })),
    };

    let response = server.handle_request(&request).await.unwrap();
    assert!(
        response.error.is_none(),
        "arguments: null must be treated as empty object {{}}, got error: {:?}",
        response.error
    );
    let result = response.result.unwrap();
    assert_eq!(result.get("isError").and_then(Value::as_bool), Some(false));
}

#[cfg(unix)]
#[test]
fn test_build_directory_tree_skips_symlinks() {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("regular.txt"), "hello").unwrap();
    let secret = outside.path().join("outside_secret.txt");
    std::fs::write(&secret, "secret").unwrap();
    std::os::unix::fs::symlink(&secret, root.path().join("symlinked.txt")).unwrap();

    let server = McpServer::with_project_root_and_safety_config(
        root.path().to_path_buf(),
        crate::config::SafetyConfig {
            allowed_paths: vec!["/**".to_string()],
            ..crate::config::SafetyConfig::default()
        },
    );

    let tree = server.build_directory_tree(root.path(), 0, 2);
    assert!(tree.contains("regular.txt"), "{tree}");
    assert!(!tree.contains("symlinked.txt"), "{tree}");
}

#[tokio::test]
async fn test_resources_read_refuses_private_discovery_trees_and_symlinks() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("src_ok.rs"), "pub fn ok() {}\n").unwrap();

    for rel in [
        ".claude/settings.json",
        ".codex/auth.json",
        ".agents/notes.md",
        ".qwen/session.json",
        ".superpowers/plan.md",
        ".git/COMMIT_EDITMSG",
        ".selfware/tech_debt.json",
    ] {
        let full = root.path().join(rel);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(&full, format!("PRIVATE_SECRET_FOR_{rel}")).unwrap();
    }

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(
            root.path().join(".claude/settings.json"),
            root.path().join("innocent_link.json"),
        )
        .unwrap();
        std::os::unix::fs::symlink(root.path().join(".selfware"), root.path().join("state_dir"))
            .unwrap();
    }

    let server = McpServer::with_project_root_and_safety_config(
        root.path().to_path_buf(),
        crate::config::SafetyConfig {
            allowed_paths: vec!["/**".to_string()],
            ..crate::config::SafetyConfig::default()
        },
    );
    initialize_server(&server).await;

    let read_uri = |rel: &str| JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(1)),
        method: "resources/read".to_string(),
        params: Some(serde_json::json!({
            "uri": format!("selfware://project/file/{rel}")
        })),
    };

    let ok_resp = server.handle_request(&read_uri("src_ok.rs")).await.unwrap();
    assert!(ok_resp.error.is_none(), "{ok_resp:?}");

    let blocked = vec![
        ".claude/settings.json",
        ".codex/auth.json",
        ".agents/notes.md",
        ".qwen/session.json",
        ".superpowers/plan.md",
        ".git/COMMIT_EDITMSG",
        ".selfware/tech_debt.json",
    ];
    #[cfg(unix)]
    let blocked = {
        let mut blocked = blocked;
        blocked.push("innocent_link.json");
        blocked.push("state_dir/tech_debt.json");
        blocked
    };

    for rel in blocked {
        let resp = server.handle_request(&read_uri(rel)).await.unwrap();
        assert!(
            resp.result.is_none(),
            "private path {rel} must not return content: {resp:?}"
        );
        let err = resp
            .error
            .unwrap_or_else(|| panic!("expected error for {rel}"));
        assert_eq!(err.code, INVALID_PARAMS, "for {rel}: {err:?}");
        assert!(
            !err.message.contains("PRIVATE_SECRET_FOR_"),
            "error leaked content for {rel}: {err:?}"
        );
    }
}

#[tokio::test]
async fn test_project_files_resource_reports_depth_and_count_truncation() {
    let root = tempfile::tempdir().unwrap();
    // Depth 9 file: root/d1/d2/d3/d4/d5/d6/d7/d8/deep.rs (depth 9 > max_depth 8)
    let deep_dir = root.path().join("d1/d2/d3/d4/d5/d6/d7/d8");
    std::fs::create_dir_all(&deep_dir).unwrap();
    std::fs::write(deep_dir.join("deep.rs"), "pub fn deep() {}\n").unwrap();
    std::fs::write(root.path().join("top.rs"), "pub fn top() {}\n").unwrap();

    let server = McpServer::with_project_root_and_safety_config(
        root.path().to_path_buf(),
        crate::config::SafetyConfig {
            allowed_paths: vec!["/**".to_string()],
            ..crate::config::SafetyConfig::default()
        },
    );
    initialize_server(&server).await;

    let req = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(201)),
        method: "resources/read".to_string(),
        params: Some(serde_json::json!({"uri": "selfware://project/files"})),
    };
    let resp = server.handle_request(&req).await.unwrap();
    let text = resp.result.unwrap()["contents"][0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    let payload: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(payload["truncated"], true);
    assert_eq!(payload["max_depth"], 8);
    assert_eq!(payload["max_files"], 10_000);
    assert_eq!(payload["stop_reason"], "max_depth");
    assert_eq!(payload["total_returned"], 1);

    let count_capped = server.list_project_files_with_limits(16, 1);
    assert!(count_capped.truncated);
    assert_eq!(count_capped.total_returned, 1);
    assert_eq!(count_capped.stop_reason.as_deref(), Some("max_files"));
}

#[tokio::test]
async fn test_project_structure_resource_appends_truncation_footer_on_depth_or_entry_cap() {
    let root = tempfile::tempdir().unwrap();
    let deep_dir = root.path().join("a/b/c/d");
    std::fs::create_dir_all(&deep_dir).unwrap();
    std::fs::write(deep_dir.join("leaf.rs"), "pub fn leaf() {}\n").unwrap();

    let server = McpServer::with_project_root_and_safety_config(
        root.path().to_path_buf(),
        crate::config::SafetyConfig {
            allowed_paths: vec!["/**".to_string()],
            ..crate::config::SafetyConfig::default()
        },
    );
    initialize_server(&server).await;

    let req = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(Value::from(202)),
        method: "resources/read".to_string(),
        params: Some(serde_json::json!({"uri": "selfware://project/structure"})),
    };
    let resp = server.handle_request(&req).await.unwrap();
    let tree = resp.result.unwrap()["contents"][0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        tree.contains("... [truncated: omitted 2 entries (max_depth=4, max_entries=2000)]"),
        "expected truncation footer for depth-cut subtree, got:\n{tree}"
    );

    let entry_capped = server.build_directory_tree_with_limits(root.path(), 0, 10, 2);
    assert!(
        entry_capped.contains("... [truncated: omitted ")
            && entry_capped.contains("(max_depth=10, max_entries=2)]"),
        "expected entry-cap truncation footer, got:\n{entry_capped}"
    );
}

#[test]
fn test_project_structure_reports_capped_omitted_count_and_unreadable_dirs() {
    let root = tempfile::tempdir().unwrap();
    let sub = root.path().join("cut");
    std::fs::create_dir_all(&sub).unwrap();
    for idx in 0..5 {
        std::fs::write(sub.join(format!("f{idx}.rs")), "pub fn f() {}\n").unwrap();
    }

    let server = McpServer::with_project_root_and_safety_config(
        root.path().to_path_buf(),
        crate::config::SafetyConfig {
            allowed_paths: vec!["/**".to_string()],
            ..crate::config::SafetyConfig::default()
        },
    );

    // 1. Hitting MAX_OMITTED_SCAN (10000) renders "omitted at least 10000 entries"
    // rather than claiming an exact count of 10000.
    let mut seeded_omitted = 9_998usize;
    let mut capped = false;
    let mut unreadable = 0usize;
    server.count_omitted_tree_entries(
        &sub,
        10_000,
        &mut seeded_omitted,
        &mut capped,
        &mut unreadable,
    );
    assert_eq!(seeded_omitted, 10_000);
    assert!(capped, "reaching MAX_OMITTED_SCAN must set omitted_capped");
    assert_eq!(unreadable, 0);

    let capped_tree = server.build_directory_tree_with_scan_cap(root.path(), 0, 1, 2_000, 3);
    assert!(
        capped_tree.contains(
            "... [truncated: omitted at least 3 entries (max_depth=1, max_entries=2000)]"
        ),
        "expected 'omitted at least' phrasing when scan cap is reached, got:\n{capped_tree}"
    );

    // Also verify the default 10000 cap phrasing directly when >= 10000 entries are omitted:
    let mut remaining = 0usize;
    let mut omitted_10k = 9_999usize;
    let mut capped_10k = false;
    let mut unreadable_10k = 0usize;
    let _ = server.build_directory_tree_bounded(
        &sub,
        1,
        1,
        10_000,
        &mut remaining,
        &mut omitted_10k,
        &mut capped_10k,
        &mut unreadable_10k,
    );
    assert!(capped_10k && omitted_10k == 10_000);

    // 2. Unreadable directories inside or beyond max_depth surface `unreadable_entries`.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let locked_in_depth = root.path().join("locked_in_depth");
        let locked_beyond_depth = sub.join("locked_beyond");
        std::fs::create_dir_all(&locked_in_depth).unwrap();
        std::fs::create_dir_all(&locked_beyond_depth).unwrap();
        std::fs::write(locked_in_depth.join("secret.rs"), "fn s() {}\n").unwrap();
        std::fs::write(locked_beyond_depth.join("secret2.rs"), "fn s2() {}\n").unwrap();

        let orig_in = std::fs::metadata(&locked_in_depth).unwrap().permissions();
        let orig_beyond = std::fs::metadata(&locked_beyond_depth)
            .unwrap()
            .permissions();
        let mut none_in = orig_in.clone();
        none_in.set_mode(0o000);
        let mut none_beyond = orig_beyond.clone();
        none_beyond.set_mode(0o000);
        std::fs::set_permissions(&locked_in_depth, none_in).unwrap();
        std::fs::set_permissions(&locked_beyond_depth, none_beyond).unwrap();

        let still_locked = std::fs::read_dir(&locked_in_depth).is_err();
        let in_depth_tree = server.build_directory_tree_with_limits(root.path(), 0, 4, 2_000);
        let beyond_depth_tree = server.build_directory_tree_with_limits(root.path(), 0, 1, 2_000);

        let _ = std::fs::set_permissions(&locked_in_depth, orig_in);
        let _ = std::fs::set_permissions(&locked_beyond_depth, orig_beyond);

        if still_locked {
            assert!(
                in_depth_tree.contains("unreadable_entries=2"),
                "both unreadable directories must be surfaced, got:\n{in_depth_tree}"
            );
            assert!(
                beyond_depth_tree.contains("unreadable_entries=2"),
                "unreadable directories inside omitted subtrees must also be surfaced, got:\n{beyond_depth_tree}"
            );
        }
    }
}

#[tokio::test]
async fn test_mcp_mobile_prompts_and_tools_roundtrip_and_budget_enforcement() {
    let server = McpServer::with_explicit_safety_config(crate::config::SafetyConfig::default());
    let init_resp = server
        .handle_request(&JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            id: Some(Value::from(1)),
            method: "initialize".to_string(),
            params: Some(serde_json::json!({"protocolVersion": "2024-11-05"})),
        })
        .await
        .unwrap();
    assert!(init_resp.error.is_none());
    assert!(init_resp.result.as_ref().unwrap()["capabilities"]["prompts"].is_object());

    // 1. prompts/list exposes `mobile_substrate_capabilities`.
    let list_resp = server
        .handle_request(&JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            id: Some(Value::from(2)),
            method: "prompts/list".to_string(),
            params: None,
        })
        .await
        .unwrap();
    assert!(list_resp.error.is_none());
    let prompts = list_resp.result.unwrap()["prompts"]
        .as_array()
        .cloned()
        .unwrap();
    assert!(prompts
        .iter()
        .any(|p| p["name"] == "mobile_substrate_capabilities"));

    // 2. prompts/get returns measured prompt for selected phones.
    let get_ok = server
        .handle_request(&JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            id: Some(Value::from(3)),
            method: "prompts/get".to_string(),
            params: Some(serde_json::json!({
                "name": "mobile_substrate_capabilities",
                "arguments": {
                    "devices": "solana_seeker,iphone_16_pro",
                    "max_tokens": 8000
                }
            })),
        })
        .await
        .unwrap();
    assert!(get_ok.error.is_none());
    let get_res = get_ok.result.unwrap();
    assert!(get_res["measuredTokens"].as_u64().unwrap() > 200);
    let msg_text = get_res["messages"][0]["content"]["text"]
        .as_str()
        .unwrap_or("");
    assert!(msg_text.contains("Solana Seeker (Chapter 2)"));
    assert!(msg_text.contains("iPhone 16 Pro"));

    // 3. prompts/get fails closed with INVALID_PARAMS when max_tokens is exceeded.
    let get_over = server
        .handle_request(&JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            id: Some(Value::from(4)),
            method: "prompts/get".to_string(),
            params: Some(serde_json::json!({
                "name": "mobile_substrate_capabilities",
                "arguments": { "max_tokens": 40 }
            })),
        })
        .await
        .unwrap();
    assert!(get_over.result.is_none());
    let err = get_over.error.unwrap();
    assert_eq!(err.code, INVALID_PARAMS);
    assert!(err.data.unwrap()["shortfall_tokens"].as_u64().unwrap() > 0);

    // 4. tools/call activates deferred `mobile_capability_matrix` & `mobile_app_compat_audit`.
    let matrix_call = server
        .handle_request(&JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            id: Some(Value::from(5)),
            method: "tools/call".to_string(),
            params: Some(serde_json::json!({
                "name": "mobile_capability_matrix",
                "arguments": {
                    "mode": "fleet",
                    "devices": ["solana_seeker", "iphone_se_2022"]
                }
            })),
        })
        .await
        .unwrap();
    assert!(matrix_call.error.is_none());
    assert_eq!(matrix_call.result.as_ref().unwrap()["isError"], false);

    let audit_call = server
        .handle_request(&JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            id: Some(Value::from(6)),
            method: "tools/call".to_string(),
            params: Some(serde_json::json!({
                "name": "mobile_app_compat_audit",
                "arguments": {
                    "spec": {
                        "app_id": "seeker-vault-tracker",
                        "router_tools": ["create_micro_app", "check_privacy_ledger"],
                        "ui_nodes": [{"kind": "HStack", "children_count": 3, "wrap_on_compact": true}],
                        "swl_actions": ["AppendRecord", "ComputeSummary"],
                        "peripheral_commands": [{"cmd": "probe_inventory"}],
                        "solana_features": ["seed_vault_tee"],
                        "fallbacks": ["biometric_challenge"]
                    }
                }
            })),
        })
        .await
        .unwrap();
    assert!(audit_call.error.is_none());
    let audit_body: Value = serde_json::from_str(
        audit_call.result.unwrap()["content"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(audit_body["overall_ok"], true);
    assert_eq!(audit_body["device_count"], 10);
}

#[tokio::test]
async fn test_mcp_private_root_and_hard_link_set_truncated_and_non_empty_structure_notice() {
    // 1. Private root (`.claude/project`) must report `truncated: true`,
    // `stop_reason: "private_root"`, and a non-empty refusal notice in
    // `selfware://project/structure` (`S5-8`).
    let parent = tempfile::tempdir().unwrap();
    let private_root = parent.path().join(".claude/project");
    std::fs::create_dir_all(&private_root).unwrap();
    std::fs::write(private_root.join("secret.rs"), "pub fn secret() {}\n").unwrap();

    let private_server = McpServer::with_project_root_and_safety_config(
        private_root,
        crate::config::SafetyConfig {
            allowed_paths: vec!["/**".to_string()],
            ..crate::config::SafetyConfig::default()
        },
    );
    initialize_server(&private_server).await;

    let files_resp = private_server
        .handle_request(&JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            id: Some(Value::from(301)),
            method: "resources/read".to_string(),
            params: Some(serde_json::json!({"uri": "selfware://project/files"})),
        })
        .await
        .unwrap();
    let files_payload: Value = serde_json::from_str(
        files_resp.result.unwrap()["contents"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(files_payload["files"], serde_json::json!([]));
    assert_eq!(files_payload["truncated"], true, "{files_payload}");
    assert_eq!(
        files_payload["stop_reason"], "private_root",
        "{files_payload}"
    );

    let struct_resp = private_server
        .handle_request(&JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            id: Some(Value::from(302)),
            method: "resources/read".to_string(),
            params: Some(serde_json::json!({"uri": "selfware://project/structure"})),
        })
        .await
        .unwrap();
    let struct_text = struct_resp.result.unwrap()["contents"][0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        !struct_text.trim().is_empty()
            && struct_text.contains("truncated")
            && struct_text.contains("private_root")
            && !struct_text.contains("secret.rs"),
        "private root structure must emit a non-empty truncation notice without leaking contents: {struct_text:?}"
    );

    // 2. Discovered hard link inside an ordinary root sets `truncated: true` / `unsafe_file`.
    #[cfg(unix)]
    {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("ok.rs"), "pub fn ok() {}\n").unwrap();
        let outside_file = outside.path().join("outside.rs");
        std::fs::write(&outside_file, "pub fn secret() {}\n").unwrap();
        std::fs::hard_link(&outside_file, root.path().join("linked.rs")).unwrap();

        let server = McpServer::with_project_root_and_safety_config(
            root.path().to_path_buf(),
            crate::config::SafetyConfig {
                allowed_paths: vec!["/**".to_string()],
                ..crate::config::SafetyConfig::default()
            },
        );
        let listing = server.list_project_files_with_limits(8, 10_000);
        assert_eq!(listing.files, vec!["ok.rs".to_string()]);
        assert!(listing.truncated, "{listing:?}");
        assert_eq!(listing.stop_reason.as_deref(), Some("unsafe_file"));

        let tree = server.build_directory_tree(root.path(), 0, 4);
        assert!(tree.contains("ok.rs") && !tree.contains("linked.rs"));
        assert!(
            tree.contains("unreadable_entries=1"),
            "skipped hard link must mark structure truncated: {tree}"
        );
    }
}

#[tokio::test]
async fn test_mcp_safety_denied_workspace_root_sets_truncated_and_structure_refusal_notice() {
    let parent = tempfile::tempdir().unwrap();
    let denied_by_pattern = parent.path().join(".ssh");
    std::fs::create_dir_all(&denied_by_pattern).unwrap();
    std::fs::write(denied_by_pattern.join("id_ed25519"), "SECRET_KEY\n").unwrap();

    let unallowed_root = parent.path().join("unallowed_project");
    std::fs::create_dir_all(&unallowed_root).unwrap();
    std::fs::write(unallowed_root.join("main.rs"), "fn main() {}\n").unwrap();

    let other_allowed = parent.path().join("other_allowed");
    std::fs::create_dir_all(&other_allowed).unwrap();

    for (label, root_path, safety_cfg) in [
        (
            "denied_paths root (.ssh)",
            denied_by_pattern,
            crate::config::SafetyConfig {
                allowed_paths: vec!["/**".to_string()],
                ..crate::config::SafetyConfig::default()
            },
        ),
        (
            "outside allowed_paths root",
            unallowed_root,
            crate::config::SafetyConfig {
                allowed_paths: vec![format!("{}/**", other_allowed.display())],
                ..crate::config::SafetyConfig::default()
            },
        ),
    ] {
        let server = McpServer::with_project_root_and_safety_config(root_path, safety_cfg);
        initialize_server(&server).await;

        let files_resp = server
            .handle_request(&JsonRpcRequest {
                jsonrpc: "2.0".to_string(),
                id: Some(Value::from(401)),
                method: "resources/read".to_string(),
                params: Some(serde_json::json!({"uri": "selfware://project/files"})),
            })
            .await
            .unwrap();
        let files_payload: Value = serde_json::from_str(
            files_resp.result.unwrap()["contents"][0]["text"]
                .as_str()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            files_payload["files"],
            serde_json::json!([]),
            "{label}: {files_payload}"
        );
        assert_eq!(
            files_payload["truncated"], true,
            "{label}: safety-denied root must set truncated=true: {files_payload}"
        );
        assert_eq!(
            files_payload["stop_reason"], "denied_root",
            "{label}: expected denied_root stop_reason: {files_payload}"
        );

        let struct_resp = server
            .handle_request(&JsonRpcRequest {
                jsonrpc: "2.0".to_string(),
                id: Some(Value::from(402)),
                method: "resources/read".to_string(),
                params: Some(serde_json::json!({"uri": "selfware://project/structure"})),
            })
            .await
            .unwrap();
        let struct_text = struct_resp.result.unwrap()["contents"][0]["text"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(
            struct_text.contains("[truncated:")
                && struct_text.contains("denied_root")
                && !struct_text.contains("id_ed25519")
                && !struct_text.contains("main.rs"),
            "{label}: expected non-empty [truncated: denied_root ...] notice, got: {struct_text:?}"
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn test_mcp_non_utf8_paths_skip_lossy_replacement_and_mark_truncated() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("ok.rs"), "pub fn ok() {}\n").unwrap();
    let server = McpServer::with_project_root_and_safety_config(
        root.path().to_path_buf(),
        crate::config::SafetyConfig {
            allowed_paths: vec!["/**".to_string()],
            ..crate::config::SafetyConfig::default()
        },
    );

    // 1. Direct `build_directory_tree_bounded` / `build_directory_tree` on a non-UTF-8 directory path
    // omits the lossy U+FFFD name and emits the truncation footer.
    let non_utf8_dir = root
        .path()
        .join(OsStr::from_bytes(b"mcp_non_utf8_\xff_dir"));
    let bad_tree = server.build_directory_tree(&non_utf8_dir, 0, 4);
    assert!(
        !bad_tree.contains('\u{fffd}'),
        "must never emit lossy U+FFFD directory name: {bad_tree}"
    );
    assert!(
        bad_tree.contains("... [truncated: omitted 1 entries, unreadable_entries=1"),
        "expected omission footer on non-UTF-8 path, got: {bad_tree}"
    );

    // 2. When the host filesystem permits creating a non-UTF-8 file (e.g. Linux ext4/tmpfs),
    // verify both `selfware://project/files` and `selfware://project/structure` end-to-end.
    let bad_file = root.path().join(OsStr::from_bytes(b"bad_\xff.rs"));
    if std::fs::write(&bad_file, "pub fn bad() {}\n").is_ok() {
        let listing = server.list_project_files_with_limits(8, 10_000);
        assert_eq!(listing.files, vec!["ok.rs".to_string()]);
        assert_eq!(listing.omitted_non_utf8, 1);
        assert!(listing.truncated);
        assert_eq!(listing.stop_reason.as_deref(), Some("invalid_utf8_path"));
        assert!(listing.files.iter().all(|f| !f.contains('\u{fffd}')));

        let tree = server.build_directory_tree(root.path(), 0, 4);
        assert!(tree.contains("ok.rs"));
        assert!(!tree.contains('\u{fffd}'));
        assert!(
            tree.contains("... [truncated: omitted 1 entries, unreadable_entries=1"),
            "expected omission footer in tree:\n{tree}"
        );
    }
}
