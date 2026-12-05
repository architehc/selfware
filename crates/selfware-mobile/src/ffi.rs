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
use crate::privacy::{EgressPurpose, PrivacyLedger, PrivacyMode};
use crate::runtime::{execute_action, render_app_state, ActionDispatchRequest};
use crate::vault::EncryptedVault;
use crate::voice_router::{
    build_or_edit_with_rollback, functiongemma_tool_request_payload, plan_mobile_runtime,
    probe_host_device_profile, route_voice_intent_deterministic, MobileDeviceProfile,
    MobileRuntimePlan, MobileToolName, ThermalState,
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

/// Snapshot of runtime lifecycle telemetry returned by [`sw_mobile_probe_device_json`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LifecycleSnapshot {
    /// Most recently handled OS lifecycle event.
    pub last_event: LifecycleEvent,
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
            "neural": neural_runtime_status_json(&state.neural),
            "vulkan_gpu": vulkan_gpu,
            "lifecycle": LifecycleSnapshot {
                last_event: state.last_event,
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
            ..
        } = *state;
        let report = neural
            .load_models_from_dir(Path::new(dir_str), ledger, &device)
            .map_err(|e| e.to_string())?;
        *active_model_loaded = report.router_loaded || report.builder_loaded;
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

        match tool {
            MobileToolName::CreateMicroApp => {
                let prompt = args
                    .get("prompt")
                    .and_then(Value::as_str)
                    .filter(|s| s.trim().len() >= transcript.trim().len())
                    .unwrap_or(transcript);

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
                if requested_tier == "tier1_router_only" {
                    let _ = state.neural.on_memory_warning();
                    state.active_model_loaded = state.neural.is_router_loaded();
                }
                Ok(json!({
                    "ok": true,
                    "tool": tool,
                    "inference_mode": route_outcome.telemetry.inference_mode,
                    "command": route_outcome.command,
                    "router_telemetry": route_outcome.telemetry,
                    "requested_tier": requested_tier,
                    "neural": neural_runtime_status_json(&state.neural),
                }))
            }
            MobileToolName::PairLanNode => {
                let endpoint = args
                    .get("endpoint_url")
                    .and_then(Value::as_str)
                    .unwrap_or("");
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
                let _ = state.neural.on_foreground();
                state.active_model_loaded = true;
                let refreshed = probe_host_device_profile(state.ledger.privacy_mode);
                state.device_profile.available_ram_mb = refreshed.available_ram_mb;
                if state.device_profile.thermal_state == ThermalState::Fair {
                    state.device_profile.thermal_state = ThermalState::Nominal;
                }
            }
            LifecycleEvent::Background => {
                let _ = state.neural.on_background();
                state.kv_cache_warm = false;
            }
            LifecycleEvent::MemoryWarning => {
                let _ = state.neural.on_memory_warning();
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
                if state.device_profile.thermal_state == ThermalState::Critical {
                    let _ = state.neural.on_memory_warning();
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
