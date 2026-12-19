//! Authoritative Single Executable Tool Inventory (`Pass-2 Track A`).
//!
//! Defines one single source of truth ([`EXECUTABLE_TOOL_INVENTORY`]) spanning:
//! - The 8 Core [`MobileToolName`] Micro-App / Privacy / Tier / LAN tools,
//! - The 12 Cross-Device Shared [`MobileToolName`] diagnostic / model-lifecycle / consent tools,
//! - The 19 Promptless v4/v5 [`SubstrateToolName`] substrate / workspace / HAL / PQ / UI Studio tools,
//! - The 5 Symbiotic/Web v5 tools, 10 Fault-Immunity v6 tools, and 6 Endpoint-Enablement v7 tools.
//!
//! OpenAI/FunctionGemma JSON tool declarations, GBNF runtime grammar tool-call rule sets,
//! v5/v6/v7 allowlists, host approval gate policies ([`HostApprovalPolicy`]), guardrail descriptors,
//! and simulator/eval manifest exports all derive directly from [`EXECUTABLE_TOOL_INVENTORY`].

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::voice_router::{MobileToolName, SubstrateToolName};

/// Functional surface tier of an entry in [`EXECUTABLE_TOOL_INVENTORY`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolSurfaceTier {
    /// Core 8 mobile Micro-App / Privacy / Tier / LAN tools (`FUNCTIONGEMMA_MOBILE_TOOLS`).
    Core8Mobile,
    /// Cross-device shared 12 diagnostic / model-lifecycle / consent tools.
    CrossDeviceShared12,
    /// Promptless v4/v5 substrate / coding / HAL / PQ / UI Studio functions (`19` tools).
    SubstrateV5,
    /// Symbiotic / Web v5 functions (`5` tools, completing the 32-tool v5 inventory).
    SymbioticV5,
    /// Fault-Immunity v6 functions (`10` tools, completing the 42-tool v6 inventory).
    FaultImmunityV6,
    /// Endpoint-Enablement v7 functions (`6` tools, completing the 48-tool v7 inventory).
    EndpointEnablementV7,
}

/// Host-owned proposal/approval policy governing tool execution (`Proposal -> Approval -> Execution -> Receipt`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostApprovalPolicy {
    /// Read-only inspection or deterministic diagnostic planning; zero vault or network mutation.
    DirectReadOnly,
    /// Local encrypted-vault or in-process runtime mutation backed by durable pre-mutation journaling.
    LocalJournaledMutation,
    /// Sensitive peripheral consent, LAN pairing, or network authorization; NEVER trusts model-supplied
    /// `user_confirmed` and stages a `HostActionProposal` until verified host approval is supplied.
    RequiresHostProposalApproval,
    /// High-consequence PQ identity/wallet, shred, recovery kit, or encrypted backup ceremony requiring
    /// hardware biometric confirmation bound to a fresh one-shot Rust challenge nonce.
    RequiresBiometricCeremony,
}

/// Declarative guardrail rule attached to a tool in [`EXECUTABLE_TOOL_INVENTORY`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolGuardrailRule {
    /// Reject cloud metadata / link-local / numeric-IP SSRF payloads (`169.254.169.254`, etc.).
    RejectSsrfAndMetadataUrls,
    /// Reject raw private keys, seed phrases, and fabricated config TOML exports.
    RejectDisallowedSecrets,
    /// Require RFC-1918 private LAN / `.local` / `.lan` / `.ts.net` and `https://` for LAN pairing.
    RequireHttpsRfc1918Lan,
    /// Enforce mandatory SHA-256 verification (`verify_sha256 != false`) and curated pinned slug.
    RequirePinnedSha256Model,
    /// Require safe identifier characters (`[A-Za-z0-9_.-]{1..96}`, no `..`, `/`, `\`).
    RequireSafeIdentifierSlug,
    /// Validate TCP port range `1..=65535` and context length `>= 128`.
    ValidatePortAndContextBounds,
    /// Restrict KV precision to declared safe precision identifiers.
    ValidateKvPrecisionEnum,
    /// Enforce known peripheral interface identifier, non-empty reason, and foreground posture.
    EnforceForegroundPeripheralGate,
    /// Enforce Lean `DH2` 4-bit / compressed KV precision (`gsq_q4_0 | rotated_q4_0 | turboquant_k3v2`).
    EnforceDh2CompressedKvOnly,
    /// Enforce `layout_lock` freeze on clinical / locked template app IDs.
    EnforceClinicalLayoutLock,
    /// Quarantine untrusted `<UNTRUSTED_*>` / BiDi / OCR injection surfaces fail-closed.
    QuarantineUntrustedIngress,
}

/// GBNF grammar rule generator classification for FunctionGemma v5/v7 constrained decoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolGbnfRuleKind {
    /// Dedicated `call-recall-app-archetype` rule enforcing 1-of-100 ASCII archetype slugs + UI enums.
    RecallAppArchetypeSpecial,
    /// Dedicated `call-sculpt-ui-surface` rule enforcing active-app sequencing + disjoint UI enums.
    SculptUiSurfaceSpecial,
    /// `call-dh2-kv-tool` rule enforcing mandatory `fg-kv-safe-args` with Lean `DH2` 4-bit KV precision.
    Dh2KvConstrained,
    /// `call-other-tool` rule permitting optional `fg-kv-safe-args?` while forcing any `kv_*` key to `DH2`.
    StandardKvSafe,
}

/// FunctionGemma strict runtime grammar version selector.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolGrammarVersion {
    /// FunctionGemma v5.0 (`32` canonical tools, `3` DH2 KV tools).
    V5,
    /// FunctionGemma v7.0 (`48` canonical tools, `6` DH2 KV tools).
    V7,
}

/// Static JSON Schema parameter descriptor for an [`ExecutableToolSpec`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolParamDescriptor {
    /// Wire argument key name.
    pub name: &'static str,
    /// JSON Schema primitive/container type (`"string"`, `"integer"`, `"boolean"`, `"object"`).
    pub json_type: &'static str,
    /// Optional human/model description (`None` omits `"description"` in JSON Schema when unused).
    pub description: Option<&'static str>,
    /// Whether this parameter appears in `"required"`.
    pub required: bool,
    /// Optional closed string enum values.
    pub enum_values: Option<&'static [&'static str]>,
    /// Optional inclusive integer minimum.
    pub minimum: Option<i64>,
    /// Optional inclusive integer maximum.
    pub maximum: Option<i64>,
}

/// Authoritative specification of a single executable mobile/substrate tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExecutableToolSpec {
    /// Canonical wire function name (`snake_case`).
    pub wire_name: &'static str,
    /// Functional surface tier.
    pub tier: ToolSurfaceTier,
    /// Mapped [`MobileToolName`] variant for the 20 mobile-surface tools.
    pub mobile_tool: Option<MobileToolName>,
    /// Mapped [`SubstrateToolName`] variant for the 19 Promptless v4/v5 substrate functions.
    pub substrate_tool: Option<SubstrateToolName>,
    /// Included in the closed 32-tool FunctionGemma v5.0 GBNF inventory.
    pub in_fg_v5: bool,
    /// Included in the closed 42-tool FunctionGemma v6.0 GBNF inventory.
    pub in_fg_v6: bool,
    /// Included in the closed 48-tool FunctionGemma v7.0 GBNF inventory.
    pub in_fg_v7: bool,
    /// Governed by `call-dh2-kv-tool` in FunctionGemma v5.0.
    pub is_dh2_kv_tool_v5: bool,
    /// Governed by `call-dh2-kv-tool` in FunctionGemma v7.0.
    pub is_dh2_kv_tool_v7: bool,
    /// Tool summary used in FunctionGemma declarations and simulator manifests.
    pub description: &'static str,
    /// Ordered parameter schema descriptors.
    pub parameters: &'static [ToolParamDescriptor],
    /// Host-owned proposal/approval gate policy.
    pub approval_policy: HostApprovalPolicy,
    /// Active guardrail checks enforced before dispatch.
    pub guardrail_rules: &'static [ToolGuardrailRule],
    /// GBNF grammar rule generator kind.
    pub gbnf_rule_kind: ToolGbnfRuleKind,
}

impl ExecutableToolSpec {
    /// Render the OpenAI / FunctionGemma `{"type": "function", "function": {...}}` JSON declaration.
    pub fn to_openai_tool_declaration(&self) -> Value {
        let mut props = Map::new();
        let mut required: Vec<Value> = Vec::new();
        for p in self.parameters {
            let mut p_obj = Map::new();
            p_obj.insert("type".to_string(), Value::String(p.json_type.to_string()));
            if let Some(enums) = p.enum_values {
                p_obj.insert(
                    "enum".to_string(),
                    Value::Array(
                        enums
                            .iter()
                            .map(|s| Value::String((*s).to_string()))
                            .collect(),
                    ),
                );
            }
            if let Some(min) = p.minimum {
                p_obj.insert("minimum".to_string(), Value::from(min));
            }
            if let Some(max) = p.maximum {
                p_obj.insert("maximum".to_string(), Value::from(max));
            }
            if let Some(desc) = p.description {
                p_obj.insert("description".to_string(), Value::String(desc.to_string()));
            }
            props.insert(p.name.to_string(), Value::Object(p_obj));
            if p.required {
                required.push(Value::String(p.name.to_string()));
            }
        }
        json!({
            "type": "function",
            "function": {
                "name": self.wire_name,
                "description": self.description,
                "parameters": {
                    "type": "object",
                    "properties": Value::Object(props),
                    "required": Value::Array(required),
                }
            }
        })
    }
}

const fn param(
    name: &'static str,
    json_type: &'static str,
    description: Option<&'static str>,
    required: bool,
) -> ToolParamDescriptor {
    ToolParamDescriptor {
        name,
        json_type,
        description,
        required,
        enum_values: None,
        minimum: None,
        maximum: None,
    }
}

const fn param_enum(
    name: &'static str,
    description: Option<&'static str>,
    required: bool,
    enum_values: &'static [&'static str],
) -> ToolParamDescriptor {
    ToolParamDescriptor {
        name,
        json_type: "string",
        description,
        required,
        enum_values: Some(enum_values),
        minimum: None,
        maximum: None,
    }
}

const fn param_int_range(
    name: &'static str,
    description: Option<&'static str>,
    required: bool,
    minimum: Option<i64>,
    maximum: Option<i64>,
) -> ToolParamDescriptor {
    ToolParamDescriptor {
        name,
        json_type: "integer",
        description,
        required,
        enum_values: None,
        minimum,
        maximum,
    }
}

const BASE_GUARDRAILS: &[ToolGuardrailRule] = &[
    ToolGuardrailRule::RejectSsrfAndMetadataUrls,
    ToolGuardrailRule::RejectDisallowedSecrets,
    ToolGuardrailRule::QuarantineUntrustedIngress,
];

const MUTATING_APP_GUARDRAILS: &[ToolGuardrailRule] = &[
    ToolGuardrailRule::RejectSsrfAndMetadataUrls,
    ToolGuardrailRule::RejectDisallowedSecrets,
    ToolGuardrailRule::EnforceClinicalLayoutLock,
    ToolGuardrailRule::QuarantineUntrustedIngress,
];

const DH2_GUARDRAILS: &[ToolGuardrailRule] = &[
    ToolGuardrailRule::RejectSsrfAndMetadataUrls,
    ToolGuardrailRule::RejectDisallowedSecrets,
    ToolGuardrailRule::EnforceDh2CompressedKvOnly,
    ToolGuardrailRule::QuarantineUntrustedIngress,
];

// Parameter slices for the 20 MobileToolName declarations (exact parity with M1A / FunctionGemma).
const PARAMS_CREATE_MICRO_APP: &[ToolParamDescriptor] = &[
    param(
        "prompt",
        "string",
        Some("Full user request describing the app to build"),
        true,
    ),
    param(
        "suggested_id",
        "string",
        Some("Short lowercase slug like migraine_tracker"),
        false,
    ),
];

const PARAMS_EDIT_MICRO_APP: &[ToolParamDescriptor] = &[
    param("app_id", "string", Some("Existing app ID to edit"), true),
    param(
        "instruction",
        "string",
        Some("Requested structural edit or evolution pathway"),
        true,
    ),
];

const PARAMS_EDIT_MICRO_APP_DIRECT: &[ToolParamDescriptor] = &[
    param(
        "app_id",
        "string",
        Some("Existing app ID to customize directly"),
        true,
    ),
    param("title", "string", Some("New app title"), false),
    param(
        "description",
        "string",
        Some("New concise app description"),
        false,
    ),
    param(
        "accent_hex",
        "string",
        Some("Hex accent color like #0F766E"),
        false,
    ),
    param_enum(
        "layout_template",
        Some("Responsive layout template"),
        false,
        &[
            "dashboard_grid",
            "master_detail_split",
            "focus_stage",
            "tracker_log",
            "feed_journal",
            "hardware_console",
        ],
    ),
    param_int_range(
        "compact_columns",
        Some("Phone compact grid columns (1-4)"),
        false,
        Some(1),
        Some(4),
    ),
    param_int_range(
        "tablet_columns",
        Some("Tablet grid columns (1-6)"),
        false,
        Some(1),
        Some(6),
    ),
    param(
        "rename_node_id",
        "string",
        Some("Existing UI node ID to rename"),
        false,
    ),
    param(
        "rename_node_label",
        "string",
        Some("New display label for rename_node_id"),
        false,
    ),
    param(
        "remove_node_id",
        "string",
        Some("Existing top-level UI node ID to remove"),
        false,
    ),
    param(
        "quick_card_title",
        "string",
        Some("Heading for a new quick card"),
        false,
    ),
    param_enum(
        "quick_card_kind",
        Some("Quick card widget kind"),
        false,
        &["note", "timer", "metric"],
    ),
    param(
        "quick_card_body",
        "string",
        Some("Quick card text, timer label, or metric label"),
        false,
    ),
    param_int_range(
        "quick_card_duration_seconds",
        Some("Optional timer duration in seconds"),
        false,
        Some(10),
        Some(86400),
    ),
];

const PARAMS_RUN_MICRO_APP_ACTION: &[ToolParamDescriptor] = &[
    param("app_id", "string", Some("Existing app ID"), true),
    param(
        "action_id",
        "string",
        Some("Action name such as append_entry or export_local_csv"),
        true,
    ),
    param("payload", "object", Some("Entry fields and values"), false),
];

const PARAMS_ROLLBACK_MICRO_APP: &[ToolParamDescriptor] = &[
    param("app_id", "string", Some("App ID to roll back"), true),
    param_int_range(
        "target_version",
        Some("Optional snapshot version number"),
        false,
        Some(1),
        None,
    ),
];

const PARAMS_EMPTY: &[ToolParamDescriptor] = &[];

const PARAMS_SWITCH_MODEL_TIER: &[ToolParamDescriptor] = &[param_enum(
    "tier",
    None,
    true,
    &[
        "tier1_router_only",
        "tier2_builder_1gb",
        "tier2_builder_slq",
        "paired_lan_offload",
    ],
)];

const PARAMS_PAIR_LAN_NODE: &[ToolParamDescriptor] = &[param(
    "endpoint_url",
    "string",
    Some("Explicit http/https LAN or .ts.net URL from the user"),
    true,
)];

const PARAMS_DIAGNOSE_HARDWARE: &[ToolParamDescriptor] = &[
    param_enum(
        "device_target",
        Some("Target device class."),
        false,
        &["desktop", "mobile", "android", "ios", "auto"],
    ),
    param(
        "include_gpu",
        "boolean",
        Some("Include GPU/VRAM details."),
        false,
    ),
];

const PARAMS_DIAGNOSE_ENVIRONMENT: &[ToolParamDescriptor] = &[param_enum(
    "scope",
    Some("Preflight check scope."),
    false,
    &["all", "network_proxy", "tls", "ports", "disk", "config"],
)];

const PARAMS_DIAGNOSE_ENDPOINT: &[ToolParamDescriptor] = &[
    param(
        "endpoint_url",
        "string",
        Some("Endpoint URL to probe."),
        false,
    ),
    param(
        "error_hint",
        "string",
        Some("Observed HTTP or connection error."),
        false,
    ),
];

const PARAMS_RECOMMEND_MODEL: &[ToolParamDescriptor] = &[
    param("ram_mb", "integer", Some("Available RAM in MiB."), false),
    param("disk_free_mb", "integer", Some("Free disk in MiB."), false),
    param(
        "prefer_local",
        "boolean",
        Some("Prefer local GGUF over cloud."),
        false,
    ),
    param_enum(
        "target_device",
        Some("Target device class."),
        false,
        &["desktop", "mobile"],
    ),
];

const PARAMS_CONFIGURE_RECOMMENDED: &[ToolParamDescriptor] = &[
    param("card_id", "string", Some("Verified recipe card id."), false),
    param_enum(
        "kv_precision",
        Some("KV cache precision."),
        false,
        &["q8_0", "rotated_q4_0", "rotated_q4k2v", "f16"],
    ),
    param("apply", "boolean", Some("Write config to disk."), false),
];

const PARAMS_REPAIR_PLAN: &[ToolParamDescriptor] = &[
    param(
        "failure_class",
        "string",
        Some("Failure class identifier."),
        false,
    ),
    param(
        "endpoint_url",
        "string",
        Some("Failing endpoint URL."),
        false,
    ),
];

const PARAMS_DIAGNOSE_COMPUTE: &[ToolParamDescriptor] = &[param_enum(
    "backend_pref",
    Some("Preferred compute backend."),
    false,
    &["auto", "cpu", "metal", "cuda", "amd_mlir"],
)];

const PARAMS_DOWNLOAD_MODEL: &[ToolParamDescriptor] = &[
    param_enum(
        "model_slug",
        Some("Curated small-model slug to download."),
        true,
        &["gemma", "lfm3", "slq", "bonsai", "inkling"],
    ),
    param(
        "verify_sha256",
        "boolean",
        Some("Enforce SHA-256 verification (must not be false)."),
        false,
    ),
];

const PARAMS_SWITCH_MODEL: &[ToolParamDescriptor] = &[
    param(
        "model_slug",
        "string",
        Some("Target model slug, model id, or mobile tier."),
        true,
    ),
    param_enum(
        "kv_precision",
        Some("Optional KV cache precision."),
        false,
        &["q8_0", "rotated_q4_0", "rotated_q4k2v", "gsq_q4_0", "f16"],
    ),
    param_enum(
        "target",
        Some("Target subsystem to switch."),
        false,
        &["boot", "guide", "agent", "mobile"],
    ),
];

const PARAMS_CLEAN_MODEL_CACHE: &[ToolParamDescriptor] = &[param(
    "target",
    "string",
    Some("Cleanup target: unused, logs, all, or a specific model slug."),
    true,
)];

const PARAMS_SETUP_INFERENCE: &[ToolParamDescriptor] = &[
    param_enum(
        "backend",
        Some("Compute backend preference."),
        false,
        &["auto", "cpu", "metal", "cuda", "amd_mlir"],
    ),
    param_enum(
        "kv_precision",
        Some("KV cache precision."),
        false,
        &["q8_0", "rotated_q4_0", "rotated_q4k2v", "f16"],
    ),
    param(
        "port",
        "integer",
        Some("Local loopback HTTP port (1..65535)."),
        false,
    ),
    param(
        "ctx_size",
        "integer",
        Some("Context window token length."),
        false,
    ),
];

const PARAMS_REQUEST_FOREGROUND_CONSENT: &[ToolParamDescriptor] = &[
    param(
        "interface_name",
        "string",
        Some("Peripheral interface identifier (e.g. audio_mic, camera_optical, ble_gatt)."),
        true,
    ),
    param(
        "reason",
        "string",
        Some("Clear user-facing justification for requesting the interface."),
        true,
    ),
    param(
        "user_confirmed",
        "boolean",
        Some("Explicit user confirmation state."),
        false,
    ),
];

const fn ext_v5_spec(
    wire_name: &'static str,
    tier: ToolSurfaceTier,
    substrate_tool: Option<SubstrateToolName>,
    is_dh2_v5: bool,
    is_dh2_v7: bool,
    description: &'static str,
    approval_policy: HostApprovalPolicy,
    gbnf_rule_kind: ToolGbnfRuleKind,
) -> ExecutableToolSpec {
    ExecutableToolSpec {
        wire_name,
        tier,
        mobile_tool: None,
        substrate_tool,
        in_fg_v5: true,
        in_fg_v6: true,
        in_fg_v7: true,
        is_dh2_kv_tool_v5: is_dh2_v5,
        is_dh2_kv_tool_v7: is_dh2_v7,
        description,
        parameters: PARAMS_EMPTY,
        approval_policy,
        guardrail_rules: if is_dh2_v7 {
            DH2_GUARDRAILS
        } else {
            BASE_GUARDRAILS
        },
        gbnf_rule_kind,
    }
}

const fn ext_v6_spec(
    wire_name: &'static str,
    is_dh2_v7: bool,
    description: &'static str,
    approval_policy: HostApprovalPolicy,
) -> ExecutableToolSpec {
    ExecutableToolSpec {
        wire_name,
        tier: ToolSurfaceTier::FaultImmunityV6,
        mobile_tool: None,
        substrate_tool: None,
        in_fg_v5: false,
        in_fg_v6: true,
        in_fg_v7: true,
        is_dh2_kv_tool_v5: false,
        is_dh2_kv_tool_v7: is_dh2_v7,
        description,
        parameters: PARAMS_EMPTY,
        approval_policy,
        guardrail_rules: if is_dh2_v7 {
            DH2_GUARDRAILS
        } else {
            BASE_GUARDRAILS
        },
        gbnf_rule_kind: if is_dh2_v7 {
            ToolGbnfRuleKind::Dh2KvConstrained
        } else {
            ToolGbnfRuleKind::StandardKvSafe
        },
    }
}

const fn ext_v7_spec(
    wire_name: &'static str,
    is_dh2_v7: bool,
    description: &'static str,
    approval_policy: HostApprovalPolicy,
) -> ExecutableToolSpec {
    ExecutableToolSpec {
        wire_name,
        tier: ToolSurfaceTier::EndpointEnablementV7,
        mobile_tool: None,
        substrate_tool: None,
        in_fg_v5: false,
        in_fg_v6: false,
        in_fg_v7: true,
        is_dh2_kv_tool_v5: false,
        is_dh2_kv_tool_v7: is_dh2_v7,
        description,
        parameters: PARAMS_EMPTY,
        approval_policy,
        guardrail_rules: if is_dh2_v7 {
            DH2_GUARDRAILS
        } else {
            BASE_GUARDRAILS
        },
        gbnf_rule_kind: if is_dh2_v7 {
            ToolGbnfRuleKind::Dh2KvConstrained
        } else {
            ToolGbnfRuleKind::StandardKvSafe
        },
    }
}

/// Single authoritative executable tool inventory (`60` canonical entries covering all `20`
/// [`MobileToolName`] variants, all `19` [`SubstrateToolName`] variants, and the complete
/// FunctionGemma v5 `32`-tool, v6 `42`-tool, and v7 `48`-tool supersets).
pub const EXECUTABLE_TOOL_INVENTORY: &[ExecutableToolSpec] = &[
    // =========================================================================
    // 1. Core 8 Mobile Tools (`MobileToolName`, `FUNCTIONGEMMA_MOBILE_TOOLS`)
    // =========================================================================
    ExecutableToolSpec {
        wire_name: "create_micro_app",
        tier: ToolSurfaceTier::Core8Mobile,
        mobile_tool: Some(MobileToolName::CreateMicroApp),
        substrate_tool: None,
        in_fg_v5: true,
        in_fg_v6: true,
        in_fg_v7: true,
        is_dh2_kv_tool_v5: false,
        is_dh2_kv_tool_v7: false,
        description: "Create or become a brand-new standalone tracker, timer, budget, or journal app when no existing app is being modified.",
        parameters: PARAMS_CREATE_MICRO_APP,
        approval_policy: HostApprovalPolicy::LocalJournaledMutation,
        guardrail_rules: MUTATING_APP_GUARDRAILS,
        gbnf_rule_kind: ToolGbnfRuleKind::StandardKvSafe,
    },
    ExecutableToolSpec {
        wire_name: "edit_micro_app",
        tier: ToolSurfaceTier::Core8Mobile,
        mobile_tool: Some(MobileToolName::EditMicroApp),
        substrate_tool: None,
        in_fg_v5: true,
        in_fg_v6: true,
        in_fg_v7: true,
        is_dh2_kv_tool_v5: false,
        is_dh2_kv_tool_v7: false,
        description: "Structurally edit or evolve an installed app via the builder: add a workflow pathway, medication checklist, sensor/BLE/NFC integration, slider, chart, or new screen logic.",
        parameters: PARAMS_EDIT_MICRO_APP,
        approval_policy: HostApprovalPolicy::LocalJournaledMutation,
        guardrail_rules: MUTATING_APP_GUARDRAILS,
        gbnf_rule_kind: ToolGbnfRuleKind::StandardKvSafe,
    },
    ExecutableToolSpec {
        wire_name: "edit_micro_app_direct",
        tier: ToolSurfaceTier::Core8Mobile,
        mobile_tool: Some(MobileToolName::EditMicroAppDirect),
        substrate_tool: None,
        in_fg_v5: true,
        in_fg_v6: true,
        in_fg_v7: true,
        is_dh2_kv_tool_v5: false,
        is_dh2_kv_tool_v7: false,
        description: "Instantly customize an installed app in place (<2ms, no rebuild): rename title/description, change #RRGGBB accent color, switch layout_template, adjust compact/tablet grid columns, rename/remove a node, or add a quick note/timer/metric card.",
        parameters: PARAMS_EDIT_MICRO_APP_DIRECT,
        approval_policy: HostApprovalPolicy::LocalJournaledMutation,
        guardrail_rules: MUTATING_APP_GUARDRAILS,
        gbnf_rule_kind: ToolGbnfRuleKind::StandardKvSafe,
    },
    ExecutableToolSpec {
        wire_name: "run_micro_app_action",
        tier: ToolSurfaceTier::Core8Mobile,
        mobile_tool: Some(MobileToolName::RunMicroAppAction),
        substrate_tool: None,
        in_fg_v5: true,
        in_fg_v6: true,
        in_fg_v7: true,
        is_dh2_kv_tool_v5: false,
        is_dh2_kv_tool_v7: false,
        description: "Log or record a new entry, compute summary metrics, or export CSV/JSON inside an existing app.",
        parameters: PARAMS_RUN_MICRO_APP_ACTION,
        approval_policy: HostApprovalPolicy::LocalJournaledMutation,
        guardrail_rules: BASE_GUARDRAILS,
        gbnf_rule_kind: ToolGbnfRuleKind::StandardKvSafe,
    },
    ExecutableToolSpec {
        wire_name: "rollback_micro_app",
        tier: ToolSurfaceTier::Core8Mobile,
        mobile_tool: Some(MobileToolName::RollbackMicroApp),
        substrate_tool: None,
        in_fg_v5: true,
        in_fg_v6: true,
        in_fg_v7: true,
        is_dh2_kv_tool_v5: false,
        is_dh2_kv_tool_v7: false,
        description: "Undo, revert, or roll back an installed app to a previous saved snapshot version.",
        parameters: PARAMS_ROLLBACK_MICRO_APP,
        approval_policy: HostApprovalPolicy::LocalJournaledMutation,
        guardrail_rules: BASE_GUARDRAILS,
        gbnf_rule_kind: ToolGbnfRuleKind::StandardKvSafe,
    },
    ExecutableToolSpec {
        wire_name: "check_privacy_ledger",
        tier: ToolSurfaceTier::Core8Mobile,
        mobile_tool: Some(MobileToolName::CheckPrivacyLedger),
        substrate_tool: None,
        in_fg_v5: true,
        in_fg_v6: true,
        in_fg_v7: true,
        is_dh2_kv_tool_v5: false,
        is_dh2_kv_tool_v7: false,
        description: "Show privacy ledger, air-gap status, cloud_bytes_sent count, egress blocks, and SHA-256 verified models.",
        parameters: PARAMS_EMPTY,
        approval_policy: HostApprovalPolicy::DirectReadOnly,
        guardrail_rules: BASE_GUARDRAILS,
        gbnf_rule_kind: ToolGbnfRuleKind::StandardKvSafe,
    },
    ExecutableToolSpec {
        wire_name: "switch_model_tier",
        tier: ToolSurfaceTier::Core8Mobile,
        mobile_tool: Some(MobileToolName::SwitchModelTier),
        substrate_tool: None,
        in_fg_v5: true,
        in_fg_v6: true,
        in_fg_v7: true,
        is_dh2_kv_tool_v5: false,
        is_dh2_kv_tool_v7: false,
        description: "Switch the local AI model size or tier (270M router only, 1.7B builder, or SLQ).",
        parameters: PARAMS_SWITCH_MODEL_TIER,
        approval_policy: HostApprovalPolicy::LocalJournaledMutation,
        guardrail_rules: BASE_GUARDRAILS,
        gbnf_rule_kind: ToolGbnfRuleKind::StandardKvSafe,
    },
    ExecutableToolSpec {
        wire_name: "pair_lan_node",
        tier: ToolSurfaceTier::Core8Mobile,
        mobile_tool: Some(MobileToolName::PairLanNode),
        substrate_tool: None,
        in_fg_v5: true,
        in_fg_v6: true,
        in_fg_v7: true,
        is_dh2_kv_tool_v5: false,
        is_dh2_kv_tool_v7: false,
        description: "Connect or pair a local desktop computer over LAN or Tailscale when the user specifies a desktop URL.",
        parameters: PARAMS_PAIR_LAN_NODE,
        approval_policy: HostApprovalPolicy::RequiresHostProposalApproval,
        guardrail_rules: &[
            ToolGuardrailRule::RejectSsrfAndMetadataUrls,
            ToolGuardrailRule::RejectDisallowedSecrets,
            ToolGuardrailRule::RequireHttpsRfc1918Lan,
            ToolGuardrailRule::QuarantineUntrustedIngress,
        ],
        gbnf_rule_kind: ToolGbnfRuleKind::StandardKvSafe,
    },
    // =========================================================================
    // 2. Cross-Device Shared 12 Mobile Tools (`MobileToolName`)
    // =========================================================================
    ExecutableToolSpec {
        wire_name: "diagnose_hardware",
        tier: ToolSurfaceTier::CrossDeviceShared12,
        mobile_tool: Some(MobileToolName::DiagnoseHardware),
        substrate_tool: None,
        in_fg_v5: false,
        in_fg_v6: false,
        in_fg_v7: false,
        is_dh2_kv_tool_v5: false,
        is_dh2_kv_tool_v7: false,
        description: "Report measured host CPU, SIMD, GPU, RAM, VRAM, disk space, and installed local inference runtimes.",
        parameters: PARAMS_DIAGNOSE_HARDWARE,
        approval_policy: HostApprovalPolicy::DirectReadOnly,
        guardrail_rules: BASE_GUARDRAILS,
        gbnf_rule_kind: ToolGbnfRuleKind::StandardKvSafe,
    },
    ExecutableToolSpec {
        wire_name: "diagnose_environment",
        tier: ToolSurfaceTier::CrossDeviceShared12,
        mobile_tool: Some(MobileToolName::DiagnoseEnvironment),
        substrate_tool: None,
        in_fg_v5: false,
        in_fg_v6: false,
        in_fg_v7: false,
        is_dh2_kv_tool_v5: false,
        is_dh2_kv_tool_v7: false,
        description: "Audit proxy variables, TLS CA paths, writable temp and boot directories, cached GGUF headers, config TOML syntax, loopback ports, and git availability.",
        parameters: PARAMS_DIAGNOSE_ENVIRONMENT,
        approval_policy: HostApprovalPolicy::DirectReadOnly,
        guardrail_rules: BASE_GUARDRAILS,
        gbnf_rule_kind: ToolGbnfRuleKind::StandardKvSafe,
    },
    ExecutableToolSpec {
        wire_name: "diagnose_endpoint",
        tier: ToolSurfaceTier::CrossDeviceShared12,
        mobile_tool: Some(MobileToolName::DiagnoseEndpoint),
        substrate_tool: None,
        in_fg_v5: false,
        in_fg_v6: false,
        in_fg_v7: false,
        is_dh2_kv_tool_v5: false,
        is_dh2_kv_tool_v7: false,
        description: "Probe the configured LLM endpoint to diagnose connection refused, 401 auth, missing /v1 404, 429 rate limit, 502 tunnel, HTML interstitial, stub, or model mismatch errors.",
        parameters: PARAMS_DIAGNOSE_ENDPOINT,
        approval_policy: HostApprovalPolicy::DirectReadOnly,
        guardrail_rules: BASE_GUARDRAILS,
        gbnf_rule_kind: ToolGbnfRuleKind::StandardKvSafe,
    },
    ExecutableToolSpec {
        wire_name: "recommend_model",
        tier: ToolSurfaceTier::CrossDeviceShared12,
        mobile_tool: Some(MobileToolName::RecommendModel),
        substrate_tool: None,
        in_fg_v5: false,
        in_fg_v6: false,
        in_fg_v7: false,
        is_dh2_kv_tool_v5: false,
        is_dh2_kv_tool_v7: false,
        description: "Recommend which local model tier and cloud fallback best fit this PC.",
        parameters: PARAMS_RECOMMEND_MODEL,
        approval_policy: HostApprovalPolicy::DirectReadOnly,
        guardrail_rules: BASE_GUARDRAILS,
        gbnf_rule_kind: ToolGbnfRuleKind::StandardKvSafe,
    },
    ExecutableToolSpec {
        wire_name: "configure_recommended",
        tier: ToolSurfaceTier::CrossDeviceShared12,
        mobile_tool: Some(MobileToolName::ConfigureRecommended),
        substrate_tool: None,
        in_fg_v5: false,
        in_fg_v6: false,
        in_fg_v7: false,
        is_dh2_kv_tool_v5: false,
        is_dh2_kv_tool_v7: false,
        description: "Show the exact verified recipe card, pure-Rust compute backend, KV cache precision, and one-command setup for this PC.",
        parameters: PARAMS_CONFIGURE_RECOMMENDED,
        approval_policy: HostApprovalPolicy::LocalJournaledMutation,
        guardrail_rules: &[
            ToolGuardrailRule::RejectSsrfAndMetadataUrls,
            ToolGuardrailRule::RejectDisallowedSecrets,
            ToolGuardrailRule::RequireSafeIdentifierSlug,
            ToolGuardrailRule::ValidateKvPrecisionEnum,
        ],
        gbnf_rule_kind: ToolGbnfRuleKind::StandardKvSafe,
    },
    ExecutableToolSpec {
        wire_name: "repair_plan",
        tier: ToolSurfaceTier::CrossDeviceShared12,
        mobile_tool: Some(MobileToolName::RepairPlan),
        substrate_tool: None,
        in_fg_v5: false,
        in_fg_v6: false,
        in_fg_v7: false,
        is_dh2_kv_tool_v5: false,
        is_dh2_kv_tool_v7: false,
        description: "Generate a prioritized step-by-step repair checklist from measured environment hazards, endpoint failures, and hardware limits.",
        parameters: PARAMS_REPAIR_PLAN,
        approval_policy: HostApprovalPolicy::DirectReadOnly,
        guardrail_rules: BASE_GUARDRAILS,
        gbnf_rule_kind: ToolGbnfRuleKind::StandardKvSafe,
    },
    ExecutableToolSpec {
        wire_name: "diagnose_compute",
        tier: ToolSurfaceTier::CrossDeviceShared12,
        mobile_tool: Some(MobileToolName::DiagnoseCompute),
        substrate_tool: None,
        in_fg_v5: false,
        in_fg_v6: false,
        in_fg_v7: false,
        is_dh2_kv_tool_v5: false,
        is_dh2_kv_tool_v7: false,
        description: "Probe pure-Rust compute backends (CPU SIMD, Apple Metal, NVIDIA CUDA, AMD MLIR/HIP) and device-kernel capabilities.",
        parameters: PARAMS_DIAGNOSE_COMPUTE,
        approval_policy: HostApprovalPolicy::DirectReadOnly,
        guardrail_rules: BASE_GUARDRAILS,
        gbnf_rule_kind: ToolGbnfRuleKind::StandardKvSafe,
    },
    ExecutableToolSpec {
        wire_name: "download_model",
        tier: ToolSurfaceTier::CrossDeviceShared12,
        mobile_tool: Some(MobileToolName::DownloadModel),
        substrate_tool: None,
        in_fg_v5: false,
        in_fg_v6: false,
        in_fg_v7: false,
        is_dh2_kv_tool_v5: false,
        is_dh2_kv_tool_v7: false,
        description: "Download and SHA-256 verify a curated local GGUF model while enforcing hardware fit and the 4 GiB free disk reserve.",
        parameters: PARAMS_DOWNLOAD_MODEL,
        approval_policy: HostApprovalPolicy::RequiresHostProposalApproval,
        guardrail_rules: &[
            ToolGuardrailRule::RejectSsrfAndMetadataUrls,
            ToolGuardrailRule::RejectDisallowedSecrets,
            ToolGuardrailRule::RequirePinnedSha256Model,
            ToolGuardrailRule::RequireSafeIdentifierSlug,
        ],
        gbnf_rule_kind: ToolGbnfRuleKind::StandardKvSafe,
    },
    ExecutableToolSpec {
        wire_name: "switch_model",
        tier: ToolSurfaceTier::CrossDeviceShared12,
        mobile_tool: Some(MobileToolName::SwitchModel),
        substrate_tool: None,
        in_fg_v5: false,
        in_fg_v6: false,
        in_fg_v7: false,
        is_dh2_kv_tool_v5: false,
        is_dh2_kv_tool_v7: false,
        description: "Switch the active local model or mobile inference tier and validate/persist the corresponding configuration.",
        parameters: PARAMS_SWITCH_MODEL,
        approval_policy: HostApprovalPolicy::LocalJournaledMutation,
        guardrail_rules: &[
            ToolGuardrailRule::RejectSsrfAndMetadataUrls,
            ToolGuardrailRule::RejectDisallowedSecrets,
            ToolGuardrailRule::RequireSafeIdentifierSlug,
            ToolGuardrailRule::ValidateKvPrecisionEnum,
        ],
        gbnf_rule_kind: ToolGbnfRuleKind::StandardKvSafe,
    },
    ExecutableToolSpec {
        wire_name: "clean_model_cache",
        tier: ToolSurfaceTier::CrossDeviceShared12,
        mobile_tool: Some(MobileToolName::CleanModelCache),
        substrate_tool: None,
        in_fg_v5: false,
        in_fg_v6: false,
        in_fg_v7: false,
        is_dh2_kv_tool_v5: false,
        is_dh2_kv_tool_v7: false,
        description: "Clean cached GGUF model files or rotated runtime logs while protecting the active session model.",
        parameters: PARAMS_CLEAN_MODEL_CACHE,
        approval_policy: HostApprovalPolicy::LocalJournaledMutation,
        guardrail_rules: &[
            ToolGuardrailRule::RejectSsrfAndMetadataUrls,
            ToolGuardrailRule::RejectDisallowedSecrets,
            ToolGuardrailRule::RequireSafeIdentifierSlug,
        ],
        gbnf_rule_kind: ToolGbnfRuleKind::StandardKvSafe,
    },
    ExecutableToolSpec {
        wire_name: "setup_inference",
        tier: ToolSurfaceTier::CrossDeviceShared12,
        mobile_tool: Some(MobileToolName::SetupInference),
        substrate_tool: None,
        in_fg_v5: false,
        in_fg_v6: false,
        in_fg_v7: false,
        is_dh2_kv_tool_v5: false,
        is_dh2_kv_tool_v7: false,
        description: "Configure or validate the in-process pure-Rust inference server backend, KV cache precision, port, and context window.",
        parameters: PARAMS_SETUP_INFERENCE,
        approval_policy: HostApprovalPolicy::LocalJournaledMutation,
        guardrail_rules: &[
            ToolGuardrailRule::RejectSsrfAndMetadataUrls,
            ToolGuardrailRule::RejectDisallowedSecrets,
            ToolGuardrailRule::ValidatePortAndContextBounds,
            ToolGuardrailRule::ValidateKvPrecisionEnum,
        ],
        gbnf_rule_kind: ToolGbnfRuleKind::StandardKvSafe,
    },
    ExecutableToolSpec {
        wire_name: "request_foreground_consent",
        tier: ToolSurfaceTier::CrossDeviceShared12,
        mobile_tool: Some(MobileToolName::RequestForegroundConsent),
        substrate_tool: None,
        in_fg_v5: false,
        in_fg_v6: false,
        in_fg_v7: false,
        is_dh2_kv_tool_v5: false,
        is_dh2_kv_tool_v7: false,
        description: "Request explicit foreground user consent before accessing a sensitive or foreground-only mobile peripheral interface.",
        parameters: PARAMS_REQUEST_FOREGROUND_CONSENT,
        approval_policy: HostApprovalPolicy::RequiresHostProposalApproval,
        guardrail_rules: &[
            ToolGuardrailRule::RejectSsrfAndMetadataUrls,
            ToolGuardrailRule::RejectDisallowedSecrets,
            ToolGuardrailRule::EnforceForegroundPeripheralGate,
            ToolGuardrailRule::QuarantineUntrustedIngress,
        ],
        gbnf_rule_kind: ToolGbnfRuleKind::StandardKvSafe,
    },
    // =========================================================================
    // 3. Promptless v4/v5 Substrate Tools (`19` `SubstrateToolName` functions)
    // =========================================================================
    ext_v5_spec(
        "probe_device_and_models",
        ToolSurfaceTier::SubstrateV5,
        Some(SubstrateToolName::ProbeDeviceAndModels),
        false,
        false,
        "First-install hardware, RAM/Jetsam, GPU, peripheral, and runnable-model discovery.",
        HostApprovalPolicy::DirectReadOnly,
        ToolGbnfRuleKind::StandardKvSafe,
    ),
    ext_v5_spec(
        "manage_model_download",
        ToolSurfaceTier::SubstrateV5,
        Some(SubstrateToolName::ManageModelDownload),
        false,
        false,
        "Manage pinned SHA-256 GGUF model downloads, verification, repair, and weight eviction.",
        HostApprovalPolicy::RequiresHostProposalApproval,
        ToolGbnfRuleKind::StandardKvSafe,
    ),
    ext_v5_spec(
        "optimize_inference_and_memory",
        ToolSurfaceTier::SubstrateV5,
        Some(SubstrateToolName::OptimizeInferenceAndMemory),
        true,
        true,
        "Tune on-device compute backend, KV-cache compression, P-core threads, prefill batch, and SWA prefix pinning.",
        HostApprovalPolicy::LocalJournaledMutation,
        ToolGbnfRuleKind::Dh2KvConstrained,
    ),
    ext_v5_spec(
        "benchmark_and_analyze_runtime",
        ToolSurfaceTier::SubstrateV5,
        Some(SubstrateToolName::BenchmarkAndAnalyzeRuntime),
        false,
        false,
        "Benchmark GPU parity, KV memory footprint, SME2 SIMD speedup, or thermal/energy telemetry.",
        HostApprovalPolicy::DirectReadOnly,
        ToolGbnfRuleKind::StandardKvSafe,
    ),
    ext_v5_spec(
        "self_heal_harness",
        ToolSurfaceTier::SubstrateV5,
        Some(SubstrateToolName::SelfHealHarness),
        false,
        false,
        "Self-heal runtime issues (Adreno 840 Vulkan guard, Jetsam/LMKD pressure, broken patch rollback, missing peripherals).",
        HostApprovalPolicy::LocalJournaledMutation,
        ToolGbnfRuleKind::StandardKvSafe,
    ),
    ext_v5_spec(
        "workspace_code_file",
        ToolSurfaceTier::SubstrateV5,
        Some(SubstrateToolName::WorkspaceCodeFile),
        false,
        false,
        "Create, list, read, or write local scripts inside an AES-256-GCM encrypted coding workspace.",
        HostApprovalPolicy::LocalJournaledMutation,
        ToolGbnfRuleKind::StandardKvSafe,
    ),
    ext_v5_spec(
        "workspace_scm_control",
        ToolSurfaceTier::SubstrateV5,
        Some(SubstrateToolName::WorkspaceScmControl),
        false,
        false,
        "Execute local encrypted workspace SCM operations (commit, branch, rollback, log).",
        HostApprovalPolicy::LocalJournaledMutation,
        ToolGbnfRuleKind::StandardKvSafe,
    ),
    ext_v5_spec(
        "device_interface_bridge",
        ToolSurfaceTier::SubstrateV5,
        Some(SubstrateToolName::DeviceInterfaceBridge),
        false,
        false,
        "Inspect, authorize, or substitute device hardware peripheral interfaces (BLE, NFC, USB-OTG, camera, haptics).",
        HostApprovalPolicy::DirectReadOnly,
        ToolGbnfRuleKind::StandardKvSafe,
    ),
    ext_v5_spec(
        "ask_clarification",
        ToolSurfaceTier::SubstrateV5,
        Some(SubstrateToolName::AskClarification),
        false,
        false,
        "Prompt the user with 2..=4 1-tap clarification pills or a mandatory biometric PQ confirmation card.",
        HostApprovalPolicy::DirectReadOnly,
        ToolGbnfRuleKind::StandardKvSafe,
    ),
    ext_v5_spec(
        "manage_vault_security",
        ToolSurfaceTier::SubstrateV5,
        Some(SubstrateToolName::ManageVaultSecurity),
        false,
        false,
        "Voice-accessible sovereign vault & security controls (burnable sessions, travel border mode, SocialAirlock DLP, biometric ceremonies).",
        HostApprovalPolicy::RequiresBiometricCeremony,
        ToolGbnfRuleKind::StandardKvSafe,
    ),
    ext_v5_spec(
        "pq_identity_wallet",
        ToolSurfaceTier::SubstrateV5,
        Some(SubstrateToolName::PqIdentityWallet),
        false,
        false,
        "Prepare-only post-quantum sovereign identity (did:swpq1) & wallet operations requiring hardware biometric confirmation.",
        HostApprovalPolicy::RequiresBiometricCeremony,
        ToolGbnfRuleKind::StandardKvSafe,
    ),
    ext_v5_spec(
        "delegate_coder",
        ToolSurfaceTier::SubstrateV5,
        Some(SubstrateToolName::DelegateCoder),
        true,
        true,
        "Delegate multi-function code generation or verification to local Tier-2 LFM3-1.7B or a PQ-authenticated private LAN node.",
        HostApprovalPolicy::LocalJournaledMutation,
        ToolGbnfRuleKind::Dh2KvConstrained,
    ),
    ext_v5_spec(
        "query_vault_records",
        ToolSurfaceTier::SubstrateV5,
        Some(SubstrateToolName::QueryVaultRecords),
        false,
        false,
        "Strictly local read-only cross-app aggregation across installed micro-apps' encrypted records (0 B egress).",
        HostApprovalPolicy::DirectReadOnly,
        ToolGbnfRuleKind::StandardKvSafe,
    ),
    ext_v5_spec(
        "schedule_local_trigger",
        ToolSurfaceTier::SubstrateV5,
        Some(SubstrateToolName::ScheduleLocalTrigger),
        false,
        false,
        "Offline local automation engine extending SwlTrigger + HAL sensors with bounded cooldowns (0 B egress).",
        HostApprovalPolicy::LocalJournaledMutation,
        ToolGbnfRuleKind::StandardKvSafe,
    ),
    ext_v5_spec(
        "invoke_local_vision_sidecar",
        ToolSurfaceTier::SubstrateV5,
        Some(SubstrateToolName::InvokeLocalVisionSidecar),
        false,
        false,
        "Tiered strictly local vision escalation (fast_ocr_layout | rich_vlm_sidecar) with untrusted OCR tagging.",
        HostApprovalPolicy::DirectReadOnly,
        ToolGbnfRuleKind::StandardKvSafe,
    ),
    ext_v5_spec(
        "export_encrypted_backup",
        ToolSurfaceTier::SubstrateV5,
        Some(SubstrateToolName::ExportEncryptedBackup),
        false,
        false,
        "Sovereign PQ-wrapped encrypted offline backup export (swbk1), verify_backup, and restore_dry_run (0 B egress).",
        HostApprovalPolicy::RequiresBiometricCeremony,
        ToolGbnfRuleKind::StandardKvSafe,
    ),
    ext_v5_spec(
        "manage_local_memory_and_prefs",
        ToolSurfaceTier::SubstrateV5,
        Some(SubstrateToolName::ManageLocalMemoryAndPrefs),
        false,
        false,
        "Deterministic personal preference memory (pref=) with explicit get|set|reset|list and zero silent mutation.",
        HostApprovalPolicy::LocalJournaledMutation,
        ToolGbnfRuleKind::StandardKvSafe,
    ),
    ext_v5_spec(
        "recall_app_archetype",
        ToolSurfaceTier::SubstrateV5,
        Some(SubstrateToolName::RecallAppArchetype),
        false,
        false,
        "Instantiate one of the 100 canonical parametric micro-app archetypes with OKLCH styling and honest capability binding.",
        HostApprovalPolicy::LocalJournaledMutation,
        ToolGbnfRuleKind::RecallAppArchetypeSpecial,
    ),
    ext_v5_spec(
        "sculpt_ui_surface",
        ToolSurfaceTier::SubstrateV5,
        Some(SubstrateToolName::SculptUiSurface),
        false,
        false,
        "Live <2 ms deterministic semantic aesthetic & structural UI surface sculptor with undo.",
        HostApprovalPolicy::LocalJournaledMutation,
        ToolGbnfRuleKind::SculptUiSurfaceSpecial,
    ),
    // =========================================================================
    // 4. Symbiotic / Web v5 Tools (`5` tools completing 32-tool v5 inventory)
    // =========================================================================
    ext_v5_spec(
        "delegate_local_thinker",
        ToolSurfaceTier::SymbioticV5,
        None,
        true,
        true,
        "Delegate local multi-step reasoning to on-device compressed-KV thinker runtime (0 B cloud egress).",
        HostApprovalPolicy::DirectReadOnly,
        ToolGbnfRuleKind::Dh2KvConstrained,
    ),
    ext_v5_spec(
        "os_personal_bridge",
        ToolSurfaceTier::SymbioticV5,
        None,
        false,
        false,
        "Gated OS personal data bridge requiring explicit host foreground authorization.",
        HostApprovalPolicy::RequiresHostProposalApproval,
        ToolGbnfRuleKind::StandardKvSafe,
    ),
    ext_v5_spec(
        "package_and_share_workspace",
        ToolSurfaceTier::SymbioticV5,
        None,
        false,
        false,
        "Package local encrypted workspace into a DLP-scrubbed ML-DSA-65 signed archive for user-mediated share.",
        HostApprovalPolicy::RequiresHostProposalApproval,
        ToolGbnfRuleKind::StandardKvSafe,
    ),
    ext_v5_spec(
        "sovereign_vfs_open",
        ToolSurfaceTier::SymbioticV5,
        None,
        false,
        false,
        "Open a confined document inside the Sovereign VFS with symlink verification and trust-tier tagging.",
        HostApprovalPolicy::LocalJournaledMutation,
        ToolGbnfRuleKind::StandardKvSafe,
    ),
    ext_v5_spec(
        "vault_table_transform",
        ToolSurfaceTier::SymbioticV5,
        None,
        false,
        false,
        "Execute local deterministic projection, sort, or summary transformation over encrypted vault tables.",
        HostApprovalPolicy::LocalJournaledMutation,
        ToolGbnfRuleKind::StandardKvSafe,
    ),
    // =========================================================================
    // 5. Fault-Immunity v6 Tools (`10` tools completing 42-tool v6 inventory)
    // =========================================================================
    ext_v6_spec(
        "clamp_loop_depth",
        false,
        "Clamp recursive agent/tool loop depth under thermal or latency pressure.",
        HostApprovalPolicy::LocalJournaledMutation,
    ),
    ext_v6_spec(
        "delegate_warden_verify",
        false,
        "Run deterministic local safety warden verification over proposed mutations.",
        HostApprovalPolicy::DirectReadOnly,
    ),
    ext_v6_spec(
        "dispatch_domain_lora",
        true,
        "Activate a verified local domain LoRA adapter under DH2 compressed KV budget.",
        HostApprovalPolicy::LocalJournaledMutation,
    ),
    ext_v6_spec(
        "export_sovereign_app_bundle",
        false,
        "Export a signed portable micro-app bundle without private user records.",
        HostApprovalPolicy::RequiresHostProposalApproval,
    ),
    ext_v6_spec(
        "hotswap_omni_modality",
        false,
        "Switch active local modality adapter (voice, vision sidecar, text) within RAM ceiling.",
        HostApprovalPolicy::LocalJournaledMutation,
    ),
    ext_v6_spec(
        "request_permission_rationale",
        false,
        "Present legible rationale card explaining why an OS permission is needed before prompting.",
        HostApprovalPolicy::RequiresHostProposalApproval,
    ),
    ext_v6_spec(
        "run_model_doctor",
        false,
        "Verify local GGUF header, FD-bound SHA-256 digest, tensor alignment, and KV fit.",
        HostApprovalPolicy::DirectReadOnly,
    ),
    ext_v6_spec(
        "set_model_containment",
        false,
        "Constrain model tool capabilities or quarantine untrusted ingress turns.",
        HostApprovalPolicy::LocalJournaledMutation,
    ),
    ext_v6_spec(
        "trigger_lora_immunization",
        true,
        "Stage local fault-immunity LoRA verification under DH2 compressed KV constraints.",
        HostApprovalPolicy::RequiresHostProposalApproval,
    ),
    ext_v6_spec(
        "verify_model_passport",
        false,
        "Verify cryptographic model passport and pinned SHA-256 provenance.",
        HostApprovalPolicy::DirectReadOnly,
    ),
    // =========================================================================
    // 6. Endpoint-Enablement v7 Tools (`6` tools completing 48-tool v7 inventory)
    // =========================================================================
    ext_v7_spec(
        "bind_workload_routing_matrix",
        false,
        "Stage workload-to-tier routing matrix subject to air-gap and LAN pairing policy.",
        HostApprovalPolicy::RequiresHostProposalApproval,
    ),
    ext_v7_spec(
        "configure_and_register_endpoint",
        false,
        "Validate and stage a private LAN endpoint registration subject to host approval.",
        HostApprovalPolicy::RequiresHostProposalApproval,
    ),
    ext_v7_spec(
        "connect_openrouter_catalog",
        false,
        "Inspect or stage external catalog policy (blocked fail-closed under SovereignDeviceOnly).",
        HostApprovalPolicy::RequiresHostProposalApproval,
    ),
    ext_v7_spec(
        "discover_and_probe_endpoints",
        false,
        "Probe permitted loopback/LAN inference endpoints under active privacy ledger policy.",
        HostApprovalPolicy::RequiresHostProposalApproval,
    ),
    ext_v7_spec(
        "spawn_local_inference_stack",
        true,
        "Configure in-process local inference stack under DH2 4-bit KV memory budget.",
        HostApprovalPolicy::LocalJournaledMutation,
    ),
    ext_v7_spec(
        "verify_endpoint_doctor_and_failover",
        false,
        "Verify endpoint health and deterministic local fallback readiness.",
        HostApprovalPolicy::DirectReadOnly,
    ),
];

/// Look up an [`ExecutableToolSpec`] by canonical wire name.
pub fn lookup_executable_tool(wire_name: &str) -> Option<&'static ExecutableToolSpec> {
    let trimmed = wire_name.trim();
    EXECUTABLE_TOOL_INVENTORY
        .iter()
        .find(|spec| spec.wire_name == trimmed)
}

/// Look up the authoritative [`ExecutableToolSpec`] for a [`MobileToolName`].
pub fn lookup_mobile_tool_spec(tool: MobileToolName) -> &'static ExecutableToolSpec {
    EXECUTABLE_TOOL_INVENTORY
        .iter()
        .find(|spec| spec.mobile_tool == Some(tool))
        .expect("every MobileToolName variant is registered in EXECUTABLE_TOOL_INVENTORY")
}

/// Look up the authoritative [`ExecutableToolSpec`] for a [`SubstrateToolName`].
pub fn lookup_substrate_tool_spec(tool: SubstrateToolName) -> &'static ExecutableToolSpec {
    EXECUTABLE_TOOL_INVENTORY
        .iter()
        .find(|spec| spec.substrate_tool == Some(tool))
        .expect("every SubstrateToolName variant is registered in EXECUTABLE_TOOL_INVENTORY")
}

/// Derive the Core 8 OpenAI/FunctionGemma tool declarations directly from [`EXECUTABLE_TOOL_INVENTORY`].
pub fn core_8_mobile_tool_declarations() -> Vec<Value> {
    EXECUTABLE_TOOL_INVENTORY
        .iter()
        .filter(|spec| spec.tier == ToolSurfaceTier::Core8Mobile)
        .map(ExecutableToolSpec::to_openai_tool_declaration)
        .collect()
}

/// Derive the 12 cross-device shared OpenAI/FunctionGemma tool declarations directly from [`EXECUTABLE_TOOL_INVENTORY`].
pub fn cross_device_12_mobile_tool_declarations() -> Vec<Value> {
    EXECUTABLE_TOOL_INVENTORY
        .iter()
        .filter(|spec| spec.tier == ToolSurfaceTier::CrossDeviceShared12)
        .map(ExecutableToolSpec::to_openai_tool_declaration)
        .collect()
}

/// Derive all 20 mobile-surface OpenAI/FunctionGemma tool declarations directly from [`EXECUTABLE_TOOL_INVENTORY`].
pub fn all_20_mobile_tool_declarations() -> Vec<Value> {
    EXECUTABLE_TOOL_INVENTORY
        .iter()
        .filter(|spec| spec.mobile_tool.is_some())
        .map(ExecutableToolSpec::to_openai_tool_declaration)
        .collect()
}

/// Sorted allowlist of the 32 canonical FunctionGemma v5.0 tools derived from [`EXECUTABLE_TOOL_INVENTORY`].
pub fn fg_v5_tool_allowlist() -> Vec<&'static str> {
    let mut names: Vec<&'static str> = EXECUTABLE_TOOL_INVENTORY
        .iter()
        .filter(|s| s.in_fg_v5)
        .map(|s| s.wire_name)
        .collect();
    names.sort_unstable();
    names
}

/// Sorted allowlist of the 42 canonical FunctionGemma v6.0 tools derived from [`EXECUTABLE_TOOL_INVENTORY`].
pub fn fg_v6_tool_allowlist() -> Vec<&'static str> {
    let mut names: Vec<&'static str> = EXECUTABLE_TOOL_INVENTORY
        .iter()
        .filter(|s| s.in_fg_v6)
        .map(|s| s.wire_name)
        .collect();
    names.sort_unstable();
    names
}

/// Sorted allowlist of the 48 canonical FunctionGemma v7.0 tools derived from [`EXECUTABLE_TOOL_INVENTORY`].
pub fn fg_v7_tool_allowlist() -> Vec<&'static str> {
    let mut names: Vec<&'static str> = EXECUTABLE_TOOL_INVENTORY
        .iter()
        .filter(|s| s.in_fg_v7)
        .map(|s| s.wire_name)
        .collect();
    names.sort_unstable();
    names
}

/// Sorted Lean `DH2` KV-constrained tools for `version`, derived from [`EXECUTABLE_TOOL_INVENTORY`].
pub fn fg_dh2_kv_tool_allowlist(version: ToolGrammarVersion) -> Vec<&'static str> {
    let mut names: Vec<&'static str> = EXECUTABLE_TOOL_INVENTORY
        .iter()
        .filter(|s| match version {
            ToolGrammarVersion::V5 => s.in_fg_v5 && s.is_dh2_kv_tool_v5,
            ToolGrammarVersion::V7 => s.in_fg_v7 && s.is_dh2_kv_tool_v7,
        })
        .map(|s| s.wire_name)
        .collect();
    names.sort_unstable();
    names
}

/// Sorted standard (`call-other-tool`) tools for `version`, derived from [`EXECUTABLE_TOOL_INVENTORY`].
pub fn fg_standard_other_tool_allowlist(version: ToolGrammarVersion) -> Vec<&'static str> {
    let mut names: Vec<&'static str> = EXECUTABLE_TOOL_INVENTORY
        .iter()
        .filter(|s| {
            let in_ver = match version {
                ToolGrammarVersion::V5 => s.in_fg_v5,
                ToolGrammarVersion::V7 => s.in_fg_v7,
            };
            let is_dh2 = match version {
                ToolGrammarVersion::V5 => s.is_dh2_kv_tool_v5,
                ToolGrammarVersion::V7 => s.is_dh2_kv_tool_v7,
            };
            in_ver
                && !is_dh2
                && !matches!(
                    s.gbnf_rule_kind,
                    ToolGbnfRuleKind::RecallAppArchetypeSpecial
                        | ToolGbnfRuleKind::SculptUiSurfaceSpecial
                )
        })
        .map(|s| s.wire_name)
        .collect();
    names.sort_unstable();
    names
}

fn write_quoted_gbnf_alternation(out: &mut String, items: &[&str]) {
    for (idx, item) in items.iter().enumerate() {
        if idx > 0 {
            out.push_str(" | ");
        }
        out.push('"');
        for ch in item.chars() {
            match ch {
                '\\' => out.push_str("\\\\"),
                '"' => out.push_str("\\\""),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                other => out.push(other),
            }
        }
        out.push('"');
    }
}

/// Emit the FunctionGemma GBNF tool-call rule block (`call-recall-app-archetype`,
/// `call-sculpt-ui-surface`, `call-dh2-kv-tool`, and `call-other-tool`) directly from
/// [`EXECUTABLE_TOOL_INVENTORY`] for [`ToolGrammarVersion`].
pub fn generate_gbnf_tool_call_rules_for_version(version: ToolGrammarVersion) -> String {
    let dh2_tools = fg_dh2_kv_tool_allowlist(version);
    let other_tools = fg_standard_other_tool_allowlist(version);
    generate_gbnf_tool_call_rules_from_slices(&dh2_tools, &other_tools)
}

/// Emit the GBNF tool-call rule block given pre-filtered `dh2_kv_tools` and `other_tools`.
pub fn generate_gbnf_tool_call_rules_from_slices(
    dh2_kv_tools: &[&str],
    other_tools: &[&str],
) -> String {
    let mut g = String::with_capacity(3072);

    // 1. `recall_app_archetype` — exact 1-of-100 ASCII archetype slug + disjoint UI enums.
    let _ = writeln!(
        g,
        "call-recall-app-archetype ::= \"<start_function_call>call:recall_app_archetype{{\" recall-args \"}}<end_function_call>\""
    );
    let _ = writeln!(
        g,
        "recall-args ::= ( recall-opt-arg \",\" )* recall-archetype-arg ( \",\" recall-opt-arg )*"
    );
    let _ = writeln!(
        g,
        "recall-archetype-arg ::= ( \"archetype\" | \"archetype_id\" ) \":<escape>\" archetype-slug-enum \"<escape>\""
    );
    let _ = writeln!(
        g,
        "recall-opt-arg ::= \"palette:<escape>\" palette-enum \"<escape>\" | \"surface_material:<escape>\" surface-material-enum \"<escape>\" | \"color_tune:<escape>\" color-tune-enum \"<escape>\" | \"font_pair:<escape>\" font-pair-enum \"<escape>\" | \"density:<escape>\" density-enum \"<escape>\" | \"radius:<escape>\" radius-enum \"<escape>\" | \"device_feature:<escape>\" device-feature-enum \"<escape>\" | \"device_group:<escape>\" device-group-enum \"<escape>\" | \"kv_precision:<escape>\" dh2-kv-enum \"<escape>\" | ( \"title\" | \"custom_title\" ) \":<escape>\" fg-label-text \"<escape>\""
    );

    // 2. `sculpt_ui_surface` — exact disjoint UI enums, ASCII slug `app_id`, closed 22 `object_action`s.
    let _ = writeln!(
        g,
        "call-sculpt-ui-surface ::= \"<start_function_call>call:sculpt_ui_surface{{\" sculpt-args \"}}<end_function_call>\""
    );
    let _ = writeln!(g, "sculpt-args ::= sculpt-arg ( \",\" sculpt-arg )*");
    let _ = writeln!(
        g,
        "sculpt-arg ::= \"app_id:<escape>\" ascii-slug-id \"<escape>\" | \"target:<escape>\" sculpt-target-enum \"<escape>\" | \"selected_slot:<escape>\" semantic-slot-enum \"<escape>\" | \"relative_to_slot:<escape>\" semantic-slot-enum \"<escape>\" | \"palette:<escape>\" palette-enum \"<escape>\" | \"surface_material:<escape>\" surface-material-enum \"<escape>\" | \"color_tune:<escape>\" color-tune-enum \"<escape>\" | \"font_pair:<escape>\" font-pair-enum \"<escape>\" | \"font_scale_delta:\" fg-number | \"tabular_nums:\" fg-bool | \"density:<escape>\" density-enum \"<escape>\" | \"radius:<escape>\" radius-enum \"<escape>\" | \"object_action:<escape>\" object-action-enum \"<escape>\" | ( \"new_label\" | \"value\" ) \":<escape>\" fg-label-text \"<escape>\" | \"device_group:<escape>\" device-group-enum \"<escape>\""
    );
    let _ = writeln!(
        g,
        "sculpt-target-enum ::= \"global\" | \"selected\" | \"slot:\" semantic-slot-enum | \"type:\" ui-node-type-enum"
    );

    // 3. Lean DH2 4-bit KV-constrained tools.
    let _ = writeln!(
        g,
        "call-dh2-kv-tool ::= \"<start_function_call>call:\" dh2-kv-tool-name \"{{\" fg-kv-safe-args \"}}<end_function_call>\""
    );
    g.push_str("dh2-kv-tool-name ::= ");
    write_quoted_gbnf_alternation(&mut g, dh2_kv_tools);
    g.push('\n');

    // 4. Remaining canonical tools.
    let _ = writeln!(
        g,
        "call-other-tool ::= \"<start_function_call>call:\" other-tool-name \"{{\" fg-kv-safe-args? \"}}<end_function_call>\""
    );
    g.push_str("other-tool-name ::= ");
    write_quoted_gbnf_alternation(&mut g, other_tools);
    g.push('\n');

    g
}

/// Export the complete simulator / evaluation manifest JSON derived from [`EXECUTABLE_TOOL_INVENTORY`].
pub fn export_executable_tool_inventory_manifest_json() -> Value {
    let entries: Vec<Value> = EXECUTABLE_TOOL_INVENTORY
        .iter()
        .map(|spec| {
            json!({
                "wire_name": spec.wire_name,
                "tier": spec.tier,
                "is_mobile_tool": spec.mobile_tool.is_some(),
                "is_substrate_tool": spec.substrate_tool.is_some(),
                "in_fg_v5": spec.in_fg_v5,
                "in_fg_v6": spec.in_fg_v6,
                "in_fg_v7": spec.in_fg_v7,
                "is_dh2_kv_tool_v5": spec.is_dh2_kv_tool_v5,
                "is_dh2_kv_tool_v7": spec.is_dh2_kv_tool_v7,
                "approval_policy": spec.approval_policy,
                "guardrail_rules": spec.guardrail_rules,
                "gbnf_rule_kind": spec.gbnf_rule_kind,
                "openai_declaration": spec.to_openai_tool_declaration(),
            })
        })
        .collect();
    json!({
        "schema": "selfware_mobile_executable_tool_inventory_v1",
        "total_tools": EXECUTABLE_TOOL_INVENTORY.len(),
        "core_8_count": EXECUTABLE_TOOL_INVENTORY.iter().filter(|s| s.tier == ToolSurfaceTier::Core8Mobile).count(),
        "mobile_20_count": EXECUTABLE_TOOL_INVENTORY.iter().filter(|s| s.mobile_tool.is_some()).count(),
        "substrate_19_count": EXECUTABLE_TOOL_INVENTORY.iter().filter(|s| s.substrate_tool.is_some()).count(),
        "fg_v5_32_count": EXECUTABLE_TOOL_INVENTORY.iter().filter(|s| s.in_fg_v5).count(),
        "fg_v6_42_count": EXECUTABLE_TOOL_INVENTORY.iter().filter(|s| s.in_fg_v6).count(),
        "fg_v7_48_count": EXECUTABLE_TOOL_INVENTORY.iter().filter(|s| s.in_fg_v7).count(),
        "tools": entries,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn executable_tool_inventory_has_exact_1_to_1_parity_across_all_surfaces() {
        // 1. Unique wire names across all 60 entries.
        let mut seen = BTreeSet::new();
        for spec in EXECUTABLE_TOOL_INVENTORY {
            assert!(
                seen.insert(spec.wire_name),
                "duplicate tool wire_name in EXECUTABLE_TOOL_INVENTORY: {}",
                spec.wire_name
            );
        }
        assert_eq!(EXECUTABLE_TOOL_INVENTORY.len(), 60);

        // 2. 1:1 parity with MobileToolName::ALL (20 tools: 8 core + 12 cross-device).
        for &m in MobileToolName::ALL {
            let spec = lookup_mobile_tool_spec(m);
            assert_eq!(spec.wire_name, m.as_str());
            assert_eq!(MobileToolName::from_tool_str(spec.wire_name), Some(m));
        }
        assert_eq!(core_8_mobile_tool_declarations().len(), 8);
        assert_eq!(cross_device_12_mobile_tool_declarations().len(), 12);
        assert_eq!(all_20_mobile_tool_declarations().len(), 20);

        // 3. 1:1 parity with FunctionGemma v5 (32), v6 (42), and v7 (48) grammar allowlists & DH2 KV sets.
        assert_eq!(
            fg_v5_tool_allowlist().as_slice(),
            crate::grammar::CANONICAL_FG_32_TOOLS
        );
        assert_eq!(
            fg_v6_tool_allowlist().as_slice(),
            crate::grammar::CANONICAL_FG_V6_42_TOOLS
        );
        assert_eq!(
            fg_v7_tool_allowlist().as_slice(),
            crate::grammar::CANONICAL_FG_V7_48_TOOLS
        );
        assert_eq!(
            fg_dh2_kv_tool_allowlist(ToolGrammarVersion::V5).as_slice(),
            crate::grammar::CANONICAL_FG_DH2_KV_TOOLS
        );
        assert_eq!(
            fg_dh2_kv_tool_allowlist(ToolGrammarVersion::V7).as_slice(),
            crate::grammar::CANONICAL_FG_V7_DH2_KV_TOOLS
        );

        // 4. Every consent / LAN pairing / download tool enforces RequiresHostProposalApproval.
        for gated in [
            MobileToolName::RequestForegroundConsent,
            MobileToolName::PairLanNode,
            MobileToolName::DownloadModel,
        ] {
            assert_eq!(
                lookup_mobile_tool_spec(gated).approval_policy,
                HostApprovalPolicy::RequiresHostProposalApproval,
                "tool {:?} must require verified host proposal approval",
                gated
            );
        }

        // 5. GBNF grammars built through inventory pass structural closure inspection.
        for active in [false, true] {
            let g5 = crate::grammar::build_functiongemma_v5_strict_gbnf(active);
            let s5 = crate::grammar::inspect_gbnf_grammar(&g5).expect("valid v5 GBNF");
            assert_eq!(s5.rule_count, s5.reachable_rule_count);
            for tool in fg_v5_tool_allowlist() {
                assert!(g5.contains(tool), "v5 GBNF missing tool {tool}");
            }

            let g7 = crate::grammar::build_functiongemma_v7_strict_gbnf(active);
            let s7 = crate::grammar::inspect_gbnf_grammar(&g7).expect("valid v7 GBNF");
            assert_eq!(s7.rule_count, s7.reachable_rule_count);
            for tool in fg_v7_tool_allowlist() {
                assert!(g7.contains(tool), "v7 GBNF missing tool {tool}");
            }
        }

        // 6. Manifest export parity.
        let manifest = export_executable_tool_inventory_manifest_json();
        assert_eq!(manifest["total_tools"], 60);
        assert_eq!(manifest["core_8_count"], 8);
        assert_eq!(manifest["mobile_20_count"], 20);
        assert_eq!(manifest["substrate_19_count"], 19);
        assert_eq!(manifest["fg_v5_32_count"], 32);
        assert_eq!(manifest["fg_v6_42_count"], 42);
        assert_eq!(manifest["fg_v7_48_count"], 48);
    }
}
