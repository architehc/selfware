//! Encrypted Virtual Workspace Filesystem & Pure-Rust Lightweight SCM.
//!
//! Stores isolated named workspaces inside `<vault_root>/workspaces/` using the same
//! `SWMV` v1 AES-256-GCM authenticated encryption, per-write random 96-bit nonces,
//! domain-separated AAD tags, `O_NOFOLLOW` regular-file reads, and crash-atomic writes
//! provided by [`EncryptedVault`] — with zero `git2` or desktop/server dependencies and
//! `0 B` cloud egress.
//!
//! # On-Disk Layout
//! - `<vault_root>/workspaces/index.enc`: encrypted global workspace registry
//!   (AAD `selfware-mobile:v1:ws-registry`).
//! - `<vault_root>/workspaces/<ws_id>/meta.enc`: encrypted workspace metadata, branches,
//!   active branch, linked Micro-App IDs, and working tree index
//!   (AAD `selfware-mobile:v1:ws:<ws_id>:meta`).
//! - `<vault_root>/workspaces/<ws_id>/blobs/<sha256>.enc`: immutable content-addressed
//!   encrypted file or Micro-App checkpoint blobs
//!   (AAD `selfware-mobile:v1:ws:<ws_id>:blob:<sha256>`).
//! - `<vault_root>/workspaces/<ws_id>/commits/<cid>.enc`: immutable encrypted commit
//!   objects (AAD `selfware-mobile:v1:ws:<ws_id>:commit:<cid>`).

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use zeroize::Zeroizing;

use crate::ed25519_mesh::ct_eq;
use crate::medical_templates::is_ephemeral_only_app_id;
use crate::micro_app::validate_app_id;
use crate::pq_identity::{verify_pq_signature, PqIdentityMaterial, ML_DSA_65_VK_BYTES};
use crate::vault::{
    atomic_write_file_confined, confined_path_exists, ensure_private_dir_confined,
    read_dir_confined, read_regular_file_confined, sync_dir_path_nofollow,
    verify_confined_path_no_symlinks, EncryptedVault, MicroAppDataStore, StoredBundleEnvelope,
    VaultError, BUNDLE_ENVELOPE_SCHEMA_VERSION, DATA_STORE_SCHEMA_VERSION,
};

/// Domain-separated FIPS 204 `ML-DSA-65` signing context for workspace commits.
pub const WORKSPACE_COMMIT_SIGNING_CONTEXT: &str = "selfware-ws-commit-v1";

const MAX_SCM_CAS_RETRIES: usize = 8;
const ROLLBACK_WAL_FILENAME: &str = "_rollback_wal.enc";
const ROLLBACK_WAL_AAD_KIND: &str = "scm_rollback_wal_v1";
const ROLLBACK_WAL_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ScmRollbackWalAppEntry {
    app_id: String,
    existed_before: bool,
    raw_bundle_cipher: Option<Vec<u8>>,
    raw_bundle_sha256: Option<String>,
    raw_data_cipher: Option<Vec<u8>>,
    raw_data_sha256: Option<String>,
    existing_snapshot_names: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ScmRollbackUndoWal {
    schema_version: u32,
    workspace_id: String,
    target_commit_id: String,
    pre_meta_cipher: Vec<u8>,
    pre_meta_sha256: String,
    apps: Vec<ScmRollbackWalAppEntry>,
    created_at_unix: u64,
}

thread_local! {
    static HELD_SCM_LOCK_PATHS: RefCell<HashSet<PathBuf>> = RefCell::new(HashSet::new());
}

fn scm_process_lock_table() -> &'static Mutex<HashMap<PathBuf, Arc<Mutex<()>>>> {
    static TABLE: OnceLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

struct ScmStoreLockGuard {
    key_path: PathBuf,
    is_outermost: bool,
    file: Option<File>,
    _mem_guard: Option<MutexGuard<'static, ()>>,
}

impl Drop for ScmStoreLockGuard {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(ref f) = self.file {
            use std::os::fd::AsRawFd;
            // SAFETY: `f` is a live open lockfile descriptor exclusively locked by this guard.
            unsafe {
                let _ = libc::flock(f.as_raw_fd(), libc::LOCK_UN);
            }
        }
        self.file = None;
        self._mem_guard = None;
        if self.is_outermost {
            HELD_SCM_LOCK_PATHS.with(|held| {
                held.borrow_mut().remove(&self.key_path);
            });
        }
    }
}

fn acquire_scm_store_flock_exclusive(
    vault_root: &Path,
    lock_parent_dir: &Path,
    lock_filename: &str,
) -> Result<ScmStoreLockGuard, WorkspaceScmError> {
    ensure_private_dir_confined(vault_root, lock_parent_dir)?;
    let raw_lock_path = lock_parent_dir.join(lock_filename);
    verify_confined_path_no_symlinks(vault_root, &raw_lock_path, true)?;
    let key_path = std::fs::canonicalize(lock_parent_dir)
        .unwrap_or_else(|_| lock_parent_dir.to_path_buf())
        .join(lock_filename);

    let already_held = HELD_SCM_LOCK_PATHS.with(|held| held.borrow().contains(&key_path));
    if already_held {
        return Ok(ScmStoreLockGuard {
            key_path,
            is_outermost: false,
            file: None,
            _mem_guard: None,
        });
    }

    let arc_mu = {
        let mut map = scm_process_lock_table()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        Arc::clone(
            map.entry(key_path.clone())
                .or_insert_with(|| Arc::new(Mutex::new(()))),
        )
    };
    let raw_mem_guard = arc_mu.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: `arc_mu` is retained in the `'static` `scm_process_lock_table` map and never dropped,
    // and `_mem_guard` is dropped inside `ScmStoreLockGuard::drop`.
    let static_mem_guard: MutexGuard<'static, ()> = unsafe {
        std::mem::transmute::<MutexGuard<'_, ()>, MutexGuard<'static, ()>>(raw_mem_guard)
    };

    let mut opts = OpenOptions::new();
    opts.read(true).write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600)
            .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW);
    }
    let file = opts.open(&raw_lock_path).map_err(|e| VaultError::Io {
        path: raw_lock_path.display().to_string(),
        reason: format!("failed opening SCM advisory lockfile: {e}"),
    })?;

    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        let rc = loop {
            // SAFETY: `file` owns a live open descriptor.
            let r = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
            if r == 0 {
                break 0;
            }
            let err = std::io::Error::last_os_error();
            if err.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(VaultError::Io {
                path: raw_lock_path.display().to_string(),
                reason: format!("flock(LOCK_EX) failed on SCM advisory lockfile: {err}"),
            }
            .into());
        };
        let _ = rc;
    }

    HELD_SCM_LOCK_PATHS.with(|held| {
        held.borrow_mut().insert(key_path.clone());
    });

    Ok(ScmStoreLockGuard {
        key_path,
        is_outermost: true,
        file: Some(file),
        _mem_guard: Some(static_mem_guard),
    })
}

#[derive(Debug, Clone)]
struct ScmCasToken {
    expected_revision: u64,
    expected_raw_sha256: Option<[u8; 32]>,
}

/// Schema version for persisted workspace registry, metadata, and commit objects.
pub const WORKSPACE_SCHEMA_VERSION: u32 = 1;

/// Default initial branch name created for every new workspace.
pub const DEFAULT_BRANCH_NAME: &str = "main";

/// Maximum permitted length of a `workspace_id` (`^[a-z0-9][a-z0-9_-]{0,47}$`).
pub const MAX_WORKSPACE_ID_LEN: usize = 48;

/// Maximum permitted length of a branch name (`1..=64`).
pub const MAX_BRANCH_NAME_LEN: usize = 64;

/// Maximum permitted normalized relative path length in bytes.
pub const MAX_VIRTUAL_PATH_LEN: usize = 512;

/// Maximum permitted directory nesting depth for a virtual path.
pub const MAX_VIRTUAL_PATH_DEPTH: usize = 16;

/// Maximum plaintext byte size for a single virtual workspace file (8 MiB).
pub const MAX_WORKSPACE_FILE_BYTES: usize = 8 * 1024 * 1024;

/// Maximum number of files permitted in a single workspace working tree or commit tree.
pub const MAX_FILES_PER_WORKSPACE: usize = 2_048;

/// Maximum commit history walk depth to guard against cyclic tampering.
const MAX_LOG_DEPTH: usize = 4_096;

/// Maximum length in characters for commit messages and workspace descriptions.
const MAX_TEXT_FIELD_CHARS: usize = 512;

/// Boxed diagnostic details for [`WorkspaceScmError::PatchContextMismatch`] to keep
/// `Result<_, WorkspaceScmError>` small on the happy path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatchContextMismatchDetails {
    /// Target workspace identifier.
    pub workspace_id: String,
    /// Normalized file path.
    pub path: String,
    /// Requested 1-based inclusive start line.
    pub start_line: usize,
    /// Requested 1-based inclusive end line.
    pub end_line: usize,
    /// Expected hex prefix supplied by caller.
    pub expected_hash: String,
    /// Actual SHA-256 hex prefix of the current context window.
    pub actual_hash: String,
    /// Fresh snippet at the requested line range so caller can re-read cleanly.
    pub current_snippet: String,
}

/// Typed errors returned by [`WorkspaceScm`].
#[derive(Debug, Error)]
pub enum WorkspaceScmError {
    /// Workspace identifier failed `^[a-z0-9][a-z0-9_-]{0,47}$` validation.
    #[error("invalid workspace_id '{workspace_id}': must match ^[a-z0-9][a-z0-9_-]{{0,47}}$")]
    InvalidWorkspaceId {
        /// Rejected workspace identifier.
        workspace_id: String,
    },
    /// Virtual relative path failed normalization or traversal checks.
    #[error("invalid workspace path '{path}': {reason}")]
    InvalidPath {
        /// Rejected virtual path.
        path: String,
        /// Reason the path was rejected.
        reason: String,
    },
    /// Branch name failed validation.
    #[error("invalid branch name '{branch}': {reason}")]
    InvalidBranchName {
        /// Rejected branch name.
        branch: String,
        /// Validation failure detail.
        reason: String,
    },
    /// Commit message or workspace description was empty or unsafe.
    #[error("invalid field '{field}': {reason}")]
    InvalidInput {
        /// Input field name.
        field: String,
        /// Failure detail.
        reason: String,
    },
    /// File exceeded [`MAX_WORKSPACE_FILE_BYTES`] or workspace exceeded [`MAX_FILES_PER_WORKSPACE`].
    #[error("workspace capacity exceeded: {reason}")]
    CapacityExceeded {
        /// Capacity limit detail.
        reason: String,
    },
    /// Requested workspace already exists.
    #[error("workspace '{workspace_id}' already exists")]
    WorkspaceAlreadyExists {
        /// Conflicting workspace identifier.
        workspace_id: String,
    },
    /// Requested workspace does not exist.
    #[error("workspace '{workspace_id}' not found")]
    WorkspaceNotFound {
        /// Missing workspace identifier.
        workspace_id: String,
    },
    /// Requested virtual file does not exist in the workspace working tree.
    #[error("file '{path}' not found in workspace '{workspace_id}'")]
    FileNotFound {
        /// Target workspace identifier.
        workspace_id: String,
        /// Normalized missing path.
        path: String,
    },
    /// Requested branch already exists in the workspace.
    #[error("branch '{branch}' already exists in workspace '{workspace_id}'")]
    BranchAlreadyExists {
        /// Target workspace identifier.
        workspace_id: String,
        /// Conflicting branch name.
        branch: String,
    },
    /// Requested branch does not exist in the workspace.
    #[error("branch '{branch}' not found in workspace '{workspace_id}'")]
    BranchNotFound {
        /// Target workspace identifier.
        workspace_id: String,
        /// Missing branch name.
        branch: String,
    },
    /// Rollback target commit or branch could not be resolved or was ambiguous.
    #[error("rollback target '{target}' in workspace '{workspace_id}' invalid: {reason}")]
    InvalidRollbackTarget {
        /// Target workspace identifier.
        workspace_id: String,
        /// Requested target string.
        target: String,
        /// Resolution failure detail.
        reason: String,
    },
    /// Branch switch blocked because the working tree has uncommitted modifications.
    #[error("workspace '{workspace_id}' has uncommitted changes on branch '{branch}'; commit or rollback before switching branches")]
    DirtyWorkingTree {
        /// Target workspace identifier.
        workspace_id: String,
        /// Current active branch.
        branch: String,
    },
    /// UTF-8 decoding failed when reading a file as text.
    #[error("file '{path}' in workspace '{workspace_id}' is not valid UTF-8")]
    NonUtf8Content {
        /// Target workspace identifier.
        workspace_id: String,
        /// Normalized file path.
        path: String,
    },
    /// Surgical `patch_lines` aborted because the target line range or file hash changed.
    #[error("patch_lines context mismatch on '{}' lines {}..={} in workspace '{}': expected {}, actual {}", .0.path, .0.start_line, .0.end_line, .0.workspace_id, .0.expected_hash, .0.actual_hash)]
    PatchContextMismatch(Box<PatchContextMismatchDetails>),
    /// Surgical `patch_lines` requested line indices outside the current file bounds.
    #[error("patch_lines line range {start_line}..={end_line} out of bounds for '{path}' ({total_lines} lines) in workspace '{workspace_id}'")]
    LineRangeOutOfBounds {
        /// Target workspace identifier.
        workspace_id: String,
        /// Normalized file path.
        path: String,
        /// Requested 1-based start line.
        start_line: usize,
        /// Requested 1-based end line.
        end_line: usize,
        /// Current line count in file.
        total_lines: usize,
    },
    /// Post-quantum commit attestation signing or chain verification failed.
    #[error("workspace PQ attestation error in '{workspace_id}': {reason}")]
    PqAttestationFailed {
        /// Target workspace identifier.
        workspace_id: String,
        /// Human-readable diagnostic.
        reason: String,
    },
    /// Compare-and-swap persistence conflict detected when concurrent writers modified metadata.
    #[error("workspace CAS conflict on '{artifact}': {reason}")]
    CasConflict {
        /// Conflicting metadata artifact label.
        artifact: String,
        /// Diagnostic detail.
        reason: String,
    },
    /// Mid-rollback checkpoint restore failed AND one or more compensation steps also failed.
    #[error(
        "workspace rollback failed ({primary}); compensation errors ({}): {}",
        compensation_errors.len(),
        compensation_errors.join("; ")
    )]
    RollbackCompensationFailed {
        /// Primary checkpoint restoration failure that triggered rollback compensation.
        primary: String,
        /// Diagnostic messages for every compensation step that failed.
        compensation_errors: Vec<String>,
    },
    /// Mutations are blocked until an incomplete `_rollback_wal.enc` undo journal completes recovery.
    #[error("workspace mutation blocked while rollback recovery is pending: {detail}")]
    RollbackRecoveryPending {
        /// Human-readable pending recovery detail.
        detail: String,
    },
    /// Underlying [`EncryptedVault`] I/O, key-zeroization, or AEAD tamper failure.
    #[error("vault error: {0}")]
    Vault(#[from] VaultError),
    /// JSON codec error.
    #[error("workspace JSON codec error: {0}")]
    Json(#[from] serde_json::Error),
}

/// Actionable next step offered by [`WorkspaceRecoveryGuidance`] (`P1-5`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryAction {
    /// Retry completing pending rollback recovery (`sw_mobile_recover_pending_rollbacks_json`).
    Retry,
    /// Resume normal editing and action dispatches using the current `op_generation`.
    Resume,
    /// Restore the workspace to its previous verified checkpoint.
    RestorePrevious,
    /// Open recovery / vault diagnostics to inspect the failure detail and pending journals.
    InspectDiagnostics,
    /// Perform an explicit, user-confirmed reset after inspecting diagnostics.
    ResetAfterConfirmation,
}

/// Structured, plain-language recovery guidance attached to workspace rollback recovery
/// JSON responses (`P1-5`), preserving 100% backward compatibility with all existing keys.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceRecoveryGuidance {
    /// Plain-language explanation of what happened and whether protected state changed.
    pub summary: String,
    /// Honest flag: `false` when protected state was untouched or on an idempotent no-op;
    /// `true` ONLY when this call committed a rollback restoration to disk.
    pub protected_state_changed: bool,
    /// Actionable next steps tailored honestly to the resulting recovery state.
    pub available_actions: Vec<RecoveryAction>,
    /// `true` when invoked again after recovery had already converged (zero extra side effects).
    pub idempotent_noop: bool,
    /// Always `true` — workspace rollback recovery never wipes unsaved editor drafts.
    pub drafts_preserved: bool,
    /// Monotonic runtime operation generation (advances cleanly even on failed recovery).
    pub op_generation: u64,
}

impl WorkspaceRecoveryGuidance {
    /// Build honest, structured recovery guidance from a workspace rollback recovery outcome.
    pub fn from_recovery_outcome(
        ok: bool,
        recovered_workspaces: usize,
        recovery_pending: bool,
        idempotent_noop: bool,
        op_generation: u64,
        error_detail: Option<&str>,
    ) -> Self {
        if idempotent_noop && ok && !recovery_pending {
            return Self {
                summary: "Workspace state is already healthy and converged; no pending rollback journals were found and no changes were made. Unsaved editor drafts remain preserved.".to_string(),
                protected_state_changed: false,
                available_actions: Vec::new(),
                idempotent_noop: true,
                drafts_preserved: true,
                op_generation,
            };
        }

        if ok && !recovery_pending {
            let protected_state_changed = recovered_workspaces > 0;
            let summary = if protected_state_changed {
                format!(
                    "Recovered {recovered_workspaces} pending workspace rollback journal(s) and restored prior protected state cleanly. Unsaved editor drafts were preserved; you may resume normal work."
                )
            } else {
                "Verified no incomplete rollback journals remain and cleared the recovery guard. Protected state was untouched and unsaved editor drafts were preserved; you may resume normal work.".to_string()
            };
            return Self {
                summary,
                protected_state_changed,
                available_actions: vec![RecoveryAction::Resume],
                idempotent_noop: false,
                drafts_preserved: true,
                op_generation,
            };
        }

        let protected_state_changed = recovered_workspaces > 0;
        let detail = error_detail
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("one or more pending rollback journals could not finish verification");
        let summary = if protected_state_changed {
            format!(
                "Recovered {recovered_workspaces} workspace journal(s), but additional rollback recovery remains pending ({detail}). Mutations stay paused while unsaved editor drafts are preserved; retry recovery, restore a previous checkpoint, inspect diagnostics, or reset after confirmation."
            )
        } else {
            format!(
                "Rollback recovery did not complete ({detail}). Protected workspace state remains fenced against mutations and unsaved editor drafts are preserved; retry recovery, restore a previous checkpoint, inspect diagnostics, or reset after confirmation."
            )
        };
        Self {
            summary,
            protected_state_changed,
            available_actions: vec![
                RecoveryAction::Retry,
                RecoveryAction::RestorePrevious,
                RecoveryAction::InspectDiagnostics,
                RecoveryAction::ResetAfterConfirmation,
            ],
            idempotent_noop: false,
            drafts_preserved: true,
            op_generation,
        }
    }

    /// Build guidance when a mutating operation is rejected because rollback recovery is pending.
    pub fn for_pending_block(op_generation: u64) -> Self {
        Self {
            summary: "Workspace mutations are temporarily paused while an incomplete rollback journal awaits recovery. Protected state was not changed by this request and unsaved editor drafts remain preserved; retry recovery, restore a previous checkpoint, inspect diagnostics, or reset after confirmation.".to_string(),
            protected_state_changed: false,
            available_actions: vec![
                RecoveryAction::Retry,
                RecoveryAction::RestorePrevious,
                RecoveryAction::InspectDiagnostics,
                RecoveryAction::ResetAfterConfirmation,
            ],
            idempotent_noop: false,
            drafts_preserved: true,
            op_generation,
        }
    }
}

/// Structured completion receipt returned by workspace rollback recovery (`P1-5`),
/// preserving 100% backward compatibility with all existing JSON keys.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceRollbackRecoveryResult {
    /// `true` iff recovery converged with zero pending journals/snapshots.
    pub ok: bool,
    /// Number of standalone workspace `_rollback_wal.enc` journals recovered in this call.
    pub recovered_workspaces: usize,
    /// Remaining pending multi-step chain rollback snapshot IDs, if any.
    pub pending_chain_snapshots: Vec<String>,
    /// `true` while any rollback journal or chain snapshot still requires recovery.
    pub recovery_pending: bool,
    /// Monotonic runtime operation generation (advances even on failed recovery).
    pub op_generation: u64,
    /// Total cloud bytes sent (`0` air-gap invariant).
    pub cloud_egress_bytes: u64,
    /// Canonical mirror of `cloud_egress_bytes`.
    pub egress_cloud_bytes: u64,
    /// Optional machine-readable error code when `ok == false`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    /// Optional human-readable error detail when `ok == false`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Structured plain-language recovery guidance (`P1-5`).
    pub recovery_guidance: WorkspaceRecoveryGuidance,
}

/// Structured outcome of a standalone [`WorkspaceScm`] rollback attempt, tracking post-WAL fencing
/// and whether an unrecovered `_rollback_wal.enc` journal remains pending on disk.
#[derive(Debug)]
pub struct RollbackAttemptReport {
    /// `true` once Phase 1c persisted `_rollback_wal.enc` (or prior incomplete WAL recovery ran),
    /// requiring callers to advance `op_generation` even when `result` is `Err(...)`.
    pub wal_persisted: bool,
    /// `true` when `_rollback_wal.enc` remains on disk after this call (e.g. compensation failure
    /// or Phase 3 WAL-unlink failure), requiring mutations to remain blocked until recovery finishes.
    pub recovery_pending: bool,
    /// Final rollback outcome or typed error.
    pub result: Result<BranchOrRollbackOutcome, WorkspaceScmError>,
}

#[cfg(test)]
pub(crate) fn test_scm_rollback_restore_fault_app_hook() -> &'static Mutex<Option<String>> {
    static HOOK: OnceLock<Mutex<Option<String>>> = OnceLock::new();
    HOOK.get_or_init(|| Mutex::new(None))
}

#[cfg(test)]
pub(crate) fn test_scm_rollback_unlink_fault_ws_hook() -> &'static Mutex<Option<String>> {
    static HOOK: OnceLock<Mutex<Option<String>>> = OnceLock::new();
    HOOK.get_or_init(|| Mutex::new(None))
}

/// File metadata entry stored in the working tree and immutable commit trees.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceFileEntry {
    /// Normalized relative virtual path (e.g. `"src/notes.md"`).
    pub path: String,
    /// Lowercase hex `SHA-256` of the plaintext file bytes (also the blob filename).
    pub sha256: String,
    /// Unencrypted file length in bytes.
    pub size_bytes: u64,
    /// Unix epoch seconds when this file version was written.
    pub updated_at_unix: u64,
}

/// Optional Micro-App bundle and data snapshot reference captured inside a commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MicroAppCheckpointRef {
    /// Linked Micro-App ID (`[a-z0-9_-]{1,48}`).
    pub app_id: String,
    /// Bundle version at checkpoint time.
    pub bundle_version: u64,
    /// Data store revision at checkpoint time.
    pub data_revision: u64,
    /// `SHA-256` blob ID storing encrypted serialized [`StoredBundleEnvelope`].
    pub bundle_blob_sha256: String,
    /// `SHA-256` blob ID storing encrypted serialized [`MicroAppDataStore`].
    pub data_blob_sha256: String,
}

/// Optional post-quantum cryptographic attestation binding a [`WorkspaceCommit`]
/// (and all linked Micro-App checkpoint blobs) to the device's `swpq1` identity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceCommitPqAttestation {
    /// Attestation schema version (`1`).
    pub schema_version: u32,
    /// Signer recovery fingerprint hex (matches `PqDeviceIdentityPublic::recovery_fingerprint_hex`).
    pub signer_fingerprint_hex: String,
    /// Signature algorithm (`"ML-DSA-65"` FIPS 204).
    pub alg: String,
    /// Domain separation context (`"selfware-ws-commit-v1"`).
    pub context: String,
    /// Bound 64-hex commit SHA-256 identifier.
    pub commit_id: String,
    /// Signer ML-DSA public key hex (for offline self-contained verification).
    pub mldsa_vk_hex: String,
    /// `SHA-256` hex digest of `mldsa_vk_hex`.
    pub mldsa_vk_sha256: String,
    /// Detached ML-DSA signature hex over `commit_id.as_bytes()`.
    pub mldsa_sig_hex: String,
}

/// Receipt returned by [`WorkspaceScm::patch_lines`] after atomic surgical line replacement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatchLinesReceipt {
    /// Updated file entry metadata.
    pub entry: WorkspaceFileEntry,
    /// Previous full file `SHA-256` hex.
    pub old_sha256: String,
    /// New full file `SHA-256` hex.
    pub new_sha256: String,
    /// Verified 8-hex context hash prefix that matched prior to mutation.
    pub verified_ctx_sha256_8: String,
    /// Number of lines removed from the target span.
    pub lines_removed: usize,
    /// Number of replacement lines inserted.
    pub lines_added: usize,
}

/// Outcome returned by [`WorkspaceScm::verify_commit_chain`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitChainVerification {
    /// Owning workspace identifier.
    pub workspace_id: String,
    /// Branch verified.
    pub branch: String,
    /// Total commits walked from HEAD back to root.
    pub commits_checked: usize,
    /// Number of commits carrying valid verified ML-DSA-65 PQ attestations.
    pub pq_signed_commits: usize,
    /// `true` iff every commit hash, blob digest, and present PQ signature verified cleanly.
    pub valid: bool,
}

/// Immutable content-addressed commit object stored in `commits/<commit_id>.enc`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceCommit {
    /// Schema version (`1`).
    pub schema_version: u32,
    /// Canonical lowercase hex `SHA-256` commit identifier.
    pub commit_id: String,
    /// Owning workspace identifier.
    pub workspace_id: String,
    /// Branch on which this commit was created.
    pub branch: String,
    /// Parent commit ID on that branch (`None` for root commit).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_commit_id: Option<String>,
    /// Monotonic commit sequence number within the workspace.
    pub sequence: u64,
    /// Commit checkpoint message.
    pub message: String,
    /// Unix epoch seconds when committed.
    pub created_at_unix: u64,
    /// Complete sorted file tree snapshot (`rel_path -> WorkspaceFileEntry`).
    pub tree: BTreeMap<String, WorkspaceFileEntry>,
    /// Optional Micro-App state checkpoints captured with this commit.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub micro_app_checkpoints: BTreeMap<String, MicroAppCheckpointRef>,
    /// Optional FIPS 204 ML-DSA-65 attestation over `commit_id` (backward-compatible with v1 commits).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pq_attestation: Option<WorkspaceCommitPqAttestation>,
}

/// Encrypted per-workspace metadata and working tree state stored in `meta.enc`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceMeta {
    /// Schema version (`1`).
    pub schema_version: u32,
    /// Owning workspace identifier.
    pub workspace_id: String,
    /// Optional human-readable workspace description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Creation timestamp in Unix epoch seconds.
    pub created_at_unix: u64,
    /// Last modification timestamp in Unix epoch seconds.
    pub updated_at_unix: u64,
    /// Currently checked-out branch name (defaults to `"main"`).
    pub active_branch: String,
    /// Map of `branch_name -> Option<head_commit_id>`.
    pub branches: BTreeMap<String, Option<String>>,
    /// Current working tree (`rel_path -> WorkspaceFileEntry`).
    pub working_files: BTreeMap<String, WorkspaceFileEntry>,
    /// Micro-App IDs linked to this workspace for automatic checkpointing on commit.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub linked_app_ids: Vec<String>,
    /// Monotonic per-workspace commit counter used in the commit hash preimage.
    pub next_commit_seq: u64,
    /// Monotonic compare-and-swap persistence generation counter for `meta.enc`.
    #[serde(default)]
    pub revision: u64,
}

/// Persisted global workspace summary returned by [`WorkspaceScm`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceSummary {
    /// Workspace identifier.
    pub workspace_id: String,
    /// Optional description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Whether this workspace is currently the active workspace.
    pub is_active: bool,
    /// Active branch name inside this workspace.
    pub active_branch: String,
    /// Head commit hash of `active_branch`, if any commits exist.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_commit: Option<String>,
    /// Available branch names in this workspace.
    pub branches: Vec<String>,
    /// Number of files currently in the working tree.
    pub file_count: usize,
    /// Whether the working tree differs from `head_commit`.
    pub dirty: bool,
    /// Linked Micro-App IDs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub linked_app_ids: Vec<String>,
    /// Creation timestamp (Unix seconds).
    pub created_at_unix: u64,
    /// Last update timestamp (Unix seconds).
    pub updated_at_unix: u64,
}

/// Complete workspace list snapshot returned by [`WorkspaceScm::list_workspaces`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceListSnapshot {
    /// Currently active workspace identifier, if any workspace exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_workspace_id: Option<String>,
    /// Sorted list of all workspace summaries.
    pub workspaces: Vec<WorkspaceSummary>,
}

/// Encrypted registry structure persisted in `workspaces/index.enc`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct WorkspaceRegistry {
    schema_version: u32,
    #[serde(default)]
    active_workspace_id: Option<String>,
    #[serde(default)]
    workspace_ids: Vec<String>,
    #[serde(default)]
    revision: u64,
}

impl Default for WorkspaceRegistry {
    fn default() -> Self {
        Self {
            schema_version: WORKSPACE_SCHEMA_VERSION,
            active_workspace_id: None,
            workspace_ids: Vec::new(),
            revision: 0,
        }
    }
}

/// Summary returned after creating a commit checkpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitReceipt {
    /// Owning workspace identifier.
    pub workspace_id: String,
    /// Newly created `SHA-256` commit hash.
    pub commit_id: String,
    /// Parent commit hash (`None` for the first commit on the branch).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_commit_id: Option<String>,
    /// Branch advanced by this commit.
    pub branch: String,
    /// Commit message.
    pub message: String,
    /// Number of files captured in the commit tree.
    pub file_count: usize,
    /// Number of Micro-App state checkpoints included.
    pub micro_app_checkpoint_count: usize,
    /// Unix timestamp (seconds).
    pub created_at_unix: u64,
}

/// Outcome returned by [`WorkspaceScm::switch_branch`] and [`WorkspaceScm::rollback`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchOrRollbackOutcome {
    /// Owning workspace identifier.
    pub workspace_id: String,
    /// Active branch after the operation.
    pub branch: String,
    /// Active head commit after the operation (`None` if unborn branch).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_commit: Option<String>,
    /// Number of files restored into the working tree.
    pub file_count: usize,
    /// Number of linked Micro-App states restored from commit checkpoints.
    pub restored_app_count: usize,
}

/// Compact log entry returned by [`WorkspaceScm::log`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitLogEntry {
    /// `SHA-256` commit identifier.
    pub commit_id: String,
    /// Parent commit identifier (`None` for root).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_commit_id: Option<String>,
    /// Branch where the commit was created.
    pub branch: String,
    /// Commit checkpoint message.
    pub message: String,
    /// File count in the commit snapshot.
    pub file_count: usize,
    /// Linked Micro-App IDs checkpointed in this commit.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checkpointed_apps: Vec<String>,
    /// Unix timestamp (seconds).
    pub created_at_unix: u64,
    /// `true` when this commit carries a FIPS 204 `ML-DSA-65` post-quantum attestation.
    #[serde(default)]
    pub pq_signed: bool,
    /// Post-quantum signature algorithm when signed (e.g. `"ML-DSA-65"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pq_alg: Option<String>,
    /// Signer recovery fingerprint hex when signed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pq_signer_fingerprint_hex: Option<String>,
}

fn prevalidate_checkpoint_envelope_and_data(
    workspace_id: &str,
    commit_id: &str,
    expected_app_id: &str,
    envelope: &StoredBundleEnvelope,
    data: &MicroAppDataStore,
) -> Result<(), WorkspaceScmError> {
    validate_app_id(expected_app_id).map_err(VaultError::from)?;
    let artifact = format!("{workspace_id}/commits/{commit_id}.enc:{expected_app_id}");
    if envelope.schema_version == 0 {
        return Err(VaultError::TamperDetected {
            artifact,
            reason: "checkpoint bundle envelope schema_version must be >= 1".to_string(),
        }
        .into());
    }
    if envelope.schema_version > BUNDLE_ENVELOPE_SCHEMA_VERSION {
        return Err(VaultError::DowngradeUnsupported {
            artifact,
            found_version: envelope.schema_version,
            max_supported: BUNDLE_ENVELOPE_SCHEMA_VERSION,
        }
        .into());
    }
    if envelope.bundle.id != expected_app_id {
        return Err(VaultError::TamperDetected {
            artifact,
            reason: format!(
                "checkpoint bundle id '{}' does not match expected '{expected_app_id}'",
                envelope.bundle.id
            ),
        }
        .into());
    }
    if envelope.version != envelope.bundle.version {
        return Err(VaultError::TamperDetected {
            artifact,
            reason: format!(
                "checkpoint envelope version {} disagrees with bundle version {}",
                envelope.version, envelope.bundle.version
            ),
        }
        .into());
    }
    let bundle_bytes = serde_json::to_vec(&envelope.bundle)?;
    let actual_sha = hex::encode(Sha256::digest(&bundle_bytes));
    if actual_sha != envelope.sha256_bundle {
        return Err(VaultError::TamperDetected {
            artifact,
            reason: "checkpoint bundle inner SHA-256 digest mismatch".to_string(),
        }
        .into());
    }
    if data.schema_version == 0 {
        return Err(VaultError::TamperDetected {
            artifact,
            reason: "checkpoint data store schema_version must be >= 1".to_string(),
        }
        .into());
    }
    if data.schema_version > DATA_STORE_SCHEMA_VERSION {
        return Err(VaultError::DowngradeUnsupported {
            artifact,
            found_version: data.schema_version,
            max_supported: DATA_STORE_SCHEMA_VERSION,
        }
        .into());
    }
    if data.app_id != expected_app_id {
        return Err(VaultError::TamperDetected {
            artifact,
            reason: format!(
                "checkpoint data app_id '{}' does not match expected '{expected_app_id}'",
                data.app_id
            ),
        }
        .into());
    }
    Ok(())
}

/// Validate a `workspace_id` against `^[a-z0-9][a-z0-9_-]{0,47}$`.
pub fn validate_workspace_id(workspace_id: &str) -> Result<(), WorkspaceScmError> {
    let bytes = workspace_id.as_bytes();
    if bytes.is_empty() || bytes.len() > MAX_WORKSPACE_ID_LEN {
        return Err(WorkspaceScmError::InvalidWorkspaceId {
            workspace_id: workspace_id.to_string(),
        });
    }
    let first = bytes[0];
    if !matches!(first, b'a'..=b'z' | b'0'..=b'9') {
        return Err(WorkspaceScmError::InvalidWorkspaceId {
            workspace_id: workspace_id.to_string(),
        });
    }
    if !bytes[1..]
        .iter()
        .all(|&b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'))
    {
        return Err(WorkspaceScmError::InvalidWorkspaceId {
            workspace_id: workspace_id.to_string(),
        });
    }
    Ok(())
}

/// Validate and normalize a virtual relative workspace file path (`rel_path`).
pub fn normalize_virtual_path(rel_path: &str) -> Result<String, WorkspaceScmError> {
    if rel_path.is_empty() {
        return Err(WorkspaceScmError::InvalidPath {
            path: rel_path.to_string(),
            reason: "path must not be empty".to_string(),
        });
    }
    if rel_path.len() > MAX_VIRTUAL_PATH_LEN {
        return Err(WorkspaceScmError::InvalidPath {
            path: rel_path.to_string(),
            reason: format!("path exceeds {MAX_VIRTUAL_PATH_LEN} bytes"),
        });
    }
    if rel_path.starts_with('/') || rel_path.ends_with('/') {
        return Err(WorkspaceScmError::InvalidPath {
            path: rel_path.to_string(),
            reason: "path must be relative without leading or trailing '/'".to_string(),
        });
    }
    if rel_path.contains('\\') || rel_path.contains('\0') {
        return Err(WorkspaceScmError::InvalidPath {
            path: rel_path.to_string(),
            reason: "path contains forbidden '\\' or NUL byte".to_string(),
        });
    }
    if rel_path.chars().any(char::is_control) {
        return Err(WorkspaceScmError::InvalidPath {
            path: rel_path.to_string(),
            reason: "path contains control characters".to_string(),
        });
    }

    let segments: Vec<&str> = rel_path.split('/').collect();
    if segments.len() > MAX_VIRTUAL_PATH_DEPTH {
        return Err(WorkspaceScmError::InvalidPath {
            path: rel_path.to_string(),
            reason: format!("path depth exceeds {MAX_VIRTUAL_PATH_DEPTH} segments"),
        });
    }
    for seg in &segments {
        if seg.is_empty() {
            return Err(WorkspaceScmError::InvalidPath {
                path: rel_path.to_string(),
                reason: "path contains empty '//' segment".to_string(),
            });
        }
        if *seg == "." || *seg == ".." {
            return Err(WorkspaceScmError::InvalidPath {
                path: rel_path.to_string(),
                reason: "path traversal segment '.' or '..' is forbidden".to_string(),
            });
        }
        if seg.trim() != *seg {
            return Err(WorkspaceScmError::InvalidPath {
                path: rel_path.to_string(),
                reason: "path segment has leading or trailing whitespace".to_string(),
            });
        }
        if seg.contains(':') {
            return Err(WorkspaceScmError::InvalidPath {
                path: rel_path.to_string(),
                reason: "path segment contains forbidden ':' character".to_string(),
            });
        }
        if seg.len() > 128 {
            return Err(WorkspaceScmError::InvalidPath {
                path: rel_path.to_string(),
                reason: "path segment exceeds 128 bytes".to_string(),
            });
        }
    }

    Ok(segments.join("/"))
}

/// Validate a branch name.
pub fn validate_branch_name(branch: &str) -> Result<(), WorkspaceScmError> {
    if branch.is_empty() || branch.len() > MAX_BRANCH_NAME_LEN {
        return Err(WorkspaceScmError::InvalidBranchName {
            branch: branch.to_string(),
            reason: format!("branch name must be 1..={MAX_BRANCH_NAME_LEN} bytes"),
        });
    }
    if branch == "HEAD" || branch == "detached" {
        return Err(WorkspaceScmError::InvalidBranchName {
            branch: branch.to_string(),
            reason: "reserved ref name".to_string(),
        });
    }
    if branch.starts_with('/')
        || branch.ends_with('/')
        || branch.starts_with('.')
        || branch.ends_with('.')
        || branch.starts_with('-')
    {
        return Err(WorkspaceScmError::InvalidBranchName {
            branch: branch.to_string(),
            reason: "branch name cannot start with '-' or start/end with '/' or '.'".to_string(),
        });
    }
    if branch.contains("..")
        || branch.contains("//")
        || branch.contains("@{")
        || branch.contains('\\')
        || branch.contains('\0')
    {
        return Err(WorkspaceScmError::InvalidBranchName {
            branch: branch.to_string(),
            reason: "branch name contains forbidden sequence".to_string(),
        });
    }
    if branch.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(WorkspaceScmError::InvalidBranchName {
            branch: branch.to_string(),
            reason: "branch name cannot contain whitespace or control characters".to_string(),
        });
    }
    for seg in branch.split('/') {
        if seg.is_empty()
            || seg == "."
            || seg.starts_with('.')
            || seg.ends_with('.')
            || seg.contains("..")
        {
            return Err(WorkspaceScmError::InvalidBranchName {
                branch: branch.to_string(),
                reason: "branch segment cannot be empty, '.', start/end with '.', or contain '..'"
                    .to_string(),
            });
        }
    }
    if !branch
        .bytes()
        .all(|b| matches!(b, b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'_' | b'/' | b'-'))
    {
        return Err(WorkspaceScmError::InvalidBranchName {
            branch: branch.to_string(),
            reason: "branch name contains unsupported characters".to_string(),
        });
    }
    Ok(())
}

/// Encrypted virtual workspace filesystem and pure-Rust lightweight SCM backed by [`EncryptedVault`].
pub struct WorkspaceScm<'a> {
    vault: &'a EncryptedVault,
}

impl<'a> WorkspaceScm<'a> {
    /// Construct a [`WorkspaceScm`] view over an initialized [`EncryptedVault`].
    pub fn new(vault: &'a EncryptedVault) -> Self {
        Self { vault }
    }

    /// Create a new encrypted workspace initialized with branch `"main"`.
    ///
    /// If no workspace is active yet in `workspaces/index.enc`, the new workspace becomes active.
    /// Otherwise the current active workspace remains unchanged until [`Self::switch_workspace`].
    pub fn create_workspace(
        &self,
        workspace_id: &str,
        description: Option<&str>,
    ) -> Result<WorkspaceSummary, WorkspaceScmError> {
        self.ensure_active_key()?;
        validate_workspace_id(workspace_id)?;
        self.ensure_no_pending_rollback_wal()?;
        let normalized_desc = normalize_optional_text("description", description)?;

        for _attempt in 0..MAX_SCM_CAS_RETRIES {
            let _reg_lock = self.lock_registry_exclusive()?;
            let (mut registry, reg_cas) = self.load_registry_with_cas()?;
            let ws_dir = self.workspace_dir(workspace_id);
            if registry.workspace_ids.iter().any(|id| id == workspace_id)
                || confined_path_exists(self.vault.root_dir(), &ws_dir)?
            {
                return Err(WorkspaceScmError::WorkspaceAlreadyExists {
                    workspace_id: workspace_id.to_string(),
                });
            }

            ensure_private_dir_confined(self.vault.root_dir(), &ws_dir)?;
            ensure_private_dir_confined(self.vault.root_dir(), &self.blobs_dir(workspace_id))?;
            ensure_private_dir_confined(self.vault.root_dir(), &self.commits_dir(workspace_id))?;

            let _ws_lock = self.lock_workspace_exclusive(workspace_id)?;
            let now = current_unix_secs();
            let mut branches = BTreeMap::new();
            branches.insert(DEFAULT_BRANCH_NAME.to_string(), None);

            let mut meta = WorkspaceMeta {
                schema_version: WORKSPACE_SCHEMA_VERSION,
                workspace_id: workspace_id.to_string(),
                description: normalized_desc.clone(),
                created_at_unix: now,
                updated_at_unix: now,
                active_branch: DEFAULT_BRANCH_NAME.to_string(),
                branches,
                working_files: BTreeMap::new(),
                linked_app_ids: Vec::new(),
                next_commit_seq: 1,
                revision: 0,
            };
            let init_cas = ScmCasToken {
                expected_revision: 0,
                expected_raw_sha256: None,
            };
            self.save_meta_cas(workspace_id, &mut meta, &init_cas)?;

            registry.workspace_ids.push(workspace_id.to_string());
            registry.workspace_ids.sort();
            registry.workspace_ids.dedup();
            if registry.active_workspace_id.is_none() {
                registry.active_workspace_id = Some(workspace_id.to_string());
            }
            match self.save_registry_cas(&mut registry, &reg_cas) {
                Ok(()) => {
                    return self.summarize_meta(&meta, registry.active_workspace_id.as_deref())
                }
                Err(WorkspaceScmError::CasConflict { .. }) => continue,
                Err(e) => return Err(e),
            }
        }
        Err(WorkspaceScmError::CasConflict {
            artifact: "workspaces/index.enc".to_string(),
            reason: "exceeded CAS retry ceiling while creating workspace".to_string(),
        })
    }

    /// List all workspaces and their branch/dirty summaries.
    pub fn list_workspaces(&self) -> Result<WorkspaceListSnapshot, WorkspaceScmError> {
        self.ensure_active_key()?;
        self.recover_incomplete_rollbacks_if_present()?;
        let registry = self.load_registry()?;
        let mut summaries = Vec::with_capacity(registry.workspace_ids.len());
        for ws_id in &registry.workspace_ids {
            let meta = self.load_meta(ws_id)?;
            summaries.push(self.summarize_meta(&meta, registry.active_workspace_id.as_deref())?);
        }
        summaries.sort_by(|a, b| a.workspace_id.cmp(&b.workspace_id));
        Ok(WorkspaceListSnapshot {
            active_workspace_id: registry.active_workspace_id,
            workspaces: summaries,
        })
    }

    /// Switch the active workspace in `workspaces/index.enc` without altering other workspaces.
    pub fn switch_workspace(
        &self,
        workspace_id: &str,
    ) -> Result<WorkspaceSummary, WorkspaceScmError> {
        self.ensure_active_key()?;
        validate_workspace_id(workspace_id)?;
        self.ensure_no_pending_rollback_wal()?;
        for _attempt in 0..MAX_SCM_CAS_RETRIES {
            let _reg_lock = self.lock_registry_exclusive()?;
            let (mut registry, reg_cas) = self.load_registry_with_cas()?;
            if !registry.workspace_ids.iter().any(|id| id == workspace_id) {
                return Err(WorkspaceScmError::WorkspaceNotFound {
                    workspace_id: workspace_id.to_string(),
                });
            }
            let meta = self.load_meta(workspace_id)?;
            registry.active_workspace_id = Some(workspace_id.to_string());
            match self.save_registry_cas(&mut registry, &reg_cas) {
                Ok(()) => {
                    return self.summarize_meta(&meta, registry.active_workspace_id.as_deref())
                }
                Err(WorkspaceScmError::CasConflict { .. }) => continue,
                Err(e) => return Err(e),
            }
        }
        Err(WorkspaceScmError::CasConflict {
            artifact: "workspaces/index.enc".to_string(),
            reason: "exceeded CAS retry ceiling while switching active workspace".to_string(),
        })
    }

    /// Link a Micro-App ID to `workspace_id` so subsequent commits checkpoint its vault state.
    pub fn link_micro_app(
        &self,
        workspace_id: &str,
        app_id: &str,
    ) -> Result<WorkspaceSummary, WorkspaceScmError> {
        self.ensure_active_key()?;
        validate_workspace_id(workspace_id)?;
        if is_ephemeral_only_app_id(app_id) {
            return Err(WorkspaceScmError::InvalidInput {
                field: "app_id".to_string(),
                reason: format!(
                    "ephemeral-only app '{}' cannot be linked to workspace SCM",
                    app_id.trim()
                ),
            });
        }
        validate_app_id(app_id).map_err(VaultError::from)?;
        self.ensure_no_pending_rollback_wal()?;
        let registry = self.load_registry()?;
        let meta = self.mutate_workspace_meta_cas(workspace_id, |meta| {
            if !meta.linked_app_ids.iter().any(|id| id == app_id) {
                meta.linked_app_ids.push(app_id.to_string());
                meta.linked_app_ids.sort();
                meta.updated_at_unix = current_unix_secs();
                Ok((meta.clone(), true))
            } else {
                Ok((meta.clone(), false))
            }
        })?;
        self.summarize_meta(&meta, registry.active_workspace_id.as_deref())
    }

    /// Write raw bytes to `rel_path` inside `workspace_id`, encrypting as a content-addressed blob.
    pub fn write_file(
        &self,
        workspace_id: &str,
        rel_path: &str,
        content: &[u8],
    ) -> Result<WorkspaceFileEntry, WorkspaceScmError> {
        self.ensure_active_key()?;
        validate_workspace_id(workspace_id)?;
        let norm_path = normalize_virtual_path(rel_path)?;
        self.ensure_no_pending_rollback_wal()?;
        if is_ephemeral_workspace_path(&norm_path) {
            return Err(WorkspaceScmError::InvalidPath {
                path: norm_path,
                reason: "ephemeral-only app paths cannot be persisted inside workspace FS"
                    .to_string(),
            });
        }
        if content.len() > MAX_WORKSPACE_FILE_BYTES {
            return Err(WorkspaceScmError::CapacityExceeded {
                reason: format!(
                    "file '{}' ({} bytes) exceeds {MAX_WORKSPACE_FILE_BYTES} bytes",
                    norm_path,
                    content.len()
                ),
            });
        }

        self.mutate_workspace_meta_cas(workspace_id, |meta| {
            if !meta.working_files.contains_key(&norm_path)
                && meta.working_files.len() >= MAX_FILES_PER_WORKSPACE
            {
                return Err(WorkspaceScmError::CapacityExceeded {
                    reason: format!(
                        "workspace '{workspace_id}' reached {MAX_FILES_PER_WORKSPACE} file limit"
                    ),
                });
            }
            let sha256 = self.store_blob_bytes(workspace_id, content)?;
            let now = current_unix_secs();
            let entry = WorkspaceFileEntry {
                path: norm_path.clone(),
                sha256,
                size_bytes: content.len() as u64,
                updated_at_unix: now,
            };
            meta.working_files.insert(norm_path.clone(), entry.clone());
            meta.updated_at_unix = now;
            Ok((entry, true))
        })
    }

    /// Write UTF-8 text to `rel_path` inside `workspace_id`.
    pub fn write_utf8_file(
        &self,
        workspace_id: &str,
        rel_path: &str,
        content: &str,
    ) -> Result<WorkspaceFileEntry, WorkspaceScmError> {
        self.write_file(workspace_id, rel_path, content.as_bytes())
    }

    /// Read and authenticate raw plaintext bytes from `rel_path` inside `workspace_id`.
    pub fn read_file(
        &self,
        workspace_id: &str,
        rel_path: &str,
    ) -> Result<(WorkspaceFileEntry, Zeroizing<Vec<u8>>), WorkspaceScmError> {
        self.ensure_active_key()?;
        validate_workspace_id(workspace_id)?;
        let norm_path = normalize_virtual_path(rel_path)?;
        self.recover_incomplete_rollbacks_if_present()?;
        let meta = self.load_meta(workspace_id)?;
        let entry = meta.working_files.get(&norm_path).cloned().ok_or_else(|| {
            WorkspaceScmError::FileNotFound {
                workspace_id: workspace_id.to_string(),
                path: norm_path,
            }
        })?;
        let plaintext =
            self.read_blob_bytes(workspace_id, &entry.sha256, Some(entry.size_bytes))?;
        Ok((entry, plaintext))
    }

    /// Read and authenticate UTF-8 text from `rel_path` inside `workspace_id`.
    pub fn read_utf8_file(
        &self,
        workspace_id: &str,
        rel_path: &str,
    ) -> Result<(WorkspaceFileEntry, Zeroizing<String>), WorkspaceScmError> {
        let (entry, bytes) = self.read_file(workspace_id, rel_path)?;
        let text = std::str::from_utf8(&bytes)
            .map_err(|_| WorkspaceScmError::NonUtf8Content {
                workspace_id: workspace_id.to_string(),
                path: entry.path.clone(),
            })?
            .to_owned();
        Ok((entry, Zeroizing::new(text)))
    }

    /// Remove `rel_path` from the workspace working tree while retaining historical blobs.
    pub fn delete_file(
        &self,
        workspace_id: &str,
        rel_path: &str,
    ) -> Result<bool, WorkspaceScmError> {
        self.ensure_active_key()?;
        validate_workspace_id(workspace_id)?;
        let norm_path = normalize_virtual_path(rel_path)?;
        self.ensure_no_pending_rollback_wal()?;
        self.mutate_workspace_meta_cas(workspace_id, |meta| {
            let removed = meta.working_files.remove(&norm_path).is_some();
            if removed {
                meta.updated_at_unix = current_unix_secs();
            }
            Ok((removed, removed))
        })
    }

    /// List sorted file entries currently in the workspace working tree.
    pub fn list_files(
        &self,
        workspace_id: &str,
    ) -> Result<Vec<WorkspaceFileEntry>, WorkspaceScmError> {
        self.ensure_active_key()?;
        validate_workspace_id(workspace_id)?;
        self.recover_incomplete_rollbacks_if_present()?;
        let meta = self.load_meta(workspace_id)?;
        Ok(meta.working_files.values().cloned().collect())
    }

    /// Compute the canonical 64-hex `SHA-256` context hash of `lines[start..=end]`
    /// plus `±1` surrounding lines (1-based inclusive) used by [`Self::patch_lines`].
    pub fn compute_line_context_sha256(
        utf8: &str,
        start_line: usize,
        end_line: usize,
    ) -> Option<(String, String)> {
        let lines: Vec<&str> = utf8.lines().collect();
        if lines.is_empty() || start_line == 0 || start_line > lines.len() + 1 {
            return None;
        }
        let s_idx = start_line
            .saturating_sub(1)
            .min(lines.len().saturating_sub(1));
        let e_idx = if end_line < start_line {
            s_idx
        } else {
            end_line
                .saturating_sub(1)
                .min(lines.len().saturating_sub(1))
        };
        let win_start = s_idx.saturating_sub(1);
        let win_end = (e_idx + 1).min(lines.len().saturating_sub(1));
        let snippet = lines[win_start..=win_end].join("\n");
        let hash = hex::encode(Sha256::digest(snippet.as_bytes()));
        Some((hash, snippet))
    }

    /// Surgically replace lines `start_line..=end_line` (1-based inclusive; or insert
    /// before `start_line` when `end_line < start_line`) ONLY if `expected_ctx_sha256`
    /// (`>= 8` hex chars) matches the current `±1`-line context window hash and any
    /// supplied `expected_file_sha256` matches the current file blob. Fails closed with
    /// zero bytes mutated on any stale-line or concurrent-edit mismatch.
    #[allow(clippy::too_many_arguments)]
    pub fn patch_lines(
        &self,
        workspace_id: &str,
        rel_path: &str,
        start_line: usize,
        end_line: usize,
        expected_ctx_sha256: &str,
        expected_file_sha256: Option<&str>,
        replacement: &str,
    ) -> Result<PatchLinesReceipt, WorkspaceScmError> {
        self.ensure_active_key()?;
        validate_workspace_id(workspace_id)?;
        let norm_path = normalize_virtual_path(rel_path)?;
        self.ensure_no_pending_rollback_wal()?;
        let _ws_lock = self.lock_workspace_exclusive(workspace_id)?;
        let (entry, utf8) = self.read_utf8_file(workspace_id, &norm_path)?;
        let old_sha256 = entry.sha256.clone();

        if let Some(exp_file) = expected_file_sha256
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let exp_lower = exp_file.to_ascii_lowercase();
            if exp_lower.len() < 8 || !old_sha256.starts_with(&exp_lower) {
                return Err(WorkspaceScmError::PatchContextMismatch(Box::new(
                    PatchContextMismatchDetails {
                        workspace_id: workspace_id.to_string(),
                        path: norm_path,
                        start_line,
                        end_line,
                        expected_hash: exp_lower,
                        actual_hash: old_sha256.chars().take(16).collect(),
                        current_snippet: utf8.chars().take(200).collect(),
                    },
                )));
            }
        }

        let had_trailing_nl = utf8.ends_with('\n');
        let lines: Vec<&str> = utf8.lines().collect();
        let total_lines = lines.len();
        if start_line == 0
            || start_line > total_lines + 1
            || (end_line >= start_line && end_line > total_lines)
        {
            return Err(WorkspaceScmError::LineRangeOutOfBounds {
                workspace_id: workspace_id.to_string(),
                path: norm_path,
                start_line,
                end_line,
                total_lines,
            });
        }

        let (actual_ctx_sha, snippet) =
            Self::compute_line_context_sha256(&utf8, start_line, end_line)
                .unwrap_or_else(|| (hex::encode(Sha256::digest(b"")), String::new()));
        let exp_ctx = expected_ctx_sha256.trim().to_ascii_lowercase();
        if exp_ctx.len() < 8
            || !exp_ctx.bytes().all(|b| b.is_ascii_hexdigit())
            || !actual_ctx_sha.starts_with(&exp_ctx)
        {
            return Err(WorkspaceScmError::PatchContextMismatch(Box::new(
                PatchContextMismatchDetails {
                    workspace_id: workspace_id.to_string(),
                    path: norm_path,
                    start_line,
                    end_line,
                    expected_hash: exp_ctx,
                    actual_hash: actual_ctx_sha.chars().take(16).collect(),
                    current_snippet: snippet,
                },
            )));
        }

        let repl_lines: Vec<&str> = if replacement.is_empty() {
            Vec::new()
        } else {
            replacement.lines().collect()
        };
        let mut new_lines: Vec<&str> = Vec::with_capacity(lines.len() + repl_lines.len());
        let prefix_end = start_line.saturating_sub(1);
        new_lines.extend_from_slice(&lines[..prefix_end]);
        new_lines.extend_from_slice(&repl_lines);
        let (lines_removed, suffix_start) = if end_line < start_line {
            (0usize, prefix_end)
        } else {
            (end_line - start_line + 1, end_line)
        };
        if suffix_start < lines.len() {
            new_lines.extend_from_slice(&lines[suffix_start..]);
        }
        let mut rebuilt = new_lines.join("\n");
        if had_trailing_nl && !rebuilt.is_empty() {
            rebuilt.push('\n');
        }

        let new_entry = self.write_utf8_file(workspace_id, &norm_path, &rebuilt)?;
        let new_sha256 = new_entry.sha256.clone();
        Ok(PatchLinesReceipt {
            entry: new_entry,
            old_sha256,
            new_sha256,
            verified_ctx_sha256_8: actual_ctx_sha.chars().take(8).collect(),
            lines_removed,
            lines_added: repl_lines.len(),
        })
    }

    /// Create an immutable encrypted commit checkpoint on the active branch of `workspace_id`.
    pub fn commit(
        &self,
        workspace_id: &str,
        message: &str,
    ) -> Result<CommitReceipt, WorkspaceScmError> {
        self.commit_inner(workspace_id, message, None)
    }

    /// Create an immutable encrypted commit checkpoint signed with the device's
    /// FIPS 204 `ML-DSA-65` post-quantum identity (covering the full file tree
    /// and all linked Micro-App checkpoints transitively via `commit_id`).
    pub fn commit_signed(
        &self,
        workspace_id: &str,
        message: &str,
        pq_identity: &PqIdentityMaterial,
    ) -> Result<CommitReceipt, WorkspaceScmError> {
        self.commit_inner(workspace_id, message, Some(pq_identity))
    }

    fn commit_inner(
        &self,
        workspace_id: &str,
        message: &str,
        pq_identity: Option<&PqIdentityMaterial>,
    ) -> Result<CommitReceipt, WorkspaceScmError> {
        self.ensure_active_key()?;
        validate_workspace_id(workspace_id)?;
        let norm_msg = normalize_required_text("message", message)?;
        self.ensure_no_pending_rollback_wal()?;

        self.mutate_workspace_meta_cas(workspace_id, |meta| {
            meta.linked_app_ids
                .retain(|id| !is_ephemeral_only_app_id(id));
            meta.working_files
                .retain(|path, _| !is_ephemeral_workspace_path(path));
            let branch = meta.active_branch.clone();
            let parent_commit_id = meta.branches.get(&branch).cloned().flatten();
            let tree = meta.working_files.clone();

            // Ensure all working tree blobs are intact before recording a commit referencing them.
            for entry in tree.values() {
                let _ =
                    self.read_blob_bytes(workspace_id, &entry.sha256, Some(entry.size_bytes))?;
            }

            let mut micro_app_checkpoints = BTreeMap::new();
            for app_id in &meta.linked_app_ids {
                if is_ephemeral_only_app_id(app_id) {
                    continue;
                }
                match self.vault.load_bundle_envelope(app_id) {
                    Ok(envelope) => {
                        let data = self.vault.load_data(app_id)?;
                        let env_bytes = Zeroizing::new(serde_json::to_vec(&envelope)?);
                        let data_bytes = Zeroizing::new(serde_json::to_vec(&data)?);
                        let bundle_blob_sha256 = self.store_blob_bytes(workspace_id, &env_bytes)?;
                        let data_blob_sha256 = self.store_blob_bytes(workspace_id, &data_bytes)?;
                        micro_app_checkpoints.insert(
                            app_id.clone(),
                            MicroAppCheckpointRef {
                                app_id: app_id.clone(),
                                bundle_version: envelope.version,
                                data_revision: data.revision,
                                bundle_blob_sha256,
                                data_blob_sha256,
                            },
                        );
                    }
                    Err(VaultError::AppNotFound { .. }) => {
                        // Linked app has not been saved into `apps/` yet; skip cleanly.
                    }
                    Err(err) => return Err(err.into()),
                }
            }

            let sequence = meta.next_commit_seq;
            let created_at_unix = current_unix_secs();
            let commit_id = compute_commit_id(
                WORKSPACE_SCHEMA_VERSION,
                workspace_id,
                &branch,
                parent_commit_id.as_deref(),
                sequence,
                created_at_unix,
                &norm_msg,
                &tree,
                &micro_app_checkpoints,
            );

            let pq_attestation = if let Some(id) = pq_identity {
                let proof = id
                    .sign_challenge(commit_id.as_bytes(), WORKSPACE_COMMIT_SIGNING_CONTEXT)
                    .map_err(|e| WorkspaceScmError::PqAttestationFailed {
                        workspace_id: workspace_id.to_string(),
                        reason: e.to_string(),
                    })?;
                Some(WorkspaceCommitPqAttestation {
                    schema_version: 1,
                    signer_fingerprint_hex: id.public().recovery_fingerprint_hex.clone(),
                    alg: proof.algorithm,
                    context: proof.context,
                    commit_id: commit_id.clone(),
                    mldsa_vk_hex: id.public().dsa_public_key_hex.clone(),
                    mldsa_vk_sha256: id.public().dsa_public_key_sha256.clone(),
                    mldsa_sig_hex: proof.signature_hex,
                })
            } else {
                None
            };

            let commit = WorkspaceCommit {
                schema_version: WORKSPACE_SCHEMA_VERSION,
                commit_id: commit_id.clone(),
                workspace_id: workspace_id.to_string(),
                branch: branch.clone(),
                parent_commit_id: parent_commit_id.clone(),
                sequence,
                message: norm_msg.clone(),
                created_at_unix,
                tree,
                micro_app_checkpoints,
                pq_attestation,
            };
            self.save_commit(workspace_id, &commit)?;

            meta.branches
                .insert(branch.clone(), Some(commit_id.clone()));
            meta.next_commit_seq = meta.next_commit_seq.saturating_add(1);
            meta.updated_at_unix = created_at_unix;

            Ok((
                CommitReceipt {
                    workspace_id: workspace_id.to_string(),
                    commit_id,
                    parent_commit_id,
                    branch,
                    message: norm_msg.clone(),
                    file_count: commit.tree.len(),
                    micro_app_checkpoint_count: commit.micro_app_checkpoints.len(),
                    created_at_unix,
                },
                true,
            ))
        })
    }

    fn load_pinned_vault_verifying_key(
        &self,
        workspace_id: &str,
    ) -> Result<Vec<u8>, WorkspaceScmError> {
        let enrolled = PqIdentityMaterial::load_existing_in_vault(self.vault)
            .map_err(|e| WorkspaceScmError::PqAttestationFailed {
                workspace_id: workspace_id.to_string(),
                reason: format!("failed loading enrolled vault PQ identity: {e}"),
            })?
            .ok_or_else(|| WorkspaceScmError::PqAttestationFailed {
                workspace_id: workspace_id.to_string(),
                reason: "no enrolled PQ signer root in vault (identity/pq_root_v2.enc missing); refusing unpinned commit verification"
                    .to_string(),
            })?;
        hex::decode(&enrolled.public().dsa_public_key_hex).map_err(|e| {
            WorkspaceScmError::PqAttestationFailed {
                workspace_id: workspace_id.to_string(),
                reason: format!("corrupt enrolled ML-DSA-65 public key hex: {e}"),
            }
        })
    }

    fn verify_commit_attestation_against_pinned_vk(
        &self,
        workspace_id: &str,
        commit: &WorkspaceCommit,
        pinned_vk_bytes: &[u8],
    ) -> Result<(), WorkspaceScmError> {
        if pinned_vk_bytes.len() != ML_DSA_65_VK_BYTES {
            return Err(WorkspaceScmError::PqAttestationFailed {
                workspace_id: workspace_id.to_string(),
                reason: format!(
                    "pinned ML-DSA-65 verifying key must be {ML_DSA_65_VK_BYTES} bytes (got {})",
                    pinned_vk_bytes.len()
                ),
            });
        }
        let att = commit.pq_attestation.as_ref().ok_or_else(|| {
            WorkspaceScmError::PqAttestationFailed {
                workspace_id: workspace_id.to_string(),
                reason: format!(
                    "commit '{}' is unsigned (missing ML-DSA-65 pq_attestation)",
                    commit.commit_id
                ),
            }
        })?;
        if att.commit_id != commit.commit_id {
            return Err(WorkspaceScmError::PqAttestationFailed {
                workspace_id: workspace_id.to_string(),
                reason: format!("attestation commit_id mismatch on '{}'", commit.commit_id),
            });
        }
        if att.alg != "ML-DSA-65" || att.context != WORKSPACE_COMMIT_SIGNING_CONTEXT {
            return Err(WorkspaceScmError::PqAttestationFailed {
                workspace_id: workspace_id.to_string(),
                reason: format!(
                    "unexpected attestation alg '{}' or context '{}' on '{}'",
                    att.alg, att.context, commit.commit_id
                ),
            });
        }
        let vk_bytes =
            hex::decode(&att.mldsa_vk_hex).map_err(|e| WorkspaceScmError::PqAttestationFailed {
                workspace_id: workspace_id.to_string(),
                reason: format!("invalid ML-DSA vk hex on '{}': {e}", commit.commit_id),
            })?;
        if vk_bytes.len() != ML_DSA_65_VK_BYTES {
            return Err(WorkspaceScmError::PqAttestationFailed {
                workspace_id: workspace_id.to_string(),
                reason: format!(
                    "invalid embedded ML-DSA-65 public key length {} on '{}'",
                    vk_bytes.len(),
                    commit.commit_id
                ),
            });
        }
        let computed_vk_sha = hex::encode(Sha256::digest(&vk_bytes));
        if !ct_eq(
            att.mldsa_vk_sha256.trim().to_ascii_lowercase().as_bytes(),
            computed_vk_sha.as_bytes(),
        ) {
            return Err(WorkspaceScmError::PqAttestationFailed {
                workspace_id: workspace_id.to_string(),
                reason: format!(
                    "mldsa_vk_sha256 digest mismatch on commit '{}'",
                    commit.commit_id
                ),
            });
        }
        if !ct_eq(&vk_bytes, pinned_vk_bytes) {
            return Err(WorkspaceScmError::PqAttestationFailed {
                workspace_id: workspace_id.to_string(),
                reason: format!(
                    "commit '{}' signed by unpinned/unexpected ML-DSA-65 public key (self-asserted signer rejected)",
                    commit.commit_id
                ),
            });
        }
        let sig_bytes = hex::decode(&att.mldsa_sig_hex).map_err(|e| {
            WorkspaceScmError::PqAttestationFailed {
                workspace_id: workspace_id.to_string(),
                reason: format!("invalid ML-DSA sig hex on '{}': {e}", commit.commit_id),
            }
        })?;
        let ok = verify_pq_signature(
            &vk_bytes,
            commit.commit_id.as_bytes(),
            WORKSPACE_COMMIT_SIGNING_CONTEXT,
            &sig_bytes,
        )
        .map_err(|e| WorkspaceScmError::PqAttestationFailed {
            workspace_id: workspace_id.to_string(),
            reason: format!("ML-DSA verification error on '{}': {e}", commit.commit_id),
        })?;
        if !ok {
            return Err(WorkspaceScmError::PqAttestationFailed {
                workspace_id: workspace_id.to_string(),
                reason: format!("ML-DSA signature invalid on commit '{}'", commit.commit_id),
            });
        }
        Ok(())
    }

    /// Walk the active branch from `HEAD` back to root, verifying every commit hash, every
    /// referenced encrypted blob digest, and every FIPS 204 `ML-DSA-65` commit attestation
    /// against the vault's **enrolled** PQ signer root (`identity/pq_root_v2.enc`) fail-closed
    /// (`§4.1` signer pinning).
    ///
    /// Fails closed if no PQ signer root is enrolled in the vault, if the active branch has zero
    /// commits, if any commit in the chain is unsigned, or if any commit's `mldsa_vk_hex` does
    /// not match the enrolled signer.
    pub fn verify_commit_chain(
        &self,
        workspace_id: &str,
    ) -> Result<CommitChainVerification, WorkspaceScmError> {
        self.ensure_active_key()?;
        validate_workspace_id(workspace_id)?;
        let pinned_vk = self.load_pinned_vault_verifying_key(workspace_id)?;
        self.verify_commit_chain_against_signer(workspace_id, &pinned_vk)
    }

    /// Walk the active branch from `HEAD` back to root, verifying every commit hash, every
    /// referenced encrypted blob digest, and every FIPS 204 `ML-DSA-65` signature against an
    /// explicit pinned `1,952 B` `expected_verifying_key` fail-closed (`§4.1` signer pinning).
    pub fn verify_commit_chain_against_signer(
        &self,
        workspace_id: &str,
        expected_verifying_key: &[u8],
    ) -> Result<CommitChainVerification, WorkspaceScmError> {
        self.ensure_active_key()?;
        validate_workspace_id(workspace_id)?;
        if expected_verifying_key.len() != ML_DSA_65_VK_BYTES {
            return Err(WorkspaceScmError::PqAttestationFailed {
                workspace_id: workspace_id.to_string(),
                reason: format!(
                    "expected_verifying_key must be {ML_DSA_65_VK_BYTES} bytes (got {})",
                    expected_verifying_key.len()
                ),
            });
        }
        self.recover_incomplete_rollbacks_if_present()?;
        let meta = self.load_meta(workspace_id)?;
        let branch = meta.active_branch.clone();
        let mut cursor = meta.branches.get(&branch).cloned().flatten();
        if cursor.is_none() {
            return Err(WorkspaceScmError::PqAttestationFailed {
                workspace_id: workspace_id.to_string(),
                reason: format!(
                    "verified commit chain requires at least one PQ-signed commit on branch '{branch}', but branch is unborn"
                ),
            });
        }
        let mut seen = HashSet::new();
        let mut commits_checked = 0usize;
        let mut pq_signed_commits = 0usize;

        while let Some(cid) = cursor {
            if !seen.insert(cid.clone()) || commits_checked >= MAX_LOG_DEPTH {
                return Err(WorkspaceScmError::PqAttestationFailed {
                    workspace_id: workspace_id.to_string(),
                    reason: "commit parent cycle or log depth exceeded".to_string(),
                });
            }
            let commit = self.load_commit(workspace_id, &cid)?;
            let recomputed = compute_commit_id(
                commit.schema_version,
                &commit.workspace_id,
                &commit.branch,
                commit.parent_commit_id.as_deref(),
                commit.sequence,
                commit.created_at_unix,
                &commit.message,
                &commit.tree,
                &commit.micro_app_checkpoints,
            );
            if recomputed != commit.commit_id {
                return Err(WorkspaceScmError::PqAttestationFailed {
                    workspace_id: workspace_id.to_string(),
                    reason: format!("commit '{cid}' content digest mismatch"),
                });
            }
            for entry in commit.tree.values() {
                let _ =
                    self.read_blob_bytes(workspace_id, &entry.sha256, Some(entry.size_bytes))?;
            }
            self.verify_commit_attestation_against_pinned_vk(
                workspace_id,
                &commit,
                expected_verifying_key,
            )?;
            pq_signed_commits += 1;
            commits_checked += 1;
            cursor = commit.parent_commit_id;
        }

        Ok(CommitChainVerification {
            workspace_id: workspace_id.to_string(),
            branch,
            commits_checked,
            pq_signed_commits,
            valid: true,
        })
    }

    /// Create a new branch pointing at the current active branch's head commit without switching.
    pub fn create_branch(
        &self,
        workspace_id: &str,
        branch_name: &str,
    ) -> Result<WorkspaceSummary, WorkspaceScmError> {
        self.ensure_active_key()?;
        validate_workspace_id(workspace_id)?;
        validate_branch_name(branch_name)?;
        self.ensure_no_pending_rollback_wal()?;
        let registry = self.load_registry()?;
        let meta = self.mutate_workspace_meta_cas(workspace_id, |meta| {
            if meta.branches.contains_key(branch_name) {
                return Err(WorkspaceScmError::BranchAlreadyExists {
                    workspace_id: workspace_id.to_string(),
                    branch: branch_name.to_string(),
                });
            }
            let current_head = meta.branches.get(&meta.active_branch).cloned().flatten();
            meta.branches.insert(branch_name.to_string(), current_head);
            meta.updated_at_unix = current_unix_secs();
            Ok((meta.clone(), true))
        })?;
        self.summarize_meta(&meta, registry.active_workspace_id.as_deref())
    }

    /// Switch to `branch_name`, failing with [`WorkspaceScmError::DirtyWorkingTree`] if uncommitted changes exist.
    ///
    /// Whenever the target branch's `HEAD` commit carries a `pq_attestation`, it is verified
    /// fail-closed against the vault's enrolled PQ signer root. For strict verified checkout
    /// requiring a PQ-signed target commit, call [`Self::switch_branch_verified`].
    pub fn switch_branch(
        &self,
        workspace_id: &str,
        branch_name: &str,
    ) -> Result<BranchOrRollbackOutcome, WorkspaceScmError> {
        self.switch_branch_inner(workspace_id, branch_name, false, None)
    }

    /// Switch to `branch_name`, requiring the target branch's `HEAD` commit to be present and
    /// signed by `expected_verifying_key` (or the vault's enrolled PQ signer root when `None`).
    pub fn switch_branch_verified(
        &self,
        workspace_id: &str,
        branch_name: &str,
        expected_verifying_key: Option<&[u8]>,
    ) -> Result<BranchOrRollbackOutcome, WorkspaceScmError> {
        self.switch_branch_inner(workspace_id, branch_name, true, expected_verifying_key)
    }

    fn switch_branch_inner(
        &self,
        workspace_id: &str,
        branch_name: &str,
        require_signed_pin: bool,
        expected_verifying_key: Option<&[u8]>,
    ) -> Result<BranchOrRollbackOutcome, WorkspaceScmError> {
        self.ensure_active_key()?;
        validate_workspace_id(workspace_id)?;
        validate_branch_name(branch_name)?;
        let _tx = self.vault.begin_whole_vault_transaction(true)?;
        self.ensure_no_pending_rollback_wal()?;
        let pinned_vk_owned = if require_signed_pin {
            match expected_verifying_key {
                Some(vk) => Some(vk.to_vec()),
                None => Some(self.load_pinned_vault_verifying_key(workspace_id)?),
            }
        } else {
            expected_verifying_key.map(|vk| vk.to_vec())
        };

        self.mutate_workspace_meta_cas(workspace_id, |meta| {
            let Some(target_head) = meta.branches.get(branch_name).cloned() else {
                return Err(WorkspaceScmError::BranchNotFound {
                    workspace_id: workspace_id.to_string(),
                    branch: branch_name.to_string(),
                });
            };

            if self.is_dirty(workspace_id, meta)? {
                return Err(WorkspaceScmError::DirtyWorkingTree {
                    workspace_id: workspace_id.to_string(),
                    branch: meta.active_branch.clone(),
                });
            }

            if require_signed_pin && target_head.is_none() {
                return Err(WorkspaceScmError::PqAttestationFailed {
                    workspace_id: workspace_id.to_string(),
                    reason: format!(
                        "verified checkout of branch '{branch_name}' requires a PQ-signed HEAD commit, but branch has no commits"
                    ),
                });
            }

            if branch_name == meta.active_branch && !require_signed_pin {
                return Ok((
                    BranchOrRollbackOutcome {
                        workspace_id: workspace_id.to_string(),
                        branch: meta.active_branch.clone(),
                        head_commit: target_head,
                        file_count: meta.working_files.len(),
                        restored_app_count: 0,
                    },
                    false,
                ));
            }

            let restored_tree = match &target_head {
                Some(cid) => {
                    let commit = self.load_commit(workspace_id, cid)?;
                    if let Some(ref pinned_vk) = pinned_vk_owned {
                        self.verify_commit_attestation_against_pinned_vk(
                            workspace_id,
                            &commit,
                            pinned_vk,
                        )?;
                    } else if commit.pq_attestation.is_some() {
                        let vault_vk = self.load_pinned_vault_verifying_key(workspace_id)?;
                        self.verify_commit_attestation_against_pinned_vk(
                            workspace_id,
                            &commit,
                            &vault_vk,
                        )?;
                    }
                    let mut filtered = BTreeMap::new();
                    for (path, entry) in commit.tree {
                        if is_ephemeral_workspace_path(&path) {
                            continue;
                        }
                        let _ = self.read_blob_bytes(
                            workspace_id,
                            &entry.sha256,
                            Some(entry.size_bytes),
                        )?;
                        filtered.insert(path, entry);
                    }
                    filtered
                }
                None => BTreeMap::new(),
            };

            let changed = meta.active_branch != branch_name || meta.working_files != restored_tree;
            meta.active_branch = branch_name.to_string();
            meta.working_files = restored_tree;
            meta.linked_app_ids
                .retain(|id| !is_ephemeral_only_app_id(id));
            if changed {
                meta.updated_at_unix = current_unix_secs();
            }

            Ok((
                BranchOrRollbackOutcome {
                    workspace_id: workspace_id.to_string(),
                    branch: meta.active_branch.clone(),
                    head_commit: target_head,
                    file_count: meta.working_files.len(),
                    restored_app_count: 0,
                },
                changed,
            ))
        })
    }

    /// Roll back `workspace_id`'s active branch and working tree (plus any linked Micro-App
    /// checkpoints) to `target_commit_or_branch` (`"HEAD"`, branch name, full 64-char hex commit ID,
    /// or unique `>= 7` hex prefix) using a durable encrypted pre-rollback Undo-WAL journal
    /// (`workspaces/<workspace_id>/_rollback_wal.enc`), automatic crash recovery, and
    /// error-propagating compensation under whole-vault and workspace advisory `flock`.
    ///
    /// Phase 1 verifies the target commit (including pinned signer verification whenever
    /// `pq_attestation` is attached), all file blobs, and all Micro-App checkpoint blobs, captures
    /// pre-rollback snapshots, and durably writes `_rollback_wal.enc` BEFORE mutating `meta.enc` or
    /// any Micro-App state in [`EncryptedVault`]. `_rollback_wal.enc` is unlinked only after all
    /// Phase 2 mutations commit cleanly (or after compensation restores and SHA-256-verifies all
    /// pre-rollback ciphertexts); any process crash mid-rollback is deterministically undone on
    /// the next [`Self::recover_incomplete_rollbacks`] or workspace access. For strict verified
    /// rollback requiring a PQ-signed target commit, call [`Self::rollback_verified`].
    pub fn rollback(
        &self,
        workspace_id: &str,
        target_commit_or_branch: &str,
    ) -> Result<BranchOrRollbackOutcome, WorkspaceScmError> {
        self.rollback_with_wal_status(workspace_id, target_commit_or_branch)
            .result
    }

    /// Roll back `workspace_id` to `target_commit_or_branch` and return a full
    /// [`RollbackAttemptReport`] indicating whether Phase 1c wrote `_rollback_wal.enc`
    /// (`wal_persisted`) and whether `_rollback_wal.enc` remains pending on disk (`recovery_pending`).
    pub fn rollback_with_wal_status(
        &self,
        workspace_id: &str,
        target_commit_or_branch: &str,
    ) -> RollbackAttemptReport {
        self.rollback_inner_report(workspace_id, target_commit_or_branch, false, None)
    }

    /// Roll back `workspace_id` to `target_commit_or_branch` using the durable encrypted
    /// pre-rollback Undo-WAL journal (`_rollback_wal.enc`) and error-propagating compensation under
    /// advisory `flock`, requiring the target commit to carry a valid `ML-DSA-65` signature matching
    /// `expected_verifying_key` (or the vault's enrolled PQ signer root when `None`).
    pub fn rollback_verified(
        &self,
        workspace_id: &str,
        target_commit_or_branch: &str,
        expected_verifying_key: Option<&[u8]>,
    ) -> Result<BranchOrRollbackOutcome, WorkspaceScmError> {
        self.rollback_inner_report(
            workspace_id,
            target_commit_or_branch,
            true,
            expected_verifying_key,
        )
        .result
    }

    /// Returns `true` when one or more workspaces currently have an unrecovered `_rollback_wal.enc`
    /// undo journal on disk.
    pub fn has_pending_rollback_wal(&self) -> Result<bool, WorkspaceScmError> {
        self.ensure_active_key()?;
        self.has_any_pending_rollback_wal()
    }

    fn ensure_no_pending_rollback_wal(&self) -> Result<(), WorkspaceScmError> {
        if self.has_any_pending_rollback_wal()? {
            return Err(WorkspaceScmError::RollbackRecoveryPending {
                detail: "one or more workspace _rollback_wal.enc journals require recovery before new mutations can proceed".to_string(),
            });
        }
        Ok(())
    }

    /// Scan `<vault_root>/workspaces/*/_rollback_wal.enc` under an exclusive whole-vault
    /// transaction and deterministically undo any incomplete or crashed workspace rollbacks.
    ///
    /// Performs a two-pass validation and restoration of `meta.enc` plus every linked Micro-App's
    /// `bundle.enc`, `data.enc`, and snapshot directory, verifying all on-disk SHA-256 digests
    /// against the WAL's authenticated pre-rollback ciphertexts before unlinking
    /// `_rollback_wal.enc`. Returns the number of workspaces recovered.
    pub fn recover_incomplete_rollbacks(&self) -> Result<usize, WorkspaceScmError> {
        self.ensure_active_key()?;
        let _tx = self.vault.begin_whole_vault_transaction(true)?;
        self.recover_incomplete_rollbacks_locked()
    }

    fn rollback_inner_report(
        &self,
        workspace_id: &str,
        target_commit_or_branch: &str,
        require_signed_pin: bool,
        expected_verifying_key: Option<&[u8]>,
    ) -> RollbackAttemptReport {
        self.rollback_inner_report_with_hooks(
            workspace_id,
            target_commit_or_branch,
            require_signed_pin,
            expected_verifying_key,
            |envelope, data| {
                #[cfg(test)]
                {
                    let fault_match = test_scm_rollback_restore_fault_app_hook()
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .as_deref()
                        .is_some_and(|id| id == envelope.bundle.id);
                    if fault_match {
                        return Err(VaultError::Io {
                            path: format!("apps/{}/bundle.enc", envelope.bundle.id),
                            reason: "simulated linked-app checkpoint restore failure".to_string(),
                        });
                    }
                }
                self.vault
                    .restore_checkpoint_bundle_and_data(envelope, data)
            },
            |ws_id| {
                #[cfg(test)]
                {
                    let fault_match = test_scm_rollback_unlink_fault_ws_hook()
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .as_deref()
                        .is_some_and(|id| id == ws_id);
                    if fault_match {
                        return Err(VaultError::Io {
                            path: self.rollback_wal_path(ws_id).display().to_string(),
                            reason: "simulated rollback WAL unlink failure".to_string(),
                        }
                        .into());
                    }
                }
                self.unlink_rollback_wal(ws_id)
            },
        )
    }

    #[cfg(test)]
    fn rollback_inner_with_restore_fn<F>(
        &self,
        workspace_id: &str,
        target_commit_or_branch: &str,
        require_signed_pin: bool,
        expected_verifying_key: Option<&[u8]>,
        restore_fn: F,
    ) -> Result<BranchOrRollbackOutcome, WorkspaceScmError>
    where
        F: FnMut(&StoredBundleEnvelope, &MicroAppDataStore) -> Result<(), VaultError>,
    {
        self.rollback_inner_report_with_hooks(
            workspace_id,
            target_commit_or_branch,
            require_signed_pin,
            expected_verifying_key,
            restore_fn,
            |ws_id| self.unlink_rollback_wal(ws_id),
        )
        .result
    }

    /// Internal two-phase pre-validated rollback backed by a durable encrypted Undo-WAL
    /// (`_rollback_wal.enc`) with injectable checkpoint restorer, WAL unlinker, and
    /// post-WAL fencing telemetry (`wal_persisted` + `recovery_pending`) under whole-vault
    /// and workspace advisory `flock`.
    fn rollback_inner_report_with_hooks<F, U>(
        &self,
        workspace_id: &str,
        target_commit_or_branch: &str,
        require_signed_pin: bool,
        expected_verifying_key: Option<&[u8]>,
        mut restore_fn: F,
        mut unlink_wal_fn: U,
    ) -> RollbackAttemptReport
    where
        F: FnMut(&StoredBundleEnvelope, &MicroAppDataStore) -> Result<(), VaultError>,
        U: FnMut(&str) -> Result<(), WorkspaceScmError>,
    {
        let mut wal_persisted = false;
        let result: Result<BranchOrRollbackOutcome, WorkspaceScmError> = (|| {
            struct PreRollbackAppSnapshot {
                app_id: String,
                previous: Option<(
                    StoredBundleEnvelope,
                    MicroAppDataStore,
                    Vec<u8>,
                    Option<Vec<u8>>,
                    HashSet<String>,
                )>,
            }

            self.ensure_active_key()?;
            validate_workspace_id(workspace_id)?;

            // Hold a whole-vault exclusive transaction across recovery, WAL journaling, `meta.enc`,
            // and every linked-app restore so no concurrent reader or writer ever observes mixed state.
            let _tx = self.vault.begin_whole_vault_transaction(true)?;
            let pre_recovered = self.recover_incomplete_rollbacks_locked()?;
            if pre_recovered > 0 {
                wal_persisted = true;
            }
            let _ws_lock = self.lock_workspace_exclusive(workspace_id)?;

            let pinned_vk_owned = if require_signed_pin {
                match expected_verifying_key {
                    Some(vk) => Some(vk.to_vec()),
                    None => Some(self.load_pinned_vault_verifying_key(workspace_id)?),
                }
            } else {
                expected_verifying_key.map(|vk| vk.to_vec())
            };

            let meta_path = self.meta_path(workspace_id);
            let (mut meta, meta_cas) = self.load_meta_with_cas(workspace_id)?;
            let meta_raw_backup = read_regular_file_confined(self.vault.root_dir(), &meta_path)?;

            let target_cid =
                self.resolve_rollback_target(workspace_id, &meta, target_commit_or_branch)?;
            let commit = self.load_commit(workspace_id, &target_cid)?;
            if let Some(ref pinned_vk) = pinned_vk_owned {
                self.verify_commit_attestation_against_pinned_vk(workspace_id, &commit, pinned_vk)?;
            } else if commit.pq_attestation.is_some() {
                let vault_vk = self.load_pinned_vault_verifying_key(workspace_id)?;
                self.verify_commit_attestation_against_pinned_vk(workspace_id, &commit, &vault_vk)?;
            }

            // Phase 1a: Verify every referenced file blob before mutating workspace metadata.
            for (path, entry) in &commit.tree {
                if is_ephemeral_workspace_path(path) {
                    continue;
                }
                let _ =
                    self.read_blob_bytes(workspace_id, &entry.sha256, Some(entry.size_bytes))?;
            }

            // Phase 1b: Pre-validate every linked Micro-App checkpoint AND snapshot pre-rollback app state
            // before mutating `meta.enc` or any linked Micro-App on disk.
            let mut decoded_checkpoints = Vec::with_capacity(commit.micro_app_checkpoints.len());
            let mut pre_app_snapshots = Vec::with_capacity(commit.micro_app_checkpoints.len());
            for (app_id, cp) in &commit.micro_app_checkpoints {
                if is_ephemeral_only_app_id(app_id) {
                    continue;
                }
                let env_bytes = self.read_blob_bytes(workspace_id, &cp.bundle_blob_sha256, None)?;
                let envelope: StoredBundleEnvelope = serde_json::from_slice(&env_bytes)?;
                let data_bytes = self.read_blob_bytes(workspace_id, &cp.data_blob_sha256, None)?;
                let data: MicroAppDataStore = serde_json::from_slice(&data_bytes)?;
                if envelope.bundle.id != *app_id || data.app_id != *app_id {
                    return Err(VaultError::TamperDetected {
                        artifact: format!("{workspace_id}/commits/{target_cid}.enc"),
                        reason: format!(
                            "checkpoint app_id mismatch for '{app_id}' (bundle='{}', data='{}')",
                            envelope.bundle.id, data.app_id
                        ),
                    }
                    .into());
                }
                if is_ephemeral_only_app_id(&envelope.bundle.id)
                    || is_ephemeral_only_app_id(&data.app_id)
                {
                    continue;
                }
                prevalidate_checkpoint_envelope_and_data(
                    workspace_id,
                    &target_cid,
                    app_id,
                    &envelope,
                    &data,
                )?;

                let app_dir = self.vault.app_dir(app_id)?;
                let previous = match self.vault.load_bundle_envelope(app_id) {
                    Ok(prev_env) => {
                        let prev_data = self.vault.load_data(app_id)?;
                        let raw_bundle = read_regular_file_confined(
                            self.vault.root_dir(),
                            &app_dir.join("bundle.enc"),
                        )?;
                        let data_path = app_dir.join("data.enc");
                        let raw_data = if confined_path_exists(self.vault.root_dir(), &data_path)? {
                            Some(read_regular_file_confined(
                                self.vault.root_dir(),
                                &data_path,
                            )?)
                        } else {
                            None
                        };
                        let snap_dir = app_dir.join("snapshots");
                        let mut existing_snaps = HashSet::new();
                        if confined_path_exists(self.vault.root_dir(), &snap_dir)? {
                            for entry in read_dir_confined(self.vault.root_dir(), &snap_dir)? {
                                let entry = entry.map_err(|e| VaultError::Io {
                                    path: snap_dir.display().to_string(),
                                    reason: e.to_string(),
                                })?;
                                if let Some(name) = entry.file_name().to_str() {
                                    existing_snaps.insert(name.to_string());
                                }
                            }
                        }
                        Some((prev_env, prev_data, raw_bundle, raw_data, existing_snaps))
                    }
                    Err(VaultError::AppNotFound { .. }) => None,
                    Err(other) => return Err(other.into()),
                };

                pre_app_snapshots.push(PreRollbackAppSnapshot {
                    app_id: app_id.clone(),
                    previous,
                });
                decoded_checkpoints.push((envelope, data));
            }

            // Phase 1c: Persist durable encrypted pre-rollback Undo-WAL (`_rollback_wal.enc`) BEFORE
            // Phase 2 mutates `meta.enc` or any linked Micro-App's `bundle.enc` / `data.enc`.
            let wal_apps: Vec<ScmRollbackWalAppEntry> = pre_app_snapshots
                .iter()
                .map(|snap| match &snap.previous {
                    None => ScmRollbackWalAppEntry {
                        app_id: snap.app_id.clone(),
                        existed_before: false,
                        raw_bundle_cipher: None,
                        raw_bundle_sha256: None,
                        raw_data_cipher: None,
                        raw_data_sha256: None,
                        existing_snapshot_names: Vec::new(),
                    },
                    Some((_prev_env, _prev_data, raw_bundle, raw_data, existing_snaps)) => {
                        let mut snap_names: Vec<String> = existing_snaps.iter().cloned().collect();
                        snap_names.sort();
                        ScmRollbackWalAppEntry {
                            app_id: snap.app_id.clone(),
                            existed_before: true,
                            raw_bundle_sha256: Some(hex::encode(Sha256::digest(raw_bundle))),
                            raw_bundle_cipher: Some(raw_bundle.clone()),
                            raw_data_sha256: raw_data
                                .as_ref()
                                .map(|d| hex::encode(Sha256::digest(d))),
                            raw_data_cipher: raw_data.clone(),
                            existing_snapshot_names: snap_names,
                        }
                    }
                })
                .collect();
            let undo_wal = ScmRollbackUndoWal {
                schema_version: ROLLBACK_WAL_SCHEMA_VERSION,
                workspace_id: workspace_id.to_string(),
                target_commit_id: commit.commit_id.clone(),
                pre_meta_sha256: hex::encode(Sha256::digest(&meta_raw_backup)),
                pre_meta_cipher: meta_raw_backup.clone(),
                apps: wal_apps,
                created_at_unix: current_unix_secs(),
            };
            let wal_plain = Zeroizing::new(serde_json::to_vec(&undo_wal)?);
            let wal_cipher =
                self.vault
                    .encrypt_bytes(workspace_id, ROLLBACK_WAL_AAD_KIND, &wal_plain)?;
            let wal_path = self.rollback_wal_path(workspace_id);
            atomic_write_file_confined(self.vault.root_dir(), &wal_path, &wal_cipher)?;
            wal_persisted = true;

            // Phase 2: Commit `meta.enc` and apply all pre-validated linked Micro-App checkpoints.
            let active_branch = meta.active_branch.clone();
            meta.working_files = commit
                .tree
                .into_iter()
                .filter(|(path, _)| !is_ephemeral_workspace_path(path))
                .collect();
            meta.linked_app_ids
                .retain(|id| !is_ephemeral_only_app_id(id));
            meta.branches
                .insert(active_branch.clone(), Some(commit.commit_id.clone()));
            meta.updated_at_unix = current_unix_secs();

            let outcome = BranchOrRollbackOutcome {
                workspace_id: workspace_id.to_string(),
                branch: active_branch,
                head_commit: Some(commit.commit_id),
                file_count: meta.working_files.len(),
                restored_app_count: decoded_checkpoints.len(),
            };
            self.save_meta_cas(workspace_id, &mut meta, &meta_cas)?;

            for (idx, (envelope, data)) in decoded_checkpoints.iter().enumerate() {
                if let Err(restore_err) = restore_fn(envelope, data) {
                    let mut compensation_errors: Vec<String> = Vec::new();
                    for snap in pre_app_snapshots[..=idx].iter().rev() {
                        match &snap.previous {
                            None => match self.vault.app_dir(&snap.app_id) {
                                Ok(app_dir) => {
                                    match confined_path_exists(self.vault.root_dir(), &app_dir) {
                                        Ok(true) => {
                                            if let Err(e) = self.vault.delete_app(&snap.app_id) {
                                                compensation_errors.push(format!(
                                                    "delete newly created app '{}': {e}",
                                                    snap.app_id
                                                ));
                                            }
                                        }
                                        Ok(false) => {}
                                        Err(e) => {
                                            compensation_errors.push(format!(
                                                "check app dir '{}' during delete compensation: {e}",
                                                snap.app_id
                                            ));
                                        }
                                    }
                                }
                                Err(e) => {
                                    compensation_errors.push(format!(
                                        "resolve app dir '{}' during delete compensation: {e}",
                                        snap.app_id
                                    ));
                                }
                            },
                            Some((prev_env, prev_data, raw_bundle, raw_data, existing_snaps)) => {
                                if let Err(e) = self
                                    .vault
                                    .restore_checkpoint_bundle_and_data(prev_env, prev_data)
                                {
                                    compensation_errors.push(format!(
                                        "restore_checkpoint_bundle_and_data for '{}': {e}",
                                        snap.app_id
                                    ));
                                }
                                match self.vault.app_dir(&snap.app_id) {
                                    Ok(app_dir) => {
                                        if let Err(e) = atomic_write_file_confined(
                                            self.vault.root_dir(),
                                            &app_dir.join("bundle.enc"),
                                            raw_bundle,
                                        ) {
                                            compensation_errors.push(format!(
                                                "restore bundle.enc for '{}': {e}",
                                                snap.app_id
                                            ));
                                        }
                                        let data_path = app_dir.join("data.enc");
                                        match raw_data {
                                            Some(raw_d) => {
                                                if let Err(e) = atomic_write_file_confined(
                                                    self.vault.root_dir(),
                                                    &data_path,
                                                    raw_d,
                                                ) {
                                                    compensation_errors.push(format!(
                                                        "restore data.enc for '{}': {e}",
                                                        snap.app_id
                                                    ));
                                                }
                                            }
                                            None => match verify_confined_path_no_symlinks(
                                                self.vault.root_dir(),
                                                &data_path,
                                                false,
                                            ) {
                                                Ok(()) => {
                                                    if let Err(e) = std::fs::remove_file(&data_path)
                                                    {
                                                        if e.kind() != std::io::ErrorKind::NotFound
                                                        {
                                                            compensation_errors.push(format!(
                                                                "remove newly created data.enc for '{}': {e}",
                                                                snap.app_id
                                                            ));
                                                        }
                                                    }
                                                }
                                                Err(e) => {
                                                    compensation_errors.push(format!(
                                                        "verify data.enc path for '{}': {e}",
                                                        snap.app_id
                                                    ));
                                                }
                                            },
                                        }
                                        let snap_dir = app_dir.join("snapshots");
                                        match confined_path_exists(self.vault.root_dir(), &snap_dir)
                                        {
                                            Ok(true) => {
                                                match read_dir_confined(
                                                    self.vault.root_dir(),
                                                    &snap_dir,
                                                ) {
                                                    Ok(entries) => {
                                                        for entry_res in entries {
                                                            match entry_res {
                                                                Ok(entry) => {
                                                                    if let Some(name) =
                                                                        entry.file_name().to_str()
                                                                    {
                                                                        if !existing_snaps
                                                                            .contains(name)
                                                                        {
                                                                            let p = entry.path();
                                                                            match verify_confined_path_no_symlinks(
                                                                                self.vault.root_dir(),
                                                                                &p,
                                                                                false,
                                                                            ) {
                                                                                Ok(()) => {
                                                                                    if let Err(e) =
                                                                                        std::fs::remove_file(&p)
                                                                                    {
                                                                                        if e.kind()
                                                                                            != std::io::ErrorKind::NotFound
                                                                                        {
                                                                                            compensation_errors.push(format!(
                                                                                                "remove snapshot '{}' for '{}': {e}",
                                                                                                p.display(),
                                                                                                snap.app_id
                                                                                            ));
                                                                                        }
                                                                                    }
                                                                                }
                                                                                Err(e) => {
                                                                                    compensation_errors.push(format!(
                                                                                        "verify snapshot '{}' for '{}': {e}",
                                                                                        p.display(),
                                                                                        snap.app_id
                                                                                    ));
                                                                                }
                                                                            }
                                                                        }
                                                                    }
                                                                }
                                                                Err(e) => {
                                                                    compensation_errors.push(
                                                                        format!(
                                                                            "iterate snapshots dir for '{}': {e}",
                                                                            snap.app_id
                                                                        ),
                                                                    );
                                                                }
                                                            }
                                                        }
                                                    }
                                                    Err(e) => {
                                                        compensation_errors.push(format!(
                                                            "read snapshots dir for '{}': {e}",
                                                            snap.app_id
                                                        ));
                                                    }
                                                }
                                            }
                                            Ok(false) => {}
                                            Err(e) => {
                                                compensation_errors.push(format!(
                                                    "check snapshots dir for '{}': {e}",
                                                    snap.app_id
                                                ));
                                            }
                                        }
                                    }
                                    Err(e) => {
                                        compensation_errors.push(format!(
                                            "resolve app dir '{}' during restore compensation: {e}",
                                            snap.app_id
                                        ));
                                    }
                                }
                            }
                        }
                    }
                    if let Err(e) = atomic_write_file_confined(
                        self.vault.root_dir(),
                        &meta_path,
                        &meta_raw_backup,
                    ) {
                        compensation_errors.push(format!(
                            "restore workspace meta.enc backup '{}': {e}",
                            meta_path.display()
                        ));
                    }
                    if compensation_errors.is_empty() {
                        if let Err(e) = self.verify_undo_wal_post_restore(&undo_wal) {
                            compensation_errors.push(format!(
                                "post-compensation SHA-256 verification failed: {e}"
                            ));
                        }
                    }
                    // Rule-5 ordering: NEVER delete `_rollback_wal.enc` if any compensation or
                    // post-compensation digest verification failed, so startup/open recovery can
                    // deterministically finish restoring pre-rollback state!
                    if !compensation_errors.is_empty() {
                        return Err(WorkspaceScmError::RollbackCompensationFailed {
                            primary: restore_err.to_string(),
                            compensation_errors,
                        });
                    }
                    if let Err(e) = unlink_wal_fn(workspace_id) {
                        return Err(WorkspaceScmError::RollbackCompensationFailed {
                            primary: restore_err.to_string(),
                            compensation_errors: vec![format!(
                                "unlink rollback WAL '{}': {e}",
                                wal_path.display()
                            )],
                        });
                    }
                    return Err(restore_err.into());
                }
            }

            // Phase 3: All `meta.enc` and linked Micro-App checkpoint mutations succeeded; unlink WAL.
            unlink_wal_fn(workspace_id)?;
            Ok(outcome)
        })();

        let recovery_pending = self.has_any_pending_rollback_wal().unwrap_or(wal_persisted);
        RollbackAttemptReport {
            wal_persisted,
            recovery_pending,
            result,
        }
    }

    /// Return the active branch's commit history (newest-first) for `workspace_id`.
    ///
    /// Reports `pq_signed == true` ONLY when a commit carries an `ML-DSA-65` attestation that
    /// cryptographically verifies against the vault's enrolled PQ signer root.
    pub fn log(&self, workspace_id: &str) -> Result<Vec<CommitLogEntry>, WorkspaceScmError> {
        self.ensure_active_key()?;
        validate_workspace_id(workspace_id)?;
        self.recover_incomplete_rollbacks_if_present()?;
        let meta = self.load_meta(workspace_id)?;
        let enrolled_vk_opt = self.load_pinned_vault_verifying_key(workspace_id).ok();
        let mut cursor = meta.branches.get(&meta.active_branch).cloned().flatten();
        let mut out = Vec::new();
        let mut visited = HashSet::new();

        while let Some(cid) = cursor {
            if out.len() >= MAX_LOG_DEPTH || !visited.insert(cid.clone()) {
                return Err(VaultError::TamperDetected {
                    artifact: format!("{workspace_id}/log"),
                    reason: "commit parent chain exceeded depth cap or formed a cycle".to_string(),
                }
                .into());
            }
            let commit = self.load_commit(workspace_id, &cid)?;
            cursor = commit.parent_commit_id.clone();
            let verified_pinned = match (&commit.pq_attestation, &enrolled_vk_opt) {
                (Some(_), Some(pinned_vk)) => self
                    .verify_commit_attestation_against_pinned_vk(workspace_id, &commit, pinned_vk)
                    .is_ok(),
                _ => false,
            };
            let (pq_signed, pq_alg, pq_signer_fingerprint_hex) = match commit.pq_attestation {
                Some(att) if verified_pinned => {
                    (true, Some(att.alg), Some(att.signer_fingerprint_hex))
                }
                _ => (false, None, None),
            };
            out.push(CommitLogEntry {
                commit_id: commit.commit_id,
                parent_commit_id: commit.parent_commit_id,
                branch: commit.branch,
                message: commit.message,
                file_count: commit.tree.len(),
                checkpointed_apps: commit.micro_app_checkpoints.keys().cloned().collect(),
                created_at_unix: commit.created_at_unix,
                pq_signed,
                pq_alg,
                pq_signer_fingerprint_hex,
            });
        }
        Ok(out)
    }

    /// Return the active branch name for `workspace_id`.
    pub fn active_branch(&self, workspace_id: &str) -> Result<String, WorkspaceScmError> {
        self.ensure_active_key()?;
        validate_workspace_id(workspace_id)?;
        self.recover_incomplete_rollbacks_if_present()?;
        Ok(self.load_meta(workspace_id)?.active_branch)
    }

    fn rollback_wal_path(&self, workspace_id: &str) -> PathBuf {
        self.workspace_dir(workspace_id).join(ROLLBACK_WAL_FILENAME)
    }

    fn unlink_rollback_wal(&self, workspace_id: &str) -> Result<(), WorkspaceScmError> {
        let wal_path = self.rollback_wal_path(workspace_id);
        verify_confined_path_no_symlinks(self.vault.root_dir(), &wal_path, false)?;
        match std::fs::remove_file(&wal_path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(VaultError::Io {
                    path: wal_path.display().to_string(),
                    reason: format!("failed unlinking rollback WAL: {e}"),
                }
                .into());
            }
        }
        sync_dir_path_nofollow(&self.workspace_dir(workspace_id))?;
        Ok(())
    }

    fn has_any_pending_rollback_wal(&self) -> Result<bool, WorkspaceScmError> {
        let root = self.vault.root_dir();
        let ws_root = self.workspaces_root();
        if !confined_path_exists(root, &ws_root)? {
            return Ok(false);
        }
        for entry in read_dir_confined(root, &ws_root)? {
            let entry = entry.map_err(|e| VaultError::Io {
                path: ws_root.display().to_string(),
                reason: e.to_string(),
            })?;
            let Some(ws_id) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            if validate_workspace_id(&ws_id).is_err() {
                continue;
            }
            let wal_path = self.rollback_wal_path(&ws_id);
            if confined_path_exists(root, &wal_path)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn recover_incomplete_rollbacks_if_present(&self) -> Result<(), WorkspaceScmError> {
        if self.has_any_pending_rollback_wal()? {
            let _ = self.recover_incomplete_rollbacks()?;
        }
        Ok(())
    }

    fn verify_undo_wal_post_restore(
        &self,
        wal: &ScmRollbackUndoWal,
    ) -> Result<(), WorkspaceScmError> {
        let root = self.vault.root_dir();
        let meta_path = self.meta_path(&wal.workspace_id);
        let disk_meta = read_regular_file_confined(root, &meta_path)?;
        let disk_meta_sha = hex::encode(Sha256::digest(&disk_meta));
        if !ct_eq(disk_meta_sha.as_bytes(), wal.pre_meta_sha256.as_bytes()) {
            return Err(VaultError::TamperDetected {
                artifact: format!("workspaces/{}/meta.enc", wal.workspace_id),
                reason: format!(
                    "post-recovery meta.enc SHA-256 mismatch (expected {}, got {disk_meta_sha})",
                    wal.pre_meta_sha256
                ),
            }
            .into());
        }
        for app_entry in &wal.apps {
            let app_dir = self.vault.app_dir(&app_entry.app_id)?;
            if !app_entry.existed_before {
                if confined_path_exists(root, &app_dir)? {
                    return Err(VaultError::Io {
                        path: app_dir.display().to_string(),
                        reason: format!(
                            "newly created app '{}' still exists after rollback recovery",
                            app_entry.app_id
                        ),
                    }
                    .into());
                }
            } else {
                let Some(ref exp_bundle_sha) = app_entry.raw_bundle_sha256 else {
                    return Err(VaultError::TamperDetected {
                        artifact: format!(
                            "workspaces/{}/{ROLLBACK_WAL_FILENAME}",
                            wal.workspace_id
                        ),
                        reason: format!(
                            "missing raw_bundle_sha256 for existing app '{}'",
                            app_entry.app_id
                        ),
                    }
                    .into());
                };
                let bundle_path = app_dir.join("bundle.enc");
                let disk_bundle = read_regular_file_confined(root, &bundle_path)?;
                let disk_bundle_sha = hex::encode(Sha256::digest(&disk_bundle));
                if !ct_eq(disk_bundle_sha.as_bytes(), exp_bundle_sha.as_bytes()) {
                    return Err(VaultError::TamperDetected {
                        artifact: format!("apps/{}/bundle.enc", app_entry.app_id),
                        reason: format!(
                            "post-recovery bundle.enc SHA-256 mismatch (expected {exp_bundle_sha}, got {disk_bundle_sha})"
                        ),
                    }
                    .into());
                }
                let data_path = app_dir.join("data.enc");
                match &app_entry.raw_data_sha256 {
                    Some(exp_data_sha) => {
                        let disk_data = read_regular_file_confined(root, &data_path)?;
                        let disk_data_sha = hex::encode(Sha256::digest(&disk_data));
                        if !ct_eq(disk_data_sha.as_bytes(), exp_data_sha.as_bytes()) {
                            return Err(VaultError::TamperDetected {
                                artifact: format!("apps/{}/data.enc", app_entry.app_id),
                                reason: format!(
                                    "post-recovery data.enc SHA-256 mismatch (expected {exp_data_sha}, got {disk_data_sha})"
                                ),
                            }
                            .into());
                        }
                    }
                    None => {
                        if confined_path_exists(root, &data_path)? {
                            return Err(VaultError::Io {
                                path: data_path.display().to_string(),
                                reason: format!(
                                    "newly created data.enc for '{}' still exists after rollback recovery",
                                    app_entry.app_id
                                ),
                            }
                            .into());
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn recover_incomplete_rollbacks_locked(&self) -> Result<usize, WorkspaceScmError> {
        let root = self.vault.root_dir();
        let ws_root = self.workspaces_root();
        if !confined_path_exists(root, &ws_root)? {
            return Ok(0);
        }

        let mut pending_ws_ids = Vec::new();
        for entry in read_dir_confined(root, &ws_root)? {
            let entry = entry.map_err(|e| VaultError::Io {
                path: ws_root.display().to_string(),
                reason: e.to_string(),
            })?;
            let Some(ws_id) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            if validate_workspace_id(&ws_id).is_err() {
                continue;
            }
            let ws_dir = entry.path();
            verify_confined_path_no_symlinks(root, &ws_dir, false)?;
            if !ws_dir.is_dir() {
                continue;
            }
            if confined_path_exists(root, &self.rollback_wal_path(&ws_id))? {
                pending_ws_ids.push(ws_id);
            }
        }
        if pending_ws_ids.is_empty() {
            return Ok(0);
        }
        pending_ws_ids.sort();

        let mut recovered = 0usize;
        for ws_id in pending_ws_ids {
            let _ws_lock = self.lock_workspace_exclusive(&ws_id)?;
            let wal_path = self.rollback_wal_path(&ws_id);
            if !confined_path_exists(root, &wal_path)? {
                continue;
            }
            let wal_label = format!("workspaces/{ws_id}/{ROLLBACK_WAL_FILENAME}");

            // Pass 1: Decrypt, authenticate AAD, and validate every pre-rollback ciphertext &
            // SHA-256 digest in the WAL BEFORE mutating any file on disk.
            let raw_wal = read_regular_file_confined(root, &wal_path)?;
            let plain_wal = Zeroizing::new(self.vault.decrypt_bytes(
                &ws_id,
                ROLLBACK_WAL_AAD_KIND,
                &raw_wal,
                &wal_label,
            )?);
            let wal: ScmRollbackUndoWal =
                serde_json::from_slice(&plain_wal).map_err(|e| VaultError::TamperDetected {
                    artifact: wal_label.clone(),
                    reason: format!("corrupt rollback WAL JSON: {e}"),
                })?;
            if wal.schema_version != ROLLBACK_WAL_SCHEMA_VERSION || wal.workspace_id != ws_id {
                return Err(VaultError::TamperDetected {
                    artifact: wal_label,
                    reason: format!(
                        "rollback WAL workspace_id '{}' or schema_version {} mismatch",
                        wal.workspace_id, wal.schema_version
                    ),
                }
                .into());
            }
            if !is_sha256_hex(&wal.pre_meta_sha256)
                || !ct_eq(
                    hex::encode(Sha256::digest(&wal.pre_meta_cipher)).as_bytes(),
                    wal.pre_meta_sha256.as_bytes(),
                )
            {
                return Err(VaultError::TamperDetected {
                    artifact: wal_label,
                    reason: "pre_meta_cipher SHA-256 mismatch in rollback WAL".to_string(),
                }
                .into());
            }
            let meta_label = format!("workspaces/{ws_id}/meta.enc");
            let meta_plain = Zeroizing::new(self.vault.decrypt_scoped_bytes(
                &meta_aad(&ws_id),
                &wal.pre_meta_cipher,
                &meta_label,
            )?);
            let parsed_meta: WorkspaceMeta =
                serde_json::from_slice(&meta_plain).map_err(|e| VaultError::TamperDetected {
                    artifact: wal_label.clone(),
                    reason: format!("invalid pre_meta_cipher payload in rollback WAL: {e}"),
                })?;
            if parsed_meta.schema_version != WORKSPACE_SCHEMA_VERSION
                || parsed_meta.workspace_id != ws_id
            {
                return Err(VaultError::TamperDetected {
                    artifact: wal_label,
                    reason: "pre_meta_cipher workspace_id or schema_version mismatch".to_string(),
                }
                .into());
            }

            for app_entry in &wal.apps {
                validate_app_id(&app_entry.app_id).map_err(VaultError::from)?;
                if is_ephemeral_only_app_id(&app_entry.app_id) {
                    return Err(VaultError::TamperDetected {
                        artifact: wal_label,
                        reason: format!(
                            "ephemeral-only app '{}' forbidden in rollback WAL",
                            app_entry.app_id
                        ),
                    }
                    .into());
                }
                let app_dir = self.vault.app_dir(&app_entry.app_id)?;
                verify_confined_path_no_symlinks(root, &app_dir, true)?;
                if !app_entry.existed_before {
                    if app_entry.raw_bundle_cipher.is_some()
                        || app_entry.raw_bundle_sha256.is_some()
                        || app_entry.raw_data_cipher.is_some()
                        || app_entry.raw_data_sha256.is_some()
                    {
                        return Err(VaultError::TamperDetected {
                            artifact: wal_label,
                            reason: format!(
                                "non-existent pre-rollback app '{}' carries unexpected ciphertexts",
                                app_entry.app_id
                            ),
                        }
                        .into());
                    }
                } else {
                    let (Some(ref raw_b), Some(ref sha_b)) =
                        (&app_entry.raw_bundle_cipher, &app_entry.raw_bundle_sha256)
                    else {
                        return Err(VaultError::TamperDetected {
                            artifact: wal_label,
                            reason: format!(
                                "existing pre-rollback app '{}' missing bundle ciphertext/digest",
                                app_entry.app_id
                            ),
                        }
                        .into());
                    };
                    if !is_sha256_hex(sha_b)
                        || !ct_eq(
                            hex::encode(Sha256::digest(raw_b)).as_bytes(),
                            sha_b.as_bytes(),
                        )
                    {
                        return Err(VaultError::TamperDetected {
                            artifact: wal_label,
                            reason: format!(
                                "raw_bundle_cipher SHA-256 mismatch for '{}' in rollback WAL",
                                app_entry.app_id
                            ),
                        }
                        .into());
                    }
                    let _ = Zeroizing::new(self.vault.decrypt_bytes(
                        &app_entry.app_id,
                        "bundle",
                        raw_b,
                        &format!("apps/{}/bundle.enc", app_entry.app_id),
                    )?);

                    match (&app_entry.raw_data_cipher, &app_entry.raw_data_sha256) {
                        (Some(raw_d), Some(sha_d)) => {
                            if !is_sha256_hex(sha_d)
                                || !ct_eq(
                                    hex::encode(Sha256::digest(raw_d)).as_bytes(),
                                    sha_d.as_bytes(),
                                )
                            {
                                return Err(VaultError::TamperDetected {
                                    artifact: wal_label,
                                    reason: format!(
                                        "raw_data_cipher SHA-256 mismatch for '{}' in rollback WAL",
                                        app_entry.app_id
                                    ),
                                }
                                .into());
                            }
                            let _ = Zeroizing::new(self.vault.decrypt_bytes(
                                &app_entry.app_id,
                                "data",
                                raw_d,
                                &format!("apps/{}/data.enc", app_entry.app_id),
                            )?);
                        }
                        (None, None) => {}
                        _ => {
                            return Err(VaultError::TamperDetected {
                                artifact: wal_label,
                                reason: format!(
                                    "inconsistent raw_data_cipher / raw_data_sha256 for '{}' in rollback WAL",
                                    app_entry.app_id
                                ),
                            }
                            .into());
                        }
                    }
                }
            }

            // Pass 2: Restore all linked apps (`bundle.enc`, `data.enc`, snapshots) + `meta.enc`,
            // verify on-disk SHA-256 digests, and ONLY THEN unlink `_rollback_wal.enc`.
            for app_entry in &wal.apps {
                let app_dir = self.vault.app_dir(&app_entry.app_id)?;
                if !app_entry.existed_before {
                    if confined_path_exists(root, &app_dir)? {
                        self.vault.delete_app(&app_entry.app_id)?;
                    }
                } else {
                    ensure_private_dir_confined(root, &app_dir)?;
                    let raw_b = app_entry
                        .raw_bundle_cipher
                        .as_ref()
                        .expect("validated in Pass 1");
                    atomic_write_file_confined(root, &app_dir.join("bundle.enc"), raw_b)?;
                    let data_path = app_dir.join("data.enc");
                    match &app_entry.raw_data_cipher {
                        Some(raw_d) => {
                            atomic_write_file_confined(root, &data_path, raw_d)?;
                        }
                        None => {
                            verify_confined_path_no_symlinks(root, &data_path, false)?;
                            match std::fs::remove_file(&data_path) {
                                Ok(()) => {
                                    sync_dir_path_nofollow(&app_dir)?;
                                }
                                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                                Err(e) => {
                                    return Err(VaultError::Io {
                                        path: data_path.display().to_string(),
                                        reason: format!(
                                            "failed removing newly created data.enc during WAL recovery: {e}"
                                        ),
                                    }
                                    .into());
                                }
                            }
                        }
                    }
                    let snap_dir = app_dir.join("snapshots");
                    if confined_path_exists(root, &snap_dir)? {
                        let existing_set: HashSet<&str> = app_entry
                            .existing_snapshot_names
                            .iter()
                            .map(String::as_str)
                            .collect();
                        let mut removed_any = false;
                        for snap_res in read_dir_confined(root, &snap_dir)? {
                            let snap_ent = snap_res.map_err(|e| VaultError::Io {
                                path: snap_dir.display().to_string(),
                                reason: e.to_string(),
                            })?;
                            if let Some(name) = snap_ent.file_name().to_str() {
                                if !existing_set.contains(name) {
                                    let p = snap_ent.path();
                                    verify_confined_path_no_symlinks(root, &p, false)?;
                                    match std::fs::remove_file(&p) {
                                        Ok(()) => {
                                            removed_any = true;
                                        }
                                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                                        Err(e) => {
                                            return Err(VaultError::Io {
                                                path: p.display().to_string(),
                                                reason: format!(
                                                    "failed removing newly created snapshot during WAL recovery: {e}"
                                                ),
                                            }
                                            .into());
                                        }
                                    }
                                }
                            }
                        }
                        if removed_any {
                            sync_dir_path_nofollow(&snap_dir)?;
                        }
                    }
                }
            }

            let meta_path = self.meta_path(&ws_id);
            atomic_write_file_confined(root, &meta_path, &wal.pre_meta_cipher)?;
            self.verify_undo_wal_post_restore(&wal)?;
            self.unlink_rollback_wal(&ws_id)?;
            recovered += 1;
        }

        Ok(recovered)
    }

    fn ensure_active_key(&self) -> Result<(), WorkspaceScmError> {
        if self.vault.is_key_zeroized() {
            return Err(VaultError::WeakKey.into());
        }
        Ok(())
    }

    fn workspaces_root(&self) -> PathBuf {
        self.vault.root_dir().join("workspaces")
    }

    fn index_path(&self) -> PathBuf {
        self.workspaces_root().join("index.enc")
    }

    fn workspace_dir(&self, workspace_id: &str) -> PathBuf {
        self.workspaces_root().join(workspace_id)
    }

    fn meta_path(&self, workspace_id: &str) -> PathBuf {
        self.workspace_dir(workspace_id).join("meta.enc")
    }

    fn blobs_dir(&self, workspace_id: &str) -> PathBuf {
        self.workspace_dir(workspace_id).join("blobs")
    }

    fn blob_path(&self, workspace_id: &str, sha256: &str) -> PathBuf {
        self.blobs_dir(workspace_id).join(format!("{sha256}.enc"))
    }

    fn commits_dir(&self, workspace_id: &str) -> PathBuf {
        self.workspace_dir(workspace_id).join("commits")
    }

    fn commit_path(&self, workspace_id: &str, commit_id: &str) -> PathBuf {
        self.commits_dir(workspace_id)
            .join(format!("{commit_id}.enc"))
    }

    fn lock_registry_exclusive(&self) -> Result<ScmStoreLockGuard, WorkspaceScmError> {
        acquire_scm_store_flock_exclusive(
            self.vault.root_dir(),
            &self.workspaces_root(),
            ".scm_registry.lock",
        )
    }

    fn lock_workspace_exclusive(
        &self,
        workspace_id: &str,
    ) -> Result<ScmStoreLockGuard, WorkspaceScmError> {
        let ws_dir = self.workspace_dir(workspace_id);
        if !confined_path_exists(self.vault.root_dir(), &ws_dir)? {
            return Err(WorkspaceScmError::WorkspaceNotFound {
                workspace_id: workspace_id.to_string(),
            });
        }
        acquire_scm_store_flock_exclusive(self.vault.root_dir(), &ws_dir, ".meta.lock")
    }

    fn mutate_workspace_meta_cas<T, F>(
        &self,
        workspace_id: &str,
        mut op: F,
    ) -> Result<T, WorkspaceScmError>
    where
        F: FnMut(&mut WorkspaceMeta) -> Result<(T, bool), WorkspaceScmError>,
    {
        for _attempt in 0..MAX_SCM_CAS_RETRIES {
            let _ws_lock = self.lock_workspace_exclusive(workspace_id)?;
            let (mut meta, cas) = self.load_meta_with_cas(workspace_id)?;
            let (out, should_persist) = op(&mut meta)?;
            if !should_persist {
                return Ok(out);
            }
            match self.save_meta_cas(workspace_id, &mut meta, &cas) {
                Ok(()) => return Ok(out),
                Err(WorkspaceScmError::CasConflict { .. }) => continue,
                Err(e) => return Err(e),
            }
        }
        Err(WorkspaceScmError::CasConflict {
            artifact: format!("workspaces/{workspace_id}/meta.enc"),
            reason: "exceeded CAS retry ceiling on concurrent workspace metadata updates"
                .to_string(),
        })
    }

    fn load_registry(&self) -> Result<WorkspaceRegistry, WorkspaceScmError> {
        Ok(self.load_registry_with_cas()?.0)
    }

    fn load_registry_with_cas(
        &self,
    ) -> Result<(WorkspaceRegistry, ScmCasToken), WorkspaceScmError> {
        let path = self.index_path();
        if !confined_path_exists(self.vault.root_dir(), &path)? {
            let reg = WorkspaceRegistry::default();
            return Ok((
                reg,
                ScmCasToken {
                    expected_revision: 0,
                    expected_raw_sha256: None,
                },
            ));
        }
        let raw = read_regular_file_confined(self.vault.root_dir(), &path)?;
        let mut raw_sha = [0u8; 32];
        raw_sha.copy_from_slice(&Sha256::digest(&raw));
        let plaintext = Zeroizing::new(self.vault.decrypt_scoped_bytes(
            "selfware-mobile:v1:ws-registry",
            &raw,
            "workspaces/index.enc",
        )?);
        let reg: WorkspaceRegistry =
            serde_json::from_slice(&plaintext).map_err(|e| VaultError::TamperDetected {
                artifact: "workspaces/index.enc".to_string(),
                reason: format!("corrupt workspace registry JSON: {e}"),
            })?;
        if reg.schema_version != WORKSPACE_SCHEMA_VERSION {
            return Err(VaultError::TamperDetected {
                artifact: "workspaces/index.enc".to_string(),
                reason: format!("unsupported schema_version {}", reg.schema_version),
            }
            .into());
        }
        let cas = ScmCasToken {
            expected_revision: reg.revision,
            expected_raw_sha256: Some(raw_sha),
        };
        Ok((reg, cas))
    }

    fn save_registry_cas(
        &self,
        registry: &mut WorkspaceRegistry,
        cas: &ScmCasToken,
    ) -> Result<(), WorkspaceScmError> {
        ensure_private_dir_confined(self.vault.root_dir(), &self.workspaces_root())?;
        let path = self.index_path();
        let live_sha = if confined_path_exists(self.vault.root_dir(), &path)? {
            let live_raw = read_regular_file_confined(self.vault.root_dir(), &path)?;
            let mut sha = [0u8; 32];
            sha.copy_from_slice(&Sha256::digest(&live_raw));
            Some(sha)
        } else {
            None
        };
        let cas_matches = match (&cas.expected_raw_sha256, &live_sha) {
            (None, None) => true,
            (Some(exp), Some(cur)) => ct_eq(exp, cur),
            _ => false,
        };
        if !cas_matches {
            return Err(WorkspaceScmError::CasConflict {
                artifact: "workspaces/index.enc".to_string(),
                reason: "registry ciphertext digest changed between read and write".to_string(),
            });
        }
        registry.revision = cas.expected_revision.saturating_add(1);
        let plaintext = Zeroizing::new(serde_json::to_vec(registry)?);
        let ciphertext = self
            .vault
            .encrypt_scoped_bytes("selfware-mobile:v1:ws-registry", &plaintext)?;
        atomic_write_file_confined(self.vault.root_dir(), &path, &ciphertext)?;
        Ok(())
    }

    fn load_meta(&self, workspace_id: &str) -> Result<WorkspaceMeta, WorkspaceScmError> {
        Ok(self.load_meta_with_cas(workspace_id)?.0)
    }

    fn load_meta_with_cas(
        &self,
        workspace_id: &str,
    ) -> Result<(WorkspaceMeta, ScmCasToken), WorkspaceScmError> {
        let path = self.meta_path(workspace_id);
        if !confined_path_exists(self.vault.root_dir(), &path)? {
            return Err(WorkspaceScmError::WorkspaceNotFound {
                workspace_id: workspace_id.to_string(),
            });
        }
        let raw = read_regular_file_confined(self.vault.root_dir(), &path)?;
        let mut raw_sha = [0u8; 32];
        raw_sha.copy_from_slice(&Sha256::digest(&raw));
        let aad = meta_aad(workspace_id);
        let label = format!("workspaces/{workspace_id}/meta.enc");
        let plaintext = Zeroizing::new(self.vault.decrypt_scoped_bytes(&aad, &raw, &label)?);
        let meta: WorkspaceMeta =
            serde_json::from_slice(&plaintext).map_err(|e| VaultError::TamperDetected {
                artifact: label.clone(),
                reason: format!("corrupt workspace meta JSON: {e}"),
            })?;
        if meta.schema_version != WORKSPACE_SCHEMA_VERSION || meta.workspace_id != workspace_id {
            return Err(VaultError::TamperDetected {
                artifact: label,
                reason: format!(
                    "metadata workspace_id '{}' or schema_version {} mismatch",
                    meta.workspace_id, meta.schema_version
                ),
            }
            .into());
        }
        if !meta.branches.contains_key(&meta.active_branch) {
            return Err(VaultError::TamperDetected {
                artifact: format!("workspaces/{workspace_id}/meta.enc"),
                reason: format!(
                    "missing active_branch '{}' in branch map",
                    meta.active_branch
                ),
            }
            .into());
        }
        let cas = ScmCasToken {
            expected_revision: meta.revision,
            expected_raw_sha256: Some(raw_sha),
        };
        Ok((meta, cas))
    }

    #[cfg(test)]
    fn save_meta(&self, workspace_id: &str, meta: &WorkspaceMeta) -> Result<(), WorkspaceScmError> {
        let _ws_lock = self.lock_workspace_exclusive(workspace_id)?;
        let cas = if confined_path_exists(self.vault.root_dir(), &self.meta_path(workspace_id))? {
            self.load_meta_with_cas(workspace_id)?.1
        } else {
            ScmCasToken {
                expected_revision: 0,
                expected_raw_sha256: None,
            }
        };
        let mut copy = meta.clone();
        self.save_meta_cas(workspace_id, &mut copy, &cas)
    }

    fn save_meta_cas(
        &self,
        workspace_id: &str,
        meta: &mut WorkspaceMeta,
        cas: &ScmCasToken,
    ) -> Result<(), WorkspaceScmError> {
        let ws_dir = self.workspace_dir(workspace_id);
        ensure_private_dir_confined(self.vault.root_dir(), &ws_dir)?;
        let path = self.meta_path(workspace_id);
        let live_sha = if confined_path_exists(self.vault.root_dir(), &path)? {
            let live_raw = read_regular_file_confined(self.vault.root_dir(), &path)?;
            let mut sha = [0u8; 32];
            sha.copy_from_slice(&Sha256::digest(&live_raw));
            Some(sha)
        } else {
            None
        };
        let cas_matches = match (&cas.expected_raw_sha256, &live_sha) {
            (None, None) => true,
            (Some(exp), Some(cur)) => ct_eq(exp, cur),
            _ => false,
        };
        if !cas_matches {
            return Err(WorkspaceScmError::CasConflict {
                artifact: format!("workspaces/{workspace_id}/meta.enc"),
                reason: "workspace metadata ciphertext digest changed between read and write"
                    .to_string(),
            });
        }
        meta.revision = cas.expected_revision.saturating_add(1);
        let plaintext = Zeroizing::new(serde_json::to_vec(meta)?);
        let ciphertext = self
            .vault
            .encrypt_scoped_bytes(&meta_aad(workspace_id), &plaintext)?;
        atomic_write_file_confined(self.vault.root_dir(), &path, &ciphertext)?;
        Ok(())
    }

    fn store_blob_bytes(
        &self,
        workspace_id: &str,
        plaintext: &[u8],
    ) -> Result<String, WorkspaceScmError> {
        let sha256 = hex::encode(Sha256::digest(plaintext));
        let path = self.blob_path(workspace_id, &sha256);
        if confined_path_exists(self.vault.root_dir(), &path)? {
            // Verify existing regular blob file rather than trusting blindly or replacing symlinks.
            let _ = self.read_blob_bytes(workspace_id, &sha256, Some(plaintext.len() as u64))?;
            return Ok(sha256);
        }
        ensure_private_dir_confined(self.vault.root_dir(), &self.blobs_dir(workspace_id))?;
        let ciphertext = self
            .vault
            .encrypt_scoped_bytes(&blob_aad(workspace_id, &sha256), plaintext)?;
        atomic_write_file_confined(self.vault.root_dir(), &path, &ciphertext)?;
        Ok(sha256)
    }

    fn read_blob_bytes(
        &self,
        workspace_id: &str,
        sha256: &str,
        expected_size: Option<u64>,
    ) -> Result<Zeroizing<Vec<u8>>, WorkspaceScmError> {
        if !is_sha256_hex(sha256) {
            return Err(VaultError::TamperDetected {
                artifact: format!("workspaces/{workspace_id}/blobs/{sha256}.enc"),
                reason: "invalid SHA-256 blob identifier".to_string(),
            }
            .into());
        }
        let path = self.blob_path(workspace_id, sha256);
        let label = format!("workspaces/{workspace_id}/blobs/{sha256}.enc");
        let raw = read_regular_file_confined(self.vault.root_dir(), &path)?;
        let plaintext = Zeroizing::new(self.vault.decrypt_scoped_bytes(
            &blob_aad(workspace_id, sha256),
            &raw,
            &label,
        )?);
        if let Some(size) = expected_size {
            if plaintext.len() as u64 != size {
                return Err(VaultError::TamperDetected {
                    artifact: label,
                    reason: format!(
                        "blob size mismatch (expected {size} bytes, got {})",
                        plaintext.len()
                    ),
                }
                .into());
            }
        }
        let actual_sha = hex::encode(Sha256::digest(&*plaintext));
        if actual_sha != sha256 {
            return Err(VaultError::TamperDetected {
                artifact: label,
                reason: "blob SHA-256 content hash mismatch".to_string(),
            }
            .into());
        }
        Ok(plaintext)
    }

    fn save_commit(
        &self,
        workspace_id: &str,
        commit: &WorkspaceCommit,
    ) -> Result<(), WorkspaceScmError> {
        ensure_private_dir_confined(self.vault.root_dir(), &self.commits_dir(workspace_id))?;
        let path = self.commit_path(workspace_id, &commit.commit_id);
        let plaintext = Zeroizing::new(serde_json::to_vec(commit)?);
        let ciphertext = self
            .vault
            .encrypt_scoped_bytes(&commit_aad(workspace_id, &commit.commit_id), &plaintext)?;
        atomic_write_file_confined(self.vault.root_dir(), &path, &ciphertext)?;
        Ok(())
    }

    fn load_commit(
        &self,
        workspace_id: &str,
        commit_id: &str,
    ) -> Result<WorkspaceCommit, WorkspaceScmError> {
        if !is_sha256_hex(commit_id) {
            return Err(WorkspaceScmError::InvalidRollbackTarget {
                workspace_id: workspace_id.to_string(),
                target: commit_id.to_string(),
                reason: "commit identifier must be 64 lowercase hex characters".to_string(),
            });
        }
        let path = self.commit_path(workspace_id, commit_id);
        let label = format!("workspaces/{workspace_id}/commits/{commit_id}.enc");
        let raw = read_regular_file_confined(self.vault.root_dir(), &path)?;
        let plaintext = Zeroizing::new(self.vault.decrypt_scoped_bytes(
            &commit_aad(workspace_id, commit_id),
            &raw,
            &label,
        )?);
        let commit: WorkspaceCommit =
            serde_json::from_slice(&plaintext).map_err(|e| VaultError::TamperDetected {
                artifact: label.clone(),
                reason: format!("corrupt commit JSON: {e}"),
            })?;
        if commit.schema_version != WORKSPACE_SCHEMA_VERSION
            || commit.workspace_id != workspace_id
            || commit.commit_id != commit_id
        {
            return Err(VaultError::TamperDetected {
                artifact: label,
                reason: "commit metadata workspace_id, schema_version, or commit_id mismatch"
                    .to_string(),
            }
            .into());
        }
        let expected_id = compute_commit_id(
            commit.schema_version,
            &commit.workspace_id,
            &commit.branch,
            commit.parent_commit_id.as_deref(),
            commit.sequence,
            commit.created_at_unix,
            &commit.message,
            &commit.tree,
            &commit.micro_app_checkpoints,
        );
        if expected_id != commit.commit_id {
            return Err(VaultError::TamperDetected {
                artifact: label,
                reason: "commit canonical SHA-256 verification failed".to_string(),
            }
            .into());
        }
        Ok(commit)
    }

    fn resolve_rollback_target(
        &self,
        workspace_id: &str,
        meta: &WorkspaceMeta,
        target: &str,
    ) -> Result<String, WorkspaceScmError> {
        let trimmed = target.trim();
        if trimmed.is_empty() {
            return Err(WorkspaceScmError::InvalidRollbackTarget {
                workspace_id: workspace_id.to_string(),
                target: target.to_string(),
                reason: "rollback target must not be empty; pass 'HEAD', a branch name, or a commit hash".to_string(),
            });
        }
        if trimmed == "HEAD" {
            return meta
                .branches
                .get(&meta.active_branch)
                .cloned()
                .flatten()
                .ok_or_else(|| WorkspaceScmError::InvalidRollbackTarget {
                    workspace_id: workspace_id.to_string(),
                    target: target.to_string(),
                    reason: format!("active branch '{}' has no commits yet", meta.active_branch),
                });
        }
        // Support `HEAD~<n>` and `HEAD^` (e.g. `HEAD~1`, `HEAD~2`) emitted by
        // FunctionGemma v4.2/v4.3/v4.4 by walking `parent_commit_id` safely.
        let head_hops = if trimmed == "HEAD^" {
            Some(1usize)
        } else if let Some(n_str) = trimmed.strip_prefix("HEAD~") {
            n_str.parse::<usize>().ok().filter(|&n| n <= MAX_LOG_DEPTH)
        } else {
            None
        };
        if let Some(hops) = head_hops {
            let mut cursor = meta
                .branches
                .get(&meta.active_branch)
                .cloned()
                .flatten()
                .ok_or_else(|| WorkspaceScmError::InvalidRollbackTarget {
                    workspace_id: workspace_id.to_string(),
                    target: target.to_string(),
                    reason: format!("active branch '{}' has no commits yet", meta.active_branch),
                })?;
            for step in 0..hops {
                let c = self.load_commit(workspace_id, &cursor)?;
                cursor =
                    c.parent_commit_id
                        .ok_or_else(|| WorkspaceScmError::InvalidRollbackTarget {
                            workspace_id: workspace_id.to_string(),
                            target: target.to_string(),
                            reason: format!(
                                "branch '{}' history only has {} ancestor(s) before root",
                                meta.active_branch, step
                            ),
                        })?;
            }
            return Ok(cursor);
        }
        if let Some(branch_head) = meta.branches.get(trimmed) {
            return branch_head
                .clone()
                .ok_or_else(|| WorkspaceScmError::InvalidRollbackTarget {
                    workspace_id: workspace_id.to_string(),
                    target: target.to_string(),
                    reason: format!("branch '{trimmed}' has no commits yet"),
                });
        }

        if trimmed.len() == 64 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
            let normalized = trimmed.to_ascii_lowercase();
            let path = self.commit_path(workspace_id, &normalized);
            if !confined_path_exists(self.vault.root_dir(), &path)? {
                return Err(WorkspaceScmError::InvalidRollbackTarget {
                    workspace_id: workspace_id.to_string(),
                    target: target.to_string(),
                    reason: "commit not found".to_string(),
                });
            }
            return Ok(normalized);
        }

        if (7..64).contains(&trimmed.len()) && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
            let prefix = trimmed.to_ascii_lowercase();
            let commits_dir = self.commits_dir(workspace_id);
            let mut matches = Vec::new();
            if confined_path_exists(self.vault.root_dir(), &commits_dir)? {
                let entries = read_dir_confined(self.vault.root_dir(), &commits_dir)?;
                for entry in entries {
                    let entry = entry.map_err(|e| VaultError::Io {
                        path: commits_dir.display().to_string(),
                        reason: e.to_string(),
                    })?;
                    let fname = entry.file_name();
                    if let Some(name) = fname.to_str() {
                        if let Some(stem) = name.strip_suffix(".enc") {
                            if is_sha256_hex(stem) && stem.starts_with(&prefix) {
                                verify_confined_path_no_symlinks(
                                    self.vault.root_dir(),
                                    &entry.path(),
                                    false,
                                )?;
                                matches.push(stem.to_string());
                            }
                        }
                    }
                }
            }
            return match matches.len() {
                0 => Err(WorkspaceScmError::InvalidRollbackTarget {
                    workspace_id: workspace_id.to_string(),
                    target: target.to_string(),
                    reason: "no commit matched prefix".to_string(),
                }),
                1 => Ok(matches.remove(0)),
                _ => Err(WorkspaceScmError::InvalidRollbackTarget {
                    workspace_id: workspace_id.to_string(),
                    target: target.to_string(),
                    reason: "ambiguous commit hash prefix".to_string(),
                }),
            };
        }

        Err(WorkspaceScmError::InvalidRollbackTarget {
            workspace_id: workspace_id.to_string(),
            target: target.to_string(),
            reason: "target must be 'HEAD', an existing branch, or a >= 7 hex commit hash"
                .to_string(),
        })
    }

    fn is_dirty(
        &self,
        workspace_id: &str,
        meta: &WorkspaceMeta,
    ) -> Result<bool, WorkspaceScmError> {
        let head = meta.branches.get(&meta.active_branch).cloned().flatten();
        match head {
            None => Ok(!meta.working_files.is_empty()),
            Some(cid) => {
                let commit = self.load_commit(workspace_id, &cid)?;
                if commit.tree.len() != meta.working_files.len() {
                    return Ok(true);
                }
                for (path, cur) in &meta.working_files {
                    match commit.tree.get(path) {
                        Some(prev)
                            if prev.sha256 == cur.sha256 && prev.size_bytes == cur.size_bytes => {}
                        _ => return Ok(true),
                    }
                }
                Ok(false)
            }
        }
    }

    fn summarize_meta(
        &self,
        meta: &WorkspaceMeta,
        active_workspace_id: Option<&str>,
    ) -> Result<WorkspaceSummary, WorkspaceScmError> {
        let head_commit = meta.branches.get(&meta.active_branch).cloned().flatten();
        let dirty = self.is_dirty(&meta.workspace_id, meta)?;
        Ok(WorkspaceSummary {
            workspace_id: meta.workspace_id.clone(),
            description: meta.description.clone(),
            is_active: active_workspace_id == Some(meta.workspace_id.as_str()),
            active_branch: meta.active_branch.clone(),
            head_commit,
            branches: meta.branches.keys().cloned().collect(),
            file_count: meta.working_files.len(),
            dirty,
            linked_app_ids: meta.linked_app_ids.clone(),
            created_at_unix: meta.created_at_unix,
            updated_at_unix: meta.updated_at_unix,
        })
    }
}

fn is_ephemeral_workspace_path(norm_path: &str) -> bool {
    norm_path.split('/').any(is_ephemeral_only_app_id)
}

fn meta_aad(workspace_id: &str) -> String {
    format!("selfware-mobile:v1:ws:{workspace_id}:meta")
}

fn blob_aad(workspace_id: &str, sha256: &str) -> String {
    format!("selfware-mobile:v1:ws:{workspace_id}:blob:{sha256}")
}

fn commit_aad(workspace_id: &str, commit_id: &str) -> String {
    format!("selfware-mobile:v1:ws:{workspace_id}:commit:{commit_id}")
}

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn normalize_optional_text(
    field: &'static str,
    input: Option<&str>,
) -> Result<Option<String>, WorkspaceScmError> {
    let Some(raw) = input else {
        return Ok(None);
    };
    if raw.contains('\0') {
        return Err(WorkspaceScmError::InvalidInput {
            field: field.to_string(),
            reason: "text contains NUL byte".to_string(),
        });
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.chars().count() > MAX_TEXT_FIELD_CHARS {
        return Err(WorkspaceScmError::InvalidInput {
            field: field.to_string(),
            reason: format!("text exceeds {MAX_TEXT_FIELD_CHARS} characters"),
        });
    }
    Ok(Some(trimmed.to_string()))
}

fn normalize_required_text(field: &'static str, raw: &str) -> Result<String, WorkspaceScmError> {
    if raw.contains('\0') {
        return Err(WorkspaceScmError::InvalidInput {
            field: field.to_string(),
            reason: "text contains NUL byte".to_string(),
        });
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(WorkspaceScmError::InvalidInput {
            field: field.to_string(),
            reason: "must not be empty".to_string(),
        });
    }
    if trimmed.chars().count() > MAX_TEXT_FIELD_CHARS {
        return Err(WorkspaceScmError::InvalidInput {
            field: field.to_string(),
            reason: format!("text exceeds {MAX_TEXT_FIELD_CHARS} characters"),
        });
    }
    Ok(trimmed.to_string())
}

fn hash_str(hasher: &mut Sha256, s: &str) {
    hasher.update((s.len() as u64).to_le_bytes());
    hasher.update(s.as_bytes());
}

#[allow(clippy::too_many_arguments)]
fn compute_commit_id(
    schema_version: u32,
    workspace_id: &str,
    branch: &str,
    parent_commit_id: Option<&str>,
    sequence: u64,
    created_at_unix: u64,
    message: &str,
    tree: &BTreeMap<String, WorkspaceFileEntry>,
    micro_app_checkpoints: &BTreeMap<String, MicroAppCheckpointRef>,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"selfware-mobile:v1:ws-commit");
    hasher.update(schema_version.to_le_bytes());
    hash_str(&mut hasher, workspace_id);
    hash_str(&mut hasher, branch);
    match parent_commit_id {
        Some(p) => {
            hasher.update([1u8]);
            hash_str(&mut hasher, p);
        }
        None => hasher.update([0u8]),
    }
    hasher.update(sequence.to_le_bytes());
    hasher.update(created_at_unix.to_le_bytes());
    hash_str(&mut hasher, message);
    hasher.update((tree.len() as u64).to_le_bytes());
    for (path, entry) in tree {
        hash_str(&mut hasher, path);
        hash_str(&mut hasher, &entry.sha256);
        hasher.update(entry.size_bytes.to_le_bytes());
    }
    hasher.update((micro_app_checkpoints.len() as u64).to_le_bytes());
    for (app_id, cp) in micro_app_checkpoints {
        hash_str(&mut hasher, app_id);
        hasher.update(cp.bundle_version.to_le_bytes());
        hasher.update(cp.data_revision.to_le_bytes());
        hash_str(&mut hasher, &cp.bundle_blob_sha256);
        hash_str(&mut hasher, &cp.data_blob_sha256);
    }
    hex::encode(hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::privacy::PrivacyMode;
    use crate::voice_router::{synthesize_micro_app, TIER2_BUILDER_MODEL_ID};
    use rand::Rng;
    use serde_json::json;
    use std::fs;
    use std::path::Path;

    struct WsTempDir(PathBuf);

    impl WsTempDir {
        fn new(prefix: &str) -> Self {
            let mut rnd = [0u8; 8];
            rand::rng().fill_bytes(&mut rnd);
            let path = std::env::temp_dir().join(format!(
                "selfware_ws_test_{prefix}_{}_{}",
                std::process::id(),
                hex::encode(rnd)
            ));
            fs::create_dir_all(&path).expect("create temp dir");
            Self(path)
        }
    }

    impl Drop for WsTempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn workspace_lifecycle_isolation_and_cold_reopen() {
        let tmp = WsTempDir::new("lifecycle");
        let key = EncryptedVault::generate_device_key();
        let vault = EncryptedVault::open_with_zeroizing_key(&tmp.0, key.clone()).expect("open");
        let scm = WorkspaceScm::new(&vault);

        let ws_a = scm
            .create_workspace("ws_alpha", Some("Alpha workspace"))
            .expect("create ws_alpha");
        assert!(ws_a.is_active);
        assert_eq!(ws_a.active_branch, "main");
        assert_eq!(ws_a.head_commit, None);

        let ws_b = scm
            .create_workspace("ws_beta", None)
            .expect("create ws_beta");
        assert!(!ws_b.is_active);

        scm.write_utf8_file("ws_alpha", "notes/plan.md", "alpha-only-secret")
            .expect("write alpha");
        scm.write_utf8_file("ws_beta", "notes/plan.md", "beta-only-secret")
            .expect("write beta");

        let switched = scm.switch_workspace("ws_beta").expect("switch to beta");
        assert!(switched.is_active);

        let list = scm.list_workspaces().expect("list workspaces");
        assert_eq!(list.active_workspace_id.as_deref(), Some("ws_beta"));
        assert_eq!(list.workspaces.len(), 2);

        let (_, alpha_text) = scm
            .read_utf8_file("ws_alpha", "notes/plan.md")
            .expect("read alpha");
        let (_, beta_text) = scm
            .read_utf8_file("ws_beta", "notes/plan.md")
            .expect("read beta");
        assert_eq!(&*alpha_text, "alpha-only-secret");
        assert_eq!(&*beta_text, "beta-only-secret");

        // Reopen vault cold with the same 32-byte key.
        drop(vault);
        let reopened = EncryptedVault::open_with_zeroizing_key(&tmp.0, key).expect("reopen");
        let scm2 = WorkspaceScm::new(&reopened);
        let list2 = scm2.list_workspaces().expect("list after reopen");
        assert_eq!(list2.active_workspace_id.as_deref(), Some("ws_beta"));
        let (_, alpha_after) = scm2
            .read_utf8_file("ws_alpha", "notes/plan.md")
            .expect("read alpha after reopen");
        assert_eq!(&*alpha_after, "alpha-only-secret");
    }

    #[test]
    fn encryption_at_rest_tamper_wrong_key_and_wipe() {
        let tmp = WsTempDir::new("crypto_wipe");
        let key = EncryptedVault::generate_device_key();
        let mut vault = EncryptedVault::open_with_zeroizing_key(&tmp.0, key.clone()).expect("open");
        let canary = "TOP_SECRET_WORKSPACE_CANARY_9412";

        {
            let scm = WorkspaceScm::new(&vault);
            scm.create_workspace("ws_sec", Some("Clinical notes"))
                .expect("create ws_sec");
            let entry = scm
                .write_utf8_file("ws_sec", "lab/ferritin.txt", canary)
                .expect("write canary");
            let receipt = scm.commit("ws_sec", "checkpoint 1").expect("commit");

            // Check SWMV headers and zero plaintext leakage across all persisted workspace files.
            let index_raw = fs::read(tmp.0.join("workspaces/index.enc")).expect("read index.enc");
            let meta_raw =
                fs::read(tmp.0.join("workspaces/ws_sec/meta.enc")).expect("read meta.enc");
            let blob_raw = fs::read(
                tmp.0
                    .join(format!("workspaces/ws_sec/blobs/{}.enc", entry.sha256)),
            )
            .expect("read blob");
            let commit_raw = fs::read(tmp.0.join(format!(
                "workspaces/ws_sec/commits/{}.enc",
                receipt.commit_id
            )))
            .expect("read commit");

            for raw in [&index_raw, &meta_raw, &blob_raw, &commit_raw] {
                assert_eq!(&raw[..4], b"SWMV");
                assert!(!String::from_utf8_lossy(raw).contains(canary));
                assert!(!String::from_utf8_lossy(raw).contains("ws_sec"));
            }

            // Distinct 96-bit nonces across writes.
            scm.write_utf8_file("ws_sec", "lab/ferritin2.txt", "second payload")
                .expect("second write");
            let meta_raw_2 =
                fs::read(tmp.0.join("workspaces/ws_sec/meta.enc")).expect("read meta2");
            assert_ne!(&meta_raw[5..17], &meta_raw_2[5..17]);

            // Wrong key fails closed.
            let wrong_key = EncryptedVault::generate_device_key();
            let wrong_vault =
                EncryptedVault::open_with_zeroizing_key(&tmp.0, wrong_key).expect("open wrong");
            let wrong_scm = WorkspaceScm::new(&wrong_vault);
            assert!(matches!(
                wrong_scm.read_file("ws_sec", "lab/ferritin.txt"),
                Err(WorkspaceScmError::Vault(VaultError::TamperDetected { .. }))
            ));

            // 1-bit flip in blob fails closed.
            let blob_path = tmp
                .0
                .join(format!("workspaces/ws_sec/blobs/{}.enc", entry.sha256));
            let mut tampered_blob = blob_raw.clone();
            let last = tampered_blob.len() - 1;
            tampered_blob[last] ^= 0x01;
            fs::write(&blob_path, &tampered_blob).expect("tamper blob");
            assert!(matches!(
                scm.read_file("ws_sec", "lab/ferritin.txt"),
                Err(WorkspaceScmError::Vault(VaultError::TamperDetected { .. }))
            ));
            fs::write(&blob_path, &blob_raw).expect("restore blob");

            // 1-bit flip in commit, meta, and index fails closed.
            let commit_path = tmp.0.join(format!(
                "workspaces/ws_sec/commits/{}.enc",
                receipt.commit_id
            ));
            let mut tampered_commit = commit_raw.clone();
            let clast = tampered_commit.len() - 1;
            tampered_commit[clast] ^= 0x01;
            fs::write(&commit_path, &tampered_commit).expect("tamper commit");
            assert!(matches!(
                scm.log("ws_sec"),
                Err(WorkspaceScmError::Vault(VaultError::TamperDetected { .. }))
            ));
            fs::write(&commit_path, &commit_raw).expect("restore commit");
        }

        // Cryptographic wipe removes workspaces/ completely, zeroizes key, and post-wipe ops fail closed.
        let wipe = vault.cryptographic_wipe_all().expect("wipe all");
        assert!(wipe.key_zeroized);
        assert!(wipe.files_wiped >= 4);
        assert!(!tmp.0.join("workspaces").exists());

        let post_scm = WorkspaceScm::new(&vault);
        assert!(matches!(
            post_scm.create_workspace("ws_after_wipe", None),
            Err(WorkspaceScmError::Vault(VaultError::WeakKey))
        ));
        assert!(!tmp.0.join("workspaces").exists());
    }

    #[test]
    fn aad() {
        let tmp = WsTempDir::new("aad");
        let key = EncryptedVault::generate_device_key();
        let vault = EncryptedVault::open_with_zeroizing_key(&tmp.0, key).expect("open");
        let scm = WorkspaceScm::new(&vault);

        scm.create_workspace("ws_one", None).expect("ws_one");
        scm.create_workspace("ws_two", None).expect("ws_two");

        let e1 = scm
            .write_utf8_file("ws_one", "note.txt", "payload-one")
            .expect("write one");
        let e2 = scm
            .write_utf8_file("ws_two", "note.txt", "payload-two")
            .expect("write two");

        // Cross-workspace blob swap must fail AAD authentication.
        let blob1 = fs::read(
            tmp.0
                .join(format!("workspaces/ws_one/blobs/{}.enc", e1.sha256)),
        )
        .expect("read blob1");
        fs::write(
            tmp.0
                .join(format!("workspaces/ws_two/blobs/{}.enc", e2.sha256)),
            &blob1,
        )
        .expect("swap blob");
        assert!(matches!(
            scm.read_file("ws_two", "note.txt"),
            Err(WorkspaceScmError::Vault(VaultError::TamperDetected { .. }))
        ));

        // Cross-workspace meta.enc swap must fail AAD authentication.
        let meta1 = fs::read(tmp.0.join("workspaces/ws_one/meta.enc")).expect("read meta1");
        fs::write(tmp.0.join("workspaces/ws_two/meta.enc"), &meta1).expect("swap meta");
        assert!(matches!(
            scm.list_files("ws_two"),
            Err(WorkspaceScmError::Vault(VaultError::TamperDetected { .. }))
        ));

        // Same-workspace cross-blob swap (mismatching sha256 AAD) must fail AAD authentication.
        let e1_b = scm
            .write_utf8_file("ws_one", "other.txt", "payload-other")
            .expect("write other");
        fs::write(
            tmp.0
                .join(format!("workspaces/ws_one/blobs/{}.enc", e1_b.sha256)),
            &blob1,
        )
        .expect("swap intra-ws blob");
        assert!(matches!(
            scm.read_file("ws_one", "other.txt"),
            Err(WorkspaceScmError::Vault(VaultError::TamperDetected { .. }))
        ));
    }

    #[test]
    fn validation_limits_and_symlink_rejection() {
        let tmp = WsTempDir::new("validation");
        let key = EncryptedVault::generate_device_key();
        let vault = EncryptedVault::open_with_zeroizing_key(&tmp.0, key).expect("open");
        let scm = WorkspaceScm::new(&vault);

        for bad_id in [
            "",
            "_leading_underscore",
            "-leading-dash",
            "../etc",
            "a/b",
            "UpperCase",
            "a.b",
            &"a".repeat(49),
        ] {
            assert!(
                matches!(
                    scm.create_workspace(bad_id, None),
                    Err(WorkspaceScmError::InvalidWorkspaceId { .. })
                ),
                "expected InvalidWorkspaceId for '{bad_id}'"
            );
        }

        scm.create_workspace("ws_valid", None).expect("ws_valid");

        for bad_path in [
            "",
            "/etc/passwd",
            "a//b",
            "./a",
            "../secret",
            "a/../../b",
            "a\\b",
            "a\0b",
            "a/b/",
            "C:foo",
            &"x".repeat(513),
            "1/2/3/4/5/6/7/8/9/10/11/12/13/14/15/16/17",
        ] {
            assert!(
                matches!(
                    scm.write_utf8_file("ws_valid", bad_path, "data"),
                    Err(WorkspaceScmError::InvalidPath { .. })
                ),
                "expected InvalidPath for '{bad_path}'"
            );
        }

        for bad_branch in [
            "",
            "HEAD",
            "detached",
            "/feat",
            "feat/",
            ".hidden",
            "a/./b",
            "a/.b",
            "a./b",
            "a..b",
            "a//b",
            "a b",
            "a@{1}",
            "feat\\x",
            &"b".repeat(65),
        ] {
            assert!(
                matches!(
                    scm.create_branch("ws_valid", bad_branch),
                    Err(WorkspaceScmError::InvalidBranchName { .. })
                ),
                "expected InvalidBranchName for '{bad_branch}'"
            );
        }

        for ok_branch in ["v1.0", "feat/v1.2", "feature.v1"] {
            scm.create_branch("ws_valid", ok_branch)
                .unwrap_or_else(|e| panic!("expected valid branch '{ok_branch}': {e}"));
        }

        // Enforce MAX_WORKSPACE_FILE_BYTES.
        let oversized = vec![b'a'; MAX_WORKSPACE_FILE_BYTES + 1];
        assert!(matches!(
            scm.write_file("ws_valid", "big.bin", &oversized),
            Err(WorkspaceScmError::CapacityExceeded { .. })
        ));

        // Raw binary bytes succeed via read_file and return NonUtf8Content via read_utf8_file.
        scm.write_file("ws_valid", "raw.bin", &[0xff, 0xfe, 0x00, 0x80, 0x41])
            .expect("write raw binary");
        assert_eq!(
            &*scm.read_file("ws_valid", "raw.bin").expect("read raw").1,
            &[0xff, 0xfe, 0x00, 0x80, 0x41]
        );
        assert!(matches!(
            scm.read_utf8_file("ws_valid", "raw.bin"),
            Err(WorkspaceScmError::NonUtf8Content { .. })
        ));
    }

    #[cfg(unix)]
    #[test]
    fn symlink_inside_workspace_is_rejected_by_o_nofollow() {
        use std::os::unix::fs::symlink;

        let tmp = WsTempDir::new("symlink");
        let outside = tmp.0.join("outside_secret.txt");
        fs::write(&outside, b"OUTSIDE_SECRET").expect("write outside");

        let vault_dir = tmp.0.join("vault");
        let key = EncryptedVault::generate_device_key();
        let vault = EncryptedVault::open_with_zeroizing_key(&vault_dir, key).expect("open");
        let scm = WorkspaceScm::new(&vault);

        scm.create_workspace("ws_sym", None).expect("ws_sym");
        let entry = scm
            .write_utf8_file("ws_sym", "secret.txt", "inside")
            .expect("write");
        let blob_path = vault_dir.join(format!("workspaces/ws_sym/blobs/{}.enc", entry.sha256));
        fs::remove_file(&blob_path).expect("remove blob");
        symlink(&outside, &blob_path).expect("plant symlink");

        let err = scm
            .read_file("ws_sym", "secret.txt")
            .expect_err("symlinked blob must be rejected");
        assert!(matches!(
            err,
            WorkspaceScmError::Vault(VaultError::Io { .. })
        ));
    }

    #[cfg(unix)]
    #[test]
    fn intermediate_directory_symlinks_are_rejected_without_external_writes() {
        use std::os::unix::fs::symlink;

        let tmp = WsTempDir::new("inter_dir_symlink");
        let vault_dir = tmp.0.join("vault");
        let outside_dir = tmp.0.join("outside");
        fs::create_dir_all(&outside_dir).expect("create outside dir");

        let key = EncryptedVault::generate_device_key();
        let vault = EncryptedVault::open_with_zeroizing_key(&vault_dir, key).expect("open vault");
        let scm = WorkspaceScm::new(&vault);

        scm.create_workspace("ws_a", Some("confined"))
            .expect("create ws_a");
        scm.write_utf8_file("ws_a", "secret.txt", "s3cr3t")
            .expect("write secret");
        let c1 = scm.commit("ws_a", "commit 1").expect("commit c1");
        scm.write_utf8_file("ws_a", "v2.txt", "second")
            .expect("write v2");
        let _c2 = scm.commit("ws_a", "commit 2").expect("commit c2");
        let c1_prefix = &c1.commit_id[..8];

        let count_files = |dir: &Path| -> usize {
            fs::read_dir(dir)
                .map(|it| it.filter_map(Result::ok).count())
                .unwrap_or(0)
        };

        // 1. Symlinked `workspaces/` directory after workspace creation.
        let workspaces_dir = vault_dir.join("workspaces");
        let outside_workspaces = outside_dir.join("ws_root_sym");
        fs::rename(&workspaces_dir, &outside_workspaces).expect("move workspaces out");
        symlink(&outside_workspaces, &workspaces_dir).expect("symlink workspaces");

        assert!(matches!(
            scm.list_workspaces(),
            Err(WorkspaceScmError::Vault(VaultError::Io { .. }))
        ));
        assert!(matches!(
            scm.read_utf8_file("ws_a", "secret.txt"),
            Err(WorkspaceScmError::Vault(VaultError::Io { .. }))
        ));
        assert!(matches!(
            scm.list_files("ws_a"),
            Err(WorkspaceScmError::Vault(VaultError::Io { .. }))
        ));
        assert!(matches!(
            scm.log("ws_a"),
            Err(WorkspaceScmError::Vault(VaultError::Io { .. }))
        ));
        assert!(matches!(
            scm.rollback("ws_a", c1_prefix),
            Err(WorkspaceScmError::Vault(VaultError::Io { .. }))
        ));
        let blobs_before = count_files(&outside_workspaces.join("ws_a/blobs"));
        assert!(matches!(
            scm.write_utf8_file("ws_a", "leak.txt", "should-not-write-1"),
            Err(WorkspaceScmError::Vault(VaultError::Io { .. }))
        ));
        assert_eq!(
            count_files(&outside_workspaces.join("ws_a/blobs")),
            blobs_before,
            "write_file must not write any blob into symlinked workspaces/"
        );

        // Restore real `workspaces/`.
        fs::remove_file(&workspaces_dir).expect("unlink workspaces symlink");
        fs::rename(&outside_workspaces, &workspaces_dir).expect("restore workspaces");

        // 2. Symlinked `workspaces/<ws>/` directory.
        let ws_dir = workspaces_dir.join("ws_a");
        let outside_ws = outside_dir.join("outside_ws_a");
        fs::rename(&ws_dir, &outside_ws).expect("move ws_a out");
        symlink(&outside_ws, &ws_dir).expect("symlink ws_a");

        assert!(matches!(
            scm.list_workspaces(),
            Err(WorkspaceScmError::Vault(VaultError::Io { .. }))
        ));
        assert!(matches!(
            scm.read_utf8_file("ws_a", "secret.txt"),
            Err(WorkspaceScmError::Vault(VaultError::Io { .. }))
        ));
        assert!(matches!(
            scm.list_files("ws_a"),
            Err(WorkspaceScmError::Vault(VaultError::Io { .. }))
        ));
        assert!(matches!(
            scm.log("ws_a"),
            Err(WorkspaceScmError::Vault(VaultError::Io { .. }))
        ));
        assert!(matches!(
            scm.rollback("ws_a", c1_prefix),
            Err(WorkspaceScmError::Vault(VaultError::Io { .. }))
        ));
        let blobs_before = count_files(&outside_ws.join("blobs"));
        assert!(matches!(
            scm.write_utf8_file("ws_a", "leak2.txt", "should-not-write-2"),
            Err(WorkspaceScmError::Vault(VaultError::Io { .. }))
        ));
        assert_eq!(
            count_files(&outside_ws.join("blobs")),
            blobs_before,
            "write_file must not write any blob into symlinked workspaces/<ws>/"
        );

        // Restore real `workspaces/<ws>/`.
        fs::remove_file(&ws_dir).expect("unlink ws_a symlink");
        fs::rename(&outside_ws, &ws_dir).expect("restore ws_a");

        // 3. Symlinked `blobs/` directory.
        let blobs_dir = ws_dir.join("blobs");
        let outside_blobs = outside_dir.join("outside_blobs");
        fs::rename(&blobs_dir, &outside_blobs).expect("move blobs out");
        symlink(&outside_blobs, &blobs_dir).expect("symlink blobs");

        assert!(matches!(
            scm.read_utf8_file("ws_a", "secret.txt"),
            Err(WorkspaceScmError::Vault(VaultError::Io { .. }))
        ));
        assert!(matches!(
            scm.commit("ws_a", "should fail"),
            Err(WorkspaceScmError::Vault(VaultError::Io { .. }))
        ));
        let blobs_before = count_files(&outside_blobs);
        assert!(matches!(
            scm.write_utf8_file("ws_a", "leak3.txt", "should-not-write-3"),
            Err(WorkspaceScmError::Vault(VaultError::Io { .. }))
        ));
        assert_eq!(
            count_files(&outside_blobs),
            blobs_before,
            "write_file must not write any blob into symlinked blobs/"
        );

        // Restore real `blobs/`.
        fs::remove_file(&blobs_dir).expect("unlink blobs symlink");
        fs::rename(&outside_blobs, &blobs_dir).expect("restore blobs");

        // 4. Symlinked `commits/` directory.
        let commits_dir = ws_dir.join("commits");
        let outside_commits = outside_dir.join("outside_commits");
        fs::rename(&commits_dir, &outside_commits).expect("move commits out");
        symlink(&outside_commits, &commits_dir).expect("symlink commits");

        assert!(matches!(
            scm.log("ws_a"),
            Err(WorkspaceScmError::Vault(VaultError::Io { .. }))
        ));
        assert!(matches!(
            scm.rollback("ws_a", c1_prefix),
            Err(WorkspaceScmError::Vault(VaultError::Io { .. }))
        ));
        assert!(matches!(
            scm.rollback("ws_a", &c1.commit_id),
            Err(WorkspaceScmError::Vault(VaultError::Io { .. }))
        ));
        let commits_before = count_files(&outside_commits);
        scm.write_utf8_file("ws_a", "ok_until_commit.txt", "draft")
            .expect("write into valid blobs");
        assert!(matches!(
            scm.commit("ws_a", "commit into symlinked dir must fail"),
            Err(WorkspaceScmError::Vault(VaultError::Io { .. }))
        ));
        assert_eq!(
            count_files(&outside_commits),
            commits_before,
            "commit must not write into symlinked commits/"
        );

        // Restore real `commits/` and confirm workspace still operates cleanly.
        fs::remove_file(&commits_dir).expect("unlink commits symlink");
        fs::rename(&outside_commits, &commits_dir).expect("restore commits");
        assert_eq!(
            &*scm.read_utf8_file("ws_a", "secret.txt").expect("read").1,
            "s3cr3t"
        );
    }

    #[test]
    fn scm_commit_branch_dirty_check_and_reversible_rollback() {
        let tmp = WsTempDir::new("scm_flow");
        let key = EncryptedVault::generate_device_key();
        let vault = EncryptedVault::open_with_zeroizing_key(&tmp.0, key).expect("open");
        let scm = WorkspaceScm::new(&vault);

        scm.create_workspace("ws_scm", None).expect("create");
        scm.write_utf8_file("ws_scm", "app.json", "{\"v\":1}")
            .expect("write v1");
        scm.write_utf8_file("ws_scm", "notes.txt", "initial")
            .expect("write notes");
        let c1 = scm.commit("ws_scm", "initial").expect("c1");
        assert_eq!(c1.commit_id.len(), 64);
        assert_eq!(c1.parent_commit_id, None);
        assert_eq!(c1.file_count, 2);

        let sum = scm.create_branch("ws_scm", "experiment").expect("branch");
        assert_eq!(sum.active_branch, "main");
        assert_eq!(sum.branches, vec!["experiment", "main"]);

        let sw = scm.switch_branch("ws_scm", "experiment").expect("switch");
        assert_eq!(sw.branch, "experiment");
        assert_eq!(sw.head_commit.as_deref(), Some(c1.commit_id.as_str()));

        scm.write_utf8_file("ws_scm", "app.json", "{\"v\":2}")
            .expect("write v2");
        scm.write_utf8_file("ws_scm", "extra.txt", "exp")
            .expect("write extra");
        assert!(scm
            .delete_file("ws_scm", "notes.txt")
            .expect("delete notes"));

        // Dirty tree blocks switching back to main.
        assert!(matches!(
            scm.switch_branch("ws_scm", "main"),
            Err(WorkspaceScmError::DirtyWorkingTree { .. })
        ));

        let c2 = scm.commit("ws_scm", "exp changes").expect("c2");
        assert_eq!(c2.parent_commit_id.as_deref(), Some(c1.commit_id.as_str()));

        // Switch back to main cleanly.
        scm.switch_branch("ws_scm", "main").expect("switch main");
        assert_eq!(
            &*scm.read_utf8_file("ws_scm", "app.json").unwrap().1,
            "{\"v\":1}"
        );
        assert!(scm.read_file("ws_scm", "extra.txt").is_err());

        // Uncommitted edit discarded by rollback("HEAD").
        scm.write_utf8_file("ws_scm", "app.json", "{\"v\":999}")
            .expect("dirty edit");
        scm.rollback("ws_scm", "HEAD").expect("rollback HEAD");
        assert_eq!(
            &*scm.read_utf8_file("ws_scm", "app.json").unwrap().1,
            "{\"v\":1}"
        );

        // Reversible rollback on experiment: c2 -> c1 (by 8-char prefix) -> c2.
        scm.switch_branch("ws_scm", "experiment")
            .expect("switch exp");
        let prefix = &c1.commit_id[..8];
        scm.rollback("ws_scm", prefix).expect("rollback to c1");
        assert_eq!(
            &*scm.read_utf8_file("ws_scm", "app.json").unwrap().1,
            "{\"v\":1}"
        );
        assert_eq!(
            &*scm.read_utf8_file("ws_scm", "notes.txt").unwrap().1,
            "initial"
        );
        assert!(scm.read_file("ws_scm", "extra.txt").is_err());
        assert_eq!(scm.log("ws_scm").expect("log").len(), 1);

        // Tampering target commit leaves meta.enc untouched.
        let c2_path = tmp
            .0
            .join(format!("workspaces/ws_scm/commits/{}.enc", c2.commit_id));
        let mut c2_bytes = fs::read(&c2_path).expect("read c2");
        let last = c2_bytes.len() - 1;
        c2_bytes[last] ^= 0x01;
        fs::write(&c2_path, &c2_bytes).expect("tamper c2");
        assert!(scm.rollback("ws_scm", &c2.commit_id).is_err());
        assert_eq!(
            &*scm.read_utf8_file("ws_scm", "app.json").unwrap().1,
            "{\"v\":1}"
        );

        // Restore c2 and roll forward c1 -> c2.
        c2_bytes[last] ^= 0x01;
        fs::write(&c2_path, &c2_bytes).expect("restore c2");
        scm.rollback("ws_scm", &c2.commit_id)
            .expect("roll forward c2");
        assert_eq!(
            &*scm.read_utf8_file("ws_scm", "app.json").unwrap().1,
            "{\"v\":2}"
        );
        assert_eq!(
            &*scm.read_utf8_file("ws_scm", "extra.txt").unwrap().1,
            "exp"
        );
        assert_eq!(scm.log("ws_scm").expect("log").len(), 2);
    }

    #[test]
    fn micro_app_checkpoint_integration_and_atomic_rollback() {
        let tmp = WsTempDir::new("micro_app_cp");
        let key = EncryptedVault::generate_device_key();
        let vault = EncryptedVault::open_with_zeroizing_key(&tmp.0, key).expect("open");
        let scm = WorkspaceScm::new(&vault);

        let mut b1 = synthesize_micro_app("Build a symptom tracker", None, TIER2_BUILDER_MODEL_ID);
        b1.id = "cp_tracker".to_string();
        b1.version = 1;
        vault
            .save_bundle(&b1, PrivacyMode::SovereignDeviceOnly)
            .expect("save v1");
        let mut d1 = vault.load_data(&b1.id).expect("load d1");
        d1.records
            .insert("entries".to_string(), vec![json!({ "note": "v1_entry" })]);
        d1.revision = 1;
        vault.save_data(&b1.id, &d1).expect("save d1");

        scm.create_workspace("ws_app", None).expect("ws_app");
        scm.link_micro_app("ws_app", &b1.id).expect("link existing");
        // Linking an app without a saved bundle yet must not break commit.
        scm.link_micro_app("ws_app", "uninstalled_app")
            .expect("link pending");
        scm.write_utf8_file("ws_app", "config.json", "{\"v\":1}")
            .expect("write config v1");
        let c1 = scm.commit("ws_app", "checkpoint v1").expect("commit v1");
        assert_eq!(c1.micro_app_checkpoint_count, 1);

        // Upgrade Micro-App to v2 and append a second record.
        let mut b2 = b1.clone();
        b2.version = 2;
        b2.title = "Symptom Tracker v2".to_string();
        vault
            .save_bundle(&b2, PrivacyMode::SovereignDeviceOnly)
            .expect("save v2");
        let mut d2 = vault.load_data(&b1.id).expect("load d2");
        d2.records
            .entry("entries".to_string())
            .or_default()
            .push(json!({ "note": "v2_entry" }));
        d2.revision = 2;
        vault.save_data(&b1.id, &d2).expect("save d2");
        scm.write_utf8_file("ws_app", "config.json", "{\"v\":2}")
            .expect("write config v2");
        let _c2 = scm.commit("ws_app", "checkpoint v2").expect("commit v2");

        // Rollback to c1: both workspace files and Micro-App bundle/data roll back atomically.
        let outcome = scm
            .rollback("ws_app", &c1.commit_id)
            .expect("rollback to c1");
        assert_eq!(outcome.restored_app_count, 1);
        assert_eq!(
            &*scm.read_utf8_file("ws_app", "config.json").unwrap().1,
            "{\"v\":1}"
        );
        let rolled_bundle = vault.load_bundle(&b1.id).expect("rolled bundle");
        let rolled_data = vault.load_data(&b1.id).expect("rolled data");
        assert_eq!(rolled_bundle.version, 1);
        assert_eq!(rolled_data.revision, 1);
        assert_eq!(rolled_data.records["entries"].len(), 1);
        assert_eq!(rolled_data.records["entries"][0]["note"], "v1_entry");
    }

    #[test]
    fn rejects_leading_dash_branch_name_and_empty_rollback_target() {
        assert!(matches!(
            validate_branch_name("-bad"),
            Err(WorkspaceScmError::InvalidBranchName { .. })
        ));
        assert!(matches!(
            validate_branch_name("--orphan"),
            Err(WorkspaceScmError::InvalidBranchName { .. })
        ));

        let dir = std::env::temp_dir().join(format!(
            "selfware_tmp_ws_rb_{}_{}",
            std::process::id(),
            crate::runtime::current_unix_ms()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let vault = EncryptedVault::open(&dir, [0x77u8; 32]).unwrap();
        let scm = WorkspaceScm::new(&vault);
        scm.create_workspace("ws_rb_edge", None).unwrap();
        scm.write_utf8_file("ws_rb_edge", "a.txt", "v1").unwrap();
        scm.commit("ws_rb_edge", "c1").unwrap();
        scm.write_utf8_file("ws_rb_edge", "a.txt", "dirty").unwrap();

        for empty_target in ["", "   ", "\t\n"] {
            assert!(
                matches!(
                    scm.rollback("ws_rb_edge", empty_target),
                    Err(WorkspaceScmError::InvalidRollbackTarget { .. })
                ),
                "empty rollback target {empty_target:?} must fail closed"
            );
        }
        // Dirty working file remains intact until explicit "HEAD" is passed.
        assert_eq!(
            &*scm.read_utf8_file("ws_rb_edge", "a.txt").unwrap().1,
            "dirty"
        );
        scm.rollback("ws_rb_edge", "HEAD")
            .expect("explicit HEAD succeeds");
        assert_eq!(&*scm.read_utf8_file("ws_rb_edge", "a.txt").unwrap().1, "v1");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tier5_i4_01_ephemeral_app_rejected_and_tampered_checkpoints_never_resurrected() {
        use crate::health_diagnostics::EphemeralHealthSession;
        use crate::medical_templates::{
            build_medical_template_bundle, execute_confidant_burn, BurnableSessionTracker,
            MedicalTemplateId,
        };
        use crate::neural::MobileNeuralRuntime;

        let tmp = WsTempDir::new("t5_i4_01");
        let key = EncryptedVault::generate_device_key();
        let vault = EncryptedVault::open_with_zeroizing_key(&tmp.0, key).expect("open vault");
        let scm = WorkspaceScm::new(&vault);
        scm.create_workspace("ws_leak", Some("Ephemeral guard test"))
            .expect("create ws_leak");

        // Case 1a: link_micro_app rejects burnable_confidant (exact & case/whitespace variants).
        for bad_id in [
            "burnable_confidant",
            "BURNABLE_CONFIDANT",
            " burnable_confidant ",
        ] {
            assert!(
                matches!(
                    scm.link_micro_app("ws_leak", bad_id),
                    Err(WorkspaceScmError::InvalidInput { ref field, .. }) if field == "app_id"
                ),
                "link_micro_app must reject ephemeral-only app_id {bad_id:?}"
            );
        }

        // Case 1b: write_utf8_file rejects ephemeral workspace FS paths at any segment depth.
        for bad_path in [
            "medical/burnable_confidant/bundle.json",
            "medical/burnable_confidant/clinician_brief.md",
            "medical/BURNABLE_CONFIDANT/secret.txt",
            "burnable_confidant/secret.txt",
            "apps/burnable_confidant/data.enc",
            "exports/burnable_confidant/distilled.md",
            "backup/burnable_confidant/note.txt",
        ] {
            assert!(
                matches!(
                    scm.write_utf8_file("ws_leak", bad_path, "secret"),
                    Err(WorkspaceScmError::InvalidPath { .. })
                ),
                "write_utf8_file must reject ephemeral path {bad_path:?}"
            );
        }

        // Positive controls: paths containing burnable_confidant as substring or v2 remain accepted.
        for ok_path in [
            "burnable_confidant_v2/bundle.json",
            "medical/burnable_confidant_v2/bundle.json",
            "notes/about_burnable_confidant.md",
        ] {
            assert!(
                scm.write_utf8_file("ws_leak", ok_path, "allowed_content")
                    .is_ok(),
                "positive control path {ok_path:?} must remain accepted"
            );
        }

        // Seed burnable_confidant with a secret canary in data.enc.
        let bc_bundle = build_medical_template_bundle(
            MedicalTemplateId::BurnableConfidant,
            "burnable_confidant",
            TIER2_BUILDER_MODEL_ID,
        );
        vault
            .save_bundle(&bc_bundle, PrivacyMode::SovereignDeviceOnly)
            .expect("save bc bundle");
        let mut bc_data = vault.load_data("burnable_confidant").expect("load bc data");
        bc_data.kv.insert(
            "ephemeral_note".to_string(),
            json!("BURNABLE_SECRET_CANARY_999"),
        );
        bc_data.revision = 1;
        vault
            .save_data("burnable_confidant", &bc_data)
            .expect("save bc data");

        // Defense-in-depth 1: Even if a tampered/legacy meta.enc lists burnable_confidant
        // in linked_app_ids or working_files, commit() MUST skip snapshotting it AND scrub them.
        let mut meta = scm.load_meta("ws_leak").expect("load meta");
        meta.linked_app_ids.push("burnable_confidant".to_string());
        let tampered_sha = scm
            .store_blob_bytes("ws_leak", b"TAMPERED_META_CANARY")
            .unwrap();
        for tampered_path in [
            "apps/burnable_confidant/data.enc",
            "exports/burnable_confidant/distilled.md",
        ] {
            meta.working_files.insert(
                tampered_path.to_string(),
                WorkspaceFileEntry {
                    path: tampered_path.to_string(),
                    sha256: tampered_sha.clone(),
                    size_bytes: 20,
                    updated_at_unix: 1_700_000_000,
                },
            );
        }
        scm.save_meta("ws_leak", &meta).expect("save tampered meta");
        scm.write_utf8_file("ws_leak", "notes/safe.txt", "safe_note")
            .expect("write safe note");
        let receipt = scm.commit("ws_leak", "safe commit").expect("commit");
        assert_eq!(receipt.micro_app_checkpoint_count, 0);
        let cleaned_meta = scm.load_meta("ws_leak").expect("reload meta");
        assert!(
            !cleaned_meta
                .linked_app_ids
                .iter()
                .any(|id| id == "burnable_confidant"),
            "commit must scrub ephemeral app from linked_app_ids"
        );
        assert!(
            !cleaned_meta
                .working_files
                .contains_key("apps/burnable_confidant/data.enc")
                && !cleaned_meta
                    .working_files
                    .contains_key("exports/burnable_confidant/distilled.md"),
            "commit must scrub ephemeral paths from working_files"
        );
        assert!(
            cleaned_meta
                .working_files
                .contains_key("burnable_confidant_v2/bundle.json")
                && cleaned_meta
                    .working_files
                    .contains_key("medical/burnable_confidant_v2/bundle.json")
                && cleaned_meta
                    .working_files
                    .contains_key("notes/about_burnable_confidant.md"),
            "commit must preserve positive control paths"
        );

        // Defense-in-depth 2: Even if a legacy/tampered commit object already contains a
        // burnable_confidant checkpoint and nested ephemeral paths, switch_branch() and
        // rollback() MUST skip restoring them and vault.restore_checkpoint_bundle_and_data MUST refuse.
        let env = vault
            .load_bundle_envelope("burnable_confidant")
            .expect("load bc env");
        let env_bytes = Zeroizing::new(serde_json::to_vec(&env).unwrap());
        let data_bytes = Zeroizing::new(serde_json::to_vec(&bc_data).unwrap());
        let env_sha = scm.store_blob_bytes("ws_leak", &env_bytes).unwrap();
        let data_sha = scm.store_blob_bytes("ws_leak", &data_bytes).unwrap();

        let mut cp_map = BTreeMap::new();
        cp_map.insert(
            "burnable_confidant".to_string(),
            MicroAppCheckpointRef {
                app_id: "burnable_confidant".to_string(),
                bundle_version: env.version,
                data_revision: bc_data.revision,
                bundle_blob_sha256: env_sha,
                data_blob_sha256: data_sha,
            },
        );
        let mut forged_tree = scm.load_meta("ws_leak").unwrap().working_files;
        let leak_sha = scm
            .store_blob_bytes("ws_leak", b"FORGED_FILE_CANARY")
            .unwrap();
        for forged_path in [
            "medical/burnable_confidant/leaked.txt",
            "apps/burnable_confidant/data.enc",
            "exports/burnable_confidant/distilled.md",
        ] {
            forged_tree.insert(
                forged_path.to_string(),
                WorkspaceFileEntry {
                    path: forged_path.to_string(),
                    sha256: leak_sha.clone(),
                    size_bytes: 18,
                    updated_at_unix: 1_700_000_000,
                },
            );
        }
        let mut forged_meta = scm.load_meta("ws_leak").unwrap();
        let parent_cid = forged_meta.branches["main"].clone();
        let seq = forged_meta.next_commit_seq;
        let forged_cid = compute_commit_id(
            WORKSPACE_SCHEMA_VERSION,
            "ws_leak",
            "main",
            parent_cid.as_deref(),
            seq,
            1_700_000_001,
            "legacy tampered commit",
            &forged_tree,
            &cp_map,
        );
        let forged_commit = WorkspaceCommit {
            schema_version: WORKSPACE_SCHEMA_VERSION,
            commit_id: forged_cid.clone(),
            workspace_id: "ws_leak".to_string(),
            branch: "main".to_string(),
            parent_commit_id: parent_cid,
            sequence: seq,
            message: "legacy tampered commit".to_string(),
            created_at_unix: 1_700_000_001,
            tree: forged_tree,
            micro_app_checkpoints: cp_map,
            pq_attestation: None,
        };
        scm.save_commit("ws_leak", &forged_commit).unwrap();
        forged_meta
            .branches
            .insert("forged_branch".to_string(), Some(forged_cid));
        forged_meta.next_commit_seq = seq + 1;
        scm.save_meta("ws_leak", &forged_meta).unwrap();

        // Switching to a branch pointing at the forged commit MUST scrub ephemeral paths.
        scm.switch_branch("ws_leak", "forged_branch")
            .expect("switch to forged_branch succeeds");
        let post_sw_files = scm.list_files("ws_leak").unwrap();
        assert!(
            post_sw_files
                .iter()
                .all(|f| !f.path.split('/').any(is_ephemeral_only_app_id)),
            "switch_branch must never restore ephemeral workspace files"
        );
        for ok_path in [
            "burnable_confidant_v2/bundle.json",
            "medical/burnable_confidant_v2/bundle.json",
            "notes/about_burnable_confidant.md",
        ] {
            assert!(
                post_sw_files.iter().any(|f| f.path == ok_path),
                "switch_branch must preserve positive control path {ok_path:?}"
            );
        }

        // Execute burn so burnable_confidant data.enc is wiped clean.
        let mut neural = MobileNeuralRuntime::new(PrivacyMode::SovereignDeviceOnly);
        let mut eph = EphemeralHealthSession::default();
        let mut tracker = BurnableSessionTracker::default();
        execute_confidant_burn(Some(&vault), &mut neural, &mut eph, &mut tracker)
            .expect("burn succeeds");
        assert!(vault.load_data("burnable_confidant").unwrap().kv.is_empty());

        // Rollback to the forged commit MUST NOT resurrect burnable_confidant data or files.
        let rb = scm.rollback("ws_leak", "HEAD").expect("rollback succeeds");
        assert_eq!(rb.restored_app_count, 0);
        let post_rb_data = vault.load_data("burnable_confidant").unwrap();
        assert!(
            post_rb_data.kv.is_empty() && post_rb_data.records.is_empty(),
            "rollback must never resurrect burnable_confidant data: {post_rb_data:?}"
        );
        let post_rb_files = scm.list_files("ws_leak").unwrap();
        assert!(
            post_rb_files
                .iter()
                .all(|f| !f.path.split('/').any(is_ephemeral_only_app_id)),
            "rollback must never resurrect ephemeral workspace files"
        );
        for ok_path in [
            "burnable_confidant_v2/bundle.json",
            "medical/burnable_confidant_v2/bundle.json",
            "notes/about_burnable_confidant.md",
        ] {
            assert!(
                post_rb_files.iter().any(|f| f.path == ok_path),
                "rollback must preserve positive control path {ok_path:?}"
            );
        }

        // Direct vault checkpoint restore must also refuse burnable_confidant.
        assert!(matches!(
            vault.restore_checkpoint_bundle_and_data(&env, &bc_data),
            Err(VaultError::TamperDetected { .. })
        ));
    }

    #[test]
    fn pq_signer_pinning_rejects_unpinned_self_asserted_unsigned_and_tampered_commits() {
        let tmp = WsTempDir::new("pq_pinning");
        let key = EncryptedVault::generate_device_key();
        let vault = EncryptedVault::open_with_zeroizing_key(&tmp.0, key).expect("open vault");
        let scm = WorkspaceScm::new(&vault);
        scm.create_workspace("ws_pinned", None).expect("create ws");
        scm.write_utf8_file("ws_pinned", "src/lib.rs", "pub const V: u32 = 1;\n")
            .expect("write v1");

        // 1. Before vault PQ identity is enrolled, `verify_commit_chain` fails closed even if a
        //    commit carries a valid self-asserted signature from an arbitrary ephemeral PQ key!
        let attacker_pq = PqIdentityMaterial::generate_random().expect("attacker pq");
        let attacker_c1 = scm
            .commit_signed("ws_pinned", "attacker self-asserted commit", &attacker_pq)
            .expect("commit with attacker key");
        assert!(matches!(
            scm.verify_commit_chain("ws_pinned"),
            Err(WorkspaceScmError::PqAttestationFailed { .. })
        ));
        assert!(
            !scm.log("ws_pinned").expect("log")[0].pq_signed,
            "unpinned self-asserted commit must never be reported as pq_signed"
        );

        // 2. Enroll legitimate device PQ identity in vault: attacker-signed commit STILL fails
        //    pinned `verify_commit_chain`, `rollback`, `rollback_verified`, and `switch_branch_verified`!
        let (enrolled_pq, _) =
            PqIdentityMaterial::load_or_create_in_vault(&vault).expect("enroll vault pq root");
        let enrolled_vk =
            hex::decode(&enrolled_pq.public().dsa_public_key_hex).expect("decode enrolled vk");
        assert!(matches!(
            scm.verify_commit_chain("ws_pinned"),
            Err(WorkspaceScmError::PqAttestationFailed { .. })
        ));
        assert!(matches!(
            scm.rollback("ws_pinned", &attacker_c1.commit_id),
            Err(WorkspaceScmError::PqAttestationFailed { .. })
        ));
        assert!(matches!(
            scm.rollback_verified("ws_pinned", &attacker_c1.commit_id, Some(&enrolled_vk)),
            Err(WorkspaceScmError::PqAttestationFailed { .. })
        ));

        // 3. Clean workspace signed by the enrolled PQ identity verifies end-to-end, while
        //    appending an unsigned commit or checking against a different pinned key fails closed!
        scm.create_workspace("ws_enrolled", None)
            .expect("create ws_enrolled");
        scm.write_utf8_file("ws_enrolled", "main.rs", "fn main() {}\n")
            .expect("write main");
        let good_c1 = scm
            .commit_signed("ws_enrolled", "signed baseline", &enrolled_pq)
            .expect("signed c1");
        scm.create_branch("ws_enrolled", "verified_rel")
            .expect("create verified_rel");
        let chain = scm
            .verify_commit_chain("ws_enrolled")
            .expect("enrolled chain verifies");
        assert!(chain.valid);
        assert_eq!(chain.commits_checked, 1);
        assert_eq!(chain.pq_signed_commits, 1);
        assert!(scm.log("ws_enrolled").expect("log")[0].pq_signed);

        // Verified branch switch & verified rollback pass for enrolled signer and fail for wrong signer.
        let attacker_vk =
            hex::decode(&attacker_pq.public().dsa_public_key_hex).expect("decode attacker vk");
        assert!(matches!(
            scm.switch_branch_verified("ws_enrolled", "verified_rel", Some(&attacker_vk)),
            Err(WorkspaceScmError::PqAttestationFailed { .. })
        ));
        scm.switch_branch_verified("ws_enrolled", "verified_rel", None)
            .expect("verified switch with enrolled signer");
        scm.rollback_verified("ws_enrolled", &good_c1.commit_id, None)
            .expect("verified rollback with enrolled signer");

        // Appending an unsigned commit causes `verify_commit_chain` & `rollback_verified` to fail closed!
        scm.write_utf8_file("ws_enrolled", "main.rs", "fn main() { /* unsigned */ }\n")
            .expect("edit");
        let unsigned_c2 = scm
            .commit("ws_enrolled", "unsigned commit")
            .expect("unsigned c2");
        assert!(matches!(
            scm.verify_commit_chain("ws_enrolled"),
            Err(WorkspaceScmError::PqAttestationFailed { .. })
        ));
        assert!(matches!(
            scm.rollback_verified("ws_enrolled", &unsigned_c2.commit_id, None),
            Err(WorkspaceScmError::PqAttestationFailed { .. })
        ));
    }

    #[test]
    fn multi_handle_concurrent_writes_branches_and_registry_converge_without_clobber() {
        use std::sync::{Arc, Barrier};

        let tmp = WsTempDir::new("concurrent_cas");
        let key = *EncryptedVault::generate_device_key();
        let init_vault = EncryptedVault::open(&tmp.0, key).expect("open init");
        WorkspaceScm::new(&init_vault)
            .create_workspace("shared_ws", Some("Shared concurrent workspace"))
            .expect("create shared_ws");
        drop(init_vault);

        let workers = 8usize;
        let files_per_worker = 4usize;
        let root_arc = Arc::new(tmp.0.clone());
        let barrier = Arc::new(Barrier::new(workers));
        let mut handles = Vec::with_capacity(workers);

        for worker_id in 0..workers {
            let root_cl = Arc::clone(&root_arc);
            let bar = Arc::clone(&barrier);
            handles.push(std::thread::spawn(move || {
                // Each thread opens its own independent `EncryptedVault` + `WorkspaceScm` handle!
                let vault_h = EncryptedVault::open(&*root_cl, key).expect("open worker vault");
                let scm_h = WorkspaceScm::new(&vault_h);
                bar.wait();

                // Concurrently create a worker-owned workspace (exercising `index.enc` lock+CAS).
                let own_ws = format!("worker_ws_{worker_id}");
                scm_h
                    .create_workspace(&own_ws, None)
                    .expect("concurrent create_workspace");

                // Concurrently create a branch and write distinct files into `shared_ws` (`meta.enc` lock+CAS).
                let br_name = format!("feat/worker_{worker_id}");
                scm_h
                    .create_branch("shared_ws", &br_name)
                    .expect("concurrent create_branch");
                for f_idx in 0..files_per_worker {
                    let path = format!("workers/w{worker_id}/file_{f_idx}.txt");
                    let body = format!("worker={worker_id};file={f_idx}");
                    scm_h
                        .write_utf8_file("shared_ws", &path, &body)
                        .expect("concurrent write_utf8_file");
                }
            }));
        }

        for h in handles {
            h.join().expect("worker thread panicked");
        }

        let check_vault = EncryptedVault::open(&tmp.0, key).expect("open check");
        let check_scm = WorkspaceScm::new(&check_vault);
        let ws_list = check_scm.list_workspaces().expect("list_workspaces");
        assert_eq!(
            ws_list.workspaces.len(),
            1 + workers,
            "all concurrent create_workspace updates must converge in index.enc"
        );

        let files = check_scm.list_files("shared_ws").expect("list_files");
        assert_eq!(
            files.len(),
            workers * files_per_worker,
            "all concurrent file writes must converge without clobbering sibling updates"
        );
        for worker_id in 0..workers {
            for f_idx in 0..files_per_worker {
                let path = format!("workers/w{worker_id}/file_{f_idx}.txt");
                let (_, content) = check_scm
                    .read_utf8_file("shared_ws", &path)
                    .expect("read converged file");
                assert_eq!(content.as_str(), format!("worker={worker_id};file={f_idx}"));
            }
        }

        let meta = check_scm.load_meta("shared_ws").expect("load_meta");
        // 1 initial `main` branch + `workers` concurrent feature branches.
        assert_eq!(meta.branches.len(), 1 + workers);
        assert!(
            meta.revision >= (1 + workers + workers * files_per_worker) as u64,
            "CAS revision must advance monotonically across all concurrent mutations (got {})",
            meta.revision
        );
    }

    #[test]
    fn rollback_is_two_phase_atomic_across_workspace_meta_and_all_linked_apps() {
        let tmp = WsTempDir::new("atomic_two_phase_rb");
        let key = EncryptedVault::generate_device_key();
        let vault = EncryptedVault::open_with_zeroizing_key(&tmp.0, key).expect("open vault");
        let scm = WorkspaceScm::new(&vault);

        // Install three linked Micro-Apps at v1: `app_alpha`, `app_new`, and `app_omega`.
        for (app_id, title) in [
            ("app_alpha", "Alpha v1"),
            ("app_new", "New v1"),
            ("app_omega", "Omega v1"),
        ] {
            let mut b = synthesize_micro_app("Build a tracker", None, TIER2_BUILDER_MODEL_ID);
            b.id = app_id.to_string();
            b.title = title.to_string();
            b.version = 1;
            vault
                .save_bundle(&b, PrivacyMode::SovereignDeviceOnly)
                .expect("save v1 bundle");
            let mut d = vault.load_data(app_id).expect("load v1 data");
            d.records.insert(
                "entries".to_string(),
                vec![json!({ "app": app_id, "ver": 1 })],
            );
            d.revision = 1;
            vault.save_data(app_id, &d).expect("save v1 data");
        }

        scm.create_workspace("ws_atomic", None)
            .expect("create ws_atomic");
        for app_id in ["app_alpha", "app_new", "app_omega"] {
            scm.link_micro_app("ws_atomic", app_id).expect("link app");
        }
        scm.write_utf8_file("ws_atomic", "config.json", "{\"v\":1}")
            .expect("write config v1");
        let c1 = scm.commit("ws_atomic", "checkpoint v1").expect("commit c1");
        assert_eq!(c1.micro_app_checkpoint_count, 3);

        // Upgrade `app_alpha` and `app_omega` to v2, uninstall `app_new` (so rolling back to c1
        // must re-create `app_new` and compensate by deleting it on failure), and commit c2.
        vault.delete_app("app_new").expect("delete app_new");
        for (app_id, title) in [("app_alpha", "Alpha v2"), ("app_omega", "Omega v2")] {
            let mut b2 = vault.load_bundle(app_id).expect("load bundle");
            b2.version = 2;
            b2.title = title.to_string();
            vault
                .save_bundle(&b2, PrivacyMode::SovereignDeviceOnly)
                .expect("save v2 bundle");
            let mut d2 = vault.load_data(app_id).expect("load d2");
            d2.records
                .entry("entries".to_string())
                .or_default()
                .push(json!({ "app": app_id, "ver": 2 }));
            d2.revision = 2;
            vault.save_data(app_id, &d2).expect("save d2");
        }
        scm.write_utf8_file("ws_atomic", "config.json", "{\"v\":2}")
            .expect("write config v2");
        let c2 = scm.commit("ws_atomic", "checkpoint v2").expect("commit c2");

        let pre_meta = scm.load_meta("ws_atomic").expect("load pre_meta");
        let pre_alpha_env = vault
            .load_bundle_envelope("app_alpha")
            .expect("load pre alpha env");
        let pre_omega_env = vault
            .load_bundle_envelope("app_omega")
            .expect("load pre omega env");
        assert_eq!(
            pre_meta.branches.get("main").and_then(Option::as_deref),
            Some(c2.commit_id.as_str())
        );

        // 1. Real tampered inner `sha256_bundle` on checkpoint #3 (`app_omega`) inside a commit whose
        //    outer blob SHA and commit SHA match: Phase 1 pre-validation rejects BEFORE mutating
        //    `meta.enc`, `app_alpha`, or `app_new`!
        let mut bad_commit = scm.load_commit("ws_atomic", &c1.commit_id).unwrap();
        let omega_cp = bad_commit
            .micro_app_checkpoints
            .get("app_omega")
            .unwrap()
            .clone();
        let mut bad_omega_env: StoredBundleEnvelope = serde_json::from_slice(
            &scm.read_blob_bytes("ws_atomic", &omega_cp.bundle_blob_sha256, None)
                .unwrap(),
        )
        .unwrap();
        bad_omega_env.sha256_bundle = "00".repeat(32);
        let bad_omega_blob_sha = scm
            .store_blob_bytes("ws_atomic", &serde_json::to_vec(&bad_omega_env).unwrap())
            .unwrap();
        bad_commit
            .micro_app_checkpoints
            .get_mut("app_omega")
            .unwrap()
            .bundle_blob_sha256 = bad_omega_blob_sha;
        bad_commit.sequence = pre_meta.next_commit_seq + 10;
        bad_commit.commit_id = compute_commit_id(
            bad_commit.schema_version,
            &bad_commit.workspace_id,
            &bad_commit.branch,
            bad_commit.parent_commit_id.as_deref(),
            bad_commit.sequence,
            bad_commit.created_at_unix,
            &bad_commit.message,
            &bad_commit.tree,
            &bad_commit.micro_app_checkpoints,
        );
        scm.save_commit("ws_atomic", &bad_commit).unwrap();

        assert!(matches!(
            scm.rollback("ws_atomic", &bad_commit.commit_id),
            Err(WorkspaceScmError::Vault(VaultError::TamperDetected { .. }))
        ));
        let after_tamper_meta = scm.load_meta("ws_atomic").unwrap();
        assert_eq!(after_tamper_meta, pre_meta);
        assert_eq!(
            vault.load_bundle_envelope("app_alpha").unwrap(),
            pre_alpha_env
        );
        assert!(matches!(
            vault.load_bundle("app_new"),
            Err(VaultError::AppNotFound { .. })
        ));

        // 2. Deterministic mid-Phase-2 fault injection: `meta.enc` is updated to `c1`, `app_alpha`
        //    is restored to v1 on disk, and `app_new` is newly restored to v1 on disk, THEN
        //    `app_omega` fails `restore_checkpoint_bundle_and_data`!
        //    Two-phase rollback MUST compensate `app_new` (delete), `app_alpha` (restore exact v2),
        //    and `meta.enc` (restore exact c2 HEAD/branch/working_files/revision)!
        let mut seen_apps = Vec::new();
        let injected_err = scm
            .rollback_inner_with_restore_fn(
                "ws_atomic",
                &c1.commit_id,
                false,
                None,
                |envelope, data| {
                    seen_apps.push(envelope.bundle.id.clone());
                    if envelope.bundle.id == "app_omega" {
                        // Prove `app_alpha` (v1) and `app_new` (v1) were genuinely written before fault!
                        assert_eq!(vault.load_bundle("app_alpha")?.version, 1);
                        assert_eq!(vault.load_bundle("app_new")?.version, 1);
                        return Err(VaultError::Io {
                            path: "apps/app_omega/data.enc".to_string(),
                            reason: "deterministic injected mid-rollback I/O fault".to_string(),
                        });
                    }
                    vault.restore_checkpoint_bundle_and_data(envelope, data)
                },
            )
            .expect_err("injected fault on 3rd checkpoint must fail rollback");
        assert!(matches!(
            injected_err,
            WorkspaceScmError::Vault(VaultError::Io { .. })
        ));
        assert_eq!(seen_apps, vec!["app_alpha", "app_new", "app_omega"]);

        // Verify ZERO mixed state: `meta.enc`, `app_alpha`, `app_new`, and `app_omega` all match exact pre-rollback state!
        let post_fault_meta = scm.load_meta("ws_atomic").expect("load post_fault_meta");
        assert_eq!(post_fault_meta, pre_meta);
        assert_eq!(
            &*scm.read_utf8_file("ws_atomic", "config.json").unwrap().1,
            "{\"v\":2}"
        );

        let post_alpha_env = vault
            .load_bundle_envelope("app_alpha")
            .expect("load post_alpha_env");
        assert_eq!(post_alpha_env, pre_alpha_env);
        let post_alpha_data = vault.load_data("app_alpha").expect("load post_alpha_data");
        assert_eq!(post_alpha_data.revision, 2);
        assert_eq!(post_alpha_data.records["entries"].len(), 2);

        assert!(
            matches!(
                vault.load_bundle("app_new"),
                Err(VaultError::AppNotFound { .. })
            ),
            "newly created app_new must be deleted when subsequent checkpoint fails"
        );

        let post_omega_env = vault
            .load_bundle_envelope("app_omega")
            .expect("load post_omega_env");
        assert_eq!(post_omega_env, pre_omega_env);

        // Positive control: un-faulted rollback to c1 succeeds cleanly across all 3 apps and meta.enc!
        let ok_rb = scm
            .rollback("ws_atomic", &c1.commit_id)
            .expect("clean rollback to c1");
        assert_eq!(ok_rb.restored_app_count, 3);
        assert_eq!(ok_rb.head_commit.as_deref(), Some(c1.commit_id.as_str()));
        assert_eq!(
            &*scm.read_utf8_file("ws_atomic", "config.json").unwrap().1,
            "{\"v\":1}"
        );
        for app_id in ["app_alpha", "app_new", "app_omega"] {
            assert_eq!(vault.load_bundle(app_id).unwrap().version, 1);
            assert_eq!(vault.load_data(app_id).unwrap().records["entries"].len(), 1);
        }
    }

    #[cfg(unix)]
    #[test]
    fn rollback_propagates_compensation_errors_via_rollback_compensation_failed_variant() {
        use std::os::unix::fs::symlink;

        let tmp = WsTempDir::new("rollback_comp_err_prop");
        let key = EncryptedVault::generate_device_key();
        let vault = EncryptedVault::open_with_zeroizing_key(&tmp.0, key).expect("open vault");
        let scm = WorkspaceScm::new(&vault);

        let mut b1 = synthesize_micro_app("Build a tracker", None, TIER2_BUILDER_MODEL_ID);
        b1.id = "app_first".to_string();
        b1.title = "First v1".to_string();
        b1.version = 1;
        let mut b2 = synthesize_micro_app("Build a tracker", None, TIER2_BUILDER_MODEL_ID);
        b2.id = "app_second".to_string();
        b2.title = "Second v1".to_string();
        b2.version = 1;
        vault
            .save_bundle(&b1, PrivacyMode::SovereignDeviceOnly)
            .expect("save app_first v1");
        vault
            .save_bundle(&b2, PrivacyMode::SovereignDeviceOnly)
            .expect("save app_second v1");

        scm.create_workspace("ws_comp_err", None).expect("init ws");
        scm.link_micro_app("ws_comp_err", "app_first")
            .expect("link app_first");
        scm.link_micro_app("ws_comp_err", "app_second")
            .expect("link app_second");
        scm.write_utf8_file("ws_comp_err", "note.txt", "v1")
            .expect("write v1");
        let c1 = scm
            .commit("ws_comp_err", "checkpoint v1")
            .expect("commit c1");

        b1.version = 2;
        b2.version = 2;
        vault
            .save_bundle(&b1, PrivacyMode::SovereignDeviceOnly)
            .expect("save app_first v2");
        vault
            .save_bundle(&b2, PrivacyMode::SovereignDeviceOnly)
            .expect("save app_second v2");
        scm.write_utf8_file("ws_comp_err", "note.txt", "v2")
            .expect("write v2");
        let _c2 = scm
            .commit("ws_comp_err", "checkpoint v2")
            .expect("commit c2");

        // During restore of `app_second`, inject BOTH a primary restore error AND a symlink
        // obstruction inside `apps/app_first/bundle.enc` so compensation of `app_first` fails!
        let app_first_bundle = vault.app_dir("app_first").unwrap().join("bundle.enc");
        let err = scm
            .rollback_inner_with_restore_fn("ws_comp_err", &c1.commit_id, false, None, |env, d| {
                if env.bundle.id == "app_second" {
                    std::fs::remove_file(&app_first_bundle).expect("remove bundle.enc");
                    symlink("/tmp/nonexistent_outside_vault", &app_first_bundle)
                        .expect("plant symlink to trigger confined compensation error");
                    return Err(VaultError::Io {
                        path: "apps/app_second/data.enc".to_string(),
                        reason: "primary checkpoint restore fault".to_string(),
                    });
                }
                vault.restore_checkpoint_bundle_and_data(env, d)
            })
            .expect_err("must surface RollbackCompensationFailed");

        let rendered = err.to_string();
        match err {
            WorkspaceScmError::RollbackCompensationFailed {
                primary,
                compensation_errors,
            } => {
                assert!(
                    primary.contains("primary checkpoint restore fault"),
                    "unexpected primary: {primary}"
                );
                assert!(
                    !compensation_errors.is_empty(),
                    "expected non-empty compensation_errors"
                );
                assert!(
                    compensation_errors.iter().any(|e| e.contains("app_first")),
                    "expected app_first compensation failure in {compensation_errors:?}"
                );
                assert!(rendered.contains("primary checkpoint restore fault"));
                assert!(rendered.contains("compensation errors"));
            }
            other => panic!("expected RollbackCompensationFailed, got: {other:?}"),
        }

        // Because compensation failed due to the symlink obstruction, `_rollback_wal.enc` MUST
        // remain durably on disk; once the obstruction is cleared, `recover_incomplete_rollbacks`
        // deterministically restores `meta.enc` + `app_first` + `app_second` and unlinks the WAL!
        let wal_path = scm.rollback_wal_path("ws_comp_err");
        assert!(
            wal_path.exists(),
            "_rollback_wal.enc must NOT be deleted when compensation failed"
        );
        std::fs::remove_file(&app_first_bundle).expect("clear planted symlink obstruction");
        let recovered = scm
            .recover_incomplete_rollbacks()
            .expect("recover incomplete rollback after clearing obstruction");
        assert_eq!(recovered, 1);
        assert!(
            !wal_path.exists(),
            "WAL must be unlinked after verified recovery"
        );
        assert_eq!(
            &*scm.read_utf8_file("ws_comp_err", "note.txt").unwrap().1,
            "v2"
        );
        assert_eq!(vault.load_bundle("app_first").unwrap().version, 2);
        assert_eq!(vault.load_bundle("app_second").unwrap().version, 2);
    }

    #[test]
    fn simulated_mid_rollback_crash_recovers_atomically_via_undo_wal_on_open_and_explicit_recovery()
    {
        let tmp = WsTempDir::new("rollback_wal_crash_recovery");
        let key = EncryptedVault::generate_device_key();
        let vault =
            EncryptedVault::open_with_zeroizing_key(&tmp.0, key.clone()).expect("open vault");
        let scm = WorkspaceScm::new(&vault);

        // Create 3 linked Micro-Apps at v1:
        // - `app_one`: exists at v1, later updated to v2
        // - `app_deleted`: exists at v1, later deleted before c2 (so rolling back to c1 re-creates its dir)
        // - `app_two`: exists at v1, later updated to v2
        let mk_app = |id: &str, title: &str, ver: u64| {
            let mut b = synthesize_micro_app("Build a habit tracker", None, TIER2_BUILDER_MODEL_ID);
            b.id = id.to_string();
            b.title = title.to_string();
            b.version = ver;
            b
        };
        let save_tagged_data = |id: &str, rev: u64, tag: &str| {
            let mut d = vault.load_data(id).expect("load existing data");
            d.records = BTreeMap::from([("entries".to_string(), vec![json!({ "tag": tag })])]);
            d.kv = BTreeMap::from([("phase".to_string(), json!(tag))]);
            d.revision = rev;
            vault.save_data(id, &d).expect("save tagged data");
        };

        for (id, title) in [
            ("app_deleted", "Deleted v1"),
            ("app_one", "One v1"),
            ("app_two", "Two v1"),
        ] {
            let b = mk_app(id, title, 1);
            vault
                .save_bundle(&b, PrivacyMode::SovereignDeviceOnly)
                .expect("save v1 bundle");
            save_tagged_data(id, 1, "v1");
        }

        scm.create_workspace("ws_wal", None).expect("create ws_wal");
        for id in ["app_deleted", "app_one", "app_two"] {
            scm.link_micro_app("ws_wal", id).expect("link app");
        }
        scm.write_utf8_file("ws_wal", "state.json", "{\"gen\":1}")
            .expect("write v1 file");
        let c1 = scm.commit("ws_wal", "commit c1").expect("commit c1");

        // Advance workspace + apps to c2 (`app_deleted` removed, `app_one` & `app_two` at v2).
        vault
            .delete_app("app_deleted")
            .expect("delete app_deleted before c2");
        for (id, title) in [("app_one", "One v2"), ("app_two", "Two v2")] {
            let b = mk_app(id, title, 2);
            vault
                .save_bundle(&b, PrivacyMode::SovereignDeviceOnly)
                .expect("save v2 bundle");
            save_tagged_data(id, 2, "v2");
        }
        scm.write_utf8_file("ws_wal", "state.json", "{\"gen\":2}")
            .expect("write v2 file");
        let c2 = scm.commit("ws_wal", "commit c2").expect("commit c2");

        // Capture exact pre-rollback on-disk ciphertexts and SHA-256 digests at c2.
        let pre_meta_raw =
            read_regular_file_confined(vault.root_dir(), &scm.meta_path("ws_wal")).unwrap();
        let pre_one_bundle_raw = read_regular_file_confined(
            vault.root_dir(),
            &vault.app_dir("app_one").unwrap().join("bundle.enc"),
        )
        .unwrap();
        let pre_one_data_raw = read_regular_file_confined(
            vault.root_dir(),
            &vault.app_dir("app_one").unwrap().join("data.enc"),
        )
        .unwrap();
        let pre_one_snaps = vault.list_snapshot_versions("app_one").unwrap();
        let pre_two_bundle_raw = read_regular_file_confined(
            vault.root_dir(),
            &vault.app_dir("app_two").unwrap().join("bundle.enc"),
        )
        .unwrap();
        let pre_two_data_raw = read_regular_file_confined(
            vault.root_dir(),
            &vault.app_dir("app_two").unwrap().join("data.enc"),
        )
        .unwrap();

        // Simulate a hard process crash (`SIGKILL` / power loss) mid-Phase-2 of `rollback` to `c1`:
        // Inside `restore_fn` on the 3rd app (`app_two`, sorted after `app_deleted` and `app_one`):
        // - `_rollback_wal.enc` is already durably on disk;
        // - `meta.enc` was already overwritten to `c1`;
        // - `app_deleted` dir was already newly created and populated with v1 `bundle.enc` + `data.enc`;
        // - `app_one` was already overwritten to v1 (and archived a new snapshot);
        // - `app_two` is still at v2!
        // Snapshot the exact torn filesystem bytes mid-flight before unwinding, then re-apply that
        // torn crash image onto disk (bypassing in-process compensation just like `SIGKILL`!).
        let wal_path = scm.rollback_wal_path("ws_wal");
        let mut crash_wal_bytes: Option<Vec<u8>> = None;
        let mut crash_meta_bytes: Option<Vec<u8>> = None;
        let mut crash_one_bundle: Option<Vec<u8>> = None;
        let mut crash_one_data: Option<Vec<u8>> = None;
        let mut crash_deleted_bundle: Option<Vec<u8>> = None;
        let mut crash_deleted_data: Option<Vec<u8>> = None;

        let _ =
            scm.rollback_inner_with_restore_fn("ws_wal", &c1.commit_id, false, None, |env, d| {
                if env.bundle.id == "app_two" {
                    assert!(
                        wal_path.exists(),
                        "_rollback_wal.enc must exist on disk throughout Phase 2"
                    );
                    crash_wal_bytes = Some(std::fs::read(&wal_path).expect("read active WAL"));
                    crash_meta_bytes =
                        Some(std::fs::read(scm.meta_path("ws_wal")).expect("read torn meta"));
                    crash_one_bundle = Some(
                        std::fs::read(vault.app_dir("app_one").unwrap().join("bundle.enc"))
                            .expect("read torn app_one bundle"),
                    );
                    crash_one_data = Some(
                        std::fs::read(vault.app_dir("app_one").unwrap().join("data.enc"))
                            .expect("read torn app_one data"),
                    );
                    crash_deleted_bundle = Some(
                        std::fs::read(vault.app_dir("app_deleted").unwrap().join("bundle.enc"))
                            .expect("read newly restored app_deleted bundle"),
                    );
                    crash_deleted_data = Some(
                        std::fs::read(vault.app_dir("app_deleted").unwrap().join("data.enc"))
                            .expect("read newly restored app_deleted data"),
                    );
                    return Err(VaultError::Io {
                        path: "apps/app_two/bundle.enc".to_string(),
                        reason: "capture crash state".to_string(),
                    });
                }
                vault.restore_checkpoint_bundle_and_data(env, d)
            });

        let write_torn_crash_image = |v: &EncryptedVault| {
            atomic_write_file_confined(v.root_dir(), &wal_path, crash_wal_bytes.as_ref().unwrap())
                .unwrap();
            atomic_write_file_confined(
                v.root_dir(),
                &v.root_dir().join("workspaces/ws_wal/meta.enc"),
                crash_meta_bytes.as_ref().unwrap(),
            )
            .unwrap();
            let one_dir = v.app_dir("app_one").unwrap();
            atomic_write_file_confined(
                v.root_dir(),
                &one_dir.join("bundle.enc"),
                crash_one_bundle.as_ref().unwrap(),
            )
            .unwrap();
            atomic_write_file_confined(
                v.root_dir(),
                &one_dir.join("data.enc"),
                crash_one_data.as_ref().unwrap(),
            )
            .unwrap();
            let del_dir = v.app_dir("app_deleted").unwrap();
            ensure_private_dir_confined(v.root_dir(), &del_dir).unwrap();
            atomic_write_file_confined(
                v.root_dir(),
                &del_dir.join("bundle.enc"),
                crash_deleted_bundle.as_ref().unwrap(),
            )
            .unwrap();
            atomic_write_file_confined(
                v.root_dir(),
                &del_dir.join("data.enc"),
                crash_deleted_data.as_ref().unwrap(),
            )
            .unwrap();
        };

        // Case A: Cold reopen + explicit `recover_incomplete_rollbacks()` restores 100% of c2 state!
        write_torn_crash_image(&vault);
        assert!(vault.app_dir("app_deleted").unwrap().exists());
        assert_eq!(vault.load_bundle("app_one").unwrap().version, 1);
        assert_eq!(vault.load_bundle("app_two").unwrap().version, 2);

        let reopened_vault =
            EncryptedVault::open_with_zeroizing_key(&tmp.0, key.clone()).expect("cold reopen");
        let reopened_scm = WorkspaceScm::new(&reopened_vault);
        let recovered_count = reopened_scm
            .recover_incomplete_rollbacks()
            .expect("explicit WAL recovery must succeed");
        assert_eq!(recovered_count, 1);
        assert!(
            !wal_path.exists(),
            "_rollback_wal.enc must be unlinked after recovery"
        );
        // Idempotent second call finds 0 pending WALs.
        assert_eq!(reopened_scm.recover_incomplete_rollbacks().unwrap(), 0);

        assert_eq!(
            std::fs::read(reopened_scm.meta_path("ws_wal")).unwrap(),
            pre_meta_raw
        );
        assert_eq!(
            std::fs::read(
                reopened_vault
                    .app_dir("app_one")
                    .unwrap()
                    .join("bundle.enc")
            )
            .unwrap(),
            pre_one_bundle_raw
        );
        assert_eq!(
            std::fs::read(reopened_vault.app_dir("app_one").unwrap().join("data.enc")).unwrap(),
            pre_one_data_raw
        );
        assert_eq!(
            reopened_vault.list_snapshot_versions("app_one").unwrap(),
            pre_one_snaps
        );
        assert_eq!(
            std::fs::read(
                reopened_vault
                    .app_dir("app_two")
                    .unwrap()
                    .join("bundle.enc")
            )
            .unwrap(),
            pre_two_bundle_raw
        );
        assert_eq!(
            std::fs::read(reopened_vault.app_dir("app_two").unwrap().join("data.enc")).unwrap(),
            pre_two_data_raw
        );
        assert!(
            !reopened_vault.app_dir("app_deleted").unwrap().exists(),
            "newly created app_deleted dir must be completely removed on WAL recovery"
        );
        assert!(matches!(
            reopened_vault.load_bundle("app_deleted"),
            Err(VaultError::AppNotFound { .. })
        ));
        assert_eq!(
            &*reopened_scm
                .read_utf8_file("ws_wal", "state.json")
                .unwrap()
                .1,
            "{\"gen\":2}"
        );
        assert_eq!(
            reopened_scm.log("ws_wal").unwrap()[0].commit_id,
            c2.commit_id
        );

        // Case B: Automatic transparent recovery on normal `WorkspaceScm` read (`read_utf8_file` / `list_workspaces`)
        // without an explicit `recover_incomplete_rollbacks()` call!
        write_torn_crash_image(&reopened_vault);
        assert!(wal_path.exists());
        let (_entry, content) = reopened_scm
            .read_utf8_file("ws_wal", "state.json")
            .expect("normal read must auto-recover pending rollback WAL first");
        assert_eq!(&*content, "{\"gen\":2}");
        assert!(!wal_path.exists());
        assert_eq!(reopened_vault.load_bundle("app_one").unwrap().version, 2);
        assert_eq!(reopened_vault.load_data("app_one").unwrap().revision, 2);
        assert_eq!(reopened_vault.load_bundle("app_two").unwrap().version, 2);
        assert!(!reopened_vault.app_dir("app_deleted").unwrap().exists());
    }

    #[test]
    fn p1_5_workspace_recovery_guidance_and_result_serde_contract() {
        // 1. Idempotent converged no-op: no side effects, empty available_actions, drafts preserved.
        let noop = WorkspaceRecoveryGuidance::from_recovery_outcome(true, 0, false, true, 12, None);
        assert!(!noop.protected_state_changed);
        assert!(noop.available_actions.is_empty());
        assert!(noop.idempotent_noop);
        assert!(noop.drafts_preserved);
        assert_eq!(noop.op_generation, 12);
        assert!(!noop.summary.is_empty());

        // 2. Clean WAL recovery that restored 1 workspace: protected_state_changed == true, action == [Resume].
        let recovered =
            WorkspaceRecoveryGuidance::from_recovery_outcome(true, 1, false, false, 13, None);
        assert!(recovered.protected_state_changed);
        assert_eq!(recovered.available_actions, vec![RecoveryAction::Resume]);
        assert!(!recovered.idempotent_noop);
        assert!(recovered.drafts_preserved);
        assert_eq!(recovered.op_generation, 13);

        // 3. Failed/pending recovery: protected_state_changed == false, full actionable recovery set.
        let failed = WorkspaceRecoveryGuidance::from_recovery_outcome(
            false,
            0,
            true,
            false,
            14,
            Some("symlink obstruction on bundle.enc"),
        );
        assert!(!failed.protected_state_changed);
        assert_eq!(
            failed.available_actions,
            vec![
                RecoveryAction::Retry,
                RecoveryAction::RestorePrevious,
                RecoveryAction::InspectDiagnostics,
                RecoveryAction::ResetAfterConfirmation,
            ]
        );
        assert!(!failed.idempotent_noop);
        assert!(failed.drafts_preserved);
        assert_eq!(failed.op_generation, 14);
        assert!(failed.summary.contains("symlink obstruction on bundle.enc"));

        // 4. Pending block guidance & full WorkspaceRollbackRecoveryResult JSON backward-compat contract.
        let pending_block = WorkspaceRecoveryGuidance::for_pending_block(15);
        assert!(!pending_block.protected_state_changed);
        assert_eq!(pending_block.available_actions.len(), 4);
        assert!(pending_block.drafts_preserved);
        assert_eq!(pending_block.op_generation, 15);

        let receipt = WorkspaceRollbackRecoveryResult {
            ok: false,
            recovered_workspaces: 0,
            pending_chain_snapshots: vec!["snap-1".to_string()],
            recovery_pending: true,
            op_generation: 14,
            cloud_egress_bytes: 0,
            egress_cloud_bytes: 0,
            error_code: Some("rollback_recovery_failed".to_string()),
            error: Some("symlink obstruction on bundle.enc".to_string()),
            recovery_guidance: failed.clone(),
        };
        let encoded = serde_json::to_value(&receipt).expect("serialize recovery result");
        assert_eq!(encoded["ok"], false);
        assert_eq!(encoded["recovered_workspaces"], 0);
        assert_eq!(encoded["recovery_pending"], true);
        assert_eq!(encoded["op_generation"], 14);
        assert_eq!(encoded["cloud_egress_bytes"], 0);
        assert_eq!(encoded["egress_cloud_bytes"], 0);
        assert_eq!(encoded["error_code"], "rollback_recovery_failed");
        assert_eq!(encoded["recovery_guidance"]["idempotent_noop"], false);
        assert_eq!(encoded["recovery_guidance"]["drafts_preserved"], true);
        assert_eq!(
            encoded["recovery_guidance"]["protected_state_changed"],
            false
        );
        assert_eq!(encoded["recovery_guidance"]["op_generation"], 14);
        assert_eq!(
            encoded["recovery_guidance"]["available_actions"],
            serde_json::json!([
                "retry",
                "restore_previous",
                "inspect_diagnostics",
                "reset_after_confirmation"
            ])
        );
        let roundtrip: WorkspaceRollbackRecoveryResult =
            serde_json::from_value(encoded).expect("deserialize recovery result");
        assert_eq!(roundtrip, receipt);
    }
}
