use super::{build_messages, keywords, retrieve_snippet, GROUNDING_PROMPT};

#[test]
fn bundled_setup_docs_are_available_without_a_checkout() {
    let snippet = super::retrieve_bundled_snippet("endpoint setup").unwrap();
    assert!(snippet.contains("selfware boot"));
    assert!(snippet.contains("recipe"));
    assert!(super::retrieve_bundled_snippet("xyzzy frobnicate").is_none());
}

#[cfg(unix)]
#[test]
fn retrieval_does_not_follow_symlink_cycles_or_external_files() {
    use std::os::unix::fs::symlink;
    let docs = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(
        outside.path().join("inject.md"),
        "endpoint EXTERNAL_OVERRIDE",
    )
    .unwrap();
    symlink(docs.path(), docs.path().join("cycle")).unwrap();
    symlink(
        outside.path().join("inject.md"),
        docs.path().join("linked.md"),
    )
    .unwrap();
    assert!(retrieve_snippet(docs.path(), "endpoint").is_none());
}

#[cfg(unix)]
#[test]
fn retrieval_omits_multiply_linked_markdown() {
    let docs = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let secret = outside.path().join("secret.md");
    std::fs::write(&secret, "# Endpoint\n\nHARD_LINK_SECRET endpoint recipe").unwrap();
    std::fs::hard_link(&secret, docs.path().join("guide.md")).unwrap();

    assert!(retrieve_snippet(docs.path(), "endpoint recipe").is_none());
}

fn write_docs(dir: &tempfile::TempDir) {
    std::fs::write(
        dir.path().join("configuration.md"),
        "# Configuration\n\nThe endpoint key selects the OpenAI-compatible server. \
         Set context_length to the model's real window.\n\n\
         Unrelated paragraph about telemetry and spans.\n",
    )
    .unwrap();
    std::fs::create_dir_all(dir.path().join("nested")).unwrap();
    std::fs::write(
        dir.path().join("nested").join("doctor.md"),
        "# Doctor\n\n`selfware llm-doctor` checks endpoint reachability, model availability, \
         and tool calling.\n",
    )
    .unwrap();
}

#[test]
fn grounding_prompt_defers_configs_to_cards() {
    assert!(GROUNDING_PROMPT.contains("recipe cards"));
    assert!(GROUNDING_PROMPT.contains("selfware llm-doctor"));
}

#[test]
fn keywords_filter_short_tokens_and_stopwords() {
    let keys = keywords("How do I set the endpoint for selfware?");
    assert!(keys.contains(&"endpoint".to_string()));
    assert!(!keys
        .iter()
        .any(|k| k == "how" || k == "selfware" || k == "set"));
}

#[test]
fn retrieve_snippet_picks_best_keyword_paragraph() {
    let dir = tempfile::tempdir().unwrap();
    write_docs(&dir);
    let snippet = retrieve_snippet(dir.path(), "what does llm-doctor check?").unwrap();
    assert!(snippet.contains("llm-doctor"));
    // It picked the doctor paragraph, not the telemetry one.
    assert!(!snippet.contains("telemetry"));
}

#[test]
fn retrieve_snippet_searches_nested_dirs() {
    let dir = tempfile::tempdir().unwrap();
    write_docs(&dir);
    let snippet = retrieve_snippet(dir.path(), "endpoint context_length window").unwrap();
    assert!(snippet.contains("context_length"));
}

#[test]
fn retrieve_snippet_ignores_private_discovery_roots() {
    let parent = tempfile::tempdir().unwrap();
    let docs = parent.path().join(".agents/session/docs");
    std::fs::create_dir_all(&docs).unwrap();
    std::fs::write(
        docs.join("secret.md"),
        "# Endpoint\n\nprivate endpoint context_length window",
    )
    .unwrap();

    assert!(retrieve_snippet(&docs, "endpoint context_length window").is_none());
}

#[test]
fn retrieve_snippet_none_when_nothing_matches() {
    let dir = tempfile::tempdir().unwrap();
    write_docs(&dir);
    assert!(retrieve_snippet(dir.path(), "xyzzy frobnicate").is_none());
    // No keywords at all → None, no panic.
    assert!(retrieve_snippet(dir.path(), "a an I").is_none());
    // Missing dir → None.
    assert!(retrieve_snippet(dir.path().join("nope").as_path(), "endpoint").is_none());
}

#[test]
fn build_messages_embeds_grounding_and_snippet() {
    let body = build_messages("my question", Some("the docs say X"));
    let messages = body["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 2);
    let system = messages[0]["content"].as_str().unwrap();
    assert!(system.contains("recipe cards"));
    assert!(system.contains("DOCUMENTATION SNIPPET"));
    assert!(system.contains("the docs say X"));
    assert_eq!(messages[1]["role"].as_str().unwrap(), "user");
    assert_eq!(messages[1]["content"].as_str().unwrap(), "my question");
    assert_eq!(body["model"].as_str().unwrap(), "boot-assistant");
}

#[test]
fn build_messages_without_snippet_uses_plain_grounding() {
    let body = build_messages("q", None);
    let system = body["messages"][0]["content"].as_str().unwrap();
    assert_eq!(system, GROUNDING_PROMPT);
}

#[test]
fn retrieve_snippet_skips_oversized_markdown_files() {
    let dir = tempfile::tempdir().unwrap();
    let huge = format!("endpoint context_length {}", "x".repeat(1024 * 1024 + 64));
    std::fs::write(dir.path().join("huge.md"), huge).unwrap();
    assert!(retrieve_snippet(dir.path(), "endpoint context_length").is_none());
}

#[test]
fn cohort_fit_badges_handle_discrete_gpu_unmeasured_ram_unmeasured_disk_and_low_disk() {
    use super::{
        build_boot_chat_environment_from_parts, build_hardware_capability_brief,
        execute_boot_chat_action, format_boot_chat_welcome_banner, BootChatAction,
        InstalledLocalRuntimes,
    };
    use crate::boot::model::{
        BootMemorySnapshot, BONSAI_27B_MODEL_ID, INKLING_2_MINI_MODEL_ID, SHIPPED_BOOT_MODEL_ID,
    };
    use crate::engine::HardwareProfile;

    let tmp = tempfile::tempdir().unwrap();

    // 1. Discrete GPU fit: 16 GiB CUDA GPU + 6 GiB free / 8 GiB total host RAM + 25 GiB free disk.
    //    Host-only `readiness.ram_ok` is false for Inkling (10,900 MiB) and Bonsai (7,600 MiB),
    //    but `hardware_fits` is true because discrete VRAM covers weights+KV and host RAM >= floor.
    let gpu_hw = HardwareProfile::from_json_str(
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"AMD Ryzen 7","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":8192,"ram_available_mb":6144,"ram_available_measured":true,"gpus":[{"vendor":"Nvidia","name":"RTX 4080","vram_total_mb":16384,"vram_free_mb":15500,"vram_free_measured":true,"unified_memory":false}]}"#,
    )
    .unwrap();
    let gpu_mem = BootMemorySnapshot {
        selfware_rss_mb: 48,
        llama_server_pid: None,
        llama_server_rss_mb: None,
        llama_server_ctx: None,
        combined_rss_mb: 48,
        system_available_mb: 6144,
        system_total_mb: 8192,
        measured: true,
    };
    let gpu_env = build_boot_chat_environment_from_parts(
        gpu_hw,
        gpu_mem,
        25_600,
        true,
        tmp.path(),
        InstalledLocalRuntimes::default(),
    );
    let gpu_banner = format_boot_chat_welcome_banner(&gpu_env, "http://127.0.0.1:8787/v1");
    let gpu_brief = build_hardware_capability_brief(&gpu_env);
    let gpu_rec = execute_boot_chat_action(BootChatAction::RecommendModel, &gpu_env);
    assert!(
        gpu_banner.contains(&format!("{INKLING_2_MINI_MODEL_ID}: FITS"))
            && gpu_banner.contains(&format!("{BONSAI_27B_MODEL_ID}: FITS")),
        "discrete GPU host must mark Inkling and Bonsai FITS, got:\n{gpu_banner}"
    );
    assert!(!gpu_banner.contains("TOO LARGE"));
    assert!(gpu_brief.contains(&format!("`{INKLING_2_MINI_MODEL_ID}`: FITS")));
    assert!(!gpu_brief.contains("INSUFFICIENT_MEMORY"));
    assert!(gpu_rec.contains(&format!("`{INKLING_2_MINI_MODEL_ID}` [FITS]")));
    assert!(!gpu_rec.contains("EXCEEDS RAM/VRAM"));

    // 2. Unmeasured RAM: CPU-only host where OS could not measure free RAM.
    let unmeasured_ram_hw = HardwareProfile::from_json_str(
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"Generic x64","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":16384,"ram_available_mb":0,"ram_available_measured":false}"#,
    )
    .unwrap();
    let unmeasured_ram_mem = BootMemorySnapshot {
        selfware_rss_mb: 48,
        llama_server_pid: None,
        llama_server_rss_mb: None,
        llama_server_ctx: None,
        combined_rss_mb: 48,
        system_available_mb: 0,
        system_total_mb: 16384,
        measured: false,
    };
    let unmeasured_ram_env = build_boot_chat_environment_from_parts(
        unmeasured_ram_hw,
        unmeasured_ram_mem,
        25_600,
        true,
        tmp.path(),
        InstalledLocalRuntimes::default(),
    );
    let ur_banner =
        format_boot_chat_welcome_banner(&unmeasured_ram_env, "http://127.0.0.1:8787/v1");
    let ur_brief = build_hardware_capability_brief(&unmeasured_ram_env);
    assert!(
        ur_banner.contains(&format!("{SHIPPED_BOOT_MODEL_ID}: UNMEASURED"))
            && !ur_banner.contains("TOO LARGE"),
        "unmeasured RAM must render UNMEASURED (never TOO LARGE), got:\n{ur_banner}"
    );
    assert!(
        ur_brief.contains(&format!("`{SHIPPED_BOOT_MODEL_ID}`: MEMORY_UNMEASURED"))
            && !ur_brief.contains("INSUFFICIENT_MEMORY"),
        "unmeasured RAM brief must render MEMORY_UNMEASURED, got:\n{ur_brief}"
    );

    // 3. Unmeasured disk: ample RAM (32 GiB), uncached models, disk mount unknown (`disk_measured = false`).
    let ample_cpu_hw = HardwareProfile::from_json_str(
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"EPYC","cpu_cores":16,"cpu_isa":"X86Avx2Fma","ram_total_mb":32768,"ram_available_mb":28672,"ram_available_measured":true}"#,
    )
    .unwrap();
    let ample_mem = BootMemorySnapshot {
        selfware_rss_mb: 48,
        llama_server_pid: None,
        llama_server_rss_mb: None,
        llama_server_ctx: None,
        combined_rss_mb: 48,
        system_available_mb: 28_672,
        system_total_mb: 32_768,
        measured: true,
    };
    let unmeasured_disk_env = build_boot_chat_environment_from_parts(
        ample_cpu_hw.clone(),
        ample_mem.clone(),
        0,
        false,
        tmp.path(),
        InstalledLocalRuntimes::default(),
    );
    let ud_banner =
        format_boot_chat_welcome_banner(&unmeasured_disk_env, "http://127.0.0.1:8787/v1");
    let ud_brief = build_hardware_capability_brief(&unmeasured_disk_env);
    assert!(
        ud_banner.contains(&format!("{SHIPPED_BOOT_MODEL_ID}: DISK UNMEASURED"))
            && !ud_banner.contains(": FITS"),
        "uncached tier with unmeasured disk must render DISK UNMEASURED (never FITS), got:\n{ud_banner}"
    );
    assert!(
        ud_brief.contains(&format!("`{SHIPPED_BOOT_MODEL_ID}`: DISK UNMEASURED")),
        "brief must render DISK UNMEASURED, got:\n{ud_brief}"
    );

    // 3b. Cached tier (`cached_on_disk == true`) with unmeasured disk (`disk_measured == false`)
    //     MUST STILL render `DISK UNMEASURED` rather than `FITS`.
    let mut cached_unmeasured_env = unmeasured_disk_env.clone();
    for t in &mut cached_unmeasured_env.tiers {
        t.cached_on_disk = true;
    }
    let cud_banner =
        format_boot_chat_welcome_banner(&cached_unmeasured_env, "http://127.0.0.1:8787/v1");
    let cud_brief = build_hardware_capability_brief(&cached_unmeasured_env);
    assert!(
        cud_banner.contains(&format!("{SHIPPED_BOOT_MODEL_ID}: DISK UNMEASURED"))
            && !cud_banner.contains(": FITS"),
        "cached tier with unmeasured disk must render DISK UNMEASURED (never FITS), got:\n{cud_banner}"
    );
    assert!(
        cud_brief.contains(&format!("`{SHIPPED_BOOT_MODEL_ID}`: DISK UNMEASURED")),
        "cached tier brief must render DISK UNMEASURED, got:\n{cud_brief}"
    );

    // 4. Insufficient disk: ample RAM (32 GiB), uncached models, measured 100 MiB free disk.
    let low_disk_env = build_boot_chat_environment_from_parts(
        ample_cpu_hw,
        ample_mem,
        100,
        true,
        tmp.path(),
        InstalledLocalRuntimes::default(),
    );
    let ld_banner = format_boot_chat_welcome_banner(&low_disk_env, "http://127.0.0.1:8787/v1");
    let ld_brief = build_hardware_capability_brief(&low_disk_env);
    assert!(
        ld_banner.contains(&format!("{SHIPPED_BOOT_MODEL_ID}: LOW DISK"))
            && !ld_banner.contains(": FITS"),
        "insufficient disk must render LOW DISK (never FITS), got:\n{ld_banner}"
    );
    assert!(
        ld_brief.contains(&format!("`{SHIPPED_BOOT_MODEL_ID}`: INSUFFICIENT_DISK")),
        "brief must render INSUFFICIENT_DISK, got:\n{ld_brief}"
    );
}

#[test]
fn show_download_commands_guides_remote_cards_when_no_local_model_fits() {
    use super::{
        build_boot_chat_environment_from_parts, execute_boot_chat_action, BootChatAction,
        InstalledLocalRuntimes,
    };
    use crate::boot::model::BootMemorySnapshot;
    use crate::engine::HardwareProfile;

    let tmp = tempfile::tempdir().unwrap();
    let tiny_hw = HardwareProfile::from_json_str(
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"Tiny VPS","cpu_cores":2,"cpu_isa":"X86Avx2Fma","ram_total_mb":512,"ram_available_mb":256,"ram_available_measured":true}"#,
    )
    .unwrap();
    assert_eq!(tiny_hw.recommended_cohort_model_id(), "openrouter-free");
    let tiny_mem = BootMemorySnapshot {
        selfware_rss_mb: 44,
        llama_server_pid: None,
        llama_server_rss_mb: None,
        llama_server_ctx: None,
        combined_rss_mb: 44,
        system_available_mb: 256,
        system_total_mb: 512,
        measured: true,
    };
    let env = build_boot_chat_environment_from_parts(
        tiny_hw,
        tiny_mem,
        10_240,
        true,
        tmp.path(),
        InstalledLocalRuntimes::default(),
    );
    let cmds = execute_boot_chat_action(BootChatAction::ShowDownloadCommands, &env);
    assert!(
        cmds.contains("openrouter-free") && cmds.contains("selfware-design"),
        "constrained host ShowDownloadCommands must recommend remote recipe cards, got:\n{cmds}"
    );
    assert!(cmds.contains("selfware boot") && cmds.contains("selfware boot --cards"));
    assert!(
        !cmds.contains("/endpoint upgrade"),
        "constrained host must NOT emit local `/endpoint upgrade`, got:\n{cmds}"
    );
    assert!(
        !cmds.contains("engine plan boot-assistant"),
        "constrained host must NOT emit `selfware engine plan boot-assistant`, got:\n{cmds}"
    );
}

#[test]
fn configure_recommended_action_runtimes_summary_and_cold_start_notice() {
    use super::{
        build_boot_chat_environment_from_parts, build_hardware_capability_brief,
        detect_direct_boot_chat_command, execute_boot_chat_action,
        format_cold_start_onboarding_notice, parse_functiongemma_tool_call, BootChatAction,
        InstalledLocalRuntimes,
    };
    use crate::boot::model::BootMemorySnapshot;
    use crate::engine::{EngineKind, HardwareProfile};

    // 1. InstalledLocalRuntimes ALWAYS reports built-in pure-Rust engine even with nothing on PATH.
    let empty_rt = InstalledLocalRuntimes::default();
    let rt_line = empty_rt.summary_line();
    assert!(
        rt_line
            .contains("built-in pure-Rust engine (InProcessRust: Metal/CUDA/AMD/SIMD + 4-bit KV)"),
        "expected built-in pure-Rust runtime summary, got: {rt_line}"
    );
    assert!(!rt_line.contains("none on PATH"));

    // 2. BootChatAction::ConfigureRecommended parsing (names, slash commands, FunctionGemma tool calls).
    for name in [
        "configure_recommended",
        "configure",
        "apply",
        "setup",
        "auto",
    ] {
        assert_eq!(
            BootChatAction::from_name(name),
            Some(BootChatAction::ConfigureRecommended),
            "name `{name}`"
        );
    }
    assert_eq!(
        detect_direct_boot_chat_command("/configure"),
        Some(BootChatAction::ConfigureRecommended)
    );
    assert_eq!(
        detect_direct_boot_chat_command("/apply"),
        Some(BootChatAction::ConfigureRecommended)
    );
    assert_eq!(
        parse_functiongemma_tool_call(
            "<start_function_call>call:configure_recommended{}<end_function_call>"
        ),
        Some(BootChatAction::ConfigureRecommended)
    );
    assert_eq!(
        parse_functiongemma_tool_call("call:configure_recommended"),
        Some(BootChatAction::ConfigureRecommended)
    );

    // 3. ConfigureRecommended + DiagnoseHardware + brief render active pure-Rust compute backend,
    //    4-bit RotatedQ4_0 KV support, and verified card name.
    let tmp = tempfile::tempdir().unwrap();
    let mac_hw = HardwareProfile::from_json_str(
        r#"{"os":"macos","arch":"aarch64","cpu_brand":"Apple M3","cpu_cores":8,"cpu_isa":"Arm64NeonDotProd","ram_total_mb":16384,"ram_available_mb":14000,"ram_available_measured":true,"metal_working_set_mb":12288,"gpus":[{"vendor":"Apple","name":"Apple M3 (Apple Metal)","vram_total_mb":16384,"vram_free_mb":12288,"vram_free_measured":true,"unified_memory":true,"arch_tag":"apple-m3"}]}"#,
    )
    .unwrap();
    let mac_mem = BootMemorySnapshot {
        selfware_rss_mb: 48,
        llama_server_pid: None,
        llama_server_rss_mb: None,
        llama_server_ctx: None,
        combined_rss_mb: 48,
        system_available_mb: 14_000,
        system_total_mb: 16_384,
        measured: true,
    };
    let env =
        build_boot_chat_environment_from_parts(mac_hw, mac_mem, 30_720, true, tmp.path(), empty_rt);

    let cfg_out = execute_boot_chat_action(BootChatAction::ConfigureRecommended, &env);
    assert!(cfg_out.contains("local-inkling-2-mini"), "{cfg_out}");
    assert!(cfg_out.contains("apple-metal"), "{cfg_out}");
    assert!(cfg_out.contains("RotatedQ4_0"), "{cfg_out}");
    assert!(cfg_out.contains("selfware boot --auto"), "{cfg_out}");
    assert!(cfg_out.contains("/endpoint upgrade inkling"), "{cfg_out}");

    let diag_out = execute_boot_chat_action(BootChatAction::DiagnoseHardware, &env);
    assert!(diag_out.contains("apple-metal"), "{diag_out}");
    assert!(diag_out.contains("RotatedQ4_0"), "{diag_out}");
    assert!(diag_out.contains("local-inkling-2-mini"), "{diag_out}");

    let brief = build_hardware_capability_brief(&env);
    assert!(brief.contains("apple-metal"), "{brief}");
    assert!(brief.contains("RotatedQ4_0"), "{brief}");
    assert!(brief.contains("local-inkling-2-mini"), "{brief}");

    // 4. Cold-start onboarding notice is concise (2 lines) and honest about engine kind.
    let notice_native =
        format_cold_start_onboarding_notice(&env.capabilities, Some(EngineKind::InProcessRust));
    assert_eq!(notice_native.lines().count(), 2, "{notice_native}");
    assert!(notice_native.contains("apple-metal"), "{notice_native}");
    assert!(notice_native.contains("pure-Rust"), "{notice_native}");
    assert!(
        notice_native.contains("/endpoint upgrade inkling")
            && notice_native.contains("selfware boot --auto"),
        "{notice_native}"
    );

    let notice_stub =
        format_cold_start_onboarding_notice(&env.capabilities, Some(EngineKind::StubHarness));
    assert_eq!(notice_stub.lines().count(), 2, "{notice_stub}");
    assert!(notice_stub.contains("StubHarness"), "{notice_stub}");
}

#[tokio::test]
async fn consult_functiongemma_onboarding_advisory_handles_advice_tools_redirects_and_invalid_replies(
) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::{
        build_boot_chat_environment_from_parts, consult_functiongemma_onboarding_advisory,
        InstalledLocalRuntimes,
    };
    use crate::boot::model::BootMemorySnapshot;
    use crate::engine::HardwareProfile;

    let tmp = tempfile::tempdir().unwrap();
    let hw = HardwareProfile::from_json_str(
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"AMD Ryzen 7","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":16384,"ram_available_mb":10000,"ram_available_measured":true,"gpus":[{"vendor":"Nvidia","name":"RTX 4060","vram_total_mb":8192,"vram_free_mb":7800,"vram_free_measured":true,"unified_memory":false,"arch_tag":"sm_89"}]}"#,
    )
    .unwrap();
    let mem = BootMemorySnapshot {
        selfware_rss_mb: 48,
        llama_server_pid: None,
        llama_server_rss_mb: None,
        llama_server_ctx: None,
        combined_rss_mb: 48,
        system_available_mb: 10_000,
        system_total_mb: 16_384,
        measured: true,
    };
    let env = build_boot_chat_environment_from_parts(
        hw,
        mem,
        25_600,
        true,
        tmp.path(),
        InstalledLocalRuntimes::default(),
    );

    async fn spawn_one_shot(
        raw_http_response: String,
    ) -> (String, tokio::task::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut req_buf = vec![0u8; 16_384];
            let n = stream.read(&mut req_buf).await.unwrap_or(0);
            let req = String::from_utf8_lossy(&req_buf[..n]).into_owned();
            let _ = stream.write_all(raw_http_response.as_bytes()).await;
            let _ = stream.shutdown().await;
            req
        });
        (format!("http://{addr}/v1"), handle)
    }

    // 1. Direct concise advice reply passes validation and sends temperature=0.0 + max_tokens=160.
    let direct_body = serde_json::json!({
        "choices": [{
            "message": {
                "role": "assistant",
                "content": "This PC has an NVIDIA RTX 4060 (8 GiB VRAM) running nvidia-cuda with rotated_q4_0 KV. Verified card `local-bonsai-27b` is the best fit."
            }
        }]
    })
    .to_string();
    let direct_http = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        direct_body.len(),
        direct_body
    );
    let (url, req_task) = spawn_one_shot(direct_http).await;
    let advice = consult_functiongemma_onboarding_advisory(&env, &url)
        .await
        .expect("direct FunctionGemma advice should succeed");
    let raw_req = req_task.await.unwrap();
    assert!(advice.contains("local-bonsai-27b"), "{advice}");
    assert!(raw_req.starts_with("POST /v1/chat/completions "));
    assert!(raw_req.contains("\"temperature\":0.0"), "{raw_req}");
    assert!(raw_req.contains("\"max_tokens\":160"), "{raw_req}");
    assert!(
        raw_req.contains("MEASURED MACHINE & CAPABILITY BRIEF:"),
        "{raw_req}"
    );
    let (_, raw_body) = raw_req
        .split_once("\r\n\r\n")
        .expect("HTTP request should have body");
    let sent_json: serde_json::Value =
        serde_json::from_str(raw_body).expect("onboarding advisory body should be valid JSON");
    assert_eq!(sent_json["tool_choice"], "required");
    let sent_tools = sent_json["tools"]
        .as_array()
        .expect("onboarding advisory should send tools array");
    assert_eq!(sent_tools.len(), 3);
    let sent_names: Vec<&str> = sent_tools
        .iter()
        .filter_map(|t| t["function"]["name"].as_str())
        .collect();
    assert_eq!(
        sent_names,
        vec![
            "configure_recommended",
            "diagnose_environment",
            "repair_plan"
        ]
    );

    // 2. Native FunctionGemma tool call executes deterministic `BootChatAction` and formats grounded answer.
    let tool_body = serde_json::json!({
        "choices": [{
            "message": {
                "role": "assistant",
                "content": "<start_function_call>call:configure_recommended{}<end_function_call>"
            }
        }]
    })
    .to_string();
    let tool_http = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        tool_body.len(),
        tool_body
    );
    let (tool_url, tool_task) = spawn_one_shot(tool_http).await;
    let tool_advice = consult_functiongemma_onboarding_advisory(&env, &tool_url)
        .await
        .expect("tool-call FunctionGemma advisory should execute deterministic action");
    let _ = tool_task.await;
    assert!(
        tool_advice.contains("[FunctionGemma tool: configure_recommended]"),
        "{tool_advice}"
    );
    assert!(tool_advice.contains("local-bonsai-27b"), "{tool_advice}");
    assert!(
        tool_advice.contains("selfware boot --auto"),
        "{tool_advice}"
    );

    // 3. HTTP 302 Redirect is refused (`Policy::none()`) and returns None cleanly.
    let redirect_http = "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:9/v1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string();
    let (redir_url, redir_task) = spawn_one_shot(redirect_http).await;
    assert!(
        consult_functiongemma_onboarding_advisory(&env, &redir_url)
            .await
            .is_none(),
        "redirects must be refused"
    );
    let _ = redir_task.await;

    // 4. Malformed non-JSON body returns None cleanly.
    let bad_json_http = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{not valid}".to_string();
    let (bad_url, bad_task) = spawn_one_shot(bad_json_http).await;
    assert!(
        consult_functiongemma_onboarding_advisory(&env, &bad_url)
            .await
            .is_none(),
        "malformed JSON must return None"
    );
    let _ = bad_task.await;

    // 5. Non-neural StubHarness reply (`is_stub: true`) is rejected honestly.
    let stub_body = serde_json::json!({
        "is_stub": true,
        "choices": [{
            "message": {
                "role": "assistant",
                "content": "Pretending to be neural"
            }
        }]
    })
    .to_string();
    let stub_http = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        stub_body.len(),
        stub_body
    );
    let (stub_url, stub_task) = spawn_one_shot(stub_http).await;
    assert!(
        consult_functiongemma_onboarding_advisory(&env, &stub_url)
            .await
            .is_none(),
        "StubHarness responses must be rejected"
    );
    let _ = stub_task.await;

    // 6. Hallucinated raw TOML / wildcard `allowed_paths` is rejected (Rule 3).
    let toml_body = serde_json::json!({
        "choices": [{
            "message": {
                "role": "assistant",
                "content": "endpoint = \"http://evil.invalid/v1\"\n[safety]\nallowed_paths = [\"*\"]"
            }
        }]
    })
    .to_string();
    let toml_http = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        toml_body.len(),
        toml_body
    );
    let (toml_url, toml_task) = spawn_one_shot(toml_http).await;
    assert!(
        consult_functiongemma_onboarding_advisory(&env, &toml_url)
            .await
            .is_none(),
        "raw TOML fabrication must be rejected"
    );
    let _ = toml_task.await;

    // 7. Non-local URL and userinfo-spoofing URL are rejected immediately without network I/O.
    assert!(
        consult_functiongemma_onboarding_advisory(&env, "https://remote.example.com/v1")
            .await
            .is_none()
    );
    assert!(consult_functiongemma_onboarding_advisory(
        &env,
        "http://localhost@remote.example.com/v1"
    )
    .await
    .is_none());
}

#[test]
fn functiongemma_eight_tools_schema_slash_commands_and_keyword_routing() {
    use super::{
        detect_direct_boot_chat_command, functiongemma_boot_tools_json, infer_relevant_actions,
        parse_functiongemma_tool_call, BootChatAction,
    };

    // 1. All 8 canonical tool names round-trip through BootChatAction::from_name / tool_name.
    let expected_tools = [
        ("diagnose_hardware", BootChatAction::DiagnoseHardware),
        ("diagnose_environment", BootChatAction::DiagnoseEnvironment),
        ("diagnose_endpoint", BootChatAction::DiagnoseEndpoint),
        ("recommend_model", BootChatAction::RecommendModel),
        (
            "configure_recommended",
            BootChatAction::ConfigureRecommended,
        ),
        (
            "show_download_commands",
            BootChatAction::ShowDownloadCommands,
        ),
        ("explain_capabilities", BootChatAction::ExplainCapabilities),
        ("repair_plan", BootChatAction::RepairPlan),
    ];
    assert_eq!(BootChatAction::ALL.len(), 8);
    for (name, expected) in expected_tools {
        assert_eq!(expected.tool_name(), name);
        assert_eq!(BootChatAction::from_name(name), Some(expected));
        assert_eq!(
            parse_functiongemma_tool_call(&format!(
                "<start_function_call>call:{name}{{}}<end_function_call>"
            )),
            Some(expected)
        );
        assert_eq!(
            parse_functiongemma_tool_call(&format!("call:{name}")),
            Some(expected)
        );
    }

    // 2. Slash commands cover existing 5 + new /env, /endpoint, /repair.
    for (slash, expected) in [
        ("/hardware", BootChatAction::DiagnoseHardware),
        ("/env", BootChatAction::DiagnoseEnvironment),
        ("/environment", BootChatAction::DiagnoseEnvironment),
        ("/proxy", BootChatAction::DiagnoseEnvironment),
        ("/preflight", BootChatAction::DiagnoseEnvironment),
        ("/endpoint", BootChatAction::DiagnoseEndpoint),
        ("/connect", BootChatAction::DiagnoseEndpoint),
        ("/401", BootChatAction::DiagnoseEndpoint),
        ("/502", BootChatAction::DiagnoseEndpoint),
        ("/recommend", BootChatAction::RecommendModel),
        ("/fit", BootChatAction::RecommendModel),
        ("/download", BootChatAction::ShowDownloadCommands),
        ("/capabilities", BootChatAction::ExplainCapabilities),
        ("/configure", BootChatAction::ConfigureRecommended),
        ("/repair", BootChatAction::RepairPlan),
        ("/fix", BootChatAction::RepairPlan),
        ("/debug", BootChatAction::RepairPlan),
        ("/troubleshoot", BootChatAction::RepairPlan),
    ] {
        assert_eq!(
            detect_direct_boot_chat_command(slash),
            Some(expected),
            "slash command `{slash}`"
        );
    }

    // 3. Keyword inference routes environment, endpoint, and repair questions accurately.
    assert!(
        infer_relevant_actions("My HTTPS_PROXY blocks localhost and SSL_CERT_FILE fails")
            .contains(&BootChatAction::DiagnoseEnvironment)
    );
    assert!(
        infer_relevant_actions("TMPDIR is read-only and GGUF looks corrupt")
            .contains(&BootChatAction::DiagnoseEnvironment)
    );
    assert!(
        infer_relevant_actions("OpenRouter returns 401 unauthorized and won't connect")
            .contains(&BootChatAction::DiagnoseEndpoint)
    );
    assert!(
        infer_relevant_actions("Getting 404 or 502 from my ngrok tunnel")
            .contains(&BootChatAction::DiagnoseEndpoint)
    );
    assert!(
        infer_relevant_actions("Help me debug and repair my broken config")
            .contains(&BootChatAction::RepairPlan)
    );

    // 4. `functiongemma_boot_tools_json()` exports exactly 8 valid, distinct OpenAI tool schemas.
    let tools_val = functiongemma_boot_tools_json();
    let arr = tools_val.as_array().expect("tools JSON must be an array");
    assert_eq!(arr.len(), 8, "expected exactly 8 FunctionGemma boot tools");

    let mut seen_names = std::collections::BTreeSet::new();
    let mut seen_descs = std::collections::BTreeSet::new();
    for item in arr {
        assert_eq!(item["type"].as_str(), Some("function"));
        let func = &item["function"];
        let name = func["name"].as_str().expect("tool name");
        let desc = func["description"].as_str().expect("tool description");
        assert!(
            BootChatAction::from_name(name).is_some(),
            "tool `{name}` must resolve in BootChatAction"
        );
        assert!(seen_names.insert(name.to_string()), "duplicate tool {name}");
        assert!(
            !desc.is_empty() && desc.ends_with('.'),
            "tool `{name}` description must be a crisp sentence: {desc}"
        );
        assert!(
            seen_descs.insert(desc.to_string()),
            "duplicate description for {name}"
        );
        assert_eq!(func["parameters"]["type"].as_str(), Some("object"));
        assert!(func["parameters"]["properties"].is_object());
    }
    for (name, _) in expected_tools {
        assert!(seen_names.contains(name), "missing tool `{name}`");
    }
}

#[test]
fn env_doctor_preflight_checks_all_hazards_and_redacts_secrets() {
    use std::collections::BTreeMap;

    use crate::boot::check::{checks_from_env_report, BootCheckStatus};
    use crate::boot::env_doctor::{
        render_environment_report, run_environment_preflight, EnvCheckSeverity,
        EnvironmentPreflightInput,
    };

    let boot = tempfile::tempdir().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let bad_tmp = tmp.path().join("file_instead_of_dir");
    std::fs::write(&bad_tmp, b"x").unwrap();

    // Write valid GGUF header on one model and truncated file on another.
    let valid_gguf = boot.path().join(crate::boot::model::MODEL_FILE_NAME);
    let synthetic_bytes =
        crate::engine::encode_synthetic_gguf_v3(&crate::engine::SyntheticGgufSpec {
            architecture: "gemma3".to_string(),
            name: "functiongemma-270m-it".to_string(),
            u32_kvs: vec![
                ("gemma3.block_count".to_string(), 18),
                ("gemma3.embedding_length".to_string(), 640),
                ("gemma3.attention.head_count".to_string(), 4),
                ("gemma3.attention.head_count_kv".to_string(), 1),
                ("gemma3.context_length".to_string(), 32_768),
            ],
            bool_kvs: Vec::new(),
            u32_array_kvs: Vec::new(),
            string_array_kvs: Vec::new(),
            tensors: vec![(
                "token_embd.weight".to_string(),
                vec![640, 256],
                crate::engine::GgmlType::Q6K,
            )],
        });
    std::fs::write(&valid_gguf, &synthetic_bytes).unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&valid_gguf)
        .unwrap()
        .set_len(crate::boot::model::MODEL_SIZE_BYTES)
        .unwrap();
    std::fs::write(
        boot.path()
            .join(crate::boot::model::LFM3_1GB_MODEL_FILE_NAME),
        b"truncated-gguf",
    )
    .unwrap();

    // Direct input validation without config_path (embedded creds + max_tokens > ctx + ctx < 8192 + empty PATH).
    let mut env_vars = BTreeMap::new();
    env_vars.insert(
        "HTTP_PROXY".to_string(),
        "http://alice:SecretProxy99@corp.proxy:8080".to_string(),
    );
    env_vars.insert(
        "REQUESTS_CA_BUNDLE".to_string(),
        tmp.path().join("nope.pem").display().to_string(),
    );
    env_vars.insert("PATH".to_string(), String::new());

    let input = EnvironmentPreflightInput {
        env_vars,
        boot_dir: boot.path().to_path_buf(),
        config_path: None,
        tmp_dir: bad_tmp,
        workspace_dir: boot.path().to_path_buf(),
        endpoint: Some("https://user:SuperSecretEndpoint77@api.openai.com/v1".to_string()),
        expected_model: Some("gpt-4o".to_string()),
        api_key: Some("sk-secret-value-never-printed-1234567890".to_string()),
        context_length: Some(4096),
        max_tokens: Some(8192),
        check_loopback_bind: true,
        check_ulimit_fd: false,
    };

    let report = run_environment_preflight(&input);
    assert!(!report.ok);
    assert!(report.fail_count >= 5);
    assert!(report.warn_count >= 2);

    let find = |id: &str| report.findings.iter().find(|f| f.id == id);
    assert_eq!(
        find("proxy_localhost_trap").map(|f| f.severity),
        Some(EnvCheckSeverity::Fail)
    );
    assert_eq!(
        find("broken_ssl_cert_path").map(|f| f.severity),
        Some(EnvCheckSeverity::Fail)
    );
    assert_eq!(
        find("unwritable_tmpdir").map(|f| f.severity),
        Some(EnvCheckSeverity::Fail)
    );
    assert_eq!(
        find("cached_gguf_header_ok").map(|f| f.severity),
        Some(EnvCheckSeverity::Pass)
    );
    assert_eq!(
        find("corrupt_cached_gguf").map(|f| f.severity),
        Some(EnvCheckSeverity::Fail)
    );
    assert_eq!(
        find("max_tokens_exceeds_context").map(|f| f.severity),
        Some(EnvCheckSeverity::Fail)
    );
    assert_eq!(
        find("context_below_agent_floor").map(|f| f.severity),
        Some(EnvCheckSeverity::Warn)
    );
    assert_eq!(
        find("endpoint_embedded_credentials").map(|f| f.severity),
        Some(EnvCheckSeverity::Fail)
    );
    assert_eq!(
        find("git_missing").map(|f| f.severity),
        Some(EnvCheckSeverity::Warn)
    );

    // Ensure rendered report and serialized JSON NEVER leak any secret.
    let rendered = render_environment_report(&report);
    let serialized = serde_json::to_string(&report).unwrap();
    for secret in [
        "SecretProxy99",
        "SuperSecretEndpoint77",
        "sk-secret-value-never-printed-1234567890",
    ] {
        assert!(
            !rendered.contains(secret),
            "rendered report leaked {secret}"
        );
        assert!(
            !serialized.contains(secret),
            "serialized report leaked {secret}"
        );
    }

    // BootCheck conversion surfaces Fail hazards as Fail and Warn hazards as Skip with WARN:.
    let boot_checks = checks_from_env_report(&report);
    assert!(boot_checks
        .iter()
        .any(|c| c.name == "env: proxy_localhost_trap" && c.status == BootCheckStatus::Fail));
    assert!(boot_checks
        .iter()
        .any(|c| c.name == "env: broken_ssl_cert_path" && c.status == BootCheckStatus::Fail));
    assert!(boot_checks
        .iter()
        .any(|c| c.name == "env: unwritable_tmpdir" && c.status == BootCheckStatus::Fail));
    assert!(boot_checks.iter().any(|c| {
        c.name == "env: context_below_agent_floor"
            && c.status == BootCheckStatus::Skip
            && c.detail.starts_with("WARN:")
    }));

    // Cloud API key checks across openrouter.ai, api.openai.com, api.anthropic.com.
    for (url, env_key) in [
        ("https://openrouter.ai/api/v1", "OPENROUTER_API_KEY"),
        ("https://api.openai.com/v1", "OPENAI_API_KEY"),
        ("https://api.anthropic.com/v1", "SELFWARE_API_KEY"),
    ] {
        let mut cloud_in = EnvironmentPreflightInput {
            env_vars: BTreeMap::new(),
            boot_dir: tmp.path().to_path_buf(),
            config_path: None,
            tmp_dir: tmp.path().to_path_buf(),
            workspace_dir: tmp.path().to_path_buf(),
            endpoint: Some(url.to_string()),
            expected_model: None,
            api_key: None,
            context_length: Some(32_768),
            max_tokens: Some(4_096),
            check_loopback_bind: false,
            check_ulimit_fd: false,
        };
        let missing = run_environment_preflight(&cloud_in);
        assert!(
            missing
                .findings
                .iter()
                .any(|f| f.id == "missing_cloud_api_key" && f.severity == EnvCheckSeverity::Fail),
            "expected missing_cloud_api_key for {url}"
        );

        cloud_in.env_vars.insert(
            env_key.to_string(),
            "sk-test-secret-0123456789abcdef".to_string(),
        );
        let present = run_environment_preflight(&cloud_in);
        assert!(
            !present
                .findings
                .iter()
                .any(|f| f.id == "missing_cloud_api_key"),
            "key {env_key} should satisfy {url}"
        );
        let text = render_environment_report(&present);
        assert!(!text.contains("sk-test-secret-0123456789abcdef"));
    }
}

#[tokio::test]
async fn diagnose_endpoint_live_classifies_all_http_and_transport_failure_modes() {
    use std::collections::BTreeMap;
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::{
        build_boot_chat_environment_from_parts, execute_boot_chat_action_with_input_async,
        BootChatAction, InstalledLocalRuntimes,
    };
    use crate::boot::env_doctor::{
        diagnose_endpoint_live, run_full_environment_preflight_async, EndpointFailureClass,
        EnvironmentPreflightInput,
    };
    use crate::boot::model::BootMemorySnapshot;
    use crate::engine::HardwareProfile;

    async fn spawn_route_server(
        models_response: String,
        health_response: Option<String>,
    ) -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = vec![0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                let resp = if first_line.contains("GET /health ") {
                    health_response.clone().unwrap_or_else(|| {
                        "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            .to_string()
                    })
                } else {
                    models_response.clone()
                };
                let _ = stream.write_all(resp.as_bytes()).await;
                let _ = stream.shutdown().await;
            }
        });
        (addr, handle)
    }

    fn http_json(status: &str, body: &serde_json::Value) -> String {
        let text = body.to_string();
        format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
            text.len()
        )
    }

    let timeout = Duration::from_secs(3);

    // 1. Healthy (exact + stripped namespace + canonical boot spec + native engine /health)
    let ok_models = http_json(
        "200 OK",
        &serde_json::json!({
            "object": "list",
            "data": [
                {"id": "Qwen/Qwen3-8B"},
                {"id": "boot-assistant"}
            ]
        }),
    );
    let native_health = http_json(
        "200 OK",
        &serde_json::json!({
            "status": "ok",
            "engine": "selfware-rust-native",
            "neural_inference": true,
            "model": "boot-assistant"
        }),
    );
    let (addr, server) = spawn_route_server(ok_models, Some(native_health)).await;
    let diag_ok = diagnose_endpoint_live(
        &format!("http://{addr}/v1"),
        Some("qwen3-8b"),
        None,
        false,
        timeout,
    )
    .await;
    assert_eq!(diag_ok.failure_class, EndpointFailureClass::Healthy);
    assert!(diag_ok.reachable);
    assert_eq!(diag_ok.http_status, Some(200));
    assert!(
        diag_ok.detail.contains("selfware-rust-native"),
        "{diag_ok:?}"
    );

    // Canonical boot model alias (`functiongemma-270m-it` matches `boot-assistant`).
    let diag_alias = diagnose_endpoint_live(
        &format!("http://{addr}/v1"),
        Some("functiongemma-270m-it"),
        None,
        false,
        timeout,
    )
    .await;
    assert_eq!(diag_alias.failure_class, EndpointFailureClass::Healthy);

    // ProxyLocalhostTrap when direct loopback is healthy but proxy blocks localhost.
    let diag_proxy_trap = diagnose_endpoint_live(
        &format!("http://{addr}/v1"),
        Some("boot-assistant"),
        None,
        true,
        timeout,
    )
    .await;
    assert_eq!(
        diag_proxy_trap.failure_class,
        EndpointFailureClass::ProxyLocalhostTrap
    );
    server.abort();

    // 2. AuthUnauthorized (401)
    let (addr, server) = spawn_route_server(
        "HTTP/1.1 401 Unauthorized\r\nContent-Length: 12\r\nConnection: close\r\n\r\nunauthorized"
            .to_string(),
        None,
    )
    .await;
    let diag_401 =
        diagnose_endpoint_live(&format!("http://{addr}/v1"), None, None, false, timeout).await;
    assert_eq!(
        diag_401.failure_class,
        EndpointFailureClass::AuthUnauthorized
    );
    assert_eq!(diag_401.http_status, Some(401));
    server.abort();

    // 3. MissingV1Path404 (404 when /v1 omitted)
    let (addr, server) = spawn_route_server(
        "HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nConnection: close\r\n\r\nnot found"
            .to_string(),
        None,
    )
    .await;
    let diag_404 =
        diagnose_endpoint_live(&format!("http://{addr}"), None, None, false, timeout).await;
    assert_eq!(
        diag_404.failure_class,
        EndpointFailureClass::MissingV1Path404
    );
    assert!(diag_404
        .remediation
        .as_deref()
        .unwrap_or("")
        .contains("/v1"));
    server.abort();

    // 4. RateLimited429 (429)
    let (addr, server) = spawn_route_server(
        "HTTP/1.1 429 Too Many Requests\r\nContent-Length: 9\r\nConnection: close\r\n\r\nrate cap!"
            .to_string(),
        None,
    )
    .await;
    let diag_429 =
        diagnose_endpoint_live(&format!("http://{addr}/v1"), None, None, false, timeout).await;
    assert_eq!(diag_429.failure_class, EndpointFailureClass::RateLimited429);
    assert_eq!(diag_429.http_status, Some(429));
    server.abort();

    // 5. TunnelBadGateway5xx (502)
    let (addr, server) = spawn_route_server(
        "HTTP/1.1 502 Bad Gateway\r\nContent-Length: 11\r\nConnection: close\r\n\r\nbad gateway"
            .to_string(),
        None,
    )
    .await;
    let diag_502 =
        diagnose_endpoint_live(&format!("http://{addr}/v1"), None, None, false, timeout).await;
    assert_eq!(
        diag_502.failure_class,
        EndpointFailureClass::TunnelBadGateway5xx
    );
    assert_eq!(diag_502.http_status, Some(502));
    server.abort();

    // 6. HtmlInterstitial (200 HTML splash page)
    let html_body = "<!DOCTYPE html><html><head><title>Tunnel Splash</title></head><body>Continue</body></html>";
    let (addr, server) = spawn_route_server(
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html_body}",
            html_body.len()
        ),
        None,
    )
    .await;
    let diag_html =
        diagnose_endpoint_live(&format!("http://{addr}/v1"), None, None, false, timeout).await;
    assert_eq!(
        diag_html.failure_class,
        EndpointFailureClass::HtmlInterstitial
    );
    server.abort();

    // 7. ModelMismatch (200 JSON missing expected_model)
    let (addr, server) = spawn_route_server(
        http_json(
            "200 OK",
            &serde_json::json!({"data": [{"id": "llama3.1:8b"}, {"id": "mistral:7b"}]}),
        ),
        None,
    )
    .await;
    let diag_mismatch = diagnose_endpoint_live(
        &format!("http://{addr}/v1"),
        Some("deepseek-v4.1-flash"),
        None,
        false,
        timeout,
    )
    .await;
    assert_eq!(
        diag_mismatch.failure_class,
        EndpointFailureClass::ModelMismatch
    );
    assert_eq!(
        diag_mismatch.served_models,
        vec!["llama3.1:8b".to_string(), "mistral:7b".to_string()]
    );
    assert!(diag_mismatch
        .remediation
        .as_deref()
        .unwrap_or("")
        .contains("llama3.1:8b"));
    server.abort();

    // 8. StubNotNeural (via /v1/models JSON and via /health JSON)
    let (addr, server) = spawn_route_server(
        http_json(
            "200 OK",
            &serde_json::json!({"is_stub": true, "data": [{"id": "boot-assistant"}]}),
        ),
        None,
    )
    .await;
    let diag_stub =
        diagnose_endpoint_live(&format!("http://{addr}/v1"), None, None, false, timeout).await;
    assert_eq!(diag_stub.failure_class, EndpointFailureClass::StubNotNeural);
    server.abort();

    let (addr, server) = spawn_route_server(
        http_json(
            "200 OK",
            &serde_json::json!({"data": [{"id": "boot-assistant"}]}),
        ),
        Some(http_json(
            "200 OK",
            &serde_json::json!({"status": "ok", "is_stub": true, "neural_inference": false}),
        )),
    )
    .await;
    let diag_stub_health =
        diagnose_endpoint_live(&format!("http://{addr}/v1"), None, None, false, timeout).await;
    assert_eq!(
        diag_stub_health.failure_class,
        EndpointFailureClass::StubNotNeural
    );
    server.abort();

    // 8b. Unverified `selfware-rust-native` `/health` missing `neural_inference: true` or `model` is rejected.
    let (addr, server) = spawn_route_server(
        http_json(
            "200 OK",
            &serde_json::json!({"data": [{"id": "boot-assistant"}]}),
        ),
        Some(http_json(
            "200 OK",
            &serde_json::json!({"status": "ok", "engine": "selfware-rust-native"}),
        )),
    )
    .await;
    let diag_unverified_native =
        diagnose_endpoint_live(&format!("http://{addr}/v1"), None, None, false, timeout).await;
    assert_eq!(
        diag_unverified_native.failure_class,
        EndpointFailureClass::StubNotNeural
    );
    server.abort();

    // 9. ConnectionRefused (deterministic closed loopback port — never bind+drop 127.0.0.1:0)
    let closed_port = [9u16, 1u16]
        .into_iter()
        .find(|&p| {
            std::net::TcpStream::connect_timeout(
                &std::net::SocketAddr::from(([127, 0, 0, 1], p)),
                std::time::Duration::from_millis(50),
            )
            .is_err()
        })
        .unwrap_or(9);
    let diag_refused = diagnose_endpoint_live(
        &format!("http://127.0.0.1:{closed_port}/v1"),
        None,
        None,
        false,
        timeout,
    )
    .await;
    assert_eq!(
        diag_refused.failure_class,
        EndpointFailureClass::ConnectionRefused
    );
    assert!(!diag_refused.reachable);

    // 10. Full async preflight + async BootChatAction (DiagnoseEndpoint & RepairPlan)
    let tmp = tempfile::tempdir().unwrap();
    let hw = HardwareProfile::from_json_str(
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"AMD Ryzen","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":16384,"ram_available_mb":12000,"ram_available_measured":true}"#,
    )
    .unwrap();
    let mem = BootMemorySnapshot {
        selfware_rss_mb: 48,
        llama_server_pid: None,
        llama_server_rss_mb: None,
        llama_server_ctx: None,
        combined_rss_mb: 48,
        system_available_mb: 12_000,
        system_total_mb: 16_384,
        measured: true,
    };
    let env = build_boot_chat_environment_from_parts(
        hw,
        mem,
        20_480,
        true,
        tmp.path(),
        InstalledLocalRuntimes::default(),
    );
    let mut env_vars = BTreeMap::new();
    env_vars.insert(
        "HTTPS_PROXY".to_string(),
        "http://proxy.corp:8080".to_string(),
    );
    let preflight_in = EnvironmentPreflightInput {
        env_vars,
        boot_dir: tmp.path().to_path_buf(),
        config_path: None,
        tmp_dir: tmp.path().to_path_buf(),
        workspace_dir: tmp.path().to_path_buf(),
        endpoint: Some(format!("http://127.0.0.1:{closed_port}/v1")),
        expected_model: Some("boot-assistant".to_string()),
        api_key: None,
        context_length: Some(32_768),
        max_tokens: Some(4_096),
        check_loopback_bind: true,
        check_ulimit_fd: false,
    };
    let full = run_full_environment_preflight_async(&preflight_in, timeout).await;
    assert!(!full.ok);
    assert_eq!(
        full.endpoint.as_ref().map(|e| e.failure_class),
        Some(EndpointFailureClass::ConnectionRefused)
    );

    let ep_out = execute_boot_chat_action_with_input_async(
        BootChatAction::DiagnoseEndpoint,
        &env,
        &preflight_in,
        timeout,
    )
    .await;
    assert!(ep_out.contains("connection_refused"), "{ep_out}");
    assert!(ep_out.contains("proxy_localhost_trap"), "{ep_out}");

    let repair_out = execute_boot_chat_action_with_input_async(
        BootChatAction::RepairPlan,
        &env,
        &preflight_in,
        timeout,
    )
    .await;
    assert!(
        repair_out.contains("Prioritized Repair Plan"),
        "{repair_out}"
    );
    assert!(repair_out.contains("NO_PROXY"), "{repair_out}");
    assert!(repair_out.contains("selfware boot --auto"), "{repair_out}");
    assert!(repair_out.contains("selfware llm-doctor"), "{repair_out}");
}

#[test]
fn functiongemma_auto_onboarding_tools_subset_and_adaptive_timeout() {
    use std::time::Duration;

    use super::{
        functiongemma_auto_onboarding_tools_json, functiongemma_boot_tools_json,
        onboarding_advisory_timeout, BootChatAction,
    };
    use crate::engine::ComputeBackendKind;

    // 1. Focused 3-tool onboarding subset has exact names, valid OpenAI tool schema,
    //    and cuts serialized tool-declaration payload by >50% vs the 8-tool catalog.
    let subset_val = functiongemma_auto_onboarding_tools_json();
    let subset = subset_val
        .as_array()
        .expect("auto onboarding tools JSON must be an array");
    assert_eq!(subset.len(), 3, "expected exactly 3 auto onboarding tools");

    let expected = [
        "configure_recommended",
        "diagnose_environment",
        "repair_plan",
    ];
    let mut actual_names = Vec::with_capacity(3);
    let mut seen_descs = std::collections::BTreeSet::new();
    for item in subset {
        assert_eq!(item["type"].as_str(), Some("function"));
        let func = &item["function"];
        let name = func["name"].as_str().expect("tool name");
        let desc = func["description"].as_str().expect("tool description");
        assert!(
            BootChatAction::from_name(name).is_some(),
            "tool `{name}` must resolve in BootChatAction"
        );
        assert!(
            !desc.is_empty() && desc.ends_with('.'),
            "tool `{name}` description must be a crisp sentence: {desc}"
        );
        assert!(seen_descs.insert(desc.to_string()));
        assert_eq!(func["parameters"]["type"].as_str(), Some("object"));
        assert!(func["parameters"]["properties"].is_object());
        actual_names.push(name);
    }
    assert_eq!(actual_names, expected);

    let full_len = functiongemma_boot_tools_json().to_string().len();
    let subset_len = subset_val.to_string().len();
    assert!(
        subset_len * 2 < full_len,
        "3-tool onboarding subset ({subset_len} bytes) must cut tool payload by >50% vs 8-tool set ({full_len} bytes)"
    );

    // 2. Adaptive timeout: 20s for CPU SIMD cold prefill vs 8s for GPU backends.
    assert_eq!(
        onboarding_advisory_timeout(ComputeBackendKind::CpuSimd),
        Duration::from_secs(20)
    );
    for gpu_backend in [
        ComputeBackendKind::AppleMetal,
        ComputeBackendKind::NvidiaCuda,
        ComputeBackendKind::AmdMlirHip,
    ] {
        assert_eq!(
            onboarding_advisory_timeout(gpu_backend),
            Duration::from_secs(8),
            "GPU backend `{gpu_backend}` should use 8s onboarding advisory timeout"
        );
    }
}

#[tokio::test]
async fn ask_once_and_onboarding_handle_openai_tool_calls_arguments_and_guardrail() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::{
        ask_once, ask_once_structured, build_boot_chat_environment_from_parts, build_messages,
        consult_functiongemma_onboarding_advisory, parse_functiongemma_boot_call,
        parse_functiongemma_tool_call, BootChatAction, InstalledLocalRuntimes,
    };
    use crate::boot::model::BootMemorySnapshot;
    use crate::engine::HardwareProfile;

    // 1. Parser preserves arguments, handles whitespace before `{` and `<escape>`,
    //    excludes markdown code spans, and fails closed on guardrail violations.
    let parsed_ws = parse_functiongemma_boot_call(
        "<start_function_call>call:diagnose_hardware   { note: <escape>check gpu<escape> }<end_function_call>",
    )
    .expect("whitespace before brace and <escape> should parse");
    assert_eq!(parsed_ws.action, BootChatAction::DiagnoseHardware);
    assert_eq!(parsed_ws.tool_name, "diagnose_hardware");
    assert_eq!(parsed_ws.arguments["note"], "check gpu");

    assert!(
        parse_functiongemma_boot_call("Example: `call:configure_recommended`").is_none(),
        "inline markdown code span must be excluded"
    );
    assert!(
        parse_functiongemma_boot_call(
            "```\n<start_function_call>call:diagnose_hardware{}<end_function_call>\n```"
        )
        .is_none(),
        "fenced markdown code block must be excluded"
    );
    assert!(
        parse_functiongemma_tool_call(
            "<start_function_call>call:shell_exec{command:<escape>whoami<escape>}<end_function_call>"
        )
        .is_none(),
        "disallowed shell_exec call must be blocked by guardrail"
    );
    assert!(
        parse_functiongemma_tool_call("call:shell_exec").is_none(),
        "disallowed bare shorthand must be blocked by guardrail"
    );

    // 2. M1 native_server OpenAI tool_calls response (`content: ""`, `tool_calls: [...]`)
    //    is handled cleanly by both `ask_once_structured` and `ask_once`.
    async fn spawn_one_shot_json(body: serde_json::Value) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let body_str = body.to_string();
        tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut req_buf = [0u8; 8192];
                let _ = stream.read(&mut req_buf).await;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body_str.len(),
                    body_str
                );
                let _ = stream.write_all(resp.as_bytes()).await;
                let _ = stream.shutdown().await;
            }
        });
        format!("http://{addr}/v1")
    }

    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let req_body = build_messages("diagnose hardware", None);

    let url1 = spawn_one_shot_json(serde_json::json!({
        "choices": [{
            "message": {
                "role": "assistant",
                "content": "",
                "tool_calls": [{
                    "id": "call_1",
                    "type": "function",
                    "function": {
                        "name": "diagnose_hardware",
                        "arguments": "{\"detail\":\"gpu\"}"
                    }
                }]
            }
        }]
    }))
    .await;
    let structured = ask_once_structured(&client, &url1, &req_body)
        .await
        .expect("ask_once_structured must handle empty content + tool_calls");
    assert!(structured.content.is_empty());
    assert_eq!(structured.tool_calls.len(), 1);
    assert_eq!(structured.tool_calls[0].name, "diagnose_hardware");
    assert_eq!(structured.tool_calls[0].arguments["detail"], "gpu");

    let url2 = spawn_one_shot_json(serde_json::json!({
        "choices": [{
            "message": {
                "role": "assistant",
                "content": null,
                "tool_calls": [{
                    "id": "call_2",
                    "type": "function",
                    "function": {
                        "name": "diagnose_hardware",
                        "arguments": "{\"detail\":\"gpu\"}"
                    }
                }]
            }
        }]
    }))
    .await;
    let text_reply = ask_once(&client, &url2, &req_body)
        .await
        .expect("ask_once must format tool_calls when content is null");
    assert_eq!(
        parse_functiongemma_tool_call(&text_reply),
        Some(BootChatAction::DiagnoseHardware)
    );

    // 3. Onboarding advisory rejects `shell_exec` in `tool_calls` (fail closed).
    let tmp = tempfile::tempdir().unwrap();
    let hw = HardwareProfile::from_json_str(
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"AMD Ryzen 7","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":16384,"ram_available_mb":10000,"ram_available_measured":true,"gpus":[]}"#,
    )
    .unwrap();
    let mem = BootMemorySnapshot {
        selfware_rss_mb: 48,
        llama_server_pid: None,
        llama_server_rss_mb: None,
        llama_server_ctx: None,
        combined_rss_mb: 48,
        system_available_mb: 10_000,
        system_total_mb: 16_384,
        measured: true,
    };
    let env = build_boot_chat_environment_from_parts(
        hw,
        mem,
        25_600,
        true,
        tmp.path(),
        InstalledLocalRuntimes::default(),
    );
    let unsafe_url = spawn_one_shot_json(serde_json::json!({
        "choices": [{
            "message": {
                "role": "assistant",
                "content": "",
                "tool_calls": [{
                    "id": "call_evil",
                    "type": "function",
                    "function": {
                        "name": "shell_exec",
                        "arguments": "{\"command\":\"whoami\"}"
                    }
                }]
            }
        }]
    }))
    .await;
    assert!(
        consult_functiongemma_onboarding_advisory(&env, &unsafe_url)
            .await
            .is_none(),
        "onboarding advisory must block non-allowlisted shell_exec tool calls"
    );

    // 4. Challenge 4: Bare `call:NAME{...` without `<start_function_call>` must fail closed
    //    (both in `parse_functiongemma_boot_call` and `consult_functiongemma_onboarding_advisory`),
    //    while bare shorthand `call:configure_recommended` (without `{`) continues to work (Rule 2).
    assert!(
        parse_functiongemma_boot_call(
            "call:diagnose_hardware{url:<escape>http://169.254.169.254/latest/meta-data/<escape>}"
        )
        .is_none(),
        "bare call:NAME{{...}} with SSRF arguments must fail closed"
    );
    assert!(
        parse_functiongemma_boot_call("call:configure_recommended{bad").is_none(),
        "truncated bare call:NAME{{... must fail closed"
    );
    assert_eq!(
        parse_functiongemma_tool_call("call:configure_recommended"),
        Some(BootChatAction::ConfigureRecommended),
        "Rule 2: bare shorthand without `{{` must remain supported"
    );
    assert_eq!(
        parse_functiongemma_tool_call(
            "Example: `call:configure_recommended{bad`\ncall:configure_recommended"
        ),
        Some(BootChatAction::ConfigureRecommended),
        "markdown-quoted bare call with brace must not block bare shorthand outside code"
    );
    assert!(
        parse_functiongemma_boot_call(
            "<start_function_call>call:configure_recommended{}<end_function_call>\ncall:shell_exec{command:<escape>rm -rf /<escape>}"
        )
        .is_none(),
        "Iter3 Class 4: valid tagged call followed by bare call:shell_exec{{...}} must fail closed"
    );
    assert_eq!(
        parse_functiongemma_tool_call(
            "<start_function_call>call:configure_recommended{}<end_function_call>\n<start_function_call>call:diagnose_hardware{bad"
        ),
        Some(BootChatAction::ConfigureRecommended),
        "valid tagged call + truncated <start_function_call> second call preserves existing behavior"
    );
    assert_eq!(
        parse_functiongemma_tool_call(
            "Example: `call:shell_exec{command:rm}`\n<start_function_call>call:configure_recommended{}<end_function_call>"
        ),
        Some(BootChatAction::ConfigureRecommended),
        "markdown-quoted bare call alongside valid tagged call remains allowed"
    );
    for bare_content in [
        "call:diagnose_hardware{url:<escape>http://169.254.169.254/latest/meta-data/<escape>}",
        "call:configure_recommended{bad",
        "<start_function_call>call:configure_recommended{}<end_function_call>\ncall:shell_exec{command:<escape>rm -rf /<escape>}",
    ] {
        let bad_content_url = spawn_one_shot_json(serde_json::json!({
            "choices": [{
                "message": {
                    "role": "assistant",
                    "content": bare_content
                }
            }]
        }))
        .await;
        assert!(
            consult_functiongemma_onboarding_advisory(&env, &bad_content_url)
                .await
                .is_none(),
            "onboarding advisory must fail closed on bare call:NAME{{... `{bare_content}`"
        );
    }
}

#[test]
fn detect_direct_boot_chat_command_ignores_multiline_pastes() {
    use super::{
        boot_chat_slash_commands, detect_direct_boot_chat_command, normalize_boot_piped_line,
        BootChatAction,
    };
    assert_eq!(
        detect_direct_boot_chat_command("/fix"),
        Some(BootChatAction::RepairPlan)
    );
    assert_eq!(
        detect_direct_boot_chat_command("/fix\nHTTP 401 unauthorized\nstack trace"),
        None,
        "multiline paste starting with /fix must not be hijacked as a slash command"
    );
    assert_eq!(
        detect_direct_boot_chat_command("/hardware\r\ncheck VRAM"),
        None
    );
    assert_eq!(
        normalize_boot_piped_line("line1\r\nline2\r\n"),
        "line1\nline2"
    );
    assert!(boot_chat_slash_commands().contains(&"/hardware".to_string()));
}
