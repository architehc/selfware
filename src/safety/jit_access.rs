//! Just-In-Time (JIT) Edit-Permission Remediation & Approval Broker (`R4`).
//!
//! Provides:
//! - Deterministic hard-deny boundary classification ([`classify_remediable_block`])
//!   that refuses remediation for credentials, private discovery directories,
//!   OS/Windows zero-trust directories, symlink escapes/`ELOOP`, non-regular files,
//!   hardlinks (`nlink != 1`), `..` traversals, overly broad wildcards, and
//!   active [`crate::safety::taint_airlock::SessionTaintState`] blocks.
//! - Scoped single-file-once RAII/guard helpers ([`SingleFileOnceGuard`],
//!   [`SingleFileOnceScope`]) that temporarily allow a single canonical file
//!   without touching [`crate::safety::permissions::PermissionStore`].
//! - Atomic `O_CREAT | O_EXCL | O_NOFOLLOW` + `fsync` + rename + `dir_fd.sync_all()`
//!   configuration & checkout-trust persistence ([`persist_allowed_path_atomically`])
//!   capturing `FileBytesPreImage` pre-images for `/undo`/`/redo`.
//! - Shared async [`PendingApprovalBroker`] (`tokio::sync::oneshot`) bridging CLI,
//!   TUI, and Web Panel (`/api/phi/approvals`) operators.
//!
//! NOTE: This module MUST NOT depend unconditionally on `crate::safety::confirm`
//! (which is gated behind `#[cfg(feature = "execution-modes")]`), so
//! `--no-default-features` compiles cleanly.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::oneshot;

use crate::config::safety::{default_allowed_paths, union_with_default_denied_paths};
use crate::config::trust::{add_trusted_config_to, inspect_config_trust_in, TrustState};
use crate::config::{Config, SafetyConfig};
use crate::errors::{SafetyError, SelfwareError};
use crate::safety::checker::{normalize_path, to_glob_form, DENIED_GLOB_MATCH_OPTIONS};
use crate::safety::functiongemma_guardrail::{
    is_disallowed_allowlist_target, overlaps_default_denied_path,
};
use crate::safety::path_validator::{
    open_nofollow_and_resolve, path_has_forbidden_private_discovery_component,
};
use crate::safety::yolo::YoloConfig;
use crate::session::device_journal::FileBytesPreImage;

/// Maximum pending interactive approval requests buffered in [`PendingApprovalBroker`].
pub const MAX_PENDING_APPROVALS: usize = 128;

/// Prefix distinguishing single-use Web Panel execution leases (`web_appr_<uuid>`)
/// from Device Mesh execution leases (`appr_<32hex>`) in `tool_dispatch` (`§3.1`).
pub const WEB_EXECUTION_LEASE_ID_PREFIX: &str = "web_appr_";

/// Default Time-To-Live (5 minutes) for a decided single-use Web execution lease.
pub const DEFAULT_WEB_APPROVAL_LEASE_TTL: Duration = Duration::from_secs(300);

/// Maximum regular-file byte size hashed when snapshotting target files for Web TOCTOU binding.
const MAX_WEB_APPROVAL_TARGET_READ_BYTES: u64 = 64 * 1024 * 1024;

/// Optional closure revalidator capturing deep tool-specific workspace baselines
/// (e.g., covered `shell_exec` / `pty_shell` directory & target snapshots) (`§3.1`).
pub type WebClosureRevalidatorFn = Arc<dyn Fn() -> Result<(), String> + Send + Sync>;

/// All five file-mutation tools covered by JIT edit-permission remediation (`R4`).
pub const JIT_EDIT_TOOLS: &[&str] = &[
    "file_write",
    "file_edit",
    "file_multi_edit",
    "file_fim_edit",
    "patch_apply",
];

/// Returns `true` when `tool_name` is one of the 5 JIT-remediable edit tools.
pub fn is_jit_edit_tool(tool_name: &str) -> bool {
    let trimmed = tool_name.trim();
    JIT_EDIT_TOOLS.contains(&trimmed)
}

/// Normalized error cause passed into [`classify_remediable_block`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JitBlockErrorKind {
    /// Path was outside configured `safety.allowed_paths`.
    PathNotAllowed,
    /// Path was outside `working_dir` with no `allowed_paths` configured.
    PathOutsideWorkspace,
    /// Task was classified read-only (`current_task_tool_policy_violation`).
    ReadOnlyTaskPolicy,
    /// Parent-directory (`..`) traversal was detected.
    PathTraversal,
    /// Symlink escape, loop (`ELOOP`), or canonicalization failure.
    SymlinkOrCanonicalization,
    /// Non-regular file (FIFO/socket/device), hardlink (`nlink != 1`), or blocked path.
    NonRegularOrHardlink,
    /// Matched a configured denied pattern or protected system path.
    DeniedOrProtected,
    /// Unclassified / non-remediable error.
    Other,
}

/// Derive a [`JitBlockErrorKind`] from a typed [`SelfwareError`].
pub fn error_kind_from_selfware_error(err: &SelfwareError) -> JitBlockErrorKind {
    match err {
        SelfwareError::Safety(SafetyError::PathNotAllowed { .. }) => {
            JitBlockErrorKind::PathNotAllowed
        }
        SelfwareError::Safety(SafetyError::PathOutsideWorkspace { .. }) => {
            JitBlockErrorKind::PathOutsideWorkspace
        }
        SelfwareError::Safety(SafetyError::PathTraversal { .. }) => {
            JitBlockErrorKind::PathTraversal
        }
        SelfwareError::Safety(
            SafetyError::SymlinkLoop { .. }
            | SafetyError::SymlinkProtectedTarget { .. }
            | SafetyError::SymlinkChainTooDeep { .. }
            | SafetyError::PathCanonicalizationFailed { .. },
        ) => JitBlockErrorKind::SymlinkOrCanonicalization,
        SelfwareError::Safety(
            SafetyError::PathDeniedPattern { .. } | SafetyError::PathProtectedSystem { .. },
        ) => JitBlockErrorKind::DeniedOrProtected,
        SelfwareError::Safety(SafetyError::BlockedPath { .. }) => {
            JitBlockErrorKind::NonRegularOrHardlink
        }
        _ => JitBlockErrorKind::Other,
    }
}

/// Derive a [`JitBlockErrorKind`] from a tool execution error message (e.g.
/// returned by [`crate::safety::PathValidator`] inside `tool.execute()`).
pub fn error_kind_from_message(msg: &str) -> JitBlockErrorKind {
    if msg.contains("Path not in allowed list:") {
        JitBlockErrorKind::PathNotAllowed
    } else if msg.contains("is outside working directory and no allowed_paths configured") {
        JitBlockErrorKind::PathOutsideWorkspace
    } else if msg.contains("Path traversal attempt detected:") {
        JitBlockErrorKind::PathTraversal
    } else if msg.contains("Symlink loop detected:")
        || msg.contains("Symlink points to protected system path:")
        || msg.contains("Symlink chain too deep")
        || msg.contains("Failed to canonicalize path safely:")
        || msg.contains("ELOOP")
    {
        JitBlockErrorKind::SymlinkOrCanonicalization
    } else if msg.contains("Path matches denied pattern:")
        || msg.contains("Access to protected system path is not allowed:")
    {
        JitBlockErrorKind::DeniedOrProtected
    } else if msg.contains("Path blocked by safety policy:")
        || msg.contains("multiple hard links")
        || msg.contains("nlink")
        || msg.contains("not a regular file")
        || msg.contains("FIFO")
        || msg.contains("socket")
        || msg.contains("device node")
    {
        JitBlockErrorKind::NonRegularOrHardlink
    } else if msg.contains("read-only") || msg.contains("Read-only") {
        JitBlockErrorKind::ReadOnlyTaskPolicy
    } else {
        JitBlockErrorKind::Other
    }
}

/// Result of classifying whether a blocked file operation may be offered JIT
/// remediation to an interactive operator.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "classification", rename_all = "snake_case")]
pub enum JitBlockClassification {
    /// Strictly non-remediable: MUST never prompt or add to `allowed_paths`.
    NonRemediableHardDeny { reason: String },
    /// Eligible for interactive JIT remediation (or fail-closed when headless).
    Remediable {
        resolved_path: PathBuf,
        suggested_dir: PathBuf,
        kind: JitBlockErrorKind,
    },
}

impl JitBlockClassification {
    pub fn is_remediable(&self) -> bool {
        matches!(self, Self::Remediable { .. })
    }

    pub fn is_hard_deny(&self) -> bool {
        matches!(self, Self::NonRemediableHardDeny { .. })
    }
}

/// Interactive remediation choices offered to the operator (`R4` §5.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JitRemediationChoice {
    /// `[1]` Temporarily allow only this canonical file for the single retried turn.
    AllowFileOnce,
    /// `[2]` Switch session working directory to the parent project root and allow edits.
    SwitchWorkdirAndAllow,
    /// `[3]` Persist `<dir>/**` into `safety.allowed_paths` in config.
    PersistAllowedDir,
    /// `[4]` Keep the path blocked and return `PathNotAllowed` cleanly to the model.
    KeepBlocked,
}

/// Domain of a pending interactive approval request shared across CLI, TUI, and Web Panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PendingApprovalKind {
    WorkdirMismatch,
    JitEditAccess,
}

/// Decision delivered by an operator (CLI, TUI, or `/api/phi/approvals/:id`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum PendingApprovalDecision {
    AllowOnce,
    SwitchCwdSession {
        #[serde(default)]
        persist_allowed_path: bool,
    },
    PersistAllowedPath {
        #[serde(default)]
        trust_config_confirmed: bool,
    },
    AllowExtraScopeSession,
    Deny,
}

impl PendingApprovalDecision {
    /// Parse a Web Panel action string (`allow_once`, `switch_cwd_session`,
    /// `persist_allowed_path`, `deny`, etc.) into a typed decision.
    pub fn from_action_str(
        action: &str,
        persist_allowed_path: bool,
        trust_config_confirmed: bool,
    ) -> Option<Self> {
        match action.trim().to_ascii_lowercase().as_str() {
            "allow_once" => Some(Self::AllowOnce),
            "switch_cwd_session" => Some(Self::SwitchCwdSession {
                persist_allowed_path,
            }),
            "switch_cwd_and_persist" => Some(Self::SwitchCwdSession {
                persist_allowed_path: true,
            }),
            "persist_allowed_path" => Some(Self::PersistAllowedPath {
                trust_config_confirmed,
            }),
            "allow_extra_scope_session" => Some(Self::AllowExtraScopeSession),
            "deny" | "keep_blocked" | "reject" => Some(Self::Deny),
            _ => None,
        }
    }

    /// Map this decision to the corresponding [`JitRemediationChoice`].
    pub fn to_jit_choice(&self) -> JitRemediationChoice {
        match self {
            Self::AllowOnce => JitRemediationChoice::AllowFileOnce,
            Self::SwitchCwdSession { .. } => JitRemediationChoice::SwitchWorkdirAndAllow,
            Self::PersistAllowedPath { .. } | Self::AllowExtraScopeSession => {
                JitRemediationChoice::PersistAllowedDir
            }
            Self::Deny => JitRemediationChoice::KeepBlocked,
        }
    }
}

fn sha256_hex_local(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn ct_eq_str(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.as_bytes().iter().zip(b.as_bytes().iter()) {
        diff = std::hint::black_box(diff | (x ^ y));
    }
    std::hint::black_box(diff) == 0
}

/// Deterministically serialize a JSON [`serde_json::Value`] with recursively sorted object keys (`§3.1`).
pub fn canonicalize_approval_args_bytes(value: &serde_json::Value) -> Vec<u8> {
    fn sort_json(v: &serde_json::Value) -> serde_json::Value {
        match v {
            serde_json::Value::Object(map) => {
                let mut sorted = BTreeMap::new();
                for (k, val) in map {
                    sorted.insert(k.clone(), sort_json(val));
                }
                let mut out = serde_json::Map::with_capacity(sorted.len());
                for (k, val) in sorted {
                    out.insert(k, val);
                }
                serde_json::Value::Object(out)
            }
            serde_json::Value::Array(arr) => {
                serde_json::Value::Array(arr.iter().map(sort_json).collect())
            }
            other => other.clone(),
        }
    }
    serde_json::to_vec(&sort_json(value)).unwrap_or_default()
}

/// Compute the 64-character lowercase hex SHA-256 digest over canonicalized JSON tool arguments (`§3.1`).
pub fn compute_canonical_args_sha256(args: &serde_json::Value) -> String {
    sha256_hex_local(&canonicalize_approval_args_bytes(args))
}

/// Per-target filesystem baseline `(exists, is_symlink, len, content_sha256)` captured
/// via `symlink_metadata` + `O_NOFOLLOW` for bound Web approvals (`§3.1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalTargetStateSnapshot {
    pub path: PathBuf,
    pub exists: bool,
    pub is_symlink: bool,
    #[serde(default)]
    pub is_dir: bool,
    pub len: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entries_sha256: Option<String>,
}

fn validate_non_symlink_ancestors_for_approval(path: &Path) -> Result<(), String> {
    if path.as_os_str().is_empty() || path.to_string_lossy().contains('\0') {
        return Err("approval target path is empty or contains NUL".to_string());
    }
    if has_parent_dir_component(path) {
        return Err(format!(
            "refusing parent-directory (`..`) component in approval target `{}`",
            path.display()
        ));
    }
    for ancestor in path.ancestors().skip(1) {
        if ancestor.as_os_str().is_empty() || ancestor == Path::new("/") {
            break;
        }
        if is_macos_os_firmlink_root(ancestor) {
            continue;
        }
        match std::fs::symlink_metadata(ancestor) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(format!(
                    "refusing symlink ancestor `{}` for approval target `{}`",
                    ancestor.display(),
                    path.display()
                ));
            }
            Ok(meta) if !meta.file_type().is_dir() => {
                return Err(format!(
                    "refusing non-directory ancestor `{}` for approval target `{}`",
                    ancestor.display(),
                    path.display()
                ));
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                return Err(format!(
                    "failed inspecting ancestor `{}`: {e}",
                    ancestor.display()
                ));
            }
        }
    }
    Ok(())
}

fn read_regular_file_nofollow_capped(path: &Path, max_bytes: u64) -> Result<Vec<u8>, String> {
    use std::io::Read;

    #[cfg(unix)]
    let file = {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
        let f = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
            .open(path)
            .map_err(|e| {
                if e.raw_os_error() == Some(ELOOP_ERRNO) {
                    format!("refusing symlink target `{}` (ELOOP)", path.display())
                } else {
                    format!("failed opening `{}` with O_NOFOLLOW: {e}", path.display())
                }
            })?;
        let fd_meta = f
            .metadata()
            .map_err(|e| format!("failed stating open fd for `{}`: {e}", path.display()))?;
        if !fd_meta.file_type().is_file() {
            return Err(format!(
                "refusing non-regular file target `{}`",
                path.display()
            ));
        }
        if fd_meta.nlink() != 1 {
            return Err(format!(
                "refusing multiply-linked hardlink target `{}` (nlink={})",
                path.display(),
                fd_meta.nlink()
            ));
        }
        if fd_meta.len() > max_bytes {
            return Err(format!(
                "target `{}` exceeds {max_bytes}-byte TOCTOU snapshot limit",
                path.display()
            ));
        }
        {
            use std::os::unix::io::AsRawFd;
            unsafe {
                let fd = f.as_raw_fd();
                let flags = libc::fcntl(fd, libc::F_GETFL);
                if flags != -1 {
                    let _ = libc::fcntl(fd, libc::F_SETFL, flags & !libc::O_NONBLOCK);
                }
            }
        }
        f
    };

    #[cfg(not(unix))]
    let file = std::fs::File::open(path)
        .map_err(|e| format!("failed opening `{}`: {e}", path.display()))?;

    let mut bytes = Vec::new();
    file.take(max_bytes + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("failed reading `{}`: {e}", path.display()))?;
    if bytes.len() as u64 > max_bytes {
        return Err(format!(
            "target `{}` exceeds {max_bytes}-byte TOCTOU snapshot limit",
            path.display()
        ));
    }
    Ok(bytes)
}

fn snapshot_directory_nofollow(dir: &Path) -> Result<String, String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let _dir_fd = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(dir)
            .map_err(|e| {
                if e.raw_os_error() == Some(ELOOP_ERRNO) {
                    format!("refusing symlink directory `{}` (ELOOP)", dir.display())
                } else {
                    format!(
                        "failed opening directory `{}` with O_NOFOLLOW: {e}",
                        dir.display()
                    )
                }
            })?;
    }
    let rd = std::fs::read_dir(dir)
        .map_err(|e| format!("failed reading directory `{}`: {e}", dir.display()))?;
    let mut rows: Vec<String> = Vec::new();
    for item in rd {
        let entry = item.map_err(|e| {
            format!(
                "failed reading directory entry under `{}`: {e}",
                dir.display()
            )
        })?;
        let name = entry.file_name();
        if name == ".selfware" {
            continue;
        }
        let meta = std::fs::symlink_metadata(entry.path()).map_err(|e| {
            format!(
                "failed stating directory entry `{}`: {e}",
                entry.path().display()
            )
        })?;
        let ft = meta.file_type();
        let kind = if ft.is_symlink() {
            "L"
        } else if ft.is_file() {
            "F"
        } else if ft.is_dir() {
            "D"
        } else {
            "O"
        };
        let len = if ft.is_file() { meta.len() } else { 0 };
        rows.push(format!(
            "{}:{kind}:{len}",
            hex::encode(name.to_string_lossy().as_bytes())
        ));
    }
    rows.sort();
    let mut hasher = Sha256::new();
    hasher.update(b"selfware-web-dir-snapshot:v1\0");
    for row in rows {
        hasher.update(row.as_bytes());
        hasher.update(b"\n");
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Capture a per-target `(exists, is_symlink, len, content_sha256)` baseline snapshot
/// via `symlink_metadata` + `O_NOFOLLOW`, rejecting symlinks, hardlinks, and non-regular nodes (`§3.1`).
pub fn capture_approval_target_snapshot(
    target: &Path,
) -> Result<ApprovalTargetStateSnapshot, String> {
    validate_non_symlink_ancestors_for_approval(target)?;
    match std::fs::symlink_metadata(target) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(ApprovalTargetStateSnapshot {
            path: target.to_path_buf(),
            exists: false,
            is_symlink: false,
            is_dir: false,
            len: 0,
            content_sha256: None,
            entries_sha256: None,
        }),
        Err(e) => Err(format!(
            "failed inspecting approval target `{}`: {e}",
            target.display()
        )),
        Ok(meta) => {
            let ft = meta.file_type();
            if ft.is_symlink() {
                return Err(format!(
                    "refusing symlink target `{}` during Web approval TOCTOU inspection",
                    target.display()
                ));
            }
            if ft.is_file() {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    if meta.nlink() != 1 {
                        return Err(format!(
                            "refusing multiply-linked hardlink target `{}` (nlink={})",
                            target.display(),
                            meta.nlink()
                        ));
                    }
                }
                let bytes =
                    read_regular_file_nofollow_capped(target, MAX_WEB_APPROVAL_TARGET_READ_BYTES)?;
                Ok(ApprovalTargetStateSnapshot {
                    path: target.to_path_buf(),
                    exists: true,
                    is_symlink: false,
                    is_dir: false,
                    len: bytes.len() as u64,
                    content_sha256: Some(sha256_hex_local(&bytes)),
                    entries_sha256: None,
                })
            } else if ft.is_dir() {
                let entries_sha = snapshot_directory_nofollow(target)?;
                Ok(ApprovalTargetStateSnapshot {
                    path: target.to_path_buf(),
                    exists: true,
                    is_symlink: false,
                    is_dir: true,
                    len: 0,
                    content_sha256: None,
                    entries_sha256: Some(entries_sha),
                })
            } else {
                Err(format!(
                    "refusing non-regular target `{}` (FIFO, socket, or device)",
                    target.display()
                ))
            }
        }
    }
}

fn resolve_non_symlink_workspace_root(workspace_root: &Path) -> Result<PathBuf, String> {
    validate_non_symlink_ancestors_for_approval(workspace_root)?;
    let meta = std::fs::symlink_metadata(workspace_root).map_err(|e| {
        format!(
            "failed stating workspace_root `{}`: {e}",
            workspace_root.display()
        )
    })?;
    if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
        return Err(format!(
            "refusing symlinked or non-directory workspace_root `{}`",
            workspace_root.display()
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let _fd = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(workspace_root)
            .map_err(|e| {
                format!(
                    "failed opening workspace_root `{}` with O_NOFOLLOW: {e}",
                    workspace_root.display()
                )
            })?;
    }
    std::fs::canonicalize(workspace_root).map_err(|e| {
        format!(
            "failed canonicalizing workspace_root `{}`: {e}",
            workspace_root.display()
        )
    })
}

/// Compute the deterministic 64-hex `workspace_state_sha256` digest binding `workspace_root`
/// and every captured [`ApprovalTargetStateSnapshot`] (`§3.1`).
pub fn compute_workspace_state_sha256(
    workspace_root: &Path,
    targets: &[ApprovalTargetStateSnapshot],
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"selfware-web-approval-ws-state:v1\0");
    hasher.update(workspace_root.to_string_lossy().as_bytes());
    hasher.update(b"\0");
    hasher.update((targets.len() as u64).to_be_bytes());
    for snap in targets {
        hasher.update(snap.path.to_string_lossy().as_bytes());
        hasher.update([
            0u8,
            u8::from(snap.exists),
            u8::from(snap.is_symlink),
            u8::from(snap.is_dir),
        ]);
        hasher.update(snap.len.to_be_bytes());
        hasher.update(snap.content_sha256.as_deref().unwrap_or("-").as_bytes());
        hasher.update(b"\0");
        hasher.update(snap.entries_sha256.as_deref().unwrap_or("-").as_bytes());
        hasher.update(b"\0");
    }
    hex::encode(hasher.finalize())
}

/// Re-verify `workspace_root` and every [`ApprovalTargetStateSnapshot`] against live filesystem
/// state, failing closed if any target changed content/size, appeared/disappeared, or became a symlink (`§3.1`).
pub fn verify_workspace_target_snapshots(
    expected_workspace_root: &Path,
    expected_workspace_sha256: &str,
    expected_targets: &[ApprovalTargetStateSnapshot],
) -> Result<(), String> {
    let live_ws = resolve_non_symlink_workspace_root(expected_workspace_root)?;
    let canon_expected = std::fs::canonicalize(expected_workspace_root)
        .unwrap_or_else(|_| expected_workspace_root.to_path_buf());
    if live_ws != canon_expected {
        return Err(format!(
            "workspace_root `{}` changed since Web approval was staged",
            expected_workspace_root.display()
        ));
    }
    let mut live_snapshots = Vec::with_capacity(expected_targets.len());
    for exp in expected_targets {
        if let Ok(meta) = std::fs::symlink_metadata(&exp.path) {
            if meta.file_type().is_symlink() {
                return Err(format!(
                    "target `{}` became a symlink between Web approval and tool dispatch",
                    exp.path.display()
                ));
            }
        }
        let live = capture_approval_target_snapshot(&exp.path)?;
        if live.exists != exp.exists
            || live.is_symlink != exp.is_symlink
            || live.is_dir != exp.is_dir
            || live.len != exp.len
            || live.content_sha256 != exp.content_sha256
            || live.entries_sha256 != exp.entries_sha256
        {
            return Err(format!(
                "workspace target `{}` mutated between Web approval and tool dispatch",
                exp.path.display()
            ));
        }
        live_snapshots.push(live);
    }
    let live_sha = compute_workspace_state_sha256(&live_ws, &live_snapshots);
    if !ct_eq_str(&live_sha, expected_workspace_sha256.trim()) {
        return Err(
            "workspace_state_sha256 diverged between Web approval and tool dispatch".to_string(),
        );
    }
    Ok(())
}

/// Metadata describing an interactive R4 / Web Panel approval request awaiting operator decision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingApprovalRequest {
    pub id: String,
    pub kind: PendingApprovalKind,
    pub tool_name: String,
    pub target_path: PathBuf,
    pub current_workdir: PathBuf,
    pub suggested_workdir: Option<PathBuf>,
    pub suggested_allowed_dir: Option<PathBuf>,
    pub reason: String,
    pub options: Vec<String>,
    pub created_at: DateTime<Utc>,
    /// Lowercase 64-hex SHA-256 over canonical sorted-key JSON tool arguments (`§3.1`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canonical_args_sha256: Option<String>,
    /// Lowercase 64-hex SHA-256 over the bound workspace/target filesystem snapshot (`§3.1`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_state_sha256: Option<String>,
    /// Per-target `(exists, is_symlink, len, content_sha256)` baseline snapshots (`§3.1`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub target_snapshots: Vec<ApprovalTargetStateSnapshot>,
}

/// Outcome returned by [`PendingApprovalBroker::request_bound_and_wait`], including the
/// minted single-use execution `lease_id` when `AllowOnce` passed TOCTOU revalidation (`§3.1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebApprovalOutcome {
    pub request_id: String,
    pub decision: PendingApprovalDecision,
    pub lease_id: Option<String>,
    pub canonical_args_sha256: Option<String>,
    pub workspace_state_sha256: Option<String>,
    pub rejection_reason: Option<String>,
}

/// Bound single-use execution lease minted upon Web `AllowOnce` and consumed right before
/// tool execution (`§3.1`).
#[derive(Clone)]
pub struct WebApprovedExecutionLease {
    lease_id: String,
    request_id: String,
    tool_name: String,
    canonical_args_sha256: String,
    workspace_root: PathBuf,
    workspace_state_sha256: String,
    target_snapshots: Vec<ApprovalTargetStateSnapshot>,
    expires_at: std::time::Instant,
    extra_revalidator: Option<WebClosureRevalidatorFn>,
}

impl std::fmt::Debug for WebApprovedExecutionLease {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebApprovedExecutionLease")
            .field("lease_id", &self.lease_id)
            .field("request_id", &self.request_id)
            .field("tool_name", &self.tool_name)
            .field("canonical_args_sha256", &self.canonical_args_sha256)
            .field("workspace_root", &self.workspace_root)
            .field("workspace_state_sha256", &self.workspace_state_sha256)
            .field("target_count", &self.target_snapshots.len())
            .finish()
    }
}

impl WebApprovedExecutionLease {
    pub fn lease_id(&self) -> &str {
        &self.lease_id
    }

    pub fn request_id(&self) -> &str {
        &self.request_id
    }

    pub fn tool_name(&self) -> &str {
        &self.tool_name
    }

    pub fn canonical_args_sha256(&self) -> &str {
        &self.canonical_args_sha256
    }

    pub fn workspace_root(&self) -> &Path {
        &self.workspace_root
    }

    pub fn workspace_state_sha256(&self) -> &str {
        &self.workspace_state_sha256
    }

    /// Acquire the shared per-workspace approval dispatch mutex so TOCTOU verification and
    /// subsequent tool execution serialize cleanly with Device Mesh and sibling Web leases.
    pub async fn acquire_workspace_lock(&self) -> tokio::sync::OwnedMutexGuard<()> {
        crate::evolve::server::device_mesh::workspace_approval_dispatch_mutex(&self.workspace_root)
            .lock_owned()
            .await
    }

    /// Re-verify exact `(tool_name, canonical_args_sha256, workspace_root, workspace_state_sha256, expiry)`
    /// and live per-target filesystem snapshots immediately before tool execution (`§3.1`).
    pub fn verify_before_execution(
        &self,
        tool_name: &str,
        args: &serde_json::Value,
        current_workspace_root: &Path,
    ) -> Result<(), String> {
        if std::time::Instant::now() >= self.expires_at {
            return Err(format!(
                "Web approval execution lease `{}` expired before tool dispatch",
                self.lease_id
            ));
        }
        if tool_name.trim() != self.tool_name {
            return Err(format!(
                "Web approval execution lease tool mismatch: approved `{}`, attempted `{}`",
                self.tool_name,
                tool_name.trim()
            ));
        }
        let live_args_sha = compute_canonical_args_sha256(args);
        if !ct_eq_str(&live_args_sha, &self.canonical_args_sha256) {
            return Err(
                "Web approval canonical arguments SHA-256 drifted between approval and tool dispatch"
                    .to_string(),
            );
        }
        let live_ws = resolve_non_symlink_workspace_root(current_workspace_root)?;
        if live_ws != self.workspace_root {
            return Err(format!(
                "Web approval workspace_root drifted: approved `{}`, attempted `{}`",
                self.workspace_root.display(),
                live_ws.display()
            ));
        }
        verify_workspace_target_snapshots(
            &self.workspace_root,
            &self.workspace_state_sha256,
            &self.target_snapshots,
        )?;
        if let Some(ref extra) = self.extra_revalidator {
            extra()?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
enum BrokerInternalResolution {
    Decided {
        decision: PendingApprovalDecision,
        lease_id: Option<String>,
        rejection_reason: Option<String>,
    },
}

struct PendingApprovalEntry {
    request: PendingApprovalRequest,
    extra_revalidator: Option<WebClosureRevalidatorFn>,
    lease_ttl: Duration,
    responder: oneshot::Sender<BrokerInternalResolution>,
}

impl std::fmt::Debug for PendingApprovalEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PendingApprovalEntry")
            .field("request", &self.request)
            .field("has_extra_revalidator", &self.extra_revalidator.is_some())
            .field("lease_ttl", &self.lease_ttl)
            .finish()
    }
}

/// Shared async broker (`tokio::sync::oneshot`) bridging interactive CLI/TUI prompts
/// and Web Panel (`/api/phi/approvals`) decisions without holding locks across `.await`.
#[derive(Debug, Default)]
pub struct PendingApprovalBroker {
    entries: Mutex<BTreeMap<String, PendingApprovalEntry>>,
    committed_leases: Mutex<BTreeMap<String, WebApprovedExecutionLease>>,
    web_operator_connected: AtomicBool,
}

impl PendingApprovalBroker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Mark whether an interactive Web Panel operator is currently connected.
    /// Defaults to `false` so headless runs fail closed unless an operator is attached.
    pub fn set_web_operator_connected(&self, connected: bool) {
        self.web_operator_connected
            .store(connected, Ordering::SeqCst);
    }

    /// Whether an interactive Web Panel operator is currently connected.
    pub fn has_web_operator(&self) -> bool {
        self.web_operator_connected.load(Ordering::SeqCst)
    }

    fn sweep_expired_leases(&self) {
        let now = std::time::Instant::now();
        let mut leases = self
            .committed_leases
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        leases.retain(|_, lease| lease.expires_at > now);
    }

    fn submit_internal(
        &self,
        mut request: PendingApprovalRequest,
        extra_revalidator: Option<WebClosureRevalidatorFn>,
        lease_ttl: Duration,
    ) -> (String, oneshot::Receiver<BrokerInternalResolution>) {
        if request.id.trim().is_empty() {
            request.id = uuid::Uuid::new_v4().to_string();
        }
        let id = request.id.clone();
        let (tx, rx) = oneshot::channel();
        let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        while guard.len() >= MAX_PENDING_APPROVALS {
            if let Some(oldest_key) = guard.keys().next().cloned() {
                if let Some(evicted) = guard.remove(&oldest_key) {
                    let _ = evicted.responder.send(BrokerInternalResolution::Decided {
                        decision: PendingApprovalDecision::Deny,
                        lease_id: None,
                        rejection_reason: Some(
                            "evicted by pending approval capacity cap".to_string(),
                        ),
                    });
                }
            } else {
                break;
            }
        }
        guard.insert(
            id.clone(),
            PendingApprovalEntry {
                request,
                extra_revalidator,
                lease_ttl,
                responder: tx,
            },
        );
        (id, rx)
    }

    /// Enqueue a pending request and return `(request_id, decision_receiver)`.
    pub fn submit(
        &self,
        request: PendingApprovalRequest,
    ) -> (String, oneshot::Receiver<PendingApprovalDecision>) {
        let (id, internal_rx) = self.submit_internal(request, None, DEFAULT_WEB_APPROVAL_LEASE_TTL);
        let (tx, rx) = oneshot::channel();
        tokio::spawn(async move {
            if let Ok(BrokerInternalResolution::Decided { decision, .. }) = internal_rx.await {
                let _ = tx.send(decision);
            }
        });
        (id, rx)
    }

    /// Snapshot all currently pending approval requests.
    pub fn list_pending(&self) -> Vec<PendingApprovalRequest> {
        let guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        guard.values().map(|e| e.request.clone()).collect()
    }

    /// Fetch a single pending request by ID.
    pub fn get_pending(&self, id: &str) -> Option<PendingApprovalRequest> {
        let guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        guard.get(id).map(|e| e.request.clone())
    }

    /// Resolve a pending request by ID and wake the awaiting caller.
    ///
    /// When `decision` is [`PendingApprovalDecision::AllowOnce`] and the request carries
    /// bound `canonical_args_sha256` and `workspace_state_sha256` digests, decision-time
    /// TOCTOU revalidation runs immediately and mints a single-use [`WebApprovedExecutionLease`]
    /// only if the workspace/target state has not drifted (`§3.1`).
    pub fn resolve(&self, id: &str, decision: PendingApprovalDecision) -> Result<(), String> {
        self.sweep_expired_leases();
        let entry = {
            let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
            guard.remove(id)
        };
        let Some(entry) = entry else {
            return Err(format!("No pending approval request with id `{id}`"));
        };

        let mut final_decision = decision;
        let mut minted_lease_id = None;
        let mut rejection_reason = None;

        if matches!(final_decision, PendingApprovalDecision::AllowOnce) {
            if let (Some(ref args_sha), Some(ref ws_sha)) = (
                &entry.request.canonical_args_sha256,
                &entry.request.workspace_state_sha256,
            ) {
                let verify_res = resolve_non_symlink_workspace_root(&entry.request.current_workdir)
                    .and_then(|canon_ws| {
                        verify_workspace_target_snapshots(
                            &canon_ws,
                            ws_sha,
                            &entry.request.target_snapshots,
                        )?;
                        if let Some(ref extra) = entry.extra_revalidator {
                            extra()?;
                        }
                        Ok(canon_ws)
                    });
                match verify_res {
                    Ok(canon_ws) => {
                        let lease_id = format!(
                            "{WEB_EXECUTION_LEASE_ID_PREFIX}{}",
                            uuid::Uuid::new_v4().simple()
                        );
                        let lease = WebApprovedExecutionLease {
                            lease_id: lease_id.clone(),
                            request_id: entry.request.id.clone(),
                            tool_name: entry.request.tool_name.trim().to_string(),
                            canonical_args_sha256: args_sha.clone(),
                            workspace_root: canon_ws,
                            workspace_state_sha256: ws_sha.clone(),
                            target_snapshots: entry.request.target_snapshots.clone(),
                            expires_at: std::time::Instant::now() + entry.lease_ttl,
                            extra_revalidator: entry.extra_revalidator.clone(),
                        };
                        self.committed_leases
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .insert(lease_id.clone(), lease);
                        minted_lease_id = Some(lease_id);
                    }
                    Err(toctou_err) => {
                        final_decision = PendingApprovalDecision::Deny;
                        rejection_reason = Some(toctou_err);
                    }
                }
            }
        }

        entry
            .responder
            .send(BrokerInternalResolution::Decided {
                decision: final_decision,
                lease_id: minted_lease_id.clone(),
                rejection_reason,
            })
            .map_err(|_| {
                if let Some(ref lid) = minted_lease_id {
                    self.discard_execution_lease_by_id(lid);
                }
                format!("Approval requester for `{id}` is no longer waiting")
            })
    }

    /// Consume and return the single-use [`WebApprovedExecutionLease`] bound to `lease_id`
    /// right before `tool_dispatch` executes the approved tool call (`§3.1`).
    ///
    /// Replay attempts or expired leases return `None`.
    pub fn take_execution_lease_by_id(&self, lease_id: &str) -> Option<WebApprovedExecutionLease> {
        let trimmed = lease_id.trim();
        if trimmed.is_empty() {
            return None;
        }
        let now = std::time::Instant::now();
        let mut guard = self
            .committed_leases
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        guard.retain(|_, lease| lease.expires_at > now);
        guard.remove(trimmed)
    }

    /// Discard an unconsumed execution lease by `lease_id` (e.g., on `PreToolUse` hook skip or cancellation).
    pub fn discard_execution_lease_by_id(&self, lease_id: &str) -> bool {
        let trimmed = lease_id.trim();
        if trimmed.is_empty() {
            return false;
        }
        self.committed_leases
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(trimmed)
            .is_some()
    }

    fn discard_execution_leases_for_request(&self, request_id: &str) {
        self.committed_leases
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|_, lease| lease.request_id != request_id);
    }

    /// Cancel and remove a pending request (e.g. on timeout or task cancellation).
    pub fn cancel(&self, id: &str) -> bool {
        let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        guard.remove(id).is_some()
    }

    /// Number of currently pending requests.
    pub fn len(&self) -> usize {
        self.entries.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    /// Whether no approval requests are currently pending.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Submit a request and await an operator decision (fail-closed [`PendingApprovalDecision::Deny`]
    /// on timeout, cancellation, or dropped channel).
    pub async fn request_and_wait(
        &self,
        request: PendingApprovalRequest,
        timeout: Option<Duration>,
    ) -> PendingApprovalDecision {
        let lease_ttl = timeout
            .map(|d| d.max(Duration::from_secs(30)))
            .unwrap_or(DEFAULT_WEB_APPROVAL_LEASE_TTL);
        let (id, rx) = self.submit_internal(request, None, lease_ttl);
        let outcome = match timeout {
            Some(dur) => match tokio::time::timeout(dur, rx).await {
                Ok(Ok(BrokerInternalResolution::Decided { decision, .. })) => decision,
                Ok(Err(_)) | Err(_) => PendingApprovalDecision::Deny,
            },
            None => match rx.await {
                Ok(BrokerInternalResolution::Decided { decision, .. }) => decision,
                Err(_) => PendingApprovalDecision::Deny,
            },
        };
        self.cancel(&id);
        self.discard_execution_leases_for_request(&id);
        outcome
    }

    /// Submit a bound tool-approval request (`canonical_args_sha256` + `workspace_state_sha256`)
    /// and await a [`WebApprovalOutcome`] carrying the single-use execution `lease_id` on `AllowOnce` (`§3.1`).
    pub async fn request_bound_and_wait(
        &self,
        request: PendingApprovalRequest,
        extra_revalidator: Option<WebClosureRevalidatorFn>,
        timeout: Option<Duration>,
    ) -> WebApprovalOutcome {
        let req_args_sha = request.canonical_args_sha256.clone();
        let req_ws_sha = request.workspace_state_sha256.clone();
        if req_args_sha.as_deref().unwrap_or("").trim().is_empty()
            || req_ws_sha.as_deref().unwrap_or("").trim().is_empty()
        {
            return WebApprovalOutcome {
                request_id: request.id,
                decision: PendingApprovalDecision::Deny,
                lease_id: None,
                canonical_args_sha256: req_args_sha,
                workspace_state_sha256: req_ws_sha,
                rejection_reason: Some(
                    "bound Web approval request missing canonical_args_sha256 or workspace_state_sha256"
                        .to_string(),
                ),
            };
        }

        let lease_ttl = timeout
            .map(|d| d.max(Duration::from_secs(30)))
            .unwrap_or(DEFAULT_WEB_APPROVAL_LEASE_TTL);
        let (id, rx) = self.submit_internal(request, extra_revalidator, lease_ttl);
        struct CancelBoundRequestOnDrop<'a> {
            broker: &'a PendingApprovalBroker,
            request_id: String,
            keep_minted_lease: bool,
        }
        impl Drop for CancelBoundRequestOnDrop<'_> {
            fn drop(&mut self) {
                self.broker.cancel(&self.request_id);
                if !self.keep_minted_lease {
                    self.broker
                        .discard_execution_leases_for_request(&self.request_id);
                }
            }
        }
        let mut drop_guard = CancelBoundRequestOnDrop {
            broker: self,
            request_id: id.clone(),
            keep_minted_lease: false,
        };

        let resolved = match timeout {
            Some(dur) => match tokio::time::timeout(dur, rx).await {
                Ok(Ok(res)) => Some(res),
                Ok(Err(_)) | Err(_) => None,
            },
            None => rx.await.ok(),
        };

        match resolved {
            Some(BrokerInternalResolution::Decided {
                decision,
                lease_id,
                rejection_reason,
            }) => {
                if matches!(decision, PendingApprovalDecision::AllowOnce) && lease_id.is_some() {
                    drop_guard.keep_minted_lease = true;
                }
                WebApprovalOutcome {
                    request_id: id,
                    decision,
                    lease_id,
                    canonical_args_sha256: req_args_sha,
                    workspace_state_sha256: req_ws_sha,
                    rejection_reason,
                }
            }
            None => WebApprovalOutcome {
                request_id: id,
                decision: PendingApprovalDecision::Deny,
                lease_id: None,
                canonical_args_sha256: req_args_sha,
                workspace_state_sha256: req_ws_sha,
                rejection_reason: Some("Web approval timed out or channel closed".to_string()),
            },
        }
    }
}

#[cfg(target_os = "linux")]
const ELOOP_ERRNO: i32 = 40;
#[cfg(target_os = "macos")]
const ELOOP_ERRNO: i32 = 62;
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
const ELOOP_ERRNO: i32 = -1;

fn is_macos_os_firmlink_root(path: &Path) -> bool {
    cfg!(target_os = "macos") && matches!(path.to_str(), Some("/tmp" | "/var" | "/etc" | "/home"))
}

fn has_parent_dir_component(path: &Path) -> bool {
    path.components().any(|c| matches!(c, Component::ParentDir))
}

fn has_forbidden_windows_or_dot_segment(path: &Path) -> bool {
    for comp in path.components() {
        if let Component::Normal(os) = comp {
            let Some(s) = os.to_str() else {
                continue;
            };
            let lower = s.to_ascii_lowercase();
            if matches!(
                lower.as_str(),
                ".git"
                    | ".selfware"
                    | ".ssh"
                    | ".aws"
                    | ".gnupg"
                    | ".kube"
                    | ".docker"
                    | ".azure"
                    | ".netrc"
                    | ".npmrc"
                    | ".pypirc"
                    | ".claude"
                    | ".codex"
                    | ".agents"
                    | ".qwen"
                    | ".superpowers"
                    | "secrets"
                    | "appdata"
                    | "localappdata"
            ) || lower == ".env"
                || lower.starts_with(".env.")
                || lower.ends_with(".env")
            {
                return true;
            }
        }
    }
    false
}

fn matches_denied_or_protected(
    raw_str: &str,
    path: &Path,
    safety_config: &SafetyConfig,
    protected_paths: &[String],
) -> Option<String> {
    let effective_denied = union_with_default_denied_paths(safety_config.denied_paths.clone());
    let glob_str = to_glob_form(raw_str);
    let trimmed_glob = glob_str.trim_end_matches('/');
    let probe_child = if trimmed_glob.is_empty() {
        "__probe__".to_string()
    } else {
        format!("{trimmed_glob}/__probe__")
    };

    for pattern in &effective_denied {
        let pat_str = to_glob_form(pattern);
        if let Ok(pat) = glob::Pattern::new(&pat_str) {
            if pat.matches_with(&glob_str, DENIED_GLOB_MATCH_OPTIONS)
                || pat.matches_with(&probe_child, DENIED_GLOB_MATCH_OPTIONS)
            {
                return Some(format!("matches denied pattern `{pattern}`"));
            }
            if !pattern.contains('/') && !pattern.contains('\\') {
                for comp in path.components() {
                    if let Component::Normal(name) = comp {
                        let name_s = name.to_string_lossy();
                        if pat.matches_with(&name_s, DENIED_GLOB_MATCH_OPTIONS) {
                            return Some(format!("matches denied pattern `{pattern}`"));
                        }
                    }
                }
            }
        }
    }

    let home_expanded_protected: Vec<String> = protected_paths
        .iter()
        .map(|p| expand_tilde_string(p))
        .collect();
    for prot in &home_expanded_protected {
        let prot_norm = to_glob_form(prot)
            .trim_end_matches('/')
            .to_ascii_lowercase();
        if prot_norm.is_empty() {
            continue;
        }
        let target_lower = trimmed_glob.to_ascii_lowercase();
        if prot_norm.starts_with('/') || prot_norm.get(1..2) == Some(":") {
            if target_lower == prot_norm || target_lower.starts_with(&format!("{prot_norm}/")) {
                return Some(format!("matches protected path `{prot}`"));
            }
        } else {
            for comp in path.components() {
                if let Component::Normal(name) = comp {
                    if name.to_string_lossy().eq_ignore_ascii_case(&prot_norm) {
                        return Some(format!("matches protected segment `{prot}`"));
                    }
                }
            }
        }
    }

    None
}

fn expand_tilde_string(raw: &str) -> String {
    let home_opt = std::env::var_os("HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(dirs::home_dir);
    if raw == "~" {
        return home_opt
            .map(|h| h.to_string_lossy().into_owned())
            .unwrap_or_else(|| raw.to_string());
    }
    if let Some(rest) = raw.strip_prefix("~/") {
        if let Some(home) = home_opt {
            return home.join(rest).to_string_lossy().into_owned();
        }
    }
    raw.to_string()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn percent_decode_once(input: &str) -> Result<String, String> {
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
    String::from_utf8(out)
        .map_err(|_| "percent-escapes decode to invalid UTF-8 (overlong encoding?)".to_string())
}

/// Match `PathValidator::decode_path_escapes`: decode up to 4 rounds of
/// percent-encoding, normalize `\` -> `/`, and reject dot-overflow segments.
fn decode_path_escapes_4_rounds(input: &str) -> Result<String, String> {
    let mut current = input.to_string();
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
            return Err(format!(
                "dot-overflow component `{component}` is non-remediable"
            ));
        }
    }
    Ok(normalized)
}

fn check_single_path_hard_deny(
    raw_str: &str,
    path: &Path,
    safety_config: &SafetyConfig,
    protected_paths: &[String],
) -> Option<String> {
    let trimmed = raw_str.trim();
    if trimmed.is_empty() {
        return Some("empty path".to_string());
    }
    if trimmed.contains('\0') || trimmed.chars().any(char::is_control) {
        return Some("path contains control or NUL characters".to_string());
    }

    let decoded = match decode_path_escapes_4_rounds(trimmed) {
        Ok(d) => d,
        Err(reason) => return Some(reason),
    };
    if decoded.contains('\0') || decoded.chars().any(char::is_control) {
        return Some("decoded path contains control or NUL characters".to_string());
    }
    let decoded_path = Path::new(&decoded);

    for (cand_str, cand_path) in [(trimmed, path), (decoded.as_str(), decoded_path)] {
        if has_parent_dir_component(cand_path)
            || cand_str.split(['/', '\\']).any(|seg| seg.trim() == "..")
        {
            return Some("parent-directory (`..`) traversal is non-remediable".to_string());
        }

        let lower = cand_str.to_ascii_lowercase();
        if lower.contains("%appdata%")
            || lower.contains("%localappdata%")
            || lower.contains("$home")
            || lower.contains("${home}")
        {
            return Some("environment-variable path root is non-remediable".to_string());
        }

        if has_forbidden_windows_or_dot_segment(cand_path) {
            return Some(
                "sensitive credential, VCS, or agent-state segment is hard-denied".to_string(),
            );
        }

        if path_has_forbidden_private_discovery_component(cand_path, false, false) {
            return Some("private discovery or credential component is hard-denied".to_string());
        }

        if let Some(reason) = is_disallowed_allowlist_target(cand_str) {
            return Some(reason.to_string());
        }

        if overlaps_default_denied_path(cand_str) {
            return Some("overlaps built-in default_denied_paths".to_string());
        }

        if let Some(reason) =
            matches_denied_or_protected(cand_str, cand_path, safety_config, protected_paths)
        {
            return Some(reason);
        }
    }

    None
}

fn inspect_filesystem_safety(
    path: &Path,
    working_dir: Option<&Path>,
) -> std::result::Result<PathBuf, String> {
    // Reject any symlinked component along existing ancestors (except macOS
    // root firmlink aliases like `/var`, `/tmp`, `/etc`, `/home`).
    for ancestor in path.ancestors() {
        if ancestor.as_os_str().is_empty() || ancestor == Path::new("/") {
            break;
        }
        if is_macos_os_firmlink_root(ancestor) {
            continue;
        }
        match std::fs::symlink_metadata(ancestor) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(format!(
                    "refusing symlink component `{}`",
                    ancestor.display()
                ));
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                return Err(format!("cannot inspect `{}`: {e}", ancestor.display()));
            }
        }
    }

    let resolved = match std::fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(format!("refusing symlink target `{}`", path.display()));
            }
            if !meta.file_type().is_file() && !meta.file_type().is_dir() {
                return Err(format!(
                    "refusing non-regular target `{}` (FIFO, socket, or device)",
                    path.display()
                ));
            }
            #[cfg(unix)]
            if meta.file_type().is_file() {
                use std::os::unix::fs::MetadataExt;
                if meta.nlink() != 1 {
                    return Err(format!(
                        "refusing multiply-linked hardlink `{}` (nlink={})",
                        path.display(),
                        meta.nlink()
                    ));
                }
            }
            match open_nofollow_and_resolve(path) {
                Ok(real) => real,
                Err(e) if e.raw_os_error() == Some(ELOOP_ERRNO) => {
                    return Err(format!(
                        "refusing symlink target `{}` (ELOOP)",
                        path.display()
                    ));
                }
                Err(e) => {
                    return Err(format!(
                        "failed O_NOFOLLOW inspection of `{}`: {e}",
                        path.display()
                    ));
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // Walk up to the deepest existing ancestor and open with O_NOFOLLOW.
            let mut found_real = None;
            for anc in path.ancestors().skip(1) {
                if anc.as_os_str().is_empty() {
                    break;
                }
                match open_nofollow_and_resolve(anc) {
                    Ok(real_anc) => {
                        let tail = path.strip_prefix(anc).map_err(|_| {
                            format!("failed resolving suffix for `{}`", path.display())
                        })?;
                        found_real = Some(real_anc.join(tail));
                        break;
                    }
                    Err(ae) if ae.raw_os_error() == Some(ELOOP_ERRNO) => {
                        return Err(format!(
                            "refusing symlink ancestor `{}` (ELOOP)",
                            anc.display()
                        ));
                    }
                    Err(ae) if ae.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(ae) => {
                        return Err(format!(
                            "failed O_NOFOLLOW ancestor inspection of `{}`: {ae}",
                            anc.display()
                        ));
                    }
                }
            }
            found_real.unwrap_or_else(|| normalize_path(path))
        }
        Err(e) => {
            return Err(format!("cannot inspect `{}`: {e}", path.display()));
        }
    };

    if let Some(wd) = working_dir {
        let wd_norm = normalize_path(wd);
        if path.starts_with(wd) && !resolved.starts_with(&wd_norm) {
            return Err(format!(
                "path `{}` escapes resolved workspace root `{}`",
                path.display(),
                wd_norm.display()
            ));
        }
    }

    Ok(resolved)
}

/// Classify whether a blocked path operation is strictly non-remediable
/// (`NonRemediableHardDeny`) or eligible for interactive JIT remediation (`Remediable`).
pub fn classify_remediable_block(
    path: &Path,
    err_kind: JitBlockErrorKind,
    safety_config: &SafetyConfig,
    taint_blocked: bool,
) -> JitBlockClassification {
    let default_protected = YoloConfig::default().protected_paths;
    classify_remediable_block_with_context(
        path,
        None,
        err_kind,
        safety_config,
        &default_protected,
        taint_blocked,
    )
}

/// Context-aware variant of [`classify_remediable_block`] accepting an optional
/// `working_dir` (to detect symlink escapes out of `working_dir`) and custom
/// `protected_paths`.
pub fn classify_remediable_block_with_context(
    path: &Path,
    working_dir: Option<&Path>,
    err_kind: JitBlockErrorKind,
    safety_config: &SafetyConfig,
    protected_paths: &[String],
    taint_blocked: bool,
) -> JitBlockClassification {
    if taint_blocked {
        return JitBlockClassification::NonRemediableHardDeny {
            reason: "session taint airlock is active; declassify via interactive foreground prompt first".to_string(),
        };
    }

    if !matches!(
        err_kind,
        JitBlockErrorKind::PathNotAllowed
            | JitBlockErrorKind::PathOutsideWorkspace
            | JitBlockErrorKind::ReadOnlyTaskPolicy
    ) {
        return JitBlockClassification::NonRemediableHardDeny {
            reason: format!("block kind `{err_kind:?}` is strictly non-remediable"),
        };
    }

    let raw_display = path.to_string_lossy();
    let expanded_str = expand_tilde_string(&raw_display);
    let expanded_path = PathBuf::from(&expanded_str);

    for (cand_str, cand_path) in [
        (raw_display.as_ref(), path),
        (expanded_str.as_str(), expanded_path.as_path()),
    ] {
        if let Some(reason) =
            check_single_path_hard_deny(cand_str, cand_path, safety_config, protected_paths)
        {
            return JitBlockClassification::NonRemediableHardDeny { reason };
        }
    }

    let anchored_path = if expanded_path.is_absolute() {
        expanded_path
    } else if let Some(wd) = working_dir {
        wd.join(&expanded_path)
    } else {
        expanded_path
    };

    let resolved_path = match inspect_filesystem_safety(&anchored_path, working_dir) {
        Ok(r) => r,
        Err(reason) => return JitBlockClassification::NonRemediableHardDeny { reason },
    };

    let resolved_str = resolved_path.to_string_lossy();
    if let Some(reason) = check_single_path_hard_deny(
        &resolved_str,
        &resolved_path,
        safety_config,
        protected_paths,
    ) {
        return JitBlockClassification::NonRemediableHardDeny { reason };
    }

    let suggested_dir = if resolved_path.is_dir() {
        resolved_path.clone()
    } else {
        resolved_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| resolved_path.clone())
    };
    let suggested_dir_str = suggested_dir.to_string_lossy();
    if let Some(reason) = check_single_path_hard_deny(
        &suggested_dir_str,
        &suggested_dir,
        safety_config,
        protected_paths,
    ) {
        return JitBlockClassification::NonRemediableHardDeny { reason };
    }

    JitBlockClassification::Remediable {
        resolved_path,
        suggested_dir,
        kind: err_kind,
    }
}

/// Validate a directory candidate before adding `<dir>/**` to `safety.allowed_paths`.
/// Rejects overly broad wildcards (`*`, `/`, `$HOME`, `${HOME}`, `~`), traversals,
/// symlinks, and all hard-deny / protected paths.
pub fn validate_allowed_dir_candidate(
    dir: &Path,
    safety_config: &SafetyConfig,
) -> Result<PathBuf, String> {
    let raw = dir.to_string_lossy();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("empty directory path cannot be added to allowed_paths".to_string());
    }
    let lower = trimmed.replace('\\', "/").to_ascii_lowercase();
    if lower.contains('*') || lower.contains('?') || lower.contains('[') {
        return Err(format!(
            "wildcard pattern `{trimmed}` cannot be persisted as an allowed directory"
        ));
    }
    if matches!(
        lower.as_str(),
        "/" | "~" | "$home" | "${home}" | "." | "./" | ".."
    ) {
        return Err(format!(
            "overly broad directory `{trimmed}` cannot be added to allowed_paths"
        ));
    }

    let default_protected = YoloConfig::default().protected_paths;
    if let Some(reason) =
        check_single_path_hard_deny(trimmed, dir, safety_config, &default_protected)
    {
        return Err(reason);
    }

    let expanded = PathBuf::from(expand_tilde_string(trimmed));
    let abs_dir = if expanded.is_absolute() {
        expanded
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(expanded)
    };
    let resolved = inspect_filesystem_safety(&abs_dir, None)?;
    let dir_meta = std::fs::symlink_metadata(&resolved)
        .map_err(|e| format!("cannot inspect directory `{}`: {e}", resolved.display()))?;
    if dir_meta.file_type().is_symlink() || !dir_meta.file_type().is_dir() {
        return Err(format!(
            "allowed_paths persistence requires an existing non-symlink directory, got `{}`",
            resolved.display()
        ));
    }
    let resolved_str = resolved.to_string_lossy();
    if let Some(reason) =
        check_single_path_hard_deny(&resolved_str, &resolved, safety_config, &default_protected)
    {
        return Err(reason);
    }
    Ok(resolved)
}

fn escape_glob_literal(path_str: &str) -> String {
    let norm = to_glob_form(path_str);
    if !norm.contains(['*', '?', '[', ']']) {
        return norm;
    }
    let mut out = String::with_capacity(norm.len() + 8);
    for ch in norm.chars() {
        match ch {
            '*' => out.push_str("[*]"),
            '?' => out.push_str("[?]"),
            '[' => out.push_str("[[]"),
            ']' => out.push_str("[]]"),
            other => out.push(other),
        }
    }
    out
}

/// Scoped single-turn single-file grant (`[1] Allow this file once`) without
/// using [`crate::safety::permissions::PermissionStore`].
///
/// Inserts only the single canonical file path into `SafetyConfig.allowed_paths`
/// (never a broad directory glob) and holds the exact prior `SafetyConfig` so
/// callers can revert immediately after the retried edit finishes.
#[derive(Debug, Clone)]
pub struct SingleFileOnceGuard {
    previous_safety: SafetyConfig,
    scoped_safety: SafetyConfig,
    canonical_file: PathBuf,
    granted_entry: String,
    reverted: bool,
}

impl SingleFileOnceGuard {
    /// Validate `target_path` against [`classify_remediable_block`] and prepare
    /// a temporary `SafetyConfig` permitting only that single canonical file.
    pub fn prepare(
        current_safety: &SafetyConfig,
        target_path: &Path,
        working_dir: Option<&Path>,
        taint_blocked: bool,
    ) -> Result<Self, String> {
        let default_protected = YoloConfig::default().protected_paths;
        let resolved_file = match classify_remediable_block_with_context(
            target_path,
            working_dir,
            JitBlockErrorKind::PathNotAllowed,
            current_safety,
            &default_protected,
            taint_blocked,
        ) {
            JitBlockClassification::Remediable { resolved_path, .. } => resolved_path,
            JitBlockClassification::NonRemediableHardDeny { reason } => return Err(reason),
        };
        if resolved_file.is_dir() {
            return Err(format!(
                "refusing single-file-once grant on directory `{}`",
                resolved_file.display()
            ));
        }

        let granted_entry = escape_glob_literal(&resolved_file.to_string_lossy());
        let mut scoped_safety = current_safety.clone();
        if scoped_safety.allowed_paths.is_empty() {
            // Preserve current workspace access while `allowed_paths` is temporarily non-empty.
            scoped_safety.allowed_paths = default_allowed_paths();
        }
        if !scoped_safety.allowed_paths.contains(&granted_entry) {
            scoped_safety.allowed_paths.push(granted_entry.clone());
        }
        scoped_safety.denied_paths =
            union_with_default_denied_paths(scoped_safety.denied_paths.clone());

        Ok(Self {
            previous_safety: current_safety.clone(),
            scoped_safety,
            canonical_file: resolved_file,
            granted_entry,
            reverted: false,
        })
    }

    /// Validate all `target_paths` against [`classify_remediable_block_with_context`]
    /// and prepare a temporary `SafetyConfig` permitting only those canonical files.
    pub fn prepare_many(
        current_safety: &SafetyConfig,
        target_paths: &[PathBuf],
        working_dir: Option<&Path>,
        taint_blocked: bool,
    ) -> Result<Self, String> {
        let Some((first, rest)) = target_paths.split_first() else {
            return Err("no target file paths provided for single-file-once grant".to_string());
        };
        let mut guard = Self::prepare(current_safety, first, working_dir, taint_blocked)?;
        let default_protected = YoloConfig::default().protected_paths;
        for path in rest {
            let resolved_file = match classify_remediable_block_with_context(
                path,
                working_dir,
                JitBlockErrorKind::PathNotAllowed,
                current_safety,
                &default_protected,
                taint_blocked,
            ) {
                JitBlockClassification::Remediable { resolved_path, .. } => resolved_path,
                JitBlockClassification::NonRemediableHardDeny { reason } => return Err(reason),
            };
            if resolved_file.is_dir() {
                return Err(format!(
                    "refusing single-file-once grant on directory `{}`",
                    resolved_file.display()
                ));
            }
            let entry = escape_glob_literal(&resolved_file.to_string_lossy());
            if !guard.scoped_safety.allowed_paths.contains(&entry) {
                guard.scoped_safety.allowed_paths.push(entry);
            }
        }
        Ok(guard)
    }

    pub fn scoped_safety(&self) -> &SafetyConfig {
        &self.scoped_safety
    }

    pub fn previous_safety(&self) -> &SafetyConfig {
        &self.previous_safety
    }

    pub fn canonical_file(&self) -> &Path {
        &self.canonical_file
    }

    pub fn granted_entry(&self) -> &str {
        &self.granted_entry
    }

    /// Consume this guard and return the exact prior [`SafetyConfig`] for immediate restoration.
    pub fn into_previous_safety(mut self) -> SafetyConfig {
        self.reverted = true;
        self.previous_safety.clone()
    }

    /// Revert `target` back to the pre-grant [`SafetyConfig`].
    pub fn revert_into(&mut self, target: &mut SafetyConfig) {
        if !self.reverted {
            *target = self.previous_safety.clone();
            self.reverted = true;
        }
    }
}

/// Synchronous RAII scope guard that applies a single-file grant to `&mut SafetyConfig`
/// and automatically restores the previous config on drop.
pub struct SingleFileOnceScope<'a> {
    target: &'a mut SafetyConfig,
    previous: Option<SafetyConfig>,
    canonical_file: PathBuf,
}

impl<'a> SingleFileOnceScope<'a> {
    pub fn enter(
        target: &'a mut SafetyConfig,
        target_path: &Path,
        working_dir: Option<&Path>,
        taint_blocked: bool,
    ) -> Result<Self, String> {
        let guard = SingleFileOnceGuard::prepare(target, target_path, working_dir, taint_blocked)?;
        let previous = guard.previous_safety.clone();
        let canonical_file = guard.canonical_file.clone();
        *target = guard.scoped_safety;
        Ok(Self {
            target,
            previous: Some(previous),
            canonical_file,
        })
    }

    pub fn canonical_file(&self) -> &Path {
        &self.canonical_file
    }

    pub fn active_safety(&self) -> &SafetyConfig {
        self.target
    }
}

impl Drop for SingleFileOnceScope<'_> {
    fn drop(&mut self) {
        if let Some(prev) = self.previous.take() {
            *self.target = prev;
        }
    }
}

/// Shared RAII guard over `Arc<RwLock<SafetyConfig>>` that restores `SafetyConfig`
/// automatically on drop (including across async `.await` or panic unwinds).
pub struct SingleFileOnceSharedGuard {
    target: Arc<RwLock<SafetyConfig>>,
    previous: Option<SafetyConfig>,
    canonical_file: PathBuf,
}

impl SingleFileOnceSharedGuard {
    pub fn enter(
        target: Arc<RwLock<SafetyConfig>>,
        target_path: &Path,
        working_dir: Option<&Path>,
        taint_blocked: bool,
    ) -> Result<Self, String> {
        let current = target.read().unwrap_or_else(|e| e.into_inner()).clone();
        let guard =
            SingleFileOnceGuard::prepare(&current, target_path, working_dir, taint_blocked)?;
        let previous = guard.previous_safety.clone();
        let canonical_file = guard.canonical_file.clone();
        *target.write().unwrap_or_else(|e| e.into_inner()) = guard.scoped_safety;
        Ok(Self {
            target,
            previous: Some(previous),
            canonical_file,
        })
    }

    pub fn canonical_file(&self) -> &Path {
        &self.canonical_file
    }

    pub fn active_safety(&self) -> SafetyConfig {
        self.target
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

impl Drop for SingleFileOnceSharedGuard {
    fn drop(&mut self) {
        if let Some(prev) = self.previous.take() {
            *self.target.write().unwrap_or_else(|e| e.into_inner()) = prev;
        }
    }
}

/// Target config preference when persisting `safety.allowed_paths`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ConfigTargetPreference {
    #[default]
    Auto,
    ProjectLocal,
    UserGlobal,
}

/// Resolve the target config file (`./selfware.toml` vs `~/.config/selfware/config.toml`).
pub fn resolve_target_config_path(
    workdir: &Path,
    explicit_config: Option<&Path>,
    home_override: Option<&Path>,
    preference: ConfigTargetPreference,
) -> PathBuf {
    if let Some(explicit) = explicit_config {
        return if explicit.is_relative() {
            workdir.join(explicit)
        } else {
            explicit.to_path_buf()
        };
    }

    let local_cfg = workdir.join("selfware.toml");
    let home_dir = home_override.map(Path::to_path_buf).or_else(dirs::home_dir);
    let global_cfg = home_dir.map(|h| h.join(".config").join("selfware").join("config.toml"));

    match preference {
        ConfigTargetPreference::ProjectLocal => local_cfg,
        ConfigTargetPreference::UserGlobal => global_cfg.unwrap_or(local_cfg),
        ConfigTargetPreference::Auto => {
            if std::fs::symlink_metadata(&local_cfg).is_ok() {
                local_cfg
            } else if let Some(global) = global_cfg {
                global
            } else {
                local_cfg
            }
        }
    }
}

/// Options for [`persist_allowed_path_atomically`].
#[derive(Debug, Clone)]
pub struct PersistAllowedPathOptions {
    pub workdir: PathBuf,
    pub allowed_dir: PathBuf,
    pub config_path_override: Option<PathBuf>,
    pub home_override: Option<PathBuf>,
    pub trust_file_override: Option<PathBuf>,
    pub preference: ConfigTargetPreference,
    /// Must be `true` to update `~/.selfware/trusted_repos` after modifying a
    /// checkout-local `selfware.toml`.
    pub trust_confirmed: bool,
}

/// Outcome returned by [`persist_allowed_path_atomically`].
#[derive(Debug, Clone)]
pub struct PersistAllowedPathOutcome {
    pub config_path: PathBuf,
    pub added_entry: String,
    pub updated_safety: SafetyConfig,
    pub config_pre_image: FileBytesPreImage,
    pub trust_pre_image: Option<FileBytesPreImage>,
    pub is_checkout_local: bool,
    pub trust_updated: bool,
    pub trust_notice: Option<String>,
}

#[cfg(unix)]
fn open_parent_dir_for_sync(parent: &Path) -> std::io::Result<std::fs::File> {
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

fn ensure_non_symlink_dir_chain(dir: &Path) -> std::io::Result<()> {
    for anc in dir.ancestors() {
        if anc.as_os_str().is_empty() || anc == Path::new("/") {
            break;
        }
        if is_macos_os_firmlink_root(anc) {
            continue;
        }
        match std::fs::symlink_metadata(anc) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        format!(
                            "refusing symlink or non-directory ancestor `{}`",
                            anc.display()
                        ),
                    ));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        }
    }
    std::fs::create_dir_all(dir)?;
    let meta = std::fs::symlink_metadata(dir)?;
    if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("refusing symlink target directory `{}`", dir.display()),
        ));
    }
    Ok(())
}

fn write_config_atomically_with_dir_sync(
    destination: &Path,
    bytes: &[u8],
    unix_mode: u32,
) -> std::io::Result<()> {
    use std::io::Write;

    let parent = destination
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    ensure_non_symlink_dir_chain(parent)?;

    let (temporary, mut file) =
        crate::session::checkpoint::create_atomic_temp_file(destination, unix_mode)?;
    let write_result = (|| -> std::io::Result<()> {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        crate::session::checkpoint::replace_atomically(&temporary, destination)?;
        #[cfg(unix)]
        {
            let dir_fd = open_parent_dir_for_sync(parent)?;
            dir_fd.sync_all()?;
        }
        Ok(())
    })();
    if write_result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    write_result
}

/// Atomically persist `<allowed_dir>/**` into `safety.allowed_paths` of the
/// resolved config (`./selfware.toml` or `~/.config/selfware/config.toml`),
/// capturing `FileBytesPreImage` (`O_NOFOLLOW`, `nlink == 1`), unioning
/// `default_denied_paths()`, writing via `O_CREAT | O_EXCL | O_NOFOLLOW` +
/// `fsync` + rename + `dir_fd.sync_all()`, and (upon explicit `trust_confirmed`)
/// updating `~/.selfware/trusted_repos` while capturing `trust_pre_image`.
pub fn persist_allowed_path_atomically(
    opts: &PersistAllowedPathOptions,
    current_safety: &SafetyConfig,
) -> Result<PersistAllowedPathOutcome, String> {
    let resolved_dir = validate_allowed_dir_candidate(&opts.allowed_dir, current_safety)?;
    let added_entry = format!(
        "{}/**",
        to_glob_form(&resolved_dir.to_string_lossy()).trim_end_matches('/')
    );

    let config_path = resolve_target_config_path(
        &opts.workdir,
        opts.config_path_override.as_deref(),
        opts.home_override.as_deref(),
        opts.preference,
    );

    if let Some(parent) = config_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        ensure_non_symlink_dir_chain(parent).map_err(|e| {
            format!(
                "failed preparing config directory `{}`: {e}",
                parent.display()
            )
        })?;
    }

    let mut config_pre_image = FileBytesPreImage::capture_before(&config_path).map_err(|e| {
        format!(
            "failed capturing pre-image of `{}`: {e}",
            config_path.display()
        )
    })?;

    let mut root_table: toml::value::Table = if config_pre_image.existed_before {
        let bytes = config_pre_image
            .bytes
            .as_deref()
            .ok_or_else(|| "missing captured config bytes".to_string())?;
        let text = std::str::from_utf8(bytes)
            .map_err(|e| format!("config `{}` is not valid UTF-8: {e}", config_path.display()))?;
        toml::from_str(text).map_err(|e| {
            format!(
                "failed parsing config `{}` (refusing to overwrite malformed TOML): {e}",
                config_path.display()
            )
        })?
    } else {
        toml::value::Table::new()
    };

    let safety_val = root_table
        .entry("safety".to_string())
        .or_insert_with(|| toml::Value::Table(toml::value::Table::new()));
    let Some(safety_table) = safety_val.as_table_mut() else {
        return Err(format!(
            "`[safety]` in `{}` is not a TOML table",
            config_path.display()
        ));
    };

    let mut allowed_list: Vec<String> = match safety_table.get("allowed_paths") {
        Some(toml::Value::Array(items)) => items
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect(),
        Some(_) => {
            return Err(format!(
                "`[safety].allowed_paths` in `{}` is not a TOML array",
                config_path.display()
            ));
        }
        None => default_allowed_paths(),
    };
    if !allowed_list.contains(&added_entry) {
        allowed_list.push(added_entry.clone());
    }
    safety_table.insert(
        "allowed_paths".to_string(),
        toml::Value::Array(
            allowed_list
                .iter()
                .cloned()
                .map(toml::Value::String)
                .collect(),
        ),
    );

    let existing_denied: Vec<String> = match safety_table.get("denied_paths") {
        Some(toml::Value::Array(items)) => items
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect(),
        Some(_) => {
            return Err(format!(
                "`[safety].denied_paths` in `{}` is not a TOML array",
                config_path.display()
            ));
        }
        None => Vec::new(),
    };
    let merged_denied = union_with_default_denied_paths(existing_denied);
    safety_table.insert(
        "denied_paths".to_string(),
        toml::Value::Array(
            merged_denied
                .iter()
                .cloned()
                .map(toml::Value::String)
                .collect(),
        ),
    );

    let rendered = toml::to_string_pretty(&toml::Value::Table(root_table))
        .map_err(|e| format!("failed serializing updated config TOML: {e}"))?;

    if !config_pre_image.existed_before {
        Config::validate_generated_toml(&rendered)
            .map_err(|e| format!("generated config failed validation: {e:#}"))?;
    } else {
        let parsed_cfg: Config = toml::from_str(&rendered)
            .map_err(|e| format!("updated config failed schema check: {e}"))?;
        parsed_cfg
            .validate()
            .map_err(|e| format!("updated config failed validation: {e:#}"))?;
    }

    let target_mode = config_pre_image.unix_mode.unwrap_or(0o600) & 0o777;
    write_config_atomically_with_dir_sync(&config_path, rendered.as_bytes(), target_mode)
        .map_err(|e| format!("failed atomic write to `{}`: {e}", config_path.display()))?;

    config_pre_image.seal_after().map_err(|e| {
        format!(
            "failed sealing post-write SHA-256 of `{}`: {e}",
            config_path.display()
        )
    })?;

    let is_checkout_local = config_path.file_name() == Some(std::ffi::OsStr::new("selfware.toml"));
    let trust_file_path = opts
        .trust_file_override
        .clone()
        .or_else(|| {
            opts.home_override
                .as_ref()
                .map(|h| h.join(".selfware").join("trusted_repos"))
        })
        .or_else(crate::config::trust::trusted_repos_file);

    let mut trust_pre_image: Option<FileBytesPreImage> = None;
    let mut trust_updated = false;
    let trust_notice = if is_checkout_local {
        if opts.trust_confirmed {
            let tf = trust_file_path.ok_or_else(|| {
                "cannot resolve trusted_repos path to record updated checkout trust".to_string()
            })?;
            if let Some(parent) = tf.parent().filter(|p| !p.as_os_str().is_empty()) {
                ensure_non_symlink_dir_chain(parent).map_err(|e| {
                    format!(
                        "failed preparing trust directory `{}`: {e}",
                        parent.display()
                    )
                })?;
            }
            let mut tf_pre = FileBytesPreImage::capture_before(&tf)
                .map_err(|e| format!("failed capturing trust pre-image `{}`: {e}", tf.display()))?;
            add_trusted_config_to(&tf, &config_path).map_err(|e| {
                format!("failed updating trust for `{}`: {e}", config_path.display())
            })?;
            tf_pre
                .seal_after()
                .map_err(|e| format!("failed sealing trust post-image `{}`: {e}", tf.display()))?;
            trust_pre_image = Some(tf_pre);
            trust_updated = true;
            Some(format!(
                "Updated `{}` digest and recorded explicit trust in `{}`.",
                config_path.display(),
                tf.display()
            ))
        } else {
            let trust_state = match trust_file_path.as_deref() {
                Some(tf) => inspect_config_trust_in(tf, &config_path),
                None => TrustState::Untrusted,
            };
            Some(format!(
                "Modified checkout-local `{}` (trust state: {:?}). Run `selfware trust {}` or confirm trust so future loads keep `safety.allowed_paths` active.",
                config_path.display(),
                trust_state,
                config_path.display()
            ))
        }
    } else {
        None
    };

    let mut updated_safety = current_safety.clone();
    if !updated_safety.allowed_paths.contains(&added_entry) {
        updated_safety.allowed_paths.push(added_entry.clone());
    }
    updated_safety.denied_paths =
        union_with_default_denied_paths(updated_safety.denied_paths.clone());

    Ok(PersistAllowedPathOutcome {
        config_path,
        added_entry,
        updated_safety,
        config_pre_image,
        trust_pre_image,
        is_checkout_local,
        trust_updated,
        trust_notice,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_safety() -> SafetyConfig {
        SafetyConfig::default()
    }

    #[test]
    fn hard_deny_rejects_all_credential_private_system_and_windows_paths() {
        let safety = test_safety();
        let hard_deny_samples = [
            ".git/config",
            ".git/hooks/pre-commit",
            ".selfware/KILLSWITCH",
            ".selfware/skills/evil.md",
            ".ssh/id_rsa",
            "~/.ssh/id_ed25519",
            "~/.aws/credentials",
            "~/.gnupg/secring.gpg",
            "~/.kube/config",
            "~/.docker/config.json",
            "~/.azure/accessTokens.json",
            "~/.netrc",
            "~/.npmrc",
            "~/.pypirc",
            ".env",
            ".env.production",
            "prod.env",
            "secrets/api.key",
            "~/.config/gcloud/credentials.db",
            "~/Library/Keychains/login.keychain-db",
            r"C:\Windows\System32\drivers\etc\hosts",
            r"C:\Program Files\App\config.ini",
            r"%APPDATA%\Evil\token.json",
            r"%LOCALAPPDATA%\Evil\secret.txt",
            "~/.claude/settings.json",
            "~/.codex/auth.json",
            "~/.agents/memory.json",
            "~/.qwen/config.json",
            "~/.superpowers/state.json",
            "/etc/passwd",
            "/proc/self/environ",
            "/sys/kernel/debug",
            "../outside/file.rs",
        ];

        for sample in hard_deny_samples {
            let res = classify_remediable_block(
                Path::new(sample),
                JitBlockErrorKind::PathNotAllowed,
                &safety,
                false,
            );
            assert!(
                res.is_hard_deny(),
                "expected NonRemediableHardDeny for `{sample}`, got {res:?}"
            );
        }
    }

    #[test]
    fn hard_deny_rejects_custom_denied_paths_and_active_taint() {
        let mut safety = test_safety();
        safety.denied_paths.push("**/private_vault/**".to_string());

        let dir = tempfile::tempdir().unwrap();
        let clean_file = dir.path().join("src/lib.rs");
        std::fs::create_dir_all(clean_file.parent().unwrap()).unwrap();
        std::fs::write(&clean_file, "pub fn ok() {}\n").unwrap();

        let taint_res = classify_remediable_block(
            &clean_file,
            JitBlockErrorKind::PathOutsideWorkspace,
            &safety,
            true,
        );
        assert!(taint_res.is_hard_deny());

        let custom_denied = dir.path().join("private_vault/keys.txt");
        let denied_res = classify_remediable_block(
            &custom_denied,
            JitBlockErrorKind::PathNotAllowed,
            &safety,
            false,
        );
        assert!(denied_res.is_hard_deny());
    }

    #[cfg(unix)]
    #[test]
    fn hard_deny_rejects_symlink_eloop_non_regular_and_hardlinks() {
        use std::os::unix::fs::symlink;

        let safety = test_safety();
        let dir = tempfile::tempdir().unwrap();
        let real_file = dir.path().join("real.rs");
        std::fs::write(&real_file, "fn main() {}\n").unwrap();

        // 1. Symlink file -> NonRemediableHardDeny
        let sym_file = dir.path().join("link.rs");
        symlink(&real_file, &sym_file).unwrap();
        assert!(classify_remediable_block(
            &sym_file,
            JitBlockErrorKind::PathOutsideWorkspace,
            &safety,
            false
        )
        .is_hard_deny());

        // 2. Symlink directory ancestor -> NonRemediableHardDeny
        let target_dir = dir.path().join("target_dir");
        std::fs::create_dir_all(&target_dir).unwrap();
        let sym_dir = dir.path().join("sym_dir");
        symlink(&target_dir, &sym_dir).unwrap();
        assert!(classify_remediable_block(
            &sym_dir.join("new.rs"),
            JitBlockErrorKind::PathNotAllowed,
            &safety,
            false
        )
        .is_hard_deny());

        // 3. Symlink escape inside working_dir -> NonRemediableHardDeny
        let ws = dir.path().join("ws");
        std::fs::create_dir_all(&ws).unwrap();
        let outside = dir.path().join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        let escape_link = ws.join("escape");
        symlink(&outside, &escape_link).unwrap();
        assert!(classify_remediable_block_with_context(
            &escape_link.join("file.rs"),
            Some(&ws),
            JitBlockErrorKind::PathNotAllowed,
            &safety,
            &[],
            false
        )
        .is_hard_deny());

        // 4. Hardlink (nlink == 2) -> NonRemediableHardDeny
        let hard_a = dir.path().join("hard_a.rs");
        let hard_b = dir.path().join("hard_b.rs");
        std::fs::write(&hard_a, "fn a() {}\n").unwrap();
        std::fs::hard_link(&hard_a, &hard_b).unwrap();
        assert!(classify_remediable_block(
            &hard_a,
            JitBlockErrorKind::PathNotAllowed,
            &safety,
            false
        )
        .is_hard_deny());

        // 5. FIFO (non-regular) -> NonRemediableHardDeny
        let fifo_path = dir.path().join("pipe.fifo");
        let c_fifo = std::ffi::CString::new(fifo_path.to_string_lossy().as_bytes()).unwrap();
        let rc = unsafe { libc::mkfifo(c_fifo.as_ptr(), 0o600) };
        assert_eq!(rc, 0);
        assert!(classify_remediable_block(
            &fifo_path,
            JitBlockErrorKind::PathNotAllowed,
            &safety,
            false
        )
        .is_hard_deny());
    }

    #[test]
    fn remediable_classification_succeeds_for_clean_external_project_file() {
        let safety = test_safety();
        let dir = tempfile::tempdir().unwrap();
        let ext_file = dir.path().join("other_repo/src/lib.rs");
        std::fs::create_dir_all(ext_file.parent().unwrap()).unwrap();
        std::fs::write(&ext_file, "pub fn hello() {}\n").unwrap();

        let res =
            classify_remediable_block(&ext_file, JitBlockErrorKind::PathNotAllowed, &safety, false);
        match res {
            JitBlockClassification::Remediable {
                resolved_path,
                suggested_dir,
                kind,
            } => {
                assert_eq!(kind, JitBlockErrorKind::PathNotAllowed);
                assert_eq!(resolved_path, normalize_path(&ext_file));
                assert_eq!(suggested_dir, normalize_path(ext_file.parent().unwrap()));
            }
            other => panic!("expected Remediable, got {other:?}"),
        }
    }

    #[test]
    fn rejects_overly_broad_wildcards_for_allowed_paths() {
        let safety = test_safety();
        for bad in ["*", "**", "/", "/*", "/**", "~", "~/**", "$HOME", "${HOME}"] {
            assert!(
                validate_allowed_dir_candidate(Path::new(bad), &safety).is_err(),
                "expected `{bad}` to be rejected"
            );
        }
        if let Some(home) = dirs::home_dir() {
            assert!(validate_allowed_dir_candidate(&home, &safety).is_err());
        }
    }

    #[test]
    fn single_file_once_guard_and_scope_revert_immediately() {
        let dir = tempfile::tempdir().unwrap();
        let ext_file = dir.path().join("ext_proj/main.rs");
        std::fs::create_dir_all(ext_file.parent().unwrap()).unwrap();
        std::fs::write(&ext_file, "fn main() {}\n").unwrap();

        let mut safety = SafetyConfig {
            allowed_paths: vec!["./**".to_string()],
            ..Default::default()
        };
        let original = safety.clone();

        {
            let scope = SingleFileOnceScope::enter(&mut safety, &ext_file, None, false).unwrap();
            assert_eq!(scope.canonical_file(), normalize_path(&ext_file));
            assert_eq!(scope.active_safety().allowed_paths.len(), 2);
            // Must NOT add a directory wildcard
            assert!(!scope
                .active_safety()
                .allowed_paths
                .iter()
                .any(|p| p.ends_with("ext_proj/**")));
        }
        assert_eq!(safety.allowed_paths, original.allowed_paths);

        // Hard-deny target is refused by SingleFileOnceGuard
        let env_file = dir.path().join("ext_proj/.env");
        std::fs::write(&env_file, "SECRET=1\n").unwrap();
        assert!(SingleFileOnceGuard::prepare(&safety, &env_file, None, false).is_err());
    }

    #[test]
    fn persist_allowed_path_atomically_captures_preimages_unions_denied_and_updates_trust() {
        let dir = tempfile::tempdir().unwrap();
        let workdir = dir.path().join("repo");
        let ext_dir = dir.path().join("sibling_repo");
        let home = dir.path().join("home");
        std::fs::create_dir_all(&workdir).unwrap();
        std::fs::create_dir_all(&ext_dir).unwrap();
        std::fs::create_dir_all(&home).unwrap();

        let local_toml = workdir.join("selfware.toml");
        std::fs::write(
            &local_toml,
            "model = \"local-model\"\n\n[safety]\nallowed_paths = [\"./**\"]\ndenied_paths = [\"**/custom_secret/**\"]\n",
        )
        .unwrap();

        let trust_file = home.join(".selfware/trusted_repos");
        let opts = PersistAllowedPathOptions {
            workdir: workdir.clone(),
            allowed_dir: ext_dir.clone(),
            config_path_override: None,
            home_override: Some(home.clone()),
            trust_file_override: Some(trust_file.clone()),
            preference: ConfigTargetPreference::ProjectLocal,
            trust_confirmed: true,
        };

        let outcome = persist_allowed_path_atomically(&opts, &SafetyConfig::default()).unwrap();
        assert_eq!(outcome.config_path, local_toml);
        assert!(outcome.is_checkout_local);
        assert!(outcome.trust_updated);
        assert!(outcome.config_pre_image.after_sha256.is_some());
        assert!(outcome
            .trust_pre_image
            .as_ref()
            .and_then(|t| t.after_sha256.as_ref())
            .is_some());

        // Verify default_denied_paths() were unioned alongside custom_secret
        assert!(outcome
            .updated_safety
            .denied_paths
            .contains(&"**/.env".to_string()));
        assert!(outcome
            .updated_safety
            .allowed_paths
            .contains(&outcome.added_entry));

        let on_disk = std::fs::read_to_string(&local_toml).unwrap();
        assert!(on_disk.contains("**/.env"));
        assert!(on_disk.contains("**/custom_secret/**"));
        assert_eq!(
            inspect_config_trust_in(&trust_file, &local_toml),
            TrustState::Trusted
        );

        // Undo via captured pre-images restores both trust_file and selfware.toml cleanly
        outcome
            .trust_pre_image
            .as_ref()
            .unwrap()
            .restore_guarded()
            .unwrap();
        outcome.config_pre_image.restore_guarded().unwrap();
        assert!(!trust_file.exists());
        assert!(std::fs::read_to_string(&local_toml)
            .unwrap()
            .contains("allowed_paths = [\"./**\"]"));
    }

    #[tokio::test]
    async fn pending_approval_broker_resolves_and_times_out_fail_closed() {
        let broker = Arc::new(PendingApprovalBroker::new());
        assert!(!broker.has_web_operator());
        broker.set_web_operator_connected(true);
        assert!(broker.has_web_operator());

        let req = PendingApprovalRequest {
            id: "req-1".to_string(),
            kind: PendingApprovalKind::JitEditAccess,
            tool_name: "file_edit".to_string(),
            target_path: PathBuf::from("/tmp/other/src/lib.rs"),
            current_workdir: PathBuf::from("/tmp/ws"),
            suggested_workdir: Some(PathBuf::from("/tmp/other")),
            suggested_allowed_dir: Some(PathBuf::from("/tmp/other/src")),
            reason: "Path outside workspace".to_string(),
            options: vec!["allow_once".to_string(), "deny".to_string()],
            created_at: Utc::now(),
            canonical_args_sha256: None,
            workspace_state_sha256: None,
            target_snapshots: Vec::new(),
        };

        let broker_clone = Arc::clone(&broker);
        let waiter = tokio::spawn(async move {
            broker_clone
                .request_and_wait(req, Some(Duration::from_secs(2)))
                .await
        });

        tokio::task::yield_now().await;
        assert_eq!(broker.list_pending().len(), 1);
        broker
            .resolve("req-1", PendingApprovalDecision::AllowOnce)
            .unwrap();

        let decision = waiter.await.unwrap();
        assert_eq!(decision, PendingApprovalDecision::AllowOnce);
        assert!(broker.is_empty());

        // Timeout fails closed to Deny and cleans up entry
        let timeout_req = PendingApprovalRequest {
            id: "req-timeout".to_string(),
            kind: PendingApprovalKind::WorkdirMismatch,
            tool_name: "file_read".to_string(),
            target_path: PathBuf::from("/tmp/other/Cargo.toml"),
            current_workdir: PathBuf::from("/tmp/ws"),
            suggested_workdir: Some(PathBuf::from("/tmp/other")),
            suggested_allowed_dir: None,
            reason: "Workdir mismatch".to_string(),
            options: vec![],
            created_at: Utc::now(),
            canonical_args_sha256: None,
            workspace_state_sha256: None,
            target_snapshots: Vec::new(),
        };
        let timeout_dec = broker
            .request_and_wait(timeout_req, Some(Duration::from_millis(20)))
            .await;
        assert_eq!(timeout_dec, PendingApprovalDecision::Deny);
        assert!(broker.is_empty());
    }

    #[test]
    fn percent_decoding_four_rounds_blocks_encoded_denied_and_dot_segments() {
        let mut safety = test_safety();
        safety.denied_paths.push("**/private_vault/**".to_string());

        // 1-round encoded custom denied_paths segment
        assert!(classify_remediable_block(
            Path::new("/outside/%70rivate_vault/keys.txt"),
            JitBlockErrorKind::PathNotAllowed,
            &safety,
            false,
        )
        .is_hard_deny());

        // 4-round encoded `.env` and `.git/hooks/pre-commit`
        assert!(classify_remediable_block(
            Path::new("/outside/%2525252eenv"),
            JitBlockErrorKind::PathNotAllowed,
            &safety,
            false,
        )
        .is_hard_deny());
        assert!(classify_remediable_block(
            Path::new("/outside/%2525252egit/hooks/pre-commit"),
            JitBlockErrorKind::PathNotAllowed,
            &safety,
            false,
        )
        .is_hard_deny());

        // `validate_allowed_dir_candidate` must reject regular non-directory files
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("not_a_dir.rs");
        std::fs::write(&file, "fn x() {}\n").unwrap();
        let err = validate_allowed_dir_candidate(&file, &safety).unwrap_err();
        assert!(err.contains("directory"), "{err}");
    }

    #[tokio::test]
    async fn single_file_once_shared_guard_reverts_on_future_cancellation_drop() {
        let dir = tempfile::tempdir().unwrap();
        let outside = dir.path().join("ext/file.rs");
        std::fs::create_dir_all(outside.parent().unwrap()).unwrap();
        std::fs::write(&outside, "fn ext() {}\n").unwrap();

        let base_safety = test_safety();
        let orig_allowed = base_safety.allowed_paths.clone();
        let shared = Arc::new(RwLock::new(base_safety));

        let shared_task = Arc::clone(&shared);
        let outside_task = outside.clone();
        let handle = tokio::spawn(async move {
            let _guard =
                SingleFileOnceSharedGuard::enter(shared_task, &outside_task, None, false).unwrap();
            tokio::time::sleep(Duration::from_secs(60)).await;
        });

        tokio::time::sleep(Duration::from_millis(20)).await;
        assert_ne!(
            shared.read().unwrap().allowed_paths,
            orig_allowed,
            "grant should be active before task abort"
        );
        handle.abort();
        let _ = handle.await;

        assert_eq!(
            shared.read().unwrap().allowed_paths,
            orig_allowed,
            "cancelling async task must revert SingleFileOnceSharedGuard on drop"
        );
    }
}
