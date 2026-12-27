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

/// Best-effort timeout for writing `STOP\n` on timeout / cap cleanup.
const STOP_WRITE_TIMEOUT: Duration = Duration::from_millis(50);

/// Brief bounded drain window for `DONE` after sending `STOP\n` on timeout/cap breach.
const STOP_DRAIN_GRACE: Duration = Duration::from_millis(100);

/// Grace period for `DONE` after `req.max_tokens` is reached and `STOP\n` is sent.
const MAX_TOKENS_STOP_GRACE: Duration = Duration::from_millis(250);

/// Upper cap on `raw_events` retained for a single `GEN` request.
const MAX_RAW_EVENTS_CAP: usize = 16_384;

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

/// Extract `--max-context <N>` or `--max-context=<N>` from worker CLI arguments, if present.
fn parse_requested_max_context_from_args(args: &[String]) -> Option<usize> {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let trimmed = arg.trim();
        if trimmed == "--max-context" {
            if let Some(val) = iter.next() {
                if let Ok(parsed) = val.trim().parse::<usize>() {
                    if parsed > 0 {
                        return Some(parsed);
                    }
                }
            }
        } else if let Some(val) = trimmed.strip_prefix("--max-context=") {
            if let Ok(parsed) = val.trim().parse::<usize>() {
                if parsed > 0 {
                    return Some(parsed);
                }
            }
        }
    }
    None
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

    /// True once a `READY <max_context> ...` handshake with a positive
    /// `max_context` succeeded and `QUIT` has not been sent.
    pub fn is_ready(&self) -> bool {
        self.ready && !self.closed && self.banner.max_context.is_some_and(|ctx| ctx > 0)
    }

    /// Handshake banner recorded during [`Self::wait_ready`].
    pub fn banner(&self) -> &StrataReadyBanner {
        &self.banner
    }

    /// Wait for the `strata-inkling --serve` `READY` handshake up to `timeout`.
    ///
    /// Records any preceding `INFO engine=...` line into [`StrataReadyBanner`],
    /// requires a positive integer `max_context` on the `READY` line, and fails
    /// immediately if the worker omits `max_context`, emits `ERR ...`, or
    /// closes stdout before announcing `READY`.
    pub async fn wait_ready(&mut self, timeout: Duration) -> Result<StrataReadyBanner> {
        self.wait_ready_with_min_context(timeout, None).await
    }

    /// Wait for `READY <max_context> ...` up to `timeout` and verify both that
    /// `max_context > 0` and (when `min_context` is `Some(req)`) `max_context >= req`.
    pub async fn wait_ready_with_min_context(
        &mut self,
        timeout: Duration,
        min_context: Option<usize>,
    ) -> Result<StrataReadyBanner> {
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
                        let max_context = parse_strata_ready_max_context(trimmed);
                        let banner = StrataReadyBanner {
                            info_line,
                            ready_line: trimmed.to_string(),
                            max_context,
                        };
                        self.banner = banner.clone();
                        let Some(actual_ctx) = max_context.filter(|&c| c > 0) else {
                            self.ready = false;
                            bail!(
                                "strata-inkling READY banner `{trimmed}` omitted a positive max_context window"
                            );
                        };
                        if let Some(required_ctx) = min_context {
                            if actual_ctx < required_ctx {
                                self.ready = false;
                                bail!(
                                    "strata-inkling READY max_context ({actual_ctx}) is smaller than requested context_length ({required_ctx})"
                                );
                            }
                        }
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
        enum ControlOutcome {
            Ok(String),
            ProtocolErr(anyhow::Error),
            FatalDesync {
                err: anyhow::Error,
                attempt_stop: bool,
            },
        }

        ensure!(
            self.ready && !self.closed,
            "StrataIpcTransport is not ready for commands"
        );

        let outcome = tokio::time::timeout(timeout, async {
            if let Err(err) = self.write_and_flush(command).await {
                self.ready = false;
                self.closed = true;
                return ControlOutcome::FatalDesync {
                    err,
                    attempt_stop: false,
                };
            }
            loop {
                match read_bounded_line(&mut self.reader, MAX_IPC_LINE_BYTES).await {
                    Err(err) => {
                        self.ready = false;
                        return ControlOutcome::FatalDesync {
                            err,
                            attempt_stop: true,
                        };
                    }
                    Ok(None) => {
                        self.ready = false;
                        self.closed = true;
                        return ControlOutcome::FatalDesync {
                            err: anyhow::anyhow!(
                                "strata-inkling stdout closed while awaiting {} response",
                                expected_prefix.trim()
                            ),
                            attempt_stop: false,
                        };
                    }
                    Ok(Some(raw_line)) => {
                        let trimmed = raw_line.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        if trimmed.starts_with(expected_prefix) || trimmed == expected_prefix.trim()
                        {
                            return ControlOutcome::Ok(trimmed.to_string());
                        }
                        if let StrataIpcEvent::Error { message } = parse_strata_ipc_line(trimmed) {
                            return ControlOutcome::ProtocolErr(anyhow::anyhow!(
                                "strata-inkling {} error: {message}",
                                expected_prefix.trim()
                            ));
                        }
                    }
                }
            }
        })
        .await;

        match outcome {
            Ok(ControlOutcome::Ok(line)) => Ok(line),
            Ok(ControlOutcome::ProtocolErr(err)) => Err(err),
            Ok(ControlOutcome::FatalDesync { err, attempt_stop }) => {
                self.ready = false;
                self.invalidate_and_best_effort_stop(attempt_stop).await;
                Err(err)
            }
            Err(_) => {
                self.ready = false;
                self.invalidate_and_best_effort_stop(true).await;
                bail!(
                    "timed out after {timeout:?} waiting for strata-inkling {} response",
                    expected_prefix.trim()
                )
            }
        }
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
        enum GenOutcome {
            Done(StrataGenOutput),
            ProtocolErr(anyhow::Error),
            FatalDesync {
                err: anyhow::Error,
                attempt_stop: bool,
            },
        }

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

        let token_cap = req.max_tokens.max(1);
        let raw_events_cap = token_cap.saturating_add(64).clamp(64, MAX_RAW_EVENTS_CAP);
        let cmd_line = encode_strata_gen_command(req);

        let outcome = tokio::time::timeout(timeout, async {
            if let Err(err) = self.write_and_flush(&cmd_line).await {
                self.ready = false;
                self.closed = true;
                return GenOutcome::FatalDesync {
                    err,
                    attempt_stop: false,
                };
            }

            let mut token_ids = Vec::with_capacity(token_cap.min(1024));
            let mut raw_events = Vec::with_capacity(raw_events_cap.min(1088));

            loop {
                let raw_line = match read_bounded_line(&mut self.reader, MAX_IPC_LINE_BYTES).await {
                    Err(err) => {
                        self.ready = false;
                        return GenOutcome::FatalDesync {
                            err,
                            attempt_stop: true,
                        };
                    }
                    Ok(None) => {
                        self.ready = false;
                        self.closed = true;
                        return GenOutcome::FatalDesync {
                            err: anyhow::anyhow!(
                                "strata-inkling stdout closed before DONE (received {} tokens)",
                                token_ids.len()
                            ),
                            attempt_stop: false,
                        };
                    }
                    Ok(Some(line)) => line,
                };
                let trimmed = raw_line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let event = parse_strata_ipc_line(trimmed);

                match &event {
                    StrataIpcEvent::Token { token_id } => {
                        if token_ids.len() < token_cap {
                            on_event(&event);
                            if raw_events.len() < raw_events_cap {
                                raw_events.push(event.clone());
                            }
                            token_ids.push(*token_id);
                        }

                        if token_ids.len() >= token_cap {
                            let done_already_buffered = {
                                let buffered =
                                    std::str::from_utf8(self.reader.buffer()).unwrap_or("");
                                let next_trimmed = buffered.trim_start();
                                next_trimmed.starts_with("DONE")
                                    || next_trimmed.starts_with("BDONE")
                            };
                            if !done_already_buffered {
                                if let Err(err) = self.write_and_flush("STOP\n").await {
                                    self.ready = false;
                                    self.closed = true;
                                    return GenOutcome::FatalDesync {
                                        err,
                                        attempt_stop: false,
                                    };
                                }
                                let drain = tokio::time::timeout(MAX_TOKENS_STOP_GRACE, async {
                                    loop {
                                        match read_bounded_line(
                                            &mut self.reader,
                                            MAX_IPC_LINE_BYTES,
                                        )
                                        .await
                                        {
                                            Err(err) => {
                                                self.ready = false;
                                                return GenOutcome::FatalDesync {
                                                    err,
                                                    attempt_stop: false,
                                                };
                                            }
                                            Ok(None) => {
                                                self.ready = false;
                                                self.closed = true;
                                                return GenOutcome::FatalDesync {
                                                    err: anyhow::anyhow!(
                                                        "strata-inkling stdout closed before DONE after max_tokens ({token_cap}) STOP"
                                                    ),
                                                    attempt_stop: false,
                                                };
                                            }
                                            Ok(Some(dline)) => {
                                                let dtrim = dline.trim();
                                                if dtrim.is_empty() {
                                                    continue;
                                                }
                                                let dev = parse_strata_ipc_line(dtrim);
                                                match dev {
                                                    StrataIpcEvent::Token { .. } => {
                                                        // Enforce hard `token_cap`: discard in-flight extra tokens.
                                                    }
                                                    StrataIpcEvent::Done { finish_reason } => {
                                                        let done_ev = StrataIpcEvent::Done {
                                                            finish_reason: finish_reason.clone(),
                                                        };
                                                        on_event(&done_ev);
                                                        if raw_events.len() < raw_events_cap {
                                                            raw_events.push(done_ev);
                                                        }
                                                        return GenOutcome::Done(StrataGenOutput {
                                                            token_ids: std::mem::take(
                                                                &mut token_ids,
                                                            ),
                                                            finish_reason,
                                                            raw_events: std::mem::take(
                                                                &mut raw_events,
                                                            ),
                                                        });
                                                    }
                                                    StrataIpcEvent::Error { message } => {
                                                        let err_ev = StrataIpcEvent::Error {
                                                            message: message.clone(),
                                                        };
                                                        on_event(&err_ev);
                                                        return GenOutcome::ProtocolErr(
                                                            anyhow::anyhow!(
                                                                "strata-inkling generation error: {message}"
                                                            ),
                                                        );
                                                    }
                                                    other => {
                                                        on_event(&other);
                                                        if raw_events.len() < raw_events_cap {
                                                            raw_events.push(other);
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                })
                                .await;

                                return match drain {
                                    Ok(done_or_err) => done_or_err,
                                    Err(_) => {
                                        self.ready = false;
                                        self.closed = true;
                                        GenOutcome::FatalDesync {
                                            err: anyhow::anyhow!(
                                                "strata-inkling did not emit DONE within {MAX_TOKENS_STOP_GRACE:?} after reaching max_tokens ({token_cap})"
                                            ),
                                            attempt_stop: false,
                                        }
                                    }
                                };
                            }
                        }
                    }
                    StrataIpcEvent::Done { finish_reason } => {
                        on_event(&event);
                        if raw_events.len() < raw_events_cap {
                            raw_events.push(event.clone());
                        }
                        return GenOutcome::Done(StrataGenOutput {
                            token_ids,
                            finish_reason: finish_reason.clone(),
                            raw_events,
                        });
                    }
                    StrataIpcEvent::Error { message } => {
                        on_event(&event);
                        return GenOutcome::ProtocolErr(anyhow::anyhow!(
                            "strata-inkling generation error: {message}"
                        ));
                    }
                    StrataIpcEvent::Info(_)
                    | StrataIpcEvent::Ready
                    | StrataIpcEvent::PrefillProgress { .. }
                    | StrataIpcEvent::Unknown(_) => {
                        on_event(&event);
                        if raw_events.len() < raw_events_cap {
                            raw_events.push(event);
                        }
                    }
                }
            }
        })
        .await;

        match outcome {
            Ok(GenOutcome::Done(out)) => Ok(out),
            Ok(GenOutcome::ProtocolErr(err)) => Err(err),
            Ok(GenOutcome::FatalDesync { err, attempt_stop }) => {
                self.ready = false;
                self.invalidate_and_best_effort_stop(attempt_stop).await;
                Err(err)
            }
            Err(_) => {
                self.ready = false;
                self.invalidate_and_best_effort_stop(true).await;
                bail!("timed out after {timeout:?} waiting for strata-inkling generation")
            }
        }
    }

    async fn invalidate_and_best_effort_stop(&mut self, attempt_stop: bool) {
        self.ready = false;
        if attempt_stop && !self.closed {
            let wrote = tokio::time::timeout(STOP_WRITE_TIMEOUT, self.write_and_flush("STOP\n"))
                .await
                .is_ok_and(|r| r.is_ok());
            if wrote {
                let _ = tokio::time::timeout(STOP_DRAIN_GRACE, async {
                    while let Ok(Some(line)) =
                        read_bounded_line(&mut self.reader, MAX_IPC_LINE_BYTES).await
                    {
                        let trimmed = line.trim();
                        if matches!(
                            parse_strata_ipc_line(trimmed),
                            StrataIpcEvent::Done { .. } | StrataIpcEvent::Error { .. }
                        ) {
                            break;
                        }
                    }
                })
                .await;
            }
        }
        self.closed = true;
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
    required_context: Option<usize>,
    stderr_drain: Option<tokio::task::JoinHandle<Vec<u8>>>,
    reaped_status: Option<ExitStatus>,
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
        let min_ctx = parse_requested_max_context_from_args(args);
        Self::spawn_with_min_context(binary, args, extra_env, ready_timeout, min_ctx).await
    }

    async fn spawn_with_min_context(
        binary: impl AsRef<Path>,
        args: &[String],
        extra_env: &[(String, String)],
        ready_timeout: Duration,
        required_context: Option<usize>,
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
        let pg_guard = match ProcessGroupGuard::try_from_tokio_child(&mut child) {
            Ok(guard) => guard,
            Err(err) => {
                let _ = child.kill().await;
                let _ = tokio::time::timeout(Duration::from_secs(1), child.wait()).await;
                return Err(anyhow::Error::new(err)).with_context(|| {
                    format!(
                        "establishing process containment for strata-inkling worker at {}",
                        binary.display()
                    )
                });
            }
        };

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
            required_context,
            stderr_drain,
            reaped_status: None,
            pg_guard,
            child,
        };

        match client
            .transport
            .wait_ready_with_min_context(ready_timeout, required_context)
            .await
        {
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
    /// [`EngineExecutionPlan`], verifying both that `plan.family` is
    /// [`RuntimeFamily::StrataInkling`] and that the worker's `READY` banner
    /// reports `max_context >= plan.context_length`.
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
        let arg_ctx = parse_requested_max_context_from_args(&plan.server_args).unwrap_or(0);
        let required_ctx = plan.context_length.max(arg_ctx);
        Self::spawn_with_min_context(
            binary,
            &plan.server_args,
            &plan.extra_env,
            ready_timeout,
            (required_ctx > 0).then_some(required_ctx),
        )
        .await
    }

    /// Startup metadata and `READY` handshake banner emitted by the worker.
    pub fn banner(&self) -> &StrataReadyBanner {
        &self.banner
    }

    /// Verified live `max_context` window reported on the worker's `READY` banner.
    pub fn max_context(&self) -> Option<usize> {
        self.banner.max_context
    }

    /// True while the IPC session is synchronized, ready for commands, and its
    /// `READY` banner reported a positive `max_context` meeting any requested
    /// plan/CLI context window (`AGENTS.md` Rule 3).
    pub fn is_ready(&self) -> bool {
        self.transport.is_ready()
            && self.banner.max_context.is_some_and(|actual| {
                actual > 0
                    && self
                        .required_context
                        .is_none_or(|required| actual >= required)
            })
    }

    /// OS process ID of the live worker, if not yet reaped.
    pub fn pid(&self) -> Option<u32> {
        self.child.id()
    }

    /// Query the live worker with `HELLO` and return its `HELLO ok ...` line.
    pub async fn hello(&mut self, timeout: Duration) -> Result<String> {
        let res = self.transport.hello(timeout).await;
        if !self.transport.is_ready() {
            self.force_terminate_worker().await;
        }
        res
    }

    /// Query the live worker with `STATS` and return its `STATS ...` telemetry line.
    pub async fn stats(&mut self, timeout: Duration) -> Result<String> {
        let res = self.transport.stats(timeout).await;
        if !self.transport.is_ready() {
            self.force_terminate_worker().await;
        }
        res
    }

    /// Execute one generation request and collect all streamed token IDs and events.
    pub async fn generate(
        &mut self,
        req: &StrataIpcGenRequest,
        timeout: Duration,
    ) -> Result<StrataGenOutput> {
        let res = self.transport.generate(req, timeout).await;
        if !self.transport.is_ready() {
            self.force_terminate_worker().await;
        }
        res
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
        let res = self
            .transport
            .generate_streaming(req, timeout, on_event)
            .await;
        if !self.transport.is_ready() {
            self.force_terminate_worker().await;
        }
        res
    }

    /// Send `STOP` to cancel an in-flight generation on the active `GEN` slot.
    pub async fn stop_generation(&mut self) -> Result<()> {
        self.transport.send_stop().await
    }

    /// Force-kill and reap the child process group immediately when the IPC
    /// transport has become desynchronized (timeout, premature EOF, or cap breach).
    async fn force_terminate_worker(&mut self) {
        self.transport.ready = false;
        self.transport.closed = true;
        let _ = tokio::time::timeout(STOP_WRITE_TIMEOUT, self.transport.writer.shutdown()).await;
        if self.child.id().is_some() {
            self.pg_guard.kill();
            let _ = self.child.kill().await;
            self.reaped_status = self.child.wait().await.ok();
        }
        self.pg_guard.disarm();
        self.abort_stderr_drain();
    }

    /// Cleanly shut down the worker by sending `QUIT`, closing stdin, and
    /// waiting up to `grace` for exit. If the worker does not exit within
    /// `grace`, the entire process group is forcibly killed and reaped.
    pub async fn shutdown(mut self, grace: Duration) -> Result<Option<ExitStatus>> {
        if self.child.id().is_none() {
            self.pg_guard.disarm();
            self.abort_stderr_drain();
            return Ok(self.reaped_status);
        }

        let _ = self.transport.send_quit().await;

        let exit_probe =
            tokio::time::timeout(grace, wait_for_exit_without_reaping(&mut self.child)).await;

        let status = match exit_probe {
            Ok(Ok(Some(status))) => {
                let drained = self.finish_stderr_drain(Duration::from_millis(200)).await;
                if !drained
                    || self
                        .pg_guard
                        .has_active_job_processes_after_grace(Duration::from_millis(150))
                {
                    let _ = self.pg_guard.kill_and_wait_bounded(Duration::from_secs(1));
                    self.pg_guard.kill();
                } else {
                    self.pg_guard.disarm();
                }
                Some(status)
            }
            Ok(Ok(None)) => {
                // Unix: direct child exited and stays unreaped until stderr
                // drains (proving no descendant holds the pipe) or group kill.
                let drained = self.finish_stderr_drain(Duration::from_millis(200)).await;
                let lingering_job = self
                    .pg_guard
                    .has_active_job_processes_after_grace(Duration::from_millis(150));
                if !drained || lingering_job {
                    let _ = self.pg_guard.kill_and_wait_bounded(Duration::from_secs(1));
                    self.pg_guard.kill();
                }
                let status = self.child.wait().await.ok();
                if drained && !lingering_job {
                    self.pg_guard.disarm();
                }
                status
            }
            Ok(Err(_)) | Err(_) => {
                self.pg_guard.kill();
                let _ = self.child.kill().await;
                let status = self.child.wait().await.ok();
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
