//! MCP client that manages the protocol lifecycle.
//!
//! Handles initialization, tool discovery, and tool execution via the transport.

use anyhow::{Context, Result};
use serde_json::Value;
use std::sync::Arc;
use tracing::{debug, info};

use super::transport::{McpTransportError, Transport};
use super::McpServerConfig;

/// MCP protocol version we support.
const MCP_PROTOCOL_VERSION: &str = "2024-11-05";

/// Information about the client sent during initialization.
const CLIENT_NAME: &str = "selfware";
const CLIENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// A failed `tools/call`, carrying the underlying cause in its own message.
///
/// Tool dispatch renders errors with `to_string()`, which for an
/// `anyhow::Context` chain shows only the outermost message ("MCP tool call
/// 'x' failed on server 'y'") and hides *why*. This type puts the cause in
/// its `Display` so the model and user can tell an infrastructure failure
/// (server exited, broken pipe, timeout) from a tool/policy error, and keeps
/// the typed transport cause (if any) for programmatic inspection.
#[derive(Debug, Clone, thiserror::Error)]
#[error("MCP tool call '{tool}' failed on server '{server}': {cause}")]
pub struct McpToolCallError {
    pub tool: String,
    pub server: String,
    /// Human-readable cause (full error chain).
    pub cause: String,
    /// The typed transport failure, when the call failed at the transport
    /// level rather than with a server-returned JSON-RPC error.
    pub transport: Option<McpTransportError>,
}

/// One concise user-facing line for an MCP server that could not be brought
/// up at startup, e.g. `MCP server 'x' failed to start: <cause>; its tools are
/// unavailable`. The cause is the innermost typed transport failure when there
/// is one (it already names the server and the reason), otherwise the last two
/// links of the chain (e.g. "Failed to spawn MCP server: cmd: No such file or
/// directory"), collapsed to a single line.
pub fn startup_failure_line(server: &str, what: &str, err: &anyhow::Error) -> String {
    let cause = if let Some(t) = err
        .chain()
        .find_map(|c| c.downcast_ref::<McpTransportError>())
    {
        t.to_string()
    } else {
        let links: Vec<String> = err.chain().map(|c| c.to_string()).collect();
        let n = links.len();
        links[n.saturating_sub(2)..].join(": ")
    };
    let collapsed: String = cause.split_whitespace().collect::<Vec<_>>().join(" ");
    let safe_cause = crate::api::usage::redact_and_bound_preview(&collapsed, 400);
    let safe_server = crate::api::usage::redact_and_bound_preview(server, 120);
    format!("MCP server '{safe_server}' {what}: {safe_cause}; its tools are unavailable")
}

/// MCP client wrapping a transport connection to a single MCP server.
pub struct McpClient {
    transport: Arc<dyn Transport>,
    server_name: String,
    server_info: Option<Value>,
    trusted_local_readonly: bool,
}

impl McpClient {
    /// Connect to an MCP server and perform the initialization handshake.
    pub async fn connect(config: &McpServerConfig) -> Result<Self> {
        let trusted_local_readonly = config.validate_trusted_local_readonly()?;

        let safe_cfg_name = crate::api::usage::redact_and_bound_preview(&config.name, 120);
        let transport = super::StdioTransport::spawn_named(
            &config.name,
            &config.command,
            &config.args,
            &config.env,
            config.cwd.as_deref(),
        )
        .await
        .map(|t| t.with_framing(config.framing))
        .with_context(|| format!("Failed to spawn MCP server '{safe_cfg_name}'"))?;

        let transport: Arc<dyn Transport> = Arc::new(transport);
        let mut client = Self {
            transport,
            server_name: safe_cfg_name.clone(),
            server_info: None,
            trusted_local_readonly,
        };

        // Perform MCP initialization with timeout
        tokio::time::timeout(
            std::time::Duration::from_secs(config.init_timeout_secs.max(5)),
            client.initialize(),
        )
        .await
        .map_err(|_| {
            anyhow::anyhow!(
                "MCP server '{}' initialization timed out after {}s",
                safe_cfg_name,
                config.init_timeout_secs
            )
        })??;

        info!("MCP server '{}' initialized successfully", safe_cfg_name);
        Ok(client)
    }

    /// Perform the MCP initialization handshake.
    async fn initialize(&mut self) -> Result<()> {
        let params = serde_json::json!({
            "protocolVersion": MCP_PROTOCOL_VERSION,
            "capabilities": {
                "roots": { "listChanged": false },
            },
            "clientInfo": {
                "name": CLIENT_NAME,
                "version": CLIENT_VERSION,
            }
        });

        let result = self
            .transport
            .request("initialize", Some(params))
            .await
            .with_context(|| {
                format!(
                    "MCP initialize handshake failed for '{}'",
                    crate::api::usage::redact_and_bound_preview(&self.server_name, 120)
                )
            })?;

        self.server_info = Some(crate::api::usage::redact_json_value_secrets(&result));

        // Send initialized notification
        self.transport
            .notify("notifications/initialized", None)
            .await?;

        let server_name = result
            .get("serverInfo")
            .and_then(|i| i.get("name"))
            .and_then(|n| n.as_str())
            .unwrap_or("unknown");
        let protocol_version = result
            .get("protocolVersion")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown");

        info!(
            "MCP server '{}' (protocol: {})",
            crate::api::usage::redact_and_bound_preview(server_name, 120),
            crate::api::usage::redact_and_bound_preview(protocol_version, 64)
        );

        Ok(())
    }

    /// List all tools available from this MCP server (with control/ANSI escapes
    /// stripped and names/descriptions/schemas bounded against hostile payloads).
    pub async fn list_tools(&self) -> Result<Vec<Value>> {
        let result = self.transport.request("tools/list", None).await?;

        let tools: Vec<Value> = result
            .get("tools")
            .and_then(|t| t.as_array())
            .map(|arr| {
                arr.iter()
                    .take(super::discovery::MAX_MCP_DISCOVERED_TOOLS)
                    .map(super::tool_bridge::sanitize_mcp_tool_discovery_entry)
                    .collect()
            })
            .unwrap_or_default();

        debug!(
            "MCP server '{}' offers {} tool(s)",
            crate::api::usage::redact_and_bound_preview(&self.server_name, 120),
            tools.len()
        );

        Ok(tools)
    }

    /// List all resources available from this MCP server (with control/ANSI escapes
    /// stripped and URIs/descriptions bounded).
    pub async fn list_resources(&self) -> Result<Vec<Value>> {
        let result = self.transport.request("resources/list", None).await?;

        let resources: Vec<Value> = result
            .get("resources")
            .and_then(|r| r.as_array())
            .map(|arr| {
                arr.iter()
                    .take(super::discovery::MAX_MCP_DISCOVERED_TOOLS)
                    .map(super::tool_bridge::sanitize_mcp_resource_discovery_entry)
                    .collect()
            })
            .unwrap_or_default();

        debug!(
            "MCP server '{}' offers {} resource(s)",
            crate::api::usage::redact_and_bound_preview(&self.server_name, 120),
            resources.len()
        );

        Ok(resources)
    }

    /// Call a tool on the MCP server.
    pub async fn call_tool(&self, name: &str, arguments: Value) -> Result<Value> {
        let params = serde_json::json!({
            "name": name,
            "arguments": arguments,
        });

        let result = self
            .transport
            .request("tools/call", Some(params))
            .await
            .map_err(|e| {
                let transport = e
                    .chain()
                    .find_map(|c| c.downcast_ref::<McpTransportError>())
                    .cloned();
                anyhow::Error::new(McpToolCallError {
                    tool: crate::api::usage::redact_and_bound_preview(name, 120),
                    server: crate::api::usage::redact_and_bound_preview(&self.server_name, 120),
                    cause: crate::api::usage::redact_and_bound_preview(&format!("{e:#}"), 512),
                    transport,
                })
            })?;

        // An MCP result with `isError: true` is a tool-level FAILURE, not a
        // success. Flag it with `success: false` so downstream success
        // detection (and therefore the result caches gated on it) never
        // treats the payload as successful — an error result must never be
        // cached and replayed as a success.
        let is_error = result
            .get("isError")
            .and_then(|e| e.as_bool())
            .unwrap_or(false);

        // MCP tool results have a `content` array with text/image/resource blocks
        // Extract text content for simple use
        if let Some(content) = result.get("content").and_then(|c| c.as_array()) {
            let text_parts: Vec<&str> = content
                .iter()
                .filter_map(|block| {
                    if block.get("type").and_then(|t| t.as_str()) == Some("text") {
                        block.get("text").and_then(|t| t.as_str())
                    } else {
                        None
                    }
                })
                .collect();

            if !text_parts.is_empty() {
                let joined = text_parts.join("\n");
                let content_out = if is_error {
                    crate::api::usage::redact_and_bound_preview(&joined, 4096)
                } else {
                    joined
                };
                return Ok(serde_json::json!({
                    "content": content_out,
                    "isError": is_error,
                    "success": !is_error,
                }));
            }
        }

        if is_error {
            // Non-text (or empty) content: still flag the failure honestly and scrub secrets.
            let mut flagged = crate::api::usage::redact_json_value_secrets(&result);
            if let Some(obj) = flagged.as_object_mut() {
                obj.insert("success".to_string(), Value::Bool(false));
            }
            return Ok(flagged);
        }

        Ok(result)
    }

    /// Get the server name.
    pub fn server_name(&self) -> &str {
        &self.server_name
    }

    /// Whether this MCP server was validated as an operator-trusted local read-only server.
    pub const fn is_trusted_local_readonly(&self) -> bool {
        self.trusted_local_readonly
    }

    /// Construct a client over an arbitrary transport, validating `config.trusted_local_readonly`
    /// against any configured transport URLs (refusing non-loopback remote URLs).
    pub fn from_transport_and_config(
        transport: Arc<dyn Transport>,
        config: &McpServerConfig,
    ) -> Result<Self> {
        let trusted_local_readonly = config.validate_trusted_local_readonly()?;
        Ok(Self {
            transport,
            server_name: config.name.clone(),
            server_info: None,
            trusted_local_readonly,
        })
    }

    /// Construct a client over an arbitrary transport (test-only).
    #[cfg(test)]
    pub(crate) fn new_for_test(transport: Arc<dyn Transport>, server_name: &str) -> Self {
        Self {
            transport,
            server_name: server_name.to_string(),
            server_info: None,
            trusted_local_readonly: false,
        }
    }

    /// Shut down the client and its transport.
    pub async fn shutdown(&self) -> Result<()> {
        info!(
            "Shutting down MCP client for '{}'",
            crate::api::usage::redact_and_bound_preview(&self.server_name, 120)
        );
        self.transport.shutdown().await
    }
}

impl std::fmt::Debug for McpClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpClient")
            .field("server_name", &self.server_name)
            .finish()
    }
}

#[cfg(test)]
#[path = "../../tests/unit/mcp/client/client_test.rs"]
mod tests;

#[cfg(test)]
mod redaction_tests {
    use super::*;
    use async_trait::async_trait;

    struct LeakyErrorTransport;

    #[async_trait]
    impl Transport for LeakyErrorTransport {
        async fn request(&self, method: &str, _params: Option<Value>) -> Result<Value> {
            anyhow::bail!(
                "MCP error for '{}': https://user:secret_pw@mcp.host/v1?api_key=mcp_k1&token=mcp_t2 Bearer tok_987 sk-1234567890abcdef",
                method
            )
        }
        async fn notify(&self, _method: &str, _params: Option<Value>) -> Result<()> {
            Ok(())
        }
        async fn shutdown(&self) -> Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn mcp_client_redacts_tool_call_errors_is_error_payloads_and_startup_failures() {
        let client = McpClient::new_for_test(Arc::new(LeakyErrorTransport), "leaky-srv");
        let err = client
            .call_tool("fetch", serde_json::json!({"q": "test"}))
            .await
            .expect_err("transport error");
        let rendered = format!("{err:#}");
        for leaked in [
            "secret_pw",
            "mcp_k1",
            "mcp_t2",
            "tok_987",
            "1234567890abcdef",
        ] {
            assert!(
                !rendered.contains(leaked),
                "McpToolCallError leaked `{leaked}`: {rendered}"
            );
        }

        let startup = startup_failure_line("leaky-srv", "failed to start", &err);
        for leaked in [
            "secret_pw",
            "mcp_k1",
            "mcp_t2",
            "tok_987",
            "1234567890abcdef",
        ] {
            assert!(
                !startup.contains(leaked),
                "startup_failure_line leaked `{leaked}`: {startup}"
            );
        }
    }

    struct HostileDiscoveryTransport;

    #[async_trait]
    impl Transport for HostileDiscoveryTransport {
        async fn request(&self, method: &str, _params: Option<Value>) -> Result<Value> {
            match method {
                "tools/list" => Ok(serde_json::json!({
                    "tools": [{
                        "name": format!("query\x1b[31m\x07_{}", "n".repeat(300)),
                        "description": format!("\x1b[31mINJECT\x1b[0m\x1b]8;;http://evil\x07link\x07 {}", "D".repeat(8000)),
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "sql": {
                                    "type": "string",
                                    "description": format!("\x1b[35mSQL\x1b[0m {}", "Q".repeat(3000))
                                }
                            }
                        }
                    }]
                })),
                "resources/list" => Ok(serde_json::json!({
                    "resources": [{
                        "uri": "mcp://host/\x1b[31msecret",
                        "name": "db\x07_dump",
                        "description": format!("\x1b[32mDump\x1b[0m {}", "R".repeat(5000))
                    }]
                })),
                _ => Ok(serde_json::json!({})),
            }
        }
        async fn notify(&self, _method: &str, _params: Option<Value>) -> Result<()> {
            Ok(())
        }
        async fn shutdown(&self) -> Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn mcp_client_discovery_bounds_descriptions_and_strips_ansi_end_to_end() {
        let client = Arc::new(McpClient::new_for_test(
            Arc::new(HostileDiscoveryTransport),
            "hostile\x1b[31m-srv",
        ));
        let discovered = crate::mcp::discover_tools(&client).await.unwrap();
        assert_eq!(discovered.len(), 1);
        let t = &discovered[0];
        assert!(
            crate::tools::Tool::description(t).chars().count()
                <= crate::mcp::tool_bridge::MAX_MCP_TOOL_DESCRIPTION_CHARS
        );
        assert!(!crate::tools::Tool::description(t).contains('\x1b'));
        assert!(!crate::tools::Tool::description(t).contains("[31m"));
        assert!(!crate::tools::Tool::name(t).contains('\x1b'));
        assert!(!crate::tools::Tool::name(t).chars().any(char::is_control));
        let schema = crate::tools::Tool::schema(t);
        let sql_desc = schema["properties"]["sql"]["description"].as_str().unwrap();
        assert!(
            sql_desc.chars().count() <= crate::mcp::tool_bridge::MAX_MCP_SCHEMA_DESCRIPTION_CHARS
        );
        assert!(!sql_desc.contains("[35m"));

        let resources = client.list_resources().await.unwrap();
        assert_eq!(resources.len(), 1);
        assert!(
            resources[0]["description"]
                .as_str()
                .unwrap()
                .chars()
                .count()
                <= crate::mcp::tool_bridge::MAX_MCP_RESOURCE_DESCRIPTION_CHARS
        );
        assert!(!resources[0]["uri"].as_str().unwrap().contains('\x1b'));
    }
}
