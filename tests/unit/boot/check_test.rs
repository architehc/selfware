use super::{check_model_file, plan_round_trip, BootCheck, BootCheckStatus, RoundTripPlan};

#[test]
fn model_check_skips_when_not_downloaded() {
    let dir = tempfile::tempdir().unwrap();
    let check = check_model_file(dir.path());
    assert_eq!(check.status, BootCheckStatus::Skip);
    assert!(check.detail.contains("not downloaded"));
    assert!(check.detail.contains("boot --chat"));
}

#[test]
fn model_check_fails_on_corrupt_file() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join(crate::boot::model::MODEL_FILE_NAME),
        b"garbage",
    )
    .unwrap();
    let check = check_model_file(dir.path());
    assert_eq!(check.status, BootCheckStatus::Fail);
    assert!(check.detail.contains("mismatch"));
}

#[test]
fn resource_readiness_check_reports_ram_disk_and_optimal_tip() {
    let dir = tempfile::tempdir().unwrap();
    let check = super::check_resource_readiness(dir.path(), None);
    assert_eq!(check.name, "host RAM & disk readiness");
    assert!(check.detail.contains("boot-assistant"));
    assert!(check.detail.contains("optimal for host:"));
}

#[test]
fn round_trip_skips_without_model_or_server() {
    let model = BootCheck::skip("boot model file", "not downloaded");
    let server = BootCheck::pass("llama-server", "/usr/bin/llama-server");
    assert!(matches!(
        plan_round_trip(&model, &server),
        RoundTripPlan::Skip(_)
    ));

    let model_ok = BootCheck::pass("boot model file", "ok");
    let server_missing = BootCheck::fail("llama-server", "not found");
    assert!(matches!(
        plan_round_trip(&model_ok, &server_missing),
        RoundTripPlan::Skip(_)
    ));
}

#[test]
fn round_trip_runs_only_when_both_pass() {
    let model = BootCheck::pass("boot model file", "ok");
    let server = BootCheck::pass("llama-server", "/usr/bin/llama-server");
    match plan_round_trip(&model, &server) {
        RoundTripPlan::Run { server, .. } => {
            assert_eq!(server, std::path::PathBuf::from("/usr/bin/llama-server"))
        }
        RoundTripPlan::Skip(_) => panic!("expected Run"),
    }
}

#[test]
fn render_formats_status_lines() {
    let c = BootCheck::pass("llama-server", "/usr/bin/llama-server");
    assert_eq!(c.render(), "[PASS] llama-server — /usr/bin/llama-server");
    let c = BootCheck::skip("boot model file", "not downloaded");
    assert_eq!(c.render(), "[SKIP] boot model file — not downloaded");
}

#[test]
fn retarget_default_config_clears_deepseek_profile_limits() {
    let mut cfg = crate::config::Config::default();
    assert_eq!(cfg.model, "deepseek-v4.1-flash");
    assert_eq!(cfg.max_tokens, 65_536);

    super::retarget_default_config_to_boot_assistant(&mut cfg);
    assert_eq!(cfg.model, crate::boot::model::SHIPPED_BOOT_MODEL_ID);
    assert_eq!(
        cfg.context_length,
        crate::boot::model::FUNCTIONGEMMA_CTX_32K
    );
    assert_eq!(cfg.max_tokens, 4_096);
    assert!((cfg.temperature - 0.1).abs() < f32::EPSILON);
    assert!(cfg.agent.native_function_calling);
    assert!(cfg.validate().is_ok());

    // Explicit user context_length must survive FunctionGemma retargeting.
    let mut explicit_cfg = crate::config::Config {
        context_length: 131_072,
        ..Default::default()
    };
    explicit_cfg.sources.set(
        "context_length",
        crate::config::ConfigSource::ConfigFile(std::path::PathBuf::from("selfware.toml")),
    );
    super::retarget_default_config_to_boot_assistant(&mut explicit_cfg);
    assert_eq!(explicit_cfg.context_length, 131_072);
}

#[tokio::test]
async fn canned_round_trip_passes_only_on_exact_boot_ok_and_fails_on_other_reply() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    // 1. Direct unit checks on `evaluate_round_trip_reply`
    assert_eq!(
        super::evaluate_round_trip_reply(Ok("boot-ok".to_string())).status,
        BootCheckStatus::Pass
    );
    assert_eq!(
        super::evaluate_round_trip_reply(Ok("  boot-ok\n".to_string())).status,
        BootCheckStatus::Pass
    );
    assert_eq!(
        super::evaluate_round_trip_reply(Ok(
            "<start_function_call>call:report_boot_status{\"token\":\"boot-ok\"}<end_function_call>"
                .to_string()
        ))
        .status,
        BootCheckStatus::Pass
    );
    assert_eq!(
        super::evaluate_round_trip_reply(Ok(
            "<start_function_call>call:report_boot_status{token:<escape>boot-ok<escape>}<end_function_call>"
                .to_string()
        ))
        .status,
        BootCheckStatus::Pass
    );
    assert_eq!(
        super::evaluate_round_trip_reply(Ok(
            "<start_function_call>call:report_boot_status{token:<escape>wrong<escape>}<end_function_call>"
                .to_string()
        ))
        .status,
        BootCheckStatus::Fail
    );
    assert_eq!(
        super::evaluate_round_trip_reply(Ok(
            "<start_function_call>call:other_tool{\"token\":\"boot-ok\"}<end_function_call>"
                .to_string()
        ))
        .status,
        BootCheckStatus::Fail
    );
    let wrong = super::evaluate_round_trip_reply(Ok("something-else".to_string()));
    assert_eq!(wrong.status, BootCheckStatus::Fail);
    assert!(wrong.detail.contains("expected exact reply `boot-ok`"));

    let extra = super::evaluate_round_trip_reply(Ok("boot-ok extra text".to_string()));
    assert_eq!(extra.status, BootCheckStatus::Fail);

    let empty = super::evaluate_round_trip_reply(Ok("   \n".to_string()));
    assert_eq!(empty.status, BootCheckStatus::Fail);

    // 2. End-to-end HTTP round-trip check against mock OpenAI `/v1/chat/completions`
    async fn spawn_one_reply_server(reply_content: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut req_buf = [0u8; 2048];
                let _ = stream.read(&mut req_buf).await;
                let body = serde_json::json!({
                    "choices": [{
                        "message": { "role": "assistant", "content": reply_content }
                    }]
                })
                .to_string();
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });
        format!("http://{addr}/v1")
    }

    let ok_url = spawn_one_reply_server("  boot-ok\n").await;
    let ok_check = super::check_round_trip_against_url(&ok_url).await;
    assert_eq!(ok_check.status, BootCheckStatus::Pass);

    let bad_url = spawn_one_reply_server("something-else").await;
    let bad_check = super::check_round_trip_against_url(&bad_url).await;
    assert_eq!(bad_check.status, BootCheckStatus::Fail);
    assert!(bad_check.detail.contains("something-else"));
}
