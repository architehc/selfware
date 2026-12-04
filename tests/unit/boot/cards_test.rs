use super::{find_card, CARDS};

#[test]
fn find_card_by_name() {
    let card = find_card("openrouter-free").expect("openrouter-free card exists");
    assert_eq!(card.endpoint, "https://openrouter.ai/api/v1");
    assert_eq!(card.model, "nvidia/nemotron-3-ultra-550b-a55b:free");
    assert_eq!(card.max_tokens, 65_536);
    assert_eq!(card.context_length, 1_000_000);
    assert!(card.native_function_calling);
    assert!((card.temperature - 1.0).abs() < f32::EPSILON);
}

#[test]
fn find_card_unknown_name_returns_none() {
    assert!(find_card("does-not-exist").is_none());
    assert!(find_card("").is_none());
}

#[test]
fn every_card_has_complete_fields() {
    assert!(CARDS.len() >= 5);
    for card in CARDS {
        assert!(!card.name.is_empty(), "card name");
        assert!(card.endpoint.ends_with("/v1"), "{} endpoint", card.name);
        assert!(card.max_tokens > 0, "{} max_tokens", card.name);
        assert!(card.context_length > 0, "{} context_length", card.name);
        assert!(
            card.context_length > card.max_tokens,
            "{} context must exceed max_tokens",
            card.name
        );
        assert!(!card.notes.is_empty(), "{} notes", card.name);
        assert!(!card.hint.is_empty(), "{} hint", card.name);
        // The hint is the one-line troubleshooting pointer shown on doctor
        // failure — keep it one line.
        assert!(!card.hint.contains('\n'), "{} hint is one line", card.name);
    }
}

#[test]
fn server_detected_cards_require_a_model_override() {
    for name in ["vllm", "lmstudio", "local-mlx"] {
        let card = find_card(name).unwrap_or_else(|| panic!("card {name} exists"));
        assert!(card.needs_model_detection(), "{name}");
        assert!(card.render_config(None, None).is_err(), "{name}");
        assert!(card.render_config(Some("  "), None).is_err(), "{name}");
        assert!(
            card.render_config(Some("served-model"), None).is_ok(),
            "{name}"
        );
    }
    assert!(!find_card("ollama").unwrap().needs_model_detection());
}

/// e2e-ish: every card renders TOML that the real loader accepts and that
/// round-trips back to exactly the card's values (or `model_profiles` defaults
/// for profile-delegated cards like `selfware-design`).
#[test]
fn every_card_passes_structural_validation() {
    let _guard = crate::test_support::EnvGuard::clear_selfware_env();
    let tmp = tempfile::tempdir().unwrap();
    for card in CARDS {
        let model = if card.needs_model_detection() {
            Some("test-served-model")
        } else {
            None
        };
        let body = card
            .render_config(model, None)
            .unwrap_or_else(|e| panic!("{} renders: {}", card.name, e));
        crate::config::Config::validate_generated_toml(&body)
            .unwrap_or_else(|e| panic!("{} validates: {}", card.name, e));

        if card.delegates_sampling_to_model_profile() {
            assert!(
                !body.contains("\ntemperature ="),
                "{} must delegate temperature to model_profiles",
                card.name
            );
            assert!(
                !body.contains("native_function_calling ="),
                "{} must delegate native_function_calling to model_profiles",
                card.name
            );
            let cfg_path = tmp.path().join(format!("{}.toml", card.name));
            std::fs::write(&cfg_path, &body).unwrap();
            let _ = crate::config::trust::add_trusted_config(&cfg_path);
            let loaded = crate::config::Config::load(Some(cfg_path.to_str().unwrap()))
                .unwrap_or_else(|e| {
                    panic!("{} Config::load: {}", card.name, e);
                });
            assert_eq!(loaded.endpoint, card.endpoint, "{}", card.name);
            assert_eq!(loaded.model, model.unwrap_or(card.model), "{}", card.name);
            assert_eq!(loaded.max_tokens, card.max_tokens, "{}", card.name);
            assert_eq!(loaded.context_length, card.context_length, "{}", card.name);
            assert!(
                (loaded.temperature - card.temperature).abs() < f32::EPSILON,
                "{}: expected {}, got {}",
                card.name,
                card.temperature,
                loaded.temperature
            );
            assert_eq!(
                loaded.agent.native_function_calling, card.native_function_calling,
                "{}",
                card.name
            );
        } else {
            let cfg: crate::config::Config =
                toml::from_str(&body).unwrap_or_else(|e| panic!("{} parses: {}", card.name, e));
            assert_eq!(cfg.endpoint, card.endpoint, "{}", card.name);
            assert_eq!(cfg.model, model.unwrap_or(card.model), "{}", card.name);
            assert_eq!(cfg.max_tokens, card.max_tokens, "{}", card.name);
            assert_eq!(cfg.context_length, card.context_length, "{}", card.name);
            assert!(
                (cfg.temperature - card.temperature).abs() < f32::EPSILON,
                "{}",
                card.name
            );
            assert_eq!(
                cfg.agent.native_function_calling, card.native_function_calling,
                "{}",
                card.name
            );
        }
    }
}

/// The flagship card specifically: the openrouter-free config must pass
/// structural validation untouched (no overrides).
#[test]
fn openrouter_free_card_config_passes_structural_validation() {
    let card = find_card("openrouter-free").unwrap();
    let body = card.render_config(None, None).unwrap();
    crate::config::Config::validate_generated_toml(&body).unwrap();
    let cfg: crate::config::Config = toml::from_str(&body).unwrap();
    assert_eq!(cfg.model, "nvidia/nemotron-3-ultra-550b-a55b:free");
    assert_eq!(cfg.context_length, 1_000_000);
    assert!(cfg.agent.native_function_calling);
    assert!(card.hint.contains("429"));
}

#[test]
fn context_override_replaces_card_default() {
    let ollama = find_card("ollama").unwrap();
    let body = ollama
        .render_config(Some("qwen3:8b"), Some(131_072))
        .unwrap();
    let cfg: crate::config::Config = toml::from_str(&body).unwrap();
    assert_eq!(cfg.model, "qwen3:8b");
    assert_eq!(cfg.context_length, 131_072);
}

#[test]
fn selfware_design_and_local_bundled_cards_pass_validation() {
    let cloud = find_card("selfware-design").expect("selfware-design card exists");
    assert_eq!(cloud.endpoint, "https://llm.selfware.design/v1");
    assert_eq!(cloud.model, "deepseek-v4.1-flash");
    assert_eq!(cloud.context_length, 1_048_576);
    assert!(!cloud.native_function_calling);
    assert!((cloud.temperature - 0.6).abs() < f32::EPSILON);
    let cloud_toml = cloud.render_config(None, None).unwrap();
    crate::config::Config::validate_generated_toml(&cloud_toml).unwrap();

    let bundled = find_card("local-bundled").expect("local-bundled card exists");
    assert_eq!(bundled.endpoint, "http://127.0.0.1:8787/v1");
    assert_eq!(bundled.model, "boot-assistant");
    assert_eq!(bundled.context_length, 32_768);
    let bundled_toml = bundled.render_config(None, None).unwrap();
    crate::config::Config::validate_generated_toml(&bundled_toml).unwrap();

    let bonsai = find_card("local-bonsai-27b").expect("local-bonsai-27b");
    assert!(bonsai.hint.contains("auto-fetched on first run"));
    assert!(bonsai.hint.contains("selfware engine plan"));

    let mlx = find_card("local-mlx").expect("local-mlx");
    assert_eq!(mlx.endpoint, "http://127.0.0.1:8080/v1");
    assert!(mlx.needs_model_detection());
    let mlx_toml = mlx
        .render_config(Some("mlx-community/Qwen3-8B-4bit"), None)
        .unwrap();
    crate::config::Config::validate_generated_toml(&mlx_toml).unwrap();

    for card_name in [
        "local-functiongemma-270m",
        "local-lfm3-1gb",
        "local-lfm3-slq",
        "local-lfm3-64k",
        "local-lfm3-128k",
        "local-lfm3-256k",
        "local-bonsai-27b",
        "local-inkling-2-mini",
    ] {
        let card = find_card(card_name).expect(card_name);
        assert_eq!(card.endpoint, "http://127.0.0.1:8787/v1");
        let toml = card.render_config(None, None).unwrap();
        crate::config::Config::validate_generated_toml(&toml).unwrap();
    }
    assert_eq!(find_card("local-lfm3-64k").unwrap().context_length, 65_536);
    assert_eq!(
        find_card("local-lfm3-128k").unwrap().context_length,
        131_072
    );
    assert_eq!(
        find_card("local-lfm3-256k").unwrap().context_length,
        262_144
    );
}

#[test]
fn functiongemma_cards_enable_native_fc_and_low_temp_end_to_end() {
    for card_name in ["local-bundled", "local-functiongemma-270m"] {
        let card = find_card(card_name).expect(card_name);
        assert!(
            card.native_function_calling,
            "{card_name} must enable native_function_calling"
        );
        assert!(
            (card.temperature - 0.1).abs() < f32::EPSILON,
            "{card_name} temperature must be 0.1, got {}",
            card.temperature
        );

        let rendered = card.render_config(None, None).unwrap();
        crate::config::Config::validate_generated_toml(&rendered).unwrap();
        let cfg: crate::config::Config = toml::from_str(&rendered).unwrap();
        assert!(cfg.agent.native_function_calling);
        assert!((cfg.temperature - 0.1).abs() < f32::EPSILON);

        let tools = Some(vec![crate::api::types::ToolDefinition {
            def_type: "function".to_string(),
            function: crate::api::types::FunctionDefinition {
                name: "select_endpoint".to_string(),
                description: "Select endpoint".to_string(),
                parameters: serde_json::json!({
                    "type": "object",
                    "properties": { "candidate_index": { "type": "integer" } }
                }),
            },
        }]);
        let mut body = serde_json::json!({ "model": cfg.model });
        crate::api::tool_calling::attach_tools(
            &mut body,
            &tools,
            cfg.agent.native_function_calling,
        );
        let attached = body["tools"]
            .as_array()
            .expect("native FC must attach tools");
        assert_eq!(attached.len(), 1);

        let prompt = crate::engine::native_server::format_chat_prompt_for_arch(
            "gemma3",
            &[crate::engine::native_server::NativeChatMessage::new(
                "user",
                "Pick best endpoint",
            )],
            Some(&body["tools"]),
        );
        assert!(
            prompt.contains("<start_function_declaration>"),
            "gemma3 prompt must include FunctionGemma declarations when tools attached:\n{prompt}"
        );
    }
}
