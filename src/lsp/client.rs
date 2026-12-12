//! LSP client implementation.
//!
//! Manages connections to language servers (one per language), communicating
//! via JSON-RPC 2.0 over stdio with `Content-Length` header framing.

use crate::safety::process_env::SanitizedEnvExt;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{oneshot, Mutex};
use tracing::{debug, info, warn};

// ---------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------

/// A source code location (file, line, column).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Location {
    pub file: String,
    pub line: u32,
    pub column: u32,
}

/// A symbol within a document.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SymbolInfo {
    pub name: String,
    /// Human-readable kind: "function", "struct", "method", "class", etc.
    pub kind: String,
    pub line: u32,
    pub column: u32,
}

/// A diagnostic message from the language server.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Diagnostic {
    pub message: String,
    /// "error", "warning", "info", or "hint".
    pub severity: String,
    pub line: u32,
    pub column: u32,
}

// ---------------------------------------------------------------------------
// Language detection
// ---------------------------------------------------------------------------

/// Language identifier for LSP.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Language {
    Rust,
    Python,
    TypeScript,
    JavaScript,
    Go,
}

impl Language {
    /// LSP `languageId` string.
    pub fn id(&self) -> &'static str {
        match self {
            Language::Rust => "rust",
            Language::Python => "python",
            Language::TypeScript => "typescript",
            Language::JavaScript => "javascript",
            Language::Go => "go",
        }
    }

    /// Detect language from file extension.
    pub fn from_path(path: &str) -> Option<Self> {
        let ext = Path::new(path).extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "rs" => Some(Language::Rust),
            "py" | "pyi" | "pyw" => Some(Language::Python),
            "ts" | "tsx" | "mts" | "cts" => Some(Language::TypeScript),
            "js" | "jsx" | "mjs" | "cjs" => Some(Language::JavaScript),
            "go" => Some(Language::Go),
            _ => None,
        }
    }
}

/// Server binary candidates for each language, tried in order.
fn server_candidates(lang: Language) -> Vec<(String, Vec<String>)> {
    let list: Vec<(&str, Vec<&str>)> = match lang {
        Language::Rust => vec![("rust-analyzer", vec![])],
        Language::Python => vec![("pyright-langserver", vec!["--stdio"]), ("pylsp", vec![])],
        Language::TypeScript | Language::JavaScript => {
            vec![("typescript-language-server", vec!["--stdio"])]
        }
        Language::Go => vec![("gopls", vec!["serve"])],
    };
    list.into_iter()
        .map(|(c, a)| (c.to_string(), a.into_iter().map(String::from).collect()))
        .collect()
}

/// Check if a binary is available on PATH.
async fn binary_exists(name: &str) -> bool {
    Command::new("which")
        .sanitized_env()
        .arg(name)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await
        .map(|s| s.success())
        .unwrap_or(false)
}

// ---------------------------------------------------------------------------
// Typed transport failures
// ---------------------------------------------------------------------------

/// Default time a `textDocument/*` / `workspace/*` request waits.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// Time the `initialize` handshake waits.
const INITIALIZE_TIMEOUT: Duration = Duration::from_secs(5);
/// Time the polite `shutdown` request waits before the server is killed.
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);
/// Default bound on waiting for indexing to finish before retrying an empty
/// query once (see `query_settling_indexing`).
pub const DEFAULT_INDEXING_WAIT: Duration = Duration::from_secs(10);

/// Typed, infrastructure-level failure of a language-server connection (same
/// shape as `mcp::transport::McpTransportError`).
///
/// These are *transport* failures — the server process died, its pipes broke,
/// or it never answered — as opposed to JSON-RPC errors the server returned on
/// purpose. Cloneable so one death can fail every pending request with the
/// same cause. Callers can `downcast_ref::<LspTransportError>()`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LspTransportError {
    /// The server's stdout reached EOF: the process exited or closed its output.
    #[error("LSP server '{server}' exited / closed its output{detail}")]
    ServerExited { server: String, detail: String },
    /// Reading the server's stdout failed (I/O or framing error).
    #[error("LSP server '{server}' output could not be read: {message}")]
    ReadFailed { server: String, message: String },
    /// Writing to the server's stdin hit a broken pipe (the server exited or
    /// closed its stdin). SIGPIPE is ignored, so this surfaces as EPIPE.
    #[error("LSP server '{server}' input is closed (broken pipe){detail}")]
    BrokenPipe { server: String, detail: String },
    /// Writing to the server's stdin failed for another reason.
    #[error("LSP server '{server}' write failed: {message}")]
    WriteFailed { server: String, message: String },
    /// The server did not answer the request in time (the connection is NOT
    /// marked dead — a slow server may still answer later requests).
    #[error("LSP request '{method}' to server '{server}' timed out after {secs}s")]
    TimedOut {
        server: String,
        method: String,
        secs: u64,
    },
}

fn is_broken_pipe(err: &anyhow::Error) -> bool {
    err.chain()
        .filter_map(|c| c.downcast_ref::<std::io::Error>())
        .any(|io| io.kind() == std::io::ErrorKind::BrokenPipe)
}

type PendingMap = HashMap<u64, oneshot::Sender<Value>>;

/// `None` while the connection is usable, otherwise the first fatal cause.
/// Checked under the pending-map lock (see [`mark_dead`]) so no request can
/// register after the drain and then wait out its full timeout.
type DeadState = Arc<std::sync::Mutex<Option<LspTransportError>>>;

/// Record the connection as dead (first cause wins) and fail every pending
/// request immediately by dropping its response channel.
async fn mark_dead(pending: &Mutex<PendingMap>, dead: &DeadState, cause: LspTransportError) {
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

fn dead_cause(dead: &DeadState) -> Option<LspTransportError> {
    dead.lock().unwrap_or_else(|p| p.into_inner()).clone()
}

/// Keep the last few stderr lines of the server so an exit can be explained
/// (rustup's "Unknown binary 'rust-analyzer'", a stack trace, ...).
const STDERR_TAIL_LINES: usize = 5;
const STDERR_TAIL_LINE_MAX_CHARS: usize = 300;

type StderrTail = Arc<std::sync::Mutex<std::collections::VecDeque<String>>>;

/// Actionable remediation for well-known "server not really installed"
/// failures. rustup installs a `rust-analyzer` proxy on PATH even when the
/// component is missing; the proxy then exits immediately with
/// `error: Unknown binary 'rust-analyzer' in official toolchain ...` (older
/// rustup) or `error: 'rust-analyzer' is not installed for the toolchain ...`
/// (newer rustup).
fn remediation_hint(server: &str, stderr: &[String]) -> Option<String> {
    let joined = stderr.join("\n");
    let rustup_missing_component = joined.contains("Unknown binary")
        || joined.contains("is not installed for the toolchain")
        || joined.contains("rustup component add");
    if !rustup_missing_component {
        return None;
    }
    let component = if joined.contains("rust-analyzer") || server.ends_with("rust-analyzer") {
        "rust-analyzer".to_string()
    } else {
        Path::new(server)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| server.to_string())
    };
    Some(format!(
        "{component} is not installed for this toolchain; run `rustup component add {component}`"
    ))
}

/// Describe why the server's pipes closed: exit status (if the process has
/// exited within a short grace period), a remediation hint for known causes,
/// and the tail of its stderr. Waits (<=300ms) for both the exit status and
/// the stderr drain, since stdout EOF usually precedes both by a hair.
async fn describe_exit(
    server: &str,
    child: &Mutex<Child>,
    process_group: Option<u32>,
    stderr_tail: &StderrTail,
    stderr_done: &AtomicBool,
) -> String {
    let mut status = None;
    let mut group_killed = false;
    for _ in 0..30 {
        if status.is_none() {
            if let Ok(mut c) = child.try_lock() {
                // stdout EOF makes the connection unusable. Kill workers
                // before try_wait reaps the leader; while Child::id() is
                // still present its pid/pgid cannot have been reused.
                if !group_killed {
                    kill_lsp_process_group(&c, process_group);
                    group_killed = true;
                }
                if let Ok(Some(s)) = c.try_wait() {
                    status = Some(s);
                }
            }
        }
        if status.is_some() && stderr_done.load(Ordering::Acquire) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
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
    if let Some(hint) = remediation_hint(server, &tail) {
        detail.push_str(&format!(": {hint}"));
    }
    if !tail.is_empty() {
        detail.push_str(&format!("; stderr: {}", tail.join(" | ")));
    }
    detail
}

fn kill_lsp_process_group(child: &Child, process_group: Option<u32>) {
    #[cfg(unix)]
    if let (Some(pid), Some(pgid)) = (child.id(), process_group) {
        if pid == pgid {
            if let Ok(raw) = i32::try_from(pgid) {
                if raw > 1 {
                    let _ = nix::sys::signal::killpg(
                        nix::unistd::Pid::from_raw(raw),
                        nix::sys::signal::Signal::SIGKILL,
                    );
                }
            }
        }
    }
    #[cfg(not(unix))]
    let _ = (child, process_group);
}

// ---------------------------------------------------------------------------
// Indexing state
// ---------------------------------------------------------------------------

/// Tracks whether the server is still indexing.
///
/// Servers report work through `$/progress` streams, several of which may be
/// active at once (rust-analyzer: "Fetching", "Roots Scanned", "Indexing",
/// ...). A single boolean was cleared by ANY stream's `end` while others were
/// still running, so an empty result during indexing was reported as a plain
/// "ok, 0 references". Active tokens are tracked as a set instead.
#[derive(Debug, Default)]
struct IndexingState {
    /// Progress tokens that have sent `begin` but not yet `end`.
    active_tokens: HashSet<String>,
    /// `experimental/serverStatus` said the server is not quiescent.
    server_busy: bool,
    /// Number of `$/progress` streams that have completed (`end` received).
    completed_progress_streams: usize,
    /// `experimental/serverStatus` reported `quiescent: true` at least once.
    quiescent_reported: bool,
    /// Server processes `didOpen` synchronously in-band (e.g. `selfware` LSP).
    synchronous_open_ack: bool,
    /// Per-URI monotonic counter incremented on every `textDocument/didOpen`.
    open_generations: HashMap<String, u64>,
    /// Per-URI `open_generations` value observed when the latest post-open
    /// `textDocument/publishDiagnostics` arrived for that URI.
    acked_open_generations: HashMap<String, u64>,
}

type WorkspaceSymbolsParsed = (Vec<(SymbolInfo, Option<Location>)>, bool, Option<usize>);

impl IndexingState {
    fn is_indexing(&self) -> bool {
        !self.active_tokens.is_empty() || self.server_busy
    }

    fn record_uri_opened(&mut self, uri: &str) {
        let next = self
            .open_generations
            .get(uri)
            .copied()
            .unwrap_or(0)
            .saturating_add(1);
        self.open_generations.insert(uri.to_string(), next);
    }

    fn record_uri_diagnostics(&mut self, uri: &str) {
        let gen = self.open_generations.get(uri).copied().unwrap_or(0);
        self.acked_open_generations.insert(uri.to_string(), gen);
    }

    /// True only when indexing is idle AND this specific `uri` has been
    /// acknowledged since its latest `didOpen` (either via `publishDiagnostics`
    /// for `uri`, or in-band synchronous `didOpen` handling). Workspace-wide
    /// `$/progress` completion or a prior `quiescent: true` must never settle
    /// an unacknowledged `uri`.
    fn has_settled_open(&self, uri: &str) -> bool {
        if self.is_indexing() {
            return false;
        }
        if self.synchronous_open_ack {
            return self.open_generations.get(uri).copied().unwrap_or(0) > 0;
        }
        let required_gen = self.open_generations.get(uri).copied().unwrap_or(0);
        self.acked_open_generations
            .get(uri)
            .is_some_and(|&acked_gen| acked_gen >= required_gen)
    }

    /// Apply a `$/progress` notification's params.
    fn apply_progress(&mut self, params: &Value) {
        let token = match params.get("token") {
            Some(Value::String(s)) => s.clone(),
            Some(other) => other.to_string(),
            None => String::new(),
        };
        match params
            .get("value")
            .and_then(|v| v.get("kind"))
            .and_then(|k| k.as_str())
        {
            Some("begin") => {
                self.active_tokens.insert(token);
            }
            Some("end") => {
                self.active_tokens.remove(&token);
                self.completed_progress_streams = self.completed_progress_streams.saturating_add(1);
            }
            _ => {}
        }
    }
}

/// Structured JSON-RPC error returned by an LSP server, preserving optional
/// `error.data` metadata so incomplete-index signals can be mapped to
/// `LspQueryOutcome { truncated: true, .. }` without masking hard errors.
#[derive(Debug, Clone)]
pub(crate) struct LspRpcResponseError {
    pub method: String,
    pub code: i64,
    pub message: String,
    pub data: Option<Value>,
}

impl std::fmt::Display for LspRpcResponseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "LSP error for '{}': [{}] {}",
            self.method, self.code, self.message
        )
    }
}

impl std::error::Error for LspRpcResponseError {}

impl LspRpcResponseError {
    pub(crate) fn is_incomplete_signal(&self) -> bool {
        self.data
            .as_ref()
            .is_some_and(value_signals_incomplete_or_truncated)
    }
}

fn value_signals_incomplete_or_truncated(value: &Value) -> bool {
    value.as_object().is_some_and(|obj| {
        obj.get("truncated").and_then(Value::as_bool) == Some(true)
            || obj.get("incomplete").and_then(Value::as_bool) == Some(true)
            || obj.get("partial").and_then(Value::as_bool) == Some(true)
    })
}

fn is_incomplete_rpc_error(err: &anyhow::Error) -> bool {
    err.downcast_ref::<LspRpcResponseError>()
        .is_some_and(LspRpcResponseError::is_incomplete_signal)
}

/// Result of an LSP query plus indexing, open-verification, and truncation metadata.
///
/// An EMPTY value with `still_indexing` or `unverified_open` is NOT a confirmed
/// "nothing found" (Rule 3): the server may not have indexed the document yet.
#[derive(Debug, Clone, PartialEq)]
pub struct LspQueryOutcome<T> {
    pub value: T,
    pub still_indexing: bool,
    pub truncated: bool,
    pub total_matches: Option<usize>,
    pub unverified_open: bool,
}

impl<T> LspQueryOutcome<T> {
    pub fn new(value: T, still_indexing: bool) -> Self {
        Self {
            value,
            still_indexing,
            truncated: false,
            total_matches: None,
            unverified_open: false,
        }
    }
}

/// Run `query`; if it comes back empty while the server is indexing, wait (at
/// most `max_wait`) for indexing to finish, then retry once. The outcome says
/// whether the server was still indexing when the returned value was produced.
pub(crate) async fn query_settling_indexing<T, Q, Fut>(
    is_indexing: impl Fn() -> bool,
    is_empty: impl Fn(&T) -> bool,
    max_wait: Duration,
    mut query: Q,
) -> Result<LspQueryOutcome<T>>
where
    Q: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T>>,
{
    let first = query().await?;
    if !is_empty(&first) || !is_indexing() {
        return Ok(LspQueryOutcome::new(first, is_indexing()));
    }
    debug!("LSP query empty while the server is indexing; waiting up to {max_wait:?}");
    let deadline = tokio::time::Instant::now() + max_wait;
    while is_indexing() {
        let now = tokio::time::Instant::now();
        if now >= deadline {
            break;
        }
        tokio::time::sleep((deadline - now).min(Duration::from_millis(100))).await;
    }
    let second = query().await?;
    Ok(LspQueryOutcome::new(second, is_indexing()))
}

// ---------------------------------------------------------------------------
// LSP transport (Content-Length framed JSON-RPC 2.0)
// ---------------------------------------------------------------------------

/// A single connection to a language server process.
struct LspServerConnection {
    stdin: Arc<Mutex<tokio::process::ChildStdin>>,
    pending: Arc<Mutex<PendingMap>>,
    /// First fatal cause once the connection died (EOF, read/write failure);
    /// later requests fail fast with it instead of waiting for a timeout.
    dead: DeadState,
    /// Server command, used in error messages.
    server_name: String,
    stderr_tail: StderrTail,
    stderr_done: Arc<AtomicBool>,
    /// Published diagnostics keyed by file URI.
    diagnostics: Arc<Mutex<HashMap<String, Vec<Diagnostic>>>>,
    indexing: Arc<std::sync::Mutex<IndexingState>>,
    next_id: AtomicU64,
    child: Arc<Mutex<Child>>,
    /// Process group led by the server. Language servers commonly spawn
    /// workers that must be stopped with the server itself.
    process_group: Option<u32>,
    reader_handle: Mutex<Option<tokio::task::JoinHandle<()>>>,
    language: Language,
    root_uri: String,
    /// The server's session-owned resource-registry entry, released once
    /// the child is confirmed reaped.
    resource_id: Option<String>,
}

impl LspServerConnection {
    /// Spawn the language server and start the background reader.
    async fn spawn(
        command: &str,
        args: &[String],
        root: &Path,
        language: Language,
    ) -> Result<Self> {
        Self::spawn_with_registry(
            command,
            args,
            root,
            language,
            crate::resources::ResourceRegistry::global(),
        )
        .await
    }

    async fn spawn_with_registry(
        command: &str,
        args: &[String],
        root: &Path,
        language: Language,
        registry: &crate::resources::ResourceRegistry,
    ) -> Result<Self> {
        info!(
            "Spawning LSP server: {} {:?} (lang={:?})",
            command, args, language
        );

        let mut cmd = Command::new(command);
        cmd.args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .current_dir(root);

        // A language server is third-party code that should not inherit the
        // agent's secrets (SELFWARE_API_KEY, AWS_*, GITHUB_TOKEN, …). Clear the
        // environment down to the minimal base, then re-add only non-secret
        // toolchain-discovery vars language servers legitimately need — so
        // rust-analyzer/pyright/tsserver still resolve their toolchains.
        crate::safety::process_env::sanitize_command_env(&mut cmd);
        for key in [
            "CARGO_HOME",
            "RUSTUP_HOME",
            "NODE_PATH",
            "NVM_DIR",
            "npm_config_prefix",
            "PYTHONPATH",
            "VIRTUAL_ENV",
            "GOPATH",
            "GOROOT",
            "JAVA_HOME",
        ] {
            if let Ok(val) = std::env::var(key) {
                cmd.env(key, val);
            }
        }
        if matches!(language, Language::Rust) {
            crate::safety::process_env::pin_rustup_toolchain(&mut cmd);
        }

        #[cfg(unix)]
        cmd.process_group(0);

        let mut child = cmd
            .spawn()
            .with_context(|| format!("Failed to spawn LSP server: {} {:?}", command, args))?;

        // Like MCP servers, a language server is started lazily and then
        // serves every later task: owned by the session, so session end (and
        // the reaper after a crash) stops it, never a task teardown.
        let process_group = cfg!(unix).then_some(child.id()).flatten();
        let resource_id = match child.id() {
            Some(pid) => match crate::resources::register_session_process(
                registry,
                crate::resources::ResourceKind::Process,
                pid,
                process_group,
                format!("LSP server {command} ({language:?})"),
            ) {
                Ok(id) => Some(id),
                Err(err) => {
                    // Never leave an untracked LSP server running: tear down its
                    // process group and reap the child before propagating the error.
                    kill_lsp_process_group(&child, process_group);
                    let _ = child.start_kill();
                    let _ = child.wait().await;
                    return Err(err).with_context(|| {
                        format!("Failed to persist LSP session resource for '{command}'")
                    });
                }
            },
            None => None,
        };

        let stdin = child.stdin.take().context("Failed to capture LSP stdin")?;
        let stdout = child
            .stdout
            .take()
            .context("Failed to capture LSP stdout")?;
        // stderr was piped but never read: a chatty server could fill the OS
        // pipe buffer and block forever, and an exit's real cause (e.g.
        // rustup's "Unknown binary 'rust-analyzer'") was invisible. Drain it
        // and keep a short tail for error messages.
        let stderr = child
            .stderr
            .take()
            .context("Failed to capture LSP stderr")?;

        let pending: Arc<Mutex<PendingMap>> = Arc::new(Mutex::new(HashMap::new()));
        let diagnostics: Arc<Mutex<HashMap<String, Vec<Diagnostic>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let indexing = Arc::new(std::sync::Mutex::new(IndexingState::default()));
        let dead: DeadState = Arc::new(std::sync::Mutex::new(None));
        let stderr_tail: StderrTail = Arc::new(std::sync::Mutex::new(Default::default()));
        let stderr_done = Arc::new(AtomicBool::new(false));
        let child = Arc::new(Mutex::new(child));

        // Background task: drain stderr, keeping the last few lines.
        {
            let stderr_tail = Arc::clone(&stderr_tail);
            let stderr_done = Arc::clone(&stderr_done);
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
                        Ok(0) | Err(_) => break,
                        Ok(_) => {
                            let trimmed = line.trim();
                            if !trimmed.is_empty() {
                                debug!("LSP server stderr: {}", trimmed);
                                let mut tail =
                                    stderr_tail.lock().unwrap_or_else(|p| p.into_inner());
                                if tail.len() == STDERR_TAIL_LINES {
                                    tail.pop_front();
                                }
                                tail.push_back(
                                    trimmed.chars().take(STDERR_TAIL_LINE_MAX_CHARS).collect(),
                                );
                            }
                        }
                    }
                }
                stderr_done.store(true, Ordering::Release);
            });
        }

        // Background task: read Content-Length framed messages from stdout.
        // On EOF / read error the connection is marked dead and every pending
        // request fails immediately with the cause (exit status + stderr
        // tail) instead of waiting out its 5s/30s timeout.
        let reader_handle = {
            let pending = Arc::clone(&pending);
            let diagnostics = Arc::clone(&diagnostics);
            let indexing = Arc::clone(&indexing);
            let dead = Arc::clone(&dead);
            let stderr_tail = Arc::clone(&stderr_tail);
            let stderr_done = Arc::clone(&stderr_done);
            let child = Arc::clone(&child);
            let server = command.to_string();
            tokio::spawn(async move {
                let mut reader = BufReader::new(stdout);
                loop {
                    match read_lsp_message(&mut reader).await {
                        Ok(Some(msg)) => {
                            Self::dispatch_message(msg, &pending, &diagnostics, &indexing).await;
                        }
                        Ok(None) => {
                            let detail = describe_exit(
                                &server,
                                &child,
                                process_group,
                                &stderr_tail,
                                &stderr_done,
                            )
                            .await;
                            warn!("LSP server '{}' closed its output{}", server, detail);
                            mark_dead(
                                &pending,
                                &dead,
                                LspTransportError::ServerExited {
                                    server: server.clone(),
                                    detail,
                                },
                            )
                            .await;
                            break;
                        }
                        Err(e) => {
                            // A broken/framing-failed stdout also makes this
                            // transport unusable; stop its worker tree before
                            // recording the typed failure.
                            if let Ok(child) = child.try_lock() {
                                kill_lsp_process_group(&child, process_group);
                            }
                            warn!("LSP server '{}' stdout read/framing error: {:#}", server, e);
                            mark_dead(
                                &pending,
                                &dead,
                                LspTransportError::ReadFailed {
                                    server: server.clone(),
                                    message: format!("{e:#}"),
                                },
                            )
                            .await;
                            break;
                        }
                    }
                }
            })
        };

        let root_uri = LspClient::file_uri(&root.to_string_lossy());

        Ok(Self {
            stdin: Arc::new(Mutex::new(stdin)),
            pending,
            dead,
            server_name: command.to_string(),
            stderr_tail,
            stderr_done,
            diagnostics,
            indexing,
            next_id: AtomicU64::new(1),
            child,
            process_group,
            reader_handle: Mutex::new(Some(reader_handle)),
            language,
            root_uri,
            resource_id,
        })
    }

    /// Route an incoming JSON message to the right handler.
    async fn dispatch_message(
        msg: Value,
        pending: &Arc<Mutex<PendingMap>>,
        diagnostics: &Arc<Mutex<HashMap<String, Vec<Diagnostic>>>>,
        indexing: &Arc<std::sync::Mutex<IndexingState>>,
    ) {
        // Is it a response (has "id" + either "result" or "error")?
        if let Some(id) = msg.get("id").and_then(|v| v.as_u64()) {
            if msg.get("method").is_none() {
                // It's a response, not a request from server.
                let mut pending = pending.lock().await;
                if let Some(tx) = pending.remove(&id) {
                    let _ = tx.send(msg);
                }
                return;
            }
        }

        // Is it a notification?
        if let Some(method) = msg.get("method").and_then(|v| v.as_str()) {
            if method == "textDocument/publishDiagnostics" {
                if let Some(params) = msg.get("params") {
                    if let Some(uri) = Self::handle_diagnostics(params, diagnostics).await {
                        indexing
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .record_uri_diagnostics(&uri);
                    }
                }
            } else if method == "$/progress" {
                if let Some(params) = msg.get("params") {
                    indexing
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .apply_progress(params);
                }
            } else if method == "experimental/serverStatus" {
                if let Some(params) = msg.get("params") {
                    if let Some(quiescent) = params.get("quiescent").and_then(|q| q.as_bool()) {
                        let mut st = indexing.lock().unwrap_or_else(|p| p.into_inner());
                        st.server_busy = !quiescent;
                        if quiescent {
                            st.quiescent_reported = true;
                        }
                    }
                }
            }
        }
    }

    /// Check if this server is currently indexing (any progress stream still
    /// active, or the server reported itself non-quiescent).
    pub fn is_indexing(&self) -> bool {
        self.indexing
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_indexing()
    }

    /// Check whether the server has acknowledged opening/analyzing `uri` since
    /// its most recent `didOpen` while workspace indexing is idle.
    async fn has_settled_open(&self, uri: &str) -> bool {
        self.indexing
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .has_settled_open(uri)
    }

    /// The recorded fatal cause, if the connection is dead.
    fn dead_cause(&self) -> Option<LspTransportError> {
        dead_cause(&self.dead)
    }

    /// Parse and store diagnostics from `textDocument/publishDiagnostics`,
    /// returning the normalized URI when present.
    async fn handle_diagnostics(
        params: &Value,
        store: &Arc<Mutex<HashMap<String, Vec<Diagnostic>>>>,
    ) -> Option<String> {
        let uri = match params.get("uri").and_then(|v| v.as_str()) {
            Some(u) => LspClient::file_uri(u),
            None => return None,
        };

        let diags: Vec<Diagnostic> = params
            .get("diagnostics")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|d| {
                        let message = d.get("message")?.as_str()?.to_string();
                        let severity = match d.get("severity").and_then(|s| s.as_u64()) {
                            Some(1) => "error",
                            Some(2) => "warning",
                            Some(3) => "info",
                            Some(4) => "hint",
                            _ => "warning",
                        }
                        .to_string();
                        let range = d.get("range")?;
                        let start = range.get("start")?;
                        let line = start.get("line")?.as_u64()? as u32;
                        let column = start.get("character")?.as_u64()? as u32;
                        Some(Diagnostic {
                            message,
                            severity,
                            line,
                            column,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();

        let mut store = store.lock().await;
        store.insert(uri.clone(), diags);
        Some(uri)
    }

    /// Send a JSON-RPC request and wait for the response (with timeout).
    async fn request(&self, method: &str, params: Value) -> Result<Value> {
        let timeout = if method == "initialize" {
            INITIALIZE_TIMEOUT
        } else {
            REQUEST_TIMEOUT
        };
        self.request_with_timeout(method, params, timeout).await
    }

    /// Send a JSON-RPC request and wait at most `timeout` for the response.
    ///
    /// Fails fast with a typed [`LspTransportError`] when the server is (or
    /// becomes) dead: registration checks the dead state under the pending
    /// lock, the reader drains pending requests on EOF, and write errors mark
    /// the connection dead.
    async fn request_with_timeout(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);

        let msg = serde_json::json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });

        let (tx, rx) = oneshot::channel();
        {
            let mut pending = self.pending.lock().await;
            if let Some(cause) = self.dead_cause() {
                return Err(anyhow::Error::new(cause));
            }
            pending.insert(id, tx);
        }

        if let Err(e) = self.send_message(&msg).await {
            self.pending.lock().await.remove(&id);
            return Err(anyhow::Error::new(self.write_failed(&e).await));
        }
        debug!("Sent LSP request: {} (id={})", method, id);

        let response = match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(resp)) => resp,
            Ok(Err(_)) => {
                // Sender dropped: the reader marked the connection dead.
                let cause = self
                    .dead_cause()
                    .unwrap_or_else(|| LspTransportError::ServerExited {
                        server: self.server_name.clone(),
                        detail: String::new(),
                    });
                return Err(anyhow::Error::new(cause));
            }
            Err(_) => {
                self.pending.lock().await.remove(&id);
                return Err(anyhow::Error::new(LspTransportError::TimedOut {
                    server: self.server_name.clone(),
                    method: method.to_string(),
                    secs: timeout.as_secs(),
                }));
            }
        };

        if let Some(error) = response.get("error") {
            let code = error.get("code").and_then(|c| c.as_i64()).unwrap_or(-1);
            let message = error
                .get("message")
                .and_then(|m| m.as_str())
                .unwrap_or("Unknown error")
                .to_string();
            let data = error.get("data").cloned();
            return Err(anyhow::Error::new(LspRpcResponseError {
                method: method.to_string(),
                code,
                message,
                data,
            }));
        }

        Ok(response.get("result").cloned().unwrap_or(Value::Null))
    }

    /// Classify a stdin write failure, mark the connection dead, and return
    /// the recorded cause.
    async fn write_failed(&self, err: &anyhow::Error) -> LspTransportError {
        if is_broken_pipe(err) {
            // Record the observed EPIPE before cleanup closes stdout. Without
            // this ordering the reader can race ahead and replace the more
            // precise BrokenPipe cause with ServerExited.
            let initial = LspTransportError::BrokenPipe {
                server: self.server_name.clone(),
                detail: String::new(),
            };
            mark_dead(&self.pending, &self.dead, initial).await;
            let detail = describe_exit(
                &self.server_name,
                &self.child,
                self.process_group,
                &self.stderr_tail,
                &self.stderr_done,
            )
            .await;
            let detailed = LspTransportError::BrokenPipe {
                server: self.server_name.clone(),
                detail,
            };
            let mut slot = self
                .dead
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if matches!(slot.as_ref(), Some(LspTransportError::BrokenPipe { server, .. }) if server == &self.server_name)
            {
                *slot = Some(detailed.clone());
            }
            return slot.clone().unwrap_or(detailed);
        }

        let cause = LspTransportError::WriteFailed {
            server: self.server_name.clone(),
            message: format!("{err:#}"),
        };
        mark_dead(&self.pending, &self.dead, cause.clone()).await;
        self.dead_cause().unwrap_or(cause)
    }

    /// Send a JSON-RPC notification (no response expected).
    async fn notify(&self, method: &str, params: Value) -> Result<()> {
        if let Some(cause) = self.dead_cause() {
            return Err(anyhow::Error::new(cause));
        }
        let msg = serde_json::json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        });
        if let Err(e) = self.send_message(&msg).await {
            return Err(anyhow::Error::new(self.write_failed(&e).await));
        }
        debug!("Sent LSP notification: {}", method);
        Ok(())
    }

    /// Write a message with `Content-Length` framing.
    async fn send_message(&self, msg: &Value) -> Result<()> {
        let body = serde_json::to_string(msg)?;
        let header = format!("Content-Length: {}\r\n\r\n", body.len());

        let mut stdin = self.stdin.lock().await;
        stdin.write_all(header.as_bytes()).await?;
        stdin.write_all(body.as_bytes()).await?;
        stdin.flush().await?;
        Ok(())
    }

    /// Send `initialize` + `initialized` handshake.
    async fn initialize(&self) -> Result<Value> {
        let params = serde_json::json!({
            "processId": std::process::id(),
            "rootUri": self.root_uri,
            "capabilities": {
                "textDocument": {
                    "definition": { "dynamicRegistration": false },
                    "references": { "dynamicRegistration": false },
                    "documentSymbol": {
                        "dynamicRegistration": false,
                        "symbolKind": {
                            "valueSet": [1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26]
                        }
                    },
                    "hover": { "dynamicRegistration": false, "contentFormat": ["plaintext", "markdown"] },
                    "publishDiagnostics": { "relatedInformation": true },
                    "synchronization": {
                        "dynamicRegistration": false,
                        "didSave": true,
                        "willSave": false,
                        "willSaveWaitUntil": false
                    }
                },
                "workspace": {
                    "workspaceFolders": true
                }
            },
            "workspaceFolders": [{
                "uri": self.root_uri,
                "name": "workspace"
            }]
        });

        let result = self.request("initialize", params).await?;
        if result
            .get("serverInfo")
            .and_then(|info| info.get("name"))
            .and_then(Value::as_str)
            == Some("selfware")
        {
            self.indexing
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .synchronous_open_ack = true;
        }

        // Send initialized notification
        self.notify("initialized", serde_json::json!({})).await?;

        info!("LSP server initialized for {:?}", self.language);
        Ok(result)
    }

    /// Kill the server immediately (no polite shutdown) — used when it never
    /// finished starting, so a hung server is not waited on again.
    async fn kill_now(&self) {
        let mut child = self.child.lock().await;
        // Child::id() becomes None after the handle reaps the leader. Gate
        // the raw pgid on that live/unreaped identity so a later shutdown can
        // never signal a group that reused the numeric id.
        kill_lsp_process_group(&child, self.process_group);
        let reaped = match child.try_wait() {
            Ok(Some(_)) => true,
            _ => {
                let _ = child.kill().await;
                child.wait().await.is_ok()
            }
        };
        if let (Some(id), true) = (&self.resource_id, reaped) {
            crate::resources::ResourceRegistry::global().release(id, "LSP server shut down");
        }
        drop(child);
        if let Some(h) = self.reader_handle.lock().await.take() {
            h.abort();
        }
    }

    /// Gracefully shut down the server.
    async fn shutdown(&self) -> Result<()> {
        info!("Shutting down LSP server for {:?}", self.language);

        // A dead server cannot answer; skip the polite handshake entirely.
        if self.dead_cause().is_none() {
            // Send shutdown request (server should respond)
            let _ = self
                .request_with_timeout("shutdown", Value::Null, SHUTDOWN_TIMEOUT)
                .await;

            // Send exit notification
            let _ = self.notify("exit", Value::Null).await;

            // Give the server a moment to exit gracefully, then kill
            tokio::time::sleep(Duration::from_millis(500)).await;
        }

        self.kill_now().await;
        Ok(())
    }
}

impl Drop for LspServerConnection {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.reader_handle.try_lock() {
            if let Some(h) = guard.take() {
                h.abort();
            }
        }
        let reaped = if let Ok(mut child) = self.child.try_lock() {
            kill_lsp_process_group(&child, self.process_group);
            let _ = child.start_kill();
            matches!(child.try_wait(), Ok(Some(_)))
        } else {
            false
        };
        if let (Some(id), true) = (&self.resource_id, reaped) {
            crate::resources::ResourceRegistry::global().release(id, "LSP server dropped");
        }
    }
}

/// Read a single Content-Length framed LSP message from a reader.
async fn read_lsp_message<R: tokio::io::AsyncRead + Unpin>(
    reader: &mut BufReader<R>,
) -> Result<Option<Value>> {
    let Some(body) = crate::mcp::transport::read_content_length_message(reader).await? else {
        return Ok(None);
    };
    let msg: Value = serde_json::from_str(&body)?;
    Ok(Some(msg))
}

// ---------------------------------------------------------------------------
// Public LspClient — manages multiple language server connections
// ---------------------------------------------------------------------------

/// Client that manages language server connections for multiple languages.
///
/// Lazily starts the appropriate server on the first request for a given
/// language, and keeps it alive for the session. If a running server crashes,
/// it is restarted on the next request. A server that FAILED TO START is
/// remembered for the session: later calls fail immediately with the recorded
/// cause instead of re-spawning it and waiting again.
pub struct LspClient {
    connections: Arc<Mutex<HashMap<Language, Arc<LspServerConnection>>>>,
    project_root: PathBuf,
    /// Per-document version counters for `textDocument/didChange`.
    document_versions: Arc<Mutex<HashMap<String, u32>>>,
    /// Start failures recorded this session, keyed by language.
    failed_starts: Arc<Mutex<HashMap<Language, String>>>,
    /// Serializes check-and-start so concurrent calls never race to spawn two
    /// servers for the same language.
    start_lock: Mutex<()>,
    /// Replacement server candidates per language (tests, custom setups).
    candidate_overrides: HashMap<Language, Vec<(String, Vec<String>)>>,
    /// Upper bound on waiting for indexing before retrying an empty query.
    indexing_wait: Duration,
    /// Optional per-instance safety configuration for returned-location gating.
    safety_config: Option<crate::config::SafetyConfig>,
}

impl LspClient {
    /// Create a new LspClient rooted at the given project directory.
    pub fn new(project_root: &Path) -> Self {
        Self {
            connections: Arc::new(Mutex::new(HashMap::new())),
            project_root: project_root.to_path_buf(),
            document_versions: Arc::new(Mutex::new(HashMap::new())),
            failed_starts: Arc::new(Mutex::new(HashMap::new())),
            start_lock: Mutex::new(()),
            candidate_overrides: HashMap::new(),
            indexing_wait: DEFAULT_INDEXING_WAIT,
            safety_config: None,
        }
    }

    /// Override the safety policy used to validate server-returned locations.
    pub fn with_safety_config(mut self, config: crate::config::SafetyConfig) -> Self {
        self.safety_config = Some(config);
        self
    }

    #[cfg(test)]
    pub(crate) fn safety_config(&self) -> Option<&crate::config::SafetyConfig> {
        self.safety_config.as_ref()
    }

    /// Use `candidates` (command, args) instead of the built-in server list
    /// for `lang`.
    pub fn with_server_candidates(
        mut self,
        lang: Language,
        candidates: Vec<(String, Vec<String>)>,
    ) -> Self {
        self.candidate_overrides.insert(lang, candidates);
        self
    }

    /// Override how long an empty query waits for indexing to finish before
    /// its single retry (default [`DEFAULT_INDEXING_WAIT`]).
    pub fn with_indexing_wait(mut self, wait: Duration) -> Self {
        self.indexing_wait = wait;
        self
    }

    /// Initialize (or lazily start) the language server for the given file.
    pub async fn initialize(&self, project_root: &Path) -> Result<()> {
        // Just stores the root; actual servers start lazily.
        info!("LspClient initialized for {}", project_root.display());
        Ok(())
    }

    /// Check if the language server for `lang` is currently indexing.
    pub async fn is_indexing(&self, lang: Language) -> bool {
        let conns = self.connections.lock().await;
        conns.get(&lang).map(|c| c.is_indexing()).unwrap_or(false)
    }

    /// Get or start the connection for a language.
    async fn connection_for(&self, lang: Language) -> Result<Arc<LspServerConnection>> {
        let _start = self.start_lock.lock().await;
        {
            let mut conns = self.connections.lock().await;
            if let Some(conn) = conns.get(&lang) {
                let alive = if conn.dead_cause().is_some() {
                    false
                } else {
                    // Check if the process is still alive (can't check =>
                    // assume alive).
                    let mut child = conn.child.lock().await;
                    !matches!(child.try_wait(), Ok(Some(_)))
                };
                if alive {
                    return Ok(Arc::clone(conn));
                }
                // Died mid-session: drop it and fall through to restart.
                if let Some(old) = conns.remove(&lang) {
                    old.kill_now().await;
                }
            }
        }

        if let Some(cause) = self.failed_starts.lock().await.get(&lang) {
            bail!(
                "LSP server for {:?} is unavailable this session (it failed to start earlier \
                 and is not retried; restart selfware after fixing it): {}",
                lang,
                cause
            );
        }

        match self.start_server(lang).await {
            Ok(conn) => Ok(conn),
            Err(e) => {
                let cause = format!("{e:#}");
                self.failed_starts.lock().await.insert(lang, cause.clone());
                Err(e)
            }
        }
    }

    /// Start a language server, initialize it, and store the connection.
    async fn start_server(&self, lang: Language) -> Result<Arc<LspServerConnection>> {
        let candidates = self
            .candidate_overrides
            .get(&lang)
            .cloned()
            .unwrap_or_else(|| server_candidates(lang));
        let mut failures: Vec<String> = Vec::new();

        for (cmd, args) in &candidates {
            if !binary_exists(cmd).await {
                debug!("LSP server binary not found: {}", cmd);
                continue;
            }

            match LspServerConnection::spawn(cmd, args, &self.project_root, lang).await {
                Ok(conn) => {
                    // Run the initialize handshake. A dead server fails this
                    // fast with its exit cause (stderr tail, remediation).
                    if let Err(e) = conn.initialize().await {
                        warn!("LSP initialize failed for {}: {:#}", cmd, e);
                        failures.push(format!("{e:#}"));
                        conn.kill_now().await;
                        continue;
                    }

                    let conn = Arc::new(conn);
                    let mut conns = self.connections.lock().await;
                    conns.insert(lang, Arc::clone(&conn));
                    return Ok(conn);
                }
                Err(e) => {
                    debug!("Failed to spawn {}: {:#}", cmd, e);
                    failures.push(format!("{e:#}"));
                    continue;
                }
            }
        }

        if failures.is_empty() {
            bail!(
                "No LSP server available for {:?}. Install one of: {:?}",
                lang,
                candidates
                    .iter()
                    .map(|(c, _)| c.as_str())
                    .collect::<Vec<_>>()
            )
        }
        bail!(
            "LSP server for {:?} failed to start: {}",
            lang,
            failures.join("; ")
        )
    }

    fn has_windows_drive_prefix(s: &str) -> bool {
        let bytes = s.as_bytes();
        bytes.len() >= 2
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && (bytes.len() == 2 || bytes[2] == b'/' || bytes[2] == b'\\')
    }

    fn strip_verbatim_prefix(path: String) -> String {
        path.strip_prefix(r"\\?\")
            .map(str::to_string)
            .unwrap_or(path)
    }

    fn normalize_lexical_slashes(path: &str) -> String {
        let slashed = path.replace('\\', "/");
        let leading_slash = slashed.starts_with('/');
        let mut drive: Option<String> = None;
        let mut stack: Vec<&str> = Vec::new();

        for (idx, seg) in slashed.split('/').enumerate() {
            if idx == 0
                && !leading_slash
                && seg.len() == 2
                && seg.as_bytes()[0].is_ascii_alphabetic()
                && seg.as_bytes()[1] == b':'
            {
                drive = Some(seg.to_string());
                continue;
            }
            match seg {
                "" | "." => {}
                ".." => {
                    stack.pop();
                }
                other => stack.push(other),
            }
        }

        let joined = stack.join("/");
        if let Some(d) = drive {
            if joined.is_empty() {
                format!("{d}/")
            } else {
                format!("{d}/{joined}")
            }
        } else if leading_slash {
            format!("/{joined}")
        } else {
            joined
        }
    }

    /// Build a `TextDocumentIdentifier` from a file path or `file://` URI.
    ///
    /// Normalizes the path to an absolute, canonical `file://` URI (with full
    /// UTF-8 percent-encoding and unescaped Windows drive colons) so that LSP
    /// servers receive the same identifier regardless of whether the caller
    /// passed a relative path, absolute path, or `file://` URI.
    fn file_uri(file: &str) -> String {
        let candidate = if Self::strip_file_uri_scheme(file).is_some() {
            Self::uri_to_path(file)
        } else {
            file.to_string()
        };

        // Resolve to an absolute, canonical path when possible.
        let abs = if Path::new(&candidate).is_absolute()
            || candidate.starts_with('/')
            || Self::has_windows_drive_prefix(&candidate)
        {
            std::fs::canonicalize(&candidate)
                .map(|p| Self::strip_verbatim_prefix(p.display().to_string()))
                .unwrap_or_else(|_| Self::normalize_lexical_slashes(&candidate))
        } else {
            std::env::current_dir()
                .map(|cwd| {
                    let joined = cwd.join(&candidate);
                    std::fs::canonicalize(&joined)
                        .map(|p| Self::strip_verbatim_prefix(p.display().to_string()))
                        .unwrap_or_else(|_| {
                            Self::normalize_lexical_slashes(&joined.display().to_string())
                        })
                })
                .unwrap_or_else(|_| Self::normalize_lexical_slashes(&candidate))
        };

        // On Windows, absolute paths look like `C:\...`; on Unix, `/...`.
        // The `file://` scheme expects `file:///path` (three slashes for
        // Unix) or `file:///C:/...` on Windows (with forward slashes).
        let normalized = abs.replace('\\', "/");

        // Percent-encode UTF-8 bytes of characters that are not allowed
        // unencoded in a file URI path component, preserving Windows
        // drive-letter segments (`C:`) unescaped.
        let starts_with_slash = normalized.starts_with('/');
        let encoded: String = normalized
            .split('/')
            .enumerate()
            .map(|(idx, segment)| {
                let is_drive_segment = (idx == 0 || (idx == 1 && starts_with_slash))
                    && segment.len() == 2
                    && segment.as_bytes()[0].is_ascii_alphabetic()
                    && segment.as_bytes()[1] == b':';
                if is_drive_segment {
                    return segment.to_string();
                }

                let mut out = String::with_capacity(segment.len());
                let mut utf8_buf = [0u8; 4];
                for ch in segment.chars() {
                    if ch.is_ascii_alphanumeric()
                        || ch == '-'
                        || ch == '.'
                        || ch == '_'
                        || ch == '~'
                    {
                        out.push(ch);
                    } else {
                        for &byte in ch.encode_utf8(&mut utf8_buf).as_bytes() {
                            use std::fmt::Write;
                            let _ = write!(out, "%{:02X}", byte);
                        }
                    }
                }
                out
            })
            .collect::<Vec<_>>()
            .join("/");

        if encoded.starts_with('/') {
            format!("file://{}", encoded)
        } else {
            // Windows drive letter: `C:/...` → `file:///C:/...`
            format!("file:///{}", encoded)
        }
    }

    fn hex_nibble(byte: u8) -> Option<u8> {
        match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            b'A'..=b'F' => Some(byte - b'A' + 10),
            _ => None,
        }
    }

    fn strip_file_uri_scheme(uri: &str) -> Option<&str> {
        let prefix = uri.get(..7)?;
        if prefix.eq_ignore_ascii_case("file://") {
            Some(&uri[7..])
        } else {
            None
        }
    }

    /// Parse a local `file://` URI into a percent-decoded filesystem path,
    /// rejecting non-`file://` schemes and non-empty, non-`localhost`
    /// authorities (e.g. `file://evil.host/src/main.rs`).
    fn parse_file_uri(uri: &str) -> Option<String> {
        let rest = Self::strip_file_uri_scheme(uri)?;
        let path_part = if rest.starts_with('/') {
            rest
        } else {
            let slash = rest.find('/')?;
            let host = &rest[..slash];
            if !host.eq_ignore_ascii_case("localhost") {
                return None;
            }
            &rest[slash..]
        };

        let bytes = path_part.as_bytes();
        let mut decoded_bytes = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%' && i + 2 < bytes.len() {
                if let (Some(hi), Some(lo)) = (
                    Self::hex_nibble(bytes[i + 1]),
                    Self::hex_nibble(bytes[i + 2]),
                ) {
                    decoded_bytes.push((hi << 4) | lo);
                    i += 3;
                    continue;
                }
            }
            decoded_bytes.push(bytes[i]);
            i += 1;
        }

        let decoded = String::from_utf8(decoded_bytes)
            .unwrap_or_else(|e| String::from_utf8_lossy(&e.into_bytes()).into_owned());

        // Windows drive URI `file:///C:/...` decodes to `/C:/...` -> `C:/...`.
        let db = decoded.as_bytes();
        if db.len() >= 3
            && db[0] == b'/'
            && db[1].is_ascii_alphabetic()
            && db[2] == b':'
            && (db.len() == 3 || db[3] == b'/')
        {
            Some(decoded[1..].to_string())
        } else {
            Some(decoded)
        }
    }

    /// Convert a `file://` URI into a percent-decoded filesystem path.
    /// Rejects non-empty, non-`localhost` `file://` authorities by returning an
    /// empty string so callers fail closed.
    fn uri_to_path(uri: &str) -> String {
        if Self::strip_file_uri_scheme(uri).is_some() {
            Self::parse_file_uri(uri).unwrap_or_default()
        } else {
            uri.to_string()
        }
    }

    // -----------------------------------------------------------------------
    // Public LSP operations
    // -----------------------------------------------------------------------

    /// Notify the server that a file has been opened.
    pub async fn did_open(&self, file: &str, content: &str) -> Result<()> {
        let local_path = Self::uri_to_path(file);
        let lang = Language::from_path(&local_path)
            .ok_or_else(|| anyhow::anyhow!("Cannot detect language for: {}", file))?;

        let uri = Self::file_uri(&local_path);
        {
            let mut versions = self.document_versions.lock().await;
            versions.insert(uri.clone(), 1);
        }

        let conn = self.connection_for(lang).await?;
        conn.indexing
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .record_uri_opened(&uri);
        conn.notify(
            "textDocument/didOpen",
            serde_json::json!({
                "textDocument": {
                    "uri": uri,
                    "languageId": lang.id(),
                    "version": 1,
                    "text": content,
                }
            }),
        )
        .await
    }

    /// Notify the server that a file has been closed.
    ///
    /// Sends `textDocument/didClose` so the LSP server can release resources
    /// associated with the document.  Call this after a `did_open` when the
    /// caller no longer needs diagnostics / navigation for that file.
    pub async fn did_close(&self, file: &str) -> Result<()> {
        let local_path = Self::uri_to_path(file);
        let lang = Language::from_path(&local_path)
            .ok_or_else(|| anyhow::anyhow!("Cannot detect language for: {}", file))?;

        let uri = Self::file_uri(&local_path);
        {
            let mut versions = self.document_versions.lock().await;
            versions.remove(&uri);
        }

        let conn = self.connection_for(lang).await?;
        conn.notify(
            "textDocument/didClose",
            serde_json::json!({
                "textDocument": {
                    "uri": uri,
                }
            }),
        )
        .await
    }

    /// Run `query` against `conn`; an empty result while the server is
    /// indexing waits (bounded) for indexing to finish and is retried once.
    async fn settled<T, Q, Fut>(
        &self,
        conn: &Arc<LspServerConnection>,
        is_empty: impl Fn(&T) -> bool,
        query: Q,
    ) -> Result<LspQueryOutcome<T>>
    where
        Q: FnMut() -> Fut,
        Fut: std::future::Future<Output = Result<T>>,
    {
        let probe = Arc::clone(conn);
        query_settling_indexing(
            move || probe.is_indexing(),
            is_empty,
            self.indexing_wait,
            query,
        )
        .await
    }

    /// Validate that a server-returned location resolves inside the workspace
    /// root, avoids private discovery trees, and passes the workspace path
    /// safety gate, returning `(trusted_locations, filtered_out_count)`.
    fn filter_trusted_locations_counted(&self, locations: Vec<Location>) -> (Vec<Location>, usize) {
        let input_len = locations.len();
        if locations.is_empty() {
            return (locations, 0);
        }
        let Ok(root_canon) = std::fs::canonicalize(&self.project_root) else {
            return (Vec::new(), input_len);
        };
        if crate::safety::source_context::path_contains_private_discovery_state(&self.project_root)
            || crate::safety::source_context::path_contains_private_discovery_state(&root_canon)
        {
            return (Vec::new(), input_len);
        }

        let safety = match &self.safety_config {
            Some(cfg) => {
                let mut cfg = cfg.clone();
                let raw_root_prefix = self.project_root.to_string_lossy();
                let canon_root_prefix = root_canon.to_string_lossy();
                if raw_root_prefix != canon_root_prefix {
                    let rewritten: Vec<String> = cfg
                        .allowed_paths
                        .iter()
                        .filter_map(|pat| {
                            pat.strip_prefix(raw_root_prefix.as_ref())
                                .map(|suffix| format!("{canon_root_prefix}{suffix}"))
                        })
                        .collect();
                    cfg.allowed_paths.extend(rewritten);
                }
                cfg
            }
            None => crate::config::SafetyConfig {
                allowed_paths: vec![format!("{}/**", root_canon.display()), "./**".into()],
                ..Default::default()
            },
        };
        let validator =
            crate::safety::path_validator::PathValidator::new(&safety, root_canon.clone());
        let checker = crate::safety::SafetyChecker::with_working_dir(&safety, root_canon.clone());

        let kept: Vec<Location> = locations
            .into_iter()
            .filter(|loc| {
                let raw_path = Path::new(&loc.file);
                if loc.file.is_empty()
                    || crate::safety::source_context::path_contains_private_discovery_state(
                        raw_path,
                    )
                {
                    return false;
                }
                let candidate = if raw_path.is_absolute() {
                    raw_path.to_path_buf()
                } else {
                    self.project_root.join(raw_path)
                };
                if !crate::safety::source_context::broad_discovery_file_is_safe(&candidate) {
                    return false;
                }
                let Ok(canon) = std::fs::canonicalize(&candidate) else {
                    return false;
                };
                if !canon.starts_with(&root_canon) {
                    return false;
                }
                let rel = canon.strip_prefix(&root_canon).unwrap_or(&canon);
                if crate::safety::source_context::path_contains_private_discovery_state(rel)
                    || crate::safety::source_context::path_contains_private_discovery_state(&canon)
                    || checker.is_path_denied(rel)
                    || checker.is_path_denied(&canon)
                {
                    return false;
                }
                validator.validate(&rel.to_string_lossy()).is_ok()
                    && validator.validate(&canon.to_string_lossy()).is_ok()
            })
            .collect();
        let dropped = input_len.saturating_sub(kept.len());
        (kept, dropped)
    }

    /// Validate that a server-returned location resolves inside the workspace
    /// root, avoids private discovery trees, and passes the workspace path
    /// safety gate.
    #[cfg_attr(not(test), allow(dead_code))]
    fn filter_trusted_locations(&self, locations: Vec<Location>) -> Vec<Location> {
        self.filter_trusted_locations_counted(locations).0
    }

    fn filter_trusted_symbols_with_locations_counted(
        &self,
        items: Vec<(SymbolInfo, Option<Location>)>,
        require_location: bool,
    ) -> (Vec<(SymbolInfo, Option<Location>)>, usize) {
        let input_len = items.len();
        let kept: Vec<(SymbolInfo, Option<Location>)> = items
            .into_iter()
            .filter_map(|(symbol, loc)| match loc {
                Some(location) => {
                    let mut accepted = self.filter_trusted_locations_counted(vec![location]).0;
                    accepted.pop().map(|valid_loc| (symbol, Some(valid_loc)))
                }
                None if require_location => None,
                None => Some((symbol, None)),
            })
            .collect();
        let dropped = input_len.saturating_sub(kept.len());
        (kept, dropped)
    }

    fn filter_trusted_symbols_counted(
        &self,
        items: Vec<(SymbolInfo, Option<Location>)>,
        require_location: bool,
    ) -> (Vec<SymbolInfo>, usize) {
        let (kept, dropped) =
            self.filter_trusted_symbols_with_locations_counted(items, require_location);
        (kept.into_iter().map(|(sym, _)| sym).collect(), dropped)
    }

    /// Issue a position-based location request (`definition`, `references`,
    /// `implementation`) with indexing settling, open-document verification,
    /// incomplete-index signal handling, and workspace trust filtering.
    async fn verified_location_query(
        &self,
        conn: &Arc<LspServerConnection>,
        uri: &str,
        method: &'static str,
        params: Value,
    ) -> Result<LspQueryOutcome<Vec<Location>>> {
        let is_loc_empty = |(locs, server_truncated): &(Vec<Location>, bool)| {
            locs.is_empty() && !*server_truncated
        };
        let initial = self
            .settled(conn, is_loc_empty, || {
                let conn = Arc::clone(conn);
                let params = params.clone();
                async move {
                    match conn.request(method, params).await {
                        Ok(result) => {
                            let server_truncated = value_signals_incomplete_or_truncated(&result);
                            let items_val = result.get("items").unwrap_or(&result);
                            let locs = Self::parse_locations(items_val)?;
                            Ok((locs, server_truncated))
                        }
                        Err(err) if is_incomplete_rpc_error(&err) => Ok((Vec::new(), true)),
                        Err(err) => Err(err),
                    }
                }
            })
            .await?;
        let verified = self
            .verify_open_outcome(conn, uri, initial, is_loc_empty, || {
                let conn = Arc::clone(conn);
                let params = params.clone();
                async move {
                    match conn.request(method, params).await {
                        Ok(result) => {
                            let server_truncated = value_signals_incomplete_or_truncated(&result);
                            let items_val = result.get("items").unwrap_or(&result);
                            let locs = Self::parse_locations(items_val)?;
                            Ok((locs, server_truncated))
                        }
                        Err(err) if is_incomplete_rpc_error(&err) => Ok((Vec::new(), true)),
                        Err(err) => Err(err),
                    }
                }
            })
            .await?;
        let (raw_locs, server_truncated) = verified.value;
        let (trusted, filtered_out) = self.filter_trusted_locations_counted(raw_locs);
        Ok(LspQueryOutcome {
            value: trusted,
            still_indexing: verified.still_indexing,
            truncated: verified.truncated || server_truncated || filtered_out > 0,
            total_matches: verified.total_matches,
            unverified_open: verified.unverified_open,
        })
    }

    /// Go to the definition of the symbol at the given position.
    ///
    /// `still_indexing` / `unverified_open` on an empty outcome means "not found YET",
    /// not a confirmed absence.
    pub async fn goto_definition(
        &self,
        file: &str,
        line: u32,
        col: u32,
    ) -> Result<LspQueryOutcome<Vec<Location>>> {
        let local_path = Self::uri_to_path(file);
        let lang = Language::from_path(&local_path)
            .ok_or_else(|| anyhow::anyhow!("Cannot detect language for: {}", file))?;

        let content = crate::tools::file::read_to_string_capped_async(
            Path::new(&local_path),
            crate::tools::file::MAX_SOURCE_READ_SIZE,
        )
        .await
        .with_context(|| format!("Failed to read '{}' for LSP goto_definition", file))?;

        let conn = self.connection_for(lang).await?;
        let uri = Self::file_uri(&local_path);
        self.did_open(&local_path, &content).await?;

        let outcome = self
            .verified_location_query(
                &conn,
                &uri,
                "textDocument/definition",
                serde_json::json!({
                    "textDocument": { "uri": uri.clone() },
                    "position": { "line": line, "character": col }
                }),
            )
            .await;

        // Close the document so the server doesn't leak it.
        let _ = self.did_close(&local_path).await;
        outcome
    }

    /// Settle an empty post-`didOpen` outcome against server open/indexing signals.
    async fn verify_open_outcome<T, Q, Fut>(
        &self,
        conn: &Arc<LspServerConnection>,
        uri: &str,
        mut outcome: LspQueryOutcome<T>,
        is_empty: impl Fn(&T) -> bool,
        mut retry_query: Q,
    ) -> Result<LspQueryOutcome<T>>
    where
        Q: FnMut() -> Fut,
        Fut: std::future::Future<Output = Result<T>>,
    {
        if !is_empty(&outcome.value) || outcome.still_indexing || conn.has_settled_open(uri).await {
            return Ok(outcome);
        }

        let grace = self.indexing_wait.min(Duration::from_millis(250));
        let deadline = tokio::time::Instant::now() + grace;
        let mut saw_activity = false;
        while tokio::time::Instant::now() < deadline {
            if conn.is_indexing() || conn.has_settled_open(uri).await {
                saw_activity = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }

        if saw_activity {
            let retried = self.settled(conn, &is_empty, &mut retry_query).await?;
            outcome = retried;
        }

        if is_empty(&outcome.value) && !outcome.still_indexing && !conn.has_settled_open(uri).await
        {
            if conn.is_indexing() {
                outcome.still_indexing = true;
            } else {
                outcome.unverified_open = true;
            }
        }

        Ok(outcome)
    }

    /// Find all references to the symbol at the given position.
    ///
    /// `still_indexing` / `unverified_open` on an empty outcome means "0
    /// references found SO FAR", not a confirmed zero.
    pub async fn find_references(
        &self,
        file: &str,
        line: u32,
        col: u32,
    ) -> Result<LspQueryOutcome<Vec<Location>>> {
        let local_path = Self::uri_to_path(file);
        let lang = Language::from_path(&local_path)
            .ok_or_else(|| anyhow::anyhow!("Cannot detect language for: {}", file))?;
        let conn = self.connection_for(lang).await?;
        let uri = Self::file_uri(&local_path);
        let params = serde_json::json!({
            "textDocument": { "uri": uri.clone() },
            "position": { "line": line, "character": col },
            "context": { "includeDeclaration": true }
        });

        self.verified_location_query(&conn, &uri, "textDocument/references", params)
            .await
    }

    /// List all symbols in a document.
    pub async fn document_symbols(&self, file: &str) -> Result<LspQueryOutcome<Vec<SymbolInfo>>> {
        let local_path = Self::uri_to_path(file);
        let lang = Language::from_path(&local_path)
            .ok_or_else(|| anyhow::anyhow!("Cannot detect language for: {}", file))?;
        let conn = self.connection_for(lang).await?;
        let uri = Self::file_uri(&local_path);
        let params = serde_json::json!({
            "textDocument": { "uri": uri.clone() }
        });

        let is_doc_empty = |(items, truncated): &(Vec<(SymbolInfo, Option<Location>)>, bool)| {
            items.is_empty() && !*truncated
        };
        let outcome = self
            .settled(&conn, is_doc_empty, || {
                let conn = Arc::clone(&conn);
                let params = params.clone();
                async move {
                    match conn.request("textDocument/documentSymbol", params).await {
                        Ok(result) => {
                            let (items, truncated, _) = Self::parse_workspace_symbols(&result)?;
                            Ok((items, truncated))
                        }
                        Err(err) if is_incomplete_rpc_error(&err) => Ok((Vec::new(), true)),
                        Err(err) => Err(err),
                    }
                }
            })
            .await?;
        let verified = self
            .verify_open_outcome(&conn, &uri, outcome, is_doc_empty, || {
                let conn = Arc::clone(&conn);
                let params = params.clone();
                async move {
                    match conn.request("textDocument/documentSymbol", params).await {
                        Ok(result) => {
                            let (items, truncated, _) = Self::parse_workspace_symbols(&result)?;
                            Ok((items, truncated))
                        }
                        Err(err) if is_incomplete_rpc_error(&err) => Ok((Vec::new(), true)),
                        Err(err) => Err(err),
                    }
                }
            })
            .await?;
        let (raw_items, server_truncated) = verified.value;
        let (trusted, filtered_out) = self.filter_trusted_symbols_counted(raw_items, false);
        Ok(LspQueryOutcome {
            value: trusted,
            still_indexing: verified.still_indexing,
            truncated: verified.truncated || server_truncated || filtered_out > 0,
            total_matches: verified.total_matches,
            unverified_open: verified.unverified_open,
        })
    }

    /// Get hover information for a symbol.
    pub async fn hover(
        &self,
        file: &str,
        line: u32,
        col: u32,
    ) -> Result<LspQueryOutcome<Option<String>>> {
        let local_path = Self::uri_to_path(file);
        let lang = Language::from_path(&local_path)
            .ok_or_else(|| anyhow::anyhow!("Cannot detect language for: {}", file))?;
        let conn = self.connection_for(lang).await?;
        let uri = Self::file_uri(&local_path);
        let params = serde_json::json!({
            "textDocument": { "uri": uri.clone() },
            "position": { "line": line, "character": col }
        });

        let is_hover_empty = |(text, server_truncated): &(Option<String>, bool)| {
            text.is_none() && !*server_truncated
        };
        let initial = self
            .settled(&conn, is_hover_empty, || {
                let conn = Arc::clone(&conn);
                let params = params.clone();
                async move {
                    match conn.request("textDocument/hover", params).await {
                        Ok(result) => {
                            let server_truncated = value_signals_incomplete_or_truncated(&result);
                            Ok((Self::parse_hover(&result), server_truncated))
                        }
                        Err(err) if is_incomplete_rpc_error(&err) => Ok((None, true)),
                        Err(err) => Err(err),
                    }
                }
            })
            .await?;
        let verified = self
            .verify_open_outcome(&conn, &uri, initial, is_hover_empty, || {
                let conn = Arc::clone(&conn);
                let params = params.clone();
                async move {
                    match conn.request("textDocument/hover", params).await {
                        Ok(result) => {
                            let server_truncated = value_signals_incomplete_or_truncated(&result);
                            Ok((Self::parse_hover(&result), server_truncated))
                        }
                        Err(err) if is_incomplete_rpc_error(&err) => Ok((None, true)),
                        Err(err) => Err(err),
                    }
                }
            })
            .await?;
        let (hover_text, server_truncated) = verified.value;
        Ok(LspQueryOutcome {
            value: hover_text,
            still_indexing: verified.still_indexing,
            truncated: verified.truncated || server_truncated,
            total_matches: verified.total_matches,
            unverified_open: verified.unverified_open,
        })
    }

    /// Extract hover text: `contents` can be a string, MarkupContent, or array.
    fn parse_hover(result: &Value) -> Option<String> {
        if result.is_null() {
            return None;
        }
        match result.get("contents") {
            Some(Value::String(s)) => Some(s.clone()),
            Some(Value::Object(obj)) => {
                // MarkupContent: { kind: "markdown"|"plaintext", value: "..." }
                obj.get("value").and_then(|v| v.as_str()).map(String::from)
            }
            Some(Value::Array(arr)) => {
                let parts: Vec<String> = arr
                    .iter()
                    .filter_map(|item| match item {
                        Value::String(s) => Some(s.clone()),
                        Value::Object(obj) => {
                            obj.get("value").and_then(|v| v.as_str()).map(String::from)
                        }
                        _ => None,
                    })
                    .collect();
                if parts.is_empty() {
                    None
                } else {
                    Some(parts.join("\n\n"))
                }
            }
            _ => None,
        }
    }

    /// Get current diagnostics for a file (from last `publishDiagnostics` notification).
    pub async fn diagnostics(&self, file: &str) -> Result<Vec<Diagnostic>> {
        let local_path = Self::uri_to_path(file);
        let lang = Language::from_path(&local_path)
            .ok_or_else(|| anyhow::anyhow!("Cannot detect language for: {}", file))?;
        let conn = self.connection_for(lang).await?;

        let diag_store = conn.diagnostics.lock().await;
        let uri = Self::file_uri(&local_path);
        Ok(diag_store.get(&uri).cloned().unwrap_or_default())
    }

    /// Parse `workspace/symbol` results along with any server truncation metadata.
    fn parse_workspace_symbols(value: &Value) -> Result<WorkspaceSymbolsParsed> {
        if value.is_null() {
            return Ok((vec![], false, None));
        }

        if let Some(obj) = value.as_object() {
            let items_val = obj
                .get("items")
                .or_else(|| obj.get("symbols"))
                .unwrap_or(&Value::Null);
            let items = Self::parse_symbols_with_locations(items_val)?;
            let truncated = obj
                .get("truncated")
                .or_else(|| obj.get("isIncomplete"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let total_matches = obj
                .get("total_matches")
                .or_else(|| obj.get("totalMatches"))
                .and_then(Value::as_u64)
                .map(|n| n as usize);
            return Ok((items, truncated, total_matches));
        }

        let items = Self::parse_symbols_with_locations(value)?;
        let mut truncated = false;
        let mut total_matches = None;
        if let Some(arr) = value.as_array() {
            for entry in arr {
                if let Some(data) = entry.get("data") {
                    if data
                        .get("truncated")
                        .and_then(Value::as_bool)
                        .unwrap_or(false)
                    {
                        truncated = true;
                    }
                    if total_matches.is_none() {
                        total_matches = data
                            .get("total_matches")
                            .and_then(Value::as_u64)
                            .map(|n| n as usize);
                    }
                }
            }
        }
        Ok((items, truncated, total_matches))
    }

    /// `workspace/symbol` against one connection, preserving validated locations
    /// for cross-server deduplication alongside trust-filter truncation.
    async fn workspace_symbol_with_locations_on(
        &self,
        conn: &Arc<LspServerConnection>,
        query: &str,
    ) -> Result<LspQueryOutcome<Vec<(SymbolInfo, Option<Location>)>>> {
        let params = serde_json::json!({ "query": query });
        let outcome = self
            .settled(
                conn,
                |(items, truncated, _): &WorkspaceSymbolsParsed| items.is_empty() && !*truncated,
                || {
                    let conn = Arc::clone(conn);
                    let params = params.clone();
                    async move {
                        let result = conn.request("workspace/symbol", params).await?;
                        Self::parse_workspace_symbols(&result)
                    }
                },
            )
            .await?;
        let (items, truncated, total_matches) = outcome.value;
        let (trusted, filtered_out) =
            self.filter_trusted_symbols_with_locations_counted(items, true);
        Ok(LspQueryOutcome {
            value: trusted,
            still_indexing: outcome.still_indexing,
            truncated: truncated || filtered_out > 0,
            total_matches,
            unverified_open: false,
        })
    }

    /// Find workspace symbols matching a query string across every configured
    /// language present in the workspace (plus any already-started connections),
    /// queried in deterministic `Language` order.
    pub async fn workspace_symbol(&self, query: &str) -> Result<LspQueryOutcome<Vec<SymbolInfo>>> {
        let discovery = discover_workspace_languages(&self.project_root).await;
        let mut langs: Vec<Language> = {
            let conns = self.connections.lock().await;
            let mut set: HashSet<Language> = conns.keys().copied().collect();
            set.extend(discovery.languages);
            set.into_iter().collect()
        };
        langs.sort();

        let mut merged: Vec<SymbolInfo> = Vec::new();
        let mut seen: HashSet<(String, String, String, u32, u32)> = HashSet::new();
        let mut any_indexing = false;
        let mut any_truncated = discovery.unconfigured_code_languages || discovery.walk_incomplete;
        let mut total_matches_sum = 0usize;
        let mut saw_total_matches = false;
        let mut missing_total_on_truncated = false;
        let mut succeeded_count = 0usize;
        let mut had_error = false;
        let mut first_error: Option<anyhow::Error> = None;

        #[allow(clippy::too_many_arguments)]
        fn record_outcome(
            outcome: LspQueryOutcome<Vec<(SymbolInfo, Option<Location>)>>,
            succeeded_count: &mut usize,
            any_indexing: &mut bool,
            any_truncated: &mut bool,
            saw_total_matches: &mut bool,
            total_matches_sum: &mut usize,
            missing_total_on_truncated: &mut bool,
            seen: &mut HashSet<(String, String, String, u32, u32)>,
            merged: &mut Vec<SymbolInfo>,
        ) {
            *succeeded_count += 1;
            *any_indexing |= outcome.still_indexing;
            *any_truncated |= outcome.truncated;
            match outcome.total_matches {
                Some(n) => {
                    *saw_total_matches = true;
                    *total_matches_sum = total_matches_sum.saturating_add(n);
                }
                None => {
                    if outcome.truncated {
                        *missing_total_on_truncated = true;
                    } else {
                        *total_matches_sum = total_matches_sum.saturating_add(outcome.value.len());
                    }
                }
            }
            for (sym, loc) in outcome.value {
                let file_key = loc.map(|l| l.file).unwrap_or_default();
                let key = (
                    file_key,
                    sym.name.clone(),
                    sym.kind.clone(),
                    sym.line,
                    sym.column,
                );
                if seen.insert(key) {
                    merged.push(sym);
                }
            }
        }

        for lang in langs {
            match self.connection_for(lang).await {
                Ok(conn) => match self.workspace_symbol_with_locations_on(&conn, query).await {
                    Ok(outcome) => record_outcome(
                        outcome,
                        &mut succeeded_count,
                        &mut any_indexing,
                        &mut any_truncated,
                        &mut saw_total_matches,
                        &mut total_matches_sum,
                        &mut missing_total_on_truncated,
                        &mut seen,
                        &mut merged,
                    ),
                    Err(err) => {
                        had_error = true;
                        if first_error.is_none() {
                            first_error = Some(err);
                        }
                    }
                },
                Err(err) => {
                    had_error = true;
                    if first_error.is_none() {
                        first_error = Some(err);
                    }
                }
            }
        }

        if succeeded_count == 0 {
            if let Some(err) = first_error {
                return Err(err);
            }
        } else if had_error {
            any_truncated = true;
        }

        let total_matches = if saw_total_matches
            && !missing_total_on_truncated
            && !had_error
            && !discovery.unconfigured_code_languages
            && !discovery.walk_incomplete
        {
            Some(total_matches_sum.max(merged.len()))
        } else {
            None
        };

        Ok(LspQueryOutcome {
            value: merged,
            still_indexing: any_indexing,
            truncated: any_truncated,
            total_matches,
            unverified_open: false,
        })
    }

    /// Go to the implementation of a symbol at a given position.
    pub async fn goto_implementation(
        &self,
        file: &str,
        line: u32,
        col: u32,
    ) -> Result<LspQueryOutcome<Vec<Location>>> {
        let local_path = Self::uri_to_path(file);
        let lang = Language::from_path(&local_path)
            .ok_or_else(|| anyhow::anyhow!("Cannot detect language for: {}", file))?;

        let content = crate::tools::file::read_to_string_capped_async(
            Path::new(&local_path),
            crate::tools::file::MAX_SOURCE_READ_SIZE,
        )
        .await
        .with_context(|| format!("Failed to read '{}' for LSP goto_implementation", file))?;

        let conn = self.connection_for(lang).await?;
        let uri = Self::file_uri(&local_path);
        self.did_open(&local_path, &content).await?;

        let outcome = self
            .verified_location_query(
                &conn,
                &uri,
                "textDocument/implementation",
                serde_json::json!({
                    "textDocument": { "uri": uri.clone() },
                    "position": { "line": line, "character": col }
                }),
            )
            .await;

        // Close the document so the server doesn't leak it.
        let _ = self.did_close(&local_path).await;
        outcome
    }

    /// Gracefully shut down all connected language servers.
    pub async fn shutdown(&self) -> Result<()> {
        // Close all open documents before shutting down servers.
        let open_uris: Vec<String> = {
            let versions = self.document_versions.lock().await;
            versions.keys().cloned().collect()
        };
        for uri in &open_uris {
            let path = Self::uri_to_path(uri);
            let _ = self.did_close(&path).await;
        }

        let mut conns = self.connections.lock().await;
        for (lang, conn) in conns.drain() {
            if let Err(e) = conn.shutdown().await {
                warn!("Error shutting down LSP server for {:?}: {}", lang, e);
            }
        }
        Ok(())
    }

    /// Non-blocking cleanup suitable for synchronous `Drop` implementations,
    /// including single-threaded (`current_thread`) Tokio runtimes where
    /// `tokio::task::block_in_place` would panic.
    pub fn shutdown_nonblocking(&self) {
        if let Ok(mut versions) = self.document_versions.try_lock() {
            versions.clear();
        }
        if let Ok(mut conns) = self.connections.try_lock() {
            for (_lang, conn) in conns.drain() {
                if let Ok(mut guard) = conn.reader_handle.try_lock() {
                    if let Some(h) = guard.take() {
                        h.abort();
                    }
                }
                let reaped = if let Ok(mut child) = conn.child.try_lock() {
                    kill_lsp_process_group(&child, conn.process_group);
                    let _ = child.start_kill();
                    matches!(child.try_wait(), Ok(Some(_)))
                } else {
                    false
                };
                if let (Some(id), true) = (&conn.resource_id, reaped) {
                    crate::resources::ResourceRegistry::global()
                        .release(id, "LSP server shut down");
                }
            }
        }
    }

    // -----------------------------------------------------------------------
    // Response parsing helpers
    // -----------------------------------------------------------------------

    /// Parse a definition/references response into `Vec<Location>`.
    ///
    /// The LSP spec allows either a single Location, an array of Locations,
    /// or an array of LocationLinks.
    fn parse_locations(value: &Value) -> Result<Vec<Location>> {
        if value.is_null() {
            return Ok(vec![]);
        }

        if let Some(arr) = value.as_array() {
            let mut locs = Vec::new();
            for item in arr {
                if let Some(loc) = Self::parse_single_location(item) {
                    locs.push(loc);
                }
            }
            Ok(locs)
        } else if let Some(loc) = Self::parse_single_location(value) {
            Ok(vec![loc])
        } else {
            Ok(vec![])
        }
    }

    fn parse_single_location(value: &Value) -> Option<Location> {
        // Standard Location: { uri, range: { start: { line, character } } }
        let uri = value.get("uri").or_else(|| value.get("targetUri"))?;
        let uri_str = uri.as_str()?;
        let file = if Self::strip_file_uri_scheme(uri_str).is_some() {
            Self::parse_file_uri(uri_str)?
        } else if uri_str.contains("://") {
            return None;
        } else {
            uri_str.to_string()
        };

        let range = value
            .get("range")
            .or_else(|| value.get("targetSelectionRange"))?;
        let start = range.get("start")?;
        let line = start.get("line")?.as_u64()? as u32;
        let column = start.get("character")?.as_u64()? as u32;

        Some(Location { file, line, column })
    }

    /// Parse document symbols response.
    ///
    /// Can be `DocumentSymbol[]` (hierarchical) or `SymbolInformation[]` (flat).
    #[cfg_attr(not(test), allow(dead_code))]
    fn parse_symbols(value: &Value) -> Result<Vec<SymbolInfo>> {
        Ok(Self::parse_symbols_with_locations(value)?
            .into_iter()
            .map(|(sym, _)| sym)
            .collect())
    }

    /// Parse symbols together with any `location` attached to `SymbolInformation`
    /// / `WorkspaceSymbol` entries so callers can enforce workspace trust checks.
    fn parse_symbols_with_locations(value: &Value) -> Result<Vec<(SymbolInfo, Option<Location>)>> {
        if value.is_null() {
            return Ok(vec![]);
        }

        let empty = vec![];
        let arr = value.as_array().unwrap_or(&empty);
        let mut symbols = Vec::new();

        for item in arr {
            Self::collect_symbols_with_locations(item, &mut symbols);
        }

        Ok(symbols)
    }

    /// Recursively collect symbols (handles hierarchical DocumentSymbol and flat
    /// SymbolInformation / WorkspaceSymbol).
    fn collect_symbols_with_locations(
        value: &Value,
        out: &mut Vec<(SymbolInfo, Option<Location>)>,
    ) {
        let name = match value.get("name").and_then(|n| n.as_str()) {
            Some(n) => n.to_string(),
            None => return,
        };

        let kind_num = value.get("kind").and_then(|k| k.as_u64()).unwrap_or(0);
        let kind = symbol_kind_name(kind_num);

        // DocumentSymbol has "selectionRange", SymbolInformation / WorkspaceSymbol has "location".
        let (line, column, location) = if let Some(sel_range) = value.get("selectionRange") {
            let start = sel_range.get("start").unwrap_or(&Value::Null);
            (
                start.get("line").and_then(|l| l.as_u64()).unwrap_or(0) as u32,
                start.get("character").and_then(|c| c.as_u64()).unwrap_or(0) as u32,
                None,
            )
        } else if let Some(loc_val) = value.get("location") {
            let range = loc_val.get("range").unwrap_or(&Value::Null);
            let start = range.get("start").unwrap_or(&Value::Null);
            let line = start.get("line").and_then(|l| l.as_u64()).unwrap_or(0) as u32;
            let column = start.get("character").and_then(|c| c.as_u64()).unwrap_or(0) as u32;
            let file = loc_val
                .get("uri")
                .and_then(|u| u.as_str())
                .and_then(|uri_str| {
                    if Self::strip_file_uri_scheme(uri_str).is_some() {
                        Self::parse_file_uri(uri_str)
                    } else if uri_str.contains("://") {
                        None
                    } else {
                        Some(uri_str.to_string())
                    }
                })
                .unwrap_or_default();
            (line, column, Some(Location { file, line, column }))
        } else {
            (0, 0, None)
        };

        out.push((
            SymbolInfo {
                name,
                kind,
                line,
                column,
            },
            location,
        ));

        // Recurse into children (DocumentSymbol).
        if let Some(children) = value.get("children").and_then(|c| c.as_array()) {
            for child in children {
                Self::collect_symbols_with_locations(child, out);
            }
        }
    }
}

#[derive(Debug, Default)]
struct WorkspaceLanguageDiscovery {
    languages: Vec<Language>,
    unconfigured_code_languages: bool,
    walk_incomplete: bool,
}

async fn discover_workspace_languages(root: &Path) -> WorkspaceLanguageDiscovery {
    let root = root.to_path_buf();
    crate::tools::workspace_root::spawn_blocking(move || {
        let mut out = WorkspaceLanguageDiscovery::default();
        if crate::safety::source_context::discovery_root_is_private(&root) {
            out.walk_incomplete = true;
            return out;
        }
        let Ok(meta) = std::fs::symlink_metadata(&root) else {
            out.walk_incomplete = true;
            return out;
        };
        if !meta.is_dir() || meta.file_type().is_symlink() {
            out.walk_incomplete = true;
            return out;
        }

        let mut langs = HashSet::new();
        for entry_res in walkdir::WalkDir::new(&root)
            .follow_links(false)
            .into_iter()
            .filter_entry(|e| {
                crate::evolve::graph::retain_repository_entry(e)
                    && !crate::safety::source_context::is_private_discovery_dir_name(e.file_name())
            })
        {
            let Ok(entry) = entry_res else {
                out.walk_incomplete = true;
                continue;
            };
            if entry.path_is_symlink() {
                if entry.depth() > 0 {
                    out.walk_incomplete = true;
                }
                continue;
            }
            if !entry.file_type().is_file() {
                continue;
            }
            let path = entry.path();
            if crate::safety::source_context::path_contains_private_discovery_state(path) {
                continue;
            }
            let path_str = path.to_string_lossy();
            let lsp_lang = Language::from_path(path_str.as_ref());
            let is_code = crate::tools::introspect::CodeIntrospect::is_source_file(path);
            if lsp_lang.is_none() && !is_code {
                continue;
            }
            if !crate::safety::source_context::broad_discovery_file_is_safe(path) {
                out.walk_incomplete = true;
                continue;
            }
            if let Some(lang) = lsp_lang {
                langs.insert(lang);
            } else {
                out.unconfigured_code_languages = true;
            }
        }

        let mut sorted: Vec<Language> = langs.into_iter().collect();
        sorted.sort();
        out.languages = sorted;
        out
    })
    .await
    .unwrap_or(WorkspaceLanguageDiscovery {
        languages: Vec::new(),
        unconfigured_code_languages: false,
        walk_incomplete: true,
    })
}

/// Detect the dominant language in a project by counting source files.
#[cfg_attr(not(test), allow(dead_code))]
async fn detect_dominant_language(root: &Path) -> Option<Language> {
    let mut counts: HashMap<Language, usize> = HashMap::new();

    for entry in walkdir::WalkDir::new(root)
        .max_depth(3)
        .follow_links(false)
        .into_iter()
        .filter_entry(crate::evolve::graph::retain_repository_entry)
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file() && !e.path_is_symlink())
    {
        if let Some(lang) = Language::from_path(entry.path().to_string_lossy().as_ref()) {
            *counts.entry(lang).or_insert(0) += 1;
        }
    }

    counts.into_iter().max_by_key(|(_, c)| *c).map(|(l, _)| l)
}

fn symbol_kind_name(kind: u64) -> String {
    match kind {
        1 => "file",
        2 => "module",
        3 => "namespace",
        4 => "package",
        5 => "class",
        6 => "method",
        7 => "property",
        8 => "field",
        9 => "constructor",
        10 => "enum",
        11 => "interface",
        12 => "function",
        13 => "variable",
        14 => "constant",
        15 => "string",
        16 => "number",
        17 => "boolean",
        18 => "array",
        19 => "object",
        20 => "key",
        21 => "null",
        22 => "enum_member",
        23 => "struct",
        24 => "event",
        25 => "operator",
        26 => "type_parameter",
        _ => "unknown",
    }
    .to_string()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[path = "../../tests/unit/lsp/client/client_test.rs"]
mod tests;
