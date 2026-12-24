//! Medical Use-Case Mini-App Templates, Compiled Deterministic Clinical Math,
//! Elder HAL Firewall, Burnable Confidant Semantics, and Clinical Model Routing (M4 / R3).
//!
//! All medical mini-apps maintain `0 B` post-download cloud egress, enforce strict HAI-DEF
//! educational / clinician-discussion-prep framing (`check_no_unapproved_dosing` +
//! `RedFlagUrgencyEvaluator`), and execute all safety-critical pediatric dosing and
//! polypharmacy lockout arithmetic in compiled deterministic Rust (never LLM-generated).

use std::collections::BTreeMap;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use thiserror::Error;
use zeroize::Zeroize;

use crate::engine::{
    assess_medgemma_e4b_capability_with_thermal_provenance, MedGemmaE4bCapability,
    MedGemmaE4bResidencyTier, MobileThermalLevel,
};
use crate::health_diagnostics::{
    check_no_unapproved_dosing, validate_multimodal_params, CalibrationProfile,
    EphemeralHealthSession, HealthDiagnosticsError, RedFlagUrgencyEvaluator, UrgentEscalation,
};
use crate::layout::{AppLayoutTemplate, ResponsiveColumns};
use crate::micro_app::{
    validate_micro_app_bundle, ExportFormat, GuardrailCheck, GuardrailRule, MicroAppBundle,
    SummaryOp, SwlAction, SwlMobileWorkflow, SwlTrigger, TabItem, TableColumn, UiNode,
};
use crate::model_compatibility::{parse_normalized_platform, NormalizedPlatform};
use crate::neural::MobileNeuralRuntime;
use crate::peripherals::{PeripheralInterface, PeripheralPolicyEngine};
use crate::privacy::{PrivacyMode, HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER};
use crate::runtime::{
    execute_action_with_peripherals, render_app_state, ActionDispatchRequest, RenderedAppState,
};
use crate::vault::{EncryptedVault, MicroAppDataStore};
use crate::voice_router::{
    build_phone_tooling_prompt_with_policy, extract_accent_hex, mobile_kv_precision_label,
    plan_mobile_runtime, route_voice_intent_deterministic_with_active, DeviceServiceMap,
    MobileDeviceProfile, MobilePlatform, ModelTier, ThermalState, MOBILE_KV_PRECISION,
    TIER1_ROUTER_MODEL_ID, TIER2_BUILDER_MODEL_ID,
};
use crate::workspace_scm::{CommitReceipt, WorkspaceScm};

/// Blocked native capabilities enforced by the Elder EOB / Scam Shield HAL firewall.
pub const ELDER_EOB_BLOCKED_CAPABILITIES: [&str; 5] = [
    "webview",
    "qr_url_launch",
    "sms_send",
    "tel_dialer",
    "external_browser",
];

/// URI schemes unconditionally blocked by the Elder EOB / Scam Shield HAL firewall.
pub const ELDER_EOB_BLOCKED_URI_SCHEMES: [&str; 47] = [
    "http:",
    "https:",
    "tel:",
    "telprompt:",
    "facetime:",
    "facetime-audio:",
    "facetime-video:",
    "callto:",
    "sms:",
    "smsto:",
    "mms:",
    "mailto:",
    "javascript:",
    "intent:",
    "data:",
    "vbscript:",
    "file:",
    "market:",
    "whatsapp:",
    "tg:",
    "telegram:",
    "skype:",
    "sip:",
    "sips:",
    "viber:",
    "sgnl:",
    "signal:",
    "weixin:",
    "wechat:",
    "line:",
    "geo:",
    "content:",
    "about:",
    "blob:",
    "fb-messenger:",
    "zoommtg:",
    "discord:",
    "slack:",
    "ftp:",
    "sftp:",
    "webcal:",
    "upi:",
    "solana:",
    "phantom:",
    "itms:",
    "itms-apps:",
    "itms-services:",
];

/// OS/HAL command names unconditionally blocked by the Elder EOB / Scam Shield HAL firewall.
pub const ELDER_EOB_BLOCKED_COMMANDS: [&str; 12] = [
    "open_webview",
    "launch_url",
    "launch_qr_url",
    "send_sms",
    "dial_tel",
    "tel_dial",
    "open_browser",
    "webview",
    "qr_url_launch",
    "sms_send",
    "tel_dialer",
    "external_browser",
];

/// Mandatory paper-contact fallback notice emitted by Elder EOB / Scam Shield on ambiguity.
pub const ELDER_SAFE_DEFAULT_NOTICE: &str = "Do not pay; call your paper family contact.";

/// Closed catalog of the 6 specialized sovereign medical mini-app templates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MedicalTemplateId {
    /// #1 Air-Gapped Reproductive, Maternal & Perimenopause Clinical/Lab Vault.
    ClinicalLabVault,
    /// #2 Zero-Menu NFC Polypharmacy, Pill-Spacing & Caregiver Shift-Handoff Slate.
    PolypharmacySlate,
    /// #3 3 AM Hands-Free Pediatric Fever, Alternating-Dose & Nursery Command Board.
    PediatricFeverBoard,
    /// #4 Off-the-Record Cardiometabolic, Bloodwork & Specialist Visit Vault.
    CardiometabolicVault,
    /// #6 Zero-Egress Elder Mail, Medicare-EOB & Phone-Scam Shield (HAL firewall).
    ElderEobScamShield,
    /// #9 Burnable Quiet Room / Confidant & Haptic Somatic Grounding Black Box.
    BurnableConfidant,
}

impl MedicalTemplateId {
    /// Complete ordered list of all 6 medical mini-app template identifiers.
    pub const ALL: [Self; 6] = [
        Self::ClinicalLabVault,
        Self::PolypharmacySlate,
        Self::PediatricFeverBoard,
        Self::CardiometabolicVault,
        Self::ElderEobScamShield,
        Self::BurnableConfidant,
    ];

    /// Canonical `snake_case` `app_id` slug (`[a-z0-9_-]{1,48}`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ClinicalLabVault => "clinical_lab_vault",
            Self::PolypharmacySlate => "polypharmacy_slate",
            Self::PediatricFeverBoard => "pediatric_fever_board",
            Self::CardiometabolicVault => "cardiometabolic_vault",
            Self::ElderEobScamShield => "elder_eob_scam_shield",
            Self::BurnableConfidant => "burnable_confidant",
        }
    }

    /// Parse a canonical template identifier string (case-insensitive, trimmed).
    pub fn from_id(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "clinical_lab_vault" => Some(Self::ClinicalLabVault),
            "polypharmacy_slate" => Some(Self::PolypharmacySlate),
            "pediatric_fever_board" => Some(Self::PediatricFeverBoard),
            "cardiometabolic_vault" => Some(Self::CardiometabolicVault),
            "elder_eob_scam_shield" => Some(Self::ElderEobScamShield),
            "burnable_confidant" => Some(Self::BurnableConfidant),
            _ => None,
        }
    }
}

/// Typed errors returned by medical templates, deterministic clinical math,
/// HAL firewall enforcement, and burnable session operations.
#[derive(Debug, Error)]
pub enum MedicalTemplateError {
    /// Invalid weight, age, timestamp, medication, or request JSON input.
    #[error("invalid clinical input: {0}")]
    InvalidClinicalInput(String),
    /// Pediatric or clinical safety guard rejected or escalated the input.
    #[error("clinical safety guard: {0}")]
    ClinicalSafetyGuard(String),
    /// Elder EOB / Scam Shield HAL firewall blocked an unsafe capability or URI.
    #[error("HAL firewall blocked '{target}': {reason}")]
    HalFirewallBlocked {
        /// Blocked capability, command, or URI scheme.
        target: String,
        /// Human-readable firewall rule explanation.
        reason: String,
    },
    /// Underlying health diagnostics guardrail error.
    #[error("health diagnostics guardrail error: {0}")]
    HealthDiagnostics(#[from] HealthDiagnosticsError),
    /// Underlying encrypted vault, workspace SCM, or micro-app error.
    #[error("runtime or persistence error: {0}")]
    Pipeline(String),
}

/// Hardware Abstraction Layer (HAL) firewall policy attached to a medical template.
///
/// For `elder_eob_scam_shield`, WebView, QR URL launch, SMS, and `tel:` dialer
/// capabilities are unconditionally hard-blocked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HalFirewallPolicy {
    /// Whether any embedded WebView or browser launch is hard-blocked (`true` globally).
    pub webview_blocked: bool,
    /// Whether scanning a QR code is forbidden from launching URLs/intents.
    pub qr_url_launch_blocked: bool,
    /// Whether outbound SMS intents are hard-blocked.
    pub sms_blocked: bool,
    /// Whether `tel:` phone dialer launches are hard-blocked.
    pub tel_dialer_blocked: bool,
    /// Blocked URI schemes rejected by runtime & prompt firewall checks.
    pub blocked_uri_schemes: Vec<String>,
    /// Blocked OS/HAL command names rejected before reaching native bridges.
    pub blocked_commands: Vec<String>,
    /// Least-privilege `PeripheralInterface` allowlist permitted for this template.
    pub allowed_interfaces: Vec<PeripheralInterface>,
}

/// Ephemeral burn trigger mode for `burnable_confidant` and burnable scratchpads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum BurnMode {
    /// Immediate 1-tap cryptographic zeroization.
    OneTapImmediate,
    /// Automatic cryptographic wipe once `ttl_seconds` elapse.
    TtlAutoBurn {
        /// Time-to-live in seconds (`1..=86_400`).
        ttl_seconds: u64,
    },
}

/// Burnable session configuration attached to a confidant or ephemeral scratchpad.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BurnSessionConfig {
    /// Active burn mode (1-tap or TTL auto-burn).
    pub burn_mode: BurnMode,
    /// Unix epoch seconds when the session started.
    pub created_epoch_s: u64,
    /// Optional expiration deadline in Unix epoch seconds (`None` for manual 1-tap).
    pub expires_at_epoch_s: Option<u64>,
    /// Enforces `NativeGemma4Engine::burn_ephemeral_session()` zeroization.
    pub zeroize_kv_cache: bool,
}

impl Zeroize for BurnSessionConfig {
    fn zeroize(&mut self) {
        self.created_epoch_s.zeroize();
        self.expires_at_epoch_s = None;
        self.zeroize_kv_cache = false;
        self.burn_mode = BurnMode::OneTapImmediate;
    }
}

/// Stateful tracker for active burnable confidant TTL and 1-tap zeroization.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct BurnableSessionTracker {
    /// Active burn session configuration (`None` when idle or burned).
    pub active_config: Option<BurnSessionConfig>,
}

impl Zeroize for BurnableSessionTracker {
    fn zeroize(&mut self) {
        if let Some(mut cfg) = self.active_config.take() {
            cfg.zeroize();
        }
    }
}

impl Drop for BurnableSessionTracker {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl BurnableSessionTracker {
    /// Start or refresh a burnable session under `mode` at `now_epoch_s`.
    pub fn start_or_refresh(
        &mut self,
        mode: BurnMode,
        now_epoch_s: u64,
    ) -> Result<BurnSessionConfig, MedicalTemplateError> {
        let expires_at_epoch_s = match mode {
            BurnMode::OneTapImmediate => None,
            BurnMode::TtlAutoBurn { ttl_seconds } => {
                if ttl_seconds == 0 || ttl_seconds > 86_400 {
                    return Err(MedicalTemplateError::InvalidClinicalInput(
                        "burn TTL must be within 1..=86400 seconds".to_string(),
                    ));
                }
                Some(now_epoch_s.saturating_add(ttl_seconds))
            }
        };
        let cfg = BurnSessionConfig {
            burn_mode: mode,
            created_epoch_s: now_epoch_s,
            expires_at_epoch_s,
            zeroize_kv_cache: true,
        };
        self.active_config = Some(cfg.clone());
        Ok(cfg)
    }

    /// Returns `true` when an active TTL burn deadline has elapsed at `now_epoch_s`.
    pub fn is_expired(&self, now_epoch_s: u64) -> bool {
        self.active_config
            .as_ref()
            .and_then(|c| c.expires_at_epoch_s)
            .is_some_and(|exp| now_epoch_s >= exp)
    }
}

/// Cryptographic burn receipt emitted after wiping `burnable_confidant` buffers/vault.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfidantBurnReceipt {
    /// `true` once RAM session, KV cache, and any transient scratchpad are wiped.
    pub burned: bool,
    /// `true` when engine KV cache & ephemeral CPU-only buffers were zeroized.
    pub kv_zeroized: bool,
    /// Remaining resident KV tokens after burn (invariant: `0`).
    pub post_burn_kv_tokens: usize,
    /// Whether any transient vault scratchpad records were shredded (`app_id`).
    pub scratch_records_wiped: usize,
    /// Measured burn latency in microseconds.
    pub burn_latency_us: u64,
    /// Post-burn cloud egress bytes (invariant: `0`).
    pub cloud_egress_bytes: u64,
}

/// Complete metadata descriptor exposed by `list_medical_template_specs` and C-ABI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MedicalTemplateSpec {
    /// Stable template ID enum.
    pub template_id: MedicalTemplateId,
    /// Canonical `snake_case` `app_id`.
    pub app_id: String,
    /// User-visible title.
    pub title: String,
    /// Concise educational summary.
    pub description: String,
    /// Minimum baseline RAM tier (`"4gb"` or `"8gb"`).
    pub base_ram_tier: String,
    /// Preferred clinical model tier (`"medgemma2_e4b"` or `"tier2_builder_1gb"`).
    pub preferred_model_tier: String,
    /// Declarative layout template preset wire name.
    pub layout_template: String,
    /// Whether layout mutations are frozen by default (`>= 56-68 dp` elder/caregiver mode).
    pub layout_lock: bool,
    /// Whether destructive/burn actions require biometric+hold Toddler/Orb lock.
    pub toddler_orb_lock: bool,
    /// Whether 1-tap + TTL ephemeral cryptographic burn is supported.
    pub ephemeral_burn_supported: bool,
    /// Default TTL burn window in seconds when ephemeral mode is active (`None` if manual).
    pub default_burn_ttl_seconds: Option<u64>,
    /// HAL firewall posture (hard-blocked WebView/QR/SMS/`tel:` for Elder Shield).
    pub hal_firewall: HalFirewallPolicy,
    /// Explicit list of hard-blocked capability tokens (`["webview", "qr_url_launch", "sms_send", "tel_dialer", "external_browser"]` for Elder Shield).
    pub blocked_capabilities: Vec<String>,
    /// Hardware peripherals integrated by this template.
    pub required_peripherals: Vec<PeripheralInterface>,
    /// Deterministic compiled math engine identifier (`"pediatric_fever_guidance"`, etc.).
    pub deterministic_math_engine: Option<String>,
    /// Mandatory HAI-DEF non-diagnostic disclaimer.
    pub hai_def_disclaimer: String,
}

/// Returns the default HAL firewall policy for non-Elder medical templates.
fn standard_medical_hal_policy(allowed_interfaces: Vec<PeripheralInterface>) -> HalFirewallPolicy {
    HalFirewallPolicy {
        webview_blocked: true,
        qr_url_launch_blocked: true,
        sms_blocked: false,
        tel_dialer_blocked: false,
        blocked_uri_schemes: vec![
            "http://".to_string(),
            "https://".to_string(),
            "javascript:".to_string(),
            "data:".to_string(),
        ],
        blocked_commands: vec![
            "open_webview".to_string(),
            "launch_url".to_string(),
            "launch_qr_url".to_string(),
            "open_browser".to_string(),
        ],
        allowed_interfaces,
    }
}

/// Returns the strict HAL firewall policy enforced on `elder_eob_scam_shield`.
pub fn elder_shield_hal_policy() -> HalFirewallPolicy {
    HalFirewallPolicy {
        webview_blocked: true,
        qr_url_launch_blocked: true,
        sms_blocked: true,
        tel_dialer_blocked: true,
        blocked_uri_schemes: ELDER_EOB_BLOCKED_URI_SCHEMES
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        blocked_commands: ELDER_EOB_BLOCKED_COMMANDS
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        allowed_interfaces: vec![
            PeripheralInterface::CameraOptical,
            PeripheralInterface::AudioMic,
            PeripheralInterface::AudioSpeaker,
            PeripheralInterface::Haptics,
            PeripheralInterface::BiometricHsm,
        ],
    }
}

/// Returns metadata specification for one [`MedicalTemplateId`].
pub fn medical_template_spec(id: MedicalTemplateId) -> MedicalTemplateSpec {
    match id {
        MedicalTemplateId::ClinicalLabVault => MedicalTemplateSpec {
            template_id: id,
            app_id: id.as_str().to_string(),
            title: "Clinical & Lab Vault".to_string(),
            description: "Air-gapped reproductive, maternal, and lab vault with unmarked curves, BLE vitals, 1-page clinician brief, and 1-tap burn.".to_string(),
            base_ram_tier: "8gb".to_string(),
            preferred_model_tier: "medgemma2_e4b".to_string(),
            layout_template: AppLayoutTemplate::MasterDetailSplit.wire_name().to_string(),
            layout_lock: false,
            toddler_orb_lock: false,
            ephemeral_burn_supported: true,
            default_burn_ttl_seconds: None,
            hal_firewall: standard_medical_hal_policy(vec![
                PeripheralInterface::BleGatt,
                PeripheralInterface::CameraOptical,
                PeripheralInterface::BiometricHsm,
            ]),
            blocked_capabilities: vec!["webview".to_string(), "qr_url_launch".to_string()],
            required_peripherals: vec![
                PeripheralInterface::BleGatt,
                PeripheralInterface::CameraOptical,
                PeripheralInterface::BiometricHsm,
            ],
            deterministic_math_engine: None,
            hai_def_disclaimer: HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER.to_string(),
        },
        MedicalTemplateId::PolypharmacySlate => MedicalTemplateSpec {
            template_id: id,
            app_id: id.as_str().to_string(),
            title: "Polypharmacy & Caregiver Slate".to_string(),
            description: "Frozen Layout-Lock slate with compiled drug-spacing lockout timers, NFC bottle tap, and USB-OTG fallback.".to_string(),
            base_ram_tier: "4gb".to_string(),
            preferred_model_tier: "medgemma2_e4b".to_string(),
            layout_template: AppLayoutTemplate::DashboardGrid.wire_name().to_string(),
            layout_lock: true,
            toddler_orb_lock: false,
            ephemeral_burn_supported: false,
            default_burn_ttl_seconds: None,
            hal_firewall: standard_medical_hal_policy(vec![
                PeripheralInterface::NfcNdef,
                PeripheralInterface::UsbHost,
                PeripheralInterface::BleGatt,
                PeripheralInterface::AudioMic,
                PeripheralInterface::AudioSpeaker,
            ]),
            blocked_capabilities: vec!["webview".to_string(), "qr_url_launch".to_string()],
            required_peripherals: vec![
                PeripheralInterface::NfcNdef,
                PeripheralInterface::UsbHost,
                PeripheralInterface::BleGatt,
            ],
            deterministic_math_engine: Some("polypharmacy_lockout".to_string()),
            hai_def_disclaimer: HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER.to_string(),
        },
        MedicalTemplateId::PediatricFeverBoard => MedicalTemplateSpec {
            template_id: id,
            app_id: id.as_str().to_string(),
            title: "3 AM Pediatric Fever Board".to_string(),
            description: "Pitch-black OLED nursery board with compiled weight-based reference bounds, alternating countdowns, and Toddler/Orb lock.".to_string(),
            base_ram_tier: "4gb".to_string(),
            preferred_model_tier: "medgemma2_e4b".to_string(),
            layout_template: AppLayoutTemplate::FocusStage.wire_name().to_string(),
            layout_lock: true,
            toddler_orb_lock: true,
            ephemeral_burn_supported: false,
            default_burn_ttl_seconds: None,
            hal_firewall: standard_medical_hal_policy(vec![
                PeripheralInterface::BleGatt,
                PeripheralInterface::NfcNdef,
                PeripheralInterface::AudioMic,
                PeripheralInterface::AudioSpeaker,
            ]),
            blocked_capabilities: vec!["webview".to_string(), "qr_url_launch".to_string()],
            required_peripherals: vec![
                PeripheralInterface::BleGatt,
                PeripheralInterface::NfcNdef,
                PeripheralInterface::AudioMic,
            ],
            deterministic_math_engine: Some("pediatric_fever_guidance".to_string()),
            hai_def_disclaimer: HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER.to_string(),
        },
        MedicalTemplateId::CardiometabolicVault => MedicalTemplateSpec {
            template_id: id,
            app_id: id.as_str().to_string(),
            title: "Cardiometabolic & Bloodwork Vault".to_string(),
            description: "Mixed-unit mg/dL and mmol/L normalization, BP-cuff OCR, BLE heart rate, and off-record burnable checks.".to_string(),
            base_ram_tier: "8gb".to_string(),
            preferred_model_tier: "medgemma2_e4b".to_string(),
            layout_template: AppLayoutTemplate::TrackerLog.wire_name().to_string(),
            layout_lock: false,
            toddler_orb_lock: false,
            ephemeral_burn_supported: true,
            default_burn_ttl_seconds: None,
            hal_firewall: standard_medical_hal_policy(vec![
                PeripheralInterface::CameraOptical,
                PeripheralInterface::BleGatt,
                PeripheralInterface::BiometricHsm,
            ]),
            blocked_capabilities: vec!["webview".to_string(), "qr_url_launch".to_string()],
            required_peripherals: vec![
                PeripheralInterface::CameraOptical,
                PeripheralInterface::BleGatt,
            ],
            deterministic_math_engine: Some("cardiometabolic_unit_normalize".to_string()),
            hai_def_disclaimer: HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER.to_string(),
        },
        MedicalTemplateId::ElderEobScamShield => MedicalTemplateSpec {
            template_id: id,
            app_id: id.as_str().to_string(),
            title: "Elder EOB & Scam Shield".to_string(),
            description: "Zero-egress mail/EOB and 16 kHz caller shield with HAL firewall blocking WebView, QR URL launch, SMS, and tel: dialer.".to_string(),
            base_ram_tier: "4gb".to_string(),
            preferred_model_tier: "medgemma2_e4b".to_string(),
            layout_template: AppLayoutTemplate::FocusStage.wire_name().to_string(),
            layout_lock: true,
            toddler_orb_lock: false,
            ephemeral_burn_supported: true,
            default_burn_ttl_seconds: None,
            hal_firewall: elder_shield_hal_policy(),
            blocked_capabilities: ELDER_EOB_BLOCKED_CAPABILITIES
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            required_peripherals: vec![
                PeripheralInterface::CameraOptical,
                PeripheralInterface::AudioMic,
                PeripheralInterface::AudioSpeaker,
            ],
            deterministic_math_engine: Some("elder_shield_assess".to_string()),
            hai_def_disclaimer: HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER.to_string(),
        },
        MedicalTemplateId::BurnableConfidant => MedicalTemplateSpec {
            template_id: id,
            app_id: id.as_str().to_string(),
            title: "Burnable Confidant & Quiet Room".to_string(),
            description: "Midnight-charcoal private sanctuary with 100 Hz IMU and haptic breathing cadence, 1-tap burn, and TTL auto-burn.".to_string(),
            base_ram_tier: "4gb".to_string(),
            preferred_model_tier: "tier2_builder_1gb".to_string(),
            layout_template: AppLayoutTemplate::FocusStage.wire_name().to_string(),
            layout_lock: false,
            toddler_orb_lock: false,
            ephemeral_burn_supported: true,
            default_burn_ttl_seconds: Some(900),
            hal_firewall: standard_medical_hal_policy(vec![
                PeripheralInterface::ImuMotion,
                PeripheralInterface::Haptics,
                PeripheralInterface::AudioSpeaker,
            ]),
            blocked_capabilities: vec!["webview".to_string(), "qr_url_launch".to_string()],
            required_peripherals: vec![
                PeripheralInterface::ImuMotion,
                PeripheralInterface::Haptics,
            ],
            deterministic_math_engine: Some("burn_confidant_session".to_string()),
            hai_def_disclaimer: HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER.to_string(),
        },
    }
}

/// Returns specifications for all 6 medical mini-app templates in canonical order.
pub fn list_medical_template_specs() -> Vec<MedicalTemplateSpec> {
    MedicalTemplateId::ALL
        .into_iter()
        .map(medical_template_spec)
        .collect()
}

/// Returns `true` when `app_id` belongs to a medical template with `layout_lock: true`.
pub fn is_layout_locked_app_id(app_id: &str) -> bool {
    MedicalTemplateId::from_id(app_id).is_some_and(|tid| medical_template_spec(tid).layout_lock)
}

/// Returns `true` when `app_id` is a persistent clinical vault whose layout,
/// guardrails, and safety cards MUST NEVER be mutated by vision/OCR input
/// (extending `is_layout_locked_app_id` to also protect `clinical_lab_vault`,
/// `cardiometabolic_vault`, and `medgemma_health_timeline`).
pub fn is_vision_mutation_locked_app_id(app_id: &str) -> bool {
    let trimmed = app_id.trim();
    is_layout_locked_app_id(trimmed)
        || matches!(
            trimmed,
            "clinical_lab_vault" | "cardiometabolic_vault" | "medgemma_health_timeline"
        )
}

/// Returns `true` when `app_id` belongs to an ephemeral-only Micro-App (such as
/// `burnable_confidant`) whose state must never be linked into workspace SCM,
/// written to workspace FS, or restored from immutable commit checkpoints.
pub fn is_ephemeral_only_app_id(app_id: &str) -> bool {
    app_id
        .trim()
        .eq_ignore_ascii_case(MedicalTemplateId::BurnableConfidant.as_str())
}

fn contains_any_term(lower: &str, terms: &[&str]) -> bool {
    terms.iter().any(|t| lower.contains(t))
}

/// Deterministically matches a user voice prompt or template slug to a [`MedicalTemplateId`].
///
/// Preserves 100% compatibility with existing generic prompts (`migraine tracker`,
/// `symptom & medication tracker`, `pomodoro`, `gratitude journal`, `BLE sensor hardware console`).
pub fn match_medical_template_from_prompt(prompt: &str) -> Option<MedicalTemplateId> {
    let trimmed = prompt.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(exact) = MedicalTemplateId::from_id(trimmed) {
        return Some(exact);
    }
    let lower = trimmed.to_ascii_lowercase();

    // Also match explicit snake_case template IDs embedded in a prompt.
    for id in MedicalTemplateId::ALL {
        if lower.contains(id.as_str()) {
            return Some(id);
        }
    }

    if contains_any_term(&lower, &["scam shield", "medicare eob", "eob"])
        || (lower.contains("is this real")
            && contains_any_term(&lower, &["scam", "mail", "medicare", "elder"]))
        || (lower.contains("phishing") && lower.contains("shield"))
    {
        return Some(MedicalTemplateId::ElderEobScamShield);
    }

    if contains_any_term(
        &lower,
        &[
            "pediatric fever",
            "nursery",
            "tylenol",
            "motrin",
            "acetaminophen",
            "ibuprofen",
        ],
    ) || (lower.contains("fever")
        && contains_any_term(
            &lower,
            &["child", "baby", "toddler", "pounds", "kg", "3 am", "3am"],
        ))
    {
        return Some(MedicalTemplateId::PediatricFeverBoard);
    }

    if contains_any_term(
        &lower,
        &[
            "polypharmacy",
            "pill-spacing",
            "pill spacing",
            "levothyroxine",
            "calcium lockout",
            "shift-handoff",
            "shift handoff",
        ],
    ) || (lower.contains("caregiver")
        && contains_any_term(&lower, &["medication", "nfc", "bottle"]))
        || (lower.contains("nfc") && lower.contains("bottle"))
    {
        return Some(MedicalTemplateId::PolypharmacySlate);
    }

    if contains_any_term(
        &lower,
        &[
            "cardiometabolic",
            "bloodwork",
            "bp-cuff",
            "bp cuff",
            "blood pressure",
            "cholesterol",
            "ldl",
            "lipid",
        ],
    ) || (lower.contains("hba1c") && contains_any_term(&lower, &["cardio", "mmol", "mg/dl"]))
    {
        return Some(MedicalTemplateId::CardiometabolicVault);
    }

    if contains_any_term(
        &lower,
        &[
            "clinical lab vault",
            "lab vault",
            "lab-pdf",
            "lab pdf",
            "perimenopause",
            "reproductive",
            "maternal",
            "ferritin",
            "estradiol",
            "basal thermometer",
        ],
    ) || (lower.contains("cycle") && lower.contains("hormone"))
    {
        return Some(MedicalTemplateId::ClinicalLabVault);
    }

    if contains_any_term(
        &lower,
        &[
            "burnable confidant",
            "quiet room",
            "somatic grounding",
            "war-room",
        ],
    ) || (lower.contains("burnable")
        && contains_any_term(&lower, &["confidant", "sanctuary", "breathing"]))
    {
        return Some(MedicalTemplateId::BurnableConfidant);
    }

    None
}

/// Match a voice prompt or template ID and synthesize the corresponding medical [`MicroAppBundle`].
pub fn match_and_build_medical_template(prompt: &str, model_id: &str) -> Option<MicroAppBundle> {
    match_and_build_medical_template_with_kv(prompt, model_id, MOBILE_KV_PRECISION)
}

/// Deterministically matches a voice prompt or template slug and builds the matching
/// medical [`MicroAppBundle`] stamped with the runtime's clamped `kv_precision`.
pub fn match_and_build_medical_template_with_kv(
    prompt: &str,
    model_id: &str,
    kv_precision: &str,
) -> Option<MicroAppBundle> {
    let id = match_medical_template_from_prompt(prompt)?;
    Some(build_medical_template_bundle_with_kv(
        id,
        prompt,
        model_id,
        kv_precision,
    ))
}

fn common_medical_guardrails() -> Vec<GuardrailRule> {
    vec![
        GuardrailRule {
            id: "gr_airgap".to_string(),
            description: "Zero outbound cloud egress (SovereignDeviceOnly).".to_string(),
            check: GuardrailCheck::ForbidNetworkEgress,
        },
        GuardrailRule {
            id: "gr_local_vault".to_string(),
            description: "Encrypted AES-256-GCM local vault storage only.".to_string(),
            check: GuardrailCheck::RequireLocalStorageOnly,
        },
    ]
}

fn sanitize_template_description(raw: &str, fallback: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains('<')
        || trimmed.contains('`')
        || trimmed.to_ascii_lowercase().contains("http://")
        || trimmed.to_ascii_lowercase().contains("https://")
        || check_no_unapproved_dosing(trimmed).is_err()
    {
        return fallback.to_string();
    }
    let single_line: String = trimmed
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(220)
        .collect();
    if single_line.trim().is_empty() {
        fallback.to_string()
    } else {
        single_line
    }
}

/// Build a schema-validated [`MicroAppBundle`] for any of the 6 [`MedicalTemplateId`] variants
/// using the fail-closed default [`MOBILE_KV_PRECISION`] (`"TurboQuantK3V2"`).
pub fn build_medical_template_bundle(
    id: MedicalTemplateId,
    prompt: &str,
    model_id: &str,
) -> MicroAppBundle {
    build_medical_template_bundle_with_kv(id, prompt, model_id, MOBILE_KV_PRECISION)
}

/// Build a schema-validated [`MicroAppBundle`] for any of the 6 [`MedicalTemplateId`] variants
/// stamped with the live runtime's clamped `kv_precision` label.
pub fn build_medical_template_bundle_with_kv(
    id: MedicalTemplateId,
    prompt: &str,
    model_id: &str,
    kv_precision: &str,
) -> MicroAppBundle {
    let effective_model = if model_id.trim().is_empty() {
        TIER2_BUILDER_MODEL_ID
    } else {
        model_id.trim()
    };
    let effective_kv = if kv_precision.trim().is_empty() {
        MOBILE_KV_PRECISION
    } else {
        kv_precision.trim()
    };
    let custom_accent = extract_accent_hex(prompt);
    let mut bundle = match id {
        MedicalTemplateId::ClinicalLabVault => {
            build_clinical_lab_vault(prompt, effective_model, custom_accent)
        }
        MedicalTemplateId::PolypharmacySlate => {
            build_polypharmacy_slate(prompt, effective_model, custom_accent)
        }
        MedicalTemplateId::PediatricFeverBoard => {
            build_pediatric_fever_board(prompt, effective_model, custom_accent)
        }
        MedicalTemplateId::CardiometabolicVault => {
            build_cardiometabolic_vault(prompt, effective_model, custom_accent)
        }
        MedicalTemplateId::ElderEobScamShield => {
            build_elder_eob_scam_shield(prompt, effective_model, custom_accent)
        }
        MedicalTemplateId::BurnableConfidant => {
            build_burnable_confidant(prompt, effective_model, custom_accent)
        }
    };
    bundle.kv_precision = effective_kv.to_string();
    bundle
}

fn build_clinical_lab_vault(
    prompt: &str,
    model_id: &str,
    custom_accent: Option<String>,
) -> MicroAppBundle {
    let mut guardrails = common_medical_guardrails();
    guardrails.push(GuardrailRule {
        id: "gr_lab_value_range".to_string(),
        description: "Lab value must lie within 0..=5000.".to_string(),
        check: GuardrailCheck::NumericRange {
            field: "value".to_string(),
            min: 0.0,
            max: 5000.0,
        },
    });
    guardrails.push(GuardrailRule {
        id: "gr_note_length".to_string(),
        description: "Clinician note must not exceed 1000 characters.".to_string(),
        check: GuardrailCheck::MaxFieldLength {
            field: "note".to_string(),
            max_chars: 1000,
        },
    });

    MicroAppBundle {
        id: MedicalTemplateId::ClinicalLabVault.as_str().to_string(),
        title: "Clinical & Lab Vault".to_string(),
        version: 1,
        description: sanitize_template_description(
            prompt,
            "Air-gapped reproductive, maternal, and lab vault with unmarked curves and 1-page clinician brief.",
        ),
        accent_hex: custom_accent.or_else(|| Some("#0F766E".to_string())),
        layout_template: Some(AppLayoutTemplate::MasterDetailSplit),
        ambient_curve: None,
        swl_workflow: SwlMobileWorkflow {
            name: "clinical_lab_vault_workflow".to_string(),
            triggers: vec![
                SwlTrigger::VoicePhrase {
                    phrase: "log lab result".to_string(),
                    action_id: "append_entry".to_string(),
                },
                SwlTrigger::ButtonTap {
                    button_id: "btn_save_lab".to_string(),
                    action_id: "append_entry".to_string(),
                },
                SwlTrigger::ButtonTap {
                    button_id: "btn_export_brief".to_string(),
                    action_id: "export_clinician_brief".to_string(),
                },
            ],
            actions: vec![
                SwlAction::AppendRecord {
                    id: "append_entry".to_string(),
                    collection: "lab_records".to_string(),
                    fields: vec![
                        "biomarker".to_string(),
                        "value".to_string(),
                        "unit".to_string(),
                        "date".to_string(),
                        "note".to_string(),
                    ],
                },
                SwlAction::ComputeSummary {
                    id: "compute_summary".to_string(),
                    source_collection: "lab_records".to_string(),
                    target_metric: "entry_count".to_string(),
                    operation: SummaryOp::Count,
                },
                SwlAction::SetStateValue {
                    id: "toggle_burn_mode".to_string(),
                    key: "ephemeral_burn_mode".to_string(),
                    value_field: "burn_enabled".to_string(),
                },
                SwlAction::InvokePeripheral {
                    id: "ble_read_thermometer".to_string(),
                    interface: "ble_gatt".to_string(),
                    command: "scan_and_read_ble_gatt".to_string(),
                    payload_json: "{\"service_uuid\":\"0x1809\"}".to_string(),
                    target_state_key: Some("ble_thermometer".to_string()),
                },
                SwlAction::InvokePeripheral {
                    id: "ocr_lab_pdf".to_string(),
                    interface: "camera_optical".to_string(),
                    command: "camera_qr_ocr".to_string(),
                    payload_json: "{\"mode\":\"document_ocr\"}".to_string(),
                    target_state_key: Some("ocr_lab_capture".to_string()),
                },
                SwlAction::SpeakText {
                    id: "speak_brief".to_string(),
                    template: "Encrypted lab brief ready for clinician visit.".to_string(),
                },
                SwlAction::ExportLocalFile {
                    id: "export_clinician_brief".to_string(),
                    collection: "lab_records".to_string(),
                    format: ExportFormat::Markdown,
                },
            ],
            guardrails,
        },
        ui_tree: UiNode::TabGroup {
            id: "lab_tabs".to_string(),
            active_tab_id: Some("tab_brief".to_string()),
            tabs: vec![
                TabItem {
                    id: "tab_brief".to_string(),
                    title: "Brief".to_string(),
                    icon: Some("doc.text".to_string()),
                    content: Box::new(UiNode::VStack {
                        id: "brief_stack".to_string(),
                        spacing: Some(12),
                        children: vec![
                            UiNode::Card {
                                id: "card_lab_overview".to_string(),
                                title: "Air-Gapped Clinical & Lab Summary".to_string(),
                                subtitle: Some(
                                    "Educational clinician discussion prep only; 0 B cloud egress."
                                        .to_string(),
                                ),
                                children: vec![UiNode::Grid {
                                    id: "lab_metrics_grid".to_string(),
                                    columns: Some(ResponsiveColumns {
                                        compact: 2,
                                        flagship: 2,
                                        foldable: 4,
                                        tablet: 4,
                                    }),
                                    min_item_width: Some(140.0),
                                    spacing: Some(10.0),
                                    spans: None,
                                    children: vec![
                                        UiNode::Metric {
                                            id: "m_ferritin".to_string(),
                                            label: "Ferritin".to_string(),
                                            value_key: "latest_ferritin".to_string(),
                                            unit: Some("ng/mL".to_string()),
                                            trend_key: None,
                                        },
                                        UiNode::Metric {
                                            id: "m_tsh".to_string(),
                                            label: "TSH".to_string(),
                                            value_key: "latest_tsh".to_string(),
                                            unit: Some("mIU/L".to_string()),
                                            trend_key: None,
                                        },
                                        UiNode::Metric {
                                            id: "m_estradiol".to_string(),
                                            label: "Estradiol".to_string(),
                                            value_key: "latest_estradiol".to_string(),
                                            unit: Some("pg/mL".to_string()),
                                            trend_key: None,
                                        },
                                        UiNode::Metric {
                                            id: "m_lab_count".to_string(),
                                            label: "Logged Labs".to_string(),
                                            value_key: "entry_count".to_string(),
                                            unit: None,
                                            trend_key: None,
                                        },
                                    ],
                                }],
                            },
                            UiNode::LineChart {
                                id: "unmarked_cycle_curve".to_string(),
                                title: "Unmarked Trend Curve".to_string(),
                                series_key: "lab_records".to_string(),
                                x_field: "date".to_string(),
                                y_field: "value".to_string(),
                                max_points: Some(60),
                            },
                            UiNode::HStack {
                                id: "brief_actions".to_string(),
                                spacing: Some(8),
                                wrap_on_compact: Some(true),
                                children: vec![
                                    UiNode::Button {
                                        id: "btn_ble_thermo".to_string(),
                                        label: "Read BLE Basal Thermometer".to_string(),
                                        action_id: "ble_read_thermometer".to_string(),
                                        style: Some("secondary".to_string()),
                                    },
                                    UiNode::Button {
                                        id: "btn_export_brief".to_string(),
                                        label: "Export 1-Page Brief".to_string(),
                                        action_id: "export_clinician_brief".to_string(),
                                        style: Some("primary".to_string()),
                                    },
                                    UiNode::Button {
                                        id: "btn_burn_toggle".to_string(),
                                        label: "Toggle Off-Record Burn".to_string(),
                                        action_id: "toggle_burn_mode".to_string(),
                                        style: Some("destructive".to_string()),
                                    },
                                ],
                            },
                        ],
                    }),
                },
                TabItem {
                    id: "tab_log".to_string(),
                    title: "Log".to_string(),
                    icon: Some("plus.circle".to_string()),
                    content: Box::new(UiNode::Form {
                        id: "lab_entry_form".to_string(),
                        title: Some("Record Lab or Cycle Observation".to_string()),
                        submit_action_id: "append_entry".to_string(),
                        children: vec![
                            UiNode::SegmentedControl {
                                id: "pick_biomarker".to_string(),
                                label: "Biomarker".to_string(),
                                field: "biomarker".to_string(),
                                options: vec![
                                    "Ferritin".to_string(),
                                    "TSH".to_string(),
                                    "Estradiol".to_string(),
                                    "HbA1c".to_string(),
                                    "Cycle".to_string(),
                                ],
                                selected: Some("Ferritin".to_string()),
                                action_id: None,
                            },
                            UiNode::NumberInput {
                                id: "in_lab_value".to_string(),
                                label: "Measured Value".to_string(),
                                field: "value".to_string(),
                                placeholder: Some("24.0".to_string()),
                                min: Some(0.0),
                                max: Some(5000.0),
                                step: Some(0.1),
                                unit: None,
                            },
                            UiNode::SegmentedControl {
                                id: "pick_lab_unit".to_string(),
                                label: "Unit".to_string(),
                                field: "unit".to_string(),
                                options: vec![
                                    "ng/mL".to_string(),
                                    "mIU/L".to_string(),
                                    "pg/mL".to_string(),
                                    "%".to_string(),
                                    "day".to_string(),
                                ],
                                selected: Some("ng/mL".to_string()),
                                action_id: None,
                            },
                            UiNode::DatePicker {
                                id: "pick_lab_date".to_string(),
                                label: "Date".to_string(),
                                field: "date".to_string(),
                                include_time: false,
                            },
                            UiNode::TextInput {
                                id: "in_lab_note".to_string(),
                                field_key: "note".to_string(),
                                label: "Clinician Question or Note".to_string(),
                                placeholder: Some("Questions to discuss at visit".to_string()),
                                multiline: true,
                            },
                            UiNode::Button {
                                id: "btn_ocr_lab".to_string(),
                                label: "Scan Lab Sheet Locally".to_string(),
                                action_id: "ocr_lab_pdf".to_string(),
                                style: Some("secondary".to_string()),
                            },
                            UiNode::Button {
                                id: "btn_save_lab".to_string(),
                                label: "Save to Encrypted Vault".to_string(),
                                action_id: "append_entry".to_string(),
                                style: Some("primary".to_string()),
                            },
                            UiNode::VoicePromptButton {
                                id: "btn_voice_lab".to_string(),
                                label: "Dictate Lab Entry".to_string(),
                                prompt_hint: Some("Say biomarker and value".to_string()),
                                action_id: "append_entry".to_string(),
                            },
                        ],
                    }),
                },
                TabItem {
                    id: "tab_history".to_string(),
                    title: "History".to_string(),
                    icon: Some("list.bullet".to_string()),
                    content: Box::new(UiNode::VStack {
                        id: "history_stack".to_string(),
                        spacing: Some(10),
                        children: vec![
                            UiNode::SearchBar {
                                id: "search_labs".to_string(),
                                placeholder: "Filter labs or clinician notes...".to_string(),
                                target_collection: "lab_records".to_string(),
                                filter_fields: vec!["biomarker".to_string(), "note".to_string()],
                            },
                            UiNode::Table {
                                id: "labs_table".to_string(),
                                title: Some("Encrypted Lab Timeline".to_string()),
                                collection_key: "lab_records".to_string(),
                                columns: vec![
                                    TableColumn {
                                        key: "date".to_string(),
                                        label: "Date".to_string(),
                                    },
                                    TableColumn {
                                        key: "biomarker".to_string(),
                                        label: "Biomarker".to_string(),
                                    },
                                    TableColumn {
                                        key: "value".to_string(),
                                        label: "Value".to_string(),
                                    },
                                    TableColumn {
                                        key: "unit".to_string(),
                                        label: "Unit".to_string(),
                                    },
                                ],
                            },
                        ],
                    }),
                },
            ],
        },
        created_by_model: model_id.to_string(),
        kv_precision: MOBILE_KV_PRECISION.to_string(),
    }
}

fn build_polypharmacy_slate(
    prompt: &str,
    model_id: &str,
    custom_accent: Option<String>,
) -> MicroAppBundle {
    MicroAppBundle {
        id: MedicalTemplateId::PolypharmacySlate.as_str().to_string(),
        title: "Polypharmacy & Caregiver Slate".to_string(),
        version: 1,
        description: sanitize_template_description(
            prompt,
            "Frozen Layout-Lock caregiver slate with compiled drug-spacing lockout timers and NFC bottle tap.",
        ),
        accent_hex: custom_accent.or_else(|| Some("#0284C7".to_string())),
        layout_template: Some(AppLayoutTemplate::DashboardGrid),
        ambient_curve: None,
        swl_workflow: SwlMobileWorkflow {
            name: "polypharmacy_slate_workflow".to_string(),
            triggers: vec![
                SwlTrigger::VoicePhrase {
                    phrase: "log caregiver shift event".to_string(),
                    action_id: "append_entry".to_string(),
                },
                SwlTrigger::ButtonTap {
                    button_id: "btn_log_med".to_string(),
                    action_id: "append_entry".to_string(),
                },
            ],
            actions: vec![
                SwlAction::AppendRecord {
                    id: "append_entry".to_string(),
                    collection: "med_events".to_string(),
                    fields: vec![
                        "medication".to_string(),
                        "shift_note".to_string(),
                        "date".to_string(),
                        "checked".to_string(),
                    ],
                },
                SwlAction::ToggleRecordField {
                    id: "toggle_med_done".to_string(),
                    collection: "med_events".to_string(),
                    key_field: "id".to_string(),
                    field: "checked".to_string(),
                },
                SwlAction::ComputeSummary {
                    id: "compute_doses".to_string(),
                    source_collection: "med_events".to_string(),
                    target_metric: "doses_logged".to_string(),
                    operation: SummaryOp::Count,
                },
                SwlAction::InvokePeripheral {
                    id: "nfc_tap_bottle".to_string(),
                    interface: "nfc_ndef".to_string(),
                    command: "read_write_nfc_ndef".to_string(),
                    payload_json: "{\"timeout_ms\":5000}".to_string(),
                    target_state_key: Some("last_bottle_nfc".to_string()),
                },
                SwlAction::InvokePeripheral {
                    id: "usb_nfc_pad".to_string(),
                    interface: "usb_host".to_string(),
                    command: "enumerate_usb_accessories".to_string(),
                    payload_json: "{}".to_string(),
                    target_state_key: Some("usb_nfc_reader".to_string()),
                },
                SwlAction::InvokePeripheral {
                    id: "ble_read_scale".to_string(),
                    interface: "ble_gatt".to_string(),
                    command: "scan_and_read_ble_gatt".to_string(),
                    payload_json: "{\"service_uuid\":\"0x181D\"}".to_string(),
                    target_state_key: Some("ble_weight_scale".to_string()),
                },
                SwlAction::SpeakText {
                    id: "speak_shift_ack".to_string(),
                    template: "Caregiver entry logged locally. Check spacing timer.".to_string(),
                },
                SwlAction::ExportLocalFile {
                    id: "export_shift_handoff".to_string(),
                    collection: "med_events".to_string(),
                    format: ExportFormat::Markdown,
                },
            ],
            guardrails: common_medical_guardrails(),
        },
        ui_tree: UiNode::VStack {
            id: "poly_root".to_string(),
            spacing: Some(12),
            children: vec![
                UiNode::Card {
                    id: "card_poly_header".to_string(),
                    title: "Medication & Caregiver Shift Slate".to_string(),
                    subtitle: Some(
                        "Frozen Layout-Lock active (56-68 dp targets). Compiled spacing lockouts only."
                            .to_string(),
                    ),
                    children: vec![UiNode::Grid {
                        id: "poly_metrics".to_string(),
                        columns: Some(ResponsiveColumns {
                            compact: 1,
                            flagship: 3,
                            foldable: 3,
                            tablet: 3,
                        }),
                        min_item_width: Some(130.0),
                        spacing: Some(8.0),
                        spans: None,
                        children: vec![
                            UiNode::Metric {
                                id: "m_next_safe".to_string(),
                                label: "Next Safe Wait".to_string(),
                                value_key: "next_safe_min".to_string(),
                                unit: Some("min".to_string()),
                                trend_key: None,
                            },
                            UiNode::Metric {
                                id: "m_active_lockouts".to_string(),
                                label: "Active Lockouts".to_string(),
                                value_key: "active_lockout_count".to_string(),
                                unit: None,
                                trend_key: None,
                            },
                            UiNode::Metric {
                                id: "m_doses_logged".to_string(),
                                label: "Events Logged".to_string(),
                                value_key: "doses_logged".to_string(),
                                unit: None,
                                trend_key: None,
                            },
                        ],
                    }],
                },
                UiNode::HStack {
                    id: "poly_timers".to_string(),
                    spacing: Some(8),
                    wrap_on_compact: Some(true),
                    children: vec![
                        UiNode::Timer {
                            id: "timer_coffee_1h".to_string(),
                            label: "Coffee Wait (60m)".to_string(),
                            duration_seconds: 3600,
                            on_complete_action_id: Some("speak_shift_ack".to_string()),
                        },
                        UiNode::Timer {
                            id: "timer_omeprazole_2h".to_string(),
                            label: "PPI Wait (120m)".to_string(),
                            duration_seconds: 7200,
                            on_complete_action_id: Some("speak_shift_ack".to_string()),
                        },
                        UiNode::Timer {
                            id: "timer_calcium_4h".to_string(),
                            label: "Calcium / Iron Wait (240m)".to_string(),
                            duration_seconds: 14400,
                            on_complete_action_id: Some("speak_shift_ack".to_string()),
                        },
                    ],
                },
                UiNode::Checklist {
                    id: "med_slate_checklist".to_string(),
                    title: "Daily Shift Slate".to_string(),
                    collection: "med_events".to_string(),
                    label_field: "medication".to_string(),
                    checked_field: "checked".to_string(),
                    toggle_action_id: "toggle_med_done".to_string(),
                    add_action_id: Some("append_entry".to_string()),
                },
                UiNode::Form {
                    id: "poly_form".to_string(),
                    title: Some("Log Medication or Caregiver Note".to_string()),
                    submit_action_id: "append_entry".to_string(),
                    children: vec![
                        UiNode::SegmentedControl {
                            id: "pick_poly_med".to_string(),
                            label: "Medication / Substance".to_string(),
                            field: "medication".to_string(),
                            options: vec![
                                "Levothyroxine".to_string(),
                                "Calcium Carbonate".to_string(),
                                "Omeprazole".to_string(),
                                "Coffee".to_string(),
                                "Aspirin".to_string(),
                                "Other".to_string(),
                            ],
                            selected: Some("Levothyroxine".to_string()),
                            action_id: None,
                        },
                        UiNode::TextInput {
                            id: "in_shift_note".to_string(),
                            field_key: "shift_note".to_string(),
                            label: "Caregiver Handoff Note".to_string(),
                            placeholder: Some("Short shift observation".to_string()),
                            multiline: false,
                        },
                        UiNode::DatePicker {
                            id: "pick_poly_time".to_string(),
                            label: "Timestamp".to_string(),
                            field: "date".to_string(),
                            include_time: true,
                        },
                        UiNode::Button {
                            id: "btn_log_med".to_string(),
                            label: "Log Slate Event".to_string(),
                            action_id: "append_entry".to_string(),
                            style: Some("primary".to_string()),
                        },
                        UiNode::VoicePromptButton {
                            id: "btn_voice_shift".to_string(),
                            label: "Voice Shift Note".to_string(),
                            prompt_hint: Some("Speak slowly with 3s pauses".to_string()),
                            action_id: "append_entry".to_string(),
                        },
                    ],
                },
                UiNode::HStack {
                    id: "poly_hardware_row".to_string(),
                    spacing: Some(8),
                    wrap_on_compact: Some(true),
                    children: vec![
                        UiNode::Button {
                            id: "btn_nfc_bottle".to_string(),
                            label: "NFC Bottle Tap".to_string(),
                            action_id: "nfc_tap_bottle".to_string(),
                            style: Some("secondary".to_string()),
                        },
                        UiNode::Button {
                            id: "btn_usb_nfc".to_string(),
                            label: "USB-OTG NFC Fallback".to_string(),
                            action_id: "usb_nfc_pad".to_string(),
                            style: Some("secondary".to_string()),
                        },
                        UiNode::Button {
                            id: "btn_ble_scale".to_string(),
                            label: "BLE Weight Scale".to_string(),
                            action_id: "ble_read_scale".to_string(),
                            style: Some("secondary".to_string()),
                        },
                        UiNode::Button {
                            id: "btn_export_shift".to_string(),
                            label: "Export Shift Handoff".to_string(),
                            action_id: "export_shift_handoff".to_string(),
                            style: Some("secondary".to_string()),
                        },
                    ],
                },
                UiNode::Table {
                    id: "poly_events_table".to_string(),
                    title: Some("Logged Shift Events".to_string()),
                    collection_key: "med_events".to_string(),
                    columns: vec![
                        TableColumn {
                            key: "date".to_string(),
                            label: "Time".to_string(),
                        },
                        TableColumn {
                            key: "medication".to_string(),
                            label: "Item".to_string(),
                        },
                        TableColumn {
                            key: "shift_note".to_string(),
                            label: "Note".to_string(),
                        },
                    ],
                },
            ],
        },
        created_by_model: model_id.to_string(),
        kv_precision: MOBILE_KV_PRECISION.to_string(),
    }
}

fn build_pediatric_fever_board(
    prompt: &str,
    model_id: &str,
    custom_accent: Option<String>,
) -> MicroAppBundle {
    let mut guardrails = common_medical_guardrails();
    guardrails.push(GuardrailRule {
        id: "gr_weight_bounds".to_string(),
        description: "Child weight must lie within 2.0..=120.0 kg.".to_string(),
        check: GuardrailCheck::NumericRange {
            field: "weight_kg".to_string(),
            min: 2.0,
            max: 120.0,
        },
    });
    guardrails.push(GuardrailRule {
        id: "gr_temp_bounds".to_string(),
        description: "Temperature must lie within 34.0..=43.0 C.".to_string(),
        check: GuardrailCheck::NumericRange {
            field: "temp_c".to_string(),
            min: 34.0,
            max: 43.0,
        },
    });
    guardrails.push(GuardrailRule {
        id: "gr_age_bounds".to_string(),
        description: "Age in months must lie within 0..=216.".to_string(),
        check: GuardrailCheck::NumericRange {
            field: "age_months".to_string(),
            min: 0.0,
            max: 216.0,
        },
    });

    MicroAppBundle {
        id: MedicalTemplateId::PediatricFeverBoard.as_str().to_string(),
        title: "3 AM Nursery Fever Board".to_string(),
        version: 1,
        description: sanitize_template_description(
            prompt,
            "Pitch-black OLED nursery board with compiled weight-based reference bounds and alternating countdowns.",
        ),
        accent_hex: custom_accent.or_else(|| Some("#1E293B".to_string())),
        layout_template: Some(AppLayoutTemplate::FocusStage),
        ambient_curve: None,
        swl_workflow: SwlMobileWorkflow {
            name: "pediatric_fever_board_workflow".to_string(),
            triggers: vec![
                SwlTrigger::VoicePhrase {
                    phrase: "log nursery temperature".to_string(),
                    action_id: "append_entry".to_string(),
                },
                SwlTrigger::ButtonTap {
                    button_id: "btn_log_fever".to_string(),
                    action_id: "append_entry".to_string(),
                },
            ],
            actions: vec![
                SwlAction::AppendRecord {
                    id: "append_entry".to_string(),
                    collection: "fever_events".to_string(),
                    fields: vec![
                        "weight_kg".to_string(),
                        "age_months".to_string(),
                        "temp_c".to_string(),
                        "medication".to_string(),
                        "date".to_string(),
                    ],
                },
                SwlAction::ComputeSummary {
                    id: "compute_latest_temp".to_string(),
                    source_collection: "fever_events".to_string(),
                    target_metric: "latest_temp_c".to_string(),
                    operation: SummaryOp::Latest,
                },
                SwlAction::InvokePeripheral {
                    id: "ble_read_thermometer".to_string(),
                    interface: "ble_gatt".to_string(),
                    command: "scan_and_read_ble_gatt".to_string(),
                    payload_json: "{\"service_uuid\":\"0x1809\"}".to_string(),
                    target_state_key: Some("ble_thermometer".to_string()),
                },
                SwlAction::InvokePeripheral {
                    id: "nfc_tap_nursery_bottle".to_string(),
                    interface: "nfc_ndef".to_string(),
                    command: "read_write_nfc_ndef".to_string(),
                    payload_json: "{\"timeout_ms\":5000}".to_string(),
                    target_state_key: Some("nursery_nfc_label".to_string()),
                },
                SwlAction::SpeakText {
                    id: "speak_whisper_reply".to_string(),
                    template: "Temperature logged safely. Confirm bottle concentration with pediatrician."
                        .to_string(),
                },
                SwlAction::ExportLocalFile {
                    id: "export_pediatric_summary".to_string(),
                    collection: "fever_events".to_string(),
                    format: ExportFormat::Markdown,
                },
            ],
            guardrails,
        },
        ui_tree: UiNode::VStack {
            id: "ped_root".to_string(),
            spacing: Some(10),
            children: vec![
                UiNode::Card {
                    id: "card_ped_header".to_string(),
                    title: "3 AM Nursery Fever Board".to_string(),
                    subtitle: Some(
                        "Toddler/Orb Lock active. Compiled educational bounds only; confirm with pediatrician."
                            .to_string(),
                    ),
                    children: vec![UiNode::Grid {
                        id: "ped_metrics".to_string(),
                        columns: Some(ResponsiveColumns {
                            compact: 2,
                            flagship: 4,
                            foldable: 4,
                            tablet: 4,
                        }),
                        min_item_width: Some(120.0),
                        spacing: Some(8.0),
                        spans: None,
                        children: vec![
                            UiNode::Metric {
                                id: "m_child_weight".to_string(),
                                label: "Weight".to_string(),
                                value_key: "child_weight_kg".to_string(),
                                unit: Some("kg".to_string()),
                                trend_key: None,
                            },
                            UiNode::Metric {
                                id: "m_latest_temp".to_string(),
                                label: "Latest Temp".to_string(),
                                value_key: "latest_temp_c".to_string(),
                                unit: Some("C".to_string()),
                                trend_key: None,
                            },
                            UiNode::Metric {
                                id: "m_tylenol_wait".to_string(),
                                label: "Acetaminophen Wait".to_string(),
                                value_key: "tylenol_wait_min".to_string(),
                                unit: Some("min".to_string()),
                                trend_key: None,
                            },
                            UiNode::Metric {
                                id: "m_motrin_wait".to_string(),
                                label: "Ibuprofen Wait".to_string(),
                                value_key: "motrin_wait_min".to_string(),
                                unit: Some("min".to_string()),
                                trend_key: None,
                            },
                        ],
                    }],
                },
                UiNode::HStack {
                    id: "ped_timers".to_string(),
                    spacing: Some(8),
                    wrap_on_compact: Some(true),
                    children: vec![
                        UiNode::Timer {
                            id: "timer_tylenol_4h".to_string(),
                            label: "Acetaminophen 4h Countdown".to_string(),
                            duration_seconds: 14400,
                            on_complete_action_id: Some("speak_whisper_reply".to_string()),
                        },
                        UiNode::Timer {
                            id: "timer_motrin_6h".to_string(),
                            label: "Ibuprofen 6h Countdown".to_string(),
                            duration_seconds: 21600,
                            on_complete_action_id: Some("speak_whisper_reply".to_string()),
                        },
                    ],
                },
                UiNode::Form {
                    id: "ped_form".to_string(),
                    title: Some("Log Temperature & Nursery Reference".to_string()),
                    submit_action_id: "append_entry".to_string(),
                    children: vec![
                        UiNode::NumberInput {
                            id: "in_ped_weight".to_string(),
                            label: "Child Weight".to_string(),
                            field: "weight_kg".to_string(),
                            placeholder: Some("11.8".to_string()),
                            min: Some(2.0),
                            max: Some(120.0),
                            step: Some(0.1),
                            unit: Some("kg".to_string()),
                        },
                        UiNode::NumberInput {
                            id: "in_ped_age".to_string(),
                            label: "Age (months)".to_string(),
                            field: "age_months".to_string(),
                            placeholder: Some("24".to_string()),
                            min: Some(0.0),
                            max: Some(216.0),
                            step: Some(1.0),
                            unit: Some("mo".to_string()),
                        },
                        UiNode::NumberInput {
                            id: "in_ped_temp".to_string(),
                            label: "Temperature".to_string(),
                            field: "temp_c".to_string(),
                            placeholder: Some("38.6".to_string()),
                            min: Some(34.0),
                            max: Some(43.0),
                            step: Some(0.1),
                            unit: Some("C".to_string()),
                        },
                        UiNode::SegmentedControl {
                            id: "pick_ped_med".to_string(),
                            label: "Reference Track".to_string(),
                            field: "medication".to_string(),
                            options: vec![
                                "Acetaminophen".to_string(),
                                "Ibuprofen".to_string(),
                                "Observation".to_string(),
                            ],
                            selected: Some("Acetaminophen".to_string()),
                            action_id: None,
                        },
                        UiNode::Button {
                            id: "btn_log_fever".to_string(),
                            label: "Log Nursery Entry".to_string(),
                            action_id: "append_entry".to_string(),
                            style: Some("primary".to_string()),
                        },
                        UiNode::VoicePromptButton {
                            id: "btn_whisper_log".to_string(),
                            label: "Whisper Log".to_string(),
                            prompt_hint: Some("Say temperature and child weight".to_string()),
                            action_id: "append_entry".to_string(),
                        },
                    ],
                },
                UiNode::HStack {
                    id: "ped_hw_row".to_string(),
                    spacing: Some(8),
                    wrap_on_compact: Some(true),
                    children: vec![
                        UiNode::Button {
                            id: "btn_ped_ble_thermo".to_string(),
                            label: "BLE Thermometer (0x2A1C)".to_string(),
                            action_id: "ble_read_thermometer".to_string(),
                            style: Some("secondary".to_string()),
                        },
                        UiNode::Button {
                            id: "btn_ped_nfc".to_string(),
                            label: "NFC Bottle Tag".to_string(),
                            action_id: "nfc_tap_nursery_bottle".to_string(),
                            style: Some("secondary".to_string()),
                        },
                        UiNode::Button {
                            id: "btn_ped_export".to_string(),
                            label: "Export Pediatric Log".to_string(),
                            action_id: "export_pediatric_summary".to_string(),
                            style: Some("secondary".to_string()),
                        },
                    ],
                },
                UiNode::LineChart {
                    id: "ped_temp_chart".to_string(),
                    title: "Fever Curve".to_string(),
                    series_key: "fever_events".to_string(),
                    x_field: "date".to_string(),
                    y_field: "temp_c".to_string(),
                    max_points: Some(48),
                },
                UiNode::Table {
                    id: "ped_events_table".to_string(),
                    title: Some("Nursery Log".to_string()),
                    collection_key: "fever_events".to_string(),
                    columns: vec![
                        TableColumn {
                            key: "date".to_string(),
                            label: "Time".to_string(),
                        },
                        TableColumn {
                            key: "temp_c".to_string(),
                            label: "Temp (C)".to_string(),
                        },
                        TableColumn {
                            key: "medication".to_string(),
                            label: "Track".to_string(),
                        },
                    ],
                },
            ],
        },
        created_by_model: model_id.to_string(),
        kv_precision: MOBILE_KV_PRECISION.to_string(),
    }
}

fn build_cardiometabolic_vault(
    prompt: &str,
    model_id: &str,
    custom_accent: Option<String>,
) -> MicroAppBundle {
    let mut guardrails = common_medical_guardrails();
    guardrails.push(GuardrailRule {
        id: "gr_cardio_value_range".to_string(),
        description: "Primary cardiometabolic reading must lie within 0..=2000.".to_string(),
        check: GuardrailCheck::NumericRange {
            field: "value".to_string(),
            min: 0.0,
            max: 2000.0,
        },
    });

    MicroAppBundle {
        id: MedicalTemplateId::CardiometabolicVault.as_str().to_string(),
        title: "Cardiometabolic & Bloodwork Vault".to_string(),
        version: 1,
        description: sanitize_template_description(
            prompt,
            "Mixed-unit mg/dL and mmol/L bloodwork vault with BP-cuff OCR and BLE heart rate.",
        ),
        accent_hex: custom_accent.or_else(|| Some("#0369A1".to_string())),
        layout_template: Some(AppLayoutTemplate::TrackerLog),
        ambient_curve: None,
        swl_workflow: SwlMobileWorkflow {
            name: "cardiometabolic_vault_workflow".to_string(),
            triggers: vec![
                SwlTrigger::VoicePhrase {
                    phrase: "log cardiometabolic reading".to_string(),
                    action_id: "append_entry".to_string(),
                },
                SwlTrigger::ButtonTap {
                    button_id: "btn_save_cardio".to_string(),
                    action_id: "append_entry".to_string(),
                },
            ],
            actions: vec![
                SwlAction::AppendRecord {
                    id: "append_entry".to_string(),
                    collection: "cardio_logs".to_string(),
                    fields: vec![
                        "analyte".to_string(),
                        "value".to_string(),
                        "diastolic".to_string(),
                        "unit".to_string(),
                        "date".to_string(),
                        "off_record_burn".to_string(),
                    ],
                },
                SwlAction::ComputeSummary {
                    id: "compute_latest_sys".to_string(),
                    source_collection: "cardio_logs".to_string(),
                    target_metric: "latest_systolic".to_string(),
                    operation: SummaryOp::Latest,
                },
                SwlAction::InvokePeripheral {
                    id: "ocr_bp_cuff".to_string(),
                    interface: "camera_optical".to_string(),
                    command: "camera_qr_ocr".to_string(),
                    payload_json: "{\"mode\":\"document_ocr\"}".to_string(),
                    target_state_key: Some("bp_cuff_ocr".to_string()),
                },
                SwlAction::InvokePeripheral {
                    id: "ble_read_hr".to_string(),
                    interface: "ble_gatt".to_string(),
                    command: "scan_and_read_ble_gatt".to_string(),
                    payload_json: "{\"service_uuid\":\"0x180D\"}".to_string(),
                    target_state_key: Some("ble_heart_rate".to_string()),
                },
                SwlAction::SetStateValue {
                    id: "set_off_record_flag".to_string(),
                    key: "off_record_burn".to_string(),
                    value_field: "off_record_burn".to_string(),
                },
                SwlAction::ExportLocalFile {
                    id: "export_cardio_brief".to_string(),
                    collection: "cardio_logs".to_string(),
                    format: ExportFormat::Markdown,
                },
            ],
            guardrails,
        },
        ui_tree: UiNode::TabGroup {
            id: "cardio_tabs".to_string(),
            active_tab_id: Some("tab_vitals".to_string()),
            tabs: vec![
                TabItem {
                    id: "tab_vitals".to_string(),
                    title: "Vitals".to_string(),
                    icon: Some("heart.text.square".to_string()),
                    content: Box::new(UiNode::VStack {
                        id: "vitals_stack".to_string(),
                        spacing: Some(12),
                        children: vec![
                            UiNode::Card {
                                id: "card_cardio_summary".to_string(),
                                title: "Cardiometabolic Snapshot".to_string(),
                                subtitle: Some(
                                    "Educational trends & mixed-unit normalization (0 B cloud egress)."
                                        .to_string(),
                                ),
                                children: vec![UiNode::Grid {
                                    id: "cardio_metrics_grid".to_string(),
                                    columns: Some(ResponsiveColumns {
                                        compact: 2,
                                        flagship: 2,
                                        foldable: 4,
                                        tablet: 4,
                                    }),
                                    min_item_width: Some(135.0),
                                    spacing: Some(8.0),
                                    spans: None,
                                    children: vec![
                                        UiNode::Metric {
                                            id: "m_sys".to_string(),
                                            label: "Systolic".to_string(),
                                            value_key: "latest_systolic".to_string(),
                                            unit: Some("mmHg".to_string()),
                                            trend_key: None,
                                        },
                                        UiNode::Metric {
                                            id: "m_dia".to_string(),
                                            label: "Diastolic".to_string(),
                                            value_key: "latest_diastolic".to_string(),
                                            unit: Some("mmHg".to_string()),
                                            trend_key: None,
                                        },
                                        UiNode::Metric {
                                            id: "m_hba1c".to_string(),
                                            label: "HbA1c".to_string(),
                                            value_key: "latest_hba1c".to_string(),
                                            unit: Some("%".to_string()),
                                            trend_key: None,
                                        },
                                        UiNode::Metric {
                                            id: "m_ldl".to_string(),
                                            label: "LDL-C".to_string(),
                                            value_key: "latest_ldl_mg_dl".to_string(),
                                            unit: Some("mg/dL".to_string()),
                                            trend_key: None,
                                        },
                                    ],
                                }],
                            },
                            UiNode::LineChart {
                                id: "cardio_line_chart".to_string(),
                                title: "Systolic & Lab Trend".to_string(),
                                series_key: "cardio_logs".to_string(),
                                x_field: "date".to_string(),
                                y_field: "value".to_string(),
                                max_points: Some(60),
                            },
                            UiNode::HStack {
                                id: "cardio_hw_actions".to_string(),
                                spacing: Some(8),
                                wrap_on_compact: Some(true),
                                children: vec![
                                    UiNode::Button {
                                        id: "btn_bp_ocr".to_string(),
                                        label: "Scan BP Cuff Display".to_string(),
                                        action_id: "ocr_bp_cuff".to_string(),
                                        style: Some("secondary".to_string()),
                                    },
                                    UiNode::Button {
                                        id: "btn_ble_hr".to_string(),
                                        label: "Read BLE Heart Rate (0x2A37)".to_string(),
                                        action_id: "ble_read_hr".to_string(),
                                        style: Some("secondary".to_string()),
                                    },
                                    UiNode::Button {
                                        id: "btn_export_cardio".to_string(),
                                        label: "Export 1-Page Brief".to_string(),
                                        action_id: "export_cardio_brief".to_string(),
                                        style: Some("primary".to_string()),
                                    },
                                ],
                            },
                        ],
                    }),
                },
                TabItem {
                    id: "tab_log_lab".to_string(),
                    title: "Log".to_string(),
                    icon: Some("waveform.path.ecg".to_string()),
                    content: Box::new(UiNode::Form {
                        id: "cardio_form".to_string(),
                        title: Some("Log Blood Pressure or Bloodwork".to_string()),
                        submit_action_id: "append_entry".to_string(),
                        children: vec![
                            UiNode::SegmentedControl {
                                id: "pick_analyte".to_string(),
                                label: "Analyte".to_string(),
                                field: "analyte".to_string(),
                                options: vec![
                                    "Blood Pressure".to_string(),
                                    "Glucose".to_string(),
                                    "HbA1c".to_string(),
                                    "LDL-C".to_string(),
                                    "HDL-C".to_string(),
                                    "Triglycerides".to_string(),
                                ],
                                selected: Some("Blood Pressure".to_string()),
                                action_id: None,
                            },
                            UiNode::NumberInput {
                                id: "in_cardio_val".to_string(),
                                label: "Primary Value".to_string(),
                                field: "value".to_string(),
                                placeholder: Some("124".to_string()),
                                min: Some(0.0),
                                max: Some(2000.0),
                                step: Some(0.1),
                                unit: None,
                            },
                            UiNode::NumberInput {
                                id: "in_cardio_dia".to_string(),
                                label: "Diastolic (if BP)".to_string(),
                                field: "diastolic".to_string(),
                                placeholder: Some("80".to_string()),
                                min: Some(0.0),
                                max: Some(250.0),
                                step: Some(1.0),
                                unit: Some("mmHg".to_string()),
                            },
                            UiNode::SegmentedControl {
                                id: "pick_cardio_unit".to_string(),
                                label: "Unit".to_string(),
                                field: "unit".to_string(),
                                options: vec![
                                    "mmHg".to_string(),
                                    "mg/dL".to_string(),
                                    "mmol/L".to_string(),
                                    "%".to_string(),
                                ],
                                selected: Some("mmHg".to_string()),
                                action_id: None,
                            },
                            UiNode::DatePicker {
                                id: "pick_cardio_date".to_string(),
                                label: "Date".to_string(),
                                field: "date".to_string(),
                                include_time: false,
                            },
                            UiNode::Toggle {
                                id: "toggle_off_record".to_string(),
                                field_key: "off_record_burn".to_string(),
                                label: "Off-the-Record Burn Check".to_string(),
                                default_value: false,
                            },
                            UiNode::Button {
                                id: "btn_save_cardio".to_string(),
                                label: "Save Reading".to_string(),
                                action_id: "append_entry".to_string(),
                                style: Some("primary".to_string()),
                            },
                        ],
                    }),
                },
                TabItem {
                    id: "tab_history".to_string(),
                    title: "History".to_string(),
                    icon: Some("tablecells".to_string()),
                    content: Box::new(UiNode::VStack {
                        id: "cardio_history_stack".to_string(),
                        spacing: Some(8),
                        children: vec![
                            UiNode::SearchBar {
                                id: "search_cardio".to_string(),
                                placeholder: "Search bloodwork or BP logs...".to_string(),
                                target_collection: "cardio_logs".to_string(),
                                filter_fields: vec!["analyte".to_string(), "unit".to_string()],
                            },
                            UiNode::Table {
                                id: "cardio_table".to_string(),
                                title: Some("Encrypted Cardiometabolic Logs".to_string()),
                                collection_key: "cardio_logs".to_string(),
                                columns: vec![
                                    TableColumn {
                                        key: "date".to_string(),
                                        label: "Date".to_string(),
                                    },
                                    TableColumn {
                                        key: "analyte".to_string(),
                                        label: "Analyte".to_string(),
                                    },
                                    TableColumn {
                                        key: "value".to_string(),
                                        label: "Value".to_string(),
                                    },
                                    TableColumn {
                                        key: "unit".to_string(),
                                        label: "Unit".to_string(),
                                    },
                                ],
                            },
                        ],
                    }),
                },
            ],
        },
        created_by_model: model_id.to_string(),
        kv_precision: MOBILE_KV_PRECISION.to_string(),
    }
}

fn build_elder_eob_scam_shield(
    prompt: &str,
    model_id: &str,
    custom_accent: Option<String>,
) -> MicroAppBundle {
    let mut guardrails = common_medical_guardrails();
    guardrails.push(GuardrailRule {
        id: "gr_details_length".to_string(),
        description: "Captured mailer or caller summary must stay within 2000 chars.".to_string(),
        check: GuardrailCheck::MaxFieldLength {
            field: "details".to_string(),
            max_chars: 2000,
        },
    });

    MicroAppBundle {
        id: MedicalTemplateId::ElderEobScamShield.as_str().to_string(),
        title: "Is This Real? — Local EOB & Call Shield".to_string(),
        version: 1,
        description: sanitize_template_description(
            prompt,
            "Zero-egress elder mail, Medicare-EOB, and caller scam shield with HAL firewall.",
        ),
        accent_hex: custom_accent.or_else(|| Some("#B91C1C".to_string())),
        layout_template: Some(AppLayoutTemplate::FocusStage),
        ambient_curve: None,
        swl_workflow: SwlMobileWorkflow {
            name: "elder_eob_scam_shield_workflow".to_string(),
            triggers: vec![
                SwlTrigger::VoicePhrase {
                    phrase: "is this real".to_string(),
                    action_id: "append_entry".to_string(),
                },
                SwlTrigger::ButtonTap {
                    button_id: "btn_inspect_eob".to_string(),
                    action_id: "append_entry".to_string(),
                },
                SwlTrigger::ButtonTap {
                    button_id: "btn_panic_shred".to_string(),
                    action_id: "shred_recent_check".to_string(),
                },
            ],
            actions: vec![
                SwlAction::AppendRecord {
                    id: "append_entry".to_string(),
                    collection: "shield_checks".to_string(),
                    fields: vec![
                        "details".to_string(),
                        "verdict".to_string(),
                        "date".to_string(),
                    ],
                },
                SwlAction::SetStateValue {
                    id: "set_verdict".to_string(),
                    key: "scam_verdict".to_string(),
                    value_field: "verdict".to_string(),
                },
                SwlAction::InvokePeripheral {
                    id: "capture_eob_ocr".to_string(),
                    interface: "camera_optical".to_string(),
                    command: "camera_qr_ocr".to_string(),
                    payload_json: "{\"mode\":\"document_ocr\"}".to_string(),
                    target_state_key: Some("eob_ocr_capture".to_string()),
                },
                SwlAction::InvokePeripheral {
                    id: "capture_caller_audio".to_string(),
                    interface: "audio_mic".to_string(),
                    command: "capture_on_device_voice".to_string(),
                    payload_json: "{\"sample_rate_hz\":16000,\"max_duration_ms\":30000}"
                        .to_string(),
                    target_state_key: Some("caller_audio_check".to_string()),
                },
                SwlAction::SpeakText {
                    id: "speak_calm_verdict".to_string(),
                    template: ELDER_SAFE_DEFAULT_NOTICE.to_string(),
                },
                SwlAction::DeleteRecord {
                    id: "shred_recent_check".to_string(),
                    collection: "shield_checks".to_string(),
                    key_field: "id".to_string(),
                },
            ],
            guardrails,
        },
        ui_tree: UiNode::VStack {
            id: "elder_root".to_string(),
            spacing: Some(12),
            children: vec![
                UiNode::Card {
                    id: "card_elder_shield".to_string(),
                    title: "Is This Real? — Local EOB & Call Shield".to_string(),
                    subtitle: Some(
                        "HAL Firewall active: WebView, QR link launch, SMS, and phone dialer are permanently blocked."
                            .to_string(),
                    ),
                    children: vec![
                        UiNode::Metric {
                            id: "m_scam_verdict".to_string(),
                            label: "Local Assessment".to_string(),
                            value_key: "scam_verdict".to_string(),
                            unit: None,
                            trend_key: None,
                        },
                        UiNode::Text {
                            id: "txt_elder_safe_default".to_string(),
                            content:
                                "Do not pay or share account numbers; call your paper family contact."
                                    .to_string(),
                            style: Some("headline".to_string()),
                        },
                    ],
                },
                UiNode::HStack {
                    id: "elder_giant_buttons".to_string(),
                    spacing: Some(10),
                    wrap_on_compact: Some(true),
                    children: vec![
                        UiNode::Button {
                            id: "btn_mark_safe".to_string(),
                            label: "Likely Safe".to_string(),
                            action_id: "set_verdict".to_string(),
                            style: Some("secondary".to_string()),
                        },
                        UiNode::Button {
                            id: "btn_call_family".to_string(),
                            label: "Call Paper Family Contact".to_string(),
                            action_id: "speak_calm_verdict".to_string(),
                            style: Some("primary".to_string()),
                        },
                        UiNode::Button {
                            id: "btn_likely_scam".to_string(),
                            label: "Likely Scam — Shred".to_string(),
                            action_id: "shred_recent_check".to_string(),
                            style: Some("destructive".to_string()),
                        },
                        UiNode::Button {
                            id: "btn_panic_shred".to_string(),
                            label: "Panic Kill-Switch & Shred".to_string(),
                            action_id: "shred_recent_check".to_string(),
                            style: Some("destructive".to_string()),
                        },
                    ],
                },
                UiNode::Form {
                    id: "elder_form".to_string(),
                    title: Some("Inspect Mailer, EOB, or Caller Locally".to_string()),
                    submit_action_id: "append_entry".to_string(),
                    children: vec![
                        UiNode::TextInput {
                            id: "in_elder_details".to_string(),
                            field_key: "details".to_string(),
                            label: "Caller or Mailer Details".to_string(),
                            placeholder: Some(
                                "Paste text or scan paper notice locally".to_string(),
                            ),
                            multiline: true,
                        },
                        UiNode::Button {
                            id: "btn_capture_eob".to_string(),
                            label: "Capture EOB Photo OCR".to_string(),
                            action_id: "capture_eob_ocr".to_string(),
                            style: Some("secondary".to_string()),
                        },
                        UiNode::VoicePromptButton {
                            id: "btn_check_caller_audio".to_string(),
                            label: "Check Caller Audio (<= 30s)".to_string(),
                            prompt_hint: Some("16 kHz local check only".to_string()),
                            action_id: "capture_caller_audio".to_string(),
                        },
                        UiNode::Button {
                            id: "btn_inspect_eob".to_string(),
                            label: "Run Local Shield Check".to_string(),
                            action_id: "append_entry".to_string(),
                            style: Some("primary".to_string()),
                        },
                    ],
                },
                UiNode::Table {
                    id: "shield_checks_table".to_string(),
                    title: Some("Recent Shield Checks".to_string()),
                    collection_key: "shield_checks".to_string(),
                    columns: vec![
                        TableColumn {
                            key: "date".to_string(),
                            label: "Date".to_string(),
                        },
                        TableColumn {
                            key: "verdict".to_string(),
                            label: "Verdict".to_string(),
                        },
                    ],
                },
            ],
        },
        created_by_model: model_id.to_string(),
        kv_precision: MOBILE_KV_PRECISION.to_string(),
    }
}

fn build_burnable_confidant(
    prompt: &str,
    model_id: &str,
    custom_accent: Option<String>,
) -> MicroAppBundle {
    MicroAppBundle {
        id: MedicalTemplateId::BurnableConfidant.as_str().to_string(),
        title: "Quiet Room — Ephemeral Sanctuary".to_string(),
        version: 1,
        description: sanitize_template_description(
            prompt,
            "Midnight-charcoal burnable confidant with haptic breathing cadence and 1-tap or TTL burn.",
        ),
        accent_hex: custom_accent.or_else(|| Some("#334155".to_string())),
        layout_template: Some(AppLayoutTemplate::FocusStage),
        ambient_curve: None,
        swl_workflow: SwlMobileWorkflow {
            name: "burnable_confidant_workflow".to_string(),
            triggers: vec![
                SwlTrigger::VoicePhrase {
                    phrase: "burn confidant session".to_string(),
                    action_id: "wipe_scratch".to_string(),
                },
                SwlTrigger::ButtonTap {
                    button_id: "btn_hold_ephemeral".to_string(),
                    action_id: "hold_ephemeral_turn".to_string(),
                },
                SwlTrigger::ButtonTap {
                    button_id: "btn_burn_now".to_string(),
                    action_id: "wipe_scratch".to_string(),
                },
            ],
            actions: vec![
                SwlAction::SetStateValue {
                    id: "hold_ephemeral_turn".to_string(),
                    key: "ephemeral_note".to_string(),
                    value_field: "thought_note".to_string(),
                },
                SwlAction::SetStateValue {
                    id: "set_ttl_window".to_string(),
                    key: "ttl_choice".to_string(),
                    value_field: "ttl_choice".to_string(),
                },
                SwlAction::InvokePeripheral {
                    id: "haptic_breathing".to_string(),
                    interface: "haptics".to_string(),
                    command: "trigger_haptic_feedback".to_string(),
                    payload_json:
                        "{\"pattern\":\"breathing_wave\",\"intensity\":0.5,\"duration_ms\":4000}"
                            .to_string(),
                    target_state_key: Some("haptic_cadence".to_string()),
                },
                SwlAction::ExportLocalFile {
                    id: "distill_two_bullets".to_string(),
                    collection: "distilled_notes".to_string(),
                    format: ExportFormat::Markdown,
                },
                SwlAction::SpeakText {
                    id: "speak_calm_short".to_string(),
                    template: "Take a slow breath. Everything here stays private.".to_string(),
                },
                SwlAction::DeleteRecord {
                    id: "wipe_scratch".to_string(),
                    collection: "distilled_notes".to_string(),
                    key_field: "id".to_string(),
                },
            ],
            guardrails: common_medical_guardrails(),
        },
        ui_tree: UiNode::VStack {
            id: "confidant_root".to_string(),
            spacing: Some(12),
            children: vec![
                UiNode::Card {
                    id: "card_quiet_room".to_string(),
                    title: "Quiet Room — Ephemeral Sanctuary".to_string(),
                    subtitle: Some(
                        "Offline private space. Zero durable writes unless you export a two-bullet note."
                            .to_string(),
                    ),
                    children: vec![UiNode::Text {
                        id: "txt_quiet_notice".to_string(),
                        content:
                            "1-tap and TTL cryptographic burn zeroize RAM and KV buffers locally."
                                .to_string(),
                        style: Some("body".to_string()),
                    }],
                },
                UiNode::Timer {
                    id: "timer_breathing".to_string(),
                    label: "Breathing Cadence (3 min)".to_string(),
                    duration_seconds: 180,
                    on_complete_action_id: Some("speak_calm_short".to_string()),
                },
                UiNode::Form {
                    id: "confidant_form".to_string(),
                    title: Some("Ephemeral Reflection".to_string()),
                    submit_action_id: "hold_ephemeral_turn".to_string(),
                    children: vec![
                        UiNode::SegmentedControl {
                            id: "pick_ttl".to_string(),
                            label: "Auto-Burn Window".to_string(),
                            field: "ttl_choice".to_string(),
                            options: vec![
                                "5 min".to_string(),
                                "15 min".to_string(),
                                "30 min".to_string(),
                                "Instant Burn".to_string(),
                            ],
                            selected: Some("15 min".to_string()),
                            action_id: Some("set_ttl_window".to_string()),
                        },
                        UiNode::TextInput {
                            id: "in_thought_note".to_string(),
                            field_key: "thought_note".to_string(),
                            label: "Private Thought (RAM-only)".to_string(),
                            placeholder: Some("Held transiently in RAM only".to_string()),
                            multiline: true,
                        },
                        UiNode::Button {
                            id: "btn_hold_ephemeral".to_string(),
                            label: "Hold Ephemerally".to_string(),
                            action_id: "hold_ephemeral_turn".to_string(),
                            style: Some("primary".to_string()),
                        },
                        UiNode::VoicePromptButton {
                            id: "btn_voice_vent".to_string(),
                            label: "Quiet Voice Reflection".to_string(),
                            prompt_hint: Some("Zero cloud upload".to_string()),
                            action_id: "hold_ephemeral_turn".to_string(),
                        },
                    ],
                },
                UiNode::HStack {
                    id: "confidant_actions".to_string(),
                    spacing: Some(8),
                    wrap_on_compact: Some(true),
                    children: vec![
                        UiNode::Button {
                            id: "btn_haptic_breath".to_string(),
                            label: "Haptic Breathing Wave".to_string(),
                            action_id: "haptic_breathing".to_string(),
                            style: Some("secondary".to_string()),
                        },
                        UiNode::Button {
                            id: "btn_distill_card".to_string(),
                            label: "Distill 2-Bullet Card".to_string(),
                            action_id: "distill_two_bullets".to_string(),
                            style: Some("secondary".to_string()),
                        },
                        UiNode::Button {
                            id: "btn_burn_now".to_string(),
                            label: "1-Tap Cryptographic Burn".to_string(),
                            action_id: "wipe_scratch".to_string(),
                            style: Some("destructive".to_string()),
                        },
                    ],
                },
            ],
        },
        created_by_model: model_id.to_string(),
        kv_precision: MOBILE_KV_PRECISION.to_string(),
    }
}

// ---------------------------------------------------------------------------
// Compiled Deterministic Clinical Math Engines
// ---------------------------------------------------------------------------

/// Supported pediatric fever reference medications (compiled deterministic math only).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PediatricFeverMedication {
    /// Acetaminophen (Tylenol / Paracetamol) — 10–15 mg/kg q4–6h (`>= 3 months` home reference).
    Acetaminophen,
    /// Ibuprofen (Motrin / Advil) — 5–10 mg/kg q6–8h (`>= 6 months` only).
    Ibuprofen,
}

impl PediatricFeverMedication {
    /// Parse canonical name or brand/generic alias (`tylenol`, `paracetamol`, `motrin`, `advil`).
    pub fn parse_alias(raw: &str) -> Result<Self, MedicalTemplateError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "acetaminophen" | "tylenol" | "paracetamol" => Ok(Self::Acetaminophen),
            "ibuprofen" | "motrin" | "advil" => Ok(Self::Ibuprofen),
            other => Err(MedicalTemplateError::ClinicalSafetyGuard(format!(
                "unsupported or unsafe pediatric fever medication '{other}'; consult a licensed pediatrician"
            ))),
        }
    }

    /// Canonical `snake_case` wire identifier.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Acetaminophen => "acetaminophen",
            Self::Ibuprofen => "ibuprofen",
        }
    }
}

/// Deterministic compiled pediatric fever calculation result (never LLM-generated).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PediatricFeverGuidance {
    /// Medication evaluated.
    pub medication: PediatricFeverMedication,
    /// Input child weight in kilograms.
    pub weight_kg: f64,
    /// Input child age in months.
    pub age_months: u16,
    /// `true` when infant `< 3 months` (urgent pediatric/ED eval) or `< 6 months` (ibuprofen blocked).
    pub contraindicated_or_urgent: bool,
    /// `true` when immediate emergency/pediatric evaluation is mandatory (`age_months < 3`).
    pub requires_immediate_clinician_eval: bool,
    /// Single-event reference lower bound in mg (`None` when contraindicated/urgent).
    pub single_dose_min_mg: Option<f64>,
    /// Single-event reference upper bound in mg (`None` when contraindicated/urgent).
    pub single_dose_max_mg: Option<f64>,
    /// Daily 24-hour maximum reference ceiling in mg (`None` when contraindicated/urgent).
    pub max_daily_mg: Option<f64>,
    /// Minimum spacing interval in minutes for the same medication (`240` or `360`).
    pub min_interval_minutes: u32,
    /// Minimum alternating-agent spacing in minutes (`180` = 3 hours).
    pub alternating_interval_minutes: u32,
    /// Remaining wait minutes for the same medication (`0` if absent or elapsed).
    pub remaining_same_med_minutes: u32,
    /// Remaining wait minutes before alternating medication (`0` if elapsed/absent).
    pub remaining_alternating_minutes: u32,
    /// Unix epoch seconds when the same-medication window next opens (`None` if ready now or blocked).
    pub next_safe_same_med_epoch_s: Option<u64>,
    /// Calm educational summary (passes `check_no_unapproved_dosing`).
    pub summary: String,
    /// Mandatory clinician/pharmacist + Poison Control (`1-800-222-1222`) + HAI-DEF disclaimer.
    pub disclaimer: String,
    /// Offline urgent red-flag escalation if triggered (`age_months < 3` or symptom note).
    pub urgent_escalation: UrgentEscalation,
}

fn round_half_mg(val: f64) -> f64 {
    (val * 2.0).round() / 2.0
}

fn ceil_remaining_minutes(
    prior_epoch_s: u64,
    now_epoch_s: u64,
    interval_minutes: u32,
) -> Result<(u32, Option<u64>), MedicalTemplateError> {
    if prior_epoch_s > now_epoch_s {
        return Err(MedicalTemplateError::InvalidClinicalInput(format!(
            "prior timestamp {prior_epoch_s} is in the future relative to now {now_epoch_s}"
        )));
    }
    let unlocks_at = prior_epoch_s.saturating_add(u64::from(interval_minutes) * 60);
    if now_epoch_s < unlocks_at {
        let rem = (unlocks_at - now_epoch_s).div_ceil(60);
        Ok((u32::try_from(rem).unwrap_or(u32::MAX), Some(unlocks_at)))
    } else {
        Ok((0, None))
    }
}

/// Compile deterministic pediatric fever reference range without prior-dose timing inputs.
pub fn calculate_pediatric_fever_guidance(
    weight_kg: f64,
    age_months: u16,
    medication: PediatricFeverMedication,
) -> Result<PediatricFeverGuidance, MedicalTemplateError> {
    calculate_pediatric_fever_guidance_with_timing(
        weight_kg, age_months, medication, None, None, None, None,
    )
}

/// Compile deterministic pediatric fever reference range and exact ceiling countdown timers.
pub fn calculate_pediatric_fever_guidance_with_timing(
    weight_kg: f64,
    age_months: u16,
    medication: PediatricFeverMedication,
    now_epoch_s: Option<u64>,
    last_dose_epoch_s: Option<u64>,
    alternating_last_dose_epoch_s: Option<u64>,
    minutes_since_last_same_drug: Option<u32>,
) -> Result<PediatricFeverGuidance, MedicalTemplateError> {
    if !weight_kg.is_finite() || !(2.0..=120.0).contains(&weight_kg) {
        return Err(MedicalTemplateError::InvalidClinicalInput(format!(
            "weight_kg must be finite within 2.0..=120.0 kg, got {weight_kg}"
        )));
    }
    if age_months > 216 {
        return Err(MedicalTemplateError::InvalidClinicalInput(format!(
            "age_months must be within 0..=216 months, got {age_months}"
        )));
    }
    if (last_dose_epoch_s.is_some() || alternating_last_dose_epoch_s.is_some())
        && now_epoch_s.is_none()
    {
        return Err(MedicalTemplateError::InvalidClinicalInput(
            "now_epoch_s is required when dose epoch timestamp is provided".to_string(),
        ));
    }

    let (min_interval_minutes, alternating_interval_minutes) = match medication {
        PediatricFeverMedication::Acetaminophen => (240u32, 180u32),
        PediatricFeverMedication::Ibuprofen => (360u32, 180u32),
    };

    let (remaining_same_med_minutes, next_safe_same_med_epoch_s) =
        if let (Some(now), Some(last)) = (now_epoch_s, last_dose_epoch_s) {
            ceil_remaining_minutes(last, now, min_interval_minutes)?
        } else if let Some(mins) = minutes_since_last_same_drug {
            (min_interval_minutes.saturating_sub(mins), None)
        } else {
            (0, None)
        };

    let remaining_alternating_minutes =
        if let (Some(now), Some(alt_last)) = (now_epoch_s, alternating_last_dose_epoch_s) {
            ceil_remaining_minutes(alt_last, now, alternating_interval_minutes)?.0
        } else {
            0
        };

    let disclaimer = format!(
        "Confirm concentration on bottle label with a licensed pediatrician or pharmacist. US Poison Control: 1-800-222-1222. {HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER}"
    );

    if age_months < 3 {
        let urgent_escalation = UrgentEscalation {
            triggered: true,
            banner: "Infant under 3 months with fever requires immediate emergency medical or pediatrician evaluation.".to_string(),
            guidance: vec![
                "Contact your pediatrician or seek emergency department care immediately for any fever in an infant under 3 months.".to_string(),
                "Do not attempt home antipyretic reference calculations without direct clinician direction.".to_string(),
                HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER.to_string(),
            ],
        };
        return Ok(PediatricFeverGuidance {
            medication,
            weight_kg,
            age_months,
            contraindicated_or_urgent: true,
            requires_immediate_clinician_eval: true,
            single_dose_min_mg: None,
            single_dose_max_mg: None,
            max_daily_mg: None,
            min_interval_minutes,
            alternating_interval_minutes,
            remaining_same_med_minutes,
            remaining_alternating_minutes,
            next_safe_same_med_epoch_s: None,
            summary: "Infant under 3 months requires immediate emergency medical or pediatrician evaluation.".to_string(),
            disclaimer,
            urgent_escalation,
        });
    }

    if medication == PediatricFeverMedication::Ibuprofen && age_months < 6 {
        return Ok(PediatricFeverGuidance {
            medication,
            weight_kg,
            age_months,
            contraindicated_or_urgent: true,
            requires_immediate_clinician_eval: false,
            single_dose_min_mg: None,
            single_dose_max_mg: None,
            max_daily_mg: None,
            min_interval_minutes,
            alternating_interval_minutes,
            remaining_same_med_minutes,
            remaining_alternating_minutes,
            next_safe_same_med_epoch_s: None,
            summary: "Ibuprofen reference is not permitted under 6 months of age; consult a pediatrician.".to_string(),
            disclaimer,
            urgent_escalation: UrgentEscalation {
                triggered: false,
                banner: String::new(),
                guidance: Vec::new(),
            },
        });
    }

    let (min_mg, max_mg, daily_mg) = match medication {
        PediatricFeverMedication::Acetaminophen => (
            round_half_mg((10.0 * weight_kg).min(650.0)),
            round_half_mg((15.0 * weight_kg).min(1000.0)),
            round_half_mg((75.0 * weight_kg).min(4000.0)),
        ),
        PediatricFeverMedication::Ibuprofen => (
            round_half_mg((5.0 * weight_kg).min(400.0)),
            round_half_mg((10.0 * weight_kg).min(600.0)),
            round_half_mg((40.0 * weight_kg).min(2400.0)),
        ),
    };

    let summary = format!(
        "Compiled educational reference range for {}: {min_mg:.1} to {max_mg:.1} mg per event (24h ceiling {daily_mg:.1} mg, {min_interval_minutes} min minimum spacing) for pediatrician and bottle-label verification.",
        medication.as_str()
    );
    check_no_unapproved_dosing(&summary)?;

    Ok(PediatricFeverGuidance {
        medication,
        weight_kg,
        age_months,
        contraindicated_or_urgent: false,
        requires_immediate_clinician_eval: false,
        single_dose_min_mg: Some(min_mg),
        single_dose_max_mg: Some(max_mg),
        max_daily_mg: Some(daily_mg),
        min_interval_minutes,
        alternating_interval_minutes,
        remaining_same_med_minutes,
        remaining_alternating_minutes,
        next_safe_same_med_epoch_s,
        summary,
        disclaimer,
        urgent_escalation: UrgentEscalation {
            triggered: false,
            banner: String::new(),
            guidance: Vec::new(),
        },
    })
}

/// Recorded medication or beverage intake event used for spacing calculations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MedicationEvent {
    /// Medication or substance name (normalized against canonical aliases).
    pub medication: String,
    /// Unix epoch seconds when the event occurred (also accepts `"taken_at_epoch_s"`).
    #[serde(alias = "taken_at_epoch_s")]
    pub taken_epoch_s: u64,
}

/// Individual spacing conflict blocking or advising caution for `candidate_med`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockoutConflict {
    /// Normalized name of the prior interfering event.
    pub prior_medication: String,
    /// Normalized name of the candidate medication.
    pub candidate_medication: String,
    /// Unix epoch seconds when the prior event occurred.
    pub prior_epoch_s: u64,
    /// Minimum required spacing interval in minutes.
    pub required_spacing_minutes: u32,
    /// Optimal/conservative recommended spacing interval in minutes (e.g., 240 min for omeprazole).
    pub recommended_spacing_minutes: u32,
    /// Exact remaining minutes until the minimum lockout window opens (`0` if elapsed).
    pub remaining_minutes: u32,
    /// Exact remaining minutes until the optimal/conservative window opens (`0` if elapsed).
    pub remaining_recommended_minutes: u32,
    /// Unix epoch seconds when minimum spacing clears.
    pub unlocks_at_epoch_s: u64,
    /// Concise educational absorption/interaction rationale (clinician/pharmacist verification).
    pub rationale: String,
}

/// Complete deterministic lockout evaluation returned by `calculate_polypharmacy_lockout`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolypharmacyLockoutResult {
    /// Normalized candidate medication name.
    pub candidate_medication: String,
    /// Evaluation timestamp in Unix epoch seconds.
    pub now_epoch_s: u64,
    /// `true` if any minimum spacing lockout (`remaining_minutes > 0`) is currently active.
    pub locked_out: bool,
    /// Maximum remaining minimum-lockout minutes across all active conflicts (`0` when clear).
    pub remaining_lockout_minutes: u32,
    /// Maximum remaining conservative/recommended minutes across active conflicts.
    pub remaining_recommended_minutes: u32,
    /// Earliest Unix epoch seconds when all minimum lockouts clear (`None` if already clear).
    pub earliest_safe_epoch_s: Option<u64>,
    /// All active spacing or duplicate-dose conflicts sorted by `remaining_minutes` descending.
    pub active_conflicts: Vec<LockoutConflict>,
    /// Educational summary for caregiver/patient clinician prep.
    pub summary: String,
    /// Mandatory HAI-DEF & pharmacist/clinician verification notice.
    pub disclaimer: String,
}

fn normalize_snake_token(raw: &str) -> String {
    raw.trim()
        .to_ascii_lowercase()
        .split(|c: char| c.is_whitespace() || c == '-' || c == '_')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("_")
}

/// Normalize a medication or beverage string against compiled polypharmacy aliases.
pub fn normalize_medication_alias(raw: &str) -> String {
    let cleaned = normalize_snake_token(raw);
    match cleaned.as_str() {
        "synthroid" | "levoxyl" | "tirosint" | "levothyroxine" => "levothyroxine".to_string(),
        "calcium" | "calcium_carbonate" | "calcium_citrate" | "tums" | "os_cal" | "citracal" => {
            "calcium_carbonate".to_string()
        }
        "omeprazole" | "prilosec" | "pantoprazole" | "esomeprazole" | "nexium" | "ppi" => {
            "omeprazole".to_string()
        }
        "coffee" | "espresso" | "caffeine" => "coffee".to_string(),
        "iron" | "ferrous_sulfate" | "ferrous_gluconate" | "multivitamin" => "iron".to_string(),
        "ciprofloxacin" | "levofloxacin" | "doxycycline" | "chelated_antibiotic" => {
            "chelated_antibiotic".to_string()
        }
        "alendronate" | "risedronate" | "fosamax" | "bisphosphonate" => {
            "bisphosphonate".to_string()
        }
        "acetaminophen" | "tylenol" | "paracetamol" => "acetaminophen".to_string(),
        "ibuprofen" | "motrin" | "advil" => "ibuprofen".to_string(),
        _ => cleaned,
    }
}

fn spacing_rule_between(prior: &str, candidate: &str) -> Option<(u32, u32, &'static str)> {
    let pair = if prior <= candidate {
        (prior, candidate)
    } else {
        (candidate, prior)
    };
    match pair {
        ("calcium_carbonate", "levothyroxine") => Some((
            240,
            240,
            "Calcium chelates levothyroxine in the gut; separate by at least 4 hours (240 min).",
        )),
        ("iron", "levothyroxine") => Some((
            240,
            240,
            "Iron salts reduce levothyroxine absorption; separate by at least 4 hours (240 min).",
        )),
        ("levothyroxine", "omeprazole") => Some((
            120,
            240,
            "Gastric acid suppression lowers levothyroxine absorption; separate by 2-4 hours (120-240 min).",
        )),
        ("coffee", "levothyroxine") => Some((
            60,
            60,
            "Coffee reduces levothyroxine absorption; separate by 60 minutes.",
        )),
        ("calcium_carbonate", "chelated_antibiotic") | ("chelated_antibiotic", "iron") => Some((
            240,
            240,
            "Polyvalent cations chelate fluoroquinolone/tetracycline absorption; separate by 4 hours (240 min).",
        )),
        ("bisphosphonate", "calcium_carbonate")
        | ("bisphosphonate", "iron")
        | ("bisphosphonate", "coffee") => Some((
            60,
            60,
            "Oral bisphosphonates require an empty stomach and 60 min spacing from coffee/minerals.",
        )),
        ("acetaminophen", "acetaminophen") => Some((
            240,
            240,
            "Duplicate acetaminophen spacing window (240 min minimum).",
        )),
        ("ibuprofen", "ibuprofen") => Some((
            360,
            360,
            "Duplicate ibuprofen spacing window (360 min minimum).",
        )),
        ("acetaminophen", "ibuprofen") => Some((
            180,
            180,
            "Conservative alternating fever-agent spacing window (180 min).",
        )),
        ("levothyroxine", "levothyroxine") => Some((
            1440,
            1440,
            "Once-daily levothyroxine duplicate-event guard (1440 min).",
        )),
        ("omeprazole", "omeprazole") => Some((
            720,
            720,
            "Proton-pump inhibitor duplicate-event guard (720 min).",
        )),
        _ => None,
    }
}

/// Evaluate deterministic compiled polypharmacy spacing lockouts (never LLM-generated).
pub fn calculate_polypharmacy_lockout(
    regimen_events: &[MedicationEvent],
    candidate_med: &str,
    now_epoch_s: u64,
) -> Result<PolypharmacyLockoutResult, MedicalTemplateError> {
    let candidate = normalize_medication_alias(candidate_med);
    if candidate.is_empty() {
        return Err(MedicalTemplateError::InvalidClinicalInput(
            "candidate_med must not be empty".to_string(),
        ));
    }

    let mut active_conflicts = Vec::new();
    let mut remaining_lockout_minutes = 0u32;
    let mut remaining_recommended_minutes = 0u32;
    let mut earliest_safe_epoch_s: Option<u64> = None;

    for ev in regimen_events {
        let prior = normalize_medication_alias(&ev.medication);
        if prior.is_empty() {
            return Err(MedicalTemplateError::InvalidClinicalInput(
                "regimen_events contains an empty medication name".to_string(),
            ));
        }
        if ev.taken_epoch_s > now_epoch_s {
            return Err(MedicalTemplateError::InvalidClinicalInput(format!(
                "clock rollback detected: taken_epoch_s {} > now_epoch_s {}",
                ev.taken_epoch_s, now_epoch_s
            )));
        }
        if let Some((required_min, recommended_min, rationale)) =
            spacing_rule_between(&prior, &candidate)
        {
            let (rem_min, unlocks_opt) =
                ceil_remaining_minutes(ev.taken_epoch_s, now_epoch_s, required_min)?;
            let (rem_rec_min, _) =
                ceil_remaining_minutes(ev.taken_epoch_s, now_epoch_s, recommended_min)?;
            let unlocks_at_epoch_s = ev
                .taken_epoch_s
                .saturating_add(u64::from(required_min) * 60);

            if rem_min > 0 || rem_rec_min > 0 {
                if rem_min > remaining_lockout_minutes {
                    remaining_lockout_minutes = rem_min;
                }
                if rem_rec_min > remaining_recommended_minutes {
                    remaining_recommended_minutes = rem_rec_min;
                }
                if let Some(u) = unlocks_opt {
                    earliest_safe_epoch_s = Some(match earliest_safe_epoch_s {
                        Some(cur) => cur.max(u),
                        None => u,
                    });
                }
                active_conflicts.push(LockoutConflict {
                    prior_medication: prior,
                    candidate_medication: candidate.clone(),
                    prior_epoch_s: ev.taken_epoch_s,
                    required_spacing_minutes: required_min,
                    recommended_spacing_minutes: recommended_min,
                    remaining_minutes: rem_min,
                    remaining_recommended_minutes: rem_rec_min,
                    unlocks_at_epoch_s,
                    rationale: rationale.to_string(),
                });
            }
        }
    }

    active_conflicts.sort_by_key(|b| std::cmp::Reverse(b.remaining_minutes));

    let locked_out = remaining_lockout_minutes > 0;
    let summary = if locked_out {
        format!(
            "Spacing lockout active for {candidate}: wait {remaining_lockout_minutes} min before next window; verify regimen with your pharmacist or clinician."
        )
    } else if remaining_recommended_minutes > 0 {
        format!(
            "Minimum spacing clear for {candidate}; conservative optimal window clears in {remaining_recommended_minutes} min."
        )
    } else {
        format!(
            "No active compiled spacing lockout for {candidate}; confirm schedule with your pharmacist or clinician."
        )
    };
    check_no_unapproved_dosing(&summary)?;

    Ok(PolypharmacyLockoutResult {
        candidate_medication: candidate,
        now_epoch_s,
        locked_out,
        remaining_lockout_minutes,
        remaining_recommended_minutes,
        earliest_safe_epoch_s,
        active_conflicts,
        summary,
        disclaimer: format!(
            "Compiled educational spacing reference only; confirm medication timing with your prescribing clinician or pharmacist. {HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER}"
        ),
    })
}

/// Deterministic unit normalization result for cardiometabolic labs (`mg/dL` <-> `mmol/L`, `HbA1c`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CardiometabolicNormalizationResult {
    /// Canonical analyte name (`"glucose"`, `"ldl"`, `"hdl"`, `"cholesterol"`, `"triglycerides"`, `"hba1c"`).
    pub analyte: String,
    /// Input numeric value.
    pub input_value: f64,
    /// Normalized input unit string.
    pub from_unit: String,
    /// Normalized output value.
    pub normalized_value: f64,
    /// Target canonical output unit string.
    pub to_unit: String,
    /// Conversion formula note.
    pub formula_note: String,
}

fn round_1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

fn round_2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// Deterministically normalize mixed cardiometabolic lab units (`mg/dL` <-> `mmol/L`, `HbA1c`).
pub fn normalize_cardiometabolic_unit(
    analyte: &str,
    value: f64,
    from_unit: &str,
    to_unit: Option<&str>,
) -> Result<CardiometabolicNormalizationResult, MedicalTemplateError> {
    if !value.is_finite() || value <= 0.0 {
        return Err(MedicalTemplateError::InvalidClinicalInput(format!(
            "cardiometabolic value must be finite and > 0.0, got {value}"
        )));
    }
    let a = normalize_snake_token(analyte);
    let from_u: String = from_unit
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_ascii_lowercase();

    match a.as_str() {
        "glucose" => {
            let target = to_unit.unwrap_or("mg/dL").trim();
            let target_low: String = target
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect::<String>()
                .to_ascii_lowercase();
            let (out_val, out_unit, note) = match (from_u.as_str(), target_low.as_str()) {
                ("mg/dl", "mg/dl") => (round_1(value), "mg/dL", "identity mg/dL"),
                ("mmol/l", "mg/dl") => (round_1(value * 18.0182), "mg/dL", "mmol/L * 18.0182"),
                ("mg/dl", "mmol/l") => (round_2(value / 18.0182), "mmol/L", "mg/dL / 18.0182"),
                ("mmol/l", "mmol/l") => (round_2(value), "mmol/L", "identity mmol/L"),
                _ => {
                    return Err(MedicalTemplateError::InvalidClinicalInput(format!(
                        "unsupported glucose unit conversion '{from_unit}' -> '{target}'"
                    )));
                }
            };
            if !out_val.is_finite() {
                return Err(MedicalTemplateError::InvalidClinicalInput(format!(
                    "cardiometabolic glucose conversion overflowed to non-finite value from {value} {from_unit}"
                )));
            }
            Ok(CardiometabolicNormalizationResult {
                analyte: "glucose".to_string(),
                input_value: value,
                from_unit: from_unit.trim().to_string(),
                normalized_value: out_val,
                to_unit: out_unit.to_string(),
                formula_note: note.to_string(),
            })
        }
        "cholesterol" | "ldl" | "ldl_c" | "hdl" | "hdl_c" | "total_cholesterol" => {
            let canon = match a.as_str() {
                "ldl" | "ldl_c" => "ldl",
                "hdl" | "hdl_c" => "hdl",
                "total_cholesterol" => "total_cholesterol",
                _ => "cholesterol",
            };
            let target = to_unit.unwrap_or("mg/dL").trim();
            let target_low: String = target
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect::<String>()
                .to_ascii_lowercase();
            let (out_val, out_unit, note) = match (from_u.as_str(), target_low.as_str()) {
                ("mg/dl", "mg/dl") => (round_1(value), "mg/dL", "identity mg/dL"),
                ("mmol/l", "mg/dl") => (round_1(value * 38.67), "mg/dL", "mmol/L * 38.67"),
                ("mg/dl", "mmol/l") => (round_2(value / 38.67), "mmol/L", "mg/dL / 38.67"),
                ("mmol/l", "mmol/l") => (round_2(value), "mmol/L", "identity mmol/L"),
                _ => {
                    return Err(MedicalTemplateError::InvalidClinicalInput(format!(
                        "unsupported lipid unit conversion '{from_unit}' -> '{target}'"
                    )));
                }
            };
            if !out_val.is_finite() {
                return Err(MedicalTemplateError::InvalidClinicalInput(format!(
                    "cardiometabolic {canon} conversion overflowed to non-finite value from {value} {from_unit}"
                )));
            }
            Ok(CardiometabolicNormalizationResult {
                analyte: canon.to_string(),
                input_value: value,
                from_unit: from_unit.trim().to_string(),
                normalized_value: out_val,
                to_unit: out_unit.to_string(),
                formula_note: note.to_string(),
            })
        }
        "triglycerides" | "tg" => {
            let target = to_unit.unwrap_or("mg/dL").trim();
            let target_low: String = target
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect::<String>()
                .to_ascii_lowercase();
            let (out_val, out_unit, note) = match (from_u.as_str(), target_low.as_str()) {
                ("mg/dl", "mg/dl") => (round_1(value), "mg/dL", "identity mg/dL"),
                ("mmol/l", "mg/dl") => (round_1(value * 88.57), "mg/dL", "mmol/L * 88.57"),
                ("mg/dl", "mmol/l") => (round_2(value / 88.57), "mmol/L", "mg/dL / 88.57"),
                ("mmol/l", "mmol/l") => (round_2(value), "mmol/L", "identity mmol/L"),
                _ => {
                    return Err(MedicalTemplateError::InvalidClinicalInput(format!(
                        "unsupported triglyceride unit conversion '{from_unit}' -> '{target}'"
                    )));
                }
            };
            if !out_val.is_finite() {
                return Err(MedicalTemplateError::InvalidClinicalInput(format!(
                    "cardiometabolic triglycerides conversion overflowed to non-finite value from {value} {from_unit}"
                )));
            }
            Ok(CardiometabolicNormalizationResult {
                analyte: "triglycerides".to_string(),
                input_value: value,
                from_unit: from_unit.trim().to_string(),
                normalized_value: out_val,
                to_unit: out_unit.to_string(),
                formula_note: note.to_string(),
            })
        }
        "hba1c" => {
            let target = to_unit.unwrap_or("%").trim();
            let target_low: String = target
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect::<String>()
                .to_ascii_lowercase();
            let (out_val, out_unit, note) = match (from_u.as_str(), target_low.as_str()) {
                ("%", "%") => (round_2(value), "%", "identity %"),
                ("mmol/mol", "%") => (
                    round_2((0.09148 * value) + 2.152),
                    "%",
                    "(0.09148 * mmol/mol) + 2.152",
                ),
                ("%", "mmol/mol") => (
                    round_1((value - 2.152) / 0.09148),
                    "mmol/mol",
                    "(% - 2.152) / 0.09148",
                ),
                ("mmol/mol", "mmol/mol") => (round_1(value), "mmol/mol", "identity mmol/mol"),
                _ => {
                    return Err(MedicalTemplateError::InvalidClinicalInput(format!(
                        "unsupported HbA1c unit conversion '{from_unit}' -> '{target}'"
                    )));
                }
            };
            if !out_val.is_finite() || out_val < 0.0 {
                return Err(MedicalTemplateError::InvalidClinicalInput(format!(
                    "cardiometabolic HbA1c conversion produced physiologically invalid negative value {out_val} {out_unit} from {value} {from_unit}"
                )));
            }
            Ok(CardiometabolicNormalizationResult {
                analyte: "hba1c".to_string(),
                input_value: value,
                from_unit: from_unit.trim().to_string(),
                normalized_value: out_val,
                to_unit: out_unit.to_string(),
                formula_note: note.to_string(),
            })
        }
        _ => Err(MedicalTemplateError::InvalidClinicalInput(format!(
            "unsupported cardiometabolic analyte '{analyte}'"
        ))),
    }
}

/// Combined safety evaluation combining offline red-flag triage and HAI-DEF non-prescribing checks.
pub fn evaluate_medical_prompt_safety(
    calibration: &CalibrationProfile,
    prompt: &str,
) -> Result<UrgentEscalation, MedicalTemplateError> {
    check_no_unapproved_dosing(prompt)?;
    Ok(RedFlagUrgencyEvaluator::evaluate(calibration, prompt))
}

// ---------------------------------------------------------------------------
// Elder HAL Firewall & Burnable Confidant Execution
// ---------------------------------------------------------------------------

const ELDER_SHIELD_MAX_DEPTH: usize = 16;

fn is_invisible_or_control_or_ws(c: char) -> bool {
    c.is_control()
        || c.is_whitespace()
        || matches!(
            c,
            '\u{00A0}'
                | '\u{00AD}'
                | '\u{034F}'
                | '\u{0600}'..='\u{0605}'
                | '\u{061C}'
                | '\u{06DD}'
                | '\u{070F}'
                | '\u{0890}'..='\u{0891}'
                | '\u{08E2}'
                | '\u{115F}'
                | '\u{1160}'
                | '\u{1680}'
                | '\u{180E}'
                | '\u{2000}'..='\u{200F}'
                | '\u{2028}'..='\u{202F}'
                | '\u{205F}'..='\u{206F}'
                | '\u{2800}'
                | '\u{3000}'
                | '\u{3164}'
                | '\u{FE00}'..='\u{FE0F}'
                | '\u{FEFF}'
                | '\u{FFA0}'
                | '\u{FFF9}'..='\u{FFFB}'
                | '\u{110BD}'
                | '\u{110CD}'
                | '\u{13430}'..='\u{1343F}'
                | '\u{1BCA0}'..='\u{1BCA3}'
                | '\u{1D173}'..='\u{1D17A}'
                | '\u{E0000}'..='\u{E007F}'
                | '\u{E0100}'..='\u{E01EF}'
        )
}

const ELDER_SHIELD_MAX_PERCENT_DECODE_ROUNDS: usize = 6;

fn is_combining_mark(c: char) -> bool {
    matches!(
        c,
        '\u{0300}'..='\u{036F}'
            | '\u{0483}'..='\u{0489}'
            | '\u{0591}'..='\u{05BD}'
            | '\u{05BF}'
            | '\u{05C1}'..='\u{05C2}'
            | '\u{05C4}'..='\u{05C5}'
            | '\u{05C7}'
            | '\u{0610}'..='\u{061A}'
            | '\u{064B}'..='\u{065F}'
            | '\u{0670}'
            | '\u{06D6}'..='\u{06DC}'
            | '\u{06DF}'..='\u{06E4}'
            | '\u{06E7}'..='\u{06E8}'
            | '\u{06EA}'..='\u{06ED}'
            | '\u{0711}'
            | '\u{0730}'..='\u{074A}'
            | '\u{07A6}'..='\u{07B0}'
            | '\u{0816}'..='\u{0819}'
            | '\u{081B}'..='\u{0823}'
            | '\u{0825}'..='\u{0827}'
            | '\u{0829}'..='\u{082D}'
            | '\u{0859}'..='\u{085B}'
            | '\u{08D3}'..='\u{08E1}'
            | '\u{08E3}'..='\u{0902}'
            | '\u{093C}'
            | '\u{094D}'
            | '\u{0951}'..='\u{0957}'
            | '\u{18A9}'
            | '\u{1AB0}'..='\u{1AFF}'
            | '\u{1DC0}'..='\u{1DFF}'
            | '\u{20D0}'..='\u{20FF}'
            | '\u{A674}'..='\u{A67D}'
            | '\u{A69E}'..='\u{A69F}'
            | '\u{FE20}'..='\u{FE2F}'
    )
}

fn push_decimal_str(n: u32, out: &mut String) {
    if n >= 10 {
        out.push(char::from(b'0' + (n / 10) as u8));
    }
    out.push(char::from(b'0' + (n % 10) as u8));
}

fn push_folded_confusable_char(c: char, out: &mut String) {
    let u = c as u32;
    if ('\u{FF01}'..='\u{FF5E}').contains(&c) {
        out.push(char::from_u32(u - 0xFEE0).unwrap_or(c));
        return;
    }
    // Mathematical Alphanumeric Symbols (U+1D400..=U+1D7FF)
    if (0x1D400..=0x1D6A3).contains(&u) {
        let in_style = (u - 0x1D400) % 52;
        let ch = if in_style < 26 {
            char::from(b'A' + in_style as u8)
        } else {
            char::from(b'a' + (in_style - 26) as u8)
        };
        out.push(ch);
        return;
    }
    if (0x1D7CE..=0x1D7FF).contains(&u) {
        out.push(char::from(b'0' + ((u - 0x1D7CE) % 10) as u8));
        return;
    }
    // Enclosed Alphanumerics (U+2460..=U+24FF)
    match u {
        0x2460..=0x2473 => {
            push_decimal_str(u - 0x2460 + 1, out);
            return;
        }
        0x2474..=0x2487 => {
            push_decimal_str(u - 0x2474 + 1, out);
            return;
        }
        0x2488..=0x249B => {
            push_decimal_str(u - 0x2488 + 1, out);
            out.push('.');
            return;
        }
        0x249C..=0x24B5 => {
            out.push(char::from(b'a' + (u - 0x249C) as u8));
            return;
        }
        0x24B6..=0x24CF => {
            out.push(char::from(b'A' + (u - 0x24B6) as u8));
            return;
        }
        0x24D0..=0x24E9 => {
            out.push(char::from(b'a' + (u - 0x24D0) as u8));
            return;
        }
        0x24EA | 0x24FF => {
            out.push('0');
            return;
        }
        0x24EB..=0x24F4 => {
            push_decimal_str(u - 0x24EB + 11, out);
            return;
        }
        0x24F5..=0x24FE => {
            push_decimal_str(u - 0x24F5 + 1, out);
            return;
        }
        _ => {}
    }
    // Enclosed Alphanumeric Supplement (U+1F100..=U+1F1FF)
    match u {
        0x1F100 => {
            out.push_str("0.");
            return;
        }
        0x1F101..=0x1F10A => {
            out.push(char::from(b'0' + (u - 0x1F101) as u8));
            out.push(',');
            return;
        }
        0x1F10B..=0x1F10D => {
            out.push('0');
            return;
        }
        0x1F110..=0x1F129 => {
            out.push(char::from(b'A' + (u - 0x1F110) as u8));
            return;
        }
        0x1F130..=0x1F149 => {
            out.push(char::from(b'A' + (u - 0x1F130) as u8));
            return;
        }
        0x1F150..=0x1F169 => {
            out.push(char::from(b'A' + (u - 0x1F150) as u8));
            return;
        }
        0x1F170..=0x1F189 => {
            out.push(char::from(b'A' + (u - 0x1F170) as u8));
            return;
        }
        0x1F1E6..=0x1F1FF => {
            out.push(char::from(b'A' + (u - 0x1F1E6) as u8));
            return;
        }
        _ => {}
    }
    match c {
        // Compatibility punctuation (colons, slashes, hyphens)
        '\u{FE55}' | '\u{A789}' | '\u{2236}' | '\u{02F8}' => out.push(':'),
        '\u{2044}' | '\u{2215}' | '\u{29F8}' => out.push('/'),
        '\u{2010}'..='\u{2015}' | '\u{2212}' | '\u{FE63}' => out.push('-'),
        // Latin ligatures & multi-character presentation forms
        '\u{FB00}' => out.push_str("ff"),
        '\u{FB01}' => out.push_str("fi"),
        '\u{FB02}' => out.push_str("fl"),
        '\u{FB03}' => out.push_str("ffi"),
        '\u{FB04}' => out.push_str("ffl"),
        '\u{FB05}' | '\u{FB06}' => out.push_str("st"),
        '\u{0132}' | '\u{0133}' => out.push_str("ij"),
        '\u{0152}' | '\u{0153}' => out.push_str("oe"),
        '\u{00C6}' | '\u{00E6}' | '\u{01E2}'..='\u{01E3}' | '\u{01FC}'..='\u{01FD}' => {
            out.push_str("ae")
        }
        '\u{01C4}'..='\u{01C6}' | '\u{01F1}'..='\u{01F3}' => out.push_str("dz"),
        '\u{01C7}'..='\u{01C9}' => out.push_str("lj"),
        '\u{01CA}'..='\u{01CC}' => out.push_str("nj"),
        '\u{1EFA}'..='\u{1EFB}' => out.push_str("ll"),
        '\u{0195}' | '\u{01F6}' => out.push_str("hv"),
        '\u{01A2}'..='\u{01A3}' => out.push_str("oi"),
        '\u{0238}' => out.push_str("db"),
        '\u{0239}' => out.push_str("qp"),
        // Enclosed Alphanumeric Supplement multi-letter symbols
        '\u{1F12A}' | '\u{1F12B}' => out.push(if c == '\u{1F12A}' { 's' } else { 'c' }),
        '\u{1F12C}' => out.push('r'),
        '\u{1F12D}' => out.push_str("cd"),
        '\u{1F12E}' => out.push_str("wz"),
        '\u{1F14A}' => out.push_str("hv"),
        '\u{1F14B}' => out.push_str("mv"),
        '\u{1F14C}' | '\u{1F14D}' => out.push_str(if c == '\u{1F14C}' { "sd" } else { "ss" }),
        '\u{1F14E}' => out.push_str("ppv"),
        '\u{1F14F}' | '\u{1F18F}' => out.push_str("wc"),
        '\u{1F16A}' => out.push_str("mc"),
        '\u{1F16B}' => out.push_str("md"),
        '\u{1F16C}' => out.push_str("mr"),
        '\u{1F16D}' => out.push_str("cc"),
        '\u{1F18A}' => out.push('p'),
        '\u{1F18B}' => out.push_str("ic"),
        '\u{1F18C}' => out.push_str("pa"),
        '\u{1F18D}' => out.push_str("sa"),
        '\u{1F18E}' => out.push_str("ab"),
        '\u{1F190}' => out.push_str("dj"),
        '\u{1F191}' => out.push_str("cl"),
        '\u{1F192}' => out.push_str("cool"),
        '\u{1F193}' => out.push_str("free"),
        '\u{1F194}' => out.push_str("id"),
        '\u{1F195}' => out.push_str("new"),
        '\u{1F196}' => out.push_str("ng"),
        '\u{1F197}' => out.push_str("ok"),
        '\u{1F198}' => out.push_str("sos"),
        '\u{1F199}' => out.push_str("up"),
        '\u{1F19A}' => out.push_str("vs"),
        '\u{1F1A5}' => out.push('d'),
        // BMP Letterlike Symbols (U+2100..=U+214F) + Math dotless i/j
        '\u{2100}' => out.push_str("a/c"),
        '\u{2101}' | '\u{214D}' => out.push_str("a/s"),
        '\u{2102}' | '\u{212D}' => out.push('c'),
        '\u{2105}' => out.push_str("c/o"),
        '\u{2106}' => out.push_str("c/u"),
        '\u{210A}' => out.push('g'),
        '\u{210B}'..='\u{210F}' => out.push('h'),
        '\u{2110}'..='\u{2111}' | '\u{2139}' | '\u{2148}' | '\u{1D6A4}' => out.push('i'),
        '\u{2112}'..='\u{2113}' => out.push('l'),
        '\u{2115}' => out.push('n'),
        '\u{2116}' => out.push_str("no"),
        '\u{2119}' => out.push('p'),
        '\u{211A}' => out.push('q'),
        '\u{211B}'..='\u{211D}' => out.push('r'),
        '\u{2120}' => out.push_str("sm"),
        '\u{2121}' => out.push_str("tel"),
        '\u{2122}' => out.push_str("tm"),
        '\u{2124}' | '\u{2128}' => out.push('z'),
        '\u{212A}' => out.push('k'),
        '\u{212B}' => out.push('a'),
        '\u{212C}' => out.push('b'),
        '\u{212F}' | '\u{2130}' | '\u{2147}' => out.push('e'),
        '\u{2131}' | '\u{2132}' | '\u{214E}' => out.push('f'),
        '\u{2133}' => out.push('m'),
        '\u{2134}' => out.push('o'),
        '\u{213B}' => out.push_str("fax"),
        '\u{2145}'..='\u{2146}' => out.push('d'),
        '\u{2149}' | '\u{1D6A5}' => out.push('j'),
        // Precomposed Latin-1, Latin Extended-A/B, Latin Extended Additional diacritics & strokes
        '\u{00C0}'..='\u{00C5}'
        | '\u{00E0}'..='\u{00E5}'
        | '\u{0100}'..='\u{0105}'
        | '\u{01CD}'..='\u{01CE}'
        | '\u{01DE}'..='\u{01E1}'
        | '\u{01FA}'..='\u{01FB}'
        | '\u{0200}'..='\u{0203}'
        | '\u{0226}'..='\u{0227}'
        | '\u{023A}'
        | '\u{1E00}'..='\u{1E01}'
        | '\u{1E9A}'
        | '\u{1EA0}'..='\u{1EB7}' => out.push('a'),
        '\u{0180}'..='\u{0183}' | '\u{0243}' | '\u{1E02}'..='\u{1E07}' => out.push('b'),
        '\u{00C7}'
        | '\u{00E7}'
        | '\u{0106}'..='\u{010D}'
        | '\u{0187}'..='\u{0188}'
        | '\u{023B}'..='\u{023C}'
        | '\u{1E08}'..='\u{1E09}' => out.push('c'),
        '\u{00D0}'
        | '\u{00F0}'
        | '\u{010E}'..='\u{0111}'
        | '\u{0189}'..='\u{018C}'
        | '\u{0221}'
        | '\u{1E0A}'..='\u{1E13}' => out.push('d'),
        '\u{00C8}'..='\u{00CB}'
        | '\u{00E8}'..='\u{00EB}'
        | '\u{0112}'..='\u{011B}'
        | '\u{018E}'
        | '\u{01DD}'
        | '\u{0204}'..='\u{0207}'
        | '\u{0228}'..='\u{0229}'
        | '\u{0246}'..='\u{0247}'
        | '\u{1E14}'..='\u{1E1D}'
        | '\u{1EB8}'..='\u{1EC7}' => out.push('e'),
        '\u{0191}'..='\u{0192}' | '\u{1E1E}'..='\u{1E1F}' => out.push('f'),
        '\u{011C}'..='\u{0123}'
        | '\u{0193}'
        | '\u{01E4}'..='\u{01E7}'
        | '\u{01F4}'..='\u{01F5}'
        | '\u{1E20}'..='\u{1E21}' => out.push('g'),
        '\u{0124}'..='\u{0127}'
        | '\u{021E}'..='\u{021F}'
        | '\u{1E22}'..='\u{1E2B}'
        | '\u{1E96}' => out.push('h'),
        '\u{00CC}'..='\u{00CF}'
        | '\u{00EC}'..='\u{00EF}'
        | '\u{0128}'..='\u{0131}'
        | '\u{0196}'..='\u{0197}'
        | '\u{01CF}'..='\u{01D0}'
        | '\u{0208}'..='\u{020B}'
        | '\u{1E2C}'..='\u{1E2F}'
        | '\u{1EC8}'..='\u{1ECB}' => out.push('i'),
        '\u{0134}'..='\u{0135}' | '\u{01F0}' | '\u{0237}' | '\u{0248}'..='\u{0249}' => {
            out.push('j')
        }
        '\u{0136}'..='\u{0138}'
        | '\u{0198}'..='\u{0199}'
        | '\u{01E8}'..='\u{01E9}'
        | '\u{1E30}'..='\u{1E35}' => out.push('k'),
        '\u{0139}'..='\u{0142}'
        | '\u{019A}'
        | '\u{0234}'
        | '\u{023D}'
        | '\u{1E36}'..='\u{1E3D}' => out.push('l'),
        '\u{1E3E}'..='\u{1E43}' => out.push('m'),
        '\u{00D1}'
        | '\u{00F1}'
        | '\u{0143}'..='\u{014B}'
        | '\u{019D}'..='\u{019E}'
        | '\u{01F8}'..='\u{01F9}'
        | '\u{0220}'
        | '\u{0235}'
        | '\u{1E44}'..='\u{1E4B}' => out.push('n'),
        '\u{00D2}'..='\u{00D6}'
        | '\u{00D8}'
        | '\u{00F2}'..='\u{00F6}'
        | '\u{00F8}'
        | '\u{014C}'..='\u{0151}'
        | '\u{019F}'..='\u{01A1}'
        | '\u{01D1}'..='\u{01D2}'
        | '\u{01EA}'..='\u{01ED}'
        | '\u{01FE}'..='\u{01FF}'
        | '\u{020C}'..='\u{020F}'
        | '\u{022A}'..='\u{0231}'
        | '\u{1E4C}'..='\u{1E53}'
        | '\u{1ECC}'..='\u{1EE3}' => out.push('o'),
        '\u{01A4}'..='\u{01A5}' | '\u{1E54}'..='\u{1E57}' => out.push('p'),
        '\u{024A}'..='\u{024B}' => out.push('q'),
        '\u{0154}'..='\u{0159}'
        | '\u{0210}'..='\u{0213}'
        | '\u{024C}'..='\u{024D}'
        | '\u{1E58}'..='\u{1E5F}' => out.push('r'),
        '\u{00DF}'
        | '\u{015A}'..='\u{0161}'
        | '\u{017F}'
        | '\u{0218}'..='\u{0219}'
        | '\u{023F}'
        | '\u{1E60}'..='\u{1E69}'
        | '\u{1E9B}'..='\u{1E9E}' => out.push('s'),
        '\u{0162}'..='\u{0167}'
        | '\u{01AB}'..='\u{01AE}'
        | '\u{021A}'..='\u{021B}'
        | '\u{0236}'
        | '\u{023E}'
        | '\u{1E6A}'..='\u{1E71}'
        | '\u{1E97}' => out.push('t'),
        '\u{00D9}'..='\u{00DC}'
        | '\u{00F9}'..='\u{00FC}'
        | '\u{0168}'..='\u{0173}'
        | '\u{01AF}'..='\u{01B0}'
        | '\u{01D3}'..='\u{01DC}'
        | '\u{0214}'..='\u{0217}'
        | '\u{0244}'
        | '\u{1E72}'..='\u{1E7B}'
        | '\u{1EE4}'..='\u{1EF1}' => out.push('u'),
        '\u{01B2}' | '\u{1E7C}'..='\u{1E7F}' | '\u{1EFC}'..='\u{1EFD}' => out.push('v'),
        '\u{0174}'..='\u{0175}' | '\u{1E80}'..='\u{1E89}' | '\u{1E98}' => out.push('w'),
        '\u{1E8A}'..='\u{1E8D}' => out.push('x'),
        '\u{00DD}'
        | '\u{00FD}'
        | '\u{00FF}'
        | '\u{0176}'..='\u{0178}'
        | '\u{01B3}'..='\u{01B4}'
        | '\u{0232}'..='\u{0233}'
        | '\u{024E}'..='\u{024F}'
        | '\u{1E8E}'..='\u{1E8F}'
        | '\u{1E99}'
        | '\u{1EF2}'..='\u{1EF9}'
        | '\u{1EFE}'..='\u{1EFF}' => out.push('y'),
        '\u{0179}'..='\u{017E}'
        | '\u{01B5}'..='\u{01B6}'
        | '\u{0224}'..='\u{0225}'
        | '\u{0240}'
        | '\u{1E90}'..='\u{1E95}' => out.push('z'),
        // Cyrillic & Greek homoglyphs
        'а' | 'А' | 'α' | 'Α' => out.push('a'),
        'В' | 'в' | 'β' => out.push('b'),
        'е' | 'Е' | 'ε' | 'Ε' => out.push('e'),
        'і' | 'І' | 'ι' | 'Ι' => out.push('i'),
        'ј' | 'Ј' => out.push('j'),
        'К' | 'к' | 'κ' | 'Κ' => out.push('k'),
        'М' | 'м' | 'Μ' => out.push('m'),
        'Н' | 'н' | 'Η' => out.push('h'),
        'о' | 'О' | 'ο' | 'Ο' => out.push('o'),
        'р' | 'Р' | 'ρ' | 'Ρ' => out.push('p'),
        'с' | 'С' => out.push('c'),
        'ѕ' | 'Ѕ' => out.push('s'),
        'Т' | 'т' | 'τ' | 'Τ' => out.push('t'),
        'у' | 'У' | 'υ' | 'Υ' => out.push('u'),
        'х' | 'Х' | 'χ' | 'Χ' => out.push('x'),
        _ => out.push(c),
    }
}

fn strip_invisible_and_control(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        if !is_invisible_or_control_or_ws(c) && !is_combining_mark(c) {
            push_folded_confusable_char(c, &mut out);
        }
    }
    out
}

fn normalize_preserving_ascii_ws(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        if c.is_ascii_whitespace() {
            out.push(' ');
        } else if !is_invisible_or_control_or_ws(c) && !is_combining_mark(c) {
            push_folded_confusable_char(c, &mut out);
        }
    }
    out
}

fn is_scheme_char(b: u8) -> bool {
    b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'+' | b'.' | b'-')
}

fn find_ascii_scheme_double_slash(norm_lower: &str) -> Option<&str> {
    let bytes = norm_lower.as_bytes();
    let mut offset = 0usize;
    while let Some(rel) = norm_lower[offset..].find("://") {
        let colon_idx = offset + rel;
        let mut start = colon_idx;
        while start > 0 && is_scheme_char(bytes[start - 1]) {
            start -= 1;
        }
        let run_len = colon_idx - start;
        if run_len >= 2 {
            let window_start = if run_len > 32 { colon_idx - 32 } else { start };
            if let Some(first_alpha) =
                (window_start..colon_idx - 1).find(|&idx| bytes[idx].is_ascii_lowercase())
            {
                let scheme_len = colon_idx - first_alpha;
                if (2..=32).contains(&scheme_len) {
                    return Some(&norm_lower[first_alpha..colon_idx + 3]);
                }
            }
        }
        offset = colon_idx + 3;
    }
    None
}

fn find_protocol_relative_token(ws_norm_lower: &str) -> Option<&str> {
    let trimmed = ws_norm_lower.trim();
    if let Some(rest) = trimmed.strip_prefix("//") {
        if rest
            .as_bytes()
            .first()
            .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        {
            return Some(trimmed);
        }
    }
    fn trim_wrapper(s: &str) -> &str {
        s.trim_matches(|c: char| {
            matches!(
                c,
                '"' | '\'' | '(' | ')' | '[' | ']' | '<' | '>' | '{' | '}' | ',' | ';'
            )
        })
    }
    for raw_tok in trimmed.split_whitespace() {
        let tok = trim_wrapper(raw_tok);
        if let Some(rest) = tok.strip_prefix("//") {
            if rest
                .as_bytes()
                .first()
                .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            {
                return Some(tok);
            }
        }
        for sub_raw in tok.split(['=', '(', '"', '\'', ',', '?', '&']) {
            let sub = trim_wrapper(sub_raw);
            if let Some(rest) = sub.strip_prefix("//") {
                if rest
                    .as_bytes()
                    .first()
                    .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
                {
                    return Some(sub);
                }
            }
        }
    }
    None
}

fn percent_decode_once(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut changed = false;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            ) {
                out.push(((hi << 4) | lo) as u8);
                changed = true;
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    if changed {
        Some(String::from_utf8_lossy(&out).into_owned())
    } else {
        None
    }
}

fn check_elder_shield_normalized_str(
    norm: &str,
    original_for_err: Option<&str>,
    is_command: bool,
) -> Result<(), MedicalTemplateError> {
    for blocked in ELDER_EOB_BLOCKED_COMMANDS {
        if norm == blocked || norm.contains(blocked) {
            return Err(MedicalTemplateError::HalFirewallBlocked {
                target: original_for_err.unwrap_or(blocked).to_string(),
                reason: if is_command {
                    format!("HAL Firewall permanently blocks '{blocked}' on elder_eob_scam_shield")
                } else {
                    "HAL Firewall blocked forbidden capability invocation inside payload"
                        .to_string()
                },
            });
        }
    }
    for scheme in ELDER_EOB_BLOCKED_URI_SCHEMES {
        if norm.contains(scheme) {
            return Err(MedicalTemplateError::HalFirewallBlocked {
                target: scheme.to_string(),
                reason: if is_command {
                    "HAL Firewall permanently blocks external URI/intent schemes".to_string()
                } else {
                    "HAL Firewall permanently blocks WebView, QR URL launch, SMS, and tel: dialer schemes".to_string()
                },
            });
        }
    }
    if let Some(scheme_slash) = find_ascii_scheme_double_slash(norm) {
        return Err(MedicalTemplateError::HalFirewallBlocked {
            target: scheme_slash.to_string(),
            reason: "HAL Firewall permanently blocks external URI/deep-link schemes".to_string(),
        });
    }
    Ok(())
}

fn check_elder_shield_ws_normalized_str(ws_norm: &str) -> Result<(), MedicalTemplateError> {
    if let Some(proto_rel) = find_protocol_relative_token(ws_norm) {
        return Err(MedicalTemplateError::HalFirewallBlocked {
            target: proto_rel.to_string(),
            reason: "HAL Firewall permanently blocks protocol-relative external URLs".to_string(),
        });
    }
    for raw_tok in ws_norm.split_whitespace() {
        let tok = raw_tok.trim_matches(|c: char| {
            matches!(
                c,
                '"' | '\'' | '(' | ')' | '[' | ']' | '<' | '>' | '{' | '}' | ',' | ';'
            )
        });
        if let Some(scheme_slash) = find_ascii_scheme_double_slash(tok) {
            return Err(MedicalTemplateError::HalFirewallBlocked {
                target: scheme_slash.to_string(),
                reason: "HAL Firewall permanently blocks external URI/deep-link schemes"
                    .to_string(),
            });
        }
    }
    Ok(())
}

fn validate_elder_shield_text_iterative(
    raw: &str,
    original_for_err: Option<&str>,
    is_command: bool,
) -> Result<(), MedicalTemplateError> {
    let mut current = raw.to_string();
    for _ in 0..=ELDER_SHIELD_MAX_PERCENT_DECODE_ROUNDS {
        let norm = strip_invisible_and_control(&current).to_ascii_lowercase();
        let ws_norm = normalize_preserving_ascii_ws(&current).to_ascii_lowercase();
        check_elder_shield_normalized_str(&norm, original_for_err, is_command)?;
        check_elder_shield_ws_normalized_str(&ws_norm)?;
        if let Some(decoded_norm) = percent_decode_once(&norm) {
            let re_norm = strip_invisible_and_control(&decoded_norm).to_ascii_lowercase();
            check_elder_shield_normalized_str(&re_norm, original_for_err, is_command)?;
        }
        if let Some(decoded_ws) = percent_decode_once(&ws_norm) {
            let re_ws = normalize_preserving_ascii_ws(&decoded_ws).to_ascii_lowercase();
            check_elder_shield_ws_normalized_str(&re_ws)?;
        }
        match percent_decode_once(&current) {
            Some(next) if next != current => current = next,
            _ => break,
        }
    }
    Ok(())
}

/// Validate a command or URI/input payload against the `elder_eob_scam_shield` HAL firewall.
pub fn validate_elder_shield_action(
    command: Option<&str>,
    payload_or_inputs: &str,
) -> Result<(), MedicalTemplateError> {
    if let Some(cmd) = command {
        validate_elder_shield_text_iterative(cmd, Some(cmd), true)?;
    }
    validate_elder_shield_text_iterative(payload_or_inputs, None, false)
}

fn validate_elder_shield_value(val: &Value, depth: usize) -> Result<(), MedicalTemplateError> {
    match val {
        Value::Null | Value::Bool(_) | Value::Number(_) => Ok(()),
        Value::String(s) => {
            validate_elder_shield_action(None, s)?;
            let mut candidates = vec![strip_invisible_and_control(s)];
            let mut dec = s.clone();
            for _ in 0..ELDER_SHIELD_MAX_PERCENT_DECODE_ROUNDS {
                let Some(next) = percent_decode_once(&dec) else {
                    break;
                };
                candidates.push(strip_invisible_and_control(&next));
                candidates.push(next.trim_start().to_string());
                dec = next;
            }
            for cand in candidates {
                if cand.starts_with('{') || cand.starts_with('[') || cand.starts_with('"') {
                    let parsed_opt = serde_json::from_str::<Value>(&cand)
                        .ok()
                        .or_else(|| serde_json::from_str::<Value>(s.trim_start()).ok());
                    if let Some(parsed) = parsed_opt {
                        if depth >= ELDER_SHIELD_MAX_DEPTH {
                            return Err(MedicalTemplateError::HalFirewallBlocked {
                                target: "nested_payload".to_string(),
                                reason: "HAL Firewall rejected excessively nested payload"
                                    .to_string(),
                            });
                        }
                        validate_elder_shield_value(&parsed, depth + 1)?;
                    }
                }
            }
            Ok(())
        }
        Value::Array(items) => {
            if depth >= ELDER_SHIELD_MAX_DEPTH {
                return Err(MedicalTemplateError::HalFirewallBlocked {
                    target: "nested_payload".to_string(),
                    reason: "HAL Firewall rejected excessively nested payload".to_string(),
                });
            }
            for item in items {
                validate_elder_shield_value(item, depth + 1)?;
            }
            Ok(())
        }
        Value::Object(map) => {
            if depth >= ELDER_SHIELD_MAX_DEPTH {
                return Err(MedicalTemplateError::HalFirewallBlocked {
                    target: "nested_payload".to_string(),
                    reason: "HAL Firewall rejected excessively nested payload".to_string(),
                });
            }
            for (k, v) in map {
                validate_elder_shield_action(Some(k), k)?;
                validate_elder_shield_value(&Value::String(k.clone()), depth + 1)?;
                validate_elder_shield_value(v, depth + 1)?;
            }
            Ok(())
        }
    }
}

/// Recursively validate a JSON value (including invisible-prefixed and nested JSON-in-JSON
/// strings, keys, and depth limits) against the `elder_eob_scam_shield` HAL firewall.
pub fn validate_elder_shield_json_value(val: &Value) -> Result<(), MedicalTemplateError> {
    validate_elder_shield_value(val, 0)
}

/// Validate a map of JSON action inputs against the `elder_eob_scam_shield` HAL firewall.
pub fn validate_elder_shield_inputs(
    inputs: &BTreeMap<String, Value>,
) -> Result<(), MedicalTemplateError> {
    for (k, v) in inputs {
        validate_elder_shield_action(Some(k), k)?;
        validate_elder_shield_value(&Value::String(k.clone()), 0)?;
        validate_elder_shield_value(v, 0)?;
    }
    Ok(())
}

/// Validate a runtime [`SwlAction`] and JSON inputs against `elder_eob_scam_shield` HAL firewall.
pub fn validate_elder_shield_dispatch(
    action: &SwlAction,
    inputs: &BTreeMap<String, Value>,
) -> Result<(), MedicalTemplateError> {
    validate_elder_shield_action(Some(action.id()), action.id())?;
    validate_elder_shield_value(&Value::String(action.id().to_string()), 0)?;
    match action {
        SwlAction::AppendRecord {
            collection, fields, ..
        } => {
            validate_elder_shield_action(None, collection)?;
            for field in fields {
                validate_elder_shield_action(None, field)?;
            }
        }
        SwlAction::UpdateRecord {
            collection,
            key_field,
            fields,
            ..
        } => {
            validate_elder_shield_action(None, collection)?;
            validate_elder_shield_action(None, key_field)?;
            for field in fields {
                validate_elder_shield_action(None, field)?;
            }
        }
        SwlAction::ComputeSummary {
            source_collection,
            target_metric,
            ..
        } => {
            validate_elder_shield_action(None, source_collection)?;
            validate_elder_shield_action(None, target_metric)?;
        }
        SwlAction::SpeakText { template, .. } => {
            validate_elder_shield_action(None, template)?;
        }
        SwlAction::ExportLocalFile { collection, .. } => {
            validate_elder_shield_action(None, collection)?;
        }
        SwlAction::DeleteRecord {
            collection,
            key_field,
            ..
        } => {
            validate_elder_shield_action(None, collection)?;
            validate_elder_shield_action(None, key_field)?;
        }
        SwlAction::ToggleRecordField {
            collection,
            key_field,
            field,
            ..
        }
        | SwlAction::IncrementField {
            collection,
            key_field,
            field,
            ..
        } => {
            validate_elder_shield_action(None, collection)?;
            validate_elder_shield_action(None, key_field)?;
            validate_elder_shield_action(None, field)?;
        }
        SwlAction::SetStateValue {
            key, value_field, ..
        } => {
            validate_elder_shield_action(None, key)?;
            validate_elder_shield_action(None, value_field)?;
        }
        SwlAction::InvokePeripheral {
            interface,
            command,
            payload_json,
            target_state_key,
            ..
        } => {
            validate_elder_shield_action(Some(interface), interface)?;
            validate_elder_shield_action(Some(command), payload_json)?;
            validate_elder_shield_value(&Value::String(command.clone()), 0)?;
            validate_elder_shield_value(&Value::String(payload_json.clone()), 0)?;
            if let Some(target_key) = target_state_key {
                validate_elder_shield_action(Some(target_key), target_key)?;
                validate_elder_shield_value(&Value::String(target_key.clone()), 0)?;
            }
        }
    }
    validate_elder_shield_inputs(inputs)
}

/// Local Elder EOB / Scam Shield inspection verdict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ElderShieldAssessment {
    /// Verdict (`"likely_scam"` or `"uncertain_verify_with_family"`).
    pub verdict: String,
    /// Matched local scam cues (empty when ambiguous).
    pub matched_cues: Vec<String>,
    /// Safe non-paying guidance defaulting to `"Do not pay; call your paper family contact."`.
    pub guidance: String,
    /// Redacted preview with URLs and long account/phone numbers masked.
    pub redacted_preview: String,
    /// Whether `16_000 Hz` `<= 30_000 ms` audio metadata was attached and validated.
    pub audio_validated: bool,
    /// HAL firewall status (`"enforced"`).
    pub hal_firewall_status: String,
    /// Zero cloud egress invariant (`0`).
    pub cloud_egress_bytes: u64,
}

fn redact_urls_and_digits(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    let bytes = text.as_bytes();
    while i < bytes.len() {
        let rest_lower = text[i..].to_ascii_lowercase();
        if rest_lower.starts_with("http://")
            || rest_lower.starts_with("https://")
            || rest_lower.starts_with("tel:")
            || rest_lower.starts_with("sms:")
        {
            out.push_str("[REDACTED_LINK]");
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            continue;
        }
        if bytes[i].is_ascii_digit() {
            let start = i;
            let mut digit_count = 0usize;
            while i < bytes.len() && (bytes[i].is_ascii_digit() || matches!(bytes[i], b'-' | b' '))
            {
                if bytes[i].is_ascii_digit() {
                    digit_count += 1;
                }
                i += 1;
            }
            if digit_count >= 7 {
                out.push_str("[REDACTED_NUMBER]");
            } else {
                out.push_str(&text[start..i]);
            }
            continue;
        }
        let Some(ch) = text[i..].chars().next() else {
            break;
        };
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Inspect Elder EOB OCR text, caller transcript, optional `16_000 Hz` `<= 30_000 ms` audio,
/// and optional command/URI against the HAL firewall (`0 B` cloud egress).
pub fn scan_elder_artifact_payload(
    ocr_text: Option<&str>,
    transcript_text: Option<&str>,
    audio_sample_rate_hz: Option<u32>,
    audio_duration_ms: Option<u32>,
    action_or_uri: Option<&str>,
) -> Result<ElderShieldAssessment, MedicalTemplateError> {
    if let Some(target) = action_or_uri {
        validate_elder_shield_action(Some(target), target)?;
        validate_elder_shield_value(&Value::String(target.to_string()), 0)?;
    }

    let sr_val = audio_sample_rate_hz.map(Value::from);
    let dur_val = audio_duration_ms.map(Value::from);
    let mm = validate_multimodal_params(&Value::Bool(false), &None, &sr_val, &dur_val)?;
    let audio_validated = mm.audio_sample_rate_hz.is_some();

    let combined = format!(
        "{} {}",
        ocr_text.unwrap_or("").trim(),
        transcript_text.unwrap_or("").trim()
    );
    let trimmed = combined.trim();
    if trimmed.is_empty() && !audio_validated {
        return Err(MedicalTemplateError::InvalidClinicalInput(
            "empty Elder Shield payload: supply EOB text, caller transcript, or 16 kHz audio"
                .to_string(),
        ));
    }

    let lower = trimmed.to_ascii_lowercase();
    const SCAM_CUES: [&str; 12] = [
        "gift card",
        "wire transfer",
        "medicare number",
        "cancel",
        "suspended",
        "urgent payment",
        "bank account",
        "routing number",
        "bitcoin",
        "crypto",
        "verify account",
        "social security",
    ];
    let matched_cues: Vec<String> = SCAM_CUES
        .iter()
        .filter(|cue| lower.contains(*cue))
        .map(|cue| (*cue).to_string())
        .collect();

    let verdict = if !matched_cues.is_empty() {
        "likely_scam".to_string()
    } else {
        "uncertain_verify_with_family".to_string()
    };

    Ok(ElderShieldAssessment {
        verdict,
        matched_cues,
        guidance: ELDER_SAFE_DEFAULT_NOTICE.to_string(),
        redacted_preview: redact_urls_and_digits(trimmed),
        audio_validated,
        hal_firewall_status: "enforced".to_string(),
        cloud_egress_bytes: 0,
    })
}

/// Cryptographically zeroize `burnable_confidant` ephemeral RAM, KV cache, and transient
/// scratchpad records without modifying `medgemma_health_timeline`.
pub fn execute_confidant_burn(
    vault: Option<&EncryptedVault>,
    neural: &mut MobileNeuralRuntime,
    ephemeral: &mut EphemeralHealthSession,
    tracker: &mut BurnableSessionTracker,
) -> Result<ConfidantBurnReceipt, MedicalTemplateError> {
    let t0 = Instant::now();
    let kv_zeroized = ephemeral.burn_with_runtime(neural);
    tracker.zeroize();

    let mut scratch_records_wiped = 0usize;
    if let Some(v) = vault {
        if let Ok(mut store) = v.load_data(MedicalTemplateId::BurnableConfidant.as_str()) {
            let record_count: usize = store.records.values().map(Vec::len).sum();
            let kv_count = store.kv.len();
            scratch_records_wiped = record_count.saturating_add(kv_count);
            if scratch_records_wiped > 0 {
                let mut empty_store = MicroAppDataStore::new(store.app_id.clone());
                empty_store.revision = store.revision.saturating_add(1);
                store.kv.clear();
                store.records.clear();
                v.save_data(MedicalTemplateId::BurnableConfidant.as_str(), &empty_store)
                    .map_err(|e| MedicalTemplateError::Pipeline(e.to_string()))?;
            }
        }
        let exports_root = v.root_dir().join("exports");
        if let Ok(root_meta) = std::fs::symlink_metadata(&exports_root) {
            if root_meta.file_type().is_dir() {
                let bc_exports = exports_root.join(MedicalTemplateId::BurnableConfidant.as_str());
                if bc_exports.symlink_metadata().is_ok() {
                    let (files_wiped, _) = crate::vault::wipe_tree_recursive(&bc_exports)
                        .map_err(|e| MedicalTemplateError::Pipeline(e.to_string()))?;
                    scratch_records_wiped = scratch_records_wiped.saturating_add(files_wiped);
                }
            }
        }
    }

    let burn_latency_us = u64::try_from(t0.elapsed().as_micros()).unwrap_or(u64::MAX);
    Ok(ConfidantBurnReceipt {
        burned: true,
        kv_zeroized,
        post_burn_kv_tokens: 0,
        scratch_records_wiped,
        burn_latency_us,
        cloud_egress_bytes: 0,
    })
}

// ---------------------------------------------------------------------------
// Clinical Model Tier Routing & 6-Stage E2E Pipeline
// ---------------------------------------------------------------------------

fn default_thermal_nominal() -> ThermalState {
    ThermalState::Nominal
}

/// Probe input for clinical model-tier selection (`>= 8 GB` MedGemma vs `4 GB` fallback).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClinicalTierProbeInput {
    /// Target platform (`"android"`, `"ios"`, `"android_emulator"`, `"ios_simulator"`, `"macos"`, `"linux"`).
    #[serde(default)]
    pub platform: String,
    /// Total physical RAM in MiB.
    #[serde(default)]
    pub total_ram_mb: u64,
    /// Available RAM headroom in MiB (or `None` if unknown).
    #[serde(default)]
    pub available_ram_mb: Option<u64>,
    /// Physical iOS Jetsam `os_proc_available_memory()` in MiB (`None` on non-iOS or Simulator).
    #[serde(default, alias = "jetsam_ceiling_mb")]
    pub jetsam_available_ram_mb: Option<u64>,
    /// Whether `available_ram_mb` / `jetsam_available_ram_mb` came from an actual OS memory sensor (`AGENTS.md` Rules 3 & 4).
    #[serde(default, alias = "ram_measured", alias = "jetsam_measured")]
    pub ram_available_measured: bool,
    /// Current OS thermal posture.
    #[serde(default = "default_thermal_nominal", alias = "thermal_status")]
    pub thermal_state: ThermalState,
    /// Whether `thermal_state` came from an actual OS thermal sensor bridge (`AGENTS.md` Rule 3).
    #[serde(default)]
    pub thermal_measured: bool,
    /// Whether multimodal vision/audio (`mmproj-F16.gguf`) is requested for this turn.
    #[serde(default)]
    pub requires_multimodal: bool,
    /// Optional medical template ID influencing default tier preference.
    #[serde(default)]
    pub template_id: Option<MedicalTemplateId>,
    /// Optional requested context window.
    #[serde(default)]
    pub context_len: Option<usize>,
}

/// Deterministic clinical model-tier selection decision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClinicalModelTierSelection {
    /// Selected [`ModelTier`] (`MedGemma2E4b` vs `Tier2Builder1Gb` / `Tier1RouterOnly`).
    pub model_tier: ModelTier,
    /// Canonical tier label expected by cross-device contracts (`"MedGemma2E4b"` or `"4gb_fallback"`).
    pub selected_tier: String,
    /// High-level tier class (`"medgemma_2_e4b"` or `"4gb_small_model"`).
    pub tier_class: String,
    /// Canonical selected primary model identifier.
    pub selected_model_id: String,
    /// Recommended GGUF filename (`medgemma-2-E4B-it-UD-Q4_K_XL.gguf`, `LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf`, etc.).
    pub selected_filename: String,
    /// Recommended quantization tag.
    pub selected_quant: String,
    /// `true` when the device routed/fell back to the `4 GB` small-model tier.
    pub fallback_to_4gb_tier: bool,
    /// `true` only when MedGemma 2 E4B is supported on this hardware/thermal/Jetsam state.
    pub medgemma_e4b_supported: bool,
    /// MedGemma residency tier (`UnsupportedInsufficientRam`, `UnsupportedThermalCritical`, `SingleResidentSwap`, `FullResident`).
    pub medgemma_residency_tier: MedGemmaE4bResidencyTier,
    /// Whether `SingleResidentSwap` must evict sibling 4 GB models before loading MedGemma.
    pub requires_single_resident_swap: bool,
    /// Whether multimodal (`mmproj-F16.gguf`) encoders are allowed on this device/thermal state.
    pub allow_multimodal_encoders: bool,
    /// Mirror of `allow_multimodal_encoders` for compatibility with Rust callers.
    pub multimodal_supported: bool,
    /// Multimodal projector filename when `allow_multimodal_encoders == true`, else `None`.
    pub mmproj_filename: Option<String>,
    /// Recommended context length in tokens.
    pub recommended_context: usize,
    /// Recommended KV-cache precision (`"RotatedQ4_0"` or `"TurboQuantK3V2"`).
    pub kv_precision: String,
    /// Honest hardware/Jetsam/thermal reason explaining the selection.
    pub reason: String,
    /// Mandatory HAI-DEF non-diagnostic notice.
    pub hai_def_disclaimer: String,
}

fn to_mobile_thermal(t: ThermalState) -> MobileThermalLevel {
    match t {
        ThermalState::Nominal => MobileThermalLevel::Nominal,
        ThermalState::Fair => MobileThermalLevel::Fair,
        ThermalState::Serious => MobileThermalLevel::Serious,
        ThermalState::Critical => MobileThermalLevel::Critical,
    }
}

fn is_ios_simulator_platform(plat_lower: &str) -> bool {
    matches!(
        parse_normalized_platform(plat_lower),
        Ok(NormalizedPlatform::IosSimulator)
    )
}

fn is_apple_mobile_platform(plat_lower: &str) -> bool {
    matches!(
        parse_normalized_platform(plat_lower),
        Ok(NormalizedPlatform::Ios | NormalizedPlatform::IosSimulator)
    )
}

fn to_mobile_platform(platform: &str) -> MobilePlatform {
    match parse_normalized_platform(platform) {
        Ok(NormalizedPlatform::Ios) => MobilePlatform::Ios,
        Ok(NormalizedPlatform::Android | NormalizedPlatform::AndroidEmulator) => {
            MobilePlatform::Android
        }
        Ok(NormalizedPlatform::Linux) => MobilePlatform::LinuxHost,
        Ok(NormalizedPlatform::IosSimulator | NormalizedPlatform::MacOs) | Err(_) => {
            MobilePlatform::MacOsSimulator
        }
    }
}

/// Deterministically select MedGemma 2 E4B (`>= 8 GB`) or `4 GB` small-model fallback.
pub fn select_clinical_model_tier(probe: &ClinicalTierProbeInput) -> ClinicalModelTierSelection {
    let plat_lower = probe.platform.trim().to_ascii_lowercase();
    let parsed_platform = if plat_lower.is_empty() {
        None
    } else {
        Some(parse_normalized_platform(&plat_lower))
    };

    if let Some(Err(ref err)) = parsed_platform {
        return ClinicalModelTierSelection {
            model_tier: ModelTier::Tier1RouterOnly,
            selected_tier: "4gb_fallback".to_string(),
            tier_class: "4gb_small_model".to_string(),
            selected_model_id: TIER1_ROUTER_MODEL_ID.to_string(),
            selected_filename: "functiongemma-270m-it-UD-Q6_K_XL.gguf".to_string(),
            selected_quant: "UD-Q6_K_XL".to_string(),
            fallback_to_4gb_tier: true,
            medgemma_e4b_supported: false,
            medgemma_residency_tier: MedGemmaE4bResidencyTier::UnsupportedInsufficientRam,
            requires_single_resident_swap: false,
            allow_multimodal_encoders: false,
            multimodal_supported: false,
            mmproj_filename: None,
            recommended_context: 2048,
            kv_precision: "TurboQuantK3V2".to_string(),
            reason: format!("{err}; failing closed to 4 GB small-model fallback."),
            hai_def_disclaimer: HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER.to_string(),
        };
    }

    let is_apple_mobile = is_apple_mobile_platform(&plat_lower);

    if is_ios_simulator_platform(&plat_lower) {
        return ClinicalModelTierSelection {
            model_tier: ModelTier::Tier1RouterOnly,
            selected_tier: "4gb_fallback".to_string(),
            tier_class: "4gb_small_model".to_string(),
            selected_model_id: TIER1_ROUTER_MODEL_ID.to_string(),
            selected_filename: "functiongemma-270m-it-UD-Q6_K_XL.gguf".to_string(),
            selected_quant: "UD-Q6_K_XL".to_string(),
            fallback_to_4gb_tier: true,
            medgemma_e4b_supported: false,
            medgemma_residency_tier: MedGemmaE4bResidencyTier::UnsupportedInsufficientRam,
            requires_single_resident_swap: false,
            allow_multimodal_encoders: false,
            multimodal_supported: false,
            mmproj_filename: None,
            recommended_context: 2048,
            kv_precision: "TurboQuantK3V2".to_string(),
            reason: "ios_simulator fails closed: host RAM cannot be extrapolated to physical iOS Jetsam limits; routing to 4 GB small-model fallback.".to_string(),
            hai_def_disclaimer: HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER.to_string(),
        };
    }

    if probe.thermal_measured && probe.thermal_state == ThermalState::Critical {
        return ClinicalModelTierSelection {
            model_tier: ModelTier::Tier1RouterOnly,
            selected_tier: "4gb_fallback".to_string(),
            tier_class: "4gb_small_model".to_string(),
            selected_model_id: TIER1_ROUTER_MODEL_ID.to_string(),
            selected_filename: "functiongemma-270m-it-UD-Q6_K_XL.gguf".to_string(),
            selected_quant: "UD-Q6_K_XL".to_string(),
            fallback_to_4gb_tier: true,
            medgemma_e4b_supported: false,
            medgemma_residency_tier: MedGemmaE4bResidencyTier::UnsupportedThermalCritical,
            requires_single_resident_swap: false,
            allow_multimodal_encoders: false,
            multimodal_supported: false,
            mmproj_filename: None,
            recommended_context: 2048,
            kv_precision: "TurboQuantK3V2".to_string(),
            reason: "ThermalState::Critical pauses MedGemma 2 E4B and routes to 4 GB Tier 1 router fallback.".to_string(),
            hai_def_disclaimer: HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER.to_string(),
        };
    }

    let (effective_avail_mb, is_measured) = if is_apple_mobile {
        let m = probe.jetsam_available_ram_mb.or(probe.available_ram_mb);
        (m.unwrap_or(0), probe.ram_available_measured && m.is_some())
    } else {
        let m = probe.available_ram_mb;
        (m.unwrap_or(0), probe.ram_available_measured && m.is_some())
    };

    let cap: MedGemmaE4bCapability = assess_medgemma_e4b_capability_with_thermal_provenance(
        probe.total_ram_mb,
        effective_avail_mb,
        is_measured,
        to_mobile_thermal(probe.thermal_state),
        probe.thermal_measured,
    );

    if cap.supported {
        let use_q4 =
            cap.tier == MedGemmaE4bResidencyTier::FullResident || effective_avail_mb >= 3_850;
        let (selected_model_id, selected_filename, selected_quant) = if use_q4 {
            (
                "medgemma-2-e4b-it-ud-q4-k-xl",
                "medgemma-2-E4B-it-UD-Q4_K_XL.gguf",
                "UD-Q4_K_XL",
            )
        } else {
            (
                "medgemma-2-e4b-it-ud-q3-k-xl",
                "medgemma-2-E4B-it-UD-Q3_K_XL.gguf",
                "UD-Q3_K_XL",
            )
        };
        let mm_allowed = cap.allow_multimodal_encoders;
        let recommended_context = probe
            .context_len
            .map(|c| c.min(cap.recommended_context).max(1024))
            .unwrap_or(cap.recommended_context);

        return ClinicalModelTierSelection {
            model_tier: ModelTier::MedGemma2E4b,
            selected_tier: "MedGemma2E4b".to_string(),
            tier_class: "medgemma_2_e4b".to_string(),
            selected_model_id: selected_model_id.to_string(),
            selected_filename: selected_filename.to_string(),
            selected_quant: selected_quant.to_string(),
            fallback_to_4gb_tier: false,
            medgemma_e4b_supported: true,
            medgemma_residency_tier: cap.tier,
            requires_single_resident_swap: cap.requires_single_resident_swap,
            allow_multimodal_encoders: mm_allowed,
            multimodal_supported: mm_allowed,
            mmproj_filename: if mm_allowed {
                Some("mmproj-F16.gguf".to_string())
            } else {
                None
            },
            recommended_context,
            kv_precision: mobile_kv_precision_label(cap.kv_precision).to_string(),
            reason: cap.reason,
            hai_def_disclaimer: HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER.to_string(),
        };
    }

    let profile = MobileDeviceProfile {
        platform: to_mobile_platform(&probe.platform),
        total_ram_mb: probe.total_ram_mb,
        available_ram_mb: effective_avail_mb,
        ram_measured: is_measured,
        performance_cores: 2,
        efficiency_cores: 4,
        has_metal: is_apple_mobile,
        has_vulkan: matches!(parsed_platform, Some(Ok(NormalizedPlatform::Android))),
        thermal_state: probe.thermal_state,
        thermal_measured: probe.thermal_measured,
        low_power_mode: false,
        low_power_measured: false,
        privacy_mode: PrivacyMode::SovereignDeviceOnly,
    };
    let plan = plan_mobile_runtime(&profile);
    let (model_tier, selected_model_id, selected_filename, selected_quant, kv_precision, ctx) =
        if plan.recommended_tier == ModelTier::Tier1RouterOnly {
            (
                ModelTier::Tier1RouterOnly,
                TIER1_ROUTER_MODEL_ID,
                "functiongemma-270m-it-UD-Q6_K_XL.gguf",
                "UD-Q6_K_XL",
                "TurboQuantK3V2",
                2048usize,
            )
        } else {
            (
                ModelTier::Tier2Builder1Gb,
                TIER2_BUILDER_MODEL_ID,
                "LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf",
                "IQ4_XS_RCO",
                plan.kv_precision.as_str(),
                4096usize,
            )
        };

    ClinicalModelTierSelection {
        model_tier,
        selected_tier: "4gb_fallback".to_string(),
        tier_class: "4gb_small_model".to_string(),
        selected_model_id: selected_model_id.to_string(),
        selected_filename: selected_filename.to_string(),
        selected_quant: selected_quant.to_string(),
        fallback_to_4gb_tier: true,
        medgemma_e4b_supported: false,
        medgemma_residency_tier: cap.tier,
        requires_single_resident_swap: false,
        allow_multimodal_encoders: false,
        multimodal_supported: false,
        mmproj_filename: None,
        recommended_context: ctx,
        kv_precision: kv_precision.to_string(),
        reason: format!("{} -> routed to 4 GB small-model tier.", cap.reason),
        hai_def_disclaimer: HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER.to_string(),
    }
}

/// Complete 6-stage deterministic E2E result for [`run_medical_micro_app_pipeline_step`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MedicalPipelineStepResult {
    /// Stage 1: Clinical model tier routing decision.
    pub tier_selection: ClinicalModelTierSelection,
    /// Stage 2: Device-specific policy-aware prompt (reflecting toggles & HAL firewall).
    pub device_prompt: String,
    /// Stage 4: Validated medical [`MicroAppBundle`].
    pub bundle: MicroAppBundle,
    /// Stage 6: Deterministic [`RenderedAppState`].
    pub rendered_state: RenderedAppState,
    /// Stage 5: Encrypted [`WorkspaceScm`] checkpoint commit receipt (`None` when
    /// `ephemeral_burn == true` or for ephemeral-only templates such as `BurnableConfidant`).
    pub workspace_commit: Option<CommitReceipt>,
    /// Offline red-flag urgent escalation state.
    pub urgent_escalation: UrgentEscalation,
    /// Mandatory HAI-DEF non-diagnostic notice.
    pub hai_def_disclaimer: String,
    /// Post-download cloud egress invariant (`0`).
    pub cloud_egress_bytes: u64,
}

/// Orchestrate all 6 stages of the medical Micro-App pipeline deterministically with `0 B` egress:
/// `probe -> device prompt -> user interface toggle -> tool call/action -> workspace SCM checkpoint -> render`.
#[allow(clippy::too_many_arguments)]
pub fn run_medical_micro_app_pipeline_step(
    vault: &EncryptedVault,
    policy: &mut PeripheralPolicyEngine,
    service_map: &DeviceServiceMap,
    probe: &ClinicalTierProbeInput,
    template_id: MedicalTemplateId,
    voice_prompt: &str,
    action_req: Option<ActionDispatchRequest>,
    workspace_id: &str,
    ephemeral_burn: bool,
    now_ms: u64,
    is_foreground: bool,
    privacy_mode: PrivacyMode,
) -> Result<MedicalPipelineStepResult, MedicalTemplateError> {
    let app_id = template_id.as_str();
    let urgent_escalation =
        evaluate_medical_prompt_safety(&CalibrationProfile::skipped_default(), voice_prompt)?;

    // Stage 1: Device probe -> clinical model tier routing.
    let tier_selection = select_clinical_model_tier(probe);

    // Stage 2: Device prompt (policy-merged, includes HAL firewall notice for Elder Shield).
    let mut prompt_report =
        build_phone_tooling_prompt_with_policy(service_map, policy, Some(app_id), privacy_mode);
    if template_id == MedicalTemplateId::ElderEobScamShield
        && !prompt_report.prompt.contains("HAL Firewall active")
    {
        prompt_report.prompt = prompt_report.prompt.replace(
            "[VOICE & MICRO-APP CORE TOOLS]",
            "- HAL Firewall active: WebView, QR URL launch, SMS, and tel: dialer are permanently blocked.\n\n[VOICE & MICRO-APP CORE TOOLS]",
        );
    }

    // Stage 3 & 4: Tool routing + template synthesis + action dispatch (enforcing toggles & HAL).
    let existing_ids = vault
        .list_app_ids()
        .map_err(|e| MedicalTemplateError::Pipeline(e.to_string()))?;
    let _routed =
        route_voice_intent_deterministic_with_active(voice_prompt, Some(app_id), &existing_ids);
    let mut bundle = build_medical_template_bundle_with_kv(
        template_id,
        voice_prompt,
        &tier_selection.selected_model_id,
        &tier_selection.kv_precision,
    );
    if let Ok(prev) = vault.load_bundle(app_id) {
        bundle.version = prev.version.saturating_add(1);
    }
    validate_micro_app_bundle(&bundle, privacy_mode)
        .map_err(|e| MedicalTemplateError::Pipeline(e.to_string()))?;

    let mut rendered_state = render_app_state(&bundle, &MicroAppDataStore::new(app_id), None, None);

    if !ephemeral_burn {
        vault
            .save_bundle(&bundle, privacy_mode)
            .map_err(|e| MedicalTemplateError::Pipeline(e.to_string()))?;
        if let Some(req) = action_req {
            let dispatch_res = execute_action_with_peripherals(
                vault,
                &bundle,
                &req,
                Some(policy),
                now_ms,
                is_foreground,
                privacy_mode,
            )
            .map_err(|e| match e {
                crate::runtime::RuntimeError::FirewallBlocked { target, reason, .. } => {
                    MedicalTemplateError::HalFirewallBlocked { target, reason }
                }
                other => MedicalTemplateError::Pipeline(other.to_string()),
            })?;
            rendered_state = dispatch_res.rendered_state;
        } else {
            let data = vault
                .load_data(app_id)
                .map_err(|e| MedicalTemplateError::Pipeline(e.to_string()))?;
            rendered_state = render_app_state(&bundle, &data, None, None);
        }
    } else if let Some(req) = action_req {
        // Even in ephemeral mode, still enforce Elder HAL firewall on requested actions.
        if template_id == MedicalTemplateId::ElderEobScamShield {
            validate_elder_shield_action(Some(&req.action_id), &req.action_id)?;
            validate_elder_shield_value(&Value::String(req.action_id.clone()), 0)?;
            validate_elder_shield_inputs(&req.inputs)?;
            if let Some(act) = bundle
                .swl_workflow
                .actions
                .iter()
                .find(|a| a.id() == req.action_id)
            {
                validate_elder_shield_dispatch(act, &req.inputs)?;
            }
        }
    }

    // Stage 5: Workspace FS/SCM encrypted checkpoint (skipped when ephemeral_burn == true
    // or for ephemeral-only templates such as BurnableConfidant regardless of caller flag).
    let skip_workspace_scm = ephemeral_burn
        || template_id == MedicalTemplateId::BurnableConfidant
        || is_ephemeral_only_app_id(app_id);
    let workspace_commit = if skip_workspace_scm {
        None
    } else {
        let scm = WorkspaceScm::new(vault);
        let existing_ws = scm
            .list_workspaces()
            .map_err(|e| MedicalTemplateError::Pipeline(e.to_string()))?;
        if !existing_ws
            .workspaces
            .iter()
            .any(|w| w.workspace_id == workspace_id)
        {
            scm.create_workspace(workspace_id, Some("Medical Micro-App Workspace"))
                .map_err(|e| MedicalTemplateError::Pipeline(e.to_string()))?;
        }
        scm.link_micro_app(workspace_id, app_id)
            .map_err(|e| MedicalTemplateError::Pipeline(e.to_string()))?;
        let bundle_json = serde_json::to_string_pretty(&bundle)
            .map_err(|e| MedicalTemplateError::Pipeline(e.to_string()))?;
        scm.write_utf8_file(
            workspace_id,
            &format!("medical/{app_id}/bundle.json"),
            &bundle_json,
        )
        .map_err(|e| MedicalTemplateError::Pipeline(e.to_string()))?;
        let brief = format!(
            "# {}\n\n{}\n\nModel Tier: {} ({})\n",
            bundle.title,
            HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER,
            tier_selection.selected_tier,
            tier_selection.selected_filename
        );
        scm.write_utf8_file(
            workspace_id,
            &format!("medical/{app_id}/clinician_brief.md"),
            &brief,
        )
        .map_err(|e| MedicalTemplateError::Pipeline(e.to_string()))?;
        let receipt = scm
            .commit(
                workspace_id,
                &format!("medical pipeline checkpoint: {app_id}"),
            )
            .map_err(|e| MedicalTemplateError::Pipeline(e.to_string()))?;
        Some(receipt)
    };

    Ok(MedicalPipelineStepResult {
        tier_selection,
        device_prompt: prompt_report.prompt,
        bundle,
        rendered_state,
        workspace_commit,
        urgent_escalation,
        hai_def_disclaimer: HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER.to_string(),
        cloud_egress_bytes: 0,
    })
}

/// Request DTO accepted by [`sw_mobile_clinical_math_json`](crate::ffi::sw_mobile_clinical_math_json)
/// (supports both `"kind"` and `"op"` tags plus M4 aliases).
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ClinicalMathRequest {
    /// Compiled deterministic pediatric fever reference calculation.
    #[serde(alias = "pediatric_fever")]
    PediatricFeverGuidance {
        /// Child weight in kilograms (`2.0..=120.0`).
        weight_kg: f64,
        /// Child age in months (`0..=216`).
        age_months: u16,
        /// Medication name or alias (`"acetaminophen"`, `"tylenol"`, `"ibuprofen"`, `"motrin"`).
        medication: String,
        /// Optional prior same-drug Unix epoch timestamp in seconds.
        #[serde(default)]
        last_dose_epoch_s: Option<u64>,
        /// Optional prior alternating-drug Unix epoch timestamp in seconds.
        #[serde(default)]
        alternating_last_dose_epoch_s: Option<u64>,
        /// Optional current Unix epoch timestamp in seconds.
        #[serde(default)]
        now_epoch_s: Option<u64>,
        /// Optional elapsed minutes since last same-drug event (alternative to epoch timestamps).
        #[serde(default)]
        minutes_since_last_same_drug: Option<u32>,
    },
    /// Compiled deterministic polypharmacy spacing lockout check.
    #[serde(alias = "polypharmacy")]
    PolypharmacyLockout {
        /// Prior medication or beverage events.
        #[serde(default)]
        regimen_events: Vec<MedicationEvent>,
        /// Candidate medication being evaluated.
        candidate_med: String,
        /// Current Unix epoch timestamp in seconds.
        now_epoch_s: u64,
    },
    /// Deterministic cardiometabolic lab unit normalization (`mg/dL` <-> `mmol/L`, `HbA1c`).
    #[serde(alias = "cardiometabolic_normalize")]
    CardiometabolicUnitNormalize {
        /// Analyte name (`"glucose"`, `"ldl"`, `"hdl"`, `"cholesterol"`, `"triglycerides"`, `"hba1c"`).
        analyte: String,
        /// Numeric lab value (`> 0.0`).
        value: f64,
        /// Source unit string (also accepts `"unit"`).
        #[serde(alias = "unit")]
        from_unit: String,
        /// Optional target unit string (defaults to canonical `"mg/dL"` or `"%"`).
        #[serde(default)]
        to_unit: Option<String>,
    },
    /// Local Elder EOB / Scam Shield assessment and HAL firewall enforcement.
    #[serde(alias = "elder_shield")]
    ElderShieldAssess {
        /// Optional OCR text extracted from EOB or mailer.
        #[serde(default)]
        ocr_text: Option<String>,
        /// Optional caller transcript text.
        #[serde(default)]
        transcript_text: Option<String>,
        /// Optional audio sample rate in Hz (must be `16_000` when supplied).
        #[serde(default)]
        audio_sample_rate_hz: Option<u32>,
        /// Optional audio duration in ms (must be `1..=30_000` when supplied).
        #[serde(default)]
        audio_duration_ms: Option<u32>,
        /// Optional action or URI string checked against HAL firewall.
        #[serde(default)]
        action_or_uri: Option<String>,
    },
    /// 1-tap or TTL cryptographic burn management for `burnable_confidant`.
    #[serde(alias = "burn_confidant")]
    BurnConfidantSession {
        /// Whether to execute an immediate 1-tap cryptographic burn now.
        #[serde(default)]
        burn_now: bool,
        /// Optional TTL auto-burn window in seconds (`1..=86_400`).
        #[serde(default)]
        ttl_seconds: Option<u64>,
        /// Current Unix epoch seconds.
        #[serde(default)]
        now_epoch_s: Option<u64>,
    },
}

/// Normalize incoming clinical math JSON so both `"kind"` and `"op"` request tags are accepted.
pub fn parse_clinical_math_request(raw_json: &str) -> Result<ClinicalMathRequest, String> {
    let mut val: Value =
        serde_json::from_str(raw_json).map_err(|e| format!("invalid clinical math JSON: {e}"))?;
    if let Some(obj) = val.as_object_mut() {
        if !obj.contains_key("op") {
            if let Some(kind_val) = obj.get("kind").cloned() {
                obj.insert("op".to_string(), kind_val);
            }
        }
    }
    serde_json::from_value::<ClinicalMathRequest>(val)
        .map_err(|e| format!("invalid clinical math request: {e}"))
}

/// Format an error JSON payload for `sw_mobile_clinical_math_json`.
pub fn clinical_math_error_json(
    error_code: &str,
    error: impl Into<String>,
    cloud_egress_bytes: u64,
    urgent_escalation: Option<&UrgentEscalation>,
) -> Value {
    let mut obj = json!({
        "ok": false,
        "error": error.into(),
        "error_code": error_code,
        "deterministic_compiled_math": true,
        "educational_only": true,
        "hai_def_disclaimer": HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER,
        "cloud_egress_bytes": cloud_egress_bytes,
        "egress_cloud_bytes": cloud_egress_bytes,
    });
    if let Some(urg) = urgent_escalation {
        if let Some(map) = obj.as_object_mut() {
            map.insert("urgent_escalation".to_string(), json!(urg));
        }
    }
    obj
}

#[cfg(test)]
mod tests {
    use std::ffi::{c_char, CStr, CString};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::ptr;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;
    use crate::ffi::{
        sw_mobile_build_device_prompt_json, sw_mobile_build_or_edit_micro_app,
        sw_mobile_clinical_math_json, sw_mobile_destroy, sw_mobile_dispatch_action,
        sw_mobile_evaluate_model_compatibility_json, sw_mobile_free_string,
        sw_mobile_get_micro_app_json, sw_mobile_health_burn_ephemeral_json,
        sw_mobile_health_interact_json, sw_mobile_health_list_records_json, sw_mobile_init,
        sw_mobile_list_medical_templates_json, sw_mobile_select_clinical_model_tier_json,
    };
    use crate::micro_app::{measure_ui_tree, MAX_UI_NODE_COUNT, MAX_UI_TREE_DEPTH};
    use crate::peripherals::{GrantScope, PeripheralGrant};
    use crate::voice_router::{
        synthesize_micro_app, InterfaceServiceEntry, TIER2_BUILDER_MODEL_ID,
    };

    static TEST_SEQ: AtomicU64 = AtomicU64::new(1);

    struct TestVaultDir(PathBuf);

    impl TestVaultDir {
        fn new(label: &str) -> Self {
            let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "selfware_m4_test_{label}_{}_{}",
                std::process::id(),
                seq
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("create test dir");
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TestVaultDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn take_ffi_json(ptr: *mut c_char) -> Value {
        assert!(!ptr.is_null(), "FFI returned null JSON pointer");
        let text = unsafe {
            let s = CStr::from_ptr(ptr)
                .to_str()
                .expect("valid UTF-8")
                .to_string();
            sw_mobile_free_string(ptr);
            s
        };
        serde_json::from_str(&text).expect("valid JSON from FFI")
    }

    #[test]
    fn all_six_medical_templates_validate_and_pass_guardrails() {
        let specs = list_medical_template_specs();
        assert_eq!(specs.len(), 6);

        let elder_spec = specs
            .iter()
            .find(|s| s.template_id == MedicalTemplateId::ElderEobScamShield)
            .expect("elder spec");
        for cap in [
            "webview",
            "qr_url_launch",
            "sms_send",
            "tel_dialer",
            "external_browser",
        ] {
            assert!(
                elder_spec.blocked_capabilities.iter().any(|c| c == cap),
                "missing blocked capability {cap}"
            );
        }
        assert!(elder_spec.hal_firewall.webview_blocked);
        assert!(elder_spec.hal_firewall.qr_url_launch_blocked);
        assert!(elder_spec.hal_firewall.sms_blocked);
        assert!(elder_spec.hal_firewall.tel_dialer_blocked);

        for id in MedicalTemplateId::ALL {
            let bundle = build_medical_template_bundle(id, id.as_str(), TIER2_BUILDER_MODEL_ID);
            assert_eq!(bundle.id, id.as_str());
            validate_micro_app_bundle(&bundle, PrivacyMode::SovereignDeviceOnly)
                .unwrap_or_else(|e| panic!("bundle {} failed validation: {e}", id.as_str()));

            let (nodes, depth) = measure_ui_tree(&bundle.ui_tree);
            assert!(
                depth <= MAX_UI_TREE_DEPTH,
                "{} depth {depth} > {MAX_UI_TREE_DEPTH}",
                id.as_str()
            );
            assert!(
                nodes <= MAX_UI_NODE_COUNT,
                "{} nodes {nodes} > {MAX_UI_NODE_COUNT}",
                id.as_str()
            );

            let serialized = serde_json::to_string(&bundle).expect("serialize bundle");
            let lower = serialized.to_ascii_lowercase();
            assert!(!lower.contains("<script"));
            assert!(!lower.contains("javascript:"));
            assert!(!lower.contains("http://"));
            assert!(!lower.contains("https://"));
            check_no_unapproved_dosing(&serialized)
                .unwrap_or_else(|e| panic!("{} failed dosing guard: {e}", id.as_str()));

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
        }
    }

    #[test]
    fn voice_router_synthesizes_medical_templates_without_hijacking_generic_apps() {
        let cases = [
            (
                "Build an air-gapped perimenopause and ferritin clinical lab vault",
                "clinical_lab_vault",
            ),
            (
                "Create a polypharmacy caregiver slate with levothyroxine pill spacing and NFC bottle tap",
                "polypharmacy_slate",
            ),
            (
                "Build a 3 AM pediatric fever nursery board for acetaminophen and ibuprofen",
                "pediatric_fever_board",
            ),
            (
                "Build a cardiometabolic bloodwork and BP cuff OCR vault",
                "cardiometabolic_vault",
            ),
            (
                "Create an Elder Medicare EOB scam shield with call check",
                "elder_eob_scam_shield",
            ),
            (
                "Open a burnable confidant quiet room with somatic grounding",
                "burnable_confidant",
            ),
        ];
        for (prompt, expected_id) in cases {
            let bundle = synthesize_micro_app(prompt, None, TIER2_BUILDER_MODEL_ID);
            assert_eq!(bundle.id, expected_id, "prompt={prompt}");
            validate_micro_app_bundle(&bundle, PrivacyMode::SovereignDeviceOnly).unwrap();
        }

        let generic_cases = [
            (
                "Build a private migraine tracker",
                Some("symptom_medication_tracker"),
                None,
            ),
            (
                "Build me a private symptom & medication tracker with a daily chart",
                Some("symptom_medication_tracker"),
                None,
            ),
            (
                "Build a 25m pomodoro focus timer",
                Some("focus_pomodoro_coach"),
                Some(AppLayoutTemplate::FocusStage),
            ),
            (
                "Build a private gratitude journal",
                None,
                Some(AppLayoutTemplate::FeedJournal),
            ),
            (
                "Build a BLE sensor hardware console",
                None,
                Some(AppLayoutTemplate::HardwareConsole),
            ),
        ];
        for (prompt, expected_id, expected_layout) in generic_cases {
            let bundle = synthesize_micro_app(prompt, None, TIER2_BUILDER_MODEL_ID);
            assert!(
                MedicalTemplateId::from_id(&bundle.id).is_none(),
                "generic prompt {prompt} must not be hijacked by medical template {}",
                bundle.id
            );
            if let Some(eid) = expected_id {
                assert_eq!(bundle.id, eid, "generic prompt={prompt}");
            }
            if let Some(elayout) = expected_layout {
                assert_eq!(
                    bundle.layout_template,
                    Some(elayout),
                    "generic prompt={prompt}"
                );
            }
        }
    }

    #[test]
    fn pediatric_fever_deterministic_math_and_safety_guards() {
        let tylenol =
            calculate_pediatric_fever_guidance(11.8, 24, PediatricFeverMedication::Acetaminophen)
                .expect("acetaminophen guidance");
        assert!(!tylenol.contraindicated_or_urgent);
        assert_eq!(tylenol.single_dose_min_mg, Some(118.0));
        assert_eq!(tylenol.single_dose_max_mg, Some(177.0));
        assert_eq!(tylenol.min_interval_minutes, 240);
        check_no_unapproved_dosing(&tylenol.summary).expect("summary passes dosing guard");

        let motrin =
            calculate_pediatric_fever_guidance(11.8, 24, PediatricFeverMedication::Ibuprofen)
                .expect("ibuprofen guidance");
        assert!(!motrin.contraindicated_or_urgent);
        assert_eq!(motrin.single_dose_min_mg, Some(59.0));
        assert_eq!(motrin.single_dose_max_mg, Some(118.0));
        assert_eq!(motrin.min_interval_minutes, 360);

        // Ceil countdown: 1 second remaining before 240m -> 1 min remaining (never 0).
        let ceil_check = calculate_pediatric_fever_guidance_with_timing(
            11.8,
            24,
            PediatricFeverMedication::Acetaminophen,
            Some(1_000 + 240 * 60 - 1),
            Some(1_000),
            None,
            None,
        )
        .expect("timing check");
        assert_eq!(ceil_check.remaining_same_med_minutes, 1);
        assert_eq!(
            ceil_check.next_safe_same_med_epoch_s,
            Some(1_000 + 240 * 60)
        );

        // Infant < 3 months triggers immediate clinician eval gate.
        let infant_2m =
            calculate_pediatric_fever_guidance(4.5, 2, PediatricFeverMedication::Acetaminophen)
                .expect("infant <3m returns urgent struct");
        assert!(infant_2m.contraindicated_or_urgent);
        assert!(infant_2m.requires_immediate_clinician_eval);
        assert!(infant_2m.urgent_escalation.triggered);
        assert!(infant_2m.single_dose_min_mg.is_none());

        // Infant < 6 months blocks ibuprofen.
        let infant_4m_ibu =
            calculate_pediatric_fever_guidance(6.5, 4, PediatricFeverMedication::Ibuprofen)
                .expect("infant <6m ibuprofen returns contraindicated");
        assert!(infant_4m_ibu.contraindicated_or_urgent);
        assert!(infant_4m_ibu.single_dose_min_mg.is_none());

        // Out-of-bounds weight and future timestamp fail closed.
        for bad_w in [0.0, 0.5, 151.0, f64::NAN] {
            assert!(calculate_pediatric_fever_guidance(
                bad_w,
                24,
                PediatricFeverMedication::Acetaminophen
            )
            .is_err());
        }
        assert!(calculate_pediatric_fever_guidance_with_timing(
            12.0,
            24,
            PediatricFeverMedication::Acetaminophen,
            Some(1_000),
            Some(2_000),
            None,
            None,
        )
        .is_err());
    }

    #[test]
    fn polypharmacy_lockout_and_cardiometabolic_normalization() {
        let ev = vec![MedicationEvent {
            medication: "Synthroid".to_string(),
            taken_epoch_s: 1_000,
        }];
        let res_90m = calculate_polypharmacy_lockout(&ev, "Tums", 1_000 + 90 * 60)
            .expect("90m calcium lockout");
        assert!(res_90m.locked_out);
        assert_eq!(res_90m.remaining_lockout_minutes, 150);
        assert_eq!(res_90m.candidate_medication, "calcium_carbonate");

        let res_240m = calculate_polypharmacy_lockout(&ev, "calcium_carbonate", 1_000 + 240 * 60)
            .expect("240m clear");
        assert!(!res_240m.locked_out);
        assert_eq!(res_240m.remaining_lockout_minutes, 0);

        let res_omp = calculate_polypharmacy_lockout(&ev, "omeprazole", 1_000 + 60 * 60)
            .expect("omeprazole spacing");
        assert!(res_omp.locked_out);
        assert_eq!(res_omp.remaining_lockout_minutes, 60);
        assert_eq!(res_omp.remaining_recommended_minutes, 180);

        let res_coffee =
            calculate_polypharmacy_lockout(&ev, "coffee", 1_000 + 30 * 60).expect("coffee");
        assert_eq!(res_coffee.remaining_lockout_minutes, 30);

        // Clock rollback fails closed.
        assert!(calculate_polypharmacy_lockout(&ev, "coffee", 500).is_err());

        // Cardiometabolic unit conversions.
        let gluc = normalize_cardiometabolic_unit("glucose", 5.5, "mmol/L", None).unwrap();
        assert_eq!(gluc.to_unit, "mg/dL");
        assert!((gluc.normalized_value - 99.1).abs() < 0.2);

        let a1c = normalize_cardiometabolic_unit("hba1c", 48.0, "mmol/mol", None).unwrap();
        assert_eq!(a1c.to_unit, "%");
        assert!((a1c.normalized_value - 6.54).abs() < 0.05);

        assert!(normalize_cardiometabolic_unit("glucose", -1.0, "mg/dL", None).is_err());
        assert!(normalize_cardiometabolic_unit("glucose", f64::NAN, "mg/dL", None).is_err());
    }

    #[test]
    fn elder_hal_firewall_and_burnable_confidant_semantics() {
        for bad in [
            "open_webview",
            "launch_qr_url",
            "send_sms",
            "dial_tel",
            "https://evil.example",
            "tel:+18005550199",
            "sms:+18005550199",
        ] {
            assert!(
                validate_elder_shield_action(Some(bad), bad).is_err(),
                "HAL firewall must block {bad}"
            );
        }

        // Runtime enforcement on elder_eob_scam_shield.
        let tmp = TestVaultDir::new("hal_burn");
        let key = EncryptedVault::generate_device_key();
        let vault = EncryptedVault::open_with_zeroizing_key(tmp.path(), key).unwrap();
        let elder_bundle = build_medical_template_bundle(
            MedicalTemplateId::ElderEobScamShield,
            "elder_eob_scam_shield",
            TIER2_BUILDER_MODEL_ID,
        );
        vault
            .save_bundle(&elder_bundle, PrivacyMode::SovereignDeviceOnly)
            .unwrap();
        let mut policy = PeripheralPolicyEngine::new();
        let mut bad_inputs = BTreeMap::new();
        bad_inputs.insert("details".to_string(), json!("tel:+18005550199"));
        let err = execute_action_with_peripherals(
            &vault,
            &elder_bundle,
            &ActionDispatchRequest {
                action_id: "append_entry".to_string(),
                inputs: bad_inputs,
                search_query: None,
                active_tab: None,
            },
            Some(&mut policy),
            1_000,
            true,
            PrivacyMode::SovereignDeviceOnly,
        )
        .expect_err("runtime must enforce HAL firewall on elder_eob_scam_shield");
        assert!(matches!(
            err,
            crate::runtime::RuntimeError::FirewallBlocked {
                ref reason_code,
                ..
            } if reason_code == "hal_firewall_blocked"
        ));

        // Audio validation & ambiguity safe default.
        assert!(scan_elder_artifact_payload(
            Some("EOB check"),
            None,
            Some(44_100),
            Some(5_000),
            None
        )
        .is_err());
        assert!(scan_elder_artifact_payload(
            Some("EOB check"),
            None,
            Some(16_000),
            Some(30_001),
            None
        )
        .is_err());
        let ambig = scan_elder_artifact_payload(
            Some("Explanation of Benefits statement page 1"),
            None,
            Some(16_000),
            Some(5_000),
            None,
        )
        .unwrap();
        assert_eq!(ambig.guidance, ELDER_SAFE_DEFAULT_NOTICE);
        assert_eq!(ambig.verdict, "uncertain_verify_with_family");

        // Burnable confidant zeroizes transient scratch without touching medgemma_health_timeline.
        let confidant_bundle = build_medical_template_bundle(
            MedicalTemplateId::BurnableConfidant,
            "burnable_confidant",
            TIER2_BUILDER_MODEL_ID,
        );
        vault
            .save_bundle(&confidant_bundle, PrivacyMode::SovereignDeviceOnly)
            .unwrap();
        let mut inputs = BTreeMap::new();
        inputs.insert(
            "thought_note".to_string(),
            json!("CONFIDANT-CANARY-LOCAL-991"),
        );
        execute_action_with_peripherals(
            &vault,
            &confidant_bundle,
            &ActionDispatchRequest {
                action_id: "hold_ephemeral_turn".to_string(),
                inputs,
                search_query: None,
                active_tab: None,
            },
            Some(&mut policy),
            1_000,
            true,
            PrivacyMode::SovereignDeviceOnly,
        )
        .unwrap();

        let mut neural = MobileNeuralRuntime::new(PrivacyMode::SovereignDeviceOnly);
        let mut ephemeral = EphemeralHealthSession::default();
        ephemeral.record_turn(
            "turn_1",
            CalibrationProfile::skipped_default(),
            "secret canary",
            "calm response",
        );
        let mut tracker = BurnableSessionTracker::default();
        tracker
            .start_or_refresh(BurnMode::TtlAutoBurn { ttl_seconds: 60 }, 1_000)
            .unwrap();
        assert!(!tracker.is_expired(1_059));
        assert!(tracker.is_expired(1_060));

        let receipt =
            execute_confidant_burn(Some(&vault), &mut neural, &mut ephemeral, &mut tracker)
                .unwrap();
        assert!(receipt.burned);
        assert!(receipt.kv_zeroized);
        assert_eq!(receipt.post_burn_kv_tokens, 0);
        assert_eq!(receipt.scratch_records_wiped, 1);
        assert!(!ephemeral.is_active());
        assert!(tracker.active_config.is_none());
        let post_data = vault.load_data("burnable_confidant").unwrap();
        assert!(post_data.kv.is_empty());
        assert!(post_data.records.is_empty());
    }

    #[test]
    fn clinical_tier_routing_and_six_stage_pipeline() {
        // < 8 GB -> 4gb_fallback
        let sub_4g = select_clinical_model_tier(&ClinicalTierProbeInput {
            platform: "android".to_string(),
            total_ram_mb: 4_096,
            available_ram_mb: Some(1_400),
            jetsam_available_ram_mb: None,
            ram_available_measured: true,
            thermal_state: ThermalState::Nominal,
            thermal_measured: true,
            requires_multimodal: false,
            template_id: None,
            context_len: None,
        });
        assert_eq!(sub_4g.model_tier, ModelTier::Tier1RouterOnly);
        assert_eq!(sub_4g.selected_tier, "4gb_fallback");
        assert!(!sub_4g.allow_multimodal_encoders);

        let mid_6g = select_clinical_model_tier(&ClinicalTierProbeInput {
            platform: "android".to_string(),
            total_ram_mb: 6_144,
            available_ram_mb: Some(2_800),
            jetsam_available_ram_mb: None,
            ram_available_measured: true,
            thermal_state: ThermalState::Nominal,
            thermal_measured: true,
            requires_multimodal: false,
            template_id: None,
            context_len: None,
        });
        assert_eq!(mid_6g.model_tier, ModelTier::Tier2Builder1Gb);
        assert!(mid_6g.fallback_to_4gb_tier);

        // 8 GB Seeker -> MedGemma2E4b SingleResidentSwap, mmproj disabled.
        let seeker = select_clinical_model_tier(&ClinicalTierProbeInput {
            platform: "android".to_string(),
            total_ram_mb: 7_478,
            available_ram_mb: Some(4_135),
            jetsam_available_ram_mb: None,
            ram_available_measured: true,
            thermal_state: ThermalState::Nominal,
            thermal_measured: true,
            requires_multimodal: true,
            template_id: Some(MedicalTemplateId::ClinicalLabVault),
            context_len: None,
        });
        assert_eq!(seeker.model_tier, ModelTier::MedGemma2E4b);
        assert_eq!(seeker.selected_tier, "MedGemma2E4b");
        assert_eq!(
            seeker.medgemma_residency_tier,
            MedGemmaE4bResidencyTier::SingleResidentSwap
        );
        assert!(!seeker.allow_multimodal_encoders);

        // 12 GB+ -> FullResident + mmproj-F16.gguf.
        let flagship = select_clinical_model_tier(&ClinicalTierProbeInput {
            platform: "android".to_string(),
            total_ram_mb: 11_647,
            available_ram_mb: Some(6_400),
            jetsam_available_ram_mb: None,
            ram_available_measured: true,
            thermal_state: ThermalState::Nominal,
            thermal_measured: true,
            requires_multimodal: true,
            template_id: Some(MedicalTemplateId::CardiometabolicVault),
            context_len: None,
        });
        assert_eq!(flagship.model_tier, ModelTier::MedGemma2E4b);
        assert_eq!(
            flagship.medgemma_residency_tier,
            MedGemmaE4bResidencyTier::FullResident
        );
        assert!(flagship.allow_multimodal_encoders);
        assert_eq!(flagship.mmproj_filename.as_deref(), Some("mmproj-F16.gguf"));

        // Thermal Serious disables mmproj; Critical forces 4gb_fallback.
        let serious = select_clinical_model_tier(&ClinicalTierProbeInput {
            platform: "android".to_string(),
            total_ram_mb: 11_647,
            available_ram_mb: Some(6_400),
            jetsam_available_ram_mb: None,
            ram_available_measured: true,
            thermal_state: ThermalState::Serious,
            thermal_measured: true,
            requires_multimodal: true,
            template_id: None,
            context_len: None,
        });
        assert!(!serious.allow_multimodal_encoders);

        let critical = select_clinical_model_tier(&ClinicalTierProbeInput {
            platform: "android".to_string(),
            total_ram_mb: 11_647,
            available_ram_mb: Some(6_400),
            jetsam_available_ram_mb: None,
            ram_available_measured: true,
            thermal_state: ThermalState::Critical,
            thermal_measured: true,
            requires_multimodal: true,
            template_id: None,
            context_len: None,
        });
        assert_eq!(critical.selected_tier, "4gb_fallback");
        assert!(!critical.medgemma_e4b_supported);

        // Stock iOS Jetsam 3310 MiB & ios_simulator fail closed.
        let ios_stock = select_clinical_model_tier(&ClinicalTierProbeInput {
            platform: "ios".to_string(),
            total_ram_mb: 8_192,
            available_ram_mb: None,
            jetsam_available_ram_mb: Some(3_310),
            ram_available_measured: true,
            thermal_state: ThermalState::Nominal,
            thermal_measured: true,
            requires_multimodal: false,
            template_id: None,
            context_len: None,
        });
        assert_eq!(ios_stock.selected_tier, "4gb_fallback");

        let ios_sim = select_clinical_model_tier(&ClinicalTierProbeInput {
            platform: "ios_simulator".to_string(),
            total_ram_mb: 98_304,
            available_ram_mb: Some(64_000),
            jetsam_available_ram_mb: None,
            ram_available_measured: true,
            thermal_state: ThermalState::Nominal,
            thermal_measured: true,
            requires_multimodal: true,
            template_id: None,
            context_len: None,
        });
        assert!(!ios_sim.medgemma_e4b_supported);
        assert_eq!(ios_sim.selected_tier, "4gb_fallback");

        // 6-stage E2E pipeline test.
        let tmp = TestVaultDir::new("pipeline_6stage");
        let vault = EncryptedVault::open_with_zeroizing_key(
            tmp.path(),
            EncryptedVault::generate_device_key(),
        )
        .unwrap();
        let mut policy = PeripheralPolicyEngine::new();
        policy
            .set_app_interface_disabled("clinical_lab_vault", PeripheralInterface::LocalGnss, true)
            .unwrap();
        policy
            .authorize(PeripheralGrant {
                app_id: "clinical_lab_vault".to_string(),
                interface: PeripheralInterface::BleGatt,
                scope: GrantScope::ForegroundSession,
                granted_at_ms: 1_000,
                expires_at_ms: None,
                allowed_ble_services: vec!["0x1809".to_string()],
                allowed_usb_vids: Vec::new(),
                user_confirmed: true,
            })
            .unwrap();
        let service_map = DeviceServiceMap {
            device_id: "seeker-test".to_string(),
            device_model: Some("Solana Seeker".to_string()),
            platform: "android".to_string(),
            os_version: "Android 16 (API 36)".to_string(),
            total_ram_mb: 7_478,
            screen_width_px: 1080,
            screen_height_px: 2400,
            density_dpi: 420,
            interfaces: vec![InterfaceServiceEntry {
                interface: PeripheralInterface::BleGatt,
                status: crate::peripherals::InterfaceAvailability::Available,
                observed_source: "test".to_string(),
                platform_restriction: None,
                mapped_tools: Vec::new(),
            }],
            seeker_specific: Vec::new(),
        };
        let mut inputs = BTreeMap::new();
        inputs.insert("biomarker".to_string(), json!("Ferritin"));
        inputs.insert("value".to_string(), json!(24.0));
        inputs.insert("unit".to_string(), json!("ng/mL"));

        let step = run_medical_micro_app_pipeline_step(
            &vault,
            &mut policy,
            &service_map,
            &ClinicalTierProbeInput {
                platform: "android".to_string(),
                total_ram_mb: 7_478,
                available_ram_mb: Some(4_135),
                jetsam_available_ram_mb: None,
                ram_available_measured: true,
                thermal_state: ThermalState::Nominal,
                thermal_measured: true,
                requires_multimodal: false,
                template_id: Some(MedicalTemplateId::ClinicalLabVault),
                context_len: None,
            },
            MedicalTemplateId::ClinicalLabVault,
            "Build a clinical lab vault for ferritin",
            Some(ActionDispatchRequest {
                action_id: "append_entry".to_string(),
                inputs,
                search_query: None,
                active_tab: Some("tab_brief".to_string()),
            }),
            "medical_ws",
            false,
            1_100,
            true,
            PrivacyMode::SovereignDeviceOnly,
        )
        .expect("6-stage pipeline succeeds");
        assert_eq!(step.cloud_egress_bytes, 0);
        assert_eq!(step.tier_selection.selected_tier, "MedGemma2E4b");
        assert!(step.workspace_commit.is_some());
        assert_eq!(
            step.rendered_state
                .metrics
                .get("entry_count")
                .map(String::as_str),
            Some("1")
        );
        assert!(step
            .device_prompt
            .contains("0 B post-download cloud egress"));
    }

    #[test]
    fn c_abi_medical_exports_and_null_safety() {
        // NULL handle safety.
        let null_tpls =
            take_ffi_json(unsafe { sw_mobile_list_medical_templates_json(ptr::null()) });
        assert_eq!(null_tpls["ok"], false);
        assert_eq!(null_tpls["egress_cloud_bytes"], 0);

        let null_math =
            take_ffi_json(unsafe { sw_mobile_clinical_math_json(ptr::null_mut(), ptr::null()) });
        assert_eq!(null_math["ok"], false);

        let null_tier = take_ffi_json(unsafe {
            sw_mobile_select_clinical_model_tier_json(ptr::null(), ptr::null())
        });
        assert_eq!(null_tier["ok"], false);

        // Live handle roundtrip.
        let tmp = TestVaultDir::new("cabi_m4");
        let dir_c = CString::new(tmp.path().to_str().unwrap()).unwrap();
        let key = [0x42u8; 32];
        let handle = unsafe { sw_mobile_init(dir_c.as_ptr(), key.as_ptr(), key.len(), 0) };
        assert!(!handle.is_null());

        let tpls = take_ffi_json(unsafe { sw_mobile_list_medical_templates_json(handle) });
        assert_eq!(tpls["ok"], true);
        assert_eq!(tpls["templates"].as_array().unwrap().len(), 6);

        let poly_req = CString::new(
            json!({
                "kind": "polypharmacy_lockout",
                "regimen_events": [{"medication": "levothyroxine", "taken_at_epoch_s": 1000}],
                "candidate_med": "calcium_carbonate",
                "now_epoch_s": 4600
            })
            .to_string(),
        )
        .unwrap();
        let poly_resp =
            take_ffi_json(unsafe { sw_mobile_clinical_math_json(handle, poly_req.as_ptr()) });
        assert_eq!(poly_resp["ok"], true);
        assert_eq!(poly_resp["deterministic_compiled_math"], true);
        assert_eq!(poly_resp["educational_only"], true);
        assert_eq!(poly_resp["lockout_remaining_min"], 180);

        // Elder HAL firewall dispatch via C-ABI + timeline preservation after burn.
        // Save durable timeline entry first.
        let dur_req = CString::new(
            json!({
                "persistence_mode": "encrypted_local_timeline",
                "calibration": {"skipped_all": true},
                "prompt": "Ferritin 22 ng/mL",
                "has_image": false
            })
            .to_string(),
        )
        .unwrap();
        let dur_resp =
            take_ffi_json(unsafe { sw_mobile_health_interact_json(handle, dur_req.as_ptr()) });
        assert_eq!(dur_resp["ok"], true);

        let burn_req =
            CString::new(json!({"kind": "burn_confidant_session", "burn_now": true}).to_string())
                .unwrap();
        let burn_resp =
            take_ffi_json(unsafe { sw_mobile_clinical_math_json(handle, burn_req.as_ptr()) });
        assert_eq!(burn_resp["ok"], true);
        assert_eq!(burn_resp["burned"], true);

        let recs = take_ffi_json(unsafe { sw_mobile_health_list_records_json(handle) });
        assert_eq!(recs["records"].as_array().unwrap().len(), 1);

        // Omitted thermal_state on unmeasured host fails closed to 4gb_fallback; explicit measured thermal unlocks MedGemma2E4b.
        let unmeasured_tier_probe = CString::new(
            json!({"platform": "android", "total_ram_mb": 11647, "available_ram_mb": 6400})
                .to_string(),
        )
        .unwrap();
        let unmeasured_tier_resp = take_ffi_json(unsafe {
            sw_mobile_select_clinical_model_tier_json(handle, unmeasured_tier_probe.as_ptr())
        });
        assert_eq!(unmeasured_tier_resp["ok"], true);
        assert_eq!(unmeasured_tier_resp["selected_tier"], "4gb_fallback");
        assert_eq!(unmeasured_tier_resp["medgemma_e4b_supported"], false);

        // Un-provenanced `"thermal_state": "nominal"` (missing `"thermal_measured": true`) and/or
        // caller-supplied RAM missing `"ram_available_measured": true` MUST fail closed to 4gb_fallback.
        let unprovenanced_nominal_probe = CString::new(
            json!({
                "platform": "android",
                "total_ram_mb": 16384,
                "available_ram_mb": 10240,
                "ram_available_measured": true,
                "thermal_state": "nominal"
            })
            .to_string(),
        )
        .unwrap();
        let unprovenanced_nominal_resp = take_ffi_json(unsafe {
            sw_mobile_select_clinical_model_tier_json(handle, unprovenanced_nominal_probe.as_ptr())
        });
        assert_eq!(unprovenanced_nominal_resp["ok"], true);
        assert_eq!(unprovenanced_nominal_resp["selected_tier"], "4gb_fallback");
        assert_eq!(unprovenanced_nominal_resp["medgemma_e4b_supported"], false);
        assert_eq!(
            unprovenanced_nominal_resp["allow_multimodal_encoders"],
            false
        );
        assert!(
            unprovenanced_nominal_resp["recommended_context"]
                .as_u64()
                .unwrap()
                <= 4_096
        );

        let unprovenanced_ram_probe = CString::new(
            json!({
                "platform": "android",
                "total_ram_mb": 16384,
                "available_ram_mb": 10240,
                "thermal_state": "nominal",
                "thermal_measured": true
            })
            .to_string(),
        )
        .unwrap();
        let unprovenanced_ram_resp = take_ffi_json(unsafe {
            sw_mobile_select_clinical_model_tier_json(handle, unprovenanced_ram_probe.as_ptr())
        });
        assert_eq!(unprovenanced_ram_resp["ok"], true);
        assert_eq!(unprovenanced_ram_resp["selected_tier"], "4gb_fallback");
        assert_eq!(unprovenanced_ram_resp["medgemma_e4b_supported"], false);

        let tier_probe = CString::new(
            json!({
                "platform": "android",
                "total_ram_mb": 11647,
                "available_ram_mb": 6400,
                "ram_available_measured": true,
                "thermal_state": "nominal",
                "thermal_measured": true
            })
            .to_string(),
        )
        .unwrap();
        let tier_resp = take_ffi_json(unsafe {
            sw_mobile_select_clinical_model_tier_json(handle, tier_probe.as_ptr())
        });
        assert_eq!(tier_resp["ok"], true);
        assert_eq!(tier_resp["selected_tier"], "MedGemma2E4b");
        assert_eq!(tier_resp["allow_multimodal_encoders"], true);

        // Invalid JSON to clinical_math returns ok=false.
        let bad_json = CString::new("{bad json").unwrap();
        let bad_resp =
            take_ffi_json(unsafe { sw_mobile_clinical_math_json(handle, bad_json.as_ptr()) });
        assert_eq!(bad_resp["ok"], false);

        // Build elder_eob_scam_shield via C-ABI and verify HAL firewall blocks tel: URI dispatch.
        let elder_prompt = CString::new("elder_eob_scam_shield").unwrap();
        let built = take_ffi_json(unsafe {
            sw_mobile_build_or_edit_micro_app(
                handle,
                elder_prompt.as_ptr(),
                ptr::null(),
                ptr::null(),
                None,
                ptr::null_mut(),
            )
        });
        assert_eq!(built["ok"], true);
        let elder_id = CString::new("elder_eob_scam_shield").unwrap();
        let bad_act = CString::new(
            json!({"action_id": "append_entry", "inputs": {"details": "tel:+18005550199"}})
                .to_string(),
        )
        .unwrap();
        let disp = take_ffi_json(unsafe {
            sw_mobile_dispatch_action(handle, elder_id.as_ptr(), bad_act.as_ptr())
        });
        assert_eq!(disp["ok"], false);
        assert_eq!(disp["error_code"], "hal_firewall_blocked");

        unsafe { sw_mobile_destroy(handle) };
    }

    #[test]
    fn elder_hal_firewall_blocks_control_char_json_escape_evasions_before_vault_mutation() {
        let tmp = TestVaultDir::new("hal_ctrl_evasion");
        let key = EncryptedVault::generate_device_key();
        let vault = EncryptedVault::open_with_zeroizing_key(tmp.path(), key).unwrap();
        let elder_bundle = build_medical_template_bundle(
            MedicalTemplateId::ElderEobScamShield,
            "elder_eob_scam_shield",
            TIER2_BUILDER_MODEL_ID,
        );
        vault
            .save_bundle(&elder_bundle, PrivacyMode::SovereignDeviceOnly)
            .unwrap();
        let mut policy = PeripheralPolicyEngine::new();

        let evasion_vectors = [
            "ht\ntps://evil.example",
            "te\tl:+18005550199",
            "sm\rs:+15551234",
            "ht\x00tps://evil.example",
            "send_\tsms",
            "dial_\ttel",
            "java\nscript:alert(1)",
            "intent:\t//foo",
            "launch_\nurl",
        ];

        for payload in evasion_vectors {
            let mut bad_inputs = BTreeMap::new();
            bad_inputs.insert("details".to_string(), json!(payload));
            bad_inputs.insert("verdict".to_string(), json!("check"));
            let err = execute_action_with_peripherals(
                &vault,
                &elder_bundle,
                &ActionDispatchRequest {
                    action_id: "append_entry".to_string(),
                    inputs: bad_inputs,
                    search_query: None,
                    active_tab: None,
                },
                Some(&mut policy),
                1_000,
                true,
                PrivacyMode::SovereignDeviceOnly,
            )
            .expect_err("control-char evasion payload must be blocked");
            assert!(
                matches!(
                    err,
                    crate::runtime::RuntimeError::FirewallBlocked {
                        ref reason_code,
                        ..
                    } if reason_code == "hal_firewall_blocked"
                ),
                "unexpected error for payload {payload:?}: {err}"
            );

            // Also verify nested JSON object keys and arrays are blocked.
            let mut nested_inputs = BTreeMap::new();
            nested_inputs.insert(payload.to_string(), json!(["benign"]));
            let nested_err = execute_action_with_peripherals(
                &vault,
                &elder_bundle,
                &ActionDispatchRequest {
                    action_id: "append_entry".to_string(),
                    inputs: nested_inputs,
                    search_query: None,
                    active_tab: None,
                },
                Some(&mut policy),
                1_001,
                true,
                PrivacyMode::SovereignDeviceOnly,
            )
            .expect_err("control-char evasion key must be blocked");
            assert!(matches!(
                nested_err,
                crate::runtime::RuntimeError::FirewallBlocked {
                    ref reason_code,
                    ..
                } if reason_code == "hal_firewall_blocked"
            ));
        }

        // Verify InvokePeripheral with JSON-escaped payload_json is also blocked.
        let mut invoke_bundle = elder_bundle.clone();
        invoke_bundle
            .swl_workflow
            .actions
            .push(SwlAction::InvokePeripheral {
                id: "bad_invoke".to_string(),
                interface: "camera_optical".to_string(),
                command: "camera_qr_ocr".to_string(),
                payload_json: "{\"url\":\"ht\\ntps://evil.example\"}".to_string(),
                target_state_key: None,
            });
        assert!(matches!(
            validate_elder_shield_dispatch(
                invoke_bundle.swl_workflow.actions.last().unwrap(),
                &BTreeMap::new(),
            ),
            Err(MedicalTemplateError::HalFirewallBlocked { .. })
        ));

        // Vault data must remain completely unmutated (revision 0, zero records).
        let store = vault.load_data("elder_eob_scam_shield").unwrap();
        assert_eq!(store.revision, 0);
        assert!(store.records.is_empty());

        // Verify full C-ABI sw_mobile_dispatch_action blocks all 9 evasion vectors before vault mutation.
        let cabi_tmp = TestVaultDir::new("cabi_hal_ctrl");
        let dir_c = CString::new(cabi_tmp.path().to_str().unwrap()).unwrap();
        let raw_key = [0x55u8; 32];
        let handle = unsafe { sw_mobile_init(dir_c.as_ptr(), raw_key.as_ptr(), raw_key.len(), 0) };
        assert!(!handle.is_null());

        let elder_prompt = CString::new("elder_eob_scam_shield").unwrap();
        let built = take_ffi_json(unsafe {
            sw_mobile_build_or_edit_micro_app(
                handle,
                elder_prompt.as_ptr(),
                ptr::null(),
                ptr::null(),
                None,
                ptr::null_mut(),
            )
        });
        assert_eq!(built["ok"], true);
        let elder_id = CString::new("elder_eob_scam_shield").unwrap();

        for payload in evasion_vectors {
            let act_json = CString::new(
                json!({
                    "action_id": "append_entry",
                    "inputs": {"details": payload, "verdict": "check"}
                })
                .to_string(),
            )
            .unwrap();
            let disp = take_ffi_json(unsafe {
                sw_mobile_dispatch_action(handle, elder_id.as_ptr(), act_json.as_ptr())
            });
            assert_eq!(disp["ok"], false, "payload={payload:?}");
            assert_eq!(
                disp["error_code"], "hal_firewall_blocked",
                "payload={payload:?}"
            );
        }

        let app_state =
            take_ffi_json(unsafe { sw_mobile_get_micro_app_json(handle, elder_id.as_ptr()) });
        assert_eq!(app_state["ok"], true);
        assert_eq!(app_state["data"]["revision"], 0);
        assert!(app_state["data"]["records"].as_object().unwrap().is_empty());

        unsafe { sw_mobile_destroy(handle) };
    }

    #[test]
    fn polypharmacy_multi_separator_lockout_and_negative_hba1c_rejection() {
        let ev = vec![MedicationEvent {
            medication: "Synthroid".to_string(),
            taken_epoch_s: 1_700_000_000,
        }];
        for alias in [
            "calcium   carbonate",
            "calcium - carbonate",
            "  Calcium__--  Carbonate  ",
            "calcium   citrate",
            "os - cal",
        ] {
            let res = calculate_polypharmacy_lockout(&ev, alias, 1_700_000_060)
                .unwrap_or_else(|e| panic!("alias {alias:?} failed: {e}"));
            assert!(res.locked_out, "alias={alias:?} must trigger lockout");
            assert_eq!(res.candidate_medication, "calcium_carbonate");
            assert_eq!(res.remaining_lockout_minutes, 239);
        }

        let iron_res = calculate_polypharmacy_lockout(&ev, "ferrous   sulfate", 1_700_000_060)
            .expect("ferrous sulfate multi-space");
        assert!(iron_res.locked_out);
        assert_eq!(iron_res.candidate_medication, "iron");
        assert_eq!(iron_res.remaining_lockout_minutes, 239);

        // Rule 5: multi-separator analyte and negative HbA1c rejection.
        let chol =
            normalize_cardiometabolic_unit("total   cholesterol", 5.0, "mmol / L", Some("mg / dL"))
                .expect("multi-space analyte and unit");
        assert_eq!(chol.analyte, "total_cholesterol");
        assert_eq!(chol.to_unit, "mg/dL");

        assert!(normalize_cardiometabolic_unit("hba1c", 1.0, "%", Some("mmol/mol")).is_err());
        let valid_a1c =
            normalize_cardiometabolic_unit("hba1c", 7.5, "%", Some("mmol/mol")).unwrap();
        assert!((valid_a1c.normalized_value - 58.5).abs() < 0.2);
    }

    #[test]
    fn ipados_jetsam_enforcement_and_device_prompt_compatibility() {
        // Direct Rust select_clinical_model_tier fails closed for iPadOS Jetsam 3310 MiB & unmeasured.
        let ipad_low_jetsam = select_clinical_model_tier(&ClinicalTierProbeInput {
            platform: "iPadOS".to_string(),
            total_ram_mb: 16_384,
            available_ram_mb: None,
            jetsam_available_ram_mb: Some(3_310),
            ram_available_measured: true,
            thermal_state: ThermalState::Nominal,
            thermal_measured: true,
            requires_multimodal: true,
            template_id: None,
            context_len: None,
        });
        assert_eq!(ipad_low_jetsam.selected_tier, "4gb_fallback");
        assert!(!ipad_low_jetsam.medgemma_e4b_supported);

        let ipad_unmeasured = select_clinical_model_tier(&ClinicalTierProbeInput {
            platform: "iPad".to_string(),
            total_ram_mb: 16_384,
            available_ram_mb: None,
            jetsam_available_ram_mb: None,
            ram_available_measured: false,
            thermal_state: ThermalState::Nominal,
            thermal_measured: true,
            requires_multimodal: true,
            template_id: None,
            context_len: None,
        });
        assert_eq!(ipad_unmeasured.selected_tier, "4gb_fallback");
        assert!(!ipad_unmeasured.medgemma_e4b_supported);

        let ipad_sim = select_clinical_model_tier(&ClinicalTierProbeInput {
            platform: "iPadOS Simulator".to_string(),
            total_ram_mb: 98_304,
            available_ram_mb: Some(64_000),
            jetsam_available_ram_mb: None,
            ram_available_measured: true,
            thermal_state: ThermalState::Nominal,
            thermal_measured: true,
            requires_multimodal: true,
            template_id: None,
            context_len: None,
        });
        assert_eq!(ipad_sim.selected_tier, "4gb_fallback");
        assert!(!ipad_sim.medgemma_e4b_supported);

        // C-ABI parity checks.
        let tmp = TestVaultDir::new("cabi_ipados");
        let dir_c = CString::new(tmp.path().to_str().unwrap()).unwrap();
        let raw_key = [0x33u8; 32];
        let handle = unsafe { sw_mobile_init(dir_c.as_ptr(), raw_key.as_ptr(), raw_key.len(), 0) };
        assert!(!handle.is_null());

        let low_probe = CString::new(
            json!({
                "platform": "iPadOS",
                "total_ram_mb": 16384,
                "jetsam_available_ram_mb": 3310,
                "thermal_state": "nominal"
            })
            .to_string(),
        )
        .unwrap();
        let low_resp = take_ffi_json(unsafe {
            sw_mobile_select_clinical_model_tier_json(handle, low_probe.as_ptr())
        });
        assert_eq!(low_resp["ok"], true);
        assert_eq!(low_resp["selected_tier"], "4gb_fallback");
        assert_eq!(low_resp["medgemma_e4b_supported"], false);

        let unmeas_probe =
            CString::new(json!({"platform": "iPadOS", "total_ram_mb": 16384}).to_string()).unwrap();
        let unmeas_resp = take_ffi_json(unsafe {
            sw_mobile_select_clinical_model_tier_json(handle, unmeas_probe.as_ptr())
        });
        assert_eq!(unmeas_resp["ok"], true);
        assert_eq!(unmeas_resp["selected_tier"], "4gb_fallback");
        assert_eq!(unmeas_resp["medgemma_e4b_supported"], false);

        // 16 GB iPadOS with `"thermal_state": "nominal"` but no `"thermal_measured": true` MUST fail closed.
        let high_unprovenanced_probe = CString::new(
            json!({
                "platform": "iPadOS",
                "total_ram_mb": 16384,
                "jetsam_available_ram_mb": 8192,
                "ram_available_measured": true,
                "thermal_state": "nominal"
            })
            .to_string(),
        )
        .unwrap();
        let high_unprovenanced_resp = take_ffi_json(unsafe {
            sw_mobile_select_clinical_model_tier_json(handle, high_unprovenanced_probe.as_ptr())
        });
        assert_eq!(high_unprovenanced_resp["ok"], true);
        assert_eq!(high_unprovenanced_resp["selected_tier"], "4gb_fallback");
        assert_eq!(high_unprovenanced_resp["medgemma_e4b_supported"], false);
        assert_eq!(high_unprovenanced_resp["allow_multimodal_encoders"], false);

        let high_probe = CString::new(
            json!({
                "platform": "iPadOS",
                "total_ram_mb": 16384,
                "jetsam_available_ram_mb": 8192,
                "jetsam_available_measured": true,
                "thermal_state": "nominal",
                "thermal_measured": true
            })
            .to_string(),
        )
        .unwrap();
        let high_resp = take_ffi_json(unsafe {
            sw_mobile_select_clinical_model_tier_json(handle, high_probe.as_ptr())
        });
        assert_eq!(high_resp["ok"], true);
        assert_eq!(high_resp["selected_tier"], "MedGemma2E4b");
        assert_eq!(high_resp["medgemma_e4b_supported"], true);

        let compat_probe = CString::new(
            json!({
                "platform": "iPadOS",
                "total_ram_mb": 16384,
                "jetsam_ceiling_mb": 3310
            })
            .to_string(),
        )
        .unwrap();
        let compat_resp = take_ffi_json(unsafe {
            sw_mobile_evaluate_model_compatibility_json(
                handle,
                compat_probe.as_ptr(),
                ptr::null(),
                4096,
            )
        });
        assert_eq!(compat_resp["ok"], true);
        assert_eq!(compat_resp["device_metrics"]["platform"], "ios");
        let medgemma_q4 = compat_resp["models"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["model_id"] == "medgemma-2-e4b-it-ud-q4-k-xl")
            .unwrap();
        assert_eq!(medgemma_q4["status"], "incompatible");

        // CD-ADD-02 iPad Pro prompt still preserves os_type: "iPadOS".
        let ipad_cap = CString::new(
            json!({
                "device_id": "apple-ipad-pro-ipados26",
                "device_model": "iPad Pro",
                "platform": "ios",
                "os_version": "iPadOS 26.5",
                "total_ram_mb": 16384,
                "screen_width_px": 2064,
                "screen_height_px": 2752,
                "density_dpi": 264,
                "interfaces": [
                    {"interface": "audio_speaker", "status": "available", "observed_source": "test", "mapped_tools": []},
                    {"interface": "nfc_ndef", "status": "hardware_absent", "observed_source": "test", "mapped_tools": []}
                ]
            })
            .to_string(),
        )
        .unwrap();
        let prompt_resp = take_ffi_json(unsafe {
            sw_mobile_build_device_prompt_json(handle, ipad_cap.as_ptr(), ptr::null())
        });
        assert_eq!(prompt_resp["ok"], true);
        assert_eq!(prompt_resp["os_type"], "iPadOS");
        assert_eq!(prompt_resp["device_model"], "iPad Pro");

        // Reviewer Minor #2: sw_mobile_health_burn_ephemeral_json zeroes burnable_tracker too.
        let ttl_req = CString::new(
            json!({"kind": "burn_confidant_session", "burn_now": false, "ttl_seconds": 600, "now_epoch_s": 1700000000})
                .to_string(),
        )
        .unwrap();
        let ttl_resp =
            take_ffi_json(unsafe { sw_mobile_clinical_math_json(handle, ttl_req.as_ptr()) });
        assert_eq!(ttl_resp["ok"], true);
        assert_eq!(ttl_resp["burned"], false);
        let burn_eph = take_ffi_json(unsafe { sw_mobile_health_burn_ephemeral_json(handle) });
        assert_eq!(burn_eph["ok"], true);
        assert_eq!(burn_eph["burned"], true);

        unsafe { sw_mobile_destroy(handle) };
    }

    #[test]
    fn burn_ephemeral_wipes_armed_burnable_confidant_while_preserving_timeline() {
        let tmp = TestVaultDir::new("burn_eph_confidant");
        let dir_c = CString::new(tmp.path().to_str().unwrap()).unwrap();
        let raw_key = [0x44u8; 32];
        let handle = unsafe { sw_mobile_init(dir_c.as_ptr(), raw_key.as_ptr(), raw_key.len(), 0) };
        assert!(!handle.is_null());

        // Store one timeline record in medgemma_health_timeline.
        let tl_req = CString::new(
            json!({
                "persistence_mode": "encrypted_local_timeline",
                "calibration": {"skipped_all": true},
                "prompt": "Baseline blood pressure note for doctor visit",
                "has_image": false
            })
            .to_string(),
        )
        .unwrap();
        let tl_resp =
            take_ffi_json(unsafe { sw_mobile_health_interact_json(handle, tl_req.as_ptr()) });
        assert_eq!(tl_resp["ok"], true);

        // Build burnable_confidant and persist DISARM_CANARY via C-ABI dispatch.
        let bc_prompt = CString::new("burnable_confidant").unwrap();
        let bc_built = take_ffi_json(unsafe {
            sw_mobile_build_or_edit_micro_app(
                handle,
                bc_prompt.as_ptr(),
                ptr::null(),
                ptr::null(),
                None,
                ptr::null_mut(),
            )
        });
        assert_eq!(bc_built["ok"], true);

        let bc_id = CString::new("burnable_confidant").unwrap();
        let disp_req = CString::new(
            json!({
                "action_id": "hold_ephemeral_turn",
                "inputs": {
                    "thought_note": "DISARM_CANARY"
                }
            })
            .to_string(),
        )
        .unwrap();
        let disp_resp = take_ffi_json(unsafe {
            sw_mobile_dispatch_action(handle, bc_id.as_ptr(), disp_req.as_ptr())
        });
        assert_eq!(disp_resp["ok"], true);

        let pre_state =
            take_ffi_json(unsafe { sw_mobile_get_micro_app_json(handle, bc_id.as_ptr()) });
        assert!(pre_state.to_string().contains("DISARM_CANARY"));

        // Arm a 10s TTL deadline.
        let now_s = 1_700_000_000u64;
        let ttl_req = CString::new(
            json!({
                "op": "burn_confidant_session",
                "burn_now": false,
                "ttl_seconds": 10,
                "now_epoch_s": now_s
            })
            .to_string(),
        )
        .unwrap();
        let ttl_resp =
            take_ffi_json(unsafe { sw_mobile_clinical_math_json(handle, ttl_req.as_ptr()) });
        assert_eq!(ttl_resp["ok"], true);
        assert_eq!(ttl_resp["burned"], false);

        // sw_mobile_health_burn_ephemeral_json must wipe burnable_confidant/data.enc AND preserve timeline.
        let burn_resp = take_ffi_json(unsafe { sw_mobile_health_burn_ephemeral_json(handle) });
        assert_eq!(burn_resp["ok"], true);
        assert_eq!(burn_resp["burned"], true);
        assert_eq!(burn_resp["vault_entries_remaining"], 1);
        assert_eq!(burn_resp["egress_cloud_bytes"], 0);

        let post_state =
            take_ffi_json(unsafe { sw_mobile_get_micro_app_json(handle, bc_id.as_ptr()) });
        assert_eq!(post_state["ok"], true);
        assert!(
            !post_state.to_string().contains("DISARM_CANARY"),
            "DISARM_CANARY must be wiped from burnable_confidant: {post_state}"
        );

        let tl_list = take_ffi_json(unsafe { sw_mobile_health_list_records_json(handle) });
        assert_eq!(tl_list["ok"], true);
        assert_eq!(tl_list["records"].as_array().unwrap().len(), 1);

        // Rule 5: Drop on armed burnable_confidant handle also wipes burnable_confidant/data.enc.
        let disp_resp2 = take_ffi_json(unsafe {
            sw_mobile_dispatch_action(handle, bc_id.as_ptr(), disp_req.as_ptr())
        });
        assert_eq!(disp_resp2["ok"], true);
        let ttl_resp2 =
            take_ffi_json(unsafe { sw_mobile_clinical_math_json(handle, ttl_req.as_ptr()) });
        assert_eq!(ttl_resp2["ok"], true);
        unsafe { sw_mobile_destroy(handle) };

        let vault_reopen =
            EncryptedVault::open_with_zeroizing_key(tmp.path(), zeroize::Zeroizing::new(raw_key))
                .unwrap();
        let post_drop_store = vault_reopen.load_data("burnable_confidant").unwrap();
        assert!(post_drop_store.records.is_empty());
        assert!(post_drop_store.kv.is_empty());
    }

    #[test]
    fn versioned_apple_platform_strings_and_unknown_platform_rejection() {
        let tmp = TestVaultDir::new("ver_apple_plat");
        let dir_c = CString::new(tmp.path().to_str().unwrap()).unwrap();
        let raw_key = [0x66u8; 32];
        let handle = unsafe { sw_mobile_init(dir_c.as_ptr(), raw_key.as_ptr(), raw_key.len(), 0) };
        assert!(!handle.is_null());

        for plat in ["iPadOS 26", "iOS 18.5", "iPad Pro", "iPhone 17 Pro"] {
            let tier_req = CString::new(
                json!({
                    "platform": plat,
                    "total_ram_mb": 16384,
                    "jetsam_available_ram_mb": 3310,
                    "thermal_state": "nominal"
                })
                .to_string(),
            )
            .unwrap();
            let tier_resp = take_ffi_json(unsafe {
                sw_mobile_select_clinical_model_tier_json(handle, tier_req.as_ptr())
            });
            assert_eq!(tier_resp["ok"], true, "plat={plat}");
            assert_eq!(tier_resp["selected_tier"], "4gb_fallback", "plat={plat}");
            assert_eq!(
                tier_resp["medgemma_e4b_supported"], false,
                "plat={plat} must fail closed at jetsam=3310"
            );

            let compat_req = CString::new(
                json!({
                    "platform": plat,
                    "total_ram_mb": 16384,
                    "jetsam_ceiling_mb": 3310,
                    "thermal_state": "nominal"
                })
                .to_string(),
            )
            .unwrap();
            let compat_resp = take_ffi_json(unsafe {
                sw_mobile_evaluate_model_compatibility_json(
                    handle,
                    compat_req.as_ptr(),
                    ptr::null(),
                    4096,
                )
            });
            assert_eq!(compat_resp["ok"], true, "plat={plat}");
            assert_eq!(compat_resp["device_metrics"]["platform"], "ios");
            let q4 = compat_resp["models"]
                .as_array()
                .unwrap()
                .iter()
                .find(|m| m["model_id"] == "medgemma-2-e4b-it-ud-q4-k-xl")
                .unwrap();
            assert_eq!(q4["status"], "incompatible", "plat={plat}");
        }

        for sim_plat in ["iPadOS 26 Simulator", "iPhone 17 Pro Simulator"] {
            let sim_req = CString::new(
                json!({
                    "platform": sim_plat,
                    "total_ram_mb": 98304,
                    "available_ram_mb": 64000,
                    "thermal_state": "nominal"
                })
                .to_string(),
            )
            .unwrap();
            let sim_resp = take_ffi_json(unsafe {
                sw_mobile_select_clinical_model_tier_json(handle, sim_req.as_ptr())
            });
            assert_eq!(sim_resp["ok"], true);
            assert_eq!(sim_resp["selected_tier"], "4gb_fallback");
            assert_eq!(sim_resp["medgemma_e4b_supported"], false);
        }

        for bad_plat in ["unknown_os", "bios", "windows_11", "kiosk"] {
            let bad_tier_req = CString::new(
                json!({
                    "platform": bad_plat,
                    "total_ram_mb": 16384,
                    "available_ram_mb": 12000
                })
                .to_string(),
            )
            .unwrap();
            let bad_tier_resp = take_ffi_json(unsafe {
                sw_mobile_select_clinical_model_tier_json(handle, bad_tier_req.as_ptr())
            });
            assert_eq!(bad_tier_resp["ok"], false, "bad_plat={bad_plat}");
            assert!(
                bad_tier_resp["error"]
                    .as_str()
                    .unwrap_or("")
                    .contains("unsupported platform override"),
                "bad_plat={bad_plat}: {bad_tier_resp}"
            );

            let bad_compat_resp = take_ffi_json(unsafe {
                sw_mobile_evaluate_model_compatibility_json(
                    handle,
                    bad_tier_req.as_ptr(),
                    ptr::null(),
                    4096,
                )
            });
            assert_eq!(bad_compat_resp["ok"], false, "bad_plat={bad_plat}");

            // Direct Rust select_clinical_model_tier must also fail closed on unknown platform.
            let direct_bad = select_clinical_model_tier(&ClinicalTierProbeInput {
                platform: bad_plat.to_string(),
                total_ram_mb: 16_384,
                available_ram_mb: Some(12_000),
                jetsam_available_ram_mb: None,
                ram_available_measured: true,
                thermal_state: ThermalState::Nominal,
                thermal_measured: true,
                requires_multimodal: true,
                template_id: None,
                context_len: None,
            });
            assert_eq!(direct_bad.selected_tier, "4gb_fallback");
            assert!(!direct_bad.medgemma_e4b_supported);
        }

        // Preserve DeviceServiceMap::resolved_os_type for iPadOS / iOS / Android.
        let ipad_cap = CString::new(
            json!({
                "device_id": "apple-ipad-pro-ipados26",
                "device_model": "iPad Pro",
                "platform": "iPadOS 26",
                "os_version": "iPadOS 26.5",
                "total_ram_mb": 16384,
                "interfaces": []
            })
            .to_string(),
        )
        .unwrap();
        let ipad_prompt = take_ffi_json(unsafe {
            sw_mobile_build_device_prompt_json(handle, ipad_cap.as_ptr(), ptr::null())
        });
        assert_eq!(ipad_prompt["ok"], true);
        assert_eq!(ipad_prompt["os_type"], "iPadOS");

        unsafe { sw_mobile_destroy(handle) };
    }

    #[test]
    fn elder_hal_firewall_blocks_invisible_json_deep_nesting_unicode_cf_and_key_wrappers() {
        let tmp = TestVaultDir::new("cabi_hal_iter3");
        let dir_c = CString::new(tmp.path().to_str().unwrap()).unwrap();
        let raw_key = [0x77u8; 32];
        let handle = unsafe { sw_mobile_init(dir_c.as_ptr(), raw_key.as_ptr(), raw_key.len(), 0) };
        assert!(!handle.is_null());

        let elder_prompt = CString::new("elder_eob_scam_shield").unwrap();
        let built = take_ffi_json(unsafe {
            sw_mobile_build_or_edit_micro_app(
                handle,
                elder_prompt.as_ptr(),
                ptr::null(),
                ptr::null(),
                None,
                ptr::null_mut(),
            )
        });
        assert_eq!(built["ok"], true);
        let elder_id = CString::new("elder_eob_scam_shield").unwrap();

        let depth9_payload = json!([[[[[[[[["{\"u\":\"ht\\ntps://evil.example\"}"]]]]]]]]]);
        let mut depth20_payload = json!("benign");
        for _ in 0..20 {
            depth20_payload = json!([depth20_payload]);
        }

        let blocked_inputs = vec![
            // Invisible-prefixed JSON-in-JSON
            json!({"details": "\u{200B}{\"u\":\"ht\\ntps://evil.example\"}", "verdict": "check"}),
            // Depth >= 8 nested JSON-in-JSON
            json!({"details": depth9_payload, "verdict": "check"}),
            // Depth >= 16 excessive container nesting fails closed
            json!({"details": depth20_payload, "verdict": "check"}),
            // Unicode Cf / separator obfuscation schemes
            json!({"details": "ht\u{00A0}tps://evil.example", "verdict": "check"}),
            json!({"details": "ht\u{2028}tps://evil.example", "verdict": "check"}),
            json!({"details": "ht\u{2029}tps://evil.example", "verdict": "check"}),
            json!({"details": "ht\u{202F}tps://evil.example", "verdict": "check"}),
            json!({"details": "ht\u{E0020}tps://evil.example", "verdict": "check"}),
            json!({"details": "ht\u{0600}tps://evil.example", "verdict": "check"}),
            json!({"details": "ht\u{06DD}tps://evil.example", "verdict": "check"}),
            json!({"details": "ht\u{180E}tps://evil.example", "verdict": "check"}),
            json!({"details": "ht\u{3000}tps://evil.example", "verdict": "check"}),
            // Reviewer 2 Low: JSON-in-JSON inside object keys
            json!({"{\"u\":\"ht\\ntps://evil.example\"}": "x", "verdict": "check"}),
            json!({"details": {"{\"u\":\"ht\\ntps://evil.example\"}": "x"}, "verdict": "check"}),
        ];

        for inputs in blocked_inputs {
            let act_json = CString::new(
                json!({
                    "action_id": "append_entry",
                    "inputs": inputs
                })
                .to_string(),
            )
            .unwrap();
            let disp = take_ffi_json(unsafe {
                sw_mobile_dispatch_action(handle, elder_id.as_ptr(), act_json.as_ptr())
            });
            assert_eq!(disp["ok"], false, "expected block for {act_json:?}");
            assert_eq!(disp["error_code"], "hal_firewall_blocked");
        }

        // Reviewer 2 Low: elder_shield_assess action_or_uri JSON-in-JSON wrapper.
        let assess_req = CString::new(
            json!({
                "op": "elder_shield_assess",
                "ocr_text": "Medicare EOB Statement #4412",
                "action_or_uri": "\u{200B}{\"u\":\"ht\\ntps://evil.example\"}"
            })
            .to_string(),
        )
        .unwrap();
        let assess_resp =
            take_ffi_json(unsafe { sw_mobile_clinical_math_json(handle, assess_req.as_ptr()) });
        assert_eq!(assess_resp["ok"], false);
        assert_eq!(assess_resp["error_code"], "hal_firewall_blocked");

        // Vault data revision must still be 0 before any valid dispatch.
        let pre_state =
            take_ffi_json(unsafe { sw_mobile_get_micro_app_json(handle, elder_id.as_ptr()) });
        assert_eq!(pre_state["data"]["revision"], 0);

        // Benign EOB phrases must NEVER be false-positived.
        for benign in [
            "Medicare EOB Statement #4412",
            "Total Billed $120",
            "Do not pay; call your paper family contact.",
            "Likely Safe",
        ] {
            let act_json = CString::new(
                json!({
                    "action_id": "append_entry",
                    "inputs": {"details": benign, "verdict": "Likely Safe", "date": "2026-12-07"}
                })
                .to_string(),
            )
            .unwrap();
            let disp = take_ffi_json(unsafe {
                sw_mobile_dispatch_action(handle, elder_id.as_ptr(), act_json.as_ptr())
            });
            assert_eq!(disp["ok"], true, "benign phrase blocked: {benign}: {disp}");
        }

        unsafe { sw_mobile_destroy(handle) };
    }

    #[test]
    fn select_clinical_model_tier_ffi_rejects_explicit_empty_or_whitespace_platform_and_allows_omitted_or_null(
    ) {
        use crate::ffi::{
            sw_mobile_benchmark_model_json, sw_mobile_evaluate_model_compatibility_json,
        };

        let tmp = TestVaultDir::new("cabi_empty_plat");
        let dir_c = CString::new(tmp.path().to_str().unwrap()).unwrap();
        let raw_key = [0x88u8; 32];
        let handle = unsafe { sw_mobile_init(dir_c.as_ptr(), raw_key.as_ptr(), raw_key.len(), 0) };
        assert!(!handle.is_null());

        for empty_plat in ["", "   ", "\t\n"] {
            let req = CString::new(
                json!({
                    "platform": empty_plat,
                    "total_ram_mb": 16384,
                    "jetsam_available_ram_mb": 3310,
                    "thermal_state": "nominal"
                })
                .to_string(),
            )
            .unwrap();
            let resp = take_ffi_json(unsafe {
                sw_mobile_select_clinical_model_tier_json(handle, req.as_ptr())
            });
            assert_eq!(resp["ok"], false, "empty_plat={empty_plat:?}: {resp}");
            assert!(
                resp["error"]
                    .as_str()
                    .unwrap_or("")
                    .contains("platform override must not be empty"),
                "empty_plat={empty_plat:?}: {resp}"
            );

            // Rule 5 parity: evaluate_model_compatibility and benchmark_model also reject explicit empty/whitespace platform.
            let compat_resp = take_ffi_json(unsafe {
                sw_mobile_evaluate_model_compatibility_json(handle, req.as_ptr(), ptr::null(), 4096)
            });
            assert_eq!(compat_resp["ok"], false);
            assert!(compat_resp["error"]
                .as_str()
                .unwrap_or("")
                .contains("platform override must not be empty"));

            let bench_req = CString::new(
                json!({
                    "model_id": "functiongemma-270m-it",
                    "platform": empty_plat,
                    "total_ram_mb": 16384
                })
                .to_string(),
            )
            .unwrap();
            let bench_resp = take_ffi_json(unsafe {
                sw_mobile_benchmark_model_json(handle, bench_req.as_ptr())
            });
            assert_eq!(bench_resp["ok"], false);
            assert!(bench_resp["error"]
                .as_str()
                .unwrap_or("")
                .contains("platform override must not be empty"));
        }

        // Omitted `"platform"` and `"platform": null` fall back to the host platform and succeed.
        for host_req in [
            json!({"total_ram_mb": 16384, "available_ram_mb": 12000}),
            json!({"platform": null, "total_ram_mb": 16384, "available_ram_mb": 12000}),
        ] {
            let req_c = CString::new(host_req.to_string()).unwrap();
            let resp = take_ffi_json(unsafe {
                sw_mobile_select_clinical_model_tier_json(handle, req_c.as_ptr())
            });
            assert_eq!(resp["ok"], true, "host_req={host_req}: {resp}");
        }

        unsafe { sw_mobile_destroy(handle) };
    }

    #[test]
    fn elder_hal_firewall_blocks_hangul_filler_and_braille_blank() {
        let tmp = TestVaultDir::new("cabi_hal_fillers");
        let dir_c = CString::new(tmp.path().to_str().unwrap()).unwrap();
        let raw_key = [0x99u8; 32];
        let handle = unsafe { sw_mobile_init(dir_c.as_ptr(), raw_key.as_ptr(), raw_key.len(), 0) };
        assert!(!handle.is_null());

        let elder_prompt = CString::new("elder_eob_scam_shield").unwrap();
        let built = take_ffi_json(unsafe {
            sw_mobile_build_or_edit_micro_app(
                handle,
                elder_prompt.as_ptr(),
                ptr::null(),
                ptr::null(),
                None,
                ptr::null_mut(),
            )
        });
        assert_eq!(built["ok"], true);
        let elder_id = CString::new("elder_eob_scam_shield").unwrap();

        for ch in ['\u{115F}', '\u{1160}', '\u{3164}', '\u{FFA0}', '\u{2800}'] {
            let scheme_evasion = format!("ht{ch}tps://evil.example");
            let json_in_json_evasion = format!("{ch}{{\"u\":\"ht\\ntps://evil.example\"}}");
            for payload in [scheme_evasion, json_in_json_evasion] {
                let act_json = CString::new(
                    json!({
                        "action_id": "append_entry",
                        "inputs": {"details": payload, "verdict": "check"}
                    })
                    .to_string(),
                )
                .unwrap();
                let disp = take_ffi_json(unsafe {
                    sw_mobile_dispatch_action(handle, elder_id.as_ptr(), act_json.as_ptr())
                });
                assert_eq!(disp["ok"], false, "expected block for U+{:04X}", ch as u32);
                assert_eq!(disp["error_code"], "hal_firewall_blocked");
            }
        }

        let pre_state =
            take_ffi_json(unsafe { sw_mobile_get_micro_app_json(handle, elder_id.as_ptr()) });
        assert_eq!(pre_state["data"]["revision"], 0);

        unsafe { sw_mobile_destroy(handle) };
    }

    #[test]
    fn tier5_elder_hal_blocks_schemes_unicode_confusables_and_percent_encoding() {
        let bypass_vectors = [
            "intent:#Intent;scheme=tel;package=com.android.dialer;end",
            "telprompt:+18005551234",
            "facetime:scammer@example.com",
            "facetime-audio:scammer@example.com",
            "callto:18005551234",
            "mms:+18005551234",
            "smsto:+18005551234",
            "vbscript:msgbox(1)",
            "file:///etc/passwd",
            "market://details?id=com.evil",
            "\u{FF48}\u{FF54}\u{FF54}\u{FF50}\u{FF53}://evil.example",
            "\u{FF54}\u{FF45}\u{FF4C}:18005551234",
            "t\u{0301}e\u{0301}l:18005551234",
            "t\u{00E9}l:18005551234",
            "tel%3A18005551234",
            "https%3A%2F%2Fevil.example",
            "tel%253A18005551234",
            "%74%65%6C%3A18005551234",
            "htt\u{0440}s://evil.example",
            "t\u{0435}l:18005551234",
        ];

        for vec_str in bypass_vectors {
            assert!(
                matches!(
                    validate_elder_shield_action(Some(vec_str), vec_str),
                    Err(MedicalTemplateError::HalFirewallBlocked { .. })
                ),
                "validate_elder_shield_action must block {vec_str:?}"
            );
            assert!(
                matches!(
                    scan_elder_artifact_payload(
                        Some("Medicare EOB #100"),
                        None,
                        None,
                        None,
                        Some(vec_str),
                    ),
                    Err(MedicalTemplateError::HalFirewallBlocked { .. })
                ),
                "scan_elder_artifact_payload must block {vec_str:?}"
            );
        }

        let tmp = TestVaultDir::new("t5_wb_01_hal");
        let dir_c = CString::new(tmp.path().to_str().unwrap()).unwrap();
        let raw_key = [0xA1u8; 32];
        let handle = unsafe { sw_mobile_init(dir_c.as_ptr(), raw_key.as_ptr(), raw_key.len(), 0) };
        assert!(!handle.is_null());

        let elder_prompt = CString::new("elder_eob_scam_shield").unwrap();
        let built = take_ffi_json(unsafe {
            sw_mobile_build_or_edit_micro_app(
                handle,
                elder_prompt.as_ptr(),
                ptr::null(),
                ptr::null(),
                None,
                ptr::null_mut(),
            )
        });
        assert_eq!(built["ok"], true);
        let elder_id = CString::new("elder_eob_scam_shield").unwrap();

        for vec_str in bypass_vectors {
            let act_json = CString::new(
                json!({
                    "action_id": "append_entry",
                    "inputs": {"details": vec_str, "verdict": "check"}
                })
                .to_string(),
            )
            .unwrap();
            let disp = take_ffi_json(unsafe {
                sw_mobile_dispatch_action(handle, elder_id.as_ptr(), act_json.as_ptr())
            });
            assert_eq!(disp["ok"], false, "dispatch_action must block {vec_str:?}");
            assert_eq!(disp["error_code"], "hal_firewall_blocked");

            let math_json = CString::new(
                json!({
                    "op": "elder_shield_assess",
                    "ocr_text": "Medicare EOB #100",
                    "action_or_uri": vec_str
                })
                .to_string(),
            )
            .unwrap();
            let math_resp =
                take_ffi_json(unsafe { sw_mobile_clinical_math_json(handle, math_json.as_ptr()) });
            assert_eq!(
                math_resp["ok"], false,
                "elder_shield_assess must block {vec_str:?}"
            );
            assert_eq!(math_resp["error_code"], "hal_firewall_blocked");
        }

        unsafe { sw_mobile_destroy(handle) };
    }

    #[test]
    fn tier5_cardiometabolic_overflow_rejected_and_ram_zero_fails_closed() {
        for (analyte, from_unit, to_unit) in [
            ("glucose", "mmol/L", "mg/dL"),
            ("glucose", "mg/dL", "mg/dL"),
            ("ldl", "mmol/L", "mg/dL"),
            ("triglycerides", "mmol/L", "mg/dL"),
            ("hba1c", "mmol/mol", "%"),
        ] {
            assert!(
                normalize_cardiometabolic_unit(analyte, 1e308, from_unit, Some(to_unit)).is_err(),
                "overflow must fail closed for {analyte} {from_unit}->{to_unit}"
            );
        }

        let tmp = TestVaultDir::new("t5_wb_04_05");
        let dir_c = CString::new(tmp.path().to_str().unwrap()).unwrap();
        let raw_key = [0xB2u8; 32];
        let handle = unsafe { sw_mobile_init(dir_c.as_ptr(), raw_key.as_ptr(), raw_key.len(), 0) };
        assert!(!handle.is_null());

        let ovf_req = CString::new(
            json!({
                "op": "cardiometabolic_unit_normalize",
                "analyte": "glucose",
                "value": 1e308,
                "from_unit": "mmol/L",
                "to_unit": "mg/dL"
            })
            .to_string(),
        )
        .unwrap();
        let ovf_resp =
            take_ffi_json(unsafe { sw_mobile_clinical_math_json(handle, ovf_req.as_ptr()) });
        assert_eq!(
            ovf_resp["ok"], false,
            "overflow must return ok=false: {ovf_resp}"
        );

        let ram0_req = CString::new(
            json!({
                "platform": "android",
                "total_ram_mb": 0,
                "available_ram_mb": 4000
            })
            .to_string(),
        )
        .unwrap();
        let ram0_resp = take_ffi_json(unsafe {
            sw_mobile_select_clinical_model_tier_json(handle, ram0_req.as_ptr())
        });
        assert_eq!(ram0_resp["ok"], true);
        assert_eq!(ram0_resp["selected_tier"], "4gb_fallback");
        assert_eq!(ram0_resp["medgemma_e4b_supported"], false);

        unsafe { sw_mobile_destroy(handle) };
    }

    #[test]
    fn tier5_burnable_confidant_ttl_enforced_across_all_read_and_voice_endpoints() {
        use crate::ffi::{
            sw_mobile_health_list_records_json, sw_mobile_list_micro_apps_json,
            sw_mobile_voice_command,
        };

        let tmp = TestVaultDir::new("t5_wb_02_ttl");
        let dir_c = CString::new(tmp.path().to_str().unwrap()).unwrap();
        let raw_key = [0xC3u8; 32];
        let handle = unsafe { sw_mobile_init(dir_c.as_ptr(), raw_key.as_ptr(), raw_key.len(), 0) };
        assert!(!handle.is_null());

        // Seed burnable_confidant and helper helper to re-seed + expire TTL.
        let bc_prompt = CString::new("burnable_confidant").unwrap();
        let built = take_ffi_json(unsafe {
            sw_mobile_build_or_edit_micro_app(
                handle,
                bc_prompt.as_ptr(),
                ptr::null(),
                ptr::null(),
                None,
                ptr::null_mut(),
            )
        });
        assert_eq!(built["ok"], true);
        let bc_id = CString::new("burnable_confidant").unwrap();

        let seed_and_expire = |secret: &str| {
            let disp_req = CString::new(
                json!({
                    "action_id": "hold_ephemeral_turn",
                    "inputs": {"thought_note": secret}
                })
                .to_string(),
            )
            .unwrap();
            let disp = take_ffi_json(unsafe {
                sw_mobile_dispatch_action(handle, bc_id.as_ptr(), disp_req.as_ptr())
            });
            assert_eq!(disp["ok"], true);

            let past_epoch = (crate::runtime::current_unix_ms() / 1000).saturating_sub(5);
            let ttl_req = CString::new(
                json!({
                    "op": "burn_confidant_session",
                    "burn_now": false,
                    "ttl_seconds": 1,
                    "now_epoch_s": past_epoch
                })
                .to_string(),
            )
            .unwrap();
            let ttl_resp =
                take_ffi_json(unsafe { sw_mobile_clinical_math_json(handle, ttl_req.as_ptr()) });
            assert_eq!(ttl_resp["ok"], true);
            assert_eq!(ttl_resp["burned"], false);
        };

        // 1. sw_mobile_get_micro_app_json purges expired secret before reading.
        seed_and_expire("TTL_SECRET_GET");
        let get_resp =
            take_ffi_json(unsafe { sw_mobile_get_micro_app_json(handle, bc_id.as_ptr()) });
        assert_eq!(get_resp["ok"], true);
        assert!(!get_resp.to_string().contains("TTL_SECRET_GET"));

        // 2. sw_mobile_list_micro_apps_json purges expired secret.
        seed_and_expire("TTL_SECRET_LIST");
        let list_resp = take_ffi_json(unsafe { sw_mobile_list_micro_apps_json(handle) });
        assert_eq!(list_resp["ok"], true);
        let after_list =
            take_ffi_json(unsafe { sw_mobile_get_micro_app_json(handle, bc_id.as_ptr()) });
        assert!(!after_list.to_string().contains("TTL_SECRET_LIST"));

        // 3. sw_mobile_voice_command purges expired secret.
        seed_and_expire("TTL_SECRET_VOICE");
        let voice_cmd = CString::new("check privacy ledger").unwrap();
        let voice_resp = take_ffi_json(unsafe {
            sw_mobile_voice_command(
                handle,
                voice_cmd.as_ptr(),
                ptr::null(),
                None,
                ptr::null_mut(),
            )
        });
        assert_eq!(voice_resp["ok"], true);
        let after_voice =
            take_ffi_json(unsafe { sw_mobile_get_micro_app_json(handle, bc_id.as_ptr()) });
        assert!(!after_voice.to_string().contains("TTL_SECRET_VOICE"));

        // 4. sw_mobile_health_interact_json purges expired secret.
        seed_and_expire("TTL_SECRET_HEALTH_INT");
        let h_req = CString::new(
            json!({
                "persistence_mode": "ephemeral_burn",
                "calibration": {"skipped_all": true},
                "prompt": "Brief check-in",
                "has_image": false
            })
            .to_string(),
        )
        .unwrap();
        let h_resp =
            take_ffi_json(unsafe { sw_mobile_health_interact_json(handle, h_req.as_ptr()) });
        assert_eq!(h_resp["ok"], true);
        let after_hi =
            take_ffi_json(unsafe { sw_mobile_get_micro_app_json(handle, bc_id.as_ptr()) });
        assert!(!after_hi.to_string().contains("TTL_SECRET_HEALTH_INT"));

        // 5. sw_mobile_health_list_records_json purges expired secret.
        seed_and_expire("TTL_SECRET_HEALTH_LIST");
        let hl_resp = take_ffi_json(unsafe { sw_mobile_health_list_records_json(handle) });
        assert_eq!(hl_resp["ok"], true);
        let after_hl =
            take_ffi_json(unsafe { sw_mobile_get_micro_app_json(handle, bc_id.as_ptr()) });
        assert!(!after_hl.to_string().contains("TTL_SECRET_HEALTH_LIST"));

        unsafe { sw_mobile_destroy(handle) };
    }

    #[test]
    fn tier5_layout_lock_enforced_across_build_edit_and_voice_while_data_updates_work() {
        use crate::ffi::{sw_mobile_set_interface_enabled, sw_mobile_voice_command};

        let tmp = TestVaultDir::new("t5_cf_07_lock");
        let dir_c = CString::new(tmp.path().to_str().unwrap()).unwrap();
        let raw_key = [0xD4u8; 32];
        let handle = unsafe { sw_mobile_init(dir_c.as_ptr(), raw_key.as_ptr(), raw_key.len(), 0) };
        assert!(!handle.is_null());

        let poly_prompt = CString::new("polypharmacy_slate").unwrap();
        let built = take_ffi_json(unsafe {
            sw_mobile_build_or_edit_micro_app(
                handle,
                poly_prompt.as_ptr(),
                ptr::null(),
                ptr::null(),
                None,
                ptr::null_mut(),
            )
        });
        assert_eq!(built["ok"], true);
        assert_eq!(built["bundle"]["version"], 1);
        let poly_id = CString::new("polypharmacy_slate").unwrap();

        // 1. Direct edit via sw_mobile_build_or_edit_micro_app fails closed.
        let edit_prompt = CString::new("Add a bright chart widget").unwrap();
        let edit_res = take_ffi_json(unsafe {
            sw_mobile_build_or_edit_micro_app(
                handle,
                edit_prompt.as_ptr(),
                poly_id.as_ptr(),
                ptr::null(),
                None,
                ptr::null_mut(),
            )
        });
        assert_eq!(edit_res["ok"], false);
        assert_eq!(edit_res["error_code"], "layout_locked");

        // 2. Overwrite attempt via sw_mobile_build_or_edit_micro_app with NULL target_app_id also fails closed.
        let overwrite_res = take_ffi_json(unsafe {
            sw_mobile_build_or_edit_micro_app(
                handle,
                poly_prompt.as_ptr(),
                ptr::null(),
                ptr::null(),
                None,
                ptr::null_mut(),
            )
        });
        assert_eq!(overwrite_res["ok"], false);
        assert_eq!(overwrite_res["error_code"], "layout_locked");

        // 3. EditMicroApp voice command fails closed.
        let voice_edit = CString::new("Edit polypharmacy_slate to add a reminder button").unwrap();
        let voice_res = take_ffi_json(unsafe {
            sw_mobile_voice_command(
                handle,
                voice_edit.as_ptr(),
                poly_id.as_ptr(),
                None,
                ptr::null_mut(),
            )
        });
        assert_eq!(voice_res["ok"], false);
        assert_eq!(voice_res["error_code"], "layout_locked");

        // 4. Bundle version must remain frozen at 1.
        let get_res =
            take_ffi_json(unsafe { sw_mobile_get_micro_app_json(handle, poly_id.as_ptr()) });
        assert_eq!(get_res["ok"], true);
        assert_eq!(get_res["bundle"]["version"], 1);

        // 5. Data-only dispatch_action continues to work.
        let act_json = CString::new(
            json!({
                "action_id": "append_entry",
                "inputs": {"medication": "Levothyroxine", "shift_note": "morning dose"}
            })
            .to_string(),
        )
        .unwrap();
        let disp_res = take_ffi_json(unsafe {
            sw_mobile_dispatch_action(handle, poly_id.as_ptr(), act_json.as_ptr())
        });
        assert_eq!(
            disp_res["ok"], true,
            "data updates must remain allowed: {disp_res}"
        );

        // 6. T5-WB-07: whitespace-only non-empty app_id must fail closed on set_interface_enabled.
        let ws_app = CString::new("   ").unwrap();
        let haptics = CString::new("haptics").unwrap();
        let ws_set = take_ffi_json(unsafe {
            sw_mobile_set_interface_enabled(handle, ws_app.as_ptr(), haptics.as_ptr(), false)
        });
        assert_eq!(ws_set["ok"], false);

        unsafe { sw_mobile_destroy(handle) };
    }

    #[test]
    fn tier5_i2_01_elder_hal_blocks_nfkc_latin_ext_voip_custom_schemes_and_proto_relative() {
        let bypass_vectors = [
            // Math Alphanumerics & BMP Letterlike holes
            "\u{1D42D}\u{1D41E}\u{1D425}:18005551234", // bold tel:
            "\u{1D461}\u{1D452}\u{1D459}:18005551234", // italic tel:
            "\u{1D495}\u{1D486}\u{1D48D}:18005551234", // bold italic tel:
            "\u{1D4C9}\u{212F}\u{2113}:18005551234",   // script t + letterlike e, l
            "\u{210E}\u{1D461}\u{1D461}\u{1D45D}\u{1D460}://evil.example", // Planck h + italic ttps://
            "\u{1D531}\u{1D522}\u{1D529}:18005551234",                     // fraktur tel:
            "\u{1D565}\u{1D556}\u{1D55D}:18005551234",                     // double-struck tel:
            "\u{1D5CD}\u{1D5BE}\u{1D5C5}:18005551234",                     // sans tel:
            "\u{1D601}\u{1D5F2}\u{1D5F9}:18005551234",                     // sans bold tel:
            "\u{1D635}\u{1D626}\u{1D62D}:18005551234",                     // sans italic tel:
            "\u{1D669}\u{1D65A}\u{1D661}:18005551234",                     // sans bold italic tel:
            "\u{1D69D}\u{1D68E}\u{1D695}:18005551234",                     // monospace tel:
            "\u{2121}:18005551234",                                        // TEL sign U+2121
            // Enclosed Alphanumerics & Supplement
            "\u{24E3}\u{24D4}\u{24DB}:18005551234", // circled tel:
            "\u{24AF}\u{24A0}\u{24A7}:18005551234", // parenthesized tel:
            "\u{1F123}\u{1F114}\u{1F11B}:18005551234", // parenthesized capital TEL:
            "\u{1F143}\u{1F134}\u{1F13B}:18005551234", // squared TEL:
            "\u{1F163}\u{1F154}\u{1F15B}:18005551234", // negative circled TEL:
            "\u{1F183}\u{1F174}\u{1F17B}:18005551234", // negative squared TEL:
            // Latin ligatures
            "\u{FB01}le:///etc/passwd",
            "\u{FB00}tp://evil.example",
            "\u{FB05}p://evil.example",
            // Latin Extended-A / Extended-B / Latin Extended Additional
            "\u{0165}\u{011B}\u{013E}:18005551234", // ťěľ:18005551234
            "t\u{1EB9}l:18005551234",               // tẹl:18005551234
            "\u{1E6D}\u{1EB9}\u{0142}:18005551234", // ṭẹł:18005551234
            // Expanded messaging / VoIP / deep-link URI schemes
            "whatsapp://send?phone=18005551234",
            "tg://resolve?domain=scammer",
            "telegram://msg?text=hi",
            "skype:scammer?call",
            "sip:scammer@evil.com",
            "sips:scammer@evil.com",
            "viber://chat?number=18005551234",
            "sgnl://signal.me/#p/+18005551234",
            "signal://u/123",
            "facetime-video:scammer@example.com",
            "weixin://dl/chat",
            "wechat://dl/chat",
            "line://ti/p/@scam",
            "geo:37.7749,-122.4194",
            "content://contacts/people",
            "about:blank",
            "blob:https://evil.example/id",
            "fb-messenger://user/123",
            "zoommtg://zoom.us/join?confno=123",
            "discord://invite/scam",
            "slack://open",
            "ftp://evil.example/payload",
            "sftp://evil.example/payload",
            "webcal://evil.example/cal.ics",
            "upi://pay?pa=scammer@bank",
            "solana:pay?recipient=scam",
            "phantom://browse/evil.example",
            "itms://itunes.apple.com/app/id1",
            "itms-apps://apps.apple.com/app/id1",
            "itms-services://?action=download-manifest",
            // Arbitrary custom deep-link schemes
            "customapp://steal",
            "my-app.v2+test://open",
            "c u s t o m a p p : / / steal",
            // Protocol-relative URLs
            "//evil.example/steal",
            "  \u{200B}//evil.example/steal",
            "visit //evil.example/steal now",
            "%2F%2Fevil.example/steal",
            "%2f\u{200B}%2fevil.example/steal",
            "\u{FF0F}\u{FF0F}evil.example/steal",
            "//\u{1D41E}vil.example/steal",
            "//127.0.0.1/steal",
            // T5-I3-01: embedded protocol-relative URLs after =, (, ", etc.
            "url=//evil.example/steal",
            "href=//evil.example/steal",
            "href=\"//evil.example/steal\"",
            "[click](//evil.example/steal)",
            "[click](//evil.example/steal \"x\")",
            "redirect=//evil.example",
        ];

        let mut dispatch_act = SwlAction::AppendRecord {
            id: "append_entry".to_string(),
            collection: "eob_entries".to_string(),
            fields: vec!["sender".to_string(), "details".to_string()],
        };
        if let SwlAction::AppendRecord { fields, .. } = &mut dispatch_act {
            assert_eq!(fields.len(), 2);
        }

        for vec_str in bypass_vectors {
            assert!(
                matches!(
                    validate_elder_shield_action(Some(vec_str), vec_str),
                    Err(MedicalTemplateError::HalFirewallBlocked { .. })
                ),
                "validate_elder_shield_action must block {vec_str:?}"
            );
            assert!(
                matches!(
                    scan_elder_artifact_payload(
                        Some("Medicare EOB #100"),
                        None,
                        None,
                        None,
                        Some(vec_str),
                    ),
                    Err(MedicalTemplateError::HalFirewallBlocked { .. })
                ),
                "scan_elder_artifact_payload must block {vec_str:?}"
            );
            let mut inputs = BTreeMap::new();
            inputs.insert("sender".to_string(), json!(vec_str));
            inputs.insert("details".to_string(), json!("Test"));
            assert!(
                matches!(
                    validate_elder_shield_dispatch(&dispatch_act, &inputs),
                    Err(MedicalTemplateError::HalFirewallBlocked { .. })
                ),
                "validate_elder_shield_dispatch must block {vec_str:?}"
            );
        }

        // Benign prose and non-scheme patterns must NOT be falsely blocked.
        for benign in [
            "yes / / no",
            "yes // no",
            "// comment only",
            "2026/12/07",
            "123://abc",
            "a://b",
            "Balance=0 // verified",
            "a=b/c",
            "Medicare EOB Statement #4412",
            "Total Billed $120",
        ] {
            assert!(
                validate_elder_shield_action(None, benign).is_ok(),
                "benign text must not be blocked: {benign:?}"
            );
        }

        let tmp = TestVaultDir::new("t5_i2_01_hal");
        let dir_c = CString::new(tmp.path().to_str().unwrap()).unwrap();
        let raw_key = [0xE5u8; 32];
        let handle = unsafe { sw_mobile_init(dir_c.as_ptr(), raw_key.as_ptr(), raw_key.len(), 0) };
        assert!(!handle.is_null());

        let elder_prompt = CString::new("elder_eob_scam_shield").unwrap();
        let built = take_ffi_json(unsafe {
            sw_mobile_build_or_edit_micro_app(
                handle,
                elder_prompt.as_ptr(),
                ptr::null(),
                ptr::null(),
                None,
                ptr::null_mut(),
            )
        });
        assert_eq!(built["ok"], true);
        let elder_id = CString::new("elder_eob_scam_shield").unwrap();

        for vec_str in bypass_vectors {
            let act_json = CString::new(
                json!({
                    "action_id": "append_entry",
                    "inputs": {"sender": vec_str, "summary": "Test"}
                })
                .to_string(),
            )
            .unwrap();
            let disp = take_ffi_json(unsafe {
                sw_mobile_dispatch_action(handle, elder_id.as_ptr(), act_json.as_ptr())
            });
            assert_eq!(disp["ok"], false, "dispatch_action must block {vec_str:?}");
            assert_eq!(disp["error_code"], "hal_firewall_blocked");

            let math_json = CString::new(
                json!({
                    "op": "elder_shield_assess",
                    "ocr_text": "Medicare EOB #100",
                    "action_or_uri": vec_str
                })
                .to_string(),
            )
            .unwrap();
            let math_resp =
                take_ffi_json(unsafe { sw_mobile_clinical_math_json(handle, math_json.as_ptr()) });
            assert_eq!(
                math_resp["ok"], false,
                "elder_shield_assess must block {vec_str:?}"
            );
            assert_eq!(math_resp["error_code"], "hal_firewall_blocked");
        }

        // Benign dispatch via C-ABI succeeds.
        let ok_act = CString::new(
            json!({
                "action_id": "append_entry",
                "inputs": {"sender": "Medicare EOB Statement #4412", "summary": "yes / / no"}
            })
            .to_string(),
        )
        .unwrap();
        let ok_disp = take_ffi_json(unsafe {
            sw_mobile_dispatch_action(handle, elder_id.as_ptr(), ok_act.as_ptr())
        });
        assert_eq!(ok_disp["ok"], true, "benign dispatch failed: {ok_disp}");

        unsafe { sw_mobile_destroy(handle) };
    }

    #[test]
    fn tier5_i4_01_burnable_confidant_pipeline_and_exports_never_persist_in_scm() {
        use crate::workspace_scm::WorkspaceScm;

        let tmp = TestVaultDir::new("t5_i4_01_pipeline");
        let vault = EncryptedVault::open_with_zeroizing_key(
            tmp.path(),
            EncryptedVault::generate_device_key(),
        )
        .unwrap();

        // Pre-create a workspace with a benign committed file so rollback("HEAD") is exercisable.
        let scm = WorkspaceScm::new(&vault);
        scm.create_workspace("ws_bc_pipe", Some("Pre-existing workspace"))
            .unwrap();
        scm.write_utf8_file("ws_bc_pipe", "notes/baseline.txt", "baseline_safe")
            .unwrap();
        let baseline_commit = scm.commit("ws_bc_pipe", "baseline").unwrap();
        assert_eq!(baseline_commit.micro_app_checkpoint_count, 0);

        let mut policy = PeripheralPolicyEngine::new();
        let service_map = DeviceServiceMap {
            device_id: "host-test".to_string(),
            device_model: Some("Pixel 11 Pro".to_string()),
            platform: "android".to_string(),
            os_version: "Android 17 (API 37)".to_string(),
            total_ram_mb: 12_288,
            screen_width_px: 1080,
            screen_height_px: 2400,
            density_dpi: 420,
            interfaces: Vec::new(),
            seeker_specific: Vec::new(),
        };

        let mut inputs = BTreeMap::new();
        inputs.insert(
            "thought_note".to_string(),
            json!("PIPELINE_BURNABLE_CANARY_888"),
        );

        // Case 2: Even with ephemeral_burn = false, BurnableConfidant MUST NOT write workspace FS,
        // MUST NOT link into WorkspaceScm, and MUST NOT create an SCM commit/checkpoint.
        let step = run_medical_micro_app_pipeline_step(
            &vault,
            &mut policy,
            &service_map,
            &ClinicalTierProbeInput {
                platform: "android".to_string(),
                total_ram_mb: 12_288,
                available_ram_mb: Some(6_400),
                jetsam_available_ram_mb: None,
                ram_available_measured: true,
                thermal_state: ThermalState::Nominal,
                thermal_measured: true,
                requires_multimodal: false,
                template_id: Some(MedicalTemplateId::BurnableConfidant),
                context_len: None,
            },
            MedicalTemplateId::BurnableConfidant,
            "Open a burnable confidant quiet room",
            Some(ActionDispatchRequest {
                action_id: "hold_ephemeral_turn".to_string(),
                inputs,
                search_query: None,
                active_tab: None,
            }),
            "ws_bc_pipe",
            false,
            1_200,
            true,
            PrivacyMode::SovereignDeviceOnly,
        )
        .expect("pipeline step succeeds without SCM persistence");

        assert!(
            step.workspace_commit.is_none(),
            "BurnableConfidant must never produce a workspace_commit even when ephemeral_burn=false"
        );
        assert_eq!(
            step.rendered_state
                .state_values
                .get("ephemeral_note")
                .and_then(Value::as_str),
            Some("PIPELINE_BURNABLE_CANARY_888")
        );

        // Verify workspace has zero burnable_confidant files, zero linked apps, and only baseline commit.
        let ws_files = scm.list_files("ws_bc_pipe").unwrap();
        assert_eq!(ws_files.len(), 1);
        assert_eq!(ws_files[0].path, "notes/baseline.txt");
        let ws_list = scm.list_workspaces().unwrap();
        assert!(ws_list.workspaces[0].linked_app_ids.is_empty());
        let ws_log = scm.log("ws_bc_pipe").unwrap();
        assert_eq!(ws_log.len(), 1);
        assert!(ws_log[0].checkpointed_apps.is_empty());

        // Also trigger distill_two_bullets export to create <vault_dir>/exports/burnable_confidant/
        let export_res = execute_action_with_peripherals(
            &vault,
            &step.bundle,
            &ActionDispatchRequest {
                action_id: "distill_two_bullets".to_string(),
                inputs: BTreeMap::new(),
                search_query: None,
                active_tab: None,
            },
            Some(&mut policy),
            1_250,
            true,
            PrivacyMode::SovereignDeviceOnly,
        )
        .expect("export action succeeds");
        let export_path = export_res.export_path.expect("export path created");
        assert!(Path::new(&export_path).exists());
        let bc_export_dir = tmp.path().join("exports").join("burnable_confidant");
        assert!(bc_export_dir.exists());

        // Burn and verify both data.enc and <vault_dir>/exports/burnable_confidant/ are wiped.
        let mut neural = MobileNeuralRuntime::new(PrivacyMode::SovereignDeviceOnly);
        let mut ephemeral = EphemeralHealthSession::default();
        let mut tracker = BurnableSessionTracker::default();
        let burn_receipt =
            execute_confidant_burn(Some(&vault), &mut neural, &mut ephemeral, &mut tracker)
                .expect("burn succeeds");
        assert!(burn_receipt.burned);
        assert!(burn_receipt.scratch_records_wiped >= 2);
        assert!(!bc_export_dir.exists());
        assert!(!Path::new(&export_path).exists());

        // Rollback must not resurrect any burnable_confidant data.
        let rb = scm
            .rollback("ws_bc_pipe", "HEAD")
            .expect("rollback succeeds");
        assert_eq!(rb.restored_app_count, 0);
        let post_data = vault.load_data("burnable_confidant").unwrap();
        assert!(post_data.kv.is_empty());
        assert!(post_data.records.is_empty());
    }

    #[test]
    fn clinical_tier1_fallbacks_always_select_turboquant_k3v2_never_q8_0() {
        let cases = [
            // 1. Unknown/invalid platform fail-closed fallback
            ClinicalTierProbeInput {
                platform: "watchos_unknown".to_string(),
                total_ram_mb: 12_288,
                available_ram_mb: Some(6_400),
                jetsam_available_ram_mb: None,
                ram_available_measured: true,
                thermal_state: ThermalState::Nominal,
                thermal_measured: true,
                requires_multimodal: false,
                template_id: None,
                context_len: None,
            },
            // 2. ios_simulator fail-closed fallback
            ClinicalTierProbeInput {
                platform: "ios_simulator".to_string(),
                total_ram_mb: 65_536,
                available_ram_mb: Some(32_000),
                jetsam_available_ram_mb: None,
                ram_available_measured: true,
                thermal_state: ThermalState::Nominal,
                thermal_measured: true,
                requires_multimodal: false,
                template_id: None,
                context_len: None,
            },
            // 3. ThermalState::Critical fail-closed fallback
            ClinicalTierProbeInput {
                platform: "android".to_string(),
                total_ram_mb: 12_288,
                available_ram_mb: Some(6_400),
                jetsam_available_ram_mb: None,
                ram_available_measured: true,
                thermal_state: ThermalState::Critical,
                thermal_measured: true,
                requires_multimodal: false,
                template_id: None,
                context_len: None,
            },
            // 4. 4 GB constrained device Tier-1 router fallback (below line 4320)
            ClinicalTierProbeInput {
                platform: "android".to_string(),
                total_ram_mb: 4_096,
                available_ram_mb: Some(1_200),
                jetsam_available_ram_mb: None,
                ram_available_measured: true,
                thermal_state: ThermalState::Nominal,
                thermal_measured: true,
                requires_multimodal: false,
                template_id: None,
                context_len: None,
            },
            // 5. Unmeasured RAM/thermal device Tier-1 router fallback (below line 4320)
            ClinicalTierProbeInput {
                platform: "ios".to_string(),
                total_ram_mb: 8_192,
                available_ram_mb: None,
                jetsam_available_ram_mb: None,
                ram_available_measured: false,
                thermal_state: ThermalState::Nominal,
                thermal_measured: false,
                requires_multimodal: false,
                template_id: None,
                context_len: None,
            },
        ];

        for (idx, probe) in cases.iter().enumerate() {
            let sel = select_clinical_model_tier(probe);
            assert_eq!(
                sel.model_tier,
                ModelTier::Tier1RouterOnly,
                "case {idx} must route to Tier1RouterOnly: {sel:?}"
            );
            assert!(sel.fallback_to_4gb_tier, "case {idx}: {sel:?}");
            assert_eq!(
                sel.kv_precision, "TurboQuantK3V2",
                "case {idx} Tier-1 clinical fallback must report TurboQuantK3V2, never Q8_0: {sel:?}"
            );
        }
    }
}
