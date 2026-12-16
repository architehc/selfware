//! `selfware boot` — recovery/setup assistant.
//!
//! The critical path is DETERMINISTIC: configs come from recipe cards
//! ([`cards`]) with known-correct values, verified by `llm-doctor` after
//! writing. The tiny local model ([`model`], [`chat`]) is optional,
//! freeform-only, and never emits config that isn't from a card.

pub mod bench;
pub mod cards;
pub mod chat;
pub mod check;
pub mod enablement_orchestrator;
pub mod endpoint_scout;
pub mod env_doctor;
pub mod model;
pub mod sim;
pub mod wizard;

pub use bench::{
    ensure_bootstrap_bench_passed, generate_bootstrap_recommendations,
    render_bootstrap_bench_report, run_axis1_hardware_matrix, run_axis2_env_chaos,
    run_axis3_functiongemma_accuracy, run_axis4_functiongemma_perf, run_bootstrap_benchmark,
    Axis3FunctionGemmaOutcome, Axis4PerfOutcome, AxisStatus, BootstrapBenchConfig,
    BootstrapBenchReport, EnvChaosCaseResult, FunctionGemmaPerfRow, FunctionGemmaPromptResult,
    FunctionGemmaScoutCaseResult, HardwareMatrixCaseResult,
};
pub use cards::{find_card, RecipeCard, CARDS};
pub use chat::{
    build_boot_chat_environment_from_parts, build_hardware_capability_brief,
    build_hardware_guided_messages, build_hardware_guided_messages_with_tools,
    consult_functiongemma_onboarding_advisory, detect_direct_boot_chat_command,
    detect_installed_local_runtimes, execute_boot_chat_action, execute_boot_chat_action_async,
    execute_boot_chat_action_with_input_async, find_executable_in_path,
    format_boot_chat_welcome_banner, format_cold_start_onboarding_notice,
    functiongemma_auto_onboarding_tools_json, functiongemma_boot_tools_json,
    functiongemma_canonical_schemas_json, functiongemma_desktop_tools_json,
    functiongemma_mobile_tools_json, infer_relevant_actions, onboarding_advisory_timeout,
    parse_functiongemma_boot_call, parse_functiongemma_desktop_call, parse_functiongemma_tool_call,
    probe_boot_chat_environment, retrieve_bundled_snippet, retrieve_snippet,
    upgrade_alias_for_model_id, BootChatAction, BootChatEnvironment, BootToolOutcome,
    CohortTierAssessment, DesktopBootTool, InstalledLocalRuntimes, ParsedBootChatCall,
    ParsedDesktopToolCall,
};
pub use check::{check_environment_preflight, checks_from_env_report, BootCheck, BootCheckStatus};
pub use enablement_orchestrator::{
    build_enablement_radar_plan, build_workload_routing_matrix, contains_plaintext_secret_token,
    is_exact_https_hf_router_origin, is_exact_https_openrouter_origin,
    openrouter_zdr_routing_policy, orchestrate_one_turn_enablement_async,
    plan_local_inference_stack_spawn, probe_enablement_candidates_async,
    register_enabled_endpoint_toml, resolve_isolated_api_key_for_origin,
    rollback_enabled_endpoint_toml, validate_safe_enablement_endpoint, verify_failover_chain,
    CredentialReference, DiscoveryTier, EnablementCredentials, EnablementError,
    EnablementRadarCandidate, EnablementRadarInput, EnablementRadarPlan, EndpointTomlRegistration,
    FailoverHop, FailoverValidationFailureKind, FailoverVerificationReport, IsolatedCredentialSlot,
    LocalPrivacyRole, LocalRuntimePreference, LocalStackSpawnInput, LocalStackSpawnPlan,
    MemoryAdmissionCheck, OneTurnEnablementOutcome, ProbedEnablementEndpoint, SkippedRadarTarget,
    TomlRegistrationReceipt, TomlRollbackReceipt, WorkloadRouteBinding, WorkloadRoutingMatrix,
    WorkloadRoutingPolicy, DEFAULT_HF_ROUTER_ENABLEMENT_MODEL, DEFAULT_LOCAL_HEADROOM_MB,
    DEFAULT_OPENROUTER_ENABLEMENT_MODEL, HUGGINGFACE_ROUTER_BASE_URL,
    LOW_RAM_4BIT_KV_HOST_THRESHOLD_MB, OPENROUTER_API_BASE_URL,
};
pub use endpoint_scout::{
    build_functiongemma_scout_prompt, candidate_endpoints_for_config,
    classify_endpoint_privacy_tier, ensure_functiongemma_scout_server,
    format_cross_platform_provider_commands, is_endpoint_down_error,
    parse_functiongemma_selected_index, parse_functiongemma_tool_call_index, probe_openai_endpoint,
    rank_best_candidate_index, scout_and_select_endpoint, validate_functiongemma_candidate_pick,
    EndpointScoutReport, PrivacyTier, ScoutedEndpoint,
};
pub use env_doctor::{
    diagnose_endpoint_live, render_environment_report, render_repair_plan,
    run_environment_preflight, run_full_environment_preflight_async, EndpointDiagnostic,
    EndpointFailureClass, EnvCheckCategory, EnvCheckSeverity, EnvFinding,
    EnvironmentPreflightInput, EnvironmentPreflightReport,
};
pub use model::{
    active_boot_server_kind, boot_dir, build_server_args_with_context,
    bundled_llama_server_candidates, bundled_model_candidates, current_platform_llama_runtime_spec,
    detect_available_disk_mb, detect_available_disk_measured, embedded_stub_port,
    ensure_background_boot_server, ensure_background_boot_server_for_model,
    ensure_background_boot_server_for_model_with_context, ensure_embedded_functiongemma_server,
    ensure_llama_server, ensure_model_spec, evaluate_model_resource_readiness_with_measurement,
    find_boot_model_spec, find_bundled_model, find_llama_server, find_llama_server_in_path,
    format_model_fit_survey_and_upgrade_guide, is_boot_server_endpoint, is_boot_server_healthy,
    is_llama_health_json, is_stub_health_json, is_stub_json_value, is_stub_server_healthy,
    llama_runtime_spec_for, measure_memory_snapshot, model_path_in, pick_boot_model_for_memory,
    resolve_boot_model_context, runtime_marker_matches, sha256_file, shipped_boot_model_spec,
    shutdown_background_boot_server, spawn_server_with_context, verify_any_boot_model_file,
    verify_model_file, verify_model_file_spec, BootMemorySnapshot, BootModelSpec,
    LlamaServerRuntimeSpec, BONSAI_27B_MODEL_FILE_NAME, BONSAI_27B_MODEL_ID,
    BONSAI_27B_MODEL_SHA256, BONSAI_27B_MODEL_SIZE_BYTES, BONSAI_27B_MODEL_URL, BONSAI_CTX_16K,
    BONSAI_CTX_32K, BONSAI_CTX_64K, BOOT_MODELS, BOOT_PORT_RANGE, INKLING_2_MINI_MODEL_FILE_NAME,
    INKLING_2_MINI_MODEL_ID, INKLING_2_MINI_MODEL_SHA256, INKLING_2_MINI_MODEL_SIZE_BYTES,
    INKLING_2_MINI_MODEL_URL, INKLING_CTX_128K, INKLING_CTX_32K, INKLING_CTX_64K,
    LFM3_1GB_MODEL_FILE_NAME, LFM3_1GB_MODEL_SHA256, LFM3_1GB_MODEL_SIZE_BYTES, LFM3_1GB_MODEL_URL,
    LFM3_CTX_128K, LFM3_CTX_256K, LFM3_CTX_64K, LFM3_SLQ_MODEL_FILE_NAME, LFM3_SLQ_MODEL_SHA256,
    LFM3_SLQ_MODEL_SIZE_BYTES, LFM3_SLQ_MODEL_URL, LFM3_SUPPORTED_CONTEXTS,
    LLAMA_RUNTIME_MARKER_FILE, LLAMA_SERVER_BIN_NAME, LLAMA_SERVER_RUNTIMES, MODEL_FILE_NAME,
    MODEL_SHA256, MODEL_SIZE_BYTES, MODEL_URL, SERVER_ALIAS, SERVER_PORT, SHIPPED_BOOT_MODEL_ID,
};
pub use wizard::{
    build_auto_wizard_plan, merge_preserved_safety_section, run_boot_auto_for_path,
    select_best_verified_card_for_environment, write_validated_config_atomically,
    write_validated_config_atomically_with_trust, BootIo, DetectedModel, ScriptedIo, StdinIo,
    WizardPlan,
};
