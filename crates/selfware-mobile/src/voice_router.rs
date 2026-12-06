//! Dual-Tier Voice-Guided Orchestrator & Mobile Device Capability Planner.
//!
//! Coordinates Selfware's mobile GSQ-RCO + 4-bit `RotatedQ4_0` KV cohort:
//! - **Tier 1 Router**: FunctionGemma 270M IT (`UD-Q6_K_XL`, 273 MB) with
//!   `tool_choice = "required"` declarations over 7 strictly bounded mobile actions.
//! - **Tier 2 Builder**: LFM3-1.7B GSQ-RCO (`IQ4_XS_RCO`, 954 MB, 4-bit `RotatedQ4_0` KV)
//!   guided by a compact `<= 950`-token Micro-App Builder system prompt.
//!
//! Works end-to-end immediately in offline/deterministic mode (synthesizing rich,
//! schema-verified starter Micro-Apps directly from voice transcripts) AND validates
//! live neural JSON emitted by the on-device GGUF engine with automatic vault rollback
//! safety.

use once_cell::sync::Lazy;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use thiserror::Error;

use crate::micro_app::{
    validate_app_id, validate_micro_app_bundle, ExportFormat, GuardrailCheck, GuardrailRule,
    MicroAppBundle, MicroAppError, SummaryOp, SwlAction, SwlMobileWorkflow, SwlTrigger, TabItem,
    TableColumn, UiNode,
};
use crate::privacy::PrivacyMode;
use crate::vault::{EncryptedVault, VaultError};

/// Tier 1 Router model identifier (FunctionGemma 270M IT `UD-Q6_K_XL`).
pub const TIER1_ROUTER_MODEL_ID: &str = "functiongemma-270m-it";
/// Tier 1 Router quantization tag.
pub const TIER1_ROUTER_QUANT: &str = "UD-Q6_K_XL";
/// Tier 1 Router exact GGUF weight size (273 MiB / 286,162,144 bytes).
pub const TIER1_ROUTER_SIZE_BYTES: u64 = 286_162_144;

/// Tier 2 Builder model identifier (LFM3-1.7B GSQ-RCO `IQ4_XS_RCO`).
pub const TIER2_BUILDER_MODEL_ID: &str = "lfm3-1.7b-gsq-1gb";
/// Tier 2 Builder quantization tag.
pub const TIER2_BUILDER_QUANT: &str = "IQ4_XS_RCO";
/// Tier 2 Builder exact GGUF weight size (954 MiB / 999,984,736 bytes).
pub const TIER2_BUILDER_SIZE_BYTES: u64 = 999_984_736;

/// Flagship Tier 2 SLQ Builder model identifier (LFM3-1.7B GSQ+SLQ `Q6_K_SLQ`).
pub const TIER2_SLQ_BUILDER_MODEL_ID: &str = "lfm3-1.7b-gsq-slq";
/// Flagship Tier 2 SLQ Builder quantization tag.
pub const TIER2_SLQ_BUILDER_QUANT: &str = "Q6_K_SLQ";
/// Flagship Tier 2 SLQ Builder exact GGUF weight size (1.59 GB).
pub const TIER2_SLQ_BUILDER_SIZE_BYTES: u64 = 1_587_721_664;

/// Default 4-bit KV-cache precision for mobile inference.
pub const MOBILE_KV_PRECISION: &str = "RotatedQ4_0";

/// Maximum allowed token budget for [`COMPACT_MICRO_APP_BUILDER_SYSTEM_PROMPT`].
pub const MAX_COMPACT_BUILDER_PROMPT_TOKENS: usize = 950;

/// Compact `<= 950`-token system prompt for Tier 2 LFM3-1.7B GSQ-RCO Micro-App synthesis.
///
/// Follows Selfware's compact local-model tool profile so <=2B on-device models retain
/// high schema fidelity without wasting prefill latency or mobile KV cache budget.
pub const COMPACT_MICRO_APP_BUILDER_SYSTEM_PROMPT: &str = "\
You are Selfware Mobile Builder running locally on-device (LFM3-1.7B GSQ-RCO, RotatedQ4_0 KV).
Output ONLY one compact minified single-line JSON object matching MicroAppBundle. No prose, no markdown fences, no indentation.

Hard safety & App Store 2.5.2 rules:
- Declarative JSON only: ZERO JS, ZERO HTML/<script>, ZERO shell commands, ZERO external URLs.
- id matches ^[a-z0-9_-]{1,48}$; version >= 1; optional accent_hex matches ^#[0-9a-fA-F]{6}$; tree depth <= 12; nodes <= 256.
- Every node id, tab id, guardrail id, and action id must be non-empty and unique.
- Every Button/Form/VoicePromptButton/Timer/Slider/SegmentedControl/Checklist/Trigger action_id must exist in swl_workflow.actions.
- Every ButtonTap button_id must match a Button or VoicePromptButton id in ui_tree.
- swl_workflow.triggers may ONLY contain VoicePhrase, ButtonTap, or DailyReminder (or empty []). NEVER put UiNode widgets in triggers.

Allowed UiNode `type` values (24 native 120 Hz widgets):
VStack, HStack, Card, Text, Markdown, Metric, LineChart, List, Table, Form, TextInput, Toggle, Button, Timer, VoicePromptButton, TabGroup(tabs:[{id,title,icon?,content}],active_tab_id?), Slider(label,field,min,max,step,value,unit?,action_id?), ProgressBar(label,value_key,goal,unit?,accent_hex?), BarChart(title,collection,x_field,y_field,max_bars), Checklist(title,collection,label_field,checked_field,toggle_action_id,add_action_id?), NumberInput(label,field,placeholder?,min?,max?,step?,unit?), SegmentedControl(label,field,options,selected?,action_id?), DatePicker(label,field,include_time), SearchBar(placeholder,target_collection,filter_fields).

Allowed SwlAction `type` values (9 local-only):
AppendRecord(id,collection,fields), UpdateRecord(id,collection,key_field,fields), DeleteRecord(id,collection,key_field), ToggleRecordField(id,collection,key_field,field), IncrementField(id,collection,key_field,field,delta), SetStateValue(id,key,value_field), ComputeSummary(id,source_collection,target_metric,operation), SpeakText(id,template), ExportLocalFile(id,collection,format).

SummaryOp: count|sum|average|min|max|latest|streak|{\"percent_of_goal\":{\"goal\":N}}.
SwlTrigger: VoicePhrase(phrase,action_id), ButtonTap(button_id,action_id), DailyReminder(hour,minute,label,action_id).
Always include GuardrailCheck ForbidNetworkEgress and RequireLocalStorageOnly.";

/// Typed errors returned by the Dual-Tier Voice Orchestrator.
#[derive(Debug, Error)]
pub enum VoiceRouterError {
    /// FunctionGemma tool-call JSON was malformed or named an unregistered tool.
    #[error("invalid FunctionGemma tool call: {0}")]
    InvalidToolCall(String),
    /// Builder JSON failed parsing or declarative schema/security validation.
    #[error("invalid Micro-App builder output: {0}")]
    InvalidBuilderOutput(String),
    /// Declarative bundle failed schema or Air-Gap guardrails.
    #[error("micro-app validation failed: {0}")]
    MicroApp(#[from] MicroAppError),
    /// Vault persistence or rollback error.
    #[error("vault operation failed: {0}")]
    Vault(#[from] VaultError),
}

/// The 7 registered FunctionGemma 270M IT mobile router tool names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MobileToolName {
    /// Create a brand-new declarative Micro-App from voice/text intent.
    CreateMicroApp,
    /// Edit an existing installed Micro-App with automatic pre-mutation snapshot.
    EditMicroApp,
    /// Execute a declared local SWL action on an existing Micro-App.
    RunMicroAppAction,
    /// Roll back a Micro-App to its previous or target snapshot version.
    RollbackMicroApp,
    /// Inspect the Sovereign Air-Gap Privacy Ledger.
    CheckPrivacyLedger,
    /// Switch active mobile inference tier (Tier 1 270M / Tier 2 1.7B / SLQ).
    SwitchModelTier,
    /// Configure or verify private LAN pairing to a user-owned desktop node.
    PairLanNode,
}

impl MobileToolName {
    /// Return the canonical wire name declared to FunctionGemma (`tool_choice = "required"`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CreateMicroApp => "create_micro_app",
            Self::EditMicroApp => "edit_micro_app",
            Self::RunMicroAppAction => "run_micro_app_action",
            Self::RollbackMicroApp => "rollback_micro_app",
            Self::CheckPrivacyLedger => "check_privacy_ledger",
            Self::SwitchModelTier => "switch_model_tier",
            Self::PairLanNode => "pair_lan_node",
        }
    }

    /// Parse a canonical wire tool name.
    pub fn from_tool_str(name: &str) -> Option<Self> {
        match name.trim() {
            "create_micro_app" => Some(Self::CreateMicroApp),
            "edit_micro_app" => Some(Self::EditMicroApp),
            "run_micro_app_action" => Some(Self::RunMicroAppAction),
            "rollback_micro_app" => Some(Self::RollbackMicroApp),
            "check_privacy_ledger" => Some(Self::CheckPrivacyLedger),
            "switch_model_tier" => Some(Self::SwitchModelTier),
            "pair_lan_node" => Some(Self::PairLanNode),
            _ => None,
        }
    }
}

/// Cached OpenAI-compatible FunctionGemma 270M IT tool declarations (`tool_choice = "required"`).
pub static FUNCTIONGEMMA_MOBILE_TOOLS: Lazy<Vec<Value>> = Lazy::new(|| {
    vec![
        tool_decl(
            "create_micro_app",
            "Create or become a brand-new standalone tracker, timer, budget, or journal app when no existing app is being modified.",
            json!({
                "type": "object",
                "properties": {
                    "prompt": { "type": "string", "description": "Full user request describing the app to build" },
                    "suggested_id": { "type": "string", "description": "Short lowercase slug like migraine_tracker" }
                },
                "required": ["prompt"]
            }),
        ),
        tool_decl(
            "edit_micro_app",
            "Edit or update the active installed app: add a medication checklist, widget, slider, chart, timer, reminder, or switch the theme color.",
            json!({
                "type": "object",
                "properties": {
                    "app_id": { "type": "string", "description": "Existing app ID to edit" },
                    "instruction": { "type": "string", "description": "Requested edit or theme change" }
                },
                "required": ["app_id", "instruction"]
            }),
        ),
        tool_decl(
            "run_micro_app_action",
            "Log or record a new entry, compute summary metrics, or export CSV/JSON inside an existing app.",
            json!({
                "type": "object",
                "properties": {
                    "app_id": { "type": "string", "description": "Existing app ID" },
                    "action_id": { "type": "string", "description": "Action name such as append_entry or export_local_csv" },
                    "payload": { "type": "object", "description": "Entry fields and values" }
                },
                "required": ["app_id", "action_id"]
            }),
        ),
        tool_decl(
            "rollback_micro_app",
            "Undo, revert, or roll back an installed app to a previous saved snapshot version.",
            json!({
                "type": "object",
                "properties": {
                    "app_id": { "type": "string", "description": "App ID to roll back" },
                    "target_version": { "type": "integer", "minimum": 1, "description": "Optional snapshot version number" }
                },
                "required": ["app_id"]
            }),
        ),
        tool_decl(
            "check_privacy_ledger",
            "Show privacy ledger, air-gap status, cloud_bytes_sent count, egress blocks, and SHA-256 verified models.",
            json!({
                "type": "object",
                "properties": {}
            }),
        ),
        tool_decl(
            "switch_model_tier",
            "Switch the local AI model size or tier (270M router only, 1.7B builder, or SLQ).",
            json!({
                "type": "object",
                "properties": {
                    "tier": {
                        "type": "string",
                        "enum": ["tier1_router_only", "tier2_builder_1gb", "tier2_builder_slq", "paired_lan_offload"]
                    }
                },
                "required": ["tier"]
            }),
        ),
        tool_decl(
            "pair_lan_node",
            "Connect or pair a local desktop computer over LAN or Tailscale when the user specifies a desktop URL.",
            json!({
                "type": "object",
                "properties": {
                    "endpoint_url": { "type": "string", "description": "Explicit http/https LAN or .ts.net URL from the user" }
                },
                "required": ["endpoint_url"]
            }),
        ),
    ]
});

fn tool_decl(name: &str, description: &str, parameters: Value) -> Value {
    json!({
        "type": "function",
        "function": {
            "name": name,
            "description": description,
            "parameters": parameters
        }
    })
}

/// Build the OpenAI-compatible FunctionGemma 270M IT request payload with
/// `tool_choice = "required"` and the 7 mobile tool declarations.
pub fn functiongemma_tool_request_payload(transcript: &str, existing_app_ids: &[String]) -> Value {
    let installed = if existing_app_ids.is_empty() {
        "none".to_string()
    } else {
        existing_app_ids.join(", ")
    };
    json!({
        "model": TIER1_ROUTER_MODEL_ID,
        "temperature": 0.0,
        "tool_choice": "required",
        "tools": *FUNCTIONGEMMA_MOBILE_TOOLS,
        "messages": [
            {
                "role": "system",
                "content": format!(
                    "Route the user voice command to exactly one mobile tool. Installed Micro-Apps: {installed}."
                )
            },
            {
                "role": "user",
                "content": transcript.trim()
            }
        ]
    })
}

/// Result of routing a user's voice transcript through Tier 1 (FunctionGemma or offline fallback).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoutedVoiceCommand {
    /// Selected mobile tool.
    pub tool: MobileToolName,
    /// Structured JSON object arguments for the selected tool.
    pub arguments: Value,
    /// Router identifier (`functiongemma-270m-it` or `deterministic-local-router`).
    pub routed_by: String,
    /// Confidence score in `0.0..=1.0`.
    pub confidence: f32,
    /// Original user transcript.
    pub transcript: String,
}

/// Parse a live FunctionGemma 270M IT tool-call response into a validated [`RoutedVoiceCommand`].
///
/// Accepts:
/// 1. Native FunctionGemma syntax:
///    `<start_function_call>call:name{key:<escape>val<escape>,num:42}<end_function_call>`
///    (handling both `<escape>...<escape>` and `<escape>...</escape>`, bare values,
///    JSON strings, nested objects/arrays, or unprimed `call:name{...}`).
/// 2. OpenAI chat-completion JSON:
///    `{"tool_calls":[{"function":{"name":..,"arguments":..}}]}`.
/// 3. Direct JSON objects: `{"function":{"name":..,"arguments":..}}` or
///    `{"name":..,"arguments":..}`.
pub fn parse_functiongemma_tool_call(
    raw_output: &str,
    transcript: &str,
) -> Result<RoutedVoiceCommand, VoiceRouterError> {
    let cleaned = strip_code_fences(raw_output);

    if let Some(parsed) = try_parse_functiongemma_native_call(cleaned, transcript)? {
        return Ok(parsed);
    }

    let json_slice = extract_first_json_object(cleaned).unwrap_or(cleaned);
    let root: Value = serde_json::from_str(json_slice)
        .map_err(|e| VoiceRouterError::InvalidToolCall(format!("invalid JSON: {e}")))?;

    let func_obj = if let Some(calls) = root.get("tool_calls").and_then(Value::as_array) {
        let first = calls.first().ok_or_else(|| {
            VoiceRouterError::InvalidToolCall("empty tool_calls array".to_string())
        })?;
        first.get("function").ok_or_else(|| {
            VoiceRouterError::InvalidToolCall("missing function object".to_string())
        })?
    } else if let Some(func) = root.get("function") {
        func
    } else {
        &root
    };

    let name = func_obj
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| VoiceRouterError::InvalidToolCall("missing tool name".to_string()))?;
    let tool = MobileToolName::from_tool_str(name).ok_or_else(|| {
        VoiceRouterError::InvalidToolCall(format!("unregistered mobile tool '{name}'"))
    })?;

    let args = match func_obj.get("arguments") {
        Some(Value::Object(map)) => Value::Object(map.clone()),
        Some(Value::String(s)) => {
            let parsed: Value = serde_json::from_str(s).map_err(|e| {
                VoiceRouterError::InvalidToolCall(format!("invalid JSON arguments string: {e}"))
            })?;
            if !parsed.is_object() {
                return Err(VoiceRouterError::InvalidToolCall(
                    "arguments must decode to a JSON object".to_string(),
                ));
            }
            parsed
        }
        None => json!({}),
        Some(_) => {
            return Err(VoiceRouterError::InvalidToolCall(
                "arguments must be a JSON object or JSON-encoded object string".to_string(),
            ));
        }
    };

    Ok(RoutedVoiceCommand {
        tool,
        arguments: args,
        routed_by: TIER1_ROUTER_MODEL_ID.to_string(),
        confidence: 0.96,
        transcript: transcript.to_string(),
    })
}

fn try_parse_functiongemma_native_call(
    raw: &str,
    transcript: &str,
) -> Result<Option<RoutedVoiceCommand>, VoiceRouterError> {
    const START_TAG: &str = "<start_function_call>";
    const END_TAG: &str = "<end_function_call>";

    let call_start = if let Some(idx) = raw.find(START_TAG) {
        let after = &raw[idx + START_TAG.len()..];
        let trimmed = after.trim_start();
        let Some(rest) = trimmed.strip_prefix("call:") else {
            return Err(VoiceRouterError::InvalidToolCall(
                "missing 'call:' after <start_function_call>".to_string(),
            ));
        };
        rest
    } else if let Some(idx) = raw.find("call:") {
        &raw[idx + "call:".len()..]
    } else {
        return Ok(None);
    };

    let name_len = call_start
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        .count();
    let name = &call_start[..name_len];
    if name.is_empty() {
        return Err(VoiceRouterError::InvalidToolCall(
            "empty function name after 'call:'".to_string(),
        ));
    }
    let tool = MobileToolName::from_tool_str(name).ok_or_else(|| {
        VoiceRouterError::InvalidToolCall(format!("unregistered mobile tool '{name}'"))
    })?;

    let after_name = call_start[name_len..].trim_start();
    let body_slice = if let Some(end_idx) = after_name.find(END_TAG) {
        after_name[..end_idx].trim()
    } else {
        after_name.trim()
    };

    let args = if body_slice.is_empty() || body_slice == "{}" {
        json!({})
    } else if let Some((inner, _)) = extract_fg_braced_body(body_slice) {
        let json_str = translate_fg_object_to_json(inner)?;
        let val: Value = serde_json::from_str(&json_str).map_err(|e| {
            VoiceRouterError::InvalidToolCall(format!(
                "failed to decode FunctionGemma args JSON '{json_str}': {e}"
            ))
        })?;
        if !val.is_object() {
            return Err(VoiceRouterError::InvalidToolCall(
                "FunctionGemma call arguments must be a JSON object".to_string(),
            ));
        }
        val
    } else {
        return Err(VoiceRouterError::InvalidToolCall(
            "missing balanced '{...}' argument body in FunctionGemma call".to_string(),
        ));
    };

    Ok(Some(RoutedVoiceCommand {
        tool,
        arguments: args,
        routed_by: TIER1_ROUTER_MODEL_ID.to_string(),
        confidence: 0.97,
        transcript: transcript.to_string(),
    }))
}

fn find_fg_escape_close(s: &str) -> Option<(usize, usize)> {
    const ESC_OPEN: &str = "<escape>";
    const ESC_CLOSE_XML: &str = "</escape>";
    match (s.find(ESC_OPEN), s.find(ESC_CLOSE_XML)) {
        (Some(a), Some(b)) if b < a => Some((b, ESC_CLOSE_XML.len())),
        (Some(a), _) => Some((a, ESC_OPEN.len())),
        (None, Some(b)) => Some((b, ESC_CLOSE_XML.len())),
        (None, None) => None,
    }
}

fn extract_fg_braced_body(s: &str) -> Option<(&str, usize)> {
    const ESC_OPEN: &str = "<escape>";
    if !s.starts_with('{') {
        return None;
    }
    let bytes = s.as_bytes();
    let mut depth = 0usize;
    let mut in_json_str = false;
    let mut i = 0usize;
    while i < bytes.len() {
        if in_json_str {
            if bytes[i] == b'\\' {
                i = (i + 2).min(bytes.len());
                continue;
            }
            if bytes[i] == b'"' {
                in_json_str = false;
            }
            i += 1;
            continue;
        }
        if s[i..].starts_with(ESC_OPEN) {
            let after_open = i + ESC_OPEN.len();
            let (rel_end, close_len) = find_fg_escape_close(&s[after_open..])?;
            i = after_open + rel_end + close_len;
            continue;
        }
        match bytes[i] {
            b'"' => in_json_str = true,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some((&s[1..i], i + 1));
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn translate_fg_object_to_json(body: &str) -> Result<String, VoiceRouterError> {
    const ESC_OPEN: &str = "<escape>";
    #[derive(Clone, Copy)]
    enum ObjState {
        KeyOrEnd,
        Colon,
        Value,
        CommaOrEnd,
    }
    #[derive(Clone, Copy)]
    enum ArrState {
        ValueOrEnd,
        CommaOrEnd,
    }
    #[derive(Clone, Copy)]
    enum Container {
        Obj(ObjState),
        Arr(ArrState),
    }

    fn finish_val(stack: &mut [Container]) {
        if let Some(last) = stack.last_mut() {
            match last {
                Container::Obj(s) => *s = ObjState::CommaOrEnd,
                Container::Arr(s) => *s = ArrState::CommaOrEnd,
            }
        }
    }

    let trimmed = body.trim();
    if trimmed.is_empty() {
        return Ok("{}".to_string());
    }
    let bytes = trimmed.as_bytes();
    let mut out = String::with_capacity(trimmed.len() + 16);
    out.push('{');
    let mut stack = vec![Container::Obj(ObjState::KeyOrEnd)];
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let Some(&top) = stack.last() else {
            return Err(VoiceRouterError::InvalidToolCall(
                "unexpected trailing tokens in FunctionGemma arguments".to_string(),
            ));
        };
        match top {
            Container::Obj(ObjState::KeyOrEnd) => {
                if bytes[i] == b'}' && stack.len() > 1 {
                    out.push('}');
                    stack.pop();
                    finish_val(&mut stack);
                    i += 1;
                } else if trimmed[i..].starts_with(ESC_OPEN) {
                    let start = i + ESC_OPEN.len();
                    let Some((rel, clen)) = find_fg_escape_close(&trimmed[start..]) else {
                        return Err(VoiceRouterError::InvalidToolCall(
                            "unclosed <escape> in FunctionGemma key".to_string(),
                        ));
                    };
                    let key = &trimmed[start..start + rel];
                    out.push_str(
                        &serde_json::to_string(key)
                            .map_err(|e| VoiceRouterError::InvalidToolCall(e.to_string()))?,
                    );
                    i = start + rel + clen;
                    if let Some(Container::Obj(s)) = stack.last_mut() {
                        *s = ObjState::Colon;
                    }
                } else if bytes[i] == b'"' {
                    i = copy_json_str(trimmed, i, &mut out)?;
                    if let Some(Container::Obj(s)) = stack.last_mut() {
                        *s = ObjState::Colon;
                    }
                } else {
                    let start = i;
                    while i < bytes.len()
                        && (bytes[i].is_ascii_alphanumeric()
                            || matches!(bytes[i], b'_' | b'-' | b'.'))
                    {
                        i += 1;
                    }
                    let key = &trimmed[start..i];
                    if key.is_empty() {
                        return Err(VoiceRouterError::InvalidToolCall(
                            "expected key in FunctionGemma arguments".to_string(),
                        ));
                    }
                    out.push_str(
                        &serde_json::to_string(key)
                            .map_err(|e| VoiceRouterError::InvalidToolCall(e.to_string()))?,
                    );
                    if let Some(Container::Obj(s)) = stack.last_mut() {
                        *s = ObjState::Colon;
                    }
                }
            }
            Container::Obj(ObjState::Colon) => {
                if bytes[i] != b':' {
                    return Err(VoiceRouterError::InvalidToolCall(
                        "expected ':' after key in FunctionGemma arguments".to_string(),
                    ));
                }
                out.push(':');
                i += 1;
                if let Some(Container::Obj(s)) = stack.last_mut() {
                    *s = ObjState::Value;
                }
            }
            Container::Obj(ObjState::CommaOrEnd) => {
                if bytes[i] == b',' {
                    i += 1;
                    let rem = trimmed[i..].trim_start();
                    if !rem.is_empty() && !rem.starts_with('}') {
                        out.push(',');
                        if let Some(Container::Obj(s)) = stack.last_mut() {
                            *s = ObjState::KeyOrEnd;
                        }
                    }
                } else if bytes[i] == b'}' && stack.len() > 1 {
                    out.push('}');
                    stack.pop();
                    finish_val(&mut stack);
                    i += 1;
                } else {
                    return Err(VoiceRouterError::InvalidToolCall(
                        "expected ',' or '}' in FunctionGemma arguments".to_string(),
                    ));
                }
            }
            Container::Arr(ArrState::CommaOrEnd) => {
                if bytes[i] == b',' {
                    i += 1;
                    let rem = trimmed[i..].trim_start();
                    if !rem.starts_with(']') {
                        out.push(',');
                        if let Some(Container::Arr(s)) = stack.last_mut() {
                            *s = ArrState::ValueOrEnd;
                        }
                    }
                } else if bytes[i] == b']' {
                    out.push(']');
                    stack.pop();
                    finish_val(&mut stack);
                    i += 1;
                } else {
                    return Err(VoiceRouterError::InvalidToolCall(
                        "expected ',' or ']' in FunctionGemma array".to_string(),
                    ));
                }
            }
            Container::Obj(ObjState::Value) | Container::Arr(ArrState::ValueOrEnd) => {
                let in_arr = matches!(top, Container::Arr(_));
                if in_arr && bytes[i] == b']' {
                    out.push(']');
                    stack.pop();
                    finish_val(&mut stack);
                    i += 1;
                } else if trimmed[i..].starts_with(ESC_OPEN) {
                    let start = i + ESC_OPEN.len();
                    let Some((rel, clen)) = find_fg_escape_close(&trimmed[start..]) else {
                        return Err(VoiceRouterError::InvalidToolCall(
                            "unclosed <escape> in FunctionGemma value".to_string(),
                        ));
                    };
                    let val = &trimmed[start..start + rel];
                    out.push_str(
                        &serde_json::to_string(val)
                            .map_err(|e| VoiceRouterError::InvalidToolCall(e.to_string()))?,
                    );
                    i = start + rel + clen;
                    finish_val(&mut stack);
                } else if bytes[i] == b'"' {
                    i = copy_json_str(trimmed, i, &mut out)?;
                    finish_val(&mut stack);
                } else if bytes[i] == b'{' {
                    out.push('{');
                    stack.push(Container::Obj(ObjState::KeyOrEnd));
                    i += 1;
                } else if bytes[i] == b'[' {
                    out.push('[');
                    stack.push(Container::Arr(ArrState::ValueOrEnd));
                    i += 1;
                } else {
                    let start = i;
                    while i < bytes.len() {
                        let b = bytes[i];
                        if b == b',' || b == b'}' || (in_arr && b == b']') {
                            break;
                        }
                        i += 1;
                    }
                    let token = trimmed[start..i].trim();
                    if token == "true"
                        || token == "false"
                        || token == "null"
                        || token.parse::<i64>().is_ok()
                        || token.parse::<f64>().is_ok()
                    {
                        out.push_str(token);
                    } else {
                        out.push_str(
                            &serde_json::to_string(token)
                                .map_err(|e| VoiceRouterError::InvalidToolCall(e.to_string()))?,
                        );
                    }
                    finish_val(&mut stack);
                }
            }
        }
    }

    if stack.len() != 1 || matches!(stack[0], Container::Obj(ObjState::Colon | ObjState::Value)) {
        return Err(VoiceRouterError::InvalidToolCall(
            "incomplete FunctionGemma argument object".to_string(),
        ));
    }
    out.push('}');
    Ok(out)
}

fn copy_json_str(s: &str, start: usize, out: &mut String) -> Result<usize, VoiceRouterError> {
    let bytes = s.as_bytes();
    let mut i = start + 1;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i = (i + 2).min(bytes.len());
            continue;
        }
        if bytes[i] == b'"' {
            out.push_str(&s[start..=i]);
            return Ok(i + 1);
        }
        i += 1;
    }
    Err(VoiceRouterError::InvalidToolCall(
        "unclosed JSON string in FunctionGemma arguments".to_string(),
    ))
}

/// Deterministic offline Tier 1 voice intent router (zero network, sub-millisecond).
pub fn route_voice_intent_deterministic(
    transcript: &str,
    existing_app_ids: &[String],
) -> RoutedVoiceCommand {
    route_voice_intent_deterministic_with_active(transcript, None, existing_app_ids)
}

/// Deterministic offline Tier 1 voice intent router aware of an optional currently open `active_app_id`.
pub fn route_voice_intent_deterministic_with_active(
    transcript: &str,
    active_app_id: Option<&str>,
    existing_app_ids: &[String],
) -> RoutedVoiceCommand {
    let trimmed = transcript.trim();
    let lower = trimmed.to_ascii_lowercase();
    let matched_app = find_mentioned_app_id(&lower, existing_app_ids);
    let context_app = matched_app
        .clone()
        .or_else(|| active_app_id.map(str::to_string));

    // 1. Rollback / undo / revert / restore
    if contains_any(
        &lower,
        &[
            "rollback",
            "roll back",
            "revert",
            "undo",
            "restore version",
            "previous version",
        ],
    ) {
        let app_id = context_app
            .or_else(|| existing_app_ids.first().cloned())
            .unwrap_or_else(|| slugify_app_id(trimmed));
        let mut args = serde_json::Map::new();
        args.insert("app_id".to_string(), Value::String(app_id));
        if let Some(ver) = extract_version_number(&lower) {
            args.insert("target_version".to_string(), Value::from(ver));
        }
        return RoutedVoiceCommand {
            tool: MobileToolName::RollbackMicroApp,
            arguments: Value::Object(args),
            routed_by: "deterministic-local-router".to_string(),
            confidence: 0.94,
            transcript: trimmed.to_string(),
        };
    }

    // 2. Privacy ledger / air-gap verification
    if contains_any(
        &lower,
        &[
            "privacy ledger",
            "air-gap",
            "airgap",
            "cloud bytes",
            "egress",
            "verify models",
            "privacy status",
            "am i offline",
        ],
    ) {
        return RoutedVoiceCommand {
            tool: MobileToolName::CheckPrivacyLedger,
            arguments: json!({}),
            routed_by: "deterministic-local-router".to_string(),
            confidence: 0.95,
            transcript: trimmed.to_string(),
        };
    }

    // 3. Private LAN pairing
    if contains_any(
        &lower,
        &[
            "pair lan",
            "pair desktop",
            "pair node",
            "tailscale",
            ".ts.net",
            "private lan",
            "connect to my mac",
            "connect to my pc",
        ],
    ) {
        let endpoint = extract_first_url(trimmed).unwrap_or_default();
        return RoutedVoiceCommand {
            tool: MobileToolName::PairLanNode,
            arguments: json!({ "endpoint_url": endpoint }),
            routed_by: "deterministic-local-router".to_string(),
            confidence: 0.91,
            transcript: trimmed.to_string(),
        };
    }

    // 4. Switch model tier
    if contains_any(
        &lower,
        &[
            "switch model",
            "switch tier",
            "use 270m",
            "use functiongemma",
            "use lfm3",
            "use 1.7b",
            "slq",
            "router only",
        ],
    ) {
        let tier = if contains_any(&lower, &["270m", "router only", "functiongemma", "lite"]) {
            "tier1_router_only"
        } else if contains_any(&lower, &["slq", "q6_k", "1.6", "high precision"]) {
            "tier2_builder_slq"
        } else if contains_any(&lower, &["lan", "offload"]) {
            "paired_lan_offload"
        } else {
            "tier2_builder_1gb"
        };
        return RoutedVoiceCommand {
            tool: MobileToolName::SwitchModelTier,
            arguments: json!({ "tier": tier }),
            routed_by: "deterministic-local-router".to_string(),
            confidence: 0.92,
            transcript: trimmed.to_string(),
        };
    }

    // 5. Explicit create intent ("become a ...", "build me ...", "create a ...")
    let has_explicit_create = contains_any(
        &lower,
        &[
            "become a ",
            "become an ",
            "build me ",
            "create a ",
            "create an ",
            "make me a ",
            "make a new ",
            "turn into a ",
        ],
    );

    // 6. Edit existing Micro-App
    let has_edit_verb = contains_any(
        &lower,
        &[
            "edit ",
            "update ",
            "modify ",
            "add a ",
            "add chart",
            "add timer",
            "add reminder",
            "add field",
            "add checklist",
            "add slider",
            "add progress",
            "add tab",
            "add search",
            "switch the theme",
            "switch theme",
            "change the",
            "change theme",
            "change color",
            "rename ",
        ],
    );
    if !has_explicit_create
        && has_edit_verb
        && (context_app.is_some() || !existing_app_ids.is_empty())
    {
        let app_id = context_app
            .or_else(|| existing_app_ids.first().cloned())
            .unwrap_or_else(|| slugify_app_id(trimmed));
        return RoutedVoiceCommand {
            tool: MobileToolName::EditMicroApp,
            arguments: json!({
                "app_id": app_id,
                "instruction": trimmed
            }),
            routed_by: "deterministic-local-router".to_string(),
            confidence: 0.90,
            transcript: trimmed.to_string(),
        };
    }

    // 7. Run an action on an existing Micro-App (log entry / export / summary / toggle / delete)
    let has_run_verb = contains_any(
        &lower,
        &[
            "log ",
            "record ",
            "export ",
            "summarize ",
            "summary ",
            "compute ",
            "run action",
            "toggle ",
            "check off ",
            "delete ",
            "remove entry",
        ],
    );
    if !has_explicit_create && has_run_verb && context_app.is_some() {
        let app_id = context_app.unwrap_or_default();
        let action_id = if lower.contains("export") {
            "export_local_csv"
        } else if contains_any(&lower, &["summary", "summarize", "compute"]) {
            "compute_summary"
        } else if contains_any(&lower, &["toggle", "check off"]) {
            "toggle_item"
        } else if contains_any(&lower, &["delete", "remove entry"]) {
            "delete_entry"
        } else {
            "append_entry"
        };
        let mut payload = serde_json::Map::new();
        payload.insert("note".to_string(), Value::String(trimmed.to_string()));
        if let Some(num) = extract_first_number(&lower) {
            payload.insert("severity".to_string(), Value::from(num));
            payload.insert("value".to_string(), Value::from(num));
            payload.insert("amount".to_string(), Value::from(num));
        }
        return RoutedVoiceCommand {
            tool: MobileToolName::RunMicroAppAction,
            arguments: json!({
                "app_id": app_id,
                "action_id": action_id,
                "payload": Value::Object(payload)
            }),
            routed_by: "deterministic-local-router".to_string(),
            confidence: 0.88,
            transcript: trimmed.to_string(),
        };
    }

    // 8. Default: Create a new Micro-App
    let suggested_id = slugify_app_id(trimmed);
    RoutedVoiceCommand {
        tool: MobileToolName::CreateMicroApp,
        arguments: json!({
            "prompt": trimmed,
            "suggested_id": suggested_id
        }),
        routed_by: "deterministic-local-router".to_string(),
        confidence: 0.93,
        transcript: trimmed.to_string(),
    }
}

/// Extract the first balanced JSON object `{...}` from arbitrary LLM output text
/// (tolerant of `<think>...</think>` reasoning blocks, stray leading/trailing prose,
/// and markdown ```json fences).
///
/// If an unclosed `<think>` block is still streaming, searches ONLY text before `<think>`
/// (returning `None` if no complete JSON object precedes it) so streaming stops never
/// trigger prematurely on braces inside reasoning traces.
pub fn extract_first_json_object(raw: &str) -> Option<&str> {
    let search_region = strip_leading_think_blocks(raw);
    let cleaned = strip_code_fences(search_region);
    let start = cleaned.find('{')?;
    let bytes = cleaned.as_bytes();
    let mut depth = 0usize;
    let mut in_string = false;
    let mut i = start;
    while i < bytes.len() {
        if in_string {
            if bytes[i] == b'\\' {
                i = (i + 2).min(bytes.len());
                continue;
            }
            if bytes[i] == b'"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        match bytes[i] {
            b'"' => in_string = true,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&cleaned[start..=i]);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn strip_leading_think_blocks(raw: &str) -> &str {
    let mut rest = raw.trim_start();
    loop {
        if let Some(after_open) = rest.strip_prefix("<think>") {
            if let Some(close_idx) = after_open.find("</think>") {
                rest = after_open[close_idx + "</think>".len()..].trim_start();
                continue;
            }
            // Still inside an unclosed `<think>` block: never extract JSON from thinking prose.
            return "";
        }
        // Also handle stray leading text before `</think>` when prompt ended with `<think>`.
        if let Some(close_idx) = rest.find("</think>") {
            let before = &rest[..close_idx];
            if !before.trim_start().starts_with('{') {
                rest = rest[close_idx + "</think>".len()..].trim_start();
                continue;
            }
        }
        break;
    }
    rest
}

/// Conservative upper-bound prompt token estimator for compact mobile prompts.
///
/// Follows Selfware's `AGENTS.md` Rule 4 principle of never undercounting structured
/// or code-shaped prompts: takes the maximum of a punctuation-aware word/subword count
/// and a `chars / 3.5` byte/char ratio, plus a 10% calibration margin for JSON/schema text.
pub fn estimate_prompt_tokens(text: &str) -> usize {
    if text.is_empty() {
        return 0;
    }
    let char_based = ((text.chars().count() as f64) / 3.5).ceil() as usize;
    let mut subword_pieces = 0usize;
    let mut in_word = false;
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            if !in_word {
                subword_pieces += 1;
                in_word = true;
            }
        } else {
            in_word = false;
            if !ch.is_whitespace() {
                subword_pieces += 1;
            }
        }
    }
    let word_based = ((subword_pieces as f64) * 1.15).ceil() as usize;
    let raw = char_based.max(word_based);
    // Apply 10% structured-schema safety margin matching Selfware's measured calibration.
    ((raw as f64) * 1.10).ceil() as usize
}

/// Parse and strictly validate live GGUF neural JSON emitted by LFM3-1.7B GSQ-RCO.
///
/// Tolerant of stray leading/trailing prose or markdown ```json fences via balanced-brace
/// JSON object extraction before strict schema & Air-Gap validation.
pub fn parse_and_validate_builder_output(
    raw_json: &str,
    privacy_mode: PrivacyMode,
) -> Result<MicroAppBundle, VoiceRouterError> {
    let extracted =
        extract_first_json_object(raw_json).unwrap_or_else(|| strip_code_fences(raw_json));
    let bundle: MicroAppBundle = serde_json::from_str(extracted)
        .map_err(|e| VoiceRouterError::InvalidBuilderOutput(format!("JSON decode failed: {e}")))?;
    validate_micro_app_bundle(&bundle, privacy_mode)?;
    Ok(bundle)
}

/// Synthesize a complete, schema-verified starter or edited [`MicroAppBundle`]
/// deterministically from a user voice prompt (zero network required).
pub fn synthesize_micro_app(
    prompt: &str,
    existing: Option<&MicroAppBundle>,
    model_id: &str,
) -> MicroAppBundle {
    let trimmed = prompt.trim();
    let lower = trimmed.to_ascii_lowercase();

    if let Some(prev) = existing {
        return synthesize_micro_app_edit(prev, trimmed, &lower, model_id);
    }

    if contains_any(
        &lower,
        &[
            "symptom",
            "medication",
            "medicine",
            "dose",
            "health",
            "pill",
            "migraine",
            "headache",
        ],
    ) {
        return build_symptom_medication_tracker(trimmed, &lower, model_id);
    }

    if contains_any(
        &lower,
        &[
            "expense", "budget", "spend", "spending", "receipt", "finance", "money", "split",
        ],
    ) {
        return build_private_expense_log(trimmed, &lower, model_id);
    }

    if contains_any(
        &lower,
        &[
            "fasting",
            "fast ",
            "pomodoro",
            "focus timer",
            "interval timer",
        ],
    ) {
        return build_timer_coach(trimmed, &lower, model_id);
    }

    if contains_any(
        &lower,
        &["habit", "checklist", "todo", "to-do", "routine", "streak"],
    ) {
        return build_habit_checklist_coach(trimmed, &lower, model_id);
    }

    if contains_any(
        &lower,
        &[
            "workout", "fitness", "macro", "protein", "calorie", "gym", "lift", "running",
        ],
    ) {
        return build_workout_macro_tracker(trimmed, &lower, model_id);
    }

    if contains_any(
        &lower,
        &[
            "journal",
            "diary",
            "flashcard",
            "study",
            "mood",
            "gratitude",
        ],
    ) {
        return build_journal_flashcards(trimmed, &lower, model_id);
    }

    build_general_personal_tracker(trimmed, &lower, model_id)
}

/// End-to-end Micro-App build/edit orchestration with optional token streaming,
/// schema & Air-Gap verification, and atomic vault persistence (preserving immutable
/// pre-mutation snapshots on edits).
pub fn build_or_edit_with_rollback(
    vault: &EncryptedVault,
    privacy_mode: PrivacyMode,
    prompt: &str,
    target_app_id: Option<&str>,
    neural_json_override: Option<&str>,
    mut on_token: Option<&mut dyn FnMut(&str)>,
) -> Result<MicroAppBundle, VoiceRouterError> {
    let existing = match target_app_id {
        Some(id) if !id.trim().is_empty() => {
            validate_app_id(id.trim())?;
            Some(vault.load_bundle(id.trim())?)
        }
        _ => None,
    };

    if let Some(cb) = on_token.as_deref_mut() {
        cb("{\"status\":\"synthesizing\"}\n");
    }

    let mut bundle = match neural_json_override {
        Some(raw) if !raw.trim().is_empty() => {
            parse_and_validate_builder_output(raw, privacy_mode)?
        }
        _ => synthesize_micro_app(prompt, existing.as_ref(), TIER2_BUILDER_MODEL_ID),
    };

    if let Some(prev) = &existing {
        bundle.id = prev.id.clone();
        bundle.version = prev.version.saturating_add(1);
    } else if bundle.version == 0 {
        bundle.version = 1;
    }

    // Validate BEFORE persisting so invalid or unsafe bundles never touch the vault.
    validate_micro_app_bundle(&bundle, privacy_mode)?;

    if let Some(cb) = on_token {
        if let Ok(serialized) = serde_json::to_string(&bundle) {
            // Stream compact UTF-8 chunks so native UI previews animate smoothly at 120 Hz.
            const CHUNK_CHARS: usize = 96;
            let mut chunk = String::with_capacity(CHUNK_CHARS);
            for ch in serialized.chars() {
                chunk.push(ch);
                if chunk.len() >= CHUNK_CHARS {
                    cb(&chunk);
                    chunk.clear();
                }
            }
            if !chunk.is_empty() {
                cb(&chunk);
            }
        }
    }

    vault.save_bundle(&bundle, privacy_mode)?;
    Ok(bundle)
}

/// Target mobile platform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MobilePlatform {
    /// Apple iOS (iPhone / iPad).
    Ios,
    /// Android (ARM64 / Vulkan).
    Android,
    /// macOS host or iOS Simulator.
    MacOsSimulator,
    /// Linux host or CI runner.
    LinuxHost,
}

/// Hardware execution backend recommended for on-device GGUF inference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputeBackend {
    /// Apple Metal Single-Command-Buffer GPU path.
    MetalSingleCb,
    /// Android Vulkan Compute GPU path.
    VulkanCompute,
    /// ARM64 NEON / dotprod CPU SIMD path.
    CpuArm64Neon,
    /// Portable x86_64/generic CPU SIMD fallback.
    CpuSimdFallback,
}

/// Device thermal posture reported by iOS `ProcessInfo.thermalState` / Android `PowerManager`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThermalState {
    /// Normal operating temperature.
    Nominal,
    /// Slightly elevated temperature; full burst still safe.
    Fair,
    /// Elevated temperature; halve context cap and throttle P-core threads.
    Serious,
    /// Critical thermal pressure; downgrade to Tier 1 router only.
    Critical,
}

/// Recommended Selfware mobile model tier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelTier {
    /// Tier 1 only: FunctionGemma 270M IT (`UD-Q6_K_XL`, 273 MB) + deterministic synthesizer.
    Tier1RouterOnly,
    /// Dual-tier: FunctionGemma 270M IT + LFM3-1.7B GSQ-RCO (`IQ4_XS_RCO`, 954 MB).
    Tier2Builder1Gb,
    /// Flagship dual-tier: FunctionGemma 270M IT + LFM3-1.7B GSQ+SLQ (`Q6_K_SLQ`, 1.59 GB).
    Tier2BuilderSlq1_6Gb,
    /// Optional private LAN offload (only when `AllowPrivateLanPairing` is explicitly enabled).
    PairedLanOffload,
}

/// Hardware and thermal capabilities of a mobile device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MobileDeviceProfile {
    /// Operating system platform.
    pub platform: MobilePlatform,
    /// Total physical RAM in MiB.
    pub total_ram_mb: u64,
    /// Currently available RAM headroom in MiB.
    pub available_ram_mb: u64,
    /// Count of performance (P) CPU cores.
    pub performance_cores: u32,
    /// Count of efficiency (E) CPU cores.
    pub efficiency_cores: u32,
    /// Whether Apple Metal is available.
    pub has_metal: bool,
    /// Whether Android Vulkan Compute is available.
    pub has_vulkan: bool,
    /// Current thermal posture.
    pub thermal_state: ThermalState,
    /// Whether OS low-power / battery-saver mode is active.
    pub low_power_mode: bool,
    /// Active privacy mode governing LAN offload eligibility.
    pub privacy_mode: PrivacyMode,
}

/// Concrete runtime execution plan generated for a [`MobileDeviceProfile`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MobileRuntimePlan {
    /// Tier 1 voice router model identifier.
    pub router_model_id: String,
    /// Tier 1 voice router quantization tag.
    pub router_quant: String,
    /// Tier 1 voice router artifact size in bytes.
    pub router_size_bytes: u64,
    /// Tier 2 Micro-App builder model identifier (if RAM/thermal budget allows).
    pub builder_model_id: Option<String>,
    /// Tier 2 Micro-App builder quantization tag.
    pub builder_quant: Option<String>,
    /// Tier 2 Micro-App builder artifact size in bytes.
    pub builder_size_bytes: Option<u64>,
    /// Recommended model tier.
    pub recommended_tier: ModelTier,
    /// Active KV-cache precision (`RotatedQ4_0` 4-bit KV).
    pub kv_precision: String,
    /// Recommended maximum KV context window in tokens.
    pub max_context_tokens: usize,
    /// Recommended compute backend.
    pub backend: ComputeBackend,
    /// Recommended inference worker thread count (pinned to P-cores).
    pub worker_threads: u32,
    /// Estimated peak resident memory footprint in MiB.
    pub estimated_peak_rss_mb: u64,
    /// Human-readable explanation for diagnostics and device badges.
    pub notes: String,
}

/// Plan optimal mobile model tier, 4-bit `RotatedQ4_0` KV context cap, P-core thread count,
/// and GPU backend for 4 GB / 6 GB / 8 GB / 16 GB phones.
pub fn plan_mobile_runtime(profile: &MobileDeviceProfile) -> MobileRuntimePlan {
    let backend = match profile.platform {
        MobilePlatform::Ios | MobilePlatform::MacOsSimulator if profile.has_metal => {
            ComputeBackend::MetalSingleCb
        }
        MobilePlatform::Android if profile.has_vulkan => ComputeBackend::VulkanCompute,
        MobilePlatform::Ios | MobilePlatform::Android => ComputeBackend::CpuArm64Neon,
        MobilePlatform::MacOsSimulator | MobilePlatform::LinuxHost => {
            if cfg!(target_arch = "aarch64") {
                ComputeBackend::CpuArm64Neon
            } else {
                ComputeBackend::CpuSimdFallback
            }
        }
    };

    let p_cores = profile.performance_cores.max(1);
    let mut worker_threads = if profile.low_power_mode {
        p_cores.min(2)
    } else {
        p_cores.min(8)
    };

    let (mut tier, mut builder_id, mut builder_quant, mut builder_size, mut max_ctx, mut peak_rss) =
        if profile.total_ram_mb <= 4_096 || profile.available_ram_mb < 1_600 {
            (
                ModelTier::Tier1RouterOnly,
                None,
                None,
                None,
                4_096usize,
                476u64,
            )
        } else if profile.total_ram_mb <= 6_144 || profile.available_ram_mb < 2_400 {
            (
                ModelTier::Tier2Builder1Gb,
                Some(TIER2_BUILDER_MODEL_ID.to_string()),
                Some(TIER2_BUILDER_QUANT.to_string()),
                Some(TIER2_BUILDER_SIZE_BYTES),
                8_192usize,
                1_380u64,
            )
        } else if profile.total_ram_mb <= 10_240 {
            (
                ModelTier::Tier2Builder1Gb,
                Some(TIER2_BUILDER_MODEL_ID.to_string()),
                Some(TIER2_BUILDER_QUANT.to_string()),
                Some(TIER2_BUILDER_SIZE_BYTES),
                32_768usize,
                1_680u64,
            )
        } else {
            (
                ModelTier::Tier2BuilderSlq1_6Gb,
                Some(TIER2_SLQ_BUILDER_MODEL_ID.to_string()),
                Some(TIER2_SLQ_BUILDER_QUANT.to_string()),
                Some(TIER2_SLQ_BUILDER_SIZE_BYTES),
                65_536usize,
                2_180u64,
            )
        };

    match profile.thermal_state {
        ThermalState::Nominal | ThermalState::Fair => {}
        ThermalState::Serious => {
            max_ctx = (max_ctx / 2).max(4_096);
            worker_threads = worker_threads.min(2);
        }
        ThermalState::Critical => {
            tier = ModelTier::Tier1RouterOnly;
            builder_id = None;
            builder_quant = None;
            builder_size = None;
            max_ctx = 2_048;
            peak_rss = 476;
            worker_threads = 1;
        }
    }

    let lan_note = if profile.privacy_mode == PrivacyMode::AllowPrivateLanPairing
        && tier == ModelTier::Tier1RouterOnly
    {
        " Optional private LAN offload enabled."
    } else {
        " 100% sovereign on-device execution."
    };

    let notes = format!(
        "tier={tier:?}, backend={backend:?}, kv={MOBILE_KV_PRECISION}, ctx={max_ctx}, p_threads={worker_threads}, thermal={:?}.{lan_note}",
        profile.thermal_state
    );

    MobileRuntimePlan {
        router_model_id: TIER1_ROUTER_MODEL_ID.to_string(),
        router_quant: TIER1_ROUTER_QUANT.to_string(),
        router_size_bytes: TIER1_ROUTER_SIZE_BYTES,
        builder_model_id: builder_id,
        builder_quant,
        builder_size_bytes: builder_size,
        recommended_tier: tier,
        kv_precision: MOBILE_KV_PRECISION.to_string(),
        max_context_tokens: max_ctx,
        backend,
        worker_threads,
        estimated_peak_rss_mb: peak_rss,
        notes,
    }
}

/// Probe current host device CPU/RAM capabilities safely without external crates.
pub fn probe_host_device_profile(privacy_mode: PrivacyMode) -> MobileDeviceProfile {
    let total_cores = std::thread::available_parallelism()
        .map(|n| u32::try_from(n.get()).unwrap_or(u32::MAX))
        .unwrap_or(4)
        .max(1);
    let detected_pcores = u32::try_from(crate::engine::quant_kernels::detect_mobile_pcore_threads(
        crate::engine::hardware_probe::MobileThermalLevel::Nominal,
    ))
    .unwrap_or(total_cores);
    let performance_cores = detected_pcores.clamp(1, total_cores);
    let efficiency_cores = total_cores.saturating_sub(performance_cores);
    let total_ram_mb = detect_total_ram_mb().unwrap_or(8_192);
    // Conservative available RAM estimate (~55% of total physical RAM on mobile sandboxes).
    let available_ram_mb = (total_ram_mb * 55) / 100;

    let (platform, has_metal, has_vulkan) = if cfg!(target_os = "ios") {
        (MobilePlatform::Ios, true, false)
    } else if cfg!(target_os = "android") {
        (MobilePlatform::Android, false, true)
    } else if cfg!(target_os = "macos") {
        (MobilePlatform::MacOsSimulator, true, false)
    } else {
        (MobilePlatform::LinuxHost, false, false)
    };

    MobileDeviceProfile {
        platform,
        total_ram_mb,
        available_ram_mb,
        performance_cores,
        efficiency_cores,
        has_metal,
        has_vulkan,
        thermal_state: ThermalState::Nominal,
        low_power_mode: false,
        privacy_mode,
    }
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn detect_total_ram_mb() -> Option<u64> {
    let mut mem_bytes: u64 = 0;
    let mut size = std::mem::size_of::<u64>();
    let mut mib = [libc::CTL_HW, libc::HW_MEMSIZE];
    // SAFETY: `mib` has 2 valid `c_int` entries and `mem_bytes` matches `size`.
    let rc = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            2,
            (&mut mem_bytes as *mut u64).cast::<libc::c_void>(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc == 0 && mem_bytes > 0 {
        Some(mem_bytes / (1024 * 1024))
    } else {
        None
    }
}

#[cfg(all(unix, not(any(target_os = "macos", target_os = "ios"))))]
fn detect_total_ram_mb() -> Option<u64> {
    // SAFETY: `sysconf` is thread-safe for `_SC_PHYS_PAGES` and `_SC_PAGESIZE`.
    let pages = unsafe { libc::sysconf(libc::_SC_PHYS_PAGES) };
    let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    if pages > 0 && page_size > 0 {
        let bytes = (pages as u64).saturating_mul(page_size as u64);
        Some(bytes / (1024 * 1024))
    } else {
        None
    }
}

#[cfg(not(unix))]
fn detect_total_ram_mb() -> Option<u64> {
    None
}

fn build_symptom_medication_tracker(prompt: &str, lower: &str, model_id: &str) -> MicroAppBundle {
    let desc = if prompt.is_empty() {
        "Private on-device symptom & medication tracker with daily trend chart.".to_string()
    } else {
        sanitize_description(prompt)
    };
    let is_migraine = contains_any(lower, &["migraine", "headache"]);
    let title = if is_migraine {
        "Migraine & Symptom Tracker".to_string()
    } else {
        "Symptom & Medication Tracker".to_string()
    };
    let accent_hex = extract_accent_hex(prompt).or_else(|| {
        if is_migraine {
            Some("#7C3AED".to_string())
        } else {
            Some("#0EA5E9".to_string())
        }
    });

    let mut guardrails = vec![
        GuardrailRule {
            id: "gr_airgap".to_string(),
            description: "Health logs never leave this device.".to_string(),
            check: GuardrailCheck::ForbidNetworkEgress,
        },
        GuardrailRule {
            id: "gr_local_vault".to_string(),
            description: "Store all symptom records in the AES-256-GCM local vault.".to_string(),
            check: GuardrailCheck::RequireLocalStorageOnly,
        },
        GuardrailRule {
            id: "gr_severity_bounds".to_string(),
            description: "Severity score must stay within 0 to 10.".to_string(),
            check: GuardrailCheck::NumericRange {
                field: "severity".to_string(),
                min: 0.0,
                max: 10.0,
            },
        },
    ];
    if !is_migraine {
        guardrails.push(GuardrailRule {
            id: "gr_non_empty_med".to_string(),
            description: "Medication or symptom note must not be blank.".to_string(),
            check: GuardrailCheck::RequireNonEmptyField {
                field: "medication".to_string(),
            },
        });
    }

    MicroAppBundle {
        id: "symptom_medication_tracker".to_string(),
        title,
        version: 1,
        description: desc,
        accent_hex,
        swl_workflow: SwlMobileWorkflow {
            name: "symptom_medication_workflow".to_string(),
            triggers: vec![
                SwlTrigger::VoicePhrase {
                    phrase: "log symptom and dose".to_string(),
                    action_id: "append_entry".to_string(),
                },
                SwlTrigger::ButtonTap {
                    button_id: "btn_log_entry".to_string(),
                    action_id: "append_entry".to_string(),
                },
                SwlTrigger::ButtonTap {
                    button_id: "btn_voice_log".to_string(),
                    action_id: "speak_confirmation".to_string(),
                },
                SwlTrigger::DailyReminder {
                    hour: 20,
                    minute: 0,
                    label: "Evening medication & symptom check-in".to_string(),
                    action_id: "compute_summary".to_string(),
                },
            ],
            actions: vec![
                SwlAction::AppendRecord {
                    id: "append_entry".to_string(),
                    collection: "daily_logs".to_string(),
                    fields: vec![
                        "date".to_string(),
                        "medication".to_string(),
                        "symptom".to_string(),
                        "trigger".to_string(),
                        "severity".to_string(),
                        "dose_taken".to_string(),
                    ],
                },
                SwlAction::UpdateRecord {
                    id: "update_entry".to_string(),
                    collection: "daily_logs".to_string(),
                    key_field: "id".to_string(),
                    fields: vec![
                        "medication".to_string(),
                        "symptom".to_string(),
                        "trigger".to_string(),
                        "severity".to_string(),
                        "dose_taken".to_string(),
                    ],
                },
                SwlAction::DeleteRecord {
                    id: "delete_entry".to_string(),
                    collection: "daily_logs".to_string(),
                    key_field: "id".to_string(),
                },
                SwlAction::ToggleRecordField {
                    id: "toggle_dose_taken".to_string(),
                    collection: "daily_logs".to_string(),
                    key_field: "id".to_string(),
                    field: "dose_taken".to_string(),
                },
                SwlAction::ComputeSummary {
                    id: "compute_summary".to_string(),
                    source_collection: "daily_logs".to_string(),
                    target_metric: "avg_severity".to_string(),
                    operation: SummaryOp::Average,
                },
                SwlAction::SpeakText {
                    id: "speak_confirmation".to_string(),
                    template:
                        "Logged entry privately on device. Average severity is {{avg_severity}}."
                            .to_string(),
                },
                SwlAction::ExportLocalFile {
                    id: "export_local_csv".to_string(),
                    collection: "daily_logs".to_string(),
                    format: ExportFormat::Csv,
                },
            ],
            guardrails,
        },
        ui_tree: UiNode::VStack {
            id: "root_stack".to_string(),
            spacing: Some(14),
            children: vec![
                UiNode::Card {
                    id: "summary_card".to_string(),
                    title: "Daily Health Overview".to_string(),
                    subtitle: Some("Encrypted on-device health vault".to_string()),
                    children: vec![
                        UiNode::HStack {
                            id: "metrics_row".to_string(),
                            spacing: Some(12),
                            children: vec![
                                UiNode::Metric {
                                    id: "metric_severity".to_string(),
                                    label: "Avg Severity".to_string(),
                                    value_key: "avg_severity".to_string(),
                                    unit: Some("/10".to_string()),
                                    trend_key: Some("severity_trend".to_string()),
                                },
                                UiNode::Metric {
                                    id: "metric_entries".to_string(),
                                    label: "Entries".to_string(),
                                    value_key: "entry_count".to_string(),
                                    unit: None,
                                    trend_key: None,
                                },
                            ],
                        },
                        UiNode::LineChart {
                            id: "daily_severity_chart".to_string(),
                            title: "7-Day Severity Trend".to_string(),
                            series_key: "daily_logs".to_string(),
                            x_field: "date".to_string(),
                            y_field: "severity".to_string(),
                            max_points: Some(7),
                        },
                    ],
                },
                UiNode::Form {
                    id: "entry_form".to_string(),
                    title: Some("Log Dose & Symptom".to_string()),
                    submit_action_id: "append_entry".to_string(),
                    children: vec![
                        UiNode::Slider {
                            id: "slider_severity".to_string(),
                            label: "Pain / Severity".to_string(),
                            field: "severity".to_string(),
                            min: 1.0,
                            max: 10.0,
                            step: 1.0,
                            value: 5.0,
                            unit: Some("/10".to_string()),
                            action_id: None,
                        },
                        UiNode::SegmentedControl {
                            id: "picker_trigger".to_string(),
                            label: "Primary Trigger".to_string(),
                            field: "trigger".to_string(),
                            options: vec![
                                "Stress".to_string(),
                                "Sleep".to_string(),
                                "Light".to_string(),
                                "Food".to_string(),
                                "Weather".to_string(),
                            ],
                            selected: Some("Stress".to_string()),
                            action_id: None,
                        },
                        UiNode::TextInput {
                            id: "input_medication".to_string(),
                            field_key: "medication".to_string(),
                            label: "Medication".to_string(),
                            placeholder: Some("e.g., Magnesium 200mg".to_string()),
                            multiline: false,
                        },
                        UiNode::TextInput {
                            id: "input_symptom".to_string(),
                            field_key: "symptom".to_string(),
                            label: "Symptoms & Notes".to_string(),
                            placeholder: Some("Mild headache, rested well".to_string()),
                            multiline: true,
                        },
                        UiNode::DatePicker {
                            id: "picker_date".to_string(),
                            label: "Date & Time".to_string(),
                            field: "date".to_string(),
                            include_time: true,
                        },
                        UiNode::Toggle {
                            id: "toggle_dose_taken".to_string(),
                            field_key: "dose_taken".to_string(),
                            label: "Dose Taken".to_string(),
                            default_value: true,
                        },
                        UiNode::HStack {
                            id: "form_actions".to_string(),
                            spacing: Some(10),
                            children: vec![
                                UiNode::Button {
                                    id: "btn_log_entry".to_string(),
                                    label: "Save Entry".to_string(),
                                    action_id: "append_entry".to_string(),
                                    style: Some("primary".to_string()),
                                },
                                UiNode::VoicePromptButton {
                                    id: "btn_voice_log".to_string(),
                                    label: "Dictate Log".to_string(),
                                    prompt_hint: Some(
                                        "Say severity 1-10, trigger, and medication".to_string(),
                                    ),
                                    action_id: "speak_confirmation".to_string(),
                                },
                            ],
                        },
                    ],
                },
                UiNode::SearchBar {
                    id: "search_logs".to_string(),
                    placeholder: "Filter logs by trigger or medication...".to_string(),
                    target_collection: "daily_logs".to_string(),
                    filter_fields: vec![
                        "medication".to_string(),
                        "symptom".to_string(),
                        "trigger".to_string(),
                    ],
                },
                UiNode::Table {
                    id: "recent_logs_table".to_string(),
                    title: Some("Recent Check-Ins".to_string()),
                    collection_key: "daily_logs".to_string(),
                    columns: vec![
                        TableColumn {
                            key: "date".to_string(),
                            label: "Date".to_string(),
                        },
                        TableColumn {
                            key: "trigger".to_string(),
                            label: "Trigger".to_string(),
                        },
                        TableColumn {
                            key: "medication".to_string(),
                            label: "Medication".to_string(),
                        },
                        TableColumn {
                            key: "severity".to_string(),
                            label: "Severity".to_string(),
                        },
                    ],
                },
                UiNode::Button {
                    id: "btn_export_csv".to_string(),
                    label: "Export Local CSV".to_string(),
                    action_id: "export_local_csv".to_string(),
                    style: Some("secondary".to_string()),
                },
            ],
        },
        created_by_model: model_id.to_string(),
        kv_precision: MOBILE_KV_PRECISION.to_string(),
    }
}

fn build_private_expense_log(prompt: &str, _lower: &str, model_id: &str) -> MicroAppBundle {
    let desc = if prompt.is_empty() {
        "Private on-device expense ledger with local totals and CSV export.".to_string()
    } else {
        sanitize_description(prompt)
    };

    MicroAppBundle {
        id: "private_expense_log".to_string(),
        title: "Private Expense Log".to_string(),
        version: 1,
        description: desc,
        accent_hex: extract_accent_hex(prompt).or_else(|| Some("#10B981".to_string())),
        swl_workflow: SwlMobileWorkflow {
            name: "private_expense_workflow".to_string(),
            triggers: vec![
                SwlTrigger::VoicePhrase {
                    phrase: "log expense".to_string(),
                    action_id: "append_entry".to_string(),
                },
                SwlTrigger::ButtonTap {
                    button_id: "btn_add_expense".to_string(),
                    action_id: "append_entry".to_string(),
                },
            ],
            actions: vec![
                SwlAction::AppendRecord {
                    id: "append_entry".to_string(),
                    collection: "expenses".to_string(),
                    fields: vec![
                        "date".to_string(),
                        "merchant".to_string(),
                        "category".to_string(),
                        "amount".to_string(),
                    ],
                },
                SwlAction::DeleteRecord {
                    id: "delete_entry".to_string(),
                    collection: "expenses".to_string(),
                    key_field: "id".to_string(),
                },
                SwlAction::ComputeSummary {
                    id: "compute_summary".to_string(),
                    source_collection: "expenses".to_string(),
                    target_metric: "total_spend".to_string(),
                    operation: SummaryOp::Sum,
                },
                SwlAction::ExportLocalFile {
                    id: "export_local_csv".to_string(),
                    collection: "expenses".to_string(),
                    format: ExportFormat::Csv,
                },
            ],
            guardrails: vec![
                GuardrailRule {
                    id: "gr_airgap".to_string(),
                    description: "Expense records remain strictly air-gapped on device."
                        .to_string(),
                    check: GuardrailCheck::ForbidNetworkEgress,
                },
                GuardrailRule {
                    id: "gr_local_vault".to_string(),
                    description: "Encrypt all expenses in the local vault.".to_string(),
                    check: GuardrailCheck::RequireLocalStorageOnly,
                },
                GuardrailRule {
                    id: "gr_positive_amount".to_string(),
                    description: "Expense amount must be non-negative.".to_string(),
                    check: GuardrailCheck::NumericRange {
                        field: "amount".to_string(),
                        min: 0.0,
                        max: 1_000_000.0,
                    },
                },
            ],
        },
        ui_tree: UiNode::VStack {
            id: "root_stack".to_string(),
            spacing: Some(14),
            children: vec![
                UiNode::Card {
                    id: "spend_card".to_string(),
                    title: "Spending Summary".to_string(),
                    subtitle: Some("Zero bank sync, zero cloud telemetry".to_string()),
                    children: vec![
                        UiNode::Metric {
                            id: "metric_total".to_string(),
                            label: "Total Spend".to_string(),
                            value_key: "total_spend".to_string(),
                            unit: Some("USD".to_string()),
                            trend_key: None,
                        },
                        UiNode::ProgressBar {
                            id: "budget_progress".to_string(),
                            label: "Monthly Budget".to_string(),
                            value_key: "total_spend".to_string(),
                            goal: 1500.0,
                            unit: Some("USD".to_string()),
                            accent_hex: Some("#10B981".to_string()),
                        },
                        UiNode::BarChart {
                            id: "spend_bar_chart".to_string(),
                            title: "Spend by Entry".to_string(),
                            collection: "expenses".to_string(),
                            x_field: "merchant".to_string(),
                            y_field: "amount".to_string(),
                            max_bars: 12,
                        },
                    ],
                },
                UiNode::Form {
                    id: "expense_form".to_string(),
                    title: Some("Add Expense".to_string()),
                    submit_action_id: "append_entry".to_string(),
                    children: vec![
                        UiNode::TextInput {
                            id: "input_merchant".to_string(),
                            field_key: "merchant".to_string(),
                            label: "Merchant".to_string(),
                            placeholder: Some("Local Grocer".to_string()),
                            multiline: false,
                        },
                        UiNode::NumberInput {
                            id: "input_amount".to_string(),
                            label: "Amount".to_string(),
                            field: "amount".to_string(),
                            placeholder: Some("24.50".to_string()),
                            min: Some(0.0),
                            max: Some(1_000_000.0),
                            step: Some(0.5),
                            unit: Some("USD".to_string()),
                        },
                        UiNode::SegmentedControl {
                            id: "picker_category".to_string(),
                            label: "Category".to_string(),
                            field: "category".to_string(),
                            options: vec![
                                "Groceries".to_string(),
                                "Dining".to_string(),
                                "Transit".to_string(),
                                "Home".to_string(),
                                "Other".to_string(),
                            ],
                            selected: Some("Groceries".to_string()),
                            action_id: None,
                        },
                        UiNode::DatePicker {
                            id: "picker_expense_date".to_string(),
                            label: "Date".to_string(),
                            field: "date".to_string(),
                            include_time: false,
                        },
                        UiNode::Button {
                            id: "btn_add_expense".to_string(),
                            label: "Save Expense".to_string(),
                            action_id: "append_entry".to_string(),
                            style: Some("primary".to_string()),
                        },
                    ],
                },
                UiNode::SearchBar {
                    id: "search_expenses".to_string(),
                    placeholder: "Search merchants or categories...".to_string(),
                    target_collection: "expenses".to_string(),
                    filter_fields: vec!["merchant".to_string(), "category".to_string()],
                },
                UiNode::Table {
                    id: "expenses_table".to_string(),
                    title: Some("Recent Expenses".to_string()),
                    collection_key: "expenses".to_string(),
                    columns: vec![
                        TableColumn {
                            key: "date".to_string(),
                            label: "Date".to_string(),
                        },
                        TableColumn {
                            key: "merchant".to_string(),
                            label: "Merchant".to_string(),
                        },
                        TableColumn {
                            key: "category".to_string(),
                            label: "Category".to_string(),
                        },
                        TableColumn {
                            key: "amount".to_string(),
                            label: "Amount".to_string(),
                        },
                    ],
                },
                UiNode::HStack {
                    id: "footer_actions".to_string(),
                    spacing: Some(10),
                    children: vec![
                        UiNode::Button {
                            id: "btn_export_csv".to_string(),
                            label: "Export CSV".to_string(),
                            action_id: "export_local_csv".to_string(),
                            style: Some("secondary".to_string()),
                        },
                        UiNode::VoicePromptButton {
                            id: "btn_voice_expense".to_string(),
                            label: "Voice Entry".to_string(),
                            prompt_hint: Some("Say merchant and amount".to_string()),
                            action_id: "append_entry".to_string(),
                        },
                    ],
                },
            ],
        },
        created_by_model: model_id.to_string(),
        kv_precision: MOBILE_KV_PRECISION.to_string(),
    }
}

fn build_timer_coach(prompt: &str, lower: &str, model_id: &str) -> MicroAppBundle {
    let is_fasting = lower.contains("fast");
    let app_id = if is_fasting {
        "fasting_timer_coach".to_string()
    } else {
        "focus_pomodoro_coach".to_string()
    };
    let title = if is_fasting {
        "Private Fasting Timer".to_string()
    } else {
        "Focus & Pomodoro Coach".to_string()
    };
    let duration_seconds = if is_fasting { 57_600 } else { 1_500 };

    MicroAppBundle {
        id: app_id,
        title,
        version: 1,
        description: sanitize_description(prompt),
        accent_hex: extract_accent_hex(prompt).or_else(|| Some("#D97706".to_string())),
        swl_workflow: SwlMobileWorkflow {
            name: "timer_coach_workflow".to_string(),
            triggers: vec![
                SwlTrigger::VoicePhrase {
                    phrase: "complete session".to_string(),
                    action_id: "append_entry".to_string(),
                },
                SwlTrigger::ButtonTap {
                    button_id: "btn_complete_session".to_string(),
                    action_id: "append_entry".to_string(),
                },
            ],
            actions: vec![
                SwlAction::AppendRecord {
                    id: "append_entry".to_string(),
                    collection: "sessions".to_string(),
                    fields: vec![
                        "date".to_string(),
                        "preset".to_string(),
                        "minutes".to_string(),
                        "completed".to_string(),
                    ],
                },
                SwlAction::SetStateValue {
                    id: "set_preset".to_string(),
                    key: "active_preset".to_string(),
                    value_field: "preset".to_string(),
                },
                SwlAction::ComputeSummary {
                    id: "compute_streak".to_string(),
                    source_collection: "sessions".to_string(),
                    target_metric: "session_streak".to_string(),
                    operation: SummaryOp::Streak,
                },
                SwlAction::SpeakText {
                    id: "speak_done".to_string(),
                    template: "Timer complete. Streak is now {{session_streak}} sessions."
                        .to_string(),
                },
                SwlAction::ExportLocalFile {
                    id: "export_local_json".to_string(),
                    collection: "sessions".to_string(),
                    format: ExportFormat::Json,
                },
            ],
            guardrails: vec![
                GuardrailRule {
                    id: "gr_airgap".to_string(),
                    description: "Zero outbound network egress.".to_string(),
                    check: GuardrailCheck::ForbidNetworkEgress,
                },
                GuardrailRule {
                    id: "gr_local_vault".to_string(),
                    description: "Encrypted local storage only.".to_string(),
                    check: GuardrailCheck::RequireLocalStorageOnly,
                },
            ],
        },
        ui_tree: UiNode::TabGroup {
            id: "root_tabs".to_string(),
            active_tab_id: Some("tab_timer".to_string()),
            tabs: vec![
                TabItem {
                    id: "tab_timer".to_string(),
                    title: "Timer".to_string(),
                    icon: Some("timer".to_string()),
                    content: Box::new(UiNode::VStack {
                        id: "timer_stack".to_string(),
                        spacing: Some(12),
                        children: vec![
                            UiNode::HStack {
                                id: "timer_metrics".to_string(),
                                spacing: Some(12),
                                children: vec![
                                    UiNode::Metric {
                                        id: "metric_streak".to_string(),
                                        label: "Streak".to_string(),
                                        value_key: "session_streak".to_string(),
                                        unit: Some("runs".to_string()),
                                        trend_key: None,
                                    },
                                    UiNode::ProgressBar {
                                        id: "daily_goal_bar".to_string(),
                                        label: "Daily Goal".to_string(),
                                        value_key: "session_streak".to_string(),
                                        goal: 4.0,
                                        unit: Some("runs".to_string()),
                                        accent_hex: Some("#D97706".to_string()),
                                    },
                                ],
                            },
                            UiNode::SegmentedControl {
                                id: "picker_preset".to_string(),
                                label: "Preset".to_string(),
                                field: "preset".to_string(),
                                options: if is_fasting {
                                    vec!["16:8".to_string(), "18:6".to_string(), "20:4".to_string()]
                                } else {
                                    vec!["25m".to_string(), "50m".to_string(), "90m".to_string()]
                                },
                                selected: Some(if is_fasting { "16:8" } else { "25m" }.to_string()),
                                action_id: Some("set_preset".to_string()),
                            },
                            UiNode::Timer {
                                id: "active_timer".to_string(),
                                label: if is_fasting {
                                    "Fasting Window".to_string()
                                } else {
                                    "Focus Block".to_string()
                                },
                                duration_seconds,
                                on_complete_action_id: Some("speak_done".to_string()),
                            },
                            UiNode::Button {
                                id: "btn_complete_session".to_string(),
                                label: "Log Completed Session".to_string(),
                                action_id: "append_entry".to_string(),
                                style: Some("primary".to_string()),
                            },
                        ],
                    }),
                },
                TabItem {
                    id: "tab_history".to_string(),
                    title: "History".to_string(),
                    icon: Some("chart.bar".to_string()),
                    content: Box::new(UiNode::VStack {
                        id: "history_stack".to_string(),
                        spacing: Some(12),
                        children: vec![
                            UiNode::BarChart {
                                id: "sessions_chart".to_string(),
                                title: "Recent Sessions".to_string(),
                                collection: "sessions".to_string(),
                                x_field: "date".to_string(),
                                y_field: "minutes".to_string(),
                                max_bars: 14,
                            },
                            UiNode::Table {
                                id: "sessions_table".to_string(),
                                title: Some("Completed Sessions".to_string()),
                                collection_key: "sessions".to_string(),
                                columns: vec![
                                    TableColumn {
                                        key: "date".to_string(),
                                        label: "Date".to_string(),
                                    },
                                    TableColumn {
                                        key: "preset".to_string(),
                                        label: "Preset".to_string(),
                                    },
                                    TableColumn {
                                        key: "minutes".to_string(),
                                        label: "Minutes".to_string(),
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

fn build_habit_checklist_coach(prompt: &str, _lower: &str, model_id: &str) -> MicroAppBundle {
    let app_id = slugify_app_id(prompt);
    let title = humanize_slug(&app_id);

    MicroAppBundle {
        id: app_id,
        title,
        version: 1,
        description: sanitize_description(prompt),
        accent_hex: extract_accent_hex(prompt).or_else(|| Some("#0D9488".to_string())),
        swl_workflow: SwlMobileWorkflow {
            name: "habit_checklist_workflow".to_string(),
            triggers: vec![SwlTrigger::ButtonTap {
                button_id: "btn_add_habit".to_string(),
                action_id: "append_entry".to_string(),
            }],
            actions: vec![
                SwlAction::AppendRecord {
                    id: "append_entry".to_string(),
                    collection: "habits".to_string(),
                    fields: vec![
                        "label".to_string(),
                        "checked".to_string(),
                        "count".to_string(),
                    ],
                },
                SwlAction::ToggleRecordField {
                    id: "toggle_item".to_string(),
                    collection: "habits".to_string(),
                    key_field: "id".to_string(),
                    field: "checked".to_string(),
                },
                SwlAction::IncrementField {
                    id: "bump_count".to_string(),
                    collection: "habits".to_string(),
                    key_field: "id".to_string(),
                    field: "count".to_string(),
                    delta: 1.0,
                },
                SwlAction::DeleteRecord {
                    id: "delete_entry".to_string(),
                    collection: "habits".to_string(),
                    key_field: "id".to_string(),
                },
                SwlAction::ComputeSummary {
                    id: "compute_streak".to_string(),
                    source_collection: "habits".to_string(),
                    target_metric: "habit_streak".to_string(),
                    operation: SummaryOp::Streak,
                },
                SwlAction::ComputeSummary {
                    id: "compute_goal_pct".to_string(),
                    source_collection: "habits".to_string(),
                    target_metric: "goal_pct".to_string(),
                    operation: SummaryOp::PercentOfGoal { goal: 5.0 },
                },
            ],
            guardrails: vec![
                GuardrailRule {
                    id: "gr_airgap".to_string(),
                    description: "Zero outbound network egress.".to_string(),
                    check: GuardrailCheck::ForbidNetworkEgress,
                },
                GuardrailRule {
                    id: "gr_local_vault".to_string(),
                    description: "Encrypted local storage only.".to_string(),
                    check: GuardrailCheck::RequireLocalStorageOnly,
                },
            ],
        },
        ui_tree: UiNode::VStack {
            id: "root_stack".to_string(),
            spacing: Some(12),
            children: vec![
                UiNode::Card {
                    id: "progress_card".to_string(),
                    title: "Daily Habit Progress".to_string(),
                    subtitle: Some("Encrypted local routine vault".to_string()),
                    children: vec![
                        UiNode::Metric {
                            id: "metric_streak".to_string(),
                            label: "Streak".to_string(),
                            value_key: "habit_streak".to_string(),
                            unit: Some("days".to_string()),
                            trend_key: None,
                        },
                        UiNode::ProgressBar {
                            id: "habit_goal_bar".to_string(),
                            label: "Daily Completion".to_string(),
                            value_key: "habit_streak".to_string(),
                            goal: 5.0,
                            unit: Some("habits".to_string()),
                            accent_hex: Some("#0D9488".to_string()),
                        },
                    ],
                },
                UiNode::SearchBar {
                    id: "search_habits".to_string(),
                    placeholder: "Search habits...".to_string(),
                    target_collection: "habits".to_string(),
                    filter_fields: vec!["label".to_string()],
                },
                UiNode::Checklist {
                    id: "habit_checklist".to_string(),
                    title: "Today's Checklist".to_string(),
                    collection: "habits".to_string(),
                    label_field: "label".to_string(),
                    checked_field: "checked".to_string(),
                    toggle_action_id: "toggle_item".to_string(),
                    add_action_id: Some("append_entry".to_string()),
                },
                UiNode::Form {
                    id: "add_habit_form".to_string(),
                    title: Some("New Habit".to_string()),
                    submit_action_id: "append_entry".to_string(),
                    children: vec![
                        UiNode::TextInput {
                            id: "input_habit".to_string(),
                            field_key: "label".to_string(),
                            label: "Habit Name".to_string(),
                            placeholder: Some("Morning walk 20m".to_string()),
                            multiline: false,
                        },
                        UiNode::Button {
                            id: "btn_add_habit".to_string(),
                            label: "Add Habit".to_string(),
                            action_id: "append_entry".to_string(),
                            style: Some("primary".to_string()),
                        },
                    ],
                },
            ],
        },
        created_by_model: model_id.to_string(),
        kv_precision: MOBILE_KV_PRECISION.to_string(),
    }
}

fn build_workout_macro_tracker(prompt: &str, _lower: &str, model_id: &str) -> MicroAppBundle {
    let app_id = slugify_app_id(prompt);
    let title = humanize_slug(&app_id);

    MicroAppBundle {
        id: app_id,
        title,
        version: 1,
        description: sanitize_description(prompt),
        accent_hex: extract_accent_hex(prompt).or_else(|| Some("#E11D48".to_string())),
        swl_workflow: SwlMobileWorkflow {
            name: "workout_macro_workflow".to_string(),
            triggers: vec![SwlTrigger::ButtonTap {
                button_id: "btn_log_workout".to_string(),
                action_id: "append_entry".to_string(),
            }],
            actions: vec![
                SwlAction::AppendRecord {
                    id: "append_entry".to_string(),
                    collection: "workouts".to_string(),
                    fields: vec![
                        "date".to_string(),
                        "activity".to_string(),
                        "protein_g".to_string(),
                        "intensity".to_string(),
                    ],
                },
                SwlAction::ComputeSummary {
                    id: "compute_summary".to_string(),
                    source_collection: "workouts".to_string(),
                    target_metric: "total_protein".to_string(),
                    operation: SummaryOp::Sum,
                },
                SwlAction::ExportLocalFile {
                    id: "export_local_csv".to_string(),
                    collection: "workouts".to_string(),
                    format: ExportFormat::Csv,
                },
            ],
            guardrails: vec![
                GuardrailRule {
                    id: "gr_airgap".to_string(),
                    description: "Zero outbound network egress.".to_string(),
                    check: GuardrailCheck::ForbidNetworkEgress,
                },
                GuardrailRule {
                    id: "gr_local_vault".to_string(),
                    description: "Encrypted local storage only.".to_string(),
                    check: GuardrailCheck::RequireLocalStorageOnly,
                },
            ],
        },
        ui_tree: UiNode::VStack {
            id: "root_stack".to_string(),
            spacing: Some(12),
            children: vec![
                UiNode::Card {
                    id: "fitness_card".to_string(),
                    title: "Daily Training & Macros".to_string(),
                    subtitle: Some("Private fitness ledger".to_string()),
                    children: vec![
                        UiNode::ProgressBar {
                            id: "protein_bar".to_string(),
                            label: "Protein Target".to_string(),
                            value_key: "total_protein".to_string(),
                            goal: 150.0,
                            unit: Some("g".to_string()),
                            accent_hex: Some("#E11D48".to_string()),
                        },
                        UiNode::BarChart {
                            id: "workout_chart".to_string(),
                            title: "Protein / Output".to_string(),
                            collection: "workouts".to_string(),
                            x_field: "date".to_string(),
                            y_field: "protein_g".to_string(),
                            max_bars: 14,
                        },
                    ],
                },
                UiNode::Form {
                    id: "workout_form".to_string(),
                    title: Some("Log Set or Meal".to_string()),
                    submit_action_id: "append_entry".to_string(),
                    children: vec![
                        UiNode::TextInput {
                            id: "input_activity".to_string(),
                            field_key: "activity".to_string(),
                            label: "Activity / Meal".to_string(),
                            placeholder: Some("Push-ups or Salmon Bowl".to_string()),
                            multiline: false,
                        },
                        UiNode::NumberInput {
                            id: "input_protein".to_string(),
                            label: "Protein".to_string(),
                            field: "protein_g".to_string(),
                            placeholder: Some("40".to_string()),
                            min: Some(0.0),
                            max: Some(500.0),
                            step: Some(5.0),
                            unit: Some("g".to_string()),
                        },
                        UiNode::Slider {
                            id: "slider_rpe".to_string(),
                            label: "Intensity (RPE)".to_string(),
                            field: "intensity".to_string(),
                            min: 1.0,
                            max: 10.0,
                            step: 1.0,
                            value: 7.0,
                            unit: Some("/10".to_string()),
                            action_id: None,
                        },
                        UiNode::Button {
                            id: "btn_log_workout".to_string(),
                            label: "Save Entry".to_string(),
                            action_id: "append_entry".to_string(),
                            style: Some("primary".to_string()),
                        },
                    ],
                },
            ],
        },
        created_by_model: model_id.to_string(),
        kv_precision: MOBILE_KV_PRECISION.to_string(),
    }
}

fn build_journal_flashcards(prompt: &str, _lower: &str, model_id: &str) -> MicroAppBundle {
    let app_id = slugify_app_id(prompt);
    let title = humanize_slug(&app_id);

    MicroAppBundle {
        id: app_id,
        title,
        version: 1,
        description: sanitize_description(prompt),
        accent_hex: extract_accent_hex(prompt).or_else(|| Some("#6366F1".to_string())),
        swl_workflow: SwlMobileWorkflow {
            name: "journal_flashcards_workflow".to_string(),
            triggers: vec![SwlTrigger::ButtonTap {
                button_id: "btn_save_note".to_string(),
                action_id: "append_entry".to_string(),
            }],
            actions: vec![
                SwlAction::AppendRecord {
                    id: "append_entry".to_string(),
                    collection: "entries".to_string(),
                    fields: vec![
                        "date".to_string(),
                        "mood".to_string(),
                        "energy".to_string(),
                        "note".to_string(),
                    ],
                },
                SwlAction::ComputeSummary {
                    id: "compute_summary".to_string(),
                    source_collection: "entries".to_string(),
                    target_metric: "entry_count".to_string(),
                    operation: SummaryOp::Count,
                },
                SwlAction::SpeakText {
                    id: "speak_saved".to_string(),
                    template: "Private entry encrypted on device.".to_string(),
                },
            ],
            guardrails: vec![
                GuardrailRule {
                    id: "gr_airgap".to_string(),
                    description: "Zero outbound network egress.".to_string(),
                    check: GuardrailCheck::ForbidNetworkEgress,
                },
                GuardrailRule {
                    id: "gr_local_vault".to_string(),
                    description: "Encrypted local storage only.".to_string(),
                    check: GuardrailCheck::RequireLocalStorageOnly,
                },
            ],
        },
        ui_tree: UiNode::VStack {
            id: "root_stack".to_string(),
            spacing: Some(12),
            children: vec![
                UiNode::SearchBar {
                    id: "search_notes".to_string(),
                    placeholder: "Search encrypted journal...".to_string(),
                    target_collection: "entries".to_string(),
                    filter_fields: vec!["note".to_string(), "mood".to_string()],
                },
                UiNode::Form {
                    id: "journal_form".to_string(),
                    title: Some("New Entry".to_string()),
                    submit_action_id: "append_entry".to_string(),
                    children: vec![
                        UiNode::SegmentedControl {
                            id: "picker_mood".to_string(),
                            label: "Mood".to_string(),
                            field: "mood".to_string(),
                            options: vec![
                                "Calm".to_string(),
                                "Focused".to_string(),
                                "Energized".to_string(),
                                "Tired".to_string(),
                            ],
                            selected: Some("Calm".to_string()),
                            action_id: None,
                        },
                        UiNode::Slider {
                            id: "slider_energy".to_string(),
                            label: "Energy".to_string(),
                            field: "energy".to_string(),
                            min: 1.0,
                            max: 10.0,
                            step: 1.0,
                            value: 7.0,
                            unit: Some("/10".to_string()),
                            action_id: None,
                        },
                        UiNode::TextInput {
                            id: "input_note".to_string(),
                            field_key: "note".to_string(),
                            label: "Reflection".to_string(),
                            placeholder: Some("Write or dictate privately...".to_string()),
                            multiline: true,
                        },
                        UiNode::DatePicker {
                            id: "picker_date".to_string(),
                            label: "Date".to_string(),
                            field: "date".to_string(),
                            include_time: false,
                        },
                        UiNode::Button {
                            id: "btn_save_note".to_string(),
                            label: "Save Privately".to_string(),
                            action_id: "append_entry".to_string(),
                            style: Some("primary".to_string()),
                        },
                    ],
                },
                UiNode::List {
                    id: "entries_list".to_string(),
                    title: Some("Recent Entries".to_string()),
                    collection_key: "entries".to_string(),
                    item_template: Box::new(UiNode::Text {
                        id: "entry_row_text".to_string(),
                        content: "{{date}} — {{mood}}: {{note}}".to_string(),
                        style: Some("body".to_string()),
                    }),
                },
            ],
        },
        created_by_model: model_id.to_string(),
        kv_precision: MOBILE_KV_PRECISION.to_string(),
    }
}

fn build_general_personal_tracker(prompt: &str, lower: &str, model_id: &str) -> MicroAppBundle {
    let app_id = slugify_app_id(prompt);
    let title = humanize_slug(&app_id);
    let accent_hex = extract_accent_hex(prompt);
    let mut actions = vec![
        SwlAction::AppendRecord {
            id: "append_entry".to_string(),
            collection: "entries".to_string(),
            fields: vec!["date".to_string(), "note".to_string(), "value".to_string()],
        },
        SwlAction::ComputeSummary {
            id: "compute_summary".to_string(),
            source_collection: "entries".to_string(),
            target_metric: "entry_count".to_string(),
            operation: SummaryOp::Count,
        },
        SwlAction::SpeakText {
            id: "speak_done".to_string(),
            template: "Session complete. Entry saved locally.".to_string(),
        },
        SwlAction::ExportLocalFile {
            id: "export_local_json".to_string(),
            collection: "entries".to_string(),
            format: ExportFormat::Json,
        },
    ];

    let mut form_children = vec![UiNode::TextInput {
        id: "input_note".to_string(),
        field_key: "note".to_string(),
        label: "Entry".to_string(),
        placeholder: Some("Write or dictate an entry".to_string()),
        multiline: true,
    }];

    if contains_any(lower, &["slider", "scale", "rating", "1 to 10", "1-10"]) {
        form_children.push(UiNode::Slider {
            id: "input_slider".to_string(),
            label: "Score".to_string(),
            field: "value".to_string(),
            min: 1.0,
            max: 10.0,
            step: 1.0,
            value: 5.0,
            unit: Some("/10".to_string()),
            action_id: None,
        });
    }
    if contains_any(lower, &["number", "amount", "count", "quantity"]) {
        form_children.push(UiNode::NumberInput {
            id: "input_number".to_string(),
            label: "Value".to_string(),
            field: "value".to_string(),
            placeholder: Some("0".to_string()),
            min: Some(0.0),
            max: None,
            step: Some(1.0),
            unit: None,
        });
    }
    form_children.push(UiNode::Button {
        id: "btn_save".to_string(),
        label: "Save".to_string(),
        action_id: "append_entry".to_string(),
        style: Some("primary".to_string()),
    });

    let mut children = vec![
        UiNode::Card {
            id: "overview_card".to_string(),
            title: title.clone(),
            subtitle: Some("Sovereign on-device Micro-App".to_string()),
            children: vec![UiNode::Metric {
                id: "metric_count".to_string(),
                label: "Saved Entries".to_string(),
                value_key: "entry_count".to_string(),
                unit: None,
                trend_key: None,
            }],
        },
        UiNode::Form {
            id: "entry_form".to_string(),
            title: Some("New Entry".to_string()),
            submit_action_id: "append_entry".to_string(),
            children: form_children,
        },
    ];

    if contains_any(lower, &["bar chart", "barchart", "bars"]) {
        children.push(UiNode::BarChart {
            id: "bar_chart".to_string(),
            title: "Recent Activity".to_string(),
            collection: "entries".to_string(),
            x_field: "date".to_string(),
            y_field: "value".to_string(),
            max_bars: 14,
        });
    } else if contains_any(lower, &["chart", "graph", "trend", "daily"]) {
        children.push(UiNode::LineChart {
            id: "trend_chart".to_string(),
            title: "Daily Trend".to_string(),
            series_key: "entries".to_string(),
            x_field: "date".to_string(),
            y_field: "value".to_string(),
            max_points: Some(30),
        });
    }
    if contains_any(lower, &["progress", "goal"]) {
        children.push(UiNode::ProgressBar {
            id: "goal_progress".to_string(),
            label: "Goal Progress".to_string(),
            value_key: "entry_count".to_string(),
            goal: 10.0,
            unit: None,
            accent_hex: accent_hex.clone(),
        });
    }
    if contains_any(lower, &["checklist", "check list"]) {
        actions.push(SwlAction::ToggleRecordField {
            id: "toggle_item".to_string(),
            collection: "entries".to_string(),
            key_field: "id".to_string(),
            field: "checked".to_string(),
        });
        children.push(UiNode::Checklist {
            id: "items_checklist".to_string(),
            title: "Checklist".to_string(),
            collection: "entries".to_string(),
            label_field: "note".to_string(),
            checked_field: "checked".to_string(),
            toggle_action_id: "toggle_item".to_string(),
            add_action_id: Some("append_entry".to_string()),
        });
    }
    if contains_any(lower, &["timer", "pomodoro", "focus", "countdown"]) {
        children.push(UiNode::Timer {
            id: "focus_timer".to_string(),
            label: "Focus Timer".to_string(),
            duration_seconds: 1_500,
            on_complete_action_id: Some("speak_done".to_string()),
        });
    }
    children.push(UiNode::Table {
        id: "entries_table".to_string(),
        title: Some("History".to_string()),
        collection_key: "entries".to_string(),
        columns: vec![
            TableColumn {
                key: "date".to_string(),
                label: "Date".to_string(),
            },
            TableColumn {
                key: "note".to_string(),
                label: "Entry".to_string(),
            },
        ],
    });
    children.push(UiNode::VoicePromptButton {
        id: "btn_voice".to_string(),
        label: "Voice Capture".to_string(),
        prompt_hint: Some("Speak to add a private entry".to_string()),
        action_id: "append_entry".to_string(),
    });

    MicroAppBundle {
        id: app_id,
        title,
        version: 1,
        description: sanitize_description(prompt),
        accent_hex,
        swl_workflow: SwlMobileWorkflow {
            name: "personal_micro_app_workflow".to_string(),
            triggers: vec![
                SwlTrigger::VoicePhrase {
                    phrase: "add private entry".to_string(),
                    action_id: "append_entry".to_string(),
                },
                SwlTrigger::ButtonTap {
                    button_id: "btn_save".to_string(),
                    action_id: "append_entry".to_string(),
                },
            ],
            actions,
            guardrails: vec![
                GuardrailRule {
                    id: "gr_airgap".to_string(),
                    description: "Zero outbound network egress.".to_string(),
                    check: GuardrailCheck::ForbidNetworkEgress,
                },
                GuardrailRule {
                    id: "gr_local_vault".to_string(),
                    description: "Encrypted local storage only.".to_string(),
                    check: GuardrailCheck::RequireLocalStorageOnly,
                },
            ],
        },
        ui_tree: UiNode::VStack {
            id: "root_stack".to_string(),
            spacing: Some(12),
            children,
        },
        created_by_model: model_id.to_string(),
        kv_precision: MOBILE_KV_PRECISION.to_string(),
    }
}

fn synthesize_micro_app_edit(
    prev: &MicroAppBundle,
    prompt: &str,
    lower: &str,
    model_id: &str,
) -> MicroAppBundle {
    let mut updated = prev.clone();
    updated.version = prev.version.saturating_add(1);
    updated.created_by_model = model_id.to_string();
    updated.kv_precision = MOBILE_KV_PRECISION.to_string();
    let v = updated.version;

    // 1. Apply requested theme/accent color morph if mentioned.
    let accent_changed = if let Some(new_accent) = extract_accent_hex(prompt) {
        updated.accent_hex = Some(new_accent);
        true
    } else {
        false
    };

    let first_action_id = updated
        .swl_workflow
        .actions
        .first()
        .map(|a| a.id().to_string())
        .unwrap_or_else(|| "append_entry".to_string());

    let primary_collection = updated
        .swl_workflow
        .actions
        .iter()
        .find_map(|a| match a {
            SwlAction::AppendRecord { collection, .. } => Some(collection.clone()),
            _ => None,
        })
        .unwrap_or_else(|| "entries".to_string());

    // 2. Build requested additive widget(s).
    let mut added_widgets: Vec<UiNode> = Vec::new();

    if contains_any(lower, &["checklist", "check list"]) {
        let collection = if lower.contains("medication") {
            "medications".to_string()
        } else {
            format!("checklist_v{v}")
        };
        let toggle_id = format!("toggle_checklist_v{v}");
        let add_id = format!("add_checklist_v{v}");
        updated
            .swl_workflow
            .actions
            .push(SwlAction::ToggleRecordField {
                id: toggle_id.clone(),
                collection: collection.clone(),
                key_field: "id".to_string(),
                field: "checked".to_string(),
            });
        updated.swl_workflow.actions.push(SwlAction::AppendRecord {
            id: add_id.clone(),
            collection: collection.clone(),
            fields: vec!["label".to_string(), "checked".to_string()],
        });
        added_widgets.push(UiNode::Checklist {
            id: format!("checklist_v{v}"),
            title: if lower.contains("medication") {
                "Medication Checklist".to_string()
            } else {
                "Checklist".to_string()
            },
            collection,
            label_field: "label".to_string(),
            checked_field: "checked".to_string(),
            toggle_action_id: toggle_id,
            add_action_id: Some(add_id),
        });
    }
    if contains_any(lower, &["timer", "countdown", "pomodoro"]) {
        added_widgets.push(UiNode::Timer {
            id: format!("timer_v{v}"),
            label: "Session Timer".to_string(),
            duration_seconds: 900,
            on_complete_action_id: Some(first_action_id.clone()),
        });
    }
    if contains_any(lower, &["slider", "scale"]) {
        added_widgets.push(UiNode::Slider {
            id: format!("slider_v{v}"),
            label: "Level".to_string(),
            field: format!("level_v{v}"),
            min: 1.0,
            max: 10.0,
            step: 1.0,
            value: 5.0,
            unit: Some("/10".to_string()),
            action_id: None,
        });
    }
    if contains_any(lower, &["progress bar", "progress", "goal bar"]) {
        added_widgets.push(UiNode::ProgressBar {
            id: format!("progress_v{v}"),
            label: "Daily Progress".to_string(),
            value_key: "entry_count".to_string(),
            goal: 10.0,
            unit: None,
            accent_hex: updated.accent_hex.clone(),
        });
    }
    if contains_any(lower, &["bar chart", "barchart"]) {
        added_widgets.push(UiNode::BarChart {
            id: format!("barchart_v{v}"),
            title: "Activity Breakdown".to_string(),
            collection: primary_collection.clone(),
            x_field: "date".to_string(),
            y_field: "value".to_string(),
            max_bars: 14,
        });
    } else if contains_any(lower, &["chart", "graph", "trend"]) {
        added_widgets.push(UiNode::LineChart {
            id: format!("chart_v{v}"),
            title: "Progress Trend".to_string(),
            series_key: primary_collection.clone(),
            x_field: "date".to_string(),
            y_field: "value".to_string(),
            max_points: Some(30),
        });
    }
    if contains_any(lower, &["search bar", "search"]) {
        added_widgets.push(UiNode::SearchBar {
            id: format!("search_v{v}"),
            placeholder: "Search records...".to_string(),
            target_collection: primary_collection,
            filter_fields: vec!["note".to_string(), "date".to_string()],
        });
    }
    if contains_any(lower, &["toggle", "switch"]) && !accent_changed && added_widgets.is_empty() {
        added_widgets.push(UiNode::Toggle {
            id: format!("toggle_v{v}"),
            field_key: format!("flag_v{v}"),
            label: "Completed Today".to_string(),
            default_value: false,
        });
    }
    if contains_any(lower, &["reminder", "remind"]) {
        updated
            .swl_workflow
            .triggers
            .push(SwlTrigger::DailyReminder {
                hour: 9,
                minute: 0,
                label: "Daily Private Reminder".to_string(),
                action_id: first_action_id,
            });
    }

    if added_widgets.is_empty() && !accent_changed {
        added_widgets.push(UiNode::Text {
            id: format!("note_v{v}"),
            content: sanitize_description(prompt),
            style: Some("caption".to_string()),
        });
    }

    if !added_widgets.is_empty() {
        match &mut updated.ui_tree {
            UiNode::VStack { children, .. }
            | UiNode::HStack { children, .. }
            | UiNode::Card { children, .. } => {
                children.extend(added_widgets);
            }
            other => {
                let old_root = other.clone();
                let mut children = Vec::with_capacity(1 + added_widgets.len());
                children.push(old_root);
                children.extend(added_widgets);
                *other = UiNode::VStack {
                    id: format!("root_wrapper_v{v}"),
                    spacing: Some(12),
                    children,
                };
            }
        }
    }

    updated
}

/// Extract an explicit `#RRGGBB` or named theme color from a voice instruction.
pub fn extract_accent_hex(prompt: &str) -> Option<String> {
    for token in
        prompt.split(|c: char| c.is_whitespace() || matches!(c, ',' | '.' | ';' | ')' | '('))
    {
        let bytes = token.as_bytes();
        if bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(u8::is_ascii_hexdigit) {
            return Some(token.to_ascii_uppercase());
        }
    }
    let lower = prompt.to_ascii_lowercase();
    if contains_any(&lower, &["dark crimson", "crimson", "scarlet", "ruby"]) {
        Some("#DC2626".to_string())
    } else if contains_any(&lower, &["dark violet", "violet", "purple", "amethyst"]) {
        Some("#7C3AED".to_string())
    } else if contains_any(&lower, &["emerald", "forest green", "jade", "green"]) {
        Some("#10B981".to_string())
    } else if contains_any(
        &lower,
        &["ocean blue", "cobalt", "sapphire", "sky blue", "blue"],
    ) {
        Some("#0284C7".to_string())
    } else if contains_any(&lower, &["amber", "gold", "sunset", "orange"]) {
        Some("#D97706".to_string())
    } else if contains_any(&lower, &["rose", "magenta", "pink"]) {
        Some("#E11D48".to_string())
    } else if contains_any(&lower, &["teal", "cyan"]) {
        Some("#0D9488".to_string())
    } else if contains_any(&lower, &["indigo", "midnight"]) {
        Some("#4F46E5".to_string())
    } else {
        None
    }
}

fn extract_first_number(text: &str) -> Option<f64> {
    for tok in text.split(|c: char| !c.is_ascii_digit() && c != '.') {
        if !tok.is_empty() {
            if let Ok(v) = tok.parse::<f64>() {
                if v.is_finite() {
                    return Some(v);
                }
            }
        }
    }
    None
}

fn sanitize_description(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|c| !c.is_control() && *c != '`')
        .take(240)
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "Personal sovereign Micro-App".to_string()
    } else {
        trimmed.to_string()
    }
}

fn strip_code_fences(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("```") {
        let after_lang = rest.find('\n').map_or(rest, |idx| &rest[idx + 1..]);
        after_lang
            .trim()
            .strip_suffix("```")
            .map_or(after_lang.trim(), str::trim)
    } else {
        trimmed
    }
}

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| haystack.contains(n))
}

fn find_mentioned_app_id(lower_transcript: &str, existing_app_ids: &[String]) -> Option<String> {
    for app_id in existing_app_ids {
        let id_lower = app_id.to_ascii_lowercase();
        let spaced = id_lower.replace(['_', '-'], " ");
        if lower_transcript.contains(&id_lower) || lower_transcript.contains(&spaced) {
            return Some(app_id.clone());
        }
    }
    None
}

fn extract_version_number(lower: &str) -> Option<u64> {
    for token in lower.split(|c: char| !c.is_ascii_alphanumeric()) {
        if let Some(num_str) = token.strip_prefix('v') {
            if !num_str.is_empty() && num_str.bytes().all(|b| b.is_ascii_digit()) {
                if let Ok(v) = num_str.parse::<u64>() {
                    if v >= 1 {
                        return Some(v);
                    }
                }
            }
        }
    }
    let words: Vec<&str> = lower.split_whitespace().collect();
    for pair in words.windows(2) {
        if pair[0] == "version" {
            let digits: String = pair[1].chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(v) = digits.parse::<u64>() {
                if v >= 1 {
                    return Some(v);
                }
            }
        }
    }
    None
}

fn extract_first_url(text: &str) -> Option<String> {
    text.split_whitespace()
        .find(|tok| tok.starts_with("http://") || tok.starts_with("https://"))
        .map(|s| s.trim_end_matches([',', '.', ';', ')']).to_string())
}

/// Convert an arbitrary user prompt into a safe `[a-z0-9_-]{1,48}` Micro-App slug.
pub fn slugify_app_id(prompt: &str) -> String {
    const STOP_WORDS: &[&str] = &[
        "build", "me", "a", "an", "the", "create", "make", "new", "private", "app", "micro",
        "with", "for", "my", "to", "and", "of", "in", "on", "please", "become", "turn", "into",
    ];
    let mut parts: Vec<String> = Vec::new();
    for raw_word in prompt
        .to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
    {
        if raw_word.is_empty() || STOP_WORDS.contains(&raw_word) {
            continue;
        }
        parts.push(raw_word.to_string());
        if parts.len() >= 4 {
            break;
        }
    }
    let mut slug = if parts.is_empty() {
        "personal_micro_app".to_string()
    } else {
        parts.join("_")
    };
    if slug.len() > 48 {
        slug.truncate(48);
        while slug.ends_with('_') || slug.ends_with('-') {
            slug.pop();
        }
    }
    if validate_app_id(&slug).is_ok() {
        slug
    } else {
        "personal_micro_app".to_string()
    }
}

fn humanize_slug(slug: &str) -> String {
    let words: Vec<String> = slug
        .split(['_', '-'])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect();
    if words.is_empty() {
        "Personal Micro-App".to_string()
    } else {
        words.join(" ")
    }
}
