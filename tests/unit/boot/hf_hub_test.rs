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

fn minimal_gguf_bytes(arch: &str, ctx: u32) -> Vec<u8> {
    // Valid minimal GGUF v3 header with 0 tensors and 2 KV pairs (`general.architecture`, `<arch>.context_length`)
    let mut buf = Vec::new();
    buf.extend_from_slice(b"GGUF");
    buf.extend_from_slice(&3u32.to_le_bytes());
    buf.extend_from_slice(&0u64.to_le_bytes()); // tensor_count
    buf.extend_from_slice(&2u64.to_le_bytes()); // kv_count

    let write_str = |b: &mut Vec<u8>, s: &str| {
        b.extend_from_slice(&(s.len() as u64).to_le_bytes());
        b.extend_from_slice(s.as_bytes());
    };
    // KV 1: general.architecture = arch (type 8 = string)
    write_str(&mut buf, "general.architecture");
    buf.extend_from_slice(&8u32.to_le_bytes());
    write_str(&mut buf, arch);
    // KV 2: <arch>.context_length = ctx (type 4 = u32)
    write_str(&mut buf, &format!("{arch}.context_length"));
    buf.extend_from_slice(&4u32.to_le_bytes());
    buf.extend_from_slice(&ctx.to_le_bytes());
    buf
}

#[derive(Clone, Default)]
struct MockRequestRecord {
    path_and_query: String,
    has_auth_header: bool,
}

async fn spawn_mock_hf_hub(
    status_override: Option<u16>,
) -> (
    String,
    Arc<AsyncMutex<Vec<MockRequestRecord>>>,
    tokio::task::JoinHandle<()>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let recorded = Arc::new(AsyncMutex::new(Vec::<MockRequestRecord>::new()));
    let recorded_clone = Arc::clone(&recorded);

    let fake_sha = "a1b2c3d4e5f60718293a4b5c6d7e8f90123456789abcdef0123456789abcdef0";
    let models_payload = serde_json::json!([
        {
            "id": "unsloth/functiongemma-270m-it-GGUF",
            "author": "unsloth",
            "sha": "rev_fg_mock_1",
            "downloads": 50000,
            "likes": 700,
            "trendingScore": 99.4,
            "pipeline_tag": "text-generation",
            "tags": ["gguf", "gemma3", "function-calling", "Q6_K_XL", "text-generation"],
            "gguf": {
                "architecture": "gemma3",
                "context_length": 32768,
                "total": 270000000,
                "quantization": "Q6_K_XL"
            },
            "siblings": [
                {
                    "rfilename": "functiongemma-270m-it-UD-Q6_K_XL.gguf",
                    "size": 286000000,
                    "lfs": { "sha256": fake_sha, "size": 286000000 }
                }
            ]
        },
        {
            "id": "PrismML/Ternary-Bonsai-2.5-27B-PTQ1-GGUF",
            "author": "PrismML",
            "sha": "rev_bonsai_mock_1",
            "downloads": 18000,
            "likes": 400,
            "trendingScore": 85.1,
            "pipeline_tag": "text-generation",
            "tags": ["gguf", "bonsai", "PTQ1_0", "text-generation"],
            "gguf": {
                "architecture": "qwen35",
                "context_length": 65536,
                "total": 27000000000u64,
                "quantization": "PTQ1_0"
            },
            "siblings": [
                {
                    "rfilename": "Ternary-Bonsai-2.5-27B-PTQ1_0.gguf",
                    "size": 5200000000u64,
                    "lfs": { "sha256": fake_sha, "size": 5200000000u64 }
                }
            ]
        }
    ]);

    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let rec = Arc::clone(&recorded_clone);
            let models_json = models_payload.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                if n == 0 {
                    return;
                }
                let raw = String::from_utf8_lossy(&buf[..n]);
                let first_line = raw.lines().next().unwrap_or("");
                let target = first_line.split_whitespace().nth(1).unwrap_or("/");
                let has_auth = raw
                    .lines()
                    .any(|l| l.to_ascii_lowercase().starts_with("authorization:"));
                rec.lock().await.push(MockRequestRecord {
                    path_and_query: target.to_string(),
                    has_auth_header: has_auth,
                });

                if let Some(code) = status_override {
                    let body = r#"{"error":"mock failure"}"#;
                    let resp = format!(
                        "HTTP/1.1 {code} Error\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                    return;
                }

                let path = target.split('?').next().unwrap_or(target);
                let (code, body) = if path == "/api/models" {
                    (200, models_json.to_string())
                } else if path == "/api/models/unsloth/functiongemma-270m-it-GGUF" {
                    (200, models_json[0].to_string())
                } else if path
                    == "/api/models/unsloth/functiongemma-270m-it-GGUF/tree/rev_fg_mock_1"
                    || path == "/api/models/unsloth/functiongemma-270m-it-GGUF/tree/main"
                {
                    (
                        200,
                        serde_json::json!([{
                            "type": "file",
                            "path": "functiongemma-270m-it-UD-Q6_K_XL.gguf",
                            "size": 286000000,
                            "lfs": { "oid": fake_sha, "size": 286000000 }
                        }])
                        .to_string(),
                    )
                } else {
                    (404, r#"{"error":"not found"}"#.to_string())
                };
                let resp = format!(
                    "HTTP/1.1 {code} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            });
        }
    });

    (format!("http://{addr}"), recorded, handle)
}

#[test]
fn validate_filters_and_hf_base_urls_enforce_security_invariants() {
    assert!(validate_arch_filter("gemma3").is_ok());
    assert!(validate_arch_filter("invalid_arch_xyz").is_err());
    assert!(validate_task_filter("text-generation").is_ok());
    assert!(validate_task_filter("invalid_task_xyz").is_err());

    assert!(validate_hf_api_base("https://huggingface.co").is_ok());
    assert!(validate_hf_api_base("http://127.0.0.1:8080").is_ok());
    assert!(validate_hf_api_base("http://localhost:9000").is_ok());
    assert!(validate_hf_api_base("http://example.com").is_err());
    assert!(validate_hf_api_base("https://user:pass@huggingface.co").is_err());
    assert!(validate_hf_api_base("https://169.254.169.254/latest").is_err());
}

#[tokio::test]
async fn hf_hub_trending_search_isolates_token_and_filters_by_ram_disk_arch_quant() {
    let (base_url, recorded, handle) = spawn_mock_hf_hub(None).await;
    let _env = scoped_env(&[
        ("SELFWARE_HF_API_BASE", Some(&base_url)),
        ("SELFWARE_HF_ENDPOINT", None),
        ("HF_ENDPOINT", None),
        ("HF_HUB_OFFLINE", None),
        ("TRANSFORMERS_OFFLINE", None),
        ("HF_TOKEN", Some("hf_secret_should_never_leave_hf_host")),
    ]);

    let tmp = tempfile::tempdir().unwrap();
    let hw_4gb = HardwareProfile::from_json_str(
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"Test","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":4096,"ram_available_mb":3072,"ram_available_measured":true,"disk_available_mb":20000,"gpus":[]}"#,
    )
    .unwrap();

    let query = ModelDiscoveryQuery {
        source: ModelSource::HuggingFace,
        task: Some("text-generation".to_string()),
        arch: Some("gemma3".to_string()),
        quant: Some("q6_k_xl".to_string()),
        min_ctx: Some(8192),
        max_ram_mb: Some(2048),
        max_disk_mb: Some(1024),
        trending: true,
        offline: false,
        limit: 10,
        cache_dir: tmp.path().to_path_buf(),
        hardware_override: Some(hw_4gb),
        simulated_free_disk_mb: Some(20_000),
        ..Default::default()
    };

    let report = search_models(&query).await.unwrap();
    assert!(report.ok);
    assert!(!report.offline_fallback);
    assert_eq!(report.count, 1);
    let m = &report.models[0];
    assert_eq!(m.id, "unsloth/functiongemma-270m-it-GGUF");
    assert!(m.hardware_fits);
    assert!(m.simulated);
    assert!(!m.ram_measured);
    assert!(!m.disk_measured);
    assert!(m.disk_simulated);
    assert!(
        m.fit_reason
            .to_ascii_lowercase()
            .contains("fits simulated hardware"),
        "expected simulated hardware wording, got: {}",
        m.fit_reason
    );
    assert!(!m.fit_reason.to_ascii_lowercase().contains("fits measured"));
    assert!(m.pinned_sha256);
    assert!(m.kv_compression_vs_f16 > 1.0);

    let reqs = recorded.lock().await;
    assert!(reqs
        .iter()
        .any(|r| r.path_and_query.contains("/api/models")
            && r.path_and_query.contains("trendingScore")));
    assert!(
        reqs.iter().all(|r| !r.has_auth_header),
        "HF_TOKEN must NEVER be sent to non-huggingface.co mock hosts"
    );

    handle.abort();
}

#[tokio::test]
async fn hf_hub_offline_and_http_500_fall_back_deterministically_with_honest_flag() {
    let (base_url, _recorded, handle) = spawn_mock_hf_hub(Some(500)).await;
    let tmp = tempfile::tempdir().unwrap();
    let hw_8gb = HardwareProfile::from_json_str(
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"Test","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":8192,"ram_available_mb":6144,"ram_available_measured":true,"disk_available_mb":50000,"gpus":[]}"#,
    )
    .unwrap();

    // 1. HTTP 500 triggers honest offline_fallback + warning
    {
        let _env = scoped_env(&[
            ("SELFWARE_HF_API_BASE", Some(&base_url)),
            ("HF_HUB_OFFLINE", None),
            ("TRANSFORMERS_OFFLINE", None),
        ]);
        let report = search_models(&ModelDiscoveryQuery {
            source: ModelSource::All,
            trending: true,
            cache_dir: tmp.path().to_path_buf(),
            hardware_override: Some(hw_8gb.clone()),
            simulated_free_disk_mb: Some(50_000),
            ..Default::default()
        })
        .await
        .unwrap();
        assert!(report.offline_fallback);
        assert!(report.warning.is_some());
        assert!(report.models.len() >= 5);
    }

    // 2. HF_HUB_OFFLINE=1 deterministic catalog fallback + cached_only local GGUF scan
    {
        let _env = scoped_env(&[
            ("SELFWARE_HF_API_BASE", Some(&base_url)),
            ("HF_HUB_OFFLINE", Some("1")),
        ]);
        let gguf_path = tmp.path().join("custom-local.gguf");
        std::fs::write(&gguf_path, minimal_gguf_bytes("gemma3", 16384)).unwrap();

        let r1 = search_models(&ModelDiscoveryQuery {
            source: ModelSource::All,
            cached_only: true,
            cache_dir: tmp.path().to_path_buf(),
            ..Default::default()
        })
        .await
        .unwrap();
        assert!(r1
            .models
            .iter()
            .any(|m| m.file_name == "custom-local.gguf" && m.cached_on_disk));
    }

    handle.abort();
}

#[tokio::test]
async fn select_best_model_refuses_unmeasured_ram_tiny_ram_and_arbitrary_urls() {
    let tmp = tempfile::tempdir().unwrap();

    let url_res = select_best_model(
        Some("https://evil.example/arbitrary.gguf"),
        None,
        None,
        None,
        tmp.path(),
    )
    .await;
    assert!(!url_res.ok);
    assert!(!url_res.feasible);

    let unmeasured = HardwareProfile::from_json_str(
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"Test","cpu_cores":4,"cpu_isa":"Scalar","ram_total_mb":65536,"ram_available_mb":32768,"ram_available_measured":false,"disk_available_mb":50000,"gpus":[]}"#,
    )
    .unwrap();
    let unmeas_res = select_best_model(None, Some(8192), None, Some(unmeasured), tmp.path()).await;
    assert!(!unmeas_res.ok);
    assert!(!unmeas_res.feasible);

    let tiny = HardwareProfile::from_json_str(
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"Test","cpu_cores":2,"cpu_isa":"Scalar","ram_total_mb":256,"ram_available_mb":128,"ram_available_measured":true,"disk_available_mb":50000,"gpus":[]}"#,
    )
    .unwrap();
    let tiny_res = select_best_model(None, Some(8192), None, Some(tiny), tmp.path()).await;
    assert!(!tiny_res.ok);
    assert!(!tiny_res.feasible);
}

#[tokio::test]
#[ignore = "requires live Hugging Face network (run with SELFWARE_LIVE_HF=1)"]
async fn live_hf_trending_search_and_repo_metadata() {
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
    let tmp = tempfile::tempdir().unwrap();
    let report = search_models(&ModelDiscoveryQuery {
        source: ModelSource::HuggingFace,
        trending: true,
        limit: 5,
        cache_dir: tmp.path().to_path_buf(),
        ..Default::default()
    })
    .await
    .unwrap();
    assert!(report.ok);
    assert!(!report.offline_fallback);
    assert!(!report.models.is_empty());
}

#[test]
fn validate_hf_identifiers_and_join_safe_model_dest_block_traversal() {
    let dir = tempfile::tempdir().unwrap();

    for bad in [
        "../escaped.gguf",
        "../../etc/passwd.gguf",
        "sub/file.gguf",
        "sub\\file.gguf",
        "C:evil.gguf",
        "evil\x1b.gguf",
        ".gguf",
        "plain.txt",
        "..",
        "",
    ] {
        assert!(
            validate_safe_gguf_filename(bad).is_err(),
            "filename `{bad:?}` must be rejected"
        );
        assert!(
            join_safe_model_dest(dir.path(), bad).is_err(),
            "join_safe_model_dest must reject `{bad:?}`"
        );
    }
    assert!(join_safe_model_dest(dir.path(), "valid-model.gguf").is_ok());

    for bad_rev in [
        "",
        "main/sub",
        "rev?x=1",
        "rev#frag",
        "..",
        ".hidden",
        "-flag",
        "bad\x1brev",
    ] {
        assert!(
            validate_hf_revision(bad_rev).is_err(),
            "revision `{bad_rev:?}` must be rejected"
        );
    }
    assert!(validate_hf_revision("rev_fg_mock_1").is_ok());
    assert!(validate_hf_revision("a1b2c3d").is_ok());

    for bad_repo in [
        "../evil",
        "onlyone",
        "a/b/c",
        ".dot/repo",
        "owner/.repo",
        "owner/repo?q=1",
        "owner/repo\x1b",
    ] {
        assert!(
            validate_hf_repo_id(bad_repo).is_err(),
            "repo_id `{bad_repo:?}` must be rejected"
        );
    }
    assert!(validate_hf_repo_id("unsloth/functiongemma-270m-it-GGUF").is_ok());
}

#[tokio::test]
async fn hf_search_and_resolve_reject_traversal_strip_control_chars_and_enforce_file_hint() {
    let fake_sha = "a1b2c3d4e5f60718293a4b5c6d7e8f90123456789abcdef0123456789abcdef0";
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
                if n == 0 {
                    return;
                }
                let raw = String::from_utf8_lossy(&buf[..n]);
                let path = raw
                    .lines()
                    .next()
                    .unwrap_or("")
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("/")
                    .split('?')
                    .next()
                    .unwrap_or("/");
                let body = if path == "/api/models" {
                    serde_json::json!([
                        {
                            "id": "evil/ansi\x1b[31m-repo",
                            "author": "evil\x07author",
                            "sha": "rev_1",
                            "trendingScore": 99.0,
                            "gguf": { "architecture": "gemma\x1b3", "quantization": "Q4\x1b_0" },
                            "siblings": [{
                                "rfilename": "clean-model.gguf",
                                "size": 10000000,
                                "lfs": { "sha256": fake_sha, "size": 10000000 }
                            }]
                        },
                        {
                            "id": "evil/traversal-only",
                            "sha": "rev_2",
                            "trendingScore": 88.0,
                            "siblings": [{
                                "rfilename": "../../escaped.gguf",
                                "size": 10000000,
                                "lfs": { "sha256": fake_sha, "size": 10000000 }
                            }]
                        }
                    ])
                    .to_string()
                } else if path == "/api/models/mock/multi" {
                    serde_json::json!({
                        "id": "mock/multi",
                        "sha": "rev_multi",
                        "tags": ["gguf", "gemma3"],
                        "gguf": { "architecture": "gemma3" },
                        "siblings": [{
                            "rfilename": "actual-other.gguf",
                            "size": 10000000,
                            "lfs": { "sha256": fake_sha, "size": 10000000 }
                        }]
                    })
                    .to_string()
                } else {
                    r#"{"error":"not found"}"#.to_string()
                };
                let code = if body.contains("not found") { 404 } else { 200 };
                let resp = format!(
                    "HTTP/1.1 {code} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            });
        }
    });

    let base_url = format!("http://{addr}");
    let _env = scoped_env(&[
        ("SELFWARE_HF_API_BASE", Some(&base_url)),
        ("SELFWARE_HF_ENDPOINT", None),
        ("HF_ENDPOINT", None),
        ("HF_HUB_OFFLINE", None),
        ("TRANSFORMERS_OFFLINE", None),
    ]);

    let tmp = tempfile::tempdir().unwrap();
    let report = search_models(&ModelDiscoveryQuery {
        source: ModelSource::HuggingFace,
        cache_dir: tmp.path().to_path_buf(),
        ..Default::default()
    })
    .await
    .unwrap();
    // Traversal-only repo must be excluded; ANSI control chars must be stripped; unmeasured context_length stays None
    assert_eq!(report.models.len(), 1);
    let m = &report.models[0];
    assert_eq!(m.id, "evil/ansi[31m-repo");
    assert!(!m.id.chars().any(|c| c.is_control()));
    assert!(!m.architecture.chars().any(|c| c.is_control()));
    assert!(!m.quantization.chars().any(|c| c.is_control()));
    assert_eq!(m.context_length, None);

    // Explicit file_hint must fail closed when absent instead of returning sibling `actual-other.gguf`
    let missing_hint = resolve_hf_repo_gguf("mock/multi:requested-missing.gguf", None, false)
        .await
        .expect_err("missing explicit file_hint must fail closed");
    assert!(missing_hint.to_string().contains("requested-missing.gguf"));

    // Existing file_hint succeeds and preserves unmeasured context_length == None
    let exact = resolve_hf_repo_gguf("mock/multi:actual-other.gguf", None, false)
        .await
        .unwrap();
    assert_eq!(exact.file_name, "actual-other.gguf");
    assert_eq!(exact.context_length, None);

    srv.abort();
}

#[tokio::test]
async fn select_best_model_honors_prefer_without_ctx_and_tags_simulated_honestly() {
    let tmp = tempfile::tempdir().unwrap();
    let hw_8gb = HardwareProfile::from_json_str(
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"Test","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":8192,"ram_available_mb":6144,"ram_available_measured":true,"disk_available_mb":50000,"gpus":[]}"#,
    )
    .unwrap();

    // 1. --prefer slq without --ctx selects slq (not recommended lfm3) and marks simulated == true
    let slq_res =
        select_best_model(None, None, Some("slq"), Some(hw_8gb.clone()), tmp.path()).await;
    assert!(slq_res.ok, "unexpected error: {slq_res:?}");
    assert!(slq_res.simulated);
    assert_eq!(slq_res.slug.as_deref(), Some("slq"));
    let selected = slq_res.selected.as_ref().unwrap();
    assert!(selected.simulated);
    assert!(!selected.ram_measured);
    assert!(!selected.disk_measured);
    assert!(selected.disk_simulated);
    assert!(selected.fit_reason.contains("Fits simulated hardware"));

    // 2. --prefer turboquant without --ctx on 1536 MiB RAM still succeeds with boot-assistant
    let hw_low = HardwareProfile::from_json_str(
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"Test","cpu_cores":4,"cpu_isa":"X86Avx2Fma","ram_total_mb":2048,"ram_available_mb":1536,"ram_available_measured":true,"disk_available_mb":20000,"gpus":[]}"#,
    )
    .unwrap();
    let tq_res = select_best_model(None, None, Some("turboquant"), Some(hw_low), tmp.path()).await;
    assert!(
        tq_res.ok,
        "turboquant on 1536 MiB RAM must succeed: {tq_res:?}"
    );
    assert_eq!(tq_res.model_id.as_deref(), Some("boot-assistant"));

    // 3. Unknown non-KV --prefer fails closed (`prefer_no_match`)
    let miss_res = select_best_model(
        None,
        None,
        Some("nonexistent_quant_xyz"),
        Some(hw_8gb),
        tmp.path(),
    )
    .await;
    assert!(!miss_res.ok);
    assert!(!miss_res.feasible);
    assert!(miss_res
        .guardrails_triggered
        .contains(&"prefer_no_match".to_string()));
}

#[tokio::test]
async fn ollama_discovery_loopback_seam_strips_control_chars_blocks_redirects_and_filters_kv_min_ctx(
) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let srv = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf).await;
                let body = serde_json::json!({
                    "models": [{
                        "name": "qwen3:8b\x1b[31m",
                        "size": 4_000_000_000u64,
                        "digest": "sha256:abc\x07123",
                        "details": {
                            "quantization_level": "Q4_K_M\x1b",
                            "family": "qwen2\x1b"
                        }
                    }]
                })
                .to_string();
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            });
        }
    });

    assert!(resolve_ollama_api_base().is_ok());
    let ollama_url = format!("http://{addr}");
    let _env = scoped_env(&[
        ("SELFWARE_OLLAMA_API_BASE", Some(&ollama_url)),
        ("HF_HUB_OFFLINE", None),
        ("TRANSFORMERS_OFFLINE", None),
    ]);

    let tmp = tempfile::tempdir().unwrap();
    let hw = HardwareProfile::from_json_str(
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"Test","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":32768,"ram_available_mb":24000,"ram_available_measured":true,"disk_available_mb":50000,"gpus":[]}"#,
    )
    .unwrap();

    let report = search_models(&ModelDiscoveryQuery {
        source: ModelSource::Ollama,
        cache_dir: tmp.path().to_path_buf(),
        hardware_override: Some(hw.clone()),
        ..Default::default()
    })
    .await
    .unwrap();
    assert_eq!(report.models.len(), 1);
    let m = &report.models[0];
    assert_eq!(m.model_id, "qwen3:8b[31m");
    assert_eq!(m.kv_precision, "gsq_q4_0");
    assert_eq!(m.context_length, None);
    assert!(!m.model_id.chars().any(|c| c.is_control()));
    assert!(!m.quantization.chars().any(|c| c.is_control()));
    assert!(!m.architecture.chars().any(|c| c.is_control()));

    // --min-ctx must filter out candidates whose context_length is None
    let min_ctx_report = search_models(&ModelDiscoveryQuery {
        source: ModelSource::Ollama,
        min_ctx: Some(8192),
        cache_dir: tmp.path().to_path_buf(),
        hardware_override: Some(hw.clone()),
        ..Default::default()
    })
    .await
    .unwrap();
    assert!(min_ctx_report.models.is_empty());

    // --kv forwards to Ollama candidates as kv_override (matching catalog/local/huggingface)
    let kv_report = search_models(&ModelDiscoveryQuery {
        source: ModelSource::Ollama,
        kv: Some(KvPrecision::F16),
        cache_dir: tmp.path().to_path_buf(),
        hardware_override: Some(hw.clone()),
        ..Default::default()
    })
    .await
    .unwrap();
    assert_eq!(kv_report.models.len(), 1);
    assert_eq!(kv_report.models[0].kv_precision, "f16");
    assert!((kv_report.models[0].kv_compression_vs_f16 - 1.0).abs() < f32::EPSILON);

    // Non-loopback or credentialed SELFWARE_OLLAMA_API_BASE must be rejected
    std::env::set_var("SELFWARE_OLLAMA_API_BASE", "http://example.com:11434");
    assert!(resolve_ollama_api_base().is_err());
    std::env::set_var(
        "SELFWARE_OLLAMA_API_BASE",
        "http://user:pass@127.0.0.1:11434",
    );
    assert!(resolve_ollama_api_base().is_err());

    // Redirect 307 on Ollama /api/tags returns empty Vec
    srv.abort();
    let redir_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let redir_addr = redir_listener.local_addr().unwrap();
    let redir_srv = tokio::spawn(async move {
        if let Ok((mut stream, _)) = redir_listener.accept().await {
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf).await;
            let resp = format!(
                "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://{redir_addr}/elsewhere\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            let _ = stream.write_all(resp.as_bytes()).await;
        }
    });
    let redir_url = format!("http://{redir_addr}");
    std::env::set_var("SELFWARE_OLLAMA_API_BASE", &redir_url);
    let redir_report = search_models(&ModelDiscoveryQuery {
        source: ModelSource::Ollama,
        cache_dir: tmp.path().to_path_buf(),
        hardware_override: Some(hw),
        ..Default::default()
    })
    .await
    .unwrap();
    assert!(redir_report.models.is_empty());
    redir_srv.abort();
}

#[tokio::test]
async fn discrete_gpu_without_measured_vram_or_host_ram_never_spends_unmeasured_ram() {
    let tmp = tempfile::tempdir().unwrap();
    // Write a 5.5 MiB local GGUF header (size_bytes -> ~req 200+ MiB, or test with cohort/HF)
    let mut gguf = Vec::new();
    gguf.extend_from_slice(b"GGUF");
    gguf.extend_from_slice(&3u32.to_le_bytes());
    gguf.extend_from_slice(&0u64.to_le_bytes());
    gguf.extend_from_slice(&2u64.to_le_bytes());
    let write_str = |b: &mut Vec<u8>, s: &str| {
        b.extend_from_slice(&(s.len() as u64).to_le_bytes());
        b.extend_from_slice(s.as_bytes());
    };
    write_str(&mut gguf, "general.architecture");
    gguf.extend_from_slice(&8u32.to_le_bytes());
    write_str(&mut gguf, "gemma3");
    write_str(&mut gguf, "gemma3.context_length");
    gguf.extend_from_slice(&4u32.to_le_bytes());
    gguf.extend_from_slice(&32768u32.to_le_bytes());
    gguf.resize(12 * 1024 * 1024, 0);
    std::fs::write(tmp.path().join("local-test.gguf"), &gguf).unwrap();

    // Case A: Discrete GPU with vram_free_measured: false + ram_available_measured: false
    // despite ram_available_mb: 65536 and vram_total_mb: 24576
    let hw_unmeas: HardwareProfile = serde_json::from_str(
        r#"{
            "os":"linux","arch":"x86_64","cpu_brand":"T","cpu_cores":8,"cpu_isa":"X86Avx2Fma",
            "ram_total_mb":65536,"ram_available_mb":65536,"ram_available_measured":false,
            "disk_available_mb":50000,"simulated":false,
            "gpus":[{"name":"RTX 4090","vendor":"Nvidia","backend":"Cuda","vram_total_mb":24576,"vram_free_mb":20000,"vram_free_measured":false,"unified_memory":false}]
        }"#,
    )
    .unwrap();

    let rep_a = search_models(&ModelDiscoveryQuery {
        source: ModelSource::Local,
        offline: true,
        cache_dir: tmp.path().to_path_buf(),
        hardware_override: Some(hw_unmeas),
        simulated_free_disk_mb: Some(50_000),
        ..Default::default()
    })
    .await
    .unwrap();
    assert_eq!(rep_a.models.len(), 1);
    let cand_a = &rep_a.models[0];
    assert!(!cand_a.ram_measured);
    assert!(!cand_a.ram_ok);
    assert!(!cand_a.hardware_fits);
    assert_eq!(cand_a.available_ram_mb, 0);

    // Case B: Discrete GPU with vram_free_measured: true (2048 MiB) + ram_available_measured: false (65536 MiB)
    // Must NOT spend 65536 MiB unmeasured host RAM on a 5 GB model!
    let hw_small_vram: HardwareProfile = serde_json::from_str(
        r#"{
            "os":"linux","arch":"x86_64","cpu_brand":"T","cpu_cores":8,"cpu_isa":"X86Avx2Fma",
            "ram_total_mb":65536,"ram_available_mb":65536,"ram_available_measured":false,
            "disk_available_mb":50000,"simulated":false,
            "gpus":[{"name":"Small GPU","vendor":"Nvidia","backend":"Cuda","vram_total_mb":2048,"vram_free_mb":2048,"vram_free_measured":true,"unified_memory":false}]
        }"#,
    )
    .unwrap();
    let rep_b = search_models(&ModelDiscoveryQuery {
        source: ModelSource::Catalog,
        offline: true,
        cache_dir: tmp.path().to_path_buf(),
        hardware_override: Some(hw_small_vram),
        simulated_free_disk_mb: Some(50_000),
        ..Default::default()
    })
    .await
    .unwrap();
    let bonsai = rep_b
        .models
        .iter()
        .find(|m| m.id == crate::boot::model::BONSAI_27B_MODEL_ID)
        .unwrap();
    assert!(!bonsai.ram_ok);
    assert!(!bonsai.hardware_fits);
    assert_eq!(bonsai.available_ram_mb, 0);
}

#[tokio::test]
async fn measured_discrete_vram_with_unmeasured_host_ram_keeps_local_hf_and_ollama_fit_false() {
    let (hf_url, _recorded, hf_handle) = spawn_mock_hf_hub(None).await;

    let ollama_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ollama_addr = ollama_listener.local_addr().unwrap();
    let ollama_srv = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = ollama_listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf).await;
                let body = serde_json::json!({
                    "models": [{
                        "name": "gemma3:1b",
                        "size": 800_000_000u64,
                        "digest": "sha256:11223344",
                        "details": {
                            "quantization_level": "Q4_K_M",
                            "family": "gemma3",
                            "context_length": 8192
                        }
                    }]
                })
                .to_string();
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            });
        }
    });
    let ollama_url = format!("http://{ollama_addr}");
    let _env = scoped_env(&[
        ("SELFWARE_HF_API_BASE", Some(&hf_url)),
        ("SELFWARE_HF_ENDPOINT", None),
        ("HF_ENDPOINT", None),
        ("SELFWARE_OLLAMA_API_BASE", Some(&ollama_url)),
        ("HF_HUB_OFFLINE", None),
        ("TRANSFORMERS_OFFLINE", None),
    ]);

    let tmp = tempfile::tempdir().unwrap();
    let mut local_gguf = minimal_gguf_bytes("gemma3", 8192);
    local_gguf.resize(8 * 1024 * 1024, 0);
    std::fs::write(tmp.path().join("small-local.gguf"), &local_gguf).unwrap();

    // Huge 24 GiB measured discrete VRAM, while host RAM is unmeasured (`ram_available_measured: false`).
    let hw_vram_only: HardwareProfile = serde_json::from_str(
        r#"{
            "os":"linux","arch":"x86_64","cpu_brand":"T","cpu_cores":8,"cpu_isa":"X86Avx2Fma",
            "ram_total_mb":65536,"ram_available_mb":65536,"ram_available_measured":false,
            "disk_available_mb":50000,"simulated":false,
            "gpus":[{"name":"RTX 4090","vendor":"Nvidia","backend":"Cuda","vram_total_mb":24576,"vram_free_mb":24576,"vram_free_measured":true,"unified_memory":false}]
        }"#,
    )
    .unwrap();
    assert!(hw_vram_only.usable_discrete_vram_mb() > 0);
    assert!(!hw_vram_only.ram_available_measured);

    // 1. Local GGUF candidate
    let local_rep = search_models(&ModelDiscoveryQuery {
        source: ModelSource::Local,
        offline: true,
        cache_dir: tmp.path().to_path_buf(),
        hardware_override: Some(hw_vram_only.clone()),
        simulated_free_disk_mb: Some(50_000),
        ..Default::default()
    })
    .await
    .unwrap();
    assert_eq!(local_rep.models.len(), 1);
    let local_c = &local_rep.models[0];
    assert!(!local_c.ram_measured);
    assert!(!local_c.ram_ok);
    assert!(!local_c.hardware_fits);
    assert_eq!(local_c.available_ram_mb, 0);
    assert_eq!(local_c.discrete_vram_fits, Some(true));
    assert!(
        local_c.fit_score < 500.0,
        "unexpected +1000 fit bonus: {}",
        local_c.fit_score
    );

    // 2. Hugging Face Hub candidate
    let hf_rep = search_models(&ModelDiscoveryQuery {
        source: ModelSource::HuggingFace,
        cache_dir: tmp.path().to_path_buf(),
        hardware_override: Some(hw_vram_only.clone()),
        simulated_free_disk_mb: Some(50_000),
        ..Default::default()
    })
    .await
    .unwrap();
    let hf_c = hf_rep
        .models
        .iter()
        .find(|m| m.id == "unsloth/functiongemma-270m-it-GGUF")
        .unwrap();
    assert!(!hf_c.ram_measured);
    assert!(!hf_c.ram_ok);
    assert!(!hf_c.hardware_fits);
    assert_eq!(hf_c.available_ram_mb, 0);
    assert_eq!(hf_c.discrete_vram_fits, Some(true));
    assert!(
        hf_c.fit_score < 500.0,
        "unexpected +1000 fit bonus: {}",
        hf_c.fit_score
    );

    // 3. Ollama candidate
    let ollama_rep = search_models(&ModelDiscoveryQuery {
        source: ModelSource::Ollama,
        cache_dir: tmp.path().to_path_buf(),
        hardware_override: Some(hw_vram_only),
        simulated_free_disk_mb: Some(50_000),
        ..Default::default()
    })
    .await
    .unwrap();
    assert_eq!(ollama_rep.models.len(), 1);
    let ollama_c = &ollama_rep.models[0];
    assert!(!ollama_c.ram_measured);
    assert!(!ollama_c.ram_ok);
    assert!(!ollama_c.hardware_fits);
    assert_eq!(ollama_c.available_ram_mb, 0);
    assert_eq!(ollama_c.discrete_vram_fits, Some(true));
    assert!(!ollama_c.cached_on_disk);
    assert_eq!(ollama_c.fit_score, 10.0);

    hf_handle.abort();
    ollama_srv.abort();
}

#[tokio::test]
async fn unverified_or_renamed_on_disk_gguf_never_inherits_catalog_or_hub_sha256_pin() {
    let tmp = tempfile::tempdir().unwrap();
    let boot_spec = crate::boot::model::find_boot_model_spec(SHIPPED_BOOT_MODEL_ID).unwrap();

    // Write a valid GGUF header under the exact catalog filename, with non-matching payload bytes.
    let fake_bytes = minimal_gguf_bytes("gemma3", 32768);
    let fake_path = tmp.path().join(boot_spec.file_name);
    std::fs::write(&fake_path, &fake_bytes).unwrap();
    let actual_fake_sha = sha256_file(&fake_path).unwrap();
    assert_ne!(actual_fake_sha, boot_spec.sha256);

    let hw_live: HardwareProfile = serde_json::from_str(
        r#"{
            "os":"linux","arch":"x86_64","cpu_brand":"T","cpu_cores":8,"cpu_isa":"X86Avx2Fma",
            "ram_total_mb":16384,"ram_available_mb":12288,"ram_available_measured":true,
            "disk_available_mb":50000,"simulated":false,"gpus":[]
        }"#,
    )
    .unwrap();

    // 1. Local scan must report actual file SHA-256 and leave verified_catalog & pinned_sha256 false.
    let local_rep = search_models(&ModelDiscoveryQuery {
        source: ModelSource::Local,
        offline: true,
        cache_dir: tmp.path().to_path_buf(),
        hardware_override: Some(hw_live.clone()),
        simulated_free_disk_mb: Some(50_000),
        ..Default::default()
    })
    .await
    .unwrap();
    assert_eq!(local_rep.models.len(), 1);
    let local_cand = &local_rep.models[0];
    assert_eq!(local_cand.file_name, boot_spec.file_name);
    assert_eq!(local_cand.sha256.as_deref(), Some(actual_fake_sha.as_str()));
    assert!(!local_cand.verified_catalog);
    assert!(!local_cand.pinned_sha256);
    assert!(!local_cand.on_disk_sha256_verified);
    assert_ne!(local_cand.id, boot_spec.id);

    // 2. Catalog scan must NOT mark the cohort entry cached_on_disk when on-disk SHA-256 mismatches.
    let catalog_rep = search_models(&ModelDiscoveryQuery {
        source: ModelSource::Catalog,
        offline: true,
        cache_dir: tmp.path().to_path_buf(),
        hardware_override: Some(hw_live.clone()),
        simulated_free_disk_mb: Some(50_000),
        ..Default::default()
    })
    .await
    .unwrap();
    let cat_boot = catalog_rep
        .models
        .iter()
        .find(|m| m.id == boot_spec.id)
        .unwrap();
    assert!(!cat_boot.cached_on_disk);
    assert!(!cat_boot.on_disk_sha256_verified);

    // 3. HF Hub scan marks cached_on_disk ONLY when on-disk SHA-256 matches the Hub LFS SHA-256.
    let matching_bytes = minimal_gguf_bytes("gemma3", 16384);
    let matching_path = tmp.path().join("verified-hub.gguf");
    std::fs::write(&matching_path, &matching_bytes).unwrap();
    let matching_sha = sha256_file(&matching_path).unwrap();

    let mismatched_path = tmp.path().join("tampered-hub.gguf");
    std::fs::write(&mismatched_path, &fake_bytes).unwrap();
    let other_pin_sha = "f".repeat(64);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let matching_len = matching_bytes.len() as u64;
    let fake_len = fake_bytes.len() as u64;
    let srv = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let m_sha = matching_sha.clone();
            let o_sha = other_pin_sha.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                if n == 0 {
                    return;
                }
                let body = serde_json::json!([
                    {
                        "id": "mock/verified-cache",
                        "sha": "rev_v1",
                        "trendingScore": 50.0,
                        "gguf": { "architecture": "gemma3", "context_length": 16384 },
                        "siblings": [{
                            "rfilename": "verified-hub.gguf",
                            "size": matching_len,
                            "lfs": { "sha256": m_sha, "size": matching_len }
                        }]
                    },
                    {
                        "id": "mock/tampered-cache",
                        "sha": "rev_t1",
                        "trendingScore": 40.0,
                        "gguf": { "architecture": "gemma3", "context_length": 16384 },
                        "siblings": [{
                            "rfilename": "tampered-hub.gguf",
                            "size": fake_len,
                            "lfs": { "sha256": o_sha, "size": fake_len }
                        }]
                    }
                ])
                .to_string();
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            });
        }
    });

    let hf_base = format!("http://{addr}");
    let _env = scoped_env(&[
        ("SELFWARE_HF_API_BASE", Some(&hf_base)),
        ("SELFWARE_HF_ENDPOINT", None),
        ("HF_ENDPOINT", None),
        ("HF_HUB_OFFLINE", None),
        ("TRANSFORMERS_OFFLINE", None),
    ]);

    let hf_rep = search_models(&ModelDiscoveryQuery {
        source: ModelSource::HuggingFace,
        cache_dir: tmp.path().to_path_buf(),
        hardware_override: Some(hw_live),
        simulated_free_disk_mb: Some(50_000),
        ..Default::default()
    })
    .await
    .unwrap();
    let verified_hf = hf_rep
        .models
        .iter()
        .find(|m| m.id == "mock/verified-cache")
        .unwrap();
    assert!(verified_hf.cached_on_disk);
    assert!(verified_hf.on_disk_sha256_verified);
    assert!(verified_hf.pinned_sha256);

    let tampered_hf = hf_rep
        .models
        .iter()
        .find(|m| m.id == "mock/tampered-cache")
        .unwrap();
    assert!(!tampered_hf.cached_on_disk);
    assert!(!tampered_hf.on_disk_sha256_verified);

    srv.abort();
}

#[tokio::test]
async fn hf_and_ollama_missing_context_length_withhold_hardware_fits_and_ollama_cached_on_disk() {
    let hf_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let hf_addr = hf_listener.local_addr().unwrap();
    let fake_sha = "b1b2c3d4e5f60718293a4b5c6d7e8f90123456789abcdef0123456789abcdef0";
    let hf_srv = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = hf_listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf).await;
                let body = serde_json::json!([{
                    "id": "mock/no-context-gguf",
                    "author": "mock",
                    "sha": "rev_no_ctx_1",
                    "downloads": 100,
                    "likes": 10,
                    "trendingScore": 12.0,
                    "pipeline_tag": "text-generation",
                    "tags": ["gguf", "gemma3", "Q4_K_M"],
                    "gguf": {
                        "architecture": "gemma3",
                        "total": 270000000u64,
                        "quantization": "Q4_K_M"
                    },
                    "siblings": [{
                        "rfilename": "no-ctx-Q4_K_M.gguf",
                        "size": 250_000_000u64,
                        "lfs": { "sha256": fake_sha, "size": 250_000_000u64 }
                    }]
                }])
                .to_string();
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            });
        }
    });

    let ollama_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ollama_addr = ollama_listener.local_addr().unwrap();
    let ollama_srv = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = ollama_listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf).await;
                let body = serde_json::json!({
                    "models": [{
                        "name": "llama3:8b",
                        "size": 4_200_000_000u64,
                        "digest": "sha256:99887766",
                        "details": {
                            "quantization_level": "Q4_K_M",
                            "family": "llama"
                        }
                    }]
                })
                .to_string();
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            });
        }
    });

    let hf_base = format!("http://{hf_addr}");
    let ollama_base = format!("http://{ollama_addr}");
    let _env = scoped_env(&[
        ("SELFWARE_HF_API_BASE", Some(&hf_base)),
        ("SELFWARE_HF_ENDPOINT", None),
        ("HF_ENDPOINT", None),
        ("SELFWARE_OLLAMA_API_BASE", Some(&ollama_base)),
        ("HF_HUB_OFFLINE", None),
        ("TRANSFORMERS_OFFLINE", None),
    ]);

    let tmp = tempfile::tempdir().unwrap();
    let hw_plenty = HardwareProfile::from_json_str(
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"Test","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":65536,"ram_available_mb":48000,"ram_available_measured":true,"disk_available_mb":100000,"gpus":[]}"#,
    )
    .unwrap();

    let hf_rep = search_models(&ModelDiscoveryQuery {
        source: ModelSource::HuggingFace,
        cache_dir: tmp.path().to_path_buf(),
        hardware_override: Some(hw_plenty.clone()),
        simulated_free_disk_mb: Some(100_000),
        ..Default::default()
    })
    .await
    .unwrap();
    assert_eq!(hf_rep.models.len(), 1);
    let hf_m = &hf_rep.models[0];
    assert_eq!(hf_m.context_length, None);
    assert_eq!(hf_m.required_ram_mb, 0);
    assert!(!hf_m.ram_ok);
    assert!(!hf_m.hardware_fits);

    let ollama_rep = search_models(&ModelDiscoveryQuery {
        source: ModelSource::Ollama,
        cache_dir: tmp.path().to_path_buf(),
        hardware_override: Some(hw_plenty),
        simulated_free_disk_mb: Some(100_000),
        ..Default::default()
    })
    .await
    .unwrap();
    assert_eq!(ollama_rep.models.len(), 1);
    let ol_m = &ollama_rep.models[0];
    assert_eq!(ol_m.context_length, None);
    assert_eq!(ol_m.required_ram_mb, 0);
    assert!(!ol_m.ram_ok);
    assert!(!ol_m.hardware_fits);
    assert!(!ol_m.cached_on_disk);
    assert!(!ol_m.on_disk_sha256_verified);

    hf_srv.abort();
    ollama_srv.abort();
}

#[tokio::test]
async fn local_gguf_missing_context_length_withholds_hardware_fits() {
    let tmp = tempfile::tempdir().unwrap();
    let no_ctx_path = tmp.path().join("custom-no-ctx.gguf");
    std::fs::write(&no_ctx_path, minimal_gguf_bytes("gemma3", 0)).unwrap();

    let hw_plenty = HardwareProfile::from_json_str(
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"Test","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":65536,"ram_available_mb":48000,"ram_available_measured":true,"disk_available_mb":100000,"gpus":[]}"#,
    )
    .unwrap();

    let local_rep = search_models(&ModelDiscoveryQuery {
        source: ModelSource::Local,
        offline: true,
        cache_dir: tmp.path().to_path_buf(),
        hardware_override: Some(hw_plenty.clone()),
        simulated_free_disk_mb: Some(100_000),
        ..Default::default()
    })
    .await
    .unwrap();
    assert_eq!(local_rep.models.len(), 1);
    let m = &local_rep.models[0];
    assert_eq!(m.context_length, None);
    assert_eq!(m.required_ram_mb, 0);
    assert!(!m.ram_ok);
    assert!(!m.hardware_fits);
    assert!(
        m.fit_reason.contains("GGUF header omits context_length"),
        "expected honest context_length fit_reason, got: {}",
        m.fit_reason
    );

    // Positive control: a GGUF header WITH explicit `context_length = 8_192` computes RAM and fits.
    let tmp_ok = tempfile::tempdir().unwrap();
    std::fs::write(
        tmp_ok.path().join("custom-with-ctx.gguf"),
        minimal_gguf_bytes("gemma3", 8_192),
    )
    .unwrap();
    let override_rep = search_models(&ModelDiscoveryQuery {
        source: ModelSource::Local,
        offline: true,
        cache_dir: tmp_ok.path().to_path_buf(),
        hardware_override: Some(hw_plenty),
        simulated_free_disk_mb: Some(100_000),
        ..Default::default()
    })
    .await
    .unwrap();
    let m_override = &override_rep.models[0];
    assert_eq!(m_override.context_length, Some(8_192));
    assert!(m_override.required_ram_mb > 0);
    assert!(m_override.ram_ok);
    assert!(m_override.hardware_fits);
}
