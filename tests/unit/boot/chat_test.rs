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
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"AMD Ryzen 7","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":8192,"ram_available_mb":6144,"gpus":[{"vendor":"Nvidia","name":"RTX 4080","vram_total_mb":16384,"vram_free_mb":15500,"vram_free_measured":true,"unified_memory":false}]}"#,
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
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"EPYC","cpu_cores":16,"cpu_isa":"X86Avx2Fma","ram_total_mb":32768,"ram_available_mb":28672}"#,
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
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"Tiny VPS","cpu_cores":2,"cpu_isa":"X86Avx2Fma","ram_total_mb":512,"ram_available_mb":256}"#,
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
