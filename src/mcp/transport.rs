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
#[derive(Debug, Deserialize)]
pub struct JsonRpcResponse {
    pub jsonrpc: String,
    pub id: Option<u64>,
    pub result: Option<Value>,
    pub error: Option<JsonRpcError>,
}

/// JSON-RPC 2.0 error.
#[derive(Debug, Deserialize)]
pub struct JsonRpcError {
    pub code: i64,
    pub message: String,
    pub data: Option<Value>,
}

impl std::fmt::Display for JsonRpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "JSON-RPC error {}: {}", self.code, self.message)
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
        if broken_pipe {
            Self::BrokenPipe {
                server: server.to_string(),
                message: format!("{err:#}"),
            }
        } else {
            Self::WriteFailed {
                server: server.to_string(),
                message: format!("{err:#}"),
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
        info!("Spawning MCP server: {} {:?}", command, args);

        // The server's working directory is the operator's choice, not the
        // checkout's: a relative `command`, a `-m` module or a package lookup
        // resolves against it.
        let cwd = match cwd {
            Some(dir) => dir.to_path_buf(),
            None => Self::default_server_dir()?,
        };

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

        for (key, value) in env {
            cmd.env(key, value);
        }

        // Its own process group: a terminal Ctrl-C aimed at a running task
        // does not kill the session's MCP servers, and shutdown / the session
        // drain / the reaper can stop the whole server tree by group.
        #[cfg(unix)]
        cmd.process_group(0);
        cmd.kill_on_drop(true);

        let mut child = cmd
            .spawn()
            .with_context(|| format!("Failed to spawn MCP server: {} {:?}", command, args))?;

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
                format!("MCP server {server_name} ({command})"),
            ) {
                Ok(id) => Some(id),
                Err(err) => {
                    // Never leave an untracked MCP server running: tear down its
                    // process group and reap the child before propagating the error.
                    kill_group_while_unreaped(&child, pgid);
                    let _ = child.start_kill();
                    let _ = child.wait().await;
                    return Err(err).with_context(|| {
                        format!("Failed to persist MCP session resource for server '{server_name}'")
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
        let reader_server_name = server_name.to_string();
        let reader_resource_id = resource_id.clone();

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
                                            "Received response for unknown request ID {}: {:?}",
                                            id, response
                                        );
                                    }
                                } else {
                                    // Notification from server (no ID)
                                    debug!("MCP server notification: {:?}", response);
                                }
                            }
                            Err(e) => {
                                debug!("Failed to parse JSON-RPC message from MCP server: {} (body: {})", e, body);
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
                        warn!(
                            "MCP server '{}' stdout read/framing error: {:#}",
                            reader_server_name, e
                        );
                        mark_dead(
                            &pending_clone,
                            &dead_clone,
                            McpTransportError::ReadFailed {
                                server: reader_server_name.clone(),
                                message: format!("{e:#}"),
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

            debug!("MCP stdout reader exited");
        });

        // An npx/node descendant can inherit stdout after the direct server
        // exits, so observe the group leader independently of pipe EOF.
        let exit_child = Arc::clone(&child);
        let exit_pending = Arc::clone(&pending);
        let exit_dead = Arc::clone(&dead);
        let exit_tail = Arc::clone(&stderr_tail);
        let exit_resource_id = resource_id.clone();
        let exit_server_name = server_name.to_string();
        let exit_handle = tokio::spawn(async move {
            crate::tools::process_guard::wait_for_locked_child_exit(&exit_child).await;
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
                        let trimmed = line.trim();
                        if !trimmed.is_empty() {
                            debug!("MCP server stderr: {}", trimmed);
                            let mut tail =
                                stderr_tail_task.lock().unwrap_or_else(|p| p.into_inner());
                            if tail.len() == STDERR_TAIL_LINES {
                                tail.pop_front();
                            }
                            tail.push_back(
                                trimmed.chars().take(STDERR_TAIL_LINE_MAX_CHARS).collect(),
                            );
                        }
                    }
                    Err(e) => {
                        debug!("MCP stderr read error: {}", e);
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
            server_name: server_name.to_string(),
            request_timeout: std::time::Duration::from_secs(DEFAULT_REQUEST_TIMEOUT_SECS),
            next_id: AtomicU64::new(1),
            child,
            reader_handle: Mutex::new(Some(reader_handle)),
            exit_handle: Mutex::new(Some(exit_handle)),
            framing: Framing::default(),
            resource_id,
            pgid,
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

        debug!("Sent JSON-RPC request: {} (id={})", method, id);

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
                    method: method.to_string(),
                    secs: self.request_timeout.as_secs(),
                }
                .into());
            }
        };

        if let Some(error) = response.error {
            bail!("MCP error for '{}': {}", method, error);
        }

        response
            .result
            .ok_or_else(|| anyhow::anyhow!("MCP response for '{}' has no result", method))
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

        debug!("Sent JSON-RPC notification: {}", method);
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
        // The group first, while the leader is still unreaped (its pid, and so
        // the pgid, cannot have been reused yet).
        kill_group_while_unreaped(&child, self.pgid);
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
}

impl Drop for StdioTransport {
    fn drop(&mut self) {
        // Owned teardown: if the transport is dropped without an explicit
        // async shutdown() (e.g. on a connection failure), still reap the child
        // process and its reader task so they cannot leak. Best-effort and
        // synchronous — no await, so use try_lock + Child::start_kill (SIGKILL).
        if let Ok(mut child) = self.child.try_lock() {
            // Group first, only while the leader is unreaped (pgid not reusable).
            kill_group_while_unreaped(&child, self.pgid);
            let _ = child.start_kill();
        }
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
}
