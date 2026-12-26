//! Conformance and FFI integration tests for the mobile halves of the top-4 formal models:
//! `formal/ApprovalTranscriptLifecycleBounds.lean` and
//! `formal/VaultKeyEpochCrashRecoveryBounds.lean`.
//!
//! States explicitly which `selfware_mobile` functions, test-local staging helpers, and shipped
//! C99 FFI entry points each test exercises:
//! - `formal/approval_transcript_lifecycle_table.json` (`155` rows):
//!   - `3` `prefix` rows check domain-separation transcript prefix constants;
//!   - `11` `card_field`, `7` `ack_field`, and `6` `toctou_field` rows exercise
//!     `build_approval_card_transcript`, `build_approval_decide_ack_transcript`,
//!     `build_approval_decide_ack_toctou_transcript`, and `ed25519_verify`;
//!   - `128` `lifecycle` rows exercise `parse_and_verify_mesh_pending_approval_card_at`,
//!     `parse_and_verify_mesh_approval_decide_ack_at`,
//!     `parse_and_verify_signed_mesh_decide_response_with_card_pin`,
//!     `parse_and_verify_signed_mesh_decide_response_with_card_pin_at` (testing both card expiry
//!     `<` / `==` boundaries and both parameter-driven and wire-driven `preview_sandbox`), and
//!     `MeshApprovalLifecycleOutcome::consume`.
//! - `shipped_ffi_decide_remote_approval_and_decide_ack_verifier_enforce_all_six_gates` exercises
//!   the shipped C99 FFI entry points `sw_mobile_init`, `sw_mobile_pair_lan_node`,
//!   `sw_mobile_decide_remote_approval`, `sw_mobile_record_network_outcome`, and
//!   `sw_mobile_destroy` across valid `"once"` (`workspace_files` + `closure`), valid `"deny"`,
//!   forged `desktop_signature_hex`, forged/missing `desktop_toctou_signature_hex`, mismatched
//!   `toctou_mode`, preview-sandbox cards/acks, and expired cards/acks.
//! - `formal/vault_key_epoch_crash_recovery_table.json` (`55` rows):
//!   - `8` `phase` rows check `MigrationEngine::inspect_vault_health` (idle) and
//!     `MigrationStatus` serde round-trips;
//!   - `32` `recovery` rows stage on-disk crash fixtures via a test-local helper
//!     (`stage_local_migration_crash_fixture`) using `EncryptedVault::write_scoped_encrypted_bytes`
//!     and exercise the public production recovery entry points
//!     `MigrationEngine::recover_interrupted_migration` (verifying pre-swap inode preservation on
//!     Unix), `MigrationEngine::load_manifest`, and `MigrationEngine::inspect_vault_health`;
//!   - `10` `rotation` rows stage interrupted dual-journal rotation fixtures via a test-local
//!     helper (`stage_local_key_rotation_crash_fixture`) and exercise only the public production
//!     APIs `EncryptedVault::rotate_vault_key`,
//!     `EncryptedVault::recover_interrupted_key_rotation`, and
//!     `EncryptedVault::recover_vault_key_rotation`;
//!   - `5` `fence` rows exercise `EncryptedVault::acquire_flock` and
//!     `EncryptedVault::save_data` key-epoch write fences.

use std::collections::BTreeMap;
use std::ffi::{CStr, CString};
use std::os::raw::c_char;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use selfware_mobile::ed25519_mesh::{
    build_approval_card_transcript_v2, build_approval_decide_ack_toctou_transcript_v2,
    build_approval_decide_ack_transcript_v2, build_biometric_assertion_transcript,
    build_hardware_biometric_attestation_transcript, build_paired_ack_transcript,
    ed25519_fingerprint_hex, ed25519_public_key, ed25519_sign, ed25519_verify, hex_encode,
    p256_encode_der_signature, p256_public_key_uncompressed, p256_sign_sha256_rfc6979,
    parse_and_verify_mesh_approval_decide_ack_at, parse_and_verify_mesh_pending_approval_card_at,
    parse_and_verify_mesh_pending_approval_card_typed_at,
    parse_and_verify_signed_mesh_decide_response_with_card_pin,
    parse_and_verify_signed_mesh_decide_response_with_card_pin_at, sha256_hex,
    MeshApprovalLifecycleOutcome, MeshApprovalToctouMode, MeshPairingUri,
    MeshPendingApprovalCardError,
};
use selfware_mobile::ffi::{
    seed_trusted_p256_attestation_root_for_vault, sw_mobile_decide_remote_approval,
    sw_mobile_destroy, sw_mobile_free_string, sw_mobile_init, sw_mobile_pair_lan_node,
    sw_mobile_record_network_outcome,
};
use selfware_mobile::migrations::{
    MigrationEngine, MigrationOptions, MigrationReceipt, MigrationStatus, VaultManifest,
    CURRENT_VAULT_SCHEMA_VERSION, MIGRATION_STAGING_DIR, VAULT_MANIFEST_AAD,
    VAULT_MANIFEST_FILENAME,
};
use selfware_mobile::user_prefs::{
    UserPreferences, UserPreferencesStore, USER_PREFS_AAD, USER_PREFS_FILENAME,
};
use selfware_mobile::vault::{EncryptedVault, MicroAppDataStore, VaultError, VaultLockMode};
use selfware_mobile::{synthesize_micro_app, PrivacyMode, TIER2_BUILDER_MODEL_ID};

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
            "sw_formal_top4_mobile_{tag}_{}_{nanos}_{seq}",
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

fn parse_rows(json: &str) -> Vec<[String; 3]> {
    let rows: Vec<[String; 3]> =
        serde_json::from_str(json).expect("formal table must be 3-column JSON");
    assert!(!rows.is_empty());
    rows
}

fn parse_kv(spec: &str) -> BTreeMap<String, String> {
    spec.split(';')
        .filter_map(|pair| pair.split_once('='))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn parse_migration_phase(spec: &str) -> Option<MigrationStatus> {
    if spec == "idle" {
        None
    } else {
        Some(
            serde_json::from_str(&format!("\"{spec}\""))
                .unwrap_or_else(|e| panic!("unknown MigrationStatus phase {spec}: {e}")),
        )
    }
}

#[test]
fn approval_transcript_table_matches_rust_builders_and_lifecycle_invariants() {
    let rows = parse_rows(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../formal/approval_transcript_lifecycle_table.json"
    )));
    assert_eq!(
        rows.len(),
        158,
        "12 card + 8 ack + 7 toctou + 3 prefix + 128 lifecycle"
    );

    let desktop_sk = [0x42u8; 32];
    let desktop_pk = ed25519_public_key(&desktop_sk);
    let desktop_pk_hex = hex_encode(&desktop_pk);
    let hub_id = &desktop_pk_hex[..16];
    let approval_id = "approval-1";
    let device_id = "device-1";
    let tool_name = "shell_exec";
    let risk_label = "medium";
    let summary = "summary text";
    let preview = "preview text";
    let payload_sha = "ab".repeat(32);
    let nonce = "challenge_nonce_01";
    let created_ms = 1_000u64;
    let commit_ms = 3_000u64;

    let base_card_tx = build_approval_card_transcript_v2(
        hub_id,
        approval_id,
        tool_name,
        risk_label,
        summary,
        preview,
        &payload_sha,
        nonce,
        MeshApprovalToctouMode::WorkspaceFiles,
        created_ms,
        5_000,
        false,
    );
    let base_card_sig = ed25519_sign(&desktop_sk, base_card_tx.as_bytes());
    assert!(ed25519_verify(
        &desktop_pk,
        base_card_tx.as_bytes(),
        &base_card_sig
    ));

    let base_ack_tx = build_approval_decide_ack_transcript_v2(
        hub_id,
        approval_id,
        device_id,
        "approve_once",
        &payload_sha,
        nonce,
        commit_ms,
        false,
    );
    let base_ack_sig = ed25519_sign(&desktop_sk, base_ack_tx.as_bytes());
    assert!(ed25519_verify(
        &desktop_pk,
        base_ack_tx.as_bytes(),
        &base_ack_sig
    ));

    let base_toctou_tx = build_approval_decide_ack_toctou_transcript_v2(
        hub_id,
        approval_id,
        device_id,
        "once",
        &payload_sha,
        nonce,
        MeshApprovalToctouMode::Closure,
        true,
        false,
        true,
        true,
        true,
        commit_ms,
        false,
    );
    let base_toctou_sig = ed25519_sign(&desktop_sk, base_toctou_tx.as_bytes());
    assert!(ed25519_verify(
        &desktop_pk,
        base_toctou_tx.as_bytes(),
        &base_toctou_sig
    ));

    let mut card_fields = 0usize;
    let mut ack_fields = 0usize;
    let mut toctou_fields = 0usize;
    let mut prefixes = BTreeMap::new();
    let mut lifecycle = 0usize;

    for [domain, spec, expected] in &rows {
        match domain.as_str() {
            "card_field" => {
                card_fields += 1;
                assert_eq!(expected, "bound");
                // A1: Mutate the exact named field in production `build_approval_card_transcript_v2`
                // and verify both transcript injectivity and Ed25519 signature rejection.
                let mutated = match spec.as_str() {
                    "hub_id" => build_approval_card_transcript_v2(
                        "0000000000000000",
                        approval_id,
                        tool_name,
                        risk_label,
                        summary,
                        preview,
                        &payload_sha,
                        nonce,
                        MeshApprovalToctouMode::WorkspaceFiles,
                        created_ms,
                        5_000,
                        false,
                    ),
                    "approval_id" => build_approval_card_transcript_v2(
                        hub_id,
                        "approval-2",
                        tool_name,
                        risk_label,
                        summary,
                        preview,
                        &payload_sha,
                        nonce,
                        MeshApprovalToctouMode::WorkspaceFiles,
                        created_ms,
                        5_000,
                        false,
                    ),
                    "tool_name" => build_approval_card_transcript_v2(
                        hub_id,
                        approval_id,
                        "file_write",
                        risk_label,
                        summary,
                        preview,
                        &payload_sha,
                        nonce,
                        MeshApprovalToctouMode::WorkspaceFiles,
                        created_ms,
                        5_000,
                        false,
                    ),
                    "risk_label" => build_approval_card_transcript_v2(
                        hub_id,
                        approval_id,
                        tool_name,
                        "critical",
                        summary,
                        preview,
                        &payload_sha,
                        nonce,
                        MeshApprovalToctouMode::WorkspaceFiles,
                        created_ms,
                        5_000,
                        false,
                    ),
                    "summary_sha" => build_approval_card_transcript_v2(
                        hub_id,
                        approval_id,
                        tool_name,
                        risk_label,
                        "tampered summary",
                        preview,
                        &payload_sha,
                        nonce,
                        MeshApprovalToctouMode::WorkspaceFiles,
                        created_ms,
                        5_000,
                        false,
                    ),
                    "preview_sha" => build_approval_card_transcript_v2(
                        hub_id,
                        approval_id,
                        tool_name,
                        risk_label,
                        summary,
                        "tampered preview",
                        &payload_sha,
                        nonce,
                        MeshApprovalToctouMode::WorkspaceFiles,
                        created_ms,
                        5_000,
                        false,
                    ),
                    "payload_digest" => build_approval_card_transcript_v2(
                        hub_id,
                        approval_id,
                        tool_name,
                        risk_label,
                        summary,
                        preview,
                        &"cd".repeat(32),
                        nonce,
                        MeshApprovalToctouMode::WorkspaceFiles,
                        created_ms,
                        5_000,
                        false,
                    ),
                    "challenge_nonce" => build_approval_card_transcript_v2(
                        hub_id,
                        approval_id,
                        tool_name,
                        risk_label,
                        summary,
                        preview,
                        &payload_sha,
                        "challenge_nonce_02",
                        MeshApprovalToctouMode::WorkspaceFiles,
                        created_ms,
                        5_000,
                        false,
                    ),
                    "toctou_mode" => build_approval_card_transcript_v2(
                        hub_id,
                        approval_id,
                        tool_name,
                        risk_label,
                        summary,
                        preview,
                        &payload_sha,
                        nonce,
                        MeshApprovalToctouMode::Closure,
                        created_ms,
                        5_000,
                        false,
                    ),
                    "created_at_ms" => build_approval_card_transcript_v2(
                        hub_id,
                        approval_id,
                        tool_name,
                        risk_label,
                        summary,
                        preview,
                        &payload_sha,
                        nonce,
                        MeshApprovalToctouMode::WorkspaceFiles,
                        created_ms + 1,
                        5_000,
                        false,
                    ),
                    "expires_at_ms" => build_approval_card_transcript_v2(
                        hub_id,
                        approval_id,
                        tool_name,
                        risk_label,
                        summary,
                        preview,
                        &payload_sha,
                        nonce,
                        MeshApprovalToctouMode::WorkspaceFiles,
                        created_ms,
                        5_001,
                        false,
                    ),
                    "preview_sandbox" => build_approval_card_transcript_v2(
                        hub_id,
                        approval_id,
                        tool_name,
                        risk_label,
                        summary,
                        preview,
                        &payload_sha,
                        nonce,
                        MeshApprovalToctouMode::WorkspaceFiles,
                        created_ms,
                        5_000,
                        true,
                    ),
                    other => panic!("unexpected card_field {other}"),
                };
                assert_ne!(mutated, base_card_tx, "card field {spec} must be bound");
                assert!(
                    !ed25519_verify(&desktop_pk, mutated.as_bytes(), &base_card_sig),
                    "mutating card field {spec} must invalidate Ed25519 signature"
                );
            }
            "ack_field" => {
                ack_fields += 1;
                assert_eq!(expected, "bound");
                // A2: Mutate the exact named field in production `build_approval_decide_ack_transcript_v2`.
                let mutated = match spec.as_str() {
                    "hub_id" => build_approval_decide_ack_transcript_v2(
                        "0000000000000000",
                        approval_id,
                        device_id,
                        "once",
                        &payload_sha,
                        nonce,
                        commit_ms,
                        false,
                    ),
                    "approval_id" => build_approval_decide_ack_transcript_v2(
                        hub_id,
                        "approval-2",
                        device_id,
                        "once",
                        &payload_sha,
                        nonce,
                        commit_ms,
                        false,
                    ),
                    "device_id" => build_approval_decide_ack_transcript_v2(
                        hub_id,
                        approval_id,
                        "device-2",
                        "once",
                        &payload_sha,
                        nonce,
                        commit_ms,
                        false,
                    ),
                    "decision" => build_approval_decide_ack_transcript_v2(
                        hub_id,
                        approval_id,
                        device_id,
                        "deny",
                        &payload_sha,
                        nonce,
                        commit_ms,
                        false,
                    ),
                    "payload_digest" => build_approval_decide_ack_transcript_v2(
                        hub_id,
                        approval_id,
                        device_id,
                        "once",
                        &"cd".repeat(32),
                        nonce,
                        commit_ms,
                        false,
                    ),
                    "challenge_nonce" => build_approval_decide_ack_transcript_v2(
                        hub_id,
                        approval_id,
                        device_id,
                        "once",
                        &payload_sha,
                        "challenge_nonce_02",
                        commit_ms,
                        false,
                    ),
                    "server_commit_timestamp_ms" => build_approval_decide_ack_transcript_v2(
                        hub_id,
                        approval_id,
                        device_id,
                        "once",
                        &payload_sha,
                        nonce,
                        commit_ms + 1,
                        false,
                    ),
                    "preview_sandbox" => build_approval_decide_ack_transcript_v2(
                        hub_id,
                        approval_id,
                        device_id,
                        "once",
                        &payload_sha,
                        nonce,
                        commit_ms,
                        true,
                    ),
                    other => panic!("unexpected ack_field {other}"),
                };
                assert_ne!(mutated, base_ack_tx, "ack field {spec} must be bound");
                assert!(
                    !ed25519_verify(&desktop_pk, mutated.as_bytes(), &base_ack_sig),
                    "mutating ack field {spec} must invalidate Ed25519 signature"
                );
            }
            "toctou_field" => {
                toctou_fields += 1;
                assert_eq!(expected, "bound");
                // A3: Mutate the exact named field in production `build_approval_decide_ack_toctou_transcript_v2`.
                let mutated = match spec.as_str() {
                    "toctou_mode" => build_approval_decide_ack_toctou_transcript_v2(
                        hub_id,
                        approval_id,
                        device_id,
                        "once",
                        &payload_sha,
                        nonce,
                        MeshApprovalToctouMode::WorkspaceFiles,
                        true,
                        false,
                        true,
                        true,
                        true,
                        commit_ms,
                        false,
                    ),
                    "toctou_verified" => build_approval_decide_ack_toctou_transcript_v2(
                        hub_id,
                        approval_id,
                        device_id,
                        "once",
                        &payload_sha,
                        nonce,
                        MeshApprovalToctouMode::Closure,
                        false,
                        false,
                        true,
                        true,
                        true,
                        commit_ms,
                        false,
                    ),
                    "workspace_toctou_verified" => build_approval_decide_ack_toctou_transcript_v2(
                        hub_id,
                        approval_id,
                        device_id,
                        "once",
                        &payload_sha,
                        nonce,
                        MeshApprovalToctouMode::Closure,
                        true,
                        true,
                        true,
                        true,
                        true,
                        commit_ms,
                        false,
                    ),
                    "closure_toctou_verified" => build_approval_decide_ack_toctou_transcript_v2(
                        hub_id,
                        approval_id,
                        device_id,
                        "once",
                        &payload_sha,
                        nonce,
                        MeshApprovalToctouMode::Closure,
                        true,
                        false,
                        false,
                        true,
                        true,
                        commit_ms,
                        false,
                    ),
                    "biometric_verified" => build_approval_decide_ack_toctou_transcript_v2(
                        hub_id,
                        approval_id,
                        device_id,
                        "once",
                        &payload_sha,
                        nonce,
                        MeshApprovalToctouMode::Closure,
                        true,
                        false,
                        true,
                        false,
                        true,
                        commit_ms,
                        false,
                    ),
                    "hardware_attestation_verified" => {
                        build_approval_decide_ack_toctou_transcript_v2(
                            hub_id,
                            approval_id,
                            device_id,
                            "once",
                            &payload_sha,
                            nonce,
                            MeshApprovalToctouMode::Closure,
                            true,
                            false,
                            true,
                            true,
                            false,
                            commit_ms,
                            false,
                        )
                    }
                    "preview_sandbox" => build_approval_decide_ack_toctou_transcript_v2(
                        hub_id,
                        approval_id,
                        device_id,
                        "once",
                        &payload_sha,
                        nonce,
                        MeshApprovalToctouMode::Closure,
                        true,
                        false,
                        true,
                        true,
                        true,
                        commit_ms,
                        true,
                    ),
                    other => panic!("unexpected toctou_field {other}"),
                };
                assert_ne!(mutated, base_toctou_tx, "toctou field {spec} must be bound");
                assert!(
                    !ed25519_verify(&desktop_pk, mutated.as_bytes(), &base_toctou_sig),
                    "mutating toctou field {spec} must invalidate Ed25519 signature"
                );
            }
            "prefix" => {
                prefixes.insert(spec.clone(), expected.clone());
            }
            "lifecycle" => {
                lifecycle += 1;
                let kv = parse_kv(spec);
                let sig = kv["sig"] == "true";
                let not_expired = kv["not_expired"] == "true";
                let sandbox = kv["sandbox"] == "true";
                let hardware = kv["hardware"] == "true";
                let biometric = kv["biometric"] == "true";
                let toctou = kv["toctou"] == "true";
                let decision = kv["decision"].as_str();

                let card_expires_ms = if not_expired { 5_000u64 } else { 2_000u64 };

                // 1. Verify companion signed `PendingApprovalCard` JSON through real
                //    `parse_and_verify_mesh_pending_approval_card_typed_at` at `commit_ms` (3_000),
                //    binding `preview_sandbox` in v2 transcript and proving strip/flip fails signature check.
                let row_card_tx = build_approval_card_transcript_v2(
                    hub_id,
                    approval_id,
                    tool_name,
                    risk_label,
                    summary,
                    preview,
                    &payload_sha,
                    nonce,
                    MeshApprovalToctouMode::WorkspaceFiles,
                    created_ms,
                    card_expires_ms,
                    sandbox,
                );
                let mut row_card_sig = ed25519_sign(&desktop_sk, row_card_tx.as_bytes());
                if !sig {
                    row_card_sig[0] ^= 0x01;
                }
                let card_val = json!({
                    "hub_id": hub_id,
                    "desktop_public_key_hex": desktop_pk_hex,
                    "approval_id": approval_id,
                    "tool_name": tool_name,
                    "risk_label": risk_label,
                    "summary": summary,
                    "diff_or_preview": preview,
                    "payload_sha256": payload_sha,
                    "preview_sandbox": sandbox,
                    "biometric_challenge_nonce": nonce,
                    "toctou_mode": "workspace_files",
                    "created_at_ms": created_ms,
                    "expires_at_ms": card_expires_ms,
                    "card_transcript_sha256": sha256_hex(row_card_tx.as_bytes()),
                    "desktop_signature_hex": hex_encode(&row_card_sig),
                });
                let card_json = card_val.to_string();
                let card_verify = parse_and_verify_mesh_pending_approval_card_at(
                    &card_json,
                    Some(&desktop_pk),
                    commit_ms,
                );
                assert_eq!(
                    card_verify.is_ok(),
                    sig && not_expired && !sandbox,
                    "card verification mismatch for {spec}: {card_verify:?}"
                );
                let card_typed = parse_and_verify_mesh_pending_approval_card_typed_at(
                    &card_json,
                    Some(&desktop_pk),
                    commit_ms,
                );
                match (sig, not_expired, sandbox) {
                    (false, _, _) => assert!(matches!(
                        card_typed,
                        Err(MeshPendingApprovalCardError::Unverified(_))
                    )),
                    (true, false, _) => assert!(matches!(
                        card_typed,
                        Err(MeshPendingApprovalCardError::Expired(_))
                    )),
                    (true, true, true) => {
                        assert!(matches!(
                            card_typed,
                            Err(MeshPendingApprovalCardError::PreviewSandbox(_))
                        ));
                        // Stripping or flipping `preview_sandbox` MUST fail signature verification (Unverified)!
                        let mut stripped_c = card_val.clone();
                        stripped_c
                            .as_object_mut()
                            .unwrap()
                            .remove("preview_sandbox");
                        assert!(matches!(
                            parse_and_verify_mesh_pending_approval_card_typed_at(
                                &stripped_c.to_string(),
                                Some(&desktop_pk),
                                commit_ms,
                            ),
                            Err(MeshPendingApprovalCardError::Unverified(_))
                        ));
                        let mut flipped_c = card_val.clone();
                        flipped_c["preview_sandbox"] = json!(false);
                        flipped_c
                            .as_object_mut()
                            .unwrap()
                            .remove("card_transcript_sha256");
                        assert!(matches!(
                            parse_and_verify_mesh_pending_approval_card_typed_at(
                                &flipped_c.to_string(),
                                Some(&desktop_pk),
                                commit_ms,
                            ),
                            Err(MeshPendingApprovalCardError::Unverified(_))
                        ));
                    }
                    (true, true, false) => assert!(card_typed.is_ok()),
                }

                // 2. Build real Ed25519-signed v2 `/decide` acknowledgment JSON envelopes and feed
                //    through production `parse_and_verify_mesh_approval_decide_ack_at`.
                let toctou_mode = if toctou {
                    MeshApprovalToctouMode::WorkspaceFiles
                } else {
                    MeshApprovalToctouMode::None
                };
                let build_row_ack = |wire_sb: bool| -> Value {
                    let ack_tx = build_approval_decide_ack_transcript_v2(
                        hub_id,
                        approval_id,
                        device_id,
                        decision,
                        &payload_sha,
                        nonce,
                        commit_ms,
                        wire_sb,
                    );
                    let toctou_tx = build_approval_decide_ack_toctou_transcript_v2(
                        hub_id,
                        approval_id,
                        device_id,
                        decision,
                        &payload_sha,
                        nonce,
                        toctou_mode,
                        toctou,
                        toctou,
                        false,
                        biometric,
                        hardware,
                        commit_ms,
                        wire_sb,
                    );
                    let mut ack_sig_bytes = ed25519_sign(&desktop_sk, ack_tx.as_bytes());
                    let mut toctou_sig_bytes = ed25519_sign(&desktop_sk, toctou_tx.as_bytes());
                    if !sig {
                        ack_sig_bytes[0] ^= 0x80;
                        toctou_sig_bytes[0] ^= 0x80;
                    }
                    json!({
                        "hub_id": hub_id,
                        "desktop_public_key_hex": desktop_pk_hex,
                        "status": "decided",
                        "idempotent_replay": false,
                        "approval_id": approval_id,
                        "decision": decision,
                        "permission_answer": decision,
                        "payload_sha256": payload_sha,
                        "preview_sandbox": wire_sb,
                        "biometric_challenge_nonce": nonce,
                        "toctou_mode": toctou_mode.as_str(),
                        "toctou_verified": toctou,
                        "workspace_toctou_verified": toctou,
                        "closure_toctou_verified": false,
                        "biometric_verified": biometric,
                        "hardware_attestation_verified": hardware,
                        "decided_by_device_id": device_id,
                        "server_commit_timestamp_ms": commit_ms,
                        "ack_transcript_sha256": sha256_hex(ack_tx.as_bytes()),
                        "desktop_signature_hex": hex_encode(&ack_sig_bytes),
                        "desktop_toctou_signature_hex": hex_encode(&toctou_sig_bytes),
                        "cloud_bytes_sent": 0,
                    })
                };
                let decide_ack_param_sb_val = build_row_ack(false);
                let decide_ack_param_sb = decide_ack_param_sb_val.to_string();
                let decide_ack_wire_sb_val = build_row_ack(sandbox);
                let decide_ack_wire_sb = decide_ack_wire_sb_val.to_string();

                if sig && sandbox {
                    // Stripping or flipping `"preview_sandbox"` on a signed sandbox ack MUST fail signature check (`RejectedSignature`)!
                    let mut stripped_a = decide_ack_wire_sb_val.clone();
                    stripped_a
                        .as_object_mut()
                        .unwrap()
                        .remove("preview_sandbox");
                    assert_eq!(
                        parse_and_verify_mesh_approval_decide_ack_at(
                            &stripped_a.to_string(),
                            &desktop_pk,
                            approval_id,
                            device_id,
                            &payload_sha,
                            nonce,
                            card_expires_ms,
                            false,
                        ),
                        MeshApprovalLifecycleOutcome::RejectedSignature
                    );
                    let mut flipped_a = decide_ack_wire_sb_val.clone();
                    flipped_a["preview_sandbox"] = json!(false);
                    flipped_a
                        .as_object_mut()
                        .unwrap()
                        .remove("ack_transcript_sha256");
                    assert_eq!(
                        parse_and_verify_mesh_approval_decide_ack_at(
                            &flipped_a.to_string(),
                            &desktop_pk,
                            approval_id,
                            device_id,
                            &payload_sha,
                            nonce,
                            card_expires_ms,
                            false,
                        ),
                        MeshApprovalLifecycleOutcome::RejectedSignature
                    );
                }

                // Check both strict `<` expiry (`2_000 < 3_000`) and exact boundary (`3_000 == 3_000`)
                // whenever `!not_expired`, and check both parameter-driven `preview_sandbox`
                // (signed wire `"preview_sandbox": false`, param `sandbox`) and wire-driven
                // signed `"preview_sandbox": sandbox` (parameter `false`).
                let expiry_probes: &[u64] = if not_expired {
                    &[card_expires_ms]
                } else {
                    &[card_expires_ms, commit_ms]
                };
                let mut prod_outcome = MeshApprovalLifecycleOutcome::RejectedSignature;
                for &probe_expires_ms in expiry_probes {
                    let out_param_sb = parse_and_verify_mesh_approval_decide_ack_at(
                        &decide_ack_param_sb,
                        &desktop_pk,
                        approval_id,
                        device_id,
                        &payload_sha,
                        nonce,
                        probe_expires_ms,
                        sandbox,
                    );
                    assert_eq!(
                        out_param_sb.as_str(),
                        expected.as_str(),
                        "production decide-ack lifecycle (param sandbox, expires={probe_expires_ms}) mismatch for {spec}"
                    );
                    let out_wire_sb = parse_and_verify_mesh_approval_decide_ack_at(
                        &decide_ack_wire_sb,
                        &desktop_pk,
                        approval_id,
                        device_id,
                        &payload_sha,
                        nonce,
                        probe_expires_ms,
                        false,
                    );
                    assert_eq!(
                        out_wire_sb.as_str(),
                        expected.as_str(),
                        "production decide-ack lifecycle (wire sandbox, expires={probe_expires_ms}) mismatch for {spec}"
                    );
                    prod_outcome = out_param_sb;

                    // Direct cross-check of the shipped FFI verifier `parse_and_verify_signed_mesh_decide_response_with_card_pin_at`
                    // testing card expiry (`unexpired` vs `commit_ms >= probe_expires_ms`) AND `preview_sandbox`
                    // (both parameter-driven and wire-driven) on every row without short-circuiting.
                    let expect_ffi_ok =
                        sig && not_expired && !sandbox && hardware && biometric && toctou;
                    for (label, ack_payload, param_sb) in [
                        ("param_sandbox", &decide_ack_param_sb, sandbox),
                        ("wire_sandbox", &decide_ack_wire_sb, false),
                    ] {
                        let strict_ack_at =
                            parse_and_verify_signed_mesh_decide_response_with_card_pin_at(
                                ack_payload,
                                &desktop_pk,
                                Some(approval_id),
                                Some(device_id),
                                Some(decision),
                                Some(&payload_sha),
                                Some(nonce),
                                Some(MeshApprovalToctouMode::WorkspaceFiles),
                                Some(probe_expires_ms),
                                param_sb,
                            );
                        assert_eq!(
                            strict_ack_at.is_ok(),
                            expect_ffi_ok,
                            "shipped FFI decide-ack-at verifier ({label}, expires={probe_expires_ms}) mismatch for {spec}: {strict_ack_at:?}"
                        );
                        if sig && !not_expired {
                            let err_msg = strict_ack_at.expect_err(
                                "expired card must fail closed in shipped FFI verifier",
                            );
                            assert!(
                                err_msg.contains("expires_at_ms"),
                                "expired card failure must come from expiry gate ({label}, expires={probe_expires_ms}, {spec}), got: {err_msg}"
                            );
                        } else if sig && not_expired && sandbox {
                            let err_msg = strict_ack_at.expect_err(
                                "preview_sandbox must fail closed in shipped FFI verifier",
                            );
                            assert!(
                                err_msg.contains("preview_sandbox"),
                                "sandbox failure must come from preview_sandbox gate ({label}, {spec}), got: {err_msg}"
                            );
                        }
                    }
                }

                // Also cross-check `parse_and_verify_signed_mesh_decide_response_with_card_pin` against wire `"preview_sandbox"`.
                let strict_ack = parse_and_verify_signed_mesh_decide_response_with_card_pin(
                    &decide_ack_wire_sb,
                    &desktop_pk,
                    Some(approval_id),
                    Some(device_id),
                    Some(decision),
                    Some(&payload_sha),
                    Some(nonce),
                    Some(MeshApprovalToctouMode::WorkspaceFiles),
                );
                assert_eq!(
                    strict_ack.is_ok(),
                    sig && !sandbox && hardware && biometric && toctou,
                    "strict decide-ack verifier mismatch for {spec}: {strict_ack:?}"
                );

                // A7: `consume` transitions `ApprovedOnce` -> `Consumed` (idempotent terminal)
                // and leaves every other outcome unchanged.
                if prod_outcome == MeshApprovalLifecycleOutcome::ApprovedOnce {
                    let consumed = prod_outcome.consume();
                    assert_eq!(consumed, MeshApprovalLifecycleOutcome::Consumed);
                    assert_eq!(consumed.as_str(), "consumed");
                    assert_eq!(consumed.consume(), MeshApprovalLifecycleOutcome::Consumed);
                } else {
                    assert_eq!(prod_outcome.consume(), prod_outcome);
                }
            }
            other => panic!("unexpected approval domain {other}"),
        }
    }

    assert_eq!(card_fields, 12);
    assert_eq!(ack_fields, 8);
    assert_eq!(toctou_fields, 7);
    assert_eq!(lifecycle, 128);
    assert_eq!(prefixes["card"].as_str(), "selfware-mesh-approval-card:v2");
    assert_eq!(
        prefixes["ack"].as_str(),
        "selfware-mesh-approval-decide-ack:v2"
    );
    assert_eq!(
        prefixes["toctou"].as_str(),
        "selfware-mesh-approval-decide-ack-toctou:v2"
    );

    assert!(base_card_tx.starts_with(&format!("{}:", prefixes["card"])));
    assert_eq!(
        base_card_tx.split(':').count(),
        14,
        "2 prefix segments + 12 fields (incl. preview_sandbox)"
    );
    assert!(base_ack_tx.starts_with(&format!("{}:", prefixes["ack"])));
    assert_eq!(
        base_ack_tx.split(':').count(),
        10,
        "2 prefix segments + 8 fields (incl. preview_sandbox)"
    );
    assert!(base_toctou_tx.starts_with(&format!("{}:", prefixes["toctou"])));
    assert_eq!(
        base_toctou_tx.split(':').count(),
        16,
        "2 prefix segments + 14 fields (incl. mode, 5 verification flags, and preview_sandbox)"
    );
    assert_eq!(MeshApprovalToctouMode::None.as_str(), "none");
    assert_eq!(
        MeshApprovalToctouMode::WorkspaceFiles.as_str(),
        "workspace_files"
    );
    assert_eq!(MeshApprovalToctouMode::Closure.as_str(), "closure");
}

#[test]
fn vault_crash_recovery_table_matches_migration_status_and_recovery_rules() {
    let rows = parse_rows(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../formal/vault_key_epoch_crash_recovery_table.json"
    )));
    assert_eq!(
        rows.len(),
        55,
        "8 phase + 32 recovery + 10 rotation + 5 fence rows"
    );

    // Prepare a real temp `EncryptedVault` for live key-epoch write-fence rows (`epoch 1 -> 2 -> 3`).
    let fence_dir = ScopedVaultDir::new("fence");
    let key_ep1 = EncryptedVault::generate_device_key();
    let key_ep2 = EncryptedVault::generate_device_key();
    let key_ep3 = EncryptedVault::generate_device_key();
    let key_wrong = EncryptedVault::generate_device_key();

    let mut fence_rotator =
        EncryptedVault::open_with_zeroizing_key(&fence_dir.0, key_ep1.clone()).expect("open ep1");
    let mut fence_bundle =
        synthesize_micro_app("Build a private note log", None, TIER2_BUILDER_MODEL_ID);
    fence_bundle.id = "fence_probe".to_string();
    fence_rotator
        .put_or_upgrade_bundle(fence_bundle, PrivacyMode::SovereignDeviceOnly)
        .expect("install fence_probe bundle");
    let init_mig = MigrationEngine::migrate_vault(&fence_rotator, &MigrationOptions::default())
        .expect("migrate fence vault to v2 epoch 1");
    assert_eq!(init_mig.current_vault_schema, CURRENT_VAULT_SCHEMA_VERSION);
    assert_eq!(fence_rotator.key_epoch(), 1);

    let handle_ep1 = EncryptedVault::open_with_zeroizing_key(&fence_dir.0, key_ep1.clone())
        .expect("open handle_ep1");
    assert_eq!(handle_ep1.key_epoch(), 1);

    let handle_ep0 = EncryptedVault::open_with_zeroizing_key(&fence_dir.0, key_wrong)
        .expect("open unauthenticated handle_ep0");
    assert_eq!(
        handle_ep0.key_epoch(),
        0,
        "wrong key against committed manifest must pin handle_key_epoch = 0"
    );

    let mut current_fence_active = 1u64;
    let mut handle_ep2: Option<EncryptedVault> = None;

    let mut phases = 0usize;
    let mut recoveries = 0usize;
    let mut rotations = 0usize;
    let mut fences = 0usize;

    for [domain, spec, expected] in &rows {
        match domain.as_str() {
            "phase" => {
                phases += 1;
                assert_eq!(expected, "known");
                if spec == "idle" {
                    let idle_dir = ScopedVaultDir::new("phase_idle");
                    let idle_vault = EncryptedVault::open_with_zeroizing_key(
                        &idle_dir.0,
                        EncryptedVault::generate_device_key(),
                    )
                    .expect("open idle vault");
                    let health = MigrationEngine::inspect_vault_health(&idle_vault)
                        .expect("inspect idle vault health");
                    assert!(!health.interrupted_migration_present);
                    assert!(!health.interrupted_key_rotation_present);
                } else {
                    let parsed: MigrationStatus = serde_json::from_str(&format!("\"{spec}\""))
                        .unwrap_or_else(|e| panic!("unknown MigrationStatus phase {spec}: {e}"));
                    let roundtrip = serde_json::to_value(parsed).expect("serialize phase");
                    assert_eq!(roundtrip, json!(spec));
                }
            }
            "recovery" => {
                recoveries += 1;
                let kv = parse_kv(spec);
                let phase_opt = parse_migration_phase(&kv["phase"]);
                let committed = kv["manifest_committed"] == "true";
                let backup_valid = kv["backup_valid"] == "true";

                let rec_dir = ScopedVaultDir::new(&format!("rec_{recoveries}"));
                let rec_vault = stage_local_migration_crash_fixture(
                    &rec_dir.0,
                    phase_opt,
                    committed,
                    backup_valid,
                );

                let expect_preswap_preserve = !committed
                    && backup_valid
                    && matches!(
                        phase_opt,
                        Some(
                            MigrationStatus::Preparing
                                | MigrationStatus::BackedUp
                                | MigrationStatus::Staged
                        )
                    );
                #[cfg(unix)]
                let preswap_inos_before = expect_preswap_preserve.then(|| {
                    use std::os::unix::fs::MetadataExt;
                    let prefs_ino = std::fs::metadata(rec_dir.0.join("prefs/user_prefs_v1.enc"))
                        .expect("prefs metadata before")
                        .ino();
                    let manifest_ino = std::fs::metadata(rec_dir.0.join("vault_manifest.enc"))
                        .expect("manifest metadata before")
                        .ino();
                    (prefs_ino, manifest_ino)
                });

                let actual = match MigrationEngine::recover_interrupted_migration(&rec_vault) {
                    Ok(ran_journal_recovery) => {
                        #[cfg(unix)]
                        if let Some((prefs_ino_before, manifest_ino_before)) = preswap_inos_before {
                            use std::os::unix::fs::MetadataExt;
                            let prefs_ino_after =
                                std::fs::metadata(rec_dir.0.join("prefs/user_prefs_v1.enc"))
                                    .expect("prefs metadata after")
                                    .ino();
                            let manifest_ino_after =
                                std::fs::metadata(rec_dir.0.join("vault_manifest.enc"))
                                    .expect("manifest metadata after")
                                    .ino();
                            assert_eq!(
                                prefs_ino_before, prefs_ino_after,
                                "pre-swap recovery must preserve live prefs inode for {spec}"
                            );
                            assert_eq!(
                                manifest_ino_before, manifest_ino_after,
                                "pre-swap recovery must preserve live manifest inode for {spec}"
                            );
                        }
                        let _ = expect_preswap_preserve;
                        assert_eq!(
                            ran_journal_recovery,
                            phase_opt.is_some(),
                            "recover_interrupted_migration journal flag mismatch for {spec}"
                        );
                        let manifest = MigrationEngine::load_manifest(&rec_vault)
                            .expect("load manifest after recovery")
                            .expect("manifest must exist after recovery");
                        let health = MigrationEngine::inspect_vault_health(&rec_vault)
                            .expect("inspect vault health after recovery");
                        assert!(
                            !health.interrupted_migration_present,
                            "active_tx.enc must be cleaned up after recovery for {spec}"
                        );
                        assert!(
                            health.unreadable_stores.is_empty(),
                            "V3: recovered vault must remain decryptable for {spec}: {:?}",
                            health.unreadable_stores
                        );
                        match manifest.key_epoch {
                            1 => "old_epoch",
                            2 => "new_epoch",
                            other => panic!("unexpected recovered key_epoch {other} for {spec}"),
                        }
                    }
                    Err(_) => "failed_closed",
                };
                assert_eq!(
                    actual,
                    expected.as_str(),
                    "production MigrationEngine crash recovery mismatch for {spec}"
                );
            }
            "rotation" => {
                rotations += 1;
                let kv = parse_kv(spec);
                let phase = kv["phase"].as_str();
                let retained = kv["previous_key_retained"] == "true";

                let rot_dir = ScopedVaultDir::new(&format!("rot_{rotations}"));
                let old_key = EncryptedVault::generate_device_key();
                let next_key = EncryptedVault::generate_device_key();
                let mut rot_vault =
                    EncryptedVault::open_with_zeroizing_key(&rot_dir.0, old_key.clone())
                        .expect("open rotation vault");

                let mut prefs = UserPreferencesStore::new();
                prefs
                    .set(&rot_vault, "currency", "CZK")
                    .expect("seed prefs/user_prefs_v1.enc");
                MigrationEngine::migrate_vault(&rot_vault, &MigrationOptions::default())
                    .expect("init manifest at epoch 1");
                assert_eq!(rot_vault.key_epoch(), 1);

                let actual = match phase {
                    "idle" => {
                        assert!(!rot_vault
                            .recover_interrupted_key_rotation()
                            .expect("idle key rotation recovery"));
                        let m = MigrationEngine::load_manifest(&rot_vault)
                            .expect("load idle manifest")
                            .expect("manifest present");
                        assert_eq!(m.key_epoch, 1);
                        "old_epoch"
                    }
                    "completed" => {
                        let receipt = rot_vault
                            .rotate_vault_key(next_key)
                            .expect("complete live key rotation");
                        assert!(receipt.rotated);
                        assert_eq!(receipt.previous_key_epoch, 1);
                        assert_eq!(receipt.new_key_epoch, 2);
                        let m = MigrationEngine::load_manifest(&rot_vault)
                            .expect("load rotated manifest")
                            .expect("manifest present");
                        assert_eq!(m.key_epoch, 2);
                        assert_eq!(
                            UserPreferencesStore::load_or_default(&rot_vault)
                                .expect("decrypt rotated prefs")
                                .preferences()
                                .currency,
                            "CZK"
                        );
                        "new_epoch"
                    }
                    "rolled_back" => {
                        stage_local_key_rotation_crash_fixture(&rot_vault, &next_key, true);
                        assert!(rot_vault
                            .recover_interrupted_key_rotation()
                            .expect("roll back interrupted key rotation"));
                        let m = MigrationEngine::load_manifest(&rot_vault)
                            .expect("load rolled-back manifest")
                            .expect("manifest present");
                        assert_eq!(m.key_epoch, 1);
                        assert_eq!(
                            UserPreferencesStore::load_or_default(&rot_vault)
                                .expect("decrypt rolled-back prefs")
                                .preferences()
                                .currency,
                            "CZK"
                        );
                        "old_epoch"
                    }
                    "staged" | "swapping" => {
                        let swap_first_file = phase == "swapping";
                        stage_local_key_rotation_crash_fixture(
                            &rot_vault,
                            &next_key,
                            swap_first_file,
                        );
                        if retained {
                            assert!(rot_vault
                                .recover_interrupted_key_rotation()
                                .expect("recover rotation with retained old key"));
                            let m = MigrationEngine::load_manifest(&rot_vault)
                                .expect("load recovered manifest")
                                .expect("manifest present");
                            assert_eq!(m.key_epoch, 1);
                            assert_eq!(
                                UserPreferencesStore::load_or_default(&rot_vault)
                                    .expect("decrypt recovered prefs")
                                    .preferences()
                                    .currency,
                                "CZK"
                            );
                            "old_epoch"
                        } else {
                            // Previous key was lost before `new_key` commit: recovery under an
                            // unretained handle must fail closed rather than silently corrupting state,
                            // whereas `recover_vault_key_rotation(Some(next_key))` can promote forward.
                            drop(rot_vault);
                            let unretained_handle = EncryptedVault::open_with_zeroizing_key(
                                &rot_dir.0,
                                EncryptedVault::generate_device_key(),
                            )
                            .expect("open vault without retained previous key");
                            match unretained_handle.recover_interrupted_key_rotation() {
                                Err(VaultError::TamperDetected { .. }) => "failed_closed",
                                other => panic!(
                                    "expected fail-closed TamperDetected without retained key for {spec}, got {other:?}"
                                ),
                            }
                        }
                    }
                    other => panic!("unexpected rotation phase {other}"),
                };
                assert_eq!(
                    actual,
                    expected.as_str(),
                    "production key-rotation crash recovery mismatch for {spec}"
                );
            }
            "fence" => {
                fences += 1;
                let kv = parse_kv(spec);
                let active: u64 = kv["active"].parse().expect("active epoch");
                let handle: u64 = kv["handle"].parse().expect("handle epoch");

                while current_fence_active < active {
                    match current_fence_active {
                        1 => {
                            let r = fence_rotator
                                .rotate_vault_key(key_ep2.clone())
                                .expect("rotate fence vault 1 -> 2");
                            assert_eq!(r.new_key_epoch, 2);
                            let h2 = EncryptedVault::open_with_zeroizing_key(
                                &fence_dir.0,
                                key_ep2.clone(),
                            )
                            .expect("open handle_ep2");
                            assert_eq!(h2.key_epoch(), 2);
                            handle_ep2 = Some(h2);
                            current_fence_active = 2;
                        }
                        2 => {
                            let r = fence_rotator
                                .rotate_vault_key(key_ep3.clone())
                                .expect("rotate fence vault 2 -> 3");
                            assert_eq!(r.new_key_epoch, 3);
                            current_fence_active = 3;
                        }
                        other => panic!("unexpected fence active progression from {other}"),
                    }
                }
                assert_eq!(fence_rotator.key_epoch(), active);

                let candidate_handle: &EncryptedVault = match handle {
                    0 => &handle_ep0,
                    1 => &handle_ep1,
                    2 => handle_ep2.as_ref().expect("handle_ep2 initialized"),
                    other => panic!("unexpected fence handle epoch {other}"),
                };
                assert_eq!(candidate_handle.key_epoch(), handle);

                let flock_check = candidate_handle.acquire_flock(VaultLockMode::Exclusive);
                let flock_allowed = flock_check.is_ok();
                drop(flock_check);

                let mut store = MicroAppDataStore::new("fence_probe");
                store.kv.insert("fence_row".to_string(), json!(fences));
                let actual = match candidate_handle.save_data("fence_probe", &store) {
                    Ok(()) => {
                        assert!(flock_allowed);
                        "allow"
                    }
                    Err(VaultError::StaleKeyEpoch {
                        handle_epoch,
                        active_epoch,
                    }) => {
                        assert!(!flock_allowed);
                        assert_eq!(handle_epoch, handle);
                        assert!(active_epoch >= active);
                        "deny"
                    }
                    Err(other) => {
                        panic!("unexpected vault error during fence check {spec}: {other:?}")
                    }
                };
                assert_eq!(
                    actual,
                    expected.as_str(),
                    "production EncryptedVault key-epoch write fence mismatch for {spec}"
                );
            }
            other => panic!("unexpected vault domain {other}"),
        }
    }

    assert_eq!(phases, 8);
    assert_eq!(recoveries, 32);
    assert_eq!(rotations, 10);
    assert_eq!(fences, 5);
}

/// Test-local helper producing an encrypted `SWMV` v1 blob via `EncryptedVault`'s public
/// `write_scoped_encrypted_bytes` API inside an ephemeral scratch directory.
fn encrypt_scoped_blob_with_key(key: &[u8; 32], aad: &str, plaintext: &[u8]) -> Vec<u8> {
    let scratch_dir = ScopedVaultDir::new("cipher_scratch");
    let scratch_vault = EncryptedVault::open_with_zeroizing_key(&scratch_dir.0, (*key).into())
        .expect("open scratch vault");
    let rel = Path::new("blob.enc");
    scratch_vault
        .write_scoped_encrypted_bytes(rel, aad, plaintext)
        .expect("encrypt scoped blob");
    std::fs::read(scratch_dir.0.join(rel)).expect("read encrypted blob")
}

/// Test-local migration crash-state staging helper (`MB3`): stages on-disk encrypted artifacts
/// using public `EncryptedVault::write_scoped_encrypted_bytes` + filesystem writes, without any
/// non-test crash-injection hooks compiled into `libselfware_mobile`.
fn stage_local_migration_crash_fixture(
    vault_root: &Path,
    phase: Option<MigrationStatus>,
    manifest_committed: bool,
    backup_valid: bool,
) -> EncryptedVault {
    let key = EncryptedVault::generate_device_key();
    std::fs::create_dir_all(vault_root.join("prefs")).expect("create prefs dir");

    let mut old_manifest = VaultManifest::current_for_epoch(1, 1_700_000_000);
    old_manifest.vault_schema_version = 1;
    let new_manifest = VaultManifest::current_for_epoch(2, 1_700_000_100);

    let old_manifest_cipher = encrypt_scoped_blob_with_key(
        &key,
        VAULT_MANIFEST_AAD,
        &serde_json::to_vec(&old_manifest).unwrap(),
    );
    let new_manifest_cipher = encrypt_scoped_blob_with_key(
        &key,
        VAULT_MANIFEST_AAD,
        &serde_json::to_vec(&new_manifest).unwrap(),
    );
    let old_prefs_plain = br#"{"units":"metric","currency":"USD","locale":"en","theme":"dark","quiet_hours":"off","thermal_policy":"balanced","default_coder_target":"tier2_lfm3","revision":1}"#;
    let old_prefs_cipher = encrypt_scoped_blob_with_key(&key, USER_PREFS_AAD, old_prefs_plain);
    let new_prefs_cipher = encrypt_scoped_blob_with_key(
        &key,
        USER_PREFS_AAD,
        &serde_json::to_vec(&UserPreferences::default()).unwrap(),
    );

    let prefs_rel_str = format!("prefs/{USER_PREFS_FILENAME}");
    let prefs_abs = vault_root.join("prefs").join(USER_PREFS_FILENAME);
    let manifest_abs = vault_root.join(VAULT_MANIFEST_FILENAME);

    if manifest_committed {
        std::fs::write(&prefs_abs, &new_prefs_cipher).expect("write committed prefs");
        std::fs::write(&manifest_abs, &new_manifest_cipher).expect("write committed manifest");
    } else {
        let live_prefs = if phase == Some(MigrationStatus::Swapping) {
            &new_prefs_cipher
        } else {
            &old_prefs_cipher
        };
        std::fs::write(&prefs_abs, live_prefs).expect("write pre-commit prefs");
        std::fs::write(&manifest_abs, &old_manifest_cipher).expect("write pre-commit manifest");
    }

    let vault = EncryptedVault::open_with_zeroizing_key(vault_root, key)
        .expect("open staged recovery vault");

    if let Some(tx_phase) = phase {
        let tx_id = "tx_formal_crash";
        let staging_base = vault_root.join(MIGRATION_STAGING_DIR).join(tx_id);
        let backup_dir = staging_base.join("backup");
        let staged_dir = staging_base.join("staged");
        std::fs::create_dir_all(&backup_dir).expect("create backup dir");
        std::fs::create_dir_all(&staged_dir).expect("create staged dir");

        std::fs::write(staged_dir.join("item_000.enc"), &new_prefs_cipher)
            .expect("write staged prefs");
        std::fs::write(staged_dir.join("manifest.enc"), &new_manifest_cipher)
            .expect("write staged manifest");

        if backup_valid {
            std::fs::write(backup_dir.join("item_000.enc"), &old_prefs_cipher)
                .expect("write backup prefs");
            std::fs::write(backup_dir.join("manifest.enc"), &old_manifest_cipher)
                .expect("write backup manifest");
        } else {
            std::fs::write(backup_dir.join("item_000.enc"), b"corrupt_backup_blob")
                .expect("write corrupt backup");
        }

        let old_prefs_sha = sha256_hex(&old_prefs_cipher);
        let new_prefs_sha = sha256_hex(&new_prefs_cipher);
        let old_manifest_sha = sha256_hex(&old_manifest_cipher);
        let new_manifest_sha = sha256_hex(&new_manifest_cipher);

        let active_tx = json!({
            "tx_id": tx_id,
            "from_version": 1,
            "to_version": CURRENT_VAULT_SCHEMA_VERSION,
            "phase": tx_phase,
            "targets": [
                {
                    "live_rel_path": prefs_rel_str,
                    "backup_rel_path": format!("{MIGRATION_STAGING_DIR}/{tx_id}/backup/item_000.enc"),
                    "staged_rel_path": format!("{MIGRATION_STAGING_DIR}/{tx_id}/staged/item_000.enc"),
                    "aad": USER_PREFS_AAD,
                    "had_original": true,
                    "before_sha256": old_prefs_sha,
                    "after_sha256": new_prefs_sha,
                },
                {
                    "live_rel_path": VAULT_MANIFEST_FILENAME,
                    "backup_rel_path": format!("{MIGRATION_STAGING_DIR}/{tx_id}/backup/manifest.enc"),
                    "staged_rel_path": format!("{MIGRATION_STAGING_DIR}/{tx_id}/staged/manifest.enc"),
                    "aad": VAULT_MANIFEST_AAD,
                    "had_original": true,
                    "before_sha256": old_manifest_sha,
                    "after_sha256": new_manifest_sha,
                }
            ],
            "pending_receipt": MigrationReceipt {
                tx_id: tx_id.to_string(),
                from_version: 1,
                to_version: CURRENT_VAULT_SCHEMA_VERSION,
                migrated_artifacts: vec![
                    format!("prefs/{USER_PREFS_FILENAME}"),
                    VAULT_MANIFEST_FILENAME.to_string(),
                ],
                checksum_before: old_manifest_sha,
                checksum_after: new_manifest_sha,
                executed_at_unix: 1_700_000_100,
                status: tx_phase,
            }
        });
        let active_tx_rel = PathBuf::from(MIGRATION_STAGING_DIR).join("active_tx.enc");
        vault
            .write_scoped_encrypted_bytes(
                &active_tx_rel,
                "selfware-mobile:v1:migration-tx",
                &serde_json::to_vec(&active_tx).unwrap(),
            )
            .expect("write encrypted active_tx.enc");
    }

    vault
}

/// Test-local interrupted key-rotation staging helper (`MB3`): stages dual encrypted rotation
/// journals (`rotation_journal.enc` under `rot_vault`'s old key and `rotation_journal_next.enc`
/// under `next_key`) plus `migration_staging/<tx_id>/{backup,staged}/*`, optionally swapping the
/// first live file (`prefs/user_prefs_v1.enc`) to simulate a mid-swap crash.
fn stage_local_key_rotation_crash_fixture(
    rot_vault: &EncryptedVault,
    next_key: &[u8; 32],
    swap_first_file: bool,
) {
    let root = rot_vault.root_dir();
    let prefs_rel_str = format!("prefs/{USER_PREFS_FILENAME}");
    let prefs_rel = Path::new(&prefs_rel_str);
    let manifest_rel = Path::new(VAULT_MANIFEST_FILENAME);

    let old_prefs_cipher = std::fs::read(root.join(prefs_rel)).expect("read live old prefs");
    let old_manifest_cipher =
        std::fs::read(root.join(manifest_rel)).expect("read live old manifest");

    let prefs_plain = rot_vault
        .read_scoped_encrypted_bytes(prefs_rel, USER_PREFS_AAD)
        .expect("decrypt live prefs")
        .expect("prefs present");
    let mut manifest = MigrationEngine::load_manifest(rot_vault)
        .expect("load manifest")
        .expect("manifest present");
    let prev_epoch = manifest.key_epoch;
    let new_epoch = prev_epoch + 1;
    manifest.key_epoch = new_epoch;

    let new_prefs_cipher = encrypt_scoped_blob_with_key(next_key, USER_PREFS_AAD, &prefs_plain);
    let new_manifest_cipher = encrypt_scoped_blob_with_key(
        next_key,
        VAULT_MANIFEST_AAD,
        &serde_json::to_vec(&manifest).unwrap(),
    );

    let tx_id = "rot_formal_crash";
    let staging_base = root.join(MIGRATION_STAGING_DIR).join(tx_id);
    let backup_dir = staging_base.join("backup");
    let staged_dir = staging_base.join("staged");
    std::fs::create_dir_all(&backup_dir).expect("create rot backup dir");
    std::fs::create_dir_all(&staged_dir).expect("create rot staged dir");

    std::fs::write(backup_dir.join("rot_0000.enc"), &old_prefs_cipher).unwrap();
    std::fs::write(staged_dir.join("rot_0000.enc"), &new_prefs_cipher).unwrap();
    std::fs::write(backup_dir.join("rot_0001.enc"), &old_manifest_cipher).unwrap();
    std::fs::write(staged_dir.join("rot_0001.enc"), &new_manifest_cipher).unwrap();

    let phase = if swap_first_file {
        MigrationStatus::Swapping
    } else {
        MigrationStatus::Staged
    };
    let journal = json!({
        "tx_id": tx_id,
        "previous_key_epoch": prev_epoch,
        "new_key_epoch": new_epoch,
        "phase": phase,
        "entries": [
            {
                "rel_path": prefs_rel_str,
                "aad": USER_PREFS_AAD,
                "area": "prefs",
                "backup_rel_path": format!("{MIGRATION_STAGING_DIR}/{tx_id}/backup/rot_0000.enc"),
                "staged_rel_path": format!("{MIGRATION_STAGING_DIR}/{tx_id}/staged/rot_0000.enc"),
                "old_cipher_sha256": sha256_hex(&old_prefs_cipher),
                "new_cipher_sha256": sha256_hex(&new_prefs_cipher),
                "had_original": true,
            },
            {
                "rel_path": VAULT_MANIFEST_FILENAME,
                "aad": VAULT_MANIFEST_AAD,
                "area": "manifest",
                "backup_rel_path": format!("{MIGRATION_STAGING_DIR}/{tx_id}/backup/rot_0001.enc"),
                "staged_rel_path": format!("{MIGRATION_STAGING_DIR}/{tx_id}/staged/rot_0001.enc"),
                "old_cipher_sha256": sha256_hex(&old_manifest_cipher),
                "new_cipher_sha256": sha256_hex(&new_manifest_cipher),
                "had_original": true,
            }
        ]
    });
    let journal_bytes = serde_json::to_vec(&journal).unwrap();
    rot_vault
        .write_scoped_encrypted_bytes(
            Path::new("rotation_journal.enc"),
            "selfware-mobile:v1:rotation-journal",
            &journal_bytes,
        )
        .expect("write rotation_journal.enc");
    let next_journal_cipher = encrypt_scoped_blob_with_key(
        next_key,
        "selfware-mobile:v1:rotation-journal-next",
        &journal_bytes,
    );
    std::fs::write(root.join("rotation_journal_next.enc"), &next_journal_cipher)
        .expect("write rotation_journal_next.enc");

    if swap_first_file {
        std::fs::write(root.join(prefs_rel), &new_prefs_cipher)
            .expect("swap first file to next_key ciphertext");
    }
}

fn take_ffi_json(ptr: *mut c_char) -> Value {
    assert!(!ptr.is_null(), "FFI returned null JSON pointer");
    // SAFETY: `ptr` was allocated by `selfware_mobile` C99 FFI via `CString::into_raw`
    // and is freed immediately below with `sw_mobile_free_string`.
    let raw = unsafe { CStr::from_ptr(ptr) }
        .to_str()
        .expect("FFI JSON must be valid UTF-8")
        .to_owned();
    // SAFETY: `ptr` was returned by `selfware_mobile` FFI and has not been freed yet.
    unsafe { sw_mobile_free_string(ptr) };
    serde_json::from_str(&raw).unwrap_or_else(|e| panic!("invalid FFI JSON `{raw}`: {e}"))
}

#[test]
fn shipped_ffi_decide_remote_approval_and_decide_ack_verifier_enforce_all_six_gates() {
    let vault_dir = ScopedVaultDir::new("ffi_decide_ack_e2e");
    let vault_key = [0x37u8; 32];
    let hw_root_sk = [0x21u8; 32];
    let hw_root_pk = p256_public_key_uncompressed(&hw_root_sk).expect("P-256 root pubkey");
    let hw_root_pk_hex = hex_encode(&hw_root_pk);
    let hw_bio_sk = [0x22u8; 32];
    let hw_bio_pk = p256_public_key_uncompressed(&hw_bio_sk).expect("P-256 biometric pubkey");
    let hw_bio_pk_hex = hex_encode(&hw_bio_pk);

    {
        let seed_vault = EncryptedVault::open_with_zeroizing_key(&vault_dir.0, vault_key.into())
            .expect("open vault to seed trusted hardware attestation root");
        seed_trusted_p256_attestation_root_for_vault(&seed_vault, &hw_root_pk_hex)
            .expect("seed trusted P-256 attestation root");
    }

    let vault_c = CString::new(vault_dir.0.to_str().expect("utf8 vault path")).unwrap();
    // SAFETY: Valid NUL-terminated path, 32-byte key, and `privacy_mode = 1` (`AllowPrivateLanPairing`).
    let handle =
        unsafe { sw_mobile_init(vault_c.as_ptr(), vault_key.as_ptr(), vault_key.len(), 1) };
    assert!(!handle.is_null(), "sw_mobile_init must succeed");

    let desktop_sk = [0x58u8; 32];
    let desktop_pk = ed25519_public_key(&desktop_sk);
    let desktop_pk_hex = hex_encode(&desktop_pk);
    let desktop_fp = ed25519_fingerprint_hex(&desktop_pk);
    let hub_id = "hub_formal_ffi_1";
    let device_id = "iphone-16-pro";
    let endpoint = "http://192.168.1.77:7777";

    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(0))
        .unwrap_or(0);

    let pairing_uri =
        MeshPairingUri::with_fingerprint(endpoint, desktop_pk, vec![0x99u8; 32], &desktop_fp)
            .expect("construct QR pairing URI");
    let attest_tx =
        build_hardware_biometric_attestation_transcript(device_id, "ios", &hw_bio_pk_hex, true);
    let attest_sig = p256_encode_der_signature(
        &p256_sign_sha256_rfc6979(&hw_root_sk, attest_tx.as_bytes()).expect("sign attestation"),
    );
    let pair_req_c = CString::new(
        json!({
            "pairing_uri": pairing_uri.format_uri(),
            "device_id": device_id,
            "platform": "ios",
            "timestamp_ms": now_ms,
            "hardware_attestation": {
                "algorithm": "p256_ecdsa_sha256",
                "biometric_pubkey_hex": hw_bio_pk_hex,
                "attestation_root_pubkey_hex": hw_root_pk_hex,
                "attestation_cert_signature_hex": hex_encode(&attest_sig),
                "key_provenance": "secure_enclave",
                "hardware_backed": true,
                "attestation_format": "p256_root_transcript_v1"
            }
        })
        .to_string(),
    )
    .unwrap();
    // Production default (`allow_debug_test_seams == false`) MUST reject client-seeded `p256_root_transcript_v1`
    // even with a seeded root pubkey; enable debug test seams explicitly for the synthetic software-root formal fixture (`AGENTS.md` Rule 2).
    let prod_pair_out =
        take_ffi_json(unsafe { sw_mobile_pair_lan_node(handle, pair_req_c.as_ptr()) });
    assert_eq!(prod_pair_out["ok"], false, "{prod_pair_out}");
    assert_eq!(
        prod_pair_out["error"],
        "biometric_platform_attestation_required"
    );
    let _ = take_ffi_json(unsafe {
        selfware_mobile::ffi::sw_mobile_set_debug_test_seams_json(handle, true)
    });
    // SAFETY: `handle` is live and `pair_req_c` is a valid NUL-terminated JSON string.
    let pair_out = take_ffi_json(unsafe { sw_mobile_pair_lan_node(handle, pair_req_c.as_ptr()) });
    assert_eq!(pair_out["ok"], true, "{pair_out}");
    let dev_pk_hex = pair_out["device_public_key_hex"].as_str().unwrap();

    let pair_ack_tx = build_paired_ack_transcript(device_id, dev_pk_hex, now_ms);
    let pair_ack_sig = hex_encode(&ed25519_sign(&desktop_sk, pair_ack_tx.as_bytes()));
    let pair_ack_c = CString::new(
        json!({
            "purpose": "mesh_pair_ack_verified",
            "url": "http://192.168.1.77:7777/api/mesh/pair",
            "resolved_ip": "192.168.1.77",
            "status_code": 200,
            "tx_bytes": 180,
            "rx_bytes": 140,
            "device_id": device_id,
            "device_public_key_hex": dev_pk_hex,
            "timestamp_ms": now_ms,
            "desktop_public_key_hex": desktop_pk_hex,
            "desktop_fingerprint_hex": desktop_fp,
            "desktop_signature_hex": pair_ack_sig,
        })
        .to_string(),
    )
    .unwrap();
    // SAFETY: `handle` is live and `pair_ack_c` is a valid NUL-terminated JSON string.
    let pair_ack_out =
        take_ffi_json(unsafe { sw_mobile_record_network_outcome(handle, pair_ack_c.as_ptr()) });
    assert_eq!(pair_ack_out["ok"], true, "{pair_ack_out}");
    assert_eq!(pair_ack_out["paired_ack_verified"], true, "{pair_ack_out}");

    let make_signed_card = |approval_id: &str,
                            payload_sha: &str,
                            nonce: &str,
                            mode: MeshApprovalToctouMode,
                            created_at_ms: u64,
                            expires_at_ms: u64,
                            preview_sandbox: Option<bool>|
     -> Value {
        let signed_sb = preview_sandbox.unwrap_or(false);
        let tx = build_approval_card_transcript_v2(
            hub_id,
            approval_id,
            "file_edit",
            "high",
            "Update mobile workspace file",
            "@@ -1 +1 @@",
            payload_sha,
            nonce,
            mode,
            created_at_ms,
            expires_at_ms,
            signed_sb,
        );
        let sig = hex_encode(&ed25519_sign(&desktop_sk, tx.as_bytes()));
        json!({
            "hub_id": hub_id,
            "desktop_public_key_hex": desktop_pk_hex,
            "approval_id": approval_id,
            "tool_name": "file_edit",
            "risk_label": "high",
            "summary": "Update mobile workspace file",
            "diff_or_preview": "@@ -1 +1 @@",
            "payload_sha256": payload_sha,
            "preview_sandbox": signed_sb,
            "biometric_challenge_nonce": nonce,
            "toctou_mode": mode.as_str(),
            "created_at_ms": created_at_ms,
            "expires_at_ms": expires_at_ms,
            "card_transcript_sha256": sha256_hex(tx.as_bytes()),
            "desktop_signature_hex": sig,
        })
    };

    let submit_mobile_decision = |approval_id: &str,
                                  payload_sha: &str,
                                  nonce: &str,
                                  decision: &str,
                                  ts_ms: u64,
                                  card: Value|
     -> Value {
        let bio_tx = build_biometric_assertion_transcript(
            device_id,
            approval_id,
            nonce,
            payload_sha,
            decision,
            ts_ms,
            "face_id",
        );
        let bio_sig = hex_encode(&p256_encode_der_signature(
            &p256_sign_sha256_rfc6979(&hw_bio_sk, bio_tx.as_bytes()).unwrap(),
        ));
        let req_c = CString::new(
            json!({
                "approval_id": approval_id,
                "payload_sha256": payload_sha,
                "decision": decision,
                "biometric_modality": "face_id",
                "device_id": device_id,
                "timestamp_ms": ts_ms,
                "biometric_challenge_nonce": nonce,
                "biometric_assertion_sig_hex": bio_sig,
                "approval_card_json": card,
            })
            .to_string(),
        )
        .unwrap();
        // SAFETY: `handle` is live and `req_c` is a valid NUL-terminated JSON string.
        take_ffi_json(unsafe { sw_mobile_decide_remote_approval(handle, req_c.as_ptr()) })
    };

    let make_signed_decide_ack = |approval_id: &str,
                                  payload_sha: &str,
                                  nonce: &str,
                                  decision: &str,
                                  mode: MeshApprovalToctouMode,
                                  commit_ts: u64|
     -> Value {
        let ws = mode == MeshApprovalToctouMode::WorkspaceFiles;
        let cl = mode == MeshApprovalToctouMode::Closure;
        let ack_tx = build_approval_decide_ack_transcript_v2(
            hub_id,
            approval_id,
            device_id,
            decision,
            payload_sha,
            nonce,
            commit_ts,
            false,
        );
        let toctou_tx = build_approval_decide_ack_toctou_transcript_v2(
            hub_id,
            approval_id,
            device_id,
            decision,
            payload_sha,
            nonce,
            mode,
            ws || cl,
            ws,
            cl,
            true,
            true,
            commit_ts,
            false,
        );
        json!({
            "status": "decided",
            "idempotent_replay": false,
            "hub_id": hub_id,
            "desktop_public_key_hex": desktop_pk_hex,
            "approval_id": approval_id,
            "decided_by_device_id": device_id,
            "decision": decision,
            "permission_answer": decision,
            "payload_sha256": payload_sha,
            "preview_sandbox": false,
            "biometric_challenge_nonce": nonce,
            "toctou_mode": mode.as_str(),
            "toctou_verified": ws || cl,
            "workspace_toctou_verified": ws,
            "closure_toctou_verified": cl,
            "biometric_verified": true,
            "hardware_attestation_verified": true,
            "server_commit_timestamp_ms": commit_ts,
            "ack_transcript_sha256": sha256_hex(ack_tx.as_bytes()),
            "desktop_signature_hex": hex_encode(&ed25519_sign(&desktop_sk, ack_tx.as_bytes())),
            "desktop_toctou_signature_hex": hex_encode(&ed25519_sign(&desktop_sk, toctou_tx.as_bytes())),
            "cloud_bytes_sent": 0,
        })
    };

    let record_decide_ack_ffi =
        |approval_id: &str, decision: &str, payload_sha: &str, ack: Value| -> Value {
            let out_c = CString::new(
                json!({
                    "purpose": "lan_pairing",
                    "url": format!("{endpoint}/api/mesh/approvals/{approval_id}/decide"),
                    "resolved_ip": "192.168.1.77",
                    "status_code": 200,
                    "tx_bytes": 180,
                    "rx_bytes": 140,
                    "expected_approval_id": approval_id,
                    "expected_decision": decision,
                    "expected_payload_sha256": payload_sha,
                    "decide_response_json": ack,
                })
                .to_string(),
            )
            .unwrap();
            // SAFETY: `handle` is live and `out_c` is a valid NUL-terminated JSON string.
            take_ffi_json(unsafe { sw_mobile_record_network_outcome(handle, out_c.as_ptr()) })
        };

    // Case 1: Valid desktop-signed `"once"` ack (`workspace_files` AND `closure` TOCTOU).
    for (idx, mode) in [
        MeshApprovalToctouMode::WorkspaceFiles,
        MeshApprovalToctouMode::Closure,
    ]
    .into_iter()
    .enumerate()
    {
        let approval_id = format!("appr_once_{idx}");
        let payload_sha = format!("{:02x}", 0xa1 + idx).repeat(32);
        let nonce = format!("nonce_once_valid_{idx:04}");
        let card = make_signed_card(
            &approval_id,
            &payload_sha,
            &nonce,
            mode,
            now_ms - 1_000,
            now_ms + 60_000,
            None,
        );
        let dec_out =
            submit_mobile_decision(&approval_id, &payload_sha, &nonce, "once", now_ms, card);
        assert_eq!(dec_out["ok"], true, "{dec_out}");
        assert_eq!(dec_out["decision"], "once");

        let ack = make_signed_decide_ack(
            &approval_id,
            &payload_sha,
            &nonce,
            "once",
            mode,
            now_ms + 50,
        );
        assert!(parse_and_verify_signed_mesh_decide_response_with_card_pin(
            &ack.to_string(),
            &desktop_pk,
            Some(&approval_id),
            Some(device_id),
            Some("once"),
            Some(&payload_sha),
            Some(&nonce),
            Some(mode),
        )
        .is_ok());
        let ffi_ack = record_decide_ack_ffi(&approval_id, "once", &payload_sha, ack);
        assert_eq!(ffi_ack["ok"], true, "{ffi_ack}");
        assert_eq!(ffi_ack["decide_ack_verified"], true);
        assert_eq!(ffi_ack["desktop_signature_verified"], true);
        assert_eq!(ffi_ack["toctou_mode"], mode.as_str());
        assert_eq!(
            ffi_ack["workspace_toctou_verified"],
            mode == MeshApprovalToctouMode::WorkspaceFiles
        );
        assert_eq!(
            ffi_ack["closure_toctou_verified"],
            mode == MeshApprovalToctouMode::Closure
        );
    }

    // Case 2: Valid desktop-signed `"deny"` ack.
    {
        let approval_id = "appr_deny_valid";
        let payload_sha = "b2".repeat(32);
        let nonce = "nonce_deny_valid_0002";
        let card = make_signed_card(
            approval_id,
            &payload_sha,
            nonce,
            MeshApprovalToctouMode::WorkspaceFiles,
            now_ms - 1_000,
            now_ms + 60_000,
            None,
        );
        let dec_out =
            submit_mobile_decision(approval_id, &payload_sha, nonce, "deny", now_ms, card);
        assert_eq!(dec_out["ok"], true, "{dec_out}");
        assert_eq!(dec_out["decision"], "deny");

        let ack = make_signed_decide_ack(
            approval_id,
            &payload_sha,
            nonce,
            "deny",
            MeshApprovalToctouMode::WorkspaceFiles,
            now_ms + 50,
        );
        assert!(parse_and_verify_signed_mesh_decide_response_with_card_pin(
            &ack.to_string(),
            &desktop_pk,
            Some(approval_id),
            Some(device_id),
            Some("deny"),
            Some(&payload_sha),
            Some(nonce),
            Some(MeshApprovalToctouMode::WorkspaceFiles),
        )
        .is_ok());
        let ffi_ack = record_decide_ack_ffi(approval_id, "deny", &payload_sha, ack);
        assert_eq!(ffi_ack["ok"], true, "{ffi_ack}");
        assert_eq!(ffi_ack["decide_ack_verified"], true);
        assert_eq!(ffi_ack["decision"], "deny");
    }

    // Cases 3, 4, 5 on an active pending decision:
    // - Case 3: Forged `desktop_signature_hex` -> rejected fail-closed;
    // - Case 4: Missing AND forged `desktop_toctou_signature_hex` -> rejected fail-closed;
    // - Case 5: Mismatched `toctou_mode` (`closure` ack vs `workspace_files` signed card) -> rejected fail-closed.
    {
        let approval_id = "appr_neg_gates";
        let payload_sha = "c3".repeat(32);
        let nonce = "nonce_neg_gates_0003";
        let card = make_signed_card(
            approval_id,
            &payload_sha,
            nonce,
            MeshApprovalToctouMode::WorkspaceFiles,
            now_ms - 1_000,
            now_ms + 60_000,
            None,
        );
        let dec_out =
            submit_mobile_decision(approval_id, &payload_sha, nonce, "once", now_ms, card);
        assert_eq!(dec_out["ok"], true, "{dec_out}");

        let clean_ack = make_signed_decide_ack(
            approval_id,
            &payload_sha,
            nonce,
            "once",
            MeshApprovalToctouMode::WorkspaceFiles,
            now_ms + 60,
        );

        // Case 3: Forged `desktop_signature_hex`.
        let mut forged_sig_ack = clean_ack.clone();
        forged_sig_ack["desktop_signature_hex"] = json!("00".repeat(64));
        assert!(parse_and_verify_signed_mesh_decide_response_with_card_pin(
            &forged_sig_ack.to_string(),
            &desktop_pk,
            Some(approval_id),
            Some(device_id),
            Some("once"),
            Some(&payload_sha),
            Some(nonce),
            Some(MeshApprovalToctouMode::WorkspaceFiles),
        )
        .is_err());
        let forged_ffi = record_decide_ack_ffi(approval_id, "once", &payload_sha, forged_sig_ack);
        assert_eq!(forged_ffi["ok"], false, "{forged_ffi}");
        assert_eq!(forged_ffi["error"], "approval_decide_response_unverified");

        // Case 4a: Missing `desktop_toctou_signature_hex`.
        let mut missing_toctou_ack = clean_ack.clone();
        missing_toctou_ack
            .as_object_mut()
            .unwrap()
            .remove("desktop_toctou_signature_hex");
        assert!(parse_and_verify_signed_mesh_decide_response_with_card_pin(
            &missing_toctou_ack.to_string(),
            &desktop_pk,
            Some(approval_id),
            Some(device_id),
            Some("once"),
            Some(&payload_sha),
            Some(nonce),
            Some(MeshApprovalToctouMode::WorkspaceFiles),
        )
        .is_err());
        let missing_toctou_ffi =
            record_decide_ack_ffi(approval_id, "once", &payload_sha, missing_toctou_ack);
        assert_eq!(missing_toctou_ffi["ok"], false, "{missing_toctou_ffi}");
        assert_eq!(
            missing_toctou_ffi["error"],
            "approval_decide_response_unverified"
        );

        // Case 4b: Forged `desktop_toctou_signature_hex`.
        let mut forged_toctou_ack = clean_ack.clone();
        forged_toctou_ack["desktop_toctou_signature_hex"] = json!("ff".repeat(64));
        assert!(parse_and_verify_signed_mesh_decide_response_with_card_pin(
            &forged_toctou_ack.to_string(),
            &desktop_pk,
            Some(approval_id),
            Some(device_id),
            Some("once"),
            Some(&payload_sha),
            Some(nonce),
            Some(MeshApprovalToctouMode::WorkspaceFiles),
        )
        .is_err());
        let forged_toctou_ffi =
            record_decide_ack_ffi(approval_id, "once", &payload_sha, forged_toctou_ack);
        assert_eq!(forged_toctou_ffi["ok"], false, "{forged_toctou_ffi}");
        assert_eq!(
            forged_toctou_ffi["error"],
            "approval_decide_response_unverified"
        );

        // Case 5: Desktop-signed ack with `toctou_mode: "closure"` mismatching card's `"workspace_files"`.
        let mismatched_mode_ack = make_signed_decide_ack(
            approval_id,
            &payload_sha,
            nonce,
            "once",
            MeshApprovalToctouMode::Closure,
            now_ms + 60,
        );
        assert!(parse_and_verify_signed_mesh_decide_response_with_card_pin(
            &mismatched_mode_ack.to_string(),
            &desktop_pk,
            Some(approval_id),
            Some(device_id),
            Some("once"),
            Some(&payload_sha),
            Some(nonce),
            Some(MeshApprovalToctouMode::WorkspaceFiles),
        )
        .is_err());
        let mismatch_ffi =
            record_decide_ack_ffi(approval_id, "once", &payload_sha, mismatched_mode_ack);
        assert_eq!(mismatch_ffi["ok"], false, "{mismatch_ffi}");
        assert_eq!(mismatch_ffi["error"], "approval_decide_response_unverified");

        // Case 6a: Preview-sandbox `/decide` ack AND expired `server_commit_timestamp_ms >= card_expires_at_ms`
        //          on the pending decision are rejected fail-closed by shipped FFI!
        let mut sandbox_ack = clean_ack.clone();
        sandbox_ack["preview_sandbox"] = json!(true);
        assert!(parse_and_verify_signed_mesh_decide_response_with_card_pin(
            &sandbox_ack.to_string(),
            &desktop_pk,
            Some(approval_id),
            Some(device_id),
            Some("once"),
            Some(&payload_sha),
            Some(nonce),
            Some(MeshApprovalToctouMode::WorkspaceFiles),
        )
        .is_err());
        let sandbox_ack_ffi = record_decide_ack_ffi(approval_id, "once", &payload_sha, sandbox_ack);
        assert_eq!(sandbox_ack_ffi["ok"], false, "{sandbox_ack_ffi}");
        assert_eq!(
            sandbox_ack_ffi["error"],
            "approval_decide_response_unverified"
        );

        let expired_commit_ack = make_signed_decide_ack(
            approval_id,
            &payload_sha,
            nonce,
            "once",
            MeshApprovalToctouMode::WorkspaceFiles,
            now_ms + 60_000,
        );
        let expired_ack_ffi =
            record_decide_ack_ffi(approval_id, "once", &payload_sha, expired_commit_ack);
        assert_eq!(expired_ack_ffi["ok"], false, "{expired_ack_ffi}");
        assert_eq!(
            expired_ack_ffi["error"],
            "approval_decide_response_unverified"
        );
    }

    // Case 6b: Preview-sandbox card AND expired card submitted directly to
    //          `sw_mobile_decide_remote_approval` MUST both be rejected fail-closed!
    {
        let sb_card = make_signed_card(
            "appr_sandbox_card",
            &"d4".repeat(32),
            "nonce_sandbox_card_04",
            MeshApprovalToctouMode::WorkspaceFiles,
            now_ms - 1_000,
            now_ms + 60_000,
            Some(true),
        );
        let sb_out = submit_mobile_decision(
            "appr_sandbox_card",
            &"d4".repeat(32),
            "nonce_sandbox_card_04",
            "once",
            now_ms,
            sb_card.clone(),
        );
        assert_eq!(sb_out["ok"], false, "{sb_out}");
        assert_eq!(sb_out["error"], "approval_preview_sandbox_rejected");

        // P2-1: Stripping or flipping `"preview_sandbox"` on a signed sandbox card MUST fail with `approval_card_unverified`!
        let mut stripped_sb_card = sb_card.clone();
        stripped_sb_card
            .as_object_mut()
            .unwrap()
            .remove("preview_sandbox");
        let stripped_sb_out = submit_mobile_decision(
            "appr_sandbox_card",
            &"d4".repeat(32),
            "nonce_sandbox_card_04",
            "once",
            now_ms,
            stripped_sb_card,
        );
        assert_eq!(stripped_sb_out["ok"], false, "{stripped_sb_out}");
        assert_eq!(stripped_sb_out["error"], "approval_card_unverified");

        let mut flipped_sb_card = sb_card;
        flipped_sb_card["preview_sandbox"] = json!(false);
        let flipped_sb_out = submit_mobile_decision(
            "appr_sandbox_card",
            &"d4".repeat(32),
            "nonce_sandbox_card_04",
            "once",
            now_ms,
            flipped_sb_card,
        );
        assert_eq!(flipped_sb_out["ok"], false, "{flipped_sb_out}");
        assert_eq!(flipped_sb_out["error"], "approval_card_unverified");

        let exp_card = make_signed_card(
            "appr_expired_card",
            &"e5".repeat(32),
            "nonce_expired_card_05",
            MeshApprovalToctouMode::WorkspaceFiles,
            now_ms - 20_000,
            now_ms - 1_000,
            None,
        );
        let exp_out = submit_mobile_decision(
            "appr_expired_card",
            &"e5".repeat(32),
            "nonce_expired_card_05",
            "once",
            now_ms,
            exp_card,
        );
        assert_eq!(exp_out["ok"], false, "{exp_out}");
        assert_eq!(exp_out["error"], "approval_card_expired");
    }

    // SAFETY: `handle` was returned by `sw_mobile_init` and is destroyed once at test teardown.
    unsafe { sw_mobile_destroy(handle) };
}
