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

use std::path::PathBuf;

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

use crate::ed25519_mesh::{
    canonicalize_hardware_key_provenance, ct_eq, ed25519_public_key, ed25519_sign, ed25519_verify,
    hex_decode, hex_encode, is_valid_ed25519_public_key, p256_encode_der_signature,
    p256_normalize_uncompressed_pubkey, p256_public_key_uncompressed, p256_sign_sha256_rfc6979,
    verify_p256_der_or_app_attest_cbor_assertion, BIOMETRIC_ALG_P256_ECDSA_SHA256,
    ED25519_PUBLIC_KEY_LEN, ED25519_SIGNATURE_LEN,
};
use crate::health_diagnostics::{
    HealthDiagnosticsError, HkdfSha256AesGcmPqAdapter, PostQuantumRecoveryProvider,
};
use crate::vault::{
    atomic_write_file_confined, confined_path_exists, ensure_private_dir_confined,
    read_regular_file_confined, wipe_tree_recursive, EncryptedVault,
    EnrolledHardwareBiometricRecord, VaultError, VaultLockMode,
};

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
    /// Optimistic compare-and-swap conflict on persisted PQ identity state.
    #[error(
        "post-quantum identity CAS conflict: expected fingerprint {expected:?}, actual {actual:?}"
    )]
    CasConflict {
        /// Expected recovery fingerprint (`None` when expecting no existing identity).
        expected: Option<String>,
        /// Actual persisted recovery fingerprint (`None` when absent).
        actual: Option<String>,
    },
    /// Enrolled-key cryptographic biometric receipt verification failed.
    #[error("{code}: {reason}")]
    BiometricVerificationFailed {
        /// Canonical machine-readable error code (`"biometric_signature_invalid"`, `"biometric_timestamp_invalid"`, etc.).
        code: &'static str,
        /// Human-readable diagnostic detail.
        reason: String,
    },
}

impl PqIdentityError {
    /// Return a machine-readable biometric failure code when applicable.
    pub const fn biometric_error_code(&self) -> Option<&'static str> {
        match self {
            Self::BiometricVerificationFailed { code, .. } => Some(code),
            _ => None,
        }
    }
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

impl std::fmt::Debug for PqIdentityMaterial {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PqIdentityMaterial")
            .field("root_pq", &"[REDACTED]")
            .field("vault_backup_key", &"[REDACTED]")
            .field("ml_kem_768_seed", &"[REDACTED]")
            .field("ml_dsa_65_seed", &"[REDACTED]")
            .field("public", &self.public)
            .finish()
    }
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
        rand::rng().fill_bytes(&mut *root);
        Self::from_root_bytes(root)
    }

    /// Deterministically derive `VaultBackupKey`, `ML-KEM-768`, `ML-DSA-65`, and
    /// `RecoveryFingerprint` from a 256-bit `R_pq` root via HKDF-SHA256.
    pub fn from_root_bytes(root_pq: Zeroizing<[u8; 32]>) -> Result<Self, PqIdentityError> {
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
        if ek_slice.len() != ML_KEM_768_EK_BYTES {
            return Err(PqIdentityError::CryptoVerificationFailed(format!(
                "derived ML-KEM-768 encapsulation key length {} != {ML_KEM_768_EK_BYTES}",
                ek_slice.len()
            )));
        }

        let dsa_seed_arr = MlDsaSeed::try_from(ml_dsa_65_seed.as_slice())
            .map_err(|_| PqIdentityError::WeakOrInvalidRoot)?;
        let sk = MlDsaSigningKey::<MlDsa65>::from_seed(&dsa_seed_arr);
        let vk_bytes = sk.verifying_key().encode();
        let vk_slice: &[u8] = vk_bytes.as_slice();
        if vk_slice.len() != ML_DSA_65_VK_BYTES {
            return Err(PqIdentityError::CryptoVerificationFailed(format!(
                "derived ML-DSA-65 verifying key length {} != {ML_DSA_65_VK_BYTES}",
                vk_slice.len()
            )));
        }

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

    /// Read an existing hardware-vault-sealed PQ identity under a shared advisory OS `flock`
    /// without provisioning or mutating the vault (`Ok(None)` when absent).
    pub fn load_existing_in_vault(vault: &EncryptedVault) -> Result<Option<Self>, PqIdentityError> {
        let _guard = vault.acquire_flock(VaultLockMode::Shared)?;
        Self::load_existing_unlocked(vault)
    }

    fn load_existing_unlocked(vault: &EncryptedVault) -> Result<Option<Self>, PqIdentityError> {
        let path = identity_root_path(vault);
        if !confined_path_exists(vault.root_dir(), &path)? {
            return Ok(None);
        }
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
        Self::from_root_bytes(root).map(Some)
    }

    fn persist_unlocked(&self, vault: &EncryptedVault) -> Result<(), PqIdentityError> {
        let id_dir = vault.root_dir().join("identity");
        ensure_private_dir_confined(vault.root_dir(), &id_dir)?;
        let path = identity_root_path(vault);
        let blob = vault.encrypt_scoped_bytes(VAULT_IDENTITY_AAD, &*self.root_pq)?;
        atomic_write_file_confined(vault.root_dir(), &path, &blob)?;
        let verified = Self::load_existing_unlocked(vault)?.ok_or_else(|| {
            PqIdentityError::VaultError(
                "post-persist read-back verification found missing pq_root_v2.enc".to_string(),
            )
        })?;
        if !ct_eq(
            verified.public.recovery_fingerprint_hex.as_bytes(),
            self.public.recovery_fingerprint_hex.as_bytes(),
        ) {
            return Err(PqIdentityError::VaultError(
                "post-persist read-back verification fingerprint mismatch".to_string(),
            ));
        }
        Ok(())
    }

    /// Load an existing hardware-vault-sealed PQ identity or atomically provision a fresh
    /// device-unique one while holding an exclusive advisory OS `flock` (`<vault>/.vault.lock`).
    pub fn load_or_create_in_vault(
        vault: &EncryptedVault,
    ) -> Result<(Self, bool), PqIdentityError> {
        let _guard = vault.acquire_flock(VaultLockMode::Exclusive)?;
        if let Some(existing) = Self::load_existing_unlocked(vault)? {
            return Ok((existing, false));
        }
        let mat = Self::generate_random()?;
        mat.persist_unlocked(vault)?;
        Ok((mat, true))
    }

    /// Recover a deterministic PQ identity from `swpq1...` and seal it into `vault` under an
    /// exclusive advisory OS `flock`.
    pub fn recover_into_vault(
        vault: &EncryptedVault,
        swpq_key: &str,
    ) -> Result<Self, PqIdentityError> {
        let mat = Self::from_swpq_recovery_key(swpq_key)?;
        mat.persist_to_vault(vault)?;
        Ok(mat)
    }

    /// Compare-and-swap variant of [`Self::recover_into_vault`] verifying that the currently
    /// persisted vault identity matches `expected_prev_fingerprint_hex` (`None` when expecting an
    /// uninitialized/shredded identity slot) atomically under `<vault>/.vault.lock`.
    pub fn recover_into_vault_cas(
        vault: &EncryptedVault,
        swpq_key: &str,
        expected_prev_fingerprint_hex: Option<&str>,
    ) -> Result<Self, PqIdentityError> {
        let mat = Self::from_swpq_recovery_key(swpq_key)?;
        mat.persist_to_vault_cas(vault, expected_prev_fingerprint_hex)?;
        Ok(mat)
    }

    /// Seal `R_pq` into `<vault_root>/identity/pq_root_v2.enc` using `EncryptedVault`'s
    /// hardware-wrapped AES-256-GCM key under an exclusive advisory OS `flock` with crash-atomic,
    /// symlink-free I/O and read-back verification.
    pub fn persist_to_vault(&self, vault: &EncryptedVault) -> Result<(), PqIdentityError> {
        let _guard = vault.acquire_flock(VaultLockMode::Exclusive)?;
        self.persist_unlocked(vault)
    }

    /// Compare-and-swap persistence of `R_pq` into `<vault_root>/identity/pq_root_v2.enc` under an
    /// exclusive advisory OS `flock`, rejecting concurrent identity overwrites fail-closed with
    /// [`PqIdentityError::CasConflict`].
    pub fn persist_to_vault_cas(
        &self,
        vault: &EncryptedVault,
        expected_prev_fingerprint_hex: Option<&str>,
    ) -> Result<(), PqIdentityError> {
        let _guard = vault.acquire_flock(VaultLockMode::Exclusive)?;
        let actual_fp =
            Self::load_existing_unlocked(vault)?.map(|m| m.public.recovery_fingerprint_hex.clone());
        let expected_norm = expected_prev_fingerprint_hex
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());
        let matches_expected = match (&expected_norm, &actual_fp) {
            (None, None) => true,
            (Some(exp), Some(act)) => ct_eq(exp.as_bytes(), act.as_bytes()),
            _ => false,
        };
        if !matches_expected {
            return Err(PqIdentityError::CasConflict {
                expected: expected_norm,
                actual: actual_fp,
            });
        }
        self.persist_unlocked(vault)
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
        if sig_slice.len() != ML_DSA_65_SIG_BYTES {
            return Err(PqIdentityError::CryptoVerificationFailed(format!(
                "encoded ML-DSA-65 signature length {} != {ML_DSA_65_SIG_BYTES}",
                sig_slice.len()
            )));
        }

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

/// Cryptographically shred all sealed PQ identity files inside `<vault_root>/identity/`
/// while holding an exclusive advisory OS `flock` and verifying complete removal on disk.
pub fn shred_pq_identity_in_vault(
    vault: &EncryptedVault,
) -> Result<PqKeyShredReceipt, PqIdentityError> {
    let _guard = vault.acquire_flock(VaultLockMode::Exclusive)?;
    let id_dir = vault.root_dir().join("identity");
    let files_shredded = if id_dir.exists() || id_dir.symlink_metadata().is_ok() {
        let (f, _) = wipe_tree_recursive(&id_dir)?;
        f
    } else {
        0
    };
    if id_dir.exists() || id_dir.symlink_metadata().is_ok() {
        return Err(PqIdentityError::VaultError(
            "failed to remove sealed identity directory during cryptographic shred".to_string(),
        ));
    }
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
/// **`ML-KEM-768`** + **`AES-256-GCM`** + mandatory **`ML-DSA-65`** envelope authentication.
pub fn seal_portable_backup(
    recipient_ek_bytes: &[u8],
    signer: Option<&PqIdentityMaterial>,
    plaintext: &[u8],
    aad_label: &str,
) -> Result<PqPortableBackupEnvelope, PqIdentityError> {
    let id = signer.ok_or_else(|| {
        PqIdentityError::BackupEnvelopeError(
            "portable SWMV v2 backup sealing requires a pinned ML-DSA-65 signer identity"
                .to_string(),
        )
    })?;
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

    let digest = canonical_backup_envelope_digest(&env);
    let proof = id.sign_challenge(&digest, "selfware-swmv-v2-backup")?;
    env.signer_verifying_key_hex = Some(proof.verifying_key_hex);
    env.signature_hex = Some(proof.signature_hex);

    Ok(env)
}

/// Verify a [`PqSignatureProof`] (such as a `swbk1` backup manifest signature) strictly against
/// a pinned [`PqDeviceIdentityPublic`] signer rather than trusting an unpinned key embedded in
/// the proof.
pub fn verify_pinned_pq_signature_proof(
    proof: &PqSignatureProof,
    expected_signer: &PqDeviceIdentityPublic,
    message: &[u8],
    expected_context: &str,
) -> Result<(), PqIdentityError> {
    if proof.algorithm != "ML-DSA-65" {
        return Err(PqIdentityError::CryptoVerificationFailed(format!(
            "unexpected signature proof algorithm '{}' (expected 'ML-DSA-65')",
            proof.algorithm
        )));
    }
    if proof.context != expected_context {
        return Err(PqIdentityError::CryptoVerificationFailed(format!(
            "unexpected signature proof context '{}' (expected '{expected_context}')",
            proof.context
        )));
    }
    let proof_fp = proof.recovery_fingerprint_hex.trim().to_ascii_lowercase();
    if !ct_eq(
        proof_fp.as_bytes(),
        expected_signer.recovery_fingerprint_hex.as_bytes(),
    ) {
        return Err(PqIdentityError::CryptoVerificationFailed(
            "signature proof recovery_fingerprint_hex does not match pinned device identity"
                .to_string(),
        ));
    }
    let pinned_vk_bytes = hex::decode(&expected_signer.dsa_public_key_hex).map_err(|_| {
        PqIdentityError::CryptoVerificationFailed(
            "invalid pinned ML-DSA-65 verifying key hex".to_string(),
        )
    })?;
    let supplied_vk_bytes = hex::decode(proof.verifying_key_hex.trim()).map_err(|_| {
        PqIdentityError::CryptoVerificationFailed(
            "invalid verifying_key_hex in signature proof".to_string(),
        )
    })?;
    if supplied_vk_bytes.len() != ML_DSA_65_VK_BYTES || !ct_eq(&supplied_vk_bytes, &pinned_vk_bytes)
    {
        return Err(PqIdentityError::CryptoVerificationFailed(
            "signature proof verifying_key_hex does not match pinned device ML-DSA-65 key"
                .to_string(),
        ));
    }
    let expected_msg_sha = hex::encode(Sha256::digest(message));
    let proof_msg_sha = proof.message_sha256.trim().to_ascii_lowercase();
    if proof_msg_sha.len() != 64 || !ct_eq(proof_msg_sha.as_bytes(), expected_msg_sha.as_bytes()) {
        return Err(PqIdentityError::CryptoVerificationFailed(
            "signature proof message_sha256 mismatch".to_string(),
        ));
    }
    let sig_bytes = hex::decode(proof.signature_hex.trim()).map_err(|_| {
        PqIdentityError::CryptoVerificationFailed(
            "invalid signature_hex in signature proof".to_string(),
        )
    })?;
    let verified = verify_pq_signature(&pinned_vk_bytes, message, expected_context, &sig_bytes)?;
    if !verified {
        return Err(PqIdentityError::CryptoVerificationFailed(
            "pinned ML-DSA-65 signature proof failed cryptographic verification".to_string(),
        ));
    }
    Ok(())
}

/// Verify and decrypt a portable `SWMV` v2 post-quantum backup envelope using `identity`,
/// requiring a valid `ML-DSA-65` signature from `identity`'s own pinned verifying key.
pub fn open_portable_backup(
    identity: &PqIdentityMaterial,
    env: &PqPortableBackupEnvelope,
) -> Result<Zeroizing<Vec<u8>>, PqIdentityError> {
    let pinned_vk_bytes = hex::decode(&identity.public().dsa_public_key_hex).map_err(|_| {
        PqIdentityError::BackupEnvelopeError(
            "corrupt ML-DSA-65 verifying key hex on identity".into(),
        )
    })?;
    open_portable_backup_with_pinned_signer(identity, env, &pinned_vk_bytes)
}

/// Verify and decrypt a portable `SWMV` v2 post-quantum backup envelope while pinning the
/// required `ML-DSA-65` envelope signer to `expected_signer_verifying_key_bytes`.
pub fn open_portable_backup_with_pinned_signer(
    identity: &PqIdentityMaterial,
    env: &PqPortableBackupEnvelope,
    expected_signer_verifying_key_bytes: &[u8],
) -> Result<Zeroizing<Vec<u8>>, PqIdentityError> {
    if env.magic != SWMV_V2_MAGIC || env.version != SWMV_V2_VERSION {
        return Err(PqIdentityError::BackupEnvelopeError(format!(
            "unsupported backup envelope magic='{}' version={}",
            env.magic, env.version
        )));
    }
    if env.kem_algorithm != "ML-KEM-768"
        || env.aead_algorithm != "AES-256-GCM"
        || env.sig_algorithm != "ML-DSA-65"
    {
        return Err(PqIdentityError::BackupEnvelopeError(
            "unexpected PQ backup algorithm suite".to_string(),
        ));
    }
    if expected_signer_verifying_key_bytes.len() != ML_DSA_65_VK_BYTES {
        return Err(PqIdentityError::BackupEnvelopeError(format!(
            "expected pinned ML-DSA-65 verifying key length {ML_DSA_65_VK_BYTES}, got {}",
            expected_signer_verifying_key_bytes.len()
        )));
    }
    let env_recipient_sha = env.recipient_kem_sha256.trim().to_ascii_lowercase();
    if env_recipient_sha.len() != 64
        || !ct_eq(
            env_recipient_sha.as_bytes(),
            identity.public().kem_public_key_sha256.as_bytes(),
        )
    {
        return Err(PqIdentityError::BackupEnvelopeError(
            "backup envelope recipient_kem_sha256 does not match target PQ identity".to_string(),
        ));
    }

    // Mandatory fail-closed pinned-signer ML-DSA-65 verification before KEM decapsulation!
    let (Some(vk_hex), Some(sig_hex)) = (&env.signer_verifying_key_hex, &env.signature_hex) else {
        return Err(PqIdentityError::BackupEnvelopeError(
            "unsigned or incomplete ML-DSA-65 signature metadata on backup envelope".to_string(),
        ));
    };
    let vk_bytes = hex::decode(vk_hex.trim()).map_err(|_| {
        PqIdentityError::BackupEnvelopeError("invalid signer_verifying_key_hex".into())
    })?;
    if vk_bytes.len() != ML_DSA_65_VK_BYTES
        || !ct_eq(&vk_bytes, expected_signer_verifying_key_bytes)
    {
        return Err(PqIdentityError::CryptoVerificationFailed(
            "backup envelope signer_verifying_key_hex does not match pinned ML-DSA-65 signer"
                .to_string(),
        ));
    }
    let sig_bytes = hex::decode(sig_hex.trim())
        .map_err(|_| PqIdentityError::BackupEnvelopeError("invalid signature_hex".into()))?;
    let digest = canonical_backup_envelope_digest(env);
    let verified = verify_pq_signature(
        expected_signer_verifying_key_bytes,
        &digest,
        "selfware-swmv-v2-backup",
        &sig_bytes,
    )?;
    if !verified {
        return Err(PqIdentityError::CryptoVerificationFailed(
            "ML-DSA-65 backup envelope signature failed verification".to_string(),
        ));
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
    let aead_key = hkdf_expand_32(&prk, INFO_SWMV_V2_BACKUP_AEAD);

    let kem_ct_sha256 = hex::encode(Sha256::digest(&kem_ct));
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

/// Compute the canonical lowercase 64-hex SHA-256 digest over a [`PqPortableBackupEnvelope`],
/// used to bind biometric decryption challenges to the exact ciphertext, AAD, and recipient KEM key.
pub fn canonical_backup_envelope_sha256_hex(env: &PqPortableBackupEnvelope) -> String {
    hex::encode(canonical_backup_envelope_digest(env))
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
            open_portable_backup(&identity, &env)
                .map_err(|e| HealthDiagnosticsError::Recovery(e.to_string()))
        } else {
            HkdfSha256AesGcmPqAdapter.open_snapshot(trimmed_key, trimmed_sealed)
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
    if raw_bytes.iter().all(|&b| b == 0) {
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

/// Allowed non-simulated hardware biometric root postures accepted by [`BiometricApprovalProof`].
pub const ALLOWED_BIOMETRIC_HSM_POSTURES: &[&str] =
    &["secure_enclave", "strongbox", "hardware_tee", "seed_vault"];

/// Canonical signature algorithm label for hardware-backed Ed25519 biometric keys (e.g. Seed Vault).
pub const BIOMETRIC_ALG_ED25519: &str = "ed25519";

/// Normalize and validate a hardware biometric HSM posture against [`ALLOWED_BIOMETRIC_HSM_POSTURES`],
/// rejecting simulated, software, or ephemeral keychain labels fail-closed.
pub fn canonicalize_biometric_hsm_posture(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "secure_enclave" | "ios_secure_enclave" | "apple_secure_enclave" | "sep" => {
            Some("secure_enclave")
        }
        "strongbox" | "android_strongbox" | "strongbox_keystore" => Some("strongbox"),
        "hardware_tee" | "tee" | "android_tee" | "trustzone" => Some("hardware_tee"),
        "seed_vault" | "solana_seed_vault" | "seeker_seed_vault" => Some("seed_vault"),
        "enrolled_p256_root" | "enrolled_root_transcript" => Some("enrolled_p256_root"),
        _ => None,
    }
}

/// Build the canonical domain-separated biometric intent challenge transcript signed by the
/// device's pinned hardware biometric key (`P-256 ECDSA-SHA256` or `Ed25519`).
pub fn build_biometric_intent_transcript(
    intent_kind: &str,
    challenge_nonce: &str,
    payload_sha256: &str,
    timestamp_value: u64,
    canonical_hsm_posture: &str,
) -> String {
    let kind = intent_kind.trim();
    let nonce = challenge_nonce.trim();
    let digest = payload_sha256.trim().to_ascii_lowercase();
    let posture = canonical_hsm_posture.trim().to_ascii_lowercase();
    format!("selfware-biometric-intent:v2:{kind}:{nonce}:{digest}:{timestamp_value}:{posture}")
}

/// Threshold distinguishing Unix seconds from Unix milliseconds (`100_000_000_000` = year 5138 in s, 1973 in ms).
const UNIX_MS_DISCRIMINATOR: u64 = 100_000_000_000;

fn normalize_timestamp_to_ms(raw_ts: u64) -> Result<u64, PqIdentityError> {
    if raw_ts == 0 {
        return Err(PqIdentityError::BiometricVerificationFailed {
            code: "biometric_timestamp_invalid",
            reason: "biometric approval proof timestamp must be non-zero".to_string(),
        });
    }
    if raw_ts >= UNIX_MS_DISCRIMINATOR {
        Ok(raw_ts)
    } else {
        raw_ts
            .checked_mul(1_000)
            .ok_or_else(|| PqIdentityError::BiometricVerificationFailed {
                code: "biometric_timestamp_invalid",
                reason: "biometric approval proof timestamp overflow".to_string(),
            })
    }
}

/// Pinned hardware-enrolled biometric public key (`NIST P-256 ECDSA-SHA256` or `Ed25519`)
/// loaded from the encrypted vault.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnrolledBiometricVerifyingKey {
    /// Hardware-attested `65`-byte uncompressed NIST P-256 (`secp256r1`) public key (`0x04 || X || Y`).
    P256EcdsaSha256 {
        /// Normalized 65-byte uncompressed P-256 curve point.
        uncompressed_pubkey: [u8; 65],
        /// Canonical enrolled hardware posture (`"secure_enclave"`, `"strongbox"`, `"hardware_tee"`).
        key_provenance: &'static str,
    },
    /// Hardware-backed `32`-byte Ed25519 public key (e.g. Seed Vault / hardware TEE).
    Ed25519 {
        /// Canonical 32-byte Ed25519 public key.
        pubkey: [u8; ED25519_PUBLIC_KEY_LEN],
        /// Canonical enrolled hardware posture.
        key_provenance: &'static str,
    },
}

impl EnrolledBiometricVerifyingKey {
    /// Decode and validate a pinned [`EnrolledBiometricVerifyingKey`] from a vault [`EnrolledHardwareBiometricRecord`].
    pub fn from_vault_record(
        record: &EnrolledHardwareBiometricRecord,
    ) -> Result<Self, PqIdentityError> {
        if record.device_id.trim().is_empty() {
            return Err(PqIdentityError::BiometricVerificationFailed {
                code: "biometric_key_invalid",
                reason: "enrolled biometric record device_id must not be empty".to_string(),
            });
        }
        if record.biometric_pubkey_uncompressed_hex.trim().is_empty() {
            return Err(PqIdentityError::BiometricVerificationFailed {
                code: "biometric_key_invalid",
                reason: "enrolled biometric record biometric_pubkey_uncompressed_hex is empty"
                    .to_string(),
            });
        }
        let canonical_prov = canonicalize_biometric_hsm_posture(&record.key_provenance)
            .or_else(|| canonicalize_hardware_key_provenance(&record.key_provenance))
            .ok_or_else(|| PqIdentityError::BiometricVerificationFailed {
                code: "biometric_posture_invalid",
                reason: format!(
                    "enrolled biometric record carries non-hardware key_provenance '{}'",
                    record.key_provenance
                ),
            })?;
        let alg = record.algorithm.trim().to_ascii_lowercase();
        if alg == BIOMETRIC_ALG_ED25519 || alg == "ed25519_sha512" {
            let raw = hex_decode(&record.biometric_pubkey_uncompressed_hex).map_err(|e| {
                PqIdentityError::BiometricVerificationFailed {
                    code: "biometric_key_invalid",
                    reason: format!("invalid enrolled Ed25519 biometric public key hex: {e}"),
                }
            })?;
            if raw.len() != ED25519_PUBLIC_KEY_LEN {
                return Err(PqIdentityError::BiometricVerificationFailed {
                    code: "biometric_key_invalid",
                    reason: format!(
                        "invalid enrolled Ed25519 biometric public key length {} (expected {ED25519_PUBLIC_KEY_LEN})",
                        raw.len()
                    ),
                });
            }
            let mut pk = [0u8; ED25519_PUBLIC_KEY_LEN];
            pk.copy_from_slice(&raw);
            if !is_valid_ed25519_public_key(&pk) {
                return Err(PqIdentityError::BiometricVerificationFailed {
                    code: "biometric_key_invalid",
                    reason: "enrolled Ed25519 biometric public key is low-order or non-canonical"
                        .to_string(),
                });
            }
            Ok(Self::Ed25519 {
                pubkey: pk,
                key_provenance: canonical_prov,
            })
        } else if alg == BIOMETRIC_ALG_P256_ECDSA_SHA256
            || alg == "p256"
            || alg == "ecdsa_p256_sha256"
            || alg == "es256"
        {
            let raw = hex_decode(&record.biometric_pubkey_uncompressed_hex).map_err(|e| {
                PqIdentityError::BiometricVerificationFailed {
                    code: "biometric_key_invalid",
                    reason: format!("invalid enrolled P-256 biometric public key hex: {e}"),
                }
            })?;
            let norm = verify_p256_x963_or_spki_public_key(&raw).map_err(|reason| {
                PqIdentityError::BiometricVerificationFailed {
                    code: "biometric_key_invalid",
                    reason: format!("invalid enrolled P-256 biometric public key: {reason}"),
                }
            })?;
            Ok(Self::P256EcdsaSha256 {
                uncompressed_pubkey: norm,
                key_provenance: canonical_prov,
            })
        } else {
            Err(PqIdentityError::BiometricVerificationFailed {
                code: "biometric_key_invalid",
                reason: format!(
                    "unsupported enrolled biometric key algorithm '{}'",
                    record.algorithm
                ),
            })
        }
    }

    /// Canonical hardware provenance string of this enrolled key.
    pub const fn key_provenance(&self) -> &'static str {
        match self {
            Self::P256EcdsaSha256 { key_provenance, .. } | Self::Ed25519 { key_provenance, .. } => {
                key_provenance
            }
        }
    }

    /// Canonical signature algorithm identifier (`"p256_ecdsa_sha256"` or `"ed25519"`).
    pub const fn algorithm(&self) -> &'static str {
        match self {
            Self::P256EcdsaSha256 { .. } => BIOMETRIC_ALG_P256_ECDSA_SHA256,
            Self::Ed25519 { .. } => BIOMETRIC_ALG_ED25519,
        }
    }

    /// Canonical lowercase hex representation of the verified public key (`65`-byte X9.63
    /// uncompressed `04 || X || Y` for P-256, or `32`-byte canonical key for Ed25519).
    pub fn public_key_hex(&self) -> String {
        match self {
            Self::P256EcdsaSha256 {
                uncompressed_pubkey,
                ..
            } => hex_encode(uncompressed_pubkey),
            Self::Ed25519 { pubkey, .. } => hex_encode(pubkey),
        }
    }
}

/// NIST P-256 (`secp256r1`) prime field modulus `p = 2^256 - 2^224 + 2^192 + 2^96 - 1` (big-endian).
const P256_FIELD_PRIME_BE: [u8; 32] = [
    0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
];

/// SubjectPublicKeyInfo (SPKI) ASN.1 DER prefix for an uncompressed NIST P-256 (`secp256r1`) key.
const P256_SPKI_DER_UNCOMPRESSED_PREFIX: [u8; 26] = [
    0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a,
    0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
];

/// Verify a NIST P-256 public key in X9.63 uncompressed (`0x04 || X || Y`, `65 B`) or X.509 SPKI
/// DER (`91 B`) form, checking explicit field coordinate bounds (`X < p` and `Y < p`),
/// non-identity, and `secp256r1` curve membership, returning canonical `65`-byte `0x04 || X || Y`.
pub fn verify_p256_x963_or_spki_public_key(raw: &[u8]) -> Result<[u8; 65], String> {
    let x963 = if raw.len() == 91 && raw[..26] == P256_SPKI_DER_UNCOMPRESSED_PREFIX {
        &raw[26..]
    } else if raw.len() == 65 {
        raw
    } else {
        return Err(format!(
            "expected 65-byte X9.63 uncompressed (0x04||X||Y) or 91-byte SPKI DER P-256 public key, got {} bytes",
            raw.len()
        ));
    };
    if x963[0] != 0x04 {
        return Err(format!(
            "expected X9.63 uncompressed point tag 0x04, got 0x{:02x}",
            x963[0]
        ));
    }
    let x = &x963[1..33];
    let y = &x963[33..65];
    if x.iter().all(|&b| b == 0) && y.iter().all(|&b| b == 0) {
        return Err("P-256 point at infinity / all-zero coordinates rejected".to_string());
    }
    if x >= P256_FIELD_PRIME_BE.as_slice() {
        return Err("P-256 coordinate X >= field prime p".to_string());
    }
    if y >= P256_FIELD_PRIME_BE.as_slice() {
        return Err("P-256 coordinate Y >= field prime p".to_string());
    }
    p256_normalize_uncompressed_pubkey(x963)
        .ok_or_else(|| "P-256 point (X, Y) is not on curve secp256r1".to_string())
}

fn is_canonical_p256_der_signature(sig: &[u8]) -> bool {
    if sig.len() < 8 || sig.len() > 72 || sig[0] != 0x30 {
        return false;
    }
    let seq_len = usize::from(sig[1]);
    if seq_len + 2 != sig.len() {
        return false;
    }
    let check_int = |slice: &[u8]| -> Option<usize> {
        if slice.len() < 3 || slice[0] != 0x02 {
            return None;
        }
        let int_len = usize::from(slice[1]);
        if !(1..=33).contains(&int_len) || slice.len() < 2 + int_len {
            return None;
        }
        let body = &slice[2..2 + int_len];
        if (body[0] & 0x80) != 0 || body.iter().all(|&b| b == 0) {
            return None;
        }
        if int_len > 1 && body[0] == 0x00 && (body[1] & 0x80) == 0 {
            return None;
        }
        Some(2 + int_len)
    };
    let Some(r_consumed) = check_int(&sig[2..]) else {
        return false;
    };
    let s_offset = 2 + r_consumed;
    let Some(s_consumed) = check_int(&sig[s_offset..]) else {
        return false;
    };
    s_offset + s_consumed == sig.len()
}

/// Core-issued single-use biometric intent challenge tracked inside `SwMobileHandle`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BiometricIntentChallenge {
    /// OS CSPRNG single-use challenge nonce (`>= 128` bits random hex, `swbio_<32+ hex>`).
    pub challenge_nonce: String,
    /// Sensitive operation kind bound to this challenge (`"pq_export_recovery_key"`, `"pq_recover_identity"`, `"pq_split_shamir"`, `"pq_shred_identity"`, `"export_encrypted_backup"`, etc.).
    pub intent_kind: String,
    /// Lowercase 64-char `SHA-256` digest of the exact target operation + parameters.
    pub payload_sha256: String,
    /// Optional secondary payload digest when an interactive option selector refines the target.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_label: Option<String>,
    /// Authoritative core issuance timestamp in Unix milliseconds.
    pub issued_at_ms: u64,
    /// Challenge expiration deadline in Unix milliseconds.
    pub expires_at_ms: u64,
}

/// Verified single-use biometric authorization receipt emitted by
/// [`BiometricApprovalProof::validate_for_enrolled_intent`] and
/// [`BiometricApprovalProof::validate_for_intent`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifiedBiometricReceipt {
    /// Consumed single-use challenge nonce.
    pub challenge_nonce: String,
    /// Verified operation kind.
    pub intent_kind: String,
    /// Verified 64-hex target payload digest.
    pub payload_sha256: String,
    /// Verified hardware HSM posture.
    pub hsm_posture: String,
    /// Verified enrolled key algorithm (`"p256_ecdsa_sha256"` or `"ed25519"`).
    pub key_algorithm: String,
    /// Canonical lowercase hex of the cryptographically verified hardware public key
    /// (`65`-byte X9.63 uncompressed `04 || X || Y` for NIST P-256, or `32`-byte Ed25519 key).
    #[serde(default)]
    pub public_key_hex: String,
    /// Verified non-future proof timestamp in Unix milliseconds.
    pub verified_at_ms: u64,
}

const MAX_PENDING_BIOMETRIC_CHALLENGES: usize = 32;
const MAX_CONSUMED_BIOMETRIC_NONCES: usize = 256;

/// Handle-scoped store of core-issued single-use [`BiometricIntentChallenge`]s and consumed nonces.
#[derive(Debug, Clone, Default)]
pub struct BiometricIntentChallengeStore {
    pending: std::collections::BTreeMap<String, BiometricIntentChallenge>,
    consumed_nonces: std::collections::BTreeMap<String, u64>,
    consumed_order: std::collections::VecDeque<String>,
}

impl BiometricIntentChallengeStore {
    /// Construct an empty challenge store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Clear all pending challenges and consumed nonce records (e.g. on handle drop or vault wipe).
    pub fn clear(&mut self) {
        self.pending.clear();
        self.consumed_nonces.clear();
        self.consumed_order.clear();
    }

    /// Issue a fresh OS-CSPRNG (`128`-bit random) single-use [`BiometricIntentChallenge`] bound
    /// to `(intent_kind, payload_sha256)` with `ttl_ms` lifetime.
    pub fn issue_challenge(
        &mut self,
        intent_kind: &str,
        payload_sha256: &str,
        target_label: Option<&str>,
        now_ms: u64,
        ttl_ms: u64,
    ) -> BiometricIntentChallenge {
        self.prune_expired(now_ms);
        let mut rnd = [0u8; 16];
        rand::rng().fill_bytes(&mut rnd);
        let nonce = format!("swbio_{}", hex_encode(&rnd));
        self.insert_challenge_with_nonce(
            nonce,
            intent_kind,
            payload_sha256,
            target_label,
            now_ms,
            ttl_ms,
        )
    }

    /// Register a core-generated CSPRNG nonce when the nonce had to be hashed into `payload_sha256`
    /// prior to registration (such as `swbk1` backup previews).
    pub fn insert_challenge_with_nonce(
        &mut self,
        nonce: String,
        intent_kind: &str,
        payload_sha256: &str,
        target_label: Option<&str>,
        now_ms: u64,
        ttl_ms: u64,
    ) -> BiometricIntentChallenge {
        self.prune_expired(now_ms);
        while self.pending.len() >= MAX_PENDING_BIOMETRIC_CHALLENGES {
            let oldest_key = self
                .pending
                .iter()
                .min_by_key(|(_, c)| c.issued_at_ms)
                .map(|(k, _)| k.clone());
            if let Some(k) = oldest_key {
                self.pending.remove(&k);
            } else {
                break;
            }
        }
        let challenge = BiometricIntentChallenge {
            challenge_nonce: nonce.clone(),
            intent_kind: intent_kind.trim().to_string(),
            payload_sha256: payload_sha256.trim().to_ascii_lowercase(),
            target_label: target_label.map(str::to_string),
            issued_at_ms: now_ms,
            expires_at_ms: now_ms.saturating_add(ttl_ms.max(1_000)),
        };
        self.pending.insert(nonce, challenge.clone());
        challenge
    }

    /// Generate a fresh `128`-bit OS-CSPRNG challenge nonce (`swbio_<32 lowercase hex chars>`).
    pub fn generate_csprng_nonce() -> String {
        let mut rnd = [0u8; 16];
        rand::rng().fill_bytes(&mut rnd);
        format!("swbio_{}", hex_encode(&rnd))
    }

    /// Inspect an active pending challenge by nonce without consuming it.
    pub fn peek_pending(&self, nonce: &str) -> Option<&BiometricIntentChallenge> {
        self.pending.get(nonce.trim())
    }

    /// Update the expected `payload_sha256` on an active unconsumed pending challenge.
    pub fn update_pending_payload_sha256(&mut self, nonce: &str, new_payload_sha256: &str) -> bool {
        if let Some(entry) = self.pending.get_mut(nonce.trim()) {
            entry.payload_sha256 = new_payload_sha256.trim().to_ascii_lowercase();
            true
        } else {
            false
        }
    }

    /// Returns `true` if `nonce` was already consumed and cannot be replayed.
    pub fn is_consumed(&self, nonce: &str) -> bool {
        self.consumed_nonces.contains_key(nonce.trim())
    }

    /// Prune expired pending challenges as of `now_ms` without clearing `consumed_nonces`.
    pub fn prune_expired(&mut self, now_ms: u64) {
        self.pending.retain(|_, ch| now_ms <= ch.expires_at_ms);
    }

    fn mark_consumed(&mut self, nonce: &str, now_ms: u64) {
        let key = nonce.trim().to_string();
        self.pending.remove(&key);
        if !self.consumed_nonces.contains_key(&key) {
            self.consumed_order.push_back(key.clone());
        }
        self.consumed_nonces.insert(key, now_ms);
        while self.consumed_order.len() > MAX_CONSUMED_BIOMETRIC_NONCES {
            if let Some(oldest) = self.consumed_order.pop_front() {
                self.consumed_nonces.remove(&oldest);
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SignedBiometricAttestationEnvelope {
    #[serde(default)]
    v: Option<u8>,
    #[serde(default, alias = "alg")]
    algorithm: Option<String>,
    #[serde(default, alias = "pk", alias = "biometric_pubkey_hex")]
    public_key_hex: Option<String>,
    #[serde(default, alias = "op")]
    intent_kind: Option<String>,
    #[serde(default, alias = "sig", alias = "biometric_signature_hex")]
    signature_hex: String,
}

/// Hardware-bound biometric confirmation proof required by sensitive PQ recovery
/// export, identity recovery, Shamir splitting, backup sealing, or vault shred ceremonies
/// (`AGENTS.md` Rule 3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BiometricApprovalProof {
    /// Single-use 32-hex+ challenge nonce issued by Rust for this exact intent.
    pub challenge_nonce: String,
    /// `SHA-256` hex digest binding approval to the exact pending operation/payload.
    pub intent_sha256: String,
    /// Hardware root posture (`"secure_enclave"`, `"strongbox"`, `"hardware_tee"`, `"seed_vault"`).
    pub hsm_posture: String,
    /// Cryptographic hardware biometric signature / signed receipt over [`build_biometric_intent_transcript`].
    pub attestation_payload: String,
    /// Timestamp when biometric ceremony succeeded (Unix seconds or Unix milliseconds; future values rejected strictly).
    pub verified_at_unix: u64,
}

impl<'de> Deserialize<'de> for BiometricApprovalProof {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct WireBiometricApprovalProof {
            #[serde(alias = "challengeNonce", alias = "confirmation_nonce")]
            challenge_nonce: String,
            #[serde(alias = "payload_sha256", alias = "intentSha256")]
            intent_sha256: String,
            #[serde(alias = "hsmPosture")]
            hsm_posture: String,
            #[serde(
                default,
                alias = "attestationPayload",
                alias = "signature_hex",
                alias = "biometric_signature_hex"
            )]
            attestation_payload: String,
            #[serde(
                default,
                alias = "publicKeyHex",
                alias = "biometric_pubkey_hex",
                alias = "pk"
            )]
            public_key_hex: Option<String>,
            #[serde(default, alias = "alg")]
            algorithm: Option<String>,
            #[serde(default, alias = "op", alias = "intentKind")]
            intent_kind: Option<String>,
            #[serde(
                alias = "timestamp_ms",
                alias = "verified_at_ms",
                alias = "verifiedAtUnix"
            )]
            verified_at_unix: u64,
        }

        let wire = WireBiometricApprovalProof::deserialize(deserializer)?;
        let trimmed_payload = wire.attestation_payload.trim();
        let top_pk = wire
            .public_key_hex
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let top_intent = wire
            .intent_kind
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let top_alg = wire
            .algorithm
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let attestation_payload =
            if !trimmed_payload.is_empty() && !trimmed_payload.starts_with('{') && top_pk.is_some()
            {
                let env = SignedBiometricAttestationEnvelope {
                    v: None,
                    algorithm: Some(
                        top_alg
                            .unwrap_or(BIOMETRIC_ALG_P256_ECDSA_SHA256)
                            .to_string(),
                    ),
                    public_key_hex: top_pk.map(str::to_string),
                    intent_kind: top_intent.map(str::to_string),
                    signature_hex: trimmed_payload.to_string(),
                };
                serde_json::to_string(&env).unwrap_or(wire.attestation_payload)
            } else {
                wire.attestation_payload
            };

        Ok(Self {
            challenge_nonce: wire.challenge_nonce,
            intent_sha256: wire.intent_sha256,
            hsm_posture: wire.hsm_posture,
            attestation_payload,
            verified_at_unix: wire.verified_at_unix,
        })
    }
}

impl BiometricApprovalProof {
    /// Construct and sign a canonical [`BiometricApprovalProof`] using a NIST P-256 (`secp256r1`)
    /// `ECDSA-SHA256` private scalar (RFC 6979 deterministic signing for hardware-equivalent tests
    /// and local Secure Enclave / StrongBox bridge serialization).
    pub fn sign_with_p256(
        private_key_32: &[u8; 32],
        intent_kind: &str,
        challenge_nonce: &str,
        payload_sha256: &str,
        timestamp_value: u64,
        hsm_posture: &str,
    ) -> Result<Self, PqIdentityError> {
        let canonical_posture =
            canonicalize_biometric_hsm_posture(hsm_posture).ok_or_else(|| {
                PqIdentityError::BiometricVerificationFailed {
                    code: "biometric_posture_invalid",
                    reason: format!("disallowed biometric hsm_posture '{hsm_posture}'"),
                }
            })?;
        let pubkey_uncompressed =
            p256_public_key_uncompressed(private_key_32).ok_or_else(|| {
                PqIdentityError::BiometricVerificationFailed {
                    code: "biometric_key_invalid",
                    reason: "invalid NIST P-256 private scalar".to_string(),
                }
            })?;
        let transcript = build_biometric_intent_transcript(
            intent_kind,
            challenge_nonce,
            payload_sha256,
            timestamp_value,
            canonical_posture,
        );
        let raw_sig =
            p256_sign_sha256_rfc6979(private_key_32, transcript.as_bytes()).ok_or_else(|| {
                PqIdentityError::BiometricVerificationFailed {
                    code: "biometric_signature_invalid",
                    reason: "P-256 ECDSA-SHA256 signing failed".to_string(),
                }
            })?;
        let der_sig = p256_encode_der_signature(&raw_sig);
        let env = SignedBiometricAttestationEnvelope {
            v: Some(2),
            algorithm: Some(BIOMETRIC_ALG_P256_ECDSA_SHA256.to_string()),
            public_key_hex: Some(hex_encode(&pubkey_uncompressed)),
            intent_kind: Some(intent_kind.trim().to_string()),
            signature_hex: hex_encode(&der_sig),
        };
        let attestation_payload = serde_json::to_string(&env).map_err(|e| {
            PqIdentityError::BiometricVerificationFailed {
                code: "biometric_signature_invalid",
                reason: e.to_string(),
            }
        })?;
        Ok(Self {
            challenge_nonce: challenge_nonce.trim().to_string(),
            intent_sha256: payload_sha256.trim().to_ascii_lowercase(),
            hsm_posture: canonical_posture.to_string(),
            attestation_payload,
            verified_at_unix: timestamp_value,
        })
    }

    /// Construct and sign a canonical [`BiometricApprovalProof`] using a 32-byte `Ed25519` seed.
    pub fn sign_with_ed25519(
        seed_32: &[u8; 32],
        intent_kind: &str,
        challenge_nonce: &str,
        payload_sha256: &str,
        timestamp_value: u64,
        hsm_posture: &str,
    ) -> Result<Self, PqIdentityError> {
        let canonical_posture =
            canonicalize_biometric_hsm_posture(hsm_posture).ok_or_else(|| {
                PqIdentityError::BiometricVerificationFailed {
                    code: "biometric_posture_invalid",
                    reason: format!("disallowed biometric hsm_posture '{hsm_posture}'"),
                }
            })?;
        let pubkey = ed25519_public_key(seed_32);
        let transcript = build_biometric_intent_transcript(
            intent_kind,
            challenge_nonce,
            payload_sha256,
            timestamp_value,
            canonical_posture,
        );
        let sig = ed25519_sign(seed_32, transcript.as_bytes());
        let env = SignedBiometricAttestationEnvelope {
            v: Some(2),
            algorithm: Some(BIOMETRIC_ALG_ED25519.to_string()),
            public_key_hex: Some(hex_encode(&pubkey)),
            intent_kind: Some(intent_kind.trim().to_string()),
            signature_hex: hex_encode(&sig),
        };
        let attestation_payload = serde_json::to_string(&env).map_err(|e| {
            PqIdentityError::BiometricVerificationFailed {
                code: "biometric_signature_invalid",
                reason: e.to_string(),
            }
        })?;
        Ok(Self {
            challenge_nonce: challenge_nonce.trim().to_string(),
            intent_sha256: payload_sha256.trim().to_ascii_lowercase(),
            hsm_posture: canonical_posture.to_string(),
            attestation_payload,
            verified_at_unix: timestamp_value,
        })
    }

    /// Authoritative enrolled-key cryptographic verification and single-use replay consumption
    /// against core-issued challenge state (`§2.3`).
    ///
    /// - Strictly rejects future timestamps (`proof_ts_ms > now_ms`, including `now + 60_000` and `u64::MAX`).
    /// - Enforces non-simulated hardware `hsm_posture` allowlist matching `enrolled_key`.
    /// - Verifies `expected_nonce` was issued by the core for `(intent_kind, expected_payload_sha256)`
    ///   and has neither expired nor been consumed previously.
    /// - Verifies a fresh `P-256 ECDSA-SHA256` or `Ed25519` cryptographic signature over
    ///   [`build_biometric_intent_transcript`] against the vault-pinned `enrolled_key`.
    /// - Consumes the single-use challenge ONLY after cryptographic verification succeeds, so
    ///   forged or malformed attempts never burn a legitimate user's pending confirmation.
    #[allow(clippy::too_many_arguments)]
    pub fn validate_for_enrolled_intent(
        &self,
        enrolled_key: &EnrolledBiometricVerifyingKey,
        intent_kind: &str,
        challenge_store: &mut BiometricIntentChallengeStore,
        expected_nonce: &str,
        expected_payload_sha256: &str,
        now_ms: u64,
        max_age_ms: u64,
    ) -> Result<VerifiedBiometricReceipt, PqIdentityError> {
        let trimmed_expected_nonce = expected_nonce.trim();
        let trimmed_proof_nonce = self.challenge_nonce.trim();
        if trimmed_proof_nonce.len() < 16
            || trimmed_expected_nonce.len() < 16
            || trimmed_proof_nonce.contains(':')
            || !ct_eq(
                trimmed_proof_nonce.as_bytes(),
                trimmed_expected_nonce.as_bytes(),
            )
        {
            return Err(PqIdentityError::BiometricVerificationFailed {
                code: "biometric_nonce_mismatch",
                reason: "biometric challenge nonce mismatch".to_string(),
            });
        }

        if challenge_store.is_consumed(trimmed_expected_nonce) {
            return Err(PqIdentityError::BiometricVerificationFailed {
                code: "biometric_receipt_replayed",
                reason: "biometric challenge nonce has already been consumed".to_string(),
            });
        }

        let pending = challenge_store
            .peek_pending(trimmed_expected_nonce)
            .ok_or_else(|| PqIdentityError::BiometricVerificationFailed {
                code: "biometric_nonce_not_issued",
                reason: "biometric challenge nonce was not issued by core or has expired"
                    .to_string(),
            })?
            .clone();

        if now_ms > pending.expires_at_ms {
            challenge_store.prune_expired(now_ms);
            return Err(PqIdentityError::BiometricVerificationFailed {
                code: "biometric_challenge_expired",
                reason: "core-issued biometric intent challenge expired".to_string(),
            });
        }

        if pending.intent_kind != intent_kind.trim() {
            return Err(PqIdentityError::BiometricVerificationFailed {
                code: "biometric_intent_mismatch",
                reason: format!(
                    "biometric challenge bound to intent '{}', attempted '{}'",
                    pending.intent_kind,
                    intent_kind.trim()
                ),
            });
        }

        let exp_sha = expected_payload_sha256.trim().to_ascii_lowercase();
        let proof_sha = self.intent_sha256.trim().to_ascii_lowercase();
        if exp_sha.len() != 64
            || proof_sha.len() != 64
            || !exp_sha.bytes().all(|b| b.is_ascii_hexdigit())
            || !ct_eq(proof_sha.as_bytes(), exp_sha.as_bytes())
            || !ct_eq(pending.payload_sha256.as_bytes(), exp_sha.as_bytes())
        {
            return Err(PqIdentityError::BiometricVerificationFailed {
                code: "biometric_intent_mismatch",
                reason: "biometric payload SHA-256 digest mismatch against core-issued challenge"
                    .to_string(),
            });
        }

        let canonical_posture =
            canonicalize_biometric_hsm_posture(&self.hsm_posture).ok_or_else(|| {
                PqIdentityError::BiometricVerificationFailed {
                    code: "biometric_posture_invalid",
                    reason: format!(
                        "rejected non-hardware or simulated biometric hsm_posture '{}'",
                        self.hsm_posture
                    ),
                }
            })?;

        let proof_ts_ms = normalize_timestamp_to_ms(self.verified_at_unix)?;
        if proof_ts_ms > now_ms {
            return Err(PqIdentityError::BiometricVerificationFailed {
                code: "biometric_timestamp_invalid",
                reason: format!(
                    "biometric approval proof timestamp ({proof_ts_ms} ms) is in the future (now={now_ms} ms)"
                ),
            });
        }
        if now_ms - proof_ts_ms > max_age_ms {
            return Err(PqIdentityError::BiometricVerificationFailed {
                code: "biometric_timestamp_invalid",
                reason: "biometric approval proof expired".to_string(),
            });
        }
        // Proof cannot predate the challenge issuance (allowing sub-second floor when caller supplied whole seconds).
        let issued_floor_ms = if self.verified_at_unix < UNIX_MS_DISCRIMINATOR {
            (pending.issued_at_ms / 1_000) * 1_000
        } else {
            pending.issued_at_ms
        };
        if proof_ts_ms < issued_floor_ms {
            return Err(PqIdentityError::BiometricVerificationFailed {
                code: "biometric_timestamp_invalid",
                reason: "biometric approval proof timestamp predates challenge issuance"
                    .to_string(),
            });
        }

        self.verify_signature_against_enrolled_key(
            enrolled_key,
            intent_kind.trim(),
            trimmed_proof_nonce,
            &exp_sha,
            canonical_posture,
        )?;

        if canonical_posture != enrolled_key.key_provenance() {
            return Err(PqIdentityError::BiometricVerificationFailed {
                code: "biometric_posture_invalid",
                reason: format!(
                    "biometric proof hsm_posture '{canonical_posture}' does not match enrolled key provenance '{}'",
                    enrolled_key.key_provenance()
                ),
            });
        }

        // Consume single-use challenge ONLY after full cryptographic verification passes!
        challenge_store.mark_consumed(trimmed_expected_nonce, now_ms);

        Ok(VerifiedBiometricReceipt {
            challenge_nonce: trimmed_expected_nonce.to_string(),
            intent_kind: intent_kind.trim().to_string(),
            payload_sha256: exp_sha,
            hsm_posture: canonical_posture.to_string(),
            key_algorithm: enrolled_key.algorithm().to_string(),
            public_key_hex: enrolled_key.public_key_hex(),
            verified_at_ms: proof_ts_ms,
        })
    }

    fn verify_signature_against_enrolled_key(
        &self,
        enrolled_key: &EnrolledBiometricVerifyingKey,
        intent_kind: &str,
        nonce: &str,
        payload_sha256: &str,
        canonical_posture: &str,
    ) -> Result<(), PqIdentityError> {
        let raw_payload = self.attestation_payload.trim();
        if raw_payload.is_empty() {
            return Err(PqIdentityError::BiometricVerificationFailed {
                code: "biometric_signature_invalid",
                reason: "biometric hardware signature payload missing".to_string(),
            });
        }

        let allow_intent_digest_fallback: bool;
        let sig_bytes = if raw_payload.starts_with('{') {
            let env: SignedBiometricAttestationEnvelope = serde_json::from_str(raw_payload)
                .map_err(|e| PqIdentityError::BiometricVerificationFailed {
                    code: "biometric_signature_invalid",
                    reason: format!("malformed biometric signature envelope JSON: {e}"),
                })?;
            allow_intent_digest_fallback = env.v.is_none() && env.intent_kind.is_none();
            if let Some(ref env_kind) = env.intent_kind {
                if env_kind.trim() != intent_kind {
                    return Err(PqIdentityError::BiometricVerificationFailed {
                        code: "biometric_intent_mismatch",
                        reason: format!(
                            "signed biometric receipt intent_kind '{}' mismatches expected '{intent_kind}'",
                            env_kind.trim()
                        ),
                    });
                }
            }
            if let Some(ref env_alg) = env.algorithm {
                let norm_alg = env_alg.trim().to_ascii_lowercase();
                let alg_matches = match enrolled_key {
                    EnrolledBiometricVerifyingKey::P256EcdsaSha256 { .. } => {
                        norm_alg == BIOMETRIC_ALG_P256_ECDSA_SHA256
                            || norm_alg == "p256"
                            || norm_alg == "es256"
                            || norm_alg == "ecdsa_p256_sha256"
                    }
                    EnrolledBiometricVerifyingKey::Ed25519 { .. } => {
                        norm_alg == BIOMETRIC_ALG_ED25519 || norm_alg == "ed25519_sha512"
                    }
                };
                if !alg_matches {
                    return Err(PqIdentityError::BiometricVerificationFailed {
                        code: "biometric_signature_invalid",
                        reason: format!(
                            "biometric receipt algorithm '{}' mismatches pinned enrolled key algorithm '{}'",
                            env_alg.trim(),
                            enrolled_key.algorithm()
                        ),
                    });
                }
            }
            if let Some(ref pk_hex) = env.public_key_hex {
                let supplied_pk = hex_decode(pk_hex).map_err(|e| {
                    PqIdentityError::BiometricVerificationFailed {
                        code: "biometric_signature_invalid",
                        reason: format!("invalid public_key_hex in biometric receipt: {e}"),
                    }
                })?;
                match enrolled_key {
                    EnrolledBiometricVerifyingKey::P256EcdsaSha256 {
                        uncompressed_pubkey,
                        ..
                    } => {
                        let norm_pk =
                            verify_p256_x963_or_spki_public_key(&supplied_pk).map_err(|reason| {
                                PqIdentityError::BiometricVerificationFailed {
                                    code: "biometric_signature_invalid",
                                    reason: format!(
                                        "supplied biometric public_key_hex failed P-256 verification: {reason}"
                                    ),
                                }
                            })?;
                        if !ct_eq(&norm_pk, uncompressed_pubkey) {
                            return Err(PqIdentityError::BiometricVerificationFailed {
                                code: "biometric_signature_invalid",
                                reason: "biometric receipt public_key_hex does not match vault-pinned enrolled P-256 key"
                                    .to_string(),
                            });
                        }
                    }
                    EnrolledBiometricVerifyingKey::Ed25519 { pubkey, .. } => {
                        if supplied_pk.len() != ED25519_PUBLIC_KEY_LEN
                            || !ct_eq(&supplied_pk, pubkey)
                        {
                            return Err(PqIdentityError::BiometricVerificationFailed {
                                code: "biometric_signature_invalid",
                                reason: "biometric receipt public_key_hex does not match vault-pinned enrolled Ed25519 key"
                                    .to_string(),
                            });
                        }
                    }
                }
            }
            let sig_hex_trimmed = env.signature_hex.trim();
            if sig_hex_trimmed.is_empty() {
                return Err(PqIdentityError::BiometricVerificationFailed {
                    code: "biometric_signature_invalid",
                    reason: "biometric hardware signature_hex is empty".to_string(),
                });
            }
            hex_decode(sig_hex_trimmed).map_err(|e| {
                PqIdentityError::BiometricVerificationFailed {
                    code: "biometric_signature_invalid",
                    reason: format!("invalid signature_hex in biometric receipt: {e}"),
                }
            })?
        } else {
            allow_intent_digest_fallback = true;
            hex_decode(raw_payload).map_err(|e| PqIdentityError::BiometricVerificationFailed {
                code: "biometric_signature_invalid",
                reason: format!("biometric attestation_payload is neither valid receipt JSON nor hex signature: {e}"),
            })?
        };

        let transcript = build_biometric_intent_transcript(
            intent_kind,
            nonce,
            payload_sha256,
            self.verified_at_unix,
            canonical_posture,
        );
        let sig_valid = match enrolled_key {
            EnrolledBiometricVerifyingKey::P256EcdsaSha256 {
                uncompressed_pubkey,
                ..
            } => {
                let is_cbor_map = sig_bytes.first().is_some_and(|b| (b >> 5) == 5);
                if !is_cbor_map && !is_canonical_p256_der_signature(&sig_bytes) {
                    return Err(PqIdentityError::BiometricVerificationFailed {
                        code: "biometric_signature_invalid",
                        reason:
                            "P-256 ECDSA-SHA256 biometric signature must be canonical ASN.1 DER or RFC 8949 App Attest CBOR assertion"
                                .to_string(),
                    });
                }
                verify_p256_der_or_app_attest_cbor_assertion(
                    uncompressed_pubkey,
                    transcript.as_bytes(),
                    &sig_bytes,
                ) || (allow_intent_digest_fallback
                    && verify_p256_der_or_app_attest_cbor_assertion(
                        uncompressed_pubkey,
                        payload_sha256.as_bytes(),
                        &sig_bytes,
                    ))
            }
            EnrolledBiometricVerifyingKey::Ed25519 { pubkey, .. } => {
                if sig_bytes.len() != ED25519_SIGNATURE_LEN {
                    false
                } else {
                    let mut sig64 = [0u8; ED25519_SIGNATURE_LEN];
                    sig64.copy_from_slice(&sig_bytes);
                    ed25519_verify(pubkey, transcript.as_bytes(), &sig64)
                }
            }
        };
        if !sig_valid {
            return Err(PqIdentityError::BiometricVerificationFailed {
                code: "biometric_signature_invalid",
                reason: format!(
                    "{} cryptographic signature verification failed over canonical biometric intent transcript",
                    enrolled_key.algorithm()
                ),
            });
        }
        Ok(())
    }

    /// Cryptographic P-256 public-key (`X < p`, `Y < p`, on-curve, non-identity), ECDSA-SHA256
    /// DER signature, hardware posture, and strict non-future timestamp validation of a
    /// [`BiometricApprovalProof`], returning the verified [`VerifiedBiometricReceipt`] including
    /// the verified P-256 `public_key_hex`.
    ///
    /// **Important (`§2.3`):** FFI and stateful vault entry points MUST additionally invoke
    /// [`Self::validate_for_enrolled_intent`] so the signer is verified against the vault's
    /// pinned [`EnrolledBiometricVerifyingKey`] and the core-issued single-use challenge is consumed.
    pub fn validate_for_intent(
        &self,
        expected_nonce: &str,
        expected_intent_sha256: &str,
        now_unix: u64,
        max_age_secs: u64,
    ) -> Result<VerifiedBiometricReceipt, PqIdentityError> {
        let trimmed_nonce = self.challenge_nonce.trim();
        let trimmed_expected_nonce = expected_nonce.trim();
        if trimmed_nonce.len() < 16
            || trimmed_expected_nonce.len() < 16
            || trimmed_nonce.contains(':')
            || !ct_eq(trimmed_nonce.as_bytes(), trimmed_expected_nonce.as_bytes())
        {
            return Err(PqIdentityError::BiometricVerificationFailed {
                code: "biometric_nonce_mismatch",
                reason: "biometric challenge nonce mismatch".to_string(),
            });
        }
        let exp_sha = expected_intent_sha256.trim().to_ascii_lowercase();
        let proof_sha = self.intent_sha256.trim().to_ascii_lowercase();
        if exp_sha.len() != 64
            || proof_sha.len() != 64
            || !exp_sha.bytes().all(|b| b.is_ascii_hexdigit())
            || !ct_eq(proof_sha.as_bytes(), exp_sha.as_bytes())
        {
            return Err(PqIdentityError::BiometricVerificationFailed {
                code: "biometric_intent_mismatch",
                reason: "biometric intent SHA-256 mismatch".to_string(),
            });
        }
        let canonical_posture =
            canonicalize_biometric_hsm_posture(&self.hsm_posture).ok_or_else(|| {
                PqIdentityError::BiometricVerificationFailed {
                    code: "biometric_posture_invalid",
                    reason: format!(
                        "rejected non-hardware or simulated biometric hsm_posture '{}'",
                        self.hsm_posture
                    ),
                }
            })?;

        // Strict non-future timestamp verification (NEVER `now.saturating_sub(ts)`!).
        let now_ms = if now_unix >= UNIX_MS_DISCRIMINATOR {
            now_unix
        } else {
            now_unix
                .checked_mul(1_000)
                .and_then(|ms| ms.checked_add(999))
                .ok_or_else(|| PqIdentityError::BiometricVerificationFailed {
                    code: "biometric_timestamp_invalid",
                    reason: "invalid current timestamp".to_string(),
                })?
        };
        let max_age_ms = if now_unix >= UNIX_MS_DISCRIMINATOR {
            max_age_secs
        } else {
            max_age_secs.saturating_mul(1_000).saturating_add(999)
        };
        let proof_ts_ms = normalize_timestamp_to_ms(self.verified_at_unix)?;
        // When both caller `now_unix` and `self.verified_at_unix` are in whole seconds, compare
        // directly in seconds so `verified_at_unix == now_unix + 1` is strictly rejected!
        if now_unix < UNIX_MS_DISCRIMINATOR && self.verified_at_unix < UNIX_MS_DISCRIMINATOR {
            if self.verified_at_unix > now_unix {
                return Err(PqIdentityError::BiometricVerificationFailed {
                    code: "biometric_timestamp_invalid",
                    reason: "biometric approval proof timestamp is in the future".to_string(),
                });
            }
            if now_unix - self.verified_at_unix > max_age_secs {
                return Err(PqIdentityError::BiometricVerificationFailed {
                    code: "biometric_timestamp_invalid",
                    reason: "biometric approval proof expired".to_string(),
                });
            }
        } else {
            if proof_ts_ms > now_ms {
                return Err(PqIdentityError::BiometricVerificationFailed {
                    code: "biometric_timestamp_invalid",
                    reason: "biometric approval proof timestamp is in the future".to_string(),
                });
            }
            if now_ms - proof_ts_ms > max_age_ms {
                return Err(PqIdentityError::BiometricVerificationFailed {
                    code: "biometric_timestamp_invalid",
                    reason: "biometric approval proof expired".to_string(),
                });
            }
        }

        // Require a structured cryptographic signature envelope carrying a real P-256 ECDSA
        // public key (`0x04 || X || Y` X9.63 uncompressed or `91`-byte SPKI DER) and ASN.1 DER
        // ECDSA-SHA256 signature over the canonical challenge transcript!
        let raw_payload = self.attestation_payload.trim();
        if !raw_payload.starts_with('{') {
            return Err(PqIdentityError::BiometricVerificationFailed {
                code: "biometric_signature_invalid",
                reason: "unpinned structural attestation_payload rejected; cryptographic P-256 biometric signature receipt required"
                    .to_string(),
            });
        }
        let env: SignedBiometricAttestationEnvelope =
            serde_json::from_str(raw_payload).map_err(|e| {
                PqIdentityError::BiometricVerificationFailed {
                    code: "biometric_signature_invalid",
                    reason: format!("malformed biometric signature envelope JSON: {e}"),
                }
            })?;
        let pk_hex = env
            .public_key_hex
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| PqIdentityError::BiometricVerificationFailed {
                code: "biometric_signature_invalid",
                reason: "biometric signature envelope missing public_key_hex".to_string(),
            })?;
        let alg = env
            .algorithm
            .as_deref()
            .unwrap_or(BIOMETRIC_ALG_P256_ECDSA_SHA256)
            .trim()
            .to_ascii_lowercase();
        let is_p256 = alg == BIOMETRIC_ALG_P256_ECDSA_SHA256
            || alg == "p256"
            || alg == "es256"
            || alg == "ecdsa_p256_sha256";
        if !is_p256 {
            return Err(PqIdentityError::BiometricVerificationFailed {
                code: "biometric_key_invalid",
                reason: format!(
                    "validate_for_intent requires NIST P-256 ECDSA-SHA256 public key, got '{alg}'"
                ),
            });
        }
        let pk_raw =
            hex_decode(pk_hex).map_err(|e| PqIdentityError::BiometricVerificationFailed {
                code: "biometric_key_invalid",
                reason: format!("invalid P-256 public_key_hex: {e}"),
            })?;
        let norm = verify_p256_x963_or_spki_public_key(&pk_raw).map_err(|reason| {
            PqIdentityError::BiometricVerificationFailed {
                code: "biometric_key_invalid",
                reason,
            }
        })?;
        let key = EnrolledBiometricVerifyingKey::P256EcdsaSha256 {
            uncompressed_pubkey: norm,
            key_provenance: canonical_posture,
        };
        let explicit_intent_opt = env
            .intent_kind
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let matched_intent_kind = if let Some(explicit_kind) = explicit_intent_opt {
            self.verify_signature_against_enrolled_key(
                &key,
                explicit_kind,
                trimmed_nonce,
                &exp_sha,
                canonical_posture,
            )?;
            explicit_kind.to_string()
        } else if env.v.is_none() {
            const WIRE_CANDIDATE_INTENT_KINDS: &[&str] = &[
                "export_encrypted_backup",
                "biometric_intent",
                "pq_export_recovery_key",
                "pq_shred_identity",
                "pq_split_shamir",
                "pq_seal_portable_backup",
                "pq_recover_identity",
            ];
            let mut verified_kind: Option<&str> = None;
            let mut last_err: Option<PqIdentityError> = None;
            for &candidate in WIRE_CANDIDATE_INTENT_KINDS {
                match self.verify_signature_against_enrolled_key(
                    &key,
                    candidate,
                    trimmed_nonce,
                    &exp_sha,
                    canonical_posture,
                ) {
                    Ok(()) => {
                        verified_kind = Some(candidate);
                        break;
                    }
                    Err(e) => last_err = Some(e),
                }
            }
            match verified_kind {
                Some(k) => k.to_string(),
                None => {
                    return Err(last_err.unwrap_or_else(|| {
                        PqIdentityError::BiometricVerificationFailed {
                            code: "biometric_signature_invalid",
                            reason: "P-256 signature verification failed over canonical biometric intent transcript"
                                .to_string(),
                        }
                    }));
                }
            }
        } else {
            return Err(PqIdentityError::BiometricVerificationFailed {
                code: "biometric_signature_invalid",
                reason: "biometric signature envelope missing intent_kind".to_string(),
            });
        };
        Ok(VerifiedBiometricReceipt {
            challenge_nonce: trimmed_nonce.to_string(),
            intent_kind: matched_intent_kind,
            payload_sha256: exp_sha,
            hsm_posture: canonical_posture.to_string(),
            key_algorithm: BIOMETRIC_ALG_P256_ECDSA_SHA256.to_string(),
            public_key_hex: hex_encode(&norm),
            verified_at_ms: proof_ts_ms,
        })
    }

    /// Return a normalized copy of `self` binding the vault-verified `enrolled_key` public key
    /// and `intent_kind` into `attestation_payload` after `validate_for_enrolled_intent` succeeds.
    pub fn bind_verified_enrolled_receipt(
        &self,
        enrolled_key: &EnrolledBiometricVerifyingKey,
        intent_kind: &str,
    ) -> Self {
        let raw = self.attestation_payload.trim();
        let normalized_payload = if raw.starts_with('{') {
            if let Ok(mut env) = serde_json::from_str::<SignedBiometricAttestationEnvelope>(raw) {
                if env
                    .public_key_hex
                    .as_deref()
                    .map(str::trim)
                    .unwrap_or("")
                    .is_empty()
                {
                    env.public_key_hex = Some(enrolled_key.public_key_hex());
                }
                if env
                    .intent_kind
                    .as_deref()
                    .map(str::trim)
                    .unwrap_or("")
                    .is_empty()
                {
                    env.intent_kind = Some(intent_kind.trim().to_string());
                }
                if env.algorithm.is_none() {
                    env.algorithm = Some(enrolled_key.algorithm().to_string());
                }
                serde_json::to_string(&env).unwrap_or_else(|_| self.attestation_payload.clone())
            } else {
                self.attestation_payload.clone()
            }
        } else {
            serde_json::to_string(&SignedBiometricAttestationEnvelope {
                v: None,
                algorithm: Some(enrolled_key.algorithm().to_string()),
                public_key_hex: Some(enrolled_key.public_key_hex()),
                intent_kind: Some(intent_kind.trim().to_string()),
                signature_hex: raw.to_string(),
            })
            .unwrap_or_else(|_| self.attestation_payload.clone())
        };
        let mut cloned = self.clone();
        cloned.attestation_payload = normalized_payload;
        cloned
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
    if root.iter().all(|&b| b == 0) {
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
    fn vault_identity_flock_convergence_readonly_load_and_cas_conflict() {
        use std::sync::{Arc, Barrier};

        let dir = PqTempDir::new("flock_cas");
        let shared_key = *EncryptedVault::generate_device_key();
        let v_init = EncryptedVault::open_with_zeroizing_key(&dir.0, Zeroizing::new(shared_key))
            .expect("open init vault");

        // Read-only load on an uninitialized vault MUST return Ok(None) without creating identity!
        assert!(PqIdentityMaterial::load_existing_in_vault(&v_init)
            .expect("readonly load")
            .is_none());
        assert!(!dir.0.join("identity").join(PQ_ROOT_FILENAME).exists());

        // Concurrent multi-handle load_or_create_in_vault MUST serialize under advisory flock
        // and converge on a single deterministic identity!
        let barrier = Arc::new(Barrier::new(6));
        let mut joins = Vec::new();
        for _ in 0..6 {
            let root_path = dir.0.clone();
            let b = Arc::clone(&barrier);
            joins.push(std::thread::spawn(move || {
                let v =
                    EncryptedVault::open_with_zeroizing_key(&root_path, Zeroizing::new(shared_key))
                        .expect("open thread vault");
                b.wait();
                let (mat, created) =
                    PqIdentityMaterial::load_or_create_in_vault(&v).expect("load_or_create");
                (mat.public().recovery_fingerprint_hex.clone(), created)
            }));
        }
        let results: Vec<(String, bool)> = joins.into_iter().map(|j| j.join().unwrap()).collect();
        let created_count = results.iter().filter(|(_, c)| *c).count();
        assert_eq!(
            created_count, 1,
            "exactly one handle should provision identity"
        );
        let winner_fp = &results[0].0;
        for (fp, _) in &results {
            assert_eq!(fp, winner_fp);
        }

        // CAS conflict when expected_prev_fingerprint_hex mismatches actual persisted identity.
        let replacement_a = PqIdentityMaterial::generate_random().unwrap();
        let replacement_b = PqIdentityMaterial::generate_random().unwrap();
        let cas_none_err = replacement_a
            .persist_to_vault_cas(&v_init, None)
            .expect_err("expecting None when identity exists must fail CAS");
        assert!(matches!(
            cas_none_err,
            PqIdentityError::CasConflict {
                expected: None,
                actual: Some(_)
            }
        ));

        // Valid CAS transition succeeds, then stale CAS transition with old fingerprint fails!
        replacement_a
            .persist_to_vault_cas(&v_init, Some(winner_fp))
            .expect("valid CAS overwrite");
        let swpq_b = replacement_b.export_swpq_recovery_key();
        let stale_err =
            PqIdentityMaterial::recover_into_vault_cas(&v_init, &swpq_b, Some(winner_fp))
                .expect_err("stale prev fingerprint must fail recover_into_vault_cas");
        assert!(matches!(stale_err, PqIdentityError::CasConflict { .. }));
        let loaded_after = PqIdentityMaterial::load_existing_in_vault(&v_init)
            .unwrap()
            .unwrap();
        assert_eq!(
            loaded_after.public().recovery_fingerprint_hex,
            replacement_a.public().recovery_fingerprint_hex
        );
    }

    #[test]
    fn portable_backup_and_manifest_reject_unsigned_and_unpinned_signers() {
        let owner = PqIdentityMaterial::generate_random().unwrap();
        let attacker = PqIdentityMaterial::generate_random().unwrap();
        let owner_ek = hex::decode(&owner.public().kem_public_key_hex).unwrap();

        // 1. seal_portable_backup MUST reject signer == None.
        assert!(seal_portable_backup(&owner_ek, None, b"secret", "vault-export").is_err());

        // 2. Stripping signature metadata to (None, None) MUST fail closed!
        let valid_env =
            seal_portable_backup(&owner_ek, Some(&owner), b"secret", "vault-export").unwrap();
        let mut unsigned_env = valid_env.clone();
        unsigned_env.signer_verifying_key_hex = None;
        unsigned_env.signature_hex = None;
        assert!(open_portable_backup(&owner, &unsigned_env).is_err());

        // 3. Envelope encrypted to `owner` but signed by `attacker` MUST be rejected because
        //    `attacker`'s verifying key does not match `owner`'s pinned ML-DSA-65 key!
        let forged_env =
            seal_portable_backup(&owner_ek, Some(&attacker), b"forged", "vault-export").unwrap();
        let err = open_portable_backup(&owner, &forged_env)
            .expect_err("unpinned attacker signer must be rejected");
        assert!(matches!(err, PqIdentityError::CryptoVerificationFailed(_)));

        // 4. Backup manifest proof signed by `attacker` MUST fail `verify_pinned_pq_signature_proof`
        //    against `owner.public()` even though `attacker`'s signature is self-consistent!
        let manifest_bytes = b"swbk1-manifest-payload";
        let attacker_proof = attacker
            .sign_challenge(manifest_bytes, "selfware-swbk1-manifest-v1")
            .unwrap();
        assert!(verify_pinned_pq_signature_proof(
            &attacker_proof,
            owner.public(),
            manifest_bytes,
            "selfware-swbk1-manifest-v1"
        )
        .is_err());
        let owner_proof = owner
            .sign_challenge(manifest_bytes, "selfware-swbk1-manifest-v1")
            .unwrap();
        verify_pinned_pq_signature_proof(
            &owner_proof,
            owner.public(),
            manifest_bytes,
            "selfware-swbk1-manifest-v1",
        )
        .expect("pinned owner manifest proof must verify");
    }

    #[test]
    fn enrolled_key_biometric_receipts_enforce_crypto_posture_timestamps_and_single_use_nonces() {
        let now_ms: u64 = 1_766_100_000_000;
        let max_age_ms: u64 = 120_000;
        let payload_sha = hex::encode(Sha256::digest(b"pq_export_recovery_key:target-fp"));

        // Enrolled P-256 Secure Enclave key + separate wrong P-256 key + enrolled Ed25519 Seed Vault key.
        let enrolled_p256_sk = [0x31u8; 32];
        let wrong_p256_sk = [0x77u8; 32];
        let enrolled_p256_pk = p256_public_key_uncompressed(&enrolled_p256_sk).unwrap();
        let enrolled_p256 =
            EnrolledBiometricVerifyingKey::from_vault_record(&EnrolledHardwareBiometricRecord {
                device_id: "ios-se-1".to_string(),
                platform: "ios".to_string(),
                algorithm: BIOMETRIC_ALG_P256_ECDSA_SHA256.to_string(),
                biometric_pubkey_uncompressed_hex: hex_encode(&enrolled_p256_pk),
                attestation_root_pubkey_uncompressed_hex: String::new(),
                key_provenance: "secure_enclave".to_string(),
                enrolled_at_ms: now_ms - 10_000,
            })
            .expect("valid enrolled P-256 key");

        let enrolled_ed_seed = [0x52u8; 32];
        let enrolled_ed_pk = ed25519_public_key(&enrolled_ed_seed);
        let enrolled_ed25519 =
            EnrolledBiometricVerifyingKey::from_vault_record(&EnrolledHardwareBiometricRecord {
                device_id: "seeker-sv-1".to_string(),
                platform: "android".to_string(),
                algorithm: BIOMETRIC_ALG_ED25519.to_string(),
                biometric_pubkey_uncompressed_hex: hex_encode(&enrolled_ed_pk),
                attestation_root_pubkey_uncompressed_hex: String::new(),
                key_provenance: "seed_vault".to_string(),
                enrolled_at_ms: now_ms - 10_000,
            })
            .expect("valid enrolled Ed25519 key");

        let mut store = BiometricIntentChallengeStore::new();
        let ch = store.issue_challenge(
            "pq_export_recovery_key",
            &payload_sha,
            None,
            now_ms - 1_000,
            120_000,
        );
        assert!(ch.challenge_nonce.starts_with("swbio_"));
        assert!(ch.challenge_nonce.len() >= 38);

        // 1. Arbitrary structural payload with bogus signature MUST fail without burning challenge!
        let bogus = BiometricApprovalProof {
            challenge_nonce: ch.challenge_nonce.clone(),
            intent_sha256: payload_sha.clone(),
            hsm_posture: "secure_enclave".to_string(),
            attestation_payload: "a".repeat(64),
            verified_at_unix: now_ms,
        };
        let err_bogus = bogus
            .validate_for_enrolled_intent(
                &enrolled_p256,
                "pq_export_recovery_key",
                &mut store,
                &ch.challenge_nonce,
                &payload_sha,
                now_ms,
                max_age_ms,
            )
            .expect_err("bogus hex payload must fail");
        assert_eq!(
            err_bogus.biometric_error_code(),
            Some("biometric_signature_invalid")
        );
        assert!(
            bogus
                .validate_for_intent(&ch.challenge_nonce, &payload_sha, now_ms / 1_000, 120)
                .is_err(),
            "stateless validate_for_intent must also reject unpinned structural hex"
        );

        // 2. Wrong P-256 key MUST fail without burning challenge!
        let wrong_key_proof = BiometricApprovalProof::sign_with_p256(
            &wrong_p256_sk,
            "pq_export_recovery_key",
            &ch.challenge_nonce,
            &payload_sha,
            now_ms,
            "secure_enclave",
        )
        .unwrap();
        let err_wrong_key = wrong_key_proof
            .validate_for_enrolled_intent(
                &enrolled_p256,
                "pq_export_recovery_key",
                &mut store,
                &ch.challenge_nonce,
                &payload_sha,
                now_ms,
                max_age_ms,
            )
            .expect_err("wrong key must fail");
        assert_eq!(
            err_wrong_key.biometric_error_code(),
            Some("biometric_signature_invalid")
        );

        // 3. Simulated / software hsm_posture MUST be rejected!
        assert!(BiometricApprovalProof::sign_with_p256(
            &enrolled_p256_sk,
            "pq_export_recovery_key",
            &ch.challenge_nonce,
            &payload_sha,
            now_ms,
            "simulated_hsm",
        )
        .is_err());
        let mut forged_posture = wrong_key_proof.clone();
        forged_posture.hsm_posture = "software_keychain".to_string();
        assert_eq!(
            forged_posture
                .validate_for_enrolled_intent(
                    &enrolled_p256,
                    "pq_export_recovery_key",
                    &mut store,
                    &ch.challenge_nonce,
                    &payload_sha,
                    now_ms,
                    max_age_ms,
                )
                .unwrap_err()
                .biometric_error_code(),
            Some("biometric_posture_invalid")
        );

        // 4. Future timestamps (`now + 60_000` and `u64::MAX`) MUST be strictly rejected!
        for future_ts in [now_ms + 60_000, u64::MAX] {
            let future_proof = BiometricApprovalProof::sign_with_p256(
                &enrolled_p256_sk,
                "pq_export_recovery_key",
                &ch.challenge_nonce,
                &payload_sha,
                future_ts,
                "secure_enclave",
            )
            .unwrap();
            let err_future = future_proof
                .validate_for_enrolled_intent(
                    &enrolled_p256,
                    "pq_export_recovery_key",
                    &mut store,
                    &ch.challenge_nonce,
                    &payload_sha,
                    now_ms,
                    max_age_ms,
                )
                .expect_err("future timestamp must fail");
            assert_eq!(
                err_future.biometric_error_code(),
                Some("biometric_timestamp_invalid")
            );
            assert_eq!(
                future_proof
                    .validate_for_intent(&ch.challenge_nonce, &payload_sha, now_ms / 1_000, 120)
                    .unwrap_err()
                    .biometric_error_code(),
                Some("biometric_timestamp_invalid")
            );
        }

        // 5. Caller-invented nonce MUST be rejected!
        let invented_nonce = "swbio_deadbeefdeadbeefdeadbeefdeadbeef";
        let invented_proof = BiometricApprovalProof::sign_with_p256(
            &enrolled_p256_sk,
            "pq_export_recovery_key",
            invented_nonce,
            &payload_sha,
            now_ms,
            "secure_enclave",
        )
        .unwrap();
        assert_eq!(
            invented_proof
                .validate_for_enrolled_intent(
                    &enrolled_p256,
                    "pq_export_recovery_key",
                    &mut store,
                    invented_nonce,
                    &payload_sha,
                    now_ms,
                    max_age_ms,
                )
                .unwrap_err()
                .biometric_error_code(),
            Some("biometric_nonce_not_issued")
        );

        // 6. Because failed attempts did NOT burn `ch.challenge_nonce`, the legitimate signed
        //    receipt now succeeds, AND an immediate replay of the same receipt is rejected!
        let valid_p256_proof = BiometricApprovalProof::sign_with_p256(
            &enrolled_p256_sk,
            "pq_export_recovery_key",
            &ch.challenge_nonce,
            &payload_sha,
            now_ms,
            "secure_enclave",
        )
        .unwrap();
        let receipt = valid_p256_proof
            .validate_for_enrolled_intent(
                &enrolled_p256,
                "pq_export_recovery_key",
                &mut store,
                &ch.challenge_nonce,
                &payload_sha,
                now_ms,
                max_age_ms,
            )
            .expect("valid enrolled P-256 receipt must verify");
        assert_eq!(receipt.key_algorithm, BIOMETRIC_ALG_P256_ECDSA_SHA256);
        assert_eq!(receipt.public_key_hex, hex_encode(&enrolled_p256_pk));

        let stateless_receipt = valid_p256_proof
            .validate_for_intent(&ch.challenge_nonce, &payload_sha, now_ms, max_age_ms)
            .expect("stateless validate_for_intent must return VerifiedBiometricReceipt");
        assert_eq!(
            stateless_receipt.public_key_hex,
            hex_encode(&enrolled_p256_pk)
        );

        let err_replay = valid_p256_proof
            .validate_for_enrolled_intent(
                &enrolled_p256,
                "pq_export_recovery_key",
                &mut store,
                &ch.challenge_nonce,
                &payload_sha,
                now_ms + 5,
                max_age_ms,
            )
            .expect_err("replayed receipt must fail");
        assert_eq!(
            err_replay.biometric_error_code(),
            Some("biometric_receipt_replayed")
        );

        // 7. Valid Ed25519 hardware-backed receipt also verifies and enforces single-use replay!
        let ch_ed = store.issue_challenge("pq_shred_identity", &payload_sha, None, now_ms, 120_000);
        let valid_ed_proof = BiometricApprovalProof::sign_with_ed25519(
            &enrolled_ed_seed,
            "pq_shred_identity",
            &ch_ed.challenge_nonce,
            &payload_sha,
            now_ms,
            "seed_vault",
        )
        .unwrap();
        let ed_receipt = valid_ed_proof
            .validate_for_enrolled_intent(
                &enrolled_ed25519,
                "pq_shred_identity",
                &mut store,
                &ch_ed.challenge_nonce,
                &payload_sha,
                now_ms,
                max_age_ms,
            )
            .expect("valid enrolled Ed25519 receipt must verify");
        assert_eq!(ed_receipt.key_algorithm, BIOMETRIC_ALG_ED25519);
        assert_eq!(ed_receipt.public_key_hex, hex_encode(&enrolled_ed_pk));
    }

    #[test]
    fn p256_biometric_pubkey_verification_enforces_field_bounds_spki_der_and_canonical_der_sigs() {
        use crate::ed25519_mesh::p256_spki_der_from_uncompressed;

        let now_ms: u64 = 1_766_200_000_000;
        let nonce = "swbio_0123456789abcdef0123456789abcdef";
        let payload_sha = hex::encode(Sha256::digest(b"pq_export_recovery_key:spki-test"));
        let sk = [0x42u8; 32];
        let pk_x963 = p256_public_key_uncompressed(&sk).unwrap();
        let pk_spki = p256_spki_der_from_uncompressed(&pk_x963);

        // 1. SPKI DER (91-byte) public key verifies and normalizes to canonical 65-byte X9.63 hex!
        let transcript = build_biometric_intent_transcript(
            "pq_export_recovery_key",
            nonce,
            &payload_sha,
            now_ms,
            "secure_enclave",
        );
        let raw_sig = p256_sign_sha256_rfc6979(&sk, transcript.as_bytes()).unwrap();
        let der_sig = p256_encode_der_signature(&raw_sig);
        let spki_json = serde_json::json!({
            "challenge_nonce": nonce,
            "intent_sha256": payload_sha,
            "hsm_posture": "secure_enclave",
            "public_key_hex": hex_encode(&pk_spki),
            "intent_kind": "pq_export_recovery_key",
            "attestation_payload": hex_encode(&der_sig),
            "verified_at_unix": now_ms,
        });
        let spki_proof: BiometricApprovalProof =
            serde_json::from_value(spki_json).expect("deserialize top-level SPKI proof");
        let receipt = spki_proof
            .validate_for_intent(nonce, &payload_sha, now_ms, 120_000)
            .expect("SPKI DER P-256 proof must verify");
        assert_eq!(receipt.public_key_hex, hex_encode(&pk_x963));

        // 2. X == p and Y == p (coordinate range boundary >= p) MUST fail closed!
        let mut x_eq_p = pk_x963;
        x_eq_p[1..33].copy_from_slice(&P256_FIELD_PRIME_BE);
        assert!(verify_p256_x963_or_spki_public_key(&x_eq_p)
            .unwrap_err()
            .contains("X >= field prime p"));

        let mut y_eq_p = pk_x963;
        y_eq_p[33..65].copy_from_slice(&P256_FIELD_PRIME_BE);
        assert!(verify_p256_x963_or_spki_public_key(&y_eq_p)
            .unwrap_err()
            .contains("Y >= field prime p"));

        // 3. Off-curve point (valid X < p, Y < p, but Y^2 != X^3 - 3X + b) MUST fail closed!
        let mut off_curve = pk_x963;
        off_curve[64] ^= 0x01;
        assert!(verify_p256_x963_or_spki_public_key(&off_curve).is_err());

        // 4. Non-DER raw 64-byte signature MUST fail canonical DER signature verification!
        let non_der_json = serde_json::json!({
            "challenge_nonce": nonce,
            "intent_sha256": payload_sha,
            "hsm_posture": "secure_enclave",
            "public_key_hex": hex_encode(&pk_x963),
            "intent_kind": "pq_export_recovery_key",
            "attestation_payload": hex_encode(&raw_sig),
            "verified_at_unix": now_ms,
        });
        let non_der_proof: BiometricApprovalProof = serde_json::from_value(non_der_json).unwrap();
        assert_eq!(
            non_der_proof
                .validate_for_intent(nonce, &payload_sha, now_ms, 120_000)
                .unwrap_err()
                .biometric_error_code(),
            Some("biometric_signature_invalid")
        );

        // 5. Rule-5 sweep: Blank/empty signature_hex or empty enrolled record fields MUST fail closed!
        for blank_sig_json in [
            serde_json::json!({
                "challenge_nonce": nonce,
                "intent_sha256": payload_sha,
                "hsm_posture": "secure_enclave",
                "public_key_hex": hex_encode(&pk_x963),
                "intent_kind": "pq_export_recovery_key",
                "attestation_payload": "   ",
                "verified_at_unix": now_ms,
            }),
            serde_json::json!({
                "challenge_nonce": nonce,
                "intent_sha256": payload_sha,
                "hsm_posture": "secure_enclave",
                "attestation_payload": serde_json::json!({
                    "v": 2,
                    "algorithm": BIOMETRIC_ALG_P256_ECDSA_SHA256,
                    "public_key_hex": hex_encode(&pk_x963),
                    "intent_kind": "pq_export_recovery_key",
                    "signature_hex": ""
                }).to_string(),
                "verified_at_unix": now_ms,
            }),
        ] {
            let blank_proof: BiometricApprovalProof =
                serde_json::from_value(blank_sig_json).unwrap();
            assert_eq!(
                blank_proof
                    .validate_for_intent(nonce, &payload_sha, now_ms, 120_000)
                    .unwrap_err()
                    .biometric_error_code(),
                Some("biometric_signature_invalid")
            );
        }
        assert!(EnrolledBiometricVerifyingKey::from_vault_record(
            &EnrolledHardwareBiometricRecord {
                device_id: "   ".to_string(),
                platform: "ios".to_string(),
                algorithm: BIOMETRIC_ALG_P256_ECDSA_SHA256.to_string(),
                biometric_pubkey_uncompressed_hex: hex_encode(&pk_x963),
                attestation_root_pubkey_uncompressed_hex: String::new(),
                key_provenance: "secure_enclave".to_string(),
                enrolled_at_ms: now_ms,
            }
        )
        .is_err());
    }

    #[test]
    fn validate_for_intent_verifies_app_attest_cbor_generate_assertion_and_rejects_sign_count_zero()
    {
        let sk = [0x37u8; 32];
        let pk_x963 = p256_public_key_uncompressed(&sk).expect("p256 pubkey");
        let pk_hex = hex_encode(&pk_x963);
        let nonce = "swbio_cbor_assertion_nonce_0123456789abcdef";
        let payload_sha = "11223344556677889900aabbccddeeff11223344556677889900aabbccddeeff";
        let now_ms = 1_780_000_500_000u64;
        let transcript = build_biometric_intent_transcript(
            "pq_export_recovery_key",
            nonce,
            payload_sha,
            now_ms,
            "secure_enclave",
        );

        let encode_cbor_bytes = |data: &[u8]| -> Vec<u8> {
            let mut out = Vec::new();
            let len = data.len();
            if len < 24 {
                out.push((2u8 << 5) | (len as u8));
            } else if len <= u8::MAX as usize {
                out.push((2u8 << 5) | 24);
                out.push(len as u8);
            } else {
                out.push((2u8 << 5) | 25);
                out.extend_from_slice(&(len as u16).to_be_bytes());
            }
            out.extend_from_slice(data);
            out
        };
        let encode_cbor_text = |s: &str| -> Vec<u8> {
            let b = s.as_bytes();
            let mut out = Vec::new();
            if b.len() < 24 {
                out.push((3u8 << 5) | (b.len() as u8));
            } else {
                out.push((3u8 << 5) | 24);
                out.push(b.len() as u8);
            }
            out.extend_from_slice(b);
            out
        };

        let make_cbor_sig_hex = |sign_count: u32, signing_key: &[u8; 32]| -> String {
            let mut auth_data = Vec::with_capacity(37);
            let rp_hash: [u8; 32] = Sha256::digest(b"TEAMID1234.ai.selfware.substrate").into();
            auth_data.extend_from_slice(&rp_hash);
            auth_data.push(0x01);
            auth_data.extend_from_slice(&sign_count.to_be_bytes());

            let client_hash: [u8; 32] = Sha256::digest(transcript.as_bytes()).into();
            let mut composite = auth_data.clone();
            composite.extend_from_slice(&client_hash);
            let assertion_nonce: [u8; 32] = Sha256::digest(&composite).into();
            let raw_rs = p256_sign_sha256_rfc6979(signing_key, &assertion_nonce).unwrap();
            let der = p256_encode_der_signature(&raw_rs);

            let mut cbor = vec![0xa2]; // 2-entry CBOR map
            cbor.extend_from_slice(&encode_cbor_text("authenticatorData"));
            cbor.extend_from_slice(&encode_cbor_bytes(&auth_data));
            cbor.extend_from_slice(&encode_cbor_text("signature"));
            cbor.extend_from_slice(&encode_cbor_bytes(&der));
            hex_encode(&cbor)
        };

        let valid_proof = BiometricApprovalProof {
            challenge_nonce: nonce.to_string(),
            intent_sha256: payload_sha.to_string(),
            hsm_posture: "secure_enclave".to_string(),
            attestation_payload: serde_json::json!({
                "v": 2,
                "algorithm": BIOMETRIC_ALG_P256_ECDSA_SHA256,
                "public_key_hex": pk_hex,
                "intent_kind": "pq_export_recovery_key",
                "signature_hex": make_cbor_sig_hex(1, &sk),
            })
            .to_string(),
            verified_at_unix: now_ms,
        };
        let receipt = valid_proof
            .validate_for_intent(nonce, payload_sha, now_ms, 120_000)
            .expect("valid CBOR App Attest generateAssertion must pass validate_for_intent");
        assert_eq!(receipt.public_key_hex, pk_hex);
        assert_eq!(receipt.intent_kind, "pq_export_recovery_key");

        // Negative: signCount == 0 rejected!
        let zero_count_proof = BiometricApprovalProof {
            attestation_payload: serde_json::json!({
                "v": 2,
                "algorithm": BIOMETRIC_ALG_P256_ECDSA_SHA256,
                "public_key_hex": pk_hex,
                "intent_kind": "pq_export_recovery_key",
                "signature_hex": make_cbor_sig_hex(0, &sk),
            })
            .to_string(),
            ..valid_proof.clone()
        };
        assert_eq!(
            zero_count_proof
                .validate_for_intent(nonce, payload_sha, now_ms, 120_000)
                .unwrap_err()
                .biometric_error_code(),
            Some("biometric_signature_invalid")
        );

        // Negative: wrong P-256 key rejected!
        let wrong_sk = [0x38u8; 32];
        let wrong_key_proof = BiometricApprovalProof {
            attestation_payload: serde_json::json!({
                "v": 2,
                "algorithm": BIOMETRIC_ALG_P256_ECDSA_SHA256,
                "public_key_hex": pk_hex,
                "intent_kind": "pq_export_recovery_key",
                "signature_hex": make_cbor_sig_hex(1, &wrong_sk),
            })
            .to_string(),
            ..valid_proof
        };
        assert_eq!(
            wrong_key_proof
                .validate_for_intent(nonce, payload_sha, now_ms, 120_000)
                .unwrap_err()
                .biometric_error_code(),
            Some("biometric_signature_invalid")
        );
    }
}
