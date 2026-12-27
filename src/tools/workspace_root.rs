//! Explicit per-agent workspace root.
//!
//! The workspace root is the directory every tool resolves relative paths
//! against, validates paths against (see
//! `crate::tools::file::validate_tool_path`) and runs subprocesses in. It
//! used to be the PROCESS current directory, and entering a git worktree
//! called `std::env::set_current_dir` — a single global shared by every Tokio
//! worker thread, every concurrently running agent, background job, LSP server
//! and subprocess. Entering a worktree in one agent therefore silently moved
//! the workspace of everything else in the process.
//!
//! A [`WorkspaceRoot`] is a cheaply clonable handle (`Arc<RwLock<..>>`) owned
//! by an agent's [`crate::tools::ToolRegistry`]. The registry (and the agent's
//! tool dispatch) runs every tool call inside [`scope`], which installs the
//! handle as a Tokio task-local; tools read it through [`current`] /
//! [`current_path`] / [`anchor`] / [`CommandRootExt::in_workspace_root`]
//! without any change to the `Tool::execute(args)` signature. Entering or
//! exiting a worktree pushes/pops a level on the handle — the process cwd is
//! never touched.
//!
//! A root that has not entered a worktree *follows the process cwd*: it
//! resolves to `std::env::current_dir()` at use time. Production code never
//! changes the process cwd after startup, so this equals "the cwd at startup",
//! and behaviour with no worktree entered is byte-identical to the legacy
//! behaviour: relative paths are left relative ([`anchor`] is a no-op) and
//! subprocesses inherit the process cwd ([`CommandRootExt::in_workspace_root`]
//! is a no-op). Only once a root diverges from the process cwd (a worktree was
//! entered, or the root was pinned with [`WorkspaceRoot::fixed`]) do paths get
//! anchored and commands get an explicit `current_dir`.
//!
//! Outside any [`scope`] (unit tests calling a tool directly, startup code)
//! [`current`] falls back to one process-default handle with the same
//! follow-the-cwd semantics.
//!
//! Task-locals do not cross `tokio::spawn` / `spawn_blocking`: a tool that
//! hands work to another task must resolve its paths (or capture
//! [`current`]) before spawning. Use [`spawn`] / [`spawn_blocking`] when the
//! spawned work may consult the active root.

use anyhow::{Context, Result};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};

#[derive(Debug)]
struct RootState {
    /// `None` = follow the process cwd; `Some` = pinned base directory.
    base: Option<PathBuf>,
    /// Entered worktrees, innermost last. Empty = not in a worktree.
    worktrees: Vec<PathBuf>,
}

/// A shared, explicit workspace root (see the module docs).
#[derive(Clone, Debug)]
pub struct WorkspaceRoot {
    inner: Arc<RwLock<RootState>>,
}

fn process_cwd() -> PathBuf {
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

/// Win32 directory `MAX_PATH` limit (`260 - 12 = 248` UTF-16 `WCHAR`s, excluding NUL)
/// beyond which `cmd.exe` rejects `lpCurrentDirectory` and silently falls back to
/// `C:\Windows`.
pub(crate) const WINDOWS_CMD_EXE_MAX_WORKDIR_UTF16: usize = 248;

#[inline]
fn is_windows_drive_absolute_str(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
}

#[inline]
fn is_windows_unc_or_device_prefix_str(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() >= 2
        && (bytes[0] == b'\\' || bytes[0] == b'/')
        && (bytes[1] == b'\\' || bytes[1] == b'/')
}

#[inline]
fn is_windows_local_drive_or_verbatim_drive_str(raw: &str) -> bool {
    is_windows_drive_absolute_str(raw)
        || raw
            .strip_prefix(r"\\?\")
            .is_some_and(is_windows_drive_absolute_str)
}

/// Returns `true` when `shell` refers to the legacy Windows console shell
/// (`cmd` or `cmd.exe`, bare or full path), which silently falls back to
/// `C:\Windows` when launched with a UNC or `>= 248`-char working directory.
pub fn is_windows_cmd_exe_shell(shell: &str) -> bool {
    let normalized = shell.trim().trim_matches('"');
    let basename = normalized.rsplit(['\\', '/']).next().unwrap_or(normalized);
    basename.eq_ignore_ascii_case("cmd") || basename.eq_ignore_ascii_case("cmd.exe")
}

/// Pure string helper stripping a Windows `\\?\X:\...` verbatim drive prefix
/// when the simplified path fits within Win32 directory `MAX_PATH` (`< 248` UTF-16 `WCHAR`s).
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn simplify_windows_verbatim_drive_str(raw: &str) -> Option<&str> {
    let rest = raw.strip_prefix(r"\\?\")?;
    if is_windows_drive_absolute_str(rest)
        && rest.encode_utf16().count() < WINDOWS_CMD_EXE_MAX_WORKDIR_UTF16
    {
        Some(rest)
    } else {
        None
    }
}

/// Strip a Windows `\\?\X:\...` verbatim drive prefix so legacy Win32 console
/// hosts (`cmd.exe`) accept `path` as `lpCurrentDirectory` instead of printing
/// `"UNC paths are not supported. Defaulting to Windows directory."` and falling
/// back to `C:\Windows`. No-op on non-Windows platforms, network UNC paths
/// (`\\?\UNC\...`), and paths `>= 248` chars that require extended-length syntax.
pub fn simplify_windows_verbatim_path(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let raw = path.to_string_lossy();
        if let Some(rest) = simplify_windows_verbatim_drive_str(&raw) {
            return PathBuf::from(rest);
        }
        path.to_path_buf()
    }
    #[cfg(not(windows))]
    {
        path.to_path_buf()
    }
}

#[cfg(windows)]
fn try_get_windows_short_path(extended_or_local_path: &str) -> Option<String> {
    use std::ffi::OsString;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};

    #[link(name = "kernel32")]
    extern "system" {
        fn GetShortPathNameW(
            lpsz_long_path: *const u16,
            lpsz_short_path: *mut u16,
            cch_buffer: u32,
        ) -> u32;
    }

    if extended_or_local_path.contains('\0') {
        return None;
    }
    let wide: Vec<u16> = std::ffi::OsStr::new(extended_or_local_path)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let needed = unsafe { GetShortPathNameW(wide.as_ptr(), std::ptr::null_mut(), 0) };
    if needed == 0 {
        return None;
    }
    let mut buf = vec![0u16; needed as usize];
    let copied = unsafe { GetShortPathNameW(wide.as_ptr(), buf.as_mut_ptr(), needed) };
    if copied == 0 || copied >= needed {
        return None;
    }
    let short_str = OsString::from_wide(&buf[..copied as usize])
        .into_string()
        .ok()?;
    let clean = simplify_windows_verbatim_drive_str(&short_str)
        .unwrap_or(short_str.as_str())
        .to_string();
    if is_windows_drive_absolute_str(&clean)
        && !is_windows_unc_or_device_prefix_str(&clean)
        && clean.encode_utf16().count() < WINDOWS_CMD_EXE_MAX_WORKDIR_UTF16
        && Path::new(&clean).is_dir()
    {
        Some(clean)
    } else {
        None
    }
}

/// Pure, cross-platform validation core for `cmd.exe` working directories with
/// an injectable 8.3 short-path resolver so unit tests on all platforms exercise
/// `< 248` drive paths, `\\?\X:\...` stripping, 8.3 shortening, and fail-closed
/// rejection of UNC (`\\server\share`, `\\?\UNC\...`, `//server/share`) and
/// unshortenable `>= 248`-char paths.
pub(crate) fn validate_windows_cmd_exe_workdir_with_shortener<F>(
    raw: &str,
    shorten: F,
) -> std::result::Result<String, String>
where
    F: FnOnce(&str) -> Option<String>,
{
    if raw.trim().is_empty() || raw.contains('\0') {
        return Err(format!(
            "Refusing to launch cmd.exe with UNC or >=248-char working directory {raw:?} \
             (empty or NUL path) because cmd.exe silently falls back to C:\\Windows"
        ));
    }

    let mut candidate = simplify_windows_verbatim_drive_str(raw)
        .unwrap_or(raw)
        .to_string();

    if candidate.encode_utf16().count() >= WINDOWS_CMD_EXE_MAX_WORKDIR_UTF16
        && is_windows_local_drive_or_verbatim_drive_str(raw)
    {
        let extended_query = if raw.starts_with(r"\\?\") {
            raw.to_string()
        } else {
            format!(r"\\?\{}", raw.replace('/', r"\"))
        };
        if let Some(shortened) = shorten(&extended_query) {
            let clean_short = simplify_windows_verbatim_drive_str(&shortened)
                .unwrap_or(shortened.as_str())
                .to_string();
            if is_windows_drive_absolute_str(&clean_short)
                && !is_windows_unc_or_device_prefix_str(&clean_short)
                && clean_short.encode_utf16().count() < WINDOWS_CMD_EXE_MAX_WORKDIR_UTF16
            {
                candidate = clean_short;
            }
        }
    }

    let utf16_len = candidate.encode_utf16().count();
    if is_windows_unc_or_device_prefix_str(&candidate)
        || utf16_len >= WINDOWS_CMD_EXE_MAX_WORKDIR_UTF16
        || !is_windows_drive_absolute_str(&candidate)
    {
        return Err(format!(
            "Refusing to launch cmd.exe with UNC or >=248-char working directory '{}' \
             (utf16_len={utf16_len}) because cmd.exe silently falls back to C:\\Windows",
            raw
        ));
    }

    Ok(candidate)
}

/// Validate (and on Windows, attempt 8.3 shortening of `>= 248`-char local drive paths)
/// a working directory string before launching `cmd.exe`, failing closed if the resulting
/// path is UNC (`\\server\share`, `\\?\UNC\...`, `//server/share`) or `>= 248` UTF-16 chars.
pub fn validate_windows_cmd_exe_workdir_str(raw: &str) -> std::result::Result<String, String> {
    #[cfg(windows)]
    {
        validate_windows_cmd_exe_workdir_with_shortener(raw, try_get_windows_short_path)
    }
    #[cfg(not(windows))]
    {
        validate_windows_cmd_exe_workdir_with_shortener(raw, |_| None)
    }
}

/// Prepare a verified `< 248`-char local drive `PathBuf` suitable for `cmd.exe`
/// `lpCurrentDirectory`, or fail closed with a descriptive error before spawn so
/// `cmd.exe` can never silently fall back to `C:\Windows`.
pub fn prepare_windows_cmd_exe_workdir(path: &Path) -> std::result::Result<PathBuf, String> {
    let Some(raw) = path.to_str() else {
        return Err(format!(
            "Refusing to launch cmd.exe with UNC or >=248-char working directory '{}' \
             (non-UTF-8 path) because cmd.exe silently falls back to C:\\Windows",
            path.display()
        ));
    };
    validate_windows_cmd_exe_workdir_str(raw).map(PathBuf::from)
}

impl Default for WorkspaceRoot {
    fn default() -> Self {
        Self::follow_process_cwd()
    }
}

impl WorkspaceRoot {
    /// A root whose base is the process cwd at use time (see module docs).
    pub fn follow_process_cwd() -> Self {
        Self::with_base(None)
    }

    /// A root pinned to an explicit base directory, independent of the
    /// process cwd.
    pub fn fixed(base: impl Into<PathBuf>) -> Self {
        let base = base.into();
        let base = if base.is_absolute() {
            base
        } else {
            process_cwd().join(base)
        };
        let base = simplify_windows_verbatim_path(&base);
        Self::with_base(Some(base))
    }

    fn with_base(base: Option<PathBuf>) -> Self {
        Self {
            inner: Arc::new(RwLock::new(RootState {
                base,
                worktrees: Vec::new(),
            })),
        }
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, RootState> {
        self.inner.read().unwrap_or_else(|e| e.into_inner())
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, RootState> {
        self.inner.write().unwrap_or_else(|e| e.into_inner())
    }

    /// The directory tools currently resolve against: the innermost entered
    /// worktree, else the base.
    pub fn path(&self) -> PathBuf {
        let state = self.read();
        match state.worktrees.last() {
            Some(wt) => wt.clone(),
            None => state.base.clone().unwrap_or_else(process_cwd),
        }
    }

    /// The base directory (outside every worktree).
    pub fn base(&self) -> PathBuf {
        self.read().base.clone().unwrap_or_else(process_cwd)
    }

    /// The root differs from the process cwd by construction (pinned base or
    /// an entered worktree). When `false`, the OS already resolves relative
    /// paths and spawns subprocesses exactly where this root points.
    pub fn is_explicit(&self) -> bool {
        let state = self.read();
        state.base.is_some() || !state.worktrees.is_empty()
    }

    /// Whether a worktree is currently entered on this root.
    pub fn is_in_worktree(&self) -> bool {
        !self.read().worktrees.is_empty()
    }

    /// The innermost entered worktree, if any.
    pub fn current_worktree(&self) -> Option<PathBuf> {
        self.read().worktrees.last().cloned()
    }

    /// True when both handles share the same underlying root.
    pub fn same_root(&self, other: &WorkspaceRoot) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }

    /// Resolve `path` against this root: absolute paths are returned as-is,
    /// relative ones are joined onto [`Self::path`].
    pub fn resolve(&self, path: &Path) -> PathBuf {
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.path().join(path)
        }
    }

    /// Like [`Self::resolve`], but a relative path is left untouched when the
    /// root is not explicit (it follows the process cwd, so the OS resolves
    /// it identically) — keeping tool inputs/outputs byte-identical when no
    /// worktree is entered.
    pub fn anchor_path(&self, path: &Path) -> PathBuf {
        if path.is_absolute() || !self.is_explicit() {
            path.to_path_buf()
        } else {
            self.path().join(path)
        }
    }

    /// String form of [`Self::anchor_path`].
    pub fn anchor_str(&self, path: &str) -> String {
        let p = Path::new(path);
        if p.is_absolute() || !self.is_explicit() {
            path.to_string()
        } else {
            self.path().join(p).to_string_lossy().into_owned()
        }
    }

    /// The directory a subprocess must be started in, or `None` when the
    /// root follows the process cwd (the child inherits the right directory).
    pub fn command_dir(&self) -> Option<PathBuf> {
        if self.is_explicit() {
            Some(simplify_windows_verbatim_path(&self.path()))
        } else {
            None
        }
    }

    /// Enter `dir` as a worktree level. A relative `dir` is resolved against
    /// the current root. The directory must exist; on failure nothing changes.
    /// Returns the (resolved) directory now in effect. The process cwd is not
    /// touched.
    pub fn enter(&self, dir: &Path) -> Result<PathBuf> {
        let mut state = self.write();
        let current = match state.worktrees.last() {
            Some(wt) => wt.clone(),
            None => state.base.clone().unwrap_or_else(process_cwd),
        };
        let target = if dir.is_absolute() {
            dir.to_path_buf()
        } else {
            current.join(dir)
        };
        if !target.is_dir() {
            anyhow::bail!(
                "Failed to change to worktree directory: {} (not a directory)",
                target.display()
            );
        }
        state.worktrees.push(target.clone());
        Ok(target)
    }

    /// Leave the innermost worktree. Returns `(restored, left)`: the directory
    /// now in effect and the worktree just left. Fails — leaving the state
    /// unchanged — when not in a worktree or when the directory to restore to
    /// no longer exists (an exit must never report success while every later
    /// relative path would resolve against a vanished directory).
    pub fn exit(&self) -> Result<(PathBuf, PathBuf)> {
        let mut state = self.write();
        let len = state.worktrees.len();
        if len == 0 {
            anyhow::bail!("Not currently in a worktree");
        }
        let restore_to = if len >= 2 {
            state.worktrees[len - 2].clone()
        } else {
            state.base.clone().unwrap_or_else(process_cwd)
        };
        if !restore_to.is_dir() {
            return Err(anyhow::anyhow!("directory no longer exists")).with_context(|| {
                format!(
                    "Failed to restore working directory to {}",
                    restore_to.display()
                )
            });
        }
        let left = state
            .worktrees
            .pop()
            .ok_or_else(|| anyhow::anyhow!("Not currently in a worktree"))?;
        Ok((restore_to, left))
    }

    /// Drop every entered worktree level (test helper / hard reset).
    pub fn reset_worktrees(&self) {
        self.write().worktrees.clear();
    }
}

tokio::task_local! {
    static CURRENT: WorkspaceRoot;
}

fn process_default() -> &'static WorkspaceRoot {
    static DEFAULT: OnceLock<WorkspaceRoot> = OnceLock::new();
    DEFAULT.get_or_init(WorkspaceRoot::follow_process_cwd)
}

/// The workspace root of the running tool call: the task-local installed by
/// [`scope`], else the process-default root.
pub fn current() -> WorkspaceRoot {
    CURRENT
        .try_with(Clone::clone)
        .unwrap_or_else(|_| process_default().clone())
}

/// [`WorkspaceRoot::path`] of [`current`].
pub fn current_path() -> PathBuf {
    current().path()
}

/// [`WorkspaceRoot::anchor_str`] of [`current`].
pub fn anchor(path: &str) -> String {
    current().anchor_str(path)
}

/// [`WorkspaceRoot::anchor_path`] of [`current`].
pub fn anchor_path(path: &Path) -> PathBuf {
    current().anchor_path(path)
}

/// Anchor the path-valued keys `keys` of a tool's JSON arguments to the
/// [`current`] root (see [`WorkspaceRoot::anchor_str`]). A string value is
/// anchored; an array is walked — string items are anchored, object items
/// are recursed into with the same keys (e.g. `file_multi_edit`'s
/// `edits[].path`). A no-op when the root follows the process cwd, so tool
/// inputs stay byte-identical when no worktree is entered.
pub fn anchor_json(mut args: serde_json::Value, keys: &[&str]) -> serde_json::Value {
    let root = current();
    if root.is_explicit() {
        anchor_json_in(&root, &mut args, keys);
    }
    args
}

fn anchor_json_in(root: &WorkspaceRoot, value: &mut serde_json::Value, keys: &[&str]) {
    use serde_json::Value;
    let Some(obj) = value.as_object_mut() else {
        return;
    };
    for key in keys {
        match obj.get_mut(*key) {
            Some(Value::String(s)) => *s = root.anchor_str(s),
            Some(Value::Array(items)) => {
                for item in items.iter_mut() {
                    match item {
                        Value::String(s) => *s = root.anchor_str(s),
                        Value::Object(_) => anchor_json_in(root, item, keys),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
}

/// Run `fut` with `root` installed as the task-local workspace root.
///
/// Returns [`tokio::task::futures::TaskLocalFuture`] directly rather than
/// wrapping it in an outer `async fn` generator, avoiding a duplicate copy of
/// `F` in unoptimized (`opt-level=0`) debug `poll()` frames.
pub fn scope<F: Future>(
    root: WorkspaceRoot,
    fut: F,
) -> tokio::task::futures::TaskLocalFuture<WorkspaceRoot, F> {
    CURRENT.scope(root, fut)
}

/// Synchronous counterpart of [`scope`].
pub fn sync_scope<R>(root: WorkspaceRoot, f: impl FnOnce() -> R) -> R {
    CURRENT.sync_scope(root, f)
}

/// `tokio::spawn` that carries the [`current`] root into the spawned task.
///
/// Tokio task-locals are scoped to one task and are not inherited by child
/// tasks. Generic background runners and supervisors must use this adapter
/// when the future can call tools or otherwise resolve workspace-relative
/// paths.
pub fn spawn<F>(future: F) -> tokio::task::JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    let root = current();
    tokio::spawn(scope(root, future))
}

/// `tokio::task::spawn_blocking` that carries the [`current`] root into the
/// blocking closure (task-locals do not cross the spawn on their own), so
/// path validation and anchoring inside it resolve against the caller's
/// workspace root rather than the process default.
pub fn spawn_blocking<F, R>(f: F) -> tokio::task::JoinHandle<R>
where
    F: FnOnce() -> R + Send + 'static,
    R: Send + 'static,
{
    let root = current();
    tokio::task::spawn_blocking(move || sync_scope(root, f))
}

/// Start a subprocess in the current workspace root.
pub trait CommandRootExt {
    /// Set the command's `current_dir` to the [`current`] root when it is
    /// explicit (no-op when the root follows the process cwd, which the child
    /// inherits anyway).
    fn in_workspace_root(&mut self) -> &mut Self {
        self.in_root(&current())
    }

    /// Set the command's `current_dir` to `root` when it is explicit.
    fn in_root(&mut self, root: &WorkspaceRoot) -> &mut Self;
}

impl CommandRootExt for std::process::Command {
    fn in_root(&mut self, root: &WorkspaceRoot) -> &mut Self {
        if let Some(dir) = root.command_dir() {
            self.current_dir(dir);
        }
        self
    }
}

impl CommandRootExt for tokio::process::Command {
    fn in_root(&mut self, root: &WorkspaceRoot) -> &mut Self {
        if let Some(dir) = root.command_dir() {
            self.current_dir(dir);
        }
        self
    }
}

#[cfg(test)]
#[path = "../../tests/unit/tools/workspace_root/workspace_root_test.rs"]
mod tests;

#[cfg(test)]
mod cmd_exe_workdir_tests {
    use super::*;

    #[test]
    fn validate_windows_cmd_exe_workdir_accepts_short_drive_and_strips_verbatim_prefix() {
        assert_eq!(
            validate_windows_cmd_exe_workdir_str(r"C:\repo"),
            Ok(r"C:\repo".to_string())
        );
        assert_eq!(
            validate_windows_cmd_exe_workdir_str(r"d:/workspace/project"),
            Ok(r"d:/workspace/project".to_string())
        );
        assert_eq!(
            validate_windows_cmd_exe_workdir_str(r"\\?\C:\repo"),
            Ok(r"C:\repo".to_string())
        );

        // Exact 247-char boundary (`< 248` UTF-16 WCHARs) succeeds both raw and `\\?\`-prefixed.
        let exact_247 = format!(r"C:\{}", "a".repeat(244));
        assert_eq!(exact_247.encode_utf16().count(), 247);
        assert_eq!(
            validate_windows_cmd_exe_workdir_str(&exact_247),
            Ok(exact_247.clone())
        );
        let verbatim_247 = format!(r"\\?\{exact_247}");
        assert_eq!(
            validate_windows_cmd_exe_workdir_str(&verbatim_247),
            Ok(exact_247)
        );
    }

    #[test]
    fn validate_windows_cmd_exe_workdir_rejects_unc_and_unshortenable_long_paths_fail_closed() {
        let exact_248 = format!(r"C:\{}", "a".repeat(245));
        assert_eq!(exact_248.encode_utf16().count(), 248);
        let verbatim_248 = format!(r"\\?\{exact_248}");
        let over_300 = format!(r"C:\{}", "b".repeat(300));
        let verbatim_over_300 = format!(r"\\?\C:\{}", "b".repeat(300));

        for rejected in [
            exact_248.as_str(),
            verbatim_248.as_str(),
            over_300.as_str(),
            verbatim_over_300.as_str(),
            r"\\server\share\repo",
            r"\\?\UNC\server\share\repo",
            "//server/share/repo",
            "//?/UNC/server/share/repo",
            r"\\.\Volume{01234567-89ab-cdef-0123-456789abcdef}\repo",
            "",
            "   ",
            ".",
            r"\relative\on\current\drive",
        ] {
            let err = validate_windows_cmd_exe_workdir_str(rejected).expect_err(&format!(
                "cmd.exe workdir `{rejected}` must fail closed instead of falling back to C:\\Windows"
            ));
            assert!(
                err.contains("Refusing to launch cmd.exe with UNC or >=248-char working directory")
                    && err.contains("silently falls back to C:\\Windows"),
                "unexpected error message for `{rejected}`: {err}"
            );
        }
    }

    #[test]
    fn validate_windows_cmd_exe_workdir_uses_valid_8dot3_short_path_and_rejects_bad_short_results()
    {
        let long_raw = format!(r"C:\{}", "longsegment".repeat(25));
        let long_verbatim = format!(r"\\?\{long_raw}");

        // 1. Valid 8.3 short path (`\\?\C:\LONGSE~1\...` or `C:\LONGSE~1\...`) is accepted and stripped.
        let mut seen_query = String::new();
        let shortened = validate_windows_cmd_exe_workdir_with_shortener(&long_raw, |q| {
            seen_query = q.to_string();
            Some(r"\\?\C:\LONGSE~1\REPO".to_string())
        })
        .expect("8.3 short path < 248 chars must be accepted");
        assert!(
            seen_query.starts_with(r"\\?\C:\"),
            "shortener must query via extended-length prefix: {seen_query}"
        );
        assert_eq!(shortened, r"C:\LONGSE~1\REPO");

        let shortened_from_verbatim =
            validate_windows_cmd_exe_workdir_with_shortener(&long_verbatim, |_| {
                Some(r"C:\LONGSE~1\REPO".to_string())
            })
            .expect("8.3 short path from verbatim long input must be accepted");
        assert_eq!(shortened_from_verbatim, r"C:\LONGSE~1\REPO");

        // 2. If NTFS 8.3 short names are disabled on the volume (shortener returns >= 248 path), still fails closed.
        let still_long = format!(r"C:\{}", "s".repeat(248));
        let err = validate_windows_cmd_exe_workdir_with_shortener(&long_raw, |_| {
            Some(still_long.clone())
        })
        .expect_err("unshortened >=248 return from GetShortPathNameW must fail closed");
        assert!(err.contains("silently falls back to C:\\Windows"));

        // 3. If shortener ever returned a UNC path, still fails closed.
        let unc_err = validate_windows_cmd_exe_workdir_with_shortener(&long_raw, |_| {
            Some(r"\\server\share\SHORT~1".to_string())
        })
        .expect_err("UNC return from shortener must fail closed");
        assert!(unc_err.contains("silently falls back to C:\\Windows"));

        // 4. True UNC input never attempts local-drive shortening and always fails closed.
        let mut shortener_called = false;
        let unc_input_err =
            validate_windows_cmd_exe_workdir_with_shortener(r"\\?\UNC\server\share\repo", |_| {
                shortener_called = true;
                Some(r"C:\FAKE~1".to_string())
            })
            .expect_err("UNC input must fail closed without local drive shortening");
        assert!(!shortener_called);
        assert!(unc_input_err.contains("silently falls back to C:\\Windows"));
    }

    #[test]
    fn is_windows_cmd_exe_shell_matches_cmd_variants_only() {
        for yes in [
            "cmd",
            "CMD",
            "cmd.exe",
            "CMD.EXE",
            r"C:\Windows\System32\cmd.exe",
            r#""C:\Windows\System32\cmd.exe""#,
            "/c/Windows/System32/cmd",
        ] {
            assert!(is_windows_cmd_exe_shell(yes), "expected true for {yes}");
        }
        for no in [
            "powershell",
            "powershell.exe",
            "pwsh",
            "pwsh.exe",
            "/bin/sh",
            "/bin/bash",
            "cmdlet",
        ] {
            assert!(!is_windows_cmd_exe_shell(no), "expected false for {no}");
        }
    }
}
