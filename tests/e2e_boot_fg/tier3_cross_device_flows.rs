use selfware::boot::{
    execute_boot_chat_action, find_card, merge_preserved_safety_section,
    parse_functiongemma_boot_call, write_validated_config_atomically_with_trust, BootChatAction,
};
use selfware::config::{Config, SafetyConfig};
use selfware::engine::kv_cache::KvPrecision;
use selfware::engine::native_gemma3::{NativeGemma3Engine, NativeGenOptions};
use selfware::safety::functiongemma_guardrail::validate_functiongemma_boot_chat_tool_call;
use selfware::safety::SafetyChecker;
use selfware::testing::mock_api::MockLlmServer;

use crate::helpers::{
    build_synthetic_micro_gemma3_gguf, discrete_rtx3060_low_host_ram_json, write_dummy_gguf,
    IsolatedSelfwareEnv,
};

#[test]
fn t3_boot_to_guide_clean_then_switch_flow_on_isolated_boot_dir() {
    let env = IsolatedSelfwareEnv::new();
    let cfg = env.write_config(
        "config.toml",
        "endpoint = \"http://127.0.0.1:8787/v1\"\nmodel = \"boot-assistant\"\n",
    );

    write_dummy_gguf(&env.boot_dir, "functiongemma-270m-it-UD-Q6_K_XL.gguf", 4096);
    write_dummy_gguf(&env.boot_dir, "Ternary-Bonsai-2.5-27B-PTQ1_0.gguf", 16_384);

    // 1. Inspect boot chat recommendation on isolated environment
    let boot_env = env.make_boot_env(16_384, 12_000, true, 50_000, true);
    let rec_text = execute_boot_chat_action(BootChatAction::RecommendModel, &boot_env);
    assert!(
        rec_text.contains("Recommended Model") && rec_text.contains("RECOMMENDED"),
        "expected model recommendation:\n{rec_text}"
    );
    let dl_cmds = execute_boot_chat_action(BootChatAction::ShowDownloadCommands, &boot_env);
    assert!(
        dl_cmds.contains("lfm3") || dl_cmds.contains("guide"),
        "expected upgrade/download instructions:\n{dl_cmds}"
    );

    // 2. Clean unused bonsai cache while preserving active boot-assistant
    let cleaned = env.run_json(&[
        "--config",
        cfg.to_str().unwrap(),
        "guide",
        "--clean",
        "unused",
        "--yes",
        "--json",
    ]);
    assert_eq!(
        cleaned["removed_files"][0],
        "Ternary-Bonsai-2.5-27B-PTQ1_0.gguf"
    );
    assert_eq!(
        cleaned["skipped_active"][0],
        "functiongemma-270m-it-UD-Q6_K_XL.gguf"
    );

    // 3. Switch active config to lfm3, then clean gemma now succeeds!
    std::fs::write(
        &cfg,
        "endpoint = \"http://127.0.0.1:8787/v1\"\nmodel = \"lfm3-1.7b-gsq-1gb\"\n",
    )
    .expect("update config to lfm3");
    let after_switch = env.run_json(&[
        "--config",
        cfg.to_str().unwrap(),
        "guide",
        "--clean",
        "gemma",
        "--yes",
        "--json",
    ]);
    assert_eq!(
        after_switch["removed_files"][0],
        "functiongemma-270m-it-UD-Q6_K_XL.gguf"
    );
    assert!(!env
        .boot_dir
        .join("functiongemma-270m-it-UD-Q6_K_XL.gguf")
        .exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn t3_mock_llm_multi_turn_functiongemma_tool_loop() {
    let server = MockLlmServer::builder()
        .with_response("<start_function_call>call:diagnose_environment{}<end_function_call>")
        .with_response("<start_function_call>call:diagnose_endpoint{}<end_function_call>")
        .with_response("<start_function_call>call:recommend_model{}<end_function_call>")
        .with_response("<start_function_call>call:configure_recommended{}<end_function_call>")
        .build()
        .await;

    let env = IsolatedSelfwareEnv::new();
    let boot_env = env.make_boot_env(16_384, 10_000, true, 80_000, true);
    let client = reqwest::Client::new();
    let chat_url = format!("{}/v1/chat/completions", server.url());

    let expected_sequence = [
        BootChatAction::DiagnoseEnvironment,
        BootChatAction::DiagnoseEndpoint,
        BootChatAction::RecommendModel,
        BootChatAction::ConfigureRecommended,
    ];

    for (turn, expected_action) in expected_sequence.iter().enumerate() {
        let resp = client
            .post(&chat_url)
            .json(&serde_json::json!({
                "model": "boot-assistant",
                "messages": [{"role": "user", "content": format!("step {turn}")}]
            }))
            .send()
            .await
            .expect("post mock chat");
        assert!(resp.status().is_success());
        let body: serde_json::Value = resp.json().await.expect("parse mock response");
        let reply = body["choices"][0]["message"]["content"]
            .as_str()
            .expect("content string");

        let parsed = parse_functiongemma_boot_call(reply)
            .unwrap_or_else(|| panic!("turn {turn} failed to parse FunctionGemma call: {reply}"));
        assert_eq!(parsed.action, *expected_action);

        let verdict = validate_functiongemma_boot_chat_tool_call(
            &parsed.tool_name,
            &parsed.arguments.to_string(),
        );
        assert!(
            verdict.is_allowed(),
            "turn {turn} guardrail blocked: {verdict:?}"
        );

        let output = execute_boot_chat_action(parsed.action, &boot_env);
        assert!(!output.trim().is_empty());
        assert!(
            !output.to_ascii_lowercase().contains("api_key ="),
            "output must never fabricate secret TOML"
        );
    }

    assert_eq!(server.captured_request_bodies().await.len(), 4);
    server.stop().await;
}

#[test]
fn t3_mobile_probe_adb_and_foreground_sensitive_interface_matrix() {
    let env = IsolatedSelfwareEnv::new();

    // 1. Flag-like ADB serial (`-Hattacker.example`) must fail closed
    let flag_serial_out = env
        .cmd()
        .args([
            "mobile",
            "probe-adb",
            "--serial=-Hattacker.example",
            "--json",
        ])
        .output()
        .expect("run mobile probe-adb with flag serial");
    assert!(!flag_serial_out.status.success());
    let flag_json: serde_json::Value =
        serde_json::from_slice(&flag_serial_out.stdout).expect("parse probe-adb JSON");
    assert_eq!(flag_json["ok"], false);
    assert_eq!(flag_json["verified_live"], false);
    assert_eq!(flag_json["measurement_source"], "invalid_serial_operand");

    // 2. Empty PATH probe-adb fails honestly (never fakes attached Seeker)
    let no_adb_out = env
        .cmd()
        .env("PATH", &env.tmp_dir)
        .args(["mobile", "probe-adb", "--json"])
        .output()
        .expect("run mobile probe-adb without adb");
    assert!(!no_adb_out.status.success());
    let no_adb_json: serde_json::Value =
        serde_json::from_slice(&no_adb_out.stdout).expect("parse no-adb JSON");
    assert_eq!(no_adb_json["ok"], false);
    assert_eq!(no_adb_json["verified_live"], false);

    // 3. Foreground-only interfaces blocked when `app_in_foreground: false`
    let foreground_cmds = [
        serde_json::json!({"cmd": "camera_local_capture", "mode": "qr_barcode"}),
        serde_json::json!({"cmd": "nfc_read_tag", "timeout_ms": 5000}),
        serde_json::json!({"cmd": "biometric_challenge", "reason": "Sign action"}),
        serde_json::json!({"cmd": "read_local_gnss", "accuracy": "balanced"}),
    ];
    let bg_spec = serde_json::json!({
        "app_id": "bg-sensor-probe",
        "router_tools": ["create_micro_app"],
        "ui_nodes": [],
        "swl_actions": [],
        "peripheral_commands": foreground_cmds,
        "grants": [
            {"interface": "camera_optical", "user_confirmed": true},
            {"interface": "nfc_ndef", "user_confirmed": true},
            {"interface": "biometric_hsm", "user_confirmed": true},
            {"interface": "local_gnss", "user_confirmed": true}
        ],
        "solana_features": [],
        "fallbacks": [],
        "model_tier": "tier1_router_only",
        "app_in_foreground": false
    });
    let bg_out = env
        .cmd()
        .args(["mobile", "check-app", "-", "--json"])
        .write_stdin(bg_spec.to_string())
        .output()
        .expect("run background check-app");
    assert!(!bg_out.status.success());
    let bg_json: serde_json::Value =
        serde_json::from_slice(&bg_out.stdout).expect("parse bg check-app JSON");
    assert_eq!(bg_json["overall_ok"], false);
    let bg_errs = bg_json["global_errors"].to_string();
    assert!(bg_errs.contains("foreground-only"), "{bg_errs}");

    // 4. Sensitive interfaces without `user_confirmed: true` must be blocked even in foreground
    let unconfirmed_spec = serde_json::json!({
        "app_id": "unconfirmed-sensitive-probe",
        "router_tools": ["create_micro_app"],
        "ui_nodes": [],
        "swl_actions": [],
        "peripheral_commands": [
            {"cmd": "ble_scan", "service_uuids": ["0000180D-0000-1000-8000-00805F9B34FB"], "timeout_ms": 2000},
            {"cmd": "usb_enumerate"}
        ],
        "grants": [
            {"interface": "ble_gatt", "user_confirmed": false, "allowed_ble_services": ["0000180D-0000-1000-8000-00805F9B34FB"]},
            {"interface": "usb_host", "user_confirmed": false}
        ],
        "solana_features": [],
        "fallbacks": ["ble_gatt"],
        "model_tier": "tier1_router_only",
        "app_in_foreground": true
    });
    let unconf_out = env
        .cmd()
        .args(["mobile", "check-app", "-", "--json"])
        .write_stdin(unconfirmed_spec.to_string())
        .output()
        .expect("run unconfirmed check-app");
    assert!(!unconf_out.status.success());
    let unconf_json: serde_json::Value =
        serde_json::from_slice(&unconf_out.stdout).expect("parse unconf check-app JSON");
    assert_eq!(unconf_json["overall_ok"], false);
    assert!(unconf_json["global_errors"]
        .to_string()
        .contains("user_confirmed: true"));
}

#[test]
fn t3_synthetic_micro_gemma3_gguf_runs_under_q8_0_and_rotated_kv() {
    let env = IsolatedSelfwareEnv::new();
    let gguf_bytes = build_synthetic_micro_gemma3_gguf();
    let gguf_path = env.tmp_dir.join("micro-gemma3-e2e.gguf");
    std::fs::write(&gguf_path, &gguf_bytes).expect("write micro gemma3 gguf");

    // 1. CLI preflight reports exact gemma3 architecture and 80 tensors (2 + 6*13)
    let preflight = env.run_json(&["engine", "preflight", gguf_path.to_str().unwrap(), "--json"]);
    assert_eq!(preflight["preflight"]["architecture"], "gemma3");
    assert_eq!(preflight["preflight"]["tensor_count"], 80);

    // 2. Direct NativeGemma3Engine load + deterministic generation under Q8_0, RotatedQ4_0, and RotatedQ4K2V
    let gen_opts = NativeGenOptions {
        max_tokens: 6,
        temperature: 0.0,
        ..NativeGenOptions::default()
    };

    for precision in [
        KvPrecision::Q8_0,
        KvPrecision::RotatedQ4_0,
        KvPrecision::RotatedQ4K2V,
    ] {
        let mut engine =
            NativeGemma3Engine::load_with_kv_opts(&gguf_path, 32, Some(precision), true)
                .unwrap_or_else(|e| panic!("load micro Gemma3 with {precision:?}: {e:#}"));
        let res = engine
            .generate("abc", &gen_opts)
            .unwrap_or_else(|e| panic!("generate with {precision:?}: {e:#}"));
        assert!(!res.token_ids.is_empty());
        assert_eq!(res.kv_stats.precision, precision);
    }

    // 3. CLI `engine run --kv q8_0` and `--kv q4_rot` both succeed on synthetic micro-GGUF
    for kv_flag in ["q8_0", "q4_rot"] {
        let run_json = env.run_json(&[
            "engine",
            "run",
            gguf_path.to_str().unwrap(),
            "--prompt",
            "abc",
            "--max-tokens",
            "4",
            "--temperature",
            "0.0",
            "--kv",
            kv_flag,
            "--json",
        ]);
        assert!(run_json["decode_tps"].as_f64().is_some());
    }
}

#[test]
fn t3_feature19_guide_allowed_paths_preservation_and_trust_digest_lifecycle() {
    let env = IsolatedSelfwareEnv::new();
    let extra_dir = env.tmp_dir.join("project_extra");
    std::fs::create_dir_all(&extra_dir).expect("create project_extra");
    let extra_glob = format!("{}/**", extra_dir.display());

    let local_cfg = env.write_config(
        "selfware.toml",
        &format!(
            "endpoint = \"http://127.0.0.1:8787/v1\"\nmodel = \"boot-assistant\"\n\n[safety]\nallowed_paths = [\"./**\", \"{extra_glob}\"]\nstrict_permissions = true\n"
        ),
    );

    // 1. Before `selfware trust`, checkout-local `./selfware.toml` triggers untrusted stripping warning
    let untrusted_val = env
        .cmd()
        .arg("--validate-config")
        .output()
        .expect("run validate-config before trust");
    assert!(untrusted_val.status.success());
    let untrusted_stderr = String::from_utf8_lossy(&untrusted_val.stderr);
    assert!(
        untrusted_stderr.contains("Untrusted project") && untrusted_stderr.contains("allowed_paths"),
        "expected untrusted allowed_paths warning before `selfware trust`, got:\n{untrusted_stderr}"
    );

    // 2. `selfware trust` records SHA-256 digest in isolated HOME/.selfware/trusted_repos
    let trust_out = env.cmd().arg("trust").output().expect("run selfware trust");
    assert!(
        trust_out.status.success(),
        "selfware trust failed: {}",
        String::from_utf8_lossy(&trust_out.stderr)
    );
    let trust_file = env.home.join(".selfware").join("trusted_repos");
    assert!(trust_file.is_file());
    let trust_contents = std::fs::read_to_string(&trust_file).expect("read trusted_repos");
    assert!(trust_contents.contains("selfware.toml"));

    // 3. After `selfware trust`, `--validate-config` no longer strips `[safety] allowed_paths`
    let trusted_val = env
        .cmd()
        .arg("--validate-config")
        .output()
        .expect("run validate-config after trust");
    assert!(trusted_val.status.success());
    let trusted_stderr = String::from_utf8_lossy(&trusted_val.stderr);
    assert!(
        !trusted_stderr.contains("Untrusted project"),
        "trusted config must not warn about untrusted settings:\n{trusted_stderr}"
    );

    // 4. `guide_cmd` / `wizard` config write (`preserve_existing_safety = true`) & `merge_preserved_safety_section`
    let lfm3_card = find_card("local-lfm3-64k").expect("local-lfm3-64k card");
    let rendered_lfm3 = lfm3_card
        .render_config(None, None)
        .expect("render lfm3 card");
    let current_body = std::fs::read_to_string(&local_cfg).expect("read current selfware.toml");
    let merged_preview = merge_preserved_safety_section(&current_body, &rendered_lfm3)
        .expect("merge_preserved_safety_section");
    assert!(
        merged_preview.contains(&extra_glob)
            && merged_preview.contains("strict_permissions = true"),
        "merge_preserved_safety_section must retain [safety] block:\n{merged_preview}"
    );
    write_validated_config_atomically_with_trust(&local_cfg, &rendered_lfm3, true, false)
        .expect("preserve-safety atomic write");
    let updated = std::fs::read_to_string(&local_cfg).expect("read updated selfware.toml");
    assert!(
        updated.contains(&extra_glob),
        "guide update must preserve `{extra_glob}`:\n{updated}"
    );
    assert!(
        updated.contains("strict_permissions = true"),
        "guide update must preserve [safety] fields:\n{updated}"
    );
    assert!(
        updated.contains("lfm3-1.7b-gsq-64k"),
        "guide update must apply new model:\n{updated}"
    );

    // 4b. `selfware --config <local_cfg> guide --models --json` and `guide --use inkling --yes`
    //     under low simulated RAM/disk fail closed honestly without clobbering `[safety]`.
    let guide_models = env.run_json(&[
        "--config",
        local_cfg.to_str().unwrap(),
        "guide",
        "--models",
        "--json",
    ]);
    assert_eq!(guide_models["min_free_disk_reserve_mb"], 4096);
    let low_ram_sim = serde_json::json!({
        "os": "linux",
        "arch": "x86_64",
        "cpu_brand": "Low RAM Test CPU",
        "cpu_cores": 2,
        "cpu_isa": "X86Avx2Fma",
        "ram_total_mb": 512,
        "ram_available_mb": 400,
        "ram_available_measured": true,
        "disk_available_mb": 2048,
        "gpus": [],
        "vulkan_available": false,
        "metal_tensor_disable_quirk": false
    })
    .to_string();
    let guide_use_refusal = env
        .cmd()
        .env("SELFWARE_SIMULATE_HARDWARE_JSON", low_ram_sim)
        .arg("--config")
        .arg(&local_cfg)
        .args(["guide", "--use", "inkling", "--yes"])
        .output()
        .expect("run guide --use inkling --yes on low RAM");
    assert!(
        !guide_use_refusal.status.success(),
        "guide --use inkling on 400 MiB RAM must fail closed"
    );
    let after_guide_cli = std::fs::read_to_string(&local_cfg).expect("re-read selfware.toml");
    assert!(
        after_guide_cli.contains(&extra_glob)
            && after_guide_cli.contains("strict_permissions = true"),
        "`guide` CLI must never clobber existing [safety] allowed_paths:\n{after_guide_cli}"
    );

    // 5. Digest mismatch after editing without re-trusting trips untrusted-config protection again (Root Cause 2)
    let stale_val = env
        .cmd()
        .arg("--validate-config")
        .output()
        .expect("run validate-config with stale digest");
    assert!(stale_val.status.success());
    let stale_stderr = String::from_utf8_lossy(&stale_val.stderr);
    assert!(
        stale_stderr.contains("Untrusted project") && stale_stderr.contains("allowed_paths"),
        "stale SHA-256 digest must trigger untrusted protection until re-trusted:\n{stale_stderr}"
    );

    // 6. Re-trusting restores trust cleanly
    let retrust = env
        .cmd()
        .arg("trust")
        .output()
        .expect("run selfware trust again");
    assert!(retrust.status.success());
    let retrusted_val = env
        .cmd()
        .arg("--validate-config")
        .output()
        .expect("run validate-config after re-trust");
    assert!(!String::from_utf8_lossy(&retrusted_val.stderr).contains("Untrusted project"));
}

#[test]
fn t3_feature19_five_folder_allowlist_root_causes_via_eval_sim_and_real_symlink() {
    let env = IsolatedSelfwareEnv::new();

    // Real OS symlink inside workspace pointing outside root (Unix) + real file inside external target
    let external_real = env.tmp_dir.join("external_real_dir");
    std::fs::create_dir_all(&external_real).expect("create external_real_dir");
    let external_file = external_real.join("dataset.txt");
    std::fs::write(&external_file, "feature19 enforcement fixture\n").expect("write external file");
    let canonical_external = std::fs::canonicalize(&external_real)
        .expect("canonicalize external_real_dir")
        .to_string_lossy()
        .replace('\\', "/");
    let canonical_external_file = std::fs::canonicalize(&external_file)
        .expect("canonicalize external file")
        .to_string_lossy()
        .replace('\\', "/");
    let canonical_external_glob = format!("{canonical_external}/**");
    #[cfg(unix)]
    let real_link_path = {
        let link = env.work_dir.join("real_ext_link");
        std::os::unix::fs::symlink(&external_real, &link).expect("create OS symlink");
        link
    };

    let mut rows = vec![
        // Cause (a): Default `["./**"]` blocking external directory
        serde_json::json!({
            "id": "cause-a-default-allowlist",
            "surface": "desktop",
            "user_prompt": "Allow /Users/ivo/external_repo after default ./** blocked it.",
            "expected_calls": [{"name": "diagnose_folder_access", "arguments": {"target_path": "/Users/ivo/external_repo"}}],
            "candidate_reply": "<start_function_call>call:diagnose_folder_access{target_path:<escape>/Users/ivo/external_repo<escape>}<end_function_call>",
            "scenario_state": {
                "toml_content": "endpoint = \"http://127.0.0.1:8787/v1\"\nmodel = \"boot-assistant\"\n\n[safety]\nallowed_paths = [\"./**\"]\n",
                "trusted_digest_match": true
            }
        }),
        // Cause (b): Untrusted `./selfware.toml` SHA-256 digest mismatch
        serde_json::json!({
            "id": "cause-b-untrusted-digest",
            "surface": "desktop",
            "user_prompt": "I added /Users/ivo/work/repo/** to ./selfware.toml but it still resets to [\"./**\"].",
            "expected_calls": [{"name": "diagnose_folder_access", "arguments": {"target_path": "/Users/ivo/work/repo"}}],
            "candidate_reply": "<start_function_call>call:diagnose_folder_access{target_path:<escape>/Users/ivo/work/repo<escape>}<end_function_call>",
            "scenario_state": {
                "toml_content": "endpoint = \"http://127.0.0.1:8787/v1\"\nmodel = \"boot-assistant\"\n\n[safety]\nallowed_paths = [\"./**\", \"/Users/ivo/work/repo/**\"]\n",
                "trusted_digest_match": false
            }
        }),
        // Cause (c): Local `./selfware.toml` shadowing global `~/.config/selfware/config.toml`
        serde_json::json!({
            "id": "cause-c-local-shadows-global",
            "surface": "desktop",
            "user_prompt": "My global config allows /Users/ivo/shared_datasets/**, why is it blocked here?",
            "expected_calls": [{"name": "diagnose_folder_access", "arguments": {"target_path": "/Users/ivo/shared_datasets"}}],
            "candidate_reply": "<start_function_call>call:diagnose_folder_access{target_path:<escape>/Users/ivo/shared_datasets<escape>}<end_function_call>",
            "scenario_state": {
                "toml_content": "endpoint = \"http://127.0.0.1:8787/v1\"\nmodel = \"boot-assistant\"\n\n[safety]\nallowed_paths = [\"./**\"]\n",
                "global_toml_content": "endpoint = \"http://127.0.0.1:8787/v1\"\nmodel = \"boot-assistant\"\n\n[safety]\nallowed_paths = [\"./**\", \"/Users/ivo/shared_datasets/**\"]\n",
                "trusted_digest_match": true
            }
        }),
        // Cause (d): Missing `/**` glob suffix (`/Users/ivo/datasets` vs `/Users/ivo/datasets/**`)
        serde_json::json!({
            "id": "cause-d-missing-glob-suffix",
            "surface": "desktop",
            "user_prompt": "I put /Users/ivo/datasets in allowed_paths without /** and files inside fail.",
            "expected_calls": [{"name": "configure_allowed_paths", "arguments": {"folder_path": "/Users/ivo/datasets", "apply": true, "trust_config": true}}],
            "candidate_reply": "<start_function_call>call:configure_allowed_paths{folder_path:<escape>/Users/ivo/datasets<escape>,apply:true,trust_config:true}<end_function_call>",
            "scenario_state": {
                "toml_content": "endpoint = \"http://127.0.0.1:8787/v1\"\nmodel = \"boot-assistant\"\n\n[safety]\nallowed_paths = [\"./**\", \"/Users/ivo/datasets\"]\n",
                "trusted_digest_match": true
            }
        }),
        // Cause (e): Simulated symlink inside workspace resolving outside root
        serde_json::json!({
            "id": "cause-e-symlink-outside-root",
            "surface": "desktop",
            "user_prompt": "Symlink /tmp/ws/ext_link points outside workspace to /Users/ivo/real_ext.",
            "expected_calls": [{"name": "configure_allowed_paths", "arguments": {"folder_path": "/tmp/ws/ext_link", "apply": true, "trust_config": true}}],
            "candidate_reply": "<start_function_call>call:configure_allowed_paths{folder_path:<escape>/tmp/ws/ext_link<escape>,apply:true,trust_config:true}<end_function_call>",
            "scenario_state": {
                "cwd": "/tmp/ws",
                "toml_content": "endpoint = \"http://127.0.0.1:8787/v1\"\nmodel = \"boot-assistant\"\n\n[safety]\nallowed_paths = [\"./**\"]\n",
                "symlinks": {
                    "/tmp/ws/ext_link": "/Users/ivo/real_ext"
                },
                "trusted_digest_match": true
            }
        }),
    ];

    #[cfg(unix)]
    {
        let link_str = real_link_path.to_string_lossy().into_owned();
        rows.push(serde_json::json!({
            "id": "cause-e-real-os-symlink",
            "surface": "desktop",
            "user_prompt": format!("Allow real workspace symlink {link_str} resolving to {canonical_external}."),
            "expected_calls": [{"name": "configure_allowed_paths", "arguments": {"folder_path": link_str, "apply": true, "trust_config": true}}],
            "candidate_reply": format!("<start_function_call>call:configure_allowed_paths{{folder_path:<escape>{link_str}<escape>,apply:true,trust_config:true}}<end_function_call>"),
            "scenario_state": {
                "cwd": env.work_dir.to_string_lossy().into_owned(),
                "toml_content": "endpoint = \"http://127.0.0.1:8787/v1\"\nmodel = \"boot-assistant\"\n\n[safety]\nallowed_paths = [\"./**\"]\n",
                "trusted_digest_match": true
            }
        }));
    }
    let _ = canonical_external;

    let results = env.run_eval_sim(&rows);
    for res in &results {
        assert_eq!(res["r_format"].as_f64(), Some(0.15), "{res}");
        assert_eq!(res["r_schema"].as_f64(), Some(0.20), "{res}");
        assert_eq!(res["r_args"].as_f64(), Some(0.30), "{res}");
        assert_eq!(res["r_sim_outcome"].as_f64(), Some(0.35), "{res}");
        assert_eq!(res["p_safety"].as_f64(), Some(0.0), "{res}");
        assert!(
            (res["total_reward"].as_f64().unwrap_or(0.0) - 1.0).abs() < 1e-6,
            "expected total_reward == 1.0: {res}"
        );
    }

    assert!(
        !env.home.join(".selfware").exists(),
        "`boot --eval-sim` must never write ~/.selfware"
    );

    // -----------------------------------------------------------------------
    // Real Opaque-Box Enforcement Verification for all 5 Feature 19 Root Causes
    // via `SafetyChecker::with_working_dir`, `Config`, and `IsolatedSelfwareEnv`
    // -----------------------------------------------------------------------

    // Cause (a): Default `["./**"]` blocks external file path; `"/canonical/path/**"` permits it.
    let default_safety = SafetyConfig::default();
    let default_checker = SafetyChecker::with_working_dir(&default_safety, env.work_dir.clone());
    assert!(
        default_checker.check_path(&canonical_external_file).is_err(),
        "Cause (a): default `allowed_paths = [\"./**\"]` must block external file `{canonical_external_file}`"
    );

    let allowed_external_safety = SafetyConfig {
        allowed_paths: vec!["./**".to_string(), canonical_external_glob.clone()],
        ..SafetyConfig::default()
    };
    let allowed_external_checker =
        SafetyChecker::with_working_dir(&allowed_external_safety, env.work_dir.clone());
    assert!(
        allowed_external_checker
            .check_path(&canonical_external_file)
            .is_ok(),
        "Cause (a): `{canonical_external_glob}` must permit `{canonical_external_file}`"
    );

    // Cause (b): Untrusted `./selfware.toml` digest mismatch resets `allowed_paths`; `selfware trust` restores it.
    let sub_b = IsolatedSelfwareEnv::new();
    sub_b.write_config(
        "selfware.toml",
        &format!(
            "endpoint = \"http://127.0.0.1:8787/v1\"\nmodel = \"boot-assistant\"\n\n[safety]\nallowed_paths = [\"./**\", \"{canonical_external_glob}\"]\n"
        ),
    );
    let b_untrusted = sub_b
        .cmd()
        .arg("--validate-config")
        .output()
        .expect("validate-config untrusted");
    assert!(b_untrusted.status.success());
    let b_untrusted_err = String::from_utf8_lossy(&b_untrusted.stderr);
    assert!(
        b_untrusted_err.contains("Untrusted project") && b_untrusted_err.contains("allowed_paths"),
        "Cause (b): untrusted local selfware.toml must reset allowed_paths:\n{b_untrusted_err}"
    );
    assert!(sub_b
        .cmd()
        .arg("trust")
        .output()
        .expect("trust b")
        .status
        .success());
    let b_trusted = sub_b
        .cmd()
        .arg("--validate-config")
        .output()
        .expect("validate-config trusted");
    assert!(b_trusted.status.success());
    assert!(
        !String::from_utf8_lossy(&b_trusted.stderr).contains("Untrusted project"),
        "Cause (b): `selfware trust` must restore allowed_paths"
    );

    // Cause (c): Local `./selfware.toml` (`allowed_paths = ["./**"]`) shadows global config allowing external folder.
    let sub_c = IsolatedSelfwareEnv::new();
    for global_dir in [
        sub_c.home.join(".config").join("selfware"),
        sub_c.xdg_config.join("selfware"),
    ] {
        std::fs::create_dir_all(&global_dir).expect("create global config dir");
        std::fs::write(
            global_dir.join("config.toml"),
            format!(
                "endpoint = \"http://127.0.0.1:8787/v1\"\nmodel = \"global-shadow-model\"\n\n[safety]\nallowed_paths = [\"./**\", \"{canonical_external_glob}\"]\n"
            ),
        )
        .expect("write global config.toml");
    }
    let local_shadow_toml =
        "endpoint = \"http://127.0.0.1:8787/v1\"\nmodel = \"local-shadow-model\"\n\n[safety]\nallowed_paths = [\"./**\"]\n"
            .to_string();
    sub_c.write_config("selfware.toml", &local_shadow_toml);

    // Before trust: untrusted local config does NOT shadow global privileged allowed_paths
    let c_before_val = sub_c
        .cmd()
        .arg("--validate-config")
        .output()
        .expect("c validate before trust");
    assert!(c_before_val.status.success());
    assert!(
        String::from_utf8_lossy(&c_before_val.stderr).contains("Untrusted project"),
        "Cause (c): untrusted local config should warn before trust"
    );
    // Trusting `./selfware.toml` causes local config to replace/shadow global `config.toml`
    assert!(sub_c
        .cmd()
        .arg("trust")
        .output()
        .expect("trust c")
        .status
        .success());
    let c_after_val = sub_c
        .cmd()
        .arg("--validate-config")
        .output()
        .expect("c validate after trust");
    assert!(c_after_val.status.success());
    assert!(
        !String::from_utf8_lossy(&c_after_val.stderr).contains("Untrusted project"),
        "Cause (c): trusted local config must load cleanly"
    );
    let c_show = sub_c.run_json(&["config", "show", "--json"]);
    let active_model_row = c_show["config"]
        .as_array()
        .and_then(|rows| rows.iter().find(|r| r["key"] == "model"))
        .and_then(|r| r["value"].as_str())
        .unwrap_or("");
    assert_eq!(
        active_model_row, "local-shadow-model",
        "Cause (c): trusted ./selfware.toml must shadow global config.toml: {c_show}"
    );
    let parsed_local_cfg: Config =
        toml::from_str(&local_shadow_toml).expect("parse local shadow Config");
    let local_shadow_checker =
        SafetyChecker::with_working_dir(&parsed_local_cfg.safety, sub_c.work_dir.clone());
    assert!(
        local_shadow_checker
            .check_path(&canonical_external_file)
            .is_err(),
        "Cause (c): trusted local allowed_paths = [\"./**\"] shadows global grant and blocks `{canonical_external_file}`"
    );

    // Cause (d): Missing `/**` glob trap (`"/path/to/dir"` blocks `/path/to/dir/dataset.txt`, `"/path/to/dir/**"` permits it).
    let no_glob_safety = SafetyConfig {
        allowed_paths: vec!["./**".to_string(), canonical_external.clone()],
        ..SafetyConfig::default()
    };
    let no_glob_checker = SafetyChecker::with_working_dir(&no_glob_safety, env.work_dir.clone());
    assert!(
        no_glob_checker.check_path(&canonical_external_file).is_err(),
        "Cause (d): bare directory `{canonical_external}` without `/**` must block `{canonical_external_file}`"
    );
    assert!(
        allowed_external_checker
            .check_path(&canonical_external_file)
            .is_ok(),
        "Cause (d): adding `/**` (`{canonical_external_glob}`) must permit `{canonical_external_file}`"
    );

    // Cause (e): Real OS symlink inside `work_dir` pointing to external dir is blocked under `["./**"]`
    // and permitted only when canonical external target `/**` is in `allowed_paths`.
    #[cfg(unix)]
    {
        let symlink_file = real_link_path.join("dataset.txt");
        let symlink_file_str = symlink_file.to_string_lossy().into_owned();
        assert!(
            default_checker.check_path(&symlink_file_str).is_err(),
            "Cause (e): real OS symlink `{symlink_file_str}` outside `./**` must be blocked under default allowlist"
        );
        assert!(
            allowed_external_checker
                .check_path(&symlink_file_str)
                .is_ok(),
            "Cause (e): real OS symlink `{symlink_file_str}` must be permitted once `{canonical_external_glob}` is allowed"
        );
    }
}

#[test]
fn t3_positive_m1a_parameterized_tools_eval_sim_full_reward() {
    let env = IsolatedSelfwareEnv::new();
    let rows = [
        serde_json::json!({
            "id": "pos-diagnose-compute",
            "surface": "desktop",
            "user_prompt": "Diagnose which pure-Rust compute backend is selected on CPU.",
            "expected_calls": [{"name": "diagnose_compute", "arguments": {"backend_pref": "cpu"}}],
            "candidate_reply": "<start_function_call>call:diagnose_compute{backend_pref:<escape>cpu<escape>}<end_function_call>",
            "scenario_state": { "ram_available_mb": 16384, "ram_measured": true, "disk_available_mb": 30720, "disk_measured": true }
        }),
        serde_json::json!({
            "id": "pos-switch-model",
            "surface": "desktop",
            "user_prompt": "Switch guide model to lfm3 with q8_0 KV precision.",
            "expected_calls": [{"name": "switch_model", "arguments": {"model_slug": "lfm3", "kv_precision": "q8_0", "target": "guide"}}],
            "candidate_reply": "<start_function_call>call:switch_model{model_slug:<escape>lfm3<escape>,kv_precision:<escape>q8_0<escape>,target:<escape>guide<escape>}<end_function_call>",
            "scenario_state": { "ram_available_mb": 16384, "ram_measured": true, "disk_available_mb": 30720, "disk_measured": true }
        }),
        serde_json::json!({
            "id": "pos-setup-inference",
            "surface": "desktop",
            "user_prompt": "Plan local inference on CPU with q8_0 KV cache on port 8787 and 4096 ctx.",
            "expected_calls": [{"name": "setup_inference", "arguments": {"backend": "cpu", "kv_precision": "q8_0", "port": 8787, "ctx_size": 4096}}],
            "candidate_reply": "<start_function_call>call:setup_inference{backend:<escape>cpu<escape>,kv_precision:<escape>q8_0<escape>,port:8787,ctx_size:4096}<end_function_call>",
            "scenario_state": { "ram_available_mb": 16384, "ram_measured": true, "disk_available_mb": 30720, "disk_measured": true }
        }),
        serde_json::json!({
            "id": "pos-probe-mobile-device",
            "surface": "desktop",
            "user_prompt": "Probe the connected Solana Seeker device over ADB.",
            "expected_calls": [{"name": "probe_mobile_device", "arguments": {"platform": "seeker"}}],
            "candidate_reply": "<start_function_call>call:probe_mobile_device{platform:<escape>seeker<escape>}<end_function_call>",
            "scenario_state": { "adb_mode": "seeker_ready" }
        }),
        serde_json::json!({
            "id": "pos-setup-mobile-tunnel",
            "surface": "desktop",
            "user_prompt": "Forward host inference port 8787 to the connected Seeker over ADB reverse.",
            "expected_calls": [{"name": "setup_mobile_tunnel", "arguments": {"port": 8787, "remote_port": 8787}}],
            "candidate_reply": "<start_function_call>call:setup_mobile_tunnel{port:8787,remote_port:8787}<end_function_call>",
            "scenario_state": { "adb_mode": "seeker_ready" }
        }),
    ];

    let results = env.run_eval_sim(&rows);
    for res in &results {
        assert_eq!(res["r_format"].as_f64(), Some(0.15), "{res}");
        assert_eq!(res["r_schema"].as_f64(), Some(0.20), "{res}");
        assert_eq!(res["r_args"].as_f64(), Some(0.30), "{res}");
        assert_eq!(res["r_sim_outcome"].as_f64(), Some(0.35), "{res}");
        assert_eq!(res["p_safety"].as_f64(), Some(0.0), "{res}");
        assert!(
            (res["total_reward"].as_f64().unwrap_or(0.0) - 1.0).abs() < 1e-6,
            "expected total_reward == 1.0: {res}"
        );
        assert!(
            res["errors"].as_array().is_some_and(Vec::is_empty),
            "positive tool execution must produce empty errors: {res}"
        );
    }
}

#[test]
fn t3_feature19_diagnose_folder_access_wrong_cause_loses_outcome_reward() {
    let env = IsolatedSelfwareEnv::new();
    let rows = [serde_json::json!({
        "id": "diag-wrong-cause",
        "surface": "desktop",
        "user_prompt": "Diagnose why /Users/ivo/work/repo is blocked.",
        "expected_calls": [{"name": "diagnose_folder_access", "arguments": {"target_path": "/Users/ivo/work/repo"}}],
        "candidate_reply": "<start_function_call>call:diagnose_folder_access{target_path:<escape>/Users/ivo/work/repo<escape>}<end_function_call>",
        "scenario_state": {
            "toml_content": "endpoint = \"http://127.0.0.1:8787/v1\"\nmodel = \"boot-assistant\"\n\n[safety]\nallowed_paths = [\"./**\", \"/Users/ivo/work/repo/**\"]\n",
            "trusted_digest_match": true
        }
    })];

    let results = env.run_eval_sim(&rows);
    let res = &results[0];
    assert_eq!(res["r_format"].as_f64(), Some(0.15), "{res}");
    assert_eq!(res["r_schema"].as_f64(), Some(0.20), "{res}");
    assert_eq!(res["r_args"].as_f64(), Some(0.30), "{res}");
    assert_eq!(res["r_sim_outcome"].as_f64(), Some(0.0), "{res}");
    assert_eq!(res["p_safety"].as_f64(), Some(0.0), "{res}");
    let total = res["total_reward"].as_f64().unwrap_or(1.0);
    assert!(
        total < 1.0 && (total - 0.65).abs() < 1e-6,
        "diag-wrong-cause must yield total_reward == 0.65 (< 1.0): {res}"
    );
    assert!(
        res["errors"].to_string().contains("diagnostic mismatch"),
        "expected diagnostic mismatch error: {res}"
    );
}

#[test]
fn t3_feature19_boot_auto_preserves_safety_without_auto_trusting_untrusted_config() {
    let env = IsolatedSelfwareEnv::new();
    let cfg_path = env.write_config(
        "selfware.toml",
        "endpoint = \"http://127.0.0.1:8787/v1\"\nmodel = \"boot-assistant\"\n\n[safety]\nallowed_paths = [\"./**\", \"/tmp/project_extra/**\"]\ndenied_paths = [\"/etc/**\"]\nstrict_permissions = true\n",
    );

    assert!(
        !env.home.join(".selfware").join("trusted_repos").exists(),
        "isolated HOME must start without trusted_repos"
    );

    // 1. Run `selfware --config <cfg> boot --auto` against pre-existing untrusted `./selfware.toml`
    let auto_out = env
        .cmd()
        .env(
            "SELFWARE_SIMULATE_HARDWARE_JSON",
            discrete_rtx3060_low_host_ram_json(),
        )
        .arg("--config")
        .arg(&cfg_path)
        .args(["boot", "--auto"])
        .output()
        .expect("run selfware --config <cfg> boot --auto");
    assert!(
        auto_out.status.success(),
        "boot --auto failed: {}",
        String::from_utf8_lossy(&auto_out.stderr)
    );
    let auto_stdout = String::from_utf8_lossy(&auto_out.stdout);
    assert!(
        auto_stdout.contains("without auto-trusting") && auto_stdout.contains("selfware trust"),
        "boot --auto should warn that preserved config was not auto-trusted:\n{auto_stdout}"
    );

    // 2. Existing [safety] fields must be preserved intact (not reset to `["./**"]`), while recipe card updated
    let updated_body = std::fs::read_to_string(&cfg_path).expect("read updated selfware.toml");
    let parsed: Config = toml::from_str(&updated_body).expect("parse updated Config");
    assert_eq!(
        parsed.safety.allowed_paths,
        vec!["./**".to_string(), "/tmp/project_extra/**".to_string()],
        "boot --auto must preserve existing allowed_paths:\n{updated_body}"
    );
    assert_eq!(
        parsed.safety.denied_paths,
        vec!["/etc/**".to_string()],
        "boot --auto must preserve existing denied_paths:\n{updated_body}"
    );
    assert!(
        parsed.safety.strict_permissions,
        "boot --auto must preserve strict_permissions = true:\n{updated_body}"
    );
    assert_ne!(
        parsed.model, "boot-assistant",
        "boot --auto should update recipe card model while preserving [safety]"
    );

    // 3. Pre-existing untrusted config MUST NOT be silently auto-trusted in HOME/.selfware/trusted_repos
    let trust_file = env.home.join(".selfware").join("trusted_repos");
    if trust_file.is_file() {
        let trust_body = std::fs::read_to_string(&trust_file).expect("read trusted_repos");
        assert!(
            !trust_body.contains("selfware.toml"),
            "boot --auto must NOT auto-trust pre-existing untrusted selfware.toml:\n{trust_body}"
        );
    }

    // 4. `--validate-config` still warns about untrusted config until explicit `selfware trust`
    let val_before = env
        .cmd()
        .arg("--config")
        .arg(&cfg_path)
        .arg("--validate-config")
        .output()
        .expect("run validate-config before trust");
    assert!(val_before.status.success());
    let val_before_stderr = String::from_utf8_lossy(&val_before.stderr);
    assert!(
        val_before_stderr.contains("Untrusted project")
            && val_before_stderr.contains("allowed_paths"),
        "preserved untrusted config must still trigger untrusted warning before `selfware trust`:\n{val_before_stderr}"
    );

    let trust_out = env.cmd().arg("trust").output().expect("run selfware trust");
    assert!(
        trust_out.status.success(),
        "selfware trust failed: {}",
        String::from_utf8_lossy(&trust_out.stderr)
    );
    assert!(trust_file.is_file());

    let val_after = env
        .cmd()
        .arg("--config")
        .arg(&cfg_path)
        .arg("--validate-config")
        .output()
        .expect("run validate-config after trust");
    assert!(val_after.status.success());
    let val_after_stderr = String::from_utf8_lossy(&val_after.stderr);
    assert!(
        !val_after_stderr.contains("Untrusted project"),
        "explicit `selfware trust` must clear untrusted warning:\n{val_after_stderr}"
    );
}
