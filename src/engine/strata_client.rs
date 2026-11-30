//! Pure-Rust async IPC client for MIT `Niko1221/Strata` `strata-inkling --serve`.
//!
//! Drives the `strata-inkling --serve` stdin/stdout line protocol directly from
//! Rust, eliminating Strata's Python `strata-control` layer while enforcing
//! Selfware's subprocess safety invariants:
//! - GPU environment sanitization via [`SanitizedEnvExt::sanitized_gpu_env`] so
//!   host credentials (`SELFWARE_API_KEY`, `AWS_*`, `GITHUB_TOKEN`, etc.) never
//!   reach the worker while CUDA/ROCm/HIP/Vulkan/Metal variables are preserved.
//! - Dedicated Unix process-group isolation via [`ProcessGroupGuard`] so drops,
//!   timeouts, and shutdown failures reap the entire process tree instead of
//!   orphaning grandchildren.
//! - Bounded stderr draining via [`crate::tools::process_guard::drain_capped`]
//!   so noisy diagnostics never deadlock pipes or grow RAM without bound.
//!
//! The line-oriented protocol core lives in [`StrataIpcTransport`], generic over
//! any `tokio::io::AsyncWrite` + `tokio::io::AsyncRead` pair so every handshake,
//! streaming, error, timeout, and shutdown path can be tested hermetically on
//! all platforms (including Windows).

use std::path::Path;
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use anyhow::{bail, ensure, Context, Result};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

use super::runtime_catalog::{
    encode_strata_gen_command, parse_strata_ipc_line, EngineExecutionPlan, RuntimeFamily,
    StrataIpcEvent, StrataIpcGenRequest,
};
use crate::safety::process_env::SanitizedEnvExt;
use crate::tools::process_guard::{drain_capped, wait_for_exit_without_reaping, ProcessGroupGuard};

/// Default timeout for waiting on `strata-inkling --serve` to emit `READY`.
pub const DEFAULT_STRATA_READY_TIMEOUT: Duration = Duration::from_secs(60);

/// Default timeout for a single `GEN` request to finish streaming tokens.
pub const DEFAULT_STRATA_GEN_TIMEOUT: Duration = Duration::from_secs(300);

/// Default grace period after sending `QUIT` before force-killing the worker group.
pub const DEFAULT_STRATA_SHUTDOWN_GRACE: Duration = Duration::from_secs(5);

/// Maximum single IPC stdout line accepted from `strata-inkling` (64 KiB).
const MAX_IPC_LINE_BYTES: usize = 64 * 1024;

/// Maximum stderr bytes retained for startup/crash diagnostics (64 KiB).
const MAX_STDERR_BYTES: usize = 64 * 1024;

/// Handshake metadata captured when `strata-inkling --serve` reaches `READY`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StrataReadyBanner {
    /// Engine metadata emitted on `INFO engine=strata-inkling-...` before `READY`.
    pub info_line: Option<String>,
    /// Exact trimmed `READY ...` line emitted by the engine.
    pub ready_line: String,
    /// Maximum context window parsed from `READY <max_context> ...`, if present.
    pub max_context: Option<usize>,
}

/// Complete output collected from one `strata-inkling --serve` `GEN` request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StrataGenOutput {
    /// Token IDs streamed in order from `T <id>` / `TOK <id>` frames.
    pub token_ids: Vec<u32>,
    /// Terminal finish reason extracted from `DONE` / `BDONE` (e.g. `"stop"`,
    /// `"length"`, `"cancel"`, `"nonfinite"`, `"hold"`, `"admit"`).
    pub finish_reason: String,
    /// Complete ordered list of parsed [`StrataIpcEvent`] frames for this request.
    pub raw_events: Vec<StrataIpcEvent>,
}

/// Parse an integer `max_context` from `READY <max_context> ...` when present.
pub(crate) fn parse_strata_ready_max_context(ready_line: &str) -> Option<usize> {
    let rest = ready_line.trim().strip_prefix("READY ")?;
    rest.split_whitespace().next()?.parse::<usize>().ok()
}

/// Read one newline-delimited IPC line capped at `max_bytes` to bound memory.
async fn read_bounded_line<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    max_bytes: usize,
) -> Result<Option<String>> {
    let mut buf = Vec::new();
    loop {
        let available = reader
            .fill_buf()
            .await
            .context("reading Strata IPC stdout")?;
        if available.is_empty() {
            if buf.is_empty() {
                return Ok(None);
            }
            return Ok(Some(String::from_utf8_lossy(&buf).into_owned()));
        }
        if let Some(pos) = available.iter().position(|&b| b == b'\n') {
            let take = pos + 1;
            if buf.len().saturating_add(take) > max_bytes {
                reader.consume(take);
                bail!("Strata IPC stdout line exceeded {max_bytes}-byte safety cap");
            }
            buf.extend_from_slice(&available[..take]);
            reader.consume(take);
            return Ok(Some(String::from_utf8_lossy(&buf).into_owned()));
        }
        let chunk_len = available.len();
        if buf.len().saturating_add(chunk_len) > max_bytes {
            reader.consume(chunk_len);
            bail!("Strata IPC stdout line exceeded {max_bytes}-byte safety cap");
        }
        buf.extend_from_slice(available);
        reader.consume(chunk_len);
    }
}

/// Pure-async stdin/stdout transport implementing the `strata-inkling --serve`
/// line protocol over any `AsyncWrite` + `AsyncRead` pair.
///
/// Used directly by [`StrataServeClient`] over child process pipes and testable
/// cross-platform with in-memory streams such as `tokio::io::duplex`.
pub struct StrataIpcTransport<W, R> {
    writer: W,
    reader: BufReader<R>,
    banner: StrataReadyBanner,
    ready: bool,
    closed: bool,
}

impl<W, R> StrataIpcTransport<W, R>
where
    W: AsyncWrite + Unpin,
    R: AsyncRead + Unpin,
{
    /// Wrap a writable stdin stream and readable stdout stream in a new
    /// uninitialized transport (call [`Self::wait_ready`] before generating).
    pub fn new(writer: W, reader: R) -> Self {
        Self {
            writer,
            reader: BufReader::new(reader),
            banner: StrataReadyBanner::default(),
            ready: false,
            closed: false,
        }
    }

    /// True once the `READY` handshake succeeded and `QUIT` has not been sent.
    pub fn is_ready(&self) -> bool {
        self.ready && !self.closed
    }

    /// Handshake banner recorded during [`Self::wait_ready`].
    pub fn banner(&self) -> &StrataReadyBanner {
        &self.banner
    }

    /// Wait for the `strata-inkling --serve` `READY` handshake up to `timeout`.
    ///
    /// Records any preceding `INFO engine=...` line into [`StrataReadyBanner`],
    /// and fails immediately if the worker emits `ERR ...` or closes stdout
    /// before announcing `READY`.
    pub async fn wait_ready(&mut self, timeout: Duration) -> Result<StrataReadyBanner> {
        let mut info_line: Option<String> = None;

        let fut = async {
            loop {
                let Some(raw_line) =
                    read_bounded_line(&mut self.reader, MAX_IPC_LINE_BYTES).await?
                else {
                    bail!("strata-inkling stdout closed before READY handshake");
                };
                let trimmed = raw_line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                match parse_strata_ipc_line(trimmed) {
                    StrataIpcEvent::Info(info) => {
                        info_line = Some(info);
                    }
                    StrataIpcEvent::Ready => {
                        let banner = StrataReadyBanner {
                            info_line,
                            ready_line: trimmed.to_string(),
                            max_context: parse_strata_ready_max_context(trimmed),
                        };
                        self.banner = banner.clone();
                        self.ready = true;
                        return Ok(banner);
                    }
                    StrataIpcEvent::Error { message } => {
                        bail!("strata-inkling failed before READY: {message}");
                    }
                    _ => {}
                }
            }
        };

        tokio::time::timeout(timeout, fut).await.map_err(|_| {
            anyhow::anyhow!("timed out after {timeout:?} waiting for strata-inkling READY")
        })?
    }

    /// Send `HELLO` and return the engine's `HELLO ok ...` capability line.
    pub async fn hello(&mut self, timeout: Duration) -> Result<String> {
        self.send_control_query("HELLO\n", "HELLO ", timeout).await
    }

    /// Send `STATS` and return the engine's `STATS active_slots=...` telemetry line.
    pub async fn stats(&mut self, timeout: Duration) -> Result<String> {
        self.send_control_query("STATS\n", "STATS ", timeout).await
    }

    async fn send_control_query(
        &mut self,
        command: &str,
        expected_prefix: &str,
        timeout: Duration,
    ) -> Result<String> {
        ensure!(
            self.ready && !self.closed,
            "StrataIpcTransport is not ready for commands"
        );
        let fut = async {
            self.write_and_flush(command).await?;
            loop {
                let Some(raw_line) =
                    read_bounded_line(&mut self.reader, MAX_IPC_LINE_BYTES).await?
                else {
                    bail!(
                        "strata-inkling stdout closed while awaiting {} response",
                        expected_prefix.trim()
                    );
                };
                let trimmed = raw_line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if trimmed.starts_with(expected_prefix) || trimmed == expected_prefix.trim() {
                    return Ok(trimmed.to_string());
                }
                if let StrataIpcEvent::Error { message } = parse_strata_ipc_line(trimmed) {
                    bail!("strata-inkling {} error: {message}", expected_prefix.trim());
                }
            }
        };

        tokio::time::timeout(timeout, fut).await.map_err(|_| {
            anyhow::anyhow!(
                "timed out after {timeout:?} waiting for strata-inkling {} response",
                expected_prefix.trim()
            )
        })?
    }

    /// Send a [`StrataIpcGenRequest`] and collect all streamed tokens until `DONE`.
    pub async fn generate(
        &mut self,
        req: &StrataIpcGenRequest,
        timeout: Duration,
    ) -> Result<StrataGenOutput> {
        self.generate_streaming(req, timeout, |_| {}).await
    }

    /// Send a [`StrataIpcGenRequest`], invoking `on_event` for every parsed
    /// [`StrataIpcEvent`] as it arrives, and return the aggregated [`StrataGenOutput`].
    pub async fn generate_streaming<F>(
        &mut self,
        req: &StrataIpcGenRequest,
        timeout: Duration,
        mut on_event: F,
    ) -> Result<StrataGenOutput>
    where
        F: FnMut(&StrataIpcEvent),
    {
        ensure!(
            self.ready && !self.closed,
            "StrataIpcTransport is not ready; complete READY handshake before generating"
        );
        ensure!(
            !req.prompt_tokens.is_empty(),
            "Strata GEN request requires at least one prompt token"
        );
        ensure!(
            req.temperature.is_finite() && req.temperature >= 0.0,
            "Strata GEN request temperature must be finite and non-negative"
        );
        ensure!(
            req.top_p.is_finite() && req.top_p > 0.0 && req.top_p <= 1.0,
            "Strata GEN request top_p must be finite and within (0.0, 1.0]"
        );

        let cmd_line = encode_strata_gen_command(req);
        let fut = async {
            self.write_and_flush(&cmd_line).await?;

            let mut token_ids = Vec::with_capacity(req.max_tokens.min(1024));
            let mut raw_events = Vec::new();

            loop {
                let Some(raw_line) =
                    read_bounded_line(&mut self.reader, MAX_IPC_LINE_BYTES).await?
                else {
                    bail!(
                        "strata-inkling stdout closed before DONE (received {} tokens)",
                        token_ids.len()
                    );
                };
                let trimmed = raw_line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let event = parse_strata_ipc_line(trimmed);
                on_event(&event);
                raw_events.push(event.clone());

                match event {
                    StrataIpcEvent::Token { token_id } => {
                        token_ids.push(token_id);
                    }
                    StrataIpcEvent::Done { finish_reason } => {
                        return Ok(StrataGenOutput {
                            token_ids,
                            finish_reason,
                            raw_events,
                        });
                    }
                    StrataIpcEvent::Error { message } => {
                        bail!("strata-inkling generation error: {message}");
                    }
                    StrataIpcEvent::Info(_)
                    | StrataIpcEvent::Ready
                    | StrataIpcEvent::PrefillProgress { .. }
                    | StrataIpcEvent::Unknown(_) => {}
                }
            }
        };

        tokio::time::timeout(timeout, fut).await.map_err(|_| {
            anyhow::anyhow!("timed out after {timeout:?} waiting for strata-inkling generation")
        })?
    }

    /// Send `STOP` to abort an in-flight single-slot `GEN` generation.
    pub async fn send_stop(&mut self) -> Result<()> {
        ensure!(
            self.ready && !self.closed,
            "StrataIpcTransport is not ready"
        );
        self.write_and_flush("STOP\n").await
    }

    /// Send `QUIT`, flush, and close the outbound stdin stream cleanly.
    pub async fn send_quit(&mut self) -> Result<()> {
        if self.closed {
            return Ok(());
        }
        self.closed = true;
        self.ready = false;
        let write_res = self.write_and_flush("QUIT\n").await;
        let shutdown_res = self.writer.shutdown().await;
        write_res?;
        shutdown_res.context("closing Strata IPC stdin")?;
        Ok(())
    }

    async fn write_and_flush(&mut self, line: &str) -> Result<()> {
        self.writer
            .write_all(line.as_bytes())
            .await
            .context("writing command to Strata IPC stdin")?;
        self.writer
            .flush()
            .await
            .context("flushing command to Strata IPC stdin")?;
        Ok(())
    }
}

/// Async pure-Rust client managing a `strata-inkling --serve` child process.
///
/// Field declaration order is load-bearing for Drop safety: `transport` closes
/// pipes first, `pg_guard` SIGKILLs the dedicated Unix process group while
/// `child` is still unreaped (pinning the PGID), and `child` (`kill_on_drop`)
/// cleans up the direct child last.
pub struct StrataServeClient {
    transport: StrataIpcTransport<ChildStdin, ChildStdout>,
    banner: StrataReadyBanner,
    stderr_drain: Option<tokio::task::JoinHandle<Vec<u8>>>,
    pg_guard: ProcessGroupGuard,
    child: Child,
}

impl StrataServeClient {
    /// Spawn `binary` with explicit `args` and `extra_env` in a sanitized GPU
    /// environment inside its own Unix process group, then wait up to
    /// `ready_timeout` for the `READY` handshake.
    ///
    /// On handshake failure, timeout, or future cancellation, the entire child
    /// process group is terminated immediately with no leaked background tasks.
    pub async fn spawn(
        binary: impl AsRef<Path>,
        args: &[String],
        extra_env: &[(String, String)],
        ready_timeout: Duration,
    ) -> Result<Self> {
        let binary = binary.as_ref();

        let mut cmd = Command::new(binary);
        cmd.sanitized_gpu_env();
        cmd.args(args);
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        #[cfg(unix)]
        cmd.process_group(0);
        cmd.kill_on_drop(true);
        cmd.stdin(Stdio::piped());
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());

        // On Linux, a concurrent sibling `fork()` in the same process can briefly
        // hold a newly-written executable's write FD open across `execve()`,
        // triggering transient `ETXTBSY` (`ExecutableFileBusy`). Retry briefly.
        let mut child = {
            let mut attempt = 0u32;
            loop {
                match cmd.spawn() {
                    Ok(child) => break child,
                    Err(err)
                        if err.kind() == std::io::ErrorKind::ExecutableFileBusy && attempt < 5 =>
                    {
                        attempt += 1;
                        tokio::time::sleep(Duration::from_millis(10 * u64::from(attempt))).await;
                    }
                    Err(err) => {
                        return Err(err).with_context(|| {
                            format!("spawning strata-inkling worker at {}", binary.display())
                        });
                    }
                }
            }
        };
        let pg_guard = ProcessGroupGuard::new(child.id());

        let stdin = child
            .stdin
            .take()
            .context("strata-inkling child missing piped stdin")?;
        let stdout = child
            .stdout
            .take()
            .context("strata-inkling child missing piped stdout")?;
        let stderr = child
            .stderr
            .take()
            .context("strata-inkling child missing piped stderr")?;

        let stderr_drain = Some(tokio::spawn(drain_capped(stderr, MAX_STDERR_BYTES)));
        let transport = StrataIpcTransport::new(stdin, stdout);

        let mut client = Self {
            transport,
            banner: StrataReadyBanner::default(),
            stderr_drain,
            pg_guard,
            child,
        };

        match client.transport.wait_ready(ready_timeout).await {
            Ok(banner) => {
                client.banner = banner;
                Ok(client)
            }
            Err(err) => {
                // Terminate the worker group while leader is unreaped, reap the
                // child, and attach any bounded stderr snippet for diagnostics.
                client.pg_guard.kill();
                let _ = client.child.kill().await;
                let _ = client.child.wait().await;
                client.pg_guard.disarm();
                let stderr_snippet = client
                    .collect_stderr_snippet(Duration::from_millis(150))
                    .await;
                if stderr_snippet.is_empty() {
                    Err(err)
                } else {
                    Err(err.context(format!("strata-inkling stderr: {stderr_snippet}")))
                }
            }
        }
    }

    /// Spawn a `strata-inkling --serve` worker directly from a cohort
    /// [`EngineExecutionPlan`], verifying that `plan.family` is
    /// [`RuntimeFamily::StrataInkling`].
    pub async fn spawn_from_plan(
        binary: impl AsRef<Path>,
        plan: &EngineExecutionPlan,
        ready_timeout: Duration,
    ) -> Result<Self> {
        ensure!(
            plan.family == RuntimeFamily::StrataInkling,
            "cannot spawn StrataServeClient from `{}` execution plan (expected `strata-inkling`)",
            plan.family.as_str()
        );
        Self::spawn(binary, &plan.server_args, &plan.extra_env, ready_timeout).await
    }

    /// Startup metadata and `READY` handshake banner emitted by the worker.
    pub fn banner(&self) -> &StrataReadyBanner {
        &self.banner
    }

    /// OS process ID of the live worker, if not yet reaped.
    pub fn pid(&self) -> Option<u32> {
        self.child.id()
    }

    /// Query the live worker with `HELLO` and return its `HELLO ok ...` line.
    pub async fn hello(&mut self, timeout: Duration) -> Result<String> {
        self.transport.hello(timeout).await
    }

    /// Query the live worker with `STATS` and return its `STATS ...` telemetry line.
    pub async fn stats(&mut self, timeout: Duration) -> Result<String> {
        self.transport.stats(timeout).await
    }

    /// Execute one generation request and collect all streamed token IDs and events.
    pub async fn generate(
        &mut self,
        req: &StrataIpcGenRequest,
        timeout: Duration,
    ) -> Result<StrataGenOutput> {
        self.transport.generate(req, timeout).await
    }

    /// Execute one generation request while invoking `on_event` for each incoming
    /// [`StrataIpcEvent`] frame as it streams from stdout.
    pub async fn generate_streaming<F>(
        &mut self,
        req: &StrataIpcGenRequest,
        timeout: Duration,
        on_event: F,
    ) -> Result<StrataGenOutput>
    where
        F: FnMut(&StrataIpcEvent),
    {
        self.transport
            .generate_streaming(req, timeout, on_event)
            .await
    }

    /// Send `STOP` to cancel an in-flight generation on the active `GEN` slot.
    pub async fn stop_generation(&mut self) -> Result<()> {
        self.transport.send_stop().await
    }

    /// Cleanly shut down the worker by sending `QUIT`, closing stdin, and
    /// waiting up to `grace` for exit. If the worker does not exit within
    /// `grace`, the entire process group is forcibly killed and reaped.
    pub async fn shutdown(mut self, grace: Duration) -> Result<Option<ExitStatus>> {
        let _ = self.transport.send_quit().await;

        let exit_probe =
            tokio::time::timeout(grace, wait_for_exit_without_reaping(&mut self.child)).await;

        let status = match exit_probe {
            Ok(Ok(Some(status))) => {
                let _ = self
                    .collect_stderr_snippet(Duration::from_millis(200))
                    .await;
                self.pg_guard.disarm();
                Some(status)
            }
            Ok(Ok(None)) => {
                // Unix: direct child exited and stays unreaped until stderr
                // drains (proving no descendant holds the pipe) or group kill.
                let drained = self.finish_stderr_drain(Duration::from_millis(200)).await;
                if !drained {
                    self.pg_guard.kill();
                }
                let status = self.child.wait().await.ok();
                self.pg_guard.disarm();
                status
            }
            Ok(Err(_)) | Err(_) => {
                self.pg_guard.kill();
                let _ = self.child.kill().await;
                let status = self.child.wait().await.ok();
                self.pg_guard.disarm();
                self.abort_stderr_drain();
                status
            }
        };

        Ok(status)
    }

    async fn finish_stderr_drain(&mut self, timeout: Duration) -> bool {
        let Some(mut handle) = self.stderr_drain.take() else {
            return true;
        };
        if tokio::time::timeout(timeout, &mut handle).await.is_ok() {
            true
        } else {
            handle.abort();
            false
        }
    }

    async fn collect_stderr_snippet(&mut self, timeout: Duration) -> String {
        let Some(mut handle) = self.stderr_drain.take() else {
            return String::new();
        };
        match tokio::time::timeout(timeout, &mut handle).await {
            Ok(Ok(bytes)) => String::from_utf8_lossy(&bytes).trim().to_string(),
            Ok(Err(_)) => String::new(),
            Err(_) => {
                handle.abort();
                String::new()
            }
        }
    }

    fn abort_stderr_drain(&mut self) {
        if let Some(handle) = self.stderr_drain.take() {
            handle.abort();
        }
    }
}

impl Drop for StrataServeClient {
    fn drop(&mut self) {
        self.abort_stderr_drain();
        // `pg_guard` drops right after `Drop::drop` (and before `child`), sending
        // SIGKILL to the process group if `shutdown()` did not already disarm it.
    }
}
