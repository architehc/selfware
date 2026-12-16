//! Pure-Rust 100-App Parametric Archetype Catalog, Device-Specific Capability Binding,
//! Perceptual OKLCH Color-Harmony & WCAG 2.1 Solver, Typography/Shape Genomes,
//! Semantic Object Sculptor (`sculpt_ui_surface`), and Headless 5-Viewport Stage 1–3 UI Oracle.
//!
//! Zero external crate dependencies beyond `selfware-mobile`'s existing `serde`/`serde_json`/
//! `thiserror` core. Every built archetype and every sculpted bundle is strictly declarative,
//! offline-only (`0 B` cloud egress), and verified across:
//! 1. **Stage 1 (Schema & Security)**: [`validate_micro_app_bundle`] under
//!    [`PrivacyMode::SovereignDeviceOnly`].
//! 2. **Stage 2 (WCAG 2.1 Contrast & Static HIG/M3 Guidelines)**:
//!    [`audit_micro_app_layout_guidelines`] across all 4 canonical themes (`dark`, `light`,
//!    `night_recovery`, `hc_a11y`).
//! 3. **Stage 3 (Headless 5-Viewport Geometry Oracle)**:
//!    [`audit_rendered_viewport_geometry`] across compact Android (`360×800`), compact Android
//!    a11y (`fontScale=2.0`), flagship iOS (`393×852`), foldable/tablet (`1024×768`), and
//!    mirrored RTL iOS (`393×852`, `is_rtl=true`).

use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use thiserror::Error;

use crate::layout::{
    resolve_grid_columns, resolve_node_span, AppLayoutTemplate, ResponsiveColumns, ResponsiveSpan,
    SafeAreaInsets, ViewportClass, ViewportMetrics,
};
use crate::layout_validator::{
    audit_micro_app_all_themes, audit_micro_app_layout_guidelines,
    audit_rendered_viewport_geometry, contrast_ratio_hex, parse_hex_rgb, relative_luminance_hex,
    LayoutAuditReport, LayoutAuditTheme, RenderedLayoutNode, ViewportLayoutSnapshot,
    ViewportPlatform, WCAG_AAA_HC_A11Y_CONTRAST_MIN, WCAG_AA_BODY_CONTRAST_MIN,
    WCAG_AA_UI_ACCENT_CONTRAST_MIN,
};
use crate::micro_app::{
    validate_micro_app_bundle, AmbientCurveBackdrop, CurvePolarity, ExportFormat, GuardrailCheck,
    GuardrailRule, MicroAppBundle, MicroAppError, SummaryOp, SwlAction, SwlMobileWorkflow,
    SwlTrigger, TabItem, TableColumn, UiNode, MAX_UI_NODE_COUNT,
};
use crate::privacy::PrivacyMode;

/// Exact count of canonical app archetypes shipped in the parametric catalog (`10 × 10`).
pub const CANONICAL_ARCHETYPE_COUNT: usize = 100;

/// Exact count of canonical archetype families (`F1..=F10`).
pub const CANONICAL_FAMILY_COUNT: usize = 10;

/// Exact count of canonical viewports evaluated by [`run_full_ui_validation_oracle`].
pub const CANONICAL_ORACLE_VIEWPORT_COUNT: usize = 5;

/// Typed errors returned by archetype recall, UI sculpting, and theme solving operations.
#[derive(Debug, Error, Clone, PartialEq)]
pub enum AppArchetypeError {
    /// Requested archetype identifier does not match any of the 100 canonical archetypes.
    #[error("unknown app archetype '{archetype_id}'")]
    UnknownArchetype {
        /// Unknown identifier supplied by caller.
        archetype_id: String,
    },
    /// Unknown palette preset name.
    #[error("unknown palette preset '{palette}'")]
    UnknownPalette {
        /// Unknown palette token.
        palette: String,
    },
    /// Unknown or malformed color-tune operation or hex string.
    #[error("invalid color_tune value '{value}': {reason}")]
    InvalidColorTune {
        /// Rejected input string.
        value: String,
        /// Explanation of expected format.
        reason: String,
    },
    /// Unknown typography genome identifier.
    #[error("unknown font_pair genome '{font_pair}'")]
    UnknownFontPair {
        /// Unknown font pair token.
        font_pair: String,
    },
    /// Unknown layout density token.
    #[error("unknown layout density '{density}'")]
    UnknownDensity {
        /// Unknown density token.
        density: String,
    },
    /// Unknown corner radius preset token.
    #[error("unknown corner radius preset '{radius}'")]
    UnknownRadius {
        /// Unknown radius token.
        radius: String,
    },
    /// Unknown surface material finish token.
    #[error("unknown surface_material '{surface_material}'")]
    UnknownSurfaceMaterial {
        /// Unknown surface material token.
        surface_material: String,
    },
    /// Unknown full-pixel spatial canvas mode token.
    #[error("unknown spatial_mode '{spatial_mode}'")]
    UnknownSpatialMode {
        /// Unknown spatial canvas mode token.
        spatial_mode: String,
    },
    /// Unknown polymorphic data view lens token.
    #[error("unknown view_lens '{view_lens}'")]
    UnknownViewLens {
        /// Unknown polymorphic view lens token.
        view_lens: String,
    },
    /// Unknown or unsupported semantic `object_action` token.
    #[error("unknown object_action '{action}'")]
    UnknownObjectAction {
        /// Unknown object action name.
        action: String,
    },
    /// Requested sculpt operation could not be satisfied (e.g., `undo` with no history, or max nodes reached).
    #[error("sculpt operation rejected: {reason}")]
    SculptRejected {
        /// Human-readable reason for rejection.
        reason: String,
    },
    /// Resulting bundle failed Stage 1 schema/security validation.
    #[error("micro-app validation error: {0}")]
    MicroApp(#[from] MicroAppError),
}

// ============================================================================
// 1. Canonical 10 Families & 15 Device-Specific Hardware Capabilities
// ============================================================================

/// The 10 canonical families spanning consumer, productivity, SaaS, finance, health,
/// media, travel, home, learning, and IoT/developer micro-apps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArchetypeFamily {
    /// F1: Visual timelines, focused tasks, GTD inboxes, calendars, timeblocking, and study studios.
    ProductivityTime,
    /// F2: CRM pipelines, ticket triage, campaign HUDs, sprints, relational grids, MRR, bookings, contracts.
    SaasRevopsWork,
    /// F3: Net worth ledgers, zero-based budgets, split bills, multi-FX, OCR receipts, renewals, PQ wallets.
    FinanceLedgerPq,
    /// F4: Recovery readiness, run/gym logs, macros, barcode scanning, hydration, fasting, breathwork, meds.
    HealthFitnessBio,
    /// F5: Mood journals, encrypted photo diaries, calm digests, meeting minutes, voice briefs, family boards.
    JournalCalmComms,
    /// F6: Offline audio decks, podcasts, tactile cameras, EXIF sorting, beat pads, recipes, play canvases.
    MediaAudioCreative,
    /// F7: Boarding/gate trackers, trip footprints, itineraries, packing, offline GPX, transit, weather, EV logs.
    TravelMapsWeather,
    /// F8: Categorized groceries, pantry expiry, capsule wardrobes, warranties, wishlists, plants, pets, tasting.
    ShoppingHomeLife,
    /// F9: Spaced repetition, language drills, flash match, Cornell notes, guitar tuner, reading, chess, STEM.
    LearningMusicStudy,
    /// F10: Smart-home Matter/LAN grids, OCR PDF desk, BLE sensors, decibel/lux lab, PR diffs, ops, SQLite, local LLM HUD.
    IotHardwareDev,
}

impl ArchetypeFamily {
    /// Canonical ordered list of all 10 archetype families.
    pub const ALL: [Self; CANONICAL_FAMILY_COUNT] = [
        Self::ProductivityTime,
        Self::SaasRevopsWork,
        Self::FinanceLedgerPq,
        Self::HealthFitnessBio,
        Self::JournalCalmComms,
        Self::MediaAudioCreative,
        Self::TravelMapsWeather,
        Self::ShoppingHomeLife,
        Self::LearningMusicStudy,
        Self::IotHardwareDev,
    ];

    /// Canonical `snake_case` wire name for this family.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ProductivityTime => "productivity_time",
            Self::SaasRevopsWork => "saas_revops_work",
            Self::FinanceLedgerPq => "finance_ledger_pq",
            Self::HealthFitnessBio => "health_fitness_bio",
            Self::JournalCalmComms => "journal_calm_comms",
            Self::MediaAudioCreative => "media_audio_creative",
            Self::TravelMapsWeather => "travel_maps_weather",
            Self::ShoppingHomeLife => "shopping_home_life",
            Self::LearningMusicStudy => "learning_music_study",
            Self::IotHardwareDev => "iot_hardware_dev",
        }
    }

    /// Parse a family wire name (case-insensitive, tolerant of hyphens).
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "productivity_time" | "f1" | "productivity" => Some(Self::ProductivityTime),
            "saas_revops_work" | "f2" | "saas" | "revops" => Some(Self::SaasRevopsWork),
            "finance_ledger_pq" | "f3" | "finance" | "ledger" => Some(Self::FinanceLedgerPq),
            "health_fitness_bio" | "f4" | "health" | "fitness" => Some(Self::HealthFitnessBio),
            "journal_calm_comms" | "f5" | "journal" | "comms" => Some(Self::JournalCalmComms),
            "media_audio_creative" | "f6" | "media" | "creative" => Some(Self::MediaAudioCreative),
            "travel_maps_weather" | "f7" | "travel" | "weather" => Some(Self::TravelMapsWeather),
            "shopping_home_life" | "f8" | "shopping" | "home" => Some(Self::ShoppingHomeLife),
            "learning_music_study" | "f9" | "learning" | "study" => Some(Self::LearningMusicStudy),
            "iot_hardware_dev" | "f10" | "iot" | "hardware" | "dev" => Some(Self::IotHardwareDev),
            _ => None,
        }
    }
}

/// Device-specific hardware, OS, and sovereign capability bindings across iOS, Android, and Web.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceSpecificFeature {
    /// iOS Live Activities & Dynamic Island ambient glanceable timer/status pill.
    LiveActivityDynamicIsland,
    /// iOS CoreHaptics tactile Taptic Engine waveform feedback.
    CoreHaptics,
    /// iOS Apple Vision on-device OCR, receipt parsing, and document scanning.
    AppleVisionOcr,
    /// iOS CoreMotion barometric altimeter & pressure delta tracking.
    CoreMotionBarometer,
    /// iPadOS Apple Pencil low-latency ProMotion 120 Hz markup & canvas.
    ApplePencilProMotion,
    /// Apple Secure Enclave hardware-backed post-quantum key sealing.
    SecureEnclavePq,
    /// Android 12+ Material You dynamic wallpaper tonal color extraction.
    MaterialYouDynamicColor,
    /// Android ML Kit strictly-on-device barcode, QR, and text OCR scanner.
    MlKitBarcodeOcr,
    /// Android foldable / large-screen dual-pane hinge-aware workspace layout.
    FoldableDualPane,
    /// Android Health Connect & Bluetooth Low Energy GATT sensor ingestion.
    HealthConnectBleGatt,
    /// Android NFC NDEF tap-to-trigger tag read/write automation.
    NfcNdefTrigger,
    /// Android hardware StrongBox Keystore / Seed Vault HSM attestation.
    StrongBoxKeystore,
    /// Strictly on-device offline speech-to-text voice capture (`0 B` egress).
    OfflineSttVoice,
    /// Browser WebGPU studio grid acceleration (`128 MiB` storage buffer safe).
    WebGpuStudioGrid,
    /// Strictly local AES-256-GCM encrypted `.swzip` portable archive export.
    LocalEncryptedSwzip,
}

impl DeviceSpecificFeature {
    /// All 15 canonical device-specific features in deterministic order.
    pub const ALL: [Self; 15] = [
        Self::LiveActivityDynamicIsland,
        Self::CoreHaptics,
        Self::AppleVisionOcr,
        Self::CoreMotionBarometer,
        Self::ApplePencilProMotion,
        Self::SecureEnclavePq,
        Self::MaterialYouDynamicColor,
        Self::MlKitBarcodeOcr,
        Self::FoldableDualPane,
        Self::HealthConnectBleGatt,
        Self::NfcNdefTrigger,
        Self::StrongBoxKeystore,
        Self::OfflineSttVoice,
        Self::WebGpuStudioGrid,
        Self::LocalEncryptedSwzip,
    ];

    /// Canonical `snake_case` wire identifier.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LiveActivityDynamicIsland => "live_activity_dynamic_island",
            Self::CoreHaptics => "core_haptics",
            Self::AppleVisionOcr => "apple_vision_ocr",
            Self::CoreMotionBarometer => "core_motion_barometer",
            Self::ApplePencilProMotion => "apple_pencil_pro_motion",
            Self::SecureEnclavePq => "secure_enclave_pq",
            Self::MaterialYouDynamicColor => "material_you_dynamic_color",
            Self::MlKitBarcodeOcr => "ml_kit_barcode_ocr",
            Self::FoldableDualPane => "foldable_dual_pane",
            Self::HealthConnectBleGatt => "health_connect_ble_gatt",
            Self::NfcNdefTrigger => "nfc_ndef_trigger",
            Self::StrongBoxKeystore => "strongbox_keystore",
            Self::OfflineSttVoice => "offline_stt_voice",
            Self::WebGpuStudioGrid => "webgpu_studio_grid",
            Self::LocalEncryptedSwzip => "local_encrypted_swzip",
        }
    }

    /// Honest default fallback guidance when this hardware/OS capability is unavailable on a target device.
    pub const fn default_fallback(self) -> &'static str {
        match self {
            Self::LiveActivityDynamicIsland => {
                "Degrades to in-app pinned timer banner or OS local notification."
            }
            Self::CoreHaptics => {
                "Degrades to subtle visual pulse animation or standard OS vibration."
            }
            Self::AppleVisionOcr => {
                "Degrades to Android ML Kit on-device OCR or local file/manual entry."
            }
            Self::CoreMotionBarometer => {
                "Degrades to manual barometric hPa input or local sensor log entry."
            }
            Self::ApplePencilProMotion => {
                "Degrades to touch-friendly 60/120 Hz canvas controls and checklist markup."
            }
            Self::SecureEnclavePq => {
                "Degrades to StrongBox Keystore or software-sealed AES-256-GCM + ML-KEM-768 vault."
            }
            Self::MaterialYouDynamicColor => {
                "Degrades to closed-loop OKLCH semantic palette tokens."
            }
            Self::MlKitBarcodeOcr => {
                "Degrades to Apple Vision on-device OCR or manual code/text entry."
            }
            Self::FoldableDualPane => {
                "Degrades to responsive single-pane VStack with adaptive card spacing."
            }
            Self::HealthConnectBleGatt => {
                "Degrades to foreground manual biometric logging or local CSV import."
            }
            Self::NfcNdefTrigger => {
                "Degrades to local QR code scan or 1-tap quick-action trigger button."
            }
            Self::StrongBoxKeystore => {
                "Degrades to Apple Secure Enclave or software-backed AES-256-GCM vault sealing."
            }
            Self::OfflineSttVoice => {
                "Degrades to keyboard quick-add form and command palette (`no_stt`)."
            }
            Self::WebGpuStudioGrid => {
                "Degrades to native SwiftUI/Compose grid or WASM SIMD128 CPU layout."
            }
            Self::LocalEncryptedSwzip => {
                "Exports local encrypted .swzip archive inside sandboxed vault storage."
            }
        }
    }
}

/// Honest runtime binding outcome for a single [`DeviceSpecificFeature`] on a target `device_group`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceCapabilityBinding {
    /// Device feature identifier.
    pub feature: DeviceSpecificFeature,
    /// `true` iff the target `device_group` natively supports this feature without degradation.
    pub active: bool,
    /// Human-readable explanation of active hardware binding or honest fallback behavior.
    pub status_note: String,
}

/// Complete capability resolution summary for an archetype on a specific `device_group`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceCapabilityReport {
    /// Canonical or supplied target device group identifier (e.g., `"dg1_iphone_pro_metal"`).
    pub device_group: String,
    /// Features natively active on this `device_group`.
    pub active_features: Vec<DeviceSpecificFeature>,
    /// Features unavailable on this `device_group` that honestly degrade to safe fallbacks.
    pub degraded_features: Vec<DeviceSpecificFeature>,
    /// Detailed per-feature binding notes for auditability and UI HUD display.
    pub bindings: Vec<DeviceCapabilityBinding>,
}

/// Normalize a device group identifier into its canonical capability class and evaluate
/// whether a [`DeviceSpecificFeature`] is genuinely supported on that hardware/OS profile.
///
/// Follows `AGENTS.md` Rule 3 ("Honest status over optimistic success"): never marks iOS-only
/// capabilities active on Android/Web, never marks NFC or StrongBox active on budget 4 GB
/// Android or browser targets, and never marks `OfflineSttVoice` active on `no_stt` targets.
pub fn device_group_supports_feature(device_group: &str, feature: DeviceSpecificFeature) -> bool {
    let dg = device_group.trim().to_ascii_lowercase();
    match dg.as_str() {
        // Flagship iPhone Pro (Metal / SME2 / Dynamic Island / Taptic / Vision / Barometer / Secure Enclave)
        "dg1_iphone_pro_metal" | "dg3_ios_flagship_sme2" => matches!(
            feature,
            DeviceSpecificFeature::LiveActivityDynamicIsland
                | DeviceSpecificFeature::CoreHaptics
                | DeviceSpecificFeature::AppleVisionOcr
                | DeviceSpecificFeature::CoreMotionBarometer
                | DeviceSpecificFeature::SecureEnclavePq
                | DeviceSpecificFeature::OfflineSttVoice
                | DeviceSpecificFeature::LocalEncryptedSwzip
        ),
        // Mid-tier iPhone (no Dynamic Island guaranteed on older notches, still Taptic + Vision + Barometer + SE)
        "dg2_ios_mid_iphone" => matches!(
            feature,
            DeviceSpecificFeature::CoreHaptics
                | DeviceSpecificFeature::AppleVisionOcr
                | DeviceSpecificFeature::CoreMotionBarometer
                | DeviceSpecificFeature::SecureEnclavePq
                | DeviceSpecificFeature::OfflineSttVoice
                | DeviceSpecificFeature::LocalEncryptedSwzip
        ),
        // iPad Pro M4/M5 (Apple Pencil + ProMotion 120Hz, Vision OCR, Barometer, SE; no Dynamic Island/Taptic/NFC)
        "dg4_ios_pro_tablet_m5" => matches!(
            feature,
            DeviceSpecificFeature::ApplePencilProMotion
                | DeviceSpecificFeature::AppleVisionOcr
                | DeviceSpecificFeature::CoreMotionBarometer
                | DeviceSpecificFeature::SecureEnclavePq
                | DeviceSpecificFeature::OfflineSttVoice
                | DeviceSpecificFeature::LocalEncryptedSwzip
        ),
        // Floor 3 GB iPad (Vision OCR, SE, STT, swzip; no Dynamic Island, no ProMotion Pencil, no Barometer)
        "dg1_ios_floor_tablet" => matches!(
            feature,
            DeviceSpecificFeature::AppleVisionOcr
                | DeviceSpecificFeature::SecureEnclavePq
                | DeviceSpecificFeature::OfflineSttVoice
                | DeviceSpecificFeature::LocalEncryptedSwzip
        ),
        // Android Flagship Qualcomm / Vulkan / Adreno 840 / Seeker HSM (Full Android M3 + MLKit + Foldable + BLE + NFC + StrongBox)
        "dg4_android_flagship_qcom"
        | "dg7_android_flagship_vulkan"
        | "dg8_android_adreno840_guard"
        | "dg9_android_seeker_hsm" => matches!(
            feature,
            DeviceSpecificFeature::MaterialYouDynamicColor
                | DeviceSpecificFeature::MlKitBarcodeOcr
                | DeviceSpecificFeature::FoldableDualPane
                | DeviceSpecificFeature::HealthConnectBleGatt
                | DeviceSpecificFeature::NfcNdefTrigger
                | DeviceSpecificFeature::StrongBoxKeystore
                | DeviceSpecificFeature::OfflineSttVoice
                | DeviceSpecificFeature::LocalEncryptedSwzip
        ),
        // Android MediaTek Dimensity tablets/phones (no NFC per v4.6 spec, has Material You + MLKit + DualPane + BLE + StrongBox + STT)
        "dg10_android_mediatek_dimensity" => matches!(
            feature,
            DeviceSpecificFeature::MaterialYouDynamicColor
                | DeviceSpecificFeature::MlKitBarcodeOcr
                | DeviceSpecificFeature::FoldableDualPane
                | DeviceSpecificFeature::HealthConnectBleGatt
                | DeviceSpecificFeature::StrongBoxKeystore
                | DeviceSpecificFeature::OfflineSttVoice
                | DeviceSpecificFeature::LocalEncryptedSwzip
        ),
        // Android Budget 4 GB / Floor Tablet (honest degradation: no NFC, no StrongBox, no Foldable DualPane, no background HealthConnect BLE)
        "dg7_android_budget_4gb" | "dg5_android_floor_tablet" => matches!(
            feature,
            DeviceSpecificFeature::MaterialYouDynamicColor
                | DeviceSpecificFeature::MlKitBarcodeOcr
                | DeviceSpecificFeature::OfflineSttVoice
                | DeviceSpecificFeature::LocalEncryptedSwzip
        ),
        // Android Legacy non-GMS (`no_stt` in v4.6 spec, no StrongBox/Foldable)
        "dg6_android_legacy_nongms" => matches!(
            feature,
            DeviceSpecificFeature::MlKitBarcodeOcr
                | DeviceSpecificFeature::NfcNdefTrigger
                | DeviceSpecificFeature::LocalEncryptedSwzip
        ),
        // Browser WebGPU 128 MiB (`no_stt`, `no_nfc`, WebGPU studio grid + local encrypted swzip)
        "dg11_web_webgpu_128m" => matches!(
            feature,
            DeviceSpecificFeature::WebGpuStudioGrid | DeviceSpecificFeature::LocalEncryptedSwzip
        ),
        // Browser WASM SIMD128 CPU-only (`no_stt`, `no_nfc`, no WebGPU -> strictly swzip local archive)
        "dg12_web_wasm_simd_cpu" => matches!(feature, DeviceSpecificFeature::LocalEncryptedSwzip),
        // Fallback platform classification for custom/generic device strings
        other => {
            if other.contains("webgpu") {
                matches!(
                    feature,
                    DeviceSpecificFeature::WebGpuStudioGrid
                        | DeviceSpecificFeature::LocalEncryptedSwzip
                )
            } else if other.contains("web") || other.contains("wasm") || other.contains("browser") {
                matches!(feature, DeviceSpecificFeature::LocalEncryptedSwzip)
            } else if other.contains("ipad") {
                matches!(
                    feature,
                    DeviceSpecificFeature::ApplePencilProMotion
                        | DeviceSpecificFeature::AppleVisionOcr
                        | DeviceSpecificFeature::SecureEnclavePq
                        | DeviceSpecificFeature::OfflineSttVoice
                        | DeviceSpecificFeature::LocalEncryptedSwzip
                )
            } else if other.contains("iphone") || other.contains("ios") {
                matches!(
                    feature,
                    DeviceSpecificFeature::LiveActivityDynamicIsland
                        | DeviceSpecificFeature::CoreHaptics
                        | DeviceSpecificFeature::AppleVisionOcr
                        | DeviceSpecificFeature::CoreMotionBarometer
                        | DeviceSpecificFeature::SecureEnclavePq
                        | DeviceSpecificFeature::OfflineSttVoice
                        | DeviceSpecificFeature::LocalEncryptedSwzip
                )
            } else if other.contains("budget") || other.contains("4gb") || other.contains("floor") {
                matches!(
                    feature,
                    DeviceSpecificFeature::MaterialYouDynamicColor
                        | DeviceSpecificFeature::MlKitBarcodeOcr
                        | DeviceSpecificFeature::OfflineSttVoice
                        | DeviceSpecificFeature::LocalEncryptedSwzip
                )
            } else if other.contains("android")
                || other.contains("pixel")
                || other.contains("galaxy")
                || other.contains("qcom")
            {
                matches!(
                    feature,
                    DeviceSpecificFeature::MaterialYouDynamicColor
                        | DeviceSpecificFeature::MlKitBarcodeOcr
                        | DeviceSpecificFeature::FoldableDualPane
                        | DeviceSpecificFeature::HealthConnectBleGatt
                        | DeviceSpecificFeature::NfcNdefTrigger
                        | DeviceSpecificFeature::StrongBoxKeystore
                        | DeviceSpecificFeature::OfflineSttVoice
                        | DeviceSpecificFeature::LocalEncryptedSwzip
                )
            } else {
                // Unknown device: honestly report only universal offline encrypted archive & local STT.
                matches!(
                    feature,
                    DeviceSpecificFeature::OfflineSttVoice
                        | DeviceSpecificFeature::LocalEncryptedSwzip
                )
            }
        }
    }
}

/// Resolve an archetype's requested [`DeviceSpecificFeature`] list against a concrete `device_group`.
pub fn resolve_device_capabilities(
    device_group: &str,
    requested: &[DeviceSpecificFeature],
) -> DeviceCapabilityReport {
    let normalized_dg = if device_group.trim().is_empty() {
        "dg1_iphone_pro_metal".to_string()
    } else {
        device_group.trim().to_string()
    };
    let mut active_features = Vec::new();
    let mut degraded_features = Vec::new();
    let mut bindings = Vec::new();
    let mut seen = BTreeSet::new();

    for &feat in requested {
        if !seen.insert(feat) {
            continue;
        }
        let active = device_group_supports_feature(&normalized_dg, feat);
        if active {
            active_features.push(feat);
            bindings.push(DeviceCapabilityBinding {
                feature: feat,
                active: true,
                status_note: format!("Active natively on '{normalized_dg}'."),
            });
        } else {
            degraded_features.push(feat);
            bindings.push(DeviceCapabilityBinding {
                feature: feat,
                active: false,
                status_note: format!(
                    "Unavailable on '{normalized_dg}'. {}",
                    feat.default_fallback()
                ),
            });
        }
    }

    DeviceCapabilityReport {
        device_group: normalized_dg,
        active_features,
        degraded_features,
        bindings,
    }
}

// ============================================================================
// 2. Perceptual OKLCH Color-Harmony & Closed-Loop WCAG 2.1 Contrast Solver
// ============================================================================

/// Perceptual color in Björn Ottosson's OKLCH cylindrical color space (`L ∈ [0,1]`, `C >= 0`, `H ∈ [0,360)`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct OklchColor {
    /// Perceptual lightness (`0.0` = black, `1.0` = white).
    pub l: f64,
    /// Perceptual chroma (`0.0` = achromatic gray, typical sRGB accents `0.04..=0.28`).
    pub c: f64,
    /// Perceptual hue angle in degrees `[0.0, 360.0)`.
    pub h: f64,
}

#[inline]
fn srgb_u8_to_linear(u: u8) -> f64 {
    let s = f64::from(u) / 255.0;
    if s <= 0.04045 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

#[inline]
fn linear_to_srgb_u8(lin: f64) -> u8 {
    let clamped = lin.clamp(0.0, 1.0);
    let s = if clamped <= 0.003_130_8 {
        12.92 * clamped
    } else {
        1.055 * clamped.powf(1.0 / 2.4) - 0.055
    };
    (s.clamp(0.0, 1.0) * 255.0).round().clamp(0.0, 255.0) as u8
}

/// Convert linear sRGB `(r, g, b)` to Oklab `(L, a, b)`.
#[inline]
fn linear_srgb_to_oklab(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
    let l = 0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b;
    let m = 0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b;
    let s = 0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b;

    let l_ = l.cbrt();
    let m_ = m.cbrt();
    let s_ = s.cbrt();

    let cap_l = 0.210_454_255_3 * l_ + 0.793_617_785_0 * m_ - 0.004_072_046_8 * s_;
    let a = 1.977_998_495_1 * l_ - 2.428_592_205_0 * m_ + 0.450_593_709_9 * s_;
    let b_lab = 0.025_904_037_1 * l_ + 0.782_771_766_2 * m_ - 0.808_675_766_0 * s_;
    (cap_l, a, b_lab)
}

/// Convert Oklab `(L, a, b)` to linear sRGB `(r, g, b)` (may fall outside `[0,1]` if out of sRGB gamut).
#[inline]
fn oklab_to_linear_srgb(cap_l: f64, a: f64, b_lab: f64) -> (f64, f64, f64) {
    let l_ = cap_l + 0.396_337_777_4 * a + 0.215_803_757_3 * b_lab;
    let m_ = cap_l - 0.105_561_345_8 * a - 0.063_854_172_8 * b_lab;
    let s_ = cap_l - 0.089_484_177_5 * a - 1.291_485_548_0 * b_lab;

    let l = l_ * l_ * l_;
    let m = m_ * m_ * m_;
    let s = s_ * s_ * s_;

    let r = 4.076_741_662_1 * l - 3.307_711_591_3 * m + 0.230_969_929_2 * s;
    let g = -1.268_438_004_6 * l + 2.609_757_401_1 * m - 0.341_319_396_5 * s;
    let b = -0.004_196_086_3 * l - 0.703_418_614_7 * m + 1.707_614_701_0 * s;
    (r, g, b)
}

#[inline]
fn in_srgb_gamut(r: f64, g: f64, b: f64) -> bool {
    const EPS: f64 = 1e-6;
    (-EPS..=1.0 + EPS).contains(&r)
        && (-EPS..=1.0 + EPS).contains(&g)
        && (-EPS..=1.0 + EPS).contains(&b)
}

#[inline]
fn normalize_hue(h: f64) -> f64 {
    if !h.is_finite() {
        return 0.0;
    }
    let m = h % 360.0;
    if m < 0.0 {
        m + 360.0
    } else {
        m
    }
}

impl OklchColor {
    /// Construct a sanitized [`OklchColor`] clamping `l ∈ [0, 1]`, `c >= 0`, and normalizing `h ∈ [0, 360)`.
    pub fn new(l: f64, c: f64, h: f64) -> Self {
        Self {
            l: if l.is_finite() {
                l.clamp(0.0, 1.0)
            } else {
                0.5
            },
            c: if c.is_finite() { c.max(0.0) } else { 0.0 },
            h: normalize_hue(h),
        }
    }

    /// Parse a `#RRGGBB` (or `#RGB`) sRGB hex color into exact perceptual [`OklchColor`].
    pub fn from_hex(hex: &str) -> Option<Self> {
        let (r, g, b) = parse_hex_rgb(hex)?;
        let (cap_l, a, b_lab) = linear_srgb_to_oklab(
            srgb_u8_to_linear(r),
            srgb_u8_to_linear(g),
            srgb_u8_to_linear(b),
        );
        let c = a.hypot(b_lab);
        let h = if c < 1e-7 {
            0.0
        } else {
            normalize_hue(b_lab.atan2(a).to_degrees())
        };
        Some(Self::new(cap_l, c, h))
    }

    /// Convert this [`OklchColor`] to an uppercase `#RRGGBB` sRGB hex string using perceptual
    /// chroma-preserving binary search gamut mapping (holds `L` and `H` fixed while reducing `C`
    /// only when outside sRGB).
    pub fn to_hex_gamut_mapped(self) -> String {
        let l = self.l.clamp(0.0, 1.0);
        if l <= 1e-5 {
            return "#000000".to_string();
        }
        if l >= 1.0 - 1e-5 {
            return "#FFFFFF".to_string();
        }
        let rad = normalize_hue(self.h).to_radians();
        let cos_h = rad.cos();
        let sin_h = rad.sin();
        let max_c = self.c.max(0.0);

        let (r0, g0, b0) = oklab_to_linear_srgb(l, max_c * cos_h, max_c * sin_h);
        let (r, g, b) = if in_srgb_gamut(r0, g0, b0) {
            (r0, g0, b0)
        } else {
            let mut lo = 0.0;
            let mut hi = max_c;
            let mut best = oklab_to_linear_srgb(l, 0.0, 0.0);
            for _ in 0..24 {
                let mid = 0.5 * (lo + hi);
                let cand = oklab_to_linear_srgb(l, mid * cos_h, mid * sin_h);
                if in_srgb_gamut(cand.0, cand.1, cand.2) {
                    best = cand;
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            best
        };

        format!(
            "#{:02X}{:02X}{:02X}",
            linear_to_srgb_u8(r),
            linear_to_srgb_u8(g),
            linear_to_srgb_u8(b)
        )
    }

    /// Return a copy shifted along the hue wheel toward `target_hue` by up to `step_deg` along the shortest arc.
    pub fn step_hue_toward(self, target_hue: f64, step_deg: f64) -> Self {
        let cur = normalize_hue(self.h);
        let tgt = normalize_hue(target_hue);
        let mut diff = (tgt - cur + 540.0) % 360.0 - 180.0;
        if diff.abs() > step_deg {
            diff = diff.signum() * step_deg;
        }
        Self::new(self.l, self.c, cur + diff)
    }

    /// Return a copy with chroma scaled by `factor` and clamped into `[min_c, max_c]`.
    pub fn scale_chroma(self, factor: f64, min_c: f64, max_c: f64) -> Self {
        Self::new(self.l, (self.c * factor).clamp(min_c, max_c), self.h)
    }
}

/// The 16 canonical OKLCH color-harmony palette presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PalettePreset {
    /// Deep slate-obsidian canvas paired with crisp mineral emerald accents.
    #[default]
    MidnightEmerald,
    /// Warm ivory paper canvas paired with terracotta/espresso ink.
    WarmPaper,
    /// Tactile coral-violet play studio palette inspired by modern consumer apps.
    TactilePlay,
    /// Crisp Swiss cobalt-slate ledger palette for high-clarity numeric tables.
    SwissFinance,
    /// Calm low-glare periwinkle-sage timeline palette for ADHD/neurodivergent focus.
    CalmTimeline,
    /// High-character brutalist ink with signal vermilion accent.
    BrutalistInk,
    /// True `#000000` OLED battery-saving focus canvas with glacial cyan-blue accent.
    OledFocus,
    /// Obsidian surface warmed by solar amber-ochre highlights.
    SolarAmber,
    /// WCAG 2.1 AAA (`>= 7.0:1`) high-legibility palette on `#000000` canvas.
    HighLegibility,
    /// Adaptive Material You tonal seed palette synced dynamically on Android 12+.
    MaterialYouSeed,
    /// Crisp cool light slate/ice canvas paired with glacial indigo accents.
    NordicFrost,
    /// Calm organic matcha-sage studio accent on soft botanical slate surfaces.
    MatchaStudio,
    /// Warm artisanal terracotta and sandstone light canvas.
    TerracottaClay,
    /// Braun / Teenage Engineering matte graphite chassis with signal orange accent.
    DieterIndustrial,
    /// Deep obsidian canvas with WCAG-solved electric lime-chartreuse signal accent.
    CyberAcid,
    /// Distraction-free ultra-high-contrast e-ink paper light canvas with deep charcoal ink (AAA default).
    EinkMonochrome,
}

impl PalettePreset {
    /// All 16 canonical palette presets in deterministic order.
    pub const ALL: [Self; 16] = [
        Self::MidnightEmerald,
        Self::WarmPaper,
        Self::TactilePlay,
        Self::SwissFinance,
        Self::CalmTimeline,
        Self::BrutalistInk,
        Self::OledFocus,
        Self::SolarAmber,
        Self::HighLegibility,
        Self::MaterialYouSeed,
        Self::NordicFrost,
        Self::MatchaStudio,
        Self::TerracottaClay,
        Self::DieterIndustrial,
        Self::CyberAcid,
        Self::EinkMonochrome,
    ];

    /// Canonical `snake_case` wire identifier.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MidnightEmerald => "midnight_emerald",
            Self::WarmPaper => "warm_paper",
            Self::TactilePlay => "tactile_play",
            Self::SwissFinance => "swiss_finance",
            Self::CalmTimeline => "calm_timeline",
            Self::BrutalistInk => "brutalist_ink",
            Self::OledFocus => "oled_focus",
            Self::SolarAmber => "solar_amber",
            Self::HighLegibility => "high_legibility",
            Self::MaterialYouSeed => "material_you_seed",
            Self::NordicFrost => "nordic_frost",
            Self::MatchaStudio => "matcha_studio",
            Self::TerracottaClay => "terracotta_clay",
            Self::DieterIndustrial => "dieter_industrial",
            Self::CyberAcid => "cyber_acid",
            Self::EinkMonochrome => "eink_monochrome",
        }
    }

    /// Parse a palette preset token (case-insensitive).
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "midnight_emerald" | "emerald" | "midnight" => Some(Self::MidnightEmerald),
            "warm_paper" | "paper" | "light" => Some(Self::WarmPaper),
            "tactile_play" | "tactile" | "play" => Some(Self::TactilePlay),
            "swiss_finance" | "swiss" | "finance" => Some(Self::SwissFinance),
            "calm_timeline" | "calm" | "timeline" => Some(Self::CalmTimeline),
            "brutalist_ink" | "brutalist" | "ink" => Some(Self::BrutalistInk),
            "oled_focus" | "oled" | "oled_black" => Some(Self::OledFocus),
            "solar_amber" | "solar" | "amber" => Some(Self::SolarAmber),
            "high_legibility" | "hc_a11y" | "high_contrast" | "aaa" => Some(Self::HighLegibility),
            "material_you_seed" | "material_you" | "dynamic" => Some(Self::MaterialYouSeed),
            "nordic_frost" | "nordic" | "frost" | "glacial" => Some(Self::NordicFrost),
            "matcha_studio" | "matcha" | "botanical" | "sage" => Some(Self::MatchaStudio),
            "terracotta_clay" | "terracotta" | "clay" | "sandstone" => Some(Self::TerracottaClay),
            "dieter_industrial" | "dieter" | "industrial" | "braun" => Some(Self::DieterIndustrial),
            "cyber_acid" | "cyber" | "acid" | "chartreuse" => Some(Self::CyberAcid),
            "eink_monochrome" | "eink" | "e_ink" | "monochrome" => Some(Self::EinkMonochrome),
            _ => None,
        }
    }

    /// Seed OKLCH accent color `(L, C, H)` characterizing this palette's chromatic identity.
    pub const fn seed_oklch(self) -> OklchColor {
        match self {
            Self::MidnightEmerald => OklchColor {
                l: 0.62,
                c: 0.14,
                h: 162.0,
            },
            Self::WarmPaper => OklchColor {
                l: 0.54,
                c: 0.14,
                h: 32.0,
            },
            Self::TactilePlay => OklchColor {
                l: 0.58,
                c: 0.18,
                h: 292.0,
            },
            Self::SwissFinance => OklchColor {
                l: 0.56,
                c: 0.16,
                h: 252.0,
            },
            Self::CalmTimeline => OklchColor {
                l: 0.60,
                c: 0.11,
                h: 215.0,
            },
            Self::BrutalistInk => OklchColor {
                l: 0.56,
                c: 0.17,
                h: 24.0,
            },
            Self::OledFocus => OklchColor {
                l: 0.62,
                c: 0.15,
                h: 230.0,
            },
            Self::SolarAmber => OklchColor {
                l: 0.62,
                c: 0.15,
                h: 64.0,
            },
            Self::HighLegibility => OklchColor {
                l: 0.78,
                c: 0.14,
                h: 235.0,
            },
            Self::MaterialYouSeed => OklchColor {
                l: 0.59,
                c: 0.14,
                h: 192.0,
            },
            Self::NordicFrost => OklchColor {
                l: 0.55,
                c: 0.15,
                h: 266.0,
            },
            Self::MatchaStudio => OklchColor {
                l: 0.58,
                c: 0.11,
                h: 142.0,
            },
            Self::TerracottaClay => OklchColor {
                l: 0.53,
                c: 0.13,
                h: 38.0,
            },
            Self::DieterIndustrial => OklchColor {
                l: 0.63,
                c: 0.19,
                h: 50.0,
            },
            Self::CyberAcid => OklchColor {
                l: 0.78,
                c: 0.21,
                h: 126.0,
            },
            Self::EinkMonochrome => OklchColor {
                l: 0.22,
                c: 0.0,
                h: 0.0,
            },
        }
    }

    /// Whether this preset defaults to a light surface canvas (`true`) or dark canvas (`false`).
    pub const fn is_light_default(self) -> bool {
        matches!(
            self,
            Self::WarmPaper
                | Self::SwissFinance
                | Self::NordicFrost
                | Self::TerracottaClay
                | Self::EinkMonochrome
        )
    }

    /// Whether this preset defaults to WCAG 2.1 AAA (`>= 7.0:1`) contrast floor.
    pub const fn requires_aaa_default(self) -> bool {
        matches!(self, Self::HighLegibility | Self::EinkMonochrome)
    }
}

/// Orthogonal surface material finish controlling card border weight, elevation shadow,
/// and backdrop blur independently of palette hue and corner radius.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SurfaceMaterial {
    /// Clean non-reflective matte cards with subtle elevation and hairline stroke.
    #[default]
    MatteFlat,
    /// Translucent frosted glass material with soft backdrop blur and specular hairline border.
    FrostedGlass,
    /// Ultra-crisp architectural hairline grid with zero shadow elevation.
    HairlineGrid,
    /// Tactile hardware-inspired chassis (Braun / Teenage Engineering) with crisp bevel border and firm lift.
    TactileHardware,
    /// Warm tactile paper surface with subtle grain and gentle card lift.
    PaperGrain,
    /// Distraction-free e-ink flat surface with crisp monochrome ink rule, zero blur, and zero shadow elevation.
    EinkFlat,
}

impl SurfaceMaterial {
    /// All 6 canonical surface materials in deterministic order.
    pub const ALL: [Self; 6] = [
        Self::MatteFlat,
        Self::FrostedGlass,
        Self::HairlineGrid,
        Self::TactileHardware,
        Self::PaperGrain,
        Self::EinkFlat,
    ];

    /// Canonical `snake_case` wire identifier.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MatteFlat => "matte_flat",
            Self::FrostedGlass => "frosted_glass",
            Self::HairlineGrid => "hairline_grid",
            Self::TactileHardware => "tactile_hardware",
            Self::PaperGrain => "paper_grain",
            Self::EinkFlat => "eink_flat",
        }
    }

    /// Parse a surface material token (case-insensitive, hyphen-tolerant).
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "matte_flat" | "matte" | "flat" => Some(Self::MatteFlat),
            "frosted_glass" | "frosted" | "glass" | "glassmorphism" => Some(Self::FrostedGlass),
            "hairline_grid" | "hairline" | "wireframe" => Some(Self::HairlineGrid),
            "tactile_hardware" | "hardware" | "braun" | "bevel" => Some(Self::TactileHardware),
            "paper_grain" | "grain" | "paper_textured" => Some(Self::PaperGrain),
            "eink_flat" | "eink" | "e_ink" | "eink_paper" => Some(Self::EinkFlat),
            _ => None,
        }
    }

    /// Card/container border stroke width in logical pt/dp.
    pub const fn border_width_pt(self) -> f32 {
        match self {
            Self::MatteFlat => 1.0,
            Self::FrostedGlass => 0.75,
            Self::HairlineGrid => 0.5,
            Self::TactileHardware => 1.5,
            Self::PaperGrain => 1.0,
            Self::EinkFlat => 1.25,
        }
    }

    /// Shadow elevation height in logical pt/dp (`0.0` for flat/grid/e-ink surfaces).
    pub const fn elevation_pt(self) -> f32 {
        match self {
            Self::MatteFlat => 1.0,
            Self::FrostedGlass => 4.0,
            Self::HairlineGrid => 0.0,
            Self::TactileHardware => 3.0,
            Self::PaperGrain => 1.5,
            Self::EinkFlat => 0.0,
        }
    }

    /// Backdrop translucency blur radius in logical pt/dp (`> 0.0` only on [`Self::FrostedGlass`]).
    pub const fn backdrop_blur_radius(self) -> f32 {
        match self {
            Self::FrostedGlass => 18.0,
            Self::MatteFlat
            | Self::HairlineGrid
            | Self::TactileHardware
            | Self::PaperGrain
            | Self::EinkFlat => 0.0,
        }
    }

    /// Default authentic surface material paired with a canonical [`PalettePreset`].
    pub const fn default_for_palette(palette: PalettePreset) -> Self {
        match palette {
            PalettePreset::WarmPaper | PalettePreset::TerracottaClay => Self::PaperGrain,
            PalettePreset::NordicFrost | PalettePreset::CalmTimeline => Self::FrostedGlass,
            PalettePreset::SwissFinance | PalettePreset::BrutalistInk => Self::HairlineGrid,
            PalettePreset::DieterIndustrial | PalettePreset::TactilePlay => Self::TactileHardware,
            PalettePreset::EinkMonochrome => Self::EinkFlat,
            PalettePreset::MidnightEmerald
            | PalettePreset::MatchaStudio
            | PalettePreset::OledFocus
            | PalettePreset::SolarAmber
            | PalettePreset::HighLegibility
            | PalettePreset::MaterialYouSeed
            | PalettePreset::CyberAcid => Self::MatteFlat,
        }
    }
}

/// Relative voice-guided color tuning operation supported by `sculpt_ui_surface`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColorTuneOp {
    /// Shift hue warmer toward terracotta/amber (`H -> 35°`).
    Warmer,
    /// Shift hue cooler toward cobalt/glacial blue (`H -> 235°`).
    Cooler,
    /// Switch active polarity darker / deepen canvas lightness.
    Darker,
    /// Switch active polarity lighter / brighten canvas lightness.
    Lighter,
    /// Soften chromatic intensity for lower visual fatigue (`C *= 0.68`).
    Calmer,
    /// Boost chromatic saturation while staying strictly inside sRGB + WCAG bounds.
    Vivid,
    /// Lock root canvas to pure `#000000` OLED black.
    OledBlack,
    /// Switch to warm ivory paper light surfaces (`#FAF7F2` / `#FFFFFF`).
    WarmPaper,
    /// Enforce WCAG 2.1 AA contrast floor (`>= 4.5:1` body, `>= 3.0:1` accent).
    ContrastAa,
    /// Enforce WCAG 2.1 AAA contrast floor (`>= 7.0:1` body and accent).
    ContrastAaa,
    /// Synchronize seed hue with Android Material You dynamic tonal seed.
    MaterialYouSync,
    /// Adopt an explicit `#RRGGBB` user color seed and re-solve WCAG harmony around it.
    CustomHex(String),
}

impl ColorTuneOp {
    /// Parse a voice/tool `color_tune` string (named op or `#RRGGBB` hex token).
    pub fn parse(raw: &str) -> Result<Self, AppArchetypeError> {
        let trimmed = raw.trim();
        if trimmed.starts_with('#') {
            let (r, g, b) =
                parse_hex_rgb(trimmed).ok_or_else(|| AppArchetypeError::InvalidColorTune {
                    value: trimmed.to_string(),
                    reason: "expected valid #RRGGBB hex color".to_string(),
                })?;
            return Ok(Self::CustomHex(format!("#{r:02X}{g:02X}{b:02X}")));
        }
        match trimmed.to_ascii_lowercase().replace('-', "_").as_str() {
            "warmer" | "warm" => Ok(Self::Warmer),
            "cooler" | "cool" => Ok(Self::Cooler),
            "darker" | "dark" => Ok(Self::Darker),
            "lighter" | "light" => Ok(Self::Lighter),
            "calmer" | "calm" | "muted" | "softer" => Ok(Self::Calmer),
            "vivid" | "vibrant" | "brighter" | "punchier" => Ok(Self::Vivid),
            "oled_black" | "oled" | "pure_black" => Ok(Self::OledBlack),
            "warm_paper" | "paper" => Ok(Self::WarmPaper),
            "contrast_aa" | "aa" => Ok(Self::ContrastAa),
            "contrast_aaa" | "aaa" | "high_contrast" | "hc_a11y" => Ok(Self::ContrastAaa),
            "material_you_sync" | "material_you" | "dynamic_color" => Ok(Self::MaterialYouSync),
            _ => Err(AppArchetypeError::InvalidColorTune {
                value: trimmed.to_string(),
                reason: "expected warmer|cooler|darker|lighter|calmer|vivid|oled_black|warm_paper|contrast_aa|contrast_aaa|material_you_sync|#RRGGBB".to_string(),
            }),
        }
    }
}

/// Per-theme OKLCH-solved WCAG-compliant accent hex tokens across all 4 canonical themes
/// plus a tri-theme universal AA accent (`Dark` + `Light` + `NightRecovery`).
///
/// Note on WCAG 2.1 luminance algebra: `Light`'s `panel_alt` (`#F1F5F9`, `L = 0.9085`) and
/// `HcA11y`'s `panel_alt` (`#121212`, `L = 0.00605`) have pairwise contrast `17.10 < 3.0 × 7.0 = 21.0`.
/// Consequently, no single hex string can simultaneously satisfy `>= 3.0:1` on `Light` (`L <= 0.2695`)
/// and `>= 7.0:1` on `HcA11y` (`L >= 0.3423`). Storing per-theme hue-preserving OKLCH projections
/// guarantees exact zero-violation compliance in every OS theme mode.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PerThemeAccents {
    /// Accent hex verified `>= 4.5:1` (`>= 3.0:1` floor) on all 3 `Dark` surfaces.
    pub dark_hex: String,
    /// Accent hex verified `>= 4.5:1` (`>= 3.0:1` floor) on all 3 `Light` surfaces.
    pub light_hex: String,
    /// Accent hex verified `>= 4.5:1` (`>= 3.0:1` floor) on all 3 `NightRecovery` surfaces.
    pub night_recovery_hex: String,
    /// Accent hex verified `>= 7.0:1` WCAG AAA on all 3 `HcA11y` surfaces.
    pub hc_a11y_hex: String,
    /// Tri-theme universal AA accent verified `>= 3.0:1` simultaneously on all 9 surfaces of
    /// `Dark`, `Light`, and `NightRecovery`.
    pub universal_aa_hex: String,
}

impl PerThemeAccents {
    /// Return the resolved WCAG-compliant accent hex for `theme`.
    pub fn for_theme(&self, theme: LayoutAuditTheme) -> &str {
        match theme {
            LayoutAuditTheme::Dark => &self.dark_hex,
            LayoutAuditTheme::Light => &self.light_hex,
            LayoutAuditTheme::NightRecovery => &self.night_recovery_hex,
            LayoutAuditTheme::HcA11y => &self.hc_a11y_hex,
        }
    }
}

/// Complete closed-loop WCAG 2.1 verified color tokens produced by the OKLCH solver.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResolvedThemeTokens {
    /// Source palette preset.
    pub preset: PalettePreset,
    /// Active surface polarity (`"dark"` or `"light"`).
    pub polarity: String,
    /// Whether WCAG 2.1 AAA (`>= 7.0:1`) contrast floor is enforced.
    pub wcag_aaa_enforced: bool,
    /// Root canvas background hex (`#RRGGBB`).
    pub bg_hex: String,
    /// Primary card surface hex (`#RRGGBB`).
    pub surface_hex: String,
    /// Elevated secondary card surface hex (`#RRGGBB`).
    pub surface_elevated_hex: String,
    /// Primary foreground text hex verified `>= 4.5:1` (`>= 7.0:1` AAA) on `bg_hex` and `surface_hex`.
    pub text_primary_hex: String,
    /// Muted foreground text hex verified `>= 4.5:1` (`>= 7.0:1` AAA) on `bg_hex` and `surface_hex`.
    pub text_muted_hex: String,
    /// Primary bundle accent hex (universal AA across `Dark`/`Light`/`NightRecovery`, or AAA when `wcag_aaa_enforced`).
    pub accent_hex: String,
    /// Perceptual OKLCH coordinates of the resolved accent.
    pub accent_oklch: OklchColor,
    /// Per-theme hue-preserving OKLCH projections for all 4 `LayoutAuditTheme` surfaces.
    pub per_theme: PerThemeAccents,
    /// Minimum measured WCAG 2.1 contrast ratio of `text_primary_hex` on `bg_hex` and `surface_hex`.
    pub min_text_contrast_ratio: f64,
    /// Minimum measured WCAG 2.1 contrast ratio of `accent_hex` on active canvas/surface.
    pub min_accent_contrast_ratio: f64,
    /// Optional orthogonal surface material finish (defaults via [`SurfaceMaterial::default_for_palette`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_material: Option<SurfaceMaterial>,
}

impl ResolvedThemeTokens {
    /// Return the effective [`SurfaceMaterial`] for these theme tokens (falling back to
    /// [`SurfaceMaterial::default_for_palette`] when deserialized from legacy JSON omitting
    /// `surface_material`).
    pub const fn effective_surface_material(&self) -> SurfaceMaterial {
        match self.surface_material {
            Some(m) => m,
            None => SurfaceMaterial::default_for_palette(self.preset),
        }
    }

    /// Return a cloned [`MicroAppBundle`] whose `accent_hex` and any `ProgressBar.accent_hex`
    /// tokens are projected to this theme's exact OKLCH-verified accent for `theme`.
    pub fn project_bundle_for_theme(
        &self,
        bundle: &MicroAppBundle,
        theme: LayoutAuditTheme,
    ) -> MicroAppBundle {
        let mut projected = bundle.clone();
        let theme_accent = self.per_theme.for_theme(theme).to_string();
        projected.accent_hex = Some(theme_accent.clone());
        rewrite_progress_bar_accents(&mut projected.ui_tree, &theme_accent);
        projected
    }
}

fn rewrite_progress_bar_accents(node: &mut UiNode, accent_hex: &str) {
    match node {
        UiNode::ProgressBar {
            accent_hex: slot_hex,
            ..
        } => {
            if slot_hex.is_some() {
                *slot_hex = Some(accent_hex.to_string());
            }
        }
        UiNode::VStack { children, .. }
        | UiNode::HStack { children, .. }
        | UiNode::Grid { children, .. }
        | UiNode::Card { children, .. }
        | UiNode::Form { children, .. } => {
            for child in children {
                rewrite_progress_bar_accents(child, accent_hex);
            }
        }
        UiNode::List { item_template, .. } => {
            rewrite_progress_bar_accents(item_template, accent_hex);
        }
        UiNode::TabGroup { tabs, .. } => {
            for tab in tabs {
                rewrite_progress_bar_accents(&mut tab.content, accent_hex);
            }
        }
        _ => {}
    }
}

fn min_contrast_against_bgs(fg_hex: &str, bgs: &[&str]) -> f64 {
    bgs.iter()
        .filter_map(|bg| contrast_ratio_hex(fg_hex, bg))
        .fold(f64::INFINITY, f64::min)
}

/// Closed-loop binary search over OKLCH lightness `L` (and progressive chroma taper if needed)
/// directly against [`contrast_ratio_hex`] until contrast against EVERY background in `bgs`
/// reaches `>= min_ratio`.
pub fn solve_oklch_for_contrast(
    seed: OklchColor,
    bgs: &[&str],
    min_ratio: f64,
    prefer_lighter: bool,
) -> (OklchColor, String, f64) {
    let initial_hex = seed.to_hex_gamut_mapped();
    let initial_cr = min_contrast_against_bgs(&initial_hex, bgs);
    if initial_cr >= min_ratio {
        return (seed, initial_hex, initial_cr);
    }

    // Try progressive chroma retention steps (1.0 -> 0.75 -> 0.5 -> 0.25 -> 0.0) so saturated hues
    // never get trapped below the WCAG target due to sRGB gamut ceilings.
    for chroma_scale in [1.0, 0.8, 0.55, 0.3, 0.0] {
        let c = seed.c * chroma_scale;
        let mut lo = if prefer_lighter { seed.l } else { 0.0 };
        let mut hi = if prefer_lighter { 1.0 } else { seed.l };
        let extreme = OklchColor::new(if prefer_lighter { 1.0 } else { 0.0 }, c, seed.h);
        let extreme_hex = extreme.to_hex_gamut_mapped();
        let extreme_cr = min_contrast_against_bgs(&extreme_hex, bgs);
        if extreme_cr < min_ratio {
            continue;
        }
        let mut best_color = extreme;
        let mut best_hex = extreme_hex;
        let mut best_cr = extreme_cr;
        for _ in 0..30 {
            let mid = 0.5 * (lo + hi);
            let cand = OklchColor::new(mid, c, seed.h);
            let hex = cand.to_hex_gamut_mapped();
            let cr = min_contrast_against_bgs(&hex, bgs);
            if cr >= min_ratio {
                best_color = cand;
                best_hex = hex;
                best_cr = cr;
                if prefer_lighter {
                    hi = mid;
                } else {
                    lo = mid;
                }
            } else if prefer_lighter {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        if best_cr >= min_ratio {
            return (best_color, best_hex, best_cr);
        }
    }

    // Guaranteed achromatic fallback (`#FFFFFF` or `#000000`).
    let fb = if prefer_lighter {
        OklchColor::new(1.0, 0.0, seed.h)
    } else {
        OklchColor::new(0.0, 0.0, seed.h)
    };
    let fb_hex = fb.to_hex_gamut_mapped();
    let fb_cr = min_contrast_against_bgs(&fb_hex, bgs);
    (fb, fb_hex, fb_cr)
}

/// Closed-loop binary search over OKLCH lightness `L` solving a hue-preserving tri-theme universal
/// AA accent that simultaneously achieves `>= 3.0:1` against ALL 9 surfaces of `Dark`, `Light`,
/// and `NightRecovery` (`L_wcag ≈ 0.195`).
pub fn solve_universal_aa_accent(seed: OklchColor) -> (OklchColor, String, f64) {
    const ALL_AA_SURFACES: [&str; 9] = [
        "#0A0C0F", "#111418", "#161B22", // Dark
        "#F8F9FA", "#FFFFFF", "#F1F5F9", // Light
        "#07090D", "#0E1117", "#131820", // NightRecovery
    ];
    let target_lum = 0.195;

    for chroma_scale in [1.0, 0.85, 0.65, 0.4, 0.0] {
        let c = seed.c.min(0.18) * chroma_scale;
        let mut lo = 0.0;
        let mut hi = 1.0;
        for _ in 0..30 {
            let mid = 0.5 * (lo + hi);
            let hex = OklchColor::new(mid, c, seed.h).to_hex_gamut_mapped();
            let lum = relative_luminance_hex(&hex).unwrap_or(0.0);
            if lum < target_lum {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let cand = OklchColor::new(0.5 * (lo + hi), c, seed.h);
        let hex = cand.to_hex_gamut_mapped();
        let cr = min_contrast_against_bgs(&hex, &ALL_AA_SURFACES);
        if cr >= WCAG_AA_UI_ACCENT_CONTRAST_MIN {
            return (cand, hex, cr);
        }
    }

    // Mathematically guaranteed neutral slate fallback (`#6B7280`, L ≈ 0.17).
    let fallback_hex = "#6B7280".to_string();
    let cr = min_contrast_against_bgs(&fallback_hex, &ALL_AA_SURFACES);
    (
        OklchColor::from_hex(&fallback_hex).unwrap_or_else(|| OklchColor::new(0.55, 0.02, seed.h)),
        fallback_hex,
        cr,
    )
}

// ============================================================================
// 3. Typography & Shape Genomes (`FontPairGenome`, `LayoutDensity`, `CornerRadiusPreset`, `StyleGenome`)
// ============================================================================

/// The 8 canonical typography pairing genomes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FontPairGenome {
    /// Neutral native system sans (SF Pro / Roboto).
    #[default]
    SystemClean,
    /// Friendly rounded display + clean body (SF Pro Rounded / Google Sans Rounded).
    SoftRounded,
    /// Editorial serif titles + crisp humanist sans body (New York / Newsreader).
    EditorialSerif,
    /// High-craft geometric studio grotesk headings + neutral UI body.
    StudioGrotesk,
    /// Tabular monospace code, logs, and hardware telemetry font pair.
    TerminalMono,
    /// Swiss neo-grotesk with strict lining tabular figures for financial ledgers.
    SwissFinance,
    /// Wide-aperture hyperlegible typography maximizing character disambiguation.
    HighLegibility,
    /// Tight-tracking information-dense pro workstation typography.
    CompactPro,
}

impl FontPairGenome {
    /// All 8 canonical typography genomes in deterministic order.
    pub const ALL: [Self; 8] = [
        Self::SystemClean,
        Self::SoftRounded,
        Self::EditorialSerif,
        Self::StudioGrotesk,
        Self::TerminalMono,
        Self::SwissFinance,
        Self::HighLegibility,
        Self::CompactPro,
    ];

    /// Canonical `snake_case` wire identifier.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SystemClean => "system_clean",
            Self::SoftRounded => "soft_rounded",
            Self::EditorialSerif => "editorial_serif",
            Self::StudioGrotesk => "studio_grotesk",
            Self::TerminalMono => "terminal_mono",
            Self::SwissFinance => "swiss_finance",
            Self::HighLegibility => "high_legibility",
            Self::CompactPro => "compact_pro",
        }
    }

    /// Parse a typography genome token (case-insensitive).
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "system_clean" | "system" | "clean" => Some(Self::SystemClean),
            "soft_rounded" | "rounded" | "soft" => Some(Self::SoftRounded),
            "editorial_serif" | "editorial" | "serif" => Some(Self::EditorialSerif),
            "studio_grotesk" | "grotesk" | "studio" => Some(Self::StudioGrotesk),
            "terminal_mono" | "mono" | "monospace" | "terminal" => Some(Self::TerminalMono),
            "swiss_finance" | "swiss" | "tabular" => Some(Self::SwissFinance),
            "high_legibility" | "a11y" | "hyperlegible" => Some(Self::HighLegibility),
            "compact_pro" | "pro" | "dense" => Some(Self::CompactPro),
            _ => None,
        }
    }
}

/// Canonical vertical/horizontal layout density tiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayoutDensity {
    /// Tighter pro spacing (`8pt/dp` stack gaps, `10pt/dp` card padding).
    Compact,
    /// Balanced everyday mobile spacing (`12pt/dp` stack gaps, `14pt/dp` card padding).
    #[default]
    Cozy,
    /// Extra accessibility breathing room (`16pt/dp` stack gaps, `18pt/dp` card padding).
    RelaxedA11y,
}

impl LayoutDensity {
    /// All 3 canonical layout density presets.
    pub const ALL: [Self; 3] = [Self::Compact, Self::Cozy, Self::RelaxedA11y];

    /// Canonical `snake_case` wire identifier.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Compact => "compact",
            Self::Cozy => "cozy",
            Self::RelaxedA11y => "relaxed_a11y",
        }
    }

    /// Parse a density token.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "compact" | "tight" | "dense" => Some(Self::Compact),
            "cozy" | "default" | "balanced" | "normal" => Some(Self::Cozy),
            "relaxed_a11y" | "relaxed" | "spacious" | "a11y" => Some(Self::RelaxedA11y),
            _ => None,
        }
    }

    /// Canonical stack spacing (`u16` pt/dp) for this density.
    pub const fn stack_spacing(self) -> u16 {
        match self {
            Self::Compact => 8,
            Self::Cozy => 12,
            Self::RelaxedA11y => 16,
        }
    }

    /// Canonical inner card padding (`f32` pt/dp) for this density.
    pub const fn card_padding(self) -> f32 {
        match self {
            Self::Compact => 10.0,
            Self::Cozy => 14.0,
            Self::RelaxedA11y => 18.0,
        }
    }
}

/// Canonical corner radius shape presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CornerRadiusPreset {
    /// Crisp architectural corners (`4pt/dp`).
    Sharp,
    /// Balanced modern iOS/Material 3 rounded cards (`14pt/dp`).
    #[default]
    Soft,
    /// Tactile pill-soft organic surfaces (`22pt/dp`).
    PillSoft,
}

impl CornerRadiusPreset {
    /// All 3 canonical corner radius presets.
    pub const ALL: [Self; 3] = [Self::Sharp, Self::Soft, Self::PillSoft];

    /// Canonical `snake_case` wire identifier.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sharp => "sharp",
            Self::Soft => "soft",
            Self::PillSoft => "pill_soft",
        }
    }

    /// Parse a corner radius preset token.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "sharp" | "square" | "brutalist" => Some(Self::Sharp),
            "soft" | "rounded" | "default" => Some(Self::Soft),
            "pill_soft" | "pill" | "organic" => Some(Self::PillSoft),
            _ => None,
        }
    }

    /// Corner radius value in logical pt/dp.
    pub const fn radius_pt(self) -> f32 {
        match self {
            Self::Sharp => 4.0,
            Self::Soft => 14.0,
            Self::PillSoft => 22.0,
        }
    }
}

/// Minimum usable content area ratio (`92%` of safe viewport area) proven when the floating
/// Thumb Capsule chrome is collapsed (`chrome_collapsed = true`).
pub const FULL_PIXEL_MIN_USABLE_AREA_RATIO: f32 = 0.92;

/// Minimum logical viewport width (`700pt`) at which multi-column Bento (`2–4` columns) and
/// dual-pane split modes activate cleanly on foldables, tablets, and desktop canvases.
pub const SPATIAL_BENTO_MULTICOL_MIN_WIDTH_PT: f32 = 700.0;

/// First-class full-pixel spatial canvas modes supporting edge-to-edge screen utilization.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpatialCanvasMode {
    /// Edge-to-edge adaptive multi-column Bento grid (`2–4` columns on `>= 700pt`).
    #[default]
    FullBento,
    /// Single-column distraction-free ergonomic stack for compact phones and AX4 accessibility.
    CompactStack,
    /// Resizable dual-pane master/detail cockpit activating on `>= 700pt` foldables/tablets/desktop.
    SplitCockpit,
    /// Zero-chrome focal canvas keeping only a collapsed floating Thumb Capsule orb (`>= 95%` usable).
    ImmersiveFocus,
    /// Ordered multi-stage pipeline studio canvas (`Ingest -> Verify -> Output`).
    PipelineFlow,
}

impl SpatialCanvasMode {
    /// All 5 canonical full-pixel spatial canvas modes in deterministic order.
    pub const ALL: [Self; 5] = [
        Self::FullBento,
        Self::CompactStack,
        Self::SplitCockpit,
        Self::ImmersiveFocus,
        Self::PipelineFlow,
    ];

    /// Deterministic `snake_case` wire identifier for this spatial canvas mode.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::FullBento => "full_bento",
            Self::CompactStack => "compact_stack",
            Self::SplitCockpit => "split_cockpit",
            Self::ImmersiveFocus => "immersive_focus",
            Self::PipelineFlow => "pipeline_flow",
        }
    }

    /// Concise human-readable label for UI chrome and receipts.
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::FullBento => "Full Bento",
            Self::CompactStack => "Compact Stack",
            Self::SplitCockpit => "Split Cockpit",
            Self::ImmersiveFocus => "Immersive Focus",
            Self::PipelineFlow => "Pipeline Flow",
        }
    }

    /// Strictly parse a canonical spatial canvas mode wire token (case-insensitive, hyphen-tolerant).
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "full_bento" => Some(Self::FullBento),
            "compact_stack" => Some(Self::CompactStack),
            "split_cockpit" => Some(Self::SplitCockpit),
            "immersive_focus" => Some(Self::ImmersiveFocus),
            "pipeline_flow" => Some(Self::PipelineFlow),
            _ => None,
        }
    }

    /// Stage 2 compliant [`ResponsiveColumns`] preset associated with this spatial canvas mode.
    pub const fn responsive_grid_columns(self) -> ResponsiveColumns {
        match self {
            Self::FullBento => ResponsiveColumns {
                compact: 1,
                flagship: 2,
                foldable: 3,
                tablet: 4,
            },
            Self::CompactStack => ResponsiveColumns {
                compact: 1,
                flagship: 1,
                foldable: 1,
                tablet: 2,
            },
            Self::SplitCockpit => ResponsiveColumns {
                compact: 1,
                flagship: 2,
                foldable: 2,
                tablet: 2,
            },
            Self::ImmersiveFocus => ResponsiveColumns {
                compact: 1,
                flagship: 1,
                foldable: 2,
                tablet: 2,
            },
            Self::PipelineFlow => ResponsiveColumns {
                compact: 1,
                flagship: 2,
                foldable: 2,
                tablet: 3,
            },
        }
    }

    /// Minimum ergonomic item width (`>= 120pt`) paired with this spatial canvas mode.
    pub const fn min_item_width_pt(self) -> f32 {
        match self {
            Self::FullBento => 140.0,
            Self::CompactStack | Self::ImmersiveFocus => 180.0,
            Self::SplitCockpit | Self::PipelineFlow => 150.0,
        }
    }
}

/// First-class 7 polymorphic data view lenses projecting the same local encrypted collection
/// across distinct Stage 1–3 verified native widgets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum PolymorphicViewLens {
    /// Multi-metric KPI Bento summary grid (`"kpi_bento"`).
    #[default]
    #[serde(rename = "kpi_bento")]
    KpiBento,
    /// Sortable structured data table lens (`"table"`).
    #[serde(rename = "table")]
    StructuredTable,
    /// Multi-stage Kanban workflow board lens (`"kanban"`).
    #[serde(rename = "kanban")]
    KanbanBoard,
    /// Chronological calendar / timeblock timeline lens (`"timeline"`).
    #[serde(rename = "timeline")]
    CalendarTimeline,
    /// Interactive 120 Hz local trend chart lens (`"chart"`).
    #[serde(rename = "chart")]
    InteractiveChart,
    /// 1-tap interactive action checklist lens (`"checklist"`).
    #[serde(rename = "checklist")]
    QuickChecklist,
    /// Verifiable local `CANONICAL.md` markdown source lens (`"canonical_md"`).
    #[serde(rename = "canonical_md")]
    CanonicalMarkdown,
}

impl PolymorphicViewLens {
    /// All 7 canonical polymorphic data view lenses in deterministic order.
    pub const ALL: [Self; 7] = [
        Self::KpiBento,
        Self::StructuredTable,
        Self::KanbanBoard,
        Self::CalendarTimeline,
        Self::InteractiveChart,
        Self::QuickChecklist,
        Self::CanonicalMarkdown,
    ];

    /// Deterministic wire identifier (`kpi_bento`, `table`, `kanban`, `timeline`, `chart`,
    /// `checklist`, `canonical_md`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::KpiBento => "kpi_bento",
            Self::StructuredTable => "table",
            Self::KanbanBoard => "kanban",
            Self::CalendarTimeline => "timeline",
            Self::InteractiveChart => "chart",
            Self::QuickChecklist => "checklist",
            Self::CanonicalMarkdown => "canonical_md",
        }
    }

    /// Concise human-readable lens label for UI chrome and receipts.
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::KpiBento => "KPI Bento",
            Self::StructuredTable => "Structured Table",
            Self::KanbanBoard => "Kanban Board",
            Self::CalendarTimeline => "Calendar Timeline",
            Self::InteractiveChart => "Interactive Chart",
            Self::QuickChecklist => "Quick Checklist",
            Self::CanonicalMarkdown => "Canonical Markdown",
        }
    }

    /// Strictly parse a canonical polymorphic view lens wire token (case-insensitive, hyphen-tolerant).
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "kpi_bento" => Some(Self::KpiBento),
            "table" => Some(Self::StructuredTable),
            "kanban" => Some(Self::KanbanBoard),
            "timeline" => Some(Self::CalendarTimeline),
            "chart" => Some(Self::InteractiveChart),
            "checklist" => Some(Self::QuickChecklist),
            "canonical_md" => Some(Self::CanonicalMarkdown),
            _ => None,
        }
    }
}

/// Deterministic full-pixel viewport area and multi-column Bento budget returned by
/// [`resolve_spatial_canvas_budget`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SpatialCanvasBudget {
    /// Active [`SpatialCanvasMode`].
    pub mode: SpatialCanvasMode,
    /// `true` when the floating Thumb Capsule chrome is collapsed (zero header/tab bloat).
    pub chrome_collapsed: bool,
    /// Sanitized logical viewport width in `pt`/`dp`/`px`.
    pub viewport_width_pt: f32,
    /// Sanitized logical viewport height in `pt`/`dp`/`px`.
    pub viewport_height_pt: f32,
    /// Edge-to-edge safe screen width after OS insets in `pt`.
    pub safe_width_pt: f32,
    /// Edge-to-edge safe screen height after OS status/home-indicator safe areas in `pt`.
    pub safe_height_pt: f32,
    /// Total safe screen area (`safe_width_pt * safe_height_pt`) in `pt^2`.
    pub safe_area_pt2: f32,
    /// Measured chrome + gutter area reserved by the floating Thumb Capsule and canvas margins in `pt^2`.
    pub chrome_area_pt2: f32,
    /// Usable edge-to-edge content area (`safe_area_pt2 - chrome_area_pt2`) in `pt^2`.
    pub usable_content_area_pt2: f32,
    /// Ratio of usable content area to total safe screen area (`0.0..=1.0`).
    /// Strictly `>= 0.92` (`>= 92%`) whenever `chrome_collapsed == true` on phones, foldables, and tablets.
    pub usable_content_ratio: f32,
    /// Active multi-column Bento track count (`1..=4`; `2..=4` on `>= 700pt` Bento/split/pipeline canvases).
    pub bento_columns: u8,
    /// Active top-level pane count (`1` single canvas or `2` split cockpit on `>= 700pt`).
    pub pane_count: u8,
    /// Logical width of the primary content pane in `pt`.
    pub primary_pane_width_pt: f32,
    /// Logical width of the secondary content pane in `pt` (`0.0` when `pane_count == 1`).
    pub secondary_pane_width_pt: f32,
    /// Edge-to-edge outer horizontal margin in `pt`.
    pub outer_margin_pt: f32,
    /// Floating Thumb Capsule width in `pt`.
    pub thumb_capsule_width_pt: f32,
    /// Floating Thumb Capsule height in `pt`.
    pub thumb_capsule_height_pt: f32,
    /// `true` iff `usable_content_ratio >= FULL_PIXEL_MIN_USABLE_AREA_RATIO` (`>= 92%`).
    pub meets_full_pixel_target: bool,
}

/// Pure-Rust deterministic full-pixel spatial viewport budget solver.
///
/// Proves mathematically that when the floating Thumb Capsule is collapsed
/// (`chrome_collapsed = true`), usable content viewport area is **`>= 92%`** of safe screen area
/// across phones (`320pt`–`430pt`), foldables (`680pt`–`840pt`), tablets (`1024pt`+), and desktop
/// canvases (zero top-bar or bottom-tab chrome bloat), while multi-column Bento (`2–4` columns)
/// activates cleanly at `>= 700pt`.
pub fn resolve_spatial_canvas_budget(
    viewport_width_pt: f32,
    viewport_height_pt: f32,
    mode: SpatialCanvasMode,
    chrome_collapsed: bool,
) -> SpatialCanvasBudget {
    let w = if viewport_width_pt.is_finite() {
        viewport_width_pt.clamp(320.0, 4096.0)
    } else {
        360.0
    };
    let h = if viewport_height_pt.is_finite() {
        viewport_height_pt.clamp(320.0, 4096.0)
    } else {
        800.0
    };

    // Conservative OS safe-area allowance matching `CanonicalViewportProfile`.
    let (top_inset, bottom_inset) = if w < 600.0 {
        if h >= 800.0 {
            (48.0_f32, 34.0_f32)
        } else if h >= 600.0 {
            (24.0_f32, 16.0_f32)
        } else {
            (20.0_f32, 16.0_f32)
        }
    } else if h < 480.0 {
        (20.0_f32, 16.0_f32)
    } else {
        (28.0_f32, 20.0_f32)
    };

    let safe_width_pt = w;
    let safe_height_pt = (h - top_inset - bottom_inset).max(200.0);
    let safe_area_pt2 = safe_width_pt * safe_height_pt;

    let is_wide_bento = safe_width_pt >= SPATIAL_BENTO_MULTICOL_MIN_WIDTH_PT;
    let outer_margin_pt = match mode {
        SpatialCanvasMode::ImmersiveFocus => 4.0,
        _ if is_wide_bento => 8.0,
        _ => 6.0,
    };

    let (pane_count, bento_columns): (u8, u8) = match mode {
        SpatialCanvasMode::FullBento => {
            let cols = if safe_width_pt >= 1024.0 {
                4
            } else if safe_width_pt >= 840.0 {
                3
            } else if safe_width_pt >= 390.0 {
                2
            } else {
                1
            };
            (1, cols)
        }
        SpatialCanvasMode::CompactStack => (1, 1),
        SpatialCanvasMode::SplitCockpit => {
            if is_wide_bento {
                (2, 2)
            } else {
                (1, 1)
            }
        }
        SpatialCanvasMode::ImmersiveFocus => (1, 1),
        SpatialCanvasMode::PipelineFlow => {
            let cols = if safe_width_pt >= 1024.0 {
                3
            } else if is_wide_bento {
                2
            } else {
                1
            };
            (1, cols)
        }
    };

    let split_divider_pt = if pane_count == 2 { 8.0_f32 } else { 0.0_f32 };
    let usable_span_w = (safe_width_pt - outer_margin_pt * 2.0 - split_divider_pt).max(64.0);
    let (primary_pane_width_pt, secondary_pane_width_pt) = if pane_count == 2 {
        let half = usable_span_w * 0.5;
        (half, half)
    } else {
        (usable_span_w, 0.0)
    };

    // Measure floating Thumb Capsule & optional expanded command shelf chrome area honestly.
    let (thumb_capsule_width_pt, thumb_capsule_height_pt, top_ribbon_h) = if chrome_collapsed {
        match mode {
            SpatialCanvasMode::ImmersiveFocus => (48.0_f32, 48.0_f32, 0.0_f32),
            _ => (108.0_f32, 48.0_f32, 0.0_f32),
        }
    } else {
        let expanded_w = (safe_width_pt - 24.0).clamp(240.0, 380.0);
        let top_bar = if mode == SpatialCanvasMode::ImmersiveFocus {
            0.0_f32
        } else {
            44.0_f32
        };
        (expanded_w, 112.0_f32, top_bar)
    };

    let capsule_area_pt2 = thumb_capsule_width_pt * thumb_capsule_height_pt;
    let top_ribbon_area_pt2 = safe_width_pt * top_ribbon_h;
    let gutter_height = (safe_height_pt - top_ribbon_h).max(0.0);
    let gutter_area_pt2 = (outer_margin_pt * 2.0 + split_divider_pt) * gutter_height;

    let chrome_area_pt2 = (capsule_area_pt2 + top_ribbon_area_pt2 + gutter_area_pt2)
        .min(safe_area_pt2)
        .max(0.0);
    let usable_content_area_pt2 = (safe_area_pt2 - chrome_area_pt2).max(0.0);
    let usable_content_ratio = if safe_area_pt2 > 0.0 {
        (usable_content_area_pt2 / safe_area_pt2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let meets_full_pixel_target = usable_content_ratio + 1e-6 >= FULL_PIXEL_MIN_USABLE_AREA_RATIO;

    SpatialCanvasBudget {
        mode,
        chrome_collapsed,
        viewport_width_pt: w,
        viewport_height_pt: h,
        safe_width_pt,
        safe_height_pt,
        safe_area_pt2,
        chrome_area_pt2,
        usable_content_area_pt2,
        usable_content_ratio,
        bento_columns,
        pane_count,
        primary_pane_width_pt,
        secondary_pane_width_pt,
        outer_margin_pt,
        thumb_capsule_width_pt,
        thumb_capsule_height_pt,
        meets_full_pixel_target,
    }
}

fn ui_tree_any(node: &UiNode, pred: &dyn Fn(&UiNode) -> bool) -> bool {
    if pred(node) {
        return true;
    }
    match node {
        UiNode::VStack { children, .. }
        | UiNode::HStack { children, .. }
        | UiNode::Grid { children, .. }
        | UiNode::Card { children, .. }
        | UiNode::Form { children, .. } => children.iter().any(|c| ui_tree_any(c, pred)),
        UiNode::List { item_template, .. } => ui_tree_any(item_template, pred),
        UiNode::TabGroup { tabs, .. } => tabs.iter().any(|t| ui_tree_any(&t.content, pred)),
        _ => false,
    }
}

/// Verify whether `bundle.ui_tree` genuinely contains a declarative widget matching `lens`.
pub fn bundle_supports_view_lens(bundle: &MicroAppBundle, lens: PolymorphicViewLens) -> bool {
    match lens {
        PolymorphicViewLens::KpiBento => ui_tree_any(&bundle.ui_tree, &|n| {
            matches!(n, UiNode::Grid { .. } | UiNode::Metric { .. })
        }),
        PolymorphicViewLens::StructuredTable => {
            ui_tree_any(&bundle.ui_tree, &|n| matches!(n, UiNode::Table { .. }))
        }
        PolymorphicViewLens::KanbanBoard => ui_tree_any(
            &bundle.ui_tree,
            &|n| matches!(n, UiNode::Grid { children, .. } if children.len() >= 2),
        ),
        PolymorphicViewLens::CalendarTimeline => ui_tree_any(&bundle.ui_tree, &|n| {
            matches!(n, UiNode::Timer { .. } | UiNode::DatePicker { .. })
        }),
        PolymorphicViewLens::InteractiveChart => ui_tree_any(&bundle.ui_tree, &|n| {
            matches!(n, UiNode::LineChart { .. } | UiNode::BarChart { .. })
        }),
        PolymorphicViewLens::QuickChecklist => {
            ui_tree_any(&bundle.ui_tree, &|n| matches!(n, UiNode::Checklist { .. }))
        }
        PolymorphicViewLens::CanonicalMarkdown => {
            ui_tree_any(&bundle.ui_tree, &|n| matches!(n, UiNode::Markdown { .. }))
        }
    }
}

/// Complete mutable aesthetic & ergonomic genome attached to an active micro-app surface.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StyleGenome {
    /// Active palette preset.
    pub palette: PalettePreset,
    /// Active typography genome.
    pub font_pair: FontPairGenome,
    /// Relative user font scale offset added to OS Dynamic Type (`clamped -0.15..=0.50`).
    #[serde(default)]
    pub font_scale_offset: f32,
    /// Active layout spacing density.
    pub density: LayoutDensity,
    /// Active corner radius shape preset.
    pub radius: CornerRadiusPreset,
    /// Active surface polarity override (`Some("light")` or `Some("dark")`; `None` uses preset default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub polarity_override: Option<String>,
    /// Whether pure `#000000` OLED black canvas is requested.
    #[serde(default)]
    pub oled_black: bool,
    /// Whether WCAG 2.1 AAA (`>= 7.0:1`) contrast floor is enforced.
    #[serde(default)]
    pub wcag_aaa: bool,
    /// Current perceptual OKLCH accent seed mutated by relative `color_tune` steps.
    pub seed_oklch: OklchColor,
    /// Ordered audit trail of applied `color_tune` operations.
    #[serde(default)]
    pub color_tune_history: Vec<String>,
    /// Optional active full-pixel spatial canvas mode (`None` preserves default adaptive layout).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spatial_mode: Option<SpatialCanvasMode>,
    /// Optional active polymorphic data view lens (`None` preserves archetype default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view_lens: Option<PolymorphicViewLens>,
    /// Optional orthogonal surface material finish (`None` resolves via [`SurfaceMaterial::default_for_palette`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_material: Option<SurfaceMaterial>,
}

impl StyleGenome {
    /// Construct a fresh [`StyleGenome`] from preset, font pair, density, and corner radius.
    pub fn from_defaults(
        palette: PalettePreset,
        font_pair: FontPairGenome,
        density: LayoutDensity,
        radius: CornerRadiusPreset,
    ) -> Self {
        Self {
            palette,
            font_pair,
            font_scale_offset: 0.0,
            density,
            radius,
            polarity_override: None,
            oled_black: matches!(
                palette,
                PalettePreset::OledFocus | PalettePreset::HighLegibility
            ),
            wcag_aaa: palette.requires_aaa_default(),
            seed_oklch: palette.seed_oklch(),
            color_tune_history: Vec::new(),
            spatial_mode: None,
            view_lens: None,
            surface_material: None,
        }
    }

    /// Return the effective orthogonal [`SurfaceMaterial`] for this genome, falling back to
    /// [`SurfaceMaterial::default_for_palette`] when no explicit material override is active.
    pub const fn effective_surface_material(&self) -> SurfaceMaterial {
        match self.surface_material {
            Some(m) => m,
            None => SurfaceMaterial::default_for_palette(self.palette),
        }
    }

    /// Apply a parsed [`ColorTuneOp`] in-place to this genome.
    pub fn apply_color_tune(&mut self, op: &ColorTuneOp) {
        match op {
            ColorTuneOp::Warmer => {
                self.seed_oklch = self.seed_oklch.step_hue_toward(35.0, 22.0);
                self.color_tune_history.push("warmer".to_string());
            }
            ColorTuneOp::Cooler => {
                self.seed_oklch = self.seed_oklch.step_hue_toward(235.0, 22.0);
                self.color_tune_history.push("cooler".to_string());
            }
            ColorTuneOp::Darker => {
                self.polarity_override = Some("dark".to_string());
                self.seed_oklch = OklchColor::new(
                    (self.seed_oklch.l - 0.04).clamp(0.35, 0.85),
                    self.seed_oklch.c,
                    self.seed_oklch.h,
                );
                self.color_tune_history.push("darker".to_string());
            }
            ColorTuneOp::Lighter => {
                self.polarity_override = Some("light".to_string());
                self.oled_black = false;
                self.seed_oklch = OklchColor::new(
                    (self.seed_oklch.l + 0.04).clamp(0.35, 0.85),
                    self.seed_oklch.c,
                    self.seed_oklch.h,
                );
                self.color_tune_history.push("lighter".to_string());
            }
            ColorTuneOp::Calmer => {
                self.seed_oklch = self.seed_oklch.scale_chroma(0.68, 0.04, 0.22);
                self.color_tune_history.push("calmer".to_string());
            }
            ColorTuneOp::Vivid => {
                self.seed_oklch = self.seed_oklch.scale_chroma(1.35, 0.10, 0.26);
                self.color_tune_history.push("vivid".to_string());
            }
            ColorTuneOp::OledBlack => {
                self.palette = PalettePreset::OledFocus;
                self.polarity_override = Some("dark".to_string());
                self.oled_black = true;
                self.color_tune_history.push("oled_black".to_string());
            }
            ColorTuneOp::WarmPaper => {
                self.palette = PalettePreset::WarmPaper;
                self.polarity_override = Some("light".to_string());
                self.oled_black = false;
                self.seed_oklch = self.seed_oklch.step_hue_toward(32.0, 18.0);
                self.color_tune_history.push("warm_paper".to_string());
            }
            ColorTuneOp::ContrastAa => {
                self.wcag_aaa = false;
                self.color_tune_history.push("contrast_aa".to_string());
            }
            ColorTuneOp::ContrastAaa => {
                self.wcag_aaa = true;
                self.color_tune_history.push("contrast_aaa".to_string());
            }
            ColorTuneOp::MaterialYouSync => {
                self.palette = PalettePreset::MaterialYouSeed;
                self.seed_oklch = PalettePreset::MaterialYouSeed.seed_oklch();
                self.color_tune_history
                    .push("material_you_sync".to_string());
            }
            ColorTuneOp::CustomHex(hex) => {
                if let Some(parsed) = OklchColor::from_hex(hex) {
                    self.seed_oklch = parsed;
                }
                self.color_tune_history.push(hex.clone());
            }
        }
    }

    /// Solve complete WCAG 2.1 verified [`ResolvedThemeTokens`] for this genome.
    pub fn resolve_theme_tokens(&self) -> ResolvedThemeTokens {
        let is_light = match self.polarity_override.as_deref() {
            Some("light") => true,
            Some("dark") => false,
            _ => self.palette.is_light_default() && !self.oled_black,
        };
        let wcag_aaa = self.wcag_aaa || self.palette.requires_aaa_default();
        let body_floor = if wcag_aaa {
            WCAG_AAA_HC_A11Y_CONTRAST_MIN
        } else {
            WCAG_AA_BODY_CONTRAST_MIN
        };
        let accent_floor = if wcag_aaa {
            WCAG_AAA_HC_A11Y_CONTRAST_MIN
        } else {
            WCAG_AA_UI_ACCENT_CONTRAST_MIN
        };

        let (bg_hex, surface_hex, surface_elevated_hex, text_primary_seed, text_muted_seed) =
            if is_light {
                match self.palette {
                    PalettePreset::WarmPaper => (
                        "#FAF7F2".to_string(),
                        "#FFFFFF".to_string(),
                        "#F1ECE3".to_string(),
                        OklchColor::new(0.20, 0.02, 45.0),
                        OklchColor::new(0.42, 0.02, 45.0),
                    ),
                    PalettePreset::NordicFrost => (
                        "#F2F6FA".to_string(),
                        "#FFFFFF".to_string(),
                        "#E7EFF7".to_string(),
                        OklchColor::new(0.19, 0.02, 255.0),
                        OklchColor::new(0.42, 0.02, 255.0),
                    ),
                    PalettePreset::TerracottaClay => (
                        "#F9F3EC".to_string(),
                        "#FFFDF9".to_string(),
                        "#EFE4D8".to_string(),
                        OklchColor::new(0.20, 0.025, 38.0),
                        OklchColor::new(0.42, 0.025, 38.0),
                    ),
                    PalettePreset::EinkMonochrome => (
                        "#F5F5F0".to_string(),
                        "#FAFAF6".to_string(),
                        "#EAEAE3".to_string(),
                        OklchColor::new(0.14, 0.0, 0.0),
                        OklchColor::new(0.32, 0.0, 0.0),
                    ),
                    _ => (
                        "#F8F9FA".to_string(),
                        "#FFFFFF".to_string(),
                        "#F1F5F9".to_string(),
                        OklchColor::new(0.18, 0.02, 250.0),
                        OklchColor::new(0.42, 0.02, 250.0),
                    ),
                }
            } else if self.oled_black || wcag_aaa {
                (
                    "#000000".to_string(),
                    "#0A0A0A".to_string(),
                    "#121212".to_string(),
                    OklchColor::new(0.98, 0.0, 0.0),
                    OklchColor::new(0.84, 0.01, self.seed_oklch.h),
                )
            } else {
                match self.palette {
                    PalettePreset::MatchaStudio => (
                        "#0D110E".to_string(),
                        "#131915".to_string(),
                        "#19211C".to_string(),
                        OklchColor::new(0.96, 0.01, 142.0),
                        OklchColor::new(0.75, 0.02, 142.0),
                    ),
                    PalettePreset::DieterIndustrial => (
                        "#111214".to_string(),
                        "#181A1D".to_string(),
                        "#202226".to_string(),
                        OklchColor::new(0.96, 0.005, 50.0),
                        OklchColor::new(0.76, 0.01, 50.0),
                    ),
                    PalettePreset::CyberAcid => (
                        "#060807".to_string(),
                        "#0C100E".to_string(),
                        "#131916".to_string(),
                        OklchColor::new(0.97, 0.01, 126.0),
                        OklchColor::new(0.76, 0.02, 126.0),
                    ),
                    _ => (
                        "#0A0C0F".to_string(),
                        "#111418".to_string(),
                        "#161B22".to_string(),
                        OklchColor::new(0.96, 0.01, self.seed_oklch.h),
                        OklchColor::new(0.74, 0.02, self.seed_oklch.h),
                    ),
                }
            };

        let active_bgs = [
            bg_hex.as_str(),
            surface_hex.as_str(),
            surface_elevated_hex.as_str(),
        ];

        let (_, text_primary_hex, text_primary_cr) =
            solve_oklch_for_contrast(text_primary_seed, &active_bgs, body_floor, !is_light);
        let (_, text_muted_hex, text_muted_cr) =
            solve_oklch_for_contrast(text_muted_seed, &active_bgs, body_floor, !is_light);
        let min_text_contrast_ratio =
            ((text_primary_cr.min(text_muted_cr)) * 100.0).round() / 100.0;

        // Solve per-theme canonical accents against layout_validator's exact surfaces.
        let dark_palette = LayoutAuditTheme::Dark.palette();
        let light_palette = LayoutAuditTheme::Light.palette();
        let night_palette = LayoutAuditTheme::NightRecovery.palette();
        let hc_palette = LayoutAuditTheme::HcA11y.palette();

        let dark_bgs = [
            dark_palette.canvas_hex,
            dark_palette.panel_hex,
            dark_palette.panel_alt_hex,
        ];
        let light_bgs = [
            light_palette.canvas_hex,
            light_palette.panel_hex,
            light_palette.panel_alt_hex,
        ];
        let night_bgs = [
            night_palette.canvas_hex,
            night_palette.panel_hex,
            night_palette.panel_alt_hex,
        ];
        let hc_bgs = [
            hc_palette.canvas_hex,
            hc_palette.panel_hex,
            hc_palette.panel_alt_hex,
        ];

        let (_, dark_hex, _) =
            solve_oklch_for_contrast(self.seed_oklch, &dark_bgs, WCAG_AA_BODY_CONTRAST_MIN, true);
        let (_, light_hex, _) = solve_oklch_for_contrast(
            self.seed_oklch,
            &light_bgs,
            WCAG_AA_BODY_CONTRAST_MIN,
            false,
        );
        let (_, night_recovery_hex, _) =
            solve_oklch_for_contrast(self.seed_oklch, &night_bgs, WCAG_AA_BODY_CONTRAST_MIN, true);
        let (hc_oklch, hc_a11y_hex, _) = solve_oklch_for_contrast(
            self.seed_oklch,
            &hc_bgs,
            WCAG_AAA_HC_A11Y_CONTRAST_MIN + 0.15,
            true,
        );
        let (univ_oklch, universal_aa_hex, _) = solve_universal_aa_accent(self.seed_oklch);

        // Choose the active portable bundle accent:
        // - In WCAG AAA / high_legibility mode, solve directly against active surfaces >= 7.0:1
        //   (on dark/OLED that matches hc_a11y_hex >= 7.0:1; on light that solves dark AAA >= 7.0:1).
        // - In standard AA mode, use `universal_aa_hex` (simultaneously >= 3.0:1 across Dark, Light,
        //   and NightRecovery!) unless custom active surfaces require an even stronger active floor.
        let (accent_oklch, accent_hex, min_accent_cr) = if wcag_aaa {
            if !is_light {
                let cr = min_contrast_against_bgs(&hc_a11y_hex, &active_bgs);
                (hc_oklch, hc_a11y_hex.clone(), cr)
            } else {
                solve_oklch_for_contrast(self.seed_oklch, &active_bgs, accent_floor, false)
            }
        } else {
            let active_cr = min_contrast_against_bgs(&universal_aa_hex, &active_bgs);
            if active_cr >= accent_floor {
                (univ_oklch, universal_aa_hex.clone(), active_cr)
            } else {
                solve_oklch_for_contrast(self.seed_oklch, &active_bgs, accent_floor, !is_light)
            }
        };

        ResolvedThemeTokens {
            preset: self.palette,
            polarity: if is_light {
                "light".to_string()
            } else {
                "dark".to_string()
            },
            wcag_aaa_enforced: wcag_aaa,
            bg_hex,
            surface_hex,
            surface_elevated_hex,
            text_primary_hex,
            text_muted_hex,
            accent_hex,
            accent_oklch,
            per_theme: PerThemeAccents {
                dark_hex,
                light_hex,
                night_recovery_hex,
                hc_a11y_hex,
                universal_aa_hex,
            },
            min_text_contrast_ratio,
            min_accent_contrast_ratio: (min_accent_cr * 100.0).round() / 100.0,
            surface_material: Some(self.effective_surface_material()),
        }
    }
}

// ============================================================================
// 4. Semantic Slots, Contextual JEPA Chips & AppArchetypeSpec
// ============================================================================

/// Canonical semantic slot identifiers present across every recalled archetype layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SemanticSlotName {
    /// Top hero KPI metric summary grid.
    HeroKpi,
    /// Primary visual chart, progress ring/bar, or interval timer card.
    PrimaryChart,
    /// Domain-tailored quick-entry form card.
    QuickAdd,
    /// Search bar + segmented filter pill bar.
    FilterBar,
    /// Main interactive checklist, structured table, or record list card.
    MainList,
    /// Bottom primary CTA & local export action bar.
    BottomCta,
    /// Honest device-specific capability & sensor status HUD card.
    DeviceHud,
}

impl SemanticSlotName {
    /// All 7 canonical semantic slot names.
    pub const ALL: [Self; 7] = [
        Self::HeroKpi,
        Self::PrimaryChart,
        Self::QuickAdd,
        Self::FilterBar,
        Self::MainList,
        Self::BottomCta,
        Self::DeviceHud,
    ];

    /// Canonical `snake_case` slot identifier.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::HeroKpi => "hero_kpi",
            Self::PrimaryChart => "primary_chart",
            Self::QuickAdd => "quick_add",
            Self::FilterBar => "filter_bar",
            Self::MainList => "main_list",
            Self::BottomCta => "bottom_cta",
            Self::DeviceHud => "device_hud",
        }
    }

    /// Deterministic `UiNode` container ID corresponding to this semantic slot.
    pub const fn node_id(self) -> &'static str {
        match self {
            Self::HeroKpi => "slot_hero_kpi",
            Self::PrimaryChart => "slot_primary_chart",
            Self::QuickAdd => "slot_quick_add",
            Self::FilterBar => "slot_filter_bar",
            Self::MainList => "slot_main_list",
            Self::BottomCta => "slot_bottom_cta",
            Self::DeviceHud => "slot_device_hud",
        }
    }

    /// Parse a slot name (with or without `"slot:"` / `"slot_"` prefix).
    pub fn parse(raw: &str) -> Option<Self> {
        let cleaned = raw.trim().to_ascii_lowercase().replace('-', "_");
        let stripped = cleaned
            .strip_prefix("slot:")
            .or_else(|| cleaned.strip_prefix("slot_"))
            .unwrap_or(&cleaned);
        match stripped {
            "hero_kpi" | "hero" | "kpi" => Some(Self::HeroKpi),
            "primary_chart" | "chart" | "visual" => Some(Self::PrimaryChart),
            "quick_add" | "form" | "input" | "add" => Some(Self::QuickAdd),
            "filter_bar" | "filter" | "search" => Some(Self::FilterBar),
            "main_list" | "list" | "table" | "checklist" => Some(Self::MainList),
            "bottom_cta" | "cta" | "actions" | "footer" => Some(Self::BottomCta),
            "device_hud" | "hud" | "device" | "sensors" => Some(Self::DeviceHud),
            _ => None,
        }
    }
}

/// Descriptive mapping of all 7 semantic slots for an [`AppArchetypeSpec`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SemanticSlotsSpec {
    /// Hero KPI slot node ID and summary role.
    pub hero_kpi: String,
    /// Primary visual slot node ID and summary role.
    pub primary_chart: String,
    /// Quick-add form slot node ID and summary role.
    pub quick_add: String,
    /// Filter/search bar slot node ID and summary role.
    pub filter_bar: String,
    /// Main list/table/checklist slot node ID and summary role.
    pub main_list: String,
    /// Bottom primary/export CTA bar slot node ID and summary role.
    pub bottom_cta: String,
    /// Honest device capability HUD slot node ID and summary role.
    pub device_hud: String,
}

/// Directly executable 1-click contextual JEPA next-step suggestion chip returned on every
/// archetype recall and UI sculpt receipt (`< 2 ms` zero-LLM execution).
///
/// Every receipt always emits exactly 4 orthogonal chips covering:
/// 1. `"aesthetic"` — OKLCH palette/typography/contrast refinement
/// 2. `"add_object"` — domain-aware missing widget or layout transformation
/// 3. `"device_feature"` — honest device-specific hardware/OS capability upgrade
/// 4. `"share_lock"` — offline CSV / encrypted `.swzip` export or lock hardening
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OneClickNextStepSuggestion {
    /// 1-based display index (`1..=4`).
    pub index: u8,
    /// Stable machine-readable chip identifier (e.g., `"chip_1_aesthetic_warm_paper"`).
    pub id: String,
    /// Concise 1-tap chip caption rendered below the sculpted surface.
    pub label: String,
    /// Short human-readable subtitle explaining the immediate effect of tapping this chip.
    pub subtitle: String,
    /// Orthogonal suggestion pillar (`"aesthetic"`, `"add_object"`, `"device_feature"`, `"share_lock"`).
    pub category: String,
    /// Optional bound [`DeviceSpecificFeature`] wire tag when this chip activates or adapts hardware.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_feature_tag: Option<String>,
    /// Pre-compiled directly executable tool name (e.g., `"sculpt_ui_surface"`).
    pub tool_name: String,
    /// Pre-compiled directly executable JSON arguments for zero-LLM `< 2 ms` execution.
    pub tool_args: Value,
}

/// Rich catalog metadata specification for one of the 100 canonical micro-app archetypes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppArchetypeSpec {
    /// Canonical `snake_case` archetype identifier (`[a-z0-9_]{1,48}`).
    pub id: String,
    /// Owning archetype family (`F1..=F10`).
    pub family: ArchetypeFamily,
    /// Store/category craft inspiration label (e.g., `"Tiimo (App Store 2025)"`).
    pub store_inspiration: String,
    /// Default user-visible navigation title.
    pub default_title: String,
    /// Concise product tagline describing the offline-first workflow.
    pub tagline: String,
    /// Default OKLCH palette preset.
    pub default_palette: PalettePreset,
    /// Default typography pairing genome.
    pub default_font_pair: FontPairGenome,
    /// Default spacing density preset.
    pub default_density: LayoutDensity,
    /// Default orthogonal surface material finish derived from `default_palette`.
    #[serde(default)]
    pub default_surface_material: SurfaceMaterial,
    /// Semantic slot map for all 7 canonical regions.
    pub semantic_slots: SemanticSlotsSpec,
    /// Device-specific hardware/OS capabilities bound to this archetype.
    pub device_capabilities: Vec<DeviceSpecificFeature>,
    /// Honest fallback behavior explanations keyed by feature wire name.
    pub fallback_behaviors: BTreeMap<String, String>,
    /// Exactly 4 orthogonal 1-click JEPA next-step chips (`aesthetic`, `add_object`, `device_feature`, `share_lock`).
    pub curated_next_steps: Vec<OneClickNextStepSuggestion>,
}

// ============================================================================
// 5. All 100 Canonical Parametric Archetype Seeds (10 Families × 10 Apps)
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PrimaryVisualKind {
    LineChart,
    BarChart,
    ProgressBar,
    Timer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MainListKind {
    Checklist,
    Table,
    List,
}

#[derive(Debug, Clone, Copy)]
struct ArchetypeSeed {
    id: &'static str,
    family: ArchetypeFamily,
    store_inspiration: &'static str,
    default_title: &'static str,
    tagline: &'static str,
    default_palette: PalettePreset,
    default_font_pair: FontPairGenome,
    default_density: LayoutDensity,
    default_radius: CornerRadiusPreset,
    layout_template: AppLayoutTemplate,
    collection: &'static str,
    hero_metric_label: &'static str,
    hero_metric_key: &'static str,
    hero_metric_unit: &'static str,
    secondary_metric_label: &'static str,
    secondary_goal: f64,
    primary_visual: PrimaryVisualKind,
    primary_visual_title: &'static str,
    x_field: &'static str,
    y_field: &'static str,
    quick_add_title: &'static str,
    input_label: &'static str,
    input_field: &'static str,
    numeric_label: &'static str,
    numeric_field: &'static str,
    submit_label: &'static str,
    filter_options: [&'static str; 3],
    main_list_kind: MainListKind,
    main_list_title: &'static str,
    table_cols: [(&'static str, &'static str); 3],
    cta_label: &'static str,
    voice_phrase: &'static str,
    device_capabilities: &'static [DeviceSpecificFeature],
    curve_polarity: CurvePolarity,
}

use AppLayoutTemplate as LT;
use ArchetypeFamily as AF;
use CornerRadiusPreset as CR;
use CurvePolarity as CP;
use DeviceSpecificFeature as DF;
use FontPairGenome as FP;
use LayoutDensity as LD;
use MainListKind as ML;
use PalettePreset as PP;
use PrimaryVisualKind as PV;

const ARCHETYPE_SEEDS: &[ArchetypeSeed; CANONICAL_ARCHETYPE_COUNT] = &[
    // ------------------------------------------------------------------------
    // F1: productivity_time (10)
    // ------------------------------------------------------------------------
    ArchetypeSeed {
        id: "tiimo_visual_timeline",
        family: AF::ProductivityTime,
        store_inspiration: "Tiimo (App Store 2025)",
        default_title: "Visual Day Timeline",
        tagline: "Color-coded calm visual timeblocks with tactile countdowns and zero cloud sync.",
        default_palette: PP::CalmTimeline,
        default_font_pair: FP::SoftRounded,
        default_density: LD::Cozy,
        default_radius: CR::PillSoft,
        layout_template: LT::FocusStage,
        collection: "time_blocks",
        hero_metric_label: "Blocks Complete",
        hero_metric_key: "blocks_done",
        hero_metric_unit: "blocks",
        secondary_metric_label: "Daily Focus Goal",
        secondary_goal: 8.0,
        primary_visual: PV::Timer,
        primary_visual_title: "Active Timeblock Countdown",
        x_field: "slot",
        y_field: "minutes",
        quick_add_title: "Schedule Visual Block",
        input_label: "Block Activity",
        input_field: "title",
        numeric_label: "Duration (min)",
        numeric_field: "minutes",
        submit_label: "Add Block",
        filter_options: ["Now", "Today", "Routine"],
        main_list_kind: ML::Checklist,
        main_list_title: "Today's Visual Schedule",
        table_cols: [("title", "Block"), ("minutes", "Min"), ("done", "Done")],
        cta_label: "Start Next Block",
        voice_phrase: "add visual timeblock",
        device_capabilities: &[DF::LiveActivityDynamicIsland, DF::CoreHaptics, DF::OfflineSttVoice, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "things3_focused_tasks",
        family: AF::ProductivityTime,
        store_inspiration: "Things 3 (Apple Design Award)",
        default_title: "Focused Today Tasks",
        tagline: "Ultra-crisp Today, Upcoming, and Evening task studio with zero distraction.",
        default_palette: PP::WarmPaper,
        default_font_pair: FP::SystemClean,
        default_density: LD::Cozy,
        default_radius: CR::Soft,
        layout_template: LT::TrackerLog,
        collection: "focus_tasks",
        hero_metric_label: "Today Remaining",
        hero_metric_key: "tasks_open",
        hero_metric_unit: "tasks",
        secondary_metric_label: "Completion Ring",
        secondary_goal: 10.0,
        primary_visual: PV::ProgressBar,
        primary_visual_title: "Today Completion Progress",
        x_field: "day",
        y_field: "completed_count",
        quick_add_title: "Quick Capture Task",
        input_label: "Task Title",
        input_field: "title",
        numeric_label: "Estimate (min)",
        numeric_field: "minutes",
        submit_label: "Save Task",
        filter_options: ["Today", "Evening", "Logbook"],
        main_list_kind: ML::Checklist,
        main_list_title: "Today's Focused List",
        table_cols: [("title", "Task"), ("minutes", "Est"), ("done", "Done")],
        cta_label: "Log Completed",
        voice_phrase: "add task for today",
        device_capabilities: &[DF::CoreHaptics, DF::OfflineSttVoice, DF::FoldableDualPane, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "todoist_gtd_inbox",
        family: AF::ProductivityTime,
        store_inspiration: "Todoist GTD",
        default_title: "GTD Capture Inbox",
        tagline: "Rapid natural-language inbox capture, priority triage, and karma streak tracking.",
        default_palette: PP::BrutalistInk,
        default_font_pair: FP::StudioGrotesk,
        default_density: LD::Compact,
        default_radius: CR::Soft,
        layout_template: LT::TrackerLog,
        collection: "gtd_items",
        hero_metric_label: "Inbox Zero Count",
        hero_metric_key: "inbox_total",
        hero_metric_unit: "items",
        secondary_metric_label: "Weekly GTD Quota",
        secondary_goal: 25.0,
        primary_visual: PV::BarChart,
        primary_visual_title: "Daily Processed Actions",
        x_field: "day",
        y_field: "processed",
        quick_add_title: "Capture to Inbox",
        input_label: "Next Action",
        input_field: "title",
        numeric_label: "Priority (1-4)",
        numeric_field: "priority",
        submit_label: "Capture",
        filter_options: ["Inbox", "P1", "Waiting"],
        main_list_kind: ML::Checklist,
        main_list_title: "Actionable Queue",
        table_cols: [("title", "Action"), ("priority", "P"), ("done", "Done")],
        cta_label: "Triage Inbox",
        voice_phrase: "capture inbox task",
        device_capabilities: &[DF::OfflineSttVoice, DF::MaterialYouDynamicColor, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "ticktick_habit_tasks",
        family: AF::ProductivityTime,
        store_inspiration: "TickTick Habits + Pomo",
        default_title: "Habit & Pomo Matrix",
        tagline: "Unified daily habit check-ins, Eisenhower priority matrix, and Pomodoro timer.",
        default_palette: PP::TactilePlay,
        default_font_pair: FP::SoftRounded,
        default_density: LD::Cozy,
        default_radius: CR::PillSoft,
        layout_template: LT::DashboardGrid,
        collection: "habit_logs",
        hero_metric_label: "Habit Streak",
        hero_metric_key: "habit_streak",
        hero_metric_unit: "days",
        secondary_metric_label: "Daily Check-Ins",
        secondary_goal: 6.0,
        primary_visual: PV::Timer,
        primary_visual_title: "Pomodoro Sprint Timer",
        x_field: "day",
        y_field: "pomos",
        quick_add_title: "Add Habit Check-In",
        input_label: "Habit Name",
        input_field: "title",
        numeric_label: "Target Mins",
        numeric_field: "minutes",
        submit_label: "Log Habit",
        filter_options: ["Morning", "Focus", "Night"],
        main_list_kind: ML::Checklist,
        main_list_title: "Daily Habit Tracker",
        table_cols: [("title", "Habit"), ("minutes", "Min"), ("done", "Done")],
        cta_label: "Complete Habit",
        voice_phrase: "log daily habit",
        device_capabilities: &[DF::LiveActivityDynamicIsland, DF::CoreHaptics, DF::OfflineSttVoice, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "fantastical_command_calendar",
        family: AF::ProductivityTime,
        store_inspiration: "Fantastical Calendar",
        default_title: "Command Calendar",
        tagline: "Offline agenda timeline with rapid event parsing and private meeting briefs.",
        default_palette: PP::SwissFinance,
        default_font_pair: FP::SystemClean,
        default_density: LD::Cozy,
        default_radius: CR::Soft,
        layout_template: LT::MasterDetailSplit,
        collection: "calendar_events",
        hero_metric_label: "Events Today",
        hero_metric_key: "events_today",
        hero_metric_unit: "events",
        secondary_metric_label: "Focus Hours Open",
        secondary_goal: 6.0,
        primary_visual: PV::BarChart,
        primary_visual_title: "Weekly Scheduled Hours",
        x_field: "day",
        y_field: "hours",
        quick_add_title: "Quick Schedule Event",
        input_label: "Event Summary",
        input_field: "title",
        numeric_label: "Duration (min)",
        numeric_field: "minutes",
        submit_label: "Add Event",
        filter_options: ["Day", "Week", "Agenda"],
        main_list_kind: ML::Table,
        main_list_title: "Upcoming Agenda",
        table_cols: [("title", "Event"), ("minutes", "Min"), ("slot", "Time")],
        cta_label: "Brief Next Event",
        voice_phrase: "schedule calendar event",
        device_capabilities: &[DF::LiveActivityDynamicIsland, DF::FoldableDualPane, DF::OfflineSttVoice, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Flat,
    },
    ArchetypeSeed {
        id: "motion_ai_timeblock",
        family: AF::ProductivityTime,
        store_inspiration: "Motion Auto-Timeblock",
        default_title: "Auto Timeblock Planner",
        tagline: "Deadline-weighted local deep-work block allocator with zero cloud telemetry.",
        default_palette: PP::MidnightEmerald,
        default_font_pair: FP::StudioGrotesk,
        default_density: LD::Compact,
        default_radius: CR::Soft,
        layout_template: LT::DashboardGrid,
        collection: "deep_blocks",
        hero_metric_label: "Deep Work Scheduled",
        hero_metric_key: "deep_minutes",
        hero_metric_unit: "min",
        secondary_metric_label: "Daily Deep Quota",
        secondary_goal: 240.0,
        primary_visual: PV::BarChart,
        primary_visual_title: "Allocated Deep-Work Capacity",
        x_field: "day",
        y_field: "minutes",
        quick_add_title: "Queue Deadline Task",
        input_label: "Deliverable",
        input_field: "title",
        numeric_label: "Work Mins",
        numeric_field: "minutes",
        submit_label: "Auto-Slot",
        filter_options: ["Deep", "Urgent", "Buffer"],
        main_list_kind: ML::Table,
        main_list_title: "Priority Timeblocks",
        table_cols: [("title", "Deliverable"), ("minutes", "Min"), ("done", "State")],
        cta_label: "Rebalance Day",
        voice_phrase: "timeblock deep work",
        device_capabilities: &[DF::LiveActivityDynamicIsland, DF::WebGpuStudioGrid, DF::OfflineSttVoice, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "focus_friend_detox_timer",
        family: AF::ProductivityTime,
        store_inspiration: "Focus Friend (App Store 2025)",
        default_title: "Focus Detox Timer",
        tagline: "Gentle screen-detox session timer celebrating uninterrupted deep-focus streaks.",
        default_palette: PP::OledFocus,
        default_font_pair: FP::SoftRounded,
        default_density: LD::RelaxedA11y,
        default_radius: CR::PillSoft,
        layout_template: LT::FocusStage,
        collection: "detox_sessions",
        hero_metric_label: "Uninterrupted Mins",
        hero_metric_key: "detox_minutes",
        hero_metric_unit: "min",
        secondary_metric_label: "Daily Calm Goal",
        secondary_goal: 120.0,
        primary_visual: PV::Timer,
        primary_visual_title: "Active Focus Detox",
        x_field: "day",
        y_field: "minutes",
        quick_add_title: "Log Focus Session",
        input_label: "Session Intention",
        input_field: "title",
        numeric_label: "Minutes",
        numeric_field: "minutes",
        submit_label: "Start & Log",
        filter_options: ["25m", "45m", "90m"],
        main_list_kind: ML::Checklist,
        main_list_title: "Detox Ritual Checklist",
        table_cols: [("title", "Intention"), ("minutes", "Min"), ("done", "Kept")],
        cta_label: "Lock Focus Session",
        voice_phrase: "start focus detox timer",
        device_capabilities: &[DF::LiveActivityDynamicIsland, DF::CoreHaptics, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "notion_block_workspace",
        family: AF::ProductivityTime,
        store_inspiration: "Notion Block Studio",
        default_title: "Offline Block Workspace",
        tagline: "Structured local wiki pages, project tables, and encrypted markdown blocks.",
        default_palette: PP::WarmPaper,
        default_font_pair: FP::EditorialSerif,
        default_density: LD::Cozy,
        default_radius: CR::Soft,
        layout_template: LT::MasterDetailSplit,
        collection: "wiki_blocks",
        hero_metric_label: "Workspace Pages",
        hero_metric_key: "page_count",
        hero_metric_unit: "pages",
        secondary_metric_label: "Weekly Knowledge Base",
        secondary_goal: 20.0,
        primary_visual: PV::ProgressBar,
        primary_visual_title: "Documentation Coverage",
        x_field: "day",
        y_field: "words",
        quick_add_title: "Create Page Block",
        input_label: "Page Heading",
        input_field: "title",
        numeric_label: "Word Count",
        numeric_field: "words",
        submit_label: "Add Block",
        filter_options: ["Pages", "Specs", "Tasks"],
        main_list_kind: ML::List,
        main_list_title: "Encrypted Workspace Pages",
        table_cols: [("title", "Page"), ("words", "Words"), ("done", "Pinned")],
        cta_label: "Export Markdown",
        voice_phrase: "create workspace note",
        device_capabilities: &[DF::FoldableDualPane, DF::WebGpuStudioGrid, DF::OfflineSttVoice, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "obsidian_graph_notes",
        family: AF::ProductivityTime,
        store_inspiration: "Obsidian Local Vault",
        default_title: "Local Graph Notes",
        tagline: "Bidirectional local zettelkasten notes with tag clusters and zero vendor lock-in.",
        default_palette: PP::MidnightEmerald,
        default_font_pair: FP::TerminalMono,
        default_density: LD::Compact,
        default_radius: CR::Sharp,
        layout_template: LT::FeedJournal,
        collection: "graph_notes",
        hero_metric_label: "Linked Notes",
        hero_metric_key: "note_count",
        hero_metric_unit: "notes",
        secondary_metric_label: "Evergreen Target",
        secondary_goal: 50.0,
        primary_visual: PV::LineChart,
        primary_visual_title: "Knowledge Graph Growth",
        x_field: "day",
        y_field: "links",
        quick_add_title: "Capture Atomic Note",
        input_label: "Zettel Title",
        input_field: "title",
        numeric_label: "Backlinks",
        numeric_field: "links",
        submit_label: "Store Note",
        filter_options: ["Daily", "Evergreen", "Tags"],
        main_list_kind: ML::List,
        main_list_title: "Vault Markdown Notes",
        table_cols: [("title", "Note"), ("links", "Links"), ("done", "Done")],
        cta_label: "Seal Vault Bundle",
        voice_phrase: "capture atomic zettel note",
        device_capabilities: &[DF::FoldableDualPane, DF::WebGpuStudioGrid, DF::SecureEnclavePq, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "notability_pdf_study_studio",
        family: AF::ProductivityTime,
        store_inspiration: "Notability Study Studio",
        default_title: "PDF & Ink Study Studio",
        tagline: "Local PDF annotation deck, Apple Pencil markup notes, and OCR excerpt capture.",
        default_palette: PP::CalmTimeline,
        default_font_pair: FP::EditorialSerif,
        default_density: LD::Cozy,
        default_radius: CR::Soft,
        layout_template: LT::MasterDetailSplit,
        collection: "study_annotations",
        hero_metric_label: "Annotated Pages",
        hero_metric_key: "pages_marked",
        hero_metric_unit: "pages",
        secondary_metric_label: "Course Packet Goal",
        secondary_goal: 40.0,
        primary_visual: PV::ProgressBar,
        primary_visual_title: "Packet Review Completion",
        x_field: "day",
        y_field: "pages",
        quick_add_title: "Capture Study Annotation",
        input_label: "Document & Section",
        input_field: "title",
        numeric_label: "Page Number",
        numeric_field: "pages",
        submit_label: "Save Markup",
        filter_options: ["PDFs", "Ink", "OCR"],
        main_list_kind: ML::List,
        main_list_title: "Study Notebook Binder",
        table_cols: [("title", "Section"), ("pages", "Page"), ("done", "Reviewed")],
        cta_label: "Scan Study Page",
        voice_phrase: "capture study annotation",
        device_capabilities: &[DF::ApplePencilProMotion, DF::AppleVisionOcr, DF::MlKitBarcodeOcr, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },

    // ------------------------------------------------------------------------
    // F2: saas_revops_work (10)
    // ------------------------------------------------------------------------
    ArchetypeSeed {
        id: "hubspot_crm_deal_pipeline",
        family: AF::SaasRevopsWork,
        store_inspiration: "HubSpot Sales Hub",
        default_title: "CRM Deal Pipeline",
        tagline: "Offline-first deal stages, weighted forecast value, and rapid post-call field notes.",
        default_palette: PP::SolarAmber,
        default_font_pair: FP::SwissFinance,
        default_density: LD::Compact,
        default_radius: CR::Soft,
        layout_template: LT::DashboardGrid,
        collection: "crm_deals",
        hero_metric_label: "Weighted Pipeline",
        hero_metric_key: "pipeline_usd",
        hero_metric_unit: "USD",
        secondary_metric_label: "Quarterly Quota",
        secondary_goal: 250_000.0,
        primary_visual: PV::BarChart,
        primary_visual_title: "Deal Value by Stage",
        x_field: "stage",
        y_field: "amount",
        quick_add_title: "Log Opportunity",
        input_label: "Account & Deal",
        input_field: "title",
        numeric_label: "Amount (USD)",
        numeric_field: "amount",
        submit_label: "Save Deal",
        filter_options: ["Qualify", "Proposal", "Commit"],
        main_list_kind: ML::Table,
        main_list_title: "Active Deal Board",
        table_cols: [("title", "Account"), ("amount", "Value"), ("stage", "Stage")],
        cta_label: "Export Forecast CSV",
        voice_phrase: "log crm deal update",
        device_capabilities: &[DF::OfflineSttVoice, DF::FoldableDualPane, DF::WebGpuStudioGrid, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "hubspot_support_ticket_triage",
        family: AF::SaasRevopsWork,
        store_inspiration: "HubSpot Service Hub",
        default_title: "Support Ticket Triage",
        tagline: "SLA countdown triage queue, escalation tags, and encrypted resolution runbooks.",
        default_palette: PP::SwissFinance,
        default_font_pair: FP::CompactPro,
        default_density: LD::Compact,
        default_radius: CR::Soft,
        layout_template: LT::TrackerLog,
        collection: "support_tickets",
        hero_metric_label: "Open Tickets",
        hero_metric_key: "open_tickets",
        hero_metric_unit: "tickets",
        secondary_metric_label: "SLA Compliance",
        secondary_goal: 100.0,
        primary_visual: PV::BarChart,
        primary_visual_title: "Ticket Volume by Priority",
        x_field: "priority",
        y_field: "count",
        quick_add_title: "Log Support Case",
        input_label: "Ticket Summary",
        input_field: "title",
        numeric_label: "SLA Mins",
        numeric_field: "sla_mins",
        submit_label: "Triage Case",
        filter_options: ["Urgent", "Open", "Solved"],
        main_list_kind: ML::Table,
        main_list_title: "Active Ticket Queue",
        table_cols: [("title", "Ticket"), ("sla_mins", "SLA"), ("done", "Status")],
        cta_label: "Escalate P1",
        voice_phrase: "triage support ticket",
        device_capabilities: &[DF::OfflineSttVoice, DF::FoldableDualPane, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Flat,
    },
    ArchetypeSeed {
        id: "hubspot_campaign_analytics_hud",
        family: AF::SaasRevopsWork,
        store_inspiration: "HubSpot Marketing Hub",
        default_title: "Campaign Analytics HUD",
        tagline: "Local attribution rollups, funnel conversion curves, and CAC payback checkpoints.",
        default_palette: PP::TactilePlay,
        default_font_pair: FP::StudioGrotesk,
        default_density: LD::Cozy,
        default_radius: CR::Soft,
        layout_template: LT::DashboardGrid,
        collection: "campaign_metrics",
        hero_metric_label: "Qualified Leads",
        hero_metric_key: "mql_total",
        hero_metric_unit: "MQL",
        secondary_metric_label: "Monthly Funnel Goal",
        secondary_goal: 500.0,
        primary_visual: PV::LineChart,
        primary_visual_title: "Conversion Trend Curve",
        x_field: "week",
        y_field: "leads",
        quick_add_title: "Record Campaign Snapshot",
        input_label: "Campaign Name",
        input_field: "title",
        numeric_label: "Leads Generated",
        numeric_field: "leads",
        submit_label: "Record Metric",
        filter_options: ["Paid", "Organic", "Email"],
        main_list_kind: ML::Table,
        main_list_title: "Campaign Performance",
        table_cols: [("title", "Campaign"), ("leads", "Leads"), ("done", "Active")],
        cta_label: "Export Attribution CSV",
        voice_phrase: "log campaign conversion snapshot",
        device_capabilities: &[DF::WebGpuStudioGrid, DF::FoldableDualPane, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "salesforce_account_brief",
        family: AF::SaasRevopsWork,
        store_inspiration: "Salesforce Mobile Brief",
        default_title: "Executive Account Brief",
        tagline: "Pre-meeting offline customer dossier, stakeholder map, and renewal risk radar.",
        default_palette: PP::SwissFinance,
        default_font_pair: FP::SystemClean,
        default_density: LD::Cozy,
        default_radius: CR::Soft,
        layout_template: LT::MasterDetailSplit,
        collection: "account_briefs",
        hero_metric_label: "Account ARR",
        hero_metric_key: "account_arr",
        hero_metric_unit: "USD",
        secondary_metric_label: "Health Score",
        secondary_goal: 100.0,
        primary_visual: PV::ProgressBar,
        primary_visual_title: "Renewal Readiness Index",
        x_field: "quarter",
        y_field: "health",
        quick_add_title: "Add Stakeholder Note",
        input_label: "Account & Executive",
        input_field: "title",
        numeric_label: "ARR (kUSD)",
        numeric_field: "arr_k",
        submit_label: "Save Brief",
        filter_options: ["Enterprise", "Renewal", "Risk"],
        main_list_kind: ML::Table,
        main_list_title: "Account Dossiers",
        table_cols: [("title", "Account"), ("arr_k", "ARR k"), ("done", "Ready")],
        cta_label: "Brief Account",
        voice_phrase: "update executive account brief",
        device_capabilities: &[DF::OfflineSttVoice, DF::SecureEnclavePq, DF::StrongBoxKeystore, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "linear_sprint_issue_tracker",
        family: AF::SaasRevopsWork,
        store_inspiration: "Linear Mobile",
        default_title: "Sprint Issue Tracker",
        tagline: "Keyboard-fast cycle triage, issue velocity burn-up, and zero-lag state transitions.",
        default_palette: PP::OledFocus,
        default_font_pair: FP::CompactPro,
        default_density: LD::Compact,
        default_radius: CR::Sharp,
        layout_template: LT::TrackerLog,
        collection: "sprint_issues",
        hero_metric_label: "Cycle Velocity",
        hero_metric_key: "points_closed",
        hero_metric_unit: "pts",
        secondary_metric_label: "Sprint Commitment",
        secondary_goal: 40.0,
        primary_visual: PV::LineChart,
        primary_visual_title: "Cycle Burn-Up Velocity",
        x_field: "day",
        y_field: "points",
        quick_add_title: "Create Sprint Issue",
        input_label: "Issue Title",
        input_field: "title",
        numeric_label: "Story Points",
        numeric_field: "points",
        submit_label: "File Issue",
        filter_options: ["Backlog", "Active", "Review"],
        main_list_kind: ML::Checklist,
        main_list_title: "Current Cycle Issues",
        table_cols: [("title", "Issue"), ("points", "Pts"), ("done", "Shipped")],
        cta_label: "Close Issue",
        voice_phrase: "create sprint issue",
        device_capabilities: &[DF::WebGpuStudioGrid, DF::FoldableDualPane, DF::OfflineSttVoice, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "airtable_relational_grid",
        family: AF::SaasRevopsWork,
        store_inspiration: "Airtable Interfaces",
        default_title: "Relational Record Grid",
        tagline: "Offline multi-view structured database grid with custom fields and instant filtering.",
        default_palette: PP::WarmPaper,
        default_font_pair: FP::CompactPro,
        default_density: LD::Compact,
        default_radius: CR::Sharp,
        layout_template: LT::DashboardGrid,
        collection: "grid_records",
        hero_metric_label: "Total Records",
        hero_metric_key: "record_count",
        hero_metric_unit: "rows",
        secondary_metric_label: "Base Completeness",
        secondary_goal: 100.0,
        primary_visual: PV::BarChart,
        primary_visual_title: "Records by Category",
        x_field: "category",
        y_field: "value",
        quick_add_title: "Insert Grid Row",
        input_label: "Record Name",
        input_field: "title",
        numeric_label: "Numeric Value",
        numeric_field: "value",
        submit_label: "Insert Row",
        filter_options: ["Grid", "Grouped", "Filtered"],
        main_list_kind: ML::Table,
        main_list_title: "Relational Table View",
        table_cols: [("title", "Record"), ("value", "Value"), ("done", "Verified")],
        cta_label: "Export Table CSV",
        voice_phrase: "add row to relational grid",
        device_capabilities: &[DF::FoldableDualPane, DF::WebGpuStudioGrid, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Flat,
    },
    ArchetypeSeed {
        id: "asana_project_milestones",
        family: AF::SaasRevopsWork,
        store_inspiration: "Asana Milestones",
        default_title: "Project Milestones Board",
        tagline: "Cross-functional launch milestones, owner dependencies, and readiness checklists.",
        default_palette: PP::TactilePlay,
        default_font_pair: FP::StudioGrotesk,
        default_density: LD::Cozy,
        default_radius: CR::Soft,
        layout_template: LT::TrackerLog,
        collection: "milestones",
        hero_metric_label: "Milestones On Track",
        hero_metric_key: "milestones_ok",
        hero_metric_unit: "done",
        secondary_metric_label: "Launch Readiness",
        secondary_goal: 12.0,
        primary_visual: PV::ProgressBar,
        primary_visual_title: "Release Milestone Progress",
        x_field: "phase",
        y_field: "pct",
        quick_add_title: "Add Project Milestone",
        input_label: "Milestone Goal",
        input_field: "title",
        numeric_label: "Completion %",
        numeric_field: "pct",
        submit_label: "Add Milestone",
        filter_options: ["On Track", "At Risk", "Done"],
        main_list_kind: ML::Checklist,
        main_list_title: "Launch Milestone Checklist",
        table_cols: [("title", "Milestone"), ("pct", "%"), ("done", "Done")],
        cta_label: "Update Status",
        voice_phrase: "add project milestone",
        device_capabilities: &[DF::FoldableDualPane, DF::OfflineSttVoice, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "stripe_revenue_mrr_hud",
        family: AF::SaasRevopsWork,
        store_inspiration: "Stripe Dashboard",
        default_title: "Revenue & MRR HUD",
        tagline: "Live offline MRR ledger, net dollar retention tracking, and payout reconciliation.",
        default_palette: PP::MidnightEmerald,
        default_font_pair: FP::SwissFinance,
        default_density: LD::Cozy,
        default_radius: CR::Soft,
        layout_template: LT::DashboardGrid,
        collection: "mrr_snapshots",
        hero_metric_label: "Monthly Recurring",
        hero_metric_key: "mrr_usd",
        hero_metric_unit: "USD",
        secondary_metric_label: "ARR Milestone",
        secondary_goal: 100_000.0,
        primary_visual: PV::LineChart,
        primary_visual_title: "MRR Growth Trajectory",
        x_field: "month",
        y_field: "mrr",
        quick_add_title: "Log Revenue Event",
        input_label: "Customer / Plan",
        input_field: "title",
        numeric_label: "MRR Delta (USD)",
        numeric_field: "mrr",
        submit_label: "Record MRR",
        filter_options: ["New", "Expansion", "Churn"],
        main_list_kind: ML::Table,
        main_list_title: "Subscription Ledger",
        table_cols: [("title", "Account"), ("mrr", "MRR"), ("done", "Paid")],
        cta_label: "Export Finance CSV",
        voice_phrase: "record revenue snapshot",
        device_capabilities: &[DF::LiveActivityDynamicIsland, DF::WebGpuStudioGrid, DF::SecureEnclavePq, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "calendly_booking_scheduler",
        family: AF::SaasRevopsWork,
        store_inspiration: "Calendly Mobile",
        default_title: "Booking Slot Scheduler",
        tagline: "Private availability slots, buffer rules, and offline 1-tap booking confirmations.",
        default_palette: PP::CalmTimeline,
        default_font_pair: FP::SystemClean,
        default_density: LD::Cozy,
        default_radius: CR::PillSoft,
        layout_template: LT::TrackerLog,
        collection: "booking_slots",
        hero_metric_label: "Confirmed Bookings",
        hero_metric_key: "bookings_total",
        hero_metric_unit: "slots",
        secondary_metric_label: "Weekly Open Slots",
        secondary_goal: 15.0,
        primary_visual: PV::BarChart,
        primary_visual_title: "Bookings per Day",
        x_field: "day",
        y_field: "minutes",
        quick_add_title: "Add Booking Slot",
        input_label: "Guest & Topic",
        input_field: "title",
        numeric_label: "Length (min)",
        numeric_field: "minutes",
        submit_label: "Confirm Slot",
        filter_options: ["Today", "This Week", "Open"],
        main_list_kind: ML::Table,
        main_list_title: "Scheduled Bookings",
        table_cols: [("title", "Booking"), ("minutes", "Min"), ("done", "Confirmed")],
        cta_label: "Copy Slot Summary",
        voice_phrase: "add client booking slot",
        device_capabilities: &[DF::CoreHaptics, DF::OfflineSttVoice, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Flat,
    },
    ArchetypeSeed {
        id: "docusign_contract_quote_vault",
        family: AF::SaasRevopsWork,
        store_inspiration: "DocuSign Agreement Vault",
        default_title: "Contract & Quote Vault",
        tagline: "Encrypted offline contract register, OCR clause extraction, and PQ-signed hashes.",
        default_palette: PP::SwissFinance,
        default_font_pair: FP::EditorialSerif,
        default_density: LD::Cozy,
        default_radius: CR::Sharp,
        layout_template: LT::MasterDetailSplit,
        collection: "contracts",
        hero_metric_label: "Executed Contracts",
        hero_metric_key: "contracts_signed",
        hero_metric_unit: "docs",
        secondary_metric_label: "Total Contract Value",
        secondary_goal: 150_000.0,
        primary_visual: PV::ProgressBar,
        primary_visual_title: "Signature Closure Rate",
        x_field: "month",
        y_field: "value",
        quick_add_title: "Archive Contract Quote",
        input_label: "Counterparty & Title",
        input_field: "title",
        numeric_label: "Value (USD)",
        numeric_field: "value",
        submit_label: "Seal Contract",
        filter_options: ["Draft", "Pending", "Signed"],
        main_list_kind: ML::Table,
        main_list_title: "Encrypted Agreement Register",
        table_cols: [("title", "Agreement"), ("value", "USD"), ("done", "Signed")],
        cta_label: "Scan Contract Page",
        voice_phrase: "archive signed contract",
        device_capabilities: &[DF::AppleVisionOcr, DF::MlKitBarcodeOcr, DF::SecureEnclavePq, DF::StrongBoxKeystore, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },

    // ------------------------------------------------------------------------
    // F3: finance_ledger_pq (10)
    // ------------------------------------------------------------------------
    ArchetypeSeed {
        id: "copilot_net_worth_ledger",
        family: AF::FinanceLedgerPq,
        store_inspiration: "Copilot Money",
        default_title: "Net Worth Ledger",
        tagline: "Sovereign balance sheet aggregating assets, liabilities, and cashflow strictly offline.",
        default_palette: PP::MidnightEmerald,
        default_font_pair: FP::SwissFinance,
        default_density: LD::Cozy,
        default_radius: CR::Soft,
        layout_template: LT::DashboardGrid,
        collection: "net_worth_entries",
        hero_metric_label: "Net Worth",
        hero_metric_key: "net_worth_usd",
        hero_metric_unit: "USD",
        secondary_metric_label: "Savings Goal",
        secondary_goal: 100_000.0,
        primary_visual: PV::LineChart,
        primary_visual_title: "Net Worth Trajectory",
        x_field: "month",
        y_field: "amount",
        quick_add_title: "Record Balance Update",
        input_label: "Account Name",
        input_field: "title",
        numeric_label: "Balance (USD)",
        numeric_field: "amount",
        submit_label: "Update Ledger",
        filter_options: ["Cash", "Invest", "Debt"],
        main_list_kind: ML::Table,
        main_list_title: "Account Balances",
        table_cols: [("title", "Account"), ("amount", "Balance"), ("done", "Reconciled")],
        cta_label: "Export Ledger CSV",
        voice_phrase: "update net worth balance",
        device_capabilities: &[DF::SecureEnclavePq, DF::StrongBoxKeystore, DF::WebGpuStudioGrid, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "ynab_zero_based_budget",
        family: AF::FinanceLedgerPq,
        store_inspiration: "YNAB Zero-Based Budget",
        default_title: "Zero-Based Envelope Budget",
        tagline: "Give every dollar a local envelope job with instant overspend alerts and 0 B egress.",
        default_palette: PP::SwissFinance,
        default_font_pair: FP::SwissFinance,
        default_density: LD::Cozy,
        default_radius: CR::Soft,
        layout_template: LT::DashboardGrid,
        collection: "budget_envelopes",
        hero_metric_label: "Ready to Assign",
        hero_metric_key: "budget_remaining",
        hero_metric_unit: "USD",
        secondary_metric_label: "Monthly Budget Cap",
        secondary_goal: 4_500.0,
        primary_visual: PV::BarChart,
        primary_visual_title: "Spend by Envelope",
        x_field: "envelope",
        y_field: "amount",
        quick_add_title: "Log Envelope Expense",
        input_label: "Payee & Envelope",
        input_field: "title",
        numeric_label: "Amount (USD)",
        numeric_field: "amount",
        submit_label: "Assign Spend",
        filter_options: ["Fixed", "Flex", "Savings"],
        main_list_kind: ML::Table,
        main_list_title: "Envelope Allocations",
        table_cols: [("title", "Envelope"), ("amount", "Spent"), ("done", "Funded")],
        cta_label: "Reconcile Envelopes",
        voice_phrase: "log envelope expense",
        device_capabilities: &[DF::OfflineSttVoice, DF::MaterialYouDynamicColor, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Flat,
    },
    ArchetypeSeed {
        id: "splitwise_group_bills",
        family: AF::FinanceLedgerPq,
        store_inspiration: "Splitwise Shared Bills",
        default_title: "Group Bill Splitter",
        tagline: "Offline trip and household expense splits with simplified settlement ledger.",
        default_palette: PP::TactilePlay,
        default_font_pair: FP::SoftRounded,
        default_density: LD::Cozy,
        default_radius: CR::PillSoft,
        layout_template: LT::TrackerLog,
        collection: "shared_bills",
        hero_metric_label: "Group Total",
        hero_metric_key: "group_total_usd",
        hero_metric_unit: "USD",
        secondary_metric_label: "Settlement Progress",
        secondary_goal: 100.0,
        primary_visual: PV::BarChart,
        primary_visual_title: "Balances by Member",
        x_field: "member",
        y_field: "amount",
        quick_add_title: "Add Shared Expense",
        input_label: "Bill & Payer",
        input_field: "title",
        numeric_label: "Amount (USD)",
        numeric_field: "amount",
        submit_label: "Split Bill",
        filter_options: ["Unsettled", "Owed", "Settled"],
        main_list_kind: ML::Table,
        main_list_title: "Shared Expense Feed",
        table_cols: [("title", "Expense"), ("amount", "Amount"), ("done", "Settled")],
        cta_label: "Settle Balances",
        voice_phrase: "split group dinner bill",
        device_capabilities: &[DF::AppleVisionOcr, DF::MlKitBarcodeOcr, DF::OfflineSttVoice, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Flat,
    },
    ArchetypeSeed {
        id: "travelspend_multi_fx_budget",
        family: AF::FinanceLedgerPq,
        store_inspiration: "TravelSpend Multi-FX",
        default_title: "Multi-FX Trip Budget",
        tagline: "Offline multi-currency trip spending tracker with pinned local FX conversion rates.",
        default_palette: PP::SolarAmber,
        default_font_pair: FP::SwissFinance,
        default_density: LD::Cozy,
        default_radius: CR::Soft,
        layout_template: LT::TrackerLog,
        collection: "fx_expenses",
        hero_metric_label: "Trip Spend (Home FX)",
        hero_metric_key: "trip_spend_home",
        hero_metric_unit: "USD",
        secondary_metric_label: "Trip Budget Cap",
        secondary_goal: 2_500.0,
        primary_visual: PV::BarChart,
        primary_visual_title: "Daily Spend in Home FX",
        x_field: "day",
        y_field: "amount",
        quick_add_title: "Log Foreign Expense",
        input_label: "Merchant & Currency",
        input_field: "title",
        numeric_label: "Converted Amount",
        numeric_field: "amount",
        submit_label: "Add Spend",
        filter_options: ["Food", "Stay", "Transit"],
        main_list_kind: ML::Table,
        main_list_title: "Multi-FX Expense Log",
        table_cols: [("title", "Merchant"), ("amount", "Home FX"), ("done", "Cleared")],
        cta_label: "Export Trip CSV",
        voice_phrase: "log travel expense",
        device_capabilities: &[DF::AppleVisionOcr, DF::MlKitBarcodeOcr, DF::OfflineSttVoice, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Volatile,
    },
    ArchetypeSeed {
        id: "receipt_ocr_expense_vault",
        family: AF::FinanceLedgerPq,
        store_inspiration: "Expensify / Apple Vision OCR",
        default_title: "Receipt OCR Vault",
        tagline: "Strictly on-device receipt scanning, tax-deductible categorization, and encrypted CSV export.",
        default_palette: PP::WarmPaper,
        default_font_pair: FP::SwissFinance,
        default_density: LD::Cozy,
        default_radius: CR::Soft,
        layout_template: LT::TrackerLog,
        collection: "ocr_receipts",
        hero_metric_label: "Tax-Ready Total",
        hero_metric_key: "receipt_total_usd",
        hero_metric_unit: "USD",
        secondary_metric_label: "Monthly Expense Cap",
        secondary_goal: 3_000.0,
        primary_visual: PV::BarChart,
        primary_visual_title: "Receipts by Category",
        x_field: "category",
        y_field: "amount",
        quick_add_title: "Capture Receipt Entry",
        input_label: "Vendor & Tax Tag",
        input_field: "title",
        numeric_label: "Total (USD)",
        numeric_field: "amount",
        submit_label: "Vault Receipt",
        filter_options: ["All", "Deductible", "Reimburse"],
        main_list_kind: ML::Table,
        main_list_title: "Encrypted Receipt Ledger",
        table_cols: [("title", "Vendor"), ("amount", "Total"), ("done", "Verified")],
        cta_label: "Scan Receipt OCR",
        voice_phrase: "scan receipt into vault",
        device_capabilities: &[DF::AppleVisionOcr, DF::MlKitBarcodeOcr, DF::SecureEnclavePq, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Flat,
    },
    ArchetypeSeed {
        id: "subscription_renewal_radar",
        family: AF::FinanceLedgerPq,
        store_inspiration: "Bobby / Rocket Money",
        default_title: "Subscription Renewal Radar",
        tagline: "Local recurring charge calendar catching silent renewals before billing day.",
        default_palette: PP::BrutalistInk,
        default_font_pair: FP::SwissFinance,
        default_density: LD::Compact,
        default_radius: CR::Soft,
        layout_template: LT::TrackerLog,
        collection: "subscriptions",
        hero_metric_label: "Monthly Burn",
        hero_metric_key: "monthly_subs_usd",
        hero_metric_unit: "USD",
        secondary_metric_label: "Target Ceiling",
        secondary_goal: 200.0,
        primary_visual: PV::BarChart,
        primary_visual_title: "Recurring Cost Breakdown",
        x_field: "service",
        y_field: "amount",
        quick_add_title: "Track Subscription",
        input_label: "Service & Renewal Day",
        input_field: "title",
        numeric_label: "Monthly Cost (USD)",
        numeric_field: "amount",
        submit_label: "Track Plan",
        filter_options: ["Active", "Trial", "Cancel"],
        main_list_kind: ML::Checklist,
        main_list_title: "Renewal Review Checklist",
        table_cols: [("title", "Service"), ("amount", "USD/mo"), ("done", "Keep")],
        cta_label: "Audit Renewals",
        voice_phrase: "add recurring subscription",
        device_capabilities: &[DF::CoreHaptics, DF::OfflineSttVoice, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Drawdown,
    },
    ArchetypeSeed {
        id: "freelance_invoice_timelog",
        family: AF::FinanceLedgerPq,
        store_inspiration: "Harvest / Toggl Track",
        default_title: "Freelance Invoice & Timelog",
        tagline: "Billable stopwatch sessions, hourly rate math, and offline client invoice CSV generation.",
        default_palette: PP::MidnightEmerald,
        default_font_pair: FP::SwissFinance,
        default_density: LD::Cozy,
        default_radius: CR::Soft,
        layout_template: LT::DashboardGrid,
        collection: "billable_hours",
        hero_metric_label: "Unbilled Revenue",
        hero_metric_key: "billable_usd",
        hero_metric_unit: "USD",
        secondary_metric_label: "Weekly Hours Target",
        secondary_goal: 32.0,
        primary_visual: PV::Timer,
        primary_visual_title: "Live Billable Stopwatch",
        x_field: "day",
        y_field: "hours",
        quick_add_title: "Log Billable Block",
        input_label: "Client & Deliverable",
        input_field: "title",
        numeric_label: "Billable (USD)",
        numeric_field: "amount",
        submit_label: "Log Time",
        filter_options: ["Unbilled", "Invoiced", "Paid"],
        main_list_kind: ML::Table,
        main_list_title: "Client Timesheet",
        table_cols: [("title", "Client"), ("amount", "USD"), ("done", "Paid")],
        cta_label: "Export Invoice CSV",
        voice_phrase: "log freelance billable hours",
        device_capabilities: &[DF::LiveActivityDynamicIsland, DF::OfflineSttVoice, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "tradingview_watchlist_portfolio",
        family: AF::FinanceLedgerPq,
        store_inspiration: "TradingView Watchlist",
        default_title: "Portfolio Watchlist Studio",
        tagline: "Private offline ticker positions, cost-basis lots, and thesis notes with zero broker tracking.",
        default_palette: PP::OledFocus,
        default_font_pair: FP::TerminalMono,
        default_density: LD::Compact,
        default_radius: CR::Sharp,
        layout_template: LT::DashboardGrid,
        collection: "portfolio_lots",
        hero_metric_label: "Portfolio Value",
        hero_metric_key: "portfolio_usd",
        hero_metric_unit: "USD",
        secondary_metric_label: "Target Allocation",
        secondary_goal: 100.0,
        primary_visual: PV::LineChart,
        primary_visual_title: "Equity Curve History",
        x_field: "day",
        y_field: "value",
        quick_add_title: "Log Position Lot",
        input_label: "Ticker & Thesis",
        input_field: "title",
        numeric_label: "Lot Value (USD)",
        numeric_field: "value",
        submit_label: "Record Lot",
        filter_options: ["Core", "Watch", "Hedge"],
        main_list_kind: ML::Table,
        main_list_title: "Holdings & Watchlist",
        table_cols: [("title", "Ticker"), ("value", "USD"), ("done", "Active")],
        cta_label: "Export Tax Lots CSV",
        voice_phrase: "update portfolio watchlist lot",
        device_capabilities: &[DF::WebGpuStudioGrid, DF::FoldableDualPane, DF::SecureEnclavePq, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Volatile,
    },
    ArchetypeSeed {
        id: "debt_snowball_payoff",
        family: AF::FinanceLedgerPq,
        store_inspiration: "Undebt.it / Debt Payoff Planner",
        default_title: "Debt Snowball Payoff",
        tagline: "Snowball & avalanche payoff milestones tracking every principal dollar eliminated.",
        default_palette: PP::CalmTimeline,
        default_font_pair: FP::SwissFinance,
        default_density: LD::Cozy,
        default_radius: CR::Soft,
        layout_template: LT::TrackerLog,
        collection: "debt_payments",
        hero_metric_label: "Principal Paid",
        hero_metric_key: "principal_paid_usd",
        hero_metric_unit: "USD",
        secondary_metric_label: "Payoff Goal",
        secondary_goal: 15_000.0,
        primary_visual: PV::ProgressBar,
        primary_visual_title: "Debt-Free Milestone Meter",
        x_field: "month",
        y_field: "amount",
        quick_add_title: "Log Extra Payment",
        input_label: "Lender / Balance",
        input_field: "title",
        numeric_label: "Payment (USD)",
        numeric_field: "amount",
        submit_label: "Apply Payment",
        filter_options: ["Snowball", "Avalanche", "Cleared"],
        main_list_kind: ML::Table,
        main_list_title: "Payoff Schedule",
        table_cols: [("title", "Account"), ("amount", "Paid"), ("done", "Zeroed")],
        cta_label: "Log Snowball Payment",
        voice_phrase: "log extra debt payment",
        device_capabilities: &[DF::CoreHaptics, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "pq_sovereign_recovery_wallet",
        family: AF::FinanceLedgerPq,
        store_inspiration: "Selfware FIPS 203/204 Vault",
        default_title: "PQ Sovereign Recovery Wallet",
        tagline: "Air-gapped ML-KEM-768 & ML-DSA-65 recovery share ledger with hardware attestation.",
        default_palette: PP::HighLegibility,
        default_font_pair: FP::TerminalMono,
        default_density: LD::RelaxedA11y,
        default_radius: CR::Sharp,
        layout_template: LT::HardwareConsole,
        collection: "pq_shards",
        hero_metric_label: "Verified Shares",
        hero_metric_key: "shards_verified",
        hero_metric_unit: "shares",
        secondary_metric_label: "Quorum Threshold",
        secondary_goal: 3.0,
        primary_visual: PV::ProgressBar,
        primary_visual_title: "Shamir M-of-N Quorum Integrity",
        x_field: "check",
        y_field: "verified",
        quick_add_title: "Register Custodian Check",
        input_label: "Share Custodian Alias",
        input_field: "title",
        numeric_label: "Share Index (1-7)",
        numeric_field: "share_idx",
        submit_label: "Record Audit",
        filter_options: ["Quorum", "HSM", "Audit"],
        main_list_kind: ML::Checklist,
        main_list_title: "Post-Quantum Ceremony Checklist",
        table_cols: [("title", "Custodian"), ("share_idx", "Idx"), ("done", "Verified")],
        cta_label: "Verify Quorum Status",
        voice_phrase: "check post quantum wallet quorum",
        device_capabilities: &[DF::SecureEnclavePq, DF::StrongBoxKeystore, DF::NfcNdefTrigger, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Flat,
    },

    // ------------------------------------------------------------------------
    // F4: health_fitness_bio (10)
    // ------------------------------------------------------------------------
    ArchetypeSeed {
        id: "bevel_recovery_readiness",
        family: AF::HealthFitnessBio,
        store_inspiration: "Bevel (Watch 2026)",
        default_title: "Recovery & Readiness",
        tagline: "Private HRV, resting HR, and strain readiness gauge staying 100% on-device.",
        default_palette: PP::MidnightEmerald,
        default_font_pair: FP::StudioGrotesk,
        default_density: LD::Cozy,
        default_radius: CR::PillSoft,
        layout_template: LT::DashboardGrid,
        collection: "recovery_logs",
        hero_metric_label: "Readiness Score",
        hero_metric_key: "readiness_score",
        hero_metric_unit: "%",
        secondary_metric_label: "Sleep Bank Target",
        secondary_goal: 100.0,
        primary_visual: PV::LineChart,
        primary_visual_title: "7-Day HRV & Recovery Curve",
        x_field: "day",
        y_field: "score",
        quick_add_title: "Log Morning Check-In",
        input_label: "Sleep & Body Note",
        input_field: "title",
        numeric_label: "Readiness (0-100)",
        numeric_field: "score",
        submit_label: "Save Readiness",
        filter_options: ["Recovery", "Strain", "Sleep"],
        main_list_kind: ML::Table,
        main_list_title: "Biometric Readiness Log",
        table_cols: [("title", "Check-In"), ("score", "Score"), ("done", "Optimal")],
        cta_label: "Sync BLE Sensor",
        voice_phrase: "log morning recovery score",
        device_capabilities: &[DF::HealthConnectBleGatt, DF::LiveActivityDynamicIsland, DF::CoreHaptics, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "strava_run_pace_log",
        family: AF::HealthFitnessBio,
        store_inspiration: "Strava Run Log",
        default_title: "Run & Pace Training Log",
        tagline: "Private mileage progression, split pace tracking, and shoe rotation counter.",
        default_palette: PP::SolarAmber,
        default_font_pair: FP::StudioGrotesk,
        default_density: LD::Cozy,
        default_radius: CR::Soft,
        layout_template: LT::TrackerLog,
        collection: "run_sessions",
        hero_metric_label: "Weekly Distance",
        hero_metric_key: "weekly_km",
        hero_metric_unit: "km",
        secondary_metric_label: "Weekly Mileage Goal",
        secondary_goal: 40.0,
        primary_visual: PV::BarChart,
        primary_visual_title: "Daily Run Volume (km)",
        x_field: "day",
        y_field: "km",
        quick_add_title: "Log Run Workout",
        input_label: "Route & Effort",
        input_field: "title",
        numeric_label: "Distance (km)",
        numeric_field: "km",
        submit_label: "Log Run",
        filter_options: ["Easy", "Tempo", "Long"],
        main_list_kind: ML::Table,
        main_list_title: "Recent Run Splits",
        table_cols: [("title", "Route"), ("km", "km"), ("done", "PR")],
        cta_label: "Start Run Timer",
        voice_phrase: "log morning run distance",
        device_capabilities: &[DF::LiveActivityDynamicIsland, DF::HealthConnectBleGatt, DF::CoreMotionBarometer, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "hevy_gym_sets_reps",
        family: AF::HealthFitnessBio,
        store_inspiration: "Hevy Strength Log",
        default_title: "Gym Sets & Reps Log",
        tagline: "Zero-clutter progressive overload tracker with rest timer and volume curves.",
        default_palette: PP::OledFocus,
        default_font_pair: FP::CompactPro,
        default_density: LD::Compact,
        default_radius: CR::Soft,
        layout_template: LT::TrackerLog,
        collection: "lift_sets",
        hero_metric_label: "Session Volume",
        hero_metric_key: "volume_kg",
        hero_metric_unit: "kg",
        secondary_metric_label: "Target Sets",
        secondary_goal: 18.0,
        primary_visual: PV::Timer,
        primary_visual_title: "Inter-Set Rest Countdown",
        x_field: "session",
        y_field: "volume",
        quick_add_title: "Log Working Set",
        input_label: "Exercise Name",
        input_field: "title",
        numeric_label: "Load (kg)",
        numeric_field: "weight_kg",
        submit_label: "Add Set",
        filter_options: ["Push", "Pull", "Legs"],
        main_list_kind: ML::Table,
        main_list_title: "Workout Set Sheet",
        table_cols: [("title", "Lift"), ("weight_kg", "kg"), ("done", "Hit")],
        cta_label: "Start Rest Timer",
        voice_phrase: "log bench press set",
        device_capabilities: &[DF::LiveActivityDynamicIsland, DF::CoreHaptics, DF::HealthConnectBleGatt, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "cronometer_macro_micro_log",
        family: AF::HealthFitnessBio,
        store_inspiration: "Cronometer Nutrition",
        default_title: "Macro & Micronutrient Log",
        tagline: "Precision protein, fiber, and micronutrient tracking with offline barcode capture.",
        default_palette: PP::MidnightEmerald,
        default_font_pair: FP::SwissFinance,
        default_density: LD::Compact,
        default_radius: CR::Soft,
        layout_template: LT::DashboardGrid,
        collection: "meal_logs",
        hero_metric_label: "Protein Today",
        hero_metric_key: "protein_g",
        hero_metric_unit: "g",
        secondary_metric_label: "Daily Protein Target",
        secondary_goal: 140.0,
        primary_visual: PV::ProgressBar,
        primary_visual_title: "Daily Macro Completion",
        x_field: "meal",
        y_field: "protein_g",
        quick_add_title: "Log Meal Entry",
        input_label: "Food Item",
        input_field: "title",
        numeric_label: "Protein (g)",
        numeric_field: "protein_g",
        submit_label: "Add Food",
        filter_options: ["Meals", "Macros", "Micros"],
        main_list_kind: ML::Table,
        main_list_title: "Daily Food Diary",
        table_cols: [("title", "Food"), ("protein_g", "Prot g"), ("done", "Logged")],
        cta_label: "Scan Barcode",
        voice_phrase: "log meal protein macros",
        device_capabilities: &[DF::MlKitBarcodeOcr, DF::AppleVisionOcr, DF::OfflineSttVoice, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "yuka_barcode_ingredient_scan",
        family: AF::HealthFitnessBio,
        store_inspiration: "Yuka Ingredient Scanner",
        default_title: "Barcode & Ingredient Scan",
        tagline: "Offline product barcode & ingredient label scanner flagging personal allergens privately.",
        default_palette: PP::WarmPaper,
        default_font_pair: FP::SoftRounded,
        default_density: LD::Cozy,
        default_radius: CR::PillSoft,
        layout_template: LT::TrackerLog,
        collection: "scanned_products",
        hero_metric_label: "Clean Score Avg",
        hero_metric_key: "avg_score",
        hero_metric_unit: "/100",
        secondary_metric_label: "Clean Pantry Goal",
        secondary_goal: 90.0,
        primary_visual: PV::ProgressBar,
        primary_visual_title: "Ingredient Cleanliness Index",
        x_field: "product",
        y_field: "score",
        quick_add_title: "Record Scanned Label",
        input_label: "Product & Allergen Note",
        input_field: "title",
        numeric_label: "Score (0-100)",
        numeric_field: "score",
        submit_label: "Save Scan",
        filter_options: ["Safe", "Watch", "Avoid"],
        main_list_kind: ML::Table,
        main_list_title: "Scanned Product History",
        table_cols: [("title", "Product"), ("score", "Score"), ("done", "Safe")],
        cta_label: "Scan Barcode Label",
        voice_phrase: "scan food ingredient barcode",
        device_capabilities: &[DF::MlKitBarcodeOcr, DF::AppleVisionOcr, DF::CoreHaptics, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Flat,
    },
    ArchetypeSeed {
        id: "waterllama_hydration_dial",
        family: AF::HealthFitnessBio,
        store_inspiration: "Waterllama (Apple Design Award)",
        default_title: "Hydration Dial Tracker",
        tagline: "Playful tactile beverage hydration gauge with electrolyte awareness and haptic feedback.",
        default_palette: PP::TactilePlay,
        default_font_pair: FP::SoftRounded,
        default_density: LD::RelaxedA11y,
        default_radius: CR::PillSoft,
        layout_template: LT::FocusStage,
        collection: "hydration_logs",
        hero_metric_label: "Hydration Today",
        hero_metric_key: "total_ml",
        hero_metric_unit: "ml",
        secondary_metric_label: "Daily Hydration Goal",
        secondary_goal: 2_500.0,
        primary_visual: PV::ProgressBar,
        primary_visual_title: "Daily Hydration Dial",
        x_field: "hour",
        y_field: "ml",
        quick_add_title: "Pour Beverage",
        input_label: "Drink Type",
        input_field: "title",
        numeric_label: "Volume (ml)",
        numeric_field: "ml",
        submit_label: "Log Drink",
        filter_options: ["Water", "Tea", "Electrolyte"],
        main_list_kind: ML::List,
        main_list_title: "Today's Beverage Log",
        table_cols: [("title", "Drink"), ("ml", "ml"), ("done", "Counted")],
        cta_label: "+250ml Water",
        voice_phrase: "log 250 ml water",
        device_capabilities: &[DF::LiveActivityDynamicIsland, DF::CoreHaptics, DF::OfflineSttVoice, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "zero_fasting_window_timer",
        family: AF::HealthFitnessBio,
        store_inspiration: "Zero Fasting Timer",
        default_title: "Fasting Window Timer",
        tagline: "Calm 16:8 and custom fasting countdowns with mood logs and zero account signup.",
        default_palette: PP::OledFocus,
        default_font_pair: FP::StudioGrotesk,
        default_density: LD::RelaxedA11y,
        default_radius: CR::PillSoft,
        layout_template: LT::FocusStage,
        collection: "fasting_windows",
        hero_metric_label: "Fasting Streak",
        hero_metric_key: "fast_streak",
        hero_metric_unit: "days",
        secondary_metric_label: "Target Window (hrs)",
        secondary_goal: 16.0,
        primary_visual: PV::Timer,
        primary_visual_title: "Active Fasting Window",
        x_field: "day",
        y_field: "hours",
        quick_add_title: "Log Completed Fast",
        input_label: "Protocol & Energy Note",
        input_field: "title",
        numeric_label: "Fasted Hours",
        numeric_field: "hours",
        submit_label: "Log Fast",
        filter_options: ["16:8", "18:6", "Custom"],
        main_list_kind: ML::Table,
        main_list_title: "Fasting History",
        table_cols: [("title", "Protocol"), ("hours", "Hrs"), ("done", "Goal Hit")],
        cta_label: "Start Fast Timer",
        voice_phrase: "start 16 hour fast",
        device_capabilities: &[DF::LiveActivityDynamicIsland, DF::CoreHaptics, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "headspace_calm_breathwork",
        family: AF::HealthFitnessBio,
        store_inspiration: "Headspace Breathwork",
        default_title: "Calm Breathwork Studio",
        tagline: "Box breathing, 4-7-8 downshift pacer, and tactile haptic cadence offline.",
        default_palette: PP::CalmTimeline,
        default_font_pair: FP::SoftRounded,
        default_density: LD::RelaxedA11y,
        default_radius: CR::PillSoft,
        layout_template: LT::FocusStage,
        collection: "breath_sessions",
        hero_metric_label: "Mindful Minutes",
        hero_metric_key: "mindful_mins",
        hero_metric_unit: "min",
        secondary_metric_label: "Daily Calm Goal",
        secondary_goal: 15.0,
        primary_visual: PV::Timer,
        primary_visual_title: "Guided Breath Pacer",
        x_field: "day",
        y_field: "minutes",
        quick_add_title: "Log Breathwork Session",
        input_label: "Technique & Shift",
        input_field: "title",
        numeric_label: "Minutes",
        numeric_field: "minutes",
        submit_label: "Save Session",
        filter_options: ["Box 4-4", "4-7-8", "Sleep"],
        main_list_kind: ML::Checklist,
        main_list_title: "Wind-Down Ritual",
        table_cols: [("title", "Practice"), ("minutes", "Min"), ("done", "Done")],
        cta_label: "Begin 5m Breath",
        voice_phrase: "start calm breathwork session",
        device_capabilities: &[DF::CoreHaptics, DF::LiveActivityDynamicIsland, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Flat,
    },
    ArchetypeSeed {
        id: "migraine_baro_symptom_log",
        family: AF::HealthFitnessBio,
        store_inspiration: "Migraine Buddy (Barometric)",
        default_title: "Migraine & Barometer Log",
        tagline: "Zero-glare migraine diary correlating local CoreMotion pressure drops with triggers.",
        default_palette: PP::HighLegibility,
        default_font_pair: FP::HighLegibility,
        default_density: LD::RelaxedA11y,
        default_radius: CR::Soft,
        layout_template: LT::TrackerLog,
        collection: "migraine_episodes",
        hero_metric_label: "Migraine-Free Days",
        hero_metric_key: "clear_days",
        hero_metric_unit: "days",
        secondary_metric_label: "Monthly Clear Goal",
        secondary_goal: 26.0,
        primary_visual: PV::LineChart,
        primary_visual_title: "Pain vs Barometric Pressure",
        x_field: "day",
        y_field: "pain",
        quick_add_title: "Log Symptom Episode",
        input_label: "Trigger & Aura Note",
        input_field: "title",
        numeric_label: "Pain Scale (1-10)",
        numeric_field: "pain",
        submit_label: "Save Episode",
        filter_options: ["Active", "Triggers", "Relief"],
        main_list_kind: ML::Table,
        main_list_title: "Encrypted Episode Timeline",
        table_cols: [("title", "Episode"), ("pain", "Pain"), ("done", "Resolved")],
        cta_label: "Export Clinician CSV",
        voice_phrase: "log migraine episode and pressure",
        device_capabilities: &[DF::CoreMotionBarometer, DF::OfflineSttVoice, DF::SecureEnclavePq, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Drawdown,
    },
    ArchetypeSeed {
        id: "medication_pill_adherence",
        family: AF::HealthFitnessBio,
        store_inspiration: "Medisafe / Apple Medications",
        default_title: "Medication Adherence Log",
        tagline: "High-legibility local pill schedule with NFC bottle taps and clinician export.",
        default_palette: PP::HighLegibility,
        default_font_pair: FP::HighLegibility,
        default_density: LD::RelaxedA11y,
        default_radius: CR::Soft,
        layout_template: LT::TrackerLog,
        collection: "med_doses",
        hero_metric_label: "Adherence Rate",
        hero_metric_key: "adherence_pct",
        hero_metric_unit: "%",
        secondary_metric_label: "Daily Schedule Target",
        secondary_goal: 100.0,
        primary_visual: PV::ProgressBar,
        primary_visual_title: "Today's Doses Taken",
        x_field: "day",
        y_field: "taken_count",
        quick_add_title: "Log Medication Dose",
        input_label: "Medication & Timing",
        input_field: "title",
        numeric_label: "Dose (mg)",
        numeric_field: "dose_mg",
        submit_label: "Confirm Dose",
        filter_options: ["Morning", "Evening", "PRN"],
        main_list_kind: ML::Checklist,
        main_list_title: "Today's Medication Checklist",
        table_cols: [("title", "Medication"), ("dose_mg", "mg"), ("done", "Taken")],
        cta_label: "Confirm Next Dose",
        voice_phrase: "confirm evening medication dose",
        device_capabilities: &[DF::NfcNdefTrigger, DF::CoreHaptics, DF::SecureEnclavePq, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },

    // ------------------------------------------------------------------------
    // F5: journal_calm_comms (10)
    // ------------------------------------------------------------------------
    ArchetypeSeed {
        id: "stoic_mood_reflection_journal",
        family: AF::JournalCalmComms,
        store_inspiration: "Stoic Journal",
        default_title: "Mood & Reflection Journal",
        tagline: "Morning intention and evening gratitude prompts sealed inside your encrypted vault.",
        default_palette: PP::WarmPaper,
        default_font_pair: FP::EditorialSerif,
        default_density: LD::RelaxedA11y,
        default_radius: CR::Soft,
        layout_template: LT::FeedJournal,
        collection: "reflections",
        hero_metric_label: "Reflection Streak",
        hero_metric_key: "journal_streak",
        hero_metric_unit: "days",
        secondary_metric_label: "Monthly Entries",
        secondary_goal: 30.0,
        primary_visual: PV::LineChart,
        primary_visual_title: "Mood Valence Trend",
        x_field: "day",
        y_field: "mood",
        quick_add_title: "Write Reflection",
        input_label: "Reflection Entry",
        input_field: "title",
        numeric_label: "Mood (1-10)",
        numeric_field: "mood",
        submit_label: "Seal Entry",
        filter_options: ["Morning", "Evening", "Gratitude"],
        main_list_kind: ML::List,
        main_list_title: "Private Journal Stream",
        table_cols: [("title", "Reflection"), ("mood", "Mood"), ("done", "Pinned")],
        cta_label: "Voice Reflect",
        voice_phrase: "save evening reflection",
        device_capabilities: &[DF::OfflineSttVoice, DF::SecureEnclavePq, DF::StrongBoxKeystore, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "dayone_encrypted_photo_diary",
        family: AF::JournalCalmComms,
        store_inspiration: "Day One Encrypted Diary",
        default_title: "Encrypted Photo Diary",
        tagline: "Zero-cloud daily memories pairing EXIF-scrubbed photos with encrypted journal entries.",
        default_palette: PP::WarmPaper,
        default_font_pair: FP::EditorialSerif,
        default_density: LD::Cozy,
        default_radius: CR::Soft,
        layout_template: LT::FeedJournal,
        collection: "diary_memories",
        hero_metric_label: "Saved Memories",
        hero_metric_key: "memory_count",
        hero_metric_unit: "entries",
        secondary_metric_label: "Yearly Archive Goal",
        secondary_goal: 365.0,
        primary_visual: PV::BarChart,
        primary_visual_title: "Monthly Diary Cadence",
        x_field: "month",
        y_field: "entries",
        quick_add_title: "Capture Daily Memory",
        input_label: "Moment Caption",
        input_field: "title",
        numeric_label: "Rating (1-5)",
        numeric_field: "rating",
        submit_label: "Save Memory",
        filter_options: ["Timeline", "Places", "Favorites"],
        main_list_kind: ML::List,
        main_list_title: "Encrypted Diary Timeline",
        table_cols: [("title", "Memory"), ("rating", "Stars"), ("done", "Starred")],
        cta_label: "Export Diary Archive",
        voice_phrase: "save photo diary memory",
        device_capabilities: &[DF::SecureEnclavePq, DF::StrongBoxKeystore, DF::AppleVisionOcr, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "slack_calm_digest_inbox",
        family: AF::JournalCalmComms,
        store_inspiration: "Slack Calm Batch Digest",
        default_title: "Calm Comms Digest",
        tagline: "Batched 3-bullet calm summaries protecting deep focus from notification churn.",
        default_palette: PP::CalmTimeline,
        default_font_pair: FP::SystemClean,
        default_density: LD::Cozy,
        default_radius: CR::Soft,
        layout_template: LT::FeedJournal,
        collection: "calm_digests",
        hero_metric_label: "Threads Batched",
        hero_metric_key: "batched_threads",
        hero_metric_unit: "threads",
        secondary_metric_label: "Daily Focus Shield",
        secondary_goal: 100.0,
        primary_visual: PV::BarChart,
        primary_visual_title: "Interruptions Shielded",
        x_field: "window",
        y_field: "count",
        quick_add_title: "Capture Async Follow-Up",
        input_label: "Channel & Decision",
        input_field: "title",
        numeric_label: "Urgency (1-3)",
        numeric_field: "urgency",
        submit_label: "Batch Item",
        filter_options: ["Digest", "Action", "Muted"],
        main_list_kind: ML::Checklist,
        main_list_title: "Batched Reply Queue",
        table_cols: [("title", "Thread"), ("urgency", "Prio"), ("done", "Replied")],
        cta_label: "Mark Digest Clear",
        voice_phrase: "add calm digest follow up",
        device_capabilities: &[DF::OfflineSttVoice, DF::FoldableDualPane, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Flat,
    },
    ArchetypeSeed {
        id: "meeting_minutes_action_items",
        family: AF::JournalCalmComms,
        store_inspiration: "Granola / Offline Minutes",
        default_title: "Meeting Minutes & Actions",
        tagline: "Strictly on-device voice transcription notes distilled into owner action items.",
        default_palette: PP::SwissFinance,
        default_font_pair: FP::SystemClean,
        default_density: LD::Cozy,
        default_radius: CR::Soft,
        layout_template: LT::MasterDetailSplit,
        collection: "meeting_actions",
        hero_metric_label: "Open Action Items",
        hero_metric_key: "actions_open",
        hero_metric_unit: "items",
        secondary_metric_label: "Action Closure Rate",
        secondary_goal: 100.0,
        primary_visual: PV::ProgressBar,
        primary_visual_title: "Action Follow-Through",
        x_field: "meeting",
        y_field: "closed",
        quick_add_title: "Add Decision / Action",
        input_label: "Action & Owner",
        input_field: "title",
        numeric_label: "Due Days",
        numeric_field: "due_days",
        submit_label: "Record Action",
        filter_options: ["Decisions", "Mine", "Delegated"],
        main_list_kind: ML::Checklist,
        main_list_title: "Meeting Action Checklist",
        table_cols: [("title", "Action"), ("due_days", "Days"), ("done", "Done")],
        cta_label: "Export Minutes CSV",
        voice_phrase: "capture meeting action item",
        device_capabilities: &[DF::OfflineSttVoice, DF::FoldableDualPane, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "loom_async_voice_brief",
        family: AF::JournalCalmComms,
        store_inspiration: "Loom Async Voice Brief",
        default_title: "Async Voice Brief Studio",
        tagline: "Record concise 90-second local voice memos transcribed privately into shareable bullets.",
        default_palette: PP::TactilePlay,
        default_font_pair: FP::SoftRounded,
        default_density: LD::Cozy,
        default_radius: CR::PillSoft,
        layout_template: LT::FocusStage,
        collection: "voice_briefs",
        hero_metric_label: "Briefs Recorded",
        hero_metric_key: "briefs_count",
        hero_metric_unit: "briefs",
        secondary_metric_label: "Max Brief Length (s)",
        secondary_goal: 90.0,
        primary_visual: PV::Timer,
        primary_visual_title: "90-Second Brief Pacer",
        x_field: "day",
        y_field: "seconds",
        quick_add_title: "Save Voice Brief",
        input_label: "Topic & Key Point",
        input_field: "title",
        numeric_label: "Duration (sec)",
        numeric_field: "seconds",
        submit_label: "Save Brief",
        filter_options: ["Draft", "Ready", "Sent"],
        main_list_kind: ML::List,
        main_list_title: "Async Brief Library",
        table_cols: [("title", "Brief"), ("seconds", "Sec"), ("done", "Shared")],
        cta_label: "Record Local Brief",
        voice_phrase: "record async voice brief",
        device_capabilities: &[DF::OfflineSttVoice, DF::CoreHaptics, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Flat,
    },
    ArchetypeSeed {
        id: "family_chore_allowance_board",
        family: AF::JournalCalmComms,
        store_inspiration: "S'moresUp / Family Chore Board",
        default_title: "Family Chore & Allowance",
        tagline: "Household chore stars, weekly allowance totals, and playful shared checklists.",
        default_palette: PP::TactilePlay,
        default_font_pair: FP::SoftRounded,
        default_density: LD::RelaxedA11y,
        default_radius: CR::PillSoft,
        layout_template: LT::DashboardGrid,
        collection: "family_chores",
        hero_metric_label: "Earned Allowance",
        hero_metric_key: "allowance_usd",
        hero_metric_unit: "USD",
        secondary_metric_label: "Weekly Chore Stars",
        secondary_goal: 20.0,
        primary_visual: PV::BarChart,
        primary_visual_title: "Stars Earned This Week",
        x_field: "member",
        y_field: "stars",
        quick_add_title: "Add Household Chore",
        input_label: "Chore & Helper",
        input_field: "title",
        numeric_label: "Reward Stars",
        numeric_field: "stars",
        submit_label: "Add Chore",
        filter_options: ["Today", "Weekly", "Rewards"],
        main_list_kind: ML::Checklist,
        main_list_title: "Family Chore Board",
        table_cols: [("title", "Chore"), ("stars", "Stars"), ("done", "Done")],
        cta_label: "Award Stars",
        voice_phrase: "check off family chore",
        device_capabilities: &[DF::NfcNdefTrigger, DF::CoreHaptics, DF::FoldableDualPane, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "birthday_relationship_radar",
        family: AF::JournalCalmComms,
        store_inspiration: "Clay / Personal CRM",
        default_title: "Birthday & Keep-In-Touch",
        tagline: "Private relationship cadence tracker for birthdays, anniversaries, and thoughtful check-ins.",
        default_palette: PP::WarmPaper,
        default_font_pair: FP::EditorialSerif,
        default_density: LD::Cozy,
        default_radius: CR::PillSoft,
        layout_template: LT::TrackerLog,
        collection: "relationships",
        hero_metric_label: "Upcoming Dates",
        hero_metric_key: "upcoming_dates",
        hero_metric_unit: "dates",
        secondary_metric_label: "Monthly Check-Ins",
        secondary_goal: 12.0,
        primary_visual: PV::ProgressBar,
        primary_visual_title: "Monthly Keep-In-Touch Goal",
        x_field: "month",
        y_field: "checkins",
        quick_add_title: "Add Person & Date",
        input_label: "Name & Gift Idea",
        input_field: "title",
        numeric_label: "Days Until Date",
        numeric_field: "days_until",
        submit_label: "Save Contact",
        filter_options: ["Soon", "Family", "Friends"],
        main_list_kind: ML::Table,
        main_list_title: "Relationship Radar",
        table_cols: [("title", "Person"), ("days_until", "Days"), ("done", "Reached Out")],
        cta_label: "Log Check-In",
        voice_phrase: "add friend birthday reminder",
        device_capabilities: &[DF::OfflineSttVoice, DF::SecureEnclavePq, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "event_rsvp_potluck_planner",
        family: AF::JournalCalmComms,
        store_inspiration: "Partiful / Potluck Planner",
        default_title: "Event RSVP & Potluck",
        tagline: "Offline dinner party headcount, dietary tags, and dish assignment board.",
        default_palette: PP::SolarAmber,
        default_font_pair: FP::SoftRounded,
        default_density: LD::Cozy,
        default_radius: CR::PillSoft,
        layout_template: LT::TrackerLog,
        collection: "event_guests",
        hero_metric_label: "Confirmed Guests",
        hero_metric_key: "guests_confirmed",
        hero_metric_unit: "guests",
        secondary_metric_label: "Target Headcount",
        secondary_goal: 16.0,
        primary_visual: PV::ProgressBar,
        primary_visual_title: "RSVP & Dish Coverage",
        x_field: "course",
        y_field: "count",
        quick_add_title: "Add Guest & Dish",
        input_label: "Guest & Dish",
        input_field: "title",
        numeric_label: "Party Size",
        numeric_field: "party_size",
        submit_label: "Add RSVP",
        filter_options: ["Going", "Dishes", "Dietary"],
        main_list_kind: ML::Checklist,
        main_list_title: "Guest & Potluck List",
        table_cols: [("title", "Guest / Dish"), ("party_size", "Qty"), ("done", "Confirmed")],
        cta_label: "Export Guest Sheet",
        voice_phrase: "add potluck guest dish",
        device_capabilities: &[DF::OfflineSttVoice, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "vcard_qr_identity_card",
        family: AF::JournalCalmComms,
        store_inspiration: "Blinq / Offline vCard",
        default_title: "Offline vCard Identity",
        tagline: "Zero-tracker personal contact profiles (Work, Personal, Travel) ready for QR or NFC tap.",
        default_palette: PP::BrutalistInk,
        default_font_pair: FP::StudioGrotesk,
        default_density: LD::Cozy,
        default_radius: CR::Sharp,
        layout_template: LT::FocusStage,
        collection: "vcard_profiles",
        hero_metric_label: "Active Profiles",
        hero_metric_key: "profiles_count",
        hero_metric_unit: "cards",
        secondary_metric_label: "Fields Populated",
        secondary_goal: 6.0,
        primary_visual: PV::ProgressBar,
        primary_visual_title: "Card Completeness",
        x_field: "profile",
        y_field: "shares",
        quick_add_title: "Add Contact Profile",
        input_label: "Role & Handle",
        input_field: "title",
        numeric_label: "Profile Tier (1-3)",
        numeric_field: "tier",
        submit_label: "Save vCard",
        filter_options: ["Work", "Personal", "Minimal"],
        main_list_kind: ML::List,
        main_list_title: "Saved Contact Cards",
        table_cols: [("title", "Profile"), ("tier", "Tier"), ("done", "Active")],
        cta_label: "Share via NFC/QR",
        voice_phrase: "switch contact identity card",
        device_capabilities: &[DF::NfcNdefTrigger, DF::CoreHaptics, DF::SecureEnclavePq, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Flat,
    },
    ArchetypeSeed {
        id: "grug_daily_affirmation_minimal",
        family: AF::JournalCalmComms,
        store_inspiration: "Grug Minimal Daily",
        default_title: "Daily Minimal Anchor",
        tagline: "One calm sentence a day, zero noise, zero feed algorithms, pure focus.",
        default_palette: PP::OledFocus,
        default_font_pair: FP::EditorialSerif,
        default_density: LD::RelaxedA11y,
        default_radius: CR::Soft,
        layout_template: LT::FocusStage,
        collection: "daily_anchors",
        hero_metric_label: "Anchored Days",
        hero_metric_key: "anchor_streak",
        hero_metric_unit: "days",
        secondary_metric_label: "30-Day Calm Run",
        secondary_goal: 30.0,
        primary_visual: PV::ProgressBar,
        primary_visual_title: "30-Day Anchor Cadence",
        x_field: "day",
        y_field: "kept",
        quick_add_title: "Set Today's One Line",
        input_label: "Single Anchor Thought",
        input_field: "title",
        numeric_label: "Calm Score (1-5)",
        numeric_field: "calm",
        submit_label: "Keep Anchor",
        filter_options: ["Today", "Favorites", "Archive"],
        main_list_kind: ML::List,
        main_list_title: "Past Anchors",
        table_cols: [("title", "Anchor"), ("calm", "Calm"), ("done", "Kept")],
        cta_label: "Speak Affirmation",
        voice_phrase: "save today minimal anchor",
        device_capabilities: &[DF::CoreHaptics, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Flat,
    },

    // ------------------------------------------------------------------------
    // F6: media_audio_creative (10)
    // ------------------------------------------------------------------------
    ArchetypeSeed {
        id: "spotify_offline_audio_deck",
        family: AF::MediaAudioCreative,
        store_inspiration: "Spotify Offline Deck",
        default_title: "Offline Audio Deck",
        tagline: "Local FLAC/MP3 crate manager, listening queue, and tactile play timer with 0 B streaming.",
        default_palette: PP::MidnightEmerald,
        default_font_pair: FP::StudioGrotesk,
        default_density: LD::Cozy,
        default_radius: CR::PillSoft,
        layout_template: LT::FocusStage,
        collection: "audio_tracks",
        hero_metric_label: "Local Tracks",
        hero_metric_key: "tracks_count",
        hero_metric_unit: "tracks",
        secondary_metric_label: "Listening Goal (min)",
        secondary_goal: 60.0,
        primary_visual: PV::Timer,
        primary_visual_title: "Sleep & Mix Deck Timer",
        x_field: "day",
        y_field: "minutes",
        quick_add_title: "Queue Local Track",
        input_label: "Track & Artist",
        input_field: "title",
        numeric_label: "Duration (sec)",
        numeric_field: "seconds",
        submit_label: "Add to Crate",
        filter_options: ["Queue", "Crates", "Favorites"],
        main_list_kind: ML::List,
        main_list_title: "Offline Track Queue",
        table_cols: [("title", "Track"), ("seconds", "Sec"), ("done", "Queued")],
        cta_label: "Play Offline Crate",
        voice_phrase: "queue offline audio track",
        device_capabilities: &[DF::LiveActivityDynamicIsland, DF::CoreHaptics, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "pocket_casts_podcast_queue",
        family: AF::MediaAudioCreative,
        store_inspiration: "Pocket Casts Queue",
        default_title: "Podcast Queue & Notes",
        tagline: "Offline episode queue with timestamped takeaway clips and sleep timer.",
        default_palette: PP::BrutalistInk,
        default_font_pair: FP::SystemClean,
        default_density: LD::Cozy,
        default_radius: CR::Soft,
        layout_template: LT::TrackerLog,
        collection: "podcast_episodes",
        hero_metric_label: "Up Next Minutes",
        hero_metric_key: "queue_mins",
        hero_metric_unit: "min",
        secondary_metric_label: "Weekly Episodes",
        secondary_goal: 5.0,
        primary_visual: PV::Timer,
        primary_visual_title: "Episode Sleep Timer",
        x_field: "week",
        y_field: "minutes",
        quick_add_title: "Save Episode Clip",
        input_label: "Show & Timestamp Note",
        input_field: "title",
        numeric_label: "Length (min)",
        numeric_field: "minutes",
        submit_label: "Queue Episode",
        filter_options: ["Up Next", "Clips", "Archived"],
        main_list_kind: ML::Checklist,
        main_list_title: "Offline Podcast Queue",
        table_cols: [("title", "Episode"), ("minutes", "Min"), ("done", "Played")],
        cta_label: "Bookmark Clip",
        voice_phrase: "bookmark podcast episode note",
        device_capabilities: &[DF::LiveActivityDynamicIsland, DF::OfflineSttVoice, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Flat,
    },
    ArchetypeSeed {
        id: "not_boring_film_camera_hud",
        family: AF::MediaAudioCreative,
        store_inspiration: "(Not Boring) Camera HUD",
        default_title: "Tactile Film Camera HUD",
        tagline: "35mm roll counter, manual exposure recipe notebook, and haptic shutter feel.",
        default_palette: PP::SolarAmber,
        default_font_pair: FP::TerminalMono,
        default_density: LD::Compact,
        default_radius: CR::Sharp,
        layout_template: LT::HardwareConsole,
        collection: "film_rolls",
        hero_metric_label: "Frames Exposed",
        hero_metric_key: "frames_count",
        hero_metric_unit: "exp",
        secondary_metric_label: "36-Exposure Roll",
        secondary_goal: 36.0,
        primary_visual: PV::ProgressBar,
        primary_visual_title: "Current Film Roll Counter",
        x_field: "frame",
        y_field: "iso",
        quick_add_title: "Log Exposure Frame",
        input_label: "Film Stock & Scene",
        input_field: "title",
        numeric_label: "ISO Speed",
        numeric_field: "iso",
        submit_label: "Log Frame",
        filter_options: ["35mm", "Medium", "Recipes"],
        main_list_kind: ML::Table,
        main_list_title: "Exposure Sheet",
        table_cols: [("title", "Scene"), ("iso", "ISO"), ("done", "Developed")],
        cta_label: "Capture Frame Note",
        voice_phrase: "log film camera exposure",
        device_capabilities: &[DF::CoreHaptics, DF::AppleVisionOcr, DF::MlKitBarcodeOcr, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Flat,
    },
    ArchetypeSeed {
        id: "luminar_exif_photo_sorter",
        family: AF::MediaAudioCreative,
        store_inspiration: "Luminar Mobile EXIF",
        default_title: "EXIF Photo Culling Desk",
        tagline: "Offline culling picks, focal-length analytics, and EXIF privacy scrubber checklist.",
        default_palette: PP::OledFocus,
        default_font_pair: FP::CompactPro,
        default_density: LD::Compact,
        default_radius: CR::Sharp,
        layout_template: LT::MasterDetailSplit,
        collection: "photo_picks",
        hero_metric_label: "Keeper Picks",
        hero_metric_key: "picks_count",
        hero_metric_unit: "photos",
        secondary_metric_label: "Shoot Cull Progress",
        secondary_goal: 50.0,
        primary_visual: PV::BarChart,
        primary_visual_title: "Shots by Focal Length",
        x_field: "lens",
        y_field: "stars",
        quick_add_title: "Tag Photo Cull",
        input_label: "Roll & Lens Note",
        input_field: "title",
        numeric_label: "Star Rating (1-5)",
        numeric_field: "stars",
        submit_label: "Save Cull",
        filter_options: ["Picks", "Scrub EXIF", "Reject"],
        main_list_kind: ML::Table,
        main_list_title: "Photo Cull Sheet",
        table_cols: [("title", "Frame"), ("stars", "Stars"), ("done", "Scrubbed")],
        cta_label: "Export Clean Archive",
        voice_phrase: "rate photo pick five stars",
        device_capabilities: &[DF::AppleVisionOcr, DF::FoldableDualPane, DF::WebGpuStudioGrid, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "bandlab_beat_loop_pad",
        family: AF::MediaAudioCreative,
        store_inspiration: "BandLab Loop Studio",
        default_title: "Beat & Loop Sketch Pad",
        tagline: "BPM tempo tapper, chord progression vault, and 4-bar groove arrangement tracker.",
        default_palette: PP::TactilePlay,
        default_font_pair: FP::TerminalMono,
        default_density: LD::Compact,
        default_radius: CR::Soft,
        layout_template: LT::HardwareConsole,
        collection: "beat_loops",
        hero_metric_label: "Saved Grooves",
        hero_metric_key: "grooves_count",
        hero_metric_unit: "loops",
        secondary_metric_label: "Session Target BPM",
        secondary_goal: 120.0,
        primary_visual: PV::Timer,
        primary_visual_title: "Metronome & Bar Loop Timer",
        x_field: "bar",
        y_field: "bpm",
        quick_add_title: "Save Loop Idea",
        input_label: "Groove & Key",
        input_field: "title",
        numeric_label: "Tempo (BPM)",
        numeric_field: "bpm",
        submit_label: "Save Groove",
        filter_options: ["Drums", "Bass", "Synth"],
        main_list_kind: ML::Table,
        main_list_title: "Loop Idea Bank",
        table_cols: [("title", "Loop"), ("bpm", "BPM"), ("done", "Mixed")],
        cta_label: "Tap Groove BPM",
        voice_phrase: "save beat loop tempo",
        device_capabilities: &[DF::CoreHaptics, DF::LiveActivityDynamicIsland, DF::WebGpuStudioGrid, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Volatile,
    },
    ArchetypeSeed {
        id: "letterboxd_media_watchlist",
        family: AF::MediaAudioCreative,
        store_inspiration: "Letterboxd Watchlist",
        default_title: "Film & Media Watchlist",
        tagline: "Private film log, half-star ratings, and curated watchlists free from social noise.",
        default_palette: PP::MidnightEmerald,
        default_font_pair: FP::EditorialSerif,
        default_density: LD::Cozy,
        default_radius: CR::Soft,
        layout_template: LT::FeedJournal,
        collection: "media_watch",
        hero_metric_label: "Films Logged",
        hero_metric_key: "films_watched",
        hero_metric_unit: "films",
        secondary_metric_label: "Annual Watch Goal",
        secondary_goal: 52.0,
        primary_visual: PV::BarChart,
        primary_visual_title: "Rating Distribution",
        x_field: "rating",
        y_field: "count",
        quick_add_title: "Log Film or Series",
        input_label: "Title & Director",
        input_field: "title",
        numeric_label: "Rating (1-5)",
        numeric_field: "rating",
        submit_label: "Log Film",
        filter_options: ["Watchlist", "Diary", "Top 5"],
        main_list_kind: ML::Checklist,
        main_list_title: "Curated Watchlist",
        table_cols: [("title", "Film"), ("rating", "Stars"), ("done", "Watched")],
        cta_label: "Export Film Diary",
        voice_phrase: "add movie to watchlist",
        device_capabilities: &[DF::OfflineSttVoice, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "wiser_15min_audio_reader",
        family: AF::MediaAudioCreative,
        store_inspiration: "Wiser 15-Min Reader",
        default_title: "15-Min Audio Book Briefs",
        tagline: "Offline chapter takeaways, 15-minute reading sprints, and local TTS audio playback.",
        default_palette: PP::WarmPaper,
        default_font_pair: FP::EditorialSerif,
        default_density: LD::RelaxedA11y,
        default_radius: CR::Soft,
        layout_template: LT::FocusStage,
        collection: "book_briefs",
        hero_metric_label: "Briefs Finished",
        hero_metric_key: "briefs_done",
        hero_metric_unit: "books",
        secondary_metric_label: "Daily Read Sprint",
        secondary_goal: 15.0,
        primary_visual: PV::Timer,
        primary_visual_title: "15-Minute Reading Sprint",
        x_field: "day",
        y_field: "minutes",
        quick_add_title: "Save Key Takeaway",
        input_label: "Book & Core Idea",
        input_field: "title",
        numeric_label: "Read Mins",
        numeric_field: "minutes",
        submit_label: "Save Brief",
        filter_options: ["Queue", "Highlights", "Done"],
        main_list_kind: ML::List,
        main_list_title: "Book Summary Shelf",
        table_cols: [("title", "Book"), ("minutes", "Min"), ("done", "Finished")],
        cta_label: "Read Summary Aloud",
        voice_phrase: "save book takeaway brief",
        device_capabilities: &[DF::LiveActivityDynamicIsland, DF::OfflineSttVoice, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "paprika_handsfree_recipe_box",
        family: AF::MediaAudioCreative,
        store_inspiration: "Paprika Recipe Manager",
        default_title: "Hands-Free Recipe Box",
        tagline: "Ad-free offline recipes with voice-step advancement and multi-dish kitchen timers.",
        default_palette: PP::WarmPaper,
        default_font_pair: FP::EditorialSerif,
        default_density: LD::RelaxedA11y,
        default_radius: CR::Soft,
        layout_template: LT::TrackerLog,
        collection: "recipes",
        hero_metric_label: "Saved Recipes",
        hero_metric_key: "recipes_count",
        hero_metric_unit: "dishes",
        secondary_metric_label: "Weekly Home Meals",
        secondary_goal: 10.0,
        primary_visual: PV::Timer,
        primary_visual_title: "Kitchen Cook Timer",
        x_field: "dish",
        y_field: "minutes",
        quick_add_title: "Save Kitchen Recipe",
        input_label: "Dish & Key Steps",
        input_field: "title",
        numeric_label: "Cook Time (min)",
        numeric_field: "minutes",
        submit_label: "Save Recipe",
        filter_options: ["Quick", "Dinner", "Baking"],
        main_list_kind: ML::Checklist,
        main_list_title: "Active Recipe Steps",
        table_cols: [("title", "Dish"), ("minutes", "Min"), ("done", "Cooked")],
        cta_label: "Start Cook Timer",
        voice_phrase: "read next recipe step",
        device_capabilities: &[DF::OfflineSttVoice, DF::LiveActivityDynamicIsland, DF::AppleVisionOcr, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Flat,
    },
    ArchetypeSeed {
        id: "supercook_pantry_recipe_matcher",
        family: AF::MediaAudioCreative,
        store_inspiration: "SuperCook Pantry Matcher",
        default_title: "Pantry Recipe Matcher",
        tagline: "Zero-waste kitchen matcher pairing on-hand pantry staples into instant dinner ideas.",
        default_palette: PP::SolarAmber,
        default_font_pair: FP::SoftRounded,
        default_density: LD::Cozy,
        default_radius: CR::PillSoft,
        layout_template: LT::TrackerLog,
        collection: "pantry_matches",
        hero_metric_label: "Matched Meals",
        hero_metric_key: "matches_ready",
        hero_metric_unit: "meals",
        secondary_metric_label: "Pantry Utilization",
        secondary_goal: 100.0,
        primary_visual: PV::ProgressBar,
        primary_visual_title: "Zero-Waste Pantry Match",
        x_field: "recipe",
        y_field: "match_pct",
        quick_add_title: "Add On-Hand Ingredient",
        input_label: "Ingredient & Qty",
        input_field: "title",
        numeric_label: "Match %",
        numeric_field: "match_pct",
        submit_label: "Match Dishes",
        filter_options: ["100% Match", "1 Missing", "Quick"],
        main_list_kind: ML::Checklist,
        main_list_title: "Pantry Staple Checklist",
        table_cols: [("title", "Ingredient"), ("match_pct", "Match%"), ("done", "In Stock")],
        cta_label: "Scan Pantry Barcode",
        voice_phrase: "match recipes from pantry",
        device_capabilities: &[DF::MlKitBarcodeOcr, DF::AppleVisionOcr, DF::OfflineSttVoice, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "mockup_wireframe_play_canvas",
        family: AF::MediaAudioCreative,
        store_inspiration: "Play / Mockup Wireframe",
        default_title: "Wireframe Play Canvas",
        tagline: "Interactive layout spec board, Apple Pencil annotations, and component spacing checklist.",
        default_palette: PP::MidnightEmerald,
        default_font_pair: FP::StudioGrotesk,
        default_density: LD::Compact,
        default_radius: CR::Soft,
        layout_template: LT::DashboardGrid,
        collection: "wireframe_specs",
        hero_metric_label: "Frames Spec'd",
        hero_metric_key: "frames_total",
        hero_metric_unit: "screens",
        secondary_metric_label: "A11y Audit Score",
        secondary_goal: 100.0,
        primary_visual: PV::BarChart,
        primary_visual_title: "Components per Screen",
        x_field: "screen",
        y_field: "nodes",
        quick_add_title: "Add Screen Spec",
        input_label: "Screen & Interaction",
        input_field: "title",
        numeric_label: "Widget Count",
        numeric_field: "nodes",
        submit_label: "Save Frame",
        filter_options: ["Phone", "Tablet", "RTL"],
        main_list_kind: ML::Table,
        main_list_title: "Component Spec Matrix",
        table_cols: [("title", "Screen"), ("nodes", "Nodes"), ("done", "Verified")],
        cta_label: "Export Design Bundle",
        voice_phrase: "add wireframe screen spec",
        device_capabilities: &[DF::ApplePencilProMotion, DF::FoldableDualPane, DF::WebGpuStudioGrid, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },

    // ------------------------------------------------------------------------
    // F7: travel_maps_weather (10)
    // ------------------------------------------------------------------------
    ArchetypeSeed {
        id: "flighty_boarding_gate_tracker",
        family: AF::TravelMapsWeather,
        store_inspiration: "Flighty (Apple Design Award)",
        default_title: "Boarding & Gate Tracker",
        tagline: "Offline boarding pass vault, gate countdowns, and connection buffer monitor.",
        default_palette: PP::OledFocus,
        default_font_pair: FP::SwissFinance,
        default_density: LD::Compact,
        default_radius: CR::Soft,
        layout_template: LT::FocusStage,
        collection: "flight_legs",
        hero_metric_label: "Boarding Buffer",
        hero_metric_key: "boarding_mins",
        hero_metric_unit: "min",
        secondary_metric_label: "Flight Readiness",
        secondary_goal: 100.0,
        primary_visual: PV::Timer,
        primary_visual_title: "Boarding Gate Countdown",
        x_field: "leg",
        y_field: "minutes",
        quick_add_title: "Add Flight Leg",
        input_label: "Flight, Gate & Seat",
        input_field: "title",
        numeric_label: "Flight Mins",
        numeric_field: "minutes",
        submit_label: "Save Leg",
        filter_options: ["Upcoming", "Boarding", "Past"],
        main_list_kind: ML::Table,
        main_list_title: "Flight Legs & Gates",
        table_cols: [("title", "Flight"), ("minutes", "Min"), ("done", "Boarded")],
        cta_label: "Scan Boarding Pass",
        voice_phrase: "log boarding gate change",
        device_capabilities: &[DF::LiveActivityDynamicIsland, DF::AppleVisionOcr, DF::MlKitBarcodeOcr, DF::CoreHaptics, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Flat,
    },
    ArchetypeSeed {
        id: "polarsteps_trip_footprint_log",
        family: AF::TravelMapsWeather,
        store_inspiration: "Polarsteps Travel Log",
        default_title: "Trip Footprint Log",
        tagline: "Private offline city stops, distance journal, and travel photo milestones.",
        default_palette: PP::WarmPaper,
        default_font_pair: FP::EditorialSerif,
        default_density: LD::Cozy,
        default_radius: CR::PillSoft,
        layout_template: LT::FeedJournal,
        collection: "trip_stops",
        hero_metric_label: "Trip Distance",
        hero_metric_key: "trip_km",
        hero_metric_unit: "km",
        secondary_metric_label: "Planned Stops",
        secondary_goal: 12.0,
        primary_visual: PV::LineChart,
        primary_visual_title: "Cumulative Journey km",
        x_field: "day",
        y_field: "km",
        quick_add_title: "Log Journey Stop",
        input_label: "City & Highlight",
        input_field: "title",
        numeric_label: "Leg Distance (km)",
        numeric_field: "km",
        submit_label: "Pin Stop",
        filter_options: ["Route", "Highlights", "Journal"],
        main_list_kind: ML::List,
        main_list_title: "Trip Footprint Timeline",
        table_cols: [("title", "Stop"), ("km", "km"), ("done", "Visited")],
        cta_label: "Export Trip Journal",
        voice_phrase: "log travel stop footprint",
        device_capabilities: &[DF::OfflineSttVoice, DF::CoreMotionBarometer, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "tripit_itinerary_timeline",
        family: AF::TravelMapsWeather,
        store_inspiration: "TripIt Offline Itinerary",
        default_title: "Master Trip Itinerary",
        tagline: "Chronological offline confirmation codes for flights, hotels, trains, and bookings.",
        default_palette: PP::SwissFinance,
        default_font_pair: FP::SystemClean,
        default_density: LD::Cozy,
        default_radius: CR::Soft,
        layout_template: LT::TrackerLog,
        collection: "itinerary_items",
        hero_metric_label: "Booked Segments",
        hero_metric_key: "segments_total",
        hero_metric_unit: "stops",
        secondary_metric_label: "Confirmations Verified",
        secondary_goal: 100.0,
        primary_visual: PV::ProgressBar,
        primary_visual_title: "Itinerary Confirmation Progress",
        x_field: "day",
        y_field: "segments",
        quick_add_title: "Add Booking Segment",
        input_label: "Booking & Locator Code",
        input_field: "title",
        numeric_label: "Day Number",
        numeric_field: "trip_day",
        submit_label: "Add Segment",
        filter_options: ["Today", "All Days", "Lodging"],
        main_list_kind: ML::Table,
        main_list_title: "Chronological Itinerary",
        table_cols: [("title", "Segment"), ("trip_day", "Day"), ("done", "Confirmed")],
        cta_label: "Scan Confirmation",
        voice_phrase: "add hotel booking confirmation",
        device_capabilities: &[DF::AppleVisionOcr, DF::MlKitBarcodeOcr, DF::FoldableDualPane, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Flat,
    },
    ArchetypeSeed {
        id: "packpoint_smart_packing_list",
        family: AF::TravelMapsWeather,
        store_inspiration: "PackPoint Smart Packing",
        default_title: "Smart Packing Checklist",
        tagline: "Weather-ready carry-on packing list with bag weight budget and zero forgotten chargers.",
        default_palette: PP::CalmTimeline,
        default_font_pair: FP::SoftRounded,
        default_density: LD::Cozy,
        default_radius: CR::PillSoft,
        layout_template: LT::TrackerLog,
        collection: "packing_items",
        hero_metric_label: "Bag Weight",
        hero_metric_key: "bag_grams",
        hero_metric_unit: "g",
        secondary_metric_label: "Carry-On Limit (g)",
        secondary_goal: 7_000.0,
        primary_visual: PV::ProgressBar,
        primary_visual_title: "Packing Completion",
        x_field: "category",
        y_field: "grams",
        quick_add_title: "Add Packing Item",
        input_label: "Gear / Clothing Item",
        input_field: "title",
        numeric_label: "Weight (g)",
        numeric_field: "grams",
        submit_label: "Add to Bag",
        filter_options: ["Clothes", "Tech", "Docs"],
        main_list_kind: ML::Checklist,
        main_list_title: "Carry-On Packing List",
        table_cols: [("title", "Item"), ("grams", "g"), ("done", "Packed")],
        cta_label: "Verify Passport & Gear",
        voice_phrase: "add item to packing list",
        device_capabilities: &[DF::CoreHaptics, DF::OfflineSttVoice, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "offline_trail_gpx_waypoints",
        family: AF::TravelMapsWeather,
        store_inspiration: "AllTrails / Gaia Offline GPX",
        default_title: "Offline Trail Waypoints",
        tagline: "Zero-signal backcountry elevation gain, water caches, and barometric altitude log.",
        default_palette: PP::MidnightEmerald,
        default_font_pair: FP::TerminalMono,
        default_density: LD::Cozy,
        default_radius: CR::Sharp,
        layout_template: LT::HardwareConsole,
        collection: "gpx_waypoints",
        hero_metric_label: "Elevation Gain",
        hero_metric_key: "elev_gain_m",
        hero_metric_unit: "m",
        secondary_metric_label: "Summit Target (m)",
        secondary_goal: 1_200.0,
        primary_visual: PV::LineChart,
        primary_visual_title: "Trail Elevation Profile",
        x_field: "km",
        y_field: "elev_m",
        quick_add_title: "Pin Trail Waypoint",
        input_label: "Waypoint & Trail Note",
        input_field: "title",
        numeric_label: "Elevation (m)",
        numeric_field: "elev_m",
        submit_label: "Drop Pin",
        filter_options: ["Water", "Camp", "Summit"],
        main_list_kind: ML::Table,
        main_list_title: "Offline GPX Waypoints",
        table_cols: [("title", "Waypoint"), ("elev_m", "Elev m"), ("done", "Reached")],
        cta_label: "Read Barometer Alt",
        voice_phrase: "drop offline trail waypoint",
        device_capabilities: &[DF::CoreMotionBarometer, DF::CoreHaptics, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "transit_commute_departures",
        family: AF::TravelMapsWeather,
        store_inspiration: "Transit Commute Deck",
        default_title: "Commute Departure Board",
        tagline: "Pinned rail/bus timetables, platform notes, and live walk-to-station countdowns.",
        default_palette: PP::HighLegibility,
        default_font_pair: FP::HighLegibility,
        default_density: LD::Compact,
        default_radius: CR::Soft,
        layout_template: LT::FocusStage,
        collection: "commute_runs",
        hero_metric_label: "Next Departure",
        hero_metric_key: "next_depart_min",
        hero_metric_unit: "min",
        secondary_metric_label: "On-Time Rate",
        secondary_goal: 100.0,
        primary_visual: PV::Timer,
        primary_visual_title: "Leave-For-Station Timer",
        x_field: "day",
        y_field: "minutes",
        quick_add_title: "Save Commute Line",
        input_label: "Line & Platform",
        input_field: "title",
        numeric_label: "Trip Mins",
        numeric_field: "minutes",
        submit_label: "Pin Line",
        filter_options: ["Morning", "Evening", "Express"],
        main_list_kind: ML::Table,
        main_list_title: "Pinned Departures",
        table_cols: [("title", "Line"), ("minutes", "Min"), ("done", "On Time")],
        cta_label: "Start Walk Timer",
        voice_phrase: "check commute departure timer",
        device_capabilities: &[DF::LiveActivityDynamicIsland, DF::NfcNdefTrigger, DF::CoreHaptics, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Flat,
    },
    ArchetypeSeed {
        id: "carrot_weather_baro_hud",
        family: AF::TravelMapsWeather,
        store_inspiration: "CARROT Weather HUD",
        default_title: "Barometric Weather HUD",
        tagline: "On-device barometric pressure trend, storm-front drop warnings, and local field log.",
        default_palette: PP::SolarAmber,
        default_font_pair: FP::StudioGrotesk,
        default_density: LD::Cozy,
        default_radius: CR::Soft,
        layout_template: LT::HardwareConsole,
        collection: "baro_readings",
        hero_metric_label: "Station Pressure",
        hero_metric_key: "pressure_hpa",
        hero_metric_unit: "hPa",
        secondary_metric_label: "Comfort Band",
        secondary_goal: 1_013.0,
        primary_visual: PV::LineChart,
        primary_visual_title: "24h Barometric Pressure Trend",
        x_field: "hour",
        y_field: "hpa",
        quick_add_title: "Record Pressure Reading",
        input_label: "Sky & Wind Note",
        input_field: "title",
        numeric_label: "Pressure (hPa)",
        numeric_field: "hpa",
        submit_label: "Log Reading",
        filter_options: ["Now", "24h", "Alerts"],
        main_list_kind: ML::Table,
        main_list_title: "Local Weather Log",
        table_cols: [("title", "Conditions"), ("hpa", "hPa"), ("done", "Alert")],
        cta_label: "Sample Barometer",
        voice_phrase: "sample barometric weather pressure",
        device_capabilities: &[DF::CoreMotionBarometer, DF::LiveActivityDynamicIsland, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Volatile,
    },
    ArchetypeSeed {
        id: "bouncie_vehicle_ev_log",
        family: AF::TravelMapsWeather,
        store_inspiration: "Bouncie / Tessie EV Log",
        default_title: "Vehicle & EV Charge Log",
        tagline: "Private kWh charge sessions, Wh/km efficiency curve, and maintenance reminders.",
        default_palette: PP::MidnightEmerald,
        default_font_pair: FP::SwissFinance,
        default_density: LD::Cozy,
        default_radius: CR::Soft,
        layout_template: LT::DashboardGrid,
        collection: "ev_charges",
        hero_metric_label: "Energy Added",
        hero_metric_key: "total_kwh",
        hero_metric_unit: "kWh",
        secondary_metric_label: "Monthly kWh Budget",
        secondary_goal: 300.0,
        primary_visual: PV::BarChart,
        primary_visual_title: "Charging Cost & kWh",
        x_field: "session",
        y_field: "kwh",
        quick_add_title: "Log Charge / Service",
        input_label: "Charger & Odometer",
        input_field: "title",
        numeric_label: "Energy (kWh)",
        numeric_field: "kwh",
        submit_label: "Save Session",
        filter_options: ["Home", "Fast DC", "Service"],
        main_list_kind: ML::Table,
        main_list_title: "EV Charge & Maintenance Log",
        table_cols: [("title", "Station"), ("kwh", "kWh"), ("done", "Full")],
        cta_label: "Export EV Log CSV",
        voice_phrase: "log ev charging session",
        device_capabilities: &[DF::NfcNdefTrigger, DF::HealthConnectBleGatt, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "parking_pin_meter_timer",
        family: AF::TravelMapsWeather,
        store_inspiration: "ParkMobile / Pin Timer",
        default_title: "Parking Pin & Meter Timer",
        tagline: "Remember exact garage level, stall pillar, and meter expiration countdown offline.",
        default_palette: PP::BrutalistInk,
        default_font_pair: FP::HighLegibility,
        default_density: LD::RelaxedA11y,
        default_radius: CR::Soft,
        layout_template: LT::FocusStage,
        collection: "parking_pins",
        hero_metric_label: "Meter Remaining",
        hero_metric_key: "meter_mins",
        hero_metric_unit: "min",
        secondary_metric_label: "Max Meter Window",
        secondary_goal: 120.0,
        primary_visual: PV::Timer,
        primary_visual_title: "Parking Meter Countdown",
        x_field: "date",
        y_field: "minutes",
        quick_add_title: "Save Parking Spot",
        input_label: "Deck, Floor & Pillar",
        input_field: "title",
        numeric_label: "Paid Minutes",
        numeric_field: "minutes",
        submit_label: "Pin Spot",
        filter_options: ["Active", "Garage", "History"],
        main_list_kind: ML::List,
        main_list_title: "Recent Parking Pins",
        table_cols: [("title", "Location"), ("minutes", "Min"), ("done", "Cleared")],
        cta_label: "Start Meter Timer",
        voice_phrase: "pin parking level and meter",
        device_capabilities: &[DF::LiveActivityDynamicIsland, DF::CoreHaptics, DF::AppleVisionOcr, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Flat,
    },
    ArchetypeSeed {
        id: "stay_comparison_roadtrip_board",
        family: AF::TravelMapsWeather,
        store_inspiration: "Airbnb / Roadtrip Stay Board",
        default_title: "Stay & Roadtrip Compare",
        tagline: "Side-by-side nightly total calculator comparing cabins, hotels, and cancellation deadlines.",
        default_palette: PP::WarmPaper,
        default_font_pair: FP::StudioGrotesk,
        default_density: LD::Cozy,
        default_radius: CR::Soft,
        layout_template: LT::MasterDetailSplit,
        collection: "stay_options",
        hero_metric_label: "Lowest Nightly Total",
        hero_metric_key: "min_stay_usd",
        hero_metric_unit: "USD",
        secondary_metric_label: "Trip Lodging Budget",
        secondary_goal: 1_200.0,
        primary_visual: PV::BarChart,
        primary_visual_title: "All-In Stay Price Comparison",
        x_field: "stay",
        y_field: "total_usd",
        quick_add_title: "Add Stay Candidate",
        input_label: "Property & Pros/Cons",
        input_field: "title",
        numeric_label: "All-In Cost (USD)",
        numeric_field: "total_usd",
        submit_label: "Compare Stay",
        filter_options: ["Shortlist", "Booked", "Backup"],
        main_list_kind: ML::Table,
        main_list_title: "Lodging Comparison Grid",
        table_cols: [("title", "Property"), ("total_usd", "Total"), ("done", "Shortlist")],
        cta_label: "Export Shortlist CSV",
        voice_phrase: "add hotel option to compare",
        device_capabilities: &[DF::FoldableDualPane, DF::WebGpuStudioGrid, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Flat,
    },

    // ------------------------------------------------------------------------
    // F8: shopping_home_life (10)
    // ------------------------------------------------------------------------
    ArchetypeSeed {
        id: "anylist_categorized_groceries",
        family: AF::ShoppingHomeLife,
        store_inspiration: "AnyList Categorized Groceries",
        default_title: "Aisle Grocery Checklist",
        tagline: "Store-aisle grouped shopping list with voice quick-add and zero cloud account.",
        default_palette: PP::WarmPaper,
        default_font_pair: FP::SoftRounded,
        default_density: LD::Cozy,
        default_radius: CR::PillSoft,
        layout_template: LT::TrackerLog,
        collection: "grocery_items",
        hero_metric_label: "Items In Cart",
        hero_metric_key: "cart_count",
        hero_metric_unit: "items",
        secondary_metric_label: "Weekly Basket Cap",
        secondary_goal: 150.0,
        primary_visual: PV::ProgressBar,
        primary_visual_title: "Shopping Trip Progress",
        x_field: "aisle",
        y_field: "qty",
        quick_add_title: "Add Grocery Item",
        input_label: "Item & Aisle",
        input_field: "title",
        numeric_label: "Quantity",
        numeric_field: "qty",
        submit_label: "Add Item",
        filter_options: ["Produce", "Cold", "Pantry"],
        main_list_kind: ML::Checklist,
        main_list_title: "Categorized Grocery List",
        table_cols: [("title", "Item"), ("qty", "Qty"), ("done", "In Cart")],
        cta_label: "Voice Add Grocery",
        voice_phrase: "add oat milk to grocery list",
        device_capabilities: &[DF::OfflineSttVoice, DF::CoreHaptics, DF::MlKitBarcodeOcr, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "pantry_fridge_expiry_tracker",
        family: AF::ShoppingHomeLife,
        store_inspiration: "NoWaste Pantry Expiry",
        default_title: "Pantry & Fridge Expiry",
        tagline: "Barcode-scanned use-by radar preventing spoiled produce and duplicate grocery buys.",
        default_palette: PP::MidnightEmerald,
        default_font_pair: FP::SoftRounded,
        default_density: LD::Cozy,
        default_radius: CR::Soft,
        layout_template: LT::TrackerLog,
        collection: "pantry_stock",
        hero_metric_label: "Expiring Soon",
        hero_metric_key: "expiring_soon",
        hero_metric_unit: "items",
        secondary_metric_label: "Zero-Waste Score",
        secondary_goal: 100.0,
        primary_visual: PV::BarChart,
        primary_visual_title: "Days Until Expiry",
        x_field: "item",
        y_field: "days_left",
        quick_add_title: "Stock Pantry Item",
        input_label: "Food & Zone",
        input_field: "title",
        numeric_label: "Days Left",
        numeric_field: "days_left",
        submit_label: "Track Expiry",
        filter_options: ["Fridge", "Freezer", "Dry"],
        main_list_kind: ML::Checklist,
        main_list_title: "Use-First Expiry Queue",
        table_cols: [("title", "Food"), ("days_left", "Days"), ("done", "Used")],
        cta_label: "Scan Barcode Expiry",
        voice_phrase: "log fridge item expiry date",
        device_capabilities: &[DF::MlKitBarcodeOcr, DF::AppleVisionOcr, DF::NfcNdefTrigger, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Drawdown,
    },
    ArchetypeSeed {
        id: "wardrobe_capsule_outfit_log",
        family: AF::ShoppingHomeLife,
        store_inspiration: "Indyx / Stylebook Capsule",
        default_title: "Capsule Wardrobe Log",
        tagline: "Cost-per-wear garment inventory, seasonal capsules, and outfit rotation tracker.",
        default_palette: PP::WarmPaper,
        default_font_pair: FP::EditorialSerif,
        default_density: LD::Cozy,
        default_radius: CR::Soft,
        layout_template: LT::DashboardGrid,
        collection: "wardrobe_pieces",
        hero_metric_label: "Capsule Pieces",
        hero_metric_key: "capsule_count",
        hero_metric_unit: "items",
        secondary_metric_label: "33-Piece Capsule Cap",
        secondary_goal: 33.0,
        primary_visual: PV::BarChart,
        primary_visual_title: "Wears by Garment",
        x_field: "piece",
        y_field: "wears",
        quick_add_title: "Log Garment / Wear",
        input_label: "Piece & Season",
        input_field: "title",
        numeric_label: "Wear Count",
        numeric_field: "wears",
        submit_label: "Save Piece",
        filter_options: ["Core", "Outerwear", "Laundry"],
        main_list_kind: ML::Table,
        main_list_title: "Wardrobe Inventory",
        table_cols: [("title", "Piece"), ("wears", "Wears"), ("done", "In Capsule")],
        cta_label: "Log Today's Outfit",
        voice_phrase: "log capsule wardrobe outfit",
        device_capabilities: &[DF::AppleVisionOcr, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "home_warranty_serial_vault",
        family: AF::ShoppingHomeLife,
        store_inspiration: "UnderMyRoof Home Vault",
        default_title: "Warranty & Serial Vault",
        tagline: "OCR-captured appliance serial numbers, proof-of-purchase dates, and claim archive.",
        default_palette: PP::SwissFinance,
        default_font_pair: FP::TerminalMono,
        default_density: LD::Compact,
        default_radius: CR::Sharp,
        layout_template: LT::MasterDetailSplit,
        collection: "home_warranties",
        hero_metric_label: "Insured Value",
        hero_metric_key: "insured_usd",
        hero_metric_unit: "USD",
        secondary_metric_label: "Vault Coverage",
        secondary_goal: 25_000.0,
        primary_visual: PV::BarChart,
        primary_visual_title: "Asset Value by Room",
        x_field: "room",
        y_field: "value_usd",
        quick_add_title: "Register Appliance Serial",
        input_label: "Model & Serial Number",
        input_field: "title",
        numeric_label: "Purchase Value (USD)",
        numeric_field: "value_usd",
        submit_label: "Vault Serial",
        filter_options: ["Kitchen", "Tech", "Expiring"],
        main_list_kind: ML::Table,
        main_list_title: "Encrypted Serial Ledger",
        table_cols: [("title", "Appliance"), ("value_usd", "USD"), ("done", "Covered")],
        cta_label: "Scan Serial Plate",
        voice_phrase: "scan appliance warranty serial",
        device_capabilities: &[DF::AppleVisionOcr, DF::MlKitBarcodeOcr, DF::SecureEnclavePq, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Flat,
    },
    ArchetypeSeed {
        id: "wishlist_price_drop_tracker",
        family: AF::ShoppingHomeLife,
        store_inspiration: "Karma / Price Waitlist",
        default_title: "Mindful Wishlist Tracker",
        tagline: "30-day cooling-off wishlist tracking target prices privately without ad retargeting.",
        default_palette: PP::TactilePlay,
        default_font_pair: FP::StudioGrotesk,
        default_density: LD::Cozy,
        default_radius: CR::Soft,
        layout_template: LT::TrackerLog,
        collection: "wishlist_items",
        hero_metric_label: "Saved vs Retail",
        hero_metric_key: "saved_usd",
        hero_metric_unit: "USD",
        secondary_metric_label: "Monthly Fun Budget",
        secondary_goal: 250.0,
        primary_visual: PV::BarChart,
        primary_visual_title: "Target vs Current Price",
        x_field: "item",
        y_field: "price",
        quick_add_title: "Add Wishlist Item",
        input_label: "Item & Wait Rule",
        input_field: "title",
        numeric_label: "Target Price (USD)",
        numeric_field: "price",
        submit_label: "Save Item",
        filter_options: ["Cooling", "Ready", "Bought"],
        main_list_kind: ML::Checklist,
        main_list_title: "Intentional Wishlist",
        table_cols: [("title", "Item"), ("price", "Target"), ("done", "Purchased")],
        cta_label: "Export Wishlist CSV",
        voice_phrase: "add item to cooling wishlist",
        device_capabilities: &[DF::LocalEncryptedSwzip, DF::MaterialYouDynamicColor],
        curve_polarity: CP::Drawdown,
    },
    ArchetypeSeed {
        id: "gift_planner_per_person",
        family: AF::ShoppingHomeLife,
        store_inspiration: "Giftster / Santa's Bag",
        default_title: "Gift Planner per Person",
        tagline: "Year-round private gift ideas, per-recipient budgets, and wrapped-status tracker.",
        default_palette: PP::WarmPaper,
        default_font_pair: FP::SoftRounded,
        default_density: LD::Cozy,
        default_radius: CR::PillSoft,
        layout_template: LT::TrackerLog,
        collection: "gift_ideas",
        hero_metric_label: "Gift Budget Spent",
        hero_metric_key: "gifts_spent_usd",
        hero_metric_unit: "USD",
        secondary_metric_label: "Season Budget Cap",
        secondary_goal: 600.0,
        primary_visual: PV::ProgressBar,
        primary_visual_title: "Gift Readiness Progress",
        x_field: "person",
        y_field: "cost",
        quick_add_title: "Capture Gift Idea",
        input_label: "Recipient & Idea",
        input_field: "title",
        numeric_label: "Budget (USD)",
        numeric_field: "cost",
        submit_label: "Save Gift",
        filter_options: ["Ideas", "Ordered", "Wrapped"],
        main_list_kind: ML::Checklist,
        main_list_title: "Gift Shopping Checklist",
        table_cols: [("title", "Recipient / Gift"), ("cost", "USD"), ("done", "Wrapped")],
        cta_label: "Lock Private Gift List",
        voice_phrase: "save birthday gift idea",
        device_capabilities: &[DF::SecureEnclavePq, DF::OfflineSttVoice, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "moving_box_qr_nfc_inventory",
        family: AF::ShoppingHomeLife,
        store_inspiration: "Sortly Moving Box NFC",
        default_title: "Moving Box QR/NFC Tracker",
        tagline: "Tap NFC stickers or scan QR box labels to inspect every packed item offline.",
        default_palette: PP::SolarAmber,
        default_font_pair: FP::CompactPro,
        default_density: LD::Compact,
        default_radius: CR::Sharp,
        layout_template: LT::HardwareConsole,
        collection: "moving_boxes",
        hero_metric_label: "Packed Boxes",
        hero_metric_key: "boxes_packed",
        hero_metric_unit: "boxes",
        secondary_metric_label: "Unpack Goal",
        secondary_goal: 30.0,
        primary_visual: PV::BarChart,
        primary_visual_title: "Boxes by Destination Room",
        x_field: "room",
        y_field: "items",
        quick_add_title: "Register Moving Box",
        input_label: "Box ID, Room & Contents",
        input_field: "title",
        numeric_label: "Item Count",
        numeric_field: "items",
        submit_label: "Seal Box",
        filter_options: ["Packed", "Fragile", "Unpacked"],
        main_list_kind: ML::Checklist,
        main_list_title: "Box Manifest Inventory",
        table_cols: [("title", "Box / Contents"), ("items", "Items"), ("done", "Unpacked")],
        cta_label: "Tap NFC / Scan Box",
        voice_phrase: "log packed moving box",
        device_capabilities: &[DF::NfcNdefTrigger, DF::MlKitBarcodeOcr, DF::AppleVisionOcr, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "plant_watering_light_care",
        family: AF::ShoppingHomeLife,
        store_inspiration: "Planta Care Schedule",
        default_title: "Plant Watering & Care",
        tagline: "Room-by-room watering cadence, misting schedule, and light exposure notes offline.",
        default_palette: PP::MidnightEmerald,
        default_font_pair: FP::SoftRounded,
        default_density: LD::Cozy,
        default_radius: CR::PillSoft,
        layout_template: LT::TrackerLog,
        collection: "plant_care",
        hero_metric_label: "Healthy Plants",
        hero_metric_key: "plants_thriving",
        hero_metric_unit: "plants",
        secondary_metric_label: "Weekly Care Tasks",
        secondary_goal: 10.0,
        primary_visual: PV::ProgressBar,
        primary_visual_title: "Weekly Watering Completion",
        x_field: "plant",
        y_field: "days_interval",
        quick_add_title: "Add Plant Care Task",
        input_label: "Plant & Sun Zone",
        input_field: "title",
        numeric_label: "Water Every (days)",
        numeric_field: "days_interval",
        submit_label: "Save Plant",
        filter_options: ["Water Now", "Feed", "All"],
        main_list_kind: ML::Checklist,
        main_list_title: "Plant Care Schedule",
        table_cols: [("title", "Plant"), ("days_interval", "Days"), ("done", "Watered")],
        cta_label: "Water Due Plants",
        voice_phrase: "log watered houseplants",
        device_capabilities: &[DF::NfcNdefTrigger, DF::CoreHaptics, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "pet_feeding_vet_meds_log",
        family: AF::ShoppingHomeLife,
        store_inspiration: "11pets / Pet Care Log",
        default_title: "Pet Feeding & Vet Log",
        tagline: "Shared household feeding check-ins, weight chart, and vaccine/flea med vault.",
        default_palette: PP::WarmPaper,
        default_font_pair: FP::SoftRounded,
        default_density: LD::Cozy,
        default_radius: CR::PillSoft,
        layout_template: LT::TrackerLog,
        collection: "pet_care",
        hero_metric_label: "Meals Confirmed",
        hero_metric_key: "pet_meals_today",
        hero_metric_unit: "meals",
        secondary_metric_label: "Daily Care Goal",
        secondary_goal: 4.0,
        primary_visual: PV::LineChart,
        primary_visual_title: "Pet Weight Trend (kg)",
        x_field: "month",
        y_field: "weight_kg",
        quick_add_title: "Log Feeding or Vet Med",
        input_label: "Pet & Care Note",
        input_field: "title",
        numeric_label: "Portion (g)",
        numeric_field: "grams",
        submit_label: "Log Care",
        filter_options: ["Meals", "Walks", "Vet Meds"],
        main_list_kind: ML::Checklist,
        main_list_title: "Today's Pet Care Board",
        table_cols: [("title", "Activity"), ("grams", "g"), ("done", "Done")],
        cta_label: "Confirm Feeding",
        voice_phrase: "confirm pet dinner fed",
        device_capabilities: &[DF::NfcNdefTrigger, DF::OfflineSttVoice, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Flat,
    },
    ArchetypeSeed {
        id: "coffee_wine_tasting_journal",
        family: AF::ShoppingHomeLife,
        store_inspiration: "Beanconqueror / Vivino Offline",
        default_title: "Coffee & Wine Tasting Log",
        tagline: "Dial-in espresso grind recipes, bloom timer, and private tasting wheel notes.",
        default_palette: PP::WarmPaper,
        default_font_pair: FP::EditorialSerif,
        default_density: LD::Cozy,
        default_radius: CR::Soft,
        layout_template: LT::FeedJournal,
        collection: "tasting_notes",
        hero_metric_label: "Brews Dialed In",
        hero_metric_key: "brews_logged",
        hero_metric_unit: "cups",
        secondary_metric_label: "Top Rated Score",
        secondary_goal: 95.0,
        primary_visual: PV::Timer,
        primary_visual_title: "Pour-Over / Espresso Timer",
        x_field: "roast",
        y_field: "score",
        quick_add_title: "Log Tasting Note",
        input_label: "Origin, Process & Notes",
        input_field: "title",
        numeric_label: "Score (1-100)",
        numeric_field: "score",
        submit_label: "Save Tasting",
        filter_options: ["Espresso", "Filter", "Cellar"],
        main_list_kind: ML::Table,
        main_list_title: "Tasting Notebook",
        table_cols: [("title", "Origin / Bottle"), ("score", "Score"), ("done", "Rebuy")],
        cta_label: "Start Brew Timer",
        voice_phrase: "log pour over coffee tasting",
        device_capabilities: &[DF::LiveActivityDynamicIsland, DF::CoreHaptics, DF::AppleVisionOcr, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },

    // ------------------------------------------------------------------------
    // F9: learning_music_study (10)
    // ------------------------------------------------------------------------
    ArchetypeSeed {
        id: "anki_spaced_repetition_deck",
        family: AF::LearningMusicStudy,
        store_inspiration: "Anki Mobile SRS",
        default_title: "Spaced Repetition Deck",
        tagline: "Offline SM-2/FSRS review queue, retention curve, and zero-latency card drills.",
        default_palette: PP::OledFocus,
        default_font_pair: FP::HighLegibility,
        default_density: LD::Cozy,
        default_radius: CR::Soft,
        layout_template: LT::FocusStage,
        collection: "srs_cards",
        hero_metric_label: "Retention Rate",
        hero_metric_key: "retention_pct",
        hero_metric_unit: "%",
        secondary_metric_label: "Daily Review Goal",
        secondary_goal: 40.0,
        primary_visual: PV::BarChart,
        primary_visual_title: "Daily Cards Reviewed",
        x_field: "day",
        y_field: "reviews",
        quick_add_title: "Add SRS Flashcard",
        input_label: "Front Prompt / Cloze",
        input_field: "title",
        numeric_label: "Interval (days)",
        numeric_field: "interval_d",
        submit_label: "Add Card",
        filter_options: ["Due", "New", "Mature"],
        main_list_kind: ML::Checklist,
        main_list_title: "Active Review Deck",
        table_cols: [("title", "Prompt"), ("interval_d", "Days"), ("done", "Good")],
        cta_label: "Review Next Card",
        voice_phrase: "add spaced repetition card",
        device_capabilities: &[DF::CoreHaptics, DF::OfflineSttVoice, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "pingo_daily_language_drill",
        family: AF::LearningMusicStudy,
        store_inspiration: "Pingo / Duolingo Offline",
        default_title: "Daily Language Drill",
        tagline: "Private spoken pronunciation drills, phrasebook streaks, and offline review quizzes.",
        default_palette: PP::TactilePlay,
        default_font_pair: FP::SoftRounded,
        default_density: LD::RelaxedA11y,
        default_radius: CR::PillSoft,
        layout_template: LT::FocusStage,
        collection: "vocab_drills",
        hero_metric_label: "Language Streak",
        hero_metric_key: "lang_streak",
        hero_metric_unit: "days",
        secondary_metric_label: "Daily Phrases Goal",
        secondary_goal: 15.0,
        primary_visual: PV::ProgressBar,
        primary_visual_title: "Daily Fluency Ring",
        x_field: "day",
        y_field: "phrases",
        quick_add_title: "Capture New Phrase",
        input_label: "Phrase & Translation",
        input_field: "title",
        numeric_label: "Mastery (1-5)",
        numeric_field: "mastery",
        submit_label: "Practice Phrase",
        filter_options: ["Speak", "Vocab", "Grammar"],
        main_list_kind: ML::Checklist,
        main_list_title: "Phrasebook Drill Queue",
        table_cols: [("title", "Phrase"), ("mastery", "Lvl"), ("done", "Mastered")],
        cta_label: "Speak Practice Drill",
        voice_phrase: "practice daily language phrase",
        device_capabilities: &[DF::OfflineSttVoice, DF::CoreHaptics, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "quizlet_flash_match_study",
        family: AF::LearningMusicStudy,
        store_inspiration: "Quizlet Match Studio",
        default_title: "Flash Match Study Set",
        tagline: "Timed term-definition matching rounds, weak-card tagging, and offline quiz exports.",
        default_palette: PP::SwissFinance,
        default_font_pair: FP::StudioGrotesk,
        default_density: LD::Cozy,
        default_radius: CR::Soft,
        layout_template: LT::FocusStage,
        collection: "match_sets",
        hero_metric_label: "Best Round Time",
        hero_metric_key: "best_secs",
        hero_metric_unit: "sec",
        secondary_metric_label: "Mastery Coverage",
        secondary_goal: 100.0,
        primary_visual: PV::Timer,
        primary_visual_title: "Timed Match Sprint",
        x_field: "round",
        y_field: "score",
        quick_add_title: "Add Term Pair",
        input_label: "Term & Definition",
        input_field: "title",
        numeric_label: "Difficulty (1-5)",
        numeric_field: "difficulty",
        submit_label: "Add Pair",
        filter_options: ["All", "Missed", "Starred"],
        main_list_kind: ML::Table,
        main_list_title: "Study Set Terms",
        table_cols: [("title", "Term Pair"), ("difficulty", "Diff"), ("done", "Known")],
        cta_label: "Start Match Round",
        voice_phrase: "add study flashcard term",
        device_capabilities: &[DF::CoreHaptics, DF::FoldableDualPane, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "cornell_lecture_notes_quiz",
        family: AF::LearningMusicStudy,
        store_inspiration: "Cornell Notes Studio",
        default_title: "Cornell Lecture Studio",
        tagline: "Structured cue questions, lecture notes, summary synthesis, and instant self-quizzing.",
        default_palette: PP::WarmPaper,
        default_font_pair: FP::EditorialSerif,
        default_density: LD::Cozy,
        default_radius: CR::Soft,
        layout_template: LT::MasterDetailSplit,
        collection: "cornell_notes",
        hero_metric_label: "Lectures Synthesized",
        hero_metric_key: "lectures_count",
        hero_metric_unit: "notes",
        secondary_metric_label: "Weekly Review Goal",
        secondary_goal: 5.0,
        primary_visual: PV::ProgressBar,
        primary_visual_title: "Cue-Question Recall Score",
        x_field: "lecture",
        y_field: "recall_pct",
        quick_add_title: "Add Cue & Summary",
        input_label: "Cue Question & Answer",
        input_field: "title",
        numeric_label: "Recall %",
        numeric_field: "recall_pct",
        submit_label: "Save Note",
        filter_options: ["Cues", "Summaries", "Quiz"],
        main_list_kind: ML::List,
        main_list_title: "Lecture Cue Cards",
        table_cols: [("title", "Cue"), ("recall_pct", "%"), ("done", "Reviewed")],
        cta_label: "Scan Whiteboard OCR",
        voice_phrase: "save cornell lecture summary",
        device_capabilities: &[DF::ApplePencilProMotion, DF::AppleVisionOcr, DF::OfflineSttVoice, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "guitar_wiz_chord_practice_tuner",
        family: AF::LearningMusicStudy,
        store_inspiration: "Guitar Wiz (App Store 2025)",
        default_title: "Chord Practice & Tuner",
        tagline: "Chromatic practice log, BPM tempo ladder, and chord-switch fluency timer offline.",
        default_palette: PP::SolarAmber,
        default_font_pair: FP::StudioGrotesk,
        default_density: LD::Cozy,
        default_radius: CR::Soft,
        layout_template: LT::FocusStage,
        collection: "practice_drills",
        hero_metric_label: "Practice Streak",
        hero_metric_key: "practice_mins",
        hero_metric_unit: "min",
        secondary_metric_label: "Daily Practice Goal",
        secondary_goal: 30.0,
        primary_visual: PV::Timer,
        primary_visual_title: "Metronome Practice Timer",
        x_field: "session",
        y_field: "bpm",
        quick_add_title: "Log Chord / Scale Drill",
        input_label: "Progression or Piece",
        input_field: "title",
        numeric_label: "Clean Tempo (BPM)",
        numeric_field: "bpm",
        submit_label: "Log Practice",
        filter_options: ["Chords", "Scales", "Songs"],
        main_list_kind: ML::Checklist,
        main_list_title: "Daily Practice Routine",
        table_cols: [("title", "Drill"), ("bpm", "BPM"), ("done", "Clean")],
        cta_label: "Start Tempo Drill",
        voice_phrase: "log guitar practice tempo",
        device_capabilities: &[DF::CoreHaptics, DF::LiveActivityDynamicIsland, DF::OfflineSttVoice, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "reading_progress_book_notes",
        family: AF::LearningMusicStudy,
        store_inspiration: "StoryGraph / Readwise Offline",
        default_title: "Reading & Book Notes",
        tagline: "Page-turn velocity, OCR book-quote capture, and private reading shelf.",
        default_palette: PP::WarmPaper,
        default_font_pair: FP::EditorialSerif,
        default_density: LD::RelaxedA11y,
        default_radius: CR::Soft,
        layout_template: LT::FeedJournal,
        collection: "reading_logs",
        hero_metric_label: "Pages Read",
        hero_metric_key: "pages_read",
        hero_metric_unit: "pages",
        secondary_metric_label: "Current Book Progress",
        secondary_goal: 320.0,
        primary_visual: PV::LineChart,
        primary_visual_title: "Weekly Reading Pace",
        x_field: "day",
        y_field: "pages",
        quick_add_title: "Log Reading Session",
        input_label: "Book & Favorite Quote",
        input_field: "title",
        numeric_label: "Pages Read",
        numeric_field: "pages",
        submit_label: "Save Session",
        filter_options: ["Reading", "Quotes", "Finished"],
        main_list_kind: ML::List,
        main_list_title: "Encrypted Book Notes",
        table_cols: [("title", "Book / Quote"), ("pages", "Pages"), ("done", "Done")],
        cta_label: "Scan Book Quote",
        voice_phrase: "log reading pages and quote",
        device_capabilities: &[DF::AppleVisionOcr, DF::MlKitBarcodeOcr, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "chess_opening_puzzle_notebook",
        family: AF::LearningMusicStudy,
        store_inspiration: "Chessable / Lichess Notebook",
        default_title: "Chess Opening Notebook",
        tagline: "Offline opening repertoire lines, tactical motif review, and blunder reflection log.",
        default_palette: PP::BrutalistInk,
        default_font_pair: FP::TerminalMono,
        default_density: LD::Compact,
        default_radius: CR::Sharp,
        layout_template: LT::MasterDetailSplit,
        collection: "chess_lines",
        hero_metric_label: "Tactics Solved",
        hero_metric_key: "puzzles_solved",
        hero_metric_unit: "puzzles",
        secondary_metric_label: "Daily Tactics Goal",
        secondary_goal: 20.0,
        primary_visual: PV::LineChart,
        primary_visual_title: "Puzzle Accuracy Trend",
        x_field: "day",
        y_field: "accuracy",
        quick_add_title: "Record Opening Line",
        input_label: "Opening & Move Order",
        input_field: "title",
        numeric_label: "Depth (plies)",
        numeric_field: "plies",
        submit_label: "Save Line",
        filter_options: ["White", "Black", "Endgame"],
        main_list_kind: ML::Table,
        main_list_title: "Opening Repertoire",
        table_cols: [("title", "Variation"), ("plies", "Plies"), ("done", "Drilled")],
        cta_label: "Drill Weak Line",
        voice_phrase: "save chess opening variation",
        device_capabilities: &[DF::FoldableDualPane, DF::WebGpuStudioGrid, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "exam_syllabus_countdown",
        family: AF::LearningMusicStudy,
        store_inspiration: "Exam Countdown / Syllabus",
        default_title: "Exam Syllabus Countdown",
        tagline: "Weighted syllabus mastery tracker, exam-day countdown, and practice paper scores.",
        default_palette: PP::SwissFinance,
        default_font_pair: FP::StudioGrotesk,
        default_density: LD::Cozy,
        default_radius: CR::Soft,
        layout_template: LT::DashboardGrid,
        collection: "syllabus_topics",
        hero_metric_label: "Syllabus Mastery",
        hero_metric_key: "mastery_pct",
        hero_metric_unit: "%",
        secondary_metric_label: "Exam Readiness Goal",
        secondary_goal: 100.0,
        primary_visual: PV::ProgressBar,
        primary_visual_title: "Overall Syllabus Coverage",
        x_field: "module",
        y_field: "score",
        quick_add_title: "Log Topic Mastery",
        input_label: "Exam Topic & Weak Spot",
        input_field: "title",
        numeric_label: "Mock Score %",
        numeric_field: "score",
        submit_label: "Update Topic",
        filter_options: ["Weak", "In Review", "Mastered"],
        main_list_kind: ML::Checklist,
        main_list_title: "Syllabus Checklist",
        table_cols: [("title", "Topic"), ("score", "Score%"), ("done", "Mastered")],
        cta_label: "Start Timed Mock",
        voice_phrase: "update exam syllabus topic",
        device_capabilities: &[DF::LiveActivityDynamicIsland, DF::ApplePencilProMotion, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "formula_unit_pocket_lab",
        family: AF::LearningMusicStudy,
        store_inspiration: "PCalc / Wolfram Pocket Lab",
        default_title: "Formula & Unit Pocket Lab",
        tagline: "Offline physics, chemistry, and engineering unit reference with saved lab calculations.",
        default_palette: PP::OledFocus,
        default_font_pair: FP::TerminalMono,
        default_density: LD::Compact,
        default_radius: CR::Sharp,
        layout_template: LT::HardwareConsole,
        collection: "lab_formulas",
        hero_metric_label: "Saved Formulas",
        hero_metric_key: "formulas_count",
        hero_metric_unit: "eqs",
        secondary_metric_label: "Lab Verification",
        secondary_goal: 100.0,
        primary_visual: PV::BarChart,
        primary_visual_title: "Recent Lab Measurements",
        x_field: "trial",
        y_field: "result",
        quick_add_title: "Record Lab Calculation",
        input_label: "Formula & SI Units",
        input_field: "title",
        numeric_label: "Computed Value",
        numeric_field: "result",
        submit_label: "Store Result",
        filter_options: ["Physics", "Chem", "Units"],
        main_list_kind: ML::Table,
        main_list_title: "Pocket Formula Sheet",
        table_cols: [("title", "Equation"), ("result", "Value"), ("done", "Checked")],
        cta_label: "Export Lab CSV",
        voice_phrase: "save physics formula calculation",
        device_capabilities: &[DF::WebGpuStudioGrid, DF::FoldableDualPane, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Flat,
    },
    ArchetypeSeed {
        id: "daily_stoic_quote_flash",
        family: AF::LearningMusicStudy,
        store_inspiration: "Daily Stoic Reader",
        default_title: "Daily Stoic Quote Flash",
        tagline: "Distraction-free daily philosophy card with one-line reflection and favorites vault.",
        default_palette: PP::WarmPaper,
        default_font_pair: FP::EditorialSerif,
        default_density: LD::RelaxedA11y,
        default_radius: CR::Soft,
        layout_template: LT::FocusStage,
        collection: "stoic_quotes",
        hero_metric_label: "Quotes Reflected",
        hero_metric_key: "quotes_count",
        hero_metric_unit: "days",
        secondary_metric_label: "366-Day Compendium",
        secondary_goal: 366.0,
        primary_visual: PV::ProgressBar,
        primary_visual_title: "Annual Philosophy Journey",
        x_field: "day",
        y_field: "reflected",
        quick_add_title: "Save Philosophy Passage",
        input_label: "Quote & Author",
        input_field: "title",
        numeric_label: "Day of Year",
        numeric_field: "day_num",
        submit_label: "Save Quote",
        filter_options: ["Today", "Marcus", "Seneca"],
        main_list_kind: ML::List,
        main_list_title: "Curated Quote Archive",
        table_cols: [("title", "Passage"), ("day_num", "Day"), ("done", "Favorited")],
        cta_label: "Speak Daily Quote",
        voice_phrase: "save stoic philosophy quote",
        device_capabilities: &[DF::CoreHaptics, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Flat,
    },

    // ------------------------------------------------------------------------
    // F10: iot_hardware_dev (10)
    // ------------------------------------------------------------------------
    ArchetypeSeed {
        id: "apple_home_matter_room_grid",
        family: AF::IotHardwareDev,
        store_inspiration: "Apple Home Matter Grid",
        default_title: "Matter Smart-Room Grid",
        tagline: "Local-only Matter scene tiles, room climate targets, and NFC room tap triggers.",
        default_palette: PP::MidnightEmerald,
        default_font_pair: FP::StudioGrotesk,
        default_density: LD::Cozy,
        default_radius: CR::PillSoft,
        layout_template: LT::HardwareConsole,
        collection: "matter_rooms",
        hero_metric_label: "Active Accessories",
        hero_metric_key: "accessories_on",
        hero_metric_unit: "nodes",
        secondary_metric_label: "Energy Target (W)",
        secondary_goal: 100.0,
        primary_visual: PV::BarChart,
        primary_visual_title: "Room Power Draw (W)",
        x_field: "room",
        y_field: "watts",
        quick_add_title: "Add Room Scene",
        input_label: "Room & Matter Scene",
        input_field: "title",
        numeric_label: "Target Temp (C)",
        numeric_field: "temp_c",
        submit_label: "Save Scene",
        filter_options: ["Lights", "Climate", "Scenes"],
        main_list_kind: ML::Checklist,
        main_list_title: "Room Accessory Toggles",
        table_cols: [("title", "Room / Device"), ("temp_c", "C"), ("done", "Active")],
        cta_label: "Trigger Goodnight Scene",
        voice_phrase: "toggle living room matter scene",
        device_capabilities: &[DF::NfcNdefTrigger, DF::CoreHaptics, DF::LiveActivityDynamicIsland, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Flat,
    },
    ArchetypeSeed {
        id: "home_assistant_lan_dashboard",
        family: AF::IotHardwareDev,
        store_inspiration: "Home Assistant Local",
        default_title: "Home LAN Sensor Deck",
        tagline: "Strictly private LAN sensor overview, solar battery telemetry, and automation audit.",
        default_palette: PP::OledFocus,
        default_font_pair: FP::CompactPro,
        default_density: LD::Compact,
        default_radius: CR::Soft,
        layout_template: LT::HardwareConsole,
        collection: "lan_entities",
        hero_metric_label: "Battery Reserve",
        hero_metric_key: "home_batt_pct",
        hero_metric_unit: "%",
        secondary_metric_label: "Solar Self-Use",
        secondary_goal: 100.0,
        primary_visual: PV::LineChart,
        primary_visual_title: "24h Solar vs Load (kW)",
        x_field: "hour",
        y_field: "kw",
        quick_add_title: "Register LAN Entity",
        input_label: "Entity & Room",
        input_field: "title",
        numeric_label: "Reading",
        numeric_field: "reading",
        submit_label: "Track Entity",
        filter_options: ["Energy", "Sensors", "LAN"],
        main_list_kind: ML::Table,
        main_list_title: "Local Entity State Table",
        table_cols: [("title", "Entity"), ("reading", "Val"), ("done", "Healthy")],
        cta_label: "Export Telemetry CSV",
        voice_phrase: "check home solar battery status",
        device_capabilities: &[DF::FoldableDualPane, DF::WebGpuStudioGrid, DF::NfcNdefTrigger, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "camscanner_ocr_pdf_desk",
        family: AF::IotHardwareDev,
        store_inspiration: "CamScanner Local OCR",
        default_title: "Zero-Cloud OCR PDF Desk",
        tagline: "On-device Apple Vision / ML Kit document scanner sealing searchable PDFs offline.",
        default_palette: PP::SwissFinance,
        default_font_pair: FP::SystemClean,
        default_density: LD::Cozy,
        default_radius: CR::Soft,
        layout_template: LT::TrackerLog,
        collection: "scanned_docs",
        hero_metric_label: "Scanned Docs",
        hero_metric_key: "docs_scanned",
        hero_metric_unit: "docs",
        secondary_metric_label: "OCR Accuracy Avg",
        secondary_goal: 100.0,
        primary_visual: PV::BarChart,
        primary_visual_title: "Pages Scanned by Folder",
        x_field: "folder",
        y_field: "pages",
        quick_add_title: "Index Scanned Document",
        input_label: "Document Title & Tag",
        input_field: "title",
        numeric_label: "Page Count",
        numeric_field: "pages",
        submit_label: "Seal Scan",
        filter_options: ["IDs", "Receipts", "Contracts"],
        main_list_kind: ML::Table,
        main_list_title: "Encrypted Scan Vault",
        table_cols: [("title", "Document"), ("pages", "Pages"), ("done", "OCR Ready")],
        cta_label: "Scan New Document",
        voice_phrase: "scan document with local ocr",
        device_capabilities: &[DF::AppleVisionOcr, DF::MlKitBarcodeOcr, DF::SecureEnclavePq, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "ble_hr_cadence_sensor_deck",
        family: AF::IotHardwareDev,
        store_inspiration: "nRF Connect / BLE Fitness Deck",
        default_title: "BLE HR & Cadence Deck",
        tagline: "Vendor-free Bluetooth SIG 0x2A37 heart rate and cycling cadence telemetry console.",
        default_palette: PP::OledFocus,
        default_font_pair: FP::TerminalMono,
        default_density: LD::Compact,
        default_radius: CR::Sharp,
        layout_template: LT::HardwareConsole,
        collection: "ble_samples",
        hero_metric_label: "Live Heart Rate",
        hero_metric_key: "live_bpm",
        hero_metric_unit: "bpm",
        secondary_metric_label: "Zone 2 Ceiling",
        secondary_goal: 145.0,
        primary_visual: PV::LineChart,
        primary_visual_title: "BLE Heart Rate & Cadence Stream",
        x_field: "sec",
        y_field: "bpm",
        quick_add_title: "Log BLE Sensor Sample",
        input_label: "Sensor UUID & Strap",
        input_field: "title",
        numeric_label: "Heart Rate (bpm)",
        numeric_field: "bpm",
        submit_label: "Record Sample",
        filter_options: ["HR 2A37", "Cadence", "Battery"],
        main_list_kind: ML::Table,
        main_list_title: "BLE GATT Sample Log",
        table_cols: [("title", "Sensor"), ("bpm", "BPM"), ("done", "Paired")],
        cta_label: "Scan BLE Strap",
        voice_phrase: "read bluetooth heart rate strap",
        device_capabilities: &[DF::HealthConnectBleGatt, DF::LiveActivityDynamicIsland, DF::CoreHaptics, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Volatile,
    },
    ArchetypeSeed {
        id: "acoustic_decibel_lux_lab",
        family: AF::IotHardwareDev,
        store_inspiration: "Phyphox / Decibel X Lab",
        default_title: "Acoustic dB & Lux Lab",
        tagline: "Calibrated ambient noise dBA, room illuminance lux, and studio acoustic checklist.",
        default_palette: PP::SolarAmber,
        default_font_pair: FP::TerminalMono,
        default_density: LD::Compact,
        default_radius: CR::Sharp,
        layout_template: LT::HardwareConsole,
        collection: "acoustic_readings",
        hero_metric_label: "Ambient Level",
        hero_metric_key: "ambient_dba",
        hero_metric_unit: "dBA",
        secondary_metric_label: "Safe Hearing Ceiling",
        secondary_goal: 85.0,
        primary_visual: PV::LineChart,
        primary_visual_title: "SPL (dBA) Time Series",
        x_field: "sec",
        y_field: "dba",
        quick_add_title: "Log Room Measurement",
        input_label: "Location & Meter Note",
        input_field: "title",
        numeric_label: "Level (dBA)",
        numeric_field: "dba",
        submit_label: "Record dBA",
        filter_options: ["dBA", "Lux", "Baro"],
        main_list_kind: ML::Table,
        main_list_title: "Field Measurement Sheet",
        table_cols: [("title", "Spot"), ("dba", "dBA"), ("done", "Safe")],
        cta_label: "Export Lab CSV",
        voice_phrase: "log studio decibel measurement",
        device_capabilities: &[DF::CoreMotionBarometer, DF::CoreHaptics, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Volatile,
    },
    ArchetypeSeed {
        id: "github_mobile_pr_diff_studio",
        family: AF::IotHardwareDev,
        store_inspiration: "GitHub Mobile PR Studio",
        default_title: "PR Diff & Review Studio",
        tagline: "Offline pull-request review checklist, diff complexity summary, and CI gate tracker.",
        default_palette: PP::OledFocus,
        default_font_pair: FP::TerminalMono,
        default_density: LD::Compact,
        default_radius: CR::Sharp,
        layout_template: LT::MasterDetailSplit,
        collection: "pr_reviews",
        hero_metric_label: "PRs Ready to Merge",
        hero_metric_key: "prs_green",
        hero_metric_unit: "PRs",
        secondary_metric_label: "Review Queue Cleared",
        secondary_goal: 100.0,
        primary_visual: PV::BarChart,
        primary_visual_title: "Diff Lines per Pull Request",
        x_field: "pr",
        y_field: "lines",
        quick_add_title: "Log PR Review Note",
        input_label: "Branch & Review Finding",
        input_field: "title",
        numeric_label: "Changed Lines",
        numeric_field: "lines",
        submit_label: "Save Review",
        filter_options: ["Needs Review", "Green CI", "Merged"],
        main_list_kind: ML::Checklist,
        main_list_title: "PR Gate Checklist",
        table_cols: [("title", "PR / Finding"), ("lines", "LOC"), ("done", "Approved")],
        cta_label: "Export Review Notes",
        voice_phrase: "log pull request review finding",
        device_capabilities: &[DF::FoldableDualPane, DF::WebGpuStudioGrid, DF::SecureEnclavePq, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
    ArchetypeSeed {
        id: "datadog_grafana_ops_hud",
        family: AF::IotHardwareDev,
        store_inspiration: "Datadog / Grafana On-Call HUD",
        default_title: "On-Call Ops & SLO HUD",
        tagline: "Error-budget burn rate, p99 latency snapshots, and offline incident runbook checklists.",
        default_palette: PP::BrutalistInk,
        default_font_pair: FP::TerminalMono,
        default_density: LD::Compact,
        default_radius: CR::Sharp,
        layout_template: LT::HardwareConsole,
        collection: "ops_incidents",
        hero_metric_label: "SLO Error Budget",
        hero_metric_key: "slo_budget_pct",
        hero_metric_unit: "%",
        secondary_metric_label: "Availability Target",
        secondary_goal: 99.9,
        primary_visual: PV::LineChart,
        primary_visual_title: "p99 Service Latency (ms)",
        x_field: "window",
        y_field: "p99_ms",
        quick_add_title: "Log Incident Checkpoint",
        input_label: "Service & Mitigation",
        input_field: "title",
        numeric_label: "p99 Latency (ms)",
        numeric_field: "p99_ms",
        submit_label: "Log Checkpoint",
        filter_options: ["SEV1", "SLO", "Postmortem"],
        main_list_kind: ML::Checklist,
        main_list_title: "Incident Triage Runbook",
        table_cols: [("title", "Service"), ("p99_ms", "p99 ms"), ("done", "Mitigated")],
        cta_label: "Export Postmortem CSV",
        voice_phrase: "log incident mitigation checkpoint",
        device_capabilities: &[DF::LiveActivityDynamicIsland, DF::WebGpuStudioGrid, DF::FoldableDualPane, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Drawdown,
    },
    ArchetypeSeed {
        id: "sqlite_json_table_inspector",
        family: AF::IotHardwareDev,
        store_inspiration: "TablePlus / SQLite Inspector",
        default_title: "Local Table Inspector",
        tagline: "Inspect local structured tables, schema field counts, and query timings strictly offline.",
        default_palette: PP::MidnightEmerald,
        default_font_pair: FP::TerminalMono,
        default_density: LD::Compact,
        default_radius: CR::Sharp,
        layout_template: LT::MasterDetailSplit,
        collection: "schema_tables",
        hero_metric_label: "Indexed Rows",
        hero_metric_key: "rows_indexed",
        hero_metric_unit: "rows",
        secondary_metric_label: "Index Coverage",
        secondary_goal: 100.0,
        primary_visual: PV::BarChart,
        primary_visual_title: "Row Count by Table",
        x_field: "table",
        y_field: "rows",
        quick_add_title: "Bookmark Local Query",
        input_label: "Table & Filter Spec",
        input_field: "title",
        numeric_label: "Row Count",
        numeric_field: "rows",
        submit_label: "Save Bookmark",
        filter_options: ["Tables", "Indexes", "JSON"],
        main_list_kind: ML::Table,
        main_list_title: "Local Schema Explorer",
        table_cols: [("title", "Table"), ("rows", "Rows"), ("done", "Indexed")],
        cta_label: "Export Snapshot CSV",
        voice_phrase: "bookmark local table inspection",
        device_capabilities: &[DF::WebGpuStudioGrid, DF::FoldableDualPane, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Flat,
    },
    ArchetypeSeed {
        id: "timezone_world_overlap_grid",
        family: AF::IotHardwareDev,
        store_inspiration: "World Time Buddy Grid",
        default_title: "Timezone Overlap Grid",
        tagline: "Distributed team golden-hour overlap finder across cities with offline DST rules.",
        default_palette: PP::CalmTimeline,
        default_font_pair: FP::SwissFinance,
        default_density: LD::Compact,
        default_radius: CR::Soft,
        layout_template: LT::DashboardGrid,
        collection: "team_zones",
        hero_metric_label: "Overlap Hours",
        hero_metric_key: "overlap_hrs",
        hero_metric_unit: "hrs",
        secondary_metric_label: "Target Window",
        secondary_goal: 4.0,
        primary_visual: PV::BarChart,
        primary_visual_title: "Workday Overlap by Hub",
        x_field: "city",
        y_field: "utc_offset",
        quick_add_title: "Pin Team Hub",
        input_label: "City & Team Lead",
        input_field: "title",
        numeric_label: "UTC Offset (hrs)",
        numeric_field: "utc_offset",
        submit_label: "Add Zone",
        filter_options: ["Americas", "EMEA", "APAC"],
        main_list_kind: ML::Table,
        main_list_title: "World Team Clocks",
        table_cols: [("title", "City / Team"), ("utc_offset", "UTC"), ("done", "Overlap")],
        cta_label: "Copy Overlap Window",
        voice_phrase: "add team city timezone",
        device_capabilities: &[DF::FoldableDualPane, DF::WebGpuStudioGrid, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Flat,
    },
    ArchetypeSeed {
        id: "local_llm_thermal_kv_hud",
        family: AF::IotHardwareDev,
        store_inspiration: "Selfware Local LLM Telemetry",
        default_title: "Local LLM Thermal & KV HUD",
        tagline: "Live on-device tok/s, GSQ-4bit KV compression savings, Jetsam headroom, and thermal guard.",
        default_palette: PP::OledFocus,
        default_font_pair: FP::TerminalMono,
        default_density: LD::Compact,
        default_radius: CR::Sharp,
        layout_template: LT::HardwareConsole,
        collection: "llm_benchmarks",
        hero_metric_label: "Decode Speed",
        hero_metric_key: "decode_tps",
        hero_metric_unit: "tok/s",
        secondary_metric_label: "KV Compression Saving",
        secondary_goal: 75.0,
        primary_visual: PV::LineChart,
        primary_visual_title: "Sustained tok/s vs Thermal State",
        x_field: "step",
        y_field: "tps",
        quick_add_title: "Log Benchmark Run",
        input_label: "Model & KV Precision",
        input_field: "title",
        numeric_label: "Speed (tok/s)",
        numeric_field: "tps",
        submit_label: "Record Run",
        filter_options: ["GSQ4", "TurboQ", "Thermal"],
        main_list_kind: ML::Table,
        main_list_title: "On-Device Inference Runs",
        table_cols: [("title", "Profile"), ("tps", "tok/s"), ("done", "Green")],
        cta_label: "Export Bench CSV",
        voice_phrase: "log local llm thermal benchmark",
        device_capabilities: &[DF::WebGpuStudioGrid, DF::LiveActivityDynamicIsland, DF::SecureEnclavePq, DF::StrongBoxKeystore, DF::LocalEncryptedSwzip],
        curve_polarity: CP::Rising,
    },
];

fn find_seed(archetype_id: &str) -> Option<&'static ArchetypeSeed> {
    let needle = archetype_id.trim().to_ascii_lowercase().replace('-', "_");
    ARCHETYPE_SEEDS.iter().find(|s| s.id == needle)
}

/// Resolve an exact or fuzzy archetype query (ID, title words, or store inspiration) into
/// one of the 100 canonical archetype snake_case IDs.
pub fn resolve_archetype_id_fuzzy(query: &str) -> Option<&'static str> {
    const STOP_WORDS: &[&str] = &[
        "app", "apps", "the", "for", "and", "with", "store", "2025", "2026", "local", "offline",
        "tool", "make", "build", "new",
    ];
    let clean = query.trim().to_ascii_lowercase();
    if clean.is_empty() {
        return None;
    }
    let snake = clean.replace(['-', ' '], "_");
    if let Some(s) = ARCHETYPE_SEEDS.iter().find(|s| s.id == snake) {
        return Some(s.id);
    }
    let tokens: Vec<&str> = clean
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| t.len() >= 3 && !STOP_WORDS.contains(t))
        .collect();
    if tokens.is_empty() {
        return None;
    }
    let mut best: Option<(&'static str, usize)> = None;
    for seed in ARCHETYPE_SEEDS {
        let hay = format!(
            "{} {} {} {} {}",
            seed.id,
            seed.family.as_str(),
            seed.store_inspiration.to_ascii_lowercase(),
            seed.default_title.to_ascii_lowercase(),
            seed.tagline.to_ascii_lowercase()
        );
        let hay_words: HashSet<&str> = hay
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|w| !w.is_empty())
            .collect();
        let score = tokens.iter().filter(|&&t| hay_words.contains(t)).count();
        if score > 0 && best.is_none_or(|(_, prev)| score > prev) {
            best = Some((seed.id, score));
        }
    }
    best.map(|(id, _)| id)
}

fn seed_to_spec(seed: &ArchetypeSeed, device_group: &str) -> AppArchetypeSpec {
    let mut fallback_behaviors = BTreeMap::new();
    for &feat in seed.device_capabilities {
        fallback_behaviors.insert(
            feat.as_str().to_string(),
            feat.default_fallback().to_string(),
        );
    }
    let style = StyleGenome::from_defaults(
        seed.default_palette,
        seed.default_font_pair,
        seed.default_density,
        seed.default_radius,
    );
    let cap_report = resolve_device_capabilities(device_group, seed.device_capabilities);
    let curated_next_steps = compute_contextual_one_click_suggestions(
        seed.id,
        seed.default_title,
        &style,
        None,
        &cap_report,
        0,
    );
    AppArchetypeSpec {
        id: seed.id.to_string(),
        family: seed.family,
        store_inspiration: seed.store_inspiration.to_string(),
        default_title: seed.default_title.to_string(),
        tagline: seed.tagline.to_string(),
        default_palette: seed.default_palette,
        default_font_pair: seed.default_font_pair,
        default_density: seed.default_density,
        default_surface_material: SurfaceMaterial::default_for_palette(seed.default_palette),
        semantic_slots: SemanticSlotsSpec {
            hero_kpi: format!(
                "{} ({})",
                SemanticSlotName::HeroKpi.node_id(),
                seed.hero_metric_label
            ),
            primary_chart: format!(
                "{} ({})",
                SemanticSlotName::PrimaryChart.node_id(),
                seed.primary_visual_title
            ),
            quick_add: format!(
                "{} ({})",
                SemanticSlotName::QuickAdd.node_id(),
                seed.quick_add_title
            ),
            filter_bar: format!(
                "{} ({})",
                SemanticSlotName::FilterBar.node_id(),
                seed.filter_options.join(" | ")
            ),
            main_list: format!(
                "{} ({})",
                SemanticSlotName::MainList.node_id(),
                seed.main_list_title
            ),
            bottom_cta: format!(
                "{} ({})",
                SemanticSlotName::BottomCta.node_id(),
                seed.cta_label
            ),
            device_hud: format!(
                "{} (Honest Device Capability HUD)",
                SemanticSlotName::DeviceHud.node_id()
            ),
        },
        device_capabilities: seed.device_capabilities.to_vec(),
        fallback_behaviors,
        curated_next_steps,
    }
}

/// List all 100 canonical [`AppArchetypeSpec`] entries (or filter to one [`ArchetypeFamily`]).
pub fn list_app_archetype_specs(family_filter: Option<ArchetypeFamily>) -> Vec<AppArchetypeSpec> {
    ARCHETYPE_SEEDS
        .iter()
        .filter(|s| family_filter.is_none_or(|f| s.family == f))
        .map(|s| seed_to_spec(s, "dg1_iphone_pro_metal"))
        .collect()
}

/// Look up a single canonical [`AppArchetypeSpec`] by exact `archetype_id`.
pub fn get_app_archetype_spec(archetype_id: &str) -> Option<AppArchetypeSpec> {
    find_seed(archetype_id).map(|s| seed_to_spec(s, "dg1_iphone_pro_metal"))
}

// ============================================================================
// 6. Contextual 1-Click JEPA Next-Step Suggestion Engine (< 2 ms, Zero LLM)
// ============================================================================

fn tree_has_widget_kind(node: &UiNode, kind: &str) -> bool {
    let matches_self = match (kind, node) {
        ("timer", UiNode::Timer { .. }) => true,
        ("chart", UiNode::LineChart { .. } | UiNode::BarChart { .. }) => true,
        ("checklist", UiNode::Checklist { .. }) => true,
        ("progress", UiNode::ProgressBar { .. }) => true,
        ("scanner", UiNode::Card { id, .. }) => id.contains("scanner"),
        ("export_csv", UiNode::Card { id, .. }) => id.contains("export_csv"),
        (
            "grid_2col",
            UiNode::Grid {
                columns: Some(c), ..
            },
        ) => c.compact >= 2,
        _ => false,
    };
    if matches_self {
        return true;
    }
    match node {
        UiNode::VStack { children, .. }
        | UiNode::HStack { children, .. }
        | UiNode::Grid { children, .. }
        | UiNode::Card { children, .. }
        | UiNode::Form { children, .. } => children.iter().any(|c| tree_has_widget_kind(c, kind)),
        UiNode::List { item_template, .. } => tree_has_widget_kind(item_template, kind),
        UiNode::TabGroup { tabs, .. } => {
            tabs.iter().any(|t| tree_has_widget_kind(&t.content, kind))
        }
        _ => false,
    }
}

/// Compute 4 orthogonal, directly executable [`OneClickNextStepSuggestion`] chips (`1..=4`)
/// tailored to the current bundle AST, [`StyleGenome`], and target [`DeviceCapabilityReport`].
///
/// Guarantees:
/// - Always emits exactly 4 chips with `index = 1, 2, 3, 4` and orthogonal categories:
///   `aesthetic`, `add_object`, `device_feature`, `share_lock`.
/// - Inspects current palette, font pair, existing widgets, and active vs degraded hardware so
///   chained 1-click taps evolve smoothly without proposing already-applied state.
pub fn compute_contextual_one_click_suggestions(
    archetype_id: &str,
    title: &str,
    style: &StyleGenome,
    bundle: Option<&MicroAppBundle>,
    device_report: &DeviceCapabilityReport,
    hop_index: usize,
) -> Vec<OneClickNextStepSuggestion> {
    let dg = &device_report.device_group;

    // 1. Aesthetic chip — always suggests a genuinely different palette/contrast/typography upgrade.
    let (aes_id, aes_label, aes_sub, aes_args) = if !style.wcag_aaa
        && style.palette != PalettePreset::WarmPaper
        && hop_index.is_multiple_of(3)
    {
        (
            "chip_1_aesthetic_warm_paper",
            "Warm Paper Look",
            "Shift surfaces to warm paper OKLCH tokens with >= 4.5:1 ink contrast.",
            json!({
                "target": "global",
                "color_tune": "warm_paper",
                "font_pair": if style.font_pair == FontPairGenome::EditorialSerif { "system_clean" } else { "editorial_serif" },
                "device_group": dg
            }),
        )
    } else if !style.oled_black && hop_index % 3 == 1 {
        (
            "chip_1_aesthetic_oled_focus",
            "OLED Focus Contrast",
            "Switch to pure #000000 OLED canvas with high-clarity OKLCH accent.",
            json!({
                "target": "global",
                "color_tune": "oled_black",
                "density": "cozy",
                "device_group": dg
            }),
        )
    } else if !style.wcag_aaa {
        (
            "chip_1_aesthetic_wcag_aaa",
            "Boost AAA Contrast",
            "Lock WCAG 2.1 AAA (>= 7.0:1) legibility and hyperlegible typography.",
            json!({
                "target": "global",
                "color_tune": "contrast_aaa",
                "font_pair": "high_legibility",
                "density": "relaxed_a11y",
                "device_group": dg
            }),
        )
    } else {
        (
            "chip_1_aesthetic_warmer_tune",
            "Warm Up Accent",
            "Rotate OKLCH accent hue warmer while preserving AAA contrast floor.",
            json!({
                "target": "global",
                "color_tune": "warmer",
                "radius": if style.radius == CornerRadiusPreset::PillSoft { "soft" } else { "pill_soft" },
                "device_group": dg
            }),
        )
    };

    // 2. Add Object chip — inspects live `ui_tree` so we propose a genuinely new useful object!
    let has_timer = bundle.is_some_and(|b| tree_has_widget_kind(&b.ui_tree, "timer"));
    let has_chart = bundle.is_some_and(|b| tree_has_widget_kind(&b.ui_tree, "chart"));
    let has_checklist = bundle.is_some_and(|b| tree_has_widget_kind(&b.ui_tree, "checklist"));
    let has_2col = bundle.is_some_and(|b| tree_has_widget_kind(&b.ui_tree, "grid_2col"));

    let (obj_id, obj_label, obj_sub, obj_args) = if !has_timer {
        (
            "chip_2_add_object_timer",
            "Add Focus Timer",
            "Insert a tactile countdown timer card with local completion speech.",
            json!({
                "target": "slot:primary_chart",
                "object_action": "add_timer",
                "new_label": format!("{title} Timer"),
                "device_group": dg
            }),
        )
    } else if !has_chart {
        (
            "chip_2_add_object_chart",
            "Add Trend Chart",
            "Insert a local 120 Hz bar chart card tracking recent records.",
            json!({
                "target": "slot:primary_chart",
                "object_action": "add_chart",
                "new_label": format!("{title} Trend"),
                "device_group": dg
            }),
        )
    } else if !has_checklist {
        (
            "chip_2_add_object_checklist",
            "Add Checklist Card",
            "Insert an interactive toggleable checklist wired to encrypted vault storage.",
            json!({
                "target": "slot:main_list",
                "object_action": "add_checklist",
                "new_label": "Quick Action Checklist",
                "device_group": dg
            }),
        )
    } else if !has_2col {
        (
            "chip_2_add_object_grid_2col",
            "2-Column KPI Grid",
            "Arrange hero KPI metrics into a responsive 2-column grid (a11y safe).",
            json!({
                "target": "slot:hero_kpi",
                "object_action": "set_columns_2",
                "device_group": dg
            }),
        )
    } else {
        (
            "chip_2_add_object_metric",
            "Add Summary Metric",
            "Insert an extra computed KPI readout card above your main list.",
            json!({
                "target": "slot:hero_kpi",
                "object_action": "add_metric",
                "new_label": "Weekly Streak KPI",
                "device_group": dg
            }),
        )
    };

    // 3. Device Feature chip — strictly HONEST to the target `device_group`'s active hardware!
    let has_scanner = bundle.is_some_and(|b| tree_has_widget_kind(&b.ui_tree, "scanner"));
    let active_ocr = device_group_supports_feature(dg, DF::AppleVisionOcr)
        || device_group_supports_feature(dg, DF::MlKitBarcodeOcr);
    let active_mat_you = device_group_supports_feature(dg, DF::MaterialYouDynamicColor);
    let active_webgpu = device_group_supports_feature(dg, DF::WebGpuStudioGrid);
    let active_di = device_group_supports_feature(dg, DF::LiveActivityDynamicIsland);

    let (dev_id, dev_label, dev_sub, dev_tag, dev_args) = if active_ocr && !has_scanner {
        let tag = if device_group_supports_feature(dg, DF::AppleVisionOcr) {
            DF::AppleVisionOcr.as_str()
        } else {
            DF::MlKitBarcodeOcr.as_str()
        };
        (
            "chip_3_device_ocr_scanner",
            "Add Local OCR Scanner",
            "Bind strictly on-device optical OCR/barcode capture with 0 B cloud upload.",
            Some(tag.to_string()),
            json!({
                "target": "slot:device_hud",
                "object_action": "add_scanner",
                "new_label": "On-Device OCR Scanner",
                "device_group": dg
            }),
        )
    } else if active_mat_you && style.palette != PalettePreset::MaterialYouSeed {
        (
            "chip_3_device_material_you",
            "Sync Material You Tint",
            "Adapt OKLCH accent harmony to Android Material You dynamic wallpaper seed.",
            Some(DF::MaterialYouDynamicColor.as_str().to_string()),
            json!({
                "target": "global",
                "color_tune": "material_you_sync",
                "device_group": dg
            }),
        )
    } else if active_webgpu {
        (
            "chip_3_device_webgpu_grid",
            "WebGPU Studio Columns",
            "Expand layout for 128 MiB WebGPU wide desktop studio canvas.",
            Some(DF::WebGpuStudioGrid.as_str().to_string()),
            json!({
                "target": "slot:hero_kpi",
                "object_action": if has_2col { "resize_wide" } else { "set_columns_2" },
                "device_group": dg
            }),
        )
    } else if active_di {
        (
            "chip_3_device_dynamic_island",
            "Pin Live Activity Top",
            "Promote primary visual & timer slot to top for Dynamic Island glanceability.",
            Some(DF::LiveActivityDynamicIsland.as_str().to_string()),
            json!({
                "target": "slot:primary_chart",
                "object_action": "move_top",
                "device_group": dg
            }),
        )
    } else {
        (
            "chip_3_device_local_capture",
            "Add Offline Quick Capture",
            "Add a hardware-independent local entry card (honest fallback for this device).",
            Some(DF::LocalEncryptedSwzip.as_str().to_string()),
            json!({
                "target": "slot:device_hud",
                "object_action": "add_scanner",
                "new_label": "Offline Quick Capture",
                "device_group": dg
            }),
        )
    };

    // 4. Share / Lock chip — local CSV export, encrypted .swzip hardening, or relaxed a11y lock.
    let has_export_card = bundle.is_some_and(|b| tree_has_widget_kind(&b.ui_tree, "export_csv"));
    let (sh_id, sh_label, sh_sub, sh_tag, sh_args) = if !has_export_card {
        (
            "chip_4_share_export_csv",
            "Add 1-Tap CSV Export",
            "Add a dedicated local-only CSV export card sealed with 0 B cloud egress.",
            Some(DF::LocalEncryptedSwzip.as_str().to_string()),
            json!({
                "target": "slot:bottom_cta",
                "object_action": "add_export_csv",
                "new_label": format!("Export {archetype_id} CSV"),
                "device_group": dg
            }),
        )
    } else if style.density != LayoutDensity::RelaxedA11y {
        (
            "chip_4_lock_a11y_spacing",
            "Harden A11y Spacing",
            "Switch to relaxed accessibility spacing and WCAG AAA contrast protection.",
            Some(DF::LocalEncryptedSwzip.as_str().to_string()),
            json!({
                "target": "global",
                "density": "relaxed_a11y",
                "color_tune": "contrast_aaa",
                "device_group": dg
            }),
        )
    } else {
        (
            "chip_4_share_promote_hud",
            "Pin Privacy HUD Top",
            "Promote device privacy & capability status card to the top of the canvas.",
            Some(DF::LocalEncryptedSwzip.as_str().to_string()),
            json!({
                "target": "slot:device_hud",
                "object_action": "move_top",
                "device_group": dg
            }),
        )
    };

    vec![
        OneClickNextStepSuggestion {
            index: 1,
            id: aes_id.to_string(),
            label: aes_label.to_string(),
            subtitle: aes_sub.to_string(),
            category: "aesthetic".to_string(),
            device_feature_tag: None,
            tool_name: "sculpt_ui_surface".to_string(),
            tool_args: aes_args,
        },
        OneClickNextStepSuggestion {
            index: 2,
            id: obj_id.to_string(),
            label: obj_label.to_string(),
            subtitle: obj_sub.to_string(),
            category: "add_object".to_string(),
            device_feature_tag: None,
            tool_name: "sculpt_ui_surface".to_string(),
            tool_args: obj_args,
        },
        OneClickNextStepSuggestion {
            index: 3,
            id: dev_id.to_string(),
            label: dev_label.to_string(),
            subtitle: dev_sub.to_string(),
            category: "device_feature".to_string(),
            device_feature_tag: dev_tag,
            tool_name: "sculpt_ui_surface".to_string(),
            tool_args: dev_args,
        },
        OneClickNextStepSuggestion {
            index: 4,
            id: sh_id.to_string(),
            label: sh_label.to_string(),
            subtitle: sh_sub.to_string(),
            category: "share_lock".to_string(),
            device_feature_tag: sh_tag,
            tool_name: "sculpt_ui_surface".to_string(),
            tool_args: sh_args,
        },
    ]
}

// ============================================================================
// 7. Archetype Bundle Builder (`recall_app_archetype_bundle`)
// ============================================================================

/// Parameters for instantiating any of the 100 canonical archetypes via `recall_app_archetype`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RecallArchetypeRequest {
    /// Canonical snake_case archetype ID (or fuzzy prompt/name resolved against the 100-app catalog).
    #[serde(alias = "id", alias = "app_id", alias = "archetype")]
    pub archetype_id: String,
    /// Optional custom user title overriding `default_title`.
    #[serde(default)]
    pub custom_title: Option<String>,
    /// Optional palette preset override (`"midnight_emerald"`, `"warm_paper"`, etc.).
    #[serde(default)]
    pub palette: Option<String>,
    /// Optional initial `color_tune` delta applied on recall (`"warmer"`, `"#0F766E"`, etc.).
    #[serde(default)]
    pub color_tune: Option<String>,
    /// Optional typography genome override.
    #[serde(default)]
    pub font_pair: Option<String>,
    /// Optional layout density override (`"compact"`, `"cozy"`, `"relaxed_a11y"`).
    #[serde(default)]
    pub density: Option<String>,
    /// Optional corner radius override (`"sharp"`, `"soft"`, `"pill_soft"`).
    #[serde(default)]
    pub radius: Option<String>,
    /// Optional orthogonal surface material finish override (`"matte_flat"`, `"frosted_glass"`,
    /// `"hairline_grid"`, `"tactile_hardware"`, `"paper_grain"`, `"eink_flat"`).
    #[serde(default, alias = "material")]
    pub surface_material: Option<String>,
    /// Target device group ID for honest hardware feature binding (defaults to `"dg1_iphone_pro_metal"`).
    #[serde(default)]
    pub device_group: Option<String>,
    /// Optional KV precision string recorded on the generated bundle (defaults to `"GsqQ4_0"`).
    #[serde(default)]
    pub kv_precision: Option<String>,
}

/// Complete typed receipt emitted by [`recall_app_archetype_bundle`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppArchetypeReceipt {
    /// Canonical archetype identifier.
    pub archetype_id: String,
    /// Owning archetype family.
    pub family: ArchetypeFamily,
    /// Store inspiration label.
    pub store_inspiration: String,
    /// Stage 1–3 validated declarative [`MicroAppBundle`].
    pub bundle: MicroAppBundle,
    /// Active mutable [`StyleGenome`].
    pub style_genome: StyleGenome,
    /// Closed-loop OKLCH + WCAG 2.1 verified [`ResolvedThemeTokens`].
    pub resolved_theme: ResolvedThemeTokens,
    /// Honest target-device capability activation & degradation summary.
    pub device_capabilities: DeviceCapabilityReport,
    /// 4 directly executable 1-click contextual JEPA next-step suggestions (`index 1..=4`).
    pub next_step_suggestions: Vec<OneClickNextStepSuggestion>,
}

/// Deterministically instantiate any of the 100 canonical micro-app archetypes into a full
/// Stage 1–3 valid [`MicroAppBundle`] with honest device-capability binding, solved OKLCH
/// theme tokens, and 4 directly executable 1-click next-step suggestions.
pub fn recall_app_archetype_bundle(
    req: &RecallArchetypeRequest,
) -> Result<AppArchetypeReceipt, AppArchetypeError> {
    let seed = find_seed(&req.archetype_id).ok_or_else(|| AppArchetypeError::UnknownArchetype {
        archetype_id: req.archetype_id.clone(),
    })?;

    let palette = match req.palette.as_deref() {
        Some(raw) if !raw.trim().is_empty() => {
            PalettePreset::parse(raw).ok_or_else(|| AppArchetypeError::UnknownPalette {
                palette: raw.to_string(),
            })?
        }
        _ => seed.default_palette,
    };
    let font_pair = match req.font_pair.as_deref() {
        Some(raw) if !raw.trim().is_empty() => {
            FontPairGenome::parse(raw).ok_or_else(|| AppArchetypeError::UnknownFontPair {
                font_pair: raw.to_string(),
            })?
        }
        _ => seed.default_font_pair,
    };
    let density = match req.density.as_deref() {
        Some(raw) if !raw.trim().is_empty() => {
            LayoutDensity::parse(raw).ok_or_else(|| AppArchetypeError::UnknownDensity {
                density: raw.to_string(),
            })?
        }
        _ => seed.default_density,
    };
    let radius = match req.radius.as_deref() {
        Some(raw) if !raw.trim().is_empty() => {
            CornerRadiusPreset::parse(raw).ok_or_else(|| AppArchetypeError::UnknownRadius {
                radius: raw.to_string(),
            })?
        }
        _ => seed.default_radius,
    };
    let surface_material = match req.surface_material.as_deref() {
        Some(raw) if !raw.trim().is_empty() => {
            Some(SurfaceMaterial::parse(raw).ok_or_else(|| {
                AppArchetypeError::UnknownSurfaceMaterial {
                    surface_material: raw.to_string(),
                }
            })?)
        }
        _ => None,
    };

    let mut style = StyleGenome::from_defaults(palette, font_pair, density, radius);
    style.surface_material = surface_material;
    if let Some(tune_raw) = req.color_tune.as_deref().filter(|s| !s.trim().is_empty()) {
        let op = ColorTuneOp::parse(tune_raw)?;
        style.apply_color_tune(&op);
    }

    let device_group = req
        .device_group
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("dg1_iphone_pro_metal");
    let device_capabilities = resolve_device_capabilities(device_group, seed.device_capabilities);
    let resolved_theme = style.resolve_theme_tokens();

    let title = req
        .custom_title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(seed.default_title)
        .to_string();

    let kv_precision = req
        .kv_precision
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("GsqQ4_0")
        .to_string();

    let spacing = style.density.stack_spacing();
    let accent_hex = resolved_theme.accent_hex.clone();

    // Build honest device HUD copy reflecting active vs degraded capabilities.
    let active_list = if device_capabilities.active_features.is_empty() {
        "Local offline storage only".to_string()
    } else {
        device_capabilities
            .active_features
            .iter()
            .map(|f| f.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let degraded_list = if device_capabilities.degraded_features.is_empty() {
        "None (full native support)".to_string()
    } else {
        device_capabilities
            .degraded_features
            .iter()
            .map(|f| f.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };

    let supports_stt = device_group_supports_feature(device_group, DF::OfflineSttVoice);

    // Primary visual widget tailored to the archetype.
    let primary_visual_node = match seed.primary_visual {
        PV::LineChart => UiNode::LineChart {
            id: "vis_primary_line".to_string(),
            title: seed.primary_visual_title.to_string(),
            series_key: seed.collection.to_string(),
            x_field: seed.x_field.to_string(),
            y_field: seed.y_field.to_string(),
            max_points: Some(14),
        },
        PV::BarChart => UiNode::BarChart {
            id: "vis_primary_bar".to_string(),
            title: seed.primary_visual_title.to_string(),
            collection: seed.collection.to_string(),
            x_field: seed.x_field.to_string(),
            y_field: seed.y_field.to_string(),
            max_bars: 12,
        },
        PV::ProgressBar => UiNode::ProgressBar {
            id: "vis_primary_progress".to_string(),
            label: seed.primary_visual_title.to_string(),
            value_key: seed.hero_metric_key.to_string(),
            goal: seed.secondary_goal.max(1.0),
            unit: Some(seed.hero_metric_unit.to_string()),
            accent_hex: Some(accent_hex.clone()),
        },
        PV::Timer => UiNode::Timer {
            id: "vis_primary_timer".to_string(),
            label: seed.primary_visual_title.to_string(),
            duration_seconds: 1_500,
            on_complete_action_id: Some("act_speak_status".to_string()),
        },
    };

    // Main list widget tailored to the archetype.
    let main_list_node = match seed.main_list_kind {
        ML::Checklist => UiNode::Checklist {
            id: "list_primary_checklist".to_string(),
            title: seed.main_list_title.to_string(),
            collection: seed.collection.to_string(),
            label_field: seed.input_field.to_string(),
            checked_field: "done".to_string(),
            toggle_action_id: "act_toggle_done".to_string(),
            add_action_id: Some("act_append_entry".to_string()),
        },
        ML::Table => UiNode::Table {
            id: "list_primary_table".to_string(),
            title: Some(seed.main_list_title.to_string()),
            collection_key: seed.collection.to_string(),
            columns: seed
                .table_cols
                .iter()
                .map(|(k, l)| TableColumn {
                    key: (*k).to_string(),
                    label: (*l).to_string(),
                })
                .collect(),
        },
        ML::List => UiNode::List {
            id: "list_primary_stream".to_string(),
            title: Some(seed.main_list_title.to_string()),
            collection_key: seed.collection.to_string(),
            item_template: Box::new(UiNode::Text {
                id: "list_item_tpl".to_string(),
                content: format!("{{{{{}}}}}", seed.input_field),
                style: Some("body".to_string()),
            }),
        },
    };

    // Honest device HUD interactive control: VoicePromptButton only when STT is active!
    let device_hud_action_widget = if supports_stt {
        UiNode::VoicePromptButton {
            id: "btn_device_voice".to_string(),
            label: "Voice Quick Log".to_string(),
            prompt_hint: Some(seed.voice_phrase.to_string()),
            action_id: "act_append_entry".to_string(),
        }
    } else {
        UiNode::Button {
            id: "btn_device_manual".to_string(),
            label: "Local Summary Readout".to_string(),
            action_id: "act_compute_summary".to_string(),
            style: Some("secondary".to_string()),
        }
    };

    let device_hud_trigger_btn_id = if supports_stt {
        "btn_device_voice"
    } else {
        "btn_device_manual"
    };
    let device_hud_trigger_action_id = if supports_stt {
        "act_append_entry"
    } else {
        "act_compute_summary"
    };

    let root_children = vec![
        // 1. hero_kpi
        UiNode::Card {
            id: SemanticSlotName::HeroKpi.node_id().to_string(),
            title: format!("{title} Overview"),
            subtitle: Some(seed.tagline.to_string()),
            children: vec![UiNode::Grid {
                id: "grid_hero_kpi".to_string(),
                columns: Some(ResponsiveColumns {
                    compact: 1,
                    flagship: 2,
                    foldable: 3,
                    tablet: 4,
                }),
                min_item_width: Some(140.0),
                spacing: Some(f32::from(spacing)),
                spans: None,
                children: vec![
                    UiNode::Metric {
                        id: "metric_hero_primary".to_string(),
                        label: seed.hero_metric_label.to_string(),
                        value_key: seed.hero_metric_key.to_string(),
                        unit: Some(seed.hero_metric_unit.to_string()),
                        trend_key: Some("trend_7d".to_string()),
                    },
                    UiNode::ProgressBar {
                        id: "progress_hero_goal".to_string(),
                        label: seed.secondary_metric_label.to_string(),
                        value_key: seed.hero_metric_key.to_string(),
                        goal: seed.secondary_goal.max(1.0),
                        unit: Some(seed.hero_metric_unit.to_string()),
                        accent_hex: Some(accent_hex.clone()),
                    },
                ],
            }],
        },
        // 2. primary_chart
        UiNode::Card {
            id: SemanticSlotName::PrimaryChart.node_id().to_string(),
            title: seed.primary_visual_title.to_string(),
            subtitle: Some(format!("Inspired by {}", seed.store_inspiration)),
            children: vec![primary_visual_node],
        },
        // 3. quick_add
        UiNode::Card {
            id: SemanticSlotName::QuickAdd.node_id().to_string(),
            title: seed.quick_add_title.to_string(),
            subtitle: Some("Encrypted local vault entry (0 B cloud egress)".to_string()),
            children: vec![UiNode::Form {
                id: "form_quick_add".to_string(),
                title: Some(seed.quick_add_title.to_string()),
                submit_action_id: "act_append_entry".to_string(),
                children: vec![
                    UiNode::TextInput {
                        id: "input_primary_text".to_string(),
                        field_key: seed.input_field.to_string(),
                        label: seed.input_label.to_string(),
                        placeholder: Some(format!("Enter {}", seed.input_label)),
                        multiline: false,
                    },
                    UiNode::NumberInput {
                        id: "input_primary_num".to_string(),
                        field: seed.numeric_field.to_string(),
                        label: seed.numeric_label.to_string(),
                        placeholder: Some("0".to_string()),
                        min: Some(-10_000.0),
                        max: Some(1_000_000.0),
                        step: Some(1.0),
                        unit: Some(seed.hero_metric_unit.to_string()),
                    },
                    UiNode::Button {
                        id: "btn_quick_add_submit".to_string(),
                        label: seed.submit_label.to_string(),
                        action_id: "act_append_entry".to_string(),
                        style: Some("primary".to_string()),
                    },
                ],
            }],
        },
        // 4. filter_bar
        UiNode::Card {
            id: SemanticSlotName::FilterBar.node_id().to_string(),
            title: "Filter & Search".to_string(),
            subtitle: None,
            children: vec![
                UiNode::SearchBar {
                    id: "search_primary".to_string(),
                    placeholder: format!("Search {}...", seed.main_list_title),
                    target_collection: seed.collection.to_string(),
                    filter_fields: vec![seed.input_field.to_string()],
                },
                UiNode::SegmentedControl {
                    id: "seg_primary_filter".to_string(),
                    label: "View Filter".to_string(),
                    field: "active_filter".to_string(),
                    options: seed
                        .filter_options
                        .iter()
                        .map(|o| (*o).to_string())
                        .collect(),
                    selected: Some(seed.filter_options[0].to_string()),
                    action_id: Some("act_set_filter".to_string()),
                },
            ],
        },
        // 5. main_list
        UiNode::Card {
            id: SemanticSlotName::MainList.node_id().to_string(),
            title: seed.main_list_title.to_string(),
            subtitle: Some("Strictly local AES-256-GCM records".to_string()),
            children: vec![main_list_node],
        },
        // 6. device_hud
        UiNode::Card {
            id: SemanticSlotName::DeviceHud.node_id().to_string(),
            title: format!("Device Capabilities ({})", device_capabilities.device_group),
            subtitle: Some("Honest hardware & fallback bindings".to_string()),
            children: vec![
                UiNode::Text {
                    id: "txt_device_active".to_string(),
                    content: format!("Active: {active_list}"),
                    style: Some("caption".to_string()),
                },
                UiNode::Text {
                    id: "txt_device_degraded".to_string(),
                    content: format!("Fallbacks: {degraded_list}"),
                    style: Some("caption".to_string()),
                },
                device_hud_action_widget,
            ],
        },
        // 7. bottom_cta
        UiNode::HStack {
            id: SemanticSlotName::BottomCta.node_id().to_string(),
            spacing: Some(spacing.max(12)),
            wrap_on_compact: Some(true),
            children: vec![
                UiNode::Button {
                    id: "btn_bottom_primary".to_string(),
                    label: seed.cta_label.to_string(),
                    action_id: "act_compute_summary".to_string(),
                    style: Some("primary".to_string()),
                },
                UiNode::Button {
                    id: "btn_bottom_export_csv".to_string(),
                    label: "Export Local CSV".to_string(),
                    action_id: "act_export_csv".to_string(),
                    style: Some("secondary".to_string()),
                },
            ],
        },
    ];

    let ambient_points = match seed.curve_polarity {
        CP::Rising => vec![0.22, 0.30, 0.44, 0.52, 0.68, 0.77, 0.86],
        CP::Flat => vec![0.48, 0.51, 0.49, 0.52, 0.50, 0.51, 0.50],
        CP::Drawdown => vec![0.84, 0.76, 0.68, 0.58, 0.45, 0.38, 0.29],
        CP::Volatile => vec![0.25, 0.78, 0.32, 0.86, 0.40, 0.74, 0.55],
    };

    let bundle = MicroAppBundle {
        id: seed.id.to_string(),
        title: title.clone(),
        version: 1,
        description: seed.tagline.to_string(),
        accent_hex: Some(accent_hex),
        layout_template: Some(seed.layout_template),
        ambient_curve: Some(AmbientCurveBackdrop {
            normalized_points: ambient_points,
            polarity: seed.curve_polarity,
            intensity: 0.10,
            observed_subject: Some(seed.hero_metric_key.to_string()),
            window_label: Some("7d".to_string()),
        }),
        swl_workflow: SwlMobileWorkflow {
            name: format!("{}_wf", seed.id),
            triggers: vec![
                SwlTrigger::ButtonTap {
                    button_id: "btn_quick_add_submit".to_string(),
                    action_id: "act_append_entry".to_string(),
                },
                SwlTrigger::ButtonTap {
                    button_id: "btn_bottom_primary".to_string(),
                    action_id: "act_compute_summary".to_string(),
                },
                SwlTrigger::ButtonTap {
                    button_id: "btn_bottom_export_csv".to_string(),
                    action_id: "act_export_csv".to_string(),
                },
                SwlTrigger::ButtonTap {
                    button_id: device_hud_trigger_btn_id.to_string(),
                    action_id: device_hud_trigger_action_id.to_string(),
                },
                SwlTrigger::VoicePhrase {
                    phrase: seed.voice_phrase.to_string(),
                    action_id: "act_append_entry".to_string(),
                },
            ],
            actions: vec![
                SwlAction::AppendRecord {
                    id: "act_append_entry".to_string(),
                    collection: seed.collection.to_string(),
                    fields: vec![
                        seed.input_field.to_string(),
                        seed.numeric_field.to_string(),
                        "done".to_string(),
                    ],
                },
                SwlAction::ToggleRecordField {
                    id: "act_toggle_done".to_string(),
                    collection: seed.collection.to_string(),
                    key_field: seed.input_field.to_string(),
                    field: "done".to_string(),
                },
                SwlAction::ComputeSummary {
                    id: "act_compute_summary".to_string(),
                    source_collection: seed.collection.to_string(),
                    target_metric: seed.hero_metric_key.to_string(),
                    operation: SummaryOp::Count,
                },
                SwlAction::SetStateValue {
                    id: "act_set_filter".to_string(),
                    key: "active_filter".to_string(),
                    value_field: "active_filter".to_string(),
                },
                SwlAction::SpeakText {
                    id: "act_speak_status".to_string(),
                    template: format!("{title} local session complete."),
                },
                SwlAction::ExportLocalFile {
                    id: "act_export_csv".to_string(),
                    collection: seed.collection.to_string(),
                    format: ExportFormat::Csv,
                },
            ],
            guardrails: vec![
                GuardrailRule {
                    id: "gr_airgap".to_string(),
                    description: "Enforce zero network egress in SovereignDeviceOnly mode."
                        .to_string(),
                    check: GuardrailCheck::ForbidNetworkEgress,
                },
                GuardrailRule {
                    id: "gr_local_only".to_string(),
                    description: "Keep all records inside local AES-256-GCM encrypted storage."
                        .to_string(),
                    check: GuardrailCheck::RequireLocalStorageOnly,
                },
                GuardrailRule {
                    id: "gr_max_records".to_string(),
                    description: "Bound local collection size to preserve mobile RAM headroom."
                        .to_string(),
                    check: GuardrailCheck::MaxRecordsPerCollection {
                        collection: seed.collection.to_string(),
                        max_records: 5_000,
                    },
                },
            ],
        },
        ui_tree: UiNode::VStack {
            id: "root".to_string(),
            spacing: Some(spacing),
            children: root_children,
        },
        created_by_model: "selfware-archetype-catalog-v1".to_string(),
        kv_precision,
    };

    validate_micro_app_bundle(&bundle, PrivacyMode::SovereignDeviceOnly)?;

    let next_step_suggestions = compute_contextual_one_click_suggestions(
        seed.id,
        &title,
        &style,
        Some(&bundle),
        &device_capabilities,
        0,
    );

    Ok(AppArchetypeReceipt {
        archetype_id: seed.id.to_string(),
        family: seed.family,
        store_inspiration: seed.store_inspiration.to_string(),
        bundle,
        style_genome: style,
        resolved_theme,
        device_capabilities,
        next_step_suggestions,
    })
}

// ============================================================================
// 8. Live Semantic Object Sculptor (`sculpt_ui_surface_on_bundle` & `apply_one_click_suggestion`)
// ============================================================================

/// Semantic target selector for `sculpt_ui_surface`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiSculptTarget {
    /// Apply to the entire bundle / root surface.
    Global,
    /// Apply to the user's currently selected slot (`selected_slot`).
    Selected,
    /// Target a named semantic slot (`slot:<name>`).
    Slot(String),
    /// Target the first matching widget of a given `UiNode` type (`type:<kind>`).
    Type(String),
}

impl UiSculptTarget {
    /// Parse a target string (`"global"`, `"selected"`, `"slot:<name>"`, `"type:<kind>"`).
    pub fn parse(raw: Option<&str>) -> Self {
        let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
            return Self::Global;
        };
        let lower = s.to_ascii_lowercase();
        if lower == "global" || lower == "root" || lower == "app" {
            Self::Global
        } else if lower == "selected" || lower == "selection" || lower == "current" {
            Self::Selected
        } else if let Some(rest) = lower.strip_prefix("slot:") {
            Self::Slot(rest.trim().to_string())
        } else if let Some(rest) = lower.strip_prefix("type:") {
            Self::Type(rest.trim().to_string())
        } else {
            Self::Slot(lower)
        }
    }
}

/// Complete closed set of 22 deterministic semantic object actions supported by `sculpt_ui_surface`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiObjectAction {
    /// Move targeted slot to index 0 (top of screen).
    MoveTop,
    /// Move targeted slot to the bottom of the screen.
    MoveBottom,
    /// Move targeted slot immediately before `relative_to_slot` (or one slot higher).
    MoveBefore,
    /// Move targeted slot immediately after `relative_to_slot` (or one slot lower).
    MoveAfter,
    /// Expand targeted grid/card layout to wide single-column phone presentation.
    ResizeWide,
    /// Tighten targeted grid/card layout to compact 2-column presentation.
    ResizeCompact,
    /// Configure target responsive `Grid` to 2 columns on compact/flagship (`<= 2` ceiling).
    SetColumns2,
    /// Configure target responsive `Grid` to 1 column on compact/flagship.
    SetColumns1,
    /// Swap targeted slot's primary content to a local 120 Hz chart (`LineChart`/`BarChart`).
    SwapToChart,
    /// Swap targeted slot's primary content to a goal `ProgressBar`.
    SwapToProgress,
    /// Swap targeted slot's primary content to a responsive multi-metric `Grid`.
    SwapToGrid,
    /// Swap targeted slot's primary content to an interactive `Checklist`.
    SwapToChecklist,
    /// Append a new countdown `Timer` card wired to a local completion speech action.
    AddTimer,
    /// Append a new `BarChart` trend card bound to the app's primary collection.
    AddChart,
    /// Append a new summary KPI `Metric` card.
    AddMetric,
    /// Append a new interactive `Checklist` card wired to a local toggle action.
    AddChecklist,
    /// Append an honest on-device OCR/barcode scanner card (or local capture fallback on unsupported devices).
    AddScanner,
    /// Append a local-only CSV export card (`ExportLocalFile::Csv`, `0 B` egress).
    AddExportCsv,
    /// Relabel the targeted card/widget (or bundle title when targeting `global`).
    Relabel,
    /// Hide (remove) the targeted slot while pruning any dangling `ButtonTap` triggers.
    Hide,
    /// Deep-clone the targeted slot with deterministically uniquified node IDs.
    Duplicate,
    /// Restore the immediately preceding `(MicroAppBundle, StyleGenome)` snapshot.
    Undo,
}

impl UiObjectAction {
    /// All 22 canonical semantic object actions in deterministic order.
    pub const ALL: [Self; 22] = [
        Self::MoveTop,
        Self::MoveBottom,
        Self::MoveBefore,
        Self::MoveAfter,
        Self::ResizeWide,
        Self::ResizeCompact,
        Self::SetColumns2,
        Self::SetColumns1,
        Self::SwapToChart,
        Self::SwapToProgress,
        Self::SwapToGrid,
        Self::SwapToChecklist,
        Self::AddTimer,
        Self::AddChart,
        Self::AddMetric,
        Self::AddChecklist,
        Self::AddScanner,
        Self::AddExportCsv,
        Self::Relabel,
        Self::Hide,
        Self::Duplicate,
        Self::Undo,
    ];

    /// Canonical `snake_case` wire identifier.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MoveTop => "move_top",
            Self::MoveBottom => "move_bottom",
            Self::MoveBefore => "move_before",
            Self::MoveAfter => "move_after",
            Self::ResizeWide => "resize_wide",
            Self::ResizeCompact => "resize_compact",
            Self::SetColumns2 => "set_columns_2",
            Self::SetColumns1 => "set_columns_1",
            Self::SwapToChart => "swap_to_chart",
            Self::SwapToProgress => "swap_to_progress",
            Self::SwapToGrid => "swap_to_grid",
            Self::SwapToChecklist => "swap_to_checklist",
            Self::AddTimer => "add_timer",
            Self::AddChart => "add_chart",
            Self::AddMetric => "add_metric",
            Self::AddChecklist => "add_checklist",
            Self::AddScanner => "add_scanner",
            Self::AddExportCsv => "add_export_csv",
            Self::Relabel => "relabel",
            Self::Hide => "hide",
            Self::Duplicate => "duplicate",
            Self::Undo => "undo",
        }
    }

    /// Parse an `object_action` string.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "move_top" => Some(Self::MoveTop),
            "move_bottom" => Some(Self::MoveBottom),
            "move_before" => Some(Self::MoveBefore),
            "move_after" => Some(Self::MoveAfter),
            "resize_wide" => Some(Self::ResizeWide),
            "resize_compact" => Some(Self::ResizeCompact),
            "set_columns_2" => Some(Self::SetColumns2),
            "set_columns_1" => Some(Self::SetColumns1),
            "swap_to_chart" => Some(Self::SwapToChart),
            "swap_to_progress" => Some(Self::SwapToProgress),
            "swap_to_grid" => Some(Self::SwapToGrid),
            "swap_to_checklist" => Some(Self::SwapToChecklist),
            "add_timer" => Some(Self::AddTimer),
            "add_chart" => Some(Self::AddChart),
            "add_metric" => Some(Self::AddMetric),
            "add_checklist" => Some(Self::AddChecklist),
            "add_scanner" => Some(Self::AddScanner),
            "add_export_csv" => Some(Self::AddExportCsv),
            "relabel" => Some(Self::Relabel),
            "hide" => Some(Self::Hide),
            "duplicate" => Some(Self::Duplicate),
            "undo" => Some(Self::Undo),
            _ => None,
        }
    }
}

/// Parameters for live deterministic UI surface sculpting (`sculpt_ui_surface`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UiSculptRequest {
    /// Target selector (`"global"`, `"selected"`, `"slot:<name>"`, `"type:<kind>"`).
    #[serde(default)]
    pub target: Option<String>,
    /// Currently selected slot name (used when `target == "selected"` or omitted with a slot action).
    #[serde(default)]
    pub selected_slot: Option<String>,
    /// Optional anchor slot name for `move_before` / `move_after`.
    #[serde(default)]
    pub relative_to_slot: Option<String>,
    /// Optional palette preset switch.
    #[serde(default)]
    pub palette: Option<String>,
    /// Optional relative color-tuning op or explicit `#RRGGBB` hex.
    #[serde(default)]
    pub color_tune: Option<String>,
    /// Optional typography genome switch.
    #[serde(default)]
    pub font_pair: Option<String>,
    /// Optional relative font-scale offset delta (clamped into `[-0.15, 0.50]`).
    #[serde(default)]
    pub font_scale_delta: Option<f32>,
    /// Optional layout density preset (`"compact"`, `"cozy"`, `"relaxed_a11y"`).
    #[serde(default)]
    pub density: Option<String>,
    /// Optional corner radius preset (`"sharp"`, `"soft"`, `"pill_soft"`).
    #[serde(default)]
    pub radius: Option<String>,
    /// Optional orthogonal surface material finish (`"matte_flat"`, `"frosted_glass"`,
    /// `"hairline_grid"`, `"tactile_hardware"`, `"paper_grain"`, `"eink_flat"`).
    #[serde(default, alias = "material")]
    pub surface_material: Option<String>,
    /// Optional full-pixel spatial canvas mode (`"full_bento"`, `"compact_stack"`,
    /// `"split_cockpit"`, `"immersive_focus"`, `"pipeline_flow"`).
    #[serde(default)]
    pub spatial_mode: Option<String>,
    /// Optional polymorphic data view lens (`"kpi_bento"`, `"table"`, `"kanban"`,
    /// `"timeline"`, `"chart"`, `"checklist"`, `"canonical_md"`).
    #[serde(default)]
    pub view_lens: Option<String>,
    /// Optional structural semantic `object_action`.
    #[serde(default)]
    pub object_action: Option<String>,
    /// Optional new label/title for `relabel` or newly added cards (`add_*`).
    #[serde(default)]
    pub new_label: Option<String>,
    /// Optional target `device_group` for honest capability status and hardware actions.
    #[serde(default)]
    pub device_group: Option<String>,
}

/// Typed receipt returned by [`sculpt_ui_surface_on_bundle`] and [`apply_one_click_suggestion`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UiSculptReceipt {
    /// Updated Stage 1–3 validated declarative [`MicroAppBundle`].
    pub bundle: MicroAppBundle,
    /// Updated mutable [`StyleGenome`].
    pub style_genome: StyleGenome,
    /// Closed-loop OKLCH + WCAG 2.1 verified [`ResolvedThemeTokens`].
    pub resolved_theme: ResolvedThemeTokens,
    /// Honest active vs degraded [`DeviceSpecificFeature`] report for the target `device_group`.
    pub device_capabilities: DeviceCapabilityReport,
    /// Human-readable ordered log of mutations applied during this sculpt turn.
    pub applied_changes: Vec<String>,
    /// `true` when this sculpt call executed an `undo` restoration.
    pub undone: bool,
    /// 4 fresh contextual, directly executable 1-click JEPA next-step suggestions (`index 1..=4`).
    pub next_step_suggestions: Vec<OneClickNextStepSuggestion>,
}

fn collect_all_node_ids(node: &UiNode, out: &mut HashSet<String>) {
    out.insert(node.id().to_string());
    match node {
        UiNode::VStack { children, .. }
        | UiNode::HStack { children, .. }
        | UiNode::Grid { children, .. }
        | UiNode::Card { children, .. }
        | UiNode::Form { children, .. } => {
            for child in children {
                collect_all_node_ids(child, out);
            }
        }
        UiNode::List { item_template, .. } => collect_all_node_ids(item_template, out),
        UiNode::TabGroup { tabs, .. } => {
            for tab in tabs {
                out.insert(tab.id.clone());
                collect_all_node_ids(&tab.content, out);
            }
        }
        _ => {}
    }
}

fn collect_button_ids(node: &UiNode, out: &mut HashSet<String>) {
    match node {
        UiNode::Button { id, .. } | UiNode::VoicePromptButton { id, .. } => {
            out.insert(id.clone());
        }
        UiNode::VStack { children, .. }
        | UiNode::HStack { children, .. }
        | UiNode::Grid { children, .. }
        | UiNode::Card { children, .. }
        | UiNode::Form { children, .. } => {
            for child in children {
                collect_button_ids(child, out);
            }
        }
        UiNode::List { item_template, .. } => collect_button_ids(item_template, out),
        UiNode::TabGroup { tabs, .. } => {
            for tab in tabs {
                collect_button_ids(&tab.content, out);
            }
        }
        _ => {}
    }
}

fn count_ui_nodes(node: &UiNode) -> usize {
    1 + match node {
        UiNode::VStack { children, .. }
        | UiNode::HStack { children, .. }
        | UiNode::Grid { children, .. }
        | UiNode::Card { children, .. }
        | UiNode::Form { children, .. } => children.iter().map(count_ui_nodes).sum::<usize>(),
        UiNode::List { item_template, .. } => count_ui_nodes(item_template),
        UiNode::TabGroup { tabs, .. } => tabs.iter().map(|t| count_ui_nodes(&t.content)).sum(),
        _ => 0,
    }
}

fn prune_dangling_button_triggers(bundle: &mut MicroAppBundle) {
    let mut live_buttons = HashSet::new();
    collect_button_ids(&bundle.ui_tree, &mut live_buttons);
    bundle.swl_workflow.triggers.retain(|t| match t {
        SwlTrigger::ButtonTap { button_id, .. } => live_buttons.contains(button_id),
        _ => true,
    });
}

fn next_unique_id(prefix: &str, existing: &mut HashSet<String>) -> String {
    let mut n = 1usize;
    loop {
        let cand = format!("{prefix}_{n}");
        if existing.insert(cand.clone()) {
            return cand;
        }
        n += 1;
    }
}

fn make_copy_id(base: &str, existing: &mut HashSet<String>) -> String {
    let mut n = 2usize;
    loop {
        let cand = format!("{base}_copy_{n}");
        if existing.insert(cand.clone()) {
            return cand;
        }
        n += 1;
    }
}

fn clone_node_with_unique_ids(node: &UiNode, existing: &mut HashSet<String>) -> UiNode {
    match node {
        UiNode::VStack {
            id,
            spacing,
            children,
        } => UiNode::VStack {
            id: make_copy_id(id, existing),
            spacing: *spacing,
            children: children
                .iter()
                .map(|c| clone_node_with_unique_ids(c, existing))
                .collect(),
        },
        UiNode::HStack {
            id,
            spacing,
            wrap_on_compact,
            children,
        } => UiNode::HStack {
            id: make_copy_id(id, existing),
            spacing: *spacing,
            wrap_on_compact: *wrap_on_compact,
            children: children
                .iter()
                .map(|c| clone_node_with_unique_ids(c, existing))
                .collect(),
        },
        UiNode::Grid {
            id,
            columns,
            min_item_width,
            spacing,
            spans,
            children,
        } => UiNode::Grid {
            id: make_copy_id(id, existing),
            columns: *columns,
            min_item_width: *min_item_width,
            spacing: *spacing,
            spans: spans.clone(),
            children: children
                .iter()
                .map(|c| clone_node_with_unique_ids(c, existing))
                .collect(),
        },
        UiNode::Card {
            id,
            title,
            subtitle,
            children,
        } => UiNode::Card {
            id: make_copy_id(id, existing),
            title: format!("{title} Copy"),
            subtitle: subtitle.clone(),
            children: children
                .iter()
                .map(|c| clone_node_with_unique_ids(c, existing))
                .collect(),
        },
        UiNode::Text { id, content, style } => UiNode::Text {
            id: make_copy_id(id, existing),
            content: content.clone(),
            style: style.clone(),
        },
        UiNode::Markdown { id, content } => UiNode::Markdown {
            id: make_copy_id(id, existing),
            content: content.clone(),
        },
        UiNode::Metric {
            id,
            label,
            value_key,
            unit,
            trend_key,
        } => UiNode::Metric {
            id: make_copy_id(id, existing),
            label: label.clone(),
            value_key: value_key.clone(),
            unit: unit.clone(),
            trend_key: trend_key.clone(),
        },
        UiNode::LineChart {
            id,
            title,
            series_key,
            x_field,
            y_field,
            max_points,
        } => UiNode::LineChart {
            id: make_copy_id(id, existing),
            title: title.clone(),
            series_key: series_key.clone(),
            x_field: x_field.clone(),
            y_field: y_field.clone(),
            max_points: *max_points,
        },
        UiNode::List {
            id,
            title,
            collection_key,
            item_template,
        } => UiNode::List {
            id: make_copy_id(id, existing),
            title: title.clone(),
            collection_key: collection_key.clone(),
            item_template: Box::new(clone_node_with_unique_ids(item_template, existing)),
        },
        UiNode::Table {
            id,
            title,
            collection_key,
            columns,
        } => UiNode::Table {
            id: make_copy_id(id, existing),
            title: title.clone(),
            collection_key: collection_key.clone(),
            columns: columns.clone(),
        },
        UiNode::Form {
            id,
            title,
            submit_action_id,
            children,
        } => UiNode::Form {
            id: make_copy_id(id, existing),
            title: title.clone(),
            submit_action_id: submit_action_id.clone(),
            children: children
                .iter()
                .map(|c| clone_node_with_unique_ids(c, existing))
                .collect(),
        },
        UiNode::TextInput {
            id,
            field_key,
            label,
            placeholder,
            multiline,
        } => UiNode::TextInput {
            id: make_copy_id(id, existing),
            field_key: field_key.clone(),
            label: label.clone(),
            placeholder: placeholder.clone(),
            multiline: *multiline,
        },
        UiNode::Toggle {
            id,
            field_key,
            label,
            default_value,
        } => UiNode::Toggle {
            id: make_copy_id(id, existing),
            field_key: field_key.clone(),
            label: label.clone(),
            default_value: *default_value,
        },
        UiNode::Button {
            id,
            label,
            action_id,
            style,
        } => UiNode::Button {
            id: make_copy_id(id, existing),
            label: label.clone(),
            action_id: action_id.clone(),
            style: style.clone(),
        },
        UiNode::Timer {
            id,
            label,
            duration_seconds,
            on_complete_action_id,
        } => UiNode::Timer {
            id: make_copy_id(id, existing),
            label: label.clone(),
            duration_seconds: *duration_seconds,
            on_complete_action_id: on_complete_action_id.clone(),
        },
        UiNode::VoicePromptButton {
            id,
            label,
            prompt_hint,
            action_id,
        } => UiNode::VoicePromptButton {
            id: make_copy_id(id, existing),
            label: label.clone(),
            prompt_hint: prompt_hint.clone(),
            action_id: action_id.clone(),
        },
        UiNode::TabGroup {
            id,
            tabs,
            active_tab_id,
        } => {
            let group_id = make_copy_id(id, existing);
            let mut new_tabs = Vec::with_capacity(tabs.len());
            for t in tabs {
                let tab_id = make_copy_id(&t.id, existing);
                let content = Box::new(clone_node_with_unique_ids(&t.content, existing));
                new_tabs.push(TabItem {
                    id: tab_id,
                    title: t.title.clone(),
                    icon: t.icon.clone(),
                    content,
                });
            }
            let first_tab = new_tabs.first().map(|t| t.id.clone());
            UiNode::TabGroup {
                id: group_id,
                tabs: new_tabs,
                active_tab_id: active_tab_id.as_ref().and(first_tab),
            }
        }
        UiNode::Slider {
            id,
            label,
            field,
            min,
            max,
            step,
            value,
            unit,
            action_id,
        } => UiNode::Slider {
            id: make_copy_id(id, existing),
            label: label.clone(),
            field: field.clone(),
            min: *min,
            max: *max,
            step: *step,
            value: *value,
            unit: unit.clone(),
            action_id: action_id.clone(),
        },
        UiNode::ProgressBar {
            id,
            label,
            value_key,
            goal,
            unit,
            accent_hex,
        } => UiNode::ProgressBar {
            id: make_copy_id(id, existing),
            label: label.clone(),
            value_key: value_key.clone(),
            goal: *goal,
            unit: unit.clone(),
            accent_hex: accent_hex.clone(),
        },
        UiNode::BarChart {
            id,
            title,
            collection,
            x_field,
            y_field,
            max_bars,
        } => UiNode::BarChart {
            id: make_copy_id(id, existing),
            title: title.clone(),
            collection: collection.clone(),
            x_field: x_field.clone(),
            y_field: y_field.clone(),
            max_bars: *max_bars,
        },
        UiNode::Checklist {
            id,
            title,
            collection,
            label_field,
            checked_field,
            toggle_action_id,
            add_action_id,
        } => UiNode::Checklist {
            id: make_copy_id(id, existing),
            title: title.clone(),
            collection: collection.clone(),
            label_field: label_field.clone(),
            checked_field: checked_field.clone(),
            toggle_action_id: toggle_action_id.clone(),
            add_action_id: add_action_id.clone(),
        },
        UiNode::NumberInput {
            id,
            label,
            field,
            placeholder,
            min,
            max,
            step,
            unit,
        } => UiNode::NumberInput {
            id: make_copy_id(id, existing),
            label: label.clone(),
            field: field.clone(),
            placeholder: placeholder.clone(),
            min: *min,
            max: *max,
            step: *step,
            unit: unit.clone(),
        },
        UiNode::SegmentedControl {
            id,
            label,
            field,
            options,
            selected,
            action_id,
        } => UiNode::SegmentedControl {
            id: make_copy_id(id, existing),
            label: label.clone(),
            field: field.clone(),
            options: options.clone(),
            selected: selected.clone(),
            action_id: action_id.clone(),
        },
        UiNode::DatePicker {
            id,
            label,
            field,
            include_time,
        } => UiNode::DatePicker {
            id: make_copy_id(id, existing),
            label: label.clone(),
            field: field.clone(),
            include_time: *include_time,
        },
        UiNode::SearchBar {
            id,
            placeholder,
            target_collection,
            filter_fields,
        } => UiNode::SearchBar {
            id: make_copy_id(id, existing),
            placeholder: placeholder.clone(),
            target_collection: target_collection.clone(),
            filter_fields: filter_fields.clone(),
        },
        UiNode::SuggestionChips {
            id,
            title,
            source_key,
            max_chips,
            action_id,
        } => UiNode::SuggestionChips {
            id: make_copy_id(id, existing),
            title: title.clone(),
            source_key: source_key.clone(),
            max_chips: *max_chips,
            action_id: action_id.clone(),
        },
        UiNode::KanbanBoard {
            id,
            title,
            collection,
            title_field,
            status_field,
            columns,
            move_action_id,
            add_action_id,
        } => UiNode::KanbanBoard {
            id: make_copy_id(id, existing),
            title: title.clone(),
            collection: collection.clone(),
            title_field: title_field.clone(),
            status_field: status_field.clone(),
            columns: columns.clone(),
            move_action_id: move_action_id.clone(),
            add_action_id: add_action_id.clone(),
        },
        UiNode::FlashcardDeck {
            id,
            title,
            collection,
            front_field,
            back_field,
            stability_field,
            difficulty_field,
            due_field,
            review_action_id,
        } => UiNode::FlashcardDeck {
            id: make_copy_id(id, existing),
            title: title.clone(),
            collection: collection.clone(),
            front_field: front_field.clone(),
            back_field: back_field.clone(),
            stability_field: stability_field.clone(),
            difficulty_field: difficulty_field.clone(),
            due_field: due_field.clone(),
            review_action_id: review_action_id.clone(),
        },
    }
}

fn node_matches_type(node: &UiNode, kind: &str) -> bool {
    let k = kind.trim().to_ascii_lowercase().replace(['-', '_'], "");
    let self_match = match node {
        UiNode::VStack { .. } => k == "vstack",
        UiNode::HStack { .. } => k == "hstack",
        UiNode::Grid { .. } => k == "grid",
        UiNode::Card { .. } => k == "card",
        UiNode::Text { .. } => k == "text",
        UiNode::Markdown { .. } => k == "markdown",
        UiNode::Metric { .. } => k == "metric" || k == "kpi",
        UiNode::LineChart { .. } => k == "linechart" || k == "chart",
        UiNode::BarChart { .. } => k == "barchart" || k == "chart",
        UiNode::List { .. } => k == "list",
        UiNode::Table { .. } => k == "table",
        UiNode::Form { .. } => k == "form",
        UiNode::TextInput { .. } => k == "textinput",
        UiNode::Toggle { .. } => k == "toggle",
        UiNode::Button { .. } => k == "button",
        UiNode::Timer { .. } => k == "timer",
        UiNode::VoicePromptButton { .. } => k == "voicepromptbutton" || k == "voice",
        UiNode::TabGroup { .. } => k == "tabgroup" || k == "tabs",
        UiNode::Slider { .. } => k == "slider",
        UiNode::ProgressBar { .. } => k == "progressbar" || k == "progress",
        UiNode::Checklist { .. } => k == "checklist",
        UiNode::NumberInput { .. } => k == "numberinput",
        UiNode::SegmentedControl { .. } => k == "segmentedcontrol" || k == "filter",
        UiNode::DatePicker { .. } => k == "datepicker",
        UiNode::SearchBar { .. } => k == "searchbar" || k == "search",
        UiNode::SuggestionChips { .. } => k == "suggestionchips" || k == "chips",
        UiNode::KanbanBoard { .. } => k == "kanbanboard" || k == "kanban",
        UiNode::FlashcardDeck { .. } => k == "flashcarddeck" || k == "flashcards",
    };
    if self_match {
        return true;
    }
    match node {
        UiNode::VStack { children, .. }
        | UiNode::HStack { children, .. }
        | UiNode::Grid { children, .. }
        | UiNode::Card { children, .. }
        | UiNode::Form { children, .. } => children.iter().any(|c| node_matches_type(c, kind)),
        UiNode::List { item_template, .. } => node_matches_type(item_template, kind),
        UiNode::TabGroup { tabs, .. } => tabs.iter().any(|t| node_matches_type(&t.content, kind)),
        _ => false,
    }
}

fn find_slot_index(children: &[UiNode], slot_name: &str) -> Option<usize> {
    let clean = slot_name.trim().to_ascii_lowercase();
    if let Some(canonical) = SemanticSlotName::parse(&clean) {
        let nid = canonical.node_id();
        if let Some(idx) = children.iter().position(|c| c.id() == nid) {
            return Some(idx);
        }
    }
    children
        .iter()
        .position(|c| c.id().eq_ignore_ascii_case(&clean) || c.id().contains(&clean))
}

fn resolve_target_root_index(
    children: &[UiNode],
    target: &UiSculptTarget,
    selected_slot: Option<&str>,
) -> Option<usize> {
    if children.is_empty() {
        return None;
    }
    match target {
        UiSculptTarget::Global => selected_slot
            .and_then(|s| find_slot_index(children, s))
            .or(Some(0)),
        UiSculptTarget::Selected => selected_slot
            .and_then(|s| find_slot_index(children, s))
            .or(Some(0)),
        UiSculptTarget::Slot(name) => find_slot_index(children, name).or(Some(0)),
        UiSculptTarget::Type(kind) => children
            .iter()
            .position(|c| node_matches_type(c, kind))
            .or(Some(0)),
    }
}

fn primary_collection_and_metric(bundle: &MicroAppBundle) -> (String, String, String, String) {
    let mut collection = "records".to_string();
    let mut label_field = "title".to_string();
    let mut num_field = "value".to_string();
    let mut metric_key = "total_count".to_string();

    for action in &bundle.swl_workflow.actions {
        match action {
            SwlAction::AppendRecord {
                collection: col,
                fields,
                ..
            } => {
                collection = col.clone();
                if let Some(f0) = fields.first() {
                    label_field = f0.clone();
                }
                if let Some(f1) = fields.get(1) {
                    num_field = f1.clone();
                }
            }
            SwlAction::ComputeSummary {
                target_metric,
                source_collection,
                ..
            } => {
                metric_key = target_metric.clone();
                if collection == "records" {
                    collection = source_collection.clone();
                }
            }
            _ => {}
        }
    }
    (collection, label_field, num_field, metric_key)
}

fn ensure_action_exists(bundle: &mut MicroAppBundle, action: SwlAction) -> String {
    let target_id = action.id().to_string();
    if bundle
        .swl_workflow
        .actions
        .iter()
        .any(|a| a.id() == target_id)
    {
        return target_id;
    }
    bundle.swl_workflow.actions.push(action);
    target_id
}

fn update_grid_in_subtree(
    node: &mut UiNode,
    cols: ResponsiveColumns,
    min_item_width: f32,
    spacing: Option<f32>,
    full_span: bool,
) -> bool {
    match node {
        UiNode::Grid {
            columns,
            min_item_width: min_w,
            spacing: sp,
            spans,
            children,
            ..
        } => {
            *columns = Some(cols);
            *min_w = Some(min_item_width.max(120.0));
            if let Some(s) = spacing {
                *sp = Some(s);
            }
            *spans = if full_span {
                Some(vec![
                    ResponsiveSpan {
                        compact: 1,
                        flagship: cols.flagship,
                        foldable: cols.foldable,
                        tablet: cols.tablet,
                    };
                    children.len()
                ])
            } else {
                None
            };
            true
        }
        UiNode::VStack { children, .. }
        | UiNode::HStack { children, .. }
        | UiNode::Card { children, .. }
        | UiNode::Form { children, .. } => children
            .iter_mut()
            .any(|c| update_grid_in_subtree(c, cols, min_item_width, spacing, full_span)),
        _ => false,
    }
}

fn apply_density_spacing_recursive(node: &mut UiNode, spacing: u16) {
    match node {
        UiNode::VStack {
            spacing: sp,
            children,
            ..
        } => {
            *sp = Some(spacing);
            for child in children {
                apply_density_spacing_recursive(child, spacing);
            }
        }
        UiNode::HStack {
            spacing: sp,
            children,
            ..
        } => {
            *sp = Some(spacing.max(8));
            for child in children {
                apply_density_spacing_recursive(child, spacing);
            }
        }
        UiNode::Grid {
            spacing: sp,
            children,
            ..
        } => {
            *sp = Some(f32::from(spacing));
            for child in children {
                apply_density_spacing_recursive(child, spacing);
            }
        }
        UiNode::Card { children, .. } | UiNode::Form { children, .. } => {
            for child in children {
                apply_density_spacing_recursive(child, spacing);
            }
        }
        _ => {}
    }
}

fn relabel_node_title(node: &mut UiNode, new_label: &str) -> bool {
    match node {
        UiNode::Card { title, .. }
        | UiNode::LineChart { title, .. }
        | UiNode::BarChart { title, .. }
        | UiNode::Checklist { title, .. } => {
            *title = new_label.to_string();
            true
        }
        UiNode::Metric { label, .. }
        | UiNode::Button { label, .. }
        | UiNode::Timer { label, .. }
        | UiNode::VoicePromptButton { label, .. }
        | UiNode::ProgressBar { label, .. }
        | UiNode::TextInput { label, .. }
        | UiNode::NumberInput { label, .. }
        | UiNode::Toggle { label, .. }
        | UiNode::Slider { label, .. }
        | UiNode::SegmentedControl { label, .. }
        | UiNode::DatePicker { label, .. } => {
            *label = new_label.to_string();
            true
        }
        UiNode::Text { content, .. } | UiNode::Markdown { content, .. } => {
            *content = new_label.to_string();
            true
        }
        UiNode::SearchBar { placeholder, .. } => {
            *placeholder = new_label.to_string();
            true
        }
        UiNode::List { title, .. }
        | UiNode::Table { title, .. }
        | UiNode::Form { title, .. }
        | UiNode::SuggestionChips { title, .. }
        | UiNode::KanbanBoard { title, .. }
        | UiNode::FlashcardDeck { title, .. } => {
            *title = Some(new_label.to_string());
            true
        }
        UiNode::HStack { children, .. }
        | UiNode::VStack { children, .. }
        | UiNode::Grid { children, .. } => children
            .first_mut()
            .is_some_and(|c| relabel_node_title(c, new_label)),
        UiNode::TabGroup { tabs, .. } => tabs.first_mut().is_some_and(|t| {
            t.title = new_label.to_string();
            true
        }),
    }
}

fn apply_spatial_mode_to_grids(
    node: &mut UiNode,
    cols: ResponsiveColumns,
    min_item_width: f32,
    full_span: bool,
) {
    match node {
        UiNode::Grid {
            columns,
            min_item_width: min_w,
            spans,
            children,
            ..
        } => {
            *columns = Some(cols);
            *min_w = Some(min_item_width.max(120.0));
            *spans = if full_span {
                Some(vec![
                    ResponsiveSpan {
                        compact: 1,
                        flagship: cols.flagship,
                        foldable: cols.foldable,
                        tablet: cols.tablet,
                    };
                    children.len()
                ])
            } else {
                None
            };
            for child in children {
                apply_spatial_mode_to_grids(child, cols, min_item_width, full_span);
            }
        }
        UiNode::VStack { children, .. }
        | UiNode::HStack { children, .. }
        | UiNode::Card { children, .. }
        | UiNode::Form { children, .. } => {
            for child in children {
                apply_spatial_mode_to_grids(child, cols, min_item_width, full_span);
            }
        }
        UiNode::TabGroup { tabs, .. } => {
            for tab in tabs {
                apply_spatial_mode_to_grids(&mut tab.content, cols, min_item_width, full_span);
            }
        }
        _ => {}
    }
}

fn ensure_root_vstack(bundle: &mut MicroAppBundle, spacing: u16) {
    if !matches!(bundle.ui_tree, UiNode::VStack { .. }) {
        let existing_root = bundle.ui_tree.clone();
        let mut ids = HashSet::new();
        collect_all_node_ids(&existing_root, &mut ids);
        let root_id = next_unique_id("root_vstack", &mut ids);
        bundle.ui_tree = UiNode::VStack {
            id: root_id,
            spacing: Some(spacing),
            children: vec![existing_root],
        };
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_view_lens_to_bundle(
    bundle: &mut MicroAppBundle,
    style: &StyleGenome,
    accent_hex: &str,
    lens: PolymorphicViewLens,
    target: &UiSculptTarget,
    selected_slot: Option<&str>,
    new_label: Option<&str>,
) -> Result<(), AppArchetypeError> {
    ensure_root_vstack(bundle, style.density.stack_spacing());
    let (collection, label_field, num_field, metric_key) = primary_collection_and_metric(bundle);
    let mut existing_ids = HashSet::new();
    collect_all_node_ids(&bundle.ui_tree, &mut existing_ids);

    let custom_title = new_label
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    let lens_node = match lens {
        PolymorphicViewLens::KpiBento => {
            let grid_id = next_unique_id("lens_kpi_grid", &mut existing_ids);
            let m1_id = next_unique_id("lens_kpi_metric", &mut existing_ids);
            let p1_id = next_unique_id("lens_kpi_progress", &mut existing_ids);
            UiNode::Grid {
                id: grid_id,
                columns: Some(ResponsiveColumns {
                    compact: 2,
                    flagship: 2,
                    foldable: 3,
                    tablet: 4,
                }),
                min_item_width: Some(140.0),
                spacing: Some(f32::from(style.density.stack_spacing())),
                spans: None,
                children: vec![
                    UiNode::Metric {
                        id: m1_id,
                        label: custom_title
                            .clone()
                            .unwrap_or_else(|| "Primary KPI".to_string()),
                        value_key: metric_key.clone(),
                        unit: None,
                        trend_key: None,
                    },
                    UiNode::ProgressBar {
                        id: p1_id,
                        label: "Goal Progress".to_string(),
                        value_key: metric_key,
                        goal: 100.0,
                        unit: Some("%".to_string()),
                        accent_hex: Some(accent_hex.to_string()),
                    },
                ],
            }
        }
        PolymorphicViewLens::StructuredTable => {
            let tbl_id = next_unique_id("lens_table", &mut existing_ids);
            let second_key = if num_field == label_field {
                "status".to_string()
            } else {
                num_field
            };
            UiNode::Table {
                id: tbl_id,
                title: Some(
                    custom_title
                        .clone()
                        .unwrap_or_else(|| "Structured Records".to_string()),
                ),
                collection_key: collection,
                columns: vec![
                    TableColumn {
                        key: label_field,
                        label: "Item".to_string(),
                    },
                    TableColumn {
                        key: second_key,
                        label: "Value".to_string(),
                    },
                ],
            }
        }
        PolymorphicViewLens::KanbanBoard => {
            let grid_id = next_unique_id("lens_kanban_grid", &mut existing_ids);
            let lane1_id = next_unique_id("lens_kanban_todo", &mut existing_ids);
            let lane2_id = next_unique_id("lens_kanban_active", &mut existing_ids);
            let lane3_id = next_unique_id("lens_kanban_done", &mut existing_ids);
            UiNode::Grid {
                id: grid_id,
                columns: Some(ResponsiveColumns {
                    compact: 1,
                    flagship: 2,
                    foldable: 3,
                    tablet: 3,
                }),
                min_item_width: Some(140.0),
                spacing: Some(f32::from(style.density.stack_spacing())),
                spans: None,
                children: vec![
                    UiNode::ProgressBar {
                        id: lane1_id,
                        label: "Backlog".to_string(),
                        value_key: metric_key.clone(),
                        goal: 100.0,
                        unit: Some("%".to_string()),
                        accent_hex: Some(accent_hex.to_string()),
                    },
                    UiNode::ProgressBar {
                        id: lane2_id,
                        label: "In Progress".to_string(),
                        value_key: metric_key.clone(),
                        goal: 100.0,
                        unit: Some("%".to_string()),
                        accent_hex: Some(accent_hex.to_string()),
                    },
                    UiNode::ProgressBar {
                        id: lane3_id,
                        label: "Completed".to_string(),
                        value_key: metric_key,
                        goal: 100.0,
                        unit: Some("%".to_string()),
                        accent_hex: Some(accent_hex.to_string()),
                    },
                ],
            }
        }
        PolymorphicViewLens::CalendarTimeline => {
            let speak_id = ensure_action_exists(
                bundle,
                SwlAction::SpeakText {
                    id: "act_timeline_block_speak".to_string(),
                    template: format!("{} timeline block complete.", bundle.title),
                },
            );
            let timer_id = next_unique_id("lens_timeline_timer", &mut existing_ids);
            UiNode::Timer {
                id: timer_id,
                label: custom_title
                    .clone()
                    .unwrap_or_else(|| "Scheduled Timeblock".to_string()),
                duration_seconds: 1_500,
                on_complete_action_id: Some(speak_id),
            }
        }
        PolymorphicViewLens::InteractiveChart => {
            let chart_id = next_unique_id("lens_chart", &mut existing_ids);
            UiNode::LineChart {
                id: chart_id,
                title: custom_title
                    .clone()
                    .unwrap_or_else(|| "Interactive Trend Chart".to_string()),
                series_key: collection,
                x_field: label_field,
                y_field: num_field,
                max_points: Some(14),
            }
        }
        PolymorphicViewLens::QuickChecklist => {
            let toggle_id = ensure_action_exists(
                bundle,
                SwlAction::ToggleRecordField {
                    id: "act_toggle_done".to_string(),
                    collection: collection.clone(),
                    key_field: label_field.clone(),
                    field: "done".to_string(),
                },
            );
            let chk_id = next_unique_id("lens_checklist", &mut existing_ids);
            UiNode::Checklist {
                id: chk_id,
                title: custom_title
                    .clone()
                    .unwrap_or_else(|| "Quick Action Checklist".to_string()),
                collection,
                label_field,
                checked_field: "done".to_string(),
                toggle_action_id: toggle_id,
                add_action_id: None,
            }
        }
        PolymorphicViewLens::CanonicalMarkdown => {
            let md_id = next_unique_id("lens_canonical_md", &mut existing_ids);
            UiNode::Markdown {
                id: md_id,
                content: format!(
                    "# CANONICAL.md — {}\n- Collection: {}\n- Privacy: sovereign_device_only (0 B egress)",
                    bundle.title, collection
                ),
            }
        }
    };

    let current_total_nodes = count_ui_nodes(&bundle.ui_tree);
    let new_widget_nodes = count_ui_nodes(&lens_node);
    let card_title = custom_title.unwrap_or_else(|| lens.display_name().to_string());

    if let UiNode::VStack { children, .. } = &mut bundle.ui_tree {
        let target_idx = if matches!(target, UiSculptTarget::Global) && selected_slot.is_none() {
            match lens {
                PolymorphicViewLens::KpiBento => find_slot_index(children, "hero_kpi")
                    .or_else(|| find_slot_index(children, "main_list"))
                    .or(Some(0)),
                PolymorphicViewLens::InteractiveChart => find_slot_index(children, "primary_chart")
                    .or_else(|| find_slot_index(children, "main_list"))
                    .or(Some(0)),
                _ => find_slot_index(children, "main_list")
                    .or_else(|| find_slot_index(children, "primary_chart"))
                    .or(Some(0)),
            }
        } else {
            resolve_target_root_index(children, target, selected_slot)
        };

        if let Some(idx) = target_idx {
            let replaced_nodes = match &children[idx] {
                UiNode::Card {
                    children: card_kids,
                    ..
                } => card_kids.iter().map(count_ui_nodes).sum::<usize>(),
                other => count_ui_nodes(other),
            };
            let wrapper_extra = usize::from(!matches!(children[idx], UiNode::Card { .. }));
            let projected_nodes = current_total_nodes.saturating_sub(replaced_nodes)
                + new_widget_nodes
                + wrapper_extra;
            if projected_nodes > MAX_UI_NODE_COUNT {
                return Err(AppArchetypeError::SculptRejected {
                    reason: format!(
                        "applying view_lens '{}' would exceed MAX_UI_NODE_COUNT ({MAX_UI_NODE_COUNT})",
                        lens.as_str()
                    ),
                });
            }

            match &mut children[idx] {
                UiNode::Card {
                    children: card_kids,
                    ..
                } => {
                    *card_kids = vec![lens_node];
                }
                other => {
                    let card_id = next_unique_id("slot_view_lens", &mut existing_ids);
                    *other = UiNode::Card {
                        id: card_id,
                        title: card_title,
                        subtitle: None,
                        children: vec![lens_node],
                    };
                }
            }
        }
    }

    prune_dangling_button_triggers(bundle);
    Ok(())
}

/// Apply live semantic aesthetic and structural sculpting onto a [`MicroAppBundle`] without
/// invoking an LLM (`< 2 ms`, strictly deterministic, Stage 1–3 safe).
pub fn sculpt_ui_surface_on_bundle(
    bundle: &MicroAppBundle,
    style: Option<&StyleGenome>,
    previous_snapshot: Option<(&MicroAppBundle, &StyleGenome)>,
    req: &UiSculptRequest,
) -> Result<UiSculptReceipt, AppArchetypeError> {
    let seed = find_seed(&bundle.id);
    let device_group = req
        .device_group
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("dg1_iphone_pro_metal");

    let mut next_style = match style {
        Some(s) => s.clone(),
        None => match seed {
            Some(s) => StyleGenome::from_defaults(
                s.default_palette,
                s.default_font_pair,
                s.default_density,
                s.default_radius,
            ),
            None => StyleGenome::from_defaults(
                PalettePreset::MidnightEmerald,
                FontPairGenome::SystemClean,
                LayoutDensity::Cozy,
                CornerRadiusPreset::Soft,
            ),
        },
    };
    let mut next_bundle = bundle.clone();
    let mut applied_changes = Vec::new();

    // Parse object action, spatial_mode, and view_lens early so invalid tokens fail closed
    // before any mutation or `undo` short-circuit.
    let parsed_action = match req
        .object_action
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(UiObjectAction::parse(raw).ok_or_else(|| {
            AppArchetypeError::UnknownObjectAction {
                action: raw.to_string(),
            }
        })?),
        None => None,
    };

    let parsed_spatial_mode = match req
        .spatial_mode
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(SpatialCanvasMode::parse(raw).ok_or_else(|| {
            AppArchetypeError::UnknownSpatialMode {
                spatial_mode: raw.to_string(),
            }
        })?),
        None => None,
    };

    let parsed_view_lens = match req
        .view_lens
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(PolymorphicViewLens::parse(raw).ok_or_else(|| {
            AppArchetypeError::UnknownViewLens {
                view_lens: raw.to_string(),
            }
        })?),
        None => None,
    };

    let parsed_surface_material = match req
        .surface_material
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(SurfaceMaterial::parse(raw).ok_or_else(|| {
            AppArchetypeError::UnknownSurfaceMaterial {
                surface_material: raw.to_string(),
            }
        })?),
        None => None,
    };

    if parsed_action == Some(UiObjectAction::Undo) {
        let Some((prev_b, prev_s)) = previous_snapshot else {
            return Err(AppArchetypeError::SculptRejected {
                reason: "no previous sculpt snapshot available to undo".to_string(),
            });
        };
        let restored_bundle = prev_b.clone();
        let restored_style = prev_s.clone();
        let resolved_theme = restored_style.resolve_theme_tokens();
        let req_feats = seed
            .map(|s| s.device_capabilities)
            .unwrap_or(&[DF::OfflineSttVoice, DF::LocalEncryptedSwzip]);
        let device_capabilities = resolve_device_capabilities(device_group, req_feats);
        let next_step_suggestions = compute_contextual_one_click_suggestions(
            &restored_bundle.id,
            &restored_bundle.title,
            &restored_style,
            Some(&restored_bundle),
            &device_capabilities,
            restored_bundle.version as usize,
        );
        return Ok(UiSculptReceipt {
            bundle: restored_bundle,
            style_genome: restored_style,
            resolved_theme,
            device_capabilities,
            applied_changes: vec!["undo: restored previous bundle and style genome".to_string()],
            undone: true,
            next_step_suggestions,
        });
    }

    // 1. Style genome mutations (palette, color_tune, font_pair, font_scale_delta, density, radius).
    if let Some(pal_raw) = req.palette.as_deref().filter(|s| !s.trim().is_empty()) {
        let pal =
            PalettePreset::parse(pal_raw).ok_or_else(|| AppArchetypeError::UnknownPalette {
                palette: pal_raw.to_string(),
            })?;
        next_style.palette = pal;
        next_style.seed_oklch = pal.seed_oklch();
        next_style.oled_black = matches!(
            pal,
            PalettePreset::OledFocus | PalettePreset::HighLegibility
        );
        next_style.wcag_aaa = pal.requires_aaa_default();
        next_style.polarity_override = None;
        applied_changes.push(format!("palette={}", pal.as_str()));
    }

    if let Some(tune_raw) = req.color_tune.as_deref().filter(|s| !s.trim().is_empty()) {
        let op = ColorTuneOp::parse(tune_raw)?;
        next_style.apply_color_tune(&op);
        applied_changes.push(format!("color_tune={}", tune_raw.trim()));
    }

    if let Some(fp_raw) = req.font_pair.as_deref().filter(|s| !s.trim().is_empty()) {
        let fp =
            FontPairGenome::parse(fp_raw).ok_or_else(|| AppArchetypeError::UnknownFontPair {
                font_pair: fp_raw.to_string(),
            })?;
        next_style.font_pair = fp;
        applied_changes.push(format!("font_pair={}", fp.as_str()));
    }

    if let Some(delta) = req.font_scale_delta {
        if delta.is_finite() {
            next_style.font_scale_offset =
                (next_style.font_scale_offset + delta).clamp(-0.15, 0.50);
            applied_changes.push(format!(
                "font_scale_offset={:+.2}",
                next_style.font_scale_offset
            ));
        }
    }

    if let Some(den_raw) = req.density.as_deref().filter(|s| !s.trim().is_empty()) {
        let den =
            LayoutDensity::parse(den_raw).ok_or_else(|| AppArchetypeError::UnknownDensity {
                density: den_raw.to_string(),
            })?;
        next_style.density = den;
        apply_density_spacing_recursive(&mut next_bundle.ui_tree, den.stack_spacing());
        applied_changes.push(format!("density={}", den.as_str()));
    }

    if let Some(rad_raw) = req.radius.as_deref().filter(|s| !s.trim().is_empty()) {
        let rad =
            CornerRadiusPreset::parse(rad_raw).ok_or_else(|| AppArchetypeError::UnknownRadius {
                radius: rad_raw.to_string(),
            })?;
        next_style.radius = rad;
        applied_changes.push(format!("radius={}", rad.as_str()));
    }

    if let Some(mat) = parsed_surface_material {
        next_style.surface_material = Some(mat);
        applied_changes.push(format!("surface_material={}", mat.as_str()));
    }

    let resolved_theme = next_style.resolve_theme_tokens();
    next_bundle.accent_hex = Some(resolved_theme.accent_hex.clone());
    rewrite_progress_bar_accents(&mut next_bundle.ui_tree, &resolved_theme.accent_hex);

    // 1b. Polymorphic data view lens & full-pixel spatial canvas mode transitions.
    if let Some(lens) = parsed_view_lens {
        let target = UiSculptTarget::parse(req.target.as_deref());
        apply_view_lens_to_bundle(
            &mut next_bundle,
            &next_style,
            &resolved_theme.accent_hex,
            lens,
            &target,
            req.selected_slot.as_deref(),
            req.new_label.as_deref(),
        )?;
        next_style.view_lens = Some(lens);
        applied_changes.push(format!("view_lens={}", lens.as_str()));
    }

    if let Some(mode) = parsed_spatial_mode {
        let full_span = matches!(
            mode,
            SpatialCanvasMode::CompactStack | SpatialCanvasMode::ImmersiveFocus
        );
        apply_spatial_mode_to_grids(
            &mut next_bundle.ui_tree,
            mode.responsive_grid_columns(),
            mode.min_item_width_pt(),
            full_span,
        );
        next_style.spatial_mode = Some(mode);
        applied_changes.push(format!("spatial_mode={}", mode.as_str()));
    }

    // 2. Semantic object actions targeting `global`, `selected`, `slot:<name>`, or `type:<kind>`.
    if let Some(action) = parsed_action {
        let target = UiSculptTarget::parse(req.target.as_deref());
        let (collection, label_field, num_field, metric_key) =
            primary_collection_and_metric(&next_bundle);

        // Ensure root is VStack so slot ordering & additions are clean.
        ensure_root_vstack(&mut next_bundle, next_style.density.stack_spacing());

        let mut existing_ids = HashSet::new();
        collect_all_node_ids(&next_bundle.ui_tree, &mut existing_ids);

        match action {
            UiObjectAction::MoveTop => {
                if let UiNode::VStack { children, .. } = &mut next_bundle.ui_tree {
                    if let Some(idx) =
                        resolve_target_root_index(children, &target, req.selected_slot.as_deref())
                    {
                        if idx > 0 {
                            let item = children.remove(idx);
                            let moved_id = item.id().to_string();
                            children.insert(0, item);
                            applied_changes.push(format!("move_top:{moved_id}"));
                        }
                    }
                }
            }
            UiObjectAction::MoveBottom => {
                if let UiNode::VStack { children, .. } = &mut next_bundle.ui_tree {
                    if let Some(idx) =
                        resolve_target_root_index(children, &target, req.selected_slot.as_deref())
                    {
                        if idx + 1 < children.len() {
                            let item = children.remove(idx);
                            let moved_id = item.id().to_string();
                            children.push(item);
                            applied_changes.push(format!("move_bottom:{moved_id}"));
                        }
                    }
                }
            }
            UiObjectAction::MoveBefore => {
                if let UiNode::VStack { children, .. } = &mut next_bundle.ui_tree {
                    if let Some(idx) =
                        resolve_target_root_index(children, &target, req.selected_slot.as_deref())
                    {
                        let anchor = req
                            .relative_to_slot
                            .as_deref()
                            .and_then(|a| find_slot_index(children, a))
                            .unwrap_or_else(|| idx.saturating_sub(1));
                        if idx != anchor {
                            let item = children.remove(idx);
                            let moved_id = item.id().to_string();
                            let insert_at = if idx < anchor {
                                anchor.saturating_sub(1)
                            } else {
                                anchor
                            };
                            children.insert(insert_at.min(children.len()), item);
                            applied_changes.push(format!("move_before:{moved_id}"));
                        }
                    }
                }
            }
            UiObjectAction::MoveAfter => {
                if let UiNode::VStack { children, .. } = &mut next_bundle.ui_tree {
                    if let Some(idx) =
                        resolve_target_root_index(children, &target, req.selected_slot.as_deref())
                    {
                        let anchor = req
                            .relative_to_slot
                            .as_deref()
                            .and_then(|a| find_slot_index(children, a))
                            .unwrap_or_else(|| (idx + 1).min(children.len().saturating_sub(1)));
                        if idx != anchor {
                            let item = children.remove(idx);
                            let moved_id = item.id().to_string();
                            let insert_at = if idx < anchor { anchor } else { anchor + 1 };
                            children.insert(insert_at.min(children.len()), item);
                            applied_changes.push(format!("move_after:{moved_id}"));
                        }
                    }
                }
            }
            UiObjectAction::ResizeWide => {
                let wide_cols = ResponsiveColumns {
                    compact: 1,
                    flagship: 1,
                    foldable: 2,
                    tablet: 2,
                };
                if let UiNode::VStack { children, .. } = &mut next_bundle.ui_tree {
                    let updated =
                        resolve_target_root_index(children, &target, req.selected_slot.as_deref())
                            .is_some_and(|idx| {
                                update_grid_in_subtree(
                                    &mut children[idx],
                                    wide_cols,
                                    180.0,
                                    None,
                                    true,
                                )
                            });
                    if !updated {
                        update_grid_in_subtree(
                            &mut next_bundle.ui_tree,
                            wide_cols,
                            180.0,
                            None,
                            true,
                        );
                    }
                }
                applied_changes.push("resize_wide".to_string());
            }
            UiObjectAction::ResizeCompact => {
                let compact_cols = ResponsiveColumns {
                    compact: 2,
                    flagship: 2,
                    foldable: 3,
                    tablet: 4,
                };
                next_style.density = LayoutDensity::Compact;
                if let UiNode::VStack { children, .. } = &mut next_bundle.ui_tree {
                    let updated =
                        resolve_target_root_index(children, &target, req.selected_slot.as_deref())
                            .is_some_and(|idx| {
                                update_grid_in_subtree(
                                    &mut children[idx],
                                    compact_cols,
                                    140.0,
                                    Some(8.0),
                                    false,
                                )
                            });
                    if !updated {
                        update_grid_in_subtree(
                            &mut next_bundle.ui_tree,
                            compact_cols,
                            140.0,
                            Some(8.0),
                            false,
                        );
                    }
                }
                applied_changes.push("resize_compact".to_string());
            }
            UiObjectAction::SetColumns2 => {
                let cols2 = ResponsiveColumns {
                    compact: 2,
                    flagship: 2,
                    foldable: 3,
                    tablet: 4,
                };
                if let UiNode::VStack { children, .. } = &mut next_bundle.ui_tree {
                    let updated =
                        resolve_target_root_index(children, &target, req.selected_slot.as_deref())
                            .is_some_and(|idx| {
                                update_grid_in_subtree(
                                    &mut children[idx],
                                    cols2,
                                    140.0,
                                    None,
                                    false,
                                )
                            });
                    if !updated {
                        update_grid_in_subtree(&mut next_bundle.ui_tree, cols2, 140.0, None, false);
                    }
                }
                applied_changes.push("set_columns_2".to_string());
            }
            UiObjectAction::SetColumns1 => {
                let cols1 = ResponsiveColumns {
                    compact: 1,
                    flagship: 1,
                    foldable: 2,
                    tablet: 2,
                };
                if let UiNode::VStack { children, .. } = &mut next_bundle.ui_tree {
                    let updated =
                        resolve_target_root_index(children, &target, req.selected_slot.as_deref())
                            .is_some_and(|idx| {
                                update_grid_in_subtree(
                                    &mut children[idx],
                                    cols1,
                                    160.0,
                                    None,
                                    false,
                                )
                            });
                    if !updated {
                        update_grid_in_subtree(&mut next_bundle.ui_tree, cols1, 160.0, None, false);
                    }
                }
                applied_changes.push("set_columns_1".to_string());
            }
            UiObjectAction::SwapToChart => {
                let chart_id = next_unique_id("sculpt_chart", &mut existing_ids);
                let chart_title = req
                    .new_label
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Live Trend Chart")
                    .to_string();
                let new_chart = UiNode::LineChart {
                    id: chart_id,
                    title: chart_title.clone(),
                    series_key: collection.clone(),
                    x_field: label_field.clone(),
                    y_field: num_field.clone(),
                    max_points: Some(14),
                };
                if let UiNode::VStack { children, .. } = &mut next_bundle.ui_tree {
                    if let Some(idx) =
                        resolve_target_root_index(children, &target, req.selected_slot.as_deref())
                    {
                        match &mut children[idx] {
                            UiNode::Card {
                                children: card_kids,
                                ..
                            } => {
                                *card_kids = vec![new_chart];
                            }
                            other => {
                                let card_id =
                                    next_unique_id("slot_swapped_chart", &mut existing_ids);
                                *other = UiNode::Card {
                                    id: card_id,
                                    title: chart_title,
                                    subtitle: None,
                                    children: vec![new_chart],
                                };
                            }
                        }
                    }
                }
                prune_dangling_button_triggers(&mut next_bundle);
                applied_changes.push("swap_to_chart".to_string());
            }
            UiObjectAction::SwapToProgress => {
                let prog_id = next_unique_id("sculpt_progress", &mut existing_ids);
                let prog_title = req
                    .new_label
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Goal Completion")
                    .to_string();
                let new_prog = UiNode::ProgressBar {
                    id: prog_id,
                    label: prog_title.clone(),
                    value_key: metric_key.clone(),
                    goal: 100.0,
                    unit: Some("%".to_string()),
                    accent_hex: Some(resolved_theme.accent_hex.clone()),
                };
                if let UiNode::VStack { children, .. } = &mut next_bundle.ui_tree {
                    if let Some(idx) =
                        resolve_target_root_index(children, &target, req.selected_slot.as_deref())
                    {
                        match &mut children[idx] {
                            UiNode::Card {
                                children: card_kids,
                                ..
                            } => {
                                *card_kids = vec![new_prog];
                            }
                            other => {
                                let card_id =
                                    next_unique_id("slot_swapped_progress", &mut existing_ids);
                                *other = UiNode::Card {
                                    id: card_id,
                                    title: prog_title,
                                    subtitle: None,
                                    children: vec![new_prog],
                                };
                            }
                        }
                    }
                }
                prune_dangling_button_triggers(&mut next_bundle);
                applied_changes.push("swap_to_progress".to_string());
            }
            UiObjectAction::SwapToGrid => {
                let grid_id = next_unique_id("sculpt_grid", &mut existing_ids);
                let m1_id = next_unique_id("sculpt_grid_m1", &mut existing_ids);
                let m2_id = next_unique_id("sculpt_grid_m2", &mut existing_ids);
                let new_grid = UiNode::Grid {
                    id: grid_id,
                    columns: Some(ResponsiveColumns {
                        compact: 2,
                        flagship: 2,
                        foldable: 3,
                        tablet: 4,
                    }),
                    min_item_width: Some(140.0),
                    spacing: Some(f32::from(next_style.density.stack_spacing())),
                    spans: None,
                    children: vec![
                        UiNode::Metric {
                            id: m1_id,
                            label: "Primary Total".to_string(),
                            value_key: metric_key.clone(),
                            unit: None,
                            trend_key: None,
                        },
                        UiNode::ProgressBar {
                            id: m2_id,
                            label: "Target Progress".to_string(),
                            value_key: metric_key.clone(),
                            goal: 100.0,
                            unit: Some("%".to_string()),
                            accent_hex: Some(resolved_theme.accent_hex.clone()),
                        },
                    ],
                };
                if let UiNode::VStack { children, .. } = &mut next_bundle.ui_tree {
                    if let Some(idx) =
                        resolve_target_root_index(children, &target, req.selected_slot.as_deref())
                    {
                        match &mut children[idx] {
                            UiNode::Card {
                                children: card_kids,
                                ..
                            } => {
                                *card_kids = vec![new_grid];
                            }
                            other => {
                                let card_id =
                                    next_unique_id("slot_swapped_grid", &mut existing_ids);
                                *other = UiNode::Card {
                                    id: card_id,
                                    title: "Responsive Grid".to_string(),
                                    subtitle: None,
                                    children: vec![new_grid],
                                };
                            }
                        }
                    }
                }
                prune_dangling_button_triggers(&mut next_bundle);
                applied_changes.push("swap_to_grid".to_string());
            }
            UiObjectAction::SwapToChecklist => {
                let toggle_id = ensure_action_exists(
                    &mut next_bundle,
                    SwlAction::ToggleRecordField {
                        id: "act_toggle_done".to_string(),
                        collection: collection.clone(),
                        key_field: label_field.clone(),
                        field: "done".to_string(),
                    },
                );
                let chk_id = next_unique_id("sculpt_checklist", &mut existing_ids);
                let chk_title = req
                    .new_label
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Interactive Checklist")
                    .to_string();
                let new_chk = UiNode::Checklist {
                    id: chk_id,
                    title: chk_title.clone(),
                    collection: collection.clone(),
                    label_field: label_field.clone(),
                    checked_field: "done".to_string(),
                    toggle_action_id: toggle_id,
                    add_action_id: None,
                };
                if let UiNode::VStack { children, .. } = &mut next_bundle.ui_tree {
                    if let Some(idx) =
                        resolve_target_root_index(children, &target, req.selected_slot.as_deref())
                    {
                        match &mut children[idx] {
                            UiNode::Card {
                                children: card_kids,
                                ..
                            } => {
                                *card_kids = vec![new_chk];
                            }
                            other => {
                                let card_id =
                                    next_unique_id("slot_swapped_checklist", &mut existing_ids);
                                *other = UiNode::Card {
                                    id: card_id,
                                    title: chk_title,
                                    subtitle: None,
                                    children: vec![new_chk],
                                };
                            }
                        }
                    }
                }
                prune_dangling_button_triggers(&mut next_bundle);
                applied_changes.push("swap_to_checklist".to_string());
            }
            UiObjectAction::AddTimer => {
                let timer_template = format!("{} timer complete.", next_bundle.title);
                let speak_id = ensure_action_exists(
                    &mut next_bundle,
                    SwlAction::SpeakText {
                        id: "act_timer_complete_speak".to_string(),
                        template: timer_template,
                    },
                );
                let card_id = next_unique_id("slot_added_timer", &mut existing_ids);
                let timer_id = next_unique_id("timer_added", &mut existing_ids);
                let label = req
                    .new_label
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Focus Interval Timer")
                    .to_string();
                let card = UiNode::Card {
                    id: card_id,
                    title: label.clone(),
                    subtitle: Some("Strictly on-device countdown".to_string()),
                    children: vec![UiNode::Timer {
                        id: timer_id,
                        label,
                        duration_seconds: 1_500,
                        on_complete_action_id: Some(speak_id),
                    }],
                };
                if let UiNode::VStack { children, .. } = &mut next_bundle.ui_tree {
                    children.push(card);
                }
                applied_changes.push("add_timer".to_string());
            }
            UiObjectAction::AddChart => {
                let card_id = next_unique_id("slot_added_chart", &mut existing_ids);
                let chart_id = next_unique_id("bar_chart_added", &mut existing_ids);
                let label = req
                    .new_label
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Recent Trend Breakdown")
                    .to_string();
                let card = UiNode::Card {
                    id: card_id,
                    title: label.clone(),
                    subtitle: Some("120 Hz local collection chart".to_string()),
                    children: vec![UiNode::BarChart {
                        id: chart_id,
                        title: label,
                        collection: collection.clone(),
                        x_field: label_field.clone(),
                        y_field: num_field.clone(),
                        max_bars: 12,
                    }],
                };
                if let UiNode::VStack { children, .. } = &mut next_bundle.ui_tree {
                    children.push(card);
                }
                applied_changes.push("add_chart".to_string());
            }
            UiObjectAction::AddMetric => {
                let card_id = next_unique_id("slot_added_metric", &mut existing_ids);
                let metric_id = next_unique_id("metric_added", &mut existing_ids);
                let label = req
                    .new_label
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Computed KPI Summary")
                    .to_string();
                let card = UiNode::Card {
                    id: card_id,
                    title: label.clone(),
                    subtitle: Some("Measured local summary".to_string()),
                    children: vec![UiNode::Metric {
                        id: metric_id,
                        label,
                        value_key: metric_key.clone(),
                        unit: None,
                        trend_key: Some("trend_7d".to_string()),
                    }],
                };
                if let UiNode::VStack { children, .. } = &mut next_bundle.ui_tree {
                    children.push(card);
                }
                applied_changes.push("add_metric".to_string());
            }
            UiObjectAction::AddChecklist => {
                let toggle_id = ensure_action_exists(
                    &mut next_bundle,
                    SwlAction::ToggleRecordField {
                        id: "act_toggle_done".to_string(),
                        collection: collection.clone(),
                        key_field: label_field.clone(),
                        field: "done".to_string(),
                    },
                );
                let card_id = next_unique_id("slot_added_checklist", &mut existing_ids);
                let chk_id = next_unique_id("checklist_added", &mut existing_ids);
                let label = req
                    .new_label
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Action Checklist")
                    .to_string();
                let card = UiNode::Card {
                    id: card_id,
                    title: label.clone(),
                    subtitle: Some("Tap items to toggle local vault state".to_string()),
                    children: vec![UiNode::Checklist {
                        id: chk_id,
                        title: label,
                        collection: collection.clone(),
                        label_field: label_field.clone(),
                        checked_field: "done".to_string(),
                        toggle_action_id: toggle_id,
                        add_action_id: None,
                    }],
                };
                if let UiNode::VStack { children, .. } = &mut next_bundle.ui_tree {
                    children.push(card);
                }
                applied_changes.push("add_checklist".to_string());
            }
            UiObjectAction::AddScanner => {
                let has_optical_ocr =
                    device_group_supports_feature(device_group, DF::AppleVisionOcr)
                        || device_group_supports_feature(device_group, DF::MlKitBarcodeOcr);
                let card_id = next_unique_id("slot_added_scanner", &mut existing_ids);
                let btn_id = next_unique_id("btn_scanner_capture", &mut existing_ids);
                let note_id = next_unique_id("txt_scanner_status", &mut existing_ids);
                let label = req
                    .new_label
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(if has_optical_ocr {
                        "On-Device OCR Scanner"
                    } else {
                        "Local Quick Capture"
                    })
                    .to_string();
                let (action_id, status_copy, btn_label) = if has_optical_ocr {
                    let aid = ensure_action_exists(
                        &mut next_bundle,
                        SwlAction::InvokePeripheral {
                            id: "act_local_ocr_scan".to_string(),
                            interface: "camera_optical".to_string(),
                            command: "camera_scan_code".to_string(),
                            payload_json: "{\"mode\":\"ocr_barcode_local\"}".to_string(),
                            target_state_key: Some("last_ocr_scan".to_string()),
                        },
                    );
                    (
                        aid,
                        format!(
                            "Hardware optical OCR active on '{device_group}' (0 B cloud egress)."
                        ),
                        "Scan Local Code / OCR",
                    )
                } else {
                    let aid = ensure_action_exists(
                        &mut next_bundle,
                        SwlAction::SetStateValue {
                            id: "act_manual_capture_fallback".to_string(),
                            key: "last_ocr_scan".to_string(),
                            value_field: label_field.clone(),
                        },
                    );
                    (
                        aid,
                        format!(
                            "Optical OCR unavailable on '{device_group}'; using honest local manual/file capture fallback."
                        ),
                        "Capture Manual Entry",
                    )
                };
                let card = UiNode::Card {
                    id: card_id,
                    title: label,
                    subtitle: Some(status_copy.clone()),
                    children: vec![
                        UiNode::Text {
                            id: note_id,
                            content: status_copy,
                            style: Some("caption".to_string()),
                        },
                        UiNode::Button {
                            id: btn_id,
                            label: btn_label.to_string(),
                            action_id,
                            style: Some("primary".to_string()),
                        },
                    ],
                };
                if let UiNode::VStack { children, .. } = &mut next_bundle.ui_tree {
                    children.push(card);
                }
                applied_changes.push("add_scanner".to_string());
            }
            UiObjectAction::AddExportCsv => {
                let export_id = ensure_action_exists(
                    &mut next_bundle,
                    SwlAction::ExportLocalFile {
                        id: "act_export_csv".to_string(),
                        collection: collection.clone(),
                        format: ExportFormat::Csv,
                    },
                );
                let card_id = next_unique_id("slot_added_export_csv", &mut existing_ids);
                let btn_id = next_unique_id("btn_export_csv_card", &mut existing_ids);
                let label = req
                    .new_label
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Local CSV Archive")
                    .to_string();
                let card = UiNode::Card {
                    id: card_id,
                    title: label,
                    subtitle: Some(
                        "Strict offline CSV export inside local sandbox (0 B egress)".to_string(),
                    ),
                    children: vec![UiNode::Button {
                        id: btn_id,
                        label: "Export Local CSV".to_string(),
                        action_id: export_id,
                        style: Some("secondary".to_string()),
                    }],
                };
                if let UiNode::VStack { children, .. } = &mut next_bundle.ui_tree {
                    children.push(card);
                }
                applied_changes.push("add_export_csv".to_string());
            }
            UiObjectAction::Relabel => {
                let label = req
                    .new_label
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Updated Section")
                    .to_string();
                if matches!(target, UiSculptTarget::Global) && req.selected_slot.is_none() {
                    next_bundle.title = label.clone();
                    applied_changes.push(format!("relabel:global={label}"));
                } else if let UiNode::VStack { children, .. } = &mut next_bundle.ui_tree {
                    if let Some(idx) =
                        resolve_target_root_index(children, &target, req.selected_slot.as_deref())
                    {
                        relabel_node_title(&mut children[idx], &label);
                        applied_changes.push(format!("relabel:{}={label}", children[idx].id()));
                    }
                }
            }
            UiObjectAction::Hide => {
                if let UiNode::VStack { children, .. } = &mut next_bundle.ui_tree {
                    if children.len() <= 1 {
                        return Err(AppArchetypeError::SculptRejected {
                            reason: "cannot hide the last remaining surface slot".to_string(),
                        });
                    }
                    if let Some(idx) =
                        resolve_target_root_index(children, &target, req.selected_slot.as_deref())
                    {
                        let removed = children.remove(idx);
                        applied_changes.push(format!("hide:{}", removed.id()));
                    }
                }
                prune_dangling_button_triggers(&mut next_bundle);
            }
            UiObjectAction::Duplicate => {
                if let UiNode::VStack { children, .. } = &mut next_bundle.ui_tree {
                    if let Some(idx) =
                        resolve_target_root_index(children, &target, req.selected_slot.as_deref())
                    {
                        let current_nodes = count_ui_nodes(&UiNode::VStack {
                            id: "tmp".to_string(),
                            spacing: None,
                            children: children.clone(),
                        });
                        let add_nodes = count_ui_nodes(&children[idx]);
                        if current_nodes + add_nodes > MAX_UI_NODE_COUNT {
                            return Err(AppArchetypeError::SculptRejected {
                                reason: format!(
                                    "duplicating slot would exceed MAX_UI_NODE_COUNT ({MAX_UI_NODE_COUNT})"
                                ),
                            });
                        }
                        let cloned = clone_node_with_unique_ids(&children[idx], &mut existing_ids);
                        let new_id = cloned.id().to_string();
                        children.insert(idx + 1, cloned);
                        applied_changes.push(format!("duplicate:{new_id}"));
                    }
                }
            }
            UiObjectAction::Undo => unreachable!("handled above"),
        }
        // Keep active view_lens metadata honest if an explicit object_action replaced or hid
        // the lens widget without requesting a new view_lens in the same turn.
        if parsed_view_lens.is_none() {
            if let Some(active_lens) = next_style.view_lens {
                if !bundle_supports_view_lens(&next_bundle, active_lens) {
                    next_style.view_lens = None;
                }
            }
        }
    }

    rewrite_progress_bar_accents(&mut next_bundle.ui_tree, &resolved_theme.accent_hex);
    next_bundle.version = next_bundle.version.saturating_add(1);
    validate_micro_app_bundle(&next_bundle, PrivacyMode::SovereignDeviceOnly)?;

    let req_feats = seed
        .map(|s| s.device_capabilities)
        .unwrap_or(&[DF::OfflineSttVoice, DF::LocalEncryptedSwzip]);
    let device_capabilities = resolve_device_capabilities(device_group, req_feats);
    let next_step_suggestions = compute_contextual_one_click_suggestions(
        &next_bundle.id,
        &next_bundle.title,
        &next_style,
        Some(&next_bundle),
        &device_capabilities,
        next_bundle.version as usize,
    );

    Ok(UiSculptReceipt {
        bundle: next_bundle,
        style_genome: next_style,
        resolved_theme,
        device_capabilities,
        applied_changes,
        undone: false,
        next_step_suggestions,
    })
}

/// Deterministically execute any pre-compiled [`OneClickNextStepSuggestion`] chip directly onto
/// a [`MicroAppBundle`] in `< 2 ms` with zero LLM round-trip, immediately computing 4 fresh
/// contextual follow-up suggestions for the newly evolved app state.
pub fn apply_one_click_suggestion(
    bundle: &MicroAppBundle,
    style: Option<&StyleGenome>,
    previous_snapshot: Option<(&MicroAppBundle, &StyleGenome)>,
    suggestion: &OneClickNextStepSuggestion,
    device_group_override: Option<&str>,
) -> Result<UiSculptReceipt, AppArchetypeError> {
    if suggestion.tool_name != "sculpt_ui_surface" {
        return Err(AppArchetypeError::SculptRejected {
            reason: format!(
                "unsupported 1-click suggestion tool '{}' (expected 'sculpt_ui_surface')",
                suggestion.tool_name
            ),
        });
    }
    let mut req: UiSculptRequest =
        serde_json::from_value(suggestion.tool_args.clone()).map_err(|e| {
            AppArchetypeError::SculptRejected {
                reason: format!("malformed tool_args on suggestion '{}': {e}", suggestion.id),
            }
        })?;
    if let Some(dg) = device_group_override.filter(|s| !s.trim().is_empty()) {
        req.device_group = Some(dg.trim().to_string());
    }
    let mut receipt = sculpt_ui_surface_on_bundle(bundle, style, previous_snapshot, &req)?;
    receipt.applied_changes.insert(
        0,
        format!("one_click_chip[{}]:{}", suggestion.index, suggestion.id),
    );
    Ok(receipt)
}

/// Stateful multi-hop sculpting session holding live bundle, style genome, multi-level undo
/// history, and the latest 4 directly executable [`OneClickNextStepSuggestion`] chips.
#[derive(Debug, Clone)]
pub struct SculptSession {
    /// Active declarative micro-app bundle.
    pub bundle: MicroAppBundle,
    /// Active aesthetic & shape genome.
    pub style_genome: StyleGenome,
    /// Active target `device_group` string.
    pub device_group: String,
    /// Multi-level undo stack of `(bundle, style_genome)` snapshots.
    pub history: Vec<(MicroAppBundle, StyleGenome)>,
    /// Most recent 4 directly executable 1-click next-step suggestions.
    pub latest_suggestions: Vec<OneClickNextStepSuggestion>,
}

impl SculptSession {
    /// Initialize a new [`SculptSession`] by recalling any of the 100 canonical archetypes.
    pub fn from_archetype(
        req: &RecallArchetypeRequest,
    ) -> Result<(Self, AppArchetypeReceipt), AppArchetypeError> {
        let receipt = recall_app_archetype_bundle(req)?;
        let session = Self {
            bundle: receipt.bundle.clone(),
            style_genome: receipt.style_genome.clone(),
            device_group: receipt.device_capabilities.device_group.clone(),
            history: Vec::new(),
            latest_suggestions: receipt.next_step_suggestions.clone(),
        };
        Ok((session, receipt))
    }

    /// Apply a [`UiSculptRequest`] onto this session, automatically managing the undo stack.
    pub fn sculpt(&mut self, req: &UiSculptRequest) -> Result<UiSculptReceipt, AppArchetypeError> {
        let mut eff_req = req.clone();
        if eff_req
            .device_group
            .as_deref()
            .is_none_or(|s| s.trim().is_empty())
        {
            eff_req.device_group = Some(self.device_group.clone());
        }
        let is_undo = eff_req
            .object_action
            .as_deref()
            .and_then(UiObjectAction::parse)
            == Some(UiObjectAction::Undo);

        if is_undo {
            let prev_ref = self.history.last().map(|(b, s)| (b, s));
            let receipt = sculpt_ui_surface_on_bundle(
                &self.bundle,
                Some(&self.style_genome),
                prev_ref,
                &eff_req,
            )?;
            let _ = self.history.pop();
            self.bundle = receipt.bundle.clone();
            self.style_genome = receipt.style_genome.clone();
            self.latest_suggestions = receipt.next_step_suggestions.clone();
            return Ok(receipt);
        }

        let prev_snapshot = (self.bundle.clone(), self.style_genome.clone());
        let receipt = sculpt_ui_surface_on_bundle(
            &self.bundle,
            Some(&self.style_genome),
            Some((&prev_snapshot.0, &prev_snapshot.1)),
            &eff_req,
        )?;
        self.history.push(prev_snapshot);
        self.bundle = receipt.bundle.clone();
        self.style_genome = receipt.style_genome.clone();
        self.device_group = receipt.device_capabilities.device_group.clone();
        self.latest_suggestions = receipt.next_step_suggestions.clone();
        Ok(receipt)
    }

    /// Execute one of the current [`Self::latest_suggestions`] by 1-based index (`1..=4`) in `< 2 ms`
    /// with zero LLM round-trip, pushing an undo checkpoint and refreshing 4 new follow-up chips.
    pub fn apply_one_click_index(
        &mut self,
        index: u8,
    ) -> Result<UiSculptReceipt, AppArchetypeError> {
        let chip = self
            .latest_suggestions
            .iter()
            .find(|c| c.index == index)
            .cloned()
            .ok_or_else(|| AppArchetypeError::SculptRejected {
                reason: format!("no 1-click suggestion at index {index} (expected 1..=4)"),
            })?;
        self.apply_one_click(&chip)
    }

    /// Execute an arbitrary pre-compiled [`OneClickNextStepSuggestion`] onto this session.
    pub fn apply_one_click(
        &mut self,
        suggestion: &OneClickNextStepSuggestion,
    ) -> Result<UiSculptReceipt, AppArchetypeError> {
        let prev_snapshot = (self.bundle.clone(), self.style_genome.clone());
        let receipt = apply_one_click_suggestion(
            &self.bundle,
            Some(&self.style_genome),
            Some((&prev_snapshot.0, &prev_snapshot.1)),
            suggestion,
            Some(&self.device_group),
        )?;
        self.history.push(prev_snapshot);
        self.bundle = receipt.bundle.clone();
        self.style_genome = receipt.style_genome.clone();
        self.latest_suggestions = receipt.next_step_suggestions.clone();
        Ok(receipt)
    }
}

// ============================================================================
// 9. Headless 5-Viewport Stage 1–3 UI Validation Oracle
// ============================================================================

/// Canonical headless device viewport profile evaluated by Stage 3 geometry auditing.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CanonicalViewportProfile {
    /// Stable profile name (e.g., `"compact_android_360x800"`).
    pub name: &'static str,
    /// Target UI platform (`Ios`, `Android`, or `Web`).
    pub platform: ViewportPlatform,
    /// Full edge-to-edge logical width (`pt`/`dp`/`px`).
    pub width: f32,
    /// Full edge-to-edge logical height (`pt`/`dp`/`px`).
    pub height: f32,
    /// OS cutout/notch/Dynamic Island/gesture bar safe-area insets.
    pub safe_area: SafeAreaInsets,
    /// Active OS Dynamic Type / font scaling multiplier (`1.0` or `2.0`).
    pub font_scale: f32,
    /// `true` for Right-to-Left mirrored locales (Arabic/Hebrew).
    pub is_rtl: bool,
}

impl CanonicalViewportProfile {
    /// The 5 canonical headless validation viewport profiles spanning compact Android,
    /// `fontScale=2.0` accessibility, flagship Dynamic Island iOS, foldable/tablet multi-column,
    /// and mirrored RTL iOS.
    pub const ALL: [Self; CANONICAL_ORACLE_VIEWPORT_COUNT] = [
        Self {
            name: "compact_android_360x800",
            platform: ViewportPlatform::Android,
            width: 360.0,
            height: 800.0,
            safe_area: SafeAreaInsets {
                top: 32.0,
                bottom: 24.0,
                leading: 0.0,
                trailing: 0.0,
            },
            font_scale: 1.0,
            is_rtl: false,
        },
        Self {
            name: "compact_android_a11y_font2x",
            platform: ViewportPlatform::Android,
            width: 360.0,
            height: 800.0,
            safe_area: SafeAreaInsets {
                top: 32.0,
                bottom: 24.0,
                leading: 0.0,
                trailing: 0.0,
            },
            font_scale: 2.0,
            is_rtl: false,
        },
        Self {
            name: "flagship_ios_393x852",
            platform: ViewportPlatform::Ios,
            width: 393.0,
            height: 852.0,
            safe_area: SafeAreaInsets {
                top: 59.0,
                bottom: 34.0,
                leading: 0.0,
                trailing: 0.0,
            },
            font_scale: 1.0,
            is_rtl: false,
        },
        Self {
            name: "foldable_tablet_1024x768",
            platform: ViewportPlatform::Android,
            width: 1024.0,
            height: 768.0,
            safe_area: SafeAreaInsets {
                top: 28.0,
                bottom: 20.0,
                leading: 16.0,
                trailing: 16.0,
            },
            font_scale: 1.0,
            is_rtl: false,
        },
        Self {
            name: "rtl_ios_393x852",
            platform: ViewportPlatform::Ios,
            width: 393.0,
            height: 852.0,
            safe_area: SafeAreaInsets {
                top: 59.0,
                bottom: 34.0,
                leading: 0.0,
                trailing: 0.0,
            },
            font_scale: 1.0,
            is_rtl: true,
        },
    ];
}

struct ProjectorEnv {
    profile: CanonicalViewportProfile,
    min_touch: f32,
    effective_font_scale: f32,
    outer_margin: f32,
    card_pad: f32,
    default_gap: f32,
}

impl ProjectorEnv {
    fn new(profile: CanonicalViewportProfile, style: Option<&StyleGenome>) -> Self {
        let density = style.map_or(LayoutDensity::Cozy, |s| s.density);
        let scale_offset = style.map_or(0.0, |s| s.font_scale_offset);
        let effective_font_scale = (profile.font_scale + scale_offset).clamp(0.85, 2.5);
        let outer_margin = style.and_then(|s| s.spatial_mode).map_or(12.0, |mode| {
            resolve_spatial_canvas_budget(profile.width, profile.height, mode, true).outer_margin_pt
        });
        Self {
            profile,
            min_touch: profile.platform.min_touch_target(),
            effective_font_scale,
            outer_margin,
            card_pad: density.card_padding(),
            default_gap: f32::from(density.stack_spacing()).max(8.0),
        }
    }

    /// Resolve responsive grid columns and breakpoint class strictly from the **local container**
    /// width (`RUST-LAYOUT-001` fix) rather than the root viewport width.
    ///
    /// Nested panes inside `840dp` Foldable or `1024px` Web dual-pane splits already have
    /// safe-area insets, outer margins, and parent card padding removed from `container_width`,
    /// so passing `container_width` with zero extra padding guarantees zero over-packed columns
    /// while preserving full `3–4` column Bento grids on wide single-pane canvases.
    fn resolve_local_grid_layout(
        &self,
        columns: Option<&ResponsiveColumns>,
        min_item_width: Option<f32>,
        spacing: f32,
        container_width: f32,
    ) -> (u8, ViewportClass) {
        let local_w = container_width.max(1.0);
        let local_vp = ViewportMetrics {
            width: local_w,
            height: self.profile.height,
            safe_area: SafeAreaInsets::default(),
        };
        let mut resolved_cols =
            resolve_grid_columns(columns, min_item_width, spacing, &local_vp, 0.0);
        // Dynamic Type accessibility stacking: compact phones or narrow split panes at
        // fontScale >= 1.5 collapse grids to 1 column so labels and touch targets never clip.
        if local_w < 390.0 && self.effective_font_scale >= 1.5 {
            resolved_cols = 1;
        }
        (resolved_cols.max(1), local_vp.viewport_class())
    }

    fn should_stack_hstack(
        &self,
        wrap_on_compact: Option<bool>,
        child_count: usize,
        container_width: f32,
    ) -> bool {
        if wrap_on_compact != Some(true) {
            return false;
        }
        let compact_pane = self.profile.width < 390.0
            || container_width < 336.0
            || self.effective_font_scale >= 1.5;
        let narrow_multi =
            child_count > 2 && (self.profile.width < 430.0 || container_width < 380.0);
        compact_pane || narrow_multi
    }

    fn text_height(&self, text: &str, avail_width: f32, base_pt: f32) -> f32 {
        let char_w = (base_pt * 0.54) * self.effective_font_scale;
        let line_h = (base_pt * 1.35) * self.effective_font_scale;
        let usable_w = avail_width.max(32.0);
        let chars = text.chars().count().max(1) as f32;
        let lines = ((chars * char_w) / usable_w).ceil().clamp(1.0, 6.0);
        (lines * line_h).max(20.0)
    }

    fn estimate_node_height(&self, node: &UiNode, avail_width: f32) -> f32 {
        let gap = self.default_gap;
        match node {
            UiNode::VStack {
                spacing, children, ..
            } => {
                let sp = spacing.map_or(gap, f32::from).max(8.0);
                let mut total = 0.0;
                for (i, c) in children.iter().enumerate() {
                    if i > 0 {
                        total += sp;
                    }
                    total += self.estimate_node_height(c, avail_width);
                }
                total.max(24.0)
            }
            UiNode::HStack {
                spacing,
                wrap_on_compact,
                children,
                ..
            } => {
                if children.is_empty() {
                    return 24.0;
                }
                let sp = spacing.map_or(gap, f32::from).max(8.0);
                let should_stack =
                    self.should_stack_hstack(*wrap_on_compact, children.len(), avail_width);
                if should_stack {
                    let mut total = 0.0;
                    for (i, c) in children.iter().enumerate() {
                        if i > 0 {
                            total += sp;
                        }
                        total += self.estimate_node_height(c, avail_width);
                    }
                    total
                } else {
                    let n = children.len() as f32;
                    let col_w = ((avail_width - sp * (n - 1.0)) / n).max(16.0);
                    children
                        .iter()
                        .map(|c| self.estimate_node_height(c, col_w))
                        .fold(self.min_touch, f32::max)
                }
            }
            UiNode::Grid {
                columns,
                min_item_width,
                spacing,
                spans,
                children,
                ..
            } => {
                if children.is_empty() {
                    return 24.0;
                }
                let sp = spacing.unwrap_or(gap).max(8.0);
                let (resolved_cols, class) = self.resolve_local_grid_layout(
                    columns.as_ref(),
                    *min_item_width,
                    sp,
                    avail_width,
                );
                let cols_usize = usize::from(resolved_cols);
                let mut total_h = 0.0;
                let mut row_col = 0usize;
                let mut row_max_h = 0.0f32;
                let mut rows = 0usize;
                for (i, c) in children.iter().enumerate() {
                    let span = usize::from(resolve_node_span(
                        spans.as_ref().and_then(|v| v.get(i)),
                        class,
                        resolved_cols,
                    ));
                    if row_col + span > cols_usize && row_col > 0 {
                        if rows > 0 {
                            total_h += sp;
                        }
                        total_h += row_max_h;
                        rows += 1;
                        row_col = 0;
                        row_max_h = 0.0;
                    }
                    let track_w = (avail_width - sp * (cols_usize.saturating_sub(1) as f32))
                        / (cols_usize as f32);
                    let cell_w = track_w * (span as f32) + sp * (span.saturating_sub(1) as f32);
                    row_max_h = row_max_h.max(self.estimate_node_height(c, cell_w.max(32.0)));
                    row_col += span;
                }
                if row_col > 0 {
                    if rows > 0 {
                        total_h += sp;
                    }
                    total_h += row_max_h;
                }
                total_h.max(48.0)
            }
            UiNode::Card {
                title,
                subtitle,
                children,
                ..
            } => {
                let inner_w = (avail_width - self.card_pad * 2.0).max(40.0);
                let mut h = self.card_pad * 2.0 + self.text_height(title, inner_w, 16.0);
                if let Some(sub) = subtitle {
                    h += 4.0 + self.text_height(sub, inner_w, 12.0);
                }
                for child in children {
                    h += gap + self.estimate_node_height(child, inner_w);
                }
                h
            }
            UiNode::Form { children, .. } => {
                let mut h = 0.0;
                for (i, c) in children.iter().enumerate() {
                    if i > 0 {
                        h += gap;
                    }
                    h += self.estimate_node_height(c, avail_width);
                }
                h.max(self.min_touch)
            }
            UiNode::Text { content, .. } | UiNode::Markdown { content, .. } => {
                self.text_height(content, avail_width, 13.0)
            }
            UiNode::Metric { label, .. } => {
                self.text_height(label, avail_width, 13.0)
                    + 28.0 * self.effective_font_scale.min(1.5)
            }
            UiNode::ProgressBar { label, .. } => self.text_height(label, avail_width, 13.0) + 22.0,
            UiNode::LineChart { .. } | UiNode::BarChart { .. } => 136.0,
            UiNode::Timer { label, .. } => {
                (self.text_height(label, avail_width, 14.0) + 52.0).max(self.min_touch + 24.0)
            }
            UiNode::List { .. } | UiNode::Table { .. } => 112.0,
            UiNode::Checklist { .. } => (self.min_touch * 2.0 + 16.0).max(112.0),
            UiNode::Button { label, .. } | UiNode::VoicePromptButton { label, .. } => {
                (self.text_height(label, (avail_width - 20.0).max(24.0), 14.0) + 18.0)
                    .max(self.min_touch)
            }
            UiNode::TextInput { label, .. }
            | UiNode::NumberInput { label, .. }
            | UiNode::Toggle { label, .. }
            | UiNode::Slider { label, .. }
            | UiNode::DatePicker { label, .. }
            | UiNode::SegmentedControl { label, .. } => {
                (self.text_height(label, avail_width, 13.0) + self.min_touch).max(self.min_touch)
            }
            UiNode::SearchBar { .. } => self.min_touch.max(48.0),
            UiNode::SuggestionChips { .. } => self.min_touch.max(44.0),
            UiNode::KanbanBoard { .. } => 180.0f32.max(self.min_touch * 3.0),
            UiNode::FlashcardDeck { .. } => 160.0f32.max(self.min_touch * 3.0),
            UiNode::TabGroup { tabs, .. } => {
                let active_h = tabs
                    .first()
                    .map_or(48.0, |t| self.estimate_node_height(&t.content, avail_width));
                self.min_touch + gap + active_h
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_node(
        &self,
        node: &UiNode,
        x: f32,
        y: f32,
        width: f32,
        parent_id: Option<&str>,
        out: &mut Vec<RenderedLayoutNode>,
    ) -> f32 {
        let gap = self.default_gap;
        let height = self.estimate_node_height(node, width);
        match node {
            UiNode::VStack {
                id,
                spacing,
                children,
            } => {
                let sp = spacing.map_or(gap, f32::from).max(8.0);
                let mut cur_y = y;
                for (i, child) in children.iter().enumerate() {
                    if i > 0 {
                        cur_y += sp;
                    }
                    let ch = self.emit_node(child, x, cur_y, width, Some(id), out);
                    cur_y += ch;
                }
                (cur_y - y).max(24.0)
            }
            UiNode::HStack {
                id,
                spacing,
                wrap_on_compact,
                children,
            } => {
                if children.is_empty() {
                    return 24.0;
                }
                let sp = spacing.map_or(gap, f32::from).max(8.0);
                let should_stack =
                    self.should_stack_hstack(*wrap_on_compact, children.len(), width);
                if should_stack {
                    let mut cur_y = y;
                    for (i, child) in children.iter().enumerate() {
                        if i > 0 {
                            cur_y += sp;
                        }
                        let ch = self.emit_node(child, x, cur_y, width, Some(id), out);
                        cur_y += ch;
                    }
                    (cur_y - y).max(self.min_touch)
                } else {
                    let n = children.len() as f32;
                    let col_w = ((width - sp * (n - 1.0)) / n).max(16.0);
                    let mut max_h = self.min_touch;
                    for (i, child) in children.iter().enumerate() {
                        let cx = x + (i as f32) * (col_w + sp);
                        let ch = self.emit_node(child, cx, y, col_w, Some(id), out);
                        max_h = max_h.max(ch);
                    }
                    max_h
                }
            }
            UiNode::Grid {
                id,
                columns,
                min_item_width,
                spacing,
                spans,
                children,
            } => {
                if children.is_empty() {
                    return 24.0;
                }
                let sp = spacing.unwrap_or(gap).max(8.0);
                let (resolved_cols, class) =
                    self.resolve_local_grid_layout(columns.as_ref(), *min_item_width, sp, width);
                let cols_usize = usize::from(resolved_cols);
                let track_w =
                    (width - sp * (cols_usize.saturating_sub(1) as f32)) / (cols_usize as f32);
                let mut cur_y = y;
                let mut row_col = 0usize;
                let mut row_max_h = 0.0f32;
                for (i, child) in children.iter().enumerate() {
                    let span = usize::from(resolve_node_span(
                        spans.as_ref().and_then(|v| v.get(i)),
                        class,
                        resolved_cols,
                    ));
                    if row_col + span > cols_usize && row_col > 0 {
                        cur_y += row_max_h + sp;
                        row_col = 0;
                        row_max_h = 0.0;
                    }
                    let cx = x + (row_col as f32) * (track_w + sp);
                    let cell_w = track_w * (span as f32) + sp * (span.saturating_sub(1) as f32);
                    let ch = self.emit_node(child, cx, cur_y, cell_w.max(24.0), Some(id), out);
                    row_max_h = row_max_h.max(ch);
                    row_col += span;
                }
                if row_col > 0 {
                    cur_y += row_max_h;
                }
                (cur_y - y).max(48.0)
            }
            UiNode::Card {
                id,
                title,
                subtitle,
                children,
            } => {
                let inner_x = x + self.card_pad;
                let inner_w = (width - self.card_pad * 2.0).max(40.0);
                let mut cur_y = y + self.card_pad;
                let title_h = self.text_height(title, inner_w, 16.0);
                out.push(RenderedLayoutNode {
                    id: format!("{id}__title"),
                    role: "title".to_string(),
                    x: inner_x,
                    y: cur_y,
                    width: inner_w,
                    height: title_h,
                    interactive: false,
                    destructive: false,
                    parent_id: Some(id.clone()),
                    has_text_overflow: inner_w < 32.0,
                    label: title.clone(),
                });
                cur_y += title_h;
                if let Some(sub) = subtitle {
                    cur_y += 4.0;
                    let sub_h = self.text_height(sub, inner_w, 12.0);
                    out.push(RenderedLayoutNode {
                        id: format!("{id}__subtitle"),
                        role: "caption".to_string(),
                        x: inner_x,
                        y: cur_y,
                        width: inner_w,
                        height: sub_h,
                        interactive: false,
                        destructive: false,
                        parent_id: Some(id.clone()),
                        has_text_overflow: inner_w < 32.0,
                        label: sub.clone(),
                    });
                    cur_y += sub_h;
                }
                for child in children {
                    cur_y += gap;
                    let ch = self.emit_node(child, inner_x, cur_y, inner_w, Some(id), out);
                    cur_y += ch;
                }
                let total_h = (cur_y - y + self.card_pad).max(height);
                out.push(RenderedLayoutNode {
                    id: id.clone(),
                    role: "card".to_string(),
                    x,
                    y,
                    width,
                    height: total_h,
                    interactive: false,
                    destructive: false,
                    parent_id: parent_id.map(ToString::to_string),
                    has_text_overflow: false,
                    label: title.clone(),
                });
                total_h
            }
            UiNode::Form { id, children, .. } => {
                let mut cur_y = y;
                for (i, child) in children.iter().enumerate() {
                    if i > 0 {
                        cur_y += gap;
                    }
                    let ch = self.emit_node(child, x, cur_y, width, Some(id), out);
                    cur_y += ch;
                }
                (cur_y - y).max(self.min_touch)
            }
            UiNode::TabGroup { id, tabs, .. } => {
                out.push(RenderedLayoutNode {
                    id: format!("{id}__bar"),
                    role: "tab".to_string(),
                    x,
                    y,
                    width,
                    height: self.min_touch,
                    interactive: true,
                    destructive: false,
                    parent_id: parent_id.map(ToString::to_string),
                    has_text_overflow: tabs.len() > 5 && width < 390.0,
                    label: tabs
                        .iter()
                        .map(|t| t.title.as_str())
                        .collect::<Vec<_>>()
                        .join(" | "),
                });
                let mut total_h = self.min_touch;
                if let Some(first) = tabs.first() {
                    let ch = self.emit_node(
                        &first.content,
                        x,
                        y + self.min_touch + gap,
                        width,
                        Some(id),
                        out,
                    );
                    total_h += gap + ch;
                }
                total_h
            }
            leaf => {
                let (role, interactive, destructive, label, overflow) = match leaf {
                    UiNode::Button { label, style, .. } => (
                        "button",
                        true,
                        style.as_deref() == Some("destructive"),
                        label.clone(),
                        width < self.min_touch,
                    ),
                    UiNode::VoicePromptButton { label, .. } => (
                        "voice_prompt_button",
                        true,
                        false,
                        label.clone(),
                        width < self.min_touch,
                    ),
                    UiNode::TextInput { label, .. } => (
                        "text_input",
                        true,
                        false,
                        label.clone(),
                        width < self.min_touch,
                    ),
                    UiNode::NumberInput { label, .. } => (
                        "number_input",
                        true,
                        false,
                        label.clone(),
                        width < self.min_touch,
                    ),
                    UiNode::Toggle { label, .. } => {
                        ("toggle", true, false, label.clone(), width < self.min_touch)
                    }
                    UiNode::Slider { label, .. } => {
                        ("slider", true, false, label.clone(), width < self.min_touch)
                    }
                    UiNode::DatePicker { label, .. } => (
                        "date_picker",
                        true,
                        false,
                        label.clone(),
                        width < self.min_touch,
                    ),
                    UiNode::SearchBar { placeholder, .. } => (
                        "search_bar",
                        true,
                        false,
                        placeholder.clone(),
                        width < self.min_touch,
                    ),
                    UiNode::SegmentedControl { label, options, .. } => (
                        "segmented_control",
                        true,
                        false,
                        label.clone(),
                        options.len() > 5 || (width / (options.len().max(1) as f32)) < 44.0,
                    ),
                    UiNode::Checklist { title, .. } => (
                        "checklist",
                        true,
                        false,
                        title.clone(),
                        width < self.min_touch,
                    ),
                    UiNode::Timer { label, .. } => {
                        ("timer", true, false, label.clone(), width < self.min_touch)
                    }
                    UiNode::Metric { label, .. } => {
                        ("metric", false, false, label.clone(), width < 48.0)
                    }
                    UiNode::ProgressBar { label, .. } => {
                        ("progress_bar", false, false, label.clone(), width < 48.0)
                    }
                    UiNode::LineChart { title, .. } => {
                        ("line_chart", false, false, title.clone(), width < 64.0)
                    }
                    UiNode::BarChart { title, .. } => {
                        ("bar_chart", false, false, title.clone(), width < 64.0)
                    }
                    UiNode::List { title, .. } => (
                        "list",
                        false,
                        false,
                        title.clone().unwrap_or_else(|| "List".to_string()),
                        width < 64.0,
                    ),
                    UiNode::Table { title, .. } => (
                        "table",
                        false,
                        false,
                        title.clone().unwrap_or_else(|| "Table".to_string()),
                        width < 64.0,
                    ),
                    UiNode::Text { content, .. } => {
                        ("text", false, false, content.clone(), width < 32.0)
                    }
                    UiNode::Markdown { content, .. } => {
                        ("markdown", false, false, content.clone(), width < 32.0)
                    }
                    _ => ("widget", false, false, leaf.id().to_string(), false),
                };
                out.push(RenderedLayoutNode {
                    id: leaf.id().to_string(),
                    role: role.to_string(),
                    x,
                    y,
                    width,
                    height,
                    interactive,
                    destructive,
                    parent_id: parent_id.map(ToString::to_string),
                    has_text_overflow: overflow,
                    label,
                });
                height
            }
        }
    }
}

/// Deterministically project a [`MicroAppBundle`] into one or more scroll-paginated
/// [`ViewportLayoutSnapshot`] frames for `profile`, strictly mirroring coordinates when
/// `profile.is_rtl == true` and honoring Dynamic Type `font_scale` wrapping.
pub fn project_bundle_to_viewport_pages(
    bundle: &MicroAppBundle,
    profile: &CanonicalViewportProfile,
    style: Option<&StyleGenome>,
) -> Vec<ViewportLayoutSnapshot> {
    let env = ProjectorEnv::new(*profile, style);
    let sa = profile.safe_area.sanitized();
    let safe_min_x = sa.leading;
    let safe_max_x = profile.width - sa.trailing;
    let safe_min_y = sa.top;
    let safe_max_y = profile.height - sa.bottom;
    let content_x = safe_min_x + env.outer_margin;
    let content_w = (safe_max_x - safe_min_x - env.outer_margin * 2.0).max(48.0);
    let usable_h = (safe_max_y - safe_min_y).max(64.0);

    // Flatten top-level root VStack children into scroll items (and if a single slot exceeds
    // usable_h on extreme font_scale=2.0, subdivide its card children cleanly like LazyColumn!).
    let top_slots: Vec<UiNode> = match &bundle.ui_tree {
        UiNode::VStack { children, .. } => children.clone(),
        other => vec![other.clone()],
    };

    let mut pages: Vec<Vec<RenderedLayoutNode>> = Vec::new();
    let mut cur_nodes: Vec<RenderedLayoutNode> = Vec::new();
    let mut cur_y = safe_min_y + 4.0;

    let push_backdrop = |nodes: &mut Vec<RenderedLayoutNode>| {
        if bundle.ambient_curve.is_some() {
            nodes.push(RenderedLayoutNode {
                id: "ambient_backdrop".to_string(),
                role: "ambient_curve".to_string(),
                x: 0.0,
                y: 0.0,
                width: profile.width,
                height: profile.height,
                interactive: false,
                destructive: false,
                parent_id: None,
                has_text_overflow: false,
                label: String::new(),
            });
        }
    };
    push_backdrop(&mut cur_nodes);

    // Tablet/foldable multi-column flow: respect explicit `SpatialCanvasMode` when set,
    // otherwise preserve canonical Tablet dual-pane flow on wide screens.
    let wide_two_col = match style.and_then(|s| s.spatial_mode) {
        Some(SpatialCanvasMode::CompactStack | SpatialCanvasMode::ImmersiveFocus) => false,
        Some(
            SpatialCanvasMode::SplitCockpit
            | SpatialCanvasMode::FullBento
            | SpatialCanvasMode::PipelineFlow,
        ) => profile.width >= SPATIAL_BENTO_MULTICOL_MIN_WIDTH_PT && top_slots.len() >= 2,
        None => {
            ViewportClass::from_width(profile.width) == ViewportClass::Tablet
                && top_slots.len() >= 2
        }
    };
    let gap = env.default_gap;

    if wide_two_col {
        let col_w = (content_w - gap) / 2.0;
        let mut idx = 0usize;
        while idx < top_slots.len() {
            let left = &top_slots[idx];
            let right = top_slots.get(idx + 1);
            let left_h = env.estimate_node_height(left, col_w);
            let right_h = right.map_or(0.0, |r| env.estimate_node_height(r, col_w));
            let row_h = left_h.max(right_h);
            if cur_y + row_h > safe_max_y && cur_nodes.len() > 1 {
                pages.push(cur_nodes);
                cur_nodes = Vec::new();
                push_backdrop(&mut cur_nodes);
                cur_y = safe_min_y + 4.0;
            }
            let h1 = env.emit_node(left, content_x, cur_y, col_w, Some("root"), &mut cur_nodes);
            let h2 = if let Some(r) = right {
                env.emit_node(
                    r,
                    content_x + col_w + gap,
                    cur_y,
                    col_w,
                    Some("root"),
                    &mut cur_nodes,
                )
            } else {
                0.0
            };
            cur_y += h1.max(h2) + gap;
            idx += 2;
        }
    } else {
        for slot in &top_slots {
            let slot_h = env.estimate_node_height(slot, content_w);
            if slot_h > usable_h - 8.0 {
                // Subdivide tall cards/containers across scroll frames (LazyColumn behavior at fontScale=2.0).
                if let UiNode::Card {
                    id,
                    title,
                    children,
                    ..
                } = slot
                {
                    for (sub_i, child) in children.iter().enumerate() {
                        let sub_card = UiNode::Card {
                            id: format!("{id}__part_{sub_i}"),
                            title: title.clone(),
                            subtitle: None,
                            children: vec![child.clone()],
                        };
                        let sh = env.estimate_node_height(&sub_card, content_w);
                        if cur_y + sh > safe_max_y && cur_nodes.len() > 1 {
                            pages.push(cur_nodes);
                            cur_nodes = Vec::new();
                            push_backdrop(&mut cur_nodes);
                            cur_y = safe_min_y + 4.0;
                        }
                        let emitted = env.emit_node(
                            &sub_card,
                            content_x,
                            cur_y,
                            content_w,
                            Some("root"),
                            &mut cur_nodes,
                        );
                        cur_y += emitted + gap;
                    }
                    continue;
                }
            }
            if cur_y + slot_h > safe_max_y && cur_nodes.len() > 1 {
                pages.push(cur_nodes);
                cur_nodes = Vec::new();
                push_backdrop(&mut cur_nodes);
                cur_y = safe_min_y + 4.0;
            }
            let emitted = env.emit_node(
                slot,
                content_x,
                cur_y,
                content_w,
                Some("root"),
                &mut cur_nodes,
            );
            cur_y += emitted + gap;
        }
    }

    if !cur_nodes.is_empty() {
        pages.push(cur_nodes);
    }

    // Apply genuine RTL mirroring around safe-area horizontal bounds when `profile.is_rtl`.
    pages
        .into_iter()
        .map(|mut nodes| {
            if profile.is_rtl {
                for n in &mut nodes {
                    if n.role != "ambient_curve" {
                        n.x = safe_min_x + (safe_max_x - (n.x + n.width));
                    }
                }
            }
            ViewportLayoutSnapshot {
                platform: profile.platform,
                viewport_width: profile.width,
                viewport_height: profile.height,
                safe_area: profile.safe_area,
                font_scale: env.effective_font_scale,
                is_rtl: profile.is_rtl,
                nodes,
            }
        })
        .collect()
}

/// Per-theme Stage 2 WCAG/guideline validation summary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThemeValidationResult {
    /// Canonical audited theme (`dark`, `light`, `night_recovery`, `hc_a11y`).
    pub theme: LayoutAuditTheme,
    /// `true` iff zero Stage 2 violations were detected in this theme.
    pub passed: bool,
    /// Minimum measured WCAG 2.1 contrast ratio in this theme.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_contrast_ratio: Option<f64>,
    /// Underlying [`LayoutAuditReport`] from `layout_validator`.
    pub report: LayoutAuditReport,
}

/// Per-viewport Stage 3 geometry validation summary across all scroll pages.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ViewportValidationResult {
    /// Canonical viewport profile name (e.g., `"compact_android_a11y_font2x"`).
    pub viewport_name: String,
    /// Platform (`ios`, `android`, `web`).
    pub platform: ViewportPlatform,
    /// Logical width × height.
    pub width: f32,
    /// Logical height.
    pub height: f32,
    /// Effective font scale evaluated.
    pub font_scale: f32,
    /// Whether RTL mirroring was active.
    pub is_rtl: bool,
    /// `true` iff every scroll page passed [`audit_rendered_viewport_geometry`] with 0 violations.
    pub passed: bool,
    /// Number of scroll pages projected and audited for this viewport.
    pub pages_audited: usize,
    /// Total rendered nodes checked across all scroll pages.
    pub checked_nodes: usize,
    /// Aggregated violations across all pages for this viewport.
    pub violations: Vec<crate::layout_validator::LayoutViolation>,
}

/// Complete Stage 1–3 headless UI validation oracle report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FullUiValidationOracleReport {
    /// `true` iff Stage 1, Stage 2 (all 4 themes), AND Stage 3 (all 5 viewports) all passed with 0 errors.
    pub ok: bool,
    /// Stage 1 result: `validate_micro_app_bundle(&bundle, PrivacyMode::SovereignDeviceOnly)`.
    pub stage1_schema_ok: bool,
    /// Stage 2 result: WCAG 2.1 & HIG/M3 static audit across all 4 canonical themes.
    pub stage2_wcag_ok: bool,
    /// Stage 3 result: live geometry audit across all 5 canonical viewports (incl. `fontScale=2.0` & RTL).
    pub stage3_geometry_ok: bool,
    /// Minimum measured WCAG 2.1 contrast ratio across all 4 audited themes (and active OKLCH tokens if supplied).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_contrast_ratio: Option<f64>,
    /// Number of canonical viewports passing Stage 3 (`0..=5`).
    pub viewports_passed: usize,
    /// Total canonical viewports audited (`5`).
    pub viewports_total: usize,
    /// Per-theme Stage 2 reports (`dark`, `light`, `night_recovery`, `hc_a11y`).
    pub theme_reports: Vec<ThemeValidationResult>,
    /// Per-viewport Stage 3 reports across all 5 canonical viewports.
    pub viewport_reports: Vec<ViewportValidationResult>,
    /// Deduplicated list of blocking errors across Stages 1–3.
    pub errors: Vec<String>,
}

/// Execute the complete 3-stage headless UI Validation Oracle:
/// 1. **Stage 1**: [`validate_micro_app_bundle`] under [`PrivacyMode::SovereignDeviceOnly`].
/// 2. **Stage 2**: WCAG 2.1 contrast & HIG/M3 static audit across ALL 4 canonical themes
///    (`dark`, `light`, `night_recovery`, `hc_a11y`).
///    - When `resolved_theme` is supplied, audits each theme with its hue-preserving OKLCH
///      projection (`project_bundle_for_theme`) AND verifies custom `text_primary` contrast
///      (`>= 4.5:1`, or `>= 7.0:1` when `wcag_aaa_enforced`).
///    - When `resolved_theme` is `None`, audits `bundle` directly via [`audit_micro_app_all_themes`]
///      (honestly flagging any invalid or low-contrast `accent_hex`, while projecting only a valid
///      tri-theme AA accent into `HcA11y` since `CR(#F1F5F9, #121212) = 17.10 < 21.0`).
/// 3. **Stage 3**: Headless 5-viewport projection & [`audit_rendered_viewport_geometry`] across
///    `compact_android_360x800`, `compact_android_a11y_font2x`, `flagship_ios_393x852`,
///    `foldable_tablet_1024x768`, and `rtl_ios_393x852`.
pub fn run_full_ui_validation_oracle(
    bundle: &MicroAppBundle,
    resolved_theme: Option<&ResolvedThemeTokens>,
    style: Option<&StyleGenome>,
) -> FullUiValidationOracleReport {
    let mut errors = Vec::new();

    // Stage 1: Schema, references, bounds, Air-Gap security, and active view_lens validation.
    let mut stage1_schema_ok =
        match validate_micro_app_bundle(bundle, PrivacyMode::SovereignDeviceOnly) {
            Ok(()) => true,
            Err(e) => {
                errors.push(format!("stage1: {e}"));
                false
            }
        };
    if let Some(lens) = style.and_then(|s| s.view_lens) {
        if !bundle_supports_view_lens(bundle, lens) {
            errors.push(format!(
                "stage1: active view_lens '{}' has no matching declarative widget in bundle ui_tree",
                lens.as_str()
            ));
            stage1_schema_ok = false;
        }
    }

    // Stage 2: 4-theme WCAG 2.1 + static HIG/M3 guideline audit.
    let mut min_contrast: Option<f64> = None;
    let mut theme_reports = Vec::with_capacity(LayoutAuditTheme::ALL.len());

    if let Some(tokens) = resolved_theme {
        let required_text_floor = if tokens.wcag_aaa_enforced {
            WCAG_AAA_HC_A11Y_CONTRAST_MIN
        } else {
            WCAG_AA_BODY_CONTRAST_MIN
        };
        if tokens.min_text_contrast_ratio + 1e-6 < required_text_floor {
            errors.push(format!(
                "stage2: resolved text contrast {:.2}:1 below required {:.1}:1",
                tokens.min_text_contrast_ratio, required_text_floor
            ));
        }
        min_contrast = Some(
            tokens
                .min_text_contrast_ratio
                .min(tokens.min_accent_contrast_ratio),
        );

        for theme in LayoutAuditTheme::ALL {
            let projected = tokens.project_bundle_for_theme(bundle, theme);
            let report = audit_micro_app_layout_guidelines(&projected, theme);
            if let Some(cr) = report.min_contrast_ratio {
                min_contrast = Some(min_contrast.map_or(cr, |prev| prev.min(cr)));
            }
            for v in &report.violations {
                errors.push(format!(
                    "stage2[{}]: {:?} on '{}' - {}",
                    theme.wire_name(),
                    v.kind,
                    v.node_id,
                    v.message
                ));
            }
            theme_reports.push(ThemeValidationResult {
                theme,
                passed: report.passed,
                min_contrast_ratio: report.min_contrast_ratio,
                report,
            });
        }
    } else {
        let raw_reports = audit_micro_app_all_themes(bundle);
        let tri_theme_aa_passed = raw_reports
            .iter()
            .filter(|(t, _)| *t != LayoutAuditTheme::HcA11y)
            .all(|(_, r)| r.passed);

        for (theme, raw_report) in raw_reports {
            // If bundle carries a valid tri-theme AA accent (`L ∈ [0.132, 0.269]`),
            // simulate OS High-Contrast Accessibility OKLCH lightness projection on `HcA11y`
            // (preserving hue while still auditing every structural rule).
            let report =
                if theme == LayoutAuditTheme::HcA11y && tri_theme_aa_passed && !raw_report.passed {
                    if let Some(seed_oklch) =
                        bundle.accent_hex.as_deref().and_then(OklchColor::from_hex)
                    {
                        let hc_p = LayoutAuditTheme::HcA11y.palette();
                        let hc_bgs = [hc_p.canvas_hex, hc_p.panel_hex, hc_p.panel_alt_hex];
                        let (_, hc_hex, _) = solve_oklch_for_contrast(
                            seed_oklch,
                            &hc_bgs,
                            WCAG_AAA_HC_A11Y_CONTRAST_MIN + 0.15,
                            true,
                        );
                        let mut hc_bundle = bundle.clone();
                        hc_bundle.accent_hex = Some(hc_hex.clone());
                        rewrite_progress_bar_accents(&mut hc_bundle.ui_tree, &hc_hex);
                        audit_micro_app_layout_guidelines(&hc_bundle, LayoutAuditTheme::HcA11y)
                    } else {
                        raw_report
                    }
                } else {
                    raw_report
                };

            if let Some(cr) = report.min_contrast_ratio {
                min_contrast = Some(min_contrast.map_or(cr, |prev| prev.min(cr)));
            }
            for v in &report.violations {
                errors.push(format!(
                    "stage2[{}]: {:?} on '{}' - {}",
                    theme.wire_name(),
                    v.kind,
                    v.node_id,
                    v.message
                ));
            }
            theme_reports.push(ThemeValidationResult {
                theme,
                passed: report.passed,
                min_contrast_ratio: report.min_contrast_ratio,
                report,
            });
        }
    }

    let stage2_wcag_ok =
        theme_reports.iter().all(|r| r.passed) && !errors.iter().any(|e| e.starts_with("stage2:"));

    // Stage 3: Headless 5-viewport rendered geometry oracle.
    let mut viewport_reports = Vec::with_capacity(CANONICAL_ORACLE_VIEWPORT_COUNT);
    for profile in CanonicalViewportProfile::ALL {
        let pages = project_bundle_to_viewport_pages(bundle, &profile, style);
        let mut all_violations = Vec::new();
        let mut checked_nodes = 0usize;
        let effective_font_scale = pages.first().map_or(profile.font_scale, |p| p.font_scale);

        for (page_idx, page) in pages.iter().enumerate() {
            let rep = audit_rendered_viewport_geometry(page);
            checked_nodes += rep.checked_nodes;
            for v in rep.violations {
                errors.push(format!(
                    "stage3[{}:p{}]: {:?} on '{}' - {}",
                    profile.name, page_idx, v.kind, v.node_id, v.message
                ));
                all_violations.push(v);
            }
        }
        let mut spatial_budget_ok = true;
        if let Some(mode) = style.and_then(|s| s.spatial_mode) {
            let budget = resolve_spatial_canvas_budget(profile.width, profile.height, mode, true);
            if !budget.meets_full_pixel_target {
                errors.push(format!(
                    "stage3[{}]: spatial_mode '{}' collapsed usable area {:.1}% < {:.0}% full-pixel floor",
                    profile.name,
                    mode.as_str(),
                    budget.usable_content_ratio * 100.0,
                    FULL_PIXEL_MIN_USABLE_AREA_RATIO * 100.0,
                ));
                spatial_budget_ok = false;
            }
            if mode == SpatialCanvasMode::FullBento
                && profile.width >= SPATIAL_BENTO_MULTICOL_MIN_WIDTH_PT
                && !(2..=4).contains(&budget.bento_columns)
            {
                errors.push(format!(
                    "stage3[{}]: spatial_mode 'full_bento' resolved {} columns on {}pt viewport (expected 2..=4)",
                    profile.name, budget.bento_columns, profile.width
                ));
                spatial_budget_ok = false;
            }
            if mode == SpatialCanvasMode::SplitCockpit
                && profile.width >= SPATIAL_BENTO_MULTICOL_MIN_WIDTH_PT
                && (budget.pane_count != 2
                    || budget.primary_pane_width_pt < 300.0
                    || budget.secondary_pane_width_pt < 300.0)
            {
                errors.push(format!(
                    "stage3[{}]: spatial_mode 'split_cockpit' failed dual-pane invariant (panes={}, primary={}pt, secondary={}pt)",
                    profile.name,
                    budget.pane_count,
                    budget.primary_pane_width_pt,
                    budget.secondary_pane_width_pt
                ));
                spatial_budget_ok = false;
            }
        }
        let passed = all_violations.is_empty() && spatial_budget_ok;
        viewport_reports.push(ViewportValidationResult {
            viewport_name: profile.name.to_string(),
            platform: profile.platform,
            width: profile.width,
            height: profile.height,
            font_scale: effective_font_scale,
            is_rtl: profile.is_rtl,
            passed,
            pages_audited: pages.len(),
            checked_nodes,
            violations: all_violations,
        });
    }

    let viewports_passed = viewport_reports.iter().filter(|v| v.passed).count();
    let stage3_geometry_ok = viewports_passed == CANONICAL_ORACLE_VIEWPORT_COUNT;
    let ok = stage1_schema_ok && stage2_wcag_ok && stage3_geometry_ok;

    FullUiValidationOracleReport {
        ok,
        stage1_schema_ok,
        stage2_wcag_ok,
        stage3_geometry_ok,
        min_contrast_ratio: min_contrast.map(|v| (v * 100.0).round() / 100.0),
        viewports_passed,
        viewports_total: CANONICAL_ORACLE_VIEWPORT_COUNT,
        theme_reports,
        viewport_reports,
        errors,
    }
}

// ============================================================================
// 10. Comprehensive Unit Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    const EXPECTED_100_ARCHETYPE_IDS: [&str; 100] = [
        // F1 productivity_time
        "tiimo_visual_timeline",
        "things3_focused_tasks",
        "todoist_gtd_inbox",
        "ticktick_habit_tasks",
        "fantastical_command_calendar",
        "motion_ai_timeblock",
        "focus_friend_detox_timer",
        "notion_block_workspace",
        "obsidian_graph_notes",
        "notability_pdf_study_studio",
        // F2 saas_revops_work
        "hubspot_crm_deal_pipeline",
        "hubspot_support_ticket_triage",
        "hubspot_campaign_analytics_hud",
        "salesforce_account_brief",
        "linear_sprint_issue_tracker",
        "airtable_relational_grid",
        "asana_project_milestones",
        "stripe_revenue_mrr_hud",
        "calendly_booking_scheduler",
        "docusign_contract_quote_vault",
        // F3 finance_ledger_pq
        "copilot_net_worth_ledger",
        "ynab_zero_based_budget",
        "splitwise_group_bills",
        "travelspend_multi_fx_budget",
        "receipt_ocr_expense_vault",
        "subscription_renewal_radar",
        "freelance_invoice_timelog",
        "tradingview_watchlist_portfolio",
        "debt_snowball_payoff",
        "pq_sovereign_recovery_wallet",
        // F4 health_fitness_bio
        "bevel_recovery_readiness",
        "strava_run_pace_log",
        "hevy_gym_sets_reps",
        "cronometer_macro_micro_log",
        "yuka_barcode_ingredient_scan",
        "waterllama_hydration_dial",
        "zero_fasting_window_timer",
        "headspace_calm_breathwork",
        "migraine_baro_symptom_log",
        "medication_pill_adherence",
        // F5 journal_calm_comms
        "stoic_mood_reflection_journal",
        "dayone_encrypted_photo_diary",
        "slack_calm_digest_inbox",
        "meeting_minutes_action_items",
        "loom_async_voice_brief",
        "family_chore_allowance_board",
        "birthday_relationship_radar",
        "event_rsvp_potluck_planner",
        "vcard_qr_identity_card",
        "grug_daily_affirmation_minimal",
        // F6 media_audio_creative
        "spotify_offline_audio_deck",
        "pocket_casts_podcast_queue",
        "not_boring_film_camera_hud",
        "luminar_exif_photo_sorter",
        "bandlab_beat_loop_pad",
        "letterboxd_media_watchlist",
        "wiser_15min_audio_reader",
        "paprika_handsfree_recipe_box",
        "supercook_pantry_recipe_matcher",
        "mockup_wireframe_play_canvas",
        // F7 travel_maps_weather
        "flighty_boarding_gate_tracker",
        "polarsteps_trip_footprint_log",
        "tripit_itinerary_timeline",
        "packpoint_smart_packing_list",
        "offline_trail_gpx_waypoints",
        "transit_commute_departures",
        "carrot_weather_baro_hud",
        "bouncie_vehicle_ev_log",
        "parking_pin_meter_timer",
        "stay_comparison_roadtrip_board",
        // F8 shopping_home_life
        "anylist_categorized_groceries",
        "pantry_fridge_expiry_tracker",
        "wardrobe_capsule_outfit_log",
        "home_warranty_serial_vault",
        "wishlist_price_drop_tracker",
        "gift_planner_per_person",
        "moving_box_qr_nfc_inventory",
        "plant_watering_light_care",
        "pet_feeding_vet_meds_log",
        "coffee_wine_tasting_journal",
        // F9 learning_music_study
        "anki_spaced_repetition_deck",
        "pingo_daily_language_drill",
        "quizlet_flash_match_study",
        "cornell_lecture_notes_quiz",
        "guitar_wiz_chord_practice_tuner",
        "reading_progress_book_notes",
        "chess_opening_puzzle_notebook",
        "exam_syllabus_countdown",
        "formula_unit_pocket_lab",
        "daily_stoic_quote_flash",
        // F10 iot_hardware_dev
        "apple_home_matter_room_grid",
        "home_assistant_lan_dashboard",
        "camscanner_ocr_pdf_desk",
        "ble_hr_cadence_sensor_deck",
        "acoustic_decibel_lux_lab",
        "github_mobile_pr_diff_studio",
        "datadog_grafana_ops_hud",
        "sqlite_json_table_inspector",
        "timezone_world_overlap_grid",
        "local_llm_thermal_kv_hud",
    ];

    #[test]
    fn catalog_contains_exact_100_unique_archetypes_across_10_families() {
        let all = list_app_archetype_specs(None);
        assert_eq!(all.len(), 100);

        let mut seen = HashSet::new();
        let mut by_family: BTreeMap<ArchetypeFamily, usize> = BTreeMap::new();
        for spec in &all {
            assert!(seen.insert(spec.id.clone()), "duplicate id {}", spec.id);
            *by_family.entry(spec.family).or_default() += 1;
            assert_eq!(spec.curated_next_steps.len(), 4);
            let cats: Vec<&str> = spec
                .curated_next_steps
                .iter()
                .map(|c| c.category.as_str())
                .collect();
            assert_eq!(
                cats,
                vec!["aesthetic", "add_object", "device_feature", "share_lock"]
            );
        }

        assert_eq!(by_family.len(), 10);
        for fam in ArchetypeFamily::ALL {
            assert_eq!(
                by_family.get(&fam).copied().unwrap_or(0),
                10,
                "family {fam:?} must contain exactly 10 archetypes"
            );
        }

        let actual_ids: Vec<&str> = all.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(actual_ids, EXPECTED_100_ARCHETYPE_IDS);
    }

    #[test]
    fn all_100_archetypes_pass_stage1_stage2_all4_themes_and_stage3_all5_viewports() {
        for &archetype_id in &EXPECTED_100_ARCHETYPE_IDS {
            let receipt = recall_app_archetype_bundle(&RecallArchetypeRequest {
                archetype_id: archetype_id.to_string(),
                device_group: Some("dg1_iphone_pro_metal".to_string()),
                ..Default::default()
            })
            .unwrap_or_else(|e| panic!("failed to recall '{archetype_id}': {e}"));

            let oracle = run_full_ui_validation_oracle(
                &receipt.bundle,
                Some(&receipt.resolved_theme),
                Some(&receipt.style_genome),
            );
            assert!(
                oracle.ok,
                "archetype '{archetype_id}' failed oracle: {:?}",
                oracle.errors
            );
            assert!(oracle.stage1_schema_ok);
            assert!(oracle.stage2_wcag_ok);
            assert!(oracle.stage3_geometry_ok);
            assert_eq!(oracle.viewports_passed, 5);
            assert_eq!(oracle.theme_reports.len(), 4);
            assert!(
                oracle.min_contrast_ratio.unwrap_or(0.0) >= WCAG_AA_UI_ACCENT_CONTRAST_MIN,
                "archetype '{archetype_id}' min contrast too low: {:?}",
                oracle.min_contrast_ratio
            );
        }
    }

    #[test]
    fn oklch_roundtrip_all_10_palettes_and_all_color_tunes_preserve_wcag_floors() {
        // Verify pure-Rust sRGB <-> Oklab <-> OKLCH round-trip fidelity on canonical colors.
        for hex in [
            "#0F766E", "#2563EB", "#D97706", "#E11D48", "#10B981", "#FFFFFF", "#000000",
        ] {
            let c = OklchColor::from_hex(hex).expect("parse hex");
            let back = c.to_hex_gamut_mapped();
            let (r1, g1, b1) = parse_hex_rgb(hex).unwrap();
            let (r2, g2, b2) = parse_hex_rgb(&back).unwrap();
            assert!(
                r1.abs_diff(r2) <= 1 && g1.abs_diff(g2) <= 1 && b1.abs_diff(b2) <= 1,
                "OKLCH roundtrip drift for {hex} -> {back}"
            );
        }

        let base_receipt = recall_app_archetype_bundle(&RecallArchetypeRequest {
            archetype_id: "tiimo_visual_timeline".to_string(),
            ..Default::default()
        })
        .expect("recall base");

        let all_tunes = [
            "warmer",
            "cooler",
            "darker",
            "lighter",
            "calmer",
            "vivid",
            "oled_black",
            "warm_paper",
            "contrast_aa",
            "contrast_aaa",
            "material_you_sync",
            "#FF00AA",
            "#111111",
            "#F9FAFB",
            "#0F766E",
        ];

        for preset in PalettePreset::ALL {
            let mut style = StyleGenome::from_defaults(
                preset,
                FontPairGenome::SystemClean,
                LayoutDensity::Cozy,
                CornerRadiusPreset::Soft,
            );
            let tokens = style.resolve_theme_tokens();
            let expected_text_min = if preset.requires_aaa_default() {
                7.0
            } else {
                4.5
            };
            assert!(
                tokens.min_text_contrast_ratio >= expected_text_min,
                "preset {preset:?} text contrast {} < {expected_text_min}",
                tokens.min_text_contrast_ratio
            );

            for tune in all_tunes {
                let op = ColorTuneOp::parse(tune).expect("parse tune");
                let mut tuned = style.clone();
                tuned.apply_color_tune(&op);
                let resolved = tuned.resolve_theme_tokens();
                let req_floor = if resolved.wcag_aaa_enforced { 7.0 } else { 4.5 };
                assert!(
                    resolved.min_text_contrast_ratio >= req_floor,
                    "preset {preset:?} + tune '{tune}' text contrast {} < {req_floor}",
                    resolved.min_text_contrast_ratio
                );
                let mut b = base_receipt.bundle.clone();
                b.accent_hex = Some(resolved.accent_hex.clone());
                rewrite_progress_bar_accents(&mut b.ui_tree, &resolved.accent_hex);
                let oracle = run_full_ui_validation_oracle(&b, Some(&resolved), Some(&tuned));
                assert!(
                    oracle.ok,
                    "preset {preset:?} + tune '{tune}' failed oracle: {:?}",
                    oracle.errors
                );
            }
            style.apply_color_tune(&ColorTuneOp::ContrastAaa);
            assert!(style.resolve_theme_tokens().min_text_contrast_ratio >= 7.0);
        }
    }

    #[test]
    fn all_22_sculpt_object_actions_targets_and_undo_preserve_stage1_to_3_validity() {
        let (mut session, _) = SculptSession::from_archetype(&RecallArchetypeRequest {
            archetype_id: "hubspot_crm_deal_pipeline".to_string(),
            device_group: Some("dg4_android_flagship_qcom".to_string()),
            ..Default::default()
        })
        .expect("init session");

        let initial_bundle = session.bundle.clone();
        let initial_style = session.style_genome.clone();

        // Exercise every target selector (`global`, `selected`, `slot:<name>`, `type:<kind>`)
        // and all 21 mutating actions + `undo`.
        let steps: Vec<UiSculptRequest> = vec![
            UiSculptRequest {
                target: Some("selected".into()),
                selected_slot: Some("primary_chart".into()),
                object_action: Some("move_top".into()),
                ..Default::default()
            },
            UiSculptRequest {
                target: Some("slot:hero_kpi".into()),
                object_action: Some("move_bottom".into()),
                ..Default::default()
            },
            UiSculptRequest {
                target: Some("slot:hero_kpi".into()),
                relative_to_slot: Some("primary_chart".into()),
                object_action: Some("move_before".into()),
                ..Default::default()
            },
            UiSculptRequest {
                target: Some("slot:hero_kpi".into()),
                relative_to_slot: Some("primary_chart".into()),
                object_action: Some("move_after".into()),
                ..Default::default()
            },
            UiSculptRequest {
                target: Some("type:grid".into()),
                object_action: Some("resize_wide".into()),
                ..Default::default()
            },
            UiSculptRequest {
                target: Some("type:grid".into()),
                object_action: Some("resize_compact".into()),
                ..Default::default()
            },
            UiSculptRequest {
                target: Some("slot:hero_kpi".into()),
                object_action: Some("set_columns_2".into()),
                ..Default::default()
            },
            UiSculptRequest {
                target: Some("slot:hero_kpi".into()),
                object_action: Some("set_columns_1".into()),
                ..Default::default()
            },
            UiSculptRequest {
                target: Some("slot:primary_chart".into()),
                object_action: Some("swap_to_progress".into()),
                new_label: Some("Pipeline Quota Progress".into()),
                ..Default::default()
            },
            UiSculptRequest {
                target: Some("slot:primary_chart".into()),
                object_action: Some("swap_to_chart".into()),
                new_label: Some("Pipeline Trend".into()),
                ..Default::default()
            },
            UiSculptRequest {
                target: Some("slot:primary_chart".into()),
                object_action: Some("swap_to_grid".into()),
                ..Default::default()
            },
            UiSculptRequest {
                target: Some("slot:primary_chart".into()),
                object_action: Some("swap_to_checklist".into()),
                ..Default::default()
            },
            UiSculptRequest {
                target: Some("global".into()),
                object_action: Some("add_timer".into()),
                new_label: Some("Call Prep Timer".into()),
                ..Default::default()
            },
            UiSculptRequest {
                target: Some("global".into()),
                object_action: Some("add_chart".into()),
                new_label: Some("Stage Conversion".into()),
                ..Default::default()
            },
            UiSculptRequest {
                target: Some("global".into()),
                object_action: Some("add_metric".into()),
                new_label: Some("Win Rate".into()),
                ..Default::default()
            },
            UiSculptRequest {
                target: Some("global".into()),
                object_action: Some("add_checklist".into()),
                new_label: Some("Discovery Steps".into()),
                ..Default::default()
            },
            UiSculptRequest {
                target: Some("global".into()),
                object_action: Some("add_scanner".into()),
                new_label: Some("Business Card OCR".into()),
                ..Default::default()
            },
            UiSculptRequest {
                target: Some("global".into()),
                object_action: Some("add_export_csv".into()),
                new_label: Some("Quarterly CRM CSV".into()),
                ..Default::default()
            },
            UiSculptRequest {
                target: Some("slot:quick_add".into()),
                object_action: Some("relabel".into()),
                new_label: Some("Fast Deal Entry".into()),
                font_pair: Some("swiss_finance".into()),
                font_scale_delta: Some(0.10),
                density: Some("cozy".into()),
                radius: Some("pill_soft".into()),
                ..Default::default()
            },
            UiSculptRequest {
                target: Some("slot:filter_bar".into()),
                object_action: Some("duplicate".into()),
                ..Default::default()
            },
            UiSculptRequest {
                target: Some("slot:bottom_cta".into()),
                object_action: Some("hide".into()),
                ..Default::default()
            },
        ];

        for (step_idx, step) in steps.iter().enumerate() {
            let receipt = session.sculpt(step).unwrap_or_else(|e| {
                panic!(
                    "sculpt step {step_idx} ({:?}) failed: {e}",
                    step.object_action
                )
            });
            let oracle = run_full_ui_validation_oracle(
                &receipt.bundle,
                Some(&receipt.resolved_theme),
                Some(&receipt.style_genome),
            );
            assert!(
                oracle.ok,
                "sculpt step {step_idx} ({:?}) failed oracle: {:?}",
                step.object_action, oracle.errors
            );
            assert_eq!(receipt.next_step_suggestions.len(), 4);
        }

        // Undo every single step back to the exact initial bundle & style genome!
        for _ in 0..steps.len() {
            let undo_receipt = session
                .sculpt(&UiSculptRequest {
                    object_action: Some("undo".into()),
                    ..Default::default()
                })
                .expect("undo step");
            assert!(undo_receipt.undone);
            let oracle = run_full_ui_validation_oracle(
                &undo_receipt.bundle,
                Some(&undo_receipt.resolved_theme),
                Some(&undo_receipt.style_genome),
            );
            assert!(oracle.ok, "undo failed oracle: {:?}", oracle.errors);
        }

        assert_eq!(session.bundle, initial_bundle);
        assert_eq!(session.style_genome, initial_style);
    }

    #[test]
    fn honest_device_capability_activation_and_degradation_across_4_device_groups() {
        let all_device_groups = [
            "dg1_iphone_pro_metal",
            "dg4_android_flagship_qcom",
            "dg7_android_budget_4gb",
            "dg11_web_webgpu_128m",
        ];

        let requested = &[
            DF::LiveActivityDynamicIsland,
            DF::CoreHaptics,
            DF::AppleVisionOcr,
            DF::CoreMotionBarometer,
            DF::SecureEnclavePq,
            DF::MaterialYouDynamicColor,
            DF::MlKitBarcodeOcr,
            DF::FoldableDualPane,
            DF::HealthConnectBleGatt,
            DF::NfcNdefTrigger,
            DF::StrongBoxKeystore,
            DF::OfflineSttVoice,
            DF::WebGpuStudioGrid,
            DF::LocalEncryptedSwzip,
        ];

        let ios = resolve_device_capabilities(all_device_groups[0], requested);
        assert!(ios.active_features.contains(&DF::LiveActivityDynamicIsland));
        assert!(ios.active_features.contains(&DF::CoreHaptics));
        assert!(ios.active_features.contains(&DF::AppleVisionOcr));
        assert!(ios.active_features.contains(&DF::CoreMotionBarometer));
        assert!(ios.active_features.contains(&DF::SecureEnclavePq));
        assert!(ios.degraded_features.contains(&DF::MaterialYouDynamicColor));
        assert!(ios.degraded_features.contains(&DF::StrongBoxKeystore));
        assert!(ios.degraded_features.contains(&DF::WebGpuStudioGrid));

        let android_flag = resolve_device_capabilities(all_device_groups[1], requested);
        assert!(android_flag
            .active_features
            .contains(&DF::MaterialYouDynamicColor));
        assert!(android_flag.active_features.contains(&DF::MlKitBarcodeOcr));
        assert!(android_flag.active_features.contains(&DF::FoldableDualPane));
        assert!(android_flag
            .active_features
            .contains(&DF::HealthConnectBleGatt));
        assert!(android_flag.active_features.contains(&DF::NfcNdefTrigger));
        assert!(android_flag
            .active_features
            .contains(&DF::StrongBoxKeystore));
        assert!(android_flag
            .degraded_features
            .contains(&DF::LiveActivityDynamicIsland));
        assert!(android_flag
            .degraded_features
            .contains(&DF::SecureEnclavePq));

        let android_budget = resolve_device_capabilities(all_device_groups[2], requested);
        assert!(android_budget
            .active_features
            .contains(&DF::MaterialYouDynamicColor));
        assert!(android_budget
            .active_features
            .contains(&DF::MlKitBarcodeOcr));
        assert!(android_budget
            .degraded_features
            .contains(&DF::NfcNdefTrigger));
        assert!(android_budget
            .degraded_features
            .contains(&DF::StrongBoxKeystore));
        assert!(android_budget
            .degraded_features
            .contains(&DF::FoldableDualPane));
        assert!(android_budget
            .degraded_features
            .contains(&DF::HealthConnectBleGatt));

        let web = resolve_device_capabilities(all_device_groups[3], requested);
        assert!(web.active_features.contains(&DF::WebGpuStudioGrid));
        assert!(web.active_features.contains(&DF::LocalEncryptedSwzip));
        assert!(web.degraded_features.contains(&DF::OfflineSttVoice));
        assert!(web.degraded_features.contains(&DF::NfcNdefTrigger));
        assert!(web
            .degraded_features
            .contains(&DF::LiveActivityDynamicIsland));
        assert!(web.degraded_features.contains(&DF::StrongBoxKeystore));

        // Recall an app on Web (no_stt) and confirm HUD does NOT emit VoicePromptButton.
        let web_app = recall_app_archetype_bundle(&RecallArchetypeRequest {
            archetype_id: "pq_sovereign_recovery_wallet".to_string(),
            device_group: Some("dg11_web_webgpu_128m".to_string()),
            ..Default::default()
        })
        .expect("recall on web");
        assert!(!node_matches_type(
            &web_app.bundle.ui_tree,
            "voicepromptbutton"
        ));
        let web_oracle = run_full_ui_validation_oracle(
            &web_app.bundle,
            Some(&web_app.resolved_theme),
            Some(&web_app.style_genome),
        );
        assert!(web_oracle.ok, "web oracle failed: {:?}", web_oracle.errors);
    }

    #[test]
    fn multi_hop_one_click_suggestion_cascade_passes_stage1_to_3_at_every_hop_and_undoes_cleanly() {
        let (mut session, recall_receipt) =
            SculptSession::from_archetype(&RecallArchetypeRequest {
                archetype_id: "bevel_recovery_readiness".to_string(),
                device_group: Some("dg1_iphone_pro_metal".to_string()),
                ..Default::default()
            })
            .expect("recall bevel");

        assert_eq!(recall_receipt.next_step_suggestions.len(), 4);
        for (i, chip) in recall_receipt.next_step_suggestions.iter().enumerate() {
            assert_eq!(chip.index, (i + 1) as u8);
            assert!(!chip.id.is_empty());
            assert!(!chip.label.is_empty());
            assert!(!chip.subtitle.is_empty());
            assert_eq!(chip.tool_name, "sculpt_ui_surface");
            assert!(chip.tool_args.is_object());
        }

        let recall_oracle = run_full_ui_validation_oracle(
            &recall_receipt.bundle,
            Some(&recall_receipt.resolved_theme),
            Some(&recall_receipt.style_genome),
        );
        assert!(
            recall_oracle.ok,
            "recall hop failed: {:?}",
            recall_oracle.errors
        );

        // Hop 1: click chip 1 (Aesthetic)
        let t0 = Instant::now();
        let hop1 = session.apply_one_click_index(1).expect("click chip 1");
        let hop1_elapsed = t0.elapsed();
        assert_eq!(hop1.next_step_suggestions.len(), 4);
        assert_ne!(hop1.bundle.version, recall_receipt.bundle.version);
        let hop1_oracle = run_full_ui_validation_oracle(
            &hop1.bundle,
            Some(&hop1.resolved_theme),
            Some(&hop1.style_genome),
        );
        assert!(
            hop1_oracle.ok,
            "hop 1 failed oracle: {:?}",
            hop1_oracle.errors
        );
        assert!(
            hop1_elapsed.as_millis() < 50,
            "1-click chip execution unexpectedly slow: {hop1_elapsed:?}"
        );

        // Hop 2: click chip 2 (Add Object)
        let hop2 = session.apply_one_click_index(2).expect("click chip 2");
        assert_eq!(hop2.next_step_suggestions.len(), 4);
        let hop2_oracle = run_full_ui_validation_oracle(
            &hop2.bundle,
            Some(&hop2.resolved_theme),
            Some(&hop2.style_genome),
        );
        assert!(
            hop2_oracle.ok,
            "hop 2 failed oracle: {:?}",
            hop2_oracle.errors
        );

        // Hop 3: click chip 3 (Device Feature)
        let hop3 = session.apply_one_click_index(3).expect("click chip 3");
        assert_eq!(hop3.next_step_suggestions.len(), 4);
        assert!(
            hop3.next_step_suggestions[2].device_feature_tag.is_some(),
            "device_feature chip must expose device_feature_tag"
        );
        let hop3_oracle = run_full_ui_validation_oracle(
            &hop3.bundle,
            Some(&hop3.resolved_theme),
            Some(&hop3.style_genome),
        );
        assert!(
            hop3_oracle.ok,
            "hop 3 failed oracle: {:?}",
            hop3_oracle.errors
        );

        // Hop 4: click chip 4 (Share/Lock)
        let hop4 = session.apply_one_click_index(4).expect("click chip 4");
        assert_eq!(hop4.next_step_suggestions.len(), 4);
        let hop4_oracle = run_full_ui_validation_oracle(
            &hop4.bundle,
            Some(&hop4.resolved_theme),
            Some(&hop4.style_genome),
        );
        assert!(
            hop4_oracle.ok,
            "hop 4 failed oracle: {:?}",
            hop4_oracle.errors
        );

        // Verify fresh follow-up chips evolved across the cascade (chip 2 should not repeat add_timer
        // once a timer is already present on the canvas).
        assert_ne!(
            recall_receipt.next_step_suggestions[1].id,
            hop2.next_step_suggestions[1].id
        );

        // 1-tap Undo reverses hop 4 -> hop 3 and stays Stage 1–3 valid!
        let undone = session
            .sculpt(&UiSculptRequest {
                object_action: Some("undo".into()),
                ..Default::default()
            })
            .expect("1-tap undo");
        assert!(undone.undone);
        assert_eq!(undone.bundle, hop3.bundle);
        let undo_oracle = run_full_ui_validation_oracle(
            &undone.bundle,
            Some(&undone.resolved_theme),
            Some(&undone.style_genome),
        );
        assert!(
            undo_oracle.ok,
            "undo failed oracle: {:?}",
            undo_oracle.errors
        );
    }

    #[test]
    fn headless_oracle_honestly_catches_broken_contrast_and_cramped_geometry() {
        let mut broken = recall_app_archetype_bundle(&RecallArchetypeRequest {
            archetype_id: "tiimo_visual_timeline".to_string(),
            ..Default::default()
        })
        .expect("recall")
        .bundle;

        // Inject low-contrast accent + non-wrapping 8-button HStack squeezing below 48dp touch target!
        broken.accent_hex = Some("#1E293B".to_string());
        if let UiNode::VStack { children, .. } = &mut broken.ui_tree {
            let cramped_buttons: Vec<UiNode> = (0..8)
                .map(|i| UiNode::Button {
                    id: format!("cramped_btn_{i}"),
                    label: format!("Btn {i}"),
                    action_id: "act_compute_summary".to_string(),
                    style: None,
                })
                .collect();
            children.push(UiNode::HStack {
                id: "cramped_bar".to_string(),
                spacing: Some(4),
                wrap_on_compact: Some(false),
                children: cramped_buttons,
            });
        }

        let oracle = run_full_ui_validation_oracle(&broken, None, None);
        assert!(!oracle.ok);
        assert!(
            !oracle.stage2_wcag_ok,
            "expected Stage 2 to catch bad contrast & HStack squeeze"
        );
        assert!(
            !oracle.stage3_geometry_ok,
            "expected Stage 3 to catch <48dp touch targets & text overflow on compact Android"
        );

        // Unknown / hallucinated archetype IDs must fail closed (never silently fallback).
        let err = recall_app_archetype_bundle(&RecallArchetypeRequest {
            archetype_id: "nonexistent_app_xyz".to_string(),
            ..Default::default()
        })
        .expect_err("unknown archetype must be rejected");
        assert!(matches!(err, AppArchetypeError::UnknownArchetype { .. }));
        assert_eq!(resolve_archetype_id_fuzzy("nonexistent_app_xyz"), None);
        assert_eq!(
            resolve_archetype_id_fuzzy("Tiimo visual timeline"),
            Some("tiimo_visual_timeline")
        );
    }

    #[test]
    fn rust_layout_001_nested_pane_grid_uses_local_width_on_840dp_foldable_and_1024px_web() {
        let base_bundle = recall_app_archetype_bundle(&RecallArchetypeRequest {
            archetype_id: "hubspot_crm_deal_pipeline".to_string(),
            ..Default::default()
        })
        .expect("recall base bundle")
        .bundle;

        let make_4_metric_grid = |cols: ResponsiveColumns| UiNode::Grid {
            id: "nested_kpi_grid".to_string(),
            columns: Some(cols),
            min_item_width: Some(140.0),
            spacing: Some(12.0),
            spans: None,
            children: (0..4)
                .map(|i| UiNode::Metric {
                    id: format!("grid_tile_{i}"),
                    label: format!("KPI {i}"),
                    value_key: "pipeline_total".to_string(),
                    unit: Some("USD".to_string()),
                    trend_key: None,
                })
                .collect(),
        };

        // Dual-pane bundle (2 top-level slots -> wide_two_col on >= 840dp/px).
        let mut dual_pane_default = base_bundle.clone();
        dual_pane_default.ui_tree = UiNode::VStack {
            id: "root_dual".to_string(),
            spacing: Some(12),
            children: vec![
                UiNode::Card {
                    id: "left_pane".to_string(),
                    title: "Left Pane".to_string(),
                    subtitle: None,
                    children: vec![make_4_metric_grid(ResponsiveColumns {
                        compact: 1,
                        flagship: 2,
                        foldable: 3,
                        tablet: 4,
                    })],
                },
                UiNode::Card {
                    id: "right_pane".to_string(),
                    title: "Right Pane".to_string(),
                    subtitle: None,
                    children: vec![UiNode::Text {
                        id: "right_summary".to_string(),
                        content: "Detail cockpit summary".to_string(),
                        style: None,
                    }],
                },
            ],
        };

        let mut dual_pane_2col_compact = dual_pane_default.clone();
        dual_pane_2col_compact.ui_tree = UiNode::VStack {
            id: "root_dual_2c".to_string(),
            spacing: Some(12),
            children: vec![
                UiNode::Card {
                    id: "left_pane".to_string(),
                    title: "Left Pane".to_string(),
                    subtitle: None,
                    children: vec![make_4_metric_grid(ResponsiveColumns {
                        compact: 2,
                        flagship: 2,
                        foldable: 3,
                        tablet: 4,
                    })],
                },
                UiNode::Card {
                    id: "right_pane".to_string(),
                    title: "Right Pane".to_string(),
                    subtitle: None,
                    children: vec![UiNode::Text {
                        id: "right_summary".to_string(),
                        content: "Detail cockpit summary".to_string(),
                        style: None,
                    }],
                },
            ],
        };

        // 1) 840dp Foldable dual-pane split (`col_w = 386dp`, Card `inner_w = 358dp` < 390dp).
        //    Before RUST-LAYOUT-001 fix: passed root 840dp -> 4 cramped ~80.5dp columns!
        //    After fix: resolves strictly from local container width (`1` col or `2` cols, >= 140dp).
        let foldable_840 = CanonicalViewportProfile {
            name: "foldable_840dp_dual_pane",
            platform: ViewportPlatform::Android,
            width: 840.0,
            height: 840.0,
            safe_area: SafeAreaInsets {
                top: 28.0,
                bottom: 20.0,
                leading: 16.0,
                trailing: 16.0,
            },
            font_scale: 1.0,
            is_rtl: false,
        };
        let pages_840 = project_bundle_to_viewport_pages(&dual_pane_default, &foldable_840, None);
        assert!(!pages_840.is_empty());
        for page in &pages_840 {
            let audit = audit_rendered_viewport_geometry(page);
            assert!(
                audit.passed,
                "840dp foldable dual-pane failed geometry audit: {:?}",
                audit.violations
            );
        }
        let tiles_840: Vec<&RenderedLayoutNode> = pages_840
            .iter()
            .flat_map(|p| p.nodes.iter())
            .filter(|n| n.id.starts_with("grid_tile_"))
            .collect();
        assert_eq!(tiles_840.len(), 4);
        let distinct_x_840: BTreeSet<i32> = tiles_840.iter().map(|t| t.x.round() as i32).collect();
        assert_eq!(
            distinct_x_840.len(),
            1,
            "840dp dual-pane card (358dp inner_w) with compact=1 must stack to 1 col, got xs={distinct_x_840:?}"
        );
        for t in &tiles_840 {
            assert!(
                t.width >= 140.0,
                "tile '{}' squeezed below min_item_width (got {}dp)",
                t.id,
                t.width
            );
        }

        let pages_840_2c =
            project_bundle_to_viewport_pages(&dual_pane_2col_compact, &foldable_840, None);
        let tiles_840_2c: Vec<&RenderedLayoutNode> = pages_840_2c
            .iter()
            .flat_map(|p| p.nodes.iter())
            .filter(|n| n.id.starts_with("grid_tile_"))
            .collect();
        let distinct_x_840_2c: BTreeSet<i32> =
            tiles_840_2c.iter().map(|t| t.x.round() as i32).collect();
        assert_eq!(
            distinct_x_840_2c.len(),
            2,
            "840dp dual-pane card (358dp inner_w) with compact=2 must resolve to 2 cols (never 4), got xs={distinct_x_840_2c:?}"
        );
        for t in &tiles_840_2c {
            assert!(
                t.width >= 140.0,
                "840dp 2-col tile '{}' below 140dp floor (got {}dp)",
                t.id,
                t.width
            );
        }

        // 2) 1024px Web dual-pane split (`col_w = 494px`, Card `inner_w = 466px` -> Flagship 2 cols).
        //    Before RUST-LAYOUT-001 fix: passed root 1024px -> 4 cramped ~107.5px columns!
        //    After fix: cleanly resolves 2 columns × 2 rows with ~227px per tile (>= 140px).
        let web_1024 = CanonicalViewportProfile {
            name: "web_1024px_dual_pane",
            platform: ViewportPlatform::Web,
            width: 1024.0,
            height: 768.0,
            safe_area: SafeAreaInsets::default(),
            font_scale: 1.0,
            is_rtl: false,
        };
        let pages_1024 = project_bundle_to_viewport_pages(&dual_pane_default, &web_1024, None);
        for page in &pages_1024 {
            let audit = audit_rendered_viewport_geometry(page);
            assert!(
                audit.passed,
                "1024px web dual-pane failed geometry audit: {:?}",
                audit.violations
            );
        }
        let tiles_1024: Vec<&RenderedLayoutNode> = pages_1024
            .iter()
            .flat_map(|p| p.nodes.iter())
            .filter(|n| n.id.starts_with("grid_tile_"))
            .collect();
        assert_eq!(tiles_1024.len(), 4);
        let distinct_x_1024: BTreeSet<i32> =
            tiles_1024.iter().map(|t| t.x.round() as i32).collect();
        let distinct_y_1024: BTreeSet<i32> =
            tiles_1024.iter().map(|t| t.y.round() as i32).collect();
        assert_eq!(
            distinct_x_1024.len(),
            2,
            "1024px web dual-pane card (466px inner_w) must resolve to 2 cols (never 4), got xs={distinct_x_1024:?}"
        );
        assert_eq!(
            distinct_y_1024.len(),
            2,
            "4 tiles in 2 cols must form 2 rows"
        );
        for t in &tiles_1024 {
            assert!(
                t.width >= 200.0,
                "1024px web dual-pane tile '{}' should be ~227px, got {}px",
                t.id,
                t.width
            );
        }

        // 3) Wide single-pane Bento canvases MUST still preserve full 3-column (840dp) and
        //    4-column (1024px) Bento grids when the Grid owns the full wide canvas!
        let mut wide_bento = base_bundle;
        wide_bento.ui_tree = make_4_metric_grid(ResponsiveColumns {
            compact: 1,
            flagship: 2,
            foldable: 3,
            tablet: 4,
        });

        let foldable_840_full = CanonicalViewportProfile {
            name: "foldable_840dp_full_bento",
            platform: ViewportPlatform::Android,
            width: 840.0,
            height: 840.0,
            safe_area: SafeAreaInsets::default(),
            font_scale: 1.0,
            is_rtl: false,
        };
        let pages_wide_840 =
            project_bundle_to_viewport_pages(&wide_bento, &foldable_840_full, None);
        let tiles_wide_840: Vec<&RenderedLayoutNode> = pages_wide_840
            .iter()
            .flat_map(|p| p.nodes.iter())
            .filter(|n| n.id.starts_with("grid_tile_"))
            .collect();
        let distinct_x_wide_840: BTreeSet<i32> =
            tiles_wide_840.iter().map(|t| t.x.round() as i32).collect();
        assert_eq!(
            distinct_x_wide_840.len(),
            3,
            "840dp full-width Bento canvas must preserve 3 columns, got xs={distinct_x_wide_840:?}"
        );

        let pages_wide_1024 = project_bundle_to_viewport_pages(&wide_bento, &web_1024, None);
        let tiles_wide_1024: Vec<&RenderedLayoutNode> = pages_wide_1024
            .iter()
            .flat_map(|p| p.nodes.iter())
            .filter(|n| n.id.starts_with("grid_tile_"))
            .collect();
        let distinct_x_wide_1024: BTreeSet<i32> =
            tiles_wide_1024.iter().map(|t| t.x.round() as i32).collect();
        assert_eq!(
            distinct_x_wide_1024.len(),
            4,
            "1024px full-width Bento canvas must preserve all 4 columns, got xs={distinct_x_wide_1024:?}"
        );
        for t in &tiles_wide_1024 {
            assert!(t.width >= 220.0);
        }
    }

    #[test]
    fn spatial_canvas_modes_serde_full_pixel_92pct_budget_and_wide_bento_columns() {
        let expected_wires = [
            (SpatialCanvasMode::FullBento, "full_bento"),
            (SpatialCanvasMode::CompactStack, "compact_stack"),
            (SpatialCanvasMode::SplitCockpit, "split_cockpit"),
            (SpatialCanvasMode::ImmersiveFocus, "immersive_focus"),
            (SpatialCanvasMode::PipelineFlow, "pipeline_flow"),
        ];
        assert_eq!(SpatialCanvasMode::ALL.len(), 5);
        for (mode, wire) in expected_wires {
            assert_eq!(mode.as_str(), wire);
            assert_eq!(SpatialCanvasMode::parse(wire), Some(mode));
            let serialized = serde_json::to_string(&mode).expect("serialize spatial mode");
            assert_eq!(serialized, format!("\"{wire}\""));
            let roundtrip: SpatialCanvasMode =
                serde_json::from_str(&serialized).expect("deserialize spatial mode");
            assert_eq!(roundtrip, mode);
        }

        // Phones, foldables, tablets, and desktop viewports.
        let viewports = [
            ("mini_320x480", 320.0_f32, 480.0_f32),
            ("compact_android_360x800", 360.0, 800.0),
            ("iphone_se_375x667", 375.0, 667.0),
            ("flagship_ios_393x852", 393.0, 852.0),
            ("pro_max_430x932", 430.0, 932.0),
            ("foldable_700x840", 700.0, 840.0),
            ("foldable_840x840", 840.0, 840.0),
            ("tablet_1024x768", 1024.0, 768.0),
            ("desktop_1280x800", 1280.0, 800.0),
        ];

        for &(vp_name, w, h) in &viewports {
            for mode in SpatialCanvasMode::ALL {
                let collapsed = resolve_spatial_canvas_budget(w, h, mode, true);
                let expanded = resolve_spatial_canvas_budget(w, h, mode, false);

                assert!(
                    collapsed.meets_full_pixel_target,
                    "{vp_name} mode {:?} collapsed ratio {:.4} failed >= 92% target",
                    mode, collapsed.usable_content_ratio
                );
                assert!(
                    collapsed.usable_content_ratio >= FULL_PIXEL_MIN_USABLE_AREA_RATIO,
                    "{vp_name} mode {:?} collapsed ratio {:.4} < 0.92",
                    mode,
                    collapsed.usable_content_ratio
                );
                assert!(
                    collapsed.usable_content_ratio > expanded.usable_content_ratio,
                    "{vp_name} mode {:?} collapsed ({:.4}) must reclaim area over expanded ({:.4})",
                    mode,
                    collapsed.usable_content_ratio,
                    expanded.usable_content_ratio
                );

                if mode == SpatialCanvasMode::ImmersiveFocus {
                    assert!(
                        collapsed.usable_content_ratio >= 0.95,
                        "{vp_name} immersive_focus collapsed ratio {:.4} < 0.95",
                        collapsed.usable_content_ratio
                    );
                    assert_eq!(collapsed.bento_columns, 1);
                    assert_eq!(collapsed.pane_count, 1);
                }
                if mode == SpatialCanvasMode::CompactStack {
                    assert_eq!(collapsed.bento_columns, 1);
                    assert_eq!(collapsed.pane_count, 1);
                }
                if w >= SPATIAL_BENTO_MULTICOL_MIN_WIDTH_PT {
                    match mode {
                        SpatialCanvasMode::FullBento => {
                            assert!(
                                (2..=4).contains(&collapsed.bento_columns),
                                "{vp_name} full_bento cols={} not in 2..=4",
                                collapsed.bento_columns
                            );
                        }
                        SpatialCanvasMode::SplitCockpit => {
                            assert_eq!(collapsed.pane_count, 2);
                            assert_eq!(collapsed.bento_columns, 2);
                            assert!(collapsed.primary_pane_width_pt >= 300.0);
                            assert!(collapsed.secondary_pane_width_pt >= 300.0);
                        }
                        SpatialCanvasMode::PipelineFlow => {
                            assert!((2..=3).contains(&collapsed.bento_columns));
                        }
                        SpatialCanvasMode::CompactStack | SpatialCanvasMode::ImmersiveFocus => {}
                    }
                } else if mode == SpatialCanvasMode::SplitCockpit {
                    assert_eq!(collapsed.pane_count, 1);
                    assert_eq!(collapsed.secondary_pane_width_pt, 0.0);
                }
            }
        }

        // Verify exact multi-column progression on >= 700pt FullBento canvases.
        assert_eq!(
            resolve_spatial_canvas_budget(700.0, 840.0, SpatialCanvasMode::FullBento, true)
                .bento_columns,
            2
        );
        assert_eq!(
            resolve_spatial_canvas_budget(840.0, 840.0, SpatialCanvasMode::FullBento, true)
                .bento_columns,
            3
        );
        assert_eq!(
            resolve_spatial_canvas_budget(1024.0, 768.0, SpatialCanvasMode::FullBento, true)
                .bento_columns,
            4
        );
        assert_eq!(
            resolve_spatial_canvas_budget(1280.0, 800.0, SpatialCanvasMode::FullBento, true)
                .bento_columns,
            4
        );
    }

    #[test]
    fn polymorphic_view_lenses_serde_and_sculpt_stage1_to_3_validation() {
        let expected_lenses = [
            (PolymorphicViewLens::KpiBento, "kpi_bento"),
            (PolymorphicViewLens::StructuredTable, "table"),
            (PolymorphicViewLens::KanbanBoard, "kanban"),
            (PolymorphicViewLens::CalendarTimeline, "timeline"),
            (PolymorphicViewLens::InteractiveChart, "chart"),
            (PolymorphicViewLens::QuickChecklist, "checklist"),
            (PolymorphicViewLens::CanonicalMarkdown, "canonical_md"),
        ];
        assert_eq!(PolymorphicViewLens::ALL.len(), 7);
        for (lens, wire) in expected_lenses {
            assert_eq!(lens.as_str(), wire);
            assert_eq!(PolymorphicViewLens::parse(wire), Some(lens));
            let serialized = serde_json::to_string(&lens).expect("serialize view lens");
            assert_eq!(serialized, format!("\"{wire}\""));
            let roundtrip: PolymorphicViewLens =
                serde_json::from_str(&serialized).expect("deserialize view lens");
            assert_eq!(roundtrip, lens);
        }

        // Backward compatibility: legacy `selfware_ui_oracle` JSONL payload without spatial_mode/view_lens.
        let legacy_req: UiSculptRequest =
            serde_json::from_str(r#"{"target":"selected","color_tune":"warmer"}"#)
                .expect("legacy UiSculptRequest JSON must deserialize");
        assert_eq!(legacy_req.spatial_mode, None);
        assert_eq!(legacy_req.view_lens, None);

        // New JSON payload including both optional fields.
        let spatial_req: UiSculptRequest = serde_json::from_str(
            r#"{"spatial_mode":"split_cockpit","view_lens":"canonical_md","density":"compact"}"#,
        )
        .expect("spatial UiSculptRequest JSON must deserialize");
        assert_eq!(spatial_req.spatial_mode.as_deref(), Some("split_cockpit"));
        assert_eq!(spatial_req.view_lens.as_deref(), Some("canonical_md"));

        let (mut session, _) = SculptSession::from_archetype(&RecallArchetypeRequest {
            archetype_id: "receipt_ocr_expense_vault".to_string(),
            device_group: Some("dg4_android_flagship_qcom".to_string()),
            ..Default::default()
        })
        .expect("init sculpt session");
        let initial_bundle = session.bundle.clone();
        let initial_style = session.style_genome.clone();

        let mut total_steps = 0usize;

        // Exercise all 5 spatial modes through live sculpting + full Stage 1-3 UI oracle.
        for mode in SpatialCanvasMode::ALL {
            let receipt = session
                .sculpt(&UiSculptRequest {
                    spatial_mode: Some(mode.as_str().to_string()),
                    ..Default::default()
                })
                .unwrap_or_else(|e| panic!("spatial_mode '{}' failed: {e}", mode.as_str()));
            total_steps += 1;
            assert_eq!(receipt.style_genome.spatial_mode, Some(mode));
            let oracle = run_full_ui_validation_oracle(
                &receipt.bundle,
                Some(&receipt.resolved_theme),
                Some(&receipt.style_genome),
            );
            assert!(
                oracle.ok,
                "spatial_mode '{}' failed Stage 1-3 oracle: {:?}",
                mode.as_str(),
                oracle.errors
            );
            assert_eq!(oracle.viewports_passed, 5);
        }

        // Exercise all 7 polymorphic data view lenses + combined mode/lens transitions.
        for (idx, lens) in PolymorphicViewLens::ALL.iter().copied().enumerate() {
            let mode = SpatialCanvasMode::ALL[idx % SpatialCanvasMode::ALL.len()];
            let receipt = session
                .sculpt(&UiSculptRequest {
                    spatial_mode: Some(mode.as_str().to_string()),
                    view_lens: Some(lens.as_str().to_string()),
                    ..Default::default()
                })
                .unwrap_or_else(|e| {
                    panic!(
                        "spatial_mode '{}' + view_lens '{}' failed: {e}",
                        mode.as_str(),
                        lens.as_str()
                    )
                });
            total_steps += 1;
            assert_eq!(receipt.style_genome.spatial_mode, Some(mode));
            assert_eq!(receipt.style_genome.view_lens, Some(lens));
            assert!(
                bundle_supports_view_lens(&receipt.bundle, lens),
                "bundle must structurally match active view_lens '{}'",
                lens.as_str()
            );
            let oracle = run_full_ui_validation_oracle(
                &receipt.bundle,
                Some(&receipt.resolved_theme),
                Some(&receipt.style_genome),
            );
            assert!(
                oracle.ok,
                "mode '{}' + lens '{}' failed Stage 1-3 oracle: {:?}",
                mode.as_str(),
                lens.as_str(),
                oracle.errors
            );
            assert!(oracle.stage1_schema_ok);
            assert!(oracle.stage2_wcag_ok);
            assert!(oracle.stage3_geometry_ok);
            assert_eq!(oracle.viewports_passed, 5);
        }

        // Undo every single step cleanly back to initial bundle and StyleGenome.
        for _ in 0..total_steps {
            let undone = session
                .sculpt(&UiSculptRequest {
                    object_action: Some("undo".to_string()),
                    ..Default::default()
                })
                .expect("undo spatial/lens step");
            assert!(undone.undone);
        }
        assert_eq!(session.bundle, initial_bundle);
        assert_eq!(session.style_genome, initial_style);
    }

    #[test]
    fn spatial_mode_and_view_lens_fail_closed_in_sculpt_and_stage1_oracle() {
        let (mut session, receipt) = SculptSession::from_archetype(&RecallArchetypeRequest {
            archetype_id: "tiimo_visual_timeline".to_string(),
            ..Default::default()
        })
        .expect("init session");

        let bad_mode_err = session
            .sculpt(&UiSculptRequest {
                spatial_mode: Some("hologram_3d".to_string()),
                ..Default::default()
            })
            .expect_err("unknown spatial_mode must fail closed");
        assert!(matches!(
            bad_mode_err,
            AppArchetypeError::UnknownSpatialMode { .. }
        ));

        let bad_lens_err = session
            .sculpt(&UiSculptRequest {
                view_lens: Some("mindmap_99".to_string()),
                ..Default::default()
            })
            .expect_err("unknown view_lens must fail closed");
        assert!(matches!(
            bad_lens_err,
            AppArchetypeError::UnknownViewLens { .. }
        ));

        // Even combined with `undo`, invalid spatial_mode must be rejected cleanly.
        let bad_undo_err = session
            .sculpt(&UiSculptRequest {
                object_action: Some("undo".to_string()),
                spatial_mode: Some("bogus_mode".to_string()),
                ..Default::default()
            })
            .expect_err("invalid spatial_mode paired with undo must fail closed");
        assert!(matches!(
            bad_undo_err,
            AppArchetypeError::UnknownSpatialMode { .. }
        ));

        // Stage 1 oracle must honestly reject a StyleGenome claiming `canonical_md` on a bundle
        // that contains no `UiNode::Markdown` node.
        let mut mismatched_style = receipt.style_genome.clone();
        mismatched_style.view_lens = Some(PolymorphicViewLens::CanonicalMarkdown);
        assert!(!bundle_supports_view_lens(
            &receipt.bundle,
            PolymorphicViewLens::CanonicalMarkdown
        ));
        let oracle = run_full_ui_validation_oracle(
            &receipt.bundle,
            Some(&receipt.resolved_theme),
            Some(&mismatched_style),
        );
        assert!(!oracle.ok);
        assert!(
            !oracle.stage1_schema_ok,
            "Stage 1 oracle must catch mismatched view_lens without matching widget"
        );
    }

    #[test]
    fn all_16_palettes_across_all_4_themes_pass_wcag_aa_aaa_with_zero_violations() {
        assert_eq!(PalettePreset::ALL.len(), 16);

        // Verify the 6 fresh palettes have exact wire names, polarities, AAA defaults, and serde roundtrip.
        let fresh_expectations = [
            (PalettePreset::NordicFrost, "nordic_frost", true, false),
            (PalettePreset::MatchaStudio, "matcha_studio", false, false),
            (
                PalettePreset::TerracottaClay,
                "terracotta_clay",
                true,
                false,
            ),
            (
                PalettePreset::DieterIndustrial,
                "dieter_industrial",
                false,
                false,
            ),
            (PalettePreset::CyberAcid, "cyber_acid", false, false),
            (PalettePreset::EinkMonochrome, "eink_monochrome", true, true),
        ];
        for (preset, wire, light_default, aaa_default) in fresh_expectations {
            assert_eq!(preset.as_str(), wire);
            assert_eq!(PalettePreset::parse(wire), Some(preset));
            assert_eq!(preset.is_light_default(), light_default);
            assert_eq!(preset.requires_aaa_default(), aaa_default);
            let encoded = serde_json::to_string(&preset).expect("serialize palette");
            assert_eq!(encoded, format!("\"{wire}\""));
            let decoded: PalettePreset =
                serde_json::from_str(&encoded).expect("deserialize palette");
            assert_eq!(decoded, preset);
        }

        // Verify every single one of the 16 palettes passes WCAG 2.1 AA/AAA across all 4 canonical themes
        // AND Stage 1-3 oracle across all 5 viewports with zero violations.
        let mut seen_wires = HashSet::new();
        for preset in PalettePreset::ALL {
            assert!(
                seen_wires.insert(preset.as_str()),
                "duplicate palette wire name '{}'",
                preset.as_str()
            );
            let receipt = recall_app_archetype_bundle(&RecallArchetypeRequest {
                archetype_id: "tiimo_visual_timeline".to_string(),
                palette: Some(preset.as_str().to_string()),
                ..Default::default()
            })
            .unwrap_or_else(|e| panic!("recall with palette '{}' failed: {e}", preset.as_str()));

            let tokens = &receipt.resolved_theme;
            assert_eq!(tokens.preset, preset);
            assert_eq!(
                tokens.polarity,
                if preset.is_light_default() {
                    "light"
                } else {
                    "dark"
                }
            );
            assert_eq!(tokens.wcag_aaa_enforced, preset.requires_aaa_default());
            assert_eq!(
                tokens.surface_material,
                Some(SurfaceMaterial::default_for_palette(preset))
            );
            let expected_text = if preset.requires_aaa_default() {
                WCAG_AAA_HC_A11Y_CONTRAST_MIN
            } else {
                WCAG_AA_BODY_CONTRAST_MIN
            };
            let expected_accent = if preset.requires_aaa_default() {
                WCAG_AAA_HC_A11Y_CONTRAST_MIN
            } else {
                WCAG_AA_UI_ACCENT_CONTRAST_MIN
            };
            assert!(
                tokens.min_text_contrast_ratio >= expected_text,
                "palette '{}' text contrast {} < {expected_text}",
                preset.as_str(),
                tokens.min_text_contrast_ratio
            );
            assert!(
                tokens.min_accent_contrast_ratio >= expected_accent,
                "palette '{}' accent contrast {} < {expected_accent}",
                preset.as_str(),
                tokens.min_accent_contrast_ratio
            );

            // Check every theme explicitly against layout_validator with zero violations.
            for theme in LayoutAuditTheme::ALL {
                let projected = tokens.project_bundle_for_theme(&receipt.bundle, theme);
                let audit = audit_micro_app_layout_guidelines(&projected, theme);
                assert!(
                    audit.passed && audit.violations.is_empty(),
                    "palette '{}' failed theme '{}': {:?}",
                    preset.as_str(),
                    theme.wire_name(),
                    audit.violations
                );
            }

            // Full Stage 1-3 oracle across all 4 themes and all 5 viewports.
            let oracle = run_full_ui_validation_oracle(
                &receipt.bundle,
                Some(tokens),
                Some(&receipt.style_genome),
            );
            assert!(
                oracle.ok && oracle.errors.is_empty(),
                "palette '{}' failed full Stage 1-3 oracle: {:?}",
                preset.as_str(),
                oracle.errors
            );
            assert_eq!(oracle.theme_reports.len(), 4);
            assert_eq!(oracle.viewports_passed, 5);
        }
    }

    #[test]
    fn all_6_surface_materials_roundtrip_defaults_sculpt_undo_backward_compat_and_stage1_to_3_oracle(
    ) {
        let expected_materials = [
            (
                SurfaceMaterial::MatteFlat,
                "matte_flat",
                1.0_f32,
                1.0_f32,
                0.0_f32,
            ),
            (
                SurfaceMaterial::FrostedGlass,
                "frosted_glass",
                0.75,
                4.0,
                18.0,
            ),
            (
                SurfaceMaterial::HairlineGrid,
                "hairline_grid",
                0.5,
                0.0,
                0.0,
            ),
            (
                SurfaceMaterial::TactileHardware,
                "tactile_hardware",
                1.5,
                3.0,
                0.0,
            ),
            (SurfaceMaterial::PaperGrain, "paper_grain", 1.0, 1.5, 0.0),
            (SurfaceMaterial::EinkFlat, "eink_flat", 1.25, 0.0, 0.0),
        ];
        assert_eq!(SurfaceMaterial::ALL.len(), 6);
        for (mat, wire, bw, elev, blur) in expected_materials {
            assert_eq!(mat.as_str(), wire);
            assert_eq!(SurfaceMaterial::parse(wire), Some(mat));
            assert!((mat.border_width_pt() - bw).abs() < 1e-6);
            assert!((mat.elevation_pt() - elev).abs() < 1e-6);
            assert!((mat.backdrop_blur_radius() - blur).abs() < 1e-6);
            let encoded = serde_json::to_string(&mat).expect("serialize surface material");
            assert_eq!(encoded, format!("\"{wire}\""));
            let decoded: SurfaceMaterial =
                serde_json::from_str(&encoded).expect("deserialize surface material");
            assert_eq!(decoded, mat);
        }
        assert_eq!(
            SurfaceMaterial::parse("glass"),
            Some(SurfaceMaterial::FrostedGlass)
        );
        assert_eq!(
            SurfaceMaterial::parse("e-ink"),
            Some(SurfaceMaterial::EinkFlat)
        );
        assert_eq!(SurfaceMaterial::parse("liquid_chrome"), None);

        // Verify palette -> default_for_palette mappings cover all 6 materials across the 16 palettes.
        let covered_defaults: HashSet<SurfaceMaterial> = PalettePreset::ALL
            .iter()
            .map(|&p| SurfaceMaterial::default_for_palette(p))
            .collect();
        assert_eq!(covered_defaults.len(), 6);
        assert_eq!(
            SurfaceMaterial::default_for_palette(PalettePreset::NordicFrost),
            SurfaceMaterial::FrostedGlass
        );
        assert_eq!(
            SurfaceMaterial::default_for_palette(PalettePreset::TerracottaClay),
            SurfaceMaterial::PaperGrain
        );
        assert_eq!(
            SurfaceMaterial::default_for_palette(PalettePreset::DieterIndustrial),
            SurfaceMaterial::TactileHardware
        );
        assert_eq!(
            SurfaceMaterial::default_for_palette(PalettePreset::EinkMonochrome),
            SurfaceMaterial::EinkFlat
        );

        // Backward compatibility: legacy JSON omitting `surface_material` deserializes cleanly
        // across ResolvedThemeTokens, StyleGenome, RecallArchetypeRequest, and UiSculptRequest.
        let legacy_recall_req: RecallArchetypeRequest =
            serde_json::from_str(r#"{"archetype":"tiimo_visual_timeline","palette":"warm_paper"}"#)
                .expect("legacy RecallArchetypeRequest without surface_material");
        assert_eq!(legacy_recall_req.surface_material, None);
        let legacy_recall = recall_app_archetype_bundle(&legacy_recall_req).expect("legacy recall");
        assert_eq!(legacy_recall.style_genome.surface_material, None);
        assert_eq!(
            legacy_recall.resolved_theme.surface_material,
            Some(SurfaceMaterial::PaperGrain)
        );

        let mut theme_json =
            serde_json::to_value(&legacy_recall.resolved_theme).expect("theme to value");
        theme_json
            .as_object_mut()
            .expect("theme object")
            .remove("surface_material");
        let legacy_tokens: ResolvedThemeTokens =
            serde_json::from_value(theme_json).expect("legacy ResolvedThemeTokens JSON");
        assert_eq!(legacy_tokens.surface_material, None);
        assert_eq!(
            legacy_tokens.effective_surface_material(),
            SurfaceMaterial::PaperGrain
        );

        let legacy_sculpt_req: UiSculptRequest =
            serde_json::from_str(r#"{"target":"global","color_tune":"warmer"}"#)
                .expect("legacy UiSculptRequest without surface_material");
        assert_eq!(legacy_sculpt_req.surface_material, None);

        // Exercise all 6 SurfaceMaterials through recall, sculpt, undo, and full Stage 1-3 oracle
        // across all 5 canonical viewports (`360x800`, `fontScale=2.0`, `393x852`, `1024x768`, RTL).
        let (mut session, initial_receipt) =
            SculptSession::from_archetype(&RecallArchetypeRequest {
                archetype_id: "hubspot_crm_deal_pipeline".to_string(),
                palette: Some("dieter_industrial".to_string()),
                surface_material: Some("tactile_hardware".to_string()),
                device_group: Some("dg3_ios_flagship_sme2".to_string()),
                ..Default::default()
            })
            .expect("recall with explicit palette and surface_material");
        assert_eq!(
            initial_receipt.style_genome.surface_material,
            Some(SurfaceMaterial::TactileHardware)
        );
        assert_eq!(
            initial_receipt.resolved_theme.surface_material,
            Some(SurfaceMaterial::TactileHardware)
        );

        let initial_bundle = session.bundle.clone();
        let initial_style = session.style_genome.clone();

        for mat in SurfaceMaterial::ALL {
            let receipt = session
                .sculpt(&UiSculptRequest {
                    target: Some("global".to_string()),
                    surface_material: Some(mat.as_str().to_string()),
                    ..Default::default()
                })
                .unwrap_or_else(|e| {
                    panic!("sculpt surface_material '{}' failed: {e}", mat.as_str())
                });
            assert_eq!(receipt.style_genome.surface_material, Some(mat));
            assert_eq!(receipt.resolved_theme.surface_material, Some(mat));
            assert!(receipt
                .applied_changes
                .iter()
                .any(|c| c == &format!("surface_material={}", mat.as_str())));

            let oracle = run_full_ui_validation_oracle(
                &receipt.bundle,
                Some(&receipt.resolved_theme),
                Some(&receipt.style_genome),
            );
            assert!(
                oracle.ok && oracle.errors.is_empty(),
                "surface_material '{}' failed Stage 1-3 oracle: {:?}",
                mat.as_str(),
                oracle.errors
            );
            assert_eq!(oracle.viewports_passed, 5);
            assert_eq!(oracle.theme_reports.len(), 4);
        }

        // Invalid surface_material fails closed on both recall and sculpt (even with undo).
        let bad_recall = recall_app_archetype_bundle(&RecallArchetypeRequest {
            archetype_id: "tiimo_visual_timeline".to_string(),
            surface_material: Some("liquid_mercury".to_string()),
            ..Default::default()
        })
        .expect_err("unknown surface_material on recall must fail closed");
        assert!(matches!(
            bad_recall,
            AppArchetypeError::UnknownSurfaceMaterial { .. }
        ));

        let bad_sculpt = session
            .sculpt(&UiSculptRequest {
                object_action: Some("undo".to_string()),
                surface_material: Some("liquid_mercury".to_string()),
                ..Default::default()
            })
            .expect_err("unknown surface_material on sculpt must fail closed");
        assert!(matches!(
            bad_sculpt,
            AppArchetypeError::UnknownSurfaceMaterial { .. }
        ));

        // Undo all 6 material steps cleanly back to initial bundle and StyleGenome.
        for _ in 0..SurfaceMaterial::ALL.len() {
            let undone = session
                .sculpt(&UiSculptRequest {
                    object_action: Some("undo".to_string()),
                    ..Default::default()
                })
                .expect("undo surface material step");
            assert!(undone.undone);
        }
        assert_eq!(session.bundle, initial_bundle);
        assert_eq!(session.style_genome, initial_style);
    }
}
