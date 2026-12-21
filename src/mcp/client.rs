//! MCP client that manages the protocol lifecycle.
//!
//! Handles initialization, tool discovery, and tool execution via the transport.

use anyhow::{Context, Result};
use base64::Engine as _;
use serde_json::Value;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Mutex, RwLock};
use tracing::{debug, info, warn};

use super::transport::{McpTransportError, Transport};
use super::McpServerConfig;
use crate::supervision::circuit_breaker::{
    CircuitBreaker, CircuitBreakerConfig, CircuitBreakerError, CircuitState,
};

/// MCP protocol version we support.
const MCP_PROTOCOL_VERSION: &str = "2024-11-05";

/// Information about the client sent during initialization.
const CLIENT_NAME: &str = "selfware";
const CLIENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Maximum `"image"` blocks extracted from a single MCP `tools/call` response.
const MAX_MCP_IMAGE_BLOCKS: usize = 8;
/// Maximum decoded byte size per MCP `"image"` block (20 MiB, matching `tools::vision`).
const MAX_MCP_IMAGE_BYTES: usize = 20 * 1024 * 1024;

/// Default circuit breaker parameters for MCP server crash-respawn protection.
const DEFAULT_MCP_CB_FAILURE_THRESHOLD: u32 = 3;
const DEFAULT_MCP_CB_SUCCESS_THRESHOLD: u32 = 1;
const DEFAULT_MCP_CB_RESET_TIMEOUT_SECS: u64 = 30;

fn default_mcp_circuit_breaker_config() -> CircuitBreakerConfig {
    CircuitBreakerConfig {
        failure_threshold: DEFAULT_MCP_CB_FAILURE_THRESHOLD,
        success_threshold: DEFAULT_MCP_CB_SUCCESS_THRESHOLD,
        reset_timeout: Duration::from_secs(DEFAULT_MCP_CB_RESET_TIMEOUT_SECS),
        half_open_max_requests: 1,
    }
}

fn is_circuit_breaker_transport_error(err: &McpTransportError) -> bool {
    matches!(
        err,
        McpTransportError::ServerExited { .. }
            | McpTransportError::BrokenPipe { .. }
            | McpTransportError::ReadFailed { .. }
            | McpTransportError::WriteFailed { .. }
    )
}

/// Canonical diagnostic prefix returned when a non-idempotent `tools/call` fails at the
/// transport layer after the JSON-RPC request frame has already been dispatched.
pub const MCP_POST_DISPATCH_NO_REPLAY_MSG: &str =
    "MCP tool call failed after request dispatch; not replaying non-idempotent call";

fn sanitize_filename_token(raw: &str, max_len: usize) -> String {
    let clean: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .take(max_len)
        .collect();
    let trimmed = clean.trim_matches('_');
    if trimmed.is_empty() {
        "mcp".to_string()
    } else {
        trimmed.to_string()
    }
}

fn image_ext_for_mime(mime: &str) -> &'static str {
    match mime.trim().to_ascii_lowercase().as_str() {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "image/bmp" => "bmp",
        _ => "png",
    }
}

fn persist_mcp_image_bytes(
    server_name: &str,
    tool_name: &str,
    ext: &str,
    bytes: &[u8],
) -> Result<std::path::PathBuf> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let dir = crate::tools::screen_capture::screenshot_session_dir();
    std::fs::create_dir_all(&dir)
        .with_context(|| format!("Failed to create MCP screenshot dir {}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
    let srv = sanitize_filename_token(server_name, 24);
    let tool = sanitize_filename_token(tool_name, 32);
    let stamp = chrono::Utc::now().format("%Y%m%dT%H%M%S%3f");
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let path = dir.join(format!("mcp-{srv}-{tool}-{stamp}-{seq}.{ext}"));
    crate::session::checkpoint::write_bytes_atomically(&path, bytes, 0o600)
        .with_context(|| format!("Failed to persist MCP image to {}", path.display()))?;
    Ok(path)
}

/// Extract MCP `"image"` content blocks (`data` base64 + `mimeType`), validate and
/// persist valid images into the bounded session screenshot directory, and return
/// structured metadata objects (`mime_type`, `path`, `sha256`, `bytes`, `persisted`)
/// so downstream tools (`vision_analyze`, `VisualObservation`, `CalibratedVisualJudge`)
/// can consume them without losing screenshot evidence or flooding model context.
fn extract_and_persist_mcp_image_blocks(
    content: &[Value],
    server_name: &str,
    tool_name: &str,
) -> Vec<Value> {
    let mut images = Vec::new();
    for block in content {
        if block.get("type").and_then(Value::as_str) != Some("image") {
            continue;
        }
        if images.len() >= MAX_MCP_IMAGE_BLOCKS {
            break;
        }
        let mime_raw = block
            .get("mimeType")
            .or_else(|| block.get("mime_type"))
            .and_then(Value::as_str)
            .unwrap_or("image/png");
        let safe_mime = crate::api::usage::redact_and_bound_preview(mime_raw, 64);
        let Some(raw_data) = block.get("data").and_then(Value::as_str) else {
            images.push(serde_json::json!({
                "mime_type": safe_mime,
                "persisted": false,
                "error": "missing_image_data"
            }));
            continue;
        };

        let payload = if let Some(rest) = raw_data.trim().strip_prefix("data:") {
            rest.split_once(";base64,")
                .map(|(_, p)| p)
                .unwrap_or(raw_data.trim())
        } else {
            raw_data.trim()
        };
        let compact: String = payload.chars().filter(|c| !c.is_whitespace()).collect();
        // Fast upper-bound check before allocating full decoded buffer.
        if compact.len() > (MAX_MCP_IMAGE_BYTES / 3 + 2) * 4 {
            images.push(serde_json::json!({
                "mime_type": safe_mime,
                "persisted": false,
                "error": format!("image_exceeds_max_bytes:{}", MAX_MCP_IMAGE_BYTES)
            }));
            continue;
        }
        let bytes = match base64::engine::general_purpose::STANDARD.decode(&compact) {
            Ok(b) if b.len() <= MAX_MCP_IMAGE_BYTES => b,
            Ok(b) => {
                images.push(serde_json::json!({
                    "mime_type": safe_mime,
                    "persisted": false,
                    "bytes": b.len(),
                    "error": format!("image_exceeds_max_bytes:{}", MAX_MCP_IMAGE_BYTES)
                }));
                continue;
            }
            Err(_) => {
                images.push(serde_json::json!({
                    "mime_type": safe_mime,
                    "persisted": false,
                    "error": "invalid_base64"
                }));
                continue;
            }
        };
        if let Err(err) = crate::tools::vision::validate_image_magic(&bytes, "mcp_image_block") {
            images.push(serde_json::json!({
                "mime_type": safe_mime,
                "persisted": false,
                "bytes": bytes.len(),
                "error": crate::api::usage::redact_and_bound_preview(&err.to_string(), 160)
            }));
            continue;
        }
        let sha256 = crate::testing::visual_observation::sha256_hex(&bytes);
        let ext = image_ext_for_mime(&safe_mime);
        match persist_mcp_image_bytes(server_name, tool_name, ext, &bytes) {
            Ok(path) => {
                images.push(serde_json::json!({
                    "mime_type": safe_mime,
                    "path": path.to_string_lossy(),
                    "sha256": sha256,
                    "bytes": bytes.len(),
                    "persisted": true
                }));
            }
            Err(err) => {
                images.push(serde_json::json!({
                    "mime_type": safe_mime,
                    "sha256": sha256,
                    "bytes": bytes.len(),
                    "persisted": false,
                    "error": crate::api::usage::redact_and_bound_preview(&err.to_string(), 160)
                }));
            }
        }
    }
    images
}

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

/// Typed fail-closed pagination error for MCP `*/list` discovery methods
/// (`tools/list`, `resources/list`, `resources/templates/list`, `prompts/list`).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum McpListPaginationError {
    #[error("MCP server '{server}' returned invalid '{method}' payload: {detail}")]
    InvalidPayload {
        server: String,
        method: String,
        detail: String,
    },
    #[error(
        "MCP server '{server}' returned invalid nextCursor on '{method}' page {page}: {detail}"
    )]
    InvalidCursor {
        server: String,
        method: String,
        page: usize,
        detail: String,
    },
    #[error("MCP server '{server}' returned repeated nextCursor '{cursor}' on '{method}' page {page} (pagination cycle refused)")]
    RepeatedCursor {
        server: String,
        method: String,
        page: usize,
        cursor: String,
    },
    #[error("MCP server '{server}' '{method}' exceeded safety cap of {max_items} items (observed {observed_items}, remaining nextCursor={has_next_cursor}); refusing truncated list")]
    ItemCapExceeded {
        server: String,
        method: String,
        max_items: usize,
        observed_items: usize,
        has_next_cursor: bool,
    },
    #[error("MCP server '{server}' '{method}' exceeded safety cap of {max_pages} pagination pages ({collected_items} items collected with nextCursor still present); refusing truncated list")]
    PageCapExceeded {
        server: String,
        method: String,
        max_pages: usize,
        collected_items: usize,
    },
    #[error("MCP server '{server}' '{method}' pagination timed out after aggregate deadline of {timeout_ms}ms on page {page} ({collected_items} items collected); refusing stalled list")]
    AggregateTimeoutExceeded {
        server: String,
        method: String,
        page: usize,
        timeout_ms: u64,
        collected_items: usize,
    },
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
    transport: RwLock<Arc<dyn Transport>>,
    server_config: Option<McpServerConfig>,
    circuit_breaker: CircuitBreaker,
    respawn_lock: Mutex<()>,
    server_name: String,
    server_info: RwLock<Option<Value>>,
    trusted_local_readonly: bool,
    list_aggregate_timeout: Duration,
}

impl McpClient {
    /// Connect to an MCP server and perform the initialization handshake.
    pub async fn connect(config: &McpServerConfig) -> Result<Self> {
        Self::connect_with_circuit_breaker(config, default_mcp_circuit_breaker_config()).await
    }

    /// Connect to an MCP server with an explicit [`CircuitBreakerConfig`] governing
    /// crash-respawn fail-closed thresholds and half-open recovery timing.
    pub async fn connect_with_circuit_breaker(
        config: &McpServerConfig,
        cb_config: CircuitBreakerConfig,
    ) -> Result<Self> {
        let trusted_local_readonly = config.validate_trusted_local_readonly()?;

        let safe_cfg_name = crate::api::usage::redact_and_bound_preview(&config.name, 120);
        let (transport, server_info) = Self::spawn_and_initialize(config, &safe_cfg_name).await?;

        let client = Self {
            transport: RwLock::new(transport),
            server_config: Some(config.clone()),
            circuit_breaker: CircuitBreaker::new(cb_config),
            respawn_lock: Mutex::new(()),
            server_name: safe_cfg_name.clone(),
            server_info: RwLock::new(Some(server_info)),
            trusted_local_readonly,
            list_aggregate_timeout: super::discovery::MAX_MCP_LIST_AGGREGATE_TIMEOUT,
        };

        info!("MCP server '{}' initialized successfully", safe_cfg_name);
        Ok(client)
    }

    async fn spawn_and_initialize(
        config: &McpServerConfig,
        safe_cfg_name: &str,
    ) -> Result<(Arc<dyn Transport>, Value)> {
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
        let server_info = tokio::time::timeout(
            Duration::from_secs(config.init_timeout_secs.max(5)),
            Self::initialize_transport(&transport, safe_cfg_name),
        )
        .await
        .map_err(|_| {
            anyhow::anyhow!(
                "MCP server '{}' initialization timed out after {}s",
                safe_cfg_name,
                config.init_timeout_secs
            )
        })??;

        Ok((transport, server_info))
    }

    /// Perform the MCP initialization handshake on `transport`.
    async fn initialize_transport(
        transport: &Arc<dyn Transport>,
        server_name_label: &str,
    ) -> Result<Value> {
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

        let result = transport
            .request("initialize", Some(params))
            .await
            .with_context(|| {
                format!(
                    "MCP initialize handshake failed for '{}'",
                    crate::api::usage::redact_and_bound_preview(server_name_label, 120)
                )
            })?;

        let redacted_info = crate::api::usage::redact_json_value_secrets(&result);

        // Send initialized notification
        transport.notify("notifications/initialized", None).await?;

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

        Ok(redacted_info)
    }

    /// Respawn and re-initialize the child MCP server transport when `failed_transport`
    /// has died. Uses `respawn_lock` so concurrent callers share one clean respawn.
    async fn respawn_transport(
        &self,
        failed_transport: &Arc<dyn Transport>,
    ) -> Result<Arc<dyn Transport>> {
        let _guard = self.respawn_lock.lock().await;
        {
            let current = self.transport.read().await;
            if !Arc::ptr_eq(&current, failed_transport) && !current.is_dead() {
                return Ok(Arc::clone(&current));
            }
        }
        let Some(ref config) = self.server_config else {
            anyhow::bail!(
                "MCP server '{}' cannot be respawned without McpServerConfig",
                self.server_name
            );
        };
        warn!(
            "MCP server '{}' transport died; attempting auto-respawn and re-initialize",
            self.server_name
        );
        let (fresh_transport, fresh_info) =
            Self::spawn_and_initialize(config, &self.server_name).await?;
        {
            let mut slot = self.transport.write().await;
            *slot = Arc::clone(&fresh_transport);
        }
        {
            let mut info_slot = self.server_info.write().await;
            *info_slot = Some(fresh_info);
        }
        info!(
            "MCP server '{}' respawned and re-initialized",
            self.server_name
        );
        Ok(fresh_transport)
    }

    /// Current circuit-breaker state for crash-respawn protection.
    pub fn circuit_state(&self) -> CircuitState {
        self.circuit_breaker.current_state()
    }

    /// Override the aggregate wall-clock timeout budget applied across all `nextCursor`
    /// pages of a single `*/list` call (default: [`super::discovery::MAX_MCP_LIST_AGGREGATE_TIMEOUT`]).
    pub fn with_list_aggregate_timeout(mut self, timeout: Duration) -> Self {
        self.list_aggregate_timeout = timeout;
        self
    }

    async fn list_paginated_with_limits<F>(
        &self,
        method: &'static str,
        items_key: &'static str,
        max_items: usize,
        max_pages: usize,
        sanitize_entry: F,
    ) -> Result<Vec<Value>>
    where
        F: Fn(&Value) -> Value,
    {
        let aggregate_budget = self.list_aggregate_timeout;
        let timeout_ms = aggregate_budget.as_millis().min(u128::from(u64::MAX)) as u64;
        let deadline = tokio::time::Instant::now() + aggregate_budget;
        let safe_server = crate::api::usage::redact_and_bound_preview(&self.server_name, 120);

        let mut transport = Arc::clone(&*self.transport.read().await);
        if transport.is_dead() && self.server_config.is_some() {
            let Some(rem_respawn) = deadline
                .checked_duration_since(tokio::time::Instant::now())
                .filter(|d| !d.is_zero())
            else {
                return Err(McpListPaginationError::AggregateTimeoutExceeded {
                    server: safe_server,
                    method: method.to_string(),
                    page: 1,
                    timeout_ms,
                    collected_items: 0,
                }
                .into());
            };
            transport =
                match tokio::time::timeout(rem_respawn, self.respawn_transport(&transport)).await {
                    Ok(res) => res?,
                    Err(_) => {
                        return Err(McpListPaginationError::AggregateTimeoutExceeded {
                            server: safe_server,
                            method: method.to_string(),
                            page: 1,
                            timeout_ms,
                            collected_items: 0,
                        }
                        .into());
                    }
                };
        }

        let mut collected: Vec<Value> = Vec::new();
        let mut seen_cursors = std::collections::HashSet::new();
        let mut cursor: Option<String> = None;
        let mut page: usize = 0;

        loop {
            page = page.saturating_add(1);
            let Some(remaining) = deadline
                .checked_duration_since(tokio::time::Instant::now())
                .filter(|d| !d.is_zero())
            else {
                return Err(McpListPaginationError::AggregateTimeoutExceeded {
                    server: safe_server,
                    method: method.to_string(),
                    page,
                    timeout_ms,
                    collected_items: collected.len(),
                }
                .into());
            };
            let params = cursor.as_ref().map(|c| serde_json::json!({ "cursor": c }));
            let result =
                match tokio::time::timeout(remaining, transport.request(method, params)).await {
                    Ok(res) => res?,
                    Err(_) => {
                        return Err(McpListPaginationError::AggregateTimeoutExceeded {
                            server: safe_server,
                            method: method.to_string(),
                            page,
                            timeout_ms,
                            collected_items: collected.len(),
                        }
                        .into());
                    }
                };

            let page_items: &[Value] = match result.get(items_key) {
                Some(Value::Array(arr)) => arr.as_slice(),
                None | Some(Value::Null) => &[],
                Some(_) => {
                    return Err(McpListPaginationError::InvalidPayload {
                        server: safe_server,
                        method: method.to_string(),
                        detail: format!("field '{items_key}' must be a JSON array"),
                    }
                    .into());
                }
            };

            let next_cursor = match result.get("nextCursor") {
                None | Some(Value::Null) => None,
                Some(Value::String(raw)) => {
                    if raw.trim().is_empty() {
                        return Err(McpListPaginationError::InvalidCursor {
                            server: safe_server,
                            method: method.to_string(),
                            page,
                            detail: "nextCursor must not be empty or whitespace".to_string(),
                        }
                        .into());
                    }
                    if raw.len() > super::discovery::MAX_MCP_CURSOR_CHARS {
                        return Err(McpListPaginationError::InvalidCursor {
                            server: safe_server,
                            method: method.to_string(),
                            page,
                            detail: format!(
                                "nextCursor byte length {} exceeds max {}",
                                raw.len(),
                                super::discovery::MAX_MCP_CURSOR_CHARS
                            ),
                        }
                        .into());
                    }
                    Some(raw.clone())
                }
                Some(_) => {
                    return Err(McpListPaginationError::InvalidCursor {
                        server: safe_server,
                        method: method.to_string(),
                        page,
                        detail: "nextCursor must be a string when present".to_string(),
                    }
                    .into());
                }
            };

            let new_total = collected.len().saturating_add(page_items.len());
            if new_total > max_items || (new_total == max_items && next_cursor.is_some()) {
                return Err(McpListPaginationError::ItemCapExceeded {
                    server: safe_server,
                    method: method.to_string(),
                    max_items,
                    observed_items: new_total,
                    has_next_cursor: next_cursor.is_some(),
                }
                .into());
            }

            collected.extend(page_items.iter().map(&sanitize_entry));

            let Some(next) = next_cursor else {
                break;
            };

            if !seen_cursors.insert(next.clone()) {
                return Err(McpListPaginationError::RepeatedCursor {
                    server: safe_server,
                    method: method.to_string(),
                    page,
                    cursor: crate::api::usage::redact_and_bound_preview(&next, 120),
                }
                .into());
            }

            if page >= max_pages {
                return Err(McpListPaginationError::PageCapExceeded {
                    server: safe_server,
                    method: method.to_string(),
                    max_pages,
                    collected_items: collected.len(),
                }
                .into());
            }

            cursor = Some(next);
        }

        Ok(collected)
    }

    /// List all tools available from this MCP server across all `nextCursor` pages
    /// (with control/ANSI escapes stripped, names/descriptions/schemas bounded against
    /// hostile payloads, and fail-closed cycle/cap enforcement).
    pub async fn list_tools(&self) -> Result<Vec<Value>> {
        let tools = self
            .list_paginated_with_limits(
                "tools/list",
                "tools",
                super::discovery::MAX_MCP_TOOLS_TOTAL,
                super::discovery::MAX_MCP_LIST_PAGES,
                super::tool_bridge::sanitize_mcp_tool_discovery_entry,
            )
            .await?;

        debug!(
            "MCP server '{}' offers {} tool(s)",
            crate::api::usage::redact_and_bound_preview(&self.server_name, 120),
            tools.len()
        );

        Ok(tools)
    }

    /// List all resources available from this MCP server across all `nextCursor` pages
    /// (with control/ANSI escapes stripped, URIs/descriptions bounded, and fail-closed
    /// cycle/cap enforcement).
    pub async fn list_resources(&self) -> Result<Vec<Value>> {
        let resources = self
            .list_paginated_with_limits(
                "resources/list",
                "resources",
                super::discovery::MAX_MCP_TOOLS_TOTAL,
                super::discovery::MAX_MCP_LIST_PAGES,
                super::tool_bridge::sanitize_mcp_resource_discovery_entry,
            )
            .await?;

        debug!(
            "MCP server '{}' offers {} resource(s)",
            crate::api::usage::redact_and_bound_preview(&self.server_name, 120),
            resources.len()
        );

        Ok(resources)
    }

    /// List all resource templates available from this MCP server across all `nextCursor`
    /// pages (with control/ANSI escapes stripped, URI templates/descriptions bounded, and
    /// fail-closed cycle/cap enforcement).
    pub async fn list_resource_templates(&self) -> Result<Vec<Value>> {
        let templates = self
            .list_paginated_with_limits(
                "resources/templates/list",
                "resourceTemplates",
                super::discovery::MAX_MCP_TOOLS_TOTAL,
                super::discovery::MAX_MCP_LIST_PAGES,
                super::tool_bridge::sanitize_mcp_resource_template_discovery_entry,
            )
            .await?;

        debug!(
            "MCP server '{}' offers {} resource template(s)",
            crate::api::usage::redact_and_bound_preview(&self.server_name, 120),
            templates.len()
        );

        Ok(templates)
    }

    /// List all prompts available from this MCP server across all `nextCursor` pages
    /// (with control/ANSI escapes stripped, names/descriptions/arguments bounded, and
    /// fail-closed cycle/cap enforcement).
    pub async fn list_prompts(&self) -> Result<Vec<Value>> {
        let prompts = self
            .list_paginated_with_limits(
                "prompts/list",
                "prompts",
                super::discovery::MAX_MCP_TOOLS_TOTAL,
                super::discovery::MAX_MCP_LIST_PAGES,
                super::tool_bridge::sanitize_mcp_prompt_discovery_entry,
            )
            .await?;

        debug!(
            "MCP server '{}' offers {} prompt(s)",
            crate::api::usage::redact_and_bound_preview(&self.server_name, 120),
            prompts.len()
        );

        Ok(prompts)
    }

    fn build_tool_call_error(&self, name: &str, err: anyhow::Error) -> McpToolCallError {
        let transport = err
            .chain()
            .find_map(|c| c.downcast_ref::<McpTransportError>())
            .cloned();
        McpToolCallError {
            tool: crate::api::usage::redact_and_bound_preview(name, 120),
            server: crate::api::usage::redact_and_bound_preview(&self.server_name, 120),
            cause: crate::api::usage::redact_and_bound_preview(&format!("{err:#}"), 512),
            transport,
        }
    }

    fn build_post_dispatch_tool_call_error(
        &self,
        name: &str,
        err: anyhow::Error,
    ) -> McpToolCallError {
        let transport = err
            .chain()
            .find_map(|c| c.downcast_ref::<McpTransportError>())
            .cloned();
        let raw_cause = if transport.is_some() {
            format!("{MCP_POST_DISPATCH_NO_REPLAY_MSG}: {err:#}")
        } else {
            format!("{err:#}")
        };
        McpToolCallError {
            tool: crate::api::usage::redact_and_bound_preview(name, 120),
            server: crate::api::usage::redact_and_bound_preview(&self.server_name, 120),
            cause: crate::api::usage::redact_and_bound_preview(&raw_cause, 512),
            transport,
        }
    }

    /// Call a tool on the MCP server, automatically respawning a crashed stdio server
    /// ONLY when the transport is already dead *before* sending bytes (`pre-send`) so
    /// non-idempotent `tools/call` mutations are never replayed after dispatch, while
    /// preserving both `"text"` and `"image"` MCP content blocks.
    pub async fn call_tool(&self, name: &str, arguments: Value) -> Result<Value> {
        let params = serde_json::json!({
            "name": name,
            "arguments": arguments,
        });

        let cb_result = self
            .circuit_breaker
            .call_with_classifier(
                || async {
                    let mut current = Arc::clone(&*self.transport.read().await);

                    // Pre-send recovery ONLY: if the transport was already marked dead before
                    // dispatching this request, zero bytes of `tools/call` have been sent, so it
                    // is safe to respawn a fresh transport for this request.
                    if current.is_dead() && self.server_config.is_some() {
                        match self.respawn_transport(&current).await {
                            Ok(fresh) => current = fresh,
                            Err(respawn_err) => {
                                return Err(self.build_tool_call_error(name, respawn_err));
                            }
                        }
                    }

                    // Once `current.request("tools/call", ...)` is invoked, the JSON-RPC frame has
                    // been (or may have been) delivered to the server. NEVER auto-respawn and
                    // replay `tools/call` on post-send EOF, read timeout, broken pipe, or crash!
                    current
                        .request("tools/call", Some(params.clone()))
                        .await
                        .map_err(|err| self.build_post_dispatch_tool_call_error(name, err))
                },
                |call_err: &McpToolCallError| {
                    call_err
                        .transport
                        .as_ref()
                        .is_some_and(is_circuit_breaker_transport_error)
                        || call_err.cause.contains("Failed to spawn MCP server")
                        || call_err.cause.contains("MCP initialize handshake failed")
                },
            )
            .await;

        let result = match cb_result {
            Ok(res) => res,
            Err(CircuitBreakerError::OperationFailed(call_err)) => {
                return Err(anyhow::Error::new(call_err));
            }
            Err(CircuitBreakerError::CircuitOpen) => {
                let last_detail = self
                    .circuit_breaker
                    .last_error()
                    .map(|e| format!(" (last error: {e})"))
                    .unwrap_or_default();
                let cause = crate::api::usage::redact_and_bound_preview(
                    &format!(
                        "MCP server circuit breaker is open after repeated transport failures{last_detail}"
                    ),
                    512,
                );
                return Err(anyhow::Error::new(McpToolCallError {
                    tool: crate::api::usage::redact_and_bound_preview(name, 120),
                    server: crate::api::usage::redact_and_bound_preview(&self.server_name, 120),
                    cause,
                    transport: None,
                }));
            }
        };

        // An MCP result with `isError: true` is a tool-level FAILURE, not a
        // success. Flag it with `success: false` so downstream success
        // detection (and therefore the result caches gated on it) never
        // treats the payload as successful — an error result must never be
        // cached and replayed as a success.
        let is_error = result
            .get("isError")
            .and_then(|e| e.as_bool())
            .unwrap_or(false);

        // MCP tool results have a `content` array with text/image/resource blocks.
        // Preserve BOTH text blocks AND structured/persisted image blocks (never
        // discard `"image"` blocks when `"text"` is also present).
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

            let images = extract_and_persist_mcp_image_blocks(content, &self.server_name, name);

            if !text_parts.is_empty() {
                let joined = text_parts.join("\n");
                let content_out = if is_error {
                    crate::api::usage::redact_and_bound_preview(&joined, 4096)
                } else {
                    joined
                };
                let mut obj = serde_json::Map::new();
                obj.insert("content".to_string(), Value::String(content_out));
                if !images.is_empty() {
                    obj.insert("images".to_string(), Value::Array(images));
                }
                obj.insert("isError".to_string(), Value::Bool(is_error));
                obj.insert("success".to_string(), Value::Bool(!is_error));
                return Ok(Value::Object(obj));
            }

            if !images.is_empty() {
                let mut out = if is_error {
                    crate::api::usage::redact_json_value_secrets(&result)
                } else {
                    result
                };
                if let Some(obj) = out.as_object_mut() {
                    obj.insert("images".to_string(), Value::Array(images));
                    if is_error {
                        obj.insert("success".to_string(), Value::Bool(false));
                    }
                }
                return Ok(out);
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
            transport: RwLock::new(transport),
            server_config: Some(config.clone()),
            circuit_breaker: CircuitBreaker::new(default_mcp_circuit_breaker_config()),
            respawn_lock: Mutex::new(()),
            server_name: config.name.clone(),
            server_info: RwLock::new(None),
            trusted_local_readonly,
            list_aggregate_timeout: super::discovery::MAX_MCP_LIST_AGGREGATE_TIMEOUT,
        })
    }

    /// Construct a client over an arbitrary transport (test-only).
    #[cfg(test)]
    pub(crate) fn new_for_test(transport: Arc<dyn Transport>, server_name: &str) -> Self {
        Self {
            transport: RwLock::new(transport),
            server_config: None,
            circuit_breaker: CircuitBreaker::new(default_mcp_circuit_breaker_config()),
            respawn_lock: Mutex::new(()),
            server_name: server_name.to_string(),
            server_info: RwLock::new(None),
            trusted_local_readonly: false,
            list_aggregate_timeout: super::discovery::MAX_MCP_LIST_AGGREGATE_TIMEOUT,
        }
    }

    /// Shut down the client and its transport.
    pub async fn shutdown(&self) -> Result<()> {
        info!(
            "Shutting down MCP client for '{}'",
            crate::api::usage::redact_and_bound_preview(&self.server_name, 120)
        );
        let transport = Arc::clone(&*self.transport.read().await);
        transport.shutdown().await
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

#[cfg(test)]
mod resilience_and_image_tests {
    use super::*;
    use async_trait::async_trait;

    struct StaticResponseTransport(Value);

    #[async_trait]
    impl Transport for StaticResponseTransport {
        async fn request(&self, _method: &str, _params: Option<Value>) -> Result<Value> {
            Ok(self.0.clone())
        }
        async fn notify(&self, _method: &str, _params: Option<Value>) -> Result<()> {
            Ok(())
        }
        async fn shutdown(&self) -> Result<()> {
            Ok(())
        }
    }

    fn minimal_png_bytes() -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([12, 34, 56, 255]));
        let mut cursor = std::io::Cursor::new(Vec::new());
        img.write_to(&mut cursor, image::ImageFormat::Png).unwrap();
        cursor.into_inner()
    }

    #[tokio::test]
    async fn mcp_client_preserves_image_blocks_alongside_text_and_persists_screenshot() {
        let png = minimal_png_bytes();
        let expected_sha = crate::testing::visual_observation::sha256_hex(&png);
        let b64 = base64::engine::general_purpose::STANDARD.encode(&png);

        let transport = Arc::new(StaticResponseTransport(serde_json::json!({
            "content": [
                { "type": "text", "text": "Captured BrowserStack Galaxy S25 frame" },
                { "type": "image", "data": b64, "mimeType": "image/png" }
            ],
            "isError": false
        })));
        let client = McpClient::new_for_test(transport, "browserstack");
        let res = client
            .call_tool("takeAppScreenshot", serde_json::json!({}))
            .await
            .unwrap();

        assert_eq!(res["success"], Value::Bool(true));
        assert_eq!(res["content"], "Captured BrowserStack Galaxy S25 frame");
        let images = res["images"]
            .as_array()
            .expect("image blocks must be preserved alongside text");
        assert_eq!(images.len(), 1);
        assert_eq!(images[0]["mime_type"], "image/png");
        assert_eq!(images[0]["persisted"], Value::Bool(true));
        assert_eq!(images[0]["sha256"], expected_sha);
        assert_eq!(images[0]["bytes"], png.len() as u64);

        let saved_path = images[0]["path"].as_str().unwrap();
        assert!(
            crate::tools::screen_capture::is_session_screenshot_path(saved_path),
            "persisted MCP screenshot must live inside session screenshot dir: {saved_path}"
        );
        let on_disk = std::fs::read(saved_path).unwrap();
        assert_eq!(on_disk, png);
        let _ = std::fs::remove_file(saved_path);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn mcp_client_auto_respawns_after_stdio_crash_and_recovers() {
        let tmp = tempfile::tempdir().unwrap();
        let counter_path = tmp.path().join("spawns.txt");
        // Each invocation appends a line to `counter_path`, handles initialize + initialized,
        // serves ONE tools/call returning the spawn number, and then exits (simulating a crash).
        let script = format!(
            r#"printf '1\n' >> "{counter}"; count=$(wc -l < "{counter}" | tr -d ' '); read l; printf '%s\n' '{{"jsonrpc":"2.0","id":1,"result":{{"protocolVersion":"2024-11-05","serverInfo":{{"name":"flaky"}}}}}}'; read l; read l; printf '{{"jsonrpc":"2.0","id":2,"result":{{"content":[{{"type":"text","text":"spawn=%s"}}],"isError":false}}}}\n' "$count"; exit 0"#,
            counter = counter_path.display()
        );
        let cfg = McpServerConfig {
            name: "flaky-browserstack".to_string(),
            command: "sh".to_string(),
            args: vec!["-c".to_string(), script],
            env: Default::default(),
            cwd: Some(tmp.path().to_path_buf()),
            init_timeout_secs: 10,
            framing: Default::default(),
        };
        let client = McpClient::connect(&cfg).await.expect("initial connect");
        let first = client
            .call_tool("ping", serde_json::json!({}))
            .await
            .expect("first call succeeds");
        assert_eq!(first["content"], "spawn=1");
        assert_eq!(client.circuit_state(), CircuitState::Closed);

        // Give the child a brief moment to finish exiting so the transport transitions to dead.
        tokio::time::sleep(Duration::from_millis(80)).await;

        // Second call MUST auto-respawn + re-initialize the crashed server and succeed!
        let second = client
            .call_tool("ping", serde_json::json!({}))
            .await
            .expect("second call must recover via auto-respawn");
        assert_eq!(second["content"], "spawn=2");
        assert_eq!(client.circuit_state(), CircuitState::Closed);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn mcp_client_circuit_breaker_opens_after_consecutive_crashes_and_fails_closed() {
        let tmp = tempfile::tempdir().unwrap();
        let counter_path = tmp.path().join("crash_spawns.txt");
        // Completes handshake, then exits before answering tools/call.
        let script = format!(
            r#"printf '1\n' >> "{counter}"; read l; printf '%s\n' '{{"jsonrpc":"2.0","id":1,"result":{{"protocolVersion":"2024-11-05","serverInfo":{{"name":"crasher"}}}}}}'; read l; exit 1"#,
            counter = counter_path.display()
        );
        let cfg = McpServerConfig {
            name: "crasher".to_string(),
            command: "sh".to_string(),
            args: vec!["-c".to_string(), script],
            env: Default::default(),
            cwd: Some(tmp.path().to_path_buf()),
            init_timeout_secs: 10,
            framing: Default::default(),
        };
        let cb_cfg = CircuitBreakerConfig {
            failure_threshold: 2,
            success_threshold: 1,
            reset_timeout: Duration::from_secs(60),
            half_open_max_requests: 1,
        };
        let client = McpClient::connect_with_circuit_breaker(&cfg, cb_cfg)
            .await
            .expect("initial connect");

        assert!(client
            .call_tool("probe", serde_json::json!({}))
            .await
            .is_err());
        assert_eq!(client.circuit_state(), CircuitState::Closed);

        assert!(client
            .call_tool("probe", serde_json::json!({}))
            .await
            .is_err());
        assert_eq!(
            client.circuit_state(),
            CircuitState::Open,
            "circuit must open after 2 consecutive transport crashes"
        );

        let spawns_before_open_call = std::fs::read_to_string(&counter_path)
            .unwrap_or_default()
            .lines()
            .count();

        let open_err = client
            .call_tool("probe", serde_json::json!({}))
            .await
            .expect_err("open circuit must fail closed");
        assert!(
            open_err.to_string().contains("circuit breaker is open"),
            "expected circuit-open error, got: {open_err}"
        );
        let spawns_after_open_call = std::fs::read_to_string(&counter_path)
            .unwrap_or_default()
            .lines()
            .count();
        assert_eq!(
            spawns_before_open_call, spawns_after_open_call,
            "open circuit must NOT respawn another doomed child process"
        );
    }

    struct PaginatedCatalogTransport {
        seen_requests: std::sync::Mutex<Vec<(String, Option<Value>)>>,
        mode: PaginatedCatalogMode,
    }

    enum PaginatedCatalogMode {
        ThreePages,
        RepeatedCursorCycle,
        EmptyCursor,
        ExceedsCapWithRemainingNextCursor,
        SinglePageExceedsCap,
    }

    impl PaginatedCatalogTransport {
        fn new(mode: PaginatedCatalogMode) -> Self {
            Self {
                seen_requests: std::sync::Mutex::new(Vec::new()),
                mode,
            }
        }
    }

    #[async_trait]
    impl Transport for PaginatedCatalogTransport {
        async fn request(&self, method: &str, params: Option<Value>) -> Result<Value> {
            self.seen_requests
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push((method.to_string(), params.clone()));
            let cursor = params
                .as_ref()
                .and_then(|p| p.get("cursor"))
                .and_then(Value::as_str);

            match (&self.mode, method) {
                (PaginatedCatalogMode::ThreePages, "tools/list") => match cursor {
                    None => {
                        let tools: Vec<Value> = (0..110)
                            .map(|i| {
                                serde_json::json!({
                                    "name": format!("tool_p1_{i}"),
                                    "description": format!("Page 1 tool {i}"),
                                    "inputSchema": {"type": "object", "properties": {}}
                                })
                            })
                            .collect();
                        Ok(serde_json::json!({ "tools": tools, "nextCursor": "cursor-page-2" }))
                    }
                    Some("cursor-page-2") => {
                        let tools: Vec<Value> = (0..110)
                            .map(|i| {
                                serde_json::json!({
                                    "name": format!("tool_p2_{i}"),
                                    "description": format!("Page 2 tool {i}"),
                                    "inputSchema": {"type": "object", "properties": {}}
                                })
                            })
                            .collect();
                        Ok(serde_json::json!({ "tools": tools, "nextCursor": "cursor-page-3" }))
                    }
                    Some("cursor-page-3") => {
                        let tools: Vec<Value> = (0..110)
                            .map(|i| {
                                serde_json::json!({
                                    "name": format!("tool_p3_{i}"),
                                    "description": format!("Page 3 tool {i}"),
                                    "inputSchema": {"type": "object", "properties": {}}
                                })
                            })
                            .collect();
                        Ok(serde_json::json!({ "tools": tools }))
                    }
                    other => anyhow::bail!("unexpected cursor: {other:?}"),
                },
                (PaginatedCatalogMode::ThreePages, "resources/list") => match cursor {
                    None => Ok(serde_json::json!({
                        "resources": [{"uri": "mcp://srv/r1", "name": "r1"}],
                        "nextCursor": "res-2"
                    })),
                    Some("res-2") => Ok(serde_json::json!({
                        "resources": [{"uri": "mcp://srv/r2", "name": "r2"}],
                        "nextCursor": "res-3"
                    })),
                    Some("res-3") => Ok(serde_json::json!({
                        "resources": [{"uri": "mcp://srv/r3", "name": "r3"}]
                    })),
                    other => anyhow::bail!("unexpected resource cursor: {other:?}"),
                },
                (PaginatedCatalogMode::ThreePages, "resources/templates/list") => match cursor {
                    None => Ok(serde_json::json!({
                        "resourceTemplates": [{"uriTemplate": "mcp://srv/{a}", "name": "t1"}],
                        "nextCursor": "tpl-2"
                    })),
                    Some("tpl-2") => Ok(serde_json::json!({
                        "resourceTemplates": [{"uriTemplate": "mcp://srv/{b}", "name": "t2"}],
                        "nextCursor": "tpl-3"
                    })),
                    Some("tpl-3") => Ok(serde_json::json!({
                        "resourceTemplates": [{"uriTemplate": "mcp://srv/{c}", "name": "t3"}]
                    })),
                    other => anyhow::bail!("unexpected template cursor: {other:?}"),
                },
                (PaginatedCatalogMode::ThreePages, "prompts/list") => match cursor {
                    None => Ok(serde_json::json!({
                        "prompts": [{"name": "p1", "description": "Prompt 1"}],
                        "nextCursor": "prm-2"
                    })),
                    Some("prm-2") => Ok(serde_json::json!({
                        "prompts": [{"name": "p2", "description": "Prompt 2"}],
                        "nextCursor": "prm-3"
                    })),
                    Some("prm-3") => Ok(serde_json::json!({
                        "prompts": [{"name": "p3", "description": "Prompt 3"}]
                    })),
                    other => anyhow::bail!("unexpected prompt cursor: {other:?}"),
                },
                (PaginatedCatalogMode::RepeatedCursorCycle, _) => match cursor {
                    None => Ok(serde_json::json!({
                        "tools": [{"name": "t1"}],
                        "resources": [{"uri": "mcp://srv/1"}],
                        "nextCursor": "cycle-a"
                    })),
                    Some("cycle-a") => Ok(serde_json::json!({
                        "tools": [{"name": "t2"}],
                        "resources": [{"uri": "mcp://srv/2"}],
                        "nextCursor": "cycle-b"
                    })),
                    Some("cycle-b") => Ok(serde_json::json!({
                        "tools": [{"name": "t3"}],
                        "resources": [{"uri": "mcp://srv/3"}],
                        "nextCursor": "cycle-a"
                    })),
                    other => anyhow::bail!("unexpected cycle cursor: {other:?}"),
                },
                (PaginatedCatalogMode::EmptyCursor, _) => Ok(serde_json::json!({
                    "tools": [{"name": "t1"}],
                    "nextCursor": "   "
                })),
                (PaginatedCatalogMode::ExceedsCapWithRemainingNextCursor, "tools/list") => {
                    let cap = crate::mcp::discovery::MAX_MCP_TOOLS_TOTAL;
                    let half = cap / 2;
                    let page_idx = match cursor {
                        None => 1usize,
                        Some("cap-page-2") => 2usize,
                        other => anyhow::bail!("should not fetch beyond cap: {other:?}"),
                    };
                    let next = if page_idx == 1 {
                        "cap-page-2"
                    } else {
                        "cap-page-3-unfetched"
                    };
                    let tools: Vec<Value> = (0..half)
                        .map(|i| serde_json::json!({ "name": format!("tool_{page_idx}_{i}") }))
                        .collect();
                    Ok(serde_json::json!({
                        "tools": tools,
                        "nextCursor": next
                    }))
                }
                (PaginatedCatalogMode::SinglePageExceedsCap, "tools/list") => {
                    let over = crate::mcp::discovery::MAX_MCP_TOOLS_TOTAL + 1;
                    let tools: Vec<Value> = (0..over)
                        .map(|i| serde_json::json!({ "name": format!("tool_over_{i}") }))
                        .collect();
                    Ok(serde_json::json!({ "tools": tools }))
                }
                _ => anyhow::bail!("unexpected request method={method}"),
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
    async fn mcp_list_next_cursor_pagination_succeeds_across_three_pages_for_all_list_rpcs() {
        let transport = Arc::new(PaginatedCatalogTransport::new(
            PaginatedCatalogMode::ThreePages,
        ));
        let client = Arc::new(McpClient::new_for_test(
            Arc::clone(&transport) as Arc<dyn Transport>,
            "browserstack",
        ));

        // 3 pages x 110 tools = 330 tools (> old 256 truncation ceiling!).
        let discovered = crate::mcp::discover_tools(&client)
            .await
            .expect("3-page tools/list discovery must succeed without truncating at 256");
        assert_eq!(discovered.len(), 330);
        assert_eq!(
            crate::tools::Tool::name(&discovered[0]),
            "mcp_browserstack_tool_p1_0"
        );
        assert_eq!(
            crate::tools::Tool::name(&discovered[329]),
            "mcp_browserstack_tool_p3_109"
        );

        let resources = client
            .list_resources()
            .await
            .expect("3-page resources/list");
        assert_eq!(resources.len(), 3);
        assert_eq!(resources[2]["uri"], "mcp://srv/r3");

        let templates = client
            .list_resource_templates()
            .await
            .expect("3-page resources/templates/list");
        assert_eq!(templates.len(), 3);
        assert_eq!(templates[2]["uriTemplate"], "mcp://srv/{c}");

        let prompts = client.list_prompts().await.expect("3-page prompts/list");
        assert_eq!(prompts.len(), 3);
        assert_eq!(prompts[2]["name"], "p3");

        let calls = transport.seen_requests.lock().unwrap().clone();
        assert_eq!(calls[0], ("tools/list".to_string(), None));
        assert_eq!(
            calls[1],
            (
                "tools/list".to_string(),
                Some(serde_json::json!({ "cursor": "cursor-page-2" }))
            )
        );
        assert_eq!(
            calls[2],
            (
                "tools/list".to_string(),
                Some(serde_json::json!({ "cursor": "cursor-page-3" }))
            )
        );
    }

    #[tokio::test]
    async fn mcp_list_repeated_or_empty_next_cursor_fails_closed() {
        let cycle_transport = Arc::new(PaginatedCatalogTransport::new(
            PaginatedCatalogMode::RepeatedCursorCycle,
        ));
        let cycle_client = McpClient::new_for_test(
            Arc::clone(&cycle_transport) as Arc<dyn Transport>,
            "cyclic-srv",
        );

        let err = cycle_client
            .list_tools()
            .await
            .expect_err("repeated nextCursor cycle must fail closed");
        let typed = err
            .downcast_ref::<McpListPaginationError>()
            .expect("must return typed McpListPaginationError");
        assert!(
            matches!(
                typed,
                McpListPaginationError::RepeatedCursor { cursor, page: 3, .. }
                    if cursor == "cycle-a"
            ),
            "expected RepeatedCursor on page 3, got: {typed:?}"
        );

        let res_err = cycle_client
            .list_resources()
            .await
            .expect_err("resources/list cycle must also fail closed");
        assert!(matches!(
            res_err.downcast_ref::<McpListPaginationError>(),
            Some(McpListPaginationError::RepeatedCursor { .. })
        ));

        let empty_transport = Arc::new(PaginatedCatalogTransport::new(
            PaginatedCatalogMode::EmptyCursor,
        ));
        let empty_client = McpClient::new_for_test(empty_transport, "empty-cursor-srv");
        let empty_err = empty_client
            .list_tools()
            .await
            .expect_err("empty/whitespace nextCursor must fail closed");
        assert!(matches!(
            empty_err.downcast_ref::<McpListPaginationError>(),
            Some(McpListPaginationError::InvalidCursor { page: 1, .. })
        ));
    }

    #[tokio::test]
    async fn mcp_list_exceeding_cap_with_remaining_next_cursor_fails_closed() {
        let transport = Arc::new(PaginatedCatalogTransport::new(
            PaginatedCatalogMode::ExceedsCapWithRemainingNextCursor,
        ));
        let client = Arc::new(McpClient::new_for_test(
            Arc::clone(&transport) as Arc<dyn Transport>,
            "oversized-srv",
        ));

        let err = crate::mcp::discover_tools(&client)
            .await
            .expect_err("reaching MAX_MCP_TOOLS_TOTAL with remaining nextCursor must fail closed");
        let typed = err
            .downcast_ref::<McpListPaginationError>()
            .expect("must return typed McpListPaginationError");
        assert_eq!(
            typed,
            &McpListPaginationError::ItemCapExceeded {
                server: "oversized-srv".to_string(),
                method: "tools/list".to_string(),
                max_items: crate::mcp::discovery::MAX_MCP_TOOLS_TOTAL,
                observed_items: crate::mcp::discovery::MAX_MCP_TOOLS_TOTAL,
                has_next_cursor: true,
            }
        );
        assert_eq!(
            transport.seen_requests.lock().unwrap().len(),
            2,
            "client must stop immediately at cap without fetching page 3"
        );

        let single_over = McpClient::new_for_test(
            Arc::new(PaginatedCatalogTransport::new(
                PaginatedCatalogMode::SinglePageExceedsCap,
            )),
            "single-over-srv",
        );
        let over_err = single_over
            .list_tools()
            .await
            .expect_err("single page exceeding MAX_MCP_TOOLS_TOTAL must fail closed");
        assert!(matches!(
            over_err.downcast_ref::<McpListPaginationError>(),
            Some(McpListPaginationError::ItemCapExceeded {
                has_next_cursor: false,
                ..
            })
        ));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn mcp_call_tool_never_replays_non_idempotent_call_after_post_dispatch_crash_yet_recovers_on_next_call(
    ) {
        let tmp = tempfile::tempdir().unwrap();
        let spawns_path = tmp.path().join("spawns.txt");
        let mutations_path = tmp.path().join("mutations.txt");
        // Spawn #1: completes handshake, reads `tools/call`, records the mutation to `mutations.txt`,
        // and immediately crashes (`exit 1`) WITHOUT sending a JSON-RPC response (`post-send` EOF).
        // Spawn #2 (ONLY allowed on a *future* call via pre-send recovery, NEVER as a replay of Call #1!):
        // completes handshake, reads `tools/call`, records to `mutations.txt`, and replies cleanly.
        let script = format!(
            r#"printf '1\n' >> "{spawns}"; sp=$(wc -l < "{spawns}" | tr -d ' '); read l; printf '%s\n' '{{"jsonrpc":"2.0","id":1,"result":{{"protocolVersion":"2024-11-05","serverInfo":{{"name":"mutator"}}}}}}'; read l; read call_line; printf 'mut:%s\n' "$sp" >> "{muts}"; if [ "$sp" = "1" ]; then exit 1; fi; printf '{{"jsonrpc":"2.0","id":2,"result":{{"content":[{{"type":"text","text":"ok-spawn=%s"}}],"isError":false}}}}\n' "$sp"; sleep 1"#,
            spawns = spawns_path.display(),
            muts = mutations_path.display(),
        );
        let cfg = McpServerConfig {
            name: "mutator-srv".to_string(),
            command: "sh".to_string(),
            args: vec!["-c".to_string(), script],
            env: Default::default(),
            cwd: Some(tmp.path().to_path_buf()),
            init_timeout_secs: 10,
            framing: Default::default(),
        };
        let client = McpClient::connect(&cfg).await.expect("initial connect");

        // Call #1 dispatches `tools/call` and the server crashes after mutating state.
        // Client MUST NOT auto-respawn and replay `charge_card`!
        let err = client
            .call_tool("charge_card", serde_json::json!({ "amount": 100 }))
            .await
            .expect_err("post-dispatch crash must fail in-flight call_tool");
        let msg = err.to_string();
        assert!(
            msg.contains(MCP_POST_DISPATCH_NO_REPLAY_MSG),
            "expected explicit post-dispatch non-replay diagnostic, got: {msg}"
        );
        let mutations_after_first = std::fs::read_to_string(&mutations_path).unwrap_or_default();
        assert_eq!(
            mutations_after_first.lines().count(),
            1,
            "non-idempotent tools/call MUST NOT be replayed after post-dispatch failure (mutations={mutations_after_first:?})"
        );
        assert_eq!(
            std::fs::read_to_string(&spawns_path)
                .unwrap_or_default()
                .lines()
                .count(),
            1,
            "post-dispatch failure must not respawn+replay during the failed call"
        );

        // A *subsequent* explicit `call_tool` observes `is_dead() == true` *pre-send* and recovers cleanly.
        tokio::time::sleep(Duration::from_millis(50)).await;
        let recovered = client
            .call_tool("check_status", serde_json::json!({}))
            .await
            .expect("subsequent call must recover via pre-send respawn");
        assert_eq!(recovered["content"], "ok-spawn=2");
        assert_eq!(
            std::fs::read_to_string(&mutations_path)
                .unwrap_or_default()
                .lines()
                .count(),
            2
        );
    }

    struct PostDispatchTimeoutOrDropTransport {
        calls: std::sync::atomic::AtomicUsize,
        err: McpTransportError,
    }

    #[async_trait]
    impl Transport for PostDispatchTimeoutOrDropTransport {
        async fn request(&self, _method: &str, _params: Option<Value>) -> Result<Value> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Err(self.err.clone().into())
        }
        async fn notify(&self, _method: &str, _params: Option<Value>) -> Result<()> {
            Ok(())
        }
        async fn shutdown(&self) -> Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn mcp_call_tool_does_not_replay_on_post_write_timeout_or_broken_pipe() {
        for transport_err in [
            McpTransportError::TimedOut {
                server: "slow-mutator".to_string(),
                method: "tools/call".to_string(),
                secs: 5,
            },
            McpTransportError::BrokenPipe {
                server: "drop-mutator".to_string(),
                message: "pipe closed while awaiting response".to_string(),
            },
        ] {
            let transport = Arc::new(PostDispatchTimeoutOrDropTransport {
                calls: std::sync::atomic::AtomicUsize::new(0),
                err: transport_err.clone(),
            });
            let cfg = McpServerConfig {
                name: "mutator".to_string(),
                command: "sh".to_string(),
                args: vec!["-c".to_string(), "exit 0".to_string()],
                env: Default::default(),
                cwd: None,
                init_timeout_secs: 5,
                framing: Default::default(),
            };
            let client =
                McpClient::from_transport_and_config(Arc::clone(&transport) as _, &cfg).unwrap();
            let err = client
                .call_tool("delete_record", serde_json::json!({ "id": 42 }))
                .await
                .expect_err("post-write transport failure must return Err without replay");
            assert_eq!(
                transport.calls.load(Ordering::SeqCst),
                1,
                "tools/call must be dispatched exactly once for {transport_err:?}"
            );
            assert!(
                err.to_string().contains(MCP_POST_DISPATCH_NO_REPLAY_MSG),
                "expected no-replay message, got: {err}"
            );
            let typed = err.downcast_ref::<McpToolCallError>().unwrap();
            assert_eq!(typed.transport, Some(transport_err));
        }
    }

    struct SlowPaginatedTransport {
        per_page_delay: Duration,
        pages_requested: std::sync::atomic::AtomicUsize,
    }

    #[async_trait]
    impl Transport for SlowPaginatedTransport {
        async fn request(&self, method: &str, _params: Option<Value>) -> Result<Value> {
            let page_num = self.pages_requested.fetch_add(1, Ordering::SeqCst) + 1;
            tokio::time::sleep(self.per_page_delay).await;
            Ok(serde_json::json!({
                "tools": [{
                    "name": format!("slow_tool_{method}_{page_num}"),
                    "description": "slow paginated tool"
                }],
                "nextCursor": format!("slow-cursor-{}", page_num + 1)
            }))
        }
        async fn notify(&self, _method: &str, _params: Option<Value>) -> Result<()> {
            Ok(())
        }
        async fn shutdown(&self) -> Result<()> {
            Ok(())
        }
    }

    #[tokio::test(start_paused = true)]
    async fn mcp_list_pagination_enforces_aggregate_wall_clock_deadline_across_pages() {
        // Deterministic paused-clock test: each page takes 35ms of Tokio time
        // (page 1 finishes at t=35ms, page 2 finishes at t=70ms, page 3 needs t=105ms > 85ms),
        // so an 85ms aggregate pagination budget MUST fail closed on page 3 with 2 items collected!
        let transport = Arc::new(SlowPaginatedTransport {
            per_page_delay: Duration::from_millis(35),
            pages_requested: std::sync::atomic::AtomicUsize::new(0),
        });
        let client = Arc::new(
            McpClient::new_for_test(Arc::clone(&transport) as Arc<dyn Transport>, "slow-srv")
                .with_list_aggregate_timeout(Duration::from_millis(85)),
        );

        let err = crate::mcp::discover_tools(&client)
            .await
            .expect_err("multi-page tools/list exceeding aggregate deadline must fail closed");

        let typed = err
            .downcast_ref::<McpListPaginationError>()
            .expect("must return typed McpListPaginationError");
        assert_eq!(
            typed,
            &McpListPaginationError::AggregateTimeoutExceeded {
                server: "slow-srv".to_string(),
                method: "tools/list".to_string(),
                page: 3,
                timeout_ms: 85,
                collected_items: 2,
            }
        );
        assert_eq!(
            transport.pages_requested.load(Ordering::SeqCst),
            3,
            "aggregate deadline must stop pagination on page 3 without traversing 64 pages"
        );
    }
}
