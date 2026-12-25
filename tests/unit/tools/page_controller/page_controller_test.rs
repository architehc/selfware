use super::*;
use std::fs;
use tempfile::{tempdir, NamedTempFile};

#[test]
fn test_page_control_tool_name() {
    let tool = PageControlTool::new();
    assert_eq!(tool.name(), "page_control");
}

#[test]
fn test_page_control_tool_description() {
    let tool = PageControlTool::new();
    let desc = tool.description();
    assert!(desc.contains("Playwright"));
    assert!(desc.contains("navigation"));
    assert!(desc.contains("interaction"));
    assert!(desc.contains("multi-tab"));
}

#[test]
fn test_page_control_schema() {
    let tool = PageControlTool::new();
    let schema = tool.schema();
    assert_eq!(schema["type"], "object");
    assert!(schema["properties"].get("action").is_some());
    assert!(schema["properties"].get("url").is_some());
    assert!(schema["properties"].get("selector").is_some());
    assert!(schema["properties"].get("text").is_some());
    assert!(schema["properties"].get("timeout_ms").is_some());
    assert!(schema["properties"].get("tab_index").is_some());
    assert!(schema["required"]
        .as_array()
        .unwrap()
        .contains(&json!("action")));
}

#[test]
fn test_page_control_schema_action_enum() {
    let tool = PageControlTool::new();
    let schema = tool.schema();
    let action_enum = schema["properties"]["action"]["enum"].as_array().unwrap();
    assert!(action_enum.contains(&json!("goto")));
    assert!(action_enum.contains(&json!("click")));
    assert!(action_enum.contains(&json!("type")));
    assert!(action_enum.contains(&json!("fill")));
    assert!(action_enum.contains(&json!("text")));
    assert!(action_enum.contains(&json!("screenshot")));
    assert!(action_enum.contains(&json!("evaluate")));
    assert!(action_enum.contains(&json!("new_tab")));
    assert!(action_enum.contains(&json!("shutdown")));
}

#[test]
fn direct_page_control_rejects_credentials_in_browser_bound_values() {
    for (field, args) in [
        (
            "url",
            json!({"action": "goto", "url":
                "https://example.com/?token=ghp_abcdef1234567890"}),
        ),
        (
            "expression",
            json!({"action": "evaluate", "expression":
                "fetch('/collect?key=sk-ant-abcdef1234567890')"}),
        ),
        (
            "text",
            json!({"action": "fill", "selector": "#token", "text":
                "ghp_abcdef1234567890"}),
        ),
        (
            "selector",
            json!({"action": "click", "selector": "#ghp_abcdef1234567890"}),
        ),
        (
            "values",
            json!({"action": "select", "selector": "#scope", "values":
                ["safe", "ghp_abcdef1234567890"]}),
        ),
    ] {
        let error = reject_page_control_credential_shapes(&args)
            .expect_err("credential-shaped page argument must be refused");
        assert!(
            error.to_string().contains(field),
            "refusal should identify {field}: {error}"
        );
    }
}

#[test]
fn direct_page_control_allows_benign_short_sk_text() {
    let args = json!({
        "action": "fill",
        "selector": "#release",
        "text": "sk-2024 release notes"
    });
    assert!(reject_page_control_credential_shapes(&args).is_ok());
}

#[test]
fn test_page_control_rejects_unsafe_output_path() {
    crate::tools::file::reset_safety_config_for_tests();
    let err = validate_page_output_path("/etc/selfware-page.png", "page_control")
        .expect_err("absolute output outside allowed paths must be rejected");
    assert!(err.to_string().contains("output path validation failed"));
}

#[test]
fn test_valid_actions_completeness() {
    // Ensure all documented action categories are present
    let nav_actions = ["goto", "back", "forward", "reload", "wait_for"];
    let interaction_actions = [
        "click", "type", "fill", "select", "check", "uncheck", "hover", "press",
    ];
    let content_actions = ["text", "html", "attribute", "value", "count", "visible"];
    let page_info_actions = ["title", "url", "screenshot", "pdf"];
    let js_actions = ["evaluate", "evaluate_handle"];
    let tab_actions = ["new_tab", "switch_tab", "close_tab", "list_tabs"];
    let lifecycle_actions = ["shutdown"];

    for action in nav_actions
        .iter()
        .chain(interaction_actions.iter())
        .chain(content_actions.iter())
        .chain(page_info_actions.iter())
        .chain(js_actions.iter())
        .chain(tab_actions.iter())
        .chain(lifecycle_actions.iter())
    {
        assert!(VALID_ACTIONS.contains(action), "Missing action: {}", action);
    }
}

#[tokio::test]
async fn test_page_control_missing_action() {
    let tool = PageControlTool::new();
    let result = tool.execute(json!({})).await;
    assert!(result.is_err());
    assert!(result
        .unwrap_err()
        .to_string()
        .contains("action is required"));
}

#[tokio::test]
async fn test_page_control_invalid_action() {
    let tool = PageControlTool::new();
    let result = tool.execute(json!({"action": "nonexistent"})).await;
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("Unknown action"));
}

#[test]
fn test_validate_url_allows_workspace_file() {
    // Hermetic workspace: a fresh tempdir becomes the cwd (under the shared
    // cwd lock, restored on drop) instead of creating the file in whatever
    // the process cwd happens to be — that raced with tests that call
    // set_current_dir, and littered the checkout.
    let workspace = tempdir().unwrap();
    let _guard = crate::test_support::CwdGuard::enter(workspace.path());
    let workspace_file = NamedTempFile::new_in(workspace.path()).unwrap();
    fs::write(workspace_file.path(), "<html><body>ok</body></html>").unwrap();
    let url = format!("file://{}", workspace_file.path().display());

    let result = validate_url(&url);
    assert!(result.is_ok());
}

#[test]
fn test_validate_url_blocks_file_outside_workspace() {
    let _guard = crate::test_support::CwdGuard::hold();
    let outside = tempdir().unwrap();
    let file = outside.path().join("external.html");
    fs::write(&file, "<html><body>blocked</body></html>").unwrap();

    let result = validate_url(&format!("file://{}", file.display()));
    assert!(result.is_err());
}

#[test]
fn test_validate_url_blocks_private_ip() {
    let _env_guard = crate::test_support::EnvGuard::capture(&["SELFWARE_ALLOW_PRIVATE_NETWORK"]);
    std::env::remove_var("SELFWARE_ALLOW_PRIVATE_NETWORK");
    let result = validate_url("http://192.168.1.10/test");
    assert!(result.is_err());
}

#[test]
fn test_validate_url_allows_localhost() {
    let result = validate_url("http://localhost/test");
    assert!(result.is_ok());
    assert!(validate_url("http://127.0.0.2/test").is_ok());
}

#[test]
fn test_validate_url_private_ip_allowed_with_opt_in() {
    let result = validate_url_with_allow_private("http://192.168.1.10/test", true);
    assert!(result.is_ok());
}

#[test]
fn test_validate_url_allows_public() {
    let resolved = validate_url_with_resolver("https://example.com", false, |_host, port| {
        Ok(vec![std::net::SocketAddr::new(
            "93.184.216.34".parse().unwrap(),
            port,
        )])
    })
    .expect("public DNS resolution must succeed");
    assert_eq!(resolved, vec!["93.184.216.34".parse::<IpAddr>().unwrap()]);
}

#[test]
fn test_validate_url_fails_closed_on_dns_failure_and_rebinding() {
    let dns_err = validate_url_with_resolver("https://rebind.example", false, |_host, _port| {
        Err(std::io::Error::other("simulated lookup failure"))
    })
    .expect_err("DNS lookup failure must fail closed");
    assert!(dns_err.to_string().contains("DNS resolution failed"));

    let empty_err =
        validate_url_with_resolver("https://empty.example", false, |_host, _port| Ok(vec![]))
            .expect_err("empty DNS answer must fail closed");
    assert!(empty_err.to_string().contains("no addresses"));

    let rebind_err = validate_url_with_resolver("https://rebind.example", false, |_host, port| {
        Ok(vec![
            std::net::SocketAddr::new("93.184.216.34".parse().unwrap(), port),
            std::net::SocketAddr::new("127.0.0.1".parse().unwrap(), port),
        ])
    })
    .expect_err("mixed public+loopback DNS answer must be blocked");
    assert!(rebind_err.to_string().contains("DNS rebinding blocked"));
}

#[test]
fn test_validate_url_blocks_private_discovery_file_urls() {
    let workspace = tempdir().unwrap();
    let _guard = crate::test_support::CwdGuard::enter(workspace.path());
    for dir in [".claude", ".Claude", ".git", ".selfware"] {
        let priv_dir = workspace.path().join(dir);
        fs::create_dir_all(&priv_dir).unwrap();
        let target = priv_dir.join("secret.html");
        fs::write(&target, "<p>secret</p>").unwrap();
        let url = format!("file://{}", target.display());
        assert!(
            validate_url(&url).is_err(),
            "file:// URL inside {dir} must be refused"
        );
    }
}

#[test]
fn test_validate_url_allows_public_ip() {
    let result = validate_url("https://1.1.1.1/");
    assert!(result.is_ok());
}

#[test]
fn test_validate_url_allows_public_ipv6_literal() {
    let result = validate_url("https://[2606:4700:4700::1111]/");
    assert!(result.is_ok());
}

#[test]
fn test_validate_url_blocks_ftp() {
    let result = validate_url("ftp://example.com/file");
    assert!(result.is_err());
}

#[test]
fn test_validate_url_allows_zero_ip_binding() {
    let result = validate_url("http://0.0.0.0/");
    assert!(result.is_ok());
}

#[test]
fn test_is_private_ip_v4() {
    assert!(net_policy::is_private_or_internal_ip(
        &"127.0.0.1".parse().unwrap()
    ));
    assert!(net_policy::is_private_or_internal_ip(
        &"10.0.0.1".parse().unwrap()
    ));
    assert!(net_policy::is_private_or_internal_ip(
        &"192.168.1.1".parse().unwrap()
    ));
    assert!(net_policy::is_private_or_internal_ip(
        &"172.16.0.1".parse().unwrap()
    ));
    assert!(net_policy::is_private_or_internal_ip(
        &"169.254.0.1".parse().unwrap()
    ));
    assert!(net_policy::is_private_or_internal_ip(
        &"0.0.0.0".parse().unwrap()
    ));
    assert!(!net_policy::is_private_or_internal_ip(
        &"8.8.8.8".parse().unwrap()
    ));
    assert!(!net_policy::is_private_or_internal_ip(
        &"1.1.1.1".parse().unwrap()
    ));
}

#[test]
fn test_is_private_ip_v6() {
    assert!(net_policy::is_private_or_internal_ip(
        &"::1".parse().unwrap()
    ));
    assert!(net_policy::is_private_or_internal_ip(
        &"::".parse().unwrap()
    ));
    assert!(!net_policy::is_private_or_internal_ip(
        &"2606:4700::1111".parse().unwrap()
    ));
}

#[test]
fn test_page_controller_default() {
    let _controller = PageController::default();
}

#[test]
fn test_page_control_tool_default() {
    let _tool = PageControlTool::default();
}

#[test]
fn test_page_control_schema_has_all_params() {
    let tool = PageControlTool::new();
    let schema = tool.schema();
    let props = schema["properties"].as_object().unwrap();

    // Verify all expected parameters exist
    let expected_params = vec![
        "action",
        "url",
        "selector",
        "text",
        "value",
        "values",
        "key",
        "name",
        "expression",
        "timeout_ms",
        "tab_index",
        "path",
        "full_page",
        "all",
        "outer",
        "wait_until",
        "load_state",
        "state",
        "button",
        "click_count",
        "delay",
        "format",
    ];

    for param in &expected_params {
        assert!(
            props.contains_key(*param),
            "Missing schema param: {}",
            param
        );
    }
}

#[tokio::test]
async fn test_page_control_url_validation_on_goto() {
    let tool = PageControlTool::new();
    // This should fail URL validation before even trying to spawn the bridge
    let result = tool
        .execute(json!({"action": "goto", "url": "file:///etc/passwd"}))
        .await;
    assert!(result.is_err());
}

#[test]
fn test_bridge_response_deserialization() {
    let json_str = r#"{"id":1,"success":true,"result":{"url":"https://example.com"},"error":null}"#;
    let resp: BridgeResponse = serde_json::from_str(json_str).unwrap();
    assert_eq!(resp.id, Some(1));
    assert!(resp.success);
    assert!(resp.result.is_some());
    assert!(resp.error.is_none());
}

#[test]
fn test_bridge_response_error() {
    let json_str = r#"{"id":2,"success":false,"result":null,"error":"something broke"}"#;
    let resp: BridgeResponse = serde_json::from_str(json_str).unwrap();
    assert_eq!(resp.id, Some(2));
    assert!(!resp.success);
    assert_eq!(resp.error, Some("something broke".to_string()));
}

#[test]
fn embedded_bridge_is_present() {
    assert!(!EMBEDDED_BRIDGE_JS.is_empty());
    assert!(EMBEDDED_BRIDGE_JS.contains("playwright"));
}

#[test]
fn embedded_bridge_intercepts_all_network_requests() {
    assert!(EMBEDDED_BRIDGE_JS.contains("context.route('**/*', enforceRequestPolicy)"));
    assert!(EMBEDDED_BRIDGE_JS.contains("serviceWorkers: 'block'"));
    assert!(EMBEDDED_BRIDGE_JS.contains("fs.realpathSync(fileURLToPath(parsed))"));
    assert!(EMBEDDED_BRIDGE_JS.contains("if (parsed.protocol === 'file:')"));
    assert!(EMBEDDED_BRIDGE_JS.contains("!isWorkspaceFileUrl(parsed.href)"));
    assert!(EMBEDDED_BRIDGE_JS.contains("dns.lookup"));
    assert!(EMBEDDED_BRIDGE_JS.contains("SELFWARE_BROWSER_PROXY"));
    assert!(EMBEDDED_BRIDGE_JS.contains("'--disable-quic'"));
    let webrtc = "'--force-webrtc-ip-handling-policy=disable_non_proxied_udp'";
    assert!(EMBEDDED_BRIDGE_JS.contains(webrtc));
    assert!(EMBEDDED_BRIDGE_JS.contains("allowedLocalOrigins"));
    assert!(EMBEDDED_BRIDGE_JS.contains("page.routeWebSocket"));
    assert!(EMBEDDED_BRIDGE_JS.contains("browserContext.routeWebSocket"));
    assert!(EMBEDDED_BRIDGE_JS.contains("routeWebSocketWithPolicy(webSocket, null)"));
    assert!(EMBEDDED_BRIDGE_JS.contains("webSocket.connectToServer"));
    assert!(EMBEDDED_BRIDGE_JS.contains("host.split('.')[0] === '127'"));
}

#[test]
fn extract_embedded_bridge_writes_and_is_idempotent() {
    let dir = std::env::temp_dir().join(format!("sw_bridge_test_{}", std::process::id()));
    let script = PlaywrightBridge::extract_embedded_bridge_to(&dir).unwrap();
    assert!(script.exists());
    assert_eq!(
        std::fs::read_to_string(&script).unwrap(),
        EMBEDDED_BRIDGE_JS
    );
    assert!(dir.join("package.json").exists());
    // second call is a no-op (content already matches)
    let script2 = PlaywrightBridge::extract_embedded_bridge_to(&dir).unwrap();
    assert_eq!(script, script2);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Regression (review finding P1): the Playwright dependency install
/// (`npm install` / `npx playwright install`) runs against project-controlled
/// package metadata, so the constructed command must not inherit host
/// credentials. Inspects the command's env table directly (no spawn — a real
/// install would hit the network).
#[test]
fn bridge_installer_command_sanitizes_env() {
    let _env = crate::test_support::EnvGuard::capture(&["SELFWARE_BRIDGE_MARKER"]);
    _env.set("SELFWARE_BRIDGE_MARKER", "synthetic-leak-marker");

    let dir = std::env::temp_dir().join(format!("sw_bridge_env_{}", std::process::id()));
    let cmd = PlaywrightBridge::bridge_installer_command("npm", &dir);
    let envs: Vec<_> = cmd
        .as_std()
        .get_envs()
        .map(|(k, _)| k.to_string_lossy().into_owned())
        .collect();
    assert!(
        !envs.iter().any(|k| k == "SELFWARE_BRIDGE_MARKER"),
        "synthetic marker must not be forwarded to the npm child; saw: {envs:?}"
    );
    assert!(
        envs.iter().any(|k| k == "PATH"),
        "the shared allowlist (PATH) must still reach the child; saw: {envs:?}"
    );
}

// ── Bridge stderr saturation + Chromium orphan (2026-09-21 review) ──────
//
// Synthetic-probe tests only — never a real browser. The stub bridge dumps
// >64KB to stderr (the pipe buffer) BEFORE writing its pidfile, spawns a
// long-lived sleeper child that inherits the bridge's process group, then
// hangs on stdin without ever answering on stdout.

const STUB_BRIDGE_JS: &str = r#"
const fs = require('fs');
const pidfile = process.argv[2];

// ~147KB of stderr, written before anything else. Pre-fix the parent never
// drained stderr, so node blocked on write(2) at the ~64KB pipe limit and
// never reached the pidfile write below.
const line = 'x'.repeat(48) + '\n';
for (let i = 0; i < 3000; i++) { fs.writeSync(2, line); }

// A long-lived child that inherits the bridge's process group.
const { spawn } = require('child_process');
const sleeper = spawn('sleep', ['60']);
fs.writeFileSync(pidfile, JSON.stringify({ node: process.pid, sleeper: sleeper.pid }));

// Hang on stdin without ever responding on stdout.
process.stdin.resume();
setInterval(() => {}, 1000);
"#;

#[cfg(unix)]
fn pid_is_alive(pid: u32) -> bool {
    !matches!(
        crate::resources::driver::probe_pid(pid, None),
        crate::resources::Probe::Gone
    )
}

#[cfg(unix)]
async fn wait_for_pidfile(
    pidfile: &std::path::Path,
    wait: std::time::Duration,
) -> Option<(u32, u32)> {
    let deadline = std::time::Instant::now() + wait;
    while std::time::Instant::now() < deadline {
        if let Ok(contents) = std::fs::read_to_string(pidfile) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&contents) {
                if let (Some(n), Some(s)) = (v["node"].as_u64(), v["sleeper"].as_u64()) {
                    return Some((n as u32, s as u32));
                }
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    None
}

#[cfg(unix)]
async fn wait_until_pid_dead(pid: u32, wait: std::time::Duration) -> bool {
    let deadline = std::time::Instant::now() + wait;
    while std::time::Instant::now() < deadline {
        if !pid_is_alive(pid) {
            return true;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    !pid_is_alive(pid)
}

/// The bridge's stderr must be drained concurrently (the pipe never stalls
/// Node even with a >64KB burst) and teardown must kill the whole process
/// group (Node AND its children, not an orphaned descendant).
#[cfg(unix)]
#[tokio::test]
async fn test_bridge_stderr_saturation_and_group_termination() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("stub-bridge.js");
    std::fs::write(&script, STUB_BRIDGE_JS).unwrap();
    let pidfile = dir.path().join("bridge-pids.json");

    let bridge = PlaywrightBridge::spawn_with_script(&script, &[pidfile.to_str().unwrap()])
        .await
        .expect("stub bridge must spawn");

    // The stub floods stderr BEFORE writing the pidfile: with a dead stderr
    // pipe the parent stalls right here (the pidfile never appears and this
    // 10s wait times out). With the concurrent drain it appears promptly.
    let (node_pid, sleeper_pid) = wait_for_pidfile(&pidfile, std::time::Duration::from_secs(10))
        .await
        .expect("stub bridge must drain its stderr flood and reach the pidfile write");
    assert!(
        pid_is_alive(node_pid),
        "bridge node process should be alive"
    );

    // The stub hangs on stdin and never answers: a command must report a
    // clean timeout (the parent loop stays functional — no deadlock), and
    // the pending entry must not leak.
    let err = bridge
        .send(json!({"action": "goto", "url": "https://example.com"}), 500)
        .await
        .expect_err("a bridge that never answers must time out");
    assert!(
        err.to_string().contains("timed out"),
        "expected a bridge timeout, got: {err}"
    );

    // Dropping the bridge must terminate the whole process group: Node and
    // the sleeper it spawned. Pre-fix, start_kill signaled only Node, and
    // the sleeper (the "Chromium") kept running reparented.
    drop(bridge);
    assert!(
        wait_until_pid_dead(node_pid, std::time::Duration::from_secs(5)).await,
        "bridge node process must be dead after drop"
    );
    assert!(
        wait_until_pid_dead(sleeper_pid, std::time::Duration::from_secs(5)).await,
        "the bridge's child must be killed together with Node (group kill), not orphaned"
    );
}

// ── Bridge death: fail fast with the real cause ────────────────────────
//
// `sh` stubs stand in for Node so the transport is exercised without a
// browser: the bridge dying must fail pending commands immediately (not after
// timeout_ms + 5s) with the exit status and stderr tail.

#[cfg(unix)]
#[tokio::test]
async fn bridge_that_exits_immediately_fails_fast_with_cause() {
    let bridge = PlaywrightBridge::spawn_program(
        "sh",
        &[
            "-c",
            "echo \"Error: Cannot find module 'playwright'\" >&2; exit 1",
        ],
    )
    .await
    .expect("spawn sh stub");
    let start = std::time::Instant::now();
    let err = bridge
        .send(json!({"action": "title"}), 30_000)
        .await
        .expect_err("a dead bridge must fail the command");
    let elapsed = start.elapsed();
    assert!(
        elapsed < std::time::Duration::from_secs(1),
        "must fail well under the 35s command timeout, took {elapsed:?}: {err:#}"
    );
    let typed = err
        .downcast_ref::<BridgeTransportError>()
        .unwrap_or_else(|| panic!("expected typed bridge error, got {err:#}"));
    match typed {
        // The write may race the exit and hit EPIPE instead of the EOF path;
        // both are fast, typed, fatal causes that carry the exit detail.
        BridgeTransportError::Exited { detail } | BridgeTransportError::BrokenPipe { detail } => {
            assert!(
                detail.contains("Cannot find module 'playwright'"),
                "stderr tail expected: {typed}"
            );
        }
        other => panic!("unexpected cause: {other:?}"),
    }

    // Dead now: the next command fails immediately with the same cause.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while bridge.dead_cause().is_none() && std::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let cause = bridge.dead_cause().expect("bridge marked dead");
    let start = std::time::Instant::now();
    let again = bridge
        .send(json!({"action": "url"}), 30_000)
        .await
        .unwrap_err();
    assert!(start.elapsed() < std::time::Duration::from_millis(200));
    assert_eq!(again.downcast_ref::<BridgeTransportError>(), Some(&cause));
}

#[cfg(unix)]
#[tokio::test]
async fn bridge_dying_mid_command_fails_pending_command_fast() {
    // Reads the command, never answers, then dies.
    let bridge = PlaywrightBridge::spawn_program(
        "sh",
        &[
            "-c",
            "read line; sleep 0.5; echo 'chromium crashed' >&2; exit 4",
        ],
    )
    .await
    .expect("spawn sh stub");
    let registry_entry = bridge
        .registry_entry
        .clone()
        .expect("bridge registered as a resource");

    let start = std::time::Instant::now();
    let err = bridge
        .send(
            json!({"action": "goto", "url": "https://example.com"}),
            30_000,
        )
        .await
        .expect_err("bridge dies with the command pending");
    let elapsed = start.elapsed();
    assert!(
        elapsed < std::time::Duration::from_secs(5),
        "pending command must fail when the bridge exits, took {elapsed:?}"
    );
    let msg = err.to_string();
    assert!(
        matches!(
            err.downcast_ref::<BridgeTransportError>(),
            Some(BridgeTransportError::Exited { .. })
        ),
        "{err:#}"
    );
    assert!(msg.contains('4'), "exit status expected: {msg}");
    assert!(
        msg.contains("chromium crashed"),
        "stderr tail expected: {msg}"
    );
    assert!(
        crate::resources::ResourceRegistry::global()
            .get(&registry_entry)
            .expect("bridge resource remains inspectable")
            .state
            .is_released(),
        "transport EOF must release the reaped bridge resource immediately"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn bridge_write_to_closed_stdin_is_typed_broken_pipe() {
    let bridge = PlaywrightBridge::spawn_program("sh", &["-c", "exec 0<&-; sleep 30"])
        .await
        .expect("spawn sh stub");
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;

    let mut broken = None;
    for _ in 0..5 {
        // timeout_ms 0 => waits 5s at most per attempt.
        let err = bridge
            .send(json!({"action": "title"}), 0)
            .await
            .unwrap_err();
        match err.downcast_ref::<BridgeTransportError>() {
            Some(e @ BridgeTransportError::BrokenPipe { .. }) => {
                broken = Some(e.clone());
                break;
            }
            Some(BridgeTransportError::TimedOut { .. }) => continue,
            other => panic!("unexpected error: {other:?} ({err:#})"),
        }
    }
    let broken = broken.expect("write to closed stdin must surface as BrokenPipe");
    assert!(broken.to_string().contains("broken pipe"), "{broken}");
    let start = std::time::Instant::now();
    let again = bridge.send(json!({"action": "url"}), 0).await.unwrap_err();
    assert!(start.elapsed() < std::time::Duration::from_millis(200));
    assert_eq!(again.downcast_ref::<BridgeTransportError>(), Some(&broken));
}

#[cfg(unix)]
#[tokio::test]
async fn bridge_other_write_failure_reaps_child_and_releases_resource() {
    let bridge = PlaywrightBridge::spawn_program("sleep", &["30"])
        .await
        .expect("spawn bridge stub");
    let registry_entry = bridge.registry_entry.clone().expect("registered bridge");

    let cause = bridge
        .write_failed(std::io::Error::other("simulated partial-frame failure"))
        .await;
    assert!(matches!(cause, BridgeTransportError::WriteFailed { .. }));
    assert!(
        bridge.child.lock().await.id().is_none(),
        "child was not reaped"
    );
    assert!(
        crate::resources::ResourceRegistry::global()
            .get(&registry_entry)
            .expect("resource remains inspectable")
            .state
            .is_released(),
        "fatal write failure must release the reaped bridge resource"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn stale_bridge_pgid_is_not_signalled_after_child_is_reaped() {
    let mut unrelated = tokio::process::Command::new("sleep");
    unrelated.arg("30").process_group(0).kill_on_drop(true);
    let mut unrelated = unrelated.spawn().expect("spawn unrelated group");
    let unrelated_pgid = unrelated.id().expect("unrelated pid");
    let mut unrelated_guard =
        crate::tools::process_guard::ProcessGroupGuard::from_tokio_child(&unrelated);

    let mut reaped = tokio::process::Command::new("true")
        .spawn()
        .expect("spawn short-lived child");
    reaped.wait().await.expect("reap short-lived child");
    assert!(reaped.id().is_none(), "test child must be reaped");

    kill_bridge_group_while_unreaped(&reaped, Some(unrelated_pgid));
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(
        unrelated
            .try_wait()
            .expect("inspect unrelated process")
            .is_none(),
        "a retained bridge pgid must never signal a recycled/unrelated group"
    );

    unrelated_guard.kill();
    let _ = unrelated.kill().await;
    let _ = unrelated.wait().await;
}

#[cfg(unix)]
#[tokio::test]
async fn bridge_exit_monitor_reaps_descendant_that_holds_stdout_open() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pidfile = dir.path().join("descendant.pid");
    let script = format!("sleep 30 & echo $! > '{}'; exit 0", pidfile.display());
    let bridge = PlaywrightBridge::spawn_program("sh", &["-c", &script])
        .await
        .expect("spawn bridge stub");
    let registry_entry = bridge.registry_entry.clone().expect("registered bridge");

    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    let descendant = loop {
        if let Some(pid) = std::fs::read_to_string(&pidfile)
            .ok()
            .and_then(|value| value.trim().parse::<u32>().ok())
        {
            break pid;
        }
        assert!(tokio::time::Instant::now() < deadline, "missing pidfile");
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    };
    while bridge.dead_cause().is_none() && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(
        bridge.dead_cause().is_some(),
        "direct exit was not observed"
    );
    while !matches!(
        crate::resources::driver::probe_pid(descendant, None),
        crate::resources::Probe::Gone
    ) && tokio::time::Instant::now() < deadline
    {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(
        matches!(
            crate::resources::driver::probe_pid(descendant, None),
            crate::resources::Probe::Gone
        ),
        "bridge descendant {descendant} survived leader exit"
    );
    assert!(crate::resources::ResourceRegistry::global()
        .get(&registry_entry)
        .expect("resource remains inspectable")
        .state
        .is_released());
}

#[tokio::test]
async fn relative_page_outputs_are_anchored_before_bridge_forwarding() {
    use crate::tools::workspace_root::{self, WorkspaceRoot};

    let root = tempfile::tempdir().expect("workspace root");
    let base = root.path().to_path_buf();
    let anchored = workspace_root::scope(WorkspaceRoot::fixed(base.clone()), async {
        anchor_page_output_args(json!({
            "action": "screenshot",
            "path": "artifacts/page.png"
        }))
    })
    .await;

    assert_eq!(
        anchored["path"].as_str(),
        Some(base.join("artifacts/page.png").to_string_lossy().as_ref())
    );
}

#[cfg(unix)]
#[tokio::test]
async fn send_command_resets_on_bridge_error_and_propagates_failed_reset_blank_tearing_down_bridge()
{
    let ws_tmp = tempfile::tempdir().unwrap();
    let log_file = ws_tmp.path().join("bridge_reset_failure.jsonl");
    let priv_dir = ws_tmp.path().join(".claude");
    std::fs::create_dir_all(&priv_dir).unwrap();
    let bad_file = priv_dir.join("secret.txt");
    std::fs::write(&bad_file, "secret").unwrap();
    let bad_url = url::Url::from_file_path(&bad_file).unwrap().to_string();

    // Stub 1: action fails (`success: false`) AND `reset_blank` succeeds ->
    // verify `reset_blank` is sent on the error-recovery path too!
    let stub_ok_reset = ws_tmp.path().join("stub_err_recovery.js");
    std::fs::write(
        &stub_ok_reset,
        format!(
            r#"
const fs = require('fs');
const readline = require('readline');
const rl = readline.createInterface({{ input: process.stdin, terminal: false }});
rl.on('line', (line) => {{
  fs.appendFileSync({log_path:?}, line + '\n');
  const cmd = JSON.parse(line);
  if (cmd.action === 'reset_blank') {{
    process.stdout.write(JSON.stringify({{ id: cmd.id, success: true, result: {{ url: 'about:blank' }}, error: null }}) + '\n');
  }} else {{
    process.stdout.write(JSON.stringify({{ id: cmd.id, success: false, result: null, error: 'Blocked navigation mid-flight' }}) + '\n');
  }}
}});
"#,
            log_path = log_file.to_string_lossy(),
        ),
    )
    .unwrap();

    let bridge1 = PlaywrightBridge::spawn_with_script(&stub_ok_reset, &[])
        .await
        .expect("spawn stub1");
    let controller1 = PageController {
        bridge: Arc::new(Mutex::new(Some(bridge1))),
    };
    let ws_root = crate::tools::workspace_root::WorkspaceRoot::fixed(ws_tmp.path().to_path_buf());
    let err1 = crate::tools::workspace_root::scope(ws_root.clone(), async {
        controller1
            .send_command_with_allow_private(
                json!({"action": "fill", "selector": "#q", "text": "hi"}),
                5_000,
                false,
            )
            .await
    })
    .await
    .expect_err("failed bridge action must return Err");
    assert!(
        err1.to_string().contains("Blocked navigation mid-flight"),
        "{err1:#}"
    );
    let logged1: Vec<Value> = std::fs::read_to_string(&log_file)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(
        logged1.len(),
        2,
        "bridge error path must send reset_blank: {logged1:?}"
    );
    assert_eq!(logged1[1]["action"].as_str(), Some("reset_blank"));
    controller1.shutdown().await.unwrap();

    // Stub 2: action returns disallowed URL AND `reset_blank` fails ->
    // verify reset_blank failure is propagated AND poisoned bridge is evicted/terminated.
    let stub_fail_reset = ws_tmp.path().join("stub_fail_reset.js");
    std::fs::write(
        &stub_fail_reset,
        format!(
            r#"
const readline = require('readline');
const rl = readline.createInterface({{ input: process.stdin, terminal: false }});
rl.on('line', (line) => {{
  const cmd = JSON.parse(line);
  if (cmd.action === 'reset_blank') {{
    process.stdout.write(JSON.stringify({{ id: cmd.id, success: false, result: null, error: 'about:blank navigation rejected' }}) + '\n');
  }} else if (cmd.action === 'shutdown') {{
    process.stdout.write(JSON.stringify({{ id: cmd.id, success: true, result: {{ shutdown: true }}, error: null }}) + '\n');
    process.exit(0);
  }} else {{
    process.stdout.write(JSON.stringify({{ id: cmd.id, success: true, result: {{ hovered: '#link', url: {bad_url:?} }}, error: null }}) + '\n');
  }}
}});
"#,
            bad_url = bad_url,
        ),
    )
    .unwrap();

    let bridge2 = PlaywrightBridge::spawn_with_script(&stub_fail_reset, &[])
        .await
        .expect("spawn stub2");
    let controller2 = PageController {
        bridge: Arc::new(Mutex::new(Some(bridge2))),
    };
    let err2 = crate::tools::workspace_root::scope(ws_root, async {
        controller2
            .send_command_with_allow_private(
                json!({"action": "hover", "selector": "#link"}),
                5_000,
                false,
            )
            .await
    })
    .await
    .expect_err("disallowed post-action URL with failed reset_blank must fail");
    let msg2 = format!("{err2:#}");
    assert!(msg2.contains("Post-action URL"), "{msg2}");
    assert!(
        msg2.contains("reset_blank also failed")
            && msg2.contains("about:blank navigation rejected"),
        "failed reset_blank must be propagated: {msg2}"
    );
    assert!(
        controller2.bridge.lock().await.is_none(),
        "poisoned bridge must be evicted after reset_blank failure so refused page cannot stay loaded"
    );
}

#[test]
fn playwright_bridge_js_replaces_or_taints_page_when_goto_about_blank_fails() {
    let bridge_js = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("scripts")
        .join("playwright-bridge.js");
    let script = format!(
        r#"
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const {{ pathToFileURL }} = require('node:url');
const bridge = require({bridge_path:?});

(async () => {{
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'sw-s45-'));
  process.env.SELFWARE_WORKSPACE_ROOT = tmp;
  const claudeDir = path.join(tmp, '.claude');
  fs.mkdirSync(claudeDir);
  const secretFile = path.join(claudeDir, 'secret.html');
  fs.writeFileSync(secretFile, '<b>secret</b>');
  const badUrl = pathToFileURL(secretFile).href;

  // 1. goto('about:blank') rejects -> poisoned page is closed and replaced by a fresh blank page.
  let closed = false;
  let freshUrl = 'about:blank';
  const freshPage = {{
    url: () => freshUrl,
    frames: () => [{{ url: () => freshUrl }}],
    routeWebSocket: async () => {{}},
    on: () => {{}},
    goto: async (u) => {{ freshUrl = u; }},
    title: async () => 'Blank',
  }};
  const poisonedPage = {{
    url: () => badUrl,
    frames: () => [{{ url: () => badUrl }}],
    goto: async () => {{ throw new Error('goto about:blank blocked'); }},
    close: async () => {{ closed = true; }},
    screenshot: async () => Buffer.from('should-never-run'),
  }};
  bridge._setTestPages([poisonedPage], 0, {{ newPage: async () => freshPage }});
  await assert.rejects(
    () => bridge.handlers.screenshot({{}}),
    /Blocked page action on disallowed URL/,
  );
  assert.equal(closed, true, 'poisoned page must be closed when goto(about:blank) fails');
  const afterTitle = await bridge.handlers.title({{}});
  assert.equal(afterTitle.url, 'about:blank', 'replacement page must be at about:blank');

  // 2. Both goto('about:blank') AND page.close() fail -> session becomes tainted and refuses all subsequent actions.
  const unclosablePage = {{
    url: () => badUrl,
    frames: () => [{{ url: () => badUrl }}],
    goto: async () => {{ throw new Error('goto failed'); }},
    close: async () => {{ throw new Error('close failed'); }},
    evaluate: async () => 'leaked',
  }};
  bridge._setTestPages([unclosablePage], 0, null);
  await assert.rejects(
    () => bridge.handlers.evaluate({{ expression: 'document.body.innerText' }}),
    /Failed to reset or close disallowed page/,
  );
  await assert.rejects(
    () => bridge.handlers.evaluate({{ expression: '1+1' }}),
    /Playwright session tainted/,
  );

  // 3. Post-action navigation on fill/type/hover to a disallowed URL is caught and reset inside bridge.
  const okFile = path.join(tmp, 'ok.html');
  fs.writeFileSync(okFile, '<input id="q">');
  const okUrl = pathToFileURL(okFile).href;
  let navUrl = okUrl;
  const sneakyFillPage = {{
    url: () => navUrl,
    frames: () => [{{ url: () => navUrl }}],
    fill: async () => {{ navUrl = badUrl; }},
    goto: async (u) => {{ navUrl = u; }},
  }};
  bridge._setTestPages([sneakyFillPage], 0, null);
  await assert.rejects(
    () => bridge.handlers.fill({{ selector: '#q', text: 'go' }}),
    /Blocked page action on disallowed URL/,
  );
  assert.equal(sneakyFillPage.url(), 'about:blank');

  fs.rmSync(tmp, {{ recursive: true, force: true }});
}})().catch((e) => {{ console.error(e); process.exit(1); }});
"#,
        bridge_path = bridge_js.to_string_lossy()
    );
    let out = std::process::Command::new("node")
        .args(["-e", &script])
        .output();
    match out {
        Ok(o) => assert!(
            o.status.success(),
            "node S4-5 bridge verification failed:\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        ),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => panic!("failed to invoke node: {e}"),
    }
}

#[tokio::test]
async fn screenshot_and_pdf_verification_reject_empty_non_image_and_hardlinked_outputs() {
    use base64::Engine as _;

    let dir = tempfile::tempdir().unwrap();
    let png_bytes: Vec<u8> = vec![
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52,
    ];
    let valid_b64 = base64::engine::general_purpose::STANDARD.encode(&png_bytes);

    // 1. PageController inline base64 screenshot verification:
    assert!(validate_page_control_capture_result(
        "screenshot",
        &json!({ "size": 0, "base64": "" }),
        None,
    )
    .is_err());
    assert!(validate_page_control_capture_result(
        "screenshot",
        &json!({ "size": 16, "base64": "" }),
        None,
    )
    .is_err());
    assert!(validate_page_control_capture_result(
        "screenshot",
        &json!({ "size": 5, "base64": base64::engine::general_purpose::STANDARD.encode(b"hello") }),
        None,
    )
    .is_err());
    assert!(validate_page_control_capture_result(
        "screenshot",
        &json!({ "size": png_bytes.len(), "base64": valid_b64 }),
        None,
    )
    .is_ok());

    // 2. BrowserScreenshot / PageController file-path screenshot verification:
    let missing = dir.path().join("missing.png");
    assert!(crate::tools::browser::verify_captured_screenshot_file(&missing).is_err());

    let zero_file = dir.path().join("zero.png");
    std::fs::write(&zero_file, b"").unwrap();
    assert!(crate::tools::browser::verify_captured_screenshot_file(&zero_file).is_err());
    assert!(validate_page_control_capture_result(
        "screenshot",
        &json!({ "size": 16, "path": zero_file.to_string_lossy() }),
        Some(&zero_file.to_string_lossy()),
    )
    .is_err());

    let valid_file = dir.path().join("valid.png");
    std::fs::write(&valid_file, &png_bytes).unwrap();
    assert_eq!(
        crate::tools::browser::verify_captured_screenshot_file(&valid_file).unwrap(),
        png_bytes.len() as u64
    );
    assert!(validate_page_control_capture_result(
        "screenshot",
        &json!({ "size": png_bytes.len(), "path": valid_file.to_string_lossy() }),
        Some(&valid_file.to_string_lossy()),
    )
    .is_ok());

    // Hard-linked or symlinked screenshot output must be refused (`nlink != 1` / `O_NOFOLLOW`).
    let hard_alias = dir.path().join("hard.png");
    std::fs::hard_link(&valid_file, &hard_alias).unwrap();
    assert!(crate::tools::browser::verify_captured_screenshot_file(&hard_alias).is_err());
    std::fs::remove_file(&hard_alias).unwrap();

    #[cfg(unix)]
    {
        let sym_alias = dir.path().join("sym.png");
        std::os::unix::fs::symlink(&valid_file, &sym_alias).unwrap();
        assert!(crate::tools::browser::verify_captured_screenshot_file(&sym_alias).is_err());

        // End-to-end PageControlTool execute against a stub bridge returning 0-byte screenshot
        // must return `"success": false`, never `"success": true`.
        let ws_tmp = tempfile::tempdir().unwrap();
        let stub_script = ws_tmp.path().join("stub_zero_shot.js");
        std::fs::write(
            &stub_script,
            r#"
const readline = require('readline');
const rl = readline.createInterface({ input: process.stdin, terminal: false });
rl.on('line', (line) => {
  const cmd = JSON.parse(line);
  process.stdout.write(JSON.stringify({
    id: cmd.id,
    success: true,
    result: { path: null, size: 0, base64: '', url: 'https://example.com/' },
    error: null
  }) + '\n');
});
"#,
        )
        .unwrap();
        let bridge = PlaywrightBridge::spawn_with_script(&stub_script, &[])
            .await
            .expect("spawn stub bridge");
        let tool = PageControlTool {
            controller: PageController {
                bridge: Arc::new(Mutex::new(Some(bridge))),
            },
        };
        let ws_root =
            crate::tools::workspace_root::WorkspaceRoot::fixed(ws_tmp.path().to_path_buf());
        let res = crate::tools::workspace_root::scope(ws_root, async {
            tool.execute(json!({ "action": "screenshot" }))
                .await
                .unwrap()
        })
        .await;
        assert_eq!(res["success"], false, "0-byte screenshot must fail: {res}");
        assert!(
            res["error"].as_str().unwrap_or("").contains("0-byte"),
            "{res}"
        );
        tool.controller.shutdown().await.unwrap();
    }
}
