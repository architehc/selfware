//! Crash-Safe C-ABI Bridge for iOS (Swift) and Android (JNI / Kotlin).
//!
//! Every exported `extern "C"` function:
//! - Wraps its body in `std::panic::catch_unwind` (never unwinding across FFI).
//! - Validates null pointers, live handle registration (with retired-shell ABA quarantine),
//!   and UTF-8 boundaries cleanly.
//! - Executes streaming token callbacks (`SwMobileTokenCallback` & `SwMobileTokenCallbackV2`)
//!   **strictly without holding `MutexGuard<MobileRuntimeState>`** (`P0 #1`), preventing
//!   re-entrant deadlocks and UAF when callbacks cancel, query state, or destroy the handle.
//! - Returns heap-allocated NUL-terminated UTF-8 JSON C-strings freed exclusively via
//!   [`sw_mobile_free_string`].
//! - Matches `crates/selfware-mobile/include/selfware_mobile.h` (`26` C99 exports) 1:1.

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::ffi::{c_char, c_void, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, TryLockError};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use zeroize::Zeroizing;

use crate::ed25519_mesh::{
    build_approval_decision_transcript, build_pair_transcript, build_paired_ack_transcript,
    build_poll_approvals_transcript, canonicalize_hardware_key_provenance, ct_eq,
    ed25519_fingerprint_hex, ed25519_public_key, ed25519_sign, ed25519_verify, hex_decode,
    hex_decode_exact, hex_encode, hmac_sha256, p256_normalize_uncompressed_pubkey,
    p256_verify_sha256, totp_6digit, HardwareBiometricAttestationProof, MeshPairingUri,
    BIOMETRIC_ALG_P256_ECDSA_SHA256, DEFAULT_TOTP_STEP_SECS,
};
use crate::engine::{MetalLifecycleGuard, VulkanComputeBackend, VulkanProbeStatus};
use crate::jepa_predictor::JepaNextStepPredictor;
use crate::micro_app::{
    build_widget_action_payload, validate_app_id, validate_micro_app_bundle, MicroAppBundle,
    SwlAction, WidgetActionBuildRequest,
};
use crate::neural::{
    neural_runtime_status_json, InferenceMode, MobileNeuralRuntime, NeuralError, NeuralTelemetry,
};
use crate::privacy::{
    airlock_sanitize_outbound_share, check_ssrf_metadata_url, classify_endpoint_privacy_tier,
    contains_disallowed_secret_or_config_export, find_pinned_model, is_desktop_only_model,
    scan_json_value_for_ssrf_metadata, AirGapPolicyController, AirlockShareRequest, EgressPurpose,
    EndpointPrivacyTier, NetworkSocketOutcome, PrivacyLedger, PrivacyMode, StrictPrivacySnapshot,
};
use crate::runtime::{
    execute_action, execute_fenced_action, render_app_state, ActionDispatchRequest,
    FencedActionDispatchRequest,
};
use crate::seeker_preflight::{seeker_tx_preflight, SeekerTxPreflightRequest};
use crate::vault::{EncryptedVault, EnrolledHardwareBiometricRecord, VaultPairedMeshSession};
use crate::voice_router::{
    functiongemma_tool_request_payload, plan_mobile_runtime, probe_host_device_profile,
    route_voice_intent_deterministic, synthesize_micro_app, validate_mobile_tool_call,
    MobileDeviceProfile, MobileRuntimePlan, MobileToolName, ModelTier, ThermalState,
    TIER2_BUILDER_MODEL_ID,
};

/// Legacy v1 C-ABI callback invoked with UTF-8 token chunks during Micro-App synthesis.
pub type SwMobileTokenCallback = Option<unsafe extern "C" fn(*const c_char, *mut c_void)>;

/// Versioned cancellable C-ABI streaming token callback (`P0 #1` / `P1 #5`).
///
/// Return `1` to continue generation, `0` to cancel cleanly, or `< 0` on callback exception/error.
pub type SwMobileTokenCallbackV2 = Option<unsafe extern "C" fn(*const c_char, *mut c_void) -> i32>;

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

const URGENT_LIFECYCLE_NONE: u8 = 0;
const URGENT_LIFECYCLE_FOREGROUND: u8 = 1;
const URGENT_LIFECYCLE_BACKGROUND: u8 = 2;
const URGENT_LIFECYCLE_MEMORY_WARNING: u8 = 3;
const URGENT_LIFECYCLE_THERMAL_CHANGE: u8 = 4;

/// Number of destroyed 8-byte `SwMobileHandle` shells kept quarantined before freeing
/// so the system allocator cannot immediately recycle the same pointer address (ABA guard).
const RETIRED_HANDLE_QUARANTINE_CAP: usize = 256;

static NEXT_HANDLE_ID: AtomicU64 = AtomicU64::new(1);
static LIVE_HANDLES: OnceLock<Mutex<HandleRegistry>> = OnceLock::new();

thread_local! {
    /// Tracks `handle_id`s currently executing a synchronous C token callback on this thread
    /// so re-entrant `sw_mobile_destroy` never self-deadlocks waiting on `drain_cv`.
    static ACTIVE_CALLBACK_HANDLES: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
}

struct HandleRegistry {
    live: BTreeMap<usize, Arc<SwMobileHandleInner>>,
    retired_shells: VecDeque<usize>,
}

fn handle_registry() -> &'static Mutex<HandleRegistry> {
    LIVE_HANDLES.get_or_init(|| {
        Mutex::new(HandleRegistry {
            live: BTreeMap::new(),
            retired_shells: VecDeque::with_capacity(RETIRED_HANDLE_QUARANTINE_CAP),
        })
    })
}

struct MobileRuntimeState {
    vault: EncryptedVault,
    ledger: PrivacyLedger,
    device_profile: MobileDeviceProfile,
    runtime_plan: MobileRuntimePlan,
    /// Checked out (`Option::take`) during unlocked neural routing/synthesis so
    /// `Mutex<MobileRuntimeState>` is NEVER held across `on_token` / `on_token_v2` callbacks!
    neural: Option<MobileNeuralRuntime>,
    cached_neural_status: Value,
    last_event: LifecycleEvent,
    app_in_foreground: bool,
    active_tier: ModelTier,
    kv_cache_warm: bool,
    active_model_loaded: bool,
}

impl MobileRuntimeState {
    fn current_neural_status(&self) -> Value {
        if let Some(ref rt) = self.neural {
            neural_runtime_status_json(rt)
        } else {
            let mut v = self.cached_neural_status.clone();
            if let Some(obj) = v.as_object_mut() {
                obj.insert("inference_in_flight".to_string(), Value::Bool(true));
            }
            v
        }
    }

    fn refresh_cached_neural_status(&mut self) {
        if let Some(ref rt) = self.neural {
            self.cached_neural_status = neural_runtime_status_json(rt);
        }
    }
}

struct SwMobileHandleInner {
    handle_id: u64,
    destroying: AtomicBool,
    active_ops: AtomicUsize,
    drain_mu: Mutex<()>,
    drain_cv: Condvar,
    cancel_epoch: AtomicU64,
    next_op_id: AtomicU64,
    active_op_id: AtomicU64,
    cancelled_op_id: AtomicU64,
    cancel_all: AtomicBool,
    urgent_lifecycle: AtomicU8,
    app_in_foreground_atomic: AtomicBool,
    op_generation: AtomicU64,
    air_gap_controller: AirGapPolicyController,
    gpu_guard: Option<Arc<MetalLifecycleGuard>>,
    state: Mutex<MobileRuntimeState>,
}

/// Opaque thread-safe handle shell owned by Swift / Kotlin and destroyed via [`sw_mobile_destroy`].
///
/// The actual state lives inside `SwMobileHandleInner` managed by `LIVE_HANDLES` (`Arc`),
/// preventing use-after-free or ABA pointer collisions on concurrent cancel/lifecycle/destroy.
#[repr(C)]
pub struct SwMobileHandle {
    handle_id: u64,
}

/// RAII operation scope guard incrementing `active_ops` under `LIVE_HANDLES` lock and
/// notifying `drain_cv` when the final in-flight FFI call on a destroying handle exits.
struct ScopedFfiOpGuard {
    inner: Arc<SwMobileHandleInner>,
    op_id: u64,
    start_cancel_epoch: u64,
}

impl ScopedFfiOpGuard {
    fn is_cancelled(&self) -> bool {
        if self.inner.destroying.load(Ordering::Acquire) {
            return true;
        }
        let cancelled_target = self.inner.cancelled_op_id.load(Ordering::Acquire);
        if cancelled_target != 0 && cancelled_target == self.op_id {
            return true;
        }
        let cur_epoch = self.inner.cancel_epoch.load(Ordering::Acquire);
        cur_epoch != self.start_cancel_epoch && self.inner.cancel_all.load(Ordering::Acquire)
    }
}

impl Drop for ScopedFfiOpGuard {
    fn drop(&mut self) {
        let _ = self.inner.active_op_id.compare_exchange(
            self.op_id,
            0,
            Ordering::AcqRel,
            Ordering::Relaxed,
        );
        let _guard = self
            .inner
            .drain_mu
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let prev = self.inner.active_ops.fetch_sub(1, Ordering::AcqRel);
        if prev <= 1 {
            self.inner.drain_cv.notify_all();
        }
    }
}

struct ScopedCallbackReentryGuard {
    handle_id: u64,
}

impl ScopedCallbackReentryGuard {
    fn enter(handle_id: u64) -> Self {
        ACTIVE_CALLBACK_HANDLES.with(|stack| stack.borrow_mut().push(handle_id));
        Self { handle_id }
    }
}

impl Drop for ScopedCallbackReentryGuard {
    fn drop(&mut self) {
        ACTIVE_CALLBACK_HANDLES.with(|stack| {
            let mut vec = stack.borrow_mut();
            if let Some(pos) = vec.iter().rposition(|&id| id == self.handle_id) {
                vec.remove(pos);
            }
        });
    }
}

/// RAII checkout guard ensuring `MobileNeuralRuntime` is ALWAYS returned to `MobileRuntimeState`
/// and any deferred urgent lifecycle events are applied when unlocked inference completes or aborts.
struct CheckedOutNeuralGuard {
    inner: Arc<SwMobileHandleInner>,
    neural: Option<MobileNeuralRuntime>,
}

impl CheckedOutNeuralGuard {
    fn checkout(inner: &Arc<SwMobileHandleInner>) -> Result<Option<Self>, String> {
        let mut state = lock_inner_state(inner)?;
        state.refresh_cached_neural_status();
        let Some(rt) = state.neural.take() else {
            return Ok(None);
        };
        Ok(Some(Self {
            inner: Arc::clone(inner),
            neural: Some(rt),
        }))
    }

    fn as_mut(&mut self) -> Result<&mut MobileNeuralRuntime, String> {
        self.neural
            .as_mut()
            .ok_or_else(|| "neural runtime missing from checkout guard".to_string())
    }
}

impl Drop for CheckedOutNeuralGuard {
    fn drop(&mut self) {
        if let Some(rt) = self.neural.take() {
            let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
            state.neural = Some(rt);
            drain_urgent_lifecycle_locked(&self.inner, &mut state);
            state.refresh_cached_neural_status();
        }
    }
}

fn acquire_ffi_op(
    handle: *mut SwMobileHandle,
    assign_stream_op_id: bool,
) -> Result<ScopedFfiOpGuard, String> {
    if handle.is_null() {
        return Err("null SwMobileHandle".to_string());
    }
    let addr = handle as usize;
    let reg = handle_registry()
        .lock()
        .map_err(|_| "handle registry lock poisoned".to_string())?;
    let Some(inner) = reg.live.get(&addr).cloned() else {
        return Err("invalid or destroyed SwMobileHandle".to_string());
    };
    if inner.destroying.load(Ordering::Acquire) {
        return Err("SwMobileHandle is destroying".to_string());
    }
    let prev_active = inner.active_ops.fetch_add(1, Ordering::AcqRel);
    drop(reg);

    if prev_active == 0 && !inner.destroying.load(Ordering::Acquire) {
        inner.cancel_all.store(false, Ordering::Release);
    }
    let start_cancel_epoch = inner.cancel_epoch.load(Ordering::Acquire);
    let op_id = if assign_stream_op_id {
        let id = inner.next_op_id.fetch_add(1, Ordering::Relaxed);
        inner.active_op_id.store(id, Ordering::Release);
        id
    } else {
        0
    };

    Ok(ScopedFfiOpGuard {
        inner,
        op_id,
        start_cancel_epoch,
    })
}

fn lookup_live_handle_lockfree(handle: *mut SwMobileHandle) -> Option<Arc<SwMobileHandleInner>> {
    if handle.is_null() {
        return None;
    }
    let addr = handle as usize;
    let reg = handle_registry().lock().ok()?;
    let inner = reg.live.get(&addr)?.clone();
    if inner.destroying.load(Ordering::Acquire) {
        return None;
    }
    Some(inner)
}

fn apply_lifecycle_to_locked_state(
    inner: &SwMobileHandleInner,
    state: &mut MobileRuntimeState,
    event: LifecycleEvent,
) {
    state.last_event = event;
    match event {
        LifecycleEvent::Foreground => {
            state.app_in_foreground = true;
            inner
                .app_in_foreground_atomic
                .store(true, Ordering::Release);
            if let Some(ref mut neural) = state.neural {
                let _ = neural.on_foreground();
                state.active_model_loaded = neural.is_router_loaded() || neural.is_builder_loaded();
            }
            let refreshed = probe_host_device_profile(state.ledger.privacy_mode);
            apply_foreground_profile_refresh(&mut state.device_profile, &refreshed);
        }
        LifecycleEvent::Background => {
            state.app_in_foreground = false;
            inner
                .app_in_foreground_atomic
                .store(false, Ordering::Release);
            if let Some(ref mut neural) = state.neural {
                let _ = neural.on_background();
            }
            state.kv_cache_warm = false;
        }
        LifecycleEvent::MemoryWarning => {
            if let Some(ref mut neural) = state.neural {
                let _ = neural.on_memory_warning();
            }
            state.active_tier = ModelTier::Tier1RouterOnly;
            state.kv_cache_warm = false;
            state.active_model_loaded = false;
            let fresh = probe_host_device_profile(state.ledger.privacy_mode);
            apply_memory_warning_profile_refresh(&mut state.device_profile, &fresh);
        }
        LifecycleEvent::ThermalChange => {
            let refreshed = probe_host_device_profile(state.ledger.privacy_mode);
            if refreshed.thermal_measured {
                state.device_profile.thermal_state = refreshed.thermal_state;
                state.device_profile.thermal_measured = true;
                let thermal = state.device_profile.thermal_state;
                if let Some(ref mut neural) = state.neural {
                    let _ = neural.on_thermal_change(thermal);
                    state.active_tier = neural.active_tier();
                }
                if thermal == ThermalState::Critical {
                    state.kv_cache_warm = false;
                    state.active_model_loaded = false;
                }
            } else {
                state.device_profile.thermal_measured = false;
            }
        }
    }
    state.runtime_plan = plan_mobile_runtime(&state.device_profile);
    state.refresh_cached_neural_status();
}

fn drain_urgent_lifecycle_locked(inner: &SwMobileHandleInner, state: &mut MobileRuntimeState) {
    let code = inner
        .urgent_lifecycle
        .swap(URGENT_LIFECYCLE_NONE, Ordering::AcqRel);
    let event = match code {
        URGENT_LIFECYCLE_FOREGROUND => Some(LifecycleEvent::Foreground),
        URGENT_LIFECYCLE_BACKGROUND => Some(LifecycleEvent::Background),
        URGENT_LIFECYCLE_MEMORY_WARNING => Some(LifecycleEvent::MemoryWarning),
        URGENT_LIFECYCLE_THERMAL_CHANGE => Some(LifecycleEvent::ThermalChange),
        _ => None,
    };
    if let Some(ev) = event {
        apply_lifecycle_to_locked_state(inner, state, ev);
    }
}

fn lock_inner_state<'a>(
    inner: &'a SwMobileHandleInner,
) -> Result<std::sync::MutexGuard<'a, MobileRuntimeState>, String> {
    let mut guard = inner
        .state
        .lock()
        .map_err(|_| "mobile runtime state lock poisoned".to_string())?;
    drain_urgent_lifecycle_locked(inner, &mut guard);
    Ok(guard)
}

#[derive(Clone, Copy)]
enum UnifiedTokenCallback {
    None,
    V1(
        unsafe extern "C" fn(*const c_char, *mut c_void),
        *mut c_void,
    ),
    V2(
        unsafe extern "C" fn(*const c_char, *mut c_void) -> i32,
        *mut c_void,
    ),
}

impl UnifiedTokenCallback {
    fn from_v1(cb: SwMobileTokenCallback, user_data: *mut c_void) -> Self {
        match cb {
            Some(f) => Self::V1(f, user_data),
            None => Self::None,
        }
    }

    fn from_v2(cb: SwMobileTokenCallbackV2, user_data: *mut c_void) -> Self {
        match cb {
            Some(f) => Self::V2(f, user_data),
            None => Self::None,
        }
    }

    fn is_some(self) -> bool {
        !matches!(self, Self::None)
    }

    /// Invoke callback WITHOUT holding `MutexGuard<MobileRuntimeState>`.
    /// Returns `Ok(true)` to continue, `Ok(false)` on clean cancel (`0`), or `Err` on `< 0` / destroy.
    fn invoke_unlocked(self, handle_id: u64, chunk: &str) -> Result<bool, String> {
        let _reentry = ScopedCallbackReentryGuard::enter(handle_id);
        match self {
            Self::None => Ok(true),
            Self::V1(cb, user_data) => {
                let sanitized = chunk.replace('\0', "");
                if let Ok(cstr) = CString::new(sanitized) {
                    // SAFETY: Caller guarantees `cb` is valid for synchronous invocation on this thread.
                    unsafe {
                        cb(cstr.as_ptr(), user_data);
                    }
                }
                Ok(true)
            }
            Self::V2(cb, user_data) => {
                let sanitized = chunk.replace('\0', "");
                if let Ok(cstr) = CString::new(sanitized) {
                    // SAFETY: Caller guarantees `cb` is valid for synchronous invocation on this thread.
                    let rc = unsafe { cb(cstr.as_ptr(), user_data) };
                    if rc > 0 {
                        Ok(true)
                    } else if rc == 0 {
                        Ok(false)
                    } else {
                        Err(format!("token callback returned error code {rc}"))
                    }
                } else {
                    Ok(true)
                }
            }
        }
    }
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
        let neural = MobileNeuralRuntime::with_isolated_gpu_guard(mode);
        let gpu_guard = neural.isolated_gpu_guard();
        let cached_neural_status = neural_runtime_status_json(&neural);
        let handle_id = NEXT_HANDLE_ID.fetch_add(1, Ordering::Relaxed);

        let inner = Arc::new(SwMobileHandleInner {
            handle_id,
            destroying: AtomicBool::new(false),
            active_ops: AtomicUsize::new(0),
            drain_mu: Mutex::new(()),
            drain_cv: Condvar::new(),
            cancel_epoch: AtomicU64::new(0),
            next_op_id: AtomicU64::new(1),
            active_op_id: AtomicU64::new(0),
            cancelled_op_id: AtomicU64::new(0),
            cancel_all: AtomicBool::new(false),
            urgent_lifecycle: AtomicU8::new(URGENT_LIFECYCLE_NONE),
            app_in_foreground_atomic: AtomicBool::new(true),
            op_generation: AtomicU64::new(1),
            air_gap_controller: AirGapPolicyController::new(mode),
            gpu_guard,
            state: Mutex::new(MobileRuntimeState {
                vault,
                ledger,
                device_profile,
                runtime_plan,
                neural: Some(neural),
                cached_neural_status,
                last_event: LifecycleEvent::Foreground,
                app_in_foreground: true,
                active_tier: ModelTier::Tier1RouterOnly,
                kv_cache_warm: false,
                active_model_loaded: true,
            }),
        });

        let shell = Box::into_raw(Box::new(SwMobileHandle { handle_id }));
        let Ok(mut reg) = handle_registry().lock() else {
            // SAFETY: `shell` was just allocated above.
            unsafe {
                let _ = Box::from_raw(shell);
            }
            return ptr::null_mut();
        };
        reg.live.insert(shell as usize, inner);
        shell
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
        let op = acquire_ffi_op(handle, false)?;
        let state = lock_inner_state(&op.inner)?;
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
            "op_generation": op.inner.op_generation.load(Ordering::Acquire),
            "profile": state.device_profile,
            "plan": state.runtime_plan,
            "active_tier": state.active_tier,
            "neural": state.current_neural_status(),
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
/// integrity via pinned open FDs (`O_CLOEXEC | O_NOFOLLOW`, zero path reopen), register badges
/// into [`PrivacyLedger`], and load engines according to the host device's RAM residency policy.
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
        let op = acquire_ffi_op(handle, false)?;
        let dir_str = read_c_str(models_dir_utf8)?;
        if dir_str.trim().is_empty() {
            return Err("models_dir_utf8 must not be empty".to_string());
        }
        let mut state = lock_inner_state(&op.inner)?;
        let device = state.device_profile.clone();
        let MobileRuntimeState {
            ref mut neural,
            ref mut ledger,
            ref mut active_model_loaded,
            ref mut active_tier,
            ..
        } = *state;
        let rt = neural
            .as_mut()
            .ok_or_else(|| "neural runtime busy with concurrent synthesis".to_string())?;
        let report = rt
            .load_models_from_dir(Path::new(dir_str), ledger, &device)
            .map_err(|e| e.to_string())?;
        *active_model_loaded = report.router_loaded || report.builder_loaded;
        *active_tier = rt.active_tier();
        let verified_models = state.ledger.verified_models.clone();
        state.refresh_cached_neural_status();
        Ok(json!({
            "ok": true,
            "report": report,
            "verified_models": verified_models,
        }))
    })
}

/// Route an on-device voice transcript into one of the FunctionGemma mobile tools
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
        let op = acquire_ffi_op(handle, false)?;
        let transcript = read_c_str(transcript_utf8)?;
        if transcript.trim().is_empty() {
            return Err("transcript must not be empty".to_string());
        }
        let existing_ids = {
            let state = lock_inner_state(&op.inner)?;
            state
                .vault
                .list_app_ids()
                .map_err(|e| format!("failed to list installed micro-apps: {e}"))?
        };
        let command = route_voice_intent_deterministic(transcript, &existing_ids);
        let functiongemma_request = functiongemma_tool_request_payload(transcript, &existing_ids);
        Ok(json!({
            "ok": true,
            "command": command,
            "functiongemma_request": functiongemma_request
        }))
    })
}

/// Execute a full on-device "Become Anything on Voice Command" turn (`v1` callback ABI).
///
/// Streaming callbacks are invoked strictly **outside** `MutexGuard<MobileRuntimeState>` (`P0 #1`).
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
        let op = acquire_ffi_op(handle, true)?;
        let transcript = read_c_str(transcript_utf8)?;
        let active_app_id = read_optional_c_str(active_app_id_utf8)?;
        execute_voice_command_unlocked(
            &op,
            transcript,
            active_app_id,
            UnifiedTokenCallback::from_v1(on_token, user_data),
        )
    })
}

/// Execute a full cancellable on-device "Become Anything on Voice Command" turn (`v2` callback ABI; `P0 #1` / `P1 #5`).
///
/// - Invokes `on_token_v2` strictly **without holding `MutexGuard<MobileRuntimeState>`**.
/// - Returning `0` (`< 1`) from `on_token_v2` or calling [`sw_mobile_cancel_operation`] halts
///   generation immediately and skips vault CAS commit!
///
/// # Safety
/// - `handle` must be a valid pointer returned by [`sw_mobile_init`] (or `NULL`).
/// - Non-null string pointers must be valid NUL-terminated UTF-8 C strings.
/// - If `on_token_v2` is non-null, it must be safe to invoke synchronously on the calling
///   thread with a temporary NUL-terminated UTF-8 `const char *` and `user_data`.
/// - Caller must free the returned string via [`sw_mobile_free_string`].
#[no_mangle]
pub unsafe extern "C" fn sw_mobile_voice_command_v2(
    handle: *mut SwMobileHandle,
    transcript_utf8: *const c_char,
    active_app_id_utf8: *const c_char,
    on_token_v2: SwMobileTokenCallbackV2,
    user_data: *mut c_void,
) -> *mut c_char {
    json_ffi_boundary(|| {
        let op = acquire_ffi_op(handle, true)?;
        let transcript = read_c_str(transcript_utf8)?;
        let active_app_id = read_optional_c_str(active_app_id_utf8)?;
        execute_voice_command_unlocked(
            &op,
            transcript,
            active_app_id,
            UnifiedTokenCallback::from_v2(on_token_v2, user_data),
        )
    })
}

/// Dispatch a declarative UI or workflow action (`ActionDispatchRequest` or `FencedActionDispatchRequest` JSON)
/// against an installed Micro-App's encrypted `data.enc`, enforcing `(op_generation, app_id, expected_version)`
/// completion fencing (`P1 #7`), SWL guardrails, and monotonic revision CAS (`P1 #6`).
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
        let op = acquire_ffi_op(handle, false)?;
        let app_id = read_c_str(app_id_utf8)?;
        validate_app_id(app_id).map_err(|e| e.to_string())?;
        let payload_str = read_c_str(action_payload_json_utf8)?;
        let fenced: FencedActionDispatchRequest = serde_json::from_str(payload_str)
            .map_err(|e| format!("invalid action payload JSON: {e}"))?;
        for (k, v) in &fenced.request.inputs {
            screen_text_input(k)?;
            screen_json_input(v)?;
        }
        let state = lock_inner_state(&op.inner)?;
        let current_op_gen = op.inner.op_generation.load(Ordering::Acquire);
        let bundle = state.vault.load_bundle(app_id).map_err(|e| e.to_string())?;
        let result = execute_fenced_action(&state.vault, &bundle, &fenced, Some(current_op_gen))
            .map_err(|e| e.to_string())?;
        Ok(json!({
            "ok": true,
            "op_generation": current_op_gen,
            "result": result,
            "rendered_state": result.rendered_state,
            "spoken_reply": result.spoken_reply,
            "export_path": result.export_path,
        }))
    })
}

/// Deterministically construct and validate canonical `ActionDispatchRequest` JSON for interactive
/// UI widgets (`KanbanBoard`, `FlashcardDeck`, `Checklist`, `Form`, `Slider`, `Toggle`,
/// `SegmentedControl`, `Button`, etc.) with `(op_generation, app_id, expected_version)` fencing (`P1 #7`).
///
/// # Safety
/// - `request_json_utf8` must be a valid NUL-terminated UTF-8 JSON C string (or `NULL`).
/// - Caller must free the returned string via [`sw_mobile_free_string`].
#[no_mangle]
pub unsafe extern "C" fn sw_mobile_build_widget_action_json(
    request_json_utf8: *const c_char,
) -> *mut c_char {
    json_ffi_boundary(|| {
        let raw = read_c_str_capped(request_json_utf8, MAX_MESH_FFI_JSON_BYTES)?;
        let req: WidgetActionBuildRequest = serde_json::from_str(raw)
            .map_err(|e| format!("invalid widget action build request JSON: {e}"))?;
        for (k, v) in &req.inputs {
            screen_text_input(k)?;
            screen_json_input(v)?;
        }
        let built = build_widget_action_payload(&req).map_err(|e| e.to_string())?;
        serde_json::to_value(built).map_err(|e| e.to_string())
    })
}

/// Build a new declarative Micro-App or edit an existing one (`v1` callback ABI),
/// executing all streaming callbacks strictly outside `MutexGuard<MobileRuntimeState>` (`P0 #1`).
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
        let op = acquire_ffi_op(handle, true)?;
        let prompt = read_c_str(prompt_utf8)?;
        let target_app_id = read_optional_c_str(target_app_id_utf8)?;
        let neural_override = read_optional_c_str(neural_bundle_json_utf8)?;
        execute_build_or_edit_unlocked(
            &op,
            prompt,
            target_app_id,
            neural_override,
            UnifiedTokenCallback::from_v1(on_token, user_data),
        )
    })
}

/// Build a new declarative Micro-App or edit an existing one (`v2` cancellable callback ABI; `P0 #1` / `P1 #5`).
///
/// - Executes all streaming callbacks strictly **without holding `MutexGuard<MobileRuntimeState>`**.
/// - Returning `0` (`<= 0`) from `on_token_v2` or calling [`sw_mobile_cancel_operation`] aborts
///   immediately and never commits partial or cancelled state into `EncryptedVault`.
///
/// # Safety
/// - `handle` must be a valid pointer returned by [`sw_mobile_init`] (or `NULL`).
/// - Non-null string pointers must be valid NUL-terminated UTF-8 C strings.
/// - If `on_token_v2` is non-null, it must be safe to invoke synchronously on the calling
///   thread with a temporary NUL-terminated UTF-8 `const char *` and `user_data`.
/// - Caller must free the returned string via [`sw_mobile_free_string`].
#[no_mangle]
pub unsafe extern "C" fn sw_mobile_build_or_edit_micro_app_v2(
    handle: *mut SwMobileHandle,
    prompt_utf8: *const c_char,
    target_app_id_utf8: *const c_char,
    neural_bundle_json_utf8: *const c_char,
    on_token_v2: SwMobileTokenCallbackV2,
    user_data: *mut c_void,
) -> *mut c_char {
    json_ffi_boundary(|| {
        let op = acquire_ffi_op(handle, true)?;
        let prompt = read_c_str(prompt_utf8)?;
        let target_app_id = read_optional_c_str(target_app_id_utf8)?;
        let neural_override = read_optional_c_str(neural_bundle_json_utf8)?;
        execute_build_or_edit_unlocked(
            &op,
            prompt,
            target_app_id,
            neural_override,
            UnifiedTokenCallback::from_v2(on_token_v2, user_data),
        )
    })
}

/// Atomically cancel an in-flight operation (`operation_id == 0` cancels all active operations on `handle`).
///
/// Lock-free on `MobileRuntimeState`: never blocks even when neural prefill/decode is running.
/// Returns `0` on success, `-1` on invalid/null/destroying handle.
///
/// # Safety
/// - `handle` must be `NULL` or a pointer previously returned by [`sw_mobile_init`].
#[no_mangle]
pub unsafe extern "C" fn sw_mobile_cancel_operation(
    handle: *mut SwMobileHandle,
    operation_id: u64,
) -> i32 {
    let result = catch_unwind(AssertUnwindSafe(|| {
        let Some(inner) = lookup_live_handle_lockfree(handle) else {
            return -1;
        };
        if operation_id == 0 {
            inner.cancel_all.store(true, Ordering::Release);
        } else {
            inner.cancelled_op_id.store(operation_id, Ordering::Release);
        }
        inner.cancel_epoch.fetch_add(1, Ordering::AcqRel);
        0
    }));
    result.unwrap_or(-1)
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
        let op = acquire_ffi_op(handle, false)?;
        let state = lock_inner_state(&op.inner)?;
        let apps = state.vault.list_summaries().map_err(|e| e.to_string())?;
        Ok(json!({
            "ok": true,
            "op_generation": op.inner.op_generation.load(Ordering::Acquire),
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
        let op = acquire_ffi_op(handle, false)?;
        let app_id = read_c_str(app_id_utf8)?;
        validate_app_id(app_id).map_err(|e| e.to_string())?;
        let state = lock_inner_state(&op.inner)?;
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
            "op_generation": op.inner.op_generation.load(Ordering::Acquire),
            "bundle": envelope.bundle,
            "manifest_swl": envelope.manifest_swl,
            "data": data,
            "snapshot_versions": snapshot_versions,
            "rendered_state": rendered_state
        }))
    })
}

/// Atomically roll back a Micro-App to its newest intact previous snapshot (`target_version == 0`,
/// walking `vN..v1` in descending order to skip corrupt newest snapshots; `P1 #6`) or to a specific
/// immutable snapshot version (`target_version > 0`).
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
        let op = acquire_ffi_op(handle, false)?;
        let app_id = read_c_str(app_id_utf8)?;
        validate_app_id(app_id).map_err(|e| e.to_string())?;
        let state = lock_inner_state(&op.inner)?;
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
        let new_gen = op.inner.op_generation.fetch_add(1, Ordering::AcqRel) + 1;
        let data = state.vault.load_data(app_id).map_err(|e| e.to_string())?;
        let snapshot_versions = state
            .vault
            .list_snapshot_versions(app_id)
            .map_err(|e| e.to_string())?;
        let rendered_state = render_app_state(&restored, &data, None, None);
        Ok(json!({
            "ok": true,
            "op_generation": new_gen,
            "restored_version": restored.version,
            "bundle": restored,
            "snapshot_versions": snapshot_versions,
            "rendered_state": rendered_state
        }))
    })
}

/// Retrieve the live Sovereign Air-Gap [`PrivacyLedger`] and strict fail-closed
/// [`StrictPrivacySnapshot`] as JSON (`P0 #4` & `P1 #7`).
///
/// # Safety
/// - `handle` must be a valid pointer returned by [`sw_mobile_init`] (or `NULL`).
/// - Caller must free the returned string via [`sw_mobile_free_string`].
#[no_mangle]
pub unsafe extern "C" fn sw_mobile_privacy_ledger_json(handle: *mut SwMobileHandle) -> *mut c_char {
    json_ffi_boundary(|| {
        let op = acquire_ffi_op(handle, false)?;
        let state = lock_inner_state(&op.inner)?;
        let strict_snapshot = StrictPrivacySnapshot::from_ledger(&state.ledger);
        Ok(json!({
            "ok": true,
            "airgapped": state.ledger.is_airgapped(),
            "hard_locked": op.inner.air_gap_controller.is_hard_locked(),
            "active_transfers": op.inner.air_gap_controller.active_transfers(),
            "whole_app_zero_egress_verified": state.ledger.whole_app_zero_egress_verified,
            "strict_snapshot": strict_snapshot,
            "ledger": state.ledger
        }))
    })
}

/// Record actual network socket outcomes (TX/RX bytes, HTTP status, blocked redirect/DNS rebind,
/// Air-Gap Hard Lock quiescence transitions, and verified `POST /api/mesh/pair` `desktop_signature_hex`
/// ack over `selfware-mesh-paired-ack:v1:{device_id}:{pk_lower}:{timestamp_ms}`) into the Privacy Ledger
/// and encrypted paired-session store (`P0 #3` & `P0 #4`).
///
/// # Safety
/// - `handle` must be a valid pointer returned by [`sw_mobile_init`] (or `NULL`).
/// - `outcome_json_utf8` must be a valid NUL-terminated UTF-8 JSON C string (or `NULL`).
/// - Caller must free the returned string via [`sw_mobile_free_string`].
#[no_mangle]
pub unsafe extern "C" fn sw_mobile_record_network_outcome(
    handle: *mut SwMobileHandle,
    outcome_json_utf8: *const c_char,
) -> *mut c_char {
    json_ffi_boundary(|| {
        let op = acquire_ffi_op(handle, false)?;
        let raw = read_c_str_capped(outcome_json_utf8, MAX_MESH_FFI_JSON_BYTES)?;
        let input: FfiNetworkOutcomeInput =
            serde_json::from_str(raw).map_err(|e| format!("invalid network outcome JSON: {e}"))?;

        if input.hard_locked {
            op.inner.air_gap_controller.engage_hard_lock();
        }

        let mut state = lock_inner_state(&op.inner)?;
        if input.hard_locked {
            state.ledger.lock_air_gap();
            if let Some(ref mut neural) = state.neural {
                neural.set_privacy_mode(PrivacyMode::SovereignDeviceOnly);
            }
        }

        let url = input
            .url
            .as_deref()
            .or(input.endpoint.as_deref())
            .unwrap_or("")
            .trim()
            .to_string();
        let purpose = classify_outcome_purpose(input.purpose.as_deref());
        let tx_bytes = input.tx_bytes.or(input.lan_bytes_sent).unwrap_or(0);
        let rx_bytes = input.rx_bytes.or(input.lan_bytes_received).unwrap_or(0);
        let blocked = input.blocked || input.egress_blocked;
        let redirect_blocked = input.redirect_blocked
            || input
                .block_reason
                .as_deref()
                .is_some_and(|r| r.to_ascii_lowercase().contains("redirect"));
        let dns_rebind_blocked = input.dns_rebind_blocked
            || input
                .block_reason
                .as_deref()
                .is_some_and(|r| r.to_ascii_lowercase().contains("rebind"));
        if blocked && !redirect_blocked && !dns_rebind_blocked {
            state.ledger.egress_blocks = state.ledger.egress_blocks.saturating_add(1);
        }

        let measured_zero = input.os_socket_measured_zero.or_else(|| {
            if input.os_socket_measured == Some(true)
                && tx_bytes == 0
                && rx_bytes == 0
                && url.is_empty()
            {
                Some(true)
            } else {
                None
            }
        });

        let socket_outcome = NetworkSocketOutcome {
            endpoint_url: if url.is_empty() {
                None
            } else {
                Some(url.clone())
            },
            purpose: Some(purpose),
            tx_bytes,
            rx_bytes,
            http_status: input.status_code,
            resolved_ip: input.resolved_ip.clone(),
            blocked_redirect: redirect_blocked,
            blocked_dns_rebind: dns_rebind_blocked,
            os_socket_measured_zero: measured_zero,
            active_transfers: input.active_transfers,
            air_gap_hard_lock_transition: if input.hard_locked { Some(true) } else { None },
            unlock_verified_download_window: input.unlock_verified_download_window,
        };
        let socket_res = state.ledger.record_socket_outcome(&socket_outcome);

        // If `desktop_signature_hex` is supplied, cryptographically verify the desktop's
        // `POST /api/mesh/pair` ack signature over `selfware-mesh-paired-ack:v1:{device_id}:{pk_lower}:{timestamp_ms}`
        // BEFORE marking the paired mesh session active in the encrypted vault (`P0 #3`)!
        let mut paired_ack_verified = false;
        if let Some(raw_desktop_sig) = input
            .desktop_signature_hex
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let existing_sess = state
                .vault
                .load_paired_mesh_session()
                .map_err(|e| e.to_string())?;
            let device_id = input
                .device_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or_else(|| existing_sess.as_ref().map(|s| s.device_id.as_str()))
                .ok_or_else(|| {
                    "desktop_signature_hex verification requires device_id".to_string()
                })?;
            let device_pk_hex = input
                .device_public_key_hex
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    existing_sess
                        .as_ref()
                        .map(|s| s.device_public_key_hex.as_str())
                })
                .ok_or_else(|| {
                    "desktop_signature_hex verification requires device_public_key_hex".to_string()
                })?;
            let ts_ms = input
                .timestamp_ms
                .filter(|&v| v > 0)
                .or_else(|| existing_sess.as_ref().map(|s| s.paired_timestamp_ms))
                .ok_or_else(|| {
                    "desktop_signature_hex verification requires pairing timestamp_ms".to_string()
                })?;

            // Pin desktop public key to the QR-verified `VaultPairedMeshSession` when present!
            let pinned_desktop_pk_hex = if let Some(ref sess) = existing_sess {
                if sess.device_id != device_id {
                    return Ok(json!({
                        "ok": false,
                        "error": "desktop_paired_ack_unverified",
                        "detail": format!("paired ack device_id '{}' mismatches vaulted session '{}'", device_id, sess.device_id),
                    }));
                }
                if let Some(supplied_dpk) = input
                    .desktop_public_key_hex
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    if !supplied_dpk.eq_ignore_ascii_case(&sess.desktop_public_key_hex) {
                        return Ok(json!({
                            "ok": false,
                            "error": "desktop_paired_ack_unverified",
                            "detail": "desktop_public_key_hex mismatches QR-pinned desktop public key",
                        }));
                    }
                }
                sess.desktop_public_key_hex.clone()
            } else {
                input
                    .desktop_public_key_hex
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        "desktop_signature_hex verification requires desktop_public_key_hex"
                            .to_string()
                    })?
                    .to_ascii_lowercase()
            };

            let desktop_pk = hex_decode_exact::<32>(&pinned_desktop_pk_hex)
                .map_err(|e| format!("invalid desktop_public_key_hex: {e}"))?;
            let computed_fp = ed25519_fingerprint_hex(&desktop_pk);
            if let Some(supplied_fp) = input
                .desktop_fingerprint_hex
                .as_deref()
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty())
            {
                if !computed_fp.starts_with(&supplied_fp)
                    && !supplied_fp.starts_with(&computed_fp[..16])
                {
                    return Ok(json!({
                        "ok": false,
                        "error": "desktop_paired_ack_unverified",
                        "detail": "desktop_fingerprint_hex mismatches pinned desktop public key SHA-256 fingerprint",
                    }));
                }
            }

            let desktop_sig = match hex_decode_exact::<64>(raw_desktop_sig) {
                Ok(sig) => sig,
                Err(e) => {
                    return Ok(json!({
                        "ok": false,
                        "error": "desktop_paired_ack_unverified",
                        "detail": format!("invalid 64-byte desktop_signature_hex: {e}"),
                    }));
                }
            };
            let ack_transcript = build_paired_ack_transcript(device_id, device_pk_hex, ts_ms);
            if !ed25519_verify(&desktop_pk, ack_transcript.as_bytes(), &desktop_sig) {
                state.ledger.egress_blocks = state.ledger.egress_blocks.saturating_add(1);
                return Ok(json!({
                    "ok": false,
                    "error": "desktop_paired_ack_unverified",
                    "detail": "Ed25519 signature verification failed on desktop_signature_hex over selfware-mesh-paired-ack:v1",
                }));
            }

            let updated_session = VaultPairedMeshSession {
                device_id: device_id.to_string(),
                device_public_key_hex: device_pk_hex.to_ascii_lowercase(),
                desktop_endpoint: existing_sess
                    .as_ref()
                    .map(|s| s.desktop_endpoint.clone())
                    .unwrap_or_else(|| {
                        url.strip_suffix("/api/mesh/pair")
                            .unwrap_or(&url)
                            .trim_end_matches('/')
                            .to_string()
                    }),
                desktop_public_key_hex: pinned_desktop_pk_hex,
                desktop_fingerprint_hex: existing_sess
                    .as_ref()
                    .map(|s| s.desktop_fingerprint_hex.clone())
                    .unwrap_or(computed_fp),
                paired_timestamp_ms: ts_ms,
                desktop_ack_signature_hex: hex_encode(&desktop_sig),
                desktop_ack_verified: true,
                biometric_hardware_attested: existing_sess
                    .as_ref()
                    .is_some_and(|s| s.biometric_hardware_attested),
            };
            state
                .vault
                .save_paired_mesh_session(&updated_session)
                .map_err(|e| e.to_string())?;
            paired_ack_verified = true;
        }

        if let Err(err) = socket_res {
            return Ok(json!({
                "ok": false,
                "error": err.to_string(),
                "paired_ack_verified": paired_ack_verified,
                "airgapped": state.ledger.is_airgapped(),
                "ledger": state.ledger,
            }));
        }

        let strict_snapshot = StrictPrivacySnapshot::from_ledger(&state.ledger);
        Ok(json!({
            "ok": true,
            "paired_ack_verified": paired_ack_verified,
            "airgapped": state.ledger.is_airgapped(),
            "whole_app_zero_egress_verified": state.ledger.whole_app_zero_egress_verified,
            "os_socket_measurement_state": state.ledger.os_socket_measurement_state,
            "strict_snapshot": strict_snapshot,
            "ledger": state.ledger,
        }))
    })
}

/// Authorize and sign authenticated `GET /api/mesh/approvals` polling headers
/// (`x-selfware-mesh-device`, `x-selfware-mesh-ts`, `x-selfware-mesh-sig` over
/// `selfware-mesh-poll-approvals:v1:{device_id}:{timestamp_ms}`) using the vaulted paired mesh identity (`P0 #3`).
///
/// # Safety
/// - `handle` must be a valid pointer returned by [`sw_mobile_init`] (or `NULL`).
/// - `poll_request_json_utf8` must be a valid NUL-terminated UTF-8 JSON C string (or `NULL`).
/// - Caller must free the returned string via [`sw_mobile_free_string`].
#[no_mangle]
pub unsafe extern "C" fn sw_mobile_sign_mesh_poll_headers(
    handle: *mut SwMobileHandle,
    poll_request_json_utf8: *const c_char,
) -> *mut c_char {
    json_ffi_boundary(|| {
        let op = acquire_ffi_op(handle, false)?;
        if op.inner.air_gap_controller.is_hard_locked() {
            let mut state = lock_inner_state(&op.inner)?;
            state.ledger.egress_blocks = state.ledger.egress_blocks.saturating_add(1);
            return Ok(json!({
                "ok": false,
                "error": "air_gap_hard_locked",
                "detail": "Air-Gap Hard Lock blocks mesh approval polling",
            }));
        }
        let raw = read_c_str_capped(poll_request_json_utf8, MAX_MESH_FFI_JSON_BYTES)?;
        let input: FfiMeshPollHeadersInput = serde_json::from_str(raw)
            .map_err(|e| format!("invalid mesh poll headers request JSON: {e}"))?;

        let mut state = lock_inner_state(&op.inner)?;
        let paired_sess = state
            .vault
            .load_paired_mesh_session()
            .map_err(|e| e.to_string())?;

        let device_id = input
            .device_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| paired_sess.as_ref().map(|s| s.device_id.as_str()))
            .ok_or_else(|| "missing device_id for mesh poll headers".to_string())?
            .to_string();
        if !is_valid_mesh_slug(&device_id, 2, 64) || device_id.contains(':') {
            return Err("invalid device_id slug".to_string());
        }

        if let Some(ref sess) = paired_sess {
            if sess.device_id != device_id {
                return Ok(json!({
                    "ok": false,
                    "error": "mesh_device_mismatch",
                    "detail": format!("requested device_id '{}' does not match vaulted paired device '{}'", device_id, sess.device_id),
                }));
            }
            if !sess.desktop_ack_verified {
                return Ok(json!({
                    "ok": false,
                    "error": "desktop_paired_ack_unverified",
                    "detail": "refusing to poll approvals before POST /api/mesh/pair desktop_signature_hex is verified via sw_mobile_record_network_outcome",
                }));
            }
        }

        let endpoint = input
            .endpoint
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| paired_sess.as_ref().map(|s| s.desktop_endpoint.as_str()));
        if let Some(ep) = endpoint {
            let poll_url = format!("{}/api/mesh/approvals", ep.trim_end_matches('/'));
            state
                .ledger
                .authorize_network_egress(&poll_url, EgressPurpose::LanPairing)
                .map_err(|e| e.to_string())?;
        } else if state.ledger.privacy_mode != PrivacyMode::AllowPrivateLanPairing {
            state.ledger.egress_blocks = state.ledger.egress_blocks.saturating_add(1);
            return Err(
                "air-gap hard lock blocked LanPairing poll headers in SovereignDeviceOnly mode"
                    .to_string(),
            );
        }

        let seed = state
            .vault
            .load_or_create_mesh_identity_seed()
            .map_err(|e| e.to_string())?;
        let ts_ms = input
            .timestamp_ms
            .filter(|&v| v > 0)
            .unwrap_or_else(now_ffi_unix_ms);
        let transcript = build_poll_approvals_transcript(&device_id, ts_ms);
        let sig_hex = hex_encode(&ed25519_sign(&seed, transcript.as_bytes()));
        let ts_str = ts_ms.to_string();

        Ok(json!({
            "ok": true,
            "device_id": device_id,
            "timestamp_ms": ts_ms,
            "signature_hex": sig_hex,
            "x-selfware-mesh-device": device_id,
            "x-selfware-mesh-ts": ts_str,
            "x-selfware-mesh-sig": sig_hex,
            "headers": {
                "x-selfware-mesh-device": device_id,
                "x-selfware-mesh-ts": ts_str,
                "x-selfware-mesh-sig": sig_hex,
            }
        }))
    })
}

/// Notify the mobile core of an OS lifecycle transition (`P1 #5` lock-free urgent path):
/// - `0 = Foreground` (resumes Metal GPU via `MetalLifecycleGuard::resume_gpu_from_background`)
/// - `1 = Background` (immediately pauses Metal GPU & cancels active streams lock-freely)
/// - `2 = MemoryWarning` (immediately cancels active streams; evicts LFM3-1.7B builder & resets KV)
/// - `3 = ThermalChange` (throttles context/decode budgets; evicts builder on `Critical`)
///
/// Never blocks on `Mutex<MobileRuntimeState>` if inference is running: urgent atomic flags
/// and Metal GPU pause take effect immediately and full state updates drain via `try_lock` or
/// when the active unlocked operation completes!
///
/// Returns `0` on success, `-1` on null/destroyed handle or invalid event code.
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
        let Ok(op) = acquire_ffi_op(handle, false) else {
            return -1;
        };

        // 1. Immediate lock-free urgent flags + Metal GPU pause/resume + stream cancellation!
        let urgent_code = match event {
            LifecycleEvent::Foreground => {
                op.inner
                    .app_in_foreground_atomic
                    .store(true, Ordering::Release);
                if let Some(ref guard) = op.inner.gpu_guard {
                    guard.resume_gpu_from_background();
                }
                URGENT_LIFECYCLE_FOREGROUND
            }
            LifecycleEvent::Background => {
                op.inner
                    .app_in_foreground_atomic
                    .store(false, Ordering::Release);
                if let Some(ref guard) = op.inner.gpu_guard {
                    guard.pause_gpu_for_background();
                }
                op.inner.cancel_all.store(true, Ordering::Release);
                op.inner.cancel_epoch.fetch_add(1, Ordering::AcqRel);
                URGENT_LIFECYCLE_BACKGROUND
            }
            LifecycleEvent::MemoryWarning => {
                op.inner.cancel_all.store(true, Ordering::Release);
                op.inner.cancel_epoch.fetch_add(1, Ordering::AcqRel);
                URGENT_LIFECYCLE_MEMORY_WARNING
            }
            LifecycleEvent::ThermalChange => URGENT_LIFECYCLE_THERMAL_CHANGE,
        };
        op.inner
            .urgent_lifecycle
            .store(urgent_code, Ordering::Release);

        // 2. Non-blocking state application via `try_lock`: if another thread briefly holds
        //    `state`, `urgent_lifecycle` remains latched and drains automatically on unlock!
        let rc = match op.inner.state.try_lock() {
            Ok(mut state) => {
                op.inner
                    .urgent_lifecycle
                    .store(URGENT_LIFECYCLE_NONE, Ordering::Release);
                apply_lifecycle_to_locked_state(&op.inner, &mut state, event);
                0
            }
            Err(TryLockError::WouldBlock) => 0,
            Err(TryLockError::Poisoned(_)) => -1,
        };
        rc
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
        let op = acquire_ffi_op(handle, false)?;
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
            let state = lock_inner_state(&op.inner)?;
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

/// Hard 16 MiB payload ceiling for outbound/inbound share airlock text and binary attachments.
pub const MAX_AIRLOCK_SHARE_BYTES: usize = 16 * 1024 * 1024;

/// Maximum JSON envelope byte length accepted by [`sw_mobile_airlock_sanitize_outbound_share`]
/// (accommodates a 16 MiB binary attachment encoded in Base64 plus JSON fields).
const MAX_AIRLOCK_FFI_JSON_BYTES: usize = 24 * 1024 * 1024;

/// Maximum JSON byte length accepted by [`sw_mobile_seeker_tx_preflight`].
const MAX_SEEKER_PREFLIGHT_JSON_BYTES: usize = 4 * 1024 * 1024;

/// Maximum JSON/URI byte length accepted by mesh pairing and remote-approval FFI calls.
const MAX_MESH_FFI_JSON_BYTES: usize = 64 * 1024;

const ALLOWED_MESH_BIOMETRIC_MODALITIES: &[&str] = &[
    "face_id",
    "touch_id",
    "optic_id",
    "biometric_strong",
    "fingerprint",
    "fingerprint_strongbox",
    "seed_vault_biometric",
];

fn default_ffi_true() -> bool {
    true
}

#[derive(Deserialize)]
struct FfiAirlockShareInput {
    #[serde(default)]
    text: String,
    #[serde(default = "default_ffi_true")]
    strip_exif: bool,
    #[serde(default = "default_ffi_true")]
    strip_url_trackers: bool,
    #[serde(default = "default_ffi_true")]
    scrub_pii: bool,
    #[serde(default = "default_ffi_true")]
    block_on_secrets: bool,
    #[serde(default)]
    attachment_base64: Option<String>,
    #[serde(default)]
    attachment_bytes: Option<Vec<u8>>,
}

#[derive(Deserialize)]
struct FfiMeshPairInput {
    pairing_uri: String,
    device_id: String,
    #[serde(default)]
    device_name: Option<String>,
    #[serde(default)]
    platform: Option<String>,
    /// Forbidden caller-supplied software transport seed (`P0 #1`: rejected fail-closed!).
    #[serde(default)]
    device_seed_hex: Option<String>,
    /// Forbidden caller-supplied software biometric seed (`P0 #1`: rejected fail-closed!).
    #[serde(default)]
    biometric_seed_hex: Option<String>,
    /// Optional biometric public key (rejected unless accompanied by verified `hardware_attestation`!).
    #[serde(default)]
    biometric_pubkey_hex: Option<String>,
    #[serde(default, alias = "p256_public_key_hex")]
    biometric_p256_pubkey_hex: Option<String>,
    #[serde(default)]
    biometric_p256_spki_hex: Option<String>,
    #[serde(default)]
    biometric_key_algorithm: Option<String>,
    #[serde(default)]
    key_provenance: Option<String>,
    #[serde(default)]
    hardware_backed: Option<bool>,
    #[serde(default, alias = "hardware_attestation_root_pubkey_hex")]
    attestation_root_pubkey_hex: Option<String>,
    #[serde(
        default,
        alias = "hardware_attestation_cert_signature_hex",
        alias = "attestation_signature_hex"
    )]
    attestation_cert_signature_hex: Option<String>,
    #[serde(default, alias = "biometric_attestation_proof_hex")]
    hardware_attestation_proof_hex: Option<String>,
    /// Canonical cryptographic hardware biometric attestation envelope (`P0 #1`).
    #[serde(default, alias = "biometric_hardware_attestation")]
    hardware_attestation: Option<HardwareBiometricAttestationProof>,
    #[serde(default)]
    timestamp_ms: Option<u64>,
}

#[derive(Deserialize)]
struct FfiMeshApprovalDecisionInput {
    approval_id: String,
    payload_sha256: String,
    decision: String,
    biometric_modality: String,
    device_id: String,
    #[serde(default)]
    endpoint: Option<String>,
    /// Forbidden caller-supplied software transport seed (`P0 #1`: rejected fail-closed!).
    #[serde(default)]
    device_seed_hex: Option<String>,
    #[serde(default)]
    timestamp_ms: Option<u64>,
    #[serde(default)]
    biometric_challenge_nonce: Option<String>,
    /// Forbidden caller-supplied software biometric seed (`P0 #1`: rejected fail-closed!).
    #[serde(default)]
    biometric_seed_hex: Option<String>,
    #[serde(default)]
    biometric_pubkey_hex: Option<String>,
    #[serde(default, alias = "p256_public_key_hex")]
    biometric_p256_pubkey_hex: Option<String>,
    #[serde(default)]
    biometric_p256_spki_hex: Option<String>,
    #[serde(default)]
    key_provenance: Option<String>,
    #[serde(default)]
    hardware_backed: Option<bool>,
    /// Fresh P-256 `ECDSA-SHA256` signature (ASN.1 DER or 64-byte raw `r||s`) over [`build_biometric_assertion_transcript`].
    #[serde(default)]
    biometric_assertion_sig_hex: Option<String>,
    #[serde(default)]
    biometric_assertion_p256_sig_hex: Option<String>,
    #[serde(default)]
    biometric_p256_sig_der_hex: Option<String>,
    #[serde(default)]
    biometric_p256_sig_raw_hex: Option<String>,
}

#[derive(Deserialize)]
struct FfiMeshPollHeadersInput {
    #[serde(default)]
    endpoint: Option<String>,
    #[serde(default)]
    device_id: Option<String>,
    #[serde(default)]
    timestamp_ms: Option<u64>,
}

#[derive(Deserialize)]
struct FfiNetworkOutcomeInput {
    #[serde(default)]
    purpose: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    endpoint: Option<String>,
    #[serde(default)]
    resolved_ip: Option<String>,
    #[serde(default)]
    status_code: Option<u16>,
    #[serde(default)]
    tx_bytes: Option<u64>,
    #[serde(default)]
    rx_bytes: Option<u64>,
    #[serde(default)]
    lan_bytes_sent: Option<u64>,
    #[serde(default)]
    lan_bytes_received: Option<u64>,
    #[serde(default)]
    blocked: bool,
    #[serde(default)]
    egress_blocked: bool,
    #[serde(default)]
    redirect_blocked: bool,
    #[serde(default, alias = "blocked_dns_rebind")]
    dns_rebind_blocked: bool,
    #[serde(default)]
    block_reason: Option<String>,
    #[serde(default)]
    hard_locked: bool,
    #[serde(default)]
    os_socket_measured: Option<bool>,
    #[serde(default, alias = "zero_egress_measured")]
    os_socket_measured_zero: Option<bool>,
    #[serde(default, alias = "in_flight_transfers")]
    active_transfers: Option<u64>,
    #[serde(default)]
    unlock_verified_download_window: Option<bool>,
    #[serde(default)]
    device_id: Option<String>,
    #[serde(default)]
    device_public_key_hex: Option<String>,
    #[serde(default)]
    timestamp_ms: Option<u64>,
    #[serde(default)]
    desktop_public_key_hex: Option<String>,
    #[serde(default)]
    desktop_fingerprint_hex: Option<String>,
    #[serde(default)]
    desktop_signature_hex: Option<String>,
}

fn classify_outcome_purpose(raw: Option<&str>) -> EgressPurpose {
    let lower = raw.unwrap_or("").trim().to_ascii_lowercase();
    if lower.contains("download") || lower.contains("gguf") || lower.contains("model") {
        EgressPurpose::VerifiedModelDownload
    } else if lower.contains("micro_app") || lower.contains("bundle_fetch") {
        EgressPurpose::MicroAppFetch
    } else if lower.contains("inference") || lower.contains("cloud") || lower.contains("telemetry")
    {
        EgressPurpose::Inference
    } else {
        EgressPurpose::LanPairing
    }
}

/// Build the canonical transcript signed by a paired device's transport Ed25519 key
/// during `POST /api/mesh/pair` to enroll its dedicated hardware-biometric public key.
pub fn build_biometric_key_bind_transcript(
    device_id: &str,
    device_public_key_hex: &str,
    biometric_pubkey_hex: &str,
    timestamp_ms: u64,
) -> String {
    let dev = device_id.trim();
    let pk = device_public_key_hex.trim().to_ascii_lowercase();
    let bio_pk = biometric_pubkey_hex.trim().to_ascii_lowercase();
    format!("selfware-mesh-biometric-bind:v1:{dev}:{pk}:{bio_pk}:{timestamp_ms}")
}

/// Build the canonical transcript signed by the paired device's dedicated hardware-biometric
/// P-256 key (Secure Enclave / StrongBox / Hardware TEE) over the server-issued `biometric_challenge_nonce`
/// for `POST /api/mesh/approvals/:id/decide`.
pub fn build_biometric_assertion_transcript(
    device_id: &str,
    approval_id: &str,
    biometric_challenge_nonce: &str,
    payload_sha256: &str,
    decision: &str,
    timestamp_ms: u64,
    biometric_modality: &str,
) -> String {
    let dev = device_id.trim();
    let appr = approval_id.trim();
    let nonce = biometric_challenge_nonce.trim().to_ascii_lowercase();
    let digest = payload_sha256.trim().to_ascii_lowercase();
    let dec = decision.trim().to_ascii_lowercase();
    let modality = biometric_modality.trim().to_ascii_lowercase();
    format!(
        "selfware-mesh-biometric-assertion:v1:{dev}:{appr}:{nonce}:{digest}:{dec}:{timestamp_ms}:{modality}"
    )
}

fn now_ffi_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u128::from(u64::MAX)) as u64
}

fn is_valid_mesh_slug(raw: &str, min_len: usize, max_len: usize) -> bool {
    let bytes = raw.as_bytes();
    if bytes.len() < min_len || bytes.len() > max_len {
        return false;
    }
    if !bytes[0].is_ascii_alphanumeric() {
        return false;
    }
    bytes
        .iter()
        .all(|&b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        && !raw.contains("..")
}

fn encode_base64_standard(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = *chunk.get(1).unwrap_or(&0);
        let b2 = *chunk.get(2).unwrap_or(&0);
        let triple = (u32::from(b0) << 16) | (u32::from(b1) << 8) | u32::from(b2);
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn decode_base64_capped(raw: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
    let filtered: Vec<u8> = raw.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if filtered.is_empty() {
        return Ok(Vec::new());
    }
    let upper_bound = (filtered.len() / 4).saturating_add(1).saturating_mul(3);
    if upper_bound > max_bytes.saturating_add(3) {
        return Err(format!(
            "base64 attachment exceeds maximum allowed size ({max_bytes} bytes)"
        ));
    }
    let map_sextet = |b: u8| -> Result<u8, String> {
        match b {
            b'A'..=b'Z' => Ok(b - b'A'),
            b'a'..=b'z' => Ok(b - b'a' + 26),
            b'0'..=b'9' => Ok(b - b'0' + 52),
            b'+' | b'-' => Ok(62),
            b'/' | b'_' => Ok(63),
            _ => Err("invalid character in base64 payload".to_string()),
        }
    };

    let mut out = Vec::with_capacity((filtered.len() / 4) * 3);
    let mut idx = 0usize;
    while idx < filtered.len() {
        let rem = filtered.len() - idx;
        if rem == 1 {
            return Err("truncated base64 quartet".to_string());
        }
        let c0 = map_sextet(filtered[idx])?;
        let c1 = map_sextet(filtered[idx + 1])?;
        let pad2 = rem == 2 || filtered[idx + 2] == b'=';
        let pad3 = rem <= 3 || filtered[idx + 3] == b'=';
        if pad2 && !pad3 {
            return Err("malformed base64 padding".to_string());
        }
        if (pad2 || pad3) && idx + 4 < filtered.len() {
            return Err("unexpected trailing bytes after base64 padding".to_string());
        }
        let c2 = if pad2 {
            0
        } else {
            map_sextet(filtered[idx + 2])?
        };
        let c3 = if pad3 {
            0
        } else {
            map_sextet(filtered[idx + 3])?
        };
        let triple =
            (u32::from(c0) << 18) | (u32::from(c1) << 12) | (u32::from(c2) << 6) | u32::from(c3);
        out.push(((triple >> 16) & 0xff) as u8);
        if !pad2 {
            out.push(((triple >> 8) & 0xff) as u8);
        }
        if !pad3 {
            out.push((triple & 0xff) as u8);
        }
        if out.len() > max_bytes {
            return Err(format!(
                "decoded attachment exceeds maximum allowed size ({max_bytes} bytes)"
            ));
        }
        idx += rem.min(4);
    }
    Ok(out)
}

/// Inspect and scrub an outbound or inbound share-sheet payload offline (`0 B` network egress)
/// with a strict 16 MiB cap on text and binary JPEG/PNG attachments.
///
/// # Safety
/// - `request_json_utf8` must be a valid NUL-terminated UTF-8 JSON C string (or `NULL`).
/// - Caller must free the returned string via [`sw_mobile_free_string`].
#[no_mangle]
pub unsafe extern "C" fn sw_mobile_airlock_sanitize_outbound_share(
    request_json_utf8: *const c_char,
) -> *mut c_char {
    json_ffi_boundary(|| {
        let raw = read_c_str_capped(request_json_utf8, MAX_AIRLOCK_FFI_JSON_BYTES)?;
        let parsed: FfiAirlockShareInput =
            serde_json::from_str(raw).map_err(|e| format!("invalid airlock request JSON: {e}"))?;
        if parsed.text.len() > MAX_AIRLOCK_SHARE_BYTES {
            return Err(format!(
                "airlock text exceeds 16 MiB cap ({} > {MAX_AIRLOCK_SHARE_BYTES} bytes)",
                parsed.text.len()
            ));
        }
        let attachment_bytes = if let Some(ref b64) = parsed.attachment_base64 {
            let trimmed = b64.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(decode_base64_capped(trimmed, MAX_AIRLOCK_SHARE_BYTES)?)
            }
        } else if let Some(bytes) = parsed.attachment_bytes {
            if bytes.len() > MAX_AIRLOCK_SHARE_BYTES {
                return Err(format!(
                    "airlock attachment exceeds 16 MiB cap ({} > {MAX_AIRLOCK_SHARE_BYTES} bytes)",
                    bytes.len()
                ));
            }
            if bytes.is_empty() {
                None
            } else {
                Some(bytes)
            }
        } else {
            None
        };

        let req = AirlockShareRequest {
            text: parsed.text,
            strip_exif: parsed.strip_exif,
            strip_url_trackers: parsed.strip_url_trackers,
            scrub_pii: parsed.scrub_pii,
            block_on_secrets: parsed.block_on_secrets,
            attachment_bytes,
        };
        let report = airlock_sanitize_outbound_share(&req);
        let sanitized_b64 = report
            .sanitized_attachment_bytes
            .as_deref()
            .map(encode_base64_standard);
        Ok(json!({
            "ok": true,
            "sanitized_text": report.sanitized_text,
            "blocked": report.blocked,
            "modified": report.modified,
            "secrets_redacted": report.secrets_redacted,
            "pii_redacted": report.pii_redacted,
            "url_trackers_stripped": report.url_trackers_stripped,
            "exif_tags_stripped": report.exif_tags_stripped,
            "gps_tags_remaining": report.gps_tags_remaining,
            "findings": report.findings,
            "sanitized_attachment_base64": sanitized_b64,
            "haptic_trigger": report.haptic_trigger,
        }))
    })
}

/// Inspect a Solana MWA 2.0 transaction offline before Seed Vault signing (`0 B` network egress),
/// rejecting unknown program IDs, unrecognized instruction opcodes, `SetAuthority` / `Assign`
/// ownership hijacks, unlimited `Approve` token drainers, and lookalike address poisoning (`P1 #7`).
///
/// # Safety
/// - `request_json_utf8` must be a valid NUL-terminated UTF-8 JSON C string (or `NULL`).
/// - Caller must free the returned string via [`sw_mobile_free_string`].
#[no_mangle]
pub unsafe extern "C" fn sw_mobile_seeker_tx_preflight(
    request_json_utf8: *const c_char,
) -> *mut c_char {
    json_ffi_boundary(|| {
        let raw = read_c_str_capped(request_json_utf8, MAX_SEEKER_PREFLIGHT_JSON_BYTES)?;
        let req: SeekerTxPreflightRequest = serde_json::from_str(raw)
            .map_err(|e| format!("invalid seeker_tx_preflight request JSON: {e}"))?;
        let report = seeker_tx_preflight(&req);
        Ok(json!({
            "ok": true,
            "risk_level": report.risk_level,
            "verdict": report.verdict,
            "requires_explicit_block": report.requires_explicit_block,
            "findings": report.findings,
            "explanation": report.explanation,
            "haptic_trigger": report.haptic_trigger,
            "decoded_instruction_count": report.decoded_instruction_count,
        }))
    })
}

/// Parse and cryptographically validate a `selfware://mesh/pair?v=1&ep=...&pk=...&sec=...&fp=...`
/// QR/URI pairing link, enforcing sovereign loopback/private-LAN SSRF boundaries and computing
/// the current 6-digit RFC 6238 `TOTP-SHA256` code.
///
/// # Safety
/// - `uri_utf8` must be a valid NUL-terminated UTF-8 C string (or `NULL`).
/// - `unix_ms` specifies the evaluation timestamp in Unix milliseconds (`0` uses system clock).
/// - Caller must free the returned string via [`sw_mobile_free_string`].
#[no_mangle]
pub unsafe extern "C" fn sw_mobile_mesh_parse_pairing_uri(
    uri_utf8: *const c_char,
    unix_ms: u64,
) -> *mut c_char {
    json_ffi_boundary(|| {
        let raw_uri = read_c_str_capped(uri_utf8, MAX_MESH_FFI_JSON_BYTES)?;
        let parsed = MeshPairingUri::parse(raw_uri).map_err(|e| e.to_string())?;
        if !parsed.verify_pubkey_fingerprint() {
            return Err(
                "desktop Ed25519 public key does not match pairing URI SHA-256 fingerprint"
                    .to_string(),
            );
        }
        if let Some(reason) = check_ssrf_metadata_url(&parsed.endpoint) {
            return Err(format!("mesh pairing endpoint failed SSRF guard: {reason}"));
        }
        let tier = classify_endpoint_privacy_tier(&parsed.endpoint);
        if !matches!(
            tier,
            EndpointPrivacyTier::SovereignLoopback | EndpointPrivacyTier::PrivateLanCompute
        ) {
            return Err(format!(
                "mesh pairing endpoint must be SovereignLoopback or PrivateLanCompute, got {tier:?}"
            ));
        }
        let effective_ms = if unix_ms == 0 {
            now_ffi_unix_ms()
        } else {
            unix_ms
        };
        let totp = totp_6digit(parsed.secret(), effective_ms, DEFAULT_TOTP_STEP_SECS);
        Ok(json!({
            "ok": true,
            "version": parsed.version,
            "endpoint": parsed.endpoint,
            "desktop_public_key_hex": parsed.public_key_hex(),
            "fingerprint": parsed.fingerprint,
            "fingerprint_verified": true,
            "privacy_tier": tier,
            "totp_code": totp,
            "timestamp_ms": effective_ms,
        }))
    })
}

/// Build and sign a zero-cloud Sovereign Device Mesh pairing handshake (`POST /api/mesh/pair`)
/// using RFC 2104 `HMAC-SHA256`, RFC 6238 6-digit `TOTP-SHA256`, an AES-256-GCM vaulted
/// RFC 8032 `Ed25519` transport keypair, and optional cryptographically attested NIST P-256
/// hardware biometric key enrollment (`P0 #1`).
///
/// - Fails closed under `PrivacyMode::SovereignDeviceOnly` (Air-Gap Hard Lock).
/// - Fails closed (`"software_biometric_seed_forbidden"`) if caller supplies `biometric_seed_hex`
///   or `device_seed_hex`!
/// - Fails closed (`"biometric_hardware_attestation_required"`) if caller supplies raw/unattested
///   `biometric_pubkey_hex` or non-hardware `key_provenance` without a verified P-256
///   [`HardwareBiometricAttestationProof`]!
///
/// # Safety
/// - `handle` must be a valid pointer returned by [`sw_mobile_init`] (or `NULL`).
/// - `pairing_request_json_utf8` must be a valid NUL-terminated UTF-8 JSON C string (or `NULL`).
/// - Caller must free the returned string via [`sw_mobile_free_string`].
#[no_mangle]
pub unsafe extern "C" fn sw_mobile_pair_lan_node(
    handle: *mut SwMobileHandle,
    pairing_request_json_utf8: *const c_char,
) -> *mut c_char {
    json_ffi_boundary(|| {
        let op = acquire_ffi_op(handle, false)?;
        let raw = read_c_str_capped(pairing_request_json_utf8, MAX_MESH_FFI_JSON_BYTES)?;
        let input: FfiMeshPairInput = serde_json::from_str(raw)
            .map_err(|e| format!("invalid mesh pairing request JSON: {e}"))?;

        let mut state = lock_inner_state(&op.inner)?;

        // P0 #1 Gate 1: Permanently reject software `biometric_seed_hex` and caller-supplied `device_seed_hex`!
        if input
            .biometric_seed_hex
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
        {
            state.ledger.consent_blocks = state.ledger.consent_blocks.saturating_add(1);
            return Ok(json!({
                "ok": false,
                "error": "software_biometric_seed_forbidden",
                "detail": "software biometric_seed_hex is forbidden; remote approval requires hardware-attested NIST P-256 biometric key",
            }));
        }
        if input
            .device_seed_hex
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
        {
            state.ledger.consent_blocks = state.ledger.consent_blocks.saturating_add(1);
            return Ok(json!({
                "ok": false,
                "error": "software_biometric_seed_forbidden",
                "detail": "caller-supplied software device_seed_hex is forbidden; transport Ed25519 key is strictly vault-managed",
            }));
        }

        let device_id = input.device_id.trim();
        if !is_valid_mesh_slug(device_id, 2, 64) || device_id.contains(':') {
            return Err("invalid device_id slug".to_string());
        }
        let parsed_uri = MeshPairingUri::parse(&input.pairing_uri).map_err(|e| e.to_string())?;
        if !parsed_uri.verify_pubkey_fingerprint() {
            return Err(
                "desktop Ed25519 public key does not match pairing URI SHA-256 fingerprint"
                    .to_string(),
            );
        }
        let pair_url = format!("{}/api/mesh/pair", parsed_uri.endpoint);
        state
            .ledger
            .authorize_network_egress(&pair_url, EgressPurpose::LanPairing)
            .map_err(|e| e.to_string())?;

        let seed = state
            .vault
            .load_or_create_mesh_identity_seed()
            .map_err(|e| e.to_string())?;

        let ts_ms = input
            .timestamp_ms
            .filter(|&v| v > 0)
            .unwrap_or_else(now_ffi_unix_ms);
        let device_pk = ed25519_public_key(&seed);
        let device_pk_hex = hex_encode(&device_pk);
        let device_fp_hex = ed25519_fingerprint_hex(&device_pk);
        let totp = totp_6digit(parsed_uri.secret(), ts_ms, DEFAULT_TOTP_STEP_SECS);
        let transcript = build_pair_transcript(device_id, &device_pk_hex, &totp, ts_ms);
        let mac_hex = hex_encode(&hmac_sha256(parsed_uri.secret(), transcript.as_bytes()));
        let sig_hex = hex_encode(&ed25519_sign(&seed, transcript.as_bytes()));

        let device_name = input
            .device_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Selfware Mobile");
        let platform = input
            .platform
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("mobile");

        // P0 #1 Gate 2: Resolve & verify cryptographic P-256 hardware biometric attestation if ANY biometric fields were supplied!
        let any_biometric_field_supplied = input.hardware_attestation.is_some()
            || input
                .biometric_pubkey_hex
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
            || input
                .biometric_p256_pubkey_hex
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
            || input
                .biometric_p256_spki_hex
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
            || input
                .key_provenance
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
            || input
                .attestation_root_pubkey_hex
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
            || input
                .attestation_cert_signature_hex
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
            || input
                .hardware_attestation_proof_hex
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty());

        let verified_hw_proof: Option<(HardwareBiometricAttestationProof, String, String)> =
            if any_biometric_field_supplied {
                let candidate_proof = if let Some(proof) = input.hardware_attestation.clone() {
                    proof
                } else {
                    let bio_pk_str = input
                        .biometric_p256_pubkey_hex
                        .as_deref()
                        .or(input.biometric_pubkey_hex.as_deref())
                        .or(input.biometric_p256_spki_hex.as_deref())
                        .map(str::trim)
                        .filter(|s| !s.is_empty());
                    let root_pk_str = input
                        .attestation_root_pubkey_hex
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty());
                    let cert_sig_str = input
                        .attestation_cert_signature_hex
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty());
                    let prov_str = input
                        .key_provenance
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty());

                    let (Some(bpk), Some(rpk), Some(csig), Some(prov)) =
                        (bio_pk_str, root_pk_str, cert_sig_str, prov_str)
                    else {
                        state.ledger.consent_blocks = state.ledger.consent_blocks.saturating_add(1);
                        return Ok(json!({
                            "ok": false,
                            "error": "biometric_hardware_attestation_required",
                            "detail": "unattested raw biometric_pubkey_hex rejected: hardware_attestation with attestation_root_pubkey_hex, attestation_cert_signature_hex, and hardware key_provenance is required",
                        }));
                    };

                    HardwareBiometricAttestationProof {
                        algorithm: input
                            .biometric_key_algorithm
                            .clone()
                            .unwrap_or_else(|| BIOMETRIC_ALG_P256_ECDSA_SHA256.to_string()),
                        biometric_pubkey_hex: bpk.to_string(),
                        attestation_root_pubkey_hex: rpk.to_string(),
                        attestation_cert_signature_hex: csig.to_string(),
                        key_provenance: prov.to_string(),
                        hardware_backed: input.hardware_backed.unwrap_or(true),
                    }
                };

                let (bio_uncompressed, root_uncompressed) = match candidate_proof
                    .verify_for_device(device_id, platform)
                {
                    Ok(pair) => pair,
                    Err(reason) => {
                        state.ledger.consent_blocks = state.ledger.consent_blocks.saturating_add(1);
                        return Ok(json!({
                            "ok": false,
                            "error": "biometric_hardware_attestation_required",
                            "detail": reason,
                        }));
                    }
                };

                // If caller also passed a separate top-level `biometric_pubkey_hex`, ensure it matches!
                if let Some(top_bpk) = input
                    .biometric_p256_pubkey_hex
                    .as_deref()
                    .or(input.biometric_pubkey_hex.as_deref())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let Ok(top_bytes) = hex_decode(top_bpk) else {
                        state.ledger.consent_blocks = state.ledger.consent_blocks.saturating_add(1);
                        return Ok(json!({
                            "ok": false,
                            "error": "biometric_hardware_attestation_required",
                            "detail": "invalid top-level biometric_pubkey_hex",
                        }));
                    };
                    let Some(top_norm) = p256_normalize_uncompressed_pubkey(&top_bytes) else {
                        state.ledger.consent_blocks = state.ledger.consent_blocks.saturating_add(1);
                        return Ok(json!({
                            "ok": false,
                            "error": "biometric_hardware_attestation_required",
                            "detail": "top-level biometric_pubkey_hex is not a valid NIST P-256 public key",
                        }));
                    };
                    if !ct_eq(&top_norm, &bio_uncompressed) {
                        state.ledger.consent_blocks = state.ledger.consent_blocks.saturating_add(1);
                        return Ok(json!({
                            "ok": false,
                            "error": "biometric_hardware_attestation_required",
                            "detail": "top-level biometric_pubkey_hex disagrees with attested hardware P-256 public key",
                        }));
                    }
                }

                let canonical_prov = candidate_proof
                    .canonical_provenance()
                    .unwrap_or("secure_enclave")
                    .to_string();
                let canonical_bio_hex = hex_encode(&bio_uncompressed);
                let canonical_root_hex = hex_encode(&root_uncompressed);
                let canonical_proof = HardwareBiometricAttestationProof {
                    algorithm: BIOMETRIC_ALG_P256_ECDSA_SHA256.to_string(),
                    biometric_pubkey_hex: candidate_proof.biometric_pubkey_hex.clone(),
                    attestation_root_pubkey_hex: canonical_root_hex.clone(),
                    attestation_cert_signature_hex: candidate_proof
                        .attestation_cert_signature_hex
                        .trim()
                        .to_ascii_lowercase(),
                    key_provenance: canonical_prov.clone(),
                    hardware_backed: true,
                };

                // Persist hardware-attested biometric enrollment inside the AES-256-GCM vault!
                let record = EnrolledHardwareBiometricRecord {
                    device_id: device_id.to_string(),
                    platform: platform.to_ascii_lowercase(),
                    algorithm: BIOMETRIC_ALG_P256_ECDSA_SHA256.to_string(),
                    key_provenance: canonical_prov,
                    biometric_pubkey_uncompressed_hex: canonical_bio_hex.clone(),
                    attestation_root_pubkey_uncompressed_hex: canonical_root_hex.clone(),
                    enrolled_at_ms: ts_ms,
                };
                state
                    .vault
                    .save_enrolled_hardware_biometric(&record)
                    .map_err(|e| e.to_string())?;

                Some((canonical_proof, canonical_bio_hex, canonical_root_hex))
            } else {
                None
            };

        // Persist pending paired mesh session (`desktop_ack_verified: false` until `sw_mobile_record_network_outcome` verifies desktop signature!).
        let pending_session = VaultPairedMeshSession {
            device_id: device_id.to_string(),
            device_public_key_hex: device_pk_hex.clone(),
            desktop_endpoint: parsed_uri.endpoint.clone(),
            desktop_public_key_hex: parsed_uri.public_key_hex(),
            desktop_fingerprint_hex: parsed_uri.fingerprint.clone(),
            paired_timestamp_ms: ts_ms,
            desktop_ack_signature_hex: String::new(),
            desktop_ack_verified: false,
            biometric_hardware_attested: verified_hw_proof.is_some(),
        };
        state
            .vault
            .save_paired_mesh_session(&pending_session)
            .map_err(|e| e.to_string())?;

        let mut request_body = json!({
            "device_id": device_id,
            "device_name": device_name,
            "platform": platform,
            "device_public_key_hex": device_pk_hex,
            "totp_code": totp,
            "timestamp_ms": ts_ms,
            "hmac_hex": mac_hex,
            "device_signature_hex": sig_hex,
        });
        if let Some((ref proof, ref bio_pk_hex, _)) = verified_hw_proof {
            let bind_tx =
                build_biometric_key_bind_transcript(device_id, &device_pk_hex, bio_pk_hex, ts_ms);
            let bind_sig_hex = hex_encode(&ed25519_sign(&seed, bind_tx.as_bytes()));
            if let Some(obj) = request_body.as_object_mut() {
                obj.insert("biometric_pubkey_hex".to_string(), json!(bio_pk_hex));
                obj.insert(
                    "biometric_key_algorithm".to_string(),
                    json!(BIOMETRIC_ALG_P256_ECDSA_SHA256),
                );
                obj.insert(
                    "biometric_key_bind_sig_hex".to_string(),
                    json!(bind_sig_hex),
                );
                obj.insert("biometric_hardware_attestation".to_string(), json!(proof));
            }
        }
        let lan_bytes = serde_json::to_vec(&request_body)
            .map(|v| v.len() as u64)
            .unwrap_or(0);
        state
            .ledger
            .record_lan_egress(lan_bytes)
            .map_err(|e| e.to_string())?;

        let mut out = json!({
            "ok": true,
            "endpoint": parsed_uri.endpoint,
            "pair_url": pair_url,
            "desktop_public_key_hex": parsed_uri.public_key_hex(),
            "desktop_fingerprint_hex": parsed_uri.fingerprint,
            "device_id": device_id,
            "device_public_key_hex": device_pk_hex,
            "device_fingerprint_hex": device_fp_hex,
            "totp_code": totp,
            "timestamp_ms": ts_ms,
            "biometric_hardware_attested": verified_hw_proof.is_some(),
            "request_body": request_body,
            "cloud_bytes_sent": 0,
        });
        if let Some((ref proof, ref bio_pk_hex, ref root_pk_hex)) = verified_hw_proof {
            if let Some(obj) = out.as_object_mut() {
                obj.insert("biometric_pubkey_hex".to_string(), json!(bio_pk_hex));
                obj.insert(
                    "attestation_root_pubkey_hex".to_string(),
                    json!(root_pk_hex),
                );
                obj.insert("key_provenance".to_string(), json!(proof.key_provenance));
            }
        }
        Ok(out)
    })
}

/// Sign a TOCTOU-bound remote tool approval decision (`POST /api/mesh/approvals/:id/decide`)
/// over `approval_id:payload_sha256:decision:ts:biometric_modality` using vaulted transport `Ed25519`
/// AND verifying a fresh hardware-backed NIST P-256 `ECDSA-SHA256` biometric signature over
/// [`build_biometric_assertion_transcript`] against the vaulted enrolled hardware biometric key (`P0 #1`).
///
/// - Rejects `biometric_seed_hex` and `device_seed_hex` fail-closed (`"software_biometric_seed_forbidden"`).
/// - Rejects unattested devices or missing/invalid P-256 hardware signatures fail-closed
///   (`"biometric_hardware_attestation_required"`).
///
/// # Safety
/// - `handle` must be a valid pointer returned by [`sw_mobile_init`] (or `NULL`).
/// - `decision_request_json_utf8` must be a valid NUL-terminated UTF-8 JSON C string (or `NULL`).
/// - Caller must free the returned string via [`sw_mobile_free_string`].
#[no_mangle]
pub unsafe extern "C" fn sw_mobile_decide_remote_approval(
    handle: *mut SwMobileHandle,
    decision_request_json_utf8: *const c_char,
) -> *mut c_char {
    json_ffi_boundary(|| {
        let op = acquire_ffi_op(handle, false)?;
        let raw = read_c_str_capped(decision_request_json_utf8, MAX_MESH_FFI_JSON_BYTES)?;
        let input: FfiMeshApprovalDecisionInput = serde_json::from_str(raw)
            .map_err(|e| format!("invalid remote approval decision JSON: {e}"))?;

        let mut state = lock_inner_state(&op.inner)?;
        if !state.app_in_foreground || !op.inner.app_in_foreground_atomic.load(Ordering::Acquire) {
            state.ledger.consent_blocks = state.ledger.consent_blocks.saturating_add(1);
            return Err(
                "remote biometric approval requires foreground interaction (app_in_foreground == false)"
                    .to_string(),
            );
        }

        // P0 #1 Gate 1: Reject software `biometric_seed_hex` and caller-supplied `device_seed_hex` fail-closed!
        if input
            .biometric_seed_hex
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
        {
            state.ledger.consent_blocks = state.ledger.consent_blocks.saturating_add(1);
            return Ok(json!({
                "ok": false,
                "error": "software_biometric_seed_forbidden",
                "detail": "software biometric_seed_hex is forbidden; remote approval requires a fresh hardware P-256 ECDSA-SHA256 assertion",
            }));
        }
        if input
            .device_seed_hex
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
        {
            state.ledger.consent_blocks = state.ledger.consent_blocks.saturating_add(1);
            return Ok(json!({
                "ok": false,
                "error": "software_biometric_seed_forbidden",
                "detail": "caller-supplied software device_seed_hex is forbidden",
            }));
        }
        if let Some(ref prov) = input.key_provenance {
            if canonicalize_hardware_key_provenance(prov).is_none() {
                state.ledger.consent_blocks = state.ledger.consent_blocks.saturating_add(1);
                return Ok(json!({
                    "ok": false,
                    "error": "biometric_hardware_attestation_required",
                    "detail": format!("disallowed non-hardware key_provenance '{prov}'"),
                }));
            }
        }
        if input.hardware_backed == Some(false) {
            state.ledger.consent_blocks = state.ledger.consent_blocks.saturating_add(1);
            return Ok(json!({
                "ok": false,
                "error": "biometric_hardware_attestation_required",
                "detail": "hardware_backed == false rejected for remote approval",
            }));
        }

        let approval_id = input.approval_id.trim();
        if !is_valid_mesh_slug(approval_id, 4, 64) || approval_id.contains(':') {
            return Err("invalid approval_id slug".to_string());
        }
        let device_id = input.device_id.trim();
        if !is_valid_mesh_slug(device_id, 2, 64) || device_id.contains(':') {
            return Err("invalid device_id slug".to_string());
        }
        let payload_bytes =
            hex_decode_exact::<32>(&input.payload_sha256).map_err(|e| e.to_string())?;
        let payload_sha256 = hex_encode(&payload_bytes);

        let canonical_decision = match input.decision.trim().to_ascii_lowercase().as_str() {
            "deny" | "reject" => "deny",
            "once" | "approve_once" => "once",
            "enable_yolo" | "yolo" | "always" | "always_tool" | "shell_rule" => {
                return Err(
                    "remote approvals map strictly to 'deny' or 'once'; YOLO/session grants are forbidden"
                        .to_string(),
                );
            }
            _ => return Err("decision must be 'deny' or 'once'".to_string()),
        };

        let modality = input.biometric_modality.trim().to_ascii_lowercase();
        if !ALLOWED_MESH_BIOMETRIC_MODALITIES.contains(&modality.as_str()) {
            state.ledger.consent_blocks = state.ledger.consent_blocks.saturating_add(1);
            return Err(
                "remote approval requires a hardware biometric modality (FaceID/TouchID/StrongBox)"
                    .to_string(),
            );
        }

        if let Some(ep) = input
            .endpoint
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let decide_url = format!(
                "{}/api/mesh/approvals/{approval_id}/decide",
                ep.trim_end_matches('/')
            );
            state
                .ledger
                .authorize_network_egress(&decide_url, EgressPurpose::LanPairing)
                .map_err(|e| e.to_string())?;
        } else if state.ledger.privacy_mode != PrivacyMode::AllowPrivateLanPairing {
            state.ledger.egress_blocks = state.ledger.egress_blocks.saturating_add(1);
            return Err(
                "air-gap hard lock blocked LanPairing remote approval in SovereignDeviceOnly mode"
                    .to_string(),
            );
        }

        // P0 #1 Gate 2: Require vaulted enrolled hardware-attested P-256 biometric key!
        let Some(enrolled_hw) = state
            .vault
            .load_enrolled_hardware_biometric()
            .map_err(|e| e.to_string())?
        else {
            state.ledger.consent_blocks = state.ledger.consent_blocks.saturating_add(1);
            return Ok(json!({
                "ok": false,
                "error": "biometric_hardware_attestation_required",
                "detail": "no hardware-attested P-256 biometric key is enrolled in the encrypted vault for this handle",
            }));
        };
        if enrolled_hw.device_id != device_id {
            state.ledger.consent_blocks = state.ledger.consent_blocks.saturating_add(1);
            return Ok(json!({
                "ok": false,
                "error": "biometric_hardware_attestation_required",
                "detail": format!(
                    "decision device_id '{}' mismatches vaulted hardware biometric enrollment '{}'",
                    device_id, enrolled_hw.device_id
                ),
            }));
        }
        if canonicalize_hardware_key_provenance(&enrolled_hw.key_provenance).is_none() {
            state.ledger.consent_blocks = state.ledger.consent_blocks.saturating_add(1);
            return Ok(json!({
                "ok": false,
                "error": "biometric_hardware_attestation_required",
                "detail": "vaulted biometric record lacks valid hardware key provenance",
            }));
        }

        let enrolled_p256_bytes = hex_decode(&enrolled_hw.biometric_pubkey_uncompressed_hex)
            .map_err(|e| format!("corrupt vaulted biometric_pubkey_uncompressed_hex: {e}"))?;
        let enrolled_p256_uncompressed =
            p256_normalize_uncompressed_pubkey(&enrolled_p256_bytes)
                .ok_or_else(|| "corrupt vaulted P-256 public key".to_string())?;

        // If caller passed a biometric public key field, verify it matches the vaulted enrolled P-256 key!
        if let Some(supplied_pk_hex) = input
            .biometric_p256_pubkey_hex
            .as_deref()
            .or(input.biometric_pubkey_hex.as_deref())
            .or(input.biometric_p256_spki_hex.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let Ok(supplied_bytes) = hex_decode(supplied_pk_hex) else {
                state.ledger.consent_blocks = state.ledger.consent_blocks.saturating_add(1);
                return Ok(json!({
                    "ok": false,
                    "error": "biometric_hardware_attestation_required",
                    "detail": "invalid biometric_pubkey_hex",
                }));
            };
            let Some(supplied_norm) = p256_normalize_uncompressed_pubkey(&supplied_bytes) else {
                state.ledger.consent_blocks = state.ledger.consent_blocks.saturating_add(1);
                return Ok(json!({
                    "ok": false,
                    "error": "biometric_hardware_attestation_required",
                    "detail": "supplied biometric_pubkey_hex is not a valid NIST P-256 public key",
                }));
            };
            if !ct_eq(&supplied_norm, &enrolled_p256_uncompressed) {
                state.ledger.consent_blocks = state.ledger.consent_blocks.saturating_add(1);
                return Ok(json!({
                    "ok": false,
                    "error": "biometric_hardware_attestation_required",
                    "detail": "supplied biometric_pubkey_hex does not match enrolled hardware-attested P-256 key",
                }));
            }
        }

        let Some(challenge_nonce) = input
            .biometric_challenge_nonce
            .as_deref()
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| is_valid_mesh_slug(s, 8, 128) && !s.contains(':'))
        else {
            state.ledger.consent_blocks = state.ledger.consent_blocks.saturating_add(1);
            return Ok(json!({
                "ok": false,
                "error": "biometric_hardware_attestation_required",
                "detail": "missing or invalid server-issued biometric_challenge_nonce",
            }));
        };

        let ts_ms = input
            .timestamp_ms
            .filter(|&v| v > 0)
            .unwrap_or_else(now_ffi_unix_ms);

        let bio_transcript = build_biometric_assertion_transcript(
            device_id,
            approval_id,
            &challenge_nonce,
            &payload_sha256,
            canonical_decision,
            ts_ms,
            &modality,
        );

        let Some(raw_p256_sig_hex) = input
            .biometric_assertion_sig_hex
            .as_deref()
            .or(input.biometric_assertion_p256_sig_hex.as_deref())
            .or(input.biometric_p256_sig_der_hex.as_deref())
            .or(input.biometric_p256_sig_raw_hex.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            state.ledger.consent_blocks = state.ledger.consent_blocks.saturating_add(1);
            return Ok(json!({
                "ok": false,
                "error": "biometric_hardware_attestation_required",
                "detail": "missing fresh P-256 ECDSA-SHA256 biometric_assertion_sig_hex",
            }));
        };

        let Ok(p256_sig_bytes) = hex_decode(raw_p256_sig_hex) else {
            state.ledger.consent_blocks = state.ledger.consent_blocks.saturating_add(1);
            return Ok(json!({
                "ok": false,
                "error": "biometric_hardware_attestation_required",
                "detail": "malformed hex in biometric_assertion_sig_hex",
            }));
        };

        if !p256_verify_sha256(
            &enrolled_p256_uncompressed,
            bio_transcript.as_bytes(),
            &p256_sig_bytes,
        ) {
            state.ledger.consent_blocks = state.ledger.consent_blocks.saturating_add(1);
            return Ok(json!({
                "ok": false,
                "error": "biometric_hardware_attestation_required",
                "detail": "NIST P-256 ECDSA-SHA256 signature verification failed over biometric_assertion_transcript",
            }));
        }

        let seed = state
            .vault
            .load_or_create_mesh_identity_seed()
            .map_err(|e| e.to_string())?;
        let transport_pk = ed25519_public_key(&seed);
        let transcript = build_approval_decision_transcript(
            approval_id,
            &payload_sha256,
            canonical_decision,
            ts_ms,
            &modality,
        );
        let sig_hex = hex_encode(&ed25519_sign(&seed, transcript.as_bytes()));
        let bio_pk_hex = hex_encode(&enrolled_p256_uncompressed);
        let bio_sig_hex = hex_encode(&p256_sig_bytes);

        let request_body = json!({
            "device_id": device_id,
            "payload_sha256": payload_sha256,
            "decision": canonical_decision,
            "timestamp_ms": ts_ms,
            "biometric_modality": modality,
            "signature_hex": sig_hex,
            "biometric_key_algorithm": BIOMETRIC_ALG_P256_ECDSA_SHA256,
            "biometric_pubkey_hex": bio_pk_hex,
            "biometric_p256_pubkey_hex": bio_pk_hex,
            "biometric_challenge_nonce": challenge_nonce,
            "biometric_assertion_sig_hex": bio_sig_hex,
            "biometric_p256_sig_der_hex": bio_sig_hex,
            "key_provenance": enrolled_hw.key_provenance,
        });
        let lan_bytes = serde_json::to_vec(&request_body)
            .map(|v| v.len() as u64)
            .unwrap_or(0);
        state
            .ledger
            .record_lan_egress(lan_bytes)
            .map_err(|e| e.to_string())?;

        Ok(json!({
            "ok": true,
            "approval_id": approval_id,
            "decision": canonical_decision,
            "biometric_modality": modality,
            "biometric_key_algorithm": BIOMETRIC_ALG_P256_ECDSA_SHA256,
            "key_provenance": enrolled_hw.key_provenance,
            "biometric_key_signature_valid": true,
            "hardware_attestation_verified": true,
            "biometric_verified": true,
            "biometric_pubkey_hex": bio_pk_hex,
            "biometric_challenge_nonce": challenge_nonce,
            "biometric_assertion_sig_hex": bio_sig_hex,
            "device_id": device_id,
            "device_public_key_hex": hex_encode(&transport_pk),
            "timestamp_ms": ts_ms,
            "request_body": request_body,
            "cloud_bytes_sent": 0,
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

/// Destroy a [`SwMobileHandle`], cancel all in-flight operations, drain active cross-thread
/// operations (skipping `drain_cv.wait` on same-thread callback reentry to prevent deadlock!),
/// quarantine the retired handle shell against ABA reuse, and zeroize the 32-byte vault key (`P0 #1`).
///
/// Safe to call with `NULL` or an already-destroyed handle (no-op).
///
/// # Safety
/// - `handle` must be `NULL` or a pointer previously returned by [`sw_mobile_init`].
#[no_mangle]
pub unsafe extern "C" fn sw_mobile_destroy(handle: *mut SwMobileHandle) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return;
        }
        let addr = handle as usize;

        let inner = {
            let Ok(mut reg) = handle_registry().lock() else {
                return;
            };
            let Some(removed) = reg.live.remove(&addr) else {
                // Unknown or already destroyed pointer — fail safely without double-free!
                return;
            };
            removed.destroying.store(true, Ordering::Release);
            removed.cancel_all.store(true, Ordering::Release);
            removed.cancel_epoch.fetch_add(1, Ordering::AcqRel);

            reg.retired_shells.push_back(addr);
            while reg.retired_shells.len() > RETIRED_HANDLE_QUARANTINE_CAP {
                if let Some(evicted_addr) = reg.retired_shells.pop_front() {
                    // SAFETY: `evicted_addr` was allocated via `Box::into_raw` in `sw_mobile_init`
                    // and removed from `live` `RETIRED_HANDLE_QUARANTINE_CAP` destroys ago.
                    unsafe {
                        let _ = Box::from_raw(evicted_addr as *mut SwMobileHandle);
                    }
                }
            }
            removed
        };

        inner.air_gap_controller.engage_hard_lock();
        if let Some(ref guard) = inner.gpu_guard {
            guard.pause_gpu_for_background();
        }

        let is_same_thread_callback =
            ACTIVE_CALLBACK_HANDLES.with(|stack| stack.borrow().contains(&inner.handle_id));

        if !is_same_thread_callback {
            let mut drain_guard = inner.drain_mu.lock().unwrap_or_else(|e| e.into_inner());
            while inner.active_ops.load(Ordering::Acquire) > 0 {
                drain_guard = inner
                    .drain_cv
                    .wait(drain_guard)
                    .unwrap_or_else(|e| e.into_inner());
            }
        }
        // Dropping `inner` here releases the registry's `Arc<SwMobileHandleInner>`:
        // - If `active_ops == 0`, `SwMobileHandleInner` + `EncryptedVault`'s `Zeroizing<[u8; 32]>`
        //   master key drop and zeroize immediately!
        // - If `is_same_thread_callback == true`, `SwMobileHandleInner` drops and zeroizes as soon
        //   as the enclosing `ScopedFfiOpGuard` unwinds on the current thread!
        drop(inner);
    }));
}

// ============================================================================
// Unlocked Voice & Micro-App Synthesis Pipelines (`P0 #1` & `P1 #5`)
// ============================================================================

struct DynamicOpCancelBridge<'a> {
    op: &'a ScopedFfiOpGuard,
    flag: AtomicBool,
}

impl<'a> DynamicOpCancelBridge<'a> {
    fn new(op: &'a ScopedFfiOpGuard) -> Self {
        Self {
            op,
            flag: AtomicBool::new(op.is_cancelled()),
        }
    }

    fn sync(&self) -> bool {
        if self.op.is_cancelled() {
            self.flag.store(true, Ordering::Release);
            true
        } else {
            self.flag.load(Ordering::Acquire)
        }
    }
}

fn execute_build_or_edit_unlocked(
    op: &ScopedFfiOpGuard,
    prompt: &str,
    target_app_id: Option<&str>,
    neural_override: Option<&str>,
    callback: UnifiedTokenCallback,
) -> Result<Value, String> {
    if prompt.trim().is_empty() && neural_override.is_none() {
        return Err("prompt or neural_bundle_json_utf8 must be provided".to_string());
    }
    if op.is_cancelled() {
        return Err("operation_cancelled: cancelled before start".to_string());
    }
    if !prompt.trim().is_empty() {
        screen_text_input(prompt)?;
    }

    // 1. Snapshot inputs under lock, then IMMEDIATELY drop `MutexGuard<MobileRuntimeState>`!
    let (privacy_mode, existing_bundle, expected_prev_version, has_live_builder) = {
        let state = lock_inner_state(&op.inner)?;
        let mode = state.ledger.privacy_mode;
        let existing = match target_app_id {
            Some(id) => {
                validate_app_id(id).map_err(|e| e.to_string())?;
                Some(state.vault.load_bundle(id).map_err(|e| e.to_string())?)
            }
            None => None,
        };
        let prev_ver = existing.as_ref().map_or(0, |b| b.version);
        let live_builder = neural_override.is_none()
            && state
                .neural
                .as_ref()
                .is_some_and(|rt| rt.has_builder() && rt.is_builder_fd_verified());
        (mode, existing, prev_ver, live_builder)
    };

    // 2. Run generation & invoke streaming token callbacks COMPLETELY UNLOCKED!
    let (candidate_bundle, inference_mode, builder_telemetry) = if has_live_builder {
        if let Some(mut checked_out) = CheckedOutNeuralGuard::checkout(&op.inner)? {
            let bridge = DynamicOpCancelBridge::new(op);
            let handle_id = op.inner.handle_id;
            let synth_res = checked_out
                .as_mut()?
                .synthesize_micro_app_with_lfm3_cancellable(
                    prompt,
                    existing_bundle.as_ref(),
                    Some(&bridge.flag),
                    |chunk| {
                        if bridge.sync() {
                            return Ok(false);
                        }
                        let keep_going = callback.invoke_unlocked(handle_id, chunk)?;
                        if !keep_going || bridge.sync() {
                            bridge.flag.store(true, Ordering::Release);
                            return Ok(false);
                        }
                        Ok(true)
                    },
                );
            drop(checked_out);

            match synth_res {
                Ok(outcome) => {
                    if bridge.sync() {
                        return Err("operation_cancelled: cancelled on completion".to_string());
                    }
                    let mode = outcome.telemetry.inference_mode;
                    (outcome.bundle, mode, Some(outcome.telemetry))
                }
                Err(NeuralError::Cancelled(reason)) => {
                    return Err(format!("operation_cancelled: {reason}"));
                }
                Err(err) => {
                    if bridge.sync() {
                        return Err("operation_cancelled: cancelled during fallback".to_string());
                    }
                    let fallback_bundle = synthesize_deterministic_unlocked(
                        op,
                        privacy_mode,
                        prompt,
                        existing_bundle.as_ref(),
                        None,
                        callback,
                    )?;
                    let telemetry = match err {
                        NeuralError::ValidationFailed { telemetry, .. } => *telemetry,
                        other => deterministic_builder_telemetry(other.to_string()),
                    };
                    (
                        fallback_bundle,
                        InferenceMode::DeterministicFallback,
                        Some(telemetry),
                    )
                }
            }
        } else {
            let b = synthesize_deterministic_unlocked(
                op,
                privacy_mode,
                prompt,
                existing_bundle.as_ref(),
                neural_override,
                callback,
            )?;
            (
                b,
                InferenceMode::DeterministicFallback,
                Some(deterministic_builder_telemetry(
                    "LFM3 builder busy with concurrent request".to_string(),
                )),
            )
        }
    } else {
        let b = synthesize_deterministic_unlocked(
            op,
            privacy_mode,
            prompt,
            existing_bundle.as_ref(),
            neural_override,
            callback,
        )?;
        let tel = if neural_override.is_none() {
            Some(deterministic_builder_telemetry(
                "LFM3-1.7B GGUF weights not loaded".to_string(),
            ))
        } else {
            None
        };
        (b, InferenceMode::DeterministicFallback, tel)
    };

    // 3. Final cancellation/destroy gate BEFORE acquiring lock to commit into `EncryptedVault`!
    if op.is_cancelled() {
        return Err("operation_cancelled: aborted before vault commit".to_string());
    }

    // 4. Re-acquire lock ONLY to CAS-commit `(expected_app_id, expected_prev_version)`!
    let mut state = lock_inner_state(&op.inner)?;
    if op.is_cancelled() {
        return Err("operation_cancelled: aborted before vault commit".to_string());
    }
    let cas_expectation = if existing_bundle.is_some() {
        Some(expected_prev_version)
    } else {
        // When creating a brand-new micro-app without `target_app_id`, compute expected version
        // from any existing bundle with the same synthesized slug (or `0` if new).
        let current_ver = state
            .vault
            .load_bundle_envelope(&candidate_bundle.id)
            .map(|env| env.version)
            .unwrap_or(0);
        Some(current_ver)
    };

    let persisted = state
        .vault
        .put_or_upgrade_bundle_cas(candidate_bundle, cas_expectation, privacy_mode)
        .map_err(|e| e.to_string())?;
    let effective_op_gen = if persisted.version > 1 {
        op.inner.op_generation.fetch_add(1, Ordering::AcqRel) + 1
    } else {
        op.inner.op_generation.load(Ordering::Acquire)
    };

    state.kv_cache_warm = true;
    let envelope = state
        .vault
        .load_bundle_envelope(&persisted.id)
        .map_err(|e| e.to_string())?;
    let data = state
        .vault
        .load_data(&persisted.id)
        .map_err(|e| e.to_string())?;
    let snapshot_versions = state
        .vault
        .list_snapshot_versions(&persisted.id)
        .map_err(|e| e.to_string())?;
    let rendered_state = render_app_state(&envelope.bundle, &data, None, None);

    Ok(json!({
        "ok": true,
        "op_generation": effective_op_gen,
        "inference_mode": inference_mode,
        "builder_telemetry": builder_telemetry,
        "bundle": envelope.bundle,
        "manifest_swl": envelope.manifest_swl,
        "snapshot_versions": snapshot_versions,
        "rendered_state": rendered_state
    }))
}

fn synthesize_deterministic_unlocked(
    op: &ScopedFfiOpGuard,
    privacy_mode: PrivacyMode,
    prompt: &str,
    existing_bundle: Option<&MicroAppBundle>,
    neural_override: Option<&str>,
    callback: UnifiedTokenCallback,
) -> Result<MicroAppBundle, String> {
    if op.is_cancelled() {
        return Err("operation_cancelled: cancelled before synthesis".to_string());
    }

    if callback.is_some() {
        let keep =
            callback.invoke_unlocked(op.inner.handle_id, "{\"status\":\"synthesizing\"}\n")?;
        if !keep || op.is_cancelled() {
            return Err("operation_cancelled: cancelled by token callback".to_string());
        }
    }

    let mut bundle = if let Some(raw_json) = neural_override {
        let mut parsed: MicroAppBundle = serde_json::from_str(raw_json)
            .map_err(|e| format!("invalid neural MicroAppBundle JSON: {e}"))?;
        if let Some(prev) = existing_bundle {
            parsed.id = prev.id.clone();
            parsed.version = prev.version.saturating_add(1);
        } else if parsed.version == 0 {
            parsed.version = 1;
        }
        parsed
    } else {
        synthesize_micro_app(prompt, existing_bundle, TIER2_BUILDER_MODEL_ID)
    };

    if let Some(prev) = existing_bundle {
        bundle.id = prev.id.clone();
        bundle.version = prev.version.saturating_add(1);
    }
    validate_micro_app_bundle(&bundle, privacy_mode).map_err(|e| e.to_string())?;

    if callback.is_some() {
        if let Ok(serialized) = serde_json::to_string(&bundle) {
            // Stream deterministic JSON in chunks unlocked so `on_token_v2` can cancel mid-stream!
            for chunk in serialized.as_bytes().chunks(256) {
                if op.is_cancelled() {
                    return Err("operation_cancelled: cancelled mid-stream".to_string());
                }
                if let Ok(piece) = std::str::from_utf8(chunk) {
                    let keep = callback.invoke_unlocked(op.inner.handle_id, piece)?;
                    if !keep || op.is_cancelled() {
                        return Err("operation_cancelled: cancelled by token callback".to_string());
                    }
                }
            }
        }
    }

    if op.is_cancelled() {
        return Err("operation_cancelled: cancelled after streaming".to_string());
    }
    Ok(bundle)
}

fn deterministic_builder_telemetry(reason: String) -> NeuralTelemetry {
    NeuralTelemetry {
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
        fallback_reason: Some(reason),
    }
}

fn execute_voice_command_unlocked(
    op: &ScopedFfiOpGuard,
    transcript: &str,
    active_app_id: Option<&str>,
    callback: UnifiedTokenCallback,
) -> Result<Value, String> {
    if transcript.trim().is_empty() {
        return Err("transcript_utf8 must not be empty".to_string());
    }
    if let Some(aid) = active_app_id {
        validate_app_id(aid).map_err(|e| e.to_string())?;
    }
    if op.is_cancelled() {
        return Err("operation_cancelled: cancelled before voice routing".to_string());
    }

    // 1. Snapshot installed app IDs under lock, then run FunctionGemma routing UNLOCKED!
    let existing_ids = {
        let state = lock_inner_state(&op.inner)?;
        state
            .vault
            .list_app_ids()
            .map_err(|e| format!("failed to list installed micro-apps: {e}"))?
    };

    let bridge = DynamicOpCancelBridge::new(op);
    let route_outcome = if let Some(mut checked_out) = CheckedOutNeuralGuard::checkout(&op.inner)? {
        let res = checked_out
            .as_mut()?
            .route_voice_with_functiongemma_cancellable(
                transcript,
                active_app_id,
                &existing_ids,
                Some(&bridge.flag),
            );
        drop(checked_out);
        match res {
            Ok(outcome) => outcome,
            Err(NeuralError::Cancelled(reason)) => {
                return Err(format!("operation_cancelled: {reason}"));
            }
            Err(e) => return Err(e.to_string()),
        }
    } else {
        let command = crate::voice_router::route_voice_intent_deterministic_with_active(
            transcript.trim(),
            active_app_id,
            &existing_ids,
        );
        crate::neural::NeuralRouteOutcome {
            command,
            raw_output: None,
            telemetry: NeuralTelemetry {
                inference_mode: InferenceMode::DeterministicFallback,
                model_id: "deterministic-local-router".to_string(),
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
                fallback_reason: Some("router busy with concurrent request".to_string()),
            },
        }
    };

    if bridge.sync() {
        return Err("operation_cancelled: cancelled after voice routing".to_string());
    }

    let tool = route_outcome.command.tool;
    let args = route_outcome.command.arguments.clone();

    // Precheck foreground guardrail under a short lock.
    {
        let mut state = lock_inner_state(&op.inner)?;
        if route_outcome.telemetry.inference_mode == InferenceMode::NeuralLive {
            state.kv_cache_warm = true;
        }
        let precheck_foreground = if tool == MobileToolName::RequestForegroundConsent {
            true
        } else {
            state.app_in_foreground && op.inner.app_in_foreground_atomic.load(Ordering::Acquire)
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
    }

    // 2. For `CreateMicroApp` and `EditMicroApp`, execute synthesis + streaming callbacks UNLOCKED!
    match tool {
        MobileToolName::CreateMicroApp => {
            let prompt = args
                .get("prompt")
                .and_then(Value::as_str)
                .filter(|s| s.trim().len() >= transcript.trim().len())
                .unwrap_or(transcript);
            let mut build_val = execute_build_or_edit_unlocked(op, prompt, None, None, callback)?;
            let builder_mode = build_val
                .get("inference_mode")
                .and_then(|v| serde_json::from_value::<InferenceMode>(v.clone()).ok())
                .unwrap_or(InferenceMode::DeterministicFallback);
            let overall_mode = if builder_mode == InferenceMode::NeuralLive {
                InferenceMode::NeuralLive
            } else {
                InferenceMode::DeterministicFallback
            };
            if let Some(obj) = build_val.as_object_mut() {
                obj.insert("tool".to_string(), json!(tool));
                obj.insert("inference_mode".to_string(), json!(overall_mode));
                obj.insert("command".to_string(), json!(route_outcome.command));
                obj.insert(
                    "router_telemetry".to_string(),
                    json!(route_outcome.telemetry),
                );
            }
            return Ok(build_val);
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
            let mut build_val =
                execute_build_or_edit_unlocked(op, instruction, Some(&target_id), None, callback)?;
            let builder_mode = build_val
                .get("inference_mode")
                .and_then(|v| serde_json::from_value::<InferenceMode>(v.clone()).ok())
                .unwrap_or(InferenceMode::DeterministicFallback);
            let overall_mode = if builder_mode == InferenceMode::NeuralLive {
                InferenceMode::NeuralLive
            } else {
                InferenceMode::DeterministicFallback
            };
            if let Some(obj) = build_val.as_object_mut() {
                obj.insert("tool".to_string(), json!(tool));
                obj.insert("inference_mode".to_string(), json!(overall_mode));
                obj.insert("command".to_string(), json!(route_outcome.command));
                obj.insert(
                    "router_telemetry".to_string(),
                    json!(route_outcome.telemetry),
                );
            }
            return Ok(build_val);
        }
        _ => {}
    }

    // 3. Non-streaming local tools execute fast under lock.
    let mut state = lock_inner_state(&op.inner)?;
    match tool {
        MobileToolName::CreateMicroApp | MobileToolName::EditMicroApp => {
            unreachable!("handled unlocked above")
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
            let action_result =
                execute_action(&state.vault, &bundle, &dispatch_req).map_err(|e| e.to_string())?;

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
            let new_gen = op.inner.op_generation.fetch_add(1, Ordering::AcqRel) + 1;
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
                "op_generation": new_gen,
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
            "whole_app_zero_egress_verified": state.ledger.whole_app_zero_egress_verified,
            "strict_snapshot": StrictPrivacySnapshot::from_ledger(&state.ledger),
            "ledger": state.ledger,
        })),
        MobileToolName::SwitchModelTier => {
            let requested_tier = args
                .get("tier")
                .and_then(Value::as_str)
                .unwrap_or("tier2_builder_1gb");
            let device = state.device_profile.clone();
            let switch_res = {
                let MobileRuntimeState {
                    ref mut neural,
                    ref mut ledger,
                    ref mut active_tier,
                    ref mut active_model_loaded,
                    ..
                } = *state;
                let rt = neural
                    .as_mut()
                    .ok_or_else(|| "neural runtime busy".to_string())?;
                match rt.switch_model_tier_by_name(requested_tier, &device, ledger) {
                    Ok(rep) => {
                        *active_tier = rep.active_tier;
                        *active_model_loaded = rep.router_loaded || rep.builder_loaded;
                        Ok(rep)
                    }
                    Err(e) => Err(e),
                }
            };
            state.refresh_cached_neural_status();
            match switch_res {
                Ok(switch_report) => {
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
                        "neural": state.current_neural_status(),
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
                    "neural": state.current_neural_status(),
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
            let hw = probe_host_device_profile(state.ledger.privacy_mode);
            apply_foreground_profile_refresh(&mut state.device_profile, &hw);
            let (thermal_measured, thermal_state) =
                diagnose_environment_thermal_fields(hw.thermal_measured, hw.thermal_state);
            Ok(json!({
                "ok": true,
                "tool": tool,
                "inference_mode": route_outcome.telemetry.inference_mode,
                "command": route_outcome.command,
                "router_telemetry": route_outcome.telemetry,
                "scope": scope,
                "airgapped": state.ledger.is_airgapped(),
                "app_in_foreground": state.app_in_foreground,
                "thermal_measured": thermal_measured,
                "thermal_state": thermal_state,
                "ram_measured": state.device_profile.ram_measured,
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
            let refreshed = probe_host_device_profile(state.ledger.privacy_mode);
            let plan = build_recommend_model_plan(&state.device_profile, &refreshed, &args);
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
            if apply && state.device_profile.thermal_measured {
                let thermal = state.device_profile.thermal_state;
                let ctx_override = match thermal {
                    ThermalState::Critical => Some(2_048usize),
                    ThermalState::Serious => {
                        Some((state.runtime_plan.max_context_tokens / 2).max(4_096))
                    }
                    _ => None,
                };
                if let Some(ref mut neural) = state.neural {
                    let _ = neural.on_thermal_change(thermal);
                    if let Some(ctx) = ctx_override {
                        neural.set_builder_max_context(ctx);
                    }
                }
                state.refresh_cached_neural_status();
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
                "neural": state.current_neural_status(),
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
            if state.device_profile.thermal_measured
                && state.device_profile.thermal_state == ThermalState::Critical
            {
                steps.push(
                    "Device thermal state is Critical: remain on tier1_router_only until cooled."
                        .to_string(),
                );
            }
            if !state.app_in_foreground {
                steps.push(
                    "App is backgrounded: resume foreground before Metal/Vulkan or peripheral access."
                        .to_string(),
                );
            }
            if state.ledger.is_airgapped() {
                steps.push(
                    "Privacy mode is sovereign_device_only: enable AllowPrivateLanPairing before LAN endpoint access."
                        .to_string(),
                );
            }
            if steps.is_empty() {
                steps.push(
                    "Mobile runtime healthy: verify pinned GGUF SHA-256 digests and active tier."
                        .to_string(),
                );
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
            let gpu_bg = state.neural.as_ref().map_or(
                !state.app_in_foreground,
                MobileNeuralRuntime::is_backgrounded,
            );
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
                "gpu_backgrounded": gpu_bg,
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
            // Explicit user-initiated voice/tool download unlocks the single verified download window if not hard-locked by OS backgrounding.
            let explicit_unlock = args
                .get("unlock_verified_download_window")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if explicit_unlock {
                state.ledger.unlock_verified_download_window();
            }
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
            let switch_res = {
                let MobileRuntimeState {
                    ref mut neural,
                    ref mut ledger,
                    ref mut active_tier,
                    ref mut active_model_loaded,
                    ..
                } = *state;
                let rt = neural
                    .as_mut()
                    .ok_or_else(|| "neural runtime busy".to_string())?;
                match rt.switch_model_tier_by_name(slug, &device, ledger) {
                    Ok(rep) => {
                        *active_tier = rep.active_tier;
                        *active_model_loaded = rep.router_loaded || rep.builder_loaded;
                        Ok(rep)
                    }
                    Err(e) => Err(e),
                }
            };
            state.refresh_cached_neural_status();
            match switch_res {
                Ok(switch_report) => Ok(json!({
                    "ok": true,
                    "tool": tool,
                    "inference_mode": route_outcome.telemetry.inference_mode,
                    "command": route_outcome.command,
                    "router_telemetry": route_outcome.telemetry,
                    "switch_report": switch_report,
                    "active_tier": state.active_tier,
                    "neural": state.current_neural_status(),
                })),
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
            let active_router = state
                .neural
                .as_ref()
                .and_then(|n| n.router_model_id().map(str::to_string));
            let active_builder = state
                .neural
                .as_ref()
                .and_then(|n| n.builder_model_id().map(str::to_string));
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
            let mut builder_ctx = 8_192usize;
            if let Some(ref mut neural) = state.neural {
                if let Some(ctx) = args.get("ctx_size").and_then(Value::as_u64) {
                    neural.set_builder_max_context(ctx as usize);
                }
                builder_ctx = neural.builder_max_context();
            }
            state.refresh_cached_neural_status();
            Ok(json!({
                "ok": true,
                "tool": tool,
                "inference_mode": route_outcome.telemetry.inference_mode,
                "command": route_outcome.command,
                "router_telemetry": route_outcome.telemetry,
                "backend": args.get("backend").cloned().unwrap_or(json!("auto")),
                "kv_precision": args.get("kv_precision").cloned().unwrap_or(json!("rotated_q4_0")),
                "router_kv_precision": "q8_0",
                "builder_max_context": builder_ctx,
                "neural": state.current_neural_status(),
            }))
        }
        MobileToolName::RequestForegroundConsent => {
            let interface_name = args
                .get("interface_name")
                .and_then(Value::as_str)
                .unwrap_or("");
            let reason = args.get("reason").and_then(Value::as_str).unwrap_or("");
            let user_confirmed = args.get("user_confirmed").and_then(Value::as_bool);
            let foreground = state.app_in_foreground
                && op.inner.app_in_foreground_atomic.load(Ordering::Acquire);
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

fn read_c_str<'a>(ptr: *const c_char) -> Result<&'a str, String> {
    if ptr.is_null() {
        return Err("null C string pointer".to_string());
    }
    // SAFETY: Caller guarantees valid NUL-terminated C string.
    let cstr = unsafe { CStr::from_ptr(ptr) };
    cstr.to_str()
        .map_err(|_| "invalid UTF-8 in C string argument".to_string())
}

fn read_c_str_capped<'a>(ptr: *const c_char, max_bytes: usize) -> Result<&'a str, String> {
    if ptr.is_null() {
        return Err("null C string pointer".to_string());
    }
    let mut len = 0usize;
    // SAFETY: Caller guarantees `ptr` points to a valid NUL-terminated buffer; scan stops at `max_bytes + 1`.
    unsafe {
        let base = ptr.cast::<u8>();
        while len <= max_bytes {
            if *base.add(len) == 0 {
                break;
            }
            len += 1;
        }
        if len > max_bytes {
            return Err(format!(
                "C string argument exceeds maximum size ({max_bytes} bytes)"
            ));
        }
        let slice = std::slice::from_raw_parts(base, len);
        std::str::from_utf8(slice).map_err(|_| "invalid UTF-8 in C string argument".to_string())
    }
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
        Ok(Err(msg)) => {
            let is_cancelled = msg.starts_with("operation_cancelled");
            if is_cancelled {
                json!({
                    "ok": false,
                    "cancelled": true,
                    "error": "operation_cancelled",
                    "detail": msg,
                })
            } else {
                json!({ "ok": false, "error": msg })
            }
        }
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

pub(crate) fn apply_memory_warning_profile_refresh(
    profile: &mut MobileDeviceProfile,
    fresh: &MobileDeviceProfile,
) {
    profile.total_ram_mb = fresh.total_ram_mb;
    if fresh.ram_measured {
        profile.available_ram_mb = fresh.available_ram_mb;
        profile.ram_measured = true;
    } else {
        profile.ram_measured = false;
        profile.available_ram_mb = 0;
    }
}

pub(crate) fn apply_foreground_profile_refresh(
    profile: &mut MobileDeviceProfile,
    fresh: &MobileDeviceProfile,
) {
    apply_memory_warning_profile_refresh(profile, fresh);
    if fresh.thermal_measured {
        profile.thermal_state = fresh.thermal_state;
        profile.thermal_measured = true;
    } else {
        profile.thermal_measured = false;
    }
}

pub(crate) fn diagnose_environment_thermal_fields(
    thermal_measured: bool,
    thermal_state: ThermalState,
) -> (bool, Value) {
    let state_val = if thermal_measured {
        serde_json::to_value(thermal_state).unwrap_or_else(|_| json!("unmeasured"))
    } else {
        json!("unmeasured")
    };
    (thermal_measured, state_val)
}

pub(crate) fn build_recommend_model_plan(
    state_profile: &MobileDeviceProfile,
    refreshed: &MobileDeviceProfile,
    _caller_args: &Value,
) -> crate::voice_router::MobileRuntimePlan {
    let mut profile = state_profile.clone();
    profile.total_ram_mb = refreshed.total_ram_mb;
    profile.ram_measured = refreshed.ram_measured;
    profile.available_ram_mb = if refreshed.ram_measured {
        refreshed.available_ram_mb
    } else {
        0
    };
    plan_mobile_runtime(&profile)
}

#[cfg(test)]
pub(crate) unsafe fn sw_mobile_seed_device_profile_for_test(
    handle: *mut SwMobileHandle,
    available_ram_mb: u64,
    ram_measured: bool,
    thermal_state: ThermalState,
    thermal_measured: bool,
) {
    if let Ok(op) = acquire_ffi_op(handle, false) {
        if let Ok(mut state) = lock_inner_state(&op.inner) {
            state.device_profile.available_ram_mb = available_ram_mb;
            state.device_profile.ram_measured = ram_measured;
            state.device_profile.thermal_state = thermal_state;
            state.device_profile.thermal_measured = thermal_measured;
            state.runtime_plan = plan_mobile_runtime(&state.device_profile);
        }
    }
}

#[cfg(test)]
pub(crate) unsafe fn sw_mobile_set_active_models_for_test(
    handle: *mut SwMobileHandle,
    router_model_id: Option<&str>,
    builder_model_id: Option<&str>,
) {
    if let Ok(op) = acquire_ffi_op(handle, false) {
        if let Ok(mut state) = lock_inner_state(&op.inner) {
            if let Some(ref mut neural) = state.neural {
                neural.set_active_model_ids_for_test(router_model_id, builder_model_id);
            }
            state.refresh_cached_neural_status();
        }
    }
}
