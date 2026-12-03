//! Crash-Safe C-ABI Bridge for iOS (Swift) and Android (JNI / Kotlin).
//!
//! Every exported `extern "C"` function:
//! - Wraps its body in `std::panic::catch_unwind` (never unwinding across FFI).
//! - Validates null pointers and UTF-8 boundaries cleanly.
//! - Returns heap-allocated NUL-terminated UTF-8 JSON C-strings freed exclusively via
//!   [`sw_mobile_free_string`].
//! - Matches `crates/selfware-mobile/include/selfware_mobile.h` 1:1.

use std::ffi::{c_char, c_void, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::ptr;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use zeroize::Zeroizing;

use crate::micro_app::validate_app_id;
use crate::privacy::{PrivacyLedger, PrivacyMode};
use crate::vault::EncryptedVault;
use crate::voice_router::{
    build_or_edit_with_rollback, functiongemma_tool_request_payload, plan_mobile_runtime,
    probe_host_device_profile, route_voice_intent_deterministic, MobileDeviceProfile,
    MobileRuntimePlan, ThermalState,
};

/// C-ABI callback invoked with UTF-8 token chunks during Micro-App synthesis.
pub type SwMobileTokenCallback = Option<unsafe extern "C" fn(*const c_char, *mut c_void)>;

/// Mobile OS lifecycle event forwarded from Swift `ScenePhase` / Android `Activity` callbacks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LifecycleEvent {
    /// `0` — App entered foreground and is interactive.
    Foreground,
    /// `1` — App moved to background; flush transient KV state.
    Background,
    /// `2` — OS memory pressure warning; unload heavy builder weights and shrink budget.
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

        let handle = Box::new(SwMobileHandle {
            state: Mutex::new(MobileRuntimeState {
                vault,
                ledger,
                device_profile,
                runtime_plan,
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
/// context cap, compute backend, and lifecycle posture as a JSON string.
///
/// # Safety
/// - `handle` must be either `NULL` or a valid pointer returned by [`sw_mobile_init`].
/// - Caller must free the returned string via [`sw_mobile_free_string`].
#[no_mangle]
pub unsafe extern "C" fn sw_mobile_probe_device_json(handle: *mut SwMobileHandle) -> *mut c_char {
    json_ffi_boundary(|| {
        let state = lock_handle(handle)?;
        Ok(json!({
            "ok": true,
            "profile": state.device_profile,
            "plan": state.runtime_plan,
            "lifecycle": LifecycleSnapshot {
                last_event: state.last_event,
                kv_cache_warm: state.kv_cache_warm,
                active_model_loaded: state.active_model_loaded,
            }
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

/// Build a new declarative Micro-App or edit an existing one (creating an immutable
/// pre-mutation rollback snapshot), with optional streaming token callbacks.
///
/// - Pass `target_app_id_utf8 = NULL` (or `""`) to create a new Micro-App.
/// - Pass `neural_bundle_json_utf8 = NULL` (or `""`) to use deterministic local synthesis,
///   or pass raw JSON emitted by on-device LFM3-1.7B GGUF for strict validation + persistence.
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

        let mut callback_adapter = |chunk: &str| {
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
        };

        let privacy_mode = state.ledger.privacy_mode;
        let bundle = build_or_edit_with_rollback(
            &state.vault,
            privacy_mode,
            prompt,
            target_app_id,
            neural_override,
            on_token.map(|_| &mut callback_adapter as &mut dyn FnMut(&str)),
        )
        .map_err(|e| e.to_string())?;

        state.kv_cache_warm = true;
        let envelope = state
            .vault
            .load_bundle_envelope(&bundle.id)
            .map_err(|e| e.to_string())?;
        let snapshot_versions = state
            .vault
            .list_snapshot_versions(&bundle.id)
            .map_err(|e| e.to_string())?;

        Ok(json!({
            "ok": true,
            "bundle": envelope.bundle,
            "manifest_swl": envelope.manifest_swl,
            "snapshot_versions": snapshot_versions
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
/// and available rollback snapshot versions as JSON.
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
        Ok(json!({
            "ok": true,
            "bundle": envelope.bundle,
            "manifest_swl": envelope.manifest_swl,
            "data": data,
            "snapshot_versions": snapshot_versions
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
        let snapshot_versions = state
            .vault
            .list_snapshot_versions(app_id)
            .map_err(|e| e.to_string())?;
        Ok(json!({
            "ok": true,
            "restored_version": restored.version,
            "bundle": restored,
            "snapshot_versions": snapshot_versions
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
/// - `0 = Foreground`
/// - `1 = Background`
/// - `2 = MemoryWarning`
/// - `3 = ThermalChange`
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
                state.active_model_loaded = true;
                let refreshed = probe_host_device_profile(state.ledger.privacy_mode);
                state.device_profile.available_ram_mb = refreshed.available_ram_mb;
                if state.device_profile.thermal_state == ThermalState::Fair {
                    state.device_profile.thermal_state = ThermalState::Nominal;
                }
            }
            LifecycleEvent::Background => {
                state.kv_cache_warm = false;
            }
            LifecycleEvent::MemoryWarning => {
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
