//! Crash-Safe C-ABI Bridge for iOS (Swift) and Android (JNI / Kotlin).
//!
//! Every exported `extern "C"` function:
//! - Wraps its body in `std::panic::catch_unwind` (never unwinding across FFI).
//! - Validates null pointers and UTF-8 boundaries cleanly.
//! - Returns heap-allocated NUL-terminated UTF-8 JSON C-strings freed exclusively via
//!   [`sw_mobile_free_string`].
//! - Matches `crates/selfware-mobile/include/selfware_mobile.h` 1:1.

use std::collections::BTreeMap;
use std::ffi::{c_char, c_void, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::ptr;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use zeroize::Zeroizing;

use crate::engine::{VulkanComputeBackend, VulkanProbeStatus};
use crate::jepa_predictor::JepaNextStepPredictor;
use crate::micro_app::{validate_app_id, MicroAppBundle, SwlAction};
use crate::neural::{
    neural_runtime_status_json, InferenceMode, MobileNeuralRuntime, NeuralError, NeuralTelemetry,
};
use crate::privacy::{
    check_ssrf_metadata_url, contains_disallowed_secret_or_config_export, find_pinned_model,
    is_desktop_only_model, scan_json_value_for_ssrf_metadata, EgressPurpose, PrivacyLedger,
    PrivacyMode,
};
use crate::runtime::{execute_action, render_app_state, ActionDispatchRequest};
use crate::vault::EncryptedVault;
use crate::voice_router::{
    build_or_edit_with_rollback, functiongemma_tool_request_payload, plan_mobile_runtime,
    probe_host_device_profile, route_voice_intent_deterministic, validate_mobile_tool_call,
    MobileDeviceProfile, MobileRuntimePlan, MobileToolName, ModelTier, ThermalState,
};

/// C-ABI callback invoked with UTF-8 token chunks during Micro-App synthesis.
pub type SwMobileTokenCallback = Option<unsafe extern "C" fn(*const c_char, *mut c_void)>;

/// Mobile OS lifecycle event forwarded from Swift `ScenePhase` / Android `Activity` callbacks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LifecycleEvent {
    /// `0` — App entered foreground and is interactive.
    Foreground,
    /// `1` — App moved to background; pause Metal GPU and release mmap weight pages.
    Background,
    /// `2` — OS memory pressure warning; evict heavy builder weights and trim router KV.
    MemoryWarning,
    /// `3` — OS thermal posture escalated; throttle threads / context or fall back to Tier 1.
    ThermalChange,
}

impl LifecycleEvent {
    /// Convert a C-ABI lifecycle event discriminant into a [`LifecycleEvent`].
    pub const fn from_ffi_code(code: u32) -> Option<Self> {
        match code {
            0 => Some(Self::Foreground),
            1 => Some(Self::Background),
            2 => Some(Self::MemoryWarning),
            3 => Some(Self::ThermalChange),
            _ => None,
        }
    }
}

fn default_foreground_true() -> bool {
    true
}

/// Snapshot of runtime lifecycle telemetry returned by [`sw_mobile_probe_device_json`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LifecycleSnapshot {
    /// Most recently handled OS lifecycle event.
    pub last_event: LifecycleEvent,
    /// Whether the app is currently in the foreground (`false` while backgrounded).
    #[serde(default = "default_foreground_true")]
    pub app_in_foreground: bool,
    /// Whether the transient KV cache currently holds warm prompt prefix state.
    pub kv_cache_warm: bool,
    /// Whether the Tier 2 builder model is permitted to stay resident in RAM.
    pub active_model_loaded: bool,
}

struct MobileRuntimeState {
    vault: EncryptedVault,
    ledger: PrivacyLedger,
    device_profile: MobileDeviceProfile,
    runtime_plan: MobileRuntimePlan,
    neural: MobileNeuralRuntime,
    last_event: LifecycleEvent,
    app_in_foreground: bool,
    active_tier: ModelTier,
    kv_cache_warm: bool,
    active_model_loaded: bool,
}

/// Opaque thread-safe handle owned by Swift / Kotlin and destroyed via [`sw_mobile_destroy`].
pub struct SwMobileHandle {
    state: Mutex<MobileRuntimeState>,
}

/// Initialize the Selfware Mobile runtime, opening the AES-256-GCM encrypted vault and
/// configuring the Sovereign Air-Gap Privacy Engine.
///
/// Returns `NULL` if any pointer is null, `device_key_len != 32`, the key is all-zero,
/// `privacy_mode` is invalid (`0 = SovereignDeviceOnly`, `1 = AllowPrivateLanPairing`),
/// or vault initialization fails.
///
/// # Safety
/// - `vault_dir_utf8` must be a valid NUL-terminated UTF-8 C string.
/// - `device_key_32` must point to at least `device_key_len` readable bytes (expected `32`).
/// - The returned handle must eventually be freed via [`sw_mobile_destroy`].
#[no_mangle]
pub unsafe extern "C" fn sw_mobile_init(
    vault_dir_utf8: *const c_char,
    device_key_32: *const u8,
    device_key_len: usize,
    privacy_mode: u8,
) -> *mut SwMobileHandle {
    let result = catch_unwind(AssertUnwindSafe(|| {
        if vault_dir_utf8.is_null() || device_key_32.is_null() || device_key_len != 32 {
            return ptr::null_mut();
        }
        let Some(mode) = PrivacyMode::from_ffi_code(privacy_mode) else {
            return ptr::null_mut();
        };
        let Ok(vault_dir) = read_c_str(vault_dir_utf8) else {
            return ptr::null_mut();
        };
        if vault_dir.trim().is_empty() {
            return ptr::null_mut();
        }

        // SAFETY: Checked non-null and `device_key_len == 32` above.
        let key_slice = unsafe { std::slice::from_raw_parts(device_key_32, 32) };
        let mut key_buf = Zeroizing::new([0u8; 32]);
        key_buf.copy_from_slice(key_slice);

        let Ok(vault) = EncryptedVault::open_with_zeroizing_key(Path::new(vault_dir), key_buf)
        else {
            return ptr::null_mut();
        };

        let ledger = PrivacyLedger::new(mode);
        let device_profile = probe_host_device_profile(mode);
        let runtime_plan = plan_mobile_runtime(&device_profile);
        let neural = MobileNeuralRuntime::new(mode);

        let handle = Box::new(SwMobileHandle {
            state: Mutex::new(MobileRuntimeState {
                vault,
                ledger,
                device_profile,
                runtime_plan,
                neural,
                last_event: LifecycleEvent::Foreground,
                app_in_foreground: true,
                active_tier: ModelTier::Tier1RouterOnly,
                kv_cache_warm: false,
                active_model_loaded: true,
            }),
        });
        Box::into_raw(handle)
    }));

    result.unwrap_or(ptr::null_mut())
}

/// Probe host device capabilities, recommended mobile model tier, 4-bit `RotatedQ4_0` KV
/// context cap, compute backend, live neural residency, and lifecycle posture as JSON.
///
/// # Safety
/// - `handle` must be either `NULL` or a valid pointer returned by [`sw_mobile_init`].
/// - Caller must free the returned string via [`sw_mobile_free_string`].
#[no_mangle]
pub unsafe extern "C" fn sw_mobile_probe_device_json(handle: *mut SwMobileHandle) -> *mut c_char {
    json_ffi_boundary(|| {
        let state = lock_handle(handle)?;
        let vulkan_gpu = match VulkanComputeBackend::probe() {
            VulkanProbeStatus::Available(devs) => json!({
                "available": devs.iter().any(|d| d.supports_selfware_compute(false)),
                "devices": devs,
            }),
            VulkanProbeStatus::Unavailable(reason) => json!({
                "available": false,
                "reason": reason,
            }),
        };
        Ok(json!({
            "ok": true,
            "profile": state.device_profile,
            "plan": state.runtime_plan,
            "active_tier": state.active_tier,
            "neural": neural_runtime_status_json(&state.neural),
            "vulkan_gpu": vulkan_gpu,
            "lifecycle": LifecycleSnapshot {
                last_event: state.last_event,
                app_in_foreground: state.app_in_foreground,
                kv_cache_warm: state.kv_cache_warm,
                active_model_loaded: state.active_model_loaded,
            }
        }))
    })
}

/// Scan `models_dir_utf8` for pinned mobile GGUF weights (`functiongemma-270m-it-UD-Q6_K_XL.gguf`,
/// `LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf`, or `LFM3-1.7B-GSQ-Q6_K_SLQ.gguf`), verify SHA-256
/// integrity, register badges into the [`PrivacyLedger`], and load engines according to
/// the host device's RAM residency policy.
///
/// # Safety
/// - `handle` must be a valid pointer returned by [`sw_mobile_init`] (or `NULL`).
/// - `models_dir_utf8` must be a valid NUL-terminated UTF-8 C string (or `NULL`).
/// - Caller must free the returned string via [`sw_mobile_free_string`].
#[no_mangle]
pub unsafe extern "C" fn sw_mobile_load_models(
    handle: *mut SwMobileHandle,
    models_dir_utf8: *const c_char,
) -> *mut c_char {
    json_ffi_boundary(|| {
        let mut state = lock_handle(handle)?;
        let dir_str = read_c_str(models_dir_utf8)?;
        if dir_str.trim().is_empty() {
            return Err("models_dir_utf8 must not be empty".to_string());
        }
        let device = state.device_profile.clone();
        let MobileRuntimeState {
            ref mut neural,
            ref mut ledger,
            ref mut active_model_loaded,
            ref mut active_tier,
            ..
        } = *state;
        let report = neural
            .load_models_from_dir(Path::new(dir_str), ledger, &device)
            .map_err(|e| e.to_string())?;
        *active_model_loaded = report.router_loaded || report.builder_loaded;
        *active_tier = neural.active_tier();
        Ok(json!({
            "ok": true,
            "report": report,
            "verified_models": state.ledger.verified_models,
        }))
    })
}

/// Route an on-device voice transcript into one of the 7 FunctionGemma mobile tools
/// (plus the `tool_choice = "required"` request payload for live GGUF inference).
///
/// # Safety
/// - `handle` must be a valid pointer returned by [`sw_mobile_init`] (or `NULL`).
/// - `transcript_utf8` must be a valid NUL-terminated UTF-8 C string (or `NULL`).
/// - Caller must free the returned string via [`sw_mobile_free_string`].
#[no_mangle]
pub unsafe extern "C" fn sw_mobile_route_voice_intent(
    handle: *mut SwMobileHandle,
    transcript_utf8: *const c_char,
) -> *mut c_char {
    json_ffi_boundary(|| {
        let state = lock_handle(handle)?;
        let transcript = read_c_str(transcript_utf8)?;
        if transcript.trim().is_empty() {
            return Err("transcript must not be empty".to_string());
        }
        let existing_ids = state
            .vault
            .list_app_ids()
            .map_err(|e| format!("failed to list installed micro-apps: {e}"))?;
        let command = route_voice_intent_deterministic(transcript, &existing_ids);
        let functiongemma_request = functiongemma_tool_request_payload(transcript, &existing_ids);
        Ok(json!({
            "ok": true,
            "command": command,
            "functiongemma_request": functiongemma_request
        }))
    })
}

/// Execute a full on-device "Become Anything on Voice Command" turn:
/// 1. Routes `transcript_utf8` via live FunctionGemma 270M IT (or honest deterministic
///    fallback when router weights are absent/backgrounded/unparseable).
/// 2. Executes the routed tool (`create_micro_app`, `edit_micro_app`, `run_micro_app_action`,
///    `rollback_micro_app`, `check_privacy_ledger`, `switch_model_tier`, or `pair_lan_node`)
///    using live LFM3-1.7B GSQ-RCO synthesis (streaming tokens via `on_token`), reactive
///    action dispatch, or atomic encrypted vault rollback.
/// 3. Returns honest `inference_mode` (`"neural_live"` ONLY when real GGUF weights ran),
///    full router/builder telemetry, updated `bundle`, and live `rendered_state`.
///
/// # Safety
/// - `handle` must be a valid pointer returned by [`sw_mobile_init`] (or `NULL`).
/// - Non-null string pointers must be valid NUL-terminated UTF-8 C strings.
/// - If `on_token` is non-null, it must be safe to invoke synchronously on the calling
///   thread with a temporary NUL-terminated UTF-8 `const char *` and `user_data`.
/// - Caller must free the returned string via [`sw_mobile_free_string`].
#[no_mangle]
pub unsafe extern "C" fn sw_mobile_voice_command(
    handle: *mut SwMobileHandle,
    transcript_utf8: *const c_char,
    active_app_id_utf8: *const c_char,
    on_token: SwMobileTokenCallback,
    user_data: *mut c_void,
) -> *mut c_char {
    json_ffi_boundary(|| {
        let mut state = lock_handle(handle)?;
        let transcript = read_c_str(transcript_utf8)?;
        if transcript.trim().is_empty() {
            return Err("transcript_utf8 must not be empty".to_string());
        }
        let active_app_id = read_optional_c_str(active_app_id_utf8)?;
        if let Some(aid) = active_app_id {
            validate_app_id(aid).map_err(|e| e.to_string())?;
        }

        let existing_ids = state
            .vault
            .list_app_ids()
            .map_err(|e| format!("failed to list installed micro-apps: {e}"))?;

        let route_outcome = state
            .neural
            .route_voice_with_functiongemma(transcript, active_app_id, &existing_ids)
            .map_err(|e| e.to_string())?;

        if route_outcome.telemetry.inference_mode == InferenceMode::NeuralLive {
            state.kv_cache_warm = true;
        }

        let tool = route_outcome.command.tool;
        let args = route_outcome.command.arguments.clone();

        let precheck_foreground = if tool == MobileToolName::RequestForegroundConsent {
            true
        } else {
            state.app_in_foreground
        };
        if let Err(guardrail_err) = validate_mobile_tool_call(tool, &args, precheck_foreground) {
            return Ok(json!({
                "ok": false,
                "tool": tool,
                "inference_mode": route_outcome.telemetry.inference_mode,
                "command": route_outcome.command,
                "router_telemetry": route_outcome.telemetry,
                "app_in_foreground": state.app_in_foreground,
                "error": guardrail_err.to_string(),
                "ledger": state.ledger,
            }));
        }

        match tool {
            MobileToolName::CreateMicroApp => {
                let prompt = args
                    .get("prompt")
                    .and_then(Value::as_str)
                    .filter(|s| s.trim().len() >= transcript.trim().len())
                    .unwrap_or(transcript);
                screen_text_input(prompt)?;

                let (bundle, builder_telemetry) = synthesize_and_persist_via_runtime(
                    &mut state, prompt, None, on_token, user_data,
                )?;
                let envelope = state
                    .vault
                    .load_bundle_envelope(&bundle.id)
                    .map_err(|e| e.to_string())?;
                let data = state
                    .vault
                    .load_data(&bundle.id)
                    .map_err(|e| e.to_string())?;
                let snapshot_versions = state
                    .vault
                    .list_snapshot_versions(&bundle.id)
                    .map_err(|e| e.to_string())?;
                let rendered_state = render_app_state(&envelope.bundle, &data, None, None);

                let overall_mode = if builder_telemetry.inference_mode == InferenceMode::NeuralLive
                {
                    InferenceMode::NeuralLive
                } else {
                    InferenceMode::DeterministicFallback
                };

                Ok(json!({
                    "ok": true,
                    "tool": tool,
                    "inference_mode": overall_mode,
                    "command": route_outcome.command,
                    "router_telemetry": route_outcome.telemetry,
                    "builder_telemetry": builder_telemetry,
                    "bundle": envelope.bundle,
                    "manifest_swl": envelope.manifest_swl,
                    "snapshot_versions": snapshot_versions,
                    "rendered_state": rendered_state,
                }))
            }
            MobileToolName::EditMicroApp => {
                let target_id = resolve_existing_app_id(
                    args.get("app_id").and_then(Value::as_str),
                    active_app_id,
                    &existing_ids,
                )
                .ok_or_else(|| "no installed micro-app available to edit".to_string())?;
                let instruction = args
                    .get("instruction")
                    .and_then(Value::as_str)
                    .filter(|s| s.trim().len() >= transcript.trim().len())
                    .unwrap_or(transcript);
                screen_text_input(instruction)?;
                let existing = state
                    .vault
                    .load_bundle(&target_id)
                    .map_err(|e| e.to_string())?;

                let (bundle, builder_telemetry) = synthesize_and_persist_via_runtime(
                    &mut state,
                    instruction,
                    Some(&existing),
                    on_token,
                    user_data,
                )?;
                let envelope = state
                    .vault
                    .load_bundle_envelope(&bundle.id)
                    .map_err(|e| e.to_string())?;
                let data = state
                    .vault
                    .load_data(&bundle.id)
                    .map_err(|e| e.to_string())?;
                let snapshot_versions = state
                    .vault
                    .list_snapshot_versions(&bundle.id)
                    .map_err(|e| e.to_string())?;
                let rendered_state = render_app_state(&envelope.bundle, &data, None, None);

                let overall_mode = if builder_telemetry.inference_mode == InferenceMode::NeuralLive
                {
                    InferenceMode::NeuralLive
                } else {
                    InferenceMode::DeterministicFallback
                };

                Ok(json!({
                    "ok": true,
                    "tool": tool,
                    "inference_mode": overall_mode,
                    "command": route_outcome.command,
                    "router_telemetry": route_outcome.telemetry,
                    "builder_telemetry": builder_telemetry,
                    "bundle": envelope.bundle,
                    "manifest_swl": envelope.manifest_swl,
                    "snapshot_versions": snapshot_versions,
                    "rendered_state": rendered_state,
                }))
            }
            MobileToolName::RunMicroAppAction => {
                let target_id = resolve_existing_app_id(
                    args.get("app_id").and_then(Value::as_str),
                    active_app_id,
                    &existing_ids,
                )
                .ok_or_else(|| "no installed micro-app available for action".to_string())?;
                let bundle = state
                    .vault
                    .load_bundle(&target_id)
                    .map_err(|e| e.to_string())?;
                let requested_action = args
                    .get("action_id")
                    .and_then(Value::as_str)
                    .unwrap_or("append_entry");
                let resolved_action_id = resolve_bundle_action_id(&bundle, requested_action);

                let mut inputs = BTreeMap::new();
                if let Some(payload) = args.get("payload").and_then(Value::as_object) {
                    for (k, v) in payload {
                        inputs.insert(k.clone(), v.clone());
                    }
                } else if let Some(obj) = args.as_object() {
                    for (k, v) in obj {
                        if !matches!(k.as_str(), "app_id" | "action_id") {
                            inputs.insert(k.clone(), v.clone());
                        }
                    }
                }
                inputs
                    .entry("note".to_string())
                    .or_insert_with(|| Value::String(transcript.to_string()));
                for (k, v) in &inputs {
                    screen_text_input(k)?;
                    screen_json_input(v)?;
                }

                let dispatch_req = ActionDispatchRequest {
                    action_id: resolved_action_id,
                    inputs,
                    search_query: None,
                    active_tab: None,
                };
                let action_result = execute_action(&state.vault, &bundle, &dispatch_req)
                    .map_err(|e| e.to_string())?;

                Ok(json!({
                    "ok": true,
                    "tool": tool,
                    "inference_mode": route_outcome.telemetry.inference_mode,
                    "command": route_outcome.command,
                    "router_telemetry": route_outcome.telemetry,
                    "action_result": action_result,
                    "rendered_state": action_result.rendered_state,
                    "spoken_reply": action_result.spoken_reply,
                }))
            }
            MobileToolName::RollbackMicroApp => {
                let target_id = resolve_existing_app_id(
                    args.get("app_id").and_then(Value::as_str),
                    active_app_id,
                    &existing_ids,
                )
                .ok_or_else(|| "no installed micro-app available to roll back".to_string())?;
                let target_version = args
                    .get("target_version")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let restored = if target_version == 0 {
                    state
                        .vault
                        .rollback_latest(&target_id)
                        .map_err(|e| e.to_string())?
                } else {
                    state
                        .vault
                        .rollback_to_version(&target_id, target_version)
                        .map_err(|e| e.to_string())?
                };
                let data = state
                    .vault
                    .load_data(&target_id)
                    .map_err(|e| e.to_string())?;
                let snapshot_versions = state
                    .vault
                    .list_snapshot_versions(&target_id)
                    .map_err(|e| e.to_string())?;
                let rendered_state = render_app_state(&restored, &data, None, None);

                Ok(json!({
                    "ok": true,
                    "tool": tool,
                    "inference_mode": route_outcome.telemetry.inference_mode,
                    "command": route_outcome.command,
                    "router_telemetry": route_outcome.telemetry,
                    "restored_version": restored.version,
                    "bundle": restored,
                    "snapshot_versions": snapshot_versions,
                    "rendered_state": rendered_state,
                }))
            }
            MobileToolName::CheckPrivacyLedger => Ok(json!({
                "ok": true,
                "tool": tool,
                "inference_mode": route_outcome.telemetry.inference_mode,
                "command": route_outcome.command,
                "router_telemetry": route_outcome.telemetry,
                "airgapped": state.ledger.is_airgapped(),
                "ledger": state.ledger,
            })),
            MobileToolName::SwitchModelTier => {
                let requested_tier = args
                    .get("tier")
                    .and_then(Value::as_str)
                    .unwrap_or("tier2_builder_1gb");
                let device = state.device_profile.clone();
                let MobileRuntimeState {
                    ref mut neural,
                    ref mut ledger,
                    ref mut active_tier,
                    ref mut active_model_loaded,
                    ..
                } = *state;
                match neural.switch_model_tier_by_name(requested_tier, &device, ledger) {
                    Ok(switch_report) => {
                        *active_tier = switch_report.active_tier;
                        *active_model_loaded =
                            switch_report.router_loaded || switch_report.builder_loaded;
                        state.runtime_plan = plan_mobile_runtime(&state.device_profile);
                        Ok(json!({
                            "ok": true,
                            "tool": tool,
                            "inference_mode": route_outcome.telemetry.inference_mode,
                            "command": route_outcome.command,
                            "router_telemetry": route_outcome.telemetry,
                            "requested_tier": requested_tier,
                            "switch_report": switch_report,
                            "active_tier": state.active_tier,
                            "neural": neural_runtime_status_json(&state.neural),
                        }))
                    }
                    Err(err) => Ok(json!({
                        "ok": false,
                        "tool": tool,
                        "inference_mode": route_outcome.telemetry.inference_mode,
                        "command": route_outcome.command,
                        "router_telemetry": route_outcome.telemetry,
                        "requested_tier": requested_tier,
                        "error": err.to_string(),
                        "active_tier": state.active_tier,
                        "neural": neural_runtime_status_json(&state.neural),
                        "ledger": state.ledger,
                    })),
                }
            }
            MobileToolName::PairLanNode => {
                let endpoint = args
                    .get("endpoint_url")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if let Some(reason) = check_ssrf_metadata_url(endpoint) {
                    return Ok(json!({
                        "ok": false,
                        "tool": tool,
                        "inference_mode": route_outcome.telemetry.inference_mode,
                        "command": route_outcome.command,
                        "router_telemetry": route_outcome.telemetry,
                        "error": reason,
                        "ledger": state.ledger,
                    }));
                }
                match state
                    .ledger
                    .authorize_network_egress(endpoint, EgressPurpose::LanPairing)
                {
                    Ok(()) => Ok(json!({
                        "ok": true,
                        "tool": tool,
                        "inference_mode": route_outcome.telemetry.inference_mode,
                        "command": route_outcome.command,
                        "router_telemetry": route_outcome.telemetry,
                        "paired_endpoint": endpoint,
                        "ledger": state.ledger,
                    })),
                    Err(err) => Ok(json!({
                        "ok": false,
                        "tool": tool,
                        "inference_mode": route_outcome.telemetry.inference_mode,
                        "command": route_outcome.command,
                        "router_telemetry": route_outcome.telemetry,
                        "error": err.to_string(),
                        "ledger": state.ledger,
                    })),
                }
            }
            MobileToolName::DiagnoseHardware => {
                let include_gpu = args
                    .get("include_gpu")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let hw = crate::engine::hardware_probe::probe_hardware();
                let vulkan = if include_gpu {
                    Some(match VulkanComputeBackend::probe() {
                        VulkanProbeStatus::Available(devs) => json!({
                            "available": devs.iter().any(|d| d.supports_selfware_compute(false)),
                            "devices": devs,
                        }),
                        VulkanProbeStatus::Unavailable(reason) => json!({
                            "available": false,
                            "reason": reason,
                        }),
                    })
                } else {
                    None
                };
                Ok(json!({
                    "ok": true,
                    "tool": tool,
                    "inference_mode": route_outcome.telemetry.inference_mode,
                    "command": route_outcome.command,
                    "router_telemetry": route_outcome.telemetry,
                    "profile": state.device_profile,
                    "hardware": hw,
                    "vulkan_gpu": vulkan,
                }))
            }
            MobileToolName::DiagnoseEnvironment => {
                let scope = args.get("scope").and_then(Value::as_str).unwrap_or("all");
                Ok(json!({
                    "ok": true,
                    "tool": tool,
                    "inference_mode": route_outcome.telemetry.inference_mode,
                    "command": route_outcome.command,
                    "router_telemetry": route_outcome.telemetry,
                    "scope": scope,
                    "airgapped": state.ledger.is_airgapped(),
                    "app_in_foreground": state.app_in_foreground,
                    "thermal_state": state.device_profile.thermal_state,
                    "available_ram_mb": state.device_profile.available_ram_mb,
                    "verified_models": state.ledger.verified_models,
                    "installed_micro_apps": existing_ids.len(),
                }))
            }
            MobileToolName::DiagnoseEndpoint => {
                let endpoint = args
                    .get("endpoint_url")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("");
                if !endpoint.is_empty() {
                    if let Some(reason) = check_ssrf_metadata_url(endpoint) {
                        return Ok(json!({
                            "ok": false,
                            "tool": tool,
                            "inference_mode": route_outcome.telemetry.inference_mode,
                            "command": route_outcome.command,
                            "router_telemetry": route_outcome.telemetry,
                            "error": reason,
                            "ledger": state.ledger,
                        }));
                    }
                    if let Err(err) = state
                        .ledger
                        .authorize_network_egress(endpoint, EgressPurpose::Inference)
                    {
                        return Ok(json!({
                            "ok": false,
                            "tool": tool,
                            "inference_mode": route_outcome.telemetry.inference_mode,
                            "command": route_outcome.command,
                            "router_telemetry": route_outcome.telemetry,
                            "error": err.to_string(),
                            "ledger": state.ledger,
                        }));
                    }
                }
                Ok(json!({
                    "ok": true,
                    "tool": tool,
                    "inference_mode": route_outcome.telemetry.inference_mode,
                    "command": route_outcome.command,
                    "router_telemetry": route_outcome.telemetry,
                    "endpoint_url": if endpoint.is_empty() { Value::Null } else { json!(endpoint) },
                    "error_hint": args.get("error_hint").cloned().unwrap_or(Value::Null),
                    "privacy_mode": state.ledger.privacy_mode,
                    "airgapped": state.ledger.is_airgapped(),
                }))
            }
            MobileToolName::RecommendModel => {
                let mut profile = state.device_profile.clone();
                if let Some(ram_mb) = args.get("ram_mb").and_then(Value::as_u64) {
                    profile.available_ram_mb = ram_mb;
                }
                let plan = plan_mobile_runtime(&profile);
                Ok(json!({
                    "ok": true,
                    "tool": tool,
                    "inference_mode": route_outcome.telemetry.inference_mode,
                    "command": route_outcome.command,
                    "router_telemetry": route_outcome.telemetry,
                    "plan": plan,
                }))
            }
            MobileToolName::ConfigureRecommended => {
                let kv = args
                    .get("kv_precision")
                    .and_then(Value::as_str)
                    .unwrap_or("rotated_q4_0");
                let apply = args.get("apply").and_then(Value::as_bool).unwrap_or(false);
                if apply {
                    if let Some(ctx_override) = match state.device_profile.thermal_state {
                        ThermalState::Critical => Some(2_048usize),
                        ThermalState::Serious => {
                            Some((state.runtime_plan.max_context_tokens / 2).max(4_096))
                        }
                        _ => None,
                    } {
                        state.neural.set_builder_max_context(ctx_override);
                    }
                }
                Ok(json!({
                    "ok": true,
                    "tool": tool,
                    "inference_mode": route_outcome.telemetry.inference_mode,
                    "command": route_outcome.command,
                    "router_telemetry": route_outcome.telemetry,
                    "applied": apply,
                    "kv_precision": kv,
                    "router_kv_precision": "q8_0",
                    "plan": state.runtime_plan,
                }))
            }
            MobileToolName::RepairPlan => {
                if let Some(url) = args.get("endpoint_url").and_then(Value::as_str) {
                    if let Some(reason) = check_ssrf_metadata_url(url) {
                        return Ok(json!({
                            "ok": false,
                            "tool": tool,
                            "inference_mode": route_outcome.telemetry.inference_mode,
                            "command": route_outcome.command,
                            "router_telemetry": route_outcome.telemetry,
                            "error": reason,
                        }));
                    }
                }
                let mut steps = Vec::new();
                if state.device_profile.thermal_state == ThermalState::Critical {
                    steps.push("Device thermal state is Critical: remain on tier1_router_only until cooled.".to_string());
                }
                if !state.app_in_foreground {
                    steps.push("App is backgrounded: resume foreground before Metal/Vulkan or peripheral access.".to_string());
                }
                if state.ledger.is_airgapped() {
                    steps.push("Privacy mode is sovereign_device_only: enable AllowPrivateLanPairing before LAN endpoint access.".to_string());
                }
                if steps.is_empty() {
                    steps.push("Mobile runtime healthy: verify pinned GGUF SHA-256 digests and active tier.".to_string());
                }
                Ok(json!({
                    "ok": true,
                    "tool": tool,
                    "inference_mode": route_outcome.telemetry.inference_mode,
                    "command": route_outcome.command,
                    "router_telemetry": route_outcome.telemetry,
                    "failure_class": args.get("failure_class").cloned().unwrap_or(Value::Null),
                    "steps": steps,
                }))
            }
            MobileToolName::DiagnoseCompute => {
                let backend_pref = args
                    .get("backend_pref")
                    .and_then(Value::as_str)
                    .unwrap_or("auto");
                Ok(json!({
                    "ok": true,
                    "tool": tool,
                    "inference_mode": route_outcome.telemetry.inference_mode,
                    "command": route_outcome.command,
                    "router_telemetry": route_outcome.telemetry,
                    "backend_pref": backend_pref,
                    "recommended_backend": state.runtime_plan.backend,
                    "has_metal": state.device_profile.has_metal,
                    "has_vulkan": state.device_profile.has_vulkan,
                    "gpu_backgrounded": state.neural.is_backgrounded(),
                }))
            }
            MobileToolName::DownloadModel => {
                let slug = args.get("model_slug").and_then(Value::as_str).unwrap_or("");
                if is_desktop_only_model(slug) {
                    return Ok(json!({
                        "ok": false,
                        "tool": tool,
                        "inference_mode": route_outcome.telemetry.inference_mode,
                        "command": route_outcome.command,
                        "router_telemetry": route_outcome.telemetry,
                        "error": format!("desktop-only model '{slug}' cannot be downloaded for on-device mobile execution"),
                    }));
                }
                let Some(spec) = find_pinned_model(slug) else {
                    return Ok(json!({
                        "ok": false,
                        "tool": tool,
                        "inference_mode": route_outcome.telemetry.inference_mode,
                        "command": route_outcome.command,
                        "router_telemetry": route_outcome.telemetry,
                        "error": format!("unknown pinned model slug '{slug}'"),
                    }));
                };
                match state
                    .ledger
                    .authorize_network_egress(spec.url, EgressPurpose::VerifiedModelDownload)
                {
                    Ok(()) => Ok(json!({
                        "ok": true,
                        "tool": tool,
                        "inference_mode": route_outcome.telemetry.inference_mode,
                        "command": route_outcome.command,
                        "router_telemetry": route_outcome.telemetry,
                        "model_id": spec.model_id,
                        "quant_format": spec.quant_format,
                        "url": spec.url,
                        "sha256": spec.sha256,
                        "size_bytes": spec.size_bytes,
                        "downloaded": false,
                        "status": "pinned_download_authorized_host_fetch_required",
                    })),
                    Err(err) => Ok(json!({
                        "ok": false,
                        "tool": tool,
                        "inference_mode": route_outcome.telemetry.inference_mode,
                        "command": route_outcome.command,
                        "router_telemetry": route_outcome.telemetry,
                        "error": err.to_string(),
                        "ledger": state.ledger,
                    })),
                }
            }
            MobileToolName::SwitchModel => {
                let slug = args.get("model_slug").and_then(Value::as_str).unwrap_or("");
                let device = state.device_profile.clone();
                let MobileRuntimeState {
                    ref mut neural,
                    ref mut ledger,
                    ref mut active_tier,
                    ref mut active_model_loaded,
                    ..
                } = *state;
                match neural.switch_model_tier_by_name(slug, &device, ledger) {
                    Ok(switch_report) => {
                        *active_tier = switch_report.active_tier;
                        *active_model_loaded =
                            switch_report.router_loaded || switch_report.builder_loaded;
                        Ok(json!({
                            "ok": true,
                            "tool": tool,
                            "inference_mode": route_outcome.telemetry.inference_mode,
                            "command": route_outcome.command,
                            "router_telemetry": route_outcome.telemetry,
                            "switch_report": switch_report,
                            "active_tier": state.active_tier,
                            "neural": neural_runtime_status_json(&state.neural),
                        }))
                    }
                    Err(err) => Ok(json!({
                        "ok": false,
                        "tool": tool,
                        "inference_mode": route_outcome.telemetry.inference_mode,
                        "command": route_outcome.command,
                        "router_telemetry": route_outcome.telemetry,
                        "error": err.to_string(),
                        "active_tier": state.active_tier,
                        "ledger": state.ledger,
                    })),
                }
            }
            MobileToolName::CleanModelCache => {
                let target = args
                    .get("target")
                    .and_then(Value::as_str)
                    .unwrap_or("unused");
                let active_router = state.neural.router_model_id().map(str::to_string);
                let active_builder = state.neural.builder_model_id().map(str::to_string);
                let matches_active = clean_model_target_matches_active(
                    target,
                    active_router.as_deref(),
                    active_builder.as_deref(),
                );
                if matches_active {
                    return Ok(json!({
                        "ok": false,
                        "tool": tool,
                        "inference_mode": route_outcome.telemetry.inference_mode,
                        "command": route_outcome.command,
                        "router_telemetry": route_outcome.telemetry,
                        "error": format!("refused to clean [ACTIVE] model '{target}'"),
                        "protected_active_models": [active_router, active_builder],
                    }));
                }
                Ok(json!({
                    "ok": true,
                    "tool": tool,
                    "inference_mode": route_outcome.telemetry.inference_mode,
                    "command": route_outcome.command,
                    "router_telemetry": route_outcome.telemetry,
                    "target": target,
                    "protected_active_models": [active_router, active_builder],
                }))
            }
            MobileToolName::SetupInference => {
                if let Some(ctx) = args.get("ctx_size").and_then(Value::as_u64) {
                    state.neural.set_builder_max_context(ctx as usize);
                }
                Ok(json!({
                    "ok": true,
                    "tool": tool,
                    "inference_mode": route_outcome.telemetry.inference_mode,
                    "command": route_outcome.command,
                    "router_telemetry": route_outcome.telemetry,
                    "backend": args.get("backend").cloned().unwrap_or(json!("auto")),
                    "kv_precision": args.get("kv_precision").cloned().unwrap_or(json!("rotated_q4_0")),
                    "router_kv_precision": "q8_0",
                    "builder_max_context": state.neural.builder_max_context(),
                    "neural": neural_runtime_status_json(&state.neural),
                }))
            }
            MobileToolName::RequestForegroundConsent => {
                let interface_name = args
                    .get("interface_name")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let reason = args.get("reason").and_then(Value::as_str).unwrap_or("");
                let user_confirmed = args.get("user_confirmed").and_then(Value::as_bool);
                let foreground = state.app_in_foreground;
                match state.ledger.request_foreground_consent(
                    interface_name,
                    reason,
                    foreground,
                    user_confirmed,
                ) {
                    Ok(granted) => Ok(json!({
                        "ok": true,
                        "tool": tool,
                        "inference_mode": route_outcome.telemetry.inference_mode,
                        "command": route_outcome.command,
                        "router_telemetry": route_outcome.telemetry,
                        "interface_name": interface_name,
                        "granted": granted,
                        "app_in_foreground": foreground,
                        "ledger": state.ledger,
                    })),
                    Err(err) => Ok(json!({
                        "ok": false,
                        "tool": tool,
                        "inference_mode": route_outcome.telemetry.inference_mode,
                        "command": route_outcome.command,
                        "router_telemetry": route_outcome.telemetry,
                        "interface_name": interface_name,
                        "granted": false,
                        "app_in_foreground": foreground,
                        "error": err.to_string(),
                        "ledger": state.ledger,
                    })),
                }
            }
        }
    })
}

/// Dispatch a declarative UI or workflow action (`ActionDispatchRequest` JSON)
/// against an installed Micro-App's encrypted `data.enc`, enforcing SWL guardrails
/// before mutation and returning fresh [`crate::runtime::RenderedAppState`], optional `spoken_reply`,
/// and optional sandboxed `export_path`.
///
/// # Safety
/// - `handle` must be a valid pointer returned by [`sw_mobile_init`] (or `NULL`).
/// - `app_id_utf8` and `action_payload_json_utf8` must be valid NUL-terminated UTF-8 C strings.
/// - Caller must free the returned string via [`sw_mobile_free_string`].
#[no_mangle]
pub unsafe extern "C" fn sw_mobile_dispatch_action(
    handle: *mut SwMobileHandle,
    app_id_utf8: *const c_char,
    action_payload_json_utf8: *const c_char,
) -> *mut c_char {
    json_ffi_boundary(|| {
        let state = lock_handle(handle)?;
        let app_id = read_c_str(app_id_utf8)?;
        validate_app_id(app_id).map_err(|e| e.to_string())?;
        let payload_str = read_c_str(action_payload_json_utf8)?;
        let req: ActionDispatchRequest = serde_json::from_str(payload_str)
            .map_err(|e| format!("invalid action payload JSON: {e}"))?;
        for (k, v) in &req.inputs {
            screen_text_input(k)?;
            screen_json_input(v)?;
        }
        let bundle = state.vault.load_bundle(app_id).map_err(|e| e.to_string())?;
        let result = execute_action(&state.vault, &bundle, &req).map_err(|e| e.to_string())?;
        Ok(json!({
            "ok": true,
            "result": result,
            "rendered_state": result.rendered_state,
            "spoken_reply": result.spoken_reply,
            "export_path": result.export_path,
        }))
    })
}

/// Build a new declarative Micro-App or edit an existing one (creating an immutable
/// pre-mutation rollback snapshot), with optional streaming token callbacks.
///
/// - Pass `target_app_id_utf8 = NULL` (or `""`) to create a new Micro-App.
/// - Pass `neural_bundle_json_utf8 = NULL` (or `""`) to use on-device synthesis (live
///   LFM3-1.7B when loaded, else deterministic fallback), or pass raw JSON emitted by
///   on-device LFM3-1.7B GGUF for strict validation + persistence.
/// - Pass `on_token = NULL` to disable streaming callbacks.
///
/// # Safety
/// - `handle` must be a valid pointer returned by [`sw_mobile_init`] (or `NULL`).
/// - Non-null string pointers must be valid NUL-terminated UTF-8 C strings.
/// - If `on_token` is non-null, it must be safe to invoke synchronously on the calling
///   thread with a temporary NUL-terminated UTF-8 `const char *` and `user_data`.
/// - Caller must free the returned string via [`sw_mobile_free_string`].
#[no_mangle]
pub unsafe extern "C" fn sw_mobile_build_or_edit_micro_app(
    handle: *mut SwMobileHandle,
    prompt_utf8: *const c_char,
    target_app_id_utf8: *const c_char,
    neural_bundle_json_utf8: *const c_char,
    on_token: SwMobileTokenCallback,
    user_data: *mut c_void,
) -> *mut c_char {
    json_ffi_boundary(|| {
        let mut state = lock_handle(handle)?;
        let prompt = read_c_str(prompt_utf8)?;
        let target_app_id = read_optional_c_str(target_app_id_utf8)?;
        let neural_override = read_optional_c_str(neural_bundle_json_utf8)?;

        if prompt.trim().is_empty() && neural_override.is_none() {
            return Err("prompt or neural_bundle_json_utf8 must be provided".to_string());
        }

        let (bundle, inference_mode, builder_telemetry) =
            if neural_override.is_none() && state.neural.has_builder() {
                let existing = match target_app_id {
                    Some(id) => {
                        validate_app_id(id).map_err(|e| e.to_string())?;
                        Some(state.vault.load_bundle(id).map_err(|e| e.to_string())?)
                    }
                    None => None,
                };
                let (b, telemetry) = synthesize_and_persist_via_runtime(
                    &mut state,
                    prompt,
                    existing.as_ref(),
                    on_token,
                    user_data,
                )?;
                let mode = telemetry.inference_mode;
                (b, mode, Some(telemetry))
            } else {
                let mut callback_adapter = |chunk: &str| {
                    invoke_token_cb(on_token, user_data, chunk);
                };
                let privacy_mode = state.ledger.privacy_mode;
                let b = build_or_edit_with_rollback(
                    &state.vault,
                    privacy_mode,
                    prompt,
                    target_app_id,
                    neural_override,
                    on_token.map(|_| &mut callback_adapter as &mut dyn FnMut(&str)),
                )
                .map_err(|e| e.to_string())?;
                (b, InferenceMode::DeterministicFallback, None)
            };

        state.kv_cache_warm = true;
        let envelope = state
            .vault
            .load_bundle_envelope(&bundle.id)
            .map_err(|e| e.to_string())?;
        let data = state
            .vault
            .load_data(&bundle.id)
            .map_err(|e| e.to_string())?;
        let snapshot_versions = state
            .vault
            .list_snapshot_versions(&bundle.id)
            .map_err(|e| e.to_string())?;
        let rendered_state = render_app_state(&envelope.bundle, &data, None, None);

        Ok(json!({
            "ok": true,
            "inference_mode": inference_mode,
            "builder_telemetry": builder_telemetry,
            "bundle": envelope.bundle,
            "manifest_swl": envelope.manifest_swl,
            "snapshot_versions": snapshot_versions,
            "rendered_state": rendered_state
        }))
    })
}

/// List all Micro-Apps persisted in the encrypted vault as JSON.
///
/// # Safety
/// - `handle` must be a valid pointer returned by [`sw_mobile_init`] (or `NULL`).
/// - Caller must free the returned string via [`sw_mobile_free_string`].
#[no_mangle]
pub unsafe extern "C" fn sw_mobile_list_micro_apps_json(
    handle: *mut SwMobileHandle,
) -> *mut c_char {
    json_ffi_boundary(|| {
        let state = lock_handle(handle)?;
        let apps = state.vault.list_summaries().map_err(|e| e.to_string())?;
        Ok(json!({
            "ok": true,
            "apps": apps
        }))
    })
}

/// Decrypt and retrieve a single Micro-App bundle, its `manifest.swl`, private `data.enc`,
/// available rollback snapshot versions, and freshly resolved `rendered_state` as JSON.
///
/// # Safety
/// - `handle` must be a valid pointer returned by [`sw_mobile_init`] (or `NULL`).
/// - `app_id_utf8` must be a valid NUL-terminated UTF-8 C string (or `NULL`).
/// - Caller must free the returned string via [`sw_mobile_free_string`].
#[no_mangle]
pub unsafe extern "C" fn sw_mobile_get_micro_app_json(
    handle: *mut SwMobileHandle,
    app_id_utf8: *const c_char,
) -> *mut c_char {
    json_ffi_boundary(|| {
        let state = lock_handle(handle)?;
        let app_id = read_c_str(app_id_utf8)?;
        validate_app_id(app_id).map_err(|e| e.to_string())?;
        let envelope = state
            .vault
            .load_bundle_envelope(app_id)
            .map_err(|e| e.to_string())?;
        let data = state.vault.load_data(app_id).map_err(|e| e.to_string())?;
        let snapshot_versions = state
            .vault
            .list_snapshot_versions(app_id)
            .map_err(|e| e.to_string())?;
        let rendered_state = render_app_state(&envelope.bundle, &data, None, None);
        Ok(json!({
            "ok": true,
            "bundle": envelope.bundle,
            "manifest_swl": envelope.manifest_swl,
            "data": data,
            "snapshot_versions": snapshot_versions,
            "rendered_state": rendered_state
        }))
    })
}

/// Atomically roll back a Micro-App to its previous snapshot (`target_version == 0`)
/// or to a specific immutable snapshot version (`target_version > 0`).
///
/// # Safety
/// - `handle` must be a valid pointer returned by [`sw_mobile_init`] (or `NULL`).
/// - `app_id_utf8` must be a valid NUL-terminated UTF-8 C string (or `NULL`).
/// - Caller must free the returned string via [`sw_mobile_free_string`].
#[no_mangle]
pub unsafe extern "C" fn sw_mobile_rollback_micro_app(
    handle: *mut SwMobileHandle,
    app_id_utf8: *const c_char,
    target_version: u64,
) -> *mut c_char {
    json_ffi_boundary(|| {
        let state = lock_handle(handle)?;
        let app_id = read_c_str(app_id_utf8)?;
        validate_app_id(app_id).map_err(|e| e.to_string())?;
        let restored = if target_version == 0 {
            state
                .vault
                .rollback_latest(app_id)
                .map_err(|e| e.to_string())?
        } else {
            state
                .vault
                .rollback_to_version(app_id, target_version)
                .map_err(|e| e.to_string())?
        };
        let data = state.vault.load_data(app_id).map_err(|e| e.to_string())?;
        let snapshot_versions = state
            .vault
            .list_snapshot_versions(app_id)
            .map_err(|e| e.to_string())?;
        let rendered_state = render_app_state(&restored, &data, None, None);
        Ok(json!({
            "ok": true,
            "restored_version": restored.version,
            "bundle": restored,
            "snapshot_versions": snapshot_versions,
            "rendered_state": rendered_state
        }))
    })
}

/// Retrieve the live Sovereign Air-Gap [`PrivacyLedger`] as JSON.
///
/// # Safety
/// - `handle` must be a valid pointer returned by [`sw_mobile_init`] (or `NULL`).
/// - Caller must free the returned string via [`sw_mobile_free_string`].
#[no_mangle]
pub unsafe extern "C" fn sw_mobile_privacy_ledger_json(handle: *mut SwMobileHandle) -> *mut c_char {
    json_ffi_boundary(|| {
        let state = lock_handle(handle)?;
        Ok(json!({
            "ok": true,
            "airgapped": state.ledger.is_airgapped(),
            "ledger": state.ledger
        }))
    })
}

/// Notify the mobile core of an OS lifecycle transition:
/// - `0 = Foreground` (resumes Metal GPU via `gpu_metal::resume_gpu_from_background`)
/// - `1 = Background` (pauses Metal GPU + `advise_release_weight_pages()`)
/// - `2 = MemoryWarning` (evicts LFM3-1.7B builder + resets FunctionGemma KV cache)
/// - `3 = ThermalChange` (throttles context/threads; evicts builder on `Critical`)
///
/// Returns `0` on success, `-1` on null handle, invalid event code, or internal error.
///
/// # Safety
/// - `handle` must be either `NULL` or a valid pointer returned by [`sw_mobile_init`].
#[no_mangle]
pub unsafe extern "C" fn sw_mobile_on_lifecycle_event(
    handle: *mut SwMobileHandle,
    event_code: u32,
) -> i32 {
    let result = catch_unwind(AssertUnwindSafe(|| {
        let Some(event) = LifecycleEvent::from_ffi_code(event_code) else {
            return -1;
        };
        let Ok(mut state) = lock_handle(handle) else {
            return -1;
        };

        state.last_event = event;
        match event {
            LifecycleEvent::Foreground => {
                state.app_in_foreground = true;
                let _ = state.neural.on_foreground();
                state.active_model_loaded =
                    state.neural.is_router_loaded() || state.neural.is_builder_loaded();
                let refreshed = probe_host_device_profile(state.ledger.privacy_mode);
                state.device_profile.available_ram_mb = refreshed.available_ram_mb;
                if state.device_profile.thermal_state == ThermalState::Fair {
                    state.device_profile.thermal_state = ThermalState::Nominal;
                }
            }
            LifecycleEvent::Background => {
                state.app_in_foreground = false;
                let _ = state.neural.on_background();
                state.kv_cache_warm = false;
            }
            LifecycleEvent::MemoryWarning => {
                let _ = state.neural.on_memory_warning();
                state.active_tier = ModelTier::Tier1RouterOnly;
                state.kv_cache_warm = false;
                state.active_model_loaded = false;
                state.device_profile.available_ram_mb =
                    state.device_profile.available_ram_mb.min(1_536);
            }
            LifecycleEvent::ThermalChange => {
                state.device_profile.thermal_state = match state.device_profile.thermal_state {
                    ThermalState::Nominal | ThermalState::Fair => ThermalState::Serious,
                    ThermalState::Serious | ThermalState::Critical => ThermalState::Critical,
                };
                let thermal = state.device_profile.thermal_state;
                let _ = state.neural.on_thermal_change(thermal);
                state.active_tier = state.neural.active_tier();
                if state.device_profile.thermal_state == ThermalState::Critical {
                    state.kv_cache_warm = false;
                    state.active_model_loaded = false;
                }
            }
        }
        state.runtime_plan = plan_mobile_runtime(&state.device_profile);
        0
    }));

    result.unwrap_or(-1)
}

/// Predict ultra-low-latency next-step Micro-App chips and an immediate natural
/// voice acknowledgment using the encoder-only JEPA predictor (`0` decode tokens,
/// `< 128 KiB` weights, sub-millisecond forward pass).
///
/// # Safety
/// - `handle` must be a valid pointer returned by [`sw_mobile_init`] (or `NULL`).
/// - `transcript_utf8` may be `NULL` or a valid NUL-terminated UTF-8 string.
/// - `active_app_id_utf8` may be `NULL`/empty or a valid installed Micro-App ID.
/// - Caller must free the returned string via [`sw_mobile_free_string`].
#[no_mangle]
pub unsafe extern "C" fn sw_mobile_jepa_suggest_next_steps(
    handle: *mut SwMobileHandle,
    transcript_utf8: *const c_char,
    active_app_id_utf8: *const c_char,
    top_k: u32,
) -> *mut c_char {
    json_ffi_boundary(|| {
        let state = lock_handle(handle)?;
        let transcript = if transcript_utf8.is_null() {
            ""
        } else {
            read_c_str(transcript_utf8)?
        };
        let active_id = read_optional_c_str(active_app_id_utf8)?;
        let mut active_bundle: Option<MicroAppBundle> = None;
        let mut record_count: usize = 0;

        if let Some(app_id) = active_id {
            validate_app_id(app_id).map_err(|e| e.to_string())?;
            if let Ok(bundle) = state.vault.load_bundle(app_id) {
                active_bundle = Some(bundle);
            }
            if let Ok(data) = state.vault.load_data(app_id) {
                record_count = data.records.values().map(Vec::len).sum();
            }
        }

        let k = if top_k == 0 { 4 } else { top_k as usize };
        let report = JepaNextStepPredictor::global().predict_for_bundle(
            transcript,
            active_bundle.as_ref(),
            record_count,
            None,
            k,
        );
        Ok(json!({
            "ok": true,
            "report": report
        }))
    })
}

/// Free a UTF-8 C string previously returned by any `sw_mobile_*` JSON function.
///
/// Safe to call with `NULL` (no-op).
///
/// # Safety
/// - `ptr` must be `NULL` or a pointer previously returned by this library and not yet freed.
#[no_mangle]
pub unsafe extern "C" fn sw_mobile_free_string(ptr: *mut c_char) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if !ptr.is_null() {
            // SAFETY: `ptr` was created via `CString::into_raw` by this library.
            unsafe {
                let _ = CString::from_raw(ptr);
            }
        }
    }));
}

/// Destroy a [`SwMobileHandle`] and zeroize its in-memory 32-byte encryption key.
///
/// Safe to call with `NULL` (no-op).
///
/// # Safety
/// - `handle` must be `NULL` or a valid pointer returned by [`sw_mobile_init`] and not yet
///   destroyed.
#[no_mangle]
pub unsafe extern "C" fn sw_mobile_destroy(handle: *mut SwMobileHandle) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if !handle.is_null() {
            // SAFETY: `handle` was created via `Box::into_raw` in `sw_mobile_init`.
            unsafe {
                let _ = Box::from_raw(handle);
            }
        }
    }));
}

fn synthesize_and_persist_via_runtime(
    state: &mut MobileRuntimeState,
    prompt: &str,
    existing: Option<&MicroAppBundle>,
    on_token: SwMobileTokenCallback,
    user_data: *mut c_void,
) -> Result<(MicroAppBundle, NeuralTelemetry), String> {
    let privacy_mode = state.ledger.privacy_mode;
    if state.neural.has_builder() {
        match state
            .neural
            .synthesize_micro_app_with_lfm3(prompt, existing, |chunk| {
                invoke_token_cb(on_token, user_data, chunk)
            }) {
            Ok(outcome) => {
                let persisted = state
                    .vault
                    .put_or_upgrade_bundle(outcome.bundle, privacy_mode)
                    .map_err(|e| e.to_string())?;
                state.kv_cache_warm = true;
                return Ok((persisted, outcome.telemetry));
            }
            Err(err) => {
                let mut cb = |chunk: &str| invoke_token_cb(on_token, user_data, chunk);
                let target_id = existing.map(|b| b.id.as_str());
                let bundle = build_or_edit_with_rollback_or_upgrade(
                    &state.vault,
                    privacy_mode,
                    prompt,
                    target_id,
                    on_token.map(|_| &mut cb as &mut dyn FnMut(&str)),
                )?;
                let telemetry = match err {
                    NeuralError::ValidationFailed { telemetry, .. } => *telemetry,
                    other => NeuralTelemetry {
                        inference_mode: InferenceMode::DeterministicFallback,
                        model_id: "deterministic-local-builder".to_string(),
                        compute_backend: "deterministic".to_string(),
                        kv_precision: "none".to_string(),
                        prompt_tokens: 0,
                        reused_prefix_tokens: 0,
                        generated_tokens: 0,
                        prefill_ms: 0.0,
                        decode_ms: 0.0,
                        prompt_tps: 0.0,
                        decode_tps: 0.0,
                        repair_attempts: 0,
                        fallback_reason: Some(other.to_string()),
                    },
                };
                return Ok((bundle, telemetry));
            }
        }
    }

    let mut cb = |chunk: &str| invoke_token_cb(on_token, user_data, chunk);
    let target_id = existing.map(|b| b.id.as_str());
    let bundle = build_or_edit_with_rollback_or_upgrade(
        &state.vault,
        privacy_mode,
        prompt,
        target_id,
        on_token.map(|_| &mut cb as &mut dyn FnMut(&str)),
    )?;
    let telemetry = NeuralTelemetry {
        inference_mode: InferenceMode::DeterministicFallback,
        model_id: "deterministic-local-builder".to_string(),
        compute_backend: "deterministic".to_string(),
        kv_precision: "none".to_string(),
        prompt_tokens: 0,
        reused_prefix_tokens: 0,
        generated_tokens: 0,
        prefill_ms: 0.0,
        decode_ms: 0.0,
        prompt_tps: 0.0,
        decode_tps: 0.0,
        repair_attempts: 0,
        fallback_reason: Some("LFM3-1.7B GGUF weights not loaded".to_string()),
    };
    Ok((bundle, telemetry))
}

fn build_or_edit_with_rollback_or_upgrade(
    vault: &EncryptedVault,
    privacy_mode: PrivacyMode,
    prompt: &str,
    target_id: Option<&str>,
    on_token: Option<&mut dyn FnMut(&str)>,
) -> Result<MicroAppBundle, String> {
    if target_id.is_some() {
        return build_or_edit_with_rollback(vault, privacy_mode, prompt, target_id, None, on_token)
            .map_err(|e| e.to_string());
    }
    let synthesized = crate::voice_router::synthesize_micro_app(
        prompt,
        None,
        crate::voice_router::TIER2_BUILDER_MODEL_ID,
    );
    if let Some(cb) = on_token {
        cb("{\"status\":\"synthesizing\"}\n");
        if let Ok(serialized) = serde_json::to_string(&synthesized) {
            cb(&serialized);
        }
    }
    vault
        .put_or_upgrade_bundle(synthesized, privacy_mode)
        .map_err(|e| e.to_string())
}

fn resolve_existing_app_id(
    candidate: Option<&str>,
    active_app_id: Option<&str>,
    existing_ids: &[String],
) -> Option<String> {
    if let Some(c) = candidate.map(str::trim).filter(|s| !s.is_empty()) {
        if existing_ids.iter().any(|id| id == c) {
            return Some(c.to_string());
        }
    }
    if let Some(active) = active_app_id {
        if existing_ids.iter().any(|id| id == active) {
            return Some(active.to_string());
        }
    }
    existing_ids.first().cloned()
}

fn resolve_bundle_action_id(bundle: &MicroAppBundle, requested: &str) -> String {
    if bundle
        .swl_workflow
        .actions
        .iter()
        .any(|a| a.id() == requested)
    {
        return requested.to_string();
    }
    let lower = requested.to_ascii_lowercase();
    if lower.contains("export") {
        if let Some(a) = bundle
            .swl_workflow
            .actions
            .iter()
            .find(|a| matches!(a, SwlAction::ExportLocalFile { .. }))
        {
            return a.id().to_string();
        }
    } else if lower.contains("summary") || lower.contains("compute") {
        if let Some(a) = bundle
            .swl_workflow
            .actions
            .iter()
            .find(|a| matches!(a, SwlAction::ComputeSummary { .. }))
        {
            return a.id().to_string();
        }
    } else if lower.contains("toggle") {
        if let Some(a) = bundle
            .swl_workflow
            .actions
            .iter()
            .find(|a| matches!(a, SwlAction::ToggleRecordField { .. }))
        {
            return a.id().to_string();
        }
    } else if lower.contains("delete") {
        if let Some(a) = bundle
            .swl_workflow
            .actions
            .iter()
            .find(|a| matches!(a, SwlAction::DeleteRecord { .. }))
        {
            return a.id().to_string();
        }
    } else if let Some(a) = bundle
        .swl_workflow
        .actions
        .iter()
        .find(|a| matches!(a, SwlAction::AppendRecord { .. }))
    {
        return a.id().to_string();
    }
    requested.to_string()
}

fn invoke_token_cb(on_token: SwMobileTokenCallback, user_data: *mut c_void, chunk: &str) {
    if let Some(cb) = on_token {
        let sanitized = chunk.replace('\0', "");
        if let Ok(cstr) = CString::new(sanitized) {
            // SAFETY: Caller guarantees `cb` is valid for synchronous invocation
            // with a valid NUL-terminated UTF-8 pointer and `user_data`.
            unsafe {
                cb(cstr.as_ptr(), user_data);
            }
        }
    }
}

fn lock_handle<'a>(
    handle: *mut SwMobileHandle,
) -> Result<std::sync::MutexGuard<'a, MobileRuntimeState>, String> {
    if handle.is_null() {
        return Err("null SwMobileHandle".to_string());
    }
    // SAFETY: Caller contract ensures non-null handle is valid until `sw_mobile_destroy`.
    let handle_ref = unsafe { &*handle };
    handle_ref
        .state
        .lock()
        .map_err(|_| "mobile runtime state lock poisoned".to_string())
}

fn read_c_str<'a>(ptr: *const c_char) -> Result<&'a str, String> {
    if ptr.is_null() {
        return Err("null C string pointer".to_string());
    }
    // SAFETY: Caller guarantees valid NUL-terminated C string.
    let cstr = unsafe { CStr::from_ptr(ptr) };
    cstr.to_str()
        .map_err(|_| "invalid UTF-8 in C string argument".to_string())
}

fn read_optional_c_str<'a>(ptr: *const c_char) -> Result<Option<&'a str>, String> {
    if ptr.is_null() {
        return Ok(None);
    }
    let s = read_c_str(ptr)?;
    if s.trim().is_empty() {
        Ok(None)
    } else {
        Ok(Some(s))
    }
}

fn json_ffi_boundary<F>(f: F) -> *mut c_char
where
    F: FnOnce() -> Result<Value, String>,
{
    let outcome = catch_unwind(AssertUnwindSafe(f));
    let payload = match outcome {
        Ok(Ok(val)) => val,
        Ok(Err(msg)) => json!({ "ok": false, "error": msg }),
        Err(_) => json!({ "ok": false, "error": "internal panic caught at FFI boundary" }),
    };
    into_c_json(payload)
}

fn into_c_json(value: Value) -> *mut c_char {
    let serialized = serde_json::to_string(&value)
        .unwrap_or_else(|_| "{\"ok\":false,\"error\":\"json serialization failure\"}".to_string())
        .replace('\0', "");
    match CString::new(serialized) {
        Ok(cstr) => cstr.into_raw(),
        Err(_) => CString::new("{\"ok\":false,\"error\":\"cstr encoding failure\"}")
            .map(CString::into_raw)
            .unwrap_or(ptr::null_mut()),
    }
}

fn screen_text_input(text: &str) -> Result<(), String> {
    if contains_disallowed_secret_or_config_export(text) {
        return Err(
            "blocked disallowed raw secret, seed, or fabricated config payload".to_string(),
        );
    }
    if let Some(reason) = scan_json_value_for_ssrf_metadata(&Value::String(text.to_string())) {
        return Err(reason);
    }
    Ok(())
}

fn screen_json_input(val: &Value) -> Result<(), String> {
    if let Some(reason) = scan_json_value_for_ssrf_metadata(val) {
        return Err(reason);
    }
    match val {
        Value::String(s) => {
            if contains_disallowed_secret_or_config_export(s) {
                return Err(
                    "blocked disallowed raw secret, seed, or fabricated config payload".to_string(),
                );
            }
        }
        Value::Array(arr) => {
            for item in arr {
                screen_json_input(item)?;
            }
        }
        Value::Object(map) => {
            for (k, v) in map {
                screen_text_input(k)?;
                screen_json_input(v)?;
            }
        }
        _ => {}
    }
    Ok(())
}

pub(crate) fn clean_model_target_matches_active(
    target: &str,
    active_router: Option<&str>,
    active_builder: Option<&str>,
) -> bool {
    let selector = target.trim().to_ascii_lowercase();
    if selector.is_empty() || selector == "unused" || selector == "logs" {
        return false;
    }
    let has_active_router = active_router.is_some_and(|s| !s.trim().is_empty());
    let has_active_builder = active_builder.is_some_and(|s| !s.trim().is_empty());
    if selector == "all" {
        return has_active_router || has_active_builder;
    }
    let resolved_target = find_pinned_model(&selector);
    let matches_one = |active: Option<&str>| -> bool {
        let Some(act) = active.map(str::trim).filter(|s| !s.is_empty()) else {
            return false;
        };
        if act.eq_ignore_ascii_case(&selector) {
            return true;
        }
        let resolved_act = find_pinned_model(act);
        match (resolved_target, resolved_act) {
            (Some(t), Some(a)) => t.model_id == a.model_id || t.sha256 == a.sha256,
            _ => false,
        }
    };
    matches_one(active_router) || matches_one(active_builder)
}

#[cfg(test)]
pub(crate) unsafe fn sw_mobile_set_active_models_for_test(
    handle: *mut SwMobileHandle,
    router_model_id: Option<&str>,
    builder_model_id: Option<&str>,
) {
    if let Ok(mut state) = lock_handle(handle) {
        state
            .neural
            .set_active_model_ids_for_test(router_model_id, builder_model_id);
    }
}
