//! MCP server implementation.
//!
//! Exposes Selfware's tools and project resources to external AI clients
//! via the Model Context Protocol (JSON-RPC 2.0 over stdio).
//!
//! The wire framing of each incoming message is auto-detected:
//! newline-delimited JSON-RPC (the MCP stdio spec, protocol 2024-11-05) or
//! LSP-style `Content-Length` headers (legacy clients). Every response is
//! written in the same framing as the request that produced it.

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use tokio::io::BufReader;
use tokio::sync::{mpsc, RwLock, Semaphore};
use tracing::{debug, info};

use crate::safety::SafetyChecker;
use crate::tools::ToolRegistry;

// ---------------------------------------------------------------------------
// JSON-RPC 2.0 message types
// ---------------------------------------------------------------------------

/// Incoming JSON-RPC 2.0 request (or notification when `id` is `None`).
#[derive(Deserialize)]
pub struct JsonRpcRequest {
    pub jsonrpc: String,
    #[serde(default)]
    pub id: Option<Value>,
    pub method: String,
    #[serde(default)]
    pub params: Option<Value>,
}

impl std::fmt::Debug for JsonRpcRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JsonRpcRequest")
            .field("jsonrpc", &self.jsonrpc)
            .field("id", &self.id)
            .field(
                "method",
                &crate::api::usage::redact_and_bound_preview(&self.method, 120),
            )
            .field(
                "params",
                &self
                    .params
                    .as_ref()
                    .map(crate::api::usage::redact_json_value_secrets),
            )
            .finish()
    }
}

/// Outgoing JSON-RPC 2.0 response.
#[derive(Serialize)]
pub struct JsonRpcResponse {
    pub jsonrpc: &'static str,
    pub id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<JsonRpcError>,
}

impl std::fmt::Debug for JsonRpcResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JsonRpcResponse")
            .field("jsonrpc", &self.jsonrpc)
            .field("id", &self.id)
            .field(
                "result",
                &self
                    .result
                    .as_ref()
                    .map(crate::api::usage::redact_json_value_secrets),
            )
            .field("error", &self.error)
            .finish()
    }
}

/// JSON-RPC 2.0 error object.
#[derive(Clone, Serialize, Deserialize)]
pub struct JsonRpcError {
    pub code: i64,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl std::fmt::Debug for JsonRpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JsonRpcError")
            .field("code", &self.code)
            .field(
                "message",
                &crate::api::usage::redact_and_bound_preview(&self.message, 400),
            )
            .field(
                "data",
                &self
                    .data
                    .as_ref()
                    .map(crate::api::usage::redact_json_value_secrets),
            )
            .finish()
    }
}

impl std::fmt::Display for JsonRpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let safe_msg = crate::api::usage::redact_and_bound_preview(&self.message, 400);
        if let Some(ref data) = self.data {
            let safe_data = crate::api::usage::redact_json_value_secrets(data);
            let safe_data_preview =
                crate::api::usage::redact_and_bound_preview(&safe_data.to_string(), 300);
            write!(
                f,
                "JSON-RPC error {}: {} (data: {})",
                self.code, safe_msg, safe_data_preview
            )
        } else {
            write!(f, "JSON-RPC error {}: {}", self.code, safe_msg)
        }
    }
}

// Standard JSON-RPC error codes.
const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const INTERNAL_ERROR: i64 = -32603;

/// MCP protocol version we implement.
const MCP_PROTOCOL_VERSION: &str = "2024-11-05";
const SERVER_NAME: &str = "selfware";
const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");

// ---------------------------------------------------------------------------
// Wire framing (newline-delimited JSON-RPC and LSP-style Content-Length)
//
// The framing primitives live in `crate::mcp::transport` — the canonical
// home shared by the MCP client transport, this server, and the LSP server.
// The framing of each incoming message is auto-detected per message, and
// each response is written in the same framing as the request that produced
// it.
// ---------------------------------------------------------------------------

#[cfg(test)]
use crate::mcp::transport::write_message;
use crate::mcp::transport::{
    detect_framing, read_content_length_message, read_newline_message, write_framed_message,
    Framing,
};

/// Read the next message from `reader`, auto-detecting its framing.
///
/// Returns `Ok(None)` on clean EOF and `Ok(Some((body, framing)))` on a
/// successful read. The returned framing is the one the response to this
/// message must use so the peer sees the same framing it sent.
///
/// Test-only helper: the serve loop calls [`detect_framing`] and the two
/// framing-specific readers directly so it can answer malformed frames in
/// the framing they arrived in.
#[cfg(test)]
async fn read_message<R: tokio::io::AsyncRead + Unpin>(
    reader: &mut BufReader<R>,
) -> Result<Option<(String, Framing)>> {
    let framing = match detect_framing(reader).await? {
        Some(framing) => framing,
        None => return Ok(None),
    };
    let body = match framing {
        Framing::ContentLength => read_content_length_message(reader).await?,
        Framing::NewlineDelimited => read_newline_message(reader).await?,
    };
    Ok(body.map(|body| (body, framing)))
}

// ---------------------------------------------------------------------------
// MCP Server
// ---------------------------------------------------------------------------

/// MCP server that exposes Selfware tools and project resources.
pub struct McpServer {
    /// The tool registry containing all available tools.
    ///
    /// Wrapped in `Arc<RwLock<…>>` so that multiple concurrent handler tasks
    /// can share read access to the registry for `list`/`get`/`execute`,
    /// while `activate` (which needs `&mut`) takes a brief write lock that
    /// is **never** held across the tool-execution `.await`.
    registry: Arc<RwLock<ToolRegistry>>,
    /// Root directory for project resource exposure.
    project_root: PathBuf,
    /// Whether the server has been initialized.
    ///
    /// `Arc<AtomicBool>` so that the flag set by the `initialize` handler
    /// is visible to all concurrently-spawned handler tasks without needing
    /// `&mut self` on `McpServer`.
    initialized: Arc<AtomicBool>,
    /// Gates every tools/call the same way the CLI/TUI agent loop does --
    /// without this, an MCP client (any external AI tool speaking the
    /// protocol) could invoke any registered tool, including shell_exec/
    /// file_delete/git_push, with none of the checks in src/safety/ applied.
    safety: SafetyChecker,
    /// Shared subagent supervisor wired into `SubagentTool` (`P0-C`).
    run_supervisor: Arc<crate::supervision::RunSupervisor>,
    /// Live monotonic session taint shared bidirectionally with `SubagentTool` (`P0-C`).
    session_taint: Arc<std::sync::RwLock<crate::safety::taint_airlock::SessionTaintState>>,
    /// Optional explicit config path override (from `--config` CLI flag).
    config_path: Option<String>,
    /// Kept so `with_project_root` doesn't need to recompute the env cwd.
    _project_root_env: PathBuf,
}

impl Default for McpServer {
    fn default() -> Self {
        Self::new()
    }
}

/// Load the full Selfware config for the MCP server (preserving `offline_mode`,
/// `safety.denied_paths`, `agent.max_subagent_depth`, and `computer`). Falls back
/// to defaults if no config file is found or it fails to parse, rather than refusing
/// to start the server entirely.
fn load_mcp_full_config(config_path: Option<&str>) -> crate::config::Config {
    match crate::config::Config::load(config_path) {
        Ok(config) => config,
        Err(e) => {
            tracing::warn!(
                "MCP server: failed to load selfware config ({}), using default safety settings",
                crate::api::usage::redact_and_bound_preview(&e.to_string(), 300)
            );
            crate::config::Config::default()
        }
    }
}

fn build_mcp_registry_and_taint(
    config: crate::config::Config,
) -> (
    Arc<RwLock<ToolRegistry>>,
    Arc<crate::supervision::RunSupervisor>,
    Arc<std::sync::RwLock<crate::safety::taint_airlock::SessionTaintState>>,
) {
    let run_supervisor = Arc::new(crate::supervision::RunSupervisor::new());
    let initial_taint =
        crate::supervision::run_supervisor::current_inherited_subagent_taint().unwrap_or_default();
    let session_taint = Arc::new(std::sync::RwLock::new(initial_taint));
    let (depth, max_depth) =
        match crate::supervision::run_supervisor::current_inherited_subagent_depth() {
            Some((cur, inherited_max)) => (cur, inherited_max.min(config.agent.max_subagent_depth)),
            None => (0, config.agent.max_subagent_depth),
        };
    let mut registry = ToolRegistry::with_configs(Some(&config.safety), Some(&config.computer));
    registry.configure_subagent_tool_with_taint(
        Arc::clone(&run_supervisor),
        config,
        depth,
        max_depth,
        None,
        Some(Arc::clone(&session_taint)),
    );
    (
        Arc::new(RwLock::new(registry)),
        run_supervisor,
        session_taint,
    )
}

/// Whether write-capable tools may execute over MCP. Off by default: the MCP
/// channel has no confirmation prompt, so ANY tool that can modify state — the
/// destructive class (`Tool::is_destructive`) AND the broader write class
/// (file writes, git commits/pushes, non-GET http_request, browser_eval,
/// computer control, shell, process/container/package mutation) — is refused
/// unless the operator opts in by starting the server with
/// `SELFWARE_MCP_ALLOW_DESTRUCTIVE=1` (also accepts "true"). Read per call so
/// a long-running server picks up the value its spawning client injected
/// without a code change.
fn mcp_destructive_tools_allowed() -> bool {
    std::env::var("SELFWARE_MCP_ALLOW_DESTRUCTIVE")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}

/// `page_control` actions that MUTATE browser state: navigation, page
/// interaction, JS evaluation, tab management, and bridge shutdown. The
/// content-extraction / info actions (text, html, attribute, value, count,
/// visible, title, url, list_tabs) and wait_for are reads and stay outside
/// the write class; screenshot/pdf are reads UNLESS a destination `path` is
/// given (handled per-call in [`mcp_tool_call_is_write`]). Mirrors
/// VALID_ACTIONS in src/tools/page_controller.rs; kept here (not in the
/// tool) because the MCP gate is the consumer and the tool file is not part
/// of this change's write scope.
const MUTATING_PAGE_CONTROL_ACTIONS: &[&str] = &[
    // Navigation
    "goto",
    "back",
    "forward",
    "reload",
    // Interaction
    "click",
    "type",
    "fill",
    "select",
    "check",
    "uncheck",
    "hover",
    "press",
    // JavaScript
    "evaluate",
    "evaluate_handle",
    // Multi-tab
    "new_tab",
    "switch_tab",
    "close_tab",
    // Lifecycle
    "shutdown",
];

/// The write class for the MCP gate: `true` when executing this call can
/// modify persistent or remote state. Keyed on the tool's safety metadata
/// (`read_only == false` covers file_write/file_edit/git_commit/git_push/
/// pip_freeze/knowledge_export/shell_exec/computer_* etc.), plus per-call
/// write detection for tools whose METADATA TYPE is read-only but whose
/// call can still write — a GET `http_request` reads while a
/// POST/PUT/PATCH/DELETE changes server state, and most `page_control`
/// actions navigate/interact/evaluate while a few just read the page; the
/// metadata cannot know the method/action. `is_destructive` alone is NOT
/// the boundary: file_write/browser_eval/git_commit modified the disk, git
/// history or remote state while carrying `destructive: false` (2026-09-21
/// review finding — live file_write over MCP wrote to disk with no opt-in).
fn mcp_tool_call_is_write(tool: &dyn crate::tools::Tool, args: &serde_json::Value) -> bool {
    let metadata = tool.metadata();
    if !metadata.read_only {
        return true;
    }
    match tool.name() {
        // Read-only metadata class, but the METHOD decides: GET/HEAD read,
        // everything else mutates server state.
        "http_request" => !http_method_is_read(args.get("method")),
        // Read-only metadata class, but the ACTION decides (see
        // MUTATING_PAGE_CONTROL_ACTIONS). The schema requires `action`, so
        // an absent/unknown action cannot reach this point.
        "page_control" => {
            let action = args.get("action").and_then(|a| a.as_str());
            match action {
                Some(a) if MUTATING_PAGE_CONTROL_ACTIONS.contains(&a) => true,
                // screenshot/pdf write a destination file only when `path`
                // is given; without it they capture into the result (read).
                Some("screenshot") | Some("pdf") => {
                    args.get("path").and_then(|p| p.as_str()).is_some()
                }
                _ => false,
            }
        }
        "knowledge_auto_extract" => args.get("dry_run").and_then(|v| v.as_bool()) != Some(true),
        _ => false,
    }
}

/// The text of a tools/call result as the client receives it: any tool that
/// copies workspace text into its result can carry a secret — the same leak
/// resources/read had before round 6: a client could `file_read`
/// selfware.toml and receive the raw api_key. A per-tool allowlist
/// (file_read, grep_search, git_diff) missed symbol_search (whole
/// declaration lines), npm_scripts (package.json commands) and context_pack
/// signatures, so EVERY result goes through the model-facing redactor, as
/// sanitize_tool_context does for the agent loop; a result without a secret
/// value (lsp_*, glob_find, directory_tree …) comes back byte for byte.
/// Secret VALUES only, lines intact, each marked inline: the client's model
/// reads (and edits against) this content, so the log redactor's rewrites
/// of ordinary code must not reach it.
///
/// An inline screenshot (`base64_png` from screen_capture / computer_screen
/// with inline=true) is image bytes, not workspace text: it is detached
/// before redaction, as the agent loop does, so the token-shape patterns
/// cannot corrupt it, and put back so the result keeps its shape.
fn redact_tool_result(mut result: Value) -> String {
    let base64_png = result
        .as_object_mut()
        .and_then(|obj| obj.remove("base64_png"));

    let text = match result.as_str() {
        Some(s) => s.to_string(),
        None => serde_json::to_string_pretty(&result).unwrap_or_default(),
    };

    let redaction = crate::safety::redact::redact_for_model(
        &text,
        crate::safety::redact::RedactionContext::Generic,
    );
    let mut text = if redaction.redacted > 0 {
        crate::safety::source_context::with_redaction_note(&redaction.content, redaction.redacted)
    } else {
        redaction.content
    };

    if let Some(png) = base64_png {
        if let Ok(Value::Object(mut map)) = serde_json::from_str::<Value>(&text) {
            map.insert("base64_png".to_string(), png);
            text = serde_json::to_string_pretty(&map).unwrap_or(text);
        }
    }
    text
}

/// Whether the `method` argument of an http_request is a read-only verb.
/// Absent or unparsable method defaults to GET (the tool's schema default);
/// the comparison is case-insensitive (the tool uppercases the method).
fn http_method_is_read(method: Option<&serde_json::Value>) -> bool {
    match method.and_then(|m| m.as_str()) {
        Some(m) => {
            let up = m.to_ascii_uppercase();
            up == "GET" || up == "HEAD"
        }
        None => true, // schema default is GET
    }
}

impl McpServer {
    /// Create a new MCP server with the default tool registry.
    pub fn new() -> Self {
        Self::with_config(None)
    }

    /// Create a new MCP server with a custom project root.
    pub fn with_project_root(project_root: PathBuf) -> Self {
        let project_root_env = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let config = load_mcp_full_config(None);
        let safety_config = config.safety.clone();
        let (registry, run_supervisor, session_taint) = build_mcp_registry_and_taint(config);
        Self {
            registry,
            project_root: project_root.clone(),
            initialized: Arc::new(AtomicBool::new(false)),
            safety: SafetyChecker::with_working_dir(&safety_config, project_root),
            run_supervisor,
            session_taint,
            config_path: None,
            _project_root_env: project_root_env,
        }
    }

    /// Create a new MCP server with an explicit config path override.
    /// When `config_path` is `Some`, the config is loaded from that path
    /// instead of the default search.  This threads the `--config` CLI
    /// flag into the MCP server so it uses the same config as the rest
    /// of the application.
    pub fn with_config(config_path: Option<String>) -> Self {
        let project_root = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let config = load_mcp_full_config(config_path.as_deref());
        let safety_config = config.safety.clone();
        let (registry, run_supervisor, session_taint) = build_mcp_registry_and_taint(config);
        Self {
            registry,
            project_root: project_root.clone(),
            initialized: Arc::new(AtomicBool::new(false)),
            safety: SafetyChecker::with_working_dir(&safety_config, project_root),
            run_supervisor,
            session_taint,
            config_path,
            _project_root_env: PathBuf::from("."),
        }
    }

    /// Create a server with an explicit safety config, bypassing on-disk config
    /// loading. Hermetic: unlike [`Self::new`], the safety checker does not read
    /// the developer's `~/.config/selfware/config.toml`, so tests behave the
    /// same on every machine regardless of local `denied_paths`.
    pub fn with_explicit_safety_config(safety: crate::config::SafetyConfig) -> Self {
        let project_root = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let config = crate::config::Config {
            safety: safety.clone(),
            ..crate::config::Config::default()
        };
        let (registry, run_supervisor, session_taint) = build_mcp_registry_and_taint(config);
        Self {
            registry,
            project_root: project_root.clone(),
            initialized: Arc::new(AtomicBool::new(false)),
            safety: SafetyChecker::with_working_dir(&safety, project_root),
            run_supervisor,
            session_taint,
            config_path: None,
            _project_root_env: PathBuf::from("."),
        }
    }

    /// Create a server with a custom project root and explicit safety config.
    pub fn with_project_root_and_safety_config(
        project_root: PathBuf,
        safety: crate::config::SafetyConfig,
    ) -> Self {
        let project_root_env = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let config = crate::config::Config {
            safety: safety.clone(),
            ..crate::config::Config::default()
        };
        let (registry, run_supervisor, session_taint) = build_mcp_registry_and_taint(config);
        Self {
            registry,
            project_root: project_root.clone(),
            initialized: Arc::new(AtomicBool::new(false)),
            safety: SafetyChecker::with_working_dir(&safety, project_root),
            run_supervisor,
            session_taint,
            config_path: None,
            _project_root_env: project_root_env,
        }
    }

    /// Snapshot the active monotonic `SessionTaintState` on this MCP server.
    pub fn session_taint(&self) -> crate::safety::taint_airlock::SessionTaintState {
        let mut taint = self
            .session_taint
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        taint.merge(&self.run_supervisor.recorded_session_taint());
        if let Some(inherited) =
            crate::supervision::run_supervisor::current_inherited_subagent_taint()
        {
            taint.merge(&inherited);
        }
        taint
    }

    /// Shared [`crate::supervision::RunSupervisor`] bound to this MCP server's `SubagentTool`.
    pub fn run_supervisor(&self) -> &Arc<crate::supervision::RunSupervisor> {
        &self.run_supervisor
    }

    /// Monotonically seed initial `SessionTaintState` onto this MCP server.
    pub fn with_session_taint(
        self,
        taint: crate::safety::taint_airlock::SessionTaintState,
    ) -> Self {
        self.session_taint
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .merge(&taint);
        self
    }

    /// Handle a parsed JSON-RPC request and return a response (or `None` for notifications).
    pub async fn handle_request(&self, request: &JsonRpcRequest) -> Option<JsonRpcResponse> {
        let id = match &request.id {
            Some(id) => id.clone(),
            None => {
                // This is a notification — no response needed.
                self.handle_notification(request).await;
                return None;
            }
        };

        // Gate: methods other than `initialize` and `ping` require the
        // `initialize` handshake to have been completed first (MCP spec).
        // Without this, a client could call `tools/call` before initializing.
        const PRE_INIT_METHODS: &[&str] = &["initialize", "ping", "shutdown"];
        if !self.initialized.load(Ordering::SeqCst)
            && !PRE_INIT_METHODS.contains(&request.method.as_str())
        {
            return Some(JsonRpcResponse {
                jsonrpc: "2.0",
                id,
                result: None,
                error: Some(JsonRpcError {
                    code: INVALID_REQUEST,
                    message: format!(
                        "Method '{}' requires an 'initialize' request first",
                        crate::api::usage::redact_and_bound_preview(&request.method, 120)
                    ),
                    data: None,
                }),
            });
        }

        let (result, error) = match request.method.as_str() {
            "initialize" => self.handle_initialize(&request.params),
            "tools/list" => self.handle_tools_list(&request.params).await,
            "tools/call" => self.handle_tools_call(&request.params).await,
            "prompts/list" => self.handle_prompts_list(&request.params),
            "prompts/get" => self.handle_prompts_get(&request.params),
            "resources/list" => self.handle_resources_list(&request.params),
            "resources/templates/list" => self.handle_resource_templates_list(&request.params),
            "resources/read" => self.handle_resources_read(&request.params).await,
            "ping" => (Some(serde_json::json!({})), None),
            "shutdown" => {
                info!("MCP server received shutdown request");
                (Some(serde_json::json!({})), None)
            }
            _ => (
                None,
                Some(JsonRpcError {
                    code: METHOD_NOT_FOUND,
                    message: format!(
                        "Method not found: {}",
                        crate::api::usage::redact_and_bound_preview(&request.method, 120)
                    ),
                    data: None,
                }),
            ),
        };

        Some(JsonRpcResponse {
            jsonrpc: "2.0",
            id,
            result,
            error,
        })
    }

    /// Handle notifications (no response expected).
    async fn handle_notification(&self, request: &JsonRpcRequest) {
        match request.method.as_str() {
            "notifications/initialized" => {
                info!("MCP client confirmed initialization");
            }
            "notifications/cancelled" => {
                if let Some(params) = &request.params {
                    let request_id = params.get("requestId");
                    debug!(
                        "Client cancelled request: {}",
                        crate::api::usage::redact_and_bound_preview(
                            &format!("{request_id:?}"),
                            120
                        )
                    );
                }
            }
            "notifications/exit" => {
                info!("MCP client sent exit notification");
            }
            _ => {
                debug!(
                    "Unhandled notification: {}",
                    crate::api::usage::redact_and_bound_preview(&request.method, 120)
                );
            }
        }
    }

    // -- Method handlers -----------------------------------------------------

    /// Handle `initialize` request.
    fn handle_initialize(&self, params: &Option<Value>) -> (Option<Value>, Option<JsonRpcError>) {
        // Check the client's requested protocolVersion.  The MCP spec says
        // the server SHOULD negotiate a version.  We support
        // "2024-11-05"; if the client requests a different version we
        // still respond with our version (the client can decide whether
        // to proceed), but we log a warning so the operator is aware.
        if let Some(p) = params {
            if let Some(client_version) = p.get("protocolVersion").and_then(|v| v.as_str()) {
                if client_version != MCP_PROTOCOL_VERSION {
                    tracing::warn!(
                        "MCP client requested protocol version '{}', we support '{}'",
                        crate::api::usage::redact_and_bound_preview(client_version, 64),
                        MCP_PROTOCOL_VERSION
                    );
                }
            }
        }

        self.initialized.store(true, Ordering::SeqCst);

        let result = serde_json::json!({
            "protocolVersion": MCP_PROTOCOL_VERSION,
            "capabilities": {
                "tools": {},
                "prompts": {
                    "listChanged": false
                },
                "resources": {
                    "subscribe": false,
                    "listChanged": false
                }
            },
            "serverInfo": {
                "name": SERVER_NAME,
                "version": SERVER_VERSION
            }
        });

        info!("MCP server initialized (protocol {})", MCP_PROTOCOL_VERSION);
        (Some(result), None)
    }

    fn validate_unpaginated_list_cursor(
        method: &str,
        params: &Option<Value>,
    ) -> Option<JsonRpcError> {
        let Some(p) = params else {
            return None;
        };
        match p.get("cursor") {
            None | Some(Value::Null) => None,
            Some(_) => Some(JsonRpcError {
                code: INVALID_PARAMS,
                message: format!(
                    "Invalid cursor for {method}: server returns full single-page catalog and does not issue pagination cursors"
                ),
                data: None,
            }),
        }
    }

    /// Handle `tools/list` request.
    async fn handle_tools_list(
        &self,
        params: &Option<Value>,
    ) -> (Option<Value>, Option<JsonRpcError>) {
        if let Some(err) = Self::validate_unpaginated_list_cursor("tools/list", params) {
            return (None, Some(err));
        }
        let registry = self.registry.read().await;
        let tools: Vec<Value> = registry
            .list()
            .iter()
            .map(|tool| {
                serde_json::json!({
                    "name": tool.name(),
                    "description": tool.description(),
                    "inputSchema": tool.schema()
                })
            })
            .collect();

        debug!("tools/list returning {} tools", tools.len());
        (Some(serde_json::json!({ "tools": tools })), None)
    }

    /// Handle `tools/call` request.
    ///
    /// If the requested tool exists but has not been activated yet (it's
    /// deferred), it is activated on demand — the same way the agent's tool
    /// discovery activates tools — so that every tool advertised by
    /// `tools/list` can actually be called.
    ///
    /// **Concurrency note:** The registry is behind an `Arc<RwLock<…>>`.
    /// Read locks are used for schema validation and tool lookup.  A *brief*
    /// write lock is taken only for the `activate` call, and it is dropped
    /// before the tool-execution `.await` so that concurrent calls are not
    /// serialized by the lock.
    async fn handle_tools_call(
        &self,
        params: &Option<Value>,
    ) -> (Option<Value>, Option<JsonRpcError>) {
        let params = match params {
            Some(p) => p,
            None => {
                return (
                    None,
                    Some(JsonRpcError {
                        code: INVALID_PARAMS,
                        message: "Missing params for tools/call".to_string(),
                        data: None,
                    }),
                );
            }
        };

        let tool_name = match params.get("name").and_then(|n| n.as_str()) {
            Some(name) => name,
            None => {
                return (
                    None,
                    Some(JsonRpcError {
                        code: INVALID_PARAMS,
                        message: "Missing 'name' parameter in tools/call".to_string(),
                        data: None,
                    }),
                );
            }
        };

        let arguments = match params.get("arguments") {
            None | Some(Value::Null) => serde_json::json!({}),
            Some(v) => v.clone(),
        };

        let safe_tool_name = crate::api::usage::redact_and_bound_preview(tool_name, 120);
        debug!(
            "tools/call: {} with args: {}",
            safe_tool_name,
            crate::mcp::tool_bridge::format_mcp_tool_args_preview(&arguments)
        );

        // Validate the provided arguments against the tool's declared input
        // schema *before* executing.  Without this, a client could call a
        // tool with missing required fields or wrong argument types and the
        // tool would receive malformed input, potentially causing confusing
        // errors or undefined behaviour.  On mismatch we return a proper
        // JSON-RPC invalid-params error.
        //
        // If the tool is not registered, skip validation (the execute call
        // below will produce a tool-not-found error response).  If the tool
        // is registered but exposes no usable schema (e.g. schema is not an
        // object), skip validation for that tool.
        {
            let registry = self.registry.read().await;
            if let Some(tool) = registry.get(tool_name) {
                let schema = tool.schema();
                if schema.is_object() {
                    if let Err(e) =
                        crate::tools::validate_tool_arguments_schema(tool_name, &schema, &arguments)
                    {
                        return (
                            None,
                            Some(JsonRpcError {
                                code: INVALID_PARAMS,
                                message: crate::api::usage::redact_and_bound_preview(
                                    &e.to_string(),
                                    400,
                                ),
                                data: Some(serde_json::json!({
                                    "tool": safe_tool_name,
                                    "arguments": crate::api::usage::redact_json_value_secrets(&arguments),
                                })),
                            }),
                        );
                    }
                }
            }
        }

        let args_str = arguments.to_string();
        let fake_call = crate::api::types::ToolCall {
            id: "mcp".to_string(),
            call_type: "function".to_string(),
            function: crate::api::types::ToolFunction {
                name: tool_name.to_string(),
                arguments: args_str.clone(),
            },
        };
        let current_taint = self.session_taint();
        let tool_meta = {
            let registry = self.registry.read().await;
            match crate::safety::taint_airlock::evaluate_pre_tool_policy(
                &self.safety,
                &registry,
                &current_taint,
                &fake_call,
            ) {
                Ok(meta) => meta,
                Err(crate::safety::taint_airlock::PreToolPolicyDenial::Safety(e)) => {
                    let response = serde_json::json!({
                        "content": [
                            {
                                "type": "text",
                                "text": format!(
                                    "Blocked by safety checker: {}",
                                    crate::api::usage::redact_and_bound_preview(&e.to_string(), 400)
                                )
                            }
                        ],
                        "isError": true
                    });
                    return (Some(response), None);
                }
                Err(crate::safety::taint_airlock::PreToolPolicyDenial::TaintAirlock {
                    reason,
                    ..
                }) => {
                    let response = serde_json::json!({
                        "content": [
                            {
                                "type": "text",
                                "text": format!(
                                    "Blocked by session taint airlock: {}",
                                    crate::api::usage::redact_and_bound_preview(&reason, 400)
                                )
                            }
                        ],
                        "isError": true
                    });
                    return (Some(response), None);
                }
            }
        };

        // MCP has no interactive confirmation channel: a connected client
        // can be ANY external AI tool, and the agent loop's destructive-op
        // confirmation prompt (src/safety/confirm.rs) cannot run over
        // stdio JSON-RPC. Refuse every WRITE-CAPABLE tool — not just the
        // destructive class — unless the operator explicitly opted in by
        // starting the server with SELFWARE_MCP_ALLOW_DESTRUCTIVE=1. The
        // write class is keyed on the tool's safety metadata (read_only)
        // plus per-call method detection for http_request (see
        // mcp_tool_call_is_write); `is_destructive` alone is not the
        // boundary because file_write/file_edit/git_commit/browser_eval
        // modify disk, git history or remote state while being non-
        // destructive, and http_request/browser_eval carried read-only
        // metadata (2026-09-21 review finding). The refusal is a normal
        // tool result (isError: true), not a protocol error, so the client
        // can surface the reason to its user.
        if !mcp_destructive_tools_allowed() {
            let is_write = {
                let registry = self.registry.read().await;
                registry
                    .get(tool_name)
                    .is_some_and(|tool| mcp_tool_call_is_write(tool, &arguments))
            };
            if is_write {
                let response = serde_json::json!({
                    "content": [
                        {
                            "type": "text",
                            "text": format!(
                                "Refused: tool '{}' can modify state and MCP provides no confirmation channel. \
                                 To allow write-capable tools over MCP, restart the server with SELFWARE_MCP_ALLOW_DESTRUCTIVE=1.",
                                tool_name
                            )
                        }
                    ],
                    "isError": true
                });
                return (Some(response), None);
            }
        }

        // If the tool exists but hasn't been activated yet, activate it on
        // demand so that every tool advertised in tools/list is actually
        // callable.  This mirrors how the agent's tool discovery activates
        // deferred tools before first use.
        //
        // We take a brief write lock for `activate` and drop it immediately
        // — never holding it across the `execute` await below, to avoid
        // serializing concurrent tool calls.
        {
            let needs_activate = {
                let registry = self.registry.read().await;
                registry.get(tool_name).is_some() && registry.get_activated(tool_name).is_none()
            };
            if needs_activate {
                debug!(
                    "tools/call: activating deferred tool '{}' on demand",
                    tool_name
                );
                let mut registry = self.registry.write().await;
                registry.activate(tool_name);
            }
        }

        let result = {
            let registry = self.registry.read().await;
            registry.execute(tool_name, arguments).await
        };

        {
            let ws_root = crate::safety::taint_airlock::derive_effective_taint_workspace_root(
                &self.project_root,
                self.safety.safety_config(),
            );
            let post_outcome = match &result {
                Ok(val) => {
                    let raw_ok =
                        crate::agent::tool_dispatch::tool_result_value_indicates_success(val)
                            || crate::safety::taint_airlock::tool_result_carries_read_content(
                                tool_name, val,
                            );
                    crate::safety::taint_airlock::PostToolOutcome::ExecutedCompleted {
                        raw_success: raw_ok,
                        effective_success: raw_ok,
                    }
                }
                Err(err) => crate::safety::taint_airlock::PostToolOutcome::ExecutedFailed(
                    crate::safety::taint_airlock::ExecutedFailureKind::from_anyhow_error(err),
                ),
            };
            let sup_recorded = self.run_supervisor.recorded_session_taint();
            let mut guard = self
                .session_taint
                .write()
                .unwrap_or_else(|e| e.into_inner());
            if sup_recorded.is_tainted() {
                guard.merge(&sup_recorded);
            }
            crate::safety::taint_airlock::record_post_tool_taint_outcome(
                &mut guard,
                tool_name,
                &args_str,
                &ws_root,
                &tool_meta,
                post_outcome,
            );
            if let Ok(ref val) = result {
                crate::safety::taint_airlock::record_visual_or_ui_tree_injection_taint_value(
                    &mut guard, tool_name, val,
                );
            }
            if guard.is_tainted() {
                crate::supervision::run_supervisor::record_current_subagent_taint(&guard);
            }
        }

        match result {
            Ok(result) => {
                // Honor structured tool error indicators (AGENTS.md Rule 3)
                // before redacting the payload into text.
                let is_error = result
                    .get("isError")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                    || result.get("success").and_then(Value::as_bool) == Some(false);

                // Convert tool result to MCP content format, secrets
                // redacted before the content leaves the process.
                let text = redact_tool_result(result);

                let response = serde_json::json!({
                    "content": [
                        {
                            "type": "text",
                            "text": text
                        }
                    ],
                    "isError": is_error
                });
                (Some(response), None)
            }
            Err(err) => {
                let safe_err =
                    crate::api::usage::redact_and_bound_preview(&format!("{err:#}"), 1024);
                let response = serde_json::json!({
                    "content": [
                        {
                            "type": "text",
                            "text": format!("Error: {safe_err}")
                        }
                    ],
                    "isError": true
                });
                (Some(response), None)
            }
        }
    }

    /// Handle `prompts/list` request.
    fn handle_prompts_list(&self, params: &Option<Value>) -> (Option<Value>, Option<JsonRpcError>) {
        if let Some(err) = Self::validate_unpaginated_list_cursor("prompts/list", params) {
            return (None, Some(err));
        }
        let prompts = vec![serde_json::json!({
            "name": "mobile_substrate_capabilities",
            "description": "Token-measured system prompt mapping all 7 FunctionGemma router tools, 12 PeripheralInterface HAL building blocks, 15 PeripheralCommands, 27 UiNode widgets, 10 SwlActions, and Solana Seeker + BrowserStack iPhone/Android capabilities & fallbacks.",
            "arguments": [
                {
                    "name": "devices",
                    "description": "Optional comma-separated device slugs (e.g. 'solana_seeker,iphone_16_pro,iphone_se_2022')",
                    "required": false
                },
                {
                    "name": "max_tokens",
                    "description": "Optional integer token budget ceiling (measured via estimate_content_tokens; fails closed if exceeded)",
                    "required": false
                }
            ]
        })];
        (Some(serde_json::json!({ "prompts": prompts })), None)
    }

    /// Handle `prompts/get` request.
    fn handle_prompts_get(&self, params: &Option<Value>) -> (Option<Value>, Option<JsonRpcError>) {
        let Some(p) = params else {
            return (
                None,
                Some(JsonRpcError {
                    code: INVALID_PARAMS,
                    message: "Missing params for prompts/get".to_string(),
                    data: None,
                }),
            );
        };
        let Some(name) = p.get("name").and_then(Value::as_str) else {
            return (
                None,
                Some(JsonRpcError {
                    code: INVALID_PARAMS,
                    message: "Missing 'name' parameter in prompts/get".to_string(),
                    data: None,
                }),
            );
        };
        if name != "mobile_substrate_capabilities" {
            return (
                None,
                Some(JsonRpcError {
                    code: INVALID_PARAMS,
                    message: format!(
                        "Unknown prompt: {}",
                        crate::api::usage::redact_and_bound_preview(name, 120)
                    ),
                    data: None,
                }),
            );
        }

        let args_obj = p.get("arguments");
        let devices: Vec<String> = args_obj
            .and_then(|a| a.get("devices"))
            .and_then(Value::as_str)
            .map(|csv| {
                csv.split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();

        let max_tokens = match args_obj.and_then(|a| a.get("max_tokens")) {
            None | Some(Value::Null) => None,
            Some(Value::Number(n)) => match n.as_u64() {
                Some(v) => Some(v as usize),
                None => {
                    return (
                        None,
                        Some(JsonRpcError {
                            code: INVALID_PARAMS,
                            message: "max_tokens must be a non-negative integer".to_string(),
                            data: None,
                        }),
                    );
                }
            },
            Some(Value::String(s)) => match s.trim().parse::<usize>() {
                Ok(v) => Some(v),
                Err(_) => {
                    return (
                        None,
                        Some(JsonRpcError {
                            code: INVALID_PARAMS,
                            message: format!(
                                "invalid max_tokens integer '{}'",
                                crate::api::usage::redact_and_bound_preview(s, 64)
                            ),
                            data: None,
                        }),
                    );
                }
            },
            _ => {
                return (
                    None,
                    Some(JsonRpcError {
                        code: INVALID_PARAMS,
                        message: "max_tokens must be an integer or numeric string".to_string(),
                        data: None,
                    }),
                );
            }
        };

        let fleet = crate::cli::mobile_cmd::default_mobile_fleet();
        match crate::cli::mobile_cmd::render_mobile_agent_prompt(&fleet, &devices, max_tokens) {
            Ok(rendered) if rendered.fits => {
                let text = rendered.prompt.unwrap_or_default();
                (
                    Some(serde_json::json!({
                        "description": format!(
                            "Selfware Mobile Substrate capability & tool prompt ({} devices, {} measured tokens)",
                            rendered.device_count, rendered.measured_tokens
                        ),
                        "measuredTokens": rendered.measured_tokens,
                        "messages": [
                            {
                                "role": "user",
                                "content": {
                                    "type": "text",
                                    "text": text
                                }
                            }
                        ]
                    })),
                    None,
                )
            }
            Ok(rendered) => (
                None,
                Some(JsonRpcError {
                    code: INVALID_PARAMS,
                    message: format!(
                        "Prompt exceeds max_tokens budget: measured {} tokens > cap {} tokens (shortfall: {} tokens)",
                        rendered.measured_tokens,
                        rendered.max_tokens.unwrap_or(0),
                        rendered.shortfall_tokens
                    ),
                    data: Some(serde_json::json!({
                        "fits": false,
                        "measured_tokens": rendered.measured_tokens,
                        "max_tokens": rendered.max_tokens,
                        "shortfall_tokens": rendered.shortfall_tokens
                    })),
                }),
            ),
            Err(e) => (
                None,
                Some(JsonRpcError {
                    code: INVALID_PARAMS,
                    message: crate::api::usage::redact_and_bound_preview(&e.to_string(), 300),
                    data: None,
                }),
            ),
        }
    }

    /// Handle `resources/list` request.
    fn handle_resources_list(
        &self,
        params: &Option<Value>,
    ) -> (Option<Value>, Option<JsonRpcError>) {
        if let Some(err) = Self::validate_unpaginated_list_cursor("resources/list", params) {
            return (None, Some(err));
        }
        let resources = vec![
            serde_json::json!({
                "uri": "selfware://project/files",
                "name": "Project Files",
                "description": "List project files in the working directory (bounded to depth 8 and 10,000 files; check truncated/stop_reason in payload)",
                "mimeType": "application/json"
            }),
            serde_json::json!({
                "uri": "selfware://project/structure",
                "name": "Project Structure",
                "description": "Directory tree of the project (bounded to depth 4 and 2,000 entries)",
                "mimeType": "text/plain"
            }),
            serde_json::json!({
                "uri": "selfware://config",
                "name": "Selfware Configuration",
                "description": "Current selfware configuration",
                "mimeType": "application/json"
            }),
        ];

        (Some(serde_json::json!({ "resources": resources })), None)
    }

    /// Handle `resources/templates/list` request.
    fn handle_resource_templates_list(
        &self,
        params: &Option<Value>,
    ) -> (Option<Value>, Option<JsonRpcError>) {
        if let Some(err) =
            Self::validate_unpaginated_list_cursor("resources/templates/list", params)
        {
            return (None, Some(err));
        }
        (Some(serde_json::json!({ "resourceTemplates": [] })), None)
    }

    /// Handle `resources/read` request.
    async fn handle_resources_read(
        &self,
        params: &Option<Value>,
    ) -> (Option<Value>, Option<JsonRpcError>) {
        let params = match params {
            Some(p) => p,
            None => {
                return (
                    None,
                    Some(JsonRpcError {
                        code: INVALID_PARAMS,
                        message: "Missing params for resources/read".to_string(),
                        data: None,
                    }),
                );
            }
        };

        let uri = match params.get("uri").and_then(|u| u.as_str()) {
            Some(uri) => uri,
            None => {
                return (
                    None,
                    Some(JsonRpcError {
                        code: INVALID_PARAMS,
                        message: "Missing 'uri' parameter in resources/read".to_string(),
                        data: None,
                    }),
                );
            }
        };

        match uri {
            "selfware://project/files" => {
                let listing = self.list_project_files_with_limits(8, 10_000);
                let payload = serde_json::json!({
                    "files": listing.files,
                    "total_returned": listing.total_returned,
                    "omitted_non_utf8": listing.omitted_non_utf8,
                    "truncated": listing.truncated,
                    "max_depth": listing.max_depth,
                    "max_files": listing.max_files,
                    "stop_reason": listing.stop_reason,
                });
                let content = serde_json::to_string_pretty(&payload).unwrap_or_default();
                (
                    Some(serde_json::json!({
                        "contents": [{
                            "uri": uri,
                            "mimeType": "application/json",
                            "text": content
                        }]
                    })),
                    None,
                )
            }
            "selfware://project/structure" => {
                let tree = self.build_directory_tree(&self.project_root, 0, 4);
                (
                    Some(serde_json::json!({
                        "contents": [{
                            "uri": uri,
                            "mimeType": "text/plain",
                            "text": tree
                        }]
                    })),
                    None,
                )
            }
            "selfware://config" => {
                let config = match crate::config::Config::load(self.config_path.as_deref()) {
                    Ok(cfg) => {
                        // SECURITY: never hand secrets to MCP clients.
                        // RedactedString's Serialize impl emits the REAL
                        // value (so TOML config round-trips keep working),
                        // which used to leak the raw
                        // SELFWARE_API_KEY/OPENROUTER_API_KEY — and the
                        // per-server MCP env maps (GITHUB_TOKEN etc.) — to
                        // any connected client. Serialize a redacted view.
                        let mut value = serde_json::to_value(&cfg).unwrap_or_default();
                        crate::config::model::redact_config_secrets(&mut value);
                        serde_json::to_string_pretty(&value).unwrap_or_default()
                    }
                    Err(e) => serde_json::json!({
                        "error": crate::api::usage::redact_and_bound_preview(&e.to_string(), 300)
                    })
                    .to_string(),
                };
                (
                    Some(serde_json::json!({
                        "contents": [{
                            "uri": uri,
                            "mimeType": "application/json",
                            "text": config
                        }]
                    })),
                    None,
                )
            }
            _ => {
                if let Some(file_path) = uri.strip_prefix("selfware://project/file/") {
                    self.read_project_file(uri, file_path)
                } else {
                    (
                        None,
                        Some(JsonRpcError {
                            code: INVALID_PARAMS,
                            message: format!(
                                "Unknown resource URI: {}",
                                crate::api::usage::redact_and_bound_preview(uri, 240)
                            ),
                            data: None,
                        }),
                    )
                }
            }
        }
    }

    // -- Resource helpers ----------------------------------------------------

    /// List project files (up to a bounded limit).
    #[cfg(test)]
    fn list_project_files(&self) -> Vec<String> {
        self.list_project_files_with_limits(8, 10_000).files
    }

    fn discovery_root_refusal_reason(&self, root: &Path) -> Option<&'static str> {
        if crate::safety::source_context::discovery_root_is_private(root) {
            return Some("private_root");
        }
        let norm_root = crate::safety::checker::normalize_path(root);
        let probe_denied = if root == self.project_root {
            self.safety.check_path("__selfware_root_probe__").is_err()
        } else {
            self.safety
                .check_path(&root.join("__selfware_root_probe__").to_string_lossy())
                .is_err()
        };
        if self.safety.is_path_denied(root)
            || self.safety.is_path_denied(&norm_root)
            || probe_denied
        {
            return Some("denied_root");
        }
        None
    }

    fn list_project_files_with_limits(
        &self,
        max_depth: usize,
        max_files: usize,
    ) -> ProjectFilesListing {
        let mut files = Vec::new();
        let mut hit_max_files = false;
        let mut hit_max_depth = false;
        let mut hit_walk_error = false;
        let mut hit_unsafe_file = false;
        let mut omitted_non_utf8 = 0usize;
        let mut hit_non_utf8_dir = false;
        let root_refusal = self.discovery_root_refusal_reason(&self.project_root);
        let hit_root_error = root_refusal.is_none()
            && !std::fs::symlink_metadata(&self.project_root)
                .is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink());

        if root_refusal.is_none() && !hit_root_error {
            let walker = walkdir::WalkDir::new(&self.project_root)
                .max_depth(max_depth.saturating_add(1))
                .into_iter()
                .filter_entry(|e| {
                    if e.depth() == 0 {
                        return true;
                    }
                    let raw_name = e.file_name();
                    if raw_name.as_encoded_bytes().first() == Some(&b'.') {
                        return false;
                    }
                    if let Some(name) = raw_name.to_str() {
                        // Skip hidden dirs, target, node_modules, etc.
                        if name.starts_with('.')
                            || name == "target"
                            || name == "node_modules"
                            || name == "__pycache__"
                            || name == ".git"
                        {
                            return false;
                        }
                    }
                    if let Ok(relative) = e.path().strip_prefix(&self.project_root) {
                        if let Some(rel_str) = relative.to_str() {
                            if self.is_discovery_rel_path_policy_ignored(
                                relative,
                                rel_str,
                                e.path_is_symlink(),
                            ) {
                                return false;
                            }
                        }
                    }
                    true
                });

            for entry in walker {
                match entry {
                    Ok(entry) => {
                        if entry.depth() > max_depth {
                            let visible_beyond_cap = entry.path_is_symlink()
                                || entry.file_type().is_dir()
                                || entry.file_type().is_file();
                            if visible_beyond_cap {
                                hit_max_depth = true;
                            }
                            continue;
                        }
                        if entry.depth() > 0 && entry.path_is_symlink() {
                            hit_unsafe_file = true;
                            continue;
                        }
                        if entry.depth() > 0
                            && entry.file_type().is_dir()
                            && entry.file_name().to_str().is_none()
                        {
                            hit_non_utf8_dir = true;
                        }
                        if entry.file_type().is_file() {
                            if let Ok(relative) = entry.path().strip_prefix(&self.project_root) {
                                let Some(rel_str) = relative.to_str() else {
                                    omitted_non_utf8 = omitted_non_utf8.saturating_add(1);
                                    continue;
                                };
                                if !self.is_discovery_rel_path_policy_ignored(
                                    relative,
                                    rel_str,
                                    entry.path_is_symlink(),
                                ) {
                                    if crate::safety::source_context::broad_discovery_file_is_safe(
                                        entry.path(),
                                    ) {
                                        if files.len() >= max_files {
                                            hit_max_files = true;
                                            break;
                                        }
                                        files.push(rel_str.to_string());
                                    } else {
                                        hit_unsafe_file = true;
                                    }
                                }
                            }
                        }
                    }
                    Err(_) => {
                        hit_walk_error = true;
                    }
                }
            }
        }

        if hit_non_utf8_dir && omitted_non_utf8 == 0 {
            omitted_non_utf8 = 1;
        }

        let mut reasons = Vec::new();
        if let Some(reason) = root_refusal {
            reasons.push(reason);
        }
        if hit_root_error {
            reasons.push("walk_error");
        }
        if hit_max_files {
            reasons.push("max_files");
        }
        if hit_max_depth {
            reasons.push("max_depth");
        }
        if hit_walk_error && !hit_root_error {
            reasons.push("walk_error");
        }
        if hit_unsafe_file {
            reasons.push("unsafe_file");
        }
        if omitted_non_utf8 > 0 {
            reasons.push("invalid_utf8_path");
        }
        let truncated = !reasons.is_empty();
        let stop_reason = if reasons.is_empty() {
            None
        } else {
            Some(reasons.join(","))
        };
        let total_returned = files.len();

        ProjectFilesListing {
            files,
            total_returned,
            omitted_non_utf8,
            truncated,
            max_depth,
            max_files,
            stop_reason,
        }
    }

    /// Build a simple directory tree string, bounded in both depth and total entries.
    fn build_directory_tree(&self, path: &Path, depth: usize, max_depth: usize) -> String {
        const MAX_TREE_ENTRIES: usize = 2_000;
        self.build_directory_tree_with_limits(path, depth, max_depth, MAX_TREE_ENTRIES)
    }

    fn build_directory_tree_with_limits(
        &self,
        path: &Path,
        depth: usize,
        max_depth: usize,
        max_entries: usize,
    ) -> String {
        const MAX_OMITTED_SCAN: usize = 10_000;
        self.build_directory_tree_with_scan_cap(
            path,
            depth,
            max_depth,
            max_entries,
            MAX_OMITTED_SCAN,
        )
    }

    fn build_directory_tree_with_scan_cap(
        &self,
        path: &Path,
        depth: usize,
        max_depth: usize,
        max_entries: usize,
        max_omitted_scan: usize,
    ) -> String {
        let mut remaining = max_entries;
        let mut omitted = 0usize;
        let mut omitted_capped = false;
        let mut unreadable_dirs = 0usize;
        let mut tree = self.build_directory_tree_bounded(
            path,
            depth,
            max_depth,
            max_omitted_scan,
            &mut remaining,
            &mut omitted,
            &mut omitted_capped,
            &mut unreadable_dirs,
        );
        if omitted >= max_omitted_scan {
            omitted_capped = true;
        }
        if omitted > 0 || unreadable_dirs > 0 {
            let omitted_label = if omitted_capped {
                format!("omitted at least {} entries", max_omitted_scan)
            } else {
                format!("omitted {} entries", omitted)
            };
            if unreadable_dirs > 0 {
                tree.push_str(&format!(
                    "... [truncated: {}, unreadable_entries={} (max_depth={}, max_entries={})]\n",
                    omitted_label, unreadable_dirs, max_depth, max_entries
                ));
            } else {
                tree.push_str(&format!(
                    "... [truncated: {} (max_depth={}, max_entries={})]\n",
                    omitted_label, max_depth, max_entries
                ));
            }
        }
        tree
    }

    /// Whether `relative` (`rel_str`) under `self.project_root` is excluded by
    /// configured deny rules, private-discovery rules, or allow-list policy.
    ///
    /// For non-symlink entries (`!is_symlink`) whose `check_path` fails solely
    /// with `SafetyError::PathCanonicalizationFailed` because `open(O_RDONLY)`
    /// hit `EACCES` on a `0o000` directory/file, keep the entry visible to the
    /// walker (unless excluded by `denied_paths` or `allowed_paths`) so
    /// `read_dir` / `open_broad_discovery_regular` surfaces `unreadable_entries`
    /// / `walk_error` instead of silently pretending the entry does not exist.
    fn is_discovery_rel_path_policy_ignored(
        &self,
        relative: &Path,
        rel_str: &str,
        is_symlink: bool,
    ) -> bool {
        if crate::safety::source_context::path_contains_private_discovery_state(relative)
            || self.safety.matches_configured_path_rule(rel_str)
        {
            return true;
        }
        match self.safety.check_path(rel_str) {
            Ok(()) => false,
            Err(crate::errors::SelfwareError::Safety(
                crate::errors::SafetyError::PathCanonicalizationFailed { .. },
            )) if !is_symlink => {
                if self.safety.config.allowed_paths.is_empty() {
                    false
                } else {
                    let base_canon = self
                        .project_root
                        .canonicalize()
                        .unwrap_or_else(|_| self.project_root.clone());
                    let candidate_canon = base_canon.join(relative);
                    let validator = crate::safety::path_validator::PathValidator::new(
                        &self.safety.config,
                        self.project_root.clone(),
                    );
                    !validator
                        .is_path_in_allowed_list(&candidate_canon.to_string_lossy(), rel_str)
                        .unwrap_or(false)
                }
            }
            Err(_) => true,
        }
    }

    fn classify_tree_entry(&self, entry: &std::fs::DirEntry) -> TreeEntryClass {
        let raw_name = entry.file_name();
        if raw_name.as_encoded_bytes().first() == Some(&b'.') {
            return TreeEntryClass::Ignored;
        }
        let Some(name) = raw_name.to_str() else {
            return TreeEntryClass::NonUtf8;
        };
        if name.starts_with('.')
            || name == "target"
            || name == "node_modules"
            || name == "__pycache__"
        {
            return TreeEntryClass::Ignored;
        }
        let Ok(ft) = entry.file_type() else {
            return TreeEntryClass::UnsafeOrUnreadable;
        };
        if let Ok(relative) = entry.path().strip_prefix(&self.project_root) {
            let Some(rel_str) = relative.to_str() else {
                return TreeEntryClass::NonUtf8;
            };
            if self.is_discovery_rel_path_policy_ignored(relative, rel_str, ft.is_symlink()) {
                return TreeEntryClass::Ignored;
            }
        }
        if ft.is_symlink() {
            return TreeEntryClass::UnsafeOrUnreadable;
        }
        if ft.is_dir() {
            TreeEntryClass::Dir
        } else if ft.is_file()
            && crate::safety::source_context::broad_discovery_file_is_safe(&entry.path())
        {
            TreeEntryClass::File
        } else {
            TreeEntryClass::UnsafeOrUnreadable
        }
    }

    fn count_omitted_tree_entries(
        &self,
        path: &Path,
        max_omitted_scan: usize,
        omitted: &mut usize,
        omitted_capped: &mut bool,
        unreadable_dirs: &mut usize,
    ) {
        if *omitted >= max_omitted_scan {
            *omitted_capped = true;
            return;
        }
        *omitted = omitted.saturating_add(1);
        if *omitted >= max_omitted_scan {
            *omitted_capped = true;
        }
        let mut stack = vec![path.to_path_buf()];
        while let Some(dir) = stack.pop() {
            if *omitted >= max_omitted_scan {
                *omitted_capped = true;
                break;
            }
            let entries = match std::fs::read_dir(&dir) {
                Ok(entries) => entries,
                Err(_) => {
                    *unreadable_dirs = unreadable_dirs.saturating_add(1);
                    continue;
                }
            };
            let mut valid_entries = Vec::new();
            for entry_res in entries {
                match entry_res {
                    Ok(entry) => valid_entries.push(entry),
                    Err(_) => *unreadable_dirs = unreadable_dirs.saturating_add(1),
                }
            }
            valid_entries.sort_by_key(|e| e.file_name());
            for entry in valid_entries {
                if *omitted >= max_omitted_scan {
                    *omitted_capped = true;
                    break;
                }
                match self.classify_tree_entry(&entry) {
                    TreeEntryClass::Ignored => {}
                    TreeEntryClass::UnsafeOrUnreadable => {
                        *unreadable_dirs = unreadable_dirs.saturating_add(1);
                    }
                    TreeEntryClass::NonUtf8 => {
                        *omitted = omitted.saturating_add(1);
                        if *omitted >= max_omitted_scan {
                            *omitted_capped = true;
                        }
                        *unreadable_dirs = unreadable_dirs.saturating_add(1);
                    }
                    TreeEntryClass::Dir => {
                        *omitted = omitted.saturating_add(1);
                        if *omitted >= max_omitted_scan {
                            *omitted_capped = true;
                        }
                        stack.push(entry.path());
                    }
                    TreeEntryClass::File => {
                        *omitted = omitted.saturating_add(1);
                        if *omitted >= max_omitted_scan {
                            *omitted_capped = true;
                        }
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn build_directory_tree_bounded(
        &self,
        path: &Path,
        depth: usize,
        max_depth: usize,
        max_omitted_scan: usize,
        remaining: &mut usize,
        omitted: &mut usize,
        omitted_capped: &mut bool,
        unreadable_dirs: &mut usize,
    ) -> String {
        if depth == 0 {
            if let Some(reason) = self.discovery_root_refusal_reason(path) {
                let policy = if reason == "private_root" {
                    "discovery policy"
                } else {
                    "safety policy"
                };
                return format!("... [truncated: {reason} refused by {policy}]\n");
            }
        }
        if depth >= max_depth || *remaining == 0 {
            self.count_omitted_tree_entries(
                path,
                max_omitted_scan,
                omitted,
                omitted_capped,
                unreadable_dirs,
            );
            return String::new();
        }

        let mut result = String::new();
        let indent = "  ".repeat(depth);

        let Some(dir_name) = path
            .file_name()
            .and_then(|n| n.to_str())
            .or_else(|| path.to_str())
        else {
            if *omitted >= max_omitted_scan {
                *omitted_capped = true;
            } else {
                *omitted = omitted.saturating_add(1);
                if *omitted >= max_omitted_scan {
                    *omitted_capped = true;
                }
            }
            *unreadable_dirs = unreadable_dirs.saturating_add(1);
            return String::new();
        };
        result.push_str(&format!("{}{}/\n", indent, dir_name));
        *remaining = remaining.saturating_sub(1);

        match std::fs::read_dir(path) {
            Ok(entries) => {
                let mut valid_entries = Vec::new();
                for entry_res in entries {
                    match entry_res {
                        Ok(entry) => valid_entries.push(entry),
                        Err(_) => *unreadable_dirs = unreadable_dirs.saturating_add(1),
                    }
                }
                valid_entries.sort_by_key(|e| e.file_name());

                for entry in valid_entries {
                    let is_dir = match self.classify_tree_entry(&entry) {
                        TreeEntryClass::Ignored => continue,
                        TreeEntryClass::UnsafeOrUnreadable => {
                            *unreadable_dirs = unreadable_dirs.saturating_add(1);
                            continue;
                        }
                        TreeEntryClass::NonUtf8 => {
                            if *omitted >= max_omitted_scan {
                                *omitted_capped = true;
                            } else {
                                *omitted = omitted.saturating_add(1);
                                if *omitted >= max_omitted_scan {
                                    *omitted_capped = true;
                                }
                            }
                            *unreadable_dirs = unreadable_dirs.saturating_add(1);
                            continue;
                        }
                        TreeEntryClass::Dir => true,
                        TreeEntryClass::File => false,
                    };
                    if is_dir {
                        result.push_str(&self.build_directory_tree_bounded(
                            &entry.path(),
                            depth + 1,
                            max_depth,
                            max_omitted_scan,
                            remaining,
                            omitted,
                            omitted_capped,
                            unreadable_dirs,
                        ));
                    } else if *remaining == 0 {
                        if *omitted >= max_omitted_scan {
                            *omitted_capped = true;
                        } else {
                            *omitted = omitted.saturating_add(1);
                            if *omitted >= max_omitted_scan {
                                *omitted_capped = true;
                            }
                        }
                    } else {
                        let file_name = entry.file_name();
                        let Some(name) = file_name.to_str() else {
                            if *omitted >= max_omitted_scan {
                                *omitted_capped = true;
                            } else {
                                *omitted = omitted.saturating_add(1);
                                if *omitted >= max_omitted_scan {
                                    *omitted_capped = true;
                                }
                            }
                            *unreadable_dirs = unreadable_dirs.saturating_add(1);
                            continue;
                        };
                        result.push_str(&format!("{}  {}\n", indent, name));
                        *remaining = remaining.saturating_sub(1);
                    }
                }
            }
            Err(_) => {
                *unreadable_dirs = unreadable_dirs.saturating_add(1);
            }
        }

        result
    }

    /// Read a project file by relative path.
    fn read_project_file(
        &self,
        uri: &str,
        relative_path: &str,
    ) -> (Option<Value>, Option<JsonRpcError>) {
        let access_denied = || {
            (
                None,
                Some(JsonRpcError {
                    code: INVALID_PARAMS,
                    message: format!("Access denied: path '{}' is not permitted", relative_path),
                    data: None,
                }),
            )
        };

        let relative_clean = relative_path.trim().trim_start_matches("./");
        let relative_path_obj = Path::new(relative_clean);
        if relative_clean.is_empty()
            || crate::safety::source_context::discovery_root_is_private(&self.project_root)
            || crate::safety::source_context::path_contains_private_discovery_state(
                relative_path_obj,
            )
            || self.safety.is_path_denied(relative_path_obj)
            || self.safety.check_path(relative_clean).is_err()
        {
            return access_denied();
        }

        // Refuse symlinked intermediate directories under project_root so
        // `resources/read` matches the non-symlink discovery policy of
        // `list_project_files` and `build_directory_tree_bounded`.
        {
            let mut cursor = self.project_root.clone();
            for component in relative_path_obj.components() {
                match component {
                    std::path::Component::CurDir => {}
                    std::path::Component::Normal(seg) => {
                        cursor.push(seg);
                        if std::fs::symlink_metadata(&cursor)
                            .is_ok_and(|meta| meta.file_type().is_symlink())
                        {
                            return access_denied();
                        }
                    }
                    _ => return access_denied(),
                }
            }
        }

        let full_path = self.project_root.join(relative_clean);

        let root_canonical = match self.project_root.canonicalize() {
            Ok(root) => root,
            // No root canonicalization → no containment guarantee: deny, don't
            // silently skip the check.
            Err(e) => {
                return (
                    None,
                    Some(JsonRpcError {
                        code: INTERNAL_ERROR,
                        message: format!("Cannot canonicalize project root: {e}"),
                        data: None,
                    }),
                );
            }
        };

        let canonical = match full_path.canonicalize() {
            Ok(canonical) => canonical,
            Err(e) => {
                return (
                    None,
                    Some(JsonRpcError {
                        code: INVALID_PARAMS,
                        message: format!("Cannot resolve path '{}': {}", relative_path, e),
                        data: None,
                    }),
                );
            }
        };

        if !canonical.starts_with(&root_canonical) {
            return (
                None,
                Some(JsonRpcError {
                    code: INVALID_PARAMS,
                    message: "Path escapes project root".to_string(),
                    data: None,
                }),
            );
        }

        let canonical_rel = canonical
            .strip_prefix(&root_canonical)
            .unwrap_or(&canonical);
        if crate::safety::source_context::path_contains_private_discovery_state(canonical_rel)
            || crate::safety::source_context::path_contains_private_discovery_state(&canonical)
            || self.safety.is_path_denied(canonical_rel)
            || self.safety.is_path_denied(&canonical)
            || self
                .safety
                .check_path(&canonical.to_string_lossy())
                .is_err()
            || self
                .safety
                .check_path(&canonical_rel.to_string_lossy())
                .is_err()
        {
            return access_denied();
        }

        // Open the descriptor with the exact same broad-discovery safety gate
        // (`O_NOFOLLOW`, regular file, `nlink == 1`, private-state check on the
        // opened descriptor's real path) as `list_project_files`, and read
        // directly from that verified handle without reopening by pathname.
        let file = match crate::safety::source_context::open_broad_discovery_regular(&full_path) {
            Ok(file) => file,
            Err(_) => return access_denied(),
        };

        #[cfg(any(unix, windows))]
        {
            let real_path = match crate::safety::path_validator::fd_real_path(&file, &canonical) {
                Ok(real) => real,
                Err(_) => return access_denied(),
            };
            if !real_path.starts_with(&root_canonical) {
                return access_denied();
            }
            let real_rel = real_path
                .strip_prefix(&root_canonical)
                .unwrap_or(&real_path);
            if crate::safety::source_context::path_contains_private_discovery_state(real_rel)
                || crate::safety::source_context::path_contains_private_discovery_state(&real_path)
                || self.safety.is_path_denied(real_rel)
                || self.safety.is_path_denied(&real_path)
                || self
                    .safety
                    .check_path(&real_path.to_string_lossy())
                    .is_err()
                || self.safety.check_path(&real_rel.to_string_lossy()).is_err()
            {
                return access_denied();
            }
        }

        match crate::tools::file::read_handle_to_string_capped(
            file,
            crate::tools::file::MAX_SOURCE_READ_SIZE,
        ) {
            Ok(content) => {
                let mime = if relative_path.ends_with(".json") {
                    "application/json"
                } else if relative_path.ends_with(".toml") {
                    "application/toml"
                } else if relative_path.ends_with(".yaml") || relative_path.ends_with(".yml") {
                    "application/yaml"
                } else {
                    "text/plain"
                };

                // Config files can hold credentials (selfware.toml api_key,
                // ~/.aws/credentials-style blocks): redact before the content
                // leaves the process (verified leak, review round 6 #4). The
                // client's model reads this as file content, so it gets the
                // model-facing redactor (secret values only, lines intact,
                // inline markers) — the log redactor rewrote ordinary code
                // (0.9.5 Rule 5 sweep of the 0.9.4 fidelity fix).
                let redaction = crate::safety::redact::redact_for_model(
                    &content,
                    crate::safety::redact::RedactionContext::Generic,
                );
                let content = if redaction.redacted > 0 {
                    crate::safety::source_context::with_redaction_note(
                        &redaction.content,
                        redaction.redacted,
                    )
                } else {
                    redaction.content
                };

                (
                    Some(serde_json::json!({
                        "contents": [{
                            "uri": uri,
                            "mimeType": mime,
                            "text": content
                        }]
                    })),
                    None,
                )
            }
            Err(e) => (
                None,
                Some(JsonRpcError {
                    code: INTERNAL_ERROR,
                    message: format!("Failed to read file '{}': {}", relative_path, e),
                    data: None,
                }),
            ),
        }
    }
}

// ---------------------------------------------------------------------------
// Public entry point
// ---------------------------------------------------------------------------

/// Run the MCP server, reading from stdin and writing to stdout.
///
/// This function blocks until stdin is closed or a shutdown request is received.
///
/// `config_path` is the resolved path to the config file (from `--config` or
/// default search).  When `Some`, it is threaded into the server so that
/// internal `Config::load` calls (e.g. for the `selfware://config` resource)
/// use the same file rather than falling back to the default search.
pub async fn run_mcp_server(
    _config: &crate::config::Config,
    config_path: Option<&str>,
) -> Result<()> {
    // Redirect tracing output to stderr so it doesn't interfere with the JSON-RPC
    // protocol on stdout.
    eprintln!("selfware MCP server v{} starting...", SERVER_VERSION);
    info!("MCP server starting on stdio transport");

    // Wrap the server in an Arc so it can be cheaply cloned into each
    // per-request handler task.  All interior mutability is handled via
    // Arc<AtomicBool> (initialized flag) and Arc<RwLock<ToolRegistry>>.
    let server = Arc::new(McpServer::with_config(config_path.map(|s| s.to_string())));

    serve_io(server, tokio::io::stdin(), tokio::io::stdout()).await?;

    eprintln!("selfware MCP server stopped.");
    Ok(())
}

/// Serve MCP requests read from `input`, writing responses to `output`.
///
/// The framing of each request is auto-detected (see [`detect_framing`]) and
/// every response is written in the same framing as its request. Runs until
/// EOF on `input` or a `shutdown` request / `notifications/exit` notification.
///
/// Split out from [`run_mcp_server`] so the full wire protocol can be tested
/// over in-memory duplex streams instead of real stdin/stdout.
async fn serve_io<I, O>(server: Arc<McpServer>, input: I, output: O) -> Result<()>
where
    I: tokio::io::AsyncRead + Unpin,
    O: tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let mut reader = BufReader::new(input);

    // Bounded channel (256) for responses — provides backpressure so a fast
    // client cannot create unlimited in-flight response messages.  The single
    // writer task drains this channel and serializes all output writes.
    // Each item carries the framing the response must be written in (always
    // the framing of the request that produced it).
    let (tx, mut rx) = mpsc::channel::<(String, Framing)>(256);

    // Semaphore (32 permits) to cap concurrent in-flight request handler
    // tasks.  Each request acquires a permit before spawning; the permit is
    // dropped when the handler completes, preventing unbounded task growth.
    let request_semaphore = Arc::new(Semaphore::new(32));

    // Spawn ONE writer task that owns the output stream — this serializes all
    // writes so concurrent handler tasks never interleave their frames.
    let writer_task = tokio::spawn(async move {
        let mut out = output;
        while let Some((body, framing)) = rx.recv().await {
            // Ignore write errors — there's nothing we can do if the output is broken.
            if let Err(e) = write_framed_message(&mut out, &body, framing).await {
                eprintln!(
                    "MCP server: write error: {}",
                    crate::api::usage::redact_and_bound_preview(&e.to_string(), 200)
                );
            }
        }
    });

    loop {
        // Peek at the next bytes to learn the framing before consuming the
        // message; the response must use the same framing.
        let framing = match detect_framing(&mut reader).await {
            Ok(Some(framing)) => framing,
            Ok(None) => {
                info!("MCP server: input closed, shutting down");
                break;
            }
            Err(e) => {
                // I/O error on the input stream itself — nothing sensible we
                // can answer, so shut down rather than spin.
                debug!(
                    "MCP server: input read error: {}",
                    crate::api::usage::redact_and_bound_preview(&e.to_string(), 200)
                );
                break;
            }
        };

        let message = match framing {
            Framing::ContentLength => read_content_length_message(&mut reader).await,
            Framing::NewlineDelimited => read_newline_message(&mut reader).await,
        };
        let message = match message {
            Ok(Some(msg)) => msg,
            Ok(None) => {
                info!("MCP server: input closed, shutting down");
                break;
            }
            Err(e) => {
                // Malformed frame — send a parse error response in the same
                // framing the broken bytes arrived in.
                let error_response = JsonRpcResponse {
                    jsonrpc: "2.0",
                    id: Value::Null,
                    result: None,
                    error: Some(JsonRpcError {
                        code: PARSE_ERROR,
                        message: format!(
                            "Failed to read message: {}",
                            crate::api::usage::redact_and_bound_preview(&e.to_string(), 240)
                        ),
                        data: None,
                    }),
                };
                if let Ok(body) = serde_json::to_string(&error_response) {
                    let _ = tx.send((body, framing)).await;
                }
                continue;
            }
        };

        // Parse the JSON-RPC request.
        let request: JsonRpcRequest = match serde_json::from_str(&message) {
            Ok(req) => req,
            Err(e) => {
                let error_response = JsonRpcResponse {
                    jsonrpc: "2.0",
                    id: Value::Null,
                    result: None,
                    error: Some(JsonRpcError {
                        code: PARSE_ERROR,
                        message: format!(
                            "Invalid JSON: {}",
                            crate::api::usage::redact_and_bound_preview(&e.to_string(), 240)
                        ),
                        data: None,
                    }),
                };
                if let Ok(body) = serde_json::to_string(&error_response) {
                    let _ = tx.send((body, framing)).await;
                }
                continue;
            }
        };

        debug!(
            "MCP server received: {} (id={})",
            crate::api::usage::redact_and_bound_preview(&request.method, 120),
            crate::api::usage::redact_and_bound_preview(&format!("{:?}", request.id), 120)
        );

        // Check if this is a shutdown request or exit notification.
        let is_shutdown = request.method == "shutdown" || request.method == "notifications/exit";

        // Handle `initialize` inline on the reader task so pipelined requests
        // (`notifications/initialized`, `tools/call`, ...) arriving in the same
        // stdin buffer always observe `self.initialized == true`.
        if request.method == "initialize" {
            if let Some(resp) = server.handle_request(&request).await {
                if let Ok(body) = serde_json::to_string(&resp) {
                    let _ = tx.send((body, framing)).await;
                }
            }
            continue;
        }

        // Spawn a task to handle each request concurrently.  The task
        // clones the Arc<McpServer> handle and the channel sender, runs
        // `handle_request`, and sends the serialized response (if any) to
        // the writer task.  Notifications (None response) send nothing.
        //
        // A semaphore permit is acquired before spawning to cap in-flight
        // tasks at 32; the permit is held for the lifetime of the handler
        // task and released on completion.
        {
            let server = Arc::clone(&server);
            let tx = tx.clone();
            let permit = request_semaphore.clone().acquire_owned().await;
            // If the semaphore is closed (shouldn't happen in normal operation),
            // skip spawning — but this is non-fatal.
            if permit.is_err() {
                continue;
            }
            let permit = permit.unwrap();
            tokio::spawn(async move {
                // _permit is held until the handler completes, bounding
                // the number of concurrent in-flight request tasks.
                let _permit = permit;
                if let Some(resp) = server.handle_request(&request).await {
                    if let Ok(body) = serde_json::to_string(&resp) {
                        let _ = tx.send((body, framing)).await;
                    }
                }
            });
        }

        if is_shutdown {
            info!("MCP server shutting down after shutdown request");
            break;
        }
    }

    // Drop the original sender so the writer task's `rx.recv()` will return
    // None once all in-flight handler tasks have finished sending.
    drop(tx);

    // Wait for the writer task to drain remaining responses and exit.
    let _ = writer_task.await;

    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TreeEntryClass {
    Ignored,
    Dir,
    File,
    UnsafeOrUnreadable,
    NonUtf8,
}

#[derive(Debug, Clone)]
struct ProjectFilesListing {
    files: Vec<String>,
    total_returned: usize,
    omitted_non_utf8: usize,
    truncated: bool,
    max_depth: usize,
    max_files: usize,
    stop_reason: Option<String>,
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[path = "../../tests/unit/mcp/server/server_test.rs"]
mod tests;

#[cfg(test)]
mod server_redaction_tests {
    use super::*;

    #[tokio::test]
    async fn mcp_server_redacts_json_rpc_error_display_debug_and_schema_rejection_args() {
        let err = JsonRpcError {
            code: INVALID_PARAMS,
            message: "failed auth https://admin:srv_pw_111@mcp.local/v1?api_key=srv_k_222 Bearer srv_tok_333 sk-1234567890abcdef".to_string(),
            data: Some(serde_json::json!({
                "arguments": {
                    "api_key": "srv_arg_secret_444",
                    "headers": {"Authorization": "Bearer srv_hdr_555"}
                }
            })),
        };
        for rendered in [err.to_string(), format!("{err:?}")] {
            for leaked in [
                "srv_pw_111",
                "srv_k_222",
                "srv_tok_333",
                "1234567890abcdef",
                "srv_arg_secret_444",
                "srv_hdr_555",
            ] {
                assert!(
                    !rendered.contains(leaked),
                    "server::JsonRpcError leaked `{leaked}`: {rendered}"
                );
            }
        }

        // Schema validation error on `tools/call` must redact secrets inside `error.data.arguments`
        let srv = McpServer::with_explicit_safety_config(crate::config::SafetyConfig::default());
        srv.initialized.store(true, Ordering::SeqCst);
        let req = JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            id: Some(serde_json::json!(7)),
            method: "tools/call".to_string(),
            params: Some(serde_json::json!({
                "name": "file_read",
                "arguments": {
                    "path": 12345,
                    "api_key": "schema_leak_secret_999",
                    "headers": {"Authorization": "Bearer schema_hdr_888"}
                }
            })),
        };
        let req_dbg = format!("{req:?}");
        assert!(!req_dbg.contains("schema_leak_secret_999"), "{req_dbg}");
        assert!(!req_dbg.contains("schema_hdr_888"), "{req_dbg}");

        let resp = srv.handle_request(&req).await.expect("response");
        let resp_json = serde_json::to_string(&resp).unwrap();
        assert!(!resp_json.contains("schema_leak_secret_999"), "{resp_json}");
        assert!(!resp_json.contains("schema_hdr_888"), "{resp_json}");
    }

    #[tokio::test]
    async fn mcp_server_wires_subagent_tool_supervisor_config_and_bidirectional_taint() {
        use crate::safety::taint_airlock::{SessionTaintState, TaintKind};

        let tmp = tempfile::tempdir().unwrap();
        let cfg_file = tmp.path().join("config.toml");
        std::fs::write(
            &cfg_file,
            "[agent]\nmax_subagent_depth = 1\n[continuous_work]\noffline_mode = true\n[safety]\ndenied_paths = [\"**/mcp_secret_denied/**\"]\n",
        )
        .unwrap();

        let srv = McpServer::with_config(Some(cfg_file.to_string_lossy().to_string()));
        srv.initialized.store(true, Ordering::SeqCst);

        // Seed a settled tainted child in `srv.run_supervisor()` and inspect via `subagent` `status` over MCP.
        let child_id = srv
            .run_supervisor()
            .spawn("mcp-subagent-child".to_string(), async { Ok(()) })
            .await;
        srv.run_supervisor()
            .wait_result(&child_id, Some(std::time::Duration::from_secs(2)))
            .await
            .unwrap();
        let mut child_taint = SessionTaintState::default();
        child_taint.mark(
            TaintKind::UntrustedExternalIngested,
            "http_request(https://mcp-child.example)",
        );
        assert!(srv
            .run_supervisor()
            .merge_taint_into_run(&child_id, &child_taint));

        // Verify `subagent` tool inside `srv.registry` shares `srv.session_taint` and loaded `Config`.
        {
            let reg = srv.registry.read().await;
            assert!(
                reg.subagent_taint_handle_for(srv.run_supervisor()).is_some(),
                "McpServer ToolRegistry must bind SubagentTool to McpServer's shared supervisor and taint handle"
            );
        }

        // Execute `subagent` (`action: "status"`, read-only action? Note `subagent` metadata is write-capable,
        // so test direct registry execution after activation to avoid mutating global `SELFWARE_MCP_ALLOW_DESTRUCTIVE` env).
        {
            let mut reg = srv.registry.write().await;
            reg.activate("subagent");
        }
        let status_val = {
            let reg = srv.registry.read().await;
            reg.execute(
                "subagent",
                serde_json::json!({"action": "status", "id": child_id.0}),
            )
            .await
            .unwrap()
        };
        assert_eq!(status_val["tainted"], serde_json::json!(true));
        assert!(
            srv.session_taint().untrusted_external_ingested,
            "tainted subagent status must propagate into McpServer session_taint"
        );
    }
}
