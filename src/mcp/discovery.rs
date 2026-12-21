//! MCP tool discovery.
//!
//! Converts MCP tool schemas (JSON Schema format) into native Selfware tool schemas.

use anyhow::Result;
use tracing::{debug, info};

use super::client::{McpClient, McpListPaginationError};
use super::tool_bridge::{
    sanitize_mcp_discovery_description, sanitize_mcp_local_name_segment,
    sanitize_mcp_remote_tool_name, sanitize_mcp_schema, McpTool, MAX_MCP_SERVER_NAME_CHARS,
    MAX_MCP_TOOL_DESCRIPTION_CHARS, MAX_MCP_TOOL_NAME_CHARS,
};

/// Maximum total items accepted across paginated MCP `*/list` responses from a single server.
pub const MAX_MCP_TOOLS_TOTAL: usize = 2048;
/// Backwards-compatible alias for [`MAX_MCP_TOOLS_TOTAL`].
pub const MAX_MCP_DISCOVERED_TOOLS: usize = MAX_MCP_TOOLS_TOTAL;
/// Maximum number of `nextCursor` pages traversed for a single MCP `*/list` call.
pub const MAX_MCP_LIST_PAGES: usize = 64;
/// Maximum allowed byte length for an opaque MCP pagination cursor token.
pub const MAX_MCP_CURSOR_CHARS: usize = 4096;
/// Maximum aggregate wall-clock timeout across all `nextCursor` pages of a single MCP `*/list` call.
pub const MAX_MCP_LIST_AGGREGATE_TIMEOUT: std::time::Duration =
    std::time::Duration::from_secs(super::transport::DEFAULT_REQUEST_TIMEOUT_SECS);

/// Discover all tools from an MCP client and create McpTool wrappers.
pub async fn discover_tools(client: &std::sync::Arc<McpClient>) -> Result<Vec<McpTool>> {
    let tool_schemas = client.list_tools().await?;
    if tool_schemas.len() > MAX_MCP_DISCOVERED_TOOLS {
        return Err(McpListPaginationError::ItemCapExceeded {
            server: crate::api::usage::redact_and_bound_preview(client.server_name(), 120),
            method: "tools/list".to_string(),
            max_items: MAX_MCP_DISCOVERED_TOOLS,
            observed_items: tool_schemas.len(),
            has_next_cursor: false,
        }
        .into());
    }
    let mut tools = Vec::with_capacity(tool_schemas.len());
    let safe_server_seg =
        sanitize_mcp_local_name_segment(client.server_name(), MAX_MCP_SERVER_NAME_CHARS);

    for schema in tool_schemas {
        let raw_name = schema
            .get("name")
            .and_then(|n| n.as_str())
            .unwrap_or("unknown");
        let remote_name = sanitize_mcp_remote_tool_name(raw_name);
        let local_tool_seg = sanitize_mcp_local_name_segment(&remote_name, MAX_MCP_TOOL_NAME_CHARS);

        let raw_description = schema
            .get("description")
            .and_then(|d| d.as_str())
            .unwrap_or("No description");
        let clean_desc =
            sanitize_mcp_discovery_description(raw_description, MAX_MCP_TOOL_DESCRIPTION_CHARS);
        let description = if clean_desc.is_empty() {
            "No description".to_string()
        } else {
            clean_desc
        };
        let input_schema = schema
            .get("inputSchema")
            .map(sanitize_mcp_schema)
            .unwrap_or_else(|| serde_json::json!({"type": "object", "properties": {}}));

        debug!(
            "Discovered MCP tool: {} — {}",
            crate::api::usage::redact_and_bound_preview(&remote_name, 120),
            crate::api::usage::redact_and_bound_preview(&description, 200)
        );

        // Prefix MCP tool names with "mcp_<server>_" to avoid collisions
        let prefixed_name = format!("mcp_{safe_server_seg}_{local_tool_seg}");

        tools.push(McpTool::new(
            prefixed_name,
            description,
            input_schema,
            std::sync::Arc::clone(client),
            remote_name,
        ));
    }

    info!(
        "Discovered {} MCP tool(s) from server '{}'",
        tools.len(),
        crate::api::usage::redact_and_bound_preview(client.server_name(), 120)
    );

    Ok(tools)
}
