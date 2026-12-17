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

use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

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

const VAULT_LOCK_FILENAME: &str = ".vault.lock";

fn process_vault_lock(root_dir: &Path) -> Result<Arc<Mutex<()>>, VaultError> {
    static REGISTRY: OnceLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> = OnceLock::new();
    let registry = REGISTRY.get_or_init(|| Mutex::new(HashMap::new()));
    let canonical = fs::canonicalize(root_dir).unwrap_or_else(|_| root_dir.to_path_buf());
    let mut guard = registry.lock().map_err(|_| VaultError::Io {
        path: root_dir.display().to_string(),
        reason: "in-process vault lock registry poisoned".to_string(),
    })?;
    Ok(Arc::clone(
        guard
            .entry(canonical)
            .or_insert_with(|| Arc::new(Mutex::new(()))),
    ))
}

#[cfg(unix)]
struct VaultFlockGuard {
    file: File,
}

#[cfg(unix)]
impl Drop for VaultFlockGuard {
    fn drop(&mut self) {
        use std::os::fd::AsRawFd;
        unsafe {
            let _ = libc::flock(self.file.as_raw_fd(), libc::LOCK_UN);
        }
    }
}

#[cfg(unix)]
fn acquire_vault_flock(root_dir: &Path) -> Result<VaultFlockGuard, VaultError> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

    let lock_path = root_dir.join(VAULT_LOCK_FILENAME);
    if let Ok(sym) = fs::symlink_metadata(&lock_path) {
        if sym.file_type().is_symlink() || !sym.file_type().is_file() || sym.nlink() != 1 {
            return Err(VaultError::TamperDetected {
                artifact: lock_path.display().to_string(),
                reason: "refusing symlinked, non-regular, or hardlinked .vault.lock".to_string(),
            });
        }
    }

    let mut opts = OpenOptions::new();
    opts.read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW);
    let file = opts.open(&lock_path).map_err(|e| VaultError::Io {
        path: lock_path.display().to_string(),
        reason: format!("failed opening .vault.lock: {e}"),
    })?;
    let meta = file.metadata().map_err(|e| VaultError::Io {
        path: lock_path.display().to_string(),
        reason: format!("failed stating .vault.lock: {e}"),
    })?;
    if !meta.file_type().is_file() || meta.nlink() != 1 {
        return Err(VaultError::TamperDetected {
            artifact: lock_path.display().to_string(),
            reason: "refusing non-regular or hardlinked .vault.lock fd".to_string(),
        });
    }
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
    if rc != 0 {
        return Err(VaultError::Io {
            path: lock_path.display().to_string(),
            reason: format!(
                "flock(LOCK_EX) failed on .vault.lock: {}",
                std::io::Error::last_os_error()
            ),
        });
    }
    Ok(VaultFlockGuard { file })
}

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
    /// Compare-and-swap (CAS) data revision or bundle version conflict detected under concurrent writers.
    #[error("CAS revision conflict for '{app_id}': expected {expected_revision}, found {actual_revision}")]
    RevisionConflict {
        /// Target application ID.
        app_id: String,
        /// Expected revision or version snapshot held by caller.
        expected_revision: u64,
        /// Actual committed revision or version on disk.
        actual_revision: u64,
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

/// Enrolled hardware-attested NIST P-256 (`secp256r1`) biometric public key persisted inside
/// `mesh_biometric.enc` (AES-256-GCM AAD-bound).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnrolledHardwareBiometricRecord {
    /// Paired mobile `device_id`.
    pub device_id: String,
    /// Mobile platform (`"ios"`, `"android"`, `"seeker"`).
    pub platform: String,
    /// Signature algorithm (`"p256_ecdsa_sha256"`).
    pub algorithm: String,
    /// Verified hardware key provenance (`"secure_enclave"`, `"strongbox"`, `"hardware_tee"`).
    pub key_provenance: String,
    /// Canonical `65`-byte uncompressed (`04 || X || Y`) hardware biometric P-256 public key hex.
    pub biometric_pubkey_uncompressed_hex: String,
    /// Canonical `65`-byte uncompressed platform attestation root P-256 public key hex.
    pub attestation_root_pubkey_uncompressed_hex: String,
    /// Unix millisecond enrollment timestamp.
    pub enrolled_at_ms: u64,
}

/// Encrypted paired desktop mesh session state persisted inside `mesh_paired_session.enc`
/// and promoted to `desktop_ack_verified = true` only after `sw_mobile_record_network_outcome`
/// verifies the desktop's Ed25519 signature over `selfware-mesh-paired-ack:v1:...`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultPairedMeshSession {
    /// Paired mobile `device_id`.
    pub device_id: String,
    /// Lowercase 64-char hex mobile transport Ed25519 public key.
    pub device_public_key_hex: String,
    /// Desktop mesh base HTTP(S) endpoint URL.
    pub desktop_endpoint: String,
    /// Lowercase 64-char hex pinned desktop Ed25519 public key.
    pub desktop_public_key_hex: String,
    /// Lowercase SHA-256 fingerprint of `desktop_public_key_hex`.
    pub desktop_fingerprint_hex: String,
    /// Timestamp (ms) bound into the `POST /api/mesh/pair` handshake & ack transcript.
    pub paired_timestamp_ms: u64,
    /// Verified 128-char hex desktop Ed25519 signature (empty while pending ack).
    #[serde(default)]
    pub desktop_ack_signature_hex: String,
    /// `true` ONLY after `desktop_signature_hex` verified against `desktop_public_key_hex`.
    pub desktop_ack_verified: bool,
    /// `true` when hardware-attested P-256 biometric enrollment succeeded during pairing.
    #[serde(default)]
    pub biometric_hardware_attested: bool,
}

/// AES-256-GCM encrypted Micro-App vault with cross-process OS `flock`, monotonic CAS,
/// and immutable pre-mutation `(v<N>.enc, v<N>.data.enc)` rollback snapshots.
pub struct EncryptedVault {
    root_dir: PathBuf,
    key: Zeroizing<[u8; 32]>,
    proc_lock: Arc<Mutex<()>>,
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
        let proc_lock = process_vault_lock(&root_dir)?;
        Ok(Self {
            root_dir,
            key,
            proc_lock,
        })
    }

    fn with_exclusive_vault_lock<T, F>(&self, op: F) -> Result<T, VaultError>
    where
        F: FnOnce() -> Result<T, VaultError>,
    {
        let _proc_guard = self.proc_lock.lock().map_err(|_| VaultError::Io {
            path: self.root_dir.display().to_string(),
            reason: "in-process vault mutex poisoned".to_string(),
        })?;
        #[cfg(unix)]
        let _flock_guard = acquire_vault_flock(&self.root_dir)?;
        op()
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

    /// Load or atomically provision an AES-256-GCM encrypted 32-byte Ed25519 device identity
    /// seed (`mesh_identity.enc`) wrapped in [`Zeroizing`].
    ///
    /// Serialized under `<vault>/.vault.lock` (both in-process mutex and cross-process OS `flock`)
    /// so concurrent `SwMobileHandle` instances NEVER race or overwrite `mesh_identity.enc`.
    pub fn load_or_create_mesh_identity_seed(&self) -> Result<Zeroizing<[u8; 32]>, VaultError> {
        self.with_exclusive_vault_lock(|| {
            let identity_path = self.root_dir.join("mesh_identity.enc");
            if identity_path.exists() {
                let blob = read_regular_file(&identity_path)?;
                let plain = Zeroizing::new(self.decrypt_bytes(
                    "_mesh_identity",
                    "ed25519_seed",
                    &blob,
                    "mesh_identity.enc",
                )?);
                if plain.len() != 32 || plain.iter().all(|&b| b == 0) {
                    return Err(VaultError::TamperDetected {
                        artifact: "mesh_identity.enc".to_string(),
                        reason: "decrypted mesh Ed25519 seed is invalid or all-zero".to_string(),
                    });
                }
                let mut seed = Zeroizing::new([0u8; 32]);
                seed.copy_from_slice(&plain);
                return Ok(seed);
            }

            let mut seed = Self::generate_device_key();
            if seed.iter().all(|&b| b == 0) {
                seed[0] = 0x5a;
            }
            let ciphertext = self.encrypt_bytes("_mesh_identity", "ed25519_seed", &*seed)?;
            atomic_write_file(&identity_path, &ciphertext)?;
            Ok(seed)
        })
    }

    /// Atomically encrypt and persist a verified [`EnrolledHardwareBiometricRecord`] under
    /// `<vault>/mesh_biometric.enc` while holding `<vault>/.vault.lock`.
    pub fn save_enrolled_hardware_biometric(
        &self,
        record: &EnrolledHardwareBiometricRecord,
    ) -> Result<(), VaultError> {
        self.with_exclusive_vault_lock(|| {
            let path = self.root_dir.join("mesh_biometric.enc");
            let plaintext = serde_json::to_vec(record)?;
            let ciphertext =
                self.encrypt_bytes("_mesh_biometric", "p256_enrollment", &plaintext)?;
            atomic_write_file(&path, &ciphertext)
        })
    }

    /// Load and decrypt `<vault>/mesh_biometric.enc` if present.
    pub fn load_enrolled_hardware_biometric(
        &self,
    ) -> Result<Option<EnrolledHardwareBiometricRecord>, VaultError> {
        self.with_exclusive_vault_lock(|| {
            let path = self.root_dir.join("mesh_biometric.enc");
            if !path.exists() {
                return Ok(None);
            }
            let blob = read_regular_file(&path)?;
            let plaintext = self.decrypt_bytes(
                "_mesh_biometric",
                "p256_enrollment",
                &blob,
                "mesh_biometric.enc",
            )?;
            let record: EnrolledHardwareBiometricRecord = serde_json::from_slice(&plaintext)
                .map_err(|e| VaultError::TamperDetected {
                    artifact: "mesh_biometric.enc".to_string(),
                    reason: format!("corrupt hardware biometric record JSON: {e}"),
                })?;
            Ok(Some(record))
        })
    }

    /// Atomically encrypt and persist a [`VaultPairedMeshSession`] under
    /// `<vault>/mesh_paired_session.enc` while holding `<vault>/.vault.lock`.
    pub fn save_paired_mesh_session(
        &self,
        session: &VaultPairedMeshSession,
    ) -> Result<(), VaultError> {
        self.with_exclusive_vault_lock(|| {
            let path = self.root_dir.join("mesh_paired_session.enc");
            let plaintext = serde_json::to_vec(session)?;
            let ciphertext = self.encrypt_bytes("_mesh_session", "paired_ack", &plaintext)?;
            atomic_write_file(&path, &ciphertext)
        })
    }

    /// Load and decrypt `<vault>/mesh_paired_session.enc` if present.
    pub fn load_paired_mesh_session(&self) -> Result<Option<VaultPairedMeshSession>, VaultError> {
        self.with_exclusive_vault_lock(|| {
            let path = self.root_dir.join("mesh_paired_session.enc");
            if !path.exists() {
                return Ok(None);
            }
            let blob = read_regular_file(&path)?;
            let plaintext = self.decrypt_bytes(
                "_mesh_session",
                "paired_ack",
                &blob,
                "mesh_paired_session.enc",
            )?;
            let session: VaultPairedMeshSession =
                serde_json::from_slice(&plaintext).map_err(|e| VaultError::TamperDetected {
                    artifact: "mesh_paired_session.enc".to_string(),
                    reason: format!("corrupt paired mesh session JSON: {e}"),
                })?;
            Ok(Some(session))
        })
    }

    /// Read the raw opaque `SWMV\x01` AES-256-GCM encrypted vault artifact (`"bundle"` or `"data"`)
    /// for `app_id` without exposing plaintext, suitable for zero-knowledge LAN vault delta sync.
    pub fn export_swmv_blob(
        &self,
        app_id: &str,
        artifact_kind: &str,
    ) -> Result<Vec<u8>, VaultError> {
        validate_app_id(app_id)?;
        let filename = match artifact_kind {
            "bundle" => "bundle.enc",
            "data" => "data.enc",
            _ => {
                return Err(VaultError::TamperDetected {
                    artifact: artifact_kind.to_string(),
                    reason: "unsupported SWMV export artifact_kind (expected 'bundle' or 'data')"
                        .to_string(),
                })
            }
        };
        let path = self.app_dir(app_id)?.join(filename);
        if !path.exists() {
            return Err(VaultError::AppNotFound {
                app_id: app_id.to_string(),
            });
        }
        let blob = read_regular_file(&path)?;
        if blob.len() < MIN_BLOB_LEN || &blob[..4] != VAULT_MAGIC || blob[4] != VAULT_FORMAT_VERSION
        {
            return Err(VaultError::TamperDetected {
                artifact: path.display().to_string(),
                reason: "stored vault artifact failed SWMV\\x01 envelope verification".to_string(),
            });
        }
        Ok(blob)
    }

    /// Validate and atomically save a [`MicroAppBundle`] to `bundle.enc` under `<vault>/.vault.lock`.
    ///
    /// If an existing bundle is already persisted, it (along with its active `data.enc`) is
    /// first verified and saved as an immutable pre-mutation snapshot pair under
    /// `snapshots/v<prev>.enc` and `snapshots/v<prev>.data.enc`, and `bundle.version`
    /// MUST strictly exceed the existing version.
    pub fn save_bundle(
        &self,
        bundle: &MicroAppBundle,
        privacy_mode: PrivacyMode,
    ) -> Result<u64, VaultError> {
        self.save_bundle_cas(bundle, None, privacy_mode)
    }

    /// Compare-and-swap (CAS) bundle save under `<vault>/.vault.lock`.
    ///
    /// When `expected_prev_version` is `Some(v)`, verifies that the currently committed on-disk
    /// bundle version equals `v` (`0` for a brand-new app) before snapshotting and writing.
    pub fn save_bundle_cas(
        &self,
        bundle: &MicroAppBundle,
        expected_prev_version: Option<u64>,
        privacy_mode: PrivacyMode,
    ) -> Result<u64, VaultError> {
        validate_micro_app_bundle(bundle, privacy_mode)?;
        self.with_exclusive_vault_lock(|| self.save_bundle_unlocked(bundle, expected_prev_version))
    }

    fn save_bundle_unlocked(
        &self,
        bundle: &MicroAppBundle,
        expected_prev_version: Option<u64>,
    ) -> Result<u64, VaultError> {
        let app_dir = self.app_dir(&bundle.id)?;
        let snapshots_dir = app_dir.join("snapshots");
        ensure_private_dir(&app_dir)?;
        ensure_private_dir(&snapshots_dir)?;

        let bundle_path = app_dir.join("bundle.enc");
        if bundle_path.exists() {
            let prev_env = self.load_bundle_envelope_unlocked(&bundle.id)?;
            if let Some(exp) = expected_prev_version {
                if prev_env.version != exp {
                    return Err(VaultError::RevisionConflict {
                        app_id: bundle.id.clone(),
                        expected_revision: exp,
                        actual_revision: prev_env.version,
                    });
                }
            }
            if bundle.version <= prev_env.version {
                return Err(VaultError::VersionRegression {
                    app_id: bundle.id.clone(),
                    current_version: prev_env.version,
                    new_version: bundle.version,
                });
            }
            self.write_immutable_snapshot_unlocked(&bundle.id, &prev_env)?;
        } else if let Some(exp) = expected_prev_version {
            if exp != 0 {
                return Err(VaultError::RevisionConflict {
                    app_id: bundle.id.clone(),
                    expected_revision: exp,
                    actual_revision: 0,
                });
            }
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
    /// when upgrading an existing Micro-App, creating an immutable pre-mutation snapshot
    /// under `<vault>/.vault.lock`.
    pub fn put_or_upgrade_bundle(
        &self,
        bundle: MicroAppBundle,
        privacy_mode: PrivacyMode,
    ) -> Result<MicroAppBundle, VaultError> {
        self.put_or_upgrade_bundle_cas(bundle, None, privacy_mode)
    }

    /// Compare-and-swap variant of [`Self::put_or_upgrade_bundle`] verifying `expected_prev_version`
    /// (`Some(0)` when creating a new app, `Some(v)` when editing version `v`) atomically under
    /// `<vault>/.vault.lock`.
    pub fn put_or_upgrade_bundle_cas(
        &self,
        mut bundle: MicroAppBundle,
        expected_prev_version: Option<u64>,
        privacy_mode: PrivacyMode,
    ) -> Result<MicroAppBundle, VaultError> {
        validate_app_id(&bundle.id)?;
        self.with_exclusive_vault_lock(|| {
            let bundle_path = self.app_dir(&bundle.id)?.join("bundle.enc");
            if bundle_path.exists() {
                let prev = self.load_bundle_envelope_unlocked(&bundle.id)?;
                if let Some(exp) = expected_prev_version {
                    if prev.version != exp {
                        return Err(VaultError::RevisionConflict {
                            app_id: bundle.id.clone(),
                            expected_revision: exp,
                            actual_revision: prev.version,
                        });
                    }
                }
                bundle.version = prev.version.saturating_add(1);
            } else {
                if let Some(exp) = expected_prev_version {
                    if exp != 0 {
                        return Err(VaultError::RevisionConflict {
                            app_id: bundle.id.clone(),
                            expected_revision: exp,
                            actual_revision: 0,
                        });
                    }
                }
                if bundle.version == 0 {
                    bundle.version = 1;
                }
            }
            validate_micro_app_bundle(&bundle, privacy_mode)?;
            self.save_bundle_unlocked(&bundle, expected_prev_version)?;
            Ok(bundle)
        })
    }

    /// Decrypt and verify `bundle.enc` for `app_id`, returning the full [`StoredBundleEnvelope`].
    pub fn load_bundle_envelope(&self, app_id: &str) -> Result<StoredBundleEnvelope, VaultError> {
        validate_app_id(app_id)?;
        self.with_exclusive_vault_lock(|| self.load_bundle_envelope_unlocked(app_id))
    }

    fn load_bundle_envelope_unlocked(
        &self,
        app_id: &str,
    ) -> Result<StoredBundleEnvelope, VaultError> {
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
        self.with_exclusive_vault_lock(|| self.load_data_unlocked(app_id))
    }

    fn load_data_unlocked(&self, app_id: &str) -> Result<MicroAppDataStore, VaultError> {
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

    /// Atomically encrypt and persist `data.enc` for `app_id` under `<vault>/.vault.lock`,
    /// enforcing monotonic non-decreasing `data.revision`.
    pub fn save_data(&self, app_id: &str, data: &MicroAppDataStore) -> Result<(), VaultError> {
        self.save_data_cas(app_id, None, data).map(|_| ())
    }

    /// Compare-and-swap (CAS) persistence of `data.enc` under `<vault>/.vault.lock`.
    ///
    /// - When `expected_revision` is `Some(exp)`, requires the currently persisted `data.enc`
    ///   revision to equal `exp` (`RevisionConflict` on mismatch) and `data.revision >= exp`.
    /// - Even when `expected_revision` is `None`, enforces monotonic non-decreasing revision
    ///   against any intact existing `data.enc`.
    pub fn save_data_cas(
        &self,
        app_id: &str,
        expected_revision: Option<u64>,
        data: &MicroAppDataStore,
    ) -> Result<u64, VaultError> {
        validate_app_id(app_id)?;
        self.with_exclusive_vault_lock(|| {
            self.save_data_cas_unlocked(app_id, expected_revision, data)
        })
    }

    fn save_data_cas_unlocked(
        &self,
        app_id: &str,
        expected_revision: Option<u64>,
        data: &MicroAppDataStore,
    ) -> Result<u64, VaultError> {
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
        let data_path = app_dir.join("data.enc");
        if data_path.exists() {
            match self.load_data_unlocked(app_id) {
                Ok(current) => {
                    if let Some(exp) = expected_revision {
                        if current.revision != exp {
                            return Err(VaultError::RevisionConflict {
                                app_id: app_id.to_string(),
                                expected_revision: exp,
                                actual_revision: current.revision,
                            });
                        }
                    }
                    if data.revision < current.revision {
                        return Err(VaultError::RevisionConflict {
                            app_id: app_id.to_string(),
                            expected_revision: current.revision,
                            actual_revision: data.revision,
                        });
                    }
                }
                Err(err) => {
                    if expected_revision.is_some() {
                        return Err(err);
                    }
                }
            }
        } else if let Some(exp) = expected_revision {
            if exp != 0 {
                return Err(VaultError::RevisionConflict {
                    app_id: app_id.to_string(),
                    expected_revision: exp,
                    actual_revision: 0,
                });
            }
        }
        let plaintext = serde_json::to_vec(data)?;
        let ciphertext = self.encrypt_bytes(app_id, "data", &plaintext)?;
        atomic_write_file(&data_path, &ciphertext)?;
        Ok(data.revision)
    }

    /// Validate a record against the Micro-App's SWL guardrails and append it atomically
    /// to `data.enc` under `<vault>/.vault.lock` using monotonic revision CAS.
    pub fn append_record(
        &self,
        app_id: &str,
        collection: &str,
        record: serde_json::Value,
    ) -> Result<MicroAppDataStore, VaultError> {
        validate_app_id(app_id)?;
        self.with_exclusive_vault_lock(|| {
            let bundle = self.load_bundle_envelope_unlocked(app_id)?.bundle;
            let mut store = self.load_data_unlocked(app_id)?;
            let prev_rev = store.revision;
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
            self.save_data_cas_unlocked(app_id, Some(prev_rev), &store)?;
            Ok(store)
        })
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
        self.with_exclusive_vault_lock(|| self.list_snapshot_versions_unlocked(app_id))
    }

    fn list_snapshot_versions_unlocked(&self, app_id: &str) -> Result<Vec<u64>, VaultError> {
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

    fn load_and_verify_snapshot_pair_unlocked(
        &self,
        app_id: &str,
        version: u64,
    ) -> Result<(StoredBundleEnvelope, Option<MicroAppDataStore>), VaultError> {
        let app_dir = self.app_dir(app_id)?;
        let snap_dir = app_dir.join("snapshots");
        let snap_path = snap_dir.join(format!("v{version}.enc"));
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

        let data_snap_path = snap_dir.join(format!("v{version}.data.enc"));
        let data_snap = if data_snap_path.exists() {
            let data_artifact = format!("{app_id}/snapshots/v{version}.data.enc");
            let data_raw = read_regular_file(&data_snap_path)?;
            let aad_kind = format!("data_snapshot_v{version}");
            let data_plain = self.decrypt_bytes(app_id, &aad_kind, &data_raw, &data_artifact)?;
            let store: MicroAppDataStore =
                serde_json::from_slice(&data_plain).map_err(|e| VaultError::TamperDetected {
                    artifact: data_artifact.clone(),
                    reason: format!("corrupt snapshot data JSON: {e}"),
                })?;
            if store.app_id != app_id {
                return Err(VaultError::TamperDetected {
                    artifact: data_artifact,
                    reason: format!("snapshot data mismatched app_id '{}'", store.app_id),
                });
            }
            Some(store)
        } else {
            None
        };

        Ok((env, data_snap))
    }

    /// Atomically roll back `app_id` to the newest intact pre-mutation snapshot (`P1 #6`).
    ///
    /// Walks available snapshots in **descending** `vN..v1` order, skipping any corrupt newest
    /// snapshot (`v<k>.enc` or `v<k>.data.enc`) until it finds and restores the newest
    /// cryptographically intact `(v<k>.enc, v<k>.data.enc)` pair!
    pub fn rollback_latest(&self, app_id: &str) -> Result<MicroAppBundle, VaultError> {
        validate_app_id(app_id)?;
        self.with_exclusive_vault_lock(|| {
            let app_dir = self.app_dir(app_id)?;
            if !app_dir.exists() {
                return Err(VaultError::AppNotFound {
                    app_id: app_id.to_string(),
                });
            }
            let versions = self.list_snapshot_versions_unlocked(app_id)?;
            if versions.is_empty() {
                if !app_dir.join("bundle.enc").exists() {
                    return Err(VaultError::AppNotFound {
                        app_id: app_id.to_string(),
                    });
                }
                return Err(VaultError::NoSnapshotAvailable {
                    app_id: app_id.to_string(),
                });
            }

            let active_env_opt = self.load_bundle_envelope_unlocked(app_id).ok();
            let active_data_ok = self.load_data_unlocked(app_id).is_ok();
            let active_corrupt = active_env_opt.is_none() || !active_data_ok;

            let candidates: Vec<u64> = match &active_env_opt {
                Some(current) if !active_corrupt => versions
                    .iter()
                    .copied()
                    .rev()
                    .filter(|&v| v < current.version)
                    .collect(),
                _ => versions.iter().copied().rev().collect(),
            };

            if candidates.is_empty() {
                return Err(VaultError::NoSnapshotAvailable {
                    app_id: app_id.to_string(),
                });
            }

            let mut last_err: Option<VaultError> = None;
            for candidate_ver in candidates {
                match self.load_and_verify_snapshot_pair_unlocked(app_id, candidate_ver) {
                    Ok((env, data_snap)) => {
                        if let Some(ref current) = active_env_opt {
                            if !active_corrupt && current.version != candidate_ver {
                                self.write_immutable_snapshot_unlocked(app_id, current)?;
                            }
                        }
                        let restored_plain = serde_json::to_vec(&env)?;
                        let restored_cipher =
                            self.encrypt_bytes(app_id, "bundle", &restored_plain)?;
                        atomic_write_file(&app_dir.join("bundle.enc"), &restored_cipher)?;

                        if active_corrupt {
                            let store_to_restore =
                                data_snap.unwrap_or_else(|| MicroAppDataStore::new(app_id));
                            let data_plain = serde_json::to_vec(&store_to_restore)?;
                            let data_cipher = self.encrypt_bytes(app_id, "data", &data_plain)?;
                            atomic_write_file(&app_dir.join("data.enc"), &data_cipher)?;
                        }
                        return Ok(env.bundle);
                    }
                    Err(err) => {
                        last_err = Some(err);
                    }
                }
            }

            Err(last_err.unwrap_or_else(|| VaultError::NoSnapshotAvailable {
                app_id: app_id.to_string(),
            }))
        })
    }

    /// Atomically roll back `app_id` to a specific immutable snapshot `version`.
    ///
    /// Decrypts and verifies `(v<version>.enc, v<version>.data.enc)` BEFORE touching `bundle.enc`
    /// (and restores `data.enc` from `v<version>.data.enc` if active `data.enc` was missing or corrupt).
    pub fn rollback_to_version(
        &self,
        app_id: &str,
        version: u64,
    ) -> Result<MicroAppBundle, VaultError> {
        validate_app_id(app_id)?;
        self.with_exclusive_vault_lock(|| {
            let app_dir = self.app_dir(app_id)?;
            let (env, data_snap) = self.load_and_verify_snapshot_pair_unlocked(app_id, version)?;
            let active_data_ok = self.load_data_unlocked(app_id).is_ok();

            if let Ok(current) = self.load_bundle_envelope_unlocked(app_id) {
                if active_data_ok && current.version != version {
                    self.write_immutable_snapshot_unlocked(app_id, &current)?;
                }
            }

            let restored_plain = serde_json::to_vec(&env)?;
            let restored_cipher = self.encrypt_bytes(app_id, "bundle", &restored_plain)?;
            atomic_write_file(&app_dir.join("bundle.enc"), &restored_cipher)?;

            if !active_data_ok {
                let store_to_restore = data_snap.unwrap_or_else(|| MicroAppDataStore::new(app_id));
                let data_plain = serde_json::to_vec(&store_to_restore)?;
                let data_cipher = self.encrypt_bytes(app_id, "data", &data_plain)?;
                atomic_write_file(&app_dir.join("data.enc"), &data_cipher)?;
            }

            Ok(env.bundle)
        })
    }

    /// Delete an installed Micro-App and its snapshots from the encrypted vault.
    pub fn delete_app(&self, app_id: &str) -> Result<(), VaultError> {
        validate_app_id(app_id)?;
        self.with_exclusive_vault_lock(|| {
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
        })
    }

    fn write_immutable_snapshot_unlocked(
        &self,
        app_id: &str,
        envelope: &StoredBundleEnvelope,
    ) -> Result<(), VaultError> {
        let snap_dir = self.app_dir(app_id)?.join("snapshots");
        ensure_private_dir(&snap_dir)?;
        let ver = envelope.version;
        let snap_path = snap_dir.join(format!("v{ver}.enc"));
        if !snap_path.exists() {
            let plaintext = serde_json::to_vec(envelope)?;
            let ciphertext = self.encrypt_bytes(app_id, "snapshot", &plaintext)?;
            atomic_write_file(&snap_path, &ciphertext)?;
        }
        let data_snap_path = snap_dir.join(format!("v{ver}.data.enc"));
        if !data_snap_path.exists() {
            if let Ok(current_data) = self.load_data_unlocked(app_id) {
                let data_plain = serde_json::to_vec(&current_data)?;
                let aad_kind = format!("data_snapshot_v{ver}");
                let data_cipher = self.encrypt_bytes(app_id, &aad_kind, &data_plain)?;
                atomic_write_file(&data_snap_path, &data_cipher)?;
            }
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::micro_app::{SwlAction, SwlMobileWorkflow, UiNode};
    use std::sync::{Arc, Barrier};
    use std::thread;

    fn sample_bundle(app_id: &str, version: u64, title: &str) -> MicroAppBundle {
        MicroAppBundle {
            id: app_id.to_string(),
            title: title.to_string(),
            version,
            description: "Encrypted vault concurrency & snapshot recovery test app".to_string(),
            accent_hex: Some("#D4A373".to_string()),
            swl_workflow: SwlMobileWorkflow {
                name: "VaultFlow".to_string(),
                triggers: vec![],
                actions: vec![SwlAction::AppendRecord {
                    id: "log_item".to_string(),
                    collection: "items".to_string(),
                    fields: vec!["note".to_string()],
                }],
                guardrails: vec![],
            },
            ui_tree: UiNode::Text {
                id: "txt_1".to_string(),
                content: title.to_string(),
                style: None,
            },
            created_by_model: "test-lfm3".to_string(),
            kv_precision: "RotatedQ4_0".to_string(),
        }
    }

    #[test]
    fn concurrent_mesh_identity_and_cas_writes_never_clobber_and_rollback_skips_corrupt_newest_snapshot(
    ) {
        let tmp_dir = std::env::temp_dir().join(format!(
            "selfware_mobile_vault_cas_test_{}_{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        let key = [0x42u8; 32];

        // 1. Concurrent handles calling `load_or_create_mesh_identity_seed` on a brand-new vault
        //    MUST serialize under `.vault.lock` and converge on the exact same 32-byte Ed25519 seed.
        let barrier = Arc::new(Barrier::new(6));
        let mut handles = Vec::new();
        for _ in 0..6 {
            let dir_clone = tmp_dir.clone();
            let bar = Arc::clone(&barrier);
            handles.push(thread::spawn(move || {
                let vault = EncryptedVault::open(&dir_clone, key).expect("open vault");
                bar.wait();
                let seed = vault
                    .load_or_create_mesh_identity_seed()
                    .expect("serialized mesh identity creation");
                *seed
            }));
        }
        let seeds: Vec<[u8; 32]> = handles
            .into_iter()
            .map(|h| h.join().expect("thread join"))
            .collect();
        for s in &seeds[1..] {
            assert_eq!(
                &seeds[0], s,
                "concurrent load_or_create_mesh_identity_seed calls must never overwrite mesh identity"
            );
        }

        // 2. Monotonic revision CAS on `save_data_cas` must reject stale revisions.
        let vault = EncryptedVault::open(&tmp_dir, key).expect("open vault");
        let b1 = vault
            .put_or_upgrade_bundle(
                sample_bundle("cas_probe", 1, "Version 1"),
                PrivacyMode::SovereignDeviceOnly,
            )
            .expect("v1 saved");
        assert_eq!(b1.version, 1);

        let mut d1 = vault.load_data("cas_probe").expect("load d1");
        assert_eq!(d1.revision, 0);
        d1.revision = 1;
        d1.kv
            .insert("step".to_string(), serde_json::Value::from("v1_state"));
        vault
            .save_data_cas("cas_probe", Some(0), &d1)
            .expect("CAS 0 -> 1 succeeds");

        // Stale CAS expecting revision 0 must now fail with RevisionConflict!
        let mut stale = d1.clone();
        stale.revision = 2;
        let cas_err = vault
            .save_data_cas("cas_probe", Some(0), &stale)
            .expect_err("stale CAS expected_revision=0 must fail");
        assert!(
            matches!(
                cas_err,
                VaultError::RevisionConflict {
                    expected_revision: 0,
                    actual_revision: 1,
                    ..
                }
            ),
            "expected RevisionConflict(0 vs 1), got {cas_err:?}"
        );

        // 3. Build v2 and v3 snapshots, then corrupt v2's snapshot (`v2.enc`) AND active `data.enc`,
        //    and verify descending `rollback_latest` skips corrupt v2 to restore intact `(v1.enc, v1.data.enc)`.
        let b2 = vault
            .put_or_upgrade_bundle_cas(
                sample_bundle("cas_probe", 2, "Version 2"),
                Some(1),
                PrivacyMode::SovereignDeviceOnly,
            )
            .expect("v2 saved (snapshots v1.enc + v1.data.enc written)");
        assert_eq!(b2.version, 2);

        let mut d2 = vault.load_data("cas_probe").expect("load d2");
        d2.revision = 2;
        d2.kv
            .insert("step".to_string(), serde_json::Value::from("v2_state"));
        vault
            .save_data_cas("cas_probe", Some(1), &d2)
            .expect("CAS 1 -> 2 succeeds");

        let b3 = vault
            .put_or_upgrade_bundle_cas(
                sample_bundle("cas_probe", 3, "Version 3"),
                Some(2),
                PrivacyMode::SovereignDeviceOnly,
            )
            .expect("v3 saved (snapshots v2.enc + v2.data.enc written)");
        assert_eq!(b3.version, 3);

        // Corrupt newest pre-v3 snapshot `snapshots/v2.enc` AND active `data.enc`!
        let app_dir = tmp_dir.join("apps").join("cas_probe");
        fs::write(app_dir.join("snapshots").join("v2.enc"), b"CORRUPT_SNAP_V2")
            .expect("corrupt v2.enc");
        fs::write(app_dir.join("data.enc"), b"CORRUPT_ACTIVE_DATA").expect("corrupt data.enc");

        let recovered = vault
            .rollback_latest("cas_probe")
            .expect("descending rollback_latest must skip corrupt v2 and restore intact v1");
        assert_eq!(recovered.version, 1);
        assert_eq!(recovered.title, "Version 1");

        let recovered_data = vault
            .load_data("cas_probe")
            .expect("restored v1.data.enc must load cleanly");
        assert_eq!(recovered_data.revision, 1);
        assert_eq!(
            recovered_data.kv.get("step").and_then(|v| v.as_str()),
            Some("v1_state")
        );

        let _ = fs::remove_dir_all(&tmp_dir);
    }
}
