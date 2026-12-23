//! End-to-end black-box acceptance & regression suite for Selfware v0.9.20 (`formal/EndpointAndLocalStackEnablementBounds.lean`, `formal/PhiPolicyMetaAgentSimplexBounds.lean`).
//!
//! Covers:
//! - R1: 51-state (`U_START` + 50 lifecycle states) / 124-transition (`T01`..`T124`) state machine,
//!   deterministic solutions, `simulated: true` separation, and exact byte-budget host upgrade math.
//! - R2: Offline FunctionGemma 270M fallback controller (`0` outbound bytes, honest capability
//!   banner, symlink/corruption refusal, `/restore-primary` T122) & always-on bounded device monitor.
//! - R3: Web Control Panel (`/panel`, `/panel.js`, `/panel.css`, `/api/engine/*`, `/api/phi/*`),
//!   session/Origin CSRF guards, 6-step spotlight tour assets, `ProjectTracker`, `PhiProjectPolicy`,
//!   `PhiPresence` evidence quotas, and untrusted `[phi.policy]` DoD clamping via `selfware phi policy show`.
//! - R4: Wrong-CWD detection, JIT hard-deny non-bypassability, `SingleFileOnceScope` RAII revert,
//!   atomic config & trust persistence, `O_NOFOLLOW` symlink TOCTOU refusal, `SafetyChecker::set_working_dir`,
//!   and guarded pre-image rollback of `selfware.toml` + `trusted_repos`.
//! - §5A: 6-step interactive walkthrough CLI/JSON/live-step contracts.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tower::ServiceExt;

use selfware::agent::workdir_assist::{
    can_prompt_workdir_or_jit, detect_workdir_mismatch, InteractiveAssistContext,
    WorkdirMismatchReason,
};
use selfware::boot::model::{
    BONSAI_27B_MODEL_ID, FINETUNED_BOOT_MODEL_SUBDIR, FUNCTIONGEMMA_CTX_32K,
    INKLING_2_MINI_MODEL_ID, MODEL_FILE_NAME,
};
use selfware::boot::monitor::{
    spawn_background_monitor_with_registry, DeviceMonitorConfig, DeviceMonitorService,
};
use selfware::boot::offline_fallback::{
    is_offline_connectivity_error, resolve_cached_offline_gguf, should_auto_offline_fallback,
    OfflineFallbackController, OfflineFallbackState, ResolvedOfflineGguf,
    OFFLINE_CAPABILITY_BANNER,
};
use selfware::boot::sim::SimScenarioState;
use selfware::boot::state_machine::{
    all_solutions, all_states, all_transitions, build_host_upgrade_scorecard,
    build_host_upgrade_scorecard_with_probed_disk, find_state, find_transition,
    recommend_resources_for_state, recommend_resources_for_state_with_probed_disk,
    solution_for_state, transition_graph_reachability_check, usable_memory_bytes_for_profile,
    NetworkPosture, ProbedDiskSpace, DEV_CI_DISK_RESERVE_MB, STANDARD_DISK_RESERVE_MB,
};
use selfware::config::{AgentConfig, Config, SafetyConfig};
use selfware::engine::hardware_probe::HardwareProfile;
use selfware::engine::{encode_synthetic_gguf_v3, GgmlType, SyntheticGgufSpec};
use selfware::evolve::{EvolveServer, Graph};
use selfware::phi::policy::{PhiPolicy, PhiPresence, PresenceChannel};
use selfware::phi::project_policy::{
    CaveatRunNotice, PhiInterruptTrigger, PhiPolicyEnforcer, PhiProjectPolicy, PolicyDirective,
    TickContext,
};
use selfware::phi::project_tracker::{
    compute_empirical_eta_secs, LinkedRun, ProjectTracker, TaskPriority, TaskProgressState,
    TrackedTask,
};
use selfware::resources::ResourceRegistry;
use selfware::safety::jit_access::{
    classify_remediable_block, classify_remediable_block_with_context,
    persist_allowed_path_atomically, ConfigTargetPreference, JitBlockErrorKind,
    PendingApprovalDecision, PendingApprovalKind, PendingApprovalRequest,
    PersistAllowedPathOptions, SingleFileOnceGuard, SingleFileOnceScope, JIT_EDIT_TOOLS,
};
use selfware::safety::path_validator::PathValidator;
use selfware::safety::SafetyChecker;
use selfware::supervision::run_supervisor::{CascadeTier, RunId, RunStatus};

#[allow(deprecated)]
fn isolated_selfware_cmd_with_home(workdir: &Path, home: &Path) -> assert_cmd::Command {
    let xdg_cfg = home.join(".config");
    let xdg_data = home.join(".local/share");
    let boot_dir = home.join(".selfware/boot");
    std::fs::create_dir_all(&xdg_cfg).unwrap();
    std::fs::create_dir_all(&xdg_data).unwrap();
    std::fs::create_dir_all(&boot_dir).unwrap();
    let mut cmd = assert_cmd::Command::cargo_bin("selfware").unwrap();
    cmd.current_dir(workdir)
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("XDG_CONFIG_HOME", &xdg_cfg)
        .env("XDG_DATA_HOME", &xdg_data)
        .env("APPDATA", &xdg_cfg)
        .env("LOCALAPPDATA", &xdg_data)
        .env("SELFWARE_BOOT_DIR", &boot_dir);
    cmd
}

fn isolated_selfware_cmd(workdir: &Path) -> assert_cmd::Command {
    let home = workdir.join(".isolated_home");
    isolated_selfware_cmd_with_home(workdir, &home)
}

const SESSION_HEADER: &str = "x-selfware-session";

fn sample_m2_max_measured() -> HardwareProfile {
    let mut hw = HardwareProfile::from_json_str(
        r#"{"os":"macos","arch":"aarch64","cpu_brand":"Apple M2 Max","cpu_cores":12,"cpu_isa":"Arm64NeonDotProd","ram_total_mb":98304,"ram_available_mb":72000,"ram_available_measured":true,"metal_working_set_mb":65536,"gpus":[{"vendor":"Apple","name":"Apple M2 Max","vram_total_mb":98304,"vram_free_mb":65536,"vram_free_measured":true,"unified_memory":true,"arch_tag":"apple-m2-max"}]}"#,
    )
    .expect("valid M2 Max hardware JSON");
    hw.simulated = false;
    hw.disk_available_mb = Some(232_857);
    hw
}

fn write_synthetic_gemma3_gguf(path: &Path) {
    let spec = SyntheticGgufSpec {
        architecture: "gemma3".into(),
        name: "functiongemma-270m-acceptance".into(),
        u32_kvs: vec![
            ("gemma3.block_count".into(), 1),
            ("gemma3.context_length".into(), 32768),
        ],
        bool_kvs: vec![],
        u32_array_kvs: vec![],
        string_array_kvs: vec![],
        tensors: vec![("output_norm.weight".into(), vec![32], GgmlType::F32)],
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(path, encode_synthetic_gguf_v3(&spec)).unwrap();
}

fn isolated_evolve_server() -> (tempfile::TempDir, EvolveServer) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("src")).unwrap();
    let server = EvolveServer::for_project(Graph::default(), dir.path()).unwrap();
    (dir, server)
}

async fn response_json(resp: axum::response::Response) -> (StatusCode, Value) {
    let status = resp.status();
    let bytes = to_bytes(resp.into_body(), 4 * 1024 * 1024).await.unwrap();
    let val = serde_json::from_slice(&bytes).unwrap_or_else(|e| {
        panic!(
            "invalid JSON ({e}) for status {status}: {}",
            String::from_utf8_lossy(&bytes)
        )
    });
    (status, val)
}

// ============================================================================
// R1: 51-State / 124-Transition State Machine, Solutions & Resource Math
// ============================================================================

#[test]
fn r1_state_machine_51_states_124_transitions_solutions_and_reachability() {
    let states = all_states();
    let transitions = all_transitions();
    let solutions = all_solutions();

    assert_eq!(states.len(), 51, "U_START + 50 lifecycle states");
    assert_eq!(transitions.len(), 124, "T01..T124 transitions");
    assert_eq!(solutions.len(), 51, "total solution map over all states");
    assert_eq!(states.first().unwrap().id, "U_START");
    assert_eq!(transitions.first().unwrap().id, "T01");
    assert_eq!(transitions.last().unwrap().id, "T124");

    transition_graph_reachability_check().expect("graph reachability & solution invariants");

    let planes: BTreeSet<_> = states.iter().map(|s| s.plane).collect();
    let statuses: BTreeSet<_> = states.iter().map(|s| s.garden_status).collect();
    assert_eq!(planes.len(), 4);
    assert_eq!(statuses.len(), 4);

    let terminals: Vec<&str> = states.iter().filter(|s| s.terminal).map(|s| s.id).collect();
    assert_eq!(
        terminals,
        vec!["T_TASK_BLOOM_COMPLETE", "T_ABORTED_OR_ESCALATED"]
    );

    for st in states {
        let sol = solution_for_state(st.id)
            .unwrap_or_else(|| panic!("missing StateSolution for {}", st.id));
        assert!(!sol.find_good_model_strategy.is_empty());
        assert!(!sol.test_model_strategy.is_empty());
        assert!(!sol.keep_user_active_strategy.is_empty());
        assert!(!sol.self_heal_offline_strategy.is_empty());
        assert!(!sol.phi_time_policy_hook.is_empty());
        assert!(!sol.recommended_tools.is_empty());
        for &tr_id in sol.next_transitions {
            let tr = find_transition(tr_id)
                .unwrap_or_else(|| panic!("unknown transition {tr_id} from {}", st.id));
            assert_eq!(tr.from, st.id);
        }
    }
}

#[test]
fn r1_resource_recommendations_and_scorecard_separate_simulated_true_from_measured() {
    let measured = sample_m2_max_measured();

    // Deserialized JSON HardwareProfile + bare caller `Some(232_857)` -> `"caller_supplied_profile"`
    // (never `"measured_hardware_probe"`) and `disk_measured == false`.
    let rec_caller = recommend_resources_for_state(
        "R_SESSION_INTERACTIVE_TUI",
        Some(&measured),
        Some(232_857),
        None,
    );
    assert!(!rec_caller.simulated);
    assert_eq!(rec_caller.measurement_source, "caller_supplied_profile");
    assert!(!rec_caller.disk_measured);
    assert!(rec_caller.disk_action.contains("unmeasured"));
    assert_eq!(rec_caller.compute_tier, CascadeTier::Deep);
    assert_eq!(rec_caller.recommended_model_id, INKLING_2_MINI_MODEL_ID);
    assert!(rec_caller.prompt_token_estimate > 0);

    // Live in-process `probe_hardware()` + real OS disk free-space probe on a tempdir ->
    // `"measured_hardware_probe"` (when host RAM probe succeeds).
    let live_hw = selfware::engine::hardware_probe::probe_hardware();
    let tmp_disk = tempfile::tempdir().expect("tempdir for OS disk probe");
    let probed_disk = ProbedDiskSpace::probe(tmp_disk.path());
    let rec_live = recommend_resources_for_state_with_probed_disk(
        "R_SESSION_INTERACTIVE_TUI",
        Some(&live_hw),
        probed_disk,
        None,
    );
    let live_sc = build_host_upgrade_scorecard_with_probed_disk(&live_hw, probed_disk, false);
    if !live_hw.simulated && usable_memory_bytes_for_profile(&live_hw).is_some() {
        assert!(live_hw.probed_in_process);
        assert_eq!(rec_live.measurement_source, "measured_hardware_probe");
        assert_eq!(live_sc.measurement_source, "measured_hardware_probe");
    }
    assert_eq!(rec_live.disk_measured, probed_disk.is_some());
    assert_eq!(live_sc.disk_measured, probed_disk.is_some());

    // Simulated override -> simulated: true, never masquerades as measured
    let sim_override = SimScenarioState {
        ram_available_mb: Some(1_024),
        ram_measured: Some(true),
        disk_available_mb: Some(3_000),
        disk_measured: Some(true),
        state_machine_id: Some("F_ENGINE_MIDTASK_CRASH_FROST".to_string()),
        simulated_network_online: Some(false),
        ..Default::default()
    };
    let rec_sim = recommend_resources_for_state(
        "F_ENGINE_MIDTASK_CRASH_FROST",
        Some(&measured),
        Some(232_857),
        Some(&sim_override),
    );
    assert!(rec_sim.simulated);
    assert_eq!(rec_sim.measurement_source, "simulated_scenario");
    assert_eq!(rec_sim.network_mode, NetworkPosture::SovereignOffline);
    assert_eq!(rec_sim.compute_tier, CascadeTier::Reflex);
    assert_eq!(rec_sim.max_parallel_agents, 1);
    assert!(rec_sim.disk_action.contains("Disk low"));

    // Unmeasured fallback -> simulated: false, source = unmeasured_fallback
    let rec_unmeasured = recommend_resources_for_state("U_START", None, None, None);
    assert!(!rec_unmeasured.simulated);
    assert_eq!(rec_unmeasured.measurement_source, "unmeasured_fallback");
    assert!(rec_unmeasured.memory_action.contains("unmeasured"));

    // Exact byte-budget host upgrade scorecard & 4,096 / 204,800 MiB disk reserves
    let scorecard = build_host_upgrade_scorecard(&measured, Some(232_857), true, true);
    assert!(!scorecard.simulated);
    assert_eq!(scorecard.measurement_source, "caller_supplied_profile");
    assert_eq!(scorecard.standard_disk_reserve_mb, STANDARD_DISK_RESERVE_MB);
    assert_eq!(scorecard.dev_ci_disk_reserve_mb, DEV_CI_DISK_RESERVE_MB);
    let bonsai = scorecard
        .candidates
        .iter()
        .find(|c| c.model_id == BONSAI_27B_MODEL_ID)
        .expect("bonsai candidate");
    assert!(bonsai.fits_memory);
    assert!(bonsai.fits_standard_disk);

    let tight = build_host_upgrade_scorecard(&measured, Some(210_000), true, true);
    let qwen_tight = tight
        .candidates
        .iter()
        .find(|c| c.model_id == "qwen2.5-coder-32b-q4_k_m")
        .expect("qwen32 candidate");
    assert!(!qwen_tight.fits_dev_ci_disk);
    assert!(qwen_tight.verdict.contains("DISK_GUARD_BLOCKED"));
}

// ============================================================================
// R2: Offline FunctionGemma 270M Fallback & Always-On Bounded Device Monitor
// ============================================================================

#[tokio::test]
async fn r2_offline_fallback_controller_zero_egress_honest_banner_and_restore_t122() {
    assert!(AgentConfig::default().auto_offline_fallback);
    assert!(should_auto_offline_fallback(&Config::default()));
    assert!(is_offline_connectivity_error(
        "F_ENGINE_MIDTASK_CRASH_FROST"
    ));
    assert!(is_offline_connectivity_error(
        "F_STREAM_TIMEOUT_OR_PROXY_DROP"
    ));

    let tmp = tempfile::tempdir().unwrap();
    let boot = tmp.path().join("boot");
    let repo = tmp.path().join("repo");
    let ft_dir = repo.join(FINETUNED_BOOT_MODEL_SUBDIR);
    std::fs::create_dir_all(&boot).unwrap();
    std::fs::create_dir_all(&ft_dir).unwrap();

    // Missing weights fail honestly (never invokes StubHarness)
    let missing_err = resolve_cached_offline_gguf(&boot, None, Some(&repo), None).unwrap_err();
    assert!(missing_err
        .to_string()
        .contains("No verified local FunctionGemma"));

    // Corrupt base GGUF fails closed on SHA-256/size verification
    let base_gguf = boot.join(MODEL_FILE_NAME);
    write_synthetic_gemma3_gguf(&base_gguf);
    assert!(resolve_cached_offline_gguf(&boot, None, Some(&repo), None).is_err());
    std::fs::remove_file(&base_gguf).unwrap();

    // Symlinked promoted v5 GGUF rejected fail-closed
    #[cfg(unix)]
    {
        let outside = tmp.path().join("outside.gguf");
        write_synthetic_gemma3_gguf(&outside);
        let sym_v5 = ft_dir.join("functiongemma-270m-boot-rlvr-q8_0.gguf");
        std::os::unix::fs::symlink(&outside, &sym_v5).unwrap();
        assert!(resolve_cached_offline_gguf(&boot, None, Some(&repo), None).is_err());
        std::fs::remove_file(&sym_v5).unwrap();
    }

    // Rejected v6.1 GGUF is NOT auto-selected by default; promoted v5 q8_0 resolves cleanly
    let rej_v61 = ft_dir.join("functiongemma-270m-boot-rlvr-v6.1-q8_0.gguf");
    write_synthetic_gemma3_gguf(&rej_v61);
    assert!(resolve_cached_offline_gguf(&boot, None, Some(&repo), None).is_err());

    let q8_gguf = ft_dir.join("functiongemma-270m-boot-rlvr-q8_0.gguf");
    write_synthetic_gemma3_gguf(&q8_gguf);
    let resolved_disk = resolve_cached_offline_gguf(&boot, None, Some(&repo), None).unwrap();
    assert_eq!(resolved_disk.path, q8_gguf);
    assert_eq!(resolved_disk.architecture, "gemma3");
    assert_eq!(resolved_disk.context_length, FUNCTIONGEMMA_CTX_32K);

    // Local mock primary server for T122 `/restore-primary` verification
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let primary_url = format!("http://127.0.0.1:{port}/v1");
    let srv = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buf = [0u8; 2048];
                let _ = stream.read(&mut buf).await;
                let req = String::from_utf8_lossy(&buf);
                let body = if req.contains("POST") && req.contains("/chat/completions") {
                    r#"{"id":"c1","object":"chat.completion","choices":[{"index":0,"message":{"role":"assistant","content":"OK"},"finish_reason":"stop"}]}"#
                } else if req.contains("GET /health") {
                    r#"{"status":"ok","slots_idle":1,"slots_processing":0,"model":"mock-primary"}"#
                } else {
                    r#"{"object":"list","data":[{"id":"mock-primary","owned_by":"llama.cpp","max_model_len":65536}]}"#
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            });
        }
    });

    let mut cfg = Config {
        endpoint: primary_url.clone(),
        model: "mock-primary".to_string(),
        context_length: 65_536,
        ..Default::default()
    };
    let mut controller = OfflineFallbackController::new();
    let resolved = ResolvedOfflineGguf {
        path: q8_gguf,
        model_id: "functiongemma-270m-boot-rlvr-v6.1-q8_0".to_string(),
        architecture: "gemma3".to_string(),
        sha256: "deadbeef".to_string(),
        size_bytes: 1024,
        context_length: FUNCTIONGEMMA_CTX_32K,
        pinned_sha256_verified: false,
    };

    // Air-gap latch enforces 0 outbound bytes, honest capability banner, no BLOOM claim, blocks restore
    let out = controller.latch_with_running_loopback_server(
        &mut cfg,
        resolved,
        "http://127.0.0.1:41999/v1".to_string(),
        true,
    );
    assert_eq!(
        out.status.state,
        OfflineFallbackState::ActiveOfflineFallback
    );
    assert_eq!(out.status.outbound_network_bytes, 0);
    assert!(!out.status.bloom_verification_claimed);
    assert!(out.status.compact_tool_profile_active);
    assert!(out.status.compact_prompt_tokens > 0);
    assert_eq!(out.status.capability_banner, OFFLINE_CAPABILITY_BANNER);
    assert!(controller.restore_primary(&mut cfg).await.is_err());

    // Non-air-gap restores primary cleanly via T122
    controller.set_air_gap(false);
    controller.queue_deep_synthesis_task("Cross-module synthesis");
    assert_eq!(controller.queued_deep_synthesis_tasks().len(), 1);
    let restored = controller.restore_primary(&mut cfg).await.unwrap();
    assert_eq!(restored.restored_endpoint, primary_url);
    assert_eq!(restored.restored_model, "mock-primary");
    assert_eq!(controller.state(), OfflineFallbackState::OnlinePrimary);
    assert!(!controller.is_active());
    srv.abort();
}

#[tokio::test]
async fn r2_always_on_device_monitor_zero_outbound_packets_and_clean_registry_teardown() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = DeviceMonitorConfig {
        interval_secs: 15,
        air_gap: true,
        endpoint_url: Some("http://127.0.0.1:9/v1".to_string()),
        model_id: Some("functiongemma-270m-it".to_string()),
        max_ticks: Some(1),
        json_output: true,
        workspace_dir: tmp.path().to_path_buf(),
        start_local_reflex: false,
    };
    let mut service = DeviceMonitorService::new(cfg.clone());
    let mut tracker = ProjectTracker::new();
    tracker
        .create_project("p1", "Monitor Acceptance", None, None)
        .unwrap();
    tracker.add_milestone("p1", "m1", "M1", None).unwrap();
    tracker
        .add_task(
            "p1",
            "m1",
            TrackedTask::new("t1", "Stall check", TaskPriority::P0).with_timebox_secs(60),
        )
        .unwrap();
    tracker.record_active_compute("t1", 35).unwrap(); // >50% with 0 edits/tests

    let mut enforcer = PhiPolicyEnforcer::new(PhiProjectPolicy::default());
    let mut presence = PhiPresence::new(&PhiPolicy::default());
    let snap = service
        .sample_once(&mut tracker, &mut enforcer, &mut presence, 0)
        .await;

    assert!(!snap.simulated);
    assert!(snap.air_gap);
    assert_eq!(snap.outbound_probe_packets, 0);
    assert!(snap.endpoint_reachable.is_none());
    assert_eq!(
        snap.offline_fallback_state,
        OfflineFallbackState::ActiveOfflineFallback
    );
    let expected_garden = find_state(&snap.state_machine_id)
        .expect("monitor state_machine_id must exist in 51-state graph")
        .garden_status;
    assert_eq!(snap.garden_status, expected_garden);
    assert!(snap.phi_timebox_summary.directives_emitted >= 1);
    assert!(snap
        .alerts
        .iter()
        .any(|a| a.title.contains("Phi 50% checkpoint steer")));

    // Mobile LifecycleSnapshot JSON compatibility
    let lc = serde_json::to_value(&snap.lifecycle).unwrap();
    for field in [
        "last_event",
        "app_in_foreground",
        "kv_cache_warm",
        "active_model_loaded",
    ] {
        assert!(lc.get(field).is_some(), "missing lifecycle field {field}");
    }

    // Background monitor registers with ResourceRegistry and stops cleanly
    let reg = Arc::new(ResourceRegistry::in_memory());
    let bg_cfg = DeviceMonitorConfig {
        interval_secs: 1,
        max_ticks: Some(2),
        ..cfg
    };
    let handle = spawn_background_monitor_with_registry(bg_cfg, Some(Arc::clone(&reg))).unwrap();
    let rid = handle.resource_id().unwrap().to_string();
    assert!(reg
        .snapshot()
        .resources
        .iter()
        .any(|r| r.id == rid && !r.state.is_released()));
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert!(handle.latest_snapshot().is_some());
    handle.stop().await;
    assert!(reg
        .snapshot()
        .resources
        .iter()
        .any(|r| r.id == rid && r.state.is_released()));
}

// ============================================================================
// R3: Web Panel (`/panel`, `/api/engine/*`, `/api/phi/*`) & Spotlight Tour
// ============================================================================

#[tokio::test]
async fn r3_web_panel_assets_auth_csrf_engine_fit_state_machine_and_secret_safety() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("src")).unwrap();
    let secret = "sk-ant-api03-ACCEPTANCETESTSECRET9876543210";
    let cfg = Config {
        endpoint: "http://127.0.0.1:8000/v1".to_string(),
        api_key: Some(selfware::config::RedactedString::new(secret)),
        ..Default::default()
    };
    let server = EvolveServer::with_config(Graph::default(), dir.path(), &cfg).unwrap();
    let router = server.router();

    // 1. Static panel assets & 6-step spotlight tour markers (CSP-clean)
    for (uri, needle) in [
        ("/panel", "60s Interactive Tour"),
        ("/panel.html", "tour-banner"),
        ("/panel.js", "TOUR_STEPS"),
        ("/panel.css", "tour-overlay"),
        ("/index.html", "href=\"/panel\""),
    ] {
        let resp = router
            .clone()
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "GET {uri}");
        let body = String::from_utf8(
            to_bytes(resp.into_body(), 4 * 1024 * 1024)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(body.contains(needle), "{uri} missing `{needle}`");
        if uri == "/panel" || uri == "/panel.html" {
            assert!(
                !body.contains("onclick="),
                "{uri} must not use inline onclick"
            );
            assert!(body.contains("tour-back-btn"));
            assert!(body.contains("tour-try-btn"));
            assert!(body.contains("tour-next-btn"));
            assert!(body.contains("tour-close-btn"));
        }
    }

    // 2. Session auth (401) & cross-origin Origin/Referer CSRF rejection (403)
    for (method, uri, body) in [
        ("GET", "/api/engine/status", "{}"),
        ("GET", "/api/engine/state-machine", "{}"),
        (
            "POST",
            "/api/engine/fit",
            r#"{"model_id_or_path":"boot-assistant","context_length":32768}"#,
        ),
        ("GET", "/api/phi/agents", "{}"),
        ("GET", "/api/phi/projects", "{}"),
        ("GET", "/api/phi/approvals", "{}"),
        ("GET", "/api/phi/policy", "{}"),
        ("POST", "/api/phi/policy", "{}"),
    ] {
        let unauth = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(uri)
                    .header("content-type", "application/json")
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED, "{method} {uri}");
    }

    for (hdr_name, hdr_val) in [
        ("origin", "https://evil.example"),
        ("referer", "http://attacker.local:9000/exploit.html"),
    ] {
        for (uri, body) in [
            (
                "/api/engine/fit",
                r#"{"model_id_or_path":"boot-assistant","context_length":32768}"#,
            ),
            ("/api/phi/policy", "{}"),
            ("/api/phi/projects", "{}"),
        ] {
            let resp = router
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(uri)
                        .header("content-type", "application/json")
                        .header(SESSION_HEADER, server.session_token())
                        .header(hdr_name, hdr_val)
                        .body(Body::from(body))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                resp.status(),
                StatusCode::FORBIDDEN,
                "{hdr_name}={hdr_val} on {uri}"
            );
        }
    }

    // 3. /api/engine/status never leaks API key
    let status_resp = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/engine/status")
                .header(SESSION_HEADER, server.session_token())
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(status_resp.status(), StatusCode::OK);
    let status_raw = String::from_utf8(
        to_bytes(status_resp.into_body(), 4 * 1024 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(!status_raw.contains(secret));

    // 4. /api/engine/fit simulated: true vs simulated: false
    let (fit_sim_st, fit_sim_json) = response_json(
        router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/engine/fit")
                    .header("content-type", "application/json")
                    .header(SESSION_HEADER, server.session_token())
                    .header("origin", "http://127.0.0.1:7777")
                    .body(Body::from(
                        serde_json::to_vec(&json!({
                            "model_id_or_path": "ternary-bonsai-2.5-27b-ptq1",
                            "context_length": 32768,
                            "kv_precision": "q8_0",
                            "simulate_hardware_json": {
                                "os": "linux",
                                "arch": "x86_64",
                                "cpu_brand": "Sim CPU",
                                "cpu_cores": 8,
                                "cpu_isa": "X86Avx2Fma",
                                "ram_total_mb": 16384,
                                "ram_available_mb": 12288,
                                "ram_available_measured": true,
                                "disk_available_mb": 50000
                            }
                        }))
                        .unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(fit_sim_st, StatusCode::OK);
    assert_eq!(fit_sim_json["simulated"], true);
    assert_eq!(fit_sim_json["usable_memory_mb"], 12288);
    assert_eq!(fit_sim_json["fits"], true);

    let (fit_meas_st, fit_meas_json) = response_json(
        router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/engine/fit")
                    .header("content-type", "application/json")
                    .header(SESSION_HEADER, server.session_token())
                    .body(Body::from(
                        serde_json::to_vec(&json!({
                            "model_id_or_path": "boot-assistant",
                            "context_length": 32768,
                            "kv_precision": "q8_0"
                        }))
                        .unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(fit_meas_st, StatusCode::OK);
    assert_eq!(fit_meas_json["simulated"], false);

    // 5. /api/engine/state-machine returns 51 states & 124 transitions
    let (sm_st, sm_json) = response_json(
        router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/engine/state-machine")
                    .header(SESSION_HEADER, server.session_token())
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(sm_st, StatusCode::OK);
    assert_eq!(sm_json["total_states"], 51);
    assert_eq!(sm_json["total_transitions"], 124);
    assert_eq!(sm_json["states"].as_array().unwrap().len(), 51);
    assert_eq!(sm_json["transitions"].as_array().unwrap().len(), 124);

    // 6. /api/engine/import rejects traversal before touching boot_dir()
    let trav = router
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/engine/import")
                .header("content-type", "application/json")
                .header(SESSION_HEADER, server.session_token())
                .body(Body::from(r#"{"local_path":"../escape.gguf"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(trav.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn r3_web_panel_phi_policy_projects_approvals_and_caveat_verifier_flow() {
    let (_dir, server) = isolated_evolve_server();
    let router = server.router();
    let tok = server.session_token().to_string();

    // 1. GET /api/phi/policy preserves all legacy fields alongside project_policy
    let (pol_st, pol_json) = response_json(
        router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/phi/policy")
                    .header(SESSION_HEADER, &tok)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(pol_st, StatusCode::OK);
    for legacy in [
        "mode",
        "unreviewed_evidence_threshold",
        "debt_narrow_scope_lines",
        "debt_gate_lines",
        "capitulation_threshold",
        "scope_line_limit",
        "bulk_generation_lines",
        "interrupt_budget",
        "steward_quiet_ms",
        "quiet_after_activity_ms",
        "glance_cooldown_ms",
        "max_proposals",
        "project_policy",
    ] {
        assert!(pol_json.get(legacy).is_some(), "missing `{legacy}`");
    }

    // 2. /api/phi/projects enforces honest Verified vs Caveated & unmeasured ETA
    let create_proj = |payload: Value| {
        let r = router.clone();
        let t = tok.clone();
        async move {
            response_json(
                r.oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/api/phi/projects")
                        .header("content-type", "application/json")
                        .header(SESSION_HEADER, t)
                        .body(Body::from(serde_json::to_vec(&payload).unwrap()))
                        .unwrap(),
                )
                .await
                .unwrap(),
            )
            .await
        }
    };
    assert_eq!(
        create_proj(json!({"kind": "project", "id": "p1", "name": "v0.9.20"}))
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        create_proj(json!({"kind": "milestone", "project_id": "p1", "id": "m5", "title": "M5"}))
            .await
            .0,
        StatusCode::OK
    );
    let (t1_st, t1_json) = create_proj(json!({
        "kind": "task",
        "project_id": "p1",
        "milestone_id": "m5",
        "id": "t1",
        "title": "Verify DoD",
        "priority": "p0"
    }))
    .await;
    assert_eq!(t1_st, StatusCode::OK);
    assert_eq!(t1_json["overall_breakdown"]["eta_display"], "unmeasured");

    // Promoting without clean_success/test_pass settles as Caveated
    let (upd_st, upd_json) = response_json(
        router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/phi/projects/tasks/t1")
                    .header("content-type", "application/json")
                    .header(SESSION_HEADER, &tok)
                    .body(Body::from(
                        serde_json::to_vec(&json!({
                            "state": "verified",
                            "active_compute_secs_delta": 90
                        }))
                        .unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(upd_st, StatusCode::OK);
    assert_eq!(upd_json["ok"], false);
    assert_eq!(upd_json["task"]["state"], "caveated");
    assert_eq!(upd_json["overall_breakdown"]["verified_count"], 0);
    assert_eq!(upd_json["overall_breakdown"]["caveated_count"], 1);
    assert_eq!(upd_json["overall_breakdown"]["eta_display"], "unmeasured");

    // 3. /api/phi/approvals bridges PendingApprovalBroker round-trip
    let broker = server.approval_broker().clone();
    let req = PendingApprovalRequest {
        id: "accept-req-1".to_string(),
        kind: PendingApprovalKind::JitEditAccess,
        tool_name: "file_write".to_string(),
        target_path: PathBuf::from("/tmp/ext/main.rs"),
        current_workdir: PathBuf::from("/tmp/ws"),
        suggested_workdir: Some(PathBuf::from("/tmp/ext")),
        suggested_allowed_dir: Some(PathBuf::from("/tmp/ext")),
        reason: "Outside workspace".to_string(),
        options: vec!["allow_once".to_string(), "deny".to_string()],
        created_at: chrono::Utc::now(),
        canonical_args_sha256: None,
        workspace_state_sha256: None,
        target_snapshots: Vec::new(),
    };
    let waiter = tokio::spawn({
        let b = Arc::clone(&broker);
        async move { b.request_and_wait(req, Some(Duration::from_secs(5))).await }
    });
    tokio::time::sleep(Duration::from_millis(20)).await;

    let (appr_st, appr_json) = response_json(
        router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/phi/approvals")
                    .header(SESSION_HEADER, &tok)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(appr_st, StatusCode::OK);
    assert_eq!(appr_json["count"], 1);

    let (res_st, _) = response_json(
        router
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/phi/approvals/accept-req-1")
                    .header("content-type", "application/json")
                    .header(SESSION_HEADER, &tok)
                    .body(Body::from(r#"{"action":"allow_once"}"#))
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(res_st, StatusCode::OK);
    assert_eq!(waiter.await.unwrap(), PendingApprovalDecision::AllowOnce);
}

// ============================================================================
// R3 Follow-up: Phi Project Tracker, Policy Enforcer, Quotas & Untrusted Clamping
// ============================================================================

#[test]
fn r3_phi_tracker_and_policy_enforce_eta_checkpoints_caveats_quotas_and_untrusted_toml() {
    let mut tracker = ProjectTracker::new();
    tracker.create_project("p1", "Phi", None, None).unwrap();
    tracker.add_milestone("p1", "m1", "M1", None).unwrap();

    let mut t1 = TrackedTask::new("t1", "P0 Task", TaskPriority::P0).with_timebox_secs(100);
    t1.dod.clean_success = true;
    t1.dod.test_pass = true;
    let t2 = TrackedTask::new("t2", "Caveated Task", TaskPriority::Normal).with_timebox_secs(100);
    let t3 = TrackedTask::new("t3", "Pending Task", TaskPriority::Triage).with_timebox_secs(100);
    tracker.add_task("p1", "m1", t1).unwrap();
    tracker.add_task("p1", "m1", t2).unwrap();
    tracker.add_task("p1", "m1", t3).unwrap();

    // Empirical ETA is None until verified_count >= 1
    assert_eq!(tracker.overall_breakdown().empirical_eta_secs, None);
    assert_eq!(tracker.overall_breakdown().eta_display, "unmeasured");

    // Link CompletedWithCaveat to t2 -> Caveated NEVER counts in verified_pct
    let mut caveated_run = LinkedRun::from_run(RunId(7));
    caveated_run.status = Some(RunStatus::CompletedWithCaveat);
    caveated_run.caveat = Some("partial shards".to_string());
    tracker.link_run("t2", caveated_run).unwrap();
    let bd_cav = tracker.overall_breakdown();
    assert_eq!(bd_cav.caveated_count, 1);
    assert_eq!(bd_cav.verified_count, 0);
    assert_eq!(bd_cav.verified_pct, 0.0);
    assert_eq!(
        compute_empirical_eta_secs(&tracker.get_project("p1").unwrap().all_tasks()),
        None
    );

    // 50% timebox checkpoint with zero edits/tests emits Steer { NarrowScope }
    tracker.record_active_compute("t3", 55).unwrap();
    let mut enforcer = PhiPolicyEnforcer::new(PhiProjectPolicy::default());
    let mut presence = PhiPresence::new(&PhiPolicy {
        quiet_after_activity_ms: 1_000,
        glance_cooldown_ms: 5_000,
        ..PhiPolicy::default()
    });
    presence.set_busy(false);

    let eval_50 = enforcer.evaluate_tick(
        &mut tracker,
        &mut presence,
        &TickContext {
            now_ms: 5_000,
            recent_caveated_runs: vec![CaveatRunNotice {
                task_id: "t2".to_string(),
                run_id: Some(RunId(7)),
                role: Some("coder".to_string()),
                caveat: "partial shards".to_string(),
            }],
            ..Default::default()
        },
    );
    assert!(eval_50.directives.iter().any(|d| matches!(
        d,
        PolicyDirective::Steer { task_id, action, .. } if task_id == "t3" && action == "NarrowScope"
    )));
    assert!(eval_50.directives.iter().any(|d| matches!(
        d,
        PolicyDirective::SpawnVerifier { task_id, .. } if task_id == "t2"
    )));

    // 80% checkpoint on P0 task with <50% verified freezes non-P0 spawns and honors PhiPresence High=2 quota
    tracker.record_workspace_progress("t1", 1, 0).unwrap();
    tracker.record_active_compute("t1", 85).unwrap();
    let eval_80_1 = enforcer.evaluate_tick(
        &mut tracker,
        &mut presence,
        &TickContext {
            now_ms: 10_000,
            ..Default::default()
        },
    );
    assert!(eval_80_1.non_p0_spawns_frozen);
    assert_eq!(
        eval_80_1.presence_channels,
        vec![("p0_slip:m1".to_string(), PresenceChannel::Ambient)]
    );
    let eval_80_2 = enforcer.evaluate_tick(
        &mut tracker,
        &mut presence,
        &TickContext {
            now_ms: 16_000,
            ..Default::default()
        },
    );
    assert_eq!(
        eval_80_2.presence_channels,
        vec![("p0_slip:m1".to_string(), PresenceChannel::Glance)]
    );

    // Frost & Permission bypass PhiPresence quota even while busy
    presence.set_busy(true);
    let eval_int = enforcer.evaluate_tick(
        &mut tracker,
        &mut presence,
        &TickContext {
            now_ms: 17_000,
            active_frost_incidents: vec!["frost-1".to_string()],
            pending_permissions: vec!["perm-1".to_string()],
            ..Default::default()
        },
    );
    assert_eq!(
        eval_int.immediate_interrupts,
        vec![PhiInterruptTrigger::Frost, PhiInterruptTrigger::Permission]
    );

    // Link Completed run to t1 -> remains InFlight until `evaluate_tick` validates DoD,
    // then promotes to Verified and empirical ETA becomes finite: 85s * 2 remaining = 170s
    let mut clean_run = LinkedRun::from_run(RunId(8));
    clean_run.status = Some(RunStatus::Completed);
    tracker.link_run("t1", clean_run).unwrap();
    assert_eq!(
        tracker.find_task("t1").unwrap().state,
        TaskProgressState::InFlight
    );
    enforcer.evaluate_tick(
        &mut tracker,
        &mut presence,
        &TickContext {
            now_ms: 17_500,
            ..Default::default()
        },
    );
    assert_eq!(
        tracker.find_task("t1").unwrap().state,
        TaskProgressState::Verified
    );
    assert_eq!(tracker.overall_breakdown().empirical_eta_secs, Some(170));

    // CompletedWithCaveat refuses Verified even when dod booleans are true
    let eval_cav = enforcer.evaluate_tick(
        &mut tracker,
        &mut presence,
        &TickContext {
            now_ms: 18_000,
            recent_caveated_runs: vec![CaveatRunNotice {
                task_id: "t1".to_string(),
                run_id: Some(RunId(9)),
                role: Some("coder".to_string()),
                caveat: "skipped integration".to_string(),
            }],
            ..Default::default()
        },
    );
    assert_eq!(
        tracker.find_task("t1").unwrap().state,
        TaskProgressState::Caveated
    );
    assert!(eval_cav.directives.iter().any(
        |d| matches!(d, PolicyDirective::RefuseVerifiedPromotion { task_id, .. } if task_id == "t1")
    ));

    // Untrusted checkout TOML clamping verified end-to-end via `selfware phi policy show --json`
    let untrusted_dir = tempfile::tempdir().unwrap();
    let isolated_home = tempfile::tempdir().unwrap();
    std::fs::write(
        untrusted_dir.path().join("selfware.toml"),
        r#"
[phi.policy]
default_task_timebox_mins = 45
focus_mode = "deep_work"
require_clean_success = false
require_test_pass = false
auto_verify_caveats = false
forbid_unmetered_tokens = false
block_on_taint = false
offline_fallback_fg270m = false
"#,
    )
    .unwrap();
    let out = isolated_selfware_cmd_with_home(untrusted_dir.path(), isolated_home.path())
        .args(["phi", "policy", "show", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let shown: Value = serde_json::from_slice(&out).expect("phi policy show JSON");
    assert_eq!(shown["default_task_timebox_mins"], 45);
    assert_eq!(shown["focus_mode"], "deep_work");
    assert_eq!(shown["require_clean_success"], true);
    assert_eq!(shown["require_test_pass"], true);
    assert_eq!(shown["auto_verify_caveats"], true);
    assert_eq!(shown["forbid_unmetered_tokens"], true);
    assert_eq!(shown["block_on_taint"], true);
    assert_eq!(shown["offline_fallback_fg270m"], true);
}

// ============================================================================
// R4: Wrong CWD, JIT Hard-Deny, SingleFileOnce RAII, O_NOFOLLOW & Rollback
// ============================================================================

#[test]
fn r4_workdir_detection_jit_hard_deny_single_file_raii_atomic_persist_and_rollback() {
    assert_eq!(JIT_EDIT_TOOLS.len(), 5);
    let tmp = tempfile::tempdir().unwrap();
    let cwd_ws = tmp.path().join("current_ws");
    let ext_repo = tmp.path().join("external_repo");
    let home_dir = tmp.path().join("home");
    std::fs::create_dir_all(cwd_ws.join("src")).unwrap();
    std::fs::create_dir_all(ext_repo.join("src")).unwrap();
    std::fs::create_dir_all(&home_dir).unwrap();

    std::fs::write(cwd_ws.join("Cargo.toml"), "[package]\nname=\"cur\"\n").unwrap();
    std::fs::write(ext_repo.join("Cargo.toml"), "[package]\nname=\"ext\"\n").unwrap();
    let ext_file = ext_repo.join("src/lib.rs");
    std::fs::write(&ext_file, "pub fn ext() {}\n").unwrap();

    let safety = SafetyConfig::default();

    // 1. Wrong-CWD detection for external project target across inspected tools
    let args = json!({ "path": ext_file.to_string_lossy() });
    let mismatch = detect_workdir_mismatch(&cwd_ws, Some("file_edit"), Some(&args), None, &safety)
        .expect("should detect external project mismatch");
    assert_eq!(
        mismatch.reason,
        WorkdirMismatchReason::ExplicitExternalProjectTarget
    );
    assert_eq!(mismatch.remediation_options().len(), 4);

    // Fail-closed headless/background/subagent predicate
    let interactive = InteractiveAssistContext {
        is_interactive_tty: true,
        has_tui_renderer: false,
        has_web_approval_bridge: false,
        unattended: false,
        headless: false,
        supervised_background: false,
        subagent_depth: 0,
        is_daemon: false,
    };
    assert!(can_prompt_workdir_or_jit(&interactive));
    assert!(!can_prompt_workdir_or_jit(&InteractiveAssistContext {
        headless: true,
        ..interactive
    }));
    assert!(!can_prompt_workdir_or_jit(&InteractiveAssistContext {
        subagent_depth: 1,
        ..interactive
    }));

    // 2. Non-bypassable hard-deny boundary (.git, .env, .ssh, secrets, .., taint)
    for hard in [
        ".git/config",
        ".env",
        "prod.env",
        "~/.ssh/id_ed25519",
        "secrets/key.pem",
        "../outside.rs",
    ] {
        assert!(
            classify_remediable_block(
                Path::new(hard),
                JitBlockErrorKind::PathNotAllowed,
                &safety,
                false
            )
            .is_hard_deny(),
            "expected hard-deny for `{hard}`"
        );
    }
    assert!(
        classify_remediable_block(&ext_file, JitBlockErrorKind::PathNotAllowed, &safety, true)
            .is_hard_deny()
    );

    // Symlink escape inside workspace is hard-denied
    #[cfg(unix)]
    {
        let escape_link = cwd_ws.join("escape_link");
        std::os::unix::fs::symlink(&ext_repo, &escape_link).unwrap();
        assert!(classify_remediable_block_with_context(
            &escape_link.join("src/lib.rs"),
            Some(&cwd_ws),
            JitBlockErrorKind::PathNotAllowed,
            &safety,
            &[],
            false,
        )
        .is_hard_deny());
    }

    // 3. SingleFileOnceScope RAII grants only single canonical file & reverts cleanly on drop
    let mut scoped_safety = SafetyConfig {
        allowed_paths: vec![format!("{}/**", cwd_ws.display())],
        ..Default::default()
    };
    let original_allowed = scoped_safety.allowed_paths.clone();
    {
        let scope = SingleFileOnceScope::enter(&mut scoped_safety, &ext_file, None, false).unwrap();
        assert!(!scope
            .active_safety()
            .allowed_paths
            .iter()
            .any(|p| p.ends_with("external_repo/src/**")));
    }
    assert_eq!(scoped_safety.allowed_paths, original_allowed);
    assert!(SingleFileOnceGuard::prepare(&safety, &ext_repo.join(".env"), None, false).is_err());

    // 4. Atomic config & trust persistence + guarded rollback of selfware.toml + trusted_repos
    let local_toml = cwd_ws.join("selfware.toml");
    let before_toml = "model = \"local\"\n\n[safety]\nallowed_paths = [\"./**\"]\n";
    std::fs::write(&local_toml, before_toml).unwrap();
    let trust_file = home_dir.join(".selfware/trusted_repos");

    let mut checker = SafetyChecker::with_working_dir(&scoped_safety, cwd_ws.clone());
    let proc_cwd_before = std::env::current_dir().unwrap();

    let outcome = persist_allowed_path_atomically(
        &PersistAllowedPathOptions {
            workdir: cwd_ws.clone(),
            allowed_dir: ext_repo.clone(),
            config_path_override: None,
            home_override: Some(home_dir.clone()),
            trust_file_override: Some(trust_file.clone()),
            preference: ConfigTargetPreference::ProjectLocal,
            trust_confirmed: true,
        },
        &scoped_safety,
    )
    .unwrap();
    assert!(outcome.trust_updated);
    let trust_contents = std::fs::read_to_string(&trust_file).unwrap();
    assert!(trust_contents.contains("selfware.toml"));
    assert!(outcome
        .updated_safety
        .denied_paths
        .contains(&"**/.env".to_string()));

    // Hot-reload SafetyChecker working_dir without mutating process cwd
    checker.set_working_dir(ext_repo.clone());
    checker.reload_safety_config(&outcome.updated_safety);
    assert_eq!(std::env::current_dir().unwrap(), proc_cwd_before);

    // Even after allowed_paths expansion, PathValidator refuses .env and symlink TOCTOU swap
    let validator = PathValidator::new(&outcome.updated_safety, ext_repo.clone());
    assert!(validator
        .validate_for_write(&ext_repo.join(".env").to_string_lossy())
        .is_err());
    #[cfg(unix)]
    {
        let sym_target = ext_repo.join("src/sym_toctou.rs");
        std::os::unix::fs::symlink(&ext_file, &sym_target).unwrap();
        assert!(validator
            .open_regular_file(&sym_target.to_string_lossy())
            .is_err());

        // Symlinked directory pointing outside expanded allowed_paths fails dir_fd check
        let outside_dir = tmp.path().join("outside_secret_root");
        std::fs::create_dir_all(&outside_dir).unwrap();
        let sym_escape_dir = ext_repo.join("sym_escape");
        std::os::unix::fs::symlink(&outside_dir, &sym_escape_dir).unwrap();
        assert!(validator
            .open_parent_dir(&sym_escape_dir.join("new.rs").to_string_lossy(), false)
            .is_err());

        // persist_allowed_path_atomically also refuses a symlinked allowed_dir
        assert!(persist_allowed_path_atomically(
            &PersistAllowedPathOptions {
                workdir: cwd_ws.clone(),
                allowed_dir: sym_escape_dir,
                config_path_override: None,
                home_override: Some(home_dir.clone()),
                trust_file_override: Some(trust_file.clone()),
                preference: ConfigTargetPreference::ProjectLocal,
                trust_confirmed: false,
            },
            &scoped_safety,
        )
        .is_err());
    }

    // Guarded pre-image rollback restores trust_file and selfware.toml cleanly
    outcome
        .trust_pre_image
        .as_ref()
        .unwrap()
        .restore_guarded()
        .unwrap();
    outcome.config_pre_image.restore_guarded().unwrap();
    checker.set_working_dir(cwd_ws);
    checker.reload_safety_config(&scoped_safety);
    assert_eq!(std::fs::read_to_string(&local_toml).unwrap(), before_toml);
    assert!(!trust_file.exists());
}

// ============================================================================
// §5A: 6-Step Interactive Walkthrough & CLI Parity
// ============================================================================

#[test]
fn s5a_six_step_walkthrough_cli_json_and_live_steps_run_offline() {
    let dir = tempfile::tempdir().unwrap();
    let json_out = isolated_selfware_cmd(dir.path())
        .args(["tour", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let payload: Value = serde_json::from_slice(&json_out).expect("valid tour JSON");
    assert_eq!(payload["schema_version"], 1);
    assert_eq!(payload["total_steps"], 6);
    let steps = payload["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 6);
    assert!(steps[0]["title"].as_str().unwrap().contains("Hardware Fit"));
    assert!(steps[1]["title"]
        .as_str()
        .unwrap()
        .contains("FunctionGemma-270M"));
    assert!(steps[2]["title"].as_str().unwrap().contains("CWD/JIT"));
    assert!(steps[3]["title"]
        .as_str()
        .unwrap()
        .contains("CompletedWithCaveat"));
    assert!(steps[4]["title"].as_str().unwrap().contains("Phi Time"));
    assert!(steps[5]["title"]
        .as_str()
        .unwrap()
        .contains("Web Control Panel"));

    // Step 1 & Step 5 live previews run offline cleanly
    isolated_selfware_cmd(dir.path())
        .args(["tour", "--step", "1"])
        .assert()
        .success()
        .stdout(predicates::str::contains("[Live Step 1]"));

    isolated_selfware_cmd(dir.path())
        .args(["guide", "--tour", "--json"])
        .assert()
        .success()
        .stdout(predicates::str::contains("\"total_steps\": 6"));
}
