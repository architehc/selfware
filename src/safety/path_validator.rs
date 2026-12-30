//! Shared path validation logic for safety checks.

use crate::config::SafetyConfig;
use crate::errors::{Result, SafetyError, SelfwareError};
use crate::safety::checker::{normalize_path, to_glob_form};
use std::path::{Path, PathBuf};

/// ELOOP errno value (symlink encountered with O_NOFOLLOW).
#[cfg(target_os = "linux")]
const ELOOP: i32 = 40;
#[cfg(target_os = "macos")]
const ELOOP: i32 = 62;
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
const ELOOP: i32 = -1;

/// O_NOFOLLOW flag value for OpenOptions::custom_flags.
#[cfg(target_os = "linux")]
const O_NOFOLLOW: i32 = 0o0400000;
#[cfg(target_os = "macos")]
const O_NOFOLLOW: i32 = 0x0100;
#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
const O_NOFOLLOW: i32 = libc::O_NOFOLLOW;

/// Atomically open a path with O_NOFOLLOW to prevent TOCTOU symlink races.
/// Returns the real path of the opened file descriptor.
///
/// The open is `O_NONBLOCK`: validation must never hang on a FIFO (an
/// `O_RDONLY` open of a FIFO with no writer blocks forever). The descriptor
/// is only used to resolve the real path and is dropped immediately; the
/// I/O layer re-opens through [`PathValidator::open_regular_file`] /
/// [`open_parent_dir_fd`] and rejects non-regular files there.
#[cfg(unix)]
pub(crate) fn open_nofollow_and_resolve(path: &Path) -> std::io::Result<PathBuf> {
    use std::os::unix::fs::OpenOptionsExt;

    let fd = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)?;
    fd_real_path(&fd, path)
}

#[cfg(not(unix))]
pub(crate) fn open_nofollow_and_resolve(path: &Path) -> std::io::Result<PathBuf> {
    path.canonicalize()
}

#[cfg(test)]
thread_local! {
    /// Test hook to simulate descriptor-path resolution failure (missing
    /// `/proc/self/fd`, failed `F_GETPATH`, or `ErrorKind::Unsupported`).
    static FORCE_FD_REAL_PATH_ERROR: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Resolve the real (symlink-free) path of an open descriptor strictly from the
/// OS file descriptor/handle itself (never falling back to `path.canonicalize()`).
///
/// Linux: `/proc/self/fd/N`; macOS: `F_GETPATH`. Both describe the object the
/// descriptor actually refers to, so a path swapped after the open cannot
/// change the answer. Fails closed if descriptor resolution is unavailable.
#[cfg(unix)]
pub(crate) fn fd_real_path(file: &std::fs::File, _fallback: &Path) -> std::io::Result<PathBuf> {
    #[cfg(test)]
    if FORCE_FD_REAL_PATH_ERROR.with(std::cell::Cell::get) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "simulated descriptor path resolution failure",
        ));
    }

    use std::os::unix::io::AsRawFd;
    let raw_fd = file.as_raw_fd();

    // Linux: resolve via /proc/self/fd which is atomic.
    let fd_path = format!("/proc/self/fd/{raw_fd}");
    if let Ok(resolved) = std::fs::read_link(&fd_path) {
        return Ok(resolved);
    }

    // macOS: use F_GETPATH to resolve fd to path atomically (no TOCTOU).
    #[cfg(target_os = "macos")]
    {
        let mut buf = vec![0u8; libc::PATH_MAX as usize];
        // SAFETY: F_GETPATH writes at most MAXPATHLEN (== PATH_MAX) bytes
        // into `buf`, which is exactly that long; `raw_fd` is live for the
        // borrow of `file`.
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

/// Resolve the final path from the opened Windows handle. Unlike
/// `canonicalize(path)`, this cannot be redirected by swapping the pathname
/// after `File::open` returns.
#[cfg(windows)]
pub(crate) fn fd_real_path(file: &std::fs::File, _fallback: &Path) -> std::io::Result<PathBuf> {
    #[cfg(test)]
    if FORCE_FD_REAL_PATH_ERROR.with(std::cell::Cell::get) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "simulated descriptor path resolution failure",
        ));
    }

    use std::os::windows::ffi::OsStringExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::GetFinalPathNameByHandleW;

    let handle = file.as_raw_handle() as windows_sys::Win32::Foundation::HANDLE;
    // SAFETY: the handle is live and owned by `file`; a null output buffer
    // asks Windows for the required UTF-16 size.
    let required = unsafe { GetFinalPathNameByHandleW(handle, std::ptr::null_mut(), 0, 0) };
    if required == 0 {
        return Err(std::io::Error::last_os_error());
    }
    let mut buffer = vec![0u16; required as usize + 1];
    // SAFETY: `buffer` is writable for the supplied length and `handle`
    // remains live throughout the call.
    let written =
        unsafe { GetFinalPathNameByHandleW(handle, buffer.as_mut_ptr(), buffer.len() as u32, 0) };
    if written == 0 {
        return Err(std::io::Error::last_os_error());
    }
    buffer.truncate(written as usize);

    // Keep Windows' verbatim `\\?\` form. `std::fs::canonicalize` uses the
    // same representation, so descriptor paths remain comparable with the
    // canonical repository root and retain their exact UNC/drive semantics.
    Ok(PathBuf::from(std::ffi::OsString::from_wide(&buffer)))
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn fd_real_path(_file: &std::fs::File, _fallback: &Path) -> std::io::Result<PathBuf> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "cannot resolve file descriptor path on this platform",
    ))
}

/// Refusal for a path that exists but is not a regular file (FIFO, socket,
/// device, directory). Reading a FIFO blocks forever; writing through a
/// device node is never what a file tool means.
pub(crate) fn not_regular_error(path: &Path, meta: &std::fs::Metadata) -> SelfwareError {
    let ft = meta.file_type();
    let kind = if ft.is_dir() {
        "a directory"
    } else {
        #[cfg(unix)]
        {
            use std::os::unix::fs::FileTypeExt;
            if ft.is_fifo() {
                "a FIFO (named pipe)"
            } else if ft.is_socket() {
                "a socket"
            } else if ft.is_block_device() || ft.is_char_device() {
                "a device node"
            } else {
                "not a regular file"
            }
        }
        #[cfg(not(unix))]
        {
            "not a regular file"
        }
    };
    SelfwareError::Safety(SafetyError::BlockedPath {
        path: format!(
            "{} is {} — file tools only read and write regular files",
            path.display(),
            kind
        ),
    })
}

#[cfg(test)]
thread_local! {
    /// Test hook fired between lexical validation and the descriptor open,
    /// i.e. inside the race window the descriptor re-check exists to close.
    static AFTER_LEXICAL_VALIDATE: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        std::cell::RefCell::new(None);
}

#[cfg(all(test, unix))]
pub(crate) fn set_after_lexical_validate_hook(hook: Box<dyn FnOnce()>) {
    AFTER_LEXICAL_VALIDATE.with(|h| *h.borrow_mut() = Some(hook));
}

#[cfg(test)]
fn run_after_lexical_validate_hook() {
    if let Some(hook) = AFTER_LEXICAL_VALIDATE.with(|h| h.borrow_mut().take()) {
        hook();
    }
}

/// A regular file opened for reading whose descriptor's real path passed
/// the same policy check as the lexical path. Read from `file`, never by
/// re-opening `real_path`: the path is informational only.
#[derive(Debug)]
pub struct ValidatedFile {
    pub file: std::fs::File,
    pub real_path: PathBuf,
}

/// Open `dir` as a directory descriptor (following symlinks; the caller
/// validates the descriptor's real path).
#[cfg(unix)]
fn open_dir(dir: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_CLOEXEC)
        .open(dir)
}

/// `openat(dirfd, name, O_DIRECTORY|O_NOFOLLOW)`: descend exactly one
/// component relative to a pinned directory, refusing a symlink.
#[cfg(unix)]
fn openat_dir_nofollow(
    dir: &std::fs::File,
    name: &std::ffi::OsStr,
) -> std::io::Result<std::fs::File> {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::io::{AsRawFd, FromRawFd};
    let c_name = std::ffi::CString::new(name.as_bytes())?;
    // SAFETY: `c_name` is a valid NUL-terminated single component and `dir`
    // owns a live descriptor for the duration of the call.
    let fd = unsafe {
        libc::openat(
            dir.as_raw_fd(),
            c_name.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: the new descriptor is owned exactly once by the File.
    Ok(unsafe { std::fs::File::from_raw_fd(fd) })
}

/// Open (optionally creating) the parent directory of `target` as a pinned
/// descriptor for fd-relative I/O, and prove it is still an allowed location.
///
/// * The deepest existing ancestor is opened and its real path — together
///   with the not-yet-existing tail — is passed to `check` BEFORE any
///   directory is created, so a swapped ancestor never gets directories
///   created under it.
/// * Missing components are created with `mkdirat` and entered with
///   `openat(O_DIRECTORY|O_NOFOLLOW)` relative to the previous descriptor,
///   so a symlink planted mid-walk is refused rather than followed.
/// * The final directory's real path (from the descriptor, not the path)
///   joined with the file name is passed to `check` again.
///
/// This is the portable equivalent of Linux `openat2(RESOLVE_BENEATH)` /
/// macOS `O_NOFOLLOW_ANY`: instead of forbidding every symlink on the way
/// (which would break legitimately symlinked workspaces such as macOS
/// `/tmp -> /private/tmp`), it validates where the pinned descriptor really
/// is. Returns the directory descriptor and the target's final component;
/// every later `openat`/`renameat`/`unlinkat` against this descriptor lands
/// in the checked directory even if the path is swapped afterwards.
#[cfg(unix)]
pub(crate) fn open_parent_dir_fd(
    target: &Path,
    create: bool,
    check: &dyn Fn(&Path) -> Result<()>,
) -> Result<(std::fs::File, std::ffi::OsString)> {
    use std::path::Component;
    let name = match target.components().next_back() {
        Some(Component::Normal(n)) => n.to_os_string(),
        _ => {
            return Err(SelfwareError::Safety(
                SafetyError::PathCanonicalizationFailed {
                    path: target.display().to_string(),
                },
            ))
        }
    };
    if name
        .to_str()
        .is_some_and(|n| n.eq_ignore_ascii_case(".git"))
    {
        return Err(SelfwareError::Safety(SafetyError::BlockedPath {
            path: target.display().to_string(),
        }));
    }
    let parent = match target.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };

    // Find the deepest existing ancestor; collect the missing tail.
    const MAX_MISSING: usize = 128;
    let mut missing: Vec<std::ffi::OsString> = Vec::new();
    let mut cur = parent.clone();
    let anchor = loop {
        match open_dir(&cur) {
            Ok(f) => break f,
            Err(e) if create && e.kind() == std::io::ErrorKind::NotFound => {
                if missing.len() >= MAX_MISSING {
                    return Err(e.into());
                }
                match cur.components().next_back() {
                    Some(Component::Normal(n)) => missing.push(n.to_os_string()),
                    // `..`, `.` or a root in the missing tail cannot be
                    // created component-wise; refuse rather than guess.
                    _ => return Err(e.into()),
                }
                cur = match cur.parent() {
                    Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
                    _ => PathBuf::from("."),
                };
            }
            Err(e) => return Err(e.into()),
        }
    };
    missing.reverse();

    let anchor_real = fd_real_path(&anchor, &cur)?;
    let mut prospective = anchor_real;
    for comp in &missing {
        prospective.push(comp);
    }
    prospective.push(&name);
    check(&prospective)?;

    let mut dir = anchor;
    for comp in &missing {
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::io::AsRawFd;
        let c_comp = std::ffi::CString::new(comp.as_bytes()).map_err(std::io::Error::from)?;
        // SAFETY: single NUL-terminated component, live directory descriptor.
        let rc = unsafe { libc::mkdirat(dir.as_raw_fd(), c_comp.as_ptr(), 0o777) };
        if rc != 0 {
            let err = std::io::Error::last_os_error();
            if err.kind() != std::io::ErrorKind::AlreadyExists {
                return Err(err.into());
            }
        }
        dir = openat_dir_nofollow(&dir, comp)?;
    }

    let real_dir = fd_real_path(&dir, &parent)?;
    check(&real_dir.join(&name))?;
    Ok((dir, name))
}

/// Canonicalize a path and fail closed if the filesystem cannot resolve it.
fn canonicalize_or_fail(path: &Path) -> Result<PathBuf> {
    path.canonicalize().map_err(|_| {
        SelfwareError::Safety(SafetyError::PathCanonicalizationFailed {
            path: path.display().to_string(),
        })
    })
}

/// Resolve a path that does not yet exist by canonicalizing its deepest
/// existing ancestor and appending the missing components. This allows safe
/// validation of paths that will be created by tools like `file_write`.
///
/// Lexically collapse `.`/`..` components. `Path::components()` keeps
/// `ParentDir` entries and `resolve_missing_path` joins a lexical suffix onto
/// a canonical ancestor, so without this a path containing `..` escapes the
/// workspace while still string-matching the working-dir prefix.
fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            std::path::Component::CurDir => {}
            // pop() at the root returns false — `..` above root clamps at /.
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// One round of percent-decoding. `%` not followed by two hex digits is kept
/// literally (legit filenames like `100%.txt`). Escapes decoding to invalid
/// UTF-8 (overlong forms like `%c0%af`, a classic `/` smuggle) are rejected.
fn percent_decode_once(input: &str) -> Result<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    let mut changed = false;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push(h * 16 + l);
                i += 3;
                changed = true;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    if !changed {
        return Ok(input.to_string());
    }
    String::from_utf8(out).map_err(|_| {
        SelfwareError::Safety(SafetyError::PathInvalidEncoding {
            reason: "percent-escapes decode to invalid UTF-8 (overlong encoding?)".to_string(),
        })
    })
}

/// Encoding-evasion normalization, run BEFORE any other path check:
/// iterative percent-decode (cap 4 rounds so `%252f` → `%2f` → `/`),
/// backslash → slash, and rejection of all-dot components longer than two
/// (`....//` collapses to `..//` on PHP/Windows parsers). The validator then
/// sees the decoded form, so encoded traversal cannot bypass literal checks.
fn decode_path_escapes(path: &str) -> Result<String> {
    let mut current = path.to_string();
    for _ in 0..4 {
        let next = percent_decode_once(&current)?;
        if next == current {
            break;
        }
        current = next;
    }
    let normalized = current.replace('\\', "/");
    for component in normalized.split('/') {
        if component.len() > 2 && component.bytes().all(|b| b == b'.') {
            return Err(SelfwareError::Safety(SafetyError::PathInvalidEncoding {
                reason: format!("dot-overflow component '{component}'"),
            }));
        }
    }
    Ok(normalized)
}

fn resolve_missing_path(path: &Path) -> Result<PathBuf> {
    // Bound only unresolved ancestry work. Existing deep paths still use the
    // direct descriptor resolution; a missing thousand-component path must not
    // cause a platform-dependent unbounded sequence of filesystem probes.
    const MAX_UNRESOLVED_ANCESTORS: usize = 128;
    for ancestor in path.ancestors().take(MAX_UNRESOLVED_ANCESTORS) {
        match open_nofollow_and_resolve(ancestor) {
            Ok(real) => {
                let suffix = path
                    .strip_prefix(ancestor)
                    .map_err(|_| {
                        SelfwareError::Safety(SafetyError::PathCanonicalizationFailed {
                            path: path.display().to_string(),
                        })
                    })?
                    .iter()
                    .collect::<PathBuf>();
                // The suffix is joined LEXICALLY — `..` components in it are
                // never collapsed by the filesystem open above (only the
                // existing ancestor was opened). Without normalization,
                // `node_modules/.bin/../../../.aws/credentials` keeps its
                // `..`, passes the starts-with/glob allowed checks against
                // the working-dir prefix, and escapes the workspace.
                return Ok(normalize_lexical(&real.join(suffix)));
            }
            Err(e) if e.raw_os_error() == Some(ELOOP) => {
                // Symlink in the existing portion — let the caller resolve it
                // with the dedicated symlink safety check.
                return Err(SelfwareError::Safety(
                    SafetyError::PathCanonicalizationFailed {
                        path: path.display().to_string(),
                    },
                ));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // Keep walking up until we find an existing ancestor.
                continue;
            }
            Err(_) => {
                return Err(SelfwareError::Safety(
                    SafetyError::PathCanonicalizationFailed {
                        path: path.display().to_string(),
                    },
                ))
            }
        }
    }
    Err(SelfwareError::Safety(
        SafetyError::PathCanonicalizationFailed {
            path: path.display().to_string(),
        },
    ))
}

fn is_forbidden_credential_component_name(name: &std::ffi::OsStr) -> bool {
    let Some(s) = name.to_str() else {
        return false;
    };
    let lower = s.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        ".ssh"
            | ".aws"
            | ".gnupg"
            | ".kube"
            | ".docker"
            | ".azure"
            | ".netrc"
            | ".npmrc"
            | ".pypirc"
    ) || crate::tools::container::validation::is_host_bind_env_or_secrets_segment(&lower)
}

/// Resolve the base `%LOCALAPPDATA%` directory from `LOCALAPPDATA` (when set to an
/// absolute path) or the OS local-app-data directory on Windows (`P1.8`).
fn resolve_localappdata_root() -> Option<PathBuf> {
    if let Some(raw) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
        let pb = PathBuf::from(&raw);
        let raw_str = raw.to_string_lossy();
        let looks_win_drive_abs = raw_str.len() >= 3
            && raw_str.as_bytes()[0].is_ascii_alphabetic()
            && raw_str.as_bytes()[1] == b':'
            && matches!(raw_str.as_bytes()[2], b'/' | b'\\');
        if pb.is_absolute() || looks_win_drive_abs {
            return Some(pb);
        }
        return None;
    }
    #[cfg(windows)]
    {
        dirs::data_local_dir().filter(|p| p.is_absolute())
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Detect any Windows `%ENVVAR%` token (`%[A-Za-z_][A-Za-z0-9_]{2,}%`) without
/// colliding with 2-hex-digit URL percent-escapes like `%2e%2e%2f` or 4-hex-digit
/// `%uXXXX` escapes like `%u002e%u002e` / `..%u2216etc%u2216passwd` (`P1.8`).
fn is_unicode_percent_escape_at(bytes: &[u8], idx: usize) -> bool {
    idx + 6 <= bytes.len()
        && bytes[idx] == b'%'
        && matches!(bytes[idx + 1], b'u' | b'U')
        && bytes[idx + 2..idx + 6]
            .iter()
            .all(|b| b.is_ascii_hexdigit())
}

fn contains_windows_percent_env_token(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if is_unicode_percent_escape_at(bytes, i) {
            i += 6;
            continue;
        }
        if bytes[i] == b'%' {
            let start = i + 1;
            let mut scan = start;
            let mut closing = None;
            while scan < bytes.len() {
                if is_unicode_percent_escape_at(bytes, scan) {
                    break;
                }
                if bytes[scan] == b'%' {
                    closing = Some(scan);
                    break;
                }
                scan += 1;
            }
            if let Some(end) = closing {
                let name = &bytes[start..end];
                if name.len() >= 3
                    && (name[0].is_ascii_alphabetic() || name[0] == b'_')
                    && name.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'_')
                {
                    return true;
                }
                // Re-examine `end` itself as a potential opening `%` on the next iteration.
                i = end;
                continue;
            }
        }
        i += 1;
    }
    false
}

/// Narrowly expand `%LOCALAPPDATA%\selfware[/...]` or `%LOCALAPPDATA%/selfware[/...]`
/// for Selfware's own model/cache artifacts while strictly rejecting:
/// - bare `%LOCALAPPDATA%` / `%LOCALAPPDATA%\` root,
/// - sibling `%LOCALAPPDATA%\Google\Chrome\User Data`, `%LOCALAPPDATA%\Microsoft\Credentials`, etc.,
/// - `%LOCALAPPDATA%\selfware\..\...` traversal out of `selfware`, and
/// - `%APPDATA%\...` or any other `%ENVVAR%` path (`P1.8`).
fn expand_scoped_windows_env_path(raw: &str) -> Result<Option<String>> {
    let trimmed = raw.trim();
    let prefix = "%localappdata%";
    let starts_with_localappdata = trimmed
        .as_bytes()
        .get(..prefix.len())
        .is_some_and(|b| b.eq_ignore_ascii_case(prefix.as_bytes()));
    if !starts_with_localappdata {
        // Defer non-`%LOCALAPPDATA%` inputs until `decode_path_escapes` has decoded
        // legitimate `%XX` UTF-8 sequences; `validate_impl` re-checks
        // `contains_windows_percent_env_token` immediately after percent-decoding.
        return Ok(None);
    }
    {
        let rest = &trimmed[prefix.len()..];
        let Some(after_sep) = rest.strip_prefix('\\').or_else(|| rest.strip_prefix('/')) else {
            return Err(SelfwareError::Safety(SafetyError::BlockedPath {
                path: format!(
                    "{raw} (blanket %LOCALAPPDATA% root is blocked; only %LOCALAPPDATA%\\selfware is permitted)"
                ),
            }));
        };
        let decoded_tail = decode_path_escapes(after_sep)?;
        if contains_windows_percent_env_token(&decoded_tail) {
            return Err(SelfwareError::Safety(SafetyError::BlockedPath {
                path: format!("{raw} (nested %ENVVAR% expansion is blocked)"),
            }));
        }
        let mut clean_segments: Vec<&str> = Vec::new();
        for seg in decoded_tail.split('/') {
            if seg.is_empty() || seg == "." {
                continue;
            }
            if seg == ".." {
                if clean_segments.len() <= 1 {
                    return Err(SelfwareError::Safety(SafetyError::PathTraversal {
                        path: format!("{raw} escapes %LOCALAPPDATA%\\selfware boundary"),
                    }));
                }
                clean_segments.pop();
            } else {
                clean_segments.push(seg);
            }
        }
        let Some(&first_seg) = clean_segments.first() else {
            return Err(SelfwareError::Safety(SafetyError::BlockedPath {
                path: format!(
                    "{raw} (blanket %LOCALAPPDATA% root is blocked; only %LOCALAPPDATA%\\selfware is permitted)"
                ),
            }));
        };
        if !first_seg.eq_ignore_ascii_case("selfware") {
            return Err(SelfwareError::Safety(SafetyError::BlockedPath {
                path: format!(
                    "{raw} (non-selfware %LOCALAPPDATA% path `{first_seg}` is strictly blocked)"
                ),
            }));
        }
        let Some(base_root) = resolve_localappdata_root() else {
            return Err(SelfwareError::Safety(SafetyError::BlockedPath {
                path: format!(
                    "{raw} (LOCALAPPDATA is unset or non-absolute; refusing unexpanded %LOCALAPPDATA%)"
                ),
            }));
        };
        let mut joined = base_root;
        for seg in clean_segments {
            joined.push(seg);
        }
        Ok(Some(joined.to_string_lossy().into_owned()))
    }
}

/// Expand `%LOCALAPPDATA%\selfware[/**]` inside `allowed_paths` entries while
/// refusing blanket `%LOCALAPPDATA%/**` or `%APPDATA%/**` patterns (`P1.8`).
fn expand_scoped_allowed_pattern(pattern: &str) -> Option<String> {
    let trimmed = pattern.trim();
    if !contains_windows_percent_env_token(trimmed) {
        return Some(pattern.to_string());
    }
    let (concrete_part, glob_suffix) = if let Some(base) = trimmed
        .strip_suffix("/**")
        .or_else(|| trimmed.strip_suffix("\\**"))
    {
        (base, Some("/**"))
    } else if let Some(base) = trimmed
        .strip_suffix("/*")
        .or_else(|| trimmed.strip_suffix("\\*"))
    {
        (base, Some("/*"))
    } else {
        (trimmed, None)
    };
    let expanded = expand_scoped_windows_env_path(concrete_part).ok()??;
    Some(match glob_suffix {
        Some(sfx) => format!("{}{sfx}", to_glob_form(&expanded).trim_end_matches('/')),
        None => expanded,
    })
}

/// Segment-based `AppData` check for paths outside `working_dir` (or when `working_dir`
/// itself is an unscoped `AppData` directory) (`P1.8`).
fn violates_windows_appdata_segments(probe: &Path) -> bool {
    let normalized = to_glob_form(&strip_unc_prefix(&probe.to_string_lossy()));
    let segs: Vec<&str> = normalized.split('/').filter(|s| !s.is_empty()).collect();

    for (idx, seg) in segs.iter().enumerate() {
        if seg.eq_ignore_ascii_case("appdata") {
            let Some(&tier) = segs.get(idx + 1) else {
                // Bare `.../AppData` root
                return true;
            };
            if !tier.eq_ignore_ascii_case("local") {
                // `AppData/Roaming/...`, `AppData/LocalLow/...`, etc. are strictly blocked!
                return true;
            }
            let Some(&child) = segs.get(idx + 2) else {
                // Bare `.../AppData/Local` root is strictly blocked!
                return true;
            };
            if child.eq_ignore_ascii_case("selfware") {
                continue;
            }
            if child.eq_ignore_ascii_case("temp") && segs.get(idx + 3).is_some() {
                continue;
            }
            return true;
        }
    }
    false
}

/// Environment-root (`APPDATA` / `LOCALAPPDATA`) scoping check (`P1.8`).
///
/// Always enforced even if `working_dir` is an ancestor (e.g. `C:\Users\Alice`),
/// permitting only `<LOCALAPPDATA>/selfware[/...]` and `<LOCALAPPDATA>/Temp/<non_empty_subdir>[/...]`.
fn violates_windows_appdata_env_roots(probe: &Path) -> bool {
    let normalized = to_glob_form(&strip_unc_prefix(&probe.to_string_lossy()));

    if let Some(appdata_roaming) = std::env::var_os("APPDATA").filter(|v| !v.is_empty()) {
        let roaming_pb = PathBuf::from(&appdata_roaming);
        if roaming_pb.is_absolute() {
            let roaming_norm = to_glob_form(&normalize_path(&roaming_pb).to_string_lossy());
            let roaming_raw = to_glob_form(&roaming_pb.to_string_lossy());
            for root in [roaming_norm.as_str(), roaming_raw.as_str()] {
                let r = root.trim_end_matches('/');
                if !r.is_empty()
                    && (normalized.eq_ignore_ascii_case(r)
                        || (normalized
                            .as_bytes()
                            .get(..r.len())
                            .is_some_and(|b| b.eq_ignore_ascii_case(r.as_bytes()))
                            && normalized.as_bytes().get(r.len()) == Some(&b'/')))
                {
                    return true;
                }
            }
        }
    }

    if let Some(local_root_pb) = resolve_localappdata_root() {
        let local_canon = normalize_path(&local_root_pb);
        for root_pb in [&local_canon, &local_root_pb] {
            let root_str = to_glob_form(&root_pb.to_string_lossy());
            let r = root_str.trim_end_matches('/');
            if r.is_empty() {
                continue;
            }
            if normalized.eq_ignore_ascii_case(r) {
                return true;
            }
            if normalized
                .as_bytes()
                .get(..r.len())
                .is_some_and(|b| b.eq_ignore_ascii_case(r.as_bytes()))
                && normalized.as_bytes().get(r.len()) == Some(&b'/')
            {
                let tail = &normalized[r.len() + 1..];
                let mut tail_segs = tail.split('/').filter(|s| !s.is_empty());
                let Some(first) = tail_segs.next() else {
                    return true;
                };
                let allowed_sub = first.eq_ignore_ascii_case("selfware")
                    || (first.eq_ignore_ascii_case("temp") && tail_segs.next().is_some());
                if !allowed_sub {
                    return true;
                }
            }
        }
    }

    false
}

fn has_forbidden_multi_segment_credential_components(normals: &[&std::ffi::OsStr]) -> bool {
    normals.windows(2).any(|w| {
        let (Some(a), Some(b)) = (w[0].to_str(), w[1].to_str()) else {
            return false;
        };
        (a.eq_ignore_ascii_case(".config") && b.eq_ignore_ascii_case("gcloud"))
            || (a.eq_ignore_ascii_case("library") && b.eq_ignore_ascii_case("keychains"))
    })
}

/// Return `true` when `path` contains any `Component::Normal` matching a
/// private discovery directory name (`.claude`, `.codex`, `.agents`, `.qwen`,
/// `.superpowers`, `.git`, `.selfware`) or a credential/secret segment (`.ssh`,
/// `.aws`, `.gnupg`, `.kube`, `.docker`, `.azure`, `.netrc`, `.npmrc`, `.pypirc`,
/// `.env`, `.env.*`, `*.env`, `secrets`, plus adjacent `.config/gcloud` and
/// `Library/Keychains`), case-insensitively, except for:
/// - `allow_tool_results_read`: exact lowercase `.selfware/tool_results/...`
/// - `allow_new_git_dir`: exact lowercase `.git` as the final component
pub(crate) fn path_has_forbidden_private_discovery_component(
    path: &Path,
    allow_tool_results_read: bool,
    allow_new_git_dir: bool,
) -> bool {
    let normals: Vec<&std::ffi::OsStr> = path
        .components()
        .filter_map(|c| match c {
            std::path::Component::Normal(name) => Some(name),
            _ => None,
        })
        .collect();

    if has_forbidden_multi_segment_credential_components(&normals) {
        return true;
    }

    for (idx, &name) in normals.iter().enumerate() {
        if is_forbidden_credential_component_name(name) {
            return true;
        }
        if !crate::safety::source_context::is_private_discovery_dir_name(name) {
            continue;
        }
        let exact = name.to_str();
        if allow_tool_results_read
            && exact == Some(".selfware")
            && normals
                .get(idx + 1)
                .and_then(|n| n.to_str())
                .is_some_and(|next| next == "tool_results")
        {
            continue;
        }
        if allow_new_git_dir && idx + 1 == normals.len() && exact == Some(".git") {
            continue;
        }
        return true;
    }
    false
}

#[derive(Clone)]
pub struct PathValidator {
    config: SafetyConfig,
    working_dir: PathBuf,
}

impl PathValidator {
    pub fn new(config: &SafetyConfig, working_dir: PathBuf) -> Self {
        Self {
            config: config.clone(),
            working_dir,
        }
    }

    /// Canonicalize and check a file path for safety (read/inspect policy;
    /// allows reading spilled tool outputs under `<workspace>/.selfware/tool_results/**`).
    pub fn validate(&self, path: &str) -> Result<()> {
        self.validate_impl(path, false, true, false)
    }

    /// Canonicalize and check a mutation target path (write/edit/delete/patch/worktree).
    ///
    /// Identical to [`Self::validate`], except even `<workspace>/.selfware/tool_results/**`
    /// is refused so model-facing mutating tools cannot forge or overwrite spilled
    /// tool outputs.
    pub fn validate_for_write(&self, path: &str) -> Result<()> {
        self.validate_impl(path, false, false, false)
    }

    /// Canonicalize and check a file/symlink unlink target without following a final
    /// symlink (so dangling symlinks inside allowed workspace directories can be
    /// unlinked while intermediate symlinks and denied/protected paths stay enforced).
    pub fn validate_for_unlink(&self, path: &str) -> Result<()> {
        self.validate_impl(path, false, false, true)
    }

    /// Canonicalize and check a directory-creation path (e.g. `mkdir .git`).
    ///
    /// Identical to [`Self::validate_for_write`], except a not-yet-existing final `.git`
    /// directory component (exact lowercase `.git`) is permitted so `mkdir .git`
    /// keeps working while existing `.git` non-directories (gitdir pointer files
    /// or symlinks), nested `.git/...` paths, and alternate-case `.GIT` spellings
    /// remain refused.
    pub(crate) fn validate_for_dir_create(&self, path: &str) -> Result<()> {
        self.validate_impl(path, true, false, false)
    }

    fn validate_impl(
        &self,
        path: &str,
        allow_new_git_dir: bool,
        allow_tool_results_read: bool,
        for_unlink: bool,
    ) -> Result<()> {
        // SECURITY: Reject null bytes early — they can truncate paths at the OS/C-library
        // boundary, allowing an attacker to bypass later validation checks.
        // Example: "/safe/path\0/../../../etc/passwd" could be interpreted as just
        // "/safe/path" by some APIs but open "/etc/passwd" when passed to C functions.
        if path.contains('\0') {
            return Err(SelfwareError::Safety(SafetyError::PathNullBytes));
        }

        // SECURITY: Windows `%ENVVAR%` scoping (`P1.8`):
        // Expand `%LOCALAPPDATA%\selfware` / `%LOCALAPPDATA%/selfware` for Selfware's own
        // model/cache artifacts BEFORE `decode_path_escapes` runs, while strictly blocking
        // bare `%LOCALAPPDATA%`, `%LOCALAPPDATA%\Google\Chrome\User Data`,
        // `%LOCALAPPDATA%\Microsoft\Credentials`, `%APPDATA%\...`, and any other `%VAR%`
        // (preventing unexpanded `%VAR%\...` from ever joining onto `self.working_dir`!).
        let env_expanded_cow = match expand_scoped_windows_env_path(path)? {
            Some(expanded) => std::borrow::Cow::Owned(expanded),
            None => std::borrow::Cow::Borrowed(path),
        };
        let path = env_expanded_cow.as_ref();

        // SECURITY: encoding-evasion normalization (see decode_path_escapes).
        // `%2e%2e%2f`, double-encoded `%252f`, backslash separators, `....//`
        // dot-overflow, and overlong UTF-8 (`%c0%af`) execute as traversal on
        // some parsers while matching no literal `..` check. Re-check nulls
        // afterwards: `%00` decodes to a real NUL.
        let decoded_path = decode_path_escapes(path)?;
        if decoded_path.contains('\0') {
            return Err(SelfwareError::Safety(SafetyError::PathNullBytes));
        }
        let path = decoded_path.as_str();
        if contains_windows_percent_env_token(path) {
            return Err(SelfwareError::Safety(SafetyError::BlockedPath {
                path: format!(
                    "{path} (encoded Windows %ENVVAR% path outside %LOCALAPPDATA%\\selfware is strictly blocked)"
                ),
            }));
        }

        // SECURITY: Unicode normalization bypass prevention.
        // Reject paths with characters that look like ASCII but are not.
        // These "homoglyph" characters could fool visual inspection and bypass
        // filters that only check for standard ASCII path separators.
        let suspicious_unicode: &[(char, &str)] = &[
            ('\u{FF0E}', "fullwidth full stop (.)"),
            ('\u{FF0F}', "fullwidth solidus (/)"),
            ('\u{FF3C}', "fullwidth reverse solidus (\\)"),
            ('\u{2024}', "one dot leader (.)"),
            ('\u{FE52}', "small full stop (.)"),
            ('\u{2025}', "two dot leader (..)"),
            ('\u{2026}', "horizontal ellipsis (...)"),
            ('\u{29F8}', "big solidus (/)"),
            ('\u{2044}', "fraction slash (/)"),
            ('\u{2215}', "division slash (/)"),
            ('\u{FE68}', "small reverse solidus (\\)"),
        ];
        for (ch, description) in suspicious_unicode {
            if path.contains(*ch) {
                return Err(SelfwareError::Safety(SafetyError::PathSuspiciousUnicode {
                    character: (*description).to_string(),
                    codepoint: *ch as u32,
                }));
            }
        }

        // Reject short path components mixing ASCII dots with non-ASCII chars.
        // Split on both '/' and '\' to cover Unix and Windows path separators.
        for component in path.split(&['/', '\\'][..]) {
            if component.is_empty() {
                continue;
            }
            let has_non_ascii = !component.is_ascii();
            let has_dots = component.contains('.');
            if has_non_ascii && has_dots && component.len() <= 10 {
                return Err(SelfwareError::Safety(SafetyError::PathSuspiciousMix {
                    component: component.to_string(),
                }));
            }
        }
        let path_buf = Path::new(path);
        let resolved = if path_buf.is_absolute() {
            path_buf.to_path_buf()
        } else {
            self.working_dir.join(path_buf)
        };

        // Check the lexical input BEFORE following magic links. /proc/self/cwd
        // and /proc/self/fd/N can canonicalize into an allowed workspace, which
        // must not erase the caller's use of a protected system namespace.
        // Also reject root-only OS credential/privilege files (/etc/shadow,
        // /etc/gshadow, /etc/sudoers, /etc/sudoers.d) lexically before O_NOFOLLOW
        // open so non-root Linux hosts report PathProtectedSystem rather than EACCES.
        let lexical = normalize_lexical(&resolved);
        if [
            "/proc",
            "/sys",
            "/dev/fd",
            "/dev/stdin",
            "/dev/stdout",
            "/dev/stderr",
            "/etc/shadow",
            "/etc/gshadow",
            "/etc/sudoers",
            "/etc/sudoers.d",
            "/private/etc/shadow",
            "/private/etc/gshadow",
            "/private/etc/sudoers",
            "/private/etc/sudoers.d",
        ]
        .iter()
        .any(|protected| lexical.starts_with(protected))
        {
            return Err(SelfwareError::Safety(SafetyError::PathProtectedSystem {
                path: lexical.display().to_string(),
            }));
        }

        // SECURITY: Use O_NOFOLLOW atomic open to eliminate TOCTOU symlink races.
        // Try to open with O_NOFOLLOW and resolve from the fd directly.
        // This prevents attackers from swapping a file with a symlink between
        // the time we check the path and the time we open it.
        // For `for_unlink` on a final symlink component (including a dangling
        // symlink), resolve the parent directory without following the final link.
        let resolve_unlink_symlink_parent = || -> Result<PathBuf> {
            let Some(parent) = resolved.parent() else {
                return Err(SelfwareError::Safety(
                    SafetyError::PathCanonicalizationFailed {
                        path: resolved.display().to_string(),
                    },
                ));
            };
            let parent_probe = if parent.as_os_str().is_empty() {
                Path::new(".")
            } else {
                parent
            };
            let real_parent = match open_nofollow_and_resolve(parent_probe) {
                Ok(rp) => rp,
                Err(pe) if pe.raw_os_error() == Some(ELOOP) => {
                    let safe_parent = self.check_symlink_safety(parent_probe)?;
                    canonicalize_or_fail(&safe_parent)?
                }
                Err(_) => {
                    return Err(SelfwareError::Safety(
                        SafetyError::PathCanonicalizationFailed {
                            path: resolved.display().to_string(),
                        },
                    ));
                }
            };
            Ok(real_parent.join(resolved.file_name().unwrap_or_default()))
        };

        let canonical = if for_unlink
            && std::fs::symlink_metadata(&resolved).is_ok_and(|m| m.file_type().is_symlink())
        {
            resolve_unlink_symlink_parent()?
        } else {
            match open_nofollow_and_resolve(&resolved) {
                Ok(real_path) => real_path,
                Err(e) if e.raw_os_error() == Some(ELOOP) => {
                    // O_NOFOLLOW returns ELOOP for symlinks. For unlink of a final symlink
                    // component (including a dangling symlink), validate its parent directory
                    // without following the final symlink target.
                    let final_is_symlink = for_unlink
                        && std::fs::symlink_metadata(&resolved)
                            .is_ok_and(|m| m.file_type().is_symlink());
                    if final_is_symlink {
                        resolve_unlink_symlink_parent()?
                    } else {
                        let safe_target = self.check_symlink_safety(&resolved)?;
                        canonicalize_or_fail(&safe_target)?
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    // If it doesn't exist, check parent atomically
                    if let Some(parent) = resolved.parent() {
                        match open_nofollow_and_resolve(parent) {
                            Ok(real_parent) => {
                                real_parent.join(resolved.file_name().unwrap_or_default())
                            }
                            Err(e) if e.raw_os_error() == Some(ELOOP) => {
                                let safe_parent = self.check_symlink_safety(parent)?;
                                canonicalize_or_fail(&safe_parent)?
                                    .join(resolved.file_name().unwrap_or_default())
                            }
                            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                                // Parent (and possibly higher ancestors) don't exist yet.
                                // Resolve from the deepest existing ancestor so tools that
                                // create nested directories can still be validated safely.
                                resolve_missing_path(&resolved)?
                            }
                            Err(_) => {
                                return Err(SelfwareError::Safety(
                                    SafetyError::PathCanonicalizationFailed {
                                        path: resolved.display().to_string(),
                                    },
                                ))
                            }
                        }
                    } else {
                        return Err(SelfwareError::Safety(
                            SafetyError::PathCanonicalizationFailed {
                                path: resolved.display().to_string(),
                            },
                        ));
                    }
                }
                Err(_) => {
                    return Err(SelfwareError::Safety(
                        SafetyError::PathCanonicalizationFailed {
                            path: resolved.display().to_string(),
                        },
                    ))
                }
            }
        };
        let canonical_str = strip_unc_prefix(&canonical.to_string_lossy());

        // Strict path traversal check - ALWAYS check, not just for ".."
        // Absolute paths can bypass ".." checks, so we validate all paths
        let original_parent = self
            .working_dir
            .canonicalize()
            .unwrap_or_else(|_| self.working_dir.clone());

        // The resolved path must be within allowed boundaries
        let is_within_working_dir = canonical.starts_with(&original_parent);
        let is_explicitly_allowed = self
            .is_path_in_allowed_list(&canonical_str, path)
            .unwrap_or(false);

        // Check allowed_paths configuration
        if !self.config.allowed_paths.is_empty() {
            // allowed_paths is configured: path must be in the allowed list
            if !is_explicitly_allowed {
                return Err(SelfwareError::Safety(SafetyError::PathNotAllowed {
                    path: canonical_str.to_string(),
                }));
            }
            // Even if in allowed list, still check denied patterns below
        } else {
            // No allowed_paths configured: restrict to working directory
            // to prevent unrestricted filesystem access.
            if !is_within_working_dir {
                tracing::warn!(
                    "No allowed_paths configured — restricting to working directory. \
                     Path '{}' is outside '{}'",
                    canonical_str,
                    original_parent.display()
                );
                // Distinguish between traversal attack vs absolute path access
                if path.contains("..") {
                    return Err(SelfwareError::Safety(SafetyError::PathTraversal {
                        path: format!("{} resolves to {}", path, canonical_str),
                    }));
                } else {
                    return Err(SelfwareError::Safety(SafetyError::PathOutsideWorkspace {
                        path: canonical_str.to_string(),
                    }));
                }
            }
        }

        // Refuse alternate-case `.GIT` components on all platforms (prevents
        // planting `.GIT` gitdir pointers or directories on case-insensitive
        // APFS/NTFS volumes) as well as any final `.git` component that is not
        // an existing real directory (refusing both existing gitdir pointer
        // files/symlinks and prospective `.git` file/symlink creation; only
        // explicit directory creation via `validate_for_dir_create` permits a
        // not-yet-existing lowercase `.git`).
        for comp in lexical.components().chain(canonical.components()) {
            if let std::path::Component::Normal(name) = comp {
                if let Some(s) = name.to_str() {
                    if s.eq_ignore_ascii_case(".git") && s != ".git" {
                        return Err(SelfwareError::Safety(SafetyError::BlockedPath {
                            path: path.to_string(),
                        }));
                    }
                }
            }
        }
        let final_is_dot_git = [lexical.file_name(), canonical.file_name()]
            .into_iter()
            .flatten()
            .any(|n| {
                n.to_str()
                    .is_some_and(|name| name.eq_ignore_ascii_case(".git"))
            });
        if final_is_dot_git {
            let meta = std::fs::symlink_metadata(&resolved);
            let is_existing_dir = meta.as_ref().is_ok_and(|m| m.is_dir());
            let is_existing_non_dir = meta.as_ref().is_ok_and(|m| !m.is_dir());
            if is_existing_non_dir || (!allow_new_git_dir && !is_existing_dir) {
                return Err(SelfwareError::Safety(SafetyError::BlockedPath {
                    path: path.to_string(),
                }));
            }
        }

        // Always validate denied patterns, even for paths in allowed_paths
        // This prevents accidentally allowing dangerous paths via overly broad allowed_paths
        // Check against denied patterns using both original and canonical paths.
        //
        // Cross-platform: convert `\` to `/` in BOTH the pattern and the input
        // before glob matching, since the `glob` crate treats `\` as an escape
        // character. Match case-insensitively on every platform so `.ENV`,
        // `.GIT/config`, and `.SSH/id_rsa` cannot bypass lowercase deny globs
        // on APFS or NTFS.
        let canonical_glob = to_glob_form(&canonical_str);
        let path_glob = to_glob_form(path);
        let rel_canonical_glob = canonical
            .strip_prefix(&original_parent)
            .ok()
            .map(|rel| to_glob_form(&rel.to_string_lossy()))
            .filter(|rel| !rel.is_empty());
        let deny_opts = crate::safety::checker::DENIED_GLOB_MATCH_OPTIONS;
        for pattern in &self.config.denied_paths {
            let pattern_glob = to_glob_form(pattern);
            let glob_pattern = glob::Pattern::new(&pattern_glob)?;
            let stripped_dot_pattern = pattern_glob
                .strip_prefix("./")
                .and_then(|s| glob::Pattern::new(s).ok());

            if glob_pattern.matches_with(&canonical_glob, deny_opts) {
                return Err(SelfwareError::Safety(SafetyError::PathDeniedPattern {
                    pattern: pattern.clone(),
                }));
            }
            if glob_pattern.matches_with(&path_glob, deny_opts) {
                return Err(SelfwareError::Safety(SafetyError::PathDeniedPattern {
                    pattern: pattern.clone(),
                }));
            }
            if let Some(ref rel) = rel_canonical_glob {
                if glob_pattern.matches_with(rel, deny_opts)
                    || stripped_dot_pattern
                        .as_ref()
                        .is_some_and(|p| p.matches_with(rel, deny_opts))
                {
                    return Err(SelfwareError::Safety(SafetyError::PathDeniedPattern {
                        pattern: pattern.clone(),
                    }));
                }
            }

            // Also check components for filename-only patterns like ".env".
            for component in canonical.components() {
                if let std::path::Component::Normal(name) = component {
                    let name_str = name.to_string_lossy();
                    if !pattern.contains('/')
                        && !pattern.contains('\\')
                        && glob_pattern.matches_with(&name_str, deny_opts)
                    {
                        return Err(SelfwareError::Safety(SafetyError::PathDeniedPattern {
                            pattern: pattern.clone(),
                        }));
                    }
                }
            }
        }

        // Reject case-insensitive private discovery components (`.claude`, `.codex`,
        // `.agents`, `.qwen`, `.superpowers`, `.git`, `.selfware`) across caller input,
        // lexical path, and canonical path.
        // Narrow carve-outs:
        // 1. `allow_tool_results_read`: read-only inspection of spilled tool outputs
        //    inside `<workspace>/.selfware/tool_results/**` (exact lowercase, no `..`,
        //    within `original_parent`, and containing no nested private components).
        // 2. `allow_new_git_dir`: directory creation (`mkdir .git`, `mkdir -p sub/.git`)
        //    whose ONLY private component is a non-existent final lowercase `.git`.
        let has_parent_traversal = path_buf
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir));
        let tool_results_carve_out_eligible =
            allow_tool_results_read && !has_parent_traversal && is_within_working_dir;
        for probe in [path_buf, lexical.as_path(), canonical.as_path()] {
            if path_has_forbidden_private_discovery_component(
                probe,
                tool_results_carve_out_eligible,
                allow_new_git_dir,
            ) {
                return Err(SelfwareError::Safety(SafetyError::BlockedPath {
                    path: path.to_string(),
                }));
            }
        }

        // Check for dangerous absolute paths that should never be allowed
        // even if they match allowed_paths (defense in depth)
        let dangerous_system_paths = [
            "/etc/passwd",
            "/etc/shadow",
            "/etc/sudoers",
            "/etc/ssh/",
            "/root/",
            "/proc/",
            "/sys/",
            "/boot/",
            "/var/log/",
        ];
        for dangerous in &dangerous_system_paths {
            if canonical_str.starts_with(dangerous) {
                return Err(SelfwareError::Safety(SafetyError::PathProtectedSystem {
                    path: canonical_str.to_string(),
                }));
            }
        }

        // SECURITY (`P1.8`): Defense-in-depth Windows `AppData` / `%LOCALAPPDATA%` / `%APPDATA%`
        // scoping — permit ONLY `AppData/Local/selfware` (and isolated `AppData/Local/Temp/<sub_dir>`)
        // while strictly blocking `AppData/Local/Google/Chrome/User Data`,
        // `AppData/Local/Microsoft/Credentials`, `AppData/Roaming/...`, and blanket `AppData` roots
        // even if `allowed_paths` was configured broadly.
        // Relative paths strictly inside a normal workspace (e.g. project fixtures or literal
        // relative paths on Unix) only trigger segment checks when the workspace itself lies
        // inside an unscoped `AppData` directory; actual `APPDATA` / `LOCALAPPDATA` roots are
        // always enforced unconditionally.
        if violates_windows_appdata_env_roots(&canonical)
            || violates_windows_appdata_env_roots(&lexical)
        {
            return Err(SelfwareError::Safety(SafetyError::BlockedPath {
                path: canonical_str.to_string(),
            }));
        }
        if !is_within_working_dir || violates_windows_appdata_segments(&original_parent) {
            for probe in [path_buf, lexical.as_path(), canonical.as_path()] {
                if violates_windows_appdata_segments(probe) {
                    return Err(SelfwareError::Safety(SafetyError::BlockedPath {
                        path: canonical_str.to_string(),
                    }));
                }
            }
        }

        Ok(())
    }

    /// Check if a path is in the allowed list.
    ///
    /// IMPORTANT: We only check the canonical path, not the original path.
    ///
    /// Cross-platform handling:
    /// - The input `canonical_str` is already canonicalized by the caller.
    /// - On macOS, allow-list entries that point at temp paths
    ///   (`/var/folders/...`) must be canonicalized to `/private/var/folders/...`
    ///   to match the canonical input. We do that here by passing each pattern
    ///   through [`crate::safety::checker::normalize_path`].
    /// - On Windows, paths use `\` as a separator while glob patterns use `/`,
    ///   so we convert via [`to_glob_form`] before invoking `glob::Pattern`.
    pub fn is_path_in_allowed_list(
        &self,
        canonical_str: &str,
        _original_path: &str,
    ) -> Result<bool> {
        let working_dir_canonical_pb = normalize_path(&self.working_dir);
        let working_dir_canonical = working_dir_canonical_pb.to_string_lossy();

        // Normalize to forward slashes for glob matching on all platforms.
        // The `glob` crate treats backslash as an escape character, so
        // Windows paths like `C:\foo\bar` must be converted to `C:/foo/bar`.
        let canonical_normalized = to_glob_form(canonical_str);
        let working_dir_normalized = to_glob_form(&working_dir_canonical);

        for raw_pattern in &self.config.allowed_paths {
            let Some(scoped_pattern) = expand_scoped_allowed_pattern(raw_pattern) else {
                continue;
            };
            let stripped_pattern = strip_unc_prefix(&scoped_pattern);
            let pattern = &stripped_pattern;
            // Expand a leading "~" to the user's home directory so that
            // patterns like "~/project" match the real canonical path.
            let home_expanded: String = if let Some(rest) = pattern.strip_prefix("~/") {
                if let Some(home) = std::env::var_os("HOME") {
                    format!("{}/{}", home.to_string_lossy(), rest)
                } else if let Some(home) = dirs::home_dir() {
                    format!("{}/{}", home.display(), rest)
                } else {
                    pattern.clone()
                }
            } else if pattern == "~" {
                if let Some(home) = std::env::var_os("HOME") {
                    home.to_string_lossy().to_string()
                } else if let Some(home) = dirs::home_dir() {
                    home.display().to_string()
                } else {
                    pattern.clone()
                }
            } else {
                pattern.clone()
            };

            // For relative patterns, expand using the working directory
            let expanded_pattern = if home_expanded.starts_with("./") || home_expanded == "." {
                let suffix = home_expanded.strip_prefix("./").unwrap_or("");
                format!("{}/{}", working_dir_normalized, suffix)
            } else {
                to_glob_form(&home_expanded)
            };

            let pattern_normalized = to_glob_form(&home_expanded);

            if glob::Pattern::new(&expanded_pattern)?.matches(&canonical_normalized)
                || glob::Pattern::new(&pattern_normalized)?.matches(&canonical_normalized)
            {
                return Ok(true);
            }

            // Symmetric canonicalization: the allow-list pattern may be a
            // pre-canonical path the caller passed in literally — e.g. on
            // macOS callers commonly use `TempDir::path()` (`/var/folders/...`)
            // verbatim while the canonical form is `/private/var/folders/...`.
            // Run the literal pattern through the same `normalize_path`
            // pipeline so prefixes line up. We only attempt this for patterns
            // that look like concrete paths (no glob metacharacters), since
            // canonicalizing a pattern like `**/*.rs` is meaningless.
            let looks_like_concrete_path = !pattern_normalized.contains(['*', '?', '[']);
            if looks_like_concrete_path {
                let canonical_pattern = normalize_path(Path::new(pattern));
                let canonical_pattern_str = to_glob_form(&canonical_pattern.to_string_lossy());
                if !canonical_pattern_str.is_empty()
                    && canonical_pattern_str != pattern_normalized
                    && glob::Pattern::new(&canonical_pattern_str)?.matches(&canonical_normalized)
                {
                    return Ok(true);
                }
            }

            // Some allow-list entries are written as `<path>/**` directly —
            // canonicalize the parent (when IT is concrete) and re-append the
            // suffix, so short-name/symlinked parents (Windows 8.3 TEMP dirs,
            // macOS /var symlinks) still match the canonical input. This must
            // live OUTSIDE the concrete-pattern gate above: a `/**` suffix is
            // itself a metacharacter, so gating on it makes the branch
            // unreachable for exactly the patterns that need it.
            if let Some(stripped) = pattern_normalized.strip_suffix("/**") {
                if !stripped.is_empty() && !stripped.contains(['*', '?', '[']) {
                    let canon_parent = normalize_path(Path::new(stripped));
                    let canon_parent_glob = to_glob_form(&canon_parent.to_string_lossy());
                    if !canon_parent_glob.is_empty() {
                        let combined = format!("{}/**", canon_parent_glob);
                        if glob::Pattern::new(&combined)?.matches(&canonical_normalized) {
                            return Ok(true);
                        }
                        // Also accept the parent itself, since `<dir>/**` does
                        // not match `<dir>` exactly.
                        if canonical_normalized == canon_parent_glob {
                            return Ok(true);
                        }
                    }
                }
            }

            // On Windows, absolute Unix-style patterns like "/**" won't match
            // drive-letter paths like "C:/Users/...". Try prepending the drive letter.
            if cfg!(target_os = "windows") && pattern_normalized.starts_with('/') {
                if let Some(drive_prefix) = canonical_normalized.get(..2) {
                    if drive_prefix.ends_with(':') {
                        let win_pattern = format!("{}{}", drive_prefix, pattern_normalized);
                        if glob::Pattern::new(&win_pattern)?.matches(&canonical_normalized) {
                            return Ok(true);
                        }
                    }
                }
            }

            // Fallback: for "./**" pattern, allow the working dir itself and any
            // path strictly BELOW it. A raw string starts_with would also match a
            // SIBLING that merely shares the name prefix (e.g. `<wd>-evil`), so
            // require an exact match or a path-separator boundary.
            if pattern == "./**" {
                let wd = working_dir_normalized.trim_end_matches('/');
                if canonical_normalized == wd
                    || canonical_normalized.starts_with(&format!("{}/", wd))
                {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// Open `path` as a regular file for reading and prove the object actually
    /// opened is allowed.
    ///
    /// Closes the validate-then-reopen TOCTOU: the lexical path is validated
    /// first (as [`Self::validate`]), then opened `O_NONBLOCK` (a FIFO cannot
    /// hang the open), `fstat`ed (non-regular files are refused with a clear
    /// error), and the DESCRIPTOR's real path is validated again. Whatever
    /// the filesystem did between the two steps — an intermediate directory
    /// swapped for a symlink, a file renamed in — the returned handle refers
    /// to an object whose real location passed policy. Read from
    /// [`ValidatedFile::file`]; never re-open by path.
    pub fn open_regular_file(&self, path: &str) -> Result<ValidatedFile> {
        self.validate(path)?;
        #[cfg(test)]
        run_after_lexical_validate_hook();
        let target = self.absolute(path);

        #[cfg(unix)]
        let file = {
            use std::os::unix::fs::OpenOptionsExt;
            std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
                .open(&target)?
        };
        #[cfg(windows)]
        let file = {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
            std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                .open(&target)?
        };
        #[cfg(not(any(unix, windows)))]
        {
            let _ = target;
            return Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "cannot open regular file without following symlinks on this platform",
            )
            .into());
        }

        #[cfg(windows)]
        {
            use std::mem::MaybeUninit;
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::Foundation::HANDLE;
            use windows_sys::Win32::Storage::FileSystem::{
                GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
                FILE_ATTRIBUTE_REPARSE_POINT,
            };

            let mut info = MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::uninit();
            let ok = unsafe {
                GetFileInformationByHandle(file.as_raw_handle() as HANDLE, info.as_mut_ptr())
            };
            if ok == 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            let info = unsafe { info.assume_init() };
            if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 || info.nNumberOfLinks != 1
            {
                return Err(SelfwareError::Safety(SafetyError::BlockedPath {
                    path: format!(
                        "{} (refusing reparse point or multiply-linked file)",
                        target.display()
                    ),
                }));
            }
        }

        let meta = file.metadata()?;
        if !meta.file_type().is_file() {
            return Err(not_regular_error(&target, &meta));
        }

        // Refuse files with multiple hard links (`nlink != 1`) so an in-workspace
        // hard link to `.env`, `.git/config`, `.claude/...`, or an out-of-workspace
        // file cannot be read through an allowed pathname.
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if meta.nlink() != 1 {
                return Err(SelfwareError::Safety(SafetyError::BlockedPath {
                    path: format!(
                        "{} (refusing regular file with multiple hard links: nlink={})",
                        target.display(),
                        meta.nlink()
                    ),
                }));
            }
        }

        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;
            // Regular file confirmed: restore blocking mode for the reader.
            // SAFETY: plain fcntl flag get/set on a live descriptor.
            unsafe {
                let fd = file.as_raw_fd();
                let flags = libc::fcntl(fd, libc::F_GETFL);
                if flags != -1 {
                    libc::fcntl(fd, libc::F_SETFL, flags & !libc::O_NONBLOCK);
                }
            }
        }

        let real_path = fd_real_path(&file, &target)?;

        if path_has_forbidden_private_discovery_component(&real_path, true, false)
            || (!crate::safety::source_context::path_contains_private_discovery_state(&target)
                && crate::safety::source_context::path_contains_private_discovery_state(&real_path))
        {
            return Err(SelfwareError::Safety(SafetyError::BlockedPath {
                path: real_path.display().to_string(),
            }));
        }

        self.validate(&real_path.to_string_lossy())?;
        Ok(ValidatedFile { file, real_path })
    }

    /// Open the parent directory of `path` as a pinned descriptor for
    /// fd-relative writes (see `open_parent_dir_fd`). The lexical path is
    /// validated first; then both the prospective and the final real
    /// directory locations are re-validated against this validator's policy.
    ///
    /// A target named `.git` is refused outright: as a FILE it is a gitdir
    /// pointer (`gitdir: <dir>`, what a submodule or linked worktree has),
    /// so writing one makes git take its config and hooks from whatever
    /// directory the content names — a location the `.git/…` deny-globs
    /// cannot see. File tools never create, replace or unlink a `.git`
    /// entry; git does (worktree / submodule commands via the git tools).
    #[cfg(unix)]
    pub fn open_parent_dir_for_unlink(
        &self,
        path: &str,
    ) -> Result<(std::fs::File, std::ffi::OsString)> {
        use std::path::Component;

        self.validate_for_unlink(path)?;
        let target = self.absolute(path);
        let name = match target.components().next_back() {
            Some(Component::Normal(n)) => n.to_os_string(),
            _ => {
                return Err(SelfwareError::Safety(
                    SafetyError::PathCanonicalizationFailed {
                        path: target.display().to_string(),
                    },
                ));
            }
        };
        if name
            .to_str()
            .is_some_and(|n| n.eq_ignore_ascii_case(".git"))
        {
            return Err(SelfwareError::Safety(SafetyError::BlockedPath {
                path: path.to_string(),
            }));
        }
        #[cfg(test)]
        run_after_lexical_validate_hook();

        let parent = match target.parent() {
            Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
            _ => PathBuf::from("."),
        };

        // Walk relative ancestor components beneath the workspace or concrete
        // allowed root using `openat(O_DIRECTORY | O_NOFOLLOW)` so intermediate
        // symlinked directories inside the root fail closed, while system root
        // firmlinks/symlinks above the root (e.g. macOS `/var -> /private/var`)
        // continue to resolve cleanly.
        let mut candidate_roots: Vec<PathBuf> = vec![self.working_dir.clone()];
        if let Ok(canon_wd) = self.working_dir.canonicalize() {
            if canon_wd != self.working_dir {
                candidate_roots.push(canon_wd);
            }
        }
        for pat in &self.config.allowed_paths {
            let stripped = pat
                .strip_suffix("/**")
                .or_else(|| pat.strip_suffix("\\**"))
                .unwrap_or(pat.as_str());
            if !stripped.is_empty()
                && stripped != "/"
                && !stripped.contains(['*', '?', '['])
                && Path::new(stripped).is_absolute()
            {
                let pb = PathBuf::from(stripped);
                if let Ok(canon_pb) = pb.canonicalize() {
                    if !candidate_roots.contains(&canon_pb) {
                        candidate_roots.push(canon_pb);
                    }
                }
                if !candidate_roots.contains(&pb) {
                    candidate_roots.push(pb);
                }
            }
        }
        let best_anchor = candidate_roots
            .into_iter()
            .filter_map(|root| {
                let rel = parent.strip_prefix(&root).ok()?;
                if rel
                    .components()
                    .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
                {
                    Some((root.components().count(), root, rel.to_path_buf()))
                } else {
                    None
                }
            })
            .max_by_key(|(depth, _, _)| *depth);

        if let Some((_, anchor_root, rel_tail)) = best_anchor {
            let mut dir = open_dir(&anchor_root)?;
            for comp in rel_tail.components() {
                if let Component::Normal(seg) = comp {
                    dir = openat_dir_nofollow(&dir, seg).map_err(|e| {
                        if e.raw_os_error() == Some(ELOOP) {
                            SelfwareError::Safety(SafetyError::BlockedPath {
                                path: format!(
                                    "{} (refusing symlinked intermediate directory '{}')",
                                    target.display(),
                                    Path::new(seg).display()
                                ),
                            })
                        } else {
                            e.into()
                        }
                    })?;
                }
            }
            let real_parent = fd_real_path(&dir, &parent)?;
            self.validate_for_unlink(&real_parent.join(&name).to_string_lossy())?;
            return Ok((dir, name));
        }

        open_parent_dir_fd(&target, false, &|real: &Path| {
            self.validate_for_unlink(&real.to_string_lossy())
        })
    }

    #[cfg(unix)]
    pub fn open_parent_dir(
        &self,
        path: &str,
        create: bool,
    ) -> Result<(std::fs::File, std::ffi::OsString)> {
        self.validate_for_write(path)?;
        let target = self.absolute(path);
        if target
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|name| name.eq_ignore_ascii_case(".git"))
        {
            return Err(SelfwareError::Safety(SafetyError::BlockedPath {
                path: path.to_string(),
            }));
        }
        #[cfg(test)]
        run_after_lexical_validate_hook();
        open_parent_dir_fd(&target, create, &|real: &Path| {
            self.validate_for_write(&real.to_string_lossy())
        })
    }

    /// `path` as given, anchored at the working directory when relative
    /// (expanding `%LOCALAPPDATA%\selfware[/...]` consistently with [`Self::validate`]).
    fn absolute(&self, path: &str) -> PathBuf {
        if let Ok(Some(expanded)) = expand_scoped_windows_env_path(path) {
            return PathBuf::from(expanded);
        }
        let raw = Path::new(path);
        if raw.is_absolute() {
            raw.to_path_buf()
        } else {
            self.working_dir.join(raw)
        }
    }

    /// Check for symlink-based attacks.
    pub fn check_symlink_safety(&self, path: &Path) -> Result<PathBuf> {
        let mut current = path.to_path_buf();
        let mut visited = std::collections::HashSet::new();
        let max_depth = 40; // Linux default MAXSYMLINKS

        for _ in 0..max_depth {
            if !current.is_symlink() {
                break;
            }

            let current_str = current.to_string_lossy().to_string();
            if visited.contains(&current_str) {
                return Err(SelfwareError::Safety(SafetyError::SymlinkLoop {
                    path: path.display().to_string(),
                }));
            }
            visited.insert(current_str);

            let target = std::fs::read_link(&current)?;
            let resolved_target = if target.is_absolute() {
                target
            } else {
                current.parent().unwrap_or(Path::new("/")).join(&target)
            };

            let target_str = resolved_target.to_string_lossy();
            let dangerous_targets = [
                "/etc/passwd",
                "/etc/shadow",
                "/etc/sudoers",
                "/etc/ssh/",
                "/root/",
                "/proc/",
                "/sys/",
            ];

            for dangerous in &dangerous_targets {
                if target_str.starts_with(dangerous) {
                    return Err(SelfwareError::Safety(SafetyError::SymlinkProtectedTarget {
                        symlink: path.display().to_string(),
                        target: target_str.to_string(),
                    }));
                }
            }

            let lexical_target = lexical_normalize_path(&resolved_target);
            if path_has_forbidden_private_discovery_component(&resolved_target, false, false)
                || path_has_forbidden_private_discovery_component(&lexical_target, false, false)
            {
                return Err(SelfwareError::Safety(SafetyError::SymlinkProtectedTarget {
                    symlink: path.display().to_string(),
                    target: target_str.to_string(),
                }));
            }

            current = resolved_target;
        }

        if visited.len() >= max_depth {
            return Err(SelfwareError::Safety(SafetyError::SymlinkChainTooDeep {
                path: path.display().to_string(),
            }));
        }

        if path_has_forbidden_private_discovery_component(&current, false, false)
            || current.canonicalize().ok().is_some_and(|canon| {
                path_has_forbidden_private_discovery_component(&canon, false, false)
            })
        {
            return Err(SelfwareError::Safety(SafetyError::SymlinkProtectedTarget {
                symlink: path.display().to_string(),
                target: current.display().to_string(),
            }));
        }

        Ok(current)
    }
}

/// Strip the Windows `\\?\` extended-length path prefix.
///
/// On Windows, `canonicalize()` returns paths like `\\?\C:\Users\...`
/// but `current_dir()` returns `C:\Users\...` without the prefix.
/// This causes `starts_with` comparisons to fail.
fn strip_unc_prefix(path: &str) -> String {
    if cfg!(target_os = "windows") {
        path.strip_prefix(r"\\?\").unwrap_or(path).to_string()
    } else {
        path.to_string()
    }
}

/// Normalize a path lexically (without touching the filesystem) by resolving
/// `.` and `..` components.
///
/// Use this only when the path may not exist on disk; otherwise prefer
/// [`crate::safety::checker::normalize_path`], which canonicalizes through
/// the filesystem and strips the Windows `\\?\` UNC prefix.
///
/// `..` at the root stays at the root (`/a/../..` is `/`, never an empty
/// or relative path), and a leading `..` of a relative path is dropped —
/// the same semantics as the validator's own lexical check and the formal
/// model (`normalize` in formal/SafetyBounds.lean): no `..` survives.
pub fn lexical_normalize_path(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut components = Vec::new();

    for component in path.components() {
        match component {
            Component::ParentDir => {
                // Never pop the root (or a Windows drive prefix): an
                // absolute path must stay absolute.
                if matches!(components.last(), Some(Component::Normal(_))) {
                    components.pop();
                }
            }
            Component::CurDir => {}
            c => components.push(c),
        }
    }

    components.iter().collect()
}

#[cfg(test)]
#[path = "../../tests/unit/safety/path_validator/path_validator_test.rs"]
mod tests;

#[cfg(test)]
mod nofollow_descriptor_tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn open_regular_file_refuses_final_symlink_and_fd_real_path_ignores_fallback() {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir().unwrap();
        let ws = root.path().canonicalize().unwrap().join("ws");
        std::fs::create_dir_all(&ws).unwrap();
        let real_file = ws.join("real.txt");
        let other_file = ws.join("other.txt");
        std::fs::write(&real_file, "real-bytes").unwrap();
        std::fs::write(&other_file, "other-bytes").unwrap();

        let sym_file = ws.join("link.txt");
        symlink(&real_file, &sym_file).unwrap();

        let allowed = format!("{}/**", ws.display());
        let config = SafetyConfig {
            allowed_paths: vec![allowed],
            denied_paths: vec![],
            protected_branches: vec![],
            require_confirmation: vec![],
            strict_permissions: false,
            permissions: vec![],
            trust_gate_tool_results: true,
        };
        let validator = PathValidator::new(&config, ws);

        // `open_regular_file` must open with `O_NOFOLLOW` and refuse a symlink
        // even when its target lies inside the allowed workspace.
        assert!(
            validator
                .open_regular_file(&sym_file.to_string_lossy())
                .is_err(),
            "open_regular_file must refuse final-component symlinks via O_NOFOLLOW"
        );

        // `fd_real_path` resolves from the opened file descriptor itself, never
        // returning `fallback.canonicalize()`.
        let opened = validator
            .open_regular_file(&real_file.to_string_lossy())
            .expect("single-link regular file inside workspace must open");
        let resolved = fd_real_path(&opened.file, &other_file).unwrap();
        assert_eq!(resolved, real_file);
    }

    #[cfg(unix)]
    #[test]
    fn validate_fails_closed_when_descriptor_resolution_fails_without_canonicalize_fallback() {
        struct ResetForceErrorGuard;
        impl Drop for ResetForceErrorGuard {
            fn drop(&mut self) {
                FORCE_FD_REAL_PATH_ERROR.with(|flag| flag.set(false));
            }
        }

        let root = tempfile::tempdir().unwrap();
        let ws = root.path().canonicalize().unwrap().join("ws");
        std::fs::create_dir_all(&ws).unwrap();
        let real_file = ws.join("real.txt");
        std::fs::write(&real_file, "inside-workspace").unwrap();
        let missing_child = ws.join("new_child.txt");
        let missing_nested = ws.join("nested/deeper/new_child.txt");

        let allowed = format!("{}/**", ws.display());
        let config = SafetyConfig {
            allowed_paths: vec![allowed],
            denied_paths: vec![],
            protected_branches: vec![],
            require_confirmation: vec![],
            strict_permissions: false,
            permissions: vec![],
            trust_gate_tool_results: true,
        };
        let validator = PathValidator::new(&config, ws);

        // Baseline: all three validate cleanly when `fd_real_path` works.
        assert!(validator.validate(&real_file.to_string_lossy()).is_ok());
        assert!(validator.validate(&missing_child.to_string_lossy()).is_ok());
        assert!(validator
            .validate(&missing_nested.to_string_lossy())
            .is_ok());

        // Simulate `fd_real_path` returning an error after `open(O_NOFOLLOW)` has
        // already succeeded: `validate` must fail closed with
        // `PathCanonicalizationFailed` rather than falling back to `canonicalize`.
        FORCE_FD_REAL_PATH_ERROR.with(|flag| flag.set(true));
        let _guard = ResetForceErrorGuard;

        for probe in [&real_file, &missing_child, &missing_nested] {
            let err = validator
                .validate(&probe.to_string_lossy())
                .expect_err("descriptor resolution failure must fail closed");
            assert!(
                matches!(
                    err,
                    SelfwareError::Safety(SafetyError::PathCanonicalizationFailed { .. })
                ),
                "expected PathCanonicalizationFailed for {}, got: {err:?}",
                probe.display()
            );
        }

        drop(_guard);
        assert!(validator.validate(&real_file.to_string_lossy()).is_ok());
    }

    #[test]
    fn w39_4_localappdata_selfware_is_permitted_while_chrome_credentials_roaming_and_root_stay_blocked(
    ) {
        let _env = crate::test_support::EnvGuard::capture(&["LOCALAPPDATA", "APPDATA"]);
        let root = tempfile::tempdir().unwrap();
        let canon_root = normalize_path(root.path());

        let ws = canon_root.join("workspace");
        let fake_appdata = canon_root.join("Users").join("Alice").join("AppData");
        let fake_local = fake_appdata.join("Local");
        let fake_roaming = fake_appdata.join("Roaming");
        let selfware_models = fake_local.join("selfware").join("models");
        let chrome_user_data = fake_local.join("Google").join("Chrome").join("User Data");
        let ms_credentials = fake_local.join("Microsoft").join("Credentials");
        let roaming_creds = fake_roaming.join("Microsoft").join("Credentials");

        for dir in [
            &ws,
            &selfware_models,
            &chrome_user_data,
            &ms_credentials,
            &roaming_creds,
        ] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let gguf_file = selfware_models.join("functiongemma-270m-it.gguf");
        std::fs::write(&gguf_file, b"GGUF-test").unwrap();
        std::fs::write(chrome_user_data.join("Local State"), b"secret-chrome").unwrap();
        std::fs::write(ms_credentials.join("DPAPI_Master"), b"secret-dpapi").unwrap();
        std::fs::write(roaming_creds.join("vault.dat"), b"secret-roaming").unwrap();

        std::env::set_var("LOCALAPPDATA", &fake_local);
        std::env::set_var("APPDATA", &fake_roaming);

        // 1. Scoped `%LOCALAPPDATA%\selfware/**` allowlist permits BOTH `%LOCALAPPDATA%\selfware\...`
        //    and `%LOCALAPPDATA%/selfware/...` for Selfware's own model/cache artifacts.
        let scoped_cfg = SafetyConfig {
            allowed_paths: vec![
                format!("{}/**", ws.display()),
                r"%LOCALAPPDATA%\selfware/**".to_string(),
            ],
            denied_paths: vec![],
            protected_branches: vec![],
            require_confirmation: vec![],
            strict_permissions: false,
            permissions: vec![],
            trust_gate_tool_results: true,
        };
        let validator = PathValidator::new(&scoped_cfg, ws.clone());

        assert!(
            validator
                .validate(r"%LOCALAPPDATA%\selfware\models\functiongemma-270m-it.gguf")
                .is_ok(),
            "backslash %LOCALAPPDATA%\\selfware model artifact must be permitted"
        );
        assert!(
            validator
                .validate("%LOCALAPPDATA%/selfware/models/functiongemma-270m-it.gguf")
                .is_ok(),
            "forward-slash %LOCALAPPDATA%/selfware model artifact must be permitted"
        );
        assert!(
            validator
                .validate_for_write(r"%LOCALAPPDATA%\selfware\cache\containment_ledger.json")
                .is_ok(),
            "prospective cache artifact under %LOCALAPPDATA%\\selfware must be permitted"
        );
        assert!(
            validator
                .open_regular_file(r"%LOCALAPPDATA%\selfware\models\functiongemma-270m-it.gguf")
                .is_ok(),
            "open_regular_file must also resolve %LOCALAPPDATA%\\selfware"
        );

        // 2. Sibling `%LOCALAPPDATA%` sensitive directories, `%LOCALAPPDATA%` root,
        //    traversal out of `%LOCALAPPDATA%\selfware`, and `%APPDATA%\Roaming\...` MUST stay blocked!
        for forbidden in [
            r"%LOCALAPPDATA%",
            r"%LOCALAPPDATA%\",
            "%LOCALAPPDATA%/",
            r"%LOCALAPPDATA%\Google\Chrome\User Data",
            r"%LOCALAPPDATA%\Google\Chrome\User Data\Local State",
            "%LOCALAPPDATA%/Google/Chrome/User Data/Local State",
            r"%LOCALAPPDATA%\Microsoft\Credentials",
            r"%LOCALAPPDATA%\Microsoft\Credentials\DPAPI_Master",
            r"%LOCALAPPDATA%\selfware\..\Google\Chrome\User Data\Local State",
            r"%LOCALAPPDATA%\selfware\..\Microsoft\Credentials\DPAPI_Master",
            r"%APPDATA%\Roaming\Microsoft\Credentials",
            r"%APPDATA%\Microsoft\Credentials\vault.dat",
            "%25LOCALAPPDATA%25/Google/Chrome/User Data",
        ] {
            assert!(
                validator.validate(forbidden).is_err(),
                "expected `{forbidden}` to be strictly blocked"
            );
            assert!(
                validator.validate_for_write(forbidden).is_err(),
                "expected `{forbidden}` write to be strictly blocked"
            );
        }

        // 3. Even if an operator misconfigured an overly broad `allowed_paths` covering the
        //    entire `AppData` tree or `%LOCALAPPDATA%/**`, defense-in-depth AppData scoping
        //    STILL blocks Chrome User Data, Microsoft Credentials, Roaming, and AppData roots
        //    while permitting `AppData/Local/selfware/...`!
        let broad_cfg = SafetyConfig {
            allowed_paths: vec![
                format!("{}/**", canon_root.display()),
                r"%LOCALAPPDATA%/**".to_string(),
                r"%APPDATA%/**".to_string(),
            ],
            denied_paths: vec![],
            protected_branches: vec![],
            require_confirmation: vec![],
            strict_permissions: false,
            permissions: vec![],
            trust_gate_tool_results: true,
        };
        let broad_validator = PathValidator::new(&broad_cfg, ws);

        assert!(
            broad_validator
                .validate(&gguf_file.to_string_lossy())
                .is_ok(),
            "AppData/Local/selfware artifact remains allowed"
        );
        for forbidden_expanded in [
            fake_appdata.to_string_lossy().into_owned(),
            fake_local.to_string_lossy().into_owned(),
            fake_roaming.to_string_lossy().into_owned(),
            chrome_user_data
                .join("Local State")
                .to_string_lossy()
                .into_owned(),
            ms_credentials
                .join("DPAPI_Master")
                .to_string_lossy()
                .into_owned(),
            roaming_creds
                .join("vault.dat")
                .to_string_lossy()
                .into_owned(),
        ] {
            assert!(
                broad_validator.validate(&forbidden_expanded).is_err(),
                "broad allowed_paths must NEVER unlock `{forbidden_expanded}`"
            );
        }

        // 4. Benign IIS `%uXXXX` literal filenames and in-workspace relative subdirectories
        //    must NOT be misclassified as Windows `%ENVVAR%` tokens or host `AppData` roots.
        for benign_in_workspace in [
            "%u002e%u002e%u002fetc%u002fpasswd",
            "subdir/..%u2216..%u2216..%u2216etc%u2216passwd",
            "~/AppData/Local/Programs/config.json",
        ] {
            assert!(
                validator.validate(benign_in_workspace).is_ok(),
                "in-workspace relative literal `{benign_in_workspace}` must not false-positive"
            );
        }
    }
}
