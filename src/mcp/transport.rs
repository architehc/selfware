//! MCP transport layer.
//!
//! Provides the `Transport` trait and a `StdioTransport` implementation that
//! communicates with an MCP server via stdin/stdout using JSON-RPC 2.0.

use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{oneshot, Mutex};
use tracing::{debug, info, warn};

// ---------------------------------------------------------------------------
// Wire framing (newline-delimited JSON-RPC and LSP-style Content-Length).
// Canonical home shared by this transport, the MCP server (mcp/server.rs),
// and the LSP server (lsp/server.rs).
// ---------------------------------------------------------------------------

/// Wire framing for JSON-RPC messages.
///
/// The MCP stdio spec (protocol 2024-11-05) frames messages as
/// newline-delimited JSON-RPC, but some legacy/LSP-derived servers speak
/// `Content-Length` header framing. The client *sends* in the configured
/// framing ([`NewlineDelimited`](Framing::NewlineDelimited) by default) and
/// *reads* both via auto-detection, since a server may reply in either.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Framing {
    /// LSP-style `Content-Length: <n>\r\n\r\n<body>` (legacy servers).
    ContentLength,
    /// One JSON-RPC message per line (MCP stdio spec, 2024-11-05). Default.
    #[default]
    NewlineDelimited,
}

/// Peek at the buffered bytes to detect which framing the peer is using.
///
/// A header-framed message always starts with `Content-Length:`, while a
/// newline-delimited JSON-RPC message is a single JSON object on one line —
/// and a JSON document can never start with `C`. The first byte therefore
/// decides unambiguously, even if the peer's write arrived in several chunks.
/// Returns `Ok(None)` on EOF.
pub(crate) async fn detect_framing<R: tokio::io::AsyncRead + Unpin>(
    reader: &mut BufReader<R>,
) -> Result<Option<Framing>> {
    let buf = reader.fill_buf().await?;
    if buf.is_empty() {
        // EOF
        return Ok(None);
    }
    Ok(Some(if buf[0] == b'C' {
        Framing::ContentLength
    } else {
        Framing::NewlineDelimited
    }))
}

/// Read the next message from `reader`, auto-detecting its framing.
///
/// Servers may reply in either framing (spec-compliant ones newline-delimited,
/// legacy ones with `Content-Length` headers), so the read path accepts both.
/// Returns `Ok(None)` on clean EOF and `Ok(Some(body))` on a successful read.
pub(crate) async fn read_message<R: tokio::io::AsyncRead + Unpin>(
    reader: &mut BufReader<R>,
) -> Result<Option<String>> {
    match detect_framing(reader).await? {
        Some(Framing::ContentLength) => read_content_length_message(reader).await,
        Some(Framing::NewlineDelimited) => read_newline_message(reader).await,
        None => Ok(None),
    }
}

/// Read a single Content-Length framed message from `reader`.
///
/// The format is:
/// ```text
/// Content-Length: <n>\r\n
/// \r\n
/// <n bytes of JSON>
/// ```
///
/// Returns `Ok(None)` on EOF, `Ok(Some(body))` on a successful read, and
/// `Err` when headers are malformed or the body is truncated.
const MAX_HEADER_LINE_BYTES: usize = 64 * 1024;
const MAX_HEADER_COUNT: usize = 64;
const MAX_MESSAGE_BYTES: usize = 64 * 1024 * 1024;

pub(crate) async fn read_content_length_message<R: tokio::io::AsyncRead + Unpin>(
    reader: &mut BufReader<R>,
) -> Result<Option<String>> {
    let mut content_length: Option<usize> = None;
    let mut header_count: usize = 0;

    // Read headers until we hit the empty line.
    loop {
        header_count += 1;
        if header_count > MAX_HEADER_COUNT {
            anyhow::bail!(
                "Too many JSON-RPC headers (exceeded max {})",
                MAX_HEADER_COUNT
            );
        }

        let mut header_line = String::new();
        let bytes_read = (&mut *reader)
            .take(MAX_HEADER_LINE_BYTES as u64 + 1)
            .read_line(&mut header_line)
            .await?;
        if bytes_read == 0 {
            // EOF
            return Ok(None);
        }
        if header_line.len() > MAX_HEADER_LINE_BYTES && !header_line.ends_with('\n') {
            anyhow::bail!(
                "JSON-RPC header line too large (exceeded {} bytes)",
                MAX_HEADER_LINE_BYTES
            );
        }

        let trimmed = header_line.trim();
        if trimmed.is_empty() {
            // End of headers.
            break;
        }

        if let Some(value) = trimmed.strip_prefix("Content-Length:") {
            content_length = Some(
                value
                    .trim()
                    .parse::<usize>()
                    .context("Invalid Content-Length value")?,
            );
        }
        // Ignore other headers (e.g. Content-Type).
    }

    let length = content_length.context("Missing Content-Length header")?;
    if length > MAX_MESSAGE_BYTES {
        anyhow::bail!(
            "MCP message too large: {} bytes (max {})",
            length,
            MAX_MESSAGE_BYTES
        );
    }

    let mut buf = vec![0u8; length];
    reader.read_exact(&mut buf).await?;

    String::from_utf8(buf)
        .context("Message body is not valid UTF-8")
        .map(Some)
}

/// Read a single newline-delimited JSON-RPC message (one line).
///
/// Per the MCP stdio spec (2024-11-05), messages are UTF-8 JSON-RPC with no
/// embedded newlines, delimited by `\n`. Returns `Ok(None)` on EOF.
pub(crate) async fn read_newline_message<R: tokio::io::AsyncRead + Unpin>(
    reader: &mut BufReader<R>,
) -> Result<Option<String>> {
    let mut line = String::new();
    let bytes_read = (&mut *reader)
        .take(MAX_MESSAGE_BYTES as u64 + 1)
        .read_line(&mut line)
        .await?;
    if bytes_read == 0 {
        // EOF
        return Ok(None);
    }
    if line.len() > MAX_MESSAGE_BYTES && !line.ends_with('\n') {
        anyhow::bail!(
            "MCP message too large: exceeded {} bytes",
            MAX_MESSAGE_BYTES
        );
    }
    Ok(Some(line.trim().to_string()))
}

/// Write a Content-Length framed message to `writer`.
pub(crate) async fn write_message<W: tokio::io::AsyncWrite + Unpin>(
    writer: &mut W,
    body: &str,
) -> Result<()> {
    let header = format!("Content-Length: {}\r\n\r\n", body.len());
    writer.write_all(header.as_bytes()).await?;
    writer.write_all(body.as_bytes()).await?;
    writer.flush().await?;
    Ok(())
}

/// Write a message to `writer` using the requested framing.
///
/// The compact `serde_json` serialization escapes control characters inside
/// strings, so a newline-delimited body never contains a raw `\n` of its own.
pub(crate) async fn write_framed_message<W: tokio::io::AsyncWrite + Unpin>(
    writer: &mut W,
    body: &str,
    framing: Framing,
) -> Result<()> {
    match framing {
        Framing::ContentLength => write_message(writer, body).await,
        Framing::NewlineDelimited => {
            writer.write_all(body.as_bytes()).await?;
            writer.write_all(b"\n").await?;
            writer.flush().await?;
            Ok(())
        }
    }
}

/// JSON-RPC 2.0 request.
#[derive(Debug, Serialize)]
pub struct JsonRpcRequest {
    pub jsonrpc: &'static str,
    pub id: u64,
    pub method: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
}

/// JSON-RPC 2.0 response.
#[derive(Deserialize)]
pub struct JsonRpcResponse {
    pub jsonrpc: String,
    pub id: Option<u64>,
    pub result: Option<Value>,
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

/// JSON-RPC 2.0 error.
#[derive(Deserialize)]
pub struct JsonRpcError {
    pub code: i64,
    pub message: String,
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

/// Default time a single JSON-RPC request waits for its response.
pub const DEFAULT_REQUEST_TIMEOUT_SECS: u64 = 60;

/// Typed, infrastructure-level failure of an MCP stdio connection.
///
/// These are *transport* failures (the server process died, its pipes broke,
/// or it never answered) as opposed to JSON-RPC errors the server returned on
/// purpose. Callers can `downcast_ref::<McpTransportError>()` on the
/// `anyhow::Error` returned from [`Transport::request`] to tell the two apart.
/// Cloneable so one death can fail every pending request with the same cause.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum McpTransportError {
    /// The server's stdout reached EOF: the process exited or closed its output.
    #[error("MCP server '{server}' exited / closed its output{detail}")]
    ServerExited { server: String, detail: String },
    /// Reading the server's stdout failed (I/O or framing error).
    #[error("MCP server '{server}' output could not be read: {message}")]
    ReadFailed { server: String, message: String },
    /// Writing to the server's stdin hit a broken pipe (the server closed its
    /// stdin or exited). SIGPIPE is ignored, so this surfaces as EPIPE.
    #[error("MCP server '{server}' input is closed (broken pipe): {message}")]
    BrokenPipe { server: String, message: String },
    /// Writing to the server's stdin failed for another reason.
    #[error("MCP server '{server}' write failed: {message}")]
    WriteFailed { server: String, message: String },
    /// The server did not answer the request in time.
    #[error("MCP request '{method}' to server '{server}' timed out after {secs}s")]
    TimedOut {
        server: String,
        method: String,
        secs: u64,
    },
}

impl McpTransportError {
    /// Classify an I/O error from writing to the server's stdin.
    fn from_write_error(server: &str, err: &anyhow::Error) -> Self {
        let broken_pipe = err
            .chain()
            .filter_map(|c| c.downcast_ref::<std::io::Error>())
            .any(|io| io.kind() == std::io::ErrorKind::BrokenPipe);
        let safe_msg = crate::api::usage::redact_and_bound_preview(&format!("{err:#}"), 300);
        let safe_server = crate::api::usage::redact_and_bound_preview(server, 120);
        if broken_pipe {
            Self::BrokenPipe {
                server: safe_server,
                message: safe_msg,
            }
        } else {
            Self::WriteFailed {
                server: safe_server,
                message: safe_msg,
            }
        }
    }
}

type PendingMap = HashMap<u64, oneshot::Sender<JsonRpcResponse>>;

/// Shared liveness state: `None` while the connection is usable, otherwise
/// the first fatal cause. Guarded together with the pending map (see
/// [`mark_dead`]) so a request can never register after the drain and then
/// wait out the full timeout.
type DeadState = Arc<std::sync::Mutex<Option<McpTransportError>>>;

/// Record the connection as dead (first cause wins) and fail every pending
/// request immediately by dropping its response channel. The pending-map lock
/// is held across both steps, and `request` checks the dead state under the
/// same lock before registering, so no request can slip in between.
async fn mark_dead(pending: &Mutex<PendingMap>, dead: &DeadState, cause: McpTransportError) {
    let mut pending = pending.lock().await;
    {
        let mut slot = dead.lock().unwrap_or_else(|p| p.into_inner());
        if slot.is_none() {
            *slot = Some(cause);
        }
    }
    // Dropping the senders wakes every waiter with `RecvError`; `request`
    // then reports the recorded cause.
    pending.clear();
}

fn dead_cause(dead: &DeadState) -> Option<McpTransportError> {
    dead.lock().unwrap_or_else(|p| p.into_inner()).clone()
}

/// Keep the last few stderr lines of the server so an exit can be explained
/// ("command not found", a stack trace, ...).
const STDERR_TAIL_LINES: usize = 3;
const STDERR_TAIL_LINE_MAX_CHARS: usize = 200;

type StderrTail = Arc<std::sync::Mutex<std::collections::VecDeque<String>>>;

pub(crate) fn format_redacted_mcp_spawn(command: &str, args: &[String]) -> (String, Vec<String>) {
    let safe_cmd = crate::api::usage::redact_and_bound_preview(command, 200);
    let safe_args = crate::api::usage::redact_command_args_for_log(args);
    (safe_cmd, safe_args)
}

pub(crate) fn push_redacted_stderr_tail(
    tail: &mut std::collections::VecDeque<String>,
    raw_line: &str,
) -> Option<String> {
    let trimmed = raw_line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let sanitized =
        crate::api::usage::redact_and_bound_preview(trimmed, STDERR_TAIL_LINE_MAX_CHARS);
    if tail.len() == STDERR_TAIL_LINES {
        tail.pop_front();
    }
    tail.push_back(sanitized.clone());
    Some(sanitized)
}

/// Terminate/reap a server whose transport failed, release its registry entry,
/// then describe the exit status and stderr tail.
async fn describe_exit(
    child: &Mutex<Child>,
    process_group: Option<u32>,
    resource_id: Option<&str>,
    stderr_tail: &StderrTail,
) -> String {
    let status = {
        let mut child = child.lock().await;
        kill_group_while_unreaped(&child, process_group);
        let _ = child.start_kill();
        child.wait().await.ok()
    };
    if status.is_some() {
        if let Some(id) = resource_id {
            crate::resources::ResourceRegistry::global().release(id, "MCP server transport ended");
        }
    }
    let mut detail = String::new();
    if let Some(s) = status {
        detail.push_str(&format!(" ({s})"));
    }
    let tail: Vec<String> = stderr_tail
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .iter()
        .cloned()
        .collect();
    if !tail.is_empty() {
        detail.push_str(&format!("; stderr: {}", tail.join(" | ")));
    }
    detail
}

/// Trait for MCP transport implementations.
#[async_trait]
pub trait Transport: Send + Sync {
    /// Send a JSON-RPC request and wait for the response.
    async fn request(&self, method: &str, params: Option<Value>) -> Result<Value>;

    /// Send a JSON-RPC notification (no response expected).
    async fn notify(&self, method: &str, params: Option<Value>) -> Result<()>;

    /// Shut down the transport and clean up resources.
    async fn shutdown(&self) -> Result<()>;

    /// Whether the transport is already known to be dead (EOF, broken pipe, or fatal read error).
    fn is_dead(&self) -> bool {
        false
    }
}

/// Stdio-based transport: spawns a child process and communicates via stdin/stdout.
pub struct StdioTransport {
    stdin: Arc<Mutex<tokio::process::ChildStdin>>,
    /// Pending responses keyed by request ID.
    pending: Arc<Mutex<PendingMap>>,
    /// First fatal cause once the connection died (EOF, read/write failure);
    /// later requests fail fast with it instead of waiting for a timeout.
    dead: DeadState,
    /// Recent stderr lines retained for transport-failure diagnostics.
    stderr_tail: StderrTail,
    /// Server name used in error messages.
    server_name: String,
    /// How long a request waits for its response.
    request_timeout: std::time::Duration,
    next_id: AtomicU64,
    child: Arc<Mutex<Child>>,
    /// Background reader task handle.
    reader_handle: Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// Watches direct-child exit even when a descendant keeps stdout open.
    exit_handle: Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// Framing used for *outgoing* requests/notifications. Incoming messages
    /// are always auto-detected, so a server may reply in either framing.
    framing: Framing,
    /// The server's resource-registry entry (`ResourceKind::Mcp`, owned by
    /// the session), released once the child is confirmed reaped.
    resource_id: Option<String>,
    /// The process group the server leads (unix: spawned with
    /// `process_group(0)`), so shutdown also stops what it forked
    /// (`npx` → `node`).
    pgid: Option<u32>,
    /// Process-group / Windows Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`)
    /// guard ensuring forked MCP server descendants are terminated on shutdown or drop.
    pg_guard: std::sync::Mutex<crate::tools::process_guard::ProcessGroupGuard>,
}

impl StdioTransport {
    /// Spawn a child process and set up the stdio transport.
    ///
    /// Requests are sent newline-delimited (the MCP stdio spec framing,
    /// protocol 2024-11-05). Use [`with_framing`](Self::with_framing) to
    /// override this for legacy `Content-Length`-framed servers.
    pub async fn spawn(
        command: &str,
        args: &[String],
        env: &HashMap<String, String>,
    ) -> Result<Self> {
        Self::spawn_named(command, command, args, env, None).await
    }

    /// Where a server starts when its config names no `cwd`:
    /// `~/.selfware/mcp`, operator-owned and empty by default (created on
    /// first use). Never selfware's own working directory — that is the
    /// checkout being worked on, and a committed `my_mcp_server.py`
    /// (`python -m my_mcp_server`) or `node_modules/` (`npx …`) there would
    /// replace the operator's server with the repository's code, at agent
    /// start-up and with the server's `env` block.
    pub fn default_server_dir() -> Result<PathBuf> {
        let dir = dirs::home_dir()
            .context("cannot resolve home directory for the MCP server working directory")?
            .join(".selfware")
            .join("mcp");
        std::fs::create_dir_all(&dir)
            .with_context(|| format!("creating MCP server dir {}", dir.display()))?;
        Ok(dir)
    }

    /// Like [`spawn`](Self::spawn), but names the server in typed errors
    /// (`MCP server '<name>' exited ...`) and takes the server's working
    /// directory (`None`: [`default_server_dir`](Self::default_server_dir)).
    pub async fn spawn_named(
        server_name: &str,
        command: &str,
        args: &[String],
        env: &HashMap<String, String>,
        cwd: Option<&Path>,
    ) -> Result<Self> {
        Self::spawn_named_with_registry(
            server_name,
            command,
            args,
            env,
            cwd,
            crate::resources::ResourceRegistry::global(),
        )
        .await
    }

    async fn spawn_named_with_registry(
        server_name: &str,
        command: &str,
        args: &[String],
        env: &HashMap<String, String>,
        cwd: Option<&Path>,
        registry: &crate::resources::ResourceRegistry,
    ) -> Result<Self> {
        let safe_server_name = crate::api::usage::redact_and_bound_preview(server_name, 120);
        let (safe_cmd, safe_args) = format_redacted_mcp_spawn(command, args);
        info!("Spawning MCP server: {} {:?}", safe_cmd, safe_args);

        // The server's working directory is the operator's choice, not the
        // checkout's: a relative `command`, a `-m` module or a package lookup
        // resolves against it.
        let cwd = match cwd {
            Some(dir) => dir.to_path_buf(),
            None => Self::default_server_dir()?,
        };

        let mut clean_env = HashMap::with_capacity(env.len());
        for (key, value) in env {
            if !key.starts_with('\0') {
                clean_env.insert(key.clone(), value.clone());
            }
        }
        crate::tools::enforce_offline_process_command(
            command,
            args,
            &clean_env,
            Some(&cwd),
            "mcp_stdio_spawn",
        )?;

        let mut cmd = Command::new(command);
        cmd.args(args)
            .current_dir(&cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        // Clear the inherited environment before applying the server's declared
        // env. An MCP server is third-party code; without this it would receive
        // SELFWARE_API_KEY and every operator-exported credential.
        crate::safety::process_env::sanitize_command_env(&mut cmd);

        for (key, value) in &clean_env {
            cmd.env(key, value);
        }
        // Apply `--offline` child-env guards AFTER `clean_env` so offline mode
        // cannot be overridden by server config env vars.
        crate::tools::apply_offline_child_env(&mut cmd);

        // Its own process group: a terminal Ctrl-C aimed at a running task
        // does not kill the session's MCP servers, and shutdown / the session
        // drain / the reaper can stop the whole server tree by group.
        #[cfg(unix)]
        cmd.process_group(0);
        cmd.kill_on_drop(true);

        let mut child = cmd
            .spawn()
            .with_context(|| format!("Failed to spawn MCP server: {} {:?}", safe_cmd, safe_args))?;
        let mut pg_guard =
            match crate::tools::process_guard::ProcessGroupGuard::try_from_tokio_child(&mut child) {
                Ok(guard) => guard,
                Err(err) => {
                    let _ = child.kill().await;
                    let _ =
                        tokio::time::timeout(std::time::Duration::from_secs(1), child.wait()).await;
                    return Err(anyhow::Error::new(err)).with_context(|| {
                        format!(
                            "Failed to establish process containment for MCP server '{safe_server_name}'"
                        )
                    });
                }
            };

        // Session-owned, not task-owned: the server outlives the task that
        // happened to be running at connect time. Registered so it is listed
        // by `selfware resources`, drained at session end (including an idle
        // REPL's SIGTERM) and reaped after a crash.
        let pgid = child.id().filter(|_| cfg!(unix));
        let resource_id = match child.id() {
            Some(pid) => match crate::resources::register_session_process(
                registry,
                crate::resources::ResourceKind::Mcp,
                pid,
                pgid,
                format!("MCP server {safe_server_name} ({safe_cmd})"),
            ) {
                Ok(id) => Some(id),
                Err(err) => {
                    // Never leave an untracked MCP server running: tear down its
                    // process group and reap the child before propagating the error.
                    pg_guard.kill();
                    kill_group_while_unreaped(&child, pgid);
                    let _ = child.start_kill();
                    let _ = child.wait().await;
                    return Err(err).with_context(|| {
                        format!(
                            "Failed to persist MCP session resource for server '{safe_server_name}'"
                        )
                    });
                }
            },
            None => None,
        };

        let stdin = child
            .stdin
            .take()
            .context("Failed to capture MCP server stdin")?;
        let stdout = child
            .stdout
            .take()
            .context("Failed to capture MCP server stdout")?;
        // Take stderr so we can drain it — if we leave it piped but never
        // read it, a chatty server can fill the OS pipe buffer and block
        // forever.
        let stderr = child
            .stderr
            .take()
            .context("Failed to capture MCP server stderr")?;

        let pending: Arc<Mutex<PendingMap>> = Arc::new(Mutex::new(HashMap::new()));
        let pending_clone = Arc::clone(&pending);
        let dead: DeadState = Arc::new(std::sync::Mutex::new(None));
        let dead_clone = Arc::clone(&dead);
        let stderr_tail: StderrTail = Arc::new(std::sync::Mutex::new(Default::default()));
        let stderr_tail_reader = Arc::clone(&stderr_tail);
        let child = Arc::new(Mutex::new(child));
        let child_reader = Arc::clone(&child);
        let reader_server_name = safe_server_name.clone();
        let reader_resource_id = resource_id.clone();
        let stdout_done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stdout_done_reader = Arc::clone(&stdout_done);
        let stdout_notify = Arc::new(tokio::sync::Notify::new());
        let stdout_notify_reader = Arc::clone(&stdout_notify);

        // Spawn background task to read JSON-RPC responses from stdout.
        // The framing of each incoming message is auto-detected (see
        // `detect_framing`): spec-compliant servers reply newline-delimited
        // (MCP stdio spec, 2024-11-05), legacy ones with `Content-Length`
        // headers — both are accepted regardless of the send framing.
        let reader_handle = tokio::spawn(async move {
            let mut reader = BufReader::new(stdout);

            loop {
                match read_message(&mut reader).await {
                    Ok(Some(body)) => {
                        match serde_json::from_str::<JsonRpcResponse>(&body) {
                            Ok(response) => {
                                if let Some(id) = response.id {
                                    let mut pending = pending_clone.lock().await;
                                    if let Some(tx) = pending.remove(&id) {
                                        let _ = tx.send(response);
                                    } else {
                                        debug!(
                                            "Received response for unknown request ID {}: {}",
                                            id,
                                            crate::api::usage::redact_and_bound_preview(
                                                &format!("{response:?}"),
                                                240
                                            )
                                        );
                                    }
                                } else {
                                    // Notification from server (no ID)
                                    debug!(
                                        "MCP server notification: {}",
                                        crate::api::usage::redact_and_bound_preview(
                                            &format!("{response:?}"),
                                            240
                                        )
                                    );
                                }
                            }
                            Err(e) => {
                                debug!(
                                    "Failed to parse JSON-RPC message from MCP server: {} (body: {})",
                                    crate::api::usage::redact_and_bound_preview(&e.to_string(), 200),
                                    crate::api::usage::redact_and_bound_preview(&body, 240)
                                );
                            }
                        }
                    }
                    Ok(None) => {
                        // EOF: the server exited or closed its stdout. Fail
                        // every pending request now instead of letting each
                        // one wait out its timeout.
                        let detail = describe_exit(
                            &child_reader,
                            pgid,
                            reader_resource_id.as_deref(),
                            &stderr_tail_reader,
                        )
                        .await;
                        warn!(
                            "MCP server '{}' closed its output{}",
                            reader_server_name, detail
                        );
                        mark_dead(
                            &pending_clone,
                            &dead_clone,
                            McpTransportError::ServerExited {
                                server: reader_server_name.clone(),
                                detail,
                            },
                        )
                        .await;
                        break;
                    }
                    Err(e) => {
                        let safe_err =
                            crate::api::usage::redact_and_bound_preview(&format!("{e:#}"), 300);
                        warn!(
                            "MCP server '{}' stdout read/framing error: {}",
                            reader_server_name, safe_err
                        );
                        mark_dead(
                            &pending_clone,
                            &dead_clone,
                            McpTransportError::ReadFailed {
                                server: reader_server_name.clone(),
                                message: safe_err,
                            },
                        )
                        .await;
                        let _ = describe_exit(
                            &child_reader,
                            pgid,
                            reader_resource_id.as_deref(),
                            &stderr_tail_reader,
                        )
                        .await;
                        break;
                    }
                }
            }

            stdout_done_reader.store(true, Ordering::Release);
            stdout_notify_reader.notify_waiters();
            debug!("MCP stdout reader exited");
        });

        // An npx/node descendant can inherit stdout after the direct server
        // exits, so observe the group leader independently of pipe EOF.
        // Give `reader_handle` a bounded EOF-drain window first so a server
        // that writes a final JSON-RPC response and immediately exits never
        // has `pending` cleared before `reader_handle` delivers that response.
        let exit_child = Arc::clone(&child);
        let exit_pending = Arc::clone(&pending);
        let exit_dead = Arc::clone(&dead);
        let exit_tail = Arc::clone(&stderr_tail);
        let exit_resource_id = resource_id.clone();
        let exit_server_name = safe_server_name.clone();
        let exit_stdout_done = Arc::clone(&stdout_done);
        let exit_stdout_notify = Arc::clone(&stdout_notify);
        let exit_handle = tokio::spawn(async move {
            crate::tools::process_guard::wait_for_locked_child_exit(&exit_child).await;
            let notified = exit_stdout_notify.notified();
            tokio::pin!(notified);
            if !exit_stdout_done.load(Ordering::Acquire) {
                let _ = tokio::time::timeout(std::time::Duration::from_millis(300), notified).await;
            }
            if exit_stdout_done.load(Ordering::Acquire) {
                return;
            }
            let detail =
                describe_exit(&exit_child, pgid, exit_resource_id.as_deref(), &exit_tail).await;
            mark_dead(
                &exit_pending,
                &exit_dead,
                McpTransportError::ServerExited {
                    server: exit_server_name,
                    detail,
                },
            )
            .await;
        });

        // Spawn a background task to drain child stderr so it can't fill
        // the OS pipe buffer and deadlock the server.  Lines are forwarded
        // to tracing so they are visible for debugging but don't interfere
        // with the JSON-RPC protocol on stdout.
        let stderr_tail_task = Arc::clone(&stderr_tail);
        tokio::spawn(async move {
            let mut reader = BufReader::new(stderr);
            let mut line = String::new();
            const MAX_STDERR_LINE_BYTES: u64 = 64 * 1024;
            loop {
                line.clear();
                match (&mut reader)
                    .take(MAX_STDERR_LINE_BYTES)
                    .read_line(&mut line)
                    .await
                {
                    Ok(0) => break, // EOF
                    Ok(_) => {
                        let sanitized_opt = {
                            let mut tail =
                                stderr_tail_task.lock().unwrap_or_else(|p| p.into_inner());
                            push_redacted_stderr_tail(&mut tail, &line)
                        };
                        if let Some(sanitized) = sanitized_opt {
                            debug!("MCP server stderr: {}", sanitized);
                        }
                    }
                    Err(e) => {
                        debug!(
                            "MCP stderr read error: {}",
                            crate::api::usage::redact_and_bound_preview(&e.to_string(), 200)
                        );
                        break;
                    }
                }
            }
            debug!("MCP stderr drain exited");
        });

        Ok(Self {
            stdin: Arc::new(Mutex::new(stdin)),
            pending,
            dead,
            stderr_tail,
            server_name: safe_server_name,
            request_timeout: std::time::Duration::from_secs(DEFAULT_REQUEST_TIMEOUT_SECS),
            next_id: AtomicU64::new(1),
            child,
            reader_handle: Mutex::new(Some(reader_handle)),
            exit_handle: Mutex::new(Some(exit_handle)),
            framing: Framing::default(),
            resource_id,
            pgid,
            pg_guard: std::sync::Mutex::new(pg_guard),
        })
    }

    /// Override the framing used for outgoing requests/notifications.
    ///
    /// The default is [`Framing::NewlineDelimited`] (the MCP stdio spec);
    /// select [`Framing::ContentLength`] only for legacy servers that expect
    /// LSP-style headers. The read path auto-detects either way.
    pub fn with_framing(mut self, framing: Framing) -> Self {
        self.framing = framing;
        self
    }

    /// Override how long a request waits for its response (default 60s).
    pub fn with_request_timeout(mut self, timeout: std::time::Duration) -> Self {
        self.request_timeout = timeout;
        self
    }

    /// The fatal cause, if the connection has died.
    pub fn dead_cause(&self) -> Option<McpTransportError> {
        dead_cause(&self.dead)
    }

    /// Write one framed message. A failure is classified (broken pipe vs
    /// other) and marks the transport dead: a failed pipe write leaves the
    /// stream in an unknown state (possibly a partial frame).
    async fn write_body(&self, body: &str) -> std::result::Result<(), McpTransportError> {
        let result = {
            let mut stdin = self.stdin.lock().await;
            write_framed_message(&mut *stdin, body, self.framing).await
        };
        match result {
            Ok(()) => Ok(()),
            Err(e) => {
                let cause = McpTransportError::from_write_error(&self.server_name, &e);
                warn!("{}", cause);
                mark_dead(&self.pending, &self.dead, cause.clone()).await;
                let _ = describe_exit(
                    &self.child,
                    self.pgid,
                    self.resource_id.as_deref(),
                    &self.stderr_tail,
                )
                .await;
                Err(cause)
            }
        }
    }
}

#[async_trait]
impl Transport for StdioTransport {
    async fn request(&self, method: &str, params: Option<Value>) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);

        let request = JsonRpcRequest {
            jsonrpc: "2.0",
            id,
            method: method.to_string(),
            params,
        };

        let body = serde_json::to_string(&request)?;

        // Register pending response channel before sending. The dead check
        // happens under the pending lock (see `mark_dead`), so a request can
        // never register after the reader drained the map.
        let (tx, rx) = oneshot::channel();
        {
            let mut pending = self.pending.lock().await;
            if let Some(cause) = dead_cause(&self.dead) {
                return Err(cause.into());
            }
            pending.insert(id, tx);
        }

        // Send the request in the configured framing (newline-delimited per
        // the MCP stdio spec unless overridden via `with_framing`). A write
        // failure drops the pending entry (via `mark_dead`) and returns the
        // typed cause (broken pipe etc.) immediately.
        if let Err(cause) = self.write_body(&body).await {
            self.pending.lock().await.remove(&id);
            return Err(cause.into());
        }

        let safe_method = crate::api::usage::redact_and_bound_preview(method, 120);
        debug!("Sent JSON-RPC request: {} (id={})", safe_method, id);

        // Wait for response with timeout
        let response = match tokio::time::timeout(self.request_timeout, rx).await {
            Ok(Ok(resp)) => resp,
            Ok(Err(_)) => {
                // Sender dropped without replying: the connection died.
                self.pending.lock().await.remove(&id);
                let cause =
                    dead_cause(&self.dead).unwrap_or_else(|| McpTransportError::ServerExited {
                        server: self.server_name.clone(),
                        detail: String::new(),
                    });
                return Err(cause.into());
            }
            Err(_) => {
                // Timed out: drop the pending entry so it doesn't leak a slot.
                self.pending.lock().await.remove(&id);
                return Err(McpTransportError::TimedOut {
                    server: self.server_name.clone(),
                    method: safe_method,
                    secs: self.request_timeout.as_secs(),
                }
                .into());
            }
        };

        if let Some(error) = response.error {
            bail!("MCP error for '{}': {}", safe_method, error);
        }

        response
            .result
            .ok_or_else(|| anyhow::anyhow!("MCP response for '{}' has no result", safe_method))
    }

    async fn notify(&self, method: &str, params: Option<Value>) -> Result<()> {
        // Notifications omit the id field entirely.
        let notification = serde_json::json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        });

        let body = serde_json::to_string(&notification)?;

        if let Some(cause) = dead_cause(&self.dead) {
            return Err(cause.into());
        }
        self.write_body(&body).await?;

        debug!(
            "Sent JSON-RPC notification: {}",
            crate::api::usage::redact_and_bound_preview(method, 120)
        );
        Ok(())
    }

    async fn shutdown(&self) -> Result<()> {
        info!("Shutting down MCP transport");

        // Per the MCP spec: send a `shutdown` *request* (the server should
        // respond with an empty result), then an `exit` *notification*.
        // The previous code sent a non-standard `notifications/shutdown`.
        let _ = self.request("shutdown", None).await;
        let _ = self.notify("notifications/exit", None).await;

        // Give server a moment to clean up, then kill
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;

        let mut child = self.child.lock().await;
        // The group / Windows Job Object first, while the leader is still unreaped.
        kill_group_while_unreaped(&child, self.pgid);
        self.pg_guard
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .kill();
        let _ = child.start_kill();
        // Released only once the child is confirmed reaped; otherwise the
        // entry stays for the session drain / reaper to confirm.
        if let (Some(id), Ok(_)) = (&self.resource_id, child.wait().await) {
            crate::resources::ResourceRegistry::global().release(id, "MCP server shut down");
        }

        // Cancel lifecycle/reader tasks
        let mut handle = self.exit_handle.lock().await;
        if let Some(h) = handle.take() {
            h.abort();
        }
        let mut handle = self.reader_handle.lock().await;
        if let Some(h) = handle.take() {
            h.abort();
        }

        Ok(())
    }

    fn is_dead(&self) -> bool {
        dead_cause(&self.dead).is_some()
    }
}

impl Drop for StdioTransport {
    fn drop(&mut self) {
        // Owned teardown: if the transport is dropped without an explicit
        // async shutdown() (e.g. on a connection failure), still reap the child
        // process and its reader task so they cannot leak. Best-effort and
        // synchronous — no await, so use try_lock + Child::start_kill (SIGKILL).
        if let Ok(mut child) = self.child.try_lock() {
            // Group / Windows Job Object first, only while the leader is unreaped.
            kill_group_while_unreaped(&child, self.pgid);
            let _ = child.start_kill();
        }
        self.pg_guard
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .kill();
        // The registry entry is not released here: the kill cannot be
        // confirmed synchronously. The session drain probes the pid (gone or
        // a zombie reads as gone) and releases it then.
        if let Ok(mut handle) = self.reader_handle.try_lock() {
            if let Some(h) = handle.take() {
                h.abort();
            }
        }
        if let Ok(mut handle) = self.exit_handle.try_lock() {
            if let Some(h) = handle.take() {
                h.abort();
            }
        }
    }
}

/// SIGKILL the MCP server's process group (what it forked), best-effort.
/// The group leader was spawned by us with `process_group(0)` and callers only
/// signal while it is unreaped, so the pgid is ours; pgid 0/1 are never
/// signalled.
fn kill_group(pgid: Option<u32>) {
    #[cfg(unix)]
    if let Some(pgid) = pgid.filter(|p| *p > 1) {
        use nix::sys::signal::{killpg, Signal};
        use nix::unistd::Pid;
        if let Ok(raw) = i32::try_from(pgid) {
            let _ = killpg(Pid::from_raw(raw), Signal::SIGKILL);
        }
    }
    #[cfg(not(unix))]
    let _ = pgid;
}

fn kill_group_while_unreaped(child: &Child, process_group: Option<u32>) {
    if child.id().is_some_and(|pid| Some(pid) == process_group) {
        kill_group(process_group);
    }
}

#[cfg(test)]
#[path = "../../tests/unit/mcp/transport/transport_test.rs"]
mod tests;

#[cfg(test)]
mod persist_failure_tests {
    use super::*;

    #[cfg(unix)]
    #[tokio::test]
    async fn spawn_kills_child_and_returns_error_when_registry_persist_fails() {
        let dir = tempfile::tempdir().expect("tempdir");
        let blocker = dir.path().join("not-a-directory");
        std::fs::write(&blocker, b"blocker").expect("write blocker file");
        let failing_registry =
            crate::resources::ResourceRegistry::at_path(blocker.join("resources.json"));

        // `sleep 300` would block `child.wait().await` for 5 minutes unless
        // the persist-failure path kills and reaps it before returning `Err`.
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            StdioTransport::spawn_named_with_registry(
                "persist-fail-mcp",
                "sleep",
                &["300".to_string()],
                &HashMap::new(),
                Some(dir.path()),
                &failing_registry,
            ),
        )
        .await
        .expect("persist failure must kill and reap child promptly");

        let err = match result {
            Ok(_) => panic!("persist failure must fail spawn instead of leaving server untracked"),
            Err(err) => err,
        };
        let msg = format!("{err:#}");
        assert!(
            msg.contains("Failed to persist MCP session resource"),
            "unexpected error: {msg}"
        );
        assert!(
            failing_registry.unreleased().is_empty(),
            "failed persist must leave no registry entry behind"
        );
    }

    #[test]
    fn mcp_spawn_and_stderr_tail_redact_all_secret_shapes_and_bound_previews() {
        let args = vec![
            "--token=secret123".to_string(),
            "--api-key".to_string(),
            "sk-mcp-1234567890abcdef".to_string(),
            "https://user:secret@host/v1?api_key=xyz".to_string(),
            "Authorization: Bearer bearer_secret_xyz".to_string(),
            format!("ghp_1234567890abcdef_{}", "🔥".repeat(250)),
        ];
        let (safe_cmd, safe_args) =
            format_redacted_mcp_spawn("https://user:secret@host/mcp?key=xyz", &args);
        let formatted = format!("{safe_cmd} {safe_args:?}");
        for leaked in [
            "secret123",
            "1234567890abcdef",
            "user:secret",
            "api_key=xyz",
            "key=xyz",
            "bearer_secret_xyz",
        ] {
            assert!(
                !formatted.contains(leaked),
                "MCP spawn log leaked `{leaked}`: {formatted}"
            );
        }
        assert!(formatted.contains("[REDACTED]"), "{formatted}");
        assert!(
            safe_args.last().unwrap().ends_with("…[truncated]"),
            "{safe_args:?}"
        );

        let mut tail = std::collections::VecDeque::new();
        let line = format!(
            "fatal auth failure: sk-1234567890abcdef ghp_1234567890abcdef Bearer secret_tok \
             https://user:secret@host/v1?api_key=xyz --token=secret123 {}",
            "あ".repeat(250)
        );
        let logged = push_redacted_stderr_tail(&mut tail, &line).expect("non-empty line");
        for leaked in [
            "1234567890abcdef",
            "secret_tok",
            "user:secret",
            "api_key=xyz",
            "secret123",
        ] {
            assert!(
                !logged.contains(leaked),
                "stderr leaked `{leaked}`: {logged}"
            );
        }
        assert!(logged.contains("[REDACTED]"), "{logged}");
        assert!(logged.ends_with("…[truncated]"), "{logged}");
        assert_eq!(tail.back().map(String::as_str), Some(logged.as_str()));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn mcp_child_stderr_tail_redacts_secrets_in_server_exited_diagnostics() {
        let dir = tempfile::tempdir().expect("tempdir");
        let reg = crate::resources::ResourceRegistry::at_path(dir.path().join("res.json"));
        let transport = StdioTransport::spawn_named_with_registry(
            "leaky-mcp",
            "sh",
            &[
                "-c".to_string(),
                "printf '%s\\n' 'err: https://user:secret@host/v1?api_key=xyz Bearer my_secret_99 --token=secret123 sk-1234567890abcdef' >&2; exit 1".to_string(),
            ],
            &HashMap::new(),
            Some(dir.path()),
            &reg,
        )
        .await
        .expect("spawn sh");

        let err = transport
            .request("initialize", None)
            .await
            .expect_err("exiting child must fail request");
        let msg = format!("{err:#}");
        for leaked in [
            "user:secret",
            "api_key=xyz",
            "my_secret_99",
            "secret123",
            "1234567890abcdef",
        ] {
            assert!(
                !msg.contains(leaked),
                "ServerExited stderr_tail diagnostic leaked `{leaked}`: {msg}"
            );
        }
    }

    #[test]
    fn mcp_json_rpc_error_display_and_debug_redact_message_and_data_secrets() {
        let err = JsonRpcError {
            code: -32001,
            message: "upstream https://admin:secret_pw@mcp.example/v1?api_key=mcp_key_111&token=mcp_tok_222 failed with Bearer mcp_bearer_333 and hf_AbCdEfGhIjKlMnOpQr444".to_string(),
            data: Some(serde_json::json!({
                "headers": {
                    "Authorization": "Basic dXNlcjpzZWNyZXQ1NTU=",
                    "X-API-Key": "hdr_key_666"
                },
                "access_set": {
                    "value": "vault_secret_777"
                },
                "env": {
                    "CUSTOM_MCP_TOKEN": "env_secret_888"
                }
            })),
        };
        let display_str = err.to_string();
        let debug_str = format!("{err:?}");
        for rendered in [&display_str, &debug_str] {
            for leaked in [
                "secret_pw",
                "mcp_key_111",
                "mcp_tok_222",
                "mcp_bearer_333",
                "hf_AbCdEfGhIjKlMnOpQr444",
                "dXNlcjpzZWNyZXQ1NTU=",
                "hdr_key_666",
                "vault_secret_777",
                "env_secret_888",
            ] {
                assert!(
                    !rendered.contains(leaked),
                    "JsonRpcError leaked `{leaked}` in: {rendered}"
                );
            }
            assert!(rendered.contains("[REDACTED]"), "{rendered}");
        }
    }
}
