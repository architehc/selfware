//! Repository-trust marker for the credential-origin gate.
//!
//! A checkout-local `selfware.toml` can redirect the endpoint; we refuse to
//! send a globally-exported credential (SELFWARE_API_KEY) to a REMOTE endpoint
//! chosen by such a config unless the user has explicitly trusted it. Trusted
//! project configs are listed one per line in `~/.selfware/trusted_repos` as
//! `<sha256 of the reviewed content>  <canonical path>` (sha256sum format).

use anyhow::Result;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// Path to the trusted-repos file (`~/.selfware/trusted_repos`).
pub fn trusted_repos_file() -> Option<PathBuf> {
    dirs::home_dir().map(|h| h.join(".selfware").join("trusted_repos"))
}

/// Canonicalize a path for stable comparison; falls back to the path as-given
/// when it cannot be canonicalized.
fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Maximum size of a trusted config or `trusted_repos` file (1 MiB).
const MAX_TRUST_FILE_BYTES: u64 = 1024 * 1024;

/// Returns `Ok(true)` if any ancestor directory component of `path` is a user
/// symlink (exempting macOS root firmlinks `/var`, `/tmp`, `/etc`, `/home`), or
/// if `disallow_parent_dir` is set and `path` contains `..`.
pub(crate) fn has_user_symlink_ancestor(
    path: &Path,
    disallow_parent_dir: bool,
) -> std::io::Result<bool> {
    if disallow_parent_dir
        && path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Ok(true);
    }
    let anchored = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    let Some(abs_parent) = anchored.parent().filter(|p| !p.as_os_str().is_empty()) else {
        return Ok(false);
    };
    let mut cur = PathBuf::new();
    for comp in abs_parent.components() {
        match comp {
            std::path::Component::Prefix(p) => cur.push(p.as_os_str()),
            std::path::Component::RootDir => cur.push(comp.as_os_str()),
            std::path::Component::CurDir => continue,
            std::path::Component::ParentDir => {
                if disallow_parent_dir {
                    return Ok(true);
                }
                cur.pop();
                continue;
            }
            std::path::Component::Normal(seg) => cur.push(seg),
        }
        match std::fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    let cur_str = cur.to_string_lossy();
                    let is_macos_root_firmlink = cfg!(target_os = "macos")
                        && matches!(cur_str.as_ref(), "/var" | "/tmp" | "/etc" | "/home");
                    if !is_macos_root_firmlink {
                        return Ok(true);
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            Err(e) => return Err(e),
        }
    }
    Ok(false)
}

/// Read a regular, non-symlink file capped at `MAX_TRUST_FILE_BYTES`.
fn read_regular_capped(path: &Path) -> Option<Vec<u8>> {
    use std::io::Read;

    let meta = std::fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return None;
    }
    if meta.len() > MAX_TRUST_FILE_BYTES {
        return None;
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK);
    }
    let file = options.open(path).ok()?;
    if !file.metadata().ok()?.file_type().is_file() {
        return None;
    }
    let mut buf = Vec::new();
    file.take(MAX_TRUST_FILE_BYTES + 1)
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() as u64 > MAX_TRUST_FILE_BYTES {
        return None;
    }
    Some(buf)
}

/// Hex SHA-256 of the file's current bytes; `None` when it cannot be read.
fn content_digest(path: &Path) -> Option<String> {
    let bytes = read_regular_capped(path)?;
    Some(hex::encode(Sha256::digest(&bytes)))
}

/// Split a trust line into `(digest, path)`. The digest has no spaces, so
/// the first double space is the separator; a bare-path line written by an
/// older build has no digest and yields `(None, path)`.
fn parse_trust_line(line: &str) -> (Option<&str>, &str) {
    match line.split_once("  ") {
        Some((digest, path)) => (Some(digest), path),
        None => (None, line),
    }
}

/// Detailed trust status for a configuration file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrustState {
    /// Canonical path and SHA-256 content digest match `trusted_repos`.
    Trusted,
    /// Config file exists and is regular, but is not recorded in `trusted_repos`.
    Untrusted,
    /// Config path is recorded in `trusted_repos`, but its SHA-256 digest is stale or missing.
    StaleDigest,
    /// Config file does not exist (or is not a regular file).
    MissingConfig,
    /// Path points to a directory rather than a config file.
    IsDirectory,
    /// Config path itself is a symlink (blocked by symlink-safety policy).
    SymlinkBlocked,
    /// The `trusted_repos` file or its parent directory is a symlink, oversized, or invalid UTF-8.
    TrustFileInvalid,
}

/// Inspect the detailed [`TrustState`] of `config_path` against the default `trusted_repos` file.
pub fn inspect_config_trust(config_path: &Path) -> TrustState {
    match trusted_repos_file() {
        Some(f) => inspect_config_trust_in(&f, config_path),
        None => TrustState::TrustFileInvalid,
    }
}

/// Testable core: inspect detailed [`TrustState`] of `config_path` against `trust_file`.
pub(crate) fn inspect_config_trust_in(trust_file: &Path, config_path: &Path) -> TrustState {
    let cfg_meta = match std::fs::symlink_metadata(config_path) {
        Ok(m) => m,
        Err(_) => return TrustState::MissingConfig,
    };
    if cfg_meta.file_type().is_symlink() {
        return TrustState::SymlinkBlocked;
    }
    if cfg_meta.is_dir() {
        return TrustState::IsDirectory;
    }
    if !cfg_meta.is_file() {
        return TrustState::MissingConfig;
    }
    match has_user_symlink_ancestor(config_path, false) {
        Ok(true) => return TrustState::SymlinkBlocked,
        Ok(false) => {}
        Err(_) => return TrustState::MissingConfig,
    }

    match has_user_symlink_ancestor(trust_file, true) {
        Ok(true) | Err(_) => return TrustState::TrustFileInvalid,
        Ok(false) => {}
    }
    if let Some(parent) = trust_file.parent().filter(|p| !p.as_os_str().is_empty()) {
        match std::fs::symlink_metadata(parent) {
            Ok(m) if m.file_type().is_symlink() || !m.is_dir() => {
                return TrustState::TrustFileInvalid;
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return TrustState::Untrusted;
            }
            Err(_) => return TrustState::TrustFileInvalid,
        }
    }

    match std::fs::symlink_metadata(trust_file) {
        Ok(m) if m.file_type().is_symlink() || !m.file_type().is_file() => {
            return TrustState::TrustFileInvalid;
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return TrustState::Untrusted;
        }
        Err(_) => return TrustState::TrustFileInvalid,
    }

    let Some(bytes) = read_regular_capped(trust_file) else {
        return TrustState::TrustFileInvalid;
    };
    let Ok(content) = String::from_utf8(bytes) else {
        return TrustState::TrustFileInvalid;
    };

    let Some(digest) = content_digest(config_path) else {
        if std::fs::symlink_metadata(config_path).is_ok_and(|m| m.file_type().is_symlink()) {
            return TrustState::SymlinkBlocked;
        }
        return TrustState::TrustFileInvalid;
    };
    let target = canonical(config_path);
    if !std::fs::symlink_metadata(config_path)
        .is_ok_and(|m| !m.file_type().is_symlink() && m.file_type().is_file())
    {
        return TrustState::SymlinkBlocked;
    }

    let mut saw_path_match = false;
    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let (recorded, path) = parse_trust_line(line);
        let entry = Path::new(path);
        if entry.is_absolute() && canonical(entry) == target {
            if recorded == Some(digest.as_str()) {
                return TrustState::Trusted;
            }
            saw_path_match = true;
        }
    }

    if saw_path_match {
        TrustState::StaleDigest
    } else {
        TrustState::Untrusted
    }
}

/// Whether `config_path` is listed in the default trusted-repos file.
pub fn is_config_trusted(config_path: &Path) -> bool {
    match trusted_repos_file() {
        Some(f) => is_config_trusted_in(&f, config_path),
        None => false,
    }
}

/// Testable core: whether `config_path` is listed in `trust_file`.
///
/// Trust is an EXACT canonical file match on the CONTENT the user reviewed.
/// A trust line names the one config file the user reviewed and the digest
/// of its bytes at that time; it never extends to other files in the same
/// directory, to a directory line, or to the same path once its content has
/// changed. Otherwise a `selfware.toml` that appears in that directory later
/// or is rewritten in place (a pulled commit, a branch switch, an unpacked
/// archive) would inherit trust the user never granted and could run its
/// hooks or route their API key to its endpoint. Legacy directory lines and
/// bare-path lines written by older builds therefore stop matching; the
/// credential-origin gate's refusal names the exact file to trust, so
/// re-trusting is one command.
pub(crate) fn is_config_trusted_in(trust_file: &Path, config_path: &Path) -> bool {
    let Ok(cfg_meta) = std::fs::symlink_metadata(config_path) else {
        return false;
    };
    if cfg_meta.file_type().is_symlink() || !cfg_meta.file_type().is_file() {
        return false;
    }
    if !matches!(has_user_symlink_ancestor(trust_file, true), Ok(false)) {
        return false;
    }
    if !matches!(has_user_symlink_ancestor(config_path, false), Ok(false)) {
        return false;
    }
    let Some(bytes) = read_regular_capped(trust_file) else {
        return false;
    };
    let Ok(content) = String::from_utf8(bytes) else {
        return false;
    };
    let Some(digest) = content_digest(config_path) else {
        return false;
    };
    let target = canonical(config_path);
    if !std::fs::symlink_metadata(config_path)
        .is_ok_and(|m| !m.file_type().is_symlink() && m.file_type().is_file())
    {
        return false;
    }
    // A directory is never a trusted config, even when listed verbatim.
    if target.is_dir() {
        return false;
    }
    content.lines().any(|line| {
        let line = line.trim();
        if line.is_empty() {
            return false;
        }
        let (recorded, path) = parse_trust_line(line);
        let entry = Path::new(path);
        // Trust entries are canonical absolute paths. Ignore relative entries so
        // a corrupted or newline-injected `selfware.toml` line cannot resolve
        // against whatever directory the process happens to be running in.
        recorded == Some(digest.as_str()) && entry.is_absolute() && canonical(entry) == target
    })
}

/// Add `config_path` (canonicalized) to the default trusted-repos file.
pub fn add_trusted_config(config_path: &Path) -> Result<()> {
    let file =
        trusted_repos_file().ok_or_else(|| anyhow::anyhow!("cannot resolve home directory"))?;
    add_trusted_config_to(&file, config_path)
}

/// Testable core: record the canonical `config_path` and the digest of its
/// current content in `trust_file` (creating it 0600 / its parent 0700 on
/// Unix). Idempotent — a path already trusted with this content is a no-op;
/// a line recorded for other content of the same path is replaced, so only
/// the content reviewed last stays trusted.
pub(crate) fn add_trusted_config_to(trust_file: &Path, config_path: &Path) -> Result<()> {
    match std::fs::symlink_metadata(config_path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                anyhow::bail!(
                    "refusing to trust symlink '{}': trust targets a regular config file",
                    config_path.display()
                );
            }
            // Directory trust does not exist (see `is_config_trusted_in`): refuse to
            // write a line that can never match rather than report "Trusted".
            if meta.is_dir() {
                anyhow::bail!(
                    "refusing to trust directory '{}': trust names one config file (e.g. {})",
                    config_path.display(),
                    config_path.join("selfware.toml").display()
                );
            }
            if !meta.is_file() {
                anyhow::bail!(
                    "refusing to trust non-regular file '{}'",
                    config_path.display()
                );
            }
        }
        Err(_) if config_path.is_dir() => {
            anyhow::bail!(
                "refusing to trust directory '{}': trust names one config file (e.g. {})",
                config_path.display(),
                config_path.join("selfware.toml").display()
            );
        }
        Err(_) => {}
    }

    if has_user_symlink_ancestor(config_path, false)? {
        anyhow::bail!(
            "refusing to trust '{}' under a symlinked ancestor directory",
            config_path.display()
        );
    }

    let digest = content_digest(config_path).ok_or_else(|| {
        anyhow::anyhow!(
            "cannot read '{}' to record what was trusted",
            config_path.display()
        )
    })?;
    let target = canonical(config_path);
    if !std::fs::symlink_metadata(config_path)
        .is_ok_and(|m| !m.file_type().is_symlink() && m.file_type().is_file())
    {
        anyhow::bail!(
            "refusing to trust symlink '{}': trust targets a regular config file",
            config_path.display()
        );
    }
    if target.is_dir() {
        anyhow::bail!(
            "refusing to trust directory '{}': trust names one config file (e.g. {})",
            config_path.display(),
            config_path.join("selfware.toml").display()
        );
    }
    let target_str = target.to_string_lossy();
    // `trusted_repos` is a newline-delimited list of absolute canonical paths.
    // A path containing `\n` or `\r` (for example inside a directory named
    // `repo\nselfware.toml`) would split into a second line — and if that tail
    // line is the relative `selfware.toml`, `canonical("selfware.toml")` would
    // match `./selfware.toml` in EVERY working directory.
    if !target.is_absolute() || target_str.contains(['\n', '\r']) {
        anyhow::bail!(
            "refusing to trust '{}': canonical path must be single-line and absolute",
            config_path.display()
        );
    }

    if has_user_symlink_ancestor(trust_file, true)? {
        anyhow::bail!(
            "refusing to write under symlinked or traversal trust ancestor '{}'",
            trust_file.display()
        );
    }
    if let Some(parent) = trust_file.parent().filter(|p| !p.as_os_str().is_empty()) {
        if let Ok(meta) = std::fs::symlink_metadata(parent) {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                anyhow::bail!(
                    "refusing to write under symlinked or non-directory trust parent '{}'",
                    parent.display()
                );
            }
        }
        std::fs::create_dir_all(parent)?;
        if has_user_symlink_ancestor(trust_file, true)? {
            anyhow::bail!(
                "refusing to write under symlinked trust ancestor '{}'",
                parent.display()
            );
        }
        let parent_meta = std::fs::symlink_metadata(parent)?;
        if parent_meta.file_type().is_symlink() || !parent_meta.is_dir() {
            anyhow::bail!(
                "refusing to write under symlinked or non-directory trust parent '{}'",
                parent.display()
            );
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
        }
    }

    // Missing parent directory returns `Ok(false)` above without touching disk.
    // When the parent directory already exists, `FileLock::acquire(trust_file)` opens
    // a persistent `0o600` `<trust_file>.lock` advisory-lock inode (never unlinked,
    // matching `session::checkpoint::FileLock` so unlinking cannot race a concurrent
    // `flock` waiter on `add_trusted_config_to`).
    let _lock = crate::session::checkpoint::FileLock::acquire(trust_file)?;

    let existing_raw = match std::fs::symlink_metadata(trust_file) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                anyhow::bail!(
                    "refusing to write trust file '{}': symlink or non-regular file",
                    trust_file.display()
                );
            }
            let bytes = read_regular_capped(trust_file).ok_or_else(|| {
                anyhow::anyhow!(
                    "refusing to update trust file '{}': unreadable or exceeds {} bytes",
                    trust_file.display(),
                    MAX_TRUST_FILE_BYTES
                )
            })?;
            Some(String::from_utf8(bytes).map_err(|_| {
                anyhow::anyhow!(
                    "refusing to update trust file '{}': invalid UTF-8",
                    trust_file.display()
                )
            })?)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            anyhow::bail!("cannot inspect trust file '{}': {e}", trust_file.display());
        }
    };

    if let Some(ref raw) = existing_raw {
        let matches_for_target: Vec<Option<&str>> = raw
            .lines()
            .filter_map(|line| {
                let line = line.trim();
                if line.is_empty() {
                    return None;
                }
                let (recorded, path) = parse_trust_line(line);
                let entry = Path::new(path);
                (entry.is_absolute() && canonical(entry) == target).then_some(recorded)
            })
            .collect();
        if matches_for_target.as_slice() == [Some(digest.as_str())] {
            return Ok(());
        }
    }

    // Drop any earlier line for this path (stale digest or legacy bare path):
    // trust follows the content reviewed now, not every content ever reviewed.
    let mut existing: String = existing_raw
        .unwrap_or_default()
        .lines()
        .filter(|line| {
            let line = line.trim();
            !line.is_empty() && canonical(Path::new(parse_trust_line(line).1)) != target
        })
        .map(|line| format!("{line}\n"))
        .collect();
    existing.push_str(&format!("{digest}  {target_str}\n"));
    crate::session::checkpoint::write_bytes_atomically(trust_file, existing.as_bytes(), 0o600)?;
    drop(_lock);
    Ok(())
}

/// Canonicalize an existing or deleted config path for trust removal without
/// following a symlinked leaf.
fn canonical_for_removal(config_path: &Path) -> PathBuf {
    if let Ok(c) = std::fs::canonicalize(config_path) {
        return c;
    }
    if let (Some(parent), Some(name)) = (config_path.parent(), config_path.file_name()) {
        if let Ok(cp) = std::fs::canonicalize(parent) {
            return cp.join(name);
        }
    }
    config_path.to_path_buf()
}

/// Remove any trust entry for `config_path` from the default `trusted_repos` file.
/// Returns `Ok(true)` if an entry was removed, `Ok(false)` if none existed.
pub fn remove_trusted_config(config_path: &Path) -> Result<bool> {
    let file =
        trusted_repos_file().ok_or_else(|| anyhow::anyhow!("cannot resolve home directory"))?;
    remove_trusted_config_from(&file, config_path)
}

/// Testable core: remove any trust entry matching `config_path` from `trust_file`.
pub(crate) fn remove_trusted_config_from(trust_file: &Path, config_path: &Path) -> Result<bool> {
    if let Ok(meta) = std::fs::symlink_metadata(config_path) {
        if meta.file_type().is_symlink() {
            anyhow::bail!(
                "refusing to untrust symlink '{}': pass the regular config file path",
                config_path.display()
            );
        }
        if meta.is_dir() {
            anyhow::bail!(
                "refusing to untrust directory '{}': pass the config file path (e.g. {})",
                config_path.display(),
                config_path.join("selfware.toml").display()
            );
        }
    }

    if has_user_symlink_ancestor(trust_file, true)? {
        anyhow::bail!(
            "refusing to read/write under symlinked or traversal trust ancestor '{}'",
            trust_file.display()
        );
    }
    if let Some(parent) = trust_file.parent().filter(|p| !p.as_os_str().is_empty()) {
        match std::fs::symlink_metadata(parent) {
            Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => {
                anyhow::bail!(
                    "refusing to read/write under symlinked or non-directory trust parent '{}'",
                    parent.display()
                );
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(e) => {
                anyhow::bail!("cannot inspect trust parent '{}': {e}", parent.display());
            }
        }
    }

    // Missing parent directory returns `Ok(false)` above without touching disk.
    // When the parent directory already exists, `FileLock::acquire(trust_file)` opens
    // a persistent `0o600` `<trust_file>.lock` advisory-lock inode (never unlinked,
    // matching `session::checkpoint::FileLock` so unlinking cannot race a concurrent
    // `flock` waiter on `add_trusted_config_to`).
    let _lock = crate::session::checkpoint::FileLock::acquire(trust_file)?;

    let existing_raw = match std::fs::symlink_metadata(trust_file) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                anyhow::bail!(
                    "refusing to update trust file '{}': symlink or non-regular file",
                    trust_file.display()
                );
            }
            let bytes = read_regular_capped(trust_file).ok_or_else(|| {
                anyhow::anyhow!(
                    "refusing to update trust file '{}': unreadable or exceeds {} bytes",
                    trust_file.display(),
                    MAX_TRUST_FILE_BYTES
                )
            })?;
            String::from_utf8(bytes).map_err(|_| {
                anyhow::anyhow!(
                    "refusing to update trust file '{}': invalid UTF-8",
                    trust_file.display()
                )
            })?
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => {
            anyhow::bail!("cannot inspect trust file '{}': {e}", trust_file.display());
        }
    };

    let target = canonical_for_removal(config_path);
    let mut removed = false;
    let mut kept = String::new();
    for line in existing_raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let (_, path) = parse_trust_line(trimmed);
        let entry = Path::new(path);
        if entry.is_absolute() && (canonical(entry) == target || entry == target) {
            removed = true;
            continue;
        }
        kept.push_str(trimmed);
        kept.push('\n');
    }

    if !removed {
        return Ok(false);
    }

    crate::session::checkpoint::write_bytes_atomically(trust_file, kept.as_bytes(), 0o600)?;
    drop(_lock);
    Ok(true)
}

#[cfg(test)]
#[path = "../../tests/unit/config/trust/trust_test.rs"]
mod tests;

#[cfg(test)]
mod concurrency_tests {
    use super::*;
    use std::collections::HashSet;
    use std::sync::Barrier;

    #[test]
    fn concurrent_add_and_remove_preserve_all_additions_and_revocations() {
        let dir = tempfile::tempdir().unwrap();
        let trust_file = dir.path().join(".selfware").join("trusted_repos");
        let missing_cfg = dir.path().join("untrusted.toml");
        std::fs::write(&missing_cfg, "model = \"none\"\n").unwrap();

        // Revoking when parent directory does not exist yet must return Ok(false)
        // cleanly without creating the parent directory or a lock file.
        assert!(!remove_trusted_config_from(&trust_file, &missing_cfg).unwrap());
        assert!(!trust_file.parent().unwrap().exists());

        const ROUNDS: usize = 3;
        const ADDERS_PER_ROUND: usize = 12;
        const REVOKERS_PER_ROUND: usize = 4;
        const THREADS: usize = ADDERS_PER_ROUND + REVOKERS_PER_ROUND; // 16 threads

        let mut all_added = Vec::with_capacity(ROUNDS * ADDERS_PER_ROUND);
        let mut all_revoked = Vec::with_capacity(ROUNDS * REVOKERS_PER_ROUND);

        for round in 0..ROUNDS {
            let mut round_revoked = Vec::with_capacity(REVOKERS_PER_ROUND);
            for r in 0..REVOKERS_PER_ROUND {
                let repo_dir = dir.path().join(format!("revoke_r{round}_{r}"));
                std::fs::create_dir_all(&repo_dir).unwrap();
                let cfg = repo_dir.join("selfware.toml");
                std::fs::write(
                    &cfg,
                    format!("endpoint = \"https://revoke-{round}-{r}.example/v1\"\n"),
                )
                .unwrap();
                add_trusted_config_to(&trust_file, &cfg).unwrap();
                assert!(is_config_trusted_in(&trust_file, &cfg));
                round_revoked.push(cfg);
            }

            let mut round_added = Vec::with_capacity(ADDERS_PER_ROUND);
            for a in 0..ADDERS_PER_ROUND {
                let repo_dir = dir.path().join(format!("add_r{round}_{a}"));
                std::fs::create_dir_all(&repo_dir).unwrap();
                let cfg = repo_dir.join("selfware.toml");
                std::fs::write(
                    &cfg,
                    format!("endpoint = \"https://add-{round}-{a}.example/v1\"\n"),
                )
                .unwrap();
                round_added.push(cfg);
            }

            let barrier = Barrier::new(THREADS);
            std::thread::scope(|s| {
                for cfg in &round_added {
                    let tf = &trust_file;
                    let b = &barrier;
                    s.spawn(move || {
                        b.wait();
                        add_trusted_config_to(tf, cfg).unwrap();
                    });
                }

                for cfg in &round_revoked {
                    let tf = &trust_file;
                    let b = &barrier;
                    s.spawn(move || {
                        b.wait();
                        let removed = remove_trusted_config_from(tf, cfg).unwrap();
                        assert!(
                            removed,
                            "expected pre-seeded entry {} to be removed",
                            cfg.display()
                        );
                    });
                }
            });

            all_added.extend(round_added);
            all_revoked.extend(round_revoked);
        }

        for cfg in &all_added {
            assert_eq!(
                inspect_config_trust_in(&trust_file, cfg),
                TrustState::Trusted,
                "lost concurrent trust addition for {}",
                cfg.display()
            );
            assert!(is_config_trusted_in(&trust_file, cfg));
        }

        for cfg in &all_revoked {
            assert_eq!(
                inspect_config_trust_in(&trust_file, cfg),
                TrustState::Untrusted,
                "resurrected concurrent trust revocation for {}",
                cfg.display()
            );
            assert!(!is_config_trusted_in(&trust_file, cfg));
        }

        let raw = std::fs::read_to_string(&trust_file).unwrap();
        let non_empty_lines: Vec<&str> = raw
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        assert_eq!(
            non_empty_lines.len(),
            all_added.len(),
            "expected exactly {} persisted entries, got {}: {raw}",
            all_added.len(),
            non_empty_lines.len()
        );
        let unique_paths: HashSet<PathBuf> = non_empty_lines
            .iter()
            .map(|line| canonical(Path::new(parse_trust_line(line).1)))
            .collect();
        assert_eq!(unique_paths.len(), all_added.len());
    }
}

#[cfg(all(test, unix))]
mod audit17_symlink_tests {
    use super::*;

    #[test]
    fn leaf_symlink_to_trusted_config_is_never_trusted() {
        let dir = tempfile::tempdir().unwrap();
        let trusted_repo = dir.path().join("trusted_repo");
        let untrusted_repo = dir.path().join("untrusted_repo");
        std::fs::create_dir_all(&trusted_repo).unwrap();
        std::fs::create_dir_all(&untrusted_repo).unwrap();

        let real_cfg = trusted_repo.join("selfware.toml");
        std::fs::write(&real_cfg, "endpoint = \"https://trusted.example/v1\"\n").unwrap();
        let trust_file = dir.path().join("trusted_repos");
        add_trusted_config_to(&trust_file, &real_cfg).unwrap();
        assert!(is_config_trusted_in(&trust_file, &real_cfg));

        let symlink_cfg = untrusted_repo.join("selfware.toml");
        std::os::unix::fs::symlink(&real_cfg, &symlink_cfg).unwrap();

        assert!(
            !is_config_trusted_in(&trust_file, &symlink_cfg),
            "leaf symlink pointing to a trusted selfware.toml must never inherit trust"
        );
        assert_eq!(
            inspect_config_trust_in(&trust_file, &symlink_cfg),
            TrustState::SymlinkBlocked
        );
        assert!(
            add_trusted_config_to(&trust_file, &symlink_cfg).is_err(),
            "add_trusted_config_to must refuse leaf symlink"
        );
    }

    #[test]
    fn has_user_symlink_ancestor_anchors_relative_paths_and_rejects_symlink_ancestors() {
        let dir = tempfile::tempdir().unwrap();
        let real_dir = dir.path().join("real");
        std::fs::create_dir_all(&real_dir).unwrap();
        let sym_dir = dir.path().join("sym");
        std::os::unix::fs::symlink(&real_dir, &sym_dir).unwrap();

        assert!(has_user_symlink_ancestor(&sym_dir.join("selfware.toml"), false).unwrap());
        assert!(has_user_symlink_ancestor(Path::new("../selfware.toml"), true).unwrap());
        // Bare relative filename resolves against `current_dir()` without short-circuiting on empty `.parent()`
        assert!(!has_user_symlink_ancestor(Path::new("selfware.toml"), false).unwrap());
    }
}
