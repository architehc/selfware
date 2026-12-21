//! Conformance tests for `formal/SubstrateHonestyBounds.lean`.
//!
//! Checks all 5 rows of `formal/substrate_honesty_table.json` and invariants `S1`–`S5`,
//! distinguishing live production functions, test-exposed FFI boundary wrappers, and the
//! historical pre-M6 counterexample row:
//! - `("label", "neural")` -> `serde_json::to_value(InferenceMode::NeuralLive)` (`"neural_live"`).
//! - `("label", "deterministic")` -> `health_diagnostics::execute_health_interaction(...)` on an
//!   unloaded `MobileNeuralRuntime` + `EncryptedVault`, verifying `S1`
//!   (`"inference_mode": "deterministic_fallback"`, never `"neural_live"`) and `S2`
//!   (`"fallback_reason"` retained as a non-empty string).
//! - `("code", "panic")` -> unwinding panic exercised through `ffi::run_json_ffi_boundary_for_test`
//!   (thin test entry point around `ffi::json_ffi_boundary`), verifying
//!   `"error_code": "ffi_panic_caught"` and `"panic_caught": true`.
//! - `("code", "poison")` -> poisoned `std::sync::Mutex<u32>` formatted via
//!   `ffi::format_mutex_poisoned_ffi_error` and passed through `ffi::run_json_ffi_boundary_for_test`
//!   (`"error_code": "mutex_poisoned"`, distinct from `"ffi_panic_caught"`).
//! - `("historical_pre_m6_collision", "panic")` -> historical pre-M6 counterexample check
//!   (`SwMobileInitErrorCode::MutexPoisoned.as_str()`), confirming `panic_code != historical_pre_m6_collision`.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::json;

use selfware_mobile::ffi::{
    ffi_mutex_poisoned_error_code, ffi_panic_caught_error_code, format_mutex_poisoned_ffi_error,
    run_json_ffi_boundary_for_test, SwMobileInitErrorCode,
};
use selfware_mobile::health_diagnostics::{execute_health_interaction, EphemeralHealthSession};
use selfware_mobile::neural::{InferenceMode, MobileNeuralRuntime, NeuralTelemetry};
use selfware_mobile::vault::EncryptedVault;
use selfware_mobile::{MobileDeviceProfile, MobilePlatform, PrivacyMode, ThermalState};

struct ScopedVaultDir(PathBuf);

impl ScopedVaultDir {
    fn new(tag: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "sw_formal_substrate_honesty_{tag}_{}_{nanos}_{seq}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("create temp vault dir");
        Self(dir)
    }
}

impl Drop for ScopedVaultDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn sample_device_profile() -> MobileDeviceProfile {
    MobileDeviceProfile {
        platform: MobilePlatform::Ios,
        total_ram_mb: 8_192,
        available_ram_mb: 4_096,
        ram_measured: true,
        performance_cores: 4,
        efficiency_cores: 4,
        has_metal: true,
        has_vulkan: false,
        thermal_state: ThermalState::Nominal,
        thermal_measured: true,
        low_power_mode: false,
        low_power_measured: true,
        privacy_mode: PrivacyMode::SovereignDeviceOnly,
    }
}

#[test]
fn substrate_honesty_table_drives_real_production_health_and_ffi_boundaries() {
    let raw = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../formal/substrate_honesty_table.json"
    ));
    let rows: Vec<[String; 3]> =
        serde_json::from_str(raw).expect("formal/substrate_honesty_table.json must parse");
    assert_eq!(rows.len(), 5, "expected all 5 Lean substrate honesty rows");

    // Prepare real encrypted vault + unloaded runtime for live `execute_health_interaction`.
    let vault_dir = ScopedVaultDir::new("table_conformance");
    let key = EncryptedVault::generate_device_key();
    let vault =
        EncryptedVault::open_with_zeroizing_key(&vault_dir.0, key).expect("open real vault");
    let profile = sample_device_profile();
    let mut runtime =
        MobileNeuralRuntime::with_isolated_gpu_guard(PrivacyMode::SovereignDeviceOnly);
    let mut eph = EphemeralHealthSession::default();

    let mut observed_panic_code: Option<String> = None;
    let mut observed_poison_code: Option<String> = None;
    let mut observed_historical_collision: Option<String> = None;

    for [kind, key, expected] in &rows {
        let actual: String = match (kind.as_str(), key.as_str()) {
            ("label", "neural") => serde_json::to_value(InferenceMode::NeuralLive)
                .expect("serialize InferenceMode::NeuralLive")
                .as_str()
                .expect("InferenceMode::NeuralLive string")
                .to_string(),
            ("label", "deterministic") => {
                // S1 + S2: Drive real `execute_health_interaction` without loaded GGUF weights.
                let resp = execute_health_interaction(
                    &vault,
                    PrivacyMode::SovereignDeviceOnly,
                    &profile,
                    &mut runtime,
                    &mut eph,
                    r#"{"prompt":"mild seasonal nasal congestion","persistence_mode":"ephemeral_burn"}"#,
                )
                .expect("real execute_health_interaction deterministic fallback");
                let mode = resp["inference_mode"]
                    .as_str()
                    .expect("inference_mode must be a string")
                    .to_string();
                assert_ne!(
                    mode, "neural_live",
                    "S1: deterministic fallback must never wear neural_live"
                );
                let reason = resp["fallback_reason"]
                    .as_str()
                    .expect("S2: fallback_reason must be present as a string on fallback");
                assert!(
                    !reason.trim().is_empty(),
                    "S2: fallback_reason must be non-empty on deterministic fallback"
                );
                mode
            }
            ("code", "panic") => {
                // S4 + S5: Real unwinding panic caught by production `json_ffi_boundary`.
                let payload = run_json_ffi_boundary_for_test(|| {
                    panic!("real unwind across ffi boundary");
                });
                assert_eq!(
                    payload["ok"], false,
                    "S4: caught panic must never report ok"
                );
                assert_eq!(payload["panic_caught"], true, "{payload}");
                assert_eq!(payload["mutex_poisoned"], false, "{payload}");
                let code = payload["error_code"]
                    .as_str()
                    .expect("panic payload must carry error_code")
                    .to_string();
                assert_eq!(code, SwMobileInitErrorCode::FfiPanicCaught.as_str());
                assert_eq!(code, ffi_panic_caught_error_code());
                observed_panic_code = Some(code.clone());
                code
            }
            ("code", "poison") => {
                // S4 + S5: Poison a real `std::sync::Mutex<u32>` and pass its formatted error
                // through production `json_ffi_boundary`.
                let mu = Mutex::new(7u32);
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let _guard = mu.lock().expect("lock before poison");
                    panic!("deliberately poison std::sync::Mutex");
                }));
                assert!(
                    mu.is_poisoned(),
                    "std::sync::Mutex must be genuinely poisoned"
                );
                let poison_err = mu
                    .lock()
                    .expect_err("locking poisoned mutex must return PoisonError");
                let formatted = format_mutex_poisoned_ffi_error(&format!(
                    "mobile runtime state lock poisoned: {poison_err}"
                ));

                let payload = run_json_ffi_boundary_for_test(|| Err(formatted));
                assert_eq!(payload["ok"], false, "{payload}");
                assert_eq!(
                    payload["panic_caught"], false,
                    "genuine mutex poison must set panic_caught=false: {payload}"
                );
                assert_eq!(
                    payload["mutex_poisoned"], true,
                    "genuine mutex poison must set mutex_poisoned=true: {payload}"
                );
                let code = payload["error_code"]
                    .as_str()
                    .expect("poison payload must carry error_code")
                    .to_string();
                assert_eq!(code, SwMobileInitErrorCode::MutexPoisoned.as_str());
                assert_eq!(code, ffi_mutex_poisoned_error_code());
                observed_poison_code = Some(code.clone());
                code
            }
            ("historical_pre_m6_collision", "panic") => {
                observed_historical_collision = Some(expected.clone());
                // Historical pre-M6 counterexample (`SubstrateHonesty.buggyBoundaryCode`) folded
                // caught panics into `SwMobileInitErrorCode::MutexPoisoned`.
                SwMobileInitErrorCode::MutexPoisoned.as_str().to_string()
            }
            (other_kind, other_key) => {
                panic!("unknown row in formal/substrate_honesty_table.json: ({other_kind}, {other_key})")
            }
        };

        assert_eq!(
            &actual, expected,
            "Lean/Rust production substrate mismatch at ({kind}, {key})"
        );
    }

    let panic_code = observed_panic_code.expect("table must exercise (code, panic)");
    let poison_code = observed_poison_code.expect("table must exercise (code, poison)");
    let historical_collision = observed_historical_collision
        .expect("table must exercise (historical_pre_m6_collision, panic)");
    assert_ne!(
        panic_code, poison_code,
        "S5: production FFI panic code must be distinct from mutex_poisoned"
    );
    assert_ne!(
        panic_code, historical_collision,
        "S5: production FFI panic code must not regress to historical pre-M6 collision"
    );
}

#[test]
fn s1_to_s5_pass_through_and_telemetry_reason_retention_hold_in_production() {
    // S3: `boundary_pass_through` — successful body passes through `json_ffi_boundary` unchanged.
    let ok_payload = run_json_ffi_boundary_for_test(|| {
        Ok(json!({
            "ok": true,
            "probe": "s3_boundary_pass_through",
            "count": 3
        }))
    });
    assert_eq!(ok_payload["ok"], true);
    assert_eq!(ok_payload["probe"], "s3_boundary_pass_through");
    assert_eq!(ok_payload["count"], 3);
    assert!(ok_payload.get("error_code").is_none());
    assert!(ok_payload.get("panic_caught").is_none());

    // S1 + S2 on production `NeuralTelemetry::deterministic_fallback`:
    let tel = NeuralTelemetry::deterministic_fallback(
        "lfm3-1.7b-gsq-1gb",
        "model weights not loaded".to_string(),
    );
    assert_eq!(tel.inference_mode, InferenceMode::DeterministicFallback);
    assert_eq!(
        serde_json::to_value(tel.inference_mode).unwrap(),
        json!("deterministic_fallback")
    );
    assert_eq!(
        tel.fallback_reason.as_deref(),
        Some("model weights not loaded")
    );
}
