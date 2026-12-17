//! Safe-Unlink Tombstones & Unified Device Transaction Journal (`ML-09`)
//!
//! Provides:
//! - A process-wide monotonic sequence generator ([`next_global_undo_seq`]) shared
//!   across `EditHistory` and [`DeviceTransactionJournal`] for exact causal `/undo`
//!   and `/redo` ordering.
//! - Descriptor-pinned created-file tombstone unlinking ([`unlink_created_file_guarded`])
//!   that refuses symlinks (`O_NOFOLLOW`), hardlinks (`nlink != 1`), oversized files,
//!   inode swaps (`fstatat` `(dev, ino)` match), and post-creation content drift.
//! - Guarded byte-level file pre-images ([`FileBytesPreImage`]) and device transaction
//!   pre-images ([`DevicePreImage`]) covering `ScheduleStore`, `AccessState`, and
//!   `ModelSwitch`.

// Built ahead of full wiring across session/agent/CLI layers; keep dead_code allowed
// module-wide while enforcing unused-import/variable and clippy cleanliness.
#![allow(dead_code)]

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Maximum file size (10 MiB) accepted for guarded tombstone drift verification
/// and [`FileBytesPreImage`] capture/restore.
pub const MAX_GUARDED_FILE_BYTES: u64 = 10 * 1024 * 1024;

/// Default maximum number of undo/redo entries retained in [`DeviceTransactionJournal`].
pub const DEFAULT_MAX_DEVICE_JOURNAL_ENTRIES: usize = 100;

static GLOBAL_UNDO_SEQ: AtomicU64 = AtomicU64::new(1);

/// Allocate the next process-wide monotonic causal `undo_seq` value (starting at `1`),
/// shared by `EditHistory` and [`DeviceTransactionJournal`].
pub fn next_global_undo_seq() -> u64 {
    GLOBAL_UNDO_SEQ.fetch_add(1, Ordering::SeqCst)
}

/// Compute the lowercase hex-encoded SHA-256 digest of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(bytes))
}

/// Outcome of attempting to unlink a newly-created file tombstone during undo/redo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CreatedUnlinkOutcome {
    /// Created file matched its expected post-create SHA-256 digest and was unlinked.
    UnlinkedCreated,
    /// Target path is already absent on disk — nothing to unlink.
    AlreadyAbsent,
    /// Refused to unlink because the file drifted, lacked an expected digest, or was
    /// replaced with a symlink, non-regular file, or multi-link (`nlink != 1`) inode.
    SkippedDriftedCreate(String),
}

#[cfg(unix)]
fn is_macos_os_firmlink_root(path: &Path) -> bool {
    cfg!(target_os = "macos") && matches!(path.to_str(), Some("/tmp" | "/var" | "/etc" | "/home"))
}

#[cfg(unix)]
fn open_parent_dir_nofollow(parent: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;

    let mut flags = libc::O_DIRECTORY | libc::O_CLOEXEC;
    if !is_macos_os_firmlink_root(parent) {
        flags |= libc::O_NOFOLLOW;
    }
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(flags)
        .open(parent)
}

/// Safely unlink a newly-created file tombstone only when its live descriptor still
/// holds the exact post-creation regular-file content (`expected_after_sha256`).
///
/// On Unix:
/// - Opens `path` with `O_RDONLY | O_NOFOLLOW | O_CLOEXEC | O_NONBLOCK`.
/// - Enforces `!is_symlink()`, `is_file()`, `nlink == 1`, and `len <= 10 MiB`.
/// - Reads bytes from that exact open descriptor and verifies `sha256_hex(&bytes)`.
/// - Opens the parent directory (`O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC`), verifies
///   `fstatat(..., AT_SYMLINK_NOFOLLOW)` still points to the same `(dev, ino)` with
///   `nlink == 1`, unlinks via `unlinkat(dirfd, c_leaf, 0)`, and calls `fsync` on `dirfd`.
pub fn unlink_created_file_guarded(
    path: &Path,
    expected_after_sha256: Option<&str>,
) -> CreatedUnlinkOutcome {
    let Some(expected_hash) = expected_after_sha256
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return CreatedUnlinkOutcome::SkippedDriftedCreate(
            "missing expected post-create SHA-256 digest".to_string(),
        );
    };
    let Some(leaf_os) = path.file_name() else {
        return CreatedUnlinkOutcome::SkippedDriftedCreate(format!(
            "refusing to unlink path without terminal file name: {}",
            path.display()
        ));
    };

    #[cfg(unix)]
    {
        unlink_created_file_guarded_unix(path, leaf_os, expected_hash)
    }
    #[cfg(not(unix))]
    {
        let _ = leaf_os;
        unlink_created_file_guarded_non_unix(path, expected_hash)
    }
}

#[cfg(unix)]
fn unlink_created_file_guarded_unix(
    path: &Path,
    leaf_os: &std::ffi::OsStr,
    expected_hash: &str,
) -> CreatedUnlinkOutcome {
    use std::io::Read;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    use std::os::unix::io::AsRawFd;

    let file = match std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return CreatedUnlinkOutcome::AlreadyAbsent;
        }
        Err(e) if e.raw_os_error() == Some(libc::ELOOP) => {
            return CreatedUnlinkOutcome::SkippedDriftedCreate(format!(
                "refusing to unlink symlink `{}` (ELOOP)",
                path.display()
            ));
        }
        Err(e) => {
            return CreatedUnlinkOutcome::SkippedDriftedCreate(format!(
                "refusing to open `{}` for guarded unlink: {e}",
                path.display()
            ));
        }
    };

    let meta = match file.metadata() {
        Ok(m) => m,
        Err(e) => {
            return CreatedUnlinkOutcome::SkippedDriftedCreate(format!(
                "failed to stat open descriptor for `{}`: {e}",
                path.display()
            ));
        }
    };
    if !meta.file_type().is_file() {
        return CreatedUnlinkOutcome::SkippedDriftedCreate(format!(
            "refusing to unlink non-regular file `{}`",
            path.display()
        ));
    }
    if meta.nlink() != 1 {
        return CreatedUnlinkOutcome::SkippedDriftedCreate(format!(
            "refusing to unlink hardlinked or unlinked file `{}` (nlink={})",
            path.display(),
            meta.nlink()
        ));
    }
    if meta.len() > MAX_GUARDED_FILE_BYTES {
        return CreatedUnlinkOutcome::SkippedDriftedCreate(format!(
            "refusing to unlink oversized file `{}` ({} bytes > {} byte cap)",
            path.display(),
            meta.len(),
            MAX_GUARDED_FILE_BYTES
        ));
    }

    let mut bytes = Vec::with_capacity(meta.len() as usize);
    if let Err(e) = (&file)
        .take(MAX_GUARDED_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
    {
        return CreatedUnlinkOutcome::SkippedDriftedCreate(format!(
            "failed to read `{}` for drift check: {e}",
            path.display()
        ));
    }
    if bytes.len() as u64 > MAX_GUARDED_FILE_BYTES {
        return CreatedUnlinkOutcome::SkippedDriftedCreate(format!(
            "refusing to unlink `{}`: grew past {} byte cap during read",
            path.display(),
            MAX_GUARDED_FILE_BYTES
        ));
    }
    let actual_hash = sha256_hex(&bytes);
    if !actual_hash.eq_ignore_ascii_case(expected_hash) {
        return CreatedUnlinkOutcome::SkippedDriftedCreate(format!(
            "created file `{}` drifted since creation (expected sha256 {}, found {})",
            path.display(),
            expected_hash,
            actual_hash
        ));
    }

    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let dir_file = match open_parent_dir_nofollow(parent) {
        Ok(d) => d,
        Err(e) => {
            return CreatedUnlinkOutcome::SkippedDriftedCreate(format!(
                "refusing to open parent directory `{}` for guarded unlink: {e}",
                parent.display()
            ));
        }
    };
    let Ok(c_leaf) = std::ffi::CString::new(leaf_os.as_bytes()) else {
        return CreatedUnlinkOutcome::SkippedDriftedCreate(format!(
            "invalid NUL byte in file name `{}`",
            path.display()
        ));
    };

    let mut fd_stat: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(file.as_raw_fd(), &mut fd_stat) } != 0 {
        let err = std::io::Error::last_os_error();
        return CreatedUnlinkOutcome::SkippedDriftedCreate(format!(
            "fstat failed on `{}`: {err}",
            path.display()
        ));
    }

    let mut at_stat: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe {
        libc::fstatat(
            dir_file.as_raw_fd(),
            c_leaf.as_ptr(),
            &mut at_stat,
            libc::AT_SYMLINK_NOFOLLOW,
        )
    } != 0
    {
        let err = std::io::Error::last_os_error();
        if err.kind() == std::io::ErrorKind::NotFound {
            return CreatedUnlinkOutcome::AlreadyAbsent;
        }
        return CreatedUnlinkOutcome::SkippedDriftedCreate(format!(
            "fstatat failed on `{}`: {err}",
            path.display()
        ));
    }

    if (at_stat.st_mode & libc::S_IFMT) != libc::S_IFREG {
        return CreatedUnlinkOutcome::SkippedDriftedCreate(format!(
            "directory entry `{}` is no longer a regular file",
            path.display()
        ));
    }
    if at_stat.st_dev != fd_stat.st_dev || at_stat.st_ino != fd_stat.st_ino {
        return CreatedUnlinkOutcome::SkippedDriftedCreate(format!(
            "directory entry `{}` changed inode during drift check",
            path.display()
        ));
    }
    #[allow(clippy::unnecessary_cast)]
    let at_nlink = at_stat.st_nlink as u64;
    if at_nlink != 1 {
        return CreatedUnlinkOutcome::SkippedDriftedCreate(format!(
            "refusing to unlink `{}` with nlink={at_nlink}",
            path.display()
        ));
    }

    if unsafe { libc::unlinkat(dir_file.as_raw_fd(), c_leaf.as_ptr(), 0) } != 0 {
        let err = std::io::Error::last_os_error();
        if err.kind() == std::io::ErrorKind::NotFound {
            return CreatedUnlinkOutcome::AlreadyAbsent;
        }
        return CreatedUnlinkOutcome::SkippedDriftedCreate(format!(
            "unlinkat failed on `{}`: {err}",
            path.display()
        ));
    }
    drop(file);
    let _ = dir_file.sync_all();
    CreatedUnlinkOutcome::UnlinkedCreated
}

#[cfg(not(unix))]
fn unlink_created_file_guarded_non_unix(path: &Path, expected_hash: &str) -> CreatedUnlinkOutcome {
    use std::io::Read;

    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return CreatedUnlinkOutcome::AlreadyAbsent;
        }
        Err(e) => {
            return CreatedUnlinkOutcome::SkippedDriftedCreate(format!(
                "failed to stat `{}`: {e}",
                path.display()
            ));
        }
    };
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return CreatedUnlinkOutcome::SkippedDriftedCreate(format!(
            "refusing to unlink symlink or non-regular file `{}`",
            path.display()
        ));
    }
    if meta.len() > MAX_GUARDED_FILE_BYTES {
        return CreatedUnlinkOutcome::SkippedDriftedCreate(format!(
            "refusing to unlink oversized file `{}` ({} bytes > {} byte cap)",
            path.display(),
            meta.len(),
            MAX_GUARDED_FILE_BYTES
        ));
    }
    let file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return CreatedUnlinkOutcome::AlreadyAbsent;
        }
        Err(e) => {
            return CreatedUnlinkOutcome::SkippedDriftedCreate(format!(
                "failed to open `{}`: {e}",
                path.display()
            ));
        }
    };
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    if let Err(e) = file
        .take(MAX_GUARDED_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
    {
        return CreatedUnlinkOutcome::SkippedDriftedCreate(format!(
            "failed to read `{}`: {e}",
            path.display()
        ));
    }
    if bytes.len() as u64 > MAX_GUARDED_FILE_BYTES {
        return CreatedUnlinkOutcome::SkippedDriftedCreate(format!(
            "refusing to unlink `{}`: grew past {} byte cap",
            path.display(),
            MAX_GUARDED_FILE_BYTES
        ));
    }
    let actual_hash = sha256_hex(&bytes);
    if !actual_hash.eq_ignore_ascii_case(expected_hash) {
        return CreatedUnlinkOutcome::SkippedDriftedCreate(format!(
            "created file `{}` drifted since creation (expected sha256 {}, found {})",
            path.display(),
            expected_hash,
            actual_hash
        ));
    }
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() || !m.file_type().is_file() => {
            return CreatedUnlinkOutcome::SkippedDriftedCreate(format!(
                "refusing to unlink symlink or non-regular file `{}`",
                path.display()
            ));
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return CreatedUnlinkOutcome::AlreadyAbsent;
        }
        Err(e) => {
            return CreatedUnlinkOutcome::SkippedDriftedCreate(format!(
                "failed to re-stat `{}` before remove: {e}",
                path.display()
            ));
        }
    }
    match std::fs::remove_file(path) {
        Ok(()) => CreatedUnlinkOutcome::UnlinkedCreated,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => CreatedUnlinkOutcome::AlreadyAbsent,
        Err(e) => CreatedUnlinkOutcome::SkippedDriftedCreate(format!(
            "failed to remove `{}`: {e}",
            path.display()
        )),
    }
}

fn read_guarded_regular_file(path: &Path) -> std::io::Result<Option<(Vec<u8>, Option<u32>)>> {
    use std::io::Read;

    let sym_meta = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if sym_meta.file_type().is_symlink() || !sym_meta.file_type().is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("refusing symlink or non-regular file: {}", path.display()),
        ));
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};

        if sym_meta.nlink() != 1 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "refusing hardlinked file `{}` (nlink={})",
                    path.display(),
                    sym_meta.nlink()
                ),
            ));
        }
        let file = match std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
            .open(path)
        {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let fd_meta = file.metadata()?;
        if !fd_meta.file_type().is_file() || fd_meta.nlink() != 1 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "refusing non-regular or hardlinked descriptor for `{}`",
                    path.display()
                ),
            ));
        }
        if (fd_meta.dev(), fd_meta.ino()) != (sym_meta.dev(), sym_meta.ino()) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("inode changed while opening `{}`", path.display()),
            ));
        }
        if fd_meta.len() > MAX_GUARDED_FILE_BYTES {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "file `{}` exceeds {} byte guarded cap",
                    path.display(),
                    MAX_GUARDED_FILE_BYTES
                ),
            ));
        }
        let mut buf = Vec::with_capacity(fd_meta.len() as usize);
        file.take(MAX_GUARDED_FILE_BYTES + 1)
            .read_to_end(&mut buf)?;
        if buf.len() as u64 > MAX_GUARDED_FILE_BYTES {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "file `{}` grew past {} byte guarded cap",
                    path.display(),
                    MAX_GUARDED_FILE_BYTES
                ),
            ));
        }
        let mode = Some(fd_meta.permissions().mode() & 0o777);
        Ok(Some((buf, mode)))
    }

    #[cfg(not(unix))]
    {
        if sym_meta.len() > MAX_GUARDED_FILE_BYTES {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "file `{}` exceeds {} byte guarded cap",
                    path.display(),
                    MAX_GUARDED_FILE_BYTES
                ),
            ));
        }
        let file = match std::fs::File::open(path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let mut buf = Vec::with_capacity(sym_meta.len() as usize);
        file.take(MAX_GUARDED_FILE_BYTES + 1)
            .read_to_end(&mut buf)?;
        if buf.len() as u64 > MAX_GUARDED_FILE_BYTES {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "file `{}` grew past {} byte guarded cap",
                    path.display(),
                    MAX_GUARDED_FILE_BYTES
                ),
            ));
        }
        Ok(Some((buf, None)))
    }
}

fn write_guarded_regular_file_atomically(
    destination: &Path,
    bytes: &[u8],
    unix_mode: u32,
) -> std::io::Result<()> {
    use std::io::Write;

    match std::fs::symlink_metadata(destination) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!(
                        "refusing to restore over non-regular destination `{}`",
                        destination.display()
                    ),
                ));
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if meta.nlink() != 1 {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        format!(
                            "refusing to restore over hardlinked destination `{}` (nlink={})",
                            destination.display(),
                            meta.nlink()
                        ),
                    ));
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }

    let parent = destination
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let parent_meta = std::fs::symlink_metadata(parent)?;
    let allow_root_link = {
        #[cfg(unix)]
        {
            is_macos_os_firmlink_root(parent)
        }
        #[cfg(not(unix))]
        {
            false
        }
    };
    if !allow_root_link
        && (parent_meta.file_type().is_symlink() || !parent_meta.file_type().is_dir())
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "refusing to restore inside symlinked or non-directory parent `{}`",
                parent.display()
            ),
        ));
    }

    let target_mode = unix_mode & 0o777;
    let (temporary, mut file) =
        crate::session::checkpoint::create_atomic_temp_file(destination, 0o600)?;
    let write_result = (|| -> std::io::Result<()> {
        file.write_all(bytes)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(std::fs::Permissions::from_mode(target_mode))?;
        }
        #[cfg(not(unix))]
        let _ = target_mode;
        file.sync_all()?;
        drop(file);
        crate::session::checkpoint::replace_atomically(&temporary, destination)?;
        #[cfg(unix)]
        {
            if let Ok(dir_file) = open_parent_dir_nofollow(parent) {
                let _ = dir_file.sync_all();
            }
        }
        Ok(())
    })();
    if write_result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    write_result
}

/// Byte-level file pre-image with post-mutation SHA-256 drift sealing, used to
/// revert or redo schedule-store, config-file, and trust-store mutations safely.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileBytesPreImage {
    pub path: PathBuf,
    pub existed_before: bool,
    pub bytes: Option<Vec<u8>>,
    pub unix_mode: Option<u32>,
    pub after_sha256: Option<String>,
}

impl FileBytesPreImage {
    /// Sentinel stored in [`Self::after_sha256`] when [`Self::seal_after`] observes
    /// that the file is absent after the transaction (e.g., sealing a redo entry
    /// right after undo unlinked a newly-created file).
    pub const ABSENT_AFTER_SHA256: &'static str = "absent";

    /// Capture the pre-mutation state of `path` using `symlink_metadata` + `O_NOFOLLOW`.
    /// Refuses symlinks, non-regular files, hardlinks (`nlink != 1`), and files `> 10 MiB`.
    pub fn capture_before(path: &Path) -> std::io::Result<Self> {
        match read_guarded_regular_file(path)? {
            Some((bytes, unix_mode)) => Ok(Self {
                path: path.to_path_buf(),
                existed_before: true,
                bytes: Some(bytes),
                unix_mode,
                after_sha256: None,
            }),
            None => Ok(Self {
                path: path.to_path_buf(),
                existed_before: false,
                bytes: None,
                unix_mode: None,
                after_sha256: None,
            }),
        }
    }

    /// Record the post-mutation `after_sha256` digest of [`Self::path`] so later
    /// [`Self::restore_guarded`] calls detect any external drift.
    pub fn seal_after(&mut self) -> std::io::Result<()> {
        match read_guarded_regular_file(&self.path)? {
            Some((bytes, _mode)) => {
                self.after_sha256 = Some(sha256_hex(&bytes));
                Ok(())
            }
            None => {
                self.after_sha256 = Some(Self::ABSENT_AFTER_SHA256.to_string());
                Ok(())
            }
        }
    }

    /// Verify that on-disk bytes have not drifted from [`Self::after_sha256`], then
    /// either atomically restore [`Self::bytes`] (with captured [`Self::unix_mode`] or
    /// `0o600`) or unlink the newly-created file via [`unlink_created_file_guarded`].
    pub fn restore_guarded(&self) -> Result<String, String> {
        if !self.existed_before {
            return match unlink_created_file_guarded(&self.path, self.after_sha256.as_deref()) {
                CreatedUnlinkOutcome::UnlinkedCreated => {
                    Ok(format!("Unlinked newly created {}", self.path.display()))
                }
                CreatedUnlinkOutcome::AlreadyAbsent => {
                    Ok(format!("{} already absent", self.path.display()))
                }
                CreatedUnlinkOutcome::SkippedDriftedCreate(reason) => Err(reason),
            };
        }

        let Some(expected_after) = self.after_sha256.as_deref() else {
            return Err(format!(
                "refusing to restore `{}`: pre-image was not sealed with after_sha256",
                self.path.display()
            ));
        };
        let Some(ref restore_bytes) = self.bytes else {
            return Err(format!(
                "refusing to restore `{}`: existed_before is true but pre-image bytes are missing",
                self.path.display()
            ));
        };

        let on_disk = read_guarded_regular_file(&self.path)
            .map_err(|e| format!("refusing to restore `{}`: {e}", self.path.display()))?;
        if expected_after == Self::ABSENT_AFTER_SHA256 {
            if let Some((found_bytes, _)) = on_disk {
                return Err(format!(
                    "refusing to restore `{}`: expected absent file, found {} bytes on disk",
                    self.path.display(),
                    found_bytes.len()
                ));
            }
        } else {
            let Some((current_bytes, _)) = on_disk else {
                return Err(format!(
                    "refusing to restore `{}`: file was deleted externally since transaction",
                    self.path.display()
                ));
            };
            let actual_after = sha256_hex(&current_bytes);
            if !actual_after.eq_ignore_ascii_case(expected_after) {
                return Err(format!(
                    "refusing to restore `{}`: on-disk content drifted (expected sha256 {}, found {})",
                    self.path.display(),
                    expected_after,
                    actual_after
                ));
            }
        }

        let target_mode = self.unix_mode.unwrap_or(0o600) & 0o777;
        write_guarded_regular_file_atomically(&self.path, restore_bytes, target_mode).map_err(
            |e| {
                format!(
                    "failed to restore `{}` atomically: {e}",
                    self.path.display()
                )
            },
        )?;
        Ok(format!(
            "Restored {} ({} bytes)",
            self.path.display(),
            restore_bytes.len()
        ))
    }
}

/// Reversible pre-image of a host/device-level mutation outside workspace text edits.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone)]
pub enum DevicePreImage {
    /// Mutation to the scheduled-jobs JSON store (`schedules.json`).
    ScheduleStore(FileBytesPreImage),
    /// Live or persisted `/access` mutation (`SafetyConfig`, `selfware.toml`,
    /// `trusted_repos`, and/or POSIX file permission modes).
    AccessState {
        safety_before: crate::config::SafetyConfig,
        config_file: Option<FileBytesPreImage>,
        trust_file: Option<FileBytesPreImage>,
        modes_before: Vec<(PathBuf, u32)>,
    },
    /// Live model/endpoint switch (including local boot-server runtime state).
    ModelSwitch {
        prev_endpoint: String,
        prev_model: String,
        prev_context_length: usize,
        prev_max_tokens: usize,
        prev_boot_server: crate::boot::model::BootServerRuntimeSnapshot,
    },
    /// On-the-fly working-directory and/or `[safety]` access remediation (`WorkdirAssist` / `JitAccess`).
    WorkdirAndAccess {
        prev_workdir: PathBuf,
        safety_before: crate::config::SafetyConfig,
        config_file: Option<FileBytesPreImage>,
        trust_file: Option<FileBytesPreImage>,
    },
}

impl DevicePreImage {
    /// Short domain tag for summary/timeline output.
    pub fn kind_label(&self) -> &'static str {
        match self {
            Self::ScheduleStore(_) => "schedule",
            Self::AccessState { .. } => "access",
            Self::ModelSwitch { .. } => "model",
            Self::WorkdirAndAccess { .. } => "workdir_access",
        }
    }

    /// Seal all nested [`FileBytesPreImage`] entries after the forward mutation completes.
    pub fn seal_files_after(&mut self) -> std::io::Result<()> {
        match self {
            Self::ScheduleStore(ref mut store) => store.seal_after(),
            Self::AccessState {
                ref mut config_file,
                ref mut trust_file,
                ..
            }
            | Self::WorkdirAndAccess {
                ref mut config_file,
                ref mut trust_file,
                ..
            } => {
                if let Some(cf) = config_file {
                    cf.seal_after()?;
                }
                if let Some(tf) = trust_file {
                    tf.seal_after()?;
                }
                Ok(())
            }
            Self::ModelSwitch { .. } => Ok(()),
        }
    }

    /// Atomically restore `config_file` and `trust_file` from a
    /// [`DevicePreImage::WorkdirAndAccess`] pre-image and construct the inverse
    /// `WorkdirAndAccess` pre-image for `/redo`, rolling back `config_file` if
    /// `trust_file` restoration fails.
    pub fn restore_workdir_and_access_files_with_inverse(
        prev_workdir: &Path,
        safety_before: &crate::config::SafetyConfig,
        config_file: Option<&FileBytesPreImage>,
        trust_file: Option<&FileBytesPreImage>,
        current_workdir: &Path,
        current_safety: &crate::config::SafetyConfig,
    ) -> Result<(Self, PathBuf, crate::config::SafetyConfig), String> {
        let mut inv_config = config_file
            .map(|cf| FileBytesPreImage::capture_before(&cf.path))
            .transpose()
            .map_err(|e| format!("failed capturing inverse config pre-image: {e}"))?;
        let inv_trust = trust_file
            .map(|tf| FileBytesPreImage::capture_before(&tf.path))
            .transpose()
            .map_err(|e| format!("failed capturing inverse trust pre-image: {e}"))?;

        if let Some(cf) = config_file {
            cf.restore_guarded()?;
            if let Some(ref mut ic) = inv_config {
                let _ = ic.seal_after();
            }
        }
        if let Some(tf) = trust_file {
            if let Err(e) = tf.restore_guarded() {
                if let Some(ref ic) = inv_config {
                    let _ = ic.restore_guarded();
                }
                return Err(e);
            }
        }

        let mut inv_pre = Self::WorkdirAndAccess {
            prev_workdir: current_workdir.to_path_buf(),
            safety_before: current_safety.clone(),
            config_file: inv_config,
            trust_file: inv_trust,
        };
        inv_pre
            .seal_files_after()
            .map_err(|e| format!("failed sealing inverse WorkdirAndAccess pre-images: {e}"))?;

        Ok((inv_pre, prev_workdir.to_path_buf(), safety_before.clone()))
    }
}

/// Recorded device-level transaction entry ordered causally via [`Self::undo_seq`].
#[derive(Debug, Clone)]
pub struct DeviceTxEntry {
    /// Process-wide monotonic sequence number from [`next_global_undo_seq`].
    pub undo_seq: u64,
    /// UTC timestamp when this transaction entry was recorded.
    pub timestamp: DateTime<Utc>,
    /// Human-readable description of the transaction.
    pub description: String,
    /// Pre-image needed to revert (or re-apply) this transaction.
    pub pre_image: DevicePreImage,
}

impl DeviceTxEntry {
    /// Create a new transaction entry allocating the next [`next_global_undo_seq`].
    pub fn new(description: impl Into<String>, pre_image: DevicePreImage) -> Self {
        Self::with_seq(next_global_undo_seq(), description, pre_image)
    }

    /// Create a transaction entry preserving an explicit `undo_seq` (e.g., when
    /// building an inverse redo/undo entry during `/undo` or `/redo`).
    pub fn with_seq(
        undo_seq: u64,
        description: impl Into<String>,
        pre_image: DevicePreImage,
    ) -> Self {
        Self {
            undo_seq,
            timestamp: Utc::now(),
            description: description.into(),
            pre_image,
        }
    }

    /// Wall-clock local `HH:MM:SS` timestamp matching `EditCheckpoint::formatted_time`.
    pub fn formatted_time(&self) -> String {
        self.timestamp
            .with_timezone(&chrono::Local)
            .format("%H:%M:%S")
            .to_string()
    }
}

/// Causal undo/redo journal for host/device-level transactions (`ScheduleStore`,
/// `AccessState`, `ModelSwitch`), interleaved with `EditHistory` via [`next_global_undo_seq`].
#[derive(Debug, Clone)]
pub struct DeviceTransactionJournal {
    undo_stack: Vec<DeviceTxEntry>,
    redo_stack: Vec<DeviceTxEntry>,
    max_entries: usize,
}

impl Default for DeviceTransactionJournal {
    fn default() -> Self {
        Self::new()
    }
}

impl DeviceTransactionJournal {
    /// Create an empty journal bounded to [`DEFAULT_MAX_DEVICE_JOURNAL_ENTRIES`].
    pub fn new() -> Self {
        Self::with_max_entries(DEFAULT_MAX_DEVICE_JOURNAL_ENTRIES)
    }

    /// Create an empty journal with a custom entry cap (`>= 1`).
    pub fn with_max_entries(max_entries: usize) -> Self {
        Self {
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            max_entries: max_entries.max(1),
        }
    }

    /// Record a new forward device transaction, clearing any invalidated redo branch
    /// and returning its allocated causal `undo_seq`.
    pub fn record(&mut self, description: impl Into<String>, pre_image: DevicePreImage) -> u64 {
        let seq = next_global_undo_seq();
        self.record_with_seq(seq, description, pre_image)
    }

    /// Record a new forward device transaction with a pre-allocated `undo_seq`,
    /// clearing any invalidated redo branch.
    pub fn record_with_seq(
        &mut self,
        undo_seq: u64,
        description: impl Into<String>,
        pre_image: DevicePreImage,
    ) -> u64 {
        self.redo_stack.clear();
        self.push_undo(DeviceTxEntry::with_seq(undo_seq, description, pre_image));
        undo_seq
    }

    /// Peek the `undo_seq` of the most recent undoable device transaction.
    pub fn peek_undo_seq(&self) -> Option<u64> {
        self.undo_stack.last().map(|entry| entry.undo_seq)
    }

    /// Peek the `undo_seq` of the next redoable device transaction.
    pub fn peek_redo_seq(&self) -> Option<u64> {
        self.redo_stack.last().map(|entry| entry.undo_seq)
    }

    /// Pop the most recent undoable transaction entry from the undo stack.
    pub fn pop_for_undo(&mut self) -> Option<DeviceTxEntry> {
        self.undo_stack.pop()
    }

    /// Push an inverse redo entry onto the redo stack after reverting a transaction.
    pub fn push_redo(&mut self, entry: DeviceTxEntry) {
        self.redo_stack.push(entry);
        if self.redo_stack.len() > self.max_entries {
            let overflow = self.redo_stack.len() - self.max_entries;
            self.redo_stack.drain(0..overflow);
        }
    }

    /// Pop the next redoable transaction entry from the redo stack.
    pub fn pop_for_redo(&mut self) -> Option<DeviceTxEntry> {
        self.redo_stack.pop()
    }

    /// Push an entry onto the undo stack without clearing [`Self::redo_entries`]
    /// (used when completing `/redo` or rolling back an aborted `/undo`).
    pub fn push_undo(&mut self, entry: DeviceTxEntry) {
        self.undo_stack.push(entry);
        if self.undo_stack.len() > self.max_entries {
            let overflow = self.undo_stack.len() - self.max_entries;
            self.undo_stack.drain(0..overflow);
        }
    }

    /// Number of undoable entries currently on the undo stack.
    pub fn len(&self) -> usize {
        self.undo_stack.len()
    }

    /// Whether the undo stack is currently empty.
    pub fn is_empty(&self) -> bool {
        self.undo_stack.is_empty()
    }

    /// Number of redoable entries currently on the redo stack.
    pub fn redo_len(&self) -> usize {
        self.redo_stack.len()
    }

    /// Slice of undoable entries from oldest to newest.
    pub fn undo_entries(&self) -> &[DeviceTxEntry] {
        &self.undo_stack
    }

    /// Slice of redoable entries (LIFO stack; `.last()` is the next entry to redo).
    pub fn redo_entries(&self) -> &[DeviceTxEntry] {
        &self.redo_stack
    }

    /// Human-readable summary lines for `/timeline` and diagnostics.
    pub fn summary_lines(&self) -> Vec<String> {
        let mut lines = Vec::with_capacity(self.undo_stack.len() + self.redo_stack.len());
        for entry in &self.undo_stack {
            lines.push(format!(
                "#{} [{}] [{}] {}",
                entry.undo_seq,
                entry.formatted_time(),
                entry.pre_image.kind_label(),
                entry.description
            ));
        }
        for entry in self.redo_stack.iter().rev() {
            lines.push(format!(
                "#{} [{}] [{}:redo] {}",
                entry.undo_seq,
                entry.formatted_time(),
                entry.pre_image.kind_label(),
                entry.description
            ));
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_global_undo_seq_and_sha256_hex_are_monotonic_and_deterministic() {
        let s1 = next_global_undo_seq();
        let s2 = next_global_undo_seq();
        let s3 = next_global_undo_seq();
        assert!(s1 >= 1);
        assert!(s2 > s1);
        assert!(s3 > s2);

        assert_eq!(
            sha256_hex(b"hello world"),
            "b94d27b9934d3e08a52e52d7da7dabfac484efe37a5380ee9088f7ace2efcde9"
        );
    }

    #[test]
    fn unlink_created_file_guarded_happy_unlink_and_already_absent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("created.txt");
        std::fs::write(&path, b"created-v1").unwrap();
        let expected = sha256_hex(b"created-v1");

        // Missing expected digest fails closed without deleting the file.
        assert!(matches!(
            unlink_created_file_guarded(&path, None),
            CreatedUnlinkOutcome::SkippedDriftedCreate(_)
        ));
        assert!(path.exists());

        // Matching digest unlinks the file cleanly.
        assert_eq!(
            unlink_created_file_guarded(&path, Some(&expected)),
            CreatedUnlinkOutcome::UnlinkedCreated
        );
        assert!(!path.exists());

        // Repeat call on absent path reports AlreadyAbsent.
        assert_eq!(
            unlink_created_file_guarded(&path, Some(&expected)),
            CreatedUnlinkOutcome::AlreadyAbsent
        );
    }

    #[test]
    fn unlink_created_file_guarded_refuses_drifted_content() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("drifted.txt");
        std::fs::write(&path, b"created-v1").unwrap();
        let expected = sha256_hex(b"created-v1");

        // Simulate user editing the newly-created file before running /undo.
        std::fs::write(&path, b"user-edited-v2").unwrap();

        let outcome = unlink_created_file_guarded(&path, Some(&expected));
        assert!(matches!(
            outcome,
            CreatedUnlinkOutcome::SkippedDriftedCreate(_)
        ));
        assert_eq!(std::fs::read(&path).unwrap(), b"user-edited-v2");
    }

    #[cfg(unix)]
    #[test]
    fn unlink_created_file_guarded_refuses_symlink_swap() {
        let dir = tempfile::tempdir().unwrap();
        let victim = dir.path().join("victim.txt");
        std::fs::write(&victim, b"same-bytes").unwrap();
        let expected = sha256_hex(b"same-bytes");

        let created_path = dir.path().join("swapped.txt");
        std::os::unix::fs::symlink(&victim, &created_path).unwrap();

        let outcome = unlink_created_file_guarded(&created_path, Some(&expected));
        assert!(matches!(
            outcome,
            CreatedUnlinkOutcome::SkippedDriftedCreate(_)
        ));
        assert_eq!(std::fs::read(&victim).unwrap(), b"same-bytes");
        assert!(std::fs::symlink_metadata(&created_path)
            .unwrap()
            .file_type()
            .is_symlink());
    }

    #[cfg(unix)]
    #[test]
    fn unlink_created_file_guarded_refuses_hardlink() {
        let dir = tempfile::tempdir().unwrap();
        let created_path = dir.path().join("created_hard.txt");
        let second_link = dir.path().join("second_link.txt");
        std::fs::write(&created_path, b"shared-inode").unwrap();
        let expected = sha256_hex(b"shared-inode");
        std::fs::hard_link(&created_path, &second_link).unwrap();

        let outcome = unlink_created_file_guarded(&created_path, Some(&expected));
        assert!(matches!(
            outcome,
            CreatedUnlinkOutcome::SkippedDriftedCreate(_)
        ));
        assert!(created_path.exists());
        assert!(second_link.exists());
    }

    #[test]
    fn file_bytes_preimage_roundtrip_restore_and_drift_refusal() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("selfware.toml");
        std::fs::write(&path, b"model = \"before\"\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
        }

        let mut pre = FileBytesPreImage::capture_before(&path).unwrap();
        assert!(pre.existed_before);
        assert_eq!(
            pre.bytes.as_deref(),
            Some(b"model = \"before\"\n".as_slice())
        );
        #[cfg(unix)]
        assert_eq!(pre.unix_mode, Some(0o640));

        // Unsealed pre-image refuses restore.
        assert!(pre.restore_guarded().is_err());

        // Forward mutation + seal_after.
        std::fs::write(&path, b"model = \"after\"\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        pre.seal_after().unwrap();

        // External drift refuses restore without clobbering user changes.
        std::fs::write(&path, b"model = \"user-tampered\"\n").unwrap();
        assert!(pre.restore_guarded().is_err());
        assert_eq!(
            std::fs::read(&path).unwrap(),
            b"model = \"user-tampered\"\n"
        );

        // Matching post-mutation bytes restore pre-image bytes and Unix mode atomically.
        std::fs::write(&path, b"model = \"after\"\n").unwrap();
        pre.restore_guarded().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"model = \"before\"\n");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::symlink_metadata(&path)
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o640);
        }
    }

    #[test]
    fn file_bytes_preimage_newly_created_file_unlink_and_redo_recreate() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("schedules.json");

        let mut undo_pre = FileBytesPreImage::capture_before(&path).unwrap();
        assert!(!undo_pre.existed_before);
        assert!(undo_pre.bytes.is_none());

        std::fs::write(&path, br#"{"jobs":["nightly"]}"#).unwrap();
        undo_pre.seal_after().unwrap();

        // Capture inverse redo pre-image before undoing the creation.
        let mut redo_pre = FileBytesPreImage::capture_before(&path).unwrap();
        assert!(redo_pre.existed_before);
        undo_pre.restore_guarded().unwrap();
        assert!(!path.exists());

        // Seal absent post-undo state and redo to recreate the file atomically.
        redo_pre.seal_after().unwrap();
        redo_pre.restore_guarded().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), br#"{"jobs":["nightly"]}"#);
    }

    #[test]
    fn device_transaction_journal_causal_undo_seq_ordering() {
        let dir = tempfile::tempdir().unwrap();
        let sched_path = dir.path().join("schedules.json");
        let sched_pre = FileBytesPreImage::capture_before(&sched_path).unwrap();

        let mut journal = DeviceTransactionJournal::new();
        assert!(journal.is_empty());
        assert_eq!(journal.len(), 0);

        let edit_seq_1 = next_global_undo_seq();
        let dev_seq_1 = journal.record(
            "schedule add sync",
            DevicePreImage::ScheduleStore(sched_pre),
        );
        let edit_seq_2 = next_global_undo_seq();
        let dev_seq_2 = journal.record(
            "access allow ./data",
            DevicePreImage::AccessState {
                safety_before: crate::config::SafetyConfig::default(),
                config_file: None,
                trust_file: None,
                modes_before: vec![(dir.path().to_path_buf(), 0o700)],
            },
        );
        let dev_seq_3 = journal.record(
            "model switch boot-assistant",
            DevicePreImage::ModelSwitch {
                prev_endpoint: "http://127.0.0.1:8787/v1".to_string(),
                prev_model: "lfm3-1.7b-gsq-1gb".to_string(),
                prev_context_length: 65_536,
                prev_max_tokens: 8_192,
                prev_boot_server: crate::boot::model::BootServerRuntimeSnapshot::default(),
            },
        );

        assert!(edit_seq_1 < dev_seq_1);
        assert!(dev_seq_1 < edit_seq_2);
        assert!(edit_seq_2 < dev_seq_2);
        assert!(dev_seq_2 < dev_seq_3);
        assert_eq!(journal.len(), 3);
        assert_eq!(journal.summary_lines().len(), 3);
        assert_eq!(journal.peek_undo_seq(), Some(dev_seq_3));
        assert_eq!(journal.peek_redo_seq(), None);

        // Undo dev_seq_3 and dev_seq_2 -> redo stack exposes dev_seq_2 first (causal forward order).
        let e3 = journal.pop_for_undo().unwrap();
        assert_eq!(e3.undo_seq, dev_seq_3);
        journal.push_redo(e3);
        let e2 = journal.pop_for_undo().unwrap();
        assert_eq!(e2.undo_seq, dev_seq_2);
        journal.push_redo(e2);
        assert_eq!(journal.peek_undo_seq(), Some(dev_seq_1));
        assert_eq!(journal.peek_redo_seq(), Some(dev_seq_2));
        assert_eq!(journal.summary_lines().len(), 3);

        // Redo dev_seq_2 -> push_undo preserves remaining redo entry dev_seq_3.
        let r2 = journal.pop_for_redo().unwrap();
        assert_eq!(r2.undo_seq, dev_seq_2);
        journal.push_undo(r2);
        assert_eq!(journal.peek_undo_seq(), Some(dev_seq_2));
        assert_eq!(journal.peek_redo_seq(), Some(dev_seq_3));

        // New forward record clears invalidated redo branch.
        let dev_seq_4 = journal.record(
            "model switch functiongemma",
            DevicePreImage::ModelSwitch {
                prev_endpoint: "http://127.0.0.1:8787/v1".to_string(),
                prev_model: "boot-assistant".to_string(),
                prev_context_length: 32_768,
                prev_max_tokens: 4_096,
                prev_boot_server: crate::boot::model::BootServerRuntimeSnapshot::default(),
            },
        );
        assert!(dev_seq_4 > dev_seq_3);
        assert_eq!(journal.peek_redo_seq(), None);
        assert_eq!(journal.peek_undo_seq(), Some(dev_seq_4));
    }

    #[test]
    fn workdir_and_access_preimage_undo_redo_roundtrip_and_drift_refusal() {
        let dir = tempfile::tempdir().unwrap();
        let prev_wd = dir.path().join("prev_ws");
        let next_wd = dir.path().join("next_ws");
        std::fs::create_dir_all(&prev_wd).unwrap();
        std::fs::create_dir_all(&next_wd).unwrap();

        let cfg_path = prev_wd.join("selfware.toml");
        let trust_path = dir.path().join("trusted_repos");
        std::fs::write(&cfg_path, b"[safety]\nallowed_paths = [\"./**\"]\n").unwrap();

        let mut cfg_pre = FileBytesPreImage::capture_before(&cfg_path).unwrap();
        let mut trust_pre = FileBytesPreImage::capture_before(&trust_path).unwrap();

        // Simulate forward mutation to config + trust_file
        std::fs::write(
            &cfg_path,
            format!(
                "[safety]\nallowed_paths = [\"./**\", \"{}/**\"]\n",
                next_wd.display()
            )
            .as_bytes(),
        )
        .unwrap();
        std::fs::write(
            &trust_path,
            format!("deadbeef  {}\n", cfg_path.display()).as_bytes(),
        )
        .unwrap();
        cfg_pre.seal_after().unwrap();
        trust_pre.seal_after().unwrap();

        let safety_before = crate::config::SafetyConfig::default();
        let mut safety_after = safety_before.clone();
        safety_after
            .allowed_paths
            .push(format!("{}/**", next_wd.display()));

        let mut journal = DeviceTransactionJournal::new();
        let seq = journal.record(
            "switch workdir & persist allowed_paths",
            DevicePreImage::WorkdirAndAccess {
                prev_workdir: prev_wd.clone(),
                safety_before: safety_before.clone(),
                config_file: Some(cfg_pre),
                trust_file: Some(trust_pre),
            },
        );
        assert_eq!(
            journal
                .undo_entries()
                .last()
                .unwrap()
                .pre_image
                .kind_label(),
            "workdir_access"
        );

        // Undo via restore_workdir_and_access_files_with_inverse
        let undo_entry = journal.pop_for_undo().unwrap();
        assert_eq!(undo_entry.undo_seq, seq);
        let DevicePreImage::WorkdirAndAccess {
            prev_workdir,
            safety_before: restored_safety_before,
            config_file,
            trust_file,
        } = undo_entry.pre_image
        else {
            panic!("expected WorkdirAndAccess");
        };
        let (inv_pre, restored_wd, restored_safety) =
            DevicePreImage::restore_workdir_and_access_files_with_inverse(
                &prev_workdir,
                &restored_safety_before,
                config_file.as_ref(),
                trust_file.as_ref(),
                &next_wd,
                &safety_after,
            )
            .unwrap();
        assert_eq!(restored_wd, prev_wd);
        assert_eq!(restored_safety.allowed_paths, safety_before.allowed_paths);
        assert!(!trust_path.exists());
        assert_eq!(
            std::fs::read(&cfg_path).unwrap(),
            b"[safety]\nallowed_paths = [\"./**\"]\n"
        );
        journal.push_redo(DeviceTxEntry::with_seq(
            undo_entry.undo_seq,
            undo_entry.description,
            inv_pre,
        ));

        // Redo restores next_wd, safety_after, updated selfware.toml, and trust_file
        let redo_entry = journal.pop_for_redo().unwrap();
        let DevicePreImage::WorkdirAndAccess {
            prev_workdir: redo_wd,
            safety_before: redo_safety,
            config_file: redo_cf,
            trust_file: redo_tf,
        } = redo_entry.pre_image
        else {
            panic!("expected WorkdirAndAccess on redo");
        };
        let (_inv2, reapplied_wd, reapplied_safety) =
            DevicePreImage::restore_workdir_and_access_files_with_inverse(
                &redo_wd,
                &redo_safety,
                redo_cf.as_ref(),
                redo_tf.as_ref(),
                &prev_wd,
                &safety_before,
            )
            .unwrap();
        assert_eq!(reapplied_wd, next_wd);
        assert_eq!(reapplied_safety.allowed_paths, safety_after.allowed_paths);
        assert!(trust_path.exists());
        assert!(std::fs::read_to_string(&cfg_path)
            .unwrap()
            .contains(&next_wd.display().to_string()));
    }
}
