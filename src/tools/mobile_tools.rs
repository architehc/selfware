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

/// A single BrowserStack App Automate or Automate Mobile Web session receipt.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserStackSessionReceipt {
    /// Canonical device slug (e.g. `"iphone_16_pro"`, `"samsung_galaxy_s24_ultra"`).
    pub slug: String,
    /// BrowserStack session identifier (must be non-empty to count as live evidence).
    pub session_id: String,
    /// `"mobile_web"` or `"app_automate"`.
    pub kind: String,
    /// Session execution status (`"passed"` required for live verification).
    pub status: String,
    /// Output of `MOBILE_WEB_CAPABILITY_PROBE_JS` when `kind == "mobile_web"`.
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
}

/// Validate and merge BrowserStack cloud session receipts into `fleet`.
///
/// Enforces `AGENTS.md` Rule 3 honesty: receipts missing a `session_id`,
/// reporting non-`"passed"` status, `0x0` viewports, horizontal overflow,
/// `phi_overlap_px > 0`, missing core WebAssembly/WebAudio/Passkeys support, or
/// incomplete 12-interface HAL inventories are rejected and leave the target
/// device marked `verified_live: false` (`reference_spec_unprobed`).
pub(crate) fn ingest_browserstack_receipts(
    fleet: &mut [MobileDeviceProfile],
    receipts: &[BrowserStackSessionReceipt],
) -> BrowserStackIngestionReport {
    let mut accepted_slugs = Vec::new();
    let mut rejections = Vec::new();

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
        let Some(dev) = fleet.iter_mut().find(|d| d.slug == rec.slug) else {
            rejections.push(RejectedBrowserStackReceipt {
                slug: rec.slug.clone(),
                session_id: rec.session_id.clone(),
                reason: format!("unknown mobile device slug '{}'", rec.slug),
            });
            continue;
        };

        match rec.kind.trim() {
            "mobile_web" => {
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
                if rec.horizontal_overflow.unwrap_or(false) {
                    rejections.push(RejectedBrowserStackReceipt {
                        slug: rec.slug.clone(),
                        session_id: rec.session_id.clone(),
                        reason: "horizontal overflow detected (`scrollWidth > innerWidth`)".into(),
                    });
                    continue;
                }
                if rec.phi_overlap_px.unwrap_or(0) > 0 {
                    rejections.push(RejectedBrowserStackReceipt {
                        slug: rec.slug.clone(),
                        session_id: rec.session_id.clone(),
                        reason: format!(
                            "Phi mascot overlapped caption/controls by {} px",
                            rec.phi_overlap_px.unwrap_or(0)
                        ),
                    });
                    continue;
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

                let webgpu = probe
                    .pointer("/capabilities/webgpu")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                dev.web.viewport_logical_px = (width, height);
                dev.web.viewport_class = if width < 390 {
                    "compact".into()
                } else if width >= 700 {
                    "foldable".into()
                } else {
                    "flagship".into()
                };
                dev.web.webgpu = if webgpu {
                    "available".into()
                } else {
                    "unavailable".into()
                };
                dev.verified_live = true;
                dev.measurement_source = format!("browserstack_web:{session_trimmed}");
                accepted_slugs.push(dev.slug.clone());
            }
            "app_automate" => {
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
                let Some(rows) = inv.get("interfaces").and_then(Value::as_array) else {
                    rejections.push(RejectedBrowserStackReceipt {
                        slug: rec.slug.clone(),
                        session_id: rec.session_id.clone(),
                        reason: "`interfaces` array missing in `peripheral_inventory`".into(),
                    });
                    continue;
                };
                let mut parsed_ifaces = Vec::with_capacity(ALL_PERIPHERAL_INTERFACES.len());
                let mut missing_iface = None;
                for &expected in ALL_PERIPHERAL_INTERFACES {
                    if let Some(found) = rows
                        .iter()
                        .find(|r| r.get("interface").and_then(Value::as_str) == Some(expected))
                    {
                        let avail = found
                            .get("availability")
                            .and_then(Value::as_str)
                            .unwrap_or("hardware_absent");
                        parsed_ifaces.push((expected.to_string(), avail.to_string()));
                    } else {
                        missing_iface = Some(expected);
                        break;
                    }
                }
                if let Some(missing) = missing_iface {
                    rejections.push(RejectedBrowserStackReceipt {
                        slug: rec.slug.clone(),
                        session_id: rec.session_id.clone(),
                        reason: format!("incomplete 12-interface inventory: missing '{missing}'"),
                    });
                    continue;
                }

                dev.interfaces = parsed_ifaces;
                if let Some(usb) = inv.get("usb_host_supported").and_then(Value::as_bool) {
                    dev.usb_host_supported = usb;
                }
                if let Some(hsm) = inv
                    .get("strongbox_or_secure_enclave")
                    .and_then(Value::as_bool)
                {
                    dev.strongbox_or_secure_enclave = hsm;
                }
                if let Some(cam_val) = inv.get("cameras") {
                    if let Ok(cams) = serde_json::from_value::<CameraSummary>(cam_val.clone()) {
                        dev.cameras = cams;
                    }
                }
                if let Some(ram) = inv.get("ram_mib").and_then(Value::as_u64) {
                    if ram > 0 {
                        dev.ram_mib = ram;
                        dev.ram_measured = true;
                    }
                }
                dev.verified_live = true;
                dev.measurement_source = format!("browserstack_app:{session_trimmed}");
                accepted_slugs.push(dev.slug.clone());
            }
            other => {
                rejections.push(RejectedBrowserStackReceipt {
                    slug: rec.slug.clone(),
                    session_id: rec.session_id.clone(),
                    reason: format!(
                        "unsupported receipt kind '{other}' (expected 'mobile_web' or 'app_automate')"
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
    /// `"supported_native"`, `"compatible_via_fallback"`, or `"blocked"`.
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

        // 1. Hardware PeripheralInterface availability & transport fallbacks.
        for iface in &required_interfaces {
            let avail = dev.interface_availability(iface);
            if avail == "hardware_absent" {
                if iface == "usb_host" && (has_fallback("ble_gatt") || has_fallback("nfc_ndef")) {
                    let fb = if has_fallback("ble_gatt") {
                        "ble_gatt"
                    } else {
                        "nfc_ndef"
                    };
                    active_fallbacks.push(format!("usb_host->{fb}"));
                } else {
                    blockers.push(format!(
                        "interface `{iface}` is `hardware_absent` on {} and no transport fallback is declared",
                        dev.slug
                    ));
                }
            } else {
                active_services.push(format!("{iface}:{avail}"));
            }
        }

        if needs_barometer && dev.interface_availability("environment_sensors") == "hardware_absent"
        {
            if has_fallback("barometer_optional") {
                active_fallbacks.push("barometer->barometer_optional".into());
            } else {
                blockers.push(format!(
                    "`read_imu(include_barometer=true)` requested, but barometer is `hardware_absent` on {}",
                    dev.slug
                ));
            }
        }

        if needs_torch && !dev.cameras.has_torch {
            if has_fallback("torch_optional") {
                active_fallbacks.push("camera_torch->torch_optional".into());
            } else {
                blockers.push(format!(
                    "`camera_torch` requested, but `cameras.has_torch` is false on {}",
                    dev.slug
                ));
            }
        }

        // 2. Solana Mobile Stack 2.0 exclusives & mandatory Android/iOS fallbacks.
        for sf in &spec.solana_features {
            match sf.as_str() {
                "seed_vault_tee" => {
                    if dev.solana.seed_vault_tee == "available" {
                        active_services.push("solana:seed_vault_tee".into());
                    } else if has_fallback("biometric_challenge")
                        || has_fallback("webauthn_passkeys")
                        || has_fallback("qr_barcode")
                    {
                        active_fallbacks.push("seed_vault_tee->biometric_or_passkey".into());
                    } else {
                        blockers.push(format!(
                            "`seed_vault_tee` is `{}` on {}; declare `biometric_challenge`, `webauthn_passkeys`, or `qr_barcode` fallback",
                            dev.solana.seed_vault_tee, dev.slug
                        ));
                    }
                }
                "mobile_wallet_adapter_2" => {
                    if dev.solana.mobile_wallet_adapter_2 == "available" {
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
                            "`mobile_wallet_adapter_2` is `{}` on {}; declare `webauthn_passkeys`, `qr_barcode`, or `biometric_challenge` fallback",
                            dev.solana.mobile_wallet_adapter_2, dev.slug
                        ));
                    }
                }
                "seeker_genesis_token" => {
                    if dev.solana.seeker_genesis_token == "available" {
                        active_services.push("solana:seeker_genesis_token".into());
                    } else if has_fallback("soft_perk_gate") {
                        active_fallbacks.push("seeker_genesis_token->soft_perk_gate".into());
                    } else {
                        blockers.push(format!(
                            "`seeker_genesis_token` is `hardware_absent` on {}; declare `soft_perk_gate` so non-Seeker phones are not hard-blocked",
                            dev.slug
                        ));
                    }
                }
                "solana_dapp_store" => {
                    if dev.solana.solana_dapp_store {
                        active_services.push("solana:dapp_store".into());
                    } else if has_fallback("soft_perk_gate") {
                        active_fallbacks.push("solana_dapp_store->soft_perk_gate".into());
                    } else {
                        blockers.push(format!(
                            "`solana_dapp_store` is absent on {}; declare `soft_perk_gate`",
                            dev.slug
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

        // 4. Local GGUF model RAM tier fit (`AGENTS.md` Rule 3 & Rule 4: never invent RAM when unmeasured).
        if let Some(ref tier) = spec.model_tier {
            let ram_unmeasured_live = dev.verified_live && !dev.ram_measured;
            match tier.as_str() {
                "tier1_router_only" | "paired_lan_offload" => {
                    active_services.push(format!("model_tier:{tier}"));
                }
                "tier2_builder_1gb" => {
                    if !ram_unmeasured_live && dev.ram_mib >= 5_500 {
                        active_services.push("model_tier:tier2_builder_1gb".into());
                    } else if has_fallback("paired_lan_offload") {
                        active_fallbacks.push("tier2_builder_1gb->paired_lan_offload".into());
                    } else {
                        blockers.push(format!(
                            "`tier2_builder_1gb` requires >= 5500 MiB RAM (device {} has {} MiB, measured={}); declare `paired_lan_offload` fallback",
                            dev.slug, dev.ram_mib, !ram_unmeasured_live
                        ));
                    }
                }
                "tier2_builder_slq" => {
                    if !ram_unmeasured_live && dev.ram_mib >= 11_000 {
                        active_services.push("model_tier:tier2_builder_slq".into());
                    } else if has_fallback("paired_lan_offload") {
                        active_fallbacks.push("tier2_builder_slq->paired_lan_offload".into());
                    } else {
                        blockers.push(format!(
                            "`tier2_builder_slq` requires >= 11000 MiB RAM (device {} has {} MiB, measured={}); declare `paired_lan_offload` fallback",
                            dev.slug, dev.ram_mib, !ram_unmeasured_live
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
        } else {
            "supported_native"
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

    #[test]
    fn all_15_peripheral_commands_7_router_tools_27_widgets_9_actions_validate_across_all_10_phones(
    ) {
        assert_eq!(DECLARATIVE_UI_WIDGETS.len(), 27);
        let fleet = default_mobile_fleet();
        let selected: Vec<&MobileDeviceProfile> = fleet.iter().collect();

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

        let report = audit_mobile_app_spec(&spec, &selected);
        assert!(
            report.overall_ok,
            "expected overall_ok, got global_errors={:?}, verdicts={:?}",
            report.global_errors, report.device_verdicts
        );
        assert_eq!(report.device_count, 10);
        // Only Solana Seeker supports Seed Vault + MWA 2.0 + SGT + dApp Store + USB Host + 8GB natively.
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
        let fleet = default_mobile_fleet();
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

        // 2. Solana Seed Vault + SGT without fallbacks passes only `solana_seeker` and blocks the other 9 phones.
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
        let mut fleet = default_mobile_fleet();
        let selected_refs: Vec<&MobileDeviceProfile> = fleet.iter().collect();

        // Unwrapped 4-item HStack + `tier2_builder_slq` without `paired_lan_offload`:
        // Only >=11GB non-compact/non-foldable phones (`samsung_galaxy_s24_ultra`, `google_pixel_9_pro`) pass natively!
        // `samsung_galaxy_z_fold_6` has 12GB RAM, so it passes SLQ, but fails the unwrapped HStack cover-posture check!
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

        let report = audit_mobile_app_spec(&heavy_spec, &selected_refs);
        assert!(!report.overall_ok);
        assert_eq!(report.supported_native_count, 2);
        for v in &report.device_verdicts {
            if matches!(
                v.slug.as_str(),
                "samsung_galaxy_s24_ultra" | "google_pixel_9_pro"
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
                peripheral_inventory: None,
            },
            // Valid Galaxy S24 Ultra App Automate receipt
            BrowserStackSessionReceipt {
                slug: "samsung_galaxy_s24_ultra".into(),
                session_id: "bs_app_def456".into(),
                kind: "app_automate".into(),
                status: "passed".into(),
                web_probe: None,
                horizontal_overflow: None,
                phi_overlap_px: None,
                peripheral_inventory: Some(valid_app_inv),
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
                peripheral_inventory: None,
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
                peripheral_inventory: None,
            },
            // Invalid: incomplete <12 interface HAL inventory
            BrowserStackSessionReceipt {
                slug: "google_pixel_9_pro".into(),
                session_id: "bs_incomplete_hal".into(),
                kind: "app_automate".into(),
                status: "passed".into(),
                web_probe: None,
                horizontal_overflow: None,
                phi_overlap_px: None,
                peripheral_inventory: Some(incomplete_app_inv),
            },
        ];

        let report = ingest_browserstack_receipts(&mut fleet, &receipts);
        assert_eq!(report.accepted_count, 2);
        assert_eq!(report.rejected_count, 3);

        let ip16 = fleet.iter().find(|d| d.slug == "iphone_16_pro").unwrap();
        assert!(ip16.verified_live);
        assert_eq!(ip16.measurement_source, "browserstack_web:bs_web_abc123");
        assert_eq!(ip16.web.webgpu, "available");

        let s24u = fleet
            .iter()
            .find(|d| d.slug == "samsung_galaxy_s24_ultra")
            .unwrap();
        assert!(s24u.verified_live);
        assert!(s24u.ram_measured);
        assert_eq!(s24u.ram_mib, 11800);
        assert_eq!(s24u.measurement_source, "browserstack_app:bs_app_def456");

        // Rejected targets must remain honestly unverified!
        for unverified_slug in ["iphone_15", "iphone_se_2022", "google_pixel_9_pro"] {
            let d = fleet.iter().find(|x| x.slug == unverified_slug).unwrap();
            assert!(!d.verified_live, "{unverified_slug}");
            assert_eq!(d.measurement_source, "reference_spec_unprobed");
        }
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
        assert_eq!(report_24.blocked_device_count, 0);
        assert_eq!(report_24.device_count, 10);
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
}
