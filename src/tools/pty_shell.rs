//! PTY-based interactive shell sessions.
//!
//! Provides persistent shell sessions that survive across multiple tool
//! invocations, unlike the one-shot [`ShellExec`](super::shell_exec::ShellExec).
//! Each session maintains a child shell process with piped stdin/stdout/stderr
//! and uses a private control channel to detect when a command has finished.

use super::Tool;
use crate::config::SafetyConfig;
use crate::tools::file::{resolve_safety_config, validate_tool_path};
use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use regex::Regex;
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};
#[cfg(not(unix))]
use tokio::io::AsyncRead;
#[cfg(unix)]
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
use tokio::io::{AsyncReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{Mutex, RwLock};
use uuid::Uuid;

/// Descriptor inherited only by the trusted session shell. User commands
/// explicitly close it, so their stdout cannot forge completion.
#[cfg(unix)]
const CONTROL_FD: std::os::fd::RawFd = 3;

/// Maximum output size returned per command (bytes).
const MAX_OUTPUT_BYTES: usize = 32_768;

/// Maximum number of stderr lines retained per command (head+tail).
const MAX_STDERR_LINES: usize = 500;

/// Maximum number of concurrent sessions.
const MAX_SESSIONS: usize = 5;

/// Idle timeout after which a session is automatically cleaned up.
const IDLE_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// Minimum interval between commands on a single session (rate limit).
const MIN_COMMAND_INTERVAL: Duration = Duration::from_secs(1);

/// Maximum command length in characters.
const MAX_COMMAND_LENGTH: usize = 10_000;

/// Regex for stripping ANSI escape codes from output.
static ANSI_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\x1b\[[0-9;]*[a-zA-Z]|\x1b\].*?\x07|\x1b\[.*?[@-~]")
        .expect("ANSI regex pattern is valid")
});

/// Global session store.
type SharedPtySession = Arc<Mutex<PtySession>>;
static SESSIONS: LazyLock<Arc<RwLock<HashMap<String, SharedPtySession>>>> =
    LazyLock::new(|| Arc::new(RwLock::new(HashMap::new())));

/// A persistent interactive shell session backed by a child process with
/// piped stdin, stdout, and stderr.
pub struct PtySession {
    /// The child shell process.
    child: Child,
    /// Process-group id of the session, captured at spawn.
    ///
    /// On unix the child is spawned with `process_group(0)`, making it the
    /// leader of its own group, so the pgid equals the child's pid. We keep it
    /// separately from the [`Child`] handle because `Child::id()` returns
    /// `None` once the direct shell has been reaped — at which point surviving
    /// background descendants of the group would become unreachable for
    /// cleanup (see [`PtySession::kill_process_group`]).
    #[cfg(unix)]
    pgid: Option<u32>,
    /// Windows Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` + `TerminateJobObject`)
    /// guarding the session shell and any descendants it spawns (`P1.7`).
    #[cfg(not(unix))]
    session_guard: crate::tools::process_guard::ProcessGroupGuard,
    /// Writer to the child's stdin. On unix this is the trusted supervisor's
    /// script stream: a socket rather than a pipe, because a same-UID command
    /// can reopen a pipe for writing through `/proc/<pid>/fd` and queue its
    /// own script (including a replacement supervisor) behind the running
    /// command, while `open()` on a socket fails with `ENXIO`.
    #[cfg(unix)]
    stdin: tokio::net::UnixStream,
    #[cfg(not(unix))]
    stdin: tokio::process::ChildStdin,
    /// Buffered reader for the child's stdout.
    stdout: BufReader<tokio::process::ChildStdout>,
    /// Buffered reader for the child's stderr.
    stderr: BufReader<tokio::process::ChildStderr>,
    /// Private completion channel. Only the parent session shell owns the
    /// write end; every user-command child receives it closed.
    #[cfg(unix)]
    control: BufReader<tokio::net::UnixStream>,
    /// Shell executable reused for isolated per-command child shells.
    shell_path: String,
    /// Trusted, validated working directory carried between commands.
    cwd: std::path::PathBuf,
    /// Pinned `(path, st_dev, st_ino)` identity of `cwd` on Unix to defeat symlink/directory swaps.
    #[cfg(unix)]
    cwd_identity: Option<(std::path::PathBuf, u64, u64)>,
    /// Path policy used for persistent `cd` state transitions.
    safety_config: SafetyConfig,
    /// Last time a command was sent.
    last_command_at: Instant,
    /// Session creation time (for diagnostics).
    created_at: Instant,
    /// Last time any activity occurred (for idle timeout).
    last_activity: Instant,
    /// Terminal dimensions (informational only; no real PTY resize).
    cols: u16,
    rows: u16,
    /// Snapshot of the last command's combined output so `action: "read"` can
    /// inspect the latest terminal buffer even on non-Unix per-command spawns,
    /// preserving truncation honesty and byte counts.
    last_output: CapturedReadSnapshot,
}

fn ensure_host_pty_allowed_in_current_sandbox_mode() -> Result<()> {
    if crate::tools::shell_exec::is_container_sandbox_enabled() {
        bail!(
            "pty_shell is disabled while container sandbox mode is active \
             (--sandbox, /sandbox on, or SELFWARE_SANDBOX=1) because persistent \
             PTY sessions execute on the host; use shell_exec to run commands \
             inside the isolated container sandbox"
        );
    }
    Ok(())
}

#[cfg_attr(all(unix, not(test)), allow(dead_code))]
fn prepare_pty_shell_launch_cwd(
    shell_path: &str,
    resolved_cwd: &std::path::Path,
    is_windows: bool,
) -> Result<std::path::PathBuf> {
    if is_windows && crate::tools::workspace_root::is_windows_cmd_exe_shell(shell_path) {
        return crate::tools::workspace_root::prepare_windows_cmd_exe_workdir(resolved_cwd)
            .map_err(anyhow::Error::msg);
    }
    Ok(resolved_cwd.to_path_buf())
}

fn resolve_initial_pty_cwd(
    cwd: Option<&str>,
    safety_config: &SafetyConfig,
) -> Result<std::path::PathBuf> {
    let canon_ws = crate::tools::workspace_root::current_path()
        .canonicalize()
        .context("Failed to resolve PTY workspace root")?;
    if !canon_ws.is_dir() {
        bail!(
            "PTY workspace root is not a directory: {}",
            canon_ws.display()
        );
    }
    let Some(raw) = cwd else {
        return Ok(crate::tools::workspace_root::simplify_windows_verbatim_path(&canon_ws));
    };
    if raw.trim().is_empty() {
        bail!("PTY cwd must not be empty");
    }
    if raw.contains('\0') {
        bail!("PTY cwd contains null bytes");
    }
    let raw_path = std::path::Path::new(raw);
    if raw_path
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        bail!("PTY cwd must not contain path traversal (..): {raw}");
    }
    if crate::safety::source_context::path_contains_private_discovery_state(raw_path) {
        bail!("PTY cwd must not enter private or VCS directory: {raw}");
    }
    let candidate = if raw_path.is_absolute() {
        raw_path.to_path_buf()
    } else {
        canon_ws.join(raw_path)
    };
    let candidate_display = candidate.to_string_lossy();
    validate_tool_path(&candidate_display, safety_config)
        .with_context(|| format!("PTY cwd target rejected: {raw}"))?;
    let canonical = candidate
        .canonicalize()
        .with_context(|| format!("PTY cwd target does not exist: {raw}"))?;
    if !canonical.is_dir() {
        bail!("PTY cwd target is not a directory: {}", canonical.display());
    }
    if !canonical.starts_with(&canon_ws) {
        bail!(
            "PTY cwd '{}' resolves outside workspace root '{}'",
            raw,
            canon_ws.display()
        );
    }
    if let Ok(rel) = canonical.strip_prefix(&canon_ws) {
        if crate::safety::source_context::path_contains_private_discovery_state(rel) {
            bail!(
                "PTY cwd '{}' resolves inside a private or VCS directory",
                canonical.display()
            );
        }
    }
    let canonical_display = canonical.to_string_lossy();
    validate_tool_path(&canonical_display, safety_config).with_context(|| {
        format!("PTY cwd target rejected after resolving links: {canonical_display}")
    })?;
    Ok(crate::tools::workspace_root::simplify_windows_verbatim_path(&canonical))
}

#[cfg(unix)]
fn open_verified_pty_cwd_dir_unix(
    target: &std::path::Path,
    safety_config: &SafetyConfig,
    expected_identity: Option<&(std::path::PathBuf, u64, u64)>,
) -> Result<(std::fs::File, std::path::PathBuf, (u64, u64))> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

    let canon_ws = crate::tools::workspace_root::current_path()
        .canonicalize()
        .context("Failed to resolve PTY workspace root")?;
    let target_display = target.to_string_lossy();
    validate_tool_path(&target_display, safety_config)
        .with_context(|| format!("PTY cwd target rejected: {target_display}"))?;

    let dir_file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(target)
        .with_context(|| {
            format!(
                "PTY cwd '{}' could not be opened safely (missing, not a directory, or swapped with a symlink)",
                target.display()
            )
        })?;
    let meta = dir_file
        .metadata()
        .with_context(|| format!("Failed to stat PTY cwd descriptor: {}", target.display()))?;
    if !meta.is_dir() {
        bail!(
            "PTY cwd descriptor is not a directory: {}",
            target.display()
        );
    }
    let dev = meta.dev();
    let ino = meta.ino();

    if let Some((pinned_path, exp_dev, exp_ino)) = expected_identity {
        if pinned_path == target && (dev != *exp_dev || ino != *exp_ino) {
            bail!(
                "PTY cwd '{}' directory identity (dev:ino) changed unexpectedly ({}:{} -> {}:{})",
                target.display(),
                exp_dev,
                exp_ino,
                dev,
                ino
            );
        }
    }

    let real_path =
        crate::safety::path_validator::fd_real_path(&dir_file, target).with_context(|| {
            format!(
                "Failed to resolve real path for PTY cwd fd: {}",
                target.display()
            )
        })?;
    if !real_path.starts_with(&canon_ws) {
        bail!(
            "PTY cwd '{}' resolves outside workspace root '{}'",
            real_path.display(),
            canon_ws.display()
        );
    }
    if let Ok(rel) = real_path.strip_prefix(&canon_ws) {
        if crate::safety::source_context::path_contains_private_discovery_state(rel) {
            bail!(
                "PTY cwd '{}' resolves inside a private or VCS directory",
                real_path.display()
            );
        }
    }
    let real_display = real_path.to_string_lossy();
    validate_tool_path(&real_display, safety_config).with_context(|| {
        format!("PTY cwd descriptor rejected after resolving links: {real_display}")
    })?;

    Ok((dir_file, real_path, (dev, ino)))
}

impl PtySession {
    /// Spawn a new shell session in the workspace root.
    ///
    /// `shell` defaults to a validated `$SHELL` or `/bin/bash` on Unix, `cmd`
    /// on Windows. An unsafe `$SHELL` value is ignored rather than spawned.
    pub async fn new(shell: Option<&str>, safety_config: SafetyConfig) -> Result<Self> {
        Self::new_with_cwd(shell, None, safety_config).await
    }

    /// Spawn a new shell session with an optional workspace-confined `cwd`.
    pub async fn new_with_cwd(
        shell: Option<&str>,
        cwd: Option<&str>,
        safety_config: SafetyConfig,
    ) -> Result<Self> {
        ensure_host_pty_allowed_in_current_sandbox_mode()?;
        let resolved_cwd = resolve_initial_pty_cwd(cwd, &safety_config)?;
        let env_shell = std::env::var("SHELL").ok();
        let shell_path = select_shell_argument(
            shell,
            env_shell.as_deref(),
            &safety_config,
            cfg!(target_os = "windows"),
        )?;
        #[cfg(not(unix))]
        let launch_cwd = prepare_pty_shell_launch_cwd(&shell_path, &resolved_cwd, cfg!(windows))?;

        // Unix uses a fixed POSIX supervisor for the private control protocol;
        // `shell_path` still selects the isolated child that interprets each
        // submitted command. This keeps completion compatible with fish/csh
        // and other accepted command shells.
        #[cfg(unix)]
        let mut cmd = Command::new("/bin/sh");
        #[cfg(not(unix))]
        let mut cmd = Command::new(&shell_path);
        // Clear inherited credentials immediately after construction so both
        // cfg-specific spawn paths use the shared child-environment policy.
        crate::safety::process_env::sanitize_command_env(&mut cmd);
        // The supervisor reads its per-command scripts (nonce included) from
        // stdin, so that stream needs the same property as the completion
        // channel below: a socket cannot be reopened through procfs, a pipe
        // can. The reader end stays blocking for the child; the writer end
        // is registered with tokio after spawn.
        #[cfg(unix)]
        let script_writer = {
            let (reader, writer) = std::os::unix::net::UnixStream::pair()
                .context("Failed to create PTY script channel")?;
            writer
                .set_nonblocking(true)
                .context("Failed to configure PTY script channel")?;
            cmd.stdin(std::process::Stdio::from(std::os::fd::OwnedFd::from(
                reader,
            )));
            writer
        };
        #[cfg(not(unix))]
        cmd.stdin(std::process::Stdio::piped());
        cmd.stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);

        // Run the child in its own process group so a timeout can reap the
        // ENTIRE process tree (grandchildren included, e.g. an interactive
        // python/node/cat stuck reading stdin), not just the direct shell —
        // `kill_on_drop`/`child.kill()` only signal the immediate child, so an
        // orphaned grandchild would otherwise keep the session poisoned.
        #[cfg(unix)]
        cmd.process_group(0);

        #[cfg(unix)]
        let (pinned_cwd_dir_file, resolved_cwd, initial_dev_ino) =
            open_verified_pty_cwd_dir_unix(&resolved_cwd, &safety_config, None)?;

        #[cfg(unix)]
        let (control_reader, control_writer) = {
            use std::os::fd::AsRawFd;
            use std::os::unix::process::CommandExt;

            let (reader, writer) = std::os::unix::net::UnixStream::pair()
                .context("Failed to create PTY completion channel")?;
            reader
                .set_nonblocking(true)
                .context("Failed to configure PTY completion channel")?;
            let writer_fd = writer.as_raw_fd();
            let cwd_dir_fd = pinned_cwd_dir_file.as_raw_fd();
            // SAFETY: the closure calls only async-signal-safe libc functions
            // between fork and exec. `writer` and `pinned_cwd_dir_file` remain
            // alive through spawn; `fchdir` runs BEFORE `dup2` in case `cwd_dir_fd`
            // happened to receive descriptor 3 in the parent process.
            unsafe {
                cmd.as_std_mut().pre_exec(move || {
                    if libc::fchdir(cwd_dir_fd) == -1 {
                        return Err(std::io::Error::last_os_error());
                    }
                    if libc::dup2(writer_fd, CONTROL_FD) == -1 {
                        return Err(std::io::Error::last_os_error());
                    }
                    if libc::fcntl(CONTROL_FD, libc::F_SETFD, 0) == -1 {
                        return Err(std::io::Error::last_os_error());
                    }
                    // Prevent the supervisor (and any `/proc/<supervisor>/fd/*`
                    // reopen by a child command) from inheriting non-CLOEXEC
                    // descriptors `>= 4` leaked by the parent process tree
                    // (e.g. GitHub Actions `Runner.Worker` anonymous pipes).
                    crate::safety::process_env::mark_cloexec_from(CONTROL_FD + 1);
                    Ok(())
                });
            }
            (reader, writer)
        };

        // Start the session in the validated workspace-confined `resolved_cwd`.
        // On Unix, `fchdir(cwd_dir_fd)` in `pre_exec` enters the verified `O_DIRECTORY | O_NOFOLLOW`
        // descriptor directly, eliminating canonicalize-to-spawn path TOCTOU.
        #[cfg(not(unix))]
        {
            crate::tools::workspace_root::CommandRootExt::in_workspace_root(&mut cmd);
            cmd.current_dir(&launch_cwd);
        }

        // Disable history and prompts to keep output clean.
        cmd.env("HISTFILE", "/dev/null")
            .env("PS1", "")
            .env("PS2", "")
            .env("TERM", "dumb");
        // git in this session must not run what an untrusted repository
        // configured (see `git_exec::shell_git_env`).
        crate::safety::git_exec::apply_shell_git_env(&mut cmd, &resolved_cwd);
        crate::tools::apply_offline_child_env(&mut cmd);

        let mut child = cmd
            .spawn()
            .with_context(|| format!("Failed to spawn shell: {}", shell_path))?;
        #[cfg(unix)]
        drop(control_writer);
        #[cfg(unix)]
        drop(pinned_cwd_dir_file);

        #[cfg(unix)]
        let stdin = tokio::net::UnixStream::from_std(script_writer)
            .context("Failed to register PTY script channel")?;
        #[cfg(not(unix))]
        let stdin = child
            .stdin
            .take()
            .context("Failed to capture child stdin")?;
        let stdout = child
            .stdout
            .take()
            .context("Failed to capture child stdout")?;
        let stderr = child
            .stderr
            .take()
            .context("Failed to capture child stderr")?;

        let now = Instant::now();
        let cwd = resolved_cwd;

        // Capture the process-group id at spawn. The session child runs in its
        // own process group (see `process_group(0)` above), so the pgid equals
        // the child's pid. It must be captured here rather than re-derived
        // later from the Child handle: once the direct shell has been reaped,
        // `Child::id()` returns None and any surviving background descendants
        // of the group would become unreachable.
        #[cfg(unix)]
        let pgid = child.id();
        #[cfg(not(unix))]
        let session_guard = {
            let mut g = crate::tools::process_guard::ProcessGroupGuard::from_tokio_child(&child);
            if let Err(err) = g.ensure_containment_or_kill() {
                let _ = child.kill().await;
                let _ = tokio::time::timeout(Duration::from_secs(1), child.wait()).await;
                return Err(anyhow::Error::new(err))
                    .context("Failed to establish Windows Job Object containment for PTY session");
            }
            g
        };

        let mut session = Self {
            child,
            #[cfg(unix)]
            pgid,
            #[cfg(not(unix))]
            session_guard,
            stdin,
            stdout: BufReader::new(stdout),
            stderr: BufReader::new(stderr),
            #[cfg(unix)]
            control: BufReader::new(
                tokio::net::UnixStream::from_std(control_reader)
                    .context("Failed to register PTY completion channel")?,
            ),
            shell_path,
            #[cfg(unix)]
            cwd_identity: Some((cwd.clone(), initial_dev_ino.0, initial_dev_ino.1)),
            cwd,
            safety_config,
            last_command_at: now - MIN_COMMAND_INTERVAL, // allow immediate first command
            created_at: now,
            last_activity: now,
            cols: 80,
            rows: 24,
            last_output: CapturedReadSnapshot::default(),
        };

        // Synchronize the trusted Unix supervisor before accepting commands.
        session.drain_startup().await?;

        Ok(session)
    }

    /// Send a synchronization marker after startup to consume any banner output.
    async fn drain_startup(&mut self) -> Result<()> {
        #[cfg(unix)]
        {
            self.stdin
                .write_all(b"printf '0\\n' >&3\n")
                .await
                .context("Failed to write startup synchronization")?;
            self.stdin.flush().await?;
            let mut line = String::new();
            let read =
                tokio::time::timeout(Duration::from_secs(5), self.control.read_line(&mut line))
                    .await
                    .context("Timed out synchronizing PTY shell startup")??;
            if read == 0 || Self::parse_control_code(&line) != Some(0) {
                bail!("PTY shell startup completion channel closed unexpectedly");
            }
            Ok(())
        }

        #[cfg(not(unix))]
        {
            // Commands on this platform are direct children whose OS exit
            // status is trusted, so the idle session shell needs no stdout
            // synchronization protocol.
            Ok(())
        }
    }

    /// Send a command and wait for its output.
    ///
    /// On Unix each command runs in a fresh child shell with stdin and the
    /// private completion descriptor closed. The persistent parent therefore
    /// retains process/cwd identity without retaining attacker-controlled
    /// variables, functions, aliases, traps or PATH changes across calls.
    pub async fn send_command(&mut self, cmd: &str, timeout_secs: u64) -> Result<CommandOutput> {
        ensure_host_pty_allowed_in_current_sandbox_mode()?;
        self.validate_command_cd_targets(cmd)?;
        crate::tools::enforce_offline_shell_command(
            cmd,
            &std::collections::HashMap::new(),
            Some(&self.cwd),
            "pty_shell",
        )?;
        #[cfg(unix)]
        {
            return self.send_command_unix(cmd, timeout_secs).await;
        }
        #[cfg(not(unix))]
        {
            self.send_command_nonunix(cmd, timeout_secs).await
        }
    }

    #[cfg(unix)]
    async fn send_command_unix(&mut self, cmd: &str, timeout_secs: u64) -> Result<CommandOutput> {
        // Rate limiting
        let elapsed = self.last_command_at.elapsed();
        if elapsed < MIN_COMMAND_INTERVAL {
            tokio::time::sleep(MIN_COMMAND_INTERVAL - elapsed).await;
        }

        self.last_command_at = Instant::now();
        self.last_activity = Instant::now();

        // Verify current `self.cwd` was not swapped with a symlink or replaced inode before anything else.
        let (_pre_dir_guard, verified_cwd, verified_id) = open_verified_pty_cwd_dir_unix(
            &self.cwd,
            &self.safety_config,
            self.cwd_identity.as_ref(),
        )?;
        self.cwd = verified_cwd;
        self.cwd_identity = Some((self.cwd.clone(), verified_id.0, verified_id.1));

        if let Some(new_cwd) = self.persistent_cd_target(cmd)? {
            let (_new_dir_guard, canon_new_cwd, new_id) =
                open_verified_pty_cwd_dir_unix(&new_cwd, &self.safety_config, None)?;
            self.cwd = canon_new_cwd;
            self.cwd_identity = Some((self.cwd.clone(), new_id.0, new_id.1));
            return Ok(CommandOutput::empty(0, false));
        }

        // Quote both operands instead of interpolating the user program into
        // the trusted parent shell's syntax. Descriptor 3 and stdin are closed
        // in the child, so it cannot consume or forge the control protocol.
        let shell_name = std::path::Path::new(&self.shell_path)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        let offline_env_prefix = if crate::boot::offline_fallback::is_process_offline_mode() {
            "HF_HUB_OFFLINE=1 TRANSFORMERS_OFFLINE=1 CARGO_NET_OFFLINE=true PIP_NO_INDEX=1 npm_config_offline=true NO_PROXY='*' no_proxy='*' HTTP_PROXY='' HTTPS_PROXY='' ALL_PROXY='' http_proxy='' https_proxy='' all_proxy='' "
        } else {
            ""
        };
        let interpreter = if shell_name == "busybox" {
            format!(
                "{}{} sh -c {}",
                offline_env_prefix,
                shell_quote(&self.shell_path),
                shell_quote(cmd)
            )
        } else {
            format!(
                "{}{} -c {}",
                offline_env_prefix,
                shell_quote(&self.shell_path),
                shell_quote(cmd)
            )
        };
        // Bind the completion message to this command. The nonce exists only
        // in the trusted supervisor's pending script, and that script travels
        // over a socket (see `new`), so a same-UID child cannot reopen the
        // stream through procfs to read the nonce or to queue script of its
        // own behind the running command.
        let control_nonce = Uuid::new_v4().simple().to_string();
        let full_cmd = format!(
            "cd -P -- {} && {} </dev/null 3>&-\n__selfware_ec=$?\nprintf '%s:%s\\n' {} \"$__selfware_ec\" >&3\n",
            shell_quote(&self.cwd.to_string_lossy()),
            interpreter,
            shell_quote(&control_nonce),
        );

        self.stdin
            .write_all(full_cmd.as_bytes())
            .await
            .context("Failed to write command to shell stdin")?;
        self.stdin.flush().await?;

        // RAII drop guard (`P1.7`): if `send_command_unix` is cancelled/dropped
        // mid-flight (e.g. Ctrl-C via `run_tool_bounded`), immediately SIGKILL the
        // entire Unix process group (including the supervisor shell, child, and
        // grandchildren) so no process or TCP listener survives inside `SESSIONS`.
        struct UnixCommandDropGuard {
            pgid: Option<u32>,
            armed: bool,
        }
        impl Drop for UnixCommandDropGuard {
            fn drop(&mut self) {
                if self.armed {
                    if let Some(pg) = self
                        .pgid
                        .and_then(crate::tools::process_guard::valid_child_pgid)
                    {
                        use nix::sys::signal::{killpg, Signal};
                        let _ = killpg(pg, Signal::SIGKILL);
                    }
                }
            }
        }
        let mut cancel_guard = UnixCommandDropGuard {
            pgid: self.pgid,
            armed: true,
        };

        let timeout = Duration::from_secs(timeout_secs.min(3600));
        let deadline = Instant::now() + timeout;
        let mut stdout_bytes = Vec::with_capacity(MAX_OUTPUT_BYTES.min(8192));
        let mut stdout_truncated = false;
        let mut stdout_total_bytes: u64 = 0;
        let mut stderr_bytes = Vec::with_capacity(MAX_OUTPUT_BYTES.min(8192));
        let mut stderr_truncated = false;
        let mut stderr_total_bytes: u64 = 0;
        let exit_code: i32;
        let mut control_line = String::new();

        // Read stdout, stderr and the private control channel concurrently
        // until the trusted parent reports completion. The stderr drain keeps a
        // chatty child (compiler warnings, verbose test suites) from blocking
        // on a full stderr pipe while the parent reads only stdout — the
        // pipe-stall deadlock from the 2026-09-21 review: a child emitting
        // more than one pipe buffer (~64KB) of stderr stalled its write(2)
        // on the full pipe while the parent blocked on read(2) for the
        // completion marker, and only the timeout force-kill broke it. The
        // bounded stderr capture is kept intact; everything beyond the cap is
        // still drained, never buffered. Fixed-size chunk reads are required:
        // `read_line` itself can allocate without bound before a newline.
        // Disabled once the child's stderr hits EOF so the select never
        // busy-polls an immediately-ready stream.
        let mut stderr_open = true;
        let mut stdout_chunk = [0_u8; 8192];
        let mut stderr_chunk = [0_u8; 8192];

        loop {
            if Instant::now() > deadline {
                cancel_guard.armed = false;
                return Ok(self
                    .report_timeout(
                        stdout_bytes,
                        stdout_truncated,
                        stdout_total_bytes,
                        stderr_bytes,
                        stderr_truncated,
                        stderr_total_bytes,
                    )
                    .await);
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                cancel_guard.armed = false;
                return Ok(self
                    .report_timeout(
                        stdout_bytes,
                        stdout_truncated,
                        stdout_total_bytes,
                        stderr_bytes,
                        stderr_truncated,
                        stderr_total_bytes,
                    )
                    .await);
            }

            control_line.clear();
            // Unbiased select: when BOTH stdout and stderr are continuously
            // ready, each ready arm is serviced fairly, so a sustained stdout
            // flood can never starve the stderr drain (the pipe-stall would
            // just move to stderr). The deadline is enforced by the
            // top-of-loop checks above plus this sleep arm, which is ready as
            // soon as `remaining` elapses and is then picked within a couple
            // of iterations.
            tokio::select! {
                _ = tokio::time::sleep(remaining) => {
                    // Deadline: terminate the stuck child before reporting, so
                    // the hung process cannot keep running behind the session.
                    cancel_guard.armed = false;
                    return Ok(self.report_timeout(
                        stdout_bytes,
                        stdout_truncated,
                        stdout_total_bytes,
                        stderr_bytes,
                        stderr_truncated,
                        stderr_total_bytes,
                    ).await);
                }
                res = self.control.read_line(&mut control_line) => {
                    match res {
                        Ok(0) => {
                            cancel_guard.armed = false;
                            self.terminate_stuck_child().await;
                            bail!("PTY completion channel closed unexpectedly");
                        }
                        Ok(_) => {
                            let Some(code) = Self::parse_command_control_code(
                                &control_line,
                                &control_nonce,
                            ) else {
                                cancel_guard.armed = false;
                                self.terminate_stuck_child().await;
                                bail!("PTY completion channel sent an invalid exit status");
                            };
                            exit_code = code;
                            break;
                        }
                        Err(error) => {
                            cancel_guard.armed = false;
                            self.terminate_stuck_child().await;
                            bail!("Error reading PTY completion channel: {error}");
                        }
                    }
                }
                res = self.stdout.read(&mut stdout_chunk) => {
                    match res {
                        Ok(0) => {
                            cancel_guard.armed = false;
                            self.terminate_stuck_child().await;
                            bail!("PTY shell output closed before command completion");
                        }
                        Ok(read) => {
                            append_bounded_tracked(
                                &mut stdout_bytes,
                                &stdout_chunk[..read],
                                MAX_OUTPUT_BYTES,
                                &mut stdout_truncated,
                                &mut stdout_total_bytes,
                            );
                        }
                        Err(e) => {
                            cancel_guard.armed = false;
                            self.terminate_stuck_child().await;
                            bail!("Error reading shell output: {}", e);
                        }
                    }
                }
                res = self.stderr.read(&mut stderr_chunk), if stderr_open => {
                    match res {
                        Ok(0) | Err(_) => {
                            // stderr EOF / error: stop polling this stream,
                            // keep reading stdout.
                            stderr_open = false;
                        }
                        Ok(read) => {
                            append_bounded_tracked(
                                &mut stderr_bytes,
                                &stderr_chunk[..read],
                                MAX_OUTPUT_BYTES,
                                &mut stderr_truncated,
                                &mut stderr_total_bytes,
                            );
                        }
                    }
                }
            }
        }
        // The control socket and stdout are separate pipes, so the exit status
        // may be observed just before the final output bytes. Keep `cancel_guard`
        // armed through both bounded post-completion output drains (`P1.3`).
        self.drain_stdout_into(
            &mut stdout_bytes,
            &mut stdout_truncated,
            &mut stdout_total_bytes,
        )
        .await;

        // Drain any stderr that's accumulated since completion (e.g. a
        // background writer still holding the pipe).
        self.drain_stderr_into(
            &mut stderr_bytes,
            &mut stderr_truncated,
            &mut stderr_total_bytes,
        )
        .await;

        cancel_guard.armed = false;
        drop(cancel_guard);

        let stdout_fmt =
            format_captured_output_meta(&stdout_bytes, stdout_truncated, stdout_total_bytes, None);
        let stderr_fmt = format_captured_output_meta(
            &stderr_bytes,
            stderr_truncated,
            stderr_total_bytes,
            Some(MAX_STDERR_LINES),
        );
        self.last_output = build_read_snapshot(&stdout_fmt, &stderr_fmt);

        Ok(CommandOutput::from_formatted(
            stdout_fmt, stderr_fmt, exit_code, false,
        ))
    }

    fn validate_command_cd_targets(&self, command: &str) -> Result<()> {
        self.validate_cd_in_script_recursive(
            command,
            &self.cwd,
            &std::collections::HashMap::new(),
            0,
        )?;
        Ok(())
    }

    fn validate_cd_in_script_recursive(
        &self,
        script: &str,
        initial_cwd: &std::path::Path,
        env_map: &std::collections::HashMap<String, String>,
        depth: usize,
    ) -> Result<std::path::PathBuf> {
        if depth > 6 {
            bail!("PTY command exceeds nested shell inspection depth");
        }
        let expanded = crate::tools::expand_shell_env_references(script, env_map);

        // Inspect any `$(...)` and `` `...` `` command substitutions first.
        for sub in extract_pty_command_substitutions(&expanded) {
            self.validate_cd_in_script_recursive(&sub, initial_cwd, env_map, depth + 1)?;
        }

        let mut simulated_cwd = initial_cwd.to_path_buf();
        let mut dir_stack: Vec<std::path::PathBuf> = Vec::new();
        let mut effective_env = env_map.clone();

        for seg in split_pty_shell_segments(&expanded) {
            let trimmed = seg.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let mut words = tokenize_pty_shell_words(trimmed)?;
            if words.is_empty() {
                continue;
            }
            harvest_pty_inline_env(&words, &mut effective_env);
            if !effective_env.is_empty() && trimmed.contains('$') {
                let reexpanded = crate::tools::expand_shell_env_references(trimmed, &effective_env);
                words = tokenize_pty_shell_words(&reexpanded)?;
            }

            let mut idx = 0usize;
            while idx < words.len() {
                let w = words[idx].as_str();
                if matches!(w, "{" | "}") || is_pty_env_assignment(w) {
                    idx += 1;
                    continue;
                }
                let base = w
                    .trim()
                    .replace('\\', "/")
                    .rsplit('/')
                    .next()
                    .unwrap_or(w)
                    .to_ascii_lowercase();
                if matches!(base.as_str(), "builtin" | "command") {
                    idx += 1;
                    while idx < words.len() && words[idx].starts_with('-') {
                        let is_v = matches!(words[idx].as_str(), "-v" | "-V");
                        let stop = words[idx] == "--";
                        idx += 1;
                        if is_v {
                            idx = words.len();
                            break;
                        }
                        if stop {
                            break;
                        }
                    }
                    continue;
                }
                break;
            }
            if idx >= words.len() {
                continue;
            }
            let raw_prog = words[idx].as_str();
            let prog = raw_prog
                .trim()
                .replace('\\', "/")
                .rsplit('/')
                .next()
                .unwrap_or(raw_prog)
                .to_ascii_lowercase();
            let args = &words[idx + 1..];

            if prog == "eval" && !args.is_empty() {
                simulated_cwd = self.validate_cd_in_script_recursive(
                    &args.join(" "),
                    &simulated_cwd,
                    &effective_env,
                    depth + 1,
                )?;
                continue;
            }

            if matches!(
                prog.as_str(),
                "sh" | "bash" | "zsh" | "dash" | "ksh" | "ash" | "pwsh" | "powershell" | "cmd"
            ) {
                let mut ai = 0usize;
                while ai < args.len() {
                    let a = args[ai].as_str();
                    let low = a.to_ascii_lowercase();
                    if a == "--" {
                        break;
                    }
                    let is_c = matches!(low.as_str(), "-c" | "/c" | "-command" | "--command")
                        || (low.starts_with('-') && !low.starts_with("--") && low.ends_with('c'));
                    if is_c {
                        if let Some(sub_payload) = args.get(ai + 1) {
                            self.validate_cd_in_script_recursive(
                                sub_payload,
                                &simulated_cwd,
                                &effective_env,
                                depth + 1,
                            )?;
                        }
                        break;
                    }
                    ai += 1;
                }
                continue;
            }

            if prog == "popd" {
                let Some(prev) = dir_stack.pop() else {
                    bail!("`popd` without a matching workspace-confined `pushd` is refused in pty_shell");
                };
                simulated_cwd = self.canonicalize_safe_cwd(&prev)?;
                continue;
            }

            if matches!(
                prog.as_str(),
                "cd" | "chdir" | "pushd" | "set-location" | "sl"
            ) {
                let new_cwd = self.resolve_validated_cd_args(&prog, args, &simulated_cwd)?;
                if prog == "pushd" {
                    dir_stack.push(simulated_cwd);
                }
                simulated_cwd = new_cwd;
            }
        }

        Ok(simulated_cwd)
    }

    fn resolve_validated_cd_args(
        &self,
        prog: &str,
        args: &[String],
        base_cwd: &std::path::Path,
    ) -> Result<std::path::PathBuf> {
        let mut end_of_opts = false;
        let mut targets: Vec<&str> = Vec::new();
        for a in args {
            let s = a.as_str();
            if !end_of_opts && s == "--" {
                end_of_opts = true;
                continue;
            }
            if !end_of_opts && matches!(s, "-L" | "-P" | "-e" | "-@" | "-LP" | "-PL") {
                continue;
            }
            if cfg!(not(unix)) && !end_of_opts && s.eq_ignore_ascii_case("/d") {
                continue;
            }
            if !end_of_opts && (s.starts_with('-') || (prog == "pushd" && s.starts_with('+'))) {
                bail!(
                    "PTY `{prog} {s}` is refused: only explicit workspace-confined directory paths are permitted"
                );
            }
            targets.push(s);
        }

        if targets.is_empty() {
            bail!(
                "Bare `{prog}` without an explicit workspace-confined target directory is refused in pty_shell"
            );
        }
        if targets.len() > 1 {
            bail!("`{prog}` with multiple directory operands is refused in pty_shell");
        }
        let raw_target = targets[0];
        if raw_target.is_empty() {
            bail!("PTY `{prog}` target must not be empty");
        }
        if raw_target == "-" || raw_target == "~" || raw_target.starts_with('~') {
            bail!(
                "PTY `{prog} {raw_target}` is refused: directory changes must target an explicit workspace-confined path"
            );
        }
        if raw_target.contains(['$', '`', '*', '?', '[', '\0']) {
            bail!(
                "PTY `{prog} {raw_target}` contains unexpanded shell metacharacters and cannot be verified workspace-confined"
            );
        }
        let path = std::path::Path::new(raw_target);
        let candidate = if path.is_absolute() {
            path.to_path_buf()
        } else {
            base_cwd.join(path)
        };
        self.canonicalize_safe_cwd(&candidate)
    }

    fn persistent_cd_target(&self, command: &str) -> Result<Option<std::path::PathBuf>> {
        let trimmed = command.trim();
        if trimmed.chars().any(|c| {
            matches!(
                c,
                '&' | '|' | ';' | '<' | '>' | '(' | ')' | '\r' | '\n' | '$' | '`'
            )
        }) {
            return Ok(None);
        }
        #[cfg(unix)]
        let args_opt: Option<Vec<String>> = {
            let Some(words) = shlex::split(trimmed) else {
                return Ok(None);
            };
            if words.first().map(String::as_str) != Some("cd") {
                None
            } else {
                Some(words[1..].to_vec())
            }
        };
        #[cfg(not(unix))]
        let args_opt: Option<Vec<String>> = {
            parse_nonunix_standalone_cd(trimmed).map(|opt| match opt {
                Some(p) => vec![p],
                None => Vec::new(),
            })
        };

        let Some(cd_args) = args_opt else {
            return Ok(None);
        };
        Ok(Some(
            self.resolve_validated_cd_args("cd", &cd_args, &self.cwd)?,
        ))
    }

    fn canonicalize_safe_cwd(&self, candidate: &std::path::Path) -> Result<std::path::PathBuf> {
        let canon_ws = crate::tools::workspace_root::current_path()
            .canonicalize()
            .context("Failed to resolve PTY workspace root")?;
        if !canon_ws.is_dir() {
            bail!(
                "PTY workspace root is not a directory: {}",
                canon_ws.display()
            );
        }
        let display = candidate.to_string_lossy();
        validate_tool_path(&display, &self.safety_config)
            .with_context(|| format!("PTY cwd target rejected: {display}"))?;
        let canonical = candidate
            .canonicalize()
            .with_context(|| format!("PTY cwd target does not exist: {display}"))?;
        if !canonical.is_dir() {
            bail!("PTY cwd target is not a directory: {}", canonical.display());
        }
        if !canonical.starts_with(&canon_ws) {
            bail!(
                "PTY cwd '{}' resolves outside workspace root '{}'",
                display,
                canon_ws.display()
            );
        }
        if let Ok(rel) = canonical.strip_prefix(&canon_ws) {
            if crate::safety::source_context::path_contains_private_discovery_state(rel) {
                bail!(
                    "PTY cwd '{}' resolves inside a private or VCS directory",
                    canonical.display()
                );
            }
        }
        let canonical_display = canonical.to_string_lossy();
        validate_tool_path(&canonical_display, &self.safety_config).with_context(|| {
            format!("PTY cwd target rejected after resolving links: {canonical_display}")
        })?;
        Ok(crate::tools::workspace_root::simplify_windows_verbatim_path(&canonical))
    }

    #[cfg(not(unix))]
    async fn send_command_nonunix(
        &mut self,
        cmd: &str,
        timeout_secs: u64,
    ) -> Result<CommandOutput> {
        let elapsed = self.last_command_at.elapsed();
        if elapsed < MIN_COMMAND_INTERVAL {
            tokio::time::sleep(MIN_COMMAND_INTERVAL - elapsed).await;
        }
        self.last_command_at = Instant::now();
        self.last_activity = Instant::now();

        if let Some(new_cwd) = self.persistent_cd_target(cmd)? {
            let _ = prepare_pty_shell_launch_cwd(&self.shell_path, &new_cwd, cfg!(windows))?;
            self.cwd = new_cwd;
            return Ok(CommandOutput::empty(0, false));
        }
        self.cwd = self.canonicalize_safe_cwd(&self.cwd)?;
        let launch_cwd = prepare_pty_shell_launch_cwd(&self.shell_path, &self.cwd, cfg!(windows))?;

        // Platforms without Unix descriptor passing execute each command as a
        // direct child and trust the operating-system exit status. Keeping the
        // completion protocol out of stdout prevents command output from
        // impersonating a marker, while the isolated process also prevents
        // environment or shell-function state from poisoning later calls.
        let mut command = Command::new(&self.shell_path);
        crate::safety::process_env::sanitize_command_env(&mut command);
        crate::tools::apply_offline_child_env(&mut command);
        let shell_name = std::path::Path::new(&self.shell_path)
            .file_stem()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        match shell_name.as_str() {
            "cmd" => {
                #[cfg(windows)]
                {
                    if !cmd.contains(['\r', '\n', '\0']) {
                        use std::os::windows::process::CommandExt;
                        command.args(["/D", "/S", "/C"]);
                        command.as_std_mut().raw_arg(format!("\"{cmd}\""));
                    } else {
                        command.args(["/D", "/S", "/C", cmd]);
                    }
                }
                #[cfg(not(windows))]
                {
                    command.args(["/D", "/S", "/C", cmd]);
                }
            }
            "powershell" | "pwsh" => {
                command.args(["-NoProfile", "-NonInteractive", "-Command", cmd]);
            }
            "busybox" => {
                command.args(["sh", "-c", cmd]);
            }
            _ => {
                command.args(["-c", cmd]);
            }
        }
        command
            .current_dir(&launch_cwd)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        crate::safety::git_exec::apply_shell_git_env(&mut command, &self.cwd);

        let mut child = command
            .spawn()
            .with_context(|| format!("Failed to spawn command shell: {}", self.shell_path))?;
        let mut process_guard =
            crate::tools::process_guard::ProcessGroupGuard::from_tokio_child(&child);
        if let Err(err) = process_guard.ensure_containment_or_kill() {
            let _ = child.kill().await;
            let _ = tokio::time::timeout(Duration::from_secs(1), child.wait()).await;
            return Err(anyhow::Error::new(err))
                .context("Failed to establish Windows Job Object containment for PTY command");
        }
        let stdout = child
            .stdout
            .take()
            .context("Failed to capture command stdout")?;
        let stderr = child
            .stderr
            .take()
            .context("Failed to capture command stderr")?;
        let stdout_shared = Arc::new(std::sync::Mutex::new((Vec::new(), false, 0_u64)));
        let stderr_shared = Arc::new(std::sync::Mutex::new((Vec::new(), false, 0_u64)));
        let stdout_task = tokio::spawn(drain_bounded(
            stdout,
            MAX_OUTPUT_BYTES,
            Arc::clone(&stdout_shared),
        ));
        let stderr_task = tokio::spawn(drain_bounded(
            stderr,
            MAX_OUTPUT_BYTES,
            Arc::clone(&stderr_shared),
        ));

        // RAII task guard (`P1.7`): if `send_command_nonunix` is cancelled/dropped
        // mid-flight, both spawned pipe drain tasks are aborted immediately while
        // `process_guard` drops and invokes `TerminateJobObject` + `CloseHandle`
        // to tear down the entire Windows Job Object descendant tree.
        struct DrainTaskAbortGuard<T> {
            stdout_task: Option<tokio::task::JoinHandle<T>>,
            stderr_task: Option<tokio::task::JoinHandle<T>>,
        }
        impl<T> Drop for DrainTaskAbortGuard<T> {
            fn drop(&mut self) {
                if let Some(ref h) = self.stdout_task {
                    h.abort();
                }
                if let Some(ref h) = self.stderr_task {
                    h.abort();
                }
            }
        }
        let mut task_guard = DrainTaskAbortGuard {
            stdout_task: Some(stdout_task),
            stderr_task: Some(stderr_task),
        };

        let timeout = Duration::from_secs(timeout_secs.min(3600));
        let status = match tokio::time::timeout(timeout, child.wait()).await {
            Ok(result) => result.context("Failed waiting for command shell")?,
            Err(_) => {
                let _ = process_guard.kill_and_wait_bounded(Duration::from_secs(2));
                let _ = child.kill().await;
                let _ = child.wait().await;
                drop(task_guard);
                let (so, so_trunc, so_total) = take_shared_drain(&stdout_shared);
                let (se, se_trunc, se_total) = take_shared_drain(&stderr_shared);
                let stdout_fmt = format_captured_output_meta(&so, so_trunc, so_total, None);
                let stderr_fmt =
                    format_captured_output_meta(&se, se_trunc, se_total, Some(MAX_STDERR_LINES));
                self.last_output = build_read_snapshot(&stdout_fmt, &stderr_fmt);
                return Ok(CommandOutput::from_formatted(
                    stdout_fmt, stderr_fmt, -1, true,
                ));
            }
        };

        // Keep `process_guard` ARMED across the drain grace windows (`P1.3`, `P1.7`)!
        // If a backgrounded grandchild outlived the direct shell and still holds
        // pipes or remains active in the Windows Job Object, terminate the entire
        // job tree and prevent false clean `exit_code == 0` BEFORE disarming.
        let mut lingering_descendant = false;
        let mut so_handle = task_guard.stdout_task.take().expect("stdout_task present");
        let (stdout, stdout_truncated, stdout_total_bytes) =
            match tokio::time::timeout(Duration::from_millis(100), &mut so_handle).await {
                Ok(Ok(Ok(res))) => res,
                Ok(Ok(Err(error))) => {
                    process_guard.kill();
                    return Err(error).context("Failed reading command stdout");
                }
                Ok(Err(error)) => {
                    process_guard.kill();
                    return Err(error).context("Command stdout reader failed");
                }
                Err(_) => {
                    lingering_descendant = true;
                    let _ = process_guard.kill_and_wait_bounded(Duration::from_secs(2));
                    match tokio::time::timeout(
                        crate::tools::process_guard::DRAIN_AFTER_KILL,
                        &mut so_handle,
                    )
                    .await
                    {
                        Ok(Ok(Ok(res))) => res,
                        _ => {
                            so_handle.abort();
                            let (so, _, so_total) = take_shared_drain(&stdout_shared);
                            (so, true, so_total)
                        }
                    }
                }
            };
        let mut se_handle = task_guard.stderr_task.take().expect("stderr_task present");
        let (mut stderr, stderr_truncated, mut stderr_total_bytes) =
            match tokio::time::timeout(Duration::from_millis(100), &mut se_handle).await {
                Ok(Ok(Ok(res))) => res,
                Ok(Ok(Err(error))) => {
                    process_guard.kill();
                    return Err(error).context("Failed reading command stderr");
                }
                Ok(Err(error)) => {
                    process_guard.kill();
                    return Err(error).context("Command stderr reader failed");
                }
                Err(_) => {
                    lingering_descendant = true;
                    let _ = process_guard.kill_and_wait_bounded(Duration::from_secs(2));
                    match tokio::time::timeout(
                        crate::tools::process_guard::DRAIN_AFTER_KILL,
                        &mut se_handle,
                    )
                    .await
                    {
                        Ok(Ok(Ok(res))) => res,
                        _ => {
                            se_handle.abort();
                            let (se, _, se_total) = take_shared_drain(&stderr_shared);
                            (se, true, se_total)
                        }
                    }
                }
            };
        let exit_code = finalize_pty_post_drain_guard(
            &mut process_guard,
            lingering_descendant,
            status.code().unwrap_or(-1),
            &mut stderr,
            &mut stderr_total_bytes,
        );

        let stdout_fmt =
            format_captured_output_meta(&stdout, stdout_truncated, stdout_total_bytes, None);
        let stderr_fmt = format_captured_output_meta(
            &stderr,
            stderr_truncated,
            stderr_total_bytes,
            Some(MAX_STDERR_LINES),
        );
        self.last_output = build_read_snapshot(&stdout_fmt, &stderr_fmt);
        Ok(CommandOutput::from_formatted(
            stdout_fmt, stderr_fmt, exit_code, false,
        ))
    }

    /// Report a timeout after terminating the stuck child process tree, so a
    /// hung interactive command cannot keep running behind the session.
    #[cfg(unix)]
    async fn report_timeout(
        &mut self,
        mut stdout: Vec<u8>,
        mut stdout_truncated: bool,
        mut stdout_total_bytes: u64,
        mut stderr: Vec<u8>,
        mut stderr_truncated: bool,
        mut stderr_total_bytes: u64,
    ) -> CommandOutput {
        self.terminate_stuck_child().await;
        self.drain_stdout_into(&mut stdout, &mut stdout_truncated, &mut stdout_total_bytes)
            .await;
        self.drain_stderr_into(&mut stderr, &mut stderr_truncated, &mut stderr_total_bytes)
            .await;
        let stdout_fmt =
            format_captured_output_meta(&stdout, stdout_truncated, stdout_total_bytes, None);
        let stderr_fmt = format_captured_output_meta(
            &stderr,
            stderr_truncated,
            stderr_total_bytes,
            Some(MAX_STDERR_LINES),
        );
        self.last_output = build_read_snapshot(&stdout_fmt, &stderr_fmt);
        CommandOutput::from_formatted(stdout_fmt, stderr_fmt, -1, true)
    }

    /// Terminate a stuck child process tree after a command times out.
    ///
    /// Escalation order:
    /// 1. Cooperative interrupt — an ETX (`\x03`, Ctrl+C) is written to the
    ///    child's stdin so an interactive program gets a chance to shut down
    ///    cleanly.
    /// 2. A short grace period (~500 ms) for the process to exit on its own.
    /// 3. If the process tree is still alive, the ENTIRE process group is
    ///    SIGKILLed and the shell reaped. The session child runs in its own
    ///    process group (see [`PtySession::new`]), so the group kill reaches
    ///    grandchildren — an interactive `python`/`node`/`cat` still reading
    ///    stdin — instead of orphaning them behind a dead direct child.
    ///
    /// The group kill is attempted even when the shell itself has already
    /// exited: background descendants may have outlived it (e.g. a background
    /// job holding the pipes open, which is exactly when this path runs).
    #[cfg(unix)]
    async fn terminate_stuck_child(&mut self) {
        // 1. Cooperative interrupt: ETX (Ctrl+C) on the child's stdin.
        let _ = self.stdin.write_all(b"\x03").await;
        let _ = self.stdin.flush().await;

        // 2. Short grace period for the shell to exit on its own. Note that an
        //    exited shell does NOT end the cleanup: descendants may belong to
        //    the process group, so we always fall through to the group kill.
        let grace = Instant::now() + Duration::from_millis(500);
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) => break, // shell exited; descendants may remain.
                Ok(None) => {}
                Err(_) => break, // cannot determine state; still try the kill.
            }
            if Instant::now() >= grace {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        // 3. Still alive (or its group is): kill the whole process tree and
        //    reap the shell.
        self.kill_process_group();
        let _ = self.child.kill().await;
        let _ = self.child.wait().await;
    }

    /// SIGKILL every remaining member of the session's process group.
    ///
    /// Uses the pgid captured at spawn rather than the live child pid: once
    /// the shell has been reaped, `Child::id()` returns `None` and the group
    /// (which may still contain backgrounded descendants) would be
    /// unreachable.
    fn kill_process_group(&mut self) {
        #[cfg(unix)]
        if let Some(pgid) = self.pgid.take() {
            if let Some(pg) = crate::tools::process_guard::valid_child_pgid(pgid) {
                use nix::sys::signal::{killpg, Signal};
                let _ = killpg(pg, Signal::SIGKILL);
            }
        }
        #[cfg(not(unix))]
        {
            self.session_guard.kill();
        }
    }

    /// Parse the trusted control channel's one-line exit status.
    #[cfg(unix)]
    fn parse_control_code(line: &str) -> Option<i32> {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.bytes().any(|b| !b.is_ascii_digit() && b != b'-') {
            return None;
        }
        trimmed.parse::<i32>().ok()
    }

    #[cfg(unix)]
    fn parse_command_control_code(line: &str, expected_nonce: &str) -> Option<i32> {
        let (nonce, code) = line.trim().split_once(':')?;
        if nonce != expected_nonce {
            return None;
        }
        Self::parse_control_code(code)
    }

    /// Collect output lines into a single string, stripping ANSI codes and
    /// truncating with head+tail preservation to the maximum size.
    #[cfg(test)]
    fn collect_output(lines: &[String]) -> String {
        let raw = lines.join("\n");
        let cleaned = strip_ansi(&raw);
        if cleaned.len() > MAX_OUTPUT_BYTES {
            let head_len = MAX_OUTPUT_BYTES / 3;
            let tail_len = MAX_OUTPUT_BYTES - head_len;
            let mut head_end = head_len.min(cleaned.len());
            while head_end > 0 && !cleaned.is_char_boundary(head_end) {
                head_end -= 1;
            }
            let mut tail_start = cleaned.len().saturating_sub(tail_len);
            while tail_start < cleaned.len() && !cleaned.is_char_boundary(tail_start) {
                tail_start += 1;
            }
            if tail_start < head_end {
                tail_start = head_end;
            }
            format!(
                "{}\n... [output truncated at {} bytes] ...\n{}",
                &cleaned[..head_end],
                MAX_OUTPUT_BYTES,
                &cleaned[tail_start..]
            )
        } else {
            cleaned
        }
    }

    /// Drain any available stderr without blocking, returning structured formatting metadata.
    async fn drain_stderr_meta(&mut self) -> FormattedStream {
        let mut bytes = Vec::with_capacity(MAX_OUTPUT_BYTES.min(8192));
        let mut truncated = false;
        let mut total_bytes = 0_u64;
        self.drain_stderr_into(&mut bytes, &mut truncated, &mut total_bytes)
            .await;
        format_captured_output_meta(&bytes, truncated, total_bytes, Some(MAX_STDERR_LINES))
    }

    async fn drain_stderr_into(
        &mut self,
        bytes: &mut Vec<u8>,
        truncated: &mut bool,
        total_bytes: &mut u64,
    ) {
        drain_available(
            &mut self.stderr,
            bytes,
            truncated,
            total_bytes,
            Duration::from_millis(50),
        )
        .await;
    }

    async fn drain_stdout_into(
        &mut self,
        bytes: &mut Vec<u8>,
        truncated: &mut bool,
        total_bytes: &mut u64,
    ) {
        drain_available(
            &mut self.stdout,
            bytes,
            truncated,
            total_bytes,
            Duration::from_millis(50),
        )
        .await;
    }

    /// Read any pending output without sending a command, preserving truncation metadata.
    pub async fn read_output_snapshot(&mut self) -> Result<CapturedReadSnapshot> {
        self.last_activity = Instant::now();
        let mut stdout_bytes = Vec::with_capacity(MAX_OUTPUT_BYTES.min(8192));
        let mut stdout_truncated = false;
        let mut stdout_total_bytes = 0_u64;
        drain_available(
            &mut self.stdout,
            &mut stdout_bytes,
            &mut stdout_truncated,
            &mut stdout_total_bytes,
            Duration::from_millis(100),
        )
        .await;

        let stdout_fmt =
            format_captured_output_meta(&stdout_bytes, stdout_truncated, stdout_total_bytes, None);
        let stderr_fmt = self.drain_stderr_meta().await;
        let snapshot = build_read_snapshot(&stdout_fmt, &stderr_fmt);
        if snapshot.text.is_empty()
            && !snapshot.truncated
            && (!self.last_output.text.is_empty() || self.last_output.truncated)
        {
            return Ok(std::mem::take(&mut self.last_output));
        }
        Ok(snapshot)
    }

    /// Read any pending output text without sending a command.
    pub async fn read_output(&mut self) -> Result<String> {
        Ok(self.read_output_snapshot().await?.text)
    }

    /// Update the stored terminal dimensions.
    ///
    /// Note: without a real PTY this is informational only. The stored values
    /// are returned in session info but do not affect the child process.
    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.cols = cols;
        self.rows = rows;
    }

    /// Check whether the child process is still running.
    pub fn is_alive(&mut self) -> bool {
        #[cfg(unix)]
        {
            // Observe exit without reaping first. The zombie leader pins its
            // PID/PGID, so we can safely kill any surviving descendants
            // before `try_wait` releases that identity for OS reuse.
            let Some(pid) = self.child.id() else {
                self.pgid = None;
                return false;
            };
            match crate::tools::process_guard::process_has_exited_without_reaping(pid) {
                Ok(false) => return true,
                Ok(true) => {
                    self.kill_process_group();
                    let _ = self.child.try_wait();
                    return false;
                }
                Err(_) => {}
            }

            // If the non-reaping probe is unavailable, retain the PGID while
            // the child is live. On a confirmed exit, consume it before the
            // fallback reap so a later drop can never signal a reused group.
            match self.child.try_wait() {
                Ok(None) => true,
                Ok(Some(_)) | Err(_) => {
                    self.pgid = None;
                    false
                }
            }
        }

        #[cfg(not(unix))]
        {
            matches!(self.child.try_wait(), Ok(None))
        }
    }

    /// Pid of the session shell (also its process-group id on unix), while
    /// it has not been reaped.
    pub fn pid(&self) -> Option<u32> {
        self.child.id()
    }

    /// Signal the session's process tree without waiting: SIGTERM, or
    /// SIGKILL with `force`. Only while the shell is unreaped, so the group
    /// id cannot have been reused.
    #[cfg_attr(not(unix), allow(unused_variables))]
    fn signal_tree(&mut self, force: bool) {
        if !self.is_alive() {
            #[cfg(not(unix))]
            if force {
                self.session_guard.kill();
            }
            return;
        }
        #[cfg(unix)]
        if let Some(pg) = self
            .pgid
            .and_then(crate::tools::process_guard::valid_child_pgid)
        {
            use nix::sys::signal::{killpg, Signal};
            let signal = if force {
                Signal::SIGKILL
            } else {
                Signal::SIGTERM
            };
            if killpg(pg, signal).is_ok() {
                return;
            }
        }
        #[cfg(not(unix))]
        if force {
            self.session_guard.kill();
        }
        let _ = self.child.start_kill();
    }

    /// Terminate the session, killing the entire child process tree and verifying
    /// bounded teardown (`<= 5s`, `P1.7`).
    pub async fn close(&mut self) {
        #[cfg(unix)]
        let saved_pgid = self.pgid;
        // Kill the whole process group / Windows Job Object (shell plus anything
        // it spawned) so no interactive grandchild or TCP listener survives.
        #[cfg(not(unix))]
        let _ = self
            .session_guard
            .kill_and_wait_bounded(Duration::from_secs(3));
        self.kill_process_group();
        let _ = self.child.kill().await;
        let _ = tokio::time::timeout(Duration::from_secs(2), self.child.wait()).await;
        #[cfg(unix)]
        if let Some(pgid) = saved_pgid {
            let _ = crate::tools::process_guard::verify_process_group_empty_bounded(
                pgid,
                Duration::from_secs(2),
            );
        }
    }
}

impl Drop for PtySession {
    /// Last-resort teardown: if the session is dropped while its child (or a
    /// grandchild from a backgrounded job) is still running, SIGKILL the whole
    /// process group. `kill_on_drop` on the child would only signal the direct
    /// shell, leaving grandchildren stranded.
    fn drop(&mut self) {
        self.kill_process_group();
    }
}

/// Finalize `ProcessGroupGuard` after direct shell exit and bounded pipe drains (`P1.3`).
///
/// Only disarms when pipe drains completed without timeout AND zero active processes
/// remain in the Windows Job Object; otherwise terminates the entire job/group tree,
/// appends an explicit diagnostic to `stderr`, and returns `-1` so lingering
/// descendants never report false clean `exit_code == 0` (`AGENTS.md` Rule 3).
#[cfg(any(not(unix), test))]
fn finalize_pty_post_drain_guard(
    process_guard: &mut crate::tools::process_guard::ProcessGroupGuard,
    mut lingering_descendant: bool,
    raw_exit_code: i32,
    stderr: &mut Vec<u8>,
    stderr_total_bytes: &mut u64,
) -> i32 {
    if !lingering_descendant
        && process_guard.has_active_job_processes_after_grace(Duration::from_millis(150))
    {
        lingering_descendant = true;
    }
    if lingering_descendant {
        let _ = process_guard.kill_and_wait_bounded(Duration::from_secs(2));
        process_guard.kill();
        let prev_len = stderr.len();
        if !stderr.is_empty() && !stderr.ends_with(b"\n") {
            stderr.push(b'\n');
        }
        stderr.extend_from_slice(
            b"[pty_shell] Command left lingering descendant processes after shell exit; descendant process tree was terminated.\n",
        );
        let added = stderr.len().saturating_sub(prev_len) as u64;
        *stderr_total_bytes = stderr_total_bytes.saturating_add(added);
        -1
    } else {
        process_guard.disarm();
        raw_exit_code
    }
}

/// Snapshot of output returned by `pty_shell` `read`, preserving truncation honesty.
#[derive(Debug, Clone, Default)]
pub struct CapturedReadSnapshot {
    pub text: String,
    pub truncated: bool,
    pub total_bytes: u64,
    pub omitted_bytes: u64,
}

#[derive(Debug, Clone)]
struct FormattedStream {
    text: String,
    truncated: bool,
    total_bytes: u64,
    omitted_bytes: u64,
}

fn build_read_snapshot(
    stdout_fmt: &FormattedStream,
    stderr_fmt: &FormattedStream,
) -> CapturedReadSnapshot {
    let text = if stderr_fmt.text.is_empty() {
        stdout_fmt.text.clone()
    } else if stdout_fmt.text.is_empty() {
        format!("[stderr] {}", stderr_fmt.text)
    } else {
        format!("{}\n[stderr] {}", stdout_fmt.text, stderr_fmt.text)
    };
    CapturedReadSnapshot {
        text,
        truncated: stdout_fmt.truncated || stderr_fmt.truncated,
        total_bytes: stdout_fmt
            .total_bytes
            .saturating_add(stderr_fmt.total_bytes),
        omitted_bytes: stdout_fmt
            .omitted_bytes
            .saturating_add(stderr_fmt.omitted_bytes),
    }
}

/// Output from a single command execution.
pub struct CommandOutput {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
    pub timed_out: bool,
    pub truncated: bool,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
    pub stdout_total_bytes: u64,
    pub stderr_total_bytes: u64,
    pub stdout_omitted_bytes: u64,
    pub stderr_omitted_bytes: u64,
}

impl CommandOutput {
    fn empty(exit_code: i32, timed_out: bool) -> Self {
        Self {
            stdout: String::new(),
            stderr: String::new(),
            exit_code,
            timed_out,
            truncated: false,
            stdout_truncated: false,
            stderr_truncated: false,
            stdout_total_bytes: 0,
            stderr_total_bytes: 0,
            stdout_omitted_bytes: 0,
            stderr_omitted_bytes: 0,
        }
    }

    fn from_formatted(
        stdout: FormattedStream,
        stderr: FormattedStream,
        exit_code: i32,
        timed_out: bool,
    ) -> Self {
        let truncated = stdout.truncated || stderr.truncated;
        Self {
            stdout: stdout.text,
            stderr: stderr.text,
            exit_code,
            timed_out,
            truncated,
            stdout_truncated: stdout.truncated,
            stderr_truncated: stderr.truncated,
            stdout_total_bytes: stdout.total_bytes,
            stderr_total_bytes: stderr.total_bytes,
            stdout_omitted_bytes: stdout.omitted_bytes,
            stderr_omitted_bytes: stderr.omitted_bytes,
        }
    }
}

/// Strip ANSI escape sequences from text.
fn strip_ansi(s: &str) -> String {
    ANSI_RE.replace_all(s, "").into_owned()
}

/// Trim an incomplete multi-byte UTF-8 sequence at the end of `slice` so slicing
/// at a raw byte cap (`head_cap`) never turns a valid multi-byte codepoint into `U+FFFD`.
fn utf8_trim_incomplete_end(slice: &[u8]) -> &[u8] {
    if slice.is_empty() {
        return slice;
    }
    let max_back = slice.len().min(3);
    for back in 1..=max_back {
        let idx = slice.len() - back;
        let b = slice[idx];
        if (b & 0x80) == 0 {
            return slice;
        }
        if (b & 0xC0) != 0x80 {
            let expected_len = if (b & 0xE0) == 0xC0 {
                2
            } else if (b & 0xF0) == 0xE0 {
                3
            } else if (b & 0xF8) == 0xF0 {
                4
            } else {
                1
            };
            if back < expected_len {
                return &slice[..idx];
            }
            return slice;
        }
    }
    slice
}

/// Skip orphaned UTF-8 continuation bytes (`0x80..0xBF`) at the start of `slice`
/// when a rolling tail slice landed mid-codepoint.
fn utf8_trim_leading_continuations(slice: &[u8]) -> &[u8] {
    let skip = slice
        .iter()
        .take(3)
        .take_while(|&&b| (b & 0xC0) == 0x80)
        .count();
    &slice[skip..]
}

#[cfg(test)]
fn append_bounded(kept: &mut Vec<u8>, chunk: &[u8], limit: usize, truncated: &mut bool) {
    let mut total_bytes = kept.len() as u64;
    append_bounded_tracked(kept, chunk, limit, truncated, &mut total_bytes);
}

fn append_bounded_tracked(
    kept: &mut Vec<u8>,
    chunk: &[u8],
    limit: usize,
    truncated: &mut bool,
    total_bytes: &mut u64,
) {
    *total_bytes = total_bytes.saturating_add(chunk.len() as u64);
    if limit == 0 || chunk.is_empty() {
        *truncated |= !chunk.is_empty();
        return;
    }
    if !*truncated && kept.len() + chunk.len() <= limit {
        kept.extend_from_slice(chunk);
        return;
    }
    *truncated = true;
    let head_cap = limit / 3;
    let tail_cap = limit.saturating_sub(head_cap);
    if kept.len() < head_cap {
        let need = head_cap - kept.len();
        let take = need.min(chunk.len());
        kept.extend_from_slice(&chunk[..take]);
        let rest = &chunk[take..];
        if tail_cap > 0 && !rest.is_empty() {
            let tail_take = rest.len().min(tail_cap);
            kept.extend_from_slice(&rest[rest.len() - tail_take..]);
        }
        return;
    }
    if tail_cap == 0 {
        kept.truncate(head_cap);
        return;
    }
    let mut combined_tail = Vec::with_capacity(kept.len().saturating_sub(head_cap) + chunk.len());
    combined_tail.extend_from_slice(&kept[head_cap..]);
    combined_tail.extend_from_slice(chunk);
    let keep_from = combined_tail.len().saturating_sub(tail_cap);
    kept.truncate(head_cap);
    kept.extend_from_slice(&combined_tail[keep_from..]);
}

async fn drain_available<R>(
    reader: &mut R,
    kept: &mut Vec<u8>,
    truncated: &mut bool,
    total_bytes: &mut u64,
    window: Duration,
) where
    R: tokio::io::AsyncRead + Unpin,
{
    let deadline = Instant::now() + window;
    let mut chunk = [0_u8; 8192];
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        match tokio::time::timeout(remaining, reader.read(&mut chunk)).await {
            Ok(Ok(0)) | Ok(Err(_)) | Err(_) => break,
            Ok(Ok(read)) => append_bounded_tracked(
                kept,
                &chunk[..read],
                MAX_OUTPUT_BYTES,
                truncated,
                total_bytes,
            ),
        }
    }
}

fn format_lines_head_tail(text: &str, max_lines: usize) -> (String, bool, usize) {
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() <= max_lines {
        return (text.to_string(), false, text.len());
    }
    let head_count = max_lines / 3;
    let tail_count = max_lines.saturating_sub(head_count);
    let head = lines[..head_count].join("\n");
    let tail = lines[lines.len().saturating_sub(tail_count)..].join("\n");
    let kept_bytes = head.len().saturating_add(tail.len());
    (
        format!(
            "{}\n... [stderr truncated at {} lines] ...\n{}",
            head, max_lines, tail
        ),
        true,
        kept_bytes,
    )
}

#[cfg(test)]
fn format_captured_output(bytes: &[u8], byte_truncated: bool, max_lines: Option<usize>) -> String {
    format_captured_output_meta(bytes, byte_truncated, bytes.len() as u64, max_lines).text
}

/// Advance `cut` past any inline `[REDACTED...]` marker (and optional immediately
/// following closing quote) so head/tail slicing never bisects a redaction marker.
fn advance_past_redaction_marker(text: &str, mut cut: usize) -> usize {
    cut = text.floor_char_boundary(cut.min(text.len()));
    let win_start = text.floor_char_boundary(cut.saturating_sub(64));
    if let Some(rel_open) = text[win_start..cut].rfind("[REDACTED") {
        let marker_start = win_start + rel_open;
        if let Some(rel_close) = text[marker_start..].find(']') {
            let mut marker_end = marker_start + rel_close + 1;
            if marker_end >= cut && !text[marker_start + 1..marker_end - 1].contains('[') {
                if text
                    .as_bytes()
                    .get(marker_end)
                    .is_some_and(|b| matches!(b, b'"' | b'\''))
                {
                    marker_end += 1;
                }
                return marker_end.min(text.len());
            }
        }
    }
    cut
}

fn format_captured_output_meta(
    bytes: &[u8],
    byte_truncated: bool,
    total_bytes: u64,
    max_lines: Option<usize>,
) -> FormattedStream {
    const STREAM_BOUNDED_REDACT_THRESHOLD: usize = 8 * 1024 * 1024;
    let total_bytes = total_bytes.max(bytes.len() as u64);
    let head_cap = MAX_OUTPUT_BYTES / 3;
    let tail_cap = MAX_OUTPUT_BYTES.saturating_sub(head_cap);
    if byte_truncated && bytes.len() > head_cap {
        let (head_clean, tail_clean) = if bytes.len() > STREAM_BOUNDED_REDACT_THRESHOLD {
            crate::safety::redact::redact_large_stream_head_tail(
                bytes, true, head_cap, tail_cap, strip_ansi,
            )
        } else {
            let joined_clean = match (
                total_bytes <= bytes.len() as u64,
                std::str::from_utf8(bytes),
            ) {
                (true, Ok(valid)) => strip_ansi(valid),
                _ => {
                    let head_raw = utf8_trim_incomplete_end(&bytes[..head_cap]);
                    let tail_raw = utf8_trim_leading_continuations(&bytes[head_cap..]);
                    let mut s = strip_ansi(&String::from_utf8_lossy(head_raw));
                    s.push_str(&strip_ansi(&String::from_utf8_lossy(tail_raw)));
                    s
                }
            };
            // Redact the complete captured stream ONCE BEFORE splitting into head and tail
            // so split secrets and PEM blocks straddling `head_cap` never leak across the cut!
            let whole_redacted =
                crate::safety::redact::redact_stream_before_truncation(&joined_clean, true);
            let split_at = advance_past_redaction_marker(&whole_redacted, head_cap);
            let head_slice = &whole_redacted[..split_at];
            let raw_tail_slice = &whole_redacted[split_at..];
            let tail_slice = if raw_tail_slice.len() > tail_cap {
                let tail_from = raw_tail_slice
                    .ceil_char_boundary(raw_tail_slice.len().saturating_sub(tail_cap));
                let tail_from = advance_past_redaction_marker(raw_tail_slice, tail_from);
                &raw_tail_slice[tail_from..]
            } else {
                raw_tail_slice
            };
            let head_checked =
                crate::safety::redact::redact_stream_before_truncation(head_slice, true);
            let tail_checked = crate::safety::redact::redact_stream_before_truncation(
                tail_slice.trim_matches(['\r', '\n']),
                true,
            );
            (head_checked, tail_checked)
        };
        let head_trimmed = head_clean.trim_end_matches(['\r', '\n']);
        let tail_trimmed = tail_clean.trim_matches(['\r', '\n']);
        let (head_out, tail_out) = if let Some(max_lines) = max_lines {
            let head_keep = (max_lines / 3).max(1);
            let tail_keep = max_lines.saturating_sub(head_keep).max(1);
            let h: Vec<&str> = head_trimmed.lines().take(head_keep).collect();
            let t_all: Vec<&str> = tail_trimmed.lines().collect();
            let t_start = t_all.len().saturating_sub(tail_keep);
            (h.join("\n"), t_all[t_start..].join("\n"))
        } else {
            (head_trimmed.to_string(), tail_trimmed.to_string())
        };
        let kept_bytes = (head_out.len() + tail_out.len()) as u64;
        return FormattedStream {
            text: format!(
                "{}\n... [output truncated at {} bytes] ...\n{}",
                head_out, MAX_OUTPUT_BYTES, tail_out
            ),
            truncated: true,
            total_bytes,
            omitted_bytes: total_bytes.saturating_sub(kept_bytes),
        };
    }

    let cleaned_raw = strip_ansi(&String::from_utf8_lossy(bytes));
    let cleaned_redacted =
        crate::safety::redact::redact_stream_before_truncation(&cleaned_raw, byte_truncated);
    let cleaned = cleaned_redacted.trim_end_matches(['\r', '\n']);
    if let Some(max_lines) = max_lines {
        let (output, line_truncated, kept_bytes) = format_lines_head_tail(cleaned, max_lines);
        if byte_truncated {
            let text = if output.is_empty() {
                format!("... [output truncated at {} bytes]", MAX_OUTPUT_BYTES)
            } else {
                format!(
                    "{}\n... [output truncated at {} bytes]",
                    output, MAX_OUTPUT_BYTES
                )
            };
            return FormattedStream {
                text,
                truncated: true,
                total_bytes,
                omitted_bytes: total_bytes.saturating_sub(kept_bytes as u64),
            };
        }
        if line_truncated {
            return FormattedStream {
                text: output,
                truncated: true,
                total_bytes,
                omitted_bytes: total_bytes.saturating_sub(kept_bytes as u64),
            };
        }
        FormattedStream {
            text: output,
            truncated: false,
            total_bytes,
            omitted_bytes: 0,
        }
    } else if byte_truncated {
        let text = if cleaned.is_empty() {
            format!("... [output truncated at {} bytes]", MAX_OUTPUT_BYTES)
        } else {
            format!(
                "{}\n... [output truncated at {} bytes]",
                cleaned, MAX_OUTPUT_BYTES
            )
        };
        FormattedStream {
            text,
            truncated: true,
            total_bytes,
            omitted_bytes: total_bytes.saturating_sub(cleaned.len() as u64),
        }
    } else {
        FormattedStream {
            text: cleaned.to_string(),
            truncated: false,
            total_bytes,
            omitted_bytes: 0,
        }
    }
}

/// Parse the deliberately narrow persistent-cwd syntax used on non-Unix
/// shells without applying POSIX escaping rules to Windows backslashes.
/// Returns `None` when the command is not a standalone safe `cd`; the inner
/// option is `None` for bare `cd` and `Some(path)` for an explicit operand.
#[cfg(any(not(unix), test))]
fn parse_nonunix_standalone_cd(command: &str) -> Option<Option<String>> {
    let command = command.trim();
    let prefix = command.get(..2)?;
    if !prefix.eq_ignore_ascii_case("cd") {
        return None;
    }
    let rest = &command[2..];
    if !rest.is_empty() && !rest.chars().next().is_some_and(char::is_whitespace) {
        return None;
    }
    let operand = rest.trim();
    if operand.is_empty() {
        return Some(None);
    }
    if operand
        .chars()
        .any(|c| matches!(c, '&' | '|' | ';' | '<' | '>' | '\r' | '\n' | '\0'))
    {
        return None;
    }
    let path = match (operand.chars().next(), operand.chars().last()) {
        (Some(first @ ('\'' | '"')), Some(last)) if first == last && operand.len() >= 2 => {
            let inner = &operand[1..operand.len() - 1];
            if inner.contains(first) {
                return None;
            }
            inner
        }
        (Some('\'' | '"'), _) | (_, Some('\'' | '"')) => return None,
        _ if operand.chars().any(char::is_whitespace) => return None,
        _ => operand,
    };
    Some(Some(path.to_string()))
}

fn is_pty_env_assignment(word: &str) -> bool {
    let Some((name, _)) = word.split_once('=') else {
        return false;
    };
    if name.is_empty() {
        return false;
    }
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn harvest_pty_inline_env(words: &[String], env: &mut std::collections::HashMap<String, String>) {
    let mut start = 0usize;
    if words
        .first()
        .is_some_and(|w| matches!(w.as_str(), "export" | "local" | "readonly"))
    {
        start = 1;
    }
    for w in &words[start..] {
        if is_pty_env_assignment(w) {
            if let Some((k, v)) = w.split_once('=') {
                env.insert(k.to_string(), v.to_string());
            }
        } else if start == 0 {
            break;
        }
    }
}

fn extract_pty_command_substitutions(cmd: &str) -> Vec<String> {
    let mut subs = Vec::new();
    let chars: Vec<(usize, char)> = cmd.char_indices().collect();
    let mut i = 0usize;
    let mut in_single = false;
    while i < chars.len() {
        let (_, c) = chars[i];
        if c == '\'' && (i == 0 || chars[i - 1].1 != '\\') {
            in_single = !in_single;
            i += 1;
            continue;
        }
        let is_sub = !in_single
            && matches!(c, '$' | '<' | '>')
            && (c == '$' || i == 0 || chars[i - 1].1 != c)
            && i + 1 < chars.len()
            && chars[i + 1].1 == '(';
        if is_sub {
            let start = chars.get(i + 2).map_or(cmd.len(), |(idx, _)| *idx);
            let mut depth = 1usize;
            let mut sub_single = false;
            i += 2;
            let mut end = cmd.len();
            while i < chars.len() {
                if chars[i].1 == '\'' && chars[i - 1].1 != '\\' {
                    sub_single = !sub_single;
                } else if !sub_single && chars[i].1 == '(' && chars[i - 1].1 != '\\' {
                    depth += 1;
                } else if !sub_single && chars[i].1 == ')' && chars[i - 1].1 != '\\' {
                    depth -= 1;
                    if depth == 0 {
                        end = chars[i].0;
                        break;
                    }
                }
                i += 1;
            }
            if start < end {
                subs.push(cmd[start..end].to_string());
            }
        } else if !in_single && c == '`' && (i == 0 || chars[i - 1].1 != '\\') {
            let start = chars.get(i + 1).map_or(cmd.len(), |(idx, _)| *idx);
            i += 1;
            let mut end = cmd.len();
            while i < chars.len() {
                if chars[i].1 == '`' && chars[i - 1].1 != '\\' {
                    end = chars[i].0;
                    break;
                }
                i += 1;
            }
            if start < end {
                subs.push(cmd[start..end].to_string());
            }
        }
        i += 1;
    }
    subs
}

fn split_pty_shell_segments(cmd: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let bytes = cmd.as_bytes();
    let mut start = 0usize;
    let mut i = 0usize;
    let mut quote: u8 = 0;
    let mut in_backtick = false;
    let mut cmd_sub_depth = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if quote != 0 {
            if b == b'\\' && quote == b'"' && cfg!(unix) && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == quote {
                quote = 0;
            }
            i += 1;
            continue;
        }
        if cfg!(unix) && b == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if in_backtick {
            if b == b'`' {
                in_backtick = false;
            }
            i += 1;
            continue;
        }
        if b == b'`' {
            in_backtick = true;
            i += 1;
            continue;
        }
        if b == b'\'' || b == b'"' {
            quote = b;
            i += 1;
            continue;
        }
        if matches!(b, b'$' | b'<' | b'>') && i + 1 < bytes.len() && bytes[i + 1] == b'(' {
            cmd_sub_depth += 1;
            i += 2;
            continue;
        }
        if cmd_sub_depth > 0 {
            if b == b'(' {
                cmd_sub_depth += 1;
            } else if b == b')' {
                cmd_sub_depth -= 1;
            }
            i += 1;
            continue;
        }
        if matches!(b, b';' | b'\n' | b'\r' | b'(' | b')') {
            if start < i {
                parts.push(&cmd[start..i]);
            }
            start = i + 1;
        } else if (b == b'|' || b == b'&') && i + 1 < bytes.len() && bytes[i + 1] == b {
            if start < i {
                parts.push(&cmd[start..i]);
            }
            start = i + 2;
            i += 1;
        } else if b == b'|' {
            if start < i {
                parts.push(&cmd[start..i]);
            }
            if i + 1 < bytes.len() && bytes[i + 1] == b'&' {
                start = i + 2;
                i += 1;
            } else {
                start = i + 1;
            }
        } else if b == b'&' {
            let prev_redir = i > 0 && (bytes[i - 1] == b'>' || bytes[i - 1] == b'<');
            let next_redir = i + 1 < bytes.len() && bytes[i + 1] == b'>';
            if !prev_redir && !next_redir {
                if start < i {
                    parts.push(&cmd[start..i]);
                }
                start = i + 1;
            }
        }
        i += 1;
    }
    if start < bytes.len() {
        parts.push(&cmd[start..]);
    }
    parts
}

fn tokenize_pty_shell_words(seg: &str) -> Result<Vec<String>> {
    enum RawTok {
        Word(String),
        Redir,
    }

    let bytes = seg.as_bytes();
    let mut raw: Vec<RawTok> = Vec::new();
    let mut cur = String::new();
    let mut has_tok = false;
    let mut quote: u8 = 0;
    let mut i = 0usize;

    let flush = |raw: &mut Vec<RawTok>, cur: &mut String, has_tok: &mut bool| {
        if *has_tok {
            raw.push(RawTok::Word(std::mem::take(cur)));
            *has_tok = false;
        }
    };

    while i < bytes.len() {
        let b = bytes[i];
        if quote != 0 {
            if cfg!(unix) && b == b'\\' && quote == b'"' && i + 1 < bytes.len() {
                i += 1;
                let ch = seg[i..].chars().next().unwrap_or(' ');
                cur.push(ch);
                i += ch.len_utf8();
                has_tok = true;
                continue;
            }
            if b == quote {
                quote = 0;
                i += 1;
                has_tok = true;
                continue;
            }
            let ch = seg[i..].chars().next().unwrap_or(' ');
            cur.push(ch);
            i += ch.len_utf8();
            has_tok = true;
            continue;
        }
        if b == b'\'' || b == b'"' {
            quote = b;
            has_tok = true;
            i += 1;
            continue;
        }
        if cfg!(unix) && b == b'\\' && i + 1 < bytes.len() {
            i += 1;
            let ch = seg[i..].chars().next().unwrap_or(' ');
            if ch != '\n' {
                cur.push(ch);
                has_tok = true;
            }
            i += ch.len_utf8();
            continue;
        }
        if matches!(b, b'$' | b'<' | b'>') && i + 1 < bytes.len() && bytes[i + 1] == b'(' {
            let start = i;
            let mut depth = 1usize;
            let mut sq: u8 = 0;
            i += 2;
            while i < bytes.len() {
                let sb = bytes[i];
                if sq != 0 {
                    if sb == b'\\' && sq == b'"' && i + 1 < bytes.len() {
                        i += 2;
                        continue;
                    }
                    if sb == sq {
                        sq = 0;
                    }
                    i += 1;
                    continue;
                }
                if sb == b'\'' || sb == b'"' {
                    sq = sb;
                    i += 1;
                    continue;
                }
                if sb == b'(' {
                    depth += 1;
                } else if sb == b')' {
                    depth -= 1;
                    if depth == 0 {
                        i += 1;
                        break;
                    }
                }
                i += 1;
            }
            cur.push_str(&seg[start..i]);
            has_tok = true;
            continue;
        }
        if matches!(b, b'<' | b'>') || (b == b'&' && i + 1 < bytes.len() && bytes[i + 1] == b'>') {
            if has_tok && !cur.is_empty() && cur.bytes().all(|d| d.is_ascii_digit()) {
                cur.clear();
                has_tok = false;
            } else {
                flush(&mut raw, &mut cur, &mut has_tok);
            }
            if b == b'&' {
                i += 2;
                if i < bytes.len() && bytes[i] == b'>' {
                    i += 1;
                }
            } else {
                let op_ch = b;
                i += 1;
                while i < bytes.len() && matches!(bytes[i], b'<' | b'>' | b'&' | b'|' | b'-') {
                    if bytes[i] != op_ch && !matches!(bytes[i], b'&' | b'|' | b'-') {
                        break;
                    }
                    i += 1;
                }
            }
            raw.push(RawTok::Redir);
            continue;
        }
        let ch = seg[i..].chars().next().unwrap_or(' ');
        if ch.is_whitespace() {
            flush(&mut raw, &mut cur, &mut has_tok);
            i += ch.len_utf8();
            continue;
        }
        cur.push(ch);
        has_tok = true;
        i += ch.len_utf8();
    }
    flush(&mut raw, &mut cur, &mut has_tok);

    if quote != 0 {
        let mentions_cd = raw.iter().any(|t| {
            matches!(t, RawTok::Word(w) if matches!(w.to_ascii_lowercase().as_str(), "cd" | "chdir" | "pushd" | "popd"))
        });
        if mentions_cd {
            bail!("Unmatched quote in PTY directory change command");
        }
    }

    let mut words = Vec::with_capacity(raw.len());
    let mut idx = 0usize;
    while idx < raw.len() {
        match &raw[idx] {
            RawTok::Word(w) => {
                words.push(w.clone());
                idx += 1;
            }
            RawTok::Redir => {
                idx += if matches!(raw.get(idx + 1), Some(RawTok::Word(_))) {
                    2
                } else {
                    1
                };
            }
        }
    }
    Ok(words)
}

#[cfg(not(unix))]
fn take_shared_drain(shared: &std::sync::Mutex<(Vec<u8>, bool, u64)>) -> (Vec<u8>, bool, u64) {
    match shared.lock() {
        Ok(mut guard) => std::mem::take(&mut *guard),
        Err(poisoned) => std::mem::take(&mut *poisoned.into_inner()),
    }
}

#[cfg(not(unix))]
async fn drain_bounded<R>(
    mut reader: R,
    limit: usize,
    shared: Arc<std::sync::Mutex<(Vec<u8>, bool, u64)>>,
) -> std::io::Result<(Vec<u8>, bool, u64)>
where
    R: AsyncRead + Unpin,
{
    let mut buffer = [0_u8; 8192];
    loop {
        let read = reader.read(&mut buffer).await?;
        if read == 0 {
            break;
        }
        if let Ok(mut guard) = shared.lock() {
            let (ref mut kept, ref mut truncated, ref mut total_bytes) = *guard;
            append_bounded_tracked(kept, &buffer[..read], limit, truncated, total_bytes);
        }
    }
    Ok(take_shared_drain(&shared))
}

#[cfg(unix)]
fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\"'\"'"))
}

/// Validate a command against the shared dangerous-pattern blocklist.
fn check_dangerous_patterns(command: &str) -> Result<()> {
    if let Some(pattern) = super::find_dangerous_shell_pattern(command) {
        bail!("Blocked potentially dangerous shell pattern: {}", pattern);
    }
    Ok(())
}

/// Well-known shell executable names. A bare `shell` argument resolving
/// through PATH is only accepted when it is one of these.
fn is_known_shell_name(name: &str) -> bool {
    matches!(
        name,
        "sh" | "bash"
            | "zsh"
            | "ksh"
            | "dash"
            | "ash"
            | "csh"
            | "tcsh"
            | "fish"
            | "elvish"
            | "xonsh"
            | "nu"
            | "nushell"
            | "pwsh"
            | "powershell"
            | "cmd"
            | "busybox"
    )
}

/// System directories that may legitimately host a shell binary. Shells in
/// these locations are trusted by (name, directory); everything else must
/// pass the full workspace path policy below.
const TRUSTED_SHELL_DIRS: &[&str] = &[
    "/bin",
    "/usr/bin",
    "/sbin",
    "/usr/sbin",
    "/opt/homebrew/bin",
    "/opt/homebrew/sbin",
    "/usr/local/bin",
    "/opt/local/bin",
    "/run/current-system/sw/bin",
];

/// Validate the `shell` argument of `pty_shell start`.
///
/// The operand is SPAWNED as a process, so an arbitrary path here is a
/// code-execution primitive: `pty_shell {action: "start", shell:
/// "/tmp/evil"}` would execute whatever the attacker parked there. The
/// default shells (the omitted case resolves to `$SHELL` or `/bin/bash`)
/// are trusted by construction and never validated here. An explicit
/// `shell` must be (in order):
///
/// 1. Bare NAME resolved by the OS through PATH — allowed only when it is
///    a known shell name (`bash`, `zsh`, `cmd`, …).
/// 2. A known shell binary inside a trusted system shell directory
///    (`/bin/bash`, `/usr/bin/fish`, `/opt/homebrew/bin/zsh`, …).
/// 3. A path that passes the full workspace path policy
///    ([`validate_tool_path`]) — a project-local shell under the workspace
///    or in an explicitly allowed directory.
///
/// Anything else is refused. The system-shell carve-out (rules 1–2) is the
/// deliberate exception the 2026-09-21 review's sweep allows for this
/// class: the strict file-tool policy alone would refuse `/bin/bash`, which
/// is the tool's documented default and would make legitimate shell
/// sessions unusable.
fn validate_shell_argument(shell: &str, safety: &SafetyConfig) -> Result<()> {
    if shell.is_empty() {
        bail!("shell must not be empty");
    }
    if shell.contains('\0') {
        bail!("shell path contains null bytes");
    }
    // Bare names resolve through PATH; allow only known shell names.
    if !shell.contains('/') && !shell.contains('\\') {
        if is_known_shell_name(shell) {
            return Ok(());
        }
        bail!("refusing unknown shell executable from PATH: {shell}");
    }
    let path = std::path::Path::new(shell);
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if is_known_shell_name(name) {
        if let Some(dir) = path.parent().and_then(|d| d.to_str()) {
            if TRUSTED_SHELL_DIRS.contains(&dir) {
                return Ok(());
            }
        }
    }
    // Fallback: the path must obey the workspace path policy (denied
    // patterns, workspace containment or allowed list, symlink escapes).
    validate_tool_path(shell, safety)
}

fn select_shell_argument(
    explicit: Option<&str>,
    env_shell: Option<&str>,
    safety: &SafetyConfig,
    windows: bool,
) -> Result<String> {
    let fallback = if windows { "cmd" } else { "/bin/bash" };
    if let Some(shell) = explicit {
        validate_shell_argument(shell, safety)?;
        return Ok(shell.to_string());
    }
    if let Some(candidate) = env_shell {
        if validate_shell_argument(candidate, safety).is_ok() {
            return Ok(candidate.to_string());
        }
        tracing::warn!(
            shell = %candidate,
            fallback,
            "ignoring unsafe SHELL value for pty session"
        );
    }
    Ok(fallback.to_string())
}

/// Remove sessions that have been idle longer than [`IDLE_TIMEOUT`].
async fn cleanup_idle_sessions(sessions: &RwLock<HashMap<String, SharedPtySession>>) {
    let candidates: Vec<_> = sessions
        .read()
        .await
        .iter()
        .map(|(id, session)| (id.clone(), Arc::clone(session)))
        .collect();
    for (id, shared) in candidates {
        // An active command owns this session lock and refreshed
        // `last_activity` before starting; skip it without delaying unrelated
        // sessions or actions.
        let Ok(mut session) = shared.try_lock() else {
            continue;
        };
        if session.last_activity.elapsed() <= IDLE_TIMEOUT {
            continue;
        }
        let removed = {
            let mut map = sessions.write().await;
            if map
                .get(&id)
                .is_some_and(|current| Arc::ptr_eq(current, &shared))
            {
                map.remove(&id);
                true
            } else {
                false
            }
        };
        if removed {
            session.close().await;
            release_session_resource(&id);
        }
    }
}

/// Mark the registry entry of a closed (reaped) session released.
fn release_session_resource(session_id: &str) {
    use crate::resources::{ResourceHandle, ResourceRegistry};
    let session = crate::resources::session_id();
    ResourceRegistry::global().release_where("pty session closed and reaped", |r| {
        r.session == session
            && matches!(&r.handle, ResourceHandle::Pty { session_id: s, .. } if s == session_id)
    });
}

async fn shared_session(id: &str) -> Option<SharedPtySession> {
    SESSIONS.read().await.get(id).cloned()
}

/// Whether session `id` of this process has exited (reaping the shell).
/// `None` if the session is not in this process's map.
pub(crate) async fn session_exited(id: &str) -> Option<bool> {
    let shared = shared_session(id).await?;
    let mut session = tokio::time::timeout(Duration::from_secs(1), shared.lock())
        .await
        .ok()?;
    Some(!session.is_alive())
}

/// Signal session `id`'s process tree (teardown). `false` if the session is
/// not in this process's map.
pub(crate) async fn signal_session(id: &str, force: bool) -> bool {
    let Some(shared) = shared_session(id).await else {
        return false;
    };
    let Ok(mut session) = tokio::time::timeout(Duration::from_secs(1), shared.lock()).await else {
        return false;
    };
    session.signal_tree(force);
    true
}

/// Drop session `id` from the map after teardown confirmed it exited.
pub(crate) async fn forget_session(id: &str) {
    let shared = SESSIONS.write().await.remove(id);
    if let Some(shared) = shared {
        let mut session = shared.lock().await;
        session.close().await;
        release_session_resource(id);
    }
}

/// Immediately terminate, reap, and release all active PTY sessions and their
/// complete descendant process trees (`P1.7` hard cancellation `<= 5s` exit).
///
/// Drains the global session table first so subsequent tasks can immediately
/// start clean sessions without stale slot exhaustion, zombie PTYs, or leaked ports.
pub async fn cancel_all_active_sessions() -> usize {
    let drained: Vec<(String, SharedPtySession)> = {
        let mut map = SESSIONS.write().await;
        map.drain().collect()
    };
    let count = drained.len();
    for (id, shared) in drained {
        if let Ok(mut session) = tokio::time::timeout(Duration::from_secs(2), shared.lock()).await {
            session.close().await;
        }
        release_session_resource(&id);
    }
    count
}

// ---------------------------------------------------------------------------
// Tool implementation
// ---------------------------------------------------------------------------

/// Interactive PTY shell tool that maintains persistent shell sessions.
#[derive(Default)]
pub struct PtyShellTool {
    /// Per-instance safety config for path-policy enforcement; falls back to
    /// the process-global config when `None`.
    pub safety_config: Option<SafetyConfig>,
}

impl PtyShellTool {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_safety_config(config: SafetyConfig) -> Self {
        Self {
            safety_config: Some(config),
        }
    }
}

#[derive(Deserialize)]
struct PtyArgs {
    action: String,
    #[serde(default)]
    session_id: Option<String>,
    #[serde(default)]
    command: Option<String>,
    #[serde(default)]
    shell: Option<String>,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default = "default_timeout")]
    timeout_secs: u64,
    #[serde(default)]
    cols: Option<u16>,
    #[serde(default)]
    rows: Option<u16>,
}

fn default_timeout() -> u64 {
    60
}

#[async_trait]
impl Tool for PtyShellTool {
    fn name(&self) -> &str {
        "pty_shell"
    }

    fn description(&self) -> &str {
        "Interactive shell processes that persist across invocations within a task \
         (closed when the task ends). Standalone 'cd <path>' updates a validated persistent \
         working directory; each other command runs in an isolated child shell, so environment, \
         aliases, functions and traps do not carry into later calls. \
         Supports multiple concurrent sessions with automatic idle cleanup. \
         Actions: start, send, read, resize, status, list, close."
    }

    fn schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["start", "send", "read", "resize", "status", "list", "close"],
                    "description": "Action to perform on the session ('list' returns all active sessions)"
                },
                "session_id": {
                    "type": "string",
                    "description": "Session ID (required for all actions except 'start' and 'list')"
                },
                "command": {
                    "type": "string",
                    "description": "Command to send (required for 'send' action)"
                },
                "shell": {
                    "type": "string",
                    "description": "Shell to use (for 'start' action; defaults to a validated $SHELL or /bin/bash)"
                },
                "cwd": {
                    "type": "string",
                    "description": "Initial working directory (for 'start' action; must resolve inside the workspace root)"
                },
                "timeout_secs": {
                    "type": "integer",
                    "default": 60,
                    "description": "Timeout for command completion in seconds (max 3600)"
                },
                "cols": {
                    "type": "integer",
                    "description": "Terminal columns (for 'resize' action)"
                },
                "rows": {
                    "type": "integer",
                    "description": "Terminal rows (for 'resize' action)"
                }
            },
            "required": ["action"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let args: PtyArgs = serde_json::from_value(args)?;

        // Run idle cleanup before every action.
        cleanup_idle_sessions(&SESSIONS).await;

        match args.action.as_str() {
            "start" => self.handle_start(args).await,
            "send" => self.handle_send(args).await,
            "read" => self.handle_read(args).await,
            "resize" => self.handle_resize(args).await,
            "status" => self.handle_status(args).await,
            "list" => self.handle_list().await,
            "close" => self.handle_close(args).await,
            other => bail!("Unknown pty_shell action: {}", other),
        }
    }
}

/// Best-effort synchronous read of a live PTY session's current working
/// directory, for pre-dispatch path and headless-read vetting (`shell_call_cwd`).
pub fn session_cwd_blocking(session_id: &str) -> Option<String> {
    let sessions = SESSIONS.try_read().ok()?;
    let shared = sessions.get(session_id)?;
    let session = shared.try_lock().ok()?;
    Some(session.cwd.to_string_lossy().into_owned())
}

impl PtyShellTool {
    async fn handle_start(&self, args: PtyArgs) -> Result<Value> {
        self.handle_start_with_store_and_registry(
            args,
            &SESSIONS,
            crate::resources::ResourceRegistry::global(),
        )
        .await
    }

    async fn handle_start_with_store_and_registry(
        &self,
        args: PtyArgs,
        sessions_store: &RwLock<HashMap<String, SharedPtySession>>,
        registry: &crate::resources::ResourceRegistry,
    ) -> Result<Value> {
        ensure_host_pty_allowed_in_current_sandbox_mode()?;
        if sessions_store.read().await.len() >= MAX_SESSIONS {
            bail!(
                "Maximum number of concurrent sessions ({}) reached. \
                 Close an existing session first.",
                MAX_SESSIONS
            );
        }

        let session_id = Uuid::new_v4().to_string();
        let shell = args.shell.as_deref();
        let safety = resolve_safety_config(self.safety_config.as_ref());
        let session = PtySession::new_with_cwd(shell, args.cwd.as_deref(), safety).await?;
        let cwd = session.cwd.display().to_string();
        let pid = session.pid();
        let shared = Arc::new(Mutex::new(session));

        let active_sessions = {
            let mut sessions = sessions_store.write().await;
            // Recheck after the async spawn so concurrent starts cannot race
            // past the global limit.
            if sessions.len() >= MAX_SESSIONS {
                drop(sessions);
                shared.lock().await.close().await;
                bail!(
                    "Maximum number of concurrent sessions ({}) reached. \
                     Close an existing session first.",
                    MAX_SESSIONS
                );
            }
            sessions.insert(session_id.clone(), Arc::clone(&shared));
            sessions.len()
        };

        if let Some(pid) = pid {
            use crate::resources::{NewResource, ResourceHandle, ResourceKind};
            if let Err(err) = registry.register(NewResource::new(
                ResourceKind::Pty,
                ResourceHandle::Pty {
                    session_id: session_id.clone(),
                    pid,
                    pgid: cfg!(unix).then_some(pid),
                    start_time: crate::resources::driver::process_start_time(pid),
                },
                format!("pty_shell {}", shell.unwrap_or("default shell")),
            )) {
                // Never leave an untracked PTY shell session running: remove it
                // from the active session store, kill its process group, and
                // reap the child cleanly before propagating the error.
                {
                    let mut sessions = sessions_store.write().await;
                    if sessions
                        .get(&session_id)
                        .is_some_and(|current| Arc::ptr_eq(current, &shared))
                    {
                        sessions.remove(&session_id);
                    }
                }
                shared.lock().await.close().await;
                return Err(err).with_context(|| {
                    format!("Failed to persist pty_shell session resource for '{session_id}'")
                });
            }
        }
        Ok(serde_json::json!({
            "status": "started",
            "session_id": session_id,
            "cwd": cwd,
            "active_sessions": active_sessions
        }))
    }

    async fn handle_send(&self, args: PtyArgs) -> Result<Value> {
        ensure_host_pty_allowed_in_current_sandbox_mode()?;
        let session_id = args
            .session_id
            .as_deref()
            .context("session_id is required for 'send' action")?;
        let command = args
            .command
            .as_deref()
            .context("command is required for 'send' action")?;

        // Validate command length.
        if command.len() > MAX_COMMAND_LENGTH {
            bail!(
                "Command exceeds maximum length of {} characters",
                MAX_COMMAND_LENGTH
            );
        }

        // Enforce `--offline` zero-egress policy before dangerous-pattern checks or session lookup,
        // matching `shell_exec` so blocked commands always report `offline_egress_blocked`.
        if crate::boot::offline_fallback::is_process_offline_mode() {
            let session_cwd = SESSIONS
                .read()
                .await
                .get(session_id)
                .cloned()
                .and_then(|s| s.try_lock().ok().map(|g| g.cwd.clone()));
            crate::tools::enforce_offline_shell_command(
                command,
                &std::collections::HashMap::new(),
                session_cwd.as_deref(),
                "pty_shell",
            )?;
        }

        // Check dangerous patterns.
        check_dangerous_patterns(command)?;

        let shared = SESSIONS
            .read()
            .await
            .get(session_id)
            .cloned()
            .context(format!("No session found with id: {}", session_id))?;
        let mut session = shared.lock().await;

        if !session.is_alive() {
            drop(session);
            let mut sessions = SESSIONS.write().await;
            if sessions
                .get(session_id)
                .is_some_and(|current| Arc::ptr_eq(current, &shared))
            {
                sessions.remove(session_id);
            }
            release_session_resource(session_id);
            bail!("Session {} has terminated", session_id);
        }

        let result = session.send_command(command, args.timeout_secs).await?;

        Ok(serde_json::json!({
            "session_id": session_id,
            "stdout": result.stdout,
            "stderr": result.stderr,
            "exit_code": result.exit_code,
            "timed_out": result.timed_out,
            "truncated": result.truncated,
            "stdout_truncated": result.stdout_truncated,
            "stderr_truncated": result.stderr_truncated,
            "stdout_total_bytes": result.stdout_total_bytes,
            "stderr_total_bytes": result.stderr_total_bytes,
            "stdout_omitted_bytes": result.stdout_omitted_bytes,
            "stderr_omitted_bytes": result.stderr_omitted_bytes
        }))
    }

    async fn handle_read(&self, args: PtyArgs) -> Result<Value> {
        let session_id = args
            .session_id
            .as_deref()
            .context("session_id is required for 'read' action")?;

        let shared = SESSIONS
            .read()
            .await
            .get(session_id)
            .cloned()
            .context(format!("No session found with id: {}", session_id))?;
        let mut session = shared.lock().await;

        let snapshot = session.read_output_snapshot().await?;

        Ok(serde_json::json!({
            "session_id": session_id,
            "output": snapshot.text,
            "truncated": snapshot.truncated,
            "total_bytes": snapshot.total_bytes,
            "omitted_bytes": snapshot.omitted_bytes
        }))
    }

    async fn handle_resize(&self, args: PtyArgs) -> Result<Value> {
        let session_id = args
            .session_id
            .as_deref()
            .context("session_id is required for 'resize' action")?;

        let cols = args.cols.unwrap_or(80);
        let rows = args.rows.unwrap_or(24);

        let shared = SESSIONS
            .read()
            .await
            .get(session_id)
            .cloned()
            .context(format!("No session found with id: {}", session_id))?;
        let mut session = shared.lock().await;

        session.resize(cols, rows);

        Ok(serde_json::json!({
            "session_id": session_id,
            "cols": cols,
            "rows": rows,
            "status": "resized"
        }))
    }

    async fn handle_status(&self, args: PtyArgs) -> Result<Value> {
        let session_id = args
            .session_id
            .as_deref()
            .context("session_id is required for 'status' action")?;

        let shared = SESSIONS
            .read()
            .await
            .get(session_id)
            .cloned()
            .context(format!("No session found with id: {}", session_id))?;
        let mut session = shared.lock().await;

        let alive = session.is_alive();
        let idle_secs = session.last_activity.elapsed().as_secs();
        let age_secs = session.created_at.elapsed().as_secs();

        Ok(serde_json::json!({
            "session_id": session_id,
            "alive": alive,
            "idle_secs": idle_secs,
            "age_secs": age_secs,
            "cwd": session.cwd.display().to_string(),
            "cols": session.cols,
            "rows": session.rows
        }))
    }

    async fn handle_list(&self) -> Result<Value> {
        let entries: Vec<(String, SharedPtySession)> = {
            let sessions = SESSIONS.read().await;
            sessions
                .iter()
                .map(|(k, v)| (k.clone(), Arc::clone(v)))
                .collect()
        };
        let mut list = Vec::with_capacity(entries.len());
        for (session_id, shared) in entries {
            if let Ok(mut session) = shared.try_lock() {
                list.push(serde_json::json!({
                    "session_id": session_id,
                    "alive": session.is_alive(),
                    "idle_secs": session.last_activity.elapsed().as_secs(),
                    "age_secs": session.created_at.elapsed().as_secs(),
                    "cwd": session.cwd.display().to_string(),
                    "cols": session.cols,
                    "rows": session.rows,
                    "busy": false
                }));
            } else {
                list.push(serde_json::json!({
                    "session_id": session_id,
                    "busy": true
                }));
            }
        }
        Ok(serde_json::json!({
            "active_sessions": list.len(),
            "max_sessions": MAX_SESSIONS,
            "sessions": list
        }))
    }

    async fn handle_close(&self, args: PtyArgs) -> Result<Value> {
        let session_id = args
            .session_id
            .as_deref()
            .context("session_id is required for 'close' action")?;

        let (shared, remaining_sessions) = {
            let mut sessions = SESSIONS.write().await;
            let shared = sessions
                .remove(session_id)
                .context(format!("No session found with id: {}", session_id))?;
            (shared, sessions.len())
        };
        let mut session = shared.lock().await;

        session.close().await;
        release_session_resource(session_id);

        Ok(serde_json::json!({
            "status": "closed",
            "session_id": session_id,
            "remaining_sessions": remaining_sessions
        }))
    }
}

#[cfg(test)]
#[path = "../../tests/unit/tools/pty_shell/pty_shell_test.rs"]
mod tests;

#[cfg(all(test, unix))]
mod persist_failure_tests {
    use super::*;

    #[tokio::test]
    async fn start_kills_pty_session_removes_entry_and_returns_error_when_registry_persist_fails() {
        let dir = tempfile::tempdir().expect("tempdir");
        let ws_dir = dir.path().join("workspace");
        std::fs::create_dir_all(&ws_dir).expect("create isolated workspace dir");
        let canon_ws = ws_dir.canonicalize().expect("canonicalize workspace dir");
        let blocker = dir.path().join("not-a-directory");
        std::fs::write(&blocker, b"blocker").expect("write blocker file");
        let failing_registry =
            crate::resources::ResourceRegistry::at_path(blocker.join("resources.json"));
        let local_sessions: RwLock<HashMap<String, SharedPtySession>> = RwLock::new(HashMap::new());

        let safety = SafetyConfig {
            allowed_paths: vec![format!("{}/**", canon_ws.display())],
            ..SafetyConfig::default()
        };
        let tool = PtyShellTool::with_safety_config(safety);
        let args = PtyArgs {
            action: "start".to_string(),
            session_id: None,
            command: None,
            shell: Some("/bin/sh".to_string()),
            cwd: None,
            timeout_secs: default_timeout(),
            cols: None,
            rows: None,
        };

        let result = crate::tools::workspace_root::scope(
            crate::tools::workspace_root::WorkspaceRoot::fixed(canon_ws),
            tokio::time::timeout(
                Duration::from_secs(10),
                tool.handle_start_with_store_and_registry(args, &local_sessions, &failing_registry),
            ),
        )
        .await
        .expect("persist failure must terminate and reap PTY session promptly");

        let err = result.expect_err(
            "persist failure must fail pty_shell start instead of leaving it untracked",
        );
        let msg = format!("{err:#}");
        assert!(
            msg.contains("Failed to persist pty_shell session resource"),
            "unexpected error: {msg}"
        );
        assert!(
            local_sessions.read().await.is_empty(),
            "failed persist must remove the session from the active store"
        );
        assert!(
            failing_registry.unreleased().is_empty(),
            "failed persist must leave no registry entry behind"
        );
    }

    #[tokio::test]
    async fn container_sandbox_mode_blocks_pty_shell_start_and_send_even_for_existing_session() {
        let dir = tempfile::tempdir().expect("tempdir");
        let canon_ws = dir.path().canonicalize().expect("canonicalize tempdir");
        let safety = SafetyConfig {
            allowed_paths: vec![format!("{}/**", canon_ws.display())],
            ..SafetyConfig::default()
        };
        let ws_root = crate::tools::workspace_root::WorkspaceRoot::fixed(canon_ws);
        let mut pre_sandbox_session = crate::tools::workspace_root::scope(
            ws_root.clone(),
            crate::tools::shell_exec::scope_test_container_sandbox_enabled(
                false,
                PtySession::new(Some("/bin/sh"), safety.clone()),
            ),
        )
        .await
        .expect("host pty session allowed when sandbox is disabled");

        let start_err = match crate::tools::workspace_root::scope(
            ws_root,
            crate::tools::shell_exec::scope_test_container_sandbox_enabled(
                true,
                PtySession::new(Some("/bin/sh"), safety),
            ),
        )
        .await
        {
            Ok(mut unexpected) => {
                unexpected.close().await;
                panic!("PtySession::new must fail when container sandbox mode is active");
            }
            Err(err) => err,
        };
        assert!(
            start_err
                .to_string()
                .contains("pty_shell is disabled while container sandbox mode is active"),
            "unexpected start error: {start_err}"
        );

        let send_err = crate::tools::shell_exec::scope_test_container_sandbox_enabled(
            true,
            pre_sandbox_session.send_command("echo should_not_run", 5),
        )
        .await
        .err()
        .expect("PtySession::send_command must fail when container sandbox mode is active");
        assert!(
            send_err
                .to_string()
                .contains("pty_shell is disabled while container sandbox mode is active"),
            "unexpected send error: {send_err}"
        );

        pre_sandbox_session.close().await;
    }

    #[test]
    fn p1_3_pty_format_captured_output_redacts_split_secrets_and_pem_tails_across_truncation() {
        let head_cap = MAX_OUTPUT_BYTES / 3;
        let pad_len = head_cap.saturating_sub(24);
        let mut raw = "a".repeat(pad_len);
        // Secret quoted value cut right across `head_cap`, followed by a headless PEM tail
        // ending with `-----END RSA PRIVATE KEY-----` in the post-truncation tail segment!
        raw.push_str("\nAPI_SECRET=\"PtyHeadCutSecretValue1234567890\"\n");
        raw.push_str(&"b\n".repeat(400));
        raw.push_str("MIIEpAIBAAKCAQEAPtyTailPemBodySecret9999==\n-----END RSA PRIVATE KEY-----\n");
        let formatted = format_captured_output(raw.as_bytes(), true, None);
        assert!(
            formatted.contains("... [output truncated at "),
            "{formatted}"
        );
        assert!(
            !formatted.contains("PtyHeadCutSecretValue")
                && !formatted.contains("ecretValue1234567890")
                && !formatted.contains("PtyTailPemBodySecret9999"),
            "pty format_captured_output leaked secret across head/tail truncation: {formatted}"
        );

        // Also verify a PEM block whose BEGIN header is in head and body+END span across `head_cap` into tail!
        let mut split_pem = "x".repeat(head_cap.saturating_sub(40));
        split_pem.push_str("\n-----BEGIN RSA PRIVATE KEY-----\n");
        split_pem.push_str(&"MIIEpAIBAAKCAQEASplitAcrossHeadTailPemLine8888==\n".repeat(40));
        split_pem.push_str("-----END RSA PRIVATE KEY-----\nafter_pem_ok\n");
        let fmt_pem = format_captured_output(split_pem.as_bytes(), true, None);
        assert!(fmt_pem.contains("after_pem_ok"), "{fmt_pem}");
        assert!(
            !fmt_pem.contains("SplitAcrossHeadTailPemLine8888"),
            "split PEM across head_cap leaked: {fmt_pem}"
        );
    }

    #[tokio::test]
    async fn p1_2_pty_shell_start_cwd_rejects_outside_workspace_symlinks_and_private_dirs() {
        let dir = tempfile::tempdir().expect("tempdir");
        let ws = std::fs::canonicalize(dir.path()).expect("canon ws");
        let outside = tempfile::tempdir().expect("outside tempdir");
        let sub_ok = ws.join("sub_ok");
        let dot_git = ws.join(".git");
        std::fs::create_dir_all(&sub_ok).unwrap();
        std::fs::create_dir_all(&dot_git).unwrap();
        std::os::unix::fs::symlink(outside.path(), ws.join("escape_link")).unwrap();
        std::os::unix::fs::symlink(&dot_git, ws.join("git_link")).unwrap();

        let tool = PtyShellTool::new();
        assert!(tool.schema()["properties"]["cwd"].is_object());

        let ws_root = crate::tools::workspace_root::WorkspaceRoot::fixed(ws.clone());
        for bad_cwd in [
            "../outside",
            "/etc",
            outside.path().to_str().unwrap(),
            "escape_link",
            ".git",
            "git_link",
            "",
        ] {
            let res = crate::tools::workspace_root::scope(
                ws_root.clone(),
                crate::tools::shell_exec::scope_test_container_sandbox_enabled(
                    false,
                    PtySession::new_with_cwd(
                        Some("/bin/sh"),
                        Some(bad_cwd),
                        SafetyConfig::default(),
                    ),
                ),
            )
            .await;
            if let Ok(mut unexpected) = res {
                unexpected.close().await;
                panic!("expected PTY start cwd `{bad_cwd}` to be rejected");
            }
        }

        let mut ok_session = crate::tools::workspace_root::scope(
            ws_root.clone(),
            crate::tools::shell_exec::scope_test_container_sandbox_enabled(
                false,
                PtySession::new_with_cwd(Some("/bin/sh"), Some("sub_ok"), SafetyConfig::default()),
            ),
        )
        .await
        .expect("valid workspace subdirectory cwd must succeed");
        assert_eq!(ok_session.cwd, sub_ok);
        let pwd_out = crate::tools::workspace_root::scope(
            ws_root,
            crate::tools::shell_exec::scope_test_container_sandbox_enabled(
                false,
                ok_session.send_command("pwd", 5),
            ),
        )
        .await
        .expect("pwd");
        assert_eq!(std::path::Path::new(pwd_out.stdout.trim()), sub_ok);
        ok_session.close().await;
    }

    #[tokio::test]
    async fn p1_2_pty_shell_session_id_cwd_bound_and_reverified_by_device_mesh_baseline() {
        let dir = tempfile::tempdir().expect("tempdir");
        let ws = std::fs::canonicalize(dir.path()).expect("canon ws");
        let sub_a = ws.join("sub_a");
        let sub_b = ws.join("sub_b");
        std::fs::create_dir_all(&sub_a).unwrap();
        std::fs::create_dir_all(&sub_b).unwrap();

        let tool = PtyShellTool::new();
        let ws_root = crate::tools::workspace_root::WorkspaceRoot::fixed(ws.clone());
        let started = crate::tools::workspace_root::scope(
            ws_root.clone(),
            crate::tools::shell_exec::scope_test_container_sandbox_enabled(
                false,
                tool.execute(serde_json::json!({
                    "action": "start",
                    "cwd": "sub_a"
                })),
            ),
        )
        .await
        .expect("start pty session");
        let sid = started["session_id"].as_str().unwrap().to_string();

        let send_args = serde_json::json!({
            "action": "send",
            "session_id": sid,
            "command": "touch local.txt"
        });
        let can_args = crate::evolve::server::device_mesh::canonicalize_json_bytes(&send_args);
        let (_root, snap, _payload) =
            crate::evolve::server::device_mesh::capture_shell_workspace_baseline(
                &ws,
                "pty_shell",
                &send_args,
                &can_args,
            )
            .expect("capture pty_shell session_id baseline");
        assert_eq!(snap.effective_cwd, sub_a);
        assert_eq!(
            snap.pty_session_binding.as_ref().map(|(_, p)| p.as_path()),
            Some(sub_a.as_path())
        );
        assert!(
            snap.targets
                .iter()
                .any(|t| t.path == sub_a.join("local.txt")),
            "pty_shell relative write target must resolve against persistent session cwd `sub_a`"
        );

        // Mutate the live session's `cwd` to `sub_b` and verify `verify_shell_workspace_snapshot_live` fails closed!
        {
            let sessions = SESSIONS.read().await;
            let shared = sessions.get(&sid).expect("live session");
            let mut guard = shared.lock().await;
            guard.cwd = sub_b.clone();
        }
        let args_sha = crate::evolve::server::device_mesh::sha256_hex(&can_args);
        let drift_err = crate::evolve::server::device_mesh::verify_shell_workspace_snapshot_live(
            &snap,
            "pty_shell",
            &can_args,
            &args_sha,
        )
        .expect_err("live pty_shell session_id cwd drift must fail TOCTOU revalidation");
        assert!(
            drift_err.contains("drifted"),
            "unexpected pty_shell cwd drift error: {drift_err}"
        );
        // Verify closing the session causes subsequent staging for `sid` to fail closed!
        let _ = crate::tools::workspace_root::scope(
            ws_root,
            tool.execute(serde_json::json!({
                "action": "close",
                "session_id": sid
            })),
        )
        .await;
        assert!(
            crate::evolve::server::device_mesh::capture_shell_workspace_baseline(
                &ws,
                "pty_shell",
                &send_args,
                &can_args,
            )
            .is_err(),
            "closed pty_shell session_id must fail closed"
        );
    }

    #[tokio::test]
    async fn p2_6_pty_send_command_rejects_bare_cd_outside_cd_compound_cd_and_symlink_swap() {
        let dir = tempfile::tempdir().expect("tempdir");
        let ws = std::fs::canonicalize(dir.path()).expect("canon ws");
        let outside = tempfile::tempdir().expect("outside tempdir");
        let sub_a = ws.join("sub_a");
        let sub_b = ws.join("sub_b");
        std::fs::create_dir_all(&sub_a).unwrap();
        std::fs::create_dir_all(&sub_b).unwrap();
        std::os::unix::fs::symlink(outside.path(), ws.join("outside_link")).unwrap();

        let ws_root = crate::tools::workspace_root::WorkspaceRoot::fixed(ws.clone());
        // Even with an overly broad `allowed_paths: ["/**"]`, PTY cwd MUST stay confined to `ws`!
        let broad_safety = SafetyConfig {
            allowed_paths: vec!["/**".to_string()],
            denied_paths: Vec::new(),
            ..Default::default()
        };

        let mut session = crate::tools::workspace_root::scope(
            ws_root.clone(),
            crate::tools::shell_exec::scope_test_container_sandbox_enabled(
                false,
                PtySession::new(Some("/bin/sh"), broad_safety),
            ),
        )
        .await
        .expect("spawn confined PTY session");

        // 1. Bare `cd`, `cd /etc`, `cd /etc && pwd`, `cd ~`, `cd -`, `pushd /etc`, subshells, and
        //    symlinks escaping workspace must ALL be rejected before reaching the shell!
        for bad_cmd in [
            "cd",
            "cd /etc",
            "cd /etc && pwd",
            "cd /etc; pwd",
            "false || cd /etc",
            "(cd /etc && pwd)",
            "pushd /etc",
            "pushd",
            "cd ~",
            "cd -",
            "cd outside_link && pwd",
            "cd sub_a && cd ../.. && pwd",
            "sh -c 'cd /etc && pwd'",
        ] {
            let err = crate::tools::workspace_root::scope(
                ws_root.clone(),
                crate::tools::shell_exec::scope_test_container_sandbox_enabled(
                    false,
                    session.send_command(bad_cmd, 5),
                ),
            )
            .await
            .err()
            .unwrap_or_else(|| panic!("expected `{bad_cmd}` to be rejected in pty_shell"));
            assert!(
                !err.to_string().is_empty(),
                "expected non-empty error for `{bad_cmd}`"
            );
            assert_eq!(
                session.cwd, ws,
                "rejected command `{bad_cmd}` must leave session.cwd unchanged"
            );
        }

        // 2. Valid standalone `cd sub_a` and compound `cd sub_b && pwd` inside workspace succeed.
        crate::tools::workspace_root::scope(
            ws_root.clone(),
            crate::tools::shell_exec::scope_test_container_sandbox_enabled(
                false,
                session.send_command("cd sub_a", 5),
            ),
        )
        .await
        .expect("cd sub_a inside workspace must succeed");
        assert_eq!(session.cwd, sub_a);

        let compound_ok = crate::tools::workspace_root::scope(
            ws_root.clone(),
            crate::tools::shell_exec::scope_test_container_sandbox_enabled(
                false,
                session.send_command("cd ../sub_b && pwd", 5),
            ),
        )
        .await
        .expect("compound cd ../sub_b && pwd inside workspace must succeed");
        assert_eq!(std::path::Path::new(compound_ok.stdout.trim()), sub_b);
        assert_eq!(
            session.cwd, sub_a,
            "isolated compound command must keep persistent session.cwd at sub_a"
        );

        // 3. Swap `sub_a` with a symlink after `cd sub_a` — `O_DIRECTORY | O_NOFOLLOW` + `(st_dev, st_ino)`
        //    pinning must detect the swap immediately before command execution!
        std::fs::remove_dir(&sub_a).unwrap();
        std::os::unix::fs::symlink(outside.path(), &sub_a).unwrap();
        let swap_err = crate::tools::workspace_root::scope(
            ws_root,
            crate::tools::shell_exec::scope_test_container_sandbox_enabled(
                false,
                session.send_command("pwd", 5),
            ),
        )
        .await
        .err()
        .expect("swapping session.cwd with a symlink must fail closed before execution");
        assert!(
            swap_err.to_string().contains("PTY cwd"),
            "unexpected symlink-swap error: {swap_err:#}"
        );

        session.close().await;
    }

    #[test]
    fn pty_post_drain_guard_kills_lingering_descendants_and_prevents_false_clean_exit() {
        // 1. Clean exit with zero active job processes disarms and preserves exit code 0.
        let mut clean_guard = crate::tools::process_guard::ProcessGroupGuard::new(None);
        let mut clean_stderr = Vec::new();
        let mut clean_total = 0u64;
        let clean_ec = finalize_pty_post_drain_guard(
            &mut clean_guard,
            false,
            0,
            &mut clean_stderr,
            &mut clean_total,
        );
        assert_eq!(clean_ec, 0);
        assert!(clean_stderr.is_empty());
        assert!(!clean_guard.is_armed());

        // 2. Inherited pipe held open past drain grace forces kill, diagnostic, and exit_code -1.
        let mut pipe_guard = crate::tools::process_guard::ProcessGroupGuard::new(None);
        let mut pipe_stderr = b"child stderr".to_vec();
        let mut pipe_total = pipe_stderr.len() as u64;
        let pipe_ec = finalize_pty_post_drain_guard(
            &mut pipe_guard,
            true,
            0,
            &mut pipe_stderr,
            &mut pipe_total,
        );
        assert_eq!(pipe_ec, -1);
        assert!(!pipe_guard.is_armed());
        let pipe_msg = String::from_utf8_lossy(&pipe_stderr);
        assert!(pipe_msg.contains("child stderr"));
        assert!(pipe_msg.contains("[pty_shell] Command left lingering descendant processes"));

        // 3. Pipes closed cleanly, but Windows Job Object still reports active processes:
        //    must NOT disarm cleanly; must kill job and report exit_code -1.
        let mut job_guard = crate::tools::process_guard::ProcessGroupGuard::new(None);
        job_guard.set_simulated_active_job_processes_for_test(true);
        let mut job_stderr = Vec::new();
        let mut job_total = 0u64;
        let job_ec = finalize_pty_post_drain_guard(
            &mut job_guard,
            false,
            0,
            &mut job_stderr,
            &mut job_total,
        );
        assert_eq!(job_ec, -1);
        assert!(!job_guard.is_armed());
        assert!(job_guard.was_killed_for_test());
        assert!(!job_guard.was_disarmed_cleanly_for_test());
        assert!(String::from_utf8_lossy(&job_stderr)
            .contains("[pty_shell] Command left lingering descendant processes"));

        // 4. Windows Job Object accounting query failure (unknown/None) ALSO fails closed:
        //    must NOT disarm cleanly; must trigger kill() and return exit_code -1.
        let mut unknown_guard = crate::tools::process_guard::ProcessGroupGuard::new(None);
        unknown_guard.set_simulated_job_accounting_unknown_for_test(true);
        let mut unknown_stderr = Vec::new();
        let mut unknown_total = 0u64;
        let unknown_ec = finalize_pty_post_drain_guard(
            &mut unknown_guard,
            false,
            0,
            &mut unknown_stderr,
            &mut unknown_total,
        );
        assert_eq!(unknown_ec, -1);
        assert!(!unknown_guard.is_armed());
        assert!(unknown_guard.was_killed_for_test());
        assert!(!unknown_guard.was_disarmed_cleanly_for_test());
        assert!(String::from_utf8_lossy(&unknown_stderr)
            .contains("[pty_shell] Command left lingering descendant processes"));
    }

    #[test]
    fn prepare_pty_shell_launch_cwd_rejects_unc_and_long_paths_for_windows_cmd_exe() {
        let unc = std::path::Path::new(r"\\server\share\repo");
        let err = prepare_pty_shell_launch_cwd("cmd", unc, true)
            .expect_err("UNC cwd must fail closed for Windows cmd.exe PTY session");
        assert!(err
            .to_string()
            .contains("silently falls back to C:\\Windows"));

        let long_path = std::path::PathBuf::from(format!(r"\\?\C:\{}", "d".repeat(250)));
        let long_err =
            prepare_pty_shell_launch_cwd(r"C:\Windows\System32\cmd.exe", &long_path, true)
                .expect_err(">=248-char cwd must fail closed for Windows cmd.exe PTY session");
        assert!(long_err
            .to_string()
            .contains("silently falls back to C:\\Windows"));

        // Non-cmd shells (PowerShell / Unix sh) do not silently fall back to C:\Windows.
        assert_eq!(
            prepare_pty_shell_launch_cwd("pwsh", unc, true).expect("pwsh accepts UNC"),
            unc
        );
        assert_eq!(
            prepare_pty_shell_launch_cwd("cmd", std::path::Path::new(r"\\?\C:\repo"), true)
                .expect("short verbatim drive path simplified for cmd.exe"),
            std::path::PathBuf::from(r"C:\repo")
        );
    }
}
