use super::{
    emit_config, interview, interview_with_readiness, verify_loop, DetectedModel, DoctorOutcome,
    ScriptedIo, WizardPlan,
};
use crate::boot::cards::find_card;

#[tokio::test]
async fn real_model_probe_runs_outside_async_runtime() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = [0; 2048];
        let size = stream.read(&mut request).await.unwrap();
        assert!(String::from_utf8_lossy(&request[..size]).starts_with("GET /v1/models "));
        let body = r#"{"data":[{"id":"served-fixture","max_model_len":65536}]}"#;
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(), body
        );
        stream.write_all(response.as_bytes()).await.unwrap();
    });
    let (_, plan) = super::interview_off_runtime(ScriptedIo::new(["2", "2"]), move |_| {
        super::detect_model_at(&endpoint)
    })
    .await
    .unwrap();
    let plan = plan.unwrap();
    assert_eq!(plan.model_override.as_deref(), Some("served-fixture"));
    assert_eq!(plan.context_override, Some(65536));
    server.await.unwrap();
}

fn no_detect() -> impl Fn(&crate::boot::cards::RecipeCard) -> Option<DetectedModel> {
    |_| None
}

fn detected(id: &str) -> impl Fn(&crate::boot::cards::RecipeCard) -> Option<DetectedModel> + '_ {
    move |_| {
        Some(DetectedModel {
            id: id.to_string(),
            context_length: Some(65_536),
        })
    }
}

fn plan_in(dir: &tempfile::TempDir, card_name: &str) -> WizardPlan {
    WizardPlan {
        card: find_card(card_name).unwrap(),
        model_override: None,
        context_override: None,
        api_key: None,
        config_path: dir.path().join("nested").join("config.toml"),
    }
}

// ── Branch logic ────────────────────────────────────────────────────────────

#[test]
fn openrouter_branch_defaults_to_free_card() {
    let mut io = ScriptedIo::new(["1", "1", ""]);
    let plan = interview(&mut io, &no_detect()).unwrap().unwrap();
    assert_eq!(plan.card.name, "openrouter-free");
    assert!(plan.api_key.is_none());
    assert!(plan.model_override.is_none());
}

#[test]
fn openrouter_branch_selects_inkling_and_captures_key() {
    let mut io = ScriptedIo::new(["1", "2", "sk-test-key"]);
    let plan = interview(&mut io, &no_detect()).unwrap().unwrap();
    assert_eq!(plan.card.name, "openrouter-inkling");
    assert_eq!(plan.api_key.as_deref(), Some("sk-test-key"));
}

#[test]
fn local_ollama_branch_uses_card_default_model_on_blank() {
    let mut io = ScriptedIo::new(["2", "1", ""]);
    let plan = interview(&mut io, &no_detect()).unwrap().unwrap();
    assert_eq!(plan.card.name, "ollama");
    assert!(plan.model_override.is_none());
}

#[test]
fn local_ollama_branch_accepts_custom_tag() {
    let mut io = ScriptedIo::new(["2", "1", "qwen3:8b"]);
    let plan = interview(&mut io, &no_detect()).unwrap().unwrap();
    assert_eq!(plan.model_override.as_deref(), Some("qwen3:8b"));
}

#[test]
fn local_vllm_branch_uses_detected_model_and_context() {
    let mut io = ScriptedIo::new(["2", "2"]);
    let plan = interview(&mut io, &detected("served-qwen3"))
        .unwrap()
        .unwrap();
    assert_eq!(plan.card.name, "vllm");
    assert_eq!(plan.model_override.as_deref(), Some("served-qwen3"));
    assert_eq!(plan.context_override, Some(65_536));
    assert!(io.said.iter().any(|l| l.contains("served-qwen3")));
}

#[test]
fn local_vllm_branch_asks_when_detection_fails() {
    let mut io = ScriptedIo::new(["2", "2", "my-model"]);
    let plan = interview(&mut io, &no_detect()).unwrap().unwrap();
    assert_eq!(plan.model_override.as_deref(), Some("my-model"));
    assert!(plan.context_override.is_none());
}

#[test]
fn local_vllm_branch_bails_when_model_never_given() {
    let mut io = ScriptedIo::new(["2", "2", "", "", ""]);
    assert!(interview(&mut io, &no_detect()).is_err());
}

#[test]
fn local_lmstudio_branch_detects() {
    let mut io = ScriptedIo::new(["2", "3"]);
    let plan = interview(&mut io, &detected("lmstudio-loaded"))
        .unwrap()
        .unwrap();
    assert_eq!(plan.card.name, "lmstudio");
    assert_eq!(plan.model_override.as_deref(), Some("lmstudio-loaded"));
}

#[test]
fn local_bundled_and_selfware_design_branches_select_expected_cards() {
    let mut io = ScriptedIo::new(["2", "4"]);
    let plan = interview(&mut io, &no_detect()).unwrap().unwrap();
    assert_eq!(plan.card.name, "local-bundled");
    assert_eq!(plan.card.endpoint, "http://127.0.0.1:8787/v1");

    let mut io_cloud = ScriptedIo::new(["4"]);
    let plan_cloud = interview(&mut io_cloud, &no_detect()).unwrap().unwrap();
    assert_eq!(plan_cloud.card.name, "selfware-design");
    assert_eq!(plan_cloud.card.endpoint, "https://llm.selfware.design/v1");

    let mut io_lfm3_1gb = ScriptedIo::new(["2", "5"]);
    let plan_1gb = interview(&mut io_lfm3_1gb, &no_detect()).unwrap().unwrap();
    assert_eq!(plan_1gb.card.name, "local-lfm3-1gb");
    assert_eq!(plan_1gb.card.model, "lfm3-1.7b-gsq-1gb");
    assert_eq!(plan_1gb.context_override, None);

    let mut io_lfm3_128k_override = ScriptedIo::new(["2", "5", "2"]);
    let plan_128k_override = interview(&mut io_lfm3_128k_override, &no_detect())
        .unwrap()
        .unwrap();
    assert_eq!(plan_128k_override.card.name, "local-lfm3-1gb");
    assert_eq!(plan_128k_override.context_override, Some(131_072));

    let mut io_lfm3_256k_override = ScriptedIo::new(["2", "5", "3"]);
    let plan_256k_override = interview(&mut io_lfm3_256k_override, &no_detect())
        .unwrap()
        .unwrap();
    assert_eq!(plan_256k_override.card.name, "local-lfm3-1gb");
    assert_eq!(plan_256k_override.context_override, Some(262_144));

    let mut io_lfm3_slq = ScriptedIo::new(["2", "6"]);
    let plan_slq = interview(&mut io_lfm3_slq, &no_detect()).unwrap().unwrap();
    assert_eq!(plan_slq.card.name, "local-lfm3-slq");
    assert_eq!(plan_slq.card.model, "lfm3-1.7b-gsq-slq");

    for (choice, card_name, expected_ctx) in [
        ("7", "local-lfm3-64k", 65_536),
        ("8", "local-lfm3-128k", 131_072),
        ("9", "local-lfm3-256k", 262_144),
    ] {
        let mut io_ctx = ScriptedIo::new(["2", choice]);
        let plan_ctx = interview(&mut io_ctx, &no_detect()).unwrap().unwrap();
        assert_eq!(plan_ctx.card.name, card_name);
        assert_eq!(plan_ctx.card.context_length, expected_ctx);
    }
}

#[test]
fn nothing_branch_decline_aborts_cleanly() {
    let mut io = ScriptedIo::new(["3", "n"]);
    assert!(interview(&mut io, &no_detect()).unwrap().is_none());
    assert!(io.said.iter().any(|l| l.contains("Re-run `selfware boot`")));
}

#[test]
fn nothing_branch_accept_recommends_openrouter_free() {
    let mut io = ScriptedIo::new(["3", "y", "sk-free"]);
    let plan = interview(&mut io, &no_detect()).unwrap().unwrap();
    assert_eq!(plan.card.name, "openrouter-free");
    assert_eq!(plan.api_key.as_deref(), Some("sk-free"));
    // The recommendation was explained, not silently picked.
    assert!(io.said.iter().any(|l| l.contains("openrouter.ai")));
}

#[test]
fn nothing_branch_withholds_local_bundled_and_labels_unmeasured_when_readiness_fails() {
    let unready = crate::boot::model::evaluate_model_resource_readiness_with_measurement(
        crate::boot::model::shipped_boot_model_spec(),
        32_768,
        false,
        0,
        false,
        0,
        false,
    );
    assert!(!unready.is_ready());

    let mut io = ScriptedIo::new(["3", "l"]);
    let res = interview_with_readiness(&mut io, &no_detect(), Some(unready)).unwrap();
    assert!(
        res.is_none(),
        "`[l]` must not select `local-bundled` when readiness failed: {:?}",
        res.as_ref().map(|p| p.card.name)
    );
    let joined = io.said.join("\n");
    assert!(joined.contains("unmeasured"), "{joined}");
    assert!(
        !joined.contains("recommended zero-key local card"),
        "{joined}"
    );
    assert!(!joined.contains("[l] Zero-key local"), "{joined}");
}

// ── Emit ────────────────────────────────────────────────────────────────────

#[test]
fn emitted_toml_parses_and_matches_the_card() {
    let dir = tempfile::tempdir().unwrap();
    let plan = plan_in(&dir, "openrouter-free");
    let path = emit_config(&plan).unwrap();
    // Parent dirs were created.
    assert!(path.parent().unwrap().is_dir());
    let body = std::fs::read_to_string(&path).unwrap();
    crate::config::Config::validate_generated_toml(&body).unwrap();
    let cfg: crate::config::Config = toml::from_str(&body).unwrap();
    assert_eq!(cfg.endpoint, plan.card.endpoint);
    assert_eq!(cfg.model, plan.card.model);
    assert_eq!(cfg.max_tokens, plan.card.max_tokens);
    assert_eq!(cfg.context_length, plan.card.context_length);
    assert!(body.contains("Recipe card: openrouter-free"));
    assert!(body.contains(plan.card.hint));
}

#[test]
fn emit_applies_overrides() {
    let dir = tempfile::tempdir().unwrap();
    let mut plan = plan_in(&dir, "ollama");
    plan.model_override = Some("qwen3:8b".to_string());
    plan.context_override = Some(131_072);
    let path = emit_config(&plan).unwrap();
    let cfg: crate::config::Config =
        toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(cfg.model, "qwen3:8b");
    assert_eq!(cfg.context_length, 131_072);
}

// ── Verify loop ─────────────────────────────────────────────────────────────

fn fail_outcome(detail: &str) -> DoctorOutcome {
    DoctorOutcome {
        ok: false,
        failing_checks: vec![format!("endpoint reachable: {}", detail)],
    }
}

fn pass_outcome() -> DoctorOutcome {
    DoctorOutcome {
        ok: true,
        failing_checks: Vec::new(),
    }
}

#[tokio::test]
async fn verify_loop_retries_then_passes() {
    let dir = tempfile::tempdir().unwrap();
    let mut plan = plan_in(&dir, "openrouter-free");
    emit_config(&plan).unwrap();
    let mut io = ScriptedIo::new(["r", "r"]);
    let calls = std::sync::atomic::AtomicUsize::new(0);
    let doctor = |_p: std::path::PathBuf| {
        let n = calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        async move {
            if n < 2 {
                Ok(fail_outcome("connection refused"))
            } else {
                Ok(pass_outcome())
            }
        }
    };
    let ok = verify_loop(&mut io, &mut plan, &doctor).await.unwrap();
    assert!(ok);
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 3);
    // The card's troubleshooting hint was shown on failure.
    assert!(io.said.iter().any(|l| l.contains("429")));
    assert!(io
        .said
        .iter()
        .any(|l| l.contains("FAIL endpoint reachable")));
}

#[tokio::test]
async fn verify_loop_quit_stops_without_more_doctor_calls() {
    let dir = tempfile::tempdir().unwrap();
    let mut plan = plan_in(&dir, "ollama");
    emit_config(&plan).unwrap();
    let mut io = ScriptedIo::new(["q"]);
    let calls = std::sync::atomic::AtomicUsize::new(0);
    let doctor = |_p: std::path::PathBuf| {
        calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        async { Ok(fail_outcome("connection refused")) }
    };
    let ok = verify_loop(&mut io, &mut plan, &doctor).await.unwrap();
    assert!(!ok);
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[tokio::test]
async fn verify_loop_edit_updates_plan_and_rewrites_config() {
    let dir = tempfile::tempdir().unwrap();
    let mut plan = plan_in(&dir, "ollama");
    emit_config(&plan).unwrap();
    let mut io = ScriptedIo::new(["e", "qwen3:8b", "65536"]);
    let calls = std::sync::atomic::AtomicUsize::new(0);
    let doctor = |_p: std::path::PathBuf| {
        let n = calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        async move {
            if n == 0 {
                Ok(fail_outcome("model not listed"))
            } else {
                Ok(pass_outcome())
            }
        }
    };
    let ok = verify_loop(&mut io, &mut plan, &doctor).await.unwrap();
    assert!(ok);
    assert_eq!(plan.model_override.as_deref(), Some("qwen3:8b"));
    assert_eq!(plan.context_override, Some(65_536));
    // The rewritten config on disk carries the edit.
    let cfg: crate::config::Config =
        toml::from_str(&std::fs::read_to_string(&plan.config_path).unwrap()).unwrap();
    assert_eq!(cfg.model, "qwen3:8b");
    assert_eq!(cfg.context_length, 65_536);
}

#[tokio::test]
async fn verify_loop_gives_up_after_max_attempts() {
    let dir = tempfile::tempdir().unwrap();
    let mut plan = plan_in(&dir, "lmstudio");
    plan.model_override = Some("m".to_string());
    emit_config(&plan).unwrap();
    let mut io = ScriptedIo::new(["r", "r"]); // 3rd attempt never asks
    let calls = std::sync::atomic::AtomicUsize::new(0);
    let doctor = |_p: std::path::PathBuf| {
        calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        async { Ok(fail_outcome("server down")) }
    };
    let ok = verify_loop(&mut io, &mut plan, &doctor).await.unwrap();
    assert!(!ok);
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 3);
    assert!(io.said.iter().any(|l| l.contains("Out of retries")));
}

#[cfg(unix)]
#[test]
fn emit_config_refuses_symlink_destination() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("real.toml");
    std::fs::write(&real, "original").unwrap();
    let plan = plan_in(&dir, "openrouter-free");
    std::fs::create_dir_all(plan.config_path.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&real, &plan.config_path).unwrap();

    let err = emit_config(&plan).expect_err("emit_config must refuse symlink destination");
    assert!(err.to_string().contains("symlink"), "unexpected: {err}");
    assert_eq!(std::fs::read_to_string(&real).unwrap(), "original");
}

#[tokio::test]
async fn onboarding_advisory_decouples_slow_prepare_from_bounded_boot_timeout() {
    use std::time::Duration;

    // 1. Slow prepare (120ms > 50ms boot_timeout) + fast boot (5ms) succeeds!
    let ok_res = super::run_bounded_onboarding_advisory_with(
        Duration::from_millis(50),
        false,
        || async {
            tokio::time::sleep(Duration::from_millis(120)).await;
            Ok(())
        },
        || async {
            tokio::time::sleep(Duration::from_millis(5)).await;
            Ok("http://127.0.0.1:8787/v1".to_string())
        },
    )
    .await;
    assert_eq!(ok_res.unwrap(), "http://127.0.0.1:8787/v1");

    // 2. Fast prepare + stalled boot (120ms > 50ms boot_timeout) fails with "timeout" cleanly.
    let timeout_res = super::run_bounded_onboarding_advisory_with(
        Duration::from_millis(50),
        false,
        || async { Ok(()) },
        || async {
            tokio::time::sleep(Duration::from_millis(120)).await;
            Ok("http://127.0.0.1:8787/v1".to_string())
        },
    )
    .await;
    assert!(matches!(timeout_res, Err(("timeout", _))));
}

#[test]
fn emit_config_preserves_existing_safety_without_auto_trusting_untrusted_config() {
    let dir = tempfile::tempdir().unwrap();
    let mut plan = plan_in(&dir, "openrouter-free");
    plan.model_override = Some("custom/updated-model".to_string());
    std::fs::create_dir_all(plan.config_path.parent().unwrap()).unwrap();
    let custom_allow = "/Users/ivo/preserved_project/**";
    std::fs::write(
        &plan.config_path,
        format!(
            "endpoint = \"http://127.0.0.1:8787/v1\"\nmodel = \"boot-assistant\"\n\n[safety]\nallowed_paths = [\"./**\", \"{custom_allow}\"]\nstrict_permissions = true\n"
        ),
    )
    .unwrap();

    // Ensure the temp file was not previously trusted
    assert!(!crate::config::trust::is_config_trusted(&plan.config_path));

    let written = emit_config(&plan).unwrap();
    let body = std::fs::read_to_string(&written).unwrap();
    crate::config::Config::validate_generated_toml(&body).unwrap();
    let cfg: crate::config::Config = toml::from_str(&body).unwrap();

    // Card fields updated, while [safety] allowed_paths & strict_permissions preserved intact
    assert_eq!(cfg.model, "custom/updated-model");
    assert_eq!(cfg.endpoint, plan.card.endpoint);
    assert!(
        cfg.safety.allowed_paths.contains(&custom_allow.to_string()),
        "existing allowed_paths must be preserved: {:?}",
        cfg.safety.allowed_paths
    );
    assert!(
        cfg.safety.strict_permissions,
        "strict_permissions = true must be preserved"
    );

    // Pre-existing untrusted config MUST NOT be auto-trusted by emit_config
    assert!(
        !crate::config::trust::is_config_trusted(&written),
        "emit_config must not auto-trust pre-existing untrusted config"
    );
}

#[test]
fn interview_rejects_invalid_menu_choices_and_cancel_tokens_on_api_key_prompt() {
    // 1. Invalid main-menu choices (`99`, `abc`) re-prompt instead of silently falling
    //    into `[3] Nothing yet`, then `q` cancels cleanly.
    let mut io_invalid = ScriptedIo::new(["99", "abc", "q"]);
    assert!(interview(&mut io_invalid, &no_detect()).unwrap().is_none());
    let joined = io_invalid.said.join("\n");
    assert!(joined.contains("Invalid selection `99`"), "{joined}");
    assert!(joined.contains("Invalid selection `abc`"), "{joined}");

    // 2. Typing `q` / `cancel` at the OpenRouter API key prompt cancels cleanly
    //    instead of saving `"q"` as an API key.
    let mut io_cancel_key = ScriptedIo::new(["1", "1", "q"]);
    assert!(interview(&mut io_cancel_key, &no_detect())
        .unwrap()
        .is_none());

    // 3. Invalid local-server submenu choice `99` re-prompts instead of silently selecting Ollama.
    let mut io_local_invalid = ScriptedIo::new(["2", "99", "4"]);
    let plan = interview(&mut io_local_invalid, &no_detect())
        .unwrap()
        .unwrap();
    assert_eq!(plan.card.name, "local-bundled");
    assert!(io_local_invalid
        .said
        .iter()
        .any(|l| l.contains("Invalid selection `99`")));
}

#[tokio::test]
async fn verify_loop_reprompts_on_non_numeric_context_length_and_avoids_stays_on_disk_lie() {
    let dir = tempfile::tempdir().unwrap();
    let mut plan = plan_in(&dir, "ollama");
    emit_config(&plan).unwrap();

    // Non-numeric context `abc` re-prompts instead of aborting, then accepts `65536`.
    let mut io = ScriptedIo::new(["e", "qwen3:8b", "abc", "65536", "q"]);
    let calls = std::sync::atomic::AtomicUsize::new(0);
    let doctor = |_p: std::path::PathBuf| {
        calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        async { Ok(fail_outcome("connection refused")) }
    };
    let ok = verify_loop(&mut io, &mut plan, &doctor).await.unwrap();
    assert!(!ok);
    assert_eq!(plan.context_override, Some(65_536));
    let joined = io.said.join("\n");
    assert!(
        joined.contains("Context length must be a positive integer"),
        "{joined}"
    );
    assert!(
        !joined.contains("The config stays on disk"),
        "verify_loop must not claim unverified config stays on disk when rollback runs: {joined}"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn emit_config_allows_macos_tmp_root_firmlink_parent_file() {
    let unique = format!("/tmp/selfware_ux_firmlink_{}.toml", uuid::Uuid::new_v4());
    let target = std::path::PathBuf::from(&unique);
    let plan = WizardPlan {
        card: find_card("local-bundled").unwrap(),
        model_override: None,
        context_override: None,
        api_key: None,
        config_path: target.clone(),
    };
    let res = emit_config(&plan);
    let _ = std::fs::remove_file(&target);
    let written = res.expect("writing `/tmp/<file>.toml` on macOS must succeed");
    assert_eq!(written, target);
}

#[test]
fn openrouter_branch_option_3_supports_custom_paid_slug_with_safe_131k_context() {
    let mut io = ScriptedIo::new(["1", "3", "deepseek/deepseek-chat", "sk-paid-key"]);
    let plan = interview(&mut io, &no_detect()).unwrap().unwrap();
    assert_eq!(plan.card.name, "openrouter-free");
    assert_eq!(
        plan.model_override.as_deref(),
        Some("deepseek/deepseek-chat")
    );
    assert_eq!(plan.context_override, Some(131_072));
    assert_eq!(plan.api_key.as_deref(), Some("sk-paid-key"));
}
