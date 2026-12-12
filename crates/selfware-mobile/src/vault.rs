//! AES-256-GCM Encrypted Micro-App Vault & Atomic Rollback Snapshots.
//!
//! Stores each declarative Micro-App inside `<vault_dir>/apps/<app_id>/`:
//! - `bundle.enc`: AES-256-GCM encrypted JSON containing `manifest.swl`, `ui.json`,
//!   full [`MicroAppBundle`], metadata, plaintext SHA-256, and version number.
//! - `data.enc`: AES-256-GCM encrypted key-value metrics and table/collection records.
//! - `snapshots/v<N>.enc`: immutable pre-mutation encrypted snapshots for atomic rollback.
//!
//! Security properties:
//! - Every write uses a fresh random 96-bit nonce (`rand::rng().fill_bytes`).
//! - Ciphertexts bind `(app_id, artifact_kind)` as AES-GCM Associated Authenticated Data
//!   (AAD), rejecting cross-app or cross-artifact ciphertext swaps.
//! - The 32-byte device key is wrapped in `zeroize::Zeroizing<[u8; 32]>` and wiped on drop.
//! - Writes are crash-atomic (`write .tmp` -> `fsync` -> `rename` -> `fsync` parent dir).
//! - Existing files are opened with `O_NOFOLLOW` on Unix to block symlink hijacking.

use std::collections::BTreeMap;
#[cfg(unix)]
use std::fs::File;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use aes_gcm::{
    aead::{Aead, KeyInit, Payload},
    Aes256Gcm, Nonce,
};
use rand::Rng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use zeroize::{Zeroize, Zeroizing};

use crate::micro_app::{
    evaluate_guardrails, measure_ui_tree, serialize_swl_manifest, validate_app_id,
    validate_micro_app_bundle, MicroAppBundle, MicroAppError, MicroAppSummary,
};
use crate::privacy::PrivacyMode;

/// 4-byte binary envelope magic (`SWMV` = Selfware Mobile Vault).
const VAULT_MAGIC: &[u8; 4] = b"SWMV";

/// Binary envelope format version.
const VAULT_FORMAT_VERSION: u8 = 1;

/// AES-256-GCM 96-bit nonce length in bytes.
const NONCE_LEN: usize = 12;

/// AES-256-GCM authentication tag length in bytes.
const GCM_TAG_LEN: usize = 16;

/// Minimum valid encrypted blob size (magic + version + nonce + tag).
const MIN_BLOB_LEN: usize = VAULT_MAGIC.len() + 1 + NONCE_LEN + GCM_TAG_LEN;

/// Maximum encrypted file size read into memory (16 MiB) to guard mobile RSS.
const MAX_VAULT_FILE_BYTES: u64 = 16 * 1024 * 1024;

/// Schema version of the JSON payload stored inside `bundle.enc`.
pub const BUNDLE_ENVELOPE_SCHEMA_VERSION: u32 = 1;

/// Typed errors returned by [`EncryptedVault`].
#[derive(Debug, Error)]
pub enum VaultError {
    /// Invalid or unsafe `app_id` (rejected before touching the filesystem).
    #[error("invalid app_id: {0}")]
    InvalidAppId(#[from] MicroAppError),
    /// Device encryption key was all-zero or otherwise unacceptable.
    #[error("rejected weak all-zero 32-byte device encryption key")]
    WeakKey,
    /// Requested Micro-App does not exist in the vault.
    #[error("micro-app '{app_id}' not found in vault")]
    AppNotFound {
        /// Missing application ID.
        app_id: String,
    },
    /// Attempted to overwrite an existing app with a non-increasing version number.
    #[error("version regression for '{app_id}': new version {new_version} must exceed current {current_version}")]
    VersionRegression {
        /// Target application ID.
        app_id: String,
        /// Existing persisted version.
        current_version: u64,
        /// Rejected incoming version.
        new_version: u64,
    },
    /// No pre-mutation snapshot was available for rollback.
    #[error("no rollback snapshot available for micro-app '{app_id}'")]
    NoSnapshotAvailable {
        /// Target application ID.
        app_id: String,
    },
    /// Requested specific rollback snapshot version does not exist.
    #[error("snapshot v{version} not found for micro-app '{app_id}'")]
    SnapshotNotFound {
        /// Target application ID.
        app_id: String,
        /// Missing snapshot version.
        version: u64,
    },
    /// AES-256-GCM authentication, envelope framing, or SHA-256 integrity check failed.
    #[error("tamper or corruption detected in vault artifact '{artifact}': {reason}")]
    TamperDetected {
        /// Path or artifact description.
        artifact: String,
        /// Failure detail.
        reason: String,
    },
    /// Underlying AES-GCM encryption failure.
    #[error("AES-256-GCM encryption failed")]
    EncryptionFailed,
    /// JSON serialization or deserialization failure.
    #[error("vault JSON codec error: {0}")]
    Json(#[from] serde_json::Error),
    /// Filesystem I/O error or symlink rejection.
    #[error("vault I/O error on '{path}': {reason}")]
    Io {
        /// Target filesystem path.
        path: String,
        /// Error detail.
        reason: String,
    },
}

/// Decrypted envelope stored inside `bundle.enc` and `snapshots/v<N>.enc`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredBundleEnvelope {
    /// Envelope schema version.
    pub schema_version: u32,
    /// Monotonic version number matching `bundle.version`.
    pub version: u64,
    /// Human-readable declarative SWL manifest rendered from `bundle`.
    pub manifest_swl: String,
    /// Declarative UI tree serialized as JSON (`ui.json` equivalent).
    pub ui_json: serde_json::Value,
    /// Complete validated [`MicroAppBundle`].
    pub bundle: MicroAppBundle,
    /// Lowercase hex SHA-256 digest of canonical bundle JSON for extra integrity audit.
    pub sha256_bundle: String,
}

/// Decrypted private user data store persisted inside `data.enc`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MicroAppDataStore {
    /// Owning Micro-App ID.
    pub app_id: String,
    /// Named collections of user records (tables, time series, logs).
    #[serde(default)]
    pub records: BTreeMap<String, Vec<serde_json::Value>>,
    /// Key-value store for computed metrics, settings, and summary values.
    #[serde(default)]
    pub kv: BTreeMap<String, serde_json::Value>,
    /// Monotonic data revision counter.
    #[serde(default)]
    pub revision: u64,
}

impl MicroAppDataStore {
    /// Create a fresh empty data store for `app_id`.
    pub fn new(app_id: impl Into<String>) -> Self {
        Self {
            app_id: app_id.into(),
            records: BTreeMap::new(),
            kv: BTreeMap::new(),
            revision: 0,
        }
    }
}

/// Summary receipt returned by [`EncryptedVault::cryptographic_wipe_all`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WipeReceipt {
    /// Number of `.enc`, snapshot, and temporary files overwritten with zeros and unlinked.
    pub files_wiped: usize,
    /// Number of vault subdirectories removed after unlinking files.
    pub dirs_removed: usize,
    /// Confirms the in-memory 32-byte vault key was overwritten with zeros.
    pub key_zeroized: bool,
}

/// AES-256-GCM encrypted Micro-App vault with immutable pre-mutation rollback snapshots.
pub struct EncryptedVault {
    root_dir: PathBuf,
    key: Zeroizing<[u8; 32]>,
}

impl std::fmt::Debug for EncryptedVault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EncryptedVault")
            .field("root_dir", &self.root_dir)
            .field("key", &"<redacted-zeroizing-32B>")
            .finish()
    }
}

impl EncryptedVault {
    /// Open or initialize an encrypted vault at `root_dir` using a 32-byte device key
    /// supplied by iOS Secure Enclave / Android StrongBox Keystore.
    pub fn open(root_dir: impl AsRef<Path>, key: [u8; 32]) -> Result<Self, VaultError> {
        Self::open_with_zeroizing_key(root_dir, Zeroizing::new(key))
    }

    /// Open or initialize an encrypted vault with an already-wrapped [`Zeroizing`] key.
    pub fn open_with_zeroizing_key(
        root_dir: impl AsRef<Path>,
        key: Zeroizing<[u8; 32]>,
    ) -> Result<Self, VaultError> {
        if key.iter().all(|&b| b == 0) {
            return Err(VaultError::WeakKey);
        }
        let root_dir = root_dir.as_ref().to_path_buf();
        ensure_private_dir_confined(&root_dir, &root_dir)?;
        ensure_private_dir_confined(&root_dir, &root_dir.join("apps"))?;
        Ok(Self { root_dir, key })
    }

    /// Generate a cryptographically random 32-byte key wrapped in [`Zeroizing`].
    pub fn generate_device_key() -> Zeroizing<[u8; 32]> {
        let mut raw = Zeroizing::new([0u8; 32]);
        rand::rng().fill_bytes(&mut *raw);
        raw
    }

    /// Deterministically derive a 32-byte key from a passphrase and salt via iterated
    /// SHA-256 (suitable for deterministic tests and local backup recovery).
    pub fn derive_key_from_passphrase(passphrase: &[u8], salt: &[u8]) -> Zeroizing<[u8; 32]> {
        let mut state = [0u8; 32];
        let mut hasher = Sha256::new();
        hasher.update(b"selfware-mobile-vault-kdf-v1");
        hasher.update(salt);
        hasher.update(passphrase);
        state.copy_from_slice(&hasher.finalize());

        for round in 0u32..10_000 {
            let mut h = Sha256::new();
            h.update(state);
            h.update(salt);
            h.update(round.to_le_bytes());
            state.copy_from_slice(&h.finalize());
        }
        Zeroizing::new(state)
    }

    /// Return the vault's root directory path.
    pub fn root_dir(&self) -> &Path {
        &self.root_dir
    }

    /// Returns `true` when the in-memory 32-byte encryption key has been zeroized.
    pub fn is_key_zeroized(&self) -> bool {
        self.key.iter().all(|&b| b == 0)
    }

    /// Re-seed a wiped [`EncryptedVault`] with a fresh non-zero 32-byte device key
    /// and recreate its private `apps/` directory structure.
    ///
    /// Rejects all-zero keys with [`VaultError::WeakKey`].
    pub fn rekey_after_wipe(&mut self, new_key: Zeroizing<[u8; 32]>) -> Result<(), VaultError> {
        if new_key.iter().all(|&b| b == 0) {
            return Err(VaultError::WeakKey);
        }
        ensure_private_dir_confined(&self.root_dir, &self.root_dir)?;
        ensure_private_dir_confined(&self.root_dir, &self.root_dir.join("apps"))?;
        self.key = new_key;
        Ok(())
    }

    /// Return the on-disk directory path for a validated `app_id`.
    pub fn app_dir(&self, app_id: &str) -> Result<PathBuf, VaultError> {
        validate_app_id(app_id)?;
        Ok(self.root_dir.join("apps").join(app_id))
    }

    /// Validate and atomically save a [`MicroAppBundle`] to `bundle.enc`.
    ///
    /// If an existing bundle is already persisted, it is first verified and saved as an
    /// immutable pre-mutation snapshot under `snapshots/v<prev>.enc`, and `bundle.version`
    /// MUST strictly exceed the existing version.
    pub fn save_bundle(
        &self,
        bundle: &MicroAppBundle,
        privacy_mode: PrivacyMode,
    ) -> Result<u64, VaultError> {
        if self.is_key_zeroized() {
            return Err(VaultError::WeakKey);
        }
        validate_micro_app_bundle(bundle, privacy_mode)?;

        let app_dir = self.app_dir(&bundle.id)?;
        let snapshots_dir = app_dir.join("snapshots");
        ensure_private_dir_confined(&self.root_dir, &app_dir)?;
        ensure_private_dir_confined(&self.root_dir, &snapshots_dir)?;

        let bundle_path = app_dir.join("bundle.enc");
        if confined_path_exists(&self.root_dir, &bundle_path)? {
            let prev_env = self.load_bundle_envelope(&bundle.id)?;
            if bundle.version <= prev_env.version {
                return Err(VaultError::VersionRegression {
                    app_id: bundle.id.clone(),
                    current_version: prev_env.version,
                    new_version: bundle.version,
                });
            }
            self.write_immutable_snapshot(&bundle.id, &prev_env)?;
        }

        let envelope = build_envelope(bundle)?;
        let plaintext = Zeroizing::new(serde_json::to_vec(&envelope)?);
        let ciphertext = self.encrypt_bytes(&bundle.id, "bundle", &plaintext)?;
        atomic_write_file_confined(&self.root_dir, &bundle_path, &ciphertext)?;

        let data_path = app_dir.join("data.enc");
        if !confined_path_exists(&self.root_dir, &data_path)? {
            let initial_data = MicroAppDataStore::new(bundle.id.clone());
            let data_plain = Zeroizing::new(serde_json::to_vec(&initial_data)?);
            let data_cipher = self.encrypt_bytes(&bundle.id, "data", &data_plain)?;
            atomic_write_file_confined(&self.root_dir, &data_path, &data_cipher)?;
        }

        Ok(bundle.version)
    }

    /// Save a new Micro-App (version 1) or automatically bump `version = current + 1`
    /// when upgrading an existing Micro-App, creating an immutable pre-mutation snapshot.
    pub fn put_or_upgrade_bundle(
        &self,
        mut bundle: MicroAppBundle,
        privacy_mode: PrivacyMode,
    ) -> Result<MicroAppBundle, VaultError> {
        validate_app_id(&bundle.id)?;
        let bundle_path = self.app_dir(&bundle.id)?.join("bundle.enc");
        if confined_path_exists(&self.root_dir, &bundle_path)? {
            let prev = self.load_bundle_envelope(&bundle.id)?;
            bundle.version = prev.version.saturating_add(1);
        } else if bundle.version == 0 {
            bundle.version = 1;
        }
        self.save_bundle(&bundle, privacy_mode)?;
        Ok(bundle)
    }

    /// Decrypt and verify `bundle.enc` for `app_id`, returning the full [`StoredBundleEnvelope`].
    pub fn load_bundle_envelope(&self, app_id: &str) -> Result<StoredBundleEnvelope, VaultError> {
        validate_app_id(app_id)?;
        let bundle_path = self.app_dir(app_id)?.join("bundle.enc");
        if !confined_path_exists(&self.root_dir, &bundle_path)? {
            return Err(VaultError::AppNotFound {
                app_id: app_id.to_string(),
            });
        }
        let raw = read_regular_file_confined(&self.root_dir, &bundle_path)?;
        let plaintext = Zeroizing::new(self.decrypt_bytes(app_id, "bundle", &raw, "bundle.enc")?);
        let env: StoredBundleEnvelope =
            serde_json::from_slice(&plaintext).map_err(|e| VaultError::TamperDetected {
                artifact: format!("{app_id}/bundle.enc"),
                reason: format!("corrupt bundle JSON: {e}"),
            })?;
        verify_envelope_integrity(app_id, &env, "bundle.enc")?;
        Ok(env)
    }

    /// Decrypt and return the active [`MicroAppBundle`] for `app_id`.
    pub fn load_bundle(&self, app_id: &str) -> Result<MicroAppBundle, VaultError> {
        Ok(self.load_bundle_envelope(app_id)?.bundle)
    }

    /// Decrypt and return `data.enc` for `app_id`.
    pub fn load_data(&self, app_id: &str) -> Result<MicroAppDataStore, VaultError> {
        validate_app_id(app_id)?;
        let app_dir = self.app_dir(app_id)?;
        let data_path = app_dir.join("data.enc");
        if !confined_path_exists(&self.root_dir, &data_path)? {
            if !confined_path_exists(&self.root_dir, &app_dir.join("bundle.enc"))? {
                return Err(VaultError::AppNotFound {
                    app_id: app_id.to_string(),
                });
            }
            return Ok(MicroAppDataStore::new(app_id));
        }
        let raw = read_regular_file_confined(&self.root_dir, &data_path)?;
        let plaintext = Zeroizing::new(self.decrypt_bytes(app_id, "data", &raw, "data.enc")?);
        let store: MicroAppDataStore =
            serde_json::from_slice(&plaintext).map_err(|e| VaultError::TamperDetected {
                artifact: format!("{app_id}/data.enc"),
                reason: format!("corrupt data JSON: {e}"),
            })?;
        if store.app_id != app_id {
            return Err(VaultError::TamperDetected {
                artifact: format!("{app_id}/data.enc"),
                reason: format!("mismatched app_id '{}'", store.app_id),
            });
        }
        Ok(store)
    }

    /// Atomically encrypt and persist `data.enc` for `app_id`.
    pub fn save_data(&self, app_id: &str, data: &MicroAppDataStore) -> Result<(), VaultError> {
        if self.is_key_zeroized() {
            return Err(VaultError::WeakKey);
        }
        validate_app_id(app_id)?;
        if data.app_id != app_id {
            return Err(VaultError::TamperDetected {
                artifact: format!("{app_id}/data.enc"),
                reason: format!(
                    "refusing to write data store belonging to '{}'",
                    data.app_id
                ),
            });
        }
        let app_dir = self.app_dir(app_id)?;
        if !confined_path_exists(&self.root_dir, &app_dir.join("bundle.enc"))? {
            return Err(VaultError::AppNotFound {
                app_id: app_id.to_string(),
            });
        }
        let plaintext = Zeroizing::new(serde_json::to_vec(data)?);
        let ciphertext = self.encrypt_bytes(app_id, "data", &plaintext)?;
        atomic_write_file_confined(&self.root_dir, &app_dir.join("data.enc"), &ciphertext)?;
        Ok(())
    }

    /// Selectively delete a record matching `record_id` (checking `"record_id"` and `"id"` fields)
    /// across `data.enc` collections for `app_id`, zeroize plaintext buffers, and atomically
    /// re-encrypt `data.enc` with a fresh random 96-bit nonce and incremented revision.
    ///
    /// Returns `Ok(true)` if a matching record was found and removed, `Ok(false)` if absent.
    pub fn delete_record_by_id(&self, app_id: &str, record_id: &str) -> Result<bool, VaultError> {
        validate_app_id(app_id)?;
        validate_record_id(record_id)?;

        let mut store = self.load_data(app_id)?;
        let mut removed = false;
        for records in store.records.values_mut() {
            let before = records.len();
            records.retain(|entry| {
                let matches = entry.get("record_id").and_then(serde_json::Value::as_str)
                    == Some(record_id)
                    || entry.get("id").and_then(serde_json::Value::as_str) == Some(record_id);
                !matches
            });
            if records.len() < before {
                removed = true;
            }
        }

        if !removed {
            return Ok(false);
        }

        store.revision = store.revision.saturating_add(1);
        let plaintext = Zeroizing::new(serde_json::to_vec(&store)?);
        let ciphertext = self.encrypt_bytes(app_id, "data", &plaintext)?;
        let app_dir = self.app_dir(app_id)?;
        atomic_write_file_confined(&self.root_dir, &app_dir.join("data.enc"), &ciphertext)?;
        Ok(true)
    }

    /// Atomically restore a Micro-App's `bundle.enc` and `data.enc` from an authenticated
    /// workspace commit checkpoint, preserving the active bundle as an immutable snapshot if its
    /// version differs.
    ///
    /// Unlike [`Self::save_bundle`], this permits rolling back to an earlier bundle version
    /// captured in an immutable [`crate::workspace_scm::WorkspaceCommit`].
    pub(crate) fn restore_checkpoint_bundle_and_data(
        &self,
        envelope: &StoredBundleEnvelope,
        data: &MicroAppDataStore,
    ) -> Result<(), VaultError> {
        if self.is_key_zeroized() {
            return Err(VaultError::WeakKey);
        }
        let app_id = &envelope.bundle.id;
        validate_app_id(app_id)?;
        if crate::medical_templates::is_ephemeral_only_app_id(app_id)
            || crate::medical_templates::is_ephemeral_only_app_id(&data.app_id)
        {
            return Err(VaultError::TamperDetected {
                artifact: format!("{app_id}/checkpoint"),
                reason: format!(
                    "refusing to restore ephemeral-only app '{app_id}' from SCM checkpoint"
                ),
            });
        }
        if data.app_id != *app_id {
            return Err(VaultError::TamperDetected {
                artifact: format!("{app_id}/checkpoint"),
                reason: format!(
                    "checkpoint data app_id '{}' does not match bundle app_id '{app_id}'",
                    data.app_id
                ),
            });
        }
        verify_envelope_integrity(app_id, envelope, "checkpoint/bundle")?;

        let bundle_plain = Zeroizing::new(serde_json::to_vec(envelope)?);
        let bundle_cipher = self.encrypt_bytes(app_id, "bundle", &bundle_plain)?;
        let data_plain = Zeroizing::new(serde_json::to_vec(data)?);
        let data_cipher = self.encrypt_bytes(app_id, "data", &data_plain)?;

        let app_dir = self.app_dir(app_id)?;
        let snapshots_dir = app_dir.join("snapshots");
        ensure_private_dir_confined(&self.root_dir, &app_dir)?;
        ensure_private_dir_confined(&self.root_dir, &snapshots_dir)?;

        let bundle_path = app_dir.join("bundle.enc");
        if confined_path_exists(&self.root_dir, &bundle_path)? {
            if let Ok(current) = self.load_bundle_envelope(app_id) {
                if current.version != envelope.version {
                    self.write_immutable_snapshot(app_id, &current)?;
                }
            }
        }

        atomic_write_file_confined(&self.root_dir, &bundle_path, &bundle_cipher)?;
        atomic_write_file_confined(&self.root_dir, &app_dir.join("data.enc"), &data_cipher)?;
        Ok(())
    }

    /// Cryptographically wipe all encrypted Micro-App bundles, data files, immutable
    /// snapshots, encrypted workspaces, and temporary files under the vault's `apps/` and
    /// `workspaces/` trees and `.enc`/`.tmp.*` artifacts in `root_dir`, sync directories,
    /// unlink the subtrees, and zeroize the in-memory 32-byte key.
    ///
    /// Idempotent on empty or already-wiped vaults. Does not touch unrelated non-vault
    /// files directly in `root_dir` (e.g., platform simulator key markers).
    pub fn cryptographic_wipe_all(&mut self) -> Result<WipeReceipt, VaultError> {
        let mut files_wiped = 0usize;
        let mut dirs_removed = 0usize;

        let apps_dir = self.root_dir.join("apps");
        if apps_dir.exists() || apps_dir.symlink_metadata().is_ok() {
            let (f, d) = wipe_tree_recursive(&apps_dir)?;
            files_wiped = files_wiped.saturating_add(f);
            dirs_removed = dirs_removed.saturating_add(d);
        }

        let workspaces_dir = self.root_dir.join("workspaces");
        if workspaces_dir.exists() || workspaces_dir.symlink_metadata().is_ok() {
            let (f, d) = wipe_tree_recursive(&workspaces_dir)?;
            files_wiped = files_wiped.saturating_add(f);
            dirs_removed = dirs_removed.saturating_add(d);
        }

        let exports_dir = self.root_dir.join("exports");
        if exports_dir.exists() || exports_dir.symlink_metadata().is_ok() {
            let (f, d) = wipe_tree_recursive(&exports_dir)?;
            files_wiped = files_wiped.saturating_add(f);
            dirs_removed = dirs_removed.saturating_add(d);
        }

        let identity_dir = self.root_dir.join("identity");
        if identity_dir.exists() || identity_dir.symlink_metadata().is_ok() {
            let (f, d) = wipe_tree_recursive(&identity_dir)?;
            files_wiped = files_wiped.saturating_add(f);
            dirs_removed = dirs_removed.saturating_add(d);
        }

        let triggers_dir = self.root_dir.join("triggers");
        if triggers_dir.exists() || triggers_dir.symlink_metadata().is_ok() {
            let (f, d) = wipe_tree_recursive(&triggers_dir)?;
            files_wiped = files_wiped.saturating_add(f);
            dirs_removed = dirs_removed.saturating_add(d);
        }

        let prefs_dir = self.root_dir.join("prefs");
        if prefs_dir.exists() || prefs_dir.symlink_metadata().is_ok() {
            let (f, d) = wipe_tree_recursive(&prefs_dir)?;
            files_wiped = files_wiped.saturating_add(f);
            dirs_removed = dirs_removed.saturating_add(d);
        }

        if self.root_dir.exists() {
            let entries = fs::read_dir(&self.root_dir).map_err(|e| VaultError::Io {
                path: self.root_dir.display().to_string(),
                reason: e.to_string(),
            })?;
            for entry in entries {
                let entry = entry.map_err(|e| VaultError::Io {
                    path: self.root_dir.display().to_string(),
                    reason: e.to_string(),
                })?;
                let path = entry.path();
                let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if fname.ends_with(".enc") || fname.contains(".tmp.") {
                    wipe_single_path(&path)?;
                    files_wiped = files_wiped.saturating_add(1);
                }
            }
            #[cfg(unix)]
            if let Ok(dir) = File::open(&self.root_dir) {
                let _ = dir.sync_all();
            }
        }

        (*self.key).zeroize();
        Ok(WipeReceipt {
            files_wiped,
            dirs_removed,
            key_zeroized: self.is_key_zeroized(),
        })
    }

    /// Validate a record against the Micro-App's SWL guardrails and append it atomically
    /// to `data.enc`.
    pub fn append_record(
        &self,
        app_id: &str,
        collection: &str,
        record: serde_json::Value,
    ) -> Result<MicroAppDataStore, VaultError> {
        let bundle = self.load_bundle(app_id)?;
        let mut store = self.load_data(app_id)?;
        let existing_len = store.records.get(collection).map_or(0, Vec::len);
        let obj = record.as_object().ok_or_else(|| {
            VaultError::InvalidAppId(MicroAppError::InvalidField {
                field: "record".to_string(),
                reason: "record must be a JSON object".to_string(),
            })
        })?;
        evaluate_guardrails(&bundle.swl_workflow, collection, obj, existing_len)?;
        store
            .records
            .entry(collection.to_string())
            .or_default()
            .push(record);
        store.revision = store.revision.saturating_add(1);
        self.save_data(app_id, &store)?;
        Ok(store)
    }

    /// List sorted valid Micro-App identifiers persisted in the vault.
    pub fn list_app_ids(&self) -> Result<Vec<String>, VaultError> {
        let apps_dir = self.root_dir.join("apps");
        if !confined_path_exists(&self.root_dir, &apps_dir)? {
            return Ok(Vec::new());
        }
        let entries = read_dir_confined(&self.root_dir, &apps_dir)?;
        let mut ids = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|e| VaultError::Io {
                path: apps_dir.display().to_string(),
                reason: e.to_string(),
            })?;
            let name = entry.file_name();
            if let Some(name_str) = name.to_str() {
                if validate_app_id(name_str).is_ok()
                    && confined_path_exists(&self.root_dir, &entry.path().join("bundle.enc"))?
                {
                    ids.push(name_str.to_string());
                }
            }
        }
        ids.sort();
        Ok(ids)
    }

    /// List summaries for all installed Micro-Apps in the vault.
    pub fn list_summaries(&self) -> Result<Vec<MicroAppSummary>, VaultError> {
        let mut out = Vec::new();
        for app_id in self.list_app_ids()? {
            let bundle = self.load_bundle(&app_id)?;
            let snapshot_versions = self.list_snapshot_versions(&app_id)?;
            let (nodes, depth) = measure_ui_tree(&bundle.ui_tree);
            let mut ui_stats = BTreeMap::new();
            ui_stats.insert("nodes".to_string(), nodes);
            ui_stats.insert("depth".to_string(), depth);
            out.push(MicroAppSummary {
                id: bundle.id,
                title: bundle.title,
                version: bundle.version,
                description: bundle.description,
                accent_hex: bundle.accent_hex,
                created_by_model: bundle.created_by_model,
                kv_precision: bundle.kv_precision,
                snapshot_versions,
                ui_stats,
            });
        }
        Ok(out)
    }

    /// List available immutable rollback snapshot versions (ascending) for `app_id`.
    pub fn list_snapshot_versions(&self, app_id: &str) -> Result<Vec<u64>, VaultError> {
        validate_app_id(app_id)?;
        let snap_dir = self.app_dir(app_id)?.join("snapshots");
        if !confined_path_exists(&self.root_dir, &snap_dir)? {
            return Ok(Vec::new());
        }
        let entries = read_dir_confined(&self.root_dir, &snap_dir)?;
        let mut versions = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|e| VaultError::Io {
                path: snap_dir.display().to_string(),
                reason: e.to_string(),
            })?;
            if let Some(fname) = entry.file_name().to_str() {
                if let Some(stem) = fname.strip_prefix('v').and_then(|s| s.strip_suffix(".enc")) {
                    if let Ok(v) = stem.parse::<u64>() {
                        verify_confined_path_no_symlinks(&self.root_dir, &entry.path(), false)?;
                        versions.push(v);
                    }
                }
            }
        }
        versions.sort_unstable();
        Ok(versions)
    }

    /// Atomically roll back `app_id` to the exact previous known-good snapshot version.
    ///
    /// If the current `bundle.enc` is intact, chooses the highest snapshot version strictly
    /// less than the active version (and archives the active version first if not already
    /// snapshotted). If `bundle.enc` was corrupted or missing, recovers from the highest
    /// intact snapshot version.
    pub fn rollback_latest(&self, app_id: &str) -> Result<MicroAppBundle, VaultError> {
        validate_app_id(app_id)?;
        let versions = self.list_snapshot_versions(app_id)?;
        if versions.is_empty() {
            return Err(VaultError::NoSnapshotAvailable {
                app_id: app_id.to_string(),
            });
        }

        let target_version = match self.load_bundle_envelope(app_id) {
            Ok(current) => versions
                .iter()
                .copied()
                .rev()
                .find(|&v| v < current.version)
                .ok_or_else(|| VaultError::NoSnapshotAvailable {
                    app_id: app_id.to_string(),
                })?,
            Err(VaultError::AppNotFound { .. }) => {
                return Err(VaultError::AppNotFound {
                    app_id: app_id.to_string(),
                });
            }
            Err(_) => {
                // Active bundle is corrupted; attempt recovery from latest intact snapshot.
                *versions
                    .last()
                    .ok_or_else(|| VaultError::NoSnapshotAvailable {
                        app_id: app_id.to_string(),
                    })?
            }
        };

        self.rollback_to_version(app_id, target_version)
    }

    /// Atomically roll back `app_id` to a specific immutable snapshot `version`.
    ///
    /// Decrypts and verifies the target snapshot BEFORE touching `bundle.enc`. If the
    /// snapshot is missing or tampered, `bundle.enc` remains untouched.
    pub fn rollback_to_version(
        &self,
        app_id: &str,
        version: u64,
    ) -> Result<MicroAppBundle, VaultError> {
        validate_app_id(app_id)?;
        let app_dir = self.app_dir(app_id)?;
        let snap_path = app_dir.join("snapshots").join(format!("v{version}.enc"));
        if !confined_path_exists(&self.root_dir, &snap_path)? {
            return Err(VaultError::SnapshotNotFound {
                app_id: app_id.to_string(),
                version,
            });
        }

        let snap_artifact = format!("{app_id}/snapshots/v{version}.enc");
        let raw = read_regular_file_confined(&self.root_dir, &snap_path)?;
        let plaintext =
            Zeroizing::new(self.decrypt_bytes(app_id, "snapshot", &raw, &snap_artifact)?);
        let env: StoredBundleEnvelope =
            serde_json::from_slice(&plaintext).map_err(|e| VaultError::TamperDetected {
                artifact: snap_artifact.clone(),
                reason: format!("corrupt snapshot JSON: {e}"),
            })?;
        verify_envelope_integrity(app_id, &env, &snap_artifact)?;
        if env.version != version {
            return Err(VaultError::TamperDetected {
                artifact: snap_artifact,
                reason: format!(
                    "snapshot filename v{version} disagrees with inner version {}",
                    env.version
                ),
            });
        }

        // Preserve current intact bundle as an immutable snapshot before rolling back,
        // enabling non-destructive forward/backward navigation across versions.
        if let Ok(current) = self.load_bundle_envelope(app_id) {
            if current.version != version {
                self.write_immutable_snapshot(app_id, &current)?;
            }
        }

        // Re-encrypt with a fresh 96-bit nonce bound to the "bundle" AAD and swap atomically.
        let restored_plain = Zeroizing::new(serde_json::to_vec(&env)?);
        let restored_cipher = self.encrypt_bytes(app_id, "bundle", &restored_plain)?;
        atomic_write_file_confined(
            &self.root_dir,
            &app_dir.join("bundle.enc"),
            &restored_cipher,
        )?;

        Ok(env.bundle)
    }

    /// Delete an installed Micro-App and its snapshots from the encrypted vault.
    pub fn delete_app(&self, app_id: &str) -> Result<(), VaultError> {
        validate_app_id(app_id)?;
        let app_dir = self.app_dir(app_id)?;
        if !confined_path_exists(&self.root_dir, &app_dir)? {
            return Err(VaultError::AppNotFound {
                app_id: app_id.to_string(),
            });
        }
        verify_confined_path_no_symlinks(&self.root_dir, &app_dir, false)?;
        fs::remove_dir_all(&app_dir).map_err(|e| VaultError::Io {
            path: app_dir.display().to_string(),
            reason: e.to_string(),
        })
    }

    fn write_immutable_snapshot(
        &self,
        app_id: &str,
        envelope: &StoredBundleEnvelope,
    ) -> Result<(), VaultError> {
        if self.is_key_zeroized() {
            return Err(VaultError::WeakKey);
        }
        let snap_dir = self.app_dir(app_id)?.join("snapshots");
        ensure_private_dir_confined(&self.root_dir, &snap_dir)?;
        let snap_path = snap_dir.join(format!("v{}.enc", envelope.version));
        if confined_path_exists(&self.root_dir, &snap_path)? {
            // Immutable: never overwrite an existing versioned snapshot.
            return Ok(());
        }
        let plaintext = Zeroizing::new(serde_json::to_vec(envelope)?);
        let ciphertext = self.encrypt_bytes(app_id, "snapshot", &plaintext)?;
        atomic_write_file_confined(&self.root_dir, &snap_path, &ciphertext)?;
        Ok(())
    }

    pub(crate) fn encrypt_scoped_bytes(
        &self,
        aad: &str,
        plaintext: &[u8],
    ) -> Result<Vec<u8>, VaultError> {
        if self.is_key_zeroized() {
            return Err(VaultError::WeakKey);
        }
        let cipher = Aes256Gcm::new((&*self.key).into());
        let mut nonce_bytes = [0u8; NONCE_LEN];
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

        let mut out = Vec::with_capacity(VAULT_MAGIC.len() + 1 + NONCE_LEN + ciphertext.len());
        out.extend_from_slice(VAULT_MAGIC);
        out.push(VAULT_FORMAT_VERSION);
        out.extend_from_slice(&nonce_bytes);
        out.extend_from_slice(&ciphertext);
        Ok(out)
    }

    pub(crate) fn decrypt_scoped_bytes(
        &self,
        aad: &str,
        blob: &[u8],
        artifact_label: &str,
    ) -> Result<Vec<u8>, VaultError> {
        if self.is_key_zeroized() {
            return Err(VaultError::WeakKey);
        }
        if blob.len() < MIN_BLOB_LEN {
            return Err(VaultError::TamperDetected {
                artifact: artifact_label.to_string(),
                reason: format!("encrypted blob too short ({} bytes)", blob.len()),
            });
        }
        if &blob[..4] != VAULT_MAGIC {
            return Err(VaultError::TamperDetected {
                artifact: artifact_label.to_string(),
                reason: "invalid vault magic header".to_string(),
            });
        }
        if blob[4] != VAULT_FORMAT_VERSION {
            return Err(VaultError::TamperDetected {
                artifact: artifact_label.to_string(),
                reason: format!("unsupported vault format version {}", blob[4]),
            });
        }

        let nonce = Nonce::from_slice(&blob[5..5 + NONCE_LEN]);
        let ciphertext = &blob[5 + NONCE_LEN..];

        let cipher = Aes256Gcm::new((&*self.key).into());
        cipher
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
            })
    }

    pub(crate) fn encrypt_bytes(
        &self,
        app_id: &str,
        artifact_kind: &str,
        plaintext: &[u8],
    ) -> Result<Vec<u8>, VaultError> {
        self.encrypt_scoped_bytes(&build_aad(app_id, artifact_kind), plaintext)
    }

    pub(crate) fn decrypt_bytes(
        &self,
        app_id: &str,
        artifact_kind: &str,
        blob: &[u8],
        artifact_label: &str,
    ) -> Result<Vec<u8>, VaultError> {
        self.decrypt_scoped_bytes(&build_aad(app_id, artifact_kind), blob, artifact_label)
    }
}

fn build_aad(app_id: &str, artifact_kind: &str) -> String {
    format!("selfware-mobile:v1:{app_id}:{artifact_kind}")
}

fn build_envelope(bundle: &MicroAppBundle) -> Result<StoredBundleEnvelope, VaultError> {
    let manifest_swl = serialize_swl_manifest(bundle);
    let ui_json = serde_json::to_value(&bundle.ui_tree)?;
    let bundle_bytes = serde_json::to_vec(bundle)?;
    let sha256_bundle = hex::encode(Sha256::digest(&bundle_bytes));
    Ok(StoredBundleEnvelope {
        schema_version: BUNDLE_ENVELOPE_SCHEMA_VERSION,
        version: bundle.version,
        manifest_swl,
        ui_json,
        bundle: bundle.clone(),
        sha256_bundle,
    })
}

fn verify_envelope_integrity(
    expected_app_id: &str,
    env: &StoredBundleEnvelope,
    artifact: &str,
) -> Result<(), VaultError> {
    if env.bundle.id != expected_app_id {
        return Err(VaultError::TamperDetected {
            artifact: artifact.to_string(),
            reason: format!(
                "bundle id '{}' does not match expected '{expected_app_id}'",
                env.bundle.id
            ),
        });
    }
    if env.version != env.bundle.version {
        return Err(VaultError::TamperDetected {
            artifact: artifact.to_string(),
            reason: format!(
                "envelope version {} disagrees with bundle version {}",
                env.version, env.bundle.version
            ),
        });
    }
    let bundle_bytes = serde_json::to_vec(&env.bundle)?;
    let actual_sha = hex::encode(Sha256::digest(&bundle_bytes));
    if actual_sha != env.sha256_bundle {
        return Err(VaultError::TamperDetected {
            artifact: artifact.to_string(),
            reason: "inner SHA-256 digest mismatch".to_string(),
        });
    }
    Ok(())
}

/// Verify that `target` is lexically confined beneath `root_dir` and that neither `root_dir`
/// itself nor any existing component from `root_dir` down to `target` is a symlink.
///
/// Crucially, ancestors *above* `root_dir` (such as `/var` -> `/private/var` on macOS) are
/// never walked so temporary vault roots on macOS work while all vault subdirectories and
/// files beneath `root_dir` remain strictly symlink-free.
pub(crate) fn verify_confined_path_no_symlinks(
    root_dir: &Path,
    target: &Path,
    allow_missing_tail: bool,
) -> Result<(), VaultError> {
    let rel = target.strip_prefix(root_dir).map_err(|_| VaultError::Io {
        path: target.display().to_string(),
        reason: "target path escapes vault root directory".to_string(),
    })?;

    match fs::symlink_metadata(root_dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                return Err(VaultError::Io {
                    path: root_dir.display().to_string(),
                    reason: "refusing to use symlinked or non-directory vault root".to_string(),
                });
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if allow_missing_tail {
                return Ok(());
            }
            return Err(VaultError::Io {
                path: root_dir.display().to_string(),
                reason: e.to_string(),
            });
        }
        Err(e) => {
            return Err(VaultError::Io {
                path: root_dir.display().to_string(),
                reason: e.to_string(),
            });
        }
    }

    let components: Vec<std::path::Component<'_>> = rel.components().collect();
    let mut cur = root_dir.to_path_buf();
    for (idx, comp) in components.iter().enumerate() {
        match comp {
            std::path::Component::Normal(part) => cur.push(part),
            _ => {
                return Err(VaultError::Io {
                    path: target.display().to_string(),
                    reason: "refusing non-normal path component inside vault".to_string(),
                });
            }
        }
        let is_last = idx + 1 == components.len();
        match fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(VaultError::Io {
                        path: cur.display().to_string(),
                        reason: "refusing to traverse or access symlinked vault path".to_string(),
                    });
                }
                if !is_last && !meta.file_type().is_dir() {
                    return Err(VaultError::Io {
                        path: cur.display().to_string(),
                        reason: "expected directory component inside vault".to_string(),
                    });
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if allow_missing_tail {
                    break;
                }
                return Err(VaultError::Io {
                    path: cur.display().to_string(),
                    reason: e.to_string(),
                });
            }
            Err(e) => {
                return Err(VaultError::Io {
                    path: cur.display().to_string(),
                    reason: e.to_string(),
                });
            }
        }
    }
    Ok(())
}

/// Check whether `target` exists inside `root_dir`, rejecting any symlink at `root_dir` or at
/// any component (intermediate or leaf) along `target`.
pub(crate) fn confined_path_exists(root_dir: &Path, target: &Path) -> Result<bool, VaultError> {
    let rel = target.strip_prefix(root_dir).map_err(|_| VaultError::Io {
        path: target.display().to_string(),
        reason: "target path escapes vault root directory".to_string(),
    })?;

    match fs::symlink_metadata(root_dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                return Err(VaultError::Io {
                    path: root_dir.display().to_string(),
                    reason: "refusing to use symlinked or non-directory vault root".to_string(),
                });
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => {
            return Err(VaultError::Io {
                path: root_dir.display().to_string(),
                reason: e.to_string(),
            });
        }
    }

    let components: Vec<std::path::Component<'_>> = rel.components().collect();
    let mut cur = root_dir.to_path_buf();
    for (idx, comp) in components.iter().enumerate() {
        match comp {
            std::path::Component::Normal(part) => cur.push(part),
            _ => {
                return Err(VaultError::Io {
                    path: target.display().to_string(),
                    reason: "refusing non-normal path component inside vault".to_string(),
                });
            }
        }
        let is_last = idx + 1 == components.len();
        match fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(VaultError::Io {
                        path: cur.display().to_string(),
                        reason: "refusing to traverse or access symlinked vault path".to_string(),
                    });
                }
                if !is_last && !meta.file_type().is_dir() {
                    return Err(VaultError::Io {
                        path: cur.display().to_string(),
                        reason: "expected directory component inside vault".to_string(),
                    });
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(e) => {
                return Err(VaultError::Io {
                    path: cur.display().to_string(),
                    reason: e.to_string(),
                });
            }
        }
    }
    Ok(true)
}

pub(crate) fn ensure_private_dir_confined(root_dir: &Path, dir: &Path) -> Result<(), VaultError> {
    verify_confined_path_no_symlinks(root_dir, dir, true)?;
    let rel = dir.strip_prefix(root_dir).map_err(|_| VaultError::Io {
        path: dir.display().to_string(),
        reason: "directory escapes vault root directory".to_string(),
    })?;

    match fs::symlink_metadata(root_dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                return Err(VaultError::Io {
                    path: root_dir.display().to_string(),
                    reason: "refusing to use symlinked or non-directory vault root".to_string(),
                });
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir_all(root_dir).map_err(|err| VaultError::Io {
                path: root_dir.display().to_string(),
                reason: err.to_string(),
            })?;
            let meta = fs::symlink_metadata(root_dir).map_err(|err| VaultError::Io {
                path: root_dir.display().to_string(),
                reason: err.to_string(),
            })?;
            if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                return Err(VaultError::Io {
                    path: root_dir.display().to_string(),
                    reason: "vault root resolved to a symlink or non-directory".to_string(),
                });
            }
        }
        Err(e) => {
            return Err(VaultError::Io {
                path: root_dir.display().to_string(),
                reason: e.to_string(),
            });
        }
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(root_dir, fs::Permissions::from_mode(0o700));
    }

    let mut cur = root_dir.to_path_buf();
    for comp in rel.components() {
        match comp {
            std::path::Component::Normal(part) => cur.push(part),
            _ => {
                return Err(VaultError::Io {
                    path: dir.display().to_string(),
                    reason: "refusing non-normal path component inside vault".to_string(),
                });
            }
        }
        match fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                    return Err(VaultError::Io {
                        path: cur.display().to_string(),
                        reason: "refusing to use symlinked or non-directory vault path".to_string(),
                    });
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if let Err(create_err) = fs::create_dir(&cur) {
                    if create_err.kind() != std::io::ErrorKind::AlreadyExists {
                        return Err(VaultError::Io {
                            path: cur.display().to_string(),
                            reason: create_err.to_string(),
                        });
                    }
                }
                let meta = fs::symlink_metadata(&cur).map_err(|err| VaultError::Io {
                    path: cur.display().to_string(),
                    reason: err.to_string(),
                })?;
                if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                    return Err(VaultError::Io {
                        path: cur.display().to_string(),
                        reason: "vault directory path resolved to a symlink or non-directory"
                            .to_string(),
                    });
                }
            }
            Err(e) => {
                return Err(VaultError::Io {
                    path: cur.display().to_string(),
                    reason: e.to_string(),
                });
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&cur, fs::Permissions::from_mode(0o700));
        }
    }

    verify_confined_path_no_symlinks(root_dir, dir, false)?;
    Ok(())
}

pub(crate) fn read_regular_file_confined(
    root_dir: &Path,
    path: &Path,
) -> Result<Vec<u8>, VaultError> {
    verify_confined_path_no_symlinks(root_dir, path, false)?;
    read_regular_file(path)
}

pub(crate) fn atomic_write_file_confined(
    root_dir: &Path,
    target: &Path,
    bytes: &[u8],
) -> Result<(), VaultError> {
    let parent = target.parent().ok_or_else(|| VaultError::Io {
        path: target.display().to_string(),
        reason: "target file has no parent directory".to_string(),
    })?;
    verify_confined_path_no_symlinks(root_dir, parent, false)?;
    let parent_meta = fs::symlink_metadata(parent).map_err(|e| VaultError::Io {
        path: parent.display().to_string(),
        reason: e.to_string(),
    })?;
    if parent_meta.file_type().is_symlink() || !parent_meta.file_type().is_dir() {
        return Err(VaultError::Io {
            path: parent.display().to_string(),
            reason: "vault parent directory is a symlink or non-directory".to_string(),
        });
    }
    if let Ok(target_meta) = fs::symlink_metadata(target) {
        if target_meta.file_type().is_symlink() || target_meta.file_type().is_dir() {
            return Err(VaultError::Io {
                path: target.display().to_string(),
                reason: "refusing to overwrite symlinked or directory vault target".to_string(),
            });
        }
    }
    atomic_write_file(target, bytes)
}

pub(crate) fn read_dir_confined(root_dir: &Path, dir: &Path) -> Result<fs::ReadDir, VaultError> {
    verify_confined_path_no_symlinks(root_dir, dir, false)?;
    let meta = fs::symlink_metadata(dir).map_err(|e| VaultError::Io {
        path: dir.display().to_string(),
        reason: e.to_string(),
    })?;
    if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
        return Err(VaultError::Io {
            path: dir.display().to_string(),
            reason: "refusing to list symlinked or non-directory vault path".to_string(),
        });
    }
    fs::read_dir(dir).map_err(|e| VaultError::Io {
        path: dir.display().to_string(),
        reason: e.to_string(),
    })
}

fn read_regular_file(path: &Path) -> Result<Vec<u8>, VaultError> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW);
    }

    let file = opts.open(path).map_err(|e| VaultError::Io {
        path: path.display().to_string(),
        reason: e.to_string(),
    })?;
    let meta = file.metadata().map_err(|e| VaultError::Io {
        path: path.display().to_string(),
        reason: e.to_string(),
    })?;
    if !meta.file_type().is_file() {
        return Err(VaultError::Io {
            path: path.display().to_string(),
            reason: "refusing to read non-regular or symlinked vault file".to_string(),
        });
    }
    if meta.len() > MAX_VAULT_FILE_BYTES {
        return Err(VaultError::TamperDetected {
            artifact: path.display().to_string(),
            reason: format!(
                "vault file exceeds safety cap ({} > {MAX_VAULT_FILE_BYTES} bytes)",
                meta.len()
            ),
        });
    }

    let mut data = Vec::with_capacity(meta.len() as usize);
    file.take(MAX_VAULT_FILE_BYTES + 1)
        .read_to_end(&mut data)
        .map_err(|e| VaultError::Io {
            path: path.display().to_string(),
            reason: e.to_string(),
        })?;
    if data.len() as u64 > MAX_VAULT_FILE_BYTES {
        return Err(VaultError::TamperDetected {
            artifact: path.display().to_string(),
            reason: "vault file grew past safety cap during read".to_string(),
        });
    }
    Ok(data)
}

fn atomic_write_file(target: &Path, bytes: &[u8]) -> Result<(), VaultError> {
    let parent = target.parent().ok_or_else(|| VaultError::Io {
        path: target.display().to_string(),
        reason: "target file has no parent directory".to_string(),
    })?;
    let file_name = target
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| VaultError::Io {
            path: target.display().to_string(),
            reason: "invalid target filename".to_string(),
        })?;

    let mut suffix_bytes = [0u8; 8];
    rand::rng().fill_bytes(&mut suffix_bytes);
    let tmp_path = parent.join(format!(".{file_name}.tmp.{}", hex::encode(suffix_bytes)));

    let write_res = (|| -> Result<(), VaultError> {
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
            opts.custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW);
        }
        let mut file = opts.open(&tmp_path).map_err(|e| VaultError::Io {
            path: tmp_path.display().to_string(),
            reason: e.to_string(),
        })?;
        file.write_all(bytes).map_err(|e| VaultError::Io {
            path: tmp_path.display().to_string(),
            reason: e.to_string(),
        })?;
        file.flush().map_err(|e| VaultError::Io {
            path: tmp_path.display().to_string(),
            reason: e.to_string(),
        })?;
        file.sync_all().map_err(|e| VaultError::Io {
            path: tmp_path.display().to_string(),
            reason: e.to_string(),
        })?;
        drop(file);

        fs::rename(&tmp_path, target).map_err(|e| VaultError::Io {
            path: target.display().to_string(),
            reason: e.to_string(),
        })?;

        #[cfg(unix)]
        {
            if let Ok(dir) = File::open(parent) {
                let _ = dir.sync_all();
            }
        }
        Ok(())
    })();

    if write_res.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    write_res
}

fn validate_record_id(record_id: &str) -> Result<(), VaultError> {
    let trimmed = record_id.trim();
    if trimmed.is_empty()
        || trimmed != record_id
        || record_id.len() > 128
        || record_id.contains('\0')
        || record_id.contains('/')
        || record_id.contains('\\')
        || record_id.contains("..")
    {
        return Err(VaultError::InvalidAppId(MicroAppError::InvalidField {
            field: "record_id".to_string(),
            reason: "record_id must be non-empty, <= 128 chars, and free of path traversal tokens"
                .to_string(),
        }));
    }
    Ok(())
}

fn wipe_single_path(path: &Path) -> Result<(), VaultError> {
    let meta = fs::symlink_metadata(path).map_err(|e| VaultError::Io {
        path: path.display().to_string(),
        reason: e.to_string(),
    })?;
    if meta.file_type().is_symlink() {
        fs::remove_file(path).map_err(|e| VaultError::Io {
            path: path.display().to_string(),
            reason: e.to_string(),
        })?;
        return Ok(());
    }
    if meta.file_type().is_file() {
        let file_len = meta.len();
        if file_len > 0 {
            let mut opts = OpenOptions::new();
            opts.write(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW);
            }
            let mut f = opts.open(path).map_err(|e| VaultError::Io {
                path: path.display().to_string(),
                reason: e.to_string(),
            })?;
            let zeros = [0u8; 64 * 1024];
            let mut remaining = file_len;
            while remaining > 0 {
                let chunk = (remaining as usize).min(zeros.len());
                f.write_all(&zeros[..chunk]).map_err(|e| VaultError::Io {
                    path: path.display().to_string(),
                    reason: e.to_string(),
                })?;
                remaining -= chunk as u64;
            }
            f.flush().map_err(|e| VaultError::Io {
                path: path.display().to_string(),
                reason: e.to_string(),
            })?;
            f.sync_all().map_err(|e| VaultError::Io {
                path: path.display().to_string(),
                reason: e.to_string(),
            })?;
        }
        fs::remove_file(path).map_err(|e| VaultError::Io {
            path: path.display().to_string(),
            reason: e.to_string(),
        })?;
    }
    Ok(())
}

pub(crate) fn wipe_tree_recursive(dir: &Path) -> Result<(usize, usize), VaultError> {
    let meta = fs::symlink_metadata(dir).map_err(|e| VaultError::Io {
        path: dir.display().to_string(),
        reason: e.to_string(),
    })?;
    if meta.file_type().is_symlink() || meta.file_type().is_file() {
        wipe_single_path(dir)?;
        return Ok((1, 0));
    }

    let mut files_wiped = 0usize;
    let mut dirs_removed = 0usize;
    let entries = fs::read_dir(dir).map_err(|e| VaultError::Io {
        path: dir.display().to_string(),
        reason: e.to_string(),
    })?;
    for entry in entries {
        let entry = entry.map_err(|e| VaultError::Io {
            path: dir.display().to_string(),
            reason: e.to_string(),
        })?;
        let path = entry.path();
        let entry_meta = fs::symlink_metadata(&path).map_err(|e| VaultError::Io {
            path: path.display().to_string(),
            reason: e.to_string(),
        })?;
        if entry_meta.file_type().is_dir() {
            let (f, d) = wipe_tree_recursive(&path)?;
            files_wiped = files_wiped.saturating_add(f);
            dirs_removed = dirs_removed.saturating_add(d);
        } else {
            wipe_single_path(&path)?;
            files_wiped = files_wiped.saturating_add(1);
        }
    }

    #[cfg(unix)]
    if let Ok(d) = File::open(dir) {
        let _ = d.sync_all();
    }

    fs::remove_dir(dir).map_err(|e| VaultError::Io {
        path: dir.display().to_string(),
        reason: e.to_string(),
    })?;
    dirs_removed = dirs_removed.saturating_add(1);
    Ok((files_wiped, dirs_removed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voice_router::{synthesize_micro_app, TIER2_BUILDER_MODEL_ID};
    use serde_json::json;

    struct VaultTempDir(PathBuf);

    impl VaultTempDir {
        fn new(prefix: &str) -> Self {
            let mut rnd = [0u8; 8];
            rand::rng().fill_bytes(&mut rnd);
            let path = std::env::temp_dir().join(format!(
                "selfware_vault_test_{prefix}_{}_{}",
                std::process::id(),
                hex::encode(rnd)
            ));
            fs::create_dir_all(&path).expect("create temp dir");
            Self(path)
        }
    }

    impl Drop for VaultTempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn delete_record_by_id_reencrypts_with_fresh_nonce_and_rejects_traversal() {
        let tmp = VaultTempDir::new("del_rec");
        let key = EncryptedVault::generate_device_key();
        let vault = EncryptedVault::open_with_zeroizing_key(&tmp.0, key).expect("open vault");
        let mut bundle =
            synthesize_micro_app("Build a symptom tracker", None, TIER2_BUILDER_MODEL_ID);
        bundle.id = "health_notes_test".to_string();
        vault
            .save_bundle(&bundle, PrivacyMode::SovereignDeviceOnly)
            .expect("save bundle");

        let mut store = vault.load_data(&bundle.id).expect("load data");
        store.records.insert(
            "timeline".to_string(),
            vec![
                json!({ "record_id": "rec_001", "note": "HEADACHE_DELETE_TARGET" }),
                json!({ "record_id": "rec_002", "note": "KEPT_ENTRY_002" }),
            ],
        );
        vault.save_data(&bundle.id, &store).expect("save records");

        let data_path = vault.app_dir(&bundle.id).unwrap().join("data.enc");
        let before_blob = fs::read(&data_path).expect("read before data.enc");

        assert!(vault
            .delete_record_by_id(&bundle.id, "rec_001")
            .expect("delete existing record"));
        let after_blob = fs::read(&data_path).expect("read after data.enc");
        assert_ne!(
            &before_blob[5..17],
            &after_blob[5..17],
            "re-encryption must use a fresh random 96-bit nonce"
        );

        assert!(!vault
            .delete_record_by_id(&bundle.id, "rec_001")
            .expect("second delete returns false"));

        let loaded = vault.load_data(&bundle.id).expect("reload");
        assert_eq!(loaded.records["timeline"].len(), 1);
        assert_eq!(loaded.records["timeline"][0]["record_id"], "rec_002");

        for bad in ["", " ", "../rec_002", "a/b", "a\\b", "rec\0x"] {
            assert!(vault.delete_record_by_id(&bundle.id, bad).is_err());
        }
    }

    #[test]
    fn cryptographic_wipe_all_overwrites_unlinks_zeroes_key_and_is_idempotent() {
        let tmp = VaultTempDir::new("wipe_all");
        let key = EncryptedVault::generate_device_key();
        let mut vault = EncryptedVault::open_with_zeroizing_key(&tmp.0, key).expect("open vault");
        let mut b1 = synthesize_micro_app("Build a symptom tracker", None, TIER2_BUILDER_MODEL_ID);
        b1.id = "wipe_test_app".to_string();
        vault
            .save_bundle(&b1, PrivacyMode::SovereignDeviceOnly)
            .expect("save v1");
        let mut b2 = b1.clone();
        b2.version = 2;
        vault
            .save_bundle(&b2, PrivacyMode::SovereignDeviceOnly)
            .expect("save v2 snapshot");

        let receipt = vault.cryptographic_wipe_all().expect("wipe all");
        assert!(receipt.key_zeroized);
        assert!(receipt.files_wiped >= 3); // bundle.enc, data.enc, snapshots/v1.enc
        assert!(receipt.dirs_removed >= 2);
        assert!(vault.is_key_zeroized());
        assert!(!tmp.0.join("apps").exists());

        // Zeroized key must fail closed on crypto operations.
        assert!(matches!(
            vault.encrypt_bytes("wipe_test_app", "data", b"secret"),
            Err(VaultError::WeakKey)
        ));
        assert!(matches!(
            vault.decrypt_bytes("wipe_test_app", "data", &[0u8; 40], "data.enc"),
            Err(VaultError::WeakKey)
        ));

        // Second wipe is idempotent.
        let receipt2 = vault.cryptographic_wipe_all().expect("second wipe");
        assert!(receipt2.key_zeroized);
        assert_eq!(receipt2.files_wiped, 0);

        // Rekeying with all-zero fails; valid key succeeds.
        assert!(matches!(
            vault.rekey_after_wipe(Zeroizing::new([0u8; 32])),
            Err(VaultError::WeakKey)
        ));
        let fresh = EncryptedVault::generate_device_key();
        vault.rekey_after_wipe(fresh).expect("rekey after wipe");
        assert!(!vault.is_key_zeroized());
        assert!(tmp.0.join("apps").exists());
    }

    #[test]
    fn save_bundle_and_save_data_after_wipe_leave_zero_directories() {
        let tmp = VaultTempDir::new("post_wipe_no_mkdir");
        let key = EncryptedVault::generate_device_key();
        let mut vault = EncryptedVault::open_with_zeroizing_key(&tmp.0, key).expect("open vault");
        let mut bundle =
            synthesize_micro_app("Build a symptom tracker", None, TIER2_BUILDER_MODEL_ID);
        bundle.id = "post_wipe_app".to_string();

        vault.cryptographic_wipe_all().expect("wipe all");
        assert!(vault.is_key_zeroized());
        assert!(!tmp.0.join("apps").exists());

        assert!(matches!(
            vault.save_bundle(&bundle, PrivacyMode::SovereignDeviceOnly),
            Err(VaultError::WeakKey)
        ));
        assert!(
            !tmp.0.join("apps").join(&bundle.id).exists(),
            "save_bundle on zeroized vault must not create empty app directories"
        );
        assert!(
            !tmp.0.join("apps").exists(),
            "save_bundle on zeroized vault must not recreate apps/"
        );

        let store = MicroAppDataStore::new(bundle.id.clone());
        assert!(matches!(
            vault.save_data(&bundle.id, &store),
            Err(VaultError::WeakKey)
        ));
        assert!(!tmp.0.join("apps").exists());
    }

    #[cfg(unix)]
    #[test]
    fn intermediate_directory_symlinks_under_apps_are_rejected() {
        use std::os::unix::fs::symlink;

        let tmp = VaultTempDir::new("apps_symlink_confinement");
        let vault_dir = tmp.0.join("vault");
        let outside_dir = tmp.0.join("outside");
        fs::create_dir_all(&outside_dir).expect("create outside dir");

        let key = EncryptedVault::generate_device_key();
        let vault = EncryptedVault::open_with_zeroizing_key(&vault_dir, key).expect("open vault");
        let mut b1 = synthesize_micro_app("Build a symptom tracker", None, TIER2_BUILDER_MODEL_ID);
        b1.id = "sym_app".to_string();
        b1.version = 1;
        vault
            .save_bundle(&b1, PrivacyMode::SovereignDeviceOnly)
            .expect("save v1");
        let mut b2 = b1.clone();
        b2.version = 2;
        vault
            .save_bundle(&b2, PrivacyMode::SovereignDeviceOnly)
            .expect("save v2");

        // 1. Symlinked snapshots/ directory must block listing and rollback.
        let snap_dir = vault.app_dir(&b1.id).unwrap().join("snapshots");
        let outside_snaps = outside_dir.join("snaps");
        fs::rename(&snap_dir, &outside_snaps).expect("move snapshots out");
        symlink(&outside_snaps, &snap_dir).expect("symlink snapshots");

        assert!(matches!(
            vault.list_snapshot_versions(&b1.id),
            Err(VaultError::Io { .. })
        ));
        assert!(matches!(
            vault.rollback_to_version(&b1.id, 1),
            Err(VaultError::Io { .. })
        ));
        let mut b3 = b2.clone();
        b3.version = 3;
        assert!(matches!(
            vault.save_bundle(&b3, PrivacyMode::SovereignDeviceOnly),
            Err(VaultError::Io { .. })
        ));
        assert!(!outside_snaps.join("v2.enc").exists());

        // Restore real snapshots/ directory.
        fs::remove_file(&snap_dir).expect("unlink snapshots symlink");
        fs::rename(&outside_snaps, &snap_dir).expect("restore snapshots");

        // 2. Symlinked apps/<app_id>/ directory must block reads, writes, and deletes.
        let app_dir = vault.app_dir(&b1.id).unwrap();
        let outside_app = outside_dir.join("app_sym");
        fs::rename(&app_dir, &outside_app).expect("move app_dir out");
        symlink(&outside_app, &app_dir).expect("symlink app_dir");

        assert!(matches!(
            vault.load_bundle(&b1.id),
            Err(VaultError::Io { .. })
        ));
        assert!(matches!(
            vault.load_data(&b1.id),
            Err(VaultError::Io { .. })
        ));
        assert!(matches!(vault.list_app_ids(), Err(VaultError::Io { .. })));
        assert!(matches!(
            vault.delete_app(&b1.id),
            Err(VaultError::Io { .. })
        ));
        assert!(outside_app.join("bundle.enc").exists());

        // Restore real app_dir.
        fs::remove_file(&app_dir).expect("unlink app_dir symlink");
        fs::rename(&outside_app, &app_dir).expect("restore app_dir");

        // 3. Symlinked apps/ directory must block listing, reading, and saving.
        let apps_dir = vault_dir.join("apps");
        let outside_apps = outside_dir.join("apps_sym");
        fs::rename(&apps_dir, &outside_apps).expect("move apps out");
        symlink(&outside_apps, &apps_dir).expect("symlink apps");

        assert!(matches!(vault.list_app_ids(), Err(VaultError::Io { .. })));
        assert!(matches!(
            vault.load_bundle(&b1.id),
            Err(VaultError::Io { .. })
        ));
        assert!(matches!(
            vault.save_bundle(&b3, PrivacyMode::SovereignDeviceOnly),
            Err(VaultError::Io { .. })
        ));
    }
}
