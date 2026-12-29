use super::*;
use crate::api::types::{FunctionDefinition, ToolDefinition};
use crate::config::Config;
use crate::test_support::{mock_agent_config, EnvGuard};
use crate::token_count::{estimate_content_tokens, estimate_tool_definitions_tokens};
use crate::tools::{compact_tool_definition, validate_tool_arguments_schema, ToolRegistry};

#[test]
fn policy_matches_compact_models_small_contexts_and_env_overrides() {
    // Compact <=2B models stay compact even with large context windows.
    assert!(should_use_compact_local_tool_profile(
        "lfm3-1.7b-gsq-1gb",
        65_536,
        None
    ));
    assert!(should_use_compact_local_tool_profile(
        "LFM3-1.7B-GSQ-1GB",
        131_072,
        None
    ));
    assert!(should_use_compact_local_tool_profile(
        "LiquidAI/LFM-3-1.7B",
        65_536,
        None
    ));
    assert!(should_use_compact_local_tool_profile(
        "boot-assistant",
        32_768,
        None
    ));
    assert!(should_use_compact_local_tool_profile(
        "functiongemma-270m-it",
        32_768,
        None
    ));
    for compact_model in [
        "Qwen/Qwen2.5-0.5B-Instruct",
        "qwen2.5-1.5b-instruct",
        "qwen3-0.6b",
        "qwen3-1.7b-q4",
        "meta-llama/Llama-3.2-1B-Instruct",
        "HuggingFaceTB/SmolLM2-1.7B-Instruct",
        "google/gemma-3-270m-it",
        "google/gemma-3-1b-it",
    ] {
        assert!(
            should_use_compact_local_tool_profile(compact_model, 65_536, None),
            "expected compact profile for {compact_model}"
        );
    }

    // Small context threshold (<= 16_384, non-zero) activates compact profile for any model.
    assert!(should_use_compact_local_tool_profile(
        "qwen3-32b",
        COMPACT_LOCAL_CONTEXT_THRESHOLD,
        None
    ));
    assert!(should_use_compact_local_tool_profile(
        "deepseek-v4.1-flash",
        8_192,
        None
    ));

    // Larger models with context > 16_384 stay on the full profile.
    for large_model in [
        "qwen3-32b",
        "ternary-bonsai-2.5-27b-ptq1",
        "inkling-2-mini-gsq-rco-q2k-xl",
        "deepseek-v4.1-flash",
        "google/gemma-3-12b-it",
        "meta-llama/Llama-3.2-11B-Vision",
    ] {
        assert!(
            !should_use_compact_local_tool_profile(large_model, 32_768, None),
            "expected full profile for {large_model} at 32k ctx"
        );
    }
    assert!(!should_use_compact_local_tool_profile(
        "qwen3-32b",
        65_536,
        None
    ));
    assert!(!should_use_compact_local_tool_profile("qwen3-32b", 0, None));

    // Explicit env overrides win in both directions.
    for truthy in ["1", "true", "TRUE", " yes ", "On"] {
        assert!(
            should_use_compact_local_tool_profile("qwen3-32b", 65_536, Some(truthy)),
            "expected override '{truthy}' to enable compact profile"
        );
    }
    for falsy in ["0", "false", "FALSE", " no ", "Off"] {
        assert!(
            !should_use_compact_local_tool_profile("lfm3-1.7b-gsq-1gb", 8_192, Some(falsy)),
            "expected override '{falsy}' to disable compact profile"
        );
    }
    // Unrecognized / blank override falls back to normal policy.
    assert!(should_use_compact_local_tool_profile(
        "lfm3-1.7b-gsq-1gb",
        65_536,
        Some("  ")
    ));
    assert!(!should_use_compact_local_tool_profile(
        "qwen3-32b",
        65_536,
        Some("auto")
    ));
}

#[test]
fn resolve_compact_profile_reads_selfware_compact_tools_env() {
    let env = EnvGuard::capture(&["SELFWARE_COMPACT_TOOLS"]);
    std::env::remove_var("SELFWARE_COMPACT_TOOLS");

    let large_cfg = Config {
        model: "qwen3-32b".to_string(),
        context_length: 65_536,
        ..Config::default()
    };
    assert!(!resolve_compact_local_tool_profile(&large_cfg));

    env.set("SELFWARE_COMPACT_TOOLS", "1");
    assert!(resolve_compact_local_tool_profile(&large_cfg));

    let small_cfg = Config {
        model: "lfm3-1.7b-gsq-1gb".to_string(),
        context_length: 8_192,
        ..Config::default()
    };
    env.set("SELFWARE_COMPACT_TOOLS", "0");
    assert!(!resolve_compact_local_tool_profile(&small_cfg));
}

#[test]
fn compact_tool_definition_trims_descriptions_without_changing_schema_contract() {
    let verbose = ToolDefinition {
        def_type: "function".to_string(),
        function: FunctionDefinition {
            name: "demo_tool".to_string(),
            description: "Inspect repository files (e.g. Cargo.toml) quickly. This second sentence adds lengthy narrative that should be omitted in compact profiles for small local models.".to_string(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "path": {
                        "type": "string",
                        "description": "Relative or absolute path inside the workspace. Extra explanation that pushes well beyond eighty characters in length."
                    },
                    "mode": {
                        "type": "string",
                        "enum": ["fast", "full"],
                        "description": "Execution mode with an extraordinarily verbose single-sentence explanation that exceeds eighty characters without any period inside it"
                    },
                    "description": {
                        "type": "string",
                        "description": "A field literally named description whose own schema description must still be compacted safely."
                    }
                },
                "required": ["path", "mode"]
            }),
        },
    };

    let compact = compact_tool_definition(verbose.clone());
    assert_eq!(compact.def_type, "function");
    assert_eq!(compact.function.name, "demo_tool");
    assert_eq!(
        compact.function.description,
        "Inspect repository files (e.g. Cargo.toml) quickly."
    );
    assert!(compact.function.description.chars().count() <= 120);

    // Required fields, types, enums, and property names remain bit-for-bit intact.
    assert_eq!(
        compact.function.parameters["type"],
        verbose.function.parameters["type"]
    );
    assert_eq!(
        compact.function.parameters["required"],
        verbose.function.parameters["required"]
    );
    assert_eq!(
        compact.function.parameters["properties"]["mode"]["enum"],
        verbose.function.parameters["properties"]["mode"]["enum"]
    );
    assert_eq!(
        compact.function.parameters["properties"]["description"]["type"],
        "string"
    );

    let props = compact.function.parameters["properties"]
        .as_object()
        .expect("properties must remain an object");
    assert_eq!(props.len(), 3);
    for (prop_name, prop_val) in props {
        let desc = prop_val["description"]
            .as_str()
            .unwrap_or_else(|| panic!("{prop_name} should keep a string description"));
        assert!(
            desc.chars().count() <= 80,
            "property '{prop_name}' description exceeded 80 chars ({}): {desc}",
            desc.chars().count()
        );
    }

    // Argument schema validation matches identically.
    let valid_args = serde_json::json!({"path": "src/lib.rs", "mode": "fast"});
    assert!(
        validate_tool_arguments_schema("demo_tool", &compact.function.parameters, &valid_args)
            .is_ok()
    );
    let missing_required = serde_json::json!({"path": "src/lib.rs"});
    assert!(validate_tool_arguments_schema(
        "demo_tool",
        &compact.function.parameters,
        &missing_required
    )
    .is_err());
}

#[test]
fn compact_core_definitions_preserve_order_schemas_and_token_budget() {
    let registry = ToolRegistry::new();
    let compact_defs = registry.compact_definitions(COMPACT_LOCAL_CORE_TOOLS);

    let names: Vec<&str> = compact_defs
        .iter()
        .map(|d| d.function.name.as_str())
        .collect();
    assert_eq!(
        names, COMPACT_LOCAL_CORE_TOOLS,
        "compact_definitions must emit all 8 core tools in deterministic allowed_names order"
    );

    // Every core tool keeps identical `type`, `required`, and property names/types/enums.
    for def in &compact_defs {
        let tool = registry
            .get(&def.function.name)
            .expect("core tool must exist in registry");
        let full_schema = tool.schema();
        let compact_schema = &def.function.parameters;

        assert!(
            def.function.description.chars().count() <= 120,
            "{} description too long: {}",
            def.function.name,
            def.function.description
        );
        assert_eq!(
            compact_schema.get("type"),
            full_schema.get("type"),
            "{} type changed",
            def.function.name
        );
        assert_eq!(
            compact_schema.get("required"),
            full_schema.get("required"),
            "{} required changed",
            def.function.name
        );

        let full_props = full_schema["properties"].as_object().unwrap();
        let compact_props = compact_schema["properties"].as_object().unwrap();
        assert_eq!(
            compact_props.len(),
            full_props.len(),
            "{} property count changed",
            def.function.name
        );
        for (prop_name, full_prop) in full_props {
            let compact_prop = compact_props
                .get(prop_name)
                .unwrap_or_else(|| panic!("{} missing property {prop_name}", def.function.name));
            assert_eq!(
                compact_prop.get("type"),
                full_prop.get("type"),
                "{}.{prop_name} type changed",
                def.function.name
            );
            assert_eq!(
                compact_prop.get("enum"),
                full_prop.get("enum"),
                "{}.{prop_name} enum changed",
                def.function.name
            );
            if let Some(desc) = compact_prop.get("description").and_then(|v| v.as_str()) {
                assert!(
                    desc.chars().count() <= 80,
                    "{}.{prop_name} description exceeded 80 chars ({}): {desc}",
                    def.function.name,
                    desc.chars().count()
                );
            }
        }
    }

    // Measured token count via `estimate_tool_definitions_tokens` (AGENTS.md Rule 4).
    let compact_tool_tokens = estimate_tool_definitions_tokens(&compact_defs);
    assert!(
        compact_tool_tokens <= 950,
        "compact core tool definitions measured {compact_tool_tokens} tokens, expected <= 950"
    );
}

#[test]
fn measured_full_vs_compact_prompt_and_tool_tokens_meet_targets() {
    let _env = EnvGuard::capture(&["SELFWARE_COMPACT_TOOLS"]);
    std::env::remove_var("SELFWARE_COMPACT_TOOLS");

    let registry = ToolRegistry::new();
    let cognitive = CognitiveState::new();

    // Full profile (e.g. qwen3-32b at 64k context, native FC).
    let mut full_cfg = Config {
        model: "qwen3-32b".to_string(),
        context_length: 65_536,
        ..Config::default()
    };
    full_cfg.agent.native_function_calling = true;

    let full_prompt =
        build_agent_system_prompt(&full_cfg, &registry, &cognitive, ProjectType::Rust, true);
    let mut full_defs = registry.definitions();
    full_defs.extend(crate::tools::context::context_tool_definitions());

    let full_prompt_tokens = estimate_content_tokens(&full_prompt);
    let full_tools_tokens = estimate_tool_definitions_tokens(&full_defs);
    let full_total = full_prompt_tokens + full_tools_tokens;

    // Compact profile (LFM3-1.7B at 64k context, native FC).
    let mut compact_cfg = Config {
        model: "LFM3-1.7B-GSQ-1GB".to_string(),
        context_length: 65_536,
        ..Config::default()
    };
    compact_cfg.agent.native_function_calling = true;

    let compact_prompt =
        build_agent_system_prompt(&compact_cfg, &registry, &cognitive, ProjectType::Rust, true);
    let compact_defs = registry.compact_definitions(COMPACT_LOCAL_CORE_TOOLS);

    let compact_prompt_tokens = estimate_content_tokens(&compact_prompt);
    let compact_tools_tokens = estimate_tool_definitions_tokens(&compact_defs);
    let compact_total = compact_prompt_tokens + compact_tools_tokens;

    eprintln!(
        "Measured native-FC tokens — full: prompt={full_prompt_tokens} + tools={full_tools_tokens} = {full_total}; \
         compact: prompt={compact_prompt_tokens} + tools={compact_tools_tokens} = {compact_total} ({:.2}x smaller)",
        full_total as f64 / compact_total.max(1) as f64
    );

    assert!(
        (150..=350).contains(&compact_prompt_tokens),
        "compact native FC system prompt measured {compact_prompt_tokens} tokens, expected 150..=350"
    );
    assert!(
        compact_tools_tokens <= 950,
        "compact core tool schemas measured {compact_tools_tokens} tokens, expected <= 950"
    );
    assert!(
        compact_total <= 1_300,
        "compact total measured {compact_total} tokens (prompt={compact_prompt_tokens}, tools={compact_tools_tokens}), expected <= 1_300"
    );
    assert!(
        compact_total * 3 <= full_total,
        "expected compact total ({compact_total}) to be at least 3x smaller than full total ({full_total})"
    );

    // Compact prompt must carry key rules without ERROR_RECOVERY_INSTRUCTIONS wall of text.
    assert!(compact_prompt.contains("Immediate tool execution"));
    assert!(compact_prompt.contains("cargo check"));
    assert!(!compact_prompt.contains("## WORKFLOW GUIDANCE"));

    // XML mode compact prompt embeds the 8 compact core tools and stays far smaller than full XML.
    let compact_xml_prompt = build_compact_agent_system_prompt(ProjectType::Rust, false, &registry);
    let full_xml_prompt =
        build_agent_system_prompt(&full_cfg, &registry, &cognitive, ProjectType::Rust, false);
    for tool_name in COMPACT_LOCAL_CORE_TOOLS {
        assert!(
            compact_xml_prompt.contains(&format!(r#"<tool name="{tool_name}">"#)),
            "compact XML prompt missing tool {tool_name}"
        );
    }
    let compact_xml_tokens = estimate_content_tokens(&compact_xml_prompt);
    let full_xml_tokens = estimate_content_tokens(&full_xml_prompt);
    eprintln!(
        "Measured XML-mode prompt tokens — full={full_xml_tokens}, compact={compact_xml_tokens}"
    );
    assert!(
        compact_xml_tokens <= 1_300,
        "compact XML system prompt measured {compact_xml_tokens} tokens, expected <= 1_300"
    );
    assert!(
        compact_xml_tokens * 3 <= full_xml_tokens,
        "expected compact XML prompt ({compact_xml_tokens}) to be at least 3x smaller than full XML ({full_xml_tokens})"
    );
}

#[tokio::test]
async fn agent_wires_compact_profile_for_api_tools_and_config_install() {
    let _env = EnvGuard::capture(&["SELFWARE_COMPACT_TOOLS"]);
    std::env::remove_var("SELFWARE_COMPACT_TOOLS");

    // 1. Default mock agent (large ctx, non-compact model) uses full tool set.
    // Keep a mock model identifier here so `Agent::new` / `install_config` do not
    // swap the process-global HF tokenizer via `token_count::set_configured_model`
    // while unrelated parallel tests are running.
    let mut cfg = mock_agent_config("http://127.0.0.1:9/v1");
    cfg.model = "mock-large-model".to_string();
    cfg.context_length = 65_536;
    cfg.agent.native_function_calling = true;

    let mut agent = Agent::new(cfg.clone()).await.expect("construct full agent");
    let full_api_tools = agent.api_tools().expect("native FC exposes api_tools");
    assert!(
        full_api_tools.len() > COMPACT_LOCAL_CORE_TOOLS.len(),
        "full profile should expose more than the 8 compact core tools"
    );
    let full_sys_tokens = estimate_content_tokens(agent.messages[0].content.text());

    // 2. Installing a compact <=16k context config (same model name!) rebuilds prompt & trims api_tools.
    let mut small_ctx_cfg = cfg.clone();
    small_ctx_cfg.context_length = COMPACT_LOCAL_CONTEXT_THRESHOLD;
    small_ctx_cfg.max_tokens = 2_048;
    agent
        .install_config(small_ctx_cfg)
        .expect("install compact context config");

    let compact_api_tools = agent
        .api_tools()
        .expect("compact native FC exposes api_tools");
    let compact_names: Vec<&str> = compact_api_tools
        .iter()
        .map(|d| d.function.name.as_str())
        .collect();
    assert_eq!(compact_names, COMPACT_LOCAL_CORE_TOOLS);

    let compact_sys_tokens = estimate_content_tokens(agent.messages[0].content.text());
    assert!(
        compact_sys_tokens <= 350 && compact_sys_tokens < full_sys_tokens,
        "rebuilt compact system prompt ({compact_sys_tokens} tok) should be <= 350 and smaller than full ({full_sys_tokens} tok)"
    );
}

#[tokio::test]
async fn compact_profile_above_16k_exposes_tool_search_and_discovered_tools() {
    let _env = EnvGuard::capture(&["SELFWARE_COMPACT_TOOLS"]);
    std::env::remove_var("SELFWARE_COMPACT_TOOLS");

    // Simulate a 65k compact model (using mock-lfm3 style override via SELFWARE_COMPACT_TOOLS=1
    // so we don't swap global HF tokenizer while testing the compact profile policy).
    let mut cfg = mock_agent_config("http://127.0.0.1:9/v1");
    cfg.model = "mock-compact-65k".to_string();
    cfg.context_length = 65_536;
    cfg.agent.native_function_calling = true;
    _env.set("SELFWARE_COMPACT_TOOLS", "1");

    let mut agent = Agent::new(cfg).await.expect("construct compact 65k agent");
    assert!(
        agent.messages[0].content.text().contains("tool_search"),
        "compact prompt on >16k context should mention tool_search"
    );

    let initial_tools = agent.api_tools().expect("native FC exposes api_tools");
    let initial_names: Vec<&str> = initial_tools
        .iter()
        .map(|d| d.function.name.as_str())
        .collect();
    assert!(initial_names.contains(&"tool_search"));
    assert_eq!(initial_names.len(), COMPACT_LOCAL_CORE_TOOLS.len() + 1);

    // Searching for "cargo" unlocks discovered tools into subsequent api_tools().
    let search_res = agent
        .execute_tool_search(&serde_json::json!({"query": "cargo", "limit": 5}))
        .await;
    assert!(
        search_res["count"].as_u64().unwrap_or(0) > 0,
        "expected cargo tools from tool_search: {search_res}"
    );
    let after_tools = agent.api_tools().expect("native FC exposes api_tools");
    let after_names: Vec<&str> = after_tools
        .iter()
        .map(|d| d.function.name.as_str())
        .collect();
    assert!(
        after_names.iter().any(|n| n.starts_with("cargo_")),
        "expected discovered cargo_* tool in api_tools after tool_search: {after_names:?}"
    );
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn collect_direct_project_context_discovers_multilanguage_files() {
    let dir = tempfile::tempdir().unwrap();
    let _cwd = crate::test_support::CwdGuard::enter(dir.path());
    std::fs::write(
        dir.path().join("pyproject.toml"),
        "[project]\nname = \"demo\"\n",
    )
    .unwrap();
    std::fs::create_dir_all(dir.path().join("src")).unwrap();
    std::fs::create_dir_all(dir.path().join("lib")).unwrap();
    std::fs::create_dir_all(dir.path().join("workflows")).unwrap();
    std::fs::write(
        dir.path().join("src/app.py"),
        "def py_entry():\n    return 42\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("lib/helper.ts"),
        "export const tsHelper = () => 'ok';\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("workflows/sample.swl"),
        "version: \"2.0\"\nname: sample\n",
    )
    .unwrap();

    let cfg = mock_agent_config("http://127.0.0.1:9/v1");
    let agent = Agent::new(cfg).await.expect("construct agent");
    let context = agent
        .collect_direct_project_context("Inspect project files")
        .await;
    assert!(
        context.contains("pyproject.toml"),
        "missing pyproject.toml: {context}"
    );
    assert!(
        context.contains("src/app.py"),
        "missing src/app.py: {context}"
    );
    assert!(
        context.contains("lib/helper.ts"),
        "missing lib/helper.ts: {context}"
    );
    assert!(
        context.contains("workflows/sample.swl"),
        "missing workflows/sample.swl: {context}"
    );
}

#[tokio::test]
async fn heavy_local_native_models_on_loopback_use_slim_prompt_and_required_tool_scoping() {
    let _env = EnvGuard::capture(&["SELFWARE_COMPACT_TOOLS"]);
    std::env::remove_var("SELFWARE_COMPACT_TOOLS");

    // Loopback 32k Bonsai/Inkling activate `should_use_slim_local_native_agent_profile`
    // while keeping `should_use_compact_local_tool_profile` false for >2B policy compatibility.
    let mut cfg = mock_agent_config("http://127.0.0.1:18890/v1");
    cfg.model = "mock-bonsai-27b-ptq1".to_string();
    cfg.context_length = 32_768;
    cfg.agent.native_function_calling = true;

    assert!(!should_use_compact_local_tool_profile(
        &cfg.model,
        cfg.context_length,
        None
    ));
    assert!(is_heavy_local_native_model(&cfg.model));
    assert!(should_use_slim_local_native_agent_profile(&cfg));

    // Non-loopback hosted endpoint keeps full profile.
    let mut remote_cfg = cfg.clone();
    remote_cfg.endpoint = "https://api.example.com/v1".to_string();
    assert!(!should_use_slim_local_native_agent_profile(&remote_cfg));

    let mut agent = Agent::new(cfg)
        .await
        .expect("construct loopback bonsai agent");
    let sys_tokens = estimate_content_tokens(agent.messages[0].content.text());
    assert!(
        sys_tokens <= 350,
        "loopback heavy local native model should get slim <=350-token system prompt, got {sys_tokens}"
    );
    let default_tools = agent.api_tools().expect("native FC exposes api_tools");
    assert_eq!(default_tools.len(), COMPACT_LOCAL_CORE_TOOLS.len());

    // When the task explicitly requires `file_edit`, `api_tools()` scopes to `file_edit` + `file_read`.
    agent.required_task_tools = std::collections::BTreeSet::from(["file_edit".to_string()]);
    let scoped = agent.api_tools().expect("scoped api_tools");
    let scoped_names: Vec<&str> = scoped.iter().map(|d| d.function.name.as_str()).collect();
    assert!(scoped_names.contains(&"file_edit"));
    assert!(scoped_names.contains(&"file_read"));
    assert_eq!(scoped_names.len(), 2);
}
