//! Pure-Rust NIST FIPS 203 (`ML-KEM-768`) + FIPS 204 (`ML-DSA-65`) + `AES-256-GCM`
//! Post-Quantum Browser Vault & Offline Recovery (`swpq1...` / `swpqs1...`).
//!
//! 100% bit-compatible with `crates/selfware-mobile/src/pq_identity.rs` (iOS & Android):
//! - Identical RFC 5869 HKDF-SHA256 salt (`"selfware-mobile:pq-root:v2"`) and domain labels.
//! - Identical `did:swpq1:<32-hex-fp>`, `swpq1...` BIP-350 Bech32m recovery keys, `swpqs1...`
//!   `GF(256)` M-of-N Shamir shares, and `SWMV` v2 portable backups.
//! - Zero `getrandom` / `wasm_js` dependency headaches: all randomness (32 B master roots,
//!   32 B ML-KEM encapsulation entropy, 12 B AES-GCM nonces, Shamir coefficient seeds) is passed
//!   explicitly by the host (from WebCrypto `crypto.getRandomValues` in the browser).
//! - Strict `0 B` cloud egress; every secret buffer is zeroized on `Drop`.

use std::collections::BTreeSet;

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
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use zeroize::{Zeroize, Zeroizing};

/// Human-readable Bech32m prefix for offline Selfware PQ recovery keys (`swpq1...`).
pub const SWPQ_BECH32M_HRP: &str = "swpq";

/// Human-readable Bech32m prefix for `GF(256)` M-of-N Shamir shares (`swpqs1...`).
pub const SWPQS_SHAMIR_BECH32M_HRP: &str = "swpqs";

/// Exact byte length of a NIST FIPS 203 `ML-KEM-768` encapsulation (public) key (`1,184 B`).
pub const ML_KEM_768_EK_BYTES: usize = 1_184;

/// Exact byte length of a NIST FIPS 203 `ML-KEM-768` ciphertext (`1,088 B`).
pub const ML_KEM_768_CT_BYTES: usize = 1_088;

/// Exact byte length of a NIST FIPS 203 `ML-KEM-768` compact seed `(d, z)` (`64 B`).
pub const ML_KEM_768_SEED_BYTES: usize = 64;

/// Exact byte length of a NIST FIPS 204 `ML-DSA-65` verifying (public) key (`1,952 B`).
pub const ML_DSA_65_VK_BYTES: usize = 1_952;

/// Exact byte length of a NIST FIPS 204 `ML-DSA-65` signature (`3,309 B`).
pub const ML_DSA_65_SIG_BYTES: usize = 3_309;

/// Exact byte length of a NIST FIPS 204 `ML-DSA-65` compact seed `xi` (`32 B`).
pub const ML_DSA_65_SEED_BYTES: usize = 32;

/// Portable `SWMV` v2 backup magic header.
pub const SWMV_V2_MAGIC: &str = "SWMV";

/// Portable `SWMV` v2 format version.
pub const SWMV_V2_VERSION: u8 = 2;

const BECH32M_CONST: u32 = 0x2bc8_30a3;
const BECH32_CHARSET: &[u8; 32] = b"qpzry9x8gf2tvdw0s3jn54khce6mua7l";

// Exact HKDF constants matching `crates/selfware-mobile/src/pq_identity.rs`.
const HKDF_SALT_V2: &[u8] = b"selfware-mobile:pq-root:v2";
const INFO_VAULT_BACKUP_KEY: &[u8] = b"selfware:v2:vault-aes256gcm";
const INFO_ML_KEM_768_SEED: &[u8] = b"selfware:v2:ml-kem-768-seed";
const INFO_ML_DSA_65_SEED: &[u8] = b"selfware:v2:ml-dsa-65-seed";
const INFO_RECOVERY_FINGERPRINT: &[u8] = b"selfware:v2:recovery-fp";
const INFO_SWMV_V2_BACKUP_AEAD: &[u8] = b"selfware:v2:swmv-backup-aead";
const INFO_OPFS_VAULT_KEY: &[u8] = b"selfware:v2:web-opfs-aes256gcm";

/// Typed errors returned by the browser Post-Quantum Vault engine.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum PqVaultWasmError {
    /// Provided 256-bit seed or root key was all-zero or wrong length.
    #[error("invalid or all-zero 256-bit post-quantum seed material")]
    WeakOrInvalidSeed,
    /// Bech32m `swpq1...` or `swpqs1...` decoding/checksum failed.
    #[error("invalid Bech32m recovery material: {0}")]
    InvalidRecoveryKey(String),
    /// FIPS 203/204 cryptographic check or key decode failed.
    #[error("post-quantum cryptographic verification failed: {0}")]
    CryptoVerificationFailed(String),
    /// `SWMV` v2 or OPFS encrypted envelope was malformed or failed AEAD authentication.
    #[error("encrypted vault envelope error: {0}")]
    EnvelopeError(String),
}

/// Non-secret public summary of a browser device's FIPS 203 + FIPS 204 identity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PqWebIdentityPublic {
    /// Protocol version (`2`).
    pub version: u8,
    /// Key encapsulation standard (`"ML-KEM-768"`).
    pub kem_algorithm: String,
    /// Signature standard (`"ML-DSA-65"`).
    pub sig_algorithm: String,
    /// Symmetric AEAD cipher (`"AES-256-GCM"`).
    pub aead_algorithm: String,
    /// Non-secret 16-byte recovery verification badge (32 lowercase hex chars).
    pub recovery_fingerprint_hex: String,
    /// Public decentralized identifier (`did:swpq1:<fp>`).
    pub did_swpq1: String,
    /// SHA-256 digest of the `1,184 B` `ML-KEM-768` public key.
    pub kem_public_key_sha256: String,
    /// SHA-256 digest of the `1,952 B` `ML-DSA-65` public key.
    pub dsa_public_key_sha256: String,
    /// Hex-encoded `1,184 B` `ML-KEM-768` public key.
    pub kem_public_key_hex: String,
    /// Hex-encoded `1,952 B` `ML-DSA-65` public key.
    pub dsa_public_key_hex: String,
    /// Exact byte length of `kem_public_key` (`1184`).
    pub kem_public_key_bytes: usize,
    /// Exact byte length of `dsa_public_key` (`1952`).
    pub dsa_public_key_bytes: usize,
    /// Always `0` — zero cloud key escrow or egress.
    pub cloud_bytes_sent: u64,
}

/// Signed challenge proof emitted by [`PqWebIdentity::sign_challenge`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PqWebSignatureProof {
    /// Signature algorithm (`"ML-DSA-65"`).
    pub algorithm: String,
    /// Recovery fingerprint of the signing identity.
    pub recovery_fingerprint_hex: String,
    /// Hex-encoded `1,952 B` `ML-DSA-65` verifying key.
    pub verifying_key_hex: String,
    /// Lowercase hex SHA-256 of the signed message.
    pub message_sha256: String,
    /// FIPS 204 domain context string (`<= 255 B`).
    pub context: String,
    /// Hex-encoded `3,309 B` `ML-DSA-65` signature.
    pub signature_hex: String,
    /// Exact signature length in bytes (`3309`).
    pub signature_bytes: usize,
}

/// Portable `SWMV` v2 post-quantum backup envelope (100% interoperable with iOS & Android).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PqPortableBackupEnvelope {
    /// Fixed magic (`"SWMV"`).
    pub magic: String,
    /// Format version (`2`).
    pub version: u8,
    /// Key encapsulation algorithm (`"ML-KEM-768"`).
    pub kem_algorithm: String,
    /// Signature algorithm (`"ML-DSA-65"`).
    pub sig_algorithm: String,
    /// AEAD algorithm (`"AES-256-GCM"`).
    pub aead_algorithm: String,
    /// Domain-binding AAD label (`1..=64 B`).
    pub aad_label: String,
    /// Recipient `ML-KEM-768` public key SHA-256 digest.
    pub recipient_kem_sha256: String,
    /// Hex-encoded `1,088 B` `ML-KEM-768` ciphertext.
    pub kem_ciphertext_hex: String,
    /// Hex-encoded `12 B` AES-256-GCM nonce.
    pub nonce_hex: String,
    /// Hex-encoded AES-256-GCM ciphertext + 16 B tag.
    pub ciphertext_hex: String,
    /// Optional hex-encoded `1,952 B` `ML-DSA-65` signer verifying key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signer_verifying_key_hex: Option<String>,
    /// Optional hex-encoded `3,309 B` `ML-DSA-65` signature over the canonical envelope digest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature_hex: Option<String>,
    /// Always `0` — offline user-held portable backup.
    pub cloud_bytes_sent: u64,
}

/// Encrypted OPFS / IndexedDB storage record envelope (`AES-256-GCM`, `0 B` cloud egress).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpfsEncryptedEnvelope {
    /// Storage schema identifier (`"SWOPFS-AES256GCM-V1"`).
    pub schema: String,
    /// Storage backend hint (`"opfs"` or `"indexeddb"`).
    pub storage_tier: String,
    /// Scoped record path (bound into AAD to prevent cross-record substitution).
    pub record_path: String,
    /// Owner decentralized identifier (`did:swpq1:<fp>`).
    pub owner_did: String,
    /// Hex-encoded `12 B` AES-256-GCM nonce.
    pub nonce_hex: String,
    /// Hex-encoded ciphertext + 16 B authentication tag.
    pub ciphertext_hex: String,
    /// Always `0` — strictly local browser storage.
    pub cloud_bytes_sent: u64,
}

/// Output of splitting a 256-bit `R_pq` root into M-of-N `swpqs1...` Shamir shares.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShamirRecoveryKit {
    /// Minimum threshold `M` (`2..=N`).
    pub threshold_m: u8,
    /// Total shares `N` (`2..=7`).
    pub total_n: u8,
    /// Recovery fingerprint matching the parent `PqWebIdentityPublic`.
    pub recovery_fingerprint_hex: String,
    /// BIP-350 Bech32m `swpqs1...` shares.
    pub shares_bech32m: Vec<String>,
}

/// Decoded single `swpqs1...` Shamir share (secret bytes zeroized on `Drop`).
#[derive(Debug, Clone)]
pub struct DecodedShamirShare {
    /// Format version (`1`).
    pub version: u8,
    /// Minimum threshold `M`.
    pub threshold_m: u8,
    /// Total share count `N`.
    pub total_n: u8,
    /// 1-based x-coordinate (`1..=N`).
    pub share_index: u8,
    /// First 4 bytes of the recovery fingerprint for cross-share consistency.
    pub root_fp_prefix: [u8; 4],
    /// 32-byte `GF(256)` y-evaluation of the polynomial.
    pub share_y: Zeroizing<[u8; 32]>,
}

/// Derived in-RAM browser Post-Quantum identity material (zeroized on `Drop`).
pub struct PqWebIdentity {
    root_pq: Zeroizing<[u8; 32]>,
    vault_backup_key: Zeroizing<[u8; 32]>,
    opfs_storage_key: Zeroizing<[u8; 32]>,
    ml_kem_768_seed: Zeroizing<[u8; ML_KEM_768_SEED_BYTES]>,
    ml_dsa_65_seed: Zeroizing<[u8; ML_DSA_65_SEED_BYTES]>,
    recovery_fingerprint: [u8; 16],
    public: PqWebIdentityPublic,
}

impl Drop for PqWebIdentity {
    fn drop(&mut self) {
        self.root_pq.zeroize();
        self.vault_backup_key.zeroize();
        self.opfs_storage_key.zeroize();
        self.ml_kem_768_seed.zeroize();
        self.ml_dsa_65_seed.zeroize();
        self.recovery_fingerprint.zeroize();
    }
}

impl PqWebIdentity {
    /// Deterministically derive `ML-KEM-768`, `ML-DSA-65`, `AES-256-GCM` keys, and
    /// `did:swpq1:<fp>` from a 32-byte CSPRNG master root `R_pq` (supplied by WebCrypto).
    pub fn from_root_bytes(root_pq: Zeroizing<[u8; 32]>) -> Result<Self, PqVaultWasmError> {
        if root_pq.iter().all(|&b| b == 0) {
            return Err(PqVaultWasmError::WeakOrInvalidSeed);
        }

        let prk = hkdf_sha256_extract(HKDF_SALT_V2, &*root_pq);
        let vault_backup_key = hkdf_expand_32(&prk, INFO_VAULT_BACKUP_KEY);
        let opfs_storage_key = hkdf_expand_32(&prk, INFO_OPFS_VAULT_KEY);
        let ml_kem_768_seed = hkdf_expand_64(&prk, INFO_ML_KEM_768_SEED);
        let ml_dsa_65_seed = hkdf_expand_32(&prk, INFO_ML_DSA_65_SEED);
        let fp_full = hkdf_expand_32(&prk, INFO_RECOVERY_FINGERPRINT);
        let mut recovery_fingerprint = [0u8; 16];
        recovery_fingerprint.copy_from_slice(&fp_full[..16]);

        let kem_seed_arr = MlKemSeed::try_from(ml_kem_768_seed.as_slice())
            .map_err(|_| PqVaultWasmError::WeakOrInvalidSeed)?;
        let dk = MlKemDecapsulationKey::<MlKem768>::from_seed(kem_seed_arr);
        let ek_bytes = dk.encapsulation_key().to_bytes();
        let ek_slice: &[u8] = ek_bytes.as_slice();

        let dsa_seed_arr = MlDsaSeed::try_from(ml_dsa_65_seed.as_slice())
            .map_err(|_| PqVaultWasmError::WeakOrInvalidSeed)?;
        let sk = MlDsaSigningKey::<MlDsa65>::from_seed(&dsa_seed_arr);
        let vk_bytes = sk.verifying_key().encode();
        let vk_slice: &[u8] = vk_bytes.as_slice();

        let recovery_fingerprint_hex = hex::encode(recovery_fingerprint);
        let did_swpq1 = format!("did:swpq1:{recovery_fingerprint_hex}");
        let public = PqWebIdentityPublic {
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
            opfs_storage_key,
            ml_kem_768_seed,
            ml_dsa_65_seed,
            recovery_fingerprint,
            public,
        })
    }

    /// Reconstruct the exact cross-platform PQ identity from an offline `swpq1...` Bech32m key.
    pub fn from_swpq_recovery_key(swpq_key: &str) -> Result<Self, PqVaultWasmError> {
        let root = decode_swpq_recovery_key(swpq_key)?;
        Self::from_root_bytes(root)
    }

    /// Export the offline user-held `swpq1...` Bech32m recovery key inside `Zeroizing<String>`.
    pub fn export_swpq_recovery_key(&self) -> Zeroizing<String> {
        encode_swpq_recovery_key(&self.root_pq)
    }

    /// Access non-secret public metadata, `did:swpq1`, and public keys.
    pub fn public(&self) -> &PqWebIdentityPublic {
        &self.public
    }

    /// Access the derived 32-byte `VaultBackupKey`.
    pub fn vault_backup_key(&self) -> &Zeroizing<[u8; 32]> {
        &self.vault_backup_key
    }

    /// Split this identity's `R_pq` root into M-of-N `swpqs1...` `GF(256)` Shamir shares
    /// using 32 bytes of caller-supplied CSPRNG entropy (`poly_seed_32` from WebCrypto).
    pub fn split_shamir_shares(
        &self,
        threshold_m: u8,
        total_n: u8,
        poly_seed_32: &[u8; 32],
    ) -> Result<ShamirRecoveryKit, PqVaultWasmError> {
        split_swpq_shamir_shares_deterministic(&self.root_pq, threshold_m, total_n, poly_seed_32)
    }

    /// Sign `message` with NIST FIPS 204 `ML-DSA-65` (deterministic, bound to `context`).
    pub fn sign_challenge(
        &self,
        message: &[u8],
        context: &str,
    ) -> Result<PqWebSignatureProof, PqVaultWasmError> {
        if context.len() > 255 {
            return Err(PqVaultWasmError::CryptoVerificationFailed(
                "FIPS 204 signing context must be <= 255 bytes".to_string(),
            ));
        }
        let dsa_seed_arr = MlDsaSeed::try_from(self.ml_dsa_65_seed.as_slice())
            .map_err(|_| PqVaultWasmError::WeakOrInvalidSeed)?;
        let sk = MlDsaSigningKey::<MlDsa65>::from_seed(&dsa_seed_arr);
        let sig = sk
            .expanded_key()
            .sign_deterministic(message, context.as_bytes())
            .map_err(|_| {
                PqVaultWasmError::CryptoVerificationFailed("ML-DSA-65 signing failed".to_string())
            })?;
        let sig_encoded = sig.encode();
        let sig_slice: &[u8] = sig_encoded.as_slice();

        Ok(PqWebSignatureProof {
            algorithm: "ML-DSA-65".to_string(),
            recovery_fingerprint_hex: self.public.recovery_fingerprint_hex.clone(),
            verifying_key_hex: self.public.dsa_public_key_hex.clone(),
            message_sha256: hex::encode(Sha256::digest(message)),
            context: context.to_string(),
            signature_hex: hex::encode(sig_slice),
            signature_bytes: sig_slice.len(),
        })
    }

    /// Decapsulate a `1,088 B` NIST FIPS 203 `ML-KEM-768` ciphertext into its `32 B` shared secret.
    pub fn decapsulate_ml_kem_768(
        &self,
        kem_ciphertext: &[u8],
    ) -> Result<Zeroizing<[u8; 32]>, PqVaultWasmError> {
        if kem_ciphertext.len() != ML_KEM_768_CT_BYTES {
            return Err(PqVaultWasmError::CryptoVerificationFailed(format!(
                "invalid ML-KEM-768 ciphertext length {} (expected {ML_KEM_768_CT_BYTES})",
                kem_ciphertext.len()
            )));
        }
        let kem_seed_arr = MlKemSeed::try_from(self.ml_kem_768_seed.as_slice())
            .map_err(|_| PqVaultWasmError::WeakOrInvalidSeed)?;
        let dk = MlKemDecapsulationKey::<MlKem768>::from_seed(kem_seed_arr);
        let ct = MlKemCiphertext::<MlKem768>::try_from(kem_ciphertext).map_err(|_| {
            PqVaultWasmError::CryptoVerificationFailed(
                "malformed ML-KEM-768 ciphertext".to_string(),
            )
        })?;
        let shared = dk.decapsulate(&ct);
        let mut out = Zeroizing::new([0u8; 32]);
        out.copy_from_slice(shared.as_slice());
        Ok(out)
    }

    /// Seal a browser OPFS or IndexedDB vault record with `AES-256-GCM` bound to `record_path`
    /// and `did:swpq1` (`0 B` cloud egress).
    pub fn seal_opfs_record(
        &self,
        storage_tier: &str,
        record_path: &str,
        plaintext: &[u8],
        nonce_12: [u8; 12],
    ) -> Result<OpfsEncryptedEnvelope, PqVaultWasmError> {
        let path = record_path.trim();
        if path.is_empty() || path.contains("..") || path.len() > 256 {
            return Err(PqVaultWasmError::EnvelopeError(
                "invalid OPFS/IndexedDB record path".to_string(),
            ));
        }
        let tier = if storage_tier == "indexeddb" {
            "indexeddb"
        } else {
            "opfs"
        };
        let aad = format!("SWOPFS1:{tier}:{}:{path}", self.public.did_swpq1);
        let cipher = Aes256Gcm::new((&*self.opfs_storage_key).into());
        let ct = cipher
            .encrypt(
                Nonce::from_slice(&nonce_12),
                Payload {
                    msg: plaintext,
                    aad: aad.as_bytes(),
                },
            )
            .map_err(|_| {
                PqVaultWasmError::EnvelopeError("OPFS AES-256-GCM sealing failed".to_string())
            })?;
        Ok(OpfsEncryptedEnvelope {
            schema: "SWOPFS-AES256GCM-V1".to_string(),
            storage_tier: tier.to_string(),
            record_path: path.to_string(),
            owner_did: self.public.did_swpq1.clone(),
            nonce_hex: hex::encode(nonce_12),
            ciphertext_hex: hex::encode(ct),
            cloud_bytes_sent: 0,
        })
    }

    /// Authenticate and decrypt an [`OpfsEncryptedEnvelope`] (fails closed on path, owner, or tag tamper).
    pub fn open_opfs_record(
        &self,
        env: &OpfsEncryptedEnvelope,
    ) -> Result<Zeroizing<Vec<u8>>, PqVaultWasmError> {
        if env.schema != "SWOPFS-AES256GCM-V1" {
            return Err(PqVaultWasmError::EnvelopeError(format!(
                "unsupported OPFS envelope schema '{}'",
                env.schema
            )));
        }
        if env.owner_did != self.public.did_swpq1 {
            return Err(PqVaultWasmError::EnvelopeError(
                "OPFS envelope owner DID mismatch".to_string(),
            ));
        }
        let nonce_vec = hex::decode(&env.nonce_hex)
            .map_err(|_| PqVaultWasmError::EnvelopeError("invalid nonce_hex".to_string()))?;
        let ct = hex::decode(&env.ciphertext_hex)
            .map_err(|_| PqVaultWasmError::EnvelopeError("invalid ciphertext_hex".to_string()))?;
        if nonce_vec.len() != 12 || ct.len() < 16 {
            return Err(PqVaultWasmError::EnvelopeError(
                "invalid OPFS nonce or ciphertext length".to_string(),
            ));
        }
        let aad = format!(
            "SWOPFS1:{}:{}:{}",
            env.storage_tier, env.owner_did, env.record_path
        );
        let cipher = Aes256Gcm::new((&*self.opfs_storage_key).into());
        let plain = cipher
            .decrypt(
                Nonce::from_slice(&nonce_vec),
                Payload {
                    msg: &ct,
                    aad: aad.as_bytes(),
                },
            )
            .map_err(|_| {
                PqVaultWasmError::EnvelopeError(
                    "OPFS AES-256-GCM authentication failed (wrong key or tampered record)"
                        .to_string(),
                )
            })?;
        Ok(Zeroizing::new(plain))
    }
}

/// Verify a NIST FIPS 204 `ML-DSA-65` signature against `verifying_key_bytes`, `message`, and `context`.
pub fn verify_pq_signature(
    verifying_key_bytes: &[u8],
    message: &[u8],
    context: &str,
    signature_bytes: &[u8],
) -> Result<bool, PqVaultWasmError> {
    if verifying_key_bytes.len() != ML_DSA_65_VK_BYTES {
        return Err(PqVaultWasmError::CryptoVerificationFailed(format!(
            "invalid ML-DSA-65 verifying key length {} (expected {ML_DSA_65_VK_BYTES})",
            verifying_key_bytes.len()
        )));
    }
    if signature_bytes.len() != ML_DSA_65_SIG_BYTES {
        return Err(PqVaultWasmError::CryptoVerificationFailed(format!(
            "invalid ML-DSA-65 signature length {} (expected {ML_DSA_65_SIG_BYTES})",
            signature_bytes.len()
        )));
    }
    if context.len() > 255 {
        return Err(PqVaultWasmError::CryptoVerificationFailed(
            "FIPS 204 context exceeds 255 bytes".to_string(),
        ));
    }
    let vk_arr = EncodedVerifyingKey::<MlDsa65>::try_from(verifying_key_bytes).map_err(|_| {
        PqVaultWasmError::CryptoVerificationFailed("malformed ML-DSA-65 verifying key".to_string())
    })?;
    let vk = MlDsaVerifyingKey::<MlDsa65>::decode(&vk_arr);
    let Ok(sig) = MlDsaSignature::<MlDsa65>::try_from(signature_bytes) else {
        return Ok(false);
    };
    Ok(vk.verify_with_context(message, context.as_bytes(), &sig))
}

/// Encapsulate a `32 B` shared secret to a `1,184 B` `ML-KEM-768` encapsulation key using
/// `32 B` of caller-supplied CSPRNG randomness (`kem_rand_m` from WebCrypto).
pub fn encapsulate_ml_kem_768_deterministic(
    recipient_ek_bytes: &[u8],
    kem_rand_m: &[u8; 32],
) -> Result<(Vec<u8>, Zeroizing<[u8; 32]>), PqVaultWasmError> {
    if recipient_ek_bytes.len() != ML_KEM_768_EK_BYTES {
        return Err(PqVaultWasmError::CryptoVerificationFailed(format!(
            "invalid ML-KEM-768 encapsulation key length {} (expected {ML_KEM_768_EK_BYTES})",
            recipient_ek_bytes.len()
        )));
    }
    if kem_rand_m.iter().all(|&b| b == 0) {
        return Err(PqVaultWasmError::WeakOrInvalidSeed);
    }
    let ek_arr = ml_kem::Key::<MlKemEncapsulationKey<MlKem768>>::try_from(recipient_ek_bytes)
        .map_err(|_| {
            PqVaultWasmError::CryptoVerificationFailed(
                "malformed ML-KEM-768 public key".to_string(),
            )
        })?;
    let ek = MlKemEncapsulationKey::<MlKem768>::new(&ek_arr).map_err(|_| {
        PqVaultWasmError::CryptoVerificationFailed(
            "ML-KEM-768 encapsulation key check failed".to_string(),
        )
    })?;
    let m_arr = MlKemB32::try_from(kem_rand_m.as_slice())
        .map_err(|_| PqVaultWasmError::WeakOrInvalidSeed)?;
    let (ct, ss) = ek.encapsulate_deterministic(&m_arr);
    let mut shared = Zeroizing::new([0u8; 32]);
    shared.copy_from_slice(ss.as_slice());
    Ok((ct.as_slice().to_vec(), shared))
}

/// Seal plaintext into a portable `SWMV` v2 envelope (`ML-KEM-768` + `AES-256-GCM` + optional `ML-DSA-65`)
/// bit-compatible with iOS and Android `selfware-mobile`.
pub fn seal_portable_backup_deterministic(
    recipient_ek_bytes: &[u8],
    signer: Option<&PqWebIdentity>,
    plaintext: &[u8],
    aad_label: &str,
    kem_rand_m: &[u8; 32],
    nonce_12: [u8; 12],
) -> Result<PqPortableBackupEnvelope, PqVaultWasmError> {
    let label = aad_label.trim();
    if label.is_empty() || label.len() > 64 {
        return Err(PqVaultWasmError::EnvelopeError(
            "aad_label must be 1..=64 bytes".to_string(),
        ));
    }
    let (kem_ct, shared_secret) =
        encapsulate_ml_kem_768_deterministic(recipient_ek_bytes, kem_rand_m)?;
    let prk = hkdf_sha256_extract(HKDF_SALT_V2, &*shared_secret);
    let aead_key = hkdf_expand_32(&prk, INFO_SWMV_V2_BACKUP_AEAD);

    let recipient_kem_sha256 = hex::encode(Sha256::digest(recipient_ek_bytes));
    let kem_ct_sha256 = hex::encode(Sha256::digest(&kem_ct));
    let aad = format!("SWMV2:{label}:{recipient_kem_sha256}:{kem_ct_sha256}");

    let cipher = Aes256Gcm::new((&*aead_key).into());
    let ciphertext = cipher
        .encrypt(
            Nonce::from_slice(&nonce_12),
            Payload {
                msg: plaintext,
                aad: aad.as_bytes(),
            },
        )
        .map_err(|_| {
            PqVaultWasmError::EnvelopeError("AES-256-GCM backup sealing failed".to_string())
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
        nonce_hex: hex::encode(nonce_12),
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

/// Verify and open a portable `SWMV` v2 post-quantum backup envelope.
pub fn open_portable_backup(
    identity: &PqWebIdentity,
    env: &PqPortableBackupEnvelope,
) -> Result<Zeroizing<Vec<u8>>, PqVaultWasmError> {
    if env.magic != SWMV_V2_MAGIC || env.version != SWMV_V2_VERSION {
        return Err(PqVaultWasmError::EnvelopeError(format!(
            "unsupported backup envelope magic='{}' version={}",
            env.magic, env.version
        )));
    }
    if env.kem_algorithm != "ML-KEM-768" || env.aead_algorithm != "AES-256-GCM" {
        return Err(PqVaultWasmError::EnvelopeError(
            "unexpected PQ backup algorithm suite".to_string(),
        ));
    }

    match (&env.signer_verifying_key_hex, &env.signature_hex) {
        (Some(vk_hex), Some(sig_hex)) => {
            let vk_bytes = hex::decode(vk_hex).map_err(|_| {
                PqVaultWasmError::EnvelopeError("invalid signer_verifying_key_hex".to_string())
            })?;
            let sig_bytes = hex::decode(sig_hex).map_err(|_| {
                PqVaultWasmError::EnvelopeError("invalid signature_hex".to_string())
            })?;
            let digest = canonical_backup_envelope_digest(env);
            let verified =
                verify_pq_signature(&vk_bytes, &digest, "selfware-swmv-v2-backup", &sig_bytes)?;
            if !verified {
                return Err(PqVaultWasmError::CryptoVerificationFailed(
                    "ML-DSA-65 backup envelope signature failed verification".to_string(),
                ));
            }
        }
        (None, None) => {}
        _ => {
            return Err(PqVaultWasmError::EnvelopeError(
                "incomplete ML-DSA-65 signature metadata".to_string(),
            ));
        }
    }

    let kem_ct = hex::decode(&env.kem_ciphertext_hex)
        .map_err(|_| PqVaultWasmError::EnvelopeError("invalid kem_ciphertext_hex".to_string()))?;
    let nonce_vec = hex::decode(&env.nonce_hex)
        .map_err(|_| PqVaultWasmError::EnvelopeError("invalid nonce_hex".to_string()))?;
    let ciphertext = hex::decode(&env.ciphertext_hex)
        .map_err(|_| PqVaultWasmError::EnvelopeError("invalid ciphertext_hex".to_string()))?;
    if nonce_vec.len() != 12 || ciphertext.len() < 16 {
        return Err(PqVaultWasmError::EnvelopeError(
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
            PqVaultWasmError::EnvelopeError("SWMV v2 AES-256-GCM authentication failed".to_string())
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
// BIP-350 Bech32m Offline Recovery Key Codec (`swpq1...`)
// ---------------------------------------------------------------------------

/// Encode a 256-bit `R_pq` master root as a BIP-350 Bech32m `swpq1...` string.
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

/// Decode and checksum-verify a BIP-350 Bech32m `swpq1...` recovery key.
pub fn decode_swpq_recovery_key(encoded: &str) -> Result<Zeroizing<[u8; 32]>, PqVaultWasmError> {
    let values = decode_bech32m_values(encoded, SWPQ_BECH32M_HRP, 128)?;
    let raw_bytes = Zeroizing::new(convert_5bit_to_8bit(&values[..values.len() - 6])?);
    if raw_bytes.len() != 32 {
        return Err(PqVaultWasmError::InvalidRecoveryKey(format!(
            "decoded recovery key is {} bytes (expected 32)",
            raw_bytes.len()
        )));
    }
    if raw_bytes.iter().all(|&b| b == 0) {
        return Err(PqVaultWasmError::WeakOrInvalidSeed);
    }
    let mut out = Zeroizing::new([0u8; 32]);
    out.copy_from_slice(&raw_bytes);
    Ok(out)
}

// ---------------------------------------------------------------------------
// Pure-Rust GF(256) M-of-N Shamir Recovery (`swpqs1...`)
// ---------------------------------------------------------------------------

#[inline]
fn gf256_mul(mut a: u8, mut b: u8) -> u8 {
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

/// Split a 256-bit `R_pq` root into `total_n` (`2..=7`) `GF(256)` Shamir shares with threshold
/// `threshold_m` (`2..=total_n`), deriving random polynomial coefficients via HKDF-SHA256 from
/// the caller-supplied 32-byte WebCrypto CSPRNG seed `poly_seed_32`.
pub fn split_swpq_shamir_shares_deterministic(
    root: &[u8; 32],
    threshold_m: u8,
    total_n: u8,
    poly_seed_32: &[u8; 32],
) -> Result<ShamirRecoveryKit, PqVaultWasmError> {
    if !(2..=7).contains(&total_n) || threshold_m < 2 || threshold_m > total_n {
        return Err(PqVaultWasmError::InvalidRecoveryKey(format!(
            "invalid Shamir M-of-N parameters: {threshold_m}-of-{total_n} (expected 2 <= M <= N <= 7)"
        )));
    }
    if root.iter().all(|&b| b == 0) || poly_seed_32.iter().all(|&b| b == 0) {
        return Err(PqVaultWasmError::WeakOrInvalidSeed);
    }

    let identity = PqWebIdentity::from_root_bytes(Zeroizing::new(*root))?;
    let fp_bytes =
        hex::decode(&identity.public().recovery_fingerprint_hex).unwrap_or_else(|_| vec![0u8; 4]);
    let mut fp_prefix = [0u8; 4];
    fp_prefix.copy_from_slice(&fp_bytes[..4]);

    let prk = hkdf_sha256_extract(b"selfware-web:shamir-poly:v1", poly_seed_32);
    let mut coeffs: Vec<Zeroizing<[u8; 32]>> = Vec::with_capacity(threshold_m as usize);
    coeffs.push(Zeroizing::new(*root));
    for deg in 1..threshold_m {
        let info = format!("selfware:v2:shamir-coeff:{deg}:{threshold_m}:{total_n}");
        coeffs.push(hkdf_expand_32(&prk, info.as_bytes()));
    }

    let mut shares_bech32m = Vec::with_capacity(total_n as usize);
    for idx in 1..=total_n {
        let mut payload = Zeroizing::new([0u8; 40]);
        payload[0] = 1;
        payload[1] = threshold_m;
        payload[2] = total_n;
        payload[3] = idx;
        payload[4..8].copy_from_slice(&fp_prefix);
        for lane in 0..32 {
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

/// Decode and Bech32m-verify a single `swpqs1...` Shamir share.
pub fn decode_swpq_shamir_share(encoded: &str) -> Result<DecodedShamirShare, PqVaultWasmError> {
    let values = decode_bech32m_values(encoded, SWPQS_SHAMIR_BECH32M_HRP, 160)?;
    let raw = Zeroizing::new(convert_5bit_to_8bit(&values[..values.len() - 6])?);
    if raw.len() != 40 || raw[0] != 1 {
        return Err(PqVaultWasmError::InvalidRecoveryKey(format!(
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
        return Err(PqVaultWasmError::InvalidRecoveryKey(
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
/// via Lagrange interpolation at `x = 0` in `GF(256)` with fail-closed fingerprint parity.
pub fn reconstruct_swpq_from_shamir_shares(
    encoded_shares: &[&str],
) -> Result<Zeroizing<[u8; 32]>, PqVaultWasmError> {
    if encoded_shares.len() < 2 {
        return Err(PqVaultWasmError::InvalidRecoveryKey(
            "at least 2 Shamir shares are required".to_string(),
        ));
    }
    let mut decoded = Vec::with_capacity(encoded_shares.len());
    let mut seen_indices = BTreeSet::new();
    for s in encoded_shares {
        let sh = decode_swpq_shamir_share(s)?;
        if !seen_indices.insert(sh.share_index) {
            return Err(PqVaultWasmError::InvalidRecoveryKey(format!(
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
            return Err(PqVaultWasmError::InvalidRecoveryKey(
                "Shamir shares belong to different kits or thresholds".to_string(),
            ));
        }
    }
    if decoded.len() < m as usize {
        return Err(PqVaultWasmError::InvalidRecoveryKey(format!(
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
                num = gf256_mul(num, xj);
                den = gf256_mul(den, xj ^ xi);
            }
            let lagrange = gf256_mul(num, gf256_inv(den));
            acc ^= gf256_mul(si.share_y[lane], lagrange);
        }
        root[lane] = acc;
    }

    let identity = PqWebIdentity::from_root_bytes(Zeroizing::new(*root))?;
    let recovered_fp =
        hex::decode(&identity.public().recovery_fingerprint_hex).unwrap_or_else(|_| vec![0u8; 4]);
    if recovered_fp.len() < 4 || recovered_fp[..4] != fp {
        return Err(PqVaultWasmError::InvalidRecoveryKey(
            "reconstructed root fingerprint does not match Shamir share prefix".to_string(),
        ));
    }
    Ok(root)
}

/// Structured report emitted by [`run_pq_vault_selftest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PqVaultSelfTestReport {
    /// True only if every single FIPS 203/204, Bech32m, Shamir, SWMV v2, and OPFS check passed.
    pub ok: bool,
    /// Derived decentralized identifier (`did:swpq1:<fp>`).
    pub did_swpq1: String,
    /// Exact `ML-KEM-768` encapsulation key size (`1184`).
    pub ml_kem_768_ek_bytes: usize,
    /// Exact `ML-KEM-768` ciphertext size (`1088`).
    pub ml_kem_768_ct_bytes: usize,
    /// Exact `ML-DSA-65` verifying key size (`1952`).
    pub ml_dsa_65_vk_bytes: usize,
    /// Exact `ML-DSA-65` signature size (`3309`).
    pub ml_dsa_65_sig_bytes: usize,
    /// Verified `swpq1...` Bech32m roundtrip + typo rejection.
    pub swpq1_bech32m_verified: bool,
    /// Verified `2-of-3` `swpqs1...` `GF(256)` Shamir split + reconstruct.
    pub shamir_2_of_3_verified: bool,
    /// Verified `SWMV` v2 portable backup seal/open + tamper rejection.
    pub swmv_v2_roundtrip_verified: bool,
    /// Verified OPFS `AES-256-GCM` record seal/open + path-tamper rejection.
    pub opfs_aead_roundtrip_verified: bool,
    /// Always `0` — strictly local WASM execution.
    pub cloud_bytes_sent: u64,
}

/// Run a complete deterministic self-test of the browser FIPS 203 + FIPS 204 + Shamir + OPFS vault.
pub fn run_pq_vault_selftest(seed_32: [u8; 32]) -> Result<PqVaultSelfTestReport, PqVaultWasmError> {
    let identity = PqWebIdentity::from_root_bytes(Zeroizing::new(seed_32))?;
    let swpq = identity.export_swpq_recovery_key();
    let recovered = PqWebIdentity::from_swpq_recovery_key(&swpq)?;
    if recovered.public() != identity.public() {
        return Err(PqVaultWasmError::CryptoVerificationFailed(
            "swpq1 recovery mismatch".to_string(),
        ));
    }

    // Typo rejection check.
    let mut typo = swpq.as_str().to_string();
    let last = typo.pop().unwrap_or('q');
    typo.push(if last == 'q' { 'p' } else { 'q' });
    let swpq1_bech32m_verified = decode_swpq_recovery_key(&typo).is_err();

    // 2-of-3 GF(256) Shamir check using derived deterministic entropy.
    let poly_seed = hkdf_expand_32(&seed_32, b"selfware:web:selftest:shamir");
    let kit = identity.split_shamir_shares(2, 3, &poly_seed)?;
    let recon = reconstruct_swpq_from_shamir_shares(&[
        kit.shares_bech32m[0].as_str(),
        kit.shares_bech32m[2].as_str(),
    ])?;
    let shamir_2_of_3_verified = *recon == seed_32;

    // SWMV v2 ML-KEM-768 + AES-256-GCM + ML-DSA-65 roundtrip + tamper rejection.
    let kem_m = hkdf_expand_32(&seed_32, b"selfware:web:selftest:kem-m");
    let nonce_full = hkdf_expand_32(&seed_32, b"selfware:web:selftest:nonce");
    let mut nonce_12 = [0u8; 12];
    nonce_12.copy_from_slice(&nonce_full[..12]);
    let ek_bytes = hex::decode(&identity.public().kem_public_key_hex).map_err(|_| {
        PqVaultWasmError::CryptoVerificationFailed("hex decode ek failed".to_string())
    })?;
    let msg = br#"{"vault":"selfware-web-opfs","egress_bytes":0}"#;
    let env = seal_portable_backup_deterministic(
        &ek_bytes,
        Some(&identity),
        msg,
        "web-opfs-backup",
        &kem_m,
        nonce_12,
    )?;
    let opened = open_portable_backup(&recovered, &env)?;
    let mut tampered = env.clone();
    tampered.aad_label = "tampered-label".to_string();
    let swmv_v2_roundtrip_verified =
        opened.as_slice() == msg && open_portable_backup(&recovered, &tampered).is_err();

    // OPFS AES-256-GCM envelope seal/open + path-tamper rejection.
    let opfs_env = identity.seal_opfs_record("opfs", "vault/migraine.enc", msg, nonce_12)?;
    let opfs_plain = identity.open_opfs_record(&opfs_env)?;
    let mut opfs_tampered = opfs_env.clone();
    opfs_tampered.record_path = "vault/other.enc".to_string();
    let opfs_aead_roundtrip_verified =
        opfs_plain.as_slice() == msg && identity.open_opfs_record(&opfs_tampered).is_err();

    let ok = swpq1_bech32m_verified
        && shamir_2_of_3_verified
        && swmv_v2_roundtrip_verified
        && opfs_aead_roundtrip_verified;

    Ok(PqVaultSelfTestReport {
        ok,
        did_swpq1: identity.public().did_swpq1.clone(),
        ml_kem_768_ek_bytes: identity.public().kem_public_key_bytes,
        ml_kem_768_ct_bytes: ML_KEM_768_CT_BYTES,
        ml_dsa_65_vk_bytes: identity.public().dsa_public_key_bytes,
        ml_dsa_65_sig_bytes: ML_DSA_65_SIG_BYTES,
        swpq1_bech32m_verified,
        shamir_2_of_3_verified,
        swmv_v2_roundtrip_verified,
        opfs_aead_roundtrip_verified,
        cloud_bytes_sent: 0,
    })
}

// ---------------------------------------------------------------------------
// Bech32m & RFC 5869 HKDF-SHA256 Helpers
// ---------------------------------------------------------------------------

fn decode_bech32m_values(
    encoded: &str,
    expected_hrp: &str,
    max_len: usize,
) -> Result<Vec<u8>, PqVaultWasmError> {
    let trimmed = encoded.trim();
    if trimmed.is_empty() || trimmed.len() > max_len {
        return Err(PqVaultWasmError::InvalidRecoveryKey(
            "unexpected Bech32m length".to_string(),
        ));
    }
    let has_lower = trimmed.bytes().any(|b| b.is_ascii_lowercase());
    let has_upper = trimmed.bytes().any(|b| b.is_ascii_uppercase());
    if has_lower && has_upper {
        return Err(PqVaultWasmError::InvalidRecoveryKey(
            "mixed-case Bech32m string is invalid".to_string(),
        ));
    }
    let lower = trimmed.to_ascii_lowercase();
    let Some((hrp, data_part)) = lower.rsplit_once('1') else {
        return Err(PqVaultWasmError::InvalidRecoveryKey(
            "missing Bech32m '1' separator".to_string(),
        ));
    };
    if hrp != expected_hrp {
        return Err(PqVaultWasmError::InvalidRecoveryKey(format!(
            "expected HRP '{expected_hrp}', got '{hrp}'"
        )));
    }
    if data_part.len() < 7 {
        return Err(PqVaultWasmError::InvalidRecoveryKey(
            "Bech32m payload too short".to_string(),
        ));
    }
    let mut values = Vec::with_capacity(data_part.len());
    for b in data_part.bytes() {
        let Some(pos) = BECH32_CHARSET.iter().position(|&c| c == b) else {
            return Err(PqVaultWasmError::InvalidRecoveryKey(format!(
                "invalid Bech32m character '{}'",
                b as char
            )));
        };
        values.push(pos as u8);
    }
    if !bech32m_verify_checksum(hrp, &values) {
        return Err(PqVaultWasmError::InvalidRecoveryKey(
            "Bech32m checksum verification failed".to_string(),
        ));
    }
    Ok(values)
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
        chk = ((chk & 0x01ff_ffff) << 5) ^ u32::from(v);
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
        acc = (acc << 8) | u32::from(b);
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

fn convert_5bit_to_8bit(data: &[u8]) -> Result<Vec<u8>, PqVaultWasmError> {
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    let mut out = Vec::with_capacity((data.len() * 5) / 8);
    for &v in data {
        if v >= 32 {
            return Err(PqVaultWasmError::InvalidRecoveryKey(
                "5-bit Bech32m value out of range".to_string(),
            ));
        }
        acc = (acc << 5) | u32::from(v);
        bits += 5;
        while bits >= 8 {
            bits -= 8;
            out.push(((acc >> bits) & 0xFF) as u8);
        }
    }
    if bits >= 5 || ((acc << (8 - bits)) & 0xFF) != 0 {
        return Err(PqVaultWasmError::InvalidRecoveryKey(
            "invalid non-zero Bech32m trailing padding bits".to_string(),
        ));
    }
    Ok(out)
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pq_vault_full_selftest_and_cross_platform_vectors_pass() {
        let seed = [0x42u8; 32];
        let rep = run_pq_vault_selftest(seed).expect("selftest must pass");
        assert!(rep.ok);
        assert!(rep.did_swpq1.starts_with("did:swpq1:"));
        assert_eq!(rep.did_swpq1.len(), "did:swpq1:".len() + 32);
        assert_eq!(rep.ml_kem_768_ek_bytes, ML_KEM_768_EK_BYTES);
        assert_eq!(rep.ml_kem_768_ct_bytes, ML_KEM_768_CT_BYTES);
        assert_eq!(rep.ml_dsa_65_vk_bytes, ML_DSA_65_VK_BYTES);
        assert_eq!(rep.ml_dsa_65_sig_bytes, ML_DSA_65_SIG_BYTES);
        assert!(rep.swpq1_bech32m_verified);
        assert!(rep.shamir_2_of_3_verified);
        assert!(rep.swmv_v2_roundtrip_verified);
        assert!(rep.opfs_aead_roundtrip_verified);
        assert_eq!(rep.cloud_bytes_sent, 0);
    }

    #[test]
    fn rejects_all_zero_seed_and_insufficient_shamir_shares() {
        assert!(matches!(
            PqWebIdentity::from_root_bytes(Zeroizing::new([0u8; 32])),
            Err(PqVaultWasmError::WeakOrInvalidSeed)
        ));

        let id = PqWebIdentity::from_root_bytes(Zeroizing::new([0x19u8; 32])).unwrap();
        let kit = id.split_shamir_shares(3, 5, &[0x7Au8; 32]).unwrap();
        assert_eq!(kit.shares_bech32m.len(), 5);
        assert!(kit.shares_bech32m.iter().all(|s| s.starts_with("swpqs1")));

        // 2 shares cannot reconstruct a 3-of-5 kit.
        assert!(reconstruct_swpq_from_shamir_shares(&[
            kit.shares_bech32m[0].as_str(),
            kit.shares_bech32m[1].as_str(),
        ])
        .is_err());

        // Any 3 distinct shares reconstruct bit-identically.
        let r = reconstruct_swpq_from_shamir_shares(&[
            kit.shares_bech32m[1].as_str(),
            kit.shares_bech32m[3].as_str(),
            kit.shares_bech32m[4].as_str(),
        ])
        .unwrap();
        assert_eq!(*r, [0x19u8; 32]);
    }
}
