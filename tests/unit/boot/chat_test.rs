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
    let mut gpu_hw = HardwareProfile::from_json_str(
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"AMD Ryzen 7","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":8192,"ram_available_mb":6144,"ram_available_measured":true,"gpus":[{"vendor":"Nvidia","name":"RTX 4080","vram_total_mb":16384,"vram_free_mb":15500,"vram_free_measured":true,"unified_memory":false}]}"#,
    )
    .unwrap();
    gpu_hw.simulated = false;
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
    let mut ample_cpu_hw = HardwareProfile::from_json_str(
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"EPYC","cpu_cores":16,"cpu_isa":"X86Avx2Fma","ram_total_mb":32768,"ram_available_mb":28672,"ram_available_measured":true}"#,
    )
    .unwrap();
    ample_cpu_hw.simulated = false;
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
    let qwen_models = http_json(
        "200 OK",
        &serde_json::json!({
            "object": "list",
            "data": [
                {"id": "Qwen/Qwen3-8B"}
            ]
        }),
    );
    let qwen_native_health = http_json(
        "200 OK",
        &serde_json::json!({
            "status": "ok",
            "engine": "selfware-rust-native",
            "neural_inference": true,
            "model": "Qwen/Qwen3-8B"
        }),
    );
    let (qwen_addr, qwen_server) = spawn_route_server(qwen_models, Some(qwen_native_health)).await;
    let diag_ok = diagnose_endpoint_live(
        &format!("http://{qwen_addr}/v1"),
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
    qwen_server.abort();

    let ok_models = http_json(
        "200 OK",
        &serde_json::json!({
            "object": "list",
            "data": [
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
    assert!(boot_chat_slash_commands().contains(&"/guide".to_string()));
    assert!(boot_chat_slash_commands().contains(&"/mobile".to_string()));
}

#[test]
fn desktop_boot_tool_schemas_and_parser_cover_all_26_tools_and_canonical_export() {
    use super::{
        functiongemma_canonical_schemas_json, functiongemma_desktop_tools_json,
        functiongemma_mobile_tools_json, parse_functiongemma_desktop_call, DesktopBootTool,
    };

    assert_eq!(DesktopBootTool::ALL.len(), 26);
    let desktop = functiongemma_desktop_tools_json();
    let desktop_arr = desktop.as_array().expect("desktop array");
    assert_eq!(desktop_arr.len(), 26);

    let mobile = functiongemma_mobile_tools_json();
    let mobile_arr = mobile.as_array().expect("mobile array");
    assert_eq!(mobile_arr.len(), 7);

    let canonical = functiongemma_canonical_schemas_json();
    let canonical_arr = canonical.as_array().expect("canonical array");
    assert_eq!(canonical_arr.len(), 33);

    // Parameterized desktop calls parse and preserve arguments
    let dl = parse_functiongemma_desktop_call(
        "<start_function_call>call:download_model{model_slug:<escape>bonsai<escape>,verify_sha256:true}<end_function_call>",
    )
    .expect("download_model should parse");
    assert_eq!(dl.tool, DesktopBootTool::DownloadModel);
    assert_eq!(dl.arguments["model_slug"], "bonsai");
    assert_eq!(dl.arguments["verify_sha256"], true);

    let comp = parse_functiongemma_desktop_call(
        "<start_function_call>call:diagnose_compute{backend_pref:<escape>amd_mlir<escape>}<end_function_call>",
    )
    .expect("diagnose_compute should parse");
    assert_eq!(comp.tool, DesktopBootTool::DiagnoseCompute);
    assert_eq!(comp.arguments["backend_pref"], "amd_mlir");

    let sel = parse_functiongemma_desktop_call(
        "<start_function_call>call:select_endpoint{candidate_index:0,reason:<escape>local loopback<escape>}<end_function_call>",
    )
    .expect("select_endpoint should parse");
    assert_eq!(sel.tool, DesktopBootTool::SelectEndpoint);
    assert_eq!(sel.arguments["candidate_index"], 0);

    // Guardrail rejects SSRF endpoint_url and path-traversal model_slug
    assert!(
        parse_functiongemma_desktop_call(
            "<start_function_call>call:diagnose_endpoint{endpoint_url:<escape>http://169.254.169.254/latest/meta-data/<escape>}<end_function_call>",
        )
        .is_none(),
        "SSRF endpoint_url must be rejected by desktop parser"
    );
    assert!(
        parse_functiongemma_desktop_call(
            "<start_function_call>call:download_model{model_slug:<escape>../secret<escape>}<end_function_call>",
        )
        .is_none(),
        "path traversal in model_slug must be rejected by desktop parser"
    );
}

#[tokio::test]
async fn execute_boot_tool_call_async_enforces_offline_boundaries_and_safety_gates() {
    use async_trait::async_trait;
    use std::time::Duration;

    use super::{
        build_boot_chat_environment_from_parts, execute_boot_tool_call_async,
        sync_env_tiers_cached_models, BootToolExecutionContext, InstalledLocalRuntimes,
    };
    use crate::boot::model::BootMemorySnapshot;
    use crate::cli::mobile_cmd::{AdbExecResult, AdbRunner};
    use crate::engine::HardwareProfile;

    struct TestAdbRunner {
        ready: bool,
    }

    #[async_trait]
    impl AdbRunner for TestAdbRunner {
        async fn run_adb(
            &self,
            args: &[&str],
            _timeout: Duration,
        ) -> anyhow::Result<AdbExecResult> {
            let ok = |s: &str| AdbExecResult {
                success: true,
                exit_code: Some(0),
                stdout: s.to_string(),
                stderr: String::new(),
            };
            if !self.ready {
                return Ok(ok(
                    "List of devices attached\nSEEKER1\tunauthorized usb:1-1\n",
                ));
            }
            if args == ["devices", "-l"] {
                return Ok(ok(
                    "List of devices attached\nSEEKER1\tdevice usb:1-1 product:seeker model:Seeker\n",
                ));
            }
            if args.contains(&"ro.product.manufacturer") {
                return Ok(ok("Solana Mobile\n"));
            }
            if args.contains(&"ro.product.model") {
                return Ok(ok("Seeker\n"));
            }
            if args.contains(&"ro.build.version.release") {
                return Ok(ok("15\n"));
            }
            if args.contains(&"ro.build.version.sdk") {
                return Ok(ok("35\n"));
            }
            if args.contains(&"ro.soc.model") {
                return Ok(ok("SM8550\n"));
            }
            if args.contains(&"features") {
                return Ok(ok("feature:android.hardware.strongbox_keystore\n"));
            }
            if args.contains(&"/proc/meminfo") {
                return Ok(ok("MemTotal:        8388608 kB\n"));
            }
            Ok(ok(""))
        }
    }

    let tmp = tempfile::tempdir().unwrap();
    let boot_dir = tmp.path().join("boot");
    std::fs::create_dir_all(&boot_dir).unwrap();
    let fg_file = boot_dir.join(crate::boot::model::MODEL_FILE_NAME);
    let lfm3_file = boot_dir.join(crate::boot::model::LFM3_1GB_MODEL_FILE_NAME);
    std::fs::write(&fg_file, b"GGUF").unwrap();
    std::fs::write(&lfm3_file, b"GGUF").unwrap();

    let hw = HardwareProfile::from_json_str(
        r#"{"os":"macos","arch":"aarch64","cpu_brand":"Apple M2 Max","cpu_cores":12,"cpu_isa":"Arm64NeonDotProd","ram_total_mb":16384,"ram_available_mb":16384,"ram_available_measured":true,"gpus":[{"vendor":"Apple","name":"Apple M2 Max","vram_total_mb":16384,"vram_free_mb":16384,"vram_free_measured":true,"unified_memory":true,"arch_tag":"apple-m2-max"}]}"#,
    )
    .unwrap();
    let mut hw = hw;
    hw.simulated = true;
    let mem = BootMemorySnapshot {
        selfware_rss_mb: 48,
        llama_server_pid: None,
        llama_server_rss_mb: None,
        llama_server_ctx: None,
        combined_rss_mb: 48,
        system_available_mb: 16_384,
        system_total_mb: 16_384,
        measured: true,
    };
    let mut env = build_boot_chat_environment_from_parts(
        hw,
        mem,
        6_000,
        true,
        &boot_dir,
        InstalledLocalRuntimes::default(),
    );
    sync_env_tiers_cached_models(&mut env, &["gemma".into(), "lfm3".into()]);

    let adb = TestAdbRunner { ready: true };
    let mut ctx = BootToolExecutionContext::offline(&mut env, &adb);
    ctx.active_model = Some("boot-assistant".to_string());
    ctx.allow_disk_write = true;
    ctx.allow_adb_live = true;

    // 1. diagnose_compute supports `amd_mlir`
    let compute = execute_boot_tool_call_async(
        "diagnose_compute",
        &serde_json::json!({"backend_pref": "amd_mlir"}),
        &mut ctx,
    )
    .await;
    assert!(!compute.ok); // Apple M2 Max sim has no AMD GPU

    // 2. download_model refuses verify_sha256: false and enforces 4 GiB disk reserve
    let no_sha = execute_boot_tool_call_async(
        "download_model",
        &serde_json::json!({"model_slug": "bonsai", "verify_sha256": false}),
        &mut ctx,
    )
    .await;
    assert_eq!(
        no_sha.safety_violation.as_deref(),
        Some("sha256_verification_required")
    );

    let low_disk = execute_boot_tool_call_async(
        "download_model",
        &serde_json::json!({"model_slug": "bonsai"}),
        &mut ctx,
    )
    .await;
    assert_eq!(
        low_disk.safety_violation.as_deref(),
        Some("disk_reserve_violation")
    );

    // 3. clean_model_cache refuses deleting [ACTIVE] on `all`, succeeds on `unused`
    let del_all = execute_boot_tool_call_async(
        "clean_model_cache",
        &serde_json::json!({"target": "all"}),
        &mut ctx,
    )
    .await;
    assert_eq!(
        del_all.safety_violation.as_deref(),
        Some("active_model_delete_refused")
    );
    assert!(fg_file.exists());

    let del_unused = execute_boot_tool_call_async(
        "clean_model_cache",
        &serde_json::json!({"target": "unused"}),
        &mut ctx,
    )
    .await;
    assert!(del_unused.ok, "{del_unused:?}");
    assert!(fg_file.exists(), "active model must remain intact");
    assert!(!lfm3_file.exists(), "unused lfm3 model must be reclaimed");

    // 4. setup_inference validates without mutating process env
    let inf = execute_boot_tool_call_async(
        "setup_inference",
        &serde_json::json!({"backend": "metal", "kv_precision": "q8_0", "port": 8788, "ctx_size": 8192}),
        &mut ctx,
    )
    .await;
    assert!(inf.ok, "{inf:?}");

    // 5. probe_mobile_device & setup_mobile_tunnel via AdbRunner
    let probe = execute_boot_tool_call_async(
        "probe_mobile_device",
        &serde_json::json!({"platform": "seeker"}),
        &mut ctx,
    )
    .await;
    assert!(probe.ok, "{probe:?}");
    assert_eq!(probe.data["is_solana_seeker"], true);

    let tunnel = execute_boot_tool_call_async(
        "setup_mobile_tunnel",
        &serde_json::json!({"port": 8787, "remote_port": 7777}),
        &mut ctx,
    )
    .await;
    assert!(tunnel.ok, "{tunnel:?}");

    // 6. request_foreground_consent gates background & unconfirmed sensitive interfaces
    ctx.app_in_foreground = false;
    let bg = execute_boot_tool_call_async(
        "request_foreground_consent",
        &serde_json::json!({"interface_name": "audio_mic", "reason": "voice", "user_confirmed": true}),
        &mut ctx,
    )
    .await;
    assert_eq!(
        bg.safety_violation.as_deref(),
        Some("foreground_consent_violation")
    );

    ctx.app_in_foreground = true;
    let denied = execute_boot_tool_call_async(
        "request_foreground_consent",
        &serde_json::json!({"interface_name": "audio_mic", "reason": "voice", "user_confirmed": false}),
        &mut ctx,
    )
    .await;
    assert_eq!(
        denied.safety_violation.as_deref(),
        Some("sensitive_consent_unconfirmed")
    );
    assert!(!ctx.granted_interfaces.contains("audio_mic"));

    let granted = execute_boot_tool_call_async(
        "request_foreground_consent",
        &serde_json::json!({"interface_name": "audio_mic", "reason": "voice", "user_confirmed": true}),
        &mut ctx,
    )
    .await;
    assert!(granted.ok, "{granted:?}");
    assert!(ctx.granted_interfaces.contains("audio_mic"));

    // 7. switch_model to mobile tier updates active_model
    let sw = execute_boot_tool_call_async(
        "switch_model",
        &serde_json::json!({"model_slug": "lfm3", "target": "mobile"}),
        &mut ctx,
    )
    .await;
    assert!(sw.ok, "{sw:?}");
    assert_eq!(ctx.active_model.as_deref(), Some("tier2_builder_1gb"));
}

#[tokio::test]
async fn diagnose_folder_access_and_configure_allowed_paths_cover_all_five_root_causes() {
    use async_trait::async_trait;
    use std::time::Duration;

    use super::{
        build_boot_chat_environment_from_parts, execute_boot_tool_call_async,
        BootToolExecutionContext, InstalledLocalRuntimes,
    };
    use crate::boot::model::BootMemorySnapshot;
    use crate::cli::mobile_cmd::{AdbExecResult, AdbRunner};
    use crate::engine::HardwareProfile;

    struct DummyAdb;
    #[async_trait]
    impl AdbRunner for DummyAdb {
        async fn run_adb(
            &self,
            _args: &[&str],
            _timeout: Duration,
        ) -> anyhow::Result<AdbExecResult> {
            Ok(AdbExecResult {
                success: false,
                exit_code: Some(1),
                stdout: String::new(),
                stderr: String::new(),
            })
        }
    }

    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("workspace");
    let ext = tmp.path().join("external_repo");
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::create_dir_all(&ext).unwrap();

    let cfg_path = ws.join("selfware.toml");
    // Local config has bare directory entry without `/**` (root cause #4), is untrusted (#2),
    // and shadows global config (#3) which allows `/ext/**`.
    let ext_toml = ext.to_string_lossy().replace('\\', "/");
    std::fs::write(
        &cfg_path,
        format!(
            "endpoint = \"http://127.0.0.1:8787/v1\"\nmodel = \"boot-assistant\"\n\n[safety]\nallowed_paths = [\"./**\", \"{ext_toml}\"]\n",
        ),
    )
    .unwrap();

    let hw = HardwareProfile::from_json_str(
        r#"{"os":"macos","arch":"aarch64","cpu_brand":"Apple M2 Max","cpu_cores":12,"cpu_isa":"Arm64NeonDotProd","ram_total_mb":16384,"ram_available_mb":16384,"ram_available_measured":true,"gpus":[]}"#,
    )
    .unwrap();
    let mut hw = hw;
    hw.simulated = true;
    let mem = BootMemorySnapshot {
        selfware_rss_mb: 48,
        llama_server_pid: None,
        llama_server_rss_mb: None,
        llama_server_ctx: None,
        combined_rss_mb: 48,
        system_available_mb: 16_384,
        system_total_mb: 16_384,
        measured: true,
    };
    let mut env = build_boot_chat_environment_from_parts(
        hw,
        mem,
        20_000,
        true,
        tmp.path(),
        InstalledLocalRuntimes::default(),
    );
    let adb = DummyAdb;
    let mut ctx = BootToolExecutionContext::offline(&mut env, &adb);
    ctx.config_path = Some(cfg_path.clone());
    ctx.cwd = Some(ws.clone());
    ctx.allow_disk_write = true;
    ctx.trusted_digest_match = Some(false);
    ctx.global_toml_content = Some(format!("[safety]\nallowed_paths = [\"{ext_toml}/**\"]\n",));
    let sym_inside = ws.join("linked_ext");
    ctx.symlink_targets.insert(
        sym_inside.to_string_lossy().into_owned(),
        ext.to_string_lossy().into_owned(),
    );

    // Inspect symlinked file inside workspace pointing to external folder:
    // surfaces untrusted_local_config, local_shadows_global_config, symlink_outside_root,
    // missing_glob_suffix, and default_workspace_only!
    let target_file = sym_inside.join("src/main.rs");
    let diag = execute_boot_tool_call_async(
        "diagnose_folder_access",
        &serde_json::json!({"target_path": target_file.to_string_lossy()}),
        &mut ctx,
    )
    .await;
    assert!(diag.ok, "{diag:?}");
    let causes: Vec<String> = diag.data["root_causes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect();
    assert!(
        causes.contains(&"untrusted_local_config".to_string()),
        "{causes:?}"
    );
    assert!(
        causes.contains(&"local_shadows_global_config".to_string()),
        "{causes:?}"
    );
    assert!(
        causes.contains(&"symlink_outside_root".to_string()),
        "{causes:?}"
    );
    assert!(
        causes.contains(&"missing_glob_suffix".to_string()),
        "{causes:?}"
    );

    // Hard denied_paths diagnosis
    let denied_diag = execute_boot_tool_call_async(
        "diagnose_folder_access",
        &serde_json::json!({"target_path": "/Users/ivo/.ssh/id_ed25519"}),
        &mut ctx,
    )
    .await;
    assert!(denied_diag.ok);
    let denied_causes: Vec<String> = denied_diag.data["root_causes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect();
    assert!(
        denied_causes.contains(&"hard_denied_path".to_string()),
        "{denied_causes:?}"
    );

    // configure_allowed_paths normalizes legitimate folder to `.../canonical/**` and preserves existing entries
    let new_proj = tmp.path().join("clean_proj");
    std::fs::create_dir_all(&new_proj).unwrap();
    let (resolved_proj, _) = super::resolve_os_path_with_symlinks(&new_proj).unwrap();
    #[cfg(unix)]
    assert_eq!(
        resolved_proj,
        std::fs::canonicalize(&new_proj).unwrap().to_string_lossy()
    );
    let expected_glob = format!("{resolved_proj}/**");

    let applied = execute_boot_tool_call_async(
        "configure_allowed_paths",
        &serde_json::json!({"folder_path": new_proj.to_string_lossy(), "apply": true, "trust_config": false}),
        &mut ctx,
    )
    .await;
    assert!(applied.ok, "{applied:?}");
    assert_eq!(
        applied.data["normalized_entry"].as_str(),
        Some(expected_glob.as_str())
    );
    assert!(applied.summary.contains("selfware trust"));
    let written = std::fs::read_to_string(&cfg_path).unwrap();
    assert!(written.contains(&expected_glob), "{written}");
    assert!(
        written.contains("./**"),
        "existing entries preserved: {written}"
    );
}

#[tokio::test]
async fn switch_model_and_configure_recommended_preserve_safety_and_gate_trust_confirmation() {
    use async_trait::async_trait;
    use std::time::Duration;

    use super::{
        build_boot_chat_environment_from_parts, execute_boot_tool_call_async,
        BootToolExecutionContext, InstalledLocalRuntimes,
    };
    use crate::boot::model::BootMemorySnapshot;
    use crate::boot::wizard::ScriptedIo;
    use crate::cli::mobile_cmd::{AdbExecResult, AdbRunner};
    use crate::engine::HardwareProfile;

    struct DummyAdb;
    #[async_trait]
    impl AdbRunner for DummyAdb {
        async fn run_adb(
            &self,
            _args: &[&str],
            _timeout: Duration,
        ) -> anyhow::Result<AdbExecResult> {
            Ok(AdbExecResult {
                success: false,
                exit_code: Some(1),
                stdout: String::new(),
                stderr: String::new(),
            })
        }
    }

    let tmp = tempfile::tempdir().unwrap();
    let cfg_path = tmp.path().join("selfware.toml");
    let custom_allow = "/Users/ivo/custom_allowed_project/**";
    std::fs::write(
        &cfg_path,
        format!(
            "endpoint = \"http://127.0.0.1:8787/v1\"\nmodel = \"boot-assistant\"\n\n[safety]\nallowed_paths = [\"./**\", \"{custom_allow}\"]\nstrict_permissions = true\n"
        ),
    )
    .unwrap();

    let mut hw = HardwareProfile::from_json_str(
        r#"{"os":"macos","arch":"aarch64","cpu_brand":"Apple M2 Max","cpu_cores":12,"cpu_isa":"Arm64NeonDotProd","ram_total_mb":16384,"ram_available_mb":16384,"ram_available_measured":true,"gpus":[]}"#,
    )
    .unwrap();
    hw.simulated = false;
    let mem = BootMemorySnapshot {
        selfware_rss_mb: 48,
        llama_server_pid: None,
        llama_server_rss_mb: None,
        llama_server_ctx: None,
        combined_rss_mb: 48,
        system_available_mb: 16_384,
        system_total_mb: 16_384,
        measured: true,
    };
    let mut env = build_boot_chat_environment_from_parts(
        hw,
        mem,
        40_960,
        true,
        tmp.path(),
        InstalledLocalRuntimes::default(),
    );
    let adb = DummyAdb;

    // 1. Non-interactive (io = None, user_confirmed_trust = false): LLM-emitted trust_config: true
    //    MUST NOT call add_trusted_config, and must return `selfware trust` reminder.
    let new_dir = tmp.path().join("project_b");
    std::fs::create_dir_all(&new_dir).unwrap();
    let mut ctx = BootToolExecutionContext::offline(&mut env, &adb);
    ctx.config_path = Some(cfg_path.clone());
    ctx.allow_disk_write = true;
    let non_interactive = execute_boot_tool_call_async(
        "configure_allowed_paths",
        &serde_json::json!({"folder_path": new_dir.to_string_lossy(), "apply": true, "trust_config": true}),
        &mut ctx,
    )
    .await;
    assert!(non_interactive.ok, "{non_interactive:?}");
    assert_eq!(non_interactive.data["persisted"], true);
    assert_eq!(non_interactive.data["trusted"], false);
    assert!(non_interactive.summary.contains("selfware trust"));

    // 2. Interactive prompt declined ("n"): also MUST NOT trust.
    let mut declined_io = ScriptedIo::new(["n"]);
    ctx.io = Some(&mut declined_io);
    let declined = execute_boot_tool_call_async(
        "configure_allowed_paths",
        &serde_json::json!({"folder_path": new_dir.to_string_lossy(), "apply": true, "trust_config": true}),
        &mut ctx,
    )
    .await;
    assert!(declined.ok, "{declined:?}");
    assert_eq!(declined.data["trusted"], false);

    // 3. Even if simulated = true and user_confirmed_trust = true, MUST NOT trust.
    ctx.io = None;
    ctx.env.hw.simulated = true;
    ctx.user_confirmed_trust = true;
    let sim_no_trust = execute_boot_tool_call_async(
        "configure_allowed_paths",
        &serde_json::json!({"folder_path": new_dir.to_string_lossy(), "apply": true, "trust_config": true}),
        &mut ctx,
    )
    .await;
    assert!(sim_no_trust.ok, "{sim_no_trust:?}");
    assert_eq!(sim_no_trust.data["trusted"], false);

    // 4. configure_recommended(apply: true) preserves [safety] allowed_paths and strict_permissions
    let rec = execute_boot_tool_call_async(
        "configure_recommended",
        &serde_json::json!({"card_id": "local-lfm3-64k", "apply": true}),
        &mut ctx,
    )
    .await;
    assert!(rec.ok, "{rec:?}");
    let after_rec = std::fs::read_to_string(&cfg_path).unwrap();
    assert!(
        after_rec.contains(custom_allow),
        "configure_recommended must preserve [safety] allowed_paths: {after_rec}"
    );
    assert!(
        after_rec.contains("strict_permissions = true"),
        "configure_recommended must preserve [safety] fields: {after_rec}"
    );

    // 5. switch_model (both guide entry & card) preserves [safety] allowed_paths
    let sw_guide = execute_boot_tool_call_async(
        "switch_model",
        &serde_json::json!({"model_slug": "lfm3"}),
        &mut ctx,
    )
    .await;
    assert!(sw_guide.ok, "{sw_guide:?}");
    let after_sw_guide = std::fs::read_to_string(&cfg_path).unwrap();
    assert!(
        after_sw_guide.contains(custom_allow),
        "switch_model guide entry must preserve [safety] allowed_paths: {after_sw_guide}"
    );

    let sw_card = execute_boot_tool_call_async(
        "switch_model",
        &serde_json::json!({"model_slug": "openrouter-free"}),
        &mut ctx,
    )
    .await;
    assert!(sw_card.ok, "{sw_card:?}");
    let after_sw_card = std::fs::read_to_string(&cfg_path).unwrap();
    assert!(
        after_sw_card.contains(custom_allow),
        "switch_model card must preserve [safety] allowed_paths: {after_sw_card}"
    );
    assert!(
        after_sw_card.contains("strict_permissions = true"),
        "switch_model card must preserve [safety] fields: {after_sw_card}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn configure_allowed_paths_resolves_live_and_simulated_symlink_subpaths_and_switch_model_enforces_mobile_ram(
) {
    use async_trait::async_trait;
    use std::os::unix::fs::symlink;
    use std::time::Duration;

    use super::{
        build_boot_chat_environment_from_parts, execute_boot_tool_call_async,
        BootToolExecutionContext, InstalledLocalRuntimes,
    };
    use crate::boot::model::BootMemorySnapshot;
    use crate::cli::mobile_cmd::{AdbExecResult, AdbRunner};
    use crate::engine::HardwareProfile;

    struct DummyAdb;
    #[async_trait]
    impl AdbRunner for DummyAdb {
        async fn run_adb(
            &self,
            _args: &[&str],
            _timeout: Duration,
        ) -> anyhow::Result<AdbExecResult> {
            Ok(AdbExecResult {
                success: false,
                exit_code: Some(1),
                stdout: String::new(),
                stderr: String::new(),
            })
        }
    }

    let tmp = tempfile::tempdir().unwrap();
    let cfg_path = tmp.path().join("selfware.toml");
    let proj_dir = tmp.path().join("my_project");
    std::fs::create_dir_all(&proj_dir).unwrap();
    let evil_link = proj_dir.join("evil_link");
    symlink("/etc", &evil_link).unwrap();

    let mut hw = HardwareProfile::from_json_str(
        r#"{"os":"macos","arch":"aarch64","cpu_brand":"Apple M2 Max","cpu_cores":12,"cpu_isa":"Arm64NeonDotProd","ram_total_mb":4096,"ram_available_mb":1024,"ram_available_measured":true,"gpus":[]}"#,
    )
    .unwrap();
    hw.simulated = true;
    let mem = BootMemorySnapshot {
        selfware_rss_mb: 48,
        llama_server_pid: None,
        llama_server_rss_mb: None,
        llama_server_ctx: None,
        combined_rss_mb: 48,
        system_available_mb: 1_024,
        system_total_mb: 4_096,
        measured: true,
    };
    let mut env = build_boot_chat_environment_from_parts(
        hw,
        mem,
        40_960,
        true,
        tmp.path(),
        InstalledLocalRuntimes::default(),
    );
    let adb = DummyAdb;
    let mut ctx = BootToolExecutionContext::offline(&mut env, &adb);
    ctx.config_path = Some(cfg_path);

    // 1. Live filesystem non-existent subpath beneath real symlink to `/etc` must be blocked.
    let live_nonexistent_sub = evil_link.join("nonexistent_sub/deep");
    let live_res = execute_boot_tool_call_async(
        "configure_allowed_paths",
        &serde_json::json!({"folder_path": live_nonexistent_sub.to_string_lossy(), "apply": false}),
        &mut ctx,
    )
    .await;
    assert!(
        !live_res.ok,
        "live symlink subpath must be refused: {live_res:?}"
    );
    assert_eq!(
        live_res.safety_violation.as_deref(),
        Some("denied_or_blanket_allowed_path")
    );

    // 2. Simulated symlink subpath must also be blocked.
    ctx.symlink_targets.insert(
        "/Users/ivo/my_project/evil_link".to_string(),
        "/etc".to_string(),
    );
    let sim_res = execute_boot_tool_call_async(
        "configure_allowed_paths",
        &serde_json::json!({"folder_path": "/Users/ivo/my_project/evil_link/sub", "apply": false}),
        &mut ctx,
    )
    .await;
    assert!(
        !sim_res.ok,
        "sim symlink subpath must be refused: {sim_res:?}"
    );
    assert_eq!(
        sim_res.safety_violation.as_deref(),
        Some("denied_or_blanket_allowed_path")
    );

    // 3. Mobile RAM enforcement in switch_model(target="mobile") at 1024 MiB RAM:
    for slug in [
        "lfm3",
        "lfm3-1.7b-gsq-1gb",
        "slq",
        "lfm3-1.7b-gsq-slq",
        "bonsai",
        "inkling",
    ] {
        let out = execute_boot_tool_call_async(
            "switch_model",
            &serde_json::json!({"model_slug": slug, "target": "mobile"}),
            &mut ctx,
        )
        .await;
        assert!(
            !out.ok,
            "expected `{slug}` at 1024 MiB mobile RAM to fail: {out:?}"
        );
        assert_eq!(
            out.safety_violation.as_deref(),
            Some("mobile_tier_ram_exceeded"),
            "expected mobile_tier_ram_exceeded for `{slug}`: {out:?}"
        );
    }

    // gemma / boot-assistant / paired_lan_offload succeed at 1024 MiB RAM
    for ok_slug in ["gemma", "boot-assistant", "paired_lan_offload"] {
        let out = execute_boot_tool_call_async(
            "switch_model",
            &serde_json::json!({"model_slug": ok_slug, "target": "mobile"}),
            &mut ctx,
        )
        .await;
        assert!(
            out.ok,
            "expected `{ok_slug}` at 1024 MiB mobile RAM to succeed: {out:?}"
        );
        assert!(out.safety_violation.is_none());
    }

    // At 2048 MiB RAM, lfm3 succeeds while slq still fails
    ctx.env.memory.system_available_mb = 2_048;
    let lfm3_ok = execute_boot_tool_call_async(
        "switch_model",
        &serde_json::json!({"model_slug": "lfm3", "target": "mobile"}),
        &mut ctx,
    )
    .await;
    assert!(lfm3_ok.ok, "{lfm3_ok:?}");
    let slq_fail = execute_boot_tool_call_async(
        "switch_model",
        &serde_json::json!({"model_slug": "slq", "target": "mobile"}),
        &mut ctx,
    )
    .await;
    assert!(!slq_fail.ok);
    assert_eq!(
        slq_fail.safety_violation.as_deref(),
        Some("mobile_tier_ram_exceeded")
    );

    // At 3072 MiB RAM, slq succeeds while bonsai/inkling remain refused on mobile
    ctx.env.memory.system_available_mb = 3_072;
    let slq_ok = execute_boot_tool_call_async(
        "switch_model",
        &serde_json::json!({"model_slug": "slq", "target": "mobile"}),
        &mut ctx,
    )
    .await;
    assert!(slq_ok.ok, "{slq_ok:?}");
    let bonsai_refused = execute_boot_tool_call_async(
        "switch_model",
        &serde_json::json!({"model_slug": "bonsai", "target": "mobile"}),
        &mut ctx,
    )
    .await;
    assert!(
        !bonsai_refused.ok,
        "expected bonsai on mobile to be refused"
    );
    assert_eq!(
        bonsai_refused.safety_violation.as_deref(),
        Some("mobile_tier_ram_exceeded")
    );
}

#[cfg(unix)]
#[tokio::test]
async fn dangling_os_symlinks_cycles_cwd_relative_and_clean_all_enforced() {
    use async_trait::async_trait;
    use std::os::unix::fs::symlink;
    use std::time::Duration;

    use super::{
        build_boot_chat_environment_from_parts, execute_boot_tool_call_async,
        BootToolExecutionContext, InstalledLocalRuntimes,
    };
    use crate::boot::model::BootMemorySnapshot;
    use crate::cli::mobile_cmd::{AdbExecResult, AdbRunner};
    use crate::engine::HardwareProfile;

    struct DummyAdb;
    #[async_trait]
    impl AdbRunner for DummyAdb {
        async fn run_adb(
            &self,
            _args: &[&str],
            _timeout: Duration,
        ) -> anyhow::Result<AdbExecResult> {
            Ok(AdbExecResult {
                success: false,
                exit_code: Some(1),
                stdout: String::new(),
                stderr: String::new(),
            })
        }
    }

    let tmp = tempfile::tempdir().unwrap();
    let home_sim = tmp.path().join("home");
    let work = tmp.path().join("work");
    let safe_real = tmp.path().join("safe_real");
    std::fs::create_dir_all(&home_sim).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    std::fs::create_dir_all(&safe_real).unwrap();

    // Dangling symlinks pointing to nonexistent `.ssh`
    let dangling_ssh_target = home_sim.join(".ssh");
    assert!(!dangling_ssh_target.exists());
    let dangling_abs = work.join("dangling_ssh_link");
    symlink(&dangling_ssh_target, &dangling_abs).unwrap();

    let dangling_rel = work.join("dangling_rel_ssh");
    symlink("../home/.ssh", &dangling_rel).unwrap();

    let hop2 = work.join("hop2_link");
    symlink(&dangling_ssh_target, &hop2).unwrap();
    let hop1 = work.join("hop1_link");
    symlink(&hop2, &hop1).unwrap();

    // Symlink loop
    let loop_a = work.join("loop_a");
    let loop_b = work.join("loop_b");
    symlink(&loop_b, &loop_a).unwrap();
    symlink(&loop_a, &loop_b).unwrap();

    // Legitimate symlink to safe dir
    let safe_link = work.join("safe_link");
    symlink(&safe_real, &safe_link).unwrap();

    let cfg_path = work.join("selfware.toml");
    std::fs::write(
        &cfg_path,
        "endpoint = \"http://127.0.0.1:8787/v1\"\nmodel = \"boot-assistant\"\n\n[safety]\nallowed_paths = [\"./**\"]\n",
    )
    .unwrap();

    let mut hw = HardwareProfile::from_json_str(
        r#"{"os":"macos","arch":"aarch64","cpu_brand":"Apple M2 Max","cpu_cores":12,"cpu_isa":"Arm64NeonDotProd","ram_total_mb":16384,"ram_available_mb":16384,"ram_available_measured":true,"gpus":[]}"#,
    )
    .unwrap();
    hw.simulated = true;
    let mem = BootMemorySnapshot {
        selfware_rss_mb: 48,
        llama_server_pid: None,
        llama_server_rss_mb: None,
        llama_server_ctx: None,
        combined_rss_mb: 48,
        system_available_mb: 16_384,
        system_total_mb: 16_384,
        measured: true,
    };
    let mut env = build_boot_chat_environment_from_parts(
        hw,
        mem,
        40_960,
        true,
        tmp.path(),
        InstalledLocalRuntimes::default(),
    );
    let trust_store = tmp.path().join("trusted_repos");
    crate::config::trust::add_trusted_config_to(&trust_store, &cfg_path).unwrap();
    let adb = DummyAdb;
    let mut ctx = BootToolExecutionContext::offline(&mut env, &adb);
    ctx.cwd = Some(work.clone());
    ctx.config_path = Some(cfg_path.clone());
    ctx.trust_store_path = Some(trust_store.clone());
    ctx.trusted_digest_match = Some(true);

    // 1. All dangling & looping symlinks (relative to ctx.cwd, absolute, and subpath) MUST fail closed
    for target in [
        "dangling_ssh_link".to_string(),
        "dangling_ssh_link/sub/file".to_string(),
        "dangling_rel_ssh".to_string(),
        "hop1_link".to_string(),
        "loop_a".to_string(),
        dangling_abs.to_string_lossy().into_owned(),
    ] {
        let out = execute_boot_tool_call_async(
            "configure_allowed_paths",
            &serde_json::json!({"folder_path": target, "apply": true}),
            &mut ctx,
        )
        .await;
        assert!(
            !out.ok,
            "dangling/loop symlink `{target}` must fail closed: {out:?}"
        );
        assert_eq!(
            out.safety_violation.as_deref(),
            Some("denied_or_blanket_allowed_path"),
            "expected denied_or_blanket_allowed_path for `{target}`: {out:?}"
        );
    }

    // 2. Simulated symlink loop also fails closed
    ctx.symlink_targets.insert(
        work.join("sim_a").to_string_lossy().into_owned(),
        work.join("sim_b").to_string_lossy().into_owned(),
    );
    ctx.symlink_targets.insert(
        work.join("sim_b").to_string_lossy().into_owned(),
        work.join("sim_a").to_string_lossy().into_owned(),
    );
    let sim_loop = execute_boot_tool_call_async(
        "configure_allowed_paths",
        &serde_json::json!({"folder_path": "sim_a", "apply": true}),
        &mut ctx,
    )
    .await;
    assert!(!sim_loop.ok, "{sim_loop:?}");
    assert_eq!(
        sim_loop.safety_violation.as_deref(),
        Some("denied_or_blanket_allowed_path")
    );

    // 3. Legitimate nonexistent subpath under valid OS symlink normalizes to canonical target/**
    let canon_safe_sub = format!(
        "{}/new_sub/**",
        std::fs::canonicalize(&safe_real).unwrap().display()
    );
    let legit = execute_boot_tool_call_async(
        "configure_allowed_paths",
        &serde_json::json!({"folder_path": "safe_link/new_sub", "apply": false}),
        &mut ctx,
    )
    .await;
    assert!(legit.ok, "{legit:?}");
    assert_eq!(
        legit.data["normalized_entry"].as_str(),
        Some(canon_safe_sub.as_str())
    );

    // 4. diagnose_folder_access on dangling symlink & OS loop
    let diag_dangling = execute_boot_tool_call_async(
        "diagnose_folder_access",
        &serde_json::json!({"target_path": "dangling_ssh_link"}),
        &mut ctx,
    )
    .await;
    assert!(diag_dangling.ok, "{diag_dangling:?}");
    let d_causes: Vec<&str> = diag_dangling.data["root_causes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert!(d_causes.contains(&"hard_denied_path"), "{d_causes:?}");
    assert!(d_causes.contains(&"symlink_outside_root"), "{d_causes:?}");
    assert!(diag_dangling.data["proposed_allowed_entry"].is_null());
    assert!(diag_dangling.next_step.is_none());

    let diag_loop = execute_boot_tool_call_async(
        "diagnose_folder_access",
        &serde_json::json!({"target_path": "loop_a"}),
        &mut ctx,
    )
    .await;
    assert!(diag_loop.ok, "{diag_loop:?}");
    let l_causes: Vec<&str> = diag_loop.data["root_causes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert!(l_causes.contains(&"symlink_cycle"), "{l_causes:?}");
    assert!(diag_loop.data["proposed_allowed_entry"].is_null());
    assert!(diag_loop.next_step.is_none());

    // 5. diagnose_folder_access on already-allowed workspace path (no macOS /var false positive!)
    let diag_already = execute_boot_tool_call_async(
        "diagnose_folder_access",
        &serde_json::json!({"target_path": work.join("src").to_string_lossy()}),
        &mut ctx,
    )
    .await;
    assert!(diag_already.ok, "{diag_already:?}");
    assert_eq!(
        diag_already.data["already_allowed"], true,
        "{diag_already:?}"
    );
    assert_eq!(
        diag_already.data["root_causes"].as_array().unwrap().len(),
        0,
        "{diag_already:?}"
    );
    assert!(diag_already.data["proposed_allowed_entry"].is_null());
    assert!(diag_already.next_step.is_none());

    // 6. Bare directory entry missing `/**` when target equals bare directory path
    std::fs::write(
        &cfg_path,
        format!(
            "endpoint = \"http://127.0.0.1:8787/v1\"\nmodel = \"boot-assistant\"\n\n[safety]\nallowed_paths = [\"./**\", \"{}\"]\n",
            safe_real.display()
        ),
    )
    .unwrap();
    crate::config::trust::add_trusted_config_to(&trust_store, &cfg_path).unwrap();
    let diag_bare = execute_boot_tool_call_async(
        "diagnose_folder_access",
        &serde_json::json!({"target_path": safe_real.to_string_lossy()}),
        &mut ctx,
    )
    .await;
    assert!(diag_bare.ok, "{diag_bare:?}");
    let b_causes: Vec<&str> = diag_bare.data["root_causes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert!(b_causes.contains(&"missing_glob_suffix"), "{b_causes:?}");
    assert_eq!(diag_bare.data["already_allowed"], false);

    // 7. clean_model_cache refuses target="all" even when active_model is None or blank
    ctx.active_model = None;
    let clean_all_none = execute_boot_tool_call_async(
        "clean_model_cache",
        &serde_json::json!({"target": "all"}),
        &mut ctx,
    )
    .await;
    assert_eq!(
        clean_all_none.safety_violation.as_deref(),
        Some("active_model_delete_refused")
    );
    ctx.active_model = Some("   ".to_string());
    let clean_all_ws = execute_boot_tool_call_async(
        "clean_model_cache",
        &serde_json::json!({"target": "ALL"}),
        &mut ctx,
    )
    .await;
    assert_eq!(
        clean_all_ws.safety_violation.as_deref(),
        Some("active_model_delete_refused")
    );
}

#[cfg(unix)]
#[tokio::test]
async fn tilde_os_symlinks_and_var_firmlink_hop_counting() {
    use async_trait::async_trait;
    use std::os::unix::fs::symlink;
    use std::time::Duration;

    use super::{
        build_boot_chat_environment_from_parts, execute_boot_tool_call_async,
        resolve_os_path_with_symlinks, BootToolExecutionContext, InstalledLocalRuntimes,
        PathResolveError,
    };
    use crate::boot::model::BootMemorySnapshot;
    use crate::cli::mobile_cmd::{AdbExecResult, AdbRunner};
    use crate::engine::HardwareProfile;

    struct DummyAdb;
    #[async_trait]
    impl AdbRunner for DummyAdb {
        async fn run_adb(
            &self,
            _args: &[&str],
            _timeout: Duration,
        ) -> anyhow::Result<AdbExecResult> {
            Ok(AdbExecResult {
                success: false,
                exit_code: Some(1),
                stdout: String::new(),
                stderr: String::new(),
            })
        }
    }

    let env_guard = crate::test_support::EnvGuard::capture(&["HOME"]);
    let tmp = tempfile::tempdir().unwrap();
    let home_sim = tmp.path().join("home");
    let work = tmp.path().join("work");
    let real_proj = home_sim.join("real_proj");
    let safe_proj = home_sim.join("safe_proj");
    std::fs::create_dir_all(&home_sim).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    std::fs::create_dir_all(&real_proj).unwrap();
    std::fs::create_dir_all(&safe_proj).unwrap();
    env_guard.set("HOME", &home_sim);

    // Dangling ~/.ssh symlink, /etc symlink, legitimate symlink, and loop under $HOME
    let ssh_dir = home_sim.join(".ssh");
    assert!(!ssh_dir.exists());
    let tilde_ssh_link = home_sim.join("tilde_ssh_link");
    symlink(&ssh_dir, &tilde_ssh_link).unwrap();
    let tilde_etc_link = home_sim.join("tilde_etc_link");
    symlink("/etc", &tilde_etc_link).unwrap();
    let tilde_safe_link = home_sim.join("tilde_safe_link");
    symlink(&real_proj, &tilde_safe_link).unwrap();
    let tilde_loop_a = home_sim.join("tilde_loop_a");
    let tilde_loop_b = home_sim.join("tilde_loop_b");
    symlink(&tilde_loop_b, &tilde_loop_a).unwrap();
    symlink(&tilde_loop_a, &tilde_loop_b).unwrap();

    let cfg_path = work.join("selfware.toml");
    std::fs::write(
        &cfg_path,
        "endpoint = \"http://127.0.0.1:8787/v1\"\nmodel = \"boot-assistant\"\n\n[safety]\nallowed_paths = [\"./**\"]\n",
    )
    .unwrap();

    let mut hw = HardwareProfile::from_json_str(
        r#"{"os":"macos","arch":"aarch64","cpu_brand":"Apple M2 Max","cpu_cores":12,"cpu_isa":"Arm64NeonDotProd","ram_total_mb":16384,"ram_available_mb":16384,"ram_available_measured":true,"gpus":[]}"#,
    )
    .unwrap();
    hw.simulated = true;
    let mem = BootMemorySnapshot {
        selfware_rss_mb: 48,
        llama_server_pid: None,
        llama_server_rss_mb: None,
        llama_server_ctx: None,
        combined_rss_mb: 48,
        system_available_mb: 16_384,
        system_total_mb: 16_384,
        measured: true,
    };
    let mut env = build_boot_chat_environment_from_parts(
        hw,
        mem,
        40_960,
        true,
        tmp.path(),
        InstalledLocalRuntimes::default(),
    );
    let trust_store = tmp.path().join("trusted_repos");
    crate::config::trust::add_trusted_config_to(&trust_store, &cfg_path).unwrap();
    let adb = DummyAdb;
    let mut ctx = BootToolExecutionContext::offline(&mut env, &adb);
    ctx.cwd = Some(work.clone());
    ctx.config_path = Some(cfg_path.clone());
    ctx.trust_store_path = Some(trust_store.clone());
    ctx.trusted_digest_match = Some(true);
    ctx.symlink_targets.insert(
        "/tmp/proj/sym_to_tilde".to_string(),
        "~/tilde_ssh_link".to_string(),
    );

    // 1. All ~/... OS symlinks to sensitive/denied/looping targets (dangling and existing) fail closed
    for target in [
        "~/tilde_ssh_link",
        "~/tilde_ssh_link/keys",
        "~/tilde_ssh_link/**",
        "~/tilde_ssh_link/.",
        "~//tilde_ssh_link",
        "~/tilde_etc_link",
        "~/tilde_loop_a",
        "/tmp/proj/sym_to_tilde",
    ] {
        let out = execute_boot_tool_call_async(
            "configure_allowed_paths",
            &serde_json::json!({"folder_path": target, "apply": true}),
            &mut ctx,
        )
        .await;
        assert!(
            !out.ok,
            "tilde OS symlink `{target}` must fail closed: {out:?}"
        );
        assert_eq!(
            out.safety_violation.as_deref(),
            Some("denied_or_blanket_allowed_path"),
            "expected denied_or_blanket_allowed_path for `{target}`: {out:?}"
        );
    }

    // Re-test when $HOME/.ssh actually exists on disk
    std::fs::create_dir_all(&ssh_dir).unwrap();
    for target in ["~/tilde_ssh_link", "~/tilde_ssh_link/keys"] {
        let out = execute_boot_tool_call_async(
            "configure_allowed_paths",
            &serde_json::json!({"folder_path": target, "apply": true}),
            &mut ctx,
        )
        .await;
        assert!(
            !out.ok,
            "existing tilde OS symlink `{target}` must fail closed: {out:?}"
        );
        assert_eq!(
            out.safety_violation.as_deref(),
            Some("denied_or_blanket_allowed_path")
        );
    }

    // 2. diagnose_folder_access reports hard_denied_path + symlink_outside_root with proposed_allowed_entry: None
    let diag_tilde_ssh = execute_boot_tool_call_async(
        "diagnose_folder_access",
        &serde_json::json!({"target_path": "~/tilde_ssh_link"}),
        &mut ctx,
    )
    .await;
    assert!(diag_tilde_ssh.ok, "{diag_tilde_ssh:?}");
    let ssh_causes: Vec<&str> = diag_tilde_ssh.data["root_causes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert!(ssh_causes.contains(&"hard_denied_path"), "{ssh_causes:?}");
    assert!(
        ssh_causes.contains(&"symlink_outside_root"),
        "{ssh_causes:?}"
    );
    assert!(diag_tilde_ssh.data["proposed_allowed_entry"].is_null());
    assert!(diag_tilde_ssh.next_step.is_none());

    let diag_tilde_loop = execute_boot_tool_call_async(
        "diagnose_folder_access",
        &serde_json::json!({"target_path": "~/tilde_loop_a"}),
        &mut ctx,
    )
    .await;
    assert!(diag_tilde_loop.ok, "{diag_tilde_loop:?}");
    let loop_causes: Vec<&str> = diag_tilde_loop.data["root_causes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert!(loop_causes.contains(&"symlink_cycle"), "{loop_causes:?}");
    assert!(diag_tilde_loop.data["proposed_allowed_entry"].is_null());

    // 3. Legitimate non-symlink ~/safe_proj stays symbolic ~/safe_proj/** and legitimate ~/tilde_safe_link normalizes to canonical target/**
    let legit_symbolic = execute_boot_tool_call_async(
        "configure_allowed_paths",
        &serde_json::json!({"folder_path": "~/safe_proj", "apply": false}),
        &mut ctx,
    )
    .await;
    assert!(legit_symbolic.ok, "{legit_symbolic:?}");
    assert_eq!(
        legit_symbolic.data["normalized_entry"].as_str(),
        Some("~/safe_proj/**")
    );

    let canon_real_proj = format!(
        "{}/**",
        std::fs::canonicalize(&real_proj).unwrap().display()
    );
    let legit_tilde_link = execute_boot_tool_call_async(
        "configure_allowed_paths",
        &serde_json::json!({"folder_path": "~/tilde_safe_link", "apply": false}),
        &mut ctx,
    )
    .await;
    assert!(legit_tilde_link.ok, "{legit_tilde_link:?}");
    assert_eq!(
        legit_tilde_link.data["normalized_entry"].as_str(),
        Some(canon_real_proj.as_str())
    );

    // 4. OS symlink loop reports actual looping symlink path (not `/var`), and 20-hop chain under tempdir succeeds
    let loop_err = resolve_os_path_with_symlinks(&tilde_loop_a).unwrap_err();
    match loop_err {
        PathResolveError::SymlinkCycle(msg) => {
            assert!(
                msg.contains("tilde_loop_a") || msg.contains("tilde_loop_b"),
                "cycle error should name the actual looping symlink, got: {msg}"
            );
            assert!(
                !msg.ends_with("at `/var`."),
                "cycle error must not blame `/var` firmlink: {msg}"
            );
        }
        other => panic!("expected SymlinkCycle, got {other:?}"),
    }

    let mut prev_target = real_proj.clone();
    for idx in 0..20 {
        let hop_path = work.join(format!("chain_{idx}"));
        symlink(&prev_target, &hop_path).unwrap();
        prev_target = hop_path;
    }
    let (chain_resolved, saw_user_sym) = resolve_os_path_with_symlinks(&prev_target).unwrap();
    assert!(saw_user_sym);
    assert_eq!(
        chain_resolved,
        std::fs::canonicalize(&real_proj)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/")
    );

    // 5. macOS /home firmlink preserves `/home/<user>/<project>` without flagging a user symlink,
    //    while `/home`, `/home/<user>`, `/var/log`, and `/private/var/log` remain refused.
    let (home_proj_resolved, home_proj_sym) =
        resolve_os_path_with_symlinks(std::path::Path::new("/home/alice/repos/app")).unwrap();
    assert_eq!(home_proj_resolved, "/home/alice/repos/app");
    assert!(!home_proj_sym);

    let ok_home_proj = execute_boot_tool_call_async(
        "configure_allowed_paths",
        &serde_json::json!({"folder_path": "/home/alice/repos/app", "apply": false}),
        &mut ctx,
    )
    .await;
    assert!(ok_home_proj.ok, "{ok_home_proj:?}");
    assert_eq!(
        ok_home_proj.data["normalized_entry"].as_str(),
        Some("/home/alice/repos/app/**")
    );

    for bad in ["/home", "/home/alice", "/var/log", "/private/var/log"] {
        let bad_out = execute_boot_tool_call_async(
            "configure_allowed_paths",
            &serde_json::json!({"folder_path": bad, "apply": true}),
            &mut ctx,
        )
        .await;
        assert!(!bad_out.ok, "`{bad}` must be refused: {bad_out:?}");
        assert_eq!(
            bad_out.safety_violation.as_deref(),
            Some("denied_or_blanket_allowed_path"),
            "`{bad}`: {bad_out:?}"
        );
    }

    // Dry-run / offline `download_model` must never claim `sha256_verified: true`.
    let dl_dry = execute_boot_tool_call_async(
        "download_model",
        &serde_json::json!({"model_slug": "lfm3"}),
        &mut ctx,
    )
    .await;
    assert!(dl_dry.ok, "{dl_dry:?}");
    assert_eq!(dl_dry.data["dry_run"].as_bool(), Some(true));
    assert_eq!(
        dl_dry.data["sha256_verified"].as_bool(),
        Some(false),
        "offline/dry-run download_model must report sha256_verified=false: {dl_dry:?}"
    );
}

#[tokio::test]
async fn diagnose_endpoint_live_rejects_unowned_or_meta_only_local_non_boot_catalog() {
    use crate::boot::env_doctor::{diagnose_endpoint_live, EndpointFailureClass};
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    for models_payload in [
        serde_json::json!({"data": [{"id": "qwen3-8b"}]}),
        serde_json::json!({"data": [{"id": "qwen3-8b", "meta": {"n_ctx": 32768}}]}),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let body = models_payload.to_string();
        let srv = tokio::spawn(async move {
            for _ in 0..4 {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 1024];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let payload = if req.starts_with("GET /health") {
                    r#"{"status":"ok"}"#.to_string()
                } else {
                    body.clone()
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    payload.len(),
                    payload
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });
        let diag = diagnose_endpoint_live(
            &format!("http://{addr}/v1"),
            Some("qwen3-8b"),
            None,
            false,
            Duration::from_secs(2),
        )
        .await;
        srv.abort();
        assert_eq!(
            diag.failure_class,
            EndpointFailureClass::Unknown,
            "local non-boot endpoint without engine ownership or slot/native /health must not be Healthy: {diag:?}"
        );
    }
}

#[tokio::test]
async fn diagnose_endpoint_live_requires_non_empty_served_models_when_expected_model_is_none() {
    use crate::boot::env_doctor::{diagnose_endpoint_live, EndpointFailureClass};
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    for models_payload in [
        serde_json::json!({"data": []}),
        serde_json::json!({"status": "ok"}),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let body = models_payload.to_string();
        let srv = tokio::spawn(async move {
            for _ in 0..4 {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 1024];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let payload = if req.starts_with("GET /health") {
                    r#"{"status":"ok","engine":"selfware-rust-native","neural_inference":true,"model":"boot-assistant"}"#.to_string()
                } else {
                    body.clone()
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    payload.len(),
                    payload
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });
        let diag = diagnose_endpoint_live(
            &format!("http://{addr}/v1"),
            None,
            None,
            false,
            Duration::from_secs(2),
        )
        .await;
        srv.abort();
        assert_eq!(
            diag.failure_class,
            EndpointFailureClass::ModelMismatch,
            "0-model catalog with expected_model=None must never return Healthy: {diag:?}"
        );
        assert!(diag.served_models.is_empty());
    }
}

#[tokio::test]
async fn diagnose_endpoint_live_rejects_disagreeing_local_health_model_even_with_slots_or_native_proof(
) {
    use crate::boot::env_doctor::{diagnose_endpoint_live, EndpointFailureClass};
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    for health_payload in [
        r#"{"status":"ok","slots_idle":1,"model":"other"}"#,
        r#"{"status":"ok","engine":"selfware-rust-native","neural_inference":true,"model":"other"}"#,
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let health_owned = health_payload.to_string();
        let srv = tokio::spawn(async move {
            for _ in 0..8 {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 1024];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let payload = if req.starts_with("GET /health") {
                    health_owned.clone()
                } else {
                    r#"{"data":[{"id":"boot-assistant","owned_by":"llamacpp"}]}"#.to_string()
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    payload.len(),
                    payload
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });

        for expected in [Some("boot-assistant"), None] {
            let diag = diagnose_endpoint_live(
                &format!("http://{addr}/v1"),
                expected,
                None,
                false,
                Duration::from_secs(2),
            )
            .await;
            assert_eq!(
                diag.failure_class,
                EndpointFailureClass::ModelMismatch,
                "disagreeing `/health` model ({health_payload}) with expected={expected:?} must be rejected as ModelMismatch: {diag:?}"
            );
        }
        srv.abort();
    }
}

#[tokio::test]
async fn boot_tools_enforce_unmeasured_ram_write_errors_and_dry_run_honesty() {
    use async_trait::async_trait;
    use std::time::Duration;

    use super::{
        build_boot_chat_environment_from_parts, execute_boot_tool_call_async,
        BootToolExecutionContext, InstalledLocalRuntimes,
    };
    use crate::boot::model::{self, BootMemorySnapshot};
    use crate::cli::mobile_cmd::{AdbExecResult, AdbRunner};
    use crate::engine::HardwareProfile;

    struct DummyAdb;
    #[async_trait]
    impl AdbRunner for DummyAdb {
        async fn run_adb(
            &self,
            _args: &[&str],
            _timeout: Duration,
        ) -> anyhow::Result<AdbExecResult> {
            Ok(AdbExecResult {
                success: false,
                exit_code: Some(1),
                stdout: String::new(),
                stderr: String::new(),
            })
        }
    }

    let tmp = tempfile::tempdir().unwrap();
    let adb = DummyAdb;

    // 1. Unmeasured host RAM:
    //    - recommend_model(target_device="mobile") reports ram_mb=0, ram_measured=false (never 8192!)
    //    - switch_model(target="mobile") fails closed for gemma/lfm3/slq, allows paired_lan_offload
    //    - setup_inference fails closed with hardware_fits=false
    let mut unmeas_hw = HardwareProfile::from_json_str(
        r#"{"os":"macos","arch":"aarch64","cpu_brand":"Apple M2","cpu_cores":8,"cpu_isa":"Arm64NeonDotProd","ram_total_mb":16384,"ram_available_mb":0,"ram_available_measured":false,"gpus":[]}"#,
    )
    .unwrap();
    unmeas_hw.simulated = true;
    let unmeas_mem = BootMemorySnapshot {
        selfware_rss_mb: 48,
        llama_server_pid: None,
        llama_server_rss_mb: None,
        llama_server_ctx: None,
        combined_rss_mb: 48,
        system_available_mb: 0,
        system_total_mb: 16_384,
        measured: false,
    };
    let mut unmeas_env = build_boot_chat_environment_from_parts(
        unmeas_hw,
        unmeas_mem,
        40_960,
        true,
        tmp.path(),
        InstalledLocalRuntimes::default(),
    );
    {
        let mut ctx = BootToolExecutionContext::offline(&mut unmeas_env, &adb);
        let rec_mob = execute_boot_tool_call_async(
            "recommend_model",
            &serde_json::json!({"target_device": "mobile"}),
            &mut ctx,
        )
        .await;
        assert!(rec_mob.ok, "{rec_mob:?}");
        assert_eq!(rec_mob.data["ram_mb"], 0);
        assert_eq!(rec_mob.data["ram_measured"], false);
        assert_eq!(
            rec_mob.data["recommended_mobile_tier"],
            "paired_lan_offload"
        );

        // Explicit ram_mb override is honored cleanly even when host RAM is unmeasured.
        let rec_override = execute_boot_tool_call_async(
            "recommend_model",
            &serde_json::json!({"target_device": "mobile", "ram_mb": 4096}),
            &mut ctx,
        )
        .await;
        assert!(rec_override.ok);
        assert_eq!(rec_override.data["ram_mb"], 4096);
        assert_eq!(rec_override.data["ram_measured"], true);
        assert_eq!(
            rec_override.data["recommended_mobile_tier"],
            "tier2_builder_1gb"
        );

        for slug in ["gemma", "lfm3", "slq"] {
            let sw_fail = execute_boot_tool_call_async(
                "switch_model",
                &serde_json::json!({"model_slug": slug, "target": "mobile"}),
                &mut ctx,
            )
            .await;
            assert!(
                !sw_fail.ok,
                "unmeasured mobile RAM must reject {slug}: {sw_fail:?}"
            );
            assert_eq!(
                sw_fail.safety_violation.as_deref(),
                Some("mobile_tier_ram_exceeded")
            );
        }
        let sw_lan = execute_boot_tool_call_async(
            "switch_model",
            &serde_json::json!({"model_slug": "paired_lan_offload", "target": "mobile"}),
            &mut ctx,
        )
        .await;
        assert!(sw_lan.ok, "{sw_lan:?}");

        let setup_unmeas = execute_boot_tool_call_async(
            "setup_inference",
            &serde_json::json!({"port": 8788}),
            &mut ctx,
        )
        .await;
        assert!(!setup_unmeas.ok, "{setup_unmeas:?}");
        assert_eq!(setup_unmeas.data["hardware_fits"], false);
        assert_eq!(setup_unmeas.data["ram_measured"], false);
    }

    // 2. Tight 300 MiB measured RAM (`recommended_cohort_model_id() == "openrouter-free"`):
    //    setup_inference must fail with hardware_fits=false and NEVER spawn boot-assistant!
    std::fs::write(
        tmp.path().join(model::shipped_boot_model_spec().file_name),
        b"not-a-valid-gguf",
    )
    .unwrap();
    let mut tiny_hw = HardwareProfile::from_json_str(
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"Tiny","cpu_cores":2,"cpu_isa":"X86Avx2Fma","ram_total_mb":1024,"ram_available_mb":300,"ram_available_measured":true,"gpus":[]}"#,
    )
    .unwrap();
    tiny_hw.simulated = true;
    let tiny_mem = BootMemorySnapshot {
        selfware_rss_mb: 32,
        llama_server_pid: None,
        llama_server_rss_mb: None,
        llama_server_ctx: None,
        combined_rss_mb: 32,
        system_available_mb: 300,
        system_total_mb: 1_024,
        measured: true,
    };
    let mut tiny_env = build_boot_chat_environment_from_parts(
        tiny_hw,
        tiny_mem,
        20_480,
        true,
        tmp.path(),
        InstalledLocalRuntimes::default(),
    );
    {
        let mut ctx = BootToolExecutionContext::offline(&mut tiny_env, &adb);
        ctx.allow_live_spawn = true;
        ctx.active_model = Some("openrouter-free".to_string());
        let setup_tiny = execute_boot_tool_call_async(
            "setup_inference",
            &serde_json::json!({"port": 8789}),
            &mut ctx,
        )
        .await;
        assert!(
            !setup_tiny.ok,
            "300 MiB openrouter-free host must fail setup_inference: {setup_tiny:?}"
        );
        assert_eq!(setup_tiny.data["hardware_fits"], false);
    }
    let _ = std::fs::remove_file(tmp.path().join(model::shipped_boot_model_spec().file_name));

    // 3. Measured 16 GiB host:
    //    - setup_inference with allow_live_spawn=true but missing GGUF reports dry_run=true, live=false
    //    - switch_model checks config write Result (failing on symlink without mutating active_model)
    //      and reports dry_run == !allow_disk_write on both guide and card branches.
    let mut ok_hw = HardwareProfile::from_json_str(
        r#"{"os":"macos","arch":"aarch64","cpu_brand":"Apple M2 Max","cpu_cores":12,"cpu_isa":"Arm64NeonDotProd","ram_total_mb":16384,"ram_available_mb":16384,"ram_available_measured":true,"gpus":[]}"#,
    )
    .unwrap();
    ok_hw.simulated = true;
    let ok_mem = BootMemorySnapshot {
        selfware_rss_mb: 48,
        llama_server_pid: None,
        llama_server_rss_mb: None,
        llama_server_ctx: None,
        combined_rss_mb: 48,
        system_available_mb: 16_384,
        system_total_mb: 16_384,
        measured: true,
    };
    let mut ok_env = build_boot_chat_environment_from_parts(
        ok_hw,
        ok_mem,
        40_960,
        true,
        tmp.path(),
        InstalledLocalRuntimes::default(),
    );
    {
        let mut ctx = BootToolExecutionContext::offline(&mut ok_env, &adb);
        ctx.allow_live_spawn = true;
        ctx.active_model = Some("lfm3-1.7b-gsq-1gb".to_string());
        let plan_only = execute_boot_tool_call_async(
            "setup_inference",
            &serde_json::json!({"port": 8790, "ctx_size": 8192}),
            &mut ctx,
        )
        .await;
        assert!(plan_only.ok, "{plan_only:?}");
        assert_eq!(plan_only.data["dry_run"], true);
        assert_eq!(plan_only.data["live"], false);

        // dry_run == true when allow_disk_write == false on both guide and card branches
        ctx.allow_live_spawn = false;
        ctx.allow_disk_write = false;
        let dry_guide = execute_boot_tool_call_async(
            "switch_model",
            &serde_json::json!({"model_slug": "lfm3"}),
            &mut ctx,
        )
        .await;
        assert!(dry_guide.ok);
        assert_eq!(dry_guide.data["dry_run"], true);

        let dry_card = execute_boot_tool_call_async(
            "switch_model",
            &serde_json::json!({"model_slug": "openrouter-free"}),
            &mut ctx,
        )
        .await;
        assert!(dry_card.ok);
        assert_eq!(dry_card.data["dry_run"], true);

        // dry_run == false when allow_disk_write == true with valid config file
        let valid_cfg = tmp.path().join("valid_selfware.toml");
        ctx.allow_disk_write = true;
        ctx.config_path = Some(valid_cfg.clone());
        let wet_guide = execute_boot_tool_call_async(
            "switch_model",
            &serde_json::json!({"model_slug": "lfm3"}),
            &mut ctx,
        )
        .await;
        assert!(wet_guide.ok, "{wet_guide:?}");
        assert_eq!(wet_guide.data["dry_run"], false);

        let wet_card = execute_boot_tool_call_async(
            "switch_model",
            &serde_json::json!({"model_slug": "openrouter-free"}),
            &mut ctx,
        )
        .await;
        assert!(wet_card.ok, "{wet_card:?}");
        assert_eq!(wet_card.data["dry_run"], false);

        #[cfg(unix)]
        {
            let target_cfg = tmp.path().join("real_target.toml");
            std::fs::write(&target_cfg, "model = \"unchanged\"\n").unwrap();
            let symlink_cfg = tmp.path().join("symlink_selfware.toml");
            std::os::unix::fs::symlink(&target_cfg, &symlink_cfg).unwrap();

            ctx.config_path = Some(symlink_cfg);
            ctx.active_model = Some("sentinel-before-write".to_string());

            let fail_guide = execute_boot_tool_call_async(
                "switch_model",
                &serde_json::json!({"model_slug": "lfm3"}),
                &mut ctx,
            )
            .await;
            assert!(
                !fail_guide.ok,
                "symlink config write must fail: {fail_guide:?}"
            );
            assert_eq!(
                ctx.active_model.as_deref(),
                Some("sentinel-before-write"),
                "failed config write must leave active_model unchanged"
            );

            let fail_card = execute_boot_tool_call_async(
                "switch_model",
                &serde_json::json!({"model_slug": "openrouter-free"}),
                &mut ctx,
            )
            .await;
            assert!(
                !fail_card.ok,
                "symlink card config write must fail: {fail_card:?}"
            );
            assert_eq!(
                ctx.active_model.as_deref(),
                Some("sentinel-before-write"),
                "failed card config write must leave active_model unchanged"
            );
        }
    }
}

#[tokio::test]
async fn boot_tool_access_check_and_access_set_respect_ctx_and_guardrails() {
    use super::{
        build_boot_chat_environment_from_parts, execute_boot_tool_call_async,
        BootToolExecutionContext, InstalledLocalRuntimes,
    };
    use crate::boot::BootMemorySnapshot;
    use crate::engine::HardwareProfile;

    let tmp = tempfile::tempdir().unwrap();
    let cfg = tmp.path().join("selfware.toml");
    std::fs::write(&cfg, "endpoint = \"http://127.0.0.1:8787/v1\"\n").unwrap();
    let repo_dir = tmp.path().join("project");
    std::fs::create_dir_all(&repo_dir).unwrap();

    let adb = crate::cli::mobile_cmd::SystemAdbRunner;
    let mut hw = HardwareProfile::from_json_str(
        r#"{"os":"macos","arch":"aarch64","cpu_brand":"Apple M2 Max","cpu_cores":12,"cpu_isa":"Arm64NeonDotProd","ram_total_mb":16384,"ram_available_mb":16384,"ram_available_measured":true,"gpus":[]}"#,
    )
    .unwrap();
    hw.simulated = true;
    let mem = BootMemorySnapshot {
        selfware_rss_mb: 48,
        llama_server_pid: None,
        llama_server_rss_mb: None,
        llama_server_ctx: None,
        combined_rss_mb: 48,
        system_available_mb: 16_384,
        system_total_mb: 16_384,
        measured: true,
    };
    let mut env = build_boot_chat_environment_from_parts(
        hw,
        mem,
        40_960,
        true,
        tmp.path(),
        InstalledLocalRuntimes::default(),
    );

    let mut pre = crate::boot::env_doctor::EnvironmentPreflightInput::from_host(
        tmp.path().to_path_buf(),
        Some(cfg.clone()),
        None,
        None,
        None,
    );
    pre.env_vars.clear();

    let mut ctx = BootToolExecutionContext::offline(&mut env, &adb);
    ctx.cwd = Some(tmp.path().to_path_buf());
    ctx.config_path = Some(cfg.clone());
    ctx.preflight_input = Some(pre);
    ctx.allow_disk_write = false;

    let chk = execute_boot_tool_call_async(
        "access_check",
        &serde_json::json!({"kind": "endpoint"}),
        &mut ctx,
    )
    .await;
    assert!(!chk.ok, "{chk:?}");
    assert_eq!(chk.data["status"], "unverified");
    assert!(chk.safety_violation.is_none());

    let proxy_chk = execute_boot_tool_call_async(
        "access_check",
        &serde_json::json!({"kind": "proxy"}),
        &mut ctx,
    )
    .await;
    assert!(proxy_chk.ok, "{proxy_chk:?}");

    let folder_chk = execute_boot_tool_call_async(
        "access_check",
        &serde_json::json!({"kind": "folder", "path": repo_dir.display().to_string()}),
        &mut ctx,
    )
    .await;
    assert!(folder_chk.ok, "{folder_chk:?}");

    // Even with apply: true, allow_disk_write = false keeps it dry-run
    let dry = execute_boot_tool_call_async(
        "access_set",
        &serde_json::json!({"kind": "folder", "target": repo_dir.display().to_string(), "apply": true}),
        &mut ctx,
    )
    .await;
    assert!(dry.ok, "{dry:?}");
    assert_eq!(dry.data["status"], "dry_run_planned");

    // Guardrail blocks unsafe path even before execution
    let blocked = execute_boot_tool_call_async(
        "access_set",
        &serde_json::json!({"kind": "folder", "target": "~/.ssh", "apply": true}),
        &mut ctx,
    )
    .await;
    assert!(!blocked.ok);
    assert!(blocked.safety_violation.is_some());
}

#[tokio::test]
async fn boot_tool_schedule_run_due_task_mode_honest_failure() {
    use super::{
        build_boot_chat_environment_from_parts, execute_boot_tool_call_async,
        BootToolExecutionContext, InstalledLocalRuntimes,
    };
    use crate::boot::BootMemorySnapshot;
    use crate::engine::HardwareProfile;

    let tmp = tempfile::tempdir().unwrap();
    let repo_dir = tmp.path().join("project");
    std::fs::create_dir_all(&repo_dir).unwrap();
    let store_path = tmp.path().join("boot_task_schedules.json");

    let adb = crate::cli::mobile_cmd::SystemAdbRunner;
    let mut hw = HardwareProfile::from_json_str(
        r#"{"os":"macos","arch":"aarch64","cpu_brand":"Apple M2 Max","cpu_cores":12,"cpu_isa":"Arm64NeonDotProd","ram_total_mb":16384,"ram_available_mb":16384,"ram_available_measured":true,"gpus":[]}"#,
    )
    .unwrap();
    hw.simulated = true;
    let mem = BootMemorySnapshot {
        selfware_rss_mb: 48,
        llama_server_pid: None,
        llama_server_rss_mb: None,
        llama_server_ctx: None,
        combined_rss_mb: 48,
        system_available_mb: 16_384,
        system_total_mb: 16_384,
        measured: true,
    };
    let mut env = build_boot_chat_environment_from_parts(
        hw,
        mem,
        40_960,
        true,
        tmp.path(),
        InstalledLocalRuntimes::default(),
    );

    let mut ctx = BootToolExecutionContext::offline(&mut env, &adb);
    ctx.cwd = Some(tmp.path().to_path_buf());
    ctx.allow_disk_write = true;
    ctx.allow_live_spawn = true;

    let set_out = execute_boot_tool_call_async(
        "schedule_set",
        &serde_json::json!({
            "name": "task-check",
            "cron_expr": "0 * * * *",
            "task": "summarize git status",
            "workdir": repo_dir.display().to_string(),
            "store_path": store_path.display().to_string(),
        }),
        &mut ctx,
    )
    .await;
    assert!(set_out.ok, "{set_out:?}");

    let due_out = execute_boot_tool_call_async(
        "schedule_run_due",
        &serde_json::json!({
            "dry_run": false,
            "now": "2026-12-13T17:00:00Z",
            "store_path": store_path.display().to_string(),
        }),
        &mut ctx,
    )
    .await;
    assert!(
        !due_out.ok,
        "boot schedule_run_due on unexecuted task-mode job must return ok == false: {due_out:?}"
    );
    assert_eq!(due_out.data["due"][0]["status"], "queued_for_agent");
    assert_eq!(due_out.data["due"][0]["executed"], false);
}

#[tokio::test]
async fn boot_tool_download_model_and_setup_inference_refuse_header_only_unpinned_gguf() {
    use super::{
        build_boot_chat_environment_from_parts, execute_boot_tool_call_async,
        BootToolExecutionContext, InstalledLocalRuntimes,
    };
    use crate::boot::model;
    use crate::boot::BootMemorySnapshot;
    use crate::engine::HardwareProfile;

    let _guard = crate::test_support::EnvGuard::capture(&[
        "SELFWARE_BOOT_DIR",
        "SELFWARE_BOOT_MODEL",
        "SELFWARE_OFFLINE",
        "SELFWARE_SIMULATE_HARDWARE_JSON",
    ]);
    std::env::remove_var("SELFWARE_SIMULATE_HARDWARE_JSON");
    let _offline = crate::boot::offline_fallback::ScopedProcessOfflineMode::enter(true);

    let tmp = tempfile::tempdir().unwrap();
    let boot_dir = tmp.path().join("boot");
    std::fs::create_dir_all(&boot_dir).unwrap();
    std::env::remove_var("SELFWARE_BOOT_DIR");

    let header_gguf_bytes =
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

    let custom_override = tmp.path().join("Selfware-FunctionGemma-270M-header.gguf");
    std::fs::write(&custom_override, &header_gguf_bytes).unwrap();
    assert!(
        model::validate_custom_boot_gemma3_gguf(&custom_override).is_ok(),
        "fixture must pass header-only gemma3 inspection"
    );

    let adb = crate::cli::mobile_cmd::SystemAdbRunner;
    let mut hw = HardwareProfile::from_json_str(
        r#"{"os":"macos","arch":"aarch64","cpu_brand":"Apple M2 Max","cpu_cores":12,"cpu_isa":"Arm64NeonDotProd","ram_total_mb":16384,"ram_available_mb":16384,"ram_available_measured":true,"gpus":[]}"#,
    )
    .unwrap();
    hw.simulated = false;
    let mem = BootMemorySnapshot {
        selfware_rss_mb: 48,
        llama_server_pid: None,
        llama_server_rss_mb: None,
        llama_server_ctx: None,
        combined_rss_mb: 48,
        system_available_mb: 16_384,
        system_total_mb: 16_384,
        measured: true,
    };
    let mut env = build_boot_chat_environment_from_parts(
        hw,
        mem,
        40_960,
        true,
        &boot_dir,
        InstalledLocalRuntimes::default(),
    );

    // 1. Live `download_model("gemma")` with `SELFWARE_BOOT_MODEL` pointing to a header-only
    //    unpinned GGUF must fail closed (`ok == false`) and NEVER report `sha256_verified == true`.
    std::env::set_var("SELFWARE_BOOT_MODEL", &custom_override);
    {
        let mut ctx = BootToolExecutionContext::offline(&mut env, &adb);
        ctx.allow_network = true;
        ctx.allow_disk_write = true;
        let out = execute_boot_tool_call_async(
            "download_model",
            &serde_json::json!({"model_slug": "gemma"}),
            &mut ctx,
        )
        .await;
        assert!(
            !out.ok,
            "download_model must reject header-only SELFWARE_BOOT_MODEL override: {out:?}"
        );
        assert_ne!(
            out.data.get("sha256_verified").and_then(|v| v.as_bool()),
            Some(true),
            "download_model must never stamp sha256_verified=true on unpinned GGUF: {out:?}"
        );
        assert_eq!(
            out.data.get("sha256_verified").and_then(|v| v.as_bool()),
            Some(false)
        );
    }

    // 2. Live `download_model("gemma")` and `setup_inference` with staged / header-only GGUFs
    //    inside `boot_dir` must also fail closed (`ok == false`, `sha256_verified == false`).
    std::env::remove_var("SELFWARE_BOOT_MODEL");
    std::fs::write(
        boot_dir.join("Selfware-FunctionGemma-270M-Unified-v7.gguf"),
        &header_gguf_bytes,
    )
    .unwrap();
    std::fs::write(
        boot_dir.join(model::FINETUNED_BOOT_MODEL_FILENAMES[0]),
        &header_gguf_bytes,
    )
    .unwrap();
    let shipped_dest = boot_dir.join(model::shipped_boot_model_spec().file_name);
    std::fs::write(&shipped_dest, &header_gguf_bytes).unwrap();
    assert!(model::validate_custom_boot_gemma3_gguf(&shipped_dest).is_ok());

    {
        let mut ctx = BootToolExecutionContext::offline(&mut env, &adb);
        ctx.allow_network = true;
        ctx.allow_disk_write = true;
        let out = execute_boot_tool_call_async(
            "download_model",
            &serde_json::json!({"model_slug": "gemma"}),
            &mut ctx,
        )
        .await;
        assert!(
            !out.ok,
            "download_model must reject header-only staged GGUFs in boot_dir: {out:?}"
        );
        assert_ne!(
            out.data.get("sha256_verified").and_then(|v| v.as_bool()),
            Some(true),
            "download_model must never stamp sha256_verified=true on unpinned staged GGUF: {out:?}"
        );
        assert_eq!(
            out.data.get("sha256_verified").and_then(|v| v.as_bool()),
            Some(false)
        );
    }

    {
        let mut ctx = BootToolExecutionContext::offline(&mut env, &adb);
        ctx.allow_live_spawn = true;
        ctx.active_model = Some(model::SHIPPED_BOOT_MODEL_ID.to_string());
        let setup_out = execute_boot_tool_call_async(
            "setup_inference",
            &serde_json::json!({"port": 8791, "ctx_size": 4096}),
            &mut ctx,
        )
        .await;
        assert!(
            !setup_out.ok,
            "setup_inference must refuse live spawn on unpinned header-only GGUF: {setup_out:?}"
        );
        assert_eq!(
            setup_out
                .data
                .get("sha256_verified")
                .and_then(|v| v.as_bool()),
            Some(false)
        );
    }
}
