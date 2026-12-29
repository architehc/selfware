#![allow(dead_code, unused_imports, unused_variables)]
//! Page Controller — full Playwright-based browser automation tool.
//!
//! Spawns a companion Node.js process (`scripts/playwright-bridge.js`) that
//! communicates over stdin/stdout using newline-delimited JSON (NDJSON).
//! This avoids needing native Rust Playwright bindings while providing the
//! full Playwright API surface for browser automation.
//!
//! Falls back to the existing `browser.rs` fetch tools if Playwright is
//! unavailable.

use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::net::{IpAddr, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{oneshot, Mutex};
use tracing::{debug, info, warn};

use super::net_policy;
use super::net_policy::GuardedProxy;
use super::Tool;
use crate::safety::checker::validation::contains_outbound_credential_shape;

/// The Playwright bridge script, embedded in the binary at compile time so
/// PageControl works even when scripts/ is not shipped (cargo install --git /
/// release archives). Extracted to ~/.selfware/bridge/ on demand.
const EMBEDDED_BRIDGE_JS: &str = include_str!("../../scripts/playwright-bridge.js");

// ============================================================================
// Constants
// ============================================================================

/// Default per-action timeout in milliseconds.
const DEFAULT_TIMEOUT_MS: u64 = 30_000;

/// Maximum `file://` document size served from a checked descriptor (10 MiB).
const MAX_FILE_URL_BYTES: u64 = crate::tools::file::MAX_SOURCE_READ_SIZE;

/// Pinned Playwright package version used when explicit bridge installation opt-in is enabled (`A-P1-3`).
const PINNED_PLAYWRIGHT_VERSION: &str = "1.52.0";
/// Bounded async timeout for explicit opt-in Playwright dependency bootstrap (`A-P1-3`).
const PLAYWRIGHT_INSTALL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(300);
/// Cap on captured installer stdout/stderr (512 KiB).
const MAX_PLAYWRIGHT_INSTALL_OUTPUT_BYTES: usize = 512 * 1024;

fn pinned_bridge_package_json() -> String {
    format!(
        "{{\n  \"name\": \"selfware-playwright-bridge\",\n  \"private\": true,\n  \"dependencies\": {{ \"playwright\": \"{PINNED_PLAYWRIGHT_VERSION}\" }}\n}}\n"
    )
}

fn playwright_auto_install_opted_in() -> bool {
    std::env::var("SELFWARE_ALLOW_PLAYWRIGHT_INSTALL")
        .ok()
        .is_some_and(|raw| {
            matches!(
                raw.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on" | "enabled"
            )
        })
}

#[cfg(unix)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileDescriptorIdentity {
    dev: u64,
    ino: u64,
}

#[cfg(windows)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileDescriptorIdentity {
    volume_serial: u32,
    file_index: u64,
}

#[cfg(not(any(unix, windows)))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileDescriptorIdentity;

#[derive(Debug, Clone)]
struct PreparedFileNavigation {
    normalized_url: String,
    mime: String,
    body_base64: String,
    identity: FileDescriptorIdentity,
}

/// All valid actions for the page_control tool.
const VALID_ACTIONS: &[&str] = &[
    // Navigation
    "goto",
    "back",
    "forward",
    "reload",
    "wait_for",
    // Interaction
    "click",
    "type",
    "fill",
    "select",
    "check",
    "uncheck",
    "hover",
    "press",
    // Content extraction
    "text",
    "html",
    "attribute",
    "value",
    "count",
    "visible",
    // Page info
    "title",
    "url",
    "screenshot",
    "pdf",
    // JavaScript
    "evaluate",
    "evaluate_handle",
    // Multi-tab
    "new_tab",
    "switch_tab",
    "close_tab",
    "list_tabs",
    // Lifecycle
    "shutdown",
];

fn page_argument_contains_credential(value: &Value) -> bool {
    match value {
        Value::String(text) => contains_outbound_credential_shape(text),
        Value::Array(values) => values.iter().any(page_argument_contains_credential),
        Value::Object(values) => values.values().any(page_argument_contains_credential),
        _ => false,
    }
}

/// Enforce the outbound-content policy where the bridge command is built so
/// direct Tool invocations receive the same protection as agent-dispatched
/// calls. Output paths remain local; every value below crosses into the
/// browser and can be submitted to or evaluated inside a remote page.
fn reject_page_control_credential_shapes(args: &Value) -> Result<()> {
    for field in [
        "url",
        "selector",
        "text",
        "value",
        "values",
        "key",
        "name",
        "expression",
    ] {
        if args
            .get(field)
            .is_some_and(page_argument_contains_credential)
        {
            anyhow::bail!("Refusing page_control operation: credential-shaped value in {field}");
        }
    }
    Ok(())
}

// ============================================================================
// Bridge Process Communication
// ============================================================================

/// A bridge response from the Node.js playwright-bridge process.
#[derive(serde::Deserialize)]
struct BridgeResponse {
    id: Option<u64>,
    success: bool,
    result: Option<Value>,
    error: Option<String>,
}

impl std::fmt::Debug for BridgeResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BridgeResponse")
            .field("id", &self.id)
            .field("success", &self.success)
            .field(
                "result",
                &self
                    .result
                    .as_ref()
                    .map(crate::api::usage::redact_json_value_secrets),
            )
            .field(
                "error",
                &self
                    .error
                    .as_deref()
                    .map(|e| crate::api::usage::redact_and_bound_preview(e, 300)),
            )
            .finish()
    }
}

/// Maximum number of stderr lines from the bridge retained before the drainer
/// discards the rest. Chromium's logging can be extremely verbose; the pipe is
/// still drained (so the bridge never blocks on a full stderr pipe), only the
/// captured copy is bounded.
const MAX_BRIDGE_STDERR_LINES: usize = 400;

/// Typed, infrastructure-level failure of the Playwright bridge process (same
/// shape as `mcp::transport::McpTransportError`): the bridge died, its pipes
/// broke, or it never answered — as opposed to a Playwright error the bridge
/// reported on purpose (`success: false`). Cloneable so one death fails every
/// pending command with the same cause.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BridgeTransportError {
    /// The bridge's stdout reached EOF: Node exited or closed its output.
    #[error("Playwright bridge exited / closed its output{detail}")]
    Exited { detail: String },
    /// Reading the bridge's stdout failed.
    #[error("Playwright bridge output could not be read: {message}")]
    ReadFailed { message: String },
    /// Writing to the bridge's stdin hit a broken pipe (the bridge exited or
    /// closed its stdin). SIGPIPE is ignored, so this surfaces as EPIPE.
    #[error("Playwright bridge input is closed (broken pipe){detail}")]
    BrokenPipe { detail: String },
    /// Writing to the bridge's stdin failed for another reason.
    #[error("Playwright bridge write failed: {message}")]
    WriteFailed { message: String },
    /// The bridge did not answer in time (the bridge is NOT marked dead).
    #[error("Playwright-bridge command timed out after {timeout_ms}ms")]
    TimedOut { timeout_ms: u64 },
}

type BridgePending = HashMap<u64, oneshot::Sender<BridgeResponse>>;

/// `None` while the bridge is usable, otherwise the first fatal cause. Checked
/// under the pending-map lock so no command registers after the drain.
type BridgeDeadState = Arc<std::sync::Mutex<Option<BridgeTransportError>>>;

/// Last few bridge stderr lines, used to explain an exit
/// ("Cannot find module 'playwright'", a Node stack trace, ...).
const BRIDGE_STDERR_TAIL_LINES: usize = 5;
const BRIDGE_STDERR_TAIL_LINE_MAX_CHARS: usize = 300;

type BridgeStderrTail = Arc<std::sync::Mutex<std::collections::VecDeque<String>>>;

pub(crate) fn format_redacted_bridge_spawn(program: &str, args: &[&str]) -> (String, Vec<String>) {
    let safe_prog = crate::api::usage::redact_and_bound_preview(program, 200);
    let owned_args: Vec<String> = args.iter().map(|s| (*s).to_string()).collect();
    let safe_args = crate::api::usage::redact_command_args_for_log(&owned_args);
    (safe_prog, safe_args)
}

pub(crate) fn push_redacted_bridge_stderr_tail(
    tail: &mut std::collections::VecDeque<String>,
    raw_line: &str,
) -> Option<String> {
    let trimmed = raw_line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let sanitized =
        crate::api::usage::redact_and_bound_preview(trimmed, BRIDGE_STDERR_TAIL_LINE_MAX_CHARS);
    if tail.len() == BRIDGE_STDERR_TAIL_LINES {
        tail.pop_front();
    }
    tail.push_back(sanitized.clone());
    Some(sanitized)
}

pub(crate) fn sanitize_page_control_result_urls(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (k, v) in map.iter_mut() {
                if k == "url" {
                    let scrubbed_opt = v
                        .as_str()
                        .filter(|u| !u.starts_with("file://"))
                        .map(crate::api::usage::scrub_endpoint_url);
                    if let Some(scrubbed) = scrubbed_opt {
                        *v = Value::String(scrubbed);
                    }
                } else {
                    sanitize_page_control_result_urls(v);
                }
            }
        }
        Value::Array(items) => {
            for item in items.iter_mut() {
                sanitize_page_control_result_urls(item);
            }
        }
        _ => {}
    }
}

/// Record the bridge as dead (first cause wins) and fail every pending
/// command immediately by dropping its response channel.
async fn mark_bridge_dead(
    pending: &Mutex<BridgePending>,
    dead: &BridgeDeadState,
    cause: BridgeTransportError,
) {
    let mut pending = pending.lock().await;
    {
        let mut slot = dead.lock().unwrap_or_else(|p| p.into_inner());
        if slot.is_none() {
            *slot = Some(cause);
        }
    }
    pending.clear();
}

fn bridge_dead_cause(dead: &BridgeDeadState) -> Option<BridgeTransportError> {
    dead.lock().unwrap_or_else(|p| p.into_inner()).clone()
}

/// Terminate/reap a bridge whose transport failed, then describe its exit
/// status and the tail of stderr. The final stderr drain is bounded to 300ms.
async fn describe_bridge_exit(
    child: &Mutex<Child>,
    process_group: Option<u32>,
    registry_entry: Option<&str>,
    stderr_tail: &BridgeStderrTail,
    stderr_done: &std::sync::atomic::AtomicBool,
) -> String {
    // The transport is unusable once stdout closes or a read/write fails.
    // Terminate and reap the whole browser tree immediately, while the direct
    // child still pins the pgid, instead of leaving cleanup until a later tool
    // call or object drop.
    let status = {
        let mut child = child.lock().await;
        kill_bridge_group_while_unreaped(&child, process_group);
        let _ = child.start_kill();
        child.wait().await.ok()
    };
    if status.is_some() {
        if let Some(id) = registry_entry {
            crate::resources::ResourceRegistry::global()
                .release(id, "page-control bridge transport ended");
        }
    }

    // Give the independently drained stderr stream a short chance to publish
    // its final diagnostic lines after process teardown.
    for _ in 0..30 {
        if stderr_done.load(Ordering::Acquire) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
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

/// Manages the lifecycle of the playwright-bridge.js child process.
struct PlaywrightBridge {
    stdin: Arc<Mutex<tokio::process::ChildStdin>>,
    pending: Arc<Mutex<BridgePending>>,
    /// First fatal cause once the bridge died (EOF, read/write failure);
    /// later commands fail fast with it instead of waiting for a timeout.
    dead: BridgeDeadState,
    stderr_tail: BridgeStderrTail,
    stderr_done: Arc<std::sync::atomic::AtomicBool>,
    next_id: AtomicU64,
    child: Arc<Mutex<Child>>,
    reader_handle: Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// Watches direct-child exit even when a descendant keeps stdout open.
    exit_handle: Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// Drains the bridge's stderr concurrently so bursts of Chromium output
    /// cannot fill the OS pipe buffer and stall the child process.
    stderr_handle: Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// Process-group id of the bridge, captured at spawn. On unix the bridge
    /// is spawned with `process_group(0)`, making it the leader of its own
    /// process group, so the pgid equals the bridge pid and the group covers
    /// the Chromium children it spawns. It is used only while [`Child::id`]
    /// still confirms the unreaped leader owns that numeric identity.
    pgid: Option<u32>,
    /// Process-group / Windows Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`)
    /// guard ensuring Node + Chromium descendants die together on shutdown or drop.
    pg_guard: std::sync::Mutex<crate::tools::process_guard::ProcessGroupGuard>,
    /// Resource-registry entry: the bridge is session infrastructure (open
    /// pages persist across tasks), recorded as a kept, session-owned browser.
    registry_entry: Option<String>,
    /// Connection-time SSRF enforcement for browser navigations, redirects,
    /// subresources, evaluated fetches and WebSocket CONNECT requests.
    proxy: Option<GuardedProxy>,
    /// Verified `(dev, ino)` / file-index identities for `file://` URLs loaded
    /// from a checked Rust descriptor in this session, keyed by normalized URL.
    verified_file_descriptors: std::sync::Mutex<HashMap<String, FileDescriptorIdentity>>,
    /// Normalized `file://` URL currently loaded in the active tab, if any.
    current_file_url: std::sync::Mutex<Option<String>>,
}

impl PlaywrightBridge {
    /// Build a sanitized `npm`/`npx` command for the Playwright bridge
    /// install: the installer runs against project-controlled package
    /// metadata and downloads dependencies, so it must not inherit host
    /// credentials (see `safety::process_env`). No package install here is
    /// credential-mediated, so nothing is preserved.
    fn bridge_installer_command(program: &str, dir: &std::path::Path) -> Command {
        let bin = if cfg!(windows) && matches!(program, "npm" | "npx" | "yarn") {
            format!("{program}.cmd")
        } else {
            program.to_string()
        };
        let mut cmd = Command::new(bin);
        crate::safety::process_env::sanitize_command_env(&mut cmd);
        crate::tools::apply_offline_child_env(&mut cmd);
        cmd.current_dir(dir);
        cmd
    }

    /// Spawn the playwright-bridge.js process.
    async fn spawn() -> Result<Self> {
        let bridge_script = Self::find_bridge_script()?;
        Self::ensure_bridge_dependencies(&bridge_script).await?;
        let allow_private = !crate::boot::offline_fallback::is_process_offline_mode()
            && std::env::var("SELFWARE_ALLOW_PRIVATE_NETWORK").unwrap_or_default() == "1";
        let proxy = GuardedProxy::start(allow_private, None).await?;
        Self::spawn_with_script_and_proxy(&bridge_script, &[], Some(proxy)).await
    }

    /// Testable core: spawn the bridge with an explicit script and optional
    /// extra argv. Skips script discovery and the `npm install` dependency
    /// bootstrap — tests point this at a stub script so no real browser or
    /// package install is ever touched.
    async fn spawn_with_script(
        bridge_script: &std::path::Path,
        extra_args: &[&str],
    ) -> Result<Self> {
        Self::spawn_with_script_and_proxy(bridge_script, extra_args, None).await
    }

    async fn spawn_with_script_and_proxy(
        bridge_script: &std::path::Path,
        extra_args: &[&str],
        proxy: Option<GuardedProxy>,
    ) -> Result<Self> {
        let mut args: Vec<&str> = Vec::with_capacity(extra_args.len() + 1);
        let script = bridge_script.to_string_lossy();
        args.push(&script);
        args.extend_from_slice(extra_args);
        Self::spawn_program_with_proxy("node", &args, proxy).await
    }

    /// Spawn `program args...` as the bridge process. Production always runs
    /// `node <bridge script>`; tests substitute `sh -c ...` stubs to exercise
    /// the transport (exit, broken pipe) without Node or a browser.
    async fn spawn_program(program: &str, args: &[&str]) -> Result<Self> {
        Self::spawn_program_with_proxy(program, args, None).await
    }

    async fn spawn_program_with_proxy(
        program: &str,
        args: &[&str],
        proxy: Option<GuardedProxy>,
    ) -> Result<Self> {
        Self::spawn_program_with_proxy_and_registry(
            program,
            args,
            proxy,
            crate::resources::ResourceRegistry::global(),
        )
        .await
    }

    async fn spawn_program_with_proxy_and_registry(
        program: &str,
        args: &[&str],
        proxy: Option<GuardedProxy>,
        registry: &crate::resources::ResourceRegistry,
    ) -> Result<Self> {
        let (safe_prog, safe_args) = format_redacted_bridge_spawn(program, args);
        info!("Spawning playwright-bridge: {} {:?}", safe_prog, safe_args);

        let mut cmd = Command::new(program);
        cmd.args(args);
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        // Clear the inherited environment first; the bridge loads and executes
        // page content, so it must not carry the agent's secrets. The specific
        // SELFWARE_* vars the bridge needs are re-added explicitly below.
        crate::safety::process_env::sanitize_command_env(&mut cmd);
        crate::tools::apply_offline_child_env(&mut cmd);

        // Run the bridge in its own process group so teardown can kill the
        // ENTIRE tree (Node + the Chromium children it spawns), not just the
        // direct Node process — `child.start_kill()`/`kill()` only signal
        // Node, and an orphaned Chromium keeps running after the bridge is
        // gone (2026-09-21 review: killing Node left Chromium reparented to
        // PID 1, running forever).
        #[cfg(unix)]
        cmd.process_group(0);

        // Forward the private-network env var (suppressed under `--offline`).
        if !crate::boot::offline_fallback::is_process_offline_mode() {
            if let Ok(val) = std::env::var("SELFWARE_ALLOW_PRIVATE_NETWORK") {
                cmd.env("SELFWARE_ALLOW_PRIVATE_NETWORK", val);
            }
        }
        if let Ok(val) = std::env::var("SELFWARE_PLAYWRIGHT_NODE_PATH") {
            let merged = match std::env::var("NODE_PATH") {
                Ok(existing) if !existing.is_empty() => format!("{}:{}", val, existing),
                _ => val,
            };
            cmd.env("NODE_PATH", merged);
        }
        for key in [
            "SELFWARE_PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH",
            "SELFWARE_CHROME_EXECUTABLE_PATH",
        ] {
            if let Ok(val) = std::env::var(key) {
                cmd.env(key, val);
            }
        }
        // The agent's workspace root (not the process cwd: entering a git
        // worktree moves only the agent's root).
        cmd.env(
            "SELFWARE_WORKSPACE_ROOT",
            crate::tools::workspace_root::current_path(),
        );
        if let Some(proxy) = proxy.as_ref() {
            cmd.env("SELFWARE_BROWSER_PROXY", proxy.url());
        }

        let mut child = cmd.spawn().with_context(|| {
            format!("Failed to spawn playwright-bridge: {safe_prog} {safe_args:?}")
        })?;
        let mut pg_guard =
            match crate::tools::process_guard::ProcessGroupGuard::try_from_tokio_child(&mut child) {
                Ok(guard) => guard,
                Err(err) => {
                    let _ = child.kill().await;
                    let _ =
                        tokio::time::timeout(std::time::Duration::from_secs(1), child.wait()).await;
                    return Err(anyhow::Error::new(err))
                        .context("Failed to establish process containment for playwright-bridge");
                }
            };

        // Capture the process-group id at spawn. The bridge child runs in its
        // own process group (see `process_group(0)` above), so the pgid equals
        // the child's pid. `start_kill`/`kill` signal only Node, so cleanup uses
        // this pgid to reach Chromium too, but only while the live Child handle
        // still proves that the unreaped leader owns the same numeric id.
        let pgid = cfg!(unix).then(|| child.id()).flatten();
        let registry_entry = match child.id() {
            Some(pid) => {
                use crate::resources::{NewResource, ResourceHandle, ResourceKind};
                match registry.register_owned(
                    NewResource::new(
                        ResourceKind::Browser,
                        ResourceHandle::Process {
                            pid,
                            pgid: cfg!(unix).then_some(pid),
                            start_time: crate::resources::driver::process_start_time(pid),
                            managed_id: None,
                        },
                        "playwright bridge (page_control)",
                    )
                    .keep(true),
                    crate::resources::context::session_owner_of(&registry.session().id),
                    None,
                ) {
                    Ok(id) => Some(id),
                    Err(err) => {
                        // Never leave an untracked Playwright bridge / Chromium
                        // process group running: tear down its process group and
                        // reap the child before propagating the error.
                        pg_guard.kill();
                        kill_bridge_group_while_unreaped(&child, pgid);
                        let _ = child.start_kill();
                        let _ = child.wait().await;
                        return Err(err).context("Failed to persist playwright bridge resource");
                    }
                }
            }
            None => None,
        };

        let stdin = child
            .stdin
            .take()
            .context("Failed to capture playwright-bridge stdin")?;
        let stdout = child
            .stdout
            .take()
            .context("Failed to capture playwright-bridge stdout")?;
        let stderr = child
            .stderr
            .take()
            .context("Failed to capture playwright-bridge stderr")?;

        let pending: Arc<Mutex<BridgePending>> = Arc::new(Mutex::new(HashMap::new()));
        let pending_clone = Arc::clone(&pending);
        let dead: BridgeDeadState = Arc::new(std::sync::Mutex::new(None));
        let stderr_tail: BridgeStderrTail = Arc::new(std::sync::Mutex::new(Default::default()));
        let stderr_done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stdout_done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stdout_notify = Arc::new(tokio::sync::Notify::new());
        let child = Arc::new(Mutex::new(child));

        let reader_dead = Arc::clone(&dead);
        let reader_child = Arc::clone(&child);
        let reader_tail = Arc::clone(&stderr_tail);
        let reader_stderr_done = Arc::clone(&stderr_done);
        let reader_stdout_done = Arc::clone(&stdout_done);
        let reader_stdout_notify = Arc::clone(&stdout_notify);
        let reader_registry_entry = registry_entry.clone();

        // Background reader task — reads NDJSON responses from stdout. On EOF
        // or a read error the bridge is marked dead and every pending command
        // fails immediately with the cause (exit status + stderr tail),
        // instead of each one waiting out its timeout.
        let reader_handle = tokio::spawn(async move {
            let reader = BufReader::new(stdout);
            let mut lines = reader.lines();

            loop {
                let line = match lines.next_line().await {
                    Ok(Some(line)) => line,
                    Ok(None) => {
                        let detail = describe_bridge_exit(
                            &reader_child,
                            pgid,
                            reader_registry_entry.as_deref(),
                            &reader_tail,
                            &reader_stderr_done,
                        )
                        .await;
                        warn!("Playwright bridge closed its output{}", detail);
                        mark_bridge_dead(
                            &pending_clone,
                            &reader_dead,
                            BridgeTransportError::Exited { detail },
                        )
                        .await;
                        break;
                    }
                    Err(e) => {
                        let safe_err =
                            crate::api::usage::redact_and_bound_preview(&e.to_string(), 300);
                        warn!("Playwright bridge stdout read error: {}", safe_err);
                        mark_bridge_dead(
                            &pending_clone,
                            &reader_dead,
                            BridgeTransportError::ReadFailed { message: safe_err },
                        )
                        .await;
                        let _ = describe_bridge_exit(
                            &reader_child,
                            pgid,
                            reader_registry_entry.as_deref(),
                            &reader_tail,
                            &reader_stderr_done,
                        )
                        .await;
                        break;
                    }
                };
                let line = line.trim().to_string();
                if line.is_empty() {
                    continue;
                }

                match serde_json::from_str::<BridgeResponse>(&line) {
                    Ok(response) => {
                        if let Some(id) = response.id {
                            let mut pending = pending_clone.lock().await;
                            if let Some(tx) = pending.remove(&id) {
                                let _ = tx.send(response);
                            } else {
                                debug!(
                                    "Received bridge response for unknown ID {}: {:?}",
                                    id, response
                                );
                            }
                        } else {
                            debug!("Bridge notification (no id): {:?}", response);
                        }
                    }
                    Err(_e) => {
                        debug!(
                            "Non-JSON line from playwright-bridge: {}",
                            crate::api::usage::redact_and_bound_preview(&line, 240)
                        );
                    }
                }
            }

            reader_stdout_done.store(true, std::sync::atomic::Ordering::Release);
            reader_stdout_notify.notify_waiters();
            debug!("Playwright-bridge stdout reader exited");
        });

        // A descendant can inherit stdout and keep it open after Node exits,
        // so EOF alone is not a reliable lifecycle signal. Observe the direct
        // child independently; WNOWAIT pins its pgid until group teardown.
        // Give `reader_handle` a bounded EOF-drain window first so responses
        // written immediately before child exit are delivered before `pending`
        // is cleared.
        let exit_child = Arc::clone(&child);
        let exit_pending = Arc::clone(&pending);
        let exit_dead = Arc::clone(&dead);
        let exit_tail = Arc::clone(&stderr_tail);
        let exit_stderr_done = Arc::clone(&stderr_done);
        let exit_stdout_done = Arc::clone(&stdout_done);
        let exit_stdout_notify = Arc::clone(&stdout_notify);
        let exit_registry_entry = registry_entry.clone();
        let exit_handle = tokio::spawn(async move {
            crate::tools::process_guard::wait_for_locked_child_exit(&exit_child).await;
            let notified = exit_stdout_notify.notified();
            tokio::pin!(notified);
            if !exit_stdout_done.load(std::sync::atomic::Ordering::Acquire) {
                let _ = tokio::time::timeout(std::time::Duration::from_millis(300), notified).await;
            }
            if exit_stdout_done.load(std::sync::atomic::Ordering::Acquire) {
                return;
            }
            let detail = describe_bridge_exit(
                &exit_child,
                pgid,
                exit_registry_entry.as_deref(),
                &exit_tail,
                &exit_stderr_done,
            )
            .await;
            mark_bridge_dead(
                &exit_pending,
                &exit_dead,
                BridgeTransportError::Exited { detail },
            )
            .await;
        });

        // Background stderr drain task. The bridge's stderr pipe was never
        // read, so a >64KB burst of Chromium logging filled the pipe and
        // blocked Node's write(2) — the parent stalled waiting for NDJSON
        // that never arrived (2026-09-21 review). The pipe is drained
        // concurrently now; only the first [`MAX_BRIDGE_STDERR_LINES`] lines
        // are retained (for diagnostics), everything beyond the cap is still
        // consumed, never buffered.
        let drain_tail = Arc::clone(&stderr_tail);
        let drain_done = Arc::clone(&stderr_done);
        let stderr_handle = tokio::spawn(async move {
            let reader = BufReader::new(stderr);
            let mut lines = reader.lines();
            let mut retained = 0usize;
            while let Ok(Some(line)) = lines.next_line().await {
                let sanitized_opt = {
                    let mut tail = drain_tail.lock().unwrap_or_else(|p| p.into_inner());
                    push_redacted_bridge_stderr_tail(&mut tail, &line)
                };
                if let Some(sanitized) =
                    sanitized_opt.filter(|_| retained < MAX_BRIDGE_STDERR_LINES)
                {
                    retained += 1;
                    warn!("playwright-bridge stderr: {}", sanitized);
                }
            }
            drain_done.store(true, Ordering::Release);
            debug!("Playwright-bridge stderr reader exited");
        });

        Ok(Self {
            stdin: Arc::new(Mutex::new(stdin)),
            pending,
            dead,
            stderr_tail,
            stderr_done,
            next_id: AtomicU64::new(1),
            child,
            reader_handle: Mutex::new(Some(reader_handle)),
            exit_handle: Mutex::new(Some(exit_handle)),
            stderr_handle: Mutex::new(Some(stderr_handle)),
            pgid,
            pg_guard: std::sync::Mutex::new(pg_guard),
            registry_entry,
            proxy,
            verified_file_descriptors: std::sync::Mutex::new(HashMap::new()),
            current_file_url: std::sync::Mutex::new(None),
        })
    }

    fn record_verified_file_descriptor(
        &self,
        normalized_url: &str,
        identity: FileDescriptorIdentity,
    ) {
        self.verified_file_descriptors
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(normalized_url.to_string(), identity);
        *self
            .current_file_url
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(normalized_url.to_string());
    }

    fn verified_file_identity(&self, normalized_url: &str) -> Option<FileDescriptorIdentity> {
        self.verified_file_descriptors
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(normalized_url)
            .copied()
    }

    fn active_file_url(&self) -> Option<String> {
        self.current_file_url
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    fn set_active_file_url(&self, normalized_url: Option<String>) {
        *self
            .current_file_url
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = normalized_url;
    }

    fn invalidate_file_url(&self, normalized_url: &str) {
        self.verified_file_descriptors
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(normalized_url);
        let mut cur = self
            .current_file_url
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if cur.as_deref() == Some(normalized_url) {
            *cur = None;
        }
    }

    /// Send a command to the bridge and wait for a response.
    async fn send(&self, mut command: Value, timeout_ms: u64) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        command
            .as_object_mut()
            .ok_or_else(|| anyhow::anyhow!("Command must be a JSON object"))?
            .insert("id".to_string(), json!(id));

        let mut bytes = serde_json::to_vec(&command)?;
        bytes.push(b'\n');

        // Register pending response channel before sending. The dead check
        // shares the pending lock with the reader's drain, so a command can
        // never register after the bridge died and then wait out its timeout.
        let (tx, rx) = oneshot::channel();
        {
            let mut pending = self.pending.lock().await;
            if let Some(cause) = self.dead_cause() {
                return Err(anyhow::Error::new(cause));
            }
            pending.insert(id, tx);
        }

        // Send command; on any write failure, drop the now-orphaned pending
        // entry so the map doesn't leak one slot per failed request, and mark
        // the bridge dead (a broken pipe means it is gone).
        {
            let mut stdin = self.stdin.lock().await;
            let written = match stdin.write_all(&bytes).await {
                Ok(()) => stdin.flush().await,
                Err(e) => Err(e),
            };
            drop(stdin);
            if let Err(e) = written {
                self.pending.lock().await.remove(&id);
                return Err(anyhow::Error::new(self.write_failed(e).await));
            }
        }

        debug!(
            "Sent bridge command id={}: {}",
            id,
            crate::api::usage::redact_and_bound_preview(
                &crate::api::usage::redact_json_value_secrets(&command).to_string(),
                300
            )
        );

        // Wait for response with timeout
        let timeout_dur = std::time::Duration::from_millis(timeout_ms + 5000);
        let response = match tokio::time::timeout(timeout_dur, rx).await {
            Ok(Ok(resp)) => resp,
            Ok(Err(_)) => {
                // Sender dropped without replying: the reader marked the
                // bridge dead. Report the recorded cause.
                self.pending.lock().await.remove(&id);
                let cause = self
                    .dead_cause()
                    .unwrap_or_else(|| BridgeTransportError::Exited {
                        detail: String::new(),
                    });
                return Err(anyhow::Error::new(cause));
            }
            Err(_) => {
                // Timed out: drop the pending entry so it doesn't leak a slot.
                self.pending.lock().await.remove(&id);
                return Err(anyhow::Error::new(BridgeTransportError::TimedOut {
                    timeout_ms,
                }));
            }
        };

        if !response.success {
            let error_msg = response
                .error
                .unwrap_or_else(|| "Unknown bridge error".to_string());
            bail!(
                "Playwright-bridge error: {}",
                crate::api::usage::redact_and_bound_preview(&error_msg, 500)
            );
        }

        Ok(response.result.unwrap_or(json!(null)))
    }

    fn allow_local_url(&self, url: &url::Url) {
        if let Some(proxy) = self.proxy.as_ref() {
            proxy.allow_local_url(url);
        }
    }

    /// The recorded fatal cause, if the bridge is dead.
    fn dead_cause(&self) -> Option<BridgeTransportError> {
        bridge_dead_cause(&self.dead)
    }

    /// Classify a stdin write failure, mark the bridge dead, and return the
    /// recorded cause. A broken-pipe cause is recorded before group teardown
    /// can make the stdout reader observe a synthetic SIGKILL exit.
    async fn write_failed(&self, err: std::io::Error) -> BridgeTransportError {
        if err.kind() == std::io::ErrorKind::BrokenPipe {
            // Record the observed write failure before diagnostics kill the
            // bridge group. That kill closes stdout and wakes the reader; if
            // the reader won the race it would overwrite the more precise
            // BrokenPipe cause with an artificial SIGKILL exit.
            let provisional = BridgeTransportError::BrokenPipe {
                detail: String::new(),
            };
            mark_bridge_dead(&self.pending, &self.dead, provisional.clone()).await;
            let detail = describe_bridge_exit(
                &self.child,
                self.pgid,
                self.registry_entry.as_deref(),
                &self.stderr_tail,
                &self.stderr_done,
            )
            .await;
            let completed = BridgeTransportError::BrokenPipe { detail };
            let mut slot = self.dead.lock().unwrap_or_else(|p| p.into_inner());
            if matches!(slot.as_ref(), Some(BridgeTransportError::BrokenPipe { .. })) {
                *slot = Some(completed.clone());
            }
            return slot.clone().unwrap_or(completed);
        }

        let cause = BridgeTransportError::WriteFailed {
            message: crate::api::usage::redact_and_bound_preview(&err.to_string(), 300),
        };
        mark_bridge_dead(&self.pending, &self.dead, cause.clone()).await;
        let _ = describe_bridge_exit(
            &self.child,
            self.pgid,
            self.registry_entry.as_deref(),
            &self.stderr_tail,
            &self.stderr_done,
        )
        .await;
        self.dead_cause().unwrap_or(cause)
    }

    /// Shut down the bridge process gracefully.
    async fn shutdown(&self) -> Result<()> {
        info!("Shutting down playwright-bridge");

        // Send shutdown command (a dead bridge cannot answer — skip it).
        if self.dead_cause().is_none() {
            let _ = self.send(json!({"action": "shutdown"}), 5000).await;

            // Give it a moment, then force kill the whole process group (Node +
            // Chromium children — `child.kill()` alone would orphan the latter).
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        }

        let mut child = self.child.lock().await;
        kill_bridge_group_while_unreaped(&child, self.pgid);
        self.pg_guard
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .kill();
        let _ = child.kill().await;
        if child.wait().await.is_ok() {
            if let Some(id) = &self.registry_entry {
                // Reaped: confirmed gone.
                crate::resources::ResourceRegistry::global()
                    .release(id, "page-control bridge reaped");
            }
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
        let mut handle = self.stderr_handle.lock().await;
        if let Some(h) = handle.take() {
            h.abort();
        }

        Ok(())
    }

    /// Resolve the Playwright bridge script to run with Node.
    ///
    /// SECURITY: the bridge compiled into the binary (`EMBEDDED_BRIDGE_JS`,
    /// extracted to the user-owned `~/.selfware/bridge/`) is the ONLY production
    /// source. Previously this scanned `./scripts/playwright-bridge.js` (the
    /// current directory) and exe-relative dirs first, so an untrusted checkout
    /// could drop a malicious `scripts/playwright-bridge.js` and have it executed
    /// with Node on an ordinary — or Auto/YOLO auto-approved — browser action:
    /// arbitrary code execution from repository contents.
    ///
    /// A developer may point at a local bridge ONLY via the explicit
    /// `SELFWARE_PLAYWRIGHT_BRIDGE` environment variable (an operator decision,
    /// never repository-controlled). No directory is auto-discovered.
    fn find_bridge_script() -> Result<PathBuf> {
        if let Ok(override_path) = std::env::var("SELFWARE_PLAYWRIGHT_BRIDGE") {
            let p = PathBuf::from(override_path);
            if p.is_file() {
                return Ok(p);
            }
            bail!(
                "SELFWARE_PLAYWRIGHT_BRIDGE is set but is not a readable file: {}",
                p.display()
            );
        }
        // Default and only production path: the embedded bridge.
        Self::extract_embedded_bridge()
    }

    /// Extract the embedded bridge to `~/.selfware/bridge/` and return its path.
    fn extract_embedded_bridge() -> Result<PathBuf> {
        let dir = dirs::home_dir()
            .context("cannot resolve home directory for the Playwright bridge")?
            .join(".selfware")
            .join("bridge");
        Self::extract_embedded_bridge_to(&dir)
    }

    /// Testable core: write the embedded bridge (and a package.json declaring the
    /// playwright dependency) into `dir`, returning the script path. Rewrites the
    /// script only when missing or stale so upgrades re-extract.
    fn extract_embedded_bridge_to(dir: &std::path::Path) -> Result<PathBuf> {
        std::fs::create_dir_all(dir)
            .with_context(|| format!("creating bridge dir {}", dir.display()))?;
        let script = dir.join("playwright-bridge.js");
        let needs_write = match crate::tools::file::read_to_string_capped(
            &script,
            crate::tools::file::MAX_SOURCE_READ_SIZE,
        ) {
            Ok(existing) => existing != EMBEDDED_BRIDGE_JS,
            Err(_) => true,
        };
        if needs_write {
            crate::session::checkpoint::write_bytes_atomically(
                &script,
                EMBEDDED_BRIDGE_JS.as_bytes(),
                0o600,
            )
            .with_context(|| format!("writing bridge to {}", script.display()))?;
        }
        // Drop a pinned package.json (never unpinned `"*"` — `A-P1-3`).
        let pkg = dir.join("package.json");
        let pkg_json = pinned_bridge_package_json();
        let needs_pkg_write = match std::fs::read_to_string(&pkg) {
            Ok(existing) => existing.contains("\"*\""),
            Err(_) => true,
        };
        if needs_pkg_write {
            let _ = crate::session::checkpoint::write_bytes_atomically(
                &pkg,
                pkg_json.as_bytes(),
                0o600,
            );
        }
        Ok(script)
    }

    /// Ensure the extracted bridge's Node dependencies (Playwright) are present (`P2 #1`, `A-P1-3`).
    ///
    /// - Succeeds immediately with zero network activity when `SELFWARE_PLAYWRIGHT_NODE_PATH`
    ///   points to an existing directory or `node_modules/playwright` is already present.
    /// - Under `--offline` / `SELFWARE_OFFLINE=1` (`is_process_offline_mode()`), fails closed
    ///   immediately with a typed [`crate::boot::offline_fallback::OfflineEgressBlockedError`]
    ///   before spawning `npm` or `npx`.
    /// - When online and Playwright is missing, refuses unprompted automatic installation unless
    ///   the operator explicitly opted in via `SELFWARE_ALLOW_PLAYWRIGHT_INSTALL=1`, in which
    ///   case pinned `playwright` + Chromium are installed asynchronously via
    ///   `run_command_bounded`.
    async fn ensure_bridge_dependencies(bridge_script: &std::path::Path) -> Result<()> {
        if let Some(node_path_os) =
            std::env::var_os("SELFWARE_PLAYWRIGHT_NODE_PATH").filter(|v| !v.is_empty())
        {
            if Path::new(&node_path_os).exists() {
                return Ok(());
            }
        }
        let dir = bridge_script
            .parent()
            .unwrap_or_else(|| std::path::Path::new("."));
        if dir.join("node_modules").join("playwright").exists() {
            return Ok(());
        }

        if crate::boot::offline_fallback::is_process_offline_mode() {
            return Err(anyhow::Error::new(
                crate::boot::offline_fallback::OfflineEgressBlockedError::new(
                    "page_control.ensure_bridge_dependencies",
                    format!("npm install playwright@{PINNED_PLAYWRIGHT_VERSION}"),
                    format!(
                        "Playwright bridge dependencies are missing in `{}` and automatic `npm`/`npx` downloads are forbidden in `--offline` mode; pre-install Playwright locally or point `SELFWARE_PLAYWRIGHT_NODE_PATH` to an existing local `node_modules` directory",
                        dir.display()
                    ),
                ),
            ));
        }

        if !playwright_auto_install_opted_in() {
            bail!(
                "Playwright bridge dependencies are not installed in `{}`. Refusing unprompted \
                 automatic `npm install`. Pre-install `playwright@{PINNED_PLAYWRIGHT_VERSION}` \
                 and set `SELFWARE_PLAYWRIGHT_NODE_PATH=/path/to/node_modules`, or explicitly opt \
                 in with `SELFWARE_ALLOW_PLAYWRIGHT_INSTALL=1`.",
                dir.display()
            );
        }

        let pkg = dir.join("package.json");
        let pkg_json = pinned_bridge_package_json();
        crate::session::checkpoint::write_bytes_atomically(&pkg, pkg_json.as_bytes(), 0o600)
            .with_context(|| {
                format!(
                    "writing pinned Playwright package.json in {}",
                    dir.display()
                )
            })?;

        eprintln!(
            "Installing pinned Playwright bridge dependency (playwright@{PINNED_PLAYWRIGHT_VERSION}) in {}...",
            dir.display()
        );
        let mut npm_cmd = Self::bridge_installer_command("npm", dir);
        npm_cmd.args(["install", "--no-audit", "--no-fund"]);
        let npm_out = crate::tools::process_guard::run_command_bounded(
            npm_cmd,
            PLAYWRIGHT_INSTALL_TIMEOUT,
            MAX_PLAYWRIGHT_INSTALL_OUTPUT_BYTES,
        )
        .await
        .map_err(|e| {
            anyhow::anyhow!(
                "running bounded `npm install` for the Playwright bridge in {}: {e}",
                dir.display()
            )
        })?;
        if !npm_out.status.success() {
            bail!(
                "`npm install` failed in {} — install Node.js + npm, or set \
                 SELFWARE_PLAYWRIGHT_NODE_PATH to an existing Playwright install",
                dir.display()
            );
        }

        let mut npx_cmd = Self::bridge_installer_command("npx", dir);
        npx_cmd.args(["--no-install", "playwright", "install", "chromium"]);
        let npx_out = crate::tools::process_guard::run_command_bounded(
            npx_cmd,
            PLAYWRIGHT_INSTALL_TIMEOUT,
            MAX_PLAYWRIGHT_INSTALL_OUTPUT_BYTES,
        )
        .await
        .map_err(|e| {
            anyhow::anyhow!(
                "running bounded `npx playwright install chromium` in {}: {e}",
                dir.display()
            )
        })?;
        if !npx_out.status.success() {
            bail!(
                "`npx playwright install chromium` failed in {} — pre-install Chromium or set \
                 SELFWARE_PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH",
                dir.display()
            );
        }
        Ok(())
    }
}

impl Drop for PlaywrightBridge {
    fn drop(&mut self) {
        // Owned teardown: if the bridge is dropped without an explicit async
        // shutdown() (e.g. an error path), still reap the browser child process
        // and its reader tasks so they cannot leak. Best-effort, synchronous —
        // no await, so use try_lock + start_kill (SIGKILL). The process GROUP
        // is killed first so the Chromium children spawn-killed alongside the
        // Node process instead of being orphaned to PID 1 (the 2026-09-21
        // finding that `start_kill()` alone only signals Node).
        if let Ok(mut child) = self.child.try_lock() {
            kill_bridge_group_while_unreaped(&child, self.pgid);
            let _ = child.start_kill();
        }
        self.pg_guard
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .kill();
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
        if let Ok(mut handle) = self.stderr_handle.try_lock() {
            if let Some(h) = handle.take() {
                h.abort();
            }
        }
    }
}

/// SIGKILL every member of a bridge process group only while its direct child
/// still owns the matching pid. Once the child is reaped, the numeric pgid may
/// be recycled and must never be signalled from retained state.
fn kill_bridge_group_while_unreaped(child: &Child, process_group: Option<u32>) {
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

// ============================================================================
// URL Safety Validation (Rust-side pre-check)
// ============================================================================

/// Validate a URL for safety before sending it to the bridge.
/// Allows workspace-local file:// URLs and localhost, while still blocking
/// arbitrary private-network targets unless explicitly overridden.
fn validate_url(url: &str) -> Result<()> {
    let allow_private = !crate::boot::offline_fallback::is_process_offline_mode()
        && std::env::var("SELFWARE_ALLOW_PRIVATE_NETWORK").unwrap_or_default() == "1";
    validate_url_with_allow_private(url, allow_private)
}

fn validate_url_with_allow_private(url: &str, allow_private: bool) -> Result<()> {
    let _ = validate_and_resolve_url_with_allow_private(url, allow_private)?;
    Ok(())
}

fn validate_and_resolve_url_with_allow_private(
    url: &str,
    allow_private: bool,
) -> Result<Vec<IpAddr>> {
    validate_url_with_resolver(url, allow_private, |host, port| {
        (host, port)
            .to_socket_addrs()
            .map(|iter| iter.collect::<Vec<_>>())
    })
}

fn validate_url_with_resolver<F>(url: &str, allow_private: bool, resolve: F) -> Result<Vec<IpAddr>>
where
    F: FnOnce(&str, u16) -> std::io::Result<Vec<std::net::SocketAddr>>,
{
    let parsed = url::Url::parse(url).context("Invalid URL")?;

    if parsed.scheme() == "file" {
        validate_file_url(&parsed)?;
        return Ok(Vec::new());
    }

    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        bail!(
            "Only http://, https://, and workspace file:// URLs are allowed, got {}://",
            parsed.scheme()
        );
    }

    crate::tools::enforce_offline_loopback_url(url, "page_control")?;
    let allow_private = !crate::boot::offline_fallback::is_process_offline_mode() && allow_private;

    // Delegate http/https validation to the shared net_policy module.
    // The shared function handles localhost detection, private-IP blocking,
    // and the allow_private override.
    net_policy::validate_url_target(&parsed, allow_private)?;

    // Fail-closed DNS resolution check: resolve the hostname eagerly and refuse
    // lookup failure, empty answer sets, or any private/internal IP. In
    // production, `GuardedProxy` (`SELFWARE_BROWSER_PROXY`) also enforces
    // connection-time resolution on every browser request, redirect, and WebSocket.
    let mut allowed_ips = Vec::new();
    if !allow_private {
        if let Some(host) = parsed.host_str() {
            let resolver_host = net_policy::host_for_socket_resolution(host);
            if let Some((ip, has_zone)) = net_policy::parse_host_ip_with_zone(host) {
                if has_zone {
                    bail!("Blocked IPv6 zone-ID literal in URL host: {}", host);
                }
                allowed_ips.push(ip);
            } else if !net_policy::is_private_network_host(host) {
                let port = parsed.port_or_known_default().unwrap_or(80);
                let addrs = resolve(resolver_host, port).map_err(|err| {
                    anyhow::anyhow!(
                        "DNS resolution failed for '{}' (failing closed): {}",
                        host,
                        err
                    )
                })?;
                if addrs.is_empty() {
                    bail!(
                        "DNS resolution returned no addresses for '{}' (failing closed)",
                        host
                    );
                }
                for addr in addrs {
                    if net_policy::is_private_or_internal_ip(&addr.ip()) {
                        bail!(
                            "DNS rebinding blocked: {} resolves to private address {}",
                            host,
                            addr.ip()
                        );
                    }
                    if !allowed_ips.contains(&addr.ip()) {
                        allowed_ips.push(addr.ip());
                    }
                }
            }
        }
    }

    Ok(allowed_ips)
}

fn file_descriptor_identity(file: &std::fs::File) -> Result<FileDescriptorIdentity> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = file
            .metadata()
            .context("Failed to stat file:// descriptor")?;
        Ok(FileDescriptorIdentity {
            dev: meta.dev(),
            ino: meta.ino(),
        })
    }
    #[cfg(windows)]
    {
        use std::mem::MaybeUninit;
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Foundation::HANDLE;
        use windows_sys::Win32::Storage::FileSystem::{
            GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
        };

        let mut info = MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::uninit();
        // SAFETY: `file` owns a live OS handle and `info` points to writable storage.
        let ok = unsafe {
            GetFileInformationByHandle(file.as_raw_handle() as HANDLE, info.as_mut_ptr())
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error())
                .context("GetFileInformationByHandle failed for file:// descriptor");
        }
        // SAFETY: nonzero return initialized `info`.
        let info = unsafe { info.assume_init() };
        let file_index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
        Ok(FileDescriptorIdentity {
            volume_serial: info.dwVolumeSerialNumber,
            file_index,
        })
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = file;
        bail!("file:// descriptor identity verification is unsupported on this platform")
    }
}

fn normalize_file_url_key(parsed: &url::Url) -> String {
    let mut normalized = parsed.clone();
    normalized.set_fragment(None);
    normalized.into()
}

fn infer_file_url_mime(path: &Path, bytes: &[u8]) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("html" | "htm") => return "text/html; charset=utf-8",
        Some("xhtml") => return "application/xhtml+xml; charset=utf-8",
        Some("svg") => return "image/svg+xml",
        Some("xml") => return "application/xml; charset=utf-8",
        Some("json") => return "application/json; charset=utf-8",
        Some("css") => return "text/css; charset=utf-8",
        Some("js" | "mjs" | "cjs") => return "text/javascript; charset=utf-8",
        Some("png") => return "image/png",
        Some("jpg" | "jpeg") => return "image/jpeg",
        Some("gif") => return "image/gif",
        Some("webp") => return "image/webp",
        Some("pdf") => return "application/pdf",
        Some("txt" | "md" | "markdown" | "rs" | "py" | "toml" | "yaml" | "yml" | "csv" | "log") => {
            return "text/plain; charset=utf-8"
        }
        _ => {}
    }

    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return "image/png";
    }
    if bytes.starts_with(b"\xff\xd8\xff") {
        return "image/jpeg";
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return "image/gif";
    }
    if bytes.starts_with(b"%PDF-") {
        return "application/pdf";
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        let trimmed = text.trim_start();
        let lower_prefix: String = trimmed
            .chars()
            .take(32)
            .collect::<String>()
            .to_ascii_lowercase();
        if lower_prefix.starts_with("<?xml") {
            return "application/xml; charset=utf-8";
        }
        if lower_prefix.starts_with("<svg") {
            return "image/svg+xml";
        }
        if lower_prefix.starts_with('<') {
            return "text/html; charset=utf-8";
        }
        return "text/plain; charset=utf-8";
    }
    "application/octet-stream"
}

fn open_validated_file_url_handle(
    parsed: &url::Url,
) -> Result<(std::fs::File, PathBuf, FileDescriptorIdentity)> {
    let path = parsed
        .to_file_path()
        .map_err(|_| anyhow::anyhow!("file:// URL must point to a local absolute path"))?;

    if crate::safety::source_context::path_contains_private_discovery_state(&path) {
        bail!(
            "Blocked file:// URL targeting private discovery directory: {}",
            path.display()
        );
    }

    let workspace_root = crate::tools::workspace_root::current_path()
        .canonicalize()
        .context("Failed to canonicalize current workspace directory")?;

    let handle = crate::safety::source_context::open_broad_discovery_regular(&path)
        .map_err(|e| anyhow::anyhow!("Blocked file:// URL {}: {}", path.display(), e))?;
    let meta = crate::safety::source_context::validate_broad_discovery_file_handle(&handle)
        .map_err(|e| anyhow::anyhow!("Blocked file:// URL {}: {}", path.display(), e))?;
    if meta.is_dir() || !meta.is_file() {
        bail!(
            "Blocked file:// URL targeting directory or non-regular file: {}",
            path.display()
        );
    }

    let real_path =
        crate::safety::path_validator::fd_real_path(&handle, &path).with_context(|| {
            format!(
                "Failed to resolve descriptor real path for {}",
                path.display()
            )
        })?;
    if !real_path.starts_with(&workspace_root) {
        bail!(
            "Blocked file:// URL outside workspace: {}",
            real_path.display()
        );
    }
    if crate::safety::source_context::path_contains_private_discovery_state(&real_path) {
        bail!(
            "Blocked file:// URL resolving into private discovery directory: {}",
            real_path.display()
        );
    }

    let real_str = real_path.to_str().ok_or_else(|| {
        anyhow::anyhow!(
            "Blocked file:// URL targeting non-UTF-8 path: {}",
            real_path.display()
        )
    })?;
    let safety = crate::tools::file::resolve_safety_config(None);
    crate::tools::file::validate_tool_path_for_write(real_str, &safety)?;

    let identity = file_descriptor_identity(&handle)?;
    Ok((handle, real_path, identity))
}

fn read_bytes_from_validated_file_handle(
    mut handle: std::fs::File,
    real_path: &Path,
) -> Result<(&'static str, String)> {
    use base64::Engine as _;
    use std::io::Read as _;

    let size = handle
        .metadata()
        .context("Failed to inspect file:// descriptor size")?
        .len();
    if size > MAX_FILE_URL_BYTES {
        bail!(
            "Blocked file:// URL {}: file size {} exceeds {} byte limit",
            real_path.display(),
            size,
            MAX_FILE_URL_BYTES
        );
    }
    let mut bytes = Vec::with_capacity(usize::try_from(size).unwrap_or(0));
    handle
        .by_ref()
        .take(MAX_FILE_URL_BYTES.saturating_add(1))
        .read_to_end(&mut bytes)
        .with_context(|| format!("Failed to read file:// descriptor {}", real_path.display()))?;
    if (bytes.len() as u64) > MAX_FILE_URL_BYTES {
        bail!(
            "Blocked file:// URL {}: file grew past {} byte limit during read",
            real_path.display(),
            MAX_FILE_URL_BYTES
        );
    }
    crate::safety::source_context::validate_broad_discovery_file_handle(&handle)
        .map_err(|e| anyhow::anyhow!("Blocked file:// URL {}: {}", real_path.display(), e))?;
    let mime = infer_file_url_mime(real_path, &bytes);
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Ok((mime, b64))
}

fn prepare_validated_file_navigation(parsed: &url::Url) -> Result<PreparedFileNavigation> {
    let (handle, real_path, identity) = open_validated_file_url_handle(parsed)?;
    let (mime, body_base64) = read_bytes_from_validated_file_handle(handle, &real_path)?;
    Ok(PreparedFileNavigation {
        normalized_url: normalize_file_url_key(parsed),
        mime: mime.to_string(),
        body_base64,
        identity,
    })
}

fn verify_live_file_url_matches_identity(
    raw_url: &str,
    expected: FileDescriptorIdentity,
) -> Result<(std::fs::File, PathBuf)> {
    let parsed = url::Url::parse(raw_url).context("Invalid file:// URL")?;
    if parsed.scheme() != "file" {
        bail!("Expected file:// URL, got {}", raw_url);
    }
    let (handle, real_path, live_identity) = open_validated_file_url_handle(&parsed)?;
    if live_identity != expected {
        bail!(
            "Blocked file:// URL {}: file descriptor identity changed since goto (inode swap detected)",
            real_path.display()
        );
    }
    Ok((handle, real_path))
}

fn validate_file_url(parsed: &url::Url) -> Result<()> {
    let _ = open_validated_file_url_handle(parsed)?;
    Ok(())
}

fn canonicalize_existing_path(path: &Path) -> Result<PathBuf> {
    if !path.exists() {
        bail!("file:// target does not exist: {}", path.display());
    }

    path.canonicalize()
        .with_context(|| format!("Failed to canonicalize {}", path.display()))
}

// Private-IP checking is now delegated to `net_policy::is_private_or_internal_ip`.

// ============================================================================
// PageController Struct
// ============================================================================

/// A session-based Playwright browser controller.
///
/// Manages a headless Chromium instance via the playwright-bridge.js child
/// process. Supports multiple pages/tabs, navigation, interaction, content
/// extraction, screenshots, PDFs, and JavaScript evaluation.
pub struct PageController {
    bridge: Arc<Mutex<Option<PlaywrightBridge>>>,
}

impl PageController {
    /// Create a new PageController. The browser is lazily spawned on first use.
    pub fn new() -> Self {
        Self {
            bridge: Arc::new(Mutex::new(None)),
        }
    }

    /// Ensure the bridge is running, spawning it if necessary.
    async fn ensure_bridge(&self) -> Result<()> {
        let mut bridge = self.bridge.lock().await;
        if let Some(cause) = bridge.as_ref().and_then(|b| b.dead_cause()) {
            // The previous bridge died (its pending command already failed
            // with the cause); tear it down and start a fresh one.
            warn!("Restarting Playwright bridge after: {cause}");
            if let Some(old) = bridge.take() {
                let _ = old.shutdown().await;
            }
        }
        if bridge.is_none() {
            *bridge = Some(PlaywrightBridge::spawn().await?);
        }
        Ok(())
    }

    /// Send a command to the bridge.
    async fn send_command(&self, command: Value, timeout_ms: u64) -> Result<Value> {
        let allow_private =
            std::env::var("SELFWARE_ALLOW_PRIVATE_NETWORK").unwrap_or_default() == "1";
        self.send_command_with_allow_private_and_file(command, timeout_ms, allow_private, None)
            .await
    }

    async fn send_command_with_prepared_file(
        &self,
        command: Value,
        timeout_ms: u64,
        prepared_file: Option<PreparedFileNavigation>,
    ) -> Result<Value> {
        let allow_private =
            std::env::var("SELFWARE_ALLOW_PRIVATE_NETWORK").unwrap_or_default() == "1";
        self.send_command_with_allow_private_and_file(
            command,
            timeout_ms,
            allow_private,
            prepared_file,
        )
        .await
    }

    async fn enforce_reset_blank_or_terminate(
        bridge_slot: &mut Option<PlaywrightBridge>,
        ws_root_str: &str,
    ) -> Result<()> {
        let reset_result = match bridge_slot.as_ref() {
            Some(bridge) => {
                bridge.set_active_file_url(None);
                bridge
                    .send(
                        json!({
                            "action": "reset_blank",
                            "selfware_workspace_root": ws_root_str,
                        }),
                        5_000,
                    )
                    .await
            }
            None => return Ok(()),
        };
        match reset_result {
            Ok(resp) if resp.get("url").and_then(Value::as_str) == Some("about:blank") => Ok(()),
            Ok(resp) => {
                let actual = resp
                    .get("url")
                    .and_then(Value::as_str)
                    .unwrap_or("<missing>");
                if let Some(poisoned) = bridge_slot.take() {
                    let _ = poisoned.shutdown().await;
                }
                bail!(
                    "reset_blank failed to reach about:blank (remained at '{}'); terminated bridge",
                    crate::api::usage::scrub_endpoint_url(actual)
                )
            }
            Err(reset_err) => {
                if let Some(poisoned) = bridge_slot.take() {
                    let _ = poisoned.shutdown().await;
                }
                Err(reset_err.context("reset_blank failed; terminated poisoned bridge"))
            }
        }
    }

    async fn send_command_with_allow_private(
        &self,
        command: Value,
        timeout_ms: u64,
        allow_private: bool,
    ) -> Result<Value> {
        self.send_command_with_allow_private_and_file(command, timeout_ms, allow_private, None)
            .await
    }

    async fn send_command_with_allow_private_and_file(
        &self,
        mut command: Value,
        timeout_ms: u64,
        allow_private: bool,
        mut prepared_file: Option<PreparedFileNavigation>,
    ) -> Result<Value> {
        let allow_private =
            !crate::boot::offline_fallback::is_process_offline_mode() && allow_private;
        // Pre-check `goto` / `new_tab` URL under `--offline` before launching Node/Playwright.
        if matches!(
            command.get("action").and_then(Value::as_str),
            Some("goto" | "new_tab")
        ) {
            if let Some(raw_url) = command.get("url").and_then(Value::as_str) {
                let parsed = url::Url::parse(raw_url).context("Invalid URL")?;
                if parsed.scheme() != "file" {
                    crate::tools::enforce_offline_loopback_url(raw_url, "page_control")?;
                }
            }
        }
        self.ensure_bridge().await?;
        let mut bridge_guard = self.bridge.lock().await;

        // These fields are bridge-internal and must never be accepted from a
        // model-authored tool call. Derive them only from Rust's validated
        // URL / checked file descriptor and active workspace root.
        let ws_root_str = crate::tools::workspace_root::current_path()
            .to_string_lossy()
            .into_owned();
        if let Some(object) = command.as_object_mut() {
            object.remove("selfware_allowed_local_origin");
            object.remove("selfware_resolved_ips");
            object.remove("file_descriptor_body_base64");
            object.remove("file_descriptor_mime");
            object.remove("file_descriptor_url");
            object.insert(
                "selfware_workspace_root".to_string(),
                Value::String(ws_root_str.clone()),
            );
        }
        let action = command
            .get("action")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let mut explicit_local_origin: Option<String> = None;
        let mut pending_file_nav: Option<PreparedFileNavigation> = None;

        if matches!(action.as_deref(), Some("goto" | "new_tab")) {
            if let Some(object) = command.as_object_mut() {
                object.insert("selfware_allowed_local_origin".to_string(), Value::Null);
            }
            if let Some(raw_url) = command
                .get("url")
                .and_then(Value::as_str)
                .map(str::to_owned)
            {
                let parsed = url::Url::parse(&raw_url).context("Invalid URL")?;
                if parsed.scheme() == "file" {
                    let file_nav = match prepared_file.take() {
                        Some(nav) => nav,
                        None => prepare_validated_file_navigation(&parsed)?,
                    };
                    if let Some(object) = command.as_object_mut() {
                        object.insert(
                            "file_descriptor_url".to_string(),
                            Value::String(file_nav.normalized_url.clone()),
                        );
                        object.insert(
                            "file_descriptor_mime".to_string(),
                            Value::String(file_nav.mime.clone()),
                        );
                        object.insert(
                            "file_descriptor_body_base64".to_string(),
                            Value::String(file_nav.body_base64.clone()),
                        );
                    }
                    pending_file_nav = Some(file_nav);
                } else {
                    let resolved_ips =
                        validate_and_resolve_url_with_allow_private(&raw_url, allow_private)?;
                    if matches!(parsed.scheme(), "http" | "https") {
                        let policy = net_policy::validate_url_target(&parsed, allow_private)?;
                        let origin = if policy.allow_localhost && !policy.allow_private {
                            if let Some(bridge) = bridge_guard.as_ref() {
                                bridge.allow_local_url(&parsed);
                            }
                            Some(parsed.origin().ascii_serialization())
                        } else {
                            None
                        };
                        explicit_local_origin.clone_from(&origin);
                        if let Some(object) = command.as_object_mut() {
                            object.insert(
                                "selfware_allowed_local_origin".to_string(),
                                origin.map_or(Value::Null, Value::String),
                            );
                            object.insert(
                                "selfware_resolved_ips".to_string(),
                                json!(resolved_ips
                                    .iter()
                                    .map(ToString::to_string)
                                    .collect::<Vec<_>>()),
                            );
                        }
                    }
                }
            }
        } else if !matches!(
            action.as_deref(),
            Some("switch_tab" | "close_tab" | "list_tabs" | "shutdown" | "reset_blank")
        ) {
            // While on a `file://` URL, every subsequent action (`html`, `text`,
            // `screenshot`, `pdf`, `evaluate`, interaction, `reload`, etc.) must
            // re-open the path with `open_broad_discovery_regular` and verify its
            // live `(dev, ino)` / file-index identity still matches the descriptor
            // served at `goto` time, failing closed and resetting the tab if swapped.
            let active_file_check = bridge_guard.as_ref().and_then(|b| {
                b.active_file_url()
                    .map(|u| (u.clone(), b.verified_file_identity(&u)))
            });
            if let Some((active_url, expected_opt)) = active_file_check {
                let verify_res = match expected_opt {
                    Some(expected_id) => {
                        verify_live_file_url_matches_identity(&active_url, expected_id)
                    }
                    None => Err(anyhow::anyhow!(
                        "Blocked page_control action on unverified file:// session URL '{}'",
                        active_url
                    )),
                };
                match verify_res {
                    Ok((handle, real_path)) => {
                        if action.as_deref() == Some("reload") {
                            let (mime, body_base64) =
                                read_bytes_from_validated_file_handle(handle, &real_path)?;
                            if let Some(object) = command.as_object_mut() {
                                object.insert(
                                    "file_descriptor_url".to_string(),
                                    Value::String(active_url.clone()),
                                );
                                object.insert(
                                    "file_descriptor_mime".to_string(),
                                    Value::String(mime.to_string()),
                                );
                                object.insert(
                                    "file_descriptor_body_base64".to_string(),
                                    Value::String(body_base64),
                                );
                            }
                        }
                    }
                    Err(err) => {
                        if let Some(bridge) = bridge_guard.as_ref() {
                            bridge.invalidate_file_url(&active_url);
                        }
                        if let Err(reset_err) =
                            Self::enforce_reset_blank_or_terminate(&mut bridge_guard, &ws_root_str)
                                .await
                        {
                            return Err(anyhow::anyhow!(
                                "{err:#}; reset_blank also failed: {reset_err:#}"
                            ));
                        }
                        return Err(err);
                    }
                }
            }
        }

        let send_outcome = {
            let bridge = bridge_guard
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("Bridge not initialized"))?;
            bridge.send(command, timeout_ms).await
        };
        let response = match send_outcome {
            Ok(resp) => resp,
            Err(send_err) => {
                if !matches!(action.as_deref(), Some("shutdown" | "reset_blank")) {
                    if send_err.downcast_ref::<BridgeTransportError>().is_some() {
                        if let Some(poisoned) = bridge_guard.take() {
                            let _ = poisoned.shutdown().await;
                        }
                    } else if let Err(reset_err) =
                        Self::enforce_reset_blank_or_terminate(&mut bridge_guard, &ws_root_str)
                            .await
                    {
                        return Err(anyhow::anyhow!(
                            "{send_err:#}; error-recovery reset_blank also failed: {reset_err:#}"
                        ));
                    }
                }
                return Err(send_err);
            }
        };
        if matches!(action.as_deref(), Some("shutdown" | "reset_blank")) {
            if let Some(bridge) = bridge_guard.as_ref() {
                bridge.set_active_file_url(None);
            }
        } else if let Some(final_url) = response.get("url").and_then(Value::as_str) {
            if matches!(final_url, "" | "about:blank" | "about:srcdoc") {
                if let Some(bridge) = bridge_guard.as_ref() {
                    bridge.set_active_file_url(None);
                }
            } else {
                let parsed_final = url::Url::parse(final_url);
                if let Ok(ref pf) = parsed_final {
                    if pf.scheme() == "file" {
                        let norm_final = normalize_file_url_key(pf);
                        if let Some(ref nav) = pending_file_nav {
                            if nav.normalized_url == norm_final {
                                if let Some(bridge) = bridge_guard.as_ref() {
                                    bridge
                                        .record_verified_file_descriptor(&norm_final, nav.identity);
                                }
                            }
                        }
                        let expected_id = bridge_guard
                            .as_ref()
                            .and_then(|b| b.verified_file_identity(&norm_final));
                        let post_file_check = match expected_id {
                            Some(id) => {
                                verify_live_file_url_matches_identity(final_url, id).map(|_| ())
                            }
                            None => {
                                validate_url_with_allow_private(final_url, allow_private).and_then(
                                    |()| {
                                        bail!(
                                            "file:// URL '{}' was not loaded from a verified Rust descriptor",
                                            final_url
                                        )
                                    },
                                )
                            }
                        };
                        if let Err(err) = post_file_check {
                            if let Some(bridge) = bridge_guard.as_ref() {
                                bridge.invalidate_file_url(&norm_final);
                            }
                            if let Err(reset_err) = Self::enforce_reset_blank_or_terminate(
                                &mut bridge_guard,
                                &ws_root_str,
                            )
                            .await
                            {
                                return Err(anyhow::anyhow!(
                                    "Post-action URL '{}' violated network/file policy ({:#}); reset_blank also failed: {:#}",
                                    final_url,
                                    err,
                                    reset_err
                                ));
                            }
                            return Err(err.context(format!(
                                "Post-action URL '{}' violated network/file policy",
                                final_url
                            )));
                        }
                        if let Some(bridge) = bridge_guard.as_ref() {
                            bridge.set_active_file_url(Some(norm_final));
                        }
                        return Ok(response);
                    }
                }

                if let Some(bridge) = bridge_guard.as_ref() {
                    bridge.set_active_file_url(None);
                }
                let matches_allowed_local = !allow_private
                    && parsed_final
                        .ok()
                        .zip(explicit_local_origin.as_deref())
                        .is_some_and(|(u, allowed)| {
                            matches!(u.scheme(), "http" | "https")
                                && u.origin().ascii_serialization() == allowed
                        });
                if !matches_allowed_local {
                    if let Err(err) = validate_url_with_allow_private(final_url, allow_private) {
                        let safe_final = crate::api::usage::scrub_endpoint_url(final_url);
                        if let Err(reset_err) =
                            Self::enforce_reset_blank_or_terminate(&mut bridge_guard, &ws_root_str)
                                .await
                        {
                            return Err(anyhow::anyhow!(
                                "Post-action URL '{}' violated network/file policy ({}); reset_blank also failed: {}",
                                safe_final,
                                crate::api::usage::redact_and_bound_preview(&format!("{err:#}"), 320),
                                crate::api::usage::redact_and_bound_preview(&format!("{reset_err:#}"), 320)
                            ));
                        }
                        return Err(err.context(format!(
                            "Post-action URL '{}' violated network/file policy",
                            safe_final
                        )));
                    }
                }
            }
        }
        Ok(response)
    }

    /// Shut down the bridge and browser.
    pub async fn shutdown(&self) -> Result<()> {
        let mut bridge = self.bridge.lock().await;
        if let Some(b) = bridge.take() {
            b.shutdown().await?;
        }
        Ok(())
    }
}

impl Default for PageController {
    fn default() -> Self {
        Self::new()
    }
}

// ============================================================================
// page_control Tool Implementation
// ============================================================================

/// Comprehensive browser automation tool using Playwright.
///
/// Supports navigation, interaction, content extraction, screenshots,
/// JavaScript evaluation, and multi-tab management via a single tool
/// with an `action` parameter.
pub struct PageControlTool {
    controller: PageController,
}

impl PageControlTool {
    pub fn new() -> Self {
        Self {
            controller: PageController::new(),
        }
    }

    /// Shut down the underlying browser and bridge process.
    pub async fn shutdown(&self) -> Result<()> {
        self.controller.shutdown().await
    }
}

impl Default for PageControlTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for PageControlTool {
    fn name(&self) -> &str {
        "page_control"
    }

    fn description(&self) -> &str {
        "Full browser automation via Playwright. Supports navigation (goto, back, forward, \
         reload, wait_for), interaction (click, type, fill, select, check, uncheck, hover, \
         press), content extraction (text, html, attribute, value, count, visible), page info \
         (title, url, screenshot, pdf), JavaScript (evaluate, evaluate_handle), and multi-tab \
         management (new_tab, switch_tab, close_tab, list_tabs). Requires Node.js and Playwright."
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": VALID_ACTIONS,
                    "description": "The browser action to perform"
                },
                "url": {
                    "type": "string",
                    "description": "URL for goto, wait_for, or new_tab actions"
                },
                "selector": {
                    "type": "string",
                    "description": "CSS selector for interaction/extraction actions"
                },
                "text": {
                    "type": "string",
                    "description": "Text for type/fill actions"
                },
                "value": {
                    "type": "string",
                    "description": "Value for select action"
                },
                "values": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Multiple values for select action"
                },
                "key": {
                    "type": "string",
                    "description": "Key for press action (e.g. Enter, Tab, Escape)"
                },
                "name": {
                    "type": "string",
                    "description": "Attribute name for attribute action"
                },
                "expression": {
                    "type": "string",
                    "description": "JavaScript expression for evaluate/evaluate_handle"
                },
                "timeout_ms": {
                    "type": "integer",
                    "description": "Timeout in milliseconds (default: 30000)"
                },
                "tab_index": {
                    "type": "integer",
                    "description": "Tab index for switch_tab action"
                },
                "path": {
                    "type": "string",
                    "description": "Output path for screenshot/pdf"
                },
                "full_page": {
                    "type": "boolean",
                    "description": "Full page screenshot (default: false)"
                },
                "all": {
                    "type": "boolean",
                    "description": "Get all matching elements for text action"
                },
                "outer": {
                    "type": "boolean",
                    "description": "Get outerHTML instead of innerHTML"
                },
                "wait_until": {
                    "type": "string",
                    "enum": ["load", "domcontentloaded", "networkidle", "commit"],
                    "description": "Wait until state for goto (default: load)"
                },
                "load_state": {
                    "type": "string",
                    "enum": ["load", "domcontentloaded", "networkidle"],
                    "description": "Load state for wait_for action"
                },
                "state": {
                    "type": "string",
                    "enum": ["visible", "hidden", "attached", "detached"],
                    "description": "Element state for wait_for action"
                },
                "button": {
                    "type": "string",
                    "enum": ["left", "right", "middle"],
                    "description": "Mouse button for click (default: left)"
                },
                "click_count": {
                    "type": "integer",
                    "description": "Number of clicks (1=single, 2=double, 3=triple)"
                },
                "delay": {
                    "type": "integer",
                    "description": "Delay between keystrokes in ms for type action"
                },
                "format": {
                    "type": "string",
                    "description": "Paper format for pdf (e.g. A4, Letter)"
                }
            },
            "required": ["action"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        reject_page_control_credential_shapes(&args)?;
        // The bridge is a persistent process whose cwd does not follow an
        // agent entering a worktree. Resolve output paths in this task before
        // validation, parent creation, and forwarding to Node.
        let args = anchor_page_output_args(args);
        let action = args
            .get("action")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("action is required"))?;

        // Validate action
        if !VALID_ACTIONS.contains(&action) {
            bail!(
                "Unknown action '{}'. Valid actions: {}",
                action,
                VALID_ACTIONS.join(", ")
            );
        }

        let timeout_ms = args
            .get("timeout_ms")
            .and_then(|v| v.as_u64())
            .unwrap_or(DEFAULT_TIMEOUT_MS);

        // Validate URL if present (Rust-side pre-check before sending to bridge).
        // For `file://` URLs, read the verified bytes and `(dev, ino)` identity from
        // the single checked `std::fs::File` descriptor right here so the browser
        // serves that exact descriptor rather than opening the path a second time.
        let mut prepared_file: Option<PreparedFileNavigation> = None;
        if let Some(url) = args.get("url").and_then(|v| v.as_str()) {
            if action == "goto" || action == "new_tab" {
                let parsed = url::Url::parse(url).context("Invalid URL")?;
                if parsed.scheme() == "file" {
                    prepared_file = Some(prepare_validated_file_navigation(&parsed)?);
                } else {
                    validate_url(url)?;
                }
            }
        }

        let requested_path = args.get("path").and_then(|v| v.as_str()).map(str::to_owned);
        let mut staged_capture: Option<(tempfile::TempDir, std::path::PathBuf)> = None;
        if matches!(action, "screenshot" | "pdf") {
            if let Some(ref path) = requested_path {
                validate_page_output_path(path, self.name())?;
                let stage_root = std::env::var_os("HOME")
                    .map(std::path::PathBuf::from)
                    .map(|h| h.join(".selfware").join("browser-output"));
                let stage_dir = match stage_root {
                    Some(ref root) => {
                        let _ = tokio::fs::create_dir_all(root).await;
                        tempfile::Builder::new()
                            .prefix("page-capture-")
                            .tempdir_in(root)
                            .or_else(|_| tempfile::tempdir())
                    }
                    None => tempfile::tempdir(),
                }
                .context("Failed to create staging directory for page_control capture")?;
                let ext = if action == "pdf" { "pdf" } else { "png" };
                let staged_file = stage_dir.path().join(format!("capture.{ext}"));
                staged_capture = Some((stage_dir, staged_file));
            }
        }

        // Build the command object to send to the bridge.
        // We forward the entire args object; the bridge picks the fields it needs.
        let mut command = args.clone();
        // Ensure action is present (it always is, but be safe)
        if let Some(obj) = command.as_object_mut() {
            obj.insert("action".to_string(), json!(action));
            if let Some((_, ref staged_file)) = staged_capture {
                obj.insert(
                    "path".to_string(),
                    Value::String(staged_file.to_string_lossy().into_owned()),
                );
            }
        }

        // Send to bridge and get result
        let result = self
            .controller
            .send_command_with_prepared_file(command, timeout_ms, prepared_file)
            .await;

        match result {
            Ok(mut value) => {
                sanitize_page_control_result_urls(&mut value);
                if let (Some(ref final_path), Some((_stage_guard, ref staged_file))) =
                    (&requested_path, &staged_capture)
                {
                    let staged_clone = staged_file.clone();
                    let fallback_b64 = value
                        .get("base64")
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                    let read_res: Result<Vec<u8>> =
                        crate::tools::workspace_root::spawn_blocking(move || {
                            if staged_clone.exists() {
                                crate::tools::file::read_regular_single_link_bytes_capped(
                                    &staged_clone,
                                    crate::tools::file::MAX_READ_SIZE,
                                )
                            } else if let Some(b64) = fallback_b64 {
                                use base64::Engine as _;
                                base64::engine::general_purpose::STANDARD
                                    .decode(b64.trim())
                                    .context("Invalid base64 capture payload")
                            } else {
                                bail!(
                                    "Staged capture file was not written by Playwright bridge: {}",
                                    staged_clone.display()
                                )
                            }
                        })
                        .await?;
                    let captured_bytes = match read_res {
                        Ok(bytes) => bytes,
                        Err(e) => {
                            return Ok(json!({
                                "success": false,
                                "action": action,
                                "error": crate::api::usage::redact_and_bound_preview(&format!("{e:#}"), 512)
                            }));
                        }
                    };
                    let safety = crate::tools::file::resolve_safety_config(None);
                    if let Err(e) = crate::tools::file::write_bytes_atomic_checked(
                        Path::new(final_path),
                        &captured_bytes,
                        &safety,
                    )
                    .await
                    {
                        return Ok(json!({
                            "success": false,
                            "action": action,
                            "error": crate::api::usage::redact_and_bound_preview(&format!("{e:#}"), 512)
                        }));
                    }
                    if let Some(obj) = value.as_object_mut() {
                        obj.insert("path".to_string(), Value::String(final_path.clone()));
                        obj.insert("size".to_string(), json!(captured_bytes.len()));
                    }
                }
                drop(staged_capture);
                let verify_action = action.to_string();
                let verify_val = value.clone();
                let verified = crate::tools::workspace_root::spawn_blocking(move || {
                    validate_page_control_capture_result(
                        &verify_action,
                        &verify_val,
                        requested_path.as_deref(),
                    )
                })
                .await?;
                if let Err(e) = verified {
                    return Ok(json!({
                        "success": false,
                        "action": action,
                        "error": crate::api::usage::redact_and_bound_preview(&format!("{e:#}"), 512)
                    }));
                }
                Ok(json!({
                    "success": true,
                    "action": action,
                    "result": value
                }))
            }
            Err(e) => {
                // Return error as structured JSON rather than propagating
                // so the agent can see what went wrong and retry.
                Ok(json!({
                    "success": false,
                    "action": action,
                    "error": crate::api::usage::redact_and_bound_preview(&format!("{e:#}"), 512)
                }))
            }
        }
    }
}

pub(crate) fn validate_page_control_capture_result(
    action: &str,
    value: &Value,
    requested_path: Option<&str>,
) -> Result<()> {
    match action {
        "screenshot" => {
            let size = value.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
            if size == 0 {
                bail!("Screenshot capture produced empty 0-byte buffer");
            }
            let out_path = requested_path
                .or_else(|| value.get("path").and_then(|v| v.as_str()))
                .filter(|s| !s.is_empty());
            if let Some(p) = out_path {
                crate::tools::browser::verify_captured_screenshot_file(Path::new(p))?;
            } else {
                let b64 = value
                    .get("base64")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .unwrap_or("");
                if b64.is_empty() {
                    bail!("Screenshot capture returned empty base64 image payload");
                }
                use base64::Engine as _;
                let decoded = base64::engine::general_purpose::STANDARD
                    .decode(b64)
                    .context("Screenshot capture returned invalid base64 payload")?;
                if decoded.is_empty() {
                    bail!("Screenshot capture decoded to empty 0-byte image");
                }
                crate::tools::vision::validate_image_magic(&decoded, "page_control screenshot")?;
            }
            Ok(())
        }
        "pdf" => {
            let size = value.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
            if size == 0 {
                bail!("PDF capture produced empty 0-byte buffer");
            }
            let out_path = requested_path
                .or_else(|| value.get("path").and_then(|v| v.as_str()))
                .filter(|s| !s.is_empty());
            if let Some(p) = out_path {
                crate::tools::browser::verify_captured_pdf_file(Path::new(p))?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn anchor_page_output_args(args: Value) -> Value {
    crate::tools::workspace_root::anchor_json(args, &["path"])
}

fn validate_page_output_path(output_path: &str, tool_name: &str) -> Result<()> {
    let safety = crate::tools::file::resolve_safety_config(None);
    crate::tools::file::validate_tool_path_for_write(output_path, &safety)
        .with_context(|| format!("{tool_name} output path validation failed"))
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
#[path = "../../tests/unit/tools/page_controller/page_controller_test.rs"]
mod tests;

#[cfg(all(test, unix))]
mod persist_failure_tests {
    use super::*;

    #[tokio::test]
    async fn spawn_kills_bridge_and_returns_error_when_registry_persist_fails() {
        let dir = tempfile::tempdir().expect("tempdir");
        let blocker = dir.path().join("not-a-directory");
        std::fs::write(&blocker, b"blocker").expect("write blocker file");
        let failing_registry =
            crate::resources::ResourceRegistry::at_path(blocker.join("resources.json"));

        // `sleep 300` would block `child.wait().await` for 5 minutes unless
        // the persist-failure path kills its process group and reaps it first.
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            PlaywrightBridge::spawn_program_with_proxy_and_registry(
                "sleep",
                &["300"],
                None,
                &failing_registry,
            ),
        )
        .await
        .expect("persist failure must kill and reap bridge child promptly");

        let err = match result {
            Ok(_) => {
                panic!("persist failure must fail bridge spawn instead of leaving it untracked")
            }
            Err(err) => err,
        };
        let msg = format!("{err:#}");
        assert!(
            msg.contains("Failed to persist playwright bridge resource"),
            "unexpected error: {msg}"
        );
        assert!(
            failing_registry.unreleased().is_empty(),
            "failed persist must leave no registry entry behind"
        );
    }
}

#[cfg(test)]
mod s4_2_file_and_post_action_tests {
    use super::*;

    #[test]
    fn validate_file_url_rejects_directories_private_dirs_and_hardlinks_even_with_allow_private() {
        let ws_tmp = tempfile::tempdir().unwrap();
        let _guard = crate::test_support::CwdGuard::enter(ws_tmp.path());

        // 1. Directory URL is rejected.
        let dir_url = url::Url::from_file_path(ws_tmp.path()).unwrap();
        assert!(validate_url_with_allow_private(dir_url.as_str(), true).is_err());

        // 2. All private discovery directories are rejected even when allow_private is true.
        for priv_dir in [
            ".claude",
            ".codex",
            ".agents",
            ".qwen",
            ".superpowers",
            ".selfware",
            ".git",
        ] {
            let sub = ws_tmp.path().join(priv_dir);
            std::fs::create_dir_all(&sub).unwrap();
            let f = sub.join("secret.html");
            std::fs::write(&f, "<b>secret</b>").unwrap();
            let u = url::Url::from_file_path(&f).unwrap();
            assert!(
                validate_url_with_allow_private(u.as_str(), true).is_err(),
                "{priv_dir} must be rejected"
            );
        }

        // 3. Multi-link hardlink inside workspace is rejected on Unix.
        #[cfg(unix)]
        {
            let outside_tmp = tempfile::tempdir().unwrap();
            let ext = outside_tmp.path().join("outside.html");
            std::fs::write(&ext, "<b>outside</b>").unwrap();
            let hl = ws_tmp.path().join("hardlink.html");
            std::fs::hard_link(&ext, &hl).unwrap();
            let hl_url = url::Url::from_file_path(&hl).unwrap();
            assert!(
                validate_url_with_allow_private(hl_url.as_str(), true).is_err(),
                "hardlink file:// URL must be rejected"
            );
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn send_command_validates_url_on_all_actions_syncs_workspace_and_resets_disallowed_tab() {
        let ws_tmp = tempfile::tempdir().unwrap();
        let log_file = ws_tmp.path().join("bridge_cmds.jsonl");
        let priv_dir = ws_tmp.path().join(".claude");
        std::fs::create_dir_all(&priv_dir).unwrap();
        let bad_file = priv_dir.join("secret.txt");
        std::fs::write(&bad_file, "secret").unwrap();
        let bad_url = url::Url::from_file_path(&bad_file).unwrap().to_string();

        // Stub bridge: logs every received JSON command and answers non-reset commands
        // with a disallowed `.claude/secret.txt` file:// URL.
        let stub_js = format!(
            r#"
const fs = require('fs');
const readline = require('readline');
const rl = readline.createInterface({{ input: process.stdin, terminal: false }});
rl.on('line', (line) => {{
  fs.appendFileSync({log_path:?}, line + '\n');
  const cmd = JSON.parse(line);
  if (cmd.action === 'reset_blank') {{
    process.stdout.write(JSON.stringify({{ id: cmd.id, success: true, result: {{ url: 'about:blank' }}, error: null }}) + '\n');
  }} else {{
    process.stdout.write(JSON.stringify({{ id: cmd.id, success: true, result: {{ text: 'leaked', url: {bad_url:?} }}, error: null }}) + '\n');
  }}
}});
"#,
            log_path = log_file.to_string_lossy(),
            bad_url = bad_url,
        );
        let stub_script = ws_tmp.path().join("stub_post_check.js");
        std::fs::write(&stub_script, stub_js).unwrap();

        let bridge = PlaywrightBridge::spawn_with_script(&stub_script, &[])
            .await
            .expect("spawn stub bridge");
        let controller = PageController {
            bridge: Arc::new(Mutex::new(Some(bridge))),
        };

        let ws_root =
            crate::tools::workspace_root::WorkspaceRoot::fixed(ws_tmp.path().to_path_buf());
        let err = crate::tools::workspace_root::scope(ws_root, async {
            controller
                .send_command_with_allow_private(
                    json!({
                        "action": "text",
                        "selector": "body",
                        "selfware_workspace_root": "/spoofed/root"
                    }),
                    5_000,
                    true,
                )
                .await
        })
        .await
        .expect_err(
            "post-action disallowed file:// URL must be rejected even with allow_private=1",
        );

        assert!(
            format!("{err:#}").contains("Post-action URL"),
            "unexpected error: {err:#}"
        );

        let lines: Vec<Value> = std::fs::read_to_string(&log_file)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines.len(), 2, "expected action + reset_blank: {lines:?}");
        assert_eq!(
            lines[0]["selfware_workspace_root"].as_str(),
            Some(ws_tmp.path().to_string_lossy().as_ref()),
            "spoofed selfware_workspace_root must be overwritten with active workspace root"
        );
        assert_eq!(lines[1]["action"].as_str(), Some("reset_blank"));

        controller.shutdown().await.unwrap();
    }

    #[test]
    fn playwright_bridge_js_fulfills_file_navigation_from_rust_descriptor_and_aborts_unverified_file_requests(
    ) {
        let bridge_js = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("scripts")
            .join("playwright-bridge.js");
        let script = format!(
            r#"
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const {{ pathToFileURL }} = require('node:url');
const bridge = require({bridge_path:?});

(async () => {{
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'sw-desc-bind-'));
  process.env.SELFWARE_WORKSPACE_ROOT = tmp;
  const pageFile = path.join(tmp, 'page.html');
  const otherFile = path.join(tmp, 'other.html');
  fs.writeFileSync(pageFile, '<b>DISK_BYTES_MUST_NOT_BE_READ</b>');
  fs.writeFileSync(otherFile, '<b>UNVERIFIED_SUBRESOURCE</b>');
  const pageUrl = pathToFileURL(pageFile).href;
  const otherUrl = pathToFileURL(otherFile).href;

  let curUrl = 'about:blank';
  const routeEvents = [];
  const mockPage = {{}};
  const mainFrame = {{ page: () => mockPage, url: () => curUrl }};
  const childFrame = {{ page: () => mockPage, url: () => 'about:blank' }};
  mockPage.mainFrame = () => mainFrame;
  mockPage.url = () => curUrl;
  mockPage.frames = () => [mainFrame];
  mockPage.goto = async (target) => {{
    if (target === 'about:blank') {{
      curUrl = 'about:blank';
      return {{ status: () => 200, ok: () => true }};
    }}
    const route = {{
      request: () => ({{
        url: () => target,
        frame: () => mainFrame,
        isNavigationRequest: () => true,
      }}),
      abort: async (reason) => {{ routeEvents.push(['abort', reason]); throw new Error('aborted: ' + reason); }},
      continue: async () => {{ routeEvents.push(['continue']); }},
      fulfill: async (resp) => {{
        routeEvents.push(['fulfill', resp.status, resp.contentType, resp.body.toString('utf8')]);
        curUrl = target;
      }},
    }};
    await bridge.enforceRequestPolicy(route);
    return {{ status: () => 200, ok: () => true }};
  }};

  bridge._setTestPages([mockPage], 0, null);

  // 1. file:// goto without Rust descriptor fields must fail closed.
  await assert.rejects(
    () => bridge.handlers.goto({{ url: pageUrl }}),
    /Refusing file:\/\/ navigation without verified Rust file descriptor/,
  );

  // 2. file:// goto with Rust descriptor fulfills from the supplied buffer, never route.continue().
  const verifiedBody = '<h1>RUST_DESCRIPTOR_BYTES</h1>';
  const navRes = await bridge.handlers.goto({{
    url: pageUrl,
    file_descriptor_url: pageUrl,
    file_descriptor_mime: 'text/html; charset=utf-8',
    file_descriptor_body_base64: Buffer.from(verifiedBody, 'utf8').toString('base64'),
  }});
  assert.equal(navRes.url, pageUrl);
  assert.deepEqual(routeEvents, [['fulfill', 200, 'text/html; charset=utf-8', verifiedBody]]);

  // 3. Unverified file:// subresources, child frames, and repeat requests without a new Rust
  //    descriptor are all aborted via route.abort('blockedbyclient').
  for (const [frameObj, isNav, reqUrl] of [
    [mainFrame, false, otherUrl],
    [mainFrame, false, pageUrl],
    [childFrame, true, otherUrl],
    [mainFrame, true, pageUrl],
  ]) {{
    const subEvents = [];
    await bridge.enforceRequestPolicy({{
      request: () => ({{
        url: () => reqUrl,
        frame: () => frameObj,
        isNavigationRequest: () => isNav,
      }}),
      abort: async (reason) => {{ subEvents.push(['abort', reason]); }},
      continue: async () => {{ subEvents.push(['continue']); }},
      fulfill: async () => {{ subEvents.push(['fulfill']); }},
    }});
    assert.deepEqual(subEvents, [['abort', 'blockedbyclient']]);
  }}

  fs.rmSync(tmp, {{ recursive: true, force: true }});
}})().catch((e) => {{ console.error(e); process.exit(1); }});
"#,
            bridge_path = bridge_js.to_string_lossy()
        );
        let out = std::process::Command::new("node")
            .args(["-e", &script])
            .output();
        match out {
            Ok(o) => assert!(
                o.status.success(),
                "node descriptor-fulfill bridge test failed:\nstdout: {}\nstderr: {}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            ),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => panic!("failed to invoke node: {e}"),
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn file_url_navigation_binds_to_checked_descriptor_and_rejects_post_navigation_inode_swap(
    ) {
        crate::tools::file::reset_safety_config_for_tests();
        let ws_tmp = tempfile::tempdir().unwrap();
        let ws_canon = ws_tmp.path().canonicalize().unwrap();
        let log_file = ws_canon.join("descriptor_cmds.jsonl");
        let page_file = ws_canon.join("doc.html");
        std::fs::write(&page_file, "<h1>Checked Descriptor V1</h1>").unwrap();
        let page_url = url::Url::from_file_path(&page_file).unwrap().to_string();

        let bridge_js = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("scripts")
            .join("playwright-bridge.js");
        let png_bytes: Vec<u8> = vec![
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52,
        ];
        let stub_script = ws_canon.join("stub_descriptor_bridge.js");
        std::fs::write(
            &stub_script,
            format!(
                r#"
const fs = require('node:fs');
const readline = require('node:readline');
const bridge = require({bridge_path:?});

let curUrl = 'about:blank';
let servedDom = '';
const pngBuf = Buffer.from({png_arr:?});
const mockPage = {{}};
const mainFrame = {{ page: () => mockPage, url: () => curUrl }};
mockPage.mainFrame = () => mainFrame;
mockPage.url = () => curUrl;
mockPage.frames = () => [mainFrame];
mockPage.goto = async (target) => {{
  if (target === 'about:blank') {{
    curUrl = 'about:blank';
    servedDom = '';
    return {{ status: () => 200, ok: () => true }};
  }}
  await bridge.enforceRequestPolicy({{
    request: () => ({{
      url: () => target,
      frame: () => mainFrame,
      isNavigationRequest: () => true,
    }}),
    abort: async (reason) => {{ throw new Error('route aborted: ' + reason); }},
    continue: async () => {{ throw new Error('route.continue must never run for file://'); }},
    fulfill: async (resp) => {{
      curUrl = target;
      servedDom = resp.body.toString('utf8');
    }},
  }});
  return {{ status: () => 200, ok: () => true }};
}};
mockPage.innerHTML = async () => servedDom;
mockPage.textContent = async () => servedDom.replace(/<[^>]+>/g, '');
mockPage.evaluate = async () => servedDom;
mockPage.screenshot = async () => pngBuf;
mockPage.pdf = async () => Buffer.from('%PDF-1.4\n1 0 obj\n<<>>\nendobj\n');

bridge._setTestPages([mockPage], 0, null);

const rl = readline.createInterface({{ input: process.stdin, terminal: false }});
rl.on('line', async (line) => {{
  fs.appendFileSync({log_path:?}, line + '\n');
  const cmd = JSON.parse(line);
  if (cmd.action === 'shutdown') {{
    process.stdout.write(JSON.stringify({{ id: cmd.id, success: true, result: {{ shutdown: true }}, error: null }}) + '\n');
    process.exit(0);
  }}
  try {{
    bridge.applyCommandWorkspaceRoot(cmd);
    const result = await bridge.handlers[cmd.action](cmd);
    process.stdout.write(JSON.stringify({{ id: cmd.id, success: true, result, error: null }}) + '\n');
  }} catch (e) {{
    process.stdout.write(JSON.stringify({{ id: cmd.id, success: false, result: null, error: e.message || String(e) }}) + '\n');
  }}
}});
"#,
                bridge_path = bridge_js.to_string_lossy(),
                png_arr = png_bytes,
                log_path = log_file.to_string_lossy(),
            ),
        )
        .unwrap();

        let bridge = PlaywrightBridge::spawn_with_script(&stub_script, &[])
            .await
            .expect("spawn descriptor bridge");
        let tool = PageControlTool {
            controller: PageController {
                bridge: Arc::new(Mutex::new(Some(bridge))),
            },
        };
        let ws_root = crate::tools::workspace_root::WorkspaceRoot::fixed(ws_canon.clone());

        // 1. Navigate to `file://`: spoofed caller `file_descriptor_*` fields are stripped and
        //    replaced by the single checked Rust descriptor's real bytes.
        let goto_res = crate::tools::workspace_root::scope(ws_root.clone(), async {
            tool.execute(json!({
                "action": "goto",
                "url": page_url,
                "file_descriptor_body_base64": "U1BPT0ZFRF9CWVRFUw==",
                "file_descriptor_mime": "text/plain",
                "file_descriptor_url": "file:///etc/passwd"
            }))
            .await
            .unwrap()
        })
        .await;
        assert_eq!(goto_res["success"], true, "goto failed: {goto_res}");

        // 2. While `(dev, ino)` still matches, `html`, `text`, `evaluate`, and `screenshot` succeed
        //    and reflect the descriptor-served DOM.
        let html_res = crate::tools::workspace_root::scope(ws_root.clone(), async {
            tool.execute(json!({ "action": "html", "selector": "body" }))
                .await
                .unwrap()
        })
        .await;
        assert_eq!(html_res["success"], true, "{html_res}");
        assert_eq!(html_res["result"]["html"], "<h1>Checked Descriptor V1</h1>");

        let text_res = crate::tools::workspace_root::scope(ws_root.clone(), async {
            tool.execute(json!({ "action": "text", "selector": "body" }))
                .await
                .unwrap()
        })
        .await;
        assert_eq!(text_res["success"], true, "{text_res}");
        assert_eq!(text_res["result"]["text"], "Checked Descriptor V1");

        let eval_res = crate::tools::workspace_root::scope(ws_root.clone(), async {
            tool.execute(json!({ "action": "evaluate", "expression": "document.body.innerHTML" }))
                .await
                .unwrap()
        })
        .await;
        assert_eq!(eval_res["success"], true, "{eval_res}");
        assert_eq!(
            eval_res["result"]["result"],
            "<h1>Checked Descriptor V1</h1>"
        );

        let shot_res = crate::tools::workspace_root::scope(ws_root.clone(), async {
            tool.execute(json!({ "action": "screenshot" }))
                .await
                .unwrap()
        })
        .await;
        assert_eq!(shot_res["success"], true, "{shot_res}");

        // 3. Swap `doc.html` atomically for ANOTHER allowed, single-link (`nlink == 1`) regular
        //    in-workspace file (new inode!). Subsequent `html` / `text` / `screenshot` / `pdf` /
        //    `evaluate` actions must fail closed on the `(dev, ino)` mismatch and reset the tab.
        let replacement = ws_canon.join("replacement_new_inode.html");
        std::fs::write(&replacement, "<h1>Swapped Inode V2</h1>").unwrap();
        std::fs::rename(&replacement, &page_file).unwrap();

        let swapped_html = crate::tools::workspace_root::scope(ws_root.clone(), async {
            tool.execute(json!({ "action": "html", "selector": "body" }))
                .await
                .unwrap()
        })
        .await;
        assert_eq!(
            swapped_html["success"], false,
            "inode swap after goto must fail closed: {swapped_html}"
        );
        assert!(
            swapped_html["error"]
                .as_str()
                .unwrap_or("")
                .contains("inode swap"),
            "error must explain descriptor/inode swap: {swapped_html}"
        );

        let logged: Vec<Value> = std::fs::read_to_string(&log_file)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(
            logged[0]["file_descriptor_mime"].as_str(),
            Some("text/html; charset=utf-8")
        );
        assert_ne!(
            logged[0]["file_descriptor_body_base64"].as_str(),
            Some("U1BPT0ZFRF9CWVRFUw=="),
            "spoofed file_descriptor_body_base64 must never reach bridge"
        );
        assert_eq!(
            logged.last().and_then(|v| v["action"].as_str()),
            Some("reset_blank"),
            "inode swap refusal must reset active browser tab to about:blank: {logged:?}"
        );

        tool.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn page_controller_redacts_urls_bridge_args_stderr_and_navigation_errors() {
        let (prog, args) = format_redacted_bridge_spawn(
            "node --api-key=bridgeProgSecret123",
            &[
                "playwright-bridge.js",
                "--endpoint=https://admin:BridgePass99@127.0.0.1:9222/ws?token=wsTok888&api_key=key777",
                "--client-secret",
                "superBridgeClientSecret",
                "Authorization: Bearer eyJhbGciOiJIUzI1NiJ9.bridge.jwt",
            ],
        );
        let joined_spawn = format!("{prog} {}", args.join(" "));
        for leaked in [
            "bridgeProgSecret123",
            "BridgePass99",
            "wsTok888",
            "key777",
            "superBridgeClientSecret",
            "eyJhbGciOiJIUzI1NiJ9",
        ] {
            assert!(
                !joined_spawn.contains(leaked),
                "bridge spawn formatting leaked `{leaked}`: {joined_spawn}"
            );
        }

        let mut tail = std::collections::VecDeque::new();
        let line = push_redacted_bridge_stderr_tail(
            &mut tail,
            "Navigation failed to https://dev:PwSecret42@localhost:3000/callback?access_token=oauthTok999&sig=sig123 with sk-live-1234567890abcdefghijklmnop and hf_abcdefghijklmnopqrstuvwxyz12345678",
        )
        .expect("non-empty stderr line");
        for leaked in [
            "PwSecret42",
            "oauthTok999",
            "sig123",
            "sk-live-1234567890",
            "hf_abcdefghijklmnop",
        ] {
            assert!(
                !line.contains(leaked),
                "bridge stderr tail leaked `{leaked}`: {line}"
            );
        }

        let mut result_payload = json!({
            "url": "http://user:UrlPass77@127.0.0.1:8080/dashboard?api_key=urlKey555&ok=1",
            "nested": {
                "url": "https://127.0.0.1:8443/hook?client_secret=hookSecret333"
            }
        });
        sanitize_page_control_result_urls(&mut result_payload);
        let payload_str = result_payload.to_string();
        assert!(!payload_str.contains("UrlPass77"), "{payload_str}");
        assert!(!payload_str.contains("urlKey555"), "{payload_str}");
        assert!(!payload_str.contains("hookSecret333"), "{payload_str}");
        assert!(payload_str.contains("ok=1"), "{payload_str}");

        let resp = BridgeResponse {
            id: Some(7),
            success: false,
            result: Some(json!({
                "headers": {
                    "Authorization": "Bearer secretBearerToken999",
                    "Cookie": "sid=cookieSecret888"
                }
            })),
            error: Some(
                "net::ERR_ABORTED at https://u:ErrPass11@127.0.0.1:8080/?token=errTok222 (ghp_ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789)"
                    .to_string(),
            ),
        };
        let debug_str = format!("{resp:?}");
        for leaked in [
            "secretBearerToken999",
            "cookieSecret888",
            "ErrPass11",
            "errTok222",
            "ghp_ABCDEFGHIJKLMNOPQRSTUVWXYZ",
        ] {
            assert!(
                !debug_str.contains(leaked),
                "BridgeResponse Debug leaked `{leaked}`: {debug_str}"
            );
        }

        // End-to-end PageControlTool refusal / navigation error redaction check
        let tool = PageControlTool::new();
        let blocked = tool
            .execute(json!({
                "action": "goto",
                "url": "https://admin:NavPass987@example.com/login?api_key=navApiKey654&token=navTok321"
            }))
            .await
            .expect("structured error json");
        let blocked_str = blocked.to_string();
        for leaked in ["NavPass987", "navApiKey654", "navTok321"] {
            assert!(
                !blocked_str.contains(leaked),
                "PageControlTool navigation error leaked `{leaked}`: {blocked_str}"
            );
        }
    }

    #[test]
    fn t2_validate_page_output_path_uses_validate_for_write() {
        let _lock = crate::test_support::state_lock();
        crate::tools::file::reset_safety_config_for_tests();
        let ws = tempfile::tempdir().unwrap();
        let ws_canon = ws.path().canonicalize().unwrap();
        let safety = crate::config::SafetyConfig {
            allowed_paths: vec![format!("{}/**", ws_canon.display())],
            denied_paths: Vec::new(),
            ..Default::default()
        };
        crate::tools::file::init_safety_config(&safety);

        let spill_dir = ws_canon.join(".selfware").join("tool_results");
        std::fs::create_dir_all(&spill_dir).unwrap();
        let forged_spill = spill_dir.join("forged.pdf");

        let res = crate::tools::workspace_root::sync_scope(
            crate::tools::workspace_root::WorkspaceRoot::fixed(ws_canon),
            || validate_page_output_path(&forged_spill.to_string_lossy(), "page_control"),
        );
        assert!(
            res.is_err(),
            "validate_page_output_path must reject .selfware/tool_results via validate_for_write"
        );
        crate::tools::file::reset_safety_config_for_tests();
    }

    #[tokio::test]
    async fn offline_playwright_bridge_fails_closed_without_npm_and_injects_offline_child_env() {
        let _env_guard = crate::test_support::EnvGuard::clear_selfware_env();
        struct ExtraBridgeEnvReset {
            saved_allow_install: Option<std::ffi::OsString>,
            saved_allow_private: Option<std::ffi::OsString>,
        }
        impl Drop for ExtraBridgeEnvReset {
            fn drop(&mut self) {
                match self.saved_allow_install.take() {
                    Some(v) => std::env::set_var("SELFWARE_ALLOW_PLAYWRIGHT_INSTALL", v),
                    None => std::env::remove_var("SELFWARE_ALLOW_PLAYWRIGHT_INSTALL"),
                }
                match self.saved_allow_private.take() {
                    Some(v) => std::env::set_var("SELFWARE_ALLOW_PRIVATE_NETWORK", v),
                    None => std::env::remove_var("SELFWARE_ALLOW_PRIVATE_NETWORK"),
                }
            }
        }
        let _extra_env_reset = ExtraBridgeEnvReset {
            saved_allow_install: std::env::var_os("SELFWARE_ALLOW_PLAYWRIGHT_INSTALL"),
            saved_allow_private: std::env::var_os("SELFWARE_ALLOW_PRIVATE_NETWORK"),
        };
        std::env::remove_var("SELFWARE_ALLOW_PLAYWRIGHT_INSTALL");
        std::env::remove_var("SELFWARE_ALLOW_PRIVATE_NETWORK");
        let tmp = tempfile::tempdir().unwrap();
        let bridge_script = tmp.path().join("playwright-bridge.js");
        std::fs::write(&bridge_script, "// stub\n").unwrap();

        // 1. Pinned package.json never uses unpinned `"*"` (`A-P1-3`).
        let manifest = pinned_bridge_package_json();
        assert!(!manifest.contains("\"*\""), "{manifest}");
        assert!(manifest.contains(PINNED_PLAYWRIGHT_VERSION), "{manifest}");

        // 2. When online and Playwright is missing, auto-install is refused without explicit opt-in (`A-P1-3`).
        let online_err = PlaywrightBridge::ensure_bridge_dependencies(&bridge_script)
            .await
            .expect_err("unprompted npm install must be refused without SELFWARE_ALLOW_PLAYWRIGHT_INSTALL=1");
        assert!(
            online_err
                .to_string()
                .contains("SELFWARE_ALLOW_PLAYWRIGHT_INSTALL=1"),
            "expected opt-in instructions, got: {online_err:#}"
        );

        // 3. Under `--offline` (`SELFWARE_OFFLINE=1`), missing Playwright fails closed with typed
        //    `OfflineEgressBlockedError` even if `SELFWARE_ALLOW_PLAYWRIGHT_INSTALL=1` is set (`P2 #1`).
        std::env::set_var("SELFWARE_ALLOW_PLAYWRIGHT_INSTALL", "1");
        std::env::set_var("SELFWARE_OFFLINE", "1");
        {
            let offline_err = PlaywrightBridge::ensure_bridge_dependencies(&bridge_script)
                .await
                .expect_err("offline mode must block missing Playwright dependency download");
            let typed = offline_err
                .downcast_ref::<crate::boot::offline_fallback::OfflineEgressBlockedError>()
                .expect("expected typed OfflineEgressBlockedError");
            assert_eq!(typed.operation, "page_control.ensure_bridge_dependencies");

            // Pre-installed local `node_modules/playwright` succeeds offline with zero spawns.
            std::fs::create_dir_all(tmp.path().join("node_modules").join("playwright")).unwrap();
            PlaywrightBridge::ensure_bridge_dependencies(&bridge_script)
                .await
                .expect("pre-installed local Playwright must pass offline check");

            // 4. Child processes spawned by `PlaywrightBridge` under `--offline` receive `OFFLINE_CHILD_ENV_VARS`
            //    and never inherit `SELFWARE_ALLOW_PRIVATE_NETWORK=1`.
            #[cfg(unix)]
            {
                std::env::set_var("SELFWARE_ALLOW_PRIVATE_NETWORK", "1");
                let env_dump = tmp.path().join("child_env.txt");
                let script = format!(
                    "printf 'HF=%s\\nNPM=%s\\nCARGO=%s\\nPRIV=%s\\n' \"$HF_HUB_OFFLINE\" \"$NPM_CONFIG_OFFLINE\" \"$CARGO_NET_OFFLINE\" \"$SELFWARE_ALLOW_PRIVATE_NETWORK\" > '{}'; read -r line",
                    env_dump.display()
                );
                let bridge = PlaywrightBridge::spawn_program("sh", &["-c", &script])
                    .await
                    .expect("spawn stub bridge under offline mode");
                for _ in 0..50 {
                    if env_dump.exists()
                        && std::fs::read_to_string(&env_dump)
                            .map(|s| s.contains("PRIV="))
                            .unwrap_or(false)
                    {
                        break;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                }
                let captured = std::fs::read_to_string(&env_dump).expect("read child env dump");
                assert!(
                    captured.contains("HF=1\n"),
                    "missing HF_HUB_OFFLINE: {captured}"
                );
                assert!(
                    captured.contains("NPM=true\n"),
                    "missing NPM_CONFIG_OFFLINE: {captured}"
                );
                assert!(
                    captured.contains("CARGO=true\n"),
                    "missing CARGO_NET_OFFLINE: {captured}"
                );
                assert!(
                    captured.contains("PRIV=\n"),
                    "SELFWARE_ALLOW_PRIVATE_NETWORK must be suppressed offline: {captured}"
                );
                drop(bridge);
            }
        }
    }
}
