//! MCP tool bridge: adapts MCP tools to the native Tool trait.

use anyhow::Result;
use async_trait::async_trait;
use serde_json::Value;
use std::sync::Arc;
use tracing::debug;

use super::client::McpClient;
use crate::tools::Tool;

/// An MCP tool that implements the native Tool trait.
///
/// Forwards `execute()` calls to the MCP server via `McpClient::call_tool()`.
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
        Self {
            name,
            description,
            schema,
            client,
            remote_name,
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
}

#[cfg(test)]
#[path = "../../tests/unit/mcp/tool_bridge/tool_bridge_test.rs"]
mod tests;
