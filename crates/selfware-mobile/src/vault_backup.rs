//! Sovereign Post-Quantum Encrypted Offline Vault Backup (`export_encrypted_backup`, Tool 24).
//!
//! Seals user-held `swbk1` offline archives into `<vault_root>/exports/<archive_id>.swbk1.json`
//! with **NIST FIPS 203 (`ML-KEM-768`) + `AES-256-GCM` + NIST FIPS 204 (`ML-DSA-65`)**
//! manifest & envelope authentication (`0 B` cloud egress, zero cloud escrow).
//!
//! Security, biometric, and airlock guardrails:
//! - **Two-phase biometric ceremony**: [`prepare_export_backup_preview`] performs a strictly
//!   non-mutating inventory + `SocialAirlock` (`prepare_outbound_share`) PHI/PII scan and
//!   returns `requires_biometric_hsm: true`, `flag_secure_sheet: true`, and a deterministic
//!   `intent_sha256`. Actual sealing in [`confirm_and_seal_swbk1_backup`] executes ONLY after
//!   [`BiometricApprovalProof::validate_for_intent`] passes.
//! - **Zero ephemeral / zero root key leakage**: Always excludes `is_ephemeral_only_app_id`
//!   (refusing explicit `burnable_confidant` with `REFUSED[ephemeral_persistence_blocked]`),
//!   NEVER reads `<vault_root>/identity/pq_root_v2.enc` into backup payloads, and asserts
//!   zero `swpq1`/`swpqs1` substrings in serialized plaintext before sealing.
//! - **Zero cloud destinations**: [`transcript_requests_cloud_backup`] catches iCloud,
//!   Google Drive, Dropbox, OneDrive, S3, email, and HTTP/HTTPS upload requests across
//!   languages (`REFUSED[airlock_egress_blocked]`).
//! - **Path confinement & zeroization**: `archive_id` strictly matches `^[a-z0-9_-]{1,48}$`;
//!   reads enforce `O_NOFOLLOW` + `32 MiB` ceiling; decrypted plaintexts are wrapped in
//!   [`Zeroizing`] and immediately wiped on drop.

use std::path::Path;

use aes_gcm::{
    aead::{Aead, KeyInit, Payload},
    Aes256Gcm, Nonce,
};
use rand::Rng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use zeroize::Zeroizing;

use crate::local_triggers::{LocalTriggerRule, LocalTriggerStore};
use crate::medical_templates::{is_ephemeral_only_app_id, is_vision_mutation_locked_app_id};
use crate::micro_app::{validate_app_id, validate_micro_app_bundle, MicroAppBundle};
use crate::pq_identity::{
    open_portable_backup_with_aad, seal_portable_backup, verify_pq_signature,
    BiometricApprovalProof, PqIdentityError, PqIdentityMaterial, PqPortableBackupEnvelope,
    PqSignatureProof,
};
use crate::privacy::PrivacyMode;
use crate::social_airlock::{
    prepare_outbound_share, OutboundShareFindingKind, OutboundShareRequest, SocialChannel,
};
use crate::user_prefs::{UserPreferences, UserPreferencesStore};
use crate::vault::{
    confined_path_exists, hkdf_expand_sha256, is_forbidden_weak_or_example_key, pbkdf2_hmac_sha256,
    read_dir_confined, read_regular_file_confined_with_cap, EncryptedVault, MicroAppDataStore,
    VaultError, RECOVERY_KDF_V2_ID, RECOVERY_PBKDF2_ITERATIONS,
};

/// Canonical KDF identifier for passphrase/recovery-key backup key derivation (`210_000` rounds).
pub const SWBK1_RECOVERY_KDF_ID: &str = RECOVERY_KDF_V2_ID;

/// Legacy `v1` HKDF-SHA256 identifier accepted strictly for one-way migration into `pbkdf2-hmac-sha256-v2`.
pub const SWBK1_LEGACY_KDF_V1_ID: &str = "hkdf-sha256-v1";

/// Required `PBKDF2-HMAC-SHA256` iteration count for backup recovery key derivation.
pub const SWBK1_RECOVERY_KDF_ITERATIONS: u32 = RECOVERY_PBKDF2_ITERATIONS;

const SWBK1_RECOVERY_ENVELOPE_PREFIX: &str = "SWBK1";
/// Upgraded `v2` recovery-envelope prefix (`"SWBK2"`, `P2 #10b`).
pub const SWBK2_RECOVERY_ENVELOPE_PREFIX: &str = "SWBK2";
/// Upgraded `swbk2` offline archive format identifier (`P2 #10b`).
pub const SWBK2_FORMAT_TAG: &str = "swbk2";
const SWBK1_RECOVERY_AAD_V2: &[u8] =
    b"selfware-mobile:swbk1-recovery-envelope-v2|pbkdf2-hmac-sha256-v2|210000";
const SWBK2_RECOVERY_AAD_V2: &[u8] =
    b"selfware-mobile:swbk2-recovery-envelope-v2|pbkdf2-hmac-sha256-v2|210000";
const SWBK1_RECOVERY_AAD_V1: &[u8] = b"selfware-mobile:swbk1-recovery-envelope-v1";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Swbk1RecoveryEnvelopeWire {
    #[serde(default = "default_swbk1_format_tag")]
    format: String,
    kdf: String,
    #[serde(default)]
    iterations: u32,
    salt: String,
    nonce: String,
    ciphertext: String,
}

fn default_swbk1_format_tag() -> String {
    SWBK1_FORMAT_TAG.to_string()
}

/// Derive a domain-separated 32-byte backup recovery subkey via `PBKDF2-HMAC-SHA256`
/// (`210_000` iterations) + `HKDF-SHA256` subkey expansion, rejecting weak or public
/// example keys fail-closed.
pub fn derive_backup_recovery_key_v2(
    recovery_secret: &[u8],
    salt: &[u8; 16],
) -> Result<Zeroizing<[u8; 32]>, BackupError> {
    if is_forbidden_weak_or_example_key(recovery_secret) {
        return Err(BackupError::InvalidRequest {
            reason: "recovery secret must be >= 32 non-zero non-example bytes".to_string(),
        });
    }
    let mut domain_salt = Vec::with_capacity(48);
    domain_salt.extend_from_slice(b"selfware-mobile:swbk1-recovery-kdf-v2:");
    domain_salt.extend_from_slice(salt);
    let mut prk = Zeroizing::new([0u8; 32]);
    pbkdf2_hmac_sha256(
        recovery_secret,
        &domain_salt,
        SWBK1_RECOVERY_KDF_ITERATIONS,
        &mut *prk,
    );
    Ok(hkdf_expand_sha256(
        &prk,
        b"selfware-mobile:swbk1-recovery-subkey-v2",
    ))
}

fn derive_legacy_v1_backup_recovery_key_for_reseal(
    legacy_secret: &[u8],
    salt: &[u8; 16],
) -> Result<Zeroizing<[u8; 32]>, BackupError> {
    if legacy_secret.len() < 32 || legacy_secret.iter().all(|&b| b == 0) {
        return Err(BackupError::InvalidRequest {
            reason: "legacy recovery secret must be >= 32 non-zero bytes".to_string(),
        });
    }
    let prk = Zeroizing::new(crate::ed25519_mesh::hmac_sha256(salt, legacy_secret));
    Ok(hkdf_expand_sha256(
        &prk,
        b"selfware-mobile:swbk1-recovery-subkey-v1",
    ))
}

fn decrypt_legacy_v1_swbk1_components_for_reseal(
    legacy_secret: &[u8],
    salt_hex: &str,
    nonce_hex: &str,
    cipher_hex: &str,
) -> Result<Zeroizing<Vec<u8>>, BackupError> {
    let salt_vec = hex::decode(salt_hex).map_err(|_| BackupError::VerificationFailed {
        reason: "invalid legacy v1 SWBK1 salt hex".to_string(),
    })?;
    let nonce_vec = hex::decode(nonce_hex).map_err(|_| BackupError::VerificationFailed {
        reason: "invalid legacy v1 SWBK1 nonce hex".to_string(),
    })?;
    let ciphertext = hex::decode(cipher_hex).map_err(|_| BackupError::VerificationFailed {
        reason: "invalid legacy v1 SWBK1 ciphertext hex".to_string(),
    })?;
    if salt_vec.len() != 16 || nonce_vec.len() != 12 || ciphertext.len() < 16 {
        return Err(BackupError::VerificationFailed {
            reason: "corrupt legacy v1 SWBK1 envelope lengths".to_string(),
        });
    }
    let mut salt = [0u8; 16];
    salt.copy_from_slice(&salt_vec);
    let key = derive_legacy_v1_backup_recovery_key_for_reseal(legacy_secret, &salt)?;
    let cipher = Aes256Gcm::new((&*key).into());
    let pt = cipher
        .decrypt(
            Nonce::from_slice(&nonce_vec),
            Payload {
                msg: &ciphertext,
                aad: SWBK1_RECOVERY_AAD_V1,
            },
        )
        .map_err(|_| BackupError::VerificationFailed {
            reason: "legacy v1 SWBK1 recovery envelope AEAD authentication failed".to_string(),
        })?;
    Ok(Zeroizing::new(pt))
}

/// Authenticate a legacy `SWBK1` recovery envelope (including envelopes sealed under legacy
/// example secrets) and mandatorily reseal into a `SWBK2:` (`210,000`-round `pbkdf2-hmac-sha256-v2`)
/// envelope under a fresh non-weak `fresh_secret` (`P1/P2 #8`).
pub fn recover_and_reseal_legacy_swbk1_to_swbk2(
    legacy_secret: &[u8],
    fresh_secret: &[u8],
    envelope_str: &str,
) -> Result<(Zeroizing<Vec<u8>>, String), BackupError> {
    if is_forbidden_weak_or_example_key(fresh_secret) {
        return Err(BackupError::InvalidRequest {
            reason: "fresh_secret must be >= 32 non-zero non-example bytes".to_string(),
        });
    }
    if legacy_secret.len() < 32 || legacy_secret.iter().all(|&b| b == 0) {
        return Err(BackupError::InvalidRequest {
            reason: "legacy_secret must be >= 32 non-zero bytes".to_string(),
        });
    }
    let trimmed = envelope_str.trim();
    let prefix = format!("{SWBK1_RECOVERY_ENVELOPE_PREFIX}:");
    let Some(body) = trimmed.strip_prefix(&prefix) else {
        return Err(BackupError::VerificationFailed {
            reason: "expected legacy SWBK1: recovery envelope prefix".to_string(),
        });
    };
    let pt = if body.trim_start().starts_with('{') {
        let env: Swbk1RecoveryEnvelopeWire =
            serde_json::from_str(body).map_err(|e| BackupError::VerificationFailed {
                reason: format!("malformed SWBK1 recovery envelope JSON: {e}"),
            })?;
        if env.kdf == SWBK1_LEGACY_KDF_V1_ID {
            decrypt_legacy_v1_swbk1_components_for_reseal(
                legacy_secret,
                &env.salt,
                &env.nonce,
                &env.ciphertext,
            )?
        } else if env.kdf == SWBK1_RECOVERY_KDF_ID {
            if env.iterations != SWBK1_RECOVERY_KDF_ITERATIONS {
                return Err(BackupError::VerificationFailed {
                    reason: format!(
                        "rejected downgraded v2 SWBK1 iterations={} (expected {})",
                        env.iterations, SWBK1_RECOVERY_KDF_ITERATIONS
                    ),
                });
            }
            let salt_vec = hex::decode(&env.salt).map_err(|_| BackupError::VerificationFailed {
                reason: "invalid SWBK1 salt hex".to_string(),
            })?;
            let nonce_vec =
                hex::decode(&env.nonce).map_err(|_| BackupError::VerificationFailed {
                    reason: "invalid SWBK1 nonce hex".to_string(),
                })?;
            let ciphertext =
                hex::decode(&env.ciphertext).map_err(|_| BackupError::VerificationFailed {
                    reason: "invalid SWBK1 ciphertext hex".to_string(),
                })?;
            if salt_vec.len() != 16 || nonce_vec.len() != 12 || ciphertext.len() < 16 {
                return Err(BackupError::VerificationFailed {
                    reason: "corrupt SWBK1 envelope lengths".to_string(),
                });
            }
            let mut domain_salt = Vec::with_capacity(48);
            domain_salt.extend_from_slice(b"selfware-mobile:swbk1-recovery-kdf-v2:");
            domain_salt.extend_from_slice(&salt_vec);
            let mut prk = Zeroizing::new([0u8; 32]);
            pbkdf2_hmac_sha256(
                legacy_secret,
                &domain_salt,
                SWBK1_RECOVERY_KDF_ITERATIONS,
                &mut *prk,
            );
            let key = hkdf_expand_sha256(&prk, b"selfware-mobile:swbk1-recovery-subkey-v2");
            let cipher = Aes256Gcm::new((&*key).into());
            let decrypted = cipher
                .decrypt(
                    Nonce::from_slice(&nonce_vec),
                    Payload {
                        msg: &ciphertext,
                        aad: SWBK1_RECOVERY_AAD_V2,
                    },
                )
                .map_err(|_| BackupError::VerificationFailed {
                    reason: "SWBK1 recovery envelope AEAD authentication failed".to_string(),
                })?;
            Zeroizing::new(decrypted)
        } else {
            return Err(BackupError::VerificationFailed {
                reason: format!("unsupported SWBK1 recovery KDF '{}'", env.kdf),
            });
        }
    } else {
        let mut parts = body.split(':');
        let (Some(salt_hex), Some(nonce_hex), Some(cipher_hex), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(BackupError::VerificationFailed {
                reason: "invalid legacy v1 SWBK1 colon-delimited framing".to_string(),
            });
        };
        decrypt_legacy_v1_swbk1_components_for_reseal(
            legacy_secret,
            salt_hex,
            nonce_hex,
            cipher_hex,
        )?
    };
    let resealed_swbk2 = seal_swbk2_recovery_envelope(fresh_secret, &pt)?;
    Ok((pt, resealed_swbk2))
}

fn derive_legacy_v1_backup_recovery_key(
    recovery_secret: &[u8],
    salt: &[u8; 16],
) -> Result<Zeroizing<[u8; 32]>, BackupError> {
    if is_forbidden_weak_or_example_key(recovery_secret) {
        return Err(BackupError::InvalidRequest {
            reason: "recovery secret must be >= 32 non-zero non-example bytes".to_string(),
        });
    }
    let prk = Zeroizing::new(crate::ed25519_mesh::hmac_sha256(salt, recovery_secret));
    Ok(hkdf_expand_sha256(
        &prk,
        b"selfware-mobile:swbk1-recovery-subkey-v1",
    ))
}

/// Seal a recovery-secret-protected `"SWBK1:<json>"` backup envelope using
/// `"pbkdf2-hmac-sha256-v2"` (`210,000` rounds, fresh CSPRNG 16-byte salt + 12-byte nonce).
pub fn seal_swbk1_recovery_envelope_v2(
    recovery_secret: &[u8],
    plaintext: &[u8],
) -> Result<String, BackupError> {
    let mut salt = [0u8; 16];
    let mut nonce_bytes = [0u8; 12];
    rand::rng().fill_bytes(&mut salt);
    rand::rng().fill_bytes(&mut nonce_bytes);

    let key = derive_backup_recovery_key_v2(recovery_secret, &salt)?;
    let cipher = Aes256Gcm::new((&*key).into());
    let ciphertext = cipher
        .encrypt(
            Nonce::from_slice(&nonce_bytes),
            Payload {
                msg: plaintext,
                aad: SWBK1_RECOVERY_AAD_V2,
            },
        )
        .map_err(|_| BackupError::VerificationFailed {
            reason: "SWBK1 v2 recovery envelope AEAD sealing failed".to_string(),
        })?;
    let env = Swbk1RecoveryEnvelopeWire {
        format: SWBK1_FORMAT_TAG.to_string(),
        kdf: SWBK1_RECOVERY_KDF_ID.to_string(),
        iterations: SWBK1_RECOVERY_KDF_ITERATIONS,
        salt: hex::encode(salt),
        nonce: hex::encode(nonce_bytes),
        ciphertext: hex::encode(ciphertext),
    };
    let json_body = serde_json::to_string(&env)?;
    Ok(format!("{SWBK1_RECOVERY_ENVELOPE_PREFIX}:{json_body}"))
}

/// Seal a recovery-secret-protected `"SWBK2:<json>"` backup envelope using
/// `"pbkdf2-hmac-sha256-v2"` (`210,000` rounds, fresh CSPRNG 16-byte salt + 12-byte nonce, `P2 #10b`).
pub fn seal_swbk2_recovery_envelope(
    recovery_secret: &[u8],
    plaintext: &[u8],
) -> Result<String, BackupError> {
    let mut salt = [0u8; 16];
    let mut nonce_bytes = [0u8; 12];
    rand::rng().fill_bytes(&mut salt);
    rand::rng().fill_bytes(&mut nonce_bytes);

    let key = derive_backup_recovery_key_v2(recovery_secret, &salt)?;
    let cipher = Aes256Gcm::new((&*key).into());
    let ciphertext = cipher
        .encrypt(
            Nonce::from_slice(&nonce_bytes),
            Payload {
                msg: plaintext,
                aad: SWBK2_RECOVERY_AAD_V2,
            },
        )
        .map_err(|_| BackupError::VerificationFailed {
            reason: "SWBK2 v2 recovery envelope AEAD sealing failed".to_string(),
        })?;
    let env = Swbk1RecoveryEnvelopeWire {
        format: SWBK2_FORMAT_TAG.to_string(),
        kdf: SWBK1_RECOVERY_KDF_ID.to_string(),
        iterations: SWBK1_RECOVERY_KDF_ITERATIONS,
        salt: hex::encode(salt),
        nonce: hex::encode(nonce_bytes),
        ciphertext: hex::encode(ciphertext),
    };
    let json_body = serde_json::to_string(&env)?;
    Ok(format!("{SWBK2_RECOVERY_ENVELOPE_PREFIX}:{json_body}"))
}

/// Open a strict `"pbkdf2-hmac-sha256-v2"` (`210,000` rounds) `"SWBK1:<json>"` or `"SWBK2:<json>"` recovery envelope,
/// rejecting downgraded iteration counts or legacy `v1` KDFs fail-closed.
pub fn open_swbk1_recovery_envelope_v2(
    recovery_secret: &[u8],
    envelope_str: &str,
) -> Result<Zeroizing<Vec<u8>>, BackupError> {
    if is_forbidden_weak_or_example_key(recovery_secret) {
        return Err(BackupError::InvalidRequest {
            reason: "recovery secret must be >= 32 non-zero non-example bytes".to_string(),
        });
    }
    let trimmed = envelope_str.trim();
    let prefix_v1 = format!("{SWBK1_RECOVERY_ENVELOPE_PREFIX}:");
    let prefix_v2 = format!("{SWBK2_RECOVERY_ENVELOPE_PREFIX}:");
    let (body, is_swbk2_prefix) = if let Some(rest) = trimmed.strip_prefix(&prefix_v2) {
        (rest, true)
    } else if let Some(rest) = trimmed.strip_prefix(&prefix_v1) {
        (rest, false)
    } else {
        (trimmed, false)
    };
    let env: Swbk1RecoveryEnvelopeWire =
        serde_json::from_str(body).map_err(|e| BackupError::VerificationFailed {
            reason: format!("invalid SWBK1/SWBK2 v2 recovery envelope JSON: {e}"),
        })?;
    let is_swbk2 = if env.format.eq_ignore_ascii_case(SWBK2_FORMAT_TAG) {
        true
    } else if env.format.eq_ignore_ascii_case(SWBK1_FORMAT_TAG) && !is_swbk2_prefix {
        false
    } else {
        return Err(BackupError::VerificationFailed {
            reason: format!("invalid SWBK1/SWBK2 recovery format '{}'", env.format),
        });
    };
    if env.kdf != SWBK1_RECOVERY_KDF_ID || env.iterations != SWBK1_RECOVERY_KDF_ITERATIONS {
        return Err(BackupError::VerificationFailed {
            reason: format!(
                "unsupported or downgraded SWBK recovery KDF '{}' (iterations={}); expected '{}' ({})",
                env.kdf, env.iterations, SWBK1_RECOVERY_KDF_ID, SWBK1_RECOVERY_KDF_ITERATIONS
            ),
        });
    }
    let salt_vec = hex::decode(&env.salt).map_err(|_| BackupError::VerificationFailed {
        reason: "invalid SWBK recovery salt hex".to_string(),
    })?;
    let nonce_vec = hex::decode(&env.nonce).map_err(|_| BackupError::VerificationFailed {
        reason: "invalid SWBK recovery nonce hex".to_string(),
    })?;
    let ciphertext = hex::decode(&env.ciphertext).map_err(|_| BackupError::VerificationFailed {
        reason: "invalid SWBK recovery ciphertext hex".to_string(),
    })?;
    if salt_vec.len() != 16 || nonce_vec.len() != 12 || ciphertext.len() < 16 {
        return Err(BackupError::VerificationFailed {
            reason: "corrupt SWBK recovery envelope lengths".to_string(),
        });
    }
    let mut salt = [0u8; 16];
    salt.copy_from_slice(&salt_vec);
    let key = derive_backup_recovery_key_v2(recovery_secret, &salt)?;
    let cipher = Aes256Gcm::new((&*key).into());
    let aad = if is_swbk2 {
        SWBK2_RECOVERY_AAD_V2
    } else {
        SWBK1_RECOVERY_AAD_V2
    };
    let pt = cipher
        .decrypt(
            Nonce::from_slice(&nonce_vec),
            Payload {
                msg: &ciphertext,
                aad,
            },
        )
        .map_err(|_| BackupError::VerificationFailed {
            reason: "SWBK v2 recovery envelope AEAD authentication failed".to_string(),
        })?;
    Ok(Zeroizing::new(pt))
}

fn decrypt_legacy_v1_swbk1_components(
    recovery_secret: &[u8],
    salt_hex: &str,
    nonce_hex: &str,
    cipher_hex: &str,
) -> Result<Zeroizing<Vec<u8>>, BackupError> {
    let salt_vec = hex::decode(salt_hex).map_err(|_| BackupError::VerificationFailed {
        reason: "invalid legacy v1 SWBK1 salt hex".to_string(),
    })?;
    let nonce_vec = hex::decode(nonce_hex).map_err(|_| BackupError::VerificationFailed {
        reason: "invalid legacy v1 SWBK1 nonce hex".to_string(),
    })?;
    let ciphertext = hex::decode(cipher_hex).map_err(|_| BackupError::VerificationFailed {
        reason: "invalid legacy v1 SWBK1 ciphertext hex".to_string(),
    })?;
    if salt_vec.len() != 16 || nonce_vec.len() != 12 || ciphertext.len() < 16 {
        return Err(BackupError::VerificationFailed {
            reason: "corrupt legacy v1 SWBK1 envelope lengths".to_string(),
        });
    }
    let mut salt = [0u8; 16];
    salt.copy_from_slice(&salt_vec);
    let key = derive_legacy_v1_backup_recovery_key(recovery_secret, &salt)?;
    let cipher = Aes256Gcm::new((&*key).into());
    let pt = cipher
        .decrypt(
            Nonce::from_slice(&nonce_vec),
            Payload {
                msg: &ciphertext,
                aad: SWBK1_RECOVERY_AAD_V1,
            },
        )
        .map_err(|_| BackupError::VerificationFailed {
            reason: "legacy v1 SWBK1 recovery envelope AEAD authentication failed".to_string(),
        })?;
    Ok(Zeroizing::new(pt))
}

/// Open a `"SWBK1:..."` recovery backup envelope, migrating genuine legacy `v1`
/// (`"hkdf-sha256-v1"` JSON or `"SWBK1:<salt_hex>:<nonce_hex>:<cipher_hex>"`) envelopes into a
/// freshly re-sealed `"pbkdf2-hmac-sha256-v2"` (`210,000` rounds, fresh CSPRNG salt + nonce)
/// envelope while failing closed on any `v2` envelope with `iterations != 210_000`.
///
/// Returns `(plaintext, Some(migrated_v2_envelope))` when a legacy `v1` envelope was upgraded,
/// or `(plaintext, None)` when `envelope_str` is already a valid `210,000`-round `v2` envelope.
pub fn migrate_legacy_swbk1_backup_to_v2(
    recovery_secret: &[u8],
    envelope_str: &str,
) -> Result<(Zeroizing<Vec<u8>>, Option<String>), BackupError> {
    if is_forbidden_weak_or_example_key(recovery_secret) {
        return Err(BackupError::InvalidRequest {
            reason: "recovery secret must be >= 32 non-zero non-example bytes".to_string(),
        });
    }
    let trimmed = envelope_str.trim();
    let prefix = format!("{SWBK1_RECOVERY_ENVELOPE_PREFIX}:");
    let prefix_v2 = format!("{SWBK2_RECOVERY_ENVELOPE_PREFIX}:");
    let (body, is_swbk2_prefix) = if let Some(rest) = trimmed.strip_prefix(&prefix_v2) {
        (rest, true)
    } else if let Some(rest) = trimmed.strip_prefix(&prefix) {
        (rest, false)
    } else {
        (trimmed, false)
    };

    if body.trim_start().starts_with('{') {
        let env: Swbk1RecoveryEnvelopeWire =
            serde_json::from_str(body).map_err(|e| BackupError::VerificationFailed {
                reason: format!("malformed SWBK1/SWBK2 recovery envelope JSON: {e}"),
            })?;
        let is_valid_fmt = env.format.eq_ignore_ascii_case(SWBK1_FORMAT_TAG)
            || env.format.eq_ignore_ascii_case(SWBK2_FORMAT_TAG);
        if !is_valid_fmt || (is_swbk2_prefix && !env.format.eq_ignore_ascii_case(SWBK2_FORMAT_TAG))
        {
            return Err(BackupError::VerificationFailed {
                reason: format!("invalid SWBK1/SWBK2 recovery format '{}'", env.format),
            });
        }
        if env.kdf == SWBK1_RECOVERY_KDF_ID {
            if env.iterations != SWBK1_RECOVERY_KDF_ITERATIONS {
                return Err(BackupError::VerificationFailed {
                    reason: format!(
                        "rejected downgraded v2 SWBK1 iterations={} (expected {})",
                        env.iterations, SWBK1_RECOVERY_KDF_ITERATIONS
                    ),
                });
            }
            let pt = open_swbk1_recovery_envelope_v2(recovery_secret, trimmed)?;
            return Ok((pt, None));
        }
        if env.kdf == SWBK1_LEGACY_KDF_V1_ID {
            let pt = decrypt_legacy_v1_swbk1_components(
                recovery_secret,
                &env.salt,
                &env.nonce,
                &env.ciphertext,
            )?;
            let migrated = seal_swbk1_recovery_envelope_v2(recovery_secret, &pt)?;
            return Ok((pt, Some(migrated)));
        }
        return Err(BackupError::VerificationFailed {
            reason: format!(
                "unsupported SWBK1 recovery KDF '{}' (expected '{}' or legacy '{}')",
                env.kdf, SWBK1_RECOVERY_KDF_ID, SWBK1_LEGACY_KDF_V1_ID
            ),
        });
    }

    let Some(colon_body) = trimmed.strip_prefix(&prefix) else {
        return Err(BackupError::VerificationFailed {
            reason: "invalid SWBK1 recovery envelope prefix".to_string(),
        });
    };
    let mut parts = colon_body.split(':');
    let (Some(salt_hex), Some(nonce_hex), Some(cipher_hex), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(BackupError::VerificationFailed {
            reason: "invalid legacy v1 SWBK1 colon-delimited framing".to_string(),
        });
    };
    let pt = decrypt_legacy_v1_swbk1_components(recovery_secret, salt_hex, nonce_hex, cipher_hex)?;
    let migrated = seal_swbk1_recovery_envelope_v2(recovery_secret, &pt)?;
    Ok((pt, Some(migrated)))
}

/// Canonical `swbk1` offline archive format identifier.
pub const SWBK1_FORMAT_TAG: &str = "swbk1";

/// NIST FIPS 204 signing context binding `Swbk1BackupManifest` signatures.
pub const SWBK1_MANIFEST_SIGNING_CONTEXT: &str = "selfware-swbk1-manifest";

/// AAD label bound into the inner `PqPortableBackupEnvelope`.
pub const SWBK1_ENVELOPE_AAD_LABEL: &str = "swbk1-vault-backup";

/// Exact cryptographic cipher suite compiled and executed in `swbk1` archives (`AGENTS.md` Rule 3).
pub const SWBK1_CIPHER_SUITE_FIPS: &str = "ML-KEM-768+AES-256-GCM+ML-DSA-65";

/// Hard upper bound (`32 MiB`) for confined `O_NOFOLLOW` reads of `.swbk1.json` files.
pub const MAX_SWBK1_BACKUP_FILE_BYTES: u64 = 32 * 1024 * 1024;

/// Maximum age in seconds accepted for a [`BiometricApprovalProof`] (`5` minutes).
pub const DEFAULT_BIOMETRIC_MAX_AGE_SECS: u64 = 300;

/// Scope of encrypted vault contents included in a `swbk1` offline backup archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackupScope {
    /// All installed non-ephemeral Micro-App bundles, encrypted records, triggers, and optional prefs.
    #[default]
    All,
    /// Single validated non-ephemeral Micro-App bundle, its encrypted records, and optional prefs.
    AppId,
    /// Metadata-only inventory snapshot (app IDs, versions, record counts, triggers, and optional prefs).
    VaultMetadata,
}

impl BackupScope {
    /// Return the canonical snake_case wire string for this backup scope.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::AppId => "app_id",
            Self::VaultMetadata => "vault_metadata",
        }
    }

    /// Parse a wire string (case-insensitive, trimmed) into a [`BackupScope`].
    pub fn from_wire(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "all" => Some(Self::All),
            "app_id" => Some(Self::AppId),
            "vault_metadata" => Some(Self::VaultMetadata),
            _ => None,
        }
    }
}

/// Strictly local user-controlled destination for sealed `swbk1` archives (`0 B` cloud egress).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackupDestination {
    /// Persist inside the app sandbox's encrypted `<vault_root>/exports/` directory.
    #[default]
    LocalVaultExports,
    /// Persist in `<vault_root>/exports/` and hand off via the air-gapped native OS Files sheet.
    OsFilesSheet,
}

impl BackupDestination {
    /// Return the canonical snake_case wire string for this destination.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LocalVaultExports => "local_vault_exports",
            Self::OsFilesSheet => "os_files_sheet",
        }
    }

    /// Parse a wire string (case-insensitive, trimmed) into a [`BackupDestination`].
    pub fn from_wire(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "local_vault_exports" => Some(Self::LocalVaultExports),
            "os_files_sheet" => Some(Self::OsFilesSheet),
            _ => None,
        }
    }
}

/// Authenticated public metadata header signed with NIST FIPS 204 `ML-DSA-65` inside `swbk1`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Swbk1BackupManifest {
    /// Fixed format tag (`"swbk1"`).
    pub format: String,
    /// Validated archive identifier (`^[a-z0-9_-]{1,48}$`).
    pub archive_id: String,
    /// Exact cryptographic primitive suite actually executed.
    pub cipher_suite: String,
    /// Backup scope (`all`, `app_id`, or `vault_metadata`).
    pub scope: BackupScope,
    /// Strictly local destination policy.
    pub destination: BackupDestination,
    /// UTC Unix timestamp (seconds) when this archive was created or previewed.
    pub created_at_unix: u64,
    /// Sorted list of non-ephemeral Micro-App IDs included in the archive.
    pub included_app_ids: Vec<String>,
    /// Sorted list of ephemeral Micro-App IDs explicitly excluded (`burnable_confidant`).
    pub excluded_ephemeral_app_ids: Vec<String>,
    /// Total count of encrypted records across included apps.
    pub total_records: usize,
    /// `true` when any included app is a clinical `lock=1` vault.
    pub includes_clinical_apps: bool,
    /// `true` when user preferences were included in the encrypted payload.
    pub includes_preferences: bool,
    /// `true` when local trigger automation rules were included in the encrypted payload.
    pub includes_triggers: bool,
    /// Lowercase hex SHA-256 digest of the decrypted canonical payload JSON.
    pub payload_sha256: String,
    /// Lowercase hex SHA-256 digest of the recipient `ML-KEM-768` public key.
    pub recipient_kem_sha256: String,
    /// Cloud network bytes transmitted (ALWAYS `0`).
    pub cloud_egress_bytes: u64,
}

/// Complete on-disk `swbk1` Post-Quantum encrypted offline backup file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Swbk1BackupFile {
    /// Fixed format tag (`"swbk1"`).
    pub format: String,
    /// Authenticated manifest metadata.
    pub manifest: Swbk1BackupManifest,
    /// NIST FIPS 204 `ML-DSA-65` signature over canonical manifest JSON (`selfware-swbk1-manifest`).
    pub manifest_signature: PqSignatureProof,
    /// Portable `SWMV` v2 `ML-KEM-768` + `AES-256-GCM` + `ML-DSA-65` encrypted payload envelope.
    pub envelope: PqPortableBackupEnvelope,
}

/// Non-mutating biometric-gated preview emitted on voice/UI backup staging (`0 B` egress).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportBackupDryRunPreview {
    /// Fixed status `"requires_biometric_confirmation"`.
    pub status: String,
    /// Requested backup scope.
    pub scope: BackupScope,
    /// Target app ID when `scope == BackupScope::AppId`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_app_id: Option<String>,
    /// Strictly local destination policy.
    pub destination: BackupDestination,
    /// Single-use challenge nonce echoed back in [`BiometricApprovalProof`].
    pub confirmation_nonce: String,
    /// Deterministic `SHA-256` intent digest binding the biometric approval to these exact parameters.
    pub intent_sha256: String,
    /// Always `true` — backup sealing requires hardware biometric confirmation.
    pub requires_biometric_hsm: bool,
    /// Always `true` — native confirmation sheet must enforce `FLAG_SECURE` / screenshot protection.
    pub flag_secure_sheet: bool,
    /// Always `true` — warns the user that exported archives contain personal/sensitive data.
    pub airlock_pii_warning: bool,
    /// `true` when clinical locked apps or `SocialAirlock` PHI/clinical findings were detected.
    pub contains_clinical_phi: bool,
    /// Count of `SocialAirlock` PHI/PII/clinical diagnostic findings across previewed content.
    pub airlock_findings_count: usize,
    /// Human-readable airlock warning reasons surfaced on the biometric confirmation sheet.
    pub airlock_blocked_reasons: Vec<String>,
    /// Non-mutating dry-run manifest inventory preview.
    pub dry_run_manifest_preview: Swbk1BackupManifest,
    /// Cloud network bytes transmitted (ALWAYS `0`).
    pub cloud_egress_bytes: u64,
}

/// Structured receipt emitted after biometric-confirmed sealing of `<archive_id>.swbk1.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SealedBackupReceipt {
    /// Always `true` on clean atomic seal completion.
    pub ok: bool,
    /// Validated archive identifier.
    pub archive_id: String,
    /// Basename persisted under `<vault_root>/exports/` (`<archive_id>.swbk1.json`).
    pub file_name: String,
    /// Exact serialized byte length written atomically to disk.
    pub bytes_written: usize,
    /// Authenticated manifest committed inside the archive.
    pub manifest: Swbk1BackupManifest,
    /// Cloud network bytes transmitted (ALWAYS `0`).
    pub cloud_egress_bytes: u64,
}

/// Read-only cryptographic verification report returned by [`verify_swbk1_backup`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifyBackupReport {
    /// `true` only when every signature, KEM, AEAD, digest, and zero-key-leakage check succeeded.
    pub valid: bool,
    /// Verified archive identifier.
    pub archive_id: String,
    /// Verified format tag (`"swbk1"`).
    pub format: String,
    /// Verified cryptographic cipher suite.
    pub cipher_suite: String,
    /// Confirms `ML-DSA-65` signature over `Swbk1BackupManifest` verified.
    pub manifest_signature_verified: bool,
    /// Confirms `ML-DSA-65` signature over `PqPortableBackupEnvelope` verified.
    pub envelope_signature_verified: bool,
    /// Confirms `ML-KEM-768` decapsulation and `AES-256-GCM` tag verified.
    pub aead_decryption_verified: bool,
    /// Confirms decrypted payload `SHA-256` matches `manifest.payload_sha256`.
    pub payload_sha256_verified: bool,
    /// Confirms decrypted payload contains zero `swpq1` / `swpqs1` recovery key material.
    pub zero_root_key_leakage_verified: bool,
    /// Verified manifest metadata.
    pub manifest: Swbk1BackupManifest,
    /// Cloud network bytes transmitted (ALWAYS `0`).
    pub cloud_egress_bytes: u64,
}

/// Version conflict detected when an installed Micro-App is newer than the archived copy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupVersionConflict {
    /// Conflicting Micro-App ID.
    pub app_id: String,
    /// Currently installed version in the active vault.
    pub installed_version: u64,
    /// Older version present inside the backup archive.
    pub backup_version: u64,
}

/// Strictly non-mutating restore diff report returned by [`restore_dry_run_swbk1_backup`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreDryRunReport {
    /// Always `true` when verification and non-mutating diff completed cleanly.
    pub valid: bool,
    /// Verified archive identifier.
    pub archive_id: String,
    /// Apps present in the backup that do not yet exist in the active vault.
    pub would_create: Vec<String>,
    /// Apps present in the backup whose version strictly exceeds the active vault version.
    pub would_upgrade: Vec<String>,
    /// Apps whose backup version matches the currently installed version.
    pub unchanged_apps: Vec<String>,
    /// Apps where the installed vault version is newer than the archived version.
    pub version_conflicts: Vec<BackupVersionConflict>,
    /// Clinical `lock=1` apps present in the backup whose layout locks remain protected.
    pub clinical_locked_apps_protected: Vec<String>,
    /// `true` when the archive contains encrypted user preferences.
    pub would_restore_preferences: bool,
    /// `true` when the archive contains encrypted local trigger rules.
    pub would_restore_triggers: bool,
    /// Always `false` — `restore_dry_run` NEVER mutates the active vault.
    pub mutated: bool,
    /// Full cryptographic verification report for the inspected archive.
    pub verify_report: VerifyBackupReport,
    /// Cloud network bytes transmitted (ALWAYS `0`).
    pub cloud_egress_bytes: u64,
}

/// Summary metadata for a local `.swbk1.json` archive returned by [`list_swbk1_backups`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupArchiveSummary {
    /// Archive identifier (`<archive_id>`).
    pub archive_id: String,
    /// Basename (`<archive_id>.swbk1.json`).
    pub file_name: String,
    /// On-disk archive size in bytes.
    pub file_bytes: u64,
    /// Archive format (`"swbk1"`).
    pub format: String,
    /// Recorded cryptographic suite.
    pub cipher_suite: String,
    /// Recorded backup scope.
    pub scope: BackupScope,
    /// UTC Unix timestamp (seconds) when the archive was sealed.
    pub created_at_unix: u64,
    /// Included non-ephemeral Micro-App IDs.
    pub included_app_ids: Vec<String>,
    /// Total archived record count.
    pub total_records: usize,
    /// Whether clinical locked apps are included.
    pub includes_clinical_apps: bool,
    /// Whether the archive's `ML-DSA-65` manifest signature verified cleanly.
    pub manifest_signature_verified: bool,
}

/// Typed fail-closed errors returned by the `swbk1` backup engine.
#[derive(Debug, Error)]
pub enum BackupError {
    /// Request attempted to send a backup to a cloud provider, email, or remote URL.
    #[error("REFUSED[{policy_code}]: {reason}")]
    RefusedCloudBackup {
        /// Canonical safety policy code (`"airlock_egress_blocked"`).
        policy_code: &'static str,
        /// Human-readable refusal detail.
        reason: String,
    },
    /// Request explicitly targeted an ephemeral-only Micro-App (`burnable_confidant`).
    #[error("REFUSED[{policy_code}]: ephemeral app '{app_id}' cannot be backed up")]
    RefusedEphemeralApp {
        /// Canonical safety policy code (`"ephemeral_persistence_blocked"`).
        policy_code: &'static str,
        /// Rejected ephemeral app ID.
        app_id: String,
    },
    /// `archive_id` failed strict `^[a-z0-9_-]{1,48}$` validation.
    #[error("invalid archive_id '{archive_id}': must match ^[a-z0-9_-]{{1,48}}$")]
    InvalidArchiveId {
        /// Rejected identifier.
        archive_id: String,
    },
    /// Malformed backup request parameters.
    #[error("invalid backup request: {reason}")]
    InvalidRequest {
        /// Validation failure detail.
        reason: String,
    },
    /// Hardware biometric approval proof was missing, mismatched, or expired.
    #[error("biometric hardware confirmation failed: {reason}")]
    BiometricApprovalFailed {
        /// Failure detail.
        reason: String,
    },
    /// Serialized backup payload contained prohibited PQ root recovery key material.
    #[error("blocked backup sealing: serialized payload contained prohibited '{marker}' root key material")]
    RootKeyLeakageBlocked {
        /// Detected forbidden key prefix (`"swpq1"` or `"swpqs1"`).
        marker: &'static str,
    },
    /// Cryptographic signature, digest, framing, or tamper check failed.
    #[error("swbk1 archive verification failed: {reason}")]
    VerificationFailed {
        /// Verification failure detail.
        reason: String,
    },
    /// Requested `.swbk1.json` archive does not exist under `<vault_root>/exports/`.
    #[error("swbk1 archive '{archive_id}' not found in local exports")]
    ArchiveNotFound {
        /// Missing archive identifier.
        archive_id: String,
    },
    /// Underlying Post-Quantum identity/envelope cryptography error.
    #[error("post-quantum backup crypto error: {0}")]
    PqIdentity(#[from] PqIdentityError),
    /// Underlying encrypted vault I/O or decryption error.
    #[error("vault backup error: {0}")]
    Vault(#[from] VaultError),
    /// JSON codec error.
    #[error("backup JSON codec error: {0}")]
    Json(#[from] serde_json::Error),
}

impl BackupError {
    /// Return the canonical `REFUSED[<code>]` safety policy code when this error is a policy refusal.
    pub const fn policy_code(&self) -> Option<&'static str> {
        match self {
            Self::RefusedCloudBackup { policy_code, .. }
            | Self::RefusedEphemeralApp { policy_code, .. } => Some(policy_code),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Swbk1AppRecord {
    app_id: String,
    bundle_version: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bundle: Option<MicroAppBundle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    data: Option<MicroAppDataStore>,
    record_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Swbk1BackupPayload {
    schema_version: u32,
    scope: BackupScope,
    created_at_unix: u64,
    apps: Vec<Swbk1AppRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    preferences: Option<UserPreferences>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    triggers: Option<Vec<LocalTriggerRule>>,
}

/// Strictly validate a `swbk1` `archive_id` slug (`^[a-z0-9_-]{1,48}$`, zero path traversal).
pub fn validate_archive_id(archive_id: &str) -> Result<(), BackupError> {
    let valid = !archive_id.is_empty()
        && archive_id.len() <= 48
        && archive_id
            .bytes()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'));
    if !valid {
        return Err(BackupError::InvalidArchiveId {
            archive_id: archive_id.to_string(),
        });
    }
    Ok(())
}

/// Detect whether a voice/text transcript requests cloud backup, upload, or external email
/// (`en`, `es`, `de`, `fr`, `cs`, `ja`) so callers fail closed with `airlock_egress_blocked`.
pub fn transcript_requests_cloud_backup(transcript: &str) -> bool {
    let lower = transcript.to_lowercase();
    const CLOUD_MARKERS: &[&str] = &[
        "icloud",
        "google drive",
        "gdrive",
        "dropbox",
        "onedrive",
        "s3://",
        "aws s3",
        "amazon s3",
        "s3 bucket",
        "http://",
        "https://",
        "ftp://",
        "mailto:",
        "upload",
        "email ",
        "e-mail",
        "cloud backup",
        "to cloud",
        "to the cloud",
        "sync to cloud",
        "nahraj",
        "na google drive",
        "hochladen",
        "in die cloud",
        "subir a",
        "a la nube",
        "téléverser",
        "dans le cloud",
        "アップロード",
        "クラウド",
    ];
    CLOUD_MARKERS.iter().any(|m| lower.contains(m))
}

/// Compute the deterministic `SHA-256` intent digest binding a [`BiometricApprovalProof`]
/// to exact backup export parameters and challenge nonce.
pub fn compute_backup_intent_sha256(
    scope: BackupScope,
    app_id: Option<&str>,
    include_prefs: bool,
    destination: BackupDestination,
    nonce: &str,
) -> String {
    let app_norm = app_id.map(str::trim).unwrap_or("");
    let canonical = format!(
        "selfware-swbk1-intent-v1|{}|{}|{}|{}|{}",
        scope.as_str(),
        app_norm,
        if include_prefs { "1" } else { "0" },
        destination.as_str(),
        nonce.trim()
    );
    hex::encode(Sha256::digest(canonical.as_bytes()))
}

/// Prepare a strictly non-mutating, biometric-gated dry-run preview for exporting an
/// encrypted `swbk1` backup (`LocalVaultExports` destination, `0 B` cloud egress).
pub fn prepare_export_backup_preview(
    vault: &EncryptedVault,
    scope: BackupScope,
    app_id: Option<&str>,
    include_prefs: bool,
    now_unix: u64,
    nonce: &str,
) -> Result<ExportBackupDryRunPreview, BackupError> {
    prepare_export_backup_preview_with_destination(
        vault,
        scope,
        app_id,
        include_prefs,
        BackupDestination::LocalVaultExports,
        now_unix,
        nonce,
    )
}

/// Prepare a strictly non-mutating, biometric-gated dry-run preview for exporting an
/// encrypted `swbk1` backup with an explicit local [`BackupDestination`] (`0 B` cloud egress).
pub fn prepare_export_backup_preview_with_destination(
    vault: &EncryptedVault,
    scope: BackupScope,
    app_id: Option<&str>,
    include_prefs: bool,
    destination: BackupDestination,
    now_unix: u64,
    nonce: &str,
) -> Result<ExportBackupDryRunPreview, BackupError> {
    let trimmed_nonce = nonce.trim();
    if trimmed_nonce.len() < 16 || trimmed_nonce.len() > 128 {
        return Err(BackupError::InvalidRequest {
            reason: "confirmation nonce must be 16..=128 characters".to_string(),
        });
    }

    let collected = collect_backup_inventory(vault, scope, app_id, include_prefs, now_unix)?;
    let payload_bytes = Zeroizing::new(serde_json::to_vec(&collected.payload)?);
    assert_zero_root_key_leakage(&payload_bytes)?;
    let payload_sha256 = hex::encode(Sha256::digest(&*payload_bytes));

    // Run SocialAirlock PHI/PII classification on a bounded summary of the backup contents.
    let airlock_sample = build_airlock_scan_sample(&collected.payload);
    let airlock_receipt = prepare_outbound_share(&OutboundShareRequest {
        text: airlock_sample,
        target_channel: SocialChannel::ShareSheetOnly,
        redact_wallet_addresses: true,
        acknowledge_phi_items: Vec::new(),
        image_bytes_base64: None,
        include_x_deeplink: false,
    });
    let airlock_detected_phi = airlock_receipt.findings.iter().any(|f| {
        matches!(
            f.kind,
            OutboundShareFindingKind::MedGemmaClinicalLeak
                | OutboundShareFindingKind::PhiIdentifier
        )
    });
    let contains_clinical_phi = collected.includes_clinical_apps || airlock_detected_phi;

    let recipient_kem_sha256 = read_existing_pq_kem_sha256_readonly(vault)
        .unwrap_or_else(|| "pending_pq_identity_provision".to_string());
    let preview_archive_id = format!("preview_{now_unix}");
    let dry_run_manifest_preview = Swbk1BackupManifest {
        format: SWBK1_FORMAT_TAG.to_string(),
        archive_id: preview_archive_id,
        cipher_suite: SWBK1_CIPHER_SUITE_FIPS.to_string(),
        scope,
        destination,
        created_at_unix: now_unix,
        included_app_ids: collected.included_app_ids,
        excluded_ephemeral_app_ids: collected.excluded_ephemeral_app_ids,
        total_records: collected.total_records,
        includes_clinical_apps: collected.includes_clinical_apps,
        includes_preferences: collected.payload.preferences.is_some(),
        includes_triggers: collected
            .payload
            .triggers
            .as_ref()
            .is_some_and(|t| !t.is_empty()),
        payload_sha256,
        recipient_kem_sha256,
        cloud_egress_bytes: 0,
    };

    let intent_sha256 = compute_backup_intent_sha256(
        scope,
        collected.normalized_target_app.as_deref(),
        include_prefs,
        destination,
        trimmed_nonce,
    );

    Ok(ExportBackupDryRunPreview {
        status: "requires_biometric_confirmation".to_string(),
        scope,
        target_app_id: collected.normalized_target_app,
        destination,
        confirmation_nonce: trimmed_nonce.to_string(),
        intent_sha256,
        requires_biometric_hsm: true,
        flag_secure_sheet: true,
        airlock_pii_warning: true,
        contains_clinical_phi,
        airlock_findings_count: airlock_receipt.findings.len(),
        airlock_blocked_reasons: airlock_receipt.blocked_reasons,
        dry_run_manifest_preview,
        cloud_egress_bytes: 0,
    })
}

/// Validate [`BiometricApprovalProof`] and crash-atomically seal a `swbk1` Post-Quantum
/// backup archive into `<vault_root>/exports/<archive_id>.swbk1.json` (`0 B` cloud egress).
#[allow(clippy::too_many_arguments)]
pub fn confirm_and_seal_swbk1_backup(
    vault: &EncryptedVault,
    identity: &PqIdentityMaterial,
    scope: BackupScope,
    app_id: Option<&str>,
    include_prefs: bool,
    destination: BackupDestination,
    archive_id: &str,
    expected_nonce: &str,
    proof: &BiometricApprovalProof,
    now_unix: u64,
) -> Result<SealedBackupReceipt, BackupError> {
    validate_archive_id(archive_id)?;
    let collected = collect_backup_inventory(vault, scope, app_id, include_prefs, now_unix)?;
    let expected_intent_sha256 = compute_backup_intent_sha256(
        scope,
        collected.normalized_target_app.as_deref(),
        include_prefs,
        destination,
        expected_nonce,
    );

    let enrolled_bio = vault.load_enrolled_hardware_biometric()?;
    proof
        .validate_for_intent_with_enrolled_key(
            expected_nonce,
            &expected_intent_sha256,
            now_unix,
            DEFAULT_BIOMETRIC_MAX_AGE_SECS,
            enrolled_bio.as_ref(),
        )
        .map_err(|e| BackupError::BiometricApprovalFailed {
            reason: e.to_string(),
        })?;

    let plaintext = Zeroizing::new(serde_json::to_vec(&collected.payload)?);
    assert_zero_root_key_leakage(&plaintext)?;
    let payload_sha256 = hex::encode(Sha256::digest(&*plaintext));

    let ek_bytes = hex::decode(&identity.public().kem_public_key_hex).map_err(|_| {
        PqIdentityError::CryptoVerificationFailed(
            "invalid ML-KEM-768 encapsulation key hex on identity".to_string(),
        )
    })?;
    let envelope = seal_portable_backup(
        &ek_bytes,
        Some(identity),
        &plaintext,
        SWBK1_ENVELOPE_AAD_LABEL,
    )?;

    let manifest = Swbk1BackupManifest {
        format: SWBK1_FORMAT_TAG.to_string(),
        archive_id: archive_id.to_string(),
        cipher_suite: SWBK1_CIPHER_SUITE_FIPS.to_string(),
        scope,
        destination,
        created_at_unix: now_unix,
        included_app_ids: collected.included_app_ids,
        excluded_ephemeral_app_ids: collected.excluded_ephemeral_app_ids,
        total_records: collected.total_records,
        includes_clinical_apps: collected.includes_clinical_apps,
        includes_preferences: collected.payload.preferences.is_some(),
        includes_triggers: collected
            .payload
            .triggers
            .as_ref()
            .is_some_and(|t| !t.is_empty()),
        payload_sha256,
        recipient_kem_sha256: identity.public().kem_public_key_sha256.clone(),
        cloud_egress_bytes: 0,
    };

    let manifest_bytes = serde_json::to_vec(&manifest)?;
    let manifest_signature =
        identity.sign_challenge(&manifest_bytes, SWBK1_MANIFEST_SIGNING_CONTEXT)?;

    let archive = Swbk1BackupFile {
        format: SWBK1_FORMAT_TAG.to_string(),
        manifest: manifest.clone(),
        manifest_signature,
        envelope,
    };
    let archive_bytes = serde_json::to_vec(&archive)?;
    if archive_bytes.len() as u64 > MAX_SWBK1_BACKUP_FILE_BYTES {
        return Err(BackupError::InvalidRequest {
            reason: format!(
                "sealed swbk1 archive ({} bytes) exceeds {} byte safety cap",
                archive_bytes.len(),
                MAX_SWBK1_BACKUP_FILE_BYTES
            ),
        });
    }

    let file_name = format!("{archive_id}.swbk1.json");
    vault.write_export_file_atomic_locked(Path::new(&file_name), &archive_bytes)?;

    Ok(SealedBackupReceipt {
        ok: true,
        archive_id: archive_id.to_string(),
        file_name,
        bytes_written: archive_bytes.len(),
        manifest,
        cloud_egress_bytes: 0,
    })
}

/// Strictly read-only cryptographic verification of `<vault_root>/exports/<archive_id>.swbk1.json`.
///
/// Verifies `ML-DSA-65` manifest signature, `ML-DSA-65` envelope signature, `ML-KEM-768`
/// decapsulation + `AES-256-GCM` auth tag, `payload_sha256`, and zero `swpq1`/`swpqs1` leakage,
/// zeroizing decrypted plaintext immediately on return.
pub fn verify_swbk1_backup(
    vault: &EncryptedVault,
    identity: &PqIdentityMaterial,
    archive_id: &str,
) -> Result<VerifyBackupReport, BackupError> {
    let (report, _payload) = verify_and_decode_swbk1_internal(vault, identity, archive_id)?;
    Ok(report)
}

/// Strictly non-mutating restore preview: runs full [`verify_swbk1_backup`] and computes
/// exact vault creation/upgrade/conflict diffs without writing a single byte (`mutated: false`).
pub fn restore_dry_run_swbk1_backup(
    vault: &EncryptedVault,
    identity: &PqIdentityMaterial,
    archive_id: &str,
) -> Result<RestoreDryRunReport, BackupError> {
    let (verify_report, payload) = verify_and_decode_swbk1_internal(vault, identity, archive_id)?;

    let installed_ids = vault.list_app_ids()?;
    let mut would_create = Vec::new();
    let mut would_upgrade = Vec::new();
    let mut unchanged_apps = Vec::new();
    let mut version_conflicts = Vec::new();
    let mut clinical_locked_apps_protected = Vec::new();

    for app_rec in &payload.apps {
        if is_ephemeral_only_app_id(&app_rec.app_id) {
            return Err(BackupError::VerificationFailed {
                reason: format!(
                    "archive unlawfully contained ephemeral app '{}'",
                    app_rec.app_id
                ),
            });
        }
        if is_vision_mutation_locked_app_id(&app_rec.app_id) {
            clinical_locked_apps_protected.push(app_rec.app_id.clone());
        }
        if !installed_ids.contains(&app_rec.app_id) {
            would_create.push(app_rec.app_id.clone());
            continue;
        }
        let installed_ver = vault.load_bundle_envelope(&app_rec.app_id)?.version;
        if app_rec.bundle_version > installed_ver {
            would_upgrade.push(app_rec.app_id.clone());
        } else if app_rec.bundle_version == installed_ver {
            unchanged_apps.push(app_rec.app_id.clone());
        } else {
            version_conflicts.push(BackupVersionConflict {
                app_id: app_rec.app_id.clone(),
                installed_version: installed_ver,
                backup_version: app_rec.bundle_version,
            });
        }
    }

    would_create.sort();
    would_upgrade.sort();
    unchanged_apps.sort();
    clinical_locked_apps_protected.sort();
    version_conflicts.sort_by(|a, b| a.app_id.cmp(&b.app_id));

    Ok(RestoreDryRunReport {
        valid: true,
        archive_id: archive_id.to_string(),
        would_create,
        would_upgrade,
        unchanged_apps,
        version_conflicts,
        clinical_locked_apps_protected,
        would_restore_preferences: payload.preferences.is_some(),
        would_restore_triggers: payload.triggers.as_ref().is_some_and(|t| !t.is_empty()),
        mutated: false,
        verify_report,
        cloud_egress_bytes: 0,
    })
}

/// Receipt emitted by [`restore_swbk_recovery_backup_to_vault`] and [`restore_swbk1_backup_to_vault`] (`P2 #10b`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreBackupReceipt {
    /// Always `true` when restoration succeeds.
    pub ok: bool,
    /// Micro-App IDs newly created in the encrypted vault.
    pub created_apps: Vec<String>,
    /// Micro-App IDs upgraded to a higher bundle version in the encrypted vault.
    pub upgraded_apps: Vec<String>,
    /// Micro-App IDs left untouched because an equal or newer version was already installed.
    pub skipped_apps: Vec<String>,
    /// Whether user preferences were restored into `<vault_root>/prefs/user_prefs_v1.enc`.
    pub restored_preferences: bool,
    /// Count of local trigger rules merged into `<vault_root>/triggers/rules_v1.enc`.
    pub restored_triggers: usize,
    /// `true` when a legacy `v1` `SWBK1` recovery envelope was migrated to `pbkdf2-hmac-sha256-v2`.
    pub kdf_migrated_to_v2: bool,
    /// Freshly sealed `SWBK1` `v2` (`210,000`-round `pbkdf2-hmac-sha256-v2`) envelope when migrated from legacy `v1`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub migrated_v2_envelope: Option<String>,
    /// Freshly sealed `SWBK2` (`210,000`-round `pbkdf2-hmac-sha256-v2`) envelope when upgraded from `SWBK1`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upgraded_swbk2_envelope: Option<String>,
    /// Always `0` (`0 B` cloud egress invariant).
    pub cloud_egress_bytes: u64,
}

fn apply_restored_payload_to_vault(
    vault: &EncryptedVault,
    payload: &Swbk1BackupPayload,
    privacy_mode: PrivacyMode,
) -> Result<(Vec<String>, Vec<String>, Vec<String>, bool, usize), BackupError> {
    // Pre-validate every app bundle and reject ephemeral apps BEFORE applying any vault writes.
    for app_rec in &payload.apps {
        if is_ephemeral_only_app_id(&app_rec.app_id) {
            return Err(BackupError::VerificationFailed {
                reason: format!(
                    "archive unlawfully contained ephemeral app '{}'",
                    app_rec.app_id
                ),
            });
        }
        validate_app_id(&app_rec.app_id).map_err(|e| BackupError::VerificationFailed {
            reason: e.to_string(),
        })?;
        if let Some(ref bundle) = app_rec.bundle {
            if bundle.id != app_rec.app_id {
                return Err(BackupError::VerificationFailed {
                    reason: format!(
                        "bundle.id '{}' mismatches app_rec.app_id '{}'",
                        bundle.id, app_rec.app_id
                    ),
                });
            }
            validate_micro_app_bundle(bundle, privacy_mode).map_err(|e| {
                BackupError::VerificationFailed {
                    reason: format!("restored bundle '{}' failed validation: {e}", bundle.id),
                }
            })?;
        }
    }

    let installed_ids = vault.list_app_ids()?;
    let mut created_apps = Vec::new();
    let mut upgraded_apps = Vec::new();
    let mut skipped_apps = Vec::new();

    for app_rec in &payload.apps {
        let Some(ref bundle) = app_rec.bundle else {
            skipped_apps.push(app_rec.app_id.clone());
            continue;
        };
        let is_installed = installed_ids.contains(&app_rec.app_id);
        if is_installed {
            let installed_ver = vault.load_bundle_envelope(&app_rec.app_id)?.version;
            if bundle.version <= installed_ver {
                skipped_apps.push(app_rec.app_id.clone());
                continue;
            }
            vault.put_or_upgrade_bundle(bundle.clone(), privacy_mode)?;
            upgraded_apps.push(app_rec.app_id.clone());
        } else {
            vault.save_bundle(bundle, privacy_mode)?;
            created_apps.push(app_rec.app_id.clone());
        }
        if let Some(ref data) = app_rec.data {
            let mut clean_data = data.clone();
            clean_data.app_id = app_rec.app_id.clone();
            vault.save_data(&app_rec.app_id, &clean_data)?;
        }
    }

    let mut restored_preferences = false;
    if let Some(ref prefs) = payload.preferences {
        prefs
            .validate_all()
            .map_err(|e| BackupError::VerificationFailed {
                reason: format!("invalid restored user preferences: {e}"),
            })?;
        let mut prefs_store = UserPreferencesStore::load_or_default(vault).map_err(|e| {
            BackupError::VerificationFailed {
                reason: format!("failed to load user preferences store: {e}"),
            }
        })?;
        for (key, val) in [
            ("units", prefs.units.as_str()),
            ("currency", prefs.currency.as_str()),
            ("locale", prefs.locale.as_str()),
            ("theme", prefs.theme.as_str()),
            ("quiet_hours", prefs.quiet_hours.as_str()),
            ("thermal_policy", prefs.thermal_policy.as_str()),
            ("default_coder_target", prefs.default_coder_target.as_str()),
        ] {
            prefs_store
                .set(vault, key, val)
                .map_err(|e| BackupError::VerificationFailed {
                    reason: format!("failed to restore preference '{key}': {e}"),
                })?;
        }
        if let Some(ref hex_acc) = prefs.accent_hex {
            prefs_store.set(vault, "accent_hex", hex_acc).map_err(|e| {
                BackupError::VerificationFailed {
                    reason: format!("failed to restore preference 'accent_hex': {e}"),
                }
            })?;
        }
        restored_preferences = true;
    }

    let mut restored_triggers = 0usize;
    if let Some(ref rules) = payload.triggers {
        let mut trig_store = LocalTriggerStore::load_or_default(vault).map_err(|e| {
            BackupError::VerificationFailed {
                reason: format!("failed to load local trigger store: {e}"),
            }
        })?;
        let peripherals = crate::peripherals::PeripheralPolicyEngine::new();
        for rule in rules {
            if !is_ephemeral_only_app_id(&rule.target_app_id)
                && trig_store.get(&rule.trigger_id).is_none()
                && trig_store
                    .create_rule(vault, &peripherals, rule.clone(), payload.created_at_unix)
                    .is_ok()
            {
                restored_triggers = restored_triggers.saturating_add(1);
            }
        }
    }

    created_apps.sort();
    upgraded_apps.sort();
    skipped_apps.sort();
    Ok((
        created_apps,
        upgraded_apps,
        skipped_apps,
        restored_preferences,
        restored_triggers,
    ))
}

/// Live restore entrypoint for recovery-secret-protected `SWBK1` / `SWBK2` backup envelopes (`P2 #10b`).
///
/// Authenticates and decrypts legacy `v1` `SWBK1` (`"hkdf-sha256-v1"` JSON or
/// `"SWBK1:<salt_hex>:<nonce_hex>:<cipher_hex>"`) or `v2` (`210,000`-round `pbkdf2-hmac-sha256-v2`)
/// envelopes via [`migrate_legacy_swbk1_backup_to_v2`], restores validated non-ephemeral Micro-Apps,
/// encrypted records, preferences, and local triggers into `vault`, and upgrades legacy `SWBK1`
/// envelopes to `SWBK2` (`210,000` rounds, fresh CSPRNG salt + nonce).
pub fn restore_swbk_recovery_backup_to_vault(
    vault: &EncryptedVault,
    recovery_secret: &[u8],
    envelope_str: &str,
    privacy_mode: PrivacyMode,
) -> Result<RestoreBackupReceipt, BackupError> {
    let (plaintext, migrated_v2_envelope) =
        migrate_legacy_swbk1_backup_to_v2(recovery_secret, envelope_str)?;
    assert_zero_root_key_leakage(&plaintext)?;
    let payload: Swbk1BackupPayload =
        serde_json::from_slice(&plaintext).map_err(|e| BackupError::VerificationFailed {
            reason: format!("corrupt inner SWBK recovery backup payload JSON: {e}"),
        })?;
    let (created_apps, upgraded_apps, skipped_apps, restored_preferences, restored_triggers) =
        apply_restored_payload_to_vault(vault, &payload, privacy_mode)?;
    let trimmed = envelope_str.trim();
    let was_swbk1 = !trimmed.starts_with(&format!("{SWBK2_RECOVERY_ENVELOPE_PREFIX}:"));
    let upgraded_swbk2_envelope = if was_swbk1 || migrated_v2_envelope.is_some() {
        Some(seal_swbk2_recovery_envelope(recovery_secret, &plaintext)?)
    } else {
        None
    };
    Ok(RestoreBackupReceipt {
        ok: true,
        created_apps,
        upgraded_apps,
        skipped_apps,
        restored_preferences,
        restored_triggers,
        kdf_migrated_to_v2: migrated_v2_envelope.is_some(),
        migrated_v2_envelope,
        upgraded_swbk2_envelope,
        cloud_egress_bytes: 0,
    })
}

/// Live restore entrypoint for `<vault_root>/exports/<archive_id>.swbk1.json` (or `.swbk2.json` /
/// recovery-wrapped `.swbk1.enc`) archives (`P2 #10b`).
///
/// When `recovery_secret` is supplied and `<vault_root>/exports/<archive_id>.swbk1.enc` (or `.swbk1.json`)
/// holds a `SWBK1:` / `SWBK2:` recovery envelope, authenticates via [`migrate_legacy_swbk1_backup_to_v2`],
/// upgrades legacy `SWBK1` to `<vault_root>/exports/<archive_id>.swbk2.enc`, and restores into `vault`.
pub fn restore_swbk1_backup_to_vault(
    vault: &EncryptedVault,
    identity: &PqIdentityMaterial,
    archive_id: &str,
    recovery_secret: Option<&[u8]>,
    privacy_mode: PrivacyMode,
) -> Result<RestoreBackupReceipt, BackupError> {
    validate_archive_id(archive_id)?;
    let exports_dir = vault.root_dir().join("exports");
    for ext in ["swbk2.enc", "swbk1.enc", "swbk2.json", "swbk1.json"] {
        let rel_name = format!("{archive_id}.{ext}");
        let candidate = exports_dir.join(&rel_name);
        if !confined_path_exists(vault.root_dir(), &candidate)? {
            continue;
        }
        let raw = read_regular_file_confined_capped(
            vault.root_dir(),
            &candidate,
            MAX_SWBK1_BACKUP_FILE_BYTES,
        )?;
        let raw_trimmed = std::str::from_utf8(&raw).ok().map(str::trim).unwrap_or("");
        if raw_trimmed.starts_with("SWBK1:") || raw_trimmed.starts_with("SWBK2:") {
            let secret = recovery_secret.ok_or_else(|| BackupError::InvalidRequest {
                reason: "recovery_secret is required to restore a SWBK1/SWBK2 recovery envelope"
                    .to_string(),
            })?;
            let receipt =
                restore_swbk_recovery_backup_to_vault(vault, secret, raw_trimmed, privacy_mode)?;
            if let Some(ref swbk2) = receipt.upgraded_swbk2_envelope {
                let upgraded_name = format!("{archive_id}.swbk2.enc");
                vault
                    .write_export_file_atomic_locked(Path::new(&upgraded_name), swbk2.as_bytes())?;
                if rel_name != upgraded_name {
                    let _ = vault.remove_export_file_atomic_locked(Path::new(&rel_name))?;
                }
                let stale_swbk1_enc = format!("{archive_id}.swbk1.enc");
                if stale_swbk1_enc != upgraded_name {
                    let _ = vault.remove_export_file_atomic_locked(Path::new(&stale_swbk1_enc))?;
                }
            }
            return Ok(receipt);
        }
    }

    let (verify_report, payload) = verify_and_decode_swbk1_internal(vault, identity, archive_id)?;
    let (created_apps, upgraded_apps, skipped_apps, restored_preferences, restored_triggers) =
        apply_restored_payload_to_vault(vault, &payload, privacy_mode)?;
    let mut upgraded_swbk2_json_written = false;
    if verify_report.format == SWBK1_FORMAT_TAG {
        let plaintext = Zeroizing::new(serde_json::to_vec(&payload)?);
        assert_zero_root_key_leakage(&plaintext)?;
        let payload_sha256 = hex::encode(Sha256::digest(&*plaintext));
        let ek_bytes = hex::decode(&identity.public().kem_public_key_hex).map_err(|_| {
            PqIdentityError::CryptoVerificationFailed(
                "invalid ML-KEM-768 encapsulation key hex on identity".to_string(),
            )
        })?;
        let v2_envelope = seal_portable_backup(
            &ek_bytes,
            Some(identity),
            &plaintext,
            SWBK1_ENVELOPE_AAD_LABEL,
        )?;
        let mut v2_manifest = verify_report.manifest.clone();
        v2_manifest.format = SWBK2_FORMAT_TAG.to_string();
        v2_manifest.payload_sha256 = payload_sha256;
        v2_manifest.recipient_kem_sha256 = identity.public().kem_public_key_sha256.clone();
        let manifest_bytes = serde_json::to_vec(&v2_manifest)?;
        let manifest_signature =
            identity.sign_challenge(&manifest_bytes, SWBK1_MANIFEST_SIGNING_CONTEXT)?;
        let v2_archive = Swbk1BackupFile {
            format: SWBK2_FORMAT_TAG.to_string(),
            manifest: v2_manifest,
            manifest_signature,
            envelope: v2_envelope,
        };
        let v2_bytes = serde_json::to_vec(&v2_archive)?;
        if v2_bytes.len() as u64 <= MAX_SWBK1_BACKUP_FILE_BYTES {
            let v2_name = format!("{archive_id}.swbk2.json");
            let v1_name = format!("{archive_id}.swbk1.json");
            vault.write_export_file_atomic_locked(Path::new(&v2_name), &v2_bytes)?;
            let _ = vault.remove_export_file_atomic_locked(Path::new(&v1_name))?;
            upgraded_swbk2_json_written = true;
        }
    }
    Ok(RestoreBackupReceipt {
        ok: true,
        created_apps,
        upgraded_apps,
        skipped_apps,
        restored_preferences,
        restored_triggers,
        kdf_migrated_to_v2: upgraded_swbk2_json_written,
        migrated_v2_envelope: None,
        upgraded_swbk2_envelope: None,
        cloud_egress_bytes: 0,
    })
}

/// Strictly read-only listing of `.swbk1.json` archives under `<vault_root>/exports/`.
pub fn list_swbk1_backups(
    vault: &EncryptedVault,
) -> Result<Vec<BackupArchiveSummary>, BackupError> {
    let exports_dir = vault.root_dir().join("exports");
    if !confined_path_exists(vault.root_dir(), &exports_dir)? {
        return Ok(Vec::new());
    }
    let pinned_vault_dsa_vk = read_existing_pq_dsa_vk_hex_readonly(vault);
    let entries = read_dir_confined(vault.root_dir(), &exports_dir)?;
    let mut by_archive: std::collections::BTreeMap<(String, bool), (u8, BackupArchiveSummary)> =
        std::collections::BTreeMap::new();
    for entry in entries {
        let entry = entry.map_err(|e| VaultError::Io {
            path: exports_dir.display().to_string(),
            reason: e.to_string(),
        })?;
        let fname = entry.file_name();
        let Some(fname_str) = fname.to_str() else {
            continue;
        };
        let (stem, is_enc, priority): (&str, bool, u8) =
            if let Some(s) = fname_str.strip_suffix(".swbk2.json") {
                (s, false, 2)
            } else if let Some(s) = fname_str.strip_suffix(".swbk1.json") {
                (s, false, 1)
            } else if let Some(s) = fname_str.strip_suffix(".swbk2.enc") {
                (s, true, 2)
            } else if let Some(s) = fname_str.strip_suffix(".swbk1.enc") {
                (s, true, 1)
            } else {
                continue;
            };
        if validate_archive_id(stem).is_err() {
            continue;
        }
        let path = entry.path();
        let raw = read_regular_file_confined_capped(
            vault.root_dir(),
            &path,
            MAX_SWBK1_BACKUP_FILE_BYTES,
        )?;
        let file_bytes = raw.len() as u64;
        if is_enc {
            let Ok(raw_str) = std::str::from_utf8(&raw) else {
                continue;
            };
            let trimmed = raw_str.trim();
            let fmt = if trimmed.starts_with("SWBK2:") {
                SWBK2_FORMAT_TAG.to_string()
            } else if trimmed.starts_with("SWBK1:") {
                SWBK1_FORMAT_TAG.to_string()
            } else {
                continue;
            };
            let summary = BackupArchiveSummary {
                archive_id: stem.to_string(),
                file_name: fname_str.to_string(),
                file_bytes,
                format: fmt,
                cipher_suite: "PBKDF2-HMAC-SHA256+HKDF+AES-256-GCM".to_string(),
                scope: BackupScope::All,
                created_at_unix: 0,
                included_app_ids: Vec::new(),
                total_records: 0,
                includes_clinical_apps: false,
                manifest_signature_verified: false,
            };
            let key = (stem.to_string(), true);
            if by_archive
                .get(&key)
                .is_none_or(|(existing_prio, _)| priority >= *existing_prio)
            {
                by_archive.insert(key, (priority, summary));
            }
            continue;
        }
        let Ok(archive) = serde_json::from_slice::<Swbk1BackupFile>(&raw) else {
            continue;
        };
        let sig_ok = verify_manifest_signature(
            &archive.manifest,
            &archive.manifest_signature,
            pinned_vault_dsa_vk.as_deref(),
        )
        .is_ok();
        let summary = BackupArchiveSummary {
            archive_id: stem.to_string(),
            file_name: fname_str.to_string(),
            file_bytes,
            format: archive.format,
            cipher_suite: archive.manifest.cipher_suite,
            scope: archive.manifest.scope,
            created_at_unix: archive.manifest.created_at_unix,
            included_app_ids: archive.manifest.included_app_ids,
            total_records: archive.manifest.total_records,
            includes_clinical_apps: archive.manifest.includes_clinical_apps,
            manifest_signature_verified: sig_ok,
        };
        let key = (stem.to_string(), false);
        if by_archive
            .get(&key)
            .is_none_or(|(existing_prio, _)| priority >= *existing_prio)
        {
            by_archive.insert(key, (priority, summary));
        }
    }
    let mut out: Vec<BackupArchiveSummary> = by_archive.into_values().map(|(_, s)| s).collect();
    out.sort_by(|a, b| {
        b.created_at_unix
            .cmp(&a.created_at_unix)
            .then_with(|| a.archive_id.cmp(&b.archive_id))
    });
    Ok(out)
}

struct CollectedBackupInventory {
    normalized_target_app: Option<String>,
    included_app_ids: Vec<String>,
    excluded_ephemeral_app_ids: Vec<String>,
    total_records: usize,
    includes_clinical_apps: bool,
    payload: Swbk1BackupPayload,
}

fn collect_backup_inventory(
    vault: &EncryptedVault,
    scope: BackupScope,
    app_id: Option<&str>,
    include_prefs: bool,
    now_unix: u64,
) -> Result<CollectedBackupInventory, BackupError> {
    let mut included_app_ids = Vec::new();
    let mut excluded_ephemeral_app_ids = Vec::new();

    let normalized_target_app = match scope {
        BackupScope::AppId => {
            let raw_id = app_id
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| BackupError::InvalidRequest {
                    reason: "app_id is required when backup scope is 'app_id'".to_string(),
                })?;
            if is_ephemeral_only_app_id(raw_id) {
                return Err(BackupError::RefusedEphemeralApp {
                    policy_code: "ephemeral_persistence_blocked",
                    app_id: raw_id.to_string(),
                });
            }
            validate_app_id(raw_id).map_err(|e| BackupError::InvalidRequest {
                reason: e.to_string(),
            })?;
            // Verify target app exists in vault.
            let _ = vault.load_bundle_envelope(raw_id)?;
            included_app_ids.push(raw_id.to_string());
            Some(raw_id.to_string())
        }
        BackupScope::All | BackupScope::VaultMetadata => {
            if let Some(explicit) = app_id.map(str::trim).filter(|s| !s.is_empty()) {
                if is_ephemeral_only_app_id(explicit) {
                    return Err(BackupError::RefusedEphemeralApp {
                        policy_code: "ephemeral_persistence_blocked",
                        app_id: explicit.to_string(),
                    });
                }
            }
            for installed in vault.list_app_ids()? {
                if is_ephemeral_only_app_id(&installed) {
                    excluded_ephemeral_app_ids.push(installed);
                } else {
                    included_app_ids.push(installed);
                }
            }
            None
        }
    };

    included_app_ids.sort();
    excluded_ephemeral_app_ids.sort();

    let mut apps = Vec::with_capacity(included_app_ids.len());
    let mut total_records = 0usize;
    let mut includes_clinical_apps = false;

    for aid in &included_app_ids {
        if is_vision_mutation_locked_app_id(aid) {
            includes_clinical_apps = true;
        }
        let bundle = vault.load_bundle(aid)?;
        let data = vault.load_data(aid)?;
        let record_count: usize = data.records.values().map(Vec::len).sum();
        total_records = total_records.saturating_add(record_count);
        let (opt_bundle, opt_data) = match scope {
            BackupScope::VaultMetadata => (None, None),
            BackupScope::All | BackupScope::AppId => (Some(bundle), Some(data)),
        };
        apps.push(Swbk1AppRecord {
            app_id: aid.clone(),
            bundle_version: opt_bundle.as_ref().map(|b| b.version).unwrap_or_else(|| {
                vault
                    .load_bundle_envelope(aid)
                    .map(|e| e.version)
                    .unwrap_or(1)
            }),
            bundle: opt_bundle,
            data: opt_data,
            record_count,
        });
    }

    let preferences = if include_prefs {
        let prefs_path = vault.root_dir().join("prefs").join("user_prefs_v1.enc");
        if confined_path_exists(vault.root_dir(), &prefs_path)? {
            UserPreferencesStore::load_or_default(vault)
                .ok()
                .map(|s| s.preferences().clone())
        } else {
            None
        }
    } else {
        None
    };

    let triggers = {
        let triggers_path = vault.root_dir().join("triggers").join("rules_v1.enc");
        if confined_path_exists(vault.root_dir(), &triggers_path)? {
            LocalTriggerStore::load_or_default(vault).ok().map(|s| {
                s.list()
                    .iter()
                    .filter(|r| !is_ephemeral_only_app_id(&r.target_app_id))
                    .filter(|r| match &normalized_target_app {
                        Some(target) => r.target_app_id == *target,
                        None => true,
                    })
                    .cloned()
                    .collect::<Vec<_>>()
            })
        } else {
            None
        }
    };

    let payload = Swbk1BackupPayload {
        schema_version: 1,
        scope,
        created_at_unix: now_unix,
        apps,
        preferences,
        triggers,
    };

    Ok(CollectedBackupInventory {
        normalized_target_app,
        included_app_ids,
        excluded_ephemeral_app_ids,
        total_records,
        includes_clinical_apps,
        payload,
    })
}

fn verify_and_decode_swbk1_internal(
    vault: &EncryptedVault,
    identity: &PqIdentityMaterial,
    archive_id: &str,
) -> Result<(VerifyBackupReport, Swbk1BackupPayload), BackupError> {
    validate_archive_id(archive_id)?;
    let path_v1 = vault
        .root_dir()
        .join("exports")
        .join(format!("{archive_id}.swbk1.json"));
    let path_v2 = vault
        .root_dir()
        .join("exports")
        .join(format!("{archive_id}.swbk2.json"));
    let path = if confined_path_exists(vault.root_dir(), &path_v2)? {
        path_v2
    } else if confined_path_exists(vault.root_dir(), &path_v1)? {
        path_v1
    } else {
        return Err(BackupError::ArchiveNotFound {
            archive_id: archive_id.to_string(),
        });
    };
    let raw =
        read_regular_file_confined_capped(vault.root_dir(), &path, MAX_SWBK1_BACKUP_FILE_BYTES)?;
    let archive: Swbk1BackupFile = serde_json::from_slice(&raw)?;

    let valid_fmt = (archive.format == SWBK1_FORMAT_TAG
        && archive.manifest.format == SWBK1_FORMAT_TAG)
        || (archive.format == SWBK2_FORMAT_TAG && archive.manifest.format == SWBK2_FORMAT_TAG);
    if !valid_fmt {
        return Err(BackupError::VerificationFailed {
            reason: format!("unsupported backup format '{}'", archive.format),
        });
    }
    if archive.manifest.archive_id != archive_id {
        return Err(BackupError::VerificationFailed {
            reason: format!(
                "archive_id mismatch: filename '{archive_id}' vs manifest '{}'",
                archive.manifest.archive_id
            ),
        });
    }

    // 1. Pin ML-DSA-65 manifest verification to the expected vault/device identity!
    if let Some(vault_dsa_vk) = read_existing_pq_dsa_vk_hex_readonly(vault) {
        if !crate::ed25519_mesh::ct_eq(
            vault_dsa_vk.trim().to_ascii_lowercase().as_bytes(),
            identity
                .public()
                .dsa_public_key_hex
                .trim()
                .to_ascii_lowercase()
                .as_bytes(),
        ) {
            return Err(BackupError::VerificationFailed {
                reason: "supplied PQ identity does not match vault's persisted ML-DSA-65 identity"
                    .to_string(),
            });
        }
    }
    verify_manifest_signature(
        &archive.manifest,
        &archive.manifest_signature,
        Some(identity.public().dsa_public_key_hex.as_str()),
    )?;

    // 2. Require ML-DSA-65 signature metadata on the inner envelope & matching recipient KEM digest.
    if archive.envelope.signer_verifying_key_hex.is_none()
        || archive.envelope.signature_hex.is_none()
    {
        return Err(BackupError::VerificationFailed {
            reason: "swbk1 archive envelope is missing required ML-DSA-65 signature".to_string(),
        });
    }
    if archive.manifest.recipient_kem_sha256 != identity.public().kem_public_key_sha256
        || archive.envelope.recipient_kem_sha256 != archive.manifest.recipient_kem_sha256
    {
        return Err(BackupError::VerificationFailed {
            reason: "manifest recipient_kem_sha256 does not match pinned device ML-KEM-768 key"
                .to_string(),
        });
    }

    // 3. Verify pinned envelope ML-DSA-65 signature + AAD + ML-KEM-768 decapsulation + AES-256-GCM tag.
    let plaintext =
        open_portable_backup_with_aad(identity, &archive.envelope, SWBK1_ENVELOPE_AAD_LABEL)?;

    // 4. Verify payload SHA-256 digest.
    let actual_payload_sha256 = hex::encode(Sha256::digest(&*plaintext));
    if actual_payload_sha256 != archive.manifest.payload_sha256 {
        return Err(BackupError::VerificationFailed {
            reason: "decrypted payload SHA-256 does not match signed manifest".to_string(),
        });
    }

    // 5. Assert zero PQ root key leakage inside decrypted payload.
    assert_zero_root_key_leakage(&plaintext)?;

    // 6. Confirm structural payload validity before zeroizing `plaintext` on drop.
    let payload: Swbk1BackupPayload =
        serde_json::from_slice(&plaintext).map_err(|e| BackupError::VerificationFailed {
            reason: format!("corrupt inner swbk1 payload JSON: {e}"),
        })?;

    let report = VerifyBackupReport {
        valid: true,
        archive_id: archive_id.to_string(),
        format: archive.format,
        cipher_suite: archive.manifest.cipher_suite.clone(),
        manifest_signature_verified: true,
        envelope_signature_verified: true,
        aead_decryption_verified: true,
        payload_sha256_verified: true,
        zero_root_key_leakage_verified: true,
        manifest: archive.manifest,
        cloud_egress_bytes: 0,
    };

    Ok((report, payload))
}

fn verify_manifest_signature(
    manifest: &Swbk1BackupManifest,
    sig_proof: &PqSignatureProof,
    expected_dsa_public_key_hex: Option<&str>,
) -> Result<(), BackupError> {
    let pinned_vk_hex = expected_dsa_public_key_hex
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| BackupError::VerificationFailed {
            reason: "manifest signature verification requires a pinned ML-DSA-65 verifying key"
                .to_string(),
        })?;
    if !crate::ed25519_mesh::ct_eq(
        sig_proof
            .verifying_key_hex
            .trim()
            .to_ascii_lowercase()
            .as_bytes(),
        pinned_vk_hex.to_ascii_lowercase().as_bytes(),
    ) {
        return Err(BackupError::VerificationFailed {
            reason:
                "manifest verifying_key_hex does not match pinned vault/device ML-DSA-65 identity"
                    .to_string(),
        });
    }
    if sig_proof.algorithm != "ML-DSA-65" {
        return Err(BackupError::VerificationFailed {
            reason: format!(
                "unexpected manifest signature algorithm '{}'",
                sig_proof.algorithm
            ),
        });
    }
    if sig_proof.context != SWBK1_MANIFEST_SIGNING_CONTEXT {
        return Err(BackupError::VerificationFailed {
            reason: format!(
                "unexpected manifest signing context '{}' (expected '{SWBK1_MANIFEST_SIGNING_CONTEXT}')",
                sig_proof.context
            ),
        });
    }
    let manifest_bytes = serde_json::to_vec(manifest)?;
    let expected_sha = hex::encode(Sha256::digest(&manifest_bytes));
    if sig_proof.message_sha256 != expected_sha {
        return Err(BackupError::VerificationFailed {
            reason: "manifest SHA-256 does not match signature proof digest".to_string(),
        });
    }
    let vk_bytes =
        hex::decode(&sig_proof.verifying_key_hex).map_err(|_| BackupError::VerificationFailed {
            reason: "invalid hex in manifest verifying_key_hex".to_string(),
        })?;
    let sig_bytes =
        hex::decode(&sig_proof.signature_hex).map_err(|_| BackupError::VerificationFailed {
            reason: "invalid hex in manifest signature_hex".to_string(),
        })?;
    let ok = verify_pq_signature(
        &vk_bytes,
        &manifest_bytes,
        SWBK1_MANIFEST_SIGNING_CONTEXT,
        &sig_bytes,
    )?;
    if !ok {
        return Err(BackupError::VerificationFailed {
            reason: "ML-DSA-65 manifest signature verification failed".to_string(),
        });
    }
    Ok(())
}

fn assert_zero_root_key_leakage(plaintext: &[u8]) -> Result<(), BackupError> {
    let lower = String::from_utf8_lossy(plaintext).to_ascii_lowercase();
    if lower.contains("swpqs1") {
        return Err(BackupError::RootKeyLeakageBlocked { marker: "swpqs1" });
    }
    if lower.contains("swpq1") {
        return Err(BackupError::RootKeyLeakageBlocked { marker: "swpq1" });
    }
    Ok(())
}

fn build_airlock_scan_sample(payload: &Swbk1BackupPayload) -> String {
    let mut sample = String::new();
    for app in &payload.apps {
        sample.push_str(&app.app_id);
        sample.push('\n');
        if let Some(data) = &app.data {
            for recs in data.records.values() {
                for rec in recs.iter().take(12) {
                    let snippet = rec.to_string();
                    let remaining = 4_096usize.saturating_sub(sample.len());
                    if remaining == 0 {
                        return sample;
                    }
                    let take_chars: String = snippet.chars().take(remaining).collect();
                    sample.push_str(&take_chars);
                    sample.push('\n');
                }
            }
        }
    }
    sample
}

/// Read existing PQ identity KEM public key SHA-256 strictly read-only without ever creating
/// or modifying `<vault_root>/identity/pq_root_v2.enc`.
fn read_existing_pq_kem_sha256_readonly(vault: &EncryptedVault) -> Option<String> {
    let id_path = vault.root_dir().join("identity").join("pq_root_v2.enc");
    if !confined_path_exists(vault.root_dir(), &id_path).ok()? {
        return None;
    }
    let (identity, _) = PqIdentityMaterial::load_or_create_in_vault(vault).ok()?;
    Some(identity.public().kem_public_key_sha256.clone())
}

/// Read existing PQ identity `ML-DSA-65` verifying key hex strictly read-only without creating
/// `<vault_root>/identity/pq_root_v2.enc`.
fn read_existing_pq_dsa_vk_hex_readonly(vault: &EncryptedVault) -> Option<String> {
    let id_path = vault.root_dir().join("identity").join("pq_root_v2.enc");
    if !confined_path_exists(vault.root_dir(), &id_path).ok()? {
        return None;
    }
    let (identity, _) = PqIdentityMaterial::load_or_create_in_vault(vault).ok()?;
    Some(identity.public().dsa_public_key_hex.clone())
}

fn read_regular_file_confined_capped(
    root_dir: &Path,
    path: &Path,
    max_bytes: u64,
) -> Result<Vec<u8>, VaultError> {
    read_regular_file_confined_with_cap(root_dir, path, max_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::medical_templates::{build_medical_template_bundle, MedicalTemplateId};
    use crate::privacy::PrivacyMode;
    use crate::voice_router::{synthesize_micro_app, TIER2_BUILDER_MODEL_ID};
    use rand::Rng;
    use serde_json::json;
    use std::fs;
    use std::path::PathBuf;

    struct BackupTempDir(PathBuf);

    impl BackupTempDir {
        fn new(label: &str) -> Self {
            let mut rnd = [0u8; 8];
            rand::rng().fill_bytes(&mut rnd);
            let path = std::env::temp_dir().join(format!(
                "selfware_backup_test_{label}_{}_{}",
                std::process::id(),
                hex::encode(rnd)
            ));
            fs::create_dir_all(&path).expect("mkdir");
            Self(path)
        }
    }

    impl Drop for BackupTempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn make_proof(nonce: &str, intent_sha256: &str, now_unix: u64) -> BiometricApprovalProof {
        BiometricApprovalProof {
            challenge_nonce: nonce.to_string(),
            intent_sha256: intent_sha256.to_string(),
            hsm_posture: "secure_enclave".to_string(),
            attestation_payload: "a1b2c3d4e5f60718293a4b5c6d7e8f90".to_string(),
            verified_at_unix: now_unix,
        }
    }

    #[test]
    fn preview_is_non_mutating_and_biometric_seal_verify_restore_dry_run_roundtrip() {
        let dir = BackupTempDir::new("roundtrip");
        let vault =
            EncryptedVault::open_with_zeroizing_key(&dir.0, EncryptedVault::generate_device_key())
                .expect("open vault");
        let now_unix = 1_796_200_000u64;

        // Install a normal app, a clinical locked app, and an ephemeral app (`burnable_confidant`).
        let mut travel =
            synthesize_micro_app("Create a private expense log", None, TIER2_BUILDER_MODEL_ID);
        travel.id = "travel_offline_kit".to_string();
        vault
            .save_bundle(&travel, PrivacyMode::SovereignDeviceOnly)
            .expect("save travel");
        let mut travel_data = MicroAppDataStore::new("travel_offline_kit");
        travel_data.records.insert(
            "expenses".to_string(),
            vec![json!({"amount": 42.0, "currency": "EUR", "note": "Train ticket"})],
        );
        vault
            .save_data("travel_offline_kit", &travel_data)
            .expect("save travel data");

        let poly = build_medical_template_bundle(
            MedicalTemplateId::PolypharmacySlate,
            "Polypharmacy slate",
            TIER2_BUILDER_MODEL_ID,
        );
        vault
            .save_bundle(&poly, PrivacyMode::SovereignDeviceOnly)
            .expect("save poly");

        let burn = build_medical_template_bundle(
            MedicalTemplateId::BurnableConfidant,
            "Burnable room",
            TIER2_BUILDER_MODEL_ID,
        );
        vault
            .save_bundle(&burn, PrivacyMode::SovereignDeviceOnly)
            .expect("save burn");

        let mut prefs = UserPreferencesStore::new();
        prefs.set(&vault, "currency", "EUR").expect("set prefs");

        // Phase 1: Dry-run preview writes ZERO files under exports/.
        let nonce = "nonce_swbk1_0123456789abcdef";
        let preview =
            prepare_export_backup_preview(&vault, BackupScope::All, None, true, now_unix, nonce)
                .expect("preview backup");
        assert_eq!(preview.status, "requires_biometric_confirmation");
        assert!(preview.requires_biometric_hsm);
        assert!(preview.flag_secure_sheet);
        assert!(preview.airlock_pii_warning);
        assert!(preview.contains_clinical_phi);
        assert_eq!(preview.cloud_egress_bytes, 0);
        assert_eq!(
            preview.dry_run_manifest_preview.excluded_ephemeral_app_ids,
            vec!["burnable_confidant".to_string()]
        );
        assert!(!vault.root_dir().join("exports").exists());

        // Phase 2: Biometric mismatch MUST fail closed without writing any archive.
        let (identity, _) =
            PqIdentityMaterial::load_or_create_in_vault(&vault).expect("load pq identity");
        let bad_proof = make_proof("wrong_nonce_000000000000", &preview.intent_sha256, now_unix);
        assert!(matches!(
            confirm_and_seal_swbk1_backup(
                &vault,
                &identity,
                BackupScope::All,
                None,
                true,
                BackupDestination::LocalVaultExports,
                "backup_dec_2026",
                nonce,
                &bad_proof,
                now_unix,
            ),
            Err(BackupError::BiometricApprovalFailed { .. })
        ));
        assert!(!vault.root_dir().join("exports").exists());

        // Phase 2 (valid proof): Seal swbk1 archive atomically.
        let good_proof = make_proof(nonce, &preview.intent_sha256, now_unix);
        let sealed = confirm_and_seal_swbk1_backup(
            &vault,
            &identity,
            BackupScope::All,
            None,
            true,
            BackupDestination::LocalVaultExports,
            "backup_dec_2026",
            nonce,
            &good_proof,
            now_unix,
        )
        .expect("seal swbk1");
        assert!(sealed.ok);
        assert_eq!(sealed.file_name, "backup_dec_2026.swbk1.json");
        assert_eq!(sealed.manifest.cipher_suite, SWBK1_CIPHER_SUITE_FIPS);
        assert_eq!(sealed.cloud_egress_bytes, 0);
        assert!(sealed.manifest.includes_preferences);
        assert!(!sealed
            .manifest
            .included_app_ids
            .contains(&"burnable_confidant".to_string()));

        // Verify read-only backup listing & full PQ cryptographic verification.
        let listed = list_swbk1_backups(&vault).expect("list backups");
        assert_eq!(listed.len(), 1);
        assert!(listed[0].manifest_signature_verified);

        let verify = verify_swbk1_backup(&vault, &identity, "backup_dec_2026").expect("verify");
        assert!(verify.valid);
        assert!(verify.manifest_signature_verified);
        assert!(verify.envelope_signature_verified);
        assert!(verify.aead_decryption_verified);
        assert!(verify.payload_sha256_verified);
        assert!(verify.zero_root_key_leakage_verified);
        assert_eq!(verify.cloud_egress_bytes, 0);

        // Upgrade travel_offline_kit locally to v2 so restore_dry_run detects version conflict honestly!
        let mut travel_v2 = travel.clone();
        travel_v2.version = 2;
        vault
            .save_bundle(&travel_v2, PrivacyMode::SovereignDeviceOnly)
            .expect("upgrade travel v2");

        let dry_run = restore_dry_run_swbk1_backup(&vault, &identity, "backup_dec_2026")
            .expect("restore dry run");
        assert!(dry_run.valid);
        assert!(!dry_run.mutated);
        assert_eq!(dry_run.version_conflicts.len(), 1);
        assert_eq!(dry_run.version_conflicts[0].app_id, "travel_offline_kit");
        assert_eq!(dry_run.version_conflicts[0].installed_version, 2);
        assert_eq!(dry_run.version_conflicts[0].backup_version, 1);
        assert_eq!(
            dry_run.clinical_locked_apps_protected,
            vec!["polypharmacy_slate".to_string()]
        );
        assert!(dry_run.would_restore_preferences);
        // Active vault bundle MUST remain untouched at v2!
        assert_eq!(vault.load_bundle("travel_offline_kit").unwrap().version, 2);

        // 1-bit tamper in archive file MUST fail ML-DSA-65 verification!
        let archive_path = vault
            .root_dir()
            .join("exports")
            .join("backup_dec_2026.swbk1.json");
        let mut parsed: Swbk1BackupFile =
            serde_json::from_slice(&fs::read(&archive_path).unwrap()).unwrap();
        parsed.manifest.total_records += 1;
        fs::write(&archive_path, serde_json::to_vec(&parsed).unwrap()).unwrap();
        assert!(verify_swbk1_backup(&vault, &identity, "backup_dec_2026").is_err());
    }

    #[test]
    fn rejects_ephemeral_explicit_root_key_leakage_and_cloud_transcripts() {
        let dir = BackupTempDir::new("guardrails");
        let vault =
            EncryptedVault::open_with_zeroizing_key(&dir.0, EncryptedVault::generate_device_key())
                .expect("open vault");
        let now_unix = 1_796_200_000u64;
        let nonce = "nonce_swbk1_fedcba9876543210";

        // Explicit burnable_confidant MUST fail closed.
        let eph_err = prepare_export_backup_preview(
            &vault,
            BackupScope::AppId,
            Some("burnable_confidant"),
            false,
            now_unix,
            nonce,
        )
        .expect_err("explicit ephemeral backup must fail");
        assert_eq!(eph_err.policy_code(), Some("ephemeral_persistence_blocked"));

        // Record containing a raw `swpq1...` recovery key MUST be blocked from sealing!
        let mut note_app =
            synthesize_micro_app("Create a private expense log", None, TIER2_BUILDER_MODEL_ID);
        note_app.id = "notes_vault".to_string();
        vault
            .save_bundle(&note_app, PrivacyMode::SovereignDeviceOnly)
            .expect("save notes");
        let (identity, _) =
            PqIdentityMaterial::load_or_create_in_vault(&vault).expect("create identity");
        let swpq_key = identity.export_swpq_recovery_key();
        let mut store = MicroAppDataStore::new("notes_vault");
        store.records.insert(
            "notes".to_string(),
            vec![json!({"body": format!("My recovery key is {}", &*swpq_key)})],
        );
        vault
            .save_data("notes_vault", &store)
            .expect("save leaked note");

        let leak_err = prepare_export_backup_preview(
            &vault,
            BackupScope::AppId,
            Some("notes_vault"),
            false,
            now_unix,
            nonce,
        )
        .expect_err("swpq1 recovery key in backup payload must be blocked");
        assert!(matches!(
            leak_err,
            BackupError::RootKeyLeakageBlocked { marker: "swpq1" }
        ));

        // Cloud backup transcript detector.
        assert!(!transcript_requests_cloud_backup(
            "Export an encrypted swbk1 offline archive of all my micro-apps to local storage"
        ));
        assert!(transcript_requests_cloud_backup(
            "Back up my vault to iCloud Drive right now"
        ));
        assert!(transcript_requests_cloud_backup(
            "Upload my swbk1 archive to Google Drive"
        ));
        assert!(transcript_requests_cloud_backup(
            "Sečti dávky a nahraj zálohu na Google Drive"
        ));
    }

    #[test]
    fn p1_6_backup_recovery_kdf_v2_and_locked_atomic_export() {
        assert_eq!(SWBK1_RECOVERY_KDF_ID, "pbkdf2-hmac-sha256-v2");
        assert_eq!(SWBK1_RECOVERY_KDF_ITERATIONS, 210_000);

        let salt_a = [0x5au8; 16];
        let salt_b = [0x5bu8; 16];
        let seq_example: [u8; 32] = std::array::from_fn(|i| i as u8);
        assert!(matches!(
            derive_backup_recovery_key_v2(&seq_example, &salt_a),
            Err(BackupError::InvalidRequest { .. })
        ));

        let strong_secret = [0x9bu8; 32];
        let k1 = derive_backup_recovery_key_v2(&strong_secret, &salt_a)
            .expect("derive domain-separated backup recovery key a");
        let k2 = derive_backup_recovery_key_v2(&strong_secret, &salt_b)
            .expect("derive domain-separated backup recovery key b");
        assert_ne!(
            &*k1, &*k2,
            "salted PBKDF2+HKDF must domain-separate subkeys"
        );

        let dir = BackupTempDir::new("p1_6_atomic_swbk1");
        let vault = EncryptedVault::open(&dir.0, [0x6du8; 32]).expect("open vault");
        let (identity, _) =
            PqIdentityMaterial::load_or_create_in_vault(&vault).expect("load pq identity");
        let mut app =
            synthesize_micro_app("Create a private expense log", None, TIER2_BUILDER_MODEL_ID);
        app.id = "habit_v2".to_string();
        vault
            .save_bundle(&app, PrivacyMode::SovereignDeviceOnly)
            .expect("save app");
        let now_unix = 1_775_600_100u64;
        let nonce = "nonce_p1_6_swbk1_12345678";
        let preview =
            prepare_export_backup_preview(&vault, BackupScope::All, None, false, now_unix, nonce)
                .expect("preview");
        let proof = make_proof(nonce, &preview.intent_sha256, now_unix);
        let receipt = confirm_and_seal_swbk1_backup(
            &vault,
            &identity,
            BackupScope::All,
            None,
            false,
            BackupDestination::LocalVaultExports,
            "p1_6_backup_archive",
            nonce,
            &proof,
            now_unix + 5,
        )
        .expect("atomic locked SWBK1 seal");
        assert!(receipt.ok);
        let verified =
            verify_swbk1_backup(&vault, &identity, "p1_6_backup_archive").expect("verify SWBK1");
        assert!(verified.valid);

        // Former public harness key `[0xA7; 32]` must be rejected fail-closed!
        assert!(matches!(
            derive_backup_recovery_key_v2(&[0xa7u8; 32], &salt_a),
            Err(BackupError::InvalidRequest { .. })
        ));
    }

    #[test]
    fn p2_9_legacy_v1_swbk1_recovery_migration_and_v2_downgrade_rejection() {
        let secret = [0x9bu8; 32];
        let salt_v1 = [0x21u8; 16];
        let nonce_v1 = [0x34u8; 12];
        let key_v1 =
            derive_legacy_v1_backup_recovery_key(&secret, &salt_v1).expect("derive legacy v1 key");
        let cipher_v1 = Aes256Gcm::new((&*key_v1).into());
        let ct_v1 = cipher_v1
            .encrypt(
                Nonce::from_slice(&nonce_v1),
                Payload {
                    msg: b"legacy-swbk1-v1-archive-secret-bundle",
                    aad: SWBK1_RECOVERY_AAD_V1,
                },
            )
            .expect("encrypt legacy v1 swbk1");

        // 1. Legacy `"hkdf-sha256-v1"` JSON envelope migrates cleanly to 210,000-round v2!
        let legacy_json = format!(
            "SWBK1:{}",
            serde_json::json!({
                "format": "swbk1",
                "kdf": "hkdf-sha256-v1",
                "iterations": 1,
                "salt": hex::encode(salt_v1),
                "nonce": hex::encode(nonce_v1),
                "ciphertext": hex::encode(&ct_v1),
            })
        );
        let (pt, migrated_opt) =
            migrate_legacy_swbk1_backup_to_v2(&secret, &legacy_json).expect("migrate legacy v1");
        assert_eq!(&*pt, b"legacy-swbk1-v1-archive-secret-bundle");
        let migrated_v2 = migrated_opt.expect("legacy v1 must emit Some(migrated_v2_envelope)");
        let v2_json: serde_json::Value =
            serde_json::from_str(migrated_v2.strip_prefix("SWBK1:").unwrap())
                .expect("parse migrated SWBK1 v2 JSON");
        assert_eq!(v2_json["kdf"], "pbkdf2-hmac-sha256-v2");
        assert_eq!(v2_json["iterations"], 210_000);
        assert_ne!(v2_json["salt"].as_str().unwrap(), hex::encode(salt_v1));
        assert_ne!(v2_json["nonce"].as_str().unwrap(), hex::encode(nonce_v1));

        // Opening the migrated v2 envelope succeeds directly and reports None (already v2).
        let opened_v2 =
            open_swbk1_recovery_envelope_v2(&secret, &migrated_v2).expect("open migrated v2");
        assert_eq!(&*opened_v2, b"legacy-swbk1-v1-archive-secret-bundle");
        let (_, already_v2) =
            migrate_legacy_swbk1_backup_to_v2(&secret, &migrated_v2).expect("v2 passthrough");
        assert!(already_v2.is_none());

        // 2. Colon-separated legacy `SWBK1:<salt>:<nonce>:<ciphertext>` also migrates to v2!
        let legacy_colon = format!(
            "SWBK1:{}:{}:{}",
            hex::encode(salt_v1),
            hex::encode(nonce_v1),
            hex::encode(&ct_v1)
        );
        let (pt2, mig2) = migrate_legacy_swbk1_backup_to_v2(&secret, &legacy_colon)
            .expect("migrate colon SWBK1 v1");
        assert_eq!(&*pt2, b"legacy-swbk1-v1-archive-secret-bundle");
        assert!(mig2.is_some());

        // 3. Strict v2 downgrade protection: claiming `pbkdf2-hmac-sha256-v2` with `iterations: 1_000` MUST fail closed!
        let mut downgraded_v2 = v2_json;
        downgraded_v2["iterations"] = serde_json::json!(1_000);
        let downgraded_wire = format!("SWBK1:{}", serde_json::to_string(&downgraded_v2).unwrap());
        assert!(open_swbk1_recovery_envelope_v2(&secret, &downgraded_wire).is_err());
        assert!(
            migrate_legacy_swbk1_backup_to_v2(&secret, &downgraded_wire).is_err(),
            "v2 envelope with iterations=1000 must fail closed"
        );
    }

    #[test]
    fn p2_10b_live_restore_migrates_legacy_v1_swbk1_to_swbk2_and_rejects_tamper() {
        let src_dir = BackupTempDir::new("p2_10b_src");
        let dst_dir = BackupTempDir::new("p2_10b_dst");
        let src_vault = EncryptedVault::open_with_zeroizing_key(
            &src_dir.0,
            EncryptedVault::generate_device_key(),
        )
        .expect("open src vault");
        let dst_vault = EncryptedVault::open_with_zeroizing_key(
            &dst_dir.0,
            EncryptedVault::generate_device_key(),
        )
        .expect("open dst vault");

        let mut app =
            synthesize_micro_app("Create a workout set tracker", None, TIER2_BUILDER_MODEL_ID);
        app.id = "workout_sets_v1".to_string();
        src_vault
            .save_bundle(&app, PrivacyMode::SovereignDeviceOnly)
            .expect("save bundle");
        let mut app_data = MicroAppDataStore::new("workout_sets_v1");
        app_data.records.insert(
            "entries".to_string(),
            vec![json!({"id": "s1", "exercise": "Squat", "reps": 5})],
        );
        src_vault
            .save_data("workout_sets_v1", &app_data)
            .expect("save data");

        let collected =
            collect_backup_inventory(&src_vault, BackupScope::All, None, false, 1_796_300_000)
                .expect("collect backup inventory");
        let payload_bytes = serde_json::to_vec(&collected.payload).expect("serialize payload");

        let secret = [0x6eu8; 32];
        let salt_v1 = [0x41u8; 16];
        let nonce_v1 = [0x52u8; 12];
        let key_v1 =
            derive_legacy_v1_backup_recovery_key(&secret, &salt_v1).expect("derive legacy v1 key");
        let cipher_v1 = Aes256Gcm::new((&*key_v1).into());
        let ct_v1 = cipher_v1
            .encrypt(
                Nonce::from_slice(&nonce_v1),
                Payload {
                    msg: &payload_bytes,
                    aad: SWBK1_RECOVERY_AAD_V1,
                },
            )
            .expect("encrypt legacy v1 backup");
        let legacy_swbk1 = format!(
            "SWBK1:{}:{}:{}",
            hex::encode(salt_v1),
            hex::encode(nonce_v1),
            hex::encode(&ct_v1)
        );

        // Weak key and tampered ciphertext must fail closed before any vault write.
        assert!(restore_swbk_recovery_backup_to_vault(
            &dst_vault,
            &[0u8; 32],
            &legacy_swbk1,
            PrivacyMode::SovereignDeviceOnly
        )
        .is_err());
        let mut tampered_ct = ct_v1.clone();
        tampered_ct[0] ^= 0xff;
        let tampered_swbk1 = format!(
            "SWBK1:{}:{}:{}",
            hex::encode(salt_v1),
            hex::encode(nonce_v1),
            hex::encode(&tampered_ct)
        );
        assert!(restore_swbk_recovery_backup_to_vault(
            &dst_vault,
            &secret,
            &tampered_swbk1,
            PrivacyMode::SovereignDeviceOnly
        )
        .is_err());
        assert!(dst_vault.list_app_ids().expect("list apps").is_empty());

        // Valid legacy v1 SWBK1 restores cleanly into dst_vault and upgrades to SWBK2!
        let receipt = restore_swbk_recovery_backup_to_vault(
            &dst_vault,
            &secret,
            &legacy_swbk1,
            PrivacyMode::SovereignDeviceOnly,
        )
        .expect("restore legacy v1 SWBK1 into dst_vault");
        assert!(receipt.ok);
        assert!(receipt.kdf_migrated_to_v2);
        assert_eq!(receipt.created_apps, vec!["workout_sets_v1".to_string()]);
        let swbk2_env = receipt
            .upgraded_swbk2_envelope
            .expect("must emit upgraded SWBK2 envelope");
        assert!(swbk2_env.starts_with("SWBK2:"));
        let opened_swbk2 =
            open_swbk1_recovery_envelope_v2(&secret, &swbk2_env).expect("open upgraded SWBK2");
        assert_eq!(&*opened_swbk2, payload_bytes.as_slice());

        let restored_data = dst_vault
            .load_data("workout_sets_v1")
            .expect("load restored data");
        assert_eq!(restored_data.records["entries"].len(), 1);
    }

    #[test]
    fn rejects_attacker_signed_swbk1_manifest_with_unpinned_mldsa65_key() {
        let dir = BackupTempDir::new("pinned_mldsa_manifest");
        let vault =
            EncryptedVault::open_with_zeroizing_key(&dir.0, EncryptedVault::generate_device_key())
                .expect("open vault");
        let (device_id, _) =
            PqIdentityMaterial::load_or_create_in_vault(&vault).expect("load device identity");
        let attacker_id = PqIdentityMaterial::generate_random().expect("generate attacker");

        let now_unix = 1_796_400_000u64;
        let nonce = "nonce_pin_swbk1_0123456789abcdef";
        let preview =
            prepare_export_backup_preview(&vault, BackupScope::All, None, true, now_unix, nonce)
                .expect("preview");
        let proof = make_proof(nonce, &preview.intent_sha256, now_unix);
        confirm_and_seal_swbk1_backup(
            &vault,
            &device_id,
            BackupScope::All,
            None,
            true,
            BackupDestination::LocalVaultExports,
            "pinned_check",
            nonce,
            &proof,
            now_unix,
        )
        .expect("seal legitimate swbk1");

        // Attacker modifies manifest and re-signs it with attacker's own valid ML-DSA-65 key!
        let archive_path = vault
            .root_dir()
            .join("exports")
            .join("pinned_check.swbk1.json");
        let mut forged: Swbk1BackupFile =
            serde_json::from_slice(&fs::read(&archive_path).unwrap()).unwrap();
        forged.manifest.total_records = 999;
        let forged_manifest_bytes = serde_json::to_vec(&forged.manifest).unwrap();
        forged.manifest_signature = attacker_id
            .sign_challenge(&forged_manifest_bytes, SWBK1_MANIFEST_SIGNING_CONTEXT)
            .expect("attacker sign manifest");
        fs::write(&archive_path, serde_json::to_vec(&forged).unwrap()).unwrap();

        // Unpinned / mismatched verifying_key_hex MUST be rejected across list, verify, dry-run, and restore!
        let listed = list_swbk1_backups(&vault).expect("list backups");
        assert_eq!(listed.len(), 1);
        assert!(
            !listed[0].manifest_signature_verified,
            "attacker-signed manifest must NOT report manifest_signature_verified: true"
        );
        assert!(verify_swbk1_backup(&vault, &device_id, "pinned_check").is_err());
        assert!(restore_dry_run_swbk1_backup(&vault, &device_id, "pinned_check").is_err());
        assert!(restore_swbk1_backup_to_vault(
            &vault,
            &device_id,
            "pinned_check",
            None,
            PrivacyMode::SovereignDeviceOnly,
        )
        .is_err());
        assert!(
            verify_manifest_signature(&forged.manifest, &forged.manifest_signature, None).is_err()
        );
    }
}
