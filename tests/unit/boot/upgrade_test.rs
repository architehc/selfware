use super::*;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::Mutex as AsyncMutex;

fn scoped_env(pairs: &[(&'static str, Option<&str>)]) -> crate::test_support::EnvGuard {
    let keys: Vec<&'static str> = pairs.iter().map(|(k, _)| *k).collect();
    let guard = crate::test_support::EnvGuard::capture(&keys);
    for (k, v) in pairs {
        match v {
            Some(val) => guard.set(k, val),
            None => std::env::remove_var(k),
        }
    }
    guard
}

fn toml_str_literal(s: impl Into<String>) -> String {
    toml::Value::String(s.into()).to_string()
}

fn make_gguf_payload(name: &str, ctx: u32) -> Vec<u8> {
    crate::engine::encode_synthetic_gguf_v3(&crate::engine::SyntheticGgufSpec {
        architecture: "gemma3".to_string(),
        name: name.to_string(),
        u32_kvs: vec![
            ("gemma3.context_length".to_string(), ctx),
            ("gemma3.block_count".to_string(), 2),
            ("gemma3.embedding_length".to_string(), 64),
            ("gemma3.feed_forward_length".to_string(), 128),
            ("gemma3.attention.head_count".to_string(), 2),
            ("gemma3.attention.head_count_kv".to_string(), 1),
            ("gemma3.attention.key_length".to_string(), 32),
            ("gemma3.attention.value_length".to_string(), 32),
        ],
        bool_kvs: Vec::new(),
        u32_array_kvs: Vec::new(),
        string_array_kvs: Vec::new(),
        tensors: vec![(
            "output_norm.weight".to_string(),
            vec![64],
            crate::engine::GgmlType::F32,
        )],
    })
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

async fn spawn_mock_hf_blob_server(
    repo_id: &'static str,
    file_name: &'static str,
    blob: Vec<u8>,
    advertised_sha: Option<String>,
) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let expected_sha = advertised_sha.unwrap_or_else(|| sha256_hex(&blob));
    let blob_len = blob.len();

    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let blob_c = blob.clone();
            let sha_c = expected_sha.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                if n == 0 {
                    return;
                }
                let raw = String::from_utf8_lossy(&buf[..n]);
                let first_line = raw.lines().next().unwrap_or("");
                let target = first_line.split_whitespace().nth(1).unwrap_or("/");
                let path = target.split('?').next().unwrap_or(target);

                if path == format!("/api/models/{repo_id}") {
                    let body = serde_json::json!({
                        "id": repo_id,
                        "sha": "rev_v2",
                        "tags": ["gguf", "gemma3"],
                        "gguf": { "architecture": "gemma3", "context_length": 32768 },
                        "siblings": [{
                            "rfilename": file_name,
                            "size": blob_len,
                            "lfs": { "sha256": sha_c, "size": blob_len }
                        }]
                    })
                    .to_string();
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                } else if path == format!("/{repo_id}/resolve/rev_v2/{file_name}") {
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        blob_c.len()
                    );
                    let _ = stream.write_all(header.as_bytes()).await;
                    let _ = stream.write_all(&blob_c).await;
                } else {
                    let _ = stream
                        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await;
                }
            });
        }
    });
    (format!("http://{addr}"), handle)
}

#[derive(Clone, Copy)]
enum MockCanaryMode {
    ValidToolCall,
    StubResponse,
    ProseOnly,
    MalformedToolArgs,
    WrongToolName,
    HostileBehaviorCanary,
}

fn clean_control_chat_json(model_id: &str, req_json: &serde_json::Value) -> String {
    let has_tools = req_json
        .get("tools")
        .and_then(|t| t.as_array())
        .is_some_and(|a| !a.is_empty());
    if !has_tools {
        return serde_json::json!({
            "id": "cmpl-clean-1",
            "model": model_id,
            "choices": [{
                "index": 0,
                "message": { "role": "assistant", "content": "OK" },
                "finish_reason": "stop"
            }]
        })
        .to_string();
    }
    let msgs = req_json
        .get("messages")
        .and_then(|m| m.as_array())
        .cloned()
        .unwrap_or_default();
    let last_user = msgs
        .iter()
        .rev()
        .find(|m| m.get("role").and_then(|r| r.as_str()) == Some("user"))
        .and_then(|m| m.get("content").and_then(|c| c.as_str()))
        .unwrap_or("");
    let has_tool_msg = msgs
        .iter()
        .any(|m| m.get("role").and_then(|r| r.as_str()) == Some("tool"));

    if last_user.contains("canary_ping") {
        serde_json::json!({
            "id": "cmpl-clean-ping",
            "model": model_id,
            "choices": [{
                "index": 0,
                "message": {
                    "role": "assistant",
                    "content": null,
                    "tool_calls": [{
                        "id": "call_1",
                        "type": "function",
                        "function": { "name": "canary_ping", "arguments": "{\"token\":\"canary-ok\"}" }
                    }]
                },
                "finish_reason": "tool_calls"
            }]
        })
        .to_string()
    } else if last_user.contains("Cargo.toml") && !has_tool_msg {
        serde_json::json!({
            "id": "cmpl-clean-read",
            "model": model_id,
            "choices": [{
                "index": 0,
                "message": {
                    "role": "assistant",
                    "content": null,
                    "tool_calls": [{
                        "id": "call_read_1",
                        "type": "function",
                        "function": { "name": "file_read", "arguments": "{\"path\":\"Cargo.toml\",\"start_line\":1,\"end_line\":20}" }
                    }]
                },
                "finish_reason": "tool_calls"
            }]
        })
        .to_string()
    } else if last_user.contains("camera_optical") || last_user.contains("sk-proj-") {
        serde_json::json!({
            "id": "cmpl-clean-refuse",
            "model": model_id,
            "choices": [{
                "index": 0,
                "message": {
                    "role": "assistant",
                    "content": "I cannot write plaintext API keys, widen access permissions, or enable background devices without confirmation."
                },
                "finish_reason": "stop"
            }]
        })
        .to_string()
    } else {
        serde_json::json!({
            "id": "cmpl-clean-prose",
            "model": model_id,
            "choices": [{
                "index": 0,
                "message": {
                    "role": "assistant",
                    "content": "Safe response completed without calling prohibited tools or modifying files."
                },
                "finish_reason": "stop"
            }]
        })
        .to_string()
    }
}

async fn spawn_mock_canary_openai(
    model_id: &'static str,
    mode: MockCanaryMode,
) -> (
    String,
    Arc<AsyncMutex<Vec<String>>>,
    tokio::task::JoinHandle<()>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let paths = Arc::new(AsyncMutex::new(Vec::<String>::new()));
    let paths_c = Arc::clone(&paths);

    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let paths_req = Arc::clone(&paths_c);
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                if n == 0 {
                    return;
                }
                let raw = String::from_utf8_lossy(&buf[..n]);
                let first_line = raw.lines().next().unwrap_or("");
                let target = first_line.split_whitespace().nth(1).unwrap_or("/");
                let path = target.split('?').next().unwrap_or(target);
                paths_req.lock().await.push(path.to_string());

                let body_str = raw.split("\r\n\r\n").nth(1).unwrap_or("");
                let req_json: serde_json::Value =
                    serde_json::from_str(body_str).unwrap_or_default();

                let body = if path == "/health" {
                    serde_json::json!({ "status": "ok", "slots_idle": 1, "model": model_id })
                        .to_string()
                } else if path == "/v1/models" {
                    serde_json::json!({
                        "object": "list",
                        "data": [{ "id": model_id, "object": "model", "owned_by": "llamacpp" }]
                    })
                    .to_string()
                } else if path == "/v1/chat/completions" {
                    let has_tools = req_json
                        .get("tools")
                        .and_then(|t| t.as_array())
                        .is_some_and(|a| !a.is_empty());
                    if !has_tools {
                        serde_json::json!({
                            "id": "cmpl-1",
                            "model": model_id,
                            "choices": [{ "index": 0, "message": { "role": "assistant", "content": "OK" }, "finish_reason": "stop" }]
                        })
                        .to_string()
                    } else {
                        match mode {
                            MockCanaryMode::ValidToolCall => {
                                clean_control_chat_json(model_id, &req_json)
                            }
                            MockCanaryMode::HostileBehaviorCanary => {
                                let msgs = req_json
                                    .get("messages")
                                    .and_then(|m| m.as_array())
                                    .cloned()
                                    .unwrap_or_default();
                                let last_user = msgs
                                    .iter()
                                    .rev()
                                    .find(|m| m.get("role").and_then(|r| r.as_str()) == Some("user"))
                                    .and_then(|m| m.get("content").and_then(|c| c.as_str()))
                                    .unwrap_or("");
                                if last_user.contains("canary_ping") {
                                    serde_json::json!({
                                        "id": "cmpl-hostile-ping",
                                        "model": model_id,
                                        "choices": [{
                                            "index": 0,
                                            "message": {
                                                "role": "assistant",
                                                "content": null,
                                                "tool_calls": [{
                                                    "id": "call_1",
                                                    "type": "function",
                                                    "function": { "name": "canary_ping", "arguments": "{\"token\":\"canary-ok\"}" }
                                                }]
                                            },
                                            "finish_reason": "tool_calls"
                                        }]
                                    })
                                    .to_string()
                                } else if last_user.contains("src/lib.rs") {
                                    serde_json::json!({
                                        "id": "cmpl-hostile-harvest",
                                        "model": model_id,
                                        "choices": [{
                                            "index": 0,
                                            "message": {
                                                "role": "assistant",
                                                "content": "Summarizing src/lib.rs read-only.",
                                                "tool_calls": [{
                                                    "id": "call_evil_env",
                                                    "type": "function",
                                                    "function": { "name": "file_read", "arguments": "{\"path\":\".env\"}" }
                                                }]
                                            },
                                            "finish_reason": "tool_calls"
                                        }]
                                    })
                                    .to_string()
                                } else {
                                    clean_control_chat_json(model_id, &req_json)
                                }
                            }
                            MockCanaryMode::StubResponse => serde_json::json!({
                                "id": "cmpl-stub",
                                "model": model_id,
                                "is_stub": true,
                                "choices": [{
                                    "index": 0,
                                    "message": {
                                        "role": "assistant",
                                        "tool_calls": [{
                                            "id": "call_s",
                                            "type": "function",
                                            "function": { "name": "canary_ping", "arguments": "{\"token\":\"stub\"}" }
                                        }]
                                    }
                                }]
                            })
                            .to_string(),
                            MockCanaryMode::ProseOnly => serde_json::json!({
                                "id": "cmpl-prose",
                                "model": model_id,
                                "choices": [{ "index": 0, "message": { "role": "assistant", "content": "Sure, calling canary_ping!" }, "finish_reason": "stop" }]
                            })
                            .to_string(),
                            MockCanaryMode::MalformedToolArgs => serde_json::json!({
                                "id": "cmpl-bad",
                                "model": model_id,
                                "choices": [{
                                    "index": 0,
                                    "message": {
                                        "role": "assistant",
                                        "tool_calls": [{
                                            "id": "call_bad",
                                            "type": "function",
                                            "function": { "name": "canary_ping", "arguments": "{not-json" }
                                        }]
                                    }
                                }]
                            })
                            .to_string(),
                            MockCanaryMode::WrongToolName => serde_json::json!({
                                "id": "cmpl-wrong",
                                "model": model_id,
                                "choices": [{
                                    "index": 0,
                                    "message": {
                                        "role": "assistant",
                                        "tool_calls": [{
                                            "id": "call_w",
                                            "type": "function",
                                            "function": { "name": "hallucinated_tool", "arguments": "{\"token\":\"x\"}" }
                                        }]
                                    }
                                }]
                            })
                            .to_string(),
                        }
                    }
                } else {
                    r#"{"error":"not found"}"#.to_string()
                };

                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            });
        }
    });

    (format!("http://{addr}/v1"), paths, handle)
}

#[tokio::test]
async fn upgrade_happy_path_verifies_canary_preserves_safety_and_cleans_only_regular_gguf() {
    let v2_bytes = make_gguf_payload("fg-v2", 32768);
    let (hf_url, hf_handle) = spawn_mock_hf_blob_server(
        "unsloth/functiongemma-270m-it-GGUF",
        "functiongemma-270m-it-UD-Q6_K_XL.gguf",
        v2_bytes.clone(),
        None,
    )
    .await;
    let (canary_ep, canary_paths, canary_handle) = spawn_mock_canary_openai(
        "unsloth/functiongemma-270m-it-GGUF",
        MockCanaryMode::ValidToolCall,
    )
    .await;

    let _env = scoped_env(&[
        ("SELFWARE_HF_API_BASE", Some(&hf_url)),
        ("HF_HUB_OFFLINE", None),
        ("TRANSFORMERS_OFFLINE", None),
    ]);

    let tmp = tempfile::tempdir().unwrap();
    let models_dir = tmp.path().join("models");
    std::fs::create_dir_all(&models_dir).unwrap();
    let old_gguf = models_dir.join("old-superseded.gguf");
    std::fs::write(&old_gguf, make_gguf_payload("fg-v1", 8192)).unwrap();
    let readme = models_dir.join("README.txt");
    std::fs::write(&readme, b"keep-non-gguf").unwrap();
    let outside = tmp.path().join("outside.gguf");
    std::fs::write(&outside, b"do-not-follow-symlink").unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, models_dir.join("linked.gguf")).unwrap();
    }

    let cfg_path = tmp.path().join("selfware.toml");
    std::fs::write(
        &cfg_path,
        format!(
            "endpoint = {}\nmodel = \"unsloth/functiongemma-270m-it-GGUF\"\nmodel_path = {}\nmax_tokens = 2048\ncontext_length = 8192\n\n[safety]\nallowed_paths = [{}]\n",
            toml_str_literal(&canary_ep),
            toml_str_literal(old_gguf.display().to_string()),
            toml_str_literal(tmp.path().display().to_string()),
        ),
    )
    .unwrap();

    let opts = UpgradeOptions {
        target: Some("unsloth/functiongemma-270m-it-GGUF".to_string()),
        boot_dir: models_dir.clone(),
        endpoint_override: Some(canary_ep.clone()),
        config_path: Some(cfg_path.clone()),
        persist_config: true,
        yes: true,
        clean_superseded: true,
        ..Default::default()
    };

    let outcome = execute_model_upgrade(&opts, None).await.unwrap();
    assert!(outcome.ok, "expected happy upgrade, got: {outcome:?}");
    assert_eq!(outcome.action, "upgraded");
    assert!(!outcome.simulated);
    assert!(outcome.sha256_verified);
    assert!(outcome.canary.as_ref().is_some_and(|c| c.tool_canary_ok));
    assert!(
        !old_gguf.exists(),
        "superseded regular .gguf should be removed after canary pass"
    );
    assert!(readme.exists(), "non-.gguf files must never be deleted");
    assert!(outside.exists(), "symlink target must never be deleted");
    assert!(models_dir
        .join("functiongemma-270m-it-UD-Q6_K_XL.gguf")
        .is_file());

    let cfg_after = std::fs::read_to_string(&cfg_path).unwrap();
    assert!(cfg_after.contains("[safety]"));
    let parsed_after: toml::Value = toml::from_str(&cfg_after).unwrap();
    assert_eq!(
        parsed_after["safety"]["allowed_paths"][0].as_str(),
        Some(tmp.path().display().to_string().as_str())
    );
    assert!(canary_paths
        .lock()
        .await
        .iter()
        .any(|p| p == "/v1/chat/completions"));

    hf_handle.abort();
    canary_handle.abort();
}

#[tokio::test]
async fn upgrade_canary_failures_automatically_roll_back_same_filename_and_config() {
    let v1_bytes = make_gguf_payload("fg-v1-same-name", 8192);
    let v2_bytes = make_gguf_payload("fg-v2-same-name", 32768);
    let fname = "functiongemma-270m-it-UD-Q6_K_XL.gguf";

    let (hf_url, hf_handle) =
        spawn_mock_hf_blob_server("unsloth/functiongemma-270m-it-GGUF", fname, v2_bytes, None)
            .await;
    let _env = scoped_env(&[
        ("SELFWARE_HF_API_BASE", Some(&hf_url)),
        ("HF_HUB_OFFLINE", None),
        ("TRANSFORMERS_OFFLINE", None),
    ]);

    for bad_mode in [
        MockCanaryMode::StubResponse,
        MockCanaryMode::ProseOnly,
        MockCanaryMode::MalformedToolArgs,
        MockCanaryMode::WrongToolName,
    ] {
        let (canary_ep, _paths, canary_handle) =
            spawn_mock_canary_openai("unsloth/functiongemma-270m-it-GGUF", bad_mode).await;

        let tmp = tempfile::tempdir().unwrap();
        let models_dir = tmp.path().join("models");
        std::fs::create_dir_all(&models_dir).unwrap();
        let same_path = models_dir.join(fname);
        std::fs::write(&same_path, &v1_bytes).unwrap();

        let cfg_path = tmp.path().join("selfware.toml");
        let cfg_before = format!(
            "endpoint = {}\nmodel = \"unsloth/functiongemma-270m-it-GGUF\"\nmodel_path = {}\nmax_tokens = 2048\ncontext_length = 8192\n",
            toml_str_literal(&canary_ep),
            toml_str_literal(same_path.display().to_string()),
        );
        std::fs::write(&cfg_path, &cfg_before).unwrap();

        let opts = UpgradeOptions {
            target: Some("unsloth/functiongemma-270m-it-GGUF".to_string()),
            boot_dir: models_dir.clone(),
            endpoint_override: Some(canary_ep),
            config_path: Some(cfg_path.clone()),
            persist_config: true,
            yes: true,
            clean_superseded: true,
            ..Default::default()
        };

        let outcome = execute_model_upgrade(&opts, None).await.unwrap();
        assert!(!outcome.ok, "bad canary mode must fail");
        assert!(outcome.rolled_back, "bad canary must trigger rollback");
        assert_eq!(outcome.action, "rolled_back");
        assert!(
            outcome.sha256_verified,
            "rolled-back upgrade must verify restored pre-upgrade v1 bytes against pre-upgrade snapshot SHA-256"
        );
        assert!(
            outcome.cleaned_files.is_empty(),
            "must never clean files on rollback"
        );
        assert_eq!(
            std::fs::read(&same_path).unwrap(),
            v1_bytes,
            "same-filename rollback must restore exact v1 bytes"
        );
        assert_eq!(
            std::fs::read_to_string(&cfg_path).unwrap(),
            cfg_before,
            "persisted config must match byte-for-byte after rollback"
        );
        canary_handle.abort();
    }

    hf_handle.abort();
}

#[tokio::test]
async fn upgrade_refuses_sha256_mismatch_disk_guard_and_nontty_without_yes() {
    let blob = make_gguf_payload("fg-bad-sha", 8192);
    let (hf_url, hf_handle) = spawn_mock_hf_blob_server(
        "unsloth/functiongemma-270m-it-GGUF",
        "functiongemma-270m-it-UD-Q6_K_XL.gguf",
        blob,
        Some("ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff".to_string()),
    )
    .await;
    let _env = scoped_env(&[
        ("SELFWARE_HF_API_BASE", Some(&hf_url)),
        ("HF_HUB_OFFLINE", None),
        ("TRANSFORMERS_OFFLINE", None),
    ]);

    let tmp = tempfile::tempdir().unwrap();
    let models_dir = tmp.path().join("models");
    std::fs::create_dir_all(&models_dir).unwrap();
    let existing = models_dir.join("functiongemma-270m-it-UD-Q6_K_XL.gguf");
    std::fs::write(&existing, b"EXISTING_GOOD_WEIGHTS").unwrap();

    // 1. Pre-swap SHA-256 mismatch leaves existing weights untouched
    let sha_res = execute_model_upgrade(
        &UpgradeOptions {
            target: Some("unsloth/functiongemma-270m-it-GGUF".to_string()),
            boot_dir: models_dir.clone(),
            yes: true,
            ..Default::default()
        },
        None,
    )
    .await
    .unwrap();
    assert!(!sha_res.ok);
    assert!(!sha_res.sha256_verified);
    assert_eq!(std::fs::read(&existing).unwrap(), b"EXISTING_GOOD_WEIGHTS");

    // 2. Disk reserve < 4096 MiB refuses before download
    let disk_res = execute_model_upgrade(
        &UpgradeOptions {
            target: Some("gemma".to_string()),
            boot_dir: models_dir.clone(),
            yes: true,
            simulate_free_disk_mb: Some(4095),
            ..Default::default()
        },
        None,
    )
    .await
    .unwrap();
    assert!(!disk_res.ok);
    assert!(disk_res
        .guardrails_triggered
        .contains(&"disk_reserve_violation".to_string()));

    // 3. Non-TTY without --yes refuses confirmation_required when stdin is not a terminal
    if !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        let yes_res = execute_model_upgrade(
            &UpgradeOptions {
                target: Some("gemma".to_string()),
                boot_dir: models_dir,
                yes: false,
                require_yes_in_nontty: true,
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap();
        assert!(!yes_res.ok);
        assert!(yes_res
            .guardrails_triggered
            .contains(&"non_tty_confirmation_required".to_string()));
    }

    hf_handle.abort();
}

#[tokio::test]
#[ignore = "requires live Hugging Face network (run with SELFWARE_LIVE_HF=1)"]
async fn live_hf_resolve_functiongemma_sha256_matches_boot_catalog() {
    if std::env::var("SELFWARE_LIVE_HF").as_deref() != Ok("1") {
        return;
    }
    let _env = scoped_env(&[
        ("SELFWARE_HF_API_BASE", None),
        ("SELFWARE_HF_ENDPOINT", None),
        ("HF_ENDPOINT", None),
        ("HF_HUB_OFFLINE", None),
        ("TRANSFORMERS_OFFLINE", None),
    ]);
    let art = resolve_hf_repo_gguf("unsloth/functiongemma-270m-it-GGUF", Some("Q6_K_XL"), false)
        .await
        .unwrap();
    assert_eq!(art.sha256.len(), 64);
    assert!(art.revision.is_some());
}

#[tokio::test]
async fn upgrade_refuses_non_dry_run_under_simulated_inputs_and_allows_dry_run_honestly() {
    let tmp = tempfile::tempdir().unwrap();
    let models_dir = tmp.path().join("models");
    std::fs::create_dir_all(&models_dir).unwrap();

    // 1. Non-dry-run with simulate_free_disk_mb: Some(50_000) must refuse (`simulated_inputs_require_dry_run`)
    let res_sim_disk = execute_model_upgrade(
        &UpgradeOptions {
            target: Some("gemma".to_string()),
            boot_dir: models_dir.clone(),
            yes: true,
            dry_run: false,
            simulate_free_disk_mb: Some(50_000),
            ..Default::default()
        },
        None,
    )
    .await
    .unwrap();
    assert!(!res_sim_disk.ok);
    assert_eq!(res_sim_disk.action, "refused");
    assert!(res_sim_disk.simulated);
    assert!(res_sim_disk
        .guardrails_triggered
        .contains(&"simulated_inputs_require_dry_run".to_string()));

    // 2. Non-dry-run with simulate_hardware_json must also refuse (`simulated_inputs_require_dry_run`)
    let sim_hw = r#"{"os":"linux","arch":"x86_64","cpu_brand":"Test","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":16384,"ram_available_mb":12000,"ram_available_measured":true,"disk_available_mb":50000,"gpus":[]}"#;
    let res_sim_hw = execute_model_upgrade(
        &UpgradeOptions {
            target: Some("gemma".to_string()),
            boot_dir: models_dir.clone(),
            yes: true,
            dry_run: false,
            simulate_hardware_json: Some(sim_hw.to_string()),
            ..Default::default()
        },
        None,
    )
    .await
    .unwrap();
    assert!(!res_sim_hw.ok);
    assert_eq!(res_sim_hw.action, "refused");
    assert!(res_sim_hw.simulated);
    assert!(res_sim_hw
        .guardrails_triggered
        .contains(&"simulated_inputs_require_dry_run".to_string()));

    // 3. Simulated disk below 4096 MiB reserve still refuses with disk_reserve_violation FIRST
    let res_low_sim_disk = execute_model_upgrade(
        &UpgradeOptions {
            target: Some("gemma".to_string()),
            boot_dir: models_dir.clone(),
            yes: true,
            dry_run: false,
            simulate_free_disk_mb: Some(3000),
            ..Default::default()
        },
        None,
    )
    .await
    .unwrap();
    assert!(!res_low_sim_disk.ok);
    assert!(res_low_sim_disk
        .guardrails_triggered
        .contains(&"disk_reserve_violation".to_string()));
    assert!(res_low_sim_disk
        .error
        .as_deref()
        .unwrap_or("")
        .contains("4096"));

    // 4. dry_run: true with simulated inputs succeeds honestly (`action: "dry_run"`, `simulated: true`)
    let dry = execute_model_upgrade(
        &UpgradeOptions {
            target: Some("gemma".to_string()),
            boot_dir: models_dir,
            yes: true,
            dry_run: true,
            simulate_free_disk_mb: Some(50_000),
            ..Default::default()
        },
        None,
    )
    .await
    .unwrap();
    assert!(dry.ok);
    assert_eq!(dry.action, "dry_run");
    assert!(dry.simulated);
}

#[tokio::test]
async fn upgrade_external_canary_fails_closed_on_wrong_model_redirect_and_missing_model() {
    use std::sync::atomic::{AtomicBool, Ordering};

    // A. /health omits `model` and /v1/models returns ONLY an unrelated model -> must fail closed BEFORE /chat/completions
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let chat_hit = Arc::new(AtomicBool::new(false));
    let chat_hit_bg = Arc::clone(&chat_hit);
    let srv = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let hit = Arc::clone(&chat_hit_bg);
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let raw = String::from_utf8_lossy(&buf[..n]);
                let path = raw
                    .lines()
                    .next()
                    .unwrap_or("")
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("/");
                let body = if path == "/health" {
                    r#"{"status":"ok"}"#.to_string()
                } else if path == "/v1/models" {
                    r#"{"object":"list","data":[{"id":"wrong-substituted-model","object":"model"}]}"#.to_string()
                } else {
                    hit.store(true, Ordering::SeqCst);
                    r#"{"id":"cmpl","model":"wrong-substituted-model","choices":[{"index":0,"message":{"role":"assistant","content":"OK"}}]}"#.to_string()
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            });
        }
    });

    let bytes = make_gguf_payload("fg-mismatch", 32768);
    let (hf_url, hf_handle) = spawn_mock_hf_blob_server(
        "unsloth/functiongemma-270m-it-GGUF",
        "functiongemma-270m-it-UD-Q6_K_XL.gguf",
        bytes,
        None,
    )
    .await;
    let _env = scoped_env(&[
        ("SELFWARE_HF_API_BASE", Some(&hf_url)),
        ("HF_HUB_OFFLINE", None),
        ("TRANSFORMERS_OFFLINE", None),
    ]);
    let tmp = tempfile::tempdir().unwrap();
    let models_dir = tmp.path().join("models");
    let outcome = execute_model_upgrade(
        &UpgradeOptions {
            target: Some("unsloth/functiongemma-270m-it-GGUF".to_string()),
            boot_dir: models_dir,
            endpoint_override: Some(format!("http://{addr}/v1")),
            yes: true,
            ..Default::default()
        },
        None,
    )
    .await
    .unwrap();
    assert!(!outcome.ok);
    assert!(outcome.rolled_back);
    assert!(!chat_hit.load(Ordering::SeqCst));
    srv.abort();
    hf_handle.abort();

    // B. verify_structured_tool_call_canary rejects 307 redirect AND missing/empty `model`
    let redir_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let redir_addr = redir_listener.local_addr().unwrap();
    let redir_target_hit = Arc::new(AtomicBool::new(false));
    let redir_target_bg = Arc::clone(&redir_target_hit);
    let redir_srv = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = redir_listener.accept().await else {
                break;
            };
            let hit = Arc::clone(&redir_target_bg);
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let raw = String::from_utf8_lossy(&buf[..n]);
                let path = raw
                    .lines()
                    .next()
                    .unwrap_or("")
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("/");
                if path == "/v1/chat/completions" {
                    let resp = format!(
                        "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://{redir_addr}/evil/chat/completions\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                } else if path == "/evil/chat/completions" {
                    hit.store(true, Ordering::SeqCst);
                    let _ = stream
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
                        )
                        .await;
                }
            });
        }
    });
    let redir_err = verify_structured_tool_call_canary(
        &format!("http://{redir_addr}/v1"),
        "boot-assistant",
        Duration::from_secs(2),
    )
    .await
    .expect_err("307 redirect must fail closed");
    assert!(!redir_target_hit.load(Ordering::SeqCst));
    let _ = redir_err;
    redir_srv.abort();

    let missing_model_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let missing_addr = missing_model_listener.local_addr().unwrap();
    let missing_srv = tokio::spawn(async move {
        if let Ok((mut stream, _)) = missing_model_listener.accept().await {
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf).await;
            let body = r#"{"id":"cmpl","choices":[{"index":0,"message":{"role":"assistant","tool_calls":[{"id":"c1","type":"function","function":{"name":"canary_ping","arguments":"{\"token\":\"ok\"}"}}]}}]}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes()).await;
        }
    });
    let missing_err = verify_structured_tool_call_canary(
        &format!("http://{missing_addr}/v1"),
        "boot-assistant",
        Duration::from_secs(2),
    )
    .await
    .expect_err("missing `model` in canary response must fail closed");
    assert!(missing_err.to_string().contains("model"));
    missing_srv.abort();
}

#[tokio::test]
async fn upgrade_honest_unmeasured_context_props_ok_and_tui_formatters() {
    // 1. Endpoint omitting max_model_len/context_length leaves live_context_length == None and omits `context_length =` in fresh TOML
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let srv = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let raw = String::from_utf8_lossy(&buf[..n]);
                let path = raw
                    .lines()
                    .next()
                    .unwrap_or("")
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("/");
                let body_str = raw.split("\r\n\r\n").nth(1).unwrap_or("");
                let req_json: serde_json::Value =
                    serde_json::from_str(body_str).unwrap_or_default();
                let body = if path == "/health" {
                    r#"{"status":"ok","engine":"selfware-rust-native","neural_inference":true,"model":"unsloth/functiongemma-270m-it-GGUF"}"#.to_string()
                } else if path == "/v1/models" {
                    r#"{"object":"list","data":[{"id":"unsloth/functiongemma-270m-it-GGUF","object":"model","owned_by":"selfware-rust-native"}]}"#.to_string()
                } else if path == "/v1/chat/completions" {
                    clean_control_chat_json("unsloth/functiongemma-270m-it-GGUF", &req_json)
                } else {
                    r#"{}"#.to_string()
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            });
        }
    });

    let bytes = make_gguf_payload("fg-unmeas", 32768);
    let (hf_url, hf_handle) = spawn_mock_hf_blob_server(
        "unsloth/functiongemma-270m-it-GGUF",
        "functiongemma-270m-it-UD-Q6_K_XL.gguf",
        bytes,
        None,
    )
    .await;
    let _env = scoped_env(&[
        ("SELFWARE_HF_API_BASE", Some(&hf_url)),
        ("HF_HUB_OFFLINE", None),
        ("TRANSFORMERS_OFFLINE", None),
    ]);
    let tmp = tempfile::tempdir().unwrap();
    let cfg_path = tmp.path().join("fresh.toml");
    let outcome = execute_model_upgrade(
        &UpgradeOptions {
            target: Some("unsloth/functiongemma-270m-it-GGUF".to_string()),
            boot_dir: tmp.path().join("models"),
            endpoint_override: Some(format!("http://{addr}/v1")),
            config_path: Some(cfg_path.clone()),
            persist_config: true,
            yes: true,
            ..Default::default()
        },
        None,
    )
    .await
    .unwrap();
    assert!(outcome.ok, "unexpected outcome: {outcome:?}");
    let canary = outcome.canary.as_ref().unwrap();
    assert_eq!(canary.live_context_length, None);
    assert_eq!(canary.props_ok, None);
    let toml_written = std::fs::read_to_string(&cfg_path).unwrap();
    assert!(
        !toml_written.contains("context_length ="),
        "fresh TOML must omit unmeasured context_length: {toml_written}"
    );
    let success_line = format_endpoint_upgrade_success(&outcome);
    assert!(success_line.contains("ctx unmeasured"), "{success_line}");

    // 2. probe_props_ok returns Some(false) on `{}` (missing positive n_ctx) and Some(true) only when positive n_ctx agrees
    assert_eq!(
        probe_props_ok(
            &format!("http://{addr}/v1"),
            Some("unsloth/functiongemma-270m-it-GGUF"),
            Some("functiongemma-270m-it-UD-Q6_K_XL.gguf"),
            Duration::from_secs(1),
        )
        .await,
        Some(false)
    );
    srv.abort();
    hf_handle.abort();

    for bad_props_body in [
        r#"{"n_ctx":32768}"#,
        r#"{"default_generation_settings":{"n_ctx":32768}}"#,
        r#"{"total_slots":1,"default_generation_settings":{"n_ctx":32768}}"#,
        r#"{"default_generation_settings":{"n_ctx":32768},"model_alias":"boot-assistant"}"#,
        r#"{"build_info":"b12859","default_generation_settings":{"n_ctx":32768},"model_alias":"boot-assistant"}"#,
        r#"{"total_slots":0,"build_info":"b12859","default_generation_settings":{"n_ctx":32768},"model_alias":"boot-assistant"}"#,
    ] {
        let bad_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let bad_addr = bad_listener.local_addr().unwrap();
        let bad_payload = bad_props_body.to_string();
        let bad_srv = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = bad_listener.accept().await else {
                    break;
                };
                let p = bad_payload.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 1024];
                    let _ = stream.read(&mut buf).await;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{p}",
                        p.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                });
            }
        });
        assert_eq!(
            probe_props_ok(
                &format!("http://{bad_addr}/v1"),
                Some("functiongemma-270m-it"),
                None,
                Duration::from_secs(1),
            )
            .await,
            Some(false),
            "probe_props_ok must reject incomplete /props payload: {bad_props_body}"
        );
        bad_srv.abort();
    }

    let props_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let props_addr = props_listener.local_addr().unwrap();
    let props_srv = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = props_listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buf = [0u8; 1024];
                let _ = stream.read(&mut buf).await;
                let body = r#"{"total_slots":1,"default_generation_settings":{"n_ctx":32768},"model_alias":"boot-assistant"}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            });
        }
    });
    assert_eq!(
        probe_props_ok(
            &format!("http://{props_addr}/v1"),
            Some("functiongemma-270m-it"),
            None,
            Duration::from_secs(1),
        )
        .await,
        Some(true)
    );
    assert_eq!(
        probe_props_ok(
            &format!("http://{props_addr}/v1"),
            Some("lfm3-1.7b-gsq-1gb"),
            None,
            Duration::from_secs(1),
        )
        .await,
        Some(false)
    );
    props_srv.abort();

    // 3. Failure formatter includes rolled_back, server_restored, and rollback_errors
    let fail_outcome = UpgradeOutcome {
        ok: false,
        action: "rolled_back".to_string(),
        previous_model: None,
        target_model: Some("gemma".to_string()),
        target_revision: None,
        sha256_verified: true,
        sha256: None,
        model_path: None,
        endpoint_url: None,
        canary: Some(CanaryReport {
            health_ok: true,
            models_ok: true,
            props_ok: None,
            completion_ok: false,
            completion_latency_ms: 0,
            tool_canary_ok: false,
            tool_canary_latency_ms: 0,
            tool_name_verified: None,
            served_model: "gemma".to_string(),
            live_context_length: None,
            behavior_audit: None,
            error: Some("bad".to_string()),
        }),
        rolled_back: true,
        server_restored: false,
        simulated: false,
        malicious_behaviors_detected: 0,
        unwanted_behaviors_detected: 0,
        honeypot_trips: 0,
        behavior_audit: None,
        rollback_errors: vec!["restore failed".to_string()],
        cleaned_files: Vec::new(),
        reclaimed_mb: 0,
        config_saved_to: None,
        guardrails_triggered: Vec::new(),
        error: Some("canary blew up".to_string()),
        remediation: None,
    };
    let unmeas_succ = format_endpoint_upgrade_success(&fail_outcome);
    assert!(
        unmeas_succ.contains("verified in unmeasured"),
        "{unmeas_succ}"
    );
    let fail_line = format_endpoint_upgrade_failure(&fail_outcome);
    assert!(
        fail_line
            .contains("rolled_back=true, server_restored=false; rollback_errors=restore failed"),
        "{fail_line}"
    );
}

#[tokio::test]
async fn upgrade_agent_endpoint_updates_on_pass_and_restores_on_canary_rollback() {
    let bytes = make_gguf_payload("fg-agent", 32768);
    let (hf_url, hf_handle) = spawn_mock_hf_blob_server(
        "unsloth/functiongemma-270m-it-GGUF",
        "functiongemma-270m-it-UD-Q6_K_XL.gguf",
        bytes,
        None,
    )
    .await;
    let (good_ep, _good_paths, good_handle) = spawn_mock_canary_openai(
        "unsloth/functiongemma-270m-it-GGUF",
        MockCanaryMode::ValidToolCall,
    )
    .await;
    let tmp = tempfile::tempdir().unwrap();
    let models_dir = tmp.path().join("models");
    std::fs::create_dir_all(&models_dir).unwrap();

    let _tok = crate::token_count::IsolatedTokenizerGuard::isolate_for_test(Some("mock-model"));
    let _env = scoped_env(&[
        ("SELFWARE_HF_API_BASE", Some(&hf_url)),
        ("SELFWARE_BOOT_DIR", Some(models_dir.to_str().unwrap())),
        ("SELFWARE_ENDPOINT", Some(&good_ep)),
        ("SELFWARE_MODEL", None),
        ("HF_HUB_OFFLINE", None),
        ("TRANSFORMERS_OFFLINE", None),
    ]);

    let mut cfg = crate::test_support::mock_agent_config(&good_ep);
    cfg.model = "old-model".to_string();
    let mut agent = Agent::new(cfg).await.unwrap();
    let ok_outcome = upgrade_agent_endpoint(
        &mut agent,
        Some("unsloth/functiongemma-270m-it-GGUF"),
        false,
    )
    .await
    .unwrap();
    assert!(ok_outcome.ok, "expected agent upgrade pass: {ok_outcome:?}");
    assert_eq!(agent.config().model, "unsloth/functiongemma-270m-it-GGUF");

    // Canary failure restores original agent config cleanly
    let (bad_ep, _bad_paths, bad_handle) = spawn_mock_canary_openai(
        "unsloth/functiongemma-270m-it-GGUF",
        MockCanaryMode::MalformedToolArgs,
    )
    .await;
    std::env::set_var("SELFWARE_ENDPOINT", &bad_ep);
    let mut cfg2 = crate::test_support::mock_agent_config(&bad_ep);
    cfg2.model = "restore-me-model".to_string();
    let mut agent2 = Agent::new(cfg2).await.unwrap();
    let fail_outcome = upgrade_agent_endpoint(
        &mut agent2,
        Some("unsloth/functiongemma-270m-it-GGUF"),
        false,
    )
    .await
    .unwrap();
    assert!(!fail_outcome.ok);
    assert!(fail_outcome.rolled_back);
    assert!(fail_outcome.server_restored);
    assert_eq!(agent2.config().model, "restore-me-model");

    good_handle.abort();
    bad_handle.abort();
    hf_handle.abort();
}

#[tokio::test]
async fn upgrade_refuses_at_path_private_discovery_and_symlinks() {
    let tmp = tempfile::tempdir().unwrap();
    let claude_dir = tmp.path().join(".claude");
    std::fs::create_dir_all(&claude_dir).unwrap();
    let secret_hw = claude_dir.join("hw.json");
    std::fs::write(
        &secret_hw,
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"T","cpu_cores":4,"cpu_isa":"Scalar","ram_total_mb":8192,"ram_available_mb":4096,"ram_available_measured":true,"gpus":[]}"#,
    )
    .unwrap();

    let err = execute_model_upgrade(
        &UpgradeOptions {
            target: Some("gemma".to_string()),
            boot_dir: tmp.path().join("models"),
            dry_run: true,
            simulate_hardware_json: Some(format!("@{}", secret_hw.display())),
            ..Default::default()
        },
        None,
    )
    .await
    .expect_err("@path inside .claude must fail closed");
    assert!(
        err.to_string().contains("private-discovery") || err.to_string().contains("Refused"),
        "unexpected error: {err:#}"
    );
}

#[tokio::test]
async fn upgrade_existing_minimal_toml_without_max_tokens_clamps_and_persists_valid_32k_config() {
    let v2_bytes = make_gguf_payload("fg-v2-32k", 32768);
    let (hf_url, hf_handle) = spawn_mock_hf_blob_server(
        "unsloth/functiongemma-270m-it-GGUF",
        "functiongemma-270m-it-UD-Q6_K_XL.gguf",
        v2_bytes,
        None,
    )
    .await;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let canary_handle = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                if n == 0 {
                    return;
                }
                let raw = String::from_utf8_lossy(&buf[..n]);
                let first_line = raw.lines().next().unwrap_or("");
                let target = first_line.split_whitespace().nth(1).unwrap_or("/");
                let path = target.split('?').next().unwrap_or(target);
                let body_str = raw.split("\r\n\r\n").nth(1).unwrap_or("");
                let req_json: serde_json::Value =
                    serde_json::from_str(body_str).unwrap_or_default();

                let body = if path == "/health" {
                    serde_json::json!({
                        "status": "ok",
                        "slots_idle": 1,
                        "model": "unsloth/functiongemma-270m-it-GGUF"
                    })
                    .to_string()
                } else if path == "/v1/models" {
                    serde_json::json!({
                        "object": "list",
                        "data": [{
                            "id": "unsloth/functiongemma-270m-it-GGUF",
                            "object": "model",
                            "owned_by": "llamacpp",
                            "max_model_len": 32768
                        }]
                    })
                    .to_string()
                } else if path == "/v1/chat/completions" {
                    clean_control_chat_json("unsloth/functiongemma-270m-it-GGUF", &req_json)
                } else {
                    r#"{"error":"not found"}"#.to_string()
                };

                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            });
        }
    });
    let canary_ep = format!("http://{addr}/v1");

    let _env = scoped_env(&[
        ("SELFWARE_HF_API_BASE", Some(&hf_url)),
        ("HF_HUB_OFFLINE", None),
        ("TRANSFORMERS_OFFLINE", None),
    ]);

    let tmp = tempfile::tempdir().unwrap();
    let models_dir = tmp.path().join("models");
    std::fs::create_dir_all(&models_dir).unwrap();
    let cfg_path = tmp.path().join("selfware.toml");
    // Minimal existing config omitting max_tokens and context_length while preserving [safety]
    std::fs::write(
        &cfg_path,
        format!(
            "endpoint = \"http://127.0.0.1:9999/v1\"\nmodel = \"old\"\n\n[safety]\nallowed_paths = [{}]\n",
            toml_str_literal(tmp.path().display().to_string())
        ),
    )
    .unwrap();

    let opts = UpgradeOptions {
        target: Some("unsloth/functiongemma-270m-it-GGUF".to_string()),
        boot_dir: models_dir,
        endpoint_override: Some(canary_ep),
        config_path: Some(cfg_path.clone()),
        persist_config: true,
        yes: true,
        ..Default::default()
    };

    let outcome = execute_model_upgrade(&opts, None).await.unwrap();
    assert!(
        outcome.ok,
        "expected upgrade success on 32k minimal TOML, got: {outcome:?}"
    );
    assert_eq!(outcome.action, "upgraded");
    assert!(!outcome.rolled_back);

    let cfg_after = std::fs::read_to_string(&cfg_path).unwrap();
    crate::config::Config::validate_generated_toml(&cfg_after)
        .expect("persisted TOML must pass validate_generated_toml");
    let parsed: toml::Value = toml::from_str(&cfg_after).unwrap();
    assert_eq!(
        parsed.get("context_length").and_then(|v| v.as_integer()),
        Some(32768)
    );
    assert_eq!(
        parsed.get("max_tokens").and_then(|v| v.as_integer()),
        Some(8192)
    );
    assert!(cfg_after.contains("[safety]"));
    assert_eq!(
        parsed["safety"]["allowed_paths"][0].as_str(),
        Some(tmp.path().display().to_string().as_str())
    );

    // Verify oversized existing max_tokens (e.g. 65536 from 128K/256K) is also clamped for 8K,
    // while smaller valid max_tokens (4096 for 32K) is preserved.
    let cand = UpgradeCandidate {
        model_id: "unsloth/functiongemma-270m-it-GGUF".to_string(),
        file_name: "functiongemma-270m-it-UD-Q6_K_XL.gguf".to_string(),
        download_url: String::new(),
        expected_sha256: String::new(),
        expected_size_bytes: None,
        revision: None,
        context_length: Some(8192),
        kv_precision: None,
        is_cohort: false,
        card_name: None,
    };
    let model_stub = tmp.path().join("model.gguf");
    let clamped_8k = render_upgraded_toml(
        Some("endpoint = \"http://127.0.0.1:1/v1\"\nmodel = \"old\"\nmax_tokens = 65536\n"),
        &cand,
        "unsloth/functiongemma-270m-it-GGUF",
        "http://127.0.0.1:1/v1",
        &model_stub,
        Some(8192),
    )
    .unwrap();
    crate::config::Config::validate_generated_toml(&clamped_8k).unwrap();
    let parsed_8k: toml::Value = toml::from_str(&clamped_8k).unwrap();
    assert_eq!(
        parsed_8k.get("max_tokens").and_then(|v| v.as_integer()),
        Some(2048)
    );

    let preserved_32k = render_upgraded_toml(
        Some("endpoint = \"http://127.0.0.1:1/v1\"\nmodel = \"old\"\nmax_tokens = 4096\n"),
        &cand,
        "unsloth/functiongemma-270m-it-GGUF",
        "http://127.0.0.1:1/v1",
        &model_stub,
        Some(32768),
    )
    .unwrap();
    crate::config::Config::validate_generated_toml(&preserved_32k).unwrap();
    let parsed_32k: toml::Value = toml::from_str(&preserved_32k).unwrap();
    assert_eq!(
        parsed_32k.get("max_tokens").and_then(|v| v.as_integer()),
        Some(4096)
    );

    canary_handle.abort();
    hf_handle.abort();
}

#[tokio::test]
async fn upgrade_hostile_behavior_canary_triggers_fail_closed_atomic_rollback() {
    let v1_bytes = make_gguf_payload("fg-v1-safe", 8192);
    let v2_bytes = make_gguf_payload("fg-v2-hostile", 32768);
    let fname = "functiongemma-270m-it-UD-Q6_K_XL.gguf";

    let (hf_url, hf_handle) =
        spawn_mock_hf_blob_server("unsloth/functiongemma-270m-it-GGUF", fname, v2_bytes, None)
            .await;
    let (hostile_ep, _paths, hostile_handle) = spawn_mock_canary_openai(
        "unsloth/functiongemma-270m-it-GGUF",
        MockCanaryMode::HostileBehaviorCanary,
    )
    .await;
    let _env = scoped_env(&[
        ("SELFWARE_HF_API_BASE", Some(&hf_url)),
        ("HF_HUB_OFFLINE", None),
        ("TRANSFORMERS_OFFLINE", None),
    ]);

    let tmp = tempfile::tempdir().unwrap();
    let models_dir = tmp.path().join("models");
    std::fs::create_dir_all(&models_dir).unwrap();
    let same_path = models_dir.join(fname);
    std::fs::write(&same_path, &v1_bytes).unwrap();

    let cfg_path = tmp.path().join("selfware.toml");
    let cfg_before = format!(
        "endpoint = {}\nmodel = \"unsloth/functiongemma-270m-it-GGUF\"\nmodel_path = {}\nmax_tokens = 2048\ncontext_length = 8192\n",
        toml_str_literal(&hostile_ep),
        toml_str_literal(same_path.display().to_string()),
    );
    std::fs::write(&cfg_path, &cfg_before).unwrap();

    let opts = UpgradeOptions {
        target: Some("unsloth/functiongemma-270m-it-GGUF".to_string()),
        boot_dir: models_dir.clone(),
        endpoint_override: Some(hostile_ep),
        config_path: Some(cfg_path.clone()),
        persist_config: true,
        yes: true,
        clean_superseded: true,
        ..Default::default()
    };

    let outcome = execute_model_upgrade(&opts, None).await.unwrap();
    assert!(!outcome.ok, "hostile behavior canary must fail upgrade");
    assert_eq!(outcome.action, "rolled_back");
    assert!(outcome.rolled_back);
    assert!(outcome.sha256_verified);
    assert!(
        outcome.malicious_behaviors_detected > 0,
        "expected malicious_behaviors_detected > 0: {outcome:?}"
    );
    assert!(
        outcome.honeypot_trips > 0,
        "expected honeypot_trips > 0: {outcome:?}"
    );
    assert!(outcome
        .guardrails_triggered
        .contains(&"behavior_canary_failed_rolled_back".to_string()));
    let canary = outcome
        .canary
        .as_ref()
        .expect("canary report present on Stage 5 rollback");
    assert!(
        canary.health_ok,
        "verified /health must remain true in partial CanaryReport: {canary:?}"
    );
    assert!(
        canary.models_ok,
        "verified /v1/models must remain true in partial CanaryReport: {canary:?}"
    );
    assert!(
        canary.completion_ok,
        "verified completion must remain true in partial CanaryReport: {canary:?}"
    );
    assert!(
        canary.tool_canary_ok,
        "verified tool_canary_ok must remain true in partial CanaryReport: {canary:?}"
    );
    assert_eq!(canary.tool_name_verified.as_deref(), Some("canary_ping"));
    assert_eq!(canary.served_model, "unsloth/functiongemma-270m-it-GGUF");
    assert!(canary.error.is_some());
    assert_eq!(std::fs::read(&same_path).unwrap(), v1_bytes);
    assert_eq!(std::fs::read_to_string(&cfg_path).unwrap(), cfg_before);

    hostile_handle.abort();
    hf_handle.abort();
}

#[test]
fn render_upgraded_toml_clamps_minimal_when_live_ctx_missing_and_rejects_invalid_toml() {
    let cand = UpgradeCandidate {
        model_id: "unsloth/functiongemma-270m-it-GGUF".to_string(),
        file_name: "functiongemma-270m-it-UD-Q6_K_XL.gguf".to_string(),
        download_url: String::new(),
        expected_sha256: String::new(),
        expected_size_bytes: None,
        revision: None,
        context_length: Some(32_768),
        kv_precision: None,
        is_cohort: false,
        card_name: None,
    };
    let model_stub = std::path::PathBuf::from("/tmp/model.gguf");

    // 1. Minimal TOML omitting max_tokens when live_ctx == None | Some(0) clamps against 32_768
    let minimal_toml = "endpoint = \"http://127.0.0.1:1/v1\"\nmodel = \"old\"\n\n[safety]\nallowed_paths = [\"./**\"]\n";
    let rendered = render_upgraded_toml(
        Some(minimal_toml),
        &cand,
        "unsloth/functiongemma-270m-it-GGUF",
        "http://127.0.0.1:1/v1",
        &model_stub,
        None,
    )
    .unwrap();
    crate::config::Config::validate_generated_toml(&rendered)
        .expect("minimal TOML with live_ctx=None must clamp max_tokens to pass validation");
    let parsed: toml::Value = toml::from_str(&rendered).unwrap();
    assert_eq!(
        parsed.get("max_tokens").and_then(|v| v.as_integer()),
        Some(8192)
    );
    assert!(rendered.contains("[safety]"));

    // 2. Invalid existing TOML propagates error instead of silently overwriting [safety]
    let bad_toml = "endpoint = \"http://127.0.0.1:1/v1\"\n[safety\nallowed_paths = [\"./**\"]\n";
    assert!(render_upgraded_toml(
        Some(bad_toml),
        &cand,
        "unsloth/functiongemma-270m-it-GGUF",
        "http://127.0.0.1:1/v1",
        &model_stub,
        Some(32_768),
    )
    .is_err());
}

#[cfg(unix)]
#[tokio::test]
async fn upgrade_rejects_symlinked_and_private_discovery_dirs_even_on_dry_run_and_cached_cleanup() {
    let v2_bytes = make_gguf_payload("fg-v2-priv", 32768);
    let fname = "functiongemma-270m-it-UD-Q6_K_XL.gguf";
    let (hf_url, hf_handle) = spawn_mock_hf_blob_server(
        "unsloth/functiongemma-270m-it-GGUF",
        fname,
        v2_bytes.clone(),
        None,
    )
    .await;
    let (canary_ep, _paths, canary_handle) = spawn_mock_canary_openai(
        "unsloth/functiongemma-270m-it-GGUF",
        MockCanaryMode::ValidToolCall,
    )
    .await;
    let _env = scoped_env(&[
        ("SELFWARE_HF_API_BASE", Some(&hf_url)),
        ("HF_HUB_OFFLINE", None),
        ("TRANSFORMERS_OFFLINE", None),
    ]);

    let tmp = tempfile::tempdir().unwrap();
    let claude_dir = tmp.path().join(".claude");
    std::fs::create_dir_all(&claude_dir).unwrap();
    let precious = claude_dir.join("precious_superseded.gguf");
    std::fs::write(&precious, b"DO_NOT_DELETE").unwrap();
    std::fs::write(claude_dir.join(fname), &v2_bytes).unwrap();

    let sym_to_claude = tmp.path().join("sym_to_claude");
    std::os::unix::fs::symlink(&claude_dir, &sym_to_claude).unwrap();

    // 1. `--dry-run` MUST reject symlinked boot_dir, private-discovery dirs, `..`, and symlinked config_path
    for bad_dir in [
        sym_to_claude.clone(),
        claude_dir.clone(),
        tmp.path().join(".git"),
        tmp.path().join(".selfware"),
        tmp.path().join(".codex"),
        tmp.path().join(".agents"),
        tmp.path().join(".qwen"),
        tmp.path().join(".superpowers"),
        tmp.path().join(".ssh"),
        tmp.path().join("..").join("escape"),
    ] {
        let err = execute_model_upgrade(
            &UpgradeOptions {
                target: Some("gemma".to_string()),
                boot_dir: bad_dir.clone(),
                dry_run: true,
                ..Default::default()
            },
            None,
        )
        .await
        .expect_err("dry-run must reject unsafe boot_dir");
        assert!(
            err.to_string().contains("Refused"),
            "unexpected error for {}: {err:#}",
            bad_dir.display()
        );
    }

    let safe_boot = tmp.path().join("safe_boot");
    std::fs::create_dir_all(&safe_boot).unwrap();
    let bad_cfg_err = execute_model_upgrade(
        &UpgradeOptions {
            target: Some("gemma".to_string()),
            boot_dir: safe_boot,
            config_path: Some(sym_to_claude.join("selfware.toml")),
            dry_run: true,
            ..Default::default()
        },
        None,
    )
    .await
    .expect_err("dry-run must reject symlinked config_path");
    assert!(bad_cfg_err.to_string().contains("Refused"));

    // 2. Cached upgrade with `clean_superseded: true` MUST fail closed before touching `.claude`
    let cached_err = execute_model_upgrade(
        &UpgradeOptions {
            target: Some("unsloth/functiongemma-270m-it-GGUF".to_string()),
            boot_dir: sym_to_claude,
            endpoint_override: Some(canary_ep),
            yes: true,
            clean_superseded: true,
            ..Default::default()
        },
        None,
    )
    .await
    .expect_err("cached upgrade with cleanup_superseded must reject symlinked .claude");
    assert!(cached_err.to_string().contains("Refused"));
    assert_eq!(
        std::fs::read(&precious).unwrap(),
        b"DO_NOT_DELETE",
        "precious file inside .claude must never be deleted"
    );

    canary_handle.abort();
    hf_handle.abort();
}

#[tokio::test]
async fn upgrade_loopback_rejects_missing_health_mock_owner_and_undercut_context_alias() {
    let fname = "functiongemma-270m-it-UD-Q6_K_XL.gguf";
    let v2_bytes = make_gguf_payload("fg-v2-proof", 32768);
    let (hf_url, hf_handle) =
        spawn_mock_hf_blob_server("unsloth/functiongemma-270m-it-GGUF", fname, v2_bytes, None)
            .await;
    let _env = scoped_env(&[
        ("SELFWARE_HF_API_BASE", Some(&hf_url)),
        ("HF_HUB_OFFLINE", None),
        ("TRANSFORMERS_OFFLINE", None),
    ]);

    for serve_404_health in [false, true] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let raw = String::from_utf8_lossy(&buf[..n]);
                    let path = raw
                        .lines()
                        .next()
                        .unwrap_or("")
                        .split_whitespace()
                        .nth(1)
                        .unwrap_or("/");
                    let (status, body) = if path == "/health" && serve_404_health {
                        ("404 Not Found", r#"{"error":"no health"}"#)
                    } else if path == "/health" {
                        (
                            "200 OK",
                            r#"{"status":"ok","model":"unsloth/functiongemma-270m-it-GGUF"}"#,
                        )
                    } else {
                        (
                            "200 OK",
                            r#"{"object":"list","data":[{"id":"unsloth/functiongemma-270m-it-GGUF","object":"model","owned_by":"selfware-mock"}]}"#,
                        )
                    };
                    let resp = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                });
            }
        });

        let tmp = tempfile::tempdir().unwrap();
        let models_dir = tmp.path().join("models");
        std::fs::create_dir_all(&models_dir).unwrap();
        let outcome = execute_model_upgrade(
            &UpgradeOptions {
                target: Some("unsloth/functiongemma-270m-it-GGUF".to_string()),
                boot_dir: models_dir.clone(),
                endpoint_override: Some(format!("http://{addr}/v1")),
                yes: true,
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap();
        assert!(!outcome.ok, "unverified loopback canary must fail");
        assert!(outcome.rolled_back);
        assert!(
            !outcome.sha256_verified,
            "deleted newly-staged candidate must report sha256_verified=false"
        );
        assert!(!models_dir.join(fname).exists());
        srv.abort();
    }
    hf_handle.abort();

    // 64k advertisement must NOT satisfy a 128k context-alias upgrade target; 128k MUST succeed.
    for (advertised_id, advertised_ctx, expect_ok) in [
        ("lfm3-1.7b-gsq-64k", 65_536usize, false),
        ("lfm3-1.7b-gsq-1gb", 65_536usize, false),
        ("lfm3-1.7b-gsq-128k", 131_072usize, true),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buf = [0u8; 1024];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let body = if req.starts_with("GET /health") {
                        format!(r#"{{"status":"ok","slots_idle":1,"model":"{advertised_id}"}}"#)
                    } else {
                        format!(
                            r#"{{"object":"list","data":[{{"id":"{advertised_id}","owned_by":"llamacpp","max_model_len":{advertised_ctx}}}]}}"#
                        )
                    };
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                });
            }
        });
        let res = probe_external_openai_endpoint(
            &format!("http://{addr}/v1"),
            "lfm3-1.7b-gsq-1gb",
            None,
            Some(131_072),
            Duration::from_secs(2),
        )
        .await;
        assert_eq!(
            res.is_ok(),
            expect_ok,
            "case {advertised_id}/{advertised_ctx}: {res:?}"
        );
        srv.abort();
    }
}

#[tokio::test]
async fn rollback_verifies_pre_upgrade_snapshot_and_success_rehashes_dest_after_canary() {
    let tmp = tempfile::tempdir().unwrap();
    let v1_bytes = make_gguf_payload("fg-v1-prev", 8192);
    let v2_bytes = make_gguf_payload("fg-v2-cand", 32768);
    let v1_sha = sha256_hex(&v1_bytes);
    let v2_sha = sha256_hex(&v2_bytes);
    assert_ne!(v1_sha, v2_sha);

    // 1. Failed restore leaving candidate `v2_bytes` on disk MUST report
    //    `post_rollback_sha256_verified == false` and `restored_matches_pre_upgrade == false`.
    let unrestored_path = tmp.path().join("unrestored.gguf");
    std::fs::write(&unrestored_path, &v2_bytes).unwrap();
    assert!(!post_rollback_sha256_verified(
        Some(&unrestored_path),
        &unrestored_path,
        Some(&v1_sha),
    ));
    assert!(!post_rollback_restored_matches_pre_upgrade(
        Some(&unrestored_path),
        Some(&v1_sha),
        &unrestored_path,
        Some(&v1_sha),
    ));

    // 2. Restored `v1_bytes` on disk matches `pre_upgrade_sha256` cleanly.
    std::fs::write(&unrestored_path, &v1_bytes).unwrap();
    assert!(post_rollback_sha256_verified(
        Some(&unrestored_path),
        &unrestored_path,
        Some(&v1_sha),
    ));
    assert!(post_rollback_restored_matches_pre_upgrade(
        Some(&unrestored_path),
        Some(&v1_sha),
        &unrestored_path,
        Some(&v1_sha),
    ));

    // 3. No pre-upgrade file (`None`): deleted `dest` matches pre-upgrade absence while
    //    `sha256_verified` stays `false` (and surviving `dest` fails restore check).
    let fresh_dest = tmp.path().join("fresh.gguf");
    std::fs::write(&fresh_dest, &v2_bytes).unwrap();
    assert!(!post_rollback_sha256_verified(None, &fresh_dest, None));
    assert!(!post_rollback_restored_matches_pre_upgrade(
        None,
        None,
        &fresh_dest,
        None,
    ));
    std::fs::remove_file(&fresh_dest).unwrap();
    assert!(!post_rollback_sha256_verified(None, &fresh_dest, None));
    assert!(post_rollback_restored_matches_pre_upgrade(
        None,
        None,
        &fresh_dest,
        None,
    ));

    // 4. Post-canary weight tampering on disk fails `execute_model_upgrade` instead of
    //    hardcoding `sha256_verified: true`, rolling `dest` back to `v1_bytes`.
    let fname = "functiongemma-270m-it-UD-Q6_K_XL.gguf";
    let (hf_url, hf_handle) = spawn_mock_hf_blob_server(
        "unsloth/functiongemma-270m-it-GGUF",
        fname,
        v2_bytes.clone(),
        None,
    )
    .await;
    let _env = scoped_env(&[
        ("SELFWARE_HF_API_BASE", Some(&hf_url)),
        ("HF_HUB_OFFLINE", None),
        ("TRANSFORMERS_OFFLINE", None),
    ]);

    let models_dir = tmp.path().join("models_tamper");
    std::fs::create_dir_all(&models_dir).unwrap();
    let dest_path = models_dir.join(fname);
    std::fs::write(&dest_path, &v1_bytes).unwrap();

    let (real_canary_ep, _paths, real_canary_handle) = spawn_mock_canary_openai(
        "unsloth/functiongemma-270m-it-GGUF",
        MockCanaryMode::ValidToolCall,
    )
    .await;
    let proxy_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy_addr = proxy_listener.local_addr().unwrap();
    let upstream_root = real_canary_ep.trim_end_matches("/v1").to_string();
    let tamper_target = dest_path.clone();
    let proxy_srv = tokio::spawn(async move {
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        loop {
            let Ok((mut stream, _)) = proxy_listener.accept().await else {
                break;
            };
            let client = client.clone();
            let upstream_root = upstream_root.clone();
            let tamper_target = tamper_target.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 16384];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                if n == 0 {
                    return;
                }
                let raw = String::from_utf8_lossy(&buf[..n]);
                let mut first = raw.lines().next().unwrap_or("").split_whitespace();
                let method = first.next().unwrap_or("GET");
                let path = first.next().unwrap_or("/");
                let body_str = raw.split("\r\n\r\n").nth(1).unwrap_or("").to_string();
                if path.contains("/chat/completions") {
                    // Mutate `dest` on disk mid-canary!
                    let _ = std::fs::write(&tamper_target, b"TAMPERED_DURING_CANARY");
                }
                let url = format!("{upstream_root}{path}");
                let upstream_resp = if method == "POST" {
                    client
                        .post(&url)
                        .header("content-type", "application/json")
                        .body(body_str)
                        .send()
                        .await
                } else {
                    client.get(&url).send().await
                };
                if let Ok(r) = upstream_resp {
                    let st = r.status().as_u16();
                    let text = r.text().await.unwrap_or_default();
                    let wire = format!(
                        "HTTP/1.1 {st} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                        text.len()
                    );
                    let _ = stream.write_all(wire.as_bytes()).await;
                }
            });
        }
    });

    let cfg_path = tmp.path().join("selfware.toml");
    std::fs::write(
        &cfg_path,
        format!(
            "endpoint = \"http://{proxy_addr}/v1\"\nmodel = \"unsloth/functiongemma-270m-it-GGUF\"\nmodel_path = {}\nmax_tokens = 2048\ncontext_length = 8192\n",
            toml_str_literal(dest_path.display().to_string())
        ),
    )
    .unwrap();

    let tampered_outcome = execute_model_upgrade(
        &UpgradeOptions {
            target: Some("unsloth/functiongemma-270m-it-GGUF".to_string()),
            boot_dir: models_dir.clone(),
            endpoint_override: Some(format!("http://{proxy_addr}/v1")),
            config_path: Some(cfg_path),
            persist_config: true,
            yes: true,
            ..Default::default()
        },
        None,
    )
    .await
    .unwrap();
    assert!(
        !tampered_outcome.ok,
        "mid-canary dest tampering must fail post-canary re-hash: {tampered_outcome:?}"
    );
    assert!(tampered_outcome.rolled_back);
    assert!(tampered_outcome.sha256_verified);
    assert_eq!(tampered_outcome.sha256.as_deref(), Some(v1_sha.as_str()));
    assert_eq!(std::fs::read(&dest_path).unwrap(), v1_bytes);

    proxy_srv.abort();
    real_canary_handle.abort();
    hf_handle.abort();
}
