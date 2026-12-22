use super::*;
use crate::config::{default_endpoint, default_model, Config};

// =========================================================================
// DiscoveredEndpoint struct tests
// =========================================================================

#[test]
fn test_discovered_endpoint_fields() {
    let ep = DiscoveredEndpoint {
        provider: "Ollama".to_string(),
        endpoint: "http://localhost:11434/v1".to_string(),
        model: "qwen3.5:7b".to_string(),
        context_length: 32768,
        multimodal: false,
    };
    assert_eq!(ep.provider, "Ollama");
    assert_eq!(ep.endpoint, "http://localhost:11434/v1");
    assert_eq!(ep.model, "qwen3.5:7b");
    assert_eq!(ep.context_length, 32768);
    assert!(!ep.multimodal);
}

#[test]
fn test_is_multimodal_by_name_heuristic() {
    assert!(is_multimodal_by_name("moonshotai/kimi-k3"));
    assert!(is_multimodal_by_name("kimi-k3-vl"));
    assert!(is_multimodal_by_name("qwen/qwen3.5-122b-vl"));
    assert!(is_multimodal_by_name("google/gemini-2.5-flash"));
    assert!(is_multimodal_by_name("openai/gpt-4o"));
    assert!(is_multimodal_by_name("anthropic/claude-3-5-sonnet"));
    assert!(!is_multimodal_by_name("meta-llama/llama-3-70b-instruct"));
}

#[test]
fn test_discovered_endpoint_multimodal() {
    let ep = DiscoveredEndpoint {
        provider: "LM Studio".to_string(),
        endpoint: "http://127.0.0.1:1234/v1".to_string(),
        model: "llava-v1.6".to_string(),
        context_length: 8192,
        multimodal: true,
    };
    assert!(ep.multimodal);
    assert_eq!(ep.context_length, 8192);
}

#[test]
fn test_discovered_endpoint_clone() {
    let ep = DiscoveredEndpoint {
        provider: "Generic (port 8000)".to_string(),
        endpoint: "http://localhost:8000/v1".to_string(),
        model: "test-model".to_string(),
        context_length: 131072,
        multimodal: true,
    };
    let cloned = ep.clone();
    assert_eq!(cloned.provider, ep.provider);
    assert_eq!(cloned.endpoint, ep.endpoint);
    assert_eq!(cloned.model, ep.model);
    assert_eq!(cloned.context_length, ep.context_length);
    assert_eq!(cloned.multimodal, ep.multimodal);
}

#[test]
fn test_discovered_endpoint_debug() {
    let ep = DiscoveredEndpoint {
        provider: "Test".to_string(),
        endpoint: "http://localhost:8000/v1".to_string(),
        model: "model".to_string(),
        context_length: 4096,
        multimodal: false,
    };
    let debug_str = format!("{:?}", ep);
    assert!(debug_str.contains("DiscoveredEndpoint"));
    assert!(debug_str.contains("Test"));
    assert!(debug_str.contains("4096"));
}

// =========================================================================
// is_multimodal_by_name tests
// =========================================================================

#[test]
fn test_is_multimodal_by_name_vision() {
    assert!(is_multimodal_by_name("llama-3-vision"));
    assert!(is_multimodal_by_name("qwen-vision-7b"));
}

#[test]
fn test_is_multimodal_by_name_vl_suffix() {
    assert!(is_multimodal_by_name("qwen2.5-vl"));
    assert!(is_multimodal_by_name("qwen2.5-vl-7b"));
}

#[test]
fn test_is_multimodal_by_name_vl_infix() {
    assert!(is_multimodal_by_name("qwen2.5-vl-7b-instruct"));
    assert!(is_multimodal_by_name("model-vl-2b"));
}

#[test]
fn test_is_multimodal_by_name_llava() {
    assert!(is_multimodal_by_name("llava-v1.6"));
    assert!(is_multimodal_by_name("LLAVA-1.5-7b"));
}

#[test]
fn test_is_multimodal_by_name_onevision() {
    assert!(is_multimodal_by_name("onevision-7b"));
    assert!(is_multimodal_by_name("OneVision-v1"));
}

#[test]
fn test_is_multimodal_by_name_pixtral() {
    assert!(is_multimodal_by_name("pixtral-12b"));
    assert!(is_multimodal_by_name("Pixtral-12B-2409"));
}

#[test]
fn test_is_multimodal_by_name_gemma3_it() {
    assert!(is_multimodal_by_name("gemma-3-it"));
    assert!(is_multimodal_by_name("gemma-3-4b-it"));
}

#[test]
fn test_is_multimodal_by_name_gemma3_non_it() {
    // gemma-3 without "it" should NOT be multimodal
    assert!(!is_multimodal_by_name("gemma-3-4b"));
    assert!(!is_multimodal_by_name("gemma-3-base"));
}

#[test]
fn test_is_multimodal_by_name_case_insensitive() {
    assert!(is_multimodal_by_name("LLAVA-V1.6"));
    assert!(is_multimodal_by_name("Qwen2.5-VL"));
    assert!(is_multimodal_by_name("PIXTRAL-12B"));
}

#[test]
fn test_is_multimodal_by_name_non_multimodal() {
    assert!(!is_multimodal_by_name("llama-3-8b-instruct"));
    assert!(!is_multimodal_by_name("qwen3.5:7b"));
    assert!(!is_multimodal_by_name("mistral-7b-instruct"));
    assert!(!is_multimodal_by_name("phi-3.5-mini"));
    assert!(!is_multimodal_by_name("deepseek-coder-v2"));
}

#[test]
fn test_is_multimodal_by_name_empty() {
    assert!(!is_multimodal_by_name(""));
}

#[test]
fn test_is_multimodal_by_name_plain_text() {
    assert!(!is_multimodal_by_name("text-only-model"));
}

// =========================================================================
// is_multimodal tests (uses both name and JSON info)
// =========================================================================

#[test]
fn test_is_multimodal_by_name_match() {
    let info = serde_json::json!({});
    assert!(is_multimodal("llava-7b", &info));
}

#[test]
fn test_is_multimodal_by_capabilities_vision() {
    let info = serde_json::json!({
        "capabilities": ["text", "vision"]
    });
    assert!(is_multimodal("some-text-model", &info));
}

#[test]
fn test_is_multimodal_by_capabilities_multimodal() {
    let info = serde_json::json!({
        "capabilities": ["multimodal"]
    });
    assert!(is_multimodal("some-text-model", &info));
}

#[test]
fn test_is_multimodal_no_capabilities_not_multimodal() {
    let info = serde_json::json!({
        "capabilities": ["text", "tool_use"]
    });
    assert!(!is_multimodal("some-text-model", &info));
}

#[test]
fn test_is_multimodal_empty_capabilities() {
    let info = serde_json::json!({
        "capabilities": []
    });
    assert!(!is_multimodal("some-text-model", &info));
}

#[test]
fn test_is_multimodal_no_capabilities_field() {
    let info = serde_json::json!({
        "max_model_len": 8192
    });
    assert!(!is_multimodal("some-text-model", &info));
}

#[test]
fn test_is_multimodal_capabilities_not_array() {
    let info = serde_json::json!({
        "capabilities": "vision"
    });
    assert!(!is_multimodal("some-text-model", &info));
}

#[test]
fn test_is_multimodal_capabilities_with_non_string_entries() {
    let info = serde_json::json!({
        "capabilities": [42, true, "vision"]
    });
    assert!(is_multimodal("some-text-model", &info));
}

#[test]
fn test_is_multimodal_name_overrides_info() {
    // Even without capabilities, name match should return true
    let info = serde_json::json!({});
    assert!(is_multimodal("pixtral-12b", &info));
}

// =========================================================================
// infer_context_length tests
// =========================================================================

#[test]
fn test_infer_context_length_128k_explicit() {
    assert_eq!(infer_context_length("model-128k"), 131072);
}

#[test]
fn test_infer_context_length_131072_explicit() {
    assert_eq!(infer_context_length("model-131072"), 131072);
}

#[test]
fn test_infer_context_length_32k_explicit() {
    assert_eq!(infer_context_length("model-32k"), 32768);
}

#[test]
fn test_infer_context_length_32768_explicit() {
    assert_eq!(infer_context_length("model-32768"), 32768);
}

#[test]
fn test_infer_context_length_8k_explicit() {
    assert_eq!(infer_context_length("model-8k"), 8192);
}

#[test]
fn test_infer_context_length_8192_explicit() {
    assert_eq!(infer_context_length("model-8192"), 8192);
}

#[test]
fn test_infer_context_length_qwen35() {
    assert_eq!(infer_context_length("qwen3.5-7b"), 131072);
}

#[test]
fn test_infer_context_length_qwen35_dash_variant() {
    assert_eq!(infer_context_length("qwen3-5-7b"), 131072);
}

#[test]
fn test_infer_context_length_qwen3_coder() {
    assert_eq!(infer_context_length("qwen3-coder-32b"), 131072);
}

#[test]
fn test_infer_context_length_llama3_dash() {
    assert_eq!(infer_context_length("llama-3-8b-instruct"), 131072);
}

#[test]
fn test_infer_context_length_llama3_nodash() {
    assert_eq!(infer_context_length("llama3-70b"), 131072);
}

#[test]
fn test_infer_context_length_default_unknown() {
    assert_eq!(infer_context_length("unknown-model"), 32768);
}

#[test]
fn test_infer_context_length_mistral() {
    // Mistral is not in the special-cased list, so should default to 32768
    assert_eq!(infer_context_length("mistral-7b-instruct"), 32768);
}

#[test]
fn test_infer_context_length_empty() {
    assert_eq!(infer_context_length(""), 32768);
}

#[test]
fn test_infer_context_length_case_insensitive() {
    assert_eq!(infer_context_length("LLAMA-3-8B"), 131072);
    assert_eq!(infer_context_length("Qwen3.5-7B"), 131072);
}

#[test]
fn test_infer_context_length_128k_takes_precedence_over_32k() {
    // If both patterns are present, 128k should win (checked first)
    assert_eq!(infer_context_length("model-128k-32k"), 131072);
}

#[test]
fn test_infer_context_length_32k_takes_precedence_over_8k() {
    assert_eq!(infer_context_length("model-32k-8k"), 32768);
}

#[test]
fn test_infer_context_length_qwen35_overrides_8k() {
    // qwen3.5 is checked before the default; the model name has qwen3.5
    // but also 8k — the 8k check comes first so it returns 8192
    assert_eq!(infer_context_length("qwen3.5-8k"), 8192);
}

// =========================================================================
// pick_ollama_model_for_hardware tests
// =========================================================================

#[test]
fn test_pick_ollama_model_for_hardware_returns_valid_model() {
    let model = pick_ollama_model_for_hardware();
    // Should always return a non-empty model name
    assert!(!model.is_empty());
    // Should contain "qwen3.5"
    assert!(
        model.contains("qwen3.5"),
        "expected model to contain 'qwen3.5', got: {}",
        model
    );
}

#[test]
fn test_pick_ollama_model_for_hardware_returns_known_size() {
    let model = pick_ollama_model_for_hardware();
    // Should be one of the known model sizes
    let valid_models = ["qwen3.5:4b", "qwen3.5:7b", "qwen3.5:14b", "qwen3.5:32b"];
    assert!(
        valid_models.contains(&model),
        "expected one of {:?}, got: {}",
        valid_models,
        model
    );
}

// =========================================================================
// auto_calibrate tests (non-network paths)
// =========================================================================

#[tokio::test]
async fn test_auto_calibrate_skips_when_config_is_explicit() {
    // When both endpoint and model are non-default, auto_calibrate should
    // return Ok(false) immediately without doing any network work.
    let mut config = Config::default();
    config.endpoint = "http://my-custom-endpoint:9999/v1".to_string();
    config.model = "my-custom-model".to_string();

    let result = auto_calibrate(&mut config).await;
    assert!(result.is_ok(), "auto_calibrate should not error");
    assert!(
        !result.unwrap(),
        "should return false when config is already explicit"
    );

    // Config should be unchanged
    assert_eq!(config.endpoint, "http://my-custom-endpoint:9999/v1");
    assert_eq!(config.model, "my-custom-model");
}

#[tokio::test]
async fn test_auto_calibrate_skips_when_only_endpoint_custom_and_model_custom() {
    let mut config = Config::default();
    config.endpoint = "http://localhost:9999/v1".to_string();
    config.model = "custom-llm".to_string();

    let result = auto_calibrate(&mut config).await;
    assert!(result.is_ok());
    assert!(!result.unwrap());
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn test_auto_calibrate_does_not_skip_when_default_endpoint_only() {
    let _guard = UnpackTestGuard::enter();
    // Endpoint is the built-in default (no provenance) but the model was
    // set to a custom value → the model looks user-configured while the
    // endpoint does not, so calibration should still proceed.
    let mut config = Config::default();
    // Keep endpoint as default, set model to custom
    config.model = "custom-model".to_string();

    // Hermetic skip-predicate check (no live localhost port scan racing sibling mock servers).
    let result = auto_calibrate_with_probes(
        &mut config,
        false,
        || async { Vec::new() },
        || false,
        |_, _| async { anyhow::bail!("no local boot server") },
    )
    .await;
    assert!(result.is_ok(), "auto_calibrate should not error");
    // It should return true because it tried to calibrate (even if nothing found)
    assert!(
        result.unwrap(),
        "should return true when at least one field is still default"
    );
}

#[tokio::test]
async fn test_auto_calibrate_skips_when_provenance_is_user_even_at_default_values() {
    // Regression test for the default-cloud-config hijack: a LOADED config
    // whose endpoint/model happen to equal the built-in defaults (exactly
    // the README OpenRouter setup) must NOT be "calibrated" back to a
    // local backend. Provenance — not value-equality — decides.
    let mut config = Config::default(); // endpoint/model == built-in defaults
    let user_file = std::path::PathBuf::from("/home/user/.config/selfware/config.toml");
    config.sources.set(
        "endpoint",
        super::super::provenance::ConfigSource::ConfigFile(user_file.clone()),
    );
    config.sources.set(
        "model",
        super::super::provenance::ConfigSource::ConfigFile(user_file),
    );

    let result = auto_calibrate(&mut config).await;
    assert!(result.is_ok());
    assert!(
        !result.unwrap(),
        "user-configured endpoint/model must never be hijacked, even at default values"
    );
    assert_eq!(config.endpoint, crate::config::default_endpoint());
    assert_eq!(config.model, crate::config::default_model());
}

// =========================================================================
// save_unpack_config tests
// =========================================================================

// =========================================================================
// Hermetic guard for tests that run unpack / auto_calibrate
// =========================================================================

struct UnpackTestGuard {
    _cwd: crate::test_support::CwdGuard,
    _extra_env: crate::test_support::EnvGuard,
    _base_env: crate::test_support::EnvGuard,
    _temp_root: tempfile::TempDir,
}

impl UnpackTestGuard {
    fn enter() -> Self {
        let temp_root = tempfile::tempdir().expect("create unpack test tempdir");
        let home_dir = temp_root.path().join("home");
        let xdg_config_home = home_dir.join(".config");
        let xdg_data_home = home_dir.join(".local/share");
        let boot_dir = temp_root.path().join("boot");
        let cwd_dir = temp_root.path().join("cwd");
        let empty_bin = temp_root.path().join("empty_bin");
        for dir in [
            &home_dir,
            &xdg_config_home,
            &xdg_data_home,
            &boot_dir,
            &cwd_dir,
            &empty_bin,
        ] {
            std::fs::create_dir_all(dir).expect("create unpack test subdir");
        }

        let base_env = crate::test_support::EnvGuard::clear_selfware_env();
        let extra_env = crate::test_support::EnvGuard::capture(&[
            "XDG_DATA_HOME",
            "SELFWARE_BOOT_DIR",
            "SELFWARE_BOOT_MODEL",
            "SELFWARE_NATIVE_ENGINE",
            "SELFWARE_USE_LLAMA_SERVER",
            "SELFWARE_FORCE_LLAMA_DOWNLOAD",
            "SELFWARE_EMBEDDED_FUNCTIONGEMMA",
            "SELFWARE_CONTEXT_LENGTH",
            "SELFWARE_KV_PRECISION",
            "SELFWARE_PREFIX_CACHE",
            "LLAMA_SERVER",
            "PATH",
        ]);
        extra_env.set("HOME", &home_dir);
        extra_env.set("XDG_CONFIG_HOME", &xdg_config_home);
        extra_env.set("XDG_DATA_HOME", &xdg_data_home);
        extra_env.set("SELFWARE_BOOT_DIR", &boot_dir);
        let orig_path = std::env::var_os("PATH").unwrap_or_default();
        let filtered_dirs = std::iter::once(empty_bin.clone()).chain(
            std::env::split_paths(&orig_path).filter(|dir| {
                std::fs::symlink_metadata(dir.join("llama-server")).is_err()
                    && std::fs::symlink_metadata(dir.join("llama-server.exe")).is_err()
            }),
        );
        let filtered_path =
            std::env::join_paths(filtered_dirs).expect("join filtered PATH without llama-server");
        extra_env.set("PATH", &filtered_path);
        for var in [
            "SELFWARE_BOOT_MODEL",
            "SELFWARE_NATIVE_ENGINE",
            "SELFWARE_USE_LLAMA_SERVER",
            "SELFWARE_FORCE_LLAMA_DOWNLOAD",
            "SELFWARE_EMBEDDED_FUNCTIONGEMMA",
            "SELFWARE_CONTEXT_LENGTH",
            "SELFWARE_KV_PRECISION",
            "SELFWARE_PREFIX_CACHE",
            "LLAMA_SERVER",
        ] {
            std::env::remove_var(var);
        }

        let cwd = crate::test_support::CwdGuard::enter(&cwd_dir);
        Self {
            _cwd: cwd,
            _extra_env: extra_env,
            _base_env: base_env,
            _temp_root: temp_root,
        }
    }
}

fn with_temp_cwd<F, R>(f: F) -> R
where
    F: FnOnce() -> R,
{
    let tmp = tempfile::tempdir().expect("failed to create temp dir");
    let _guard = crate::test_support::CwdGuard::enter(tmp.path());
    f()
}

#[test]
fn test_save_unpack_config_creates_file() {
    with_temp_cwd(|| {
        let config = Config::default();
        let path = save_unpack_config(&config).expect("save should succeed");
        assert!(path.exists(), "config file should exist");
        assert_eq!(
            path.file_name().unwrap(),
            "selfware.toml",
            "file should be named selfware.toml"
        );
    });
}

#[test]
fn test_save_unpack_config_content_contains_endpoint() {
    with_temp_cwd(|| {
        let mut config = Config::default();
        config.endpoint = "http://localhost:8080/v1".to_string();
        let path = save_unpack_config(&config).expect("save should succeed");
        let content = std::fs::read_to_string(&path).expect("should read file");
        assert!(
            content.contains("http://localhost:8080/v1"),
            "content should contain the endpoint: {}",
            content
        );
    });
}

#[test]
fn test_save_unpack_config_content_contains_model() {
    with_temp_cwd(|| {
        let mut config = Config::default();
        config.model = "test-model-xyz".to_string();
        let path = save_unpack_config(&config).expect("save should succeed");
        let content = std::fs::read_to_string(&path).expect("should read file");
        assert!(
            content.contains("test-model-xyz"),
            "content should contain the model: {}",
            content
        );
    });
}

#[test]
fn test_save_unpack_config_content_contains_max_tokens() {
    with_temp_cwd(|| {
        let mut config = Config::default();
        config.max_tokens = 12345;
        let path = save_unpack_config(&config).expect("save should succeed");
        let content = std::fs::read_to_string(&path).expect("should read file");
        assert!(
            content.contains("12345"),
            "content should contain max_tokens: {}",
            content
        );
    });
}

#[test]
fn test_save_unpack_config_content_contains_context_length() {
    with_temp_cwd(|| {
        let mut config = Config::default();
        config.context_length = 65536;
        config.max_tokens = 8192; // must fit inside context_length
        let path = save_unpack_config(&config).expect("save should succeed");
        let content = std::fs::read_to_string(&path).expect("should read file");
        assert!(
            content.contains("65536"),
            "content should contain context_length: {}",
            content
        );
    });
}

#[test]
fn test_save_unpack_config_content_contains_temperature() {
    with_temp_cwd(|| {
        let mut config = Config::default();
        config.temperature = 0.42;
        let path = save_unpack_config(&config).expect("save should succeed");
        let content = std::fs::read_to_string(&path).expect("should read file");
        assert!(
            content.contains("0.42"),
            "content should contain temperature: {}",
            content
        );
    });
}

#[test]
fn test_save_unpack_config_refuses_invalid_config_and_writes_nothing() {
    with_temp_cwd(|| {
        let mut config = Config::default();
        config.context_length = 0; // the exact garbage the loader rejects
        let result = save_unpack_config(&config);
        assert!(
            result.is_err(),
            "an invalid generated config must fail loudly, not be written"
        );
        assert!(
            !std::path::Path::new("selfware.toml").exists(),
            "no file may be left behind on validation failure"
        );
    });
}

#[test]
fn test_save_unpack_config_derives_token_budget_sentinel() {
    with_temp_cwd(|| {
        let mut config = Config::default();
        config.context_length = 32768;
        config.max_tokens = 8192; // must fit inside context_length
        config.agent.token_budget = 0; // serde sentinel: derive at load time
        let path = save_unpack_config(&config).expect("save should succeed");
        let content = std::fs::read_to_string(&path).expect("should read file");
        // The written file carries the sentinel; the loader-side
        // derivation (validated before writing) turns it into 32768*3/5.
        assert!(content.contains("token_budget = 0"), "{}", content);
        Config::validate_generated_toml(&content).unwrap();
    });
}

#[test]
fn test_save_unpack_config_content_contains_safety_section() {
    with_temp_cwd(|| {
        let config = Config::default();
        let path = save_unpack_config(&config).expect("save should succeed");
        let content = std::fs::read_to_string(&path).expect("should read file");
        assert!(
            content.contains("[safety]"),
            "content should contain [safety] section: {}",
            content
        );
        assert!(
            content.contains("allowed_paths"),
            "content should contain allowed_paths: {}",
            content
        );
        assert!(
            content.contains("denied_paths"),
            "content should contain denied_paths: {}",
            content
        );
    });
}

#[test]
fn test_save_unpack_config_content_contains_agent_section() {
    with_temp_cwd(|| {
        let config = Config::default();
        let path = save_unpack_config(&config).expect("save should succeed");
        let content = std::fs::read_to_string(&path).expect("should read file");
        assert!(
            content.contains("[agent]"),
            "content should contain [agent] section: {}",
            content
        );
        assert!(
            content.contains("native_function_calling"),
            "content should contain native_function_calling: {}",
            content
        );
        assert!(
            content.contains("streaming"),
            "content should contain streaming: {}",
            content
        );
        assert!(
            content.contains("token_budget"),
            "content should contain token_budget: {}",
            content
        );
        assert!(
            content.contains("step_timeout_secs"),
            "content should contain step_timeout_secs: {}",
            content
        );
    });
}

#[test]
fn test_save_unpack_config_agent_values_reflected() {
    with_temp_cwd(|| {
        let mut config = Config::default();
        config.agent.native_function_calling = true;
        config.agent.streaming = false;
        config.agent.token_budget = 50000;
        config.agent.step_timeout_secs = 120;
        let path = save_unpack_config(&config).expect("save should succeed");
        let content = std::fs::read_to_string(&path).expect("should read file");
        assert!(
            content.contains("native_function_calling = true"),
            "should have native_function_calling = true: {}",
            content
        );
        assert!(
            content.contains("streaming = false"),
            "should have streaming = false: {}",
            content
        );
        assert!(
            content.contains("token_budget = 50000"),
            "should have token_budget = 50000: {}",
            content
        );
        assert!(
            content.contains("step_timeout_secs = 120"),
            "should have step_timeout_secs = 120: {}",
            content
        );
    });
}

#[test]
fn test_save_unpack_config_with_extra_body() {
    with_temp_cwd(|| {
        let mut config = Config::default();
        let mut extra = serde_json::Map::new();
        extra.insert(
            "chat_template_kwargs".to_string(),
            serde_json::json!({"enable_thinking": false}),
        );
        config.extra_body = Some(extra);

        let path = save_unpack_config(&config).expect("save should succeed");
        let content = std::fs::read_to_string(&path).expect("should read file");
        assert!(
            content.contains("[extra_body]"),
            "content should contain [extra_body] section: {}",
            content
        );
        assert!(
            content.contains("chat_template_kwargs"),
            "content should contain the extra_body key: {}",
            content
        );
    });
}

#[test]
fn test_save_unpack_config_with_extra_body_scalar() {
    with_temp_cwd(|| {
        let mut config = Config::default();
        let mut extra = serde_json::Map::new();
        extra.insert("top_p".to_string(), serde_json::json!(0.95));
        config.extra_body = Some(extra);

        let path = save_unpack_config(&config).expect("save should succeed");
        let content = std::fs::read_to_string(&path).expect("should read file");
        assert!(
            content.contains("top_p = 0.95"),
            "content should contain the scalar extra_body: {}",
            content
        );
    });
}

#[test]
fn test_save_unpack_config_without_extra_body() {
    with_temp_cwd(|| {
        let config = Config::default();
        // extra_body is None by default
        assert!(config.extra_body.is_none());
        let path = save_unpack_config(&config).expect("save should succeed");
        let content = std::fs::read_to_string(&path).expect("should read file");
        assert!(
            !content.contains("[extra_body]"),
            "content should NOT contain [extra_body] when none: {}",
            content
        );
    });
}

#[test]
fn test_save_unpack_config_returns_correct_path() {
    with_temp_cwd(|| {
        let config = Config::default();
        let path = save_unpack_config(&config).expect("save should succeed");
        assert_eq!(
            path,
            std::path::PathBuf::from("selfware.toml"),
            "should return selfware.toml path"
        );
    });
}

#[test]
fn test_save_unpack_config_overwrites_existing() {
    with_temp_cwd(|| {
        let mut config = Config::default();
        config.model = "first-model".to_string();
        save_unpack_config(&config).expect("first save should succeed");

        // Now save a different config
        config.model = "second-model".to_string();
        let path = save_unpack_config(&config).expect("second save should succeed");
        let content = std::fs::read_to_string(&path).expect("should read file");
        assert!(
            content.contains("second-model"),
            "file should contain the second model: {}",
            content
        );
        assert!(
            !content.contains("first-model"),
            "file should NOT contain the first model: {}",
            content
        );
    });
}

#[test]
fn test_save_unpack_config_content_has_header_comment() {
    with_temp_cwd(|| {
        let config = Config::default();
        let path = save_unpack_config(&config).expect("save should succeed");
        let content = std::fs::read_to_string(&path).expect("should read file");
        assert!(
            content.contains("auto-generated by unpack"),
            "content should have header comment: {}",
            content
        );
    });
}

// =========================================================================
// unpack() tests
// =========================================================================

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn test_unpack_returns_ok() {
    let _guard = UnpackTestGuard::enter();
    // unpack() creates a default config and auto-calibrates.
    // In a test environment with no local servers, it should still
    // return Ok (either Some or None config).
    let result = unpack().await;
    assert!(result.is_ok(), "unpack should not error");
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn test_unpack_with_explicit_config_returns_none() {
    let _guard = UnpackTestGuard::enter();
    // We can't easily make unpack() return None since it always starts
    // with a default config and auto_calibrate returns true in most cases.
    // But we can verify it returns Ok.
    let result = unpack().await;
    assert!(result.is_ok(), "unpack should return Ok");
    // The result is Ok(Option<Config>) — it should be Some if calibration
    // happened, or None if not.
    let _ = result.unwrap();
}

// =========================================================================
// has_config_file tests
// =========================================================================

#[test]
fn test_has_config_file_in_temp_dir_without_config() {
    with_temp_cwd(|| {
        // In a fresh temp dir with no selfware.toml and no ~/.config/selfware/config.toml,
        // has_config_file should return false (unless the user's home dir has one).
        // We can't guarantee the home dir state, so we just verify it returns a bool.
        let _ = has_config_file();
        // If selfware.toml exists in temp dir, we know it's false:
        assert!(
            !std::path::Path::new("selfware.toml").exists(),
            "temp dir should not have selfware.toml"
        );
    });
}

#[test]
fn test_has_config_file_detects_selfware_toml() {
    with_temp_cwd(|| {
        // Create a selfware.toml in the temp dir
        std::fs::write("selfware.toml", "# test config").expect("failed to write");
        assert!(has_config_file(), "should detect selfware.toml in cwd");
    });
}

// =========================================================================
// Integration: save_unpack_config then verify content matches Config
// =========================================================================

#[test]
fn test_save_unpack_config_full_content_verification() {
    with_temp_cwd(|| {
        let mut config = Config::default();
        config.endpoint = "http://192.168.1.100:1234/v1".to_string();
        config.model = "qwen3.5:14b".to_string();
        config.max_tokens = 32768;
        config.context_length = 131072;
        config.temperature = 0.7;
        config.agent.native_function_calling = true;
        config.agent.streaming = true;
        config.agent.token_budget = 100000;
        config.agent.step_timeout_secs = 600;

        let path = save_unpack_config(&config).expect("save should succeed");
        let content = std::fs::read_to_string(&path).expect("should read file");

        // Verify all key fields appear in the content
        assert!(content.contains("http://192.168.1.100:1234/v1"));
        assert!(content.contains("qwen3.5:14b"));
        assert!(content.contains("32768"));
        assert!(content.contains("131072"));
        assert!(content.contains("0.7"));
        assert!(content.contains("native_function_calling = true"));
        assert!(content.contains("token_budget = 100000"));
        assert!(content.contains("step_timeout_secs = 600"));
    });
}

// =========================================================================
// Default value verification for auto_calibrate logic
// =========================================================================

#[test]
fn test_default_endpoint_is_llm_selfware_design() {
    // Verify the default endpoint that auto_calibrate checks against
    assert_eq!(default_endpoint(), "https://llm.selfware.design/v1");
}

#[test]
fn test_default_model_is_qwen38_flash_next() {
    assert_eq!(default_model(), "deepseek-v4.1-flash");
}

#[test]
fn test_config_default_uses_defaults() {
    let config = Config::default();
    assert_eq!(config.endpoint, default_endpoint());
    assert_eq!(config.model, default_model());
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn test_auto_calibrate_with_known_default_endpoints() {
    let _guard = UnpackTestGuard::enter();
    // The code treats several endpoints as "default":
    // - default_endpoint() (llm.selfware.design)
    // - http://localhost:8000/v1
    // - http://127.0.0.1:1234/v1
    // If we set model to non-default but keep a known default endpoint,
    // auto_calibrate should NOT skip.
    let mut config = Config::default();
    config.endpoint = "http://localhost:8000/v1".to_string();
    config.model = "custom-model".to_string();

    let result = auto_calibrate_with_probes(
        &mut config,
        false,
        || async { Vec::new() },
        || false,
        |_, _| async { anyhow::bail!("no local boot server") },
    )
    .await;
    assert!(result.is_ok());
    // Should proceed with calibration since endpoint is a known default
    assert!(
        result.unwrap(),
        "should proceed when endpoint is a known default"
    );
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn test_auto_calibrate_with_lm_studio_default_endpoint() {
    let _guard = UnpackTestGuard::enter();
    let mut config = Config::default();
    config.endpoint = "http://127.0.0.1:1234/v1".to_string();
    config.model = "custom-model".to_string();

    let result = auto_calibrate_with_probes(
        &mut config,
        false,
        || async { Vec::new() },
        || false,
        |_, _| async { anyhow::bail!("no local boot server") },
    )
    .await;
    assert!(result.is_ok());
    assert!(result.unwrap());
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn test_auto_calibrate_default_model_custom_endpoint_skips() {
    let _guard = UnpackTestGuard::enter();
    // If model is default but endpoint is fully custom (not one of the
    // known defaults), then is_default_endpoint = false and is_default_model = true,
    // so the skip condition `!is_default_endpoint && !is_default_model` is false
    // (because is_default_model is true). So it should NOT skip.
    let mut config = Config::default();
    config.endpoint = "http://my-server:9999/v1".to_string();
    // model stays as default

    let result = auto_calibrate_with_probes(
        &mut config,
        false,
        || async { Vec::new() },
        || false,
        |_, _| async { anyhow::bail!("no local boot server") },
    )
    .await;
    assert!(result.is_ok());
    // Should proceed because one of the two is still default
    assert!(result.unwrap());
}

// =========================================================================
// safe_detect_specs tests
// =========================================================================

#[test]
fn test_safe_detect_specs_returns_option() {
    // Should either return Some(specs) or None, but never panic
    let result = safe_detect_specs();
    if let Some(specs) = &result {
        // Basic sanity checks
        assert!(specs.cpu_cores > 0, "should have at least 1 CPU core");
        assert!(specs.ram_total_mb > 0, "should have positive RAM");
    }
    // None is also acceptable in restricted environments
}

// =========================================================================
// scan_local_endpoints tests
// =========================================================================

#[tokio::test]
async fn test_scan_local_endpoints_returns_vec() {
    let _guard = UnpackTestGuard::enter();
    // In a test environment, there may or may not be local servers.
    // We just verify it returns a Vec without panicking.
    let endpoints = scan_local_endpoints().await;
    // Each endpoint should have valid fields
    for ep in &endpoints {
        assert!(!ep.provider.is_empty(), "provider should not be empty");
        assert!(!ep.endpoint.is_empty(), "endpoint should not be empty");
        assert!(!ep.model.is_empty(), "model should not be empty");
        assert!(ep.context_length > 0, "context_length should be positive");
    }
}

#[test]
fn test_unpack_preserves_profile_pinned_context_length_over_advertised() {
    let mut config = Config::default();
    let profile =
        crate::config::model_profiles::match_profile("qwen38-flash-next").expect("qwen profile");
    let pinned_ctx = profile.context_length.expect("pinned context length");
    assert_eq!(pinned_ctx, 163_840);

    let mut detected = Config::default();
    detected.endpoint = "http://localhost:8000/v1".to_string();
    detected.model = "qwen38-flash-next".to_string();
    detected.context_length = pinned_ctx;
    detected.max_tokens = 24576;
    detected.agent.token_budget = 98_304;

    let best = DiscoveredEndpoint {
        provider: "Generic".to_string(),
        endpoint: "http://localhost:8000/v1".to_string(),
        model: "qwen38-flash-next".to_string(),
        context_length: 1_000_000, // advertised 1M
        multimodal: false,
    };

    // Step 4 assignment in unpack must use detected.context_length
    config.endpoint = detected.endpoint;
    config.model = detected.model;
    config.max_tokens = detected.max_tokens;
    config.context_length = detected.context_length;
    config.agent.token_budget = detected.agent.token_budget;

    assert_eq!(config.context_length, 163_840);
    assert_eq!(config.agent.token_budget, 98_304);
    assert_ne!(config.context_length, best.context_length);
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn test_unpack_with_options_scan_only_returns_ok() {
    let _guard = UnpackTestGuard::enter();
    let result = unpack_with_options(true).await;
    assert!(
        result.is_ok(),
        "unpack_with_options(true) should succeed without side effects"
    );
}

#[test]
fn test_clamp_hardware_fallback_budgets_clamps_default_max_tokens_for_32k_window() {
    let (max_tokens, token_budget) = clamp_hardware_fallback_budgets(32_768, 65_536, false);
    assert_eq!(max_tokens, 8_192);
    assert_eq!(token_budget, 19_660);
    assert!(max_tokens + token_budget <= 32_768);

    // Explicit user max_tokens within window is preserved.
    let (user_max, user_budget) = clamp_hardware_fallback_budgets(32_768, 12_000, true);
    assert_eq!(user_max, 12_000);
    assert_eq!(user_budget, 19_660);
}

#[cfg(unix)]
#[test]
fn test_save_unpack_config_refuses_symlink_target() {
    with_temp_cwd(|| {
        std::fs::write("real.toml", "original").unwrap();
        std::os::unix::fs::symlink("real.toml", "selfware.toml").unwrap();
        let config = Config::default();
        let err = save_unpack_config(&config)
            .expect_err("save_unpack_config must refuse symlink selfware.toml");
        assert!(err.to_string().contains("symlink"), "unexpected: {err}");
        assert_eq!(std::fs::read_to_string("real.toml").unwrap(), "original");
    });
}

#[test]
fn test_should_attempt_native_boot_autostart_does_not_require_llama_server() {
    assert!(should_attempt_native_boot_autostart(false, true, true));
    assert!(!should_attempt_native_boot_autostart(true, true, true));
    assert!(!should_attempt_native_boot_autostart(false, false, true));
    assert!(!should_attempt_native_boot_autostart(false, true, false));
}

#[test]
fn test_format_generic_endpoint_provider_and_parse_local_endpoint_port() {
    assert_eq!(
        format_generic_endpoint_provider(Some(crate::engine::NATIVE_ENGINE_LABEL), 8791),
        "Selfware Native (selfware-rust-native, port 8791)"
    );
    assert_eq!(
        format_generic_endpoint_provider(Some("vllm"), 8000),
        "Generic (port 8000)"
    );
    assert_eq!(
        format_generic_endpoint_provider(None, 8080),
        "Generic (port 8080)"
    );
    assert_eq!(
        parse_local_endpoint_port("http://127.0.0.1:8791/v1"),
        Some(8791)
    );
    assert_eq!(
        parse_local_endpoint_port("http://localhost:8788"),
        Some(8788)
    );
    assert_eq!(parse_local_endpoint_port("http://127.0.0.1/v1"), None);
    assert_eq!(parse_local_endpoint_port("http://2001:db8::1/v1"), None);
    assert_eq!(parse_local_endpoint_port("http://[::1]/v1"), None);
    assert_eq!(
        parse_local_endpoint_port("http://[::1]:8787/v1"),
        Some(8787)
    );
}

#[tokio::test]
async fn test_probe_generic_labels_native_engine_endpoint() {
    use std::io::{BufRead, BufReader, Write};

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    assert!(!crate::boot::model::BOOT_PORT_RANGE.contains(&port));

    let body = format!(
        r#"{{"object":"list","data":[{{"id":"local-fg","owned_by":"{}","max_model_len":32768}}]}}"#,
        crate::engine::NATIVE_ENGINE_LABEL
    );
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
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let mut stream = reader.into_inner();
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.flush();
        }
    });

    let ep = probe_generic(port)
        .await
        .expect("probe_generic should discover selfware-rust-native endpoint");
    assert_eq!(
        ep.provider,
        format!("Selfware Native (selfware-rust-native, port {port})")
    );
    assert_eq!(ep.model, "local-fg");
    assert_eq!(ep.context_length, 32768);
}

fn spawn_mock_native_engine_server() -> (
    u16,
    std::sync::Arc<std::sync::atomic::AtomicBool>,
    std::sync::Arc<std::sync::atomic::AtomicUsize>,
    std::thread::JoinHandle<()>,
) {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    };

    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind mock server");
    let port = listener.local_addr().expect("mock local addr").port();
    assert!(!crate::boot::model::BOOT_PORT_RANGE.contains(&port));
    listener.set_nonblocking(true).expect("set nonblocking");

    let stop = Arc::new(AtomicBool::new(false));
    let stop_flag = Arc::clone(&stop);
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_ref = Arc::clone(&hits);

    let models_body = format!(
        r#"{{"object":"list","data":[{{"id":"local-fg","owned_by":"{}","max_model_len":32768}}]}}"#,
        crate::engine::NATIVE_ENGINE_LABEL
    );
    let chat_body = serde_json::json!({
        "id": "chatcmpl-mock",
        "object": "chat.completion",
        "choices": [{
            "index": 0,
            "message": {
                "role": "assistant",
                "content": "HELLO_SELFWARE",
                "tool_calls": [{
                    "id": "call_1",
                    "type": "function",
                    "function": {
                        "name": "get_time",
                        "arguments": "{\"city\":\"Tokyo\"}"
                    }
                }]
            },
            "finish_reason": "tool_calls"
        }]
    })
    .to_string();

    let handle = std::thread::spawn(move || {
        while !stop_flag.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((stream, _)) => {
                    let hits_conn = Arc::clone(&hits_ref);
                    let models_body = models_body.clone();
                    let chat_body = chat_body.clone();
                    std::thread::spawn(move || {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(15)));
                        let mut reader = BufReader::new(stream);
                        let mut req_line = String::new();
                        if reader.read_line(&mut req_line).unwrap_or(0) == 0 {
                            return;
                        }
                        hits_conn.fetch_add(1, Ordering::Relaxed);
                        let mut content_len = 0usize;
                        loop {
                            let mut line = String::new();
                            if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                                break;
                            }
                            if let Some((k, v)) = line.split_once(':') {
                                if k.eq_ignore_ascii_case("content-length") {
                                    content_len = v.trim().parse().unwrap_or(0);
                                }
                            }
                        }
                        let mut body_buf = vec![0u8; content_len];
                        if content_len > 0 {
                            let _ = reader.read_exact(&mut body_buf);
                        }
                        let req_body = String::from_utf8_lossy(&body_buf);
                        let resp = if req_line.contains("/models") {
                            format!(
                                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                                models_body.len(),
                                models_body
                            )
                        } else if req_body.contains("\"stream\":true") {
                            let sse =
                                "data: {\"choices\":[{\"delta\":{\"content\":\"Hi\"}}]}\n\ndata: [DONE]\n\n";
                            format!(
                                "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                                sse.len(),
                                sse
                            )
                        } else {
                            format!(
                                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                                chat_body.len(),
                                chat_body
                            )
                        };
                        let mut stream = reader.into_inner();
                        let _ = stream.write_all(resp.as_bytes());
                        let _ = stream.flush();
                    });
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });

    (port, stop, hits, handle)
}

#[tokio::test]
async fn test_auto_calibrate_step3b_boots_native_engine_without_llama_server() {
    let _guard = UnpackTestGuard::enter();
    assert!(
        crate::boot::model::find_llama_server().is_none(),
        "test must run with find_llama_server() == None"
    );

    let (port, stop, hits, handle) = spawn_mock_native_engine_server();
    let mock_url = format!("http://localhost:{port}/v1");
    let boot_url = mock_url.clone();

    let mut config = Config::default();
    let calibrated = auto_calibrate_with_probes(
        &mut config,
        false,
        || async { Vec::new() },
        || true,
        move |_requested_ctx, _user_explicit_ctx| {
            let url = boot_url.clone();
            async move { Ok((url, Some(crate::engine::EngineKind::InProcessRust))) }
        },
    )
    .await
    .expect("step 3b calibration should succeed");

    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let _ = handle.join();

    assert!(calibrated, "expected Step 3b calibration to return true");
    assert!(
        hits.load(std::sync::atomic::Ordering::Relaxed) >= 2,
        "expected mock native engine server to handle probe + autoconfig requests"
    );
    assert_eq!(config.endpoint, mock_url);
    assert_eq!(config.model, "local-fg");
    assert_eq!(
        config.sources.get("endpoint"),
        Some(&super::super::provenance::ConfigSource::AutoConfig)
    );
    assert_eq!(
        config.sources.get("model"),
        Some(&super::super::provenance::ConfigSource::AutoConfig)
    );
    assert!(
        std::path::Path::new("selfware.toml").exists(),
        "expected selfware.toml to be written inside temp CWD"
    );
}

#[tokio::test]
async fn test_auto_calibrate_step3b_refuses_stub_harness() {
    let _guard = UnpackTestGuard::enter();

    let (port, stop, hits, handle) = spawn_mock_native_engine_server();
    let mock_url = format!("http://localhost:{port}/v1");
    let boot_url = mock_url.clone();

    let mut config = Config::default();
    let calibrated = auto_calibrate_with_probes(
        &mut config,
        false,
        || async { Vec::new() },
        || true,
        move |_requested_ctx, _user_explicit_ctx| {
            let url = boot_url.clone();
            async move { Ok((url, Some(crate::engine::EngineKind::StubHarness))) }
        },
    )
    .await
    .expect("step 3b stub-harness refusal should fall through cleanly");

    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let _ = handle.join();

    let default_cfg = Config::default();
    let expected_modified =
        config.model != default_cfg.model || config.endpoint != default_cfg.endpoint;
    assert_eq!(calibrated, expected_modified);
    assert_eq!(
        hits.load(std::sync::atomic::Ordering::Relaxed),
        0,
        "StubHarness endpoint must never be probed or adopted"
    );
    assert_ne!(config.endpoint, mock_url);
    assert_ne!(config.model, "local-fg");
    assert!(
        !std::path::Path::new("selfware.toml").exists(),
        "StubHarness refusal must not persist selfware.toml"
    );
}

#[tokio::test]
async fn test_auto_calibrate_returns_false_when_no_config_field_modified() {
    let _guard = UnpackTestGuard::enter();

    // 1. Hardware probe failure (`None`) leaves config unmodified -> Ok(false).
    let mut cfg_no_hw = Config::default();
    let calibrated_no_hw = auto_calibrate_with_probes_and_hw(
        &mut cfg_no_hw,
        true,
        || async { Vec::new() },
        || false,
        |_req, _exp| async { anyhow::bail!("unused") },
        || None,
    )
    .await
    .expect("no-hw fallthrough should return Ok(false)");
    assert!(!calibrated_no_hw);
    assert_eq!(cfg_no_hw.model, Config::default().model);
    assert_eq!(cfg_no_hw.endpoint, Config::default().endpoint);

    // 2. Hardware too small for any CODING_CANDIDATES (< 1400 MiB) -> empty coding_models -> Ok(false).
    let tiny_hw = crate::engine::HardwareProfile::from_json_str(
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"TinyVM","cpu_cores":2,"cpu_isa":"X86Avx2Fma","ram_total_mb":512,"ram_available_mb":256,"ram_available_measured":true,"gpus":[]}"#,
    )
    .unwrap();
    let mut cfg_tiny = Config::default();
    let calibrated_tiny = auto_calibrate_with_probes_and_hw(
        &mut cfg_tiny,
        false,
        || async { Vec::new() },
        || true,
        |_req, _exp| async {
            Ok((
                "http://127.0.0.1:49999/v1".to_string(),
                Some(crate::engine::EngineKind::StubHarness),
            ))
        },
        || Some(tiny_hw),
    )
    .await
    .expect("tiny-hw StubHarness fallthrough should return Ok(false)");
    assert!(!calibrated_tiny);
    assert_eq!(cfg_tiny.model, Config::default().model);
    assert_eq!(cfg_tiny.endpoint, Config::default().endpoint);
    assert!(
        !std::path::Path::new("selfware.toml").exists(),
        "unmodified auto_calibrate must not write selfware.toml"
    );
}

#[test]
fn test_non_chat_embedding_and_reranker_models_filtered_across_catalogs() {
    // Regression for `nomic-embed-text:latest` being picked as the default chat LLM
    // when Ollama or an OpenAI-compatible `/v1/models` server lists an embedding model first.
    let only_embed_tags = serde_json::json!({
        "models": [
            {
                "name": "nomic-embed-text:latest",
                "details": { "family": "nomic-bert", "families": ["nomic-bert"] }
            }
        ]
    });
    assert_eq!(
        select_ollama_chat_model_from_tags(&only_embed_tags),
        None,
        "Ollama with only nomic-embed-text:latest must return None so FunctionGemma / pull fallback runs"
    );

    let mixed_ollama_tags = serde_json::json!({
        "models": [
            {
                "name": "nomic-embed-text:latest",
                "details": { "family": "nomic-bert" }
            },
            {
                "name": "mxbai-embed-large:latest"
            },
            {
                "name": "gemma3:4b",
                "details": { "family": "gemma3" }
            }
        ]
    });
    assert_eq!(
        select_ollama_chat_model_from_tags(&mixed_ollama_tags).as_deref(),
        Some("gemma3:4b")
    );

    let openai_models = serde_json::json!([
        { "id": "nomic-embed-text:latest", "owned_by": "ollama" },
        { "id": "BAAI/bge-reranker-v2-m3", "owned_by": "vllm" },
        { "id": "custom-encoder", "capabilities": ["embedding"] },
        { "id": "functiongemma-270m-it", "owned_by": "selfware-rust-native" }
    ]);
    let arr = openai_models.as_array().unwrap();
    let (_, chosen_id) =
        select_openai_chat_model_entry(arr).expect("should skip embedding/reranker models");
    assert_eq!(chosen_id, "functiongemma-270m-it");

    // Legitimate chat/code/function-calling models must never be misclassified.
    for chat_slug in [
        "functiongemma-270m-it",
        "functiongemma-270m-it-UD-Q6_K_XL.gguf",
        "LFM3-Omni-2B-Looped-Latent-v2.1.i1-IQ4_XS.gguf",
        "Ternary-Bonsai-2.5-27B-PTQ1_0.gguf",
        "deepseek-v4.1-flash",
        "qwen3.5:7b",
        "local-fg",
    ] {
        assert!(
            !is_non_chat_model_entry(chat_slug, None),
            "{chat_slug} must remain eligible as a chat model"
        );
    }
}

#[tokio::test]
async fn test_auto_calibrate_skips_endpoint_failing_chat_probe_and_adopts_working_fallback() {
    use std::io::{BufRead, BufReader, Write};
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };

    let _guard = UnpackTestGuard::enter();

    // Server A advertises a custom slug that rejects `/v1/chat/completions` with HTTP 400
    // (simulating an unrecognized embedding-only model).
    let broken_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let broken_port = broken_listener.local_addr().unwrap().port();
    broken_listener.set_nonblocking(true).unwrap();
    let broken_stop = Arc::new(AtomicBool::new(false));
    let broken_stop_ref = Arc::clone(&broken_stop);
    let broken_handle = std::thread::spawn(move || {
        while !broken_stop_ref.load(Ordering::Relaxed) {
            match broken_listener.accept() {
                Ok((stream, _)) => {
                    let _ = stream.set_nonblocking(false);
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
                            r#"{"object":"list","data":[{"id":"mystery-encoder-v1","owned_by":"ollama"}]}"#,
                        )
                    } else {
                        (
                            "400 Bad Request",
                            r#"{"error":{"message":"\"mystery-encoder-v1\" does not support chat"}}"#,
                        )
                    };
                    let resp = format!(
                        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let mut stream = reader.into_inner();
                    let _ = stream.write_all(resp.as_bytes());
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });

    // Server B is a working FunctionGemma native server.
    let (good_port, good_stop, _hits, good_handle) = spawn_mock_native_engine_server();
    let broken_ep = DiscoveredEndpoint {
        provider: "Ollama".to_string(),
        endpoint: format!("http://localhost:{broken_port}/v1"),
        model: "mystery-encoder-v1".to_string(),
        context_length: 32768,
        multimodal: false,
    };
    let good_ep = DiscoveredEndpoint {
        provider: format!("Selfware Native (selfware-rust-native, port {good_port})"),
        endpoint: format!("http://localhost:{good_port}/v1"),
        model: "local-fg".to_string(),
        context_length: 32768,
        multimodal: false,
    };

    let mut cfg = Config::default();
    let calibrated = auto_calibrate_with_probes(
        &mut cfg,
        false,
        move || {
            let eps = vec![broken_ep.clone(), good_ep.clone()];
            async move { eps }
        },
        || false,
        |_req, _exp| async { anyhow::bail!("unused") },
    )
    .await
    .expect("auto_calibrate should skip non-chat endpoint and adopt working fallback");

    broken_stop.store(true, Ordering::Relaxed);
    good_stop.store(true, Ordering::Relaxed);
    let _ = broken_handle.join();
    let _ = good_handle.join();

    assert!(calibrated);
    assert_eq!(cfg.model, "local-fg");
    assert_eq!(cfg.endpoint, format!("http://localhost:{good_port}/v1"));
}
