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

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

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

/// Schema version of the JSON payload stored inside `data.enc`.
pub const DATA_STORE_SCHEMA_VERSION: u32 = 1;

/// Advisory lockfile name inside `<vault_root>/` coordinated via `libc::flock`.
const VAULT_FLOCK_FILENAME: &str = ".vault.lock";

const fn default_schema_v1() -> u32 {
    DATA_STORE_SCHEMA_VERSION
}

/// Advisory OS file-lock mode acquired on `<vault_root>/.vault.lock` (`P1 #7`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VaultLockMode {
    /// Shared read lock (`libc::LOCK_SH`) allowing concurrent readers while blocking writers.
    Shared,
    /// Exclusive write/migration/rollback lock (`libc::LOCK_EX`).
    Exclusive,
}

#[derive(Debug)]
struct RawFlockHandle {
    file: File,
}

impl Drop for RawFlockHandle {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;
            // SAFETY: `self.file` owns a valid open file descriptor until `Drop` completes.
            let _ = unsafe { libc::flock(self.file.as_raw_fd(), libc::LOCK_UN) };
        }
        let _ = &self.file;
    }
}

#[cfg(unix)]
thread_local! {
    static THREAD_HELD_EXCLUSIVE_FLOCKS: RefCell<BTreeMap<(u64, u64), Weak<RawFlockHandle>>> =
        const { RefCell::new(BTreeMap::new()) };
}

/// RAII guard holding an OS advisory `flock` on `<vault_root>/.vault.lock` (`P1 #7`).
///
/// Automatically releases the lock via `libc::flock(..., libc::LOCK_UN)` on drop, while
/// supporting deadlock-free same-thread re-entry when an outer `Exclusive` lock is already held.
#[derive(Debug)]
pub struct VaultFlockGuard {
    _handle: Arc<RawFlockHandle>,
    #[cfg(unix)]
    reentrant_key: Option<(u64, u64)>,
    mode: VaultLockMode,
}

impl VaultFlockGuard {
    /// Return the lock mode held by this guard.
    pub const fn mode(&self) -> VaultLockMode {
        self.mode
    }
}

impl Drop for VaultFlockGuard {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(key) = self.reentrant_key {
            let _ = THREAD_HELD_EXCLUSIVE_FLOCKS.try_with(|map| {
                let mut map = map.borrow_mut();
                // Prune stale weak pointer once the last live `Arc` is about to drop.
                if Arc::strong_count(&self._handle) <= 1 {
                    map.remove(&key);
                }
            });
        }
    }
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
    /// Optimistic compare-and-swap revision check rejected a stale concurrent writer (`P1 #7`).
    #[error("vault CAS revision conflict: expected {expected}, actual {actual}")]
    RevisionConflict {
        /// Expected monotonic revision supplied by the caller (`0` when expecting initial creation).
        expected: u64,
        /// Actual monotonic revision currently persisted in the vault (`0` when absent).
        actual: u64,
    },
    /// Another handle rotated the vault encryption key after this handle was opened (`#6`).
    #[error("stale vault handle key_epoch {opened_epoch} mismatches current on-disk key_epoch {current_epoch}; reopen vault with rotated key")]
    StaleKeyEpoch {
        /// Monotonic `key_epoch` observed when this `EncryptedVault` handle was opened or last rotated.
        opened_epoch: u64,
        /// Current monotonic `key_epoch` persisted on disk under `.vault.lock`.
        current_epoch: u64,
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
    /// Persisted vault artifact uses a schema or format version newer than this binary supports.
    #[error("downgrade unsupported for '{artifact}': found version {found_version}, max supported {max_supported}")]
    DowngradeUnsupported {
        /// Path or artifact description.
        artifact: String,
        /// Version found in the persisted artifact.
        found_version: u32,
        /// Maximum version supported by this binary.
        max_supported: u32,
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
    /// Monotonic CAS write revision counter (strictly increasing across saves, upgrades, rollbacks, and recoveries).
    #[serde(default)]
    pub revision: u64,
    /// Human-readable declarative SWL manifest rendered from `bundle`.
    pub manifest_swl: String,
    /// Declarative UI tree serialized as JSON (`ui.json` equivalent).
    pub ui_json: serde_json::Value,
    /// Complete validated [`MicroAppBundle`].
    pub bundle: MicroAppBundle,
    /// Lowercase hex SHA-256 digest of canonical bundle JSON for extra integrity audit.
    pub sha256_bundle: String,
    /// True when this snapshot version was archived alongside a required `v<version>.data.enc`
    /// data snapshot (`P1 #6`: missing `v<version>.data.enc` makes the snapshot pair incomplete).
    #[serde(default)]
    pub has_data_snapshot: bool,
}

impl StoredBundleEnvelope {
    /// Return the effective monotonic CAS revision (`revision` when `>= 1`, falling back to `version` for legacy v1 envelopes).
    pub const fn effective_revision(&self) -> u64 {
        if self.revision == 0 {
            self.version
        } else {
            self.revision
        }
    }
}

/// Decrypted private user data store persisted inside `data.enc`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MicroAppDataStore {
    /// Data store schema version (`1`).
    #[serde(default = "default_schema_v1")]
    pub schema_version: u32,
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
            schema_version: DATA_STORE_SCHEMA_VERSION,
            app_id: app_id.into(),
            records: BTreeMap::new(),
            kv: BTreeMap::new(),
            revision: 0,
        }
    }
}

/// Per-app pre-mutation snapshot stored inside [`PreMutationJournalEntry`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PreMutationAppSnapshot {
    /// Target Micro-App identifier.
    pub app_id: String,
    /// `true` when `app_id` existed in `EncryptedVault` prior to the operation.
    pub existed_before: bool,
    /// Raw UTF-8 JSON bytes of the prior [`StoredBundleEnvelope`] when `existed_before == true`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prior_envelope_bytes: Option<Vec<u8>>,
    /// Parsed prior [`StoredBundleEnvelope`] when `existed_before == true`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prior_envelope: Option<StoredBundleEnvelope>,
    /// Prior [`MicroAppDataStore`] (`records` + `kv` + `revision`) when `existed_before == true`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prior_data: Option<MicroAppDataStore>,
    /// Snapshot versions that existed on disk prior to the operation.
    #[serde(default)]
    pub prior_snapshot_versions: Vec<u64>,
}

/// Durable pre-mutation operation journal entry persisted in `EncryptedVault` under
/// `coach/op_journals/<rollback_token>.enc` (`rollback_token = format!("rbk_op_{op_id}")`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PreMutationJournalEntry {
    /// Journal schema identifier (`"pre_mutation_journal_v1"`).
    pub schema: String,
    /// Deterministic rollback token (`"rbk_op_<op_id>"`).
    pub rollback_token: String,
    /// Owning monotonic handle operation identifier (`>= 1`).
    pub op_id: u64,
    /// Operation category (`"voice_command"`, `"build_or_edit_micro_app"`, `"chain"`, etc.).
    pub op_kind: String,
    /// Creation Unix timestamp in milliseconds.
    pub created_at_unix_ms: u64,
    /// Pre-mutation baselines keyed by `app_id`.
    #[serde(default)]
    pub touched_apps: BTreeMap<String, PreMutationAppSnapshot>,
    /// Optional pre-mutation workspace commit heads keyed by `workspace_id`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub touched_workspaces: BTreeMap<String, Option<String>>,
}

impl PreMutationJournalEntry {
    /// Construct an empty durable pre-mutation journal entry for `op_id`.
    pub fn new(op_id: u64, op_kind: impl Into<String>, created_at_unix_ms: u64) -> Self {
        Self {
            schema: "pre_mutation_journal_v1".to_string(),
            rollback_token: format!("rbk_op_{op_id}"),
            op_id,
            op_kind: op_kind.into(),
            created_at_unix_ms,
            touched_apps: BTreeMap::new(),
            touched_workspaces: BTreeMap::new(),
        }
    }
}

/// Summary receipt returned by [`EncryptedVault::rotate_vault_key`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyRotationReceipt {
    /// `true` when the vault key was rotated to a distinct key; `false` if key matched.
    pub rotated: bool,
    /// Vault key epoch prior to rotation.
    pub previous_key_epoch: u64,
    /// Vault key epoch active after rotation.
    pub new_key_epoch: u64,
    /// Total number of encrypted artifacts re-encrypted under the new key.
    pub files_reencrypted: usize,
    /// Per-area count of re-encrypted files (`apps`, `workspaces`, `prefs`, `triggers`, `identity`, `md_workspaces`, `assistant`, `manifest`).
    pub area_counts: BTreeMap<String, usize>,
    /// Confirms the previous in-memory 32-byte key was overwritten with zeros.
    pub old_key_zeroized: bool,
    /// Cloud network egress bytes transmitted during rotation (ALWAYS `0`).
    pub cloud_egress_bytes: u64,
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
    /// Verified platform attestation format (`"apple_app_attest_cbor_v1"` or `"android_key_attestation_x509_v1"`).
    #[serde(default)]
    pub attestation_format: String,
    /// Canonical `65`-byte uncompressed Apple App Attest `credCert` P-256 public key hex (`apple_app_attest_cbor_v1`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_attest_cred_p256_pubkey_hex: Option<String>,
    /// Lowercase `64`-char hex `SHA-256(<TeamID>.<BundleID>)` (`authData.rpIdHash`) for `apple_app_attest_cbor_v1`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_attest_rp_id_hash_hex: Option<String>,
    /// Monotonically increasing Apple App Attest `authenticatorData.signCount` (`Some(0)` at initial enrollment).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_app_attest_sign_count: Option<u32>,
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

/// Monotonic on-disk key-epoch sentinel file synchronized under `.vault.lock` (`#6`).
pub(crate) const VAULT_KEY_EPOCH_FILENAME: &str = ".key_epoch";

/// AES-256-GCM encrypted Micro-App vault with immutable pre-mutation rollback snapshots.
pub struct EncryptedVault {
    root_dir: PathBuf,
    key: Zeroizing<[u8; 32]>,
    opened_key_epoch: AtomicU64,
}

impl std::fmt::Debug for EncryptedVault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EncryptedVault")
            .field("root_dir", &self.root_dir)
            .field("key", &"<redacted-zeroizing-32B>")
            .field(
                "opened_key_epoch",
                &self.opened_key_epoch.load(Ordering::Relaxed),
            )
            .finish()
    }
}

/// Domain-separated recovery key derivation iteration count (`PBKDF2-HMAC-SHA256`, OWASP 2023+ baseline).
pub const RECOVERY_PBKDF2_ITERATIONS: u32 = 210_000;

/// Canonical KDF identifier emitted in `SWPQ1:` v2 and recovery envelopes.
pub const RECOVERY_KDF_V2_ID: &str = "pbkdf2-hmac-sha256-v2";

/// Returns `true` when `key` is too short, all-zero, or matches well-known public/documentation
/// example keys (`000102..1f`, `010203..20`, `deadbeef * 8`, `[0xA7; 32]` former public harness key).
pub fn is_forbidden_weak_or_example_key(key: &[u8]) -> bool {
    if key.len() < 32 || key.iter().all(|&b| b == 0) || key.iter().all(|&b| b == 0xff) {
        return true;
    }
    let head = &key[..32];
    let is_seq_zero = head.iter().enumerate().all(|(i, &b)| b == (i as u8));
    let is_seq_one = head.iter().enumerate().all(|(i, &b)| b == ((i + 1) as u8));
    const DEADBEEF_32: [u8; 32] = [
        0xde, 0xad, 0xbe, 0xef, 0xde, 0xad, 0xbe, 0xef, 0xde, 0xad, 0xbe, 0xef, 0xde, 0xad, 0xbe,
        0xef, 0xde, 0xad, 0xbe, 0xef, 0xde, 0xad, 0xbe, 0xef, 0xde, 0xad, 0xbe, 0xef, 0xde, 0xad,
        0xbe, 0xef,
    ];
    const FORMER_HARNESS_EXAMPLE_KEY_32: [u8; 32] = [0xa7u8; 32];
    let is_deadbeef = head == DEADBEEF_32;
    let is_former_harness_key = head == FORMER_HARNESS_EXAMPLE_KEY_32;
    is_seq_zero || is_seq_one || is_deadbeef || is_former_harness_key
}

/// Pure-Rust RFC 2898 `PBKDF2-HMAC-SHA256` with precomputed inner/outer SHA-256 midstates
/// and `Zeroizing` intermediate state (`0` new external crates).
pub fn pbkdf2_hmac_sha256(password: &[u8], salt: &[u8], iterations: u32, out: &mut [u8]) {
    assert!(iterations >= 1, "PBKDF2 iteration count must be >= 1");
    const BLOCK_SIZE: usize = 64;
    let mut padded_key = Zeroizing::new([0u8; BLOCK_SIZE]);
    if password.len() > BLOCK_SIZE {
        let digest = Sha256::digest(password);
        padded_key[..32].copy_from_slice(&digest);
    } else {
        padded_key[..password.len()].copy_from_slice(password);
    }

    let mut ipad = Zeroizing::new([0x36u8; BLOCK_SIZE]);
    let mut opad = Zeroizing::new([0x5cu8; BLOCK_SIZE]);
    for i in 0..BLOCK_SIZE {
        ipad[i] ^= padded_key[i];
        opad[i] ^= padded_key[i];
    }

    let mut inner_base = Sha256::new();
    inner_base.update(*ipad);
    let mut outer_base = Sha256::new();
    outer_base.update(*opad);

    for (chunk_idx, chunk) in out.chunks_mut(32).enumerate() {
        let block_index = (chunk_idx as u32).saturating_add(1);
        let mut ih = inner_base.clone();
        ih.update(salt);
        ih.update(block_index.to_be_bytes());
        let inner_digest = ih.finalize();

        let mut oh = outer_base.clone();
        oh.update(inner_digest);
        let mut u = Zeroizing::new([0u8; 32]);
        u.copy_from_slice(&oh.finalize());
        let mut t = Zeroizing::new(*u);

        for _ in 1..iterations {
            let mut ih_round = inner_base.clone();
            ih_round.update(*u);
            let inner_round = ih_round.finalize();

            let mut oh_round = outer_base.clone();
            oh_round.update(inner_round);
            u.copy_from_slice(&oh_round.finalize());
            for j in 0..32 {
                t[j] ^= u[j];
            }
        }
        chunk.copy_from_slice(&t[..chunk.len()]);
    }
}

/// Pure-Rust RFC 5869 `HKDF-Expand-SHA256` producing a single domain-separated 32-byte subkey
/// from a 32-byte pseudorandom key (`prk`).
pub fn hkdf_expand_sha256(prk: &[u8; 32], info: &[u8]) -> Zeroizing<[u8; 32]> {
    const BLOCK_SIZE: usize = 64;
    let mut ipad = Zeroizing::new([0x36u8; BLOCK_SIZE]);
    let mut opad = Zeroizing::new([0x5cu8; BLOCK_SIZE]);
    for i in 0..32 {
        ipad[i] ^= prk[i];
        opad[i] ^= prk[i];
    }

    let mut ih = Sha256::new();
    ih.update(*ipad);
    ih.update(info);
    ih.update([0x01u8]);
    let mut inner_digest = Zeroizing::new([0u8; 32]);
    inner_digest.copy_from_slice(&ih.finalize());

    let mut oh = Sha256::new();
    oh.update(*opad);
    oh.update(*inner_digest);
    let mut okm = Zeroizing::new([0u8; 32]);
    okm.copy_from_slice(&oh.finalize());
    okm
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
        if is_forbidden_weak_or_example_key(&*key) {
            return Err(VaultError::WeakKey);
        }
        let root_dir = root_dir.as_ref().to_path_buf();
        ensure_private_dir_confined(&root_dir, &root_dir)?;
        ensure_private_dir_confined(&root_dir, &root_dir.join("apps"))?;
        let initial_epoch = Self::read_on_disk_key_epoch_unlocked(&root_dir)?;
        Ok(Self {
            root_dir,
            key,
            opened_key_epoch: AtomicU64::new(initial_epoch),
        })
    }

    /// Authenticate an existing on-disk vault encrypted under a legacy example/harness key
    /// (e.g. `[0xA7; 32]`, `000102..1f`, `010203..20`, `deadbeef * 8`) and mandatorily
    /// crash-atomically reseal every encrypted artifact to `v2` under `fresh_key` (`P1/P2 #8`).
    ///
    /// Fails closed with [`VaultError::WeakKey`] if `fresh_key` is weak/example or `legacy_key`
    /// is all-zero, and fails closed with [`VaultError::TamperDetected`] without modifying disk
    /// if the directory has zero encrypted artifacts or any artifact fails AES-256-GCM authentication.
    pub fn recover_and_reseal_legacy_example_key_vault(
        root_dir: impl AsRef<Path>,
        legacy_key: Zeroizing<[u8; 32]>,
        fresh_key: Zeroizing<[u8; 32]>,
    ) -> Result<(Self, KeyRotationReceipt), VaultError> {
        if is_forbidden_weak_or_example_key(&*fresh_key) || legacy_key.iter().all(|&b| b == 0) {
            return Err(VaultError::WeakKey);
        }
        if *legacy_key == *fresh_key {
            return Err(VaultError::WeakKey);
        }
        let root_dir = root_dir.as_ref().to_path_buf();
        if !root_dir.exists() || !root_dir.is_dir() {
            return Err(VaultError::Io {
                path: root_dir.display().to_string(),
                reason: "legacy vault recovery requires an existing vault directory".to_string(),
            });
        }
        verify_confined_path_no_symlinks(&root_dir, &root_dir, true)?;
        let initial_epoch = Self::read_on_disk_key_epoch_unlocked(&root_dir)?;
        let mut vault = Self {
            root_dir: root_dir.clone(),
            key: legacy_key,
            opened_key_epoch: AtomicU64::new(initial_epoch),
        };
        let receipt = vault.rotate_vault_key(fresh_key)?;
        if !receipt.rotated || receipt.files_reencrypted == 0 {
            return Err(VaultError::TamperDetected {
                artifact: root_dir.display().to_string(),
                reason:
                    "legacy example-key recovery refused: no encrypted vault artifacts found to authenticate and reseal"
                        .to_string(),
            });
        }
        let _ = crate::migrations::MigrationEngine::migrate_vault(
            &vault,
            &crate::migrations::MigrationOptions {
                quarantine_unreadable_stores: false,
            },
        )
        .map_err(|e| VaultError::TamperDetected {
            artifact: "vault_manifest.enc".to_string(),
            reason: format!("post-reseal v2 schema migration failed: {e}"),
        })?;
        let pq_rel = Path::new("identity").join("pq_root_v2.enc");
        if let Ok(Some(pq_plain)) =
            vault.read_scoped_encrypted_bytes(&pq_rel, "selfware-mobile:v2:pq-identity:root")
        {
            if is_forbidden_weak_or_example_key(&pq_plain) {
                if let Ok(fresh_pq) = crate::pq_identity::PqIdentityMaterial::generate_random() {
                    let _ = fresh_pq.persist_to_vault(&vault);
                }
            }
        }
        Ok((vault, receipt))
    }

    /// Generate a cryptographically random 32-byte key wrapped in [`Zeroizing`].
    pub fn generate_device_key() -> Zeroizing<[u8; 32]> {
        let mut raw = Zeroizing::new([0u8; 32]);
        rand::rng().fill_bytes(&mut *raw);
        if is_forbidden_weak_or_example_key(&*raw) {
            raw[0] ^= 0xa5;
        }
        raw
    }

    /// Deterministically derive a 32-byte key from a passphrase and salt via domain-separated
    /// `PBKDF2-HMAC-SHA256` (`210_000` rounds) + `HKDF-SHA256` subkey expansion.
    pub fn derive_key_from_passphrase(passphrase: &[u8], salt: &[u8]) -> Zeroizing<[u8; 32]> {
        let mut domain_salt = Vec::with_capacity(32 + salt.len());
        domain_salt.extend_from_slice(b"selfware-mobile-vault-kdf-v2:");
        domain_salt.extend_from_slice(salt);
        let mut prk = Zeroizing::new([0u8; 32]);
        pbkdf2_hmac_sha256(
            passphrase,
            &domain_salt,
            RECOVERY_PBKDF2_ITERATIONS,
            &mut *prk,
        );
        hkdf_expand_sha256(&prk, b"selfware-mobile:vault-passphrase-subkey-v2")
    }

    /// Return the vault's root directory path.
    pub fn root_dir(&self) -> &Path {
        &self.root_dir
    }

    /// Returns `true` when the in-memory 32-byte encryption key has been zeroized.
    pub fn is_key_zeroized(&self) -> bool {
        self.key.iter().all(|&b| b == 0)
    }

    /// Return the monotonic `key_epoch` observed by this handle when opened or last rotated (`#6`).
    pub fn opened_key_epoch(&self) -> u64 {
        self.opened_key_epoch.load(Ordering::Acquire)
    }

    pub(crate) fn set_opened_key_epoch(&self, new_epoch: u64) {
        self.opened_key_epoch.store(new_epoch, Ordering::Release);
    }

    pub(crate) fn read_on_disk_key_epoch_unlocked(root_dir: &Path) -> Result<u64, VaultError> {
        let epoch_path = root_dir.join(VAULT_KEY_EPOCH_FILENAME);
        match fs::symlink_metadata(&epoch_path) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                    return Err(VaultError::Io {
                        path: epoch_path.display().to_string(),
                        reason: "refusing symlinked or non-regular .key_epoch".to_string(),
                    });
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(1),
            Err(e) => {
                return Err(VaultError::Io {
                    path: epoch_path.display().to_string(),
                    reason: e.to_string(),
                });
            }
        }
        let raw = read_regular_file_confined_with_cap(root_dir, &epoch_path, 64)?;
        let text = std::str::from_utf8(&raw).map_err(|e| VaultError::TamperDetected {
            artifact: VAULT_KEY_EPOCH_FILENAME.to_string(),
            reason: format!("invalid UTF-8 in .key_epoch: {e}"),
        })?;
        let parsed = text
            .trim()
            .parse::<u64>()
            .map_err(|e| VaultError::TamperDetected {
                artifact: VAULT_KEY_EPOCH_FILENAME.to_string(),
                reason: format!("malformed integer in .key_epoch: {e}"),
            })?;
        if parsed == 0 {
            return Err(VaultError::TamperDetected {
                artifact: VAULT_KEY_EPOCH_FILENAME.to_string(),
                reason: ".key_epoch must be >= 1".to_string(),
            });
        }
        Ok(parsed)
    }

    pub(crate) fn write_on_disk_key_epoch_unlocked(
        root_dir: &Path,
        epoch: u64,
    ) -> Result<(), VaultError> {
        let epoch_path = root_dir.join(VAULT_KEY_EPOCH_FILENAME);
        let payload = format!("{epoch}\n");
        atomic_write_file_confined(root_dir, &epoch_path, payload.as_bytes())
    }

    fn verify_not_stale_key_epoch_unlocked(&self) -> Result<(), VaultError> {
        let current_epoch = Self::read_on_disk_key_epoch_unlocked(&self.root_dir)?;
        let opened_epoch = self.opened_key_epoch.load(Ordering::Acquire);
        if current_epoch != opened_epoch {
            return Err(VaultError::StaleKeyEpoch {
                opened_epoch,
                current_epoch,
            });
        }
        Ok(())
    }

    pub(crate) fn vault_key_bytes(&self) -> &[u8; 32] {
        &self.key
    }

    pub(crate) fn replace_vault_key_after_rotation(
        &mut self,
        new_key: Zeroizing<[u8; 32]>,
        new_epoch: u64,
    ) -> Result<(), VaultError> {
        if is_forbidden_weak_or_example_key(&*new_key) {
            return Err(VaultError::WeakKey);
        }
        Self::write_on_disk_key_epoch_unlocked(&self.root_dir, new_epoch)?;
        (*self.key).zeroize();
        self.key = new_key;
        self.opened_key_epoch.store(new_epoch, Ordering::Release);
        Ok(())
    }

    /// Re-seed a wiped [`EncryptedVault`] with a fresh non-zero 32-byte device key
    /// and recreate its private `apps/` directory structure.
    ///
    /// Rejects all-zero or public-example keys with [`VaultError::WeakKey`].
    pub fn rekey_after_wipe(&mut self, new_key: Zeroizing<[u8; 32]>) -> Result<(), VaultError> {
        if is_forbidden_weak_or_example_key(&*new_key) {
            return Err(VaultError::WeakKey);
        }
        ensure_private_dir_confined(&self.root_dir, &self.root_dir)?;
        ensure_private_dir_confined(&self.root_dir, &self.root_dir.join("apps"))?;
        let _guard = self.acquire_flock(VaultLockMode::Exclusive)?;
        let current_epoch = Self::read_on_disk_key_epoch_unlocked(&self.root_dir)?;
        let next_epoch = current_epoch.saturating_add(1);
        Self::write_on_disk_key_epoch_unlocked(&self.root_dir, next_epoch)?;
        self.key = new_key;
        self.opened_key_epoch.store(next_epoch, Ordering::Release);
        Ok(())
    }

    /// Return the on-disk directory path for a validated `app_id`.
    pub fn app_dir(&self, app_id: &str) -> Result<PathBuf, VaultError> {
        validate_app_id(app_id)?;
        Ok(self.root_dir.join("apps").join(app_id))
    }

    /// Load or atomically provision an AES-256-GCM encrypted 32-byte Ed25519 device identity
    /// seed (`mesh_identity.enc`) wrapped in [`Zeroizing`].
    ///
    /// Serialized under `<vault>/.vault.lock` via OS `flock` so concurrent `SwMobileHandle`
    /// instances NEVER race or overwrite `mesh_identity.enc`.
    pub fn load_or_create_mesh_identity_seed(&self) -> Result<Zeroizing<[u8; 32]>, VaultError> {
        if self.is_key_zeroized() {
            return Err(VaultError::WeakKey);
        }
        let _guard = self.acquire_flock(VaultLockMode::Exclusive)?;
        let identity_path = self.root_dir.join("mesh_identity.enc");
        if confined_path_exists(&self.root_dir, &identity_path)? {
            let blob = read_regular_file_confined(&self.root_dir, &identity_path)?;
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
        atomic_write_file_confined(&self.root_dir, &identity_path, &ciphertext)?;
        Ok(seed)
    }

    /// Atomically encrypt and persist a verified [`EnrolledHardwareBiometricRecord`] under
    /// `<vault>/mesh_biometric.enc` while holding `<vault>/.vault.lock`.
    pub fn save_enrolled_hardware_biometric(
        &self,
        record: &EnrolledHardwareBiometricRecord,
    ) -> Result<(), VaultError> {
        if self.is_key_zeroized() {
            return Err(VaultError::WeakKey);
        }
        let _guard = self.acquire_flock(VaultLockMode::Exclusive)?;
        let path = self.root_dir.join("mesh_biometric.enc");
        let plaintext = Zeroizing::new(serde_json::to_vec(record)?);
        let ciphertext = self.encrypt_bytes("_mesh_biometric", "p256_enrollment", &plaintext)?;
        atomic_write_file_confined(&self.root_dir, &path, &ciphertext)
    }

    /// Load and decrypt `<vault>/mesh_biometric.enc` if present.
    pub fn load_enrolled_hardware_biometric(
        &self,
    ) -> Result<Option<EnrolledHardwareBiometricRecord>, VaultError> {
        if self.is_key_zeroized() {
            return Err(VaultError::WeakKey);
        }
        let _guard = self.acquire_flock_if_root_exists(VaultLockMode::Shared)?;
        let path = self.root_dir.join("mesh_biometric.enc");
        if !confined_path_exists(&self.root_dir, &path)? {
            return Ok(None);
        }
        let blob = read_regular_file_confined(&self.root_dir, &path)?;
        let plaintext = Zeroizing::new(self.decrypt_bytes(
            "_mesh_biometric",
            "p256_enrollment",
            &blob,
            "mesh_biometric.enc",
        )?);
        let record: EnrolledHardwareBiometricRecord =
            serde_json::from_slice(&plaintext).map_err(|e| VaultError::TamperDetected {
                artifact: "mesh_biometric.enc".to_string(),
                reason: format!("corrupt hardware biometric record JSON: {e}"),
            })?;
        Ok(Some(record))
    }

    /// Atomically encrypt and persist a [`VaultPairedMeshSession`] under
    /// `<vault>/mesh_paired_session.enc` while holding `<vault>/.vault.lock`.
    pub fn save_paired_mesh_session(
        &self,
        session: &VaultPairedMeshSession,
    ) -> Result<(), VaultError> {
        if self.is_key_zeroized() {
            return Err(VaultError::WeakKey);
        }
        let _guard = self.acquire_flock(VaultLockMode::Exclusive)?;
        let path = self.root_dir.join("mesh_paired_session.enc");
        let plaintext = Zeroizing::new(serde_json::to_vec(session)?);
        let ciphertext = self.encrypt_bytes("_mesh_session", "paired_ack", &plaintext)?;
        atomic_write_file_confined(&self.root_dir, &path, &ciphertext)
    }

    /// Load and decrypt `<vault>/mesh_paired_session.enc` if present.
    pub fn load_paired_mesh_session(&self) -> Result<Option<VaultPairedMeshSession>, VaultError> {
        if self.is_key_zeroized() {
            return Err(VaultError::WeakKey);
        }
        let _guard = self.acquire_flock_if_root_exists(VaultLockMode::Shared)?;
        let path = self.root_dir.join("mesh_paired_session.enc");
        if !confined_path_exists(&self.root_dir, &path)? {
            return Ok(None);
        }
        let blob = read_regular_file_confined(&self.root_dir, &path)?;
        let plaintext = Zeroizing::new(self.decrypt_bytes(
            "_mesh_session",
            "paired_ack",
            &blob,
            "mesh_paired_session.enc",
        )?);
        let session: VaultPairedMeshSession =
            serde_json::from_slice(&plaintext).map_err(|e| VaultError::TamperDetected {
                artifact: "mesh_paired_session.enc".to_string(),
                reason: format!("corrupt paired mesh session JSON: {e}"),
            })?;
        Ok(Some(session))
    }

    /// Cryptographically wipe and delete `<vault>/mesh_paired_session.enc` if present.
    pub fn clear_paired_mesh_session(&self) -> Result<bool, VaultError> {
        if self.is_key_zeroized() {
            return Err(VaultError::WeakKey);
        }
        let _guard = self.acquire_flock_if_root_exists(VaultLockMode::Exclusive)?;
        let path = self.root_dir.join("mesh_paired_session.enc");
        if !confined_path_exists(&self.root_dir, &path)? {
            return Ok(false);
        }
        verify_confined_path_no_symlinks(&self.root_dir, &path, false)?;
        wipe_single_path(&path)?;
        sync_dir_path_nofollow(&self.root_dir)?;
        Ok(true)
    }

    /// Cryptographically wipe and delete `<vault>/mesh_biometric.enc` if present.
    pub fn clear_enrolled_hardware_biometric(&self) -> Result<bool, VaultError> {
        if self.is_key_zeroized() {
            return Err(VaultError::WeakKey);
        }
        let _guard = self.acquire_flock_if_root_exists(VaultLockMode::Exclusive)?;
        let path = self.root_dir.join("mesh_biometric.enc");
        if !confined_path_exists(&self.root_dir, &path)? {
            return Ok(false);
        }
        verify_confined_path_no_symlinks(&self.root_dir, &path, false)?;
        wipe_single_path(&path)?;
        sync_dir_path_nofollow(&self.root_dir)?;
        Ok(true)
    }

    /// Atomically encrypt and persist the authoritative [`crate::privacy::PrivacyLedger`] under
    /// `<vault>/privacy_ledger.enc` while holding `<vault>/.vault.lock`, propagating all I/O errors.
    pub fn save_privacy_ledger<T: Serialize>(&self, ledger: &T) -> Result<(), VaultError> {
        if self.is_key_zeroized() {
            return Err(VaultError::WeakKey);
        }
        let _guard = self.acquire_flock(VaultLockMode::Exclusive)?;
        let path = self.root_dir.join("privacy_ledger.enc");
        let plaintext = Zeroizing::new(serde_json::to_vec(ledger)?);
        let ciphertext = self.encrypt_bytes("_privacy_ledger", "ledger_v1", &plaintext)?;
        atomic_write_file_confined(&self.root_dir, &path, &ciphertext)
    }

    /// Load and decrypt `<vault>/privacy_ledger.enc` if present.
    pub fn load_privacy_ledger<T: serde::de::DeserializeOwned>(
        &self,
    ) -> Result<Option<T>, VaultError> {
        if self.is_key_zeroized() {
            return Err(VaultError::WeakKey);
        }
        let _guard = self.acquire_flock_if_root_exists(VaultLockMode::Shared)?;
        let path = self.root_dir.join("privacy_ledger.enc");
        if !confined_path_exists(&self.root_dir, &path)? {
            return Ok(None);
        }
        let blob = read_regular_file_confined(&self.root_dir, &path)?;
        let plaintext = Zeroizing::new(self.decrypt_bytes(
            "_privacy_ledger",
            "ledger_v1",
            &blob,
            "privacy_ledger.enc",
        )?);
        let ledger: T =
            serde_json::from_slice(&plaintext).map_err(|e| VaultError::TamperDetected {
                artifact: "privacy_ledger.enc".to_string(),
                reason: format!("corrupt privacy ledger JSON: {e}"),
            })?;
        Ok(Some(ledger))
    }

    /// Atomically write an export file inside `<vault_root>/exports/<relative_under_exports>`
    /// while holding the cooperative exclusive vault lock (`<vault>/.vault.lock`), traversing
    /// parent components via `O_NOFOLLOW | O_DIRECTORY` descriptors, writing via temp file +
    /// `sync_all()` + `rename()` + parent directory `sync_all()`, and propagating directory
    /// `fsync` errors.
    pub fn write_export_file_atomic_locked(
        &self,
        relative_under_exports: &Path,
        bytes: &[u8],
    ) -> Result<PathBuf, VaultError> {
        validate_relative_vault_path(relative_under_exports)?;
        let _guard = self.acquire_flock(VaultLockMode::Exclusive)?;
        let exports_root = self.root_dir.join("exports");
        let target = exports_root.join(relative_under_exports);
        let parent = target.parent().ok_or_else(|| VaultError::Io {
            path: target.display().to_string(),
            reason: "export target has no parent directory".to_string(),
        })?;
        ensure_private_dir_confined(&self.root_dir, parent)?;
        atomic_write_file_confined(&self.root_dir, &target, bytes)?;
        Ok(target)
    }

    /// Atomically wipe and unlink a legacy export file inside `<vault_root>/exports/<relative_under_exports>`
    /// while holding the exclusive vault lock (`<vault>/.vault.lock`) and enforcing `O_NOFOLLOW` confinement.
    pub fn remove_export_file_atomic_locked(
        &self,
        relative_under_exports: &Path,
    ) -> Result<bool, VaultError> {
        validate_relative_vault_path(relative_under_exports)?;
        let _guard = self.acquire_flock_if_root_exists(VaultLockMode::Exclusive)?;
        let exports_root = self.root_dir.join("exports");
        let target = exports_root.join(relative_under_exports);
        if !confined_path_exists(&self.root_dir, &target)? {
            return Ok(false);
        }
        verify_confined_path_no_symlinks(&self.root_dir, &target, false)?;
        wipe_single_path(&target)?;
        if let Some(parent) = target.parent() {
            let _ = sync_dir_path_nofollow(parent);
        }
        Ok(true)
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
        let _guard = self.acquire_flock_if_root_exists(VaultLockMode::Shared)?;
        let path = self.app_dir(app_id)?.join(filename);
        if !confined_path_exists(&self.root_dir, &path)? {
            return Err(VaultError::AppNotFound {
                app_id: app_id.to_string(),
            });
        }
        let blob = read_regular_file_confined(&self.root_dir, &path)?;
        if blob.len() < MIN_BLOB_LEN || &blob[..4] != VAULT_MAGIC || blob[4] != VAULT_FORMAT_VERSION
        {
            return Err(VaultError::TamperDetected {
                artifact: path.display().to_string(),
                reason: "stored vault artifact failed SWMV\\x01 envelope verification".to_string(),
            });
        }
        Ok(blob)
    }

    /// Acquire an OS advisory `flock` (`LOCK_SH` or `LOCK_EX`) on `<vault_root>/.vault.lock`
    /// opened with `O_CREAT | O_RDWR | O_CLOEXEC | O_NOFOLLOW` and mode `0o600` (`P1 #7`).
    pub fn acquire_flock(&self, mode: VaultLockMode) -> Result<VaultFlockGuard, VaultError> {
        if mode == VaultLockMode::Exclusive {
            ensure_private_dir_confined(&self.root_dir, &self.root_dir)?;
        }
        self.acquire_flock_if_root_exists(mode)?
            .ok_or_else(|| VaultError::Io {
                path: self.root_dir.display().to_string(),
                reason: "vault root directory does not exist".to_string(),
            })
    }

    fn acquire_flock_if_root_exists(
        &self,
        mode: VaultLockMode,
    ) -> Result<Option<VaultFlockGuard>, VaultError> {
        match fs::symlink_metadata(&self.root_dir) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                    return Err(VaultError::Io {
                        path: self.root_dir.display().to_string(),
                        reason: "refusing to lock symlinked or non-directory vault root"
                            .to_string(),
                    });
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => {
                return Err(VaultError::Io {
                    path: self.root_dir.display().to_string(),
                    reason: e.to_string(),
                });
            }
        }

        let lock_path = self.root_dir.join(VAULT_FLOCK_FILENAME);
        if let Ok(lock_meta) = fs::symlink_metadata(&lock_path) {
            if lock_meta.file_type().is_symlink() || !lock_meta.file_type().is_file() {
                return Err(VaultError::Io {
                    path: lock_path.display().to_string(),
                    reason: "refusing symlinked or non-regular .vault.lock".to_string(),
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
        let file = opts.open(&lock_path).map_err(|e| VaultError::Io {
            path: lock_path.display().to_string(),
            reason: e.to_string(),
        })?;
        let file_meta = file.metadata().map_err(|e| VaultError::Io {
            path: lock_path.display().to_string(),
            reason: e.to_string(),
        })?;
        if !file_meta.file_type().is_file() {
            return Err(VaultError::Io {
                path: lock_path.display().to_string(),
                reason: "opened .vault.lock is not a regular file".to_string(),
            });
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            use std::os::unix::io::AsRawFd;
            let key = (file_meta.dev(), file_meta.ino());
            if let Some(existing_arc) = THREAD_HELD_EXCLUSIVE_FLOCKS
                .try_with(|map| map.borrow().get(&key).and_then(Weak::upgrade))
                .ok()
                .flatten()
            {
                drop(file);
                if mode == VaultLockMode::Exclusive {
                    self.verify_not_stale_key_epoch_unlocked()?;
                }
                return Ok(Some(VaultFlockGuard {
                    _handle: existing_arc,
                    reentrant_key: Some(key),
                    mode,
                }));
            }
            let op = match mode {
                VaultLockMode::Shared => libc::LOCK_SH,
                VaultLockMode::Exclusive => libc::LOCK_EX,
            };
            loop {
                // SAFETY: `file.as_raw_fd()` is a valid open file descriptor owned by `file`.
                let rc = unsafe { libc::flock(file.as_raw_fd(), op) };
                if rc == 0 {
                    break;
                }
                let err = std::io::Error::last_os_error();
                if err.kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(VaultError::Io {
                    path: lock_path.display().to_string(),
                    reason: format!("flock({mode:?}) failed: {err}"),
                });
            }
            let handle = Arc::new(RawFlockHandle { file });
            let reentrant_key = if mode == VaultLockMode::Exclusive {
                let _ = THREAD_HELD_EXCLUSIVE_FLOCKS.try_with(|map| {
                    map.borrow_mut().insert(key, Arc::downgrade(&handle));
                });
                Some(key)
            } else {
                None
            };
            let guard = VaultFlockGuard {
                _handle: handle,
                reentrant_key,
                mode,
            };
            if mode == VaultLockMode::Exclusive {
                self.verify_not_stale_key_epoch_unlocked()?;
            }
            Ok(Some(guard))
        }

        #[cfg(not(unix))]
        {
            let guard = VaultFlockGuard {
                _handle: Arc::new(RawFlockHandle { file }),
                mode,
            };
            if mode == VaultLockMode::Exclusive {
                self.verify_not_stale_key_epoch_unlocked()?;
            }
            Ok(Some(guard))
        }
    }

    /// Read the current persisted monotonic CAS revision for `app_id` (`Ok(None)` when absent).
    pub fn current_bundle_revision(&self, app_id: &str) -> Result<Option<u64>, VaultError> {
        validate_app_id(app_id)?;
        let _guard = self.acquire_flock_if_root_exists(VaultLockMode::Shared)?;
        match self.load_bundle_envelope_unlocked(app_id) {
            Ok(env) => Ok(Some(env.effective_revision())),
            Err(VaultError::AppNotFound { .. }) => Ok(None),
            Err(err) => Err(err),
        }
    }

    fn compute_next_monotonic_revision_unlocked(&self, app_id: &str, floor: Option<u64>) -> u64 {
        let mut max_seen = floor.unwrap_or(0);
        if let Ok(curr) = self.load_bundle_envelope_unlocked(app_id) {
            max_seen = max_seen.max(curr.effective_revision()).max(curr.version);
        }
        if let Ok(snap_versions) = self.list_snapshot_versions_unlocked(app_id) {
            for v in snap_versions {
                max_seen = max_seen.max(v);
                if let Ok((snap_env, _)) = self.load_verified_snapshot_pair_unlocked(app_id, v) {
                    max_seen = max_seen
                        .max(snap_env.effective_revision())
                        .max(snap_env.version);
                }
            }
        }
        max_seen.saturating_add(1)
    }

    /// Validate and atomically save a [`MicroAppBundle`] to `bundle.enc` under an exclusive OS `flock`.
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
        let _guard = self.acquire_flock(VaultLockMode::Exclusive)?;
        let (version, _new_rev) = self.save_bundle_unlocked(bundle, privacy_mode, false)?;
        Ok(version)
    }

    /// Optimistic compare-and-swap bundle save under [`PrivacyMode::SovereignDeviceOnly`] and
    /// an exclusive OS `flock` (`P1 #7`).
    ///
    /// - Pass `expected_revision: None` (or `Some(0)`) when creating a brand-new Micro-App.
    /// - Pass `expected_revision: Some(rev)` matching the latest revision returned by
    ///   [`Self::save_bundle_cas`] / [`Self::current_bundle_revision`] when updating.
    /// - Rejects stale concurrent writers fail-closed with [`VaultError::RevisionConflict`]
    ///   and returns the newly committed monotonic revision (`>= 1`) on success.
    pub fn save_bundle_cas(
        &self,
        bundle: &MicroAppBundle,
        expected_revision: Option<u64>,
    ) -> Result<u64, VaultError> {
        self.save_bundle_cas_with_mode(bundle, PrivacyMode::SovereignDeviceOnly, expected_revision)
    }

    /// Variant of [`Self::save_bundle_cas`] accepting an explicit [`PrivacyMode`].
    pub fn save_bundle_cas_with_mode(
        &self,
        bundle: &MicroAppBundle,
        privacy_mode: PrivacyMode,
        expected_revision: Option<u64>,
    ) -> Result<u64, VaultError> {
        if self.is_key_zeroized() {
            return Err(VaultError::WeakKey);
        }
        validate_micro_app_bundle(bundle, privacy_mode)?;

        let _guard = self.acquire_flock(VaultLockMode::Exclusive)?;
        let app_dir = self.app_dir(&bundle.id)?;
        let bundle_path = app_dir.join("bundle.enc");

        if confined_path_exists(&self.root_dir, &bundle_path)? {
            let prev_env = self.load_bundle_envelope_unlocked(&bundle.id)?;
            let actual = prev_env.effective_revision();
            match expected_revision {
                Some(exp) if exp == actual => {}
                other => {
                    return Err(VaultError::RevisionConflict {
                        expected: other.unwrap_or(0),
                        actual,
                    });
                }
            }
            if bundle.version < prev_env.version {
                return Err(VaultError::VersionRegression {
                    app_id: bundle.id.clone(),
                    current_version: prev_env.version,
                    new_version: bundle.version,
                });
            }
            let mut effective_bundle = bundle.clone();
            if effective_bundle.version == prev_env.version {
                effective_bundle.version = prev_env.version.saturating_add(1);
                validate_micro_app_bundle(&effective_bundle, privacy_mode)?;
            }
            let (_ver, new_rev) =
                self.save_bundle_unlocked(&effective_bundle, privacy_mode, true)?;
            Ok(new_rev)
        } else {
            if let Some(exp) = expected_revision.filter(|&r| r != 0) {
                return Err(VaultError::RevisionConflict {
                    expected: exp,
                    actual: 0,
                });
            }
            let (_ver, new_rev) = self.save_bundle_unlocked(bundle, privacy_mode, true)?;
            Ok(new_rev)
        }
    }

    fn save_bundle_unlocked(
        &self,
        bundle: &MicroAppBundle,
        privacy_mode: PrivacyMode,
        include_data_snapshot: bool,
    ) -> Result<(u64, u64), VaultError> {
        if self.is_key_zeroized() {
            return Err(VaultError::WeakKey);
        }
        validate_micro_app_bundle(bundle, privacy_mode)?;

        let app_dir = self.app_dir(&bundle.id)?;
        let snapshots_dir = app_dir.join("snapshots");
        ensure_private_dir_confined(&self.root_dir, &app_dir)?;
        ensure_private_dir_confined(&self.root_dir, &snapshots_dir)?;

        let bundle_path = app_dir.join("bundle.enc");
        let prev_rev = if confined_path_exists(&self.root_dir, &bundle_path)? {
            let prev_env = self.load_bundle_envelope_unlocked(&bundle.id)?;
            if bundle.version <= prev_env.version {
                return Err(VaultError::VersionRegression {
                    app_id: bundle.id.clone(),
                    current_version: prev_env.version,
                    new_version: bundle.version,
                });
            }
            self.archive_snapshot_pair_unlocked(&bundle.id, &prev_env, include_data_snapshot)?;
            Some(prev_env.effective_revision())
        } else {
            None
        };

        let new_revision = self
            .compute_next_monotonic_revision_unlocked(&bundle.id, prev_rev)
            .max(bundle.version);
        let envelope = build_envelope_with_revision(bundle, new_revision)?;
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

        Ok((bundle.version, new_revision))
    }

    /// Save a new Micro-App (version 1) or automatically bump `version = current + 1`
    /// when upgrading an existing Micro-App, creating immutable pre-mutation snapshots of
    /// both `bundle.enc` (`snapshots/v<N>.enc`) and `data.enc` (`snapshots/v<N>.data.enc`).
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
        if self.is_key_zeroized() {
            return Err(VaultError::WeakKey);
        }
        validate_app_id(&bundle.id)?;
        let _guard = self.acquire_flock(VaultLockMode::Exclusive)?;
        let bundle_path = self.app_dir(&bundle.id)?.join("bundle.enc");
        if confined_path_exists(&self.root_dir, &bundle_path)? {
            let prev = self.load_bundle_envelope_unlocked(&bundle.id)?;
            if let Some(exp) = expected_prev_version {
                if prev.version != exp {
                    return Err(VaultError::RevisionConflict {
                        expected: exp,
                        actual: prev.version,
                    });
                }
            }
            bundle.version = prev.version.saturating_add(1);
        } else {
            if let Some(exp) = expected_prev_version {
                if exp != 0 {
                    return Err(VaultError::RevisionConflict {
                        expected: exp,
                        actual: 0,
                    });
                }
            }
            if bundle.version == 0 {
                bundle.version = 1;
            }
        }
        validate_micro_app_bundle(&bundle, privacy_mode)?;
        self.save_bundle_unlocked(&bundle, privacy_mode, true)?;
        Ok(bundle)
    }

    /// Decrypt and verify `bundle.enc` for `app_id`, returning the full [`StoredBundleEnvelope`].
    pub fn load_bundle_envelope(&self, app_id: &str) -> Result<StoredBundleEnvelope, VaultError> {
        validate_app_id(app_id)?;
        let _guard = self.acquire_flock_if_root_exists(VaultLockMode::Shared)?;
        self.load_bundle_envelope_unlocked(app_id)
    }

    fn load_bundle_envelope_unlocked(
        &self,
        app_id: &str,
    ) -> Result<StoredBundleEnvelope, VaultError> {
        validate_app_id(app_id)?;
        let bundle_path = self.app_dir(app_id)?.join("bundle.enc");
        if !confined_path_exists(&self.root_dir, &bundle_path)? {
            return Err(VaultError::AppNotFound {
                app_id: app_id.to_string(),
            });
        }
        let raw = read_regular_file_confined(&self.root_dir, &bundle_path)?;
        let plaintext = Zeroizing::new(self.decrypt_bytes(app_id, "bundle", &raw, "bundle.enc")?);
        let artifact = format!("{app_id}/bundle.enc");
        check_json_schema_version(&plaintext, &artifact, BUNDLE_ENVELOPE_SCHEMA_VERSION)?;
        let env: StoredBundleEnvelope =
            serde_json::from_slice(&plaintext).map_err(|e| VaultError::TamperDetected {
                artifact: artifact.clone(),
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
        let _guard = self.acquire_flock_if_root_exists(VaultLockMode::Shared)?;
        self.load_data_unlocked(app_id)
    }

    fn load_data_unlocked(&self, app_id: &str) -> Result<MicroAppDataStore, VaultError> {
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
        let artifact = format!("{app_id}/data.enc");
        check_json_schema_version(&plaintext, &artifact, DATA_STORE_SCHEMA_VERSION)?;
        let store: MicroAppDataStore =
            serde_json::from_slice(&plaintext).map_err(|e| VaultError::TamperDetected {
                artifact: artifact.clone(),
                reason: format!("corrupt data JSON: {e}"),
            })?;
        validate_data_store_integrity(app_id, &store, &artifact)?;
        Ok(store)
    }

    /// Atomically encrypt and persist `data.enc` for `app_id`.
    pub fn save_data(&self, app_id: &str, data: &MicroAppDataStore) -> Result<(), VaultError> {
        if self.is_key_zeroized() {
            return Err(VaultError::WeakKey);
        }
        validate_app_id(app_id)?;
        let _guard = self.acquire_flock(VaultLockMode::Exclusive)?;
        self.save_data_unlocked(app_id, data)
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
        if self.is_key_zeroized() {
            return Err(VaultError::WeakKey);
        }
        validate_app_id(app_id)?;
        let _guard = self.acquire_flock(VaultLockMode::Exclusive)?;
        let app_dir = self.app_dir(app_id)?;
        if !confined_path_exists(&self.root_dir, &app_dir.join("bundle.enc"))? {
            return Err(VaultError::AppNotFound {
                app_id: app_id.to_string(),
            });
        }
        let data_path = app_dir.join("data.enc");
        if confined_path_exists(&self.root_dir, &data_path)? {
            match self.load_data_unlocked(app_id) {
                Ok(current) => {
                    if let Some(exp) = expected_revision {
                        if current.revision != exp {
                            return Err(VaultError::RevisionConflict {
                                expected: exp,
                                actual: current.revision,
                            });
                        }
                    }
                    if data.revision < current.revision {
                        return Err(VaultError::RevisionConflict {
                            expected: current.revision,
                            actual: data.revision,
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
                    expected: exp,
                    actual: 0,
                });
            }
        }
        self.save_data_unlocked(app_id, data)?;
        Ok(data.revision)
    }

    fn save_data_unlocked(&self, app_id: &str, data: &MicroAppDataStore) -> Result<(), VaultError> {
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
        validate_data_store_integrity(app_id, data, &format!("{app_id}/data.enc"))?;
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
        if self.is_key_zeroized() {
            return Err(VaultError::WeakKey);
        }
        validate_app_id(app_id)?;
        validate_record_id(record_id)?;
        let _guard = self.acquire_flock(VaultLockMode::Exclusive)?;

        let mut store = self.load_data_unlocked(app_id)?;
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
        validate_data_store_integrity(app_id, data, "checkpoint/data")?;

        let _guard = self.acquire_flock(VaultLockMode::Exclusive)?;
        let app_dir = self.app_dir(app_id)?;
        let snapshots_dir = app_dir.join("snapshots");
        ensure_private_dir_confined(&self.root_dir, &app_dir)?;
        ensure_private_dir_confined(&self.root_dir, &snapshots_dir)?;

        let bundle_path = app_dir.join("bundle.enc");
        let mut active_rev = Some(envelope.effective_revision());
        if confined_path_exists(&self.root_dir, &bundle_path)? {
            if let Ok(current) = self.load_bundle_envelope_unlocked(app_id) {
                active_rev = Some(
                    current
                        .effective_revision()
                        .max(envelope.effective_revision()),
                );
                if current.version != envelope.version {
                    self.archive_snapshot_pair_unlocked(app_id, &current, true)?;
                }
            }
        }

        let mut restored_env = envelope.clone();
        restored_env.revision = self.compute_next_monotonic_revision_unlocked(app_id, active_rev);
        let bundle_plain = Zeroizing::new(serde_json::to_vec(&restored_env)?);
        let bundle_cipher = self.encrypt_bytes(app_id, "bundle", &bundle_plain)?;
        let data_plain = Zeroizing::new(serde_json::to_vec(data)?);
        let data_cipher = self.encrypt_bytes(app_id, "data", &data_plain)?;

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
        let _guard = self.acquire_flock_if_root_exists(VaultLockMode::Exclusive)?;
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

        let md_workspaces_dir = self.root_dir.join("md_workspaces");
        if md_workspaces_dir.exists() || md_workspaces_dir.symlink_metadata().is_ok() {
            let (f, d) = wipe_tree_recursive(&md_workspaces_dir)?;
            files_wiped = files_wiped.saturating_add(f);
            dirs_removed = dirs_removed.saturating_add(d);
        }

        let assistant_dir = self.root_dir.join("assistant");
        if assistant_dir.exists() || assistant_dir.symlink_metadata().is_ok() {
            let (f, d) = wipe_tree_recursive(&assistant_dir)?;
            files_wiped = files_wiped.saturating_add(f);
            dirs_removed = dirs_removed.saturating_add(d);
        }

        let coach_dir = self.root_dir.join("coach");
        if coach_dir.exists() || coach_dir.symlink_metadata().is_ok() {
            let (f, d) = wipe_tree_recursive(&coach_dir)?;
            files_wiped = files_wiped.saturating_add(f);
            dirs_removed = dirs_removed.saturating_add(d);
        }

        let staging_dir = self.root_dir.join("migration_staging");
        if staging_dir.exists() || staging_dir.symlink_metadata().is_ok() {
            let (f, d) = wipe_tree_recursive(&staging_dir)?;
            files_wiped = files_wiped.saturating_add(f);
            dirs_removed = dirs_removed.saturating_add(d);
        }

        let quarantine_dir = self.root_dir.join("quarantine");
        if quarantine_dir.exists() || quarantine_dir.symlink_metadata().is_ok() {
            let (f, d) = wipe_tree_recursive(&quarantine_dir)?;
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
                if fname.ends_with(".enc") || fname.contains(".tmp.") || fname == ".migration.lock"
                {
                    wipe_single_path(&path)?;
                    files_wiped = files_wiped.saturating_add(1);
                }
            }
            // B-P2-6: Advance and persist `.key_epoch` tombstone across cryptographic wipe so any
            // second pre-wipe live `EncryptedVault` handle holding the old key is permanently
            // fenced out with `VaultError::StaleKeyEpoch` and cannot repopulate the wiped vault.
            let current_epoch = Self::read_on_disk_key_epoch_unlocked(&self.root_dir)?;
            let tombstone_epoch = current_epoch.max(self.opened_key_epoch()).saturating_add(1);
            Self::write_on_disk_key_epoch_unlocked(&self.root_dir, tombstone_epoch)?;
            self.opened_key_epoch
                .store(tombstone_epoch, Ordering::Release);
            sync_dir_path_nofollow(&self.root_dir)?;
        }

        (*self.key).zeroize();
        Ok(WipeReceipt {
            files_wiped,
            dirs_removed,
            key_zeroized: self.is_key_zeroized(),
        })
    }

    /// Validate a record against the Micro-App's SWL guardrails and append it atomically
    /// to `data.enc` under an exclusive OS `flock`.
    pub fn append_record(
        &self,
        app_id: &str,
        collection: &str,
        record: serde_json::Value,
    ) -> Result<MicroAppDataStore, VaultError> {
        if self.is_key_zeroized() {
            return Err(VaultError::WeakKey);
        }
        validate_app_id(app_id)?;
        let _guard = self.acquire_flock(VaultLockMode::Exclusive)?;
        let bundle = self.load_bundle_envelope_unlocked(app_id)?.bundle;
        let mut store = self.load_data_unlocked(app_id)?;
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
        self.save_data_unlocked(app_id, &store)?;
        Ok(store)
    }

    /// List sorted valid Micro-App identifiers persisted in the vault.
    pub fn list_app_ids(&self) -> Result<Vec<String>, VaultError> {
        let _guard = self.acquire_flock_if_root_exists(VaultLockMode::Shared)?;
        self.list_app_ids_unlocked()
    }

    fn list_app_ids_unlocked(&self) -> Result<Vec<String>, VaultError> {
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
        let _guard = self.acquire_flock_if_root_exists(VaultLockMode::Shared)?;
        let mut out = Vec::new();
        for app_id in self.list_app_ids_unlocked()? {
            let bundle = self.load_bundle_envelope_unlocked(&app_id)?.bundle;
            let snapshot_versions = self.list_snapshot_versions_unlocked(&app_id)?;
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
        let _guard = self.acquire_flock_if_root_exists(VaultLockMode::Shared)?;
        self.list_snapshot_versions_unlocked(app_id)
    }

    fn list_snapshot_versions_unlocked(&self, app_id: &str) -> Result<Vec<u64>, VaultError> {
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
                        let snap_file_path = entry.path();
                        verify_confined_path_no_symlinks(&self.root_dir, &snap_file_path, false)?;
                        let data_partner = snap_dir.join(format!("v{v}.data.enc"));
                        if confined_path_exists(&self.root_dir, &data_partner)? {
                            versions.push(v);
                        } else if let Ok(raw) =
                            read_regular_file_confined(&self.root_dir, &snap_file_path)
                        {
                            let artifact = format!("{app_id}/snapshots/v{v}.enc");
                            if let Ok(plain) =
                                self.decrypt_bytes(app_id, "snapshot", &raw, &artifact)
                            {
                                if let Ok(env) =
                                    serde_json::from_slice::<StoredBundleEnvelope>(&plain)
                                {
                                    if !env.has_data_snapshot {
                                        versions.push(v);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        versions.sort_unstable();
        Ok(versions)
    }

    fn list_all_snapshot_candidate_versions_unlocked(
        &self,
        app_id: &str,
    ) -> Result<Vec<u64>, VaultError> {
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
                let parsed_ver = fname
                    .strip_prefix('v')
                    .and_then(|s| s.strip_suffix(".data.enc"))
                    .and_then(|s| s.parse::<u64>().ok())
                    .or_else(|| {
                        fname
                            .strip_prefix('v')
                            .and_then(|s| s.strip_suffix(".enc"))
                            .and_then(|s| s.parse::<u64>().ok())
                    });
                if let Some(v) = parsed_ver {
                    verify_confined_path_no_symlinks(&self.root_dir, &entry.path(), false)?;
                    versions.push(v);
                }
            }
        }
        versions.sort_unstable();
        versions.dedup();
        Ok(versions)
    }

    fn is_active_pair_intact_unlocked(
        &self,
        app_id: &str,
    ) -> Result<Option<StoredBundleEnvelope>, VaultError> {
        let app_dir = self.app_dir(app_id)?;
        let bundle_path = app_dir.join("bundle.enc");
        let data_path = app_dir.join("data.enc");
        if !confined_path_exists(&self.root_dir, &bundle_path)?
            || !confined_path_exists(&self.root_dir, &data_path)?
        {
            return Ok(None);
        }
        let env = match self.load_bundle_envelope_unlocked(app_id) {
            Ok(env) => env,
            Err(err @ VaultError::Io { .. })
            | Err(err @ VaultError::DowngradeUnsupported { .. }) => return Err(err),
            Err(_) => return Ok(None),
        };
        match self.load_data_unlocked(app_id) {
            Ok(_) => Ok(Some(env)),
            Err(err @ VaultError::Io { .. })
            | Err(err @ VaultError::DowngradeUnsupported { .. }) => Err(err),
            Err(_) => Ok(None),
        }
    }

    /// Atomically roll back `app_id` to the exact previous known-good snapshot version.
    ///
    /// If the current `(bundle.enc, data.enc)` active pair is intact, chooses the highest intact
    /// `(vK.enc, vK.data.enc)` snapshot pair strictly less than the active version (and archives
    /// the active pair first if not already snapshotted). If either half of the active pair is
    /// missing or corrupted, scans all snapshot pairs in strictly descending order via
    /// [`Self::recover_newest_intact_bundle`].
    pub fn rollback_latest(&self, app_id: &str) -> Result<MicroAppBundle, VaultError> {
        if self.is_key_zeroized() {
            return Err(VaultError::WeakKey);
        }
        validate_app_id(app_id)?;
        let _guard = self.acquire_flock(VaultLockMode::Exclusive)?;
        let app_dir = self.app_dir(app_id)?;
        if !confined_path_exists(&self.root_dir, &app_dir)? {
            return Err(VaultError::NoSnapshotAvailable {
                app_id: app_id.to_string(),
            });
        }
        let versions = self.list_all_snapshot_candidate_versions_unlocked(app_id)?;
        if versions.is_empty() {
            return Err(VaultError::NoSnapshotAvailable {
                app_id: app_id.to_string(),
            });
        }

        match self.is_active_pair_intact_unlocked(app_id)? {
            Some(current) => {
                let mut last_err: Option<VaultError> = None;
                for target_version in versions
                    .iter()
                    .copied()
                    .rev()
                    .filter(|&v| v < current.version)
                {
                    match self.rollback_to_version_unlocked(app_id, target_version) {
                        Ok(bundle) => return Ok(bundle),
                        Err(err @ VaultError::Io { .. })
                        | Err(err @ VaultError::DowngradeUnsupported { .. }) => return Err(err),
                        Err(err) => last_err = Some(err),
                    }
                }
                Err(last_err.unwrap_or_else(|| VaultError::NoSnapshotAvailable {
                    app_id: app_id.to_string(),
                }))
            }
            None => self
                .recover_newest_intact_bundle_unlocked(app_id)
                .map(|(bundle, _ver)| bundle),
        }
    }

    /// Recover `app_id` from corruption by verifying primary `(bundle.enc, data.enc)` and, if
    /// either half is missing or corrupt, scanning all `(snapshots/v<k>.enc, snapshots/v<k>.data.enc)`
    /// pairs in strictly **descending** version order (`vN, v(N-1), ..., v1`) under an exclusive
    /// OS `flock`.
    ///
    /// Skips any incomplete or corrupted snapshot pair (missing either half or failing AEAD/schema)
    /// and atomically restores the highest intact `(vK.enc, vK.data.enc)` pair.
    pub fn recover_newest_intact_bundle(
        &self,
        app_id: &str,
    ) -> Result<(MicroAppBundle, u64), VaultError> {
        if self.is_key_zeroized() {
            return Err(VaultError::WeakKey);
        }
        validate_app_id(app_id)?;
        let _guard = self.acquire_flock(VaultLockMode::Exclusive)?;
        self.recover_newest_intact_bundle_unlocked(app_id)
    }

    fn recover_newest_intact_bundle_unlocked(
        &self,
        app_id: &str,
    ) -> Result<(MicroAppBundle, u64), VaultError> {
        let app_dir = self.app_dir(app_id)?;
        if !confined_path_exists(&self.root_dir, &app_dir)? {
            return Err(VaultError::AppNotFound {
                app_id: app_id.to_string(),
            });
        }

        if let Some(env) = self.is_active_pair_intact_unlocked(app_id)? {
            return Ok((env.bundle, env.version));
        }

        let bundle_path = app_dir.join("bundle.enc");
        let data_path = app_dir.join("data.enc");
        let mut versions = self.list_all_snapshot_candidate_versions_unlocked(app_id)?;
        if versions.is_empty() {
            return Err(VaultError::NoSnapshotAvailable {
                app_id: app_id.to_string(),
            });
        }
        // Strictly descending version scan: vN, v(N-1), ..., v1.
        versions.sort_unstable_by(|a, b| b.cmp(a));

        let mut last_err: Option<VaultError> = None;
        let mut max_seen_rev = 0u64;
        for candidate_ver in versions {
            max_seen_rev = max_seen_rev.max(candidate_ver);
            match self.load_verified_snapshot_pair_unlocked(app_id, candidate_ver) {
                Ok((mut env, restored_data_cipher)) => {
                    let next_rev = max_seen_rev.max(env.effective_revision()).saturating_add(1);
                    env.revision = next_rev;
                    let restored_plain = Zeroizing::new(serde_json::to_vec(&env)?);
                    let restored_cipher = self.encrypt_bytes(app_id, "bundle", &restored_plain)?;
                    atomic_write_file_confined(&self.root_dir, &bundle_path, &restored_cipher)?;
                    let data_cipher_to_write = match restored_data_cipher {
                        Some(c) => c,
                        None => {
                            let fresh_data = MicroAppDataStore::new(app_id);
                            let fresh_plain = Zeroizing::new(serde_json::to_vec(&fresh_data)?);
                            self.encrypt_bytes(app_id, "data", &fresh_plain)?
                        }
                    };
                    atomic_write_file_confined(&self.root_dir, &data_path, &data_cipher_to_write)?;
                    return Ok((env.bundle, candidate_ver));
                }
                Err(err @ VaultError::Io { .. })
                | Err(err @ VaultError::DowngradeUnsupported { .. }) => return Err(err),
                Err(err) => {
                    last_err = Some(err);
                }
            }
        }

        Err(last_err.unwrap_or_else(|| VaultError::NoSnapshotAvailable {
            app_id: app_id.to_string(),
        }))
    }

    fn load_verified_snapshot_pair_unlocked(
        &self,
        app_id: &str,
        version: u64,
    ) -> Result<(StoredBundleEnvelope, Option<Vec<u8>>), VaultError> {
        let app_dir = self.app_dir(app_id)?;
        let snap_path = app_dir.join("snapshots").join(format!("v{version}.enc"));
        let data_snap_path = app_dir
            .join("snapshots")
            .join(format!("v{version}.data.enc"));
        let snap_exists = confined_path_exists(&self.root_dir, &snap_path)?;
        let data_snap_exists = confined_path_exists(&self.root_dir, &data_snap_path)?;
        if !snap_exists && !data_snap_exists {
            return Err(VaultError::SnapshotNotFound {
                app_id: app_id.to_string(),
                version,
            });
        }
        if !snap_exists {
            return Err(VaultError::TamperDetected {
                artifact: format!("{app_id}/snapshots/v{version}.enc"),
                reason: format!(
                    "incomplete snapshot pair for v{version}: bundle snapshot missing while v{version}.data.enc exists"
                ),
            });
        }

        let snap_artifact = format!("{app_id}/snapshots/v{version}.enc");
        let raw = read_regular_file_confined(&self.root_dir, &snap_path)?;
        let plaintext =
            Zeroizing::new(self.decrypt_bytes(app_id, "snapshot", &raw, &snap_artifact)?);
        check_json_schema_version(&plaintext, &snap_artifact, BUNDLE_ENVELOPE_SCHEMA_VERSION)?;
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

        if env.has_data_snapshot && !data_snap_exists {
            return Err(VaultError::TamperDetected {
                artifact: format!("{app_id}/snapshots/v{version}.data.enc"),
                reason: format!(
                    "incomplete snapshot pair for v{version}: required data snapshot missing while v{version}.enc exists"
                ),
            });
        }

        let restored_data_cipher = if data_snap_exists {
            let data_snap_artifact = format!("{app_id}/snapshots/v{version}.data.enc");
            let raw_data = read_regular_file_confined(&self.root_dir, &data_snap_path)?;
            let data_plain = Zeroizing::new(self.decrypt_bytes(
                app_id,
                "data_snapshot",
                &raw_data,
                &data_snap_artifact,
            )?);
            check_json_schema_version(&data_plain, &data_snap_artifact, DATA_STORE_SCHEMA_VERSION)?;
            let restored_store: MicroAppDataStore =
                serde_json::from_slice(&data_plain).map_err(|e| VaultError::TamperDetected {
                    artifact: data_snap_artifact.clone(),
                    reason: format!("corrupt data snapshot JSON: {e}"),
                })?;
            validate_data_store_integrity(app_id, &restored_store, &data_snap_artifact)?;
            let reencoded = Zeroizing::new(serde_json::to_vec(&restored_store)?);
            Some(self.encrypt_bytes(app_id, "data", &reencoded)?)
        } else {
            None
        };

        Ok((env, restored_data_cipher))
    }

    /// Atomically roll back `app_id` to a specific immutable snapshot `version`.
    ///
    /// Decrypts and verifies the target snapshot pair `(v<version>.enc, v<version>.data.enc)`
    /// BEFORE touching `bundle.enc` or `data.enc`. If either half is missing or tampered,
    /// active files remain untouched.
    pub fn rollback_to_version(
        &self,
        app_id: &str,
        version: u64,
    ) -> Result<MicroAppBundle, VaultError> {
        if self.is_key_zeroized() {
            return Err(VaultError::WeakKey);
        }
        validate_app_id(app_id)?;
        let _guard = self.acquire_flock(VaultLockMode::Exclusive)?;
        self.rollback_to_version_unlocked(app_id, version)
    }

    fn rollback_to_version_unlocked(
        &self,
        app_id: &str,
        version: u64,
    ) -> Result<MicroAppBundle, VaultError> {
        let app_dir = self.app_dir(app_id)?;
        let (mut env, restored_data_cipher) =
            self.load_verified_snapshot_pair_unlocked(app_id, version)?;
        env.has_data_snapshot = false;

        // Preserve current intact active pair as immutable snapshots before rolling back,
        // enabling non-destructive forward/backward navigation without snapshotting half-corrupt state.
        let mut active_rev = Some(env.effective_revision());
        if let Some(current) = self.is_active_pair_intact_unlocked(app_id)? {
            active_rev = Some(current.effective_revision().max(env.effective_revision()));
            if current.version != version {
                self.archive_snapshot_pair_unlocked(
                    app_id,
                    &current,
                    restored_data_cipher.is_some(),
                )?;
            }
        }

        // Advance monotonic CAS revision across rollbacks to prevent ABA conflicts.
        env.revision = self.compute_next_monotonic_revision_unlocked(app_id, active_rev);

        // Re-encrypt with a fresh 96-bit nonce bound to the "bundle" AAD and swap atomically.
        let restored_plain = Zeroizing::new(serde_json::to_vec(&env)?);
        let restored_cipher = self.encrypt_bytes(app_id, "bundle", &restored_plain)?;
        atomic_write_file_confined(
            &self.root_dir,
            &app_dir.join("bundle.enc"),
            &restored_cipher,
        )?;
        if let Some(data_cipher) = restored_data_cipher {
            atomic_write_file_confined(&self.root_dir, &app_dir.join("data.enc"), &data_cipher)?;
        }

        Ok(env.bundle)
    }

    /// Delete an installed Micro-App and its snapshots from the encrypted vault.
    pub fn delete_app(&self, app_id: &str) -> Result<(), VaultError> {
        validate_app_id(app_id)?;
        let _guard = self.acquire_flock_if_root_exists(VaultLockMode::Exclusive)?;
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

    fn archive_snapshot_pair_unlocked(
        &self,
        app_id: &str,
        envelope: &StoredBundleEnvelope,
        include_data_snapshot: bool,
    ) -> Result<(), VaultError> {
        let wrote_data = if include_data_snapshot {
            self.write_immutable_data_snapshot_unlocked(app_id, envelope.version)?
        } else {
            false
        };
        let mut snap_env = envelope.clone();
        snap_env.has_data_snapshot = wrote_data;
        self.write_immutable_snapshot_unlocked(app_id, &snap_env)
    }

    fn write_immutable_snapshot_unlocked(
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

    fn write_immutable_data_snapshot_unlocked(
        &self,
        app_id: &str,
        version: u64,
    ) -> Result<bool, VaultError> {
        if self.is_key_zeroized() {
            return Err(VaultError::WeakKey);
        }
        let app_dir = self.app_dir(app_id)?;
        let snap_dir = app_dir.join("snapshots");
        ensure_private_dir_confined(&self.root_dir, &snap_dir)?;
        let data_snap_path = snap_dir.join(format!("v{version}.data.enc"));
        if confined_path_exists(&self.root_dir, &data_snap_path)? {
            // Immutable: never overwrite an existing versioned data snapshot.
            return Ok(true);
        }
        let data_path = app_dir.join("data.enc");
        if !confined_path_exists(&self.root_dir, &data_path)? {
            return Ok(false);
        }
        let store = self.load_data_unlocked(app_id)?;
        if store.records.values().all(Vec::is_empty) && store.kv.is_empty() {
            return Ok(false);
        }
        let plaintext = Zeroizing::new(serde_json::to_vec(&store)?);
        let ciphertext = self.encrypt_bytes(app_id, "data_snapshot", &plaintext)?;
        atomic_write_file_confined(&self.root_dir, &data_snap_path, &ciphertext)?;
        Ok(true)
    }

    /// Encrypt and atomically write plaintext bytes at a relative vault path with `O_NOFOLLOW`
    /// symlink confinement and domain-separated `aad` under an exclusive OS `flock`.
    pub fn write_scoped_encrypted_bytes(
        &self,
        rel_path: &Path,
        aad: &str,
        plaintext: &[u8],
    ) -> Result<(), VaultError> {
        if self.is_key_zeroized() {
            return Err(VaultError::WeakKey);
        }
        validate_relative_vault_path(rel_path)?;
        let _guard = self.acquire_flock(VaultLockMode::Exclusive)?;
        let target = self.root_dir.join(rel_path);
        let parent = target.parent().ok_or_else(|| VaultError::Io {
            path: target.display().to_string(),
            reason: "target relative path has no parent directory".to_string(),
        })?;
        ensure_private_dir_confined(&self.root_dir, parent)?;
        let ciphertext = self.encrypt_scoped_bytes(aad, plaintext)?;
        atomic_write_file_confined(&self.root_dir, &target, &ciphertext)?;
        Ok(())
    }

    /// Read, `O_NOFOLLOW`-verify, and decrypt a scoped encrypted vault file under a shared OS `flock`,
    /// returning `Ok(None)` when the file does not exist.
    pub fn read_scoped_encrypted_bytes(
        &self,
        rel_path: &Path,
        aad: &str,
    ) -> Result<Option<Zeroizing<Vec<u8>>>, VaultError> {
        if self.is_key_zeroized() {
            return Err(VaultError::WeakKey);
        }
        validate_relative_vault_path(rel_path)?;
        let _guard = self.acquire_flock_if_root_exists(VaultLockMode::Shared)?;
        let target = self.root_dir.join(rel_path);
        if !confined_path_exists(&self.root_dir, &target)? {
            return Ok(None);
        }
        let raw = read_regular_file_confined(&self.root_dir, &target)?;
        let artifact_label = rel_path.display().to_string();
        let plain = Zeroizing::new(self.decrypt_scoped_bytes(aad, &raw, &artifact_label)?);
        Ok(Some(plain))
    }

    /// Cryptographically overwrite and unlink a confined scoped file if it exists.
    pub fn delete_scoped_encrypted_file(&self, rel_path: &Path) -> Result<bool, VaultError> {
        validate_relative_vault_path(rel_path)?;
        let _guard = self.acquire_flock_if_root_exists(VaultLockMode::Exclusive)?;
        let target = self.root_dir.join(rel_path);
        if !confined_path_exists(&self.root_dir, &target)? {
            return Ok(false);
        }
        verify_confined_path_no_symlinks(&self.root_dir, &target, false)?;
        wipe_single_path(&target)?;
        Ok(true)
    }

    /// Persist an encrypted assistant thread payload at `assistant/threads/<thread_id>.enc`
    /// using AAD `selfware-mobile:v1:assistant:thread:<thread_id>`.
    pub fn save_assistant_thread_json<T: Serialize>(
        &self,
        thread_id: &str,
        value: &T,
    ) -> Result<(), VaultError> {
        validate_scope_id("thread_id", thread_id)?;
        if crate::assistant::is_ephemeral_thread_id(thread_id) {
            return Err(VaultError::InvalidAppId(MicroAppError::InvalidField {
                field: "thread_id".to_string(),
                reason: "ephemeral-only identifiers cannot be persisted as assistant threads"
                    .to_string(),
            }));
        }
        let rel_path = assistant_thread_rel_path(thread_id);
        let aad = assistant_thread_aad(thread_id);
        let plaintext = Zeroizing::new(serde_json::to_vec(value)?);
        self.write_scoped_encrypted_bytes(&rel_path, &aad, &plaintext)
    }

    /// Load and decrypt an assistant thread payload from `assistant/threads/<thread_id>.enc`,
    /// returning `Ok(None)` when absent.
    pub fn load_assistant_thread_json<T: serde::de::DeserializeOwned>(
        &self,
        thread_id: &str,
    ) -> Result<Option<T>, VaultError> {
        validate_scope_id("thread_id", thread_id)?;
        if crate::assistant::is_ephemeral_thread_id(thread_id) {
            return Err(VaultError::InvalidAppId(MicroAppError::InvalidField {
                field: "thread_id".to_string(),
                reason: "ephemeral-only identifiers cannot be persisted as assistant threads"
                    .to_string(),
            }));
        }
        let rel_path = assistant_thread_rel_path(thread_id);
        let aad = assistant_thread_aad(thread_id);
        let Some(plaintext) = self.read_scoped_encrypted_bytes(&rel_path, &aad)? else {
            return Ok(None);
        };
        let parsed: T =
            serde_json::from_slice(&plaintext).map_err(|e| VaultError::TamperDetected {
                artifact: rel_path.display().to_string(),
                reason: format!("corrupt assistant thread JSON: {e}"),
            })?;
        Ok(Some(parsed))
    }

    /// List sorted validated `thread_id`s persisted under `assistant/threads/`.
    pub fn list_assistant_thread_ids(&self) -> Result<Vec<String>, VaultError> {
        let _guard = self.acquire_flock_if_root_exists(VaultLockMode::Shared)?;
        let threads_dir = self.root_dir.join("assistant").join("threads");
        if !confined_path_exists(&self.root_dir, &threads_dir)? {
            return Ok(Vec::new());
        }
        let entries = read_dir_confined(&self.root_dir, &threads_dir)?;
        let mut ids = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|e| VaultError::Io {
                path: threads_dir.display().to_string(),
                reason: e.to_string(),
            })?;
            if let Some(fname) = entry.file_name().to_str() {
                if let Some(stem) = fname.strip_suffix(".enc") {
                    if validate_scope_id("thread_id", stem).is_ok() {
                        verify_confined_path_no_symlinks(&self.root_dir, &entry.path(), false)?;
                        ids.push(stem.to_string());
                    }
                }
            }
        }
        ids.sort();
        Ok(ids)
    }

    /// Cryptographically wipe and delete an assistant thread at `assistant/threads/<thread_id>.enc`.
    pub fn delete_assistant_thread(&self, thread_id: &str) -> Result<bool, VaultError> {
        validate_scope_id("thread_id", thread_id)?;
        if crate::assistant::is_ephemeral_thread_id(thread_id) {
            return Err(VaultError::InvalidAppId(MicroAppError::InvalidField {
                field: "thread_id".to_string(),
                reason: "ephemeral-only identifiers cannot be persisted or deleted as vault assistant threads"
                    .to_string(),
            }));
        }
        let rel_path = assistant_thread_rel_path(thread_id);
        self.delete_scoped_encrypted_file(&rel_path)
    }

    /// Persist `legible_coach_state_v1` inside `coach/legible_coach_state_v1.enc`.
    pub fn save_legible_coach_state_json<T: Serialize>(&self, value: &T) -> Result<(), VaultError> {
        let rel_path = Path::new("coach/legible_coach_state_v1.enc");
        let aad = "selfware-mobile:v1:coach:legible_coach_state_v1";
        let plaintext = Zeroizing::new(serde_json::to_vec(value)?);
        self.write_scoped_encrypted_bytes(rel_path, aad, &plaintext)
    }

    /// Load `legible_coach_state_v1` from `coach/legible_coach_state_v1.enc` (`Ok(None)` when absent).
    pub fn load_legible_coach_state_json<T: serde::de::DeserializeOwned>(
        &self,
    ) -> Result<Option<T>, VaultError> {
        let rel_path = Path::new("coach/legible_coach_state_v1.enc");
        let aad = "selfware-mobile:v1:coach:legible_coach_state_v1";
        let Some(bytes) = self.read_scoped_encrypted_bytes(rel_path, aad)? else {
            return Ok(None);
        };
        let parsed = serde_json::from_slice(&bytes).map_err(|e| VaultError::TamperDetected {
            artifact: "coach/legible_coach_state_v1.enc".to_string(),
            reason: format!("corrupt legible_coach_state_v1 JSON: {e}"),
        })?;
        Ok(Some(parsed))
    }

    /// Capture the pre-mutation baseline for `app_id` inside `entry` (idempotent if already captured)
    /// and persist `entry` durably to `coach/op_journals/<rollback_token>.enc`.
    pub fn capture_app_in_journal_entry(
        &self,
        entry: &mut PreMutationJournalEntry,
        app_id: &str,
    ) -> Result<(), VaultError> {
        validate_app_id(app_id)?;
        if entry.touched_apps.contains_key(app_id) {
            return Ok(());
        }
        let _guard = self.acquire_flock(VaultLockMode::Exclusive)?;
        let bundle_path = self.app_dir(app_id)?.join("bundle.enc");
        let snap = if confined_path_exists(&self.root_dir, &bundle_path)? {
            let env = self.load_bundle_envelope_unlocked(app_id)?;
            let env_bytes = serde_json::to_vec(&env)?;
            let data = self.load_data_unlocked(app_id)?;
            let snaps = self.list_all_snapshot_candidate_versions_unlocked(app_id)?;
            PreMutationAppSnapshot {
                app_id: app_id.to_string(),
                existed_before: true,
                prior_envelope_bytes: Some(env_bytes),
                prior_envelope: Some(env),
                prior_data: Some(data),
                prior_snapshot_versions: snaps,
            }
        } else {
            PreMutationAppSnapshot {
                app_id: app_id.to_string(),
                existed_before: false,
                prior_envelope_bytes: None,
                prior_envelope: None,
                prior_data: None,
                prior_snapshot_versions: Vec::new(),
            }
        };
        entry.touched_apps.insert(app_id.to_string(), snap);
        self.save_pre_mutation_journal(entry)
    }

    /// Persist a durable [`PreMutationJournalEntry`] keyed by `rollback_token` (`rbk_op_<op_id>`).
    pub fn save_pre_mutation_journal(
        &self,
        entry: &PreMutationJournalEntry,
    ) -> Result<(), VaultError> {
        validate_scope_id("rollback_token", &entry.rollback_token)?;
        let rel_path =
            PathBuf::from("coach/op_journals").join(format!("{}.enc", entry.rollback_token));
        let aad = format!("selfware-mobile:v1:op-journal:{}", entry.rollback_token);
        let plaintext = Zeroizing::new(serde_json::to_vec(entry)?);
        self.write_scoped_encrypted_bytes(&rel_path, &aad, &plaintext)
    }

    /// Load a durable [`PreMutationJournalEntry`] by `rollback_token` (`Ok(None)` when absent).
    pub fn load_pre_mutation_journal(
        &self,
        rollback_token: &str,
    ) -> Result<Option<PreMutationJournalEntry>, VaultError> {
        validate_scope_id("rollback_token", rollback_token)?;
        let rel_path = PathBuf::from("coach/op_journals").join(format!("{rollback_token}.enc"));
        let aad = format!("selfware-mobile:v1:op-journal:{rollback_token}");
        let Some(bytes) = self.read_scoped_encrypted_bytes(&rel_path, &aad)? else {
            return Ok(None);
        };
        let parsed: PreMutationJournalEntry =
            serde_json::from_slice(&bytes).map_err(|e| VaultError::TamperDetected {
                artifact: rel_path.display().to_string(),
                reason: format!("corrupt pre-mutation journal JSON: {e}"),
            })?;
        Ok(Some(parsed))
    }

    /// Atomically restore every `app_id` recorded in `entry` back to its pre-mutation state.
    ///
    /// - When `bump_revision_for_undo == false` (mid-operation cancellation or failure cleanup),
    ///   restores exact pre-operation `StoredBundleEnvelope` and `MicroAppDataStore` revisions
    ///   and prunes any newly written snapshot files so zero partial artifacts survive.
    /// - When `bump_revision_for_undo == true` (post-commit `sw_mobile_smart_coach_undo_json`),
    ///   advances monotonic CAS revisions across the undo so stale UI writers cannot ABA-collide.
    pub fn restore_pre_mutation_journal_entry(
        &self,
        entry: &PreMutationJournalEntry,
        bump_revision_for_undo: bool,
    ) -> Result<(), VaultError> {
        if self.is_key_zeroized() {
            return Err(VaultError::WeakKey);
        }
        let _guard = self.acquire_flock(VaultLockMode::Exclusive)?;
        for (app_id, snap) in &entry.touched_apps {
            validate_app_id(app_id)?;
            let app_dir = self.app_dir(app_id)?;
            if !snap.existed_before {
                if confined_path_exists(&self.root_dir, &app_dir)? {
                    verify_confined_path_no_symlinks(&self.root_dir, &app_dir, false)?;
                    fs::remove_dir_all(&app_dir).map_err(|e| VaultError::Io {
                        path: app_dir.display().to_string(),
                        reason: e.to_string(),
                    })?;
                }
                continue;
            }

            let mut restored_env = if let Some(ref env) = snap.prior_envelope {
                env.clone()
            } else if let Some(ref raw_bytes) = snap.prior_envelope_bytes {
                serde_json::from_slice(raw_bytes)?
            } else {
                return Err(VaultError::TamperDetected {
                    artifact: format!("op_journal:{}:{app_id}", entry.rollback_token),
                    reason: "existed_before=true without prior_envelope".to_string(),
                });
            };
            let mut restored_data = snap
                .prior_data
                .clone()
                .unwrap_or_else(|| MicroAppDataStore::new(app_id.clone()));

            let current_rev = self
                .load_bundle_envelope_unlocked(app_id)
                .ok()
                .map(|c| c.effective_revision());
            let current_data_rev = self
                .load_data_unlocked(app_id)
                .ok()
                .map(|d| d.revision)
                .unwrap_or(0);

            if bump_revision_for_undo {
                let floor = current_rev
                    .unwrap_or(0)
                    .max(restored_env.effective_revision());
                restored_env.revision =
                    self.compute_next_monotonic_revision_unlocked(app_id, Some(floor));
                if current_data_rev >= restored_data.revision {
                    restored_data.revision = current_data_rev.saturating_add(1);
                }
            }

            ensure_private_dir_confined(&self.root_dir, &app_dir)?;
            let snap_dir = app_dir.join("snapshots");
            ensure_private_dir_confined(&self.root_dir, &snap_dir)?;

            // Prune any snapshot versions written during the aborted/undone operation.
            if let Ok(entries) = fs::read_dir(&snap_dir) {
                for dir_entry in entries.flatten() {
                    let fname = dir_entry.file_name();
                    let Some(s) = fname.to_str() else {
                        continue;
                    };
                    let parsed_ver = s
                        .strip_prefix('v')
                        .and_then(|rest| {
                            rest.strip_suffix(".data.enc")
                                .or_else(|| rest.strip_suffix(".enc"))
                        })
                        .and_then(|digits| digits.parse::<u64>().ok());
                    if let Some(ver) = parsed_ver {
                        if !snap.prior_snapshot_versions.contains(&ver) {
                            let p = dir_entry.path();
                            if verify_confined_path_no_symlinks(&self.root_dir, &p, false).is_ok() {
                                let _ = wipe_single_path(&p);
                            }
                        }
                    }
                }
            }

            let env_plain = Zeroizing::new(serde_json::to_vec(&restored_env)?);
            let env_cipher = self.encrypt_bytes(app_id, "bundle", &env_plain)?;
            atomic_write_file_confined(&self.root_dir, &app_dir.join("bundle.enc"), &env_cipher)?;

            let data_plain = Zeroizing::new(serde_json::to_vec(&restored_data)?);
            let data_cipher = self.encrypt_bytes(app_id, "data", &data_plain)?;
            atomic_write_file_confined(&self.root_dir, &app_dir.join("data.enc"), &data_cipher)?;
        }
        Ok(())
    }

    /// Verify on-disk `EncryptedVault` state matches the pre-mutation baseline in `entry`.
    pub fn verify_journal_baseline_matches(
        &self,
        entry: &PreMutationJournalEntry,
    ) -> Result<bool, VaultError> {
        let _guard = self.acquire_flock_if_root_exists(VaultLockMode::Shared)?;
        for (app_id, snap) in &entry.touched_apps {
            validate_app_id(app_id)?;
            let bundle_path = self.app_dir(app_id)?.join("bundle.enc");
            let exists_now = confined_path_exists(&self.root_dir, &bundle_path)?;
            if !snap.existed_before {
                if exists_now {
                    return Ok(false);
                }
                continue;
            }
            if !exists_now {
                return Ok(false);
            }
            let curr_env = self.load_bundle_envelope_unlocked(app_id)?;
            let curr_data = self.load_data_unlocked(app_id)?;
            let Some(ref exp_env) = snap.prior_envelope else {
                return Ok(false);
            };
            if curr_env.bundle != exp_env.bundle {
                return Ok(false);
            }
            if let Some(ref exp_data) = snap.prior_data {
                if curr_data.records != exp_data.records || curr_data.kv != exp_data.kv {
                    return Ok(false);
                }
            }
        }
        Ok(true)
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
        if blob[4] == 0 {
            return Err(VaultError::TamperDetected {
                artifact: artifact_label.to_string(),
                reason: "unsupported vault format version 0".to_string(),
            });
        }
        if blob[4] > VAULT_FORMAT_VERSION {
            return Err(VaultError::DowngradeUnsupported {
                artifact: artifact_label.to_string(),
                found_version: u32::from(blob[4]),
                max_supported: u32::from(VAULT_FORMAT_VERSION),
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

/// Validate a confined vault scope identifier (`1..=64` ASCII `[a-z0-9_-]`, zero traversal tokens).
pub fn validate_scope_id(label: &str, id: &str) -> Result<(), VaultError> {
    let valid = !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'));
    if !valid {
        return Err(VaultError::InvalidAppId(MicroAppError::InvalidField {
            field: label.to_string(),
            reason: "identifier must be 1..=64 ASCII [a-z0-9_-] characters".to_string(),
        }));
    }
    Ok(())
}

pub(crate) fn assistant_thread_aad(thread_id: &str) -> String {
    format!("selfware-mobile:v1:assistant:thread:{thread_id}")
}

fn assistant_thread_rel_path(thread_id: &str) -> PathBuf {
    PathBuf::from("assistant")
        .join("threads")
        .join(format!("{thread_id}.enc"))
}

fn validate_relative_vault_path(rel_path: &Path) -> Result<(), VaultError> {
    let mut has_component = false;
    for comp in rel_path.components() {
        match comp {
            std::path::Component::Normal(_) => has_component = true,
            _ => {
                return Err(VaultError::Io {
                    path: rel_path.display().to_string(),
                    reason: "scoped vault path must contain only normal relative components"
                        .to_string(),
                });
            }
        }
    }
    if !has_component {
        return Err(VaultError::Io {
            path: rel_path.display().to_string(),
            reason: "scoped vault path must be non-empty".to_string(),
        });
    }
    Ok(())
}

pub(crate) fn check_json_schema_version(
    plaintext: &[u8],
    artifact: &str,
    max_supported: u32,
) -> Result<(), VaultError> {
    if let Ok(serde_json::Value::Object(map)) =
        serde_json::from_slice::<serde_json::Value>(plaintext)
    {
        if let Some(ver_val) = map.get("schema_version") {
            let Some(ver_u64) = ver_val.as_u64() else {
                return Err(VaultError::TamperDetected {
                    artifact: artifact.to_string(),
                    reason: "invalid non-integer schema_version field".to_string(),
                });
            };
            if ver_u64 == 0 {
                return Err(VaultError::TamperDetected {
                    artifact: artifact.to_string(),
                    reason: "schema_version 0 is invalid".to_string(),
                });
            }
            if ver_u64 > u64::from(max_supported) {
                return Err(VaultError::DowngradeUnsupported {
                    artifact: artifact.to_string(),
                    found_version: u32::try_from(ver_u64).unwrap_or(u32::MAX),
                    max_supported,
                });
            }
        }
    }
    Ok(())
}

fn validate_data_store_integrity(
    expected_app_id: &str,
    store: &MicroAppDataStore,
    artifact: &str,
) -> Result<(), VaultError> {
    if store.schema_version == 0 {
        return Err(VaultError::TamperDetected {
            artifact: artifact.to_string(),
            reason: "data store schema_version must be >= 1".to_string(),
        });
    }
    if store.schema_version > DATA_STORE_SCHEMA_VERSION {
        return Err(VaultError::DowngradeUnsupported {
            artifact: artifact.to_string(),
            found_version: store.schema_version,
            max_supported: DATA_STORE_SCHEMA_VERSION,
        });
    }
    if store.app_id != expected_app_id {
        return Err(VaultError::TamperDetected {
            artifact: artifact.to_string(),
            reason: format!("mismatched app_id '{}'", store.app_id),
        });
    }
    Ok(())
}

fn build_aad(app_id: &str, artifact_kind: &str) -> String {
    format!("selfware-mobile:v1:{app_id}:{artifact_kind}")
}

fn build_envelope_with_revision(
    bundle: &MicroAppBundle,
    revision: u64,
) -> Result<StoredBundleEnvelope, VaultError> {
    let manifest_swl = serialize_swl_manifest(bundle);
    let ui_json = serde_json::to_value(&bundle.ui_tree)?;
    let bundle_bytes = serde_json::to_vec(bundle)?;
    let sha256_bundle = hex::encode(Sha256::digest(&bundle_bytes));
    Ok(StoredBundleEnvelope {
        schema_version: BUNDLE_ENVELOPE_SCHEMA_VERSION,
        version: bundle.version,
        revision,
        manifest_swl,
        ui_json,
        bundle: bundle.clone(),
        sha256_bundle,
        has_data_snapshot: false,
    })
}

fn verify_envelope_integrity(
    expected_app_id: &str,
    env: &StoredBundleEnvelope,
    artifact: &str,
) -> Result<(), VaultError> {
    if env.schema_version == 0 {
        return Err(VaultError::TamperDetected {
            artifact: artifact.to_string(),
            reason: "bundle envelope schema_version must be >= 1".to_string(),
        });
    }
    if env.schema_version > BUNDLE_ENVELOPE_SCHEMA_VERSION {
        return Err(VaultError::DowngradeUnsupported {
            artifact: artifact.to_string(),
            found_version: env.schema_version,
            max_supported: BUNDLE_ENVELOPE_SCHEMA_VERSION,
        });
    }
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
#[cfg(unix)]
fn path_component_to_cstring(
    part: &std::ffi::OsStr,
    context_path: &Path,
) -> Result<std::ffi::CString, VaultError> {
    use std::os::unix::ffi::OsStrExt;
    if part.is_empty() || part == "." || part == ".." {
        return Err(VaultError::Io {
            path: context_path.display().to_string(),
            reason: "refusing non-normal path component inside vault".to_string(),
        });
    }
    std::ffi::CString::new(part.as_bytes()).map_err(|_| VaultError::Io {
        path: context_path.display().to_string(),
        reason: "path contains embedded NUL byte".to_string(),
    })
}

#[cfg(unix)]
fn open_nofollow_dir_fd(dir: &Path) -> Result<std::os::fd::OwnedFd, VaultError> {
    use std::os::fd::FromRawFd;
    use std::os::unix::ffi::OsStrExt;

    let c_dir = std::ffi::CString::new(dir.as_os_str().as_bytes()).map_err(|_| VaultError::Io {
        path: dir.display().to_string(),
        reason: "directory path contains embedded NUL byte".to_string(),
    })?;
    let raw_fd = unsafe {
        libc::open(
            c_dir.as_ptr(),
            libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_DIRECTORY,
        )
    };
    if raw_fd < 0 {
        let err = std::io::Error::last_os_error();
        let reason = if err.raw_os_error() == Some(libc::ELOOP)
            || err.raw_os_error() == Some(libc::EMLINK)
            || err.raw_os_error() == Some(libc::ENOTDIR)
        {
            format!("refusing to use symlinked or non-directory vault path: {err}")
        } else {
            err.to_string()
        };
        return Err(VaultError::Io {
            path: dir.display().to_string(),
            reason,
        });
    }
    let owned = unsafe { std::os::fd::OwnedFd::from_raw_fd(raw_fd) };
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::fstat(std::os::fd::AsRawFd::as_raw_fd(&owned), &mut st) };
    if rc != 0 || (st.st_mode & libc::S_IFMT) != libc::S_IFDIR {
        return Err(VaultError::Io {
            path: dir.display().to_string(),
            reason: "refusing to use symlinked or non-directory vault root".to_string(),
        });
    }
    Ok(owned)
}

#[cfg(unix)]
pub(crate) fn sync_dir_raw_fd_checked(
    raw_fd: std::os::fd::RawFd,
    dir_label: &Path,
) -> Result<(), VaultError> {
    let rc = unsafe { libc::fsync(raw_fd) };
    if rc != 0 {
        let err = std::io::Error::last_os_error();
        return Err(VaultError::Io {
            path: dir_label.display().to_string(),
            reason: format!("directory fsync failed: {err}"),
        });
    }
    Ok(())
}

pub(crate) fn sync_dir_path_nofollow(dir: &Path) -> Result<(), VaultError> {
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        let fd = open_nofollow_dir_fd(dir)?;
        sync_dir_raw_fd_checked(fd.as_raw_fd(), dir)?;
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
    }
    Ok(())
}

/// Walk `root_dir` down to `dir_rel` one component at a time using `openat` with
/// `O_RDONLY | O_CLOEXEC | O_NOFOLLOW | O_DIRECTORY`, optionally creating missing
/// intermediate directories with `mkdirat(..., 0o700)` and `fchmod(..., 0o700)`.
#[cfg(unix)]
fn traverse_confined_dir_fd(
    root_dir: &Path,
    dir_rel: &Path,
    create_missing: bool,
) -> Result<std::os::fd::OwnedFd, VaultError> {
    use std::os::fd::{AsRawFd, FromRawFd};

    let mut cur_fd = open_nofollow_dir_fd(root_dir)?;
    let mut cur_path = root_dir.to_path_buf();

    for comp in dir_rel.components() {
        let part = match comp {
            std::path::Component::CurDir => continue,
            std::path::Component::Normal(p) => p,
            _ => {
                return Err(VaultError::Io {
                    path: root_dir.join(dir_rel).display().to_string(),
                    reason: "refusing non-normal path component inside vault".to_string(),
                });
            }
        };
        cur_path.push(part);
        let c_part = path_component_to_cstring(part, &cur_path)?;
        let mut next_raw = unsafe {
            libc::openat(
                cur_fd.as_raw_fd(),
                c_part.as_ptr(),
                libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_DIRECTORY,
            )
        };
        if next_raw < 0 {
            let err = std::io::Error::last_os_error();
            if create_missing && err.kind() == std::io::ErrorKind::NotFound {
                let mk_rc = unsafe {
                    libc::mkdirat(cur_fd.as_raw_fd(), c_part.as_ptr(), 0o700 as libc::mode_t)
                };
                if mk_rc != 0 {
                    let mk_err = std::io::Error::last_os_error();
                    if mk_err.kind() != std::io::ErrorKind::AlreadyExists {
                        return Err(VaultError::Io {
                            path: cur_path.display().to_string(),
                            reason: mk_err.to_string(),
                        });
                    }
                }
                next_raw = unsafe {
                    libc::openat(
                        cur_fd.as_raw_fd(),
                        c_part.as_ptr(),
                        libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_DIRECTORY,
                    )
                };
                if next_raw < 0 {
                    let reopen_err = std::io::Error::last_os_error();
                    return Err(VaultError::Io {
                        path: cur_path.display().to_string(),
                        reason: format!(
                            "vault directory path resolved to a symlink or non-directory: {reopen_err}"
                        ),
                    });
                }
            } else {
                let reason = if err.raw_os_error() == Some(libc::ELOOP)
                    || err.raw_os_error() == Some(libc::EMLINK)
                    || err.raw_os_error() == Some(libc::ENOTDIR)
                {
                    format!("refusing to traverse or access symlinked or non-directory vault path: {err}")
                } else {
                    err.to_string()
                };
                return Err(VaultError::Io {
                    path: cur_path.display().to_string(),
                    reason,
                });
            }
        }
        let next_fd = unsafe { std::os::fd::OwnedFd::from_raw_fd(next_raw) };
        if create_missing {
            let _ = unsafe { libc::fchmod(next_fd.as_raw_fd(), 0o700 as libc::mode_t) };
        }
        cur_fd = next_fd;
    }

    Ok(cur_fd)
}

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

    #[cfg(unix)]
    {
        use std::os::fd::{AsRawFd, FromRawFd};

        let mut cur_fd = match fs::symlink_metadata(root_dir) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                    return Err(VaultError::Io {
                        path: root_dir.display().to_string(),
                        reason: "refusing to use symlinked or non-directory vault root".to_string(),
                    });
                }
                open_nofollow_dir_fd(root_dir)?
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
        };

        let components: Vec<std::path::Component<'_>> = rel
            .components()
            .filter(|c| !matches!(c, std::path::Component::CurDir))
            .collect();
        let mut cur = root_dir.to_path_buf();
        for (idx, comp) in components.iter().enumerate() {
            let part = match comp {
                std::path::Component::Normal(p) => *p,
                _ => {
                    return Err(VaultError::Io {
                        path: target.display().to_string(),
                        reason: "refusing non-normal path component inside vault".to_string(),
                    });
                }
            };
            cur.push(part);
            let c_part = path_component_to_cstring(part, &cur)?;
            let is_last = idx + 1 == components.len();

            if !is_last {
                let next_raw = unsafe {
                    libc::openat(
                        cur_fd.as_raw_fd(),
                        c_part.as_ptr(),
                        libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_DIRECTORY,
                    )
                };
                if next_raw < 0 {
                    let err = std::io::Error::last_os_error();
                    if err.kind() == std::io::ErrorKind::NotFound && allow_missing_tail {
                        break;
                    }
                    let reason = if err.raw_os_error() == Some(libc::ELOOP)
                        || err.raw_os_error() == Some(libc::EMLINK)
                    {
                        "refusing to traverse or access symlinked vault path".to_string()
                    } else if err.raw_os_error() == Some(libc::ENOTDIR) {
                        "expected directory component inside vault".to_string()
                    } else {
                        err.to_string()
                    };
                    return Err(VaultError::Io {
                        path: cur.display().to_string(),
                        reason,
                    });
                }
                cur_fd = unsafe { std::os::fd::OwnedFd::from_raw_fd(next_raw) };
            } else {
                let mut st: libc::stat = unsafe { std::mem::zeroed() };
                let rc = unsafe {
                    libc::fstatat(
                        cur_fd.as_raw_fd(),
                        c_part.as_ptr(),
                        &mut st,
                        libc::AT_SYMLINK_NOFOLLOW,
                    )
                };
                if rc != 0 {
                    let err = std::io::Error::last_os_error();
                    if err.kind() == std::io::ErrorKind::NotFound && allow_missing_tail {
                        break;
                    }
                    return Err(VaultError::Io {
                        path: cur.display().to_string(),
                        reason: err.to_string(),
                    });
                }
                if (st.st_mode & libc::S_IFMT) == libc::S_IFLNK {
                    return Err(VaultError::Io {
                        path: cur.display().to_string(),
                        reason: "refusing to traverse or access symlinked vault path".to_string(),
                    });
                }
            }
        }
        Ok(())
    }

    #[cfg(not(unix))]
    {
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
                            reason: "refusing to traverse or access symlinked vault path"
                                .to_string(),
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
}

/// Check whether `target` exists inside `root_dir`, rejecting any symlink at `root_dir` or at
/// any component (intermediate or leaf) along `target` via fd-pinned `O_NOFOLLOW | O_DIRECTORY` traversal.
pub(crate) fn confined_path_exists(root_dir: &Path, target: &Path) -> Result<bool, VaultError> {
    let rel = target.strip_prefix(root_dir).map_err(|_| VaultError::Io {
        path: target.display().to_string(),
        reason: "target path escapes vault root directory".to_string(),
    })?;

    #[cfg(unix)]
    {
        use std::os::fd::{AsRawFd, FromRawFd};

        let mut cur_fd = match fs::symlink_metadata(root_dir) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                    return Err(VaultError::Io {
                        path: root_dir.display().to_string(),
                        reason: "refusing to use symlinked or non-directory vault root".to_string(),
                    });
                }
                open_nofollow_dir_fd(root_dir)?
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(e) => {
                return Err(VaultError::Io {
                    path: root_dir.display().to_string(),
                    reason: e.to_string(),
                });
            }
        };

        let components: Vec<std::path::Component<'_>> = rel
            .components()
            .filter(|c| !matches!(c, std::path::Component::CurDir))
            .collect();
        let mut cur = root_dir.to_path_buf();
        for (idx, comp) in components.iter().enumerate() {
            let part = match comp {
                std::path::Component::Normal(p) => *p,
                _ => {
                    return Err(VaultError::Io {
                        path: target.display().to_string(),
                        reason: "refusing non-normal path component inside vault".to_string(),
                    });
                }
            };
            cur.push(part);
            let c_part = path_component_to_cstring(part, &cur)?;
            let is_last = idx + 1 == components.len();
            if !is_last {
                let next_raw = unsafe {
                    libc::openat(
                        cur_fd.as_raw_fd(),
                        c_part.as_ptr(),
                        libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_DIRECTORY,
                    )
                };
                if next_raw < 0 {
                    let err = std::io::Error::last_os_error();
                    if err.kind() == std::io::ErrorKind::NotFound {
                        return Ok(false);
                    }
                    let reason = if err.raw_os_error() == Some(libc::ELOOP)
                        || err.raw_os_error() == Some(libc::EMLINK)
                    {
                        "refusing to traverse or access symlinked vault path".to_string()
                    } else if err.raw_os_error() == Some(libc::ENOTDIR) {
                        "expected directory component inside vault".to_string()
                    } else {
                        err.to_string()
                    };
                    return Err(VaultError::Io {
                        path: cur.display().to_string(),
                        reason,
                    });
                }
                cur_fd = unsafe { std::os::fd::OwnedFd::from_raw_fd(next_raw) };
            } else {
                let mut st: libc::stat = unsafe { std::mem::zeroed() };
                let rc = unsafe {
                    libc::fstatat(
                        cur_fd.as_raw_fd(),
                        c_part.as_ptr(),
                        &mut st,
                        libc::AT_SYMLINK_NOFOLLOW,
                    )
                };
                if rc != 0 {
                    let err = std::io::Error::last_os_error();
                    if err.kind() == std::io::ErrorKind::NotFound {
                        return Ok(false);
                    }
                    return Err(VaultError::Io {
                        path: cur.display().to_string(),
                        reason: err.to_string(),
                    });
                }
                if (st.st_mode & libc::S_IFMT) == libc::S_IFLNK {
                    return Err(VaultError::Io {
                        path: cur.display().to_string(),
                        reason: "refusing to traverse or access symlinked vault path".to_string(),
                    });
                }
            }
        }
        Ok(true)
    }

    #[cfg(not(unix))]
    {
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
                            reason: "refusing to traverse or access symlinked vault path"
                                .to_string(),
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
        use std::os::fd::AsRawFd;
        let root_fd = open_nofollow_dir_fd(root_dir)?;
        let _ = unsafe { libc::fchmod(root_fd.as_raw_fd(), 0o700 as libc::mode_t) };
        drop(root_fd);
        let _dir_fd = traverse_confined_dir_fd(root_dir, rel, true)?;
        verify_confined_path_no_symlinks(root_dir, dir, false)?;
        Ok(())
    }

    #[cfg(not(unix))]
    {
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
                            reason: "refusing to use symlinked or non-directory vault path"
                                .to_string(),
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
        }

        verify_confined_path_no_symlinks(root_dir, dir, false)?;
        Ok(())
    }
}

pub(crate) fn read_regular_file_confined_with_cap(
    root_dir: &Path,
    path: &Path,
    max_bytes: u64,
) -> Result<Vec<u8>, VaultError> {
    verify_confined_path_no_symlinks(root_dir, path, false)?;

    #[cfg(unix)]
    {
        use std::os::fd::{AsRawFd, FromRawFd};

        let rel = path.strip_prefix(root_dir).map_err(|_| VaultError::Io {
            path: path.display().to_string(),
            reason: "target path escapes vault root directory".to_string(),
        })?;
        let parent_rel = rel.parent().unwrap_or_else(|| Path::new(""));
        let leaf = rel.file_name().ok_or_else(|| VaultError::Io {
            path: path.display().to_string(),
            reason: "refusing to read directory as regular file".to_string(),
        })?;
        let parent_fd = traverse_confined_dir_fd(root_dir, parent_rel, false)?;
        let c_leaf = path_component_to_cstring(leaf, path)?;
        let raw_fd = unsafe {
            libc::openat(
                parent_fd.as_raw_fd(),
                c_leaf.as_ptr(),
                libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW,
            )
        };
        if raw_fd < 0 {
            return Err(VaultError::Io {
                path: path.display().to_string(),
                reason: std::io::Error::last_os_error().to_string(),
            });
        }
        let file = unsafe { File::from_raw_fd(raw_fd) };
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
        if meta.len() > max_bytes {
            return Err(VaultError::TamperDetected {
                artifact: path.display().to_string(),
                reason: format!(
                    "vault file exceeds safety cap ({} > {max_bytes} bytes)",
                    meta.len()
                ),
            });
        }

        let mut data = Vec::with_capacity(meta.len() as usize);
        file.take(max_bytes.saturating_add(1))
            .read_to_end(&mut data)
            .map_err(|e| VaultError::Io {
                path: path.display().to_string(),
                reason: e.to_string(),
            })?;
        if data.len() as u64 > max_bytes {
            return Err(VaultError::TamperDetected {
                artifact: path.display().to_string(),
                reason: "vault file grew past safety cap during read".to_string(),
            });
        }
        Ok(data)
    }

    #[cfg(not(unix))]
    {
        let _ = max_bytes;
        read_regular_file(path)
    }
}

pub(crate) fn read_regular_file_confined(
    root_dir: &Path,
    path: &Path,
) -> Result<Vec<u8>, VaultError> {
    read_regular_file_confined_with_cap(root_dir, path, MAX_VAULT_FILE_BYTES)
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

    #[cfg(unix)]
    {
        use std::os::fd::{AsRawFd, FromRawFd};

        let rel = target.strip_prefix(root_dir).map_err(|_| VaultError::Io {
            path: target.display().to_string(),
            reason: "target path escapes vault root directory".to_string(),
        })?;
        let parent_rel = rel.parent().unwrap_or_else(|| Path::new(""));
        let leaf = rel.file_name().ok_or_else(|| VaultError::Io {
            path: target.display().to_string(),
            reason: "invalid target filename".to_string(),
        })?;
        let leaf_str = leaf.to_str().ok_or_else(|| VaultError::Io {
            path: target.display().to_string(),
            reason: "invalid UTF-8 target filename".to_string(),
        })?;

        let parent_fd = traverse_confined_dir_fd(root_dir, parent_rel, false)?;
        let c_leaf = path_component_to_cstring(leaf, target)?;

        // Reject overwriting a symlink or directory at `c_leaf` inside `parent_fd`.
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        let stat_rc = unsafe {
            libc::fstatat(
                parent_fd.as_raw_fd(),
                c_leaf.as_ptr(),
                &mut st,
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        if stat_rc == 0 {
            let mode_fmt = st.st_mode & libc::S_IFMT;
            if mode_fmt == libc::S_IFLNK || mode_fmt == libc::S_IFDIR {
                return Err(VaultError::Io {
                    path: target.display().to_string(),
                    reason: "refusing to overwrite symlinked or directory vault target".to_string(),
                });
            }
        } else {
            let err = std::io::Error::last_os_error();
            if err.kind() != std::io::ErrorKind::NotFound {
                return Err(VaultError::Io {
                    path: target.display().to_string(),
                    reason: err.to_string(),
                });
            }
        }

        let mut suffix_bytes = [0u8; 8];
        rand::rng().fill_bytes(&mut suffix_bytes);
        let tmp_name = format!(".{leaf_str}.tmp.{}", hex::encode(suffix_bytes));
        let tmp_display = parent.join(&tmp_name);
        let c_tmp = std::ffi::CString::new(tmp_name.as_bytes()).map_err(|_| VaultError::Io {
            path: tmp_display.display().to_string(),
            reason: "temporary filename contains embedded NUL".to_string(),
        })?;

        let write_res = (|| -> Result<(), VaultError> {
            let tmp_raw_fd = unsafe {
                libc::openat(
                    parent_fd.as_raw_fd(),
                    c_tmp.as_ptr(),
                    libc::O_WRONLY
                        | libc::O_CREAT
                        | libc::O_EXCL
                        | libc::O_CLOEXEC
                        | libc::O_NOFOLLOW,
                    0o600 as libc::c_uint,
                )
            };
            if tmp_raw_fd < 0 {
                return Err(VaultError::Io {
                    path: tmp_display.display().to_string(),
                    reason: std::io::Error::last_os_error().to_string(),
                });
            }
            let mut file = unsafe { File::from_raw_fd(tmp_raw_fd) };
            file.write_all(bytes).map_err(|e| VaultError::Io {
                path: tmp_display.display().to_string(),
                reason: e.to_string(),
            })?;
            file.flush().map_err(|e| VaultError::Io {
                path: tmp_display.display().to_string(),
                reason: e.to_string(),
            })?;
            file.sync_all().map_err(|e| VaultError::Io {
                path: tmp_display.display().to_string(),
                reason: e.to_string(),
            })?;
            drop(file);

            let ren_rc = unsafe {
                libc::renameat(
                    parent_fd.as_raw_fd(),
                    c_tmp.as_ptr(),
                    parent_fd.as_raw_fd(),
                    c_leaf.as_ptr(),
                )
            };
            if ren_rc != 0 {
                return Err(VaultError::Io {
                    path: target.display().to_string(),
                    reason: std::io::Error::last_os_error().to_string(),
                });
            }

            sync_dir_raw_fd_checked(parent_fd.as_raw_fd(), parent)?;
            Ok(())
        })();

        if write_res.is_err() {
            unsafe {
                let _ = libc::unlinkat(parent_fd.as_raw_fd(), c_tmp.as_ptr(), 0);
            }
        }
        write_res
    }

    #[cfg(not(unix))]
    {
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
}

pub(crate) fn read_dir_confined(root_dir: &Path, dir: &Path) -> Result<fs::ReadDir, VaultError> {
    verify_confined_path_no_symlinks(root_dir, dir, false)?;
    #[cfg(unix)]
    {
        let rel = dir.strip_prefix(root_dir).map_err(|_| VaultError::Io {
            path: dir.display().to_string(),
            reason: "directory escapes vault root directory".to_string(),
        })?;
        let _dir_fd = traverse_confined_dir_fd(root_dir, rel, false)?;
    }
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

#[cfg(not(unix))]
fn read_regular_file(path: &Path) -> Result<Vec<u8>, VaultError> {
    let mut opts = OpenOptions::new();
    opts.read(true);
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

#[cfg(not(unix))]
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

pub(crate) fn wipe_single_path(path: &Path) -> Result<(), VaultError> {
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

    sync_dir_path_nofollow(dir)?;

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

    #[test]
    fn paired_bundle_and_data_snapshots_restore_atomically_and_reject_tamper() {
        let tmp = VaultTempDir::new("paired_snapshots");
        let key = EncryptedVault::generate_device_key();
        let vault = EncryptedVault::open_with_zeroizing_key(&tmp.0, key).expect("open vault");

        let mut b1 = synthesize_micro_app("Build a symptom tracker", None, TIER2_BUILDER_MODEL_ID);
        b1.id = "paired_app".to_string();
        let saved1 = vault
            .put_or_upgrade_bundle(b1, PrivacyMode::SovereignDeviceOnly)
            .expect("install v1");
        assert_eq!(saved1.version, 1);

        let _ = vault
            .append_record(
                "paired_app",
                "daily_logs",
                json!({ "record_id": "r1", "medication": "Water", "severity": 4, "note": "v1_baseline" }),
            )
            .expect("append v1 record");

        // Upgrade via put_or_upgrade_bundle -> must snapshot BOTH v1.enc and v1.data.enc.
        let mut b2_in = saved1.clone();
        b2_in.title = "Paired App v2".to_string();
        let saved2 = vault
            .put_or_upgrade_bundle(b2_in, PrivacyMode::SovereignDeviceOnly)
            .expect("upgrade v1 -> v2");
        assert_eq!(saved2.version, 2);

        let snap_dir = vault.app_dir("paired_app").unwrap().join("snapshots");
        assert!(snap_dir.join("v1.enc").exists());
        assert!(snap_dir.join("v1.data.enc").exists());
        assert_eq!(
            vault.list_snapshot_versions("paired_app").unwrap(),
            vec![1],
            "list_snapshot_versions must ignore v1.data.enc"
        );

        let _ = vault
            .append_record(
                "paired_app",
                "daily_logs",
                json!({ "record_id": "r2", "medication": "Magnesium", "severity": 6, "note": "v2_only" }),
            )
            .expect("append v2 record");
        assert_eq!(
            vault.load_data("paired_app").unwrap().records["daily_logs"].len(),
            2
        );

        // Tamper v1.data.enc -> rollback_to_version(1) MUST fail BEFORE touching bundle.enc or data.enc!
        let data_snap_path = snap_dir.join("v1.data.enc");
        let valid_snap_bytes = fs::read(&data_snap_path).unwrap();
        let mut tampered_snap = valid_snap_bytes.clone();
        let last = tampered_snap.len() - 1;
        tampered_snap[last] ^= 0x01;
        fs::write(&data_snap_path, &tampered_snap).unwrap();

        assert!(matches!(
            vault.rollback_to_version("paired_app", 1),
            Err(VaultError::TamperDetected { .. })
        ));
        assert_eq!(vault.load_bundle("paired_app").unwrap().version, 2);
        assert_eq!(
            vault.load_data("paired_app").unwrap().records["daily_logs"].len(),
            2
        );

        // Restore valid v1.data.enc and perform paired rollback v2 -> v1.
        fs::write(&data_snap_path, &valid_snap_bytes).unwrap();
        let rolled = vault.rollback_to_version("paired_app", 1).unwrap();
        assert_eq!(rolled.version, 1);
        let rolled_data = vault.load_data("paired_app").unwrap();
        assert_eq!(rolled_data.records["daily_logs"].len(), 1);
        assert_eq!(rolled_data.records["daily_logs"][0]["record_id"], "r1");
        assert!(snap_dir.join("v2.enc").exists());
        assert!(snap_dir.join("v2.data.enc").exists());

        // Forward rollback v1 -> v2 restores the v2 bundle AND v2's 2 records.
        let restored_v2 = vault.rollback_to_version("paired_app", 2).unwrap();
        assert_eq!(restored_v2.version, 2);
        assert_eq!(
            vault.load_data("paired_app").unwrap().records["daily_logs"].len(),
            2
        );
    }

    #[test]
    fn downgrade_unsupported_vs_tamper_detected_and_wipe_sweep_new_dirs() {
        let tmp = VaultTempDir::new("downgrade_and_wipe");
        let key = EncryptedVault::generate_device_key();
        let mut vault = EncryptedVault::open_with_zeroizing_key(&tmp.0, key).expect("open vault");

        let mut bundle =
            synthesize_micro_app("Build a symptom tracker", None, TIER2_BUILDER_MODEL_ID);
        bundle.id = "ver_app".to_string();
        vault
            .save_bundle(&bundle, PrivacyMode::SovereignDeviceOnly)
            .unwrap();

        // 1. Future SWMV binary header version (blob[4] = 9) -> DowngradeUnsupported.
        let data_path = vault.app_dir("ver_app").unwrap().join("data.enc");
        let mut future_blob = fs::read(&data_path).unwrap();
        future_blob[4] = 9;
        fs::write(&data_path, &future_blob).unwrap();
        assert!(matches!(
            vault.load_data("ver_app"),
            Err(VaultError::DowngradeUnsupported {
                found_version: 9,
                max_supported: 1,
                ..
            })
        ));

        // 2. SWMV binary header version 0 -> TamperDetected.
        future_blob[4] = 0;
        fs::write(&data_path, &future_blob).unwrap();
        assert!(matches!(
            vault.load_data("ver_app"),
            Err(VaultError::TamperDetected { .. })
        ));

        // 3. Future schema_version inside valid AEAD-encrypted JSON -> DowngradeUnsupported.
        let future_json = serde_json::to_vec(&json!({
            "schema_version": 99,
            "app_id": "ver_app",
            "future_only_field": true
        }))
        .unwrap();
        vault
            .write_scoped_encrypted_bytes(
                &PathBuf::from("apps").join("ver_app").join("data.enc"),
                "selfware-mobile:v1:ver_app:data",
                &future_json,
            )
            .unwrap();
        assert!(matches!(
            vault.load_data("ver_app"),
            Err(VaultError::DowngradeUnsupported {
                found_version: 99,
                max_supported: DATA_STORE_SCHEMA_VERSION,
                ..
            })
        ));

        // 4. Assistant thread helpers & ephemeral rejection (`burnable_confidant` + `burnable*`).
        assert!(vault
            .save_assistant_thread_json("burnable_confidant", &json!({ "secret": 1 }))
            .is_err());
        assert!(vault
            .save_assistant_thread_json("burnable_room", &json!({ "secret": 2 }))
            .is_err());
        assert!(vault
            .load_assistant_thread_json::<serde_json::Value>("BURNABLE_room")
            .is_err());
        assert!(vault.delete_assistant_thread("burnable_room").is_err());
        assert!(!tmp.0.join("assistant").exists());
        vault
            .save_assistant_thread_json("thread_alpha", &json!({ "turn": 1, "text": "hello" }))
            .unwrap();
        assert_eq!(
            vault.list_assistant_thread_ids().unwrap(),
            vec!["thread_alpha"]
        );
        let loaded_t: serde_json::Value = vault
            .load_assistant_thread_json("thread_alpha")
            .unwrap()
            .unwrap();
        assert_eq!(loaded_t["text"], "hello");

        // Populate new directories to confirm cryptographic_wipe_all sweeps all of them.
        fs::create_dir_all(tmp.0.join("md_workspaces").join("s1")).unwrap();
        fs::write(
            tmp.0.join("md_workspaces").join("s1").join("workspace.enc"),
            b"abc",
        )
        .unwrap();
        fs::create_dir_all(tmp.0.join("migration_staging")).unwrap();
        fs::write(
            tmp.0.join("migration_staging").join("active_tx.enc"),
            b"abc",
        )
        .unwrap();
        fs::create_dir_all(tmp.0.join("quarantine")).unwrap();
        fs::write(tmp.0.join("quarantine").join("q.corrupt"), b"abc").unwrap();
        fs::write(tmp.0.join(".migration.lock"), b"pid=1").unwrap();

        let wipe = vault.cryptographic_wipe_all().unwrap();
        assert!(wipe.key_zeroized);
        assert!(!tmp.0.join("md_workspaces").exists());
        assert!(!tmp.0.join("assistant").exists());
        assert!(!tmp.0.join("migration_staging").exists());
        assert!(!tmp.0.join("quarantine").exists());
        assert!(!tmp.0.join(".migration.lock").exists());
    }

    #[test]
    fn p1_multi_handle_os_flock_and_save_bundle_cas_reject_stale_writers() {
        use std::sync::{Arc, Barrier};
        use std::time::{Duration, Instant};

        let tmp = VaultTempDir::new("flock_and_cas");
        let raw_key = [0x42u8; 32];
        let vault_a = EncryptedVault::open(&tmp.0, raw_key).expect("open vault_a");
        let vault_b = EncryptedVault::open(&tmp.0, raw_key).expect("open vault_b");

        let mut b1 = synthesize_micro_app("Build a symptom tracker", None, TIER2_BUILDER_MODEL_ID);
        b1.id = "cas_app".to_string();
        b1.version = 1;

        // 1. Initial creation with stale non-zero expected_revision fails closed.
        assert!(matches!(
            vault_a.save_bundle_cas(&b1, Some(3)),
            Err(VaultError::RevisionConflict {
                expected: 3,
                actual: 0
            })
        ));

        // 2. Initial creation with `None` succeeds and establishes monotonic revision 1.
        let rev1 = vault_a
            .save_bundle_cas(&b1, None)
            .expect("initial CAS create");
        assert_eq!(rev1, 1);
        assert_eq!(vault_b.current_bundle_revision("cas_app").unwrap(), Some(1));

        // 3. Re-creating an existing app with `expected_revision: None` fails closed (`actual = 1`).
        let mut b_dup = b1.clone();
        b_dup.version = 2;
        assert!(matches!(
            vault_b.save_bundle_cas(&b_dup, None),
            Err(VaultError::RevisionConflict {
                expected: 0,
                actual: 1
            })
        ));

        // 4. Two concurrent threads contending on OS `flock` with the same base revision `Some(1)`:
        //    exactly ONE thread wins (`Ok(2)`), and the stale writer is rejected (`RevisionConflict { expected: 1, actual: 2 }`).
        let root_path = tmp.0.clone();
        let barrier = Arc::new(Barrier::new(2));
        let mut handles = Vec::new();
        for idx in 0..2usize {
            let root_clone = root_path.clone();
            let bar = Arc::clone(&barrier);
            let mut candidate = b1.clone();
            candidate.version = 2;
            candidate.title = format!("Concurrent Writer {idx}");
            handles.push(std::thread::spawn(move || {
                let handle_vault = EncryptedVault::open(&root_clone, raw_key).expect("open worker");
                bar.wait();
                handle_vault.save_bundle_cas(&candidate, Some(rev1))
            }));
        }

        let mut ok_revs = Vec::new();
        let mut conflicts = Vec::new();
        for h in handles {
            match h.join().expect("join cas thread") {
                Ok(new_rev) => ok_revs.push(new_rev),
                Err(VaultError::RevisionConflict { expected, actual }) => {
                    conflicts.push((expected, actual));
                }
                Err(other) => panic!("unexpected CAS error: {other:?}"),
            }
        }
        assert_eq!(
            ok_revs,
            vec![2],
            "exactly one concurrent CAS writer must win"
        );
        assert_eq!(
            conflicts,
            vec![(1, 2)],
            "losing concurrent CAS writer must receive RevisionConflict(1, 2)"
        );

        // 5. Verify OS advisory `LOCK_EX` blocks a second handle's `LOCK_SH` read until dropped.
        let ex_guard = vault_a
            .acquire_flock(VaultLockMode::Exclusive)
            .expect("acquire exclusive flock");
        assert_eq!(ex_guard.mode(), VaultLockMode::Exclusive);

        let root_reader = tmp.0.clone();
        let reader_ready = Arc::new(Barrier::new(2));
        let reader_ready_bg = Arc::clone(&reader_ready);
        let ex_guard_releasing = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let ex_guard_releasing_bg = Arc::clone(&ex_guard_releasing);
        let reader_thread = std::thread::spawn(move || {
            let v_reader = EncryptedVault::open(&root_reader, raw_key).expect("open reader");
            reader_ready_bg.wait();
            let loaded = v_reader.load_bundle("cas_app").expect("load after unlock");
            let saw_release = ex_guard_releasing_bg.load(std::sync::atomic::Ordering::Acquire);
            (Instant::now(), saw_release, loaded.version)
        });
        reader_ready.wait();
        let hold_start = Instant::now();
        std::thread::sleep(Duration::from_millis(60));
        ex_guard_releasing.store(true, std::sync::atomic::Ordering::Release);
        drop(ex_guard);

        let (finished_at, saw_release, loaded_ver) = reader_thread.join().expect("join reader");
        let waited = finished_at.saturating_duration_since(hold_start);
        assert_eq!(loaded_ver, 2);
        assert!(
            saw_release && waited >= Duration::from_millis(40),
            "OS flock LOCK_EX must block sibling handle LOCK_SH until released (saw_release={saw_release}, waited={waited:?})"
        );

        // 6. Rollback advances monotonic CAS revision so pre-rollback revision 2 cannot cause an ABA overwrite!
        let rolled = vault_a
            .rollback_to_version("cas_app", 1)
            .expect("rollback to v1");
        assert_eq!(rolled.version, 1);
        let post_rollback_rev = vault_a
            .current_bundle_revision("cas_app")
            .expect("read rev")
            .expect("present");
        assert!(
            post_rollback_rev >= 3,
            "rollback must advance monotonic CAS revision past 2 (got {post_rollback_rev})"
        );
        let mut stale_aba = rolled.clone();
        stale_aba.version = 3;
        assert!(matches!(
            vault_b.save_bundle_cas(&stale_aba, Some(2)),
            Err(VaultError::RevisionConflict {
                expected: 2,
                actual
            }) if actual == post_rollback_rev
        ));
    }

    #[test]
    fn p1_recover_newest_intact_bundle_skips_corrupted_v3_and_restores_v2_pair() {
        let tmp = VaultTempDir::new("multi_snap_recover");
        let key = EncryptedVault::generate_device_key();
        let vault = EncryptedVault::open_with_zeroizing_key(&tmp.0, key).expect("open vault");

        // Build versions v1 -> v2 -> v3 -> v4 (active = v4, snapshots = v1, v2, v3 + paired data snapshots).
        let mut b1 = synthesize_micro_app("Build a symptom tracker", None, TIER2_BUILDER_MODEL_ID);
        b1.id = "recover_app".to_string();
        b1.title = "Recover v1".to_string();
        let v1 = vault
            .put_or_upgrade_bundle(b1, PrivacyMode::SovereignDeviceOnly)
            .expect("save v1");
        assert_eq!(v1.version, 1);
        vault
            .append_record(
                "recover_app",
                "daily_logs",
                json!({ "record_id": "r1", "medication": "Water", "severity": 2, "note": "v1" }),
            )
            .expect("append r1");

        let mut b2 = v1.clone();
        b2.title = "Recover v2 Intact".to_string();
        let v2 = vault
            .put_or_upgrade_bundle(b2, PrivacyMode::SovereignDeviceOnly)
            .expect("upgrade to v2");
        assert_eq!(v2.version, 2);
        vault
            .append_record(
                "recover_app",
                "daily_logs",
                json!({ "record_id": "r2", "medication": "Electrolytes", "severity": 3, "note": "v2" }),
            )
            .expect("append r2");

        let mut b3 = v2.clone();
        b3.title = "Recover v3 Corrupt".to_string();
        let v3 = vault
            .put_or_upgrade_bundle(b3, PrivacyMode::SovereignDeviceOnly)
            .expect("upgrade to v3");
        assert_eq!(v3.version, 3);
        vault
            .append_record(
                "recover_app",
                "daily_logs",
                json!({ "record_id": "r3", "medication": "Magnesium", "severity": 4, "note": "v3" }),
            )
            .expect("append r3");

        let mut b4 = v3.clone();
        b4.title = "Recover v4 Active Corrupt".to_string();
        let v4 = vault
            .put_or_upgrade_bundle(b4, PrivacyMode::SovereignDeviceOnly)
            .expect("upgrade to v4");
        assert_eq!(v4.version, 4);

        let app_dir = vault.app_dir("recover_app").unwrap();
        let snap_dir = app_dir.join("snapshots");
        assert_eq!(
            vault.list_snapshot_versions("recover_app").unwrap(),
            vec![1, 2, 3]
        );

        // Corrupt BOTH primary `bundle.enc` (v4) AND newest snapshot `snapshots/v3.enc`!
        let primary_path = app_dir.join("bundle.enc");
        let mut corrupt_primary = fs::read(&primary_path).unwrap();
        let last_p = corrupt_primary.len() - 1;
        corrupt_primary[last_p] ^= 0xFF;
        fs::write(&primary_path, &corrupt_primary).unwrap();

        let v3_snap_path = snap_dir.join("v3.enc");
        let mut corrupt_v3 = fs::read(&v3_snap_path).unwrap();
        let last_v3 = corrupt_v3.len() - 1;
        corrupt_v3[last_v3] ^= 0xAA;
        fs::write(&v3_snap_path, &corrupt_v3).unwrap();

        assert!(matches!(
            vault.load_bundle("recover_app"),
            Err(VaultError::TamperDetected { .. })
        ));

        // `recover_newest_intact_bundle` scans v3 -> v2 -> v1 in descending order,
        // skips corrupted v3.enc, and restores v2.enc + paired v2.data.enc (over v1.enc)!
        let (recovered, recovered_ver) = vault
            .recover_newest_intact_bundle("recover_app")
            .expect("must skip corrupt v3.enc and recover intact v2.enc");
        assert_eq!(recovered_ver, 2);
        assert_eq!(recovered.version, 2);
        assert_eq!(recovered.title, "Recover v2 Intact");

        // Primary bundle.enc and data.enc are now healthy at v2!
        let reloaded = vault
            .load_bundle("recover_app")
            .expect("load restored primary");
        assert_eq!(reloaded.version, 2);
        assert_eq!(reloaded.title, "Recover v2 Intact");
        let restored_data = vault
            .load_data("recover_app")
            .expect("load restored v2 data");
        assert_eq!(restored_data.records["daily_logs"].len(), 2);
        assert_eq!(restored_data.records["daily_logs"][1]["record_id"], "r2");
    }

    #[test]
    fn concurrent_vault_flock_mesh_identity_cas_and_corrupt_snapshot_fallback() {
        use std::sync::{Arc, Barrier};
        use std::thread;

        let tmp_dir = std::env::temp_dir().join(format!(
            "selfware_vault_cas_mesh_test_{}_{}",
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
        let sample_bundle = |id: &str, version: u64, title: &str| {
            let mut b =
                synthesize_micro_app("Build a private note tracker", None, TIER2_BUILDER_MODEL_ID);
            b.id = id.to_string();
            b.version = version;
            b.title = title.to_string();
            b
        };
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

        let mut stale = d1.clone();
        stale.revision = 2;
        let cas_err = vault
            .save_data_cas("cas_probe", Some(0), &stale)
            .expect_err("stale CAS expected_revision=0 must fail");
        assert!(
            matches!(
                cas_err,
                VaultError::RevisionConflict {
                    expected: 0,
                    actual: 1,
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

    #[test]
    fn p1_6_incomplete_snapshot_pair_descent_dirfd_nofollow_and_kdf_v2() {
        // 1. RFC 6070 / NIST SHA-256 vector for pure-Rust RFC 2898 `pbkdf2_hmac_sha256` (c = 4096).
        let mut dk = [0u8; 32];
        pbkdf2_hmac_sha256(b"password", b"salt", 4_096, &mut dk);
        assert_eq!(
            hex::encode(dk),
            "c5e478d59288c841aa530db6845c4c8d962893a001ce4e11a4963873aa98134a"
        );
        assert_eq!(RECOVERY_PBKDF2_ITERATIONS, 210_000);
        assert_eq!(RECOVERY_KDF_V2_ID, "pbkdf2-hmac-sha256-v2");

        // 2. Reject hardcoded public example keys (`000102..1f`, `010203..20`, `deadbeef * 8`).
        let make_tmp = |label: &str| {
            std::env::temp_dir().join(format!(
                "selfware_vault_{label}_{}_{}",
                std::process::id(),
                rand::random::<u64>()
            ))
        };
        let tmp_dir = make_tmp("p1_6_descent_dirfd");
        let sample_bundle = |id: &str, version: u64, title: &str| {
            let mut b =
                synthesize_micro_app("Build a private note tracker", None, TIER2_BUILDER_MODEL_ID);
            b.id = id.to_string();
            b.version = version;
            b.title = title.to_string();
            b
        };
        let seq_zero: [u8; 32] = std::array::from_fn(|i| i as u8);
        let seq_one: [u8; 32] = std::array::from_fn(|i| (i + 1) as u8);
        let deadbeef: [u8; 32] = [
            0xde, 0xad, 0xbe, 0xef, 0xde, 0xad, 0xbe, 0xef, 0xde, 0xad, 0xbe, 0xef, 0xde, 0xad,
            0xbe, 0xef, 0xde, 0xad, 0xbe, 0xef, 0xde, 0xad, 0xbe, 0xef, 0xde, 0xad, 0xbe, 0xef,
            0xde, 0xad, 0xbe, 0xef,
        ];
        for forbidden in [seq_zero, seq_one, deadbeef, [0u8; 32]] {
            assert!(matches!(
                EncryptedVault::open(&tmp_dir, forbidden),
                Err(VaultError::WeakKey)
            ));
        }

        let derived = EncryptedVault::derive_key_from_passphrase(
            b"correct-horse-battery-staple-v2",
            b"unique-16b-salt!",
        );
        let vault = EncryptedVault::open_with_zeroizing_key(&tmp_dir, derived)
            .expect("open vault with PBKDF2-derived key");

        // 3. Incomplete active/snapshot pair descent:
        //    Create v1, v2, v3, v4 (writing complete `(v1.enc, v1.data.enc)` .. `(v3.enc, v3.data.enc)`).
        for (ver, label) in [
            (1u64, "v1_ok"),
            (2, "v2_orphan"),
            (3, "v3_orphan"),
            (4, "v4_active"),
        ] {
            vault
                .put_or_upgrade_bundle(
                    sample_bundle("pair_descent", ver, &format!("Title {ver}")),
                    PrivacyMode::SovereignDeviceOnly,
                )
                .expect("save bundle version");
            let mut d = vault.load_data("pair_descent").expect("load data");
            d.kv.insert("tag".to_string(), serde_json::json!(label));
            vault.save_data("pair_descent", &d).expect("save data");
        }

        let app_dir = tmp_dir.join("apps").join("pair_descent");
        let snaps_dir = app_dir.join("snapshots");
        // Make v3 incomplete (missing `v3.data.enc`), v2 incomplete (missing `v2.enc`),
        // and active v4 incomplete (missing `data.enc`).
        fs::remove_file(snaps_dir.join("v3.data.enc")).expect("remove v3.data.enc");
        fs::remove_file(snaps_dir.join("v2.enc")).expect("remove v2.enc");
        fs::remove_file(app_dir.join("data.enc")).expect("remove active data.enc");

        // `list_snapshot_versions` reports only intact pairs (`[1]`), and `recover_newest_intact_bundle`
        // descends past incomplete v4, v3, and v2 to intact `(v1.enc, v1.data.enc)`!
        assert_eq!(
            vault
                .list_snapshot_versions("pair_descent")
                .expect("list intact snapshot pairs"),
            vec![1]
        );
        let (healed_bundle, healed_ver) = vault
            .recover_newest_intact_bundle("pair_descent")
            .expect("recovery must descend to intact v1 pair when active data.enc is missing");
        assert_eq!(healed_ver, 1);
        assert_eq!(healed_bundle.version, 1);
        let healed_data = vault
            .load_data("pair_descent")
            .expect("restored v1.data.enc must be intact");
        assert_eq!(
            healed_data.kv.get("tag").and_then(|v| v.as_str()),
            Some("v1_ok")
        );

        // 4. Atomic locked export + Unix `O_NOFOLLOW | O_DIRECTORY` intermediate symlink rejection
        //    + directory `fsync` error propagation.
        let exported_path = vault
            .write_export_file_atomic_locked(Path::new("nested/audit.json"), br#"{"ok":true}"#)
            .expect("atomic locked export");
        assert_eq!(
            fs::read(&exported_path).expect("read exported file"),
            br#"{"ok":true}"#
        );

        #[cfg(unix)]
        {
            assert!(
                matches!(
                    sync_dir_raw_fd_checked(-1, Path::new("invalid_fd_probe")),
                    Err(VaultError::Io { .. })
                ),
                "directory fsync errors on invalid descriptors must propagate"
            );

            let outside_dir = make_tmp("p1_6_outside_target");
            fs::create_dir_all(&outside_dir).expect("create outside dir");
            let evil_parent = tmp_dir.join("exports").join("symlink_parent");
            std::os::unix::fs::symlink(&outside_dir, &evil_parent)
                .expect("create intermediate parent symlink");
            let sym_err = vault
                .write_export_file_atomic_locked(
                    Path::new("symlink_parent/escape.json"),
                    b"escaped",
                )
                .expect_err("O_NOFOLLOW | O_DIRECTORY must reject intermediate parent symlink");
            assert!(
                matches!(
                    sym_err,
                    VaultError::Io { .. } | VaultError::TamperDetected { .. }
                ),
                "expected Io/TamperDetected on symlinked parent component, got {sym_err:?}"
            );
            assert!(!outside_dir.join("escape.json").exists());
            let _ = fs::remove_dir_all(&outside_dir);
        }

        let _ = fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn two_handle_key_rotation_refuses_stale_handle_writes_without_corrupting_ciphertext() {
        let tmp = VaultTempDir::new("two_handle_stale_key_epoch_refusal");
        let old_key = EncryptedVault::generate_device_key();
        let new_key = EncryptedVault::generate_device_key();

        // Open two distinct `EncryptedVault` handles pointing at the same vault directory under `old_key`.
        let mut handle_a = EncryptedVault::open_with_zeroizing_key(&tmp.0, old_key.clone())
            .expect("open handle A");
        let stale_handle_b =
            EncryptedVault::open_with_zeroizing_key(&tmp.0, old_key).expect("open handle B");
        assert_eq!(handle_a.opened_key_epoch(), 1);
        assert_eq!(stale_handle_b.opened_key_epoch(), 1);

        let mut initial_bundle =
            synthesize_micro_app("Build a habit tracker", None, "deterministic-local-builder");
        initial_bundle.id = "epoch_guarded_app".to_string();
        initial_bundle.version = 1;
        handle_a
            .save_bundle(&initial_bundle, PrivacyMode::SovereignDeviceOnly)
            .expect("save v1 under epoch 1");
        handle_a
            .save_privacy_ledger(&serde_json::json!({"epoch_marker": "before_rotation"}))
            .expect("save ledger under epoch 1");

        // Rotate the vault encryption key on `handle_a` (`epoch 1 -> 2`).
        let rot_receipt = handle_a
            .rotate_vault_key(new_key.clone())
            .expect("rotate vault key on handle A");
        assert!(rot_receipt.rotated);
        assert_eq!(rot_receipt.previous_key_epoch, 1);
        assert_eq!(rot_receipt.new_key_epoch, 2);
        assert_eq!(handle_a.opened_key_epoch(), 2);

        // `stale_handle_b` still holds `old_key` (`opened_key_epoch == 1`).
        // Every write path on `stale_handle_b` MUST fail closed with `VaultError::StaleKeyEpoch`
        // inside `.vault.lock` BEFORE writing any old-key ciphertext!
        let mut stale_edit = initial_bundle.clone();
        stale_edit.version = 2;
        stale_edit.title = "Stale Old-Key Overwrite".to_string();
        assert!(matches!(
            stale_handle_b.save_bundle(&stale_edit, PrivacyMode::SovereignDeviceOnly),
            Err(VaultError::StaleKeyEpoch {
                opened_epoch: 1,
                current_epoch: 2,
            })
        ));
        assert!(matches!(
            stale_handle_b.put_or_upgrade_bundle(stale_edit, PrivacyMode::SovereignDeviceOnly),
            Err(VaultError::StaleKeyEpoch {
                opened_epoch: 1,
                current_epoch: 2,
            })
        ));
        assert!(matches!(
            stale_handle_b
                .save_privacy_ledger(&serde_json::json!({"epoch_marker": "stale_poison"})),
            Err(VaultError::StaleKeyEpoch {
                opened_epoch: 1,
                current_epoch: 2,
            })
        ));
        assert!(matches!(
            stale_handle_b.write_scoped_encrypted_bytes(
                Path::new("prefs/user_prefs_v1.enc"),
                "selfware-mobile:v1:user-prefs",
                b"{\"stale\":true}",
            ),
            Err(VaultError::StaleKeyEpoch {
                opened_epoch: 1,
                current_epoch: 2,
            })
        ));

        // Verify post-rotation ciphertext on disk was NEVER modified or poisoned by `stale_handle_b`:
        // `handle_a` (and a freshly opened `handle_c` with `new_key`) still decrypt cleanly!
        let loaded_a = handle_a
            .load_bundle("epoch_guarded_app")
            .expect("post-rotation bundle intact on handle A");
        assert_eq!(loaded_a.version, 1);
        assert_ne!(loaded_a.title, "Stale Old-Key Overwrite");

        let handle_c =
            EncryptedVault::open_with_zeroizing_key(&tmp.0, new_key).expect("open fresh handle C");
        assert_eq!(handle_c.opened_key_epoch(), 2);
        let loaded_c = handle_c
            .load_bundle("epoch_guarded_app")
            .expect("post-rotation bundle intact on fresh handle C");
        assert_eq!(loaded_c.version, 1);
        let ledger_c: serde_json::Value = handle_c
            .load_privacy_ledger()
            .expect("post-rotation ledger intact")
            .expect("ledger present");
        assert_eq!(ledger_c["epoch_marker"], "before_rotation");
    }

    #[test]
    fn cryptographic_wipe_tombstones_key_epoch_and_fences_out_second_live_handle() {
        let tmp = VaultTempDir::new("wipe_tombstone_epoch_fence");
        let old_key = EncryptedVault::generate_device_key();
        let fresh_key = EncryptedVault::generate_device_key();

        let mut handle_a = EncryptedVault::open_with_zeroizing_key(&tmp.0, old_key.clone())
            .expect("open handle A");
        let stale_handle_b =
            EncryptedVault::open_with_zeroizing_key(&tmp.0, old_key).expect("open handle B");
        assert_eq!(handle_a.opened_key_epoch(), 1);
        assert_eq!(stale_handle_b.opened_key_epoch(), 1);

        let mut initial_bundle =
            synthesize_micro_app("Build a habit tracker", None, "deterministic-local-builder");
        initial_bundle.id = "wipe_fenced_app".to_string();
        initial_bundle.version = 1;
        handle_a
            .save_bundle(&initial_bundle, PrivacyMode::SovereignDeviceOnly)
            .expect("save v1 under epoch 1");

        // Cryptographic wipe on `handle_a` advances `.key_epoch` (`1 -> 2`) instead of deleting it.
        let wipe_receipt = handle_a.cryptographic_wipe_all().expect("wipe all");
        assert!(wipe_receipt.key_zeroized);
        assert_eq!(handle_a.opened_key_epoch(), 2);
        assert_eq!(
            EncryptedVault::read_on_disk_key_epoch_unlocked(&tmp.0).unwrap(),
            2
        );

        // `stale_handle_b` (still holding unzeroized `old_key` at epoch 1) MUST be fenced out
        // with `VaultError::StaleKeyEpoch` even BEFORE `rekey_after_wipe` is called!
        assert!(matches!(
            stale_handle_b.save_bundle(&initial_bundle, PrivacyMode::SovereignDeviceOnly),
            Err(VaultError::StaleKeyEpoch {
                opened_epoch: 1,
                current_epoch: 2,
            })
        ));
        assert!(matches!(
            stale_handle_b
                .save_privacy_ledger(&serde_json::json!({"repopulate_attempt": "blocked"})),
            Err(VaultError::StaleKeyEpoch {
                opened_epoch: 1,
                current_epoch: 2,
            })
        ));
        assert!(!tmp.0.join("apps").join("wipe_fenced_app").exists());
        assert!(!tmp.0.join("privacy_ledger.enc").exists());

        // `handle_a` can still rekey cleanly (`2 -> 3`), keeping `stale_handle_b` fenced out.
        handle_a
            .rekey_after_wipe(fresh_key)
            .expect("rekey handle A after wipe");
        assert_eq!(handle_a.opened_key_epoch(), 3);
        assert!(matches!(
            stale_handle_b.put_or_upgrade_bundle(initial_bundle, PrivacyMode::SovereignDeviceOnly),
            Err(VaultError::StaleKeyEpoch {
                opened_epoch: 1,
                current_epoch: 3,
            })
        ));
    }
}
