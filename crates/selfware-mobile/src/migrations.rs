//! Vault Schema Manifest, Crash-Atomic Migration Engine, Quarantine & Live Key Rotation.
//!
//! Extends [`EncryptedVault`] (`SWMV` v1 AES-256-GCM) without SQLite/Room/CoreData dependencies:
//! - Global [`VaultManifest`] persisted at `<vault_root>/vault_manifest.enc` (AAD
//!   `selfware-mobile:v1:vault-manifest`).
//! - Forward-incompatible downgrade protection ([`MigrationError::DowngradeUnsupported`] and
//!   [`VaultError::DowngradeUnsupported`]) distinct from [`VaultError::TamperDetected`].
//! - Exclusive `.migration.lock` (`O_CREAT | O_EXCL | O_NOFOLLOW`), pre-mutation backups,
//!   staged upgraders (`v1 -> v2`), invariant verification, and crash-recovery journal.
//! - Non-destructive corruption quarantine under `<vault_root>/quarantine/` instead of silent
//!   default overwrites for unreadable `prefs/user_prefs_v1.enc` or `triggers/rules_v1.enc`.
//! - Crash-recoverable live key rotation ([`EncryptedVault::rotate_vault_key`]) via dual-key
//!   journals (`rotation_journal.enc` and `rotation_journal_next.enc`) across `apps/`,
//!   `workspaces/`, `prefs/`, `triggers/`, `identity/`, `md_workspaces/`, `assistant/threads/`,
//!   and `vault_manifest.enc`, excluding `exports/`.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use aes_gcm::{
    aead::{Aead, KeyInit, Payload},
    Aes256Gcm, Nonce,
};
use rand::Rng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use zeroize::Zeroizing;

use crate::health_diagnostics::{
    extract_sorted_records, EncryptedTimelineStore, HealthDiagnosticsError, HEALTH_APP_ID,
    HEALTH_TIMELINE_COLLECTION, HEALTH_TIMELINE_RECORD_SCHEMA_VERSION,
};
use crate::local_triggers::{
    LocalTriggerError, LocalTriggerFileEnvelope, LocalTriggerStore, LOCAL_TRIGGERS_AAD,
    LOCAL_TRIGGERS_FILENAME, LOCAL_TRIGGERS_SCHEMA_VERSION,
};
use crate::markdown_context::{
    md_workspace_aad, MarkdownContextError, SovereignMarkdownWorkspace, CANONICAL_SCHEMA_VERSION,
    MD_WORKSPACES_DIR, MD_WORKSPACE_SCHEMA_VERSION,
};
use crate::medical_templates::is_ephemeral_only_app_id;
use crate::micro_app::validate_app_id;
use crate::user_prefs::{
    UserPreferences, UserPreferencesStore, UserPrefsError, USER_PREFS_AAD, USER_PREFS_FILENAME,
    USER_PREFS_SCHEMA_VERSION,
};
use crate::vault::{
    assistant_thread_aad, atomic_write_file_confined, check_json_schema_version,
    confined_path_exists, ensure_private_dir_confined, read_dir_confined,
    read_regular_file_confined, validate_scope_id, verify_confined_path_no_symlinks,
    wipe_single_path, wipe_tree_recursive, EncryptedVault, KeyRotationReceipt, MicroAppDataStore,
    VaultError, BUNDLE_ENVELOPE_SCHEMA_VERSION, DATA_STORE_SCHEMA_VERSION,
};
use crate::workspace_scm::{validate_workspace_id, WORKSPACE_SCHEMA_VERSION};

/// Encrypted global vault schema manifest filename under `<vault_root>/`.
pub const VAULT_MANIFEST_FILENAME: &str = "vault_manifest.enc";

/// AES-256-GCM Associated Authenticated Data label for `vault_manifest.enc`.
pub const VAULT_MANIFEST_AAD: &str = "selfware-mobile:v1:vault-manifest";

/// Current global vault schema version supported by this binary (`v2`).
pub const CURRENT_VAULT_SCHEMA_VERSION: u32 = 2;

/// Current assistant thread payload schema version supported by this binary (`v1`).
pub const CURRENT_ASSISTANT_THREAD_SCHEMA_VERSION: u32 = 1;

/// Exclusive vault migration/rotation lock filename under `<vault_root>/`.
pub const MIGRATION_LOCK_FILENAME: &str = ".migration.lock";

/// Staging directory name under `<vault_root>/` for crash-atomic migration and rotation.
pub const MIGRATION_STAGING_DIR: &str = "migration_staging";

/// Quarantine directory name under `<vault_root>/` for unreadable corrupted stores.
pub const QUARANTINE_DIR: &str = "quarantine";

const ACTIVE_MIGRATION_TX_FILE: &str = "active_tx.enc";
const ACTIVE_MIGRATION_TX_AAD: &str = "selfware-mobile:v1:migration-tx";
const QUARANTINE_META_AAD: &str = "selfware-mobile:v1:quarantine-meta";
const ROTATION_JOURNAL_FILENAME: &str = "rotation_journal.enc";
const ROTATION_JOURNAL_AAD: &str = "selfware-mobile:v1:rotation-journal";
const ROTATION_JOURNAL_NEXT_FILENAME: &str = "rotation_journal_next.enc";
const ROTATION_JOURNAL_NEXT_AAD: &str = "selfware-mobile:v1:rotation-journal-next";

const PQ_IDENTITY_AAD: &str = "selfware-mobile:v2:pq-identity:root";
const WS_REGISTRY_AAD: &str = "selfware-mobile:v1:ws-registry";

const SWMV_MAGIC: &[u8; 4] = b"SWMV";
const SWMV_VERSION: u8 = 1;
const SWMV_NONCE_LEN: usize = 12;
const SWMV_MIN_LEN: usize = 33;

/// Typed errors returned by [`MigrationEngine`] and vault manifest operations.
#[derive(Debug, Error)]
pub enum MigrationError {
    /// Persisted vault or artifact schema version is newer than this binary supports.
    #[error(
        "downgrade unsupported for '{artifact}': found version {found_version}, max supported {max_supported}"
    )]
    DowngradeUnsupported {
        /// Artifact path or identifier.
        artifact: String,
        /// Schema version found on disk.
        found_version: u32,
        /// Maximum schema version supported by this binary.
        max_supported: u32,
    },
    /// Another migration or key-rotation transaction already holds `.migration.lock`.
    #[error("vault migration lock is already held at '{lock_path}'")]
    LockContended {
        /// Lock file path.
        lock_path: String,
    },
    /// Pre- or post-migration checksum/digest check failed.
    #[error("migration checksum mismatch for '{artifact}': expected {expected}, actual {actual}")]
    ChecksumMismatch {
        /// Artifact path or identifier.
        artifact: String,
        /// Expected SHA-256 hex digest.
        expected: String,
        /// Actual SHA-256 hex digest.
        actual: String,
    },
    /// Migration staging state or active journal is corrupt or inconsistent.
    #[error("corrupt migration staging state: {reason}")]
    CorruptStaging {
        /// Failure detail.
        reason: String,
    },
    /// Underlying encrypted vault error.
    #[error("vault error during migration: {0}")]
    Vault(VaultError),
    /// Underlying user preferences validation or persistence error.
    #[error("user preferences error during migration: {0}")]
    UserPrefs(UserPrefsError),
    /// Underlying local trigger validation or persistence error.
    #[error("local trigger error during migration: {0}")]
    LocalTrigger(LocalTriggerError),
    /// Underlying health diagnostics validation or persistence error.
    #[error("health diagnostics error during migration: {0}")]
    HealthDiagnostics(HealthDiagnosticsError),
    /// Underlying sovereign markdown workspace validation or persistence error.
    #[error("markdown workspace error during migration: {0}")]
    MarkdownContext(MarkdownContextError),
    /// JSON codec error during migration.
    #[error("migration JSON error: {0}")]
    Json(#[from] serde_json::Error),
    /// Filesystem I/O or confinement failure.
    #[error("migration I/O error on '{path}': {reason}")]
    Io {
        /// Target filesystem path.
        path: String,
        /// Error detail.
        reason: String,
    },
}

impl From<VaultError> for MigrationError {
    fn from(err: VaultError) -> Self {
        match err {
            VaultError::DowngradeUnsupported {
                artifact,
                found_version,
                max_supported,
            } => Self::DowngradeUnsupported {
                artifact,
                found_version,
                max_supported,
            },
            VaultError::MigrationLocked { lock_path } => Self::LockContended { lock_path },
            other => Self::Vault(other),
        }
    }
}

impl From<UserPrefsError> for MigrationError {
    fn from(err: UserPrefsError) -> Self {
        match err {
            UserPrefsError::Vault(v) => Self::from(v),
            other => Self::UserPrefs(other),
        }
    }
}

impl From<LocalTriggerError> for MigrationError {
    fn from(err: LocalTriggerError) -> Self {
        match err {
            LocalTriggerError::Vault(v) => Self::from(v),
            other => Self::LocalTrigger(other),
        }
    }
}

impl From<HealthDiagnosticsError> for MigrationError {
    fn from(err: HealthDiagnosticsError) -> Self {
        match err {
            HealthDiagnosticsError::Vault(v) => Self::from(v),
            other => Self::HealthDiagnostics(other),
        }
    }
}

impl From<MarkdownContextError> for MigrationError {
    fn from(err: MarkdownContextError) -> Self {
        Self::MarkdownContext(err)
    }
}

/// Lifecycle phase of a migration or recovery transaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MigrationStatus {
    /// Pre-flight checks passed; staging workspace initialized.
    Preparing,
    /// Pre-mutation backups captured and verified.
    BackedUp,
    /// Upgraded encrypted payloads staged and invariant-verified.
    Staged,
    /// Atomically swapping staged payloads into live vault paths.
    Swapping,
    /// All live targets and manifest verified and committed.
    Committed,
    /// Interrupted swap rolled back cleanly from backup.
    RolledBack,
    /// Migration failed before commit.
    Failed,
}

/// Append-only audit receipt stored inside [`VaultManifest::migration_history`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationReceipt {
    /// Unique transaction identifier (`tx_<unix>_<hex>`).
    pub tx_id: String,
    /// Vault schema version before this migration.
    pub from_version: u32,
    /// Vault schema version after this migration.
    pub to_version: u32,
    /// Relative paths of artifacts written or upgraded in this transaction.
    pub migrated_artifacts: Vec<String>,
    /// Deterministic SHA-256 over pre-migration artifact inventory digests.
    pub checksum_before: String,
    /// Deterministic SHA-256 over post-migration artifact inventory digests.
    pub checksum_after: String,
    /// Unix epoch seconds when the transaction completed.
    pub executed_at_unix: u64,
    /// Final transaction outcome status.
    pub status: MigrationStatus,
}

/// Metadata describing an unreadable corrupted store moved to `<vault_root>/quarantine/`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuarantinedArtifact {
    /// Original relative path inside `<vault_root>/` (e.g., `prefs/user_prefs_v1.enc`).
    pub original_rel_path: String,
    /// Destination relative path inside `<vault_root>/quarantine/`.
    pub quarantine_rel_path: String,
    /// Human-readable error explaining why the artifact was quarantined.
    pub reason: String,
    /// Unix epoch seconds when quarantine occurred.
    pub quarantined_at_unix: u64,
}

/// Global encrypted vault schema registry persisted at `<vault_root>/vault_manifest.enc`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultManifest {
    /// Global vault schema version (`2`).
    pub vault_schema_version: u32,
    /// Supported `StoredBundleEnvelope` schema version.
    pub app_envelope_schema_version: u32,
    /// Supported `MicroAppDataStore` schema version.
    pub data_store_schema_version: u32,
    /// Supported `UserPreferences` schema version.
    pub prefs_schema_version: u32,
    /// Supported `LocalTriggerFileEnvelope` schema version.
    pub triggers_schema_version: u32,
    /// Supported `WorkspaceScm` schema version.
    pub workspace_schema_version: u32,
    /// Supported `StoredMarkdownWorkspaceEnvelope` schema version.
    pub md_workspace_schema_version: u32,
    /// Supported assistant thread envelope schema version.
    pub assistant_thread_schema_version: u32,
    /// Monotonic vault encryption key epoch (`1` initially, incremented on each key rotation).
    pub key_epoch: u64,
    /// Unix epoch seconds when the manifest was first created.
    pub created_at_unix: u64,
    /// Unix epoch seconds of the most recent migration.
    pub last_migrated_at_unix: u64,
    /// Append-only migration audit history.
    #[serde(default)]
    pub migration_history: Vec<MigrationReceipt>,
}

impl VaultManifest {
    /// Construct a fresh manifest at the current supported versions for `key_epoch`.
    pub fn current_for_epoch(key_epoch: u64, now_unix: u64) -> Self {
        Self {
            vault_schema_version: CURRENT_VAULT_SCHEMA_VERSION,
            app_envelope_schema_version: BUNDLE_ENVELOPE_SCHEMA_VERSION,
            data_store_schema_version: DATA_STORE_SCHEMA_VERSION,
            prefs_schema_version: USER_PREFS_SCHEMA_VERSION,
            triggers_schema_version: LOCAL_TRIGGERS_SCHEMA_VERSION,
            workspace_schema_version: WORKSPACE_SCHEMA_VERSION,
            md_workspace_schema_version: MD_WORKSPACE_SCHEMA_VERSION,
            assistant_thread_schema_version: CURRENT_ASSISTANT_THREAD_SCHEMA_VERSION,
            key_epoch: key_epoch.max(1),
            created_at_unix: now_unix,
            last_migrated_at_unix: now_unix,
            migration_history: Vec::new(),
        }
    }
}

/// Read-only vault health, version, and corruption triage status returned by
/// [`MigrationEngine::inspect_vault_health`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultHealthStatus {
    /// Vault schema version supported by the running binary.
    pub current_vault_schema: u32,
    /// Vault schema version detected on disk (`1` for legacy pre-manifest vaults).
    pub detected_vault_schema: u32,
    /// Whether `vault_manifest.enc` exists on disk.
    pub manifest_present: bool,
    /// Active key epoch (`1` if no manifest exists).
    pub key_epoch: u64,
    /// `true` if a `v1 -> v2` migration or legacy store upgrade is pending.
    pub needs_migration: bool,
    /// `true` if any persisted artifact declares a version newer than this binary supports.
    pub downgrade_blocked: bool,
    /// Diagnostic detail when `downgrade_blocked == true`.
    pub downgrade_detail: Option<String>,
    /// `true` if an interrupted migration journal (`active_tx.enc`) is present.
    pub interrupted_migration_present: bool,
    /// `true` if an interrupted key-rotation journal is present.
    pub interrupted_key_rotation_present: bool,
    /// Artifacts previously moved to `quarantine/`.
    pub quarantined_files: Vec<QuarantinedArtifact>,
    /// Live stores that currently fail decryption/validation (not yet quarantined).
    pub unreadable_stores: Vec<String>,
    /// Cloud network egress bytes transmitted (ALWAYS `0`).
    pub cloud_egress_bytes: u64,
}

/// Configuration options controlling [`MigrationEngine::migrate_vault`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MigrationOptions {
    /// When `true`, move unreadable/corrupt `prefs` or `triggers` files to `quarantine/`
    /// instead of failing closed or silently overwriting them.
    pub quarantine_unreadable_stores: bool,
}

/// Structured outcome returned by [`MigrationEngine::migrate_vault`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultMigrationReport {
    /// Active vault schema version after migration completes.
    pub current_vault_schema: u32,
    /// Vault schema version observed prior to migration.
    pub previous_vault_schema: u32,
    /// `true` when the vault was already at the current schema with no mutations performed.
    pub already_current: bool,
    /// `true` when an interrupted migration transaction was recovered before migrating.
    pub recovered_interrupted_tx: bool,
    /// Relative paths of items upgraded or created during this run.
    pub migrated_items: Vec<String>,
    /// `true` when forward-incompatible downgrade protection blocked mutation.
    pub downgrade_blocked: bool,
    /// Any unreadable stores quarantined during this migration run.
    pub quarantined_files: Vec<QuarantinedArtifact>,
    /// Committed migration receipt when mutations occurred.
    pub receipt: Option<MigrationReceipt>,
    /// Cloud network egress bytes transmitted (ALWAYS `0`).
    pub cloud_egress_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StagedTargetRecord {
    live_rel_path: String,
    backup_rel_path: String,
    staged_rel_path: String,
    aad: String,
    had_original: bool,
    before_sha256: Option<String>,
    after_sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ActiveMigrationTx {
    tx_id: String,
    from_version: u32,
    to_version: u32,
    phase: MigrationStatus,
    targets: Vec<StagedTargetRecord>,
    pending_receipt: MigrationReceipt,
}

const fn default_had_original_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct KeyRotationJournalEntry {
    rel_path: String,
    aad: String,
    area: String,
    backup_rel_path: String,
    staged_rel_path: String,
    old_cipher_sha256: String,
    new_cipher_sha256: String,
    #[serde(default = "default_had_original_true")]
    had_original: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct KeyRotationJournal {
    tx_id: String,
    previous_key_epoch: u64,
    new_key_epoch: u64,
    phase: MigrationStatus,
    entries: Vec<KeyRotationJournalEntry>,
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MigrationFaultInjection {
    AfterStaged,
    MidSwappingAfterFirstFile,
    PostSwapBeforeManifest,
    AfterJournalDeletedBeforeStagingWipe,
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyRotationFaultInjection {
    AfterStaged,
    MidSwappingAfterFirstFile,
    AfterJournalDeletedBeforeStagingWipe,
}

/// Crash-atomic vault schema inspector and migration runner.
pub struct MigrationEngine;

impl MigrationEngine {
    /// Load and validate `vault_manifest.enc` if present (`Ok(None)` for legacy pre-manifest vaults).
    pub fn load_manifest(vault: &EncryptedVault) -> Result<Option<VaultManifest>, MigrationError> {
        if vault.is_key_zeroized() {
            return Err(MigrationError::Vault(VaultError::WeakKey));
        }
        let manifest_path = vault.root_dir().join(VAULT_MANIFEST_FILENAME);
        if !confined_path_exists(vault.root_dir(), &manifest_path)? {
            return Ok(None);
        }
        let raw = read_regular_file_confined(vault.root_dir(), &manifest_path)?;
        let plaintext = Zeroizing::new(vault.decrypt_scoped_bytes(
            VAULT_MANIFEST_AAD,
            &raw,
            VAULT_MANIFEST_FILENAME,
        )?);
        let value: serde_json::Value = serde_json::from_slice(&plaintext).map_err(|e| {
            MigrationError::Vault(VaultError::TamperDetected {
                artifact: VAULT_MANIFEST_FILENAME.to_string(),
                reason: format!("corrupt vault manifest JSON: {e}"),
            })
        })?;
        check_manifest_value_versions(&value)?;
        let manifest: VaultManifest = serde_json::from_value(value).map_err(|e| {
            MigrationError::Vault(VaultError::TamperDetected {
                artifact: VAULT_MANIFEST_FILENAME.to_string(),
                reason: format!("malformed vault manifest fields: {e}"),
            })
        })?;
        validate_manifest_versions(&manifest)?;
        Ok(Some(manifest))
    }

    /// Perform a strictly read-only inspection of vault schema state, downgrade hazards,
    /// interrupted journals, quarantined artifacts, and unreadable stores.
    pub fn inspect_vault_health(
        vault: &EncryptedVault,
    ) -> Result<VaultHealthStatus, MigrationError> {
        if vault.is_key_zeroized() {
            return Err(MigrationError::Vault(VaultError::WeakKey));
        }
        let root = vault.root_dir();
        let active_tx_path = root
            .join(MIGRATION_STAGING_DIR)
            .join(ACTIVE_MIGRATION_TX_FILE);
        let interrupted_migration_present = confined_path_exists(root, &active_tx_path)?;
        let interrupted_key_rotation_present =
            confined_path_exists(root, &root.join(ROTATION_JOURNAL_FILENAME))?
                || confined_path_exists(root, &root.join(ROTATION_JOURNAL_NEXT_FILENAME))?;
        let mut status = VaultHealthStatus {
            current_vault_schema: CURRENT_VAULT_SCHEMA_VERSION,
            detected_vault_schema: 1,
            manifest_present: false,
            key_epoch: 1,
            needs_migration: false,
            downgrade_blocked: false,
            downgrade_detail: None,
            interrupted_migration_present,
            interrupted_key_rotation_present,
            quarantined_files: Vec::new(),
            unreadable_stores: Vec::new(),
            cloud_egress_bytes: 0,
        };

        let (quarantined_files, mut unreadable_quarantine_meta) =
            match load_quarantined_metadata_for_health(vault) {
                Ok(pair) => pair,
                Err(MigrationError::DowngradeUnsupported {
                    artifact,
                    found_version,
                    max_supported,
                }) => {
                    status.downgrade_blocked = true;
                    status.downgrade_detail = Some(format!(
                        "{artifact} declares schema v{found_version} (max supported v{max_supported})"
                    ));
                    return Ok(status);
                }
                Err(other) => return Err(other),
            };
        status.quarantined_files = quarantined_files;
        status
            .unreadable_stores
            .append(&mut unreadable_quarantine_meta);

        match Self::load_manifest(vault) {
            Ok(Some(manifest)) => {
                status.manifest_present = true;
                status.detected_vault_schema = manifest.vault_schema_version;
                status.key_epoch = manifest.key_epoch;
                if manifest.vault_schema_version < CURRENT_VAULT_SCHEMA_VERSION {
                    status.needs_migration = true;
                }
            }
            Ok(None) => {
                status.manifest_present = false;
                status.detected_vault_schema = 1;
                status.needs_migration = true;
            }
            Err(MigrationError::DowngradeUnsupported {
                artifact,
                found_version,
                max_supported,
            }) => {
                status.detected_vault_schema = found_version;
                status.downgrade_blocked = true;
                status.downgrade_detail = Some(format!(
                    "{artifact} declares schema v{found_version} (max supported v{max_supported})"
                ));
                return Ok(status);
            }
            Err(other) => return Err(other),
        }

        // Probe UserPreferences read-only.
        let prefs_rel = Path::new("prefs").join(USER_PREFS_FILENAME);
        if confined_path_exists(root, &root.join(&prefs_rel))? {
            match vault.read_scoped_encrypted_bytes(&prefs_rel, USER_PREFS_AAD) {
                Ok(Some(plain)) => {
                    if let Err(err) = check_json_schema_version(
                        &plain,
                        USER_PREFS_FILENAME,
                        USER_PREFS_SCHEMA_VERSION,
                    ) {
                        match err {
                            VaultError::DowngradeUnsupported {
                                artifact,
                                found_version,
                                max_supported,
                            } => {
                                status.downgrade_blocked = true;
                                status.downgrade_detail = Some(format!(
                                    "{artifact} declares schema v{found_version} (max supported v{max_supported})"
                                ));
                                return Ok(status);
                            }
                            _ => {
                                status
                                    .unreadable_stores
                                    .push(format!("prefs/{USER_PREFS_FILENAME}"));
                            }
                        }
                    } else {
                        if json_lacks_schema_version(&plain) {
                            status.needs_migration = true;
                        }
                        match UserPreferencesStore::load_or_default(vault) {
                            Ok(_) => {}
                            Err(UserPrefsError::Vault(VaultError::DowngradeUnsupported {
                                artifact,
                                found_version,
                                max_supported,
                            })) => {
                                status.downgrade_blocked = true;
                                status.downgrade_detail = Some(format!(
                                    "{artifact} declares schema v{found_version} (max supported v{max_supported})"
                                ));
                                return Ok(status);
                            }
                            Err(UserPrefsError::Vault(err @ VaultError::Io { .. }))
                            | Err(UserPrefsError::Vault(err @ VaultError::WeakKey)) => {
                                return Err(MigrationError::Vault(err));
                            }
                            Err(_) => {
                                status
                                    .unreadable_stores
                                    .push(format!("prefs/{USER_PREFS_FILENAME}"));
                            }
                        }
                    }
                }
                Ok(None) => {}
                Err(VaultError::DowngradeUnsupported {
                    artifact,
                    found_version,
                    max_supported,
                }) => {
                    status.downgrade_blocked = true;
                    status.downgrade_detail = Some(format!(
                        "{artifact} declares schema v{found_version} (max supported v{max_supported})"
                    ));
                    return Ok(status);
                }
                Err(err @ VaultError::Io { .. }) | Err(err @ VaultError::WeakKey) => {
                    return Err(MigrationError::Vault(err));
                }
                Err(_) => {
                    status
                        .unreadable_stores
                        .push(format!("prefs/{USER_PREFS_FILENAME}"));
                }
            }
        }

        // Probe LocalTriggerStore read-only.
        let triggers_rel = Path::new("triggers").join(LOCAL_TRIGGERS_FILENAME);
        if confined_path_exists(root, &root.join(&triggers_rel))? {
            match vault.read_scoped_encrypted_bytes(&triggers_rel, LOCAL_TRIGGERS_AAD) {
                Ok(Some(plain)) => {
                    if let Ok(serde_json::Value::Array(_)) = serde_json::from_slice(&plain) {
                        status.needs_migration = true;
                    }
                    match LocalTriggerStore::load_or_default(vault) {
                        Ok(_) => {}
                        Err(LocalTriggerError::Vault(VaultError::DowngradeUnsupported {
                            artifact,
                            found_version,
                            max_supported,
                        })) => {
                            status.downgrade_blocked = true;
                            status.downgrade_detail = Some(format!(
                                "{artifact} declares schema v{found_version} (max supported v{max_supported})"
                            ));
                            return Ok(status);
                        }
                        Err(LocalTriggerError::Vault(err @ VaultError::Io { .. }))
                        | Err(LocalTriggerError::Vault(err @ VaultError::WeakKey)) => {
                            return Err(MigrationError::Vault(err));
                        }
                        Err(_) => {
                            status
                                .unreadable_stores
                                .push(format!("triggers/{LOCAL_TRIGGERS_FILENAME}"));
                        }
                    }
                }
                Ok(None) => {}
                Err(VaultError::DowngradeUnsupported {
                    artifact,
                    found_version,
                    max_supported,
                }) => {
                    status.downgrade_blocked = true;
                    status.downgrade_detail = Some(format!(
                        "{artifact} declares schema v{found_version} (max supported v{max_supported})"
                    ));
                    return Ok(status);
                }
                Err(err @ VaultError::Io { .. }) | Err(err @ VaultError::WeakKey) => {
                    return Err(MigrationError::Vault(err));
                }
                Err(_) => {
                    status
                        .unreadable_stores
                        .push(format!("triggers/{LOCAL_TRIGGERS_FILENAME}"));
                }
            }
        }

        // Probe installed apps read-only (including HealthTimelineRecord & snapshots).
        for app_id in discover_app_subdirs(vault)? {
            if is_ephemeral_only_app_id(&app_id) {
                continue;
            }
            let bundle_path = root.join("apps").join(&app_id).join("bundle.enc");
            if confined_path_exists(root, &bundle_path)? {
                match vault.load_bundle_envelope(&app_id) {
                    Ok(_) => {}
                    Err(VaultError::DowngradeUnsupported {
                        artifact,
                        found_version,
                        max_supported,
                    }) => {
                        status.downgrade_blocked = true;
                        status.downgrade_detail = Some(format!(
                            "{artifact} declares schema v{found_version} (max supported v{max_supported})"
                        ));
                        return Ok(status);
                    }
                    Err(err @ VaultError::Io { .. }) | Err(err @ VaultError::WeakKey) => {
                        return Err(MigrationError::Vault(err));
                    }
                    Err(_) => {
                        status
                            .unreadable_stores
                            .push(format!("apps/{app_id}/bundle.enc"));
                    }
                }
            }
            let data_rel = PathBuf::from("apps").join(&app_id).join("data.enc");
            if confined_path_exists(root, &root.join(&data_rel))? {
                let aad = format!("selfware-mobile:v1:{app_id}:data");
                match vault.read_scoped_encrypted_bytes(&data_rel, &aad) {
                    Ok(Some(plain)) => {
                        if json_lacks_schema_version(&plain) {
                            status.needs_migration = true;
                        }
                        if app_id == HEALTH_APP_ID && health_records_lack_schema_version(&plain) {
                            status.needs_migration = true;
                        }
                        match vault.load_data(&app_id) {
                            Ok(store) => {
                                if app_id == HEALTH_APP_ID {
                                    match extract_sorted_records(&store) {
                                        Ok(_) => {}
                                        Err(HealthDiagnosticsError::Vault(
                                            VaultError::DowngradeUnsupported {
                                                artifact,
                                                found_version,
                                                max_supported,
                                            },
                                        )) => {
                                            status.downgrade_blocked = true;
                                            status.downgrade_detail = Some(format!(
                                                "{artifact} declares schema v{found_version} (max supported v{max_supported})"
                                            ));
                                            return Ok(status);
                                        }
                                        Err(HealthDiagnosticsError::Vault(
                                            err @ VaultError::Io { .. },
                                        ))
                                        | Err(HealthDiagnosticsError::Vault(
                                            err @ VaultError::WeakKey,
                                        )) => {
                                            return Err(MigrationError::Vault(err));
                                        }
                                        Err(_) => {
                                            status
                                                .unreadable_stores
                                                .push(format!("apps/{app_id}/data.enc"));
                                        }
                                    }
                                }
                            }
                            Err(VaultError::DowngradeUnsupported {
                                artifact,
                                found_version,
                                max_supported,
                            }) => {
                                status.downgrade_blocked = true;
                                status.downgrade_detail = Some(format!(
                                    "{artifact} declares schema v{found_version} (max supported v{max_supported})"
                                ));
                                return Ok(status);
                            }
                            Err(err @ VaultError::Io { .. }) | Err(err @ VaultError::WeakKey) => {
                                return Err(MigrationError::Vault(err));
                            }
                            Err(_) => {
                                status
                                    .unreadable_stores
                                    .push(format!("apps/{app_id}/data.enc"));
                            }
                        }
                    }
                    Ok(None) => {}
                    Err(VaultError::DowngradeUnsupported {
                        artifact,
                        found_version,
                        max_supported,
                    }) => {
                        status.downgrade_blocked = true;
                        status.downgrade_detail = Some(format!(
                            "{artifact} declares schema v{found_version} (max supported v{max_supported})"
                        ));
                        return Ok(status);
                    }
                    Err(err @ VaultError::Io { .. }) | Err(err @ VaultError::WeakKey) => {
                        return Err(MigrationError::Vault(err));
                    }
                    Err(_) => {
                        status
                            .unreadable_stores
                            .push(format!("apps/{app_id}/data.enc"));
                    }
                }
            }
            for (snap_rel, snap_err) in inspect_app_snapshots_health(vault, &app_id)? {
                match snap_err {
                    MigrationError::DowngradeUnsupported {
                        artifact,
                        found_version,
                        max_supported,
                    } => {
                        status.downgrade_blocked = true;
                        status.downgrade_detail = Some(format!(
                            "{artifact} declares schema v{found_version} (max supported v{max_supported})"
                        ));
                        return Ok(status);
                    }
                    MigrationError::Io { .. }
                    | MigrationError::Vault(VaultError::Io { .. } | VaultError::WeakKey) => {
                        return Err(snap_err);
                    }
                    _ => {
                        status.unreadable_stores.push(snap_rel);
                    }
                }
            }
        }

        // Probe md_workspaces/<scope_id>/workspace.enc read-only.
        for scope_id in discover_md_workspace_subdirs(vault)? {
            match inspect_md_workspace_store(vault, &scope_id) {
                Ok(()) => {}
                Err(MigrationError::DowngradeUnsupported {
                    artifact,
                    found_version,
                    max_supported,
                }) => {
                    status.downgrade_blocked = true;
                    status.downgrade_detail = Some(format!(
                        "{artifact} declares schema v{found_version} (max supported v{max_supported})"
                    ));
                    return Ok(status);
                }
                Err(err @ MigrationError::Io { .. })
                | Err(err @ MigrationError::Vault(VaultError::Io { .. } | VaultError::WeakKey)) => {
                    return Err(err);
                }
                Err(_) => {
                    status
                        .unreadable_stores
                        .push(format!("{MD_WORKSPACES_DIR}/{scope_id}/workspace.enc"));
                }
            }
        }

        // Probe assistant/threads/<thread_id>.enc read-only.
        for thread_id in discover_assistant_thread_ids(vault)? {
            match inspect_assistant_thread_store(vault, &thread_id) {
                Ok(()) => {}
                Err(MigrationError::DowngradeUnsupported {
                    artifact,
                    found_version,
                    max_supported,
                }) => {
                    status.downgrade_blocked = true;
                    status.downgrade_detail = Some(format!(
                        "{artifact} declares schema v{found_version} (max supported v{max_supported})"
                    ));
                    return Ok(status);
                }
                Err(err @ MigrationError::Io { .. })
                | Err(err @ MigrationError::Vault(VaultError::Io { .. } | VaultError::WeakKey)) => {
                    return Err(err);
                }
                Err(_) => {
                    status
                        .unreadable_stores
                        .push(format!("assistant/threads/{thread_id}.enc"));
                }
            }
        }

        // Probe workspaces/* and identity/pq_root_v2.enc read-only.
        for (rel_path, err) in inspect_workspaces_and_identity_health(vault)? {
            match err {
                MigrationError::DowngradeUnsupported {
                    artifact,
                    found_version,
                    max_supported,
                } => {
                    status.downgrade_blocked = true;
                    status.downgrade_detail = Some(format!(
                        "{artifact} declares schema v{found_version} (max supported v{max_supported})"
                    ));
                    return Ok(status);
                }
                MigrationError::Io { .. }
                | MigrationError::Vault(VaultError::Io { .. } | VaultError::WeakKey) => {
                    return Err(err);
                }
                _ => {
                    status.unreadable_stores.push(rel_path);
                }
            }
        }

        Ok(status)
    }

    /// Recover any interrupted migration journal (`migration_staging/active_tx.enc`) under
    /// exclusive advisory `.migration.lock` and transaction-wide writer coordination.
    /// Returns `Ok(true)` if recovery ran, `Ok(false)` if clean.
    pub fn recover_interrupted_migration(vault: &EncryptedVault) -> Result<bool, MigrationError> {
        if vault.is_key_zeroized() {
            return Err(MigrationError::Vault(VaultError::WeakKey));
        }
        let _lock = MigrationLockGuard::acquire(vault.root_dir())?;
        let _tx_guard = vault.begin_whole_vault_transaction(true)?;
        Self::recover_interrupted_migration_locked(vault)
    }

    fn recover_interrupted_migration_locked(
        vault: &EncryptedVault,
    ) -> Result<bool, MigrationError> {
        let root = vault.root_dir();
        let active_tx_rel = PathBuf::from(MIGRATION_STAGING_DIR).join(ACTIVE_MIGRATION_TX_FILE);
        let active_tx_abs = root.join(&active_tx_rel);
        if !confined_path_exists(root, &active_tx_abs)? {
            let _ = sweep_orphan_staging_entries_locked(root)?;
            return Ok(false);
        }

        let Some(tx_plain) =
            vault.read_scoped_encrypted_bytes(&active_tx_rel, ACTIVE_MIGRATION_TX_AAD)?
        else {
            let _ = sweep_orphan_staging_entries_locked(root)?;
            return Ok(false);
        };
        let tx: ActiveMigrationTx =
            serde_json::from_slice(&tx_plain).map_err(|e| MigrationError::CorruptStaging {
                reason: format!("corrupt active migration transaction journal: {e}"),
            })?;

        let all_live_match_after = !tx.targets.is_empty()
            && tx.targets.iter().all(|target| {
                let live_path = root.join(&target.live_rel_path);
                match read_regular_file_confined(root, &live_path) {
                    Ok(bytes) => sha256_hex_bytes(&bytes) == target.after_sha256,
                    Err(_) => false,
                }
            });

        let manifest_matches_after = if all_live_match_after {
            Self::load_manifest(vault)
                .ok()
                .flatten()
                .is_some_and(|m| m.vault_schema_version == tx.to_version)
        } else {
            false
        };

        if all_live_match_after && manifest_matches_after {
            // Manifest and all live targets already reached the committed post-swap state:
            // verify every live target decrypts cleanly, then finalize `.vault_key_check` and
            // active key epoch without swallowing post-commit errors (`V2`, `P1 #4`).
            for target in &tx.targets {
                let live_bytes =
                    read_regular_file_confined(root, &root.join(&target.live_rel_path))?;
                let _ =
                    vault.decrypt_scoped_bytes(&target.aad, &live_bytes, &target.live_rel_path)?;
            }
            crate::vault::write_vault_key_check_confined(root, vault.vault_key_bytes())?;
            let m = Self::load_manifest(vault)?.ok_or_else(|| MigrationError::CorruptStaging {
                reason: "vault_manifest.enc missing after committed migration state".to_string(),
            })?;
            if m.vault_schema_version != tx.to_version {
                return Err(MigrationError::CorruptStaging {
                    reason: format!(
                        "vault_manifest.enc version {} mismatches committed target {}",
                        m.vault_schema_version, tx.to_version
                    ),
                });
            }
            vault
                .coordinator()
                .advance_key_epoch(m.key_epoch.max(1), vault.vault_key_bytes());
            vault.set_handle_key_epoch(m.key_epoch.max(1));
        } else if tx.phase == MigrationStatus::Committed {
            // Journal already recorded `Committed`: 2-pass atomic forward swap (`V2`, `P1 #4`).
            // Pass 1: Read, SHA-256 verify, and AEAD-decrypt EVERY target before mutating any live
            // file on disk so corrupt/missing staged blobs fail closed with zero partial writes.
            let mut planned_forward_writes: Vec<(PathBuf, Vec<u8>)> = Vec::new();
            for target in &tx.targets {
                let live_abs = root.join(&target.live_rel_path);
                let live_ok = match read_regular_file_confined(root, &live_abs) {
                    Ok(bytes) => {
                        sha256_hex_bytes(&bytes) == target.after_sha256
                            && vault
                                .decrypt_scoped_bytes(&target.aad, &bytes, &target.live_rel_path)
                                .is_ok()
                    }
                    Err(_) => false,
                };
                if !live_ok {
                    let staged_abs = root.join(&target.staged_rel_path);
                    let staged_bytes = read_regular_file_confined(root, &staged_abs)?;
                    let actual_sha = sha256_hex_bytes(&staged_bytes);
                    if actual_sha != target.after_sha256 {
                        return Err(MigrationError::ChecksumMismatch {
                            artifact: target.staged_rel_path.clone(),
                            expected: target.after_sha256.clone(),
                            actual: actual_sha,
                        });
                    }
                    let plain = vault.decrypt_scoped_bytes(
                        &target.aad,
                        &staged_bytes,
                        &target.staged_rel_path,
                    )?;
                    if target.live_rel_path == VAULT_MANIFEST_FILENAME {
                        let staged_manifest: VaultManifest = serde_json::from_slice(&plain)
                            .map_err(|e| MigrationError::CorruptStaging {
                                reason: format!(
                                    "corrupt staged vault_manifest.enc during Committed recovery: {e}"
                                ),
                            })?;
                        if staged_manifest.vault_schema_version != tx.to_version {
                            return Err(MigrationError::CorruptStaging {
                                reason: format!(
                                    "staged vault_manifest.enc version {} mismatches committed target {}",
                                    staged_manifest.vault_schema_version, tx.to_version
                                ),
                            });
                        }
                    }
                    planned_forward_writes.push((live_abs, staged_bytes));
                }
            }
            // Pass 2: Apply verified forward writes only after 100% of Pass 1 checks succeeded.
            for (live_abs, staged_bytes) in planned_forward_writes {
                if let Some(parent) = live_abs.parent() {
                    ensure_private_dir_confined(root, parent)?;
                }
                atomic_write_file_confined(root, &live_abs, &staged_bytes)?;
            }
            crate::vault::write_vault_key_check_confined(root, vault.vault_key_bytes())?;
            let m = Self::load_manifest(vault)?.ok_or_else(|| MigrationError::CorruptStaging {
                reason: "vault_manifest.enc missing after committed migration recovery".to_string(),
            })?;
            if m.vault_schema_version != tx.to_version {
                return Err(MigrationError::CorruptStaging {
                    reason: format!(
                        "vault_manifest.enc version {} mismatches committed target {}",
                        m.vault_schema_version, tx.to_version
                    ),
                });
            }
            vault
                .coordinator()
                .advance_key_epoch(m.key_epoch.max(1), vault.vault_key_bytes());
            vault.set_handle_key_epoch(m.key_epoch.max(1));
        } else {
            // Interrupted pre-commit transaction (`V4`, `P1 #4` 2-pass atomic rollback):
            // Pass 1: Read, SHA-256 verify, and AEAD-decrypt every recorded original backup AND
            // verify all pre-swap live invariants before mutating a single live file on disk.
            enum PreCommitRollbackOp {
                KeepInPlace,
                RestoreBackup {
                    live_abs: PathBuf,
                    backup_bytes: Vec<u8>,
                },
                DeleteCreatedLive {
                    live_abs: PathBuf,
                },
            }
            let is_pre_swap = matches!(
                tx.phase,
                MigrationStatus::Preparing | MigrationStatus::BackedUp | MigrationStatus::Staged
            );
            let mut planned_ops: Vec<PreCommitRollbackOp> = Vec::with_capacity(tx.targets.len());
            for target in &tx.targets {
                let live_abs = root.join(Path::new(&target.live_rel_path));
                if target.had_original {
                    let backup_abs = root.join(&target.backup_rel_path);
                    let backup_bytes = read_regular_file_confined(root, &backup_abs)?;
                    if let Some(expected_sha) = &target.before_sha256 {
                        let actual_sha = sha256_hex_bytes(&backup_bytes);
                        if &actual_sha != expected_sha {
                            return Err(MigrationError::ChecksumMismatch {
                                artifact: target.backup_rel_path.clone(),
                                expected: expected_sha.clone(),
                                actual: actual_sha,
                            });
                        }
                    }
                    let _ = vault.decrypt_scoped_bytes(
                        &target.aad,
                        &backup_bytes,
                        &target.backup_rel_path,
                    )?;
                    if is_pre_swap {
                        let live_bytes = read_regular_file_confined(root, &live_abs)?;
                        if let Some(expected_sha) = &target.before_sha256 {
                            let actual_live_sha = sha256_hex_bytes(&live_bytes);
                            if &actual_live_sha != expected_sha {
                                return Err(MigrationError::ChecksumMismatch {
                                    artifact: target.live_rel_path.clone(),
                                    expected: expected_sha.clone(),
                                    actual: actual_live_sha,
                                });
                            }
                        } else if live_bytes.as_slice() != backup_bytes.as_slice() {
                            return Err(MigrationError::CorruptStaging {
                                reason: format!(
                                    "live artifact '{}' drifted from backup during pre-swap {:?} recovery",
                                    target.live_rel_path, tx.phase
                                ),
                            });
                        }
                        let _ = vault.decrypt_scoped_bytes(
                            &target.aad,
                            &live_bytes,
                            &target.live_rel_path,
                        )?;
                        planned_ops.push(PreCommitRollbackOp::KeepInPlace);
                    } else {
                        let live_matches_before = match (
                            &target.before_sha256,
                            read_regular_file_confined(root, &live_abs),
                        ) {
                            (Some(expected_sha), Ok(live_bytes)) => {
                                &sha256_hex_bytes(&live_bytes) == expected_sha
                                    && vault
                                        .decrypt_scoped_bytes(
                                            &target.aad,
                                            &live_bytes,
                                            &target.live_rel_path,
                                        )
                                        .is_ok()
                            }
                            (None, Ok(live_bytes)) => {
                                live_bytes.as_slice() == backup_bytes.as_slice()
                            }
                            (_, Err(_)) => false,
                        };
                        if live_matches_before {
                            planned_ops.push(PreCommitRollbackOp::KeepInPlace);
                        } else {
                            planned_ops.push(PreCommitRollbackOp::RestoreBackup {
                                live_abs,
                                backup_bytes,
                            });
                        }
                    }
                } else if confined_path_exists(root, &live_abs)? {
                    if is_pre_swap {
                        return Err(MigrationError::CorruptStaging {
                            reason: format!(
                                "unexpected live artifact '{}' present during pre-swap {:?} recovery",
                                target.live_rel_path, tx.phase
                            ),
                        });
                    }
                    planned_ops.push(PreCommitRollbackOp::DeleteCreatedLive { live_abs });
                } else {
                    planned_ops.push(PreCommitRollbackOp::KeepInPlace);
                }
            }

            // Pass 2: Apply live writes/deletes only after 100% of Pass 1 verification succeeded.
            for op in planned_ops {
                match op {
                    PreCommitRollbackOp::KeepInPlace => {}
                    PreCommitRollbackOp::RestoreBackup {
                        live_abs,
                        backup_bytes,
                    } => {
                        if let Some(parent) = live_abs.parent() {
                            ensure_private_dir_confined(root, parent)?;
                        }
                        atomic_write_file_confined(root, &live_abs, &backup_bytes)?;
                    }
                    PreCommitRollbackOp::DeleteCreatedLive { live_abs } => {
                        wipe_single_path(&live_abs)?;
                    }
                }
            }
        }

        // `P0 #1`: Delete `active_tx.enc` FIRST before wiping `tx_dir` so a crash between the two
        // leaves only a harmless orphan staging directory (swept on next open/migration/recovery),
        // never an active journal referencing wiped backups or staged blobs.
        let _ = vault.delete_scoped_encrypted_file(&active_tx_rel)?;
        let tx_dir = root.join(MIGRATION_STAGING_DIR).join(&tx.tx_id);
        if confined_path_exists(root, &tx_dir)? {
            let _ = wipe_tree_recursive(&tx_dir)?;
        }
        let _ = sweep_orphan_staging_entries_locked(root)?;
        Ok(true)
    }

    /// Crash-fixture staging helper for internal unit/conformance tests (`#[cfg(test)]` only):
    /// stages an encrypted on-disk crash state (`vault_manifest.enc`, `prefs/user_prefs_v1.enc`,
    /// `migration_staging/<tx_id>/{backup,staged}/*`, and `migration_staging/active_tx.enc`) so
    /// [`Self::recover_interrupted_migration`] and [`Self::load_manifest`] can be tested across
    /// every `(phase, manifest_committed, backup_valid)` combination.
    #[cfg(test)]
    pub(crate) fn stage_migration_crash_state(
        vault: &EncryptedVault,
        phase: Option<MigrationStatus>,
        manifest_committed: bool,
        backup_valid: bool,
    ) -> Result<(), MigrationError> {
        if vault.is_key_zeroized() {
            return Err(MigrationError::Vault(VaultError::WeakKey));
        }
        let root = vault.root_dir();
        ensure_private_dir_confined(root, &root.join("prefs"))?;

        let mut old_manifest = VaultManifest::current_for_epoch(1, 1_700_000_000);
        old_manifest.vault_schema_version = 1;
        let new_manifest = VaultManifest::current_for_epoch(2, 1_700_000_100);

        let old_manifest_cipher = vault.encrypt_scoped_bytes(
            VAULT_MANIFEST_AAD,
            &Zeroizing::new(serde_json::to_vec(&old_manifest)?),
        )?;
        let new_manifest_cipher = vault.encrypt_scoped_bytes(
            VAULT_MANIFEST_AAD,
            &Zeroizing::new(serde_json::to_vec(&new_manifest)?),
        )?;

        let old_prefs_plain = br#"{"units":"metric","currency":"USD","locale":"en","theme":"dark","quiet_hours":"off","thermal_policy":"balanced","default_coder_target":"tier2_lfm3","revision":1}"#;
        let old_prefs_cipher = vault.encrypt_scoped_bytes(USER_PREFS_AAD, old_prefs_plain)?;
        let new_prefs_cipher = vault.encrypt_scoped_bytes(
            USER_PREFS_AAD,
            &Zeroizing::new(serde_json::to_vec(&UserPreferences::default())?),
        )?;

        let prefs_rel_str = format!("prefs/{USER_PREFS_FILENAME}");
        let prefs_abs = root.join("prefs").join(USER_PREFS_FILENAME);
        let manifest_abs = root.join(VAULT_MANIFEST_FILENAME);

        if manifest_committed {
            atomic_write_file_confined(root, &prefs_abs, &new_prefs_cipher)?;
            atomic_write_file_confined(root, &manifest_abs, &new_manifest_cipher)?;
            vault
                .coordinator()
                .advance_key_epoch(2, vault.vault_key_bytes());
            vault.set_handle_key_epoch(2);
        } else {
            let live_prefs = if phase == Some(MigrationStatus::Swapping) {
                &new_prefs_cipher
            } else {
                &old_prefs_cipher
            };
            atomic_write_file_confined(root, &prefs_abs, live_prefs)?;
            atomic_write_file_confined(root, &manifest_abs, &old_manifest_cipher)?;
            vault
                .coordinator()
                .advance_key_epoch(1, vault.vault_key_bytes());
            vault.set_handle_key_epoch(1);
        }

        if let Some(tx_phase) = phase {
            let tx_id = "tx_formal_crash".to_string();
            let staging_base = PathBuf::from(MIGRATION_STAGING_DIR).join(&tx_id);
            let backup_rel_dir = staging_base.join("backup");
            let staged_rel_dir = staging_base.join("staged");
            ensure_private_dir_confined(root, &root.join(&backup_rel_dir))?;
            ensure_private_dir_confined(root, &root.join(&staged_rel_dir))?;

            let prefs_backup_rel = backup_rel_dir.join("item_000.enc");
            let prefs_staged_rel = staged_rel_dir.join("item_000.enc");
            let manifest_backup_rel = backup_rel_dir.join("manifest.enc");
            let manifest_staged_rel = staged_rel_dir.join("manifest.enc");

            atomic_write_file_confined(root, &root.join(&prefs_staged_rel), &new_prefs_cipher)?;
            atomic_write_file_confined(
                root,
                &root.join(&manifest_staged_rel),
                &new_manifest_cipher,
            )?;

            if backup_valid {
                atomic_write_file_confined(root, &root.join(&prefs_backup_rel), &old_prefs_cipher)?;
                atomic_write_file_confined(
                    root,
                    &root.join(&manifest_backup_rel),
                    &old_manifest_cipher,
                )?;
            } else {
                atomic_write_file_confined(
                    root,
                    &root.join(&prefs_backup_rel),
                    b"corrupt_backup_blob",
                )?;
            }

            let old_prefs_sha = sha256_hex_bytes(&old_prefs_cipher);
            let new_prefs_sha = sha256_hex_bytes(&new_prefs_cipher);
            let old_manifest_sha = sha256_hex_bytes(&old_manifest_cipher);
            let new_manifest_sha = sha256_hex_bytes(&new_manifest_cipher);

            let targets = vec![
                StagedTargetRecord {
                    live_rel_path: prefs_rel_str.clone(),
                    backup_rel_path: path_to_slash_str(&prefs_backup_rel),
                    staged_rel_path: path_to_slash_str(&prefs_staged_rel),
                    aad: USER_PREFS_AAD.to_string(),
                    had_original: true,
                    before_sha256: Some(old_prefs_sha.clone()),
                    after_sha256: new_prefs_sha.clone(),
                },
                StagedTargetRecord {
                    live_rel_path: VAULT_MANIFEST_FILENAME.to_string(),
                    backup_rel_path: path_to_slash_str(&manifest_backup_rel),
                    staged_rel_path: path_to_slash_str(&manifest_staged_rel),
                    aad: VAULT_MANIFEST_AAD.to_string(),
                    had_original: true,
                    before_sha256: Some(old_manifest_sha.clone()),
                    after_sha256: new_manifest_sha.clone(),
                },
            ];

            let active_tx = ActiveMigrationTx {
                tx_id,
                from_version: 1,
                to_version: CURRENT_VAULT_SCHEMA_VERSION,
                phase: tx_phase,
                targets,
                pending_receipt: MigrationReceipt {
                    tx_id: "tx_formal_crash".to_string(),
                    from_version: 1,
                    to_version: CURRENT_VAULT_SCHEMA_VERSION,
                    migrated_artifacts: vec![prefs_rel_str, VAULT_MANIFEST_FILENAME.to_string()],
                    checksum_before: old_manifest_sha,
                    checksum_after: new_manifest_sha,
                    executed_at_unix: 1_700_000_100,
                    status: tx_phase,
                },
            };
            let active_tx_rel = PathBuf::from(MIGRATION_STAGING_DIR).join(ACTIVE_MIGRATION_TX_FILE);
            vault.write_scoped_encrypted_bytes(
                &active_tx_rel,
                ACTIVE_MIGRATION_TX_AAD,
                &Zeroizing::new(serde_json::to_vec(&active_tx)?),
            )?;
        }
        Ok(())
    }

    /// Execute idempotent, crash-atomic schema migrations (`v1 -> v2`) across the vault under
    /// exclusive `.migration.lock`, recovering any interrupted transaction first and rejecting
    /// forward-incompatible newer versions with [`MigrationError::DowngradeUnsupported`].
    pub fn migrate_vault(
        vault: &EncryptedVault,
        opts: &MigrationOptions,
    ) -> Result<VaultMigrationReport, MigrationError> {
        Self::migrate_vault_with_fault(vault, opts, None)
    }

    #[cfg(test)]
    fn migrate_vault_injecting_fault(
        vault: &EncryptedVault,
        opts: &MigrationOptions,
        fault: MigrationFaultInjection,
    ) -> Result<VaultMigrationReport, MigrationError> {
        Self::migrate_vault_with_fault(vault, opts, Some(fault.into()))
    }

    fn migrate_vault_with_fault(
        vault: &EncryptedVault,
        opts: &MigrationOptions,
        fault: Option<MigrationFaultInjectionView>,
    ) -> Result<VaultMigrationReport, MigrationError> {
        if vault.is_key_zeroized() {
            return Err(MigrationError::Vault(VaultError::WeakKey));
        }
        let _lock = MigrationLockGuard::acquire(vault.root_dir())?;
        let _tx_guard = vault.begin_whole_vault_transaction(true)?;
        let root = vault.root_dir();

        // Fail closed if a key-rotation transaction was interrupted before recovery ran so
        // migrate_vault never quarantines K_new-encrypted stores while holding K_old.
        if confined_path_exists(root, &root.join(ROTATION_JOURNAL_FILENAME))?
            || confined_path_exists(root, &root.join(ROTATION_JOURNAL_NEXT_FILENAME))?
        {
            return Err(MigrationError::CorruptStaging {
                reason: "interrupted key rotation journal present; run recover_vault_key_rotation before migrate_vault".to_string(),
            });
        }

        let recovered_interrupted_tx = Self::recover_interrupted_migration_locked(vault)?;

        // Pre-flight 1: Reject newer vault_manifest.enc before touching any live data.
        let existing_manifest = Self::load_manifest(vault)?;
        let previous_vault_schema = existing_manifest
            .as_ref()
            .map_or(1, |m| m.vault_schema_version);

        // Pre-flight 2: Verify quarantine/*.meta.enc confinement & versions without swallowing I/O errors.
        let _ = load_quarantined_metadata_for_health(vault)?;

        let mut deferred_fatal_err: Option<MigrationError> = None;
        let mut pending_quarantines: Vec<(String, MigrationError)> = Vec::new();
        let mut staged_mutations: Vec<PlannedMutation> = Vec::new();
        let mut before_digests: BTreeMap<String, String> = BTreeMap::new();

        // Pre-flight 3: Check all installed apps (bundle.enc, data.enc, HealthTimelineRecord, snapshots/*.enc).
        let app_ids = discover_app_subdirs(vault)?;
        for app_id in &app_ids {
            if is_ephemeral_only_app_id(app_id) {
                continue;
            }
            let bundle_path = root.join("apps").join(app_id).join("bundle.enc");
            if confined_path_exists(root, &bundle_path)? {
                if let Err(err) = vault
                    .load_bundle_envelope(app_id)
                    .map_err(MigrationError::from)
                {
                    if is_immediate_abort_migration_error(&err) {
                        return Err(err);
                    }
                    if deferred_fatal_err.is_none() {
                        deferred_fatal_err = Some(err);
                    }
                }
            }
            let data_rel = PathBuf::from("apps").join(app_id).join("data.enc");
            let data_rel_str = format!("apps/{app_id}/data.enc");
            if confined_path_exists(root, &root.join(&data_rel))? {
                match inspect_and_plan_app_data_migration(vault, app_id, &data_rel) {
                    Ok(Some(mutation)) => {
                        before_digests.insert(data_rel_str, mutation.before_sha256.clone());
                        staged_mutations.push(mutation);
                    }
                    Ok(None) => {}
                    Err(err) => {
                        if is_immediate_abort_migration_error(&err) {
                            return Err(err);
                        }
                        if deferred_fatal_err.is_none() {
                            deferred_fatal_err = Some(err);
                        }
                    }
                }
            }
            for (_snap_rel, err) in inspect_app_snapshots_health(vault, app_id)? {
                if is_immediate_abort_migration_error(&err) {
                    return Err(err);
                }
                if deferred_fatal_err.is_none() {
                    deferred_fatal_err = Some(err);
                }
            }
        }

        // Pre-flight 4: Check UserPreferences (defer quarantine until ALL pre-flight checks pass!).
        let prefs_rel_str = format!("prefs/{USER_PREFS_FILENAME}");
        let prefs_rel = Path::new("prefs").join(USER_PREFS_FILENAME);
        if confined_path_exists(root, &root.join(&prefs_rel))? {
            match inspect_and_plan_prefs_migration(vault, &prefs_rel) {
                Ok(Some(mutation)) => {
                    before_digests.insert(prefs_rel_str.clone(), mutation.before_sha256.clone());
                    staged_mutations.push(mutation);
                }
                Ok(None) => {}
                Err(err) => {
                    if is_immediate_abort_migration_error(&err) {
                        return Err(err);
                    }
                    pending_quarantines.push((prefs_rel_str, err));
                }
            }
        }

        // Pre-flight 5: Check LocalTriggerStore (defer quarantine until ALL pre-flight checks pass!).
        let triggers_rel_str = format!("triggers/{LOCAL_TRIGGERS_FILENAME}");
        let triggers_rel = Path::new("triggers").join(LOCAL_TRIGGERS_FILENAME);
        if confined_path_exists(root, &root.join(&triggers_rel))? {
            match inspect_and_plan_triggers_migration(vault, &triggers_rel) {
                Ok(Some(mutation)) => {
                    before_digests.insert(triggers_rel_str.clone(), mutation.before_sha256.clone());
                    staged_mutations.push(mutation);
                }
                Ok(None) => {}
                Err(err) => {
                    if is_immediate_abort_migration_error(&err) {
                        return Err(err);
                    }
                    pending_quarantines.push((triggers_rel_str, err));
                }
            }
        }

        // Pre-flight 6: Check md_workspaces/*/workspace.enc for DowngradeUnsupported / confinement.
        for scope_id in discover_md_workspace_subdirs(vault)? {
            if let Err(err) = inspect_md_workspace_store(vault, &scope_id) {
                if is_immediate_abort_migration_error(&err) {
                    return Err(err);
                }
                if deferred_fatal_err.is_none() {
                    deferred_fatal_err = Some(err);
                }
            }
        }

        // Pre-flight 7: Check assistant/threads/*.enc for DowngradeUnsupported / confinement.
        for thread_id in discover_assistant_thread_ids(vault)? {
            if let Err(err) = inspect_assistant_thread_store(vault, &thread_id) {
                if is_immediate_abort_migration_error(&err) {
                    return Err(err);
                }
                if deferred_fatal_err.is_none() {
                    deferred_fatal_err = Some(err);
                }
            }
        }

        // Pre-flight 8: Check workspaces/* and identity/pq_root_v2.enc.
        for (_rel_path, err) in inspect_workspaces_and_identity_health(vault)? {
            if is_immediate_abort_migration_error(&err) {
                return Err(err);
            }
            if deferred_fatal_err.is_none() {
                deferred_fatal_err = Some(err);
            }
        }

        if let Some(err) = deferred_fatal_err {
            return Err(err);
        }

        // All pre-flight DowngradeUnsupported & I/O checks passed with zero mutations so far.
        // Only now handle any unreadable prefs/triggers stores.
        let mut quarantined_files = Vec::new();
        for (rel_str, err) in pending_quarantines {
            if opts.quarantine_unreadable_stores {
                let q = quarantine_corrupt_file(vault, &rel_str, &err.to_string())?;
                quarantined_files.push(q);
            } else {
                return Err(err);
            }
        }

        let manifest_needs_write = existing_manifest
            .as_ref()
            .is_none_or(|m| m.vault_schema_version < CURRENT_VAULT_SCHEMA_VERSION);

        if !manifest_needs_write && staged_mutations.is_empty() {
            if let Some(ref m) = existing_manifest {
                crate::vault::write_vault_key_check_confined(root, vault.vault_key_bytes())?;
                vault
                    .coordinator()
                    .advance_key_epoch(m.key_epoch.max(1), vault.vault_key_bytes());
                vault.set_handle_key_epoch(m.key_epoch.max(1));
            }
            return Ok(VaultMigrationReport {
                current_vault_schema: CURRENT_VAULT_SCHEMA_VERSION,
                previous_vault_schema,
                already_current: true,
                recovered_interrupted_tx,
                migrated_items: Vec::new(),
                downgrade_blocked: false,
                quarantined_files,
                receipt: None,
                cloud_egress_bytes: 0,
            });
        }

        // Build transaction staging directory.
        let now_unix = current_unix_secs();
        let tx_id = make_tx_id(now_unix);
        let staging_base = PathBuf::from(MIGRATION_STAGING_DIR).join(&tx_id);
        let backup_rel_dir = staging_base.join("backup");
        let staged_rel_dir = staging_base.join("staged");
        ensure_private_dir_confined(root, &root.join(&backup_rel_dir))?;
        ensure_private_dir_confined(root, &root.join(&staged_rel_dir))?;

        let mut target_records = Vec::with_capacity(staged_mutations.len() + 1);
        let mut migrated_items = Vec::with_capacity(staged_mutations.len() + 1);
        let mut after_digests: BTreeMap<String, String> = BTreeMap::new();

        for (idx, mutation) in staged_mutations.iter().enumerate() {
            let backup_rel = backup_rel_dir.join(format!("item_{idx:03}.enc"));
            let staged_rel = staged_rel_dir.join(format!("item_{idx:03}.enc"));

            atomic_write_file_confined(root, &root.join(&backup_rel), &mutation.original_bytes)?;
            atomic_write_file_confined(root, &root.join(&staged_rel), &mutation.staged_bytes)?;

            // Verify staged blob decrypts & passes domain invariants before touching live paths.
            verify_staged_target_blob(vault, &staged_rel, mutation)?;

            after_digests.insert(
                mutation.live_rel_path.clone(),
                mutation.after_sha256.clone(),
            );
            migrated_items.push(mutation.live_rel_path.clone());
            target_records.push(StagedTargetRecord {
                live_rel_path: mutation.live_rel_path.clone(),
                backup_rel_path: path_to_slash_str(&backup_rel),
                staged_rel_path: path_to_slash_str(&staged_rel),
                aad: mutation.aad.clone(),
                had_original: true,
                before_sha256: Some(mutation.before_sha256.clone()),
                after_sha256: mutation.after_sha256.clone(),
            });
        }

        // Prepare updated VaultManifest target.
        let manifest_abs = root.join(VAULT_MANIFEST_FILENAME);
        let (manifest_had_original, manifest_before_sha, mut next_manifest) =
            if let Some(m) = existing_manifest {
                let raw = read_regular_file_confined(root, &manifest_abs)?;
                let sha = sha256_hex_bytes(&raw);
                before_digests.insert(VAULT_MANIFEST_FILENAME.to_string(), sha.clone());
                let backup_rel = backup_rel_dir.join("manifest.enc");
                atomic_write_file_confined(root, &root.join(&backup_rel), &raw)?;
                (true, Some(sha), m)
            } else {
                (false, None, VaultManifest::current_for_epoch(1, now_unix))
            };

        migrated_items.push(VAULT_MANIFEST_FILENAME.to_string());
        next_manifest.vault_schema_version = CURRENT_VAULT_SCHEMA_VERSION;
        next_manifest.app_envelope_schema_version = BUNDLE_ENVELOPE_SCHEMA_VERSION;
        next_manifest.data_store_schema_version = DATA_STORE_SCHEMA_VERSION;
        next_manifest.prefs_schema_version = USER_PREFS_SCHEMA_VERSION;
        next_manifest.triggers_schema_version = LOCAL_TRIGGERS_SCHEMA_VERSION;
        next_manifest.workspace_schema_version = WORKSPACE_SCHEMA_VERSION;
        next_manifest.md_workspace_schema_version = MD_WORKSPACE_SCHEMA_VERSION;
        next_manifest.assistant_thread_schema_version = CURRENT_ASSISTANT_THREAD_SCHEMA_VERSION;
        next_manifest.last_migrated_at_unix = now_unix;

        let checksum_before = compute_inventory_digest(&before_digests);
        let payload_checksum_after = compute_inventory_digest(&after_digests);
        let mut receipt = MigrationReceipt {
            tx_id: tx_id.clone(),
            from_version: previous_vault_schema,
            to_version: CURRENT_VAULT_SCHEMA_VERSION,
            migrated_artifacts: migrated_items.clone(),
            checksum_before,
            checksum_after: payload_checksum_after,
            executed_at_unix: now_unix,
            status: MigrationStatus::Committed,
        };
        next_manifest.migration_history.push(receipt.clone());

        // Encrypt `next_manifest` ONCE so `after_digests["vault_manifest.enc"]` and
        // `receipt.checksum_after` hash the exact ciphertext blob written to disk.
        let manifest_plain_final = Zeroizing::new(serde_json::to_vec(&next_manifest)?);
        let manifest_cipher_final =
            vault.encrypt_scoped_bytes(VAULT_MANIFEST_AAD, &manifest_plain_final)?;
        let manifest_final_sha = sha256_hex_bytes(&manifest_cipher_final);
        let manifest_staged_rel = staged_rel_dir.join("manifest.enc");
        atomic_write_file_confined(
            root,
            &root.join(&manifest_staged_rel),
            &manifest_cipher_final,
        )?;
        after_digests.insert(
            VAULT_MANIFEST_FILENAME.to_string(),
            manifest_final_sha.clone(),
        );
        receipt.checksum_after = compute_inventory_digest(&after_digests);

        let manifest_backup_rel = backup_rel_dir.join("manifest.enc");
        target_records.push(StagedTargetRecord {
            live_rel_path: VAULT_MANIFEST_FILENAME.to_string(),
            backup_rel_path: path_to_slash_str(&manifest_backup_rel),
            staged_rel_path: path_to_slash_str(&manifest_staged_rel),
            aad: VAULT_MANIFEST_AAD.to_string(),
            had_original: manifest_had_original,
            before_sha256: manifest_before_sha,
            after_sha256: manifest_final_sha,
        });

        // Persist Staged journal before mutating any live file.
        let active_tx_rel = PathBuf::from(MIGRATION_STAGING_DIR).join(ACTIVE_MIGRATION_TX_FILE);
        let mut active_tx = ActiveMigrationTx {
            tx_id: tx_id.clone(),
            from_version: previous_vault_schema,
            to_version: CURRENT_VAULT_SCHEMA_VERSION,
            phase: MigrationStatus::Staged,
            targets: target_records,
            pending_receipt: receipt.clone(),
        };
        vault.write_scoped_encrypted_bytes(
            &active_tx_rel,
            ACTIVE_MIGRATION_TX_AAD,
            &Zeroizing::new(serde_json::to_vec(&active_tx)?),
        )?;

        #[cfg(not(test))]
        let _ = fault;
        #[cfg(test)]
        if matches!(fault, Some(MigrationFaultInjectionView::AfterStaged)) {
            return Err(MigrationError::CorruptStaging {
                reason: "simulated crash after Staged phase".to_string(),
            });
        }

        // Transition journal to Swapping and atomically swap every staged payload into place.
        active_tx.phase = MigrationStatus::Swapping;
        vault.write_scoped_encrypted_bytes(
            &active_tx_rel,
            ACTIVE_MIGRATION_TX_AAD,
            &Zeroizing::new(serde_json::to_vec(&active_tx)?),
        )?;

        let data_targets_count = active_tx.targets.len().saturating_sub(1);
        for (idx, target) in active_tx.targets.iter().enumerate() {
            let staged_bytes =
                read_regular_file_confined(root, &root.join(&target.staged_rel_path))?;
            let live_abs = root.join(&target.live_rel_path);
            if let Some(parent) = live_abs.parent() {
                ensure_private_dir_confined(root, parent)?;
            }
            atomic_write_file_confined(root, &live_abs, &staged_bytes)?;

            #[cfg(not(test))]
            let _ = (idx, data_targets_count);
            #[cfg(test)]
            if idx == 0
                && data_targets_count > 0
                && matches!(
                    fault,
                    Some(MigrationFaultInjectionView::MidSwappingAfterFirstFile)
                )
            {
                return Err(MigrationError::CorruptStaging {
                    reason: "simulated crash mid-Swapping after first file".to_string(),
                });
            }
            #[cfg(test)]
            if idx + 1 == data_targets_count
                && matches!(
                    fault,
                    Some(MigrationFaultInjectionView::PostSwapBeforeManifest)
                )
            {
                return Err(MigrationError::CorruptStaging {
                    reason: "simulated crash after swapping stores before manifest commit"
                        .to_string(),
                });
            }
        }

        // Post-swap verification of manifest and all migrated live targets.
        let loaded_manifest =
            Self::load_manifest(vault)?.ok_or_else(|| MigrationError::CorruptStaging {
                reason: "vault_manifest.enc missing immediately after swap".to_string(),
            })?;
        if loaded_manifest.vault_schema_version != CURRENT_VAULT_SCHEMA_VERSION {
            return Err(MigrationError::CorruptStaging {
                reason: "vault_manifest.enc version mismatch after swap".to_string(),
            });
        }

        active_tx.phase = MigrationStatus::Committed;
        vault.write_scoped_encrypted_bytes(
            &active_tx_rel,
            ACTIVE_MIGRATION_TX_AAD,
            &Zeroizing::new(serde_json::to_vec(&active_tx)?),
        )?;

        // Finalize `.vault_key_check` + key epoch BEFORE deleting `active_tx.enc`, then delete
        // `active_tx.enc` FIRST before wiping `tx_dir` (`P0 #1`, `P1 #4`).
        crate::vault::write_vault_key_check_confined(root, vault.vault_key_bytes())?;
        vault
            .coordinator()
            .advance_key_epoch(loaded_manifest.key_epoch.max(1), vault.vault_key_bytes());
        vault.set_handle_key_epoch(loaded_manifest.key_epoch.max(1));

        let _ = vault.delete_scoped_encrypted_file(&active_tx_rel)?;
        #[cfg(test)]
        if matches!(
            fault,
            Some(MigrationFaultInjectionView::AfterJournalDeletedBeforeStagingWipe)
        ) {
            return Err(MigrationError::CorruptStaging {
                reason: "simulated crash after active_tx.enc deletion before staging wipe"
                    .to_string(),
            });
        }
        let tx_dir = root.join(&staging_base);
        if confined_path_exists(root, &tx_dir)? {
            let _ = wipe_tree_recursive(&tx_dir)?;
        }
        let _ = sweep_orphan_staging_entries_locked(root)?;

        Ok(VaultMigrationReport {
            current_vault_schema: CURRENT_VAULT_SCHEMA_VERSION,
            previous_vault_schema,
            already_current: false,
            recovered_interrupted_tx,
            migrated_items,
            downgrade_blocked: false,
            quarantined_files,
            receipt: Some(receipt),
            cloud_egress_bytes: 0,
        })
    }
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MigrationFaultInjectionView {
    AfterStaged,
    MidSwappingAfterFirstFile,
    PostSwapBeforeManifest,
    AfterJournalDeletedBeforeStagingWipe,
}

#[cfg(not(test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MigrationFaultInjectionView {}

#[cfg(test)]
impl From<MigrationFaultInjection> for MigrationFaultInjectionView {
    fn from(value: MigrationFaultInjection) -> Self {
        match value {
            MigrationFaultInjection::AfterStaged => Self::AfterStaged,
            MigrationFaultInjection::MidSwappingAfterFirstFile => Self::MidSwappingAfterFirstFile,
            MigrationFaultInjection::PostSwapBeforeManifest => Self::PostSwapBeforeManifest,
            MigrationFaultInjection::AfterJournalDeletedBeforeStagingWipe => {
                Self::AfterJournalDeletedBeforeStagingWipe
            }
        }
    }
}

/// Deterministic crash-injection boundary for internal key-rotation recovery unit tests (`#[cfg(test)]` only).
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeyRotationCrashPoint {
    /// Abort immediately after writing encrypted staging payloads and dual rotation journals.
    AfterStaged,
    /// Abort mid-swap immediately after atomically replacing the first live vault target.
    MidSwappingAfterFirstFile,
}

impl EncryptedVault {
    /// Crash-recoverably rotate the vault's active 32-byte AES-256-GCM key to `new_key` across
    /// all vault-key-encrypted areas (`apps/`, `workspaces/`, `prefs/`, `triggers/`, `identity/`,
    /// `md_workspaces/`, `assistant/threads/`, `quarantine/*.meta.enc`, and `vault_manifest.enc`),
    /// preserving every exact per-artifact AAD, skipping `exports/` and raw `quarantine/*.corrupt`
    /// blobs, and zeroizing the previous in-memory key.
    pub fn rotate_vault_key(
        &mut self,
        new_key: Zeroizing<[u8; 32]>,
    ) -> Result<KeyRotationReceipt, VaultError> {
        self.rotate_vault_key_with_fault(new_key, None)
    }

    /// Execute [`Self::rotate_vault_key`] up to `crash_point` (`#[cfg(test)]` only) and return an
    /// interrupted `Err`, leaving genuine encrypted dual rotation journals and staging files on
    /// disk so [`Self::recover_interrupted_key_rotation`] / [`Self::recover_vault_key_rotation`]
    /// can be verified in unit tests.
    #[cfg(test)]
    pub(crate) fn rotate_vault_key_at_crash_point(
        &mut self,
        new_key: Zeroizing<[u8; 32]>,
        crash_point: KeyRotationCrashPoint,
    ) -> Result<KeyRotationReceipt, VaultError> {
        let fault = match crash_point {
            KeyRotationCrashPoint::AfterStaged => KeyRotationFaultView::AfterStaged,
            KeyRotationCrashPoint::MidSwappingAfterFirstFile => {
                KeyRotationFaultView::MidSwappingAfterFirstFile
            }
        };
        self.rotate_vault_key_with_fault(new_key, Some(fault))
    }

    #[cfg(test)]
    fn rotate_vault_key_injecting_fault(
        &mut self,
        new_key: Zeroizing<[u8; 32]>,
        fault: KeyRotationFaultInjection,
    ) -> Result<KeyRotationReceipt, VaultError> {
        self.rotate_vault_key_with_fault(new_key, Some(fault.into()))
    }

    fn rotate_vault_key_with_fault(
        &mut self,
        new_key: Zeroizing<[u8; 32]>,
        fault: Option<KeyRotationFaultView>,
    ) -> Result<KeyRotationReceipt, VaultError> {
        if self.is_key_zeroized() || new_key.iter().all(|&b| b == 0) {
            return Err(VaultError::WeakKey);
        }

        let _lock = MigrationLockGuard::acquire(self.root_dir()).map_err(migration_to_vault_err)?;
        let _tx_guard = self.begin_whole_vault_transaction(true)?;

        let old_key = Zeroizing::new(*self.vault_key_bytes());
        let current_manifest =
            MigrationEngine::load_manifest(self).map_err(migration_to_vault_err)?;
        let prev_epoch = current_manifest
            .as_ref()
            .map_or_else(|| self.key_epoch().max(1), |m| m.key_epoch.max(1));

        if *old_key == *new_key {
            return Ok(KeyRotationReceipt {
                rotated: false,
                previous_key_epoch: prev_epoch,
                new_key_epoch: prev_epoch,
                files_reencrypted: 0,
                area_counts: BTreeMap::new(),
                old_key_zeroized: false,
                cloud_egress_bytes: 0,
            });
        }

        let new_epoch = prev_epoch.saturating_add(1);
        let root = self.root_dir().to_path_buf();
        let _ = sweep_orphan_staging_entries_locked(&root)?;
        let targets = collect_key_rotation_targets(self)?;

        let now_unix = current_unix_secs();
        let tx_id = format!("rot_{}", make_tx_id(now_unix));
        let staging_base = PathBuf::from(MIGRATION_STAGING_DIR).join(&tx_id);
        let backup_dir_rel = staging_base.join("backup");
        let staged_dir_rel = staging_base.join("staged");
        ensure_private_dir_confined(&root, &root.join(&backup_dir_rel))?;
        ensure_private_dir_confined(&root, &root.join(&staged_dir_rel))?;

        let mut journal_entries = Vec::with_capacity(targets.len() + 1);
        let mut area_counts: BTreeMap<String, usize> = BTreeMap::new();
        let mut saw_manifest_target = false;

        for (idx, target) in targets.iter().enumerate() {
            if target.rel_path == VAULT_MANIFEST_FILENAME {
                saw_manifest_target = true;
            }
            let live_abs = root.join(&target.rel_path);
            let old_cipher = read_regular_file_confined(&root, &live_abs)?;
            let old_cipher_sha256 = sha256_hex_bytes(&old_cipher);
            let mut plain = Zeroizing::new(self.decrypt_scoped_bytes(
                &target.aad,
                &old_cipher,
                &target.rel_path,
            )?);

            if target.rel_path == VAULT_MANIFEST_FILENAME {
                let mut manifest: VaultManifest =
                    serde_json::from_slice(&plain).map_err(|e| VaultError::TamperDetected {
                        artifact: VAULT_MANIFEST_FILENAME.to_string(),
                        reason: format!("corrupt manifest JSON during key rotation: {e}"),
                    })?;
                manifest.key_epoch = new_epoch;
                plain = Zeroizing::new(serde_json::to_vec(&manifest)?);
            }

            let new_cipher = encrypt_with_raw_key(&new_key, &target.aad, &plain)?;
            let roundtrip =
                decrypt_with_raw_key(&new_key, &target.aad, &new_cipher, &target.rel_path)?;
            if *roundtrip != *plain {
                return Err(VaultError::EncryptionFailed);
            }
            let new_cipher_sha256 = sha256_hex_bytes(&new_cipher);

            let backup_rel = backup_dir_rel.join(format!("rot_{idx:04}.enc"));
            let staged_rel = staged_dir_rel.join(format!("rot_{idx:04}.enc"));
            atomic_write_file_confined(&root, &root.join(&backup_rel), &old_cipher)?;
            atomic_write_file_confined(&root, &root.join(&staged_rel), &new_cipher)?;

            *area_counts.entry(target.area.clone()).or_insert(0) += 1;
            journal_entries.push(KeyRotationJournalEntry {
                rel_path: target.rel_path.clone(),
                aad: target.aad.clone(),
                area: target.area.clone(),
                backup_rel_path: path_to_slash_str(&backup_rel),
                staged_rel_path: path_to_slash_str(&staged_rel),
                old_cipher_sha256,
                new_cipher_sha256,
                had_original: true,
            });
        }

        if !saw_manifest_target {
            let synth_manifest = VaultManifest::current_for_epoch(new_epoch, now_unix);
            let plain = Zeroizing::new(serde_json::to_vec(&synth_manifest)?);
            let new_cipher = encrypt_with_raw_key(&new_key, VAULT_MANIFEST_AAD, &plain)?;
            let roundtrip = decrypt_with_raw_key(
                &new_key,
                VAULT_MANIFEST_AAD,
                &new_cipher,
                VAULT_MANIFEST_FILENAME,
            )?;
            if *roundtrip != *plain {
                return Err(VaultError::EncryptionFailed);
            }
            let new_cipher_sha256 = sha256_hex_bytes(&new_cipher);
            let idx = journal_entries.len();
            let backup_rel = backup_dir_rel.join(format!("rot_{idx:04}.enc"));
            let staged_rel = staged_dir_rel.join(format!("rot_{idx:04}.enc"));
            atomic_write_file_confined(&root, &root.join(&staged_rel), &new_cipher)?;
            *area_counts.entry("manifest".to_string()).or_insert(0) += 1;
            journal_entries.push(KeyRotationJournalEntry {
                rel_path: VAULT_MANIFEST_FILENAME.to_string(),
                aad: VAULT_MANIFEST_AAD.to_string(),
                area: "manifest".to_string(),
                backup_rel_path: path_to_slash_str(&backup_rel),
                staged_rel_path: path_to_slash_str(&staged_rel),
                old_cipher_sha256: String::new(),
                new_cipher_sha256,
                had_original: false,
            });
        }

        let mut journal = KeyRotationJournal {
            tx_id: tx_id.clone(),
            previous_key_epoch: prev_epoch,
            new_key_epoch: new_epoch,
            phase: MigrationStatus::Staged,
            entries: journal_entries,
        };
        write_dual_rotation_journals(&root, &old_key, &new_key, &journal)?;

        #[cfg(not(test))]
        let _ = fault;
        #[cfg(test)]
        if matches!(fault, Some(KeyRotationFaultView::AfterStaged)) {
            return Err(VaultError::Io {
                path: root.join(ROTATION_JOURNAL_FILENAME).display().to_string(),
                reason: "simulated crash after Staged key-rotation phase".to_string(),
            });
        }

        journal.phase = MigrationStatus::Swapping;
        write_dual_rotation_journals(&root, &old_key, &new_key, &journal)?;

        for (idx, entry) in journal.entries.iter().enumerate() {
            let staged_bytes =
                read_regular_file_confined(&root, &root.join(&entry.staged_rel_path))?;
            atomic_write_file_confined(&root, &root.join(&entry.rel_path), &staged_bytes)?;
            #[cfg(not(test))]
            let _ = idx;
            #[cfg(test)]
            if idx == 0
                && journal.entries.len() > 1
                && matches!(fault, Some(KeyRotationFaultView::MidSwappingAfterFirstFile))
            {
                return Err(VaultError::Io {
                    path: root.join(&entry.rel_path).display().to_string(),
                    reason: "simulated crash mid-Swapping key rotation".to_string(),
                });
            }
        }

        // Verify all live files decrypt cleanly under `new_key` before zeroizing `old_key`.
        for entry in &journal.entries {
            let live_bytes = read_regular_file_confined(&root, &root.join(&entry.rel_path))?;
            let _ = decrypt_with_raw_key(&new_key, &entry.aad, &live_bytes, &entry.rel_path)?;
        }

        let files_reencrypted = journal.entries.len();
        self.replace_vault_key_after_rotation(new_key, new_epoch)?;
        let committed_manifest = MigrationEngine::load_manifest(self)
            .map_err(migration_to_vault_err)?
            .ok_or_else(|| VaultError::TamperDetected {
                artifact: VAULT_MANIFEST_FILENAME.to_string(),
                reason: "vault_manifest.enc missing immediately after key rotation commit"
                    .to_string(),
            })?;
        if committed_manifest.key_epoch != new_epoch {
            return Err(VaultError::TamperDetected {
                artifact: VAULT_MANIFEST_FILENAME.to_string(),
                reason: format!(
                    "vault_manifest.enc key_epoch {} mismatches committed rotation epoch {}",
                    committed_manifest.key_epoch, new_epoch
                ),
            });
        }

        // `P0 #1`: Unlink rotation journals (`old_key` first, then `new_key`) BEFORE wiping staging.
        unlink_rotation_journals(&root, RotationJournalUnlinkOrder::CommitForward)?;
        #[cfg(test)]
        if matches!(
            fault,
            Some(KeyRotationFaultView::AfterJournalDeletedBeforeStagingWipe)
        ) {
            return Err(VaultError::Io {
                path: root
                    .join(MIGRATION_STAGING_DIR)
                    .join(&tx_id)
                    .display()
                    .to_string(),
                reason: "simulated crash after rotation journal deletion before staging wipe"
                    .to_string(),
            });
        }
        wipe_rotation_staging_dir(&root, &tx_id)?;

        Ok(KeyRotationReceipt {
            rotated: true,
            previous_key_epoch: prev_epoch,
            new_key_epoch: new_epoch,
            files_reencrypted,
            area_counts,
            old_key_zeroized: true,
            cloud_egress_bytes: 0,
        })
    }

    /// Recover an interrupted key rotation using the vault's current key (`self.key`).
    ///
    /// - If `rotation_journal.enc` decrypts under `self.key` (`old_key`), rolls back any partial
    ///   swap from `backup/` and cleans up staging/journals.
    /// - If `rotation_journal_next.enc` decrypts under `self.key` (`new_key` already promoted),
    ///   completes forward swap from `staged/` and cleans up staging/journals.
    pub fn recover_interrupted_key_rotation(&self) -> Result<bool, VaultError> {
        if self.is_key_zeroized() {
            return Err(VaultError::WeakKey);
        }
        let _lock = MigrationLockGuard::acquire(self.root_dir()).map_err(migration_to_vault_err)?;
        let _tx_guard = self.begin_whole_vault_transaction(false)?;
        let root = self.root_dir();
        let j_old_path = root.join(ROTATION_JOURNAL_FILENAME);
        let j_new_path = root.join(ROTATION_JOURNAL_NEXT_FILENAME);

        let old_exists = confined_path_exists(root, &j_old_path)?;
        let new_exists = confined_path_exists(root, &j_new_path)?;
        if !old_exists && !new_exists {
            let _ = sweep_orphan_staging_entries_locked(root)?;
            return Ok(false);
        }

        if new_exists {
            let raw = read_regular_file_confined(root, &j_new_path)?;
            match self.decrypt_scoped_bytes(
                ROTATION_JOURNAL_NEXT_AAD,
                &raw,
                ROTATION_JOURNAL_NEXT_FILENAME,
            ) {
                Ok(plain) => {
                    let journal: KeyRotationJournal = serde_json::from_slice(&plain)?;
                    finish_forward_rotation_from_staged(root, self.vault_key_bytes(), &journal)?;
                    crate::vault::write_vault_key_check_confined(root, self.vault_key_bytes())?;
                    let manifest = MigrationEngine::load_manifest(self)
                        .map_err(migration_to_vault_err)?
                        .ok_or_else(|| VaultError::TamperDetected {
                            artifact: VAULT_MANIFEST_FILENAME.to_string(),
                            reason:
                                "vault_manifest.enc missing after forward key-rotation recovery"
                                    .to_string(),
                        })?;
                    let committed_epoch = manifest.key_epoch.max(journal.new_key_epoch).max(1);
                    self.coordinator()
                        .advance_key_epoch(committed_epoch, self.vault_key_bytes());
                    self.set_handle_key_epoch(committed_epoch);
                    cleanup_rotation_artifacts(
                        root,
                        &journal.tx_id,
                        RotationJournalUnlinkOrder::CommitForward,
                    )?;
                    return Ok(true);
                }
                Err(VaultError::TamperDetected { .. }) => {}
                Err(other) => return Err(other),
            }
        }

        if old_exists {
            let raw = read_regular_file_confined(root, &j_old_path)?;
            let plain = Zeroizing::new(self.decrypt_scoped_bytes(
                ROTATION_JOURNAL_AAD,
                &raw,
                ROTATION_JOURNAL_FILENAME,
            )?);
            let journal: KeyRotationJournal = serde_json::from_slice(&plain)?;
            if journal.phase == MigrationStatus::Swapping {
                rollback_rotation_from_backup(root, self.vault_key_bytes(), &journal)?;
            }
            crate::vault::write_vault_key_check_confined(root, self.vault_key_bytes())?;
            let _ = MigrationEngine::load_manifest(self).map_err(migration_to_vault_err)?;
            self.coordinator()
                .advance_key_epoch(journal.previous_key_epoch.max(1), self.vault_key_bytes());
            self.set_handle_key_epoch(journal.previous_key_epoch.max(1));
            cleanup_rotation_artifacts(
                root,
                &journal.tx_id,
                RotationJournalUnlinkOrder::RollbackToOld,
            )?;
            return Ok(true);
        }

        Err(VaultError::TamperDetected {
            artifact: ROTATION_JOURNAL_NEXT_FILENAME.to_string(),
            reason: "interrupted key rotation journal could not be authenticated with current key"
                .to_string(),
        })
    }

    /// Recover an interrupted key rotation when the caller holds `old_key` in `self` and
    /// optionally supplies `candidate_new_key` from a native pending Keychain/StrongBox slot.
    ///
    /// If `candidate_new_key` authenticates `rotation_journal_next.enc`, completes the rotation
    /// forward and switches `self` to `candidate_new_key`; otherwise delegates to
    /// [`Self::recover_interrupted_key_rotation`].
    pub fn recover_vault_key_rotation(
        &mut self,
        candidate_new_key: Option<Zeroizing<[u8; 32]>>,
    ) -> Result<bool, VaultError> {
        if self.is_key_zeroized() {
            return Err(VaultError::WeakKey);
        }
        if let Some(new_key) = candidate_new_key {
            if new_key.iter().all(|&b| b == 0) {
                return Err(VaultError::WeakKey);
            }
            let _lock =
                MigrationLockGuard::acquire(self.root_dir()).map_err(migration_to_vault_err)?;
            let _tx_guard = self.begin_whole_vault_transaction(false)?;
            let root = self.root_dir().to_path_buf();
            let j_new_path = root.join(ROTATION_JOURNAL_NEXT_FILENAME);
            if confined_path_exists(&root, &j_new_path)? {
                let raw = read_regular_file_confined(&root, &j_new_path)?;
                match decrypt_with_raw_key(
                    &new_key,
                    ROTATION_JOURNAL_NEXT_AAD,
                    &raw,
                    ROTATION_JOURNAL_NEXT_FILENAME,
                ) {
                    Ok(plain) => {
                        let journal: KeyRotationJournal = serde_json::from_slice(&plain)?;
                        finish_forward_rotation_from_staged(&root, &new_key, &journal)?;
                        self.replace_vault_key_after_rotation(
                            new_key,
                            journal.new_key_epoch.max(1),
                        )?;
                        let manifest = MigrationEngine::load_manifest(self)
                            .map_err(migration_to_vault_err)?
                            .ok_or_else(|| VaultError::TamperDetected {
                                artifact: VAULT_MANIFEST_FILENAME.to_string(),
                                reason: "vault_manifest.enc missing after candidate_new_key rotation recovery"
                                    .to_string(),
                            })?;
                        if manifest.key_epoch != journal.new_key_epoch {
                            return Err(VaultError::TamperDetected {
                                artifact: VAULT_MANIFEST_FILENAME.to_string(),
                                reason: format!(
                                    "vault_manifest.enc key_epoch {} mismatches recovered epoch {}",
                                    manifest.key_epoch, journal.new_key_epoch
                                ),
                            });
                        }
                        cleanup_rotation_artifacts(
                            &root,
                            &journal.tx_id,
                            RotationJournalUnlinkOrder::CommitForward,
                        )?;
                        return Ok(true);
                    }
                    Err(VaultError::TamperDetected { .. }) => {}
                    Err(other) => return Err(other),
                }
            }
            drop(_tx_guard);
            drop(_lock);
        }
        self.recover_interrupted_key_rotation()
    }
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyRotationFaultView {
    AfterStaged,
    MidSwappingAfterFirstFile,
    AfterJournalDeletedBeforeStagingWipe,
}

#[cfg(not(test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyRotationFaultView {}

#[cfg(test)]
impl From<KeyRotationFaultInjection> for KeyRotationFaultView {
    fn from(value: KeyRotationFaultInjection) -> Self {
        match value {
            KeyRotationFaultInjection::AfterStaged => Self::AfterStaged,
            KeyRotationFaultInjection::MidSwappingAfterFirstFile => Self::MidSwappingAfterFirstFile,
            KeyRotationFaultInjection::AfterJournalDeletedBeforeStagingWipe => {
                Self::AfterJournalDeletedBeforeStagingWipe
            }
        }
    }
}

struct RotationTarget {
    rel_path: String,
    aad: String,
    area: String,
}

struct PlannedMutation {
    live_rel_path: String,
    aad: String,
    original_bytes: Vec<u8>,
    staged_bytes: Vec<u8>,
    before_sha256: String,
    after_sha256: String,
    kind: PlannedMutationKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PlannedMutationKind {
    Prefs,
    Triggers,
    AppData,
}

/// Crash-safe OS advisory `flock` guard on `<vault_root>/.migration.lock` (`Mobile #5`).
///
/// Unlike a sentinel-only `O_EXCL` file, kernel advisory `flock` (`LOCK_EX | LOCK_NB`) is
/// automatically released by the OS on `SIGKILL` / process crash, allowing the next process
/// to reclaim `.migration.lock` cleanly and roll forward or roll back the persisted journal
/// without deadlocking.
pub(crate) struct MigrationLockGuard {
    file: fs::File,
}

impl MigrationLockGuard {
    pub(crate) fn acquire(root_dir: &Path) -> Result<Self, MigrationError> {
        ensure_private_dir_confined(root_dir, root_dir)?;
        let lock_path = root_dir.join(MIGRATION_LOCK_FILENAME);
        verify_confined_path_no_symlinks(root_dir, &lock_path, true)?;
        if let Ok(existing_meta) = fs::symlink_metadata(&lock_path) {
            if existing_meta.file_type().is_symlink() || !existing_meta.file_type().is_file() {
                return Err(MigrationError::Io {
                    path: lock_path.display().to_string(),
                    reason: "refusing symlinked or non-regular .migration.lock".to_string(),
                });
            }
        }

        let mut opts = OpenOptions::new();
        opts.read(true).write(true).create(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
            opts.custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW);
        }
        let mut file = opts.open(&lock_path).map_err(|e| MigrationError::Io {
            path: lock_path.display().to_string(),
            reason: e.to_string(),
        })?;
        let file_meta = file.metadata().map_err(|e| MigrationError::Io {
            path: lock_path.display().to_string(),
            reason: e.to_string(),
        })?;
        if !file_meta.file_type().is_file() {
            return Err(MigrationError::Io {
                path: lock_path.display().to_string(),
                reason: "opened .migration.lock is not a regular file".to_string(),
            });
        }

        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;
            loop {
                // SAFETY: `file.as_raw_fd()` is a valid open file descriptor owned by `file`.
                let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
                if rc == 0 {
                    break;
                }
                let err = std::io::Error::last_os_error();
                if err.kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                if err.kind() == std::io::ErrorKind::WouldBlock
                    || err.raw_os_error() == Some(libc::EWOULDBLOCK)
                    || err.raw_os_error() == Some(libc::EAGAIN)
                {
                    return Err(MigrationError::LockContended {
                        lock_path: lock_path.display().to_string(),
                    });
                }
                return Err(MigrationError::Io {
                    path: lock_path.display().to_string(),
                    reason: format!("flock(.migration.lock) failed: {err}"),
                });
            }
        }

        let _ = file.set_len(0);
        let marker = format!(
            "pid={}\nstarted_at={}\n",
            std::process::id(),
            current_unix_secs()
        );
        let _ = file.write_all(marker.as_bytes());
        let _ = file.flush();
        let _ = file.sync_all();
        Ok(Self { file })
    }
}

impl Drop for MigrationLockGuard {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;
            // SAFETY: `self.file` owns a valid open file descriptor until `Drop` completes.
            let _ = unsafe { libc::flock(self.file.as_raw_fd(), libc::LOCK_UN) };
        }
    }
}

fn migration_to_vault_err(err: MigrationError) -> VaultError {
    match err {
        MigrationError::Vault(v) => v,
        MigrationError::DowngradeUnsupported {
            artifact,
            found_version,
            max_supported,
        } => VaultError::DowngradeUnsupported {
            artifact,
            found_version,
            max_supported,
        },
        MigrationError::LockContended { lock_path } => VaultError::MigrationLocked { lock_path },
        MigrationError::Io { path, reason } => VaultError::Io { path, reason },
        other => VaultError::TamperDetected {
            artifact: "vault_migration".to_string(),
            reason: other.to_string(),
        },
    }
}

fn check_manifest_value_versions(value: &serde_json::Value) -> Result<(), MigrationError> {
    let Some(map) = value.as_object() else {
        return Err(MigrationError::Vault(VaultError::TamperDetected {
            artifact: VAULT_MANIFEST_FILENAME.to_string(),
            reason: "vault manifest must be a JSON object".to_string(),
        }));
    };
    let checks = [
        ("vault_schema_version", CURRENT_VAULT_SCHEMA_VERSION),
        (
            "app_envelope_schema_version",
            BUNDLE_ENVELOPE_SCHEMA_VERSION,
        ),
        ("data_store_schema_version", DATA_STORE_SCHEMA_VERSION),
        ("prefs_schema_version", USER_PREFS_SCHEMA_VERSION),
        ("triggers_schema_version", LOCAL_TRIGGERS_SCHEMA_VERSION),
        ("workspace_schema_version", WORKSPACE_SCHEMA_VERSION),
        ("md_workspace_schema_version", MD_WORKSPACE_SCHEMA_VERSION),
        (
            "assistant_thread_schema_version",
            CURRENT_ASSISTANT_THREAD_SCHEMA_VERSION,
        ),
    ];
    for (field, max_supported) in checks {
        if let Some(val) = map.get(field) {
            let Some(ver) = val.as_u64() else {
                return Err(MigrationError::Vault(VaultError::TamperDetected {
                    artifact: VAULT_MANIFEST_FILENAME.to_string(),
                    reason: format!("non-integer manifest version field '{field}'"),
                }));
            };
            if ver == 0 {
                return Err(MigrationError::Vault(VaultError::TamperDetected {
                    artifact: VAULT_MANIFEST_FILENAME.to_string(),
                    reason: format!("manifest field '{field}' must be >= 1"),
                }));
            }
            if ver > u64::from(max_supported) {
                return Err(MigrationError::DowngradeUnsupported {
                    artifact: format!("{VAULT_MANIFEST_FILENAME}:{field}"),
                    found_version: u32::try_from(ver).unwrap_or(u32::MAX),
                    max_supported,
                });
            }
        }
    }
    if let Some(epoch_val) = map.get("key_epoch") {
        let Some(epoch) = epoch_val.as_u64() else {
            return Err(MigrationError::Vault(VaultError::TamperDetected {
                artifact: VAULT_MANIFEST_FILENAME.to_string(),
                reason: "non-integer manifest field 'key_epoch'".to_string(),
            }));
        };
        if epoch == 0 {
            return Err(MigrationError::Vault(VaultError::TamperDetected {
                artifact: VAULT_MANIFEST_FILENAME.to_string(),
                reason: "manifest field 'key_epoch' must be >= 1".to_string(),
            }));
        }
    }
    Ok(())
}

fn validate_manifest_versions(m: &VaultManifest) -> Result<(), MigrationError> {
    let checks = [
        (
            "vault_schema_version",
            m.vault_schema_version,
            CURRENT_VAULT_SCHEMA_VERSION,
        ),
        (
            "app_envelope_schema_version",
            m.app_envelope_schema_version,
            BUNDLE_ENVELOPE_SCHEMA_VERSION,
        ),
        (
            "data_store_schema_version",
            m.data_store_schema_version,
            DATA_STORE_SCHEMA_VERSION,
        ),
        (
            "prefs_schema_version",
            m.prefs_schema_version,
            USER_PREFS_SCHEMA_VERSION,
        ),
        (
            "triggers_schema_version",
            m.triggers_schema_version,
            LOCAL_TRIGGERS_SCHEMA_VERSION,
        ),
        (
            "workspace_schema_version",
            m.workspace_schema_version,
            WORKSPACE_SCHEMA_VERSION,
        ),
        (
            "md_workspace_schema_version",
            m.md_workspace_schema_version,
            MD_WORKSPACE_SCHEMA_VERSION,
        ),
        (
            "assistant_thread_schema_version",
            m.assistant_thread_schema_version,
            CURRENT_ASSISTANT_THREAD_SCHEMA_VERSION,
        ),
    ];
    for (field, found, max_supported) in checks {
        if found == 0 {
            return Err(MigrationError::Vault(VaultError::TamperDetected {
                artifact: VAULT_MANIFEST_FILENAME.to_string(),
                reason: format!("manifest field '{field}' must be >= 1"),
            }));
        }
        if found > max_supported {
            return Err(MigrationError::DowngradeUnsupported {
                artifact: format!("{VAULT_MANIFEST_FILENAME}:{field}"),
                found_version: found,
                max_supported,
            });
        }
    }
    if m.key_epoch == 0 {
        return Err(MigrationError::Vault(VaultError::TamperDetected {
            artifact: VAULT_MANIFEST_FILENAME.to_string(),
            reason: "manifest field 'key_epoch' must be >= 1".to_string(),
        }));
    }
    Ok(())
}

fn discover_app_subdirs(vault: &EncryptedVault) -> Result<Vec<String>, MigrationError> {
    let apps_dir = vault.root_dir().join("apps");
    if !confined_path_exists(vault.root_dir(), &apps_dir)? {
        return Ok(Vec::new());
    }
    let entries = read_dir_confined(vault.root_dir(), &apps_dir)?;
    let mut ids = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| MigrationError::Io {
            path: apps_dir.display().to_string(),
            reason: e.to_string(),
        })?;
        if let Some(name) = entry.file_name().to_str() {
            if validate_app_id(name).is_ok() {
                verify_confined_path_no_symlinks(vault.root_dir(), &entry.path(), false)?;
                ids.push(name.to_string());
            }
        }
    }
    ids.sort();
    Ok(ids)
}

fn is_immediate_abort_migration_error(err: &MigrationError) -> bool {
    matches!(
        err,
        MigrationError::DowngradeUnsupported { .. }
            | MigrationError::Io { .. }
            | MigrationError::Vault(VaultError::Io { .. } | VaultError::WeakKey)
    )
}

fn is_health_inspect_fatal_error(err: &MigrationError) -> bool {
    matches!(
        err,
        MigrationError::Io { .. }
            | MigrationError::Vault(VaultError::Io { .. } | VaultError::WeakKey)
    )
}

fn discover_md_workspace_subdirs(vault: &EncryptedVault) -> Result<Vec<String>, MigrationError> {
    let md_dir = vault.root_dir().join(MD_WORKSPACES_DIR);
    if !confined_path_exists(vault.root_dir(), &md_dir)? {
        return Ok(Vec::new());
    }
    let entries = read_dir_confined(vault.root_dir(), &md_dir)?;
    let mut scopes = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| MigrationError::Io {
            path: md_dir.display().to_string(),
            reason: e.to_string(),
        })?;
        if let Some(name) = entry.file_name().to_str() {
            if validate_scope_id("scope_id", name).is_ok() {
                verify_confined_path_no_symlinks(vault.root_dir(), &entry.path(), false)?;
                scopes.push(name.to_string());
            }
        }
    }
    scopes.sort();
    Ok(scopes)
}

fn inspect_md_workspace_store(
    vault: &EncryptedVault,
    scope_id: &str,
) -> Result<(), MigrationError> {
    let root = vault.root_dir();
    let rel_path = PathBuf::from(MD_WORKSPACES_DIR)
        .join(scope_id)
        .join("workspace.enc");
    let rel_str = format!("{MD_WORKSPACES_DIR}/{scope_id}/workspace.enc");
    if !confined_path_exists(root, &root.join(&rel_path))? {
        return Ok(());
    }
    let Some(plain) = vault.read_scoped_encrypted_bytes(&rel_path, &md_workspace_aad(scope_id))?
    else {
        return Ok(());
    };
    check_json_schema_version(&plain, &rel_str, MD_WORKSPACE_SCHEMA_VERSION)?;
    if let Ok(serde_json::Value::Object(map)) = serde_json::from_slice::<serde_json::Value>(&plain)
    {
        if let Some(canonical_val) = map.get("workspace").and_then(|w| w.get("canonical")) {
            if let Some(ver_val) = canonical_val.get("schema_version") {
                let Some(ver_u64) = ver_val.as_u64() else {
                    return Err(MigrationError::Vault(VaultError::TamperDetected {
                        artifact: rel_str,
                        reason: "invalid non-integer canonical schema_version".to_string(),
                    }));
                };
                if ver_u64 == 0 {
                    return Err(MigrationError::Vault(VaultError::TamperDetected {
                        artifact: rel_str,
                        reason: "canonical schema_version must be >= 1".to_string(),
                    }));
                }
                if ver_u64 > u64::from(CANONICAL_SCHEMA_VERSION) {
                    return Err(MigrationError::DowngradeUnsupported {
                        artifact: format!("{rel_str}:canonical"),
                        found_version: u32::try_from(ver_u64).unwrap_or(u32::MAX),
                        max_supported: CANONICAL_SCHEMA_VERSION,
                    });
                }
            }
        }
    }
    if !is_ephemeral_only_app_id(scope_id) {
        let _ = SovereignMarkdownWorkspace::load_from_vault(vault, scope_id)?;
    }
    Ok(())
}

fn discover_assistant_thread_ids(vault: &EncryptedVault) -> Result<Vec<String>, MigrationError> {
    let threads_dir = vault.root_dir().join("assistant").join("threads");
    if !confined_path_exists(vault.root_dir(), &threads_dir)? {
        return Ok(Vec::new());
    }
    let entries = read_dir_confined(vault.root_dir(), &threads_dir)?;
    let mut ids = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| MigrationError::Io {
            path: threads_dir.display().to_string(),
            reason: e.to_string(),
        })?;
        let Some(fname) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if !fname.ends_with(".enc") {
            continue;
        }
        verify_confined_path_no_symlinks(vault.root_dir(), &entry.path(), false)?;
        if let Some(thread_id) = fname.strip_suffix(".enc") {
            if validate_scope_id("thread_id", thread_id).is_ok() {
                ids.push(thread_id.to_string());
            }
        }
    }
    ids.sort();
    Ok(ids)
}

fn inspect_assistant_thread_store(
    vault: &EncryptedVault,
    thread_id: &str,
) -> Result<(), MigrationError> {
    let rel_path = PathBuf::from("assistant")
        .join("threads")
        .join(format!("{thread_id}.enc"));
    let rel_str = format!("assistant/threads/{thread_id}.enc");
    let Some(plain) =
        vault.read_scoped_encrypted_bytes(&rel_path, &assistant_thread_aad(thread_id))?
    else {
        return Ok(());
    };
    check_json_schema_version(&plain, &rel_str, CURRENT_ASSISTANT_THREAD_SCHEMA_VERSION)?;
    let _: serde_json::Value = serde_json::from_slice(&plain).map_err(|e| {
        MigrationError::Vault(VaultError::TamperDetected {
            artifact: rel_str,
            reason: format!("corrupt assistant thread JSON: {e}"),
        })
    })?;
    Ok(())
}

fn inspect_app_snapshots_health(
    vault: &EncryptedVault,
    app_id: &str,
) -> Result<Vec<(String, MigrationError)>, MigrationError> {
    let root = vault.root_dir();
    let snap_dir = root.join("apps").join(app_id).join("snapshots");
    if !confined_path_exists(root, &snap_dir)? {
        return Ok(Vec::new());
    }
    let mut errors = Vec::new();
    let mut entries: Vec<String> = Vec::new();
    for entry in read_dir_confined(root, &snap_dir)? {
        let entry = entry.map_err(|e| MigrationError::Io {
            path: snap_dir.display().to_string(),
            reason: e.to_string(),
        })?;
        let Some(fname) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if !fname.ends_with(".enc") {
            continue;
        }
        verify_confined_path_no_symlinks(root, &entry.path(), false)?;
        entries.push(fname);
    }
    entries.sort();
    for fname in entries {
        let rel_path = PathBuf::from("apps")
            .join(app_id)
            .join("snapshots")
            .join(&fname);
        let rel_str = format!("apps/{app_id}/snapshots/{fname}");
        let is_data = fname.ends_with(".data.enc");
        let kind = if is_data { "data_snapshot" } else { "snapshot" };
        let aad = format!("selfware-mobile:v1:{app_id}:{kind}");
        match vault.read_scoped_encrypted_bytes(&rel_path, &aad) {
            Ok(Some(plain)) => {
                let max_ver = if is_data {
                    DATA_STORE_SCHEMA_VERSION
                } else {
                    BUNDLE_ENVELOPE_SCHEMA_VERSION
                };
                if let Err(err) = check_json_schema_version(&plain, &rel_str, max_ver) {
                    errors.push((rel_str, MigrationError::from(err)));
                } else if is_data && app_id == HEALTH_APP_ID {
                    match serde_json::from_slice::<MicroAppDataStore>(&plain) {
                        Ok(store) => {
                            if let Err(err) = extract_sorted_records(&store) {
                                let mapped = match err {
                                    HealthDiagnosticsError::Vault(
                                        VaultError::DowngradeUnsupported {
                                            found_version,
                                            max_supported,
                                            ..
                                        },
                                    ) => MigrationError::DowngradeUnsupported {
                                        artifact: rel_str.clone(),
                                        found_version,
                                        max_supported,
                                    },
                                    HealthDiagnosticsError::Vault(VaultError::TamperDetected {
                                        reason,
                                        ..
                                    }) => MigrationError::Vault(VaultError::TamperDetected {
                                        artifact: rel_str.clone(),
                                        reason,
                                    }),
                                    other => MigrationError::from(other),
                                };
                                if is_health_inspect_fatal_error(&mapped) {
                                    return Err(mapped);
                                }
                                errors.push((rel_str, mapped));
                            }
                        }
                        Err(e) => {
                            errors.push((
                                rel_str.clone(),
                                MigrationError::Vault(VaultError::TamperDetected {
                                    artifact: rel_str,
                                    reason: format!("corrupt health timeline snapshot JSON: {e}"),
                                }),
                            ));
                        }
                    }
                }
            }
            Ok(None) => {}
            Err(err) => {
                let mig_err = MigrationError::from(err);
                if is_health_inspect_fatal_error(&mig_err) {
                    return Err(mig_err);
                }
                errors.push((rel_str, mig_err));
            }
        }
    }
    Ok(errors)
}

fn inspect_workspaces_and_identity_health(
    vault: &EncryptedVault,
) -> Result<Vec<(String, MigrationError)>, MigrationError> {
    let root = vault.root_dir();
    let mut errors = Vec::new();

    // identity/pq_root_v2.enc (raw 32-byte key blob; verify SWMV version + AEAD + confinement).
    let pq_rel = Path::new("identity").join("pq_root_v2.enc");
    if confined_path_exists(root, &root.join(&pq_rel))? {
        if let Err(err) = vault.read_scoped_encrypted_bytes(&pq_rel, PQ_IDENTITY_AAD) {
            let mig_err = MigrationError::from(err);
            if is_health_inspect_fatal_error(&mig_err) {
                return Err(mig_err);
            }
            errors.push(("identity/pq_root_v2.enc".to_string(), mig_err));
        }
    }

    // workspaces/index.enc + workspaces/<ws_id>/{meta.enc, commits/*.enc, blobs/*.enc}
    let ws_dir = root.join("workspaces");
    if !confined_path_exists(root, &ws_dir)? {
        return Ok(errors);
    }

    let index_rel = Path::new("workspaces").join("index.enc");
    if confined_path_exists(root, &root.join(&index_rel))? {
        match vault.read_scoped_encrypted_bytes(&index_rel, WS_REGISTRY_AAD) {
            Ok(Some(plain)) => {
                if let Err(err) = check_json_schema_version(
                    &plain,
                    "workspaces/index.enc",
                    WORKSPACE_SCHEMA_VERSION,
                ) {
                    let mig_err = MigrationError::from(err);
                    if is_health_inspect_fatal_error(&mig_err) {
                        return Err(mig_err);
                    }
                    errors.push(("workspaces/index.enc".to_string(), mig_err));
                } else if let Err(e) = serde_json::from_slice::<serde_json::Value>(&plain) {
                    errors.push((
                        "workspaces/index.enc".to_string(),
                        MigrationError::Vault(VaultError::TamperDetected {
                            artifact: "workspaces/index.enc".to_string(),
                            reason: format!("corrupt workspace registry JSON: {e}"),
                        }),
                    ));
                }
            }
            Ok(None) => {}
            Err(err) => {
                let mig_err = MigrationError::from(err);
                if is_health_inspect_fatal_error(&mig_err) {
                    return Err(mig_err);
                }
                errors.push(("workspaces/index.enc".to_string(), mig_err));
            }
        }
    }

    let mut ws_ids = Vec::new();
    for entry in read_dir_confined(root, &ws_dir)? {
        let entry = entry.map_err(|e| MigrationError::Io {
            path: ws_dir.display().to_string(),
            reason: e.to_string(),
        })?;
        let Some(ws_id) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if validate_workspace_id(&ws_id).is_err() {
            continue;
        }
        let ws_path = entry.path();
        verify_confined_path_no_symlinks(root, &ws_path, false)?;
        if ws_path.is_dir() {
            ws_ids.push(ws_id);
        }
    }
    ws_ids.sort();

    for ws_id in ws_ids {
        let meta_rel = PathBuf::from("workspaces").join(&ws_id).join("meta.enc");
        let meta_rel_str = format!("workspaces/{ws_id}/meta.enc");
        if confined_path_exists(root, &root.join(&meta_rel))? {
            let aad = format!("selfware-mobile:v1:ws:{ws_id}:meta");
            match vault.read_scoped_encrypted_bytes(&meta_rel, &aad) {
                Ok(Some(plain)) => {
                    if let Err(err) =
                        check_json_schema_version(&plain, &meta_rel_str, WORKSPACE_SCHEMA_VERSION)
                    {
                        let mig_err = MigrationError::from(err);
                        if is_health_inspect_fatal_error(&mig_err) {
                            return Err(mig_err);
                        }
                        errors.push((meta_rel_str, mig_err));
                    } else if let Err(e) = serde_json::from_slice::<serde_json::Value>(&plain) {
                        errors.push((
                            meta_rel_str.clone(),
                            MigrationError::Vault(VaultError::TamperDetected {
                                artifact: meta_rel_str,
                                reason: format!("corrupt workspace metadata JSON: {e}"),
                            }),
                        ));
                    }
                }
                Ok(None) => {}
                Err(err) => {
                    let mig_err = MigrationError::from(err);
                    if is_health_inspect_fatal_error(&mig_err) {
                        return Err(mig_err);
                    }
                    errors.push((meta_rel_str, mig_err));
                }
            }
        }

        for (subdir, kind_prefix, check_json) in
            [("commits", "commit", true), ("blobs", "blob", false)]
        {
            let sub_dir = ws_dir.join(&ws_id).join(subdir);
            if !confined_path_exists(root, &sub_dir)? {
                continue;
            }
            let mut fnames = Vec::new();
            for sub_entry in read_dir_confined(root, &sub_dir)? {
                let sub_entry = sub_entry.map_err(|e| MigrationError::Io {
                    path: sub_dir.display().to_string(),
                    reason: e.to_string(),
                })?;
                let Some(fname) = sub_entry.file_name().to_str().map(str::to_string) else {
                    continue;
                };
                if !fname.ends_with(".enc") {
                    continue;
                }
                verify_confined_path_no_symlinks(root, &sub_entry.path(), false)?;
                fnames.push(fname);
            }
            fnames.sort();
            for fname in fnames {
                let Some(stem) = fname.strip_suffix(".enc") else {
                    continue;
                };
                let rel_path = PathBuf::from("workspaces")
                    .join(&ws_id)
                    .join(subdir)
                    .join(&fname);
                let rel_str = format!("workspaces/{ws_id}/{subdir}/{fname}");
                let aad = format!("selfware-mobile:v1:ws:{ws_id}:{kind_prefix}:{stem}");
                match vault.read_scoped_encrypted_bytes(&rel_path, &aad) {
                    Ok(Some(plain)) => {
                        if check_json {
                            if let Err(err) = check_json_schema_version(
                                &plain,
                                &rel_str,
                                WORKSPACE_SCHEMA_VERSION,
                            ) {
                                let mig_err = MigrationError::from(err);
                                if is_health_inspect_fatal_error(&mig_err) {
                                    return Err(mig_err);
                                }
                                errors.push((rel_str, mig_err));
                            } else if let Err(e) =
                                serde_json::from_slice::<serde_json::Value>(&plain)
                            {
                                errors.push((
                                    rel_str.clone(),
                                    MigrationError::Vault(VaultError::TamperDetected {
                                        artifact: rel_str,
                                        reason: format!("corrupt workspace commit JSON: {e}"),
                                    }),
                                ));
                            }
                        }
                    }
                    Ok(None) => {}
                    Err(err) => {
                        let mig_err = MigrationError::from(err);
                        if is_health_inspect_fatal_error(&mig_err) {
                            return Err(mig_err);
                        }
                        errors.push((rel_str, mig_err));
                    }
                }
            }
        }
    }

    Ok(errors)
}

fn json_lacks_schema_version(plaintext: &[u8]) -> bool {
    match serde_json::from_slice::<serde_json::Value>(plaintext) {
        Ok(serde_json::Value::Object(map)) => !map.contains_key("schema_version"),
        _ => false,
    }
}

fn health_records_lack_schema_version(plaintext: &[u8]) -> bool {
    let Ok(serde_json::Value::Object(map)) = serde_json::from_slice::<serde_json::Value>(plaintext)
    else {
        return false;
    };
    let Some(records) = map.get("records").and_then(serde_json::Value::as_object) else {
        return false;
    };
    let Some(timeline) = records
        .get(HEALTH_TIMELINE_COLLECTION)
        .and_then(serde_json::Value::as_array)
    else {
        return false;
    };
    timeline.iter().any(|item| {
        item.as_object()
            .is_some_and(|obj| !obj.contains_key("schema_version"))
    })
}

fn inspect_and_plan_prefs_migration(
    vault: &EncryptedVault,
    rel_path: &Path,
) -> Result<Option<PlannedMutation>, MigrationError> {
    let abs = vault.root_dir().join(rel_path);
    let original_bytes = read_regular_file_confined(vault.root_dir(), &abs)?;
    let plain = Zeroizing::new(vault.decrypt_scoped_bytes(
        USER_PREFS_AAD,
        &original_bytes,
        USER_PREFS_FILENAME,
    )?);
    let needs_stamp = json_lacks_schema_version(&plain);
    let store = UserPreferencesStore::load_or_default(vault)?;
    if !needs_stamp {
        return Ok(None);
    }
    let updated_plain = Zeroizing::new(serde_json::to_vec(store.preferences())?);
    let staged_bytes = vault.encrypt_scoped_bytes(USER_PREFS_AAD, &updated_plain)?;
    Ok(Some(PlannedMutation {
        live_rel_path: path_to_slash_str(rel_path),
        aad: USER_PREFS_AAD.to_string(),
        before_sha256: sha256_hex_bytes(&original_bytes),
        after_sha256: sha256_hex_bytes(&staged_bytes),
        original_bytes,
        staged_bytes,
        kind: PlannedMutationKind::Prefs,
    }))
}

fn inspect_and_plan_triggers_migration(
    vault: &EncryptedVault,
    rel_path: &Path,
) -> Result<Option<PlannedMutation>, MigrationError> {
    let abs = vault.root_dir().join(rel_path);
    let original_bytes = read_regular_file_confined(vault.root_dir(), &abs)?;
    let plain = Zeroizing::new(vault.decrypt_scoped_bytes(
        LOCAL_TRIGGERS_AAD,
        &original_bytes,
        LOCAL_TRIGGERS_FILENAME,
    )?);
    let is_legacy_array = matches!(
        serde_json::from_slice::<serde_json::Value>(&plain),
        Ok(serde_json::Value::Array(_))
    );
    let store = LocalTriggerStore::load_or_default(vault)?;
    if !is_legacy_array {
        return Ok(None);
    }
    let env = LocalTriggerFileEnvelope {
        schema_version: LOCAL_TRIGGERS_SCHEMA_VERSION,
        rules: store.list().to_vec(),
    };
    let updated_plain = Zeroizing::new(serde_json::to_vec(&env)?);
    let staged_bytes = vault.encrypt_scoped_bytes(LOCAL_TRIGGERS_AAD, &updated_plain)?;
    Ok(Some(PlannedMutation {
        live_rel_path: path_to_slash_str(rel_path),
        aad: LOCAL_TRIGGERS_AAD.to_string(),
        before_sha256: sha256_hex_bytes(&original_bytes),
        after_sha256: sha256_hex_bytes(&staged_bytes),
        original_bytes,
        staged_bytes,
        kind: PlannedMutationKind::Triggers,
    }))
}

fn inspect_and_plan_app_data_migration(
    vault: &EncryptedVault,
    app_id: &str,
    rel_path: &Path,
) -> Result<Option<PlannedMutation>, MigrationError> {
    let abs = vault.root_dir().join(rel_path);
    let original_bytes = read_regular_file_confined(vault.root_dir(), &abs)?;
    let aad = format!("selfware-mobile:v1:{app_id}:data");
    let plain = Zeroizing::new(vault.decrypt_scoped_bytes(
        &aad,
        &original_bytes,
        &format!("{app_id}/data.enc"),
    )?);
    let data_lacks_ver = json_lacks_schema_version(&plain);
    let timeline_lacks_ver = app_id == HEALTH_APP_ID && health_records_lack_schema_version(&plain);
    let mut store = vault.load_data(app_id)?;
    let timeline_records = if app_id == HEALTH_APP_ID {
        let recs = extract_sorted_records(&store)?;
        let bundle_exists =
            confined_path_exists(vault.root_dir(), &vault.app_dir(app_id)?.join("bundle.enc"))?;
        if bundle_exists {
            let _ = EncryptedTimelineStore::list_records(vault)?;
        }
        Some(recs)
    } else {
        None
    };
    if !data_lacks_ver && !timeline_lacks_ver {
        return Ok(None);
    }
    store.schema_version = DATA_STORE_SCHEMA_VERSION;
    if timeline_lacks_ver {
        if let Some(records) = timeline_records {
            let updated_records = records
                .into_iter()
                .map(|mut rec| {
                    rec.schema_version = HEALTH_TIMELINE_RECORD_SCHEMA_VERSION;
                    serde_json::to_value(rec)
                })
                .collect::<Result<Vec<serde_json::Value>, _>>()?;
            store
                .records
                .insert(HEALTH_TIMELINE_COLLECTION.to_string(), updated_records);
        }
    }
    let updated_plain = Zeroizing::new(serde_json::to_vec(&store)?);
    let staged_bytes = vault.encrypt_scoped_bytes(&aad, &updated_plain)?;
    Ok(Some(PlannedMutation {
        live_rel_path: path_to_slash_str(rel_path),
        aad,
        before_sha256: sha256_hex_bytes(&original_bytes),
        after_sha256: sha256_hex_bytes(&staged_bytes),
        original_bytes,
        staged_bytes,
        kind: PlannedMutationKind::AppData,
    }))
}

fn verify_staged_target_blob(
    vault: &EncryptedVault,
    staged_rel: &Path,
    mutation: &PlannedMutation,
) -> Result<(), MigrationError> {
    let staged_abs = vault.root_dir().join(staged_rel);
    let raw = read_regular_file_confined(vault.root_dir(), &staged_abs)?;
    let plain =
        Zeroizing::new(vault.decrypt_scoped_bytes(&mutation.aad, &raw, &mutation.live_rel_path)?);
    match mutation.kind {
        PlannedMutationKind::Prefs => {
            let prefs: UserPreferences = serde_json::from_slice(&plain)?;
            prefs.validate_all()?;
        }
        PlannedMutationKind::Triggers => {
            let env: LocalTriggerFileEnvelope = serde_json::from_slice(&plain)?;
            if env.schema_version != LOCAL_TRIGGERS_SCHEMA_VERSION {
                return Err(MigrationError::CorruptStaging {
                    reason: "staged triggers envelope has wrong schema_version".to_string(),
                });
            }
        }
        PlannedMutationKind::AppData => {
            let store: MicroAppDataStore = serde_json::from_slice(&plain)?;
            if store.schema_version != DATA_STORE_SCHEMA_VERSION {
                return Err(MigrationError::CorruptStaging {
                    reason: "staged MicroAppDataStore has wrong schema_version".to_string(),
                });
            }
        }
    }
    Ok(())
}

fn quarantine_corrupt_file(
    vault: &EncryptedVault,
    original_rel_path: &str,
    reason: &str,
) -> Result<QuarantinedArtifact, MigrationError> {
    let root = vault.root_dir();
    let orig_abs = root.join(original_rel_path);
    let corrupt_bytes = read_regular_file_confined(root, &orig_abs)?;
    let now_unix = current_unix_secs();
    let safe_stem = original_rel_path.replace(['/', '\\'], "_");
    let mut rnd = [0u8; 4];
    rand::rng().fill_bytes(&mut rnd);
    let base_name = format!("{now_unix}_{}_{safe_stem}", hex::encode(rnd));

    let quarantine_rel = PathBuf::from(QUARANTINE_DIR).join(format!("{base_name}.corrupt"));
    let meta_rel = PathBuf::from(QUARANTINE_DIR).join(format!("{base_name}.meta.enc"));
    ensure_private_dir_confined(root, &root.join(QUARANTINE_DIR))?;
    atomic_write_file_confined(root, &root.join(&quarantine_rel), &corrupt_bytes)?;

    let artifact = QuarantinedArtifact {
        original_rel_path: original_rel_path.to_string(),
        quarantine_rel_path: path_to_slash_str(&quarantine_rel),
        reason: reason.to_string(),
        quarantined_at_unix: now_unix,
    };
    let meta_plain = Zeroizing::new(serde_json::to_vec(&artifact)?);
    vault.write_scoped_encrypted_bytes(&meta_rel, QUARANTINE_META_AAD, &meta_plain)?;

    wipe_single_path(&orig_abs)?;
    Ok(artifact)
}

fn load_quarantined_metadata_for_health(
    vault: &EncryptedVault,
) -> Result<(Vec<QuarantinedArtifact>, Vec<String>), MigrationError> {
    let root = vault.root_dir();
    let q_dir = root.join(QUARANTINE_DIR);
    if !confined_path_exists(root, &q_dir)? {
        return Ok((Vec::new(), Vec::new()));
    }
    let entries = read_dir_confined(root, &q_dir)?;
    let mut out = Vec::new();
    let mut unreadable = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| MigrationError::Io {
            path: q_dir.display().to_string(),
            reason: e.to_string(),
        })?;
        let Some(fname) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if !fname.ends_with(".meta.enc") {
            continue;
        }
        verify_confined_path_no_symlinks(root, &entry.path(), false)?;
        let rel = PathBuf::from(QUARANTINE_DIR).join(&fname);
        let rel_str = format!("{QUARANTINE_DIR}/{fname}");
        match vault.read_scoped_encrypted_bytes(&rel, QUARANTINE_META_AAD) {
            Ok(Some(plain)) => match serde_json::from_slice::<QuarantinedArtifact>(&plain) {
                Ok(meta) => out.push(meta),
                Err(_) => unreadable.push(rel_str),
            },
            Ok(None) => {}
            Err(err) => {
                let mig_err = MigrationError::from(err);
                if is_immediate_abort_migration_error(&mig_err) {
                    return Err(mig_err);
                }
                unreadable.push(rel_str);
            }
        }
    }
    out.sort_by(|a, b| {
        a.quarantined_at_unix
            .cmp(&b.quarantined_at_unix)
            .then_with(|| a.quarantine_rel_path.cmp(&b.quarantine_rel_path))
    });
    Ok((out, unreadable))
}

fn collect_key_rotation_targets(vault: &EncryptedVault) -> Result<Vec<RotationTarget>, VaultError> {
    let root = vault.root_dir();
    let mut targets = Vec::new();

    // 1. apps/<app_id>/{bundle.enc, data.enc, snapshots/*.enc}
    let apps_dir = root.join("apps");
    if confined_path_exists(root, &apps_dir)? {
        for entry in read_dir_confined(root, &apps_dir)? {
            let entry = entry.map_err(|e| VaultError::Io {
                path: apps_dir.display().to_string(),
                reason: e.to_string(),
            })?;
            let Some(app_id) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            if validate_app_id(&app_id).is_err() {
                continue;
            }
            verify_confined_path_no_symlinks(root, &entry.path(), false)?;
            for (fname, kind) in [("bundle.enc", "bundle"), ("data.enc", "data")] {
                let p = entry.path().join(fname);
                if confined_path_exists(root, &p)? {
                    targets.push(RotationTarget {
                        rel_path: format!("apps/{app_id}/{fname}"),
                        aad: format!("selfware-mobile:v1:{app_id}:{kind}"),
                        area: "apps".to_string(),
                    });
                }
            }
            let snap_dir = entry.path().join("snapshots");
            if confined_path_exists(root, &snap_dir)? {
                for snap_entry in read_dir_confined(root, &snap_dir)? {
                    let snap_entry = snap_entry.map_err(|e| VaultError::Io {
                        path: snap_dir.display().to_string(),
                        reason: e.to_string(),
                    })?;
                    let Some(fname) = snap_entry.file_name().to_str().map(str::to_string) else {
                        continue;
                    };
                    if !fname.ends_with(".enc") {
                        continue;
                    }
                    verify_confined_path_no_symlinks(root, &snap_entry.path(), false)?;
                    let kind = if fname.ends_with(".data.enc") {
                        "data_snapshot"
                    } else {
                        "snapshot"
                    };
                    targets.push(RotationTarget {
                        rel_path: format!("apps/{app_id}/snapshots/{fname}"),
                        aad: format!("selfware-mobile:v1:{app_id}:{kind}"),
                        area: "apps".to_string(),
                    });
                }
            }
        }
    }

    // 2. workspaces/{index.enc, <ws_id>/{meta.enc, blobs/<sha>.enc, commits/<cid>.enc}}
    let ws_dir = root.join("workspaces");
    if confined_path_exists(root, &ws_dir)? {
        let index_path = ws_dir.join("index.enc");
        if confined_path_exists(root, &index_path)? {
            targets.push(RotationTarget {
                rel_path: "workspaces/index.enc".to_string(),
                aad: WS_REGISTRY_AAD.to_string(),
                area: "workspaces".to_string(),
            });
        }
        for entry in read_dir_confined(root, &ws_dir)? {
            let entry = entry.map_err(|e| VaultError::Io {
                path: ws_dir.display().to_string(),
                reason: e.to_string(),
            })?;
            let Some(ws_id) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            if validate_workspace_id(&ws_id).is_err() {
                continue;
            }
            let ws_path = entry.path();
            verify_confined_path_no_symlinks(root, &ws_path, false)?;
            if !ws_path.is_dir() {
                continue;
            }
            let meta_path = ws_path.join("meta.enc");
            if confined_path_exists(root, &meta_path)? {
                targets.push(RotationTarget {
                    rel_path: format!("workspaces/{ws_id}/meta.enc"),
                    aad: format!("selfware-mobile:v1:ws:{ws_id}:meta"),
                    area: "workspaces".to_string(),
                });
            }
            for (subdir, kind_prefix) in [("blobs", "blob"), ("commits", "commit")] {
                let sub_path = ws_path.join(subdir);
                if confined_path_exists(root, &sub_path)? {
                    for sub_entry in read_dir_confined(root, &sub_path)? {
                        let sub_entry = sub_entry.map_err(|e| VaultError::Io {
                            path: sub_path.display().to_string(),
                            reason: e.to_string(),
                        })?;
                        let Some(fname) = sub_entry.file_name().to_str().map(str::to_string) else {
                            continue;
                        };
                        let Some(stem) = fname.strip_suffix(".enc") else {
                            continue;
                        };
                        verify_confined_path_no_symlinks(root, &sub_entry.path(), false)?;
                        targets.push(RotationTarget {
                            rel_path: format!("workspaces/{ws_id}/{subdir}/{fname}"),
                            aad: format!("selfware-mobile:v1:ws:{ws_id}:{kind_prefix}:{stem}"),
                            area: "workspaces".to_string(),
                        });
                    }
                }
            }
        }
    }

    // 3. prefs/user_prefs_v1.enc
    let prefs_path = root.join("prefs").join(USER_PREFS_FILENAME);
    if confined_path_exists(root, &prefs_path)? {
        targets.push(RotationTarget {
            rel_path: format!("prefs/{USER_PREFS_FILENAME}"),
            aad: USER_PREFS_AAD.to_string(),
            area: "prefs".to_string(),
        });
    }

    // 4. triggers/rules_v1.enc
    let triggers_path = root.join("triggers").join(LOCAL_TRIGGERS_FILENAME);
    if confined_path_exists(root, &triggers_path)? {
        targets.push(RotationTarget {
            rel_path: format!("triggers/{LOCAL_TRIGGERS_FILENAME}"),
            aad: LOCAL_TRIGGERS_AAD.to_string(),
            area: "triggers".to_string(),
        });
    }

    // 5. identity/pq_root_v2.enc
    let pq_path = root.join("identity").join("pq_root_v2.enc");
    if confined_path_exists(root, &pq_path)? {
        targets.push(RotationTarget {
            rel_path: "identity/pq_root_v2.enc".to_string(),
            aad: PQ_IDENTITY_AAD.to_string(),
            area: "identity".to_string(),
        });
    }

    // 6. md_workspaces/<scope_id>/workspace.enc
    let md_dir = root.join(MD_WORKSPACES_DIR);
    if confined_path_exists(root, &md_dir)? {
        for entry in read_dir_confined(root, &md_dir)? {
            let entry = entry.map_err(|e| VaultError::Io {
                path: md_dir.display().to_string(),
                reason: e.to_string(),
            })?;
            let Some(scope_id) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            if validate_scope_id("scope_id", &scope_id).is_err() {
                continue;
            }
            verify_confined_path_no_symlinks(root, &entry.path(), false)?;
            let ws_file = entry.path().join("workspace.enc");
            if confined_path_exists(root, &ws_file)? {
                targets.push(RotationTarget {
                    rel_path: format!("{MD_WORKSPACES_DIR}/{scope_id}/workspace.enc"),
                    aad: md_workspace_aad(&scope_id),
                    area: "md_workspaces".to_string(),
                });
            }
        }
    }

    // 7. assistant/threads/<thread_id>.enc
    let threads_dir = root.join("assistant").join("threads");
    if confined_path_exists(root, &threads_dir)? {
        for entry in read_dir_confined(root, &threads_dir)? {
            let entry = entry.map_err(|e| VaultError::Io {
                path: threads_dir.display().to_string(),
                reason: e.to_string(),
            })?;
            let Some(fname) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            let Some(thread_id) = fname.strip_suffix(".enc") else {
                continue;
            };
            if validate_scope_id("thread_id", thread_id).is_err() {
                continue;
            }
            verify_confined_path_no_symlinks(root, &entry.path(), false)?;
            targets.push(RotationTarget {
                rel_path: format!("assistant/threads/{fname}"),
                aad: assistant_thread_aad(thread_id),
                area: "assistant".to_string(),
            });
        }
    }

    // 8. quarantine/*.meta.enc (quarantine metadata is vault-key-encrypted; *.corrupt raw blobs are untouched)
    let quarantine_dir = root.join(QUARANTINE_DIR);
    if confined_path_exists(root, &quarantine_dir)? {
        for entry in read_dir_confined(root, &quarantine_dir)? {
            let entry = entry.map_err(|e| VaultError::Io {
                path: quarantine_dir.display().to_string(),
                reason: e.to_string(),
            })?;
            let Some(fname) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            if !fname.ends_with(".meta.enc") {
                continue;
            }
            verify_confined_path_no_symlinks(root, &entry.path(), false)?;
            targets.push(RotationTarget {
                rel_path: format!("{QUARANTINE_DIR}/{fname}"),
                aad: QUARANTINE_META_AAD.to_string(),
                area: QUARANTINE_DIR.to_string(),
            });
        }
    }

    // 9. Root-level & coach artifacts (privacy_ledger.enc, privacy_tx_provenance.enc, trusted_attestation_roots.enc, chain_journals.enc, coach/state_v1.enc, mesh_*.enc)
    for (rel_path, aad, area) in [
        (
            "privacy_ledger.enc",
            "selfware-mobile:v1:_privacy_ledger:ledger_v1",
            "ledger",
        ),
        (
            "privacy_tx_provenance.enc",
            "selfware-mobile:v1:privacy-tx-provenance",
            "ledger",
        ),
        (
            "trusted_attestation_roots.enc",
            "selfware-mobile:v1:trusted-attestation-roots",
            "identity",
        ),
        (
            "chain_journals.enc",
            "selfware-mobile:v1:chain-journals",
            "apps",
        ),
        (
            crate::invisible_forces::COACH_STATE_FILENAME,
            crate::invisible_forces::COACH_STATE_AAD,
            "coach",
        ),
        (
            "mesh_identity.enc",
            "selfware-mobile:v1:_mesh_identity:ed25519_seed",
            "mesh",
        ),
        (
            "mesh_biometric.enc",
            "selfware-mobile:v1:_mesh_biometric:p256_enrollment",
            "mesh",
        ),
        (
            "mesh_paired_session.enc",
            "selfware-mobile:v1:_mesh_session:paired_ack",
            "mesh",
        ),
        (
            "op_generation_state.enc",
            "selfware-mobile:v1:_op_generation:state",
            "runtime",
        ),
        (
            "mutation_checkpoint_wal.enc",
            "selfware-mobile:v1:_mutation_checkpoint:wal",
            "runtime",
        ),
        (
            "runtime_continuity.enc",
            "selfware-mobile:v1:_runtime_continuity:state",
            "runtime",
        ),
    ] {
        let p = root.join(rel_path);
        if confined_path_exists(root, &p)? {
            targets.push(RotationTarget {
                rel_path: rel_path.to_string(),
                aad: aad.to_string(),
                area: area.to_string(),
            });
        }
    }

    // 10. vault_manifest.enc
    let manifest_path = root.join(VAULT_MANIFEST_FILENAME);
    if confined_path_exists(root, &manifest_path)? {
        targets.push(RotationTarget {
            rel_path: VAULT_MANIFEST_FILENAME.to_string(),
            aad: VAULT_MANIFEST_AAD.to_string(),
            area: "manifest".to_string(),
        });
    }

    targets.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    Ok(targets)
}

fn write_dual_rotation_journals(
    root: &Path,
    old_key: &[u8; 32],
    new_key: &[u8; 32],
    journal: &KeyRotationJournal,
) -> Result<(), VaultError> {
    let plain = Zeroizing::new(serde_json::to_vec(journal)?);
    let old_blob = encrypt_with_raw_key(old_key, ROTATION_JOURNAL_AAD, &plain)?;
    let new_blob = encrypt_with_raw_key(new_key, ROTATION_JOURNAL_NEXT_AAD, &plain)?;
    atomic_write_file_confined(root, &root.join(ROTATION_JOURNAL_FILENAME), &old_blob)?;
    atomic_write_file_confined(root, &root.join(ROTATION_JOURNAL_NEXT_FILENAME), &new_blob)?;
    Ok(())
}

fn rollback_rotation_from_backup(
    root: &Path,
    old_key: &[u8; 32],
    journal: &KeyRotationJournal,
) -> Result<(), VaultError> {
    enum RotationRollbackOp {
        KeepInPlace,
        RestoreBackup {
            live_abs: PathBuf,
            backup_bytes: Vec<u8>,
        },
        DeleteCreatedLive {
            live_abs: PathBuf,
        },
    }

    // Pass 1 (`P1 #4`): Read, SHA-256 verify, and AEAD-decrypt EVERY backup entry before mutating
    // a single live file on disk. Skip rewriting targets whose live on-disk SHA-256 already equals
    // `entry.old_cipher_sha256` (`P0 #1`).
    let mut planned_ops: Vec<RotationRollbackOp> = Vec::with_capacity(journal.entries.len());
    for entry in &journal.entries {
        let live_abs = root.join(&entry.rel_path);
        if !entry.had_original {
            if confined_path_exists(root, &live_abs)? {
                planned_ops.push(RotationRollbackOp::DeleteCreatedLive { live_abs });
            } else {
                planned_ops.push(RotationRollbackOp::KeepInPlace);
            }
            continue;
        }
        let backup_bytes = read_regular_file_confined(root, &root.join(&entry.backup_rel_path))?;
        let actual_sha = sha256_hex_bytes(&backup_bytes);
        if actual_sha != entry.old_cipher_sha256 {
            return Err(VaultError::TamperDetected {
                artifact: entry.backup_rel_path.clone(),
                reason: "rotation backup SHA-256 mismatch".to_string(),
            });
        }
        let _ = decrypt_with_raw_key(old_key, &entry.aad, &backup_bytes, &entry.rel_path)?;

        let live_already_matches = match read_regular_file_confined(root, &live_abs) {
            Ok(live_bytes) => {
                sha256_hex_bytes(&live_bytes) == entry.old_cipher_sha256
                    && decrypt_with_raw_key(old_key, &entry.aad, &live_bytes, &entry.rel_path)
                        .is_ok()
            }
            Err(_) => false,
        };
        if live_already_matches {
            planned_ops.push(RotationRollbackOp::KeepInPlace);
        } else {
            planned_ops.push(RotationRollbackOp::RestoreBackup {
                live_abs,
                backup_bytes,
            });
        }
    }

    // Pass 2 (`P1 #4`): Apply live writes/deletes only after 100% of Pass 1 verification succeeded.
    for op in planned_ops {
        match op {
            RotationRollbackOp::KeepInPlace => {}
            RotationRollbackOp::RestoreBackup {
                live_abs,
                backup_bytes,
            } => {
                if let Some(parent) = live_abs.parent() {
                    ensure_private_dir_confined(root, parent)?;
                }
                atomic_write_file_confined(root, &live_abs, &backup_bytes)?;
            }
            RotationRollbackOp::DeleteCreatedLive { live_abs } => {
                wipe_single_path(&live_abs)?;
            }
        }
    }
    Ok(())
}

fn finish_forward_rotation_from_staged(
    root: &Path,
    new_key: &[u8; 32],
    journal: &KeyRotationJournal,
) -> Result<(), VaultError> {
    // Pass 1 (`P1 #4`): Read, SHA-256 verify, and AEAD-decrypt EVERY required staged target into
    // memory before mutating any live file on disk.
    let mut planned_writes: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    for entry in &journal.entries {
        let live_abs = root.join(&entry.rel_path);
        let live_ok = match read_regular_file_confined(root, &live_abs) {
            Ok(bytes) => {
                sha256_hex_bytes(&bytes) == entry.new_cipher_sha256
                    && decrypt_with_raw_key(new_key, &entry.aad, &bytes, &entry.rel_path).is_ok()
            }
            Err(_) => false,
        };
        if !live_ok {
            let staged_bytes =
                read_regular_file_confined(root, &root.join(&entry.staged_rel_path))?;
            let actual_sha = sha256_hex_bytes(&staged_bytes);
            if actual_sha != entry.new_cipher_sha256 {
                return Err(VaultError::TamperDetected {
                    artifact: entry.staged_rel_path.clone(),
                    reason: "rotation staged SHA-256 mismatch".to_string(),
                });
            }
            let _ = decrypt_with_raw_key(new_key, &entry.aad, &staged_bytes, &entry.rel_path)?;
            planned_writes.push((live_abs, staged_bytes));
        }
    }

    // Pass 2 (`P1 #4`): Apply verified live writes only after 100% of Pass 1 checks succeeded.
    for (live_abs, staged_bytes) in planned_writes {
        if let Some(parent) = live_abs.parent() {
            ensure_private_dir_confined(root, parent)?;
        }
        atomic_write_file_confined(root, &live_abs, &staged_bytes)?;
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RotationJournalUnlinkOrder {
    /// Forward commit under `new_key`: remove `rotation_journal.enc` (`old_key`) first, then
    /// `rotation_journal_next.enc` (`new_key`) so a crash mid-unlink leaves only the `new_key`
    /// journal that `new_key` can still authenticate idempotently.
    CommitForward,
    /// Rollback under `old_key`: remove `rotation_journal_next.enc` (`new_key`) first, then
    /// `rotation_journal.enc` (`old_key`) so a crash mid-unlink leaves only the `old_key` journal
    /// that `old_key` can still authenticate idempotently.
    RollbackToOld,
}

fn unlink_rotation_journals(
    root: &Path,
    order: RotationJournalUnlinkOrder,
) -> Result<(), VaultError> {
    let names = match order {
        RotationJournalUnlinkOrder::CommitForward => {
            [ROTATION_JOURNAL_FILENAME, ROTATION_JOURNAL_NEXT_FILENAME]
        }
        RotationJournalUnlinkOrder::RollbackToOld => {
            [ROTATION_JOURNAL_NEXT_FILENAME, ROTATION_JOURNAL_FILENAME]
        }
    };
    for fname in names {
        let p = root.join(fname);
        if confined_path_exists(root, &p)? {
            wipe_single_path(&p)?;
        }
    }
    Ok(())
}

fn wipe_rotation_staging_dir(root: &Path, tx_id: &str) -> Result<(), VaultError> {
    let staging_dir = root.join(MIGRATION_STAGING_DIR).join(tx_id);
    if confined_path_exists(root, &staging_dir)? {
        let _ = wipe_tree_recursive(&staging_dir)?;
    }
    let _ = sweep_orphan_staging_entries_locked(root)?;
    Ok(())
}

/// `P0 #1`: Unlink dual rotation journals FIRST before wiping `migration_staging/<tx_id>` so an
/// interruption between journal deletion and directory cleanup never leaves an active journal
/// pointing at wiped backups or staged blobs.
fn cleanup_rotation_artifacts(
    root: &Path,
    tx_id: &str,
    order: RotationJournalUnlinkOrder,
) -> Result<(), VaultError> {
    unlink_rotation_journals(root, order)?;
    wipe_rotation_staging_dir(root, tx_id)
}

/// Sweep orphan transaction staging directories under `migration_staging/` while holding
/// `.migration.lock`.
fn sweep_orphan_staging_entries_locked(root: &Path) -> Result<usize, VaultError> {
    let staging_root = root.join(MIGRATION_STAGING_DIR);
    if !confined_path_exists(root, &staging_root)? {
        return Ok(0);
    }
    let active_tx_abs = staging_root.join(ACTIVE_MIGRATION_TX_FILE);
    let has_active_migration_tx = confined_path_exists(root, &active_tx_abs)?;
    let has_rotation_journal = confined_path_exists(root, &root.join(ROTATION_JOURNAL_FILENAME))?
        || confined_path_exists(root, &root.join(ROTATION_JOURNAL_NEXT_FILENAME))?;

    if !has_active_migration_tx && !has_rotation_journal {
        let (files, dirs) = wipe_tree_recursive(&staging_root)?;
        return Ok(files.saturating_add(dirs));
    }

    let entries = std::fs::read_dir(&staging_root).map_err(|e| VaultError::Io {
        path: staging_root.display().to_string(),
        reason: e.to_string(),
    })?;
    let mut swept = 0usize;
    for entry in entries {
        let entry = entry.map_err(|e| VaultError::Io {
            path: staging_root.display().to_string(),
            reason: e.to_string(),
        })?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str == ACTIVE_MIGRATION_TX_FILE {
            continue;
        }
        let is_rot_dir = name_str.starts_with("rot_");
        let is_orphan =
            (is_rot_dir && !has_rotation_journal) || (!is_rot_dir && !has_active_migration_tx);
        if is_orphan {
            let p = entry.path();
            let meta = std::fs::symlink_metadata(&p).map_err(|e| VaultError::Io {
                path: p.display().to_string(),
                reason: e.to_string(),
            })?;
            if meta.is_dir() {
                let (f, d) = wipe_tree_recursive(&p)?;
                swept = swept.saturating_add(f).saturating_add(d);
            } else {
                wipe_single_path(&p)?;
                swept = swept.saturating_add(1);
            }
        }
    }
    Ok(swept)
}

fn encrypt_with_raw_key(
    key: &[u8; 32],
    aad: &str,
    plaintext: &[u8],
) -> Result<Vec<u8>, VaultError> {
    if key.iter().all(|&b| b == 0) {
        return Err(VaultError::WeakKey);
    }
    let cipher = Aes256Gcm::new(key.into());
    let mut nonce_bytes = [0u8; SWMV_NONCE_LEN];
    rand::rng().fill_bytes(&mut nonce_bytes);
    let nonce = Nonce::from_slice(&nonce_bytes);
    let ciphertext = cipher
        .encrypt(
            nonce,
            Payload {
                msg: plaintext,
                aad: aad.as_bytes(),
            },
        )
        .map_err(|_| VaultError::EncryptionFailed)?;
    let mut out = Vec::with_capacity(SWMV_MAGIC.len() + 1 + SWMV_NONCE_LEN + ciphertext.len());
    out.extend_from_slice(SWMV_MAGIC);
    out.push(SWMV_VERSION);
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

fn decrypt_with_raw_key(
    key: &[u8; 32],
    aad: &str,
    blob: &[u8],
    artifact_label: &str,
) -> Result<Zeroizing<Vec<u8>>, VaultError> {
    if key.iter().all(|&b| b == 0) {
        return Err(VaultError::WeakKey);
    }
    if blob.len() < SWMV_MIN_LEN || &blob[..4] != SWMV_MAGIC {
        return Err(VaultError::TamperDetected {
            artifact: artifact_label.to_string(),
            reason: "invalid SWMV encrypted blob header".to_string(),
        });
    }
    if blob[4] != SWMV_VERSION {
        return Err(VaultError::DowngradeUnsupported {
            artifact: artifact_label.to_string(),
            found_version: u32::from(blob[4]),
            max_supported: u32::from(SWMV_VERSION),
        });
    }
    let nonce = Nonce::from_slice(&blob[5..5 + SWMV_NONCE_LEN]);
    let ciphertext = &blob[5 + SWMV_NONCE_LEN..];
    let cipher = Aes256Gcm::new(key.into());
    let plain = cipher
        .decrypt(
            nonce,
            Payload {
                msg: ciphertext,
                aad: aad.as_bytes(),
            },
        )
        .map_err(|_| VaultError::TamperDetected {
            artifact: artifact_label.to_string(),
            reason: "AES-256-GCM authentication tag verification failed".to_string(),
        })?;
    Ok(Zeroizing::new(plain))
}

fn sha256_hex_bytes(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn compute_inventory_digest(entries: &BTreeMap<String, String>) -> String {
    let mut hasher = Sha256::new();
    for (k, v) in entries {
        hasher.update(k.as_bytes());
        hasher.update(b"=");
        hasher.update(v.as_bytes());
        hasher.update(b"\n");
    }
    hex::encode(hasher.finalize())
}

fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn make_tx_id(now_unix: u64) -> String {
    let mut rnd = [0u8; 6];
    rand::rng().fill_bytes(&mut rnd);
    format!("tx_{now_unix}_{}", hex::encode(rnd))
}

fn path_to_slash_str(path: &Path) -> String {
    path.components()
        .filter_map(|c| c.as_os_str().to_str())
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_archetype_catalog::{
        ArchetypeFamily, CornerRadiusPreset, FontPairGenome, LayoutDensity, PalettePreset,
        SemanticSlotName,
    };
    use crate::health_diagnostics::EncryptedTimelineStore;
    use crate::local_triggers::{LocalTriggerCondition, LocalTriggerRule};
    use crate::markdown_context::{
        CanonicalArchetypeTag, CanonicalColumnSpec, CanonicalColumnType, CanonicalMdDoc,
        CanonicalSchemaFieldKey, ContextMdDoc, EvolutionLogMd, IntentMdDoc,
        SovereignMarkdownWorkspace,
    };
    use crate::peripherals::PeripheralPolicyEngine;
    use crate::pq_identity::PqIdentityMaterial;
    use crate::privacy::PrivacyMode;
    use crate::voice_router::{synthesize_micro_app, TIER2_BUILDER_MODEL_ID};
    use crate::workspace_scm::WorkspaceScm;
    use serde_json::json;

    struct MigrationTempDir(PathBuf);

    impl MigrationTempDir {
        fn new(label: &str) -> Self {
            let mut rnd = [0u8; 8];
            rand::rng().fill_bytes(&mut rnd);
            let path = std::env::temp_dir().join(format!(
                "selfware_migrations_test_{label}_{}_{}",
                std::process::id(),
                hex::encode(rnd)
            ));
            fs::create_dir_all(&path).expect("create temp dir");
            Self(path)
        }
    }

    impl Drop for MigrationTempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn sample_md_workspace() -> SovereignMarkdownWorkspace {
        let canonical = CanonicalMdDoc {
            schema_version: 1,
            archetype: CanonicalArchetypeTag::new(ArchetypeFamily::FinanceLedgerPq, 1)
                .unwrap()
                .to_wire(),
            palette: PalettePreset::SwissFinance,
            font_pair: FontPairGenome::SwissFinance,
            density: LayoutDensity::Compact,
            radius: CornerRadiusPreset::Sharp,
            forbid_network_egress: true,
            semantic_slots: vec![SemanticSlotName::HeroKpi, SemanticSlotName::MainList],
            data_schema: vec![CanonicalColumnSpec::from_key(
                CanonicalSchemaFieldKey::Ulid,
                CanonicalColumnType::Text,
            )],
        };
        SovereignMarkdownWorkspace {
            intent: IntentMdDoc {
                archetype: canonical.archetype.clone(),
                super_loop: "v4.7-sovereign-sculptor".to_string(),
                privacy_mode: "sovereign_device_only".to_string(),
                target_devices: vec!["iphone".to_string()],
                active_goal: "Offline expense tracking".to_string(),
                vision_notes: "Keep everything on device.".to_string(),
                acceptance_criteria: Vec::new(),
            },
            canonical,
            context: ContextMdDoc::default(),
            evolution_log: EvolutionLogMd::default(),
            private_records: Vec::new(),
            demo_seed: Vec::new(),
        }
    }

    #[test]
    fn legacy_unversioned_stores_upgrade_to_v2_and_migrate_is_idempotent() {
        let tmp = MigrationTempDir::new("v1_to_v2");
        let key = EncryptedVault::generate_device_key();
        let vault = EncryptedVault::open_with_zeroizing_key(&tmp.0, key).expect("open vault");

        // 1. Seed legacy unversioned UserPreferences (no schema_version field).
        let legacy_prefs = json!({
            "units": "imperial",
            "currency": "EUR",
            "locale": "de",
            "theme": "light",
            "quiet_hours": "22:00-07:00",
            "thermal_policy": "cool_first",
            "default_coder_target": "tier2_lfm3",
            "revision": 3
        });
        vault
            .write_scoped_encrypted_bytes(
                &Path::new("prefs").join(USER_PREFS_FILENAME),
                USER_PREFS_AAD,
                &serde_json::to_vec(&legacy_prefs).unwrap(),
            )
            .unwrap();

        // 2. Seed legacy bare-array LocalTriggerRule list (no envelope wrapper).
        let legacy_rule = LocalTriggerRule {
            trigger_id: "daily_check".to_string(),
            target_app_id: "symptom_log".to_string(),
            target_action_id: "open_app".to_string(),
            condition: LocalTriggerCondition::TimeCron {
                cron_expr: "0 9 * * *".to_string(),
            },
            required_interface: None,
            cooldown_seconds: 1800,
            max_fires_per_day: 6,
            respect_quiet_hours: true,
            paused: false,
            last_fired_unix: None,
            fires_today: 0,
            fires_day_index: 0,
            label: "Morning check".to_string(),
            created_at_unix: 1_700_000_000,
            clinical_lock_downgraded: false,
        };
        vault
            .write_scoped_encrypted_bytes(
                &Path::new("triggers").join(LOCAL_TRIGGERS_FILENAME),
                LOCAL_TRIGGERS_AAD,
                &serde_json::to_vec(&vec![legacy_rule.clone()]).unwrap(),
            )
            .unwrap();

        // 3. Seed legacy MicroAppDataStore without schema_version.
        let mut bundle =
            synthesize_micro_app("Build a symptom tracker", None, TIER2_BUILDER_MODEL_ID);
        bundle.id = "symptom_log".to_string();
        vault
            .save_bundle(&bundle, PrivacyMode::SovereignDeviceOnly)
            .unwrap();
        let legacy_data = json!({
            "app_id": "symptom_log",
            "records": { "daily": [{ "id": "r1", "note": "headache" }] },
            "kv": { "count": 1 },
            "revision": 2
        });
        vault
            .write_scoped_encrypted_bytes(
                &PathBuf::from("apps").join("symptom_log").join("data.enc"),
                "selfware-mobile:v1:symptom_log:data",
                &serde_json::to_vec(&legacy_data).unwrap(),
            )
            .unwrap();

        // Read-only health inspection should see v1 needing migration.
        let health_before = MigrationEngine::inspect_vault_health(&vault).unwrap();
        assert!(!health_before.manifest_present);
        assert_eq!(health_before.detected_vault_schema, 1);
        assert!(health_before.needs_migration);
        assert!(!health_before.downgrade_blocked);

        // Execute v1 -> v2 migration.
        let report1 = MigrationEngine::migrate_vault(&vault, &MigrationOptions::default()).unwrap();
        assert!(!report1.already_current);
        assert_eq!(report1.previous_vault_schema, 1);
        assert_eq!(report1.current_vault_schema, CURRENT_VAULT_SCHEMA_VERSION);
        assert!(report1
            .migrated_items
            .contains(&format!("prefs/{USER_PREFS_FILENAME}")));
        assert!(report1
            .migrated_items
            .contains(&format!("triggers/{LOCAL_TRIGGERS_FILENAME}")));
        assert!(report1
            .migrated_items
            .contains(&"apps/symptom_log/data.enc".to_string()));
        assert!(report1
            .migrated_items
            .contains(&VAULT_MANIFEST_FILENAME.to_string()));
        let receipt = report1.receipt.expect("receipt present");
        assert_eq!(receipt.status, MigrationStatus::Committed);
        assert_ne!(receipt.checksum_before, receipt.checksum_after);

        // Bug 11 regression: Verify `receipt.checksum_after` equals the exact inventory digest
        // computed directly over the actual ciphertext blobs written to disk (and that
        // `migration_history.last().checksum_after` equals the non-manifest payload digest).
        let mut disk_digests = BTreeMap::new();
        let mut payload_only_digests = BTreeMap::new();
        for rel in &receipt.migrated_artifacts {
            let live_bytes = fs::read(tmp.0.join(rel)).expect("read live migrated artifact");
            let live_sha = sha256_hex_bytes(&live_bytes);
            if rel != VAULT_MANIFEST_FILENAME {
                payload_only_digests.insert(rel.clone(), live_sha.clone());
            }
            disk_digests.insert(rel.clone(), live_sha);
        }
        let disk_inventory_digest = compute_inventory_digest(&disk_digests);
        assert_eq!(receipt.checksum_after, disk_inventory_digest);
        let committed_manifest = MigrationEngine::load_manifest(&vault)
            .unwrap()
            .expect("committed manifest present");
        assert_eq!(
            committed_manifest
                .migration_history
                .last()
                .expect("migration history entry")
                .checksum_after,
            compute_inventory_digest(&payload_only_digests)
        );

        // Verify data preserved and schema_version stamped on disk.
        let loaded_prefs = UserPreferencesStore::load_or_default(&vault).unwrap();
        assert_eq!(loaded_prefs.preferences().currency, "EUR");
        assert_eq!(
            loaded_prefs.preferences().schema_version,
            USER_PREFS_SCHEMA_VERSION
        );

        let loaded_triggers = LocalTriggerStore::load_or_default(&vault).unwrap();
        assert_eq!(loaded_triggers.list().len(), 1);
        assert_eq!(loaded_triggers.list()[0].trigger_id, "daily_check");
        let trig_plain = vault
            .read_scoped_encrypted_bytes(
                &Path::new("triggers").join(LOCAL_TRIGGERS_FILENAME),
                LOCAL_TRIGGERS_AAD,
            )
            .unwrap()
            .unwrap();
        let trig_env: LocalTriggerFileEnvelope = serde_json::from_slice(&trig_plain).unwrap();
        assert_eq!(trig_env.schema_version, LOCAL_TRIGGERS_SCHEMA_VERSION);

        let loaded_data = vault.load_data("symptom_log").unwrap();
        assert_eq!(loaded_data.schema_version, DATA_STORE_SCHEMA_VERSION);
        assert_eq!(loaded_data.records["daily"].len(), 1);

        // Second run must be idempotent no-op.
        let report2 = MigrationEngine::migrate_vault(&vault, &MigrationOptions::default()).unwrap();
        assert!(report2.already_current);
        assert!(report2.migrated_items.is_empty());
        assert!(report2.receipt.is_none());

        let health_after = MigrationEngine::inspect_vault_health(&vault).unwrap();
        assert!(health_after.manifest_present);
        assert_eq!(
            health_after.detected_vault_schema,
            CURRENT_VAULT_SCHEMA_VERSION
        );
        assert!(!health_after.needs_migration);
    }

    #[test]
    fn downgrade_protection_rejects_future_versions_without_mutation() {
        let tmp = MigrationTempDir::new("downgrade");
        let key = EncryptedVault::generate_device_key();
        let vault = EncryptedVault::open_with_zeroizing_key(&tmp.0, key).expect("open vault");

        let mut future_manifest = VaultManifest::current_for_epoch(1, 1_700_000_000);
        future_manifest.vault_schema_version = 99;
        vault
            .write_scoped_encrypted_bytes(
                Path::new(VAULT_MANIFEST_FILENAME),
                VAULT_MANIFEST_AAD,
                &serde_json::to_vec(&future_manifest).unwrap(),
            )
            .unwrap();

        let health = MigrationEngine::inspect_vault_health(&vault).unwrap();
        assert!(health.downgrade_blocked);
        assert_eq!(health.detected_vault_schema, 99);

        let err = MigrationEngine::migrate_vault(&vault, &MigrationOptions::default())
            .expect_err("future manifest version must fail closed");
        assert!(matches!(
            err,
            MigrationError::DowngradeUnsupported {
                found_version: 99,
                max_supported: CURRENT_VAULT_SCHEMA_VERSION,
                ..
            }
        ));

        // Verify manifest bytes on disk were NOT downgraded or overwritten.
        let raw_plain = vault
            .read_scoped_encrypted_bytes(Path::new(VAULT_MANIFEST_FILENAME), VAULT_MANIFEST_AAD)
            .unwrap()
            .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&raw_plain).unwrap();
        assert_eq!(v["vault_schema_version"], 99);
    }

    #[test]
    fn lock_contention_and_crash_recovery_converge_cleanly() {
        let tmp = MigrationTempDir::new("crash_recovery");
        let key = EncryptedVault::generate_device_key();
        let vault = EncryptedVault::open_with_zeroizing_key(&tmp.0, key).expect("open vault");

        // Seed legacy prefs and triggers.
        let legacy_prefs = json!({
            "units": "metric",
            "currency": "USD",
            "locale": "en",
            "theme": "dark",
            "quiet_hours": "off",
            "thermal_policy": "balanced",
            "default_coder_target": "tier2_lfm3",
            "revision": 1
        });
        vault
            .write_scoped_encrypted_bytes(
                &Path::new("prefs").join(USER_PREFS_FILENAME),
                USER_PREFS_AAD,
                &serde_json::to_vec(&legacy_prefs).unwrap(),
            )
            .unwrap();

        // 1. Live advisory `flock` contention test (plus crash-leftover un-flocked sentinel verification).
        {
            let live_lock = MigrationLockGuard::acquire(&tmp.0).expect("acquire live flock");
            let lock_err = MigrationEngine::migrate_vault(&vault, &MigrationOptions::default())
                .expect_err("live advisory flock contention must fail closed");
            assert!(matches!(lock_err, MigrationError::LockContended { .. }));
            drop(live_lock);
        }

        // 2. Crash after Staged -> recover -> migrate succeeds.
        let err_staged = MigrationEngine::migrate_vault_injecting_fault(
            &vault,
            &MigrationOptions::default(),
            MigrationFaultInjection::AfterStaged,
        )
        .expect_err("injected fault after Staged");
        assert!(matches!(err_staged, MigrationError::CorruptStaging { .. }));
        let health_staged = MigrationEngine::inspect_vault_health(&vault).unwrap();
        assert!(health_staged.interrupted_migration_present);

        // 3. Crash mid-Swapping -> recover rolls back cleanly -> converges to v2.
        assert!(MigrationEngine::recover_interrupted_migration(&vault).unwrap());
        let err_swap = MigrationEngine::migrate_vault_injecting_fault(
            &vault,
            &MigrationOptions::default(),
            MigrationFaultInjection::MidSwappingAfterFirstFile,
        )
        .expect_err("injected fault mid-Swapping");
        assert!(matches!(err_swap, MigrationError::CorruptStaging { .. }));

        let recovered_report =
            MigrationEngine::migrate_vault(&vault, &MigrationOptions::default()).unwrap();
        assert!(recovered_report.recovered_interrupted_tx);
        assert_eq!(
            recovered_report.current_vault_schema,
            CURRENT_VAULT_SCHEMA_VERSION
        );
        assert!(
            !MigrationEngine::inspect_vault_health(&vault)
                .unwrap()
                .interrupted_migration_present
        );

        // 4. Test PostSwapBeforeManifest crash recovery on a fresh legacy vault.
        let tmp2 = MigrationTempDir::new("crash_post_swap");
        let v2 =
            EncryptedVault::open_with_zeroizing_key(&tmp2.0, EncryptedVault::generate_device_key())
                .unwrap();
        v2.write_scoped_encrypted_bytes(
            &Path::new("prefs").join(USER_PREFS_FILENAME),
            USER_PREFS_AAD,
            &serde_json::to_vec(&legacy_prefs).unwrap(),
        )
        .unwrap();
        assert!(MigrationEngine::migrate_vault_injecting_fault(
            &v2,
            &MigrationOptions::default(),
            MigrationFaultInjection::PostSwapBeforeManifest,
        )
        .is_err());
        let r_post = MigrationEngine::migrate_vault(&v2, &MigrationOptions::default()).unwrap();
        assert!(r_post.recovered_interrupted_tx);
        assert_eq!(r_post.current_vault_schema, CURRENT_VAULT_SCHEMA_VERSION);
    }

    #[test]
    fn corrupt_prefs_and_triggers_are_quarantined_rather_than_silently_lost() {
        let tmp = MigrationTempDir::new("quarantine");
        let key = EncryptedVault::generate_device_key();
        let vault = EncryptedVault::open_with_zeroizing_key(&tmp.0, key).expect("open vault");

        // Write corrupt ciphertext to prefs and corrupt JSON to triggers.
        let prefs_abs = tmp.0.join("prefs").join(USER_PREFS_FILENAME);
        fs::create_dir_all(prefs_abs.parent().unwrap()).unwrap();
        fs::write(&prefs_abs, b"SWMV\x01corrupt_ciphertext_bytes_1234567890").unwrap();
        vault
            .write_scoped_encrypted_bytes(
                &Path::new("triggers").join(LOCAL_TRIGGERS_FILENAME),
                LOCAL_TRIGGERS_AAD,
                br#"{"not": "valid triggers"}"#,
            )
            .unwrap();

        let health = MigrationEngine::inspect_vault_health(&vault).unwrap();
        assert_eq!(health.unreadable_stores.len(), 2);

        // Without opt-in quarantine, migrate_vault refuses to silently overwrite/drop.
        assert!(MigrationEngine::migrate_vault(&vault, &MigrationOptions::default()).is_err());
        assert!(prefs_abs.exists());

        // With quarantine_unreadable_stores = true, both are quarantined and reported.
        let report = MigrationEngine::migrate_vault(
            &vault,
            &MigrationOptions {
                quarantine_unreadable_stores: true,
            },
        )
        .unwrap();
        assert_eq!(report.quarantined_files.len(), 2);
        assert!(!prefs_abs.exists());
        for q in &report.quarantined_files {
            assert!(tmp.0.join(&q.quarantine_rel_path).exists());
        }
        let health_after = MigrationEngine::inspect_vault_health(&vault).unwrap();
        assert_eq!(health_after.quarantined_files.len(), 2);
        assert!(health_after.unreadable_stores.is_empty());
    }

    #[test]
    fn rotate_vault_key_reencrypts_all_areas_skips_exports_and_recovers_from_crash() {
        let tmp = MigrationTempDir::new("key_rotation");
        let old_key = EncryptedVault::generate_device_key();
        let mut vault =
            EncryptedVault::open_with_zeroizing_key(&tmp.0, old_key.clone()).expect("open vault");

        // Populate every encrypted area + exports/.
        let mut bundle =
            synthesize_micro_app("Build a symptom tracker", None, TIER2_BUILDER_MODEL_ID);
        bundle.id = "rot_app".to_string();
        vault
            .put_or_upgrade_bundle(bundle.clone(), PrivacyMode::SovereignDeviceOnly)
            .unwrap();
        let _ = vault
            .append_record(
                "rot_app",
                "logs",
                json!({ "id": "r1", "medication": "Water", "severity": 4 }),
            )
            .unwrap();
        let _ = vault
            .put_or_upgrade_bundle(bundle.clone(), PrivacyMode::SovereignDeviceOnly)
            .unwrap();

        let mut prefs = UserPreferencesStore::new();
        prefs.set(&vault, "currency", "CZK").unwrap();

        let mut triggers = LocalTriggerStore::new();
        let rot_rule = LocalTriggerRule {
            trigger_id: "morning_rot".to_string(),
            target_app_id: "rot_app".to_string(),
            target_action_id: "open_app".to_string(),
            condition: LocalTriggerCondition::TimeCron {
                cron_expr: "0 8 * * *".to_string(),
            },
            required_interface: None,
            cooldown_seconds: 1800,
            max_fires_per_day: 12,
            respect_quiet_hours: true,
            paused: false,
            last_fired_unix: None,
            fires_today: 0,
            fires_day_index: 0,
            label: "Morning".to_string(),
            created_at_unix: 1_700_000_000,
            clinical_lock_downgraded: false,
        };
        triggers
            .create_rule(
                &vault,
                &PeripheralPolicyEngine::default(),
                rot_rule,
                1_700_000_000,
            )
            .unwrap();

        let _ = PqIdentityMaterial::load_or_create_in_vault(&vault).unwrap();

        let scm = WorkspaceScm::new(&vault);
        let ws = scm.create_workspace("ws_rot", Some("Rotation WS")).unwrap();
        scm.write_file(&ws.workspace_id, "notes.txt", b"secret workspace note")
            .unwrap();
        scm.commit(&ws.workspace_id, "init").unwrap();

        let md_ws = sample_md_workspace();
        md_ws.save_to_vault(&vault, "scope_rot").unwrap();

        vault
            .save_assistant_thread_json("thread_rot", &json!({ "turn": 1, "msg": "hi" }))
            .unwrap();

        MigrationEngine::migrate_vault(&vault, &MigrationOptions::default()).unwrap();

        // Untouched plaintext/backup file inside exports/.
        fs::create_dir_all(tmp.0.join("exports")).unwrap();
        let export_sentinel = tmp.0.join("exports").join("keep_me.swbk1.json");
        fs::write(&export_sentinel, b"{\"untouched\":true}").unwrap();

        // Simulate crash AfterStaged first, verify clean rollback, then crash mid-Swapping.
        let staged_key = EncryptedVault::generate_device_key();
        assert!(vault
            .rotate_vault_key_injecting_fault(
                staged_key.clone(),
                KeyRotationFaultInjection::AfterStaged,
            )
            .is_err());
        assert!(vault.recover_interrupted_key_rotation().unwrap());

        let mid_key = EncryptedVault::generate_device_key();
        let crash_err = vault
            .rotate_vault_key_injecting_fault(
                mid_key.clone(),
                KeyRotationFaultInjection::MidSwappingAfterFirstFile,
            )
            .expect_err("simulated mid-swap crash");
        assert!(matches!(crash_err, VaultError::Io { .. }));
        assert!(vault.recover_interrupted_key_rotation().unwrap());

        // Simulate crash MidSwapping and recover FORWARD using pending slot `candidate_new_key`.
        let forward_key = EncryptedVault::generate_device_key();
        assert!(vault
            .rotate_vault_key_injecting_fault(
                forward_key.clone(),
                KeyRotationFaultInjection::MidSwappingAfterFirstFile,
            )
            .is_err());
        assert!(vault
            .recover_vault_key_rotation(Some(forward_key.clone()))
            .unwrap());
        assert_eq!(
            MigrationEngine::load_manifest(&vault)
                .unwrap()
                .unwrap()
                .key_epoch,
            2
        );
        // Rotate back to `old_key` to continue remaining checks cleanly.
        let back_receipt = vault.rotate_vault_key(old_key.clone()).unwrap();
        assert_eq!(back_receipt.new_key_epoch, 3);

        // Old key must still read everything cleanly after rollback recovery!
        assert_eq!(vault.load_data("rot_app").unwrap().records["logs"].len(), 1);
        assert_eq!(
            UserPreferencesStore::load_or_default(&vault)
                .unwrap()
                .preferences()
                .currency,
            "CZK"
        );

        // Now perform full live key rotation to `new_key`.
        let new_key = EncryptedVault::generate_device_key();
        let receipt = vault.rotate_vault_key(new_key.clone()).unwrap();
        assert!(receipt.rotated);
        assert_eq!(receipt.previous_key_epoch, 3);
        assert_eq!(receipt.new_key_epoch, 4);
        assert!(receipt.old_key_zeroized);
        assert_eq!(receipt.cloud_egress_bytes, 0);
        for area in [
            "apps",
            "workspaces",
            "prefs",
            "triggers",
            "identity",
            "md_workspaces",
            "assistant",
            "manifest",
        ] {
            assert!(
                receipt.area_counts.get(area).copied().unwrap_or(0) >= 1,
                "expected rotated files in area {area}"
            );
        }

        // Old key must fail closed on rotated files.
        let stale_vault =
            EncryptedVault::open_with_zeroizing_key(&tmp.0, old_key).expect("open with old key");
        assert!(matches!(
            stale_vault.load_bundle("rot_app"),
            Err(VaultError::TamperDetected { .. })
        ));
        assert!(matches!(
            UserPreferencesStore::load_or_default(&stale_vault),
            Err(UserPrefsError::Vault(VaultError::TamperDetected { .. }))
        ));

        // New key reads all rotated artifacts + updated manifest key_epoch, and exports/ is untouched.
        assert_eq!(vault.load_data("rot_app").unwrap().records["logs"].len(), 1);
        assert_eq!(
            SovereignMarkdownWorkspace::load_from_vault(&vault, "scope_rot")
                .unwrap()
                .unwrap()
                .intent
                .active_goal,
            "Offline expense tracking"
        );
        let loaded_thread: serde_json::Value = vault
            .load_assistant_thread_json("thread_rot")
            .unwrap()
            .unwrap();
        assert_eq!(loaded_thread["msg"], "hi");
        let manifest = MigrationEngine::load_manifest(&vault).unwrap().unwrap();
        assert_eq!(manifest.key_epoch, 4);
        assert_eq!(
            fs::read_to_string(&export_sentinel).unwrap(),
            "{\"untouched\":true}"
        );

        // Health timeline records also preserve schema_version across migration.
        let _ = EncryptedTimelineStore::append_record(
            &vault,
            PrivacyMode::SovereignDeviceOnly,
            "CALIBRATION[v1]|demo",
            "prompt",
            "response",
            false,
            &[],
        )
        .unwrap();
        let recs = EncryptedTimelineStore::list_records(&vault).unwrap();
        assert_eq!(
            recs[0].schema_version,
            HEALTH_TIMELINE_RECORD_SCHEMA_VERSION
        );
    }

    #[test]
    fn future_prefs_and_triggers_versions_fail_closed_without_quarantine_or_mutation() {
        let quarantine_opts = MigrationOptions {
            quarantine_unreadable_stores: true,
        };

        // 1. Future prefs schema_version = 99 must fail closed with DowngradeUnsupported even when quarantine=true.
        {
            let tmp = MigrationTempDir::new("future_prefs");
            let key = EncryptedVault::generate_device_key();
            let vault = EncryptedVault::open_with_zeroizing_key(&tmp.0, key).expect("open vault");

            let prefs_rel = Path::new("prefs").join(USER_PREFS_FILENAME);
            let mut future_prefs = serde_json::to_value(UserPreferences::default()).unwrap();
            future_prefs["schema_version"] = json!(99);
            vault
                .write_scoped_encrypted_bytes(
                    &prefs_rel,
                    USER_PREFS_AAD,
                    &serde_json::to_vec(&future_prefs).unwrap(),
                )
                .unwrap();
            let before_bytes = fs::read(tmp.0.join(&prefs_rel)).unwrap();

            let health = MigrationEngine::inspect_vault_health(&vault).unwrap();
            assert!(health.downgrade_blocked);

            let err = MigrationEngine::migrate_vault(&vault, &quarantine_opts)
                .expect_err("future prefs version must fail closed");
            assert!(matches!(
                err,
                MigrationError::DowngradeUnsupported {
                    found_version: 99,
                    ..
                }
            ));
            assert_eq!(fs::read(tmp.0.join(&prefs_rel)).unwrap(), before_bytes);
            assert!(!tmp.0.join(QUARANTINE_DIR).exists());
        }

        // 2. Future triggers schema_version = 99 must fail closed with DowngradeUnsupported even when quarantine=true.
        {
            let tmp = MigrationTempDir::new("future_triggers_json");
            let key = EncryptedVault::generate_device_key();
            let vault = EncryptedVault::open_with_zeroizing_key(&tmp.0, key).expect("open vault");

            let triggers_rel = Path::new("triggers").join(LOCAL_TRIGGERS_FILENAME);
            let future_triggers = json!({
                "schema_version": 99,
                "rules": []
            });
            vault
                .write_scoped_encrypted_bytes(
                    &triggers_rel,
                    LOCAL_TRIGGERS_AAD,
                    &serde_json::to_vec(&future_triggers).unwrap(),
                )
                .unwrap();
            let before_bytes = fs::read(tmp.0.join(&triggers_rel)).unwrap();

            let health = MigrationEngine::inspect_vault_health(&vault).unwrap();
            assert!(health.downgrade_blocked);

            let err = MigrationEngine::migrate_vault(&vault, &quarantine_opts)
                .expect_err("future triggers JSON version must fail closed");
            assert!(matches!(
                err,
                MigrationError::DowngradeUnsupported {
                    found_version: 99,
                    ..
                }
            ));
            assert_eq!(fs::read(tmp.0.join(&triggers_rel)).unwrap(), before_bytes);
            assert!(!tmp.0.join(QUARANTINE_DIR).exists());
        }

        // 3. Future triggers binary envelope blob[4] = 2 must fail closed without quarantine.
        {
            let tmp = MigrationTempDir::new("future_triggers_bin");
            let key = EncryptedVault::generate_device_key();
            let vault = EncryptedVault::open_with_zeroizing_key(&tmp.0, key).expect("open vault");

            let triggers_rel = Path::new("triggers").join(LOCAL_TRIGGERS_FILENAME);
            vault
                .write_scoped_encrypted_bytes(
                    &triggers_rel,
                    LOCAL_TRIGGERS_AAD,
                    &serde_json::to_vec(&json!({ "schema_version": 1, "rules": [] })).unwrap(),
                )
                .unwrap();
            let triggers_abs = tmp.0.join(&triggers_rel);
            let mut raw = fs::read(&triggers_abs).unwrap();
            raw[4] = 2;
            fs::write(&triggers_abs, &raw).unwrap();

            let err = MigrationEngine::migrate_vault(&vault, &quarantine_opts)
                .expect_err("future triggers SWMV header must fail closed");
            assert!(matches!(
                err,
                MigrationError::DowngradeUnsupported {
                    found_version: 2,
                    ..
                }
            ));
            assert_eq!(fs::read(&triggers_abs).unwrap(), raw);
            assert!(!tmp.0.join(QUARANTINE_DIR).exists());
        }
    }

    #[test]
    fn corrupt_prefs_with_future_triggers_aborts_before_quarantine() {
        for use_binary_v2 in [false, true] {
            let tmp = MigrationTempDir::new("corrupt_prefs_future_triggers");
            let key = EncryptedVault::generate_device_key();
            let vault = EncryptedVault::open_with_zeroizing_key(&tmp.0, key).expect("open vault");

            // Corrupt prefs ciphertext.
            let prefs_abs = tmp.0.join("prefs").join(USER_PREFS_FILENAME);
            fs::create_dir_all(prefs_abs.parent().unwrap()).unwrap();
            let corrupt_prefs = b"SWMV\x01corrupt_prefs_payload_1234567890".to_vec();
            fs::write(&prefs_abs, &corrupt_prefs).unwrap();

            // Future triggers (either JSON schema_version=99 or SWMV blob[4]=2).
            let triggers_rel = Path::new("triggers").join(LOCAL_TRIGGERS_FILENAME);
            let triggers_abs = tmp.0.join(&triggers_rel);
            vault
                .write_scoped_encrypted_bytes(
                    &triggers_rel,
                    LOCAL_TRIGGERS_AAD,
                    &serde_json::to_vec(&json!({
                        "schema_version": if use_binary_v2 { 1 } else { 99 },
                        "rules": []
                    }))
                    .unwrap(),
                )
                .unwrap();
            if use_binary_v2 {
                let mut raw = fs::read(&triggers_abs).unwrap();
                raw[4] = 2;
                fs::write(&triggers_abs, &raw).unwrap();
            }

            let err = MigrationEngine::migrate_vault(
                &vault,
                &MigrationOptions {
                    quarantine_unreadable_stores: true,
                },
            )
            .expect_err("future triggers must abort before any quarantine");
            let expected_ver = if use_binary_v2 { 2 } else { 99 };
            assert!(matches!(
                err,
                MigrationError::DowngradeUnsupported { found_version, .. } if found_version == expected_ver
            ));
            assert!(prefs_abs.exists());
            assert_eq!(fs::read(&prefs_abs).unwrap(), corrupt_prefs);
            assert!(triggers_abs.exists());
            assert!(!tmp.0.join(QUARANTINE_DIR).exists());
        }
    }

    #[test]
    fn health_timeline_md_workspace_and_assistant_thread_downgrade_blocked() {
        let quarantine_opts = MigrationOptions {
            quarantine_unreadable_stores: true,
        };

        // 1. HealthTimelineRecord schema_version = 99 (including legacy unversioned + v99 mix).
        {
            let tmp = MigrationTempDir::new("health_record_v99");
            let key = EncryptedVault::generate_device_key();
            let vault = EncryptedVault::open_with_zeroizing_key(&tmp.0, key).expect("open vault");

            let rec = EncryptedTimelineStore::append_record(
                &vault,
                PrivacyMode::SovereignDeviceOnly,
                "CALIBRATION[v1]|demo",
                "prompt",
                "response",
                false,
                &[],
            )
            .unwrap();
            let mut store = vault.load_data(HEALTH_APP_ID).unwrap();
            let mut future_val = serde_json::to_value(&rec).unwrap();
            future_val["schema_version"] = json!(99);
            let mut legacy_val = serde_json::to_value(&rec).unwrap();
            if let Some(obj) = legacy_val.as_object_mut() {
                obj.remove("schema_version");
            }
            store.records.insert(
                HEALTH_TIMELINE_COLLECTION.to_string(),
                vec![legacy_val, future_val],
            );
            vault.save_data(HEALTH_APP_ID, &store).unwrap();

            let health = MigrationEngine::inspect_vault_health(&vault).unwrap();
            assert!(health.downgrade_blocked);
            assert!(health.downgrade_detail.is_some());

            let err = MigrationEngine::migrate_vault(&vault, &quarantine_opts)
                .expect_err("future HealthTimelineRecord must fail closed");
            assert!(matches!(
                err,
                MigrationError::DowngradeUnsupported {
                    found_version: 99,
                    ..
                }
            ));
        }

        // 2. md_workspaces/<scope_id>/workspace.enc schema_version = 99.
        {
            let tmp = MigrationTempDir::new("md_ws_v99");
            let key = EncryptedVault::generate_device_key();
            let vault = EncryptedVault::open_with_zeroizing_key(&tmp.0, key).expect("open vault");

            let md_ws = sample_md_workspace();
            md_ws.save_to_vault(&vault, "future_scope").unwrap();
            let rel = PathBuf::from(MD_WORKSPACES_DIR)
                .join("future_scope")
                .join("workspace.enc");
            let plain = vault
                .read_scoped_encrypted_bytes(&rel, &md_workspace_aad("future_scope"))
                .unwrap()
                .unwrap();
            let mut val: serde_json::Value = serde_json::from_slice(&plain).unwrap();
            val["schema_version"] = json!(99);
            vault
                .write_scoped_encrypted_bytes(
                    &rel,
                    &md_workspace_aad("future_scope"),
                    &serde_json::to_vec(&val).unwrap(),
                )
                .unwrap();

            let health = MigrationEngine::inspect_vault_health(&vault).unwrap();
            assert!(health.downgrade_blocked);
            assert!(health.downgrade_detail.is_some());

            let err = MigrationEngine::migrate_vault(&vault, &quarantine_opts)
                .expect_err("future md_workspace must fail closed");
            assert!(matches!(
                err,
                MigrationError::DowngradeUnsupported {
                    found_version: 99,
                    ..
                }
            ));
        }

        // 3. assistant/threads/<thread_id>.enc schema_version = 99.
        {
            let tmp = MigrationTempDir::new("assistant_thread_v99");
            let key = EncryptedVault::generate_device_key();
            let vault = EncryptedVault::open_with_zeroizing_key(&tmp.0, key).expect("open vault");

            vault
                .save_assistant_thread_json(
                    "future_thread",
                    &json!({ "schema_version": 99, "turns": [] }),
                )
                .unwrap();

            let health = MigrationEngine::inspect_vault_health(&vault).unwrap();
            assert!(health.downgrade_blocked);

            let err = MigrationEngine::migrate_vault(&vault, &quarantine_opts)
                .expect_err("future assistant thread must fail closed");
            assert!(matches!(
                err,
                MigrationError::DowngradeUnsupported {
                    found_version: 99,
                    ..
                }
            ));
        }
    }

    #[test]
    fn quarantined_metadata_survives_rotate_vault_key_and_symlink_meta_fails_closed() {
        let tmp = MigrationTempDir::new("quarantine_rotate_symlink");
        let old_key = EncryptedVault::generate_device_key();
        let mut vault =
            EncryptedVault::open_with_zeroizing_key(&tmp.0, old_key.clone()).expect("open vault");

        // Seed corrupt prefs and quarantine it.
        let prefs_abs = tmp.0.join("prefs").join(USER_PREFS_FILENAME);
        fs::create_dir_all(prefs_abs.parent().unwrap()).unwrap();
        fs::write(&prefs_abs, b"SWMV\x01corrupt_prefs_bytes_abcdef").unwrap();

        let report = MigrationEngine::migrate_vault(
            &vault,
            &MigrationOptions {
                quarantine_unreadable_stores: true,
            },
        )
        .unwrap();
        assert_eq!(report.quarantined_files.len(), 1);
        let q_rel = report.quarantined_files[0].quarantine_rel_path.clone();

        // Rotate key and verify quarantined_files remain readable and counted in receipt.
        let new_key = EncryptedVault::generate_device_key();
        let rot_receipt = vault.rotate_vault_key(new_key).unwrap();
        assert_eq!(
            rot_receipt.area_counts.get(QUARANTINE_DIR).copied(),
            Some(1)
        );

        let health_after = MigrationEngine::inspect_vault_health(&vault).unwrap();
        assert_eq!(health_after.quarantined_files.len(), 1);
        assert_eq!(health_after.quarantined_files[0].quarantine_rel_path, q_rel);
        assert_eq!(
            fs::read(tmp.0.join(&q_rel)).unwrap(),
            b"SWMV\x01corrupt_prefs_bytes_abcdef"
        );

        // Old key must no longer decrypt quarantine/*.meta.enc.
        let stale_vault =
            EncryptedVault::open_with_zeroizing_key(&tmp.0, old_key).expect("open stale vault");
        let meta_rel_str = q_rel.replace(".corrupt", ".meta.enc");
        assert!(matches!(
            stale_vault.read_scoped_encrypted_bytes(Path::new(&meta_rel_str), QUARANTINE_META_AAD),
            Err(VaultError::TamperDetected { .. })
        ));
        let (stale_q, stale_unreadable) =
            load_quarantined_metadata_for_health(&stale_vault).unwrap();
        assert!(stale_q.is_empty());
        assert_eq!(stale_unreadable, vec![meta_rel_str]);

        // Symlinked quarantine/evil.meta.enc must fail closed with VaultError::Io (never swallowed).
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let outside_tmp = MigrationTempDir::new("quarantine_symlink_outside");
            let outside_file = outside_tmp.0.join("secret.txt");
            fs::write(&outside_file, b"outside secret").unwrap();
            let evil_meta = tmp.0.join(QUARANTINE_DIR).join("evil.meta.enc");
            symlink(&outside_file, &evil_meta).unwrap();

            let err = MigrationEngine::inspect_vault_health(&vault)
                .expect_err("symlinked quarantine/*.meta.enc must fail closed");
            assert!(matches!(err, MigrationError::Vault(VaultError::Io { .. })));
        }
    }

    #[test]
    fn migrate_vault_fails_closed_when_interrupted_rotation_journal_exists() {
        let tmp = MigrationTempDir::new("rotation_journal_blocks_migrate");
        let key = EncryptedVault::generate_device_key();
        let mut vault = EncryptedVault::open_with_zeroizing_key(&tmp.0, key).expect("open vault");

        let mut prefs = UserPreferencesStore::new();
        prefs.set(&vault, "currency", "EUR").unwrap();
        MigrationEngine::migrate_vault(&vault, &MigrationOptions::default()).unwrap();

        let next_key = EncryptedVault::generate_device_key();
        assert!(vault
            .rotate_vault_key_injecting_fault(
                next_key,
                KeyRotationFaultInjection::MidSwappingAfterFirstFile,
            )
            .is_err());

        // migrate_vault must fail closed rather than quarantining K_new-encrypted stores under K_old.
        let err = MigrationEngine::migrate_vault(
            &vault,
            &MigrationOptions {
                quarantine_unreadable_stores: true,
            },
        )
        .expect_err("interrupted rotation journal must block migrate_vault");
        assert!(matches!(err, MigrationError::CorruptStaging { .. }));
        assert!(!tmp.0.join(QUARANTINE_DIR).exists());

        // Once rotation recovery completes, migrate_vault succeeds cleanly.
        assert!(vault.recover_interrupted_key_rotation().unwrap());
        let report = MigrationEngine::migrate_vault(
            &vault,
            &MigrationOptions {
                quarantine_unreadable_stores: true,
            },
        )
        .unwrap();
        assert!(report.already_current);
        assert!(report.quarantined_files.is_empty());
        assert_eq!(
            UserPreferencesStore::load_or_default(&vault)
                .unwrap()
                .preferences()
                .currency,
            "EUR"
        );
    }

    #[test]
    fn inspect_vault_health_and_migrate_vault_handle_all_downgrade_paths() {
        let quarantine_opts = MigrationOptions {
            quarantine_unreadable_stores: true,
        };

        // Helper closure-style assertion: inspect_vault_health returns Ok(downgrade_blocked=true),
        // while migrate_vault(..., quarantine=true) fails closed with DowngradeUnsupported and zero mutations.
        let assert_downgrade_blocked = |vault: &EncryptedVault,
                                        root: &Path,
                                        target_abs: &Path,
                                        expected_ver: u32,
                                        label: &str| {
            let before_bytes = fs::read(target_abs).expect("read target before checks");

            let health = MigrationEngine::inspect_vault_health(vault).unwrap_or_else(|e| {
                panic!("{label}: inspect_vault_health must return Ok, got {e:?}")
            });
            assert!(
                health.downgrade_blocked,
                "{label}: expected downgrade_blocked == true"
            );
            assert!(
                health.downgrade_detail.is_some(),
                "{label}: expected downgrade_detail.is_some()"
            );

            let err = MigrationEngine::migrate_vault(vault, &quarantine_opts)
                .expect_err(&format!("{label}: migrate_vault must fail closed"));
            assert!(
                matches!(
                    err,
                    MigrationError::DowngradeUnsupported { found_version, .. }
                        if found_version == expected_ver
                ),
                "{label}: unexpected migrate_vault error: {err:?}"
            );
            assert_eq!(
                fs::read(target_abs).unwrap(),
                before_bytes,
                "{label}: target bytes must remain intact"
            );
            assert!(
                !root.join(QUARANTINE_DIR).exists(),
                "{label}: quarantine/ must not be created"
            );
        };

        // 1. workspaces/index.enc (schema_version: 99)
        {
            let tmp = MigrationTempDir::new("ws_index_v99");
            let key = EncryptedVault::generate_device_key();
            let vault = EncryptedVault::open_with_zeroizing_key(&tmp.0, key).expect("open vault");
            let scm = WorkspaceScm::new(&vault);
            let _ws = scm.create_workspace("ws_idx", Some("WS Index")).unwrap();

            let rel = Path::new("workspaces").join("index.enc");
            let plain = vault
                .read_scoped_encrypted_bytes(&rel, WS_REGISTRY_AAD)
                .unwrap()
                .unwrap();
            let mut val: serde_json::Value = serde_json::from_slice(&plain).unwrap();
            val["schema_version"] = json!(99);
            vault
                .write_scoped_encrypted_bytes(
                    &rel,
                    WS_REGISTRY_AAD,
                    &serde_json::to_vec(&val).unwrap(),
                )
                .unwrap();

            assert_downgrade_blocked(
                &vault,
                &tmp.0,
                &tmp.0.join(&rel),
                99,
                "workspaces/index.enc (schema_version=99)",
            );
        }

        // 2. workspaces/<ws_id>/meta.enc (schema_version: 99)
        {
            let tmp = MigrationTempDir::new("ws_meta_v99");
            let key = EncryptedVault::generate_device_key();
            let vault = EncryptedVault::open_with_zeroizing_key(&tmp.0, key).expect("open vault");
            let scm = WorkspaceScm::new(&vault);
            let ws = scm.create_workspace("ws_meta", Some("WS Meta")).unwrap();

            let rel = Path::new("workspaces")
                .join(&ws.workspace_id)
                .join("meta.enc");
            let aad = format!("selfware-mobile:v1:ws:{}:meta", ws.workspace_id);
            let plain = vault
                .read_scoped_encrypted_bytes(&rel, &aad)
                .unwrap()
                .unwrap();
            let mut val: serde_json::Value = serde_json::from_slice(&plain).unwrap();
            val["schema_version"] = json!(99);
            vault
                .write_scoped_encrypted_bytes(&rel, &aad, &serde_json::to_vec(&val).unwrap())
                .unwrap();

            assert_downgrade_blocked(
                &vault,
                &tmp.0,
                &tmp.0.join(&rel),
                99,
                "workspaces/<ws_id>/meta.enc (schema_version=99)",
            );
        }

        // 3. workspaces/<ws_id>/commits/*.enc (schema_version: 99)
        {
            let tmp = MigrationTempDir::new("ws_commit_v99");
            let key = EncryptedVault::generate_device_key();
            let vault = EncryptedVault::open_with_zeroizing_key(&tmp.0, key).expect("open vault");
            let scm = WorkspaceScm::new(&vault);
            let ws = scm
                .create_workspace("ws_commit", Some("WS Commit"))
                .unwrap();
            scm.write_file(&ws.workspace_id, "notes.txt", b"hello workspace")
                .unwrap();
            let commit = scm.commit(&ws.workspace_id, "initial commit").unwrap();

            let rel = Path::new("workspaces")
                .join(&ws.workspace_id)
                .join("commits")
                .join(format!("{}.enc", commit.commit_id));
            let aad = format!(
                "selfware-mobile:v1:ws:{}:commit:{}",
                ws.workspace_id, commit.commit_id
            );
            let plain = vault
                .read_scoped_encrypted_bytes(&rel, &aad)
                .unwrap()
                .unwrap();
            let mut val: serde_json::Value = serde_json::from_slice(&plain).unwrap();
            val["schema_version"] = json!(99);
            vault
                .write_scoped_encrypted_bytes(&rel, &aad, &serde_json::to_vec(&val).unwrap())
                .unwrap();

            assert_downgrade_blocked(
                &vault,
                &tmp.0,
                &tmp.0.join(&rel),
                99,
                "workspaces/<ws_id>/commits/*.enc (schema_version=99)",
            );
        }

        // 4. workspaces/<ws_id>/blobs/*.enc (blob[4] = 2)
        {
            let tmp = MigrationTempDir::new("ws_blob_v2");
            let key = EncryptedVault::generate_device_key();
            let vault = EncryptedVault::open_with_zeroizing_key(&tmp.0, key).expect("open vault");
            let scm = WorkspaceScm::new(&vault);
            let ws = scm.create_workspace("ws_blob", Some("WS Blob")).unwrap();
            scm.write_file(&ws.workspace_id, "notes.txt", b"blob payload")
                .unwrap();
            scm.commit(&ws.workspace_id, "blob commit").unwrap();

            let blobs_dir = tmp
                .0
                .join("workspaces")
                .join(&ws.workspace_id)
                .join("blobs");
            let blob_path = fs::read_dir(&blobs_dir)
                .unwrap()
                .map(|e| e.unwrap().path())
                .find(|p| p.extension().and_then(|s| s.to_str()) == Some("enc"))
                .expect("at least one workspace blob");
            let mut raw = fs::read(&blob_path).unwrap();
            raw[4] = 2;
            fs::write(&blob_path, &raw).unwrap();

            assert_downgrade_blocked(
                &vault,
                &tmp.0,
                &blob_path,
                2,
                "workspaces/<ws_id>/blobs/*.enc (blob[4]=2)",
            );
        }

        // 5. identity/pq_root_v2.enc (blob[4] = 2)
        {
            let tmp = MigrationTempDir::new("pq_root_v2");
            let key = EncryptedVault::generate_device_key();
            let vault = EncryptedVault::open_with_zeroizing_key(&tmp.0, key).expect("open vault");
            let _ = PqIdentityMaterial::load_or_create_in_vault(&vault).unwrap();

            let pq_abs = tmp.0.join("identity").join("pq_root_v2.enc");
            let mut raw = fs::read(&pq_abs).unwrap();
            raw[4] = 2;
            fs::write(&pq_abs, &raw).unwrap();

            assert_downgrade_blocked(
                &vault,
                &tmp.0,
                &pq_abs,
                2,
                "identity/pq_root_v2.enc (blob[4]=2)",
            );
        }

        // 6. apps/<id>/snapshots/v1.enc (blob[4] = 2)
        {
            let tmp = MigrationTempDir::new("app_snap_v1_bin2");
            let key = EncryptedVault::generate_device_key();
            let vault = EncryptedVault::open_with_zeroizing_key(&tmp.0, key).expect("open vault");

            let mut bundle =
                synthesize_micro_app("Build a symptom tracker", None, TIER2_BUILDER_MODEL_ID);
            bundle.id = "snap_bin_app".to_string();
            vault
                .put_or_upgrade_bundle(bundle.clone(), PrivacyMode::SovereignDeviceOnly)
                .unwrap();
            vault
                .put_or_upgrade_bundle(bundle, PrivacyMode::SovereignDeviceOnly)
                .unwrap();

            let snap_abs = tmp
                .0
                .join("apps")
                .join("snap_bin_app")
                .join("snapshots")
                .join("v1.enc");
            let mut raw = fs::read(&snap_abs).unwrap();
            raw[4] = 2;
            fs::write(&snap_abs, &raw).unwrap();

            assert_downgrade_blocked(
                &vault,
                &tmp.0,
                &snap_abs,
                2,
                "apps/<id>/snapshots/v1.enc (blob[4]=2)",
            );
        }

        // 7. apps/medgemma_health_timeline/snapshots/v1.data.enc (HealthTimelineRecord schema_version = 99)
        {
            let tmp = MigrationTempDir::new("health_snap_data_v99");
            let key = EncryptedVault::generate_device_key();
            let vault = EncryptedVault::open_with_zeroizing_key(&tmp.0, key).expect("open vault");

            let rec = EncryptedTimelineStore::append_record(
                &vault,
                PrivacyMode::SovereignDeviceOnly,
                "CALIBRATION[v1]|demo",
                "prompt",
                "response",
                false,
                &[],
            )
            .unwrap();
            let mut store = vault.load_data(HEALTH_APP_ID).unwrap();
            let mut future_val = serde_json::to_value(&rec).unwrap();
            future_val["schema_version"] = json!(99);
            store
                .records
                .insert(HEALTH_TIMELINE_COLLECTION.to_string(), vec![future_val]);

            let snap_rel = PathBuf::from("apps")
                .join(HEALTH_APP_ID)
                .join("snapshots")
                .join("v1.data.enc");
            let aad = format!("selfware-mobile:v1:{HEALTH_APP_ID}:data_snapshot");
            vault
                .write_scoped_encrypted_bytes(&snap_rel, &aad, &serde_json::to_vec(&store).unwrap())
                .unwrap();

            assert_downgrade_blocked(
                &vault,
                &tmp.0,
                &tmp.0.join(&snap_rel),
                99,
                "apps/medgemma_health_timeline/snapshots/v1.data.enc (record schema_version=99)",
            );
        }
    }

    #[test]
    fn mobile_5_and_6_stale_sigkill_migration_lock_recovers_and_concurrent_stale_epoch_refuses() {
        let tmp = MigrationTempDir::new("mobile_5_sigkill_flock_recovery");
        let old_key = EncryptedVault::generate_device_key();
        let mut vault =
            EncryptedVault::open_with_zeroizing_key(&tmp.0, old_key.clone()).expect("open vault");
        let stale_writer =
            EncryptedVault::open_with_zeroizing_key(&tmp.0, old_key.clone()).expect("open stale");

        let legacy_prefs = json!({
            "preferred_units": "metric",
            "currency": "EUR",
            "language": "en",
            "theme": "dark",
            "quiet_hours": "off",
            "thermal_policy": "balanced",
            "default_coder_target": "tier2_lfm3",
            "revision": 1
        });
        vault
            .write_scoped_encrypted_bytes(
                &Path::new("prefs").join(USER_PREFS_FILENAME),
                USER_PREFS_AAD,
                &serde_json::to_vec(&legacy_prefs).unwrap(),
            )
            .unwrap();

        // Simulate a process killed with `SIGKILL` mid-migration: interrupted journal on disk AND
        // a stale `.migration.lock` file left behind with no live kernel `flock` holder!
        let _ = MigrationEngine::migrate_vault_injecting_fault(
            &vault,
            &MigrationOptions::default(),
            MigrationFaultInjection::MidSwappingAfterFirstFile,
        )
        .expect_err("simulated mid-swap crash");
        fs::write(
            tmp.0.join(MIGRATION_LOCK_FILENAME),
            b"pid=999999\nstarted_at=1700000000\n",
        )
        .expect("leave stale .migration.lock sentinel after SIGKILL");
        assert!(tmp.0.join(MIGRATION_LOCK_FILENAME).exists());

        // Recovery MUST reclaim the stale `.migration.lock` via advisory `flock` without deadlocking,
        // roll back the interrupted swap cleanly, and converge to v2!
        let report = MigrationEngine::migrate_vault(&vault, &MigrationOptions::default())
            .expect("stale .migration.lock after SIGKILL must not brick vault recovery");
        assert!(report.recovered_interrupted_tx);
        assert_eq!(report.current_vault_schema, CURRENT_VAULT_SCHEMA_VERSION);

        // Simulate a stale `.migration.lock` left behind after `SIGKILL` mid-key-rotation too!
        let next_key = EncryptedVault::generate_device_key();
        let _ = vault
            .rotate_vault_key_injecting_fault(
                next_key.clone(),
                KeyRotationFaultInjection::MidSwappingAfterFirstFile,
            )
            .expect_err("simulated mid-rotation crash");
        fs::write(
            tmp.0.join(MIGRATION_LOCK_FILENAME),
            b"pid=888888\nstarted_at=1700000010\n",
        )
        .unwrap();
        assert!(vault
            .recover_vault_key_rotation(Some(next_key))
            .expect("recover forward across stale .migration.lock"));
        assert_eq!(vault.key_epoch(), 2);

        // Concurrent/pre-rotation `stale_writer` handle (still at epoch 1) MUST fail closed with `StaleKeyEpoch`!
        let stale_err = stale_writer
            .write_scoped_encrypted_bytes(
                &Path::new("prefs").join(USER_PREFS_FILENAME),
                USER_PREFS_AAD,
                b"{}",
            )
            .expect_err("stale pre-rotation writer must fail closed");
        assert!(
            matches!(
                stale_err,
                VaultError::StaleKeyEpoch {
                    handle_epoch: 1,
                    active_epoch: 2
                }
            ),
            "expected StaleKeyEpoch, got {stale_err:?}"
        );
    }

    #[test]
    fn key_rotation_wraps_copied_old_key_in_zeroizing_on_noop_error_and_commit_paths() {
        let tmp = MigrationTempDir::new("zeroizing_old_key");
        let k1 = Zeroizing::new([0x41u8; 32]);
        let k2 = Zeroizing::new([0x52u8; 32]);
        let mut vault = EncryptedVault::open_with_zeroizing_key(&tmp.0, k1.clone()).unwrap();
        vault
            .write_scoped_encrypted_bytes(
                &Path::new("prefs").join(USER_PREFS_FILENAME),
                USER_PREFS_AAD,
                b"{\"theme\":\"dark\"}",
            )
            .unwrap();

        // No-op rotation path (same key) returns cleanly with `old_key` dropped via `Zeroizing`.
        let noop = vault.rotate_vault_key(k1.clone()).expect("noop rotation");
        assert!(!noop.rotated);
        assert!(!noop.old_key_zeroized);

        // Full rotation path updates key_epoch and marks `old_key_zeroized: true`.
        let rotated = vault.rotate_vault_key(k2.clone()).expect("full rotation");
        assert!(rotated.rotated);
        assert!(rotated.old_key_zeroized);
        assert_eq!(vault.vault_key_bytes(), &*k2);
    }

    #[test]
    fn pre_swap_recovery_preserves_live_inodes_and_swapping_rolls_back_only_mutated_targets() {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;

        // 1. Interrupted `Preparing`, `BackedUp`, and `Staged` recovery preserves live files in
        //    place without rewriting them (identical bytes AND identical Unix inode), while
        //    cleaning up `migration_staging/<tx_id>` and `active_tx.enc`.
        for phase in [
            MigrationStatus::Preparing,
            MigrationStatus::BackedUp,
            MigrationStatus::Staged,
        ] {
            let tmp = MigrationTempDir::new(&format!("preswap_preserve_{phase:?}"));
            let vault = EncryptedVault::open_with_zeroizing_key(
                &tmp.0,
                EncryptedVault::generate_device_key(),
            )
            .expect("open vault");
            MigrationEngine::stage_migration_crash_state(&vault, Some(phase), false, true)
                .expect("stage pre-swap crash state");

            let prefs_abs = tmp.0.join("prefs").join(USER_PREFS_FILENAME);
            let manifest_abs = tmp.0.join(VAULT_MANIFEST_FILENAME);
            let prefs_bytes_before = fs::read(&prefs_abs).expect("read live prefs before");
            let manifest_bytes_before = fs::read(&manifest_abs).expect("read live manifest before");
            #[cfg(unix)]
            let prefs_ino_before = fs::metadata(&prefs_abs).expect("prefs meta").ino();
            #[cfg(unix)]
            let manifest_ino_before = fs::metadata(&manifest_abs).expect("manifest meta").ino();

            assert!(
                MigrationEngine::recover_interrupted_migration(&vault)
                    .expect("recover pre-swap interrupted migration"),
                "expected active_tx journal recovery for {phase:?}"
            );

            let prefs_bytes_after = fs::read(&prefs_abs).expect("read live prefs after");
            let manifest_bytes_after = fs::read(&manifest_abs).expect("read live manifest after");
            assert_eq!(prefs_bytes_after, prefs_bytes_before);
            assert_eq!(manifest_bytes_after, manifest_bytes_before);
            #[cfg(unix)]
            {
                let prefs_ino_after = fs::metadata(&prefs_abs).expect("prefs meta after").ino();
                let manifest_ino_after = fs::metadata(&manifest_abs)
                    .expect("manifest meta after")
                    .ino();
                assert_eq!(
                    prefs_ino_before, prefs_ino_after,
                    "pre-swap {phase:?} recovery must not rewrite live prefs file"
                );
                assert_eq!(
                    manifest_ino_before, manifest_ino_after,
                    "pre-swap {phase:?} recovery must not rewrite live manifest file"
                );
            }
            assert!(!tmp
                .0
                .join(MIGRATION_STAGING_DIR)
                .join("tx_formal_crash")
                .exists());
            assert!(!tmp
                .0
                .join(MIGRATION_STAGING_DIR)
                .join(ACTIVE_MIGRATION_TX_FILE)
                .exists());
        }

        // Also verify fault-injected `MigrationFaultInjection::AfterStaged` preserves live prefs inode.
        {
            let tmp = MigrationTempDir::new("fault_after_staged_inode");
            let vault = EncryptedVault::open_with_zeroizing_key(
                &tmp.0,
                EncryptedVault::generate_device_key(),
            )
            .expect("open vault");
            let prefs_rel = Path::new("prefs").join(USER_PREFS_FILENAME);
            vault
                .write_scoped_encrypted_bytes(
                    &prefs_rel,
                    USER_PREFS_AAD,
                    br#"{"preferred_units":"metric","currency":"CHF","language":"en"}"#,
                )
                .expect("seed v1 prefs");
            let prefs_abs = tmp.0.join(&prefs_rel);
            let prefs_before = fs::read(&prefs_abs).expect("prefs bytes before");
            #[cfg(unix)]
            let prefs_ino_before = fs::metadata(&prefs_abs).expect("prefs meta").ino();

            MigrationEngine::migrate_vault_injecting_fault(
                &vault,
                &MigrationOptions::default(),
                MigrationFaultInjection::AfterStaged,
            )
            .expect_err("fault after Staged");

            assert!(MigrationEngine::recover_interrupted_migration(&vault)
                .expect("recover AfterStaged"));
            assert_eq!(
                fs::read(&prefs_abs).expect("prefs bytes after"),
                prefs_before
            );
            #[cfg(unix)]
            assert_eq!(
                fs::metadata(&prefs_abs).expect("prefs meta after").ino(),
                prefs_ino_before,
                "AfterStaged recovery must preserve live prefs inode without rewriting"
            );
        }

        // 2. Interrupted `Swapping` where `prefs/user_prefs_v1.enc` was already swapped to staged v2
        //    bytes rolls back `prefs/user_prefs_v1.enc` to verified v1 backup (`before_sha256`),
        //    while leaving the not-yet-swapped sibling `vault_manifest.enc` intact in place.
        {
            let tmp = MigrationTempDir::new("swapping_selective_rollback");
            let vault = EncryptedVault::open_with_zeroizing_key(
                &tmp.0,
                EncryptedVault::generate_device_key(),
            )
            .expect("open vault");
            MigrationEngine::stage_migration_crash_state(
                &vault,
                Some(MigrationStatus::Swapping),
                false,
                true,
            )
            .expect("stage Swapping crash state");

            let prefs_abs = tmp.0.join("prefs").join(USER_PREFS_FILENAME);
            let manifest_abs = tmp.0.join(VAULT_MANIFEST_FILENAME);
            let backup_prefs_abs = tmp
                .0
                .join(MIGRATION_STAGING_DIR)
                .join("tx_formal_crash")
                .join("backup")
                .join("item_000.enc");
            let expected_v1_prefs = fs::read(&backup_prefs_abs).expect("read v1 backup prefs");
            let swapped_v2_prefs = fs::read(&prefs_abs).expect("read swapped v2 live prefs");
            assert_ne!(
                swapped_v2_prefs, expected_v1_prefs,
                "live prefs in Swapping fixture must start with v2 bytes"
            );
            let manifest_before = fs::read(&manifest_abs).expect("read v1 manifest before");
            #[cfg(unix)]
            let manifest_ino_before = fs::metadata(&manifest_abs).expect("manifest meta").ino();

            assert!(MigrationEngine::recover_interrupted_migration(&vault)
                .expect("recover interrupted Swapping migration"));

            assert_eq!(
                fs::read(&prefs_abs).expect("read rolled-back prefs"),
                expected_v1_prefs,
                "Swapping recovery must restore live prefs to verified v1 backup"
            );
            assert_eq!(
                fs::read(&manifest_abs).expect("read untouched manifest"),
                manifest_before,
                "Swapping recovery must preserve not-yet-swapped v1 manifest bytes"
            );
            #[cfg(unix)]
            assert_eq!(
                fs::metadata(&manifest_abs)
                    .expect("manifest meta after")
                    .ino(),
                manifest_ino_before,
                "Swapping recovery must not rewrite sibling target already matching before_sha256"
            );
        }

        // 3. Corrupt or missing backup during interrupted recovery fails closed across all phases.
        for phase in [
            MigrationStatus::Preparing,
            MigrationStatus::BackedUp,
            MigrationStatus::Staged,
            MigrationStatus::Swapping,
            MigrationStatus::RolledBack,
            MigrationStatus::Failed,
        ] {
            let tmp_corrupt = MigrationTempDir::new(&format!("corrupt_backup_{phase:?}"));
            let vault_corrupt = EncryptedVault::open_with_zeroizing_key(
                &tmp_corrupt.0,
                EncryptedVault::generate_device_key(),
            )
            .expect("open corrupt-backup vault");
            MigrationEngine::stage_migration_crash_state(&vault_corrupt, Some(phase), false, false)
                .expect("stage corrupt-backup crash state");
            let err = MigrationEngine::recover_interrupted_migration(&vault_corrupt)
                .expect_err("corrupt backup must fail closed");
            assert!(
                matches!(err, MigrationError::ChecksumMismatch { .. }),
                "expected ChecksumMismatch for corrupt backup in {phase:?}, got {err:?}"
            );

            let tmp_missing = MigrationTempDir::new(&format!("missing_backup_{phase:?}"));
            let vault_missing = EncryptedVault::open_with_zeroizing_key(
                &tmp_missing.0,
                EncryptedVault::generate_device_key(),
            )
            .expect("open missing-backup vault");
            MigrationEngine::stage_migration_crash_state(&vault_missing, Some(phase), false, true)
                .expect("stage valid crash state before removing backup");
            fs::remove_file(
                tmp_missing
                    .0
                    .join(MIGRATION_STAGING_DIR)
                    .join("tx_formal_crash")
                    .join("backup")
                    .join("item_000.enc"),
            )
            .expect("delete backup file");
            assert!(
                MigrationEngine::recover_interrupted_migration(&vault_missing).is_err(),
                "missing backup file in {phase:?} must fail closed"
            );
        }
    }

    #[test]
    fn vault_crash_recovery_table_conforms_via_internal_crash_injection_seams() {
        use crate::vault::VaultLockMode;
        use crate::{synthesize_micro_app, PrivacyMode, TIER2_BUILDER_MODEL_ID};

        let rows: Vec<[String; 3]> = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../formal/vault_key_epoch_crash_recovery_table.json"
        )))
        .expect("parse vault_key_epoch_crash_recovery_table.json");
        assert_eq!(rows.len(), 55);

        let parse_kv_local = |spec: &str| -> BTreeMap<String, String> {
            spec.split(';')
                .filter_map(|pair| pair.split_once('='))
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect()
        };

        let fence_dir = MigrationTempDir::new("formal_table_internal_fence");
        let key_ep1 = EncryptedVault::generate_device_key();
        let key_ep2 = EncryptedVault::generate_device_key();
        let key_ep3 = EncryptedVault::generate_device_key();
        let key_wrong = EncryptedVault::generate_device_key();

        let mut fence_rotator =
            EncryptedVault::open_with_zeroizing_key(&fence_dir.0, key_ep1.clone())
                .expect("open ep1");
        let mut fence_bundle =
            synthesize_micro_app("Build a private note log", None, TIER2_BUILDER_MODEL_ID);
        fence_bundle.id = "fence_probe".to_string();
        fence_rotator
            .put_or_upgrade_bundle(fence_bundle, PrivacyMode::SovereignDeviceOnly)
            .expect("install fence_probe");
        MigrationEngine::migrate_vault(&fence_rotator, &MigrationOptions::default())
            .expect("migrate fence vault");
        let handle_ep1 =
            EncryptedVault::open_with_zeroizing_key(&fence_dir.0, key_ep1).expect("open ep1");
        let handle_ep0 =
            EncryptedVault::open_with_zeroizing_key(&fence_dir.0, key_wrong).expect("open ep0");
        assert_eq!(handle_ep0.key_epoch(), 0);
        let mut current_fence_active = 1u64;
        let mut handle_ep2: Option<EncryptedVault> = None;

        let mut phases = 0usize;
        let mut recoveries = 0usize;
        let mut rotations = 0usize;
        let mut fences = 0usize;

        for [domain, spec, expected] in &rows {
            match domain.as_str() {
                "phase" => {
                    phases += 1;
                    assert_eq!(expected, "known");
                    if spec != "idle" {
                        let parsed: MigrationStatus = serde_json::from_str(&format!("\"{spec}\""))
                            .expect("parse MigrationStatus");
                        assert_eq!(serde_json::to_value(parsed).unwrap(), json!(spec));
                    }
                }
                "recovery" => {
                    recoveries += 1;
                    let kv = parse_kv_local(spec);
                    let phase_opt = if kv["phase"] == "idle" {
                        None
                    } else {
                        Some(
                            serde_json::from_str::<MigrationStatus>(&format!(
                                "\"{}\"",
                                kv["phase"]
                            ))
                            .expect("parse recovery phase"),
                        )
                    };
                    let committed = kv["manifest_committed"] == "true";
                    let backup_valid = kv["backup_valid"] == "true";

                    let rec_dir = MigrationTempDir::new(&format!("internal_rec_{recoveries}"));
                    let rec_vault = EncryptedVault::open_with_zeroizing_key(
                        &rec_dir.0,
                        EncryptedVault::generate_device_key(),
                    )
                    .expect("open rec vault");
                    MigrationEngine::stage_migration_crash_state(
                        &rec_vault,
                        phase_opt,
                        committed,
                        backup_valid,
                    )
                    .expect("stage crash state via cfg(test) seam");

                    let actual = match MigrationEngine::recover_interrupted_migration(&rec_vault) {
                        Ok(ran) => {
                            assert_eq!(ran, phase_opt.is_some());
                            let m = MigrationEngine::load_manifest(&rec_vault)
                                .expect("load manifest")
                                .expect("manifest present");
                            match m.key_epoch {
                                1 => "old_epoch",
                                2 => "new_epoch",
                                other => panic!("unexpected key_epoch {other}"),
                            }
                        }
                        Err(_) => "failed_closed",
                    };
                    assert_eq!(actual, expected.as_str(), "recovery mismatch for {spec}");
                }
                "rotation" => {
                    rotations += 1;
                    let kv = parse_kv_local(spec);
                    let phase = kv["phase"].as_str();
                    let retained = kv["previous_key_retained"] == "true";

                    let rot_dir = MigrationTempDir::new(&format!("internal_rot_{rotations}"));
                    let old_key = EncryptedVault::generate_device_key();
                    let next_key = EncryptedVault::generate_device_key();
                    let mut rot_vault =
                        EncryptedVault::open_with_zeroizing_key(&rot_dir.0, old_key)
                            .expect("open rot vault");
                    let mut prefs = UserPreferencesStore::new();
                    prefs.set(&rot_vault, "currency", "CZK").expect("set prefs");
                    MigrationEngine::migrate_vault(&rot_vault, &MigrationOptions::default())
                        .expect("init manifest");

                    let actual = match phase {
                        "idle" => {
                            assert!(!rot_vault.recover_interrupted_key_rotation().unwrap());
                            "old_epoch"
                        }
                        "completed" => {
                            let r = rot_vault.rotate_vault_key(next_key).unwrap();
                            assert_eq!(r.new_key_epoch, 2);
                            "new_epoch"
                        }
                        "rolled_back" => {
                            rot_vault
                                .rotate_vault_key_at_crash_point(
                                    next_key,
                                    KeyRotationCrashPoint::MidSwappingAfterFirstFile,
                                )
                                .expect_err("mid-swap crash");
                            assert!(rot_vault.recover_interrupted_key_rotation().unwrap());
                            "old_epoch"
                        }
                        "staged" | "swapping" => {
                            let pt = if phase == "staged" {
                                KeyRotationCrashPoint::AfterStaged
                            } else {
                                KeyRotationCrashPoint::MidSwappingAfterFirstFile
                            };
                            rot_vault
                                .rotate_vault_key_at_crash_point(next_key, pt)
                                .expect_err("rotation crash");
                            if retained {
                                assert!(rot_vault.recover_interrupted_key_rotation().unwrap());
                                "old_epoch"
                            } else {
                                drop(rot_vault);
                                let unretained = EncryptedVault::open_with_zeroizing_key(
                                    &rot_dir.0,
                                    EncryptedVault::generate_device_key(),
                                )
                                .unwrap();
                                match unretained.recover_interrupted_key_rotation() {
                                    Err(VaultError::TamperDetected { .. }) => "failed_closed",
                                    other => panic!("expected TamperDetected, got {other:?}"),
                                }
                            }
                        }
                        other => panic!("unexpected rotation phase {other}"),
                    };
                    assert_eq!(actual, expected.as_str(), "rotation mismatch for {spec}");
                }
                "fence" => {
                    fences += 1;
                    let kv = parse_kv_local(spec);
                    let active: u64 = kv["active"].parse().unwrap();
                    let handle: u64 = kv["handle"].parse().unwrap();
                    while current_fence_active < active {
                        match current_fence_active {
                            1 => {
                                fence_rotator.rotate_vault_key(key_ep2.clone()).unwrap();
                                handle_ep2 = Some(
                                    EncryptedVault::open_with_zeroizing_key(
                                        &fence_dir.0,
                                        key_ep2.clone(),
                                    )
                                    .unwrap(),
                                );
                                current_fence_active = 2;
                            }
                            2 => {
                                fence_rotator.rotate_vault_key(key_ep3.clone()).unwrap();
                                current_fence_active = 3;
                            }
                            other => panic!("unexpected active {other}"),
                        }
                    }
                    let candidate = match handle {
                        0 => &handle_ep0,
                        1 => &handle_ep1,
                        2 => handle_ep2.as_ref().unwrap(),
                        other => panic!("unexpected handle {other}"),
                    };
                    let flock_ok = candidate.acquire_flock(VaultLockMode::Exclusive).is_ok();
                    let mut store = MicroAppDataStore::new("fence_probe");
                    store.kv.insert("row".to_string(), json!(fences));
                    let actual = match candidate.save_data("fence_probe", &store) {
                        Ok(()) => {
                            assert!(flock_ok);
                            "allow"
                        }
                        Err(VaultError::StaleKeyEpoch { .. }) => {
                            assert!(!flock_ok);
                            "deny"
                        }
                        Err(e) => panic!("unexpected {e:?}"),
                    };
                    assert_eq!(actual, expected.as_str(), "fence mismatch for {spec}");
                }
                other => panic!("unexpected domain {other}"),
            }
        }
        assert_eq!((phases, recoveries, rotations, fences), (8, 32, 10, 5));
    }

    #[test]
    fn p0_1_and_p1_4_journal_first_deletion_orphan_sweep_and_two_pass_atomic_recovery() {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;

        // 1. Schema migration crash AFTER `active_tx.enc` deletion and BEFORE staging directory wipe:
        //    leaves orphan `migration_staging/<tx_id>` with no journal; subsequent recovery/migration/rotation
        //    sweeps the orphan staging tree cleanly with zero data loss.
        {
            let tmp = MigrationTempDir::new("mig_crash_after_journal_delete");
            let key = EncryptedVault::generate_device_key();
            let mut vault =
                EncryptedVault::open_with_zeroizing_key(&tmp.0, key.clone()).expect("open vault");
            let prefs_rel = Path::new("prefs").join(USER_PREFS_FILENAME);
            vault
                .write_scoped_encrypted_bytes(
                    &prefs_rel,
                    USER_PREFS_AAD,
                    br#"{"preferred_units":"metric","currency":"EUR","language":"en"}"#,
                )
                .expect("seed v1 prefs");

            MigrationEngine::migrate_vault_injecting_fault(
                &vault,
                &MigrationOptions::default(),
                MigrationFaultInjection::AfterJournalDeletedBeforeStagingWipe,
            )
            .expect_err("simulated crash after active_tx.enc deletion before staging wipe");

            let staging_root = tmp.0.join(MIGRATION_STAGING_DIR);
            assert!(
                !staging_root.join(ACTIVE_MIGRATION_TX_FILE).exists(),
                "active_tx.enc must already be deleted before staging wipe"
            );
            assert!(
                staging_root.exists(),
                "orphan migration_staging directory must still be present at crash boundary"
            );

            // Re-open vault and run startup recovery + migration + key rotation: zero data loss and orphan swept.
            let mut reopened =
                EncryptedVault::open_with_zeroizing_key(&tmp.0, key).expect("reopen vault");
            assert!(
                !reopened
                    .recover_interrupted_key_rotation()
                    .expect("startup rotation recovery sweeps orphan staging"),
                "no active rotation journal was present"
            );
            assert!(
                !staging_root.exists(),
                "orphan migration_staging must be swept cleanly on startup recovery"
            );
            let report = MigrationEngine::migrate_vault(&reopened, &MigrationOptions::default())
                .expect("subsequent migrate_vault succeeds");
            assert!(report.already_current);
            assert_eq!(
                UserPreferencesStore::load_or_default(&reopened)
                    .expect("load migrated prefs")
                    .preferences()
                    .currency,
                "EUR"
            );
            let next_key = EncryptedVault::generate_device_key();
            let rot = reopened
                .rotate_vault_key(next_key)
                .expect("subsequent rotate_vault_key succeeds");
            assert!(rot.rotated);
            let _ = &mut vault;
        }

        // 2. Key-rotation crash AFTER dual rotation journal deletion and BEFORE staging directory wipe:
        //    leaves orphan `migration_staging/rot_<tx_id>` with no journals; subsequent reopen/migrate/rotate
        //    sweeps orphan staging cleanly with zero data loss.
        {
            let tmp = MigrationTempDir::new("rot_crash_after_journal_delete");
            let key1 = EncryptedVault::generate_device_key();
            let key2 = EncryptedVault::generate_device_key();
            let key3 = EncryptedVault::generate_device_key();
            let mut vault =
                EncryptedVault::open_with_zeroizing_key(&tmp.0, key1).expect("open vault");
            let mut prefs = UserPreferencesStore::new();
            prefs.set(&vault, "currency", "JPY").expect("seed prefs");
            MigrationEngine::migrate_vault(&vault, &MigrationOptions::default())
                .expect("init v2 manifest");

            vault
                .rotate_vault_key_injecting_fault(
                    key2.clone(),
                    KeyRotationFaultInjection::AfterJournalDeletedBeforeStagingWipe,
                )
                .expect_err("simulated crash after rotation journal deletion before staging wipe");

            assert!(!tmp.0.join(ROTATION_JOURNAL_FILENAME).exists());
            assert!(!tmp.0.join(ROTATION_JOURNAL_NEXT_FILENAME).exists());
            assert!(
                tmp.0.join(MIGRATION_STAGING_DIR).exists(),
                "orphan rotation staging dir must still exist at crash boundary"
            );

            // Reopen under promoted key2 and run migrate_vault + second rotation to key3.
            let mut reopened =
                EncryptedVault::open_with_zeroizing_key(&tmp.0, key2).expect("reopen with key2");
            let mig = MigrationEngine::migrate_vault(&reopened, &MigrationOptions::default())
                .expect("migrate_vault sweeps orphan rotation staging");
            assert!(mig.already_current);
            assert!(
                !tmp.0.join(MIGRATION_STAGING_DIR).exists(),
                "orphan rotation staging dir must be swept"
            );
            assert_eq!(
                UserPreferencesStore::load_or_default(&reopened)
                    .expect("decrypt prefs under key2")
                    .preferences()
                    .currency,
                "JPY"
            );
            let rot2 = reopened
                .rotate_vault_key(key3)
                .expect("second key rotation succeeds cleanly");
            assert!(rot2.rotated);
            assert_eq!(rot2.new_key_epoch, 3);
        }

        // 3. `rollback_rotation_from_backup` preserves untouched old-key sibling files in place
        //    (inode unchanged) AND 2-pass atomicity aborts BEFORE mutating target #0 if target #1's
        //    backup is corrupt.
        {
            let tmp = MigrationTempDir::new("rot_two_pass_and_inode_preserve");
            let key1 = EncryptedVault::generate_device_key();
            let key2 = EncryptedVault::generate_device_key();
            let mut vault =
                EncryptedVault::open_with_zeroizing_key(&tmp.0, key1).expect("open vault");
            let mut prefs = UserPreferencesStore::new();
            prefs.set(&vault, "currency", "GBP").expect("seed prefs");
            MigrationEngine::migrate_vault(&vault, &MigrationOptions::default())
                .expect("init manifest");

            vault
                .rotate_vault_key_injecting_fault(
                    key2,
                    KeyRotationFaultInjection::MidSwappingAfterFirstFile,
                )
                .expect_err("mid-swap crash after first file");

            let prefs_abs = tmp.0.join("prefs").join(USER_PREFS_FILENAME);
            let manifest_abs = tmp.0.join(VAULT_MANIFEST_FILENAME);
            let swapped_prefs_bytes = fs::read(&prefs_abs).expect("read swapped prefs");
            #[cfg(unix)]
            let untouched_manifest_ino_before =
                fs::metadata(&manifest_abs).expect("manifest meta").ino();

            // Corrupt the SECOND backup (`rot_0001.enc`) and verify Pass 1 aborts BEFORE target #0
            // (`prefs/user_prefs_v1.enc`) is overwritten on disk!
            let j_raw = fs::read(tmp.0.join(ROTATION_JOURNAL_FILENAME)).unwrap();
            let j_plain = vault
                .decrypt_scoped_bytes(ROTATION_JOURNAL_AAD, &j_raw, ROTATION_JOURNAL_FILENAME)
                .unwrap();
            let parsed_j: KeyRotationJournal = serde_json::from_slice(&j_plain).unwrap();
            assert_eq!(parsed_j.entries.len(), 2);
            let second_backup_abs = tmp.0.join(&parsed_j.entries[1].backup_rel_path);
            let valid_second_backup = fs::read(&second_backup_abs).unwrap();
            fs::write(&second_backup_abs, b"corrupt_second_backup").unwrap();

            assert!(
                vault.recover_interrupted_key_rotation().is_err(),
                "corrupt second backup must fail closed in Pass 1"
            );
            assert_eq!(
                fs::read(&prefs_abs).expect("prefs after aborted Pass 1"),
                swapped_prefs_bytes,
                "2-pass rollback must not mutate target #0 when target #1 fails Pass 1 verification"
            );

            // Restore valid second backup -> rollback succeeds and leaves untouched target #1 inode intact!
            fs::write(&second_backup_abs, &valid_second_backup).unwrap();
            assert!(vault
                .recover_interrupted_key_rotation()
                .expect("recover rotation after restoring valid backup"));
            #[cfg(unix)]
            assert_eq!(
                fs::metadata(&manifest_abs)
                    .expect("manifest meta after")
                    .ino(),
                untouched_manifest_ino_before,
                "untouched old-key target must be preserved in place without rewriting"
            );
            assert_eq!(
                UserPreferencesStore::load_or_default(&vault)
                    .expect("decrypt rolled-back prefs")
                    .preferences()
                    .currency,
                "GBP"
            );
        }

        // 4. `Committed` schema-migration forward recovery is 2-pass atomic: if target #1's staged
        //    blob is corrupt, Pass 1 aborts BEFORE mutating target #0's live file on disk.
        {
            let tmp = MigrationTempDir::new("mig_committed_two_pass_atomic");
            let vault = EncryptedVault::open_with_zeroizing_key(
                &tmp.0,
                EncryptedVault::generate_device_key(),
            )
            .expect("open vault");
            MigrationEngine::stage_migration_crash_state(
                &vault,
                Some(MigrationStatus::Committed),
                false,
                true,
            )
            .expect("stage Committed crash with unswapped live files");

            let prefs_abs = tmp.0.join("prefs").join(USER_PREFS_FILENAME);
            let live_prefs_before = fs::read(&prefs_abs).expect("live prefs before");
            let staged_manifest_abs = tmp
                .0
                .join(MIGRATION_STAGING_DIR)
                .join("tx_formal_crash")
                .join("staged")
                .join("manifest.enc");
            fs::write(&staged_manifest_abs, b"corrupt_staged_manifest").unwrap();

            assert!(
                MigrationEngine::recover_interrupted_migration(&vault).is_err(),
                "corrupt staged manifest must fail closed in Pass 1"
            );
            assert_eq!(
                fs::read(&prefs_abs).expect("live prefs after Pass 1 abort"),
                live_prefs_before,
                "2-pass Committed forward recovery must not write target #0 when target #1 fails Pass 1"
            );
        }
    }

    #[test]
    fn migrate_vault_checksum_after_matches_exact_disk_ciphertexts() {
        let tmp = MigrationTempDir::new("checksum_after_exact_disk");
        let vault =
            EncryptedVault::open_with_zeroizing_key(&tmp.0, EncryptedVault::generate_device_key())
                .expect("open vault");

        // Seed an existing v1 manifest + legacy unversioned prefs + legacy unversioned triggers.
        let mut old_manifest = VaultManifest::current_for_epoch(1, 1_700_000_000);
        old_manifest.vault_schema_version = 1;
        vault
            .write_scoped_encrypted_bytes(
                Path::new(VAULT_MANIFEST_FILENAME),
                VAULT_MANIFEST_AAD,
                &serde_json::to_vec(&old_manifest).unwrap(),
            )
            .unwrap();
        let legacy_prefs = json!({
            "units": "metric",
            "currency": "CHF",
            "locale": "de",
            "theme": "dark",
            "quiet_hours": "off",
            "thermal_policy": "balanced",
            "default_coder_target": "tier2_lfm3",
            "revision": 3
        });
        vault
            .write_scoped_encrypted_bytes(
                &Path::new("prefs").join(USER_PREFS_FILENAME),
                USER_PREFS_AAD,
                &serde_json::to_vec(&legacy_prefs).unwrap(),
            )
            .unwrap();
        let legacy_rule = LocalTriggerRule {
            trigger_id: "evening_check".to_string(),
            target_app_id: "notes".to_string(),
            target_action_id: "open_app".to_string(),
            condition: LocalTriggerCondition::TimeCron {
                cron_expr: "0 20 * * *".to_string(),
            },
            required_interface: None,
            cooldown_seconds: 1800,
            max_fires_per_day: 4,
            respect_quiet_hours: true,
            paused: false,
            last_fired_unix: None,
            fires_today: 0,
            fires_day_index: 0,
            label: "Evening check".to_string(),
            created_at_unix: 1_700_000_000,
            clinical_lock_downgraded: false,
        };
        vault
            .write_scoped_encrypted_bytes(
                &Path::new("triggers").join(LOCAL_TRIGGERS_FILENAME),
                LOCAL_TRIGGERS_AAD,
                &serde_json::to_vec(&vec![legacy_rule]).unwrap(),
            )
            .unwrap();

        // Also seed an already-current v2 prefs store that MUST NOT be rewritten or included in `checksum_after`!
        vault
            .write_scoped_encrypted_bytes(
                &Path::new("prefs").join(USER_PREFS_FILENAME),
                USER_PREFS_AAD,
                &serde_json::to_vec(&UserPreferences::default()).unwrap(),
            )
            .expect("save already-current v2 user prefs");

        let report =
            MigrationEngine::migrate_vault(&vault, &MigrationOptions::default()).expect("migrate");
        let receipt = report.receipt.expect("migration receipt present");
        assert!(!receipt.migrated_artifacts.is_empty());
        assert!(
            !receipt
                .migrated_artifacts
                .contains(&format!("prefs/{USER_PREFS_FILENAME}")),
            "untouched v2 prefs file must not appear in migrated_artifacts"
        );

        let mut disk_digests = BTreeMap::new();
        for rel in &receipt.migrated_artifacts {
            let bytes_on_disk =
                fs::read(vault.root_dir().join(rel)).expect("read live migrated file on disk");
            disk_digests.insert(rel.clone(), sha256_hex_bytes(&bytes_on_disk));
        }
        let disk_inventory_digest = compute_inventory_digest(&disk_digests);
        assert_eq!(receipt.checksum_after, disk_inventory_digest);
    }
}
