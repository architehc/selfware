//! Live Reactive Micro-App Execution Runtime & Deterministic State Resolver.
//!
//! Executes declared local [`SwlAction`] transitions against AES-256-GCM
//! encrypted `data.enc` stores while enforcing [`crate::micro_app::SwlMobileWorkflow`] guardrails
//! BEFORE every mutation, and computes [`RenderedAppState`] deterministically
//! for all 28 declarative 120 Hz native widgets (`Metric`, `ProgressBar`,
//! `LineChart`, `BarChart`, `List`, `Checklist`, `Table`, `TabGroup`,
//! `Grid`, `SearchBar`, `SuggestionChips`, `KanbanBoard`, `FlashcardDeck`, etc.).

use std::collections::BTreeMap;
#[cfg(test)]
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use thiserror::Error;

use crate::layout::AppLayoutTemplate;
use crate::micro_app::{
    check_identifier_field_for_runtime, check_safe_text_for_runtime, compute_local_summary,
    evaluate_guardrails_with_records, fsrs5_review_checked, validate_action_id_bounds,
    validate_action_json_depth_and_fields, validate_app_id, ExportFormat, MicroAppBundle,
    MicroAppError, SwlAction, UiNode, DEFAULT_MAX_RECORDS_PER_COLLECTION, MAX_ACTION_FIELDS,
    MAX_ACTION_ID_BYTES, MAX_ACTION_STRING_BYTES, MAX_COLLECTIONS_PER_APP, MAX_STATE_KV_ENTRIES,
};
use crate::peripherals::{
    PeripheralCommand, PeripheralInterface, PeripheralPolicyEngine, PeripheralPolicyError,
};
use crate::privacy::PrivacyMode;
use crate::vault::{EncryptedVault, MicroAppDataStore, VaultError};
use crate::voice_router::resolve_peripheral_tool_alias;

static RECORD_SEQ: AtomicU64 = AtomicU64::new(1);

/// Typed errors returned by [`execute_action`].
#[derive(Debug, Error)]
pub enum RuntimeError {
    /// Requested action ID is not declared in `bundle.swl_workflow.actions`.
    #[error("undeclared action '{action_id}' for micro-app '{app_id}'")]
    UnknownAction {
        /// Target Micro-App ID.
        app_id: String,
        /// Missing action identifier.
        action_id: String,
    },
    /// Required input key was missing or had an incompatible type.
    #[error("invalid action input for '{field}': {reason}")]
    InvalidInput {
        /// Input field name.
        field: String,
        /// Failure detail.
        reason: String,
    },
    /// Target record for update/delete/toggle/increment was not found.
    #[error("record matching {key_field}='{key_value}' not found in collection '{collection}'")]
    RecordNotFound {
        /// Collection name.
        collection: String,
        /// Lookup key field.
        key_field: String,
        /// Lookup value.
        key_value: String,
    },
    /// Declarative schema or guardrail check rejected the mutation.
    #[error("micro-app guardrail or validation error: {0}")]
    MicroApp(#[from] MicroAppError),
    /// Encrypted vault load or save error.
    #[error("encrypted vault error: {0}")]
    Vault(#[from] VaultError),
    /// Sandboxed local file export error.
    #[error("local export I/O error on '{path}': {reason}")]
    ExportIo {
        /// Export file path.
        path: String,
        /// Underlying error reason.
        reason: String,
    },
    /// Hardware peripheral policy engine rejected access (e.g. disabled by user or ungranted).
    #[error("peripheral policy denied: {0}")]
    PeripheralPolicy(#[from] PeripheralPolicyError),
    /// Hardware Abstraction Layer (HAL) firewall blocked an unsafe capability or URI.
    #[error("HAL firewall blocked ({reason_code}): {message}")]
    FirewallBlocked {
        /// Machine-readable reason code (e.g., `"hal_firewall_blocked"`).
        reason_code: String,
        /// Blocked target name or URI scheme.
        target: String,
        /// Detailed firewall rejection explanation.
        message: String,
        /// Underlying reason text.
        reason: String,
    },
    /// Action completion fence (`op_generation`, `app_id`, `expected_version`, or `expected_data_revision`) rejected a stale mutation (`P1 #7`).
    #[error("stale or mismatched action completion fence rejected: {reason}")]
    StaleActionFence {
        /// Human-readable mismatch reason.
        reason: String,
    },
}

/// Action dispatch request sent from SwiftUI / Jetpack Compose / voice router.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActionDispatchRequest {
    /// Declared [`SwlAction`] identifier to execute.
    pub action_id: String,
    /// Input key-value map bound from form fields, sliders, toggles, or voice slots.
    #[serde(default)]
    pub inputs: BTreeMap<String, Value>,
    /// Optional live search query filtering collections bound to a [`UiNode::SearchBar`].
    #[serde(default)]
    pub search_query: Option<String>,
    /// Optional active tab identifier for a [`UiNode::TabGroup`].
    #[serde(default)]
    pub active_tab: Option<String>,
}

/// Fenced action dispatch envelope pairing [`ActionDispatchRequest`] with `(op_generation, app_id, expected_version)`
/// completion fencing so stale UI callbacks cannot mutate an upgraded, morphed, or rolled-back Micro-App (`P1 #7`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FencedActionDispatchRequest {
    /// Underlying action dispatch payload (`action_id`, `inputs`, `search_query`, `active_tab`).
    #[serde(flatten)]
    pub request: ActionDispatchRequest,
    /// Expected target `app_id` fence.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        alias = "expected_app_id"
    )]
    pub app_id: Option<String>,
    /// Expected Micro-App bundle version (`>= 1`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_version: Option<u64>,
    /// Optional expected `data.enc` revision counter for optimistic concurrency control.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_data_revision: Option<u64>,
    /// Expected handle operation/topology generation (`>= 1`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub op_generation: Option<u64>,
    /// Optional client-assigned operation correlation identifier (strictly separated from authoritative `op_generation`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_op_id: Option<u64>,
    /// Optional interactive widget kind propagated from [`crate::micro_app::build_widget_action_payload`] (`P1/P2 #8`).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        alias = "widget_type"
    )]
    pub widget_kind: Option<String>,
}

/// Deterministic live state computed from `(MicroAppBundle, MicroAppDataStore, search_query, active_tab)`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RenderedAppState {
    /// Owning Micro-App identifier.
    pub app_id: String,
    /// Active bundle version.
    pub version: u64,
    /// Optional validated hex accent color (`#RRGGBB`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent_hex: Option<String>,
    /// Optional declarative app layout template preset propagated from [`MicroAppBundle`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout_template: Option<AppLayoutTemplate>,
    /// Currently selected tab identifier (when the bundle contains a [`UiNode::TabGroup`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_tab_id: Option<String>,
    /// Formatted live metric display strings keyed by `Metric::value_key` / `ComputeSummary::target_metric`.
    pub metrics: BTreeMap<String, String>,
    /// Normalized `[0.0, 1.0]` progress ratios keyed by [`UiNode::ProgressBar`] node `id`.
    pub progress: BTreeMap<String, f64>,
    /// Live collection records (filtered by `search_query` when non-empty).
    pub collections: BTreeMap<String, Vec<Value>>,
    /// Reactive key-value state entries from `MicroAppDataStore::kv`.
    pub state_values: BTreeMap<String, Value>,
    /// Total (unfiltered) record counts per collection.
    pub record_counts: BTreeMap<String, usize>,
}

/// Structured outcome returned by [`execute_action`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActionDispatchResult {
    /// Owning Micro-App identifier.
    pub app_id: String,
    /// Executed [`SwlAction`] identifier.
    pub action_id: String,
    /// Persisted `data.enc` revision counter after execution.
    pub data_revision: u64,
    /// Freshly resolved [`RenderedAppState`].
    pub rendered_state: RenderedAppState,
    /// Optional interpolated on-device TTS reply (`SpeakText` or confirmation).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spoken_reply: Option<String>,
    /// Optional sandboxed local export file path (`ExportLocalFile`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub export_path: Option<String>,
}

/// Returns the current Unix timestamp in milliseconds (saturating at `0`).
pub fn current_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// Execute a declared [`SwlAction`] against the encrypted vault, enforce SWL
/// guardrails before mutation, persist `data.enc` atomically via monotonic revision CAS,
/// and return fresh [`RenderedAppState`].
pub fn execute_action(
    vault: &EncryptedVault,
    bundle: &MicroAppBundle,
    req: &ActionDispatchRequest,
) -> Result<ActionDispatchResult, RuntimeError> {
    execute_action_with_peripherals(
        vault,
        bundle,
        req,
        None,
        current_unix_ms(),
        true,
        PrivacyMode::SovereignDeviceOnly,
    )
}

/// Execute a declared [`SwlAction`] against the encrypted vault with live
/// [`PeripheralPolicyEngine`] enforcement for [`SwlAction::InvokePeripheral`].
pub fn execute_action_with_peripherals(
    vault: &EncryptedVault,
    bundle: &MicroAppBundle,
    req: &ActionDispatchRequest,
    peripherals: Option<&mut PeripheralPolicyEngine>,
    now_ms: u64,
    is_foreground: bool,
    privacy_mode: PrivacyMode,
) -> Result<ActionDispatchResult, RuntimeError> {
    let fenced = FencedActionDispatchRequest {
        request: req.clone(),
        app_id: None,
        expected_version: None,
        expected_data_revision: None,
        op_generation: None,
        client_op_id: None,
        widget_kind: None,
    };
    execute_fenced_action_with_peripherals(
        vault,
        bundle,
        &fenced,
        None,
        peripherals,
        now_ms,
        is_foreground,
        privacy_mode,
    )
}

/// Execute a fenced [`FencedActionDispatchRequest`] verifying `(op_generation, app_id, expected_version, expected_data_revision)`
/// before applying any mutation and committing `data.enc` via `EncryptedVault::save_data_cas` (`P1 #6` & `P1 #7`).
pub fn execute_fenced_action(
    vault: &EncryptedVault,
    bundle: &MicroAppBundle,
    fenced: &FencedActionDispatchRequest,
    current_op_generation: Option<u64>,
) -> Result<ActionDispatchResult, RuntimeError> {
    execute_fenced_action_with_peripherals(
        vault,
        bundle,
        fenced,
        current_op_generation,
        None,
        current_unix_ms(),
        true,
        PrivacyMode::SovereignDeviceOnly,
    )
}

/// Execute a fenced [`FencedActionDispatchRequest`] with live [`PeripheralPolicyEngine`]
/// enforcement, HAL Elder Scam Shield firewall validation, and CAS persistence.
#[allow(clippy::too_many_arguments)]
pub fn execute_fenced_action_with_peripherals(
    vault: &EncryptedVault,
    bundle: &MicroAppBundle,
    fenced: &FencedActionDispatchRequest,
    current_op_generation: Option<u64>,
    peripherals: Option<&mut PeripheralPolicyEngine>,
    now_ms: u64,
    is_foreground: bool,
    privacy_mode: PrivacyMode,
) -> Result<ActionDispatchResult, RuntimeError> {
    validate_app_id(&bundle.id)?;
    if let Some(ref exp_app) = fenced.app_id {
        let trimmed = exp_app.trim();
        if trimmed != bundle.id {
            return Err(RuntimeError::StaleActionFence {
                reason: format!(
                    "app_id fence mismatch: action targets '{trimmed}', active bundle is '{}'",
                    bundle.id
                ),
            });
        }
    }
    if let Some(exp_ver) = fenced.expected_version {
        if exp_ver == 0 || exp_ver != bundle.version {
            return Err(RuntimeError::StaleActionFence {
                reason: format!(
                    "expected_version fence mismatch for '{}': expected v{exp_ver}, active bundle is v{}",
                    bundle.id, bundle.version
                ),
            });
        }
    }
    if let Some(req_gen) = fenced.op_generation {
        if req_gen == 0 {
            return Err(RuntimeError::StaleActionFence {
                reason: "op_generation must be >= 1 when specified".to_string(),
            });
        }
        if let Some(cur_gen) = current_op_generation {
            if req_gen != cur_gen {
                return Err(RuntimeError::StaleActionFence {
                    reason: format!(
                        "op_generation fence mismatch for '{}': action carries generation {req_gen}, runtime is at generation {cur_gen}",
                        bundle.id
                    ),
                });
            }
        }
    }

    let req = &fenced.request;
    validate_action_id_bounds(&req.action_id)?;
    let serialized_len = serde_json::to_vec(fenced)
        .map(|b| b.len())
        .unwrap_or(usize::MAX);
    if serialized_len > crate::ffi::MAX_ACTION_PAYLOAD_JSON_BYTES {
        return Err(RuntimeError::InvalidInput {
            field: "payload".to_string(),
            reason: format!(
                "action dispatch payload byte length ({serialized_len}) exceeds MAX_ACTION_PAYLOAD_JSON_BYTES ({})",
                crate::ffi::MAX_ACTION_PAYLOAD_JSON_BYTES
            ),
        });
    }
    if req.inputs.len() > MAX_ACTION_FIELDS {
        return Err(RuntimeError::InvalidInput {
            field: "inputs".to_string(),
            reason: format!(
                "action inputs count ({}) exceeds MAX_ACTION_FIELDS ({MAX_ACTION_FIELDS})",
                req.inputs.len()
            ),
        });
    }
    if let Some(ref sq) = req.search_query {
        if sq.len() > MAX_ACTION_STRING_BYTES {
            return Err(RuntimeError::InvalidInput {
                field: "search_query".to_string(),
                reason: format!(
                    "search_query byte length ({}) exceeds MAX_ACTION_STRING_BYTES ({MAX_ACTION_STRING_BYTES})",
                    sq.len()
                ),
            });
        }
    }
    if let Some(ref tab) = req.active_tab {
        if tab.len() > MAX_ACTION_ID_BYTES {
            return Err(RuntimeError::InvalidInput {
                field: "active_tab".to_string(),
                reason: format!(
                    "active_tab byte length ({}) exceeds MAX_ACTION_ID_BYTES ({MAX_ACTION_ID_BYTES})",
                    tab.len()
                ),
            });
        }
    }
    for (k, v) in &req.inputs {
        if k.len() > MAX_ACTION_ID_BYTES {
            return Err(RuntimeError::InvalidInput {
                field: format!("inputs.{k}"),
                reason: format!(
                    "input key byte length ({}) exceeds MAX_ACTION_ID_BYTES ({MAX_ACTION_ID_BYTES})",
                    k.len()
                ),
            });
        }
        validate_action_json_depth_and_fields(&format!("inputs.{k}"), v)?;
    }
    if bundle.id == crate::medical_templates::MedicalTemplateId::ElderEobScamShield.as_str() {
        if let Err(crate::medical_templates::MedicalTemplateError::HalFirewallBlocked {
            target,
            reason,
        }) = crate::medical_templates::validate_elder_shield_action(
            Some(&req.action_id),
            &req.action_id,
        )
        .and_then(|_| {
            crate::medical_templates::validate_elder_shield_json_value(&Value::String(
                req.action_id.clone(),
            ))
        })
        .and_then(|_| crate::medical_templates::validate_elder_shield_inputs(&req.inputs))
        {
            return Err(RuntimeError::FirewallBlocked {
                reason_code: "hal_firewall_blocked".to_string(),
                message: format!("{target}: {reason}"),
                target,
                reason,
            });
        }
    }
    let action = bundle
        .swl_workflow
        .actions
        .iter()
        .find(|a| a.id() == req.action_id)
        .ok_or_else(|| RuntimeError::UnknownAction {
            app_id: bundle.id.clone(),
            action_id: req.action_id.clone(),
        })?;

    if bundle.id == crate::medical_templates::MedicalTemplateId::ElderEobScamShield.as_str() {
        if let Err(crate::medical_templates::MedicalTemplateError::HalFirewallBlocked {
            target,
            reason,
        }) = crate::medical_templates::validate_elder_shield_dispatch(action, &req.inputs)
        {
            return Err(RuntimeError::FirewallBlocked {
                reason_code: "hal_firewall_blocked".to_string(),
                message: format!("{target}: {reason}"),
                target,
                reason,
            });
        }
    }
    screen_runtime_action_request(req, privacy_mode)?;

    let mut store = vault.load_data(&bundle.id)?;
    let initial_revision = store.revision;
    if let Some(exp_rev) = fenced.expected_data_revision {
        if initial_revision != exp_rev {
            return Err(RuntimeError::StaleActionFence {
                reason: format!(
                    "expected_data_revision fence mismatch for '{}': expected rev {exp_rev}, actual rev {initial_revision}",
                    bundle.id
                ),
            });
        }
    }
    let mut mutated = false;
    let mut spoken_reply: Option<String> = None;
    let mut export_path: Option<String> = None;

    match action {
        SwlAction::AppendRecord {
            collection, fields, ..
        } => {
            let mut record_map = Map::new();
            for (k, v) in &req.inputs {
                record_map.insert(k.clone(), v.clone());
            }
            let now_unix = current_unix_secs();
            let seq = RECORD_SEQ.fetch_add(1, Ordering::Relaxed);
            record_map
                .entry("id".to_string())
                .or_insert_with(|| Value::String(format!("rec_{now_unix}_{seq}")));
            record_map
                .entry("timestamp_unix".to_string())
                .or_insert_with(|| Value::from(now_unix));
            if fields.iter().any(|f| f == "date") && !record_map.contains_key("date") {
                record_map.insert("date".to_string(), Value::String(format_utc_date(now_unix)));
            }
            if fields.iter().any(|f| f == "checked") && !record_map.contains_key("checked") {
                record_map.insert("checked".to_string(), Value::Bool(false));
            }
            if fields.iter().any(|f| f == "completed") && !record_map.contains_key("completed") {
                record_map.insert("completed".to_string(), Value::Bool(true));
            }

            if !store.records.contains_key(collection)
                && store.records.len() >= MAX_COLLECTIONS_PER_APP
            {
                return Err(RuntimeError::MicroApp(MicroAppError::GuardrailRejected {
                    rule_id: "max_collections_per_app".to_string(),
                    reason: format!(
                        "micro-app '{}' reached MAX_COLLECTIONS_PER_APP ({MAX_COLLECTIONS_PER_APP})",
                        bundle.id
                    ),
                }));
            }
            let existing_records = store
                .records
                .get(collection)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            evaluate_guardrails_with_records(
                &bundle.swl_workflow,
                collection,
                &record_map,
                existing_records,
                None,
            )?;
            if existing_records.len() >= DEFAULT_MAX_RECORDS_PER_COLLECTION
                && !bundle.swl_workflow.guardrails.iter().any(|r| {
                    matches!(
                        &r.check,
                        crate::micro_app::GuardrailCheck::MaxRecordsPerCollection {
                            collection: target,
                            ..
                        } if target == collection
                    )
                })
            {
                return Err(RuntimeError::MicroApp(MicroAppError::GuardrailRejected {
                    rule_id: "default_max_records_per_collection".to_string(),
                    reason: format!(
                        "collection '{collection}' reached default max limit of {DEFAULT_MAX_RECORDS_PER_COLLECTION} records"
                    ),
                }));
            }

            store
                .records
                .entry(collection.clone())
                .or_default()
                .push(Value::Object(record_map));
            recompute_workflow_summaries(bundle, &mut store);
            store.revision = store.revision.saturating_add(1);
            mutated = true;

            // If the workflow declares a confirmation SpeakText action, render its
            // interpolated TTS feedback against the updated live metrics.
            if let Some(template) = find_confirmation_speak_template(bundle) {
                let preview = render_app_state(
                    bundle,
                    &store,
                    req.search_query.as_deref(),
                    req.active_tab.as_deref(),
                );
                spoken_reply = Some(interpolate_template(
                    template,
                    &req.inputs,
                    &store.kv,
                    &preview.metrics,
                ));
            }
        }
        SwlAction::UpdateRecord {
            collection,
            key_field,
            fields,
            ..
        } => {
            let key_val = req
                .inputs
                .get(key_field)
                .ok_or_else(|| RuntimeError::InvalidInput {
                    field: key_field.clone(),
                    reason: "UpdateRecord requires key_field in inputs".to_string(),
                })?;
            let records = store.records.entry(collection.clone()).or_default();
            let idx = find_record_index(records, key_field, key_val).ok_or_else(|| {
                RuntimeError::RecordNotFound {
                    collection: collection.clone(),
                    key_field: key_field.clone(),
                    key_value: value_to_display_string(key_val),
                }
            })?;
            let mut candidate = records[idx].as_object().cloned().unwrap_or_default();
            let existing_snapshot = candidate.clone();
            for f in fields {
                if let Some(new_v) = req.inputs.get(f) {
                    candidate.insert(f.clone(), new_v.clone());
                }
            }
            if let Some((stab_field, diff_field, due_field)) = resolve_flashcard_deck_fields(
                &bundle.ui_tree,
                &req.action_id,
                collection,
                fenced.widget_kind.as_deref(),
                &req.inputs,
            ) {
                apply_authoritative_flashcard_fsrs_update(
                    &existing_snapshot,
                    &mut candidate,
                    &req.inputs,
                    &stab_field,
                    &diff_field,
                    &due_field,
                    now_ms,
                )?;
            }
            evaluate_guardrails_with_records(
                &bundle.swl_workflow,
                collection,
                &candidate,
                records,
                Some(idx),
            )?;
            records[idx] = Value::Object(candidate);
            recompute_workflow_summaries(bundle, &mut store);
            store.revision = store.revision.saturating_add(1);
            mutated = true;
        }
        SwlAction::DeleteRecord {
            collection,
            key_field,
            ..
        } => {
            let key_val = req
                .inputs
                .get(key_field)
                .ok_or_else(|| RuntimeError::InvalidInput {
                    field: key_field.clone(),
                    reason: "DeleteRecord requires key_field in inputs".to_string(),
                })?;
            let records = store.records.entry(collection.clone()).or_default();
            let idx = find_record_index(records, key_field, key_val).ok_or_else(|| {
                RuntimeError::RecordNotFound {
                    collection: collection.clone(),
                    key_field: key_field.clone(),
                    key_value: value_to_display_string(key_val),
                }
            })?;
            records.remove(idx);
            recompute_workflow_summaries(bundle, &mut store);
            store.revision = store.revision.saturating_add(1);
            mutated = true;
        }
        SwlAction::ToggleRecordField {
            collection,
            key_field,
            field,
            ..
        } => {
            let key_val = req
                .inputs
                .get(key_field)
                .or_else(|| req.inputs.get("id"))
                .ok_or_else(|| RuntimeError::InvalidInput {
                    field: key_field.clone(),
                    reason: "ToggleRecordField requires key_field in inputs".to_string(),
                })?;
            let records = store.records.entry(collection.clone()).or_default();
            let idx = find_record_index(records, key_field, key_val).ok_or_else(|| {
                RuntimeError::RecordNotFound {
                    collection: collection.clone(),
                    key_field: key_field.clone(),
                    key_value: value_to_display_string(key_val),
                }
            })?;
            let mut candidate = records[idx].as_object().cloned().unwrap_or_default();
            let prev_bool = candidate
                .get(field)
                .and_then(Value::as_bool)
                .unwrap_or(false);
            candidate.insert(field.clone(), Value::Bool(!prev_bool));
            evaluate_guardrails_with_records(
                &bundle.swl_workflow,
                collection,
                &candidate,
                records,
                Some(idx),
            )?;
            records[idx] = Value::Object(candidate);
            recompute_workflow_summaries(bundle, &mut store);
            store.revision = store.revision.saturating_add(1);
            mutated = true;
        }
        SwlAction::IncrementField {
            collection,
            key_field,
            field,
            delta,
            ..
        } => {
            let key_val = req
                .inputs
                .get(key_field)
                .or_else(|| req.inputs.get("id"))
                .ok_or_else(|| RuntimeError::InvalidInput {
                    field: key_field.clone(),
                    reason: "IncrementField requires key_field in inputs".to_string(),
                })?;
            let effective_delta = req
                .inputs
                .get("delta")
                .and_then(Value::as_f64)
                .filter(|d| d.is_finite())
                .unwrap_or(*delta);
            let records = store.records.entry(collection.clone()).or_default();
            let idx = find_record_index(records, key_field, key_val).ok_or_else(|| {
                RuntimeError::RecordNotFound {
                    collection: collection.clone(),
                    key_field: key_field.clone(),
                    key_value: value_to_display_string(key_val),
                }
            })?;
            let mut candidate = records[idx].as_object().cloned().unwrap_or_default();
            let prev_num = candidate.get(field).and_then(Value::as_f64).unwrap_or(0.0);
            let next_num = prev_num + effective_delta;
            if !next_num.is_finite() {
                return Err(RuntimeError::InvalidInput {
                    field: field.clone(),
                    reason: "increment resulted in non-finite value".to_string(),
                });
            }
            candidate.insert(field.clone(), Value::from(next_num));
            evaluate_guardrails_with_records(
                &bundle.swl_workflow,
                collection,
                &candidate,
                records,
                Some(idx),
            )?;
            records[idx] = Value::Object(candidate);
            recompute_workflow_summaries(bundle, &mut store);
            store.revision = store.revision.saturating_add(1);
            mutated = true;
        }
        SwlAction::SetStateValue {
            key, value_field, ..
        } => {
            let val = req
                .inputs
                .get(value_field)
                .or_else(|| req.inputs.get(key))
                .cloned()
                .ok_or_else(|| RuntimeError::InvalidInput {
                    field: value_field.clone(),
                    reason: "SetStateValue requires value_field in inputs".to_string(),
                })?;
            if !store.kv.contains_key(key) && store.kv.len() >= MAX_STATE_KV_ENTRIES {
                return Err(RuntimeError::MicroApp(MicroAppError::GuardrailRejected {
                    rule_id: "max_state_kv_entries".to_string(),
                    reason: format!(
                        "micro-app '{}' reached MAX_STATE_KV_ENTRIES ({MAX_STATE_KV_ENTRIES})",
                        bundle.id
                    ),
                }));
            }
            store.kv.insert(key.clone(), val);
            store.revision = store.revision.saturating_add(1);
            mutated = true;
        }
        SwlAction::ComputeSummary {
            source_collection,
            target_metric,
            operation,
            ..
        } => {
            let records = store
                .records
                .get(source_collection)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let numeric_field = req
                .inputs
                .get("field")
                .and_then(Value::as_str)
                .or_else(|| infer_numeric_field(bundle, source_collection, target_metric));
            let val = compute_local_summary(records, numeric_field, *operation);
            if !store.kv.contains_key(target_metric) && store.kv.len() >= MAX_STATE_KV_ENTRIES {
                return Err(RuntimeError::MicroApp(MicroAppError::GuardrailRejected {
                    rule_id: "max_state_kv_entries".to_string(),
                    reason: format!(
                        "micro-app '{}' reached MAX_STATE_KV_ENTRIES ({MAX_STATE_KV_ENTRIES})",
                        bundle.id
                    ),
                }));
            }
            store.kv.insert(target_metric.clone(), Value::from(val));
            store.revision = store.revision.saturating_add(1);
            mutated = true;
        }
        SwlAction::SpeakText { template, .. } => {
            let preview = render_app_state(
                bundle,
                &store,
                req.search_query.as_deref(),
                req.active_tab.as_deref(),
            );
            spoken_reply = Some(interpolate_template(
                template,
                &req.inputs,
                &store.kv,
                &preview.metrics,
            ));
        }
        SwlAction::ExportLocalFile {
            collection, format, ..
        } => {
            let records = store
                .records
                .get(collection)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let exported =
                export_collection_sandboxed(vault, &bundle.id, collection, *format, records)?;
            export_path = Some(exported.display().to_string());
        }
        SwlAction::InvokePeripheral {
            interface,
            command,
            payload_json,
            target_state_key,
            ..
        } => {
            let iface = PeripheralInterface::from_wire(interface).ok_or_else(|| {
                RuntimeError::InvalidInput {
                    field: "interface".to_string(),
                    reason: format!("unknown peripheral interface '{interface}'"),
                }
            })?;
            check_identifier_field_for_runtime("command", command)?;
            if let Some((_, tool_iface)) = resolve_peripheral_tool_alias(command) {
                if tool_iface != iface {
                    return Err(RuntimeError::InvalidInput {
                        field: "command".to_string(),
                        reason: format!(
                            "peripheral tool '{command}' targets '{tool_iface}', not '{iface}'"
                        ),
                    });
                }
            }
            check_safe_text_for_runtime("payload_json", payload_json, privacy_mode)?;
            if let Some(state_key) = target_state_key {
                check_identifier_field_for_runtime("target_state_key", state_key)?;
            }
            let payload_val: Value = if payload_json.trim().is_empty() {
                Value::Object(Map::new())
            } else {
                serde_json::from_str(payload_json).map_err(|err| RuntimeError::InvalidInput {
                    field: "payload_json".to_string(),
                    reason: format!("invalid peripheral JSON payload: {err}"),
                })?
            };

            let ble_service_opt = payload_val
                .get("service_uuid")
                .and_then(Value::as_str)
                .or_else(|| req.inputs.get("service_uuid").and_then(Value::as_str));
            let usb_vid_opt = payload_val
                .get("usb_vid")
                .and_then(Value::as_u64)
                .or_else(|| req.inputs.get("usb_vid").and_then(Value::as_u64))
                .and_then(|v| u16::try_from(v).ok());

            let Some(engine) = peripherals else {
                return Err(RuntimeError::PeripheralPolicy(
                    PeripheralPolicyError::NoActiveGrant { interface: iface },
                ));
            };

            if let Some(obj) = payload_val.as_object() {
                let mut cmd_obj = obj.clone();
                cmd_obj
                    .entry("cmd".to_string())
                    .or_insert_with(|| Value::String(command.clone()));
                if let Ok(typed_cmd) =
                    serde_json::from_value::<PeripheralCommand>(Value::Object(cmd_obj))
                {
                    if typed_cmd.target_interface() != iface {
                        return Err(RuntimeError::InvalidInput {
                            field: "command".to_string(),
                            reason: format!(
                                "peripheral command '{command}' targets '{}', not '{iface}'",
                                typed_cmd.target_interface()
                            ),
                        });
                    }
                    engine.authorize_command(
                        &bundle.id,
                        &typed_cmd,
                        now_ms,
                        is_foreground,
                        usb_vid_opt,
                    )?;
                } else {
                    engine.check_access(
                        &bundle.id,
                        iface,
                        now_ms,
                        is_foreground,
                        ble_service_opt,
                        usb_vid_opt,
                    )?;
                }
            } else {
                engine.check_access(
                    &bundle.id,
                    iface,
                    now_ms,
                    is_foreground,
                    ble_service_opt,
                    usb_vid_opt,
                )?;
            }

            if let Some(state_key) = target_state_key {
                if !store.kv.contains_key(state_key) && store.kv.len() >= MAX_STATE_KV_ENTRIES {
                    return Err(RuntimeError::MicroApp(MicroAppError::GuardrailRejected {
                        rule_id: "max_state_kv_entries".to_string(),
                        reason: format!(
                            "micro-app '{}' reached MAX_STATE_KV_ENTRIES ({MAX_STATE_KV_ENTRIES})",
                            bundle.id
                        ),
                    }));
                }
                store.kv.insert(
                    state_key.clone(),
                    serde_json::json!({
                        "ok": true,
                        "interface": iface.as_str(),
                        "command": command,
                        "payload": payload_val,
                        "authorized": true,
                        "airgap_verified": engine.is_airgap_verified(),
                        "cloud_egress_bytes": 0
                    }),
                );
                store.revision = store.revision.saturating_add(1);
                mutated = true;
            }
        }
    }

    if mutated {
        vault.save_data_cas(&bundle.id, Some(initial_revision), &store)?;
    }

    let rendered_state = render_app_state(
        bundle,
        &store,
        req.search_query.as_deref(),
        req.active_tab.as_deref(),
    );

    Ok(ActionDispatchResult {
        app_id: bundle.id.clone(),
        action_id: req.action_id.clone(),
        data_revision: store.revision,
        rendered_state,
        spoken_reply,
        export_path,
    })
}

/// Deterministically resolve live metrics, progress ratios, filtered collections,
/// active tab selection, and reactive key-value state for a [`MicroAppBundle`].
pub fn render_app_state(
    bundle: &MicroAppBundle,
    store: &MicroAppDataStore,
    search_query: Option<&str>,
    active_tab: Option<&str>,
) -> RenderedAppState {
    let mut working_kv = store.kv.clone();

    // Ensure declared ComputeSummary metrics are always fresh even before an explicit action.
    let mut numeric_metrics: BTreeMap<String, f64> = BTreeMap::new();
    for action in &bundle.swl_workflow.actions {
        if let SwlAction::ComputeSummary {
            source_collection,
            target_metric,
            operation,
            ..
        } = action
        {
            let records = store
                .records
                .get(source_collection)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let field = infer_numeric_field(bundle, source_collection, target_metric);
            let value = compute_local_summary(records, field, *operation);
            numeric_metrics.insert(target_metric.clone(), value);
            working_kv
                .entry(target_metric.clone())
                .or_insert_with(|| Value::from(value));
        }
    }

    // Collect record counts across all known collections (from store + UI tree + workflow).
    let mut record_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut search_bars: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut progress_bars: Vec<(String, String, f64)> = Vec::new();
    let mut metric_keys: Vec<String> = Vec::new();
    let mut chip_source_keys: Vec<String> = Vec::new();
    let mut first_tab_default: Option<String> = None;
    let mut valid_tabs: Vec<String> = Vec::new();

    collect_ui_bindings(
        &bundle.ui_tree,
        &mut record_counts,
        &mut search_bars,
        &mut progress_bars,
        &mut metric_keys,
        &mut chip_source_keys,
        &mut first_tab_default,
        &mut valid_tabs,
    );
    for key in chip_source_keys {
        working_kv
            .entry(key)
            .or_insert_with(|| Value::Array(Vec::new()));
    }
    for (col, recs) in &store.records {
        record_counts.insert(col.clone(), recs.len());
    }

    let total_records: usize = store.records.values().map(Vec::len).sum();
    numeric_metrics
        .entry("entry_count".to_string())
        .or_insert(total_records as f64);

    // Populate numeric values from store.kv when explicitly written.
    for (k, v) in &store.kv {
        if let Some(num) = v.as_f64() {
            numeric_metrics.insert(k.clone(), num);
        }
    }

    // Resolve formatted metric display strings.
    let mut metrics: BTreeMap<String, String> = BTreeMap::new();
    for (k, v) in &numeric_metrics {
        metrics.insert(k.clone(), format_metric_number(*v));
    }
    for (k, v) in &working_kv {
        metrics
            .entry(k.clone())
            .or_insert_with(|| value_to_display_string(v));
    }
    for key in metric_keys {
        metrics.entry(key).or_insert_with(|| "0".to_string());
    }

    // Resolve normalized [0.0, 1.0] progress ratios for all ProgressBar widgets.
    let mut progress: BTreeMap<String, f64> = BTreeMap::new();
    for (node_id, value_key, goal) in progress_bars {
        let current = numeric_metrics
            .get(&value_key)
            .copied()
            .or_else(|| working_kv.get(&value_key).and_then(Value::as_f64))
            .unwrap_or(0.0);
        let ratio = if goal.is_finite() && goal > 0.0 && current.is_finite() {
            (current / goal).clamp(0.0, 1.0)
        } else {
            0.0
        };
        progress.insert(node_id, ratio);
    }

    // Resolve filtered collections.
    let trimmed_query = search_query
        .map(str::trim)
        .filter(|q| !q.is_empty())
        .map(str::to_ascii_lowercase);
    let mut collections: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for col_name in record_counts.keys() {
        let rows = store.records.get(col_name).cloned().unwrap_or_default();
        let filtered = if let Some(q) = &trimmed_query {
            let filter_fields = search_bars.get(col_name);
            rows.into_iter()
                .filter(|row| row_matches_query(row, q, filter_fields.map(Vec::as_slice)))
                .collect()
        } else {
            rows
        };
        collections.insert(col_name.clone(), filtered);
    }

    // Resolve active tab ID cleanly.
    let resolved_tab = active_tab
        .filter(|t| valid_tabs.iter().any(|vt| vt == t))
        .map(str::to_string)
        .or(first_tab_default);

    RenderedAppState {
        app_id: bundle.id.clone(),
        version: bundle.version,
        accent_hex: bundle.accent_hex.clone(),
        layout_template: bundle.layout_template,
        active_tab_id: resolved_tab,
        metrics,
        progress,
        collections,
        state_values: working_kv,
        record_counts,
    }
}

fn recompute_workflow_summaries(bundle: &MicroAppBundle, store: &mut MicroAppDataStore) {
    for action in &bundle.swl_workflow.actions {
        if let SwlAction::ComputeSummary {
            source_collection,
            target_metric,
            operation,
            ..
        } = action
        {
            let records = store
                .records
                .get(source_collection)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let field = infer_numeric_field(bundle, source_collection, target_metric);
            let value = compute_local_summary(records, field, *operation);
            store.kv.insert(target_metric.clone(), Value::from(value));
        }
    }
}

fn infer_numeric_field<'a>(
    bundle: &'a MicroAppBundle,
    source_collection: &str,
    target_metric: &str,
) -> Option<&'a str> {
    // 1. Check charts targeting this collection for an explicit y_field.
    if let Some(y_field) = find_chart_y_field(&bundle.ui_tree, source_collection) {
        return Some(y_field);
    }
    // 2. Match a suffix of `target_metric` (e.g., `avg_severity` -> `severity`) against AppendRecord fields.
    for action in &bundle.swl_workflow.actions {
        if let SwlAction::AppendRecord {
            collection, fields, ..
        } = action
        {
            if collection == source_collection {
                for f in fields {
                    if target_metric.contains(f.as_str()) {
                        return Some(f.as_str());
                    }
                }
            }
        }
    }
    None
}

fn find_chart_y_field<'a>(node: &'a UiNode, target_collection: &str) -> Option<&'a str> {
    match node {
        UiNode::LineChart {
            series_key,
            y_field,
            ..
        } if series_key == target_collection => Some(y_field.as_str()),
        UiNode::BarChart {
            collection,
            y_field,
            ..
        } if collection == target_collection => Some(y_field.as_str()),
        UiNode::VStack { children, .. }
        | UiNode::HStack { children, .. }
        | UiNode::Grid { children, .. }
        | UiNode::Card { children, .. }
        | UiNode::Form { children, .. } => children
            .iter()
            .find_map(|c| find_chart_y_field(c, target_collection)),
        UiNode::TabGroup { tabs, .. } => tabs
            .iter()
            .find_map(|t| find_chart_y_field(&t.content, target_collection)),
        UiNode::List { item_template, .. } => find_chart_y_field(item_template, target_collection),
        _ => None,
    }
}

fn find_confirmation_speak_template(bundle: &MicroAppBundle) -> Option<&str> {
    bundle.swl_workflow.actions.iter().find_map(|a| match a {
        SwlAction::SpeakText { template, .. } => Some(template.as_str()),
        _ => None,
    })
}

#[allow(clippy::too_many_arguments)]
fn collect_ui_bindings(
    node: &UiNode,
    record_counts: &mut BTreeMap<String, usize>,
    search_bars: &mut BTreeMap<String, Vec<String>>,
    progress_bars: &mut Vec<(String, String, f64)>,
    metric_keys: &mut Vec<String>,
    chip_source_keys: &mut Vec<String>,
    first_tab_default: &mut Option<String>,
    valid_tabs: &mut Vec<String>,
) {
    match node {
        UiNode::VStack { children, .. }
        | UiNode::HStack { children, .. }
        | UiNode::Grid { children, .. }
        | UiNode::Card { children, .. }
        | UiNode::Form { children, .. } => {
            for child in children {
                collect_ui_bindings(
                    child,
                    record_counts,
                    search_bars,
                    progress_bars,
                    metric_keys,
                    chip_source_keys,
                    first_tab_default,
                    valid_tabs,
                );
            }
        }
        UiNode::TabGroup {
            tabs,
            active_tab_id,
            ..
        } => {
            if first_tab_default.is_none() {
                *first_tab_default = active_tab_id
                    .clone()
                    .or_else(|| tabs.first().map(|t| t.id.clone()));
            }
            for tab in tabs {
                valid_tabs.push(tab.id.clone());
                collect_ui_bindings(
                    &tab.content,
                    record_counts,
                    search_bars,
                    progress_bars,
                    metric_keys,
                    chip_source_keys,
                    first_tab_default,
                    valid_tabs,
                );
            }
        }
        UiNode::Metric { value_key, .. } => {
            metric_keys.push(value_key.clone());
        }
        UiNode::ProgressBar {
            id,
            value_key,
            goal,
            ..
        } => {
            progress_bars.push((id.clone(), value_key.clone(), *goal));
            metric_keys.push(value_key.clone());
        }
        UiNode::LineChart { series_key, .. } => {
            record_counts.entry(series_key.clone()).or_insert(0);
        }
        UiNode::BarChart { collection, .. } => {
            record_counts.entry(collection.clone()).or_insert(0);
        }
        UiNode::List {
            collection_key,
            item_template,
            ..
        } => {
            record_counts.entry(collection_key.clone()).or_insert(0);
            collect_ui_bindings(
                item_template,
                record_counts,
                search_bars,
                progress_bars,
                metric_keys,
                chip_source_keys,
                first_tab_default,
                valid_tabs,
            );
        }
        UiNode::Table { collection_key, .. } => {
            record_counts.entry(collection_key.clone()).or_insert(0);
        }
        UiNode::Checklist { collection, .. } => {
            record_counts.entry(collection.clone()).or_insert(0);
        }
        UiNode::SearchBar {
            target_collection,
            filter_fields,
            ..
        } => {
            record_counts.entry(target_collection.clone()).or_insert(0);
            search_bars.insert(target_collection.clone(), filter_fields.clone());
        }
        UiNode::SuggestionChips { source_key, .. } => {
            chip_source_keys.push(source_key.clone());
        }
        UiNode::KanbanBoard { collection, .. } | UiNode::FlashcardDeck { collection, .. } => {
            record_counts.entry(collection.clone()).or_insert(0);
        }
        _ => {}
    }
}

fn find_record_index(records: &[Value], key_field: &str, expected: &Value) -> Option<usize> {
    let expected_str = value_to_display_string(expected);
    records.iter().position(|rec| {
        rec.as_object()
            .and_then(|obj| obj.get(key_field))
            .is_some_and(|v| v == expected || value_to_display_string(v) == expected_str)
    })
}

fn row_matches_query(row: &Value, lower_query: &str, filter_fields: Option<&[String]>) -> bool {
    let Some(obj) = row.as_object() else {
        return value_to_display_string(row)
            .to_ascii_lowercase()
            .contains(lower_query);
    };
    if let Some(fields) = filter_fields {
        fields.iter().any(|f| {
            obj.get(f).is_some_and(|v| {
                value_to_display_string(v)
                    .to_ascii_lowercase()
                    .contains(lower_query)
            })
        })
    } else {
        obj.values().any(|v| {
            value_to_display_string(v)
                .to_ascii_lowercase()
                .contains(lower_query)
        })
    }
}

/// Safely interpolate `{{key}}` placeholders from inputs, KV state, and live metrics.
pub fn interpolate_template(
    template: &str,
    inputs: &BTreeMap<String, Value>,
    kv: &BTreeMap<String, Value>,
    metrics: &BTreeMap<String, String>,
) -> String {
    let mut out = String::with_capacity(template.len() + 32);
    let mut cursor = 0usize;
    while let Some(rel_start) = template[cursor..].find("{{") {
        let start = cursor + rel_start;
        out.push_str(&template[cursor..start]);
        let after_open = start + 2;
        if let Some(rel_end) = template[after_open..].find("}}") {
            let key = template[after_open..after_open + rel_end].trim();
            if let Some(m) = metrics.get(key) {
                out.push_str(m);
            } else if let Some(v) = inputs.get(key) {
                out.push_str(&value_to_display_string(v));
            } else if let Some(v) = kv.get(key) {
                out.push_str(&value_to_display_string(v));
            }
            cursor = after_open + rel_end + 2;
        } else {
            out.push_str(&template[start..]);
            return out;
        }
    }
    out.push_str(&template[cursor..]);
    out
}

fn export_collection_sandboxed(
    vault: &EncryptedVault,
    app_id: &str,
    collection: &str,
    format: ExportFormat,
    records: &[Value],
) -> Result<PathBuf, RuntimeError> {
    validate_app_id(app_id)?;
    let valid_col = !collection.is_empty()
        && collection.len() <= 64
        && collection
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if !valid_col {
        return Err(RuntimeError::MicroApp(MicroAppError::SecurityViolation {
            field: "collection".to_string(),
            reason: format!("unsafe export collection name '{collection}'"),
        }));
    }

    let (ext, payload) = match format {
        ExportFormat::Json => {
            let text = serde_json::to_string_pretty(records).unwrap_or_else(|_| "[]".to_string());
            ("json", text)
        }
        ExportFormat::Csv => ("csv", render_records_csv(records)),
        ExportFormat::Markdown => ("md", render_records_markdown(collection, records)),
    };

    let rel_export = Path::new(app_id).join(format!("{collection}.{ext}"));
    vault
        .write_export_file_atomic_locked(&rel_export, payload.as_bytes())
        .map_err(|e| RuntimeError::ExportIo {
            path: vault
                .root_dir()
                .join("exports")
                .join(&rel_export)
                .display()
                .to_string(),
            reason: e.to_string(),
        })
}

fn render_records_csv(records: &[Value]) -> String {
    let mut headers: Vec<String> = Vec::new();
    for rec in records {
        if let Some(obj) = rec.as_object() {
            for k in obj.keys() {
                if !headers.contains(k) {
                    headers.push(k.clone());
                }
            }
        }
    }
    if headers.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    out.push_str(
        &headers
            .iter()
            .map(|h| escape_csv_cell(h))
            .collect::<Vec<_>>()
            .join(","),
    );
    out.push('\n');
    for rec in records {
        let obj = rec.as_object();
        let row: Vec<String> = headers
            .iter()
            .map(|h| {
                let raw = obj
                    .and_then(|m| m.get(h))
                    .map(value_to_display_string)
                    .unwrap_or_default();
                escape_csv_cell(&raw)
            })
            .collect();
        out.push_str(&row.join(","));
        out.push('\n');
    }
    out
}

fn is_plain_negative_number(raw: &str) -> bool {
    let Some(rest) = raw.strip_prefix('-') else {
        return false;
    };
    !rest.is_empty()
        && rest == rest.trim()
        && !rest.starts_with(['+', '-'])
        && rest.parse::<f64>().is_ok_and(|n| n.is_finite())
}

fn escape_csv_cell(raw: &str) -> String {
    // Neutralize spreadsheet formula prefixes (=, +, -, @, \t, \r) on export
    // while keeping plain finite negative numbers (e.g. -12.5) unprefixed.
    let needs_prefix = raw.starts_with(['=', '+', '@', '\t', '\r'])
        || (raw.starts_with('-') && !is_plain_negative_number(raw));
    let safe = if needs_prefix {
        format!("'{raw}")
    } else {
        raw.to_string()
    };
    if safe.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", safe.replace('"', "\"\""))
    } else {
        safe
    }
}

fn render_records_markdown(collection: &str, records: &[Value]) -> String {
    let mut out = format!("# Export: {collection}\n\n");
    if records.is_empty() {
        out.push_str("_No records yet._\n");
        return out;
    }
    for (idx, rec) in records.iter().enumerate() {
        out.push_str(&format!(
            "{}. {}\n",
            idx + 1,
            serde_json::to_string(rec).unwrap_or_default()
        ));
    }
    out
}

fn format_metric_number(v: f64) -> String {
    if !v.is_finite() {
        return "0".to_string();
    }
    if (v - v.round()).abs() < 1e-6 {
        format!("{}", v.round() as i64)
    } else {
        format!("{v:.2}")
    }
}

fn value_to_display_string(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn format_utc_date(unix_secs: u64) -> String {
    // Civil date from Unix epoch days (Howard Hinnant algorithm, pure integer math).
    let z = (unix_secs / 86_400) as i64 + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    format!("{year:04}-{m:02}-{d:02}")
}

fn screen_runtime_string(
    field_path: &str,
    s: &str,
    privacy_mode: PrivacyMode,
) -> Result<(), RuntimeError> {
    let _ = privacy_mode;
    if s.contains('\0') {
        return Err(RuntimeError::MicroApp(MicroAppError::SecurityViolation {
            field: field_path.to_string(),
            reason: "blocked NUL byte in action payload".to_string(),
        }));
    }
    let lower = s.to_ascii_lowercase();
    if lower.contains("169.254.169.254")
        || lower.contains("100.100.100.200")
        || lower.contains("fd00:ec2::254")
        || lower.contains("metadata.google.internal")
        || crate::privacy::check_ssrf_metadata_url(s).is_some()
    {
        return Err(RuntimeError::MicroApp(MicroAppError::SecurityViolation {
            field: field_path.to_string(),
            reason: "blocked cloud metadata SSRF host in action payload".to_string(),
        }));
    }
    if lower.contains("<script")
        || lower.contains("javascript:")
        || lower.contains("vbscript:")
        || lower.contains("data:text/html")
    {
        return Err(RuntimeError::MicroApp(MicroAppError::SecurityViolation {
            field: field_path.to_string(),
            reason: "blocked script/URI injection in action payload".to_string(),
        }));
    }
    if lower.contains("-----begin private key-----")
        || lower.contains("-----begin rsa private key-----")
        || lower.contains("-----begin ec private key-----")
        || lower.contains("-----begin openssh private key-----")
        || crate::privacy::contains_disallowed_secret_or_config_export(s)
    {
        return Err(RuntimeError::MicroApp(MicroAppError::SecurityViolation {
            field: field_path.to_string(),
            reason: "blocked raw secret, seed, or private key material in action payload"
                .to_string(),
        }));
    }
    Ok(())
}

fn screen_runtime_json_value(
    field_path: &str,
    val: &Value,
    privacy_mode: PrivacyMode,
) -> Result<(), RuntimeError> {
    match val {
        Value::String(s) => screen_runtime_string(field_path, s, privacy_mode),
        Value::Array(items) => {
            for (idx, item) in items.iter().enumerate() {
                screen_runtime_json_value(&format!("{field_path}[{idx}]"), item, privacy_mode)?;
            }
            Ok(())
        }
        Value::Object(map) => {
            for (k, v) in map {
                let child = format!("{field_path}.{k}");
                screen_runtime_string(&child, k, privacy_mode)?;
                screen_runtime_json_value(&child, v, privacy_mode)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn screen_runtime_action_request(
    req: &ActionDispatchRequest,
    privacy_mode: PrivacyMode,
) -> Result<(), RuntimeError> {
    screen_runtime_string("action_id", &req.action_id, privacy_mode)?;
    if let Some(ref sq) = req.search_query {
        screen_runtime_string("search_query", sq, privacy_mode)?;
    }
    if let Some(ref tab) = req.active_tab {
        screen_runtime_string("active_tab", tab, privacy_mode)?;
    }
    for (k, v) in &req.inputs {
        let path = format!("inputs.{k}");
        screen_runtime_string(&path, k, privacy_mode)?;
        screen_runtime_json_value(&path, v, privacy_mode)?;
    }
    Ok(())
}

fn find_flashcard_deck_in_ui_tree(
    node: &UiNode,
    action_id: &str,
    collection: &str,
    match_by_collection_only: bool,
) -> Option<(String, String, String)> {
    match node {
        UiNode::FlashcardDeck {
            collection: deck_col,
            stability_field,
            difficulty_field,
            due_field,
            review_action_id,
            ..
        } => {
            let exact_action =
                review_action_id.as_deref() == Some(action_id) && deck_col == collection;
            let collection_match = match_by_collection_only && deck_col == collection;
            if exact_action || collection_match {
                return Some((
                    stability_field.clone(),
                    difficulty_field.clone(),
                    due_field.clone(),
                ));
            }
            None
        }
        UiNode::VStack { children, .. }
        | UiNode::HStack { children, .. }
        | UiNode::Grid { children, .. }
        | UiNode::Card { children, .. }
        | UiNode::Form { children, .. } => {
            for child in children {
                if let Some(found) = find_flashcard_deck_in_ui_tree(
                    child,
                    action_id,
                    collection,
                    match_by_collection_only,
                ) {
                    return Some(found);
                }
            }
            None
        }
        UiNode::TabGroup { tabs, .. } => {
            for tab in tabs {
                if let Some(found) = find_flashcard_deck_in_ui_tree(
                    &tab.content,
                    action_id,
                    collection,
                    match_by_collection_only,
                ) {
                    return Some(found);
                }
            }
            None
        }
        UiNode::List { item_template, .. } => find_flashcard_deck_in_ui_tree(
            item_template,
            action_id,
            collection,
            match_by_collection_only,
        ),
        _ => None,
    }
}

fn resolve_flashcard_deck_fields(
    ui_tree: &UiNode,
    action_id: &str,
    collection: &str,
    fenced_widget_kind: Option<&str>,
    inputs: &BTreeMap<String, Value>,
) -> Option<(String, String, String)> {
    if let Some(exact) = find_flashcard_deck_in_ui_tree(ui_tree, action_id, collection, false) {
        return Some(exact);
    }
    let wk_raw = fenced_widget_kind.or_else(|| {
        inputs
            .get("widget_kind")
            .or_else(|| inputs.get("widget_type"))
            .and_then(Value::as_str)
    });
    let explicit_flashcard = wk_raw.is_some_and(|s| {
        matches!(
            s.trim().to_ascii_lowercase().as_str(),
            "flashcarddeck" | "flashcard_deck" | "flashcard"
        )
    });
    let has_grade = ["rating", "fsrs_grade", "grade"]
        .iter()
        .any(|k| inputs.get(*k).is_some_and(|v| !v.is_null()));
    if explicit_flashcard || has_grade {
        if let Some(by_col) = find_flashcard_deck_in_ui_tree(ui_tree, action_id, collection, true) {
            return Some(by_col);
        }
    }
    if explicit_flashcard && has_grade {
        return Some((
            "stability_days".to_string(),
            "difficulty".to_string(),
            "due_day".to_string(),
        ));
    }
    None
}

fn apply_authoritative_flashcard_fsrs_update(
    existing_rec: &Map<String, Value>,
    candidate: &mut Map<String, Value>,
    inputs: &BTreeMap<String, Value>,
    stab_field: &str,
    diff_field: &str,
    due_field: &str,
    now_ms: u64,
) -> Result<(), RuntimeError> {
    let rating_val = ["rating", "fsrs_grade", "grade"]
        .iter()
        .find_map(|k| inputs.get(*k).filter(|v| !v.is_null()));
    let Some(rv) = rating_val else {
        return Ok(());
    };
    let raw_rating_u64 = rv.as_u64().ok_or_else(|| RuntimeError::InvalidInput {
        field: "rating".to_string(),
        reason: "FlashcardDeck review rating must be an integer in 1..=4".to_string(),
    })?;
    let raw_rating = u8::try_from(raw_rating_u64).map_err(|_| RuntimeError::InvalidInput {
        field: "rating".to_string(),
        reason: format!("FlashcardDeck review rating out of range ({raw_rating_u64})"),
    })?;

    let parse_u64_opt = |v: Option<&Value>| -> Option<u64> {
        let v = v.filter(|x| !x.is_null())?;
        v.as_u64()
            .or_else(|| v.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
    };
    let parse_u32_opt =
        |v: Option<&Value>| -> Option<u32> { parse_u64_opt(v).and_then(|n| u32::try_from(n).ok()) };
    let parse_f64_opt = |v: Option<&Value>| -> Option<f64> {
        v.filter(|x| !x.is_null())?
            .as_f64()
            .filter(|f| f.is_finite())
    };

    let stored_stab = parse_f64_opt(
        existing_rec
            .get(stab_field)
            .or_else(|| existing_rec.get("stability_days"))
            .or_else(|| existing_rec.get("stability")),
    );
    let stored_diff = parse_f64_opt(
        existing_rec
            .get(diff_field)
            .or_else(|| existing_rec.get("difficulty")),
    );
    let stored_reps = parse_u32_opt(existing_rec.get("reps"));
    let stored_lapses = parse_u32_opt(existing_rec.get("lapses"));
    let stored_last_review_day = parse_u64_opt(existing_rec.get("last_review_day"));

    let has_valid_stored_state = stored_stab.is_some_and(|s| s > 0.0)
        && stored_diff.is_some_and(|d| (1.0..=10.0).contains(&d))
        && stored_reps != Some(0);

    let (prev_stab, prev_diff, prev_reps, prev_lapses) = if has_valid_stored_state {
        (
            stored_stab,
            stored_diff,
            Some(stored_reps.unwrap_or(1)),
            Some(stored_lapses.unwrap_or(0)),
        )
    } else if stored_reps == Some(0) || stored_stab == Some(0.0) {
        // Explicit unreviewed card in stored record (`reps == 0` / `stability == 0.0`) -> authoritative first review!
        (None, None, None, None)
    } else {
        // Stored record had no FSRS state yet (brand-new unreviewed card); treat as authoritative first review.
        (None, None, None, None)
    };

    let current_day = if let Some(cv) = inputs.get("current_day").filter(|v| !v.is_null()) {
        parse_u64_opt(Some(cv)).ok_or_else(|| RuntimeError::InvalidInput {
            field: "current_day".to_string(),
            reason: "current_day must be an unsigned integer".to_string(),
        })?
    } else {
        (now_ms / 1_000) / 86_400
    };

    let explicit_elapsed = parse_f64_opt(inputs.get("elapsed_days"));
    let elapsed_days = if prev_stab.is_none() {
        0.0
    } else if let Some(prev_day) = stored_last_review_day {
        if current_day > prev_day {
            (current_day - prev_day) as f64
        } else {
            explicit_elapsed.unwrap_or(0.0).max(0.0)
        }
    } else {
        explicit_elapsed.unwrap_or(0.0).max(0.0)
    };

    let outcome = fsrs5_review_checked(
        raw_rating,
        elapsed_days,
        prev_stab,
        prev_diff,
        prev_reps,
        prev_lapses,
        0.9,
    )?;
    let due_day = current_day.saturating_add(u64::from(outcome.scheduled_days));
    let stab_num =
        serde_json::Number::from_f64(outcome.next_state.stability_days).ok_or_else(|| {
            RuntimeError::InvalidInput {
                field: stab_field.to_string(),
                reason: "non-finite FSRS stability".to_string(),
            }
        })?;
    let diff_num =
        serde_json::Number::from_f64(outcome.next_state.difficulty).ok_or_else(|| {
            RuntimeError::InvalidInput {
                field: diff_field.to_string(),
                reason: "non-finite FSRS difficulty".to_string(),
            }
        })?;

    candidate.insert(stab_field.to_string(), Value::Number(stab_num.clone()));
    candidate.insert("stability_days".to_string(), Value::Number(stab_num));
    candidate.insert(diff_field.to_string(), Value::Number(diff_num.clone()));
    candidate.insert("difficulty".to_string(), Value::Number(diff_num));
    candidate.insert(due_field.to_string(), Value::from(due_day));
    candidate.insert("due_day".to_string(), Value::from(due_day));
    candidate.insert("reps".to_string(), Value::from(outcome.next_state.reps));
    candidate.insert("lapses".to_string(), Value::from(outcome.next_state.lapses));
    candidate.insert("last_review_day".to_string(), Value::from(current_day));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn escape_csv_cell_neutralizes_formula_prefixes_and_preserves_negative_numbers() {
        // Formula prefixes (=, +, @, \t, \r, and formulaic -) MUST be prefixed with '.
        assert_eq!(escape_csv_cell("=SUM(A1:A2)"), "'=SUM(A1:A2)");
        assert_eq!(escape_csv_cell("+1+1"), "'+1+1");
        assert_eq!(escape_csv_cell("@SUM(1,2)"), "\"'@SUM(1,2)\"");
        assert_eq!(
            escape_csv_cell("\t=CMD|'/C calc'!A0"),
            "'\t=CMD|'/C calc'!A0"
        );
        assert_eq!(escape_csv_cell("\r=1+1"), "\"'\r=1+1\"");
        assert_eq!(
            escape_csv_cell("-1+cmd|'/C calc'!A0"),
            "'-1+cmd|'/C calc'!A0"
        );
        assert_eq!(escape_csv_cell("--2+3"), "'--2+3");
        assert_eq!(
            escape_csv_cell("-HYPERLINK(\"http://evil\",\"click\")"),
            "\"'-HYPERLINK(\"\"http://evil\"\",\"\"click\"\")\""
        );
        assert_eq!(escape_csv_cell("-"), "'-");
        assert_eq!(escape_csv_cell("-+5"), "'-+5");
        assert_eq!(escape_csv_cell("-NaN"), "'-NaN");
        assert_eq!(escape_csv_cell("-inf"), "'-inf");
        assert_eq!(escape_csv_cell("- 5"), "'- 5");

        // Plain finite negative numbers MUST stay unprefixed.
        assert_eq!(escape_csv_cell("-12.5"), "-12.5");
        assert_eq!(escape_csv_cell("-42"), "-42");
        assert_eq!(escape_csv_cell("-0.25"), "-0.25");

        // Regular strings & RFC-4180 quoting remain intact.
        assert_eq!(escape_csv_cell("Morning Walk"), "Morning Walk");
        assert_eq!(escape_csv_cell("a,b"), "\"a,b\"");
    }

    #[test]
    fn render_records_csv_escapes_headers_and_cells() {
        let records = vec![json!({
            "=bad_col": "-1+cmd|x",
            "temp_c": -12.5,
            "note": "\t=1+1"
        })];
        let csv = render_records_csv(&records);
        let mut lines = csv.lines();
        assert_eq!(lines.next(), Some("'=bad_col,note,temp_c"));
        assert_eq!(lines.next(), Some("'-1+cmd|x,'\t=1+1,-12.5"));
    }

    #[test]
    fn invoke_peripheral_invalid_target_state_key_does_not_consume_single_shot_grant() {
        use crate::micro_app::{GuardrailCheck, GuardrailRule, SwlMobileWorkflow, SwlTrigger};
        use crate::peripherals::{GrantScope, PeripheralGrant};
        use std::sync::atomic::{AtomicU64, Ordering};

        static SEQ: AtomicU64 = AtomicU64::new(1);
        let dir = std::env::temp_dir().join(format!(
            "selfware_runtime_ss_test_{}_{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let vault = EncryptedVault::open(&dir, [0x5Au8; 32]).unwrap();
        let make_bundle = |action_id: &str, state_key: Option<&str>| MicroAppBundle {
            id: "single_shot_app".to_string(),
            title: "SingleShot Test".to_string(),
            version: 1,
            description: "SingleShot pre-validation check".to_string(),
            accent_hex: None,
            layout_template: None,
            ui_tree: UiNode::Button {
                id: "b1".to_string(),
                label: "Scan".to_string(),
                action_id: action_id.to_string(),
                style: None,
            },
            ambient_curve: None,
            swl_workflow: SwlMobileWorkflow {
                name: "ss_wf".to_string(),
                triggers: vec![SwlTrigger::ButtonTap {
                    button_id: "b1".to_string(),
                    action_id: action_id.to_string(),
                }],
                actions: vec![SwlAction::InvokePeripheral {
                    id: action_id.to_string(),
                    interface: "ble_gatt".to_string(),
                    command: "ble_gatt_scan_decode".to_string(),
                    payload_json: json!({"service_uuid": "180D"}).to_string(),
                    target_state_key: state_key.map(str::to_string),
                }],
                guardrails: vec![
                    GuardrailRule {
                        id: "g1".to_string(),
                        description: "Zero egress".to_string(),
                        check: GuardrailCheck::ForbidNetworkEgress,
                    },
                    GuardrailRule {
                        id: "g2".to_string(),
                        description: "Local storage".to_string(),
                        check: GuardrailCheck::RequireLocalStorageOnly,
                    },
                ],
            },
            created_by_model: "test".to_string(),
            kv_precision: "q4_0".to_string(),
        };

        let valid_bundle = make_bundle("scan_ok", Some("last_scan"));
        vault
            .save_bundle(&valid_bundle, PrivacyMode::SovereignDeviceOnly)
            .unwrap();

        let mut engine = PeripheralPolicyEngine::new();
        engine
            .authorize(PeripheralGrant {
                app_id: "single_shot_app".to_string(),
                interface: PeripheralInterface::BleGatt,
                scope: GrantScope::SingleShot,
                granted_at_ms: 1_000,
                expires_at_ms: None,
                allowed_ble_services: vec!["180D".to_string()],
                allowed_usb_vids: Vec::new(),
                user_confirmed: true,
            })
            .unwrap();

        // Dispatch with an invalid target_state_key BEFORE authorize/check_access.
        let invalid_bundle = make_bundle("scan_bad_key", Some("../evil_key"));
        let bad_req = ActionDispatchRequest {
            action_id: "scan_bad_key".to_string(),
            inputs: BTreeMap::new(),
            search_query: None,
            active_tab: None,
        };
        let err = execute_action_with_peripherals(
            &vault,
            &invalid_bundle,
            &bad_req,
            Some(&mut engine),
            1_500,
            true,
            PrivacyMode::SovereignDeviceOnly,
        )
        .expect_err("invalid target_state_key must be rejected");
        assert!(matches!(
            err,
            RuntimeError::MicroApp(crate::micro_app::MicroAppError::SecurityViolation {
                ref field,
                ..
            }) if field == "target_state_key"
        ));
        assert!(
            engine.has_active_grant("single_shot_app", PeripheralInterface::BleGatt, 1_500),
            "SingleShot grant must NOT be consumed when target_state_key validation fails"
        );

        // Now dispatch with a valid target_state_key: SingleShot grant succeeds and is consumed.
        let ok_req = ActionDispatchRequest {
            action_id: "scan_ok".to_string(),
            inputs: BTreeMap::new(),
            search_query: None,
            active_tab: None,
        };
        let ok_res = execute_action_with_peripherals(
            &vault,
            &valid_bundle,
            &ok_req,
            Some(&mut engine),
            1_600,
            true,
            PrivacyMode::SovereignDeviceOnly,
        )
        .expect("SingleShot grant must remain available and succeed");
        assert_eq!(
            ok_res.rendered_state.state_values["last_scan"]["authorized"],
            true
        );
        assert!(
            !engine.has_active_grant("single_shot_app", PeripheralInterface::BleGatt, 1_700),
            "SingleShot grant must be consumed after valid execution"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn invoke_peripheral() {
        use crate::micro_app::{GuardrailCheck, GuardrailRule, SwlMobileWorkflow, SwlTrigger};
        use crate::peripherals::{GrantScope, PeripheralGrant};
        use std::sync::atomic::{AtomicU64, Ordering};

        static SEQ: AtomicU64 = AtomicU64::new(1);
        let dir = std::env::temp_dir().join(format!(
            "selfware_runtime_invoke_peripheral_{}_{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let vault = EncryptedVault::open(&dir, [0x42u8; 32]).unwrap();
        let bundle = MicroAppBundle {
            id: "peripheral_test_app".to_string(),
            title: "Peripheral Test".to_string(),
            version: 1,
            description: "Tests SwlAction::InvokePeripheral grant, toggle, and revoke".to_string(),
            accent_hex: None,
            layout_template: None,
            ui_tree: UiNode::Button {
                id: "btn_ble".to_string(),
                label: "Scan BLE".to_string(),
                action_id: "scan_ble".to_string(),
                style: None,
            },
            ambient_curve: None,
            swl_workflow: SwlMobileWorkflow {
                name: "periph_wf".to_string(),
                triggers: vec![SwlTrigger::ButtonTap {
                    button_id: "btn_ble".to_string(),
                    action_id: "scan_ble".to_string(),
                }],
                actions: vec![SwlAction::InvokePeripheral {
                    id: "scan_ble".to_string(),
                    interface: "ble_gatt".to_string(),
                    command: "ble_gatt_scan_decode".to_string(),
                    payload_json: serde_json::json!({"service_uuid": "0x180D"}).to_string(),
                    target_state_key: Some("ble_status".to_string()),
                }],
                guardrails: vec![
                    GuardrailRule {
                        id: "g_air".to_string(),
                        description: "Zero egress".to_string(),
                        check: GuardrailCheck::ForbidNetworkEgress,
                    },
                    GuardrailRule {
                        id: "g_local".to_string(),
                        description: "Local only".to_string(),
                        check: GuardrailCheck::RequireLocalStorageOnly,
                    },
                ],
            },
            created_by_model: "test".to_string(),
            kv_precision: "q4_0".to_string(),
        };
        vault
            .save_bundle(&bundle, PrivacyMode::SovereignDeviceOnly)
            .unwrap();

        let req = ActionDispatchRequest {
            action_id: "scan_ble".to_string(),
            inputs: BTreeMap::new(),
            search_query: None,
            active_tab: None,
        };
        let mut engine = PeripheralPolicyEngine::new();

        // 1. Fails before grant.
        let err_no_grant = execute_action_with_peripherals(
            &vault,
            &bundle,
            &req,
            Some(&mut engine),
            1_000,
            true,
            PrivacyMode::SovereignDeviceOnly,
        )
        .expect_err("must reject without grant");
        assert!(matches!(
            err_no_grant,
            RuntimeError::PeripheralPolicy(PeripheralPolicyError::NoActiveGrant { .. })
        ));

        // 2. Grant ForegroundSession -> succeeds.
        engine
            .authorize(PeripheralGrant {
                app_id: "peripheral_test_app".to_string(),
                interface: PeripheralInterface::BleGatt,
                scope: GrantScope::ForegroundSession,
                granted_at_ms: 1_000,
                expires_at_ms: None,
                allowed_ble_services: vec!["0x180D".to_string()],
                allowed_usb_vids: Vec::new(),
                user_confirmed: true,
            })
            .unwrap();
        let res = execute_action_with_peripherals(
            &vault,
            &bundle,
            &req,
            Some(&mut engine),
            1_100,
            true,
            PrivacyMode::SovereignDeviceOnly,
        )
        .expect("authorized invoke_peripheral must succeed");
        assert_eq!(
            res.rendered_state.state_values["ble_status"]["authorized"],
            true
        );
        assert_eq!(
            res.rendered_state.state_values["ble_status"]["airgap_verified"],
            true
        );
        assert_eq!(
            res.rendered_state.state_values["ble_status"]["cloud_egress_bytes"],
            0
        );

        // 3. Disable interface via user toggle -> blocked with InterfaceDisabledByUser.
        engine
            .set_app_interface_disabled("peripheral_test_app", PeripheralInterface::BleGatt, true)
            .unwrap();
        let err_disabled = execute_action_with_peripherals(
            &vault,
            &bundle,
            &req,
            Some(&mut engine),
            1_200,
            true,
            PrivacyMode::SovereignDeviceOnly,
        )
        .expect_err("disabled interface must fail");
        assert!(matches!(
            err_disabled,
            RuntimeError::PeripheralPolicy(PeripheralPolicyError::InterfaceDisabledByUser { .. })
        ));

        // 4. Re-enable -> succeeds again, then revoke -> NoActiveGrant.
        engine
            .set_app_interface_disabled("peripheral_test_app", PeripheralInterface::BleGatt, false)
            .unwrap();
        execute_action_with_peripherals(
            &vault,
            &bundle,
            &req,
            Some(&mut engine),
            1_300,
            true,
            PrivacyMode::SovereignDeviceOnly,
        )
        .expect("re-enabled invoke_peripheral must succeed");

        engine.revoke_interface("peripheral_test_app", PeripheralInterface::BleGatt);
        let err_revoked = execute_action_with_peripherals(
            &vault,
            &bundle,
            &req,
            Some(&mut engine),
            1_400,
            true,
            PrivacyMode::SovereignDeviceOnly,
        )
        .expect_err("revoked grant must fail");
        assert!(matches!(
            err_revoked,
            RuntimeError::PeripheralPolicy(PeripheralPolicyError::NoActiveGrant { .. })
        ));

        let _ = fs::remove_dir_all(&dir);
    }
}
