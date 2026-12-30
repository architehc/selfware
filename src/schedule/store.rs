//! Symlink-safe, bounded, atomic JSON persistence for scheduled jobs.

use std::collections::HashSet;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::safety::functiongemma_guardrail::overlaps_default_denied_path;
use crate::session::checkpoint::write_bytes_atomically;

/// Current on-disk schema version for `schedules.json`.
pub const SCHEDULE_STORE_VERSION: u32 = 1;

/// Maximum `schedules.json` size read into memory (2 MiB).
pub const MAX_STORE_BYTES: u64 = 2 * 1024 * 1024;

/// Maximum number of scheduled jobs stored in a single `schedules.json`.
pub const MAX_STORE_JOBS: usize = 256;

/// On-disk JSON envelope for `~/.selfware/schedules.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ScheduleStoreFile {
    pub version: u32,
    #[serde(default)]
    pub jobs: Vec<super::ScheduleEntry>,
}

impl Default for ScheduleStoreFile {
    fn default() -> Self {
        Self {
            version: SCHEDULE_STORE_VERSION,
            jobs: Vec::new(),
        }
    }
}

/// Categorized error returned by [`load_store`] and [`save_store`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScheduleStoreError {
    /// Symlink, protected path, traversal, or unsafe permissions (maps to safety refusal).
    Safety { code: String, message: String },
    /// Invalid JSON, unsupported version, or I/O error.
    Invalid { message: String },
}

impl ScheduleStoreError {
    pub fn safety(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Safety {
            code: code.into(),
            message: message.into(),
        }
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::Invalid {
            message: message.into(),
        }
    }

    pub fn is_safety(&self) -> bool {
        matches!(self, Self::Safety { .. })
    }

    pub fn guardrail_code(&self) -> Option<&str> {
        match self {
            Self::Safety { code, .. } => Some(code.as_str()),
            Self::Invalid { .. } => None,
        }
    }

    pub fn message(&self) -> &str {
        match self {
            Self::Safety { message, .. } | Self::Invalid { message } => message.as_str(),
        }
    }
}

/// Resolve the effective `schedules.json` store path, honoring `explicit_store`,
/// `home_override`, and `cwd`.
pub fn resolve_store_path(
    explicit_store: Option<&Path>,
    cwd: &Path,
    home_override: Option<&Path>,
) -> Result<PathBuf, ScheduleStoreError> {
    if let Some(p) = explicit_store {
        let raw = p.to_string_lossy();
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(ScheduleStoreError::invalid("Store path must not be empty"));
        }
        let expanded = expand_tilde(trimmed, home_override)?;
        let joined = if expanded.is_relative() {
            cwd.join(expanded)
        } else {
            expanded
        };
        validate_store_path_lexically(&joined)?;
        return Ok(joined);
    }

    let home = home_override
        .map(Path::to_path_buf)
        .or_else(dirs::home_dir)
        .ok_or_else(|| {
            ScheduleStoreError::invalid(
                "Cannot determine home directory for default schedule store",
            )
        })?;
    let path = home.join(".selfware").join("schedules.json");
    validate_store_path_lexically(&path)?;
    Ok(path)
}

fn expand_tilde(raw: &str, home_override: Option<&Path>) -> Result<PathBuf, ScheduleStoreError> {
    if raw == "~" || raw.starts_with("~/") || raw.starts_with("~\\") {
        let home = home_override
            .map(Path::to_path_buf)
            .or_else(dirs::home_dir)
            .ok_or_else(|| {
                ScheduleStoreError::invalid(
                    "Cannot expand `~` in store path without home directory",
                )
            })?;
        if raw == "~" {
            return Ok(home);
        }
        let rest = raw[2..].trim_start_matches(['/', '\\']);
        return Ok(home.join(rest));
    }
    Ok(PathBuf::from(raw))
}

fn validate_store_path_lexically(path: &Path) -> Result<(), ScheduleStoreError> {
    let raw = path.to_string_lossy();
    if raw.trim().is_empty() {
        return Err(ScheduleStoreError::invalid("Store path must not be empty"));
    }
    if raw.chars().any(|c| {
        c.is_control()
            || matches!(
                c,
                '\0' | ';' | '|' | '&' | '$' | '`' | '<' | '>' | '(' | ')'
            )
    }) {
        return Err(ScheduleStoreError::safety(
            "unsafe_store_path",
            format!("Store path `{raw}` contains unsafe control or shell metacharacters"),
        ));
    }
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(ScheduleStoreError::safety(
            "path_traversal_blocked",
            format!("Store path `{raw}` must not contain `..` traversal"),
        ));
    }

    let norm = raw.replace('\\', "/").to_ascii_lowercase();
    if overlaps_default_denied_path(&raw)
        || norm.ends_with("/.env")
        || norm.contains("/.ssh/")
        || norm.ends_with("/.ssh")
        || norm.contains("/.git/")
        || norm.contains("/secrets/")
        || norm.ends_with("/killswitch")
        || norm.starts_with("/etc/")
        || norm.starts_with("/private/etc/")
        || norm.starts_with("/usr/")
        || norm.starts_with("/bin/")
        || norm.starts_with("/sbin/")
        || norm.starts_with("/var/spool/cron")
        || norm.starts_with("/var/log/")
        || norm.starts_with("/var/run/")
        || norm.starts_with("/library/launch")
        || norm.starts_with("/system/")
    {
        return Err(ScheduleStoreError::safety(
            "protected_store_path_blocked",
            format!("Refused protected or system path `{raw}` as schedule store"),
        ));
    }

    Ok(())
}

fn is_macos_root_system_alias(dir: &Path) -> bool {
    if !cfg!(target_os = "macos") {
        return false;
    }
    let comps: Vec<_> = dir.components().collect();
    if comps.len() != 2 || !matches!(comps[0], Component::RootDir) {
        return false;
    }
    let expected_suffix = match comps[1] {
        Component::Normal(s) => match s.to_str() {
            Some("var") => "private/var",
            Some("tmp") => "private/tmp",
            Some("etc") => "private/etc",
            _ => return false,
        },
        _ => return false,
    };
    let Ok(target) = std::fs::read_link(dir) else {
        return false;
    };
    target == Path::new(expected_suffix) || target == Path::new("/").join(expected_suffix)
}

/// Validate that all existing ancestor directories and the store file itself are
/// not symlinks or special files (allowing only macOS root system aliases `/var`,
/// `/tmp`, `/etc` at depth 2).
pub fn validate_store_filesystem_safety(store_path: &Path) -> Result<(), ScheduleStoreError> {
    validate_store_path_lexically(store_path)?;

    let mut cur_opt = store_path.parent();
    while let Some(ancestor) = cur_opt {
        if ancestor.as_os_str().is_empty() {
            break;
        }
        check_dir_not_symlink_if_exists(ancestor)?;
        cur_opt = ancestor.parent();
    }

    match std::fs::symlink_metadata(store_path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(ScheduleStoreError::safety(
                    "symlink_store_blocked",
                    format!(
                        "Refused symlinked schedule store `{}`",
                        store_path.display()
                    ),
                ));
            }
            if !meta.file_type().is_file() {
                return Err(ScheduleStoreError::safety(
                    "non_regular_store_blocked",
                    format!(
                        "Refused non-regular schedule store `{}`",
                        store_path.display()
                    ),
                ));
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = meta.permissions().mode() & 0o777;
                if (mode & 0o022) != 0 {
                    return Err(ScheduleStoreError::safety(
                        "unsafe_store_permissions",
                        format!(
                            "Refused schedule store `{}` with group/world-writable mode {:03o} (expected 0600)",
                            store_path.display(),
                            mode
                        ),
                    ));
                }
            }
            if meta.len() > MAX_STORE_BYTES {
                return Err(ScheduleStoreError::invalid(format!(
                    "Schedule store `{}` exceeds {} byte cap",
                    store_path.display(),
                    MAX_STORE_BYTES
                )));
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(ScheduleStoreError::invalid(format!(
                "Cannot inspect schedule store `{}`: {e}",
                store_path.display()
            )));
        }
    }

    Ok(())
}

fn check_dir_not_symlink_if_exists(dir: &Path) -> Result<(), ScheduleStoreError> {
    match std::fs::symlink_metadata(dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                if is_macos_root_system_alias(dir)
                    && std::fs::metadata(dir).is_ok_and(|target_meta| target_meta.is_dir())
                {
                    return Ok(());
                }
                return Err(ScheduleStoreError::safety(
                    "symlink_store_parent_blocked",
                    format!(
                        "Refused symlinked schedule store directory `{}`",
                        dir.display()
                    ),
                ));
            }
            if !meta.file_type().is_dir() {
                return Err(ScheduleStoreError::safety(
                    "non_dir_store_parent_blocked",
                    format!(
                        "Schedule store parent `{}` is not a directory",
                        dir.display()
                    ),
                ));
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = meta.permissions().mode() & 0o777;
                // Only reject world-writable directories without sticky bit (e.g. /tmp has 0o1777).
                let raw_mode = meta.permissions().mode();
                if (mode & 0o002) != 0 && (raw_mode & 0o1000) == 0 {
                    return Err(ScheduleStoreError::safety(
                        "unsafe_store_dir_permissions",
                        format!(
                            "Refused world-writable schedule store directory `{}` (mode {:03o})",
                            dir.display(),
                            mode
                        ),
                    ));
                }
            }
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(ScheduleStoreError::invalid(format!(
            "Cannot inspect schedule store directory `{}`: {e}",
            dir.display()
        ))),
    }
}

/// Load `schedules.json` safely with `O_NOFOLLOW` + 2 MiB byte cap + strict
/// UTF-8 + `version == 1` validation. Never creates the file if missing.
pub fn load_store(store_path: &Path) -> Result<ScheduleStoreFile, ScheduleStoreError> {
    validate_store_filesystem_safety(store_path)?;

    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK);
    }

    let file = match options.open(store_path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(ScheduleStoreFile::default());
        }
        Err(e) => {
            #[cfg(unix)]
            if e.raw_os_error() == Some(libc::ELOOP) {
                return Err(ScheduleStoreError::safety(
                    "symlink_store_blocked",
                    format!(
                        "Refused symlinked schedule store `{}`",
                        store_path.display()
                    ),
                ));
            }
            return Err(ScheduleStoreError::invalid(format!(
                "Cannot open schedule store `{}`: {e}",
                store_path.display()
            )));
        }
    };

    let meta = file.metadata().map_err(|e| {
        ScheduleStoreError::invalid(format!(
            "Cannot inspect opened schedule store `{}`: {e}",
            store_path.display()
        ))
    })?;
    if !meta.file_type().is_file() {
        return Err(ScheduleStoreError::safety(
            "non_regular_store_blocked",
            format!(
                "Refused non-regular schedule store `{}`",
                store_path.display()
            ),
        ));
    }

    let mut buf = Vec::new();
    file.take(MAX_STORE_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|e| {
            ScheduleStoreError::invalid(format!(
                "Cannot read schedule store `{}`: {e}",
                store_path.display()
            ))
        })?;
    if buf.len() as u64 > MAX_STORE_BYTES {
        return Err(ScheduleStoreError::invalid(format!(
            "Schedule store `{}` exceeds {} byte cap",
            store_path.display(),
            MAX_STORE_BYTES
        )));
    }

    let text = String::from_utf8(buf).map_err(|_| {
        ScheduleStoreError::invalid(format!(
            "Schedule store `{}` is not valid UTF-8",
            store_path.display()
        ))
    })?;
    if text.trim().is_empty() {
        return Err(ScheduleStoreError::invalid(format!(
            "Schedule store `{}` is empty (expected JSON object with version: 1)",
            store_path.display()
        )));
    }

    let parsed: ScheduleStoreFile = serde_json::from_str(&text).map_err(|e| {
        ScheduleStoreError::invalid(format!(
            "Invalid JSON in schedule store `{}`: {e}",
            store_path.display()
        ))
    })?;
    if parsed.version != SCHEDULE_STORE_VERSION {
        return Err(ScheduleStoreError::invalid(format!(
            "Unsupported schedule store version {} in `{}` (expected {})",
            parsed.version,
            store_path.display(),
            SCHEDULE_STORE_VERSION
        )));
    }
    if parsed.jobs.len() > MAX_STORE_JOBS {
        return Err(ScheduleStoreError::invalid(format!(
            "Schedule store `{}` contains {} jobs, exceeding limit {}",
            store_path.display(),
            parsed.jobs.len(),
            MAX_STORE_JOBS
        )));
    }

    let mut seen_ids = HashSet::new();
    for job in &parsed.jobs {
        if job.id.trim().is_empty() {
            return Err(ScheduleStoreError::invalid(
                "Schedule store contains a job with an empty `id`",
            ));
        }
        if !seen_ids.insert(job.id.clone()) {
            return Err(ScheduleStoreError::invalid(format!(
                "Schedule store contains duplicate job id `{}`",
                job.id
            )));
        }
        let has_cmd = job.command.as_deref().is_some_and(|s| !s.trim().is_empty());
        let has_task = job.task.as_deref().is_some_and(|s| !s.trim().is_empty());
        if has_cmd == has_task {
            return Err(ScheduleStoreError::invalid(format!(
                "Schedule job `{}` must specify exactly one of `command` or `task`",
                job.id
            )));
        }
    }

    Ok(parsed)
}

/// Atomically persist `store` to `store_path` with `0o700` parent directory and
/// `0o600` file permissions, refusing any symlinked directory or file.
pub fn save_store(store_path: &Path, store: &ScheduleStoreFile) -> Result<(), ScheduleStoreError> {
    validate_store_filesystem_safety(store_path)?;

    if store.version != SCHEDULE_STORE_VERSION {
        return Err(ScheduleStoreError::invalid(format!(
            "Refused saving unsupported store version {}",
            store.version
        )));
    }
    if store.jobs.len() > MAX_STORE_JOBS {
        return Err(ScheduleStoreError::invalid(format!(
            "Cannot save {} jobs (limit is {})",
            store.jobs.len(),
            MAX_STORE_JOBS
        )));
    }

    if let Some(parent) = store_path.parent() {
        ensure_dir_0700(parent)?;
    }

    // Re-check filesystem safety after directory creation.
    validate_store_filesystem_safety(store_path)?;

    let mut bytes = serde_json::to_vec_pretty(store).map_err(|e| {
        ScheduleStoreError::invalid(format!("Failed to serialize schedule store: {e}"))
    })?;
    bytes.push(b'\n');

    write_bytes_atomically(store_path, &bytes, 0o600).map_err(|e| {
        if e.kind() == std::io::ErrorKind::InvalidInput {
            ScheduleStoreError::safety(
                "symlink_store_blocked",
                format!(
                    "Refused atomic write to symlinked or non-regular store `{}`: {e}",
                    store_path.display()
                ),
            )
        } else {
            ScheduleStoreError::invalid(format!(
                "Failed to write schedule store `{}`: {e}",
                store_path.display()
            ))
        }
    })?;

    Ok(())
}

fn ensure_dir_0700(dir: &Path) -> Result<(), ScheduleStoreError> {
    let mut missing = Vec::new();
    let mut cur = dir;
    loop {
        match std::fs::symlink_metadata(cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    if !is_macos_root_system_alias(cur) {
                        return Err(ScheduleStoreError::safety(
                            "symlink_store_parent_blocked",
                            format!(
                                "Refused symlinked schedule store directory `{}`",
                                cur.display()
                            ),
                        ));
                    }
                } else if !meta.file_type().is_dir() {
                    return Err(ScheduleStoreError::safety(
                        "non_dir_store_parent_blocked",
                        format!(
                            "Schedule store ancestor `{}` is not a directory",
                            cur.display()
                        ),
                    ));
                }
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                missing.push(cur.to_path_buf());
                match cur.parent() {
                    Some(p) if !p.as_os_str().is_empty() => cur = p,
                    _ => break,
                }
            }
            Err(e) => {
                return Err(ScheduleStoreError::invalid(format!(
                    "Cannot inspect schedule store directory `{}`: {e}",
                    cur.display()
                )));
            }
        }
    }

    for d in missing.into_iter().rev() {
        #[cfg(unix)]
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(not(unix))]
        let builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        match builder.create(&d) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                check_dir_not_symlink_if_exists(&d)?;
            }
            Err(e) => {
                return Err(ScheduleStoreError::invalid(format!(
                    "Failed to create schedule directory `{}`: {e}",
                    d.display()
                )));
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700));
        }
    }

    Ok(())
}
