//! Read-only mobile phone capability matrix, BrowserStack session receipt
//! verifier, and cross-device Micro-App / Peripheral HAL compatibility auditor.
//!
//! Registered as deferred read-only tools in [`crate::tools::ToolRegistry`] so
//! both the Selfware CLI agent (via `tool_search`) and external coding agents
//! such as `neon` (via `selfware mcp-server` stdio JSON-RPC) can query phone
//! capabilities, ingest BrowserStack cloud test receipts, construct
//! token-measured mobile system prompts, and deterministically validate
//! Micro-App bundles against Solana Seeker + popular iPhones and Androids with
//! zero middleware slack.

use anyhow::{bail, Result};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::cli::mobile_cmd::{
    build_browserstack_test_plan, default_mobile_fleet, render_mobile_agent_prompt, CameraSummary,
    MobileDeviceProfile, ALL_PERIPHERAL_INTERFACES, DECLARATIVE_SWL_ACTIONS,
    DECLARATIVE_UI_WIDGETS, FOREGROUND_ONLY_INTERFACES, FUNCTIONGEMMA_ROUTER_TOOLS,
    PERIPHERAL_COMMANDS_SPEC, SENSITIVE_INTERFACES,
};
use crate::safety::ToolMetadata;
use crate::tools::Tool;

/// Valid tactile haptic patterns matching `HapticPattern` in `crates/selfware-mobile`.
pub const VALID_HAPTIC_PATTERNS: &[&str] = &[
    "click",
    "double_click",
    "heavy_thud",
    "success_pulse",
    "warning_double",
    "error_buzz",
    "breathing_wave",
];

/// Valid local camera capture modes matching `CameraCaptureMode`.
pub const VALID_CAMERA_MODES: &[&str] = &["photo", "qr_barcode", "document_ocr", "color_sample"];

/// Valid GNSS accuracy tiers matching `GnssAccuracy`.
pub const VALID_GNSS_ACCURACIES: &[&str] = &["coarse", "balanced", "fine"];

/// Valid NDEF record types matching `NdefRecordPayload`.
pub const VALID_NDEF_RECORD_KINDS: &[&str] = &["text", "uri", "mime"];

/// Valid Solana Mobile Stack 2.0 feature keys.
pub const VALID_SOLANA_FEATURES: &[&str] = &[
    "seed_vault_tee",
    "mobile_wallet_adapter_2",
    "seeker_genesis_token",
    "solana_dapp_store",
];

/// Valid cross-device fallback identifiers for degraded or absent hardware.
pub const VALID_FALLBACKS: &[&str] = &[
    "ble_gatt",
    "nfc_ndef",
    "biometric_challenge",
    "webauthn_passkeys",
    "qr_barcode",
    "paired_lan_offload",
    "soft_perk_gate",
    "barometer_optional",
    "torch_optional",
];

/// Canonical mobile-side JSON schema for `seeker_tx_preflight` (implemented in `crates/selfware-mobile`).
pub fn seeker_tx_preflight_schema() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": "seeker_tx_preflight",
            "description": "Offline Solana MWA 2.0 transaction preflight inspector. Detects SetAuthority/Assign hijacks, unlimited Approve drainers, and lookalike address poisoning before Seed Vault signing, returning a structured risk verdict and warning_double haptic trigger.",
            "parameters": {
                "type": "object",
                "properties": {
                    "instructions": { "type": "array" },
                    "raw_tx_base64": { "type": "string" },
                    "raw_tx_hex": { "type": "string" },
                    "expected_recipient": { "type": "string" },
                    "trusted_addresses": { "type": "array", "items": { "type": "string" } },
                    "max_safe_allowance": { "type": "integer", "minimum": 0 }
                },
                "required": []
            }
        }
    })
}

/// Canonical mobile-side JSON schema for `airlock_sanitize_outbound_share` (implemented in `crates/selfware-mobile`).
pub fn airlock_sanitize_outbound_share_schema() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": "airlock_sanitize_outbound_share",
            "description": "Local outbound share-sheet privacy airlock. Strips GPS/camera-serial EXIF metadata (including Document-mode JPEG/PNG segments), removes ?igsh=/utm_*/fbclid/?s=/?t= URL trackers, scrubs PII, and hard-blocks API keys, PEM secrets, swpq1 keys, and BIP-39 seed phrases with a warning_double haptic trigger.",
            "parameters": {
                "type": "object",
                "properties": {
                    "text": { "type": "string" },
                    "strip_exif": { "type": "boolean", "default": true },
                    "strip_url_trackers": { "type": "boolean", "default": true },
                    "scrub_pii": { "type": "boolean", "default": true },
                    "block_on_secrets": { "type": "boolean", "default": true }
                },
                "required": ["text"]
            }
        }
    })
}

/// Valid model execution tiers matching `MobileModelTier`.
pub const VALID_MODEL_TIERS: &[&str] = &[
    "tier1_router_only",
    "tier2_builder_1gb",
    "tier2_builder_slq",
    "paired_lan_offload",
];

// ---------------------------------------------------------------------------
// BrowserStack Live Receipt Ingestion & Honesty Verification (`Rule 3`)
// ---------------------------------------------------------------------------

/// A single BrowserStack (or local/container Linux) verification session receipt.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BrowserStackSessionReceipt {
    /// Canonical device/target slug (e.g. `"iphone_16_pro"`, `"samsung_galaxy_s24_ultra"`, `"windows_11_chrome"`).
    pub slug: String,
    /// Session identifier (must be non-empty to count as live evidence).
    pub session_id: String,
    /// `"mobile_web"`, `"app_automate"`, `"desktop_web"`, `"accessibility"`, `"percy"`, `"load_test"`, or `"test_management"`.
    pub kind: String,
    /// Session execution status (`"passed"` required for live verification).
    pub status: String,
    /// Output of `MOBILE_WEB_CAPABILITY_PROBE_JS` when `kind == "mobile_web"` or `"desktop_web"`.
    #[serde(default)]
    pub web_probe: Option<Value>,
    /// Whether horizontal overflow (`scrollWidth > innerWidth`) was observed.
    #[serde(default)]
    pub horizontal_overflow: Option<bool>,
    /// Measured overlap pixels between the floating Phi rig and caption bar (`0` required).
    #[serde(default)]
    pub phi_overlap_px: Option<u32>,
    /// Wire `DevicePeripheralInventory` snapshot when `kind == "app_automate"`.
    #[serde(default)]
    pub peripheral_inventory: Option<Value>,
    /// Target OS family (`"Windows"`, `"OS X"`, `"iOS"`, `"Android"`, or `"Linux (local/container)"`).
    #[serde(default)]
    pub os: Option<String>,
    /// BrowserStack pillar (`"web_automate"`, `"app_automate"`, `"accessibility"`, `"percy"`, `"load_test"`, `"test_management"`).
    #[serde(default)]
    pub pillar: Option<String>,
    /// Epoch milliseconds when the live probe executed (`> 0` required when provided or on pillar/app receipts).
    #[serde(default)]
    pub probed_at_ms: Option<u64>,
    /// Pillar-specific structured verification metrics.
    #[serde(default)]
    pub metrics: Option<Value>,
    /// Execution provenance (e.g. `"browserstack_cloud"`, `"local_container"`).
    #[serde(default)]
    pub provenance: Option<String>,
    /// Runner identifier (e.g. `"browserstack_automate"`, `"local_or_container_playwright_chromium"`).
    #[serde(default)]
    pub runner: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RejectedBrowserStackReceipt {
    pub slug: String,
    pub session_id: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserStackIngestionReport {
    pub accepted_count: usize,
    pub rejected_count: usize,
    pub accepted_slugs: Vec<String>,
    pub rejections: Vec<RejectedBrowserStackReceipt>,
    #[serde(default)]
    pub accepted_pillars: std::collections::BTreeMap<String, usize>,
    #[serde(default)]
    pub accepted_oses: std::collections::BTreeMap<String, usize>,
}

const VALID_INTERFACE_AVAILABILITIES: &[&str] = &[
    "available",
    "permission_required",
    "hardware_absent",
    "unmeasured",
];

fn normalize_receipt_os(raw_os: &str) -> Option<&'static str> {
    let low = raw_os.trim().to_ascii_lowercase();
    if low.is_empty() {
        return None;
    }
    if low.contains("windows") {
        Some("Windows")
    } else if low.contains("os x") || low.contains("macos") || low.contains("darwin") {
        Some("OS X")
    } else if low.contains("ios") || low.contains("iphone") || low.contains("ipad") {
        Some("iOS")
    } else if low.contains("android") {
        Some("Android")
    } else if low.contains("linux") {
        Some("Linux (local/container)")
    } else {
        None
    }
}

fn validate_linux_local_provenance(
    rec: &BrowserStackSessionReceipt,
) -> std::result::Result<(), String> {
    let prov = rec.provenance.as_deref().unwrap_or("").trim();
    let runner = rec.runner.as_deref().unwrap_or("").trim();
    let combined = format!(
        "{} {}",
        prov.to_ascii_lowercase(),
        runner.to_ascii_lowercase()
    );
    if combined.contains("browserstack") {
        return Err(
            "Linux cannot claim BrowserStack cloud provenance; BrowserStack has 0 Linux rows — must use local_container provenance".into(),
        );
    }
    let is_local_or_container = combined.contains("local")
        || combined.contains("container")
        || combined.contains("playwright")
        || combined.contains("docker")
        || combined.contains("podman");
    if !is_local_or_container {
        return Err(
            "Linux receipt must honestly declare local_container provenance/runner (`AGENTS.md` Rule 3)".into(),
        );
    }
    Ok(())
}

fn validate_mobile_web_ua_platform(
    dev_platform: &str,
    probe: &Value,
) -> std::result::Result<(), String> {
    if let Some(ua) = probe.get("userAgent").and_then(Value::as_str) {
        let ua_trim = ua.trim();
        if !ua_trim.is_empty() {
            let low = ua_trim.to_ascii_lowercase();
            if dev_platform == "ios" {
                if low.contains("android") || low.contains("linux") || low.contains("windows") {
                    return Err(format!(
                        "web_probe.userAgent '{ua_trim}' mismatches device platform 'ios'"
                    ));
                }
                if !(low.contains("iphone")
                    || low.contains("ipad")
                    || low.contains("ipod")
                    || low.contains("ios")
                    || low.contains("cpu os"))
                {
                    return Err(format!(
                        "web_probe.userAgent '{ua_trim}' lacks iOS device token for platform 'ios'"
                    ));
                }
            } else if dev_platform == "android" {
                if low.contains("iphone") || low.contains("ipad") || low.contains("ipod") {
                    return Err(format!(
                        "web_probe.userAgent '{ua_trim}' mismatches device platform 'android'"
                    ));
                }
                if !low.contains("android") {
                    return Err(format!(
                        "web_probe.userAgent '{ua_trim}' lacks Android token for platform 'android'"
                    ));
                }
            }
        }
    }
    if let Some(plat) = probe.get("platform").and_then(Value::as_str) {
        let plat_trim = plat.trim();
        if !plat_trim.is_empty() {
            let low = plat_trim.to_ascii_lowercase();
            if dev_platform == "ios" {
                if low.contains("android") || low.contains("linux") || low.contains("win") {
                    return Err(format!(
                        "web_probe.platform '{plat_trim}' mismatches device platform 'ios'"
                    ));
                }
            } else if dev_platform == "android" {
                if low.contains("iphone")
                    || low.contains("ipad")
                    || low.contains("ipod")
                    || low.contains("ios")
                {
                    return Err(format!(
                        "web_probe.platform '{plat_trim}' mismatches device platform 'android'"
                    ));
                }
                if !(low.contains("linux")
                    || low.contains("android")
                    || low.contains("arm")
                    || low.contains("aarch64"))
                {
                    return Err(format!(
                        "web_probe.platform '{plat_trim}' mismatches device platform 'android'"
                    ));
                }
            }
        }
    }
    Ok(())
}

fn metric_first_non_null<'a>(m: &'a Value, primary: &str, alias: &str) -> Option<&'a Value> {
    m.get(primary)
        .filter(|v| !v.is_null())
        .or_else(|| m.get(alias).filter(|v| !v.is_null()))
}

fn validate_pillar_tag(
    rec: &BrowserStackSessionReceipt,
    expected_pillars: &[&'static str],
) -> std::result::Result<&'static str, String> {
    if let Some(raw_pillar) = rec.pillar.as_deref() {
        let trimmed = raw_pillar.trim();
        if !expected_pillars.contains(&trimmed) {
            return Err(format!(
                "receipt pillar '{trimmed}' does not match kind '{}'",
                rec.kind
            ));
        }
    }
    Ok(expected_pillars[0])
}

/// Validate and merge BrowserStack cloud (and honest local/container Linux) session receipts into `fleet`.
///
/// Enforces `AGENTS.md` Rule 3 honesty: receipts missing a `session_id`,
/// reporting non-`"passed"` status, `0x0` viewports, missing/failing horizontal overflow
/// or `phi_overlap_px > 0`, `probed_at_ms == 0`, UA/platform mismatches, unverified or
/// incomplete 12-interface HAL inventories, missing/failed pillar metrics, or Linux claiming
/// BrowserStack cloud provenance are rejected fail-closed.
pub(crate) fn ingest_browserstack_receipts(
    fleet: &mut [MobileDeviceProfile],
    receipts: &[BrowserStackSessionReceipt],
) -> BrowserStackIngestionReport {
    let mut accepted_slugs = Vec::new();
    let mut rejections = Vec::new();
    let mut accepted_pillars: std::collections::BTreeMap<String, usize> =
        std::collections::BTreeMap::new();
    let mut accepted_oses: std::collections::BTreeMap<String, usize> =
        std::collections::BTreeMap::new();

    for rec in receipts {
        let session_trimmed = rec.session_id.trim();
        if session_trimmed.is_empty()
            || session_trimmed
                .chars()
                .any(|c| c.is_whitespace() || c.is_control())
        {
            rejections.push(RejectedBrowserStackReceipt {
                slug: rec.slug.clone(),
                session_id: rec.session_id.clone(),
                reason: "missing or malformed BrowserStack session_id".into(),
            });
            continue;
        }
        if !rec.status.trim().eq_ignore_ascii_case("passed") {
            rejections.push(RejectedBrowserStackReceipt {
                slug: rec.slug.clone(),
                session_id: rec.session_id.clone(),
                reason: format!("session status '{}' is not 'passed'", rec.status),
            });
            continue;
        }
        if rec.probed_at_ms == Some(0) {
            rejections.push(RejectedBrowserStackReceipt {
                slug: rec.slug.clone(),
                session_id: rec.session_id.clone(),
                reason: "probed_at_ms must be > 0 (never 0)".into(),
            });
            continue;
        }

        let norm_os = if let Some(raw_os) = rec.os.as_deref() {
            let Some(os) = normalize_receipt_os(raw_os) else {
                rejections.push(RejectedBrowserStackReceipt {
                    slug: rec.slug.clone(),
                    session_id: rec.session_id.clone(),
                    reason: format!("unsupported receipt os '{raw_os}'"),
                });
                continue;
            };
            if os == "Linux (local/container)" {
                if let Err(reason) = validate_linux_local_provenance(rec) {
                    rejections.push(RejectedBrowserStackReceipt {
                        slug: rec.slug.clone(),
                        session_id: rec.session_id.clone(),
                        reason,
                    });
                    continue;
                }
            }
            Some(os)
        } else {
            None
        };

        match rec.kind.trim() {
            "mobile_web" => {
                if let Err(reason) = validate_pillar_tag(rec, &["web_automate", "mobile_web"]) {
                    rejections.push(RejectedBrowserStackReceipt {
                        slug: rec.slug.clone(),
                        session_id: rec.session_id.clone(),
                        reason,
                    });
                    continue;
                }
                let Some(dev) = fleet.iter_mut().find(|d| d.slug == rec.slug) else {
                    rejections.push(RejectedBrowserStackReceipt {
                        slug: rec.slug.clone(),
                        session_id: rec.session_id.clone(),
                        reason: format!("unknown mobile device slug '{}'", rec.slug),
                    });
                    continue;
                };
                let expected_os = if dev.platform == "ios" {
                    "iOS"
                } else {
                    "Android"
                };
                if let Some(os) = norm_os {
                    if os != expected_os {
                        rejections.push(RejectedBrowserStackReceipt {
                            slug: rec.slug.clone(),
                            session_id: rec.session_id.clone(),
                            reason: format!(
                                "receipt os '{os}' mismatches device platform '{}' ({expected_os})",
                                dev.platform
                            ),
                        });
                        continue;
                    }
                }
                let Some(probe) = rec.web_probe.as_ref() else {
                    rejections.push(RejectedBrowserStackReceipt {
                        slug: rec.slug.clone(),
                        session_id: rec.session_id.clone(),
                        reason: "mobile_web receipt missing `web_probe` payload".into(),
                    });
                    continue;
                };
                let width = probe
                    .pointer("/viewport/width")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as u32;
                let height = probe
                    .pointer("/viewport/height")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as u32;
                if width == 0 || height == 0 {
                    rejections.push(RejectedBrowserStackReceipt {
                        slug: rec.slug.clone(),
                        session_id: rec.session_id.clone(),
                        reason: format!("invalid 0-dimension viewport ({width}x{height})"),
                    });
                    continue;
                }
                match rec.horizontal_overflow {
                    Some(false) => {}
                    Some(true) => {
                        rejections.push(RejectedBrowserStackReceipt {
                            slug: rec.slug.clone(),
                            session_id: rec.session_id.clone(),
                            reason: "horizontal overflow detected (`scrollWidth > innerWidth`)"
                                .into(),
                        });
                        continue;
                    }
                    None => {
                        rejections.push(RejectedBrowserStackReceipt {
                            slug: rec.slug.clone(),
                            session_id: rec.session_id.clone(),
                            reason:
                                "missing required `horizontal_overflow` measurement (fail-closed)"
                                    .into(),
                        });
                        continue;
                    }
                }
                if let Some(probe_overflow) = probe.get("horizontalOverflow") {
                    if probe_overflow.as_bool() != Some(false) {
                        rejections.push(RejectedBrowserStackReceipt {
                            slug: rec.slug.clone(),
                            session_id: rec.session_id.clone(),
                            reason: "web_probe.horizontalOverflow must be false".into(),
                        });
                        continue;
                    }
                }
                match rec.phi_overlap_px {
                    Some(0) => {}
                    Some(px) => {
                        rejections.push(RejectedBrowserStackReceipt {
                            slug: rec.slug.clone(),
                            session_id: rec.session_id.clone(),
                            reason: format!("Phi mascot overlapped caption/controls by {px} px"),
                        });
                        continue;
                    }
                    None => {
                        rejections.push(RejectedBrowserStackReceipt {
                            slug: rec.slug.clone(),
                            session_id: rec.session_id.clone(),
                            reason: "missing required `phi_overlap_px` measurement (fail-closed)"
                                .into(),
                        });
                        continue;
                    }
                }
                if let Some(probe_overlap) = probe.get("phiOverlapPx") {
                    if probe_overlap.as_u64() != Some(0) {
                        rejections.push(RejectedBrowserStackReceipt {
                            slug: rec.slug.clone(),
                            session_id: rec.session_id.clone(),
                            reason: "web_probe.phiOverlapPx must be 0".into(),
                        });
                        continue;
                    }
                }
                if let Err(reason) = validate_mobile_web_ua_platform(&dev.platform, probe) {
                    rejections.push(RejectedBrowserStackReceipt {
                        slug: rec.slug.clone(),
                        session_id: rec.session_id.clone(),
                        reason,
                    });
                    continue;
                }
                if let Some(probe_ts_val) = probe.get("probed_at_ms") {
                    if probe_ts_val.as_u64().unwrap_or(0) == 0 {
                        rejections.push(RejectedBrowserStackReceipt {
                            slug: rec.slug.clone(),
                            session_id: rec.session_id.clone(),
                            reason: "web_probe.probed_at_ms must be > 0".into(),
                        });
                        continue;
                    }
                }
                let wasm_ok = probe
                    .pointer("/capabilities/webassembly")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let audio_ok = probe
                    .pointer("/capabilities/webaudio_pcm")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let passkeys_ok = probe
                    .pointer("/capabilities/webauthn_passkeys")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if !(wasm_ok && audio_ok && passkeys_ok) {
                    rejections.push(RejectedBrowserStackReceipt {
                        slug: rec.slug.clone(),
                        session_id: rec.session_id.clone(),
                        reason: format!(
                            "mandatory web substrate check failed (wasm={wasm_ok}, webaudio={audio_ok}, passkeys={passkeys_ok})"
                        ),
                    });
                    continue;
                }

                let browser_engine = probe
                    .get("browser_engine")
                    .or_else(|| probe.get("browserEngine"))
                    .or_else(|| probe.pointer("/capabilities/browser_engine"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| matches!(*s, "blink_chrome" | "webkit_safari"))
                    .unwrap_or("unmeasured")
                    .to_string();
                let webgpu_state = match probe
                    .pointer("/capabilities/webgpu")
                    .or_else(|| probe.get("webgpu"))
                    .and_then(Value::as_bool)
                {
                    // Caller receipts keep `verified_live == false`; never promote `webgpu: true` to `"available"`.
                    Some(false) => "unavailable",
                    Some(true) | None => "unmeasured",
                };
                let webaudio_pcm = probe
                    .pointer("/capabilities/webaudio_pcm")
                    .or_else(|| probe.get("webaudio_pcm"))
                    .and_then(Value::as_bool);
                let speech_synthesis = probe
                    .pointer("/capabilities/speech_synthesis")
                    .or_else(|| probe.get("speech_synthesis"))
                    .or_else(|| probe.get("speechSynthesis"))
                    .and_then(Value::as_bool);
                let webauthn_passkeys = probe
                    .pointer("/capabilities/webauthn_passkeys")
                    .or_else(|| probe.get("webauthn_passkeys"))
                    .and_then(Value::as_bool);
                let refresh_rate_hz = probe
                    .get("refresh_rate_hz")
                    .or_else(|| probe.get("refreshRateHz"))
                    .or_else(|| probe.pointer("/viewport/refresh_rate_hz"))
                    .or_else(|| probe.pointer("/viewport/refreshRateHz"))
                    .and_then(Value::as_u64)
                    .filter(|&hz| hz > 0 && hz <= u64::from(u32::MAX))
                    .map(|hz| hz as u32);
                dev.web.browser_engine = browser_engine;
                dev.web.viewport_logical_px = (width, height);
                let explicit_vp_class = probe
                    .pointer("/viewport/viewportClass")
                    .or_else(|| probe.pointer("/viewport/viewport_class"))
                    .or_else(|| probe.get("viewportClass"))
                    .or_else(|| probe.get("viewport_class"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| matches!(*s, "compact" | "flagship" | "foldable" | "tablet"));
                dev.web.viewport_class = if let Some(explicit) = explicit_vp_class {
                    explicit.to_string()
                } else if width < 390 {
                    "compact".into()
                } else if width >= 700 {
                    "tablet".into()
                } else {
                    "flagship".into()
                };
                dev.web.webgpu = webgpu_state.into();
                dev.web.webaudio_pcm = webaudio_pcm;
                dev.web.speech_synthesis = speech_synthesis;
                dev.web.webauthn_passkeys = webauthn_passkeys;
                dev.web.refresh_rate_hz = refresh_rate_hz;
                if let Some(ts) = rec
                    .probed_at_ms
                    .or_else(|| probe.get("probed_at_ms").and_then(Value::as_u64))
                    .filter(|&t| t > 0)
                {
                    dev.probed_at_ms = ts;
                }
                // Record receipt provenance honestly without promoting unprobed `verified_live` (`AGENTS.md` Rule 3).
                dev.verified_live = false;
                dev.ram_measured = false;
                dev.measurement_source =
                    format!("receipt_ingested:browserstack_web:{session_trimmed}");
                accepted_slugs.push(dev.slug.clone());
                *accepted_pillars.entry("web_automate".into()).or_insert(0) += 1;
                *accepted_oses.entry(expected_os.into()).or_insert(0) += 1;
            }
            "app_automate" => {
                if let Err(reason) = validate_pillar_tag(rec, &["app_automate"]) {
                    rejections.push(RejectedBrowserStackReceipt {
                        slug: rec.slug.clone(),
                        session_id: rec.session_id.clone(),
                        reason,
                    });
                    continue;
                }
                let Some(dev) = fleet.iter_mut().find(|d| d.slug == rec.slug) else {
                    rejections.push(RejectedBrowserStackReceipt {
                        slug: rec.slug.clone(),
                        session_id: rec.session_id.clone(),
                        reason: format!("unknown mobile device slug '{}'", rec.slug),
                    });
                    continue;
                };
                let expected_os = if dev.platform == "ios" {
                    "iOS"
                } else {
                    "Android"
                };
                if let Some(os) = norm_os {
                    if os != expected_os {
                        rejections.push(RejectedBrowserStackReceipt {
                            slug: rec.slug.clone(),
                            session_id: rec.session_id.clone(),
                            reason: format!(
                                "receipt os '{os}' mismatches device platform '{}' ({expected_os})",
                                dev.platform
                            ),
                        });
                        continue;
                    }
                }
                let Some(inv) = rec.peripheral_inventory.as_ref() else {
                    rejections.push(RejectedBrowserStackReceipt {
                        slug: rec.slug.clone(),
                        session_id: rec.session_id.clone(),
                        reason: "app_automate receipt missing `peripheral_inventory`".into(),
                    });
                    continue;
                };
                if inv.get("airgap_verified").and_then(Value::as_bool) != Some(true) {
                    rejections.push(RejectedBrowserStackReceipt {
                        slug: rec.slug.clone(),
                        session_id: rec.session_id.clone(),
                        reason: "`airgap_verified` was not true in `peripheral_inventory`".into(),
                    });
                    continue;
                }
                if inv.get("verified_live").and_then(Value::as_bool) != Some(true) {
                    rejections.push(RejectedBrowserStackReceipt {
                        slug: rec.slug.clone(),
                        session_id: rec.session_id.clone(),
                        reason: "`verified_live` was not true in `peripheral_inventory`".into(),
                    });
                    continue;
                }
                if inv.get("platform").and_then(Value::as_str) != Some(dev.platform.as_str()) {
                    rejections.push(RejectedBrowserStackReceipt {
                        slug: rec.slug.clone(),
                        session_id: rec.session_id.clone(),
                        reason: format!(
                            "`peripheral_inventory.platform` {:?} does not match expected '{}'",
                            inv.get("platform").and_then(Value::as_str),
                            dev.platform
                        ),
                    });
                    continue;
                }
                let Some(probed_ts) = inv
                    .get("probed_at_ms")
                    .and_then(Value::as_u64)
                    .filter(|&t| t > 0)
                else {
                    rejections.push(RejectedBrowserStackReceipt {
                        slug: rec.slug.clone(),
                        session_id: rec.session_id.clone(),
                        reason: "`probed_at_ms` must be > 0 in `peripheral_inventory`".into(),
                    });
                    continue;
                };
                let Some(rows) = inv.get("interfaces").and_then(Value::as_array) else {
                    rejections.push(RejectedBrowserStackReceipt {
                        slug: rec.slug.clone(),
                        session_id: rec.session_id.clone(),
                        reason: "`interfaces` array missing in `peripheral_inventory`".into(),
                    });
                    continue;
                };
                let mut parsed_ifaces = Vec::with_capacity(ALL_PERIPHERAL_INTERFACES.len());
                let mut bad_iface_reason: Option<String> = None;
                for &expected in ALL_PERIPHERAL_INTERFACES {
                    if let Some(found) = rows
                        .iter()
                        .find(|r| r.get("interface").and_then(Value::as_str) == Some(expected))
                    {
                        match found.get("availability").and_then(Value::as_str) {
                            Some(avail) if VALID_INTERFACE_AVAILABILITIES.contains(&avail) => {
                                parsed_ifaces.push((expected.to_string(), avail.to_string()));
                            }
                            Some(bad) => {
                                bad_iface_reason = Some(format!(
                                    "invalid availability '{bad}' on interface '{expected}'"
                                ));
                                break;
                            }
                            None => {
                                bad_iface_reason =
                                    Some(format!("missing availability on interface '{expected}'"));
                                break;
                            }
                        }
                    } else {
                        bad_iface_reason = Some(format!(
                            "incomplete 12-interface inventory: missing '{expected}'"
                        ));
                        break;
                    }
                }
                if let Some(reason) = bad_iface_reason {
                    rejections.push(RejectedBrowserStackReceipt {
                        slug: rec.slug.clone(),
                        session_id: rec.session_id.clone(),
                        reason,
                    });
                    continue;
                }

                let usb_iface_avail = parsed_ifaces
                    .iter()
                    .find(|(k, _)| k == "usb_host")
                    .map(|(_, v)| v.as_str());
                if let Some(usb) = inv.get("usb_host_supported").and_then(Value::as_bool) {
                    if usb && usb_iface_avail == Some("hardware_absent") {
                        rejections.push(RejectedBrowserStackReceipt {
                            slug: rec.slug.clone(),
                            session_id: rec.session_id.clone(),
                            reason: "contradictory app_automate receipt: `usb_host_supported: true` conflicts with `interfaces.usb_host: hardware_absent`".into(),
                        });
                        continue;
                    }
                    if !usb && matches!(usb_iface_avail, Some("available" | "supported")) {
                        rejections.push(RejectedBrowserStackReceipt {
                            slug: rec.slug.clone(),
                            session_id: rec.session_id.clone(),
                            reason: format!(
                                "contradictory app_automate receipt: `usb_host_supported: false` conflicts with `interfaces.usb_host: {}`",
                                usb_iface_avail.unwrap_or("")
                            ),
                        });
                        continue;
                    }
                }

                // Caller receipts remain `verified_live == false`: never promote caller `"available"` / `true` claims
                // into live hardware availability assumptions (`AGENTS.md` Rule 3).
                dev.interfaces = parsed_ifaces
                    .into_iter()
                    .map(|(iface, avail)| {
                        let clamped = if matches!(avail.as_str(), "available" | "supported") {
                            "unmeasured".to_string()
                        } else {
                            avail
                        };
                        (iface, clamped)
                    })
                    .collect();
                if let Some(usb) = inv.get("usb_host_supported").and_then(Value::as_bool) {
                    if !usb {
                        dev.usb_host_supported = false;
                    }
                }
                if let Some(hsm) = inv
                    .get("strongbox_or_secure_enclave")
                    .and_then(Value::as_bool)
                {
                    if !hsm {
                        dev.strongbox_or_secure_enclave = false;
                    }
                }
                if let Some(cam_val) = inv.get("cameras") {
                    if let Ok(mut cams) = serde_json::from_value::<CameraSummary>(cam_val.clone()) {
                        if !dev.cameras.has_torch {
                            cams.has_torch = false;
                        }
                        dev.cameras = cams;
                    }
                }
                // Do NOT promote `verified_live`, `ram_measured`, or overwrite `ram_mib` from caller JSON (`AGENTS.md` Rule 3).
                dev.ram_measured = false;
                dev.probed_at_ms = probed_ts;
                dev.verified_live = false;
                dev.measurement_source =
                    format!("receipt_ingested:browserstack_app:{session_trimmed}");
                accepted_slugs.push(dev.slug.clone());
                *accepted_pillars.entry("app_automate".into()).or_insert(0) += 1;
                *accepted_oses.entry(expected_os.into()).or_insert(0) += 1;
            }
            "desktop_web" | "accessibility" | "percy" | "load_test" | "test_management" => {
                let kind_str = rec.kind.trim();
                if rec.slug.trim().is_empty() {
                    rejections.push(RejectedBrowserStackReceipt {
                        slug: rec.slug.clone(),
                        session_id: rec.session_id.clone(),
                        reason: format!("{kind_str} receipt requires non-empty `slug`"),
                    });
                    continue;
                }
                let Some(os) = norm_os else {
                    rejections.push(RejectedBrowserStackReceipt {
                        slug: rec.slug.clone(),
                        session_id: rec.session_id.clone(),
                        reason: format!(
                            "{kind_str} receipt requires valid `os` (Windows, OS X, iOS, Android, or Linux (local/container))"
                        ),
                    });
                    continue;
                };
                let metrics_obj = rec.metrics.as_ref();
                let wp_ts_raw = rec
                    .web_probe
                    .as_ref()
                    .and_then(|p| p.get("probed_at_ms"))
                    .filter(|v| !v.is_null());
                let wp_ts = match wp_ts_raw {
                    Some(v) => match v.as_u64().filter(|&n| n > 0) {
                        Some(n) => Some(n),
                        None => {
                            rejections.push(RejectedBrowserStackReceipt {
                                slug: rec.slug.clone(),
                                session_id: rec.session_id.clone(),
                                reason: format!(
                                    "{kind_str} receipt has non-positive `web_probe.probed_at_ms`"
                                ),
                            });
                            continue;
                        }
                    },
                    None => None,
                };
                let metrics_ts_raw = metrics_obj
                    .and_then(|m| m.get("probed_at_ms"))
                    .filter(|v| !v.is_null());
                let metrics_ts = match metrics_ts_raw {
                    Some(v) => match v.as_u64().filter(|&n| n > 0) {
                        Some(n) => Some(n),
                        None => {
                            rejections.push(RejectedBrowserStackReceipt {
                                slug: rec.slug.clone(),
                                session_id: rec.session_id.clone(),
                                reason: format!(
                                    "{kind_str} receipt has non-positive `metrics.probed_at_ms`"
                                ),
                            });
                            continue;
                        }
                    },
                    None => None,
                };
                if let (Some(top), Some(wp)) = (rec.probed_at_ms.filter(|&n| n > 0), wp_ts) {
                    if top != wp {
                        rejections.push(RejectedBrowserStackReceipt {
                            slug: rec.slug.clone(),
                            session_id: rec.session_id.clone(),
                            reason: format!(
                                "{kind_str} receipt `web_probe.probed_at_ms` ({wp}) mismatches top-level `probed_at_ms` ({top})"
                            ),
                        });
                        continue;
                    }
                }
                if let (Some(top), Some(mt)) = (rec.probed_at_ms.filter(|&n| n > 0), metrics_ts) {
                    if top != mt {
                        rejections.push(RejectedBrowserStackReceipt {
                            slug: rec.slug.clone(),
                            session_id: rec.session_id.clone(),
                            reason: format!(
                                "{kind_str} receipt `metrics.probed_at_ms` ({mt}) mismatches top-level `probed_at_ms` ({top})"
                            ),
                        });
                        continue;
                    }
                }
                if let (Some(wp), Some(mt)) = (wp_ts, metrics_ts) {
                    if wp != mt {
                        rejections.push(RejectedBrowserStackReceipt {
                            slug: rec.slug.clone(),
                            session_id: rec.session_id.clone(),
                            reason: format!(
                                "{kind_str} receipt `web_probe.probed_at_ms` ({wp}) mismatches `metrics.probed_at_ms` ({mt})"
                            ),
                        });
                        continue;
                    }
                }
                if rec.probed_at_ms == Some(0) {
                    rejections.push(RejectedBrowserStackReceipt {
                        slug: rec.slug.clone(),
                        session_id: rec.session_id.clone(),
                        reason: format!("{kind_str} receipt requires `probed_at_ms > 0`"),
                    });
                    continue;
                }
                let probed_ts = rec.probed_at_ms.or(wp_ts).or(metrics_ts).unwrap_or(0);
                if probed_ts == 0 {
                    rejections.push(RejectedBrowserStackReceipt {
                        slug: rec.slug.clone(),
                        session_id: rec.session_id.clone(),
                        reason: format!("{kind_str} receipt requires `probed_at_ms > 0`"),
                    });
                    continue;
                }

                let pillar_ok = match kind_str {
                    "desktop_web" => {
                        validate_pillar_tag(rec, &["web_automate", "desktop_web"]).and_then(|_| {
                            if !matches!(os, "Windows" | "OS X" | "Linux (local/container)") {
                                return Err(format!(
                                    "desktop_web expects Windows, OS X, or Linux (local/container), got '{os}'"
                                ));
                            }
                            if rec.horizontal_overflow != Some(false) {
                                return Err(
                                    "desktop_web requires `horizontal_overflow: false` (fail-closed)".into(),
                                );
                            }
                            if rec.phi_overlap_px != Some(0) {
                                return Err(
                                    "desktop_web requires `phi_overlap_px: 0` (fail-closed)".into(),
                                );
                            }
                            let vp_source = rec.web_probe.as_ref().or(metrics_obj).ok_or_else(|| {
                                "desktop_web receipt requires `web_probe` or `metrics`".to_string()
                            })?;
                            let width = vp_source
                                .pointer("/viewport/width")
                                .and_then(Value::as_u64)
                                .unwrap_or(0);
                            let height = vp_source
                                .pointer("/viewport/height")
                                .and_then(Value::as_u64)
                                .unwrap_or(0);
                            if width == 0 || height == 0 {
                                return Err(format!(
                                    "desktop_web invalid 0-dimension viewport ({width}x{height})"
                                ));
                            }
                            if let Some(probe) = rec.web_probe.as_ref() {
                                if let Some(ov) = probe.get("horizontalOverflow") {
                                    if ov.as_bool() != Some(false) {
                                        return Err("web_probe.horizontalOverflow must be false".into());
                                    }
                                }
                                if let Some(ov) = probe.get("phiOverlapPx") {
                                    if ov.as_u64() != Some(0) {
                                        return Err("web_probe.phiOverlapPx must be 0".into());
                                    }
                                }
                                if probe.get("capabilities").is_some() {
                                    let wasm_ok = probe
                                        .pointer("/capabilities/webassembly")
                                        .and_then(Value::as_bool)
                                        .unwrap_or(false);
                                    let audio_ok = probe
                                        .pointer("/capabilities/webaudio_pcm")
                                        .and_then(Value::as_bool)
                                        .unwrap_or(false);
                                    if !(wasm_ok && audio_ok) {
                                        return Err(format!(
                                            "desktop_web capability check failed (wasm={wasm_ok}, webaudio={audio_ok})"
                                        ));
                                    }
                                }
                            }
                            Ok("web_automate")
                        })
                    }
                    "accessibility" => validate_pillar_tag(rec, &["accessibility"]).and_then(|p| {
                        let m = metrics_obj.ok_or_else(|| {
                            "accessibility receipt missing `metrics`".to_string()
                        })?;
                        if m.get("wcag_passed").and_then(Value::as_bool) == Some(false) {
                            return Err("accessibility `wcag_passed` was false".into());
                        }
                        let critical = metric_first_non_null(m, "critical_issues", "critical")
                            .and_then(Value::as_u64)
                            .ok_or_else(|| {
                                "accessibility `metrics` missing `critical_issues`".to_string()
                            })?;
                        let serious = metric_first_non_null(m, "serious_issues", "serious")
                            .and_then(Value::as_u64)
                            .ok_or_else(|| {
                                "accessibility `metrics` missing `serious_issues`".to_string()
                            })?;
                        if critical > 0 || serious > 0 {
                            return Err(format!(
                                "accessibility scan failed (critical={critical}, serious={serious})"
                            ));
                        }
                        Ok(p)
                    }),
                    "percy" => validate_pillar_tag(rec, &["percy"]).and_then(|p| {
                        let m = metrics_obj
                            .ok_or_else(|| "percy receipt missing `metrics`".to_string())?;
                        let snapshots = metric_first_non_null(m, "snapshots_count", "snapshots")
                            .and_then(Value::as_u64)
                            .unwrap_or(0);
                        if snapshots == 0 {
                            return Err("percy receipt requires `snapshots_count > 0`".into());
                        }
                        let diffs = metric_first_non_null(m, "diff_count", "unapproved_diffs")
                            .and_then(Value::as_u64)
                            .ok_or_else(|| {
                                "percy `metrics` missing `diff_count`".to_string()
                            })?;
                        if diffs > 0 || m.get("approved").and_then(Value::as_bool) == Some(false) {
                            return Err(format!(
                                "percy visual diff check failed (diff_count={diffs})"
                            ));
                        }
                        Ok(p)
                    }),
                    "load_test" => validate_pillar_tag(rec, &["load_test"]).and_then(|p| {
                        let m = metrics_obj
                            .ok_or_else(|| "load_test receipt missing `metrics`".to_string())?;
                        let requests = metric_first_non_null(m, "requests_total", "requests")
                            .and_then(Value::as_u64)
                            .unwrap_or(0);
                        if requests == 0 {
                            return Err("load_test receipt requires `requests_total > 0`".into());
                        }
                        let error_rate = metric_first_non_null(m, "error_rate_pct", "error_rate")
                            .and_then(Value::as_f64)
                            .ok_or_else(|| {
                                "load_test `metrics` missing `error_rate_pct`".to_string()
                            })?;
                        if !(error_rate.is_finite() && (0.0..=5.0).contains(&error_rate)) {
                            return Err(format!(
                                "load_test error_rate_pct {error_rate} exceeds 5.0% ceiling"
                            ));
                        }
                        let p95 = m
                            .get("p95_latency_ms")
                            .and_then(Value::as_f64)
                            .unwrap_or(0.0);
                        if !(p95.is_finite() && p95 > 0.0) {
                            return Err("load_test receipt requires `p95_latency_ms > 0`".into());
                        }
                        Ok(p)
                    }),
                    "test_management" => {
                        validate_pillar_tag(rec, &["test_management"]).and_then(|p| {
                            let m = metrics_obj.ok_or_else(|| {
                                "test_management receipt missing `metrics`".to_string()
                            })?;
                            let run_id = m
                                .get("test_run_id")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .unwrap_or("");
                            if run_id.is_empty() {
                                return Err(
                                    "test_management receipt requires non-empty `test_run_id`".into(),
                                );
                            }
                            let has_case = m
                                .get("test_case_id")
                                .and_then(Value::as_str)
                                .is_some_and(|s| !s.trim().is_empty())
                                || m.get("test_case_ids")
                                    .and_then(Value::as_array)
                                    .is_some_and(|a| !a.is_empty())
                                || m.get("total_cases")
                                    .and_then(Value::as_u64)
                                    .unwrap_or(0)
                                    > 0;
                            if !has_case {
                                return Err(
                                    "test_management receipt requires test_case_id / test_case_ids / total_cases > 0".into(),
                                );
                            }
                            if let Some(failed_val) = m.get("failed_cases") {
                                match failed_val.as_u64() {
                                    Some(0) => {}
                                    Some(_) => {
                                        return Err(
                                            "test_management receipt reports `failed_cases > 0`"
                                                .into(),
                                        );
                                    }
                                    None => {
                                        return Err(
                                            "test_management receipt `failed_cases` must be a non-negative integer"
                                                .into(),
                                        );
                                    }
                                }
                            }
                            Ok(p)
                        })
                    }
                    _ => unreachable!(),
                };

                match pillar_ok {
                    Ok(pillar_name) => {
                        accepted_slugs.push(rec.slug.clone());
                        *accepted_pillars.entry(pillar_name.into()).or_insert(0) += 1;
                        *accepted_oses.entry(os.into()).or_insert(0) += 1;
                    }
                    Err(reason) => {
                        rejections.push(RejectedBrowserStackReceipt {
                            slug: rec.slug.clone(),
                            session_id: rec.session_id.clone(),
                            reason,
                        });
                    }
                }
            }
            other => {
                rejections.push(RejectedBrowserStackReceipt {
                    slug: rec.slug.clone(),
                    session_id: rec.session_id.clone(),
                    reason: format!(
                        "unsupported receipt kind '{other}' (expected 'mobile_web', 'app_automate', 'desktop_web', 'accessibility', 'percy', 'load_test', or 'test_management')"
                    ),
                });
            }
        }
    }

    BrowserStackIngestionReport {
        accepted_count: accepted_slugs.len(),
        rejected_count: rejections.len(),
        accepted_slugs,
        rejections,
        accepted_pillars,
        accepted_oses,
    }
}

// ---------------------------------------------------------------------------
// Cross-Device Micro-App & Peripheral HAL Compatibility Auditor
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UiNodeAuditSpec {
    pub kind: String,
    #[serde(default)]
    pub children_count: usize,
    #[serde(default)]
    pub wrap_on_compact: bool,
    #[serde(default)]
    pub respects_phi_safe_area: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PeripheralGrantAuditSpec {
    pub interface: String,
    #[serde(default)]
    pub user_confirmed: bool,
    #[serde(default)]
    pub allowed_ble_services: Vec<String>,
    #[serde(default)]
    pub allowed_usb_vids: Vec<u16>,
}

/// Declarative specification of an agent-constructed mobile Micro-App for
/// cross-device BrowserStack + Solana Seeker compatibility verification.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MobileAppAuditSpec {
    pub app_id: String,
    #[serde(default)]
    pub router_tools: Vec<String>,
    #[serde(default)]
    pub ui_nodes: Vec<UiNodeAuditSpec>,
    #[serde(default)]
    pub swl_actions: Vec<String>,
    #[serde(default)]
    pub peripheral_commands: Vec<Value>,
    #[serde(default)]
    pub grants: Vec<PeripheralGrantAuditSpec>,
    #[serde(default)]
    pub solana_features: Vec<String>,
    #[serde(default)]
    pub fallbacks: Vec<String>,
    #[serde(default)]
    pub model_tier: Option<String>,
    #[serde(default = "default_true")]
    pub app_in_foreground: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceCompatVerdict {
    pub slug: String,
    pub display_name: String,
    pub platform: String,
    pub verified_live: bool,
    pub measurement_source: String,
    /// `"supported_native"`, `"compatible_via_fallback"`, `"unverified_reference"`, or `"blocked"`.
    pub status: String,
    pub active_services: Vec<String>,
    pub active_fallbacks: Vec<String>,
    pub blockers: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MobileAppCompatReport {
    pub app_id: String,
    pub overall_ok: bool,
    pub global_errors: Vec<String>,
    pub device_count: usize,
    pub supported_native_count: usize,
    pub compatible_via_fallback_count: usize,
    pub blocked_device_count: usize,
    pub verified_live_device_count: usize,
    pub unprobed_device_count: usize,
    pub device_verdicts: Vec<DeviceCompatVerdict>,
}

fn is_valid_hex(s: &str) -> Option<usize> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    if !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(s.len() / 2)
}

/// Audit a [`MobileAppAuditSpec`] against every target phone in `selected`.
pub(crate) fn audit_mobile_app_spec(
    spec: &MobileAppAuditSpec,
    selected: &[&MobileDeviceProfile],
) -> MobileAppCompatReport {
    let mut global_errors = Vec::new();

    if spec.app_id.trim().is_empty() {
        global_errors.push("`app_id` must not be empty".into());
    }

    for rt in &spec.router_tools {
        if !FUNCTIONGEMMA_ROUTER_TOOLS.contains(&rt.as_str()) {
            global_errors.push(format!("unknown FunctionGemma router tool '{rt}'"));
        }
    }

    for node in &spec.ui_nodes {
        if !DECLARATIVE_UI_WIDGETS.contains(&node.kind.as_str()) {
            global_errors.push(format!(
                "unsupported declarative UiNode widget '{}'",
                node.kind
            ));
        }
        if node.respects_phi_safe_area == Some(false) {
            global_errors.push(format!(
                "UiNode '{}' sets `respects_phi_safe_area: false` (violates Phi Orb `overlap == 0` invariant)",
                node.kind
            ));
        }
    }

    for act in &spec.swl_actions {
        if !DECLARATIVE_SWL_ACTIONS.contains(&act.as_str()) {
            global_errors.push(format!("unsupported declarative SwlAction '{act}'"));
        }
    }

    for sf in &spec.solana_features {
        if !VALID_SOLANA_FEATURES.contains(&sf.as_str()) {
            global_errors.push(format!("unknown Solana Mobile feature '{sf}'"));
        }
    }

    for fb in &spec.fallbacks {
        if !VALID_FALLBACKS.contains(&fb.as_str()) {
            global_errors.push(format!("unknown fallback identifier '{fb}'"));
        }
    }

    if let Some(ref tier) = spec.model_tier {
        if !VALID_MODEL_TIERS.contains(&tier.as_str()) {
            global_errors.push(format!("unknown mobile model tier '{tier}'"));
        }
    }

    for g in &spec.grants {
        if !ALL_PERIPHERAL_INTERFACES.contains(&g.interface.as_str()) {
            global_errors.push(format!(
                "grant references unknown PeripheralInterface '{}'",
                g.interface
            ));
        }
    }

    // Validate each PeripheralCommand wire payload & zero-trust policy rules.
    let mut required_interfaces: Vec<String> = Vec::new();
    let mut needs_barometer = false;
    let mut needs_torch = false;

    for (idx, cmd_val) in spec.peripheral_commands.iter().enumerate() {
        let Some(cmd_name) = cmd_val.get("cmd").and_then(Value::as_str) else {
            global_errors.push(format!(
                "peripheral_commands[{idx}] missing string tag `cmd`"
            ));
            continue;
        };
        let Some(cmd_spec) = PERIPHERAL_COMMANDS_SPEC.iter().find(|s| s.cmd == cmd_name) else {
            global_errors.push(format!(
                "peripheral_commands[{idx}] unknown command '{cmd_name}'"
            ));
            continue;
        };
        let iface = cmd_spec.interface;
        if !required_interfaces.iter().any(|x| x == iface) {
            required_interfaces.push(iface.to_string());
        }

        // Foreground-only anti-covert execution gate.
        if !spec.app_in_foreground && FOREGROUND_ONLY_INTERFACES.contains(&iface) {
            global_errors.push(format!(
                "command '{cmd_name}' (`{iface}`) is foreground-only and blocked when `app_in_foreground` is false"
            ));
        }

        // Sensitive hardware explicit `user_confirmed: true` grant gate.
        let matching_grant = spec.grants.iter().find(|g| g.interface == iface);
        if SENSITIVE_INTERFACES.contains(&iface) {
            match matching_grant {
                Some(g) if g.user_confirmed => {}
                Some(_) => global_errors.push(format!(
                    "command '{cmd_name}' requires `user_confirmed: true` on sensitive interface `{iface}`"
                )),
                None => global_errors.push(format!(
                    "command '{cmd_name}' missing explicit `PeripheralGrant` for sensitive interface `{iface}`"
                )),
            }
        }

        // Command-specific parameter bounds matching `crates/selfware-mobile/src/peripherals.rs`.
        match cmd_name {
            "trigger_haptic" => {
                if let Some(pat) = cmd_val.get("pattern").and_then(Value::as_str) {
                    if !VALID_HAPTIC_PATTERNS.contains(&pat) {
                        global_errors.push(format!("trigger_haptic invalid pattern '{pat}'"));
                    }
                } else {
                    global_errors.push("trigger_haptic missing `pattern`".into());
                }
                if let Some(intensity) = cmd_val.get("intensity").and_then(Value::as_f64) {
                    if !(0.0..=1.0).contains(&intensity) {
                        global_errors.push(format!(
                            "trigger_haptic `intensity` {intensity} out of range 0.0..=1.0"
                        ));
                    }
                }
                if let Some(dur) = cmd_val.get("duration_ms").and_then(Value::as_u64) {
                    if !(1..=5_000).contains(&dur) {
                        global_errors.push(format!(
                            "trigger_haptic `duration_ms` {dur} out of range 1..=5000"
                        ));
                    }
                }
            }
            "read_imu" => {
                if cmd_val
                    .get("include_barometer")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                {
                    needs_barometer = true;
                }
            }
            "ble_scan" => {
                let timeout_ms = cmd_val
                    .get("timeout_ms")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                if !(100..=15_000).contains(&timeout_ms) {
                    global_errors.push(format!(
                        "ble_scan `timeout_ms` {timeout_ms} out of bounds 100..=15000"
                    ));
                }
                let uuids = cmd_val
                    .get("service_uuids")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                if uuids.is_empty() {
                    global_errors.push(
                        "ble_scan requires non-empty `service_uuids` filter (unbounded scans prohibited)"
                            .into(),
                    );
                } else if let Some(g) = matching_grant {
                    for u in &uuids {
                        if !g
                            .allowed_ble_services
                            .iter()
                            .any(|allow| allow.eq_ignore_ascii_case(u))
                        {
                            global_errors.push(format!(
                                "ble_scan service UUID '{u}' is not allowlisted in `allowed_ble_services`"
                            ));
                        }
                    }
                }
            }
            "ble_write_characteristic" => {
                match cmd_val.get("payload_hex").and_then(Value::as_str) {
                    Some(hex) if is_valid_hex(hex).is_some() => {}
                    _ => global_errors.push(
                        "ble_write_characteristic requires valid even-length hex `payload_hex`"
                            .into(),
                    ),
                }
            }
            "usb_enumerate" => {}
            "usb_transfer" => {
                match cmd_val
                    .get("payload_hex")
                    .and_then(Value::as_str)
                    .and_then(is_valid_hex)
                {
                    Some(len) if len <= 4096 => {}
                    Some(len) => global_errors.push(format!(
                        "usb_transfer payload ({len} bytes) exceeds 4096-byte zero-trust cap"
                    )),
                    None => global_errors
                        .push("usb_transfer requires valid even-length hex `payload_hex`".into()),
                }
                if let Some(g) = matching_grant {
                    if g.allowed_usb_vids.is_empty() {
                        global_errors.push(
                            "usb_transfer requires non-empty `allowed_usb_vids` on `usb_host` grant"
                                .into(),
                        );
                    }
                }
            }
            "nfc_write_ndef" => {
                let records = cmd_val.get("records").and_then(Value::as_array);
                match records {
                    None => global_errors.push("nfc_write_ndef requires `records` array".into()),
                    Some(arr) if arr.is_empty() => {
                        global_errors.push("nfc_write_ndef `records` must not be empty".into())
                    }
                    Some(arr) => {
                        let mut total_bytes = 0usize;
                        for r in arr {
                            let kind = r.get("kind").and_then(Value::as_str).unwrap_or("");
                            if !VALID_NDEF_RECORD_KINDS.contains(&kind) {
                                global_errors
                                    .push(format!("nfc_write_ndef invalid record kind '{kind}'"));
                            }
                            for field in ["text", "uri", "data_hex"] {
                                if let Some(s) = r.get(field).and_then(Value::as_str) {
                                    total_bytes = total_bytes.saturating_add(s.len());
                                }
                            }
                        }
                        if total_bytes > 65_536 {
                            global_errors.push(format!(
                                "nfc_write_ndef payload ({total_bytes} bytes) exceeds 65536-byte NDEF cap"
                            ));
                        }
                    }
                }
            }
            "camera_local_capture" => {
                let mode = cmd_val.get("mode").and_then(Value::as_str).unwrap_or("");
                if !VALID_CAMERA_MODES.contains(&mode) {
                    global_errors.push(format!("camera_local_capture invalid `mode` '{mode}'"));
                }
            }
            "camera_torch" => {
                needs_torch = true;
            }
            "biometric_challenge" => {
                if cmd_val
                    .get("reason")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("")
                    .is_empty()
                {
                    global_errors.push("biometric_challenge requires non-empty `reason`".into());
                }
            }
            "read_local_gnss" => {
                let acc = cmd_val
                    .get("accuracy")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if !VALID_GNSS_ACCURACIES.contains(&acc) {
                    global_errors.push(format!("read_local_gnss invalid `accuracy` '{acc}'"));
                }
            }
            _ => {}
        }
    }

    let has_fallback = |name: &str| spec.fallbacks.iter().any(|f| f == name);

    let mut device_verdicts = Vec::with_capacity(selected.len());
    for dev in selected {
        let mut active_services = Vec::new();
        let mut active_fallbacks = Vec::new();
        let mut blockers = Vec::new();

        // 1. Hardware PeripheralInterface availability & transport fallbacks (`verified_live` required).
        for iface in &required_interfaces {
            let avail = dev.interface_availability(iface);
            if iface == "system_telemetry" {
                let effective = if dev.verified_live {
                    avail
                } else {
                    "unmeasured"
                };
                if effective == "hardware_absent" {
                    blockers.push(format!(
                        "interface `{iface}` is `hardware_absent` on {}",
                        dev.slug
                    ));
                } else {
                    active_services.push(format!("{iface}:{effective}"));
                }
                continue;
            }

            let live_measured_ok = dev.verified_live
                && matches!(avail, "available" | "supported" | "permission_required");
            if live_measured_ok {
                active_services.push(format!("{iface}:{avail}"));
            } else if iface == "usb_host" && (has_fallback("ble_gatt") || has_fallback("nfc_ndef"))
            {
                let fb = if has_fallback("ble_gatt") {
                    "ble_gatt"
                } else {
                    "nfc_ndef"
                };
                active_fallbacks.push(format!("usb_host->{fb}"));
            } else if iface == "environment_sensors" && has_fallback("barometer_optional") {
                active_fallbacks.push("environment_sensors->barometer_optional".into());
            } else if iface == "biometric_hsm"
                && (has_fallback("webauthn_passkeys") || has_fallback("qr_barcode"))
            {
                let fb = if has_fallback("webauthn_passkeys") {
                    "webauthn_passkeys"
                } else {
                    "qr_barcode"
                };
                active_fallbacks.push(format!("biometric_hsm->{fb}"));
            } else {
                let state_label = if !dev.verified_live && avail != "hardware_absent" {
                    "unverified_unprobed"
                } else {
                    avail
                };
                blockers.push(format!(
                    "interface `{iface}` is `{state_label}` on {} (verified_live={}) and no fallback is declared",
                    dev.slug, dev.verified_live
                ));
            }
        }

        let barometer_live_ok = dev.verified_live
            && matches!(
                dev.interface_availability("environment_sensors"),
                "available" | "supported" | "permission_required"
            );
        if needs_barometer && !barometer_live_ok {
            if has_fallback("barometer_optional") {
                active_fallbacks.push("barometer->barometer_optional".into());
            } else {
                blockers.push(format!(
                    "`read_imu(include_barometer=true)` requested, but barometer is `{}` on {} (verified_live={}); declare `barometer_optional` fallback",
                    dev.interface_availability("environment_sensors"),
                    dev.slug,
                    dev.verified_live
                ));
            }
        }

        let torch_live_ok = dev.verified_live
            && dev.cameras.has_torch
            && matches!(
                dev.interface_availability("camera_optical"),
                "available" | "supported" | "permission_required"
            );
        if needs_torch && !torch_live_ok {
            if has_fallback("torch_optional") {
                active_fallbacks.push("camera_torch->torch_optional".into());
            } else {
                blockers.push(format!(
                    "`camera_torch` requested, but `cameras.has_torch` is {} on {} (verified_live={}); declare `torch_optional` fallback",
                    dev.cameras.has_torch, dev.slug, dev.verified_live
                ));
            }
        }

        // 2. Solana Mobile Stack 2.0 exclusives & mandatory Android/iOS fallbacks (`verified_live` required).
        for sf in &spec.solana_features {
            match sf.as_str() {
                "seed_vault_tee" => {
                    if dev.verified_live && dev.solana.seed_vault_tee == "available" {
                        active_services.push("solana:seed_vault_tee".into());
                    } else if has_fallback("biometric_challenge")
                        || has_fallback("webauthn_passkeys")
                        || has_fallback("qr_barcode")
                    {
                        active_fallbacks.push("seed_vault_tee->biometric_or_passkey".into());
                    } else {
                        blockers.push(format!(
                            "`seed_vault_tee` is `{}` (verified_live={}) on {}; declare `biometric_challenge`, `webauthn_passkeys`, or `qr_barcode` fallback",
                            dev.solana.seed_vault_tee, dev.verified_live, dev.slug
                        ));
                    }
                }
                "mobile_wallet_adapter_2" => {
                    if dev.verified_live && dev.solana.mobile_wallet_adapter_2 == "available" {
                        active_services.push("solana:mobile_wallet_adapter_2".into());
                    } else if has_fallback("webauthn_passkeys")
                        || has_fallback("qr_barcode")
                        || has_fallback("biometric_challenge")
                    {
                        active_fallbacks.push(format!(
                            "mwa2({})->passkey_or_qr",
                            dev.solana.mobile_wallet_adapter_2
                        ));
                    } else {
                        blockers.push(format!(
                            "`mobile_wallet_adapter_2` is `{}` (verified_live={}) on {}; declare `webauthn_passkeys`, `qr_barcode`, or `biometric_challenge` fallback",
                            dev.solana.mobile_wallet_adapter_2, dev.verified_live, dev.slug
                        ));
                    }
                }
                "seeker_genesis_token" => {
                    if dev.verified_live && dev.solana.seeker_genesis_token == "available" {
                        active_services.push("solana:seeker_genesis_token".into());
                    } else if has_fallback("soft_perk_gate") {
                        active_fallbacks.push("seeker_genesis_token->soft_perk_gate".into());
                    } else {
                        blockers.push(format!(
                            "`seeker_genesis_token` is `{}` (verified_live={}) on {}; declare `soft_perk_gate` so unverified/non-Seeker phones are not hard-blocked",
                            dev.solana.seeker_genesis_token, dev.verified_live, dev.slug
                        ));
                    }
                }
                "solana_dapp_store" => {
                    if dev.verified_live && dev.solana.solana_dapp_store_option() == Some(true) {
                        active_services.push("solana:dapp_store".into());
                    } else if has_fallback("soft_perk_gate") {
                        active_fallbacks.push("solana_dapp_store->soft_perk_gate".into());
                    } else {
                        blockers.push(format!(
                            "`solana_dapp_store` is unverified or absent on {} (verified_live={}); declare `soft_perk_gate`",
                            dev.slug, dev.verified_live
                        ));
                    }
                }
                _ => {}
            }
        }

        // 3. Responsive viewport layout checks (`compact` <390pt & `foldable` dual-posture cover).
        let needs_compact_wrap = dev.web.viewport_logical_px.0 < 390
            || dev.web.viewport_class == "compact"
            || dev.web.viewport_class == "foldable";
        if needs_compact_wrap {
            for node in &spec.ui_nodes {
                if node.kind == "HStack" && node.children_count >= 3 && !node.wrap_on_compact {
                    blockers.push(format!(
                        "`HStack` with {} children lacks `wrap_on_compact: true` for {} (`{}` viewport {}x{})",
                        node.children_count,
                        dev.slug,
                        dev.web.viewport_class,
                        dev.web.viewport_logical_px.0,
                        dev.web.viewport_logical_px.1
                    ));
                }
            }
        }

        // 4. Local GGUF model RAM tier fit (`AGENTS.md` Rule 3 & Rule 4: require `verified_live && ram_measured`).
        if let Some(ref tier) = spec.model_tier {
            let ram_measured_live = dev.verified_live && dev.ram_measured;
            match tier.as_str() {
                "tier1_router_only" | "paired_lan_offload" => {
                    active_services.push(format!("model_tier:{tier}"));
                }
                "tier2_builder_1gb" => {
                    if ram_measured_live && dev.ram_mib >= 5_500 {
                        active_services.push("model_tier:tier2_builder_1gb".into());
                    } else if has_fallback("paired_lan_offload") {
                        active_fallbacks.push("tier2_builder_1gb->paired_lan_offload".into());
                    } else {
                        blockers.push(format!(
                            "`tier2_builder_1gb` requires live-measured >= 5500 MiB RAM (device {} has {} MiB, verified_live={}, measured={}); declare `paired_lan_offload` fallback",
                            dev.slug, dev.ram_mib, dev.verified_live, ram_measured_live
                        ));
                    }
                }
                "tier2_builder_slq" => {
                    if ram_measured_live && dev.ram_mib >= 11_000 {
                        active_services.push("model_tier:tier2_builder_slq".into());
                    } else if has_fallback("paired_lan_offload") {
                        active_fallbacks.push("tier2_builder_slq->paired_lan_offload".into());
                    } else {
                        blockers.push(format!(
                            "`tier2_builder_slq` requires live-measured >= 11000 MiB RAM (device {} has {} MiB, verified_live={}, measured={}); declare `paired_lan_offload` fallback",
                            dev.slug, dev.ram_mib, dev.verified_live, ram_measured_live
                        ));
                    }
                }
                _ => {}
            }
        }

        let status = if !blockers.is_empty() || !global_errors.is_empty() {
            "blocked"
        } else if !active_fallbacks.is_empty() {
            "compatible_via_fallback"
        } else if dev.verified_live {
            "supported_native"
        } else {
            "unverified_reference"
        };

        device_verdicts.push(DeviceCompatVerdict {
            slug: dev.slug.clone(),
            display_name: dev.display_name.clone(),
            platform: dev.platform.clone(),
            verified_live: dev.verified_live,
            measurement_source: dev.measurement_source.clone(),
            status: status.into(),
            active_services,
            active_fallbacks,
            blockers,
        });
    }

    let supported_native_count = device_verdicts
        .iter()
        .filter(|v| v.status == "supported_native")
        .count();
    let compatible_via_fallback_count = device_verdicts
        .iter()
        .filter(|v| v.status == "compatible_via_fallback")
        .count();
    let blocked_device_count = device_verdicts
        .iter()
        .filter(|v| v.status == "blocked")
        .count();
    let verified_live_device_count = device_verdicts.iter().filter(|v| v.verified_live).count();
    let unprobed_device_count = device_verdicts
        .len()
        .saturating_sub(verified_live_device_count);

    MobileAppCompatReport {
        app_id: spec.app_id.clone(),
        overall_ok: global_errors.is_empty() && blocked_device_count == 0,
        global_errors,
        device_count: device_verdicts.len(),
        supported_native_count,
        compatible_via_fallback_count,
        blocked_device_count,
        verified_live_device_count,
        unprobed_device_count,
        device_verdicts,
    }
}

// ---------------------------------------------------------------------------
// Native `Tool` Implementations for CLI Agent & `selfware mcp-server`
// ---------------------------------------------------------------------------

pub struct MobileCapabilityMatrixTool;

#[async_trait]
impl Tool for MobileCapabilityMatrixTool {
    fn name(&self) -> &str {
        "mobile_capability_matrix"
    }

    fn description(&self) -> &str {
        "Query the 10-phone Solana Seeker + BrowserStack iPhone/Android hardware capability matrix, generate BrowserStack App Automate & Mobile Web test suites, ingest BrowserStack session receipts, or construct the token-measured mobile agent system prompt."
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "mode": {
                    "type": "string",
                    "enum": ["fleet", "prompt", "browserstack_plan", "ingest_browserstack"],
                    "default": "fleet",
                    "description": "Operation mode: 'fleet' (capability inventory), 'prompt' (token-measured system prompt), 'browserstack_plan' (Appium 2.19.0 + Web suite), or 'ingest_browserstack' (verify & merge BrowserStack session receipts)."
                },
                "devices": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Optional device slugs to filter (e.g. ['solana_seeker', 'iphone_16_pro', 'iphone_se_2022'])."
                },
                "max_tokens": {
                    "type": "integer",
                    "description": "Optional hard token ceiling for mode='prompt' (measured via estimate_content_tokens; fails closed if exceeded)."
                },
                "project": {
                    "type": "string",
                    "description": "Optional BrowserStack project name for mode='browserstack_plan'."
                },
                "browserstack_receipts": {
                    "type": "array",
                    "items": {"type": "object"},
                    "description": "Optional BrowserStack App Automate or Mobile Web session receipts to validate and merge."
                }
            }
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let mode = args.get("mode").and_then(Value::as_str).unwrap_or("fleet");
        let devices: Vec<String> = args
            .get("devices")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();

        let mut fleet = default_mobile_fleet();
        let mut ingestion_report = None;
        if let Some(raw_receipts) = args.get("browserstack_receipts") {
            let parsed: Vec<BrowserStackSessionReceipt> =
                serde_json::from_value(raw_receipts.clone())
                    .map_err(|e| anyhow::anyhow!("invalid `browserstack_receipts`: {e}"))?;
            ingestion_report = Some(ingest_browserstack_receipts(&mut fleet, &parsed));
        }

        match mode {
            "fleet" | "ingest_browserstack" => {
                if mode == "ingest_browserstack" && ingestion_report.is_none() {
                    bail!("mode='ingest_browserstack' requires `browserstack_receipts` array");
                }
                let selected: Vec<&MobileDeviceProfile> = if devices.is_empty() {
                    fleet.iter().collect()
                } else {
                    let mut picked = Vec::with_capacity(devices.len());
                    for slug in &devices {
                        let Some(p) = fleet.iter().find(|d| d.slug == *slug) else {
                            bail!("unknown mobile device slug '{slug}'");
                        };
                        picked.push(p);
                    }
                    picked
                };
                let mut map = serde_json::Map::new();
                for p in &selected {
                    map.insert(p.slug.clone(), p.to_peripheral_inventory_json());
                }
                let ok = ingestion_report
                    .as_ref()
                    .map(|r| r.rejected_count == 0)
                    .unwrap_or(true);
                Ok(json!({
                    "ok": ok,
                    "device_count": selected.len(),
                    "verified_live_count": selected.iter().filter(|d| d.verified_live).count(),
                    "ingestion": ingestion_report,
                    "devices": map,
                }))
            }
            "prompt" => {
                let max_tokens = args
                    .get("max_tokens")
                    .and_then(Value::as_u64)
                    .map(|n| n as usize);
                let rendered = render_mobile_agent_prompt(&fleet, &devices, max_tokens)?;
                Ok(serde_json::to_value(rendered)?)
            }
            "browserstack_plan" => {
                let project = args
                    .get("project")
                    .and_then(Value::as_str)
                    .unwrap_or("Selfware-Phi-Mobile-Capability-Matrix");
                Ok(build_browserstack_test_plan(&fleet, project))
            }
            other => bail!(
                "unknown mode '{other}' (expected 'fleet', 'prompt', 'browserstack_plan', or 'ingest_browserstack')"
            ),
        }
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::read_only()
    }
}

pub struct MobileAppCompatAuditTool;

#[async_trait]
impl Tool for MobileAppCompatAuditTool {
    fn name(&self) -> &str {
        "mobile_app_compat_audit"
    }

    fn description(&self) -> &str {
        "Deterministically audit an agent-constructed mobile Micro-App bundle (FunctionGemma router tools, 12-interface PeripheralCommand list, grants, Solana Seed Vault/MWA features, UiNode widgets, SwlActions, and model tier) against Solana Seeker and popular BrowserStack iPhones & Androids."
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "spec": {
                    "type": "object",
                    "description": "MobileAppAuditSpec object containing app_id, router_tools, ui_nodes, swl_actions, peripheral_commands, grants, solana_features, fallbacks, model_tier, and app_in_foreground."
                },
                "devices": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Optional subset of target phone slugs (defaults to all 10 phones)."
                },
                "browserstack_receipts": {
                    "type": "array",
                    "items": {"type": "object"},
                    "description": "Optional validated BrowserStack session receipts to merge before auditing."
                }
            },
            "required": ["spec"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let raw_spec = args
            .get("spec")
            .ok_or_else(|| anyhow::anyhow!("missing required parameter `spec`"))?;
        let spec: MobileAppAuditSpec = serde_json::from_value(raw_spec.clone())
            .map_err(|e| anyhow::anyhow!("invalid `spec` payload: {e}"))?;

        let devices: Vec<String> = args
            .get("devices")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();

        let mut fleet = default_mobile_fleet();
        if let Some(raw_receipts) = args.get("browserstack_receipts") {
            let parsed: Vec<BrowserStackSessionReceipt> =
                serde_json::from_value(raw_receipts.clone())
                    .map_err(|e| anyhow::anyhow!("invalid `browserstack_receipts`: {e}"))?;
            let report = ingest_browserstack_receipts(&mut fleet, &parsed);
            if report.rejected_count > 0 {
                bail!(
                    "refusing to audit against {} rejected BrowserStack receipt(s): {:?}",
                    report.rejected_count,
                    report.rejections
                );
            }
        }

        let selected: Vec<&MobileDeviceProfile> = if devices.is_empty() {
            fleet.iter().collect()
        } else {
            let mut picked = Vec::with_capacity(devices.len());
            for slug in &devices {
                let Some(p) = fleet.iter().find(|d| d.slug == *slug) else {
                    bail!("unknown mobile device slug '{slug}'");
                };
                picked.push(p);
            }
            picked
        };

        let report = audit_mobile_app_spec(&spec, &selected);
        Ok(serde_json::to_value(report)?)
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::read_only()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full_sensitive_grants() -> Vec<PeripheralGrantAuditSpec> {
        vec![
            PeripheralGrantAuditSpec {
                interface: "audio_mic".into(),
                user_confirmed: true,
                allowed_ble_services: Vec::new(),
                allowed_usb_vids: Vec::new(),
            },
            PeripheralGrantAuditSpec {
                interface: "camera_optical".into(),
                user_confirmed: true,
                allowed_ble_services: Vec::new(),
                allowed_usb_vids: Vec::new(),
            },
            PeripheralGrantAuditSpec {
                interface: "ble_gatt".into(),
                user_confirmed: true,
                allowed_ble_services: vec!["0000180D-0000-1000-8000-00805F9B34FB".into()],
                allowed_usb_vids: Vec::new(),
            },
            PeripheralGrantAuditSpec {
                interface: "nfc_ndef".into(),
                user_confirmed: true,
                allowed_ble_services: Vec::new(),
                allowed_usb_vids: Vec::new(),
            },
            PeripheralGrantAuditSpec {
                interface: "usb_host".into(),
                user_confirmed: true,
                allowed_ble_services: Vec::new(),
                allowed_usb_vids: vec![0x2C97],
            },
            PeripheralGrantAuditSpec {
                interface: "local_gnss".into(),
                user_confirmed: true,
                allowed_ble_services: Vec::new(),
                allowed_usb_vids: Vec::new(),
            },
            PeripheralGrantAuditSpec {
                interface: "biometric_hsm".into(),
                user_confirmed: true,
                allowed_ble_services: Vec::new(),
                allowed_usb_vids: Vec::new(),
            },
        ]
    }

    fn probed_live_fleet() -> Vec<MobileDeviceProfile> {
        let mut fleet = default_mobile_fleet();
        for dev in &mut fleet {
            dev.verified_live = true;
            dev.ram_measured = true;
            dev.measurement_source = "adb_live_probe".into();
            dev.probed_at_ms = 1_765_700_000_000;
            for (iface, avail) in &mut dev.interfaces {
                if avail == "unmeasured" {
                    if iface == "usb_host" && dev.platform == "ios" {
                        *avail = "hardware_absent".into();
                    } else {
                        *avail = "available".into();
                    }
                }
            }
            if dev.slug == "solana_seeker" {
                dev.solana.seed_vault_tee = "available".into();
                dev.solana.mobile_wallet_adapter_2 = "available".into();
                dev.solana.seeker_genesis_token = "available".into();
                dev.solana.solana_dapp_store = true;
                dev.solana.solana_dapp_store_measured = true;
            }
        }
        fleet
    }

    #[test]
    fn all_15_peripheral_commands_7_router_tools_27_widgets_9_actions_validate_across_all_10_phones(
    ) {
        assert_eq!(DECLARATIVE_UI_WIDGETS.len(), 27);
        let unprobed_fleet = default_mobile_fleet();
        let unprobed_selected: Vec<&MobileDeviceProfile> = unprobed_fleet.iter().collect();

        let live_fleet = probed_live_fleet();
        let selected: Vec<&MobileDeviceProfile> = live_fleet.iter().collect();

        let ui_nodes: Vec<UiNodeAuditSpec> = DECLARATIVE_UI_WIDGETS
            .iter()
            .map(|&kind| UiNodeAuditSpec {
                kind: kind.to_string(),
                children_count: 4,
                wrap_on_compact: true,
                respects_phi_safe_area: Some(true),
            })
            .collect();

        let all_15_cmds = vec![
            json!({"cmd": "probe_inventory"}),
            json!({"cmd": "trigger_haptic", "pattern": "success_pulse", "intensity": 0.8, "duration_ms": 45}),
            json!({"cmd": "read_imu", "include_barometer": true, "include_magnetometer": true}),
            json!({"cmd": "ble_scan", "service_uuids": ["0000180D-0000-1000-8000-00805F9B34FB"], "timeout_ms": 3000}),
            json!({"cmd": "ble_read_characteristic", "device_id": "hr1", "service_uuid": "180D", "char_uuid": "2A37"}),
            json!({"cmd": "ble_write_characteristic", "device_id": "hr1", "service_uuid": "180D", "char_uuid": "2A39", "payload_hex": "01ff", "with_response": true}),
            json!({"cmd": "nfc_read_tag", "timeout_ms": 5000}),
            json!({"cmd": "nfc_write_ndef", "records": [{"kind": "uri", "uri": "selfware://app/seeker"}]}),
            json!({"cmd": "usb_enumerate"}),
            json!({"cmd": "usb_transfer", "device_id": "usb0", "endpoint": 129, "payload_hex": "deadbeef", "timeout_ms": 1000}),
            json!({"cmd": "camera_local_capture", "mode": "qr_barcode"}),
            json!({"cmd": "camera_torch", "enabled": true}),
            json!({"cmd": "biometric_challenge", "reason": "Sign Solana Vault action"}),
            json!({"cmd": "read_local_gnss", "accuracy": "balanced"}),
            json!({"cmd": "read_system_telemetry"}),
        ];
        assert_eq!(all_15_cmds.len(), PERIPHERAL_COMMANDS_SPEC.len());

        let spec = MobileAppAuditSpec {
            app_id: "universal-seeker-and-browserstack-suite".into(),
            router_tools: FUNCTIONGEMMA_ROUTER_TOOLS
                .iter()
                .map(|s| s.to_string())
                .collect(),
            ui_nodes,
            swl_actions: DECLARATIVE_SWL_ACTIONS
                .iter()
                .map(|s| s.to_string())
                .collect(),
            peripheral_commands: all_15_cmds,
            grants: full_sensitive_grants(),
            solana_features: VALID_SOLANA_FEATURES
                .iter()
                .map(|s| s.to_string())
                .collect(),
            fallbacks: vec![
                "ble_gatt".into(),
                "biometric_challenge".into(),
                "webauthn_passkeys".into(),
                "soft_perk_gate".into(),
                "paired_lan_offload".into(),
            ],
            model_tier: Some("tier2_builder_1gb".into()),
            app_in_foreground: true,
        };

        // Unprobed catalog rows (`verified_live == false`) must never claim `supported_native`
        // or pass hardware-assuming sensor/bus commands without live verification.
        let unprobed_report = audit_mobile_app_spec(&spec, &unprobed_selected);
        assert!(!unprobed_report.overall_ok);
        assert_eq!(unprobed_report.supported_native_count, 0);
        assert_eq!(unprobed_report.blocked_device_count, 10);

        let report = audit_mobile_app_spec(&spec, &selected);
        assert!(
            report.overall_ok,
            "expected overall_ok, got global_errors={:?}, verdicts={:?}",
            report.global_errors, report.device_verdicts
        );
        assert_eq!(report.device_count, 10);
        // Only live-verified Solana Seeker supports Seed Vault + MWA 2.0 + SGT + dApp Store + USB Host + 8GB natively.
        assert_eq!(report.supported_native_count, 1);
        assert_eq!(report.compatible_via_fallback_count, 9);
        assert_eq!(report.blocked_device_count, 0);

        let seeker_verdict = report
            .device_verdicts
            .iter()
            .find(|v| v.slug == "solana_seeker")
            .unwrap();
        assert_eq!(seeker_verdict.status, "supported_native");
    }

    #[test]
    fn ios_usb_host_and_non_seeker_solana_features_block_without_fallbacks() {
        let unprobed_fleet = default_mobile_fleet();
        let unprobed_selected: Vec<&MobileDeviceProfile> = unprobed_fleet.iter().collect();
        let fleet = probed_live_fleet();
        let selected: Vec<&MobileDeviceProfile> = fleet.iter().collect();

        // 1. USB Host without BLE/NFC fallback blocks all 4 iPhones and passes all 6 Androids.
        let usb_only = MobileAppAuditSpec {
            app_id: "usb-hardware-wallet".into(),
            router_tools: vec!["create_micro_app".into()],
            ui_nodes: vec![UiNodeAuditSpec {
                kind: "Card".into(),
                children_count: 1,
                wrap_on_compact: true,
                respects_phi_safe_area: Some(true),
            }],
            swl_actions: vec!["SetStateValue".into()],
            peripheral_commands: vec![json!({"cmd": "usb_enumerate"})],
            grants: full_sensitive_grants(),
            solana_features: Vec::new(),
            fallbacks: Vec::new(),
            model_tier: Some("tier1_router_only".into()),
            app_in_foreground: true,
        };
        // Unprobed catalog rows block USB Host and Solana exclusives across all 10 phones when no fallback is declared.
        let unprobed_usb = audit_mobile_app_spec(&usb_only, &unprobed_selected);
        assert!(!unprobed_usb.overall_ok);
        assert_eq!(unprobed_usb.supported_native_count, 0);
        assert_eq!(unprobed_usb.blocked_device_count, 10);

        let usb_report = audit_mobile_app_spec(&usb_only, &selected);
        assert!(!usb_report.overall_ok);
        assert_eq!(usb_report.supported_native_count, 6);
        assert_eq!(usb_report.blocked_device_count, 4);
        for v in &usb_report.device_verdicts {
            if v.platform == "ios" {
                assert_eq!(v.status, "blocked", "{}", v.slug);
            } else {
                assert_eq!(v.status, "supported_native", "{}", v.slug);
            }
        }

        // 2. Solana Seed Vault + SGT without fallbacks blocks all 10 unprobed phones,
        // and passes only live-probed `solana_seeker` when `verified_live == true`.
        let seeker_exclusive = MobileAppAuditSpec {
            app_id: "seeker-seed-vault-only".into(),
            router_tools: vec!["create_micro_app".into()],
            ui_nodes: Vec::new(),
            swl_actions: Vec::new(),
            peripheral_commands: vec![json!({"cmd": "probe_inventory"})],
            grants: Vec::new(),
            solana_features: vec!["seed_vault_tee".into(), "seeker_genesis_token".into()],
            fallbacks: Vec::new(),
            model_tier: None,
            app_in_foreground: true,
        };
        let unprobed_sol = audit_mobile_app_spec(&seeker_exclusive, &unprobed_selected);
        assert!(!unprobed_sol.overall_ok);
        assert_eq!(unprobed_sol.supported_native_count, 0);
        assert_eq!(unprobed_sol.blocked_device_count, 10);

        let sol_report = audit_mobile_app_spec(&seeker_exclusive, &selected);
        assert!(!sol_report.overall_ok);
        assert_eq!(sol_report.supported_native_count, 1);
        assert_eq!(sol_report.blocked_device_count, 9);
    }

    #[test]
    fn sensitive_grants_foreground_guards_and_command_bounds_fail_closed() {
        let fleet = default_mobile_fleet();
        let seeker_only: Vec<&MobileDeviceProfile> =
            fleet.iter().filter(|d| d.slug == "solana_seeker").collect();

        let bad_spec = MobileAppAuditSpec {
            app_id: String::new(),
            router_tools: vec!["invented_router_tool".into()],
            ui_nodes: vec![UiNodeAuditSpec {
                kind: "WebViewIframe".into(),
                children_count: 1,
                wrap_on_compact: false,
                respects_phi_safe_area: Some(false),
            }],
            swl_actions: vec!["ArbitraryShellExec".into()],
            peripheral_commands: vec![
                json!({"cmd": "camera_local_capture", "mode": "livestream"}),
                json!({"cmd": "ble_scan", "service_uuids": [], "timeout_ms": 99_999}),
                json!({"cmd": "usb_transfer", "payload_hex": "zz", "endpoint": 1, "device_id": "u", "timeout_ms": 100}),
                json!({"cmd": "nfc_write_ndef", "records": [{"kind": "executable"}]}),
                json!({"cmd": "trigger_haptic", "pattern": "earthquake", "intensity": 2.5, "duration_ms": 9000}),
                json!({"cmd": "read_local_gnss", "accuracy": "submillimeter"}),
                json!({"cmd": "biometric_challenge", "reason": "   "}),
            ],
            grants: vec![PeripheralGrantAuditSpec {
                interface: "camera_optical".into(),
                user_confirmed: false,
                allowed_ble_services: Vec::new(),
                allowed_usb_vids: Vec::new(),
            }],
            solana_features: vec!["raw_seed_export".into()],
            fallbacks: vec!["cloud_exfiltration".into()],
            model_tier: Some("tier99_datacenter".into()),
            app_in_foreground: false,
        };

        let report = audit_mobile_app_spec(&bad_spec, &seeker_only);
        assert!(!report.overall_ok);
        let joined = report.global_errors.join("\n");
        assert!(joined.contains("`app_id` must not be empty"), "{joined}");
        assert!(joined.contains("invented_router_tool"), "{joined}");
        assert!(joined.contains("WebViewIframe"), "{joined}");
        assert!(joined.contains("respects_phi_safe_area: false"), "{joined}");
        assert!(joined.contains("ArbitraryShellExec"), "{joined}");
        assert!(joined.contains("foreground-only"), "{joined}");
        assert!(joined.contains("user_confirmed: true"), "{joined}");
        assert!(joined.contains("100..=15000"), "{joined}");
        assert!(joined.contains("service_uuids"), "{joined}");
        assert!(joined.contains("even-length hex"), "{joined}");
        assert!(joined.contains("invalid record kind"), "{joined}");
        assert!(joined.contains("invalid pattern 'earthquake'"), "{joined}");
        assert!(joined.contains("invalid `accuracy`"), "{joined}");
        assert!(joined.contains("non-empty `reason`"), "{joined}");
    }

    #[test]
    fn compact_and_foldable_hstack_wrapping_and_ram_tiers_per_phone() {
        let unprobed_fleet = default_mobile_fleet();
        let unprobed_refs: Vec<&MobileDeviceProfile> = unprobed_fleet.iter().collect();

        let mut fleet = probed_live_fleet();
        let selected_refs: Vec<&MobileDeviceProfile> = fleet.iter().collect();

        // Unwrapped 4-item HStack + `tier2_builder_slq` without `paired_lan_offload`:
        // On unprobed fleet, all 10 phones block (`supported_native_count == 0`).
        // On live-measured fleet, only >=11GB non-compact/non-foldable devices (`samsung_galaxy_s24_ultra`,
        // `google_pixel_9_pro`, and `samsung_galaxy_tab_s10_plus` tablet) pass natively.
        let heavy_spec = MobileAppAuditSpec {
            app_id: "heavy-slq-unwrapped".into(),
            router_tools: vec!["create_micro_app".into()],
            ui_nodes: vec![UiNodeAuditSpec {
                kind: "HStack".into(),
                children_count: 4,
                wrap_on_compact: false,
                respects_phi_safe_area: Some(true),
            }],
            swl_actions: Vec::new(),
            peripheral_commands: Vec::new(),
            grants: Vec::new(),
            solana_features: Vec::new(),
            fallbacks: Vec::new(),
            model_tier: Some("tier2_builder_slq".into()),
            app_in_foreground: true,
        };

        let unprobed_heavy = audit_mobile_app_spec(&heavy_spec, &unprobed_refs);
        assert!(!unprobed_heavy.overall_ok);
        assert_eq!(unprobed_heavy.supported_native_count, 0);
        assert_eq!(unprobed_heavy.blocked_device_count, 10);

        let report = audit_mobile_app_spec(&heavy_spec, &selected_refs);
        assert!(!report.overall_ok);
        assert_eq!(report.supported_native_count, 3);
        for v in &report.device_verdicts {
            if matches!(
                v.slug.as_str(),
                "samsung_galaxy_s24_ultra" | "google_pixel_9_pro" | "samsung_galaxy_tab_s10_plus"
            ) {
                assert_eq!(v.status, "supported_native", "{}", v.slug);
            } else {
                assert_eq!(v.status, "blocked", "{}", v.slug);
            }
        }

        // AGENTS.md Rule 3 & Rule 4: if a live-probed device had unmeasured RAM (`ram_measured == false`),
        // `tier2_builder_1gb` must NOT claim native fit!
        let seeker = fleet
            .iter_mut()
            .find(|d| d.slug == "solana_seeker")
            .unwrap();
        seeker.verified_live = true;
        seeker.ram_measured = false;
        seeker.ram_mib = 0;

        let unmeasured_check = MobileAppAuditSpec {
            app_id: "unmeasured-ram-check".into(),
            router_tools: Vec::new(),
            ui_nodes: Vec::new(),
            swl_actions: Vec::new(),
            peripheral_commands: Vec::new(),
            grants: Vec::new(),
            solana_features: Vec::new(),
            fallbacks: Vec::new(),
            model_tier: Some("tier2_builder_1gb".into()),
            app_in_foreground: true,
        };
        let single = vec![&*seeker];
        let r_unmeasured = audit_mobile_app_spec(&unmeasured_check, &single);
        assert!(!r_unmeasured.overall_ok);
        assert_eq!(r_unmeasured.device_verdicts[0].status, "blocked");
    }

    #[test]
    fn browserstack_receipt_ingestion_accepts_valid_sessions_and_rejects_dishonest_or_incomplete_ones(
    ) {
        let mut fleet = default_mobile_fleet();
        let s24u_template = fleet
            .iter()
            .find(|d| d.slug == "samsung_galaxy_s24_ultra")
            .unwrap()
            .to_peripheral_inventory_json();

        let mut valid_app_inv = s24u_template.clone();
        valid_app_inv["ram_mib"] = json!(11800);
        valid_app_inv["verified_live"] = json!(true);
        valid_app_inv["airgap_verified"] = json!(true);
        valid_app_inv["probed_at_ms"] = json!(1_765_700_000_000u64);

        let mut incomplete_app_inv = s24u_template;
        incomplete_app_inv["interfaces"]
            .as_array_mut()
            .unwrap()
            .pop();

        let receipts = vec![
            // Valid iPhone 16 Pro Safari Mobile Web receipt
            BrowserStackSessionReceipt {
                slug: "iphone_16_pro".into(),
                session_id: "bs_web_abc123".into(),
                kind: "mobile_web".into(),
                status: "passed".into(),
                web_probe: Some(json!({
                    "viewport": {"width": 402, "height": 874, "dpr": 3},
                    "capabilities": {
                        "webgpu": true,
                        "webassembly": true,
                        "webaudio_pcm": true,
                        "webauthn_passkeys": true
                    }
                })),
                horizontal_overflow: Some(false),
                phi_overlap_px: Some(0),
                ..Default::default()
            },
            // Valid Galaxy S24 Ultra App Automate receipt
            BrowserStackSessionReceipt {
                slug: "samsung_galaxy_s24_ultra".into(),
                session_id: "bs_app_def456".into(),
                kind: "app_automate".into(),
                status: "passed".into(),
                peripheral_inventory: Some(valid_app_inv),
                ..Default::default()
            },
            // Invalid: 0x0 viewport
            BrowserStackSessionReceipt {
                slug: "iphone_15".into(),
                session_id: "bs_zero_vp".into(),
                kind: "mobile_web".into(),
                status: "passed".into(),
                web_probe: Some(json!({
                    "viewport": {"width": 0, "height": 0},
                    "capabilities": {"webassembly": true, "webaudio_pcm": true, "webauthn_passkeys": true}
                })),
                horizontal_overflow: Some(false),
                phi_overlap_px: Some(0),
                ..Default::default()
            },
            // Invalid: Phi mascot overlap > 0
            BrowserStackSessionReceipt {
                slug: "iphone_se_2022".into(),
                session_id: "bs_phi_overlap".into(),
                kind: "mobile_web".into(),
                status: "passed".into(),
                web_probe: Some(json!({
                    "viewport": {"width": 375, "height": 667},
                    "capabilities": {"webassembly": true, "webaudio_pcm": true, "webauthn_passkeys": true}
                })),
                horizontal_overflow: Some(false),
                phi_overlap_px: Some(14),
                ..Default::default()
            },
            // Invalid: incomplete <12 interface HAL inventory
            BrowserStackSessionReceipt {
                slug: "google_pixel_9_pro".into(),
                session_id: "bs_incomplete_hal".into(),
                kind: "app_automate".into(),
                status: "passed".into(),
                peripheral_inventory: Some(incomplete_app_inv),
                ..Default::default()
            },
        ];

        let report = ingest_browserstack_receipts(&mut fleet, &receipts);
        assert_eq!(report.accepted_count, 2);
        assert_eq!(report.rejected_count, 3);

        let ip16 = fleet.iter().find(|d| d.slug == "iphone_16_pro").unwrap();
        assert!(!ip16.verified_live);
        assert!(!ip16.ram_measured);
        assert_eq!(
            ip16.measurement_source,
            "receipt_ingested:browserstack_web:bs_web_abc123"
        );
        assert_eq!(ip16.web.webgpu, "unmeasured");
        assert_eq!(ip16.web.browser_engine, "unmeasured");
        assert_eq!(ip16.web.webaudio_pcm, Some(true));
        assert_eq!(ip16.web.webauthn_passkeys, Some(true));
        assert_eq!(ip16.web.speech_synthesis, None);
        assert_eq!(ip16.web.refresh_rate_hz, None);
        assert_eq!(
            ip16.to_peripheral_inventory_json()["airgap_verified"],
            json!(false)
        );

        let s24u = fleet
            .iter()
            .find(|d| d.slug == "samsung_galaxy_s24_ultra")
            .unwrap();
        assert!(!s24u.verified_live);
        assert!(!s24u.ram_measured);
        assert_eq!(s24u.ram_mib, 12288);
        assert_eq!(s24u.probed_at_ms, 1_765_700_000_000);
        assert_eq!(s24u.interface_availability("usb_host"), "unmeasured");
        assert_eq!(s24u.interface_availability("biometric_hsm"), "unmeasured");
        assert_eq!(
            s24u.measurement_source,
            "receipt_ingested:browserstack_app:bs_app_def456"
        );
        assert_eq!(
            s24u.to_peripheral_inventory_json()["airgap_verified"],
            json!(false)
        );

        // Rejected targets must remain honestly unverified!
        for unverified_slug in ["iphone_15", "iphone_se_2022", "google_pixel_9_pro"] {
            let d = fleet.iter().find(|x| x.slug == unverified_slug).unwrap();
            assert!(!d.verified_live, "{unverified_slug}");
            assert_eq!(d.measurement_source, "reference_spec_unprobed");
        }
    }

    #[test]
    fn fail_closed_receipt_checks_reject_missing_metrics_unverified_and_mismatches() {
        let mut fleet = default_mobile_fleet();
        let valid_caps = json!({
            "webassembly": true,
            "webaudio_pcm": true,
            "webauthn_passkeys": true
        });
        let s24_inv = fleet
            .iter()
            .find(|d| d.slug == "samsung_galaxy_s24")
            .unwrap()
            .to_peripheral_inventory_json();

        let mut inv_unverified = s24_inv.clone();
        inv_unverified["verified_live"] = json!(false);
        inv_unverified["probed_at_ms"] = json!(1_765_700_000_111u64);

        let mut inv_zero_ts = s24_inv.clone();
        inv_zero_ts["verified_live"] = json!(true);
        inv_zero_ts["airgap_verified"] = json!(true);
        inv_zero_ts["probed_at_ms"] = json!(0);

        let mut inv_wrong_plat = s24_inv.clone();
        inv_wrong_plat["verified_live"] = json!(true);
        inv_wrong_plat["airgap_verified"] = json!(true);
        inv_wrong_plat["probed_at_ms"] = json!(1_765_700_000_222u64);
        inv_wrong_plat["platform"] = json!("ios");

        let mut inv_forged_unverified_airgap = s24_inv.clone();
        inv_forged_unverified_airgap["verified_live"] = json!(false);
        inv_forged_unverified_airgap["airgap_verified"] = json!(true);
        inv_forged_unverified_airgap["probed_at_ms"] = json!(1_765_700_000_444u64);

        let mut inv_forged_airgap_false = s24_inv.clone();
        inv_forged_airgap_false["verified_live"] = json!(true);
        inv_forged_airgap_false["airgap_verified"] = json!(false);
        inv_forged_airgap_false["probed_at_ms"] = json!(1_765_700_000_555u64);

        let mut inv_bad_avail = s24_inv;
        inv_bad_avail["verified_live"] = json!(true);
        inv_bad_avail["airgap_verified"] = json!(true);
        inv_bad_avail["probed_at_ms"] = json!(1_765_700_000_333u64);
        inv_bad_avail["interfaces"][0]["availability"] = json!("maybe_present");

        let receipts = vec![
            // Valid tablet receipt preserves "tablet" viewport_class and updates probed_at_ms
            BrowserStackSessionReceipt {
                slug: "samsung_galaxy_tab_s10_plus".into(),
                session_id: "bs_tab_ok".into(),
                kind: "mobile_web".into(),
                status: "passed".into(),
                probed_at_ms: Some(1_765_700_000_999),
                web_probe: Some(json!({
                    "userAgent": "Mozilla/5.0 (Linux; Android 15; SM-X820) AppleWebKit/537.36 Chrome/131.0 Mobile Safari/537.36",
                    "platform": "Linux armv81",
                    "viewport": {"width": 800, "height": 1280, "dpr": 2, "viewportClass": "tablet"},
                    "horizontalOverflow": false,
                    "phiOverlapPx": 0,
                    "capabilities": valid_caps
                })),
                horizontal_overflow: Some(false),
                phi_overlap_px: Some(0),
                ..Default::default()
            },
            // Fail closed: horizontal_overflow is None
            BrowserStackSessionReceipt {
                slug: "iphone_16_pro".into(),
                session_id: "bs_none_overflow".into(),
                kind: "mobile_web".into(),
                status: "passed".into(),
                web_probe: Some(json!({
                    "viewport": {"width": 402, "height": 874},
                    "capabilities": valid_caps
                })),
                horizontal_overflow: None,
                phi_overlap_px: Some(0),
                ..Default::default()
            },
            // Fail closed: phi_overlap_px is None
            BrowserStackSessionReceipt {
                slug: "iphone_15".into(),
                session_id: "bs_none_phi".into(),
                kind: "mobile_web".into(),
                status: "passed".into(),
                web_probe: Some(json!({
                    "viewport": {"width": 393, "height": 852},
                    "capabilities": valid_caps
                })),
                horizontal_overflow: Some(false),
                phi_overlap_px: None,
                ..Default::default()
            },
            // Fail closed: web_probe UA mismatch (Android UA on iPhone)
            BrowserStackSessionReceipt {
                slug: "iphone_14".into(),
                session_id: "bs_ua_mismatch".into(),
                kind: "mobile_web".into(),
                status: "passed".into(),
                web_probe: Some(json!({
                    "userAgent": "Mozilla/5.0 (Linux; Android 14; Pixel 8) Chrome/130.0",
                    "platform": "Linux armv81",
                    "viewport": {"width": 390, "height": 844},
                    "horizontalOverflow": false,
                    "phiOverlapPx": 0,
                    "capabilities": valid_caps
                })),
                horizontal_overflow: Some(false),
                phi_overlap_px: Some(0),
                ..Default::default()
            },
            // Fail closed: probed_at_ms == 0
            BrowserStackSessionReceipt {
                slug: "iphone_se_2022".into(),
                session_id: "bs_zero_ts".into(),
                kind: "mobile_web".into(),
                status: "passed".into(),
                probed_at_ms: Some(0),
                web_probe: Some(json!({
                    "viewport": {"width": 375, "height": 667},
                    "capabilities": valid_caps
                })),
                horizontal_overflow: Some(false),
                phi_overlap_px: Some(0),
                ..Default::default()
            },
            // Fail closed: app_automate verified_live == false
            BrowserStackSessionReceipt {
                slug: "samsung_galaxy_s24".into(),
                session_id: "bs_app_unverified".into(),
                kind: "app_automate".into(),
                status: "passed".into(),
                peripheral_inventory: Some(inv_unverified),
                ..Default::default()
            },
            // Fail closed: app_automate probed_at_ms == 0
            BrowserStackSessionReceipt {
                slug: "samsung_galaxy_s24".into(),
                session_id: "bs_app_zero_ts".into(),
                kind: "app_automate".into(),
                status: "passed".into(),
                peripheral_inventory: Some(inv_zero_ts),
                ..Default::default()
            },
            // Fail closed: app_automate platform mismatch
            BrowserStackSessionReceipt {
                slug: "samsung_galaxy_s24".into(),
                session_id: "bs_app_plat_mismatch".into(),
                kind: "app_automate".into(),
                status: "passed".into(),
                peripheral_inventory: Some(inv_wrong_plat),
                ..Default::default()
            },
            // Fail closed: app_automate invalid availability string
            BrowserStackSessionReceipt {
                slug: "samsung_galaxy_s24".into(),
                session_id: "bs_app_bad_avail".into(),
                kind: "app_automate".into(),
                status: "passed".into(),
                peripheral_inventory: Some(inv_bad_avail),
                ..Default::default()
            },
            // Fail closed: forged contradiction (`verified_live: false` + `airgap_verified: true`)
            BrowserStackSessionReceipt {
                slug: "samsung_galaxy_s24".into(),
                session_id: "bs_app_forged_unverified_airgap".into(),
                kind: "app_automate".into(),
                status: "passed".into(),
                peripheral_inventory: Some(inv_forged_unverified_airgap),
                ..Default::default()
            },
            // Fail closed: `airgap_verified: false` paired with `verified_live: true`
            BrowserStackSessionReceipt {
                slug: "samsung_galaxy_s24".into(),
                session_id: "bs_app_forged_airgap_false".into(),
                kind: "app_automate".into(),
                status: "passed".into(),
                peripheral_inventory: Some(inv_forged_airgap_false),
                ..Default::default()
            },
        ];

        let report = ingest_browserstack_receipts(&mut fleet, &receipts);
        assert_eq!(report.accepted_count, 1, "{:?}", report.rejections);
        assert_eq!(report.rejected_count, 10, "{:?}", report.accepted_slugs);
        let rejected_by_id: std::collections::BTreeMap<&str, &str> = report
            .rejections
            .iter()
            .map(|r| (r.session_id.as_str(), r.reason.as_str()))
            .collect();
        assert!(rejected_by_id["bs_app_zero_ts"].contains("probed_at_ms"));
        assert!(rejected_by_id["bs_app_forged_unverified_airgap"].contains("verified_live"));
        assert!(rejected_by_id["bs_app_forged_airgap_false"].contains("airgap_verified"));

        let tab = fleet
            .iter()
            .find(|d| d.slug == "samsung_galaxy_tab_s10_plus")
            .unwrap();
        assert!(!tab.verified_live);
        assert!(!tab.ram_measured);
        assert_eq!(
            tab.measurement_source,
            "receipt_ingested:browserstack_web:bs_tab_ok"
        );
        assert_eq!(tab.web.viewport_class, "tablet");
        assert_eq!(tab.web.webgpu, "unmeasured");
        assert_eq!(tab.web.browser_engine, "unmeasured");
        assert_eq!(tab.web.webaudio_pcm, Some(true));
        assert_eq!(tab.web.webauthn_passkeys, Some(true));
        assert_eq!(tab.web.speech_synthesis, None);
        assert_eq!(tab.web.refresh_rate_hz, None);
        assert_eq!(tab.probed_at_ms, 1_765_700_000_999);

        // Explicit boolean false / explicit web_probe keys are copied honestly without catalog leakage.
        let explicit_receipts = vec![
            BrowserStackSessionReceipt {
                slug: "iphone_15".into(),
                session_id: "bs_ip15_explicit_false".into(),
                kind: "mobile_web".into(),
                status: "passed".into(),
                probed_at_ms: Some(1_765_700_001_111),
                web_probe: Some(json!({
                    "browser_engine": "webkit_safari",
                    "refresh_rate_hz": 60,
                    "viewport": {"width": 393, "height": 852},
                    "horizontalOverflow": false,
                    "phiOverlapPx": 0,
                    "capabilities": {
                        "webgpu": false,
                        "webassembly": true,
                        "webaudio_pcm": true,
                        "speech_synthesis": false,
                        "webauthn_passkeys": true
                    }
                })),
                horizontal_overflow: Some(false),
                phi_overlap_px: Some(0),
                ..Default::default()
            },
            BrowserStackSessionReceipt {
                slug: "google_pixel_8".into(),
                session_id: "bs_p8_nonbool_webgpu".into(),
                kind: "mobile_web".into(),
                status: "passed".into(),
                probed_at_ms: Some(1_765_700_001_222),
                web_probe: Some(json!({
                    "viewport": {"width": 412, "height": 915},
                    "horizontalOverflow": false,
                    "phiOverlapPx": 0,
                    "capabilities": {
                        "webgpu": "unsupported_string",
                        "webassembly": true,
                        "webaudio_pcm": true,
                        "webauthn_passkeys": true
                    }
                })),
                horizontal_overflow: Some(false),
                phi_overlap_px: Some(0),
                ..Default::default()
            },
        ];
        let explicit_rep = ingest_browserstack_receipts(&mut fleet, &explicit_receipts);
        assert_eq!(
            explicit_rep.accepted_count, 2,
            "{:?}",
            explicit_rep.rejections
        );
        let ip15 = fleet.iter().find(|d| d.slug == "iphone_15").unwrap();
        assert_eq!(ip15.web.browser_engine, "webkit_safari");
        assert_eq!(ip15.web.webgpu, "unavailable");
        assert_eq!(ip15.web.speech_synthesis, Some(false));
        assert_eq!(ip15.web.refresh_rate_hz, Some(60));
        let p8 = fleet.iter().find(|d| d.slug == "google_pixel_8").unwrap();
        assert_eq!(p8.web.webgpu, "unmeasured");
        assert_eq!(p8.web.browser_engine, "unmeasured");
        assert_eq!(p8.web.speech_synthesis, None);
        assert_eq!(p8.web.refresh_rate_hz, None);
    }

    #[test]
    fn multi_pillar_and_all_os_receipts_validate_and_reject_dishonest_linux_cloud() {
        let mut fleet = default_mobile_fleet();
        let ts = Some(1_765_700_123_456);
        let desktop_probe = Some(json!({
            "viewport": {"width": 1920, "height": 1080},
            "horizontalOverflow": false,
            "phiOverlapPx": 0,
            "capabilities": {"webassembly": true, "webaudio_pcm": true}
        }));

        let receipts = vec![
            BrowserStackSessionReceipt {
                slug: "windows_11_chrome".into(),
                session_id: "bs_win11_001".into(),
                kind: "desktop_web".into(),
                status: "passed".into(),
                os: Some("Windows".into()),
                pillar: Some("web_automate".into()),
                probed_at_ms: ts,
                web_probe: desktop_probe.clone(),
                horizontal_overflow: Some(false),
                phi_overlap_px: Some(0),
                provenance: Some("browserstack_cloud".into()),
                runner: Some("browserstack_automate".into()),
                ..Default::default()
            },
            BrowserStackSessionReceipt {
                slug: "osx_sequoia_safari".into(),
                session_id: "bs_osx_002".into(),
                kind: "desktop_web".into(),
                status: "passed".into(),
                os: Some("OS X".into()),
                probed_at_ms: ts,
                web_probe: desktop_probe.clone(),
                horizontal_overflow: Some(false),
                phi_overlap_px: Some(0),
                provenance: Some("browserstack_cloud".into()),
                ..Default::default()
            },
            BrowserStackSessionReceipt {
                slug: "linux_local_chromium".into(),
                session_id: "local_linux_003".into(),
                kind: "desktop_web".into(),
                status: "passed".into(),
                os: Some("Linux (local/container)".into()),
                probed_at_ms: ts,
                web_probe: desktop_probe.clone(),
                horizontal_overflow: Some(false),
                phi_overlap_px: Some(0),
                provenance: Some("local_container".into()),
                runner: Some("local_or_container_playwright_chromium".into()),
                ..Default::default()
            },
            BrowserStackSessionReceipt {
                slug: "phi_wcag_scan".into(),
                session_id: "bs_a11y_004".into(),
                kind: "accessibility".into(),
                status: "passed".into(),
                os: Some("Windows".into()),
                probed_at_ms: ts,
                metrics: Some(
                    json!({"wcag_passed": true, "critical_issues": 0, "serious_issues": 0}),
                ),
                ..Default::default()
            },
            BrowserStackSessionReceipt {
                slug: "phi_percy_visual".into(),
                session_id: "bs_percy_005".into(),
                kind: "percy".into(),
                status: "passed".into(),
                os: Some("OS X".into()),
                probed_at_ms: ts,
                metrics: Some(json!({"snapshots_count": 6, "diff_count": 0, "approved": true})),
                ..Default::default()
            },
            BrowserStackSessionReceipt {
                slug: "phi_load_perf".into(),
                session_id: "bs_load_006".into(),
                kind: "load_test".into(),
                status: "passed".into(),
                os: Some("Linux (local/container)".into()),
                probed_at_ms: ts,
                provenance: Some("local_container".into()),
                metrics: Some(
                    json!({"requests_total": 500, "error_rate_pct": 0.0, "p95_latency_ms": 42.5}),
                ),
                ..Default::default()
            },
            BrowserStackSessionReceipt {
                slug: "phi_tm_run".into(),
                session_id: "bs_tm_007".into(),
                kind: "test_management".into(),
                status: "passed".into(),
                os: Some("iOS".into()),
                probed_at_ms: ts,
                metrics: Some(
                    json!({"test_run_id": "run_42", "test_case_id": "tc_101", "failed_cases": 0}),
                ),
                ..Default::default()
            },
            // Reject: Linux falsely claiming BrowserStack cloud provenance
            BrowserStackSessionReceipt {
                slug: "linux_fake_bs".into(),
                session_id: "bs_linux_fake".into(),
                kind: "desktop_web".into(),
                status: "passed".into(),
                os: Some("Linux".into()),
                probed_at_ms: ts,
                web_probe: desktop_probe,
                horizontal_overflow: Some(false),
                phi_overlap_px: Some(0),
                provenance: Some("browserstack_cloud".into()),
                ..Default::default()
            },
            // Reject: accessibility with serious_issues > 0
            BrowserStackSessionReceipt {
                slug: "phi_a11y_fail".into(),
                session_id: "bs_a11y_bad".into(),
                kind: "accessibility".into(),
                status: "passed".into(),
                os: Some("Windows".into()),
                probed_at_ms: ts,
                metrics: Some(
                    json!({"wcag_passed": true, "critical_issues": 0, "serious_issues": 2}),
                ),
                ..Default::default()
            },
            // Reject: percy missing metrics
            BrowserStackSessionReceipt {
                slug: "phi_percy_empty".into(),
                session_id: "bs_percy_bad".into(),
                kind: "percy".into(),
                status: "passed".into(),
                os: Some("OS X".into()),
                probed_at_ms: ts,
                metrics: None,
                ..Default::default()
            },
        ];

        let report = ingest_browserstack_receipts(&mut fleet, &receipts);
        assert_eq!(report.accepted_count, 7, "{:?}", report.rejections);
        assert_eq!(report.rejected_count, 3, "{:?}", report.accepted_slugs);
        assert_eq!(report.accepted_oses.get("Windows"), Some(&2));
        assert_eq!(report.accepted_oses.get("OS X"), Some(&2));
        assert_eq!(
            report.accepted_oses.get("Linux (local/container)"),
            Some(&2)
        );
        assert_eq!(report.accepted_oses.get("iOS"), Some(&1));
        assert_eq!(report.accepted_pillars.get("accessibility"), Some(&1));
        assert_eq!(report.accepted_pillars.get("percy"), Some(&1));
        assert_eq!(report.accepted_pillars.get("load_test"), Some(&1));
        assert_eq!(report.accepted_pillars.get("test_management"), Some(&1));
    }

    #[tokio::test]
    async fn tool_trait_execute_roundtrips_and_alignment_bundle_builds() {
        let mat_tool = MobileCapabilityMatrixTool;
        let prompt_out = mat_tool
            .execute(json!({"mode": "prompt", "devices": ["solana_seeker"]}))
            .await
            .unwrap();
        assert_eq!(prompt_out["fits"], true);
        assert!(prompt_out["measured_tokens"].as_u64().unwrap() > 100);

        let plan_out = mat_tool
            .execute(json!({"mode": "browserstack_plan"}))
            .await
            .unwrap();
        assert_eq!(plan_out["appium_version"], "2.19.0");

        let align =
            crate::cli::mobile_cmd::build_native_alignment_bundle(8787, 7777, None).unwrap();
        assert_eq!(align["ok"], true);
        assert!(align["selfware_toml_snippet"]
            .as_str()
            .unwrap()
            .contains("http://127.0.0.1:8787/v1"));
    }

    #[test]
    fn audit_rejects_removed_grid_widget_and_validates_seeker_preflight_schema() {
        let fleet = default_mobile_fleet();
        let selected: Vec<&MobileDeviceProfile> = fleet.iter().collect();

        let grid_spec = MobileAppAuditSpec {
            app_id: "grid-skew-check".into(),
            router_tools: vec!["create_micro_app".into()],
            ui_nodes: vec![UiNodeAuditSpec {
                kind: "Grid".into(),
                children_count: 1,
                wrap_on_compact: true,
                respects_phi_safe_area: Some(true),
            }],
            swl_actions: vec!["AppendRecord".into()],
            peripheral_commands: vec![],
            grants: vec![],
            solana_features: vec![],
            fallbacks: vec![],
            model_tier: None,
            app_in_foreground: true,
        };
        let grid_report = audit_mobile_app_spec(&grid_spec, &selected);
        assert!(!grid_report.overall_ok);
        assert_eq!(grid_report.blocked_device_count, 10);
        assert!(
            grid_report.global_errors.iter().any(|e| e.contains("Grid")),
            "expected Grid rejection, got {:?}",
            grid_report.global_errors
        );
        let grid_json = serde_json::to_string(&grid_report).unwrap();
        let grid_excerpt: String = grid_json.chars().take(240).collect();
        assert!(grid_excerpt.contains("\"blocked_device_count\":10"));

        let canonical_24 = [
            "VStack",
            "HStack",
            "Card",
            "Text",
            "Markdown",
            "Metric",
            "LineChart",
            "List",
            "Table",
            "Form",
            "TextInput",
            "Toggle",
            "Button",
            "Timer",
            "VoicePromptButton",
            "TabGroup",
            "Slider",
            "ProgressBar",
            "BarChart",
            "Checklist",
            "NumberInput",
            "SegmentedControl",
            "DatePicker",
            "SearchBar",
        ];
        let spec_24 = MobileAppAuditSpec {
            app_id: "e2e-24-audit".into(),
            router_tools: vec![],
            ui_nodes: canonical_24
                .into_iter()
                .map(|kind| UiNodeAuditSpec {
                    kind: kind.into(),
                    children_count: 0,
                    wrap_on_compact: false,
                    respects_phi_safe_area: Some(true),
                })
                .collect(),
            swl_actions: vec![],
            peripheral_commands: vec![],
            grants: vec![],
            solana_features: vec![],
            fallbacks: vec![],
            model_tier: None,
            app_in_foreground: true,
        };
        let report_24 = audit_mobile_app_spec(&spec_24, &selected);
        assert!(report_24.overall_ok);
        assert_eq!(report_24.supported_native_count, 0);
        assert_eq!(report_24.blocked_device_count, 0);
        assert_eq!(report_24.device_count, 10);
        assert!(report_24
            .device_verdicts
            .iter()
            .all(|v| v.status == "unverified_reference"));
        let ok_json = serde_json::to_string(&report_24).unwrap();
        let ok_excerpt: String = ok_json.chars().take(240).collect();
        assert!(ok_excerpt.contains("\"app_id\":\"e2e-24-audit\""));
        assert!(ok_excerpt.contains("\"blocked_device_count\":0"));
        assert!(ok_excerpt.contains("\"device_count\":10"));

        let top3_spec = MobileAppAuditSpec {
            app_id: "top100-three-new-widgets".into(),
            router_tools: vec!["create_micro_app".into()],
            ui_nodes: ["SuggestionChips", "KanbanBoard", "FlashcardDeck"]
                .into_iter()
                .map(|kind| UiNodeAuditSpec {
                    kind: kind.into(),
                    children_count: 1,
                    wrap_on_compact: true,
                    respects_phi_safe_area: Some(true),
                })
                .collect(),
            swl_actions: vec!["AppendRecord".into()],
            peripheral_commands: vec![],
            grants: vec![],
            solana_features: vec![],
            fallbacks: vec![],
            model_tier: None,
            app_in_foreground: true,
        };
        let top3_report = audit_mobile_app_spec(&top3_spec, &selected);
        assert!(
            top3_report.overall_ok,
            "expected new widgets to pass audit, got {:?}",
            top3_report.global_errors
        );

        let schema = seeker_tx_preflight_schema();
        assert_eq!(schema["function"]["name"], "seeker_tx_preflight");
        assert!(schema["function"]["description"]
            .as_str()
            .unwrap()
            .contains("warning_double"));

        let airlock_schema = airlock_sanitize_outbound_share_schema();
        assert_eq!(
            airlock_schema["function"]["name"],
            "airlock_sanitize_outbound_share"
        );
        assert!(airlock_schema["function"]["description"]
            .as_str()
            .unwrap()
            .contains("warning_double"));
    }

    #[test]
    fn m21_polish_receipt_edge_cases_null_caps_failed_cases_and_null_aliases() {
        let mut fleet = default_mobile_fleet();
        let ts = Some(1_765_700_123_456);
        let mk_desktop = |sid: &str, probe: Value| BrowserStackSessionReceipt {
            slug: sid.into(),
            session_id: sid.into(),
            kind: "desktop_web".into(),
            status: "passed".into(),
            os: Some("Windows".into()),
            probed_at_ms: ts,
            web_probe: Some(probe),
            horizontal_overflow: Some(false),
            phi_overlap_px: Some(0),
            ..Default::default()
        };

        let receipts = vec![
            // Accepted: desktop_web with omitted capabilities
            mk_desktop(
                "desk_omit_caps",
                json!({"viewport": {"width": 1280, "height": 800}}),
            ),
            // Rejected: desktop_web with capabilities: null
            mk_desktop(
                "desk_null_caps",
                json!({"viewport": {"width": 1280, "height": 800}, "capabilities": null}),
            ),
            // Rejected: desktop_web with capabilities: "bad"
            mk_desktop(
                "desk_bad_caps",
                json!({"viewport": {"width": 1280, "height": 800}, "capabilities": "bad"}),
            ),
            // Accepted: test_management with failed_cases omitted
            BrowserStackSessionReceipt {
                slug: "tm_omit_failed".into(),
                session_id: "tm_omit_failed".into(),
                kind: "test_management".into(),
                status: "passed".into(),
                os: Some("OS X".into()),
                probed_at_ms: ts,
                metrics: Some(json!({"test_run_id": "run_1", "test_case_id": "tc_1"})),
                ..Default::default()
            },
            // Rejected: test_management with malformed failed_cases ("2", -1, true, null, 1.5)
            BrowserStackSessionReceipt {
                slug: "tm_str_failed".into(),
                session_id: "tm_str_failed".into(),
                kind: "test_management".into(),
                status: "passed".into(),
                os: Some("OS X".into()),
                probed_at_ms: ts,
                metrics: Some(
                    json!({"test_run_id": "run_1", "test_case_id": "tc_1", "failed_cases": "2"}),
                ),
                ..Default::default()
            },
            BrowserStackSessionReceipt {
                slug: "tm_neg_failed".into(),
                session_id: "tm_neg_failed".into(),
                kind: "test_management".into(),
                status: "passed".into(),
                os: Some("OS X".into()),
                probed_at_ms: ts,
                metrics: Some(
                    json!({"test_run_id": "run_1", "test_case_id": "tc_1", "failed_cases": -1}),
                ),
                ..Default::default()
            },
            BrowserStackSessionReceipt {
                slug: "tm_bool_failed".into(),
                session_id: "tm_bool_failed".into(),
                kind: "test_management".into(),
                status: "passed".into(),
                os: Some("OS X".into()),
                probed_at_ms: ts,
                metrics: Some(
                    json!({"test_run_id": "run_1", "test_case_id": "tc_1", "failed_cases": true}),
                ),
                ..Default::default()
            },
            BrowserStackSessionReceipt {
                slug: "tm_null_failed".into(),
                session_id: "tm_null_failed".into(),
                kind: "test_management".into(),
                status: "passed".into(),
                os: Some("OS X".into()),
                probed_at_ms: ts,
                metrics: Some(
                    json!({"test_run_id": "run_1", "test_case_id": "tc_1", "failed_cases": null}),
                ),
                ..Default::default()
            },
            BrowserStackSessionReceipt {
                slug: "tm_float_failed".into(),
                session_id: "tm_float_failed".into(),
                kind: "test_management".into(),
                status: "passed".into(),
                os: Some("OS X".into()),
                probed_at_ms: ts,
                metrics: Some(
                    json!({"test_run_id": "run_1", "test_case_id": "tc_1", "failed_cases": 1.5}),
                ),
                ..Default::default()
            },
            // Null-alias shadowing:
            // Rejected: percy diff_count: null shadows unapproved_diffs: 3
            BrowserStackSessionReceipt {
                slug: "percy_null_alias_fail".into(),
                session_id: "percy_null_alias_fail".into(),
                kind: "percy".into(),
                status: "passed".into(),
                os: Some("OS X".into()),
                probed_at_ms: ts,
                metrics: Some(
                    json!({"snapshots_count": 5, "diff_count": null, "unapproved_diffs": 3}),
                ),
                ..Default::default()
            },
            // Accepted: percy primary keys null, valid alias keys
            BrowserStackSessionReceipt {
                slug: "percy_null_alias_ok".into(),
                session_id: "percy_null_alias_ok".into(),
                kind: "percy".into(),
                status: "passed".into(),
                os: Some("OS X".into()),
                probed_at_ms: ts,
                metrics: Some(
                    json!({"snapshots_count": null, "snapshots": 5, "diff_count": null, "unapproved_diffs": 0}),
                ),
                ..Default::default()
            },
            // Rejected: accessibility critical_issues: null shadows critical: 2
            BrowserStackSessionReceipt {
                slug: "a11y_null_alias_fail".into(),
                session_id: "a11y_null_alias_fail".into(),
                kind: "accessibility".into(),
                status: "passed".into(),
                os: Some("Windows".into()),
                probed_at_ms: ts,
                metrics: Some(json!({"critical_issues": null, "critical": 2, "serious_issues": 0})),
                ..Default::default()
            },
            // Accepted: accessibility primary keys null, valid alias keys
            BrowserStackSessionReceipt {
                slug: "a11y_null_alias_ok".into(),
                session_id: "a11y_null_alias_ok".into(),
                kind: "accessibility".into(),
                status: "passed".into(),
                os: Some("Windows".into()),
                probed_at_ms: ts,
                metrics: Some(
                    json!({"critical_issues": null, "critical": 0, "serious_issues": null, "serious": 0}),
                ),
                ..Default::default()
            },
            // Rejected: load_test error_rate_pct: null shadows error_rate: 8.0
            BrowserStackSessionReceipt {
                slug: "load_null_alias_fail".into(),
                session_id: "load_null_alias_fail".into(),
                kind: "load_test".into(),
                status: "passed".into(),
                os: Some("Windows".into()),
                probed_at_ms: ts,
                metrics: Some(
                    json!({"requests_total": null, "requests": 100, "error_rate_pct": null, "error_rate": 8.0, "p95_latency_ms": 20.0}),
                ),
                ..Default::default()
            },
            // Accepted: load_test primary keys null, valid alias keys
            BrowserStackSessionReceipt {
                slug: "load_null_alias_ok".into(),
                session_id: "load_null_alias_ok".into(),
                kind: "load_test".into(),
                status: "passed".into(),
                os: Some("Windows".into()),
                probed_at_ms: ts,
                metrics: Some(
                    json!({"requests_total": null, "requests": 100, "error_rate_pct": null, "error_rate": 0.5, "p95_latency_ms": 20.0}),
                ),
                ..Default::default()
            },
        ];

        let report = ingest_browserstack_receipts(&mut fleet, &receipts);
        assert_eq!(
            report.accepted_slugs,
            vec![
                "desk_omit_caps",
                "tm_omit_failed",
                "percy_null_alias_ok",
                "a11y_null_alias_ok",
                "load_null_alias_ok",
            ],
            "{:?}",
            report.rejections
        );
        assert_eq!(report.rejected_count, 10, "{:?}", report.accepted_slugs);
        let by_id: std::collections::BTreeMap<&str, &str> = report
            .rejections
            .iter()
            .map(|r| (r.session_id.as_str(), r.reason.as_str()))
            .collect();
        assert!(by_id["desk_null_caps"].contains("capability check failed"));
        assert!(by_id["desk_bad_caps"].contains("capability check failed"));
        assert!(by_id["percy_null_alias_fail"].contains("diff_count=3"));
        assert!(by_id["a11y_null_alias_fail"].contains("critical=2"));
        assert!(by_id["load_null_alias_fail"].contains("exceeds 5.0% ceiling"));
    }

    #[test]
    fn tier5_gap5_rejects_contradictory_nested_probed_at_ms_and_usb_host_inventory() {
        let mut fleet = default_mobile_fleet();
        let ts = 1_765_700_000_000u64;
        let base_ifaces = serde_json::to_value(
            fleet
                .iter()
                .find(|d| d.slug == "samsung_galaxy_s24_ultra")
                .unwrap()
                .interfaces
                .iter()
                .map(|(k, v)| {
                    json!({
                        "interface": k,
                        "availability": if k == "usb_host" { "hardware_absent" } else { v.as_str() }
                    })
                })
                .collect::<Vec<_>>(),
        )
        .unwrap();

        let contra_app_true_absent = json!({
            "platform": "android",
            "airgap_verified": true,
            "verified_live": true,
            "probed_at_ms": ts,
            "usb_host_supported": true,
            "interfaces": base_ifaces,
        });

        let avail_ifaces = serde_json::to_value(
            ALL_PERIPHERAL_INTERFACES
                .iter()
                .map(|&k| {
                    json!({
                        "interface": k,
                        "availability": if k == "usb_host" { "available" } else { "permission_required" }
                    })
                })
                .collect::<Vec<_>>(),
        )
        .unwrap();
        let contra_app_false_avail = json!({
            "platform": "android",
            "airgap_verified": true,
            "verified_live": true,
            "probed_at_ms": ts,
            "usb_host_supported": false,
            "interfaces": avail_ifaces,
        });

        let receipts = vec![
            BrowserStackSessionReceipt {
                slug: "mac_safari".into(),
                session_id: "desk_nested_zero".into(),
                kind: "desktop_web".into(),
                status: "passed".into(),
                os: Some("OS X".into()),
                probed_at_ms: Some(ts),
                horizontal_overflow: Some(false),
                phi_overlap_px: Some(0),
                web_probe: Some(json!({
                    "probed_at_ms": 0,
                    "viewport": {"width": 1440, "height": 900},
                })),
                ..Default::default()
            },
            BrowserStackSessionReceipt {
                slug: "win_edge".into(),
                session_id: "desk_nested_mismatch".into(),
                kind: "desktop_web".into(),
                status: "passed".into(),
                os: Some("Windows".into()),
                probed_at_ms: Some(ts),
                horizontal_overflow: Some(false),
                phi_overlap_px: Some(0),
                web_probe: Some(json!({
                    "probed_at_ms": ts + 1000,
                    "viewport": {"width": 1920, "height": 1080},
                })),
                ..Default::default()
            },
            BrowserStackSessionReceipt {
                slug: "win_a11y".into(),
                session_id: "a11y_metrics_zero".into(),
                kind: "accessibility".into(),
                status: "passed".into(),
                os: Some("Windows".into()),
                probed_at_ms: Some(ts),
                metrics: Some(json!({
                    "probed_at_ms": 0,
                    "critical_issues": 0,
                    "serious_issues": 0,
                })),
                ..Default::default()
            },
            BrowserStackSessionReceipt {
                slug: "samsung_galaxy_s24_ultra".into(),
                session_id: "app_usb_true_absent".into(),
                kind: "app_automate".into(),
                status: "passed".into(),
                peripheral_inventory: Some(contra_app_true_absent),
                ..Default::default()
            },
            BrowserStackSessionReceipt {
                slug: "samsung_galaxy_s24_ultra".into(),
                session_id: "app_usb_false_avail".into(),
                kind: "app_automate".into(),
                status: "passed".into(),
                peripheral_inventory: Some(contra_app_false_avail),
                ..Default::default()
            },
        ];

        let report = ingest_browserstack_receipts(&mut fleet, &receipts);
        assert_eq!(report.accepted_count, 0, "{:?}", report.accepted_slugs);
        assert_eq!(report.rejected_count, 5, "{:?}", report.rejections);
        let by_id: std::collections::BTreeMap<&str, &str> = report
            .rejections
            .iter()
            .map(|r| (r.session_id.as_str(), r.reason.as_str()))
            .collect();
        assert!(by_id["desk_nested_zero"].contains("web_probe.probed_at_ms"));
        assert!(by_id["desk_nested_mismatch"].contains("mismatches"));
        assert!(by_id["a11y_metrics_zero"].contains("metrics.probed_at_ms"));
        assert!(by_id["app_usb_true_absent"].contains("usb_host_supported"));
        assert!(by_id["app_usb_false_avail"].contains("usb_host_supported"));
    }
}
