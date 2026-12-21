//! Sovereign Default Phone App Scaffolds & Composable Evolution Pathways.
//!
//! Provides 10 minimal, familiar, strictly-offline `v1` declarative [`MicroAppBundle`]
//! scaffolds replacing default iOS & Android stock utilities (Clock, Notes, Reminders,
//! Calendar, Camera/QR Scanner, Health, Comms Airlock, Field Instrument, Vault/DLP,
//! and Privacy Console), surrounded by **30 composable evolution pathways** (3 per app):
//!
//! - **Pathway A (`PersonalizationShorthand`)**: Zero-repetition personal routines,
//!   Ambient Curve episodic backdrops, spoken briefings, unit/currency habits, and smart reminders.
//! - **Pathway B (`HardwareFusion`)**: Zero-trust phone peripheral integration (BLE GATT,
//!   NFC NDEF, local Camera OCR/Torch, IMU/Barometer, Local GNSS, Biometric HSM, Haptics).
//! - **Pathway C (`SovereignAirlock`)**: Burnable vault shred, scam/EXIF quarantine,
//!   outbound DLP / PQ recovery checklists, clinician/CRM offline exports, and panic kill-switch.
//!
//! Every scaffold and every evolved (or multi-pathway composed) bundle:
//! - Passes [`validate_micro_app_bundle`] under [`PrivacyMode::SovereignDeviceOnly`] (`0 B` egress).
//! - Preserves 100% of existing encrypted user records in `data.enc` across upgrades & rollbacks.
//! - Creates an immutable pre-mutation snapshot (`snapshots/v<N>.enc`) before every evolution step.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::json;
use thiserror::Error;

use crate::layout::{AppLayoutTemplate, ResponsiveColumns};
use crate::micro_app::{
    validate_micro_app_bundle, AmbientCurveBackdrop, CurvePolarity, ExportFormat, GuardrailCheck,
    GuardrailRule, MicroAppBundle, MicroAppError, SummaryOp, SwlAction, SwlMobileWorkflow,
    SwlTrigger, TabItem, TableColumn, UiNode,
};
use crate::peripherals::{DevicePeripheralInventory, InterfaceAvailability, PeripheralInterface};
use crate::privacy::PrivacyMode;
use crate::runtime::{render_app_state, RenderedAppState, RuntimeError};
use crate::vault::{EncryptedVault, MicroAppDataStore, VaultError};

/// Prefix used on root `Card` IDs injected by each evolution pathway so active pathways
/// remain introspectable even across arbitrary compositions and atomic rollbacks.
pub const PATHWAY_CARD_ID_PREFIX: &str = "card_pw_";

/// Closed enum of the 10 built-in default phone app scaffolds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DefaultAppScaffoldId {
    /// Clock / Timers / Alarms -> Situational Chained Routines.
    ClockRoutines,
    /// Notes & Voice Memos -> Self-Structuring & Burnable Vault.
    NotesVault,
    /// Reminders & Lists -> Physical NFC/QR-Triggered Checklists.
    RemindersNfc,
    /// Calendar -> 1-Sentence Scheduling + Private Pre-Meeting Dossier.
    CalendarDossier,
    /// Camera / QR / Document Scanner -> Zero-Trust Action Scanner.
    CameraScanner,
    /// Health & Fitness -> Vendor-Free BLE + Compiled Safety Math.
    HealthBle,
    /// Messages / Mail / Phone Screening -> Confirmation-Gated & Scam-Proof.
    CommsAirlock,
    /// Calculator / Converter / Compass / Measure -> One Contextual Field Instrument.
    FieldInstrument,
    /// Files / Wallet / Emergency Medical ID -> Outbound DLP + Offline PQ Recovery.
    VaultDlp,
    /// Settings & Privacy Dashboard -> Honest 1-Tap Air-Gap Proof & Kill-Switch.
    PrivacyConsole,
}

impl DefaultAppScaffoldId {
    /// All 10 built-in default phone app scaffolds in canonical display order.
    pub const ALL: &'static [Self; 10] = &[
        Self::ClockRoutines,
        Self::NotesVault,
        Self::RemindersNfc,
        Self::CalendarDossier,
        Self::CameraScanner,
        Self::HealthBle,
        Self::CommsAirlock,
        Self::FieldInstrument,
        Self::VaultDlp,
        Self::PrivacyConsole,
    ];

    /// Stable `app_id` wire identifier (`[a-z0-9_-]{1,48}`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ClockRoutines => "default_clock_routines",
            Self::NotesVault => "default_notes_vault",
            Self::RemindersNfc => "default_reminders_nfc",
            Self::CalendarDossier => "default_calendar_dossier",
            Self::CameraScanner => "default_camera_scanner",
            Self::HealthBle => "default_health_ble",
            Self::CommsAirlock => "default_comms_airlock",
            Self::FieldInstrument => "default_field_instrument",
            Self::VaultDlp => "default_vault_dlp",
            Self::PrivacyConsole => "default_privacy_console",
        }
    }

    /// Resolve a canonical `scaffold_id` string into a [`DefaultAppScaffoldId`].
    pub fn from_str_id(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "default_clock_routines" | "clock" | "clock_routines" => Some(Self::ClockRoutines),
            "default_notes_vault" | "notes" | "notes_vault" => Some(Self::NotesVault),
            "default_reminders_nfc" | "reminders" | "reminders_nfc" => Some(Self::RemindersNfc),
            "default_calendar_dossier" | "calendar" | "calendar_dossier" => {
                Some(Self::CalendarDossier)
            }
            "default_camera_scanner" | "camera" | "camera_scanner" => Some(Self::CameraScanner),
            "default_health_ble" | "health" | "health_ble" => Some(Self::HealthBle),
            "default_comms_airlock" | "comms" | "messages" | "comms_airlock" => {
                Some(Self::CommsAirlock)
            }
            "default_field_instrument" | "calculator" | "instrument" | "field_instrument" => {
                Some(Self::FieldInstrument)
            }
            "default_vault_dlp" | "vault" | "files" | "wallet" | "vault_dlp" => {
                Some(Self::VaultDlp)
            }
            "default_privacy_console" | "privacy" | "settings" | "privacy_console" => {
                Some(Self::PrivacyConsole)
            }
            _ => None,
        }
    }
}

/// Architectural direction of an evolution pathway around a default app scaffold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvolutionPillar {
    /// Zero-repetition personal shorthand, ambient momentum, spoken briefs, and habit loops.
    PersonalizationShorthand,
    /// Zero-trust hardware peripheral fusion (BLE GATT, NFC, local OCR/Torch, IMU, GNSS, HSM).
    HardwareFusion,
    /// Sovereign airlock, burnable vault, scam quarantine, DLP/PQ recovery, and offline exports.
    SovereignAirlock,
}

/// Declarative specification of one composable evolution pathway on a default app scaffold.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvolutionPathwaySpec {
    /// Stable pathway identifier (unique within the owning scaffold).
    pub pathway_id: String,
    /// Owning default app `scaffold_id`.
    pub scaffold_id: String,
    /// Human-readable title displayed in evolution pickers and audit logs.
    pub title: String,
    /// Evolution pillar classification.
    pub pillar: EvolutionPillar,
    /// Concise explanation of how this pathway upgrades the scaffold.
    pub summary: String,
    /// Example natural-language utterance that triggers this morph on-device.
    pub user_prompt_example: String,
    /// Canonical `UiNode` widget types added by this pathway.
    pub added_widgets: Vec<String>,
    /// Canonical `SwlAction` IDs added by this pathway.
    pub added_actions: Vec<String>,
    /// Hardware `PeripheralInterface` wire names engaged by this pathway (if any).
    pub added_peripherals: Vec<String>,
    /// Deterministic `GuardrailRule` IDs added by this pathway (if any).
    pub added_guardrails: Vec<String>,
    /// Sibling pathway IDs on the same scaffold that cleanly stack with this pathway.
    pub composable_with: Vec<String>,
}

/// Complete catalog entry for one default iOS/Android app scaffold and its 3 evolution pathways.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DefaultAppScaffoldSpec {
    /// Stable `app_id` wire identifier (`default_*`).
    pub scaffold_id: String,
    /// Display title of the starting `v1` scaffold.
    pub title: String,
    /// Stock iOS default app replaced or upgraded.
    pub stock_ios_app: String,
    /// Stock Android default app replaced or upgraded.
    pub stock_android_app: String,
    /// Core pain point of the static stock OS app.
    pub stock_gap: String,
    /// Personalized strictly-on-device upgrade delivered by Selfware.
    pub personalized_upgrade: String,
    /// Layout template preset of the starting `v1` scaffold.
    pub layout_template: AppLayoutTemplate,
    /// Hex accent color (`#RRGGBB`) of the starting `v1` scaffold.
    pub accent_hex: String,
    /// Ready-to-render validated `v1` starting [`MicroAppBundle`].
    pub starting_bundle: MicroAppBundle,
    /// Exactly 3 composable evolution pathways around this scaffold.
    pub pathways: Vec<EvolutionPathwaySpec>,
}

/// Receipt returned after applying an evolution pathway to an installed default app scaffold.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DefaultAppEvolutionReceipt {
    /// Target Micro-App `app_id`.
    pub scaffold_id: String,
    /// Pathway ID applied in this evolution step.
    pub pathway_id: String,
    /// Human-readable title of the applied pathway.
    pub pathway_title: String,
    /// Pillar category of the applied pathway.
    pub pillar: EvolutionPillar,
    /// Bundle version immediately prior to evolution (archived in `snapshots/v<N>.enc`).
    pub previous_version: u64,
    /// New active bundle version after evolution (`previous_version + 1`).
    pub new_version: u64,
    /// All evolution pathway IDs currently active on the evolved bundle.
    pub active_pathways: Vec<String>,
    /// Complete validated evolved [`MicroAppBundle`].
    pub bundle: MicroAppBundle,
    /// Recomputed deterministic [`RenderedAppState`] preserving existing user records.
    pub rendered_state: RenderedAppState,
}

/// Typed errors returned by default app scaffold & evolution pathway operations.
#[derive(Debug, Error)]
pub enum DefaultAppScaffoldError {
    /// Requested `scaffold_id` does not match any of the 10 built-in scaffolds.
    #[error("unknown default app scaffold '{scaffold_id}'")]
    UnknownScaffold {
        /// Unknown scaffold identifier.
        scaffold_id: String,
    },
    /// Requested `pathway_id` is not registered for `scaffold_id`.
    #[error("unknown evolution pathway '{pathway_id}' for scaffold '{scaffold_id}'")]
    UnknownPathway {
        /// Owning scaffold identifier.
        scaffold_id: String,
        /// Unknown pathway identifier.
        pathway_id: String,
    },
    /// Evolution pathway has already been applied to the active bundle.
    #[error("evolution pathway '{pathway_id}' is already active on '{scaffold_id}'")]
    PathwayAlreadyApplied {
        /// Owning scaffold identifier.
        scaffold_id: String,
        /// Duplicate pathway identifier.
        pathway_id: String,
    },
    /// Target micro-app enforces `layout_lock` and rejects structural/direct mutations.
    #[error("layout_lock enforced: micro-app '{app_id}' layout is frozen and cannot be mutated")]
    LayoutLocked {
        /// Identifier of the locked micro-app.
        app_id: String,
    },
    /// Declarative bundle validation failed.
    #[error("micro-app validation error: {0}")]
    MicroApp(#[from] MicroAppError),
    /// Encrypted vault persistence error.
    #[error("vault error: {0}")]
    Vault(#[from] VaultError),
    /// Runtime evaluation error.
    #[error("runtime error: {0}")]
    Runtime(#[from] RuntimeError),
}

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Return all 10 built-in default phone app scaffolds with their 30 composable pathways.
pub fn list_default_app_scaffolds(kv_precision: &str) -> Vec<DefaultAppScaffoldSpec> {
    DefaultAppScaffoldId::ALL
        .iter()
        .map(|id| build_scaffold_spec(*id, kv_precision))
        .collect()
}

/// Look up one default phone app scaffold specification by `scaffold_id`.
pub fn default_app_scaffold_spec(
    scaffold_id: &str,
    kv_precision: &str,
) -> Result<DefaultAppScaffoldSpec, DefaultAppScaffoldError> {
    let id = DefaultAppScaffoldId::from_str_id(scaffold_id).ok_or_else(|| {
        DefaultAppScaffoldError::UnknownScaffold {
            scaffold_id: scaffold_id.to_string(),
        }
    })?;
    Ok(build_scaffold_spec(id, kv_precision))
}

/// Build the validated `v1` starting [`MicroAppBundle`] for `id`.
pub fn build_scaffold_bundle(id: DefaultAppScaffoldId, kv_precision: &str) -> MicroAppBundle {
    build_scaffold_spec(id, kv_precision).starting_bundle
}

/// Inspect a bundle's `ui_tree` to report all currently active evolution pathway IDs in order.
pub fn active_pathways_on_bundle(bundle: &MicroAppBundle) -> Vec<String> {
    let mut active = Vec::new();
    collect_pathway_markers(&bundle.ui_tree, &mut active);
    active
}

/// Apply one composable evolution pathway to an existing [`MicroAppBundle`] purely in memory.
///
/// Supports single-pathway evolution (`v1 -> A`, `v1 -> B`, `v1 -> C`) as well as arbitrary
/// multi-pathway composition (`v1 -> A -> B -> C`) with guaranteed unique node/action/guardrail IDs.
pub fn apply_evolution_pathway_to_bundle(
    base: &MicroAppBundle,
    pathway_id: &str,
) -> Result<(MicroAppBundle, EvolutionPathwaySpec), DefaultAppScaffoldError> {
    let scaffold_id = DefaultAppScaffoldId::from_str_id(&base.id).ok_or_else(|| {
        DefaultAppScaffoldError::UnknownScaffold {
            scaffold_id: base.id.clone(),
        }
    })?;
    let spec = build_scaffold_spec(scaffold_id, &base.kv_precision);
    let pathway = spec
        .pathways
        .iter()
        .find(|p| p.pathway_id == pathway_id)
        .cloned()
        .ok_or_else(|| DefaultAppScaffoldError::UnknownPathway {
            scaffold_id: scaffold_id.as_str().to_string(),
            pathway_id: pathway_id.to_string(),
        })?;

    let active = active_pathways_on_bundle(base);
    if active.iter().any(|p| p == pathway_id) {
        return Err(DefaultAppScaffoldError::PathwayAlreadyApplied {
            scaffold_id: scaffold_id.as_str().to_string(),
            pathway_id: pathway_id.to_string(),
        });
    }

    let patch = build_pathway_patch(scaffold_id, pathway_id)?;
    let mut evolved = base.clone();
    evolved.version = base.version.saturating_add(1);
    if !evolved.description.contains(&pathway.title) {
        evolved.description = format!("{} + {}", evolved.description, pathway.title);
    }
    if let Some(accent) = patch.accent_hex_override {
        evolved.accent_hex = Some(accent);
    }
    if let Some(curve) = patch.ambient_curve_override {
        evolved.ambient_curve = Some(curve);
    }

    // Deduplicate actions/guardrails defensively while appending new pathway definitions.
    let existing_actions: HashSet<String> = evolved
        .swl_workflow
        .actions
        .iter()
        .map(|a| a.id().to_string())
        .collect();
    for action in patch.actions {
        if !existing_actions.contains(action.id()) {
            evolved.swl_workflow.actions.push(action);
        }
    }
    evolved.swl_workflow.triggers.extend(patch.triggers);

    let existing_guardrails: HashSet<String> = evolved
        .swl_workflow
        .guardrails
        .iter()
        .map(|g| g.id.clone())
        .collect();
    for rule in patch.guardrails {
        if !existing_guardrails.contains(&rule.id) {
            evolved.swl_workflow.guardrails.push(rule);
        }
    }

    append_node_to_root_stack(&mut evolved.ui_tree, patch.card_node);
    validate_micro_app_bundle(&evolved, PrivacyMode::SovereignDeviceOnly)?;
    Ok((evolved, pathway))
}

/// Install a `v1` default phone app scaffold into `vault`, optionally seeding rich local demo data.
pub fn install_default_app_scaffold(
    vault: &EncryptedVault,
    scaffold_id: &str,
    kv_precision: &str,
    seed_demo_data: bool,
) -> Result<(MicroAppBundle, RenderedAppState, Vec<EvolutionPathwaySpec>), DefaultAppScaffoldError>
{
    let id = DefaultAppScaffoldId::from_str_id(scaffold_id).ok_or_else(|| {
        DefaultAppScaffoldError::UnknownScaffold {
            scaffold_id: scaffold_id.to_string(),
        }
    })?;
    let spec = build_scaffold_spec(id, kv_precision);
    let saved_bundle = vault.put_or_upgrade_bundle(
        spec.starting_bundle.clone(),
        PrivacyMode::SovereignDeviceOnly,
    )?;
    let store = if seed_demo_data {
        let seeded = seed_scaffold_demo_data(id);
        vault.save_data(&saved_bundle.id, &seeded)?;
        seeded
    } else {
        vault.load_data(&saved_bundle.id)?
    };
    let rendered = render_app_state(&saved_bundle, &store, None, None);
    Ok((saved_bundle, rendered, spec.pathways))
}

/// Evolve an installed default phone app scaffold along `pathway_id`, saving an immutable
/// rollback snapshot in `vault` while preserving 100% of user records in `data.enc`.
pub fn evolve_default_app_pathway(
    vault: &EncryptedVault,
    scaffold_id: &str,
    pathway_id: &str,
) -> Result<DefaultAppEvolutionReceipt, DefaultAppScaffoldError> {
    let id = DefaultAppScaffoldId::from_str_id(scaffold_id).ok_or_else(|| {
        DefaultAppScaffoldError::UnknownScaffold {
            scaffold_id: scaffold_id.to_string(),
        }
    })?;
    let current = vault.load_bundle(id.as_str())?;
    let previous_version = current.version;
    let (candidate, pathway) = apply_evolution_pathway_to_bundle(&current, pathway_id)?;
    let saved = vault.put_or_upgrade_bundle(candidate, PrivacyMode::SovereignDeviceOnly)?;
    let store = vault.load_data(&saved.id)?;
    let rendered_state = render_app_state(&saved, &store, None, None);
    let active_pathways = active_pathways_on_bundle(&saved);

    Ok(DefaultAppEvolutionReceipt {
        scaffold_id: saved.id.clone(),
        pathway_id: pathway.pathway_id,
        pathway_title: pathway.title,
        pillar: pathway.pillar,
        previous_version,
        new_version: saved.version,
        active_pathways,
        bundle: saved,
        rendered_state,
    })
}

/// Generate realistic, strictly offline sample records & KV state for visual/E2E verification.
pub fn seed_scaffold_demo_data(id: DefaultAppScaffoldId) -> MicroAppDataStore {
    let mut store = MicroAppDataStore::new(id.as_str());
    store.revision = 1;
    match id {
        DefaultAppScaffoldId::ClockRoutines => {
            store.records.insert(
                "routines".to_string(),
                vec![
                    json!({"id":"r1","label":"Sourdough Stretch & Fold","minutes":30,"mode":"haptic","completed":true}),
                    json!({"id":"r2","label":"Pasta Boil (Al Dente)","minutes":10,"mode":"chime","completed":true}),
                    json!({"id":"r3","label":"Garlic Bread Finish","minutes":4,"mode":"chime","completed":false}),
                ],
            );
            store
                .kv
                .insert("active_routine".to_string(), json!("Pasta + Bread Chain"));
            store.kv.insert("completed_streak".to_string(), json!(6));
        }
        DefaultAppScaffoldId::NotesVault => {
            store.records.insert(
                "notes".to_string(),
                vec![
                    json!({"id":"n1","title":"Dentist Quote & Follow-Up","category":"Budget","amount":240,"body":"Cleaning + guard quoted 240 EUR; Tue 14:00 follow-up; buy sensitive paste."}),
                    json!({"id":"n2","title":"Architecture Voice Memo","category":"Errands","amount":0,"body":"Verify Q8_0 KV parity on FunctionGemma 270M ONNX-GQA before release."}),
                    json!({"id":"n3","title":"Private Journal Reflection","category":"Calendar","amount":0,"body":"Keep morning block calm before 09:30 design sync."}),
                ],
            );
            store
                .kv
                .insert("burn_status".to_string(), json!("Encrypted Vault Ready"));
        }
        DefaultAppScaffoldId::RemindersNfc => {
            store.records.insert(
                "tasks".to_string(),
                vec![
                    json!({"id":"t1","title":"Morning Vitamin D3 + Magnesium","zone":"Medicine Cabinet (NFC)","done":true}),
                    json!({"id":"t2","title":"Restock Oat Milk & Coffee Beans","zone":"Pantry Bin (QR)","done":false}),
                    json!({"id":"t3","title":"Calibrate Tire Pressure (35 PSI)","zone":"Garage Locker (NFC)","done":false}),
                ],
            );
            store.kv.insert("completed_today".to_string(), json!(1));
        }
        DefaultAppScaffoldId::CalendarDossier => {
            store.records.insert(
                "events".to_string(),
                vec![
                    json!({"id":"e1","title":"Cardiology Check-In","when":"2026-12-09T14:00","location":"Clinic Suite 4B","prep":"Bring 14-day BP trend (avg 121/78 mmHg)"}),
                    json!({"id":"e2","title":"Nordic ColdChain Security Review","when":"2026-12-09T16:30","location":"Private LAN Room","prep":"Confirm zero cloud egress & PQ backup"}),
                ],
            );
            store.kv.insert("upcoming_count".to_string(), json!(2));
        }
        DefaultAppScaffoldId::CameraScanner => {
            store.records.insert(
                "scans".to_string(),
                vec![
                    json!({"id":"s1","label":"Neighborhood Pharmacy Receipt","category":"Medical","amount":38.50,"safety":"EXIF Stripped"}),
                    json!({"id":"s2","label":"Organic Grocer Receipt","category":"Groceries","amount":64.20,"safety":"EXIF Stripped"}),
                    json!({"id":"s3","label":"Parcel Locker QR Code","category":"Travel","amount":0.0,"safety":"URI Verified Safe"}),
                ],
            );
            store
                .kv
                .insert("exif_scrubbed".to_string(), json!("100% Stripped"));
        }
        DefaultAppScaffoldId::HealthBle => {
            store.records.insert(
                "vitals".to_string(),
                vec![
                    json!({"id":"v1","day":"Mon","systolic":124,"heart_rate":68,"temp_c":36.7}),
                    json!({"id":"v2","day":"Tue","systolic":121,"heart_rate":65,"temp_c":36.6}),
                    json!({"id":"v3","day":"Wed","systolic":119,"heart_rate":64,"temp_c":36.8}),
                    json!({"id":"v4","day":"Thu","systolic":118,"heart_rate":62,"temp_c":36.6}),
                ],
            );
            store.kv.insert("latest_hr_bpm".to_string(), json!(62));
            store
                .kv
                .insert("ble_status".to_string(), json!("GATT Ready (0x180D)"));
        }
        DefaultAppScaffoldId::CommsAirlock => {
            store.records.insert(
                "drafts".to_string(),
                vec![
                    json!({"id":"m1","recipient":"Maya (Family)","channel":"SMS","body":"Running 10 mins early, grabbing warm bread on the way.","status":"Awaiting Tap"}),
                    json!({"id":"m2","recipient":"Dr. Patel Office","channel":"Mail","body":"Attached local 1-page BP summary for Thursday visit.","status":"DLP Verified"}),
                ],
            );
            store
                .kv
                .insert("scam_screen_state".to_string(), json!("0 Suspicious Calls"));
        }
        DefaultAppScaffoldId::FieldInstrument => {
            store.records.insert(
                "readings".to_string(),
                vec![
                    json!({"id":"f1","label":"Oven 375 F -> C","value":190.6,"unit":"C","step":"1"}),
                    json!({"id":"f2","label":"Sourdough Hydration 72%","value":360.0,"unit":"g","step":"2"}),
                    json!({"id":"f3","label":"Trail Elevation Baro","value":412.5,"unit":"m","step":"3"}),
                ],
            );
            store.kv.insert("latest_value".to_string(), json!(190.6));
            store.kv.insert("scale_multiplier".to_string(), json!(1.5));
        }
        DefaultAppScaffoldId::VaultDlp => {
            store.records.insert(
                "vault_items".to_string(),
                vec![
                    json!({"id":"k1","label":"Emergency Medical ID","kind":"Medical ID","summary":"Blood O+ | Penicillin Allergy | ICE +1-555-0199","verified":true}),
                    json!({"id":"k2","label":"ML-KEM-768 Recovery Sheet","kind":"PQ Backup","summary":"Offline paper shard verified (zero cloud escrow)","verified":true}),
                    json!({"id":"k3","label":"Hardware Token Backup","kind":"Passkey","summary":"Stored in Secure Enclave / StrongBox","verified":false}),
                ],
            );
            store.kv.insert("dlp_blocks".to_string(), json!(0));
        }
        DefaultAppScaffoldId::PrivacyConsole => {
            store.records.insert(
                "audit_events".to_string(),
                vec![
                    json!({"id":"a1","interface":"audio_mic","grants":4,"posture":"FG Only"}),
                    json!({"id":"a2","interface":"camera_optical","grants":3,"posture":"EXIF Scrub"}),
                    json!({"id":"a3","interface":"ble_gatt","grants":2,"posture":"MAC Redact"}),
                    json!({"id":"a4","interface":"nfc_ndef","grants":2,"posture":"FG Only"}),
                ],
            );
            store.kv.insert("cloud_bytes_sent".to_string(), json!(0));
            store.kv.insert("ram_headroom_pct".to_string(), json!(74));
            store.kv.insert("active_kv_mode".to_string(), json!("Q8_0"));
        }
    }
    store
}

// ---------------------------------------------------------------------------
// Internal Builders: 10 Default Scaffolds + 30 Composable Pathways
// ---------------------------------------------------------------------------

struct PathwayPatch {
    card_node: UiNode,
    actions: Vec<SwlAction>,
    triggers: Vec<SwlTrigger>,
    guardrails: Vec<GuardrailRule>,
    accent_hex_override: Option<String>,
    ambient_curve_override: Option<AmbientCurveBackdrop>,
}

fn base_sovereign_guardrails(prefix: &str) -> Vec<GuardrailRule> {
    vec![
        GuardrailRule {
            id: format!("{prefix}_forbid_egress"),
            description: "Strict SovereignDeviceOnly zero cloud egress".to_string(),
            check: GuardrailCheck::ForbidNetworkEgress,
        },
        GuardrailRule {
            id: format!("{prefix}_local_only"),
            description: "Persist all records exclusively in AES-256-GCM vault".to_string(),
            check: GuardrailCheck::RequireLocalStorageOnly,
        },
    ]
}

fn s(val: &str) -> String {
    val.to_string()
}

fn text_node(id: &str, content: &str, style: Option<&str>) -> UiNode {
    UiNode::Text {
        id: s(id),
        content: s(content),
        style: style.map(s),
    }
}

fn button_node(id: &str, label: &str, action_id: &str, style: Option<&str>) -> UiNode {
    UiNode::Button {
        id: s(id),
        label: s(label),
        action_id: s(action_id),
        style: style.map(s),
    }
}

fn append_node_to_root_stack(root: &mut UiNode, new_node: UiNode) {
    match root {
        UiNode::VStack { children, .. } => {
            // Place evolved pathway cards immediately beneath the top hero KPI/header block
            // in exact applied order so newly morphed capabilities appear above the fold.
            let existing_pathway_cards = children
                .iter()
                .filter(|c| c.id().starts_with(PATHWAY_CARD_ID_PREFIX))
                .count();
            let insert_idx = (1 + existing_pathway_cards).min(children.len());
            children.insert(insert_idx, new_node);
        }
        other => {
            let prev = other.clone();
            *other = UiNode::VStack {
                id: format!("{}_evolved_root", prev.id()),
                spacing: Some(12),
                children: vec![prev, new_node],
            };
        }
    }
}

fn collect_pathway_markers(node: &UiNode, out: &mut Vec<String>) {
    if let Some(rest) = node.id().strip_prefix(PATHWAY_CARD_ID_PREFIX) {
        out.push(rest.to_string());
    }
    match node {
        UiNode::VStack { children, .. }
        | UiNode::HStack { children, .. }
        | UiNode::Grid { children, .. }
        | UiNode::Card { children, .. }
        | UiNode::Form { children, .. } => {
            for child in children {
                collect_pathway_markers(child, out);
            }
        }
        UiNode::List { item_template, .. } => collect_pathway_markers(item_template, out),
        UiNode::TabGroup { tabs, .. } => {
            for tab in tabs {
                collect_pathway_markers(&tab.content, out);
            }
        }
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn make_pathway(
    scaffold_id: DefaultAppScaffoldId,
    pathway_id: &str,
    title: &str,
    pillar: EvolutionPillar,
    summary: &str,
    user_prompt_example: &str,
    added_widgets: &[&str],
    added_actions: &[&str],
    added_peripherals: &[&str],
    added_guardrails: &[&str],
    composable_with: &[&str],
) -> EvolutionPathwaySpec {
    EvolutionPathwaySpec {
        pathway_id: s(pathway_id),
        scaffold_id: s(scaffold_id.as_str()),
        title: s(title),
        pillar,
        summary: s(summary),
        user_prompt_example: s(user_prompt_example),
        added_widgets: added_widgets.iter().map(|v| s(v)).collect(),
        added_actions: added_actions.iter().map(|v| s(v)).collect(),
        added_peripherals: added_peripherals.iter().map(|v| s(v)).collect(),
        added_guardrails: added_guardrails.iter().map(|v| s(v)).collect(),
        composable_with: composable_with.iter().map(|v| s(v)).collect(),
    }
}

fn build_scaffold_spec(id: DefaultAppScaffoldId, kv_precision: &str) -> DefaultAppScaffoldSpec {
    let kv = if kv_precision.trim().is_empty() {
        "Q8_0"
    } else {
        kv_precision.trim()
    };
    let model = "functiongemma-270m-it-onnx-gqa";

    match id {
        // -------------------------------------------------------------------
        // 1. CLOCK / TIMERS / ALARMS -> SITUATIONAL CHAINED ROUTINES
        // -------------------------------------------------------------------
        DefaultAppScaffoldId::ClockRoutines => {
            let bundle = MicroAppBundle {
                id: s(id.as_str()),
                title: s("Clock & Chained Routines"),
                version: 1,
                description: s(
                    "Offline countdown timer and routine log replacing static stock alarms",
                ),
                accent_hex: Some(s("#2563EB")),
                layout_template: Some(AppLayoutTemplate::FocusStage),
                ambient_curve: None,
                created_by_model: s(model),
                kv_precision: s(kv),
                swl_workflow: SwlMobileWorkflow {
                    name: s("clock_routines_v1"),
                    triggers: vec![
                        SwlTrigger::VoicePhrase {
                            phrase: s("start pasta and bread routine"),
                            action_id: s("log_routine"),
                        },
                        SwlTrigger::ButtonTap {
                            button_id: s("s_btn_voice_timer"),
                            action_id: s("log_routine"),
                        },
                    ],
                    actions: vec![
                        SwlAction::AppendRecord {
                            id: s("log_routine"),
                            collection: s("routines"),
                            fields: vec![s("label"), s("minutes"), s("mode")],
                        },
                        SwlAction::ComputeSummary {
                            id: s("count_routines"),
                            source_collection: s("routines"),
                            target_metric: s("routine_count"),
                            operation: SummaryOp::Count,
                        },
                        SwlAction::SpeakText {
                            id: s("announce_done"),
                            template: s("Timer complete. {{active_routine}} ready."),
                        },
                    ],
                    guardrails: {
                        let mut g = base_sovereign_guardrails("clock");
                        g.push(GuardrailRule {
                            id: s("clock_label_non_empty"),
                            description: s("Routine label must not be empty"),
                            check: GuardrailCheck::RequireNonEmptyField { field: s("label") },
                        });
                        g.push(GuardrailRule {
                            id: s("clock_minutes_bounds"),
                            description: s("Timer duration must stay between 1 and 1440 minutes"),
                            check: GuardrailCheck::NumericRange {
                                field: s("minutes"),
                                min: 1.0,
                                max: 1440.0,
                            },
                        });
                        g
                    },
                },
                ui_tree: UiNode::VStack {
                    id: s("s_clock_root"),
                    spacing: Some(12),
                    children: vec![
                        UiNode::Grid {
                            id: s("s_clock_metrics"),
                            columns: Some(ResponsiveColumns {
                                compact: 2,
                                flagship: 2,
                                foldable: 3,
                                tablet: 4,
                            }),
                            min_item_width: Some(150.0),
                            spacing: Some(10.0),
                            spans: None,
                            children: vec![
                                UiNode::Metric {
                                    id: s("s_metric_routines"),
                                    label: s("Saved Routines"),
                                    value_key: s("routine_count"),
                                    unit: Some(s("timers")),
                                    trend_key: None,
                                },
                                UiNode::Metric {
                                    id: s("s_metric_streak"),
                                    label: s("Completion Streak"),
                                    value_key: s("completed_streak"),
                                    unit: Some(s("days")),
                                    trend_key: None,
                                },
                            ],
                        },
                        UiNode::Card {
                            id: s("s_card_active_timer"),
                            title: s("Active Countdown"),
                            subtitle: Some(s("100% offline local scheduling")),
                            children: vec![
                                UiNode::Timer {
                                    id: s("s_primary_timer"),
                                    label: s("Pasta Boil (Al Dente)"),
                                    duration_seconds: 600,
                                    on_complete_action_id: Some(s("announce_done")),
                                },
                                UiNode::VoicePromptButton {
                                    id: s("s_btn_voice_timer"),
                                    label: s("Dictate Timer Chain"),
                                    prompt_hint: Some(s("10-min pasta, 4-min bread at minute 6")),
                                    action_id: s("log_routine"),
                                },
                            ],
                        },
                        UiNode::Form {
                            id: s("s_form_routine"),
                            title: Some(s("Add Quick Timer")),
                            submit_action_id: s("log_routine"),
                            children: vec![
                                UiNode::TextInput {
                                    id: s("s_in_label"),
                                    field_key: s("label"),
                                    label: s("Routine Label"),
                                    placeholder: Some(s("e.g., Pour-over bloom")),
                                    multiline: false,
                                },
                                UiNode::NumberInput {
                                    id: s("s_in_minutes"),
                                    label: s("Duration"),
                                    field: s("minutes"),
                                    placeholder: Some(s("10")),
                                    min: Some(1.0),
                                    max: Some(1440.0),
                                    step: Some(1.0),
                                    unit: Some(s("min")),
                                },
                            ],
                        },
                        UiNode::List {
                            id: s("s_list_routines"),
                            title: Some(s("Your Routines")),
                            collection_key: s("routines"),
                            item_template: Box::new(text_node(
                                "s_item_routine",
                                "{{label}} ({{minutes}} min)",
                                Some("body"),
                            )),
                        },
                    ],
                },
            };

            DefaultAppScaffoldSpec {
                scaffold_id: s(id.as_str()),
                title: s("Clock & Chained Routines"),
                stock_ios_app: s("Apple Clock"),
                stock_android_app: s("Google Clock"),
                stock_gap: s("Single dumb label per timer, no staggered chaining, lags or fails without cloud Siri."),
                personalized_upgrade: s("One offline utterance schedules staggered multi-timers, night haptics, and personal routine streaks."),
                layout_template: AppLayoutTemplate::FocusStage,
                accent_hex: s("#2563EB"),
                starting_bundle: bundle,
                pathways: vec![
                    make_pathway(
                        id,
                        "chained_routines",
                        "Staggered Multi-Timer & Habit Presets",
                        EvolutionPillar::PersonalizationShorthand,
                        "Adds one-tap personal routine presets, daily goal progress bar, scheduled morning trigger, and a rising Ambient Curve backdrop.",
                        "Add my usual sourdough and pasta presets plus a 7-day completion curve",
                        &["Card", "SegmentedControl", "ProgressBar", "Timer"],
                        &["select_preset_chain", "routine_goal_pct"],
                        &[],
                        &[],
                        &["night_haptics_imu", "caregiver_oled_quiet"],
                    ),
                    make_pathway(
                        id,
                        "night_haptics_imu",
                        "Night Haptics & Flip-to-Snooze IMU",
                        EvolutionPillar::HardwareFusion,
                        "Switches nighttime timers to silent tactile haptic pulses with adjustable intensity and IMU motion orientation check.",
                        "Make nighttime alarms haptic-only and check phone flip via IMU",
                        &["Card", "Slider", "Button"],
                        &["pulse_night_haptic", "read_flip_imu"],
                        &["haptics", "imu_motion"],
                        &[],
                        &["chained_routines", "caregiver_oled_quiet"],
                    ),
                    make_pathway(
                        id,
                        "caregiver_oled_quiet",
                        "Calm Quiet-Hours & Schedule Export",
                        EvolutionPillar::SovereignAirlock,
                        "Adds quiet-hours verbal chime override and local Markdown routine schedule export for family or shift handoff.",
                        "Add quiet-hours mode and let me export my daily schedule as Markdown",
                        &["Card", "Toggle", "Button"],
                        &["set_quiet_hours", "export_routine_md"],
                        &["audio_speaker"],
                        &[],
                        &["chained_routines", "night_haptics_imu"],
                    ),
                ],
            }
        }

        // -------------------------------------------------------------------
        // 2. NOTES & VOICE MEMOS -> SELF-STRUCTURING & BURNABLE VAULT
        // -------------------------------------------------------------------
        DefaultAppScaffoldId::NotesVault => {
            let bundle = MicroAppBundle {
                id: s(id.as_str()),
                title: s("Notes & Burnable Vault"),
                version: 1,
                description: s("Encrypted offline notes & voice memos with instant local search"),
                accent_hex: Some(s("#0F766E")),
                layout_template: Some(AppLayoutTemplate::FeedJournal),
                ambient_curve: None,
                created_by_model: s(model),
                kv_precision: s(kv),
                swl_workflow: SwlMobileWorkflow {
                    name: s("notes_vault_v1"),
                    triggers: vec![
                        SwlTrigger::VoicePhrase {
                            phrase: s("capture encrypted voice note"),
                            action_id: s("append_note"),
                        },
                        SwlTrigger::ButtonTap {
                            button_id: s("s_btn_voice_note"),
                            action_id: s("append_note"),
                        },
                    ],
                    actions: vec![
                        SwlAction::AppendRecord {
                            id: s("append_note"),
                            collection: s("notes"),
                            fields: vec![s("title"), s("body"), s("category")],
                        },
                        SwlAction::ComputeSummary {
                            id: s("count_notes"),
                            source_collection: s("notes"),
                            target_metric: s("note_count"),
                            operation: SummaryOp::Count,
                        },
                    ],
                    guardrails: {
                        let mut g = base_sovereign_guardrails("notes");
                        g.push(GuardrailRule {
                            id: s("notes_title_non_empty"),
                            description: s("Note title must not be empty"),
                            check: GuardrailCheck::RequireNonEmptyField { field: s("title") },
                        });
                        g
                    },
                },
                ui_tree: UiNode::VStack {
                    id: s("s_notes_root"),
                    spacing: Some(12),
                    children: vec![
                        UiNode::HStack {
                            id: s("s_notes_top"),
                            spacing: Some(10),
                            wrap_on_compact: Some(true),
                            children: vec![
                                UiNode::Metric {
                                    id: s("s_metric_notes"),
                                    label: s("Encrypted Notes"),
                                    value_key: s("note_count"),
                                    unit: Some(s("entries")),
                                    trend_key: None,
                                },
                                UiNode::VoicePromptButton {
                                    id: s("s_btn_voice_note"),
                                    label: s("Voice Capture"),
                                    prompt_hint: Some(s(
                                        "Dentist quoted 240 EUR, follow-up Tue 2 PM",
                                    )),
                                    action_id: s("append_note"),
                                },
                            ],
                        },
                        UiNode::SearchBar {
                            id: s("s_search_notes"),
                            placeholder: s("Search local notes..."),
                            target_collection: s("notes"),
                            filter_fields: vec![s("title"), s("body"), s("category")],
                        },
                        UiNode::Form {
                            id: s("s_form_note"),
                            title: Some(s("New Encrypted Note")),
                            submit_action_id: s("append_note"),
                            children: vec![
                                UiNode::TextInput {
                                    id: s("s_in_note_title"),
                                    field_key: s("title"),
                                    label: s("Title"),
                                    placeholder: Some(s("e.g., Dentist follow-up")),
                                    multiline: false,
                                },
                                UiNode::TextInput {
                                    id: s("s_in_note_body"),
                                    field_key: s("body"),
                                    label: s("Note / Transcript"),
                                    placeholder: Some(s("Speak or type privately offline...")),
                                    multiline: true,
                                },
                            ],
                        },
                        UiNode::List {
                            id: s("s_list_notes"),
                            title: Some(s("Vault Entries")),
                            collection_key: s("notes"),
                            item_template: Box::new(text_node(
                                "s_item_note",
                                "{{title}} — {{body}}",
                                Some("body"),
                            )),
                        },
                    ],
                },
            };

            DefaultAppScaffoldSpec {
                scaffold_id: s(id.as_str()),
                title: s("Notes & Burnable Vault"),
                stock_ios_app: s("Apple Notes & Voice Memos"),
                stock_android_app: s("Google Keep & Recorder"),
                stock_gap: s("Raw voice transcripts pile up in cloud-synced walls of text while you re-type amounts and dates manually."),
                personalized_upgrade: s("Auto-structures messy voice memos into Budget + Calendar + Errands offline with 1-tap Burnable Zeroize mode."),
                layout_template: AppLayoutTemplate::FeedJournal,
                accent_hex: s("#0F766E"),
                starting_bundle: bundle,
                pathways: vec![
                    make_pathway(
                        id,
                        "self_structuring_router",
                        "Self-Structuring Budget & Follow-Up Router",
                        EvolutionPillar::PersonalizationShorthand,
                        "Adds destination picker (Budget / Calendar / Errands), extracted numeric amount, follow-up date picker, and quiet flat ambient backdrop.",
                        "Route my notes into Budget, Calendar, or Errands with extracted amounts and dates",
                        &["Card", "SegmentedControl", "NumberInput", "DatePicker"],
                        &["set_note_route", "sum_note_amounts"],
                        &[],
                        &[],
                        &["whiteboard_ocr_attach", "burnable_zeroize_vault"],
                    ),
                    make_pathway(
                        id,
                        "whiteboard_ocr_attach",
                        "Offline Whiteboard & Receipt OCR Capture",
                        EvolutionPillar::HardwareFusion,
                        "Adds foreground local optical document OCR and haptic capture confirmation with zero cloud OCR upload.",
                        "Let me scan whiteboards and handouts straight into my notes offline",
                        &["Card", "Button"],
                        &["scan_note_ocr", "haptic_note_saved"],
                        &["camera_optical", "haptics"],
                        &[],
                        &["self_structuring_router", "burnable_zeroize_vault"],
                    ),
                    make_pathway(
                        id,
                        "burnable_zeroize_vault",
                        "1-Tap Burnable Shred & Markdown Export",
                        EvolutionPillar::SovereignAirlock,
                        "Adds instant single-record burn deletion, burnable privacy notice, length guardrail, and encrypted local Markdown export.",
                        "Add burnable shred mode and offline Markdown backup",
                        &["Card", "Markdown", "Button"],
                        &["burn_note_record", "export_notes_md"],
                        &[],
                        &["notes_body_max_len"],
                        &["self_structuring_router", "whiteboard_ocr_attach"],
                    ),
                ],
            }
        }

        // -------------------------------------------------------------------
        // 3. REMINDERS & LISTS -> PHYSICAL NFC/QR-TRIGGERED CHECKLISTS
        // -------------------------------------------------------------------
        DefaultAppScaffoldId::RemindersNfc => {
            let bundle = MicroAppBundle {
                id: s(id.as_str()),
                title: s("Reminders & NFC Checklists"),
                version: 1,
                description: s("Offline interactive checklists with fast voice capture"),
                accent_hex: Some(s("#7C3AED")),
                layout_template: Some(AppLayoutTemplate::TrackerLog),
                ambient_curve: None,
                created_by_model: s(model),
                kv_precision: s(kv),
                swl_workflow: SwlMobileWorkflow {
                    name: s("reminders_nfc_v1"),
                    triggers: vec![
                        SwlTrigger::VoicePhrase {
                            phrase: s("add reminder to checklist"),
                            action_id: s("add_task"),
                        },
                        SwlTrigger::ButtonTap {
                            button_id: s("s_btn_voice_task"),
                            action_id: s("add_task"),
                        },
                    ],
                    actions: vec![
                        SwlAction::AppendRecord {
                            id: s("add_task"),
                            collection: s("tasks"),
                            fields: vec![s("title"), s("zone"), s("done")],
                        },
                        SwlAction::ToggleRecordField {
                            id: s("toggle_task"),
                            collection: s("tasks"),
                            key_field: s("id"),
                            field: s("done"),
                        },
                        SwlAction::ComputeSummary {
                            id: s("count_tasks"),
                            source_collection: s("tasks"),
                            target_metric: s("task_count"),
                            operation: SummaryOp::Count,
                        },
                    ],
                    guardrails: {
                        let mut g = base_sovereign_guardrails("reminders");
                        g.push(GuardrailRule {
                            id: s("reminders_title_required"),
                            description: s("Checklist item title must not be empty"),
                            check: GuardrailCheck::RequireNonEmptyField { field: s("title") },
                        });
                        g
                    },
                },
                ui_tree: UiNode::VStack {
                    id: s("s_rem_root"),
                    spacing: Some(12),
                    children: vec![
                        UiNode::HStack {
                            id: s("s_rem_header"),
                            spacing: Some(10),
                            wrap_on_compact: Some(true),
                            children: vec![
                                UiNode::Metric {
                                    id: s("s_metric_tasks"),
                                    label: s("Checklist Items"),
                                    value_key: s("task_count"),
                                    unit: Some(s("items")),
                                    trend_key: None,
                                },
                                UiNode::VoicePromptButton {
                                    id: s("s_btn_voice_task"),
                                    label: s("Quick Voice Add"),
                                    prompt_hint: Some(s("Restock oat milk in pantry bin")),
                                    action_id: s("add_task"),
                                },
                            ],
                        },
                        UiNode::Checklist {
                            id: s("s_checklist_tasks"),
                            title: s("Active Tasks"),
                            collection: s("tasks"),
                            label_field: s("title"),
                            checked_field: s("done"),
                            toggle_action_id: s("toggle_task"),
                            add_action_id: Some(s("add_task")),
                        },
                        UiNode::Form {
                            id: s("s_form_task"),
                            title: Some(s("Add Task")),
                            submit_action_id: s("add_task"),
                            children: vec![
                                UiNode::TextInput {
                                    id: s("s_in_task_title"),
                                    field_key: s("title"),
                                    label: s("Task"),
                                    placeholder: Some(s("e.g., Refill morning pill box")),
                                    multiline: false,
                                },
                                UiNode::TextInput {
                                    id: s("s_in_task_zone"),
                                    field_key: s("zone"),
                                    label: s("Physical Zone"),
                                    placeholder: Some(s("Kitchen / Medicine / Garage")),
                                    multiline: false,
                                },
                            ],
                        },
                    ],
                },
            };

            DefaultAppScaffoldSpec {
                scaffold_id: s(id.as_str()),
                title: s("Reminders & NFC Checklists"),
                stock_ios_app: s("Apple Reminders"),
                stock_android_app: s("Google Tasks"),
                stock_gap: s("Static text rows disconnected from physical objects, pill bottles, and offline basements."),
                personalized_upgrade: s("Foreground NFC/QR sticker check-offs, smart habit streaks, and zero-signal caregiver CSV handoffs."),
                layout_template: AppLayoutTemplate::TrackerLog,
                accent_hex: s("#7C3AED"),
                starting_bundle: bundle,
                pathways: vec![
                    make_pathway(
                        id,
                        "locale_habit_streaks",
                        "Daily Habit Progress & Priority Filter",
                        EvolutionPillar::PersonalizationShorthand,
                        "Adds daily completion progress bar, priority segmented control, evening nudge reminder, and rising ambient momentum curve.",
                        "Track my daily checklist goal and remind me at 8 PM",
                        &["Card", "ProgressBar", "SegmentedControl"],
                        &["set_task_priority", "task_streak"],
                        &[],
                        &[],
                        &["nfc_qr_physical_tap", "family_handoff_pack"],
                    ),
                    make_pathway(
                        id,
                        "nfc_qr_physical_tap",
                        "NFC Sticker & QR Bin Tap Check-Off",
                        EvolutionPillar::HardwareFusion,
                        "Adds foreground CoreNFC / NfcAdapter tag read and QR bin scanner with crisp tactile confirmation.",
                        "Let me tap an NFC sticker on my pill bottle or pantry bin to check items off",
                        &["Card", "HStack", "Button"],
                        &["tap_nfc_sticker", "scan_bin_qr", "pulse_task_done"],
                        &["nfc_ndef", "camera_optical", "haptics"],
                        &[],
                        &["locale_habit_streaks", "family_handoff_pack"],
                    ),
                    make_pathway(
                        id,
                        "family_handoff_pack",
                        "Zone Search, Audit Table & CSV Handoff",
                        EvolutionPillar::SovereignAirlock,
                        "Adds instant zone filter search bar, structured completion table, and offline CSV export for family or shift handoff.",
                        "Add a filterable completion table and CSV export for family handoff",
                        &["Card", "SearchBar", "Table", "Button"],
                        &["export_tasks_csv"],
                        &[],
                        &["tasks_max_records"],
                        &["locale_habit_streaks", "nfc_qr_physical_tap"],
                    ),
                ],
            }
        }

        // -------------------------------------------------------------------
        // 4. CALENDAR -> 1-SENTENCE SCHEDULING + PRIVATE PRE-MEETING DOSSIER
        // -------------------------------------------------------------------
        DefaultAppScaffoldId::CalendarDossier => {
            let bundle = MicroAppBundle {
                id: s(id.as_str()),
                title: s("Calendar & Private Dossier"),
                version: 1,
                description: s("1-sentence offline event scheduling with encrypted agenda storage"),
                accent_hex: Some(s("#0369A1")),
                layout_template: Some(AppLayoutTemplate::MasterDetailSplit),
                ambient_curve: None,
                created_by_model: s(model),
                kv_precision: s(kv),
                swl_workflow: SwlMobileWorkflow {
                    name: s("calendar_dossier_v1"),
                    triggers: vec![
                        SwlTrigger::VoicePhrase {
                            phrase: s("schedule local meeting"),
                            action_id: s("add_event"),
                        },
                        SwlTrigger::ButtonTap {
                            button_id: s("s_btn_voice_cal"),
                            action_id: s("add_event"),
                        },
                    ],
                    actions: vec![
                        SwlAction::AppendRecord {
                            id: s("add_event"),
                            collection: s("events"),
                            fields: vec![s("title"), s("when"), s("location"), s("prep")],
                        },
                        SwlAction::ComputeSummary {
                            id: s("count_events"),
                            source_collection: s("events"),
                            target_metric: s("upcoming_count"),
                            operation: SummaryOp::Count,
                        },
                    ],
                    guardrails: {
                        let mut g = base_sovereign_guardrails("calendar");
                        g.push(GuardrailRule {
                            id: s("calendar_title_required"),
                            description: s("Event title must not be empty"),
                            check: GuardrailCheck::RequireNonEmptyField { field: s("title") },
                        });
                        g
                    },
                },
                ui_tree: UiNode::VStack {
                    id: s("s_cal_root"),
                    spacing: Some(12),
                    children: vec![
                        UiNode::HStack {
                            id: s("s_cal_top"),
                            spacing: Some(10),
                            wrap_on_compact: Some(true),
                            children: vec![
                                UiNode::Metric {
                                    id: s("s_metric_events"),
                                    label: s("Upcoming Events"),
                                    value_key: s("upcoming_count"),
                                    unit: Some(s("scheduled")),
                                    trend_key: None,
                                },
                                UiNode::VoicePromptButton {
                                    id: s("s_btn_voice_cal"),
                                    label: s("1-Sentence Schedule"),
                                    prompt_hint: Some(s("Dentist Tuesday 2 PM at Suite 4B")),
                                    action_id: s("add_event"),
                                },
                            ],
                        },
                        UiNode::Form {
                            id: s("s_form_event"),
                            title: Some(s("Quick Schedule")),
                            submit_action_id: s("add_event"),
                            children: vec![
                                UiNode::TextInput {
                                    id: s("s_in_evt_title"),
                                    field_key: s("title"),
                                    label: s("Event Title"),
                                    placeholder: Some(s("e.g., Clinic Visit")),
                                    multiline: false,
                                },
                                UiNode::DatePicker {
                                    id: s("s_in_evt_when"),
                                    label: s("Date & Time"),
                                    field: s("when"),
                                    include_time: true,
                                },
                                UiNode::TextInput {
                                    id: s("s_in_evt_loc"),
                                    field_key: s("location"),
                                    label: s("Location"),
                                    placeholder: Some(s("Suite / Room")),
                                    multiline: false,
                                },
                            ],
                        },
                        UiNode::List {
                            id: s("s_list_events"),
                            title: Some(s("Agenda")),
                            collection_key: s("events"),
                            item_template: Box::new(text_node(
                                "s_item_event",
                                "{{when}} — {{title}} ({{location}})",
                                Some("body"),
                            )),
                        },
                    ],
                },
            };

            DefaultAppScaffoldSpec {
                scaffold_id: s(id.as_str()),
                title: s("Calendar & Private Dossier"),
                stock_ios_app: s("Apple Calendar"),
                stock_android_app: s("Google Calendar"),
                stock_gap: s("7–8 taps to schedule a single event and zero offline pre-meeting context from your own notes."),
                personalized_upgrade: s("1-sentence local scheduling paired with a spoken 3-bullet private dossier and satellite check-in."),
                layout_template: AppLayoutTemplate::MasterDetailSplit,
                accent_hex: s("#0369A1"),
                starting_bundle: bundle,
                pathways: vec![
                    make_pathway(
                        id,
                        "spoken_pre_meeting_brief",
                        "3-Bullet Private Pre-Meeting Spoken Brief",
                        EvolutionPillar::PersonalizationShorthand,
                        "Adds a calm Markdown pre-meeting dossier card synthesized from local notes with 1-tap offline TTS briefing and 08:00 daily reminder.",
                        "Brief me in 3 calm bullets from my own notes before every meeting",
                        &["Card", "Markdown", "Button"],
                        &["speak_meeting_brief"],
                        &["audio_speaker"],
                        &[],
                        &["gnss_transit_checkin", "private_crm_sync_dossier"],
                    ),
                    make_pathway(
                        id,
                        "gnss_transit_checkin",
                        "Local Satellite Arrival Stamp & Wrap-Up Timer",
                        EvolutionPillar::HardwareFusion,
                        "Adds offline GNSS arrival check-in (zero network geo-lookup), 25-min meeting pace timer, and silent 5-min wrap-up haptic cue.",
                        "Add offline GPS check-in and a silent 5-minute wrap-up vibration",
                        &["Card", "Timer", "Button"],
                        &["stamp_gnss_arrival", "pulse_wrapup_haptic"],
                        &["local_gnss", "haptics"],
                        &[],
                        &["spoken_pre_meeting_brief", "private_crm_sync_dossier"],
                    ),
                    make_pathway(
                        id,
                        "private_crm_sync_dossier",
                        "Account Search, Action Table & Local JSON Handoff",
                        EvolutionPillar::SovereignAirlock,
                        "Adds local search across meetings, structured prep action table, and Tier-0/Tier-1 JSON outbox handoff for CRM follow-ups.",
                        "Add account search and offline JSON export for my private LAN CRM sync",
                        &["Card", "SearchBar", "Table", "Button"],
                        &["export_events_json"],
                        &[],
                        &[],
                        &["spoken_pre_meeting_brief", "gnss_transit_checkin"],
                    ),
                ],
            }
        }

        // -------------------------------------------------------------------
        // 5. CAMERA / QR / DOCUMENT SCANNER -> ZERO-TRUST ACTION SCANNER
        // -------------------------------------------------------------------
        DefaultAppScaffoldId::CameraScanner => {
            let bundle = MicroAppBundle {
                id: s(id.as_str()),
                title: s("Zero-Trust Action Scanner"),
                version: 1,
                description: s("Offline QR & document scanner that never auto-launches unsafe links or leaks EXIF"),
                accent_hex: Some(s("#D97706")),
                layout_template: Some(AppLayoutTemplate::FocusStage),
                ambient_curve: None,
                created_by_model: s(model),
                kv_precision: s(kv),
                swl_workflow: SwlMobileWorkflow {
                    name: s("camera_scanner_v1"),
                    triggers: vec![
                        SwlTrigger::VoicePhrase {
                            phrase: s("scan receipt or qr safely"),
                            action_id: s("capture_qr_local"),
                        },
                        SwlTrigger::ButtonTap {
                            button_id: s("s_btn_scan_qr"),
                            action_id: s("capture_qr_local"),
                        },
                    ],
                    actions: vec![
                        SwlAction::InvokePeripheral {
                            id: s("capture_qr_local"),
                            interface: s("camera_optical"),
                            command: s("camera_local_capture"),
                            payload_json: s(r#"{"mode":"qr_barcode"}"#),
                            target_state_key: Some(s("last_scan")),
                        },
                        SwlAction::AppendRecord {
                            id: s("save_scan"),
                            collection: s("scans"),
                            fields: vec![s("label"), s("category"), s("amount"), s("safety")],
                        },
                        SwlAction::ComputeSummary {
                            id: s("count_scans"),
                            source_collection: s("scans"),
                            target_metric: s("scan_count"),
                            operation: SummaryOp::Count,
                        },
                    ],
                    guardrails: {
                        let mut g = base_sovereign_guardrails("scanner");
                        g.push(GuardrailRule {
                            id: s("scanner_label_required"),
                            description: s("Scan entry label must not be empty"),
                            check: GuardrailCheck::RequireNonEmptyField { field: s("label") },
                        });
                        g
                    },
                },
                ui_tree: UiNode::VStack {
                    id: s("s_scan_root"),
                    spacing: Some(12),
                    children: vec![
                        UiNode::Card {
                            id: s("s_card_capture"),
                            title: s("Foreground Optical Capture"),
                            subtitle: Some(s("47 dangerous URI schemes blocked | EXIF/GPS scrubbed")),
                            children: vec![
                                UiNode::Grid {
                                    id: s("s_scan_grid"),
                                    columns: Some(ResponsiveColumns {
                                compact: 2,
                                flagship: 2,
                                foldable: 3,
                                tablet: 4,
                            }),
                                    min_item_width: Some(140.0),
                                    spacing: Some(10.0),
                                    spans: None,
                                    children: vec![
                                        UiNode::Metric {
                                            id: s("s_metric_scans"),
                                            label: s("Verified Scans"),
                                            value_key: s("scan_count"),
                                            unit: Some(s("docs")),
                                            trend_key: None,
                                        },
                                        UiNode::Metric {
                                            id: s("s_metric_exif"),
                                            label: s("Metadata Posture"),
                                            value_key: s("exif_scrubbed"),
                                            unit: None,
                                            trend_key: None,
                                        },
                                    ],
                                },
                                button_node(
                                    "s_btn_scan_qr",
                                    "Scan QR / Barcode Offline",
                                    "capture_qr_local",
                                    Some("primary"),
                                ),
                            ],
                        },
                        UiNode::Form {
                            id: s("s_form_scan"),
                            title: Some(s("Log Scanned Item")),
                            submit_action_id: s("save_scan"),
                            children: vec![
                                UiNode::TextInput {
                                    id: s("s_in_scan_label"),
                                    field_key: s("label"),
                                    label: s("Document / Merchant"),
                                    placeholder: Some(s("e.g., Pharmacy Receipt")),
                                    multiline: false,
                                },
                                UiNode::NumberInput {
                                    id: s("s_in_scan_amount"),
                                    label: s("Amount"),
                                    field: s("amount"),
                                    placeholder: Some(s("0.00")),
                                    min: Some(0.0),
                                    max: Some(100000.0),
                                    step: Some(0.5),
                                    unit: Some(s("USD")),
                                },
                            ],
                        },
                        UiNode::List {
                            id: s("s_list_scans"),
                            title: Some(s("Recent Local Scans")),
                            collection_key: s("scans"),
                            item_template: Box::new(text_node(
                                "s_item_scan",
                                "{{label}} — {{amount}} ({{safety}})",
                                Some("body"),
                            )),
                        },
                    ],
                },
            };

            DefaultAppScaffoldSpec {
                scaffold_id: s(id.as_str()),
                title: s("Zero-Trust Action Scanner"),
                stock_ios_app: s("Apple Camera & Code Scanner"),
                stock_android_app: s("Google Camera & Lens"),
                stock_gap: s("Blindly launches phishing QR URLs while receipts and medical photos leak GPS EXIF metadata into cloud rolls."),
                personalized_upgrade: s("OCRs receipts straight into Budget charts, controls flashlight + NFC in dark rooms, and blocks scam URIs with 100% EXIF stripping."),
                layout_template: AppLayoutTemplate::FocusStage,
                accent_hex: s("#D97706"),
                starting_bundle: bundle,
                pathways: vec![
                    make_pathway(
                        id,
                        "receipt_to_budget_ocr",
                        "Receipt-to-Budget Categorizer & Bar Chart",
                        EvolutionPillar::PersonalizationShorthand,
                        "Adds merchant category picker, spend summary metric, and a native 120 Hz spend bar chart directly from scanned receipts.",
                        "Turn scanned receipts into a monthly budget bar chart by category",
                        &["Card", "SegmentedControl", "Metric", "BarChart"],
                        &["set_receipt_category", "sum_receipt_spend"],
                        &[],
                        &["scanner_amount_range"],
                        &["torch_nfc_multi_capture", "scam_quarantine_exif_strip"],
                    ),
                    make_pathway(
                        id,
                        "torch_nfc_multi_capture",
                        "Document OCR, LED Torch & NFC Dual Capture",
                        EvolutionPillar::HardwareFusion,
                        "Adds dark-room LED flashlight toggle, local document OCR mode, and foreground NFC tag scanning.",
                        "Add a flashlight toggle, full-page document OCR, and NFC tag scan",
                        &["Card", "HStack", "Button"],
                        &["toggle_scan_torch", "capture_doc_ocr", "scan_nfc_companion"],
                        &["camera_optical", "nfc_ndef"],
                        &[],
                        &["receipt_to_budget_ocr", "scam_quarantine_exif_strip"],
                    ),
                    make_pathway(
                        id,
                        "scam_quarantine_exif_strip",
                        "Scam Mail Firewall & EXIF-Scrubbed Share Export",
                        EvolutionPillar::SovereignAirlock,
                        "Adds a zero-trust URI/scam inspection report card, strict EXIF/GPS strip confirmation toggle, and clean local JSON export.",
                        "Screen suspicious mail for scams and guarantee EXIF stripping before export",
                        &["Card", "Markdown", "Toggle", "Button"],
                        &["set_exif_strict", "export_scans_json"],
                        &[],
                        &[],
                        &["receipt_to_budget_ocr", "torch_nfc_multi_capture"],
                    ),
                ],
            }
        }

        // -------------------------------------------------------------------
        // 6. HEALTH & FITNESS -> VENDOR-FREE BLE + COMPILED SAFETY MATH
        // -------------------------------------------------------------------
        DefaultAppScaffoldId::HealthBle => {
            let bundle = MicroAppBundle {
                id: s(id.as_str()),
                title: s("Sovereign Health & Vitals"),
                version: 1,
                description: s("Private offline vitals dashboard and trend chart with zero vendor cloud accounts"),
                accent_hex: Some(s("#059669")),
                layout_template: Some(AppLayoutTemplate::DashboardGrid),
                ambient_curve: None,
                created_by_model: s(model),
                kv_precision: s(kv),
                swl_workflow: SwlMobileWorkflow {
                    name: s("health_ble_v1"),
                    triggers: vec![
                        SwlTrigger::VoicePhrase {
                            phrase: s("log blood pressure and heart rate"),
                            action_id: s("log_vital"),
                        },
                        SwlTrigger::ButtonTap {
                            button_id: s("s_btn_voice_vital"),
                            action_id: s("log_vital"),
                        },
                    ],
                    actions: vec![
                        SwlAction::AppendRecord {
                            id: s("log_vital"),
                            collection: s("vitals"),
                            fields: vec![s("day"), s("systolic"), s("heart_rate"), s("temp_c")],
                        },
                        SwlAction::ComputeSummary {
                            id: s("avg_systolic"),
                            source_collection: s("vitals"),
                            target_metric: s("systolic_avg"),
                            operation: SummaryOp::Average,
                        },
                        SwlAction::ComputeSummary {
                            id: s("count_vitals"),
                            source_collection: s("vitals"),
                            target_metric: s("vital_count"),
                            operation: SummaryOp::Count,
                        },
                    ],
                    guardrails: {
                        let mut g = base_sovereign_guardrails("health");
                        g.push(GuardrailRule {
                            id: s("health_systolic_bounds"),
                            description: s("Systolic BP must stay within physiologically plausible 50..=260 mmHg"),
                            check: GuardrailCheck::NumericRange {
                                field: s("systolic"),
                                min: 50.0,
                                max: 260.0,
                            },
                        });
                        g.push(GuardrailRule {
                            id: s("health_hr_bounds"),
                            description: s("Heart rate must stay within 25..=240 bpm"),
                            check: GuardrailCheck::NumericRange {
                                field: s("heart_rate"),
                                min: 25.0,
                                max: 240.0,
                            },
                        });
                        g
                    },
                },
                ui_tree: UiNode::VStack {
                    id: s("s_health_root"),
                    spacing: Some(12),
                    children: vec![
                        UiNode::Grid {
                            id: s("s_health_grid"),
                            columns: Some(ResponsiveColumns {
                                compact: 2,
                                flagship: 2,
                                foldable: 3,
                                tablet: 4,
                            }),
                            min_item_width: Some(150.0),
                            spacing: Some(10.0),
                            spans: None,
                            children: vec![
                                UiNode::Metric {
                                    id: s("s_metric_bp"),
                                    label: s("Avg Systolic"),
                                    value_key: s("systolic_avg"),
                                    unit: Some(s("mmHg")),
                                    trend_key: None,
                                },
                                UiNode::Metric {
                                    id: s("s_metric_hr"),
                                    label: s("Latest Heart Rate"),
                                    value_key: s("latest_hr_bpm"),
                                    unit: Some(s("bpm")),
                                    trend_key: None,
                                },
                            ],
                        },
                        UiNode::LineChart {
                            id: s("s_chart_bp"),
                            title: s("Systolic BP Trend"),
                            series_key: s("vitals"),
                            x_field: s("day"),
                            y_field: s("systolic"),
                            max_points: Some(30),
                        },
                        UiNode::Form {
                            id: s("s_form_vital"),
                            title: Some(s("Log Reading")),
                            submit_action_id: s("log_vital"),
                            children: vec![
                                UiNode::NumberInput {
                                    id: s("s_in_sys"),
                                    label: s("Systolic BP"),
                                    field: s("systolic"),
                                    placeholder: Some(s("120")),
                                    min: Some(50.0),
                                    max: Some(260.0),
                                    step: Some(1.0),
                                    unit: Some(s("mmHg")),
                                },
                                UiNode::NumberInput {
                                    id: s("s_in_hr"),
                                    label: s("Heart Rate"),
                                    field: s("heart_rate"),
                                    placeholder: Some(s("65")),
                                    min: Some(25.0),
                                    max: Some(240.0),
                                    step: Some(1.0),
                                    unit: Some(s("bpm")),
                                },
                                UiNode::VoicePromptButton {
                                    id: s("s_btn_voice_vital"),
                                    label: s("Voice Log Vitals"),
                                    prompt_hint: Some(s("BP 118, heart rate 62, temp 36.6 C")),
                                    action_id: s("log_vital"),
                                },
                            ],
                        },
                    ],
                },
            };

            DefaultAppScaffoldSpec {
                scaffold_id: s(id.as_str()),
                title: s("Sovereign Health & Vitals"),
                stock_ios_app: s("Apple Health"),
                stock_android_app: s("Google Fit / Health Connect"),
                stock_gap: s("Forces vendor cloud accounts for every Bluetooth thermometer/scale and lacks deterministic caregiver dose lockout math."),
                personalized_upgrade: s("Pure-Rust Bluetooth SIG GATT sensor decoding with MAC redaction, compiled lockout timers, and 1-page offline clinician packs."),
                layout_template: AppLayoutTemplate::DashboardGrid,
                accent_hex: s("#059669"),
                starting_bundle: bundle,
                pathways: vec![
                    make_pathway(
                        id,
                        "caregiving_safety_math",
                        "Caregiving Lockout Timer & Symptom Scale",
                        EvolutionPillar::PersonalizationShorthand,
                        "Adds a 1-10 symptom slider, deterministic 4-hour medication lockout countdown timer, temperature guardrail, and calm ambient backdrop.",
                        "Add a symptom tracker and a 4-hour pediatric medication spacing lockout timer",
                        &["Card", "Slider", "Timer"],
                        &["set_symptom_score", "speak_lockout_ready"],
                        &["audio_speaker"],
                        &["health_temp_bounds"],
                        &["vendor_free_ble_gatt", "clinician_1page_export"],
                    ),
                    make_pathway(
                        id,
                        "vendor_free_ble_gatt",
                        "Vendor-Free Bluetooth SIG GATT Sensor Link",
                        EvolutionPillar::HardwareFusion,
                        "Adds allowlisted BLE GATT scan & characteristic read (0x180D HR, 0x1809 Thermometer, 0x181D Scale) with MAC redaction and zero vendor accounts.",
                        "Connect my Bluetooth heart rate strap and thermometer directly without any vendor app",
                        &["Card", "Metric", "HStack", "Button"],
                        &["scan_ble_health", "read_ble_hr"],
                        &["ble_gatt"],
                        &[],
                        &["caregiving_safety_math", "clinician_1page_export"],
                    ),
                    make_pathway(
                        id,
                        "clinician_1page_export",
                        "Tabbed Visit Prep & 1-Page Clinician Pack",
                        EvolutionPillar::SovereignAirlock,
                        "Adds a Vitals/Visit-Prep tab group with a clean longitudinal table and 1-tap offline Markdown + CSV doctor handout exports.",
                        "Build a 1-page offline doctor visit summary I can export as Markdown or CSV",
                        &["Card", "TabGroup", "Table", "Markdown", "Button"],
                        &["export_vitals_md", "export_vitals_csv"],
                        &[],
                        &[],
                        &["caregiving_safety_math", "vendor_free_ble_gatt"],
                    ),
                ],
            }
        }

        // -------------------------------------------------------------------
        // 7. MESSAGES / MAIL / PHONE -> CONFIRMATION-GATED & SCAM-PROOF AIRLOCK
        // -------------------------------------------------------------------
        DefaultAppScaffoldId::CommsAirlock => {
            let bundle = MicroAppBundle {
                id: s(id.as_str()),
                title: s("Comms Airlock & Calm Drafts"),
                version: 1,
                description: s("Confirmation-gated offline message drafts that never auto-send behind your back"),
                accent_hex: Some(s("#4F46E5")),
                layout_template: Some(AppLayoutTemplate::FeedJournal),
                ambient_curve: None,
                created_by_model: s(model),
                kv_precision: s(kv),
                swl_workflow: SwlMobileWorkflow {
                    name: s("comms_airlock_v1"),
                    triggers: vec![
                        SwlTrigger::VoicePhrase {
                            phrase: s("draft reply and wait for confirmation"),
                            action_id: s("stage_draft"),
                        },
                        SwlTrigger::ButtonTap {
                            button_id: s("s_btn_voice_draft"),
                            action_id: s("stage_draft"),
                        },
                    ],
                    actions: vec![
                        SwlAction::AppendRecord {
                            id: s("stage_draft"),
                            collection: s("drafts"),
                            fields: vec![s("recipient"), s("channel"), s("body"), s("status")],
                        },
                        SwlAction::ComputeSummary {
                            id: s("count_drafts"),
                            source_collection: s("drafts"),
                            target_metric: s("draft_count"),
                            operation: SummaryOp::Count,
                        },
                    ],
                    guardrails: {
                        let mut g = base_sovereign_guardrails("comms");
                        g.push(GuardrailRule {
                            id: s("comms_recipient_required"),
                            description: s("Draft recipient must be explicitly named"),
                            check: GuardrailCheck::RequireNonEmptyField {
                                field: s("recipient"),
                            },
                        });
                        g.push(GuardrailRule {
                            id: s("comms_body_required"),
                            description: s("Draft message body must not be empty"),
                            check: GuardrailCheck::RequireNonEmptyField { field: s("body") },
                        });
                        g
                    },
                },
                ui_tree: UiNode::VStack {
                    id: s("s_comms_root"),
                    spacing: Some(12),
                    children: vec![
                        UiNode::HStack {
                            id: s("s_comms_header"),
                            spacing: Some(10),
                            wrap_on_compact: Some(true),
                            children: vec![
                                UiNode::Metric {
                                    id: s("s_metric_drafts"),
                                    label: s("Staged Drafts"),
                                    value_key: s("draft_count"),
                                    unit: Some(s("queued")),
                                    trend_key: None,
                                },
                                UiNode::VoicePromptButton {
                                    id: s("s_btn_voice_draft"),
                                    label: s("Dictate Safe Draft"),
                                    prompt_hint: Some(s("Reply to Maya: running 10 mins early")),
                                    action_id: s("stage_draft"),
                                },
                            ],
                        },
                        UiNode::Form {
                            id: s("s_form_draft"),
                            title: Some(s("Stage Outbound Reply (Never Auto-Sent)")),
                            submit_action_id: s("stage_draft"),
                            children: vec![
                                UiNode::TextInput {
                                    id: s("s_in_recip"),
                                    field_key: s("recipient"),
                                    label: s("Recipient"),
                                    placeholder: Some(s("e.g., Maya (Family)")),
                                    multiline: false,
                                },
                                UiNode::TextInput {
                                    id: s("s_in_msg_body"),
                                    field_key: s("body"),
                                    label: s("Message Draft"),
                                    placeholder: Some(s("Review carefully before handoff...")),
                                    multiline: true,
                                },
                            ],
                        },
                        UiNode::List {
                            id: s("s_list_drafts"),
                            title: Some(s("Confirmation Queue")),
                            collection_key: s("drafts"),
                            item_template: Box::new(text_node(
                                "s_item_draft",
                                "{{recipient}} [{{status}}]: {{body}}",
                                Some("body"),
                            )),
                        },
                    ],
                },
            };

            DefaultAppScaffoldSpec {
                scaffold_id: s(id.as_str()),
                title: s("Comms Airlock & Calm Drafts"),
                stock_ios_app: s("Apple Messages, Mail & Phone"),
                stock_android_app: s("Google Messages, Gmail & Phone"),
                stock_gap: s("Voice assistants mishear & auto-send; spam callers prey on relatives; infinite feeds drive doomscrolling."),
                personalized_upgrade: s("Finite Calm Digests ending 'You're caught up.', local 30s scam-caller screening, and biometric send confirmation."),
                layout_template: AppLayoutTemplate::FeedJournal,
                accent_hex: s("#4F46E5"),
                starting_bundle: bundle,
                pathways: vec![
                    make_pathway(
                        id,
                        "calm_finite_digest",
                        "Finite Calm Digest & Evening Audio Readback",
                        EvolutionPillar::PersonalizationShorthand,
                        "Adds a zero-tool quarantined Calm Digest card capped at <= 8 bullets ending 'You're caught up.' with 18:00 spoken briefing.",
                        "Give me one calm 6 PM digest that ends when I am caught up",
                        &["Card", "Markdown", "Button"],
                        &["speak_calm_digest"],
                        &["audio_speaker"],
                        &[],
                        &["scam_caller_audio_guard", "biometric_send_gate"],
                    ),
                    make_pathway(
                        id,
                        "scam_caller_audio_guard",
                        "Local 30s Scam-Caller Screen & Warning Haptics",
                        EvolutionPillar::HardwareFusion,
                        "Adds foreground on-device audio screening (0 B cloud upload), warning haptic alert, and trusted-family allowlist toggle.",
                        "Screen unknown callers locally for urgent gift-card or bank scams",
                        &["Card", "Metric", "Toggle", "Button"],
                        &["screen_call_mic", "alert_scam_haptic", "set_family_only"],
                        &["audio_mic", "haptics"],
                        &[],
                        &["calm_finite_digest", "biometric_send_gate"],
                    ),
                    make_pathway(
                        id,
                        "biometric_send_gate",
                        "Biometric Release Gate, Search & Audit Log",
                        EvolutionPillar::SovereignAirlock,
                        "Adds Face ID / BiometricPrompt gate before releasing any draft, local draft search, and JSON airlock audit export.",
                        "Require Face ID confirmation before releasing any drafted message",
                        &["Card", "SearchBar", "Button"],
                        &["biometric_approve_send", "export_comms_audit"],
                        &["biometric_hsm"],
                        &[],
                        &["calm_finite_digest", "scam_caller_audio_guard"],
                    ),
                ],
            }
        }

        // -------------------------------------------------------------------
        // 8. CALCULATOR / CONVERTER / COMPASS -> CONTEXTUAL FIELD INSTRUMENT
        // -------------------------------------------------------------------
        DefaultAppScaffoldId::FieldInstrument => {
            let bundle = MicroAppBundle {
                id: s(id.as_str()),
                title: s("Contextual Field Instrument"),
                version: 1,
                description: s("Voice-driven unit converter & engineering calculator with local reading history"),
                accent_hex: Some(s("#0284C7")),
                layout_template: Some(AppLayoutTemplate::HardwareConsole),
                ambient_curve: None,
                created_by_model: s(model),
                kv_precision: s(kv),
                swl_workflow: SwlMobileWorkflow {
                    name: s("field_instrument_v1"),
                    triggers: vec![
                        SwlTrigger::VoicePhrase {
                            phrase: s("convert 375 fahrenheit to celsius"),
                            action_id: s("log_reading"),
                        },
                        SwlTrigger::ButtonTap {
                            button_id: s("s_btn_voice_calc"),
                            action_id: s("log_reading"),
                        },
                    ],
                    actions: vec![
                        SwlAction::AppendRecord {
                            id: s("log_reading"),
                            collection: s("readings"),
                            fields: vec![s("label"), s("value"), s("unit"), s("step")],
                        },
                        SwlAction::SetStateValue {
                            id: s("set_conv_mode"),
                            key: s("conversion_mode"),
                            value_field: s("conversion_mode"),
                        },
                        SwlAction::ComputeSummary {
                            id: s("count_readings"),
                            source_collection: s("readings"),
                            target_metric: s("reading_count"),
                            operation: SummaryOp::Count,
                        },
                    ],
                    guardrails: {
                        let mut g = base_sovereign_guardrails("instrument");
                        g.push(GuardrailRule {
                            id: s("instrument_label_required"),
                            description: s("Reading label must not be empty"),
                            check: GuardrailCheck::RequireNonEmptyField { field: s("label") },
                        });
                        g
                    },
                },
                ui_tree: UiNode::VStack {
                    id: s("s_inst_root"),
                    spacing: Some(12),
                    children: vec![
                        UiNode::Grid {
                            id: s("s_inst_metrics"),
                            columns: Some(ResponsiveColumns {
                                compact: 2,
                                flagship: 2,
                                foldable: 3,
                                tablet: 4,
                            }),
                            min_item_width: Some(150.0),
                            spacing: Some(10.0),
                            spans: None,
                            children: vec![
                                UiNode::Metric {
                                    id: s("s_metric_latest"),
                                    label: s("Latest Value"),
                                    value_key: s("latest_value"),
                                    unit: Some(s("units")),
                                    trend_key: None,
                                },
                                UiNode::Metric {
                                    id: s("s_metric_readings"),
                                    label: s("Saved Readings"),
                                    value_key: s("reading_count"),
                                    unit: Some(s("logs")),
                                    trend_key: None,
                                },
                            ],
                        },
                        UiNode::SegmentedControl {
                            id: s("s_seg_units"),
                            label: s("Unit Mode"),
                            field: s("conversion_mode"),
                            options: vec![s("F to C"), s("oz to g"), s("ft to m")],
                            selected: Some(s("F to C")),
                            action_id: Some(s("set_conv_mode")),
                        },
                        UiNode::Form {
                            id: s("s_form_reading"),
                            title: Some(s("Contextual Convert & Log")),
                            submit_action_id: s("log_reading"),
                            children: vec![
                                UiNode::TextInput {
                                    id: s("s_in_read_label"),
                                    field_key: s("label"),
                                    label: s("Measurement Label"),
                                    placeholder: Some(s("e.g., Oven 375 F -> C")),
                                    multiline: false,
                                },
                                UiNode::NumberInput {
                                    id: s("s_in_read_val"),
                                    label: s("Value"),
                                    field: s("value"),
                                    placeholder: Some(s("190.6")),
                                    min: Some(-10000.0),
                                    max: Some(1000000.0),
                                    step: Some(0.1),
                                    unit: None,
                                },
                                UiNode::VoicePromptButton {
                                    id: s("s_btn_voice_calc"),
                                    label: s("Voice Convert"),
                                    prompt_hint: Some(s("375 F to C and scale 4 to 6 servings")),
                                    action_id: s("log_reading"),
                                },
                            ],
                        },
                        UiNode::List {
                            id: s("s_list_readings"),
                            title: Some(s("Measurement History")),
                            collection_key: s("readings"),
                            item_template: Box::new(text_node(
                                "s_item_reading",
                                "{{label}}: {{value}} {{unit}}",
                                Some("body"),
                            )),
                        },
                    ],
                },
            };

            DefaultAppScaffoldSpec {
                scaffold_id: s(id.as_str()),
                title: s("Contextual Field Instrument"),
                stock_ios_app: s("Apple Calculator, Compass & Measure"),
                stock_android_app: s("Google Calculator & Sensor Utilities"),
                stock_gap: s("Four isolated single-purpose utilities with zero memory, recipe scaling, or sensor logging."),
                personalized_upgrade: s("Unified voice converter + recipe/job scaler + barometer, inclinometer, vibration RMS, and satellite GNSS logger."),
                layout_template: AppLayoutTemplate::HardwareConsole,
                accent_hex: s("#0284C7"),
                starting_bundle: bundle,
                pathways: vec![
                    make_pathway(
                        id,
                        "recipe_job_presets",
                        "Recipe / Job Multiplier & Spoken Readout",
                        EvolutionPillar::PersonalizationShorthand,
                        "Adds a tactile scaling slider (0.25x–10x), saved conversion table, hands-free TTS readout, and volatile swing ambient backdrop.",
                        "Add a recipe scaling slider and read results aloud while my hands are busy",
                        &["Card", "Slider", "Table", "Button"],
                        &["set_scale_factor", "speak_reading"],
                        &["audio_speaker"],
                        &[],
                        &["imu_baro_gnss_suite", "field_inspection_bundle"],
                    ),
                    make_pathway(
                        id,
                        "imu_baro_gnss_suite",
                        "Barometer, IMU Inclinometer & Pure-Satellite GNSS",
                        EvolutionPillar::HardwareFusion,
                        "Adds live IMU/barometer sampling, offline GNSS elevation fix, and a native 120 Hz reading trend chart.",
                        "Add barometer elevation, inclinometer tilt, and offline GPS fixes",
                        &["Card", "HStack", "Button", "LineChart"],
                        &["sample_imu_baro", "read_gnss_fix"],
                        &["imu_motion", "local_gnss"],
                        &[],
                        &["recipe_job_presets", "field_inspection_bundle"],
                    ),
                    make_pathway(
                        id,
                        "field_inspection_bundle",
                        "Calibration Checklist & Signed CSV Telemetry Export",
                        EvolutionPillar::SovereignAirlock,
                        "Adds a pre-measurement calibration checklist, tolerance range guardrail, and offline CSV telemetry export.",
                        "Add a calibration checklist and export engineering logs to CSV",
                        &["Card", "Checklist", "Button"],
                        &["toggle_cal_step", "export_readings_csv"],
                        &[],
                        &["instrument_tolerance_range"],
                        &["recipe_job_presets", "imu_baro_gnss_suite"],
                    ),
                ],
            }
        }

        // -------------------------------------------------------------------
        // 9. FILES / WALLET / MEDICAL ID -> OUTBOUND DLP + PQ RECOVERY
        // -------------------------------------------------------------------
        DefaultAppScaffoldId::VaultDlp => {
            let bundle = MicroAppBundle {
                id: s(id.as_str()),
                title: s("Sovereign Vault & Medical ID"),
                version: 1,
                description: s("Offline AES-256-GCM emergency ID and critical records with zero cloud key escrow"),
                accent_hex: Some(s("#B45309")),
                layout_template: Some(AppLayoutTemplate::MasterDetailSplit),
                ambient_curve: None,
                created_by_model: s(model),
                kv_precision: s(kv),
                swl_workflow: SwlMobileWorkflow {
                    name: s("vault_dlp_v1"),
                    triggers: vec![
                        SwlTrigger::VoicePhrase {
                            phrase: s("open emergency medical id"),
                            action_id: s("add_vault_item"),
                        },
                        SwlTrigger::ButtonTap {
                            button_id: s("s_btn_voice_vault"),
                            action_id: s("add_vault_item"),
                        },
                    ],
                    actions: vec![
                        SwlAction::AppendRecord {
                            id: s("add_vault_item"),
                            collection: s("vault_items"),
                            fields: vec![s("label"), s("kind"), s("summary"), s("verified")],
                        },
                        SwlAction::ComputeSummary {
                            id: s("count_vault_items"),
                            source_collection: s("vault_items"),
                            target_metric: s("vault_item_count"),
                            operation: SummaryOp::Count,
                        },
                    ],
                    guardrails: {
                        let mut g = base_sovereign_guardrails("vault_dlp");
                        g.push(GuardrailRule {
                            id: s("vault_label_required"),
                            description: s("Vault entry label must not be empty"),
                            check: GuardrailCheck::RequireNonEmptyField { field: s("label") },
                        });
                        g
                    },
                },
                ui_tree: UiNode::VStack {
                    id: s("s_vault_root"),
                    spacing: Some(12),
                    children: vec![
                        UiNode::Card {
                            id: s("s_card_ice"),
                            title: s("Offline Emergency Medical ID"),
                            subtitle: Some(s("Available with zero signal & zero cloud escrow")),
                            children: vec![
                                text_node(
                                    "s_txt_ice",
                                    "Blood Type: O+ | Allergy: Penicillin | ICE: +1-555-0199",
                                    Some("headline"),
                                ),
                                UiNode::Metric {
                                    id: s("s_metric_vault_items"),
                                    label: s("Protected Records"),
                                    value_key: s("vault_item_count"),
                                    unit: Some(s("sealed")),
                                    trend_key: None,
                                },
                            ],
                        },
                        UiNode::Form {
                            id: s("s_form_vault"),
                            title: Some(s("Seal Critical Record")),
                            submit_action_id: s("add_vault_item"),
                            children: vec![
                                UiNode::TextInput {
                                    id: s("s_in_v_label"),
                                    field_key: s("label"),
                                    label: s("Record Name"),
                                    placeholder: Some(s("e.g., Travel Insurance Policy")),
                                    multiline: false,
                                },
                                UiNode::TextInput {
                                    id: s("s_in_v_summary"),
                                    field_key: s("summary"),
                                    label: s("Summary"),
                                    placeholder: Some(s("Offline details sealed in AES-256-GCM")),
                                    multiline: true,
                                },
                                UiNode::VoicePromptButton {
                                    id: s("s_btn_voice_vault"),
                                    label: s("Voice Seal Entry"),
                                    prompt_hint: Some(s("Save passport renewal reminder")),
                                    action_id: s("add_vault_item"),
                                },
                            ],
                        },
                        UiNode::List {
                            id: s("s_list_vault"),
                            title: Some(s("Sealed Vault Entries")),
                            collection_key: s("vault_items"),
                            item_template: Box::new(text_node(
                                "s_item_vault",
                                "{{label}} [{{kind}}] — {{summary}}",
                                Some("body"),
                            )),
                        },
                    ],
                },
            };

            DefaultAppScaffoldSpec {
                scaffold_id: s(id.as_str()),
                title: s("Sovereign Vault & Medical ID"),
                stock_ios_app: s("Apple Files, Wallet & Medical ID"),
                stock_android_app: s("Google Files, Wallet & Personal Safety"),
                stock_gap: s("Cloud-escrowed keys, accidental API token/PHI paste leaks into chats, and brittle offline emergency access."),
                personalized_upgrade: s("Hardware biometric/TEE vault lock, NFC ICE bracelet writer, automatic outbound DLP, and ML-KEM-768/ML-DSA-65 paper recovery."),
                layout_template: AppLayoutTemplate::MasterDetailSplit,
                accent_hex: s("#B45309"),
                starting_bundle: bundle,
                pathways: vec![
                    make_pathway(
                        id,
                        "quick_access_medical_id",
                        "Tabbed Emergency ID, Instant Search & Spoken ICE",
                        EvolutionPillar::PersonalizationShorthand,
                        "Splits Emergency ID and Vault Items into fast tabs with instant local search and 1-tap spoken allergy/ICE readback.",
                        "Organize my Medical ID and vault items into tabs with spoken allergy readback",
                        &["Card", "TabGroup", "SearchBar", "Button"],
                        &["speak_ice_card"],
                        &["audio_speaker"],
                        &[],
                        &["hardware_biometric_nfc", "outbound_dlp_pq_recovery"],
                    ),
                    make_pathway(
                        id,
                        "hardware_biometric_nfc",
                        "Hardware Biometric Gate & NFC ICE Tag Writer",
                        EvolutionPillar::HardwareFusion,
                        "Adds Secure Enclave / StrongBox biometric unlock challenge, foreground NDEF text ICE tag writer, and success haptic pulse.",
                        "Lock vault actions behind Face ID and write my emergency ID onto an NFC tag",
                        &["Card", "HStack", "Button"],
                        &["biometric_unlock_vault", "write_nfc_ice_tag", "haptic_vault_ok"],
                        &["biometric_hsm", "nfc_ndef", "haptics"],
                        &[],
                        &["quick_access_medical_id", "outbound_dlp_pq_recovery"],
                    ),
                    make_pathway(
                        id,
                        "outbound_dlp_pq_recovery",
                        "Outbound DLP Shield & PQ Paper Recovery Drill",
                        EvolutionPillar::SovereignAirlock,
                        "Adds strict outbound DLP block toggle (seeds/tokens/PHI), ML-KEM-768/ML-DSA-65 recovery verification checklist, and redacted Markdown export.",
                        "Enable strict outbound DLP blocking and track my post-quantum paper recovery kit",
                        &["Card", "Toggle", "Checklist", "Button"],
                        &["set_dlp_strict", "toggle_pq_verified", "export_redacted_md"],
                        &[],
                        &[],
                        &["quick_access_medical_id", "hardware_biometric_nfc"],
                    ),
                ],
            }
        }

        // -------------------------------------------------------------------
        // 10. SETTINGS & PRIVACY DASHBOARD -> HONEST AIR-GAP PROOF & KILL-SWITCH
        // -------------------------------------------------------------------
        DefaultAppScaffoldId::PrivacyConsole => {
            let bundle = MicroAppBundle {
                id: s(id.as_str()),
                title: s("Privacy Ledger & Air-Gap Console"),
                version: 1,
                description: s("Honest live accounting of 0 B cloud egress, active KV precision, and foreground hardware grants"),
                accent_hex: Some(s("#0D9488")),
                layout_template: Some(AppLayoutTemplate::DashboardGrid),
                ambient_curve: None,
                created_by_model: s(model),
                kv_precision: s(kv),
                swl_workflow: SwlMobileWorkflow {
                    name: s("privacy_console_v1"),
                    triggers: vec![
                        SwlTrigger::VoicePhrase {
                            phrase: s("check my privacy ledger"),
                            action_id: s("speak_privacy_status"),
                        },
                        SwlTrigger::ButtonTap {
                            button_id: s("s_btn_voice_priv"),
                            action_id: s("speak_privacy_status"),
                        },
                    ],
                    actions: vec![
                        SwlAction::SpeakText {
                            id: s("speak_privacy_status"),
                            template: s("Air-gap verified. Cloud egress is {{cloud_bytes_sent}} bytes. Active KV cache is {{active_kv_mode}}."),
                        },
                        SwlAction::ComputeSummary {
                            id: s("count_audits"),
                            source_collection: s("audit_events"),
                            target_metric: s("audit_interface_count"),
                            operation: SummaryOp::Count,
                        },
                    ],
                    guardrails: base_sovereign_guardrails("privacy"),
                },
                ui_tree: UiNode::VStack {
                    id: s("s_priv_root"),
                    spacing: Some(12),
                    children: vec![
                        UiNode::Grid {
                            id: s("s_priv_grid"),
                            columns: Some(ResponsiveColumns {
                                compact: 2,
                                flagship: 2,
                                foldable: 3,
                                tablet: 4,
                            }),
                            min_item_width: Some(150.0),
                            spacing: Some(10.0),
                            spans: None,
                            children: vec![
                                UiNode::Metric {
                                    id: s("s_metric_cloud_bytes"),
                                    label: s("Cloud Egress"),
                                    value_key: s("cloud_bytes_sent"),
                                    unit: Some(s("B")),
                                    trend_key: None,
                                },
                                UiNode::Metric {
                                    id: s("s_metric_kv"),
                                    label: s("Active KV Cache"),
                                    value_key: s("active_kv_mode"),
                                    unit: None,
                                    trend_key: None,
                                },
                            ],
                        },
                        UiNode::Table {
                            id: s("s_table_audit"),
                            title: Some(s("Zero-PII Hardware Audit Ledger")),
                            collection_key: s("audit_events"),
                            columns: vec![
                                TableColumn {
                                    key: s("interface"),
                                    label: s("Interface"),
                                },
                                TableColumn {
                                    key: s("grants"),
                                    label: s("Grants"),
                                },
                                TableColumn {
                                    key: s("posture"),
                                    label: s("Posture"),
                                },
                            ],
                        },
                        UiNode::VoicePromptButton {
                            id: s("s_btn_voice_priv"),
                            label: s("Read Privacy Proof Aloud"),
                            prompt_hint: Some(s("Check my privacy ledger")),
                            action_id: s("speak_privacy_status"),
                        },
                    ],
                },
            };

            DefaultAppScaffoldSpec {
                scaffold_id: s(id.as_str()),
                title: s("Privacy Ledger & Air-Gap Console"),
                stock_ios_app: s("iOS Settings & App Privacy Report"),
                stock_android_app: s("Android Settings & Privacy Dashboard"),
                stock_gap: s("Opaque background permissions buried 5 menus deep with zero verifiable byte counter or live model telemetry."),
                personalized_upgrade: s("1-tap air-gap proof (0 B cloud), interactive KV/RAM tuner, live HAL inventory probe, and biometric panic kill-switch."),
                layout_template: AppLayoutTemplate::DashboardGrid,
                accent_hex: s("#0D9488"),
                starting_bundle: bundle,
                pathways: vec![
                    make_pathway(
                        id,
                        "adaptive_ram_kv_tuner",
                        "Adaptive KV Precision & RAM Headroom Tuner",
                        EvolutionPillar::PersonalizationShorthand,
                        "Adds live KV precision preset picker (Q8_0 / RotatedQ4_0 / GsqQ4_0 / TurboQuantK3V2), RAM headroom progress bar, and quiet flat ambient backdrop.",
                        "Let me tune KV cache compression and watch my live RAM budget",
                        &["Card", "SegmentedControl", "ProgressBar"],
                        &["set_kv_preset"],
                        &[],
                        &[],
                        &["live_hal_telemetry_probe", "one_tap_airgap_killswitch"],
                    ),
                    make_pathway(
                        id,
                        "live_hal_telemetry_probe",
                        "Live Hardware Inventory Probe & Grant Chart",
                        EvolutionPillar::HardwareFusion,
                        "Adds on-demand system telemetry + HAL inventory probe actions and a 120 Hz per-interface grant bar chart.",
                        "Probe my live hardware sensors and graph foreground permission grants",
                        &["Card", "HStack", "Button", "BarChart"],
                        &["probe_hal_inventory", "read_sys_telemetry"],
                        &["system_telemetry"],
                        &[],
                        &["adaptive_ram_kv_tuner", "one_tap_airgap_killswitch"],
                    ),
                    make_pathway(
                        id,
                        "one_tap_airgap_killswitch",
                        "Biometric Panic Kill-Switch & Proof Export",
                        EvolutionPillar::SovereignAirlock,
                        "Adds a hardware biometric confirmation gate, destructive 1-tap revoke-all posture switch, and signed JSON air-gap compliance proof export.",
                        "Add a single panic kill-switch and exportable JSON proof of 0-byte cloud egress",
                        &["Card", "Button"],
                        &["biometric_confirm_panic", "set_panic_posture", "export_privacy_proof"],
                        &["biometric_hsm"],
                        &[],
                        &["adaptive_ram_kv_tuner", "live_hal_telemetry_probe"],
                    ),
                ],
            }
        }
    }
}

fn build_pathway_patch(
    scaffold_id: DefaultAppScaffoldId,
    pathway_id: &str,
) -> Result<PathwayPatch, DefaultAppScaffoldError> {
    let card_id = format!("{PATHWAY_CARD_ID_PREFIX}{pathway_id}");
    let patch = match (scaffold_id, pathway_id) {
        // ---- 1. Clock Routines ----
        (DefaultAppScaffoldId::ClockRoutines, "chained_routines") => PathwayPatch {
            card_node: UiNode::Card {
                id: card_id,
                title: s("My Usual Chained Presets"),
                subtitle: Some(s("Pathway A: Personalization & Shorthand")),
                children: vec![
                    UiNode::SegmentedControl {
                        id: s("pa_clk_preset"),
                        label: s("Preset Chain"),
                        field: s("active_routine"),
                        options: vec![
                            s("Pasta"),
                            s("Sourdough"),
                            s("Intervals"),
                        ],
                        selected: Some(s("Pasta")),
                        action_id: Some(s("select_preset_chain")),
                    },
                    UiNode::ProgressBar {
                        id: s("pa_clk_goal"),
                        label: s("Weekly Routine Streak"),
                        value_key: s("completed_streak"),
                        goal: 7.0,
                        unit: Some(s("days")),
                        accent_hex: Some(s("#059669")),
                    },
                    UiNode::Timer {
                        id: s("pa_clk_followup"),
                        label: s("Garlic Bread Finish"),
                        duration_seconds: 240,
                        on_complete_action_id: Some(s("announce_done")),
                    },
                ],
            },
            actions: vec![
                SwlAction::SetStateValue {
                    id: s("select_preset_chain"),
                    key: s("active_routine"),
                    value_field: s("active_routine"),
                },
                SwlAction::ComputeSummary {
                    id: s("routine_goal_pct"),
                    source_collection: s("routines"),
                    target_metric: s("routine_goal_percent"),
                    operation: SummaryOp::PercentOfGoal { goal: 60.0 },
                },
            ],
            triggers: vec![SwlTrigger::DailyReminder {
                hour: 7,
                minute: 30,
                label: s("Morning routine chain ready"),
                action_id: s("announce_done"),
            }],
            guardrails: vec![],
            accent_hex_override: None,
            ambient_curve_override: AmbientCurveBackdrop::from_series(
                &[1.0, 2.0, 3.0, 4.0, 5.0, 6.0],
                Some(s("routine_streak")),
                Some(s("7d")),
            ),
        },
        (DefaultAppScaffoldId::ClockRoutines, "night_haptics_imu") => PathwayPatch {
            card_node: UiNode::Card {
                id: card_id,
                title: s("Night Haptics & Flip-to-Snooze"),
                subtitle: Some(s("Pathway B: Hardware Peripheral Fusion")),
                children: vec![
                    UiNode::Slider {
                        id: s("pb_clk_intensity"),
                        label: s("Night Haptic Intensity"),
                        field: s("haptic_intensity"),
                        min: 0.1,
                        max: 1.0,
                        step: 0.1,
                        value: 0.4,
                        unit: Some(s("x")),
                        action_id: None,
                    },
                    UiNode::HStack {
                        id: s("pb_clk_row"),
                        spacing: Some(8),
                        wrap_on_compact: Some(true),
                        children: vec![
                            button_node(
                                "pb_clk_btn_hap",
                                "Test Night Pulse",
                                "pulse_night_haptic",
                                Some("primary"),
                            ),
                            button_node(
                                "pb_clk_btn_imu",
                                "Check Flip IMU",
                                "read_flip_imu",
                                Some("secondary"),
                            ),
                        ],
                    },
                ],
            },
            actions: vec![
                SwlAction::InvokePeripheral {
                    id: s("pulse_night_haptic"),
                    interface: s("haptics"),
                    command: s("trigger_haptic"),
                    payload_json: s(r#"{"pattern":"gentle_tap","intensity":0.4,"duration_ms":90}"#),
                    target_state_key: Some(s("last_haptic")),
                },
                SwlAction::InvokePeripheral {
                    id: s("read_flip_imu"),
                    interface: s("imu_motion"),
                    command: s("read_imu"),
                    payload_json: s(r#"{"include_barometer":false,"include_magnetometer":false}"#),
                    target_state_key: Some(s("last_imu")),
                },
            ],
            triggers: vec![SwlTrigger::ButtonTap {
                button_id: s("pb_clk_btn_hap"),
                action_id: s("pulse_night_haptic"),
            }],
            guardrails: vec![],
            accent_hex_override: None,
            ambient_curve_override: None,
        },
        (DefaultAppScaffoldId::ClockRoutines, "caregiver_oled_quiet") => PathwayPatch {
            card_node: UiNode::Card {
                id: card_id,
                title: s("Quiet Hours & Offline Schedule Export"),
                subtitle: Some(s("Pathway C: Calm Airlock & Handoff")),
                children: vec![
                    UiNode::Toggle {
                        id: s("pc_clk_quiet"),
                        field_key: s("quiet_hours"),
                        label: s("Quiet Hours (Spoken Whisper Only)"),
                        default_value: true,
                    },
                    UiNode::HStack {
                        id: s("pc_clk_row"),
                        spacing: Some(8),
                        wrap_on_compact: Some(true),
                        children: vec![
                            button_node(
                                "pc_clk_btn_quiet",
                                "Apply Quiet Posture",
                                "set_quiet_hours",
                                Some("secondary"),
                            ),
                            button_node(
                                "pc_clk_btn_exp",
                                "Export Schedule (MD)",
                                "export_routine_md",
                                Some("primary"),
                            ),
                        ],
                    },
                ],
            },
            actions: vec![
                SwlAction::SetStateValue {
                    id: s("set_quiet_hours"),
                    key: s("quiet_hours"),
                    value_field: s("quiet_hours"),
                },
                SwlAction::ExportLocalFile {
                    id: s("export_routine_md"),
                    collection: s("routines"),
                    format: ExportFormat::Markdown,
                },
            ],
            triggers: vec![SwlTrigger::ButtonTap {
                button_id: s("pc_clk_btn_exp"),
                action_id: s("export_routine_md"),
            }],
            guardrails: vec![],
            accent_hex_override: Some(s("#1E3A8A")),
            ambient_curve_override: None,
        },

        // ---- 2. Notes Vault ----
        (DefaultAppScaffoldId::NotesVault, "self_structuring_router") => PathwayPatch {
            card_node: UiNode::Card {
                id: card_id,
                title: s("Self-Structuring Entity Router"),
                subtitle: Some(s("Pathway A: Personalization & Shorthand")),
                children: vec![
                    UiNode::SegmentedControl {
                        id: s("pa_note_dest"),
                        label: s("Auto-Route Destination"),
                        field: s("category"),
                        options: vec![s("Budget"), s("Calendar"), s("Errands")],
                        selected: Some(s("Budget")),
                        action_id: Some(s("set_note_route")),
                    },
                    UiNode::NumberInput {
                        id: s("pa_note_amt"),
                        label: s("Extracted Amount"),
                        field: s("amount"),
                        placeholder: Some(s("240")),
                        min: Some(0.0),
                        max: Some(1000000.0),
                        step: Some(1.0),
                        unit: Some(s("EUR")),
                    },
                    UiNode::DatePicker {
                        id: s("pa_note_due"),
                        label: s("Follow-Up Date"),
                        field: s("follow_up_date"),
                        include_time: false,
                    },
                ],
            },
            actions: vec![
                SwlAction::SetStateValue {
                    id: s("set_note_route"),
                    key: s("active_route"),
                    value_field: s("category"),
                },
                SwlAction::ComputeSummary {
                    id: s("sum_note_amounts"),
                    source_collection: s("notes"),
                    target_metric: s("notes_total_amount"),
                    operation: SummaryOp::Sum,
                },
            ],
            triggers: vec![],
            guardrails: vec![],
            accent_hex_override: None,
            ambient_curve_override: Some(AmbientCurveBackdrop {
                normalized_points: vec![0.48, 0.50, 0.49, 0.51, 0.50],
                polarity: CurvePolarity::Flat,
                intensity: 0.08,
                observed_subject: Some(s("notes_cadence")),
                window_label: Some(s("7d")),
            }),
        },
        (DefaultAppScaffoldId::NotesVault, "whiteboard_ocr_attach") => PathwayPatch {
            card_node: UiNode::Card {
                id: card_id,
                title: s("Offline Whiteboard & Slide OCR"),
                subtitle: Some(s("Pathway B: Hardware Peripheral Fusion")),
                children: vec![UiNode::HStack {
                    id: s("pb_note_row"),
                    spacing: Some(8),
                    wrap_on_compact: Some(true),
                    children: vec![
                        button_node(
                            "pb_note_ocr",
                            "Local Document OCR",
                            "scan_note_ocr",
                            Some("primary"),
                        ),
                        button_node(
                            "pb_note_hap",
                            "Confirm Haptic",
                            "haptic_note_saved",
                            Some("secondary"),
                        ),
                    ],
                }],
            },
            actions: vec![
                SwlAction::InvokePeripheral {
                    id: s("scan_note_ocr"),
                    interface: s("camera_optical"),
                    command: s("camera_local_capture"),
                    payload_json: s(r#"{"mode":"document_ocr"}"#),
                    target_state_key: Some(s("last_ocr_text")),
                },
                SwlAction::InvokePeripheral {
                    id: s("haptic_note_saved"),
                    interface: s("haptics"),
                    command: s("trigger_haptic"),
                    payload_json: s(r#"{"pattern":"click","intensity":0.5,"duration_ms":50}"#),
                    target_state_key: None,
                },
            ],
            triggers: vec![SwlTrigger::ButtonTap {
                button_id: s("pb_note_ocr"),
                action_id: s("scan_note_ocr"),
            }],
            guardrails: vec![],
            accent_hex_override: None,
            ambient_curve_override: None,
        },
        (DefaultAppScaffoldId::NotesVault, "burnable_zeroize_vault") => PathwayPatch {
            card_node: UiNode::Card {
                id: card_id,
                title: s("Burnable Zeroize & Local Export"),
                subtitle: Some(s("Pathway C: Sovereign Airlock")),
                children: vec![
                    UiNode::Markdown {
                        id: s("pc_note_md"),
                        content: s("**Burnable Guarantee:** Shredded notes never leave RAM or touch any cloud backup."),
                    },
                    UiNode::HStack {
                        id: s("pc_note_row"),
                        spacing: Some(8),
                        wrap_on_compact: Some(true),
                        children: vec![
                            button_node(
                                "pc_note_burn",
                                "Burn Selected Note",
                                "burn_note_record",
                                Some("destructive"),
                            ),
                            button_node(
                                "pc_note_exp",
                                "Export Vault (MD)",
                                "export_notes_md",
                                Some("secondary"),
                            ),
                        ],
                    },
                ],
            },
            actions: vec![
                SwlAction::DeleteRecord {
                    id: s("burn_note_record"),
                    collection: s("notes"),
                    key_field: s("id"),
                },
                SwlAction::ExportLocalFile {
                    id: s("export_notes_md"),
                    collection: s("notes"),
                    format: ExportFormat::Markdown,
                },
            ],
            triggers: vec![SwlTrigger::ButtonTap {
                button_id: s("pc_note_burn"),
                action_id: s("burn_note_record"),
            }],
            guardrails: vec![GuardrailRule {
                id: s("notes_body_max_len"),
                description: s("Keep single note body under 4000 characters"),
                check: GuardrailCheck::MaxFieldLength {
                    field: s("body"),
                    max_chars: 4000,
                },
            }],
            accent_hex_override: None,
            ambient_curve_override: None,
        },

        // ---- 3. Reminders & NFC ----
        (DefaultAppScaffoldId::RemindersNfc, "locale_habit_streaks") => PathwayPatch {
            card_node: UiNode::Card {
                id: card_id,
                title: s("Daily Habit Progress & Priority"),
                subtitle: Some(s("Pathway A: Personalization & Shorthand")),
                children: vec![
                    UiNode::ProgressBar {
                        id: s("pa_rem_prog"),
                        label: s("Daily Completion Target"),
                        value_key: s("completed_today"),
                        goal: 5.0,
                        unit: Some(s("tasks")),
                        accent_hex: Some(s("#7C3AED")),
                    },
                    UiNode::SegmentedControl {
                        id: s("pa_rem_prio"),
                        label: s("Focus Filter"),
                        field: s("priority_filter"),
                        options: vec![s("All"), s("Today"), s("Pantry")],
                        selected: Some(s("Today")),
                        action_id: Some(s("set_task_priority")),
                    },
                ],
            },
            actions: vec![
                SwlAction::SetStateValue {
                    id: s("set_task_priority"),
                    key: s("priority_filter"),
                    value_field: s("priority_filter"),
                },
                SwlAction::ComputeSummary {
                    id: s("task_streak"),
                    source_collection: s("tasks"),
                    target_metric: s("task_streak_days"),
                    operation: SummaryOp::Streak,
                },
            ],
            triggers: vec![SwlTrigger::DailyReminder {
                hour: 20,
                minute: 0,
                label: s("Evening pill & pantry checklist check-in"),
                action_id: s("count_tasks"),
            }],
            guardrails: vec![],
            accent_hex_override: None,
            ambient_curve_override: AmbientCurveBackdrop::from_series(
                &[2.0, 3.0, 4.0, 4.0, 5.0],
                Some(s("checklist_momentum")),
                Some(s("7d")),
            ),
        },
        (DefaultAppScaffoldId::RemindersNfc, "nfc_qr_physical_tap") => PathwayPatch {
            card_node: UiNode::Card {
                id: card_id,
                title: s("Physical NFC & QR Sticker Check-Off"),
                subtitle: Some(s("Pathway B: Hardware Peripheral Fusion")),
                children: vec![UiNode::HStack {
                    id: s("pb_rem_row"),
                    spacing: Some(8),
                    wrap_on_compact: Some(true),
                    children: vec![
                        button_node(
                            "pb_rem_nfc",
                            "Tap NFC Sticker",
                            "tap_nfc_sticker",
                            Some("primary"),
                        ),
                        button_node(
                            "pb_rem_qr",
                            "Scan Pantry QR",
                            "scan_bin_qr",
                            Some("secondary"),
                        ),
                        button_node(
                            "pb_rem_hap",
                            "Confirm Pulse",
                            "pulse_task_done",
                            Some("secondary"),
                        ),
                    ],
                }],
            },
            actions: vec![
                SwlAction::InvokePeripheral {
                    id: s("tap_nfc_sticker"),
                    interface: s("nfc_ndef"),
                    command: s("nfc_read_tag"),
                    payload_json: s(r#"{"timeout_ms":5000}"#),
                    target_state_key: Some(s("last_nfc_tag")),
                },
                SwlAction::InvokePeripheral {
                    id: s("scan_bin_qr"),
                    interface: s("camera_optical"),
                    command: s("camera_local_capture"),
                    payload_json: s(r#"{"mode":"qr_barcode"}"#),
                    target_state_key: Some(s("last_bin_qr")),
                },
                SwlAction::InvokePeripheral {
                    id: s("pulse_task_done"),
                    interface: s("haptics"),
                    command: s("trigger_haptic"),
                    payload_json: s(r#"{"pattern":"success_pulse","intensity":0.7,"duration_ms":100}"#),
                    target_state_key: None,
                },
            ],
            triggers: vec![SwlTrigger::ButtonTap {
                button_id: s("pb_rem_nfc"),
                action_id: s("tap_nfc_sticker"),
            }],
            guardrails: vec![],
            accent_hex_override: None,
            ambient_curve_override: None,
        },
        (DefaultAppScaffoldId::RemindersNfc, "family_handoff_pack") => PathwayPatch {
            card_node: UiNode::Card {
                id: card_id,
                title: s("Zone Audit & Family CSV Handoff"),
                subtitle: Some(s("Pathway C: Sovereign Airlock")),
                children: vec![
                    UiNode::SearchBar {
                        id: s("pc_rem_search"),
                        placeholder: s("Filter by zone or item..."),
                        target_collection: s("tasks"),
                        filter_fields: vec![s("title"), s("zone")],
                    },
                    UiNode::Table {
                        id: s("pc_rem_table"),
                        title: Some(s("Zone Completion Log")),
                        collection_key: s("tasks"),
                        columns: vec![
                            TableColumn {
                                key: s("title"),
                                label: s("Item"),
                            },
                            TableColumn {
                                key: s("zone"),
                                label: s("Zone"),
                            },
                            TableColumn {
                                key: s("done"),
                                label: s("Done"),
                            },
                        ],
                    },
                    button_node(
                        "pc_rem_export",
                        "Export Family Handoff (CSV)",
                        "export_tasks_csv",
                        Some("primary"),
                    ),
                ],
            },
            actions: vec![SwlAction::ExportLocalFile {
                id: s("export_tasks_csv"),
                collection: s("tasks"),
                format: ExportFormat::Csv,
            }],
            triggers: vec![SwlTrigger::ButtonTap {
                button_id: s("pc_rem_export"),
                action_id: s("export_tasks_csv"),
            }],
            guardrails: vec![GuardrailRule {
                id: s("tasks_max_records"),
                description: s("Keep active task list bounded to 1000 items"),
                check: GuardrailCheck::MaxRecordsPerCollection {
                    collection: s("tasks"),
                    max_records: 1000,
                },
            }],
            accent_hex_override: None,
            ambient_curve_override: None,
        },

        // ---- 4. Calendar Dossier ----
        (DefaultAppScaffoldId::CalendarDossier, "spoken_pre_meeting_brief") => PathwayPatch {
            card_node: UiNode::Card {
                id: card_id,
                title: s("Private 3-Bullet Pre-Meeting Dossier"),
                subtitle: Some(s("Pathway A: Personalization & Shorthand")),
                children: vec![
                    UiNode::Markdown {
                        id: s("pa_cal_md"),
                        content: s("- **14:00 Cardiology:** Bring 14-day BP trend (avg 121/78 mmHg)\n- **16:30 Nordic ColdChain:** Confirm 0 B cloud egress + PQ backup\n- **Focus:** Keep 15-min decompression gap between visits"),
                    },
                    button_node(
                        "pa_cal_speak",
                        "Speak Calm Pre-Meeting Brief",
                        "speak_meeting_brief",
                        Some("primary"),
                    ),
                ],
            },
            actions: vec![SwlAction::SpeakText {
                id: s("speak_meeting_brief"),
                template: s("You have {{upcoming_count}} upcoming visits today. Next up: Cardiology at 14:00 with your 14-day blood pressure trend ready."),
            }],
            triggers: vec![
                SwlTrigger::ButtonTap {
                    button_id: s("pa_cal_speak"),
                    action_id: s("speak_meeting_brief"),
                },
                SwlTrigger::DailyReminder {
                    hour: 8,
                    minute: 0,
                    label: s("Morning private dossier ready"),
                    action_id: s("speak_meeting_brief"),
                },
            ],
            guardrails: vec![],
            accent_hex_override: None,
            ambient_curve_override: None,
        },
        (DefaultAppScaffoldId::CalendarDossier, "gnss_transit_checkin") => PathwayPatch {
            card_node: UiNode::Card {
                id: card_id,
                title: s("Satellite Arrival Check-In & Pace Timer"),
                subtitle: Some(s("Pathway B: Hardware Peripheral Fusion")),
                children: vec![
                    UiNode::Timer {
                        id: s("pb_cal_timer"),
                        label: s("Meeting Pace Buffer"),
                        duration_seconds: 1500,
                        on_complete_action_id: Some(s("pulse_wrapup_haptic")),
                    },
                    UiNode::HStack {
                        id: s("pb_cal_row"),
                        spacing: Some(8),
                        wrap_on_compact: Some(true),
                        children: vec![
                            button_node(
                                "pb_cal_gnss",
                                "Stamp Local GNSS Arrival",
                                "stamp_gnss_arrival",
                                Some("primary"),
                            ),
                            button_node(
                                "pb_cal_hap",
                                "Silent 5-Min Tap",
                                "pulse_wrapup_haptic",
                                Some("secondary"),
                            ),
                        ],
                    },
                ],
            },
            actions: vec![
                SwlAction::InvokePeripheral {
                    id: s("stamp_gnss_arrival"),
                    interface: s("local_gnss"),
                    command: s("read_local_gnss"),
                    payload_json: s(r#"{"accuracy":"balanced"}"#),
                    target_state_key: Some(s("last_arrival_gnss")),
                },
                SwlAction::InvokePeripheral {
                    id: s("pulse_wrapup_haptic"),
                    interface: s("haptics"),
                    command: s("trigger_haptic"),
                    payload_json: s(r#"{"pattern":"double_click","intensity":0.6,"duration_ms":110}"#),
                    target_state_key: None,
                },
            ],
            triggers: vec![SwlTrigger::ButtonTap {
                button_id: s("pb_cal_gnss"),
                action_id: s("stamp_gnss_arrival"),
            }],
            guardrails: vec![],
            accent_hex_override: None,
            ambient_curve_override: None,
        },
        (DefaultAppScaffoldId::CalendarDossier, "private_crm_sync_dossier") => PathwayPatch {
            card_node: UiNode::Card {
                id: card_id,
                title: s("Account Prep Table & Local JSON Handoff"),
                subtitle: Some(s("Pathway C: Sovereign Airlock")),
                children: vec![
                    UiNode::SearchBar {
                        id: s("pc_cal_search"),
                        placeholder: s("Filter meetings & accounts..."),
                        target_collection: s("events"),
                        filter_fields: vec![s("title"), s("location"), s("prep")],
                    },
                    UiNode::Table {
                        id: s("pc_cal_table"),
                        title: Some(s("Meeting Prep Matrix")),
                        collection_key: s("events"),
                        columns: vec![
                            TableColumn {
                                key: s("title"),
                                label: s("Meeting"),
                            },
                            TableColumn {
                                key: s("prep"),
                                label: s("Local Prep"),
                            },
                        ],
                    },
                    button_node(
                        "pc_cal_exp",
                        "Export Agenda Outbox (JSON)",
                        "export_events_json",
                        Some("primary"),
                    ),
                ],
            },
            actions: vec![SwlAction::ExportLocalFile {
                id: s("export_events_json"),
                collection: s("events"),
                format: ExportFormat::Json,
            }],
            triggers: vec![SwlTrigger::ButtonTap {
                button_id: s("pc_cal_exp"),
                action_id: s("export_events_json"),
            }],
            guardrails: vec![],
            accent_hex_override: None,
            ambient_curve_override: None,
        },

        // ---- 5. Camera Scanner ----
        (DefaultAppScaffoldId::CameraScanner, "receipt_to_budget_ocr") => PathwayPatch {
            card_node: UiNode::Card {
                id: card_id,
                title: s("Receipt-to-Budget Categorizer"),
                subtitle: Some(s("Pathway A: Personalization & Shorthand")),
                children: vec![
                    UiNode::SegmentedControl {
                        id: s("pa_scan_cat"),
                        label: s("Receipt Category"),
                        field: s("category"),
                        options: vec![s("Groceries"), s("Medical"), s("Travel")],
                        selected: Some(s("Groceries")),
                        action_id: Some(s("set_receipt_category")),
                    },
                    UiNode::Metric {
                        id: s("pa_scan_total"),
                        label: s("Scanned Spend Total"),
                        value_key: s("receipt_spend_sum"),
                        unit: Some(s("USD")),
                        trend_key: None,
                    },
                    UiNode::BarChart {
                        id: s("pa_scan_bars"),
                        title: s("Receipts by Category"),
                        collection: s("scans"),
                        x_field: s("category"),
                        y_field: s("amount"),
                        max_bars: 8,
                    },
                ],
            },
            actions: vec![
                SwlAction::SetStateValue {
                    id: s("set_receipt_category"),
                    key: s("active_category"),
                    value_field: s("category"),
                },
                SwlAction::ComputeSummary {
                    id: s("sum_receipt_spend"),
                    source_collection: s("scans"),
                    target_metric: s("receipt_spend_sum"),
                    operation: SummaryOp::Sum,
                },
            ],
            triggers: vec![],
            guardrails: vec![GuardrailRule {
                id: s("scanner_amount_range"),
                description: s("Receipt amount must be non-negative and <= 100,000"),
                check: GuardrailCheck::NumericRange {
                    field: s("amount"),
                    min: 0.0,
                    max: 100000.0,
                },
            }],
            accent_hex_override: None,
            ambient_curve_override: None,
        },
        (DefaultAppScaffoldId::CameraScanner, "torch_nfc_multi_capture") => PathwayPatch {
            card_node: UiNode::Card {
                id: card_id,
                title: s("LED Torch, Full-Page OCR & NFC Dual Capture"),
                subtitle: Some(s("Pathway B: Hardware Peripheral Fusion")),
                children: vec![UiNode::HStack {
                    id: s("pb_scan_row"),
                    spacing: Some(8),
                    wrap_on_compact: Some(true),
                    children: vec![
                        button_node(
                            "pb_scan_torch",
                            "Toggle Torch",
                            "toggle_scan_torch",
                            Some("secondary"),
                        ),
                        button_node(
                            "pb_scan_ocr",
                            "Document OCR",
                            "capture_doc_ocr",
                            Some("primary"),
                        ),
                        button_node(
                            "pb_scan_nfc",
                            "Scan NFC Tag",
                            "scan_nfc_companion",
                            Some("secondary"),
                        ),
                    ],
                }],
            },
            actions: vec![
                SwlAction::InvokePeripheral {
                    id: s("toggle_scan_torch"),
                    interface: s("camera_optical"),
                    command: s("camera_torch"),
                    payload_json: s(r#"{"enabled":true}"#),
                    target_state_key: Some(s("torch_state")),
                },
                SwlAction::InvokePeripheral {
                    id: s("capture_doc_ocr"),
                    interface: s("camera_optical"),
                    command: s("camera_local_capture"),
                    payload_json: s(r#"{"mode":"document_ocr"}"#),
                    target_state_key: Some(s("last_doc_ocr")),
                },
                SwlAction::InvokePeripheral {
                    id: s("scan_nfc_companion"),
                    interface: s("nfc_ndef"),
                    command: s("nfc_read_tag"),
                    payload_json: s(r#"{"timeout_ms":5000}"#),
                    target_state_key: Some(s("last_nfc_scan")),
                },
            ],
            triggers: vec![SwlTrigger::ButtonTap {
                button_id: s("pb_scan_ocr"),
                action_id: s("capture_doc_ocr"),
            }],
            guardrails: vec![],
            accent_hex_override: None,
            ambient_curve_override: None,
        },
        (DefaultAppScaffoldId::CameraScanner, "scam_quarantine_exif_strip") => PathwayPatch {
            card_node: UiNode::Card {
                id: card_id,
                title: s("Scam Mail Firewall & EXIF Scrub Proof"),
                subtitle: Some(s("Pathway C: Sovereign Airlock")),
                children: vec![
                    UiNode::Markdown {
                        id: s("pc_scan_md"),
                        content: s("**HAL Firewall Active:** Auto-dialers, 47 unsafe URI schemes, and GPS EXIF headers are stripped locally before any Share Sheet handoff."),
                    },
                    UiNode::Toggle {
                        id: s("pc_scan_exif"),
                        field_key: s("strict_exif_strip"),
                        label: s("Require 100% EXIF/GPS Strip on Export"),
                        default_value: true,
                    },
                    UiNode::HStack {
                        id: s("pc_scan_row"),
                        spacing: Some(8),
                        wrap_on_compact: Some(true),
                        children: vec![
                            button_node(
                                "pc_scan_set",
                                "Confirm Strict Scrub",
                                "set_exif_strict",
                                Some("secondary"),
                            ),
                            button_node(
                                "pc_scan_exp",
                                "Export Clean Receipt (JSON)",
                                "export_scans_json",
                                Some("primary"),
                            ),
                        ],
                    },
                ],
            },
            actions: vec![
                SwlAction::SetStateValue {
                    id: s("set_exif_strict"),
                    key: s("strict_exif_strip"),
                    value_field: s("strict_exif_strip"),
                },
                SwlAction::ExportLocalFile {
                    id: s("export_scans_json"),
                    collection: s("scans"),
                    format: ExportFormat::Json,
                },
            ],
            triggers: vec![SwlTrigger::ButtonTap {
                button_id: s("pc_scan_exp"),
                action_id: s("export_scans_json"),
            }],
            guardrails: vec![],
            accent_hex_override: None,
            ambient_curve_override: None,
        },

        // ---- 6. Health & BLE ----
        (DefaultAppScaffoldId::HealthBle, "caregiving_safety_math") => PathwayPatch {
            card_node: UiNode::Card {
                id: card_id,
                title: s("Caregiving Lockout & Symptom Scale"),
                subtitle: Some(s("Pathway A: Personalization & Safety Math")),
                children: vec![
                    UiNode::Slider {
                        id: s("pa_hlth_symp"),
                        label: s("Comfort / Symptom Intensity"),
                        field: s("symptom_score"),
                        min: 1.0,
                        max: 10.0,
                        step: 1.0,
                        value: 2.0,
                        unit: Some(s("/10")),
                        action_id: Some(s("set_symptom_score")),
                    },
                    UiNode::Timer {
                        id: s("pa_hlth_lockout"),
                        label: s("Next Safe Dose Window (4h Lockout)"),
                        duration_seconds: 14400,
                        on_complete_action_id: Some(s("speak_lockout_ready")),
                    },
                ],
            },
            actions: vec![
                SwlAction::SetStateValue {
                    id: s("set_symptom_score"),
                    key: s("symptom_score"),
                    value_field: s("symptom_score"),
                },
                SwlAction::SpeakText {
                    id: s("speak_lockout_ready"),
                    template: s("Medication spacing window complete. Verify weight-based dose before logging."),
                },
            ],
            triggers: vec![],
            guardrails: vec![GuardrailRule {
                id: s("health_temp_bounds"),
                description: s("Body temperature must stay within 32.0..=43.5 C"),
                check: GuardrailCheck::NumericRange {
                    field: s("temp_c"),
                    min: 32.0,
                    max: 43.5,
                },
            }],
            accent_hex_override: None,
            ambient_curve_override: Some(AmbientCurveBackdrop {
                normalized_points: vec![0.62, 0.56, 0.52, 0.50],
                polarity: CurvePolarity::Flat,
                intensity: 0.08,
                observed_subject: Some(s("vitals_stability")),
                window_label: Some(s("7d")),
            }),
        },
        (DefaultAppScaffoldId::HealthBle, "vendor_free_ble_gatt") => PathwayPatch {
            card_node: UiNode::Card {
                id: card_id,
                title: s("Vendor-Free Bluetooth SIG GATT Link"),
                subtitle: Some(s("Pathway B: Hardware Peripheral Fusion (MAC Redacted)")),
                children: vec![
                    UiNode::Metric {
                        id: s("pb_hlth_ble_m"),
                        label: s("BLE GATT Status"),
                        value_key: s("ble_status"),
                        unit: None,
                        trend_key: None,
                    },
                    UiNode::HStack {
                        id: s("pb_hlth_row"),
                        spacing: Some(8),
                        wrap_on_compact: Some(true),
                        children: vec![
                            button_node(
                                "pb_hlth_scan",
                                "Scan HR / Thermometer",
                                "scan_ble_health",
                                Some("primary"),
                            ),
                            button_node(
                                "pb_hlth_read",
                                "Read 0x2A37 HR",
                                "read_ble_hr",
                                Some("secondary"),
                            ),
                        ],
                    },
                ],
            },
            actions: vec![
                SwlAction::InvokePeripheral {
                    id: s("scan_ble_health"),
                    interface: s("ble_gatt"),
                    command: s("ble_scan"),
                    payload_json: s(r#"{"service_uuids":["0x180D","0x1809","0x181D"],"timeout_ms":4000}"#),
                    target_state_key: Some(s("ble_status")),
                },
                SwlAction::InvokePeripheral {
                    id: s("read_ble_hr"),
                    interface: s("ble_gatt"),
                    command: s("ble_read_characteristic"),
                    payload_json: s(r#"{"device_id":"hr_strap_01","service_uuid":"0x180D","char_uuid":"0x2A37"}"#),
                    target_state_key: Some(s("latest_hr_bpm")),
                },
            ],
            triggers: vec![SwlTrigger::ButtonTap {
                button_id: s("pb_hlth_scan"),
                action_id: s("scan_ble_health"),
            }],
            guardrails: vec![],
            accent_hex_override: None,
            ambient_curve_override: None,
        },
        (DefaultAppScaffoldId::HealthBle, "clinician_1page_export") => PathwayPatch {
            card_node: UiNode::Card {
                id: card_id,
                title: s("Clinician Visit Prep & 1-Page Export"),
                subtitle: Some(s("Pathway C: Sovereign Airlock")),
                children: vec![
                    UiNode::TabGroup {
                        id: s("pc_hlth_tabs"),
                        active_tab_id: Some(s("tab_log")),
                        tabs: vec![
                            TabItem {
                                id: s("tab_log"),
                                title: s("Vitals Table"),
                                icon: Some(s("heart.text.square")),
                                content: Box::new(UiNode::Table {
                                    id: s("pc_hlth_tbl"),
                                    title: Some(s("Recent Measurements")),
                                    collection_key: s("vitals"),
                                    columns: vec![
                                        TableColumn {
                                            key: s("day"),
                                            label: s("Day"),
                                        },
                                        TableColumn {
                                            key: s("systolic"),
                                            label: s("Sys"),
                                        },
                                        TableColumn {
                                            key: s("heart_rate"),
                                            label: s("HR"),
                                        },
                                    ],
                                }),
                            },
                            TabItem {
                                id: s("tab_brief"),
                                title: s("Visit Questions"),
                                icon: Some(s("doc.plaintext")),
                                content: Box::new(UiNode::Markdown {
                                    id: s("pc_hlth_md"),
                                    content: s("- 4-day home systolic average trending downward (124 -> 118 mmHg)\n- Resting HR steady at 62-68 bpm\n- Zero vendor cloud telemetry uploaded"),
                                }),
                            },
                        ],
                    },
                    UiNode::HStack {
                        id: s("pc_hlth_exp_row"),
                        spacing: Some(8),
                        wrap_on_compact: Some(true),
                        children: vec![
                            button_node(
                                "pc_hlth_md_btn",
                                "Export 1-Page Handout (MD)",
                                "export_vitals_md",
                                Some("primary"),
                            ),
                            button_node(
                                "pc_hlth_csv_btn",
                                "Export Raw CSV",
                                "export_vitals_csv",
                                Some("secondary"),
                            ),
                        ],
                    },
                ],
            },
            actions: vec![
                SwlAction::ExportLocalFile {
                    id: s("export_vitals_md"),
                    collection: s("vitals"),
                    format: ExportFormat::Markdown,
                },
                SwlAction::ExportLocalFile {
                    id: s("export_vitals_csv"),
                    collection: s("vitals"),
                    format: ExportFormat::Csv,
                },
            ],
            triggers: vec![SwlTrigger::ButtonTap {
                button_id: s("pc_hlth_md_btn"),
                action_id: s("export_vitals_md"),
            }],
            guardrails: vec![],
            accent_hex_override: None,
            ambient_curve_override: None,
        },

        // ---- 7. Comms Airlock ----
        (DefaultAppScaffoldId::CommsAirlock, "calm_finite_digest") => PathwayPatch {
            card_node: UiNode::Card {
                id: card_id,
                title: s("Calm Finite Digest (Zero-Tool Quarantine)"),
                subtitle: Some(s("Pathway A: Attention Protection")),
                children: vec![
                    UiNode::Markdown {
                        id: s("pa_cms_md"),
                        content: s("- **Family:** Maya confirmed dinner at 19:00\n- **Clinic:** Thursday appointment confirmed; bring 1-page BP handout\n- **You're caught up.**"),
                    },
                    button_node(
                        "pa_cms_speak",
                        "Read Calm Digest Aloud",
                        "speak_calm_digest",
                        Some("primary"),
                    ),
                ],
            },
            actions: vec![SwlAction::SpeakText {
                id: s("speak_calm_digest"),
                template: s("Calm digest ready with {{draft_count}} staged drafts awaiting your review. You are caught up."),
            }],
            triggers: vec![
                SwlTrigger::ButtonTap {
                    button_id: s("pa_cms_speak"),
                    action_id: s("speak_calm_digest"),
                },
                SwlTrigger::DailyReminder {
                    hour: 18,
                    minute: 0,
                    label: s("Evening Calm Digest ready"),
                    action_id: s("speak_calm_digest"),
                },
            ],
            guardrails: vec![],
            accent_hex_override: None,
            ambient_curve_override: None,
        },
        (DefaultAppScaffoldId::CommsAirlock, "scam_caller_audio_guard") => PathwayPatch {
            card_node: UiNode::Card {
                id: card_id,
                title: s("Local 30s Scam-Caller Screen"),
                subtitle: Some(s("Pathway B: Hardware Peripheral Fusion (0 B Audio Upload)")),
                children: vec![
                    UiNode::Metric {
                        id: s("pb_cms_scam_m"),
                        label: s("Caller Shield Status"),
                        value_key: s("scam_screen_state"),
                        unit: None,
                        trend_key: None,
                    },
                    UiNode::Toggle {
                        id: s("pb_cms_fam"),
                        field_key: s("trusted_family_only"),
                        label: s("Allowlist Trusted Family Contacts First"),
                        default_value: true,
                    },
                    UiNode::HStack {
                        id: s("pb_cms_row"),
                        spacing: Some(8),
                        wrap_on_compact: Some(true),
                        children: vec![
                            button_node(
                                "pb_cms_mic",
                                "Screen Audio (<=30s)",
                                "screen_call_mic",
                                Some("primary"),
                            ),
                            button_node(
                                "pb_cms_warn",
                                "Test Scam Haptic",
                                "alert_scam_haptic",
                                Some("destructive"),
                            ),
                        ],
                    },
                ],
            },
            actions: vec![
                SwlAction::InvokePeripheral {
                    id: s("screen_call_mic"),
                    interface: s("audio_mic"),
                    command: s("mic_dictate_local"),
                    payload_json: s(r#"{"max_seconds":30}"#),
                    target_state_key: Some(s("scam_screen_state")),
                },
                SwlAction::InvokePeripheral {
                    id: s("alert_scam_haptic"),
                    interface: s("haptics"),
                    command: s("trigger_haptic"),
                    payload_json: s(r#"{"pattern":"warning_double","intensity":0.9,"duration_ms":200}"#),
                    target_state_key: None,
                },
                SwlAction::SetStateValue {
                    id: s("set_family_only"),
                    key: s("trusted_family_only"),
                    value_field: s("trusted_family_only"),
                },
            ],
            triggers: vec![SwlTrigger::ButtonTap {
                button_id: s("pb_cms_mic"),
                action_id: s("screen_call_mic"),
            }],
            guardrails: vec![],
            accent_hex_override: None,
            ambient_curve_override: None,
        },
        (DefaultAppScaffoldId::CommsAirlock, "biometric_send_gate") => PathwayPatch {
            card_node: UiNode::Card {
                id: card_id,
                title: s("Biometric Send Gate & Audit Log"),
                subtitle: Some(s("Pathway C: Sovereign Airlock")),
                children: vec![
                    UiNode::SearchBar {
                        id: s("pc_cms_search"),
                        placeholder: s("Filter staged drafts..."),
                        target_collection: s("drafts"),
                        filter_fields: vec![s("recipient"), s("body"), s("status")],
                    },
                    UiNode::HStack {
                        id: s("pc_cms_row"),
                        spacing: Some(8),
                        wrap_on_compact: Some(true),
                        children: vec![
                            button_node(
                                "pc_cms_bio",
                                "Biometric Confirm Release",
                                "biometric_approve_send",
                                Some("primary"),
                            ),
                            button_node(
                                "pc_cms_exp",
                                "Export Airlock Log (JSON)",
                                "export_comms_audit",
                                Some("secondary"),
                            ),
                        ],
                    },
                ],
            },
            actions: vec![
                SwlAction::InvokePeripheral {
                    id: s("biometric_approve_send"),
                    interface: s("biometric_hsm"),
                    command: s("biometric_challenge"),
                    payload_json: s(r#"{"reason":"Confirm outbound message draft release"}"#),
                    target_state_key: Some(s("last_biometric_release")),
                },
                SwlAction::ExportLocalFile {
                    id: s("export_comms_audit"),
                    collection: s("drafts"),
                    format: ExportFormat::Json,
                },
            ],
            triggers: vec![SwlTrigger::ButtonTap {
                button_id: s("pc_cms_bio"),
                action_id: s("biometric_approve_send"),
            }],
            guardrails: vec![],
            accent_hex_override: None,
            ambient_curve_override: None,
        },

        // ---- 8. Field Instrument ----
        (DefaultAppScaffoldId::FieldInstrument, "recipe_job_presets") => PathwayPatch {
            card_node: UiNode::Card {
                id: card_id,
                title: s("Recipe & Job Scaler + Presets"),
                subtitle: Some(s("Pathway A: Personalization & Shorthand")),
                children: vec![
                    UiNode::Slider {
                        id: s("pa_inst_scale"),
                        label: s("Scale Multiplier"),
                        field: s("scale_multiplier"),
                        min: 0.25,
                        max: 10.0,
                        step: 0.25,
                        value: 1.5,
                        unit: Some(s("x")),
                        action_id: Some(s("set_scale_factor")),
                    },
                    UiNode::Table {
                        id: s("pa_inst_tbl"),
                        title: Some(s("Saved Presets")),
                        collection_key: s("readings"),
                        columns: vec![
                            TableColumn {
                                key: s("label"),
                                label: s("Conversion"),
                            },
                            TableColumn {
                                key: s("value"),
                                label: s("Result"),
                            },
                            TableColumn {
                                key: s("unit"),
                                label: s("Unit"),
                            },
                        ],
                    },
                    button_node(
                        "pa_inst_speak",
                        "Speak Result Hands-Free",
                        "speak_reading",
                        Some("primary"),
                    ),
                ],
            },
            actions: vec![
                SwlAction::SetStateValue {
                    id: s("set_scale_factor"),
                    key: s("scale_multiplier"),
                    value_field: s("scale_multiplier"),
                },
                SwlAction::SpeakText {
                    id: s("speak_reading"),
                    template: s("Latest reading is {{latest_value}} with scale factor {{scale_multiplier}}."),
                },
            ],
            triggers: vec![SwlTrigger::ButtonTap {
                button_id: s("pa_inst_speak"),
                action_id: s("speak_reading"),
            }],
            guardrails: vec![],
            accent_hex_override: None,
            ambient_curve_override: Some(AmbientCurveBackdrop {
                normalized_points: vec![0.15, 0.85, 0.22, 0.90, 0.45],
                polarity: CurvePolarity::Volatile,
                intensity: 0.12,
                observed_subject: Some(s("sensor_swing")),
                window_label: Some(s("live")),
            }),
        },
        (DefaultAppScaffoldId::FieldInstrument, "imu_baro_gnss_suite") => PathwayPatch {
            card_node: UiNode::Card {
                id: card_id,
                title: s("Barometer, IMU & Satellite GNSS Suite"),
                subtitle: Some(s("Pathway B: Hardware Peripheral Fusion")),
                children: vec![
                    UiNode::HStack {
                        id: s("pb_inst_row"),
                        spacing: Some(8),
                        wrap_on_compact: Some(true),
                        children: vec![
                            button_node(
                                "pb_inst_imu",
                                "Sample IMU + Barometer",
                                "sample_imu_baro",
                                Some("primary"),
                            ),
                            button_node(
                                "pb_inst_gnss",
                                "Pure-Satellite GNSS Fix",
                                "read_gnss_fix",
                                Some("secondary"),
                            ),
                        ],
                    },
                    UiNode::LineChart {
                        id: s("pb_inst_chart"),
                        title: s("Field Telemetry Series"),
                        series_key: s("readings"),
                        x_field: s("step"),
                        y_field: s("value"),
                        max_points: Some(24),
                    },
                ],
            },
            actions: vec![
                SwlAction::InvokePeripheral {
                    id: s("sample_imu_baro"),
                    interface: s("imu_motion"),
                    command: s("read_imu"),
                    payload_json: s(r#"{"include_barometer":true,"include_magnetometer":true}"#),
                    target_state_key: Some(s("last_imu_baro")),
                },
                SwlAction::InvokePeripheral {
                    id: s("read_gnss_fix"),
                    interface: s("local_gnss"),
                    command: s("read_local_gnss"),
                    payload_json: s(r#"{"accuracy":"fine"}"#),
                    target_state_key: Some(s("last_gnss_fix")),
                },
            ],
            triggers: vec![SwlTrigger::ButtonTap {
                button_id: s("pb_inst_imu"),
                action_id: s("sample_imu_baro"),
            }],
            guardrails: vec![],
            accent_hex_override: None,
            ambient_curve_override: None,
        },
        (DefaultAppScaffoldId::FieldInstrument, "field_inspection_bundle") => PathwayPatch {
            card_node: UiNode::Card {
                id: card_id,
                title: s("Calibration Checklist & CSV Log Export"),
                subtitle: Some(s("Pathway C: Sovereign Airlock")),
                children: vec![
                    UiNode::Checklist {
                        id: s("pc_inst_chk"),
                        title: s("Field Calibration Checks"),
                        collection: s("readings"),
                        label_field: s("label"),
                        checked_field: s("calibrated"),
                        toggle_action_id: s("toggle_cal_step"),
                        add_action_id: None,
                    },
                    button_node(
                        "pc_inst_exp",
                        "Export Engineering Log (CSV)",
                        "export_readings_csv",
                        Some("primary"),
                    ),
                ],
            },
            actions: vec![
                SwlAction::ToggleRecordField {
                    id: s("toggle_cal_step"),
                    collection: s("readings"),
                    key_field: s("id"),
                    field: s("calibrated"),
                },
                SwlAction::ExportLocalFile {
                    id: s("export_readings_csv"),
                    collection: s("readings"),
                    format: ExportFormat::Csv,
                },
            ],
            triggers: vec![SwlTrigger::ButtonTap {
                button_id: s("pc_inst_exp"),
                action_id: s("export_readings_csv"),
            }],
            guardrails: vec![GuardrailRule {
                id: s("instrument_tolerance_range"),
                description: s("Logged numeric values must stay finite within instrument range"),
                check: GuardrailCheck::NumericRange {
                    field: s("value"),
                    min: -10000.0,
                    max: 1000000.0,
                },
            }],
            accent_hex_override: None,
            ambient_curve_override: None,
        },

        // ---- 9. Vault & DLP ----
        (DefaultAppScaffoldId::VaultDlp, "quick_access_medical_id") => PathwayPatch {
            card_node: UiNode::Card {
                id: card_id,
                title: s("Quick-Access Emergency ID & Search"),
                subtitle: Some(s("Pathway A: Personalization & Shorthand")),
                children: vec![
                    UiNode::SearchBar {
                        id: s("pa_vlt_search"),
                        placeholder: s("Search sealed records..."),
                        target_collection: s("vault_items"),
                        filter_fields: vec![s("label"), s("kind"), s("summary")],
                    },
                    UiNode::TabGroup {
                        id: s("pa_vlt_tabs"),
                        active_tab_id: Some(s("tab_ice")),
                        tabs: vec![
                            TabItem {
                                id: s("tab_ice"),
                                title: s("Emergency ID"),
                                icon: Some(s("cross.case")),
                                content: Box::new(UiNode::Markdown {
                                    id: s("pa_vlt_md"),
                                    content: s("**Allergies:** Penicillin\n**Blood Type:** O+\n**Emergency Contact:** +1-555-0199"),
                                }),
                            },
                            TabItem {
                                id: s("tab_keys"),
                                title: s("Recovery Kit"),
                                icon: Some(s("key.fill")),
                                content: Box::new(text_node(
                                    "pa_vlt_pq_txt",
                                    "ML-KEM-768 / ML-DSA-65 paper backup verified offline.",
                                    Some("body"),
                                )),
                            },
                        ],
                    },
                    button_node(
                        "pa_vlt_speak",
                        "Speak Emergency Medical ID",
                        "speak_ice_card",
                        Some("primary"),
                    ),
                ],
            },
            actions: vec![SwlAction::SpeakText {
                id: s("speak_ice_card"),
                template: s("Emergency Medical ID: Blood type O positive, allergic to penicillin, emergency contact 555-0199."),
            }],
            triggers: vec![SwlTrigger::ButtonTap {
                button_id: s("pa_vlt_speak"),
                action_id: s("speak_ice_card"),
            }],
            guardrails: vec![],
            accent_hex_override: None,
            ambient_curve_override: None,
        },
        (DefaultAppScaffoldId::VaultDlp, "hardware_biometric_nfc") => PathwayPatch {
            card_node: UiNode::Card {
                id: card_id,
                title: s("Hardware Biometric Gate & NFC ICE Tag"),
                subtitle: Some(s("Pathway B: Hardware Peripheral Fusion")),
                children: vec![UiNode::HStack {
                    id: s("pb_vlt_row"),
                    spacing: Some(8),
                    wrap_on_compact: Some(true),
                    children: vec![
                        button_node(
                            "pb_vlt_bio",
                            "Unlock via Biometric HSM",
                            "biometric_unlock_vault",
                            Some("primary"),
                        ),
                        button_node(
                            "pb_vlt_nfc",
                            "Write NFC ICE Card",
                            "write_nfc_ice_tag",
                            Some("secondary"),
                        ),
                        button_node(
                            "pb_vlt_hap",
                            "Confirm Seal",
                            "haptic_vault_ok",
                            Some("secondary"),
                        ),
                    ],
                }],
            },
            actions: vec![
                SwlAction::InvokePeripheral {
                    id: s("biometric_unlock_vault"),
                    interface: s("biometric_hsm"),
                    command: s("biometric_challenge"),
                    payload_json: s(r#"{"reason":"Unlock sovereign vault items"}"#),
                    target_state_key: Some(s("vault_unlock_state")),
                },
                SwlAction::InvokePeripheral {
                    id: s("write_nfc_ice_tag"),
                    interface: s("nfc_ndef"),
                    command: s("nfc_write_ndef"),
                    payload_json: s(r#"{"records":[{"kind":"text","lang":"en","text":"ICE:PenicillinAllergy|Blood:O+|Contact:+1-555-0199"}]}"#),
                    target_state_key: Some(s("last_nfc_ice_write")),
                },
                SwlAction::InvokePeripheral {
                    id: s("haptic_vault_ok"),
                    interface: s("haptics"),
                    command: s("trigger_haptic"),
                    payload_json: s(r#"{"pattern":"success_pulse","intensity":0.75,"duration_ms":120}"#),
                    target_state_key: None,
                },
            ],
            triggers: vec![SwlTrigger::ButtonTap {
                button_id: s("pb_vlt_bio"),
                action_id: s("biometric_unlock_vault"),
            }],
            guardrails: vec![],
            accent_hex_override: None,
            ambient_curve_override: None,
        },
        (DefaultAppScaffoldId::VaultDlp, "outbound_dlp_pq_recovery") => PathwayPatch {
            card_node: UiNode::Card {
                id: card_id,
                title: s("Outbound DLP Shield & PQ Paper Recovery"),
                subtitle: Some(s("Pathway C: Sovereign Airlock")),
                children: vec![
                    UiNode::Toggle {
                        id: s("pc_vlt_dlp"),
                        field_key: s("dlp_strict_block"),
                        label: s("Block Seeds, API Tokens & Unacknowledged PHI"),
                        default_value: true,
                    },
                    UiNode::Checklist {
                        id: s("pc_vlt_chk"),
                        title: s("PQ Recovery & Vault Verification"),
                        collection: s("vault_items"),
                        label_field: s("label"),
                        checked_field: s("verified"),
                        toggle_action_id: s("toggle_pq_verified"),
                        add_action_id: None,
                    },
                    UiNode::HStack {
                        id: s("pc_vlt_row"),
                        spacing: Some(8),
                        wrap_on_compact: Some(true),
                        children: vec![
                            button_node(
                                "pc_vlt_set_dlp",
                                "Enforce DLP Guard",
                                "set_dlp_strict",
                                Some("secondary"),
                            ),
                            button_node(
                                "pc_vlt_exp",
                                "Export Redacted Summary (MD)",
                                "export_redacted_md",
                                Some("primary"),
                            ),
                        ],
                    },
                ],
            },
            actions: vec![
                SwlAction::SetStateValue {
                    id: s("set_dlp_strict"),
                    key: s("dlp_strict_block"),
                    value_field: s("dlp_strict_block"),
                },
                SwlAction::ToggleRecordField {
                    id: s("toggle_pq_verified"),
                    collection: s("vault_items"),
                    key_field: s("id"),
                    field: s("verified"),
                },
                SwlAction::ExportLocalFile {
                    id: s("export_redacted_md"),
                    collection: s("vault_items"),
                    format: ExportFormat::Markdown,
                },
            ],
            triggers: vec![SwlTrigger::ButtonTap {
                button_id: s("pc_vlt_exp"),
                action_id: s("export_redacted_md"),
            }],
            guardrails: vec![],
            accent_hex_override: None,
            ambient_curve_override: None,
        },

        // ---- 10. Privacy Console ----
        (DefaultAppScaffoldId::PrivacyConsole, "adaptive_ram_kv_tuner") => PathwayPatch {
            card_node: UiNode::Card {
                id: card_id,
                title: s("Adaptive KV Cache & RAM Headroom Tuner"),
                subtitle: Some(s("Pathway A: Hardware-Aware Personalization")),
                children: vec![
                    UiNode::SegmentedControl {
                        id: s("pa_prv_kv"),
                        label: s("Builder KV Cache Precision"),
                        field: s("active_kv_mode"),
                        options: vec![
                            s("Q8"),
                            s("RotQ4"),
                            s("GSQ4"),
                            s("TQ3v2"),
                        ],
                        selected: Some(s("Q8")),
                        action_id: Some(s("set_kv_preset")),
                    },
                    UiNode::ProgressBar {
                        id: s("pa_prv_ram"),
                        label: s("Safe RAM Headroom"),
                        value_key: s("ram_headroom_pct"),
                        goal: 100.0,
                        unit: Some(s("%")),
                        accent_hex: Some(s("#0D9488")),
                    },
                ],
            },
            actions: vec![SwlAction::SetStateValue {
                id: s("set_kv_preset"),
                key: s("active_kv_mode"),
                value_field: s("active_kv_mode"),
            }],
            triggers: vec![],
            guardrails: vec![],
            accent_hex_override: None,
            ambient_curve_override: Some(AmbientCurveBackdrop {
                normalized_points: vec![0.74, 0.73, 0.75, 0.74, 0.74],
                polarity: CurvePolarity::Flat,
                intensity: 0.08,
                observed_subject: Some(s("ram_stability")),
                window_label: Some(s("live")),
            }),
        },
        (DefaultAppScaffoldId::PrivacyConsole, "live_hal_telemetry_probe") => PathwayPatch {
            card_node: UiNode::Card {
                id: card_id,
                title: s("Live Hardware Inventory & Grant Telemetry"),
                subtitle: Some(s("Pathway B: Hardware Peripheral Fusion")),
                children: vec![
                    UiNode::HStack {
                        id: s("pb_prv_row"),
                        spacing: Some(8),
                        wrap_on_compact: Some(true),
                        children: vec![
                            button_node(
                                "pb_prv_inv",
                                "Probe HAL Inventory",
                                "probe_hal_inventory",
                                Some("primary"),
                            ),
                            button_node(
                                "pb_prv_tel",
                                "Read System Telemetry",
                                "read_sys_telemetry",
                                Some("secondary"),
                            ),
                        ],
                    },
                    UiNode::BarChart {
                        id: s("pb_prv_bars"),
                        title: s("Foreground Grants by Interface"),
                        collection: s("audit_events"),
                        x_field: s("interface"),
                        y_field: s("grants"),
                        max_bars: 12,
                    },
                ],
            },
            actions: vec![
                SwlAction::InvokePeripheral {
                    id: s("probe_hal_inventory"),
                    interface: s("system_telemetry"),
                    command: s("probe_inventory"),
                    payload_json: s("{}"),
                    target_state_key: Some(s("hal_inventory")),
                },
                SwlAction::InvokePeripheral {
                    id: s("read_sys_telemetry"),
                    interface: s("system_telemetry"),
                    command: s("read_system_telemetry"),
                    payload_json: s("{}"),
                    target_state_key: Some(s("sys_telemetry")),
                },
            ],
            triggers: vec![SwlTrigger::ButtonTap {
                button_id: s("pb_prv_inv"),
                action_id: s("probe_hal_inventory"),
            }],
            guardrails: vec![],
            accent_hex_override: None,
            ambient_curve_override: None,
        },
        (DefaultAppScaffoldId::PrivacyConsole, "one_tap_airgap_killswitch") => PathwayPatch {
            card_node: UiNode::Card {
                id: card_id,
                title: s("1-Tap Air-Gap Kill-Switch & Proof Export"),
                subtitle: Some(s("Pathway C: Sovereign Airlock")),
                children: vec![UiNode::HStack {
                    id: s("pc_prv_row"),
                    spacing: Some(8),
                    wrap_on_compact: Some(true),
                    children: vec![
                        button_node(
                            "pc_prv_bio",
                            "Biometric Gate",
                            "biometric_confirm_panic",
                            Some("secondary"),
                        ),
                        button_node(
                            "pc_prv_kill",
                            "Revoke All Grants Now",
                            "set_panic_posture",
                            Some("destructive"),
                        ),
                        button_node(
                            "pc_prv_exp",
                            "Export 0 B Proof (JSON)",
                            "export_privacy_proof",
                            Some("primary"),
                        ),
                    ],
                }],
            },
            actions: vec![
                SwlAction::InvokePeripheral {
                    id: s("biometric_confirm_panic"),
                    interface: s("biometric_hsm"),
                    command: s("biometric_challenge"),
                    payload_json: s(r#"{"reason":"Confirm emergency revoke-all hardware kill-switch"}"#),
                    target_state_key: Some(s("panic_auth")),
                },
                SwlAction::SetStateValue {
                    id: s("set_panic_posture"),
                    key: s("kill_switch_state"),
                    value_field: s("kill_switch_state"),
                },
                SwlAction::ExportLocalFile {
                    id: s("export_privacy_proof"),
                    collection: s("audit_events"),
                    format: ExportFormat::Json,
                },
            ],
            triggers: vec![SwlTrigger::ButtonTap {
                button_id: s("pc_prv_exp"),
                action_id: s("export_privacy_proof"),
            }],
            guardrails: vec![],
            accent_hex_override: Some(s("#0F766E")),
            ambient_curve_override: None,
        },
        _ => {
            return Err(DefaultAppScaffoldError::UnknownPathway {
                scaffold_id: scaffold_id.as_str().to_string(),
                pathway_id: pathway_id.to_string(),
            });
        }
    };

    Ok(patch)
}

// ============================================================================
// Hardware-Adaptive Capability Substitution & Direct In-Place User Editing
// ============================================================================

/// Adapt a [`MicroAppBundle`] in place to the real probed [`DevicePeripheralInventory`].
///
/// Prevents dead buttons on form factors that omit specific radios or actuators
/// (for example: iPads & Galaxy Tabs lacking NFC or CoreHaptics, or OnePlus /
/// Galaxy Tab devices lacking a barometer):
/// - `nfc_ndef` (`HardwareAbsent`) -> swaps to foreground `camera_optical` (`qr_scan`)
///   with an honest `"Scan QR / Tag (Camera Fallback)"` button label.
/// - `haptics` (`HardwareAbsent`) -> swaps to a zero-egress `SetStateValue` visual pulse
///   confirmation (`"Visual Pulse Alert (No Taptic)"`).
/// - `environment_sensors` (`HardwareAbsent`) -> swaps barometer triggers to `local_gnss`
///   (`"Read GNSS Altitude (No Barometer)"`).
///
/// Returns human-readable receipts of every adaptation performed.
pub fn adapt_bundle_to_device_inventory(
    bundle: &mut MicroAppBundle,
    inventory: &DevicePeripheralInventory,
) -> Vec<String> {
    let is_absent = |iface: PeripheralInterface| -> bool {
        inventory.interfaces.iter().any(|st| {
            st.interface == iface && st.availability == InterfaceAvailability::HardwareAbsent
        })
    };

    let nfc_absent = is_absent(PeripheralInterface::NfcNdef);
    let haptics_absent = is_absent(PeripheralInterface::Haptics);
    let env_absent = is_absent(PeripheralInterface::EnvironmentSensors);

    if !nfc_absent && !haptics_absent && !env_absent {
        return Vec::new();
    }

    let mut adaptations = Vec::new();
    let mut nfc_action_ids: HashSet<String> = HashSet::new();
    let mut haptics_action_ids: HashSet<String> = HashSet::new();
    let mut env_action_ids: HashSet<String> = HashSet::new();

    for action in &mut bundle.swl_workflow.actions {
        if let SwlAction::InvokePeripheral {
            id,
            interface,
            command,
            payload_json,
            target_state_key,
        } = action
        {
            if nfc_absent && interface == "nfc_ndef" {
                *interface = "camera_optical".to_string();
                *command = "qr_scan".to_string();
                *payload_json = r#"{"fallback_from":"nfc_ndef"}"#.to_string();
                nfc_action_ids.insert(id.clone());
                adaptations.push(format!("action:{id}:nfc_ndef->camera_optical(qr_scan)"));
            } else if haptics_absent && interface == "haptics" {
                let state_key = target_state_key
                    .clone()
                    .unwrap_or_else(|| format!("visual_pulse_{id}"));
                let action_id = id.clone();
                haptics_action_ids.insert(action_id.clone());
                *action = SwlAction::SetStateValue {
                    id: action_id.clone(),
                    key: state_key,
                    value_field: "visual_pulse".to_string(),
                };
                adaptations.push(format!(
                    "action:{action_id}:haptics->visual_pulse(no_taptic_engine)"
                ));
            } else if env_absent && interface == "environment_sensors" {
                *interface = "local_gnss".to_string();
                *command = "gnss_single_fix".to_string();
                *payload_json = r#"{"fallback_from":"environment_sensors"}"#.to_string();
                env_action_ids.insert(id.clone());
                adaptations.push(format!(
                    "action:{id}:environment_sensors->local_gnss(no_barometer)"
                ));
            }
        }
    }

    fn rewrite_button_labels(
        node: &mut UiNode,
        nfc_ids: &HashSet<String>,
        haptics_ids: &HashSet<String>,
        env_ids: &HashSet<String>,
    ) {
        match node {
            UiNode::Button {
                label, action_id, ..
            } => {
                if nfc_ids.contains(action_id) {
                    *label = "Scan QR / Tag (Camera)".to_string();
                } else if haptics_ids.contains(action_id) {
                    *label = "Visual Pulse (No Taptic)".to_string();
                } else if env_ids.contains(action_id) {
                    *label = "GNSS Altitude (No Baro)".to_string();
                }
            }
            UiNode::VStack { children, .. }
            | UiNode::HStack { children, .. }
            | UiNode::Grid { children, .. }
            | UiNode::Card { children, .. }
            | UiNode::Form { children, .. } => {
                for c in children {
                    rewrite_button_labels(c, nfc_ids, haptics_ids, env_ids);
                }
            }
            UiNode::List { item_template, .. } => {
                rewrite_button_labels(item_template, nfc_ids, haptics_ids, env_ids);
            }
            UiNode::TabGroup { tabs, .. } => {
                for t in tabs {
                    rewrite_button_labels(&mut t.content, nfc_ids, haptics_ids, env_ids);
                }
            }
            _ => {}
        }
    }

    if !adaptations.is_empty() {
        rewrite_button_labels(
            &mut bundle.ui_tree,
            &nfc_action_ids,
            &haptics_action_ids,
            &env_action_ids,
        );
    }

    adaptations
}

/// Optional quick card appended by a user during direct in-place editing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickCardSpec {
    /// Stable node ID suffix (`[a-z0-9_-]{1,32}`); prefixed with `user_card_` automatically.
    pub id_suffix: String,
    /// Card heading displayed above the fold.
    pub title: String,
    /// Optional concise subtitle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    /// Card kind: `"note"`, `"timer"`, or `"metric"`.
    pub kind: String,
    /// Primary content text (for `"note"`), metric label (for `"metric"`), or timer label (for `"timer"`).
    pub body: String,
    /// Optional duration in seconds when `kind == "timer"` (default `300`).
    #[serde(default)]
    pub duration_seconds: Option<u32>,
}

/// Structured direct-manipulation edit patch applied in place to any installed [`MicroAppBundle`].
///
/// Enables instant, deterministic customization (renaming, accent theming, layout template
/// switching, responsive grid density tuning, node renaming/hiding, or adding a quick card)
/// without regenerating the app or losing a single encrypted record.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectAppEditPatch {
    /// Optional replacement app title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Optional replacement app description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Optional replacement `#RRGGBB` accent color.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent_hex: Option<String>,
    /// Optional replacement responsive [`AppLayoutTemplate`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout_template: Option<AppLayoutTemplate>,
    /// Optional compact-phone grid column count override (`1..=4`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compact_columns: Option<u8>,
    /// Optional tablet grid column count override (`1..=6`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tablet_columns: Option<u8>,
    /// Optional `(node_id, new_title_or_label)` rename targeting any `Card`, `Button`, `Metric`, or `Text`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rename_node: Option<(String, String)>,
    /// Optional top-level child node ID to remove/hide from the root stack.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remove_node_id: Option<String>,
    /// Optional quick card appended directly to the app's UI tree (`note`, `timer`, `metric`,
    /// `progress`, or `checklist`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub add_quick_card: Option<QuickCardSpec>,
    /// Optional ambient episodic backdrop mood (`calm_growth`, `steady_focus`, `warm_alert`,
    /// or `night_recovery`) rendered behind the fullscreen canvas.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ambient_mood: Option<String>,
    /// When `Some(true)`, injects a local-only CSV `ExportLocalFile` action & button (`0 B` egress).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub add_local_export: Option<bool>,
}

/// Typed receipt returned after applying a [`DirectAppEditPatch`] in [`EncryptedVault`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DirectAppEditReceipt {
    /// Identifier of the edited micro-app.
    pub app_id: String,
    /// Previous version saved as an immutable rollback snapshot (`snapshots/v<N>.enc`).
    pub previous_version: u64,
    /// Newly persisted bundle version (`previous_version + 1`).
    pub new_version: u64,
    /// Summary of applied direct edits.
    pub applied_changes: Vec<String>,
    /// Updated validated [`MicroAppBundle`].
    pub bundle: MicroAppBundle,
    /// Re-rendered live [`RenderedAppState`] with 100% preserved encrypted records.
    pub rendered_state: RenderedAppState,
}

fn sanitize_id_slug(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(32)
        .collect();
    if cleaned.is_empty() {
        "custom".to_string()
    } else {
        cleaned.to_ascii_lowercase()
    }
}

fn patch_grid_columns(node: &mut UiNode, compact: Option<u8>, tablet: Option<u8>) -> bool {
    let mut changed = false;
    match node {
        UiNode::Grid {
            columns, children, ..
        } => {
            let mut cols = columns.unwrap_or_default();
            if let Some(c) = compact {
                cols.compact = c.clamp(1, 4);
                cols.flagship = c.clamp(1, 4);
                changed = true;
            }
            if let Some(t) = tablet {
                cols.tablet = t.clamp(1, 6);
                cols.foldable = cols.foldable.min(cols.tablet).max(cols.flagship);
                changed = true;
            }
            *columns = Some(cols);
            for c in children {
                changed |= patch_grid_columns(c, compact, tablet);
            }
        }
        UiNode::VStack { children, .. }
        | UiNode::HStack { children, .. }
        | UiNode::Card { children, .. }
        | UiNode::Form { children, .. } => {
            for c in children {
                changed |= patch_grid_columns(c, compact, tablet);
            }
        }
        UiNode::List { item_template, .. } => {
            changed |= patch_grid_columns(item_template, compact, tablet);
        }
        UiNode::TabGroup { tabs, .. } => {
            for t in tabs {
                changed |= patch_grid_columns(&mut t.content, compact, tablet);
            }
        }
        _ => {}
    }
    changed
}

fn rename_node_recursive(node: &mut UiNode, target_id: &str, new_label: &str) -> bool {
    match node {
        UiNode::Card {
            id,
            title,
            children,
            ..
        } => {
            if id == target_id {
                *title = new_label.to_string();
                return true;
            }
            children
                .iter_mut()
                .any(|c| rename_node_recursive(c, target_id, new_label))
        }
        UiNode::Button { id, label, .. }
        | UiNode::Metric { id, label, .. }
        | UiNode::Timer { id, label, .. }
        | UiNode::ProgressBar { id, label, .. } => {
            if id == target_id {
                *label = new_label.to_string();
                return true;
            }
            false
        }
        UiNode::Text { id, content, .. } => {
            if id == target_id {
                *content = new_label.to_string();
                return true;
            }
            false
        }
        UiNode::VStack { children, .. }
        | UiNode::HStack { children, .. }
        | UiNode::Grid { children, .. }
        | UiNode::Form { children, .. } => children
            .iter_mut()
            .any(|c| rename_node_recursive(c, target_id, new_label)),
        UiNode::List { item_template, .. } => {
            rename_node_recursive(item_template, target_id, new_label)
        }
        UiNode::TabGroup { tabs, .. } => tabs
            .iter_mut()
            .any(|t| rename_node_recursive(&mut t.content, target_id, new_label)),
        _ => false,
    }
}

/// Construct a [`DirectAppEditPatch`] from either a full `DirectAppEditPatch` JSON object
/// or flat `edit_micro_app_direct` FunctionGemma tool arguments.
pub fn direct_edit_patch_from_tool_args(args: &serde_json::Value) -> DirectAppEditPatch {
    // First parse any directly matching DirectAppEditPatch fields (title, description,
    // accent_hex, layout_template, compact_columns, tablet_columns, rename_node,
    // remove_node_id, add_quick_card).
    let mut patch: DirectAppEditPatch = serde_json::from_value(args.clone()).unwrap_or_default();

    let Some(obj) = args.as_object() else {
        return patch;
    };

    // Tolerate flat string layout_template in case deserialization skipped another field.
    if patch.layout_template.is_none() {
        if let Some(lt_str) = obj
            .get("layout_template")
            .and_then(serde_json::Value::as_str)
        {
            patch.layout_template = serde_json::from_value(serde_json::Value::String(
                lt_str.trim().to_ascii_lowercase(),
            ))
            .ok();
        }
    }

    // Flat rename_node_id + rename_node_label fields from FunctionGemma tool calls.
    if patch.rename_node.is_none() {
        if let (Some(nid), Some(lbl)) = (
            obj.get("rename_node_id")
                .and_then(serde_json::Value::as_str),
            obj.get("rename_node_label")
                .and_then(serde_json::Value::as_str),
        ) {
            let nid = nid.trim();
            let lbl = lbl.trim();
            if !nid.is_empty() && !lbl.is_empty() {
                patch.rename_node = Some((nid.to_string(), lbl.to_string()));
            }
        }
    }

    // Flat quick_card_* fields from FunctionGemma tool calls.
    if patch.add_quick_card.is_none() {
        if let Some(qc_title) = obj
            .get("quick_card_title")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let qc_kind = obj
                .get("quick_card_kind")
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("note");
            let qc_body = obj
                .get("quick_card_body")
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(qc_title);
            let qc_suffix = obj
                .get("quick_card_id_suffix")
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| sanitize_id_slug(qc_title));
            let qc_duration = obj
                .get("quick_card_duration_seconds")
                .and_then(serde_json::Value::as_u64)
                .map(|v| v.clamp(10, 86_400) as u32);
            patch.add_quick_card = Some(QuickCardSpec {
                id_suffix: qc_suffix,
                title: qc_title.to_string(),
                subtitle: obj
                    .get("quick_card_subtitle")
                    .and_then(serde_json::Value::as_str)
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty()),
                kind: qc_kind.to_ascii_lowercase(),
                body: qc_body.to_string(),
                duration_seconds: qc_duration,
            });
        }
    }

    // Also pull string/integer fallbacks cleanly if full deser partially failed.
    if patch.title.is_none() {
        patch.title = obj
            .get("title")
            .and_then(serde_json::Value::as_str)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
    }
    if patch.description.is_none() {
        patch.description = obj
            .get("description")
            .and_then(serde_json::Value::as_str)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
    }
    if patch.accent_hex.is_none() {
        patch.accent_hex = obj
            .get("accent_hex")
            .and_then(serde_json::Value::as_str)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
    }
    if patch.compact_columns.is_none() {
        patch.compact_columns = obj
            .get("compact_columns")
            .and_then(serde_json::Value::as_u64)
            .map(|v| v.clamp(1, 4) as u8);
    }
    if patch.tablet_columns.is_none() {
        patch.tablet_columns = obj
            .get("tablet_columns")
            .and_then(serde_json::Value::as_u64)
            .map(|v| v.clamp(1, 6) as u8);
    }
    if patch.remove_node_id.is_none() {
        patch.remove_node_id = obj
            .get("remove_node_id")
            .and_then(serde_json::Value::as_str)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
    }
    if patch.ambient_mood.is_none() {
        patch.ambient_mood = obj
            .get("ambient_mood")
            .and_then(serde_json::Value::as_str)
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());
    }
    if patch.add_local_export.is_none() {
        patch.add_local_export = obj
            .get("add_local_export")
            .and_then(serde_json::Value::as_bool);
    }

    patch
}

/// Apply a [`DirectAppEditPatch`] purely in memory and validate under `SovereignDeviceOnly`.
pub fn apply_direct_user_edit_to_bundle(
    base: &MicroAppBundle,
    patch: &DirectAppEditPatch,
) -> Result<(MicroAppBundle, Vec<String>), DefaultAppScaffoldError> {
    if crate::medical_templates::is_layout_locked_app_id(&base.id) {
        return Err(DefaultAppScaffoldError::LayoutLocked {
            app_id: base.id.clone(),
        });
    }
    let mut edited = base.clone();
    let mut changes = Vec::new();

    if let Some(title) = &patch.title {
        let trimmed = title.trim();
        if !trimmed.is_empty() {
            edited.title = trimmed.to_string();
            changes.push(format!("title={trimmed}"));
        }
    }
    if let Some(desc) = &patch.description {
        let trimmed = desc.trim();
        if !trimmed.is_empty() {
            edited.description = trimmed.to_string();
            changes.push("description_updated".to_string());
        }
    }
    if let Some(hex) = &patch.accent_hex {
        let trimmed = hex.trim();
        if trimmed.len() == 7
            && trimmed.starts_with('#')
            && trimmed[1..].chars().all(|c| c.is_ascii_hexdigit())
        {
            edited.accent_hex = Some(trimmed.to_string());
            changes.push(format!("accent={trimmed}"));
        }
    }
    if let Some(lt) = patch.layout_template {
        edited.layout_template = Some(lt);
        changes.push(format!("layout_template={}", lt.wire_name()));
    }
    if (patch.compact_columns.is_some() || patch.tablet_columns.is_some())
        && patch_grid_columns(
            &mut edited.ui_tree,
            patch.compact_columns,
            patch.tablet_columns,
        )
    {
        changes.push(format!(
            "grid_columns=compact:{:?},tablet:{:?}",
            patch.compact_columns, patch.tablet_columns
        ));
    }
    if let Some((target_id, new_label)) = &patch.rename_node {
        if !new_label.trim().is_empty()
            && rename_node_recursive(&mut edited.ui_tree, target_id, new_label.trim())
        {
            changes.push(format!("renamed:{target_id}"));
        }
    }
    if let Some(remove_id) = &patch.remove_node_id {
        if let UiNode::VStack { children, .. } = &mut edited.ui_tree {
            let before = children.len();
            children.retain(|c| c.id() != remove_id);
            if children.len() < before {
                changes.push(format!("removed:{remove_id}"));
            }
        }
    }
    if let Some(card) = &patch.add_quick_card {
        let slug = sanitize_id_slug(&card.id_suffix);
        let card_id = format!("user_card_{slug}");
        let child = match card.kind.trim().to_ascii_lowercase().as_str() {
            "timer" => UiNode::Timer {
                id: format!("user_timer_{slug}"),
                label: card.body.clone(),
                duration_seconds: card.duration_seconds.unwrap_or(300).clamp(10, 86_400),
                on_complete_action_id: None,
            },
            "metric" => UiNode::Metric {
                id: format!("user_metric_{slug}"),
                label: card.body.clone(),
                value_key: format!("user_val_{slug}"),
                unit: None,
                trend_key: None,
            },
            "progress" => UiNode::ProgressBar {
                id: format!("user_prog_{slug}"),
                label: card.body.clone(),
                value_key: format!("user_prog_val_{slug}"),
                goal: f64::from(card.duration_seconds.unwrap_or(100).max(1)),
                unit: None,
                accent_hex: edited.accent_hex.clone(),
            },
            "checklist" => {
                let col_name = format!("user_chk_{slug}");
                let toggle_id = format!("toggle_user_chk_{slug}");
                let add_id = format!("add_user_chk_{slug}");
                if !edited
                    .swl_workflow
                    .actions
                    .iter()
                    .any(|a| a.id() == toggle_id)
                {
                    edited
                        .swl_workflow
                        .actions
                        .push(SwlAction::ToggleRecordField {
                            id: toggle_id.clone(),
                            collection: col_name.clone(),
                            key_field: "item".to_string(),
                            field: "done".to_string(),
                        });
                }
                if !edited.swl_workflow.actions.iter().any(|a| a.id() == add_id) {
                    edited.swl_workflow.actions.push(SwlAction::AppendRecord {
                        id: add_id.clone(),
                        collection: col_name.clone(),
                        fields: vec!["item".to_string(), "done".to_string()],
                    });
                }
                UiNode::Checklist {
                    id: format!("user_checklist_{slug}"),
                    title: card.body.clone(),
                    collection: col_name,
                    label_field: "item".to_string(),
                    checked_field: "done".to_string(),
                    toggle_action_id: toggle_id,
                    add_action_id: Some(add_id),
                }
            }
            _ => UiNode::Markdown {
                id: format!("user_md_{slug}"),
                content: card.body.clone(),
            },
        };
        let new_card = UiNode::Card {
            id: card_id.clone(),
            title: card.title.clone(),
            subtitle: card.subtitle.clone(),
            children: vec![child],
        };
        if let UiNode::VStack { children, .. } = &mut edited.ui_tree {
            children.retain(|c| c.id() != card_id);
            children.push(new_card);
        }
        changes.push(format!("added_card:{card_id}"));
    }

    if let Some(mood) = &patch.ambient_mood {
        let curve = match mood.trim().to_ascii_lowercase().as_str() {
            "calm_growth" | "rising" => Some(AmbientCurveBackdrop {
                normalized_points: vec![0.22, 0.36, 0.50, 0.66, 0.80, 0.92],
                polarity: CurvePolarity::Rising,
                intensity: 0.12,
                observed_subject: Some("calm_growth".to_string()),
                window_label: Some("7d".to_string()),
            }),
            "steady_focus" | "flat" => Some(AmbientCurveBackdrop {
                normalized_points: vec![0.48, 0.50, 0.52, 0.50, 0.51, 0.50],
                polarity: CurvePolarity::Flat,
                intensity: 0.08,
                observed_subject: Some("steady_focus".to_string()),
                window_label: Some("24h".to_string()),
            }),
            "warm_alert" | "volatile" => Some(AmbientCurveBackdrop {
                normalized_points: vec![0.25, 0.80, 0.35, 0.85, 0.40, 0.72],
                polarity: CurvePolarity::Volatile,
                intensity: 0.12,
                observed_subject: Some("warm_alert".to_string()),
                window_label: Some("24h".to_string()),
            }),
            "night_recovery" | "drawdown" => Some(AmbientCurveBackdrop {
                normalized_points: vec![0.84, 0.72, 0.58, 0.45, 0.32, 0.24],
                polarity: CurvePolarity::Drawdown,
                intensity: 0.10,
                observed_subject: Some("night_recovery".to_string()),
                window_label: Some("24h".to_string()),
            }),
            _ => None,
        };
        if let Some(backdrop) = curve {
            edited.ambient_curve = Some(backdrop);
            changes.push(format!("ambient_mood={}", mood.trim()));
        }
    }

    if patch.add_local_export == Some(true) {
        let export_action_id = "user_export_local_csv".to_string();
        let target_collection = edited
            .swl_workflow
            .actions
            .iter()
            .find_map(|a| match a {
                SwlAction::AppendRecord { collection, .. } => Some(collection.clone()),
                _ => None,
            })
            .unwrap_or_else(|| "entries".to_string());
        if !edited
            .swl_workflow
            .actions
            .iter()
            .any(|a| a.id() == export_action_id)
        {
            edited
                .swl_workflow
                .actions
                .push(SwlAction::ExportLocalFile {
                    id: export_action_id.clone(),
                    collection: target_collection,
                    format: ExportFormat::Csv,
                });
        }
        let export_card_id = "user_card_local_export".to_string();
        let export_card = UiNode::Card {
            id: export_card_id.clone(),
            title: "Offline Export".to_string(),
            subtitle: Some("Strictly local CSV · 0 B cloud egress".to_string()),
            children: vec![UiNode::Button {
                id: "btn_user_export_local_csv".to_string(),
                label: "Export Local CSV".to_string(),
                action_id: export_action_id,
                style: Some("secondary".to_string()),
            }],
        };
        if let UiNode::VStack { children, .. } = &mut edited.ui_tree {
            children.retain(|c| c.id() != export_card_id);
            children.push(export_card);
        }
        changes.push("added_local_export_csv".to_string());
    }

    edited.version = base.version.saturating_add(1);
    validate_micro_app_bundle(&edited, PrivacyMode::SovereignDeviceOnly)?;
    Ok((edited, changes))
}

/// Apply a [`DirectAppEditPatch`] to an installed micro-app in `vault`, saving an immutable
/// pre-mutation snapshot (`snapshots/v<N>.enc`) and preserving 100% of encrypted user records.
pub fn apply_direct_user_edit_in_vault(
    vault: &EncryptedVault,
    app_id: &str,
    patch: &DirectAppEditPatch,
) -> Result<DirectAppEditReceipt, DefaultAppScaffoldError> {
    let current = vault.load_bundle(app_id)?;
    let previous_version = current.version;
    let (candidate, applied_changes) = apply_direct_user_edit_to_bundle(&current, patch)?;
    let saved = vault.put_or_upgrade_bundle(candidate, PrivacyMode::SovereignDeviceOnly)?;
    let store = vault.load_data(&saved.id)?;
    let rendered_state = render_app_state(&saved, &store, None, None);

    Ok(DirectAppEditReceipt {
        app_id: saved.id.clone(),
        previous_version,
        new_version: saved.version,
        applied_changes,
        bundle: saved,
        rendered_state,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grammar::normalize_lfm3_bundle_json;
    use crate::peripherals::{
        GrantScope, PeripheralGrant, PeripheralInterface, PeripheralPolicyEngine,
    };
    use crate::runtime::{execute_action_with_peripherals, ActionDispatchRequest};
    use serde_json::Value;
    use std::collections::BTreeMap;

    struct TempVaultDir(std::path::PathBuf);
    impl Drop for TempVaultDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn test_vault(tag: &str) -> (TempVaultDir, EncryptedVault) {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "selfware_default_scaffolds_{tag}_{}_{unique}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let key = EncryptedVault::generate_device_key();
        let vault =
            EncryptedVault::open_with_zeroizing_key(&dir, key).expect("open encrypted vault");
        (TempVaultDir(dir), vault)
    }

    #[test]
    fn all_10_scaffolds_and_30_pathways_validate_and_compose_cleanly() {
        let catalog = list_default_app_scaffolds("Q8_0");
        assert_eq!(
            catalog.len(),
            10,
            "expected exactly 10 default phone app scaffolds"
        );

        let mut seen_layouts = HashSet::new();
        let mut seen_ui_types = HashSet::new();
        let mut seen_action_types = HashSet::new();

        fn collect_types(node: &UiNode, ui_types: &mut HashSet<String>) {
            if let Ok(val) = serde_json::to_value(node) {
                if let Some(t) = val.get("type").and_then(Value::as_str) {
                    ui_types.insert(t.to_string());
                }
            }
            match node {
                UiNode::VStack { children, .. }
                | UiNode::HStack { children, .. }
                | UiNode::Grid { children, .. }
                | UiNode::Card { children, .. }
                | UiNode::Form { children, .. } => {
                    for c in children {
                        collect_types(c, ui_types);
                    }
                }
                UiNode::List { item_template, .. } => collect_types(item_template, ui_types),
                UiNode::TabGroup { tabs, .. } => {
                    for t in tabs {
                        collect_types(&t.content, ui_types);
                    }
                }
                _ => {}
            }
        }

        for spec in &catalog {
            assert_eq!(
                spec.pathways.len(),
                3,
                "scaffold {} must define exactly 3 evolution pathways",
                spec.scaffold_id
            );
            validate_micro_app_bundle(&spec.starting_bundle, PrivacyMode::SovereignDeviceOnly)
                .unwrap_or_else(|e| panic!("v1 scaffold {} invalid: {e}", spec.scaffold_id));

            // Round-trip through LFM3 grammar normalizer to verify strict grammar parity.
            let raw_val = serde_json::to_value(&spec.starting_bundle).expect("serialize v1");
            let normalized_val =
                normalize_lfm3_bundle_json(&raw_val, "functiongemma-270m-it-onnx-gqa", None);
            let normalized: MicroAppBundle =
                serde_json::from_value(normalized_val).unwrap_or_else(|e| {
                    panic!(
                        "v1 scaffold {} grammar normalize failed: {e}",
                        spec.scaffold_id
                    )
                });
            assert_eq!(normalized.id, spec.scaffold_id);

            if let Some(lt) = spec.starting_bundle.layout_template {
                seen_layouts.insert(lt.wire_name().to_string());
            }
            collect_types(&spec.starting_bundle.ui_tree, &mut seen_ui_types);
            for a in &spec.starting_bundle.swl_workflow.actions {
                if let Some(t) = serde_json::to_value(a)
                    .ok()
                    .and_then(|v| v.get("type").and_then(Value::as_str).map(str::to_string))
                {
                    seen_action_types.insert(t);
                }
            }

            // 1. Validate each pathway independently from v1.
            for pw in &spec.pathways {
                let (evolved, pw_spec) =
                    apply_evolution_pathway_to_bundle(&spec.starting_bundle, &pw.pathway_id)
                        .unwrap_or_else(|e| {
                            panic!(
                                "pathway {} on {} failed: {e}",
                                pw.pathway_id, spec.scaffold_id
                            )
                        });
                assert_eq!(evolved.version, 2);
                assert_eq!(pw_spec.pathway_id, pw.pathway_id);
                assert_eq!(
                    active_pathways_on_bundle(&evolved),
                    vec![pw.pathway_id.clone()]
                );
                validate_micro_app_bundle(&evolved, PrivacyMode::SovereignDeviceOnly)
                    .unwrap_or_else(|e| {
                        panic!(
                            "evolved {}+{} invalid: {e}",
                            spec.scaffold_id, pw.pathway_id
                        )
                    });
            }

            // 2. Validate full 3-pathway stacked composition (v1 -> v2 -> v3 -> v4)!
            let mut stacked = spec.starting_bundle.clone();
            for (idx, pw) in spec.pathways.iter().enumerate() {
                let (next, _) = apply_evolution_pathway_to_bundle(&stacked, &pw.pathway_id)
                    .unwrap_or_else(|e| {
                        panic!(
                            "stacked pathway #{} ({}) on {} failed: {e}",
                            idx + 1,
                            pw.pathway_id,
                            spec.scaffold_id
                        )
                    });
                stacked = next;
                assert_eq!(stacked.version, (idx as u64) + 2);
                // Re-applying same pathway must be rejected cleanly.
                let dup = apply_evolution_pathway_to_bundle(&stacked, &pw.pathway_id);
                assert!(matches!(
                    dup,
                    Err(DefaultAppScaffoldError::PathwayAlreadyApplied { .. })
                ));
            }
            assert_eq!(active_pathways_on_bundle(&stacked).len(), 3);
            collect_types(&stacked.ui_tree, &mut seen_ui_types);
            for a in &stacked.swl_workflow.actions {
                if let Some(t) = serde_json::to_value(a)
                    .ok()
                    .and_then(|v| v.get("type").and_then(Value::as_str).map(str::to_string))
                {
                    seen_action_types.insert(t);
                }
            }
        }

        // Verify full layout template coverage (all 6 layout presets used!).
        assert_eq!(
            seen_layouts.len(),
            6,
            "all 6 AppLayoutTemplates must be represented"
        );
        // Verify broad canonical widget coverage across the 10 apps + 30 pathways (at least 23/25).
        assert!(
            seen_ui_types.len() >= 23,
            "expected rich UiNode coverage across scaffolds+pathways, got {}: {:?}",
            seen_ui_types.len(),
            seen_ui_types
        );
        // Verify core action diversity (Append, ComputeSummary, SpeakText, ExportLocalFile, Delete, Toggle, SetStateValue, InvokePeripheral).
        assert!(
            seen_action_types.len() >= 8,
            "expected >= 8 distinct SwlAction types across scaffolds+pathways, got {:?}",
            seen_action_types
        );
    }

    #[test]
    fn vault_e2e_install_evolve_compose_execute_actions_and_rollback_preserves_data() {
        let (_tmp, vault) = test_vault("default_apps_e2e");

        for &id in DefaultAppScaffoldId::ALL {
            let (v1, state_v1, pathways) =
                install_default_app_scaffold(&vault, id.as_str(), "Q8_0", true)
                    .unwrap_or_else(|e| panic!("install {} failed: {e}", id.as_str()));
            assert_eq!(v1.version, 1);
            assert_eq!(state_v1.app_id, id.as_str());
            assert_eq!(pathways.len(), 3);

            // Capture baseline record counts across all seeded collections.
            let initial_data = vault.load_data(id.as_str()).expect("load initial data");
            assert!(
                !initial_data.records.is_empty(),
                "{} should seed demo data",
                id.as_str()
            );

            // Evolve v1 -> Pathway A (v2) -> Pathway B (v3) -> Pathway C (v4).
            let r_a = evolve_default_app_pathway(&vault, id.as_str(), &pathways[0].pathway_id)
                .expect("evolve pathway A");
            assert_eq!(r_a.previous_version, 1);
            assert_eq!(r_a.new_version, 2);
            assert_eq!(r_a.active_pathways, vec![pathways[0].pathway_id.clone()]);

            let r_b = evolve_default_app_pathway(&vault, id.as_str(), &pathways[1].pathway_id)
                .expect("evolve pathway B");
            assert_eq!(r_b.new_version, 3);
            assert_eq!(r_b.active_pathways.len(), 2);

            let r_c = evolve_default_app_pathway(&vault, id.as_str(), &pathways[2].pathway_id)
                .expect("evolve pathway C");
            assert_eq!(r_c.new_version, 4);
            assert_eq!(r_c.active_pathways.len(), 3);

            // Rollback cleanly to v1 snapshot and verify user data survived intact!
            let rolled = vault
                .rollback_to_version(id.as_str(), 1)
                .expect("rollback to v1");
            assert_eq!(rolled.version, 1);
            assert!(
                active_pathways_on_bundle(&rolled).is_empty(),
                "rollback to v1 must clear evolved pathway cards"
            );
            let after_data = vault
                .load_data(id.as_str())
                .expect("load data after rollback");
            assert_eq!(
                after_data.records,
                initial_data.records,
                "user records must survive evolution + rollback intact for {}",
                id.as_str()
            );

            // Branch directly into Pathway C from rolled-back v1!
            let branch_c = evolve_default_app_pathway(&vault, id.as_str(), &pathways[2].pathway_id)
                .expect("branch directly into pathway C after rollback");
            assert_eq!(
                branch_c.active_pathways,
                vec![pathways[2].pathway_id.clone()]
            );
        }

        // Execute live SWL actions (AppendRecord + InvokePeripheral with grant + ExportLocalFile) on evolved Health app.
        let (_v1, _, pathways) =
            install_default_app_scaffold(&vault, "default_health_ble", "Q8_0", true)
                .expect("reinstall health");
        let _ = evolve_default_app_pathway(&vault, "default_health_ble", &pathways[1].pathway_id)
            .expect("evolve ble pathway");
        let evolved_health =
            evolve_default_app_pathway(&vault, "default_health_ble", &pathways[2].pathway_id)
                .expect("evolve export pathway")
                .bundle;

        // 1. Append a new blood pressure reading and verify guardrail rejection on invalid BP.
        let mut bad_inputs = BTreeMap::new();
        bad_inputs.insert("day".to_string(), json!("Fri"));
        bad_inputs.insert("systolic".to_string(), json!(999.0));
        bad_inputs.insert("heart_rate".to_string(), json!(66.0));
        bad_inputs.insert("temp_c".to_string(), json!(36.7));
        let bad_res = execute_action_with_peripherals(
            &vault,
            &evolved_health,
            &ActionDispatchRequest {
                action_id: "log_vital".to_string(),
                inputs: bad_inputs,
                search_query: None,
                active_tab: None,
            },
            None,
            1_000,
            true,
            PrivacyMode::SovereignDeviceOnly,
        );
        assert!(
            bad_res.is_err(),
            "BP=999 must be rejected by NumericRange guardrail"
        );

        let mut ok_inputs = BTreeMap::new();
        ok_inputs.insert("day".to_string(), json!("Fri"));
        ok_inputs.insert("systolic".to_string(), json!(116.0));
        ok_inputs.insert("heart_rate".to_string(), json!(61.0));
        ok_inputs.insert("temp_c".to_string(), json!(36.6));
        let ok_res = execute_action_with_peripherals(
            &vault,
            &evolved_health,
            &ActionDispatchRequest {
                action_id: "log_vital".to_string(),
                inputs: ok_inputs,
                search_query: None,
                active_tab: None,
            },
            None,
            1_050,
            true,
            PrivacyMode::SovereignDeviceOnly,
        )
        .expect("valid vital log must succeed");
        assert_eq!(ok_res.rendered_state.collections["vitals"].len(), 5);

        // 2. Invoke BLE peripheral action with explicit allowlisted grant.
        let mut peripherals = PeripheralPolicyEngine::new();
        peripherals
            .authorize(PeripheralGrant {
                app_id: "default_health_ble".to_string(),
                interface: PeripheralInterface::BleGatt,
                scope: GrantScope::ForegroundSession,
                granted_at_ms: 1_000,
                expires_at_ms: None,
                allowed_ble_services: vec![
                    "0x180D".to_string(),
                    "0x1809".to_string(),
                    "0x181D".to_string(),
                ],
                allowed_usb_vids: Vec::new(),
                user_confirmed: true,
            })
            .expect("grant ble_gatt");

        let ble_res = execute_action_with_peripherals(
            &vault,
            &evolved_health,
            &ActionDispatchRequest {
                action_id: "read_ble_hr".to_string(),
                inputs: BTreeMap::new(),
                search_query: None,
                active_tab: None,
            },
            Some(&mut peripherals),
            1_100,
            true,
            PrivacyMode::SovereignDeviceOnly,
        )
        .expect("authorized BLE GATT characteristic read must succeed");
        assert_eq!(
            ble_res.rendered_state.state_values["latest_hr_bpm"]["authorized"],
            true
        );
        assert_eq!(
            ble_res.rendered_state.state_values["latest_hr_bpm"]["cloud_egress_bytes"],
            0
        );

        // 3. Export 1-page offline clinician Markdown handout inside sandbox.
        let exp_res = execute_action_with_peripherals(
            &vault,
            &evolved_health,
            &ActionDispatchRequest {
                action_id: "export_vitals_md".to_string(),
                inputs: BTreeMap::new(),
                search_query: None,
                active_tab: None,
            },
            Some(&mut peripherals),
            1_200,
            true,
            PrivacyMode::SovereignDeviceOnly,
        )
        .expect("clinician markdown export must succeed");
        assert!(exp_res.export_path.is_some());
    }

    #[test]
    fn hardware_adaptive_substitution_and_direct_user_edit_with_rollback() {
        use crate::peripherals::{
            AdapterPowerState, CameraInventorySummary, InterfaceStatus, OsPermissionStatus,
        };
        let (_dir, vault) = test_vault("adaptive_and_edit");

        // Real iPad / Galaxy Tab hardware inventory: no NFC, no Taptic Engine, no Barometer.
        let tablet_inv = DevicePeripheralInventory {
            platform: "ios".to_string(),
            os_version: "26.6".to_string(),
            probed_at_ms: 1_000,
            interfaces: vec![
                InterfaceStatus {
                    interface: PeripheralInterface::NfcNdef,
                    availability: InterfaceAvailability::HardwareAbsent,
                    permission: OsPermissionStatus::NotApplicable,
                    detail: Some("ipad_no_nfc".to_string()),
                },
                InterfaceStatus {
                    interface: PeripheralInterface::Haptics,
                    availability: InterfaceAvailability::HardwareAbsent,
                    permission: OsPermissionStatus::NotApplicable,
                    detail: Some("ipad_no_taptic_engine".to_string()),
                },
                InterfaceStatus {
                    interface: PeripheralInterface::EnvironmentSensors,
                    availability: InterfaceAvailability::HardwareAbsent,
                    permission: OsPermissionStatus::NotApplicable,
                    detail: Some("tab_no_barometer".to_string()),
                },
            ],
            cameras: CameraInventorySummary::default(),
            ble_state: AdapterPowerState::On,
            nfc_state: AdapterPowerState::Unsupported,
            usb_host_supported: false,
            attached_usb_count: 0,
            sensor_names: Vec::new(),
            strongbox_or_secure_enclave: true,
            hardware_biometric_enrolled: false,
            airgap_verified: false,
        };

        // 1. Evolve Reminders + NFC Pathway B and verify NFC + Haptics adapt cleanly for iPad/Tablet.
        let (_v1, _, pathways) =
            install_default_app_scaffold(&vault, "default_reminders_nfc", "Q8_0", true)
                .expect("install reminders");
        let mut evolved =
            evolve_default_app_pathway(&vault, "default_reminders_nfc", &pathways[1].pathway_id)
                .expect("evolve nfc pathway")
                .bundle;
        let adaptations = adapt_bundle_to_device_inventory(&mut evolved, &tablet_inv);
        assert!(
            adaptations
                .iter()
                .any(|a| a.contains("nfc_ndef->camera_optical")),
            "expected NFC fallback to camera_optical, got {adaptations:?}"
        );
        assert!(
            adaptations
                .iter()
                .any(|a| a.contains("haptics->visual_pulse")),
            "expected haptics fallback to visual_pulse, got {adaptations:?}"
        );
        validate_micro_app_bundle(&evolved, PrivacyMode::SovereignDeviceOnly)
            .expect("adapted bundle must remain valid under SovereignDeviceOnly");

        // 2. Direct in-place user edit (title, accent, template, columns, rename, quick card) + rollback.
        let before_records = vault
            .load_data("default_reminders_nfc")
            .expect("load seeded reminders")
            .records;
        let edit_receipt = apply_direct_user_edit_in_vault(
            &vault,
            "default_reminders_nfc",
            &DirectAppEditPatch {
                title: Some("My Tablet Pantry Hub".to_string()),
                description: Some("Customized for iPad split view".to_string()),
                accent_hex: Some("#10B981".to_string()),
                layout_template: Some(AppLayoutTemplate::MasterDetailSplit),
                compact_columns: Some(1),
                tablet_columns: Some(3),
                rename_node: Some(("s_card_tasks".to_string(), "Kitchen Checklist".to_string())),
                remove_node_id: None,
                add_quick_card: Some(QuickCardSpec {
                    id_suffix: "tea_steep".to_string(),
                    title: "Tea Steep Timer".to_string(),
                    subtitle: Some("Added by user".to_string()),
                    kind: "timer".to_string(),
                    body: "Oolong Steep".to_string(),
                    duration_seconds: Some(180),
                }),
                ..Default::default()
            },
        )
        .expect("direct user edit must succeed");
        assert_eq!(edit_receipt.bundle.title, "My Tablet Pantry Hub");
        assert_eq!(edit_receipt.bundle.accent_hex.as_deref(), Some("#10B981"));
        assert_eq!(
            edit_receipt.bundle.layout_template,
            Some(AppLayoutTemplate::MasterDetailSplit)
        );
        assert!(edit_receipt
            .applied_changes
            .iter()
            .any(|c| c == "added_card:user_card_tea_steep"));
        let after_records = vault
            .load_data("default_reminders_nfc")
            .expect("load records after direct edit")
            .records;
        assert_eq!(
            after_records, before_records,
            "direct edit must preserve 100% of records"
        );

        // Rollback cleanly to previous version and verify title + records restored.
        let rolled = vault
            .rollback_to_version("default_reminders_nfc", edit_receipt.previous_version)
            .expect("rollback direct edit");
        assert_eq!(rolled.version, edit_receipt.previous_version);
        assert_ne!(rolled.title, "My Tablet Pantry Hub");
        assert_eq!(
            vault.load_data("default_reminders_nfc").unwrap().records,
            before_records
        );

        // 3. Rule 5 sweep: layout_lock medical templates must reject direct in-place edits.
        let mut locked_bundle =
            build_scaffold_bundle(DefaultAppScaffoldId::HealthBle, "RotatedQ4_0");
        locked_bundle.id = "elder_eob_scam_shield".to_string();
        let err = apply_direct_user_edit_to_bundle(
            &locked_bundle,
            &DirectAppEditPatch {
                accent_hex: Some("#0F766E".to_string()),
                ..Default::default()
            },
        )
        .expect_err("layout_locked micro-app must reject DirectAppEditPatch");
        assert!(matches!(err, DefaultAppScaffoldError::LayoutLocked { .. }));
    }
}
