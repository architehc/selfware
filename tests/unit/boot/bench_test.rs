use super::*;

#[test]
fn axis1_12_hardware_profiles_all_pass_and_validate_toml() {
    let results = run_axis1_hardware_matrix();
    assert_eq!(
        results.len(),
        12,
        "Axis 1 must cover all 12 hardware profiles"
    );

    for row in &results {
        assert!(
            row.toml_valid,
            "profile `{}` failed TOML validation: {}",
            row.profile_name, row.detail
        );
        assert!(
            row.passed,
            "profile `{}` failed: expected card=`{}` kv=`{}` (got card=`{}` kv=`{}` backend=`{}`): {}",
            row.profile_name,
            row.expected_card,
            row.expected_kv,
            row.actual_card,
            row.actual_kv,
            row.selected_backend,
            row.detail
        );
    }

    // Spot-check key edge cases: OOM prevention & disk-safe fallback
    let vps = results
        .iter()
        .find(|r| r.profile_name == "1gb-docker-cgroup-vps")
        .expect("1gb-docker-cgroup-vps profile present");
    assert_eq!(vps.actual_card, "openrouter-free");

    let tight_disk = results
        .iter()
        .find(|r| r.profile_name == "tight-disk-512mb-mac")
        .expect("tight-disk-512mb-mac profile present");
    assert_eq!(tight_disk.actual_card, "local-bundled");

    let rtx4060 = results
        .iter()
        .find(|r| r.profile_name == "8gb-rtx4060-windows")
        .expect("8gb-rtx4060-windows profile present");
    assert_eq!(rtx4060.actual_card, "local-bonsai-27b");
    assert_eq!(rtx4060.actual_kv, "rotated_q4_0");
}

#[tokio::test]
async fn axis2_16_env_chaos_scenarios_all_detect_redact_and_remediate() {
    let results = run_axis2_env_chaos().await;
    assert_eq!(
        results.len(),
        16,
        "Axis 2 must cover all 16 environment chaos scenarios"
    );

    for row in &results {
        assert!(
            row.detected,
            "scenario `{}` failed to detect `{}`: {}",
            row.scenario, row.expected_detection, row.detail
        );
        assert!(
            row.secret_redacted,
            "scenario `{}` leaked a secret in rendered/serialized output: {}",
            row.scenario, row.detail
        );
        assert!(
            row.has_remediation,
            "scenario `{}` missing actionable remediation: {}",
            row.scenario, row.detail
        );
        assert!(
            row.passed,
            "scenario `{}` did not pass: {}",
            row.scenario, row.detail
        );
    }

    // Verify the credential-redaction scenario explicitly never exposes secret material
    let creds = results
        .iter()
        .find(|r| r.scenario == "proxy_credentials_redacted")
        .expect("proxy_credentials_redacted scenario present");
    assert!(!creds.detail.contains("S3cr3tPr0xyP@ss99"));
    assert!(!creds.detail.contains("S3cr3tPr0xyP"));
}

#[tokio::test]
async fn bootstrap_benchmark_skips_live_axes_honestly_when_gguf_missing() {
    let empty_boot = tempfile::tempdir().expect("tempdir for empty boot cache");
    let config = BootstrapBenchConfig {
        include_live_functiongemma: true,
        include_perf_matrix: true,
        boot_dir: empty_boot.path().to_path_buf(),
    };

    let report = run_bootstrap_benchmark(config).await;

    assert_eq!(report.axis1_hardware_status, AxisStatus::Pass);
    assert_eq!(report.axis1_passed, 12);
    assert_eq!(report.axis1_total, 12);

    assert_eq!(report.axis2_chaos_status, AxisStatus::Pass);
    assert_eq!(report.axis2_passed, 16);
    assert_eq!(report.axis2_total, 16);

    assert_eq!(report.axis3_functiongemma_status, AxisStatus::Skipped);
    assert!(
        report.axis3_note.contains("not cached"),
        "Axis 3 skip note should explicitly explain missing GGUF: {}",
        report.axis3_note
    );
    assert!(report.functiongemma_prompts.is_empty());
    assert!(report.scout_cases.is_empty());

    assert_eq!(report.axis4_perf_status, AxisStatus::Skipped);
    assert!(
        report.axis4_note.contains("not cached"),
        "Axis 4 skip note should explicitly explain missing GGUF: {}",
        report.axis4_note
    );
    assert!(report.perf_matrix.is_empty());
    assert!(report.metal_q4_kv_savings_ratio.is_none());
    assert!(report.cpu_q4_kv_savings_ratio.is_none());

    assert!(report.all_run_axes_passed);
    assert!(!report.recommendations.is_empty());

    // Round-trip JSON serialization and human-readable report rendering
    let json = serde_json::to_string_pretty(&report).expect("serialize BootstrapBenchReport");
    let roundtrip: BootstrapBenchReport =
        serde_json::from_str(&json).expect("deserialize BootstrapBenchReport");
    assert_eq!(roundtrip.axis1_passed, 12);
    assert_eq!(roundtrip.axis2_passed, 16);
    assert_eq!(roundtrip.axis3_functiongemma_status, AxisStatus::Skipped);
    assert_eq!(roundtrip.axis4_perf_status, AxisStatus::Skipped);

    let rendered = render_bootstrap_bench_report(&report);
    assert!(rendered.contains("[Axis 1: PASS]"));
    assert!(rendered.contains("[Axis 2: PASS]"));
    assert!(rendered.contains("[Axis 3: SKIPPED]"));
    assert!(rendered.contains("[Axis 4: SKIPPED]"));
    assert!(rendered.contains("Evidence-Backed Recommendations:"));
}
