//! Audited NIST FIPS 203 (`ML-KEM-768`) & FIPS 204 (`ML-DSA-65`) Post-Quantum
//! Sovereign Device Identity & Offline Recovery (`swpq1...`).
//!
//! Implements Selfware's dual-custody Post-Quantum Recovery Key protocol:
//! - Generates a single 256-bit (`32 B`) CSPRNG master root `R_pq` sealed at rest inside
//!   the hardware-backed [`EncryptedVault`] (`identity/pq_root_v2.enc`), never uploaded to
//!   any cloud server (`0 B` cloud egress, zero cloud escrow).
//! - Deterministically derives domain-separated secrets via RFC 5869 HKDF-SHA256:
//!   - `VaultBackupKey` (`32 B`, `"selfware:v2:vault-aes256gcm"`)
//!   - `MlKem768Seed (d, z)` (`64 B`, `"selfware:v2:ml-kem-768-seed"`) -> NIST FIPS 203 `ML-KEM-768`
//!   - `MlDsa65Seed (xi)` (`32 B`, `"selfware:v2:ml-dsa-65-seed"`) -> NIST FIPS 204 `ML-DSA-65`
//!   - `RecoveryFingerprint` (`16 B`, `"selfware:v2:recovery-fp"`)
//! - Encodes/decodes offline user recovery keys as BIP-350 Bech32m strings (`swpq1...`)
//!   with error-detecting checksums so a user can always regain full sovereign identity and
//!   decrypt portable `SWMV` v2 (`ML-KEM-768` + `AES-256-GCM` + `ML-DSA-65`) backups on a
//!   new device — OR perform a 1-tap cryptographic key shred that destroys all local keys.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};

use aes_gcm::{
    aead::{Aead, KeyInit as AeadKeyInit, Payload},
    Aes256Gcm, Nonce,
};
use ml_dsa::{
    EncodedVerifyingKey, Keypair as MlDsaKeypair, MlDsa65, Seed as MlDsaSeed,
    Signature as MlDsaSignature, SigningKey as MlDsaSigningKey, VerifyingKey as MlDsaVerifyingKey,
};
use ml_kem::{
    Ciphertext as MlKemCiphertext, Decapsulate, DecapsulationKey as MlKemDecapsulationKey,
    EncapsulationKey as MlKemEncapsulationKey, KeyExport as MlKemKeyExport, MlKem768,
    Seed as MlKemSeed, B32 as MlKemB32,
};
use rand::Rng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use zeroize::{Zeroize, Zeroizing};

use crate::health_diagnostics::{
    HealthDiagnosticsError, HkdfSha256AesGcmPqAdapter, PostQuantumRecoveryProvider,
};
use crate::vault::{
    atomic_write_file_confined, confined_path_exists, ensure_private_dir_confined,
    read_regular_file_confined, verify_confined_path_no_symlinks, wipe_tree_recursive,
    EncryptedVault, EnrolledHardwareBiometricRecord, VaultError, VaultLockMode,
};

/// Advisory OS `flock` lockfile name inside `<vault_root>/` serializing PQ identity creation,
/// recovery, persistence, and cryptographic shred across concurrent threads and handles (`P3`).
pub const PQ_IDENTITY_LOCK_FILENAME: &str = ".pq_identity.lock";

#[derive(Debug)]
struct RawPqFlockHandle {
    file: File,
}

impl Drop for RawPqFlockHandle {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;
            // SAFETY: `self.file` owns a valid open file descriptor until `Drop` completes;
            // keeping `.pq_identity.lock` on disk avoids Unix `flock` + `unlink` split-inode races.
            let _ = unsafe { libc::flock(self.file.as_raw_fd(), libc::LOCK_UN) };
        }
        let _ = &self.file;
    }
}

#[cfg(unix)]
thread_local! {
    static THREAD_HELD_PQ_IDENTITY_FLOCKS: RefCell<BTreeMap<(u64, u64), Weak<RawPqFlockHandle>>> =
        const { RefCell::new(BTreeMap::new()) };
}

struct PqIdentityLockGuard {
    _handle: Arc<RawPqFlockHandle>,
    #[cfg(unix)]
    reentrant_key: Option<(u64, u64)>,
}

impl PqIdentityLockGuard {
    fn acquire(root_dir: &Path) -> Result<Self, PqIdentityError> {
        ensure_private_dir_confined(root_dir, root_dir)?;
        let lock_path = root_dir.join(PQ_IDENTITY_LOCK_FILENAME);
        verify_confined_path_no_symlinks(root_dir, &lock_path, true)?;
        if let Ok(lock_meta) = fs::symlink_metadata(&lock_path) {
            if lock_meta.file_type().is_symlink() || !lock_meta.file_type().is_file() {
                return Err(PqIdentityError::VaultError(format!(
                    "refusing symlinked or non-regular {PQ_IDENTITY_LOCK_FILENAME} at '{}'",
                    lock_path.display()
                )));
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
        let file = opts.open(&lock_path).map_err(|e| {
            PqIdentityError::VaultError(format!(
                "failed to open {PQ_IDENTITY_LOCK_FILENAME} at '{}': {e}",
                lock_path.display()
            ))
        })?;
        let file_meta = file.metadata().map_err(|e| {
            PqIdentityError::VaultError(format!(
                "failed to stat {PQ_IDENTITY_LOCK_FILENAME} at '{}': {e}",
                lock_path.display()
            ))
        })?;
        if !file_meta.file_type().is_file() {
            return Err(PqIdentityError::VaultError(format!(
                "opened {PQ_IDENTITY_LOCK_FILENAME} at '{}' is not a regular file",
                lock_path.display()
            )));
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            use std::os::unix::io::AsRawFd;
            let key = (file_meta.dev(), file_meta.ino());
            if let Some(existing_arc) = THREAD_HELD_PQ_IDENTITY_FLOCKS
                .try_with(|map| map.borrow().get(&key).and_then(Weak::upgrade))
                .ok()
                .flatten()
            {
                drop(file);
                return Ok(Self {
                    _handle: existing_arc,
                    reentrant_key: Some(key),
                });
            }
            loop {
                // SAFETY: `file` owns a valid open file descriptor.
                let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
                if rc == 0 {
                    break;
                }
                let err = std::io::Error::last_os_error();
                if err.kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(PqIdentityError::VaultError(format!(
                    "flock(LOCK_EX) on '{}' failed: {err}",
                    lock_path.display()
                )));
            }
            let handle = Arc::new(RawPqFlockHandle { file });
            let _ = THREAD_HELD_PQ_IDENTITY_FLOCKS.try_with(|map| {
                map.borrow_mut().insert(key, Arc::downgrade(&handle));
            });
            Ok(Self {
                _handle: handle,
                reentrant_key: Some(key),
            })
        }

        #[cfg(not(unix))]
        {
            Ok(Self {
                _handle: Arc::new(RawPqFlockHandle { file }),
            })
        }
    }
}

impl Drop for PqIdentityLockGuard {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(key) = self.reentrant_key {
            let _ = THREAD_HELD_PQ_IDENTITY_FLOCKS.try_with(|map| {
                let mut map = map.borrow_mut();
                if Arc::strong_count(&self._handle) <= 1 {
                    map.remove(&key);
                }
            });
        }
    }
}

/// Human-readable Bech32m prefix for offline Selfware Post-Quantum Recovery Keys (`swpq1...`).
pub const SWPQ_BECH32M_HRP: &str = "swpq";

/// BIP-350 Bech32m checksum constant.
const BECH32M_CONST: u32 = 0x2bc8_30a3;

/// Exact byte size of the NIST FIPS 203 `ML-KEM-768` encapsulation (public) key (`1,184 B`).
pub const ML_KEM_768_EK_BYTES: usize = 1_184;

/// Exact byte size of a NIST FIPS 203 `ML-KEM-768` ciphertext (`1,088 B`).
pub const ML_KEM_768_CT_BYTES: usize = 1_088;

/// Exact byte size of a NIST FIPS 203 `ML-KEM-768` compact seed `(d, z)` (`64 B`).
pub const ML_KEM_768_SEED_BYTES: usize = 64;

/// Exact byte size of the NIST FIPS 204 `ML-DSA-65` verifying (public) key (`1,952 B`).
pub const ML_DSA_65_VK_BYTES: usize = 1_952;

/// Exact byte size of a NIST FIPS 204 `ML-DSA-65` signature (`3,309 B`).
pub const ML_DSA_65_SIG_BYTES: usize = 3_309;

/// Exact byte size of a NIST FIPS 204 `ML-DSA-65` compact seed `xi` (`32 B`).
pub const ML_DSA_65_SEED_BYTES: usize = 32;

/// Portable `SWMV` v2 backup magic header.
pub const SWMV_V2_MAGIC: &str = "SWMV";

/// Legacy portable `SWMV` v1 format version (read-only authenticated recovery + mandatory v2 reseal).
pub const SWMV_V1_VERSION: u8 = 1;

/// Portable `SWMV` v2 format version.
pub const SWMV_V2_VERSION: u8 = 2;

/// Post-quantum descriptor for the upgraded FIPS 203 + FIPS 204 recovery provider.
pub const PQ_FIPS_PROVIDER_DESCRIPTOR: &str =
    "pq-recovery-trait-v1 (fips203-ml-kem-768+fips204-ml-dsa-65)";

/// Envelope prefix for FIPS 203/204 sealed health timeline snapshots (`SWPQ2:...`).
pub const SWPQ2_SNAPSHOT_PREFIX: &str = "SWPQ2";

const HKDF_SALT_V2: &[u8] = b"selfware-mobile:pq-root:v2";
const INFO_VAULT_BACKUP_KEY: &[u8] = b"selfware:v2:vault-aes256gcm";
const INFO_ML_KEM_768_SEED: &[u8] = b"selfware:v2:ml-kem-768-seed";
const INFO_ML_DSA_65_SEED: &[u8] = b"selfware:v2:ml-dsa-65-seed";
const INFO_RECOVERY_FINGERPRINT: &[u8] = b"selfware:v2:recovery-fp";
const INFO_SWMV_V1_BACKUP_AEAD: &[u8] = b"selfware:v1:swmv-backup-aead";
const INFO_SWMV_V2_BACKUP_AEAD: &[u8] = b"selfware:v2:swmv-backup-aead";
const VAULT_IDENTITY_AAD: &str = "selfware-mobile:v2:pq-identity:root";
const PQ_ROOT_FILENAME: &str = "pq_root_v2.enc";

/// Typed errors returned by the Post-Quantum Device Identity & Recovery engine.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum PqIdentityError {
    /// Master PQ root key was all-zero or wrong length.
    #[error("invalid 256-bit post-quantum root key material")]
    WeakOrInvalidRoot,
    /// Bech32m `swpq1...` encoding/decoding or checksum check failed.
    #[error("invalid swpq1 Bech32m recovery key: {0}")]
    InvalidRecoveryKey(String),
    /// Public key, ciphertext, or signature had invalid length or failed cryptographic verification.
    #[error("post-quantum cryptographic verification failed: {0}")]
    CryptoVerificationFailed(String),
    /// Portable `SWMV` v2 backup envelope was malformed, tampered, or mismatched.
    #[error("portable SWMV v2 backup error: {0}")]
    BackupEnvelopeError(String),
    /// Underlying encrypted vault storage or I/O error.
    #[error("encrypted vault identity persistence error: {0}")]
    VaultError(String),
}

impl From<VaultError> for PqIdentityError {
    fn from(value: VaultError) -> Self {
        Self::VaultError(value.to_string())
    }
}

/// Non-secret public summary of a device's FIPS 203 + FIPS 204 Post-Quantum Identity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PqDeviceIdentityPublic {
    /// Protocol version (`2`).
    pub version: u8,
    /// Key encapsulation standard (`"ML-KEM-768"` / NIST FIPS 203).
    pub kem_algorithm: String,
    /// Digital signature standard (`"ML-DSA-65"` / NIST FIPS 204).
    pub sig_algorithm: String,
    /// Symmetric backup cipher (`"AES-256-GCM"`).
    pub aead_algorithm: String,
    /// Non-secret 16-byte recovery verification badge (32 lowercase hex chars).
    pub recovery_fingerprint_hex: String,
    /// Public decentralized identifier derived strictly from non-secret fingerprint (`did:swpq1:<fp>`).
    #[serde(default)]
    pub did_swpq1: String,
    /// Lowercase hex SHA-256 digest of the `1,184 B` `ML-KEM-768` encapsulation key.
    pub kem_public_key_sha256: String,
    /// Lowercase hex SHA-256 digest of the `1,952 B` `ML-DSA-65` verifying key.
    pub dsa_public_key_sha256: String,
    /// Hex-encoded `1,184 B` `ML-KEM-768` encapsulation key.
    pub kem_public_key_hex: String,
    /// Hex-encoded `1,952 B` `ML-DSA-65` verifying key.
    pub dsa_public_key_hex: String,
    /// Exact byte length of `kem_public_key` (`1184`).
    pub kem_public_key_bytes: usize,
    /// Exact byte length of `dsa_public_key` (`1952`).
    pub dsa_public_key_bytes: usize,
    /// Always `0` — zero cloud key escrow or network egress.
    pub cloud_bytes_sent: u64,
}

/// Result of verifying an offline `swpq1...` Bech32m recovery key without persisting it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryKeyVerification {
    /// Always `true` when checksum and key expansion succeed.
    pub valid: bool,
    /// Non-secret 32-hex-char fingerprint for visual confirmation.
    pub recovery_fingerprint_hex: String,
    /// Lowercase hex SHA-256 of the re-derived `ML-KEM-768` public key.
    pub kem_public_key_sha256: String,
    /// Lowercase hex SHA-256 of the re-derived `ML-DSA-65` public key.
    pub dsa_public_key_sha256: String,
}

/// Signed challenge proof emitted by [`PqIdentityMaterial::sign_challenge`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PqSignatureProof {
    /// Signature algorithm (`"ML-DSA-65"`).
    pub algorithm: String,
    /// Recovery fingerprint of the signing device identity.
    pub recovery_fingerprint_hex: String,
    /// Hex-encoded `1,952 B` `ML-DSA-65` verifying key.
    pub verifying_key_hex: String,
    /// Lowercase hex SHA-256 of the signed message.
    pub message_sha256: String,
    /// Domain context string bound into FIPS 204 `ctx`.
    pub context: String,
    /// Hex-encoded `3,309 B` `ML-DSA-65` signature.
    pub signature_hex: String,
    /// Exact byte length of the signature (`3309`).
    pub signature_bytes: usize,
}

/// Portable `SWMV` v2 post-quantum encrypted backup envelope (`ML-KEM-768` + `AES-256-GCM` + optional `ML-DSA-65`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PqPortableBackupEnvelope {
    /// Fixed envelope magic (`"SWMV"`).
    pub magic: String,
    /// Format version (`2`).
    pub version: u8,
    /// Key encapsulation algorithm (`"ML-KEM-768"`).
    pub kem_algorithm: String,
    /// Signature algorithm (`"ML-DSA-65"`).
    pub sig_algorithm: String,
    /// Authenticated encryption cipher (`"AES-256-GCM"`).
    pub aead_algorithm: String,
    /// Domain-binding AAD label (e.g. `"vault-snapshot"` or `"health-timeline"`).
    pub aad_label: String,
    /// Recipient `ML-KEM-768` public key SHA-256 digest.
    pub recipient_kem_sha256: String,
    /// Hex-encoded `1,088 B` `ML-KEM-768` encapsulated ciphertext.
    pub kem_ciphertext_hex: String,
    /// Hex-encoded `12 B` AES-256-GCM nonce.
    pub nonce_hex: String,
    /// Hex-encoded AES-256-GCM ciphertext + 16 B authentication tag.
    pub ciphertext_hex: String,
    /// Optional hex-encoded `1,952 B` `ML-DSA-65` sender verifying key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signer_verifying_key_hex: Option<String>,
    /// Optional hex-encoded `3,309 B` `ML-DSA-65` signature over the canonical envelope digest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature_hex: Option<String>,
    /// Always `0` — offline user-held portable backup with zero cloud escrow.
    pub cloud_bytes_sent: u64,
}

/// Structured receipt emitted by 1-tap Post-Quantum key shred.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PqKeyShredReceipt {
    /// Always `true` on clean shred completion.
    pub ok: bool,
    /// Number of sealed identity files overwritten and unlinked from the vault.
    pub identity_files_shredded: usize,
    /// Confirms all in-RAM `Zeroizing` roots and seeds were zeroized.
    pub ram_zeroized: bool,
    /// Always `true` — caller should also invoke OS hardware Keychain/Keystore alias deletion.
    pub requires_platform_key_delete: bool,
    /// Always `0` cloud bytes transmitted.
    pub cloud_bytes_sent: u64,
    /// Honest dual-custody notice explaining device erasure vs. user-held offline `swpq1...` key.
    pub dual_custody_notice: String,
}

/// Derived in-RAM Post-Quantum identity secrets (all automatically zeroized on `Drop`).
pub struct PqIdentityMaterial {
    root_pq: Zeroizing<[u8; 32]>,
    vault_backup_key: Zeroizing<[u8; 32]>,
    ml_kem_768_seed: Zeroizing<[u8; ML_KEM_768_SEED_BYTES]>,
    ml_dsa_65_seed: Zeroizing<[u8; ML_DSA_65_SEED_BYTES]>,
    recovery_fingerprint: [u8; 16],
    public: PqDeviceIdentityPublic,
}

impl Drop for PqIdentityMaterial {
    fn drop(&mut self) {
        self.root_pq.zeroize();
        self.vault_backup_key.zeroize();
        self.ml_kem_768_seed.zeroize();
        self.ml_dsa_65_seed.zeroize();
        self.recovery_fingerprint.zeroize();
    }
}

impl PqIdentityMaterial {
    /// Generate a fresh device-unique 256-bit CSPRNG root `R_pq` and expand FIPS 203/204 keys.
    pub fn generate_random() -> Result<Self, PqIdentityError> {
        let mut root = Zeroizing::new([0u8; 32]);
        loop {
            rand::rng().fill_bytes(&mut *root);
            if !crate::vault::is_forbidden_weak_or_example_key(&*root) {
                break;
            }
        }
        Self::from_root_bytes(root)
    }

    /// Deterministically derive `VaultBackupKey`, `ML-KEM-768`, `ML-DSA-65`, and
    /// `RecoveryFingerprint` from a 256-bit `R_pq` root via HKDF-SHA256.
    pub fn from_root_bytes(root_pq: Zeroizing<[u8; 32]>) -> Result<Self, PqIdentityError> {
        if crate::vault::is_forbidden_weak_or_example_key(&*root_pq) {
            return Err(PqIdentityError::WeakOrInvalidRoot);
        }
        Self::from_root_bytes_unchecked_for_v1_recovery(root_pq)
    }

    fn from_root_bytes_unchecked_for_v1_recovery(
        root_pq: Zeroizing<[u8; 32]>,
    ) -> Result<Self, PqIdentityError> {
        if root_pq.iter().all(|&b| b == 0) {
            return Err(PqIdentityError::WeakOrInvalidRoot);
        }

        let prk = hkdf_sha256_extract(HKDF_SALT_V2, &*root_pq);
        let vault_backup_key = hkdf_expand_32(&prk, INFO_VAULT_BACKUP_KEY);
        let ml_kem_768_seed = hkdf_expand_64(&prk, INFO_ML_KEM_768_SEED);
        let ml_dsa_65_seed = hkdf_expand_32(&prk, INFO_ML_DSA_65_SEED);
        let fp_full = hkdf_expand_32(&prk, INFO_RECOVERY_FINGERPRINT);
        let mut recovery_fingerprint = [0u8; 16];
        recovery_fingerprint.copy_from_slice(&fp_full[..16]);

        let kem_seed_arr = MlKemSeed::try_from(ml_kem_768_seed.as_slice())
            .map_err(|_| PqIdentityError::WeakOrInvalidRoot)?;
        let dk = MlKemDecapsulationKey::<MlKem768>::from_seed(kem_seed_arr);
        let ek_bytes = dk.encapsulation_key().to_bytes();
        let ek_slice: &[u8] = ek_bytes.as_slice();
        assert_eq!(ek_slice.len(), ML_KEM_768_EK_BYTES);

        let dsa_seed_arr = MlDsaSeed::try_from(ml_dsa_65_seed.as_slice())
            .map_err(|_| PqIdentityError::WeakOrInvalidRoot)?;
        let sk = MlDsaSigningKey::<MlDsa65>::from_seed(&dsa_seed_arr);
        let vk_bytes = sk.verifying_key().encode();
        let vk_slice: &[u8] = vk_bytes.as_slice();
        assert_eq!(vk_slice.len(), ML_DSA_65_VK_BYTES);

        let recovery_fingerprint_hex = hex::encode(recovery_fingerprint);
        let did_swpq1 = format!("did:swpq1:{recovery_fingerprint_hex}");
        let public = PqDeviceIdentityPublic {
            version: SWMV_V2_VERSION,
            kem_algorithm: "ML-KEM-768".to_string(),
            sig_algorithm: "ML-DSA-65".to_string(),
            aead_algorithm: "AES-256-GCM".to_string(),
            recovery_fingerprint_hex,
            did_swpq1,
            kem_public_key_sha256: hex::encode(Sha256::digest(ek_slice)),
            dsa_public_key_sha256: hex::encode(Sha256::digest(vk_slice)),
            kem_public_key_hex: hex::encode(ek_slice),
            dsa_public_key_hex: hex::encode(vk_slice),
            kem_public_key_bytes: ek_slice.len(),
            dsa_public_key_bytes: vk_slice.len(),
            cloud_bytes_sent: 0,
        };

        Ok(Self {
            root_pq,
            vault_backup_key,
            ml_kem_768_seed,
            ml_dsa_65_seed,
            recovery_fingerprint,
            public,
        })
    }

    /// Reconstruct the exact deterministic PQ identity from an offline `swpq1...` Bech32m key.
    pub fn from_swpq_recovery_key(swpq_key: &str) -> Result<Self, PqIdentityError> {
        let root = decode_swpq_recovery_key(swpq_key)?;
        Self::from_root_bytes(root)
    }

    /// Export the offline user-held `swpq1...` Bech32m recovery key inside a `Zeroizing<String>`.
    pub fn export_swpq_recovery_key(&self) -> Zeroizing<String> {
        encode_swpq_recovery_key(&self.root_pq)
    }

    /// Inspect the non-secret public metadata and public keys.
    pub fn public(&self) -> &PqDeviceIdentityPublic {
        &self.public
    }

    /// Access the derived 32-byte `VaultBackupKey` (`Zeroizing`).
    pub fn vault_backup_key(&self) -> &Zeroizing<[u8; 32]> {
        &self.vault_backup_key
    }

    /// Load an existing hardware-vault-sealed PQ identity or provision a fresh device-unique one.
    pub fn load_or_create_in_vault(
        vault: &EncryptedVault,
    ) -> Result<(Self, bool), PqIdentityError> {
        let _pq_lock = PqIdentityLockGuard::acquire(vault.root_dir())?;
        let _flock = vault.acquire_flock(VaultLockMode::Exclusive)?;
        let path = identity_root_path(vault);
        if confined_path_exists(vault.root_dir(), &path)? {
            let blob = read_regular_file_confined(vault.root_dir(), &path)?;
            let plain = Zeroizing::new(vault.decrypt_scoped_bytes(
                VAULT_IDENTITY_AAD,
                &blob,
                PQ_ROOT_FILENAME,
            )?);
            if plain.len() != 32 {
                return Err(PqIdentityError::WeakOrInvalidRoot);
            }
            let mut root = Zeroizing::new([0u8; 32]);
            root.copy_from_slice(&plain);
            let mat = Self::from_root_bytes(root)?;
            Ok((mat, false))
        } else {
            let mat = Self::generate_random()?;
            mat.persist_to_vault(vault)?;
            Ok((mat, true))
        }
    }

    /// Recover a deterministic PQ identity from `swpq1...` and seal it into `vault`.
    pub fn recover_into_vault(
        vault: &EncryptedVault,
        swpq_key: &str,
    ) -> Result<Self, PqIdentityError> {
        let _pq_lock = PqIdentityLockGuard::acquire(vault.root_dir())?;
        let _flock = vault.acquire_flock(VaultLockMode::Exclusive)?;
        let mat = Self::from_swpq_recovery_key(swpq_key)?;
        mat.persist_to_vault(vault)?;
        Ok(mat)
    }

    /// Seal `R_pq` into `<vault_root>/identity/pq_root_v2.enc` using `EncryptedVault`'s
    /// hardware-wrapped AES-256-GCM key with crash-atomic, symlink-free I/O.
    pub fn persist_to_vault(&self, vault: &EncryptedVault) -> Result<(), PqIdentityError> {
        let _pq_lock = PqIdentityLockGuard::acquire(vault.root_dir())?;
        let _flock = vault.acquire_flock(VaultLockMode::Exclusive)?;
        let id_dir = vault.root_dir().join("identity");
        ensure_private_dir_confined(vault.root_dir(), &id_dir)?;
        let path = identity_root_path(vault);
        let blob = vault.encrypt_scoped_bytes(VAULT_IDENTITY_AAD, &*self.root_pq)?;
        atomic_write_file_confined(vault.root_dir(), &path, &blob)?;
        Ok(())
    }

    /// Sign an arbitrary challenge/message with NIST FIPS 204 **`ML-DSA-65`** bound to `context`.
    pub fn sign_challenge(
        &self,
        message: &[u8],
        context: &str,
    ) -> Result<PqSignatureProof, PqIdentityError> {
        if context.len() > 255 {
            return Err(PqIdentityError::CryptoVerificationFailed(
                "FIPS 204 signing context must be <= 255 bytes".to_string(),
            ));
        }
        let dsa_seed_arr = MlDsaSeed::try_from(self.ml_dsa_65_seed.as_slice())
            .map_err(|_| PqIdentityError::WeakOrInvalidRoot)?;
        let sk = MlDsaSigningKey::<MlDsa65>::from_seed(&dsa_seed_arr);
        let sig = sk
            .expanded_key()
            .sign_deterministic(message, context.as_bytes())
            .map_err(|_| {
                PqIdentityError::CryptoVerificationFailed("ML-DSA-65 signing failed".to_string())
            })?;
        let sig_encoded = sig.encode();
        let sig_slice: &[u8] = sig_encoded.as_slice();
        assert_eq!(sig_slice.len(), ML_DSA_65_SIG_BYTES);

        Ok(PqSignatureProof {
            algorithm: "ML-DSA-65".to_string(),
            recovery_fingerprint_hex: self.public.recovery_fingerprint_hex.clone(),
            verifying_key_hex: self.public.dsa_public_key_hex.clone(),
            message_sha256: hex::encode(Sha256::digest(message)),
            context: context.to_string(),
            signature_hex: hex::encode(sig_slice),
            signature_bytes: sig_slice.len(),
        })
    }

    /// Decapsulate a `1,088 B` NIST FIPS 203 **`ML-KEM-768`** ciphertext into its `32 B` shared secret.
    pub fn decapsulate_ml_kem_768(
        &self,
        kem_ciphertext: &[u8],
    ) -> Result<Zeroizing<[u8; 32]>, PqIdentityError> {
        if kem_ciphertext.len() != ML_KEM_768_CT_BYTES {
            return Err(PqIdentityError::CryptoVerificationFailed(format!(
                "invalid ML-KEM-768 ciphertext length {} (expected {ML_KEM_768_CT_BYTES})",
                kem_ciphertext.len()
            )));
        }
        let kem_seed_arr = MlKemSeed::try_from(self.ml_kem_768_seed.as_slice())
            .map_err(|_| PqIdentityError::WeakOrInvalidRoot)?;
        let dk = MlKemDecapsulationKey::<MlKem768>::from_seed(kem_seed_arr);
        let ct = MlKemCiphertext::<MlKem768>::try_from(kem_ciphertext).map_err(|_| {
            PqIdentityError::CryptoVerificationFailed("malformed ML-KEM-768 ciphertext".to_string())
        })?;
        let shared = dk.decapsulate(&ct);
        let mut out = Zeroizing::new([0u8; 32]);
        out.copy_from_slice(shared.as_slice());
        Ok(out)
    }
}

/// Cryptographically shred all sealed PQ identity files inside `<vault_root>/identity/`.
pub fn shred_pq_identity_in_vault(
    vault: &EncryptedVault,
) -> Result<PqKeyShredReceipt, PqIdentityError> {
    let _pq_lock = PqIdentityLockGuard::acquire(vault.root_dir())?;
    let _flock = vault.acquire_flock(VaultLockMode::Exclusive)?;
    let id_dir = vault.root_dir().join("identity");
    let files_shredded = if id_dir.exists() || id_dir.symlink_metadata().is_ok() {
        let (f, _) = wipe_tree_recursive(&id_dir)?;
        f
    } else {
        0
    };
    Ok(PqKeyShredReceipt {
        ok: true,
        identity_files_shredded: files_shredded,
        ram_zeroized: true,
        requires_platform_key_delete: true,
        cloud_bytes_sent: 0,
        dual_custody_notice: "Local Post-Quantum identity root and derived ML-KEM-768 / ML-DSA-65 seeds have been cryptographically shredded on this device (0 B cloud). If you also destroy your offline swpq1... recovery key, recovery is mathematically impossible.".to_string(),
    })
}

/// Verify a NIST FIPS 204 **`ML-DSA-65`** signature against `verifying_key_bytes`, `message`, and `context`.
pub fn verify_pq_signature(
    verifying_key_bytes: &[u8],
    message: &[u8],
    context: &str,
    signature_bytes: &[u8],
) -> Result<bool, PqIdentityError> {
    if verifying_key_bytes.len() != ML_DSA_65_VK_BYTES {
        return Err(PqIdentityError::CryptoVerificationFailed(format!(
            "invalid ML-DSA-65 verifying key length {} (expected {ML_DSA_65_VK_BYTES})",
            verifying_key_bytes.len()
        )));
    }
    if signature_bytes.len() != ML_DSA_65_SIG_BYTES {
        return Err(PqIdentityError::CryptoVerificationFailed(format!(
            "invalid ML-DSA-65 signature length {} (expected {ML_DSA_65_SIG_BYTES})",
            signature_bytes.len()
        )));
    }
    if context.len() > 255 {
        return Err(PqIdentityError::CryptoVerificationFailed(
            "FIPS 204 context exceeds 255 bytes".to_string(),
        ));
    }
    let vk_arr = EncodedVerifyingKey::<MlDsa65>::try_from(verifying_key_bytes).map_err(|_| {
        PqIdentityError::CryptoVerificationFailed("malformed ML-DSA-65 verifying key".to_string())
    })?;
    let vk = MlDsaVerifyingKey::<MlDsa65>::decode(&vk_arr);
    let Ok(sig) = MlDsaSignature::<MlDsa65>::try_from(signature_bytes) else {
        return Ok(false);
    };
    Ok(vk.verify_with_context(message, context.as_bytes(), &sig))
}

/// Encapsulate a fresh 32-byte shared secret to a `1,184 B` **`ML-KEM-768`** encapsulation key.
pub fn encapsulate_ml_kem_768(
    recipient_ek_bytes: &[u8],
) -> Result<(Vec<u8>, Zeroizing<[u8; 32]>), PqIdentityError> {
    if recipient_ek_bytes.len() != ML_KEM_768_EK_BYTES {
        return Err(PqIdentityError::CryptoVerificationFailed(format!(
            "invalid ML-KEM-768 encapsulation key length {} (expected {ML_KEM_768_EK_BYTES})",
            recipient_ek_bytes.len()
        )));
    }
    let ek_arr = ml_kem::Key::<MlKemEncapsulationKey<MlKem768>>::try_from(recipient_ek_bytes)
        .map_err(|_| {
            PqIdentityError::CryptoVerificationFailed("malformed ML-KEM-768 public key".to_string())
        })?;
    let ek = MlKemEncapsulationKey::<MlKem768>::new(&ek_arr).map_err(|_| {
        PqIdentityError::CryptoVerificationFailed(
            "ML-KEM-768 encapsulation key check failed".into(),
        )
    })?;
    let mut rand_m = Zeroizing::new([0u8; 32]);
    rand::rng().fill_bytes(&mut *rand_m);
    let m_arr = MlKemB32::try_from(rand_m.as_slice())
        .map_err(|_| PqIdentityError::CryptoVerificationFailed("RNG failure".into()))?;
    let (ct, ss) = ek.encapsulate_deterministic(&m_arr);
    let mut shared = Zeroizing::new([0u8; 32]);
    shared.copy_from_slice(ss.as_slice());
    Ok((ct.as_slice().to_vec(), shared))
}

/// Seal arbitrary plaintext into a portable `SWMV` v2 post-quantum backup envelope using
/// **`ML-KEM-768`** + **`AES-256-GCM`** + optional **`ML-DSA-65`** envelope authentication.
pub fn seal_portable_backup(
    recipient_ek_bytes: &[u8],
    signer: Option<&PqIdentityMaterial>,
    plaintext: &[u8],
    aad_label: &str,
) -> Result<PqPortableBackupEnvelope, PqIdentityError> {
    let label = aad_label.trim();
    if label.is_empty() || label.len() > 64 {
        return Err(PqIdentityError::BackupEnvelopeError(
            "aad_label must be 1..=64 bytes".to_string(),
        ));
    }
    let (kem_ct, shared_secret) = encapsulate_ml_kem_768(recipient_ek_bytes)?;
    let prk = hkdf_sha256_extract(HKDF_SALT_V2, &*shared_secret);
    let aead_key = hkdf_expand_32(&prk, INFO_SWMV_V2_BACKUP_AEAD);

    let mut nonce_bytes = [0u8; 12];
    rand::rng().fill_bytes(&mut nonce_bytes);
    let recipient_kem_sha256 = hex::encode(Sha256::digest(recipient_ek_bytes));
    let kem_ct_sha256 = hex::encode(Sha256::digest(&kem_ct));
    let aad = format!("SWMV2:{label}:{recipient_kem_sha256}:{kem_ct_sha256}");

    let cipher = Aes256Gcm::new((&*aead_key).into());
    let ciphertext = cipher
        .encrypt(
            Nonce::from_slice(&nonce_bytes),
            Payload {
                msg: plaintext,
                aad: aad.as_bytes(),
            },
        )
        .map_err(|_| {
            PqIdentityError::BackupEnvelopeError("AES-256-GCM backup sealing failed".to_string())
        })?;

    let mut env = PqPortableBackupEnvelope {
        magic: SWMV_V2_MAGIC.to_string(),
        version: SWMV_V2_VERSION,
        kem_algorithm: "ML-KEM-768".to_string(),
        sig_algorithm: "ML-DSA-65".to_string(),
        aead_algorithm: "AES-256-GCM".to_string(),
        aad_label: label.to_string(),
        recipient_kem_sha256,
        kem_ciphertext_hex: hex::encode(&kem_ct),
        nonce_hex: hex::encode(nonce_bytes),
        ciphertext_hex: hex::encode(&ciphertext),
        signer_verifying_key_hex: None,
        signature_hex: None,
        cloud_bytes_sent: 0,
    };

    if let Some(id) = signer {
        let digest = canonical_backup_envelope_digest(&env);
        let proof = id.sign_challenge(&digest, "selfware-swmv-v2-backup")?;
        env.signer_verifying_key_hex = Some(proof.verifying_key_hex);
        env.signature_hex = Some(proof.signature_hex);
    }

    Ok(env)
}

/// Verify and decrypt a portable `SWMV` v2 (or authenticated legacy v1 via [`open_portable_backup_with_v1_reseal`])
/// post-quantum backup envelope using `identity`, pinning any `ML-DSA-65` signature to `identity.public().dsa_public_key_hex`.
pub fn open_portable_backup(
    identity: &PqIdentityMaterial,
    env: &PqPortableBackupEnvelope,
) -> Result<Zeroizing<Vec<u8>>, PqIdentityError> {
    if env.magic == SWMV_V2_MAGIC && env.version == SWMV_V1_VERSION {
        let (plain, _resealed) = open_portable_backup_with_v1_reseal(identity, identity, env)?;
        return Ok(plain);
    }
    if env.magic != SWMV_V2_MAGIC || env.version != SWMV_V2_VERSION {
        return Err(PqIdentityError::BackupEnvelopeError(format!(
            "unsupported backup envelope magic='{}' version={}",
            env.magic, env.version
        )));
    }
    open_portable_backup_inner(identity, env, None, None, false)
}

/// Verify and decrypt a portable `SWMV` v2 (or authenticated legacy v1) backup envelope while
/// enforcing an exact domain-separated `expected_aad_label` match fail-closed.
pub fn open_portable_backup_with_aad(
    identity: &PqIdentityMaterial,
    env: &PqPortableBackupEnvelope,
    expected_aad_label: &str,
) -> Result<Zeroizing<Vec<u8>>, PqIdentityError> {
    let exp_aad = expected_aad_label.trim();
    if exp_aad.is_empty() || exp_aad.len() > 64 {
        return Err(PqIdentityError::BackupEnvelopeError(
            "expected_aad_label must be 1..=64 non-empty bytes".to_string(),
        ));
    }
    if env.aad_label != exp_aad {
        return Err(PqIdentityError::BackupEnvelopeError(format!(
            "backup envelope aad_label '{}' mismatches expected '{exp_aad}'",
            env.aad_label
        )));
    }
    if env.magic == SWMV_V2_MAGIC && env.version == SWMV_V1_VERSION {
        let (plain, _resealed) = open_portable_backup_with_v1_reseal(identity, identity, env)?;
        return Ok(plain);
    }
    if env.magic != SWMV_V2_MAGIC || env.version != SWMV_V2_VERSION {
        return Err(PqIdentityError::BackupEnvelopeError(format!(
            "unsupported backup envelope magic='{}' version={}",
            env.magic, env.version
        )));
    }
    open_portable_backup_inner(identity, env, None, Some(exp_aad), false)
}

/// Verify and decrypt a portable `SWMV` v2 backup envelope signed by an explicitly pinned
/// `expected_signer_dsa_vk_hex` (`ML-DSA-65` verifying key hex) and optional `expected_aad_label`.
pub fn open_portable_backup_with_expected_signer(
    identity: &PqIdentityMaterial,
    env: &PqPortableBackupEnvelope,
    expected_signer_dsa_vk_hex: &str,
    expected_aad_label: Option<&str>,
) -> Result<Zeroizing<Vec<u8>>, PqIdentityError> {
    let pinned_vk = expected_signer_dsa_vk_hex.trim();
    if pinned_vk.is_empty() {
        return Err(PqIdentityError::BackupEnvelopeError(
            "expected_signer_dsa_vk_hex must not be empty".to_string(),
        ));
    }
    if env.magic != SWMV_V2_MAGIC || env.version != SWMV_V2_VERSION {
        return Err(PqIdentityError::BackupEnvelopeError(format!(
            "unsupported backup envelope magic='{}' version={}",
            env.magic, env.version
        )));
    }
    open_portable_backup_inner(identity, env, Some(pinned_vk), expected_aad_label, true)
}

/// Authenticate and decrypt a portable `SWMV` backup envelope (`version == 1` or `version == 2`),
/// mandatorily resealing any `version == 1` envelope (or re-keyed recipient) into a fresh
/// `SWMV` `v2` (`ML-KEM-768` + `AES-256-GCM` + `ML-DSA-65`) envelope under `reseal_identity` (`P1/P2 #8`).
pub fn open_portable_backup_with_v1_reseal(
    decrypt_identity: &PqIdentityMaterial,
    reseal_identity: &PqIdentityMaterial,
    env: &PqPortableBackupEnvelope,
) -> Result<(Zeroizing<Vec<u8>>, Option<PqPortableBackupEnvelope>), PqIdentityError> {
    if crate::vault::is_forbidden_weak_or_example_key(&*reseal_identity.root_pq) {
        return Err(PqIdentityError::WeakOrInvalidRoot);
    }
    if env.magic != SWMV_V2_MAGIC
        || (env.version != SWMV_V1_VERSION && env.version != SWMV_V2_VERSION)
    {
        return Err(PqIdentityError::BackupEnvelopeError(format!(
            "unsupported backup envelope magic='{}' version={}",
            env.magic, env.version
        )));
    }
    let plain = open_portable_backup_inner(decrypt_identity, env, None, None, false)?;
    let needs_reseal = env.version == SWMV_V1_VERSION
        || decrypt_identity.public().kem_public_key_sha256
            != reseal_identity.public().kem_public_key_sha256;
    if needs_reseal {
        let ek = hex::decode(&reseal_identity.public().kem_public_key_hex).map_err(|_| {
            PqIdentityError::BackupEnvelopeError("invalid reseal KEM public key".to_string())
        })?;
        let resealed = seal_portable_backup(&ek, Some(reseal_identity), &plain, &env.aad_label)?;
        Ok((plain, Some(resealed)))
    } else {
        Ok((plain, None))
    }
}

/// Authenticate a legacy `SWMV` `v1` portable backup envelope sealed under a legacy weak/example
/// 32-byte `R_pq` root, mandatorily resealing the recovered plaintext into a fresh `SWMV` `v2`
/// envelope under a non-weak `fresh_identity` (`P1/P2 #8`).
pub fn recover_and_reseal_legacy_swmv_v1_to_v2(
    legacy_root: Zeroizing<[u8; 32]>,
    fresh_identity: &PqIdentityMaterial,
    env: &PqPortableBackupEnvelope,
) -> Result<(Zeroizing<Vec<u8>>, PqPortableBackupEnvelope), PqIdentityError> {
    if crate::vault::is_forbidden_weak_or_example_key(&*fresh_identity.root_pq) {
        return Err(PqIdentityError::WeakOrInvalidRoot);
    }
    if env.magic != SWMV_V2_MAGIC || env.version != SWMV_V1_VERSION {
        return Err(PqIdentityError::BackupEnvelopeError(format!(
            "expected SWMV v1 envelope for legacy recovery, got magic='{}' version={}",
            env.magic, env.version
        )));
    }
    let legacy_id = PqIdentityMaterial::from_root_bytes_unchecked_for_v1_recovery(legacy_root)?;
    let (plain, resealed_opt) =
        open_portable_backup_with_v1_reseal(&legacy_id, fresh_identity, env)?;
    let resealed = resealed_opt.ok_or_else(|| {
        PqIdentityError::BackupEnvelopeError("mandatory SWMV v2 reseal missing".to_string())
    })?;
    Ok((plain, resealed))
}

/// Authenticate a legacy on-disk `SWMV` `v1` JSON backup file under `vault_root`, atomically write
/// the upgraded `SWMV` `v2` envelope (`*.swmv2.json`), and unlink the legacy `v1` file (`P1/P2 #8`).
pub fn migrate_portable_swmv_backup_file_v1_to_v2(
    vault: &EncryptedVault,
    v1_rel_under_exports: &std::path::Path,
    legacy_root_or_none: Option<Zeroizing<[u8; 32]>>,
    fresh_identity: &PqIdentityMaterial,
) -> Result<(Zeroizing<Vec<u8>>, PathBuf, PqPortableBackupEnvelope), PqIdentityError> {
    let _flock = vault.acquire_flock(VaultLockMode::Exclusive)?;
    if crate::vault::is_forbidden_weak_or_example_key(&*fresh_identity.root_pq) {
        return Err(PqIdentityError::WeakOrInvalidRoot);
    }
    let exports_dir = vault.root_dir().join("exports");
    let v1_abs = exports_dir.join(v1_rel_under_exports);
    let raw = read_regular_file_confined(vault.root_dir(), &v1_abs)?;
    let env: PqPortableBackupEnvelope = serde_json::from_slice(&raw)
        .map_err(|e| PqIdentityError::BackupEnvelopeError(format!("invalid SWMV JSON: {e}")))?;
    let (plain, resealed) = if let Some(legacy_root) = legacy_root_or_none {
        recover_and_reseal_legacy_swmv_v1_to_v2(legacy_root, fresh_identity, &env)?
    } else {
        let (pt, res_opt) =
            open_portable_backup_with_v1_reseal(fresh_identity, fresh_identity, &env)?;
        let res = match res_opt {
            Some(r) => r,
            None => {
                let ek =
                    hex::decode(&fresh_identity.public().kem_public_key_hex).map_err(|_| {
                        PqIdentityError::BackupEnvelopeError("invalid KEM key".to_string())
                    })?;
                seal_portable_backup(&ek, Some(fresh_identity), &pt, &env.aad_label)?
            }
        };
        (pt, res)
    };
    let rel_str = v1_rel_under_exports.to_string_lossy();
    let v2_rel_name = if let Some(stem) = rel_str.strip_suffix(".swmv1.json") {
        format!("{stem}.swmv2.json")
    } else if let Some(stem) = rel_str.strip_suffix(".swmv1.enc") {
        format!("{stem}.swmv2.enc")
    } else {
        format!("{rel_str}.swmv2.json")
    };
    let v2_bytes = serde_json::to_vec(&resealed)
        .map_err(|e| PqIdentityError::BackupEnvelopeError(e.to_string()))?;
    let written_v2 =
        vault.write_export_file_atomic_locked(std::path::Path::new(&v2_rel_name), &v2_bytes)?;
    if std::path::Path::new(&v2_rel_name) != v1_rel_under_exports {
        let _ = vault.remove_export_file_atomic_locked(v1_rel_under_exports)?;
    }
    Ok((plain, written_v2, resealed))
}

fn open_portable_backup_inner(
    identity: &PqIdentityMaterial,
    env: &PqPortableBackupEnvelope,
    expected_signer_vk_hex: Option<&str>,
    expected_aad_label: Option<&str>,
    require_signature: bool,
) -> Result<Zeroizing<Vec<u8>>, PqIdentityError> {
    let trimmed_aad = env.aad_label.trim();
    if trimmed_aad.is_empty() || env.aad_label.len() > 64 || env.aad_label != trimmed_aad {
        return Err(PqIdentityError::BackupEnvelopeError(
            "aad_label must be non-empty trimmed 1..=64 bytes".to_string(),
        ));
    }
    if let Some(raw_exp_aad) = expected_aad_label {
        let exp_aad = raw_exp_aad.trim();
        if exp_aad.is_empty() || env.aad_label != exp_aad {
            return Err(PqIdentityError::BackupEnvelopeError(format!(
                "backup envelope aad_label '{}' mismatches expected '{exp_aad}'",
                env.aad_label
            )));
        }
    }

    if env.kem_algorithm != "ML-KEM-768" || env.aead_algorithm != "AES-256-GCM" {
        return Err(PqIdentityError::BackupEnvelopeError(
            "unexpected PQ backup algorithm suite".to_string(),
        ));
    }
    let has_sig_fields = env.signer_verifying_key_hex.is_some() || env.signature_hex.is_some();
    if (env.version == SWMV_V2_VERSION || has_sig_fields) && env.sig_algorithm != "ML-DSA-65" {
        return Err(PqIdentityError::BackupEnvelopeError(format!(
            "unexpected PQ backup sig_algorithm '{}' (expected 'ML-DSA-65')",
            env.sig_algorithm
        )));
    }

    let pinned_vk_hex = expected_signer_vk_hex
        .unwrap_or(&identity.public().dsa_public_key_hex)
        .trim();

    // Fail-closed pinned ML-DSA-65 verification whenever signature fields are present (or required).
    match (&env.signer_verifying_key_hex, &env.signature_hex) {
        (Some(vk_hex), Some(sig_hex)) => {
            let vk_norm = vk_hex.trim().to_ascii_lowercase();
            let pinned_norm = pinned_vk_hex.to_ascii_lowercase();
            if pinned_norm.is_empty()
                || !crate::ed25519_mesh::ct_eq(vk_norm.as_bytes(), pinned_norm.as_bytes())
            {
                return Err(PqIdentityError::CryptoVerificationFailed(
                    "backup envelope signer_verifying_key_hex does not match pinned ML-DSA-65 identity"
                        .to_string(),
                ));
            }
            let vk_bytes = hex::decode(vk_hex.trim()).map_err(|_| {
                PqIdentityError::BackupEnvelopeError("invalid signer_verifying_key_hex".into())
            })?;
            let sig_bytes = hex::decode(sig_hex.trim()).map_err(|_| {
                PqIdentityError::BackupEnvelopeError("invalid signature_hex".into())
            })?;
            let digest = canonical_backup_envelope_digest(env);
            let verified = if env.version == SWMV_V1_VERSION {
                verify_pq_signature(&vk_bytes, &digest, "selfware-swmv-v1-backup", &sig_bytes)?
                    || verify_pq_signature(
                        &vk_bytes,
                        &digest,
                        "selfware-swmv-v2-backup",
                        &sig_bytes,
                    )?
            } else {
                verify_pq_signature(&vk_bytes, &digest, "selfware-swmv-v2-backup", &sig_bytes)?
            };
            if !verified {
                return Err(PqIdentityError::CryptoVerificationFailed(
                    "ML-DSA-65 backup envelope signature failed verification".to_string(),
                ));
            }
        }
        (None, None) => {
            if require_signature {
                return Err(PqIdentityError::BackupEnvelopeError(
                    "missing required ML-DSA-65 signature on backup envelope".to_string(),
                ));
            }
        }
        _ => {
            return Err(PqIdentityError::BackupEnvelopeError(
                "incomplete ML-DSA-65 signature metadata on backup envelope".to_string(),
            ));
        }
    }

    let kem_ct = hex::decode(&env.kem_ciphertext_hex)
        .map_err(|_| PqIdentityError::BackupEnvelopeError("invalid kem_ciphertext_hex".into()))?;
    let nonce_vec = hex::decode(&env.nonce_hex)
        .map_err(|_| PqIdentityError::BackupEnvelopeError("invalid nonce_hex".into()))?;
    let ciphertext = hex::decode(&env.ciphertext_hex)
        .map_err(|_| PqIdentityError::BackupEnvelopeError("invalid ciphertext_hex".into()))?;
    if nonce_vec.len() != 12 || ciphertext.len() < 16 {
        return Err(PqIdentityError::BackupEnvelopeError(
            "invalid nonce or ciphertext length".to_string(),
        ));
    }

    let shared_secret = identity.decapsulate_ml_kem_768(&kem_ct)?;
    let prk = hkdf_sha256_extract(HKDF_SALT_V2, &*shared_secret);
    let kem_ct_sha256 = hex::encode(Sha256::digest(&kem_ct));

    if env.version == SWMV_V1_VERSION {
        let aad_v1 = format!(
            "SWMV1:{}:{}:{kem_ct_sha256}",
            env.aad_label, env.recipient_kem_sha256
        );
        for info_label in [INFO_SWMV_V1_BACKUP_AEAD, INFO_SWMV_V2_BACKUP_AEAD] {
            let key_cand = hkdf_expand_32(&prk, info_label);
            let cipher = Aes256Gcm::new((&*key_cand).into());
            if let Ok(plain) = cipher.decrypt(
                Nonce::from_slice(&nonce_vec),
                Payload {
                    msg: &ciphertext,
                    aad: aad_v1.as_bytes(),
                },
            ) {
                return Ok(Zeroizing::new(plain));
            }
        }
        return Err(PqIdentityError::BackupEnvelopeError(
            "SWMV v1 AES-256-GCM authentication failed (wrong recovery key or tampered envelope)"
                .to_string(),
        ));
    }

    let aead_key = hkdf_expand_32(&prk, INFO_SWMV_V2_BACKUP_AEAD);
    let aad = format!(
        "SWMV2:{}:{}:{kem_ct_sha256}",
        env.aad_label, env.recipient_kem_sha256
    );
    let cipher = Aes256Gcm::new((&*aead_key).into());
    let plain = cipher
        .decrypt(
            Nonce::from_slice(&nonce_vec),
            Payload {
                msg: &ciphertext,
                aad: aad.as_bytes(),
            },
        )
        .map_err(|_| {
            PqIdentityError::BackupEnvelopeError(
                "SWMV v2 AES-256-GCM authentication failed (wrong recovery key or tampered envelope)"
                    .to_string(),
            )
        })?;

    Ok(Zeroizing::new(plain))
}

fn canonical_backup_envelope_digest(env: &PqPortableBackupEnvelope) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(env.magic.as_bytes());
    h.update([env.version]);
    h.update(env.kem_algorithm.as_bytes());
    h.update(env.sig_algorithm.as_bytes());
    h.update(env.aead_algorithm.as_bytes());
    h.update(env.aad_label.as_bytes());
    h.update(env.recipient_kem_sha256.as_bytes());
    h.update(env.kem_ciphertext_hex.as_bytes());
    h.update(env.nonce_hex.as_bytes());
    h.update(env.ciphertext_hex.as_bytes());
    let res = h.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&res);
    out
}

// ---------------------------------------------------------------------------
// F4.5 Health Diagnostics PostQuantumRecoveryProvider Upgrade (FIPS 203 + 204)
// ---------------------------------------------------------------------------

/// Audited NIST FIPS 203 (`ML-KEM-768`) + FIPS 204 (`ML-DSA-65`) implementation of
/// [`PostQuantumRecoveryProvider`] supporting offline `swpq1...` Bech32m keys directly
/// (and backward-compatible legacy hex keys via [`HkdfSha256AesGcmPqAdapter`]).
#[derive(Debug, Clone, Copy, Default)]
pub struct Fips203Fips204PqRecoveryProvider;

impl PostQuantumRecoveryProvider for Fips203Fips204PqRecoveryProvider {
    fn descriptor(&self) -> &'static str {
        PQ_FIPS_PROVIDER_DESCRIPTOR
    }

    fn derive_snapshot_key(
        &self,
        recovery_key: &[u8],
        salt: &[u8; 16],
    ) -> Result<Zeroizing<[u8; 32]>, HealthDiagnosticsError> {
        HkdfSha256AesGcmPqAdapter.derive_snapshot_key(recovery_key, salt)
    }

    fn seal_snapshot(
        &self,
        recovery_key: &str,
        plaintext: &[u8],
    ) -> Result<String, HealthDiagnosticsError> {
        let trimmed = recovery_key.trim();
        if trimmed.to_ascii_lowercase().starts_with("swpq1") {
            let identity = PqIdentityMaterial::from_swpq_recovery_key(trimmed)
                .map_err(|e| HealthDiagnosticsError::Recovery(e.to_string()))?;
            let ek_bytes = hex::decode(&identity.public().kem_public_key_hex)
                .map_err(|e| HealthDiagnosticsError::Recovery(e.to_string()))?;
            let env = seal_portable_backup(
                &ek_bytes,
                Some(&identity),
                plaintext,
                "health-timeline-snapshot",
            )
            .map_err(|e| HealthDiagnosticsError::Recovery(e.to_string()))?;
            let json_bytes = serde_json::to_vec(&env)
                .map_err(|e| HealthDiagnosticsError::Recovery(e.to_string()))?;
            Ok(format!(
                "{SWPQ2_SNAPSHOT_PREFIX}:{}",
                hex::encode(json_bytes)
            ))
        } else {
            HkdfSha256AesGcmPqAdapter.seal_snapshot(trimmed, plaintext)
        }
    }

    fn open_snapshot(
        &self,
        recovery_key: &str,
        sealed: &str,
    ) -> Result<Zeroizing<Vec<u8>>, HealthDiagnosticsError> {
        let trimmed_key = recovery_key.trim();
        let trimmed_sealed = sealed.trim();
        if let Some(hex_body) = trimmed_sealed.strip_prefix(&format!("{SWPQ2_SNAPSHOT_PREFIX}:")) {
            let identity = PqIdentityMaterial::from_swpq_recovery_key(trimmed_key)
                .map_err(|e| HealthDiagnosticsError::Recovery(e.to_string()))?;
            let raw_json = hex::decode(hex_body).map_err(|_| {
                HealthDiagnosticsError::Recovery("invalid SWPQ2 snapshot hex framing".to_string())
            })?;
            let env: PqPortableBackupEnvelope = serde_json::from_slice(&raw_json).map_err(|e| {
                HealthDiagnosticsError::Recovery(format!("invalid SWPQ2 envelope JSON: {e}"))
            })?;
            open_portable_backup_with_aad(&identity, &env, "health-timeline-snapshot")
                .map_err(|e| HealthDiagnosticsError::Recovery(e.to_string()))
        } else if trimmed_key.to_ascii_lowercase().starts_with("swpq1") {
            let root = decode_swpq_recovery_key(trimmed_key)
                .map_err(|e| HealthDiagnosticsError::Recovery(e.to_string()))?;
            let hex_key = Zeroizing::new(hex::encode(*root));
            crate::health_diagnostics::open_pq_recovery_snapshot_with_legacy_migration(
                &hex_key,
                trimmed_sealed,
            )
            .map(|(pt, _)| pt)
        } else {
            crate::health_diagnostics::open_pq_recovery_snapshot_with_legacy_migration(
                trimmed_key,
                trimmed_sealed,
            )
            .map(|(pt, _)| pt)
        }
    }

    fn open_snapshot_with_migration(
        &self,
        recovery_key: &str,
        sealed: &str,
    ) -> Result<(Zeroizing<Vec<u8>>, Option<String>), HealthDiagnosticsError> {
        let trimmed_key = recovery_key.trim();
        let trimmed_sealed = sealed.trim();
        if trimmed_sealed.starts_with(&format!("{SWPQ2_SNAPSHOT_PREFIX}:")) {
            self.open_snapshot(trimmed_key, trimmed_sealed)
                .map(|pt| (pt, None))
        } else if trimmed_key.to_ascii_lowercase().starts_with("swpq1") {
            let root = decode_swpq_recovery_key(trimmed_key)
                .map_err(|e| HealthDiagnosticsError::Recovery(e.to_string()))?;
            let hex_key = Zeroizing::new(hex::encode(*root));
            let (pt, _) =
                crate::health_diagnostics::open_pq_recovery_snapshot_with_legacy_migration(
                    &hex_key,
                    trimmed_sealed,
                )?;
            let upgraded_swpq2 = self.seal_snapshot(trimmed_key, &pt)?;
            Ok((pt, Some(upgraded_swpq2)))
        } else {
            crate::health_diagnostics::open_pq_recovery_snapshot_with_legacy_migration(
                trimmed_key,
                trimmed_sealed,
            )
        }
    }
}

// ---------------------------------------------------------------------------
// BIP-350 Bech32m Offline Recovery Key Codec (`swpq1...`)
// ---------------------------------------------------------------------------

const BECH32_CHARSET: &[u8; 32] = b"qpzry9x8gf2tvdw0s3jn54khce6mua7l";

/// Encode a 256-bit `R_pq` master root as a BIP-350 Bech32m offline recovery key (`swpq1...`).
pub fn encode_swpq_recovery_key(root_32: &[u8; 32]) -> Zeroizing<String> {
    let data_5bit = convert_8bit_to_5bit(root_32);
    let checksum = bech32m_create_checksum(SWPQ_BECH32M_HRP, &data_5bit);
    let mut out = String::with_capacity(SWPQ_BECH32M_HRP.len() + 1 + data_5bit.len() + 6);
    out.push_str(SWPQ_BECH32M_HRP);
    out.push('1');
    for &v in data_5bit.iter().chain(checksum.iter()) {
        out.push(BECH32_CHARSET[v as usize] as char);
    }
    Zeroizing::new(out)
}

/// Decode and checksum-verify an offline BIP-350 Bech32m `swpq1...` recovery key into `R_pq`.
pub fn decode_swpq_recovery_key(encoded: &str) -> Result<Zeroizing<[u8; 32]>, PqIdentityError> {
    let trimmed = encoded.trim();
    if trimmed.is_empty() || trimmed.len() > 128 {
        return Err(PqIdentityError::InvalidRecoveryKey(
            "unexpected recovery key length".to_string(),
        ));
    }
    let has_lower = trimmed.bytes().any(|b| b.is_ascii_lowercase());
    let has_upper = trimmed.bytes().any(|b| b.is_ascii_uppercase());
    if has_lower && has_upper {
        return Err(PqIdentityError::InvalidRecoveryKey(
            "mixed-case Bech32m recovery key is invalid".to_string(),
        ));
    }
    let lower = trimmed.to_ascii_lowercase();
    let Some((hrp, data_part)) = lower.rsplit_once('1') else {
        return Err(PqIdentityError::InvalidRecoveryKey(
            "missing Bech32m '1' separator".to_string(),
        ));
    };
    if hrp != SWPQ_BECH32M_HRP {
        return Err(PqIdentityError::InvalidRecoveryKey(format!(
            "expected HRP '{SWPQ_BECH32M_HRP}', got '{hrp}'"
        )));
    }
    if data_part.len() < 7 {
        return Err(PqIdentityError::InvalidRecoveryKey(
            "Bech32m data payload too short".to_string(),
        ));
    }

    let mut values = Vec::with_capacity(data_part.len());
    for b in data_part.bytes() {
        let Some(pos) = BECH32_CHARSET.iter().position(|&c| c == b) else {
            return Err(PqIdentityError::InvalidRecoveryKey(format!(
                "invalid Bech32m character '{}'",
                b as char
            )));
        };
        values.push(pos as u8);
    }
    if !bech32m_verify_checksum(hrp, &values) {
        return Err(PqIdentityError::InvalidRecoveryKey(
            "Bech32m checksum verification failed (typo or corrupted key)".to_string(),
        ));
    }

    let payload_5bit = &values[..values.len() - 6];
    let raw_bytes = Zeroizing::new(convert_5bit_to_8bit(payload_5bit)?);
    if raw_bytes.len() != 32 {
        return Err(PqIdentityError::InvalidRecoveryKey(format!(
            "decoded recovery key is {} bytes (expected 32)",
            raw_bytes.len()
        )));
    }
    if crate::vault::is_forbidden_weak_or_example_key(&raw_bytes) {
        return Err(PqIdentityError::WeakOrInvalidRoot);
    }
    let mut out = Zeroizing::new([0u8; 32]);
    out.copy_from_slice(&raw_bytes);
    Ok(out)
}

/// Validate an offline `swpq1...` key and return its non-secret verification fingerprint & key digests.
pub fn verify_swpq_recovery_key(
    swpq_key: &str,
) -> Result<RecoveryKeyVerification, PqIdentityError> {
    let identity = PqIdentityMaterial::from_swpq_recovery_key(swpq_key)?;
    Ok(RecoveryKeyVerification {
        valid: true,
        recovery_fingerprint_hex: identity.public().recovery_fingerprint_hex.clone(),
        kem_public_key_sha256: identity.public().kem_public_key_sha256.clone(),
        dsa_public_key_sha256: identity.public().dsa_public_key_sha256.clone(),
    })
}

/// BIP-350 Bech32m Human-Readable Part for M-of-N Shamir recovery shares (`swpqs1...`).
pub const SWPQS_SHAMIR_BECH32M_HRP: &str = "swpqs";

/// Verified hardware security postures permitted for [`BiometricApprovalProof::hsm_posture`].
pub const ALLOWED_BIOMETRIC_HSM_POSTURES: &[&str] = &[
    "secure_enclave",
    "strongbox",
    "hardware_tee",
    "titan_m2",
    "seeker_seed_vault",
];

/// Return `true` ONLY when `posture` names an audited hardware-backed biometric keystore
/// (`"secure_enclave"`, `"strongbox"`, `"hardware_tee"`, `"titan_m2"`, or `"seeker_seed_vault"`),
/// rejecting empty, software, mock, or unverified postures fail-closed.
pub fn is_hardware_attested_posture(posture: &str) -> bool {
    let norm = posture.trim().to_ascii_lowercase();
    ALLOWED_BIOMETRIC_HSM_POSTURES.contains(&norm.as_str())
}

/// Build the canonical P-256 ECDSA signing transcript for [`BiometricApprovalProof`].
pub fn build_biometric_intent_approval_transcript(
    challenge_nonce: &str,
    intent_sha256: &str,
    hsm_posture: &str,
    verified_at_unix: u64,
) -> String {
    format!(
        "selfware-biometric-intent:v1:{}:{}:{}:{}",
        challenge_nonce.trim(),
        intent_sha256.trim().to_ascii_lowercase(),
        hsm_posture.trim().to_ascii_lowercase(),
        verified_at_unix
    )
}

/// Hardware-bound biometric confirmation proof required by sensitive PQ recovery
/// export, wallet signing, or vault shred ceremonies (`AGENTS.md` Rule 3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BiometricApprovalProof {
    /// Single-use 32-hex+ challenge nonce issued by Rust for this exact intent.
    pub challenge_nonce: String,
    /// `SHA-256` hex digest binding approval to the exact pending operation/payload.
    pub intent_sha256: String,
    /// Verified hardware root posture (`"secure_enclave"`, `"strongbox"`, `"hardware_tee"`, `"titan_m2"`, `"seeker_seed_vault"`).
    pub hsm_posture: String,
    /// Native OS biometric attestation / P-256 ECDSA signature payload (non-empty hex/base64).
    pub attestation_payload: String,
    /// Unix timestamp (seconds) when biometric ceremony succeeded.
    pub verified_at_unix: u64,
}

impl BiometricApprovalProof {
    /// Return the canonical P-256 ECDSA signing transcript bound to this proof's fields.
    pub fn signing_transcript(&self) -> String {
        build_biometric_intent_approval_transcript(
            &self.challenge_nonce,
            &self.intent_sha256,
            &self.hsm_posture,
            self.verified_at_unix,
        )
    }

    /// Fail-closed validation of a native hardware biometric ceremony proof against
    /// `(expected_nonce, expected_intent_sha256, now_unix, max_age_secs)` without an enrolled key.
    pub fn validate_for_intent(
        &self,
        expected_nonce: &str,
        expected_intent_sha256: &str,
        now_unix: u64,
        max_age_secs: u64,
    ) -> Result<(), PqIdentityError> {
        self.validate_for_intent_with_enrolled_key(
            expected_nonce,
            expected_intent_sha256,
            now_unix,
            max_age_secs,
            None,
        )
    }

    /// Fail-closed validation of a native hardware biometric ceremony proof, additionally
    /// verifying the NIST P-256 `ECDSA-SHA256` signature in `attestation_payload` against
    /// `enrolled_biometric.biometric_pubkey_uncompressed_hex` whenever `enrolled_biometric` is `Some`.
    pub fn validate_for_intent_with_enrolled_key(
        &self,
        expected_nonce: &str,
        expected_intent_sha256: &str,
        now_unix: u64,
        max_age_secs: u64,
        enrolled_biometric: Option<&EnrolledHardwareBiometricRecord>,
    ) -> Result<(), PqIdentityError> {
        let exp_nonce = expected_nonce.trim();
        let got_nonce = self.challenge_nonce.trim();
        if exp_nonce.len() < 16
            || exp_nonce.chars().any(char::is_whitespace)
            || expected_nonce != exp_nonce
            || got_nonce.len() < 16
            || self.challenge_nonce != got_nonce
            || !crate::ed25519_mesh::ct_eq(got_nonce.as_bytes(), exp_nonce.as_bytes())
        {
            return Err(PqIdentityError::InvalidRecoveryKey(
                "biometric challenge nonce missing or mismatched".to_string(),
            ));
        }

        let exp_intent = expected_intent_sha256.trim();
        let got_intent = self.intent_sha256.trim();
        if exp_intent.len() != 64
            || !exp_intent.bytes().all(|b| b.is_ascii_hexdigit())
            || got_intent.len() != 64
            || !got_intent.bytes().all(|b| b.is_ascii_hexdigit())
            || !crate::ed25519_mesh::ct_eq(
                got_intent.to_ascii_lowercase().as_bytes(),
                exp_intent.to_ascii_lowercase().as_bytes(),
            )
        {
            return Err(PqIdentityError::InvalidRecoveryKey(
                "biometric intent SHA-256 mismatch".to_string(),
            ));
        }

        if !is_hardware_attested_posture(&self.hsm_posture) {
            return Err(PqIdentityError::InvalidRecoveryKey(format!(
                "rejected unverified or non-hardware biometric hsm_posture '{}'",
                self.hsm_posture
            )));
        }

        let payload_trimmed = self.attestation_payload.trim();
        if payload_trimmed.len() < 16 {
            return Err(PqIdentityError::InvalidRecoveryKey(
                "biometric hardware attestation payload missing".to_string(),
            ));
        }

        if self.verified_at_unix == 0 || self.verified_at_unix > now_unix {
            return Err(PqIdentityError::InvalidRecoveryKey(
                "biometric approval proof has invalid or future verified_at_unix timestamp"
                    .to_string(),
            ));
        }
        if now_unix - self.verified_at_unix > max_age_secs {
            return Err(PqIdentityError::InvalidRecoveryKey(
                "biometric approval proof expired".to_string(),
            ));
        }

        if let Some(enrolled) = enrolled_biometric {
            if !is_hardware_attested_posture(&enrolled.key_provenance) {
                return Err(PqIdentityError::CryptoVerificationFailed(format!(
                    "enrolled biometric key_provenance '{}' is not a verified hardware posture",
                    enrolled.key_provenance
                )));
            }
            let pk_raw =
                hex::decode(enrolled.biometric_pubkey_uncompressed_hex.trim()).map_err(|_| {
                    PqIdentityError::CryptoVerificationFailed(
                        "invalid hex in enrolled biometric_pubkey_uncompressed_hex".to_string(),
                    )
                })?;
            let pk_uncompressed = crate::ed25519_mesh::p256_normalize_uncompressed_pubkey(&pk_raw)
                .ok_or_else(|| {
                    PqIdentityError::CryptoVerificationFailed(
                        "enrolled biometric_pubkey_uncompressed_hex is not a valid NIST P-256 point"
                            .to_string(),
                    )
                })?;
            let sig_bytes = hex::decode(payload_trimmed)
                .or_else(|_| crate::ed25519_mesh::base64_decode_flexible(payload_trimmed))
                .map_err(|_| {
                    PqIdentityError::CryptoVerificationFailed(
                        "biometric attestation_payload is not valid hex or Base64 P-256 signature"
                            .to_string(),
                    )
                })?;
            let canonical_tx = self.signing_transcript();
            let compact_colon_tx = format!(
                "{}:{}:{}",
                got_nonce,
                got_intent.to_ascii_lowercase(),
                self.verified_at_unix
            );
            let compact_pipe_tx = format!(
                "{}|{}|{}",
                got_nonce,
                got_intent.to_ascii_lowercase(),
                self.verified_at_unix
            );
            let sig_valid = crate::ed25519_mesh::p256_verify_sha256(
                &pk_uncompressed,
                canonical_tx.as_bytes(),
                &sig_bytes,
            ) || crate::ed25519_mesh::p256_verify_sha256(
                &pk_uncompressed,
                compact_colon_tx.as_bytes(),
                &sig_bytes,
            ) || crate::ed25519_mesh::p256_verify_sha256(
                &pk_uncompressed,
                compact_pipe_tx.as_bytes(),
                &sig_bytes,
            );
            if !sig_valid {
                return Err(PqIdentityError::CryptoVerificationFailed(
                    "biometric approval P-256 ECDSA-SHA256 signature verification failed against enrolled hardware key"
                        .to_string(),
                ));
            }
        }

        Ok(())
    }
}

/// Decoded single M-of-N Shamir share metadata (secret bytes held in [`Zeroizing`]).
#[derive(Debug, Clone)]
pub struct DecodedShamirShare {
    /// Format version (`1`).
    pub version: u8,
    /// Minimum shares required to reconstruct `R_pq` (`2..=n`).
    pub threshold_m: u8,
    /// Total shares generated (`m..=7`).
    pub total_n: u8,
    /// 1-based x-coordinate (`1..=total_n`).
    pub share_index: u8,
    /// First 4 bytes of `SHA-256(R_pq)` recovery fingerprint for cross-share consistency.
    pub root_fp_prefix: [u8; 4],
    /// 32-byte GF(256) y-evaluations of the secret polynomial.
    pub share_y: Zeroizing<[u8; 32]>,
}

/// Output of splitting a 256-bit `R_pq` root into M-of-N `swpqs1...` Bech32m shares.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShamirRecoveryKit {
    /// Minimum threshold `M`.
    pub threshold_m: u8,
    /// Total share count `N`.
    pub total_n: u8,
    /// Non-secret recovery fingerprint matching the parent `PqDeviceIdentityPublic`.
    pub recovery_fingerprint_hex: String,
    /// Individual Bech32m `swpqs1...` shares (fit in single QR v5-H or NTAG 424 NFC card).
    pub shares_bech32m: Vec<String>,
}

#[inline]
fn gf256_mul(mut a: u8, mut b: u8) -> u8 {
    // AES / Rijndael GF(2^8) irreducible polynomial x^8 + x^4 + x^3 + x + 1 (0x11B).
    let mut acc = 0u8;
    for _ in 0..8 {
        if (b & 1) != 0 {
            acc ^= a;
        }
        let hi = (a & 0x80) != 0;
        a <<= 1;
        if hi {
            a ^= 0x1b;
        }
        b >>= 1;
    }
    acc
}

fn gf256_inv(a: u8) -> u8 {
    debug_assert!(a != 0, "cannot invert 0 in GF(256)");
    // Fermat's Little Theorem in GF(2^8): a^254 = a^-1.
    let mut result = 1u8;
    let mut base = a;
    let mut exp = 254u8;
    while exp > 0 {
        if (exp & 1) != 0 {
            result = gf256_mul(result, base);
        }
        base = gf256_mul(base, base);
        exp >>= 1;
    }
    result
}

/// Split a 256-bit `R_pq` root into `total_n` (`2..=7`) pure-Rust GF(256) Shamir shares
/// with reconstruction threshold `threshold_m` (`2..=total_n`), encoded as BIP-350
/// Bech32m `swpqs1...` strings (`40 B` payload -> ~74 chars, fits in a single QR v5-H).
pub fn split_swpq_shamir_shares(
    root: &[u8; 32],
    threshold_m: u8,
    total_n: u8,
) -> Result<ShamirRecoveryKit, PqIdentityError> {
    if !(2..=7).contains(&total_n) || threshold_m < 2 || threshold_m > total_n {
        return Err(PqIdentityError::InvalidRecoveryKey(format!(
            "invalid Shamir M-of-N parameters: {threshold_m}-of-{total_n} (expected 2 <= M <= N <= 7)"
        )));
    }
    if crate::vault::is_forbidden_weak_or_example_key(root) {
        return Err(PqIdentityError::WeakOrInvalidRoot);
    }
    let identity = PqIdentityMaterial::from_root_bytes(Zeroizing::new(*root))?;
    let fp_bytes =
        hex::decode(&identity.public().recovery_fingerprint_hex).unwrap_or_else(|_| vec![0u8; 4]);
    let mut fp_prefix = [0u8; 4];
    fp_prefix.copy_from_slice(&fp_bytes[..4]);

    // Generate `threshold_m - 1` random 32-byte polynomial coefficients per byte lane.
    let mut coeffs: Vec<Zeroizing<[u8; 32]>> = Vec::with_capacity(threshold_m as usize);
    coeffs.push(Zeroizing::new(*root));
    for _ in 1..threshold_m {
        let mut c = Zeroizing::new([0u8; 32]);
        rand::rng().fill_bytes(&mut *c);
        coeffs.push(c);
    }

    let mut shares_bech32m = Vec::with_capacity(total_n as usize);
    for idx in 1..=total_n {
        let mut payload = Zeroizing::new([0u8; 40]);
        payload[0] = 1; // schema v1
        payload[1] = threshold_m;
        payload[2] = total_n;
        payload[3] = idx;
        payload[4..8].copy_from_slice(&fp_prefix);
        for lane in 0..32 {
            // Horner evaluation f(idx) = c_0 + c_1*x + ... + c_{m-1}*x^{m-1} in GF(256).
            let mut y = 0u8;
            for coeff in coeffs.iter().rev() {
                y = gf256_mul(y, idx) ^ coeff[lane];
            }
            payload[8 + lane] = y;
        }
        let words_5bit = convert_8bit_to_5bit(&*payload);
        let checksum = bech32m_create_checksum(SWPQS_SHAMIR_BECH32M_HRP, &words_5bit);
        let mut out =
            String::with_capacity(SWPQS_SHAMIR_BECH32M_HRP.len() + 1 + words_5bit.len() + 6);
        out.push_str(SWPQS_SHAMIR_BECH32M_HRP);
        out.push('1');
        for w in words_5bit.iter().chain(checksum.iter()) {
            out.push(BECH32_CHARSET[*w as usize] as char);
        }
        shares_bech32m.push(out);
    }

    Ok(ShamirRecoveryKit {
        threshold_m,
        total_n,
        recovery_fingerprint_hex: identity.public().recovery_fingerprint_hex.clone(),
        shares_bech32m,
    })
}

/// Decode and Bech32m-verify a single `swpqs1...` Shamir recovery share.
pub fn decode_swpq_shamir_share(encoded: &str) -> Result<DecodedShamirShare, PqIdentityError> {
    let trimmed = encoded.trim();
    if trimmed.is_empty() || trimmed.len() > 160 {
        return Err(PqIdentityError::InvalidRecoveryKey(
            "unexpected Shamir share length".to_string(),
        ));
    }
    let has_lower = trimmed.bytes().any(|b| b.is_ascii_lowercase());
    let has_upper = trimmed.bytes().any(|b| b.is_ascii_uppercase());
    if has_lower && has_upper {
        return Err(PqIdentityError::InvalidRecoveryKey(
            "mixed-case Bech32m Shamir share is invalid".to_string(),
        ));
    }
    let lower = trimmed.to_ascii_lowercase();
    let Some((hrp, data_part)) = lower.rsplit_once('1') else {
        return Err(PqIdentityError::InvalidRecoveryKey(
            "missing Bech32m '1' separator in Shamir share".to_string(),
        ));
    };
    if hrp != SWPQS_SHAMIR_BECH32M_HRP {
        return Err(PqIdentityError::InvalidRecoveryKey(format!(
            "expected HRP '{SWPQS_SHAMIR_BECH32M_HRP}', got '{hrp}'"
        )));
    }
    if data_part.len() < 7 {
        return Err(PqIdentityError::InvalidRecoveryKey(
            "Shamir share payload too short".to_string(),
        ));
    }
    let mut values = Vec::with_capacity(data_part.len());
    for b in data_part.bytes() {
        let Some(pos) = BECH32_CHARSET.iter().position(|&c| c == b) else {
            return Err(PqIdentityError::InvalidRecoveryKey(format!(
                "invalid Bech32m character '{}'",
                b as char
            )));
        };
        values.push(pos as u8);
    }
    if !bech32m_verify_checksum(hrp, &values) {
        return Err(PqIdentityError::InvalidRecoveryKey(
            "Shamir share Bech32m checksum failed".to_string(),
        ));
    }
    let raw = Zeroizing::new(convert_5bit_to_8bit(&values[..values.len() - 6])?);
    if raw.len() != 40 || raw[0] != 1 {
        return Err(PqIdentityError::InvalidRecoveryKey(format!(
            "invalid Shamir share payload size/version (len={})",
            raw.len()
        )));
    }
    let threshold_m = raw[1];
    let total_n = raw[2];
    let share_index = raw[3];
    if !(2..=7).contains(&total_n)
        || threshold_m < 2
        || threshold_m > total_n
        || share_index == 0
        || share_index > total_n
    {
        return Err(PqIdentityError::InvalidRecoveryKey(
            "invalid Shamir share header parameters".to_string(),
        ));
    }
    let mut root_fp_prefix = [0u8; 4];
    root_fp_prefix.copy_from_slice(&raw[4..8]);
    let mut share_y = Zeroizing::new([0u8; 32]);
    share_y.copy_from_slice(&raw[8..40]);
    Ok(DecodedShamirShare {
        version: raw[0],
        threshold_m,
        total_n,
        share_index,
        root_fp_prefix,
        share_y,
    })
}

/// Reconstruct a 256-bit `R_pq` root from at least `M` valid `swpqs1...` Shamir shares
/// using Lagrange interpolation at `x = 0` in `GF(256)` and verify fingerprint parity.
pub fn reconstruct_swpq_from_shamir_shares(
    encoded_shares: &[&str],
) -> Result<Zeroizing<[u8; 32]>, PqIdentityError> {
    if encoded_shares.len() < 2 {
        return Err(PqIdentityError::InvalidRecoveryKey(
            "at least 2 Shamir shares are required".to_string(),
        ));
    }
    let mut decoded = Vec::with_capacity(encoded_shares.len());
    let mut seen_indices = std::collections::BTreeSet::new();
    for s in encoded_shares {
        let sh = decode_swpq_shamir_share(s)?;
        if !seen_indices.insert(sh.share_index) {
            return Err(PqIdentityError::InvalidRecoveryKey(format!(
                "duplicate Shamir share index {}",
                sh.share_index
            )));
        }
        decoded.push(sh);
    }
    let m = decoded[0].threshold_m;
    let n = decoded[0].total_n;
    let fp = decoded[0].root_fp_prefix;
    for sh in &decoded[1..] {
        if sh.threshold_m != m || sh.total_n != n || sh.root_fp_prefix != fp {
            return Err(PqIdentityError::InvalidRecoveryKey(
                "Shamir shares belong to different recovery kits or mismatched thresholds"
                    .to_string(),
            ));
        }
    }
    if decoded.len() < m as usize {
        return Err(PqIdentityError::InvalidRecoveryKey(format!(
            "need at least {m} shares to reconstruct, got {}",
            decoded.len()
        )));
    }
    let subset = &decoded[..m as usize];
    let mut root = Zeroizing::new([0u8; 32]);
    for lane in 0..32 {
        let mut acc = 0u8;
        for (i, si) in subset.iter().enumerate() {
            let xi = si.share_index;
            let mut num = 1u8;
            let mut den = 1u8;
            for (j, sj) in subset.iter().enumerate() {
                if i == j {
                    continue;
                }
                let xj = sj.share_index;
                // Lagrange basis at x = 0 in GF(2^8): prod_{j != i} xj / (xj ^ xi).
                num = gf256_mul(num, xj);
                den = gf256_mul(den, xj ^ xi);
            }
            let lagrange = gf256_mul(num, gf256_inv(den));
            acc ^= gf256_mul(si.share_y[lane], lagrange);
        }
        root[lane] = acc;
    }
    // Fail-closed fingerprint check against the 4-byte prefix committed in every share!
    let identity = PqIdentityMaterial::from_root_bytes(Zeroizing::new(*root))?;
    let recovered_fp =
        hex::decode(&identity.public().recovery_fingerprint_hex).unwrap_or_else(|_| vec![0u8; 4]);
    if recovered_fp.len() < 4 || recovered_fp[..4] != fp {
        return Err(PqIdentityError::InvalidRecoveryKey(
            "reconstructed root fingerprint does not match Shamir share prefix".to_string(),
        ));
    }
    Ok(root)
}

fn bech32_polymod(values: &[u8]) -> u32 {
    const GEN: [u32; 5] = [
        0x3b6a_57b2,
        0x2650_8e6d,
        0x1ea1_19fa,
        0x3d42_33dd,
        0x2a14_62b3,
    ];
    let mut chk: u32 = 1;
    for &v in values {
        let top = chk >> 25;
        chk = ((chk & 0x01ff_ffff) << 5) ^ (v as u32);
        for (i, &g) in GEN.iter().enumerate() {
            if ((top >> i) & 1) != 0 {
                chk ^= g;
            }
        }
    }
    chk
}

fn bech32_hrp_expand(hrp: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(hrp.len() * 2 + 1);
    for b in hrp.bytes() {
        out.push(b >> 5);
    }
    out.push(0);
    for b in hrp.bytes() {
        out.push(b & 31);
    }
    out
}

fn bech32m_create_checksum(hrp: &str, data: &[u8]) -> [u8; 6] {
    let mut values = bech32_hrp_expand(hrp);
    values.extend_from_slice(data);
    values.extend_from_slice(&[0u8; 6]);
    let polymod = bech32_polymod(&values) ^ BECH32M_CONST;
    let mut out = [0u8; 6];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = ((polymod >> (5 * (5 - i))) & 31) as u8;
    }
    out
}

fn bech32m_verify_checksum(hrp: &str, data_with_checksum: &[u8]) -> bool {
    let mut values = bech32_hrp_expand(hrp);
    values.extend_from_slice(data_with_checksum);
    bech32_polymod(&values) == BECH32M_CONST
}

fn convert_8bit_to_5bit(data: &[u8]) -> Vec<u8> {
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    let mut out = Vec::with_capacity((data.len() * 8).div_ceil(5));
    for &b in data {
        acc = (acc << 8) | (b as u32);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(((acc >> bits) & 31) as u8);
        }
    }
    if bits > 0 {
        out.push(((acc << (5 - bits)) & 31) as u8);
    }
    out
}

fn convert_5bit_to_8bit(data: &[u8]) -> Result<Vec<u8>, PqIdentityError> {
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    let mut out = Vec::with_capacity((data.len() * 5) / 8);
    for &v in data {
        if v >= 32 {
            return Err(PqIdentityError::InvalidRecoveryKey(
                "5-bit Bech32m value out of range".to_string(),
            ));
        }
        acc = (acc << 5) | (v as u32);
        bits += 5;
        while bits >= 8 {
            bits -= 8;
            out.push(((acc >> bits) & 0xFF) as u8);
        }
    }
    if bits >= 5 || ((acc << (8 - bits)) & 0xFF) != 0 {
        return Err(PqIdentityError::InvalidRecoveryKey(
            "invalid non-zero Bech32m trailing padding bits".to_string(),
        ));
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// RFC 5869 HKDF-SHA256 Helpers (Pure-Rust using existing `sha2`)
// ---------------------------------------------------------------------------

fn hmac_sha256(key: &[u8], data: &[u8]) -> Zeroizing<[u8; 32]> {
    let mut k_block = Zeroizing::new([0u8; 64]);
    if key.len() > 64 {
        let digest = Sha256::digest(key);
        k_block[..32].copy_from_slice(&digest);
    } else {
        k_block[..key.len()].copy_from_slice(key);
    }
    let mut ipad = Zeroizing::new([0x36u8; 64]);
    let mut opad = Zeroizing::new([0x5cu8; 64]);
    for i in 0..64 {
        ipad[i] ^= k_block[i];
        opad[i] ^= k_block[i];
    }

    let mut inner = Sha256::new();
    inner.update(*ipad);
    inner.update(data);
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(*opad);
    outer.update(inner_hash);
    let outer_hash = outer.finalize();

    let mut out = Zeroizing::new([0u8; 32]);
    out.copy_from_slice(&outer_hash);
    out
}

fn hkdf_sha256_extract(salt: &[u8], ikm: &[u8]) -> Zeroizing<[u8; 32]> {
    hmac_sha256(salt, ikm)
}

fn hkdf_expand_32(prk: &[u8; 32], info: &[u8]) -> Zeroizing<[u8; 32]> {
    let mut buf = Vec::with_capacity(info.len() + 1);
    buf.extend_from_slice(info);
    buf.push(0x01);
    hmac_sha256(prk, &buf)
}

fn hkdf_expand_64(prk: &[u8; 32], info: &[u8]) -> Zeroizing<[u8; 64]> {
    let t1 = hkdf_expand_32(prk, info);
    let mut buf2 = Vec::with_capacity(32 + info.len() + 1);
    buf2.extend_from_slice(&*t1);
    buf2.extend_from_slice(info);
    buf2.push(0x02);
    let t2 = hmac_sha256(prk, &buf2);

    let mut out = Zeroizing::new([0u8; 64]);
    out[..32].copy_from_slice(&*t1);
    out[32..64].copy_from_slice(&*t2);
    out
}

fn identity_root_path(vault: &EncryptedVault) -> PathBuf {
    vault.root_dir().join("identity").join(PQ_ROOT_FILENAME)
}

#[cfg(test)]
pub(crate) fn test_make_legacy_swmv_v1_envelope(
    legacy_root: [u8; 32],
    plaintext: &[u8],
    aad_label: &str,
) -> PqPortableBackupEnvelope {
    let legacy_id =
        PqIdentityMaterial::from_root_bytes_unchecked_for_v1_recovery(Zeroizing::new(legacy_root))
            .expect("legacy v1 root");
    let ek_bytes = hex::decode(&legacy_id.public().kem_public_key_hex).expect("kem ek");
    let (kem_ct, shared_secret) = encapsulate_ml_kem_768(&ek_bytes).expect("kem encap");
    let prk = hkdf_sha256_extract(HKDF_SALT_V2, &*shared_secret);
    let aead_key = hkdf_expand_32(&prk, INFO_SWMV_V1_BACKUP_AEAD);
    let nonce_bytes = [0x61u8; 12];
    let recipient_kem_sha256 = hex::encode(Sha256::digest(&ek_bytes));
    let kem_ct_sha256 = hex::encode(Sha256::digest(&kem_ct));
    let aad = format!("SWMV1:{aad_label}:{recipient_kem_sha256}:{kem_ct_sha256}");
    let ciphertext = Aes256Gcm::new((&*aead_key).into())
        .encrypt(
            Nonce::from_slice(&nonce_bytes),
            Payload {
                msg: plaintext,
                aad: aad.as_bytes(),
            },
        )
        .expect("encrypt v1 swmv");
    PqPortableBackupEnvelope {
        magic: SWMV_V2_MAGIC.to_string(),
        version: SWMV_V1_VERSION,
        kem_algorithm: "ML-KEM-768".to_string(),
        sig_algorithm: "ML-DSA-65".to_string(),
        aead_algorithm: "AES-256-GCM".to_string(),
        aad_label: aad_label.to_string(),
        recipient_kem_sha256,
        kem_ciphertext_hex: hex::encode(&kem_ct),
        nonce_hex: hex::encode(nonce_bytes),
        ciphertext_hex: hex::encode(&ciphertext),
        signer_verifying_key_hex: None,
        signature_hex: None,
        cloud_bytes_sent: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    struct PqTempDir(PathBuf);
    impl PqTempDir {
        fn new(label: &str) -> Self {
            let mut rnd = [0u8; 8];
            rand::rng().fill_bytes(&mut rnd);
            let p = std::env::temp_dir().join(format!(
                "selfware_pq_test_{label}_{}_{}",
                std::process::id(),
                hex::encode(rnd)
            ));
            fs::create_dir_all(&p).expect("mkdir");
            Self(p)
        }
    }
    impl Drop for PqTempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn fips203_ml_kem_768_and_fips204_ml_dsa_65_deterministic_recovery_and_swpq1_checksum() {
        let id_a = PqIdentityMaterial::generate_random().expect("generate A");
        let id_b = PqIdentityMaterial::generate_random().expect("generate B");

        // Exact NIST FIPS 203 & FIPS 204 public key byte sizes & device uniqueness.
        assert_eq!(id_a.public().kem_public_key_bytes, ML_KEM_768_EK_BYTES);
        assert_eq!(id_a.public().dsa_public_key_bytes, ML_DSA_65_VK_BYTES);
        assert_eq!(id_a.public().cloud_bytes_sent, 0);
        assert_ne!(
            id_a.public().kem_public_key_sha256,
            id_b.public().kem_public_key_sha256
        );
        assert_ne!(
            id_a.public().dsa_public_key_sha256,
            id_b.public().dsa_public_key_sha256
        );

        // Export swpq1... Bech32m key and verify 100% deterministic regeneration on a new device.
        let swpq = id_a.export_swpq_recovery_key();
        assert!(swpq.starts_with("swpq1"));
        assert!(swpq.len() >= 60);

        let check = verify_swpq_recovery_key(&swpq).expect("verify swpq1");
        assert!(check.valid);
        assert_eq!(
            check.recovery_fingerprint_hex,
            id_a.public().recovery_fingerprint_hex
        );
        assert_eq!(
            check.kem_public_key_sha256,
            id_a.public().kem_public_key_sha256
        );
        assert_eq!(
            check.dsa_public_key_sha256,
            id_a.public().dsa_public_key_sha256
        );

        let recovered =
            PqIdentityMaterial::from_swpq_recovery_key(&swpq).expect("deterministic recovery");
        assert_eq!(recovered.public(), id_a.public());

        // Single-character typo in swpq1... MUST fail Bech32m checksum!
        let mut typo = swpq.as_str().to_string();
        let last = typo.pop().unwrap();
        typo.push(if last == 'q' { 'p' } else { 'q' });
        assert!(decode_swpq_recovery_key(&typo).is_err());

        // ML-DSA-65 sign & verify + negative tamper rejection.
        let challenge = b"selfware-device-attestation-nonce-2026";
        let proof = id_a
            .sign_challenge(challenge, "selfware-auth-v2")
            .expect("ML-DSA-65 sign");
        assert_eq!(proof.signature_bytes, ML_DSA_65_SIG_BYTES);
        let vk_bytes = hex::decode(&proof.verifying_key_hex).unwrap();
        let mut sig_bytes = hex::decode(&proof.signature_hex).unwrap();

        assert!(verify_pq_signature(&vk_bytes, challenge, "selfware-auth-v2", &sig_bytes).unwrap());
        assert!(!verify_pq_signature(
            &vk_bytes,
            b"tampered-message",
            "selfware-auth-v2",
            &sig_bytes
        )
        .unwrap());
        assert!(!verify_pq_signature(&vk_bytes, challenge, "wrong-context", &sig_bytes).unwrap());
        sig_bytes[100] ^= 0x01;
        assert!(
            !verify_pq_signature(&vk_bytes, challenge, "selfware-auth-v2", &sig_bytes).unwrap()
        );
    }

    #[test]
    fn portable_swmv_v2_backup_roundtrip_tamper_rejection_and_vault_shred() {
        let dir1 = PqTempDir::new("device1");
        let dir2 = PqTempDir::new("device2");
        let v1 =
            EncryptedVault::open_with_zeroizing_key(&dir1.0, EncryptedVault::generate_device_key())
                .expect("open v1");
        let v2 =
            EncryptedVault::open_with_zeroizing_key(&dir2.0, EncryptedVault::generate_device_key())
                .expect("open v2");

        // Provision on Device 1, reload across restart -> identical identity!
        let (dev1, created1) = PqIdentityMaterial::load_or_create_in_vault(&v1).expect("create");
        assert!(created1);
        let (dev1_reloaded, created2) =
            PqIdentityMaterial::load_or_create_in_vault(&v1).expect("reload");
        assert!(!created2);
        assert_eq!(dev1.public(), dev1_reloaded.public());

        // Seal portable SWMV v2 backup with ML-KEM-768 + AES-256-GCM + ML-DSA-65.
        let ek = hex::decode(&dev1.public().kem_public_key_hex).unwrap();
        let secret_payload = br#"{"vault":"private-migraine-timeline","records":42}"#;
        let envelope =
            seal_portable_backup(&ek, Some(&dev1), secret_payload, "vault-export").expect("seal");
        assert_eq!(envelope.magic, "SWMV");
        assert_eq!(envelope.version, 2);
        assert_eq!(envelope.cloud_bytes_sent, 0);
        assert_eq!(
            hex::decode(&envelope.kem_ciphertext_hex).unwrap().len(),
            ML_KEM_768_CT_BYTES
        );
        assert_eq!(
            hex::decode(envelope.signature_hex.as_ref().unwrap())
                .unwrap()
                .len(),
            ML_DSA_65_SIG_BYTES
        );

        // Recover on Device 2 using ONLY the offline swpq1... key (0 B cloud!) and decrypt backup!
        let swpq = dev1.export_swpq_recovery_key();
        let dev2 = PqIdentityMaterial::recover_into_vault(&v2, &swpq).expect("recover on dev2");
        assert_eq!(dev2.public(), dev1.public());
        let opened = open_portable_backup(&dev2, &envelope).expect("open portable backup");
        assert_eq!(opened.as_slice(), secret_payload);

        // Tampering ciphertext MUST fail ML-DSA-65 signature check before decapsulation!
        let mut tampered = envelope.clone();
        let mut ct = hex::decode(&tampered.ciphertext_hex).unwrap();
        ct[0] ^= 0x80;
        tampered.ciphertext_hex = hex::encode(ct);
        assert!(open_portable_backup(&dev2, &tampered).is_err());

        // Wrong identity cannot open the backup.
        let stranger = PqIdentityMaterial::generate_random().unwrap();
        assert!(open_portable_backup(&stranger, &envelope).is_err());

        // Health F4.5 provider roundtrip with swpq1... key (SWPQ2 envelope).
        let provider = Fips203Fips204PqRecoveryProvider;
        let sealed_health = provider
            .seal_snapshot(&swpq, b"clinical-timeline-bytes")
            .expect("seal SWPQ2");
        assert!(sealed_health.starts_with("SWPQ2:"));
        let opened_health = provider
            .open_snapshot(&swpq, &sealed_health)
            .expect("open SWPQ2");
        assert_eq!(opened_health.as_slice(), b"clinical-timeline-bytes");

        // 1-tap Shred removes sealed identity root; regenerating yields a brand-new identity!
        let shred = shred_pq_identity_in_vault(&v1).expect("shred");
        assert!(shred.ok);
        assert_eq!(shred.identity_files_shredded, 1);
        assert!(shred.ram_zeroized);
        assert_eq!(shred.cloud_bytes_sent, 0);

        let (fresh, created_fresh) =
            PqIdentityMaterial::load_or_create_in_vault(&v1).expect("fresh identity");
        assert!(created_fresh);
        assert_ne!(
            fresh.public().kem_public_key_sha256,
            dev1.public().kem_public_key_sha256
        );
    }

    #[test]
    fn biometric_approval_proof_enforces_nonce_timestamp_posture_and_enrolled_p256_signature() {
        let now_unix = 1_795_000_000u64;
        let nonce = "swbio_nonce_0123456789abcdef";
        let intent_sha = "b".repeat(64);
        let bio_sk = [0x47u8; 32];
        let bio_pk =
            crate::ed25519_mesh::p256_public_key_uncompressed(&bio_sk).expect("bio p256 pk");
        let root_pk =
            crate::ed25519_mesh::p256_public_key_uncompressed(&[0x31u8; 32]).expect("root pk");

        let enrolled = EnrolledHardwareBiometricRecord {
            device_id: "iphone-16-pro".to_string(),
            platform: "ios".to_string(),
            algorithm: crate::ed25519_mesh::BIOMETRIC_ALG_P256_ECDSA_SHA256.to_string(),
            key_provenance: "secure_enclave".to_string(),
            biometric_pubkey_uncompressed_hex: hex::encode(bio_pk),
            attestation_root_pubkey_uncompressed_hex: hex::encode(root_pk),
            enrolled_at_ms: now_unix * 1000,
            attestation_format: "apple_app_attest_cbor_v1".to_string(),
            app_attest_cred_p256_pubkey_hex: None,
            app_attest_rp_id_hash_hex: None,
            last_app_attest_sign_count: Some(0),
        };

        let tx = build_biometric_intent_approval_transcript(
            nonce,
            &intent_sha,
            "secure_enclave",
            now_unix,
        );
        let sig_raw = crate::ed25519_mesh::p256_sign_sha256_rfc6979(&bio_sk, tx.as_bytes())
            .expect("sign intent");
        let sig_der = crate::ed25519_mesh::p256_encode_der_signature(&sig_raw);

        let valid_proof = BiometricApprovalProof {
            challenge_nonce: nonce.to_string(),
            intent_sha256: intent_sha.clone(),
            hsm_posture: "secure_enclave".to_string(),
            attestation_payload: hex::encode(&sig_der),
            verified_at_unix: now_unix,
        };

        // Verified hardware postures accepted; software/mock/empty postures rejected.
        for ok_posture in ALLOWED_BIOMETRIC_HSM_POSTURES {
            assert!(is_hardware_attested_posture(ok_posture));
        }
        for bad_posture in [
            "",
            "   ",
            "software",
            "software_keystore",
            "mock",
            "none",
            "tee",
        ] {
            assert!(!is_hardware_attested_posture(bad_posture));
            let mut bad = valid_proof.clone();
            bad.hsm_posture = bad_posture.to_string();
            assert!(bad
                .validate_for_intent(nonce, &intent_sha, now_unix, 60)
                .is_err());
        }

        // Empty, whitespace, or mismatched expected_nonce MUST fail closed!
        assert!(valid_proof
            .validate_for_intent("", &intent_sha, now_unix, 60)
            .is_err());
        assert!(valid_proof
            .validate_for_intent("   ", &intent_sha, now_unix, 60)
            .is_err());
        assert!(valid_proof
            .validate_for_intent("swbio_other_0123456789abcdef", &intent_sha, now_unix, 60)
            .is_err());

        // Future `verified_at_unix` (both +1s and far-future +86400s) MUST fail closed!
        for future_delta in [1u64, 10, 86_400, 1_000_000_000] {
            let mut future_proof = valid_proof.clone();
            future_proof.verified_at_unix = now_unix + future_delta;
            assert!(future_proof
                .validate_for_intent(nonce, &intent_sha, now_unix, 60)
                .is_err());
        }

        // Enrolled P-256 signature verification succeeds for valid DER signature and rejects dummy/wrong-key signatures.
        assert!(valid_proof
            .validate_for_intent_with_enrolled_key(
                nonce,
                &intent_sha,
                now_unix,
                60,
                Some(&enrolled),
            )
            .is_ok());

        let mut dummy_sig_proof = valid_proof.clone();
        dummy_sig_proof.attestation_payload = "se_sig_0123456789abcdef".to_string();
        assert!(dummy_sig_proof
            .validate_for_intent_with_enrolled_key(
                nonce,
                &intent_sha,
                now_unix,
                60,
                Some(&enrolled),
            )
            .is_err());

        let attacker_sk = [0x91u8; 32];
        let attacker_sig = crate::ed25519_mesh::p256_encode_der_signature(
            &crate::ed25519_mesh::p256_sign_sha256_rfc6979(&attacker_sk, tx.as_bytes()).unwrap(),
        );
        let mut wrong_key_proof = valid_proof;
        wrong_key_proof.attestation_payload = hex::encode(attacker_sig);
        assert!(wrong_key_proof
            .validate_for_intent_with_enrolled_key(
                nonce,
                &intent_sha,
                now_unix,
                60,
                Some(&enrolled),
            )
            .is_err());
    }

    #[test]
    fn open_portable_backup_pins_mldsa65_signer_and_enforces_aad_label() {
        let recipient = PqIdentityMaterial::generate_random().expect("recipient");
        let attacker = PqIdentityMaterial::generate_random().expect("attacker");
        let recipient_ek = hex::decode(&recipient.public().kem_public_key_hex).unwrap();

        // Attacker encapsulates to recipient's public ML-KEM-768 key, but signs with attacker's ML-DSA-65 key!
        let cross_signed = seal_portable_backup(
            &recipient_ek,
            Some(&attacker),
            b"poisoned-backup-payload",
            "vault-export",
        )
        .expect("seal cross-signed");
        assert!(
            open_portable_backup(&recipient, &cross_signed).is_err(),
            "unpinned stranger ML-DSA-65 signer MUST be rejected by open_portable_backup"
        );
        assert!(
            open_portable_backup_with_aad(&recipient, &cross_signed, "vault-export").is_err(),
            "unpinned stranger ML-DSA-65 signer MUST be rejected by open_portable_backup_with_aad"
        );
        // Explicit expected-signer helper succeeds ONLY when pinned to attacker's exact ML-DSA-65 key + AAD.
        assert!(open_portable_backup_with_expected_signer(
            &recipient,
            &cross_signed,
            &recipient.public().dsa_public_key_hex,
            Some("vault-export"),
        )
        .is_err());
        let cross_pt = open_portable_backup_with_expected_signer(
            &recipient,
            &cross_signed,
            &attacker.public().dsa_public_key_hex,
            Some("vault-export"),
        )
        .expect("explicit expected signer");
        assert_eq!(&*cross_pt, b"poisoned-backup-payload");

        // Self-signed envelope verifies with matching AAD, rejects wrong AAD, empty AAD, or non-ML-DSA-65 sig_algorithm.
        let legit = seal_portable_backup(
            &recipient_ek,
            Some(&recipient),
            b"sovereign-payload",
            "swbk1-vault-backup-v1",
        )
        .expect("seal legit");
        assert_eq!(
            &*open_portable_backup_with_aad(&recipient, &legit, "swbk1-vault-backup-v1").unwrap(),
            b"sovereign-payload"
        );
        assert!(open_portable_backup_with_aad(&recipient, &legit, "wrong-aad-domain").is_err());

        let mut bad_alg = legit.clone();
        bad_alg.sig_algorithm = "Ed25519".to_string();
        assert!(open_portable_backup(&recipient, &bad_alg).is_err());

        let mut empty_aad = legit;
        empty_aad.aad_label = String::new();
        assert!(open_portable_backup(&recipient, &empty_aad).is_err());
    }

    #[test]
    fn concurrent_pq_identity_flock_prevents_creation_race_and_rejects_symlink_lock() {
        use std::sync::Barrier;

        let dir = std::env::temp_dir().join(format!(
            "sw_pq_flock_race_{}_{}",
            std::process::id(),
            rand::rng().next_u64()
        ));
        fs::create_dir_all(&dir).expect("create temp vault dir");
        let key = [0x6Bu8; 32];
        let _init_vault = EncryptedVault::open(&dir, key).expect("init vault");

        let barrier = Arc::new(Barrier::new(8));
        let mut handles = Vec::new();
        for _ in 0..8 {
            let b = Arc::clone(&barrier);
            let d = dir.clone();
            handles.push(std::thread::spawn(move || {
                let v = EncryptedVault::open(&d, key).expect("open sibling vault");
                b.wait();
                let (mat, created) =
                    PqIdentityMaterial::load_or_create_in_vault(&v).expect("load_or_create");
                (mat.public().recovery_fingerprint_hex.clone(), created)
            }));
        }

        let mut results = Vec::new();
        for h in handles {
            results.push(h.join().expect("join thread"));
        }

        let created_count = results.iter().filter(|(_, created)| *created).count();
        assert_eq!(
            created_count, 1,
            "advisory .pq_identity.lock flock must allow exactly 1 creator across 8 racing threads"
        );
        let first_fp = &results[0].0;
        for (fp, _) in &results {
            assert_eq!(
                fp, first_fp,
                "all concurrent handles must observe identical PQ identity fingerprint"
            );
        }
        assert!(dir.join(PQ_IDENTITY_LOCK_FILENAME).is_file());

        let v_main = EncryptedVault::open(&dir, key).expect("reopen vault");
        let shred = shred_pq_identity_in_vault(&v_main).expect("shred pq identity");
        assert!(shred.ok);
        assert_eq!(shred.identity_files_shredded, 1);

        #[cfg(unix)]
        {
            let lock_path = dir.join(PQ_IDENTITY_LOCK_FILENAME);
            fs::remove_file(&lock_path).expect("remove regular lockfile");
            let target = dir.join("decoy_target");
            fs::write(&target, b"decoy").unwrap();
            std::os::unix::fs::symlink(&target, &lock_path).expect("create symlink lockfile");
            assert!(
                PqIdentityMaterial::load_or_create_in_vault(&v_main).is_err(),
                "symlinked .pq_identity.lock must fail closed"
            );
        }

        let _ = fs::remove_dir_all(&dir);
    }
}
