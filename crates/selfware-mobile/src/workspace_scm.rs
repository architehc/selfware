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

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use zeroize::Zeroizing;

use crate::medical_templates::is_ephemeral_only_app_id;
use crate::micro_app::validate_app_id;
use crate::pq_identity::{verify_pq_signature, PqIdentityMaterial};
use crate::vault::{
    atomic_write_file_confined, confined_path_exists, ensure_private_dir_confined,
    read_dir_confined, read_regular_file_confined, verify_confined_path_no_symlinks,
    EncryptedVault, MicroAppDataStore, StoredBundleEnvelope, VaultError, VaultLockMode,
};

/// Schema version for persisted workspace registry, metadata, and commit objects.
pub const WORKSPACE_SCHEMA_VERSION: u32 = 1;

/// Canonical FIPS 204 `ML-DSA-65` domain separation context for signed workspace commits.
pub const COMMIT_SIGNING_CONTEXT: &str = "selfware-ws-commit-v1";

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
    /// Underlying [`EncryptedVault`] I/O, key-zeroization, or AEAD tamper failure.
    #[error("vault error: {0}")]
    Vault(#[from] VaultError),
    /// JSON codec error.
    #[error("workspace JSON codec error: {0}")]
    Json(#[from] serde_json::Error),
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
}

impl Default for WorkspaceRegistry {
    fn default() -> Self {
        Self {
            schema_version: WORKSPACE_SCHEMA_VERSION,
            active_workspace_id: None,
            workspace_ids: Vec::new(),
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
        let normalized_desc = normalize_optional_text("description", description)?;
        let _flock = self.vault.acquire_flock(VaultLockMode::Exclusive)?;

        let mut registry = self.load_registry()?;
        let ws_dir = self.workspace_dir(workspace_id);
        if registry.workspace_ids.iter().any(|id| id == workspace_id)
            || confined_path_exists(self.vault.root_dir(), &ws_dir)?
        {
            return Err(WorkspaceScmError::WorkspaceAlreadyExists {
                workspace_id: workspace_id.to_string(),
            });
        }

        ensure_private_dir_confined(self.vault.root_dir(), &self.workspaces_root())?;
        ensure_private_dir_confined(self.vault.root_dir(), &ws_dir)?;
        ensure_private_dir_confined(self.vault.root_dir(), &self.blobs_dir(workspace_id))?;
        ensure_private_dir_confined(self.vault.root_dir(), &self.commits_dir(workspace_id))?;

        let now = current_unix_secs();
        let mut branches = BTreeMap::new();
        branches.insert(DEFAULT_BRANCH_NAME.to_string(), None);

        let meta = WorkspaceMeta {
            schema_version: WORKSPACE_SCHEMA_VERSION,
            workspace_id: workspace_id.to_string(),
            description: normalized_desc,
            created_at_unix: now,
            updated_at_unix: now,
            active_branch: DEFAULT_BRANCH_NAME.to_string(),
            branches,
            working_files: BTreeMap::new(),
            linked_app_ids: Vec::new(),
            next_commit_seq: 1,
        };
        self.save_meta(workspace_id, &meta)?;

        registry.workspace_ids.push(workspace_id.to_string());
        registry.workspace_ids.sort();
        registry.workspace_ids.dedup();
        if registry.active_workspace_id.is_none() {
            registry.active_workspace_id = Some(workspace_id.to_string());
        }
        self.save_registry(&registry)?;

        self.summarize_meta(&meta, registry.active_workspace_id.as_deref())
    }

    /// List all workspaces and their branch/dirty summaries.
    pub fn list_workspaces(&self) -> Result<WorkspaceListSnapshot, WorkspaceScmError> {
        self.ensure_active_key()?;
        let _flock = self.vault.acquire_flock(VaultLockMode::Shared)?;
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
        let _flock = self.vault.acquire_flock(VaultLockMode::Exclusive)?;
        let mut registry = self.load_registry()?;
        if !registry.workspace_ids.iter().any(|id| id == workspace_id) {
            return Err(WorkspaceScmError::WorkspaceNotFound {
                workspace_id: workspace_id.to_string(),
            });
        }
        let meta = self.load_meta(workspace_id)?;
        registry.active_workspace_id = Some(workspace_id.to_string());
        self.save_registry(&registry)?;
        self.summarize_meta(&meta, registry.active_workspace_id.as_deref())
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
        let _flock = self.vault.acquire_flock(VaultLockMode::Exclusive)?;
        let registry = self.load_registry()?;
        let mut meta = self.load_meta(workspace_id)?;
        if !meta.linked_app_ids.iter().any(|id| id == app_id) {
            meta.linked_app_ids.push(app_id.to_string());
            meta.linked_app_ids.sort();
            meta.updated_at_unix = current_unix_secs();
            self.save_meta(workspace_id, &meta)?;
        }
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

        let _flock = self.vault.acquire_flock(VaultLockMode::Exclusive)?;
        let mut meta = self.load_meta(workspace_id)?;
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
        meta.working_files.insert(norm_path, entry.clone());
        meta.updated_at_unix = now;
        self.save_meta(workspace_id, &meta)?;
        Ok(entry)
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
        let _flock = self.vault.acquire_flock(VaultLockMode::Shared)?;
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
        let _flock = self.vault.acquire_flock(VaultLockMode::Exclusive)?;
        let mut meta = self.load_meta(workspace_id)?;
        let removed = meta.working_files.remove(&norm_path).is_some();
        if removed {
            meta.updated_at_unix = current_unix_secs();
            self.save_meta(workspace_id, &meta)?;
        }
        Ok(removed)
    }

    /// List sorted file entries currently in the workspace working tree.
    pub fn list_files(
        &self,
        workspace_id: &str,
    ) -> Result<Vec<WorkspaceFileEntry>, WorkspaceScmError> {
        self.ensure_active_key()?;
        validate_workspace_id(workspace_id)?;
        let _flock = self.vault.acquire_flock(VaultLockMode::Shared)?;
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
        let _flock = self.vault.acquire_flock(VaultLockMode::Exclusive)?;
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
        let _flock = self.vault.acquire_flock(VaultLockMode::Exclusive)?;

        let mut meta = self.load_meta(workspace_id)?;
        meta.linked_app_ids
            .retain(|id| !is_ephemeral_only_app_id(id));
        meta.working_files
            .retain(|path, _| !is_ephemeral_workspace_path(path));
        let branch = meta.active_branch.clone();
        let parent_commit_id = meta.branches.get(&branch).cloned().flatten();
        let tree = meta.working_files.clone();

        // Ensure all working tree blobs are intact before recording a commit referencing them.
        for entry in tree.values() {
            let _ = self.read_blob_bytes(workspace_id, &entry.sha256, Some(entry.size_bytes))?;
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
                .sign_challenge(commit_id.as_bytes(), COMMIT_SIGNING_CONTEXT)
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
        self.save_meta(workspace_id, &meta)?;

        Ok(CommitReceipt {
            workspace_id: workspace_id.to_string(),
            commit_id,
            parent_commit_id,
            branch,
            message: norm_msg,
            file_count: commit.tree.len(),
            micro_app_checkpoint_count: commit.micro_app_checkpoints.len(),
            created_at_unix,
        })
    }

    /// Walk the active branch from `HEAD` back to root, verifying every commit
    /// hash, every referenced encrypted blob digest, and every attached FIPS 204
    /// `ML-DSA-65` post-quantum attestation pinned to the vault's persisted PQ identity
    /// (when present in `self.vault`) and canonical [`COMMIT_SIGNING_CONTEXT`] fail-closed.
    pub fn verify_commit_chain(
        &self,
        workspace_id: &str,
    ) -> Result<CommitChainVerification, WorkspaceScmError> {
        self.ensure_active_key()?;
        validate_workspace_id(workspace_id)?;
        let _flock = self.vault.acquire_flock(VaultLockMode::Shared)?;
        let persisted_vk = self.read_persisted_vault_dsa_vk_hex(workspace_id)?;
        self.verify_commit_chain_pinned(workspace_id, persisted_vk.as_deref())
    }

    /// Walk the active branch from `HEAD` back to root, verifying every commit hash,
    /// referenced blob digest, canonical [`COMMIT_SIGNING_CONTEXT`], and `ML-DSA-65` signature
    /// pinned to `expected_dsa_vk_hex` (or enforcing single-key chain consistency when `None`).
    pub fn verify_commit_chain_pinned(
        &self,
        workspace_id: &str,
        expected_dsa_vk_hex: Option<&str>,
    ) -> Result<CommitChainVerification, WorkspaceScmError> {
        self.ensure_active_key()?;
        validate_workspace_id(workspace_id)?;
        let _flock = self.vault.acquire_flock(VaultLockMode::Shared)?;
        let mut pinned_vk_norm: Option<String> = match expected_dsa_vk_hex {
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    return Err(WorkspaceScmError::PqAttestationFailed {
                        workspace_id: workspace_id.to_string(),
                        reason: "expected_dsa_vk_hex must not be empty when Some".to_string(),
                    });
                }
                Some(trimmed.to_ascii_lowercase())
            }
            None => None,
        };
        let meta = self.load_meta(workspace_id)?;
        let branch = meta.active_branch.clone();
        let mut cursor = meta.branches.get(&branch).cloned().flatten();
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
            if let Some(att) = &commit.pq_attestation {
                if att.commit_id != commit.commit_id {
                    return Err(WorkspaceScmError::PqAttestationFailed {
                        workspace_id: workspace_id.to_string(),
                        reason: format!("attestation commit_id mismatch on '{cid}'"),
                    });
                }
                if att.alg != "ML-DSA-65" {
                    return Err(WorkspaceScmError::PqAttestationFailed {
                        workspace_id: workspace_id.to_string(),
                        reason: format!(
                            "unexpected attestation algorithm '{}' on '{cid}' (expected 'ML-DSA-65')",
                            att.alg
                        ),
                    });
                }
                if att.context != COMMIT_SIGNING_CONTEXT {
                    return Err(WorkspaceScmError::PqAttestationFailed {
                        workspace_id: workspace_id.to_string(),
                        reason: format!(
                            "unexpected attestation context '{}' on '{cid}' (expected '{COMMIT_SIGNING_CONTEXT}')",
                            att.context
                        ),
                    });
                }
                let att_vk_norm = att.mldsa_vk_hex.trim().to_ascii_lowercase();
                if let Some(ref expected_norm) = pinned_vk_norm {
                    if !crate::ed25519_mesh::ct_eq(att_vk_norm.as_bytes(), expected_norm.as_bytes())
                    {
                        return Err(WorkspaceScmError::PqAttestationFailed {
                            workspace_id: workspace_id.to_string(),
                            reason: format!(
                                "attestation mldsa_vk_hex on '{cid}' does not match pinned vault/device ML-DSA-65 identity"
                            ),
                        });
                    }
                } else {
                    pinned_vk_norm = Some(att_vk_norm.clone());
                }
                let vk_bytes = hex::decode(att.mldsa_vk_hex.trim()).map_err(|e| {
                    WorkspaceScmError::PqAttestationFailed {
                        workspace_id: workspace_id.to_string(),
                        reason: format!("invalid ML-DSA vk hex on '{cid}': {e}"),
                    }
                })?;
                if hex::encode(Sha256::digest(&vk_bytes))
                    != att.mldsa_vk_sha256.trim().to_ascii_lowercase()
                {
                    return Err(WorkspaceScmError::PqAttestationFailed {
                        workspace_id: workspace_id.to_string(),
                        reason: format!("attestation mldsa_vk_sha256 mismatch on '{cid}'"),
                    });
                }
                let sig_bytes = hex::decode(att.mldsa_sig_hex.trim()).map_err(|e| {
                    WorkspaceScmError::PqAttestationFailed {
                        workspace_id: workspace_id.to_string(),
                        reason: format!("invalid ML-DSA sig hex on '{cid}': {e}"),
                    }
                })?;
                let ok = verify_pq_signature(
                    &vk_bytes,
                    commit.commit_id.as_bytes(),
                    COMMIT_SIGNING_CONTEXT,
                    &sig_bytes,
                )
                .map_err(|e| WorkspaceScmError::PqAttestationFailed {
                    workspace_id: workspace_id.to_string(),
                    reason: format!("ML-DSA verification error on '{cid}': {e}"),
                })?;
                if !ok {
                    return Err(WorkspaceScmError::PqAttestationFailed {
                        workspace_id: workspace_id.to_string(),
                        reason: format!("ML-DSA signature invalid on commit '{cid}'"),
                    });
                }
                pq_signed_commits += 1;
            }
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

    fn read_persisted_vault_dsa_vk_hex(
        &self,
        workspace_id: &str,
    ) -> Result<Option<String>, WorkspaceScmError> {
        let id_path = self
            .vault
            .root_dir()
            .join("identity")
            .join("pq_root_v2.enc");
        if !confined_path_exists(self.vault.root_dir(), &id_path)? {
            return Ok(None);
        }
        let raw = read_regular_file_confined(self.vault.root_dir(), &id_path)?;
        let plain = Zeroizing::new(self.vault.decrypt_scoped_bytes(
            "selfware-mobile:v2:pq-identity:root",
            &raw,
            "pq_root_v2.enc",
        )?);
        if plain.len() != 32 {
            return Err(WorkspaceScmError::PqAttestationFailed {
                workspace_id: workspace_id.to_string(),
                reason: "persisted vault PQ identity root has invalid byte length".to_string(),
            });
        }
        let mut root = Zeroizing::new([0u8; 32]);
        root.copy_from_slice(&plain);
        let mat = PqIdentityMaterial::from_root_bytes(root).map_err(|e| {
            WorkspaceScmError::PqAttestationFailed {
                workspace_id: workspace_id.to_string(),
                reason: format!("persisted vault PQ identity is invalid: {e}"),
            }
        })?;
        Ok(Some(mat.public().dsa_public_key_hex.clone()))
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
        let _flock = self.vault.acquire_flock(VaultLockMode::Exclusive)?;
        let registry = self.load_registry()?;
        let mut meta = self.load_meta(workspace_id)?;
        if meta.branches.contains_key(branch_name) {
            return Err(WorkspaceScmError::BranchAlreadyExists {
                workspace_id: workspace_id.to_string(),
                branch: branch_name.to_string(),
            });
        }
        let current_head = meta.branches.get(&meta.active_branch).cloned().flatten();
        meta.branches.insert(branch_name.to_string(), current_head);
        meta.updated_at_unix = current_unix_secs();
        self.save_meta(workspace_id, &meta)?;
        self.summarize_meta(&meta, registry.active_workspace_id.as_deref())
    }

    /// Switch to `branch_name`, failing with [`WorkspaceScmError::DirtyWorkingTree`] if uncommitted changes exist.
    pub fn switch_branch(
        &self,
        workspace_id: &str,
        branch_name: &str,
    ) -> Result<BranchOrRollbackOutcome, WorkspaceScmError> {
        self.ensure_active_key()?;
        validate_workspace_id(workspace_id)?;
        validate_branch_name(branch_name)?;
        let _flock = self.vault.acquire_flock(VaultLockMode::Exclusive)?;
        let mut meta = self.load_meta(workspace_id)?;
        let Some(target_head) = meta.branches.get(branch_name).cloned() else {
            return Err(WorkspaceScmError::BranchNotFound {
                workspace_id: workspace_id.to_string(),
                branch: branch_name.to_string(),
            });
        };

        if self.is_dirty(workspace_id, &meta)? {
            return Err(WorkspaceScmError::DirtyWorkingTree {
                workspace_id: workspace_id.to_string(),
                branch: meta.active_branch.clone(),
            });
        }

        if branch_name == meta.active_branch {
            return Ok(BranchOrRollbackOutcome {
                workspace_id: workspace_id.to_string(),
                branch: meta.active_branch,
                head_commit: target_head,
                file_count: meta.working_files.len(),
                restored_app_count: 0,
            });
        }

        let restored_tree = match &target_head {
            Some(cid) => {
                let commit = self.load_commit(workspace_id, cid)?;
                let mut filtered = BTreeMap::new();
                for (path, entry) in commit.tree {
                    if is_ephemeral_workspace_path(&path) {
                        continue;
                    }
                    let _ =
                        self.read_blob_bytes(workspace_id, &entry.sha256, Some(entry.size_bytes))?;
                    filtered.insert(path, entry);
                }
                filtered
            }
            None => BTreeMap::new(),
        };

        meta.active_branch = branch_name.to_string();
        meta.working_files = restored_tree;
        meta.linked_app_ids
            .retain(|id| !is_ephemeral_only_app_id(id));
        meta.updated_at_unix = current_unix_secs();
        self.save_meta(workspace_id, &meta)?;

        Ok(BranchOrRollbackOutcome {
            workspace_id: workspace_id.to_string(),
            branch: meta.active_branch,
            head_commit: target_head,
            file_count: meta.working_files.len(),
            restored_app_count: 0,
        })
    }

    /// Atomically roll back `workspace_id`'s active branch and working tree (plus any linked
    /// Micro-App checkpoints) to `target_commit_or_branch` (`"HEAD"`, branch name, full 64-char
    /// hex commit ID, or unique `>= 7` hex prefix).
    ///
    /// Verifies the target commit, all file blobs, and all Micro-App checkpoint blobs BEFORE
    /// mutating `meta.enc` or any Micro-App state in [`EncryptedVault`].
    pub fn rollback(
        &self,
        workspace_id: &str,
        target_commit_or_branch: &str,
    ) -> Result<BranchOrRollbackOutcome, WorkspaceScmError> {
        self.ensure_active_key()?;
        validate_workspace_id(workspace_id)?;
        let _flock = self.vault.acquire_flock(VaultLockMode::Exclusive)?;
        let mut meta = self.load_meta(workspace_id)?;
        let target_cid =
            self.resolve_rollback_target(workspace_id, &meta, target_commit_or_branch)?;
        let commit = self.load_commit(workspace_id, &target_cid)?;

        // Verify every referenced file blob before mutating workspace metadata.
        for (path, entry) in &commit.tree {
            if is_ephemeral_workspace_path(path) {
                continue;
            }
            let _ = self.read_blob_bytes(workspace_id, &entry.sha256, Some(entry.size_bytes))?;
        }

        // Verify and decode every linked Micro-App checkpoint before mutating metadata or apps.
        let mut decoded_checkpoints = Vec::with_capacity(commit.micro_app_checkpoints.len());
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
            decoded_checkpoints.push((envelope, data));
        }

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
        self.save_meta(workspace_id, &meta)?;

        for (envelope, data) in &decoded_checkpoints {
            self.vault
                .restore_checkpoint_bundle_and_data(envelope, data)?;
        }

        Ok(BranchOrRollbackOutcome {
            workspace_id: workspace_id.to_string(),
            branch: active_branch,
            head_commit: Some(commit.commit_id),
            file_count: meta.working_files.len(),
            restored_app_count: decoded_checkpoints.len(),
        })
    }

    /// Return the active branch's commit history (newest-first) for `workspace_id`.
    pub fn log(&self, workspace_id: &str) -> Result<Vec<CommitLogEntry>, WorkspaceScmError> {
        self.ensure_active_key()?;
        validate_workspace_id(workspace_id)?;
        let _flock = self.vault.acquire_flock(VaultLockMode::Shared)?;
        let meta = self.load_meta(workspace_id)?;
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
            let (pq_signed, pq_alg, pq_signer_fingerprint_hex) = match commit.pq_attestation {
                Some(att) => (true, Some(att.alg), Some(att.signer_fingerprint_hex)),
                None => (false, None, None),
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
        let _flock = self.vault.acquire_flock(VaultLockMode::Shared)?;
        Ok(self.load_meta(workspace_id)?.active_branch)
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

    fn load_registry(&self) -> Result<WorkspaceRegistry, WorkspaceScmError> {
        let path = self.index_path();
        if !confined_path_exists(self.vault.root_dir(), &path)? {
            return Ok(WorkspaceRegistry::default());
        }
        let raw = read_regular_file_confined(self.vault.root_dir(), &path)?;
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
        Ok(reg)
    }

    fn save_registry(&self, registry: &WorkspaceRegistry) -> Result<(), WorkspaceScmError> {
        ensure_private_dir_confined(self.vault.root_dir(), &self.workspaces_root())?;
        let plaintext = Zeroizing::new(serde_json::to_vec(registry)?);
        let ciphertext = self
            .vault
            .encrypt_scoped_bytes("selfware-mobile:v1:ws-registry", &plaintext)?;
        atomic_write_file_confined(self.vault.root_dir(), &self.index_path(), &ciphertext)?;
        Ok(())
    }

    fn load_meta(&self, workspace_id: &str) -> Result<WorkspaceMeta, WorkspaceScmError> {
        let path = self.meta_path(workspace_id);
        if !confined_path_exists(self.vault.root_dir(), &path)? {
            return Err(WorkspaceScmError::WorkspaceNotFound {
                workspace_id: workspace_id.to_string(),
            });
        }
        let raw = read_regular_file_confined(self.vault.root_dir(), &path)?;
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
        Ok(meta)
    }

    fn save_meta(&self, workspace_id: &str, meta: &WorkspaceMeta) -> Result<(), WorkspaceScmError> {
        let ws_dir = self.workspace_dir(workspace_id);
        ensure_private_dir_confined(self.vault.root_dir(), &ws_dir)?;
        let plaintext = Zeroizing::new(serde_json::to_vec(meta)?);
        let ciphertext = self
            .vault
            .encrypt_scoped_bytes(&meta_aad(workspace_id), &plaintext)?;
        atomic_write_file_confined(
            self.vault.root_dir(),
            &self.meta_path(workspace_id),
            &ciphertext,
        )?;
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
    fn verify_commit_chain_enforces_canonical_context_and_pins_vault_mldsa65_identity() {
        let dir = WsTempDir::new("pq_chain_pin_and_ctx");
        let vault =
            EncryptedVault::open_with_zeroizing_key(&dir.0, EncryptedVault::generate_device_key())
                .expect("open vault");
        let (vault_id, _) =
            PqIdentityMaterial::load_or_create_in_vault(&vault).expect("vault pq identity");
        let attacker_id = PqIdentityMaterial::generate_random().expect("attacker pq identity");

        let scm = WorkspaceScm::new(&vault);
        scm.create_workspace("ws_pin", Some("pinned pq commits"))
            .expect("create ws");
        scm.write_utf8_file("ws_pin", "src/lib.rs", "pub fn v() -> u32 { 1 }\n")
            .expect("write file");
        let c1 = scm
            .commit_signed("ws_pin", "legit signed commit", &vault_id)
            .expect("commit signed");
        let ok_chain = scm
            .verify_commit_chain("ws_pin")
            .expect("verify legit chain");
        assert!(ok_chain.valid);
        assert_eq!(ok_chain.pq_signed_commits, 1);

        // 1. Forged commit signed with valid ML-DSA-65 signature under a non-canonical context MUST fail closed!
        let mut wrong_ctx_commit = scm.load_commit("ws_pin", &c1.commit_id).unwrap();
        let bad_ctx_proof = vault_id
            .sign_challenge(c1.commit_id.as_bytes(), "selfware-other-domain-v1")
            .expect("sign wrong context");
        if let Some(ref mut att) = wrong_ctx_commit.pq_attestation {
            att.context = "selfware-other-domain-v1".to_string();
            att.mldsa_sig_hex = bad_ctx_proof.signature_hex;
        }
        scm.save_commit("ws_pin", &wrong_ctx_commit).unwrap();
        assert!(
            matches!(
                scm.verify_commit_chain("ws_pin"),
                Err(WorkspaceScmError::PqAttestationFailed { .. })
            ),
            "arbitrary non-canonical attestation context must be rejected"
        );

        // Restore legit c1 and test attacker-signed commit when vault has a persisted PQ identity.
        let legit_c1 = {
            let mut restored = wrong_ctx_commit;
            let good_proof = vault_id
                .sign_challenge(c1.commit_id.as_bytes(), COMMIT_SIGNING_CONTEXT)
                .unwrap();
            if let Some(ref mut att) = restored.pq_attestation {
                att.context = COMMIT_SIGNING_CONTEXT.to_string();
                att.mldsa_sig_hex = good_proof.signature_hex;
            }
            restored
        };
        scm.save_commit("ws_pin", &legit_c1).unwrap();
        assert!(scm.verify_commit_chain("ws_pin").unwrap().valid);

        // 2. Commit signed by attacker's unpinned ML-DSA-65 key MUST fail `verify_commit_chain`!
        scm.write_utf8_file("ws_pin", "src/lib.rs", "pub fn v() -> u32 { 2 }\n")
            .unwrap();
        scm.commit_signed("ws_pin", "attacker signed commit", &attacker_id)
            .unwrap();
        assert!(
            matches!(
                scm.verify_commit_chain("ws_pin"),
                Err(WorkspaceScmError::PqAttestationFailed { .. })
            ),
            "attacker-signed commit must fail pinned verify_commit_chain"
        );
        assert!(
            matches!(
                scm.verify_commit_chain_pinned(
                    "ws_pin",
                    Some(&vault_id.public().dsa_public_key_hex),
                ),
                Err(WorkspaceScmError::PqAttestationFailed { .. })
            ),
            "verify_commit_chain_pinned must reject mismatched mldsa_vk_hex"
        );
    }
}
