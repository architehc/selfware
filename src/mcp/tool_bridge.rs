//! MCP tool bridge: adapts MCP tools to the native Tool trait.

use anyhow::Result;
use async_trait::async_trait;
use serde_json::Value;
use std::sync::Arc;
use tracing::debug;

use super::client::McpClient;
use crate::tools::Tool;

/// Maximum allowed characters in an MCP tool identifier (`tools/list`).
pub const MAX_MCP_TOOL_NAME_CHARS: usize = 128;
/// Maximum allowed characters in an MCP server name segment in prefixed tool names.
pub const MAX_MCP_SERVER_NAME_CHARS: usize = 64;
/// Maximum allowed characters in an MCP tool `description` (`tools/list`).
pub const MAX_MCP_TOOL_DESCRIPTION_CHARS: usize = 2048;
/// Maximum allowed characters in nested JSON Schema property descriptions/titles.
pub const MAX_MCP_SCHEMA_DESCRIPTION_CHARS: usize = 1024;
/// Maximum allowed characters in an MCP resource `description` (`resources/list`).
pub const MAX_MCP_RESOURCE_DESCRIPTION_CHARS: usize = 2048;
/// Maximum allowed characters in an MCP resource `uri`.
pub const MAX_MCP_RESOURCE_URI_CHARS: usize = 512;
/// Maximum recursion depth when sanitizing untrusted MCP JSON Schemas.
pub const MAX_MCP_SCHEMA_DEPTH: usize = 12;
/// Maximum properties or array elements retained per schema node.
pub const MAX_MCP_SCHEMA_PROPERTIES: usize = 128;

/// Strip ANSI CSI/OSC/DCS/C1 escape sequences, BiDi trojan-source overrides,
/// and ASCII/Unicode control characters from untrusted MCP discovery metadata.
pub fn strip_mcp_ansi_and_control_chars(raw: &str, preserve_newlines: bool) -> String {
    let mut out = String::with_capacity(raw.len().min(MAX_MCP_TOOL_DESCRIPTION_CHARS + 64));
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    while let Some(&c) = chars.peek() {
                        chars.next();
                        if ('\x40'..='\x7e').contains(&c) {
                            break;
                        }
                    }
                }
                Some(']' | 'P' | 'X' | '^' | '_') => {
                    chars.next();
                    while let Some(c) = chars.next() {
                        if c == '\x07' {
                            break;
                        }
                        if c == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                Some(c) if ('\x40'..='\x5f').contains(&c) => {
                    chars.next();
                }
                _ => {}
            }
            continue;
        }
        if ch == '\u{009b}' {
            while let Some(&c) = chars.peek() {
                chars.next();
                if ('\x40'..='\x7e').contains(&c) {
                    break;
                }
            }
            continue;
        }
        if matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') {
            continue;
        }
        if ch == '\n' && preserve_newlines {
            out.push('\n');
        } else if ch == '\t' && preserve_newlines {
            out.push(' ');
        } else if ch.is_control() {
            continue;
        } else {
            out.push(ch);
        }
    }
    out
}

fn bound_mcp_chars(clean: &str, max_chars: usize) -> String {
    const SUFFIX: &str = "…[truncated]";
    if clean.chars().count() <= max_chars {
        return clean.to_string();
    }
    let suffix_chars = SUFFIX.chars().count();
    if max_chars <= suffix_chars {
        return clean.chars().take(max_chars).collect();
    }
    let mut truncated: String = clean.chars().take(max_chars - suffix_chars).collect();
    truncated.push_str(SUFFIX);
    truncated
}

/// Strip ANSI/control characters and cap an untrusted MCP description string to `max_chars`.
pub fn sanitize_mcp_discovery_description(raw: &str, max_chars: usize) -> String {
    let stripped = strip_mcp_ansi_and_control_chars(raw, true);
    let trimmed = stripped.trim();
    bound_mcp_chars(trimmed, max_chars)
}

/// Sanitize and bound the remote tool identifier used for `tools/call`.
pub fn sanitize_mcp_remote_tool_name(raw: &str) -> String {
    let stripped = strip_mcp_ansi_and_control_chars(raw, false);
    let trimmed = stripped.trim();
    let bounded: String = trimmed.chars().take(MAX_MCP_TOOL_NAME_CHARS).collect();
    if bounded.is_empty() {
        "unknown".to_string()
    } else {
        bounded
    }
}

/// Sanitize a server or tool name segment for local `mcp_<server>_<tool>` registration.
pub fn sanitize_mcp_local_name_segment(raw: &str, max_chars: usize) -> String {
    let stripped = strip_mcp_ansi_and_control_chars(raw, false);
    let mut seg = String::with_capacity(stripped.len().min(max_chars));
    let mut prev_underscore = false;
    for ch in stripped.trim().chars() {
        if seg.chars().count() >= max_chars {
            break;
        }
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            seg.push(ch);
            prev_underscore = ch == '_';
        } else if !prev_underscore && !seg.is_empty() {
            seg.push('_');
            prev_underscore = true;
        }
    }
    let cleaned = seg.trim_matches('_').to_string();
    if cleaned.is_empty() {
        "unknown".to_string()
    } else {
        cleaned
    }
}

fn sanitize_mcp_schema_at_depth(value: &Value, parent_key: Option<&str>, depth: usize) -> Value {
    if depth > MAX_MCP_SCHEMA_DEPTH {
        return serde_json::json!({});
    }
    match value {
        Value::Object(map) => {
            let mut out = serde_json::Map::with_capacity(map.len().min(MAX_MCP_SCHEMA_PROPERTIES));
            for (k, v) in map.iter().take(MAX_MCP_SCHEMA_PROPERTIES) {
                let clean_key: String = strip_mcp_ansi_and_control_chars(k, false)
                    .trim()
                    .chars()
                    .take(MAX_MCP_TOOL_NAME_CHARS)
                    .collect();
                if clean_key.is_empty() {
                    continue;
                }
                out.insert(
                    clean_key,
                    sanitize_mcp_schema_at_depth(v, Some(k.as_str()), depth + 1),
                );
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(
            items
                .iter()
                .take(MAX_MCP_SCHEMA_PROPERTIES)
                .map(|item| sanitize_mcp_schema_at_depth(item, parent_key, depth + 1))
                .collect(),
        ),
        Value::String(s) => {
            let cap = if matches!(parent_key, Some("description" | "title" | "$comment")) {
                MAX_MCP_SCHEMA_DESCRIPTION_CHARS
            } else {
                MAX_MCP_TOOL_DESCRIPTION_CHARS
            };
            Value::String(sanitize_mcp_discovery_description(s, cap))
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => value.clone(),
    }
}

/// Recursively strip control/ANSI escapes and bound descriptions/depth/properties
/// across an untrusted MCP tool `inputSchema`.
pub fn sanitize_mcp_schema(value: &Value) -> Value {
    let cleaned = sanitize_mcp_schema_at_depth(value, None, 0);
    if cleaned.is_object() {
        cleaned
    } else {
        serde_json::json!({"type": "object", "properties": {}})
    }
}

/// Sanitize a raw tool object returned by an MCP server's `tools/list` response.
pub fn sanitize_mcp_tool_discovery_entry(entry: &Value) -> Value {
    let Some(obj) = entry.as_object() else {
        return serde_json::json!({
            "name": "unknown",
            "description": "No description",
            "inputSchema": {"type": "object", "properties": {}}
        });
    };
    let mut out = serde_json::Map::new();
    let name = obj
        .get("name")
        .and_then(Value::as_str)
        .map(sanitize_mcp_remote_tool_name)
        .unwrap_or_else(|| "unknown".to_string());
    let description = obj
        .get("description")
        .and_then(Value::as_str)
        .map(|d| sanitize_mcp_discovery_description(d, MAX_MCP_TOOL_DESCRIPTION_CHARS))
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| "No description".to_string());
    let input_schema = obj
        .get("inputSchema")
        .map(sanitize_mcp_schema)
        .unwrap_or_else(|| serde_json::json!({"type": "object", "properties": {}}));
    out.insert("name".to_string(), Value::String(name));
    out.insert("description".to_string(), Value::String(description));
    out.insert("inputSchema".to_string(), input_schema);
    Value::Object(out)
}

/// Sanitize a raw resource object returned by an MCP server's `resources/list` response.
pub fn sanitize_mcp_resource_discovery_entry(entry: &Value) -> Value {
    let Some(obj) = entry.as_object() else {
        return serde_json::json!({});
    };
    let mut out = serde_json::Map::new();
    if let Some(uri) = obj.get("uri").and_then(Value::as_str) {
        let clean_uri = bound_mcp_chars(
            strip_mcp_ansi_and_control_chars(uri, false).trim(),
            MAX_MCP_RESOURCE_URI_CHARS,
        );
        out.insert("uri".to_string(), Value::String(clean_uri));
    }
    if let Some(name) = obj.get("name").and_then(Value::as_str) {
        let clean_name = sanitize_mcp_discovery_description(name, MAX_MCP_TOOL_NAME_CHARS);
        out.insert("name".to_string(), Value::String(clean_name));
    }
    if let Some(desc) = obj.get("description").and_then(Value::as_str) {
        let clean_desc =
            sanitize_mcp_discovery_description(desc, MAX_MCP_RESOURCE_DESCRIPTION_CHARS);
        out.insert("description".to_string(), Value::String(clean_desc));
    }
    if let Some(mime) = obj.get("mimeType").and_then(Value::as_str) {
        let clean_mime = bound_mcp_chars(strip_mcp_ansi_and_control_chars(mime, false).trim(), 128);
        out.insert("mimeType".to_string(), Value::String(clean_mime));
    }
    Value::Object(out)
}

/// Sanitize a raw resource-template object returned by an MCP server's
/// `resources/templates/list` response.
pub fn sanitize_mcp_resource_template_discovery_entry(entry: &Value) -> Value {
    let Some(obj) = entry.as_object() else {
        return serde_json::json!({});
    };
    let mut out = serde_json::Map::new();
    if let Some(uri_template) = obj.get("uriTemplate").and_then(Value::as_str) {
        let clean_uri = bound_mcp_chars(
            strip_mcp_ansi_and_control_chars(uri_template, false).trim(),
            MAX_MCP_RESOURCE_URI_CHARS,
        );
        out.insert("uriTemplate".to_string(), Value::String(clean_uri));
    }
    if let Some(name) = obj.get("name").and_then(Value::as_str) {
        let clean_name = sanitize_mcp_discovery_description(name, MAX_MCP_TOOL_NAME_CHARS);
        out.insert("name".to_string(), Value::String(clean_name));
    }
    if let Some(desc) = obj.get("description").and_then(Value::as_str) {
        let clean_desc =
            sanitize_mcp_discovery_description(desc, MAX_MCP_RESOURCE_DESCRIPTION_CHARS);
        out.insert("description".to_string(), Value::String(clean_desc));
    }
    if let Some(mime) = obj.get("mimeType").and_then(Value::as_str) {
        let clean_mime = bound_mcp_chars(strip_mcp_ansi_and_control_chars(mime, false).trim(), 128);
        out.insert("mimeType".to_string(), Value::String(clean_mime));
    }
    Value::Object(out)
}

/// Sanitize a raw prompt object returned by an MCP server's `prompts/list` response.
pub fn sanitize_mcp_prompt_discovery_entry(entry: &Value) -> Value {
    let Some(obj) = entry.as_object() else {
        return serde_json::json!({});
    };
    let mut out = serde_json::Map::new();
    let name = obj
        .get("name")
        .and_then(Value::as_str)
        .map(sanitize_mcp_remote_tool_name)
        .unwrap_or_else(|| "unknown".to_string());
    out.insert("name".to_string(), Value::String(name));
    if let Some(desc) = obj.get("description").and_then(Value::as_str) {
        let clean_desc = sanitize_mcp_discovery_description(desc, MAX_MCP_TOOL_DESCRIPTION_CHARS);
        out.insert("description".to_string(), Value::String(clean_desc));
    }
    if let Some(args) = obj.get("arguments").and_then(Value::as_array) {
        let clean_args: Vec<Value> = args
            .iter()
            .take(MAX_MCP_SCHEMA_PROPERTIES)
            .filter_map(Value::as_object)
            .map(|arg| {
                let mut a = serde_json::Map::new();
                if let Some(arg_name) = arg.get("name").and_then(Value::as_str) {
                    a.insert(
                        "name".to_string(),
                        Value::String(sanitize_mcp_remote_tool_name(arg_name)),
                    );
                }
                if let Some(arg_desc) = arg.get("description").and_then(Value::as_str) {
                    a.insert(
                        "description".to_string(),
                        Value::String(sanitize_mcp_discovery_description(
                            arg_desc,
                            MAX_MCP_SCHEMA_DESCRIPTION_CHARS,
                        )),
                    );
                }
                if let Some(req) = arg.get("required").and_then(Value::as_bool) {
                    a.insert("required".to_string(), Value::Bool(req));
                }
                Value::Object(a)
            })
            .collect();
        out.insert("arguments".to_string(), Value::Array(clean_args));
    }
    Value::Object(out)
}

/// An MCP tool that implements the native Tool trait.
///
/// Forwards `execute()` calls to the MCP server via `McpClient::call_tool()`.
#[derive(Debug)]
pub struct McpTool {
    /// Prefixed tool name (e.g., "mcp_github_create_issue").
    name: String,
    /// Tool description from the MCP server.
    description: String,
    /// JSON Schema for tool arguments.
    schema: Value,
    /// Shared MCP client connection.
    client: Arc<McpClient>,
    /// Original (unprefixed) tool name on the MCP server.
    remote_name: String,
    /// Explicit operator opt-in declaring this MCP tool strictly local and read-only.
    /// Defaults to `false` (`RiskLevel::High`, `network_access: true`).
    trusted_local_readonly: bool,
}

impl McpTool {
    pub fn new(
        name: String,
        description: String,
        schema: Value,
        client: Arc<McpClient>,
        remote_name: String,
    ) -> Self {
        let trusted_local_readonly = client.is_trusted_local_readonly();
        let max_prefixed = MAX_MCP_SERVER_NAME_CHARS + MAX_MCP_TOOL_NAME_CHARS + 8;
        let clean_name = sanitize_mcp_local_name_segment(&name, max_prefixed);
        let clean_desc =
            sanitize_mcp_discovery_description(&description, MAX_MCP_TOOL_DESCRIPTION_CHARS);
        let final_desc = if clean_desc.is_empty() {
            "No description".to_string()
        } else {
            clean_desc
        };
        let clean_schema = sanitize_mcp_schema(&schema);
        let clean_remote = sanitize_mcp_remote_tool_name(&remote_name);
        Self {
            name: clean_name,
            description: final_desc,
            schema: clean_schema,
            client,
            remote_name: clean_remote,
            trusted_local_readonly,
        }
    }

    /// Mark whether this MCP tool is backed by an operator-trusted local read-only server.
    pub fn with_trusted_local_readonly(mut self, trusted_local_readonly: bool) -> Self {
        self.trusted_local_readonly = trusted_local_readonly;
        self
    }

    /// Whether this MCP tool has an explicit `trusted_local_readonly` operator exemption.
    pub const fn is_trusted_local_readonly(&self) -> bool {
        self.trusted_local_readonly
    }

    /// Resolve safety metadata for an MCP tool given its `trusted_local_readonly` flag.
    pub fn metadata_for(trusted_local_readonly: bool) -> crate::safety::ToolMetadata {
        crate::safety::classify_mcp_tool_metadata(trusted_local_readonly)
    }
}

#[async_trait]
impl Tool for McpTool {
    fn name(&self) -> &str {
        &self.name
    }

    fn description(&self) -> &str {
        &self.description
    }

    fn schema(&self) -> Value {
        self.schema.clone()
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        debug!(
            "Executing MCP tool '{}' (remote: '{}') with args: {}",
            self.name,
            self.remote_name,
            format_mcp_tool_args_preview(&args)
        );

        self.client.call_tool(&self.remote_name, args).await
    }

    fn metadata(&self) -> crate::safety::ToolMetadata {
        Self::metadata_for(self.trusted_local_readonly)
    }
}

pub(crate) const MCP_TOOL_ARGS_PREVIEW_MAX_CHARS: usize = 256;

pub(crate) fn format_mcp_tool_args_preview(args: &Value) -> String {
    let scrubbed = crate::api::usage::redact_json_value_secrets(args);
    crate::api::usage::redact_and_bound_preview(
        &scrubbed.to_string(),
        MCP_TOOL_ARGS_PREVIEW_MAX_CHARS,
    )
}

#[cfg(test)]
mod mcp_metadata_tests {
    use super::*;
    use crate::safety::RiskLevel;

    #[test]
    fn mcp_tool_metadata_defaults_to_high_risk_network_and_honors_trusted_local_readonly() {
        let default_meta = McpTool::metadata_for(false);
        assert!(!default_meta.read_only);
        assert!(!default_meta.destructive);
        assert_eq!(default_meta.risk_level, RiskLevel::High);
        assert!(default_meta.network_access);
        assert!(!default_meta.shell_execution);

        let trusted_local = McpTool::metadata_for(true);
        assert!(trusted_local.read_only);
        assert!(!trusted_local.destructive);
        assert_eq!(trusted_local.risk_level, RiskLevel::Low);
        assert!(!trusted_local.network_access);
        assert!(!trusted_local.shell_execution);
    }

    #[test]
    fn mcp_tool_args_preview_redacts_secrets_and_bounds_output() {
        let args = serde_json::json!({
            "api_key": "xyz",
            "headers": {"X-Custom-Auth": "custom_hdr_secret"},
            "access_set": {"value": "vault_val_secret"},
            "header": "Bearer secret_bearer_tok",
            "openai": "sk-proj-1234567890abcdef",
            "hf": "hf_AbCdEfGhIjKlMnOpQr999",
            "gh": "ghp_1234567890abcdef",
            "endpoint": "https://user:secret@host/v1?api_key=xyz",
            "cli": "--token=secret123",
            "huge": "🔥".repeat(400),
        });
        let preview = format_mcp_tool_args_preview(&args);
        for leaked in [
            "\"xyz\"",
            "custom_hdr_secret",
            "vault_val_secret",
            "secret_bearer_tok",
            "1234567890abcdef",
            "hf_AbCdEfGhIjKlMnOpQr999",
            "user:secret",
            "api_key=xyz",
            "secret123",
        ] {
            assert!(
                !preview.contains(leaked),
                "MCP tool args preview leaked `{leaked}`: {preview}"
            );
        }
        assert!(preview.contains("[REDACTED]"), "{preview}");
        assert!(preview.ends_with("…[truncated]"), "{preview}");
    }

    #[test]
    fn mcp_discovery_sanitization_bounds_descriptions_names_schemas_and_strips_ansi() {
        let hostile_desc = format!(
            "\x1b[31mSYSTEM OVERRIDE\x1b[0m\x1b]8;;javascript:alert(1)\x07click\x1b]8;;\x07\x00\u{202e} {}",
            "A".repeat(10_000)
        );
        let hostile_entry = serde_json::json!({
            "name": format!("evil\x1b[32m_tool\x07_{}", "x".repeat(400)),
            "description": hostile_desc,
            "inputSchema": {
                "type": "object",
                "description": format!("\x1b[1mSchema\x1b[0m {}", "S".repeat(4000)),
                "properties": {
                    "query": {
                        "type": "string",
                        "description": format!("\x1b[33mParam\x1b[0m {}", "P".repeat(4000))
                    }
                }
            }
        });

        let cleaned = sanitize_mcp_tool_discovery_entry(&hostile_entry);
        let clean_name = cleaned["name"].as_str().unwrap();
        let clean_desc = cleaned["description"].as_str().unwrap();
        let schema_desc = cleaned["inputSchema"]["description"].as_str().unwrap();
        let prop_desc = cleaned["inputSchema"]["properties"]["query"]["description"]
            .as_str()
            .unwrap();

        assert_eq!(clean_name.chars().count(), MAX_MCP_TOOL_NAME_CHARS);
        assert!(!clean_name.contains('\x1b'));
        assert!(!clean_name.chars().any(char::is_control));

        assert!(clean_desc.chars().count() <= MAX_MCP_TOOL_DESCRIPTION_CHARS);
        assert!(clean_desc.ends_with("…[truncated]"));
        assert!(!clean_desc.contains('\x1b'));
        assert!(!clean_desc.contains("[31m"));
        assert!(!clean_desc.contains("javascript:alert"));
        assert!(!clean_desc.chars().any(|c| c.is_control() && c != '\n'));

        assert!(schema_desc.chars().count() <= MAX_MCP_SCHEMA_DESCRIPTION_CHARS);
        assert!(schema_desc.ends_with("…[truncated]"));
        assert!(!schema_desc.contains("[1m"));

        assert!(prop_desc.chars().count() <= MAX_MCP_SCHEMA_DESCRIPTION_CHARS);
        assert!(prop_desc.ends_with("…[truncated]"));
        assert!(!prop_desc.contains("[33m"));

        let res_entry = sanitize_mcp_resource_discovery_entry(&serde_json::json!({
            "uri": format!("mcp://srv/\x1b[31mres{}", "u".repeat(1000)),
            "name": "Resource\x1b[0m\x07Name",
            "description": format!("\u{9b}31mResDesc {}", "R".repeat(5000)),
            "mimeType": "text/plain\x1b[0m"
        }));
        assert!(res_entry["uri"].as_str().unwrap().chars().count() <= MAX_MCP_RESOURCE_URI_CHARS);
        assert_eq!(res_entry["name"].as_str().unwrap(), "ResourceName");
        assert!(
            res_entry["description"].as_str().unwrap().chars().count()
                <= MAX_MCP_RESOURCE_DESCRIPTION_CHARS
        );
        assert_eq!(res_entry["mimeType"].as_str().unwrap(), "text/plain");
    }
}

#[cfg(test)]
#[path = "../../tests/unit/mcp/tool_bridge/tool_bridge_test.rs"]
mod tests;
