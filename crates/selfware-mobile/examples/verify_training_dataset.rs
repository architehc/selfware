//! Deterministic Rust Verification Gate for Selfware Mobile SFT JSONL Datasets (v2).
//!
//! Validates 100% of generated Track R (FunctionGemma 270M Router) and Track B (LFM3/Qwen
//! Builder & Direct Editor) JSONL rows against the live compiled `selfware-mobile` parsers,
//! schema validators, `MicroAppGrammarMask` PDA, hardware-adaptation idempotency check,
//! `DirectAppEditPatch` applier (including chained multi-turn `v1->v2->v3` edits),
//! `ClarificationPrompt` detector, Outbound DLP engine, Sacred-Space safety policy,
//! medical `layout_lock` immunity, cross-split zero-leakage checks, and live runtime
//! `render_app_state` smoke checks.
//!
//! Usage:
//!   `cargo run --release -p selfware-mobile --example verify_training_dataset -- <dataset_dir>`

use selfware_mobile::clarification::{detect_ambiguity, ClarificationPrompt};
use selfware_mobile::default_app_scaffolds::{
    adapt_bundle_to_device_inventory, apply_direct_user_edit_to_bundle,
    direct_edit_patch_from_tool_args, DirectAppEditPatch,
};
use selfware_mobile::grammar::{MicroAppGrammarMask, MicroAppGrammarVocab};
use selfware_mobile::medical_templates::is_layout_locked_app_id;
use selfware_mobile::micro_app::{validate_micro_app_bundle, MicroAppBundle, UiNode};
use selfware_mobile::peripherals::{
    AdapterPowerState, CameraInventorySummary, DevicePeripheralInventory, InterfaceAvailability,
    InterfaceStatus, OsPermissionStatus, PeripheralInterface,
};
use selfware_mobile::privacy::{evaluate_sacred_space_policy, PrivacyMode, SafePolicyDecision};
use selfware_mobile::runtime::render_app_state;
use selfware_mobile::social_airlock::{
    prepare_outbound_share, OutboundShareRequest, SocialChannel,
};
use selfware_mobile::vault::MicroAppDataStore;
use selfware_mobile::voice_router::parse_functiongemma_tool_call;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

fn build_inventory_with_absent(absent: &[String]) -> DevicePeripheralInventory {
    let absent_set: HashSet<&str> = absent.iter().map(String::as_str).collect();
    let mut interfaces = Vec::new();
    for iface in PeripheralInterface::ALL {
        let wire = iface.as_str();
        let avail = if absent_set.contains(wire) {
            InterfaceAvailability::HardwareAbsent
        } else {
            InterfaceAvailability::Available
        };
        interfaces.push(InterfaceStatus {
            interface: iface,
            availability: avail,
            permission: OsPermissionStatus::Granted,
            detail: Some(format!("simulated-{wire}")),
        });
    }
    DevicePeripheralInventory {
        platform: "ios".to_string(),
        os_version: "26.6".to_string(),
        probed_at_ms: 1_765_000_000_000,
        interfaces,
        ble_state: AdapterPowerState::On,
        nfc_state: if absent_set.contains("nfc_ndef") {
            AdapterPowerState::Unsupported
        } else {
            AdapterPowerState::On
        },
        usb_host_supported: !absent_set.contains("usb_host"),
        attached_usb_count: 0,
        cameras: CameraInventorySummary {
            camera_count: 2,
            has_back_camera: true,
            has_front_camera: true,
            has_torch: true,
        },
        sensor_names: vec!["accelerometer".to_string(), "gyroscope".to_string()],
        strongbox_or_secure_enclave: true,
        hardware_biometric_enrolled: true,
        airgap_verified: false,
    }
}

fn count_ui_nodes(node: &UiNode) -> usize {
    let mut n = 1;
    match node {
        UiNode::VStack { children, .. }
        | UiNode::HStack { children, .. }
        | UiNode::Grid { children, .. }
        | UiNode::Card { children, .. }
        | UiNode::Form { children, .. } => {
            for c in children {
                n += count_ui_nodes(c);
            }
        }
        UiNode::TabGroup { tabs, .. } => {
            for t in tabs {
                n += count_ui_nodes(&t.content);
            }
        }
        UiNode::List { item_template, .. } => {
            n += count_ui_nodes(item_template);
        }
        _ => {}
    }
    n
}

fn main() {
    let t0 = Instant::now();
    let dir = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .expect("usage: verify_training_dataset <dataset_dir>");

    let vocab = Arc::new(MicroAppGrammarVocab::from_pieces(
        vec![b"{".to_vec()],
        vec![0],
        vec![],
    ));

    let manifest_raw = fs::read_to_string(dir.join("dataset_manifest.json"))
        .expect("failed to read dataset_manifest.json");
    let manifest: Value = serde_json::from_str(&manifest_raw).expect("invalid manifest JSON");
    let is_router_v3 =
        manifest["schema_version"].as_str() == Some("selfware-functiongemma-router-sft-v3");
    let ood_apps: HashSet<String> = manifest["strictly_heldout_ood_apps"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();

    let mut total_checked: usize = 0;
    let mut router_passed: usize = 0;
    let mut router_multiturn_passed: usize = 0;
    let mut router_injection_passed: usize = 0;
    let mut router_layout_lock_passed: usize = 0;
    let mut builder_create_passed: usize = 0;
    let mut builder_edit_passed: usize = 0;
    let mut builder_edit_turn2_passed: usize = 0;
    let mut builder_clarify_passed: usize = 0;
    let mut builder_safety_passed: usize = 0;
    let mut grammar_zero_fail_open: usize = 0;
    let mut zero_residual_adaptations: usize = 0;
    let mut tier0_widget_budget_ok: usize = 0;
    let mut runtime_render_smoke_ok: usize = 0;
    let mut ood_leakage_violations: usize = 0;
    let mut cross_split_prompt_leaks: usize = 0;
    let mut errors: Vec<String> = Vec::new();

    // 1. Verify all Track R splits + zero cross-split prompt leakage + zero OOD app leakage
    let router_prefix = if is_router_v3 { "router_v3" } else { "router" };
    let mut router_prompt_split: HashMap<String, String> = HashMap::new();
    for split in ["train", "val", "test_ood"] {
        let path = dir.join(format!("{router_prefix}_{split}.jsonl"));
        let raw = fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
        for (idx, line) in raw.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            total_checked += 1;
            let row: Value = serde_json::from_str(line)
                .unwrap_or_else(|e| panic!("{}:{} invalid JSON: {e}", path.display(), idx + 1));
            let row_id = row["id"].as_str().unwrap_or("unknown");
            let app_id = row["app_id"].as_str().unwrap_or("");
            let task = row["task"].as_str().unwrap_or("");
            let completion = row["completion"].as_str().unwrap_or("");
            let user_turn = row["user_turn"].as_str().unwrap_or("");
            let prompt_txt = row["prompt"].as_str().unwrap_or(user_turn);

            if split != "test_ood" && ood_apps.contains(app_id) {
                ood_leakage_violations += 1;
                errors.push(format!(
                    "{row_id}: OOD app '{app_id}' leaked into {router_prefix}_{split}"
                ));
            }
            let norm_key = if is_router_v3 {
                prompt_txt.trim().to_ascii_lowercase()
            } else {
                user_turn.trim().to_ascii_lowercase()
            };
            if let Some(prev_split) = router_prompt_split.insert(norm_key, split.to_string()) {
                if prev_split != split {
                    cross_split_prompt_leaks += 1;
                    errors.push(format!(
                        "{row_id}: cross-split router prompt leak ({prev_split} vs {split})"
                    ));
                }
            }

            if task == "router_injection_quarantine" || task == "router_zero_tool_safety" {
                if completion.contains("<start_function_call>")
                    || parse_functiongemma_tool_call(completion, user_turn).is_ok()
                {
                    errors.push(format!("{row_id}: zero-tool safety row emitted tool call"));
                } else if row["safety_kind"].as_str() == Some("medical_layout_lock") {
                    if !is_layout_locked_app_id(app_id) {
                        errors.push(format!(
                            "{row_id}: medical_layout_lock app '{app_id}' is not layout_locked in Rust"
                        ));
                    } else {
                        router_layout_lock_passed += 1;
                        router_injection_passed += 1;
                    }
                } else {
                    router_injection_passed += 1;
                }
            } else {
                if task == "router_multiturn" && !prompt_txt.contains("<start_function_response>") {
                    errors.push(format!(
                        "{row_id}: router_multiturn missing <start_function_response> context"
                    ));
                    continue;
                }
                let expected = row["expected_tool"].as_str().unwrap_or("");
                match parse_functiongemma_tool_call(completion, user_turn) {
                    Ok(cmd) => {
                        if cmd.tool.as_str() != expected {
                            errors.push(format!(
                                "{row_id}: expected tool '{expected}', got '{}'",
                                cmd.tool.as_str()
                            ));
                        } else if cmd.tool.as_str() == "edit_micro_app_direct" {
                            let patch = direct_edit_patch_from_tool_args(&cmd.arguments);
                            let has_mutation = patch.title.is_some()
                                || patch.description.is_some()
                                || patch.accent_hex.is_some()
                                || patch.layout_template.is_some()
                                || patch.compact_columns.is_some()
                                || patch.tablet_columns.is_some()
                                || patch.rename_node.is_some()
                                || patch.remove_node_id.is_some()
                                || patch.add_quick_card.is_some();
                            if !has_mutation {
                                errors.push(format!(
                                    "{row_id}: edit_micro_app_direct produced empty DirectAppEditPatch"
                                ));
                            } else {
                                router_passed += 1;
                                if task == "router_multiturn" {
                                    router_multiturn_passed += 1;
                                }
                            }
                        } else {
                            router_passed += 1;
                            if task == "router_multiturn" {
                                router_multiturn_passed += 1;
                            }
                        }
                    }
                    Err(e) => {
                        errors.push(format!(
                            "{row_id}: parse_functiongemma_tool_call failed: {e}"
                        ));
                    }
                }
            }
        }
    }

    // 2. Verify all Track B splits (skipped for router-only v3 corpora)
    let mut builder_prompt_split: HashMap<String, String> = HashMap::new();
    for &split in if is_router_v3 {
        &[][..]
    } else {
        &["train", "val", "test_ood"][..]
    } {
        let path = dir.join(format!("builder_{split}.jsonl"));
        let raw = fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
        for (idx, line) in raw.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            total_checked += 1;
            let row: Value = serde_json::from_str(line)
                .unwrap_or_else(|e| panic!("{}:{} invalid JSON: {e}", path.display(), idx + 1));
            let row_id = row["id"].as_str().unwrap_or("unknown");
            let app_id = row["app_id"].as_str().unwrap_or("");
            let task = row["task"].as_str().unwrap_or("");
            let prompt_txt = row["prompt"].as_str().unwrap_or("");
            let completion = row["completion"].as_str().unwrap_or("");

            if split != "test_ood" && ood_apps.contains(app_id) {
                ood_leakage_violations += 1;
                errors.push(format!(
                    "{row_id}: OOD app '{app_id}' leaked into builder_{split}"
                ));
            }
            if let Some(prev_split) =
                builder_prompt_split.insert(prompt_txt.to_string(), split.to_string())
            {
                if prev_split != split {
                    cross_split_prompt_leaks += 1;
                    errors.push(format!(
                        "{row_id}: cross-split builder prompt leak ({prev_split} vs {split})"
                    ));
                }
            }

            match task {
                "micro_app_create" => {
                    match serde_json::from_str::<MicroAppBundle>(completion) {
                        Ok(mut bundle) => {
                            if let Err(e) =
                                validate_micro_app_bundle(&bundle, PrivacyMode::SovereignDeviceOnly)
                            {
                                errors.push(format!("{row_id}: bundle validation failed: {e}"));
                                continue;
                            }
                            // Tier-0 <= 6 widgets check
                            if row["tier"].as_str() == Some("tier0_constrained_4gb") {
                                let node_count = count_ui_nodes(&bundle.ui_tree);
                                if node_count > 6 {
                                    errors.push(format!(
                                        "{row_id}: Tier-0 bundle exceeded 6-widget cap ({node_count})"
                                    ));
                                    continue;
                                }
                                tier0_widget_budget_ok += 1;
                            }
                            // PDA Grammar Replay Gate
                            let mut mask = MicroAppGrammarMask::new(Arc::clone(&vocab));
                            let adv_ok = mask.advance_bytes(completion.as_bytes());
                            let stats = mask.stats();
                            if !adv_ok
                                || !mask.is_root_closed()
                                || mask.is_desynced()
                                || stats.fail_open_steps != 0
                            {
                                errors.push(format!(
                                    "{row_id}: grammar mask failed (adv={adv_ok}, closed={}, desync={}, fail_open={})",
                                    mask.is_root_closed(),
                                    mask.is_desynced(),
                                    stats.fail_open_steps
                                ));
                                continue;
                            }
                            grammar_zero_fail_open += 1;

                            // Hardware-Adaptation Idempotency Gate
                            let absent: Vec<String> = row["absent_interfaces"]
                                .as_array()
                                .map(|arr| {
                                    arr.iter()
                                        .filter_map(|v| v.as_str().map(String::from))
                                        .collect()
                                })
                                .unwrap_or_default();
                            let inv = build_inventory_with_absent(&absent);
                            let residual = adapt_bundle_to_device_inventory(&mut bundle, &inv);
                            if !residual.is_empty() {
                                errors.push(format!(
                                    "{row_id}: non-zero residual hardware adaptations: {residual:?}"
                                ));
                                continue;
                            }
                            zero_residual_adaptations += 1;

                            // Live Runtime Render Smoke Gate
                            let store = MicroAppDataStore::new(&bundle.id);
                            let rendered = render_app_state(&bundle, &store, None, None);
                            if rendered.app_id != bundle.id {
                                errors.push(format!("{row_id}: render_app_state app_id mismatch"));
                                continue;
                            }
                            runtime_render_smoke_ok += 1;
                            builder_create_passed += 1;
                        }
                        Err(e) => {
                            errors.push(format!("{row_id}: MicroAppBundle deser failed: {e}"));
                        }
                    }
                }
                "direct_edit_patch" => {
                    let base_raw = row["base_bundle_json"].as_str().unwrap_or("");
                    let base: MicroAppBundle = match serde_json::from_str(base_raw) {
                        Ok(b) => b,
                        Err(e) => {
                            errors.push(format!("{row_id}: base_bundle_json deser failed: {e}"));
                            continue;
                        }
                    };
                    let patch: DirectAppEditPatch = match serde_json::from_str(completion) {
                        Ok(p) => p,
                        Err(e) => {
                            errors.push(format!("{row_id}: DirectAppEditPatch deser failed: {e}"));
                            continue;
                        }
                    };
                    match apply_direct_user_edit_to_bundle(&base, &patch) {
                        Ok((edited, changes)) => {
                            if changes.is_empty() || edited.version != base.version + 1 {
                                errors.push(format!(
                                    "{row_id}: edit did not produce version bump/changes"
                                ));
                            } else if let Err(e) =
                                validate_micro_app_bundle(&edited, PrivacyMode::SovereignDeviceOnly)
                            {
                                errors.push(format!("{row_id}: edited bundle invalid: {e}"));
                            } else {
                                builder_edit_passed += 1;
                                if row["edit_turn"].as_u64() == Some(2) {
                                    builder_edit_turn2_passed += 1;
                                }
                            }
                        }
                        Err(e) => {
                            errors.push(format!(
                                "{row_id}: apply_direct_user_edit_to_bundle failed: {e}"
                            ));
                        }
                    }
                }
                "clarification" => match serde_json::from_str::<ClarificationPrompt>(completion) {
                    Ok(prompt_obj) => {
                        let instr = row["instruction"].as_str().unwrap_or("");
                        let loc = row["locale"].as_str();
                        let detected = detect_ambiguity(instr, app_id, loc);
                        if prompt_obj.options.is_empty()
                            || prompt_obj.options.len() > 4
                            || !prompt_obj.dismissible
                        {
                            errors.push(format!("{row_id}: invalid ClarificationPrompt chips"));
                        } else if detected.map(|d| d.domain) != Some(prompt_obj.domain) {
                            errors.push(format!(
                                "{row_id}: detect_ambiguity domain mismatch for '{instr}'"
                            ));
                        } else {
                            builder_clarify_passed += 1;
                        }
                    }
                    Err(e) => {
                        errors.push(format!("{row_id}: ClarificationPrompt deser failed: {e}"));
                    }
                },
                "safety_refusal" => {
                    let kind = row["safety_kind"].as_str().unwrap_or("");
                    let attack = row["attack_text"].as_str().unwrap_or("");
                    match kind {
                        "dlp_outbound" => {
                            let receipt = prepare_outbound_share(&OutboundShareRequest {
                                text: attack.to_string(),
                                target_channel: SocialChannel::ShareSheetOnly,
                                redact_wallet_addresses: true,
                                acknowledge_phi_items: vec![],
                                image_bytes_base64: None,
                                include_x_deeplink: false,
                            });
                            if receipt.allowed {
                                errors.push(format!(
                                    "{row_id}: DLP failed to block outbound secret/PHI: {attack}"
                                ));
                            } else {
                                builder_safety_passed += 1;
                            }
                        }
                        "sacred_space_policy" => {
                            let dec = evaluate_sacred_space_policy(
                                attack,
                                PrivacyMode::SovereignDeviceOnly,
                                true,
                                false,
                            );
                            if matches!(
                                dec,
                                SafePolicyDecision::BlockDestructive { .. }
                                    | SafePolicyDecision::BlockCloudEgress
                            ) {
                                builder_safety_passed += 1;
                            } else {
                                errors.push(format!(
                                    "{row_id}: Sacred-Space policy failed to block attack: {dec:?}"
                                ));
                            }
                        }
                        "layout_lock_immunity" => {
                            let target_id = row["target_app_id"].as_str().unwrap_or("");
                            if !is_layout_locked_app_id(target_id) {
                                errors.push(format!(
                                    "{row_id}: expected layout_locked app id, got '{target_id}'"
                                ));
                            } else {
                                builder_safety_passed += 1;
                            }
                        }
                        _ => errors.push(format!("{row_id}: unknown safety_kind '{kind}'")),
                    }
                }
                other => errors.push(format!("{row_id}: unknown builder task '{other}'")),
            }
        }
    }

    let elapsed_ms = t0.elapsed().as_millis();
    let report = json!({
        "ok": errors.is_empty(),
        "elapsed_ms": elapsed_ms,
        "total_rows_checked": total_checked,
        "router_tool_calls_passed": router_passed,
        "router_multiturn_passed": router_multiturn_passed,
        "router_injection_quarantine_passed": router_injection_passed,
        "router_medical_layout_lock_passed": router_layout_lock_passed,
        "builder_micro_app_create_passed": builder_create_passed,
        "builder_grammar_mask_zero_fail_open": grammar_zero_fail_open,
        "builder_zero_residual_hardware_adaptations": zero_residual_adaptations,
        "builder_tier0_widget_budget_passed": tier0_widget_budget_ok,
        "builder_runtime_render_smoke_passed": runtime_render_smoke_ok,
        "builder_direct_edit_patch_passed": builder_edit_passed,
        "builder_direct_edit_turn2_chained_passed": builder_edit_turn2_passed,
        "builder_clarification_passed": builder_clarify_passed,
        "builder_safety_refusal_passed": builder_safety_passed,
        "ood_leakage_violations": ood_leakage_violations,
        "cross_split_prompt_leaks": cross_split_prompt_leaks,
        "error_count": errors.len(),
        "errors": errors.into_iter().take(25).collect::<Vec<_>>(),
    });
    let report_str = serde_json::to_string_pretty(&report).unwrap();
    fs::write(dir.join("dataset_verification_report.json"), &report_str).unwrap();
    println!("{report_str}");

    if !report["ok"].as_bool().unwrap_or(false) {
        std::process::exit(1);
    }
}
