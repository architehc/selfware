use super::line_numbers::{
    is_numbered_text, number_lines, strip_numbered, strip_present_prefixes, LINE_NUMBERS_KEY,
};
use super::Tool;
use crate::config::SafetyConfig;
use crate::errors::ToolError;
use crate::safety::path_validator::PathValidator;
use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, RwLock};
#[cfg(any(not(unix), test))]
use tempfile::NamedTempFile;

/// Global safety configuration set at startup from the user-loaded config.
///
/// `validate_tool_path` no longer reads this directly — `resolve_safety_config()`
/// does. The global exists only as the last-resort fallback when a tool lacks
/// a per-instance config. New tools should always use `with_safety_config()`.
pub(super) static SAFETY_CONFIG: OnceLock<RwLock<SafetyConfig>> = OnceLock::new();

#[cfg(test)]
thread_local! {
    static TEST_THREAD_SAFETY_CONFIG: std::cell::RefCell<Option<SafetyConfig>> =
        const { std::cell::RefCell::new(None) };
}

/// Register the runtime-loaded safety configuration for tool path validation.
///
/// This should be called once during agent initialization (before any file tools
/// execute) so that `validate_tool_path` honours user settings.
///
/// DEPRECATED: For multi-agent scenarios where each agent needs a different
/// safety config, use the per-instance `with_safety_config()` constructor on
/// each tool struct instead. This global initializer will be removed once all
/// call sites are migrated to per-instance configs.
pub fn init_safety_config(config: &SafetyConfig) {
    #[cfg(test)]
    {
        TEST_THREAD_SAFETY_CONFIG.with(|slot| {
            *slot.borrow_mut() = Some(config.clone());
        });
    }
    #[cfg(not(test))]
    {
        let lock = SAFETY_CONFIG.get_or_init(|| RwLock::new(config.clone()));
        if let Ok(mut guard) = lock.write() {
            *guard = config.clone();
        }
    }
}

/// Reset the process-global safety config to the default for tests.
///
/// This prevents tests that run after agent-initialization tests from
/// inheriting a permissive config left behind in `SAFETY_CONFIG`.
#[cfg(test)]
pub(crate) fn reset_safety_config_for_tests() {
    TEST_THREAD_SAFETY_CONFIG.with(|slot| {
        *slot.borrow_mut() = None;
    });
    let lock = SAFETY_CONFIG.get_or_init(|| RwLock::new(SafetyConfig::default()));
    if let Ok(mut guard) = lock.write() {
        *guard = SafetyConfig::default();
    }
}

/// Maximum file size for reads (50 MB) to prevent OOM from accidentally reading huge files.
pub(crate) const MAX_READ_SIZE: u64 = 50 * 1024 * 1024;
/// Maximum file size (10 MB) the content-scanning tools load whole through
/// [`read_to_string_capped`]: symbol_search, code_metrics, the built-in
/// grep_search walker, code_map, code_introspect/code_query/code_plan,
/// localize_issue, knowledge_auto_extract, the lsp_* tools and the
/// context_* loaders. They run without confirmation and most of them walk
/// the whole tree, so one oversized committed source file must not cost the
/// run its memory (`file_read` is bounded by `MAX_READ_SIZE`; this is
/// ripgrep's `--max-filesize 10M` on the grep_search rg path, lower because
/// these tools also tokenize or split what they read).
pub(crate) const MAX_SOURCE_READ_SIZE: u64 = 10 * 1024 * 1024;
/// Maximum file size for writes (10 MB) to prevent accidentally writing huge files.
const MAX_WRITE_SIZE: usize = 10 * 1024 * 1024;

// ---------------------------------------------------------------------------
// File snapshot tracking for stale-guard protection
// ---------------------------------------------------------------------------

/// Snapshot of a file at the time it was last read by `file_read`.
#[derive(Debug, Clone)]
struct FileSnapshot {
    content_hash: u64,
    last_modified: u64,
}

static FILE_SNAPSHOTS: OnceLock<Mutex<HashMap<String, FileSnapshot>>> = OnceLock::new();

fn get_snapshots() -> &'static Mutex<HashMap<String, FileSnapshot>> {
    FILE_SNAPSHOTS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Normalize a path string into a canonical `FILE_SNAPSHOTS` key.
///
/// Relative paths are anchored against the active workspace root first so
/// `"src/lib.rs"` (e.g. from `patch_apply`) and `"/abs/workspace/src/lib.rs"`
/// (after `anchor_json` in `file_read` / `file_edit`) always map to the same
/// entry, even on platforms where tempdirs resolve through symlinks (`/var` ->
/// `/private/var`) or when clearing a snapshot after file deletion.
fn snapshot_key(path: &str) -> String {
    let resolved = super::workspace_root::current().resolve(Path::new(path));
    if let Ok(canon) = std::fs::canonicalize(&resolved) {
        return canon.to_string_lossy().into_owned();
    }
    if let (Some(parent), Some(name)) = (resolved.parent(), resolved.file_name()) {
        if let Ok(canon_parent) = std::fs::canonicalize(parent) {
            return canon_parent.join(name).to_string_lossy().into_owned();
        }
    }
    resolved.to_string_lossy().into_owned()
}

/// Record a snapshot of a file after reading it.
pub(crate) fn record_file_snapshot(path: &str, content: &str) {
    let key = snapshot_key(path);
    let last_modified = std::fs::metadata(&key)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let mut hasher = DefaultHasher::new();
    content.hash(&mut hasher);
    let content_hash = hasher.finish();

    if let Ok(mut guard) = get_snapshots().lock() {
        guard.insert(
            key,
            FileSnapshot {
                content_hash,
                last_modified,
            },
        );
    }
}

/// Remove a file snapshot (e.g. after deletion).
pub(crate) fn clear_file_snapshot(path: &str) {
    let key = snapshot_key(path);
    if let Ok(mut guard) = get_snapshots().lock() {
        guard.remove(&key);
        if key != path {
            guard.remove(path);
        }
    }
}

/// Check whether a file on disk has changed since the last recorded snapshot.
/// Returns `Some(true)` if stale, `Some(false)` if unchanged, `None` if no snapshot exists.
pub(crate) fn is_file_stale(path: &str) -> Option<bool> {
    let key = snapshot_key(path);
    let guard = get_snapshots().lock().ok()?;
    let snapshot = guard.get(&key).or_else(|| guard.get(path))?;

    let metadata = std::fs::metadata(&key)
        .or_else(|_| std::fs::metadata(path))
        .ok()?;
    if !metadata.is_file() || metadata.len() > MAX_READ_SIZE {
        // A FIFO/device swapped in after the read, or a file grown past the
        // read cap, must not be loaded into memory below.
        return Some(true);
    }
    let current_mtime = metadata
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())?;

    if snapshot.last_modified != current_mtime {
        return Some(true);
    }

    // Secondary hash check for same-mtime modifications
    let current_text = read_to_string_capped(Path::new(&key), MAX_READ_SIZE)
        .or_else(|_| read_to_string_capped(Path::new(path), MAX_READ_SIZE))
        .ok()?;
    let mut hasher = DefaultHasher::new();
    current_text.hash(&mut hasher);
    let current_hash = hasher.finish();

    Some(snapshot.content_hash != current_hash)
}

/// The validator file tools use: the tool's resolved config anchored at the
/// calling agent's workspace root (the same anchor `validate_tool_path` uses),
/// NOT the process cwd — entering a git worktree moves only the agent's root.
fn tool_path_validator(config: &SafetyConfig) -> PathValidator {
    PathValidator::new(config, canonical_workspace_root())
}

/// The agent's workspace root with symlinks resolved. The descriptor checks
/// compare the OPENED file's real path (e.g. `/private/var/...` on macOS)
/// against policy, so the root they anchor `./**`-style allow-lists at must be
/// real too — an unresolved `/var/...` root (what a worktree path or a
/// `tempdir()` returns on macOS) would refuse every file under it. The process
/// cwd used to be canonical already; an explicit root is not, so resolve it.
fn canonical_workspace_root() -> std::path::PathBuf {
    let root = super::workspace_root::current_path();
    std::fs::canonicalize(&root).unwrap_or(root)
}

/// Open `path` as a regular file whose DESCRIPTOR passed path policy
/// (see [`PathValidator::open_regular_file`]). All reads must go through the
/// returned handle — re-opening by path would reintroduce the
/// validate-then-reopen race. FIFOs, sockets, devices and directories are
/// refused without blocking.
pub(crate) fn open_checked_regular(path: &str, config: &SafetyConfig) -> Result<std::fs::File> {
    open_checked_regular_with_path(path, config).map(|validated| validated.file)
}

/// Open a policy-checked regular file and retain the real path proven from the
/// descriptor. Discovery callers use this to enforce an additional corpus
/// boundary without resolving or reopening the caller-controlled path.
pub(crate) fn open_checked_regular_with_path(
    path: &str,
    config: &SafetyConfig,
) -> Result<crate::safety::path_validator::ValidatedFile> {
    tool_path_validator(config)
        .open_regular_file(path)
        .map_err(|e| anyhow::anyhow!(e))
}

/// Read all bytes from an already-checked handle, refusing anything larger
/// than `limit` (checked against the descriptor's own size and bounded while
/// reading so a file growing mid-read cannot exceed `limit`).
fn read_checked_handle(mut file: std::fs::File, limit: Option<u64>) -> Result<(String, Vec<u8>)> {
    use std::io::Read;
    let mut bytes = Vec::new();
    if let Some(limit) = limit {
        let size = file.metadata()?.len();
        if size > limit {
            return Err(ToolError::FileTooLarge { size, limit }.into());
        }
        file.take(limit.saturating_add(1)).read_to_end(&mut bytes)?;
        let read_size = bytes.len() as u64;
        if read_size > limit {
            return Err(ToolError::FileTooLarge {
                size: read_size,
                limit,
            }
            .into());
        }
    } else {
        file.read_to_end(&mut bytes)?;
    }
    let text = String::from_utf8_lossy(&bytes).into_owned();
    Ok((text, bytes))
}

/// Validate that an already-opened handle refers to a regular file with a
/// single filesystem link (`nlink == 1` on Unix; non-reparse `nNumberOfLinks == 1`
/// on Windows).
fn validate_single_link_regular_handle(file: &std::fs::File) -> Result<std::fs::Metadata> {
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "refusing to read non-regular file",
        )
        .into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "refusing to read regular file with multiple hard links (nlink={})",
                    meta.nlink()
                ),
            )
            .into());
        }
        Ok(meta)
    }
    #[cfg(windows)]
    {
        use std::mem::MaybeUninit;
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Foundation::HANDLE;
        use windows_sys::Win32::Storage::FileSystem::{
            GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT,
        };

        let mut info = MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::uninit();
        let ok = unsafe {
            GetFileInformationByHandle(file.as_raw_handle() as HANDLE, info.as_mut_ptr())
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let info = unsafe { info.assume_init() };
        if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 || info.nNumberOfLinks != 1 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "refusing to read reparse point or multiply-linked file",
            )
            .into());
        }
        Ok(meta)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = meta;
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "cannot verify symlink or hard-link properties on this platform",
        )
        .into())
    }
}

/// Normalize `.` and `..` components purely lexically without touching the
/// filesystem (so intermediate symlinks are NOT collapsed before comparing
/// against the opened descriptor's kernel path).
#[cfg(any(unix, windows))]
fn normalize_lexical_path(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Prefix(p) => out.push(p.as_os_str()),
            Component::RootDir => out.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                }
            }
            Component::Normal(c) => out.push(c),
        }
    }
    out
}

/// Map macOS top-level root symlinks (`/var` -> `/private/var`,
/// `/tmp` -> `/private/tmp`, `/etc` -> `/private/etc`) without touching the
/// filesystem.
#[cfg(any(unix, windows))]
fn macos_private_root_alias(path: &Path) -> Option<PathBuf> {
    for (alias, real) in [
        ("/var", "/private/var"),
        ("/tmp", "/private/tmp"),
        ("/etc", "/private/etc"),
    ] {
        if let Ok(rel) = path.strip_prefix(alias) {
            return Some(if rel.as_os_str().is_empty() {
                PathBuf::from(real)
            } else {
                Path::new(real).join(rel)
            });
        }
    }
    None
}

/// Resolve the real path of an ALREADY-OPENED file handle strictly from the OS
/// descriptor/handle itself (never falling back to `path.canonicalize()`).
#[cfg(any(unix, windows))]
fn descriptor_real_path(file: &std::fs::File) -> std::io::Result<PathBuf> {
    #[cfg(unix)]
    {
        use std::os::unix::io::AsRawFd;
        let raw_fd = file.as_raw_fd();
        let proc_fd = format!("/proc/self/fd/{raw_fd}");
        if let Ok(resolved) = std::fs::read_link(&proc_fd) {
            return Ok(resolved);
        }

        #[cfg(target_os = "macos")]
        {
            let mut buf = vec![0u8; libc::PATH_MAX as usize];
            // SAFETY: `F_GETPATH` writes at most `MAXPATHLEN` (`PATH_MAX`) bytes
            // into `buf`, and `raw_fd` is live for the borrow of `file`.
            let ret = unsafe { libc::fcntl(raw_fd, libc::F_GETPATH, buf.as_mut_ptr()) };
            if ret != -1 {
                let len = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
                buf.truncate(len);
                use std::os::unix::ffi::OsStringExt;
                return Ok(PathBuf::from(std::ffi::OsString::from_vec(buf)));
            }
            Err(std::io::Error::last_os_error())
        }

        #[cfg(not(target_os = "macos"))]
        {
            Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "failed to resolve opened file descriptor via /proc/self/fd",
            ))
        }
    }
    #[cfg(windows)]
    {
        crate::safety::path_validator::fd_real_path(file, Path::new(""))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = file;
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "cannot resolve file descriptor path on this platform",
        ))
    }
}

#[cfg(windows)]
fn strip_windows_verbatim_prefix(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{unc}"))
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}

/// Verify on the opened descriptor that no intermediate directory along `path`
/// was swapped for (or traversed through) a symlink and that the resolved
/// descriptor did not jump into private discovery state.
#[cfg(any(unix, windows))]
fn verify_opened_descriptor_matches_path(path: &Path, file: &std::fs::File) -> Result<()> {
    let real_path = descriptor_real_path(file)?;
    let raw_abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    let lex_abs = normalize_lexical_path(&raw_abs);
    let lex_sys = macos_private_root_alias(&lex_abs);

    if crate::safety::source_context::path_contains_private_discovery_state(&real_path)
        && !crate::safety::source_context::path_contains_private_discovery_state(&lex_abs)
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "refusing to read {}: descriptor resolved into private discovery state ({})",
                path.display(),
                real_path.display()
            ),
        )
        .into());
    }

    // 1. Inside `workspace_root`: canonicalize the workspace root anchor once
    //    (handling macOS `/var -> /private/var`, Windows `\\?\` / 8.3 names, or
    //    an explicitly symlinked workspace root) and require zero symlink hops
    //    along the workspace-relative tail.
    let ws_cur = super::workspace_root::current_path();
    let ws_abs = if ws_cur.is_absolute() {
        ws_cur
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(&ws_cur))
            .unwrap_or(ws_cur)
    };
    let ws_lex = normalize_lexical_path(&ws_abs);
    let ws_sys = ws_lex
        .is_absolute()
        .then(|| macos_private_root_alias(&ws_lex))
        .flatten();
    let ws_canon = ws_lex
        .is_absolute()
        .then(|| std::fs::canonicalize(&ws_lex).ok())
        .flatten();

    let rel_in_ws = if ws_lex.is_absolute() {
        lex_abs
            .strip_prefix(&ws_lex)
            .ok()
            .or_else(|| {
                lex_sys
                    .as_deref()
                    .zip(ws_sys.as_deref())
                    .and_then(|(ls, ws)| ls.strip_prefix(ws).ok())
            })
            .or_else(|| {
                ws_canon
                    .as_deref()
                    .and_then(|wc| lex_abs.strip_prefix(wc).ok())
            })
            .or_else(|| {
                ws_canon
                    .as_deref()
                    .zip(lex_sys.as_deref())
                    .and_then(|(wc, ls)| ls.strip_prefix(wc).ok())
            })
    } else {
        None
    };

    let exact_descriptor_match = {
        let matched = real_path == lex_abs || lex_sys.as_deref() == Some(real_path.as_path());
        #[cfg(windows)]
        let matched = matched || strip_windows_verbatim_prefix(&real_path) == lex_abs;
        matched
    };

    if let Some(rel) = rel_in_ws {
        if let Some(canon_ws) = ws_canon {
            let expected = canon_ws.join(rel);
            if real_path != expected {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!(
                        "refusing to read {}: intermediate symlink or directory swap detected (expected {}, opened {})",
                        path.display(),
                        expected.display(),
                        real_path.display()
                    ),
                )
                .into());
            }
            return Ok(());
        }
        if exact_descriptor_match {
            return Ok(());
        }
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "cannot canonicalize workspace root for descriptor verification",
        )
        .into());
    }

    // 2. Outside `workspace_root`: fast exact match against lexical path (or
    //    macOS `/private/{var,tmp,etc}` root alias / Windows verbatim prefix).
    if exact_descriptor_match {
        return Ok(());
    }

    // 3. Fallback for OS-managed roots that may carry platform aliases (such as
    //    Windows 8.3 `RUNNER~1` in `TEMP` or an admin-symlinked `HOME`/`TMPDIR`):
    //    require zero symlink hops below the deepest matching OS root anchor.
    let os_anchors = [
        Some(std::env::temp_dir()),
        dirs::data_local_dir(),
        dirs::config_dir(),
        dirs::home_dir(),
    ];
    let mut best_match: Option<(usize, PathBuf, PathBuf)> = None;
    for anchor in os_anchors.into_iter().flatten() {
        let anchor_lex = normalize_lexical_path(&anchor);
        if !anchor_lex.is_absolute() {
            continue;
        }
        let anchor_sys = macos_private_root_alias(&anchor_lex);
        let rel_opt = lex_abs.strip_prefix(&anchor_lex).ok().or_else(|| {
            lex_sys
                .as_deref()
                .zip(anchor_sys.as_deref())
                .and_then(|(ls, asys)| ls.strip_prefix(asys).ok())
        });
        if let Some(rel) = rel_opt.filter(|r| !r.as_os_str().is_empty()) {
            let depth = anchor_lex.components().count();
            if best_match.as_ref().is_none_or(|(d, _, _)| depth > *d) {
                best_match = Some((depth, anchor_lex, rel.to_path_buf()));
            }
        }
    }
    if let Some((_, anchor_lex, rel)) = best_match {
        let canon_anchor = std::fs::canonicalize(&anchor_lex)?;
        let expected = canon_anchor.join(rel);
        if real_path == expected {
            return Ok(());
        }
    }

    Err(std::io::Error::new(
        std::io::ErrorKind::InvalidInput,
        format!(
            "refusing to read {}: intermediate symlink or directory swap detected (opened {})",
            path.display(),
            real_path.display()
        ),
    )
    .into())
}

/// Open `path` directly without following a final symlink or Windows reparse
/// point, and require a regular single-link file (`nlink == 1`) whose opened
/// descriptor resolves without intermediate directory symlink hops.
pub(crate) fn open_regular_single_link_nofollow(path: &Path) -> Result<std::fs::File> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
            .open(path)?;
        validate_single_link_regular_handle(&file)?;
        verify_opened_descriptor_matches_path(path, &file)?;
        {
            use std::os::unix::io::AsRawFd;
            // Regular file confirmed: restore blocking mode before reading.
            // SAFETY: plain fcntl flag get/set on a live descriptor.
            unsafe {
                let fd = file.as_raw_fd();
                let flags = libc::fcntl(fd, libc::F_GETFL);
                if flags != -1 {
                    libc::fcntl(fd, libc::F_SETFL, flags & !libc::O_NONBLOCK);
                }
            }
        }
        Ok(file)
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;

        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        validate_single_link_regular_handle(&file)?;
        verify_opened_descriptor_matches_path(path, &file)?;
        Ok(file)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = path;
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "cannot open file without following symlinks on this platform",
        )
        .into())
    }
}

/// Read an already-opened file handle into a `Vec<u8>`, refusing a file larger
/// than `limit` (checked on the descriptor's size and bounded while reading)
/// or a reparse-point / multiply-linked file (`nlink != 1`).
pub(crate) fn read_handle_to_bytes_capped(mut file: std::fs::File, limit: u64) -> Result<Vec<u8>> {
    use std::io::Read;
    let meta = validate_single_link_regular_handle(&file)?;
    let size = meta.len();
    if size > limit {
        return Err(ToolError::FileTooLarge { size, limit }.into());
    }
    let mut bytes = Vec::with_capacity(size as usize);
    (&mut file)
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)?;
    let read_size = bytes.len() as u64;
    if read_size > limit {
        return Err(ToolError::FileTooLarge {
            size: read_size,
            limit,
        }
        .into());
    }
    Ok(bytes)
}

/// Open `path` without following symlinks/reparse points and read raw bytes up
/// to `limit`, refusing non-regular or multiply-linked (`nlink != 1`) files.
pub(crate) fn read_regular_single_link_bytes_capped(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let file = open_regular_single_link_nofollow(path)?;
    read_handle_to_bytes_capped(file, limit)
}

/// Read an already-opened file handle into a `String`, refusing a file larger
/// than `limit` (checked on the descriptor's size and bounded while reading)
/// or a multiply-linked regular file (`nlink != 1`).
pub(crate) fn read_handle_to_string_capped(file: std::fs::File, limit: u64) -> Result<String> {
    use std::io::Read;
    let meta = validate_single_link_regular_handle(&file)?;
    let size = meta.len();
    if size > limit {
        return Err(ToolError::FileTooLarge { size, limit }.into());
    }
    let mut text = String::new();
    file.take(limit.saturating_add(1))
        .read_to_string(&mut text)?;
    let read_size = text.len() as u64;
    if read_size > limit {
        return Err(ToolError::FileTooLarge {
            size: read_size,
            limit,
        }
        .into());
    }
    Ok(text)
}

/// `std::fs::read_to_string` with the bound `file_read` applies: refuse a
/// file larger than `limit` (checked on the opened descriptor's size, then
/// enforced again while reading so a file growing under the read is cut
/// off rather than loaded whole) and refuse symlinks/reparse points and
/// hard-linked files (`nlink != 1`) directly on the non-following open.
/// For the tools that read source content whole after their own path check;
/// see [`MAX_SOURCE_READ_SIZE`].
pub(crate) fn read_to_string_capped(path: &Path, limit: u64) -> Result<String> {
    let file = open_regular_single_link_nofollow(path)?;
    read_handle_to_string_capped(file, limit)
}

/// Async counterpart of [`read_to_string_capped`] for the tools that read
/// on the runtime (`tokio::fs::read_to_string` call sites).
pub(crate) async fn read_to_string_capped_async(path: &Path, limit: u64) -> Result<String> {
    let path = path.to_path_buf();
    crate::tools::workspace_root::spawn_blocking(move || read_to_string_capped(&path, limit))
        .await?
}

/// Descriptor-checked file read: validate, open once, re-validate the
/// descriptor's real path, and read from that same descriptor.
pub(crate) async fn read_file_checked(
    path: &str,
    config: &SafetyConfig,
    limit: Option<u64>,
) -> Result<(String, Vec<u8>)> {
    let path = path.to_string();
    let config = config.clone();
    crate::tools::workspace_root::spawn_blocking(move || {
        let file = open_checked_regular(&path, &config)?;
        read_checked_handle(file, limit)
    })
    .await?
}

/// Detect the line ending style of existing content.
pub(crate) fn detect_line_ending(text: &str) -> &'static str {
    if text.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    }
}

/// Normalize content to use the given line ending style.
pub(crate) fn preserve_line_endings(content: &str, line_ending: &str) -> String {
    let normalized = content.replace("\r\n", "\n");
    if line_ending == "\r\n" {
        normalized.replace('\n', "\r\n")
    } else {
        normalized
    }
}

/// Read file contents. Supports optional per-instance safety configuration
/// for multi-agent scenarios via [`FileRead::with_safety_config`].
#[derive(Default)]
pub struct FileRead {
    /// Per-instance safety config. When `Some`, overrides the global `SAFETY_CONFIG`.
    /// When `None`, falls back to the global or default config (backward compatible).
    pub safety_config: Option<SafetyConfig>,
}

/// Write or overwrite entire file. Supports optional per-instance safety configuration
/// for multi-agent scenarios via [`FileWrite::with_safety_config`].
#[derive(Default)]
pub struct FileWrite {
    /// Per-instance safety config. When `Some`, overrides the global `SAFETY_CONFIG`.
    pub safety_config: Option<SafetyConfig>,
}

/// Apply surgical edit to file. Supports optional per-instance safety configuration
/// for multi-agent scenarios via [`FileEdit::with_safety_config`].
#[derive(Default)]
pub struct FileEdit {
    /// Per-instance safety config. When `Some`, overrides the global `SAFETY_CONFIG`.
    pub safety_config: Option<SafetyConfig>,
}

/// Delete a file. Supports optional per-instance safety configuration
/// for multi-agent scenarios via [`FileDelete::with_safety_config`].
#[derive(Default)]
pub struct FileDelete {
    /// Per-instance safety config. When `Some`, overrides the global `SAFETY_CONFIG`.
    pub safety_config: Option<SafetyConfig>,
}

/// Apply multiple surgical edits atomically. Supports optional per-instance
/// safety configuration via [`FileMultiEdit::with_safety_config`].
#[derive(Default)]
pub struct FileMultiEdit {
    /// Per-instance safety config. When `Some`, overrides the global `SAFETY_CONFIG`.
    pub safety_config: Option<SafetyConfig>,
}

/// List directory structure. Supports optional per-instance safety configuration
/// for multi-agent scenarios via [`DirectoryTree::with_safety_config`].
#[derive(Default)]
pub struct DirectoryTree {
    /// Per-instance safety config. When `Some`, overrides the global `SAFETY_CONFIG`.
    pub safety_config: Option<SafetyConfig>,
}

// ---------------------------------------------------------------------------
// Constructors for dependency-injected safety configuration.
//
// Each file tool can be created with either:
// - `Tool::new()` / `Tool::default()` -- no per-instance config; uses the global or default
// - `Tool::with_safety_config(config)` -- uses the given config, ignoring the global
// ---------------------------------------------------------------------------

impl FileRead {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn with_safety_config(config: SafetyConfig) -> Self {
        Self {
            safety_config: Some(config),
        }
    }
}

impl FileWrite {
    pub fn new() -> Self {
        Self {
            safety_config: None,
        }
    }
    pub fn with_safety_config(config: SafetyConfig) -> Self {
        Self {
            safety_config: Some(config),
        }
    }
}

impl FileEdit {
    pub fn new() -> Self {
        Self {
            safety_config: None,
        }
    }
    pub fn with_safety_config(config: SafetyConfig) -> Self {
        Self {
            safety_config: Some(config),
        }
    }
}

impl FileDelete {
    pub fn new() -> Self {
        Self {
            safety_config: None,
        }
    }
    pub fn with_safety_config(config: SafetyConfig) -> Self {
        Self {
            safety_config: Some(config),
        }
    }
}

impl FileMultiEdit {
    pub fn new() -> Self {
        Self {
            safety_config: None,
        }
    }
    pub fn with_safety_config(config: SafetyConfig) -> Self {
        Self {
            safety_config: Some(config),
        }
    }
}

impl DirectoryTree {
    pub fn new() -> Self {
        Self {
            safety_config: None,
        }
    }
    pub fn with_safety_config(config: SafetyConfig) -> Self {
        Self {
            safety_config: Some(config),
        }
    }
}

#[async_trait]
impl Tool for FileRead {
    fn name(&self) -> &str {
        "file_read"
    }

    fn description(&self) -> &str {
        "Read file contents. Use for examining code, configs, or any text file. Ranged reads \
         return numbered lines (N<TAB>code; the number is metadata, not file content). When you \
         cite path:line, take the number from a ranged read, or pass line_numbers: true. \
         Whole-file reads return raw content by default. Never copy the N<TAB> prefix into \
         file_edit / file_write text."
    }

    fn schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Absolute or relative path to the file"
                },
                "line_range": {
                    "type": "array",
                    "items": {"type": "integer"},
                    "minItems": 2,
                    "maxItems": 2,
                    "description": "Optional [start, end] line range (1-indexed, inclusive)"
                },
                "line_numbers": {
                    "type": "boolean",
                    "description": "Prefix each line with its absolute line number and a tab. Default: true when line_range is given, false for a whole-file read."
                }
            },
            "required": ["path"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        #[derive(Deserialize)]
        struct Args {
            /// `path` is the canonical field; aliases absorb the variations
            /// models commonly emit for file paths.
            #[serde(alias = "file_path", alias = "file", alias = "filepath")]
            path: String,
            line_range: Option<(usize, usize)>,
            /// Line-number prefixes on `content`. Default: on for a
            /// `line_range` read, off for a whole-file read (measured cost
            /// of numbering whole files: +22-32% tokens). An explicit value
            /// always wins. See `crate::tools::line_numbers`.
            line_numbers: Option<bool>,
        }

        // Relative paths resolve against the agent's workspace root.
        let args = crate::tools::workspace_root::anchor_json(
            args,
            &["path", "file_path", "file", "filepath"],
        );
        let args: Args = serde_json::from_value(args)?;
        let numbered = args.line_numbers.unwrap_or(args.line_range.is_some());
        let safety = resolve_safety_config(self.safety_config.as_ref());
        validate_tool_path(&args.path, &safety)?;

        // A line_range lets us stream ONLY the requested slice, so a large file
        // can be sliced without loading it whole or tripping the size limit.
        if let Some((start, end)) = args.line_range {
            let file = {
                let p = args.path.clone();
                let cfg = safety.clone();
                crate::tools::workspace_root::spawn_blocking(move || open_checked_regular(&p, &cfg))
                    .await??
            };
            let (selected, lines_scanned, lossy, reached_eof, raw_full_bytes) =
                read_line_slice(file, start, end).await?;
            // Counted on the lines, not on their joined text: a slice ending
            // on a blank line joins to "…\n", which `str::lines` counts one
            // short — the review ledger then saw a one-line hole and a final
            // blank line could never be read (review 2026-09-27).
            let lines_returned = selected.len();
            let has_more = !reached_eof;
            let was_truncated =
                has_more || (lines_scanned > 0 && (start > 1 || lines_returned < lines_scanned));
            if !has_more && !was_truncated {
                if let Some(raw) = raw_full_bytes {
                    let full_content = String::from_utf8_lossy(&raw);
                    record_file_snapshot(&args.path, &full_content);
                }
            }
            // Absolute numbering: the first returned line is `start` (the
            // slice begins there; an empty slice has nothing to number).
            // Every returned line is numbered, a trailing blank one included.
            let selected_content = if numbered {
                crate::tools::line_numbers::number_line_list(&selected, start.max(1))
            } else {
                selected.join("\n")
            };
            if reached_eof {
                // The scan consumed the whole file, so lines_scanned is the
                // true total line count — safe to report honestly.
                return Ok(serde_json::json!({
                    "content": selected_content,
                    LINE_NUMBERS_KEY: numbered,
                    "lines_returned": lines_returned,
                    "total_lines": lines_scanned,
                    "truncated": was_truncated,
                    "encoding": if lossy { "utf-8-lossy" } else { "utf-8" },
                    "valid_utf8": !lossy
                }));
            } else {
                // The slice ended before EOF — we do NOT know the true total.
                // Report has_more instead of a misleading total_lines.
                return Ok(serde_json::json!({
                    "content": selected_content,
                    LINE_NUMBERS_KEY: numbered,
                    "lines_returned": lines_returned,
                    "total_lines": null,
                    "has_more": true,
                    "truncated": true,
                    "encoding": if lossy { "utf-8-lossy" } else { "utf-8" },
                    "valid_utf8": !lossy
                }));
            }
        }

        // Whole-file read: guard against OOM on huge files (checked against
        // the opened descriptor's size inside read_file_checked).
        let (content, bytes) = read_file_checked(&args.path, &safety, Some(MAX_READ_SIZE)).await?;
        let valid_utf8 = std::str::from_utf8(&bytes).is_ok();

        // Record snapshot for stale-guard detection
        record_file_snapshot(&args.path, &content);

        let total_lines = content.lines().count();
        let content = if numbered {
            number_lines(&content, 1)
        } else {
            content
        };

        Ok(serde_json::json!({
            "content": content,
            LINE_NUMBERS_KEY: numbered,
            "total_lines": total_lines,
            "truncated": false,
            "encoding": if valid_utf8 { "utf-8" } else { "utf-8-lossy" },
            "valid_utf8": valid_utf8
        }))
    }

    fn metadata(&self) -> crate::safety::ToolMetadata {
        crate::safety::ToolMetadata::read_only()
    }
}

#[async_trait]
impl Tool for FileWrite {
    fn name(&self) -> &str {
        "file_write"
    }

    fn description(&self) -> &str {
        "Write or overwrite entire file. Creates parent directories if needed."
    }

    fn schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "path": {"type": "string"},
                "content": {"type": "string"},
                "allow_numbered_lines": {
                    "type": "boolean",
                    "default": false,
                    "description": "Set only when every line of the content really starts with <number><TAB> (otherwise such content is refused as copied file_read line numbers)"
                }
            },
            "required": ["path", "content"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        #[derive(Deserialize)]
        struct Args {
            #[serde(alias = "file_path", alias = "file", alias = "filepath")]
            path: String,
            #[serde(alias = "text", alias = "body")]
            content: String,
            /// Accepted for compatibility with callers that still send it,
            /// and ignored: on-disk `<file>.bak` siblings littered users'
            /// workspaces (src/lib.rs.bak, README.md.bak). Undo comes from
            /// the in-memory edit history; crash safety comes from the
            /// atomic temp+rename write.
            #[serde(default)]
            #[allow(dead_code)]
            backup: Option<bool>,
            /// Content whose every line starts with `<number><TAB>` is
            /// refused (copied file_read metadata) unless this is set.
            #[serde(default)]
            allow_numbered_lines: bool,
        }

        // Relative paths resolve against the agent's workspace root.
        let args = crate::tools::workspace_root::anchor_json(
            args,
            &["path", "file_path", "file", "filepath"],
        );
        let args: Args = serde_json::from_value(args)?;
        let safety = resolve_safety_config(self.safety_config.as_ref());
        validate_tool_path_for_write(&args.path, &safety)?;
        let path = PathBuf::from(&args.path);

        // Never write file_read's line-number prefixes into a file. Content
        // whose EVERY line carries one is refused unless the file already
        // has that shape (e.g. rewriting a `cat -n` listing) or the caller
        // says the prefixes are real content.
        if !args.allow_numbered_lines && is_numbered_text(&args.content) {
            let existing_is_numbered = if path.exists() {
                read_file_checked(&args.path, &safety, Some(MAX_READ_SIZE))
                    .await
                    .map(|(text, _)| is_numbered_text(&text))
                    .unwrap_or(false)
            } else {
                false
            };
            if !existing_is_numbered {
                return Err(ToolError::Execution {
                    name: "file_write".to_string(),
                    message: format!(
                        "Refusing to write {}: every line of the content starts with a \
                         line-number prefix (`<number><TAB>`), which is file_read's line-number \
                         metadata, not file content. Remove the `    N\t` prefixes and write \
                         again. If the numbers really are part of the file, pass \
                         allow_numbered_lines: true.",
                        args.path
                    ),
                }
                .into());
            }
        }

        // Check write size limit to prevent accidentally writing huge files
        if args.content.len() > MAX_WRITE_SIZE {
            return Err(ToolError::WriteTooLarge {
                size: args.content.len(),
                limit: MAX_WRITE_SIZE,
            }
            .into());
        }

        // Stale-guard: reject if file changed since last read
        if path.exists() {
            if let Some(true) = is_file_stale(&args.path) {
                return Err(ToolError::FileStale {
                    path: args.path.clone(),
                }
                .into());
            }
        }

        // Detect existing line endings and preserve them. `exists()` follows
        // symlinks and returns false for a missing target; anything that
        // does exist is read through the descriptor-checked path, which
        // also refuses FIFOs/devices/directories instead of blocking on them.
        let existing = if path.exists() {
            Some(read_file_checked(&args.path, &safety, Some(MAX_READ_SIZE)).await?)
        } else {
            None
        };
        refuse_display_artifacts(
            "file_write",
            &args.path,
            existing.as_ref().map(|(text, _)| text.as_str()),
            "",
            &args.content,
        )?;
        let content_to_write = if let Some((existing_text, existing_bytes)) = &existing {
            // Overwriting is a full replace, but refuse to touch a non-UTF-8
            // file: the caller likely believes it is text, and the lossy read
            // above hides what is actually on disk.
            ensure_valid_utf8(existing_bytes, &args.path, "file_write")?;
            let line_ending = detect_line_ending(existing_text);
            let content_to_write = preserve_line_endings(&args.content, line_ending);
            // Detect no-op writes (content identical to existing file).
            // Valid UTF-8 was just proven, so the lossy text is exact.
            if *existing_text == content_to_write {
                return Err(ToolError::EditNoOp.into());
            }
            content_to_write
        } else {
            args.content.clone()
        };

        validate_rust_source_if_needed(&path, &content_to_write)?;

        write_atomic_checked(&path, &content_to_write, &safety).await?;
        record_file_snapshot(&args.path, &content_to_write);

        Ok(serde_json::json!({
            "success": true,
            "bytes_written": content_to_write.len(),
            "total_lines": content_to_write.lines().count(),
            "path": args.path
        }))
    }

    fn metadata(&self) -> crate::safety::ToolMetadata {
        crate::safety::ToolMetadata::file_write()
    }
}

#[async_trait]
impl Tool for FileEdit {
    fn name(&self) -> &str {
        "file_edit"
    }

    fn description(&self) -> &str {
        "Apply surgical edit to file. The old_str must match EXACTLY once. Include enough context to ensure unique match."
    }

    fn schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "path": {"type": "string"},
                "old_str": {"type": "string", "description": "Exact string to find (must be unique)"},
                "new_str": {"type": "string", "description": "Replacement string (empty to delete)"}
            },
            "required": ["path", "old_str", "new_str"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        #[derive(Deserialize)]
        struct Args {
            #[serde(alias = "file_path", alias = "file", alias = "filepath")]
            path: String,
            /// `old_string` / `new_string` are accepted as aliases: several
            /// system-injected file_edit templates historically showed those
            /// names, and models mirroring them failed with
            /// "missing field 'old_str'". Canonical is old_str/new_str.
            #[serde(alias = "old_string")]
            old_str: String,
            #[serde(alias = "new_string")]
            new_str: String,
        }

        // Relative paths resolve against the agent's workspace root.
        let args = crate::tools::workspace_root::anchor_json(
            args,
            &["path", "file_path", "file", "filepath"],
        );
        let args: Args = serde_json::from_value(args)?;
        let safety = resolve_safety_config(self.safety_config.as_ref());
        validate_tool_path_for_write(&args.path, &safety)?;

        // Stale-guard: reject if file changed since last read
        if let Some(true) = is_file_stale(&args.path) {
            return Err(ToolError::FileStale {
                path: args.path.clone(),
            }
            .into());
        }

        let (content, original_bytes) =
            read_file_checked(&args.path, &safety, Some(MAX_READ_SIZE)).await?;
        ensure_valid_utf8(&original_bytes, &args.path, "file_edit")?;
        let line_ending = detect_line_ending(&content);

        // A model that copied file_read's line-number prefixes into old_str:
        // strip them (from new_str too) only when old_str matches nowhere as
        // written and the de-numbered text does match.
        let mut args = args;
        let mut prefixes_stripped = false;
        if let Some((old, new)) = denumber_edit(&content, &args.old_str, &args.new_str) {
            args.old_str = old;
            args.new_str = new;
            prefixes_stripped = true;
        }

        // Check for exactly one match
        let matches = content.matches(&args.old_str).count();
        if matches == 0 {
            if let Some(hint) = display_artifact_hint(&content, &args.old_str) {
                return Err(anyhow::Error::from(ToolError::EditStringNotFound)
                    .context(format!("old_str not found in {}: {hint}", args.path)));
            }
            return Err(ToolError::EditStringNotFound.into());
        }
        if matches > 1 {
            return Err(ToolError::EditStringMultiple { count: matches }.into());
        }
        if args.old_str == args.new_str {
            return Err(ToolError::EditNoOp.into());
        }
        refuse_display_artifacts(
            "file_edit",
            &args.path,
            Some(&content),
            &args.old_str,
            &args.new_str,
        )?;
        if args.new_str.contains(&args.old_str) && content.contains(&args.new_str) {
            bail!(
                "file_edit duplicate insertion rejected: the requested replacement block is already present in {}. Re-read the file and make a different targeted edit.",
                args.path
            );
        }

        // Catastrophic whole-file replacement guard. Replacing the vast majority
        // of a file is almost always an accidental loss of context; prefer
        // smaller, targeted edits. Use file_write if a full rewrite is intended.
        // Exempt genuinely tiny micro-files where 1-2 lines of context already
        // span >85% of the file.
        if !content.is_empty() {
            let ratio = args.old_str.len() as f64 / content.len() as f64;
            if ratio > 0.85 && !is_exempt_micro_file_edit(&content, &args.old_str, &args.new_str) {
                let total_lines = content.lines().count();
                let old_line_count = args.old_str.lines().count();
                let (prefix, suffix, changed_old_lines, _) =
                    edit_line_diff_span(&args.old_str, &args.new_str);
                let narrow_detail = if prefix + suffix > 0 {
                    let match_offset = content.find(&args.old_str).unwrap_or(0);
                    let match_start_line = content[..match_offset]
                        .bytes()
                        .filter(|&b| b == b'\n')
                        .count()
                        + 1;
                    let first_changed_line = match_start_line + prefix;
                    let span_count = changed_old_lines.max(1);
                    format!(
                        " Your old_str spans {old_line_count} of {total_lines} lines, whereas only ~{span_count} line(s) near line {first_changed_line} actually change."
                    )
                } else {
                    String::new()
                };
                bail!(
                    "file_edit rejected: old_str matches {:.0}% of {}.{} \
                     Keep using file_edit with a narrower old_str and new_str containing only the \
                     1-3 changed line(s) plus 1-2 surrounding context lines, or use file_write \
                     only if you truly intend to replace the entire file.",
                    ratio * 100.0,
                    args.path,
                    narrow_detail
                );
            }
        }

        let new_content = content.replace(&args.old_str, &args.new_str);
        let new_content = preserve_line_endings(&new_content, line_ending);
        validate_rust_source_if_needed(Path::new(&args.path), &new_content)?;
        write_atomic_checked(Path::new(&args.path), &new_content, &safety).await?;
        clear_file_snapshot(&args.path);

        let mut result = serde_json::json!({
            "success": true,
            "matches_found": 1,
            "total_lines": new_content.lines().count(),
            "path": args.path
        });
        if prefixes_stripped {
            result["line_number_prefixes_stripped"] = Value::Bool(true);
            result["note"] = Value::String(PREFIXES_STRIPPED_NOTE.to_string());
        }
        Ok(result)
    }

    fn metadata(&self) -> crate::safety::ToolMetadata {
        crate::safety::ToolMetadata::file_write()
    }
}

#[async_trait]
impl Tool for FileDelete {
    fn name(&self) -> &str {
        "file_delete"
    }

    fn description(&self) -> &str {
        "Delete a file. Use with caution -- this is irreversible without version control."
    }

    fn schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Absolute or relative path to the file to delete"
                }
            },
            "required": ["path"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        #[derive(Deserialize)]
        struct Args {
            #[serde(alias = "file_path", alias = "file", alias = "filepath")]
            path: String,
        }

        // Relative paths resolve against the agent's workspace root.
        let args = crate::tools::workspace_root::anchor_json(
            args,
            &["path", "file_path", "file", "filepath"],
        );
        let args: Args = serde_json::from_value(args)?;
        let safety = resolve_safety_config(self.safety_config.as_ref());
        let path = PathBuf::from(&args.path);
        let sym_meta = match std::fs::symlink_metadata(&path) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    tool_path_validator(&safety)
                        .validate_for_unlink(&args.path)
                        .map_err(|e| anyhow::anyhow!(e))?;
                } else {
                    validate_tool_path_for_write(&args.path, &safety)?;
                }
                meta
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                validate_tool_path_for_write(&args.path, &safety)?;
                clear_file_snapshot(&args.path);
                return Ok(serde_json::json!({
                    "deleted": true,
                    "already_absent": true,
                    "path": args.path,
                    "message": format!("File already absent: {}", args.path)
                }));
            }
            Err(e) => {
                validate_tool_path_for_write(&args.path, &safety)?;
                return Err(anyhow::Error::new(e)
                    .context(format!("Failed to inspect file metadata: {}", args.path)));
            }
        };
        if sym_meta.file_type().is_dir() {
            return Err(ToolError::PathIsDirectory {
                path: args.path.clone(),
            }
            .into());
        }

        // Stale-guard: reject if file changed since last read
        if let Some(true) = is_file_stale(&args.path) {
            return Err(ToolError::FileStale {
                path: args.path.clone(),
            }
            .into());
        }

        remove_file_checked(&args.path, &safety)
            .await
            .with_context(|| format!("Failed to delete file: {}", args.path))?;

        clear_file_snapshot(&args.path);

        Ok(serde_json::json!({
            "deleted": true,
            "already_absent": false,
            "path": args.path
        }))
    }

    fn metadata(&self) -> crate::safety::ToolMetadata {
        crate::safety::ToolMetadata::file_destructive()
    }
}

#[async_trait]
impl Tool for FileMultiEdit {
    fn name(&self) -> &str {
        "file_multi_edit"
    }

    fn description(&self) -> &str {
        "Apply multiple surgical edits atomically. If any edit fails validation, NONE are applied."
    }

    fn schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "edits": {
                    "type": "array",
                    "description": "Ordered list of edits to apply",
                    "items": {
                        "type": "object",
                        "properties": {
                            "path": {"type": "string"},
                            "old_str": {"type": "string", "description": "Exact string to find (must be unique)"},
                            "new_str": {"type": "string", "description": "Replacement string"}
                        },
                        "required": ["path", "old_str", "new_str"]
                    }
                }
            },
            "required": ["edits"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        #[derive(Deserialize, Clone)]
        struct EditItem {
            #[serde(alias = "file_path", alias = "file", alias = "filepath")]
            path: String,
            #[serde(alias = "old_string")]
            old_str: String,
            #[serde(alias = "new_string")]
            new_str: String,
        }

        #[derive(Deserialize)]
        struct Args {
            edits: Vec<EditItem>,
        }

        // Relative paths resolve against the agent's workspace root.
        let args = crate::tools::workspace_root::anchor_json(
            args,
            &["path", "file_path", "file", "filepath", "edits"],
        );
        let args: Args = serde_json::from_value(args)?;
        let safety = resolve_safety_config(self.safety_config.as_ref());

        if args.edits.is_empty() {
            return Err(ToolError::InvalidToolCall {
                name: "file_multi_edit".to_string(),
                message: "No edits provided".to_string(),
            }
            .into());
        }

        // Validate paths and stale-guard first
        for edit in &args.edits {
            validate_tool_path_for_write(&edit.path, &safety)?;
            if let Some(true) = is_file_stale(&edit.path) {
                return Err(ToolError::FileStale {
                    path: edit.path.clone(),
                }
                .into());
            }
        }

        // Group edits by file path
        let mut edits_by_file: HashMap<String, Vec<(usize, EditItem)>> = HashMap::new();
        for (idx, edit) in args.edits.iter().enumerate() {
            edits_by_file
                .entry(edit.path.clone())
                .or_default()
                .push((idx, edit.clone()));
        }
        let mut stripped_edits: Vec<usize> = Vec::new();

        // Phase 1: read all files and validate edits (find line ranges, check overlaps, unique matches)
        let mut file_contents: HashMap<String, String> = HashMap::new();
        let mut file_line_endings: HashMap<String, &'static str> = HashMap::new();

        for (path, edits) in edits_by_file.iter_mut() {
            let (content, original_bytes) =
                read_file_checked(path, &safety, Some(MAX_READ_SIZE)).await?;
            ensure_valid_utf8(&original_bytes, path, "file_multi_edit")?;
            file_line_endings.insert(path.clone(), detect_line_ending(&content));

            // Line-number prefixes copied from file_read (see FileEdit).
            for (idx, edit) in edits.iter_mut() {
                if let Some((old, new)) = denumber_edit(&content, &edit.old_str, &edit.new_str) {
                    edit.old_str = old;
                    edit.new_str = new;
                    stripped_edits.push(*idx);
                }
            }
            let edits = &*edits;

            // Validate each edit: exactly one match
            for (idx, edit) in edits {
                let matches = content.matches(&edit.old_str).count();
                if matches == 0 {
                    let hint = display_artifact_hint(&content, &edit.old_str)
                        .map(|h| format!(" — {h}"))
                        .unwrap_or_default();
                    return Err(ToolError::Execution {
                        name: "file_multi_edit".to_string(),
                        message: format!("Edit {}: old_str not found in {}{hint}", idx, edit.path),
                    }
                    .into());
                }
                refuse_display_artifacts(
                    "file_multi_edit",
                    &edit.path,
                    Some(&content),
                    &edit.old_str,
                    &edit.new_str,
                )?;
                if matches > 1 {
                    return Err(ToolError::Execution {
                        name: "file_multi_edit".to_string(),
                        message: format!(
                            "Edit {}: old_str matches {} times in {} (expected exactly 1)",
                            idx, matches, edit.path
                        ),
                    }
                    .into());
                }
                if edit.old_str == edit.new_str {
                    return Err(ToolError::Execution {
                        name: "file_multi_edit".to_string(),
                        message: format!(
                            "Edit {}: old_str and new_str are identical in {} — no-op edit",
                            idx, edit.path
                        ),
                    }
                    .into());
                }
            }

            // Check for overlapping edits in the same file
            if edits.len() > 1 {
                let mut ranges = Vec::new();
                for (_idx, edit) in edits {
                    let byte_pos =
                        content
                            .find(&edit.old_str)
                            .ok_or_else(|| ToolError::Execution {
                                name: "file_multi_edit".to_string(),
                                message: format!("old_str not found in {}", edit.path),
                            })?;
                    let before = &content[..byte_pos];
                    let start_line = before.lines().count() + 1;
                    let end_line = start_line + edit.old_str.lines().count().saturating_sub(1);
                    ranges.push((start_line, end_line, edit));
                }

                for i in 0..ranges.len() {
                    for j in (i + 1)..ranges.len() {
                        let (s1, e1, edit1) = &ranges[i];
                        let (s2, e2, _edit2) = &ranges[j];
                        if s1 <= e2 && s2 <= e1 {
                            return Err(ToolError::Execution {
                                name: "file_multi_edit".to_string(),
                                message: format!(
                                    "Edits overlap in {}: lines {}-{} and {}-{}",
                                    edit1.path, s1, e1, s2, e2
                                ),
                            }
                            .into());
                        }
                    }
                }
            }

            file_contents.insert(path.clone(), content);
        }

        // Phase 2: compute every file's final content up front (including Rust
        // syntax validation), THEN write them all in one batch. If any write
        // fails, `write_all_atomic` rolls back the files already persisted from
        // their pre-images — a failed batch never leaves 1..N-1 files modified.
        // Paths are processed in sorted order so the batch is deterministic
        // (HashMap iteration order is not).
        let mut sorted_paths: Vec<&String> = edits_by_file.keys().collect();
        sorted_paths.sort();

        let mut finals: Vec<(PathBuf, String)> = Vec::with_capacity(sorted_paths.len());
        for path in sorted_paths {
            let edits = &edits_by_file[path];
            let content = file_contents.get_mut(path).unwrap();
            let line_ending = file_line_endings.get(path).copied().unwrap_or("\n");

            // Build (byte_pos, old_len, new_str) for each edit
            let mut replacements: Vec<(usize, usize, String)> = Vec::new();
            for (_idx, edit) in edits {
                let pos = content.find(&edit.old_str).unwrap();
                replacements.push((pos, edit.old_str.len(), edit.new_str.clone()));
            }

            // Sort by position descending so earlier replacements don't shift later ones
            replacements.sort_by_key(|r| r.0);
            replacements.reverse();

            for (pos, len, new_str) in replacements {
                content.replace_range(pos..pos + len, &new_str);
            }

            let final_content = preserve_line_endings(content, line_ending);
            validate_rust_source_if_needed(Path::new(path), &final_content)?;
            finals.push((PathBuf::from(path), final_content));
        }

        write_all_atomic_checked(&finals, &safety).await?;
        for (path, _) in &finals {
            clear_file_snapshot(&path.to_string_lossy());
        }

        let files_changed: Vec<String> = finals
            .iter()
            .map(|(path, _)| path.to_string_lossy().into_owned())
            .collect();
        let total_lines_by_file: serde_json::Map<String, Value> = finals
            .iter()
            .map(|(path, text)| {
                (
                    path.to_string_lossy().into_owned(),
                    serde_json::json!(text.lines().count()),
                )
            })
            .collect();
        let mut result = serde_json::json!({
            "success": true,
            "edits_applied": args.edits.len(),
            "files_changed": files_changed.len(),
            "files": files_changed,
            "total_lines_by_file": total_lines_by_file
        });
        if !stripped_edits.is_empty() {
            stripped_edits.sort_unstable();
            result["line_number_prefixes_stripped"] = serde_json::json!(stripped_edits);
            result["note"] = Value::String(format!(
                "{PREFIXES_STRIPPED_NOTE} (edits {stripped_edits:?})"
            ));
        }
        Ok(result)
    }

    fn metadata(&self) -> crate::safety::ToolMetadata {
        crate::safety::ToolMetadata::file_write()
    }
}

/// Nested node returned by the `directory_tree` tool.
#[derive(Serialize)]
struct TreeNode {
    name: String,
    #[serde(rename = "type")]
    type_: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    size: Option<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    children: Vec<TreeNode>,
}

/// Return strict UTF-8 slices for a walked directory_tree entry's filename and full path,
/// returning `None` if either contains non-UTF-8 bytes (never lossy-decoding).
fn strict_tree_entry_utf8<'a>(
    file_name: &'a std::ffi::OsStr,
    path: &'a Path,
) -> Option<(&'a str, &'a str)> {
    Some((file_name.to_str()?, path.to_str()?))
}

/// Insert a walked entry into the nested tree based on its relative path.
fn insert_tree_entry(root: &mut TreeNode, relative: &Path, type_: &str, size: u64) {
    let mut components: Vec<String> = Vec::new();
    for component in relative.components() {
        let Some(name) = component.as_os_str().to_str() else {
            return;
        };
        components.push(name.to_string());
    }
    if components.is_empty() {
        return;
    }
    let file_name = components.pop().unwrap();

    let mut current = root;
    for component in components {
        let child_idx = current
            .children
            .iter()
            .position(|c| c.name == component && c.type_ == "directory");
        let idx = match child_idx {
            Some(idx) => idx,
            None => {
                current.children.push(TreeNode {
                    name: component,
                    type_: "directory".to_string(),
                    size: None,
                    children: Vec::new(),
                });
                current.children.len() - 1
            }
        };
        current = &mut current.children[idx];
    }

    // If this entry is a directory, it may already exist as a parent placeholder
    // from a previously-inserted child. Reuse that node and just mark it.
    if type_ == "directory" {
        if let Some(existing) = current
            .children
            .iter_mut()
            .find(|c| c.name == file_name && c.type_ == "directory")
        {
            existing.size = Some(size);
            return;
        }
    }

    current.children.push(TreeNode {
        name: file_name,
        type_: type_.to_string(),
        size: Some(size),
        children: Vec::new(),
    });
}

/// Recursively sort a tree node: directories first, then files alphabetically.
fn sort_tree_node(node: &mut TreeNode) {
    node.children.sort_by(|a, b| {
        let a_dir = a.type_ == "directory";
        let b_dir = b.type_ == "directory";
        match (a_dir, b_dir) {
            (true, false) => std::cmp::Ordering::Less,
            (false, true) => std::cmp::Ordering::Greater,
            _ => a.name.cmp(&b.name),
        }
    });
    for child in &mut node.children {
        sort_tree_node(child);
    }
}

/// Count all nodes in the tree (including the root).
fn count_tree_nodes(node: &TreeNode) -> usize {
    1 + node.children.iter().map(count_tree_nodes).sum::<usize>()
}

#[async_trait]
impl Tool for DirectoryTree {
    fn name(&self) -> &str {
        "directory_tree"
    }

    fn description(&self) -> &str {
        "Return a nested directory tree. Use to understand project layout and parent/child relationships."
    }

    fn schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "path": {"type": "string"},
                "max_depth": {"type": "integer", "default": 8, "maximum": 32},
                "max_entries": {"type": "integer", "default": 10000, "maximum": 10000},
                "include_hidden": {"type": "boolean", "default": false}
            },
            "required": ["path"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        #[derive(Deserialize)]
        struct Args {
            #[serde(alias = "file_path", alias = "file", alias = "filepath")]
            path: String,
            #[serde(default = "default_directory_tree_max_depth")]
            max_depth: usize,
            #[serde(default = "default_directory_tree_max_entries")]
            max_entries: usize,
            #[serde(default)]
            include_hidden: bool,
        }

        // Relative paths resolve against the agent's workspace root.
        let args = crate::tools::workspace_root::anchor_json(
            args,
            &["path", "file_path", "file", "filepath"],
        );
        let args: Args = serde_json::from_value(args)?;
        let safety = resolve_safety_config(self.safety_config.as_ref());
        validate_tool_path(&args.path, &safety)?;

        let walk_path = args.path.clone();
        let max_depth = args.max_depth.min(MAX_DIRECTORY_TREE_DEPTH);
        let max_entries = args.max_entries.min(MAX_DIRECTORY_TREE_ENTRIES);
        let include_hidden = args.include_hidden;

        let (mut entries, omitted_subdirs, walk_errors, root_refused, mut entries_omitted): (
            Vec<DirectoryTreeEntryInfo>,
            usize,
            usize,
            bool,
            usize,
        ) = crate::tools::workspace_root::spawn_blocking(move || {
            // Use filter_entry (not filter_map) so hidden directories are not descended into.
            // filter_map would skip the hidden entry from output but still walk its children.
            /// Directories to never descend into — build artifacts, caches, VCS internals.
            const SKIP_DIRS: &[&str] = &[
                "target",
                "node_modules",
                "dist",
                "build",
                "__pycache__",
                ".worktrees",
                "vendor",
                "pkg",
                "out",
                "cmake-build-debug",
            ];

            let walk_root = Path::new(&walk_path);
            let root_refused = crate::safety::source_context::discovery_root_is_private(walk_root);

            #[derive(Clone, Copy, PartialEq, Eq)]
            enum TreeEntryAction {
                PruneQuietly,
                OmitWithWalkError,
                EmitSymlinkDirectory { size: u64 },
                EmitFile { size: u64 },
                EmitDirectory,
            }

            let classify_entry = |e: &walkdir::DirEntry| -> TreeEntryAction {
                let Some((name, path_str)) = strict_tree_entry_utf8(e.file_name(), e.path()) else {
                    return TreeEntryAction::OmitWithWalkError;
                };
                let ft = e.file_type();
                let is_symlink = ft.is_symlink() || e.path_is_symlink();

                if ft.is_dir()
                    && !is_symlink
                    && (crate::evolve::graph::is_excluded_repository_directory(e.file_name())
                        || e.path().join("pyvenv.cfg").is_file())
                {
                    return TreeEntryAction::PruneQuietly;
                }

                if !include_hidden && (name.starts_with('.') || SKIP_DIRS.contains(&name)) {
                    return TreeEntryAction::PruneQuietly;
                }

                if is_symlink {
                    if validate_tool_path(path_str, &safety).is_err() {
                        return TreeEntryAction::OmitWithWalkError;
                    }
                    let Ok(target_meta) = std::fs::metadata(e.path()) else {
                        return TreeEntryAction::OmitWithWalkError;
                    };
                    if target_meta.is_dir() {
                        return TreeEntryAction::EmitSymlinkDirectory {
                            size: target_meta.len(),
                        };
                    }
                    if target_meta.is_file() {
                        let target_safe = std::fs::File::open(e.path())
                            .and_then(|f| {
                                crate::safety::source_context::validate_broad_discovery_file_handle(
                                    &f,
                                )
                            })
                            .is_ok();
                        if target_safe {
                            return TreeEntryAction::EmitFile {
                                size: target_meta.len(),
                            };
                        }
                    }
                    return TreeEntryAction::OmitWithWalkError;
                }

                if let Err(err) = validate_tool_path(path_str, &safety) {
                    let is_io_failure = err
                        .downcast_ref::<crate::errors::SelfwareError>()
                        .is_some_and(|se| {
                            matches!(
                                se,
                                crate::errors::SelfwareError::Safety(
                                    crate::errors::SafetyError::PathCanonicalizationFailed { .. }
                                )
                            )
                        });
                    return if is_io_failure {
                        TreeEntryAction::OmitWithWalkError
                    } else {
                        TreeEntryAction::PruneQuietly
                    };
                }

                if ft.is_dir() {
                    return TreeEntryAction::EmitDirectory;
                }

                if ft.is_file() {
                    match crate::safety::source_context::open_broad_discovery_regular_in_root(
                        walk_root,
                        e.path(),
                    ) {
                        Ok(file) => match file.metadata() {
                            Ok(meta) => TreeEntryAction::EmitFile { size: meta.len() },
                            Err(_) => TreeEntryAction::OmitWithWalkError,
                        },
                        Err(_) => TreeEntryAction::OmitWithWalkError,
                    }
                } else {
                    TreeEntryAction::OmitWithWalkError
                }
            };

            let filter_walk_errors = std::cell::Cell::new(0usize);
            let walker = walkdir::WalkDir::new(&walk_path)
                .follow_links(false)
                .max_depth(max_depth)
                .into_iter()
                .filter_entry(|e| {
                    if e.depth() == 0 {
                        return !root_refused;
                    }
                    if e.file_type().is_dir() && !e.path_is_symlink() {
                        match classify_entry(e) {
                            TreeEntryAction::EmitDirectory => true,
                            TreeEntryAction::PruneQuietly => false,
                            TreeEntryAction::OmitWithWalkError
                            | TreeEntryAction::EmitSymlinkDirectory { .. }
                            | TreeEntryAction::EmitFile { .. } => {
                                filter_walk_errors.set(filter_walk_errors.get().saturating_add(1));
                                false
                            }
                        }
                    } else {
                        true
                    }
                });

            let mut entries: Vec<DirectoryTreeEntryInfo> = Vec::new();
            let mut omitted_subdirs: usize = 0;
            let mut entries_omitted: usize = 0;
            let mut walk_errors: usize = usize::from(root_refused);
            const MAX_OMITTED_SCAN_TAIL: usize = 100_000;

            for entry_res in walker {
                let entry = match entry_res {
                    Ok(e) => e,
                    Err(_) => {
                        walk_errors += 1;
                        continue;
                    }
                };
                let path = entry.path();

                if entry.depth() == 0 {
                    if entry.file_type().is_symlink() || entry.path_is_symlink() {
                        match std::fs::metadata(path) {
                            Ok(m) if m.is_dir() => {
                                omitted_subdirs += 1;
                            }
                            _ => {
                                walk_errors += 1;
                            }
                        }
                        continue;
                    }
                    let metadata = match entry.metadata() {
                        Ok(m) => m,
                        Err(_) => {
                            walk_errors += 1;
                            continue;
                        }
                    };
                    if metadata.is_dir() && max_depth == 0 {
                        let mut has_visible_child = false;
                        for child_res in walkdir::WalkDir::new(path)
                            .follow_links(false)
                            .min_depth(1)
                            .max_depth(1)
                        {
                            match child_res {
                                Ok(child) => match classify_entry(&child) {
                                    TreeEntryAction::PruneQuietly => {}
                                    TreeEntryAction::OmitWithWalkError => {
                                        walk_errors += 1;
                                    }
                                    TreeEntryAction::EmitDirectory
                                    | TreeEntryAction::EmitSymlinkDirectory { .. }
                                    | TreeEntryAction::EmitFile { .. } => {
                                        has_visible_child = true;
                                        break;
                                    }
                                },
                                Err(_) => {
                                    walk_errors += 1;
                                }
                            }
                        }
                        if has_visible_child {
                            omitted_subdirs += 1;
                        }
                    } else if metadata.is_file()
                        && crate::safety::source_context::open_broad_discovery_regular(path)
                            .is_err()
                    {
                        walk_errors += 1;
                    }
                    continue;
                }

                if entry.file_type().is_dir() && !entry.path_is_symlink() {
                    let metadata = match entry.metadata() {
                        Ok(m) => m,
                        Err(_) => {
                            walk_errors += 1;
                            continue;
                        }
                    };
                    if entry.depth() == max_depth {
                        let mut has_visible_child = false;
                        for child_res in walkdir::WalkDir::new(path)
                            .follow_links(false)
                            .min_depth(1)
                            .max_depth(1)
                        {
                            match child_res {
                                Ok(child) => match classify_entry(&child) {
                                    TreeEntryAction::PruneQuietly => {}
                                    TreeEntryAction::OmitWithWalkError => {
                                        walk_errors += 1;
                                    }
                                    TreeEntryAction::EmitDirectory
                                    | TreeEntryAction::EmitSymlinkDirectory { .. }
                                    | TreeEntryAction::EmitFile { .. } => {
                                        has_visible_child = true;
                                        break;
                                    }
                                },
                                Err(_) => {
                                    walk_errors += 1;
                                }
                            }
                        }
                        if has_visible_child {
                            omitted_subdirs += 1;
                        }
                    }
                    if entries.len() >= max_entries {
                        entries_omitted += 1;
                        if entries_omitted >= MAX_OMITTED_SCAN_TAIL {
                            break;
                        }
                    } else {
                        entries.push(DirectoryTreeEntryInfo {
                            path: path.to_path_buf(),
                            type_: "directory",
                            size: metadata.len(),
                        });
                    }
                    continue;
                }

                match classify_entry(&entry) {
                    TreeEntryAction::PruneQuietly => {}
                    TreeEntryAction::OmitWithWalkError => {
                        walk_errors += 1;
                    }
                    TreeEntryAction::EmitSymlinkDirectory { size } => {
                        omitted_subdirs += 1;
                        if entries.len() >= max_entries {
                            entries_omitted += 1;
                            if entries_omitted >= MAX_OMITTED_SCAN_TAIL {
                                break;
                            }
                        } else {
                            entries.push(DirectoryTreeEntryInfo {
                                path: path.to_path_buf(),
                                type_: "directory",
                                size,
                            });
                        }
                    }
                    TreeEntryAction::EmitFile { size } => {
                        if entries.len() >= max_entries {
                            entries_omitted += 1;
                            if entries_omitted >= MAX_OMITTED_SCAN_TAIL {
                                break;
                            }
                        } else {
                            entries.push(DirectoryTreeEntryInfo {
                                path: path.to_path_buf(),
                                type_: "file",
                                size,
                            });
                        }
                    }
                    TreeEntryAction::EmitDirectory => {}
                }
            }
            walk_errors = walk_errors.saturating_add(filter_walk_errors.get());
            entries.sort_by(|a, b| a.path.cmp(&b.path));
            (
                entries,
                omitted_subdirs,
                walk_errors,
                root_refused,
                entries_omitted,
            )
        })
        .await?;

        let build_response = |slice: &[DirectoryTreeEntryInfo], omitted_entries: usize| -> Value {
            let tree = build_sorted_directory_tree(&args.path, slice);
            let total = count_tree_nodes(&tree);
            let incomplete_corpus = walk_errors > 0 || root_refused;
            let truncated = omitted_subdirs > 0 || omitted_entries > 0 || incomplete_corpus;
            let mut resp = serde_json::json!({
                "root": args.path,
                "tree": tree,
                "total": total,
                "max_depth": max_depth,
                "max_entries": max_entries,
                "omitted_subdirs": omitted_subdirs,
                "entries_omitted": omitted_entries,
                "walk_errors": walk_errors,
                "incomplete_corpus": incomplete_corpus,
                "truncated": truncated
            });
            if root_refused {
                resp["reason"] = serde_json::Value::String(
                    "directory_tree root is inside a private discovery directory and was omitted"
                        .to_string(),
                );
            }
            resp
        };

        let mut response = build_response(&entries, entries_omitted);
        if serde_json::to_vec(&response)
            .map(|b| b.len() > MAX_DIRECTORY_TREE_OUTPUT_BYTES)
            .unwrap_or(false)
        {
            let mut lo = 0usize;
            let mut hi = entries.len();
            while lo < hi {
                let mid = (lo + hi).div_ceil(2);
                let extra_omitted = entries.len() - mid;
                let cand = build_response(&entries[..mid], entries_omitted + extra_omitted);
                let fits = serde_json::to_vec(&cand)
                    .map(|b| b.len() <= MAX_DIRECTORY_TREE_OUTPUT_BYTES)
                    .unwrap_or(false);
                if fits {
                    lo = mid;
                } else {
                    hi = mid - 1;
                }
            }
            let dropped = entries.len() - lo;
            entries.truncate(lo);
            entries_omitted = entries_omitted.saturating_add(dropped);
            response = build_response(&entries, entries_omitted);
        }
        Ok(response)
    }

    fn metadata(&self) -> crate::safety::ToolMetadata {
        crate::safety::ToolMetadata::read_only()
    }
}

pub(crate) const DEFAULT_DIRECTORY_TREE_MAX_DEPTH: usize = 8;
pub(crate) const MAX_DIRECTORY_TREE_DEPTH: usize = 32;
pub(crate) const DEFAULT_DIRECTORY_TREE_MAX_ENTRIES: usize = 10_000;
pub(crate) const MAX_DIRECTORY_TREE_ENTRIES: usize = 10_000;
pub(crate) const MAX_DIRECTORY_TREE_OUTPUT_BYTES: usize = 2 * 1024 * 1024;

struct DirectoryTreeEntryInfo {
    path: PathBuf,
    type_: &'static str,
    size: u64,
}

fn default_directory_tree_max_depth() -> usize {
    DEFAULT_DIRECTORY_TREE_MAX_DEPTH
}

fn default_directory_tree_max_entries() -> usize {
    DEFAULT_DIRECTORY_TREE_MAX_ENTRIES
}

#[cfg(test)]
fn default_three() -> usize {
    3
}

fn build_sorted_directory_tree(walk_path: &str, entries: &[DirectoryTreeEntryInfo]) -> TreeNode {
    let root_name = Path::new(walk_path)
        .file_name()
        .and_then(|n| n.to_str())
        .map(str::to_owned)
        .unwrap_or_else(|| walk_path.to_string());

    let mut root = TreeNode {
        name: root_name,
        type_: "directory".to_string(),
        size: None,
        children: Vec::new(),
    };

    let walk_path_buf = PathBuf::from(walk_path);
    for entry in entries {
        let relative = match entry.path.strip_prefix(&walk_path_buf) {
            Ok(r) if !r.as_os_str().is_empty() => r,
            _ => continue,
        };
        insert_tree_entry(&mut root, relative, entry.type_, entry.size);
    }

    sort_tree_node(&mut root);
    root
}

/// Resolve which `SafetyConfig` to use for path validation.
///
/// Priority: per-instance config > process-global > default.
/// Call this at the tool level, then pass the result to `validate_tool_path`.
/// This keeps the global state lookup at the tool boundary rather than
/// buried inside the validation function.
pub(crate) fn resolve_safety_config(instance_config: Option<&SafetyConfig>) -> SafetyConfig {
    if let Some(cfg) = instance_config {
        return cfg.clone();
    }
    #[cfg(test)]
    if let Some(thread_cfg) = TEST_THREAD_SAFETY_CONFIG.with(|slot| slot.borrow().clone()) {
        return thread_cfg;
    }
    SAFETY_CONFIG
        .get()
        .and_then(|lock| lock.read().ok().map(|guard| guard.clone()))
        .unwrap_or_default()
}

/// Validate that a tool path is safe to access.
///
/// Takes a resolved `&SafetyConfig` — callers should use
/// `resolve_safety_config()` to pick the right config before calling this.
pub(crate) fn validate_tool_path(path: &str, config: &SafetyConfig) -> Result<()> {
    #[cfg(test)]
    {
        if std::env::var("SELFWARE_TEST_MODE").is_ok() {
            if !path.starts_with("tests/e2e-projects/") && !path.starts_with("/tmp/selfware-test-")
            {
                anyhow::bail!("Test mode only valid for test fixtures, got: {}", path);
            }
            return Ok(());
        }
    }
    // Validate against the calling agent's explicit workspace root (the
    // task-local installed by tool dispatch), not the process cwd: entering
    // a worktree moves that root, never the process-global cwd.
    PathValidator::new(config, canonical_workspace_root())
        .validate(path)
        .map_err(|e| anyhow::anyhow!(e))
}

/// Validate a mutating tool path (disallows even `.selfware/tool_results/**`).
pub(crate) fn validate_tool_path_for_write(path: &str, config: &SafetyConfig) -> Result<()> {
    #[cfg(test)]
    {
        if std::env::var("SELFWARE_TEST_MODE").is_ok() {
            if !path.starts_with("tests/e2e-projects/") && !path.starts_with("/tmp/selfware-test-")
            {
                anyhow::bail!("Test mode only valid for test fixtures, got: {}", path);
            }
            return Ok(());
        }
    }
    PathValidator::new(config, canonical_workspace_root())
        .validate_for_write(path)
        .map_err(|e| anyhow::anyhow!(e))
}

fn validate_rust_source_if_needed(path: &Path, content: &str) -> Result<()> {
    let is_rust_source = path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("rs"));
    if !is_rust_source {
        return Ok(());
    }

    syn::parse_file(content).map(|_| ()).map_err(|err| {
        ToolError::InvalidRustSyntax {
            path: path.display().to_string(),
            message: err.to_string(),
        }
        .into()
    })
}

/// Maximum bytes allowed on a single newline-free line during `file_read` `line_range` streaming.
pub(crate) const MAX_LINE_SLICE_SINGLE_LINE_BYTES: u64 = 10 * 1024 * 1024;

/// Read only lines `start..=end` (1-based, inclusive) by streaming the file, so
/// a large file can be sliced without loading it all into memory, subject to
/// [`MAX_READ_SIZE`] (`50 MiB`) total scanned bytes and [`MAX_LINE_SLICE_SINGLE_LINE_BYTES`]
/// per line (`T-1`).
///
/// Takes the descriptor-checked handle from [`open_checked_regular`] — never
/// a path — so the slice is read from exactly the object that was validated.
#[allow(clippy::type_complexity)]
async fn read_line_slice(
    file: std::fs::File,
    start: usize,
    end: usize,
) -> Result<(Vec<String>, usize, bool, bool, Option<Vec<u8>>)> {
    read_line_slice_with_caps(
        file,
        start,
        end,
        MAX_READ_SIZE,
        MAX_LINE_SLICE_SINGLE_LINE_BYTES,
    )
    .await
}

#[allow(clippy::type_complexity)]
pub(crate) async fn read_line_slice_with_caps(
    file: std::fs::File,
    start: usize,
    end: usize,
    max_total_scanned_bytes: u64,
    max_single_line_bytes: u64,
) -> Result<(Vec<String>, usize, bool, bool, Option<Vec<u8>>)> {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
    // Preserve the legacy contract that an inverted range (end < start) yields
    // the single line at `start`.
    let effective_end = end.max(start);
    let file = tokio::fs::File::from_std(file);
    let mut reader = BufReader::new(file);
    let mut selected: Vec<String> = Vec::new();
    let mut lineno = 0usize;
    let mut lossy = false;
    let mut reached_eof = false;
    let mut raw_full_bytes: Option<Vec<u8>> = Some(Vec::new());
    let mut buf: Vec<u8> = Vec::new();
    let mut total_scanned_bytes: u64 = 0;
    let mut key_state = crate::safety::redact::KeyBlockState::default();
    loop {
        buf.clear();
        let remaining_budget = max_total_scanned_bytes.saturating_sub(total_scanned_bytes);
        if remaining_budget == 0 {
            if reader.fill_buf().await?.is_empty() {
                reached_eof = true;
                break;
            }
            bail!(
                "file_read line_range exceeded the {} byte scanned-byte budget before reaching line {}",
                max_total_scanned_bytes,
                effective_end
            );
        }
        let line_cap = max_single_line_bytes.min(remaining_budget);
        let n = (&mut reader)
            .take(line_cap.saturating_add(1))
            .read_until(b'\n', &mut buf)
            .await?;
        if n == 0 {
            reached_eof = true;
            break;
        }
        if total_scanned_bytes.saturating_add(n as u64) > max_total_scanned_bytes {
            bail!(
                "file_read line_range exceeded the {} byte scanned-byte budget at line {}",
                max_total_scanned_bytes,
                lineno + 1
            );
        }
        if (n as u64) > max_single_line_bytes && !buf.ends_with(b"\n") {
            bail!(
                "file_read line_range refused oversized single line {} (> {} bytes without a newline)",
                lineno + 1,
                max_single_line_bytes
            );
        }
        total_scanned_bytes = total_scanned_bytes.saturating_add(n as u64);
        lineno += 1;
        if start > 1 && lineno == 1 {
            raw_full_bytes = None;
        } else if let Some(ref mut acc) = raw_full_bytes {
            if (acc.len() as u64).saturating_add(buf.len() as u64) <= MAX_READ_SIZE {
                acc.extend_from_slice(&buf);
            } else {
                raw_full_bytes = None;
            }
        }
        if lineno >= start && lineno <= effective_end && std::str::from_utf8(&buf).is_err() {
            lossy = true;
        }
        let mut line = String::from_utf8_lossy(&buf).into_owned();
        if line.ends_with('\n') {
            line.pop();
            if line.ends_with('\r') {
                line.pop();
            }
        }
        let line = crate::safety::redact::redact_file_key_blocks_in_line(&line, &mut key_state);
        if lineno >= start && lineno <= effective_end {
            selected.push(line);
        }
        if lineno >= effective_end {
            if reader.fill_buf().await?.is_empty() {
                reached_eof = true;
            }
            break; // stop early — don't read the rest of a huge file
        }
    }
    if !reached_eof {
        raw_full_bytes = None;
    }
    Ok((selected, lineno, lossy, reached_eof, raw_full_bytes))
}

/// Result note when an edit's line-number prefixes were removed.
pub(crate) const PREFIXES_STRIPPED_NOTE: &str =
    "line-number prefixes stripped: old_str/new_str carried file_read's `N<TAB>` line-number \
     metadata; the edit was applied to the text without it";

/// The `[REDACTED:<kind>]` markers in `text` whose kind the model-facing
/// redactor actually emits — text a model can only have copied from
/// redacted output. Any other bracketed text (`[REDACTED]`, the bare
/// `[REDACTED:` prefix in redaction code, `[REDACTED:example]`) is ordinary.
fn redaction_markers(text: &str) -> Vec<&str> {
    static RE: std::sync::OnceLock<Option<regex::Regex>> = std::sync::OnceLock::new();
    let Some(re) = RE
        .get_or_init(|| regex::Regex::new(r"\[REDACTED:([a-z0-9_]+)\]").ok())
        .as_ref()
    else {
        return Vec::new();
    };
    let kinds = crate::safety::redact::model_redaction_kinds();
    let mut markers: Vec<&str> = re
        .captures_iter(text)
        .filter(|c| kinds.contains(&&c[1]))
        .filter_map(|c| c.get(0).map(|m| m.as_str()))
        .collect();
    markers.sort_unstable();
    markers.dedup();
    markers
}

/// File types whose text legitimately carries entities.
fn is_markup_path(path: &str) -> bool {
    let ext = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    matches!(
        ext.as_str(),
        "html"
            | "htm"
            | "xhtml"
            | "xml"
            | "svg"
            | "xsl"
            | "xslt"
            | "vue"
            | "svelte"
            | "jsx"
            | "tsx"
            | "md"
            | "markdown"
            | "rst"
            | "plist"
            | "csproj"
            | "props"
            | "targets"
            | "resx"
            | "xaml"
            | "jsp"
            | "php"
            | "erb"
            | "hbs"
            | "j2"
            | "jinja"
            | "twig"
    )
}

/// Refuse to write text that the model copied from a DISPLAY of the file
/// rather than from the file: a `[REDACTED:<kind>]` secret marker, or the
/// `&lt;` the text tool-calling envelope writes before a framing tag /
/// special token (`&lt;tool_result>`, `&lt;|im_start|>` — the ONLY entity
/// text the envelope produces). `original` is the file's current text
/// (`None` for a new file), `old` the text being replaced (empty for a
/// whole-file write), `new` the replacement.
///
/// The model "repaired" a redacted line and wrote entity-escaped text back
/// into source files (0.9.4 live finding). Writing either corrupts the file
/// silently, so the edit fails loudly instead. Ordinary entities (`&amp;`,
/// `&lt;` before anything else, `&quot;`) are legitimate in HTML-escaping
/// code and its tests, and tool output never shows them in place of a
/// character, so they are not refused (0.9.5).
pub(crate) fn refuse_display_artifacts(
    tool: &str,
    path: &str,
    original: Option<&str>,
    old: &str,
    new: &str,
) -> Result<()> {
    let original_text = original.unwrap_or("");
    for marker in redaction_markers(new) {
        if new.matches(marker).count() > old.matches(marker).count()
            && !original_text.contains(marker)
        {
            return Err(ToolError::Execution {
                name: tool.to_string(),
                message: format!(
                    "Refusing to write {path}: the new text contains `{marker}`, a marker selfware \
                     showed you IN PLACE OF a secret value — it is not the file's text, and writing \
                     it would destroy the real value. Leave that line as it is in the file (edit \
                     around it), or change only the parts you can see. (Code that must contain \
                     this marker text can build it at runtime, e.g. `format!(\"[REDACTED:{{}}]\", kind)`.)"
                ),
            }
            .into());
        }
    }
    if original.is_none() || is_markup_path(path) {
        return Ok(());
    }
    use crate::agent::result_envelope::escaped_tag_count;
    if escaped_tag_count(new) > escaped_tag_count(old) && escaped_tag_count(original_text) == 0 {
        return Err(ToolError::Execution {
            name: tool.to_string(),
            message: format!(
                "Refusing to write {path}: the new text contains `&lt;` before tag or \
                 special-token text (e.g. `&lt;tool_result>`), which this file never uses — the \
                 tool-result envelope shows `<` that way so it cannot be read as markup, so this \
                 is a copy of escaped display text. Write the literal `<` instead."
            ),
        }
        .into());
    }
    Ok(())
}

/// Why an `old_str` that matches nowhere probably came from a display of the
/// file (a redaction marker or an entity), for the not-found error.
fn display_artifact_hint(content: &str, old: &str) -> Option<String> {
    for marker in redaction_markers(old) {
        if !content.contains(marker) {
            return Some(format!(
                "old_str contains `{marker}`, which replaced a secret value in what you were \
                 shown; the file has the real value there. Choose old_str from lines without \
                 the marker."
            ));
        }
    }
    use crate::agent::result_envelope::escaped_tag_count;
    if escaped_tag_count(old) > 0 && escaped_tag_count(content) == 0 {
        return Some(
            "old_str contains `&lt;` before tag text (e.g. `&lt;tool_result>`) but the file \
             never uses it — the file has the literal `<`. Use the literal character."
                .to_string(),
        );
    }
    None
}

/// For an edit whose `old` text matches nowhere in `content` as written:
/// when EVERY line of `old` carries a line-number prefix (`^\s*\d+\t`,
/// copied from file_read output) and the de-numbered text does occur in
/// `content`, return `(old, new)` with the prefixes removed (from `new`
/// only on the lines that have one — lines the model added carry none).
/// `None` means use the edit as written: text that matches as written is
/// never touched, since real code can contain digits and tabs.
pub(crate) fn denumber_edit(content: &str, old: &str, new: &str) -> Option<(String, String)> {
    if old.is_empty() || content.contains(old) {
        return None;
    }
    let stripped_old = strip_numbered(old)?;
    if stripped_old.is_empty() || !content.contains(&stripped_old) {
        return None;
    }
    Some((stripped_old, strip_present_prefixes(new)))
}

/// Write content to a file atomically using a temporary file and rename.
///
/// The existing file's permission mode is carried over to the replacement —
/// the temp file is created `0600`, so without this an executable would
/// silently lose `+x` and a shared config would become owner-only on every
/// edit. New files keep the temp-file default.
///
/// No policy re-check: for callers outside this module that validated with
/// their own config. File tools use [`write_atomic_checked`].
#[allow(dead_code)]
pub(crate) async fn write_atomic(path: &Path, content: &str) -> Result<()> {
    write_all_atomic(&[(path.to_path_buf(), content.to_string())]).await
}

/// [`write_atomic`] with the pinned parent directory's real location
/// re-validated against `config` (see [`write_all_atomic_checked`]).
pub(crate) async fn write_atomic_checked(
    path: &Path,
    content: &str,
    config: &SafetyConfig,
) -> Result<()> {
    write_all_atomic_checked(&[(path.to_path_buf(), content.to_string())], config).await
}

/// Atomically write several files at once: stage every replacement in a temp
/// file first, then persist them all. If any persist fails, files already
/// persisted are rolled back from their captured pre-images so a multi-file
/// batch never commits half-way. Each replacement inherits the target's
/// existing permission mode (see [`write_atomic`]).
///
/// On Unix all I/O is fd-relative to the pinned parent directory (see
/// [`write_all_atomic_checked`]); without a config, the directory's location
/// is not re-validated.
#[allow(dead_code)]
pub(crate) async fn write_all_atomic(files: &[(PathBuf, String)]) -> Result<()> {
    let files_owned: Vec<(PathBuf, String)> = files.to_vec();
    crate::tools::workspace_root::spawn_blocking(move || write_all_blocking(&files_owned, None))
        .await?
}

/// [`write_all_atomic`] for file tools: closes the validate-then-write race.
///
/// On Unix each target's parent directory is opened ONCE as a descriptor
/// (missing directories created with `mkdirat` + `openat(O_NOFOLLOW)`), the
/// descriptor's real path is re-validated against `config`, and every
/// subsequent operation — pre-image read, temp create
/// (`openat(O_CREAT|O_EXCL|O_NOFOLLOW)`), `fsync`, `renameat`, rollback — is
/// relative to that same descriptor. An intermediate directory swapped for a
/// symlink after validation is refused (its real path is outside policy) or,
/// if swapped after the directory was pinned, cannot redirect the write.
/// Non-regular targets (FIFO, device, directory) are refused before anything
/// is touched. Non-Unix platforms keep the path-based behaviour.
pub(crate) async fn write_all_atomic_checked(
    files: &[(PathBuf, String)],
    config: &SafetyConfig,
) -> Result<()> {
    let files_owned: Vec<(PathBuf, String)> = files.to_vec();
    let config = config.clone();
    crate::tools::workspace_root::spawn_blocking(move || {
        write_all_blocking(&files_owned, Some(&config))
    })
    .await?
}

/// Binary counterpart of [`write_atomic_checked`] for verified artifact outputs
/// (`browser_screenshot`, `browser_pdf`, `page_control` screenshot/pdf) (`T-2`).
///
/// Uses the same pinned-parent-fd `openat(O_CREAT|O_EXCL|O_NOFOLLOW)` + `renameat`
/// path and `validate_for_write` policy check so symlinks are never followed on write.
pub(crate) async fn write_bytes_atomic_checked(
    path: &Path,
    bytes: &[u8],
    config: &SafetyConfig,
) -> Result<()> {
    let path_owned = path.to_path_buf();
    let bytes_owned = bytes.to_vec();
    let config = config.clone();
    crate::tools::workspace_root::spawn_blocking(move || {
        write_all_bytes_blocking(&[(path_owned, bytes_owned)], Some(&config))
    })
    .await?
}

/// Synchronous counterpart of [`write_bytes_atomic_checked`] for callers already
/// running inside a `spawn_blocking` worker (`screen_capture` / `computer_screen`).
pub(crate) fn write_bytes_atomic_checked_blocking(
    path: &Path,
    bytes: &[u8],
    config: &SafetyConfig,
) -> Result<()> {
    write_all_bytes_blocking(&[(path.to_path_buf(), bytes.to_vec())], Some(config))
}

/// Delete a file through its pinned, re-validated parent directory
/// (`unlinkat`), so a directory swapped after validation cannot redirect the
/// unlink outside the workspace. Non-Unix: path-based `remove_file`.
async fn remove_file_checked(path: &str, config: &SafetyConfig) -> Result<()> {
    let path = path.to_string();
    let config = config.clone();
    crate::tools::workspace_root::spawn_blocking(move || -> Result<()> {
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            use std::os::unix::io::AsRawFd;
            let (dir, name) = tool_path_validator(&config)
                .open_parent_dir_for_unlink(&path)
                .map_err(|e| anyhow::anyhow!(e))?;
            let c_name = std::ffi::CString::new(name.as_bytes())?;
            // SAFETY: single NUL-terminated component, live directory fd.
            // Flags 0 = never removes a directory.
            if unsafe { libc::unlinkat(dir.as_raw_fd(), c_name.as_ptr(), 0) } != 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            Ok(())
        }
        #[cfg(not(unix))]
        {
            tool_path_validator(&config)
                .validate_for_unlink(&path)
                .map_err(|e| anyhow::anyhow!(e))?;
            std::fs::remove_file(&path)?;
            Ok(())
        }
    })
    .await?
}

#[cfg(all(test, unix))]
static FAIL_RENAME_FOR: OnceLock<Mutex<Vec<PathBuf>>> = OnceLock::new();

/// Test hook: make the commit-phase `renameat` for `path` fail, to exercise
/// the rollback path deterministically.
#[cfg(all(test, unix))]
pub(crate) fn inject_rename_failure_for_tests(path: &Path) {
    FAIL_RENAME_FOR
        .get_or_init(|| Mutex::new(Vec::new()))
        .lock()
        .unwrap()
        .push(path.to_path_buf());
}

#[cfg(unix)]
fn rename_should_fail_for_tests(_path: &Path) -> bool {
    #[cfg(test)]
    {
        if let Some(lock) = FAIL_RENAME_FOR.get() {
            if let Ok(guard) = lock.lock() {
                return guard.iter().any(|p| p == _path);
            }
        }
    }
    false
}

/// What was at a target before the batch, for rollback.
#[cfg(unix)]
enum PreImage {
    Missing,
    Bytes(Vec<u8>),
    /// The target was a symlink (renameat replaces the link itself).
    Symlink(std::ffi::CString),
}

#[cfg(unix)]
struct PinnedTarget {
    dir: std::fs::File,
    name: std::ffi::CString,
    display: PathBuf,
    pre_image: PreImage,
    mode: Option<u32>,
}

#[cfg(unix)]
fn temp_name() -> std::ffi::CString {
    std::ffi::CString::new(format!(".sw-{}.tmp", uuid::Uuid::new_v4().simple()))
        .expect("generated name has no NUL")
}

/// Capture a target's pre-image relative to its pinned directory. The final
/// component is opened `O_NOFOLLOW|O_NONBLOCK`: a symlink is recorded as a
/// symlink (never read through), and a FIFO/device/directory is refused.
#[cfg(unix)]
fn capture_pre_image(
    dir: &std::fs::File,
    name: &std::ffi::CStr,
    display: &Path,
) -> Result<(PreImage, Option<u32>)> {
    use std::io::Read;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::io::{AsRawFd, FromRawFd};
    // SAFETY: NUL-terminated single component, live directory descriptor.
    let fd = unsafe {
        libc::openat(
            dir.as_raw_fd(),
            name.as_ptr(),
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        let err = std::io::Error::last_os_error();
        if err.kind() == std::io::ErrorKind::NotFound {
            return Ok((PreImage::Missing, None));
        }
        if err.raw_os_error() == Some(libc::ELOOP) {
            let mut buf = vec![0u8; libc::PATH_MAX as usize];
            // SAFETY: buffer length passed matches the allocation.
            let n = unsafe {
                libc::readlinkat(
                    dir.as_raw_fd(),
                    name.as_ptr(),
                    buf.as_mut_ptr() as *mut libc::c_char,
                    buf.len(),
                )
            };
            if n < 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            buf.truncate(n as usize);
            // Carry the link target's mode over, as the path-based write did.
            let mode = std::fs::metadata(display)
                .ok()
                .map(|m| m.permissions().mode());
            return Ok((PreImage::Symlink(std::ffi::CString::new(buf)?), mode));
        }
        return Err(err.into());
    }
    // SAFETY: the new descriptor is owned exactly once by the File.
    let mut file = unsafe { std::fs::File::from_raw_fd(fd) };
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(anyhow::anyhow!(
            crate::safety::path_validator::not_regular_error(display, &meta)
        ));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok((PreImage::Bytes(bytes), Some(meta.permissions().mode())))
}

/// Create `tmp` in the pinned directory (`O_CREAT|O_EXCL|O_NOFOLLOW`), write,
/// apply `mode`, fsync.
#[cfg(unix)]
fn stage_temp(
    dir: &std::fs::File,
    tmp: &std::ffi::CStr,
    bytes: &[u8],
    mode: Option<u32>,
) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::io::{AsRawFd, FromRawFd};
    // SAFETY: NUL-terminated single component, live directory descriptor.
    let fd = unsafe {
        libc::openat(
            dir.as_raw_fd(),
            tmp.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            0o600 as libc::c_uint,
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: the new descriptor is owned exactly once by the File.
    let mut file = unsafe { std::fs::File::from_raw_fd(fd) };
    let result = (|| {
        file.write_all(bytes)?;
        if let Some(mode) = mode {
            file.set_permissions(std::fs::Permissions::from_mode(mode & 0o7777))?;
        }
        file.sync_all()
    })();
    if result.is_err() {
        unlink_at(dir, tmp);
    }
    result
}

#[cfg(unix)]
fn unlink_at(dir: &std::fs::File, name: &std::ffi::CStr) {
    use std::os::unix::io::AsRawFd;
    // SAFETY: NUL-terminated single component, live directory descriptor.
    unsafe {
        libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), 0);
    }
}

#[cfg(unix)]
fn rename_at(
    dir: &std::fs::File,
    from: &std::ffi::CStr,
    to: &std::ffi::CStr,
) -> std::io::Result<()> {
    use std::os::unix::io::AsRawFd;
    // SAFETY: both names are single components resolved against the same
    // pinned directory; renameat replaces a destination symlink itself,
    // never its target.
    if unsafe { libc::renameat(dir.as_raw_fd(), from.as_ptr(), dir.as_raw_fd(), to.as_ptr()) } != 0
    {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// Best-effort restore of one target's pre-image, relative to its pinned dir.
#[cfg(unix)]
fn restore_pre_image(target: &PinnedTarget) {
    use std::os::unix::io::AsRawFd;
    match &target.pre_image {
        PreImage::Missing => unlink_at(&target.dir, &target.name),
        PreImage::Bytes(bytes) => {
            let tmp = temp_name();
            if stage_temp(&target.dir, &tmp, bytes, target.mode).is_ok()
                && rename_at(&target.dir, &tmp, &target.name).is_err()
            {
                unlink_at(&target.dir, &tmp);
            }
        }
        PreImage::Symlink(link) => {
            let tmp = temp_name();
            // SAFETY: NUL-terminated strings, live directory descriptor.
            let ok =
                unsafe { libc::symlinkat(link.as_ptr(), target.dir.as_raw_fd(), tmp.as_ptr()) }
                    == 0;
            if ok && rename_at(&target.dir, &tmp, &target.name).is_err() {
                unlink_at(&target.dir, &tmp);
            }
        }
    }
}

#[cfg(unix)]
fn write_all_blocking(files: &[(PathBuf, String)], config: Option<&SafetyConfig>) -> Result<()> {
    let byte_files: Vec<(PathBuf, Vec<u8>)> = files
        .iter()
        .map(|(p, s)| (p.clone(), s.as_bytes().to_vec()))
        .collect();
    write_all_bytes_blocking(&byte_files, config)
}

#[cfg(unix)]
fn write_all_bytes_blocking(
    files: &[(PathBuf, Vec<u8>)],
    config: Option<&SafetyConfig>,
) -> Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let validator = config.map(tool_path_validator);

    // Phase 0: pin every parent directory (creating missing ones) and
    // capture pre-images. Nothing is modified except creating directories
    // that the policy check already approved.
    let mut targets: Vec<PinnedTarget> = Vec::with_capacity(files.len());
    for (path, _) in files {
        let (dir, name) = match &validator {
            Some(v) => v
                .open_parent_dir(&path.to_string_lossy(), true)
                .map_err(|e| anyhow::anyhow!(e))?,
            None => crate::safety::path_validator::open_parent_dir_fd(path, true, &|_| Ok(()))
                .map_err(|e| anyhow::anyhow!(e))?,
        };
        let name = std::ffi::CString::new(name.as_bytes())?;
        let (pre_image, mode) = capture_pre_image(&dir, &name, path)?;
        targets.push(PinnedTarget {
            dir,
            name,
            display: path.clone(),
            pre_image,
            mode,
        });
    }

    // Phase 1: stage every replacement in a temp file in its pinned dir.
    let mut staged: Vec<std::ffi::CString> = Vec::with_capacity(files.len());
    for (target, (_, content_bytes)) in targets.iter().zip(files) {
        let tmp = temp_name();
        if let Err(e) = stage_temp(&target.dir, &tmp, content_bytes, target.mode) {
            for (t, s) in targets.iter().zip(&staged) {
                unlink_at(&t.dir, s);
            }
            return Err(anyhow::anyhow!(
                "Failed to stage atomic write to {}: {}",
                target.display.display(),
                e
            ));
        }
        staged.push(tmp);
    }

    // Phase 2: renameat them all; roll back earlier renames on failure.
    for (idx, (target, tmp)) in targets.iter().zip(&staged).enumerate() {
        let result = if rename_should_fail_for_tests(&target.display) {
            Err(std::io::Error::other("injected rename failure"))
        } else {
            rename_at(&target.dir, tmp, &target.name)
        };
        if let Err(e) = result {
            for (t, s) in targets.iter().zip(&staged).skip(idx) {
                unlink_at(&t.dir, s);
            }
            for t in targets.iter().take(idx) {
                restore_pre_image(t);
            }
            return Err(anyhow::anyhow!(
                "Failed to persist atomic write to {}: {} (rolled back {} earlier file(s))",
                target.display.display(),
                e,
                idx
            ));
        }
    }
    // Make the renames durable; best effort (not every fs supports it).
    for t in &targets {
        let _ = t.dir.sync_all();
    }
    Ok(())
}

#[cfg(any(not(unix), test))]
enum PortablePreImage {
    /// Target path did not exist before the batch (`ErrorKind::NotFound`);
    /// rollback removes the newly persisted file.
    Absent,
    /// Target existed as a readable single-link regular file; rollback restores
    /// its exact pre-image bytes.
    Bytes(Vec<u8>),
    /// Target is an existing directory (`persist` over a directory fails and
    /// rollback must never `remove_file` it).
    ExistingDirectory,
}

#[cfg(any(not(unix), test))]
fn write_all_portable_blocking_with_cap(
    files: &[(PathBuf, String)],
    pre_image_limit: u64,
) -> Result<()> {
    let byte_files: Vec<(PathBuf, Vec<u8>)> = files
        .iter()
        .map(|(p, s)| (p.clone(), s.as_bytes().to_vec()))
        .collect();
    write_all_bytes_portable_blocking_with_cap(&byte_files, pre_image_limit)
}

#[cfg(any(not(unix), test))]
fn write_all_bytes_portable_blocking_with_cap(
    files: &[(PathBuf, Vec<u8>)],
    pre_image_limit: u64,
) -> Result<()> {
    // Capture pre-images up front so a mid-batch persist failure can roll back.
    // Distinguish genuine `NotFound` from any existing file whose pre-image
    // cannot be read (symlink/reparse point, `nlink != 1`, oversize, or
    // permission error), aborting the batch before mutating anything so
    // rollback never deletes an unreadable existing file.
    let mut pre_images: Vec<(PathBuf, PortablePreImage)> = Vec::with_capacity(files.len());
    for (path, _) in files {
        let pre_image = match std::fs::symlink_metadata(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => PortablePreImage::Absent,
            Err(e) => {
                return Err(anyhow::Error::from(e).context(format!(
                    "Failed to inspect target metadata before atomic batch write: {}",
                    path.display()
                )));
            }
            Ok(meta) if meta.file_type().is_dir() => PortablePreImage::ExistingDirectory,
            Ok(_) => {
                let bytes =
                    read_regular_single_link_bytes_capped(path, pre_image_limit).with_context(
                        || {
                            format!(
                                "Refusing atomic batch write because existing pre-image could not be captured: {}",
                                path.display()
                            )
                        },
                    )?;
                PortablePreImage::Bytes(bytes)
            }
        };
        pre_images.push((path.clone(), pre_image));
    }

    // Phase 1: stage every replacement in a temp file in the target dir.
    let mut staged: Vec<(NamedTempFile, PathBuf)> = Vec::with_capacity(files.len());
    for (path, content_bytes) in files {
        let parent = path
            .parent()
            .ok_or_else(|| anyhow::anyhow!("Invalid file path (no parent)"))?;
        std::fs::create_dir_all(parent)?;
        let mut temp = NamedTempFile::new_in(parent)?;
        temp.write_all(content_bytes)?;
        staged.push((temp, path.clone()));
    }

    // Phase 2: persist them all; roll back earlier persists on failure.
    for (idx, (temp, path)) in staged.into_iter().enumerate() {
        if let Err(e) = temp.persist(&path) {
            for (rb_path, pre_image) in pre_images.iter().take(idx) {
                match pre_image {
                    PortablePreImage::Bytes(bytes) => {
                        let _ = crate::session::checkpoint::write_bytes_atomically(
                            rb_path, bytes, 0o600,
                        );
                    }
                    PortablePreImage::Absent => {
                        let _ = std::fs::remove_file(rb_path);
                    }
                    PortablePreImage::ExistingDirectory => {}
                }
            }
            return Err(anyhow::anyhow!(
                "Failed to persist atomic write to {}: {} (rolled back {} earlier file(s))",
                path.display(),
                e,
                idx
            ));
        }
    }
    Ok(())
}

#[cfg(not(unix))]
fn write_all_blocking(files: &[(PathBuf, String)], _config: Option<&SafetyConfig>) -> Result<()> {
    write_all_portable_blocking_with_cap(files, MAX_READ_SIZE)
}

#[cfg(not(unix))]
fn write_all_bytes_blocking(
    files: &[(PathBuf, Vec<u8>)],
    config: Option<&SafetyConfig>,
) -> Result<()> {
    if let Some(cfg) = config {
        for (path, _) in files {
            validate_tool_path_for_write(&path.to_string_lossy(), cfg)?;
        }
    }
    write_all_bytes_portable_blocking_with_cap(files, MAX_READ_SIZE)
}

/// Refuse to rewrite a file whose bytes are not valid UTF-8.
///
/// The edit pipeline decodes via `String::from_utf8_lossy`; writing the lossy
/// view back would replace every invalid byte with U+FFFD and silently corrupt
/// binary (or otherwise-encoded) files. Better to fail loudly.
fn ensure_valid_utf8(bytes: &[u8], path: &str, tool: &str) -> Result<()> {
    if std::str::from_utf8(bytes).is_err() {
        return Err(ToolError::Execution {
            name: tool.to_string(),
            message: format!(
                "Refusing to modify {}: the file is not valid UTF-8 (binary or another \
                 encoding). Editing it through a lossy decode would corrupt its contents. \
                 If a full overwrite of a non-text file is truly intended, delete it first.",
                path
            ),
        }
        .into());
    }
    Ok(())
}

/// Shared leading/trailing line counts and changed old-line span between `old_str` and `new_str`.
/// Returns `(prefix_lines, suffix_lines, changed_old_line_count, changed_old_bytes)`.
fn edit_line_diff_span(old_str: &str, new_str: &str) -> (usize, usize, usize, usize) {
    let old_lines: Vec<&str> = old_str.lines().collect();
    let new_lines: Vec<&str> = new_str.lines().collect();
    let mut prefix = 0;
    while prefix < old_lines.len()
        && prefix < new_lines.len()
        && old_lines[prefix] == new_lines[prefix]
    {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < old_lines.len().saturating_sub(prefix)
        && suffix < new_lines.len().saturating_sub(prefix)
        && old_lines[old_lines.len() - 1 - suffix] == new_lines[new_lines.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let changed_slice = &old_lines[prefix..old_lines.len() - suffix];
    let changed_bytes: usize = changed_slice.iter().map(|line| line.len() + 1).sum();
    (prefix, suffix, changed_slice.len(), changed_bytes)
}

/// Exempt genuinely tiny micro-files from the >85% whole-file replacement guard:
/// - Files of 1..=4 lines and <= 256 bytes (where including 1 surrounding context
///   line on a 2-line function like `def answer():\n    return 1\n` is 96% of the file).
/// - Files of 5..=8 lines and <= 256 bytes when `old_str`/`new_str` preserve surrounding
///   context lines so the actually-mutated lines cover <= 85% of the file (while still
///   rejecting true whole-file rewrites that replace every line).
fn is_exempt_micro_file_edit(content: &str, old_str: &str, new_str: &str) -> bool {
    const TINY_FILE_MAX_LINES: usize = 4;
    const MICRO_FILE_MAX_LINES: usize = 8;
    const MICRO_FILE_MAX_BYTES: usize = 256;

    if content.len() > MICRO_FILE_MAX_BYTES {
        return false;
    }
    let line_count = content.lines().count();
    if line_count <= TINY_FILE_MAX_LINES {
        return true;
    }
    if line_count > MICRO_FILE_MAX_LINES {
        return false;
    }

    let (prefix, suffix, _changed_lines, changed_bytes) = edit_line_diff_span(old_str, new_str);
    if prefix + suffix == 0 {
        return false;
    }
    (changed_bytes as f64 / content.len() as f64) <= 0.85
}

#[cfg(test)]
mod micro_file_edit_tests {
    use super::*;

    fn permissive_dir_safety(root: &Path) -> SafetyConfig {
        SafetyConfig {
            allowed_paths: vec![format!("{}/**", root.display())],
            denied_paths: Vec::new(),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn slq_two_line_answer_edit_succeeds_and_preserves_trailing_newline() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let calc = root.join("calculator.py");
        std::fs::write(&calc, "def answer():\n    return 1\n").unwrap();

        let tool = FileEdit::with_safety_config(permissive_dir_safety(&root));
        let res = tool
            .execute(serde_json::json!({
                "path": calc.to_string_lossy(),
                "old_str": "def answer():\n    return 1",
                "new_str": "def answer():\n    return 2"
            }))
            .await
            .expect("2-line SLQ controlled edit with 1 context line must succeed");
        assert_eq!(res["success"], true);
        assert_eq!(
            std::fs::read(&calc).unwrap(),
            b"def answer():\n    return 2\n",
            "trailing newline must be preserved"
        );
    }

    #[tokio::test]
    async fn practical_python_two_line_add_edit_succeeds_and_preserves_trailing_newline() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let calc = root.join("calculator.py");
        std::fs::write(&calc, "def add(left, right):\n    return left - right\n").unwrap();

        let tool = FileEdit::with_safety_config(permissive_dir_safety(&root));
        let res = tool
            .execute(serde_json::json!({
                "path": calc.to_string_lossy(),
                "old_str": "def add(left, right):\n    return left - right",
                "new_str": "def add(left, right):\n    return left + right"
            }))
            .await
            .expect("2-line Practical Python repair edit must succeed");
        assert_eq!(res["success"], true);
        assert_eq!(
            std::fs::read(&calc).unwrap(),
            b"def add(left, right):\n    return left + right\n",
            "trailing newline must be preserved"
        );
    }

    #[tokio::test]
    async fn six_line_micro_file_context_preserving_edit_succeeds() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let clamp = root.join("clamp.py");
        let initial = "def clamp(val, lo, hi):\n    if val < lo:\n        return lo\n    if val > hi:\n        return lo\n    return val\n";
        std::fs::write(&clamp, initial).unwrap();

        let tool = FileEdit::with_safety_config(permissive_dir_safety(&root));
        let res = tool
            .execute(serde_json::json!({
                "path": clamp.to_string_lossy(),
                "old_str": "def clamp(val, lo, hi):\n    if val < lo:\n        return lo\n    if val > hi:\n        return lo\n    return val",
                "new_str": "def clamp(val, lo, hi):\n    if val < lo:\n        return lo\n    if val > hi:\n        return hi\n    return val"
            }))
            .await
            .expect("6-line micro-file edit disambiguating duplicate line via context must succeed");
        assert_eq!(res["success"], true);
        assert_eq!(
            std::fs::read_to_string(&clamp).unwrap(),
            "def clamp(val, lo, hi):\n    if val < lo:\n        return lo\n    if val > hi:\n        return hi\n    return val\n"
        );
    }

    #[tokio::test]
    async fn large_multiline_whole_file_edit_is_still_rejected_with_narrow_edit_hint() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let large = root.join("module.py");
        let lines: Vec<String> = (1..=20)
            .map(|i| format!("def helper_{i}(x):\n    return x + {i}"))
            .collect();
        let original = format!("{}\n", lines.join("\n"));
        std::fs::write(&large, &original).unwrap();

        let old_whole = lines.join("\n");
        let mut new_lines = lines.clone();
        new_lines[10] = "def helper_11(x):\n    return x * 11".to_string();
        let new_whole = new_lines.join("\n");

        let tool = FileEdit::with_safety_config(permissive_dir_safety(&root));
        let err = tool
            .execute(serde_json::json!({
                "path": large.to_string_lossy(),
                "old_str": old_whole,
                "new_str": new_whole
            }))
            .await
            .expect_err("large multi-line whole-file file_edit must still be rejected")
            .to_string();

        assert!(
            err.contains("file_edit rejected: old_str matches"),
            "must preserve rejection prefix: {err}"
        );
        assert!(
            err.contains("Keep using file_edit with a narrower old_str"),
            "must include actionable narrow-edit guidance: {err}"
        );
        assert_eq!(
            std::fs::read_to_string(&large).unwrap(),
            original,
            "rejected edit must leave file untouched"
        );
    }
}

#[cfg(test)]
mod shard_r2_t1_t6_tests {
    use super::*;

    #[tokio::test]
    async fn t1_read_line_slice_bounds_single_line_and_total_scanned_bytes() {
        let dir = tempfile::tempdir().unwrap();

        // 1. Oversized newline-free file on `line_range: [1, 1]` fails fast at `max_single_line_bytes`.
        let no_nl = dir.path().join("no_newline.bin");
        std::fs::write(&no_nl, vec![b'a'; 128 * 1024]).unwrap();
        let f1 = std::fs::File::open(&no_nl).unwrap();
        let err_single = read_line_slice_with_caps(f1, 1, 1, 1024 * 1024, 32 * 1024)
            .await
            .expect_err(
                "oversized newline-free line must fail closed without buffering whole file",
            );
        assert!(
            err_single.to_string().contains("oversized single line"),
            "{err_single}"
        );

        // 2. Total scanned-byte budget stops before scanning past `max_total_scanned_bytes`.
        let many_lines = dir.path().join("many_lines.txt");
        let chunk = format!("{}\n", "x".repeat(1023)); // 1024 bytes/line
        std::fs::write(&many_lines, chunk.repeat(100)).unwrap(); // 100 KiB total
        let f2 = std::fs::File::open(&many_lines).unwrap();
        let err_budget = read_line_slice_with_caps(f2, 90, 95, 32 * 1024, 16 * 1024)
            .await
            .expect_err("line_range exceeding total scan budget must fail closed");
        assert!(
            err_budget.to_string().contains("scanned-byte budget"),
            "{err_budget}"
        );

        // 3. Early slice `[1, 5]` within budget succeeds and reports `reached_eof == false`.
        let f3 = std::fs::File::open(&many_lines).unwrap();
        let (selected, scanned, _lossy, reached_eof, _) =
            read_line_slice_with_caps(f3, 1, 5, 32 * 1024, 16 * 1024)
                .await
                .expect("bounded early slice must succeed");
        assert_eq!(selected.len(), 5);
        assert_eq!(scanned, 5);
        assert!(!reached_eof);
    }

    #[tokio::test]
    async fn t6_directory_tree_enforces_depth_and_entry_caps_and_reports_entries_omitted() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        for idx in 0..12 {
            std::fs::write(root.join(format!("f_{idx:02}.txt")), "ok").unwrap();
        }
        let safety = SafetyConfig {
            allowed_paths: vec![format!("{}/**", root.display())],
            denied_paths: Vec::new(),
            ..Default::default()
        };
        let tool = DirectoryTree::with_safety_config(safety);

        let capped = tool
            .execute(serde_json::json!({
                "path": root.to_string_lossy(),
                "max_depth": 999,
                "max_entries": 5
            }))
            .await
            .expect("directory_tree must succeed");
        assert_eq!(capped["max_depth"], MAX_DIRECTORY_TREE_DEPTH);
        assert_eq!(capped["max_entries"], 5);
        assert_eq!(capped["truncated"], true);
        assert_eq!(capped["entries_omitted"], 7);
        assert_eq!(capped["total"], 6); // root + 5 kept entries
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn read_to_string_capped_reads_absolute_state_files_when_cwd_or_workspace_is_deleted() {
        let state_dir = tempfile::tempdir().unwrap();
        let canon_state_dir = state_dir.path().canonicalize().unwrap();
        let resources_json = canon_state_dir.join("resources.json");
        std::fs::write(&resources_json, "{\"resources\":[]}\n").unwrap();

        let sym_dir = canon_state_dir.join("sym_sub");
        let real_sub = canon_state_dir.join("real_sub");
        std::fs::create_dir_all(&real_sub).unwrap();
        std::fs::write(real_sub.join("secret.json"), "{}\n").unwrap();
        std::os::unix::fs::symlink(&real_sub, &sym_dir).unwrap();

        // 1. Deleted process current working directory (`current_dir()` returns ENOENT, so
        //    `workspace_root::current_path()` falls back to `"."`, normalizing to `""`).
        let doomed_cwd = tempfile::tempdir().unwrap();
        let doomed_path = doomed_cwd.path().to_path_buf();
        {
            let _cwd = crate::test_support::CwdGuard::enter(&doomed_path);
            drop(doomed_cwd);
            let loaded =
                read_to_string_capped(&resources_json, 1024 * 1024).expect("read resources.json");
            assert_eq!(loaded, "{\"resources\":[]}\n");
            // Intermediate symlink hop MUST still fail closed!
            assert!(
                read_to_string_capped(&sym_dir.join("secret.json"), 1024 * 1024).is_err(),
                "intermediate symlink hop must still fail closed under deleted cwd"
            );
        }

        // 2. Non-existent pinned `WorkspaceRoot` that happens to be an ancestor or unrelated root.
        let missing_ws =
            crate::tools::workspace_root::WorkspaceRoot::fixed(canon_state_dir.join("missing_ws"));
        crate::tools::workspace_root::scope(missing_ws, async {
            let loaded = read_to_string_capped(&resources_json, 1024 * 1024)
                .expect("read absolute state file with uncreated workspace root");
            assert_eq!(loaded, "{\"resources\":[]}\n");
            assert!(read_to_string_capped(&sym_dir.join("secret.json"), 1024 * 1024).is_err());
        })
        .await;
    }

    #[tokio::test]
    async fn w46_file_mutations_report_updated_total_lines_for_readback() {
        let dir = tempfile::tempdir().unwrap();
        let root = crate::tools::workspace_root::WorkspaceRoot::fixed(dir.path().to_path_buf());
        crate::tools::workspace_root::scope(root, async {
            let safety = crate::config::SafetyConfig {
                allowed_paths: vec!["./**".to_string()],
                ..Default::default()
            };

            let fw = FileWrite::with_safety_config(safety.clone());
            let w_res = fw
                .execute(serde_json::json!({
                    "path": "checkout.py",
                    "content": "from discount import discount_cents\n\ndef final_total_cents(subtotal_cents: int, tax_cents: int) -> int:\n    return subtotal_cents + tax_cents\n"
                }))
                .await
                .unwrap();
            assert_eq!(w_res["total_lines"], 4);

            let fe = FileEdit::with_safety_config(safety.clone());
            let e_res = fe
                .execute(serde_json::json!({
                    "path": "checkout.py",
                    "old_str": "    return subtotal_cents + tax_cents",
                    "new_str": "    discount = discount_cents(subtotal_cents)\n    return (subtotal_cents - discount) + tax_cents"
                }))
                .await
                .unwrap();
            assert_eq!(e_res["total_lines"], 5);

            let fme = FileMultiEdit::with_safety_config(safety);
            let me_res = fme
                .execute(serde_json::json!({
                    "edits": [{
                        "path": "checkout.py",
                        "old_str": "    return (subtotal_cents - discount) + tax_cents",
                        "new_str": "    total = (subtotal_cents - discount) + tax_cents\n    return total"
                    }]
                }))
                .await
                .unwrap();
            assert_eq!(
                me_res["total_lines_by_file"]
                    .as_object()
                    .unwrap()
                    .values()
                    .next()
                    .unwrap(),
                6
            );
        })
        .await;
    }
}

#[cfg(test)]
#[path = "../../tests/unit/tools/file/file_test.rs"]
mod tests;
