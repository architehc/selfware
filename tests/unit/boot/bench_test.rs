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
            row.simulated,
            "Axis 1 profile `{}` must be explicitly labeled simulated",
            row.profile_name
        );
        assert!(
            row.detail.contains("simulated selector matrix"),
            "Axis 1 profile `{}` detail must label simulated selector matrix: {}",
            row.profile_name,
            row.detail
        );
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
        model_path: None,
        kv_precision: None,
    };

    let report = run_bootstrap_benchmark(config).await;

    assert_eq!(report.axis1_hardware_status, AxisStatus::Pass);
    assert!(report.axis1_simulated);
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

    assert!(
        !report.all_run_axes_passed,
        "simulated Axis 1 + Skipped live Axes 3/4 must NOT report all_run_axes_passed = true"
    );
    assert!(!report.recommendations.is_empty());

    // Round-trip JSON serialization and human-readable report rendering
    let json = serde_json::to_string_pretty(&report).expect("serialize BootstrapBenchReport");
    let roundtrip: BootstrapBenchReport =
        serde_json::from_str(&json).expect("deserialize BootstrapBenchReport");
    assert!(roundtrip.axis1_simulated);
    assert_eq!(roundtrip.axis1_passed, 12);
    assert_eq!(roundtrip.axis2_passed, 16);
    assert_eq!(roundtrip.axis3_functiongemma_status, AxisStatus::Skipped);
    assert_eq!(roundtrip.axis4_perf_status, AxisStatus::Skipped);
    assert!(!roundtrip.all_run_axes_passed);

    let rendered = render_bootstrap_bench_report(&report);
    assert!(rendered.contains("[Axis 1: PASS] Simulated Hardware Selector Matrix (simulated=true"));
    assert!(rendered.contains("[Axis 2: PASS]"));
    assert!(rendered.contains("[Axis 3: SKIPPED]"));
    assert!(rendered.contains("[Axis 4: SKIPPED]"));
    assert!(rendered.contains("Evidence-Backed Recommendations:"));

    // Skipped live axes or simulated-only rows MUST be refused by `ensure_bootstrap_bench_passed`.
    let skip_err = ensure_bootstrap_bench_passed(&report)
        .expect_err("Skipped Axis 3/4 with simulated Axis 1 must fail CLI gate");
    assert!(skip_err.to_string().contains("boot --bench"), "{skip_err}");

    for (axis3, axis4) in [
        (AxisStatus::Skipped, AxisStatus::Pass),
        (AxisStatus::Pass, AxisStatus::Skipped),
        (AxisStatus::Fail, AxisStatus::Skipped),
        (AxisStatus::Partial, AxisStatus::Pass),
        (AxisStatus::Pass, AxisStatus::Fail),
        (AxisStatus::Pass, AxisStatus::Partial),
    ] {
        let mut degraded = report.clone();
        degraded.axis3_functiongemma_status = axis3;
        degraded.axis4_perf_status = axis4;
        degraded.required_tool_routing_passed = 8;
        degraded.required_tool_routing_total = 8;
        degraded.scout_passed = 3;
        degraded.scout_total = 3;
        degraded.all_run_axes_passed = axis3 == AxisStatus::Pass && axis4 == AxisStatus::Pass;
        let err = ensure_bootstrap_bench_passed(&degraded)
            .expect_err("Axis 3 or Axis 4 Skipped/Fail/Partial must exit non-zero");
        assert!(err.to_string().contains("boot --bench"), "{err}");
    }

    // Simulated Axis 1 + synthetic (unmeasured) Axis 4 perf row MUST be rejected
    // unless live Axis 4 `engine.generate` measurement actually ran (`measured_live == true`).
    let mut synthetic_perf = report.clone();
    synthetic_perf.axis3_functiongemma_status = AxisStatus::Pass;
    synthetic_perf.axis4_perf_status = AxisStatus::Pass;
    synthetic_perf.required_tool_routing_passed = 8;
    synthetic_perf.required_tool_routing_total = 8;
    synthetic_perf.scout_passed = 3;
    synthetic_perf.scout_total = 3;
    synthetic_perf.perf_matrix.push(FunctionGemmaPerfRow {
        label: "CPU SIMD RotatedQ4_0".to_string(),
        device: "cpu-simd".to_string(),
        kv_precision: "rotated_q4_0".to_string(),
        load_ms: 12,
        prompt_tokens: 32,
        prompt_tps: 180.0,
        decode_tokens: 32,
        decode_tps: 65.0,
        kv_allocated_bytes: 1_048_576,
        kv_compression_ratio: 7.11,
        single_cb_metal: false,
        measured_live: false,
        output_preview: "Paged KV reduces memory.".to_string(),
    });
    synthetic_perf.all_run_axes_passed = true;
    let synth_err = ensure_bootstrap_bench_passed(&synthetic_perf)
        .expect_err("simulated Axis 1 + synthetic unmeasured perf row must fail CLI gate");
    assert!(
        synth_err.to_string().contains("boot --bench"),
        "{synth_err}"
    );

    // Deserializing JSON without `measured_live` defaults to `false` and also fails closed.
    let mut legacy_json: serde_json::Value =
        serde_json::to_value(&synthetic_perf).expect("to_value");
    legacy_json["perf_matrix"][0]
        .as_object_mut()
        .unwrap()
        .remove("measured_live");
    let deserialized_unmeasured: BootstrapBenchReport =
        serde_json::from_value(legacy_json).expect("from_value");
    assert!(!deserialized_unmeasured.perf_matrix[0].measured_live);
    assert!(ensure_bootstrap_bench_passed(&deserialized_unmeasured).is_err());

    // Zero-token rows cannot spoof `measured_live: true`.
    let mut zero_token_live = synthetic_perf.clone();
    zero_token_live.perf_matrix[0].measured_live = true;
    zero_token_live.perf_matrix[0].prompt_tokens = 0;
    assert!(ensure_bootstrap_bench_passed(&zero_token_live).is_err());

    // Live-flagged non-simulated report with all live axes passing and positive measured tokens passes.
    let mut full_live = synthetic_perf;
    full_live.axis1_simulated = false;
    full_live.perf_matrix[0].measured_live = true;
    ensure_bootstrap_bench_passed(&full_live)
        .expect("live-flagged non-simulated report with live Axis 2/3/4 measurements must pass");

    // Non-simulated Axis 1 failure must also fail closed, while simulated Axis 1 never rescues missing live Axis 4.
    let mut non_sim_axis1_fail = full_live.clone();
    non_sim_axis1_fail.axis1_hardware_status = AxisStatus::Fail;
    assert!(ensure_bootstrap_bench_passed(&non_sim_axis1_fail).is_err());
}

#[test]
fn axis3_status_and_cli_gate_require_full_required_tool_routing_and_scout_pass() {
    // 7/8 auto + 8/8 required + 8/8 zero-fabrication + 3/3 scout -> Pass!
    assert_eq!(compute_axis3_status(7, 8, 8, 8, 8, 3, 3), AxisStatus::Pass);

    // Any required_tool_routing miss or scout miss must downgrade Axis 3 to Partial
    // and cause `ensure_bootstrap_bench_passed` to return `Err` (G9-3).
    for (auto_ok, req_ok, req_total, zf_ok, scout_ok, scout_total) in [
        (7, 7, 8, 8, 3, 3),
        (8, 0, 8, 8, 3, 3),
        (7, 8, 8, 8, 2, 3),
        (8, 8, 8, 8, 0, 3),
    ] {
        let axis3_status =
            compute_axis3_status(auto_ok, 8, req_ok, req_total, zf_ok, scout_ok, scout_total);
        assert_eq!(
            axis3_status,
            AxisStatus::Partial,
            "Axis 3 must not Pass when required={req_ok}/{req_total} or scout={scout_ok}/{scout_total}"
        );

        let report = BootstrapBenchReport {
            host_summary: "test-host".to_string(),
            host_backend: "cpu-simd".to_string(),
            axis1_hardware_status: AxisStatus::Pass,
            axis1_simulated: true,
            axis1_passed: 12,
            axis1_total: 12,
            hardware_matrix: Vec::new(),
            axis2_chaos_status: AxisStatus::Pass,
            axis2_passed: 16,
            axis2_total: 16,
            env_chaos: Vec::new(),
            axis3_functiongemma_status: axis3_status,
            axis3_note: "axis3 gate test".to_string(),
            tool_routing_passed: auto_ok,
            tool_routing_total: 8,
            required_tool_routing_passed: req_ok,
            required_tool_routing_total: req_total,
            zero_fabrication_passed: zf_ok,
            scout_passed: scout_ok,
            scout_total,
            functiongemma_prompts: Vec::new(),
            required_functiongemma_prompts: Vec::new(),
            scout_cases: Vec::new(),
            axis4_perf_status: AxisStatus::Skipped,
            axis4_note: "skipped".to_string(),
            perf_matrix: Vec::new(),
            metal_q4_kv_savings_ratio: None,
            cpu_q4_kv_savings_ratio: None,
            recommendations: Vec::new(),
            total_elapsed_ms: 5,
            zero_egress_verified: true,
            all_run_axes_passed: axis3_status == AxisStatus::Pass,
        };
        assert!(
            ensure_bootstrap_bench_passed(&report).is_err(),
            "ensure_bootstrap_bench_passed must fail when required={req_ok}/{req_total}, scout={scout_ok}/{scout_total}"
        );
    }
}

#[test]
fn axis3_synthetic_scout_fixtures_never_hardcode_health_verified() {
    let scenarios = build_axis3_synthetic_scout_scenarios();
    assert_eq!(scenarios.len(), 3);
    for (scenario_id, _, candidates, _) in &scenarios {
        assert!(!candidates.is_empty());
        for ep in candidates {
            assert!(
                !ep.health_verified,
                "unprobed synthetic scout fixture `{scenario_id}` endpoint `{}` must not claim health_verified=true",
                ep.endpoint
            );
        }
    }
}
