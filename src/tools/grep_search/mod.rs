//! Grep search tool - searches file contents using regex patterns.
//!
//! When `ripgrep` (`rg`) is installed, it is used for fast searches with
//! automatic exclusion of VCS/build directories and binary files.  If `rg` is
//! not available the tool falls back to a built-in regex walker.

use crate::config::SafetyConfig;
use crate::safety::process_env::SanitizedEnvExt;
use crate::tools::file::{
    read_handle_to_string_capped, resolve_safety_config, validate_tool_path, MAX_SOURCE_READ_SIZE,
};
use crate::tools::Tool;
use anyhow::{Context, Result};
use async_trait::async_trait;
use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;
use tracing::instrument;
use walkdir::WalkDir;

pub mod prompt;

/// Maximum number of compiled regex patterns to cache.
const REGEX_CACHE_MAX: usize = 64;

/// Maximum length of a user-supplied regex pattern (bytes).
pub(crate) const MAX_PATTERN_LENGTH: usize = 1_000;

/// Maximum compiled regex size (bytes).
const MAX_REGEX_SIZE: usize = 1 << 20; // 1 MB

/// Global cache of compiled regex patterns.
static REGEX_CACHE: LazyLock<Mutex<HashMap<String, Regex>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Timeout for a single grep search operation.
const GREP_TIMEOUT: Duration = Duration::from_secs(10);

/// Maximum combined `stdout + stderr` bytes captured from a `ripgrep` subprocess (4 MiB).
pub(crate) const RG_MAX_TOTAL_OUTPUT_BYTES: usize = 4 * 1024 * 1024;

/// Per-file `--max-count` limit passed to `ripgrep` so single-file match floods stop early.
pub(crate) const RG_MAX_MATCHES_PER_FILE: usize = 50_000;

/// Directory globs passed to ripgrep after caller-supplied globs so an
/// include pattern cannot re-admit private state, generated output, or
/// dependency trees during broad discovery. These mirror the shared
/// `retain_repository_entry` policy used by the built-in backend. Search
/// entry points separately reject private roots because ripgrep evaluates
/// these patterns relative to its selected root.
const REPOSITORY_EXCLUSION_GLOBS: &[&str] = &[
    "!.*/",
    "!.git/",
    "!.claude/",
    "!.codex/",
    "!.agents/",
    "!.qwen/",
    "!.superpowers/",
    "!.selfware/",
    "!.worktrees/",
    "!target/",
    "!*_target/",
    "!.fingerprint/",
    "!node_modules/",
    "!vendor/",
    "!dist/",
    "!build/",
    "!out/",
    "!coverage/",
    "!artifacts/",
    "!__pycache__/",
    "!.next/",
    "!.nuxt/",
    "!.svelte-kit/",
    "!.turbo/",
    "!.cache/",
    "!.pytest_cache/",
    "!.mypy_cache/",
    "!.ruff_cache/",
    "!.venv/",
    "!venv/",
    "!.ssh/",
    "!.aws/",
    "!.gnupg/",
];

#[derive(Default)]
struct GrepPruneStats {
    pruned_private_dirs: std::cell::Cell<usize>,
    first_error: std::cell::RefCell<Option<String>>,
}

impl GrepPruneStats {
    /// Root-aware directory pruning for the grep walkers. Child private-discovery
    /// and dot-directories (except the active worktree's own root `.git`) are
    /// pruned and counted into `walk_errors`, while non-dot build/dependency/
    /// virtualenv directories remain silent exclusions.
    fn retain_entry(&self, entry: &walkdir::DirEntry, explicit_tool_results_root: bool) -> bool {
        if explicit_tool_results_root {
            if entry.depth() == 0 {
                return true;
            }
            if entry.file_type().is_dir()
                && crate::evolve::graph::is_dot_directory_name(entry.file_name())
            {
                self.pruned_private_dirs
                    .set(self.pruned_private_dirs.get().saturating_add(1));
                let mut first = self.first_error.borrow_mut();
                if first.is_none() {
                    *first = Some(format!("pruned dot-directory '{}'", entry.path().display()));
                }
                return false;
            }
            return true;
        }
        if entry.depth() == 0 {
            return !crate::safety::source_context::discovery_root_is_private(entry.path());
        }
        if !entry.file_type().is_dir() {
            return true;
        }
        if crate::safety::source_context::is_private_discovery_dir_name(entry.file_name())
            || crate::evolve::graph::is_dot_directory_name(entry.file_name())
        {
            let is_active_worktree_git =
                entry.depth() == 1 && entry.file_type().is_dir() && entry.file_name() == ".git";
            if !is_active_worktree_git {
                self.pruned_private_dirs
                    .set(self.pruned_private_dirs.get().saturating_add(1));
                let mut first = self.first_error.borrow_mut();
                if first.is_none() {
                    let kind = if crate::safety::source_context::is_private_discovery_dir_name(
                        entry.file_name(),
                    ) {
                        "private discovery directory"
                    } else {
                        "dot-directory"
                    };
                    *first = Some(format!("pruned {kind} '{}'", entry.path().display()));
                }
            }
            return false;
        }
        !crate::evolve::graph::is_excluded_repository_directory(entry.file_name())
            && !entry.path().join("pyvenv.cfg").is_file()
    }
}

/// Extract a strict UTF-8 path from ripgrep `--json` `data.path`.
/// Returns `Ok(Some(path))` for valid non-empty UTF-8 `"text"`, `Ok(None)` for
/// empty `"text"`, or `Err(optional_base64_key)` when ripgrep encoded a
/// non-UTF-8 path under `"bytes"`.
pub(crate) fn extract_rg_json_match_path(
    path_obj: &Value,
) -> std::result::Result<Option<&str>, Option<&str>> {
    if let Some(text) = path_obj.get("text").and_then(|t| t.as_str()) {
        if text.is_empty() {
            return Ok(None);
        }
        return Ok(Some(text));
    }
    if path_obj.get("bytes").is_some() {
        return Err(path_obj.get("bytes").and_then(|b| b.as_str()));
    }
    Ok(None)
}

pub(crate) fn strict_builtin_entry_utf8<'a>(
    entry_name: &'a std::ffi::OsStr,
    entry_path: &'a Path,
) -> Option<(&'a str, &'a str)> {
    Some((entry_name.to_str()?, entry_path.to_str()?))
}

pub(crate) fn is_single_link_regular_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    let ft = meta.file_type();
    if ft.is_symlink() || !ft.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        meta.nlink() == 1
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;

        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .ok()
            .and_then(|file| {
                crate::safety::source_context::validate_broad_discovery_file_handle(&file).ok()
            })
            .is_some()
    }
    #[cfg(not(any(unix, windows)))]
    {
        false
    }
}

/// Return a cached `Regex` for `pattern`, compiling and caching it on first use.
pub(crate) fn cached_regex(pattern: &str) -> Result<Regex> {
    if pattern.len() > MAX_PATTERN_LENGTH {
        anyhow::bail!(
            "Regex pattern too long ({} bytes, max {})",
            pattern.len(),
            MAX_PATTERN_LENGTH
        );
    }

    let mut cache = REGEX_CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    if let Some(re) = cache.get(pattern) {
        return Ok(re.clone());
    }

    let re = RegexBuilder::new(pattern)
        .size_limit(MAX_REGEX_SIZE)
        .build()
        .context("Invalid or too-complex regex pattern")?;

    if cache.len() >= REGEX_CACHE_MAX {
        cache.clear();
    }

    cache.insert(pattern.to_owned(), re.clone());
    Ok(re)
}

/// Check whether the `rg` binary is available on PATH.
fn rg_available() -> bool {
    let mut cmd = std::process::Command::new("rg");
    cmd.sanitized_env().arg("--version");
    crate::tools::process_guard::std_output_bounded_in_process_group(
        &mut cmd,
        std::time::Duration::from_secs(5),
        64 * 1024,
    )
    .map(|o| o.status.success())
    .unwrap_or(false)
}

/// Build the ripgrep invocation for a search.
///
/// Every model-supplied string is bound so rg can never read it as an option:
/// the pattern goes through `--regexp=<pattern>` and the globs through
/// `--glob=<glob>` (the `=` form attaches the value to its flag, so a leading
/// `-` stays part of the value), and the search root sits after a `--`
/// terminator. Previously the pattern was a bare positional, so
/// `{"pattern":"--pre=sh"}` made rg run `sh <file>` on every searched file —
/// and grep_search runs without confirmation in every mode (review, 0.9.2).
#[cfg(test)]
fn build_rg_command(
    pattern: &str,
    path: &str,
    case_insensitive: bool,
    include_pattern: Option<&str>,
    exclude_pattern: Option<&str>,
) -> std::process::Command {
    build_rg_command_inner(
        pattern,
        path,
        case_insensitive,
        include_pattern,
        exclude_pattern,
        false,
    )
}

#[cfg(test)]
fn build_rg_command_inner(
    pattern: &str,
    path: &str,
    case_insensitive: bool,
    include_pattern: Option<&str>,
    exclude_pattern: Option<&str>,
    allow_tool_results: bool,
) -> std::process::Command {
    build_rg_command_with_program(
        Path::new("rg"),
        RG_MAX_MATCHES_PER_FILE,
        pattern,
        path,
        case_insensitive,
        include_pattern,
        exclude_pattern,
        allow_tool_results,
    )
}

#[allow(clippy::too_many_arguments)]
fn build_rg_command_with_program(
    rg_program: &Path,
    max_matches_per_file: usize,
    pattern: &str,
    path: &str,
    case_insensitive: bool,
    include_pattern: Option<&str>,
    exclude_pattern: Option<&str>,
    allow_tool_results: bool,
) -> std::process::Command {
    let mut cmd = std::process::Command::new(rg_program);
    cmd.sanitized_env();
    crate::tools::workspace_root::CommandRootExt::in_workspace_root(&mut cmd);
    cmd.arg("--json")
        .arg("--line-number")
        .arg("--column")
        .arg("--hidden")
        // `-g` does not case-fold unless asked, so `!.git/` must also cover `.GIT`.
        .arg("--glob-case-insensitive")
        .arg("--max-filesize")
        .arg("10M")
        .arg(format!("--max-count={}", max_matches_per_file.max(1)));

    if case_insensitive {
        cmd.arg("-i");
    }
    if let Some(include) = include_pattern {
        cmd.arg(format!("--glob={}", include));
    }
    if let Some(exclude) = exclude_pattern {
        cmd.arg(format!("--glob=!{}", exclude));
    }

    // Keep these last: ripgrep resolves overlapping glob rules by precedence,
    // so a caller's broad include must not re-admit private state.
    for excluded_glob in REPOSITORY_EXCLUSION_GLOBS {
        if allow_tool_results && *excluded_glob == "!.selfware/" {
            continue;
        }
        cmd.arg("-g").arg(excluded_glob);
    }

    // Pattern bound to its flag; path after the option terminator.
    cmd.arg(format!("--regexp={}", pattern)).arg("--").arg(path);
    cmd
}

struct RgExecOptions<'a> {
    rg_program: &'a Path,
    timeout: Duration,
    max_total_output_bytes: usize,
    max_matches_per_file: usize,
    cancel: Option<&'a std::sync::atomic::AtomicBool>,
}

impl Default for RgExecOptions<'static> {
    fn default() -> Self {
        Self {
            rg_program: Path::new("rg"),
            timeout: GREP_TIMEOUT,
            max_total_output_bytes: RG_MAX_TOTAL_OUTPUT_BYTES,
            max_matches_per_file: RG_MAX_MATCHES_PER_FILE,
            cancel: None,
        }
    }
}

struct RgBoundedProcessOutput {
    status: Option<std::process::ExitStatus>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    output_capped: bool,
}

#[derive(Debug)]
enum RgRunFailure {
    TimedOut(Duration),
    Cancelled,
    DescendantLingering(anyhow::Error),
    Other(anyhow::Error),
}

fn trim_incomplete_trailing_json_line(mut bytes: Vec<u8>) -> Vec<u8> {
    if bytes.is_empty() || bytes.last() == Some(&b'\n') {
        return bytes;
    }
    match bytes.iter().rposition(|&b| b == b'\n') {
        Some(last_nl) => {
            bytes.truncate(last_nl + 1);
            bytes
        }
        None => {
            bytes.clear();
            bytes
        }
    }
}

/// Spawn `cmd` in an isolated process group (`process_group(0)` on Unix) with
/// [`crate::tools::process_guard::ProcessGroupGuard`], enforcing a hard wall-clock
/// `timeout`, external cancellation token, and combined `max_total_output_bytes`
/// cap across `stdout + stderr`.
///
/// On timeout, cancellation, or output-cap overflow, the entire child process
/// group is killed (`killpg(SIGKILL)` while the leader is still unreaped), the
/// leader is reaped, and process-group emptiness is verified before returning.
fn run_rg_bounded_in_process_group(
    cmd: &mut std::process::Command,
    timeout: Duration,
    max_total_output_bytes: usize,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> std::result::Result<RgBoundedProcessOutput, RgRunFailure> {
    use std::io::Read;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{mpsc, Arc};

    cmd.stdin(std::process::Stdio::null());
    cmd.stdout(std::process::Stdio::piped());
    cmd.stderr(std::process::Stdio::piped());

    let (mut child, mut guard) =
        crate::tools::process_guard::spawn_std_command_in_job_suspended(cmd).map_err(|err| {
            RgRunFailure::Other(anyhow::Error::new(err).context("Failed to spawn ripgrep"))
        })?;

    let pgid = child.id();
    let cap_exceeded = Arc::new(AtomicBool::new(false));
    let shared_bytes_used = Arc::new(Mutex::new(0usize));
    let reaped_lock = Arc::new(Mutex::new(false));
    let terminator = guard.terminator(Arc::clone(&reaped_lock));
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    fn terminate_pg_and_reap(
        guard: &mut crate::tools::process_guard::ProcessGroupGuard,
        child: &mut std::process::Child,
        reaped_lock: &Mutex<bool>,
        pgid: u32,
        kill_direct_child: bool,
    ) -> std::io::Result<Option<std::process::ExitStatus>> {
        {
            let mut reaped = reaped_lock.lock().unwrap_or_else(|e| e.into_inner());
            if !*reaped {
                guard.kill();
                if kill_direct_child {
                    let _ = child.kill();
                }
                *reaped = true;
            } else {
                guard.disarm();
            }
        }
        let status =
            crate::tools::process_guard::wait_std_child_bounded(child, Duration::from_millis(500))?;
        let _ = crate::tools::process_guard::verify_process_group_empty_bounded(
            pgid,
            Duration::from_millis(250),
        );
        Ok(status)
    }

    fn spawn_capped_pipe_reader<R: Read + Send + 'static>(
        pipe: Option<R>,
        max_total_output_bytes: usize,
        shared_bytes_used: Arc<Mutex<usize>>,
        cap_exceeded: Arc<AtomicBool>,
        terminator: crate::tools::process_guard::ProcessGroupTerminator,
    ) -> mpsc::Receiver<std::io::Result<Vec<u8>>> {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let res = (|| -> std::io::Result<Vec<u8>> {
                let mut buf = Vec::new();
                let Some(mut pipe) = pipe else {
                    return Ok(buf);
                };
                let mut chunk = [0u8; 8192];
                loop {
                    match pipe.read(&mut chunk) {
                        Ok(0) => return Ok(buf),
                        Ok(n) => {
                            let (take, hit_cap) = {
                                let mut used =
                                    shared_bytes_used.lock().unwrap_or_else(|e| e.into_inner());
                                let rem = max_total_output_bytes.saturating_sub(*used);
                                if n > rem {
                                    *used = max_total_output_bytes;
                                    (rem, true)
                                } else {
                                    *used += n;
                                    (n, false)
                                }
                            };
                            if take > 0 {
                                buf.extend_from_slice(&chunk[..take]);
                            }
                            if hit_cap {
                                cap_exceeded.store(true, Ordering::Release);
                                terminator.terminate();
                                return Ok(buf);
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(e) => return Err(e),
                    }
                }
            })();
            let _ = tx.send(res);
        });
        rx
    }

    let out_rx = spawn_capped_pipe_reader(
        stdout_pipe,
        max_total_output_bytes,
        Arc::clone(&shared_bytes_used),
        Arc::clone(&cap_exceeded),
        terminator.clone(),
    );
    let err_rx = spawn_capped_pipe_reader(
        stderr_pipe,
        max_total_output_bytes,
        Arc::clone(&shared_bytes_used),
        Arc::clone(&cap_exceeded),
        terminator,
    );

    let deadline = std::time::Instant::now() + timeout;
    #[cfg(not(unix))]
    let mut non_unix_status: Option<std::process::ExitStatus> = None;

    loop {
        if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
            let _ = terminate_pg_and_reap(&mut guard, &mut child, &reaped_lock, pgid, true);
            return Err(RgRunFailure::Cancelled);
        }
        if cap_exceeded.load(Ordering::Acquire) {
            let status = terminate_pg_and_reap(&mut guard, &mut child, &reaped_lock, pgid, true)
                .ok()
                .flatten();
            let stdout = out_rx
                .recv_timeout(Duration::from_secs(2))
                .ok()
                .and_then(std::result::Result::ok)
                .map(trim_incomplete_trailing_json_line)
                .unwrap_or_default();
            let stderr = err_rx
                .recv_timeout(Duration::from_millis(250))
                .ok()
                .and_then(std::result::Result::ok)
                .unwrap_or_default();
            return Ok(RgBoundedProcessOutput {
                status,
                stdout,
                stderr,
                output_capped: true,
            });
        }

        #[cfg(unix)]
        let leader_exited =
            match crate::tools::process_guard::process_has_exited_without_reaping(pgid) {
                Ok(exited) => exited,
                Err(wait_err) => {
                    let _ = terminate_pg_and_reap(&mut guard, &mut child, &reaped_lock, pgid, true);
                    return Err(RgRunFailure::Other(anyhow::Error::new(wait_err)));
                }
            };
        #[cfg(not(unix))]
        let leader_exited = {
            non_unix_status = child
                .try_wait()
                .map_err(|e| RgRunFailure::Other(anyhow::Error::new(e)))?;
            non_unix_status.is_some()
        };

        if leader_exited {
            break;
        }
        if std::time::Instant::now() >= deadline {
            let _ = terminate_pg_and_reap(&mut guard, &mut child, &reaped_lock, pgid, true);
            return Err(RgRunFailure::TimedOut(timeout));
        }
        std::thread::sleep(Duration::from_millis(5));
    }

    // Keep `guard` ARMED across bounded post-exit stdout/stderr drains (`P1.3`).
    // Always grant a dedicated post-exit drain grace window (`DRAIN_GRACE`,
    // independent of `deadline`) so normal reader-thread buffering under heavy
    // parallel CPU load never collapses to a 0ms `recv_timeout`, while genuine
    // detached descendants holding inherited pipes open still fail closed.
    const RG_POST_EXIT_DRAIN_GRACE: Duration = Duration::from_secs(1);
    let post_exit_drain_deadline = std::time::Instant::now() + RG_POST_EXIT_DRAIN_GRACE;
    let out_first = out_rx.recv_timeout(RG_POST_EXIT_DRAIN_GRACE);
    let err_grace = post_exit_drain_deadline
        .saturating_duration_since(std::time::Instant::now())
        .max(Duration::from_millis(250));
    let err_first = err_rx.recv_timeout(err_grace);

    #[cfg(not(unix))]
    let reaped_non_unix_status = match non_unix_status {
        Some(st) => Some(st),
        None => crate::tools::process_guard::wait_std_child_bounded(
            &mut child,
            Duration::from_millis(500),
        )
        .map_err(|e| RgRunFailure::Other(anyhow::Error::new(e)))?,
    };

    let was_capped = cap_exceeded.load(Ordering::Acquire);
    let lingering_pipes = out_first.is_err() || err_first.is_err();
    let lingering_job = guard.has_active_job_processes_after_grace(Duration::from_millis(100));

    if !was_capped && (lingering_pipes || lingering_job) {
        let _ = terminate_pg_and_reap(&mut guard, &mut child, &reaped_lock, pgid, true);
        let _ = guard.kill_and_wait_bounded(Duration::from_millis(500));
        if out_first.is_err() {
            let _ = out_rx.recv_timeout(Duration::from_millis(100));
        }
        if err_first.is_err() {
            let _ = err_rx.recv_timeout(Duration::from_millis(100));
        }
        return Err(RgRunFailure::DescendantLingering(anyhow::anyhow!(
            "ripgrep left lingering descendant processes holding pipes or job active after exit; process tree terminated"
        )));
    }

    #[cfg(unix)]
    let status = terminate_pg_and_reap(&mut guard, &mut child, &reaped_lock, pgid, false)
        .map_err(|e| RgRunFailure::Other(anyhow::Error::new(e)))?;
    #[cfg(not(unix))]
    let status = {
        if was_capped {
            let _ = guard.kill_and_wait_bounded(Duration::from_millis(500));
        } else {
            guard.disarm();
        }
        reaped_non_unix_status
    };

    let mut stdout = match out_first {
        Ok(res) => res.map_err(|e| RgRunFailure::Other(anyhow::Error::new(e)))?,
        Err(_) => out_rx
            .recv_timeout(Duration::from_millis(200))
            .map_err(|_| {
                RgRunFailure::DescendantLingering(anyhow::anyhow!(
                    "ripgrep stdout pipe held open past process-group kill"
                ))
            })?
            .map_err(|e| RgRunFailure::Other(anyhow::Error::new(e)))?,
    };
    let stderr = match err_first {
        Ok(res) => res.map_err(|e| RgRunFailure::Other(anyhow::Error::new(e)))?,
        Err(_) => err_rx
            .recv_timeout(Duration::from_millis(200))
            .map_err(|_| {
                RgRunFailure::DescendantLingering(anyhow::anyhow!(
                    "ripgrep stderr pipe held open past process-group kill"
                ))
            })?
            .map_err(|e| RgRunFailure::Other(anyhow::Error::new(e)))?,
    };

    if was_capped {
        stdout = trim_incomplete_trailing_json_line(stdout);
    }

    Ok(RgBoundedProcessOutput {
        status,
        stdout,
        stderr,
        output_capped: was_capped,
    })
}

fn is_workspace_tool_results_path(raw: &Path) -> bool {
    if raw
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return false;
    }
    let Ok(canonical) = std::fs::canonicalize(raw) else {
        return false;
    };
    let ws_root = crate::tools::workspace_root::current_path();
    let ws_canon = std::fs::canonicalize(&ws_root).unwrap_or(ws_root);
    if !canonical.starts_with(&ws_canon) {
        return false;
    }
    let Ok(rel) = canonical.strip_prefix(&ws_canon) else {
        return false;
    };
    if !rel.starts_with(Path::new(".selfware/tool_results")) {
        return false;
    }
    for probe in [raw, canonical.as_path()] {
        if crate::safety::path_validator::path_has_forbidden_private_discovery_component(
            probe, true, false,
        ) {
            return false;
        }
    }
    true
}

fn validate_exact_grep_file(path: &str, safety: Option<&SafetyConfig>) -> Result<()> {
    let raw = Path::new(path);
    let has_parent_dir = raw
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir));
    let canonical = std::fs::canonicalize(raw)
        .with_context(|| format!("Failed to canonicalize grep target '{}'", path))?;
    let ws_root = crate::tools::workspace_root::current_path();
    let ws_canon = std::fs::canonicalize(&ws_root).unwrap_or(ws_root);
    let allow_tool_results = !has_parent_dir && canonical.starts_with(&ws_canon);
    for probe in [raw, canonical.as_path()] {
        if crate::safety::path_validator::path_has_forbidden_private_discovery_component(
            probe,
            allow_tool_results,
            false,
        ) {
            anyhow::bail!("Exact grep_search refused private discovery path: {}", path);
        }
    }
    match safety {
        Some(s) => {
            crate::tools::file::open_checked_regular_with_path(path, s)?;
        }
        None => {
            crate::safety::source_context::open_broad_discovery_regular(raw)?;
        }
    }
    Ok(())
}

fn is_directory_symlink_root(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
        && std::fs::metadata(path).is_ok_and(|m| m.is_dir())
}

fn search_root_is_private(path: &Path) -> bool {
    crate::safety::source_context::discovery_root_is_private(path)
        || (is_directory_symlink_root(path)
            && std::fs::canonicalize(path).map_or(true, |c| {
                crate::safety::source_context::discovery_root_is_private(&c)
            }))
}

fn private_discovery_root_result() -> GrepSearchResult {
    GrepSearchResult {
        walk_errors: 1,
        first_walk_error: Some(
            "search root is inside a private discovery directory and was omitted".to_string(),
        ),
        ..GrepSearchResult::empty()
    }
}

/// Run ripgrep and parse the `--json` output into a [`GrepSearchResult`].
///
/// `max_matches` caps the number of matches *returned* (after `offset`).  The
/// total match count is tracked separately so pagination metadata is accurate.
fn run_ripgrep(
    pattern: &str,
    path: &str,
    case_insensitive: bool,
    context_lines: usize,
    max_matches: usize,
    skip_offset: usize,
    include_pattern: Option<&str>,
    exclude_pattern: Option<&str>,
    safety: Option<&SafetyConfig>,
) -> Result<GrepSearchResult> {
    match run_ripgrep_with_options(
        pattern,
        path,
        case_insensitive,
        context_lines,
        max_matches,
        skip_offset,
        include_pattern,
        exclude_pattern,
        safety,
        &RgExecOptions::default(),
    ) {
        Ok((res, _capped)) => Ok(res),
        Err(RgRunFailure::TimedOut(dur)) => {
            anyhow::bail!("grep_search timed out after {}s", dur.as_secs())
        }
        Err(RgRunFailure::Cancelled) => anyhow::bail!("grep_search cancelled"),
        Err(RgRunFailure::DescendantLingering(err)) | Err(RgRunFailure::Other(err)) => Err(err),
    }
}

#[allow(clippy::too_many_arguments)]
fn run_ripgrep_with_options(
    pattern: &str,
    path: &str,
    case_insensitive: bool,
    context_lines: usize,
    max_matches: usize,
    skip_offset: usize,
    include_pattern: Option<&str>,
    exclude_pattern: Option<&str>,
    safety: Option<&SafetyConfig>,
    opts: &RgExecOptions<'_>,
) -> std::result::Result<(GrepSearchResult, bool), RgRunFailure> {
    let search_root = Path::new(path);
    let exact_file = std::fs::symlink_metadata(search_root).is_ok_and(|m| m.file_type().is_file());
    let explicit_tool_results_root = !exact_file && is_workspace_tool_results_path(search_root);
    let broad_discovery = !exact_file && !explicit_tool_results_root;
    if exact_file {
        validate_exact_grep_file(path, safety).map_err(RgRunFailure::Other)?;
        let include_glob = include_pattern
            .map(glob::Pattern::new)
            .transpose()
            .context("Invalid include pattern")
            .map_err(RgRunFailure::Other)?;
        let exclude_glob = exclude_pattern
            .map(glob::Pattern::new)
            .transpose()
            .context("Invalid exclude pattern")
            .map_err(RgRunFailure::Other)?;
        let include_ok = match include_glob {
            Some(ref glob) => {
                search_root
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|name| glob.matches(name))
                    || glob.matches(path)
            }
            None => true,
        };
        let exclude_hit = match exclude_glob {
            Some(ref glob) => {
                search_root
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|name| glob.matches(name))
                    || glob.matches(path)
            }
            None => false,
        };
        if !include_ok || exclude_hit {
            return Ok((GrepSearchResult::empty(), false));
        }
    } else if !explicit_tool_results_root && search_root_is_private(search_root) {
        return Ok((private_discovery_root_result(), false));
    }
    let mut corpus_skips =
        scan_grep_corpus_skips(search_root, true, include_pattern, exclude_pattern, safety);
    let mut cmd = build_rg_command_with_program(
        opts.rg_program,
        opts.max_matches_per_file,
        pattern,
        path,
        case_insensitive,
        include_pattern,
        exclude_pattern,
        exact_file || explicit_tool_results_root,
    );

    let output = run_rg_bounded_in_process_group(
        &mut cmd,
        opts.timeout,
        opts.max_total_output_bytes,
        opts.cancel,
    )?;

    // Exit code 1 means "no matches" — not an error for us.
    // When `output_capped` is true, we intentionally killed the process group
    // after hitting the total-output byte cap and parse the captured prefix.
    if !output.output_capped {
        match output.status {
            Some(st) if st.success() || st.code() == Some(1) => {}
            Some(_) | None => {
                let raw_stderr = String::from_utf8_lossy(&output.stderr);
                let stderr = crate::safety::redact::redact_secrets(&raw_stderr);
                return Err(RgRunFailure::Other(anyhow::anyhow!(
                    "ripgrep failed: {}",
                    stderr
                )));
            }
        }
    }

    // ------------------------------------------------------------------
    // Parse rg --json output strictly without lossy path decoding
    // ------------------------------------------------------------------

    #[derive(Debug, Default)]
    struct RawMatch {
        file: String,
        line: u32,
        column: u32,
        content: String,
    }

    let mut stored: Vec<RawMatch> = Vec::new();
    let mut non_utf8_rg_paths: HashSet<String> = HashSet::new();
    let mut file_policy_cache: HashMap<String, bool> = HashMap::new();
    let mut per_file_raw_counts: HashMap<String, usize> = HashMap::new();
    let mut hit_per_file_max_count = false;

    for raw_line in output.stdout.split(|&b| b == b'\n') {
        if raw_line.is_empty() {
            continue;
        }
        let json: Value = match serde_json::from_slice(raw_line) {
            Ok(v) => v,
            Err(_) => continue,
        };

        if json.get("type").and_then(|v| v.as_str()) != Some("match") {
            continue;
        }

        let data = match json.get("data") {
            Some(d) => d,
            None => continue,
        };

        let Some(path_obj) = data.get("path") else {
            continue;
        };
        let file = match extract_rg_json_match_path(path_obj) {
            Ok(Some(text)) => text.to_string(),
            Ok(None) => continue,
            Err(bytes_key) => {
                let key = bytes_key.unwrap_or("").to_string();
                if non_utf8_rg_paths.insert(key) && corpus_skips.non_utf8_paths == 0 {
                    corpus_skips.walk_errors = corpus_skips.walk_errors.saturating_add(1);
                    if corpus_skips.first_walk_error.is_none() {
                        corpus_skips.first_walk_error =
                            Some("skipped non-UTF-8 match path from ripgrep".to_string());
                    }
                }
                continue;
            }
        };

        // Enforce the per-file path policy: the search ROOT is validated up
        // front, but a denied subdirectory inside an allowed root must not
        // leak its contents. `file_read` rejects these files, so a match
        // whose file the policy refuses is dropped here (before it is counted
        // or read for context), keeping the results identical to what the
        // policy permits. Memoize per unique file path within this invocation
        // so multi-thousand-match files do not repeat `canonicalize`,
        // `O_NOFOLLOW`, and glob-compilation syscalls on every match line.
        let file_admitted = if let Some(&cached_ok) = file_policy_cache.get(&file) {
            cached_ok
        } else {
            let admitted = 'admit: {
                if explicit_tool_results_root && !is_workspace_tool_results_path(Path::new(&file)) {
                    break 'admit false;
                }
                if broad_discovery {
                    let reported = Path::new(&file);
                    let rel_to_root = reported.strip_prefix(search_root).unwrap_or(reported);
                    let has_dot_dir = rel_to_root
                        .parent()
                        .into_iter()
                        .flat_map(Path::components)
                        .any(|c| {
                            matches!(
                                c,
                                std::path::Component::Normal(name)
                                    if crate::evolve::graph::is_dot_directory_name(name)
                            )
                        });
                    if has_dot_dir {
                        break 'admit false;
                    }
                    if crate::safety::source_context::path_contains_private_discovery_state(
                        reported,
                    ) {
                        if !corpus_skips.counted_paths.contains(reported) {
                            corpus_skips.counted_paths.insert(reported.to_path_buf());
                            corpus_skips.walk_errors = corpus_skips.walk_errors.saturating_add(1);
                            if corpus_skips.first_walk_error.is_none() {
                                corpus_skips.first_walk_error = Some(format!(
                                    "omitted private discovery match path '{}'",
                                    reported.display()
                                ));
                            }
                        }
                        break 'admit false;
                    }
                    let Ok(canonical) = std::fs::canonicalize(reported) else {
                        if !corpus_skips.counted_paths.contains(reported) {
                            corpus_skips.counted_paths.insert(reported.to_path_buf());
                            corpus_skips.walk_errors = corpus_skips.walk_errors.saturating_add(1);
                            if corpus_skips.first_walk_error.is_none() {
                                corpus_skips.first_walk_error = Some(format!(
                                    "failed to canonicalize ripgrep match path '{}'",
                                    reported.display()
                                ));
                            }
                        }
                        break 'admit false;
                    };
                    if crate::safety::source_context::path_contains_private_discovery_state(
                        &canonical,
                    ) {
                        if !corpus_skips.counted_paths.contains(reported) {
                            corpus_skips.counted_paths.insert(reported.to_path_buf());
                            corpus_skips.walk_errors = corpus_skips.walk_errors.saturating_add(1);
                            if corpus_skips.first_walk_error.is_none() {
                                corpus_skips.first_walk_error = Some(format!(
                                    "omitted match path resolving into private discovery state '{}'",
                                    reported.display()
                                ));
                            }
                        }
                        break 'admit false;
                    }
                    if !crate::safety::source_context::broad_discovery_file_is_safe_in_root(
                        search_root,
                        reported,
                    ) {
                        if !corpus_skips.counted_paths.contains(reported) {
                            corpus_skips.counted_paths.insert(reported.to_path_buf());
                            corpus_skips.unreadable_files =
                                corpus_skips.unreadable_files.saturating_add(1);
                        }
                        break 'admit false;
                    }
                }
                let policy_allows = match safety {
                    None => true,
                    Some(s) => validate_tool_path(&file, s).is_ok(),
                };
                if !policy_allows {
                    let reported = Path::new(&file);
                    if !is_single_link_regular_file(reported)
                        && !corpus_skips.counted_paths.contains(reported)
                    {
                        corpus_skips.counted_paths.insert(reported.to_path_buf());
                        corpus_skips.unreadable_files =
                            corpus_skips.unreadable_files.saturating_add(1);
                    }
                    break 'admit false;
                }
                true
            };
            file_policy_cache.insert(file.clone(), admitted);
            admitted
        };
        if !file_admitted {
            continue;
        }

        let line_num = data
            .get("line_number")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as u32;

        // Ripgrep encodes non-UTF-8 matched lines under `lines.bytes` instead of
        // `lines.text`; treat any non-UTF-8 matched file as an unreadable corpus
        // omission rather than substituting `""` or inflating `total_matches`.
        let Some(raw_text) = data
            .get("lines")
            .and_then(|l| l.get("text"))
            .and_then(|t| t.as_str())
        else {
            let reported = Path::new(&file);
            if !corpus_skips.counted_paths.contains(reported) {
                corpus_skips.counted_paths.insert(reported.to_path_buf());
                corpus_skips.unreadable_files = corpus_skips.unreadable_files.saturating_add(1);
            }
            continue;
        };
        let content = raw_text.trim_end_matches('\n').to_string();

        let column = data
            .get("submatches")
            .and_then(|s| s.as_array())
            .and_then(|arr| arr.first())
            .and_then(|m| m.get("start"))
            .and_then(|v| v.as_u64())
            .map(|c| (c + 1) as u32)
            .unwrap_or(1);

        let per_file_seen = per_file_raw_counts.entry(file.clone()).or_insert(0);
        *per_file_seen += 1;
        if *per_file_seen >= opts.max_matches_per_file.max(1) {
            hit_per_file_max_count = true;
        }

        stored.push(RawMatch {
            file,
            line: line_num,
            column,
            content,
        });
    }

    // ------------------------------------------------------------------
    // Verify every candidate match against a checked file descriptor before
    // counting `total_matches` or applying `skip_offset` / `max_matches`.
    // ------------------------------------------------------------------
    let mut total_matches: usize = 0;
    let mut matches = Vec::with_capacity(max_matches.min(stored.len()));
    let mut files_read: HashMap<String, (Vec<String>, Vec<String>)> = HashMap::new();
    let mut failed_files: HashSet<String> = HashSet::new();
    let mut mismatched_files: HashSet<String> = HashSet::new();
    let mut skipped_large_files = corpus_skips.skipped_large_files;
    let mut unreadable_files = corpus_skips.unreadable_files;
    let mut walk_errors = corpus_skips.walk_errors;
    let mut first_walk_error = corpus_skips.first_walk_error;

    for raw in stored {
        if failed_files.contains(&raw.file) {
            continue;
        }
        if !files_read.contains_key(&raw.file) {
            let read_res: Result<String> = if broad_discovery {
                crate::safety::source_context::read_broad_discovery_utf8_detailed_in_root(
                    search_root,
                    Path::new(&raw.file),
                )
            } else {
                match safety {
                    Some(s) => crate::tools::file::open_checked_regular_with_path(&raw.file, s)
                        .and_then(|validated| {
                            read_handle_to_string_capped(validated.file, MAX_SOURCE_READ_SIZE)
                        }),
                    None => crate::safety::source_context::open_broad_discovery_regular(Path::new(
                        &raw.file,
                    ))
                    .map_err(anyhow::Error::from)
                    .and_then(|file| read_handle_to_string_capped(file, MAX_SOURCE_READ_SIZE)),
                }
            };
            let content = match read_res {
                Ok(content) => content,
                Err(err) => {
                    failed_files.insert(raw.file.clone());
                    let raw_path = Path::new(&raw.file);
                    if !corpus_skips.counted_paths.contains(raw_path) {
                        corpus_skips.counted_paths.insert(raw_path.to_path_buf());
                        // Ripgrep already matched this file, so any descriptor read
                        // failure (including `ErrorKind::InvalidData` non-UTF-8)
                        // drops a real hit and must count in `unreadable_files`.
                        record_grep_file_read_error(
                            &err,
                            true,
                            &mut skipped_large_files,
                            &mut unreadable_files,
                        );
                    }
                    continue;
                }
            };
            let raw_lines: Vec<String> = content.lines().map(str::to_string).collect();
            let redacted_lines: Vec<String> =
                if content.contains("-----BEGIN") || content.contains("Private-Lines:") {
                    let mut key_state = crate::safety::redact::KeyBlockState::default();
                    raw_lines
                        .iter()
                        .map(|l| {
                            crate::safety::redact::redact_file_key_blocks_in_line(l, &mut key_state)
                        })
                        .collect()
                } else {
                    raw_lines.clone()
                };
            files_read.insert(raw.file.clone(), (raw_lines, redacted_lines));
        }
        let Some((raw_lines, lines)) = files_read.get(&raw.file) else {
            continue;
        };

        let line_idx = raw.line.saturating_sub(1) as usize;
        // Bind rg's subprocess output back to the checked descriptor. If the
        // path or line changed between rg's read and ours, omit the stale hit
        // without inflating `total_matches` and flag `walk_errors` so
        // `incomplete_corpus` / `truncated` reports the omission honestly.
        if raw.line == 0
            || raw_lines.get(line_idx).is_none_or(|current_raw_line| {
                current_raw_line != raw.content.trim_end_matches('\r')
            })
        {
            if mismatched_files.insert(raw.file.clone()) {
                walk_errors = walk_errors.saturating_add(1);
                if first_walk_error.is_none() {
                    first_walk_error = Some(format!(
                        "omitted stale or mismatched ripgrep match in '{}'",
                        raw.file
                    ));
                }
            }
            continue;
        }

        total_matches += 1;
        if total_matches <= skip_offset || matches.len() >= max_matches {
            continue;
        }

        let current_line = &lines[line_idx];
        let start = line_idx.saturating_sub(context_lines);
        let end = (line_idx + context_lines + 1).min(lines.len());

        let context_before: Vec<String> = if line_idx > 0 && start < line_idx {
            lines[start..line_idx].to_vec()
        } else {
            vec![]
        };

        let context_after: Vec<String> = if line_idx + 1 < lines.len() {
            lines[(line_idx + 1)..end].to_vec()
        } else {
            vec![]
        };

        matches.push(GrepMatch {
            file: raw.file,
            line: raw.line,
            column: raw.column,
            content: current_line.clone(),
            context_before,
            context_after,
        });
    }

    let output_capped = output.output_capped || hit_per_file_max_count;
    if output_capped {
        walk_errors = walk_errors.saturating_add(1);
        if first_walk_error.is_none() {
            first_walk_error = Some(if output.output_capped {
                format!(
                    "ripgrep output exceeded {}-byte stream cap; remaining output truncated",
                    opts.max_total_output_bytes
                )
            } else {
                format!(
                    "ripgrep reached per-file --max-count={} cap; remaining matches in file truncated",
                    opts.max_matches_per_file.max(1)
                )
            });
        }
    }

    let file_count = matches
        .iter()
        .map(|m| &m.file)
        .collect::<HashSet<_>>()
        .len();

    Ok((
        GrepSearchResult {
            matches,
            total_matches,
            file_count,
            skipped_large_files,
            unreadable_files,
            walk_errors,
            first_walk_error,
        },
        output_capped,
    ))
}

/// Searches file contents for regex patterns, returning matching lines with context.
#[derive(Default)]
pub struct GrepSearch {
    /// Per-instance safety config for path-policy enforcement. When `Some`,
    /// overrides the process-global `SAFETY_CONFIG`; when `None`, the global or
    /// the default config is used (see `resolve_safety_config`).
    pub safety_config: Option<SafetyConfig>,
    #[cfg(test)]
    pub(crate) rg_program_override: Option<PathBuf>,
    #[cfg(test)]
    pub(crate) timeout_override: Option<Duration>,
    #[cfg(test)]
    pub(crate) max_output_bytes_override: Option<usize>,
}

impl GrepSearch {
    pub fn new() -> Self {
        Self::default()
    }

    #[allow(clippy::needless_update)]
    pub fn with_safety_config(config: SafetyConfig) -> Self {
        Self {
            safety_config: Some(config),
            ..Self::default()
        }
    }
}

/// A single match result from grep search.
#[derive(Debug, Serialize, Deserialize)]
pub struct GrepMatch {
    pub file: String,
    pub line: u32,
    pub column: u32,
    pub content: String,
    pub context_before: Vec<String>,
    pub context_after: Vec<String>,
}

/// Result of a grep search operation.
#[derive(Debug, Serialize, Deserialize)]
pub struct GrepSearchResult {
    pub matches: Vec<GrepMatch>,
    pub total_matches: usize,
    pub file_count: usize,
    #[serde(default)]
    pub skipped_large_files: usize,
    #[serde(default)]
    pub unreadable_files: usize,
    #[serde(default)]
    pub walk_errors: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_walk_error: Option<String>,
}

impl GrepSearchResult {
    fn empty() -> Self {
        Self {
            matches: Vec::new(),
            total_matches: 0,
            file_count: 0,
            skipped_large_files: 0,
            unreadable_files: 0,
            walk_errors: 0,
            first_walk_error: None,
        }
    }
}

#[derive(Default)]
struct GrepCorpusSkips {
    skipped_large_files: usize,
    unreadable_files: usize,
    walk_errors: usize,
    non_utf8_paths: usize,
    first_walk_error: Option<String>,
    counted_paths: HashSet<PathBuf>,
}

fn record_grep_file_read_error(
    err: &anyhow::Error,
    count_invalid_data: bool,
    skipped_large_files: &mut usize,
    unreadable_files: &mut usize,
) {
    if err
        .downcast_ref::<crate::errors::ToolError>()
        .is_some_and(|te| matches!(te, crate::errors::ToolError::FileTooLarge { .. }))
    {
        *skipped_large_files = skipped_large_files.saturating_add(1);
        return;
    }
    if let Some(io_err) = err.downcast_ref::<std::io::Error>() {
        // Binary/non-UTF-8 file contents in builtin directory walks are normal
        // binary filtering unless ripgrep already matched the file or an exact
        // file was requested (`count_invalid_data == true`), whereas broad-discovery
        // refusals (`nlink != 1`, symlinks/reparse points, private state) always
        // count as corpus omissions so `incomplete_corpus` / `truncated` is set.
        if !count_invalid_data && io_err.kind() == std::io::ErrorKind::InvalidData {
            return;
        }
    }
    *unreadable_files = unreadable_files.saturating_add(1);
}

fn has_relative_noise_component(root: &Path, candidate: &Path, dirs: &[&str]) -> bool {
    let Ok(rel) = candidate.strip_prefix(root) else {
        return false;
    };
    rel.parent()
        .into_iter()
        .flat_map(Path::components)
        .any(|comp| {
            matches!(
                comp,
                std::path::Component::Normal(name)
                    if name.to_str().is_some_and(|s| dirs.contains(&s))
            )
        })
}

fn scan_grep_corpus_skips(
    path: &Path,
    recursive: bool,
    include_pattern: Option<&str>,
    exclude_pattern: Option<&str>,
    safety: Option<&SafetyConfig>,
) -> GrepCorpusSkips {
    let mut skips = GrepCorpusSkips::default();
    let exact_file = std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_file());
    if exact_file {
        match std::fs::symlink_metadata(path) {
            Ok(meta) if meta.len() > MAX_SOURCE_READ_SIZE => {
                skips.skipped_large_files = 1;
                skips.counted_paths.insert(path.to_path_buf());
            }
            Ok(_) => {
                if std::fs::File::open(path).is_err() {
                    skips.unreadable_files = 1;
                    skips.counted_paths.insert(path.to_path_buf());
                }
            }
            Err(_) => {
                skips.unreadable_files = 1;
                skips.counted_paths.insert(path.to_path_buf());
            }
        }
        return skips;
    }

    let explicit_tool_results_root = !exact_file && is_workspace_tool_results_path(path);
    let root_is_dir_symlink = !exact_file && is_directory_symlink_root(path);
    let include_glob = include_pattern.and_then(|p| glob::Pattern::new(p).ok());
    let exclude_glob = exclude_pattern.and_then(|p| glob::Pattern::new(p).ok());
    let walker = if recursive {
        WalkDir::new(path)
    } else {
        WalkDir::new(path).max_depth(1)
    };
    let prune_stats = GrepPruneStats::default();
    for entry in walker
        .follow_root_links(root_is_dir_symlink)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| prune_stats.retain_entry(e, explicit_tool_results_root))
    {
        let entry = match entry {
            Ok(e) => e,
            Err(err) => {
                skips.walk_errors = skips.walk_errors.saturating_add(1);
                if skips.first_walk_error.is_none() {
                    skips.first_walk_error = Some(err.to_string());
                }
                continue;
            }
        };
        let entry_path = entry.path();
        let is_followed_dir_root =
            root_is_dir_symlink && entry.depth() == 0 && entry.file_type().is_dir();
        if !is_followed_dir_root && (entry.path_is_symlink() || entry.file_type().is_symlink()) {
            skips.walk_errors = skips.walk_errors.saturating_add(1);
            if skips.first_walk_error.is_none() {
                skips.first_walk_error = Some("skipped symbolic link during discovery".to_string());
            }
            continue;
        }
        if entry.file_type().is_dir() {
            if entry_path.to_str().is_none() {
                skips.walk_errors = skips.walk_errors.saturating_add(1);
                skips.non_utf8_paths = skips.non_utf8_paths.saturating_add(1);
                if skips.first_walk_error.is_none() {
                    skips.first_walk_error = Some("skipped non-UTF-8 directory path".to_string());
                }
            }
            continue;
        }
        if !entry.file_type().is_file() {
            skips.walk_errors = skips.walk_errors.saturating_add(1);
            if skips.first_walk_error.is_none() {
                skips.first_walk_error =
                    Some("skipped non-regular file during discovery".to_string());
            }
            continue;
        }
        if !explicit_tool_results_root
            && crate::safety::source_context::path_contains_private_discovery_state(entry_path)
        {
            let is_active_worktree_git =
                entry.depth() == 1 && entry.file_type().is_dir() && entry.file_name() == ".git";
            if !is_active_worktree_git && !skips.counted_paths.contains(entry_path) {
                skips.counted_paths.insert(entry_path.to_path_buf());
                skips.walk_errors = skips.walk_errors.saturating_add(1);
                if skips.first_walk_error.is_none() {
                    skips.first_walk_error = Some(format!(
                        "omitted private discovery path '{}'",
                        entry_path.display()
                    ));
                }
            }
            continue;
        }
        if has_relative_noise_component(path, entry_path, &["target", ".git", "node_modules"]) {
            continue;
        }
        let Some((file_name, path_str)) = strict_builtin_entry_utf8(entry.file_name(), entry_path)
        else {
            skips.walk_errors = skips.walk_errors.saturating_add(1);
            skips.non_utf8_paths = skips.non_utf8_paths.saturating_add(1);
            if skips.first_walk_error.is_none() {
                skips.first_walk_error = Some("skipped non-UTF-8 file path".to_string());
            }
            continue;
        };
        if let Some(s) = safety {
            if validate_tool_path(path_str, s).is_err() {
                if !is_single_link_regular_file(entry_path)
                    && !skips.counted_paths.contains(entry_path)
                {
                    skips.unreadable_files = skips.unreadable_files.saturating_add(1);
                    skips.counted_paths.insert(entry_path.to_path_buf());
                }
                continue;
            }
        }
        let opened_res = if explicit_tool_results_root {
            if !is_single_link_regular_file(entry_path) {
                Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "broad discovery refuses non-single-link file",
                ))
            } else {
                match safety {
                    Some(s) => crate::tools::file::open_checked_regular_with_path(path_str, s)
                        .map(|v| v.file)
                        .map_err(std::io::Error::other),
                    None => crate::safety::source_context::open_broad_discovery_regular(entry_path),
                }
            }
        } else {
            crate::safety::source_context::open_broad_discovery_regular_in_root(path, entry_path)
        };
        let file = match opened_res {
            Ok(file) => file,
            Err(_) => {
                if !skips.counted_paths.contains(entry_path) {
                    skips.unreadable_files = skips.unreadable_files.saturating_add(1);
                    skips.counted_paths.insert(entry_path.to_path_buf());
                }
                continue;
            }
        };
        let rel_str = entry_path.strip_prefix(path).ok().and_then(|r| r.to_str());
        if let Some(ref glob) = include_glob {
            let matches_name = glob.matches(file_name);
            let matches_rel = rel_str.is_some_and(|r| glob.matches(r));
            if !matches_name && !matches_rel {
                continue;
            }
        }
        if let Some(ref glob) = exclude_glob {
            let matches_name = glob.matches(file_name);
            let matches_rel = rel_str.is_some_and(|r| glob.matches(r));
            if matches_name || matches_rel {
                continue;
            }
        }
        match file.metadata() {
            Ok(meta) => {
                if meta.len() > MAX_SOURCE_READ_SIZE {
                    skips.skipped_large_files = skips.skipped_large_files.saturating_add(1);
                    skips.counted_paths.insert(entry_path.to_path_buf());
                }
            }
            Err(err) => {
                skips.walk_errors = skips.walk_errors.saturating_add(1);
                if skips.first_walk_error.is_none() {
                    skips.first_walk_error = Some(err.to_string());
                }
            }
        }
    }
    let pruned_private = prune_stats.pruned_private_dirs.get();
    if pruned_private > 0 {
        skips.walk_errors = skips.walk_errors.saturating_add(pruned_private);
        if skips.first_walk_error.is_none() {
            skips.first_walk_error = prune_stats.first_error.into_inner();
        }
    }
    skips
}

#[async_trait]
impl Tool for GrepSearch {
    fn name(&self) -> &str {
        "grep_search"
    }

    fn description(&self) -> &str {
        "Search for regex patterns in files. Returns matching lines with context. Use for finding code patterns, error messages, or specific text."
    }

    fn schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "required": ["pattern", "path"],
            "properties": {
                "pattern": {
                    "type": "string",
                    "description": "Regex pattern to search for"
                },
                "path": {
                    "type": "string",
                    "description": "File or directory to search in"
                },
                "recursive": {
                    "type": "boolean",
                    "default": true,
                    "description": "Search directories recursively"
                },
                "case_insensitive": {
                    "type": "boolean",
                    "default": false,
                    "description": "Ignore case when matching"
                },
                "context_lines": {
                    "type": "integer",
                    "default": 2,
                    "description": "Lines of context before and after match"
                },
                "max_matches": {
                    "type": "integer",
                    "default": 100,
                    "description": "Maximum matches to return"
                },
                "offset": {
                    "type": "integer",
                    "default": 0,
                    "description": "Number of matches to skip (for pagination)"
                },
                "include": {
                    "type": "string",
                    "description": "Only search files matching this glob pattern (e.g., *.rs)"
                },
                "exclude": {
                    "type": "string",
                    "description": "Exclude files matching this glob pattern"
                }
            }
        })
    }

    #[instrument(level = "info", skip(self, args), fields(tool_name = self.name()))]
    async fn execute(&self, args: Value) -> Result<Value> {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;

        struct CancelOnDropGuard(Arc<AtomicBool>);
        impl Drop for CancelOnDropGuard {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Release);
            }
        }

        // A relative search root resolves against the agent's workspace root.
        let args = crate::tools::workspace_root::anchor_json(args, &["path"]);
        // Resolve the safety config before moving into the blocking task.
        let safety = resolve_safety_config(self.safety_config.as_ref());
        #[cfg(test)]
        let effective_timeout = self.timeout_override.unwrap_or(GREP_TIMEOUT);
        #[cfg(not(test))]
        let effective_timeout = GREP_TIMEOUT;

        #[cfg(test)]
        let rg_prog_override = self.rg_program_override.clone();
        #[cfg(not(test))]
        let rg_prog_override: Option<PathBuf> = None;

        #[cfg(test)]
        let max_out_bytes = self
            .max_output_bytes_override
            .unwrap_or(RG_MAX_TOTAL_OUTPUT_BYTES);
        #[cfg(not(test))]
        let max_out_bytes = RG_MAX_TOTAL_OUTPUT_BYTES;

        let cancel_flag = Arc::new(AtomicBool::new(false));
        let cancel_on_timeout = Arc::clone(&cancel_flag);
        let _cancel_on_drop = CancelOnDropGuard(Arc::clone(&cancel_flag));
        let outer_deadline = effective_timeout + Duration::from_secs(2);

        let result = tokio::time::timeout(
            outer_deadline,
            crate::tools::workspace_root::spawn_blocking(move || -> Result<Value> {
                let pattern_str = args
                    .get("pattern")
                    .and_then(|v| v.as_str())
                    .context("Missing required parameter: pattern")?;

                let path_str = args
                    .get("path")
                    .and_then(|v| v.as_str())
                    .context("Missing required parameter: path")?;

                // Enforce the workspace path policy before searching: grep
                // walks and reads arbitrary files under `path`, so the search
                // root must pass the same checks as `file_read` (outside
                // workspace, `..` traversal, protected system paths, symlink
                // escapes, denied patterns).
                validate_tool_path(path_str, &safety)?;
                if std::fs::symlink_metadata(path_str).is_ok_and(|m| m.file_type().is_file()) {
                    validate_exact_grep_file(path_str, Some(&safety))?;
                }

                let recursive = args
                    .get("recursive")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                let case_insensitive = args
                    .get("case_insensitive")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let context_lines = args
                    .get("context_lines")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(2) as usize;
                let max_matches = args
                    .get("max_matches")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(100) as usize;
                let skip_offset = args.get("offset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                let include_pattern = args.get("include").and_then(|v| v.as_str());
                let exclude_pattern = args.get("exclude").and_then(|v| v.as_str());

                let use_rg = recursive && (rg_prog_override.is_some() || rg_available());
                // Try ripgrep first (when recursive), then fall back to built-in walker
                // ONLY for non-timeout/non-cancellation errors (timeouts kill & reap the
                // process group and return immediately without starting a second search).
                let (result, output_capped) = if use_rg {
                    let rg_bin = rg_prog_override
                        .as_deref()
                        .unwrap_or_else(|| Path::new("rg"));
                    let rg_opts = RgExecOptions {
                        rg_program: rg_bin,
                        timeout: effective_timeout,
                        max_total_output_bytes: max_out_bytes,
                        max_matches_per_file: RG_MAX_MATCHES_PER_FILE,
                        cancel: Some(&cancel_flag),
                    };
                    match run_ripgrep_with_options(
                        pattern_str,
                        path_str,
                        case_insensitive,
                        context_lines,
                        max_matches,
                        skip_offset,
                        include_pattern,
                        exclude_pattern,
                        Some(&safety),
                        &rg_opts,
                    ) {
                        Ok((r, capped)) => (r, capped),
                        Err(RgRunFailure::TimedOut(dur)) => {
                            anyhow::bail!("grep_search timed out after {:.3}s", dur.as_secs_f64());
                        }
                        Err(RgRunFailure::Cancelled) => {
                            anyhow::bail!("grep_search cancelled");
                        }
                        Err(RgRunFailure::DescendantLingering(err)) => {
                            return Err(err);
                        }
                        Err(RgRunFailure::Other(e)) => {
                            tracing::warn!("ripgrep failed, falling back to built-in grep: {}", e);
                            (
                                run_builtin_grep(
                                    pattern_str,
                                    path_str,
                                    recursive,
                                    case_insensitive,
                                    context_lines,
                                    max_matches,
                                    skip_offset,
                                    include_pattern,
                                    exclude_pattern,
                                    Some(&safety),
                                )?,
                                false,
                            )
                        }
                    }
                } else {
                    (
                        run_builtin_grep(
                            pattern_str,
                            path_str,
                            recursive,
                            case_insensitive,
                            context_lines,
                            max_matches,
                            skip_offset,
                            include_pattern,
                            exclude_pattern,
                            Some(&safety),
                        )?,
                        false,
                    )
                };

                let incomplete_corpus = result.skipped_large_files > 0
                    || result.unreadable_files > 0
                    || result.walk_errors > 0
                    || output_capped;
                let has_more =
                    skip_offset.saturating_add(result.matches.len()) < result.total_matches;
                let truncated = has_more || incomplete_corpus;

                let mut response = serde_json::json!({
                    "matches": result.matches,
                    "count": result.matches.len(),
                    "total_matches": result.total_matches,
                    "truncated": truncated,
                    "output_capped": output_capped,
                    "incomplete_corpus": incomplete_corpus,
                    "skipped_large_files": result.skipped_large_files,
                    "unreadable_files": result.unreadable_files,
                    "walk_errors": result.walk_errors,
                    "pagination": {
                        "offset": skip_offset,
                        "limit": max_matches,
                        "total_matches": result.total_matches,
                        "has_more": has_more,
                        "incomplete_corpus": incomplete_corpus
                    }
                });
                if let Some(first_walk_error) = result.first_walk_error {
                    response["first_walk_error"] = Value::String(first_walk_error);
                }
                Ok(response)
            }),
        )
        .await
        .map_err(|_| {
            cancel_on_timeout.store(true, Ordering::Release);
            anyhow::anyhow!(
                "grep_search timed out after {:.3}s",
                effective_timeout.as_secs_f64()
            )
        })?
        .map_err(|e| anyhow::anyhow!("grep_search blocking task failed: {}", e))?;

        result
    }

    fn metadata(&self) -> crate::safety::ToolMetadata {
        crate::safety::ToolMetadata::read_only()
    }
}

/// Built-in grep implementation (fallback when ripgrep is unavailable).
fn run_builtin_grep(
    pattern_str: &str,
    path_str: &str,
    recursive: bool,
    case_insensitive: bool,
    context_lines: usize,
    max_matches: usize,
    skip_offset: usize,
    include_pattern: Option<&str>,
    exclude_pattern: Option<&str>,
    safety: Option<&SafetyConfig>,
) -> Result<GrepSearchResult> {
    let full_pattern = if case_insensitive {
        format!("(?i){}", pattern_str)
    } else {
        pattern_str.to_string()
    };
    let regex = cached_regex(&full_pattern)?;

    let include_glob = include_pattern
        .map(glob::Pattern::new)
        .transpose()
        .context("Invalid include pattern")?;
    let exclude_glob = exclude_pattern
        .map(glob::Pattern::new)
        .transpose()
        .context("Invalid exclude pattern")?;

    let path = Path::new(path_str);
    let exact_file = std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_file());
    let explicit_tool_results_root = !exact_file && is_workspace_tool_results_path(path);
    let root_is_dir_symlink = !exact_file && is_directory_symlink_root(path);
    if exact_file {
        validate_exact_grep_file(path_str, safety)?;
    } else if !explicit_tool_results_root && search_root_is_private(path) {
        return Ok(private_discovery_root_result());
    }
    let mut matches = Vec::new();
    let mut total_matches = 0;
    let mut skipped_large_files = 0usize;
    let mut unreadable_files = 0usize;
    let mut walk_errors = 0usize;
    let mut first_walk_error: Option<String> = None;

    let files: Vec<(PathBuf, String)> = if exact_file {
        let include_ok = match include_glob {
            Some(ref glob) => {
                path.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|name| glob.matches(name))
                    || glob.matches(path_str)
            }
            None => true,
        };
        let exclude_hit = match exclude_glob {
            Some(ref glob) => {
                path.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|name| glob.matches(name))
                    || glob.matches(path_str)
            }
            None => false,
        };
        if include_ok && !exclude_hit {
            vec![(path.to_path_buf(), path_str.to_string())]
        } else {
            Vec::new()
        }
    } else {
        let walker = if recursive {
            WalkDir::new(path)
        } else {
            WalkDir::new(path).max_depth(1)
        };

        let prune_stats = GrepPruneStats::default();
        let mut collected = Vec::new();
        for entry_res in walker
            .follow_root_links(root_is_dir_symlink)
            .follow_links(false)
            .into_iter()
            .filter_entry(|e| prune_stats.retain_entry(e, explicit_tool_results_root))
        {
            let e = match entry_res {
                Ok(e) => e,
                Err(err) => {
                    walk_errors = walk_errors.saturating_add(1);
                    if first_walk_error.is_none() {
                        first_walk_error = Some(err.to_string());
                    }
                    continue;
                }
            };
            let entry_path = e.path();
            let is_followed_dir_root =
                root_is_dir_symlink && e.depth() == 0 && e.file_type().is_dir();
            if !is_followed_dir_root && (e.path_is_symlink() || e.file_type().is_symlink()) {
                walk_errors = walk_errors.saturating_add(1);
                if first_walk_error.is_none() {
                    first_walk_error = Some("skipped symbolic link during discovery".to_string());
                }
                continue;
            }
            if e.file_type().is_dir() {
                if entry_path.to_str().is_none() {
                    walk_errors = walk_errors.saturating_add(1);
                    if first_walk_error.is_none() {
                        first_walk_error = Some("skipped non-UTF-8 directory path".to_string());
                    }
                }
                continue;
            }
            if !e.file_type().is_file() {
                walk_errors = walk_errors.saturating_add(1);
                if first_walk_error.is_none() {
                    first_walk_error =
                        Some("skipped non-regular file during discovery".to_string());
                }
                continue;
            }
            if !explicit_tool_results_root
                && crate::safety::source_context::path_contains_private_discovery_state(entry_path)
            {
                let is_active_worktree_git =
                    e.depth() == 1 && e.file_type().is_dir() && e.file_name() == ".git";
                if !is_active_worktree_git {
                    walk_errors = walk_errors.saturating_add(1);
                    if first_walk_error.is_none() {
                        first_walk_error = Some(format!(
                            "omitted private discovery path '{}'",
                            entry_path.display()
                        ));
                    }
                }
                continue;
            }
            if has_relative_noise_component(path, entry_path, &["target", ".git", "node_modules"]) {
                continue;
            }
            let Some((file_name, entry_path_str)) =
                strict_builtin_entry_utf8(e.file_name(), entry_path)
            else {
                walk_errors = walk_errors.saturating_add(1);
                if first_walk_error.is_none() {
                    first_walk_error = Some("skipped non-UTF-8 file path".to_string());
                }
                continue;
            };
            if let Some(s) = safety {
                if validate_tool_path(entry_path_str, s).is_err() {
                    if !is_single_link_regular_file(entry_path) {
                        unreadable_files = unreadable_files.saturating_add(1);
                    }
                    continue;
                }
            }
            let opened_ok = if explicit_tool_results_root {
                is_single_link_regular_file(entry_path)
                    && match safety {
                        Some(s) => {
                            crate::tools::file::open_checked_regular_with_path(entry_path_str, s)
                                .is_ok()
                        }
                        None => {
                            crate::safety::source_context::open_broad_discovery_regular(entry_path)
                                .is_ok()
                        }
                    }
            } else {
                crate::safety::source_context::open_broad_discovery_regular_in_root(
                    path, entry_path,
                )
                .is_ok()
            };
            if !opened_ok {
                unreadable_files = unreadable_files.saturating_add(1);
                continue;
            }
            let rel_str = entry_path.strip_prefix(path).ok().and_then(|r| r.to_str());
            if let Some(ref glob) = include_glob {
                let matches_name = glob.matches(file_name);
                let matches_rel = rel_str.is_some_and(|r| glob.matches(r));
                if !matches_name && !matches_rel {
                    continue;
                }
            }
            if let Some(ref glob) = exclude_glob {
                let matches_name = glob.matches(file_name);
                let matches_rel = rel_str.is_some_and(|r| glob.matches(r));
                if matches_name || matches_rel {
                    continue;
                }
            }
            collected.push((entry_path.to_path_buf(), entry_path_str.to_string()));
        }
        let pruned_private = prune_stats.pruned_private_dirs.get();
        if pruned_private > 0 {
            walk_errors = walk_errors.saturating_add(pruned_private);
            if first_walk_error.is_none() {
                first_walk_error = prune_stats.first_error.into_inner();
            }
        }
        collected
    };

    // Enforce the per-file path policy on every discovered file: a denied
    // subdirectory inside an allowed root must not be searched or read (the
    // root itself was validated before the walk).
    let files: Vec<(PathBuf, String)> = files
        .into_iter()
        .filter(|(p, p_str)| match safety {
            Some(s) => {
                if validate_tool_path(p_str, s).is_ok() {
                    true
                } else {
                    if !is_single_link_regular_file(p) {
                        unreadable_files = unreadable_files.saturating_add(1);
                    }
                    false
                }
            }
            None => true,
        })
        .collect();

    for (file_path, file_path_str) in files {
        if explicit_tool_results_root && !is_workspace_tool_results_path(&file_path) {
            continue;
        }
        let content = match crate::maybe_block_in_place(|| -> Result<String> {
            if exact_file || explicit_tool_results_root {
                match safety {
                    Some(s) => {
                        let validated =
                            crate::tools::file::open_checked_regular_with_path(&file_path_str, s)?;
                        read_handle_to_string_capped(validated.file, MAX_SOURCE_READ_SIZE)
                    }
                    None => {
                        let file = crate::safety::source_context::open_broad_discovery_regular(
                            &file_path,
                        )?;
                        read_handle_to_string_capped(file, MAX_SOURCE_READ_SIZE)
                    }
                }
            } else {
                crate::safety::source_context::read_broad_discovery_utf8_detailed_in_root(
                    path, &file_path,
                )
            }
        }) {
            Ok(c) => c,
            Err(err) => {
                record_grep_file_read_error(
                    &err,
                    exact_file,
                    &mut skipped_large_files,
                    &mut unreadable_files,
                );
                continue;
            }
        };

        let lines: Vec<&str> = content.lines().collect();
        let mut key_state = crate::safety::redact::KeyBlockState::default();
        let redacted_lines: Vec<String> = lines
            .iter()
            .map(|l| crate::safety::redact::redact_file_key_blocks_in_line(l, &mut key_state))
            .collect();

        for (line_num, line) in lines.iter().enumerate() {
            if let Some(m) = regex.find(line) {
                total_matches += 1;

                if total_matches <= skip_offset {
                    continue;
                }

                if matches.len() < max_matches {
                    let start = line_num.saturating_sub(context_lines);
                    let end = (line_num + context_lines + 1).min(redacted_lines.len());

                    let context_before: Vec<String> = redacted_lines[start..line_num].to_vec();

                    let context_after: Vec<String> = if line_num + 1 < redacted_lines.len() {
                        redacted_lines[(line_num + 1)..end].to_vec()
                    } else {
                        vec![]
                    };

                    matches.push(GrepMatch {
                        file: file_path_str.clone(),
                        line: (line_num + 1) as u32,
                        column: (m.start() + 1) as u32,
                        content: redacted_lines[line_num].clone(),
                        context_before,
                        context_after,
                    });
                }
            }
        }
    }

    let file_count = matches
        .iter()
        .map(|m| &m.file)
        .collect::<std::collections::HashSet<_>>()
        .len();

    Ok(GrepSearchResult {
        matches,
        total_matches,
        file_count,
        skipped_large_files,
        unreadable_files,
        walk_errors,
        first_walk_error,
    })
}

/// Standalone function for grep search (for use in tests and other modules).
/// Attempts ripgrep first, then falls back to the built-in walker.
///
/// This helper applies NO path policy (it has no config); the `Tool`
/// implementation is the policy-enforcing entry point.
pub fn grep_search(
    pattern: &str,
    path: &str,
    recursive: bool,
    max_matches: usize,
    offset: usize,
) -> GrepSearchResult {
    if recursive && rg_available() {
        if let Ok(result) = run_ripgrep(
            pattern,
            path,
            false,
            0,
            max_matches,
            offset,
            None,
            None,
            None,
        ) {
            return result;
        }
    }

    match run_builtin_grep(
        pattern,
        path,
        recursive,
        false,
        0,
        max_matches,
        offset,
        None,
        None,
        None,
    ) {
        Ok(r) => r,
        Err(err) => GrepSearchResult {
            walk_errors: 1,
            first_walk_error: Some(err.to_string()),
            ..GrepSearchResult::empty()
        },
    }
}

#[cfg(test)]
mod private_state_walk_tests {
    use super::*;
    use std::fs;

    fn permissive_safety() -> SafetyConfig {
        SafetyConfig {
            allowed_paths: vec!["/**".to_string()],
            ..SafetyConfig::default()
        }
    }

    fn write(path: &Path, content: &str) {
        fs::create_dir_all(path.parent().expect("parent")).expect("create parent");
        fs::write(path, content).expect("write fixture");
    }

    #[tokio::test]
    async fn broad_grep_and_explicit_private_roots_prune_private_state() {
        let temp = tempfile::tempdir().expect("tempdir");
        write(&temp.path().join("public.txt"), "private_state_marker\n");
        for dir in [".claude", ".codex", ".agents", ".qwen", ".superpowers"] {
            write(
                &temp.path().join(dir).join("private.txt"),
                "private_state_marker\n",
            );
        }

        let tool = GrepSearch::with_safety_config(permissive_safety());
        let broad = tool
            .execute(serde_json::json!({
                "pattern": "private_state_marker",
                "path": temp.path(),
                "include": "*.txt"
            }))
            .await
            .expect("broad grep");
        let matches = broad["matches"].as_array().expect("matches");
        assert_eq!(matches.len(), 1, "{broad}");
        assert!(matches[0]["file"]
            .as_str()
            .is_some_and(|path| path.ends_with("public.txt")));

        let explicit_root = temp.path().join(".claude");
        assert!(
            tool.execute(serde_json::json!({
                "pattern": "private_state_marker",
                "path": explicit_root,
                "include": "*.txt"
            }))
            .await
            .is_err(),
            "explicit private grep root must be rejected by path policy"
        );

        let exact_private_file = temp.path().join(".claude/private.txt");
        assert!(
            tool.execute(serde_json::json!({
                "pattern": "private_state_marker",
                "path": exact_private_file,
                "include": "*.txt"
            }))
            .await
            .is_err(),
            "exact private file grep must be rejected by path policy"
        );

        let builtin_root = temp.path().to_path_buf();
        let builtin = tokio::task::spawn_blocking(move || {
            let safety = permissive_safety();
            run_builtin_grep(
                "private_state_marker",
                builtin_root.to_str().expect("utf8 root"),
                true,
                false,
                0,
                20,
                0,
                Some("*.txt"),
                None,
                Some(&safety),
            )
        })
        .await
        .expect("builtin task")
        .expect("builtin broad grep");
        assert_eq!(builtin.matches.len(), 1);
        let builtin = tokio::task::spawn_blocking(move || {
            let safety = permissive_safety();
            run_builtin_grep(
                "private_state_marker",
                explicit_root.to_str().expect("utf8 private root"),
                true,
                false,
                0,
                20,
                0,
                Some("*.txt"),
                None,
                Some(&safety),
            )
        })
        .await
        .expect("builtin task")
        .expect("builtin explicit private grep");
        assert!(builtin.matches.is_empty());
        assert_eq!(
            builtin.walk_errors, 1,
            "refused private root must report incomplete_corpus / walk_errors > 0"
        );
    }

    #[test]
    fn broad_directory_search_omits_alternate_case_private_state() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path().join("search_root");
        fs::create_dir(&root).expect("search root");
        assert!(
            !crate::safety::source_context::is_private_discovery_dir_name(
                root.file_name().expect("search root name")
            ),
            "search root must not itself be a private discovery name"
        );
        let marker = "alternate_case_private_marker";
        for dir in [".Claude", ".GIT", ".Selfware"] {
            write(&root.join(dir).join("secret.txt"), &format!("{marker}\n"));
        }
        write(&root.join("visible.txt"), "public_visible_marker\n");
        let root_str = root.to_str().expect("utf8 root");

        let assert_private_omitted = |result: &GrepSearchResult| {
            assert!(
                result.matches.is_empty() && result.total_matches == 0,
                "{:?}",
                result.matches
            );
            assert!(
                result.walk_errors >= 3,
                "pruned alternate-case private dirs must increment walk_errors: {result:?}"
            );
        };
        let assert_public_visible = |result: &GrepSearchResult| {
            assert_eq!(result.matches.len(), 1, "{:?}", result.matches);
            assert_eq!(result.total_matches, 1);
            assert!(result.matches[0].file.ends_with("visible.txt"));
            assert!(
                result.walk_errors >= 3,
                "public hit alongside pruned private dirs must still report walk_errors: {result:?}"
            );
        };

        if rg_available() {
            let external = run_ripgrep(marker, root_str, false, 0, 20, 0, None, None, None)
                .expect("external broad grep");
            assert_private_omitted(&external);
            let public = run_ripgrep(
                "public_visible_marker",
                root_str,
                false,
                0,
                20,
                0,
                None,
                None,
                None,
            )
            .expect("external public grep");
            assert_public_visible(&public);
        }

        let builtin = run_builtin_grep(marker, root_str, true, false, 0, 20, 0, None, None, None)
            .expect("builtin broad grep");
        assert_private_omitted(&builtin);
        let builtin_public = run_builtin_grep(
            "public_visible_marker",
            root_str,
            true,
            false,
            0,
            20,
            0,
            None,
            None,
            None,
        )
        .expect("builtin public grep");
        assert_public_visible(&builtin_public);
    }

    #[test]
    fn exact_file_search_under_dot_claude_still_returns_the_marker() {
        let temp = tempfile::tempdir().expect("tempdir");
        let marker = "exact_dot_claude_marker";
        let safety = permissive_safety();

        for dir in [".claude", ".Claude", ".git", ".GIT", ".selfware"] {
            let file = temp.path().join(dir).join("notes.txt");
            write(&file, &format!("{marker}\n"));
            let file_str = file.to_str().expect("utf8 file");

            if rg_available() {
                assert!(
                    run_ripgrep(marker, file_str, false, 0, 20, 0, None, None, Some(&safety))
                        .is_err(),
                    "external exact grep must refuse {dir}/notes.txt"
                );
            }

            assert!(
                run_builtin_grep(
                    marker,
                    file_str,
                    true,
                    false,
                    0,
                    20,
                    0,
                    None,
                    None,
                    Some(&safety),
                )
                .is_err(),
                "builtin exact grep must refuse {dir}/notes.txt"
            );
        }
    }

    #[test]
    fn repository_exclusions_follow_caller_globs() {
        let command = build_rg_command("needle", ".", false, Some("*"), None);
        let args = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        let include = args
            .iter()
            .position(|arg| arg == "--glob=*")
            .expect("caller include");
        assert!(
            args.iter().any(|arg| arg == "--glob-case-insensitive"),
            "{args:?}"
        );
        for private in REPOSITORY_EXCLUSION_GLOBS {
            let position = args
                .iter()
                .position(|arg| arg == private)
                .unwrap_or_else(|| panic!("missing private exclusion {private}: {args:?}"));
            assert!(position > include, "{args:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn recursive_backends_omit_hard_links_but_exact_file_search_remains_available() {
        let root = tempfile::tempdir().expect("root");
        let outside = tempfile::tempdir().expect("outside");
        write(
            &root.path().join("visible.txt"),
            "hard_link_marker visible\n",
        );
        let secret = outside.path().join("secret.txt");
        write(&secret, "hard_link_marker secret\n");
        let linked = root.path().join("linked.txt");
        std::fs::hard_link(&secret, &linked).expect("hard link");
        let safety = permissive_safety();

        let builtin = run_builtin_grep(
            "hard_link_marker",
            root.path().to_str().expect("utf8 root"),
            true,
            false,
            0,
            20,
            0,
            None,
            None,
            None,
        )
        .expect("builtin broad grep");
        assert_eq!(builtin.matches.len(), 1, "{:?}", builtin.matches);
        assert!(builtin.matches[0].file.ends_with("visible.txt"));
        assert!(
            builtin.unreadable_files >= 1,
            "omitted hard link must mark builtin grep corpus incomplete: {builtin:?}"
        );

        assert!(
            run_builtin_grep(
                "hard_link_marker",
                linked.to_str().expect("utf8 link"),
                true,
                false,
                0,
                20,
                0,
                None,
                None,
                Some(&safety),
            )
            .is_err(),
            "builtin exact grep must refuse hard links (nlink != 1)"
        );

        if rg_available() {
            let external = run_ripgrep(
                "hard_link_marker",
                root.path().to_str().expect("utf8 root"),
                false,
                0,
                20,
                0,
                None,
                None,
                None,
            )
            .expect("external broad grep");
            assert_eq!(external.matches.len(), 1, "{:?}", external.matches);
            assert!(external.matches[0].file.ends_with("visible.txt"));
            assert!(
                external.unreadable_files >= 1,
                "omitted hard link must mark external grep corpus incomplete: {external:?}"
            );

            assert!(
                run_ripgrep(
                    "hard_link_marker",
                    linked.to_str().expect("utf8 link"),
                    false,
                    0,
                    20,
                    0,
                    None,
                    None,
                    Some(&safety),
                )
                .is_err(),
                "external exact grep must refuse hard links (nlink != 1)"
            );
        }
    }

    #[test]
    fn ripgrep_does_not_drop_matches_beyond_500_columns() {
        let temp = tempfile::tempdir().expect("tempdir");
        let long_line = format!("{}needle_past_col_500\n", "x".repeat(700));
        let file = temp.path().join("long.txt");
        write(&file, &long_line);
        let file_str = file.to_str().expect("utf8 file");
        let safety = permissive_safety();

        let cmd = build_rg_command("needle_past_col_500", file_str, false, None, None);
        let args: Vec<String> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(
            !args.iter().any(|a| a.starts_with("--max-columns")),
            "build_rg_command must not cap columns at 500: {args:?}"
        );

        if rg_available() {
            let res = run_ripgrep(
                "needle_past_col_500",
                file_str,
                false,
                0,
                20,
                0,
                None,
                None,
                Some(&safety),
            )
            .expect("ripgrep long line");
            assert_eq!(res.matches.len(), 1);
            assert_eq!(res.total_matches, 1);
        }
    }

    #[cfg(unix)]
    #[test]
    fn top_level_symlink_to_file_is_not_treated_as_exact_file() {
        use std::os::unix::fs::symlink;

        let temp = tempfile::tempdir().expect("tempdir");
        let target = temp.path().join(".claude").join("secret.txt");
        write(&target, "symlink_target_marker\n");
        let link = temp.path().join("public_link.txt");
        symlink(&target, &link).expect("create symlink");
        let link_str = link.to_str().expect("utf8 link");
        let safety = permissive_safety();

        let builtin = run_builtin_grep(
            "symlink_target_marker",
            link_str,
            true,
            false,
            0,
            20,
            0,
            None,
            None,
            Some(&safety),
        )
        .expect("builtin symlink grep");
        assert!(builtin.matches.is_empty(), "{:?}", builtin.matches);
        assert!(
            builtin.walk_errors >= 1,
            "skipped top-level symlink must mark builtin corpus incomplete: {builtin:?}"
        );

        if rg_available() {
            let external = run_ripgrep(
                "symlink_target_marker",
                link_str,
                false,
                0,
                20,
                0,
                None,
                None,
                Some(&safety),
            )
            .expect("external symlink grep");
            assert!(external.matches.is_empty(), "{:?}", external.matches);
            assert!(
                external.walk_errors >= 1,
                "skipped top-level symlink must mark external corpus incomplete: {external:?}"
            );
        }
    }

    #[tokio::test]
    async fn grep_search_allows_tool_results_spill_file_and_directory() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path().canonicalize().expect("canonicalize tempdir");
        write(
            &root.join(".selfware/tool_results/shell_exec_1.json"),
            "{\"stdout\":\"spilled_needle_value\"}\n",
        );
        write(
            &root.join(".selfware/evolve-graph.yaml"),
            "spilled_needle_value\n",
        );

        let safety = SafetyConfig {
            allowed_paths: vec![format!("{}/**", root.display())],
            ..SafetyConfig::default()
        };
        let tool = GrepSearch::with_safety_config(safety);

        let exact_res = crate::tools::workspace_root::scope(
            crate::tools::workspace_root::WorkspaceRoot::fixed(&root),
            tool.execute(serde_json::json!({
                "pattern": "spilled_needle_value",
                "path": ".selfware/tool_results/shell_exec_1.json"
            })),
        )
        .await
        .expect("exact tool_results spill grep must succeed");
        assert_eq!(exact_res["count"], 1, "{exact_res}");

        let dir_res = crate::tools::workspace_root::scope(
            crate::tools::workspace_root::WorkspaceRoot::fixed(&root),
            tool.execute(serde_json::json!({
                "pattern": "spilled_needle_value",
                "path": ".selfware/tool_results"
            })),
        )
        .await
        .expect("directory tool_results spill grep must succeed");
        assert_eq!(dir_res["count"], 1, "{dir_res}");

        let non_recursive_res = crate::tools::workspace_root::scope(
            crate::tools::workspace_root::WorkspaceRoot::fixed(&root),
            tool.execute(serde_json::json!({
                "pattern": "spilled_needle_value",
                "path": ".selfware/tool_results",
                "recursive": false
            })),
        )
        .await
        .expect("builtin tool_results spill grep must succeed");
        assert_eq!(non_recursive_res["count"], 1, "{non_recursive_res}");

        assert!(
            crate::tools::workspace_root::scope(
                crate::tools::workspace_root::WorkspaceRoot::fixed(&root),
                tool.execute(serde_json::json!({
                    "pattern": "spilled_needle_value",
                    "path": ".selfware/evolve-graph.yaml"
                })),
            )
            .await
            .is_err(),
            "other .selfware files must remain blocked"
        );
    }

    #[tokio::test]
    async fn child_private_discovery_dir_marks_grep_truncated_while_active_git_stays_clean() {
        let tool = GrepSearch::with_safety_config(permissive_safety());

        // 1. Clean `.git` + `target/` + `node_modules/` repo stays `truncated: false`.
        let clean = tempfile::tempdir().expect("clean tempdir");
        write(&clean.path().join("src/visible.txt"), "clean_repo_needle\n");
        write(&clean.path().join(".git/HEAD"), "ref: refs/heads/main\n");
        write(&clean.path().join("target/gen.txt"), "clean_repo_needle\n");
        write(
            &clean.path().join("node_modules/pkg/index.js"),
            "clean_repo_needle\n",
        );

        let clean_exec = tool
            .execute(serde_json::json!({
                "pattern": "clean_repo_needle",
                "path": clean.path().to_str().expect("utf8")
            }))
            .await
            .expect("clean grep execute");
        assert_eq!(clean_exec["count"], 1, "{clean_exec}");
        assert_eq!(clean_exec["truncated"], false, "{clean_exec}");
        assert_eq!(clean_exec["incomplete_corpus"], false, "{clean_exec}");
        assert_eq!(clean_exec["walk_errors"], 0, "{clean_exec}");

        let clean_builtin = run_builtin_grep(
            "clean_repo_needle",
            clean.path().to_str().expect("utf8"),
            true,
            false,
            0,
            20,
            0,
            None,
            None,
            None,
        )
        .expect("clean builtin grep");
        assert_eq!(clean_builtin.matches.len(), 1);
        assert_eq!(clean_builtin.walk_errors, 0);

        // 2. Tree with `src/visible.txt` + `.claude/private.txt` omits `.claude` and sets `truncated: true`.
        let with_private = tempfile::tempdir().expect("private child tempdir");
        write(
            &with_private.path().join("src/visible.txt"),
            "shared_grep_needle\n",
        );
        write(
            &with_private.path().join(".claude/private.txt"),
            "shared_grep_needle\n",
        );

        let priv_exec = tool
            .execute(serde_json::json!({
                "pattern": "shared_grep_needle",
                "path": with_private.path().to_str().expect("utf8")
            }))
            .await
            .expect("private child grep execute");
        assert_eq!(priv_exec["count"], 1, "{priv_exec}");
        assert_eq!(priv_exec["truncated"], true, "{priv_exec}");
        assert_eq!(priv_exec["incomplete_corpus"], true, "{priv_exec}");
        assert!(priv_exec["walk_errors"].as_u64().unwrap_or(0) >= 1);

        let priv_builtin = run_builtin_grep(
            "shared_grep_needle",
            with_private.path().to_str().expect("utf8"),
            true,
            false,
            0,
            20,
            0,
            None,
            None,
            None,
        )
        .expect("private child builtin grep");
        assert_eq!(priv_builtin.matches.len(), 1);
        assert!(priv_builtin.walk_errors >= 1);

        // 3. Excluded dot-dirs (`.venv`, `.worktrees`) and non-excluded dot-dirs (`src/.hidden`)
        // prune descent and set `truncated: true, incomplete_corpus: true` on both `rg` and builtin paths.
        for dot_rel in [".venv", ".worktrees", "src/.hidden"] {
            let with_dot = tempfile::tempdir().expect("dot child tempdir");
            write(
                &with_dot.path().join("src/visible.txt"),
                "dot_dir_grep_needle\n",
            );
            if dot_rel == ".venv" {
                write(&with_dot.path().join(".venv/pyvenv.cfg"), "home = /usr\n");
            }
            write(
                &with_dot.path().join(dot_rel).join("hidden.txt"),
                "dot_dir_grep_needle\n",
            );

            let dot_exec = tool
                .execute(serde_json::json!({
                    "pattern": "dot_dir_grep_needle",
                    "path": with_dot.path().to_str().expect("utf8")
                }))
                .await
                .expect("dot child grep execute");
            assert_eq!(dot_exec["count"], 1, "{dot_rel}: {dot_exec}");
            assert_eq!(dot_exec["total_matches"], 1, "{dot_rel}: {dot_exec}");
            assert_eq!(dot_exec["truncated"], true, "{dot_rel}: {dot_exec}");
            assert_eq!(dot_exec["incomplete_corpus"], true, "{dot_rel}: {dot_exec}");
            assert!(
                dot_exec["walk_errors"].as_u64().unwrap_or(0) >= 1,
                "{dot_rel}: {dot_exec}"
            );

            let dot_builtin = run_builtin_grep(
                "dot_dir_grep_needle",
                with_dot.path().to_str().expect("utf8"),
                true,
                false,
                0,
                20,
                0,
                None,
                None,
                None,
            )
            .expect("dot child builtin grep");
            assert_eq!(dot_builtin.matches.len(), 1, "{dot_rel}: {dot_builtin:?}");
            assert_eq!(dot_builtin.total_matches, 1, "{dot_rel}: {dot_builtin:?}");
            assert!(dot_builtin.walk_errors >= 1, "{dot_rel}: {dot_builtin:?}");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn ripgrep_lingering_pipe_descendant_is_killed_and_fails_without_false_clean_success() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("tempdir");
        let search_dir = dir.path().join("corpus");
        write(&search_dir.join("a.txt"), "needle_here\n");

        let desc_pid_file = dir.path().join("lingering_desc.pid");
        let desc_pid_tmp = dir.path().join("lingering_desc.tmp");
        let script_path = dir.path().join("lingering_pipe_rg.sh");
        // Child inherits stdout/stderr (keeping pipe open!) while direct rg script exits 0.
        fs::write(
            &script_path,
            format!(
                "#!/bin/sh\nsleep 60 &\nchild=$!\nprintf '%s\\n' \"$child\" > '{}'\nmv '{}' '{}'\nexit 0\n",
                desc_pid_tmp.display(),
                desc_pid_tmp.display(),
                desc_pid_file.display()
            ),
        )
        .expect("write lingering rg script");
        fs::set_permissions(&script_path, fs::Permissions::from_mode(0o755)).expect("chmod script");

        let mut tool = GrepSearch::with_safety_config(permissive_safety());
        tool.rg_program_override = Some(script_path);
        tool.timeout_override = Some(Duration::from_secs(10));

        let err = tool
            .execute(serde_json::json!({
                "pattern": "needle_here",
                "path": search_dir.to_str().unwrap()
            }))
            .await
            .expect_err(
                "lingering descendant holding pipe must fail closed without builtin fallback",
            );
        let msg = format!("{err:#}");
        assert!(
            msg.contains("lingering descendant"),
            "expected explicit lingering descendant error, got: {msg}"
        );

        let desc_pid: u32 = fs::read_to_string(&desc_pid_file)
            .expect("descendant pid recorded")
            .trim()
            .parse()
            .expect("parse descendant pid");
        assert!(
            crate::tools::process_guard::wait_for_pids_exit_bounded(
                &[desc_pid],
                Duration::from_secs(3)
            ),
            "lingering descendant pid={desc_pid} must be terminated before grep_search returns"
        );
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/tools/grep_search/mod_test.rs"]
mod tests;
