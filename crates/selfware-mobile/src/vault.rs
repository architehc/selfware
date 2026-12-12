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
use zeroize::Zeroizing;

use crate::micro_app::{
    evaluate_guardrails_with_records, measure_ui_tree, serialize_swl_manifest, validate_app_id,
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
        ensure_private_dir(&root_dir)?;
        ensure_private_dir(&root_dir.join("apps"))?;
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
        validate_micro_app_bundle(bundle, privacy_mode)?;

        let app_dir = self.app_dir(&bundle.id)?;
        let snapshots_dir = app_dir.join("snapshots");
        ensure_private_dir(&app_dir)?;
        ensure_private_dir(&snapshots_dir)?;

        let bundle_path = app_dir.join("bundle.enc");
        if bundle_path.exists() {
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
        let plaintext = serde_json::to_vec(&envelope)?;
        let ciphertext = self.encrypt_bytes(&bundle.id, "bundle", &plaintext)?;
        atomic_write_file(&bundle_path, &ciphertext)?;

        let data_path = app_dir.join("data.enc");
        if !data_path.exists() {
            let initial_data = MicroAppDataStore::new(bundle.id.clone());
            let data_plain = serde_json::to_vec(&initial_data)?;
            let data_cipher = self.encrypt_bytes(&bundle.id, "data", &data_plain)?;
            atomic_write_file(&data_path, &data_cipher)?;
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
        if bundle_path.exists() {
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
        if !bundle_path.exists() {
            return Err(VaultError::AppNotFound {
                app_id: app_id.to_string(),
            });
        }
        let raw = read_regular_file(&bundle_path)?;
        let plaintext = self.decrypt_bytes(app_id, "bundle", &raw, "bundle.enc")?;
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
        if !data_path.exists() {
            if !app_dir.join("bundle.enc").exists() {
                return Err(VaultError::AppNotFound {
                    app_id: app_id.to_string(),
                });
            }
            return Ok(MicroAppDataStore::new(app_id));
        }
        let raw = read_regular_file(&data_path)?;
        let plaintext = self.decrypt_bytes(app_id, "data", &raw, "data.enc")?;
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
        if !app_dir.join("bundle.enc").exists() {
            return Err(VaultError::AppNotFound {
                app_id: app_id.to_string(),
            });
        }
        let plaintext = serde_json::to_vec(data)?;
        let ciphertext = self.encrypt_bytes(app_id, "data", &plaintext)?;
        atomic_write_file(&app_dir.join("data.enc"), &ciphertext)?;
        Ok(())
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
        let existing_records = store
            .records
            .get(collection)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let obj = record.as_object().ok_or_else(|| {
            VaultError::InvalidAppId(MicroAppError::InvalidField {
                field: "record".to_string(),
                reason: "record must be a JSON object".to_string(),
            })
        })?;
        evaluate_guardrails_with_records(
            &bundle.swl_workflow,
            collection,
            obj,
            existing_records,
            None,
        )?;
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
        if !apps_dir.exists() {
            return Ok(Vec::new());
        }
        let entries = fs::read_dir(&apps_dir).map_err(|e| VaultError::Io {
            path: apps_dir.display().to_string(),
            reason: e.to_string(),
        })?;
        let mut ids = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|e| VaultError::Io {
                path: apps_dir.display().to_string(),
                reason: e.to_string(),
            })?;
            let name = entry.file_name();
            if let Some(name_str) = name.to_str() {
                if validate_app_id(name_str).is_ok() && entry.path().join("bundle.enc").exists() {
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
        if !snap_dir.exists() {
            return Ok(Vec::new());
        }
        let entries = fs::read_dir(&snap_dir).map_err(|e| VaultError::Io {
            path: snap_dir.display().to_string(),
            reason: e.to_string(),
        })?;
        let mut versions = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|e| VaultError::Io {
                path: snap_dir.display().to_string(),
                reason: e.to_string(),
            })?;
            if let Some(fname) = entry.file_name().to_str() {
                if let Some(stem) = fname.strip_prefix('v').and_then(|s| s.strip_suffix(".enc")) {
                    if let Ok(v) = stem.parse::<u64>() {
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
        if !snap_path.exists() {
            return Err(VaultError::SnapshotNotFound {
                app_id: app_id.to_string(),
                version,
            });
        }

        let snap_artifact = format!("{app_id}/snapshots/v{version}.enc");
        let raw = read_regular_file(&snap_path)?;
        let plaintext = self.decrypt_bytes(app_id, "snapshot", &raw, &snap_artifact)?;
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
        let restored_plain = serde_json::to_vec(&env)?;
        let restored_cipher = self.encrypt_bytes(app_id, "bundle", &restored_plain)?;
        atomic_write_file(&app_dir.join("bundle.enc"), &restored_cipher)?;

        Ok(env.bundle)
    }

    /// Delete an installed Micro-App and its snapshots from the encrypted vault.
    pub fn delete_app(&self, app_id: &str) -> Result<(), VaultError> {
        validate_app_id(app_id)?;
        let app_dir = self.app_dir(app_id)?;
        if !app_dir.exists() {
            return Err(VaultError::AppNotFound {
                app_id: app_id.to_string(),
            });
        }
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
        let snap_dir = self.app_dir(app_id)?.join("snapshots");
        ensure_private_dir(&snap_dir)?;
        let snap_path = snap_dir.join(format!("v{}.enc", envelope.version));
        if snap_path.exists() {
            // Immutable: never overwrite an existing versioned snapshot.
            return Ok(());
        }
        let plaintext = serde_json::to_vec(envelope)?;
        let ciphertext = self.encrypt_bytes(app_id, "snapshot", &plaintext)?;
        atomic_write_file(&snap_path, &ciphertext)?;
        Ok(())
    }

    fn encrypt_bytes(
        &self,
        app_id: &str,
        artifact_kind: &str,
        plaintext: &[u8],
    ) -> Result<Vec<u8>, VaultError> {
        let cipher = Aes256Gcm::new((&*self.key).into());
        let mut nonce_bytes = [0u8; NONCE_LEN];
        rand::rng().fill_bytes(&mut nonce_bytes);
        let nonce = Nonce::from_slice(&nonce_bytes);
        let aad = build_aad(app_id, artifact_kind);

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

    fn decrypt_bytes(
        &self,
        app_id: &str,
        artifact_kind: &str,
        blob: &[u8],
        artifact_label: &str,
    ) -> Result<Vec<u8>, VaultError> {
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
        let aad = build_aad(app_id, artifact_kind);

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

fn ensure_private_dir(path: &Path) -> Result<(), VaultError> {
    fs::create_dir_all(path).map_err(|e| VaultError::Io {
        path: path.display().to_string(),
        reason: e.to_string(),
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
    }
    Ok(())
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
