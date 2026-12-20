//! Conformance tests for the mobile halves of the top-4 formal models:
//! `formal/ApprovalTranscriptLifecycleBounds.lean` and
//! `formal/VaultKeyEpochCrashRecoveryBounds.lean`.

use selfware_mobile::ed25519_mesh::{
    build_approval_card_transcript, build_approval_decide_ack_toctou_transcript,
    build_approval_decide_ack_transcript, MeshApprovalToctouMode,
};
use selfware_mobile::migrations::MigrationStatus;
use std::collections::BTreeMap;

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

#[test]
fn approval_transcript_table_matches_rust_builders_and_lifecycle_invariants() {
    let rows = parse_rows(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../formal/approval_transcript_lifecycle_table.json"
    )));
    assert_eq!(
        rows.len(),
        155,
        "11 card + 7 ack + 6 toctou + 3 prefix + 128 lifecycle"
    );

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
            }
            "ack_field" => {
                ack_fields += 1;
                assert_eq!(expected, "bound");
            }
            "toctou_field" => {
                toctou_fields += 1;
                assert_eq!(expected, "bound");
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
                match expected.as_str() {
                    "approved_once" => {
                        assert!(sig && not_expired && !sandbox && hardware && biometric && toctou);
                        assert_eq!(decision, "once");
                    }
                    "rejected_signature" => assert!(!sig),
                    "expired" => assert!(sig && !not_expired),
                    "rejected_sandbox" => assert!(sig && not_expired && sandbox),
                    "denied" => {
                        assert!(sig && not_expired && !sandbox);
                        assert_eq!(decision, "deny");
                    }
                    "rejected_attestation" => {
                        assert!(sig && not_expired && !sandbox && !hardware);
                        assert_eq!(decision, "once");
                    }
                    "rejected_biometric" => {
                        assert!(sig && not_expired && !sandbox && hardware && !biometric);
                        assert_eq!(decision, "once");
                    }
                    "rejected_toctou" => {
                        assert!(sig && not_expired && !sandbox && hardware && biometric && !toctou);
                        assert_eq!(decision, "once");
                    }
                    other => panic!("unexpected lifecycle outcome {other}"),
                }
            }
            other => panic!("unexpected approval domain {other}"),
        }
    }
    assert_eq!(card_fields, 11);
    assert_eq!(ack_fields, 7);
    assert_eq!(toctou_fields, 6);
    assert_eq!(lifecycle, 128);
    assert_eq!(prefixes["card"].as_str(), "selfware-mesh-approval-card:v1");
    assert_eq!(
        prefixes["ack"].as_str(),
        "selfware-mesh-approval-decide-ack:v1"
    );
    assert_eq!(
        prefixes["toctou"].as_str(),
        "selfware-mesh-approval-decide-ack-toctou:v1"
    );

    let card = build_approval_card_transcript(
        "hub-1",
        "approval-1",
        "shell_exec",
        "medium",
        "summary text",
        "preview text",
        "abcdef",
        "challenge",
        MeshApprovalToctouMode::WorkspaceFiles,
        1_000,
        2_000,
    );
    assert!(card.starts_with(&format!("{}:", prefixes["card"])));
    assert_eq!(card.split(':').count(), 13, "2 prefix segments + 11 fields");
    assert!(card.contains("hub-1"));
    assert!(card.contains("workspace_files"));
    assert!(card.contains(":1000:2000"));

    let ack = build_approval_decide_ack_transcript(
        "hub-1",
        "approval-1",
        "device-1",
        "approve_once",
        "abcdef",
        "challenge",
        3_000,
    );
    assert!(ack.starts_with(&format!("{}:", prefixes["ack"])));
    assert_eq!(ack.split(':').count(), 9, "2 prefix segments + 7 fields");
    assert!(ack.contains(":once:"));
    assert!(ack.ends_with(":3000"));

    let toctou = build_approval_decide_ack_toctou_transcript(
        "hub-1",
        "approval-1",
        "device-1",
        "once",
        "abcdef",
        "challenge",
        MeshApprovalToctouMode::Closure,
        true,
        false,
        true,
        true,
        true,
        3_000,
    );
    assert!(toctou.starts_with(&format!("{}:", prefixes["toctou"])));
    assert_eq!(
        toctou.split(':').count(),
        15,
        "2 prefix segments + 13 fields (incl. mode and 5 verification flags)"
    );
    assert!(toctou.contains(":closure:true:false:true:true:true:3000"));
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

    let mut phases = 0usize;
    let mut recoveries = 0usize;
    let mut rotations = 0usize;
    let mut fences = 0usize;

    for [domain, spec, expected] in &rows {
        match domain.as_str() {
            "phase" => {
                phases += 1;
                assert_eq!(expected, "known");
                if spec != "idle" {
                    let parsed: MigrationStatus = serde_json::from_str(&format!("\"{spec}\""))
                        .unwrap_or_else(|e| panic!("unknown MigrationStatus phase {spec}: {e}"));
                    let matched = match spec.as_str() {
                        "preparing" => matches!(parsed, MigrationStatus::Preparing),
                        "backed_up" => matches!(parsed, MigrationStatus::BackedUp),
                        "staged" => matches!(parsed, MigrationStatus::Staged),
                        "swapping" => matches!(parsed, MigrationStatus::Swapping),
                        "committed" => matches!(parsed, MigrationStatus::Committed),
                        "rolled_back" => matches!(parsed, MigrationStatus::RolledBack),
                        "failed" => matches!(parsed, MigrationStatus::Failed),
                        other => panic!("unexpected MigrationStatus phase {other}"),
                    };
                    assert!(matched, "serde variant mismatch for {spec}");
                }
            }
            "recovery" => {
                recoveries += 1;
                let kv = parse_kv(spec);
                let phase = kv["phase"].as_str();
                let committed = kv["manifest_committed"] == "true";
                let backup = kv["backup_valid"] == "true";
                if committed || phase == "committed" {
                    assert_eq!(expected, "new_epoch");
                } else if phase == "idle" || backup {
                    assert_eq!(expected, "old_epoch");
                } else {
                    assert_eq!(expected, "failed_closed");
                }
            }
            "rotation" => {
                rotations += 1;
                let kv = parse_kv(spec);
                let phase = kv["phase"].as_str();
                let retained = kv["previous_key_retained"] == "true";
                let want = match phase {
                    "completed" => "new_epoch",
                    "staged" | "swapping" => {
                        if retained {
                            "old_epoch"
                        } else {
                            "failed_closed"
                        }
                    }
                    "idle" | "rolled_back" => "old_epoch",
                    other => panic!("unexpected rotation phase {other}"),
                };
                assert_eq!(expected, want, "rotation recovery mismatch for {spec}");
            }
            "fence" => {
                fences += 1;
                let kv = parse_kv(spec);
                let allowed = kv["active"] == kv["handle"];
                assert_eq!(expected, if allowed { "allow" } else { "deny" });
            }
            other => panic!("unexpected vault domain {other}"),
        }
    }
    assert_eq!(phases, 8);
    assert_eq!(recoveries, 32);
    assert_eq!(rotations, 10);
    assert_eq!(fences, 5);
}
