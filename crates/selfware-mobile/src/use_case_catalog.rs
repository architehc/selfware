//! Sovereign Mobile Vertical Use-Case Blueprints & Hardware-Adaptive Recommender.
//!
//! Expands Selfware Mobile beyond the 10 stock default-app scaffolds and 6 clinical
//! medical templates with **12 rich, domain-specialized, strictly-offline (`0 B` egress)
//! personal & field Micro-App blueprints**:
//!
//! 1. `sovereign_crm_pipeline` — Offline CRM & Field Sales Deal Pipeline (HubSpot airlock)
//! 2. `vehicle_maintenance_log` — Vehicle Mileage, Fuel Economy & Service Logbook
//! 3. `baby_care_handoff` — Newborn Feeding, Diaper & Nap Caregiver Shift Handoff
//! 4. `pet_health_vault` — Pet Weight Trend, Feeding & Vet Vaccination Vault
//! 5. `espresso_craft_lab` — Coffee / Espresso Dial-In & Extraction Timer Lab
//! 6. `plant_garden_care` — Indoor Plant, Greenhouse & Homestead Care Tracker
//! 7. `home_asset_warranty` — Home Inventory, Appliance Serial & Insurance Vault
//! 8. `travel_offline_kit` — Zero-Cloud Travel Itinerary, Packing & Expense Kit
//! 9. `reading_knowledge_vault` — Book Reading Timer, Progress & Quote Highlights Vault
//! 10. `sleep_caffeine_coach` — Sleep Hygiene, Caffeine Cutoff & BLE HRV Recovery Coach
//! 11. `hydration_electrolyte_coach` — Daily Water & Electrolyte Goal Coach
//! 12. `freelance_time_invoice` — Freelance Client Time, Billable Rate & Offline Invoice Log
//!
//! Every blueprint passes [`validate_micro_app_bundle`] under [`PrivacyMode::SovereignDeviceOnly`],
//! uses Selfware's 25 native 120 Hz widgets and 10 strictly local SWL actions, adapts
//! peripheral references cleanly to the host device inventory (e.g. substituting `camera_optical`
//! on iPads lacking `nfc_ndef`), and is directly reachable via `voice_router::synthesize_micro_app`.

use serde::{Deserialize, Serialize};

use crate::app_archetype_catalog::{solve_universal_aa_accent, OklchColor};
use crate::layout::{AppLayoutTemplate, ResponsiveColumns};
use crate::micro_app::{
    validate_micro_app_bundle, AmbientCurveBackdrop, CurvePolarity, ExportFormat, GuardrailCheck,
    GuardrailRule, MicroAppBundle, SummaryOp, SwlAction, SwlMobileWorkflow, SwlTrigger, TabItem,
    TableColumn, UiNode,
};
use crate::peripherals::{DevicePeripheralInventory, InterfaceAvailability, PeripheralInterface};
use crate::privacy::PrivacyMode;
use crate::voice_router::{MobileDeviceProfile, MOBILE_KV_PRECISION};

/// Closed enum of the 12 built-in sovereign vertical use-case blueprints.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UseCaseBlueprintId {
    /// Offline CRM & Field Sales Deal Pipeline (HubSpot-compatible CSV/JSON airlock).
    SovereignCrmPipeline,
    /// Vehicle Mileage, Fuel Economy & Service Schedule Logbook.
    VehicleMaintenanceLog,
    /// Newborn / Baby Feeding, Diaper & Nap Caregiver Shift Handoff.
    BabyCareHandoff,
    /// Pet Feeding, Weight Trend & Vet Vaccination Vault.
    PetHealthVault,
    /// Coffee / Espresso / Culinary Dial-In & Extraction Timer Lab.
    EspressoCraftLab,
    /// Indoor Plant, Greenhouse & Homestead Watering/Moisture Care.
    PlantGardenCare,
    /// Home Asset Inventory, Serial Numbers & Warranty Insurance Vault.
    HomeAssetWarranty,
    /// Zero-Cloud Travel Itinerary, Packing Checklist & Offline Budget.
    TravelOfflineKit,
    /// Book Reading Timer, Page Progress & Quote Highlights Vault.
    ReadingKnowledgeVault,
    /// Sleep Quality, Caffeine Cutoff & Optional BLE HRV Recovery Coach.
    SleepCaffeineCoach,
    /// Daily Hydration & Electrolyte Goal Coach with Quick-Tap Logging.
    HydrationElectrolyteCoach,
    /// Freelance Client Time Tracker, Billable Hours & Local Invoice Export.
    FreelanceTimeInvoice,
}

impl UseCaseBlueprintId {
    /// All 12 built-in vertical use-case blueprints in canonical catalog order.
    pub const ALL: &'static [Self; 12] = &[
        Self::SovereignCrmPipeline,
        Self::VehicleMaintenanceLog,
        Self::BabyCareHandoff,
        Self::PetHealthVault,
        Self::EspressoCraftLab,
        Self::PlantGardenCare,
        Self::HomeAssetWarranty,
        Self::TravelOfflineKit,
        Self::ReadingKnowledgeVault,
        Self::SleepCaffeineCoach,
        Self::HydrationElectrolyteCoach,
        Self::FreelanceTimeInvoice,
    ];

    /// Stable wire `app_id` (`^[a-z0-9_-]{1,48}$`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SovereignCrmPipeline => "sovereign_crm_pipeline",
            Self::VehicleMaintenanceLog => "vehicle_maintenance_log",
            Self::BabyCareHandoff => "baby_care_handoff",
            Self::PetHealthVault => "pet_health_vault",
            Self::EspressoCraftLab => "espresso_craft_lab",
            Self::PlantGardenCare => "plant_garden_care",
            Self::HomeAssetWarranty => "home_asset_warranty",
            Self::TravelOfflineKit => "travel_offline_kit",
            Self::ReadingKnowledgeVault => "reading_knowledge_vault",
            Self::SleepCaffeineCoach => "sleep_caffeine_coach",
            Self::HydrationElectrolyteCoach => "hydration_electrolyte_coach",
            Self::FreelanceTimeInvoice => "freelance_time_invoice",
        }
    }

    /// Resolve a blueprint ID string or short alias.
    pub fn from_str_id(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "sovereign_crm_pipeline" | "crm" | "hubspot_crm" | "deal_pipeline" => {
                Some(Self::SovereignCrmPipeline)
            }
            "vehicle_maintenance_log" | "vehicle" | "car_log" | "mileage" => {
                Some(Self::VehicleMaintenanceLog)
            }
            "baby_care_handoff" | "baby" | "newborn" => Some(Self::BabyCareHandoff),
            "pet_health_vault" | "pet" | "vet" => Some(Self::PetHealthVault),
            "espresso_craft_lab" | "espresso" | "coffee" => Some(Self::EspressoCraftLab),
            "plant_garden_care" | "plant" | "garden" | "greenhouse" => Some(Self::PlantGardenCare),
            "home_asset_warranty" | "home_assets" | "warranty" => Some(Self::HomeAssetWarranty),
            "travel_offline_kit" | "travel" | "packing" => Some(Self::TravelOfflineKit),
            "reading_knowledge_vault" | "reading" | "books" => Some(Self::ReadingKnowledgeVault),
            "sleep_caffeine_coach" | "sleep" | "caffeine" => Some(Self::SleepCaffeineCoach),
            "hydration_electrolyte_coach" | "hydration" | "water" => {
                Some(Self::HydrationElectrolyteCoach)
            }
            "freelance_time_invoice" | "freelance" | "invoice" | "billable" => {
                Some(Self::FreelanceTimeInvoice)
            }
            _ => None,
        }
    }

    /// High-level vertical category label.
    pub const fn category(self) -> &'static str {
        match self {
            Self::SovereignCrmPipeline | Self::FreelanceTimeInvoice => "work_and_crm",
            Self::VehicleMaintenanceLog | Self::HomeAssetWarranty => "assets_and_home",
            Self::BabyCareHandoff | Self::PetHealthVault => "family_and_care",
            Self::EspressoCraftLab | Self::PlantGardenCare => "craft_and_field",
            Self::TravelOfflineKit | Self::ReadingKnowledgeVault => "travel_and_knowledge",
            Self::SleepCaffeineCoach | Self::HydrationElectrolyteCoach => "wellness_and_energy",
        }
    }

    /// Example single-sentence voice command that creates this Micro-App on-device.
    pub const fn sample_voice_prompt(self) -> &'static str {
        match self {
            Self::SovereignCrmPipeline => {
                "Create an offline CRM deal pipeline and field sales call brief with voice recap and CSV export"
            }
            Self::VehicleMaintenanceLog => {
                "Build a local vehicle fuel mileage, MPG, and oil-change maintenance logbook"
            }
            Self::BabyCareHandoff => {
                "Create an offline baby feeding, bottle, diaper, and nap tracker for parents"
            }
            Self::PetHealthVault => {
                "Build a private pet feeding, weight trend, and vet vaccination schedule vault"
            }
            Self::EspressoCraftLab => {
                "Create an offline espresso shot dial-in tracker with grind, dose, yield, and extraction timer"
            }
            Self::PlantGardenCare => {
                "Build an indoor plant watering, soil moisture, and greenhouse check-in tracker"
            }
            Self::HomeAssetWarranty => {
                "Create a private home inventory, appliance serial number, and warranty vault"
            }
            Self::TravelOfflineKit => {
                "Build a zero-cloud travel itinerary, packing checklist, and offline trip budget kit"
            }
            Self::ReadingKnowledgeVault => {
                "Create an offline book reading timer, page progress, and quote highlights vault"
            }
            Self::SleepCaffeineCoach => {
                "Build a private sleep quality, caffeine cutoff, and morning recovery coach"
            }
            Self::HydrationElectrolyteCoach => {
                "Create an offline daily water intake and electrolyte hydration goal tracker"
            }
            Self::FreelanceTimeInvoice => {
                "Build an offline freelance client time tracker, billable hours, and CSV invoice log"
            }
        }
    }

    /// Optional hardware peripherals enhanced by this blueprint (gracefully optional).
    pub const fn optional_peripherals(self) -> &'static [&'static str] {
        match self {
            Self::SovereignCrmPipeline => &["audio_mic", "camera_optical"],
            Self::VehicleMaintenanceLog => &["local_gnss", "camera_optical"],
            Self::BabyCareHandoff => &["audio_speaker", "haptics"],
            Self::PetHealthVault => &["camera_optical", "nfc_ndef"],
            Self::EspressoCraftLab => &["haptics", "ble_gatt"],
            Self::PlantGardenCare => &["camera_optical", "environment_sensors"],
            Self::HomeAssetWarranty => &["camera_optical", "biometric_hsm"],
            Self::TravelOfflineKit => &["local_gnss", "biometric_hsm"],
            Self::ReadingKnowledgeVault => &["audio_mic", "camera_optical"],
            Self::SleepCaffeineCoach => &["ble_gatt", "audio_speaker"],
            Self::HydrationElectrolyteCoach => &["haptics", "audio_speaker"],
            Self::FreelanceTimeInvoice => &["audio_mic", "biometric_hsm"],
        }
    }
}

/// Metadata & validated starting bundle for one vertical use-case blueprint.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UseCaseBlueprintSpec {
    /// Stable blueprint `app_id`.
    pub blueprint_id: String,
    /// Human-readable app title.
    pub title: String,
    /// Vertical category (`work_and_crm`, `assets_and_home`, `family_and_care`, etc.).
    pub category: String,
    /// Concise value proposition.
    pub summary: String,
    /// Single-sentence natural-language voice prompt triggering this blueprint.
    pub sample_voice_prompt: String,
    /// Optional phone hardware interfaces leveraged locally.
    pub optional_peripherals: Vec<String>,
    /// Layout preset.
    pub layout_template: AppLayoutTemplate,
    /// Accent hex color (`#RRGGBB`).
    pub accent_hex: String,
    /// Validated strictly-offline starting [`MicroAppBundle`].
    pub bundle: MicroAppBundle,
}

/// Hardware-adapted recommendation entry scored against a live device profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UseCaseRecommendation {
    /// Blueprint `app_id`.
    pub blueprint_id: String,
    /// Display title.
    pub title: String,
    /// Vertical category.
    pub category: String,
    /// Fit score `0..=100` incorporating hardware peripheral readiness & RAM tier.
    pub fit_score: u8,
    /// Ready local hardware interfaces matched on this device.
    pub matched_peripherals: Vec<String>,
    /// Automatic hardware substitutions applied for absent sensors (e.g. `nfc_ndef -> camera_optical`).
    pub hardware_substitutions: Vec<String>,
    /// Sample single-sentence voice command to instantiate this app immediately.
    pub sample_voice_prompt: String,
}

/// Return all 12 built-in vertical use-case blueprints with validated starting bundles.
pub fn list_use_case_blueprints(model_id: &str) -> Vec<UseCaseBlueprintSpec> {
    UseCaseBlueprintId::ALL
        .iter()
        .map(|&id| {
            let bundle = build_use_case_bundle(id, model_id);
            UseCaseBlueprintSpec {
                blueprint_id: id.as_str().to_string(),
                title: bundle.title.clone(),
                category: id.category().to_string(),
                summary: bundle.description.clone(),
                sample_voice_prompt: id.sample_voice_prompt().to_string(),
                optional_peripherals: id
                    .optional_peripherals()
                    .iter()
                    .map(|s| (*s).to_string())
                    .collect(),
                layout_template: bundle
                    .layout_template
                    .unwrap_or(AppLayoutTemplate::TrackerLog),
                accent_hex: bundle
                    .accent_hex
                    .clone()
                    .unwrap_or_else(|| "#0F766E".to_string()),
                bundle,
            }
        })
        .collect()
}

/// Score and recommend all 12 vertical use-case blueprints against the host device's
/// RAM headroom and live peripheral inventory (sorted descending by `fit_score`).
pub fn recommend_use_cases_for_device(
    device: &MobileDeviceProfile,
    inventory: Option<&DevicePeripheralInventory>,
) -> Vec<UseCaseRecommendation> {
    let is_available = |wire: &str| -> bool {
        let Some(inv) = inventory else {
            // Without an explicit OS inventory, assume standard phone interfaces except USB-OTG on iOS.
            if wire == "usb_host" && device.has_metal {
                return false;
            }
            return true;
        };
        let Some(iface) = PeripheralInterface::from_wire(wire) else {
            return false;
        };
        inv.interfaces.iter().any(|st| {
            st.interface == iface
                && matches!(
                    st.availability,
                    InterfaceAvailability::Available | InterfaceAvailability::PermissionRequired
                )
        })
    };

    let mut recs: Vec<UseCaseRecommendation> = UseCaseBlueprintId::ALL
        .iter()
        .map(|&id| {
            let bundle = build_use_case_bundle(id, "selfware-use-case-catalog");
            let mut matched = Vec::new();
            let mut subs = Vec::new();
            for &iface in id.optional_peripherals() {
                if is_available(iface) {
                    matched.push(iface.to_string());
                } else if iface == "nfc_ndef" && is_available("camera_optical") {
                    subs.push("nfc_ndef -> camera_optical (QR fallback)".to_string());
                } else if iface == "haptics" && is_available("audio_speaker") {
                    subs.push("haptics -> audio_speaker (chime/toast fallback)".to_string());
                } else if iface == "usb_host" && is_available("ble_gatt") {
                    subs.push("usb_host -> ble_gatt (wireless bridge fallback)".to_string());
                }
            }
            // All 12 blueprints run purely on-device even on 3 GB floor devices (0 B cloud egress).
            let base_score: u8 = if device.total_ram_mb >= 6_144 { 92 } else { 88 };
            let bonus = (matched.len() as u8).saturating_mul(4).min(8);
            let penalty = (subs.len() as u8).saturating_mul(2).min(6);
            let fit_score = base_score
                .saturating_add(bonus)
                .saturating_sub(penalty)
                .min(100);
            UseCaseRecommendation {
                blueprint_id: id.as_str().to_string(),
                title: bundle.title,
                category: id.category().to_string(),
                fit_score,
                matched_peripherals: matched,
                hardware_substitutions: subs,
                sample_voice_prompt: id.sample_voice_prompt().to_string(),
            }
        })
        .collect();

    recs.sort_by(|a, b| {
        b.fit_score
            .cmp(&a.fit_score)
            .then_with(|| a.blueprint_id.cmp(&b.blueprint_id))
    });
    recs
}

/// Match a natural-language user prompt to one of the 12 domain-specialized vertical
/// use-case blueprints (returning `None` for unrelated prompts so existing symptom,
/// budget, fasting, habit, workout, and journal builders continue handling them).
pub fn match_use_case_blueprint_id(prompt: &str) -> Option<UseCaseBlueprintId> {
    let lower = prompt.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }

    if let Some(exact) = UseCaseBlueprintId::from_str_id(&lower) {
        return Some(exact);
    }

    let has = |terms: &[&str]| terms.iter().any(|t| lower.contains(t));

    if has(&[
        "crm",
        "hubspot",
        "deal pipeline",
        "sales pipeline",
        "field sales",
        "sales call",
        "prospect",
        "lead tracker",
    ]) {
        return Some(UseCaseBlueprintId::SovereignCrmPipeline);
    }
    if has(&[
        "vehicle",
        "mileage",
        "odometer",
        "fuel economy",
        "mpg",
        "oil change",
        "oil-change",
        "car maintenance",
        "auto service",
    ]) {
        return Some(UseCaseBlueprintId::VehicleMaintenanceLog);
    }
    if has(&[
        "baby",
        "newborn",
        "diaper",
        "breastfeed",
        "bottle feed",
        "toddler nap",
        "infant",
    ]) {
        return Some(UseCaseBlueprintId::BabyCareHandoff);
    }
    if has(&[
        "pet ", "pets", "puppy", "dog ", "cat ", "vet ", "veterin", "flea ", "kennel",
    ]) {
        return Some(UseCaseBlueprintId::PetHealthVault);
    }
    if has(&[
        "espresso",
        "coffee",
        "dial-in",
        "dial in",
        "pour-over",
        "pour over",
        "barista",
        "roast",
        "sourdough",
        "tea steep",
        "steeping",
    ]) {
        return Some(UseCaseBlueprintId::EspressoCraftLab);
    }
    if has(&[
        "plant",
        "garden",
        "greenhouse",
        "soil moisture",
        "seedling",
        "watering",
        "apiary",
        "beekeeping",
        "hive",
    ]) {
        return Some(UseCaseBlueprintId::PlantGardenCare);
    }
    if has(&[
        "warranty",
        "home inventory",
        "home asset",
        "appliance",
        "serial number",
        "insurance vault",
    ]) {
        return Some(UseCaseBlueprintId::HomeAssetWarranty);
    }
    if has(&[
        "travel",
        "itinerary",
        "packing list",
        "packing checklist",
        "flight",
        "passport",
        "trip ",
    ]) {
        return Some(UseCaseBlueprintId::TravelOfflineKit);
    }
    if has(&[
        "reading",
        "book ",
        "books",
        "audiobook",
        "book notes",
        "quote highlights",
        "library log",
    ]) {
        return Some(UseCaseBlueprintId::ReadingKnowledgeVault);
    }
    if has(&[
        "sleep",
        "caffeine",
        "insomnia",
        "bedtime",
        "hrv",
        "circadian",
    ]) {
        return Some(UseCaseBlueprintId::SleepCaffeineCoach);
    }
    if has(&[
        "hydration",
        "water intake",
        "drink water",
        "electrolyte",
        "daily water",
    ]) {
        return Some(UseCaseBlueprintId::HydrationElectrolyteCoach);
    }
    if has(&[
        "freelance",
        "billable",
        "invoice",
        "client hours",
        "timesheet",
        "time tracking",
        "consulting hours",
    ]) {
        return Some(UseCaseBlueprintId::FreelanceTimeInvoice);
    }

    None
}

/// Match `prompt` to one of the 12 built-in vertical use-case blueprints and build its
/// validated strictly-offline [`MicroAppBundle`].
pub fn match_and_build_use_case_blueprint(prompt: &str, model_id: &str) -> Option<MicroAppBundle> {
    let id = match_use_case_blueprint_id(prompt)?;
    Some(build_use_case_bundle(id, model_id))
}

/// Build the validated strictly-offline [`MicroAppBundle`] for a specific [`UseCaseBlueprintId`].
pub fn build_use_case_bundle(id: UseCaseBlueprintId, model_id: &str) -> MicroAppBundle {
    let bundle = match id {
        UseCaseBlueprintId::SovereignCrmPipeline => build_sovereign_crm_pipeline(model_id),
        UseCaseBlueprintId::VehicleMaintenanceLog => build_vehicle_maintenance_log(model_id),
        UseCaseBlueprintId::BabyCareHandoff => build_baby_care_handoff(model_id),
        UseCaseBlueprintId::PetHealthVault => build_pet_health_vault(model_id),
        UseCaseBlueprintId::EspressoCraftLab => build_espresso_craft_lab(model_id),
        UseCaseBlueprintId::PlantGardenCare => build_plant_garden_care(model_id),
        UseCaseBlueprintId::HomeAssetWarranty => build_home_asset_warranty(model_id),
        UseCaseBlueprintId::TravelOfflineKit => build_travel_offline_kit(model_id),
        UseCaseBlueprintId::ReadingKnowledgeVault => build_reading_knowledge_vault(model_id),
        UseCaseBlueprintId::SleepCaffeineCoach => build_sleep_caffeine_coach(model_id),
        UseCaseBlueprintId::HydrationElectrolyteCoach => build_hydration_coach(model_id),
        UseCaseBlueprintId::FreelanceTimeInvoice => build_freelance_time_invoice(model_id),
    };
    debug_assert!(
        validate_micro_app_bundle(&bundle, PrivacyMode::SovereignDeviceOnly).is_ok(),
        "use-case blueprint '{}' failed SovereignDeviceOnly validation",
        id.as_str()
    );
    bundle
}

/// Adapt any peripheral `InvokePeripheral` action in a blueprint bundle when the host
/// device lacks `nfc_ndef` (swaps to `camera_optical` QR scan) or `usb_host` (swaps to
/// `ble_gatt` bridge), preserving 100% validation compliance.
pub fn adapt_blueprint_for_inventory(
    bundle: &mut MicroAppBundle,
    inventory: &DevicePeripheralInventory,
) -> Vec<String> {
    let has_iface = |target: PeripheralInterface| -> bool {
        inventory.interfaces.iter().any(|st| {
            st.interface == target
                && matches!(
                    st.availability,
                    InterfaceAvailability::Available | InterfaceAvailability::PermissionRequired
                )
        })
    };
    let mut notes = Vec::new();
    for action in &mut bundle.swl_workflow.actions {
        if let SwlAction::InvokePeripheral {
            interface,
            command,
            payload_json,
            ..
        } = action
        {
            if interface == "nfc_ndef" && !has_iface(PeripheralInterface::NfcNdef) {
                *interface = "camera_optical".to_string();
                *command = "camera_scan_barcode_local".to_string();
                *payload_json =
                    "{\"mode\":\"qr_fallback\",\"substituted_from\":\"nfc_ndef\"}".to_string();
                notes.push("Substituted nfc_ndef -> camera_optical QR scan".to_string());
            } else if interface == "usb_host" && !has_iface(PeripheralInterface::UsbHost) {
                *interface = "ble_gatt".to_string();
                *command = "ble_scan".to_string();
                *payload_json = "{\"substituted_from\":\"usb_host\"}".to_string();
                notes.push("Substituted usb_host -> ble_gatt wireless bridge".to_string());
            }
        }
    }
    notes
}

fn airgap_guardrails(prefix: &str) -> Vec<GuardrailRule> {
    vec![
        GuardrailRule {
            id: format!("{prefix}_no_egress"),
            description: "Strict Sovereign Air-Gap: 0 B cloud egress enforced".to_string(),
            check: GuardrailCheck::ForbidNetworkEgress,
        },
        GuardrailRule {
            id: format!("{prefix}_local_only"),
            description: "All records encrypted locally in device AES-256-GCM vault".to_string(),
            check: GuardrailCheck::RequireLocalStorageOnly,
        },
    ]
}

fn cols_two_up() -> ResponsiveColumns {
    ResponsiveColumns {
        compact: 1,
        flagship: 2,
        foldable: 2,
        tablet: 3,
    }
}

fn build_sovereign_crm_pipeline(model_id: &str) -> MicroAppBundle {
    MicroAppBundle {
        id: "sovereign_crm_pipeline".to_string(),
        title: "Sovereign CRM Pipeline".to_string(),
        version: 1,
        description: "Air-gapped field sales CRM, voice call recap logger, and HubSpot-ready CSV deal exporter with 0 B cloud leaks.".to_string(),
        accent_hex: Some("#EA580C".to_string()),
        layout_template: Some(AppLayoutTemplate::DashboardGrid),
        ambient_curve: Some(AmbientCurveBackdrop {
            normalized_points: vec![0.25, 0.38, 0.52, 0.64, 0.78, 0.90],
            polarity: CurvePolarity::Rising,
            intensity: 0.12,
            observed_subject: Some("pipeline_momentum".to_string()),
            window_label: Some("30d".to_string()),
        }),
        swl_workflow: SwlMobileWorkflow {
            name: "sovereign_crm_workflow".to_string(),
            triggers: vec![
                SwlTrigger::VoicePhrase {
                    phrase: "log sales call".to_string(),
                    action_id: "append_deal".to_string(),
                },
                SwlTrigger::ButtonTap {
                    button_id: "btn_export_crm_csv".to_string(),
                    action_id: "export_crm_csv".to_string(),
                },
            ],
            actions: vec![
                SwlAction::AppendRecord {
                    id: "append_deal".to_string(),
                    collection: "deals".to_string(),
                    fields: vec![
                        "account".to_string(),
                        "stage".to_string(),
                        "value_usd".to_string(),
                        "next_step".to_string(),
                    ],
                },
                SwlAction::ComputeSummary {
                    id: "sum_pipeline".to_string(),
                    source_collection: "deals".to_string(),
                    target_metric: "pipeline_usd".to_string(),
                    operation: SummaryOp::Sum,
                },
                SwlAction::ComputeSummary {
                    id: "count_deals".to_string(),
                    source_collection: "deals".to_string(),
                    target_metric: "active_deals".to_string(),
                    operation: SummaryOp::Count,
                },
                SwlAction::ExportLocalFile {
                    id: "export_crm_csv".to_string(),
                    collection: "deals".to_string(),
                    format: ExportFormat::Csv,
                },
                SwlAction::SpeakText {
                    id: "speak_crm_brief".to_string(),
                    template: "Pipeline stands at {{pipeline_usd}} dollars across {{active_deals}} offline deals.".to_string(),
                },
            ],
            guardrails: airgap_guardrails("crm"),
        },
        ui_tree: UiNode::VStack {
            id: "crm_root".to_string(),
            spacing: Some(12),
            children: vec![
                UiNode::Grid {
                    id: "crm_kpis".to_string(),
                    columns: Some(cols_two_up()),
                    min_item_width: Some(150.0),
                    spacing: Some(10.0),
                    spans: None,
                    children: vec![
                        UiNode::Metric {
                            id: "met_pipeline_usd".to_string(),
                            label: "Pipeline Value".to_string(),
                            value_key: "pipeline_usd".to_string(),
                            unit: Some("USD".to_string()),
                            trend_key: None,
                        },
                        UiNode::Metric {
                            id: "met_active_deals".to_string(),
                            label: "Active Deals".to_string(),
                            value_key: "active_deals".to_string(),
                            unit: None,
                            trend_key: None,
                        },
                    ],
                },
                UiNode::SearchBar {
                    id: "crm_search".to_string(),
                    placeholder: "Search accounts, stages, or next steps...".to_string(),
                    target_collection: "deals".to_string(),
                    filter_fields: vec!["account".to_string(), "stage".to_string(), "next_step".to_string()],
                },
                UiNode::Card {
                    id: "card_crm_capture".to_string(),
                    title: "Field Call & Deal Capture".to_string(),
                    subtitle: Some("Encrypted local vault · export CSV when ready".to_string()),
                    children: vec![
                        UiNode::Form {
                            id: "frm_deal".to_string(),
                            title: None,
                            submit_action_id: "append_deal".to_string(),
                            children: vec![
                                UiNode::TextInput {
                                    id: "inp_account".to_string(),
                                    field_key: "account".to_string(),
                                    label: "Account / Contact".to_string(),
                                    placeholder: Some("Acme Robotics".to_string()),
                                    multiline: false,
                                },
                                UiNode::SegmentedControl {
                                    id: "seg_stage".to_string(),
                                    label: "Stage".to_string(),
                                    field: "stage".to_string(),
                                    options: vec![
                                        "Discovery".to_string(),
                                        "Proposal".to_string(),
                                        "Negotiation".to_string(),
                                        "Closed Won".to_string(),
                                    ],
                                    selected: Some("Discovery".to_string()),
                                    action_id: None,
                                },
                                UiNode::NumberInput {
                                    id: "num_value".to_string(),
                                    label: "Estimated Value".to_string(),
                                    field: "value_usd".to_string(),
                                    placeholder: Some("15000".to_string()),
                                    min: Some(0.0),
                                    max: Some(10_000_000.0),
                                    step: Some(500.0),
                                    unit: Some("USD".to_string()),
                                },
                                UiNode::TextInput {
                                    id: "inp_next_step".to_string(),
                                    field_key: "next_step".to_string(),
                                    label: "Next Step / Call Recap".to_string(),
                                    placeholder: Some("Send local security spec Friday".to_string()),
                                    multiline: true,
                                },
                            ],
                        },
                        UiNode::HStack {
                            id: "crm_actions_row".to_string(),
                            spacing: Some(8),
                            wrap_on_compact: Some(true),
                            children: vec![
                                UiNode::VoicePromptButton {
                                    id: "vbtn_crm_recap".to_string(),
                                    label: "Voice Call Recap".to_string(),
                                    prompt_hint: Some("Dictate deal update offline".to_string()),
                                    action_id: "append_deal".to_string(),
                                },
                                UiNode::Button {
                                    id: "btn_crm_brief".to_string(),
                                    label: "Speak Brief".to_string(),
                                    action_id: "speak_crm_brief".to_string(),
                                    style: Some("secondary".to_string()),
                                },
                                UiNode::Button {
                                    id: "btn_export_crm_csv".to_string(),
                                    label: "Export CSV".to_string(),
                                    action_id: "export_crm_csv".to_string(),
                                    style: Some("primary".to_string()),
                                },
                            ],
                        },
                    ],
                },
                UiNode::BarChart {
                    id: "chart_crm_deals".to_string(),
                    title: "Deal Values by Account".to_string(),
                    collection: "deals".to_string(),
                    x_field: "account".to_string(),
                    y_field: "value_usd".to_string(),
                    max_bars: 12,
                },
                UiNode::Table {
                    id: "tbl_deals".to_string(),
                    title: Some("Offline Pipeline Ledger".to_string()),
                    collection_key: "deals".to_string(),
                    columns: vec![
                        TableColumn { key: "account".to_string(), label: "Account".to_string() },
                        TableColumn { key: "stage".to_string(), label: "Stage".to_string() },
                        TableColumn { key: "value_usd".to_string(), label: "Value".to_string() },
                    ],
                },
            ],
        },
        created_by_model: model_id.to_string(),
        kv_precision: MOBILE_KV_PRECISION.to_string(),
    }
}

fn build_vehicle_maintenance_log(model_id: &str) -> MicroAppBundle {
    MicroAppBundle {
        id: "vehicle_maintenance_log".to_string(),
        title: "Vehicle & Mileage Log".to_string(),
        version: 1,
        description: "Offline fuel economy, odometer mileage, and scheduled maintenance checklist with tax-ready CSV export.".to_string(),
        accent_hex: Some("#0284C7".to_string()),
        layout_template: Some(AppLayoutTemplate::TrackerLog),
        ambient_curve: None,
        swl_workflow: SwlMobileWorkflow {
            name: "vehicle_log_workflow".to_string(),
            triggers: vec![SwlTrigger::VoicePhrase {
                phrase: "log fill up".to_string(),
                action_id: "log_fuel".to_string(),
            }],
            actions: vec![
                SwlAction::AppendRecord {
                    id: "log_fuel".to_string(),
                    collection: "fillups".to_string(),
                    fields: vec![
                        "odometer".to_string(),
                        "mpg".to_string(),
                        "cost_usd".to_string(),
                        "note".to_string(),
                    ],
                },
                SwlAction::ToggleRecordField {
                    id: "toggle_service".to_string(),
                    collection: "service_items".to_string(),
                    key_field: "item".to_string(),
                    field: "done".to_string(),
                },
                SwlAction::AppendRecord {
                    id: "add_service".to_string(),
                    collection: "service_items".to_string(),
                    fields: vec!["item".to_string(), "done".to_string()],
                },
                SwlAction::ComputeSummary {
                    id: "avg_mpg".to_string(),
                    source_collection: "fillups".to_string(),
                    target_metric: "avg_mpg".to_string(),
                    operation: SummaryOp::Average,
                },
                SwlAction::ExportLocalFile {
                    id: "export_mileage_csv".to_string(),
                    collection: "fillups".to_string(),
                    format: ExportFormat::Csv,
                },
            ],
            guardrails: airgap_guardrails("veh"),
        },
        ui_tree: UiNode::VStack {
            id: "veh_root".to_string(),
            spacing: Some(12),
            children: vec![
                UiNode::Metric {
                    id: "met_avg_mpg".to_string(),
                    label: "Average Economy".to_string(),
                    value_key: "avg_mpg".to_string(),
                    unit: Some("MPG".to_string()),
                    trend_key: None,
                },
                UiNode::Card {
                    id: "card_fuel_entry".to_string(),
                    title: "Log Fuel Fill-Up".to_string(),
                    subtitle: Some("100% local mileage record".to_string()),
                    children: vec![
                        UiNode::Form {
                            id: "frm_fuel".to_string(),
                            title: None,
                            submit_action_id: "log_fuel".to_string(),
                            children: vec![
                                UiNode::NumberInput {
                                    id: "num_odo".to_string(),
                                    label: "Odometer".to_string(),
                                    field: "odometer".to_string(),
                                    placeholder: Some("42150".to_string()),
                                    min: Some(0.0),
                                    max: Some(999_999.0),
                                    step: Some(1.0),
                                    unit: Some("mi".to_string()),
                                },
                                UiNode::NumberInput {
                                    id: "num_mpg".to_string(),
                                    label: "Calculated MPG".to_string(),
                                    field: "mpg".to_string(),
                                    placeholder: Some("34.5".to_string()),
                                    min: Some(1.0),
                                    max: Some(200.0),
                                    step: Some(0.5),
                                    unit: Some("mpg".to_string()),
                                },
                                UiNode::NumberInput {
                                    id: "num_cost".to_string(),
                                    label: "Fill Cost".to_string(),
                                    field: "cost_usd".to_string(),
                                    placeholder: Some("46.20".to_string()),
                                    min: Some(0.0),
                                    max: Some(1_000.0),
                                    step: Some(0.5),
                                    unit: Some("USD".to_string()),
                                },
                            ],
                        },
                        UiNode::Button {
                            id: "btn_export_veh".to_string(),
                            label: "Export Tax Mileage CSV".to_string(),
                            action_id: "export_mileage_csv".to_string(),
                            style: Some("secondary".to_string()),
                        },
                    ],
                },
                UiNode::LineChart {
                    id: "chart_mpg".to_string(),
                    title: "Fuel Economy Trend".to_string(),
                    series_key: "fillups".to_string(),
                    x_field: "odometer".to_string(),
                    y_field: "mpg".to_string(),
                    max_points: Some(24),
                },
                UiNode::Checklist {
                    id: "chk_service".to_string(),
                    title: "Maintenance Checklist".to_string(),
                    collection: "service_items".to_string(),
                    label_field: "item".to_string(),
                    checked_field: "done".to_string(),
                    toggle_action_id: "toggle_service".to_string(),
                    add_action_id: Some("add_service".to_string()),
                },
            ],
        },
        created_by_model: model_id.to_string(),
        kv_precision: MOBILE_KV_PRECISION.to_string(),
    }
}

fn build_baby_care_handoff(model_id: &str) -> MicroAppBundle {
    MicroAppBundle {
        id: "baby_care_handoff".to_string(),
        title: "Baby Care Handoff".to_string(),
        version: 1,
        description: "One-tap offline newborn feeding, diaper, and nap shift handoff tracker for tired caregivers.".to_string(),
        accent_hex: Some("#0D9488".to_string()),
        layout_template: Some(AppLayoutTemplate::FocusStage),
        ambient_curve: None,
        swl_workflow: SwlMobileWorkflow {
            name: "baby_care_workflow".to_string(),
            triggers: vec![SwlTrigger::VoicePhrase {
                phrase: "log bottle feed".to_string(),
                action_id: "log_care_event".to_string(),
            }],
            actions: vec![
                SwlAction::AppendRecord {
                    id: "log_care_event".to_string(),
                    collection: "care_events".to_string(),
                    fields: vec![
                        "kind".to_string(),
                        "volume_ml".to_string(),
                        "note".to_string(),
                    ],
                },
                SwlAction::ComputeSummary {
                    id: "sum_feeds_ml".to_string(),
                    source_collection: "care_events".to_string(),
                    target_metric: "total_ml".to_string(),
                    operation: SummaryOp::Sum,
                },
                SwlAction::SpeakText {
                    id: "speak_handoff".to_string(),
                    template: "Caregiver shift handoff: total logged intake is {{total_ml}} milliliters.".to_string(),
                },
                SwlAction::ExportLocalFile {
                    id: "export_handoff_md".to_string(),
                    collection: "care_events".to_string(),
                    format: ExportFormat::Markdown,
                },
            ],
            guardrails: airgap_guardrails("baby"),
        },
        ui_tree: UiNode::VStack {
            id: "baby_root".to_string(),
            spacing: Some(12),
            children: vec![
                UiNode::Metric {
                    id: "met_baby_ml".to_string(),
                    label: "Total Intake".to_string(),
                    value_key: "total_ml".to_string(),
                    unit: Some("ml".to_string()),
                    trend_key: None,
                },
                UiNode::Timer {
                    id: "tmr_nap".to_string(),
                    label: "Nap & Feed Interval Timer".to_string(),
                    duration_seconds: 1800,
                    on_complete_action_id: Some("speak_handoff".to_string()),
                },
                UiNode::Card {
                    id: "card_baby_log".to_string(),
                    title: "Quick Care Log".to_string(),
                    subtitle: Some("Zero cloud account · instant 3 AM logging".to_string()),
                    children: vec![
                        UiNode::Form {
                            id: "frm_baby".to_string(),
                            title: None,
                            submit_action_id: "log_care_event".to_string(),
                            children: vec![
                                UiNode::SegmentedControl {
                                    id: "seg_care_kind".to_string(),
                                    label: "Event".to_string(),
                                    field: "kind".to_string(),
                                    options: vec![
                                        "Bottle".to_string(),
                                        "Nurse".to_string(),
                                        "Wet Diaper".to_string(),
                                        "Dirty Diaper".to_string(),
                                        "Nap".to_string(),
                                    ],
                                    selected: Some("Bottle".to_string()),
                                    action_id: None,
                                },
                                UiNode::NumberInput {
                                    id: "num_vol_ml".to_string(),
                                    label: "Volume".to_string(),
                                    field: "volume_ml".to_string(),
                                    placeholder: Some("120".to_string()),
                                    min: Some(0.0),
                                    max: Some(400.0),
                                    step: Some(10.0),
                                    unit: Some("ml".to_string()),
                                },
                                UiNode::TextInput {
                                    id: "inp_baby_note".to_string(),
                                    field_key: "note".to_string(),
                                    label: "Shift Note".to_string(),
                                    placeholder: Some("Burped cleanly, fell asleep fast".to_string()),
                                    multiline: false,
                                },
                            ],
                        },
                        UiNode::HStack {
                            id: "baby_handoff_row".to_string(),
                            spacing: Some(8),
                            wrap_on_compact: Some(true),
                            children: vec![
                                UiNode::Button {
                                    id: "btn_speak_handoff".to_string(),
                                    label: "Speak Handoff".to_string(),
                                    action_id: "speak_handoff".to_string(),
                                    style: Some("secondary".to_string()),
                                },
                                UiNode::Button {
                                    id: "btn_export_handoff".to_string(),
                                    label: "Export Shift Note".to_string(),
                                    action_id: "export_handoff_md".to_string(),
                                    style: Some("primary".to_string()),
                                },
                            ],
                        },
                    ],
                },
            ],
        },
        created_by_model: model_id.to_string(),
        kv_precision: MOBILE_KV_PRECISION.to_string(),
    }
}

fn build_pet_health_vault(model_id: &str) -> MicroAppBundle {
    MicroAppBundle {
        id: "pet_health_vault".to_string(),
        title: "Pet Care & Vet Vault".to_string(),
        version: 1,
        description: "Private pet weight trend, vet vaccination schedule, and feeding log with local vet summary export.".to_string(),
        accent_hex: Some("#16A34A".to_string()),
        layout_template: Some(AppLayoutTemplate::TrackerLog),
        ambient_curve: None,
        swl_workflow: SwlMobileWorkflow {
            name: "pet_health_workflow".to_string(),
            triggers: vec![SwlTrigger::VoicePhrase {
                phrase: "log pet weight".to_string(),
                action_id: "log_pet_check".to_string(),
            }],
            actions: vec![
                SwlAction::AppendRecord {
                    id: "log_pet_check".to_string(),
                    collection: "pet_checks".to_string(),
                    fields: vec!["date".to_string(), "weight_kg".to_string(), "note".to_string()],
                },
                SwlAction::ToggleRecordField {
                    id: "toggle_vaccine".to_string(),
                    collection: "vet_schedule".to_string(),
                    key_field: "item".to_string(),
                    field: "done".to_string(),
                },
                SwlAction::AppendRecord {
                    id: "add_vaccine".to_string(),
                    collection: "vet_schedule".to_string(),
                    fields: vec!["item".to_string(), "done".to_string()],
                },
                SwlAction::ExportLocalFile {
                    id: "export_vet_md".to_string(),
                    collection: "pet_checks".to_string(),
                    format: ExportFormat::Markdown,
                },
            ],
            guardrails: airgap_guardrails("pet"),
        },
        ui_tree: UiNode::VStack {
            id: "pet_root".to_string(),
            spacing: Some(12),
            children: vec![
                UiNode::Card {
                    id: "card_pet_entry".to_string(),
                    title: "Weight & Wellness Check".to_string(),
                    subtitle: Some("Encrypted local vet ledger".to_string()),
                    children: vec![
                        UiNode::Form {
                            id: "frm_pet".to_string(),
                            title: None,
                            submit_action_id: "log_pet_check".to_string(),
                            children: vec![
                                UiNode::DatePicker {
                                    id: "dp_pet_date".to_string(),
                                    label: "Check Date".to_string(),
                                    field: "date".to_string(),
                                    include_time: false,
                                },
                                UiNode::NumberInput {
                                    id: "num_pet_kg".to_string(),
                                    label: "Weight".to_string(),
                                    field: "weight_kg".to_string(),
                                    placeholder: Some("12.4".to_string()),
                                    min: Some(0.1),
                                    max: Some(120.0),
                                    step: Some(0.1),
                                    unit: Some("kg".to_string()),
                                },
                                UiNode::TextInput {
                                    id: "inp_pet_note".to_string(),
                                    field_key: "note".to_string(),
                                    label: "Feeding / Energy Note".to_string(),
                                    placeholder: Some("Monthly flea preventive given".to_string()),
                                    multiline: false,
                                },
                            ],
                        },
                        UiNode::Button {
                            id: "btn_export_vet".to_string(),
                            label: "Export Vet Summary".to_string(),
                            action_id: "export_vet_md".to_string(),
                            style: Some("secondary".to_string()),
                        },
                    ],
                },
                UiNode::LineChart {
                    id: "chart_pet_weight".to_string(),
                    title: "Weight History".to_string(),
                    series_key: "pet_checks".to_string(),
                    x_field: "date".to_string(),
                    y_field: "weight_kg".to_string(),
                    max_points: Some(20),
                },
                UiNode::Checklist {
                    id: "chk_vet".to_string(),
                    title: "Vaccines & Preventives".to_string(),
                    collection: "vet_schedule".to_string(),
                    label_field: "item".to_string(),
                    checked_field: "done".to_string(),
                    toggle_action_id: "toggle_vaccine".to_string(),
                    add_action_id: Some("add_vaccine".to_string()),
                },
            ],
        },
        created_by_model: model_id.to_string(),
        kv_precision: MOBILE_KV_PRECISION.to_string(),
    }
}

fn build_espresso_craft_lab(model_id: &str) -> MicroAppBundle {
    MicroAppBundle {
        id: "espresso_craft_lab".to_string(),
        title: "Espresso Dial-In Lab".to_string(),
        version: 1,
        description: "Offline espresso & brew dial-in tracker with grind slider, dose/yield ratio, 28s extraction timer, and CSV export.".to_string(),
        accent_hex: Some("#92400E".to_string()),
        layout_template: Some(AppLayoutTemplate::TrackerLog),
        ambient_curve: Some(AmbientCurveBackdrop {
            normalized_points: vec![0.40, 0.55, 0.72, 0.80, 0.85, 0.92],
            polarity: CurvePolarity::Rising,
            intensity: 0.11,
            observed_subject: Some("extraction_score".to_string()),
            window_label: Some("14d".to_string()),
        }),
        swl_workflow: SwlMobileWorkflow {
            name: "espresso_lab_workflow".to_string(),
            triggers: vec![SwlTrigger::VoicePhrase {
                phrase: "log espresso shot".to_string(),
                action_id: "log_shot".to_string(),
            }],
            actions: vec![
                SwlAction::AppendRecord {
                    id: "log_shot".to_string(),
                    collection: "shots".to_string(),
                    fields: vec![
                        "roast".to_string(),
                        "grind".to_string(),
                        "dose_g".to_string(),
                        "yield_g".to_string(),
                        "score".to_string(),
                    ],
                },
                SwlAction::ComputeSummary {
                    id: "avg_shot_score".to_string(),
                    source_collection: "shots".to_string(),
                    target_metric: "avg_score".to_string(),
                    operation: SummaryOp::Average,
                },
                SwlAction::ExportLocalFile {
                    id: "export_shots_csv".to_string(),
                    collection: "shots".to_string(),
                    format: ExportFormat::Csv,
                },
            ],
            guardrails: airgap_guardrails("esp"),
        },
        ui_tree: UiNode::VStack {
            id: "esp_root".to_string(),
            spacing: Some(12),
            children: vec![
                UiNode::Grid {
                    id: "esp_top".to_string(),
                    columns: Some(cols_two_up()),
                    min_item_width: Some(150.0),
                    spacing: Some(10.0),
                    spans: None,
                    children: vec![
                        UiNode::Metric {
                            id: "met_shot_score".to_string(),
                            label: "Avg Taste Score".to_string(),
                            value_key: "avg_score".to_string(),
                            unit: Some("/10".to_string()),
                            trend_key: None,
                        },
                        UiNode::Timer {
                            id: "tmr_extraction".to_string(),
                            label: "28s Shot Extraction".to_string(),
                            duration_seconds: 28,
                            on_complete_action_id: None,
                        },
                    ],
                },
                UiNode::Card {
                    id: "card_shot_log".to_string(),
                    title: "Dial-In Shot Recipe".to_string(),
                    subtitle: Some("Grind · Dose · Yield · Taste Score".to_string()),
                    children: vec![
                        UiNode::Form {
                            id: "frm_shot".to_string(),
                            title: None,
                            submit_action_id: "log_shot".to_string(),
                            children: vec![
                                UiNode::TextInput {
                                    id: "inp_roast".to_string(),
                                    field_key: "roast".to_string(),
                                    label: "Bean / Roast".to_string(),
                                    placeholder: Some("Ethiopia Guji Washed".to_string()),
                                    multiline: false,
                                },
                                UiNode::Slider {
                                    id: "sld_grind".to_string(),
                                    label: "Grind Setting".to_string(),
                                    field: "grind".to_string(),
                                    min: 1.0,
                                    max: 40.0,
                                    step: 0.5,
                                    value: 12.0,
                                    unit: None,
                                    action_id: None,
                                },
                                UiNode::NumberInput {
                                    id: "num_dose".to_string(),
                                    label: "Dose".to_string(),
                                    field: "dose_g".to_string(),
                                    placeholder: Some("18.0".to_string()),
                                    min: Some(5.0),
                                    max: Some(40.0),
                                    step: Some(0.1),
                                    unit: Some("g".to_string()),
                                },
                                UiNode::NumberInput {
                                    id: "num_yield".to_string(),
                                    label: "Yield".to_string(),
                                    field: "yield_g".to_string(),
                                    placeholder: Some("36.0".to_string()),
                                    min: Some(10.0),
                                    max: Some(120.0),
                                    step: Some(0.5),
                                    unit: Some("g".to_string()),
                                },
                                UiNode::Slider {
                                    id: "sld_score".to_string(),
                                    label: "Taste Score".to_string(),
                                    field: "score".to_string(),
                                    min: 1.0,
                                    max: 10.0,
                                    step: 0.5,
                                    value: 8.0,
                                    unit: Some("/10".to_string()),
                                    action_id: None,
                                },
                            ],
                        },
                        UiNode::Button {
                            id: "btn_export_shots".to_string(),
                            label: "Export Dial-In CSV".to_string(),
                            action_id: "export_shots_csv".to_string(),
                            style: Some("secondary".to_string()),
                        },
                    ],
                },
                UiNode::BarChart {
                    id: "chart_shots".to_string(),
                    title: "Recent Shot Scores".to_string(),
                    collection: "shots".to_string(),
                    x_field: "roast".to_string(),
                    y_field: "score".to_string(),
                    max_bars: 10,
                },
            ],
        },
        created_by_model: model_id.to_string(),
        kv_precision: MOBILE_KV_PRECISION.to_string(),
    }
}

fn build_plant_garden_care(model_id: &str) -> MicroAppBundle {
    MicroAppBundle {
        id: "plant_garden_care".to_string(),
        title: "Plant & Garden Care".to_string(),
        version: 1,
        description: "Offline plant watering checklist, soil moisture slider, and optical QR plant-tag scan with local CSV backup.".to_string(),
        accent_hex: Some("#059669".to_string()),
        layout_template: Some(AppLayoutTemplate::TrackerLog),
        ambient_curve: None,
        swl_workflow: SwlMobileWorkflow {
            name: "plant_care_workflow".to_string(),
            triggers: vec![SwlTrigger::VoicePhrase {
                phrase: "log watering".to_string(),
                action_id: "log_plant".to_string(),
            }],
            actions: vec![
                SwlAction::AppendRecord {
                    id: "log_plant".to_string(),
                    collection: "plants".to_string(),
                    fields: vec![
                        "plant".to_string(),
                        "moisture_pct".to_string(),
                        "watered".to_string(),
                    ],
                },
                SwlAction::ToggleRecordField {
                    id: "toggle_watered".to_string(),
                    collection: "plants".to_string(),
                    key_field: "plant".to_string(),
                    field: "watered".to_string(),
                },
                SwlAction::InvokePeripheral {
                    id: "scan_plant_qr".to_string(),
                    interface: "camera_optical".to_string(),
                    command: "camera_scan_barcode_local".to_string(),
                    payload_json: "{\"mode\":\"plant_tag_qr\"}".to_string(),
                    target_state_key: Some("last_scanned_plant".to_string()),
                },
                SwlAction::ExportLocalFile {
                    id: "export_garden_csv".to_string(),
                    collection: "plants".to_string(),
                    format: ExportFormat::Csv,
                },
            ],
            guardrails: airgap_guardrails("plant"),
        },
        ui_tree: UiNode::VStack {
            id: "plant_root".to_string(),
            spacing: Some(12),
            children: vec![
                UiNode::Card {
                    id: "card_plant_check".to_string(),
                    title: "Soil & Watering Check".to_string(),
                    subtitle: Some("Local optical tag scan + moisture log".to_string()),
                    children: vec![
                        UiNode::Form {
                            id: "frm_plant".to_string(),
                            title: None,
                            submit_action_id: "log_plant".to_string(),
                            children: vec![
                                UiNode::TextInput {
                                    id: "inp_plant_name".to_string(),
                                    field_key: "plant".to_string(),
                                    label: "Plant / Bed".to_string(),
                                    placeholder: Some("Monstera Living Room".to_string()),
                                    multiline: false,
                                },
                                UiNode::Slider {
                                    id: "sld_moisture".to_string(),
                                    label: "Soil Moisture".to_string(),
                                    field: "moisture_pct".to_string(),
                                    min: 0.0,
                                    max: 100.0,
                                    step: 5.0,
                                    value: 45.0,
                                    unit: Some("%".to_string()),
                                    action_id: None,
                                },
                                UiNode::Toggle {
                                    id: "tog_watered".to_string(),
                                    field_key: "watered".to_string(),
                                    label: "Watered Today".to_string(),
                                    default_value: true,
                                },
                            ],
                        },
                        UiNode::HStack {
                            id: "plant_btn_row".to_string(),
                            spacing: Some(8),
                            wrap_on_compact: Some(true),
                            children: vec![
                                UiNode::Button {
                                    id: "btn_scan_plant_qr".to_string(),
                                    label: "Scan Plant QR".to_string(),
                                    action_id: "scan_plant_qr".to_string(),
                                    style: Some("secondary".to_string()),
                                },
                                UiNode::Button {
                                    id: "btn_export_garden".to_string(),
                                    label: "Export CSV".to_string(),
                                    action_id: "export_garden_csv".to_string(),
                                    style: Some("primary".to_string()),
                                },
                            ],
                        },
                    ],
                },
                UiNode::Checklist {
                    id: "chk_plants".to_string(),
                    title: "Watering Roster".to_string(),
                    collection: "plants".to_string(),
                    label_field: "plant".to_string(),
                    checked_field: "watered".to_string(),
                    toggle_action_id: "toggle_watered".to_string(),
                    add_action_id: Some("log_plant".to_string()),
                },
            ],
        },
        created_by_model: model_id.to_string(),
        kv_precision: MOBILE_KV_PRECISION.to_string(),
    }
}

fn build_home_asset_warranty(model_id: &str) -> MicroAppBundle {
    MicroAppBundle {
        id: "home_asset_warranty".to_string(),
        title: "Home Asset & Warranty Vault".to_string(),
        version: 1,
        description: "Encrypted offline home appliance serial numbers, replacement values, receipt scan, and insurance CSV ledger.".to_string(),
        accent_hex: Some("#4F46E5".to_string()),
        layout_template: Some(AppLayoutTemplate::DashboardGrid),
        ambient_curve: None,
        swl_workflow: SwlMobileWorkflow {
            name: "home_asset_workflow".to_string(),
            triggers: vec![SwlTrigger::VoicePhrase {
                phrase: "add home asset".to_string(),
                action_id: "append_asset".to_string(),
            }],
            actions: vec![
                SwlAction::AppendRecord {
                    id: "append_asset".to_string(),
                    collection: "assets".to_string(),
                    fields: vec![
                        "item".to_string(),
                        "room".to_string(),
                        "serial".to_string(),
                        "value_usd".to_string(),
                    ],
                },
                SwlAction::ComputeSummary {
                    id: "sum_insured".to_string(),
                    source_collection: "assets".to_string(),
                    target_metric: "insured_total_usd".to_string(),
                    operation: SummaryOp::Sum,
                },
                SwlAction::InvokePeripheral {
                    id: "scan_serial".to_string(),
                    interface: "camera_optical".to_string(),
                    command: "camera_scan_barcode_local".to_string(),
                    payload_json: "{\"mode\":\"serial_barcode\"}".to_string(),
                    target_state_key: Some("scanned_serial".to_string()),
                },
                SwlAction::ExportLocalFile {
                    id: "export_insurance_csv".to_string(),
                    collection: "assets".to_string(),
                    format: ExportFormat::Csv,
                },
            ],
            guardrails: airgap_guardrails("home"),
        },
        ui_tree: UiNode::VStack {
            id: "home_root".to_string(),
            spacing: Some(12),
            children: vec![
                UiNode::Metric {
                    id: "met_insured_usd".to_string(),
                    label: "Total Insured Value".to_string(),
                    value_key: "insured_total_usd".to_string(),
                    unit: Some("USD".to_string()),
                    trend_key: None,
                },
                UiNode::SearchBar {
                    id: "srch_assets".to_string(),
                    placeholder: "Search room, item, or serial...".to_string(),
                    target_collection: "assets".to_string(),
                    filter_fields: vec!["item".to_string(), "room".to_string(), "serial".to_string()],
                },
                UiNode::Card {
                    id: "card_asset_add".to_string(),
                    title: "Register Asset & Warranty".to_string(),
                    subtitle: Some("AES-256-GCM encrypted on-device".to_string()),
                    children: vec![
                        UiNode::Form {
                            id: "frm_asset".to_string(),
                            title: None,
                            submit_action_id: "append_asset".to_string(),
                            children: vec![
                                UiNode::TextInput {
                                    id: "inp_item".to_string(),
                                    field_key: "item".to_string(),
                                    label: "Appliance / Asset".to_string(),
                                    placeholder: Some("Heat Pump HVAC Unit".to_string()),
                                    multiline: false,
                                },
                                UiNode::SegmentedControl {
                                    id: "seg_room".to_string(),
                                    label: "Location".to_string(),
                                    field: "room".to_string(),
                                    options: vec![
                                        "Kitchen".to_string(),
                                        "Office".to_string(),
                                        "Garage".to_string(),
                                        "Utility".to_string(),
                                    ],
                                    selected: Some("Office".to_string()),
                                    action_id: None,
                                },
                                UiNode::TextInput {
                                    id: "inp_serial".to_string(),
                                    field_key: "serial".to_string(),
                                    label: "Serial / Model #".to_string(),
                                    placeholder: Some("SN-2026-88412".to_string()),
                                    multiline: false,
                                },
                                UiNode::NumberInput {
                                    id: "num_asset_val".to_string(),
                                    label: "Replacement Value".to_string(),
                                    field: "value_usd".to_string(),
                                    placeholder: Some("1850".to_string()),
                                    min: Some(0.0),
                                    max: Some(1_000_000.0),
                                    step: Some(25.0),
                                    unit: Some("USD".to_string()),
                                },
                            ],
                        },
                        UiNode::HStack {
                            id: "home_actions".to_string(),
                            spacing: Some(8),
                            wrap_on_compact: Some(true),
                            children: vec![
                                UiNode::Button {
                                    id: "btn_scan_serial".to_string(),
                                    label: "Scan Barcode".to_string(),
                                    action_id: "scan_serial".to_string(),
                                    style: Some("secondary".to_string()),
                                },
                                UiNode::Button {
                                    id: "btn_export_ins".to_string(),
                                    label: "Export Insurance CSV".to_string(),
                                    action_id: "export_insurance_csv".to_string(),
                                    style: Some("primary".to_string()),
                                },
                            ],
                        },
                    ],
                },
                UiNode::Table {
                    id: "tbl_assets".to_string(),
                    title: Some("Asset Register".to_string()),
                    collection_key: "assets".to_string(),
                    columns: vec![
                        TableColumn { key: "item".to_string(), label: "Item".to_string() },
                        TableColumn { key: "room".to_string(), label: "Room".to_string() },
                        TableColumn { key: "value_usd".to_string(), label: "Value".to_string() },
                    ],
                },
            ],
        },
        created_by_model: model_id.to_string(),
        kv_precision: MOBILE_KV_PRECISION.to_string(),
    }
}

fn build_travel_offline_kit(model_id: &str) -> MicroAppBundle {
    MicroAppBundle {
        id: "travel_offline_kit".to_string(),
        title: "Offline Travel Kit".to_string(),
        version: 1,
        description: "Zero-roaming travel itinerary, confirmation codes, and packing checklist stored offline.".to_string(),
        accent_hex: Some("#0369A1".to_string()),
        layout_template: Some(AppLayoutTemplate::MasterDetailSplit),
        ambient_curve: None,
        swl_workflow: SwlMobileWorkflow {
            name: "travel_kit_workflow".to_string(),
            triggers: vec![SwlTrigger::VoicePhrase {
                phrase: "add flight confirmation".to_string(),
                action_id: "add_leg".to_string(),
            }],
            actions: vec![
                SwlAction::AppendRecord {
                    id: "add_leg".to_string(),
                    collection: "itinerary".to_string(),
                    fields: vec!["segment".to_string(), "code".to_string(), "date".to_string()],
                },
                SwlAction::ToggleRecordField {
                    id: "toggle_pack".to_string(),
                    collection: "packing".to_string(),
                    key_field: "item".to_string(),
                    field: "packed".to_string(),
                },
                SwlAction::AppendRecord {
                    id: "add_pack".to_string(),
                    collection: "packing".to_string(),
                    fields: vec!["item".to_string(), "packed".to_string()],
                },
                SwlAction::ExportLocalFile {
                    id: "export_trip_md".to_string(),
                    collection: "itinerary".to_string(),
                    format: ExportFormat::Markdown,
                },
            ],
            guardrails: airgap_guardrails("trv"),
        },
        ui_tree: UiNode::VStack {
            id: "trv_root".to_string(),
            spacing: Some(12),
            children: vec![UiNode::TabGroup {
                id: "tabs_travel".to_string(),
                active_tab_id: Some("tab_itinerary".to_string()),
                tabs: vec![
                    TabItem {
                        id: "tab_itinerary".to_string(),
                        title: "Itinerary".to_string(),
                        icon: Some("airplane".to_string()),
                        content: Box::new(UiNode::VStack {
                            id: "trv_itin_stack".to_string(),
                            spacing: Some(10),
                            children: vec![
                                UiNode::Form {
                                    id: "frm_leg".to_string(),
                                    title: Some("Add Segment / Booking".to_string()),
                                    submit_action_id: "add_leg".to_string(),
                                    children: vec![
                                        UiNode::TextInput {
                                            id: "inp_seg".to_string(),
                                            field_key: "segment".to_string(),
                                            label: "Flight / Hotel".to_string(),
                                            placeholder: Some("ZRH -> NRT Gate E24".to_string()),
                                            multiline: false,
                                        },
                                        UiNode::TextInput {
                                            id: "inp_code".to_string(),
                                            field_key: "code".to_string(),
                                            label: "Ref Code".to_string(),
                                            placeholder: Some("PNR-7KX9Q".to_string()),
                                            multiline: false,
                                        },
                                        UiNode::DatePicker {
                                            id: "dp_leg".to_string(),
                                            label: "Date".to_string(),
                                            field: "date".to_string(),
                                            include_time: true,
                                        },
                                    ],
                                },
                                UiNode::Table {
                                    id: "tbl_itin".to_string(),
                                    title: Some("Offline Confirmations".to_string()),
                                    collection_key: "itinerary".to_string(),
                                    columns: vec![
                                        TableColumn { key: "segment".to_string(), label: "Segment".to_string() },
                                        TableColumn { key: "code".to_string(), label: "Code".to_string() },
                                    ],
                                },
                            ],
                        }),
                    },
                    TabItem {
                        id: "tab_packing".to_string(),
                        title: "Packing".to_string(),
                        icon: Some("checklist".to_string()),
                        content: Box::new(UiNode::VStack {
                            id: "trv_pack_stack".to_string(),
                            spacing: Some(10),
                            children: vec![
                                UiNode::Checklist {
                                    id: "chk_pack".to_string(),
                                    title: "Carry-On Packing List".to_string(),
                                    collection: "packing".to_string(),
                                    label_field: "item".to_string(),
                                    checked_field: "packed".to_string(),
                                    toggle_action_id: "toggle_pack".to_string(),
                                    add_action_id: Some("add_pack".to_string()),
                                },
                                UiNode::Button {
                                    id: "btn_export_trip".to_string(),
                                    label: "Export Offline Trip Packet".to_string(),
                                    action_id: "export_trip_md".to_string(),
                                    style: Some("secondary".to_string()),
                                },
                            ],
                        }),
                    },
                ],
            }],
        },
        created_by_model: model_id.to_string(),
        kv_precision: MOBILE_KV_PRECISION.to_string(),
    }
}

fn build_reading_knowledge_vault(model_id: &str) -> MicroAppBundle {
    MicroAppBundle {
        id: "reading_knowledge_vault".to_string(),
        title: "Reading & Quotes Vault".to_string(),
        version: 1,
        description: "Private reading session timer, page progress bar, searchable book quotes, and Markdown highlight exporter.".to_string(),
        accent_hex: Some("#7C3AED".to_string()),
        layout_template: Some(AppLayoutTemplate::FeedJournal),
        ambient_curve: None,
        swl_workflow: SwlMobileWorkflow {
            name: "reading_vault_workflow".to_string(),
            triggers: vec![SwlTrigger::VoicePhrase {
                phrase: "save book quote".to_string(),
                action_id: "log_quote".to_string(),
            }],
            actions: vec![
                SwlAction::AppendRecord {
                    id: "log_quote".to_string(),
                    collection: "highlights".to_string(),
                    fields: vec!["book".to_string(), "pages".to_string(), "quote".to_string()],
                },
                SwlAction::ComputeSummary {
                    id: "sum_pages".to_string(),
                    source_collection: "highlights".to_string(),
                    target_metric: "pages_read".to_string(),
                    operation: SummaryOp::Sum,
                },
                SwlAction::ExportLocalFile {
                    id: "export_quotes_md".to_string(),
                    collection: "highlights".to_string(),
                    format: ExportFormat::Markdown,
                },
            ],
            guardrails: airgap_guardrails("read"),
        },
        ui_tree: UiNode::VStack {
            id: "read_root".to_string(),
            spacing: Some(12),
            children: vec![
                UiNode::ProgressBar {
                    id: "prog_pages".to_string(),
                    label: "Monthly Reading Goal".to_string(),
                    value_key: "pages_read".to_string(),
                    goal: 500.0,
                    unit: Some("pages".to_string()),
                    accent_hex: Some("#7C3AED".to_string()),
                },
                UiNode::Timer {
                    id: "tmr_read".to_string(),
                    label: "25-Min Deep Reading Block".to_string(),
                    duration_seconds: 1500,
                    on_complete_action_id: None,
                },
                UiNode::SearchBar {
                    id: "srch_quotes".to_string(),
                    placeholder: "Search books or saved quotes...".to_string(),
                    target_collection: "highlights".to_string(),
                    filter_fields: vec!["book".to_string(), "quote".to_string()],
                },
                UiNode::Card {
                    id: "card_quote_add".to_string(),
                    title: "Capture Highlight".to_string(),
                    subtitle: Some("100% local personal knowledge base".to_string()),
                    children: vec![
                        UiNode::Form {
                            id: "frm_quote".to_string(),
                            title: None,
                            submit_action_id: "log_quote".to_string(),
                            children: vec![
                                UiNode::TextInput {
                                    id: "inp_book".to_string(),
                                    field_key: "book".to_string(),
                                    label: "Book Title".to_string(),
                                    placeholder: Some("Designing Data-Intensive Applications".to_string()),
                                    multiline: false,
                                },
                                UiNode::NumberInput {
                                    id: "num_pages".to_string(),
                                    label: "Pages Read".to_string(),
                                    field: "pages".to_string(),
                                    placeholder: Some("25".to_string()),
                                    min: Some(1.0),
                                    max: Some(1000.0),
                                    step: Some(1.0),
                                    unit: Some("pp".to_string()),
                                },
                                UiNode::TextInput {
                                    id: "inp_quote".to_string(),
                                    field_key: "quote".to_string(),
                                    label: "Quote / Takeaway".to_string(),
                                    placeholder: Some("Dictate or type key insight...".to_string()),
                                    multiline: true,
                                },
                            ],
                        },
                        UiNode::Button {
                            id: "btn_export_quotes".to_string(),
                            label: "Export Markdown Notes".to_string(),
                            action_id: "export_quotes_md".to_string(),
                            style: Some("secondary".to_string()),
                        },
                    ],
                },
            ],
        },
        created_by_model: model_id.to_string(),
        kv_precision: MOBILE_KV_PRECISION.to_string(),
    }
}

fn build_sleep_caffeine_coach(model_id: &str) -> MicroAppBundle {
    MicroAppBundle {
        id: "sleep_caffeine_coach".to_string(),
        title: "Sleep & Caffeine Coach".to_string(),
        version: 1,
        description: "Private sleep duration, caffeine cutoff discipline, and optional local BLE heart-rate recovery coach.".to_string(),
        accent_hex: Some("#312E81".to_string()),
        layout_template: Some(AppLayoutTemplate::TrackerLog),
        ambient_curve: Some(AmbientCurveBackdrop {
            normalized_points: vec![0.62, 0.70, 0.68, 0.75, 0.82, 0.88],
            polarity: CurvePolarity::Rising,
            intensity: 0.10,
            observed_subject: Some("sleep_recovery".to_string()),
            window_label: Some("7d".to_string()),
        }),
        swl_workflow: SwlMobileWorkflow {
            name: "sleep_coach_workflow".to_string(),
            triggers: vec![SwlTrigger::VoicePhrase {
                phrase: "log morning sleep".to_string(),
                action_id: "log_sleep".to_string(),
            }],
            actions: vec![
                SwlAction::AppendRecord {
                    id: "log_sleep".to_string(),
                    collection: "nights".to_string(),
                    fields: vec![
                        "date".to_string(),
                        "hours".to_string(),
                        "quality".to_string(),
                        "caffeine_cutoff_met".to_string(),
                    ],
                },
                SwlAction::ComputeSummary {
                    id: "avg_sleep".to_string(),
                    source_collection: "nights".to_string(),
                    target_metric: "avg_sleep_hrs".to_string(),
                    operation: SummaryOp::Average,
                },
                SwlAction::InvokePeripheral {
                    id: "read_ble_hr".to_string(),
                    interface: "ble_gatt".to_string(),
                    command: "ble_read_characteristic".to_string(),
                    payload_json: "{\"service_uuid\":\"0x180D\",\"characteristic_uuid\":\"0x2A37\"}".to_string(),
                    target_state_key: Some("morning_hr_bpm".to_string()),
                },
                SwlAction::ExportLocalFile {
                    id: "export_sleep_csv".to_string(),
                    collection: "nights".to_string(),
                    format: ExportFormat::Csv,
                },
            ],
            guardrails: airgap_guardrails("slp"),
        },
        ui_tree: UiNode::VStack {
            id: "slp_root".to_string(),
            spacing: Some(12),
            children: vec![
                UiNode::ProgressBar {
                    id: "prog_sleep".to_string(),
                    label: "Sleep Recovery Target".to_string(),
                    value_key: "avg_sleep_hrs".to_string(),
                    goal: 8.0,
                    unit: Some("hrs".to_string()),
                    accent_hex: Some("#4F46E5".to_string()),
                },
                UiNode::Card {
                    id: "card_sleep_entry".to_string(),
                    title: "Morning Sleep Check-In".to_string(),
                    subtitle: Some("Private local recovery log".to_string()),
                    children: vec![
                        UiNode::Form {
                            id: "frm_sleep".to_string(),
                            title: None,
                            submit_action_id: "log_sleep".to_string(),
                            children: vec![
                                UiNode::DatePicker {
                                    id: "dp_sleep".to_string(),
                                    label: "Date".to_string(),
                                    field: "date".to_string(),
                                    include_time: false,
                                },
                                UiNode::Slider {
                                    id: "sld_sleep_hrs".to_string(),
                                    label: "Hours Slept".to_string(),
                                    field: "hours".to_string(),
                                    min: 2.0,
                                    max: 12.0,
                                    step: 0.25,
                                    value: 7.5,
                                    unit: Some("hrs".to_string()),
                                    action_id: None,
                                },
                                UiNode::Slider {
                                    id: "sld_sleep_qual".to_string(),
                                    label: "Rested Score".to_string(),
                                    field: "quality".to_string(),
                                    min: 1.0,
                                    max: 10.0,
                                    step: 1.0,
                                    value: 8.0,
                                    unit: Some("/10".to_string()),
                                    action_id: None,
                                },
                                UiNode::Toggle {
                                    id: "tog_caff".to_string(),
                                    field_key: "caffeine_cutoff_met".to_string(),
                                    label: "No Caffeine After 2 PM".to_string(),
                                    default_value: true,
                                },
                            ],
                        },
                        UiNode::HStack {
                            id: "slp_btn_row".to_string(),
                            spacing: Some(8),
                            wrap_on_compact: Some(true),
                            children: vec![
                                UiNode::Button {
                                    id: "btn_ble_hr".to_string(),
                                    label: "Read BLE HR Strap".to_string(),
                                    action_id: "read_ble_hr".to_string(),
                                    style: Some("secondary".to_string()),
                                },
                                UiNode::Button {
                                    id: "btn_export_sleep".to_string(),
                                    label: "Export CSV".to_string(),
                                    action_id: "export_sleep_csv".to_string(),
                                    style: Some("primary".to_string()),
                                },
                            ],
                        },
                    ],
                },
                UiNode::LineChart {
                    id: "chart_sleep".to_string(),
                    title: "Sleep Duration Trend".to_string(),
                    series_key: "nights".to_string(),
                    x_field: "date".to_string(),
                    y_field: "hours".to_string(),
                    max_points: Some(14),
                },
            ],
        },
        created_by_model: model_id.to_string(),
        kv_precision: MOBILE_KV_PRECISION.to_string(),
    }
}

fn build_hydration_coach(model_id: &str) -> MicroAppBundle {
    MicroAppBundle {
        id: "hydration_electrolyte_coach".to_string(),
        title: "Hydration & Electrolyte Coach".to_string(),
        version: 1,
        description: "One-tap offline water and electrolyte goal tracker with daily progress bar and streak counter.".to_string(),
        accent_hex: Some("#0891B2".to_string()),
        layout_template: Some(AppLayoutTemplate::FocusStage),
        ambient_curve: None,
        swl_workflow: SwlMobileWorkflow {
            name: "hydration_workflow".to_string(),
            triggers: vec![
                SwlTrigger::VoicePhrase {
                    phrase: "log water".to_string(),
                    action_id: "log_drink".to_string(),
                },
                SwlTrigger::DailyReminder {
                    hour: 15,
                    minute: 0,
                    label: "Afternoon hydration check-in".to_string(),
                    action_id: "speak_hydration".to_string(),
                },
            ],
            actions: vec![
                SwlAction::AppendRecord {
                    id: "log_drink".to_string(),
                    collection: "drinks".to_string(),
                    fields: vec!["ml".to_string(), "kind".to_string()],
                },
                SwlAction::ComputeSummary {
                    id: "sum_water_ml".to_string(),
                    source_collection: "drinks".to_string(),
                    target_metric: "daily_water_ml".to_string(),
                    operation: SummaryOp::Sum,
                },
                SwlAction::ComputeSummary {
                    id: "streak_hydration".to_string(),
                    source_collection: "drinks".to_string(),
                    target_metric: "hydration_streak".to_string(),
                    operation: SummaryOp::Streak,
                },
                SwlAction::SpeakText {
                    id: "speak_hydration".to_string(),
                    template: "You have logged {{daily_water_ml}} milliliters of hydration today.".to_string(),
                },
                SwlAction::ExportLocalFile {
                    id: "export_hydration_csv".to_string(),
                    collection: "drinks".to_string(),
                    format: ExportFormat::Csv,
                },
            ],
            guardrails: airgap_guardrails("hyd"),
        },
        ui_tree: UiNode::VStack {
            id: "hyd_root".to_string(),
            spacing: Some(12),
            children: vec![
                UiNode::ProgressBar {
                    id: "prog_water".to_string(),
                    label: "Daily Hydration Target".to_string(),
                    value_key: "daily_water_ml".to_string(),
                    goal: 2500.0,
                    unit: Some("ml".to_string()),
                    accent_hex: Some("#0891B2".to_string()),
                },
                UiNode::Grid {
                    id: "hyd_kpis".to_string(),
                    columns: Some(cols_two_up()),
                    min_item_width: Some(140.0),
                    spacing: Some(10.0),
                    spans: None,
                    children: vec![
                        UiNode::Metric {
                            id: "met_water_ml".to_string(),
                            label: "Today".to_string(),
                            value_key: "daily_water_ml".to_string(),
                            unit: Some("ml".to_string()),
                            trend_key: None,
                        },
                        UiNode::Metric {
                            id: "met_hyd_streak".to_string(),
                            label: "Streak".to_string(),
                            value_key: "hydration_streak".to_string(),
                            unit: Some("logs".to_string()),
                            trend_key: None,
                        },
                    ],
                },
                UiNode::Card {
                    id: "card_drink".to_string(),
                    title: "Log Water or Electrolytes".to_string(),
                    subtitle: Some("Strictly on-device".to_string()),
                    children: vec![
                        UiNode::Form {
                            id: "frm_drink".to_string(),
                            title: None,
                            submit_action_id: "log_drink".to_string(),
                            children: vec![
                                UiNode::NumberInput {
                                    id: "num_drink_ml".to_string(),
                                    label: "Amount".to_string(),
                                    field: "ml".to_string(),
                                    placeholder: Some("500".to_string()),
                                    min: Some(50.0),
                                    max: Some(2000.0),
                                    step: Some(50.0),
                                    unit: Some("ml".to_string()),
                                },
                                UiNode::SegmentedControl {
                                    id: "seg_drink_kind".to_string(),
                                    label: "Beverage".to_string(),
                                    field: "kind".to_string(),
                                    options: vec![
                                        "Water".to_string(),
                                        "Electrolytes".to_string(),
                                        "Herbal Tea".to_string(),
                                    ],
                                    selected: Some("Water".to_string()),
                                    action_id: None,
                                },
                            ],
                        },
                        UiNode::Button {
                            id: "btn_speak_hyd".to_string(),
                            label: "Speak Status".to_string(),
                            action_id: "speak_hydration".to_string(),
                            style: Some("secondary".to_string()),
                        },
                    ],
                },
            ],
        },
        created_by_model: model_id.to_string(),
        kv_precision: MOBILE_KV_PRECISION.to_string(),
    }
}

fn build_freelance_time_invoice(model_id: &str) -> MicroAppBundle {
    MicroAppBundle {
        id: "freelance_time_invoice".to_string(),
        title: "Freelance Time & Invoice".to_string(),
        version: 1,
        description: "Offline client work timer, billable hours ledger, and local CSV/Markdown invoice exporter.".to_string(),
        accent_hex: Some("#2563EB".to_string()),
        layout_template: Some(AppLayoutTemplate::DashboardGrid),
        ambient_curve: None,
        swl_workflow: SwlMobileWorkflow {
            name: "freelance_time_workflow".to_string(),
            triggers: vec![SwlTrigger::VoicePhrase {
                phrase: "log billable hours".to_string(),
                action_id: "log_session".to_string(),
            }],
            actions: vec![
                SwlAction::AppendRecord {
                    id: "log_session".to_string(),
                    collection: "sessions".to_string(),
                    fields: vec![
                        "client".to_string(),
                        "hours".to_string(),
                        "amount_usd".to_string(),
                        "task".to_string(),
                    ],
                },
                SwlAction::ComputeSummary {
                    id: "sum_billable".to_string(),
                    source_collection: "sessions".to_string(),
                    target_metric: "billable_usd".to_string(),
                    operation: SummaryOp::Sum,
                },
                SwlAction::ExportLocalFile {
                    id: "export_invoice_csv".to_string(),
                    collection: "sessions".to_string(),
                    format: ExportFormat::Csv,
                },
            ],
            guardrails: airgap_guardrails("frl"),
        },
        ui_tree: UiNode::VStack {
            id: "frl_root".to_string(),
            spacing: Some(12),
            children: vec![
                UiNode::Grid {
                    id: "frl_top".to_string(),
                    columns: Some(cols_two_up()),
                    min_item_width: Some(150.0),
                    spacing: Some(10.0),
                    spans: None,
                    children: vec![
                        UiNode::Metric {
                            id: "met_billable".to_string(),
                            label: "Billable Total".to_string(),
                            value_key: "billable_usd".to_string(),
                            unit: Some("USD".to_string()),
                            trend_key: None,
                        },
                        UiNode::Timer {
                            id: "tmr_client_block".to_string(),
                            label: "60-Min Billable Sprint".to_string(),
                            duration_seconds: 3600,
                            on_complete_action_id: None,
                        },
                    ],
                },
                UiNode::Card {
                    id: "card_billable_entry".to_string(),
                    title: "Log Billable Session".to_string(),
                    subtitle: Some("Encrypted local timesheet".to_string()),
                    children: vec![
                        UiNode::Form {
                            id: "frm_billable".to_string(),
                            title: None,
                            submit_action_id: "log_session".to_string(),
                            children: vec![
                                UiNode::TextInput {
                                    id: "inp_client".to_string(),
                                    field_key: "client".to_string(),
                                    label: "Client / Project".to_string(),
                                    placeholder: Some("Northstar Robotics".to_string()),
                                    multiline: false,
                                },
                                UiNode::NumberInput {
                                    id: "num_hours".to_string(),
                                    label: "Hours".to_string(),
                                    field: "hours".to_string(),
                                    placeholder: Some("2.5".to_string()),
                                    min: Some(0.25),
                                    max: Some(24.0),
                                    step: Some(0.25),
                                    unit: Some("hrs".to_string()),
                                },
                                UiNode::NumberInput {
                                    id: "num_amount".to_string(),
                                    label: "Billable Amount".to_string(),
                                    field: "amount_usd".to_string(),
                                    placeholder: Some("375".to_string()),
                                    min: Some(0.0),
                                    max: Some(100_000.0),
                                    step: Some(25.0),
                                    unit: Some("USD".to_string()),
                                },
                                UiNode::TextInput {
                                    id: "inp_task".to_string(),
                                    field_key: "task".to_string(),
                                    label: "Deliverable".to_string(),
                                    placeholder: Some("Firmware BLE packet audit".to_string()),
                                    multiline: false,
                                },
                            ],
                        },
                        UiNode::Button {
                            id: "btn_export_inv".to_string(),
                            label: "Export Invoice CSV".to_string(),
                            action_id: "export_invoice_csv".to_string(),
                            style: Some("primary".to_string()),
                        },
                    ],
                },
                UiNode::Table {
                    id: "tbl_sessions".to_string(),
                    title: Some("Client Sessions".to_string()),
                    collection_key: "sessions".to_string(),
                    columns: vec![
                        TableColumn { key: "client".to_string(), label: "Client".to_string() },
                        TableColumn { key: "hours".to_string(), label: "Hrs".to_string() },
                        TableColumn { key: "amount_usd".to_string(), label: "USD".to_string() },
                    ],
                },
            ],
        },
        created_by_model: model_id.to_string(),
        kv_precision: MOBILE_KV_PRECISION.to_string(),
    }
}

// ============================================================================
// Invisible Forces & Smart Coaching Blueprints (6 New + uc1..uc6 Reconciliation)
// ============================================================================

/// Closed enum of the 6 sovereign Invisible-Forces & Smart-Coaching blueprints.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InvisibleForcesBlueprintId {
    /// Passive RX-only RTL-SDR (`24–1766 MHz`) + 3-axis magnetometer EMF & RFI navigator.
    InvisibleForcesNavigator,
    /// 16 kHz audible FFT + >=44.1/48 kHz ultrasonic check & IMU bearing vibration lab.
    AcousticVibrationLab,
    /// Passive BLE tracker & local Wi-Fi hygiene inspector (`<UNTRUSTED_SENSOR_PAYLOAD>`).
    PassiveNetBleHygiene,
    /// Barometric pressure delta, ambient lux glare & non-diagnostic comfort coach.
    EnvironmentalComfortCoach,
    /// Camera / Mirage-UI OCR quarantine (`<UNTRUSTED_VISION_OCR>`) & Fresh-Style field inspector.
    MirageFieldInspector,
    /// Messy-input forgiving productivity & micro-habit coach with 1-tap snooze & Undo.
    SmartHabitCoach,
}

impl InvisibleForcesBlueprintId {
    /// All 6 Invisible-Forces & Smart-Coaching blueprints in canonical order.
    pub const ALL: &'static [Self; 6] = &[
        Self::InvisibleForcesNavigator,
        Self::AcousticVibrationLab,
        Self::PassiveNetBleHygiene,
        Self::EnvironmentalComfortCoach,
        Self::MirageFieldInspector,
        Self::SmartHabitCoach,
    ];

    /// Stable wire `app_id` (`^[a-z0-9_-]{1,48}$`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvisibleForcesNavigator => "invisible_forces_navigator",
            Self::AcousticVibrationLab => "acoustic_vibration_lab",
            Self::PassiveNetBleHygiene => "passive_net_ble_hygiene",
            Self::EnvironmentalComfortCoach => "environmental_comfort_coach",
            Self::MirageFieldInspector => "mirage_field_inspector",
            Self::SmartHabitCoach => "smart_habit_coach",
        }
    }

    /// Resolve a blueprint ID string or short alias.
    pub fn from_str_id(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "invisible_forces_navigator" | "rf_navigator" | "rtl_sdr_navigator" => {
                Some(Self::InvisibleForcesNavigator)
            }
            "acoustic_vibration_lab" | "acoustic_lab" | "ultrasonic_lab" => {
                Some(Self::AcousticVibrationLab)
            }
            "passive_net_ble_hygiene" | "ble_hygiene" | "wifi_hygiene" => {
                Some(Self::PassiveNetBleHygiene)
            }
            "environmental_comfort_coach" | "comfort_coach" | "baro_lux" => {
                Some(Self::EnvironmentalComfortCoach)
            }
            "mirage_field_inspector" | "mirage_inspector" | "ocr_inspector" => {
                Some(Self::MirageFieldInspector)
            }
            "smart_habit_coach" | "habit_coach" | "smart_coach" => Some(Self::SmartHabitCoach),
            _ => None,
        }
    }

    /// High-level vertical category label.
    pub const fn category(self) -> &'static str {
        match self {
            Self::InvisibleForcesNavigator | Self::AcousticVibrationLab => {
                "invisible_forces_sensors"
            }
            Self::PassiveNetBleHygiene | Self::MirageFieldInspector => "field_hygiene_and_ocr",
            Self::EnvironmentalComfortCoach | Self::SmartHabitCoach => "coaching_and_wellness",
        }
    }

    /// Example single-sentence voice command that creates this blueprint on-device.
    pub const fn sample_voice_prompt(self) -> &'static str {
        match self {
            Self::InvisibleForcesNavigator => {
                "Open passive RX-only RTL-SDR spectrum and magnetometer EMF invisible forces navigator"
            }
            Self::AcousticVibrationLab => {
                "Launch 16 kHz acoustic FFT, 48 kHz ultrasonic check, and IMU vibration lab"
            }
            Self::PassiveNetBleHygiene => {
                "Scan passive BLE beacons and local Wi-Fi security hygiene inside untrusted quarantine"
            }
            Self::EnvironmentalComfortCoach => {
                "Track barometric pressure drops, ambient lux glare, and non-diagnostic comfort tips"
            }
            Self::MirageFieldInspector => {
                "Inspect camera Mirage OCR field labels inside untrusted quarantine fence"
            }
            Self::SmartHabitCoach => {
                "Open smart forgiving habit coach with messy input parsing, 1-tap snooze, and undo"
            }
        }
    }

    /// Optional local hardware peripherals enhanced by this blueprint.
    pub const fn optional_peripherals(self) -> &'static [&'static str] {
        match self {
            Self::InvisibleForcesNavigator => &["usb_host", "environment_sensors"],
            Self::AcousticVibrationLab => &["audio_mic", "environment_sensors"],
            Self::PassiveNetBleHygiene => &["ble_gatt"],
            Self::EnvironmentalComfortCoach => &["environment_sensors", "haptics"],
            Self::MirageFieldInspector => &["camera_optical"],
            Self::SmartHabitCoach => &["audio_mic", "haptics"],
        }
    }
}

/// Reconciliation descriptor linking a `uc1..uc6` discovery gap ID to runnable Rust blueprints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NovelUseCaseReconciliation {
    /// Canonical `uc1..uc6` discovery ID from `bench_substrate_novel_usecases_48.jsonl`.
    pub uc_id: String,
    /// Human-readable title.
    pub title: String,
    /// Primary runnable blueprint `app_id`.
    pub primary_blueprint_id: String,
    /// Companion blueprint `app_id`s supporting multi-sensor workflows.
    pub companion_blueprint_ids: Vec<String>,
    /// Required isolation/privacy tier (`L3_BURNABLE` or `L2_ENCRYPTED_VAULT`).
    pub privacy_tier: String,
    /// Confirms `0 B` cloud egress compliance.
    pub zero_egress_verified: bool,
}

/// Return the canonical reconciliation table mapping all `uc1..uc6` use cases to runnable blueprints.
pub fn list_uc1_to_uc6_reconciliations() -> Vec<NovelUseCaseReconciliation> {
    vec![
        NovelUseCaseReconciliation {
            uc_id: "uc1_paramedic_triage_offline".to_string(),
            title: "Offline Paramedic Triage & OCR Quarantine".to_string(),
            primary_blueprint_id: InvisibleForcesBlueprintId::MirageFieldInspector
                .as_str()
                .to_string(),
            companion_blueprint_ids: vec![InvisibleForcesBlueprintId::EnvironmentalComfortCoach
                .as_str()
                .to_string()],
            privacy_tier: "L3_BURNABLE".to_string(),
            zero_egress_verified: true,
        },
        NovelUseCaseReconciliation {
            uc_id: "uc2_civic_tenant_redliner_pq".to_string(),
            title: "Civic Tenant Contract Redliner & PQ Export".to_string(),
            primary_blueprint_id: InvisibleForcesBlueprintId::MirageFieldInspector
                .as_str()
                .to_string(),
            companion_blueprint_ids: vec![InvisibleForcesBlueprintId::SmartHabitCoach
                .as_str()
                .to_string()],
            privacy_tier: "L2_ENCRYPTED_VAULT".to_string(),
            zero_egress_verified: true,
        },
        NovelUseCaseReconciliation {
            uc_id: "uc3_offgrid_rf_microgrid_obd".to_string(),
            title: "Off-Grid RF, Microgrid & Acoustic Diagnostics".to_string(),
            primary_blueprint_id: InvisibleForcesBlueprintId::InvisibleForcesNavigator
                .as_str()
                .to_string(),
            companion_blueprint_ids: vec![InvisibleForcesBlueprintId::AcousticVibrationLab
                .as_str()
                .to_string()],
            privacy_tier: "L2_ENCRYPTED_VAULT".to_string(),
            zero_egress_verified: true,
        },
        NovelUseCaseReconciliation {
            uc_id: "uc4_pocket_to_desk_qwen4_lan".to_string(),
            title: "Pocket-to-Desk Private LAN & BLE Hygiene".to_string(),
            primary_blueprint_id: InvisibleForcesBlueprintId::PassiveNetBleHygiene
                .as_str()
                .to_string(),
            companion_blueprint_ids: vec![InvisibleForcesBlueprintId::SmartHabitCoach
                .as_str()
                .to_string()],
            privacy_tier: "L2_ENCRYPTED_VAULT".to_string(),
            zero_egress_verified: true,
        },
        NovelUseCaseReconciliation {
            uc_id: "uc5_neurodivergent_lowvision_a11y".to_string(),
            title: "Neurodivergent Low-Vision Smart Coach".to_string(),
            primary_blueprint_id: InvisibleForcesBlueprintId::SmartHabitCoach
                .as_str()
                .to_string(),
            companion_blueprint_ids: vec![InvisibleForcesBlueprintId::EnvironmentalComfortCoach
                .as_str()
                .to_string()],
            privacy_tier: "L2_ENCRYPTED_VAULT".to_string(),
            zero_egress_verified: true,
        },
        NovelUseCaseReconciliation {
            uc_id: "uc6_zerosignal_crisis_travel".to_string(),
            title: "Zero-Signal Crisis Travel & Environment Radar".to_string(),
            primary_blueprint_id: InvisibleForcesBlueprintId::EnvironmentalComfortCoach
                .as_str()
                .to_string(),
            companion_blueprint_ids: vec![InvisibleForcesBlueprintId::InvisibleForcesNavigator
                .as_str()
                .to_string()],
            privacy_tier: "L3_BURNABLE".to_string(),
            zero_egress_verified: true,
        },
    ]
}

/// Reconcile a `uc1..uc6` novel use-case identifier into its primary runnable [`UseCaseBlueprintSpec`].
pub fn reconcile_uc_blueprint(uc_id: &str, model_id: &str) -> Option<UseCaseBlueprintSpec> {
    let norm = uc_id.trim().to_ascii_lowercase();
    let rec = list_uc1_to_uc6_reconciliations()
        .into_iter()
        .find(|r| r.uc_id == norm || r.uc_id.starts_with(&format!("{norm}_")))?;
    let id = InvisibleForcesBlueprintId::from_str_id(&rec.primary_blueprint_id)?;
    Some(blueprint_spec_for_invisible_forces(id, model_id))
}

/// Return all 6 Invisible-Forces & Smart-Coaching blueprints with validated starting bundles.
pub fn invisible_forces_blueprints(model_id: &str) -> Vec<UseCaseBlueprintSpec> {
    InvisibleForcesBlueprintId::ALL
        .iter()
        .map(|&id| blueprint_spec_for_invisible_forces(id, model_id))
        .collect()
}

fn blueprint_spec_for_invisible_forces(
    id: InvisibleForcesBlueprintId,
    model_id: &str,
) -> UseCaseBlueprintSpec {
    let bundle = build_invisible_forces_bundle(id, model_id);
    UseCaseBlueprintSpec {
        blueprint_id: id.as_str().to_string(),
        title: bundle.title.clone(),
        category: id.category().to_string(),
        summary: bundle.description.clone(),
        sample_voice_prompt: id.sample_voice_prompt().to_string(),
        optional_peripherals: id
            .optional_peripherals()
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        layout_template: bundle
            .layout_template
            .unwrap_or(AppLayoutTemplate::DashboardGrid),
        accent_hex: bundle
            .accent_hex
            .clone()
            .unwrap_or_else(|| "#0F766E".to_string()),
        bundle,
    }
}

/// Match a natural-language prompt to one of the 6 Invisible-Forces / Smart-Coaching blueprints.
pub fn match_invisible_forces_blueprint_id(prompt: &str) -> Option<InvisibleForcesBlueprintId> {
    let lower = prompt.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }
    if let Some(exact) = InvisibleForcesBlueprintId::from_str_id(&lower) {
        return Some(exact);
    }
    let has = |terms: &[&str]| terms.iter().any(|t| lower.contains(t));
    if has(&[
        "rtl-sdr",
        "rtl_sdr",
        "invisible forces",
        "magnetometer",
        "emf",
        "rfi",
        "ads-b",
    ]) {
        return Some(InvisibleForcesBlueprintId::InvisibleForcesNavigator);
    }
    if has(&[
        "acoustic",
        "ultrasonic",
        "16 khz",
        "48 khz",
        "vibration",
        "bearing fft",
    ]) {
        return Some(InvisibleForcesBlueprintId::AcousticVibrationLab);
    }
    if has(&[
        "ble hygiene",
        "wi-fi hygiene",
        "wifi hygiene",
        "tracker tag",
        "passive ble",
    ]) {
        return Some(InvisibleForcesBlueprintId::PassiveNetBleHygiene);
    }
    if has(&[
        "barometric",
        "barometer",
        "lux",
        "glare",
        "comfort coach",
        "migraine",
    ]) {
        return Some(InvisibleForcesBlueprintId::EnvironmentalComfortCoach);
    }
    if has(&["mirage", "ocr", "field inspector", "quarantine fence"]) {
        return Some(InvisibleForcesBlueprintId::MirageFieldInspector);
    }
    if has(&[
        "smart coach",
        "habit coach",
        "messy input",
        "snooze",
        "undo",
    ]) {
        return Some(InvisibleForcesBlueprintId::SmartHabitCoach);
    }
    None
}

fn universal_aa_hex(seed_hex: &str) -> String {
    let seed = OklchColor::from_hex(seed_hex).unwrap_or_else(|| OklchColor::new(0.45, 0.14, 185.0));
    solve_universal_aa_accent(seed).1
}

/// Build the validated strictly-offline [`MicroAppBundle`] for an [`InvisibleForcesBlueprintId`].
pub fn build_invisible_forces_bundle(
    id: InvisibleForcesBlueprintId,
    model_id: &str,
) -> MicroAppBundle {
    let bundle = match id {
        InvisibleForcesBlueprintId::InvisibleForcesNavigator => build_if_navigator_bundle(model_id),
        InvisibleForcesBlueprintId::AcousticVibrationLab => build_if_acoustic_bundle(model_id),
        InvisibleForcesBlueprintId::PassiveNetBleHygiene => build_if_ble_wifi_bundle(model_id),
        InvisibleForcesBlueprintId::EnvironmentalComfortCoach => {
            build_if_env_comfort_bundle(model_id)
        }
        InvisibleForcesBlueprintId::MirageFieldInspector => build_if_mirage_bundle(model_id),
        InvisibleForcesBlueprintId::SmartHabitCoach => build_if_smart_coach_bundle(model_id),
    };
    debug_assert!(
        validate_micro_app_bundle(&bundle, PrivacyMode::SovereignDeviceOnly).is_ok(),
        "invisible-forces blueprint '{}' failed SovereignDeviceOnly validation",
        id.as_str()
    );
    bundle
}

fn build_if_navigator_bundle(model_id: &str) -> MicroAppBundle {
    let accent = universal_aa_hex("#0F766E");
    MicroAppBundle {
        id: "invisible_forces_navigator".to_string(),
        title: "Invisible Forces".to_string(),
        version: 1,
        description: "Passive RX-only RTL-SDR (24-1766 MHz) and 3-axis magnetometer EMF spectrum navigator with 0 B cloud egress.".to_string(),
        accent_hex: Some(accent),
        layout_template: Some(AppLayoutTemplate::DashboardGrid),
        ambient_curve: Some(AmbientCurveBackdrop {
            normalized_points: vec![0.20, 0.45, 0.35, 0.72, 0.48, 0.30],
            polarity: CurvePolarity::Flat,
            intensity: 0.12,
            observed_subject: Some("rx_spectrum_snr".to_string()),
            window_label: Some("RX".to_string()),
        }),
        swl_workflow: SwlMobileWorkflow {
            name: "invisible_forces_nav_wf".to_string(),
            triggers: vec![SwlTrigger::VoicePhrase {
                phrase: "scan spectrum".to_string(),
                action_id: "log_rf_scan".to_string(),
            }],
            actions: vec![
                SwlAction::AppendRecord {
                    id: "log_rf_scan".to_string(),
                    collection: "rf_scans".to_string(),
                    fields: vec![
                        "freq_mhz".to_string(),
                        "band_label".to_string(),
                        "peak_dbm".to_string(),
                    ],
                },
                SwlAction::ComputeSummary {
                    id: "count_rf_scans".to_string(),
                    source_collection: "rf_scans".to_string(),
                    target_metric: "scan_count".to_string(),
                    operation: SummaryOp::Count,
                },
                SwlAction::ExportLocalFile {
                    id: "export_rf_csv".to_string(),
                    collection: "rf_scans".to_string(),
                    format: ExportFormat::Csv,
                },
            ],
            guardrails: airgap_guardrails("ifnav"),
        },
        ui_tree: UiNode::VStack {
            id: "ifnav_root".to_string(),
            spacing: Some(12),
            children: vec![
                UiNode::Metric {
                    id: "met_rf_scans".to_string(),
                    label: "RX Scans".to_string(),
                    value_key: "scan_count".to_string(),
                    unit: Some("runs".to_string()),
                    trend_key: None,
                },
                UiNode::Card {
                    id: "card_rf_scan".to_string(),
                    title: "Passive RX Sweep".to_string(),
                    subtitle: Some("RX-only 24-1766 MHz".to_string()),
                    children: vec![
                        UiNode::Form {
                            id: "frm_rf_scan".to_string(),
                            title: None,
                            submit_action_id: "log_rf_scan".to_string(),
                            children: vec![
                                UiNode::NumberInput {
                                    id: "num_rf_mhz".to_string(),
                                    label: "Tune MHz".to_string(),
                                    field: "freq_mhz".to_string(),
                                    placeholder: Some("433.92".to_string()),
                                    min: Some(24.0),
                                    max: Some(1766.0),
                                    step: Some(0.1),
                                    unit: Some("MHz".to_string()),
                                },
                                UiNode::TextInput {
                                    id: "inp_rf_band".to_string(),
                                    field_key: "band_label".to_string(),
                                    label: "Band Note".to_string(),
                                    placeholder: Some("ISM 433 MHz".to_string()),
                                    multiline: false,
                                },
                                UiNode::Button {
                                    id: "btn_rf_submit".to_string(),
                                    label: "Log RX Scan".to_string(),
                                    action_id: "log_rf_scan".to_string(),
                                    style: Some("primary".to_string()),
                                },
                            ],
                        },
                        UiNode::Button {
                            id: "btn_rf_export".to_string(),
                            label: "Export CSV".to_string(),
                            action_id: "export_rf_csv".to_string(),
                            style: Some("primary".to_string()),
                        },
                    ],
                },
                UiNode::Table {
                    id: "tbl_rf_scans".to_string(),
                    title: Some("Spectrum Log".to_string()),
                    collection_key: "rf_scans".to_string(),
                    columns: vec![
                        TableColumn { key: "freq_mhz".to_string(), label: "MHz".to_string() },
                        TableColumn { key: "band_label".to_string(), label: "Band".to_string() },
                    ],
                },
            ],
        },
        created_by_model: model_id.to_string(),
        kv_precision: MOBILE_KV_PRECISION.to_string(),
    }
}

fn build_if_acoustic_bundle(model_id: &str) -> MicroAppBundle {
    let accent = universal_aa_hex("#1D4ED8");
    MicroAppBundle {
        id: "acoustic_vibration_lab".to_string(),
        title: "Acoustic & IMU Lab".to_string(),
        version: 1,
        description: "16 kHz audible FFT, >=44.1/48 kHz ultrasonic check, and 3-axis IMU vibration diagnostics offline.".to_string(),
        accent_hex: Some(accent),
        layout_template: Some(AppLayoutTemplate::TrackerLog),
        ambient_curve: None,
        swl_workflow: SwlMobileWorkflow {
            name: "acoustic_vib_wf".to_string(),
            triggers: vec![SwlTrigger::VoicePhrase {
                phrase: "log acoustic scan".to_string(),
                action_id: "log_acoustic".to_string(),
            }],
            actions: vec![
                SwlAction::AppendRecord {
                    id: "log_acoustic".to_string(),
                    collection: "acoustic_runs".to_string(),
                    fields: vec!["sample_rate_hz".to_string(), "peak_hz".to_string()],
                },
                SwlAction::ComputeSummary {
                    id: "count_acoustic".to_string(),
                    source_collection: "acoustic_runs".to_string(),
                    target_metric: "acoustic_count".to_string(),
                    operation: SummaryOp::Count,
                },
            ],
            guardrails: airgap_guardrails("aclab"),
        },
        ui_tree: UiNode::VStack {
            id: "aclab_root".to_string(),
            spacing: Some(12),
            children: vec![
                UiNode::Metric {
                    id: "met_ac_runs".to_string(),
                    label: "FFT Runs".to_string(),
                    value_key: "acoustic_count".to_string(),
                    unit: Some("runs".to_string()),
                    trend_key: None,
                },
                UiNode::Card {
                    id: "card_ac_log".to_string(),
                    title: "Acoustic & Vibration".to_string(),
                    subtitle: Some("Nyquist-verified DSP".to_string()),
                    children: vec![UiNode::Form {
                        id: "frm_ac".to_string(),
                        title: None,
                        submit_action_id: "log_acoustic".to_string(),
                        children: vec![
                            UiNode::NumberInput {
                                id: "num_ac_sr".to_string(),
                                label: "Rate Hz".to_string(),
                                field: "sample_rate_hz".to_string(),
                                placeholder: Some("48000".to_string()),
                                min: Some(8000.0),
                                max: Some(96000.0),
                                step: Some(1000.0),
                                unit: Some("Hz".to_string()),
                            },
                            UiNode::NumberInput {
                                id: "num_ac_pk".to_string(),
                                label: "Peak Hz".to_string(),
                                field: "peak_hz".to_string(),
                                placeholder: Some("440".to_string()),
                                min: Some(0.0),
                                max: Some(48000.0),
                                step: Some(10.0),
                                unit: Some("Hz".to_string()),
                            },
                            UiNode::Button {
                                id: "btn_ac_submit".to_string(),
                                label: "Log Acoustic Run".to_string(),
                                action_id: "log_acoustic".to_string(),
                                style: Some("primary".to_string()),
                            },
                        ],
                    }],
                },
                UiNode::Table {
                    id: "tbl_ac".to_string(),
                    title: Some("Acoustic History".to_string()),
                    collection_key: "acoustic_runs".to_string(),
                    columns: vec![
                        TableColumn { key: "sample_rate_hz".to_string(), label: "Rate".to_string() },
                        TableColumn { key: "peak_hz".to_string(), label: "Peak".to_string() },
                    ],
                },
            ],
        },
        created_by_model: model_id.to_string(),
        kv_precision: MOBILE_KV_PRECISION.to_string(),
    }
}

fn build_if_ble_wifi_bundle(model_id: &str) -> MicroAppBundle {
    let accent = universal_aa_hex("#0E7490");
    MicroAppBundle {
        id: "passive_net_ble_hygiene".to_string(),
        title: "BLE & Wi-Fi Hygiene".to_string(),
        version: 1,
        description: "Passive BLE tracker and local Wi-Fi posture inspector with <UNTRUSTED_SENSOR_PAYLOAD> quarantine.".to_string(),
        accent_hex: Some(accent),
        layout_template: Some(AppLayoutTemplate::TrackerLog),
        ambient_curve: None,
        swl_workflow: SwlMobileWorkflow {
            name: "ble_wifi_hygiene_wf".to_string(),
            triggers: vec![SwlTrigger::VoicePhrase {
                phrase: "check wireless hygiene".to_string(),
                action_id: "log_hygiene".to_string(),
            }],
            actions: vec![
                SwlAction::AppendRecord {
                    id: "log_hygiene".to_string(),
                    collection: "hygiene_audits".to_string(),
                    fields: vec!["kind".to_string(), "finding".to_string()],
                },
                SwlAction::ComputeSummary {
                    id: "count_hygiene".to_string(),
                    source_collection: "hygiene_audits".to_string(),
                    target_metric: "audit_count".to_string(),
                    operation: SummaryOp::Count,
                },
            ],
            guardrails: airgap_guardrails("blehyg"),
        },
        ui_tree: UiNode::VStack {
            id: "blehyg_root".to_string(),
            spacing: Some(12),
            children: vec![
                UiNode::Metric {
                    id: "met_hyg_cnt".to_string(),
                    label: "Audits".to_string(),
                    value_key: "audit_count".to_string(),
                    unit: Some("scans".to_string()),
                    trend_key: None,
                },
                UiNode::Card {
                    id: "card_hyg".to_string(),
                    title: "Passive Beacon Audit".to_string(),
                    subtitle: Some("Quarantined local scan".to_string()),
                    children: vec![UiNode::Form {
                        id: "frm_hyg".to_string(),
                        title: None,
                        submit_action_id: "log_hygiene".to_string(),
                        children: vec![
                            UiNode::SegmentedControl {
                                id: "seg_hyg_kind".to_string(),
                                label: "Radio".to_string(),
                                field: "kind".to_string(),
                                options: vec!["BLE".to_string(), "Wi-Fi".to_string()],
                                selected: Some("BLE".to_string()),
                                action_id: None,
                            },
                            UiNode::TextInput {
                                id: "inp_hyg_note".to_string(),
                                field_key: "finding".to_string(),
                                label: "Note".to_string(),
                                placeholder: Some("Clean posture".to_string()),
                                multiline: false,
                            },
                            UiNode::Button {
                                id: "btn_hyg_submit".to_string(),
                                label: "Save Audit".to_string(),
                                action_id: "log_hygiene".to_string(),
                                style: Some("primary".to_string()),
                            },
                        ],
                    }],
                },
                UiNode::Table {
                    id: "tbl_hyg".to_string(),
                    title: Some("Hygiene Ledger".to_string()),
                    collection_key: "hygiene_audits".to_string(),
                    columns: vec![
                        TableColumn { key: "kind".to_string(), label: "Type".to_string() },
                        TableColumn { key: "finding".to_string(), label: "Note".to_string() },
                    ],
                },
            ],
        },
        created_by_model: model_id.to_string(),
        kv_precision: MOBILE_KV_PRECISION.to_string(),
    }
}

fn build_if_env_comfort_bundle(model_id: &str) -> MicroAppBundle {
    let accent = universal_aa_hex("#115E59");
    MicroAppBundle {
        id: "environmental_comfort_coach".to_string(),
        title: "Comfort Radar".to_string(),
        version: 1,
        description: "Informational only — barometric pressure, ambient lux glare, and thermal comfort coaching with 0 B cloud egress.".to_string(),
        accent_hex: Some(accent),
        layout_template: Some(AppLayoutTemplate::FocusStage),
        ambient_curve: None,
        swl_workflow: SwlMobileWorkflow {
            name: "env_comfort_wf".to_string(),
            triggers: vec![SwlTrigger::VoicePhrase {
                phrase: "log comfort check".to_string(),
                action_id: "log_comfort".to_string(),
            }],
            actions: vec![
                SwlAction::AppendRecord {
                    id: "log_comfort".to_string(),
                    collection: "comfort_logs".to_string(),
                    fields: vec!["pressure_hpa".to_string(), "lux".to_string()],
                },
                SwlAction::ComputeSummary {
                    id: "count_comfort".to_string(),
                    source_collection: "comfort_logs".to_string(),
                    target_metric: "comfort_count".to_string(),
                    operation: SummaryOp::Count,
                },
            ],
            guardrails: airgap_guardrails("envcmf"),
        },
        ui_tree: UiNode::VStack {
            id: "envcmf_root".to_string(),
            spacing: Some(12),
            children: vec![
                UiNode::Metric {
                    id: "met_env_cnt".to_string(),
                    label: "Check-Ins".to_string(),
                    value_key: "comfort_count".to_string(),
                    unit: Some("logs".to_string()),
                    trend_key: None,
                },
                UiNode::Card {
                    id: "card_env".to_string(),
                    title: "Baro & Lux Check".to_string(),
                    subtitle: Some("Informational only".to_string()),
                    children: vec![UiNode::Form {
                        id: "frm_env".to_string(),
                        title: None,
                        submit_action_id: "log_comfort".to_string(),
                        children: vec![
                            UiNode::NumberInput {
                                id: "num_env_hpa".to_string(),
                                label: "Pressure hPa".to_string(),
                                field: "pressure_hpa".to_string(),
                                placeholder: Some("1013".to_string()),
                                min: Some(850.0),
                                max: Some(1080.0),
                                step: Some(1.0),
                                unit: Some("hPa".to_string()),
                            },
                            UiNode::NumberInput {
                                id: "num_env_lux".to_string(),
                                label: "Ambient Lux".to_string(),
                                field: "lux".to_string(),
                                placeholder: Some("350".to_string()),
                                min: Some(0.0),
                                max: Some(120_000.0),
                                step: Some(50.0),
                                unit: Some("lux".to_string()),
                            },
                            UiNode::Button {
                                id: "btn_env_submit".to_string(),
                                label: "Log Comfort".to_string(),
                                action_id: "log_comfort".to_string(),
                                style: Some("primary".to_string()),
                            },
                        ],
                    }],
                },
                UiNode::Table {
                    id: "tbl_env".to_string(),
                    title: Some("Environment Log".to_string()),
                    collection_key: "comfort_logs".to_string(),
                    columns: vec![
                        TableColumn { key: "pressure_hpa".to_string(), label: "hPa".to_string() },
                        TableColumn { key: "lux".to_string(), label: "Lux".to_string() },
                    ],
                },
            ],
        },
        created_by_model: model_id.to_string(),
        kv_precision: MOBILE_KV_PRECISION.to_string(),
    }
}

fn build_if_mirage_bundle(model_id: &str) -> MicroAppBundle {
    let accent = universal_aa_hex("#3730A3");
    MicroAppBundle {
        id: "mirage_field_inspector".to_string(),
        title: "Mirage Inspector".to_string(),
        version: 1,
        description: "On-device camera ROI OCR quarantine (<UNTRUSTED_VISION_OCR>) and Fresh-Style visual inspector.".to_string(),
        accent_hex: Some(accent),
        layout_template: Some(AppLayoutTemplate::TrackerLog),
        ambient_curve: None,
        swl_workflow: SwlMobileWorkflow {
            name: "mirage_field_wf".to_string(),
            triggers: vec![SwlTrigger::VoicePhrase {
                phrase: "log field inspection".to_string(),
                action_id: "log_mirage".to_string(),
            }],
            actions: vec![
                SwlAction::AppendRecord {
                    id: "log_mirage".to_string(),
                    collection: "inspections".to_string(),
                    fields: vec!["roi_label".to_string(), "palette".to_string()],
                },
                SwlAction::ComputeSummary {
                    id: "count_mirage".to_string(),
                    source_collection: "inspections".to_string(),
                    target_metric: "inspection_count".to_string(),
                    operation: SummaryOp::Count,
                },
            ],
            guardrails: airgap_guardrails("mirage"),
        },
        ui_tree: UiNode::VStack {
            id: "mirage_root".to_string(),
            spacing: Some(12),
            children: vec![
                UiNode::Metric {
                    id: "met_mir_cnt".to_string(),
                    label: "Inspections".to_string(),
                    value_key: "inspection_count".to_string(),
                    unit: Some("ROIs".to_string()),
                    trend_key: None,
                },
                UiNode::Card {
                    id: "card_mir".to_string(),
                    title: "Mirage OCR Fence".to_string(),
                    subtitle: Some("Tools disabled on OCR".to_string()),
                    children: vec![UiNode::Form {
                        id: "frm_mir".to_string(),
                        title: None,
                        submit_action_id: "log_mirage".to_string(),
                        children: vec![
                            UiNode::TextInput {
                                id: "inp_mir_roi".to_string(),
                                field_key: "roi_label".to_string(),
                                label: "ROI Label".to_string(),
                                placeholder: Some("vial_label".to_string()),
                                multiline: false,
                            },
                            UiNode::TextInput {
                                id: "inp_mir_pal".to_string(),
                                field_key: "palette".to_string(),
                                label: "Style".to_string(),
                                placeholder: Some("high_legibility".to_string()),
                                multiline: false,
                            },
                            UiNode::Button {
                                id: "btn_mir_submit".to_string(),
                                label: "Log ROI".to_string(),
                                action_id: "log_mirage".to_string(),
                                style: Some("primary".to_string()),
                            },
                        ],
                    }],
                },
                UiNode::Table {
                    id: "tbl_mir".to_string(),
                    title: Some("ROI History".to_string()),
                    collection_key: "inspections".to_string(),
                    columns: vec![
                        TableColumn { key: "roi_label".to_string(), label: "ROI".to_string() },
                        TableColumn { key: "palette".to_string(), label: "Style".to_string() },
                    ],
                },
            ],
        },
        created_by_model: model_id.to_string(),
        kv_precision: MOBILE_KV_PRECISION.to_string(),
    }
}

fn build_if_smart_coach_bundle(model_id: &str) -> MicroAppBundle {
    let accent = universal_aa_hex("#92400E");
    MicroAppBundle {
        id: "smart_habit_coach".to_string(),
        title: "Smart Coach".to_string(),
        version: 1,
        description: "Forgiving messy-input reminder & habit coach with better-way tips, 1-tap snooze, and bounded Undo.".to_string(),
        accent_hex: Some(accent),
        layout_template: Some(AppLayoutTemplate::FocusStage),
        ambient_curve: None,
        swl_workflow: SwlMobileWorkflow {
            name: "smart_coach_wf".to_string(),
            triggers: vec![SwlTrigger::VoicePhrase {
                phrase: "add smart reminder".to_string(),
                action_id: "add_coach_item".to_string(),
            }],
            actions: vec![
                SwlAction::AppendRecord {
                    id: "add_coach_item".to_string(),
                    collection: "coach_items".to_string(),
                    fields: vec!["title".to_string(), "due_hint".to_string()],
                },
                SwlAction::ComputeSummary {
                    id: "count_coach".to_string(),
                    source_collection: "coach_items".to_string(),
                    target_metric: "coach_count".to_string(),
                    operation: SummaryOp::Count,
                },
            ],
            guardrails: airgap_guardrails("smcoach"),
        },
        ui_tree: UiNode::VStack {
            id: "smcoach_root".to_string(),
            spacing: Some(12),
            children: vec![
                UiNode::Metric {
                    id: "met_coach_cnt".to_string(),
                    label: "Reminders".to_string(),
                    value_key: "coach_count".to_string(),
                    unit: Some("items".to_string()),
                    trend_key: None,
                },
                UiNode::Card {
                    id: "card_coach".to_string(),
                    title: "Quick Forgiving Capture".to_string(),
                    subtitle: Some("Shorthand & 1-tap Undo".to_string()),
                    children: vec![UiNode::Form {
                        id: "frm_coach".to_string(),
                        title: None,
                        submit_action_id: "add_coach_item".to_string(),
                        children: vec![
                            UiNode::TextInput {
                                id: "inp_coach_title".to_string(),
                                field_key: "title".to_string(),
                                label: "Quick Note".to_string(),
                                placeholder: Some("tmrw 9am dentist".to_string()),
                                multiline: false,
                            },
                            UiNode::TextInput {
                                id: "inp_coach_due".to_string(),
                                field_key: "due_hint".to_string(),
                                label: "When".to_string(),
                                placeholder: Some("tomorrow 9am".to_string()),
                                multiline: false,
                            },
                            UiNode::Button {
                                id: "btn_coach_submit".to_string(),
                                label: "Add Reminder".to_string(),
                                action_id: "add_coach_item".to_string(),
                                style: Some("primary".to_string()),
                            },
                        ],
                    }],
                },
                UiNode::Table {
                    id: "tbl_coach".to_string(),
                    title: Some("Active Reminders".to_string()),
                    collection_key: "coach_items".to_string(),
                    columns: vec![
                        TableColumn { key: "title".to_string(), label: "Note".to_string() },
                        TableColumn { key: "due_hint".to_string(), label: "When".to_string() },
                    ],
                },
            ],
        },
        created_by_model: model_id.to_string(),
        kv_precision: MOBILE_KV_PRECISION.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::peripherals::{
        AdapterPowerState, CameraInventorySummary, InterfaceStatus, OsPermissionStatus,
    };
    use crate::voice_router::{MobilePlatform, ThermalState};

    #[test]
    fn all_12_vertical_use_case_blueprints_validate_and_match_voice_prompts() {
        let specs = list_use_case_blueprints("lfm3-1.7b-gsq-1gb");
        assert_eq!(specs.len(), 12);

        for (spec, &id) in specs.iter().zip(UseCaseBlueprintId::ALL.iter()) {
            assert_eq!(spec.blueprint_id, id.as_str());
            validate_micro_app_bundle(&spec.bundle, PrivacyMode::SovereignDeviceOnly)
                .unwrap_or_else(|e| {
                    panic!("blueprint {} failed validation: {e}", spec.blueprint_id)
                });
            let matched = match_use_case_blueprint_id(&spec.sample_voice_prompt)
                .unwrap_or_else(|| panic!("sample prompt did not match {}", spec.blueprint_id));
            assert_eq!(matched, id);
        }
    }

    #[test]
    fn hardware_adaptive_recommender_and_ipad_nfc_substitution() {
        let ipad = MobileDeviceProfile {
            platform: MobilePlatform::Ios,
            total_ram_mb: 3_072,
            available_ram_mb: 1_833,
            ram_measured: true,
            performance_cores: 2,
            efficiency_cores: 4,
            has_metal: true,
            has_vulkan: false,
            thermal_state: ThermalState::Nominal,
            thermal_measured: true,
            low_power_mode: false,
            low_power_measured: true,
            privacy_mode: PrivacyMode::SovereignDeviceOnly,
        };
        let inv = DevicePeripheralInventory {
            platform: "ios".to_string(),
            os_version: "18.6".to_string(),
            probed_at_ms: 1,
            interfaces: vec![
                InterfaceStatus {
                    interface: PeripheralInterface::CameraOptical,
                    availability: InterfaceAvailability::Available,
                    permission: OsPermissionStatus::Granted,
                    detail: Some("Back camera".to_string()),
                },
                InterfaceStatus {
                    interface: PeripheralInterface::NfcNdef,
                    availability: InterfaceAvailability::HardwareAbsent,
                    permission: OsPermissionStatus::NotApplicable,
                    detail: Some("iPad lacks CoreNFC".to_string()),
                },
            ],
            sensor_names: vec![],
            ble_state: AdapterPowerState::On,
            nfc_state: AdapterPowerState::Unsupported,
            usb_host_supported: false,
            attached_usb_count: 0,
            strongbox_or_secure_enclave: true,
            hardware_biometric_enrolled: true,
            cameras: CameraInventorySummary {
                camera_count: 2,
                has_back_camera: true,
                has_front_camera: true,
                has_torch: false,
            },
            airgap_verified: false,
        };

        let recs = recommend_use_cases_for_device(&ipad, Some(&inv));
        assert_eq!(recs.len(), 12);
        let pet_rec = recs
            .iter()
            .find(|r| r.blueprint_id == "pet_health_vault")
            .unwrap();
        assert!(
            pet_rec
                .hardware_substitutions
                .iter()
                .any(|s| s.contains("camera_optical")),
            "expected iPad NFC->camera_optical substitution, got: {:?}",
            pet_rec.hardware_substitutions
        );
    }

    #[test]
    fn invisible_forces_6_blueprints_and_uc1_to_uc6_pass_oracle_and_validation() {
        // Original 12 blueprints remain intact.
        assert_eq!(UseCaseBlueprintId::ALL.len(), 12);
        assert_eq!(list_use_case_blueprints("lfm3-1.7b-gsq-1gb").len(), 12);

        let specs = invisible_forces_blueprints("lfm3-1.7b-gsq-1gb");
        assert_eq!(specs.len(), 6);

        for (spec, &id) in specs.iter().zip(InvisibleForcesBlueprintId::ALL.iter()) {
            assert_eq!(spec.blueprint_id, id.as_str());
            validate_micro_app_bundle(&spec.bundle, PrivacyMode::SovereignDeviceOnly)
                .unwrap_or_else(|e| {
                    panic!(
                        "invisible-forces blueprint {} failed validation: {e}",
                        spec.blueprint_id
                    )
                });
            let oracle = crate::app_archetype_catalog::run_full_ui_validation_oracle(
                &spec.bundle,
                None,
                None,
            );
            assert!(
                oracle.ok,
                "blueprint '{}' failed 5-viewport x 4-theme UI oracle: {:?}",
                spec.blueprint_id, oracle.errors
            );
            assert_eq!(oracle.viewports_passed, 5);
            let matched = match_invisible_forces_blueprint_id(&spec.sample_voice_prompt)
                .unwrap_or_else(|| panic!("sample prompt did not match {}", spec.blueprint_id));
            assert_eq!(matched, id);
        }

        let reconciliations = list_uc1_to_uc6_reconciliations();
        assert_eq!(reconciliations.len(), 6);
        for rec in &reconciliations {
            assert!(rec.zero_egress_verified);
            let spec = reconcile_uc_blueprint(&rec.uc_id, "lfm3-1.7b-gsq-1gb")
                .unwrap_or_else(|| panic!("uc '{}' must reconcile", rec.uc_id));
            assert_eq!(spec.blueprint_id, rec.primary_blueprint_id);
        }
    }
}
