//! Pure-Rust Zero-Cloud Sovereign Mesh Cryptography (`ed25519_mesh`).
//!
//! Self-contained cryptographic primitives for `selfware-mobile` private LAN and
//! USB device pairing, built with zero external crypto crates beyond `sha2` and
//! `zeroize`:
//! - Constant-time byte comparison (`ct_eq`)
//! - RFC 2104 `HMAC-SHA256` (`hmac_sha256`)
//! - RFC 6238 6-digit `TOTP-SHA256` (`totp_6digit`, `verify_totp_window`)
//! - RFC 8032 pure-Rust `Ed25519` over `GF(2^255 - 19)` extended twisted Edwards
//!   coordinates (`ed25519_public_key`, `ed25519_sign`, `ed25519_verify`)
//! - FIPS 186-4 / SEC 1 pure-Rust NIST P-256 (`secp256r1`) `ECDSA-SHA256` verification
//!   and RFC 6979 deterministic signing (`p256_verify_sha256`, `p256_sign_sha256_rfc6979`,
//!   `HardwareBiometricAttestationProof`)
//! - `selfware://mesh/pair?v=1&ep=...&pk=...&sec=...&fp=...` QR/URI codec (`MeshPairingUri`)

use std::collections::BTreeSet;
use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256, Sha384, Sha512};
use zeroize::Zeroizing;

/// Default RFC 6238 TOTP time-step duration in seconds.
pub const DEFAULT_TOTP_STEP_SECS: u64 = 30;

/// Default allowed TOTP clock-skew window (`±1` step).
pub const DEFAULT_TOTP_SKEW_STEPS: u64 = 1;

/// Canonical URI prefix for Selfware Sovereign Mesh QR pairing links.
pub const MESH_PAIRING_URI_PREFIX: &str = "selfware://mesh/pair?";

/// Supported Sovereign Mesh pairing URI protocol version.
pub const MESH_PAIRING_URI_VERSION: u32 = 1;

/// Length in bytes of an Ed25519 secret seed.
pub const ED25519_SEED_LEN: usize = 32;

/// Length in bytes of a compressed Ed25519 public key.
pub const ED25519_PUBLIC_KEY_LEN: usize = 32;

/// Length in bytes of an Ed25519 signature (`R || S`).
pub const ED25519_SIGNATURE_LEN: usize = 64;

/// Typed errors returned by hex decoding and [`MeshPairingUri`] parsing/formatting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MeshCryptoError {
    /// Hex string had an odd number of characters or an unexpected decoded byte length.
    InvalidHexLength {
        /// Expected byte count (or `0` when any even hex length was expected).
        expected_bytes: usize,
        /// Observed character count in the input string.
        actual_chars: usize,
    },
    /// Hex string contained a non-hexadecimal byte at `index`.
    InvalidHexCharacter {
        /// Zero-based byte offset of the invalid character.
        index: usize,
    },
    /// Pairing URI was syntactically malformed or failed cryptographic validation.
    InvalidPairingUri {
        /// Human-readable failure reason (never echoes raw secrets).
        reason: String,
    },
}

impl fmt::Display for MeshCryptoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidHexLength {
                expected_bytes,
                actual_chars,
            } => {
                if *expected_bytes == 0 {
                    write!(f, "hex string must have even length, got {actual_chars}")
                } else {
                    write!(
                        f,
                        "expected {} hex chars ({expected_bytes} bytes), got {actual_chars}",
                        expected_bytes * 2
                    )
                }
            }
            Self::InvalidHexCharacter { index } => {
                write!(f, "invalid hexadecimal character at byte offset {index}")
            }
            Self::InvalidPairingUri { reason } => {
                write!(f, "invalid mesh pairing URI: {reason}")
            }
        }
    }
}

impl std::error::Error for MeshCryptoError {}

/// Compare two byte slices in constant time with respect to their contents.
///
/// Returns `false` immediately if `a.len() != b.len()`; otherwise XOR-accumulates
/// every byte through `std::hint::black_box` to prevent short-circuit optimization.
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff = std::hint::black_box(diff | (x ^ y));
    }
    std::hint::black_box(diff) == 0
}

/// Encode a byte slice as lowercase ASCII hexadecimal without external crate overhead.
pub fn hex_encode(bytes: &[u8]) -> String {
    const LUT: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(LUT[(b >> 4) as usize] as char);
        out.push(LUT[(b & 0x0f) as usize] as char);
    }
    out
}

fn decode_hex_nibble(b: u8, index: usize) -> Result<u8, MeshCryptoError> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err(MeshCryptoError::InvalidHexCharacter { index }),
    }
}

/// Decode an even-length ASCII hexadecimal string into a `Vec<u8>`.
pub fn hex_decode(hex_str: &str) -> Result<Vec<u8>, MeshCryptoError> {
    let raw = hex_str.trim().as_bytes();
    if !raw.len().is_multiple_of(2) {
        return Err(MeshCryptoError::InvalidHexLength {
            expected_bytes: 0,
            actual_chars: raw.len(),
        });
    }
    let mut out = Vec::with_capacity(raw.len() / 2);
    let mut i = 0usize;
    while i < raw.len() {
        let hi = decode_hex_nibble(raw[i], i)?;
        let lo = decode_hex_nibble(raw[i + 1], i + 1)?;
        out.push((hi << 4) | lo);
        i += 2;
    }
    Ok(out)
}

/// Decode an ASCII hexadecimal string into a fixed-size byte array `[u8; N]`.
pub fn hex_decode_exact<const N: usize>(hex_str: &str) -> Result<[u8; N], MeshCryptoError> {
    let raw = hex_str.trim().as_bytes();
    if raw.len() != N * 2 {
        return Err(MeshCryptoError::InvalidHexLength {
            expected_bytes: N,
            actual_chars: raw.len(),
        });
    }
    let mut out = [0u8; N];
    for (idx, slot) in out.iter_mut().enumerate() {
        let hi = decode_hex_nibble(raw[idx * 2], idx * 2)?;
        let lo = decode_hex_nibble(raw[idx * 2 + 1], idx * 2 + 1)?;
        *slot = (hi << 4) | lo;
    }
    Ok(out)
}

/// Compute the 32-byte `SHA-256` digest of `data`.
pub fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    out.copy_from_slice(&Sha256::digest(data));
    out
}

/// Compute the 64-character lowercase hexadecimal `SHA-256` digest of `data`.
pub fn sha256_hex(data: &[u8]) -> String {
    hex_encode(&sha256_bytes(data))
}

/// Compute RFC 2104 `HMAC-SHA256(key, msg)` using zeroized 64-byte inner/outer pads.
pub fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut key_block = Zeroizing::new([0u8; 64]);
    if key.len() > 64 {
        let hashed = Sha256::digest(key);
        key_block[..32].copy_from_slice(&hashed);
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }

    let mut ipad = Zeroizing::new([0x36u8; 64]);
    let mut opad = Zeroizing::new([0x5cu8; 64]);
    for i in 0..64 {
        ipad[i] ^= key_block[i];
        opad[i] ^= key_block[i];
    }

    let mut inner = Sha256::new();
    inner.update(*ipad);
    inner.update(msg);
    let inner_digest = Zeroizing::new(<[u8; 32]>::from(inner.finalize()));

    let mut outer = Sha256::new();
    outer.update(*opad);
    outer.update(*inner_digest);
    let mut out = [0u8; 32];
    out.copy_from_slice(&outer.finalize());
    out
}

fn totp_6digit_for_counter(secret: &[u8], counter: u64) -> String {
    let mac = hmac_sha256(secret, &counter.to_be_bytes());
    let offset = (mac[31] & 0x0f) as usize;
    let code = u32::from_be_bytes([
        mac[offset] & 0x7f,
        mac[offset + 1],
        mac[offset + 2],
        mac[offset + 3],
    ]) % 1_000_000;
    format!("{code:06}")
}

/// Compute an RFC 6238 6-digit `TOTP-SHA256` code at `unix_ms` with step size `step_secs`.
///
/// Guards against zero `step_secs` by clamping to `1` second minimum.
pub fn totp_6digit(secret: &[u8], unix_ms: u64, step_secs: u64) -> String {
    let step = step_secs.max(1);
    let counter = (unix_ms / 1000) / step;
    totp_6digit_for_counter(secret, counter)
}

/// Verify an RFC 6238 6-digit `TOTP-SHA256` `code` within `±skew_steps` around `unix_ms`.
///
/// Evaluates every candidate step in the bounded window (`skew_steps <= 8`) using
/// [`ct_eq`] and returns `Some(matched_step_counter)` on match so callers can record
/// the consumed step counter for TOTP replay protection.
pub fn verify_totp_window(
    secret: &[u8],
    code: &str,
    unix_ms: u64,
    step_secs: u64,
    skew_steps: u64,
) -> Option<u64> {
    let candidate = code.trim();
    if candidate.len() != 6 || !candidate.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let step = step_secs.max(1);
    let center = (unix_ms / 1000) / step;
    let skew = skew_steps.min(8);
    let start = center.saturating_sub(skew);
    let end = center.saturating_add(skew);

    let mut matched: Option<u64> = None;
    for counter in start..=end {
        let expected = totp_6digit_for_counter(secret, counter);
        if ct_eq(expected.as_bytes(), candidate.as_bytes()) {
            // Prefer the step closest to `center` if multiple steps ever collided.
            if matched.is_none_or(|prev| counter.abs_diff(center) < prev.abs_diff(center)) {
                matched = Some(counter);
            }
        }
    }
    matched
}

/// Build the canonical transcript signed and MACed during `POST /api/mesh/pair`.
pub fn build_pair_transcript(
    device_id: &str,
    device_public_key_hex: &str,
    totp_code: &str,
    timestamp_ms: u64,
) -> String {
    let pk_lower = device_public_key_hex.trim().to_ascii_lowercase();
    format!("selfware-mesh-pair:v1:{device_id}:{pk_lower}:{totp_code}:{timestamp_ms}")
}

/// Build the canonical acknowledgment transcript signed by the desktop hub in `POST /api/mesh/pair` responses.
pub fn build_paired_ack_transcript(
    device_id: &str,
    device_public_key_hex: &str,
    timestamp_ms: u64,
) -> String {
    let pk_lower = device_public_key_hex.trim().to_ascii_lowercase();
    format!("selfware-mesh-paired-ack:v1:{device_id}:{pk_lower}:{timestamp_ms}")
}

/// Build the canonical `v2` acknowledgment transcript signed by the desktop hub in
/// `POST /api/mesh/pair` responses when `request_challenge_nonce` is supplied (`B-P2-3` / `CM-6`).
pub fn build_paired_ack_transcript_v2(
    device_id: &str,
    device_public_key_hex: &str,
    timestamp_ms: u64,
    request_challenge_nonce_hex: &str,
) -> String {
    let pk_lower = device_public_key_hex.trim().to_ascii_lowercase();
    let nonce_lower = request_challenge_nonce_hex.trim().to_ascii_lowercase();
    format!("selfware-mesh-paired-ack:v2:{device_id}:{pk_lower}:{timestamp_ms}:{nonce_lower}")
}

/// Validate an optional pairing request challenge nonce (`32..=128` ASCII hexadecimal characters).
pub fn validate_request_challenge_nonce_hex(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if !(32..=128).contains(&trimmed.len()) {
        return Err(format!(
            "request_challenge_nonce must be 32..=128 hex characters, got {}",
            trimmed.len()
        ));
    }
    if !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(
            "request_challenge_nonce must contain only ASCII hexadecimal characters".to_string(),
        );
    }
    Ok(trimmed.to_ascii_lowercase())
}

/// Verify the desktop hub's Ed25519 signature over the `POST /api/mesh/pair` acknowledgment (`B-P2-3` / `CM-6`).
///
/// - When `expected_request_nonce_hex` is `Some(nonce)`: validates `nonce` (`32..=128` hex chars) and
///   verifies **strictly** against [`build_paired_ack_transcript_v2`], returning `Ok(2)` and rejecting
///   any replayed `v1` signature, empty/malformed nonce, or mismatched nonce.
/// - When `expected_request_nonce_hex` is `None`: verifies against legacy [`build_paired_ack_transcript`]
///   (`v1`), returning `Ok(1)`.
pub fn verify_paired_ack_signature(
    pinned_desktop_pk: &[u8; 32],
    device_id: &str,
    device_public_key_hex: &str,
    timestamp_ms: u64,
    expected_request_nonce_hex: Option<&str>,
    desktop_sig: &[u8; 64],
) -> Result<u8, String> {
    if !is_valid_ed25519_public_key(pinned_desktop_pk) {
        return Err(
            "pinned desktop Ed25519 public key is non-canonical or small-order".to_string(),
        );
    }
    let dev_id = device_id.trim();
    if dev_id.is_empty() || dev_id.contains(':') {
        return Err("device_id must be non-empty without ':'".to_string());
    }
    let dev_pk = hex_decode_exact::<32>(device_public_key_hex.trim())
        .map_err(|e| format!("invalid device_public_key_hex: {e}"))?;
    if timestamp_ms == 0 {
        return Err("timestamp_ms must be > 0".to_string());
    }
    let pk_lower = hex_encode(&dev_pk);
    match expected_request_nonce_hex {
        Some(raw_nonce) => {
            let nonce_lower = validate_request_challenge_nonce_hex(raw_nonce)?;
            let tx_v2 =
                build_paired_ack_transcript_v2(dev_id, &pk_lower, timestamp_ms, &nonce_lower);
            if !ed25519_verify(pinned_desktop_pk, tx_v2.as_bytes(), desktop_sig) {
                return Err(
                    "Ed25519 signature verification failed on pair-ack v2 transcript (mismatched request_challenge_nonce or replayed pre-revocation ack)"
                        .to_string(),
                );
            }
            Ok(2)
        }
        None => {
            let tx_v1 = build_paired_ack_transcript(dev_id, &pk_lower, timestamp_ms);
            if !ed25519_verify(pinned_desktop_pk, tx_v1.as_bytes(), desktop_sig) {
                return Err(
                    "Ed25519 signature verification failed on pair-ack v1 transcript".to_string(),
                );
            }
            Ok(1)
        }
    }
}

/// Build the canonical transcript signed by a paired device for `POST /api/mesh/offload`.
pub fn build_offload_transcript(
    device_id: &str,
    request_id: &str,
    timestamp_ms: u64,
    prompt_sha256: &str,
) -> String {
    let digest = prompt_sha256.trim().to_ascii_lowercase();
    format!("selfware-mesh-offload:v1:{device_id}:{request_id}:{timestamp_ms}:{digest}")
}

/// Build the canonical transcript signed by a paired device for `POST /api/mesh/vault/sync`.
pub fn build_vault_sync_transcript(
    device_id: &str,
    app_id: &str,
    artifact_kind: &str,
    version: u64,
    blob_sha256: &str,
    timestamp_ms: u64,
) -> String {
    let digest = blob_sha256.trim().to_ascii_lowercase();
    format!(
        "selfware-mesh-vault-sync:v1:{device_id}:{app_id}:{artifact_kind}:{version}:{digest}:{timestamp_ms}"
    )
}

/// Build the canonical transcript signed by a paired device for `GET /api/mesh/approvals`.
pub fn build_poll_approvals_transcript(device_id: &str, timestamp_ms: u64) -> String {
    format!("selfware-mesh-poll-approvals:v1:{device_id}:{timestamp_ms}")
}

/// Build the canonical transcript signed by the desktop hub in `GET /api/mesh/approvals` responses.
pub fn build_poll_approvals_ack_transcript(
    device_id: &str,
    request_ts_ms: u64,
    polled_at_unix_ms: u64,
    count: usize,
    approvals_digest_sha256: &str,
) -> String {
    let dev = device_id.trim();
    let digest_lower = approvals_digest_sha256.trim().to_ascii_lowercase();
    format!(
        "selfware-mesh-poll-ack:v1:{dev}:{request_ts_ms}:{polled_at_unix_ms}:{count}:{digest_lower}"
    )
}

/// Build the canonical transcript signed by the desktop hub in `POST /api/mesh/approvals/:id/decide` responses (`P0 #3` v2).
#[allow(clippy::too_many_arguments)]
pub fn build_decide_ack_transcript(
    approval_id: &str,
    device_id: &str,
    decision: &str,
    permission_answer: &str,
    payload_sha256: &str,
    toctou_mode: &str,
    toctou_verified: bool,
    workspace_toctou_verified: bool,
    closure_toctou_verified: bool,
    idempotent_replay: bool,
    hardware_attestation_verified: bool,
    decided_at_unix_ms: u64,
    cloud_bytes_sent: u64,
) -> String {
    let appr = approval_id.trim();
    let dev = device_id.trim();
    let decision_lower = decision.trim().to_ascii_lowercase();
    let permission_answer_lower = permission_answer.trim().to_ascii_lowercase();
    let payload_sha256_lower = payload_sha256.trim().to_ascii_lowercase();
    let toctou_mode_lower = toctou_mode.trim().to_ascii_lowercase();
    format!(
        "selfware-mesh-decide-ack:v2:{appr}:{dev}:{decision_lower}:{permission_answer_lower}:{payload_sha256_lower}:{toctou_mode_lower}:{toctou_verified}:{workspace_toctou_verified}:{closure_toctou_verified}:{idempotent_replay}:{hardware_attestation_verified}:{decided_at_unix_ms}:{cloud_bytes_sent}"
    )
}

/// Validate an Apple App ID in `<TeamID>.<BundleID>` format (e.g. `A1B2C3D4E5.design.selfware.substrate`),
/// requiring a `4..=16`-character uppercase ASCII alphanumeric `TeamID` followed by `.` and at least
/// two non-empty bundle identifier segments.
pub fn validate_apple_app_id(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 256 || trimmed.chars().any(char::is_control) {
        return Err(
            "Apple App Attest app_id must be non-empty <TeamID>.<BundleID> (<= 256 chars)"
                .to_string(),
        );
    }
    let parts: Vec<&str> = trimmed.split('.').collect();
    if parts.len() < 3 {
        return Err(
            "Apple App Attest app_id must have <TeamID>.<BundleID> format with at least two bundle ID segments"
                .to_string(),
        );
    }
    let team_id = parts[0];
    if !(4..=16).contains(&team_id.len())
        || !team_id
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
    {
        return Err(
            "Apple App Attest app_id TeamID must be 4..=16 uppercase ASCII alphanumeric characters"
                .to_string(),
        );
    }
    for seg in &parts[1..] {
        if seg.is_empty()
            || !seg.as_bytes()[0].is_ascii_alphanumeric()
            || !seg
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(format!(
                "invalid bundle identifier segment '{seg}' in Apple App Attest app_id"
            ));
        }
    }
    Ok(trimmed.to_string())
}

/// Build the canonical colon-delimited transcript signed for `POST /api/mesh/approvals/:id/decide`.
pub fn build_approval_decision_transcript(
    approval_id: &str,
    payload_sha256: &str,
    decision: &str,
    timestamp_ms: u64,
    biometric_modality: &str,
) -> String {
    let digest = payload_sha256.trim().to_ascii_lowercase();
    let dec = decision.trim().to_ascii_lowercase();
    let modality = biometric_modality.trim().to_ascii_lowercase();
    format!("{approval_id}:{digest}:{dec}:{timestamp_ms}:{modality}")
}

/// Build the canonical transcript signed by a paired device's transport Ed25519 key
/// during `POST /api/mesh/pair` to enroll its dedicated hardware-biometric public key.
pub fn build_biometric_key_bind_transcript(
    device_id: &str,
    device_public_key_hex: &str,
    biometric_pubkey_hex: &str,
    timestamp_ms: u64,
) -> String {
    let dev = device_id.trim();
    let pk = device_public_key_hex.trim().to_ascii_lowercase();
    let bio_pk = biometric_pubkey_hex.trim().to_ascii_lowercase();
    format!("selfware-mesh-biometric-bind:v1:{dev}:{pk}:{bio_pk}:{timestamp_ms}")
}

/// Build the canonical transcript signed by the paired device's dedicated hardware-biometric
/// key (Secure Enclave / StrongBox) over the server-issued `biometric_challenge_nonce`
/// for `POST /api/mesh/approvals/:id/decide`.
pub fn build_biometric_assertion_transcript(
    device_id: &str,
    approval_id: &str,
    biometric_challenge_nonce: &str,
    payload_sha256: &str,
    decision: &str,
    timestamp_ms: u64,
    biometric_modality: &str,
) -> String {
    let dev = device_id.trim();
    let appr = approval_id.trim();
    let nonce = biometric_challenge_nonce.trim().to_ascii_lowercase();
    let digest = payload_sha256.trim().to_ascii_lowercase();
    let dec = decision.trim().to_ascii_lowercase();
    let modality = biometric_modality.trim().to_ascii_lowercase();
    format!(
        "selfware-mesh-biometric-assertion:v1:{dev}:{appr}:{nonce}:{digest}:{dec}:{timestamp_ms}:{modality}"
    )
}

/// Explicit TOCTOU verification scope reported by desktop `DeviceMeshHub` on remote
/// approval cards and `POST /api/mesh/approvals/:id/decide` acknowledgments (`P1 #7b`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MeshApprovalToctouMode {
    /// Desktop `WorkspaceFileRevalidator` re-read all target files via `O_NOFOLLOW` under the commit lock.
    WorkspaceFiles,
    /// Desktop closure / shell workspace baseline revalidator verified the staged digest at decision time.
    Closure,
    /// No TOCTOU revalidator ran or verification failed.
    #[default]
    None,
}

impl MeshApprovalToctouMode {
    /// Canonical wire string (`"workspace_files"`, `"closure"`, or `"none"`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::WorkspaceFiles => "workspace_files",
            Self::Closure => "closure",
            Self::None => "none",
        }
    }
}

/// Verified desktop `POST /api/mesh/approvals/:id/decide` acknowledgment parsed on mobile (`P0 #3`, `P1 #7b`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifiedMeshApprovalDecisionAck {
    /// Terminal card status (`"decided"`).
    pub status: String,
    /// `true` when the response reconciled a duplicate `/decide` network retry from the same live device.
    pub idempotent_replay: bool,
    /// Decided `approval_id`.
    pub approval_id: String,
    /// Canonical decision (`"once"` or `"deny"`).
    pub decision: String,
    /// Canonical desktop permission answer (`"once"` or `"deny"`).
    pub permission_answer: String,
    /// Lowercase 64-char `SHA-256` payload digest verified at decision commit time.
    pub payload_sha256: String,
    /// Explicit TOCTOU verification scope (`WorkspaceFiles` or `Closure` on `"once"`; `None` allowed only on `"deny"`).
    pub toctou_mode: MeshApprovalToctouMode,
    /// `true` when pre-commit TOCTOU revalidation ran and verified clean (`true` required on `"once"`).
    pub toctou_verified: bool,
    /// `true` ONLY when `toctou_mode == MeshApprovalToctouMode::WorkspaceFiles` and `toctou_verified == true`.
    pub workspace_toctou_verified: bool,
    /// `true` when `toctou_mode == MeshApprovalToctouMode::Closure` and `toctou_verified == true`.
    pub closure_toctou_verified: bool,
    /// Desktop verified the P-256 hardware biometric signature over the challenge nonce.
    pub biometric_verified: bool,
    /// Desktop verified enrolled platform hardware attestation against its active trust store.
    pub hardware_attestation_verified: bool,
    /// Paired `device_id` recorded as the decision signer.
    pub decided_by_device_id: String,
    /// Authoritative desktop commit timestamp in Unix milliseconds (preserved across idempotent replays).
    pub server_commit_timestamp_ms: u64,
    /// Authoritative `decided_at_unix_ms` signed in `selfware-mesh-decide-ack:v2` (`== server_commit_timestamp_ms`).
    pub decided_at_unix_ms: u64,
    /// Verified 128-char hex desktop Ed25519 signature over `selfware-mesh-decide-ack:v2`.
    pub desktop_signature_hex: String,
}

/// Verified pending approval card parsed from `GET /api/mesh/approvals` (`P0 #3`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifiedMeshPendingApprovalCard {
    /// Approval card identifier (`4..=64` slug chars, no `:`).
    pub approval_id: String,
    /// Lowercase 64-char `SHA-256` payload digest bound to the staged tool call.
    pub payload_sha256: String,
    /// Lowercase challenge nonce bound into hardware biometric assertion transcripts.
    pub biometric_challenge_nonce: String,
    /// Server card expiration timestamp in Unix milliseconds.
    pub expires_at_ms: u64,
    /// Advertised TOCTOU verification scope (`"workspace_files"`, `"closure"`, or `"none"`).
    #[serde(default)]
    pub toctou_mode: MeshApprovalToctouMode,
    /// Optional tool name displayed on the approval card.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
}

/// Audience-aware verified pending approval card parsed from `GET /api/mesh/approvals` (`P3`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifiedPolledApprovalCard {
    /// Approval card identifier (`4..=64` slug chars, no `:`).
    pub approval_id: String,
    /// Lowercase 64-char `SHA-256` payload digest bound to the staged tool call.
    pub payload_sha256: String,
    /// Lowercase challenge nonce bound into hardware biometric assertion transcripts.
    pub biometric_challenge_nonce: String,
    /// Server card expiration timestamp in Unix milliseconds.
    pub expires_at_ms: u64,
    /// Advertised TOCTOU verification scope (`"workspace_files"`, `"closure"`, or `"none"`).
    #[serde(default)]
    pub toctou_mode: MeshApprovalToctouMode,
    /// Optional tool name displayed on the approval card.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
    /// Optional paired `device_id` to which this approval card is audience-bound (`P3`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_device_id: Option<String>,
}

impl From<VerifiedPolledApprovalCard> for VerifiedMeshPendingApprovalCard {
    fn from(card: VerifiedPolledApprovalCard) -> Self {
        Self {
            approval_id: card.approval_id,
            payload_sha256: card.payload_sha256,
            biometric_challenge_nonce: card.biometric_challenge_nonce,
            expires_at_ms: card.expires_at_ms,
            toctou_mode: card.toctou_mode,
            tool_name: card.tool_name,
        }
    }
}

/// Verified desktop `GET /api/mesh/approvals` poll response (`P0 #3`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifiedMeshPollApprovalsAck {
    /// Verified pending approval cards.
    pub approvals: Vec<VerifiedMeshPendingApprovalCard>,
    /// Verified card count (`== approvals.len()`).
    pub count: usize,
    /// Client poll request timestamp signed into `selfware-mesh-poll-ack:v1`.
    pub request_ts_ms: u64,
    /// Desktop poll execution timestamp in Unix milliseconds.
    pub polled_at_unix_ms: u64,
    /// Recomputed & signature-verified lowercase 64-char `SHA-256` digest of `approvals`.
    pub approvals_digest_sha256: String,
    /// Verified 128-char hex desktop Ed25519 signature over `selfware-mesh-poll-ack:v1`.
    pub desktop_signature_hex: String,
}

/// Compute the canonical `SHA-256` hex digest over ordered pending approval cards
/// returned in `GET /api/mesh/approvals` (`P0 #3`).
pub fn compute_poll_approvals_digest_sha256(
    approvals: &[VerifiedMeshPendingApprovalCard],
) -> String {
    let joined = approvals
        .iter()
        .map(|card| {
            format!(
                "{}:{}:{}:{}",
                card.approval_id,
                card.payload_sha256.trim().to_ascii_lowercase(),
                card.biometric_challenge_nonce.trim().to_ascii_lowercase(),
                card.expires_at_ms
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    sha256_hex(joined.as_bytes())
}

#[derive(Deserialize)]
struct RawPendingCardModeWire {
    #[serde(default)]
    toctou_mode: Option<String>,
}

/// Parse the advertised [`MeshApprovalToctouMode`] from a polled `PendingApprovalCard` JSON object.
pub fn parse_mesh_pending_approval_card_toctou_mode(
    card_json: &str,
) -> Result<MeshApprovalToctouMode, String> {
    let parsed: RawPendingCardModeWire = serde_json::from_str(card_json)
        .map_err(|e| format!("invalid PendingApprovalCard JSON: {e}"))?;
    match parsed
        .toctou_mode
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        None | Some("") | Some("none") => Ok(MeshApprovalToctouMode::None),
        Some("workspace_files") => Ok(MeshApprovalToctouMode::WorkspaceFiles),
        Some("closure") => Ok(MeshApprovalToctouMode::Closure),
        Some(other) => Err(format!("unknown PendingApprovalCard toctou_mode '{other}'")),
    }
}

fn verify_desktop_identity_pins(
    pinned_desktop_pk: &[u8; 32],
    supplied_desktop_pk_hex: Option<&str>,
    supplied_desktop_fp_hex: Option<&str>,
    context: &str,
) -> Result<(), String> {
    if let Some(raw_dpk) = supplied_desktop_pk_hex {
        let trimmed = raw_dpk.trim();
        if trimmed.is_empty() {
            return Err(format!(
                "{context} desktop_public_key_hex must not be empty"
            ));
        }
        let supplied_pk = hex_decode_exact::<32>(trimmed)
            .map_err(|e| format!("invalid {context} desktop_public_key_hex: {e}"))?;
        if !ct_eq(&supplied_pk, pinned_desktop_pk) {
            return Err(format!(
                "{context} desktop_public_key_hex mismatches vaulted pinned desktop Ed25519 key"
            ));
        }
    }
    if let Some(raw_fp) = supplied_desktop_fp_hex {
        let trimmed_fp = raw_fp.trim().to_ascii_lowercase();
        if trimmed_fp.len() != 64 || !trimmed_fp.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!(
                "invalid {context} desktop_fingerprint_hex (expected exact 64 hex chars)"
            ));
        }
        let computed_fp = ed25519_fingerprint_hex(pinned_desktop_pk);
        if !ct_eq(computed_fp.as_bytes(), trimmed_fp.as_bytes()) {
            return Err(format!(
                "{context} desktop_fingerprint_hex mismatches vaulted pinned desktop fingerprint"
            ));
        }
    }
    Ok(())
}

#[derive(Deserialize)]
struct RawDecideAckWire {
    status: String,
    #[serde(default)]
    idempotent_replay: bool,
    approval_id: String,
    decision: String,
    permission_answer: Option<String>,
    payload_sha256: String,
    toctou_mode: Option<String>,
    toctou_verified: bool,
    workspace_toctou_verified: Option<bool>,
    closure_toctou_verified: Option<bool>,
    #[serde(default)]
    biometric_verified: bool,
    #[serde(default)]
    hardware_attestation_verified: bool,
    decided_by_device_id: String,
    server_commit_timestamp_ms: Option<u64>,
    decided_at_unix_ms: Option<u64>,
    desktop_public_key_hex: Option<String>,
    desktop_fingerprint_hex: Option<String>,
    desktop_signature_hex: Option<String>,
    cloud_bytes_sent: Option<u64>,
}

/// Parse and cryptographically verify a desktop `POST /api/mesh/approvals/:id/decide` JSON response (`P0 #3`, `P1 #7b`).
///
/// Enforces strict 3-way decision binding by default (`expected_approval_id`, `expected_decision`,
/// and `expected_payload_sha256` must all be non-empty; missing/empty expectations fail closed with
/// `"missing_expected_decision_binding"`). Use [`parse_and_verify_mesh_decide_response_with_binding_policy`]
/// only when a caller explicitly opts into `require_strict_decision_binding == false`.
#[allow(clippy::too_many_arguments)]
pub fn parse_and_verify_mesh_decide_response(
    response_json: &str,
    expected_desktop_public_key_hex: &str,
    expected_approval_id: Option<&str>,
    expected_device_id: &str,
    expected_decision: Option<&str>,
    expected_payload_sha256: Option<&str>,
    expected_approval_expires_at_ms: Option<u64>,
    client_now_unix_ms: Option<u64>,
) -> Result<VerifiedMeshApprovalDecisionAck, String> {
    parse_and_verify_mesh_decide_response_with_binding_policy(
        response_json,
        expected_desktop_public_key_hex,
        expected_approval_id,
        expected_device_id,
        expected_decision,
        expected_payload_sha256,
        expected_approval_expires_at_ms,
        client_now_unix_ms,
        true,
    )
}

/// Canonical alias for [`parse_and_verify_mesh_decide_response`] used by cross-platform
/// `selfware_mesh_golden_vectors_v2` protocol conformance suites (`P1 #5`).
#[allow(clippy::too_many_arguments)]
pub fn parse_and_verify_mesh_decision_ack(
    response_json: &str,
    expected_desktop_public_key_hex: &str,
    expected_approval_id: Option<&str>,
    expected_device_id: &str,
    expected_decision: Option<&str>,
    expected_payload_sha256: Option<&str>,
    expected_approval_expires_at_ms: Option<u64>,
    client_now_unix_ms: Option<u64>,
) -> Result<VerifiedMeshApprovalDecisionAck, String> {
    parse_and_verify_mesh_decide_response(
        response_json,
        expected_desktop_public_key_hex,
        expected_approval_id,
        expected_device_id,
        expected_decision,
        expected_payload_sha256,
        expected_approval_expires_at_ms,
        client_now_unix_ms,
    )
}

/// Parse and cryptographically verify a desktop `POST /api/mesh/approvals/:id/decide` JSON response
/// with configurable strict 3-way expectation binding (`require_strict_decision_binding`).
#[allow(clippy::too_many_arguments)]
pub fn parse_and_verify_mesh_decide_response_with_binding_policy(
    response_json: &str,
    expected_desktop_public_key_hex: &str,
    expected_approval_id: Option<&str>,
    expected_device_id: &str,
    expected_decision: Option<&str>,
    expected_payload_sha256: Option<&str>,
    expected_approval_expires_at_ms: Option<u64>,
    client_now_unix_ms: Option<u64>,
    require_strict_decision_binding: bool,
) -> Result<VerifiedMeshApprovalDecisionAck, String> {
    if require_strict_decision_binding {
        let has_appr = expected_approval_id
            .map(str::trim)
            .is_some_and(|s| !s.is_empty());
        let has_dec = expected_decision
            .map(str::trim)
            .is_some_and(|s| !s.is_empty());
        let has_sha = expected_payload_sha256
            .map(str::trim)
            .is_some_and(|s| !s.is_empty());
        if !(has_appr && has_dec && has_sha) {
            return Err(
                "missing_expected_decision_binding: expected_approval_id, expected_decision, and expected_payload_sha256 must all be non-empty"
                    .to_string(),
            );
        }
    }
    let raw_val: serde_json::Value = serde_json::from_str(response_json)
        .map_err(|e| format!("invalid /decide response JSON: {e}"))?;
    let Some(raw_obj) = raw_val.as_object() else {
        return Err("invalid /decide response JSON: expected JSON object".to_string());
    };
    if !raw_obj.contains_key("cloud_bytes_sent") {
        return Err("/decide response missing explicit cloud_bytes_sent == 0".to_string());
    }
    let wire: RawDecideAckWire = serde_json::from_value(raw_val)
        .map_err(|e| format!("invalid /decide response JSON: {e}"))?;

    let pinned_desktop_pk = hex_decode_exact::<32>(expected_desktop_public_key_hex.trim())
        .map_err(|e| format!("invalid pinned expected_desktop_public_key_hex: {e}"))?;

    if wire.status.trim() != "decided" {
        return Err(format!(
            "expected /decide response status 'decided', got '{}'",
            wire.status.trim()
        ));
    }
    match wire.cloud_bytes_sent {
        Some(0) => {}
        Some(n) => {
            return Err(format!(
                "zero-cloud invariant violated in /decide response: cloud_bytes_sent={n}"
            ));
        }
        None => {
            return Err("/decide response missing explicit cloud_bytes_sent == 0".to_string());
        }
    }
    if !wire.biometric_verified || !wire.hardware_attestation_verified {
        return Err(
            "/decide response missing verified hardware biometric attestation flags".to_string(),
        );
    }

    let approval_id = wire.approval_id.trim().to_string();
    if approval_id.is_empty() || approval_id.contains(':') {
        return Err("/decide response approval_id must be non-empty without ':'".to_string());
    }
    if let Some(exp_id) = expected_approval_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if approval_id != exp_id {
            return Err(format!(
                "/decide response approval_id '{approval_id}' mismatches expected '{exp_id}'"
            ));
        }
    }

    let exp_dev = expected_device_id.trim();
    if exp_dev.is_empty() {
        return Err("expected_device_id must not be empty for /decide verification".to_string());
    }
    let decided_by = wire.decided_by_device_id.trim().to_string();
    if decided_by.is_empty() {
        return Err("/decide response decided_by_device_id must not be empty".to_string());
    }
    if decided_by != exp_dev {
        return Err(format!(
            "/decide response decided_by_device_id '{decided_by}' mismatches expected '{exp_dev}'"
        ));
    }

    let decision = match wire.decision.trim().to_ascii_lowercase().as_str() {
        "once" => "once".to_string(),
        "deny" => "deny".to_string(),
        other => {
            return Err(format!(
                "invalid /decide response decision '{other}' (expected 'once' or 'deny')"
            ))
        }
    };
    let permission_answer = match wire.permission_answer.as_deref() {
        Some(ans) => {
            let norm = ans.trim().to_ascii_lowercase();
            if norm != decision {
                return Err(format!(
                    "/decide response permission_answer '{norm}' mismatches decision '{decision}'"
                ));
            }
            norm
        }
        None => {
            return Err("/decide response missing explicit permission_answer".to_string());
        }
    };
    if let Some(exp_dec) = expected_decision.map(str::trim).filter(|s| !s.is_empty()) {
        let exp_lower = exp_dec.to_ascii_lowercase();
        let exp_norm = match exp_lower.as_str() {
            "once" | "approve_once" => "once",
            "deny" | "reject" => "deny",
            other => other,
        };
        if decision != exp_norm {
            return Err(format!(
                "/decide response decision '{decision}' mismatches expected '{exp_norm}'"
            ));
        }
    }

    let mode = match wire
        .toctou_mode
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("workspace_files") => MeshApprovalToctouMode::WorkspaceFiles,
        Some("closure") => MeshApprovalToctouMode::Closure,
        Some("none") => MeshApprovalToctouMode::None,
        Some(other) => {
            return Err(format!("unsupported /decide toctou_mode '{other}'"));
        }
        None => {
            return Err("/decide response missing explicit toctou_mode".to_string());
        }
    };
    let ws_flag = wire
        .workspace_toctou_verified
        .ok_or_else(|| "/decide response missing explicit workspace_toctou_verified".to_string())?;
    let closure_flag = wire
        .closure_toctou_verified
        .ok_or_else(|| "/decide response missing explicit closure_toctou_verified".to_string())?;

    if decision == "once" {
        if mode == MeshApprovalToctouMode::None {
            return Err(
                "/decide response reported toctou_mode 'none' on 'once': refusing unverified decision"
                    .to_string(),
            );
        }
        if !wire.toctou_verified {
            return Err("/decide response reported toctou_verified == false on 'once'".to_string());
        }
        match mode {
            MeshApprovalToctouMode::WorkspaceFiles => {
                if !ws_flag {
                    return Err(
                        "/decide response toctou_mode 'workspace_files' requires workspace_toctou_verified == true"
                            .to_string(),
                    );
                }
            }
            MeshApprovalToctouMode::Closure => {
                if ws_flag {
                    return Err(
                        "dishonest /decide response: toctou_mode 'closure' must not claim workspace_toctou_verified == true"
                            .to_string(),
                    );
                }
                if !closure_flag {
                    return Err(
                        "/decide response toctou_mode 'closure' requires closure_toctou_verified == true"
                            .to_string(),
                    );
                }
            }
            MeshApprovalToctouMode::None => unreachable!("rejected above"),
        }
    } else {
        // `decision == "deny"`: `toctou_mode == "none"` / `toctou_verified == false` permitted ONLY here,
        // while still forbidding contradictory/dishonest flag combinations.
        match mode {
            MeshApprovalToctouMode::None => {
                if wire.toctou_verified || ws_flag || closure_flag {
                    return Err(
                        "dishonest /decide 'deny' response: toctou_mode 'none' cannot claim verified TOCTOU flags"
                            .to_string(),
                    );
                }
            }
            MeshApprovalToctouMode::Closure => {
                if ws_flag {
                    return Err(
                        "dishonest /decide response: toctou_mode 'closure' must not claim workspace_toctou_verified == true"
                            .to_string(),
                    );
                }
                if wire.toctou_verified != closure_flag {
                    return Err(
                        "/decide 'deny' response with toctou_mode 'closure' has inconsistent toctou_verified vs closure_toctou_verified"
                            .to_string(),
                    );
                }
            }
            MeshApprovalToctouMode::WorkspaceFiles => {
                if wire.toctou_verified {
                    if !ws_flag {
                        return Err(
                            "/decide response toctou_mode 'workspace_files' with toctou_verified == true requires workspace_toctou_verified == true"
                                .to_string(),
                        );
                    }
                } else if ws_flag || closure_flag {
                    return Err(
                        "/decide 'deny' response with toctou_verified == false cannot claim workspace/closure TOCTOU verified"
                            .to_string(),
                    );
                }
            }
        }
    }

    let payload_bytes = hex_decode_exact::<32>(&wire.payload_sha256)
        .map_err(|e| format!("invalid /decide payload_sha256: {e}"))?;
    let payload_sha256 = hex_encode(&payload_bytes);
    if let Some(exp_sha) = expected_payload_sha256
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
    {
        if !ct_eq(payload_sha256.as_bytes(), exp_sha.as_bytes()) {
            return Err(
                "/decide response payload_sha256 mismatches expected staged digest".to_string(),
            );
        }
    }

    let server_commit_ts = wire
        .server_commit_timestamp_ms
        .filter(|&ts| ts > 0)
        .ok_or_else(|| {
            "/decide response missing non-zero server_commit_timestamp_ms".to_string()
        })?;
    let decided_at_unix_ms = wire
        .decided_at_unix_ms
        .filter(|&ts| ts > 0)
        .ok_or_else(|| "/decide response missing non-zero decided_at_unix_ms".to_string())?;
    if server_commit_ts != decided_at_unix_ms {
        return Err(format!(
            "/decide response server_commit_timestamp_ms ({server_commit_ts}) != decided_at_unix_ms ({decided_at_unix_ms})"
        ));
    }
    if let Some(exp_expires_ms) = expected_approval_expires_at_ms {
        if decided_at_unix_ms >= exp_expires_ms {
            return Err(format!(
                "/decide response decided_at_unix_ms ({decided_at_unix_ms}) >= expected_approval_expires_at_ms ({exp_expires_ms})"
            ));
        }
    }
    if let Some(now_ms) = client_now_unix_ms {
        if decided_at_unix_ms > now_ms.saturating_add(120_000) {
            return Err(format!(
                "/decide response decided_at_unix_ms ({decided_at_unix_ms}) exceeds client_now_unix_ms + 120_000 ({})",
                now_ms.saturating_add(120_000)
            ));
        }
    }

    verify_desktop_identity_pins(
        &pinned_desktop_pk,
        wire.desktop_public_key_hex.as_deref(),
        wire.desktop_fingerprint_hex.as_deref(),
        "/decide response",
    )?;
    let raw_sig = wire
        .desktop_signature_hex
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "/decide response missing desktop_signature_hex".to_string())?;
    let desktop_sig = hex_decode_exact::<64>(raw_sig)
        .map_err(|e| format!("invalid /decide desktop_signature_hex: {e}"))?;
    let decide_ack_tx = build_decide_ack_transcript(
        &approval_id,
        &decided_by,
        &decision,
        &permission_answer,
        &payload_sha256,
        mode.as_str(),
        wire.toctou_verified,
        ws_flag,
        closure_flag,
        wire.idempotent_replay,
        wire.hardware_attestation_verified,
        decided_at_unix_ms,
        0,
    );
    if !ed25519_verify(&pinned_desktop_pk, decide_ack_tx.as_bytes(), &desktop_sig) {
        return Err(
            "Ed25519 signature verification failed on /decide desktop_signature_hex over selfware-mesh-decide-ack:v2"
                .to_string(),
        );
    }

    Ok(VerifiedMeshApprovalDecisionAck {
        status: "decided".to_string(),
        idempotent_replay: wire.idempotent_replay,
        approval_id,
        decision,
        permission_answer,
        payload_sha256,
        toctou_mode: mode,
        toctou_verified: wire.toctou_verified,
        workspace_toctou_verified: ws_flag,
        closure_toctou_verified: closure_flag,
        biometric_verified: true,
        hardware_attestation_verified: true,
        decided_by_device_id: decided_by,
        server_commit_timestamp_ms: server_commit_ts,
        decided_at_unix_ms,
        desktop_signature_hex: hex_encode(&desktop_sig),
    })
}

#[derive(Deserialize)]
struct RawPollCardWire {
    approval_id: String,
    payload_sha256: String,
    biometric_challenge_nonce: String,
    expires_at_ms: u64,
    #[serde(default)]
    toctou_mode: Option<String>,
    #[serde(default)]
    tool_name: Option<String>,
    #[serde(default)]
    target_device_id: Option<String>,
}

#[derive(Deserialize)]
struct RawPollAckWire {
    approvals: Vec<RawPollCardWire>,
    count: usize,
    #[serde(default, alias = "request_timestamp_ms")]
    request_ts_ms: Option<u64>,
    #[serde(default)]
    device_id: Option<String>,
    polled_at_unix_ms: u64,
    approvals_digest_sha256: String,
    desktop_public_key_hex: Option<String>,
    desktop_fingerprint_hex: Option<String>,
    desktop_signature_hex: Option<String>,
    cloud_bytes_sent: Option<u64>,
}

/// Parse and cryptographically verify a desktop `GET /api/mesh/approvals` JSON response (`P0 #3`).
pub fn parse_and_verify_mesh_poll_response(
    response_json: &str,
    expected_desktop_public_key_hex: &str,
    expected_device_id: &str,
    expected_poll_request_timestamp_ms: u64,
) -> Result<VerifiedMeshPollApprovalsAck, String> {
    let raw_val: serde_json::Value = serde_json::from_str(response_json)
        .map_err(|e| format!("invalid /approvals poll response JSON: {e}"))?;
    let Some(raw_obj) = raw_val.as_object() else {
        return Err("invalid /approvals poll response JSON: expected JSON object".to_string());
    };
    if !raw_obj.contains_key("cloud_bytes_sent") {
        return Err("/approvals poll response missing explicit cloud_bytes_sent == 0".to_string());
    }
    let wire: RawPollAckWire = serde_json::from_value(raw_val)
        .map_err(|e| format!("invalid /approvals poll response JSON: {e}"))?;

    let pinned_desktop_pk = hex_decode_exact::<32>(expected_desktop_public_key_hex.trim())
        .map_err(|e| format!("invalid pinned expected_desktop_public_key_hex: {e}"))?;
    let exp_dev = expected_device_id.trim();
    if exp_dev.is_empty() {
        return Err("expected_device_id must not be empty for /approvals verification".to_string());
    }
    if expected_poll_request_timestamp_ms == 0 {
        return Err("expected_poll_request_timestamp_ms must be > 0".to_string());
    }

    match wire.cloud_bytes_sent {
        Some(0) => {}
        Some(n) => {
            return Err(format!(
                "zero-cloud invariant violated in /approvals poll response: cloud_bytes_sent={n}"
            ));
        }
        None => {
            return Err(
                "/approvals poll response missing explicit cloud_bytes_sent == 0".to_string(),
            );
        }
    }

    if let Some(ref wire_dev) = wire.device_id {
        if wire_dev.trim() != exp_dev {
            return Err(format!(
                "/approvals poll response device_id '{}' mismatches expected '{exp_dev}'",
                wire_dev.trim()
            ));
        }
    }
    if let Some(wire_req_ts) = wire.request_ts_ms {
        if wire_req_ts != expected_poll_request_timestamp_ms {
            return Err(format!(
                "/approvals poll response request_ts_ms ({wire_req_ts}) != expected_poll_request_timestamp_ms ({expected_poll_request_timestamp_ms})"
            ));
        }
    }
    if wire.polled_at_unix_ms == 0 {
        return Err("/approvals poll response polled_at_unix_ms must be > 0".to_string());
    }
    if wire.count != wire.approvals.len() {
        return Err(format!(
            "/approvals poll response count ({}) != approvals.len() ({})",
            wire.count,
            wire.approvals.len()
        ));
    }

    let mut verified_cards = Vec::with_capacity(wire.approvals.len());
    for (idx, card) in wire.approvals.into_iter().enumerate() {
        let appr_id = card.approval_id.trim().to_string();
        if appr_id.len() < 4
            || appr_id.len() > 64
            || appr_id.contains(':')
            || !appr_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        {
            return Err(format!(
                "invalid approval_id '{}' in polled card[{idx}]",
                appr_id
            ));
        }
        let sha_bytes = hex_decode_exact::<32>(&card.payload_sha256)
            .map_err(|e| format!("invalid payload_sha256 in polled card[{idx}]: {e}"))?;
        let nonce = card.biometric_challenge_nonce.trim().to_ascii_lowercase();
        if nonce.len() < 8
            || nonce.len() > 128
            || nonce.contains(':')
            || !nonce
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        {
            return Err(format!(
                "invalid biometric_challenge_nonce in polled card[{idx}]"
            ));
        }
        if card.expires_at_ms == 0 {
            return Err(format!("expires_at_ms must be > 0 in polled card[{idx}]"));
        }
        if let Some(ref target) = card.target_device_id {
            if target.trim() != exp_dev {
                return Err(format!(
                    "poll card audience mismatch: card[{idx}] target_device_id '{}' != expected_device_id '{exp_dev}'",
                    target.trim()
                ));
            }
        }
        let toctou_mode = match card
            .toctou_mode
            .as_deref()
            .map(|s| s.trim().to_ascii_lowercase())
            .as_deref()
        {
            None | Some("") | Some("none") => MeshApprovalToctouMode::None,
            Some("workspace_files") => MeshApprovalToctouMode::WorkspaceFiles,
            Some("closure") => MeshApprovalToctouMode::Closure,
            Some(other) => {
                return Err(format!(
                    "unknown toctou_mode '{other}' in polled card[{idx}]"
                ));
            }
        };
        verified_cards.push(VerifiedMeshPendingApprovalCard {
            approval_id: appr_id,
            payload_sha256: hex_encode(&sha_bytes),
            biometric_challenge_nonce: nonce,
            expires_at_ms: card.expires_at_ms,
            toctou_mode,
            tool_name: card.tool_name,
        });
    }

    let supplied_digest_bytes = hex_decode_exact::<32>(&wire.approvals_digest_sha256)
        .map_err(|e| format!("invalid /approvals approvals_digest_sha256: {e}"))?;
    let supplied_digest_hex = hex_encode(&supplied_digest_bytes);
    let recomputed_digest = compute_poll_approvals_digest_sha256(&verified_cards);
    if !ct_eq(supplied_digest_hex.as_bytes(), recomputed_digest.as_bytes()) {
        return Err(
            "/approvals approvals_digest_sha256 mismatches recomputed cards digest".to_string(),
        );
    }

    verify_desktop_identity_pins(
        &pinned_desktop_pk,
        wire.desktop_public_key_hex.as_deref(),
        wire.desktop_fingerprint_hex.as_deref(),
        "/approvals poll response",
    )?;
    let raw_sig = wire
        .desktop_signature_hex
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "/approvals poll response missing desktop_signature_hex".to_string())?;
    let desktop_sig = hex_decode_exact::<64>(raw_sig)
        .map_err(|e| format!("invalid /approvals desktop_signature_hex: {e}"))?;
    let poll_ack_tx = build_poll_approvals_ack_transcript(
        exp_dev,
        expected_poll_request_timestamp_ms,
        wire.polled_at_unix_ms,
        wire.count,
        &recomputed_digest,
    );
    if !ed25519_verify(&pinned_desktop_pk, poll_ack_tx.as_bytes(), &desktop_sig) {
        return Err(
            "Ed25519 signature verification failed on /approvals desktop_signature_hex over selfware-mesh-poll-ack:v1"
                .to_string(),
        );
    }

    Ok(VerifiedMeshPollApprovalsAck {
        approvals: verified_cards,
        count: wire.count,
        request_ts_ms: expected_poll_request_timestamp_ms,
        polled_at_unix_ms: wire.polled_at_unix_ms,
        approvals_digest_sha256: recomputed_digest,
        desktop_signature_hex: hex_encode(&desktop_sig),
    })
}

const MASK51: u64 = (1u64 << 51) - 1;

#[derive(Clone, Copy)]
struct Fe([u64; 5]);

const FE_ZERO: Fe = Fe([0, 0, 0, 0, 0]);
const FE_ONE: Fe = Fe([1, 0, 0, 0, 0]);
const FE_D: Fe = Fe([
    0x0003_4dca_1359_78a3,
    0x0001_a828_3b15_6ebd,
    0x0005_e7a2_6001_c029,
    0x0007_39c6_63a0_3cbb,
    0x0005_2036_cee2_b6ff,
]);
const FE_2D: Fe = Fe([
    0x0006_9b94_26b2_f159,
    0x0003_5050_762a_dd7a,
    0x0003_cf44_c003_8052,
    0x0006_738c_c740_7977,
    0x0002_406d_9dc5_6dff,
]);
const FE_SQRTM1: Fe = Fe([
    0x0006_1b27_4a0e_a0b0,
    0x0000_d5a5_fc8f_189d,
    0x0007_ef5e_9cbd_0c60,
    0x0007_8595_a680_4c9e,
    0x0002_b832_4804_fc1d,
]);
const FE_BX: Fe = Fe([
    0x0006_2d60_8f25_d51a,
    0x0004_12a4_b4f6_592a,
    0x0007_5b71_71a4_b31d,
    0x0001_ff60_5271_18fe,
    0x0002_1693_6d3c_d6e5,
]);
const FE_BY: Fe = Fe([
    0x0006_6666_6666_6658,
    0x0004_cccc_cccc_cccc,
    0x0001_9999_9999_9999,
    0x0003_3333_3333_3333,
    0x0006_6666_6666_6666,
]);
const FE_BT: Fe = Fe([
    0x0006_8ab3_a5b7_dda3,
    0x0000_0eea_2a5e_adbb,
    0x0002_af8d_f483_c27e,
    0x0003_32b3_7527_4732,
    0x0006_7875_f0fd_78b7,
]);

const EXP_P_MINUS_2: [u8; 32] = [
    0xeb, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
    0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f,
];
const EXP_P_PLUS_3_DIV_8: [u8; 32] = [
    0xfe, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
    0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x0f,
];

fn fe_carry(mut h: [u64; 5]) -> Fe {
    let mut c = h[0] >> 51;
    h[0] &= MASK51;
    h[1] += c;
    c = h[1] >> 51;
    h[1] &= MASK51;
    h[2] += c;
    c = h[2] >> 51;
    h[2] &= MASK51;
    h[3] += c;
    c = h[3] >> 51;
    h[3] &= MASK51;
    h[4] += c;
    c = h[4] >> 51;
    h[4] &= MASK51;
    h[0] += c * 19;
    c = h[0] >> 51;
    h[0] &= MASK51;
    h[1] += c;
    Fe(h)
}

fn fe_add(a: Fe, b: Fe) -> Fe {
    fe_carry([
        a.0[0] + b.0[0],
        a.0[1] + b.0[1],
        a.0[2] + b.0[2],
        a.0[3] + b.0[3],
        a.0[4] + b.0[4],
    ])
}

fn fe_sub(a: Fe, b: Fe) -> Fe {
    const FOUR_P0: u64 = 4 * ((1u64 << 51) - 19);
    const FOUR_PN: u64 = 4 * ((1u64 << 51) - 1);
    fe_carry([
        a.0[0] + FOUR_P0 - b.0[0],
        a.0[1] + FOUR_PN - b.0[1],
        a.0[2] + FOUR_PN - b.0[2],
        a.0[3] + FOUR_PN - b.0[3],
        a.0[4] + FOUR_PN - b.0[4],
    ])
}

fn fe_neg(a: Fe) -> Fe {
    fe_sub(FE_ZERO, a)
}

fn fe_mul(a: Fe, b: Fe) -> Fe {
    let a0 = u128::from(a.0[0]);
    let a1 = u128::from(a.0[1]);
    let a2 = u128::from(a.0[2]);
    let a3 = u128::from(a.0[3]);
    let a4 = u128::from(a.0[4]);

    let b0 = u128::from(b.0[0]);
    let b1 = u128::from(b.0[1]);
    let b2 = u128::from(b.0[2]);
    let b3 = u128::from(b.0[3]);
    let b4 = u128::from(b.0[4]);

    let mut t0 = a0 * b0 + 19 * (a1 * b4 + a2 * b3 + a3 * b2 + a4 * b1);
    let mut t1 = a0 * b1 + a1 * b0 + 19 * (a2 * b4 + a3 * b3 + a4 * b2);
    let mut t2 = a0 * b2 + a1 * b1 + a2 * b0 + 19 * (a3 * b4 + a4 * b3);
    let mut t3 = a0 * b3 + a1 * b2 + a2 * b1 + a3 * b0 + 19 * (a4 * b4);
    let mut t4 = a0 * b4 + a1 * b3 + a2 * b2 + a3 * b1 + a4 * b0;

    let mask = u128::from(MASK51);
    let mut c = t0 >> 51;
    t0 &= mask;
    t1 += c;
    c = t1 >> 51;
    t1 &= mask;
    t2 += c;
    c = t2 >> 51;
    t2 &= mask;
    t3 += c;
    c = t3 >> 51;
    t3 &= mask;
    t4 += c;
    c = t4 >> 51;
    t4 &= mask;
    t0 += c * 19;
    c = t0 >> 51;
    t0 &= mask;
    t1 += c;
    c = t1 >> 51;
    t1 &= mask;
    t2 += c;

    Fe([t0 as u64, t1 as u64, t2 as u64, t3 as u64, t4 as u64])
}

fn fe_sq(a: Fe) -> Fe {
    fe_mul(a, a)
}

fn fe_pow_bytes(base: Fe, exp_le: &[u8; 32]) -> Fe {
    let mut acc = FE_ONE;
    let mut cur = base;
    for &byte in exp_le {
        for bit in 0..8 {
            if ((byte >> bit) & 1) == 1 {
                acc = fe_mul(acc, cur);
            }
            cur = fe_sq(cur);
        }
    }
    acc
}

fn fe_invert(a: Fe) -> Fe {
    fe_pow_bytes(a, &EXP_P_MINUS_2)
}

fn fe_pow_p3_div_8(a: Fe) -> Fe {
    fe_pow_bytes(a, &EXP_P_PLUS_3_DIV_8)
}

fn fe_to_bytes(a: Fe) -> [u8; 32] {
    let mut h = fe_carry(a.0).0;
    let mut c = h[1] >> 51;
    h[1] &= MASK51;
    h[2] += c;
    c = h[2] >> 51;
    h[2] &= MASK51;
    h[3] += c;
    c = h[3] >> 51;
    h[3] &= MASK51;
    h[4] += c;
    c = h[4] >> 51;
    h[4] &= MASK51;
    h[0] += c * 19;
    c = h[0] >> 51;
    h[0] &= MASK51;
    h[1] += c;

    let mut q = (h[0] + 19) >> 51;
    q = (h[1] + q) >> 51;
    q = (h[2] + q) >> 51;
    q = (h[3] + q) >> 51;
    q = (h[4] + q) >> 51;

    h[0] += 19 * q;
    c = h[0] >> 51;
    h[0] &= MASK51;
    h[1] += c;
    c = h[1] >> 51;
    h[1] &= MASK51;
    h[2] += c;
    c = h[2] >> 51;
    h[2] &= MASK51;
    h[3] += c;
    c = h[3] >> 51;
    h[3] &= MASK51;
    h[4] = (h[4] + c) & MASK51;

    let lo: u128 = u128::from(h[0])
        | (u128::from(h[1]) << 51)
        | ((u128::from(h[2]) & ((1u128 << 26) - 1)) << 102);
    let hi: u128 = (u128::from(h[2]) >> 26) | (u128::from(h[3]) << 25) | (u128::from(h[4]) << 76);

    let mut out = [0u8; 32];
    out[..16].copy_from_slice(&lo.to_le_bytes());
    out[16..].copy_from_slice(&hi.to_le_bytes());
    out
}

fn fe_from_bytes_canonical(bytes: &[u8; 32]) -> Option<Fe> {
    if (bytes[31] & 0x80) != 0 {
        return None;
    }
    let mut lo_buf = [0u8; 16];
    let mut hi_buf = [0u8; 16];
    lo_buf.copy_from_slice(&bytes[..16]);
    hi_buf.copy_from_slice(&bytes[16..]);
    let lo = u128::from_le_bytes(lo_buf);
    let hi = u128::from_le_bytes(hi_buf);

    let candidate = Fe([
        (lo as u64) & MASK51,
        ((lo >> 51) as u64) & MASK51,
        (((lo >> 102) as u64) | ((hi as u64) << 26)) & MASK51,
        ((hi >> 25) as u64) & MASK51,
        ((hi >> 76) as u64) & MASK51,
    ]);
    if ct_eq(&fe_to_bytes(candidate), bytes) {
        Some(candidate)
    } else {
        None
    }
}

fn fe_eq(a: Fe, b: Fe) -> bool {
    ct_eq(&fe_to_bytes(a), &fe_to_bytes(b))
}

fn ct_select_fe(bit: u64, if_one: Fe, if_zero: Fe) -> Fe {
    let mask = 0u64.wrapping_sub(bit & 1);
    Fe([
        if_zero.0[0] ^ (mask & (if_one.0[0] ^ if_zero.0[0])),
        if_zero.0[1] ^ (mask & (if_one.0[1] ^ if_zero.0[1])),
        if_zero.0[2] ^ (mask & (if_one.0[2] ^ if_zero.0[2])),
        if_zero.0[3] ^ (mask & (if_one.0[3] ^ if_zero.0[3])),
        if_zero.0[4] ^ (mask & (if_one.0[4] ^ if_zero.0[4])),
    ])
}

#[derive(Clone, Copy)]
struct ExtPoint {
    x: Fe,
    y: Fe,
    z: Fe,
    t: Fe,
}

impl ExtPoint {
    const IDENTITY: Self = Self {
        x: FE_ZERO,
        y: FE_ONE,
        z: FE_ONE,
        t: FE_ZERO,
    };

    const BASE: Self = Self {
        x: FE_BX,
        y: FE_BY,
        z: FE_ONE,
        t: FE_BT,
    };
}

fn point_add(p1: ExtPoint, p2: ExtPoint) -> ExtPoint {
    let a = fe_mul(fe_sub(p1.y, p1.x), fe_sub(p2.y, p2.x));
    let b = fe_mul(fe_add(p1.y, p1.x), fe_add(p2.y, p2.x));
    let c = fe_mul(fe_mul(p1.t, FE_2D), p2.t);
    let d = fe_mul(fe_add(p1.z, p1.z), p2.z);
    let e = fe_sub(b, a);
    let f = fe_sub(d, c);
    let g = fe_add(d, c);
    let h = fe_add(b, a);
    ExtPoint {
        x: fe_mul(e, f),
        y: fe_mul(g, h),
        z: fe_mul(f, g),
        t: fe_mul(e, h),
    }
}

fn ct_select_point(bit: u64, if_one: ExtPoint, if_zero: ExtPoint) -> ExtPoint {
    ExtPoint {
        x: ct_select_fe(bit, if_one.x, if_zero.x),
        y: ct_select_fe(bit, if_one.y, if_zero.y),
        z: ct_select_fe(bit, if_one.z, if_zero.z),
        t: ct_select_fe(bit, if_one.t, if_zero.t),
    }
}

fn scalar_mul_ct(scalar: &[u8; 32], base: ExtPoint) -> ExtPoint {
    let mut acc = ExtPoint::IDENTITY;
    let mut addend = base;
    for &byte in scalar {
        for bit_idx in 0..8 {
            let bit = u64::from((byte >> bit_idx) & 1);
            let sum = point_add(acc, addend);
            acc = ct_select_point(bit, sum, acc);
            addend = point_add(addend, addend);
        }
    }
    acc
}

fn point_mul8(p: ExtPoint) -> ExtPoint {
    let p2 = point_add(p, p);
    let p4 = point_add(p2, p2);
    point_add(p4, p4)
}

fn point_eq(p1: ExtPoint, p2: ExtPoint) -> bool {
    fe_eq(fe_mul(p1.x, p2.z), fe_mul(p2.x, p1.z)) && fe_eq(fe_mul(p1.y, p2.z), fe_mul(p2.y, p1.z))
}

fn point_is_identity(p: ExtPoint) -> bool {
    point_eq(p, ExtPoint::IDENTITY)
}

fn point_encode(p: ExtPoint) -> [u8; 32] {
    let z_inv = fe_invert(p.z);
    let x_bytes = fe_to_bytes(fe_mul(p.x, z_inv));
    let mut y_bytes = fe_to_bytes(fe_mul(p.y, z_inv));
    y_bytes[31] |= (x_bytes[0] & 1) << 7;
    y_bytes
}

fn point_decompress(bytes: &[u8; 32]) -> Option<ExtPoint> {
    let x_sign = (bytes[31] >> 7) & 1;
    let mut y_bytes = *bytes;
    y_bytes[31] &= 0x7f;
    let y = fe_from_bytes_canonical(&y_bytes)?;

    let y2 = fe_sq(y);
    let u = fe_sub(y2, FE_ONE);
    let v = fe_add(fe_mul(FE_D, y2), FE_ONE);
    let w = fe_mul(u, fe_invert(v));
    let mut x = fe_pow_p3_div_8(w);

    let vx2 = fe_mul(v, fe_sq(x));
    if !fe_eq(vx2, u) {
        if fe_eq(vx2, fe_neg(u)) {
            x = fe_mul(x, FE_SQRTM1);
        } else {
            return None;
        }
    }

    let x_bytes = fe_to_bytes(x);
    if ct_eq(&x_bytes, &[0u8; 32]) && x_sign == 1 {
        return None;
    }
    if (x_bytes[0] & 1) != x_sign {
        x = fe_neg(x);
    }
    Some(ExtPoint {
        x,
        y,
        z: FE_ONE,
        t: fe_mul(x, y),
    })
}

const L_LIMBS: [u64; 4] = [
    0x5812_631a_5cf5_d3ed,
    0x14de_f9de_a2f7_9cd6,
    0x0000_0000_0000_0000,
    0x1000_0000_0000_0000,
];

fn u256_from_le_bytes(bytes: &[u8; 32]) -> [u64; 4] {
    let mut out = [0u64; 4];
    for (i, slot) in out.iter_mut().enumerate() {
        let mut buf = [0u8; 8];
        buf.copy_from_slice(&bytes[i * 8..(i + 1) * 8]);
        *slot = u64::from_le_bytes(buf);
    }
    out
}

fn u256_cond_sub_l(rem: [u64; 4]) -> [u64; 4] {
    let mut diff = [0u64; 4];
    let mut borrow = 0u128;
    for i in 0..4 {
        let lhs = u128::from(rem[i]);
        let rhs = u128::from(L_LIMBS[i]) + borrow;
        diff[i] = lhs.wrapping_sub(rhs) as u64;
        borrow = u128::from(lhs < rhs);
    }
    let keep_rem_mask = 0u64.wrapping_sub(borrow as u64);
    [
        diff[0] ^ (keep_rem_mask & (rem[0] ^ diff[0])),
        diff[1] ^ (keep_rem_mask & (rem[1] ^ diff[1])),
        diff[2] ^ (keep_rem_mask & (rem[2] ^ diff[2])),
        diff[3] ^ (keep_rem_mask & (rem[3] ^ diff[3])),
    ]
}

fn sc_is_canonical(s: &[u8; 32]) -> bool {
    let limbs = u256_from_le_bytes(s);
    let reduced = u256_cond_sub_l(limbs);
    let mut a = [0u8; 32];
    let mut b = [0u8; 32];
    for i in 0..4 {
        a[i * 8..(i + 1) * 8].copy_from_slice(&limbs[i].to_le_bytes());
        b[i * 8..(i + 1) * 8].copy_from_slice(&reduced[i].to_le_bytes());
    }
    ct_eq(&a, &b)
}

fn sc_reduce_512(x: &[u8; 64]) -> [u8; 32] {
    let mut rem = [0u64; 4];
    for &byte in x.iter().rev() {
        for bit_idx in (0..8).rev() {
            let bit = u64::from((byte >> bit_idx) & 1);
            rem[3] = (rem[3] << 1) | (rem[2] >> 63);
            rem[2] = (rem[2] << 1) | (rem[1] >> 63);
            rem[1] = (rem[1] << 1) | (rem[0] >> 63);
            rem[0] = (rem[0] << 1) | bit;
            rem = u256_cond_sub_l(rem);
        }
    }
    let mut out = [0u8; 32];
    for (i, limb) in rem.iter().enumerate() {
        out[i * 8..(i + 1) * 8].copy_from_slice(&limb.to_le_bytes());
    }
    out
}

fn sc_muladd(a: &[u8; 32], b: &[u8; 32], c: &[u8; 32]) -> [u8; 32] {
    let a_limbs = u256_from_le_bytes(a);
    let b_limbs = u256_from_le_bytes(b);
    let c_limbs = u256_from_le_bytes(c);

    let mut acc = Zeroizing::new([
        c_limbs[0], c_limbs[1], c_limbs[2], c_limbs[3], 0u64, 0u64, 0u64, 0u64,
    ]);
    for i in 0..4 {
        let mut carry = 0u128;
        for j in 0..4 {
            let prod =
                u128::from(a_limbs[i]) * u128::from(b_limbs[j]) + u128::from(acc[i + j]) + carry;
            acc[i + j] = prod as u64;
            carry = prod >> 64;
        }
        acc[i + 4] = carry as u64;
    }

    let mut wide = Zeroizing::new([0u8; 64]);
    for i in 0..8 {
        wide[i * 8..(i + 1) * 8].copy_from_slice(&acc[i].to_le_bytes());
    }
    sc_reduce_512(&wide)
}

fn expand_ed25519_seed(seed: &[u8; 32]) -> (Zeroizing<[u8; 32]>, Zeroizing<[u8; 32]>) {
    let mut digest = Zeroizing::new([0u8; 64]);
    digest.copy_from_slice(&Sha512::digest(seed));

    let mut clamped = Zeroizing::new([0u8; 32]);
    clamped.copy_from_slice(&digest[..32]);
    clamped[0] &= 248;
    clamped[31] &= 127;
    clamped[31] |= 64;

    let mut prefix = Zeroizing::new([0u8; 32]);
    prefix.copy_from_slice(&digest[32..64]);
    (clamped, prefix)
}

/// Derive the 32-byte compressed RFC 8032 Ed25519 public key from a 32-byte secret `seed`.
pub fn ed25519_public_key(seed: &[u8; 32]) -> [u8; 32] {
    let (clamped, _prefix) = expand_ed25519_seed(seed);
    point_encode(scalar_mul_ct(&clamped, ExtPoint::BASE))
}

/// Deterministically sign `msg` under RFC 8032 Ed25519 using a 32-byte secret `seed`.
///
/// Intermediate `SHA-512` key expansions and deterministic nonces are wrapped in
/// [`Zeroizing`] and wiped on drop.
pub fn ed25519_sign(seed: &[u8; 32], msg: &[u8]) -> [u8; 64] {
    let (clamped, prefix) = expand_ed25519_seed(seed);
    let pk = point_encode(scalar_mul_ct(&clamped, ExtPoint::BASE));

    let mut r_hasher = Sha512::new();
    r_hasher.update(*prefix);
    r_hasher.update(msg);
    let mut r_wide = Zeroizing::new([0u8; 64]);
    r_wide.copy_from_slice(&r_hasher.finalize());
    let r_scalar = Zeroizing::new(sc_reduce_512(&r_wide));

    let r_encoded = point_encode(scalar_mul_ct(&r_scalar, ExtPoint::BASE));

    let mut k_hasher = Sha512::new();
    k_hasher.update(r_encoded);
    k_hasher.update(pk);
    k_hasher.update(msg);
    let mut k_wide = [0u8; 64];
    k_wide.copy_from_slice(&k_hasher.finalize());
    let k_scalar = sc_reduce_512(&k_wide);

    let s_bytes = sc_muladd(&k_scalar, &clamped, &r_scalar);
    let mut sig = [0u8; 64];
    sig[..32].copy_from_slice(&r_encoded);
    sig[32..].copy_from_slice(&s_bytes);
    sig
}

/// Return `true` when `pk` is a canonically encoded, non-low-order Ed25519 curve point.
pub fn is_valid_ed25519_public_key(pk: &[u8; 32]) -> bool {
    match point_decompress(pk) {
        Some(point) => !point_is_identity(point_mul8(point)),
        None => false,
    }
}

/// Verify an RFC 8032 Ed25519 64-byte signature `sig` on `msg` against 32-byte public key `pk`.
///
/// Enforces strict scalar canonicality (`0 <= S < L`), canonical field encoding (`y < p`),
/// rejection of small-order public keys (`[8]A != O`), and the cofactored verification
/// equation `[8][S]B == [8]R + [8][k]A`.
pub fn ed25519_verify(pk: &[u8; 32], msg: &[u8], sig: &[u8; 64]) -> bool {
    let mut r_bytes = [0u8; 32];
    let mut s_bytes = [0u8; 32];
    r_bytes.copy_from_slice(&sig[..32]);
    s_bytes.copy_from_slice(&sig[32..]);

    if !sc_is_canonical(&s_bytes) {
        return false;
    }
    let Some(a_point) = point_decompress(pk) else {
        return false;
    };
    if point_is_identity(point_mul8(a_point)) {
        return false;
    }
    let Some(r_point) = point_decompress(&r_bytes) else {
        return false;
    };

    let mut k_hasher = Sha512::new();
    k_hasher.update(r_bytes);
    k_hasher.update(pk);
    k_hasher.update(msg);
    let mut k_wide = [0u8; 64];
    k_wide.copy_from_slice(&k_hasher.finalize());
    let k_scalar = sc_reduce_512(&k_wide);

    let lhs = point_mul8(scalar_mul_ct(&s_bytes, ExtPoint::BASE));
    let rhs = point_mul8(point_add(r_point, scalar_mul_ct(&k_scalar, a_point)));
    point_eq(lhs, rhs)
}

/// Compute the 64-character lowercase `SHA-256` fingerprint of a 32-byte Ed25519 public key.
pub fn ed25519_fingerprint_hex(pk: &[u8; 32]) -> String {
    sha256_hex(pk)
}

// ============================================================================
// Pure-Rust NIST P-256 (`secp256r1`) `ECDSA-SHA256` & Hardware Biometric Proof
// ============================================================================

/// Length in bytes of an uncompressed SEC 1 NIST P-256 public key (`0x04 || X || Y`).
pub const P256_UNCOMPRESSED_PUBLIC_KEY_LEN: usize = 65;

/// Length in bytes of a compressed SEC 1 NIST P-256 public key (`0x02/0x03 || X`).
pub const P256_COMPRESSED_PUBLIC_KEY_LEN: usize = 33;

/// Length in bytes of a raw fixed-width IEEE P1363 P-256 signature (`r || s`).
pub const P256_RAW_SIGNATURE_LEN: usize = 64;

/// Canonical algorithm identifier for hardware-backed NIST P-256 `ECDSA-SHA256` biometric keys.
pub const BIOMETRIC_ALG_P256_ECDSA_SHA256: &str = "p256_ecdsa_sha256";

/// Closed allowlist of hardware-backed key provenance claims accepted for remote biometric enrollment.
pub const ALLOWED_HARDWARE_KEY_PROVENANCE: &[&str] =
    &["secure_enclave", "strongbox", "hardware_tee"];

/// Normalize a platform hardware key provenance tag (`"secure_enclave"`, `"strongbox"`,
/// `"hardware_tee"`, or platform-suffixed `"secure_enclave_hardware"` / `"strongbox_hardware"` /
/// `"tee_hardware"`) into its canonical provenance identifier, returning `None` for any
/// software, simulator, migrated, or unattested key origin.
pub fn canonicalize_hardware_key_provenance(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "secure_enclave" | "secure_enclave_hardware" => Some("secure_enclave"),
        "strongbox" | "strongbox_hardware" => Some("strongbox"),
        "hardware_tee" | "tee_hardware" => Some("hardware_tee"),
        _ => None,
    }
}

/// Return `true` iff `raw` identifies NIST P-256 `ECDSA-SHA256` (`"p256_ecdsa_sha256"` or `"ecdsa_p256_sha256"`).
pub fn is_supported_p256_biometric_algorithm(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "p256_ecdsa_sha256" | "ecdsa_p256_sha256"
    )
}

const P256_SPKI_UNCOMPRESSED_PREFIX: [u8; 26] = [
    0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a,
    0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
];

const P256_ZERO: [u64; 4] = [0, 0, 0, 0];
const P256_ONE: [u64; 4] = [1, 0, 0, 0];

// p = 2^256 - 2^224 + 2^192 + 2^96 - 1
const P256_P: [u64; 4] = [
    0xffff_ffff_ffff_ffff,
    0x0000_0000_ffff_ffff,
    0x0000_0000_0000_0000,
    0xffff_ffff_0000_0001,
];

// p - 2 (Fermat inversion exponent over F_p)
const P256_P_MINUS_2: [u64; 4] = [
    0xffff_ffff_ffff_fffd,
    0x0000_0000_ffff_ffff,
    0x0000_0000_0000_0000,
    0xffff_ffff_0000_0001,
];

// (p + 1) / 4 (square-root exponent over F_p since p == 3 mod 4)
const P256_P_PLUS_1_DIV_4: [u64; 4] = [
    0x0000_0000_0000_0000,
    0x0000_0000_4000_0000,
    0x4000_0000_0000_0000,
    0x3fff_ffff_c000_0000,
];

// Curve parameter b for secp256r1
const P256_B: [u64; 4] = [
    0x3bce_3c3e_27d2_604b,
    0x651d_06b0_cc53_b0f6,
    0xb3eb_bd55_7698_86bc,
    0x5ac6_35d8_aa3a_93e7,
];

// Group order n for secp256r1
const P256_N: [u64; 4] = [
    0xf3b9_cac2_fc63_2551,
    0xbce6_faad_a717_9e84,
    0xffff_ffff_ffff_ffff,
    0xffff_ffff_0000_0000,
];

// n - 2 (Fermat inversion exponent over F_n)
const P256_N_MINUS_2: [u64; 4] = [
    0xf3b9_cac2_fc63_254f,
    0xbce6_faad_a717_9e84,
    0xffff_ffff_ffff_ffff,
    0xffff_ffff_0000_0000,
];

// Base point G = (Gx, Gy)
const P256_GX: [u64; 4] = [
    0xf4a1_3945_d898_c296,
    0x7703_7d81_2deb_33a0,
    0xf8bc_e6e5_63a4_40f2,
    0x6b17_d1f2_e12c_4247,
];
const P256_GY: [u64; 4] = [
    0xcbb6_4068_37bf_51f5,
    0x2bce_3357_6b31_5ece,
    0x8ee7_eb4a_7c0f_9e16,
    0x4fe3_42e2_fe1a_7f9b,
];

fn u256_from_be_bytes(bytes: &[u8; 32]) -> [u64; 4] {
    let mut out = [0u64; 4];
    for (i, slot) in out.iter_mut().enumerate() {
        let off = (3 - i) * 8;
        let mut buf = [0u8; 8];
        buf.copy_from_slice(&bytes[off..off + 8]);
        *slot = u64::from_be_bytes(buf);
    }
    out
}

fn u256_to_be_bytes(v: [u64; 4]) -> [u8; 32] {
    let mut out = [0u8; 32];
    for (i, &limb) in v.iter().enumerate() {
        let off = (3 - i) * 8;
        out[off..off + 8].copy_from_slice(&limb.to_be_bytes());
    }
    out
}

fn u256_is_zero(a: [u64; 4]) -> bool {
    ct_eq(&u256_to_be_bytes(a), &[0u8; 32])
}

fn u256_eq(a: [u64; 4], b: [u64; 4]) -> bool {
    ct_eq(&u256_to_be_bytes(a), &u256_to_be_bytes(b))
}

fn u256_lt(a: [u64; 4], m: [u64; 4]) -> bool {
    let mut borrow = 0u128;
    for i in 0..4 {
        let lhs = u128::from(a[i]);
        let rhs = u128::from(m[i]) + borrow;
        borrow = u128::from(lhs < rhs);
    }
    borrow == 1
}

fn u256_cond_sub_with_carry(val: [u64; 4], top_carry: u64, m: [u64; 4]) -> [u64; 4] {
    let mut diff = [0u64; 4];
    let mut borrow = 0u128;
    for i in 0..4 {
        let lhs = u128::from(val[i]);
        let rhs = u128::from(m[i]) + borrow;
        diff[i] = lhs.wrapping_sub(rhs) as u64;
        borrow = u128::from(lhs < rhs);
    }
    let ge_m = (top_carry != 0) || (borrow == 0);
    let mask = if ge_m { u64::MAX } else { 0 };
    [
        val[0] ^ (mask & (val[0] ^ diff[0])),
        val[1] ^ (mask & (val[1] ^ diff[1])),
        val[2] ^ (mask & (val[2] ^ diff[2])),
        val[3] ^ (mask & (val[3] ^ diff[3])),
    ]
}

fn u256_add_mod(a: [u64; 4], b: [u64; 4], m: [u64; 4]) -> [u64; 4] {
    let mut sum = [0u64; 4];
    let mut carry = 0u128;
    for i in 0..4 {
        let t = u128::from(a[i]) + u128::from(b[i]) + carry;
        sum[i] = t as u64;
        carry = t >> 64;
    }
    u256_cond_sub_with_carry(sum, carry as u64, m)
}

fn u256_sub_mod(a: [u64; 4], b: [u64; 4], m: [u64; 4]) -> [u64; 4] {
    let mut diff = [0u64; 4];
    let mut borrow = 0u128;
    for i in 0..4 {
        let lhs = u128::from(a[i]);
        let rhs = u128::from(b[i]) + borrow;
        diff[i] = lhs.wrapping_sub(rhs) as u64;
        borrow = u128::from(lhs < rhs);
    }
    if borrow != 0 {
        let mut fixed = [0u64; 4];
        let mut carry = 0u128;
        for i in 0..4 {
            let t = u128::from(diff[i]) + u128::from(m[i]) + carry;
            fixed[i] = t as u64;
            carry = t >> 64;
        }
        fixed
    } else {
        diff
    }
}

fn u256_mul_mod(a: [u64; 4], b: [u64; 4], m: [u64; 4]) -> [u64; 4] {
    let mut prod = [0u64; 8];
    for i in 0..4 {
        let mut carry = 0u128;
        for j in 0..4 {
            let t = u128::from(a[i]) * u128::from(b[j]) + u128::from(prod[i + j]) + carry;
            prod[i + j] = t as u64;
            carry = t >> 64;
        }
        prod[i + 4] = carry as u64;
    }
    let hi = [prod[4], prod[5], prod[6], prod[7]];
    let mut rem = u256_cond_sub_with_carry(hi, 0, m);
    for limb_idx in (0..4).rev() {
        let word = prod[limb_idx];
        for bit_idx in (0..64).rev() {
            let bit = (word >> bit_idx) & 1;
            let top_carry = rem[3] >> 63;
            let shifted = [
                (rem[0] << 1) | bit,
                (rem[1] << 1) | (rem[0] >> 63),
                (rem[2] << 1) | (rem[1] >> 63),
                (rem[3] << 1) | (rem[2] >> 63),
            ];
            rem = u256_cond_sub_with_carry(shifted, top_carry, m);
        }
    }
    rem
}

fn u256_pow_mod(base: [u64; 4], exp: [u64; 4], m: [u64; 4]) -> [u64; 4] {
    let mut acc = P256_ONE;
    let mut cur = base;
    for &word in &exp {
        for bit in 0..64 {
            if ((word >> bit) & 1) == 1 {
                acc = u256_mul_mod(acc, cur, m);
            }
            cur = u256_mul_mod(cur, cur, m);
        }
    }
    acc
}

#[derive(Clone, Copy)]
struct P256Point {
    x: [u64; 4],
    y: [u64; 4],
    z: [u64; 4],
    infinity: bool,
}

impl P256Point {
    const INFINITY: Self = Self {
        x: P256_ZERO,
        y: P256_ONE,
        z: P256_ZERO,
        infinity: true,
    };

    const GENERATOR: Self = Self {
        x: P256_GX,
        y: P256_GY,
        z: P256_ONE,
        infinity: false,
    };
}

fn p256_fp_double(a: [u64; 4]) -> [u64; 4] {
    u256_add_mod(a, a, P256_P)
}

fn p256_fp_triple(a: [u64; 4]) -> [u64; 4] {
    u256_add_mod(p256_fp_double(a), a, P256_P)
}

fn p256_point_double(p: P256Point) -> P256Point {
    if p.infinity || u256_is_zero(p.z) || u256_is_zero(p.y) {
        return P256Point::INFINITY;
    }
    let delta = u256_mul_mod(p.z, p.z, P256_P);
    let gamma = u256_mul_mod(p.y, p.y, P256_P);
    let beta = u256_mul_mod(p.x, gamma, P256_P);
    let x_minus_d = u256_sub_mod(p.x, delta, P256_P);
    let x_plus_d = u256_add_mod(p.x, delta, P256_P);
    let alpha = p256_fp_triple(u256_mul_mod(x_minus_d, x_plus_d, P256_P));

    let four_beta = p256_fp_double(p256_fp_double(beta));
    let eight_beta = p256_fp_double(four_beta);
    let alpha_sq = u256_mul_mod(alpha, alpha, P256_P);
    let x3 = u256_sub_mod(alpha_sq, eight_beta, P256_P);

    let z3 = p256_fp_double(u256_mul_mod(p.y, p.z, P256_P));

    let gamma_sq = u256_mul_mod(gamma, gamma, P256_P);
    let eight_gamma_sq = p256_fp_double(p256_fp_double(p256_fp_double(gamma_sq)));
    let y3 = u256_sub_mod(
        u256_mul_mod(alpha, u256_sub_mod(four_beta, x3, P256_P), P256_P),
        eight_gamma_sq,
        P256_P,
    );

    P256Point {
        x: x3,
        y: y3,
        z: z3,
        infinity: false,
    }
}

fn p256_point_add(p: P256Point, q: P256Point) -> P256Point {
    if p.infinity || u256_is_zero(p.z) {
        return q;
    }
    if q.infinity || u256_is_zero(q.z) {
        return p;
    }
    let z1_sq = u256_mul_mod(p.z, p.z, P256_P);
    let z2_sq = u256_mul_mod(q.z, q.z, P256_P);
    let u1 = u256_mul_mod(p.x, z2_sq, P256_P);
    let u2 = u256_mul_mod(q.x, z1_sq, P256_P);
    let s1 = u256_mul_mod(p.y, u256_mul_mod(z2_sq, q.z, P256_P), P256_P);
    let s2 = u256_mul_mod(q.y, u256_mul_mod(z1_sq, p.z, P256_P), P256_P);

    if u256_eq(u1, u2) {
        if u256_eq(s1, s2) {
            return p256_point_double(p);
        }
        return P256Point::INFINITY;
    }

    let h = u256_sub_mod(u2, u1, P256_P);
    let r = u256_sub_mod(s2, s1, P256_P);
    let h_sq = u256_mul_mod(h, h, P256_P);
    let h_cu = u256_mul_mod(h_sq, h, P256_P);
    let v = u256_mul_mod(u1, h_sq, P256_P);

    let r_sq = u256_mul_mod(r, r, P256_P);
    let x3 = u256_sub_mod(u256_sub_mod(r_sq, h_cu, P256_P), p256_fp_double(v), P256_P);
    let y3 = u256_sub_mod(
        u256_mul_mod(r, u256_sub_mod(v, x3, P256_P), P256_P),
        u256_mul_mod(s1, h_cu, P256_P),
        P256_P,
    );
    let z3 = u256_mul_mod(u256_mul_mod(p.z, q.z, P256_P), h, P256_P);

    P256Point {
        x: x3,
        y: y3,
        z: z3,
        infinity: false,
    }
}

fn p256_scalar_mul(scalar: [u64; 4], base: P256Point) -> P256Point {
    let mut acc = P256Point::INFINITY;
    let mut addend = base;
    for &word in &scalar {
        for bit in 0..64 {
            if ((word >> bit) & 1) == 1 {
                acc = p256_point_add(acc, addend);
            }
            addend = p256_point_double(addend);
        }
    }
    acc
}

fn p256_to_affine(p: P256Point) -> Option<([u64; 4], [u64; 4])> {
    if p.infinity || u256_is_zero(p.z) {
        return None;
    }
    let z_inv = u256_pow_mod(p.z, P256_P_MINUS_2, P256_P);
    let z_inv2 = u256_mul_mod(z_inv, z_inv, P256_P);
    let z_inv3 = u256_mul_mod(z_inv2, z_inv, P256_P);
    let ax = u256_mul_mod(p.x, z_inv2, P256_P);
    let ay = u256_mul_mod(p.y, z_inv3, P256_P);
    Some((ax, ay))
}

fn p256_rhs_from_x(x: [u64; 4]) -> [u64; 4] {
    let x2 = u256_mul_mod(x, x, P256_P);
    let x3 = u256_mul_mod(x2, x, P256_P);
    let three_x = p256_fp_triple(x);
    u256_add_mod(u256_sub_mod(x3, three_x, P256_P), P256_B, P256_P)
}

fn p256_is_on_curve(x: [u64; 4], y: [u64; 4]) -> bool {
    if !u256_lt(x, P256_P) || !u256_lt(y, P256_P) {
        return false;
    }
    let y2 = u256_mul_mod(y, y, P256_P);
    let rhs = p256_rhs_from_x(x);
    u256_eq(y2, rhs)
}

fn p256_decode_pubkey_point(pubkey: &[u8]) -> Option<P256Point> {
    let raw = if pubkey.len() == 91 && pubkey[..26] == P256_SPKI_UNCOMPRESSED_PREFIX {
        &pubkey[26..]
    } else {
        pubkey
    };
    match raw.len() {
        P256_UNCOMPRESSED_PUBLIC_KEY_LEN if raw[0] == 0x04 => {
            let mut xb = [0u8; 32];
            let mut yb = [0u8; 32];
            xb.copy_from_slice(&raw[1..33]);
            yb.copy_from_slice(&raw[33..65]);
            let x = u256_from_be_bytes(&xb);
            let y = u256_from_be_bytes(&yb);
            if !p256_is_on_curve(x, y) {
                return None;
            }
            Some(P256Point {
                x,
                y,
                z: P256_ONE,
                infinity: false,
            })
        }
        P256_COMPRESSED_PUBLIC_KEY_LEN if raw[0] == 0x02 || raw[0] == 0x03 => {
            let y_parity = u64::from(raw[0] & 1);
            let mut xb = [0u8; 32];
            xb.copy_from_slice(&raw[1..33]);
            let x = u256_from_be_bytes(&xb);
            if !u256_lt(x, P256_P) {
                return None;
            }
            let rhs = p256_rhs_from_x(x);
            let mut y = u256_pow_mod(rhs, P256_P_PLUS_1_DIV_4, P256_P);
            if !u256_eq(u256_mul_mod(y, y, P256_P), rhs) {
                return None;
            }
            if (y[0] & 1) != y_parity {
                if u256_is_zero(y) {
                    return None;
                }
                y = u256_sub_mod(P256_ZERO, y, P256_P);
            }
            if !p256_is_on_curve(x, y) {
                return None;
            }
            Some(P256Point {
                x,
                y,
                z: P256_ONE,
                infinity: false,
            })
        }
        _ => None,
    }
}

/// Normalize a `65`-byte uncompressed (`0x04 || X || Y`), `33`-byte compressed (`0x02/0x03 || X`),
/// or `91`-byte X.509 SPKI DER NIST P-256 public key into canonical `65`-byte uncompressed form,
/// returning `None` if off-curve, at infinity, or malformed.
pub fn p256_normalize_uncompressed_pubkey(pubkey: &[u8]) -> Option<[u8; 65]> {
    let pt = p256_decode_pubkey_point(pubkey)?;
    let (ax, ay) = p256_to_affine(pt)?;
    let mut out = [0u8; 65];
    out[0] = 0x04;
    out[1..33].copy_from_slice(&u256_to_be_bytes(ax));
    out[33..65].copy_from_slice(&u256_to_be_bytes(ay));
    Some(out)
}

/// Return `true` when `pubkey` is a valid on-curve NIST P-256 (`secp256r1`) public key.
pub fn is_valid_p256_public_key(pubkey: &[u8]) -> bool {
    p256_normalize_uncompressed_pubkey(pubkey).is_some()
}

/// Derive the `65`-byte uncompressed (`0x04 || X || Y`) NIST P-256 public key from a
/// big-endian 32-byte private scalar `1 <= d < n`.
pub fn p256_public_key_uncompressed(private_scalar_be: &[u8; 32]) -> Option<[u8; 65]> {
    let d = Zeroizing::new(u256_from_be_bytes(private_scalar_be));
    if u256_is_zero(*d) || !u256_lt(*d, P256_N) {
        return None;
    }
    let pt = p256_scalar_mul(*d, P256Point::GENERATOR);
    let (ax, ay) = p256_to_affine(pt)?;
    let mut out = [0u8; 65];
    out[0] = 0x04;
    out[1..33].copy_from_slice(&u256_to_be_bytes(ax));
    out[33..65].copy_from_slice(&u256_to_be_bytes(ay));
    Some(out)
}

/// Derive the `33`-byte compressed (`0x02/0x03 || X`) NIST P-256 public key from a
/// big-endian 32-byte private scalar `1 <= d < n`.
pub fn p256_public_key_compressed(private_scalar_be: &[u8; 32]) -> Option<[u8; 33]> {
    let uncomp = p256_public_key_uncompressed(private_scalar_be)?;
    let mut out = [0u8; 33];
    out[0] = if (uncomp[64] & 1) == 0 { 0x02 } else { 0x03 };
    out[1..33].copy_from_slice(&uncomp[1..33]);
    Some(out)
}

fn parse_asn1_der_uint256(input: &[u8]) -> Option<([u64; 4], &[u8])> {
    if input.len() < 3 || input[0] != 0x02 {
        return None;
    }
    let len = input[1] as usize;
    if len == 0 || len > 33 || input.len() < 2 + len {
        return None;
    }
    let body = &input[2..2 + len];
    let rest = &input[2 + len..];
    // Canonical positive ASN.1 INTEGER: MSB must not have sign bit set, and leading 0x00
    // is permitted ONLY when needed to keep the next byte's MSB positive.
    if (body[0] & 0x80) != 0 {
        return None;
    }
    if body[0] == 0x00 && (body.len() == 1 || (body[1] & 0x80) == 0) {
        return None;
    }
    let stripped = if body[0] == 0x00 { &body[1..] } else { body };
    if stripped.is_empty() || stripped.len() > 32 {
        return None;
    }
    let mut be = [0u8; 32];
    be[32 - stripped.len()..].copy_from_slice(stripped);
    Some((u256_from_be_bytes(&be), rest))
}

fn parse_p256_der_signature(sig: &[u8]) -> Option<([u64; 4], [u64; 4])> {
    if sig.len() < 8 || sig.len() > 72 || sig[0] != 0x30 {
        return None;
    }
    let seq_len = sig[1] as usize;
    if seq_len + 2 != sig.len() {
        return None;
    }
    let (r, rem) = parse_asn1_der_uint256(&sig[2..])?;
    let (s, tail) = parse_asn1_der_uint256(rem)?;
    if !tail.is_empty() {
        return None;
    }
    Some((r, s))
}

fn parse_p256_raw_signature(sig: &[u8]) -> Option<([u64; 4], [u64; 4])> {
    if sig.len() != P256_RAW_SIGNATURE_LEN {
        return None;
    }
    let mut rb = [0u8; 32];
    let mut sb = [0u8; 32];
    rb.copy_from_slice(&sig[..32]);
    sb.copy_from_slice(&sig[32..64]);
    Some((u256_from_be_bytes(&rb), u256_from_be_bytes(&sb)))
}

fn p256_verify_rs(q: P256Point, e_mod_n: [u64; 4], r: [u64; 4], s: [u64; 4]) -> bool {
    if u256_is_zero(r) || !u256_lt(r, P256_N) || u256_is_zero(s) || !u256_lt(s, P256_N) {
        return false;
    }
    let w = u256_pow_mod(s, P256_N_MINUS_2, P256_N);
    let u1 = u256_mul_mod(e_mod_n, w, P256_N);
    let u2 = u256_mul_mod(r, w, P256_N);
    let p1 = p256_scalar_mul(u1, P256Point::GENERATOR);
    let p2 = p256_scalar_mul(u2, q);
    let sum = p256_point_add(p1, p2);
    let Some((rx, _ry)) = p256_to_affine(sum) else {
        return false;
    };
    let rx_mod_n = u256_cond_sub_with_carry(rx, 0, P256_N);
    u256_eq(rx_mod_n, r)
}

/// Verify a NIST P-256 (`secp256r1`) `ECDSA-SHA256` signature (either `64`-byte IEEE P1363
/// `r || s` or canonical X9.62 ASN.1 DER `SEQUENCE { INTEGER r, INTEGER s }`) over `message`
/// against a `65`-byte uncompressed, `33`-byte compressed, or `91`-byte SPKI DER public key.
pub fn p256_verify_sha256(
    uncompressed_or_compressed_pubkey: &[u8],
    message: &[u8],
    der_or_raw_r_s_sig: &[u8],
) -> bool {
    let Some(q) = p256_decode_pubkey_point(uncompressed_or_compressed_pubkey) else {
        return false;
    };
    let digest = sha256_bytes(message);
    let e_mod_n = u256_cond_sub_with_carry(u256_from_be_bytes(&digest), 0, P256_N);

    if der_or_raw_r_s_sig.len() == P256_RAW_SIGNATURE_LEN {
        if let Some((r, s)) = parse_p256_raw_signature(der_or_raw_r_s_sig) {
            if p256_verify_rs(q, e_mod_n, r, s) {
                return true;
            }
        }
    }
    if let Some((r, s)) = parse_p256_der_signature(der_or_raw_r_s_sig) {
        return p256_verify_rs(q, e_mod_n, r, s);
    }
    false
}

/// Encode a `64`-byte raw `r || s` P-256 signature as canonical ASN.1 DER (`SEQUENCE { INTEGER r, INTEGER s }`).
pub fn p256_encode_der_signature(raw_rs: &[u8; 64]) -> Vec<u8> {
    fn encode_der_int(bytes32: &[u8]) -> Vec<u8> {
        let first_nz = bytes32.iter().position(|&b| b != 0).unwrap_or(31);
        let trimmed = &bytes32[first_nz..];
        let needs_pad = (trimmed[0] & 0x80) != 0;
        let len = trimmed.len() + usize::from(needs_pad);
        let mut out = Vec::with_capacity(2 + len);
        out.push(0x02);
        out.push(len as u8);
        if needs_pad {
            out.push(0x00);
        }
        out.extend_from_slice(trimmed);
        out
    }
    let r_der = encode_der_int(&raw_rs[..32]);
    let s_der = encode_der_int(&raw_rs[32..64]);
    let total = r_der.len() + s_der.len();
    let mut seq = Vec::with_capacity(2 + total);
    seq.push(0x30);
    seq.push(total as u8);
    seq.extend_from_slice(&r_der);
    seq.extend_from_slice(&s_der);
    seq
}

/// Deterministically sign `message` with NIST P-256 `ECDSA-SHA256` per RFC 6979 (`HMAC-SHA256`),
/// returning the `64`-byte `r || s` signature (`None` if `private_scalar_be` is outside `1..n`).
pub fn p256_sign_sha256_rfc6979(private_scalar_be: &[u8; 32], message: &[u8]) -> Option<[u8; 64]> {
    let x = Zeroizing::new(u256_from_be_bytes(private_scalar_be));
    if u256_is_zero(*x) || !u256_lt(*x, P256_N) {
        return None;
    }
    let h1 = sha256_bytes(message);
    let z1 = u256_cond_sub_with_carry(u256_from_be_bytes(&h1), 0, P256_N);
    let x_octets = Zeroizing::new(u256_to_be_bytes(*x));
    let h1_octets = u256_to_be_bytes(z1);

    let mut v = Zeroizing::new([0x01u8; 32]);
    let mut k_mac = Zeroizing::new([0x00u8; 32]);

    let mut seed_in = Zeroizing::new([0u8; 97]);
    seed_in[..32].copy_from_slice(v.as_slice());
    seed_in[32] = 0x00;
    seed_in[33..65].copy_from_slice(x_octets.as_slice());
    seed_in[65..97].copy_from_slice(&h1_octets);
    *k_mac = hmac_sha256(k_mac.as_slice(), seed_in.as_slice());
    *v = hmac_sha256(k_mac.as_slice(), v.as_slice());

    seed_in[..32].copy_from_slice(v.as_slice());
    seed_in[32] = 0x01;
    *k_mac = hmac_sha256(k_mac.as_slice(), seed_in.as_slice());
    *v = hmac_sha256(k_mac.as_slice(), v.as_slice());

    for _ in 0..64 {
        *v = hmac_sha256(k_mac.as_slice(), v.as_slice());
        let k = Zeroizing::new(u256_from_be_bytes(&v));
        if !u256_is_zero(*k) && u256_lt(*k, P256_N) {
            let r_pt = p256_scalar_mul(*k, P256Point::GENERATOR);
            if let Some((rx, _ry)) = p256_to_affine(r_pt) {
                let r = u256_cond_sub_with_carry(rx, 0, P256_N);
                if !u256_is_zero(r) {
                    let k_inv = Zeroizing::new(u256_pow_mod(*k, P256_N_MINUS_2, P256_N));
                    let rx_prod = Zeroizing::new(u256_mul_mod(r, *x, P256_N));
                    let sum = Zeroizing::new(u256_add_mod(z1, *rx_prod, P256_N));
                    let s = u256_mul_mod(*k_inv, *sum, P256_N);
                    if !u256_is_zero(s) {
                        let mut sig = [0u8; 64];
                        sig[..32].copy_from_slice(&u256_to_be_bytes(r));
                        sig[32..64].copy_from_slice(&u256_to_be_bytes(s));
                        return Some(sig);
                    }
                }
            }
        }
        let mut retry_in = Zeroizing::new([0u8; 33]);
        retry_in[..32].copy_from_slice(v.as_slice());
        retry_in[32] = 0x00;
        *k_mac = hmac_sha256(k_mac.as_slice(), retry_in.as_slice());
        *v = hmac_sha256(k_mac.as_slice(), v.as_slice());
    }
    None
}

fn default_p256_algorithm() -> String {
    BIOMETRIC_ALG_P256_ECDSA_SHA256.to_string()
}

/// Attestation format slug for direct root-signed P-256 transcript proofs (default v1 format).
pub const ATTESTATION_FORMAT_P256_ROOT_TRANSCRIPT_V1: &str = "p256_root_transcript_v1";

/// Attestation format slug for Android Keystore X.509 DER certificate chain proofs (`1.3.6.1.4.1.11129.2.1.17`).
pub const ATTESTATION_FORMAT_ANDROID_KEY_X509_V1: &str = "android_key_attestation_x509_v1";

/// Attestation format slug for Apple `DCAppAttestService` CBOR `apple-appattest` proofs (`1.2.840.113635.100.8.2`).
pub const ATTESTATION_FORMAT_APPLE_APP_ATTEST_CBOR_V1: &str = "apple_app_attest_cbor_v1";

/// Android Key Attestation extension OID `1.3.6.1.4.1.11129.2.1.17` DER value bytes.
pub const OID_ANDROID_KEY_ATTESTATION: &[u8] =
    &[0x2b, 0x06, 0x01, 0x04, 0x01, 0xd6, 0x79, 0x02, 0x01, 0x11];

/// Apple App Attest anonymous attestation nonce extension OID `1.2.840.113635.100.8.2` DER value bytes.
pub const OID_APPLE_APP_ATTEST_NONCE: &[u8] =
    &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x63, 0x64, 0x08, 0x02];

const OID_EC_PUBLIC_KEY: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01];
const OID_SECP256R1: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07];
const OID_SECP384R1: &[u8] = &[0x2b, 0x81, 0x04, 0x00, 0x22];
const OID_RSA_ENCRYPTION: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01];

const OID_ECDSA_WITH_SHA256: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02];
const OID_ECDSA_WITH_SHA384: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x03];
const OID_SHA256_WITH_RSA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0b];
const OID_SHA384_WITH_RSA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0c];

const OID_X509_KEY_USAGE: &[u8] = &[0x55, 0x1d, 0x0f];
const OID_X509_BASIC_CONSTRAINTS: &[u8] = &[0x55, 0x1d, 0x13];

fn current_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        .min(i64::MAX as u64) as i64
}

/// Compute the 48-byte `SHA-384` digest of `data`.
pub fn sha384_bytes(data: &[u8]) -> [u8; 48] {
    let mut out = [0u8; 48];
    out.copy_from_slice(&Sha384::digest(data));
    out
}

/// Encode a canonical 91-byte X.509 `SubjectPublicKeyInfo` DER structure for a 65-byte uncompressed P-256 key.
pub fn p256_spki_der_from_uncompressed(uncompressed: &[u8; 65]) -> [u8; 91] {
    let mut out = [0u8; 91];
    out[..26].copy_from_slice(&P256_SPKI_UNCOMPRESSED_PREFIX);
    out[26..].copy_from_slice(uncompressed);
    out
}

/// Normalize an X.509 certificate serial number string (hex with optional `0x` or `:` separators)
/// into canonical lowercase even-length hexadecimal stripped of leading zero pad bytes.
pub fn normalize_attestation_serial_hex(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let without_prefix = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);
    let mut compact = String::with_capacity(without_prefix.len());
    for ch in without_prefix.chars() {
        if ch == ':' || ch == '-' || ch.is_ascii_whitespace() {
            continue;
        }
        if !ch.is_ascii_hexdigit() {
            return Err(format!(
                "invalid hex character '{ch}' in certificate serial"
            ));
        }
        compact.push(ch.to_ascii_lowercase());
    }
    if compact.is_empty() {
        return Err("certificate serial hex must not be empty".to_string());
    }
    if !compact.len().is_multiple_of(2) {
        compact.insert(0, '0');
    }
    let bytes = hex_decode(&compact).map_err(|e| e.to_string())?;
    if bytes.len() > 64 {
        return Err("certificate serial exceeds 64-byte maximum".to_string());
    }
    let first_nz = bytes
        .iter()
        .position(|&b| b != 0)
        .unwrap_or(bytes.len() - 1);
    Ok(hex_encode(&bytes[first_nz..]))
}

// ============================================================================
// Pure-Rust Base64 (Standard + URL-Safe, Padded or Unpadded)
// ============================================================================

/// Encode bytes using standard RFC 4648 Base64 with `=` padding.
pub fn base64_encode_standard(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    let mut i = 0usize;
    while i + 3 <= input.len() {
        let n =
            (u32::from(input[i]) << 16) | (u32::from(input[i + 1]) << 8) | u32::from(input[i + 2]);
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        out.push(TABLE[(n & 0x3f) as usize] as char);
        i += 3;
    }
    let rem = input.len() - i;
    if rem == 1 {
        let n = u32::from(input[i]) << 16;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push('=');
        out.push('=');
    } else if rem == 2 {
        let n = (u32::from(input[i]) << 16) | (u32::from(input[i + 1]) << 8);
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        out.push('=');
    }
    out
}

/// Decode standard or URL-safe RFC 4648 Base64 (ignoring ASCII whitespace, accepting padded or unpadded).
pub fn base64_decode_flexible(raw: &str) -> Result<Vec<u8>, String> {
    let cleaned: Vec<u8> = raw.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if cleaned.is_empty() {
        return Err("empty base64 payload".to_string());
    }
    let mut pad_count = 0usize;
    while pad_count < cleaned.len() && cleaned[cleaned.len() - 1 - pad_count] == b'=' {
        pad_count += 1;
    }
    if pad_count > 2 {
        return Err("invalid base64 padding length".to_string());
    }
    if pad_count > 0 && !cleaned.len().is_multiple_of(4) {
        return Err("padded base64 length must be a multiple of 4".to_string());
    }
    let data = &cleaned[..cleaned.len() - pad_count];
    if data.len() % 4 == 1 {
        return Err("invalid base64 payload length (mod 4 == 1)".to_string());
    }
    let decode_val = |b: u8| -> Result<u32, String> {
        match b {
            b'A'..=b'Z' => Ok(u32::from(b - b'A')),
            b'a'..=b'z' => Ok(u32::from(b - b'a' + 26)),
            b'0'..=b'9' => Ok(u32::from(b - b'0' + 52)),
            b'+' | b'-' => Ok(62),
            b'/' | b'_' => Ok(63),
            _ => Err(format!("invalid base64 byte 0x{b:02x}")),
        }
    };
    let mut out = Vec::with_capacity((data.len() * 3) / 4);
    let mut i = 0usize;
    while i + 4 <= data.len() {
        let a = decode_val(data[i])?;
        let b = decode_val(data[i + 1])?;
        let c = decode_val(data[i + 2])?;
        let d = decode_val(data[i + 3])?;
        let triple = (a << 18) | (b << 12) | (c << 6) | d;
        out.push(((triple >> 16) & 0xff) as u8);
        out.push(((triple >> 8) & 0xff) as u8);
        out.push((triple & 0xff) as u8);
        i += 4;
    }
    let rem = data.len() - i;
    if rem == 2 {
        if pad_count != 0 && pad_count != 2 {
            return Err("inconsistent base64 padding for 1-byte tail".to_string());
        }
        let a = decode_val(data[i])?;
        let b = decode_val(data[i + 1])?;
        if (b & 0x0f) != 0 {
            return Err("non-canonical trailing bits in base64".to_string());
        }
        out.push(((a << 2) | (b >> 4)) as u8);
    } else if rem == 3 {
        if pad_count != 0 && pad_count != 1 {
            return Err("inconsistent base64 padding for 2-byte tail".to_string());
        }
        let a = decode_val(data[i])?;
        let b = decode_val(data[i + 1])?;
        let c = decode_val(data[i + 2])?;
        if (c & 0x03) != 0 {
            return Err("non-canonical trailing bits in base64".to_string());
        }
        let pair = (a << 12) | (b << 6) | c;
        out.push(((pair >> 10) & 0xff) as u8);
        out.push(((pair >> 2) & 0xff) as u8);
    } else if pad_count != 0 {
        return Err("unexpected padding on full base64 quantum".to_string());
    }
    Ok(out)
}

// ============================================================================
// Pure-Rust NIST P-384 (`secp384r1`) ECDSA Verification & RFC 6979 Signing
// ============================================================================

const P384_ZERO: [u64; 6] = [0, 0, 0, 0, 0, 0];
const P384_ONE: [u64; 6] = [1, 0, 0, 0, 0, 0];

const P384_P: [u64; 6] = [
    0x0000_0000_ffff_ffff,
    0xffff_ffff_0000_0000,
    0xffff_ffff_ffff_fffe,
    0xffff_ffff_ffff_ffff,
    0xffff_ffff_ffff_ffff,
    0xffff_ffff_ffff_ffff,
];

const P384_P_MINUS_2: [u64; 6] = [
    0x0000_0000_ffff_fffd,
    0xffff_ffff_0000_0000,
    0xffff_ffff_ffff_fffe,
    0xffff_ffff_ffff_ffff,
    0xffff_ffff_ffff_ffff,
    0xffff_ffff_ffff_ffff,
];

const P384_P_PLUS_1_DIV_4: [u64; 6] = [
    0x0000_0000_4000_0000,
    0xbfff_ffff_c000_0000,
    0xffff_ffff_ffff_ffff,
    0xffff_ffff_ffff_ffff,
    0xffff_ffff_ffff_ffff,
    0x3fff_ffff_ffff_ffff,
];

const P384_B: [u64; 6] = [
    0x2a85_c8ed_d3ec_2aef,
    0xc656_398d_8a2e_d19d,
    0x0314_088f_5013_875a,
    0x181d_9c6e_fe81_4112,
    0x988e_056b_e3f8_2d19,
    0xb331_2fa7_e23e_e7e4,
];

const P384_N: [u64; 6] = [
    0xecec_196a_ccc5_2973,
    0x581a_0db2_48b0_a77a,
    0xc763_4d81_f437_2ddf,
    0xffff_ffff_ffff_ffff,
    0xffff_ffff_ffff_ffff,
    0xffff_ffff_ffff_ffff,
];

const P384_N_MINUS_2: [u64; 6] = [
    0xecec_196a_ccc5_2971,
    0x581a_0db2_48b0_a77a,
    0xc763_4d81_f437_2ddf,
    0xffff_ffff_ffff_ffff,
    0xffff_ffff_ffff_ffff,
    0xffff_ffff_ffff_ffff,
];

const P384_GX: [u64; 6] = [
    0x3a54_5e38_7276_0ab7,
    0x5502_f25d_bf55_296c,
    0x59f7_41e0_8254_2a38,
    0x6e1d_3b62_8ba7_9b98,
    0x8eb1_c71e_f320_ad74,
    0xaa87_ca22_be8b_0537,
];

const P384_GY: [u64; 6] = [
    0x7a43_1d7c_90ea_0e5f,
    0x0a60_b1ce_1d7e_819d,
    0xe9da_3113_b5f0_b8c0,
    0xf8f4_1dbd_289a_147c,
    0x5d9e_98bf_9292_dc29,
    0x3617_de4a_9626_2c6f,
];

fn u384_from_be_bytes(bytes: &[u8; 48]) -> [u64; 6] {
    let mut out = [0u64; 6];
    for (i, slot) in out.iter_mut().enumerate() {
        let off = (5 - i) * 8;
        let mut buf = [0u8; 8];
        buf.copy_from_slice(&bytes[off..off + 8]);
        *slot = u64::from_be_bytes(buf);
    }
    out
}

fn u384_to_be_bytes(v: [u64; 6]) -> [u8; 48] {
    let mut out = [0u8; 48];
    for (i, &limb) in v.iter().enumerate() {
        let off = (5 - i) * 8;
        out[off..off + 8].copy_from_slice(&limb.to_be_bytes());
    }
    out
}

fn u384_is_zero(a: [u64; 6]) -> bool {
    ct_eq(&u384_to_be_bytes(a), &[0u8; 48])
}

fn u384_eq(a: [u64; 6], b: [u64; 6]) -> bool {
    ct_eq(&u384_to_be_bytes(a), &u384_to_be_bytes(b))
}

fn u384_lt(a: [u64; 6], m: [u64; 6]) -> bool {
    let mut borrow = 0u128;
    for i in 0..6 {
        let lhs = u128::from(a[i]);
        let rhs = u128::from(m[i]) + borrow;
        borrow = u128::from(lhs < rhs);
    }
    borrow == 1
}

fn u384_cond_sub_with_carry(val: [u64; 6], top_carry: u64, m: [u64; 6]) -> [u64; 6] {
    let mut diff = [0u64; 6];
    let mut borrow = 0u128;
    for i in 0..6 {
        let lhs = u128::from(val[i]);
        let rhs = u128::from(m[i]) + borrow;
        diff[i] = lhs.wrapping_sub(rhs) as u64;
        borrow = u128::from(lhs < rhs);
    }
    let ge_m = (top_carry != 0) || (borrow == 0);
    let mask = if ge_m { u64::MAX } else { 0 };
    [
        val[0] ^ (mask & (val[0] ^ diff[0])),
        val[1] ^ (mask & (val[1] ^ diff[1])),
        val[2] ^ (mask & (val[2] ^ diff[2])),
        val[3] ^ (mask & (val[3] ^ diff[3])),
        val[4] ^ (mask & (val[4] ^ diff[4])),
        val[5] ^ (mask & (val[5] ^ diff[5])),
    ]
}

fn u384_add_mod(a: [u64; 6], b: [u64; 6], m: [u64; 6]) -> [u64; 6] {
    let mut sum = [0u64; 6];
    let mut carry = 0u128;
    for i in 0..6 {
        let t = u128::from(a[i]) + u128::from(b[i]) + carry;
        sum[i] = t as u64;
        carry = t >> 64;
    }
    u384_cond_sub_with_carry(sum, carry as u64, m)
}

fn u384_sub_mod(a: [u64; 6], b: [u64; 6], m: [u64; 6]) -> [u64; 6] {
    let mut diff = [0u64; 6];
    let mut borrow = 0u128;
    for i in 0..6 {
        let lhs = u128::from(a[i]);
        let rhs = u128::from(b[i]) + borrow;
        diff[i] = lhs.wrapping_sub(rhs) as u64;
        borrow = u128::from(lhs < rhs);
    }
    if borrow != 0 {
        let mut fixed = [0u64; 6];
        let mut carry = 0u128;
        for i in 0..6 {
            let t = u128::from(diff[i]) + u128::from(m[i]) + carry;
            fixed[i] = t as u64;
            carry = t >> 64;
        }
        fixed
    } else {
        diff
    }
}

fn u384_mul_mod(a: [u64; 6], b: [u64; 6], m: [u64; 6]) -> [u64; 6] {
    let mut prod = [0u64; 12];
    for i in 0..6 {
        let mut carry = 0u128;
        for j in 0..6 {
            let t = u128::from(a[i]) * u128::from(b[j]) + u128::from(prod[i + j]) + carry;
            prod[i + j] = t as u64;
            carry = t >> 64;
        }
        prod[i + 6] = carry as u64;
    }
    let hi = [prod[6], prod[7], prod[8], prod[9], prod[10], prod[11]];
    let mut rem = u384_cond_sub_with_carry(hi, 0, m);
    for limb_idx in (0..6).rev() {
        let word = prod[limb_idx];
        for bit_idx in (0..64).rev() {
            let bit = (word >> bit_idx) & 1;
            let top_carry = rem[5] >> 63;
            let shifted = [
                (rem[0] << 1) | bit,
                (rem[1] << 1) | (rem[0] >> 63),
                (rem[2] << 1) | (rem[1] >> 63),
                (rem[3] << 1) | (rem[2] >> 63),
                (rem[4] << 1) | (rem[3] >> 63),
                (rem[5] << 1) | (rem[4] >> 63),
            ];
            rem = u384_cond_sub_with_carry(shifted, top_carry, m);
        }
    }
    rem
}

fn u384_pow_mod(base: [u64; 6], exp: [u64; 6], m: [u64; 6]) -> [u64; 6] {
    let mut acc = P384_ONE;
    let mut cur = base;
    for &word in &exp {
        for bit in 0..64 {
            if ((word >> bit) & 1) == 1 {
                acc = u384_mul_mod(acc, cur, m);
            }
            cur = u384_mul_mod(cur, cur, m);
        }
    }
    acc
}

#[derive(Clone, Copy)]
struct P384Point {
    x: [u64; 6],
    y: [u64; 6],
    z: [u64; 6],
    infinity: bool,
}

impl P384Point {
    const INFINITY: Self = Self {
        x: P384_ZERO,
        y: P384_ONE,
        z: P384_ZERO,
        infinity: true,
    };

    const GENERATOR: Self = Self {
        x: P384_GX,
        y: P384_GY,
        z: P384_ONE,
        infinity: false,
    };
}

fn p384_fp_double(a: [u64; 6]) -> [u64; 6] {
    u384_add_mod(a, a, P384_P)
}

fn p384_fp_triple(a: [u64; 6]) -> [u64; 6] {
    u384_add_mod(p384_fp_double(a), a, P384_P)
}

fn p384_point_double(p: P384Point) -> P384Point {
    if p.infinity || u384_is_zero(p.z) || u384_is_zero(p.y) {
        return P384Point::INFINITY;
    }
    let delta = u384_mul_mod(p.z, p.z, P384_P);
    let gamma = u384_mul_mod(p.y, p.y, P384_P);
    let beta = u384_mul_mod(p.x, gamma, P384_P);
    let x_minus_d = u384_sub_mod(p.x, delta, P384_P);
    let x_plus_d = u384_add_mod(p.x, delta, P384_P);
    let alpha = p384_fp_triple(u384_mul_mod(x_minus_d, x_plus_d, P384_P));

    let four_beta = p384_fp_double(p384_fp_double(beta));
    let eight_beta = p384_fp_double(four_beta);
    let alpha_sq = u384_mul_mod(alpha, alpha, P384_P);
    let x3 = u384_sub_mod(alpha_sq, eight_beta, P384_P);
    let z3 = p384_fp_double(u384_mul_mod(p.y, p.z, P384_P));

    let gamma_sq = u384_mul_mod(gamma, gamma, P384_P);
    let eight_gamma_sq = p384_fp_double(p384_fp_double(p384_fp_double(gamma_sq)));
    let y3 = u384_sub_mod(
        u384_mul_mod(alpha, u384_sub_mod(four_beta, x3, P384_P), P384_P),
        eight_gamma_sq,
        P384_P,
    );
    P384Point {
        x: x3,
        y: y3,
        z: z3,
        infinity: false,
    }
}

fn p384_point_add(p: P384Point, q: P384Point) -> P384Point {
    if p.infinity || u384_is_zero(p.z) {
        return q;
    }
    if q.infinity || u384_is_zero(q.z) {
        return p;
    }
    let z1_sq = u384_mul_mod(p.z, p.z, P384_P);
    let z2_sq = u384_mul_mod(q.z, q.z, P384_P);
    let u1 = u384_mul_mod(p.x, z2_sq, P384_P);
    let u2 = u384_mul_mod(q.x, z1_sq, P384_P);
    let s1 = u384_mul_mod(p.y, u384_mul_mod(z2_sq, q.z, P384_P), P384_P);
    let s2 = u384_mul_mod(q.y, u384_mul_mod(z1_sq, p.z, P384_P), P384_P);

    if u384_eq(u1, u2) {
        if u384_eq(s1, s2) {
            return p384_point_double(p);
        }
        return P384Point::INFINITY;
    }

    let h = u384_sub_mod(u2, u1, P384_P);
    let r = u384_sub_mod(s2, s1, P384_P);
    let h_sq = u384_mul_mod(h, h, P384_P);
    let h_cu = u384_mul_mod(h_sq, h, P384_P);
    let v = u384_mul_mod(u1, h_sq, P384_P);

    let r_sq = u384_mul_mod(r, r, P384_P);
    let x3 = u384_sub_mod(u384_sub_mod(r_sq, h_cu, P384_P), p384_fp_double(v), P384_P);
    let y3 = u384_sub_mod(
        u384_mul_mod(r, u384_sub_mod(v, x3, P384_P), P384_P),
        u384_mul_mod(s1, h_cu, P384_P),
        P384_P,
    );
    let z3 = u384_mul_mod(u384_mul_mod(p.z, q.z, P384_P), h, P384_P);
    P384Point {
        x: x3,
        y: y3,
        z: z3,
        infinity: false,
    }
}

fn p384_scalar_mul(scalar: [u64; 6], base: P384Point) -> P384Point {
    let mut acc = P384Point::INFINITY;
    let mut addend = base;
    for &word in &scalar {
        for bit in 0..64 {
            if ((word >> bit) & 1) == 1 {
                acc = p384_point_add(acc, addend);
            }
            addend = p384_point_double(addend);
        }
    }
    acc
}

fn p384_to_affine(p: P384Point) -> Option<([u64; 6], [u64; 6])> {
    if p.infinity || u384_is_zero(p.z) {
        return None;
    }
    let z_inv = u384_pow_mod(p.z, P384_P_MINUS_2, P384_P);
    let z_inv2 = u384_mul_mod(z_inv, z_inv, P384_P);
    let z_inv3 = u384_mul_mod(z_inv2, z_inv, P384_P);
    let ax = u384_mul_mod(p.x, z_inv2, P384_P);
    let ay = u384_mul_mod(p.y, z_inv3, P384_P);
    Some((ax, ay))
}

fn p384_rhs_from_x(x: [u64; 6]) -> [u64; 6] {
    let x2 = u384_mul_mod(x, x, P384_P);
    let x3 = u384_mul_mod(x2, x, P384_P);
    let three_x = p384_fp_triple(x);
    u384_add_mod(u384_sub_mod(x3, three_x, P384_P), P384_B, P384_P)
}

fn p384_is_on_curve(x: [u64; 6], y: [u64; 6]) -> bool {
    if !u384_lt(x, P384_P) || !u384_lt(y, P384_P) {
        return false;
    }
    let y2 = u384_mul_mod(y, y, P384_P);
    u384_eq(y2, p384_rhs_from_x(x))
}

fn p384_decode_pubkey_point(pubkey: &[u8]) -> Option<P384Point> {
    match pubkey.len() {
        97 if pubkey[0] == 0x04 => {
            let mut xb = [0u8; 48];
            let mut yb = [0u8; 48];
            xb.copy_from_slice(&pubkey[1..49]);
            yb.copy_from_slice(&pubkey[49..97]);
            let x = u384_from_be_bytes(&xb);
            let y = u384_from_be_bytes(&yb);
            if !p384_is_on_curve(x, y) {
                return None;
            }
            Some(P384Point {
                x,
                y,
                z: P384_ONE,
                infinity: false,
            })
        }
        49 if pubkey[0] == 0x02 || pubkey[0] == 0x03 => {
            let y_parity = u64::from(pubkey[0] & 1);
            let mut xb = [0u8; 48];
            xb.copy_from_slice(&pubkey[1..49]);
            let x = u384_from_be_bytes(&xb);
            if !u384_lt(x, P384_P) {
                return None;
            }
            let rhs = p384_rhs_from_x(x);
            let mut y = u384_pow_mod(rhs, P384_P_PLUS_1_DIV_4, P384_P);
            if !u384_eq(u384_mul_mod(y, y, P384_P), rhs) {
                return None;
            }
            if (y[0] & 1) != y_parity {
                if u384_is_zero(y) {
                    return None;
                }
                y = u384_sub_mod(P384_ZERO, y, P384_P);
            }
            if !p384_is_on_curve(x, y) {
                return None;
            }
            Some(P384Point {
                x,
                y,
                z: P384_ONE,
                infinity: false,
            })
        }
        _ => None,
    }
}

/// Derive the 97-byte uncompressed (`0x04 || X(48) || Y(48)`) NIST P-384 public key from a 48-byte big-endian scalar.
pub fn p384_public_key_uncompressed(private_scalar_be: &[u8; 48]) -> Option<[u8; 97]> {
    let d = Zeroizing::new(u384_from_be_bytes(private_scalar_be));
    if u384_is_zero(*d) || !u384_lt(*d, P384_N) {
        return None;
    }
    let pt = p384_scalar_mul(*d, P384Point::GENERATOR);
    let (ax, ay) = p384_to_affine(pt)?;
    let mut out = [0u8; 97];
    out[0] = 0x04;
    out[1..49].copy_from_slice(&u384_to_be_bytes(ax));
    out[49..97].copy_from_slice(&u384_to_be_bytes(ay));
    Some(out)
}

fn parse_asn1_der_uint384(input: &[u8]) -> Option<([u64; 6], &[u8])> {
    let (tag, _raw, body, rest) = der_read_tlv(input).ok()?;
    if tag != 0x02 || body.is_empty() || body.len() > 49 {
        return None;
    }
    if (body[0] & 0x80) != 0 {
        return None;
    }
    if body[0] == 0x00 && (body.len() == 1 || (body[1] & 0x80) == 0) {
        return None;
    }
    let stripped = if body[0] == 0x00 { &body[1..] } else { body };
    if stripped.is_empty() || stripped.len() > 48 {
        return None;
    }
    let mut be = [0u8; 48];
    be[48 - stripped.len()..].copy_from_slice(stripped);
    Some((u384_from_be_bytes(&be), rest))
}

fn parse_p384_signature(sig: &[u8]) -> Option<([u64; 6], [u64; 6])> {
    if sig.len() == 96 && sig[0] != 0x30 {
        let mut rb = [0u8; 48];
        let mut sb = [0u8; 48];
        rb.copy_from_slice(&sig[..48]);
        sb.copy_from_slice(&sig[48..96]);
        return Some((u384_from_be_bytes(&rb), u384_from_be_bytes(&sb)));
    }
    let (tag, _raw, seq_body, outer_rest) = der_read_tlv(sig).ok()?;
    if tag != 0x30 || !outer_rest.is_empty() {
        return None;
    }
    let (r, rem) = parse_asn1_der_uint384(seq_body)?;
    let (s, tail) = parse_asn1_der_uint384(rem)?;
    if !tail.is_empty() {
        return None;
    }
    Some((r, s))
}

fn p384_verify_prehashed(pubkey: &[u8], digest: &[u8], der_or_raw_sig: &[u8]) -> bool {
    let Some(q) = p384_decode_pubkey_point(pubkey) else {
        return false;
    };
    let Some((r, s)) = parse_p384_signature(der_or_raw_sig) else {
        return false;
    };
    if u384_is_zero(r) || !u384_lt(r, P384_N) || u384_is_zero(s) || !u384_lt(s, P384_N) {
        return false;
    }
    let mut e_be = [0u8; 48];
    if digest.len() >= 48 {
        e_be.copy_from_slice(&digest[..48]);
    } else {
        e_be[48 - digest.len()..].copy_from_slice(digest);
    }
    let e_mod_n = u384_cond_sub_with_carry(u384_from_be_bytes(&e_be), 0, P384_N);
    let w = u384_pow_mod(s, P384_N_MINUS_2, P384_N);
    let u1 = u384_mul_mod(e_mod_n, w, P384_N);
    let u2 = u384_mul_mod(r, w, P384_N);
    let p1 = p384_scalar_mul(u1, P384Point::GENERATOR);
    let p2 = p384_scalar_mul(u2, q);
    let Some((rx, _ry)) = p384_to_affine(p384_point_add(p1, p2)) else {
        return false;
    };
    let rx_mod_n = u384_cond_sub_with_carry(rx, 0, P384_N);
    u384_eq(rx_mod_n, r)
}

/// Verify a NIST P-384 `ECDSA-SHA384` signature (DER or 96-byte `r || s`) over `message`.
pub fn p384_verify_sha384(pubkey: &[u8], message: &[u8], der_or_raw_sig: &[u8]) -> bool {
    let digest = sha384_bytes(message);
    p384_verify_prehashed(pubkey, &digest, der_or_raw_sig)
}

/// Verify a NIST P-384 `ECDSA-SHA256` signature (DER or 96-byte `r || s`) over `message`.
pub fn p384_verify_sha256(pubkey: &[u8], message: &[u8], der_or_raw_sig: &[u8]) -> bool {
    let digest = sha256_bytes(message);
    p384_verify_prehashed(pubkey, &digest, der_or_raw_sig)
}

/// Encode a 96-byte raw `r || s` NIST P-384 signature as canonical ASN.1 DER.
pub fn p384_encode_der_signature(raw_rs: &[u8; 96]) -> Vec<u8> {
    fn encode_der_int48(bytes48: &[u8]) -> Vec<u8> {
        let first_nz = bytes48.iter().position(|&b| b != 0).unwrap_or(47);
        let trimmed = &bytes48[first_nz..];
        let needs_pad = (trimmed[0] & 0x80) != 0;
        let len = trimmed.len() + usize::from(needs_pad);
        let mut out = Vec::with_capacity(2 + len);
        out.push(0x02);
        out.push(len as u8);
        if needs_pad {
            out.push(0x00);
        }
        out.extend_from_slice(trimmed);
        out
    }
    let r_der = encode_der_int48(&raw_rs[..48]);
    let s_der = encode_der_int48(&raw_rs[48..96]);
    let total = r_der.len() + s_der.len();
    let mut seq = Vec::with_capacity(3 + total);
    seq.push(0x30);
    if total < 128 {
        seq.push(total as u8);
    } else {
        seq.push(0x81);
        seq.push(total as u8);
    }
    seq.extend_from_slice(&r_der);
    seq.extend_from_slice(&s_der);
    seq
}

/// Deterministic NIST P-384 `ECDSA-SHA384` signing (HMAC-DRBG over SHA-256) returning 96-byte `r || s`.
pub fn p384_sign_sha384_deterministic(
    private_scalar_be: &[u8; 48],
    message: &[u8],
) -> Option<[u8; 96]> {
    let x = Zeroizing::new(u384_from_be_bytes(private_scalar_be));
    if u384_is_zero(*x) || !u384_lt(*x, P384_N) {
        return None;
    }
    let h1 = sha384_bytes(message);
    let z1 = u384_cond_sub_with_carry(u384_from_be_bytes(&h1), 0, P384_N);
    let z1_be = u384_to_be_bytes(z1);

    for counter in 0u32..64 {
        let mut seed_msg = Zeroizing::new([0u8; 100]);
        seed_msg[..48].copy_from_slice(private_scalar_be);
        seed_msg[48..96].copy_from_slice(&z1_be);
        seed_msg[96..100].copy_from_slice(&counter.to_be_bytes());
        let lo = hmac_sha256(b"selfware-p384-det-k-hi", seed_msg.as_slice());
        let hi = hmac_sha256(b"selfware-p384-det-k-lo", seed_msg.as_slice());
        let mut kb = Zeroizing::new([0u8; 48]);
        kb[..32].copy_from_slice(&lo);
        kb[32..48].copy_from_slice(&hi[..16]);
        let k = Zeroizing::new(u384_cond_sub_with_carry(u384_from_be_bytes(&kb), 0, P384_N));
        if !u384_is_zero(*k) && u384_lt(*k, P384_N) {
            if let Some((rx, _ry)) = p384_to_affine(p384_scalar_mul(*k, P384Point::GENERATOR)) {
                let r = u384_cond_sub_with_carry(rx, 0, P384_N);
                if !u384_is_zero(r) {
                    let k_inv = Zeroizing::new(u384_pow_mod(*k, P384_N_MINUS_2, P384_N));
                    let rx_prod = Zeroizing::new(u384_mul_mod(r, *x, P384_N));
                    let sum = Zeroizing::new(u384_add_mod(z1, *rx_prod, P384_N));
                    let s = u384_mul_mod(*k_inv, *sum, P384_N);
                    if !u384_is_zero(s) {
                        let mut sig = [0u8; 96];
                        sig[..48].copy_from_slice(&u384_to_be_bytes(r));
                        sig[48..96].copy_from_slice(&u384_to_be_bytes(s));
                        return Some(sig);
                    }
                }
            }
        }
    }
    None
}

// ============================================================================
// Pure-Rust RSA PKCS#1 v1.5 (`SHA-256` & `SHA-384`) Signature Verification
// ============================================================================

const RSA_DIGEST_INFO_SHA256_PREFIX: [u8; 19] = [
    0x30, 0x31, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01, 0x05,
    0x00, 0x04, 0x20,
];

const RSA_DIGEST_INFO_SHA384_PREFIX: [u8; 19] = [
    0x30, 0x41, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x02, 0x05,
    0x00, 0x04, 0x30,
];

fn biguint_from_be_padded(be: &[u8], limb_count: usize) -> Vec<u64> {
    let mut limbs = vec![0u64; limb_count];
    for (idx, &byte) in be.iter().rev().enumerate() {
        let limb_idx = idx / 8;
        let shift = (idx % 8) * 8;
        if limb_idx < limb_count {
            limbs[limb_idx] |= u64::from(byte) << shift;
        }
    }
    limbs
}

fn biguint_to_be_exact(limbs: &[u64], byte_len: usize) -> Vec<u8> {
    let mut out = vec![0u8; byte_len];
    for idx in 0..byte_len {
        let limb_idx = idx / 8;
        let shift = (idx % 8) * 8;
        let byte = if limb_idx < limbs.len() {
            ((limbs[limb_idx] >> shift) & 0xff) as u8
        } else {
            0
        };
        out[byte_len - 1 - idx] = byte;
    }
    out
}

fn biguint_ge(a: &[u64], b: &[u64]) -> bool {
    for i in (0..a.len()).rev() {
        if a[i] != b[i] {
            return a[i] > b[i];
        }
    }
    true
}

fn biguint_is_zero(a: &[u64]) -> bool {
    a.iter().all(|&w| w == 0)
}

fn biguint_sub_assign(a: &mut [u64], b: &[u64]) {
    let mut borrow = 0u128;
    for i in 0..a.len() {
        let lhs = u128::from(a[i]);
        let rhs = u128::from(b[i]) + borrow;
        a[i] = lhs.wrapping_sub(rhs) as u64;
        borrow = u128::from(lhs < rhs);
    }
}

fn biguint_mul_mod(a: &[u64], b: &[u64], m: &[u64]) -> Vec<u64> {
    let n = m.len();
    let mut prod = vec![0u64; 2 * n];
    for i in 0..n {
        if a[i] == 0 {
            continue;
        }
        let mut carry = 0u128;
        for j in 0..n {
            let t = u128::from(a[i]) * u128::from(b[j]) + u128::from(prod[i + j]) + carry;
            prod[i + j] = t as u64;
            carry = t >> 64;
        }
        prod[i + n] = carry as u64;
    }

    let mut rem = vec![0u64; n];
    let Some(top_nz) = prod.iter().rposition(|&w| w != 0) else {
        return rem;
    };
    for limb_idx in (0..=top_nz).rev() {
        let word = prod[limb_idx];
        let start_bit = if limb_idx == top_nz {
            63 - (word.leading_zeros() as usize)
        } else {
            63
        };
        for bit_idx in (0..=start_bit).rev() {
            let bit = (word >> bit_idx) & 1;
            let top_carry = rem[n - 1] >> 63;
            for k in (1..n).rev() {
                rem[k] = (rem[k] << 1) | (rem[k - 1] >> 63);
            }
            rem[0] = (rem[0] << 1) | bit;
            if top_carry != 0 || biguint_ge(&rem, m) {
                biguint_sub_assign(&mut rem, m);
            }
        }
    }
    rem
}

fn biguint_modpow_be(base_be: &[u8], exp_be: &[u8], mod_be: &[u8]) -> Option<Vec<u8>> {
    if mod_be.is_empty() || mod_be[0] == 0 || (mod_be[mod_be.len() - 1] & 1) == 0 {
        return None;
    }
    let k = mod_be.len();
    if base_be.len() > k {
        return None;
    }
    let n_limbs = k.div_ceil(8);
    let m = biguint_from_be_padded(mod_be, n_limbs);
    let s = biguint_from_be_padded(base_be, n_limbs);
    if biguint_is_zero(&s) || biguint_ge(&s, &m) {
        return None;
    }
    let mut acc = vec![0u64; n_limbs];
    acc[0] = 1;
    let first_exp_nz = exp_be.iter().position(|&b| b != 0)?;
    for &byte in &exp_be[first_exp_nz..] {
        for bit_idx in (0..8).rev() {
            acc = biguint_mul_mod(&acc, &acc, &m);
            if ((byte >> bit_idx) & 1) == 1 {
                acc = biguint_mul_mod(&acc, &s, &m);
            }
        }
    }
    Some(biguint_to_be_exact(&acc, k))
}

fn rsa_verify_pkcs1_v15_inner(
    modulus_be: &[u8],
    exponent_be: &[u8],
    digest_info_prefix: &[u8],
    digest: &[u8],
    signature: &[u8],
) -> bool {
    let k = modulus_be.len();
    // Enforce >= 2048-bit (256-byte, MSB >= 0x80 or > 256 bytes) and <= 8192-bit (1024-byte) odd RSA modulus.
    if !(256..=1024).contains(&k) || modulus_be[0] == 0 || (modulus_be[k - 1] & 1) == 0 {
        return false;
    }
    if k == 256 && (modulus_be[0] & 0x80) == 0 {
        return false;
    }
    if signature.len() != k || exponent_be.is_empty() || exponent_be.len() > k {
        return false;
    }
    // RSA public exponent must be odd and >= 3 (typically 65537).
    if (exponent_be[exponent_be.len() - 1] & 1) == 0
        || (exponent_be.len() == 1 && exponent_be[0] < 3)
    {
        return false;
    }
    let t_len = digest_info_prefix.len() + digest.len();
    if k < t_len + 11 {
        return false;
    }
    let Some(em) = biguint_modpow_be(signature, exponent_be, modulus_be) else {
        return false;
    };
    let ps_len = k - t_len - 3;
    let mut expected_em = Vec::with_capacity(k);
    expected_em.push(0x00);
    expected_em.push(0x01);
    expected_em.resize(2 + ps_len, 0xff);
    expected_em.push(0x00);
    expected_em.extend_from_slice(digest_info_prefix);
    expected_em.extend_from_slice(digest);
    ct_eq(&em, &expected_em)
}

/// Verify an RFC 8017 `RSASSA-PKCS1-v1_5` `SHA-256` signature over `message`.
pub fn rsa_verify_pkcs1_v15_sha256(
    modulus_be: &[u8],
    exponent_be: &[u8],
    message: &[u8],
    signature: &[u8],
) -> bool {
    let digest = sha256_bytes(message);
    rsa_verify_pkcs1_v15_inner(
        modulus_be,
        exponent_be,
        &RSA_DIGEST_INFO_SHA256_PREFIX,
        &digest,
        signature,
    )
}

/// Verify an RFC 8017 `RSASSA-PKCS1-v1_5` `SHA-384` signature over `message`.
pub fn rsa_verify_pkcs1_v15_sha384(
    modulus_be: &[u8],
    exponent_be: &[u8],
    message: &[u8],
    signature: &[u8],
) -> bool {
    let digest = sha384_bytes(message);
    rsa_verify_pkcs1_v15_inner(
        modulus_be,
        exponent_be,
        &RSA_DIGEST_INFO_SHA384_PREFIX,
        &digest,
        signature,
    )
}

// ============================================================================
// Pure-Rust ASN.1 DER, X.509 Chain, Android Key Attestation, & Apple App Attest
// ============================================================================

/// Read one canonical definite-length ASN.1 DER TLV, returning `(tag, full_tlv_bytes, value_bytes, remaining_bytes)`.
fn der_read_tlv(input: &[u8]) -> Result<(u8, &[u8], &[u8], &[u8]), String> {
    if input.len() < 2 {
        return Err("truncated ASN.1 DER TLV header".to_string());
    }
    let tag = input[0];
    let first_len = input[1];
    let (hdr_len, val_len) = if (first_len & 0x80) == 0 {
        (2usize, usize::from(first_len))
    } else {
        let num_bytes = usize::from(first_len & 0x7f);
        if num_bytes == 0 || num_bytes > 4 {
            return Err("indefinite or oversized ASN.1 DER length encoding".to_string());
        }
        if input.len() < 2 + num_bytes {
            return Err("truncated multi-byte ASN.1 DER length".to_string());
        }
        if input[2] == 0 {
            return Err("non-minimal leading zero in ASN.1 DER length".to_string());
        }
        let mut len = 0usize;
        for &b in &input[2..2 + num_bytes] {
            len = (len << 8) | usize::from(b);
        }
        if len < 128 {
            return Err("non-minimal multi-byte ASN.1 DER length (< 128)".to_string());
        }
        (2 + num_bytes, len)
    };
    let end = hdr_len
        .checked_add(val_len)
        .ok_or_else(|| "ASN.1 DER length overflow".to_string())?;
    if input.len() < end {
        return Err("ASN.1 DER value exceeds enclosing buffer".to_string());
    }
    Ok((tag, &input[..end], &input[hdr_len..end], &input[end..]))
}

fn der_read_nonneg_int_bytes(input: &[u8]) -> Result<(&[u8], &[u8]), String> {
    let (tag, _raw, body, rest) = der_read_tlv(input)?;
    if tag != 0x02 || body.is_empty() {
        return Err("expected non-empty ASN.1 DER INTEGER".to_string());
    }
    if (body[0] & 0x80) != 0 {
        return Err("negative ASN.1 DER INTEGER rejected".to_string());
    }
    if body.len() > 1 && body[0] == 0x00 && (body[1] & 0x80) == 0 {
        return Err("non-minimal leading zero in ASN.1 DER INTEGER".to_string());
    }
    let stripped = if body.len() > 1 && body[0] == 0x00 {
        &body[1..]
    } else {
        body
    };
    Ok((stripped, rest))
}

fn der_read_small_u32(input: &[u8]) -> Result<(u32, &[u8]), String> {
    let (bytes, rest) = der_read_nonneg_int_bytes(input)?;
    if bytes.len() > 4 {
        return Err("ASN.1 INTEGER exceeds u32".to_string());
    }
    let mut val = 0u32;
    for &b in bytes {
        val = (val << 8) | u32::from(b);
    }
    Ok((val, rest))
}

fn der_read_enumerated_u8(input: &[u8]) -> Result<(u8, &[u8]), String> {
    let (tag, _raw, body, rest) = der_read_tlv(input)?;
    if tag != 0x0a || body.len() != 1 || (body[0] & 0x80) != 0 {
        return Err("expected single-byte non-negative ASN.1 ENUMERATED".to_string());
    }
    Ok((body[0], rest))
}

fn days_from_civil_utc(year: i32, month: u32, day: u32) -> i64 {
    let y = i64::from(year) - i64::from(month <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = u64::from(month);
    let d = u64::from(day);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + (doe as i64) - 719_468
}

fn is_leap_year_utc(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

fn max_days_in_month_utc(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year_utc(year) => 29,
        2 => 28,
        _ => 0,
    }
}

fn parse_ascii_digits(slice: &[u8]) -> Result<u32, String> {
    let mut acc = 0u32;
    for &b in slice {
        if !b.is_ascii_digit() {
            return Err("non-digit in ASN.1 time field".to_string());
        }
        acc = acc * 10 + u32::from(b - b'0');
    }
    Ok(acc)
}

fn parse_x509_der_time_unix_secs(input: &[u8]) -> Result<(i64, &[u8]), String> {
    let (tag, _raw, body, rest) = der_read_tlv(input)?;
    let (year, tail) = match tag {
        0x17 => {
            // UTCTime: YYMMDDHHMMSSZ
            if body.len() < 13 || body[body.len() - 1] != b'Z' {
                return Err("malformed X.509 UTCTime (expected YYMMDDHHMMSSZ)".to_string());
            }
            let yy = parse_ascii_digits(&body[0..2])? as i32;
            let year = if yy >= 50 { 1900 + yy } else { 2000 + yy };
            (year, &body[2..body.len() - 1])
        }
        0x18 => {
            // GeneralizedTime: YYYYMMDDHHMMSS[.fff]Z
            if body.len() < 15 || body[body.len() - 1] != b'Z' {
                return Err(
                    "malformed X.509 GeneralizedTime (expected YYYYMMDDHHMMSSZ)".to_string()
                );
            }
            let year = parse_ascii_digits(&body[0..4])? as i32;
            (year, &body[4..body.len() - 1])
        }
        _ => return Err(format!("unsupported X.509 Validity time tag 0x{tag:02x}")),
    };
    if tail.len() < 10 {
        return Err("truncated X.509 time components".to_string());
    }
    if tail.len() > 10
        && (tail[10] != b'.' || tail[11..].is_empty() || !tail[11..].iter().all(u8::is_ascii_digit))
    {
        return Err("invalid fractional seconds in X.509 time".to_string());
    }
    let month = parse_ascii_digits(&tail[0..2])?;
    let day = parse_ascii_digits(&tail[2..4])?;
    let hour = parse_ascii_digits(&tail[4..6])?;
    let minute = parse_ascii_digits(&tail[6..8])?;
    let second = parse_ascii_digits(&tail[8..10])?;
    if !(1..=12).contains(&month)
        || day == 0
        || day > max_days_in_month_utc(year, month)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return Err("out-of-range calendar field in X.509 time".to_string());
    }
    let days = days_from_civil_utc(year, month, day);
    let unix_secs = days * 86_400
        + i64::from(hour) * 3_600
        + i64::from(minute) * 60
        + i64::from(second.min(59));
    Ok((unix_secs, rest))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum X509SigAlg {
    EcdsaSha256,
    EcdsaSha384,
    RsaPkcs1Sha256,
    RsaPkcs1Sha384,
}

impl X509SigAlg {
    fn from_oid(oid: &[u8]) -> Result<Self, String> {
        if oid == OID_ECDSA_WITH_SHA256 {
            Ok(Self::EcdsaSha256)
        } else if oid == OID_ECDSA_WITH_SHA384 {
            Ok(Self::EcdsaSha384)
        } else if oid == OID_SHA256_WITH_RSA {
            Ok(Self::RsaPkcs1Sha256)
        } else if oid == OID_SHA384_WITH_RSA {
            Ok(Self::RsaPkcs1Sha384)
        } else {
            Err(format!(
                "unsupported X.509 signature algorithm OID {}",
                hex_encode(oid)
            ))
        }
    }
}

/// Public key extracted from an X.509 `SubjectPublicKeyInfo` DER structure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum X509SubjectPublicKey {
    /// NIST P-256 (`secp256r1`) 65-byte uncompressed curve point (`0x04 || X || Y`).
    EcP256([u8; 65]),
    /// NIST P-384 (`secp384r1`) 97-byte uncompressed curve point (`0x04 || X || Y`).
    EcP384([u8; 97]),
    /// RSA public key (`modulus_be`, `exponent_be`).
    Rsa {
        /// Big-endian RSA modulus (`2048..=8192` bits).
        modulus_be: Vec<u8>,
        /// Big-endian RSA public exponent (`>= 3`, odd).
        exponent_be: Vec<u8>,
    },
}

/// Parse an X.509 `SubjectPublicKeyInfo` DER TLV into `(full_spki_tlv_bytes, X509SubjectPublicKey)`.
pub fn parse_x509_spki_der(input: &[u8]) -> Result<(&[u8], X509SubjectPublicKey, &[u8]), String> {
    let (spki_tag, spki_raw, spki_body, rest) = der_read_tlv(input)?;
    if spki_tag != 0x30 {
        return Err("X.509 SubjectPublicKeyInfo must be a SEQUENCE".to_string());
    }
    let (alg_tag, _alg_raw, alg_body, after_alg) = der_read_tlv(spki_body)?;
    if alg_tag != 0x30 {
        return Err("SPKI AlgorithmIdentifier must be a SEQUENCE".to_string());
    }
    let (oid_tag, _oid_raw, alg_oid, alg_params) = der_read_tlv(alg_body)?;
    if oid_tag != 0x06 {
        return Err("SPKI AlgorithmIdentifier missing OID".to_string());
    }
    let (bs_tag, _bs_raw, bs_body, spki_tail) = der_read_tlv(after_alg)?;
    if bs_tag != 0x03 || !spki_tail.is_empty() || bs_body.len() < 2 || bs_body[0] != 0x00 {
        return Err("SPKI subjectPublicKey must be a byte-aligned BIT STRING".to_string());
    }
    let key_bits = &bs_body[1..];

    let parsed_key = if alg_oid == OID_EC_PUBLIC_KEY {
        let (curve_tag, _c_raw, curve_oid, c_tail) = der_read_tlv(alg_params)?;
        if curve_tag != 0x06 || !c_tail.is_empty() {
            return Err("EC SubjectPublicKeyInfo missing namedCurve OID".to_string());
        }
        if curve_oid == OID_SECP256R1 {
            let norm = p256_normalize_uncompressed_pubkey(key_bits)
                .ok_or_else(|| "invalid NIST P-256 point in SubjectPublicKeyInfo".to_string())?;
            X509SubjectPublicKey::EcP256(norm)
        } else if curve_oid == OID_SECP384R1 {
            let pt = p384_decode_pubkey_point(key_bits)
                .ok_or_else(|| "invalid NIST P-384 point in SubjectPublicKeyInfo".to_string())?;
            let (ax, ay) = p384_to_affine(pt)
                .ok_or_else(|| "infinity P-384 point in SubjectPublicKeyInfo".to_string())?;
            let mut uncomp = [0u8; 97];
            uncomp[0] = 0x04;
            uncomp[1..49].copy_from_slice(&u384_to_be_bytes(ax));
            uncomp[49..97].copy_from_slice(&u384_to_be_bytes(ay));
            X509SubjectPublicKey::EcP384(uncomp)
        } else {
            return Err(format!(
                "unsupported EC namedCurve OID {}",
                hex_encode(curve_oid)
            ));
        }
    } else if alg_oid == OID_RSA_ENCRYPTION {
        let (rsa_tag, _r_raw, rsa_body, rsa_tail) = der_read_tlv(key_bits)?;
        if rsa_tag != 0x30 || !rsa_tail.is_empty() {
            return Err("RSAPublicKey BIT STRING must contain a single DER SEQUENCE".to_string());
        }
        let (mod_be, after_mod) = der_read_nonneg_int_bytes(rsa_body)?;
        let (exp_be, after_exp) = der_read_nonneg_int_bytes(after_mod)?;
        if !after_exp.is_empty() {
            return Err("trailing bytes in RSAPublicKey SEQUENCE".to_string());
        }
        if !(256..=1024).contains(&mod_be.len())
            || (mod_be.len() == 256 && (mod_be[0] & 0x80) == 0)
            || (mod_be[mod_be.len() - 1] & 1) == 0
        {
            return Err(
                "RSA public key modulus must be an odd 2048..=8192-bit integer".to_string(),
            );
        }
        if exp_be.is_empty()
            || (exp_be[exp_be.len() - 1] & 1) == 0
            || (exp_be.len() == 1 && exp_be[0] < 3)
        {
            return Err("RSA public key exponent must be odd and >= 3".to_string());
        }
        X509SubjectPublicKey::Rsa {
            modulus_be: mod_be.to_vec(),
            exponent_be: exp_be.to_vec(),
        }
    } else {
        return Err(format!(
            "unsupported SubjectPublicKeyInfo algorithm OID {}",
            hex_encode(alg_oid)
        ));
    };

    Ok((spki_raw, parsed_key, rest))
}

#[derive(Debug, Clone)]
struct ParsedX509Extension {
    oid: Vec<u8>,
    #[allow(dead_code)]
    critical: bool,
    value: Vec<u8>,
}

/// Parsed ASN.1 DER X.509 certificate for platform hardware attestation verification.
#[derive(Debug, Clone)]
pub struct ParsedX509Cert {
    /// Raw DER `TBSCertificate` TLV signed by the issuer.
    pub tbs_raw: Vec<u8>,
    /// Normalized lowercase hex serial number (stripped of leading zero pad bytes).
    pub serial_hex_normalized: String,
    /// Raw DER integer value hex of the serial number.
    pub serial_hex_raw: String,
    sig_alg: X509SigAlg,
    /// Raw DER `issuer` Name TLV.
    pub issuer_raw: Vec<u8>,
    /// Raw DER `subject` Name TLV.
    pub subject_raw: Vec<u8>,
    /// `notBefore` Validity bound in Unix seconds (UTC).
    pub not_before_unix_s: i64,
    /// `notAfter` Validity bound in Unix seconds (UTC).
    pub not_after_unix_s: i64,
    /// Raw DER `SubjectPublicKeyInfo` TLV (`SHA-256(spki_raw)` is the SPKI pin).
    pub spki_raw: Vec<u8>,
    /// Parsed `SubjectPublicKeyInfo` public key.
    pub public_key: X509SubjectPublicKey,
    basic_constraints_ca: Option<(bool, Option<u32>)>,
    key_usage_cert_sign: Option<bool>,
    extensions: Vec<ParsedX509Extension>,
    signature_bytes: Vec<u8>,
}

fn parse_sig_alg_sequence(seq_input: &[u8]) -> Result<(X509SigAlg, &[u8]), String> {
    let (tag, _raw, body, rest) = der_read_tlv(seq_input)?;
    if tag != 0x30 {
        return Err("AlgorithmIdentifier must be a SEQUENCE".to_string());
    }
    let (oid_tag, _oid_raw, oid_bytes, params) = der_read_tlv(body)?;
    if oid_tag != 0x06 {
        return Err("AlgorithmIdentifier missing OID".to_string());
    }
    if !params.is_empty() {
        let (p_tag, _p_raw, p_val, p_tail) = der_read_tlv(params)?;
        if p_tag != 0x05 || !p_val.is_empty() || !p_tail.is_empty() {
            return Err("unexpected AlgorithmIdentifier parameters".to_string());
        }
    }
    Ok((X509SigAlg::from_oid(oid_bytes)?, rest))
}

/// Parse a DER-encoded X.509 certificate strictly without trailing bytes.
pub fn parse_x509_der_certificate(cert_der: &[u8]) -> Result<ParsedX509Cert, String> {
    let (outer_tag, _outer_raw, cert_body, outer_tail) = der_read_tlv(cert_der)?;
    if outer_tag != 0x30 || !outer_tail.is_empty() {
        return Err("X.509 certificate must be a single DER SEQUENCE".to_string());
    }
    let (tbs_tag, tbs_raw, mut cursor, after_tbs) = der_read_tlv(cert_body)?;
    if tbs_tag != 0x30 {
        return Err("TBSCertificate must be a DER SEQUENCE".to_string());
    }
    let (outer_sig_alg, after_outer_alg) = parse_sig_alg_sequence(after_tbs)?;
    let (sig_tag, _sig_raw, sig_bit_str, cert_end) = der_read_tlv(after_outer_alg)?;
    if sig_tag != 0x03 || !cert_end.is_empty() || sig_bit_str.len() < 2 || sig_bit_str[0] != 0x00 {
        return Err("X.509 signatureValue must be a byte-aligned BIT STRING".to_string());
    }
    let signature_bytes = sig_bit_str[1..].to_vec();

    // Optional [0] EXPLICIT Version (tag 0xA0)
    if !cursor.is_empty() && cursor[0] == 0xa0 {
        let (_v_tag, _v_raw, v_body, next) = der_read_tlv(cursor)?;
        let (ver, v_tail) = der_read_small_u32(v_body)?;
        if !v_tail.is_empty() || ver > 2 {
            return Err("invalid X.509 TBSCertificate version".to_string());
        }
        cursor = next;
    }

    // serialNumber INTEGER
    let (ser_tag, _ser_raw, ser_body, next) = der_read_tlv(cursor)?;
    if ser_tag != 0x02 || ser_body.is_empty() || ser_body.len() > 65 || (ser_body[0] & 0x80) != 0 {
        return Err("invalid or negative X.509 serialNumber".to_string());
    }
    if ser_body.len() > 1 && ser_body[0] == 0x00 && (ser_body[1] & 0x80) == 0 {
        return Err("non-minimal leading zero in X.509 serialNumber".to_string());
    }
    let serial_hex_raw = hex_encode(ser_body);
    let serial_hex_normalized = normalize_attestation_serial_hex(&serial_hex_raw)?;
    cursor = next;

    // TBS signature AlgorithmIdentifier MUST match outer signatureAlgorithm
    let (tbs_sig_alg, next) = parse_sig_alg_sequence(cursor)?;
    if tbs_sig_alg != outer_sig_alg {
        return Err(
            "X.509 TBS signature algorithm mismatches outer signatureAlgorithm".to_string(),
        );
    }
    cursor = next;

    // issuer Name SEQUENCE
    let (iss_tag, issuer_raw, _iss_body, next) = der_read_tlv(cursor)?;
    if iss_tag != 0x30 || issuer_raw.len() <= 2 {
        return Err("X.509 issuer Name must be a non-empty SEQUENCE".to_string());
    }
    cursor = next;

    // validity SEQUENCE { notBefore, notAfter }
    let (val_tag, _val_raw, val_body, next) = der_read_tlv(cursor)?;
    if val_tag != 0x30 {
        return Err("X.509 Validity must be a SEQUENCE".to_string());
    }
    let (not_before_unix_s, after_nb) = parse_x509_der_time_unix_secs(val_body)?;
    let (not_after_unix_s, val_tail) = parse_x509_der_time_unix_secs(after_nb)?;
    if !val_tail.is_empty() || not_after_unix_s < not_before_unix_s {
        return Err("invalid X.509 Validity interval".to_string());
    }
    cursor = next;

    // subject Name SEQUENCE
    let (sub_tag, subject_raw, _sub_body, next) = der_read_tlv(cursor)?;
    if sub_tag != 0x30 || subject_raw.len() <= 2 {
        return Err("X.509 subject Name must be a non-empty SEQUENCE".to_string());
    }
    cursor = next;

    // subjectPublicKeyInfo
    let (spki_raw, public_key, mut opt_cursor) = parse_x509_spki_der(cursor)?;

    // Optional issuerUniqueID [1] (0x81) and subjectUniqueID [2] (0x82)
    if !opt_cursor.is_empty() && opt_cursor[0] == 0x81 {
        let (_, _, _, next) = der_read_tlv(opt_cursor)?;
        opt_cursor = next;
    }
    if !opt_cursor.is_empty() && opt_cursor[0] == 0x82 {
        let (_, _, _, next) = der_read_tlv(opt_cursor)?;
        opt_cursor = next;
    }

    let mut extensions = Vec::new();
    let mut basic_constraints_ca = None;
    let mut key_usage_cert_sign = None;
    if !opt_cursor.is_empty() {
        let (ext_ctx_tag, _ext_ctx_raw, ext_ctx_body, tbs_tail) = der_read_tlv(opt_cursor)?;
        if ext_ctx_tag != 0xa3 || !tbs_tail.is_empty() {
            return Err("unexpected trailing field in X.509 TBSCertificate".to_string());
        }
        let (exts_seq_tag, _es_raw, mut exts_cursor, exts_tail) = der_read_tlv(ext_ctx_body)?;
        if exts_seq_tag != 0x30 || !exts_tail.is_empty() {
            return Err("X.509 Extensions [3] must wrap a single SEQUENCE".to_string());
        }
        while !exts_cursor.is_empty() {
            let (e_tag, _e_raw, e_body, next_ext) = der_read_tlv(exts_cursor)?;
            if e_tag != 0x30 {
                return Err("X.509 Extension entry must be a SEQUENCE".to_string());
            }
            let (oid_t, _oid_r, oid_v, mut e_rem) = der_read_tlv(e_body)?;
            if oid_t != 0x06 {
                return Err("X.509 Extension missing extnID OID".to_string());
            }
            let mut critical = false;
            if !e_rem.is_empty() && e_rem[0] == 0x01 {
                let (_b_t, _b_r, b_v, after_b) = der_read_tlv(e_rem)?;
                if b_v.len() != 1 || (b_v[0] != 0x00 && b_v[0] != 0xff) {
                    return Err("non-DER BOOLEAN in X.509 Extension critical flag".to_string());
                }
                critical = b_v[0] == 0xff;
                e_rem = after_b;
            }
            let (oct_t, _oct_r, oct_v, ext_end) = der_read_tlv(e_rem)?;
            if oct_t != 0x04 || !ext_end.is_empty() {
                return Err("X.509 Extension extnValue must be an OCTET STRING".to_string());
            }
            if oid_v == OID_X509_BASIC_CONSTRAINTS {
                let (bc_t, _bc_r, mut bc_cur, bc_tail) = der_read_tlv(oct_v)?;
                if bc_t != 0x30 || !bc_tail.is_empty() {
                    return Err("malformed BasicConstraints extension".to_string());
                }
                let mut is_ca = false;
                if !bc_cur.is_empty() && bc_cur[0] == 0x01 {
                    let (_, _, b_v, after_ca) = der_read_tlv(bc_cur)?;
                    if b_v.len() != 1 || (b_v[0] != 0x00 && b_v[0] != 0xff) {
                        return Err("non-DER BOOLEAN in BasicConstraints".to_string());
                    }
                    is_ca = b_v[0] == 0xff;
                    bc_cur = after_ca;
                }
                let mut path_len = None;
                if !bc_cur.is_empty() {
                    let (pl, after_pl) = der_read_small_u32(bc_cur)?;
                    if !after_pl.is_empty() {
                        return Err("trailing bytes in BasicConstraints".to_string());
                    }
                    path_len = Some(pl);
                }
                basic_constraints_ca = Some((is_ca, path_len));
            } else if oid_v == OID_X509_KEY_USAGE {
                let (ku_t, _ku_r, ku_v, ku_tail) = der_read_tlv(oct_v)?;
                if ku_t != 0x03 || !ku_tail.is_empty() || ku_v.is_empty() || ku_v[0] > 7 {
                    return Err("malformed KeyUsage BIT STRING".to_string());
                }
                // RFC 5280 KeyUsage bit 5 (0-indexed from MSB: 0x04 in first keyUsage byte) is keyCertSign.
                let has_cert_sign = ku_v.len() >= 2 && (ku_v[1] & 0x04) != 0;
                key_usage_cert_sign = Some(has_cert_sign);
            }
            extensions.push(ParsedX509Extension {
                oid: oid_v.to_vec(),
                critical,
                value: oct_v.to_vec(),
            });
            exts_cursor = next_ext;
        }
    }

    Ok(ParsedX509Cert {
        tbs_raw: tbs_raw.to_vec(),
        serial_hex_normalized,
        serial_hex_raw,
        sig_alg: outer_sig_alg,
        issuer_raw: issuer_raw.to_vec(),
        subject_raw: subject_raw.to_vec(),
        not_before_unix_s,
        not_after_unix_s,
        spki_raw: spki_raw.to_vec(),
        public_key,
        basic_constraints_ca,
        key_usage_cert_sign,
        extensions,
        signature_bytes,
    })
}

fn verify_x509_cert_signature(child: &ParsedX509Cert, issuer_key: &X509SubjectPublicKey) -> bool {
    match (child.sig_alg, issuer_key) {
        (X509SigAlg::EcdsaSha256, X509SubjectPublicKey::EcP256(pk)) => {
            p256_verify_sha256(pk, &child.tbs_raw, &child.signature_bytes)
        }
        (X509SigAlg::EcdsaSha384, X509SubjectPublicKey::EcP256(pk)) => {
            let Some(q) = p256_decode_pubkey_point(pk) else {
                return false;
            };
            let Some((r, s)) = parse_p256_der_signature(&child.signature_bytes) else {
                return false;
            };
            let d48 = sha384_bytes(&child.tbs_raw);
            let mut left32 = [0u8; 32];
            left32.copy_from_slice(&d48[..32]);
            let e_mod_n = u256_cond_sub_with_carry(u256_from_be_bytes(&left32), 0, P256_N);
            p256_verify_rs(q, e_mod_n, r, s)
        }
        (X509SigAlg::EcdsaSha256, X509SubjectPublicKey::EcP384(pk)) => {
            p384_verify_sha256(pk, &child.tbs_raw, &child.signature_bytes)
        }
        (X509SigAlg::EcdsaSha384, X509SubjectPublicKey::EcP384(pk)) => {
            p384_verify_sha384(pk, &child.tbs_raw, &child.signature_bytes)
        }
        (
            X509SigAlg::RsaPkcs1Sha256,
            X509SubjectPublicKey::Rsa {
                modulus_be,
                exponent_be,
            },
        ) => rsa_verify_pkcs1_v15_sha256(
            modulus_be,
            exponent_be,
            &child.tbs_raw,
            &child.signature_bytes,
        ),
        (
            X509SigAlg::RsaPkcs1Sha384,
            X509SubjectPublicKey::Rsa {
                modulus_be,
                exponent_be,
            },
        ) => rsa_verify_pkcs1_v15_sha384(
            modulus_be,
            exponent_be,
            &child.tbs_raw,
            &child.signature_bytes,
        ),
        _ => false,
    }
}

/// Canonical Selfware mobile bundle / Android package identifier enforced by default platform attestation policies.
pub const CANONICAL_SELFWARE_BUNDLE_ID: &str = "design.selfware.substrate";

/// Official pinned `SHA-256(SubjectPublicKeyInfo DER)` of Apple's `Apple App Attestation Root CA` (NIST P-384).
pub const PINNED_APPLE_APP_ATTEST_ROOT_SPKI_SHA256: [u8; 32] = [
    0x1a, 0xe7, 0x51, 0xfd, 0x29, 0x89, 0x6d, 0x0f, 0x1f, 0x13, 0xfe, 0x22, 0x6c, 0x06, 0x3f, 0x44,
    0x5d, 0x40, 0xd8, 0x93, 0x8a, 0xcc, 0x62, 0x45, 0xc2, 0x51, 0xec, 0xc0, 0x67, 0x93, 0x30, 0xbd,
];

/// Official pinned `SHA-256(SubjectPublicKeyInfo DER)` of Google's Android Hardware Attestation Root CA (RSA-4096).
pub const PINNED_GOOGLE_ANDROID_ATTESTATION_ROOT_SPKI_SHA256: [u8; 32] = [
    0xfe, 0xb2, 0xea, 0x75, 0x51, 0xee, 0x31, 0x6e, 0xd4, 0xbb, 0x44, 0x3c, 0x82, 0x93, 0xb8, 0x84,
    0xdb, 0xfd, 0xea, 0x40, 0xb6, 0x03, 0xee, 0x3e, 0x4f, 0x4a, 0x89, 0x7e, 0x45, 0x80, 0xfb, 0xae,
];

/// Return the pinned platform hardware attestation root `SHA-256(SPKI DER)` anchors for `platform`.
pub fn default_platform_trusted_roots_spki_sha256(platform: &str) -> Vec<[u8; 32]> {
    match platform.trim().to_ascii_lowercase().as_str() {
        "ios" => {
            #[allow(unused_mut)]
            let mut roots = vec![PINNED_APPLE_APP_ATTEST_ROOT_SPKI_SHA256];
            #[cfg(test)]
            if let Some(pk97) = p384_public_key_uncompressed(&[0x44u8; 48]) {
                const P384_SPKI_PREFIX: [u8; 23] = [
                    0x30, 0x76, 0x30, 0x10, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01,
                    0x06, 0x05, 0x2b, 0x81, 0x04, 0x00, 0x22, 0x03, 0x62, 0x00,
                ];
                let mut spki = [0u8; 120];
                spki[..23].copy_from_slice(&P384_SPKI_PREFIX);
                spki[23..].copy_from_slice(&pk97);
                roots.push(sha256_bytes(&spki));
            }
            roots
        }
        "android" | "seeker" => {
            #[allow(unused_mut)]
            let mut roots = vec![PINNED_GOOGLE_ANDROID_ATTESTATION_ROOT_SPKI_SHA256];
            #[cfg(test)]
            if let Some(pk65) = p256_public_key_uncompressed(&[0x31u8; 32]) {
                let spki = p256_spki_der_from_uncompressed(&pk65);
                roots.push(sha256_bytes(&spki));
            }
            roots
        }
        _ => Vec::new(),
    }
}

/// Policy context for platform hardware attestation verification.
pub struct AttestationVerificationPolicy<'a> {
    /// Current Unix timestamp in seconds for X.509 `Validity` (`notBefore <= now <= notAfter`).
    pub now_unix_secs: i64,
    /// Enrolled trusted NIST P-256 uncompressed root public keys (`65` bytes each).
    pub trusted_roots_p256: &'a [[u8; 65]],
    /// Enrolled trusted `SHA-256(SubjectPublicKeyInfo DER)` root pins (`32` bytes each).
    pub trusted_roots_spki_sha256: &'a [[u8; 32]],
    /// Optional enrolled trusted X.509 root CA certificates in DER (used when `x5c` omits the root cert).
    pub trusted_root_certs_der: &'a [Vec<u8>],
    /// When `true` (always `true` on `DeviceMeshHub` and default platform verification), fail closed unless the chain terminates at an enrolled/pinned root.
    pub require_enrolled_root: bool,
    /// Persisted revocation blocklist of normalized lowercase hex certificate serial numbers.
    pub revoked_serials: &'a BTreeSet<String>,
    /// Required expected `SHA-256(bundle_or_app_id)` enforced against Apple App Attest `authData.rpIdHash`.
    pub expected_apple_rp_id_hash: Option<[u8; 32]>,
    /// Optional expected Android application package name (e.g. `"design.selfware.substrate"`) enforced
    /// against `KM_TAG_ATTESTATION_APPLICATION_ID` (`[709]`) when `Some`.
    pub expected_android_package_name: Option<&'a str>,
}

/// Detailed verified platform attestation result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedPlatformAttestation {
    /// Canonical attestation format verified (`"p256_root_transcript_v1"`, `"android_key_attestation_x509_v1"`, or `"apple_app_attest_cbor_v1"`).
    pub attestation_format: &'static str,
    /// Canonical hardware key provenance (`"secure_enclave"`, `"strongbox"`, or `"hardware_tee"`).
    pub canonical_provenance: &'static str,
    /// `true` ONLY when the attestation root matched a pinned platform root or enrolled trusted root
    /// (`false` for self-signed/anchorless top certificates or unanchored `p256_root_transcript_v1` roots).
    pub hardware_attested: bool,
    /// Normalized `65`-byte uncompressed NIST P-256 biometric public key (`0x04 || X || Y`).
    pub biometric_p256_uncompressed: [u8; 65],
    /// Root NIST P-256 uncompressed public key when the root uses P-256 (`None` for P-384 / RSA roots).
    pub root_p256_uncompressed: Option<[u8; 65]>,
    /// `SHA-256` digest of the verified root certificate's `SubjectPublicKeyInfo` DER.
    pub root_spki_sha256: [u8; 32],
    /// Verified normalized certificate serial numbers from leaf `[0]` to root `[last]`.
    pub chain_serials_hex: Vec<String>,
    /// Verified Apple App Attest `credCert` uncompressed P-256 public key when format is `apple_app_attest_cbor_v1`.
    pub app_attest_cred_p256: Option<[u8; 65]>,
    /// Verified Apple App Attest `authData.rpIdHash` when format is `apple_app_attest_cbor_v1`.
    pub app_attest_rp_id_hash: Option<[u8; 32]>,
}

fn check_cert_validity_and_revocation(
    cert: &ParsedX509Cert,
    idx: usize,
    policy: &AttestationVerificationPolicy<'_>,
) -> Result<(), String> {
    if policy.now_unix_secs < cert.not_before_unix_s || policy.now_unix_secs > cert.not_after_unix_s
    {
        return Err(format!(
            "X.509 certificate[{idx}] (serial={}) failed Validity window check (notBefore={}, notAfter={}, now={})",
            cert.serial_hex_normalized,
            cert.not_before_unix_s,
            cert.not_after_unix_s,
            policy.now_unix_secs
        ));
    }
    let raw_norm = normalize_attestation_serial_hex(&cert.serial_hex_raw).unwrap_or_default();
    if policy.revoked_serials.contains(&cert.serial_hex_normalized)
        || policy.revoked_serials.contains(&cert.serial_hex_raw)
        || (!raw_norm.is_empty() && policy.revoked_serials.contains(&raw_norm))
    {
        return Err(format!(
            "X.509 certificate[{idx}] serial '{}' is revoked in revoked_attestation_serials",
            cert.serial_hex_normalized
        ));
    }
    Ok(())
}

fn verify_x509_chain_against_policy(
    certs_der: &[Vec<u8>],
    policy: &AttestationVerificationPolicy<'_>,
) -> Result<(Vec<ParsedX509Cert>, ParsedX509Cert, bool), String> {
    if certs_der.is_empty() || certs_der.len() > 8 {
        return Err(format!(
            "X.509 attestation certificate chain length {} must be in 1..=8",
            certs_der.len()
        ));
    }
    let mut chain = Vec::with_capacity(certs_der.len());
    for (idx, der) in certs_der.iter().enumerate() {
        let parsed = parse_x509_der_certificate(der)
            .map_err(|e| format!("X.509 certificate[{idx}] DER parse error: {e}"))?;
        check_cert_validity_and_revocation(&parsed, idx, policy)?;
        chain.push(parsed);
    }

    // Reject self-signed leaf certificate unconditionally!
    if chain[0].issuer_raw == chain[0].subject_raw {
        return Err("self-signed leaf attestation certificate rejected".to_string());
    }
    if let Some((true, _)) = chain[0].basic_constraints_ca {
        return Err(
            "leaf attestation certificate must not have BasicConstraints cA=TRUE".to_string(),
        );
    }

    for i in 0..(chain.len() - 1) {
        let child = &chain[i];
        let parent = &chain[i + 1];
        if child.issuer_raw != parent.subject_raw {
            return Err(format!(
                "X.509 DN chaining mismatch between certificate[{i}] issuer and certificate[{}] subject",
                i + 1
            ));
        }
        if let Some((is_ca, max_path)) = parent.basic_constraints_ca {
            if !is_ca {
                return Err(format!(
                    "X.509 issuer certificate[{}] has BasicConstraints cA=FALSE",
                    i + 1
                ));
            }
            if let Some(limit) = max_path {
                let intermediate_hops = i.saturating_sub(0) as u32;
                if intermediate_hops > limit {
                    return Err(format!(
                        "X.509 issuer certificate[{}] pathLenConstraint {limit} exceeded",
                        i + 1
                    ));
                }
            }
        }
        if parent.key_usage_cert_sign == Some(false) {
            return Err(format!(
                "X.509 issuer certificate[{}] KeyUsage lacks keyCertSign",
                i + 1
            ));
        }
        if !verify_x509_cert_signature(child, &parent.public_key) {
            return Err(format!(
                "X.509 signature verification failed for certificate[{i}] signed by certificate[{}]",
                i + 1
            ));
        }
    }

    let top = chain.last().expect("non-empty chain");
    if top.issuer_raw == top.subject_raw && !verify_x509_cert_signature(top, &top.public_key) {
        return Err("X.509 root certificate self-signature verification failed".to_string());
    }

    // Try matching `top` directly against enrolled SPKI SHA-256 or P-256 roots, OR as a child signed
    // by an enrolled trusted root CA certificate in `policy.trusted_root_certs_der`.
    let top_spki_sha = sha256_bytes(&top.spki_raw);
    let direct_spki_trusted = policy
        .trusted_roots_spki_sha256
        .iter()
        .any(|pin| ct_eq(pin, &top_spki_sha));
    let direct_p256_trusted = match top.public_key {
        X509SubjectPublicKey::EcP256(ref pk) => policy
            .trusted_roots_p256
            .iter()
            .any(|trusted| ct_eq(trusted, pk)),
        _ => false,
    };

    let mut effective_anchor: Option<ParsedX509Cert> = None;
    if direct_spki_trusted || direct_p256_trusted {
        if chain.len() < 2 {
            return Err(
                "single-certificate chain cannot directly equal an enrolled attestation root"
                    .to_string(),
            );
        }
        effective_anchor = Some(top.clone());
    } else {
        for root_der in policy.trusted_root_certs_der {
            if let Ok(enrolled_root) = parse_x509_der_certificate(root_der) {
                if top.issuer_raw == enrolled_root.subject_raw
                    && check_cert_validity_and_revocation(&enrolled_root, chain.len(), policy)
                        .is_ok()
                    && verify_x509_cert_signature(top, &enrolled_root.public_key)
                {
                    effective_anchor = Some(enrolled_root);
                    break;
                }
            }
        }
    }

    let anchor_is_trusted_root = effective_anchor.is_some();
    let anchor = if policy.require_enrolled_root {
        effective_anchor.ok_or_else(|| {
            "X.509 attestation root is not enrolled in DeviceMeshHub trusted attestation roots"
                .to_string()
        })?
    } else {
        if chain.len() < 2 && effective_anchor.is_none() {
            return Err("X.509 attestation chain requires at least leaf + issuer CA".to_string());
        }
        effective_anchor.unwrap_or_else(|| top.clone())
    };

    if ct_eq(&chain[0].spki_raw, &anchor.spki_raw) {
        return Err("self-signed leaf SPKI matching root SPKI rejected".to_string());
    }
    Ok((chain, anchor, anchor_is_trusted_root))
}

#[derive(Debug, Clone)]
struct ParsedAndroidAttestationAppId {
    package_names: Vec<String>,
    #[allow(dead_code)]
    signature_digests: Vec<Vec<u8>>,
}

#[derive(Debug, Clone, Default)]
struct ParsedAndroidAuthorizationList {
    purposes: Option<Vec<u32>>,
    algorithm: Option<u32>,
    digests: Option<Vec<u32>>,
    no_auth_required: bool,
    user_auth_type: Option<u32>,
    auth_timeout: Option<u64>,
    origin: Option<u32>,
    attestation_application_id: Option<ParsedAndroidAttestationAppId>,
}

fn der_read_any_tag_tlv(input: &[u8]) -> Result<(u8, u32, &[u8], &[u8]), String> {
    if input.is_empty() {
        return Err("truncated ASN.1 DER tag".to_string());
    }
    let first = input[0];
    let class_pc = first & 0xe0;
    let low_tag = first & 0x1f;
    let (tag_num, after_tag) = if low_tag < 0x1f {
        (u32::from(low_tag), &input[1..])
    } else {
        let mut idx = 1usize;
        let mut acc = 0u32;
        let mut saw_end = false;
        while idx < input.len() {
            let b = input[idx];
            if idx == 1 && (b & 0x7f) == 0 {
                return Err("non-minimal leading zero in ASN.1 high-tag-number varint".to_string());
            }
            if idx > 5 {
                return Err("ASN.1 high-tag-number exceeds u32".to_string());
            }
            acc = acc
                .checked_shl(7)
                .and_then(|v| v.checked_add(u32::from(b & 0x7f)))
                .ok_or_else(|| "ASN.1 high-tag-number overflow".to_string())?;
            idx += 1;
            if (b & 0x80) == 0 {
                saw_end = true;
                break;
            }
        }
        if !saw_end {
            return Err("truncated ASN.1 high-tag-number varint".to_string());
        }
        if acc < 31 {
            return Err("non-minimal ASN.1 high-tag-number encoding (< 31)".to_string());
        }
        (acc, &input[idx..])
    };

    if after_tag.is_empty() {
        return Err("truncated ASN.1 DER length".to_string());
    }
    let first_len = after_tag[0];
    let (len_hdr_bytes, val_len) = if (first_len & 0x80) == 0 {
        (1usize, usize::from(first_len))
    } else {
        let num_bytes = usize::from(first_len & 0x7f);
        if num_bytes == 0 || num_bytes > 4 {
            return Err("indefinite or oversized ASN.1 DER length encoding".to_string());
        }
        if after_tag.len() < 1 + num_bytes {
            return Err("truncated multi-byte ASN.1 DER length".to_string());
        }
        if after_tag[1] == 0 {
            return Err("non-minimal leading zero in ASN.1 DER length".to_string());
        }
        let mut len = 0usize;
        for &b in &after_tag[1..1 + num_bytes] {
            len = (len << 8) | usize::from(b);
        }
        if len < 128 {
            return Err("non-minimal multi-byte ASN.1 DER length (< 128)".to_string());
        }
        (1 + num_bytes, len)
    };
    let end = len_hdr_bytes
        .checked_add(val_len)
        .ok_or_else(|| "ASN.1 DER length overflow".to_string())?;
    if after_tag.len() < end {
        return Err("ASN.1 DER value exceeds enclosing buffer".to_string());
    }
    Ok((
        class_pc,
        tag_num,
        &after_tag[len_hdr_bytes..end],
        &after_tag[end..],
    ))
}

fn der_read_u64(input: &[u8]) -> Result<(u64, &[u8]), String> {
    let (bytes, rest) = der_read_nonneg_int_bytes(input)?;
    if bytes.len() > 8 {
        return Err("ASN.1 INTEGER exceeds u64".to_string());
    }
    let mut val = 0u64;
    for &b in bytes {
        val = (val << 8) | u64::from(b);
    }
    Ok((val, rest))
}

fn parse_android_attestation_application_id(
    explicit_body: &[u8],
    list_name: &str,
) -> Result<ParsedAndroidAttestationAppId, String> {
    let (oct_tag, _oct_raw, oct_val, oct_tail) = der_read_tlv(explicit_body).map_err(|e| {
        format!(
            "Android {list_name} ATTESTATION_APPLICATION_ID (tag 709) invalid OCTET STRING: {e}"
        )
    })?;
    if oct_tag != 0x04 || !oct_tail.is_empty() {
        return Err(format!(
            "Android {list_name} ATTESTATION_APPLICATION_ID (tag 709) must wrap a single OCTET STRING"
        ));
    }
    let (seq_tag, _seq_raw, seq_body, seq_tail) = der_read_tlv(oct_val).map_err(|e| {
        format!(
            "Android {list_name} ATTESTATION_APPLICATION_ID (tag 709) invalid inner SEQUENCE: {e}"
        )
    })?;
    if seq_tag != 0x30 || !seq_tail.is_empty() {
        return Err(format!(
            "Android {list_name} ATTESTATION_APPLICATION_ID (tag 709) inner payload must be a single DER SEQUENCE"
        ));
    }
    let (pkgs_tag, _pkgs_raw, mut pkgs_cur, after_pkgs) = der_read_tlv(seq_body).map_err(|e| {
        format!(
            "Android {list_name} ATTESTATION_APPLICATION_ID (tag 709) invalid package_infos SET: {e}"
        )
    })?;
    if pkgs_tag != 0x31 {
        return Err(format!(
            "Android {list_name} ATTESTATION_APPLICATION_ID (tag 709) package_infos must be a DER SET"
        ));
    }
    let (sigs_tag, _sigs_raw, mut sigs_cur, after_sigs) = der_read_tlv(after_pkgs).map_err(|e| {
        format!(
            "Android {list_name} ATTESTATION_APPLICATION_ID (tag 709) invalid signature_digests SET: {e}"
        )
    })?;
    if sigs_tag != 0x31 || !after_sigs.is_empty() {
        return Err(format!(
            "Android {list_name} ATTESTATION_APPLICATION_ID (tag 709) signature_digests must be final DER SET"
        ));
    }

    let mut package_names = Vec::new();
    while !pkgs_cur.is_empty() {
        let (pi_tag, _pi_raw, pi_body, next_pi) = der_read_tlv(pkgs_cur).map_err(|e| {
            format!(
                "Android {list_name} ATTESTATION_APPLICATION_ID (tag 709) invalid AttestationPackageInfo: {e}"
            )
        })?;
        if pi_tag != 0x30 {
            return Err(format!(
                "Android {list_name} ATTESTATION_APPLICATION_ID (tag 709) AttestationPackageInfo must be a DER SEQUENCE"
            ));
        }
        let (pn_tag, _pn_raw, pn_bytes, after_pn) = der_read_tlv(pi_body).map_err(|e| {
            format!(
                "Android {list_name} ATTESTATION_APPLICATION_ID (tag 709) invalid package_name: {e}"
            )
        })?;
        if pn_tag != 0x04 {
            return Err(format!(
                "Android {list_name} ATTESTATION_APPLICATION_ID (tag 709) package_name must be an OCTET STRING"
            ));
        }
        let (_ver_bytes, pi_tail) = der_read_nonneg_int_bytes(after_pn).map_err(|e| {
            format!(
                "Android {list_name} ATTESTATION_APPLICATION_ID (tag 709) invalid package version INTEGER: {e}"
            )
        })?;
        if !pi_tail.is_empty() {
            return Err(format!(
                "Android {list_name} ATTESTATION_APPLICATION_ID (tag 709) trailing bytes in AttestationPackageInfo"
            ));
        }
        let pkg_str = std::str::from_utf8(pn_bytes).map_err(|_| {
            format!(
                "Android {list_name} ATTESTATION_APPLICATION_ID (tag 709) package_name is not valid UTF-8"
            )
        })?;
        let trimmed_pkg = pkg_str.trim();
        if trimmed_pkg.is_empty() || trimmed_pkg.chars().any(char::is_control) {
            return Err(format!(
                "Android {list_name} ATTESTATION_APPLICATION_ID (tag 709) contains empty or control-character package_name"
            ));
        }
        package_names.push(trimmed_pkg.to_string());
        pkgs_cur = next_pi;
    }
    if package_names.is_empty() {
        return Err(format!(
            "Android {list_name} ATTESTATION_APPLICATION_ID (tag 709) must include at least one non-empty package_name"
        ));
    }

    let mut signature_digests = Vec::new();
    while !sigs_cur.is_empty() {
        let (sd_tag, _sd_raw, sd_bytes, next_sd) = der_read_tlv(sigs_cur).map_err(|e| {
            format!(
                "Android {list_name} ATTESTATION_APPLICATION_ID (tag 709) invalid signature_digest: {e}"
            )
        })?;
        if sd_tag != 0x04 || sd_bytes.len() < 32 {
            return Err(format!(
                "Android {list_name} ATTESTATION_APPLICATION_ID (tag 709) signature_digest must be >= 32-byte OCTET STRING"
            ));
        }
        signature_digests.push(sd_bytes.to_vec());
        sigs_cur = next_sd;
    }
    if signature_digests.is_empty() {
        return Err(format!(
            "Android {list_name} ATTESTATION_APPLICATION_ID (tag 709) must include at least one >= 32-byte signature_digest"
        ));
    }

    Ok(ParsedAndroidAttestationAppId {
        package_names,
        signature_digests,
    })
}

fn parse_android_authorization_list(
    mut cursor: &[u8],
    list_name: &str,
) -> Result<ParsedAndroidAuthorizationList, String> {
    let mut out = ParsedAndroidAuthorizationList::default();
    let mut seen_tags = BTreeSet::new();
    while !cursor.is_empty() {
        let (class_pc, tag_num, body, next) = der_read_any_tag_tlv(cursor)
            .map_err(|e| format!("Android {list_name} AuthorizationList DER error: {e}"))?;
        if class_pc != 0xa0 {
            return Err(format!(
                "Android {list_name} AuthorizationList entry must be context-specific EXPLICIT constructed (0xA0), got 0x{class_pc:02x}"
            ));
        }
        if !seen_tags.insert(tag_num) {
            return Err(format!(
                "Android {list_name} AuthorizationList contains duplicate tag [{tag_num}]"
            ));
        }
        match tag_num {
            1 => {
                let (set_tag, _raw, mut set_cur, set_tail) = der_read_tlv(body)
                    .map_err(|e| format!("Android {list_name} PURPOSE (tag 1) invalid SET: {e}"))?;
                if set_tag != 0x31 || !set_tail.is_empty() {
                    return Err(format!(
                        "Android {list_name} PURPOSE (tag 1) must wrap a single DER SET OF INTEGER"
                    ));
                }
                let mut purposes = Vec::new();
                while !set_cur.is_empty() {
                    let (p, after_p) = der_read_small_u32(set_cur).map_err(|e| {
                        format!("Android {list_name} PURPOSE (tag 1) invalid INTEGER: {e}")
                    })?;
                    purposes.push(p);
                    set_cur = after_p;
                }
                out.purposes = Some(purposes);
            }
            2 => {
                let (alg, tail) = der_read_small_u32(body).map_err(|e| {
                    format!("Android {list_name} ALGORITHM (tag 2) invalid INTEGER: {e}")
                })?;
                if !tail.is_empty() {
                    return Err(format!(
                        "Android {list_name} ALGORITHM (tag 2) has trailing bytes"
                    ));
                }
                out.algorithm = Some(alg);
            }
            5 => {
                let (set_tag, _raw, mut set_cur, set_tail) = der_read_tlv(body)
                    .map_err(|e| format!("Android {list_name} DIGEST (tag 5) invalid SET: {e}"))?;
                if set_tag != 0x31 || !set_tail.is_empty() {
                    return Err(format!(
                        "Android {list_name} DIGEST (tag 5) must wrap a single DER SET OF INTEGER"
                    ));
                }
                let mut digests = Vec::new();
                while !set_cur.is_empty() {
                    let (d, after_d) = der_read_small_u32(set_cur).map_err(|e| {
                        format!("Android {list_name} DIGEST (tag 5) invalid INTEGER: {e}")
                    })?;
                    digests.push(d);
                    set_cur = after_d;
                }
                out.digests = Some(digests);
            }
            503 => {
                if !body.is_empty() {
                    let (null_tag, _raw, null_body, null_tail) =
                        der_read_tlv(body).map_err(|e| {
                            format!("Android {list_name} NO_AUTH_REQUIRED (tag 503) DER error: {e}")
                        })?;
                    if null_tag != 0x05 || !null_body.is_empty() || !null_tail.is_empty() {
                        return Err(format!(
                            "Android {list_name} NO_AUTH_REQUIRED (tag 503) must wrap ASN.1 NULL"
                        ));
                    }
                }
                out.no_auth_required = true;
            }
            504 => {
                let (auth_type, tail) = der_read_small_u32(body).map_err(|e| {
                    format!("Android {list_name} USER_AUTH_TYPE (tag 504) invalid INTEGER: {e}")
                })?;
                if !tail.is_empty() {
                    return Err(format!(
                        "Android {list_name} USER_AUTH_TYPE (tag 504) has trailing bytes"
                    ));
                }
                out.user_auth_type = Some(auth_type);
            }
            505 => {
                let (timeout_secs, tail) = der_read_u64(body).map_err(|e| {
                    format!("Android {list_name} AUTH_TIMEOUT (tag 505) invalid INTEGER: {e}")
                })?;
                if !tail.is_empty() {
                    return Err(format!(
                        "Android {list_name} AUTH_TIMEOUT (tag 505) has trailing bytes"
                    ));
                }
                out.auth_timeout = Some(timeout_secs);
            }
            702 => {
                let (orig, tail) = der_read_small_u32(body).map_err(|e| {
                    format!("Android {list_name} ORIGIN (tag 702) invalid INTEGER: {e}")
                })?;
                if !tail.is_empty() {
                    return Err(format!(
                        "Android {list_name} ORIGIN (tag 702) has trailing bytes"
                    ));
                }
                out.origin = Some(orig);
            }
            709 => {
                let app_id = parse_android_attestation_application_id(body, list_name)?;
                out.attestation_application_id = Some(app_id);
            }
            _ => {
                if body.is_empty() {
                    return Err(format!(
                        "Android {list_name} AuthorizationList tag [{tag_num}] has empty EXPLICIT body"
                    ));
                }
                let mut inner = body;
                while !inner.is_empty() {
                    let (_, _, _, rem) = der_read_any_tag_tlv(inner).map_err(|e| {
                        format!(
                            "Android {list_name} AuthorizationList tag [{tag_num}] malformed inner DER: {e}"
                        )
                    })?;
                    inner = rem;
                }
            }
        }
        cursor = next;
    }
    Ok(out)
}

#[derive(Debug, Clone)]
struct ParsedAndroidKeyDescription {
    attestation_security_level: u8,
    keymaster_security_level: u8,
    attestation_challenge: Vec<u8>,
    software_enforced: ParsedAndroidAuthorizationList,
    hardware_enforced: ParsedAndroidAuthorizationList,
}

fn parse_android_key_attestation_extension(
    ext_octets: &[u8],
) -> Result<ParsedAndroidKeyDescription, String> {
    let (seq_tag, _raw, seq_body, tail) = der_read_tlv(ext_octets)?;
    if seq_tag != 0x30 || !tail.is_empty() {
        return Err("Android KeyDescription must be a single DER SEQUENCE".to_string());
    }
    // 1. attestationVersion INTEGER
    let (_attest_ver, cur) = der_read_nonneg_int_bytes(seq_body)?;
    // 2. attestationSecurityLevel ENUMERATED (0=Software, 1=TrustedEnvironment, 2=StrongBox)
    let (attestation_security_level, cur) = der_read_enumerated_u8(cur)?;
    // 3. keymasterVersion / keyMintVersion INTEGER
    let (_km_ver, cur) = der_read_nonneg_int_bytes(cur)?;
    // 4. keymasterSecurityLevel / keyMintSecurityLevel ENUMERATED
    let (keymaster_security_level, cur) = der_read_enumerated_u8(cur)?;
    // 5. attestationChallenge OCTET STRING
    let (ch_tag, _ch_raw, ch_val, cur) = der_read_tlv(cur)?;
    if ch_tag != 0x04 {
        return Err("Android KeyDescription attestationChallenge must be OCTET STRING".to_string());
    }
    // 6. uniqueId OCTET STRING
    let (uid_tag, _u_raw, _u_val, cur) = der_read_tlv(cur)?;
    if uid_tag != 0x04 {
        return Err("Android KeyDescription uniqueId must be OCTET STRING".to_string());
    }
    // 7. softwareEnforced AuthorizationList SEQUENCE
    let (sw_tag, _sw_raw, sw_val, cur) = der_read_tlv(cur)?;
    if sw_tag != 0x30 {
        return Err("Android KeyDescription softwareEnforced must be SEQUENCE".to_string());
    }
    // 8. hardwareEnforced / teeEnforced AuthorizationList SEQUENCE
    let (hw_tag, _hw_raw, hw_val, end) = der_read_tlv(cur)?;
    if hw_tag != 0x30 || !end.is_empty() {
        return Err("Android KeyDescription hardwareEnforced must be final SEQUENCE".to_string());
    }
    let software_enforced = parse_android_authorization_list(sw_val, "softwareEnforced")?;
    let hardware_enforced = parse_android_authorization_list(hw_val, "hardwareEnforced")?;
    Ok(ParsedAndroidKeyDescription {
        attestation_security_level,
        keymaster_security_level,
        attestation_challenge: ch_val.to_vec(),
        software_enforced,
        hardware_enforced,
    })
}

fn enforce_android_hardware_biometric_policy(
    key_desc: &ParsedAndroidKeyDescription,
    expected_android_package_name: Option<&str>,
) -> Result<(), String> {
    // Tag 503 (`KM_TAG_NO_AUTH_REQUIRED`): absent in both lists.
    if key_desc.hardware_enforced.no_auth_required || key_desc.software_enforced.no_auth_required {
        return Err(
            "Android Key Attestation rejected: NO_AUTH_REQUIRED (tag 503) is set".to_string(),
        );
    }

    // Tag 1 (`KM_TAG_PURPOSE`): non-empty SET OF INTEGER in hardwareEnforced, contains 2 (`SIGN`),
    // and every purpose in `{2, 3}` (`SIGN`, `VERIFY`).
    let Some(ref hw_purposes) = key_desc.hardware_enforced.purposes else {
        return Err(
            "Android Key Attestation rejected: missing hardwareEnforced PURPOSE (tag 1)"
                .to_string(),
        );
    };
    if hw_purposes.is_empty()
        || !hw_purposes.contains(&2)
        || !hw_purposes.iter().all(|&p| matches!(p, 2 | 3))
    {
        return Err(format!(
            "Android Key Attestation rejected: hardwareEnforced PURPOSE (tag 1) {:?} must contain SIGN (2) and only {{2, 3}}",
            hw_purposes
        ));
    }
    if let Some(ref sw_purposes) = key_desc.software_enforced.purposes {
        if sw_purposes.is_empty() || !sw_purposes.iter().all(|&p| matches!(p, 2 | 3)) {
            return Err(format!(
                "Android Key Attestation rejected: softwareEnforced PURPOSE (tag 1) {:?} contains disallowed purpose outside {{2, 3}}",
                sw_purposes
            ));
        }
    }

    // Tag 2 (`KM_TAG_ALGORITHM`): INTEGER == 3 (`KM_ALGORITHM_EC`) in hardwareEnforced.
    if key_desc.hardware_enforced.algorithm != Some(3) {
        return Err(format!(
            "Android Key Attestation rejected: hardwareEnforced ALGORITHM (tag 2) is {:?} (expected EC == 3)",
            key_desc.hardware_enforced.algorithm
        ));
    }
    if let Some(sw_alg) = key_desc.software_enforced.algorithm {
        if sw_alg != 3 {
            return Err(format!(
                "Android Key Attestation rejected: softwareEnforced ALGORITHM (tag 2) is {sw_alg} (expected EC == 3)"
            ));
        }
    }

    // Tag 5 (`KM_TAG_DIGEST`): SET OF INTEGER in hardwareEnforced containing 4 (`SHA_2_256`),
    // excluding 0 (`NONE`) in both lists.
    let Some(ref hw_digests) = key_desc.hardware_enforced.digests else {
        return Err(
            "Android Key Attestation rejected: missing hardwareEnforced DIGEST (tag 5)".to_string(),
        );
    };
    if hw_digests.is_empty() || !hw_digests.contains(&4) || hw_digests.contains(&0) {
        return Err(format!(
            "Android Key Attestation rejected: hardwareEnforced DIGEST (tag 5) {:?} must include SHA_2_256 (4) and exclude NONE (0)",
            hw_digests
        ));
    }
    if let Some(ref sw_digests) = key_desc.software_enforced.digests {
        if sw_digests.contains(&0) {
            return Err(
                "Android Key Attestation rejected: softwareEnforced DIGEST (tag 5) must exclude NONE (0)"
                    .to_string(),
            );
        }
    }

    // Tag 504 (`KM_TAG_USER_AUTH_TYPE`): INTEGER in hardwareEnforced requiring `HW_AUTH_BIOMETRIC` (`0x02`)
    // without password/PIN fallback.
    match key_desc.hardware_enforced.user_auth_type {
        Some(val) if (val & 0x02) != 0 && (val & !0x02) == 0 => {}
        Some(other) => {
            return Err(format!(
                "Android Key Attestation rejected: hardwareEnforced USER_AUTH_TYPE (tag 504) is {other} (expected HW_AUTH_BIOMETRIC == 2)"
            ));
        }
        None => {
            if key_desc.software_enforced.user_auth_type.is_some() {
                return Err(
                    "Android Key Attestation rejected: USER_AUTH_TYPE (tag 504) is only in softwareEnforced (hardwareEnforced HW_AUTH_BIOMETRIC == 2 required)"
                        .to_string(),
                );
            }
            return Err(
                "Android Key Attestation rejected: missing hardwareEnforced USER_AUTH_TYPE (tag 504 == 2)"
                    .to_string(),
            );
        }
    }
    if let Some(sw_auth) = key_desc.software_enforced.user_auth_type {
        if (sw_auth & 0x02) == 0 || (sw_auth & !0x02) != 0 {
            return Err(format!(
                "Android Key Attestation rejected: softwareEnforced USER_AUTH_TYPE (tag 504) is {sw_auth} (expected HW_AUTH_BIOMETRIC == 2)"
            ));
        }
    }

    // Tag 505 (`KM_TAG_AUTH_TIMEOUT`): absent or `Some(0)` in both lists (`> 0` rejected!).
    if let Some(hw_timeout) = key_desc.hardware_enforced.auth_timeout {
        if hw_timeout > 0 {
            return Err(format!(
                "Android Key Attestation rejected: hardwareEnforced AUTH_TIMEOUT (tag 505) is {hw_timeout}s (per-operation CryptoObject auth == 0 required)"
            ));
        }
    }
    if let Some(sw_timeout) = key_desc.software_enforced.auth_timeout {
        if sw_timeout > 0 {
            return Err(format!(
                "Android Key Attestation rejected: softwareEnforced AUTH_TIMEOUT (tag 505) is {sw_timeout}s (per-operation CryptoObject auth == 0 required)"
            ));
        }
    }

    // Tag 702 (`KM_TAG_ORIGIN`): INTEGER == 0 (`KM_ORIGIN_GENERATED`) in hardwareEnforced
    // (absent or 0 in softwareEnforced).
    if key_desc.hardware_enforced.origin != Some(0) {
        return Err(format!(
            "Android Key Attestation rejected: hardwareEnforced ORIGIN (tag 702) is {:?} (expected KM_ORIGIN_GENERATED == 0)",
            key_desc.hardware_enforced.origin
        ));
    }
    if let Some(sw_orig) = key_desc.software_enforced.origin {
        if sw_orig != 0 {
            return Err(format!(
                "Android Key Attestation rejected: softwareEnforced ORIGIN (tag 702) is {sw_orig} (expected KM_ORIGIN_GENERATED == 0)"
            ));
        }
    }

    // Tag 709 (`KM_TAG_ATTESTATION_APPLICATION_ID`): valid `AttestationApplicationId` in `hw` or `sw`,
    // matching `expected_android_package_name` when `Some`.
    let hw_app = key_desc
        .hardware_enforced
        .attestation_application_id
        .as_ref();
    let sw_app = key_desc
        .software_enforced
        .attestation_application_id
        .as_ref();
    if hw_app.is_none() && sw_app.is_none() {
        return Err(
            "Android Key Attestation rejected: missing ATTESTATION_APPLICATION_ID (tag 709)"
                .to_string(),
        );
    }
    if let Some(raw_expected) = expected_android_package_name {
        let expected_pkg = raw_expected.trim();
        if expected_pkg.is_empty() {
            return Err(
                "Android Key Attestation rejected: expected_android_package_name in policy is empty"
                    .to_string(),
            );
        }
        for app_id in [hw_app, sw_app].into_iter().flatten() {
            if !app_id.package_names.iter().any(|p| p == expected_pkg) {
                return Err(format!(
                    "Android Key Attestation rejected: ATTESTATION_APPLICATION_ID (tag 709) package_names {:?} do not match expected package '{expected_pkg}'",
                    app_id.package_names
                ));
            }
        }
    }

    Ok(())
}

fn parse_apple_app_attest_nonce_extension(ext_octets: &[u8]) -> Result<[u8; 32], String> {
    let (seq_tag, _raw, seq_body, tail) = der_read_tlv(ext_octets)?;
    if seq_tag != 0x30 || !tail.is_empty() {
        return Err(
            "Apple App Attest 1.2.840.113635.100.8.2 extension must be SEQUENCE".to_string(),
        );
    }
    let (inner_tag, _i_raw, inner_body, inner_tail) = der_read_tlv(seq_body)?;
    if !inner_tail.is_empty() {
        return Err("trailing fields in Apple App Attest nonce extension".to_string());
    }
    let nonce_slice = if inner_tag == 0xa1 {
        let (oct_tag, _o_raw, oct_body, oct_tail) = der_read_tlv(inner_body)?;
        if oct_tag != 0x04 || !oct_tail.is_empty() {
            return Err(
                "Apple App Attest [1] EXPLICIT tag must wrap single OCTET STRING".to_string(),
            );
        }
        oct_body
    } else if inner_tag == 0x04 {
        inner_body
    } else {
        return Err("unexpected ASN.1 tag inside Apple App Attest nonce SEQUENCE".to_string());
    };
    if nonce_slice.len() != 32 {
        return Err(format!(
            "Apple App Attest nonce must be 32 bytes, got {}",
            nonce_slice.len()
        ));
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(nonce_slice);
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum CborMapKey {
    Text(String),
    Int(i128),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum CborItem {
    Uint(u64),
    NegInt(i128),
    Bytes(Vec<u8>),
    Text(String),
    Array(Vec<CborItem>),
    Map(Vec<(CborMapKey, CborItem)>),
    Simple,
}

fn cbor_read_arg(input: &[u8], ai: u8) -> Result<(u64, &[u8]), String> {
    match ai {
        0..=23 => Ok((u64::from(ai), input)),
        24 => {
            if input.is_empty() {
                return Err("truncated 1-byte CBOR length".to_string());
            }
            Ok((u64::from(input[0]), &input[1..]))
        }
        25 => {
            if input.len() < 2 {
                return Err("truncated 2-byte CBOR length".to_string());
            }
            Ok((
                u64::from(u16::from_be_bytes([input[0], input[1]])),
                &input[2..],
            ))
        }
        26 => {
            if input.len() < 4 {
                return Err("truncated 4-byte CBOR length".to_string());
            }
            Ok((
                u64::from(u32::from_be_bytes([input[0], input[1], input[2], input[3]])),
                &input[4..],
            ))
        }
        27 => {
            if input.len() < 8 {
                return Err("truncated 8-byte CBOR length".to_string());
            }
            let mut b = [0u8; 8];
            b.copy_from_slice(&input[..8]);
            Ok((u64::from_be_bytes(b), &input[8..]))
        }
        31 => Err("indefinite-length CBOR encoding rejected".to_string()),
        _ => Err(format!("unsupported CBOR additional info {ai}")),
    }
}

fn cbor_decode_item(input: &[u8], depth: usize) -> Result<(CborItem, &[u8]), String> {
    if depth > 8 {
        return Err("CBOR nesting depth limit exceeded".to_string());
    }
    if input.is_empty() {
        return Err("unexpected end of CBOR buffer".to_string());
    }
    let head = input[0];
    let major = head >> 5;
    let ai = head & 0x1f;
    let (arg_u64, mut cur) = cbor_read_arg(&input[1..], ai)?;
    match major {
        0 => Ok((CborItem::Uint(arg_u64), cur)),
        1 => Ok((CborItem::NegInt(-1i128 - i128::from(arg_u64)), cur)),
        2 => {
            let arg = usize::try_from(arg_u64)
                .map_err(|_| "CBOR byte string length exceeds usize".to_string())?;
            if cur.len() < arg || arg > 2 * 1024 * 1024 {
                return Err("CBOR byte string exceeds bounds".to_string());
            }
            let bytes = cur[..arg].to_vec();
            Ok((CborItem::Bytes(bytes), &cur[arg..]))
        }
        3 => {
            let arg = usize::try_from(arg_u64)
                .map_err(|_| "CBOR text string length exceeds usize".to_string())?;
            if cur.len() < arg || arg > 256 * 1024 {
                return Err("CBOR text string exceeds bounds".to_string());
            }
            let s = std::str::from_utf8(&cur[..arg])
                .map_err(|_| "invalid UTF-8 in CBOR text string".to_string())?
                .to_string();
            Ok((CborItem::Text(s), &cur[arg..]))
        }
        4 => {
            let arg = usize::try_from(arg_u64)
                .map_err(|_| "CBOR array length exceeds usize".to_string())?;
            if arg > 64 {
                return Err("CBOR array length exceeds maximum (64)".to_string());
            }
            let mut items = Vec::with_capacity(arg);
            for _ in 0..arg {
                let (it, next) = cbor_decode_item(cur, depth + 1)?;
                items.push(it);
                cur = next;
            }
            Ok((CborItem::Array(items), cur))
        }
        5 => {
            let arg = usize::try_from(arg_u64)
                .map_err(|_| "CBOR map entry count exceeds usize".to_string())?;
            if arg > 64 {
                return Err("CBOR map entry count exceeds maximum (64)".to_string());
            }
            let mut entries: Vec<(CborMapKey, CborItem)> = Vec::with_capacity(arg);
            for _ in 0..arg {
                let (k_item, after_k) = cbor_decode_item(cur, depth + 1)?;
                let map_key = match k_item {
                    CborItem::Text(s) => CborMapKey::Text(s),
                    CborItem::Uint(u) => CborMapKey::Int(i128::from(u)),
                    CborItem::NegInt(n) => CborMapKey::Int(n),
                    _ => {
                        return Err("expected text or integer key in App Attest / COSE CBOR map"
                            .to_string());
                    }
                };
                if entries.iter().any(|(ek, _)| ek == &map_key) {
                    return Err("duplicate CBOR map key".to_string());
                }
                let (v_item, after_v) = cbor_decode_item(after_k, depth + 1)?;
                entries.push((map_key, v_item));
                cur = after_v;
            }
            Ok((CborItem::Map(entries), cur))
        }
        7 => Ok((CborItem::Simple, cur)),
        _ => Err(format!("unsupported CBOR major type {major}")),
    }
}

struct ParsedAppleAppAttestCbor {
    x5c_certs_der: Vec<Vec<u8>>,
    auth_data: Vec<u8>,
}

fn cbor_map_find<'a>(entries: &'a [(CborMapKey, CborItem)], key: &str) -> Option<&'a CborItem> {
    entries
        .iter()
        .find(|(k, _)| matches!(k, CborMapKey::Text(s) if s == key))
        .map(|(_, v)| v)
}

fn cbor_map_find_int(entries: &[(CborMapKey, CborItem)], key: i128) -> Option<&CborItem> {
    entries
        .iter()
        .find(|(k, _)| matches!(k, CborMapKey::Int(i) if *i == key))
        .map(|(_, v)| v)
}

fn parse_apple_app_attest_cbor(cbor_bytes: &[u8]) -> Result<ParsedAppleAppAttestCbor, String> {
    let (root, tail) = cbor_decode_item(cbor_bytes, 0)?;
    if !tail.is_empty() {
        return Err("trailing bytes after top-level Apple App Attest CBOR map".to_string());
    }
    let CborItem::Map(top_entries) = root else {
        return Err("Apple App Attest CBOR payload must be a map".to_string());
    };
    if top_entries.len() != 3
        || !top_entries
            .iter()
            .all(|(k, _)| matches!(k, CborMapKey::Text(s) if matches!(s.as_str(), "fmt" | "attStmt" | "authData")))
    {
        return Err(
            "Apple App Attest CBOR map must contain exact keys {\"fmt\", \"attStmt\", \"authData\"}"
                .to_string(),
        );
    }
    match cbor_map_find(&top_entries, "fmt") {
        Some(CborItem::Text(fmt_str)) if fmt_str == "apple-appattest" => {}
        Some(CborItem::Text(other)) => {
            return Err(format!(
                "invalid Apple App Attest CBOR fmt '{other}' (expected 'apple-appattest')"
            ));
        }
        _ => return Err("Apple App Attest CBOR map missing 'fmt'".to_string()),
    }
    let Some(CborItem::Bytes(auth_data)) = cbor_map_find(&top_entries, "authData") else {
        return Err("Apple App Attest CBOR map missing byte-string 'authData'".to_string());
    };
    let Some(CborItem::Map(att_stmt)) = cbor_map_find(&top_entries, "attStmt") else {
        return Err("Apple App Attest CBOR map missing 'attStmt' map".to_string());
    };
    if att_stmt.len() != 2
        || !att_stmt.iter().all(
            |(k, _)| matches!(k, CborMapKey::Text(s) if matches!(s.as_str(), "x5c" | "receipt")),
        )
    {
        return Err(
            "Apple App Attest attStmt map must contain exact keys {\"x5c\", \"receipt\"}"
                .to_string(),
        );
    }
    let Some(CborItem::Array(x5c_items)) = cbor_map_find(att_stmt, "x5c") else {
        return Err("Apple App Attest attStmt missing 'x5c' certificate array".to_string());
    };
    if x5c_items.len() < 2 {
        return Err(format!(
            "Apple App Attest attStmt.x5c requires at least 2 certificates (credCert + intermediate), got {}",
            x5c_items.len()
        ));
    }
    let mut x5c_certs_der = Vec::with_capacity(x5c_items.len());
    for item in x5c_items {
        let CborItem::Bytes(der) = item else {
            return Err("Apple App Attest attStmt.x5c entry must be DER byte string".to_string());
        };
        if der.is_empty() {
            return Err("Apple App Attest attStmt.x5c certificate entry is empty".to_string());
        }
        x5c_certs_der.push(der.clone());
    }
    let Some(CborItem::Bytes(receipt)) = cbor_map_find(att_stmt, "receipt") else {
        return Err("Apple App Attest attStmt missing byte-string 'receipt'".to_string());
    };
    if receipt.len() < 16 || receipt[0] != 0x30 {
        return Err(
            "Apple App Attest attStmt.receipt must be a non-empty DER CMS SEQUENCE (0x30, len >= 16)"
                .to_string(),
        );
    }
    Ok(ParsedAppleAppAttestCbor {
        x5c_certs_der,
        auth_data: auth_data.clone(),
    })
}

fn parse_apple_app_attest_cose_p256_pubkey(auth_data: &[u8]) -> Result<[u8; 65], String> {
    if auth_data.len() <= 87 {
        return Err(
            "Apple App Attest authData missing attested COSE_Key credentialPublicKey at authData[87..]"
                .to_string(),
        );
    }
    let (cose_item, cose_tail) = cbor_decode_item(&auth_data[87..], 0)?;
    let ed_set = (auth_data[32] & 0x80) != 0;
    if !ed_set {
        if !cose_tail.is_empty() {
            return Err(
                "trailing bytes after Apple App Attest authData COSE_Key with ED == 0".to_string(),
            );
        }
    } else {
        let (ext_item, ext_tail) = cbor_decode_item(cose_tail, 0)?;
        if !matches!(ext_item, CborItem::Map(_)) || !ext_tail.is_empty() {
            return Err(
                "invalid extension CBOR after Apple App Attest authData COSE_Key".to_string(),
            );
        }
    }
    let CborItem::Map(entries) = cose_item else {
        return Err("Apple App Attest authData[87..] COSE_Key must be a CBOR map".to_string());
    };
    if entries.len() != 5
        || !entries
            .iter()
            .all(|(k, _)| matches!(k, CborMapKey::Int(1 | 3 | -1 | -2 | -3)))
    {
        return Err(
            "Apple App Attest COSE_Key must contain exact keys {1: 2, 3: -7, -1: 1, -2: x, -3: y}"
                .to_string(),
        );
    }
    if cbor_map_find_int(&entries, 1) != Some(&CborItem::Uint(2)) {
        return Err("Apple App Attest COSE_Key kty (1) must equal EC2 (2)".to_string());
    }
    if cbor_map_find_int(&entries, 3) != Some(&CborItem::NegInt(-7)) {
        return Err("Apple App Attest COSE_Key alg (3) must equal ES256 (-7)".to_string());
    }
    if cbor_map_find_int(&entries, -1) != Some(&CborItem::Uint(1)) {
        return Err("Apple App Attest COSE_Key crv (-1) must equal P-256 (1)".to_string());
    }
    let Some(CborItem::Bytes(x_bytes)) = cbor_map_find_int(&entries, -2) else {
        return Err("Apple App Attest COSE_Key missing 32-byte x coordinate (-2)".to_string());
    };
    let Some(CborItem::Bytes(y_bytes)) = cbor_map_find_int(&entries, -3) else {
        return Err("Apple App Attest COSE_Key missing 32-byte y coordinate (-3)".to_string());
    };
    if x_bytes.len() != 32 || y_bytes.len() != 32 {
        return Err(
            "Apple App Attest COSE_Key P-256 x/y coordinates must each be 32 bytes".to_string(),
        );
    }
    let mut uncompressed = [0u8; 65];
    uncompressed[0] = 0x04;
    uncompressed[1..33].copy_from_slice(x_bytes);
    uncompressed[33..65].copy_from_slice(y_bytes);
    if !is_valid_p256_public_key(&uncompressed) {
        return Err("Apple App Attest COSE_Key point is not on NIST P-256".to_string());
    }
    Ok(uncompressed)
}

/// Cryptographically verify a Base64-encoded Apple `DCAppAttestService.generateAssertion` CBOR
/// object (`{"authenticatorData": 37B (AT==0, rpIdHash==enrolled), "signature": DER/raw}`) strictly
/// over `SHA-256(authenticatorData || SHA-256(decision_transcript))`, enforcing a strictly
/// monotonically increasing `signCount` (`P0 #2`).
pub fn verify_apple_app_attest_assertion(
    assertion_b64: &str,
    enrolled_cred_p256_uncompressed: &[u8; 65],
    enrolled_rp_id_hash: &[u8; 32],
    previous_sign_count: u32,
    decision_transcript: &str,
) -> Result<u32, String> {
    let trimmed = assertion_b64.trim();
    if trimmed.is_empty() {
        return Err("app_attest_assertion_b64 must not be empty".to_string());
    }
    if !is_valid_p256_public_key(enrolled_cred_p256_uncompressed)
        || enrolled_cred_p256_uncompressed[0] != 0x04
    {
        return Err(
            "enrolled Apple App Attest credential key is not a valid uncompressed P-256 point"
                .to_string(),
        );
    }
    let cbor_bytes = base64_decode_flexible(trimmed)
        .map_err(|e| format!("invalid app_attest_assertion_b64 base64: {e}"))?;
    let (root, tail) = cbor_decode_item(&cbor_bytes, 0)?;
    if !tail.is_empty() {
        return Err(
            "trailing bytes after top-level Apple App Attest assertion CBOR map".to_string(),
        );
    }
    let CborItem::Map(top_entries) = root else {
        return Err("Apple App Attest assertion CBOR payload must be a map".to_string());
    };
    if top_entries.len() != 2
        || !top_entries.iter().all(|(k, _)| {
            matches!(
                k,
                CborMapKey::Text(s) if matches!(s.as_str(), "authenticatorData" | "signature")
            )
        })
    {
        return Err(
            "Apple App Attest assertion CBOR map must contain exact keys {\"authenticatorData\", \"signature\"}"
                .to_string(),
        );
    }
    let Some(CborItem::Bytes(authenticator_data)) =
        cbor_map_find(&top_entries, "authenticatorData")
    else {
        return Err(
            "Apple App Attest assertion CBOR map missing byte-string 'authenticatorData'"
                .to_string(),
        );
    };
    let Some(CborItem::Bytes(signature)) = cbor_map_find(&top_entries, "signature") else {
        return Err(
            "Apple App Attest assertion CBOR map missing byte-string 'signature'".to_string(),
        );
    };
    if authenticator_data.len() != 37 {
        return Err(format!(
            "Apple App Attest assertion authenticatorData must be exactly 37 bytes, got {}",
            authenticator_data.len()
        ));
    }
    if (authenticator_data[32] & 0x40) != 0 {
        return Err(
            "Apple App Attest assertion authenticatorData must have AT == 0 (0x40 clear)"
                .to_string(),
        );
    }
    if (authenticator_data[32] & 0x80) != 0 {
        return Err(
            "Apple App Attest assertion 37-byte authenticatorData must have ED == 0".to_string(),
        );
    }
    if !ct_eq(&authenticator_data[0..32], enrolled_rp_id_hash) {
        return Err(
            "Apple App Attest assertion authenticatorData rpIdHash mismatches enrolled App ID hash"
                .to_string(),
        );
    }
    if signature.is_empty() {
        return Err("Apple App Attest assertion signature must not be empty".to_string());
    }
    let sign_count = u32::from_be_bytes([
        authenticator_data[33],
        authenticator_data[34],
        authenticator_data[35],
        authenticator_data[36],
    ]);
    if sign_count <= previous_sign_count {
        return Err(format!(
            "Apple App Attest assertion signCount {sign_count} <= stored {previous_sign_count} (replay rejected)"
        ));
    }
    let client_data_hash = sha256_bytes(decision_transcript.as_bytes());
    let mut composite = [0u8; 69];
    composite[0..37].copy_from_slice(authenticator_data);
    composite[37..69].copy_from_slice(&client_data_hash);
    let assertion_nonce = sha256_bytes(&composite);
    if !p256_verify_sha256(enrolled_cred_p256_uncompressed, &assertion_nonce, signature) {
        return Err(
            "Apple App Attest assertion P-256 signature verification failed over SHA-256(authenticatorData || SHA-256(decision_transcript))"
                .to_string(),
        );
    }
    Ok(sign_count)
}

fn decode_32byte_key_id_hex_or_b64(raw: &str) -> Result<[u8; 32], String> {
    let trimmed = raw.trim();
    if trimmed.len() == 64 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        if let Ok(arr) = hex_decode_exact::<32>(trimmed) {
            return Ok(arr);
        }
    }
    let decoded = base64_decode_flexible(trimmed)
        .map_err(|e| format!("invalid app_attest_key_id (expected 32B base64 or 64-hex): {e}"))?;
    if decoded.len() != 32 {
        return Err(format!(
            "app_attest_key_id decoded to {} bytes (expected 32 bytes)",
            decoded.len()
        ));
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(&decoded);
    Ok(out)
}

/// Build the canonical hardware attestation transcript signed by a platform hardware attestation
/// root key (`attestation_root_pubkey_hex`) to bind `(device_id, platform, biometric_pubkey_hex, hardware_backed=true)`.
pub fn build_hardware_biometric_attestation_transcript(
    device_id: &str,
    platform: &str,
    biometric_pubkey_hex: &str,
    hardware_backed: bool,
) -> String {
    let dev = device_id.trim();
    let plat = platform.trim().to_ascii_lowercase();
    let bio_pk = biometric_pubkey_hex.trim().to_ascii_lowercase();
    format!("selfware-mesh-hw-attest:v1:{dev}:{plat}:{bio_pk}:hardware_backed={hardware_backed}")
}

/// Build the canonical Android `KeyGenParameterSpec.Builder.setAttestationChallenge` pre-keygen
/// transcript (`"selfware-mesh-hw-attest:v1:<device_id>:<platform>:<challenge_nonce_hex>"`) whose
/// 32-byte `SHA-256` digest is embedded in OID `1.3.6.1.4.1.11129.2.1.17` (`attestationChallenge`).
pub fn build_android_key_attestation_challenge_transcript(
    device_id: &str,
    platform: &str,
    challenge_nonce_hex: &str,
) -> String {
    let dev = device_id.trim();
    let plat = platform.trim().to_ascii_lowercase();
    let nonce = challenge_nonce_hex.trim().to_ascii_lowercase();
    format!("selfware-mesh-hw-attest:v1:{dev}:{plat}:{nonce}")
}

/// Build the canonical platform attestation challenge transcript binding
/// `(device_id, platform, biometric_pubkey_hex, challenge_nonce_hex)`.
///
/// When `challenge_nonce_hex` is `None` or empty, returns the v1 transcript from
/// [`build_hardware_biometric_attestation_transcript`]; when `Some(nonce)`, binds the lowercase
/// hexadecimal challenge nonce into the v2 transcript.
pub fn build_platform_biometric_attestation_transcript(
    device_id: &str,
    platform: &str,
    biometric_pubkey_hex: &str,
    challenge_nonce_hex: Option<&str>,
) -> String {
    match challenge_nonce_hex.map(str::trim).filter(|s| !s.is_empty()) {
        Some(nonce) => {
            let dev = device_id.trim();
            let plat = platform.trim().to_ascii_lowercase();
            let bio_pk = biometric_pubkey_hex.trim().to_ascii_lowercase();
            let nonce_lower = nonce.to_ascii_lowercase();
            format!(
                "selfware-mesh-hw-attest:v2:{dev}:{plat}:{bio_pk}:{nonce_lower}:hardware_backed=true"
            )
        }
        None => build_hardware_biometric_attestation_transcript(
            device_id,
            platform,
            biometric_pubkey_hex,
            true,
        ),
    }
}

/// Build the canonical Apple App Attest key-binding transcript signed by a separate Secure Enclave
/// biometric P-256 key (`biometric_pubkey_hex`) and committed inside `app_attest_client_data_json`.
pub fn build_app_attest_key_bind_transcript(
    device_id: &str,
    key_id: &str,
    biometric_pubkey_hex: &str,
    challenge_nonce_hex: &str,
) -> String {
    let dev = device_id.trim();
    let kid = key_id.trim().to_ascii_lowercase();
    let bio_pk = biometric_pubkey_hex.trim().to_ascii_lowercase();
    let nonce = challenge_nonce_hex.trim().to_ascii_lowercase();
    format!("selfware-mesh-app-attest-key-bind:v1:{dev}:{kid}:{bio_pk}:{nonce}")
}

/// Platform hardware-keystore / Secure-Enclave cryptographic attestation proof
/// binding a non-exportable NIST P-256 (`secp256r1`) biometric public key to `(device_id, platform)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareBiometricAttestationProof {
    /// Signature algorithm (`"p256_ecdsa_sha256"`).
    #[serde(default = "default_p256_algorithm", alias = "biometric_key_algorithm")]
    pub algorithm: String,
    /// Hex-encoded hardware biometric P-256 public key (`65`-byte uncompressed `04||X||Y`, `33`-byte compressed, or `91`-byte SPKI DER).
    #[serde(
        default,
        alias = "biometric_p256_pubkey_hex",
        alias = "p256_public_key_hex",
        alias = "biometric_p256_spki_hex"
    )]
    pub biometric_pubkey_hex: String,
    /// Hex-encoded P-256 public key of the enrolled/pinned platform hardware attestation root
    /// (required for `"p256_root_transcript_v1"`, optional when X.509/CBOR chain carries root SPKI).
    #[serde(default, alias = "hardware_attestation_root_pubkey_hex")]
    pub attestation_root_pubkey_hex: String,
    /// Hex-encoded P-256 `ECDSA-SHA256` signature (ASN.1 DER or 64-byte raw `r||s`) by `attestation_root_pubkey_hex`
    /// over [`build_hardware_biometric_attestation_transcript`] (used by `"p256_root_transcript_v1"`).
    #[serde(
        default,
        alias = "hardware_attestation_cert_signature_hex",
        alias = "attestation_signature_hex"
    )]
    pub attestation_cert_signature_hex: String,
    /// Hardware key provenance (`"secure_enclave"` | `"strongbox"` | `"hardware_tee"`).
    #[serde(default)]
    pub key_provenance: String,
    /// Hardware attestation statement confirming hardware-backed key isolation (`true` required; NEVER defaults to `true`).
    #[serde(default)]
    pub hardware_backed: bool,
    /// Platform attestation format (`None` / `""` / `"p256_root_transcript_v1"`,
    /// `"android_key_attestation_x509_v1"`, or `"apple_app_attest_cbor_v1"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attestation_format: Option<String>,
    /// DER X.509 certificate chain in hex (`leaf [0] -> intermediates -> root [last]`) for `"android_key_attestation_x509_v1"`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub x509_chain_der_hex: Vec<String>,
    /// Base64-encoded CBOR attestation object from `DCAppAttestService.attestKey` for `"apple_app_attest_cbor_v1"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_attest_object_b64: Option<String>,
    /// Base64 or 64-hex `keyId` (`SHA-256` of `credCert` uncompressed P-256 public key) for `"apple_app_attest_cbor_v1"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_attest_key_id: Option<String>,
    /// Exact UTF-8 JSON `clientData` string hashed into `DCAppAttestService` for `"apple_app_attest_cbor_v1"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_attest_client_data_json: Option<String>,
    /// Optional Apple App ID (`<TeamID>.<BundleID>`) verified against `authData.rpIdHash` for `"apple_app_attest_cbor_v1"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_attest_app_id: Option<String>,
    /// Optional hex P-256 `ECDSA-SHA256` signature by `biometric_pubkey_hex` proving possession of a separate
    /// Secure Enclave biometric key committed inside `app_attest_client_data_json`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub biometric_enrollment_signature_hex: Option<String>,
    /// Optional hex challenge nonce bound into Android `attestationChallenge` or Apple `clientData`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub challenge_nonce_hex: Option<String>,
}

impl Default for HardwareBiometricAttestationProof {
    fn default() -> Self {
        Self {
            algorithm: default_p256_algorithm(),
            biometric_pubkey_hex: String::new(),
            attestation_root_pubkey_hex: String::new(),
            attestation_cert_signature_hex: String::new(),
            key_provenance: String::new(),
            hardware_backed: false,
            attestation_format: None,
            x509_chain_der_hex: Vec::new(),
            app_attest_object_b64: None,
            app_attest_key_id: None,
            app_attest_client_data_json: None,
            app_attest_app_id: None,
            biometric_enrollment_signature_hex: None,
            challenge_nonce_hex: None,
        }
    }
}

impl HardwareBiometricAttestationProof {
    /// Return the canonical hardware key provenance (`"secure_enclave"`, `"strongbox"`, or `"hardware_tee"`).
    pub fn canonical_provenance(&self) -> Option<&'static str> {
        canonicalize_hardware_key_provenance(&self.key_provenance)
    }

    /// Resolve the effective attestation format slug (`"p256_root_transcript_v1"` when omitted or empty).
    pub fn effective_format(&self) -> &str {
        self.attestation_format
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(ATTESTATION_FORMAT_P256_ROOT_TRANSCRIPT_V1)
    }

    /// Cryptographically verify this hardware biometric attestation proof against an explicit
    /// [`AttestationVerificationPolicy`] (trusted roots, clock, serial revocation blocklist, RP ID).
    pub fn verify_for_device_with_policy(
        &self,
        device_id: &str,
        platform: &str,
        policy: &AttestationVerificationPolicy<'_>,
    ) -> Result<VerifiedPlatformAttestation, String> {
        if !self.hardware_backed {
            return Err("hardware_attestation requires hardware_backed == true".to_string());
        }
        if !is_supported_p256_biometric_algorithm(&self.algorithm) {
            return Err(format!(
                "unsupported biometric attestation algorithm '{}' (expected '{BIOMETRIC_ALG_P256_ECDSA_SHA256}')",
                self.algorithm
            ));
        }
        let Some(canonical_prov) = canonicalize_hardware_key_provenance(&self.key_provenance)
        else {
            return Err(format!(
                "disallowed biometric key_provenance '{}' (expected secure_enclave, strongbox, or hardware_tee)",
                self.key_provenance
            ));
        };
        let bio_raw = hex_decode(&self.biometric_pubkey_hex)
            .map_err(|e| format!("invalid biometric_pubkey_hex: {e}"))?;
        let bio_uncompressed = p256_normalize_uncompressed_pubkey(&bio_raw).ok_or_else(|| {
            "biometric_pubkey_hex is not a valid NIST P-256 curve point".to_string()
        })?;
        let canonical_bio_hex = hex_encode(&bio_uncompressed);

        let clean_nonce = match self
            .challenge_nonce_hex
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(n) => {
                let decoded =
                    hex_decode(n).map_err(|e| format!("invalid challenge_nonce_hex: {e}"))?;
                if !(8..=64).contains(&decoded.len()) {
                    return Err("challenge_nonce_hex must decode to 8..=64 bytes".to_string());
                }
                Some(hex_encode(&decoded))
            }
            None => None,
        };

        let plat_lower = platform.trim().to_ascii_lowercase();
        let explicit_fmt = self
            .attestation_format
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        match plat_lower.as_str() {
            "ios" => {
                if !explicit_fmt.is_some_and(|f| {
                    f.eq_ignore_ascii_case(ATTESTATION_FORMAT_APPLE_APP_ATTEST_CBOR_V1)
                }) {
                    return Err(format!(
                        "platform 'ios' requires native attestation_format '{ATTESTATION_FORMAT_APPLE_APP_ATTEST_CBOR_V1}'"
                    ));
                }
            }
            "android" | "seeker" => {
                if !explicit_fmt
                    .is_some_and(|f| f.eq_ignore_ascii_case(ATTESTATION_FORMAT_ANDROID_KEY_X509_V1))
                {
                    return Err(format!(
                        "platform '{plat_lower}' requires native attestation_format '{ATTESTATION_FORMAT_ANDROID_KEY_X509_V1}'"
                    ));
                }
            }
            "mobile" | "" => {
                return Err(format!(
                    "mobile pairing requires explicit platform ('ios', 'android', or 'seeker') with native attestation_format, got '{platform}'"
                ));
            }
            _ => {}
        }

        let fmt_lower = self.effective_format().to_ascii_lowercase();
        match fmt_lower.as_str() {
            ATTESTATION_FORMAT_P256_ROOT_TRANSCRIPT_V1 => {
                let root_raw = hex_decode(&self.attestation_root_pubkey_hex)
                    .map_err(|e| format!("invalid attestation_root_pubkey_hex: {e}"))?;
                let root_uncompressed =
                    p256_normalize_uncompressed_pubkey(&root_raw).ok_or_else(|| {
                        "attestation_root_pubkey_hex is not a valid NIST P-256 curve point"
                            .to_string()
                    })?;
                if ct_eq(&bio_uncompressed, &root_uncompressed) {
                    return Err(
                        "self-signed biometric key rejected: attestation_root_pubkey_hex must differ from biometric_pubkey_hex"
                            .to_string(),
                    );
                }
                let root_spki_der = p256_spki_der_from_uncompressed(&root_uncompressed);
                let root_spki_sha = sha256_bytes(&root_spki_der);
                let root_is_enrolled = policy
                    .trusted_roots_p256
                    .iter()
                    .any(|r| ct_eq(r, &root_uncompressed))
                    || policy
                        .trusted_roots_spki_sha256
                        .iter()
                        .any(|pin| ct_eq(pin, &root_spki_sha));
                if policy.require_enrolled_root && !root_is_enrolled {
                    return Err(
                        "attestation_root_pubkey_hex is not enrolled in trusted hardware attestation roots"
                            .to_string(),
                    );
                }

                let cert_sig = hex_decode(&self.attestation_cert_signature_hex)
                    .map_err(|e| format!("invalid attestation_cert_signature_hex: {e}"))?;

                let tx_supplied = build_platform_biometric_attestation_transcript(
                    device_id,
                    platform,
                    &self.biometric_pubkey_hex,
                    clean_nonce.as_deref(),
                );
                let tx_canonical = build_platform_biometric_attestation_transcript(
                    device_id,
                    platform,
                    &canonical_bio_hex,
                    clean_nonce.as_deref(),
                );
                let sig_ok =
                    p256_verify_sha256(&root_uncompressed, tx_supplied.as_bytes(), &cert_sig)
                        || p256_verify_sha256(
                            &root_uncompressed,
                            tx_canonical.as_bytes(),
                            &cert_sig,
                        );
                if !sig_ok {
                    return Err(
                        "P-256 ECDSA-SHA256 signature verification failed for hardware biometric attestation"
                            .to_string(),
                    );
                }
                Ok(VerifiedPlatformAttestation {
                    attestation_format: ATTESTATION_FORMAT_P256_ROOT_TRANSCRIPT_V1,
                    canonical_provenance: canonical_prov,
                    hardware_attested: root_is_enrolled,
                    biometric_p256_uncompressed: bio_uncompressed,
                    root_p256_uncompressed: Some(root_uncompressed),
                    root_spki_sha256: root_spki_sha,
                    chain_serials_hex: Vec::new(),
                    app_attest_cred_p256: None,
                    app_attest_rp_id_hash: None,
                })
            }
            ATTESTATION_FORMAT_ANDROID_KEY_X509_V1 => {
                let plat_lower = platform.trim().to_ascii_lowercase();
                if !matches!(plat_lower.as_str(), "android" | "seeker") {
                    return Err(format!(
                        "android_key_attestation_x509_v1 requires platform 'android' or 'seeker', got '{platform}'"
                    ));
                }
                if canonical_prov == "secure_enclave" {
                    return Err(
                        "android_key_attestation_x509_v1 cannot claim key_provenance 'secure_enclave'"
                            .to_string(),
                    );
                }
                if self.x509_chain_der_hex.is_empty() {
                    return Err(
                        "android_key_attestation_x509_v1 requires non-empty x509_chain_der_hex"
                            .to_string(),
                    );
                }
                let mut chain_der = Vec::with_capacity(self.x509_chain_der_hex.len());
                for (idx, hex_cert) in self.x509_chain_der_hex.iter().enumerate() {
                    let der = hex_decode(hex_cert)
                        .map_err(|e| format!("invalid hex in x509_chain_der_hex[{idx}]: {e}"))?;
                    chain_der.push(der);
                }
                let (chain, anchor, anchor_is_trusted_root) =
                    verify_x509_chain_against_policy(&chain_der, policy)?;
                let leaf = &chain[0];
                let X509SubjectPublicKey::EcP256(leaf_p256) = leaf.public_key else {
                    return Err(
                        "Android Key Attestation leaf certificate SPKI must be a NIST P-256 key"
                            .to_string(),
                    );
                };
                if !ct_eq(&leaf_p256, &bio_uncompressed) {
                    return Err(
                        "Android Key Attestation leaf SPKI P-256 key mismatches biometric_pubkey_hex"
                            .to_string(),
                    );
                }

                let ext = leaf
                    .extensions
                    .iter()
                    .find(|e| e.oid == OID_ANDROID_KEY_ATTESTATION)
                    .ok_or_else(|| {
                        "Android Key Attestation leaf certificate missing OID 1.3.6.1.4.1.11129.2.1.17"
                            .to_string()
                    })?;
                let key_desc = parse_android_key_attestation_extension(&ext.value)?;
                if !matches!(key_desc.attestation_security_level, 1 | 2) {
                    return Err(format!(
                        "Android attestationSecurityLevel={} rejected (Software/untrusted; expected TrustedEnvironment=1 or StrongBox=2)",
                        key_desc.attestation_security_level
                    ));
                }
                if !matches!(key_desc.keymaster_security_level, 1 | 2) {
                    return Err(format!(
                        "Android keymasterSecurityLevel={} rejected (Software/untrusted; expected TrustedEnvironment=1 or StrongBox=2)",
                        key_desc.keymaster_security_level
                    ));
                }
                if canonical_prov == "strongbox" && key_desc.keymaster_security_level != 2 {
                    return Err(
                        "key_provenance 'strongbox' requires Android keymasterSecurityLevel == StrongBox (2)"
                            .to_string(),
                    );
                }
                enforce_android_hardware_biometric_policy(
                    &key_desc,
                    policy.expected_android_package_name,
                )?;

                let Some(ref nonce_hex) = clean_nonce else {
                    return Err(
                        "android_key_attestation_x509_v1 requires non-empty fresh challenge_nonce_hex (8..=64 bytes)"
                            .to_string(),
                    );
                };
                if nonce_hex.bytes().all(|b| b == b'0') {
                    return Err(
                        "android_key_attestation_x509_v1 rejected all-zero non-fresh challenge_nonce_hex"
                            .to_string(),
                    );
                }
                if key_desc.attestation_challenge.is_empty()
                    || key_desc.attestation_challenge.iter().all(|&b| b == 0)
                {
                    return Err(
                        "Android KeyDescription attestationChallenge must not be empty or all-zero"
                            .to_string(),
                    );
                }

                let candidate_platforms: &[&str] = if plat_lower == "seeker" {
                    &["android", "seeker"]
                } else {
                    &["android"]
                };
                let mut challenge_matched = false;
                for &cand_plat in candidate_platforms {
                    let pre_tx = build_android_key_attestation_challenge_transcript(
                        device_id,
                        cand_plat,
                        nonce_hex,
                    );
                    let pre_sha = sha256_bytes(pre_tx.as_bytes());
                    if ct_eq(&key_desc.attestation_challenge, &pre_sha)
                        || ct_eq(&key_desc.attestation_challenge, pre_tx.as_bytes())
                    {
                        challenge_matched = true;
                        break;
                    }
                    for cand_bio in [self.biometric_pubkey_hex.as_str(), canonical_bio_hex.as_str()]
                    {
                        let tx = build_platform_biometric_attestation_transcript(
                            device_id,
                            cand_plat,
                            cand_bio,
                            Some(nonce_hex.as_str()),
                        );
                        let tx_sha = sha256_bytes(tx.as_bytes());
                        if ct_eq(&key_desc.attestation_challenge, &tx_sha)
                            || ct_eq(&key_desc.attestation_challenge, tx.as_bytes())
                        {
                            challenge_matched = true;
                            break;
                        }
                    }
                    if challenge_matched {
                        break;
                    }
                }
                if !challenge_matched {
                    return Err(
                        "Android KeyDescription attestationChallenge does not match canonical fresh-nonce biometric attestation transcript"
                            .to_string(),
                    );
                }

                let root_p256 = match anchor.public_key {
                    X509SubjectPublicKey::EcP256(pk) => Some(pk),
                    _ => None,
                };
                let serials = chain.iter().map(|c| c.serial_hex_normalized.clone()).collect();
                Ok(VerifiedPlatformAttestation {
                    attestation_format: ATTESTATION_FORMAT_ANDROID_KEY_X509_V1,
                    canonical_provenance: canonical_prov,
                    hardware_attested: anchor_is_trusted_root,
                    biometric_p256_uncompressed: bio_uncompressed,
                    root_p256_uncompressed: root_p256,
                    root_spki_sha256: sha256_bytes(&anchor.spki_raw),
                    chain_serials_hex: serials,
                    app_attest_cred_p256: None,
                    app_attest_rp_id_hash: None,
                })
            }
            ATTESTATION_FORMAT_APPLE_APP_ATTEST_CBOR_V1 => {
                if !platform.trim().eq_ignore_ascii_case("ios") {
                    return Err(format!(
                        "apple_app_attest_cbor_v1 requires platform 'ios', got '{platform}'"
                    ));
                }
                if canonical_prov != "secure_enclave" {
                    return Err(
                        "apple_app_attest_cbor_v1 requires key_provenance 'secure_enclave'"
                            .to_string(),
                    );
                }
                let expected_rp = policy.expected_apple_rp_id_hash.ok_or_else(|| {
                    "Apple App Attest requires non-empty expected_apple_rp_id_hash in AttestationVerificationPolicy"
                        .to_string()
                })?;
                if ct_eq(&expected_rp, &[0u8; 32]) {
                    return Err(
                        "Apple App Attest expected_apple_rp_id_hash in AttestationVerificationPolicy must not be all zeros"
                            .to_string(),
                    );
                }
                let obj_b64 = self
                    .app_attest_object_b64
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        "apple_app_attest_cbor_v1 missing app_attest_object_b64".to_string()
                    })?;
                let key_id_raw = self
                    .app_attest_key_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        "apple_app_attest_cbor_v1 missing app_attest_key_id".to_string()
                    })?;
                let client_data_raw = self
                    .app_attest_client_data_json
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| {
                        "apple_app_attest_cbor_v1 missing app_attest_client_data_json".to_string()
                    })?;

                let key_id_32b = decode_32byte_key_id_hex_or_b64(key_id_raw)?;
                let cbor_bytes = base64_decode_flexible(obj_b64)
                    .map_err(|e| format!("invalid app_attest_object_b64: {e}"))?;
                let parsed_cbor = parse_apple_app_attest_cbor(&cbor_bytes)?;

                if parsed_cbor.auth_data.len() < 37 {
                    return Err("Apple App Attest authData shorter than 37 bytes".to_string());
                }
                let rp_id_hash = &parsed_cbor.auth_data[0..32];
                if ct_eq(rp_id_hash, &[0u8; 32]) {
                    return Err("Apple App Attest authData rpIdHash is all zeros".to_string());
                }
                let mut rp_id_hash_arr = [0u8; 32];
                rp_id_hash_arr.copy_from_slice(rp_id_hash);
                if !ct_eq(&rp_id_hash_arr, &expected_rp) {
                    return Err(
                        "Apple App Attest authData rpIdHash mismatches expected bundle/app ID hash"
                            .to_string(),
                    );
                }
                let validated_env_app_id = match self.app_attest_app_id.as_deref() {
                    Some(raw_app_id) => {
                        let valid_id = validate_apple_app_id(raw_app_id)?;
                        if !ct_eq(&sha256_bytes(valid_id.as_bytes()), &rp_id_hash_arr) {
                            return Err(
                                "Apple App Attest app_attest_app_id SHA-256 mismatches authData rpIdHash"
                                    .to_string(),
                            );
                        }
                        Some(valid_id)
                    }
                    None => None,
                };
                let sign_count = u32::from_be_bytes([
                    parsed_cbor.auth_data[33],
                    parsed_cbor.auth_data[34],
                    parsed_cbor.auth_data[35],
                    parsed_cbor.auth_data[36],
                ]);
                if sign_count != 0 {
                    return Err(format!(
                        "Apple App Attest initial attestation requires signCount == 0, got {sign_count}"
                    ));
                }
                if (parsed_cbor.auth_data[32] & 0x40) == 0 {
                    return Err(
                        "Apple App Attest authData missing required attested credential data (AT = 0x40) flag"
                            .to_string(),
                    );
                }
                if parsed_cbor.auth_data.len() < 87 {
                    return Err(
                        "Apple App Attest authData AT flag set but length < 87 bytes".to_string(),
                    );
                }
                let aaguid = &parsed_cbor.auth_data[37..53];
                if ct_eq(aaguid, b"appattest\0\0\0\0\0\0\0") {
                    // Production Apple App Attest AAGUID (`b"appattest\0\0\0\0\0\0\0"` only!)
                } else if ct_eq(aaguid, b"appattestdevelop") {
                    return Err(
                        "Apple App Attest development AAGUID ('appattestdevelop') rejected; production 'appattest' required"
                            .to_string(),
                    );
                } else {
                    return Err(
                        "Apple App Attest authData AAGUID rejected (expected production 'appattest')"
                            .to_string(),
                    );
                }
                let cred_len =
                    u16::from_be_bytes([parsed_cbor.auth_data[53], parsed_cbor.auth_data[54]]);
                if cred_len != 32 || !ct_eq(&parsed_cbor.auth_data[55..87], &key_id_32b) {
                    return Err(
                        "Apple App Attest authData credentialId mismatches app_attest_key_id"
                            .to_string(),
                    );
                }
                let cose_cred_p256 =
                    parse_apple_app_attest_cose_p256_pubkey(&parsed_cbor.auth_data)?;

                // Verify clientData JSON binds (app_id, device_id, "ios", biometric_pubkey_hex, challenge_nonce_hex).
                let cd_json: serde_json::Value = serde_json::from_str(client_data_raw)
                    .map_err(|e| format!("invalid app_attest_client_data_json: {e}"))?;
                if cd_json.get("simulator").and_then(serde_json::Value::as_bool) == Some(true)
                    || cd_json
                        .get("environment")
                        .and_then(serde_json::Value::as_str)
                        .is_some_and(|s| s.eq_ignore_ascii_case("simulator"))
                {
                    return Err("simulator environment rejected in App Attest clientData".to_string());
                }
                let validated_cd_app_id = match cd_json
                    .get("app_id")
                    .or_else(|| cd_json.get("app_attest_app_id"))
                {
                    Some(cd_app_val) if !cd_app_val.is_null() => {
                        let raw_cd_app = cd_app_val.as_str().ok_or_else(|| {
                            "Apple App Attest clientData app_id must be a string".to_string()
                        })?;
                        let valid_cd_app = validate_apple_app_id(raw_cd_app)?;
                        if !ct_eq(&sha256_bytes(valid_cd_app.as_bytes()), &rp_id_hash_arr) {
                            return Err(
                                "Apple App Attest clientData app_id SHA-256 mismatches authData rpIdHash"
                                    .to_string(),
                            );
                        }
                        if let Some(ref env_id) = validated_env_app_id {
                            if !ct_eq(valid_cd_app.as_bytes(), env_id.as_bytes()) {
                                return Err(
                                    "Apple App Attest clientData app_id mismatches envelope app_attest_app_id"
                                        .to_string(),
                                );
                            }
                        }
                        Some(valid_cd_app)
                    }
                    _ => None,
                };
                if validated_env_app_id.is_none() && validated_cd_app_id.is_none() {
                    return Err(
                        "Apple App Attest requires app_attest_app_id or clientData app_id in <TeamID>.<BundleID> format"
                            .to_string(),
                    );
                }
                let cd_dev = cd_json
                    .get("device_id")
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .unwrap_or("");
                if cd_dev != device_id.trim() {
                    return Err("Apple App Attest clientData device_id mismatch".to_string());
                }
                let cd_plat = cd_json
                    .get("platform")
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .unwrap_or("");
                if !cd_plat.eq_ignore_ascii_case("ios") {
                    return Err("Apple App Attest clientData platform must be 'ios'".to_string());
                }
                let cd_bio = cd_json
                    .get("biometric_pubkey_hex")
                    .and_then(serde_json::Value::as_str)
                    .ok_or_else(|| {
                        "Apple App Attest clientData missing biometric_pubkey_hex".to_string()
                    })?;
                let cd_bio_bytes = hex_decode(cd_bio)
                    .map_err(|_| "invalid biometric_pubkey_hex in App Attest clientData".to_string())?;
                let cd_bio_norm =
                    p256_normalize_uncompressed_pubkey(&cd_bio_bytes).ok_or_else(|| {
                        "App Attest clientData biometric_pubkey_hex is not a valid P-256 key"
                            .to_string()
                    })?;
                if !ct_eq(&cd_bio_norm, &bio_uncompressed) {
                    return Err(
                        "Apple App Attest clientData biometric_pubkey_hex mismatches envelope"
                            .to_string(),
                    );
                }
                let cd_nonce_raw = cd_json
                    .get("challenge_nonce_hex")
                    .or_else(|| cd_json.get("challenge"))
                    .or_else(|| cd_json.get("nonce"))
                    .and_then(serde_json::Value::as_str)
                    .ok_or_else(|| {
                        "Apple App Attest clientData missing challenge_nonce_hex".to_string()
                    })?;
                let cd_nonce_bytes = hex_decode(cd_nonce_raw).map_err(|_| {
                    "Apple App Attest clientData challenge_nonce_hex must be valid hex".to_string()
                })?;
                if !(8..=64).contains(&cd_nonce_bytes.len()) {
                    return Err(
                        "Apple App Attest clientData challenge_nonce_hex must be 8..=64 bytes"
                            .to_string(),
                    );
                }
                let cd_nonce_norm = hex_encode(&cd_nonce_bytes);
                if let Some(ref top_nonce_hex) = clean_nonce {
                    if !ct_eq(cd_nonce_norm.as_bytes(), top_nonce_hex.as_bytes()) {
                        return Err(
                            "Apple App Attest clientData challenge_nonce_hex mismatches challenge_nonce_hex"
                                .to_string(),
                        );
                    }
                }

                let (chain, anchor, anchor_is_trusted_root) =
                    verify_x509_chain_against_policy(&parsed_cbor.x5c_certs_der, policy)?;
                let cred_cert = &chain[0];
                let X509SubjectPublicKey::EcP256(cred_p256) = cred_cert.public_key else {
                    return Err(
                        "Apple App Attest credCert SPKI must be a NIST P-256 public key"
                            .to_string(),
                    );
                };
                if !ct_eq(&cose_cred_p256, &cred_p256) {
                    return Err(
                        "Apple App Attest authData[87..] COSE_Key P-256 coordinates mismatch credCert public key"
                            .to_string(),
                    );
                }
                let cred_pub_sha = sha256_bytes(&cred_p256);
                if !ct_eq(&cred_pub_sha, &key_id_32b) {
                    return Err(
                        "Apple App Attest credCert public key SHA-256 mismatches app_attest_key_id"
                            .to_string(),
                    );
                }

                let nonce_ext = cred_cert
                    .extensions
                    .iter()
                    .find(|e| e.oid == OID_APPLE_APP_ATTEST_NONCE)
                    .ok_or_else(|| {
                        "Apple App Attest credCert missing nonce extension OID 1.2.840.113635.100.8.2"
                            .to_string()
                    })?;
                let cert_nonce = parse_apple_app_attest_nonce_extension(&nonce_ext.value)?;
                let client_data_hash = sha256_bytes(client_data_raw.as_bytes());
                let mut composite =
                    Vec::with_capacity(parsed_cbor.auth_data.len() + client_data_hash.len());
                composite.extend_from_slice(&parsed_cbor.auth_data);
                composite.extend_from_slice(&client_data_hash);
                let expected_nonce = sha256_bytes(&composite);
                if !ct_eq(&cert_nonce, &expected_nonce) {
                    return Err(
                        "Apple App Attest credCert 1.2.840.113635.100.8.2 nonce mismatches SHA-256(authData || SHA-256(clientData))"
                            .to_string(),
                    );
                }

                // Require cryptographic approval-key binding between `cred_p256` and `bio_uncompressed`:
                // Either `ct_eq(&cred_p256, &bio_uncompressed)` OR `biometric_enrollment_signature_hex`
                // MUST be committed inside `clientData` (so OID 1.2.840.113635.100.8.2 attests it!),
                // match `self.biometric_enrollment_signature_hex` if supplied, and verify under `bio_uncompressed`.
                let cd_enroll_sig_opt = match cd_json.get("biometric_enrollment_signature_hex") {
                    Some(v) if !v.is_null() => {
                        let s = v
                            .as_str()
                            .ok_or_else(|| {
                                "Apple App Attest clientData biometric_enrollment_signature_hex must be a string"
                                    .to_string()
                            })?
                            .trim();
                        if s.is_empty() {
                            return Err(
                                "Apple App Attest clientData biometric_enrollment_signature_hex must not be empty"
                                    .to_string(),
                            );
                        }
                        Some(s.to_string())
                    }
                    _ => None,
                };
                let env_enroll_sig_opt = match self.biometric_enrollment_signature_hex.as_deref() {
                    Some(raw) => {
                        let s = raw.trim();
                        if s.is_empty() {
                            return Err(
                                "Apple App Attest biometric_enrollment_signature_hex must not be empty"
                                    .to_string(),
                            );
                        }
                        Some(s.to_string())
                    }
                    None => None,
                };
                let same_cred_and_bio = ct_eq(&cred_p256, &bio_uncompressed);
                if !same_cred_and_bio && cd_enroll_sig_opt.is_none() {
                    return Err(
                        "Apple App Attest separate biometric_pubkey_hex requires biometric_enrollment_signature_hex committed in app_attest_client_data_json"
                            .to_string(),
                    );
                }
                if cd_enroll_sig_opt.is_some() || env_enroll_sig_opt.is_some() {
                    let cd_sig_hex = cd_enroll_sig_opt.ok_or_else(|| {
                        "Apple App Attest biometric_enrollment_signature_hex must be present inside app_attest_client_data_json"
                            .to_string()
                    })?;
                    let enroll_sig_bytes = hex_decode(&cd_sig_hex).map_err(|e| {
                        format!(
                            "invalid biometric_enrollment_signature_hex in App Attest clientData: {e}"
                        )
                    })?;
                    if let Some(ref env_sig_hex) = env_enroll_sig_opt {
                        let env_sig_bytes = hex_decode(env_sig_hex).map_err(|e| {
                            format!("invalid biometric_enrollment_signature_hex on envelope: {e}")
                        })?;
                        if !ct_eq(&enroll_sig_bytes, &env_sig_bytes) {
                            return Err(
                                "Apple App Attest envelope biometric_enrollment_signature_hex mismatches clientData"
                                    .to_string(),
                            );
                        }
                    }
                    let key_id_hex = hex_encode(&key_id_32b);
                    let effective_nonce = clean_nonce.as_deref().unwrap_or(&cd_nonce_norm);
                    let bio_candidates = [
                        self.biometric_pubkey_hex.trim(),
                        cd_bio.trim(),
                        canonical_bio_hex.as_str(),
                    ];
                    let mut enroll_sig_verified = false;
                    for bio_cand in bio_candidates {
                        let bio_lower = bio_cand.to_ascii_lowercase();
                        let tx_platform = build_platform_biometric_attestation_transcript(
                            device_id,
                            "ios",
                            bio_cand,
                            Some(effective_nonce),
                        );
                        let tx_bio_v1 = format!(
                            "selfware-mesh-biometric-attestation:v1:{}:ios:{}:{}",
                            device_id.trim(),
                            bio_lower,
                            effective_nonce
                        );
                        let tx_bind_hex = build_app_attest_key_bind_transcript(
                            device_id,
                            &key_id_hex,
                            bio_cand,
                            effective_nonce,
                        );
                        let tx_bind_raw_lower = build_app_attest_key_bind_transcript(
                            device_id,
                            key_id_raw,
                            bio_cand,
                            effective_nonce,
                        );
                        let tx_bind_raw_exact = format!(
                            "selfware-mesh-app-attest-key-bind:v1:{}:{}:{}:{}",
                            device_id.trim(),
                            key_id_raw,
                            bio_lower,
                            effective_nonce
                        );
                        for cand_tx in [
                            tx_platform.as_str(),
                            tx_bio_v1.as_str(),
                            tx_bind_hex.as_str(),
                            tx_bind_raw_lower.as_str(),
                            tx_bind_raw_exact.as_str(),
                        ] {
                            if p256_verify_sha256(
                                &bio_uncompressed,
                                cand_tx.as_bytes(),
                                &enroll_sig_bytes,
                            ) {
                                enroll_sig_verified = true;
                                break;
                            }
                        }
                        if enroll_sig_verified {
                            break;
                        }
                    }
                    if !enroll_sig_verified {
                        return Err(
                            "Apple App Attest biometric_enrollment_signature_hex failed P-256 ECDSA-SHA256 verification under biometric_pubkey_hex"
                                .to_string(),
                        );
                    }
                }

                let root_p256 = match anchor.public_key {
                    X509SubjectPublicKey::EcP256(pk) => Some(pk),
                    _ => None,
                };
                if let Some(ref rpk) = root_p256 {
                    if ct_eq(rpk, &bio_uncompressed) {
                        return Err(
                            "self-signed biometric key matching App Attest root key rejected"
                                .to_string(),
                        );
                    }
                }
                let serials = chain.iter().map(|c| c.serial_hex_normalized.clone()).collect();
                Ok(VerifiedPlatformAttestation {
                    attestation_format: ATTESTATION_FORMAT_APPLE_APP_ATTEST_CBOR_V1,
                    canonical_provenance: canonical_prov,
                    hardware_attested: anchor_is_trusted_root,
                    biometric_p256_uncompressed: bio_uncompressed,
                    root_p256_uncompressed: root_p256,
                    root_spki_sha256: sha256_bytes(&anchor.spki_raw),
                    chain_serials_hex: serials,
                    app_attest_cred_p256: Some(cred_p256),
                    app_attest_rp_id_hash: Some(rp_id_hash_arr),
                })
            }
            other => Err(format!(
                "unsupported biometric attestation_format '{other}' (expected '{ATTESTATION_FORMAT_P256_ROOT_TRANSCRIPT_V1}', '{ATTESTATION_FORMAT_ANDROID_KEY_X509_V1}', or '{ATTESTATION_FORMAT_APPLE_APP_ATTEST_CBOR_V1}')"
            )),
        }
    }

    fn resolve_canonical_selfware_apple_rp_id_hash(&self) -> Option<[u8; 32]> {
        let candidate_app_id = self
            .app_attest_app_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                let raw_cd = self.app_attest_client_data_json.as_deref()?;
                let cd_json: serde_json::Value = serde_json::from_str(raw_cd).ok()?;
                cd_json
                    .get("app_id")
                    .or_else(|| cd_json.get("app_attest_app_id"))
                    .and_then(serde_json::Value::as_str)
                    .map(|s| s.trim().to_string())
            })?;
        let valid_app_id = validate_apple_app_id(&candidate_app_id).ok()?;
        let (_team_id, bundle_id) = valid_app_id.split_once('.')?;
        if bundle_id != CANONICAL_SELFWARE_BUNDLE_ID {
            return None;
        }
        Some(sha256_bytes(valid_app_id.as_bytes()))
    }

    /// Cryptographically verify this hardware biometric attestation proof against explicit
    /// enrolled root anchors (`require_enrolled_root = true` enforced fail-closed).
    pub fn verify_platform_for_device_with_enrolled_roots(
        &self,
        device_id: &str,
        platform: &str,
        trusted_roots_p256: &[[u8; 65]],
        trusted_roots_spki_sha256: &[[u8; 32]],
        expected_apple_rp_id_hash: Option<[u8; 32]>,
    ) -> Result<VerifiedPlatformAttestation, String> {
        let empty_revoked = BTreeSet::new();
        let resolved_rp = if platform.trim().eq_ignore_ascii_case("ios") {
            expected_apple_rp_id_hash.or_else(|| self.resolve_canonical_selfware_apple_rp_id_hash())
        } else {
            expected_apple_rp_id_hash
        };
        let expected_pkg = if matches!(
            platform.trim().to_ascii_lowercase().as_str(),
            "android" | "seeker"
        ) {
            Some(CANONICAL_SELFWARE_BUNDLE_ID)
        } else {
            None
        };
        let policy = AttestationVerificationPolicy {
            now_unix_secs: current_unix_secs(),
            trusted_roots_p256,
            trusted_roots_spki_sha256,
            trusted_root_certs_der: &[],
            require_enrolled_root: true,
            revoked_serials: &empty_revoked,
            expected_apple_rp_id_hash: resolved_rp,
            expected_android_package_name: expected_pkg,
        };
        self.verify_for_device_with_policy(device_id, platform, &policy)
    }

    /// Cryptographically verify this hardware biometric attestation proof for `(device_id, platform)`
    /// against pinned platform roots plus any enrolled roots, returning [`VerifiedPlatformAttestation`]
    /// with `hardware_attested == true` ONLY when the chain terminates at an enrolled/pinned root
    /// (`false` when structurally valid native X.509/CBOR awaits desktop root verification).
    pub fn verify_platform_for_device_allowing_pending_desktop_root(
        &self,
        device_id: &str,
        platform: &str,
        extra_roots_p256: &[[u8; 65]],
        extra_roots_spki_sha256: &[[u8; 32]],
    ) -> Result<VerifiedPlatformAttestation, String> {
        let mut combined_spki = default_platform_trusted_roots_spki_sha256(platform);
        for extra in extra_roots_spki_sha256 {
            if !combined_spki.iter().any(|r| ct_eq(r, extra)) {
                combined_spki.push(*extra);
            }
        }
        let empty_revoked = BTreeSet::new();
        let resolved_rp = if platform.trim().eq_ignore_ascii_case("ios") {
            self.resolve_canonical_selfware_apple_rp_id_hash()
        } else {
            None
        };
        let expected_pkg = if matches!(
            platform.trim().to_ascii_lowercase().as_str(),
            "android" | "seeker"
        ) {
            Some(CANONICAL_SELFWARE_BUNDLE_ID)
        } else {
            None
        };
        let policy = AttestationVerificationPolicy {
            now_unix_secs: current_unix_secs(),
            trusted_roots_p256: extra_roots_p256,
            trusted_roots_spki_sha256: &combined_spki,
            trusted_root_certs_der: &[],
            require_enrolled_root: false,
            revoked_serials: &empty_revoked,
            expected_apple_rp_id_hash: resolved_rp,
            expected_android_package_name: expected_pkg,
        };
        self.verify_for_device_with_policy(device_id, platform, &policy)
    }

    /// Cryptographically verify this hardware biometric attestation proof for `(device_id, platform)`
    /// enforcing pinned platform hardware attestation roots (`require_enrolled_root = true`) and
    /// canonical Selfware RP-ID / package bindings, returning [`VerifiedPlatformAttestation`].
    pub fn verify_platform_for_device(
        &self,
        device_id: &str,
        platform: &str,
    ) -> Result<VerifiedPlatformAttestation, String> {
        let platform_roots = default_platform_trusted_roots_spki_sha256(platform);
        self.verify_platform_for_device_with_enrolled_roots(
            device_id,
            platform,
            &[],
            &platform_roots,
            None,
        )
    }

    /// Cryptographically verify this hardware biometric attestation proof for `(device_id, platform)`,
    /// returning the normalized `65`-byte uncompressed biometric P-256 public key and root identifier
    /// (`65`-byte uncompressed P-256 root point for P-256 roots, or `0x00 || root_spki_sha256 || root_spki_sha256`
    /// for P-384 / RSA X.509 roots).
    pub fn verify_for_device(
        &self,
        device_id: &str,
        platform: &str,
    ) -> Result<([u8; 65], [u8; 65]), String> {
        let verified = self.verify_platform_for_device(device_id, platform)?;
        let root_repr = match verified.root_p256_uncompressed {
            Some(pk65) => pk65,
            None => {
                let mut tagged = [0u8; 65];
                tagged[0] = 0x00;
                tagged[1..33].copy_from_slice(&verified.root_spki_sha256);
                tagged[33..65].copy_from_slice(&verified.root_spki_sha256);
                tagged
            }
        };
        Ok((verified.biometric_p256_uncompressed, root_repr))
    }
}

fn percent_encode_query_component(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len() + 16);
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0f) as usize] as char);
        }
    }
    out
}

fn percent_decode_query_component(raw: &str) -> Result<String, MeshCryptoError> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return Err(MeshCryptoError::InvalidPairingUri {
                    reason: "truncated percent-escape in query value".to_string(),
                });
            }
            let hi = decode_hex_nibble(bytes[i + 1], i + 1).map_err(|_| {
                MeshCryptoError::InvalidPairingUri {
                    reason: "invalid hex digit in percent-escape".to_string(),
                }
            })?;
            let lo = decode_hex_nibble(bytes[i + 2], i + 2).map_err(|_| {
                MeshCryptoError::InvalidPairingUri {
                    reason: "invalid hex digit in percent-escape".to_string(),
                }
            })?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| MeshCryptoError::InvalidPairingUri {
        reason: "percent-decoded query component is not valid UTF-8".to_string(),
    })
}

fn validate_pairing_endpoint_url(raw_ep: &str) -> Result<String, MeshCryptoError> {
    let ep = raw_ep.trim();
    if ep.is_empty()
        || ep
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return Err(MeshCryptoError::InvalidPairingUri {
            reason: "endpoint URL is empty or contains unsafe control/whitespace characters"
                .to_string(),
        });
    }
    let Some((scheme, rest)) = ep.split_once("://") else {
        return Err(MeshCryptoError::InvalidPairingUri {
            reason: "endpoint URL missing scheme".to_string(),
        });
    };
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return Err(MeshCryptoError::InvalidPairingUri {
            reason: "endpoint URL scheme must be http or https".to_string(),
        });
    }
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() || authority.contains('@') {
        return Err(MeshCryptoError::InvalidPairingUri {
            reason: "endpoint URL authority is empty or contains forbidden credentials".to_string(),
        });
    }
    Ok(ep.trim_end_matches('/').to_string())
}

/// Parsed and validated `selfware://mesh/pair?v=1&ep=...&pk=...&sec=...&fp=...` QR/pairing URI.
#[derive(Clone)]
pub struct MeshPairingUri {
    /// Protocol version (`1`).
    pub version: u32,
    /// Desktop node base HTTP(S) endpoint URL (without trailing slash).
    pub endpoint: String,
    /// Pinned 32-byte Ed25519 public key of the desktop mesh hub.
    pub public_key: [u8; 32],
    /// Shared pairing secret (`16..=64` bytes, zeroized on drop) for `HMAC-SHA256` + `TOTP`.
    secret: Zeroizing<Vec<u8>>,
    /// Lowercase hexadecimal node/key fingerprint (`8..=32` bytes = `16..=64` hex chars).
    pub fingerprint: String,
}

impl fmt::Debug for MeshPairingUri {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MeshPairingUri")
            .field("version", &self.version)
            .field("endpoint", &self.endpoint)
            .field("public_key_hex", &self.public_key_hex())
            .field("secret", &"<redacted-zeroizing-secret>")
            .field("fingerprint", &self.fingerprint)
            .finish()
    }
}

impl PartialEq for MeshPairingUri {
    fn eq(&self, other: &Self) -> bool {
        self.version == other.version
            && self.endpoint == other.endpoint
            && ct_eq(&self.public_key, &other.public_key)
            && ct_eq(&self.secret, &other.secret)
            && self.fingerprint == other.fingerprint
    }
}

impl Eq for MeshPairingUri {}

impl MeshPairingUri {
    /// Construct a validated v1 pairing URI computing `fp` as `SHA-256(public_key)`.
    pub fn new(
        endpoint: impl Into<String>,
        public_key: [u8; 32],
        secret: [u8; 32],
    ) -> Result<Self, MeshCryptoError> {
        let fp = ed25519_fingerprint_hex(&public_key);
        let sec_vec = secret.to_vec();
        Self::with_fingerprint(endpoint, public_key, sec_vec, fp)
    }

    /// Construct a validated v1 pairing URI with an explicit hexadecimal `fingerprint`.
    pub fn with_fingerprint(
        endpoint: impl Into<String>,
        public_key: [u8; 32],
        secret: Vec<u8>,
        fingerprint: impl Into<String>,
    ) -> Result<Self, MeshCryptoError> {
        let secret = Zeroizing::new(secret);
        let endpoint = validate_pairing_endpoint_url(&endpoint.into())?;
        if !is_valid_ed25519_public_key(&public_key) {
            return Err(MeshCryptoError::InvalidPairingUri {
                reason: "desktop Ed25519 public key is non-canonical or small-order".to_string(),
            });
        }
        if !(16..=64).contains(&secret.len()) || secret.iter().all(|&b| b == 0) {
            return Err(MeshCryptoError::InvalidPairingUri {
                reason: "pairing secret must be 16..=64 non-zero bytes".to_string(),
            });
        }
        let fp_bytes =
            hex_decode(&fingerprint.into()).map_err(|_| MeshCryptoError::InvalidPairingUri {
                reason: "fingerprint must be valid even-length hexadecimal".to_string(),
            })?;
        if !(8..=32).contains(&fp_bytes.len()) {
            return Err(MeshCryptoError::InvalidPairingUri {
                reason: "fingerprint must decode to 8..=32 bytes".to_string(),
            });
        }
        Ok(Self {
            version: MESH_PAIRING_URI_VERSION,
            endpoint,
            public_key,
            secret,
            fingerprint: hex_encode(&fp_bytes),
        })
    }

    /// Parse and validate a `selfware://mesh/pair?v=1&ep=...&pk=...&sec=...&fp=...` URI.
    pub fn parse(raw: &str) -> Result<Self, MeshCryptoError> {
        let trimmed = raw.trim();
        let Some(query) = trimmed.strip_prefix(MESH_PAIRING_URI_PREFIX) else {
            return Err(MeshCryptoError::InvalidPairingUri {
                reason: "URI must start with selfware://mesh/pair?".to_string(),
            });
        };
        if query.contains('#') {
            return Err(MeshCryptoError::InvalidPairingUri {
                reason: "URI fragments are forbidden in mesh pairing links".to_string(),
            });
        }

        let mut v_opt: Option<&str> = None;
        let mut ep_opt: Option<String> = None;
        let mut pk_opt: Option<&str> = None;
        let mut sec_opt: Option<&str> = None;
        let mut fp_opt: Option<&str> = None;

        for pair in query.split('&') {
            if pair.is_empty() {
                continue;
            }
            let Some((key, val)) = pair.split_once('=') else {
                return Err(MeshCryptoError::InvalidPairingUri {
                    reason: "malformed query parameter without '='".to_string(),
                });
            };
            match key {
                "v" if v_opt.is_none() => v_opt = Some(val),
                "ep" if ep_opt.is_none() => ep_opt = Some(percent_decode_query_component(val)?),
                "pk" if pk_opt.is_none() => pk_opt = Some(val),
                "sec" if sec_opt.is_none() => sec_opt = Some(val),
                "fp" if fp_opt.is_none() => fp_opt = Some(val),
                "v" | "ep" | "pk" | "sec" | "fp" => {
                    return Err(MeshCryptoError::InvalidPairingUri {
                        reason: format!("duplicate query parameter '{key}'"),
                    });
                }
                _ => {
                    return Err(MeshCryptoError::InvalidPairingUri {
                        reason: format!("unrecognized query parameter '{key}'"),
                    });
                }
            }
        }

        if v_opt != Some("1") {
            return Err(MeshCryptoError::InvalidPairingUri {
                reason: "unsupported or missing protocol version (expected v=1)".to_string(),
            });
        }
        let endpoint = ep_opt.ok_or_else(|| MeshCryptoError::InvalidPairingUri {
            reason: "missing 'ep' parameter".to_string(),
        })?;
        let pk_raw = pk_opt.ok_or_else(|| MeshCryptoError::InvalidPairingUri {
            reason: "missing 'pk' parameter".to_string(),
        })?;
        let sec_raw = sec_opt.ok_or_else(|| MeshCryptoError::InvalidPairingUri {
            reason: "missing 'sec' parameter".to_string(),
        })?;
        let fp_raw = fp_opt.ok_or_else(|| MeshCryptoError::InvalidPairingUri {
            reason: "missing 'fp' parameter".to_string(),
        })?;

        let public_key =
            hex_decode_exact::<32>(pk_raw).map_err(|_| MeshCryptoError::InvalidPairingUri {
                reason: "invalid 32-byte hexadecimal 'pk' public key".to_string(),
            })?;
        let secret = hex_decode(sec_raw).map_err(|_| MeshCryptoError::InvalidPairingUri {
            reason: "invalid hexadecimal 'sec' secret".to_string(),
        })?;
        Self::with_fingerprint(endpoint, public_key, secret, fp_raw)
    }
}

impl MeshPairingUri {
    /// Return the zeroized shared pairing secret slice.
    pub fn secret(&self) -> &[u8] {
        &self.secret
    }

    /// Return the 64-character lowercase hexadecimal desktop Ed25519 public key.
    pub fn public_key_hex(&self) -> String {
        hex_encode(&self.public_key)
    }

    /// Return `true` when `self.fingerprint` matches `SHA-256(self.public_key)` (or prefix).
    pub fn verify_pubkey_fingerprint(&self) -> bool {
        let full = ed25519_fingerprint_hex(&self.public_key);
        full.len() >= self.fingerprint.len()
            && ct_eq(
                &full.as_bytes()[..self.fingerprint.len()],
                self.fingerprint.as_bytes(),
            )
    }

    /// Format this pairing URI into a `Zeroizing<String>` wiped on drop.
    pub fn format_zeroizing_uri(&self) -> Zeroizing<String> {
        let ep_enc = percent_encode_query_component(&self.endpoint);
        let pk_hex = self.public_key_hex();
        let sec_hex = Zeroizing::new(hex_encode(&self.secret));
        Zeroizing::new(format!(
            "{MESH_PAIRING_URI_PREFIX}v={}&ep={ep_enc}&pk={pk_hex}&sec={}&fp={}",
            self.version, *sec_hex, self.fingerprint
        ))
    }

    /// Format this pairing URI as a canonical `selfware://mesh/pair?v=1&...` string.
    pub fn format_uri(&self) -> String {
        self.format_zeroizing_uri().as_str().to_string()
    }

    /// Alias for [`Self::format_uri`].
    pub fn to_uri_string(&self) -> String {
        self.format_uri()
    }
}

impl std::str::FromStr for MeshPairingUri {
    type Err = MeshCryptoError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn rfc_4231_hmac_sha256_short_and_long_keys() {
        // RFC 4231 Test Case 1: 20-byte key 0x0b..0b, "Hi There"
        let key1 = [0x0bu8; 20];
        let mac1 = hmac_sha256(&key1, b"Hi There");
        assert_eq!(
            hex_encode(&mac1),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );

        // RFC 4231 Test Case 2: key = "Jefe"
        let mac2 = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        assert_eq!(
            hex_encode(&mac2),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );

        // RFC 4231 Test Case 6: 131-byte key (> 64-byte block size)
        let key6 = [0xaau8; 131];
        let mac6 = hmac_sha256(
            &key6,
            b"Test Using Larger Than Block-Size Key - Hash Key First",
        );
        assert_eq!(
            hex_encode(&mac6),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    #[test]
    fn rfc_6238_totp_sha256_6digit_and_skew_window() {
        let secret = b"12345678901234567890123456789012";
        assert_eq!(totp_6digit(secret, 59_000, 30), "119246");
        assert_eq!(totp_6digit(secret, 1_111_111_109_000, 30), "084774");
        assert_eq!(totp_6digit(secret, 1_234_567_890_000, 30), "819424");
        assert_eq!(totp_6digit(secret, 2_000_000_000_000, 30), "698825");

        // Exact step match (counter = 41152263) and ±1 step skew match.
        assert_eq!(
            verify_totp_window(secret, "819424", 1_234_567_890_000, 30, 1),
            Some(41_152_263)
        );
        assert_eq!(
            verify_totp_window(secret, "819424", 1_234_567_920_000, 30, 1),
            Some(41_152_263)
        );
        // Outside ±1 step window fails closed.
        assert_eq!(
            verify_totp_window(secret, "819424", 1_234_567_960_000, 30, 1),
            None
        );
        assert_eq!(verify_totp_window(secret, "12345a", 59_000, 30, 1), None);
    }

    #[test]
    fn rfc_8032_section_7_1_test_vectors_1_2_and_3() {
        // RFC 8032 §7.1 TEST 1 (empty message)
        let sk1 = hex_decode_exact::<32>(
            "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60",
        )
        .expect("sk1");
        let pk1 = ed25519_public_key(&sk1);
        assert_eq!(
            hex_encode(&pk1),
            "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a"
        );
        let sig1 = ed25519_sign(&sk1, b"");
        assert_eq!(
            hex_encode(&sig1),
            "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b"
        );
        assert!(ed25519_verify(&pk1, b"", &sig1));
        assert!(!ed25519_verify(&pk1, b"x", &sig1));

        // RFC 8032 §7.1 TEST 2 (1-byte message 0x72)
        let sk2 = hex_decode_exact::<32>(
            "4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb",
        )
        .expect("sk2");
        let pk2 = ed25519_public_key(&sk2);
        assert_eq!(
            hex_encode(&pk2),
            "3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c"
        );
        let sig2 = ed25519_sign(&sk2, &[0x72]);
        assert_eq!(
            hex_encode(&sig2),
            "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00"
        );
        assert!(ed25519_verify(&pk2, &[0x72], &sig2));

        // RFC 8032 §7.1 TEST 3 (2-byte message 0xaf82)
        let sk3 = hex_decode_exact::<32>(
            "c5aa8df43f9f837bedb7442f31dcb7b166d38535076f094b85ce3a2e0b4458f7",
        )
        .expect("sk3");
        let pk3 = ed25519_public_key(&sk3);
        assert_eq!(
            hex_encode(&pk3),
            "fc51cd8e6218a1a38da47ed00230f0580816ed13ba3303ac5deb911548908025"
        );
        let sig3 = ed25519_sign(&sk3, &[0xaf, 0x82]);
        assert_eq!(
            hex_encode(&sig3),
            "6291d657deec24024827e69c3abe01a30ce548a284743a445e3680d7db5ac3ac18ff9b538d16f290ae67f760984dc6594a7c15e9716ed28dc027beceea1ec40a"
        );
        assert!(ed25519_verify(&pk3, &[0xaf, 0x82], &sig3));
    }

    #[test]
    fn ed25519_rejects_malleable_scalar_noncanonical_field_and_low_order_key() {
        let sk = [0x42u8; 32];
        let pk = ed25519_public_key(&sk);
        let sig = ed25519_sign(&sk, b"sovereign-mesh");
        assert!(ed25519_verify(&pk, b"sovereign-mesh", &sig));

        // Non-canonical S >= L (set top byte of S to 0xff).
        let mut high_s = sig;
        high_s[63] = 0xff;
        assert!(!ed25519_verify(&pk, b"sovereign-mesh", &high_s));

        // Identity point y = 1 (small-order torsion point) must be rejected as a public key.
        let mut identity_pk = [0u8; 32];
        identity_pk[0] = 1;
        assert!(!is_valid_ed25519_public_key(&identity_pk));
        assert!(!ed25519_verify(&identity_pk, b"sovereign-mesh", &sig));

        // Non-canonical field element y = p = 2^255 - 19 must be rejected.
        let mut non_canon_y = [0xffu8; 32];
        non_canon_y[0] = 0xed;
        non_canon_y[31] = 0x7f;
        assert!(!is_valid_ed25519_public_key(&non_canon_y));
    }

    #[test]
    fn mesh_pairing_uri_roundtrip_redaction_and_strict_rejection() {
        let pk = ed25519_public_key(&[0x11u8; 32]);
        let secret = [0xa5u8; 32];
        let uri = MeshPairingUri::new("http://192.168.1.42:8888/", pk, secret).expect("build uri");
        assert!(uri.verify_pubkey_fingerprint());

        let formatted = uri.format_uri();
        assert!(formatted.starts_with("selfware://mesh/pair?v=1&ep="));
        let parsed = MeshPairingUri::parse(&formatted).expect("parse uri");
        assert_eq!(parsed, uri);
        assert_eq!(parsed.endpoint, "http://192.168.1.42:8888");
        assert!(!format!("{parsed:?}").contains(&hex_encode(&secret)));

        // Reject duplicate params, FTP scheme, embedded userinfo, and low-order pk.
        assert!(MeshPairingUri::parse(&format!("{formatted}&v=1")).is_err());
        assert!(MeshPairingUri::new("ftp://192.168.1.42:8888", pk, secret).is_err());
        assert!(MeshPairingUri::new("http://user:pass@192.168.1.42:8888", pk, secret).is_err());
        let mut bad_pk = [0u8; 32];
        bad_pk[0] = 1;
        assert!(MeshPairingUri::new("http://192.168.1.42:8888", bad_pk, secret).is_err());
    }

    #[test]
    fn rfc_6979_a2_5_nist_p256_ecdsa_sha256_vectors_and_hardware_attestation_proof() {
        // Official RFC 6979 Appendix A.2.5 NIST P-256 + SHA-256 test vectors
        let sk = hex_decode_exact::<32>(
            "C9AFA9D845BA75166B5C215767B1D6934E50C3DB36E89B127B8A622B120F6721",
        )
        .expect("rfc6979 sk");
        let expected_ux = "60fed4ba255a9d31c961eb74c6356d68c049b8923b61fa6ce669622e60f29fb6";
        let expected_uy = "7903fe1008b8bc99a41ae9e95628bc64f2f1b20c2d7e9f5177a3c294d4462299";

        let pk_uncomp = p256_public_key_uncompressed(&sk).expect("uncompressed pubkey");
        assert_eq!(
            hex_encode(&pk_uncomp),
            format!("04{expected_ux}{expected_uy}")
        );
        let pk_comp = p256_public_key_compressed(&sk).expect("compressed pubkey");
        assert_eq!(
            p256_normalize_uncompressed_pubkey(&pk_comp),
            Some(pk_uncomp)
        );

        // Vector 1: message = "sample"
        let sig_sample = p256_sign_sha256_rfc6979(&sk, b"sample").expect("sign sample");
        assert_eq!(
            hex_encode(&sig_sample),
            "efd48b2aacb6a8fd1140dd9cd45e81d69d2c877b56aaf991c34d0ea84eaf3716f7cb1c942d657c41d436c7a1b6e29f65f3e900dbb9aff4064dc4ab2f843acda8"
        );
        assert!(p256_verify_sha256(&pk_uncomp, b"sample", &sig_sample));
        assert!(p256_verify_sha256(&pk_comp, b"sample", &sig_sample));
        let der_sample = p256_encode_der_signature(&sig_sample);
        assert!(p256_verify_sha256(&pk_uncomp, b"sample", &der_sample));
        assert!(p256_verify_sha256(&pk_comp, b"sample", &der_sample));
        assert!(!p256_verify_sha256(&pk_uncomp, b"tampered", &der_sample));

        // Vector 2: message = "test"
        let sig_test = p256_sign_sha256_rfc6979(&sk, b"test").expect("sign test");
        assert_eq!(
            hex_encode(&sig_test),
            "f1abb023518351cd71d881567b1ea663ed3efcf6c5132b354f28d3b0b7d38367019f4113742a2b14bd25926b49c649155f267e60d3814b4c0cc84250e46f0083"
        );
        assert!(p256_verify_sha256(&pk_uncomp, b"test", &sig_test));
        let der_test = p256_encode_der_signature(&sig_test);
        assert!(p256_verify_sha256(&pk_comp, b"test", &der_test));

        // Reject off-curve public key, zero r/s, and non-canonical trailing DER bytes.
        let mut off_curve = pk_uncomp;
        off_curve[64] ^= 0x01;
        assert!(!is_valid_p256_public_key(&off_curve));
        assert!(!p256_verify_sha256(&off_curve, b"sample", &sig_sample));
        assert!(!p256_verify_sha256(&pk_uncomp, b"sample", &[0u8; 64]));
        let mut trailing_der = der_sample.clone();
        trailing_der.push(0x00);
        assert!(!p256_verify_sha256(&pk_uncomp, b"sample", &trailing_der));

        // HardwareBiometricAttestationProof positive & negative checks:
        // Mobile platforms ("ios", "android", "seeker") MUST reject `p256_root_transcript_v1`
        // fallback/default, while non-mobile HSM harness platforms can exercise direct root proofs.
        let root_sk = [0x37u8; 32];
        let root_pk = p256_public_key_uncompressed(&root_sk).expect("root pk");
        let bio_pk_hex = hex_encode(&pk_comp);
        let ios_attest_tx =
            build_hardware_biometric_attestation_transcript("iphone-16", "ios", &bio_pk_hex, true);
        let ios_attest_sig = p256_encode_der_signature(
            &p256_sign_sha256_rfc6979(&root_sk, ios_attest_tx.as_bytes()).expect("sign ios attest"),
        );
        let ios_fallback_proof = HardwareBiometricAttestationProof {
            algorithm: BIOMETRIC_ALG_P256_ECDSA_SHA256.to_string(),
            biometric_pubkey_hex: bio_pk_hex.clone(),
            attestation_root_pubkey_hex: hex_encode(&root_pk),
            attestation_cert_signature_hex: hex_encode(&ios_attest_sig),
            key_provenance: "secure_enclave".to_string(),
            hardware_backed: true,
            ..Default::default()
        };
        assert!(
            ios_fallback_proof
                .verify_for_device("iphone-16", "ios")
                .is_err(),
            "iOS must reject p256_root_transcript_v1 fallback"
        );
        assert!(
            ios_fallback_proof
                .verify_for_device("seeker-01", "android")
                .is_err(),
            "Android must reject p256_root_transcript_v1 fallback"
        );
        assert!(
            ios_fallback_proof
                .verify_for_device("seeker-01", "seeker")
                .is_err(),
            "Seeker must reject p256_root_transcript_v1 fallback"
        );

        let attest_tx = build_hardware_biometric_attestation_transcript(
            "hsm-tok-16",
            "linux_hsm",
            &bio_pk_hex,
            true,
        );
        let attest_sig = p256_encode_der_signature(
            &p256_sign_sha256_rfc6979(&root_sk, attest_tx.as_bytes()).expect("sign attest"),
        );
        let proof = HardwareBiometricAttestationProof {
            algorithm: BIOMETRIC_ALG_P256_ECDSA_SHA256.to_string(),
            biometric_pubkey_hex: bio_pk_hex.clone(),
            attestation_root_pubkey_hex: hex_encode(&root_pk),
            attestation_cert_signature_hex: hex_encode(&attest_sig),
            key_provenance: "hardware_tee".to_string(),
            hardware_backed: true,
            ..Default::default()
        };
        // Unenrolled `p256_root_transcript_v1` root MUST fail closed by default (`require_enrolled_root == true`).
        assert!(
            proof.verify_for_device("hsm-tok-16", "linux_hsm").is_err(),
            "unenrolled p256_root_transcript_v1 root must fail closed when require_enrolled_root is enforced"
        );
        // Even if a caller explicitly passes `require_enrolled_root: false` without enrolling `root_pk`,
        // `hardware_attested` MUST remain `false`!
        let empty_revoked = BTreeSet::new();
        let unpinned_policy = AttestationVerificationPolicy {
            now_unix_secs: 1_780_000_000,
            trusted_roots_p256: &[],
            trusted_roots_spki_sha256: &[],
            trusted_root_certs_der: &[],
            require_enrolled_root: false,
            revoked_serials: &empty_revoked,
            expected_apple_rp_id_hash: None,
            expected_android_package_name: None,
        };
        let unpinned_res = proof
            .verify_for_device_with_policy("hsm-tok-16", "linux_hsm", &unpinned_policy)
            .expect("explicit unpinned transcript check");
        assert!(
            !unpinned_res.hardware_attested,
            "unanchored p256_root_transcript_v1 must NEVER report hardware_attested = true"
        );

        // Enrolling `root_pk` succeeds and reports `hardware_attested == true`.
        let verified_hsm = proof
            .verify_platform_for_device_with_enrolled_roots(
                "hsm-tok-16",
                "linux_hsm",
                &[root_pk],
                &[],
                None,
            )
            .expect("enrolled HSM root hardware attestation");
        assert!(verified_hsm.hardware_attested);
        assert_eq!(verified_hsm.biometric_p256_uncompressed, pk_uncomp);
        assert_eq!(verified_hsm.root_p256_uncompressed, Some(root_pk));

        // Wrong device_id, software provenance, or self-signed biometric key must fail closed.
        assert!(proof
            .verify_platform_for_device_with_enrolled_roots(
                "other-phone",
                "linux_hsm",
                &[root_pk],
                &[],
                None,
            )
            .is_err());
        let mut software_proof = proof.clone();
        software_proof.key_provenance = "software_keystore".to_string();
        assert!(software_proof
            .verify_platform_for_device_with_enrolled_roots(
                "hsm-tok-16",
                "linux_hsm",
                &[root_pk],
                &[],
                None,
            )
            .is_err());
    }

    fn test_der_tlv(tag: u8, body: &[u8]) -> Vec<u8> {
        let len = body.len();
        let mut out = Vec::with_capacity(len + 5);
        out.push(tag);
        if len < 128 {
            out.push(len as u8);
        } else if len <= 0xff {
            out.push(0x81);
            out.push(len as u8);
        } else if len <= 0xffff {
            out.push(0x82);
            out.push((len >> 8) as u8);
            out.push((len & 0xff) as u8);
        } else {
            out.push(0x83);
            out.push((len >> 16) as u8);
            out.push(((len >> 8) & 0xff) as u8);
            out.push((len & 0xff) as u8);
        }
        out.extend_from_slice(body);
        out
    }

    fn test_der_uint(be: &[u8]) -> Vec<u8> {
        let first_nz = be.iter().position(|&b| b != 0).unwrap_or(be.len() - 1);
        let stripped = &be[first_nz..];
        let mut body = Vec::with_capacity(stripped.len() + 1);
        if (stripped[0] & 0x80) != 0 {
            body.push(0x00);
        }
        body.extend_from_slice(stripped);
        test_der_tlv(0x02, &body)
    }

    fn test_der_bit_string(bytes: &[u8]) -> Vec<u8> {
        let mut body = Vec::with_capacity(bytes.len() + 1);
        body.push(0x00);
        body.extend_from_slice(bytes);
        test_der_tlv(0x03, &body)
    }

    fn test_der_cn_dn(cn: &str) -> Vec<u8> {
        let mut attr = test_der_tlv(0x06, &[0x55, 0x04, 0x03]);
        attr.extend_from_slice(&test_der_tlv(0x0c, cn.as_bytes()));
        let seq = test_der_tlv(0x30, &attr);
        let set = test_der_tlv(0x31, &seq);
        test_der_tlv(0x30, &set)
    }

    fn test_der_spki_p384(uncomp97: &[u8; 97]) -> Vec<u8> {
        let mut alg = test_der_tlv(0x06, OID_EC_PUBLIC_KEY);
        alg.extend_from_slice(&test_der_tlv(0x06, OID_SECP384R1));
        let mut spki = test_der_tlv(0x30, &alg);
        spki.extend_from_slice(&test_der_bit_string(uncomp97));
        test_der_tlv(0x30, &spki)
    }

    fn test_der_spki_rsa(mod_be: &[u8], exp_be: &[u8]) -> Vec<u8> {
        let mut alg = test_der_tlv(0x06, OID_RSA_ENCRYPTION);
        alg.extend_from_slice(&test_der_tlv(0x05, &[]));
        let mut rsa_pk = test_der_uint(mod_be);
        rsa_pk.extend_from_slice(&test_der_uint(exp_be));
        let rsa_seq = test_der_tlv(0x30, &rsa_pk);
        let mut spki = test_der_tlv(0x30, &alg);
        spki.extend_from_slice(&test_der_bit_string(&rsa_seq));
        test_der_tlv(0x30, &spki)
    }

    fn test_der_basic_constraints_ext(is_ca: bool) -> Vec<u8> {
        let bc = if is_ca {
            test_der_tlv(0x30, &[0x01, 0x01, 0xff])
        } else {
            test_der_tlv(0x30, &[])
        };
        let mut ext = test_der_tlv(0x06, OID_X509_BASIC_CONSTRAINTS);
        ext.extend_from_slice(&[0x01, 0x01, 0xff]);
        ext.extend_from_slice(&test_der_tlv(0x04, &bc));
        test_der_tlv(0x30, &ext)
    }

    fn test_der_high_tag_tlv(tag_bytes: &[u8], body: &[u8]) -> Vec<u8> {
        let len = body.len();
        let mut out = Vec::with_capacity(tag_bytes.len() + len + 4);
        out.extend_from_slice(tag_bytes);
        if len < 128 {
            out.push(len as u8);
        } else if len <= 0xff {
            out.push(0x81);
            out.push(len as u8);
        } else {
            out.push(0x82);
            out.push((len >> 8) as u8);
            out.push((len & 0xff) as u8);
        }
        out.extend_from_slice(body);
        out
    }

    fn test_der_attestation_app_id_tlv(package_name: &str, sig_digest: &[u8]) -> Vec<u8> {
        let mut pkg_info = test_der_tlv(0x04, package_name.as_bytes());
        pkg_info.extend_from_slice(&test_der_uint(&[1]));
        let pkg_seq = test_der_tlv(0x30, &pkg_info);
        let pkgs_set = test_der_tlv(0x31, &pkg_seq);
        let sig_oct = test_der_tlv(0x04, sig_digest);
        let sigs_set = test_der_tlv(0x31, &sig_oct);
        let mut app_id_body = pkgs_set;
        app_id_body.extend_from_slice(&sigs_set);
        let app_id_seq = test_der_tlv(0x30, &app_id_body);
        let outer_oct = test_der_tlv(0x04, &app_id_seq);
        test_der_high_tag_tlv(&[0xbf, 0x85, 0x45], &outer_oct) // [709] ATTESTATION_APPLICATION_ID
    }

    #[allow(clippy::too_many_arguments)]
    fn test_der_android_full_auth_list(
        purposes: &[u8],
        algorithm: Option<u8>,
        digests: &[u8],
        no_auth_required: bool,
        user_auth_type: Option<u8>,
        auth_timeout_secs: Option<u16>,
        origin: Option<u8>,
        app_id_pkg: Option<(&str, &[u8])>,
    ) -> Vec<u8> {
        let mut list = Vec::new();
        if !purposes.is_empty() {
            let mut set_body = Vec::new();
            for &p in purposes {
                set_body.extend_from_slice(&test_der_uint(&[p]));
            }
            let set_tlv = test_der_tlv(0x31, &set_body);
            list.extend_from_slice(&test_der_tlv(0xa1, &set_tlv)); // [1] PURPOSE
        }
        if let Some(alg) = algorithm {
            list.extend_from_slice(&test_der_tlv(0xa2, &test_der_uint(&[alg])));
            // [2] ALGORITHM
        }
        if !digests.is_empty() {
            let mut set_body = Vec::new();
            for &d in digests {
                set_body.extend_from_slice(&test_der_uint(&[d]));
            }
            let set_tlv = test_der_tlv(0x31, &set_body);
            list.extend_from_slice(&test_der_tlv(0xa5, &set_tlv)); // [5] DIGEST
        }
        if no_auth_required {
            list.extend_from_slice(&test_der_high_tag_tlv(&[0xbf, 0x83, 0x77], &[0x05, 0x00]));
        }
        if let Some(auth_t) = user_auth_type {
            list.extend_from_slice(&test_der_high_tag_tlv(
                &[0xbf, 0x83, 0x78],
                &test_der_uint(&[auth_t]),
            ));
        }
        if let Some(timeout) = auth_timeout_secs {
            list.extend_from_slice(&test_der_high_tag_tlv(
                &[0xbf, 0x83, 0x79],
                &test_der_uint(&timeout.to_be_bytes()),
            ));
        }
        if let Some(orig) = origin {
            list.extend_from_slice(&test_der_high_tag_tlv(
                &[0xbf, 0x85, 0x3e],
                &test_der_uint(&[orig]),
            )); // [702] ORIGIN
        }
        if let Some((pkg, sig)) = app_id_pkg {
            list.extend_from_slice(&test_der_attestation_app_id_tlv(pkg, sig));
        }
        list
    }

    fn test_der_android_hw_biometric_auth_list(
        purposes: &[u8],
        no_auth_required: bool,
        user_auth_type: Option<u8>,
        auth_timeout_secs: Option<u16>,
    ) -> Vec<u8> {
        test_der_android_full_auth_list(
            purposes,
            Some(3),
            &[4],
            no_auth_required,
            user_auth_type,
            auth_timeout_secs,
            Some(0),
            Some(("design.selfware.substrate", &[0xa5u8; 32])),
        )
    }

    fn test_der_android_sw_app_id_only_list(package_name: &str) -> Vec<u8> {
        test_der_android_full_auth_list(
            &[],
            None,
            &[],
            false,
            None,
            None,
            None,
            Some((package_name, &[0xa5u8; 32])),
        )
    }

    fn test_der_android_key_desc_ext_with_auth_lists(
        attest_sec_level: u8,
        keymaster_sec_level: u8,
        challenge: &[u8],
        sw_list_body: &[u8],
        hw_list_body: &[u8],
    ) -> Vec<u8> {
        let mut kd = Vec::new();
        kd.extend_from_slice(&test_der_uint(&300u16.to_be_bytes()));
        kd.extend_from_slice(&test_der_tlv(0x0a, &[attest_sec_level]));
        kd.extend_from_slice(&test_der_uint(&300u16.to_be_bytes()));
        kd.extend_from_slice(&test_der_tlv(0x0a, &[keymaster_sec_level]));
        kd.extend_from_slice(&test_der_tlv(0x04, challenge));
        kd.extend_from_slice(&test_der_tlv(0x04, &[]));
        kd.extend_from_slice(&test_der_tlv(0x30, sw_list_body));
        kd.extend_from_slice(&test_der_tlv(0x30, hw_list_body));
        let kd_seq = test_der_tlv(0x30, &kd);
        let mut ext = test_der_tlv(0x06, OID_ANDROID_KEY_ATTESTATION);
        ext.extend_from_slice(&test_der_tlv(0x04, &kd_seq));
        test_der_tlv(0x30, &ext)
    }

    fn test_der_android_key_desc_ext(
        attest_sec_level: u8,
        keymaster_sec_level: u8,
        challenge: &[u8],
    ) -> Vec<u8> {
        let sw_list = test_der_android_sw_app_id_only_list("design.selfware.substrate");
        let hw_list = test_der_android_full_auth_list(
            &[2, 3],
            Some(3),
            &[4],
            false,
            Some(2),
            Some(0),
            Some(0),
            None,
        );
        test_der_android_key_desc_ext_with_auth_lists(
            attest_sec_level,
            keymaster_sec_level,
            challenge,
            &sw_list,
            &hw_list,
        )
    }

    fn test_der_apple_nonce_ext(nonce32: &[u8; 32]) -> Vec<u8> {
        let oct = test_der_tlv(0x04, nonce32);
        let ctx1 = test_der_tlv(0xa1, &oct);
        let seq = test_der_tlv(0x30, &ctx1);
        let mut ext = test_der_tlv(0x06, OID_APPLE_APP_ATTEST_NONCE);
        ext.extend_from_slice(&test_der_tlv(0x04, &seq));
        test_der_tlv(0x30, &ext)
    }

    enum TestCertSigner<'a> {
        P256(&'a [u8; 32]),
        P384(&'a [u8; 48]),
        RsaMersenne(&'a TestMersenneRsaKey),
    }

    #[allow(clippy::too_many_arguments)]
    fn test_build_x509_cert_der(
        serial_be: &[u8],
        issuer_cn: &str,
        subject_cn: &str,
        not_before_gen: &str,
        not_after_gen: &str,
        subject_spki_der: &[u8],
        extensions_der: &[Vec<u8>],
        signer: TestCertSigner<'_>,
    ) -> Vec<u8> {
        let sig_oid: &[u8] = match signer {
            TestCertSigner::P256(_) => OID_ECDSA_WITH_SHA256,
            TestCertSigner::P384(_) => OID_ECDSA_WITH_SHA384,
            TestCertSigner::RsaMersenne(_) => OID_SHA256_WITH_RSA,
        };
        let mut alg_body = test_der_tlv(0x06, sig_oid);
        if matches!(signer, TestCertSigner::RsaMersenne(_)) {
            alg_body.extend_from_slice(&test_der_tlv(0x05, &[]));
        }
        let sig_alg_seq = test_der_tlv(0x30, &alg_body);

        let mut tbs_body = Vec::new();
        tbs_body.extend_from_slice(&test_der_tlv(0xa0, &test_der_uint(&[2])));
        tbs_body.extend_from_slice(&test_der_uint(serial_be));
        tbs_body.extend_from_slice(&sig_alg_seq);
        tbs_body.extend_from_slice(&test_der_cn_dn(issuer_cn));
        let mut validity = test_der_tlv(0x18, not_before_gen.as_bytes());
        validity.extend_from_slice(&test_der_tlv(0x18, not_after_gen.as_bytes()));
        tbs_body.extend_from_slice(&test_der_tlv(0x30, &validity));
        tbs_body.extend_from_slice(&test_der_cn_dn(subject_cn));
        tbs_body.extend_from_slice(subject_spki_der);
        if !extensions_der.is_empty() {
            let flat: Vec<u8> = extensions_der.iter().flatten().copied().collect();
            let ext_seq = test_der_tlv(0x30, &flat);
            tbs_body.extend_from_slice(&test_der_tlv(0xa3, &ext_seq));
        }
        let tbs_der = test_der_tlv(0x30, &tbs_body);

        let sig_bytes = match signer {
            TestCertSigner::P256(sk) => {
                let raw = p256_sign_sha256_rfc6979(sk, &tbs_der).expect("p256 sign tbs");
                p256_encode_der_signature(&raw)
            }
            TestCertSigner::P384(sk) => {
                let raw = p384_sign_sha384_deterministic(sk, &tbs_der).expect("p384 sign tbs");
                p384_encode_der_signature(&raw)
            }
            TestCertSigner::RsaMersenne(rsa) => rsa.sign_pkcs1_v15_sha256(&tbs_der),
        };

        let mut cert_body = tbs_der;
        cert_body.extend_from_slice(&sig_alg_seq);
        cert_body.extend_from_slice(&test_der_bit_string(&sig_bytes));
        test_der_tlv(0x30, &cert_body)
    }

    /// Pure-Rust 2407-bit (`301`-byte) multi-prime RSA test key built from three Robinson (1952)
    /// Mersenne primes: `p1 = 2^521 - 1`, `p2 = 2^607 - 1`, `p3 = 2^1279 - 1`, `e = 65537`.
    struct TestMersenneRsaKey {
        n_be: Vec<u8>,
        e_be: Vec<u8>,
        primes: [Vec<u8>; 3],
        d_primes: [Vec<u8>; 3],
    }

    impl TestMersenneRsaKey {
        fn mersenne_be(bits: usize) -> Vec<u8> {
            let byte_len = bits.div_ceil(8);
            let top_bits = bits % 8;
            let mut out = vec![0xffu8; byte_len];
            if top_bits != 0 {
                out[0] = (1u8 << top_bits) - 1;
            }
            out
        }

        fn mul_be(a: &[u8], b: &[u8]) -> Vec<u8> {
            let mut out = vec![0u8; a.len() + b.len()];
            for (ia, &ba) in a.iter().rev().enumerate() {
                let mut carry = 0u16;
                for (ib, &bb) in b.iter().rev().enumerate() {
                    let pos = out.len() - 1 - (ia + ib);
                    let sum = u16::from(out[pos]) + u16::from(ba) * u16::from(bb) + carry;
                    out[pos] = (sum & 0xff) as u8;
                    carry = sum >> 8;
                }
                let pos = out.len() - 1 - (ia + b.len());
                out[pos] = (u16::from(out[pos]) + carry) as u8;
            }
            let nz = out.iter().position(|&x| x != 0).unwrap_or(out.len() - 1);
            out[nz..].to_vec()
        }

        fn add_be(a: &[u8], b: &[u8]) -> Vec<u8> {
            let len = a.len().max(b.len()) + 1;
            let mut out = vec![0u8; len];
            let mut carry = 0u16;
            for i in 0..len {
                let av = if i < a.len() {
                    u16::from(a[a.len() - 1 - i])
                } else {
                    0
                };
                let bv = if i < b.len() {
                    u16::from(b[b.len() - 1 - i])
                } else {
                    0
                };
                let s = av + bv + carry;
                out[len - 1 - i] = (s & 0xff) as u8;
                carry = s >> 8;
            }
            let nz = out.iter().position(|&x| x != 0).unwrap_or(out.len() - 1);
            out[nz..].to_vec()
        }

        fn div_mod_small(a: &[u8], d: u64) -> (Vec<u8>, u64) {
            let mut q = Vec::with_capacity(a.len());
            let mut rem = 0u64;
            for &byte in a {
                let cur = (rem << 8) | u64::from(byte);
                q.push((cur / d) as u8);
                rem = cur % d;
            }
            let nz = q.iter().position(|&x| x != 0).unwrap_or(q.len() - 1);
            (q[nz..].to_vec(), rem)
        }

        fn mod_be(a: &[u8], m: &[u8]) -> Vec<u8> {
            let n_limbs = m.len().div_ceil(8) + 1;
            let m_limbs = biguint_from_be_padded(m, n_limbs);
            let mut rem = vec![0u64; n_limbs];
            for &byte in a {
                for bit_idx in (0..8).rev() {
                    let bit = u64::from((byte >> bit_idx) & 1);
                    let top_carry = rem[n_limbs - 1] >> 63;
                    for k in (1..n_limbs).rev() {
                        rem[k] = (rem[k] << 1) | (rem[k - 1] >> 63);
                    }
                    rem[0] = (rem[0] << 1) | bit;
                    if top_carry != 0 || biguint_ge(&rem, &m_limbs) {
                        biguint_sub_assign(&mut rem, &m_limbs);
                    }
                }
            }
            biguint_to_be_exact(&rem, m.len())
        }

        fn sub_mod_be(a: &[u8], b: &[u8], m: &[u8]) -> Vec<u8> {
            let n_limbs = m.len().div_ceil(8) + 1;
            let mut al = biguint_from_be_padded(&Self::mod_be(a, m), n_limbs);
            let bl = biguint_from_be_padded(&Self::mod_be(b, m), n_limbs);
            let ml = biguint_from_be_padded(m, n_limbs);
            if !biguint_ge(&al, &bl) {
                let mut carry = 0u128;
                for i in 0..n_limbs {
                    let s = u128::from(al[i]) + u128::from(ml[i]) + carry;
                    al[i] = s as u64;
                    carry = s >> 64;
                }
            }
            biguint_sub_assign(&mut al, &bl);
            biguint_to_be_exact(&al, m.len())
        }

        fn inv_exponent_for_mersenne(p_be: &[u8], e: u64) -> Vec<u8> {
            let mut p_minus_1 = p_be.to_vec();
            let last = p_minus_1.len() - 1;
            p_minus_1[last] -= 1;
            let (_, rem) = Self::div_mod_small(&p_minus_1, e);
            let t = (1..e)
                .find(|&cand| (cand * rem + 1) % e == 0)
                .expect("coprime e=65537");
            let t_be = (t as u32).to_be_bytes();
            let num = Self::add_be(&Self::mul_be(&p_minus_1, &t_be), &[1]);
            let (d, r) = Self::div_mod_small(&num, e);
            assert_eq!(r, 0);
            d
        }

        fn generate() -> Self {
            let p1 = Self::mersenne_be(521);
            let p2 = Self::mersenne_be(607);
            let p3 = Self::mersenne_be(1279);
            let n_be = Self::mul_be(&Self::mul_be(&p1, &p2), &p3);
            let d1 = Self::inv_exponent_for_mersenne(&p1, 65537);
            let d2 = Self::inv_exponent_for_mersenne(&p2, 65537);
            let d3 = Self::inv_exponent_for_mersenne(&p3, 65537);
            Self {
                n_be,
                e_be: vec![0x01, 0x00, 0x01],
                primes: [p1, p2, p3],
                d_primes: [d1, d2, d3],
            }
        }

        fn modinv_prime(a: &[u8], p: &[u8]) -> Vec<u8> {
            let mut p_minus_2 = p.to_vec();
            let last = p_minus_2.len() - 1;
            p_minus_2[last] -= 2;
            let a_mod = Self::mod_be(a, p);
            biguint_modpow_be(&a_mod, &p_minus_2, p).expect("modinv prime")
        }

        fn sign_pkcs1_v15_sha256(&self, message: &[u8]) -> Vec<u8> {
            let k = self.n_be.len();
            let digest = sha256_bytes(message);
            let t_len = RSA_DIGEST_INFO_SHA256_PREFIX.len() + digest.len();
            let ps_len = k - t_len - 3;
            let mut em = Vec::with_capacity(k);
            em.push(0x00);
            em.push(0x01);
            em.resize(2 + ps_len, 0xff);
            em.push(0x00);
            em.extend_from_slice(&RSA_DIGEST_INFO_SHA256_PREFIX);
            em.extend_from_slice(&digest);

            // Garner CRT reconstruction across (p1, p2, p3).
            let mut s_parts: Vec<Vec<u8>> = Vec::with_capacity(3);
            for i in 0..3 {
                let m_i = Self::mod_be(&em, &self.primes[i]);
                let s_i = if m_i.iter().all(|&b| b == 0) {
                    vec![0u8; self.primes[i].len()]
                } else {
                    biguint_modpow_be(&m_i, &self.d_primes[i], &self.primes[i]).expect("crt pow")
                };
                s_parts.push(s_i);
            }
            let p1 = &self.primes[0];
            let p2 = &self.primes[1];
            let p3 = &self.primes[2];

            // x12 = s1 + p1 * ((s2 - s1) * p1^{-1} mod p2)
            let p1_inv_p2 = Self::modinv_prime(p1, p2);
            let diff12 = Self::sub_mod_be(&s_parts[1], &s_parts[0], p2);
            let h12 = Self::mod_be(&Self::mul_be(&diff12, &p1_inv_p2), p2);
            let x12 = Self::add_be(&s_parts[0], &Self::mul_be(p1, &h12));

            // x123 = x12 + (p1*p2) * ((s3 - x12) * (p1*p2)^{-1} mod p3)
            let p12 = Self::mul_be(p1, p2);
            let p12_inv_p3 = Self::modinv_prime(&p12, p3);
            let diff3 = Self::sub_mod_be(&s_parts[2], &x12, p3);
            let h3 = Self::mod_be(&Self::mul_be(&diff3, &p12_inv_p3), p3);
            let x123 = Self::add_be(&x12, &Self::mul_be(&p12, &h3));

            let mut padded = vec![0u8; k];
            assert!(x123.len() <= k);
            padded[k - x123.len()..].copy_from_slice(&x123);
            padded
        }
    }

    fn test_cbor_head(major: u8, len: usize) -> Vec<u8> {
        if len < 24 {
            vec![(major << 5) | (len as u8)]
        } else if len <= 0xff {
            vec![(major << 5) | 24, len as u8]
        } else if len <= 0xffff {
            vec![(major << 5) | 25, (len >> 8) as u8, (len & 0xff) as u8]
        } else {
            vec![
                (major << 5) | 26,
                (len >> 24) as u8,
                ((len >> 16) & 0xff) as u8,
                ((len >> 8) & 0xff) as u8,
                (len & 0xff) as u8,
            ]
        }
    }

    fn test_cbor_text(s: &str) -> Vec<u8> {
        let mut v = test_cbor_head(3, s.len());
        v.extend_from_slice(s.as_bytes());
        v
    }

    fn test_cbor_bytes(b: &[u8]) -> Vec<u8> {
        let mut v = test_cbor_head(2, b.len());
        v.extend_from_slice(b);
        v
    }

    fn test_cbor_int(val: i64) -> Vec<u8> {
        if val >= 0 {
            test_cbor_head(0, val as usize)
        } else {
            let n = (-1i64 - val) as usize;
            test_cbor_head(1, n)
        }
    }

    fn test_cbor_cose_p256_key(cred_pk_uncompressed: &[u8; 65]) -> Vec<u8> {
        assert_eq!(cred_pk_uncompressed[0], 0x04);
        let mut out = test_cbor_head(5, 5);
        out.extend_from_slice(&test_cbor_int(1));
        out.extend_from_slice(&test_cbor_int(2));
        out.extend_from_slice(&test_cbor_int(3));
        out.extend_from_slice(&test_cbor_int(-7));
        out.extend_from_slice(&test_cbor_int(-1));
        out.extend_from_slice(&test_cbor_int(1));
        out.extend_from_slice(&test_cbor_int(-2));
        out.extend_from_slice(&test_cbor_bytes(&cred_pk_uncompressed[1..33]));
        out.extend_from_slice(&test_cbor_int(-3));
        out.extend_from_slice(&test_cbor_bytes(&cred_pk_uncompressed[33..65]));
        out
    }

    fn test_der_cms_receipt_bytes() -> Vec<u8> {
        test_der_tlv(0x30, b"apple-cms-signed-receipt-v1")
    }

    pub(crate) fn test_make_android_strongbox_attestation_proof(
        device_id: &str,
        platform: &str,
        bio_sk: &[u8; 32],
    ) -> HardwareBiometricAttestationProof {
        let root_sk = [0x31u8; 32];
        let root_pk = p256_public_key_uncompressed(&root_sk).expect("android root pk");
        let root_spki = p256_spki_der_from_uncompressed(&root_pk);
        let root_cert = test_build_x509_cert_der(
            &[0x10, 0x01],
            "Google Hardware Attestation Root CA",
            "Google Hardware Attestation Root CA",
            "20240101000000Z",
            "20360101000000Z",
            &root_spki,
            &[test_der_basic_constraints_ext(true)],
            TestCertSigner::P256(&root_sk),
        );

        let inter_sk = [0x51u8; 32];
        let inter_pk = p256_public_key_uncompressed(&inter_sk).expect("android inter pk");
        let inter_spki = p256_spki_der_from_uncompressed(&inter_pk);
        let inter_cert = test_build_x509_cert_der(
            &[0x20, 0x02],
            "Google Hardware Attestation Root CA",
            "Android StrongBox Intermediate CA",
            "20240601000000Z",
            "20340601000000Z",
            &inter_spki,
            &[test_der_basic_constraints_ext(true)],
            TestCertSigner::P256(&root_sk),
        );

        let leaf_pk = p256_public_key_uncompressed(bio_sk).expect("android leaf pk");
        let leaf_spki = p256_spki_der_from_uncompressed(&leaf_pk);
        let challenge_nonce_hex = "aabbccddeeff00112233445566778899";
        let pre_keygen_tx = build_android_key_attestation_challenge_transcript(
            device_id,
            platform,
            challenge_nonce_hex,
        );
        let challenge_sha = sha256_bytes(pre_keygen_tx.as_bytes());
        let leaf_cert = test_build_x509_cert_der(
            &[0x30, 0xaa, 0xbb],
            "Android StrongBox Intermediate CA",
            "Android Keystore Leaf",
            "20250101000000Z",
            "20340101000000Z",
            &leaf_spki,
            &[
                test_der_basic_constraints_ext(false),
                test_der_android_key_desc_ext(2, 2, &challenge_sha),
            ],
            TestCertSigner::P256(&inter_sk),
        );

        HardwareBiometricAttestationProof {
            algorithm: BIOMETRIC_ALG_P256_ECDSA_SHA256.to_string(),
            biometric_pubkey_hex: hex_encode(&leaf_pk),
            key_provenance: "strongbox".to_string(),
            hardware_backed: true,
            attestation_format: Some(ATTESTATION_FORMAT_ANDROID_KEY_X509_V1.to_string()),
            x509_chain_der_hex: vec![
                hex_encode(&leaf_cert),
                hex_encode(&inter_cert),
                hex_encode(&root_cert),
            ],
            challenge_nonce_hex: Some(challenge_nonce_hex.to_string()),
            ..Default::default()
        }
    }

    pub(crate) fn test_make_apple_app_attest_proof(
        device_id: &str,
        app_id: &str,
        cred_sk: &[u8; 32],
        bio_sk: &[u8; 32],
    ) -> HardwareBiometricAttestationProof {
        let apple_root_sk = [0x44u8; 48];
        let apple_root_pk = p384_public_key_uncompressed(&apple_root_sk).expect("p384 root pk");
        let apple_root_spki = test_der_spki_p384(&apple_root_pk);
        let apple_root_cert = test_build_x509_cert_der(
            &[0x01, 0x01],
            "Apple App Attest Root CA",
            "Apple App Attest Root CA",
            "20230101000000Z",
            "20380101000000Z",
            &apple_root_spki,
            &[test_der_basic_constraints_ext(true)],
            TestCertSigner::P384(&apple_root_sk),
        );

        let apple_inter_sk = [0x55u8; 48];
        let apple_inter_pk = p384_public_key_uncompressed(&apple_inter_sk).expect("p384 inter pk");
        let apple_inter_spki = test_der_spki_p384(&apple_inter_pk);
        let apple_inter_cert = test_build_x509_cert_der(
            &[0x02, 0x02],
            "Apple App Attest Root CA",
            "Apple App Attest CA 1",
            "20240101000000Z",
            "20350101000000Z",
            &apple_inter_spki,
            &[test_der_basic_constraints_ext(true)],
            TestCertSigner::P384(&apple_root_sk),
        );

        let cred_pk = p256_public_key_uncompressed(cred_sk).expect("cred p256 pk");
        let cred_spki = p256_spki_der_from_uncompressed(&cred_pk);
        let key_id_bytes = sha256_bytes(&cred_pk);
        let key_id_b64 = base64_encode_standard(&key_id_bytes);

        let bio_pk = p256_public_key_uncompressed(bio_sk).expect("se bio p256 pk");
        let bio_pk_hex = hex_encode(&bio_pk);
        let challenge_nonce_hex = "0123456789abcdef0123456789abcdef";
        let key_bind_tx = build_app_attest_key_bind_transcript(
            device_id,
            &hex_encode(&key_id_bytes),
            &bio_pk_hex,
            challenge_nonce_hex,
        );
        let enroll_sig_der = p256_encode_der_signature(
            &p256_sign_sha256_rfc6979(bio_sk, key_bind_tx.as_bytes()).expect("sign key bind"),
        );
        let enroll_sig_hex = hex_encode(&enroll_sig_der);
        let client_data_json = format!(
            "{{\"app_id\":\"{app_id}\",\"biometric_enrollment_signature_hex\":\"{enroll_sig_hex}\",\"biometric_pubkey_hex\":\"{bio_pk_hex}\",\"challenge_nonce_hex\":\"{challenge_nonce_hex}\",\"device_id\":\"{device_id}\",\"platform\":\"ios\"}}"
        );

        let rp_id_hash = sha256_bytes(app_id.as_bytes());
        let cose_key = test_cbor_cose_p256_key(&cred_pk);
        let mut auth_data = Vec::with_capacity(87 + cose_key.len());
        auth_data.extend_from_slice(&rp_id_hash);
        auth_data.push(0x40); // AT flag, ED == 0
        auth_data.extend_from_slice(&0u32.to_be_bytes());
        auth_data.extend_from_slice(b"appattest\0\0\0\0\0\0\0");
        auth_data.extend_from_slice(&32u16.to_be_bytes());
        auth_data.extend_from_slice(&key_id_bytes);
        auth_data.extend_from_slice(&cose_key);

        let client_data_hash = sha256_bytes(client_data_json.as_bytes());
        let mut nonce_input = auth_data.clone();
        nonce_input.extend_from_slice(&client_data_hash);
        let expected_nonce = sha256_bytes(&nonce_input);

        let cred_cert = test_build_x509_cert_der(
            &[0x03, 0x03],
            "Apple App Attest CA 1",
            "Apple App Attest Credential",
            "20250101000000Z",
            "20340101000000Z",
            &cred_spki,
            &[
                test_der_basic_constraints_ext(false),
                test_der_apple_nonce_ext(&expected_nonce),
            ],
            TestCertSigner::P384(&apple_inter_sk),
        );

        let receipt = test_der_cms_receipt_bytes();
        let mut cbor = test_cbor_head(5, 3);
        cbor.extend_from_slice(&test_cbor_text("fmt"));
        cbor.extend_from_slice(&test_cbor_text("apple-appattest"));
        cbor.extend_from_slice(&test_cbor_text("attStmt"));
        cbor.extend_from_slice(&test_cbor_head(5, 2));
        cbor.extend_from_slice(&test_cbor_text("x5c"));
        cbor.extend_from_slice(&test_cbor_head(4, 3));
        cbor.extend_from_slice(&test_cbor_bytes(&cred_cert));
        cbor.extend_from_slice(&test_cbor_bytes(&apple_inter_cert));
        cbor.extend_from_slice(&test_cbor_bytes(&apple_root_cert));
        cbor.extend_from_slice(&test_cbor_text("receipt"));
        cbor.extend_from_slice(&test_cbor_bytes(&receipt));
        cbor.extend_from_slice(&test_cbor_text("authData"));
        cbor.extend_from_slice(&test_cbor_bytes(&auth_data));

        HardwareBiometricAttestationProof {
            algorithm: BIOMETRIC_ALG_P256_ECDSA_SHA256.to_string(),
            biometric_pubkey_hex: bio_pk_hex,
            key_provenance: "secure_enclave".to_string(),
            hardware_backed: true,
            attestation_format: Some(ATTESTATION_FORMAT_APPLE_APP_ATTEST_CBOR_V1.to_string()),
            app_attest_object_b64: Some(base64_encode_standard(&cbor)),
            app_attest_key_id: Some(key_id_b64),
            app_attest_client_data_json: Some(client_data_json),
            app_attest_app_id: Some(app_id.to_string()),
            biometric_enrollment_signature_hex: Some(enroll_sig_hex),
            challenge_nonce_hex: Some(challenge_nonce_hex.to_string()),
            ..Default::default()
        }
    }

    pub(crate) fn test_make_apple_app_attest_assertion_b64(
        cred_sk: &[u8; 32],
        app_id: &str,
        sign_count: u32,
        decision_transcript: &str,
    ) -> String {
        let mut auth_data = Vec::with_capacity(37);
        auth_data.extend_from_slice(&sha256_bytes(app_id.as_bytes()));
        auth_data.push(0x00); // AT == 0, ED == 0
        auth_data.extend_from_slice(&sign_count.to_be_bytes());
        assert_eq!(auth_data.len(), 37);

        let client_data_hash = sha256_bytes(decision_transcript.as_bytes());
        let mut composite = Vec::with_capacity(69);
        composite.extend_from_slice(&auth_data);
        composite.extend_from_slice(&client_data_hash);
        let nonce = sha256_bytes(&composite);
        let sig_der = p256_encode_der_signature(
            &p256_sign_sha256_rfc6979(cred_sk, &nonce).expect("sign app attest assertion"),
        );

        let mut cbor = test_cbor_head(5, 2);
        cbor.extend_from_slice(&test_cbor_text("authenticatorData"));
        cbor.extend_from_slice(&test_cbor_bytes(&auth_data));
        cbor.extend_from_slice(&test_cbor_text("signature"));
        cbor.extend_from_slice(&test_cbor_bytes(&sig_der));
        base64_encode_standard(&cbor)
    }

    #[test]
    fn android_x509_key_attestation_verifies_rsa_and_ec_chains_and_rejects_software_expired_revoked(
    ) {
        // RSA Google Hardware Attestation Root CA -> P-256 Intermediate CA -> P-256 StrongBox Leaf
        let rsa_root = TestMersenneRsaKey::generate();
        let root_spki_der = test_der_spki_rsa(&rsa_root.n_be, &rsa_root.e_be);
        let root_spki_sha = sha256_bytes(&root_spki_der);
        let root_cert = test_build_x509_cert_der(
            &[0x10, 0x01],
            "Google Hardware Attestation Root CA",
            "Google Hardware Attestation Root CA",
            "20240101000000Z",
            "20360101000000Z",
            &root_spki_der,
            &[test_der_basic_constraints_ext(true)],
            TestCertSigner::RsaMersenne(&rsa_root),
        );

        let inter_sk = [0x51u8; 32];
        let inter_pk = p256_public_key_uncompressed(&inter_sk).expect("inter pk");
        let inter_spki = p256_spki_der_from_uncompressed(&inter_pk);
        let inter_cert = test_build_x509_cert_der(
            &[0x20, 0x02],
            "Google Hardware Attestation Root CA",
            "Android StrongBox Intermediate CA",
            "20240601000000Z",
            "20340601000000Z",
            &inter_spki,
            &[test_der_basic_constraints_ext(true)],
            TestCertSigner::RsaMersenne(&rsa_root),
        );

        let leaf_sk = [0x62u8; 32];
        let leaf_pk = p256_public_key_uncompressed(&leaf_sk).expect("leaf pk");
        let leaf_spki = p256_spki_der_from_uncompressed(&leaf_pk);
        let challenge_nonce_hex = "aabbccddeeff00112233445566778899";
        let pre_keygen_tx = build_android_key_attestation_challenge_transcript(
            "seeker-ch2-01",
            "android",
            challenge_nonce_hex,
        );
        let challenge_sha = sha256_bytes(pre_keygen_tx.as_bytes());

        let strongbox_leaf = test_build_x509_cert_der(
            &[0x30, 0xaa, 0xbb],
            "Android StrongBox Intermediate CA",
            "Android Keystore Leaf",
            "20250101000000Z",
            "20300101000000Z",
            &leaf_spki,
            &[
                test_der_basic_constraints_ext(false),
                test_der_android_key_desc_ext(2, 2, &challenge_sha),
            ],
            TestCertSigner::P256(&inter_sk),
        );

        let now_2026: i64 = 1_780_000_000;
        let empty_revoked = BTreeSet::new();
        let trusted_spki = [root_spki_sha];
        let policy = AttestationVerificationPolicy {
            now_unix_secs: now_2026,
            trusted_roots_p256: &[],
            trusted_roots_spki_sha256: &trusted_spki,
            trusted_root_certs_der: &[],
            require_enrolled_root: true,
            revoked_serials: &empty_revoked,
            expected_apple_rp_id_hash: None,
            expected_android_package_name: Some("design.selfware.substrate"),
        };

        let proof = HardwareBiometricAttestationProof {
            algorithm: BIOMETRIC_ALG_P256_ECDSA_SHA256.to_string(),
            biometric_pubkey_hex: hex_encode(&leaf_pk),
            key_provenance: "strongbox".to_string(),
            hardware_backed: true,
            attestation_format: Some(ATTESTATION_FORMAT_ANDROID_KEY_X509_V1.to_string()),
            x509_chain_der_hex: vec![
                hex_encode(&strongbox_leaf),
                hex_encode(&inter_cert),
                hex_encode(&root_cert),
            ],
            challenge_nonce_hex: Some(challenge_nonce_hex.to_string()),
            ..Default::default()
        };

        let verified = proof
            .verify_for_device_with_policy("seeker-ch2-01", "android", &policy)
            .expect("StrongBox RSA-anchored X.509 attestation must pass");
        assert_eq!(
            verified.attestation_format,
            ATTESTATION_FORMAT_ANDROID_KEY_X509_V1
        );
        assert_eq!(verified.canonical_provenance, "strongbox");
        assert_eq!(verified.biometric_p256_uncompressed, leaf_pk);
        assert_eq!(verified.root_spki_sha256, root_spki_sha);

        // TrustedEnvironment (1) also passes with `hardware_tee`.
        let tee_leaf = test_build_x509_cert_der(
            &[0x30, 0xaa, 0xcc],
            "Android StrongBox Intermediate CA",
            "Android TEE Keystore Leaf",
            "20250101000000Z",
            "20300101000000Z",
            &leaf_spki,
            &[test_der_android_key_desc_ext(1, 1, &challenge_sha)],
            TestCertSigner::P256(&inter_sk),
        );
        let mut tee_proof = proof.clone();
        tee_proof.key_provenance = "hardware_tee".to_string();
        tee_proof.x509_chain_der_hex[0] = hex_encode(&tee_leaf);
        assert!(tee_proof
            .verify_for_device_with_policy("seeker-ch2-01", "android", &policy)
            .is_ok());

        // 1. Reject Software (0) attestationSecurityLevel!
        let sw_leaf = test_build_x509_cert_der(
            &[0x30, 0xaa, 0xdd],
            "Android StrongBox Intermediate CA",
            "Android Software Keystore Leaf",
            "20250101000000Z",
            "20300101000000Z",
            &leaf_spki,
            &[test_der_android_key_desc_ext(0, 1, &challenge_sha)],
            TestCertSigner::P256(&inter_sk),
        );
        let mut sw_proof = tee_proof.clone();
        sw_proof.x509_chain_der_hex[0] = hex_encode(&sw_leaf);
        let sw_err = sw_proof
            .verify_for_device_with_policy("seeker-ch2-01", "android", &policy)
            .expect_err("Software attestationSecurityLevel=0 must fail closed");
        assert!(sw_err.contains("attestationSecurityLevel=0"), "{sw_err}");

        // 2. Reject wrong challenge / wrong device_id!
        let wrong_chal_err = proof
            .verify_for_device_with_policy("other-android-phone", "android", &policy)
            .expect_err("mismatched challenge must fail closed");
        assert!(
            wrong_chal_err.contains("attestationChallenge"),
            "{wrong_chal_err}"
        );

        // 3. Reject expired leaf certificate!
        let expired_policy = AttestationVerificationPolicy {
            now_unix_secs: 2_100_000_000, // Year 2036 > leaf notAfter 2030
            ..policy
        };
        let exp_err = proof
            .verify_for_device_with_policy("seeker-ch2-01", "android", &expired_policy)
            .expect_err("expired certificate must fail closed");
        assert!(
            exp_err.contains("Validity") || exp_err.contains("expired"),
            "{exp_err}"
        );

        // 4. Reject revoked intermediate or leaf serial!
        let mut revoked_set = BTreeSet::new();
        revoked_set.insert("2002".to_string()); // intermediate serial 0x2002
        let revoked_policy = AttestationVerificationPolicy {
            revoked_serials: &revoked_set,
            ..policy
        };
        let rev_err = proof
            .verify_for_device_with_policy("seeker-ch2-01", "android", &revoked_policy)
            .expect_err("revoked serial must fail closed");
        assert!(rev_err.contains("revoked"), "{rev_err}");

        // 5. Reject when trusted roots store is empty (`require_enrolled_root: true`)!
        let empty_roots_policy = AttestationVerificationPolicy {
            trusted_roots_spki_sha256: &[],
            ..policy
        };
        assert!(proof
            .verify_for_device_with_policy("seeker-ch2-01", "android", &empty_roots_policy)
            .is_err());

        // 5b. Reject mismatched `expected_android_package_name`!
        let wrong_pkg_policy = AttestationVerificationPolicy {
            expected_android_package_name: Some("com.evil.repackaged"),
            ..policy
        };
        let wrong_pkg_err = proof
            .verify_for_device_with_policy("seeker-ch2-01", "android", &wrong_pkg_policy)
            .expect_err("wrong Android package name must fail closed");
        assert!(
            wrong_pkg_err.contains("ATTESTATION_APPLICATION_ID"),
            "{wrong_pkg_err}"
        );

        // 6. `P0 #1b & #2c`: Reject weak/unauthenticated/imported/malformed Android `AuthorizationList` policies fail-closed!
        let sw_ok_app = test_der_android_sw_app_id_only_list("design.selfware.substrate");
        let bad_auth_cases: Vec<(&str, Vec<u8>, Vec<u8>, &str)> = vec![
            (
                "NO_AUTH_REQUIRED in hardwareEnforced",
                Vec::new(),
                test_der_android_hw_biometric_auth_list(&[2], true, Some(2), None),
                "NO_AUTH_REQUIRED",
            ),
            (
                "NO_AUTH_REQUIRED in softwareEnforced",
                test_der_android_full_auth_list(&[], None, &[], true, None, None, None, None),
                test_der_android_hw_biometric_auth_list(&[2], false, Some(2), None),
                "NO_AUTH_REQUIRED",
            ),
            (
                "softwareEnforced-only USER_AUTH_TYPE=2",
                test_der_android_full_auth_list(&[], None, &[], false, Some(2), None, None, None),
                test_der_android_hw_biometric_auth_list(&[2], false, None, None),
                "softwareEnforced",
            ),
            (
                "PIN/password USER_AUTH_TYPE=1",
                Vec::new(),
                test_der_android_hw_biometric_auth_list(&[2], false, Some(1), None),
                "USER_AUTH_TYPE",
            ),
            (
                "PIN|BIOMETRIC USER_AUTH_TYPE=3",
                Vec::new(),
                test_der_android_hw_biometric_auth_list(&[2], false, Some(3), None),
                "USER_AUTH_TYPE",
            ),
            (
                "AUTH_TIMEOUT=1s (> 0 time-window forbidden)",
                Vec::new(),
                test_der_android_hw_biometric_auth_list(&[2], false, Some(2), Some(1)),
                "AUTH_TIMEOUT",
            ),
            (
                "AUTH_TIMEOUT=31s (> 0 limit)",
                Vec::new(),
                test_der_android_hw_biometric_auth_list(&[2], false, Some(2), Some(31)),
                "AUTH_TIMEOUT",
            ),
            (
                "PURPOSE={VERIFY(3)} missing SIGN(2)",
                Vec::new(),
                test_der_android_hw_biometric_auth_list(&[3], false, Some(2), None),
                "PURPOSE",
            ),
            (
                "PURPOSE={SIGN(2), DECRYPT(1)} disallowed purpose",
                Vec::new(),
                test_der_android_hw_biometric_auth_list(&[1, 2], false, Some(2), None),
                "PURPOSE",
            ),
            (
                "missing PURPOSE (tag 1) in hardwareEnforced",
                sw_ok_app.clone(),
                test_der_android_full_auth_list(
                    &[],
                    Some(3),
                    &[4],
                    false,
                    Some(2),
                    None,
                    Some(0),
                    None,
                ),
                "PURPOSE",
            ),
            (
                "wrong ALGORITHM=1 (RSA) instead of EC=3",
                sw_ok_app.clone(),
                test_der_android_full_auth_list(
                    &[2],
                    Some(1),
                    &[4],
                    false,
                    Some(2),
                    None,
                    Some(0),
                    None,
                ),
                "ALGORITHM",
            ),
            (
                "DIGEST includes NONE (0) in hardwareEnforced",
                sw_ok_app.clone(),
                test_der_android_full_auth_list(
                    &[2],
                    Some(3),
                    &[0, 4],
                    false,
                    Some(2),
                    None,
                    Some(0),
                    None,
                ),
                "DIGEST",
            ),
            (
                "DIGEST includes NONE (0) in softwareEnforced",
                test_der_android_full_auth_list(
                    &[],
                    None,
                    &[0],
                    false,
                    None,
                    None,
                    None,
                    Some(("design.selfware.substrate", &[0xa5u8; 32])),
                ),
                test_der_android_full_auth_list(
                    &[2],
                    Some(3),
                    &[4],
                    false,
                    Some(2),
                    None,
                    Some(0),
                    None,
                ),
                "DIGEST",
            ),
            (
                "ORIGIN=2 (IMPORTED) instead of GENERATED (0)",
                sw_ok_app.clone(),
                test_der_android_full_auth_list(
                    &[2],
                    Some(3),
                    &[4],
                    false,
                    Some(2),
                    None,
                    Some(2),
                    None,
                ),
                "ORIGIN",
            ),
            (
                "missing ORIGIN (tag 702) in hardwareEnforced",
                sw_ok_app,
                test_der_android_full_auth_list(
                    &[2],
                    Some(3),
                    &[4],
                    false,
                    Some(2),
                    None,
                    None,
                    None,
                ),
                "ORIGIN",
            ),
            (
                "missing ATTESTATION_APPLICATION_ID (tag 709) in both lists",
                Vec::new(),
                test_der_android_full_auth_list(
                    &[2],
                    Some(3),
                    &[4],
                    false,
                    Some(2),
                    None,
                    Some(0),
                    None,
                ),
                "ATTESTATION_APPLICATION_ID",
            ),
            (
                "short <32B signature_digest in ATTESTATION_APPLICATION_ID",
                test_der_android_full_auth_list(
                    &[],
                    None,
                    &[],
                    false,
                    None,
                    None,
                    None,
                    Some(("design.selfware.substrate", &[0xa5u8; 16])),
                ),
                test_der_android_full_auth_list(
                    &[2],
                    Some(3),
                    &[4],
                    false,
                    Some(2),
                    None,
                    Some(0),
                    None,
                ),
                "ATTESTATION_APPLICATION_ID",
            ),
        ];
        for (case_label, sw_body, hw_body, expected_substr) in bad_auth_cases {
            let bad_leaf = test_build_x509_cert_der(
                &[0x30, 0xbb, 0x01],
                "Android StrongBox Intermediate CA",
                "Android Bad Policy Leaf",
                "20250101000000Z",
                "20300101000000Z",
                &leaf_spki,
                &[
                    test_der_basic_constraints_ext(false),
                    test_der_android_key_desc_ext_with_auth_lists(
                        2,
                        2,
                        &challenge_sha,
                        &sw_body,
                        &hw_body,
                    ),
                ],
                TestCertSigner::P256(&inter_sk),
            );
            let mut bad_proof = proof.clone();
            bad_proof.x509_chain_der_hex[0] = hex_encode(&bad_leaf);
            let err = bad_proof
                .verify_for_device_with_policy("seeker-ch2-01", "android", &policy)
                .unwrap_err();
            assert!(
                err.contains(expected_substr),
                "case '{case_label}' expected '{expected_substr}', got '{err}'"
            );
        }
    }

    #[test]
    fn apple_app_attest_cbor_verifies_p384_x5c_chain_and_rejects_tampered_client_data() {
        // P-384 Apple App Attest Root CA -> P-384 Intermediate CA -> P-256 credCert
        let apple_root_sk = [0x44u8; 48];
        let apple_root_pk = p384_public_key_uncompressed(&apple_root_sk).expect("p384 root pk");
        let apple_root_spki = test_der_spki_p384(&apple_root_pk);
        let apple_root_pin = sha256_bytes(&apple_root_spki);
        let apple_root_cert = test_build_x509_cert_der(
            &[0x01, 0x01],
            "Apple App Attest Root CA",
            "Apple App Attest Root CA",
            "20230101000000Z",
            "20380101000000Z",
            &apple_root_spki,
            &[test_der_basic_constraints_ext(true)],
            TestCertSigner::P384(&apple_root_sk),
        );

        let apple_inter_sk = [0x55u8; 48];
        let apple_inter_pk = p384_public_key_uncompressed(&apple_inter_sk).expect("p384 inter pk");
        let apple_inter_spki = test_der_spki_p384(&apple_inter_pk);
        let apple_inter_cert = test_build_x509_cert_der(
            &[0x02, 0x02],
            "Apple App Attest Root CA",
            "Apple App Attest CA 1",
            "20240101000000Z",
            "20350101000000Z",
            &apple_inter_spki,
            &[test_der_basic_constraints_ext(true)],
            TestCertSigner::P384(&apple_root_sk),
        );

        let cred_sk = [0x77u8; 32];
        let cred_pk = p256_public_key_uncompressed(&cred_sk).expect("cred p256 pk");
        let cred_spki = p256_spki_der_from_uncompressed(&cred_pk);
        let key_id_bytes = sha256_bytes(&cred_pk);
        let key_id_b64 = base64_encode_standard(&key_id_bytes);

        let bio_sk = [0x88u8; 32];
        let bio_pk = p256_public_key_uncompressed(&bio_sk).expect("se bio p256 pk");
        let bio_pk_hex = hex_encode(&bio_pk);
        let challenge_nonce_hex = "0123456789abcdef0123456789abcdef";
        let app_id = "TEAM999999.design.selfware.substrate";
        let key_bind_tx = build_app_attest_key_bind_transcript(
            "iphone-16-pro",
            &hex_encode(&key_id_bytes),
            &bio_pk_hex,
            challenge_nonce_hex,
        );
        let enroll_sig_der = p256_encode_der_signature(
            &p256_sign_sha256_rfc6979(&bio_sk, key_bind_tx.as_bytes()).expect("sign key bind"),
        );
        let enroll_sig_hex = hex_encode(&enroll_sig_der);
        let client_data_json = format!(
            "{{\"app_id\":\"{app_id}\",\"biometric_enrollment_signature_hex\":\"{enroll_sig_hex}\",\"biometric_pubkey_hex\":\"{bio_pk_hex}\",\"challenge_nonce_hex\":\"{challenge_nonce_hex}\",\"device_id\":\"iphone-16-pro\",\"platform\":\"ios\"}}"
        );

        let rp_id_hash = sha256_bytes(app_id.as_bytes());
        let cose_key = test_cbor_cose_p256_key(&cred_pk);
        let mut auth_data = Vec::with_capacity(87 + cose_key.len());
        auth_data.extend_from_slice(&rp_id_hash);
        auth_data.push(0x40); // AT flag
        auth_data.extend_from_slice(&0u32.to_be_bytes()); // signCount == 0
        auth_data.extend_from_slice(b"appattest\0\0\0\0\0\0\0");
        auth_data.extend_from_slice(&32u16.to_be_bytes());
        auth_data.extend_from_slice(&key_id_bytes);
        auth_data.extend_from_slice(&cose_key);

        let client_data_hash = sha256_bytes(client_data_json.as_bytes());
        let mut nonce_input = auth_data.clone();
        nonce_input.extend_from_slice(&client_data_hash);
        let expected_nonce = sha256_bytes(&nonce_input);

        let cred_cert = test_build_x509_cert_der(
            &[0x03, 0x03],
            "Apple App Attest CA 1",
            "Apple App Attest Credential",
            "20250101000000Z",
            "20300101000000Z",
            &cred_spki,
            &[
                test_der_basic_constraints_ext(false),
                test_der_apple_nonce_ext(&expected_nonce),
            ],
            TestCertSigner::P384(&apple_inter_sk),
        );

        // CBOR map with x5c = [credCert, intermediate] (omitting root to test enrolled root cert resolution too!)
        let receipt = test_der_cms_receipt_bytes();
        let mut cbor = test_cbor_head(5, 3);
        cbor.extend_from_slice(&test_cbor_text("fmt"));
        cbor.extend_from_slice(&test_cbor_text("apple-appattest"));
        cbor.extend_from_slice(&test_cbor_text("attStmt"));
        cbor.extend_from_slice(&test_cbor_head(5, 2));
        cbor.extend_from_slice(&test_cbor_text("x5c"));
        cbor.extend_from_slice(&test_cbor_head(4, 2));
        cbor.extend_from_slice(&test_cbor_bytes(&cred_cert));
        cbor.extend_from_slice(&test_cbor_bytes(&apple_inter_cert));
        cbor.extend_from_slice(&test_cbor_text("receipt"));
        cbor.extend_from_slice(&test_cbor_bytes(&receipt));
        cbor.extend_from_slice(&test_cbor_text("authData"));
        cbor.extend_from_slice(&test_cbor_bytes(&auth_data));

        let empty_revoked = BTreeSet::new();
        let trusted_pins = [apple_root_pin];
        let trusted_certs = vec![apple_root_cert];
        let policy = AttestationVerificationPolicy {
            now_unix_secs: 1_780_000_000,
            trusted_roots_p256: &[],
            trusted_roots_spki_sha256: &trusted_pins,
            trusted_root_certs_der: &trusted_certs,
            require_enrolled_root: true,
            revoked_serials: &empty_revoked,
            expected_apple_rp_id_hash: Some(rp_id_hash),
            expected_android_package_name: None,
        };

        let proof = HardwareBiometricAttestationProof {
            algorithm: BIOMETRIC_ALG_P256_ECDSA_SHA256.to_string(),
            biometric_pubkey_hex: bio_pk_hex.clone(),
            key_provenance: "secure_enclave".to_string(),
            hardware_backed: true,
            attestation_format: Some(ATTESTATION_FORMAT_APPLE_APP_ATTEST_CBOR_V1.to_string()),
            app_attest_object_b64: Some(base64_encode_standard(&cbor)),
            app_attest_key_id: Some(key_id_b64.clone()),
            app_attest_client_data_json: Some(client_data_json),
            app_attest_app_id: Some(app_id.to_string()),
            biometric_enrollment_signature_hex: Some(enroll_sig_hex.clone()),
            challenge_nonce_hex: Some(challenge_nonce_hex.to_string()),
            ..Default::default()
        };

        let verified = proof
            .verify_for_device_with_policy("iphone-16-pro", "ios", &policy)
            .expect("valid Apple App Attest CBOR must pass");
        assert_eq!(
            verified.attestation_format,
            ATTESTATION_FORMAT_APPLE_APP_ATTEST_CBOR_V1
        );
        assert_eq!(verified.canonical_provenance, "secure_enclave");
        assert_eq!(verified.biometric_p256_uncompressed, bio_pk);
        assert_eq!(verified.root_spki_sha256, apple_root_pin);
        assert_eq!(verified.app_attest_cred_p256, Some(cred_pk));
        assert_eq!(verified.app_attest_rp_id_hash, Some(rp_id_hash));

        // Tampered clientData (e.g. modified nonce) must fail OID 1.2.840.113635.100.8.2 nonce verification!
        let mut tampered_proof = proof.clone();
        let bad_nonce = "ffffffffffffffffffffffffffffffff";
        tampered_proof.challenge_nonce_hex = Some(bad_nonce.to_string());
        tampered_proof.app_attest_client_data_json = Some(format!(
            "{{\"app_id\":\"{app_id}\",\"biometric_enrollment_signature_hex\":\"{enroll_sig_hex}\",\"biometric_pubkey_hex\":\"{bio_pk_hex}\",\"challenge_nonce_hex\":\"{bad_nonce}\",\"device_id\":\"iphone-16-pro\",\"platform\":\"ios\"}}"
        ));
        let tamper_err = tampered_proof
            .verify_for_device_with_policy("iphone-16-pro", "ios", &policy)
            .expect_err("tampered clientData must fail OID 1.2.840.113635.100.8.2 nonce check");
        assert!(
            tamper_err.contains("1.2.840.113635.100.8.2"),
            "{tamper_err}"
        );

        // Wrong expected Apple RP ID hash must fail closed!
        let wrong_rp_policy = AttestationVerificationPolicy {
            expected_apple_rp_id_hash: Some(sha256_bytes(b"WRONGTEAM.other.app")),
            ..policy
        };
        assert!(proof
            .verify_for_device_with_policy("iphone-16-pro", "ios", &wrong_rp_policy)
            .is_err());

        // `P0 #2`: Separate `bio_pk != cred_pk` WITHOUT `biometric_enrollment_signature_hex` in clientData MUST fail closed!
        let unbound_cd = format!(
            "{{\"app_id\":\"{app_id}\",\"biometric_pubkey_hex\":\"{bio_pk_hex}\",\"challenge_nonce_hex\":\"{challenge_nonce_hex}\",\"device_id\":\"iphone-16-pro\",\"platform\":\"ios\"}}"
        );
        let mut unbound_nonce_in = auth_data.clone();
        unbound_nonce_in.extend_from_slice(&sha256_bytes(unbound_cd.as_bytes()));
        let unbound_cred_cert = test_build_x509_cert_der(
            &[0x03, 0x04],
            "Apple App Attest CA 1",
            "Apple App Attest Unbound Credential",
            "20250101000000Z",
            "20300101000000Z",
            &cred_spki,
            &[
                test_der_basic_constraints_ext(false),
                test_der_apple_nonce_ext(&sha256_bytes(&unbound_nonce_in)),
            ],
            TestCertSigner::P384(&apple_inter_sk),
        );
        let mut unbound_cbor = test_cbor_head(5, 3);
        unbound_cbor.extend_from_slice(&test_cbor_text("fmt"));
        unbound_cbor.extend_from_slice(&test_cbor_text("apple-appattest"));
        unbound_cbor.extend_from_slice(&test_cbor_text("attStmt"));
        unbound_cbor.extend_from_slice(&test_cbor_head(5, 2));
        unbound_cbor.extend_from_slice(&test_cbor_text("x5c"));
        unbound_cbor.extend_from_slice(&test_cbor_head(4, 2));
        unbound_cbor.extend_from_slice(&test_cbor_bytes(&unbound_cred_cert));
        unbound_cbor.extend_from_slice(&test_cbor_bytes(&apple_inter_cert));
        unbound_cbor.extend_from_slice(&test_cbor_text("receipt"));
        unbound_cbor.extend_from_slice(&test_cbor_bytes(&receipt));
        unbound_cbor.extend_from_slice(&test_cbor_text("authData"));
        unbound_cbor.extend_from_slice(&test_cbor_bytes(&auth_data));

        let unbound_proof = HardwareBiometricAttestationProof {
            app_attest_object_b64: Some(base64_encode_standard(&unbound_cbor)),
            app_attest_client_data_json: Some(unbound_cd),
            biometric_enrollment_signature_hex: None,
            ..proof.clone()
        };
        let unbound_err = unbound_proof
            .verify_for_device_with_policy("iphone-16-pro", "ios", &policy)
            .expect_err("unbound separate Secure Enclave biometric key must fail closed");
        assert!(
            unbound_err.contains("biometric_enrollment_signature_hex"),
            "{unbound_err}"
        );

        // Invalid `<TeamID>.<BundleID>` (missing TeamID, single-segment bundle ID, or lowercase TeamID) must fail closed!
        assert!(validate_apple_app_id("team999999.design.selfware.substrate").is_err());
        let mut bad_appid_proof = proof.clone();
        bad_appid_proof.app_attest_app_id = Some("not_a_team_bundle_id".to_string());
        assert!(bad_appid_proof
            .verify_for_device_with_policy("iphone-16-pro", "ios", &policy)
            .is_err());

        // `P0 #1d`: `require_enrolled_root == true` with `expected_apple_rp_id_hash == None` MUST fail closed!
        let missing_rp_policy = AttestationVerificationPolicy {
            expected_apple_rp_id_hash: None,
            ..policy
        };
        let missing_rp_err = proof
            .verify_for_device_with_policy("iphone-16-pro", "ios", &missing_rp_policy)
            .expect_err("require_enrolled_root without expected_apple_rp_id_hash must fail closed");
        assert!(
            missing_rp_err.contains("expected_apple_rp_id_hash"),
            "{missing_rp_err}"
        );

        // `P0 #1d`: Missing AT (`0x40`) flag in `authData[32]` MUST fail closed unconditionally!
        let mut no_at_auth_data = auth_data[..37].to_vec();
        no_at_auth_data[32] = 0x00;
        let mut no_at_nonce_in = no_at_auth_data.clone();
        no_at_nonce_in.extend_from_slice(&client_data_hash);
        let no_at_cert = test_build_x509_cert_der(
            &[0x03, 0x05],
            "Apple App Attest CA 1",
            "Apple App Attest Missing AT",
            "20250101000000Z",
            "20300101000000Z",
            &cred_spki,
            &[
                test_der_basic_constraints_ext(false),
                test_der_apple_nonce_ext(&sha256_bytes(&no_at_nonce_in)),
            ],
            TestCertSigner::P384(&apple_inter_sk),
        );
        let mut no_at_cbor = test_cbor_head(5, 3);
        no_at_cbor.extend_from_slice(&test_cbor_text("fmt"));
        no_at_cbor.extend_from_slice(&test_cbor_text("apple-appattest"));
        no_at_cbor.extend_from_slice(&test_cbor_text("attStmt"));
        no_at_cbor.extend_from_slice(&test_cbor_head(5, 2));
        no_at_cbor.extend_from_slice(&test_cbor_text("x5c"));
        no_at_cbor.extend_from_slice(&test_cbor_head(4, 2));
        no_at_cbor.extend_from_slice(&test_cbor_bytes(&no_at_cert));
        no_at_cbor.extend_from_slice(&test_cbor_bytes(&apple_inter_cert));
        no_at_cbor.extend_from_slice(&test_cbor_text("receipt"));
        no_at_cbor.extend_from_slice(&test_cbor_bytes(&receipt));
        no_at_cbor.extend_from_slice(&test_cbor_text("authData"));
        no_at_cbor.extend_from_slice(&test_cbor_bytes(&no_at_auth_data));
        let no_at_proof = HardwareBiometricAttestationProof {
            app_attest_object_b64: Some(base64_encode_standard(&no_at_cbor)),
            ..proof.clone()
        };
        let no_at_err = no_at_proof
            .verify_for_device_with_policy("iphone-16-pro", "ios", &policy)
            .expect_err("authData missing AT=0x40 flag must fail closed");
        assert!(no_at_err.contains("0x40"), "{no_at_err}");

        // `P0 #2`: Development AAGUID (`b"appattestdevelop"`), mismatched COSE_Key, trailing COSE bytes,
        // or non-DER receipt MUST be rejected unconditionally!
        let mut dev_auth_data = auth_data.clone();
        dev_auth_data[37..53].copy_from_slice(b"appattestdevelop");
        let mut dev_nonce_in = dev_auth_data.clone();
        dev_nonce_in.extend_from_slice(&client_data_hash);
        let dev_cert = test_build_x509_cert_der(
            &[0x03, 0x06],
            "Apple App Attest CA 1",
            "Apple App Attest Dev Credential",
            "20250101000000Z",
            "20300101000000Z",
            &cred_spki,
            &[
                test_der_basic_constraints_ext(false),
                test_der_apple_nonce_ext(&sha256_bytes(&dev_nonce_in)),
            ],
            TestCertSigner::P384(&apple_inter_sk),
        );
        let mut dev_cbor = test_cbor_head(5, 3);
        dev_cbor.extend_from_slice(&test_cbor_text("fmt"));
        dev_cbor.extend_from_slice(&test_cbor_text("apple-appattest"));
        dev_cbor.extend_from_slice(&test_cbor_text("attStmt"));
        dev_cbor.extend_from_slice(&test_cbor_head(5, 2));
        dev_cbor.extend_from_slice(&test_cbor_text("x5c"));
        dev_cbor.extend_from_slice(&test_cbor_head(4, 2));
        dev_cbor.extend_from_slice(&test_cbor_bytes(&dev_cert));
        dev_cbor.extend_from_slice(&test_cbor_bytes(&apple_inter_cert));
        dev_cbor.extend_from_slice(&test_cbor_text("receipt"));
        dev_cbor.extend_from_slice(&test_cbor_bytes(&receipt));
        dev_cbor.extend_from_slice(&test_cbor_text("authData"));
        dev_cbor.extend_from_slice(&test_cbor_bytes(&dev_auth_data));
        let dev_proof = HardwareBiometricAttestationProof {
            app_attest_object_b64: Some(base64_encode_standard(&dev_cbor)),
            ..proof.clone()
        };
        let dev_err = dev_proof
            .verify_for_device_with_policy("iphone-16-pro", "ios", &policy)
            .expect_err("appattestdevelop must fail closed unconditionally");
        assert!(dev_err.contains("appattestdevelop"), "{dev_err}");
        assert!(dev_proof.verify_for_device("iphone-16-pro", "ios").is_err());

        // Mismatched COSE_Key in `authData[87..]` (`bio_pk != cred_pk`) must fail closed!
        let mut bad_cose_auth = auth_data[..87].to_vec();
        bad_cose_auth.extend_from_slice(&test_cbor_cose_p256_key(&bio_pk));
        let mut bad_cose_nonce_in = bad_cose_auth.clone();
        bad_cose_nonce_in.extend_from_slice(&client_data_hash);
        let bad_cose_cert = test_build_x509_cert_der(
            &[0x03, 0x07],
            "Apple App Attest CA 1",
            "Apple App Attest Bad COSE",
            "20250101000000Z",
            "20300101000000Z",
            &cred_spki,
            &[
                test_der_basic_constraints_ext(false),
                test_der_apple_nonce_ext(&sha256_bytes(&bad_cose_nonce_in)),
            ],
            TestCertSigner::P384(&apple_inter_sk),
        );
        let mut bad_cose_cbor = test_cbor_head(5, 3);
        bad_cose_cbor.extend_from_slice(&test_cbor_text("fmt"));
        bad_cose_cbor.extend_from_slice(&test_cbor_text("apple-appattest"));
        bad_cose_cbor.extend_from_slice(&test_cbor_text("attStmt"));
        bad_cose_cbor.extend_from_slice(&test_cbor_head(5, 2));
        bad_cose_cbor.extend_from_slice(&test_cbor_text("x5c"));
        bad_cose_cbor.extend_from_slice(&test_cbor_head(4, 2));
        bad_cose_cbor.extend_from_slice(&test_cbor_bytes(&bad_cose_cert));
        bad_cose_cbor.extend_from_slice(&test_cbor_bytes(&apple_inter_cert));
        bad_cose_cbor.extend_from_slice(&test_cbor_text("receipt"));
        bad_cose_cbor.extend_from_slice(&test_cbor_bytes(&receipt));
        bad_cose_cbor.extend_from_slice(&test_cbor_text("authData"));
        bad_cose_cbor.extend_from_slice(&test_cbor_bytes(&bad_cose_auth));
        let bad_cose_proof = HardwareBiometricAttestationProof {
            app_attest_object_b64: Some(base64_encode_standard(&bad_cose_cbor)),
            ..proof
        };
        let bad_cose_err = bad_cose_proof
            .verify_for_device_with_policy("iphone-16-pro", "ios", &policy)
            .expect_err("COSE_Key != credCert must fail closed");
        assert!(bad_cose_err.contains("COSE_Key"), "{bad_cose_err}");

        // Verify `verify_apple_app_attest_assertion` enforces 37B AT==0, rpIdHash, SHA256(authData||SHA256(tx)), and strictly increasing signCount!
        let assertion_1 =
            test_make_apple_app_attest_assertion_b64(&cred_sk, app_id, 1, "decide-tx-1");
        let count_1 = verify_apple_app_attest_assertion(
            &assertion_1,
            &cred_pk,
            &rp_id_hash,
            0,
            "decide-tx-1",
        )
        .expect("assertion 1 valid");
        assert_eq!(count_1, 1);
        assert!(
            verify_apple_app_attest_assertion(
                &assertion_1,
                &cred_pk,
                &rp_id_hash,
                1,
                "decide-tx-1"
            )
            .is_err(),
            "replayed signCount <= previous must fail closed"
        );
        assert!(
            verify_apple_app_attest_assertion(
                &assertion_1,
                &cred_pk,
                &rp_id_hash,
                0,
                "tampered-tx"
            )
            .is_err(),
            "mismatched decision transcript must fail closed"
        );
    }

    #[test]
    fn poll_approvals_ack_and_decide_ack_transcripts_roundtrip_ed25519() {
        let desktop_sk = [0x5au8; 32];
        let desktop_pk = ed25519_public_key(&desktop_sk);

        let poll_tx = build_poll_approvals_ack_transcript(
            "iphone-16-pro",
            1_780_000_100,
            1_780_000_105,
            2,
            "ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789",
        );
        assert_eq!(
            poll_tx,
            "selfware-mesh-poll-ack:v1:iphone-16-pro:1780000100:1780000105:2:abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789"
        );
        let poll_sig = ed25519_sign(&desktop_sk, poll_tx.as_bytes());
        assert!(ed25519_verify(&desktop_pk, poll_tx.as_bytes(), &poll_sig));

        let decide_tx = build_decide_ack_transcript(
            "appr_12345",
            "iphone-16-pro",
            "Once",
            "Once",
            "0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF",
            "Closure",
            true,
            false,
            true,
            false,
            true,
            1_780_000_250,
            0,
        );
        assert_eq!(
            decide_tx,
            "selfware-mesh-decide-ack:v2:appr_12345:iphone-16-pro:once:once:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef:closure:true:false:true:false:true:1780000250:0"
        );
        let decide_sig = ed25519_sign(&desktop_sk, decide_tx.as_bytes());
        assert!(ed25519_verify(
            &desktop_pk,
            decide_tx.as_bytes(),
            &decide_sig
        ));
    }

    #[test]
    fn android_rejects_missing_or_deterministic_non_fresh_challenge_and_unpinned_self_signed_root()
    {
        let bio_sk = [0x63u8; 32];
        let mut valid_android =
            test_make_android_strongbox_attestation_proof("pixel-9", "android", &bio_sk);
        let verified = valid_android
            .verify_platform_for_device("pixel-9", "android")
            .expect("pinned fresh-nonce Android proof must pass");
        assert!(verified.hardware_attested);

        // 1. Missing `challenge_nonce_hex` MUST fail closed (no deterministic v1 fallback!).
        valid_android.challenge_nonce_hex = None;
        let missing_nonce_err = valid_android
            .verify_platform_for_device("pixel-9", "android")
            .expect_err("missing Android challenge_nonce_hex must fail closed");
        assert!(
            missing_nonce_err.contains("challenge_nonce_hex"),
            "{missing_nonce_err}"
        );

        // 2. Even if leaf certificate embedded deterministic non-fresh v1 challenge digest,
        //    omitting `challenge_nonce_hex` (or supplying all-zero nonce) MUST fail closed!
        let root_sk = [0x31u8; 32];
        let root_pk = p256_public_key_uncompressed(&root_sk).unwrap();
        let root_spki = p256_spki_der_from_uncompressed(&root_pk);
        let root_cert = test_build_x509_cert_der(
            &[0x10, 0x01],
            "Google Hardware Attestation Root CA",
            "Google Hardware Attestation Root CA",
            "20240101000000Z",
            "20360101000000Z",
            &root_spki,
            &[test_der_basic_constraints_ext(true)],
            TestCertSigner::P256(&root_sk),
        );
        let inter_sk = [0x51u8; 32];
        let inter_pk = p256_public_key_uncompressed(&inter_sk).unwrap();
        let inter_spki = p256_spki_der_from_uncompressed(&inter_pk);
        let inter_cert = test_build_x509_cert_der(
            &[0x20, 0x02],
            "Google Hardware Attestation Root CA",
            "Android StrongBox Intermediate CA",
            "20240601000000Z",
            "20340601000000Z",
            &inter_spki,
            &[test_der_basic_constraints_ext(true)],
            TestCertSigner::P256(&root_sk),
        );
        let leaf_pk = p256_public_key_uncompressed(&bio_sk).unwrap();
        let leaf_spki = p256_spki_der_from_uncompressed(&leaf_pk);
        let det_v1_tx = build_hardware_biometric_attestation_transcript(
            "pixel-9",
            "android",
            &hex_encode(&leaf_pk),
            true,
        );
        let det_v1_sha = sha256_bytes(det_v1_tx.as_bytes());
        let det_leaf_cert = test_build_x509_cert_der(
            &[0x30, 0xcc, 0x01],
            "Android StrongBox Intermediate CA",
            "Android Deterministic Challenge Leaf",
            "20250101000000Z",
            "20340101000000Z",
            &leaf_spki,
            &[
                test_der_basic_constraints_ext(false),
                test_der_android_key_desc_ext(2, 2, &det_v1_sha),
            ],
            TestCertSigner::P256(&inter_sk),
        );
        let det_fallback_proof = HardwareBiometricAttestationProof {
            algorithm: BIOMETRIC_ALG_P256_ECDSA_SHA256.to_string(),
            biometric_pubkey_hex: hex_encode(&leaf_pk),
            key_provenance: "strongbox".to_string(),
            hardware_backed: true,
            attestation_format: Some(ATTESTATION_FORMAT_ANDROID_KEY_X509_V1.to_string()),
            x509_chain_der_hex: vec![
                hex_encode(&det_leaf_cert),
                hex_encode(&inter_cert),
                hex_encode(&root_cert),
            ],
            challenge_nonce_hex: None,
            ..Default::default()
        };
        assert!(
            det_fallback_proof
                .verify_platform_for_device("pixel-9", "android")
                .is_err(),
            "deterministic non-fresh v1 Android challenge fallback must be rejected"
        );
        let mut zero_nonce_proof = det_fallback_proof;
        zero_nonce_proof.challenge_nonce_hex = Some("00".repeat(16));
        assert!(
            zero_nonce_proof
                .verify_platform_for_device("pixel-9", "android")
                .is_err(),
            "all-zero Android challenge_nonce_hex must be rejected"
        );

        // 3. Attacker-minted self-signed X.509 root CA (`attacker_root_sk != pinned`) MUST fail closed
        //    in `verify_platform_for_device` AND report `hardware_attested == false` under unpinned policy!
        let attacker_root_sk = [0x9au8; 32];
        let attacker_root_pk = p256_public_key_uncompressed(&attacker_root_sk).unwrap();
        let attacker_root_spki = p256_spki_der_from_uncompressed(&attacker_root_pk);
        let attacker_root_cert = test_build_x509_cert_der(
            &[0x99, 0x01],
            "Attacker Self-Signed Root CA",
            "Attacker Self-Signed Root CA",
            "20240101000000Z",
            "20360101000000Z",
            &attacker_root_spki,
            &[test_der_basic_constraints_ext(true)],
            TestCertSigner::P256(&attacker_root_sk),
        );
        let attacker_inter_cert = test_build_x509_cert_der(
            &[0x99, 0x02],
            "Attacker Self-Signed Root CA",
            "Android StrongBox Intermediate CA",
            "20240601000000Z",
            "20340601000000Z",
            &inter_spki,
            &[test_der_basic_constraints_ext(true)],
            TestCertSigner::P256(&attacker_root_sk),
        );
        let fresh_nonce = "112233445566778899aabbccddeeff00";
        let fresh_sha = sha256_bytes(
            build_android_key_attestation_challenge_transcript("pixel-9", "android", fresh_nonce)
                .as_bytes(),
        );
        let attacker_leaf = test_build_x509_cert_der(
            &[0x99, 0x03],
            "Android StrongBox Intermediate CA",
            "Android Keystore Leaf",
            "20250101000000Z",
            "20340101000000Z",
            &leaf_spki,
            &[
                test_der_basic_constraints_ext(false),
                test_der_android_key_desc_ext(2, 2, &fresh_sha),
            ],
            TestCertSigner::P256(&inter_sk),
        );
        let forged_root_proof = HardwareBiometricAttestationProof {
            algorithm: BIOMETRIC_ALG_P256_ECDSA_SHA256.to_string(),
            biometric_pubkey_hex: hex_encode(&leaf_pk),
            key_provenance: "strongbox".to_string(),
            hardware_backed: true,
            attestation_format: Some(ATTESTATION_FORMAT_ANDROID_KEY_X509_V1.to_string()),
            x509_chain_der_hex: vec![
                hex_encode(&attacker_leaf),
                hex_encode(&attacker_inter_cert),
                hex_encode(&attacker_root_cert),
            ],
            challenge_nonce_hex: Some(fresh_nonce.to_string()),
            ..Default::default()
        };
        assert!(
            forged_root_proof
                .verify_platform_for_device("pixel-9", "android")
                .is_err(),
            "self-signed unpinned X.509 top cert must fail closed in verify_platform_for_device"
        );
        let empty_revoked = BTreeSet::new();
        let unpinned_policy = AttestationVerificationPolicy {
            now_unix_secs: 1_780_000_000,
            trusted_roots_p256: &[],
            trusted_roots_spki_sha256: &[],
            trusted_root_certs_der: &[],
            require_enrolled_root: false,
            revoked_serials: &empty_revoked,
            expected_apple_rp_id_hash: None,
            expected_android_package_name: Some("design.selfware.substrate"),
        };
        let unpinned_x509 = forged_root_proof
            .verify_for_device_with_policy("pixel-9", "android", &unpinned_policy)
            .expect("explicit unpinned X.509 structural check");
        assert!(
            !unpinned_x509.hardware_attested,
            "anchorless self-signed top cert must NEVER report hardware_attested = true"
        );
    }

    #[test]
    fn apple_app_attest_rejects_none_or_mismatched_rp_id_hash_unconditionally() {
        let cred_sk = [0x71u8; 32];
        let bio_sk = [0x82u8; 32];
        let app_id = "TEAM999999.design.selfware.substrate";
        let proof = test_make_apple_app_attest_proof("iphone-16-pro", app_id, &cred_sk, &bio_sk);
        let ok_res = proof
            .verify_platform_for_device("iphone-16-pro", "ios")
            .expect("canonical Selfware App ID + pinned root must pass");
        assert!(ok_res.hardware_attested);

        // 1. Even with `require_enrolled_root: false`, `expected_apple_rp_id_hash: None` MUST fail closed!
        let empty_revoked = BTreeSet::new();
        let none_rp_policy = AttestationVerificationPolicy {
            now_unix_secs: 1_780_000_000,
            trusted_roots_p256: &[],
            trusted_roots_spki_sha256: &[],
            trusted_root_certs_der: &[],
            require_enrolled_root: false,
            revoked_serials: &empty_revoked,
            expected_apple_rp_id_hash: None,
            expected_android_package_name: None,
        };
        let none_err = proof
            .verify_for_device_with_policy("iphone-16-pro", "ios", &none_rp_policy)
            .expect_err("None expected_apple_rp_id_hash must fail closed unconditionally");
        assert!(none_err.contains("expected_apple_rp_id_hash"), "{none_err}");

        // 2. All-zero or mismatched `expected_apple_rp_id_hash` MUST fail closed!
        let zero_rp_policy = AttestationVerificationPolicy {
            expected_apple_rp_id_hash: Some([0u8; 32]),
            ..none_rp_policy
        };
        assert!(proof
            .verify_for_device_with_policy("iphone-16-pro", "ios", &zero_rp_policy)
            .is_err());
        let mismatch_rp_policy = AttestationVerificationPolicy {
            expected_apple_rp_id_hash: Some(sha256_bytes(b"TEAM999999.com.evil.other")),
            ..none_rp_policy
        };
        assert!(proof
            .verify_for_device_with_policy("iphone-16-pro", "ios", &mismatch_rp_policy)
            .is_err());

        // 3. Foreign bundle ID in `test_make_apple_app_attest_proof` MUST fail `verify_platform_for_device`!
        let foreign_proof = test_make_apple_app_attest_proof(
            "iphone-16-pro",
            "EVIL999999.com.attacker.spoof",
            &cred_sk,
            &bio_sk,
        );
        assert!(
            foreign_proof
                .verify_platform_for_device("iphone-16-pro", "ios")
                .is_err(),
            "foreign bundle ID must fail default canonical RP-ID check"
        );
    }

    #[test]
    fn bp2_3_verify_paired_ack_signature_enforces_v2_nonce_and_rejects_pre_revocation_replay() {
        let desktop_sk = [0x44u8; 32];
        let desktop_pk = ed25519_public_key(&desktop_sk);
        let device_sk = [0x55u8; 32];
        let device_pk = ed25519_public_key(&device_sk);
        let device_pk_hex = hex_encode(&device_pk);
        let ts_ms = 1_785_000_123_456u64;

        let nonce_1 = "0123456789abcdef0123456789abcdef";
        let nonce_2 = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";

        // (a) Desktop v2 pair-ack verifies in mobile `verify_paired_ack_signature` with matching nonce (`Ok(2)`).
        let desktop_v2_tx_1 =
            build_paired_ack_transcript_v2("seeker-01", &device_pk_hex, ts_ms, nonce_1);
        assert_eq!(
            desktop_v2_tx_1,
            format!("selfware-mesh-paired-ack:v2:seeker-01:{device_pk_hex}:{ts_ms}:{nonce_1}")
        );
        let desktop_v2_sig_1 = ed25519_sign(&desktop_sk, desktop_v2_tx_1.as_bytes());

        let ver = verify_paired_ack_signature(
            &desktop_pk,
            "seeker-01",
            &device_pk_hex.to_ascii_uppercase(),
            ts_ms,
            Some(&nonce_1.to_ascii_uppercase()),
            &desktop_v2_sig_1,
        )
        .expect("matching v2 pair-ack nonce must verify");
        assert_eq!(ver, 2);

        // Legacy v1 verifies ONLY when `expected_request_nonce_hex` is `None`.
        let desktop_v1_tx = build_paired_ack_transcript("seeker-01", &device_pk_hex, ts_ms);
        let desktop_v1_sig = ed25519_sign(&desktop_sk, desktop_v1_tx.as_bytes());
        assert_eq!(
            verify_paired_ack_signature(
                &desktop_pk,
                "seeker-01",
                &device_pk_hex,
                ts_ms,
                None,
                &desktop_v1_sig
            )
            .expect("legacy v1 pair-ack without nonce"),
            1
        );

        // (b) Replaying an older pre-revocation pair-ack (either legacy v1 OR older v2 signed over `nonce_1`)
        //     against a new pairing request nonce (`nonce_2`) MUST fail closed!
        assert!(
            verify_paired_ack_signature(
                &desktop_pk,
                "seeker-01",
                &device_pk_hex,
                ts_ms,
                Some(nonce_2),
                &desktop_v2_sig_1
            )
            .is_err(),
            "pre-revocation v2 pair-ack signed over older nonce must fail closed against new nonce"
        );
        assert!(
            verify_paired_ack_signature(
                &desktop_pk,
                "seeker-01",
                &device_pk_hex,
                ts_ms,
                Some(nonce_1),
                &desktop_v1_sig
            )
            .is_err(),
            "replayed v1 pair-ack must be rejected whenever expected_request_nonce_hex is Some"
        );

        // Empty `Some("")`, malformed non-hex, <32 chars, >128 chars must all fail closed without v1 downgrade!
        for bad_nonce in [
            "",
            "   ",
            "0123456789abcdef0123456789abcde",
            "0123456789abcdef0123456789abcdeg",
            &"a".repeat(129),
        ] {
            assert!(
                verify_paired_ack_signature(
                    &desktop_pk,
                    "seeker-01",
                    &device_pk_hex,
                    ts_ms,
                    Some(bad_nonce),
                    &desktop_v1_sig
                )
                .is_err(),
                "malformed nonce '{bad_nonce}' must fail closed"
            );
        }
    }

    #[test]
    fn p3_parse_and_verify_mesh_poll_response_enforces_target_device_audience_binding() {
        let desktop_sk = [0x66u8; 32];
        let desktop_pk = ed25519_public_key(&desktop_sk);
        let desktop_pk_hex = hex_encode(&desktop_pk);
        let desktop_fp_hex = ed25519_fingerprint_hex(&desktop_pk);
        let payload_sha = sha256_hex(b"cargo test --workspace");
        let req_ts = 1_785_100_000_000u64;
        let polled_at = 1_785_100_000_050u64;

        let polled_card = VerifiedPolledApprovalCard {
            approval_id: "appr_aud_01".to_string(),
            payload_sha256: payload_sha.clone(),
            biometric_challenge_nonce: "chal_aud_11223344".to_string(),
            expires_at_ms: polled_at + 60_000,
            toctou_mode: MeshApprovalToctouMode::Closure,
            tool_name: Some("shell_exec".to_string()),
            target_device_id: Some("iphone-16-pro".to_string()),
        };
        let card_for_digest: VerifiedMeshPendingApprovalCard = polled_card.clone().into();
        let digest = compute_poll_approvals_digest_sha256(std::slice::from_ref(&card_for_digest));

        // 1. Matching `target_device_id == expected_device_id` verifies cleanly.
        let ok_tx =
            build_poll_approvals_ack_transcript("iphone-16-pro", req_ts, polled_at, 1, &digest);
        let ok_sig = hex_encode(&ed25519_sign(&desktop_sk, ok_tx.as_bytes()));
        let ok_json = serde_json::json!({
            "approvals": [polled_card],
            "count": 1,
            "request_ts_ms": req_ts,
            "device_id": "iphone-16-pro",
            "polled_at_unix_ms": polled_at,
            "approvals_digest_sha256": digest,
            "desktop_public_key_hex": desktop_pk_hex,
            "desktop_fingerprint_hex": desktop_fp_hex,
            "desktop_signature_hex": ok_sig,
            "cloud_bytes_sent": 0,
        })
        .to_string();
        let verified =
            parse_and_verify_mesh_poll_response(&ok_json, &desktop_pk_hex, "iphone-16-pro", req_ts)
                .expect("matching audience-bound poll card must verify");
        assert_eq!(verified.count, 1);
        assert_eq!(verified.approvals[0].approval_id, "appr_aud_01");

        // 2. Mismatched `target_device_id` (even when desktop signed the poll envelope for `seeker-02`)
        //    MUST be rejected on mobile with `"poll card audience mismatch"`!
        let mis_tx =
            build_poll_approvals_ack_transcript("seeker-02", req_ts, polled_at, 1, &digest);
        let mis_sig = hex_encode(&ed25519_sign(&desktop_sk, mis_tx.as_bytes()));
        let mis_json = serde_json::json!({
            "approvals": [{
                "approval_id": "appr_aud_01",
                "payload_sha256": payload_sha,
                "biometric_challenge_nonce": "chal_aud_11223344",
                "expires_at_ms": polled_at + 60_000,
                "toctou_mode": "closure",
                "tool_name": "shell_exec",
                "target_device_id": "iphone-16-pro",
            }],
            "count": 1,
            "request_ts_ms": req_ts,
            "device_id": "seeker-02",
            "polled_at_unix_ms": polled_at,
            "approvals_digest_sha256": digest,
            "desktop_public_key_hex": desktop_pk_hex,
            "desktop_fingerprint_hex": desktop_fp_hex,
            "desktop_signature_hex": mis_sig,
            "cloud_bytes_sent": 0,
        })
        .to_string();
        let err =
            parse_and_verify_mesh_poll_response(&mis_json, &desktop_pk_hex, "seeker-02", req_ts)
                .expect_err("audience-mismatched poll card must fail closed");
        assert!(
            err.contains("poll card audience mismatch"),
            "expected 'poll card audience mismatch', got: {err}"
        );
    }

    #[test]
    fn p1_5_canonical_mesh_protocol_golden_vectors_v2_conformance() {
        let raw_fixture =
            include_str!("../../../tests/fixtures/mesh_protocol_golden_vectors_v2.json");
        let doc: serde_json::Value =
            serde_json::from_str(raw_fixture).expect("parse mesh_protocol_golden_vectors_v2.json");
        assert_eq!(doc["schema_version"], "selfware_mesh_golden_vectors_v2");

        let desktop_seed =
            hex_decode_exact::<32>(doc["desktop_ed25519_seed_hex"].as_str().unwrap()).unwrap();
        let desktop_pk_hex = doc["desktop_public_key_hex"].as_str().unwrap();
        let desktop_fp_hex = doc["desktop_fingerprint_hex"].as_str().unwrap();
        let desktop_pk = ed25519_public_key(&desktop_seed);
        assert_eq!(hex_encode(&desktop_pk), desktop_pk_hex);
        assert_eq!(ed25519_fingerprint_hex(&desktop_pk), desktop_fp_hex);

        let device_id = doc["device_id"].as_str().unwrap();
        assert_eq!(device_id, "golden-seeker-01");
        let device_seed =
            hex_decode_exact::<32>(doc["device_ed25519_seed_hex"].as_str().unwrap()).unwrap();
        let device_pk_hex = doc["device_public_key_hex"].as_str().unwrap();
        let device_pk = ed25519_public_key(&device_seed);
        assert_eq!(hex_encode(&device_pk), device_pk_hex);

        let bio_pk_raw = hex_decode(
            doc["biometric_p256_pubkey_uncompressed_hex"]
                .as_str()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(bio_pk_raw.len(), 65);
        assert_eq!(bio_pk_raw[0], 0x04);
        assert!(p256_normalize_uncompressed_pubkey(&bio_pk_raw).is_some());

        // 1. `pair_ack_v1` & `pair_ack_v2` via `verify_paired_ack_signature`
        let pair_v1 = &doc["pair_ack_v1"];
        let ts_v1 = pair_v1["timestamp_ms"].as_u64().unwrap();
        let sig_v1 =
            hex_decode_exact::<64>(pair_v1["desktop_signature_hex"].as_str().unwrap()).unwrap();
        assert_eq!(
            pair_v1["transcript"].as_str().unwrap(),
            build_paired_ack_transcript(device_id, device_pk_hex, ts_v1)
        );
        assert_eq!(
            verify_paired_ack_signature(
                &desktop_pk,
                device_id,
                device_pk_hex,
                ts_v1,
                None,
                &sig_v1
            ),
            Ok(1)
        );

        let pair_v2 = &doc["pair_ack_v2"];
        let ts_v2 = pair_v2["timestamp_ms"].as_u64().unwrap();
        let nonce_v2 = pair_v2["request_challenge_nonce"].as_str().unwrap();
        let sig_v2 =
            hex_decode_exact::<64>(pair_v2["desktop_signature_hex"].as_str().unwrap()).unwrap();
        assert_eq!(
            pair_v2["transcript"].as_str().unwrap(),
            build_paired_ack_transcript_v2(device_id, device_pk_hex, ts_v2, nonce_v2)
        );
        assert_eq!(
            verify_paired_ack_signature(
                &desktop_pk,
                device_id,
                device_pk_hex,
                ts_v2,
                Some(nonce_v2),
                &sig_v2
            ),
            Ok(2)
        );
        // Replaying `v1` signature when `v2` challenge nonce is expected must fail closed.
        assert!(verify_paired_ack_signature(
            &desktop_pk,
            device_id,
            device_pk_hex,
            ts_v1,
            Some(nonce_v2),
            &sig_v1
        )
        .is_err());

        // 2. `poll_ack_v1` via `parse_and_verify_mesh_poll_response`
        let poll_v1 = &doc["poll_ack_v1"];
        let poll_req_ts = poll_v1["request_ts_ms"].as_u64().unwrap();
        let poll_resp_str = serde_json::to_string(&poll_v1["response_json"]).unwrap();
        let verified_poll = parse_and_verify_mesh_poll_response(
            &poll_resp_str,
            desktop_pk_hex,
            device_id,
            poll_req_ts,
        )
        .expect("poll_ack_v1 golden vector must verify");
        assert_eq!(verified_poll.count, 2);
        assert_eq!(
            verified_poll.approvals[0].toctou_mode,
            MeshApprovalToctouMode::WorkspaceFiles
        );
        assert_eq!(
            verified_poll.approvals[1].toctou_mode,
            MeshApprovalToctouMode::Closure
        );
        assert_eq!(
            verified_poll.approvals_digest_sha256,
            poll_v1["approvals_digest_sha256"].as_str().unwrap()
        );
        assert_eq!(
            verified_poll.desktop_signature_hex,
            poll_v1["desktop_signature_hex"].as_str().unwrap()
        );

        // 3. Positive `/decide` v2 golden vectors via `parse_and_verify_mesh_decision_ack`
        for (key, exp_dec, exp_mode, exp_toctou, exp_ws, exp_cl) in [
            (
                "decide_ack_v2_once_workspace",
                "once",
                MeshApprovalToctouMode::WorkspaceFiles,
                true,
                true,
                false,
            ),
            (
                "decide_ack_v2_once_closure",
                "once",
                MeshApprovalToctouMode::Closure,
                true,
                false,
                true,
            ),
            (
                "decide_ack_v2_deny",
                "deny",
                MeshApprovalToctouMode::WorkspaceFiles,
                false,
                false,
                false,
            ),
        ] {
            let entry = &doc[key];
            let resp_str = serde_json::to_string(&entry["response_json"]).unwrap();
            let appr_id = entry["approval_id"].as_str().unwrap();
            let payload_sha = entry["payload_sha256"].as_str().unwrap();
            let expires_ms = entry["expires_at_ms"].as_u64().unwrap();
            let commit_ms = entry["server_commit_timestamp_ms"].as_u64().unwrap();
            let ack = parse_and_verify_mesh_decision_ack(
                &resp_str,
                desktop_pk_hex,
                Some(appr_id),
                device_id,
                Some(exp_dec),
                Some(payload_sha),
                Some(expires_ms),
                Some(commit_ms),
            )
            .unwrap_or_else(|e| panic!("positive golden vector '{key}' failed verification: {e}"));
            assert_eq!(ack.decision, exp_dec);
            assert_eq!(ack.permission_answer, exp_dec);
            assert_eq!(ack.toctou_mode, exp_mode);
            assert_eq!(ack.toctou_verified, exp_toctou);
            assert_eq!(ack.workspace_toctou_verified, exp_ws);
            assert_eq!(ack.closure_toctou_verified, exp_cl);
            assert!(ack.hardware_attestation_verified);
            assert!(ack.biometric_verified);
        }

        // 4. Negative vectors: signed with valid desktop Ed25519 signatures, MUST still fail closed!
        let negs = &doc["negative_vectors"];
        for (neg_key, expected_err_substr) in [
            (
                "invalid_toctou_mode_git_tree_sha256",
                "unsupported /decide toctou_mode 'git_tree_sha256'",
            ),
            (
                "deny_with_false_hardware_attestation",
                "missing verified hardware biometric attestation flags",
            ),
        ] {
            let entry = &negs[neg_key];
            let tx = entry["transcript"].as_str().unwrap();
            let sig =
                hex_decode_exact::<64>(entry["desktop_signature_hex"].as_str().unwrap()).unwrap();
            assert!(
                ed25519_verify(&desktop_pk, tx.as_bytes(), &sig),
                "negative vector '{neg_key}' must carry a genuine desktop Ed25519 signature"
            );
            let resp_str = serde_json::to_string(&entry["response_json"]).unwrap();
            let err = parse_and_verify_mesh_decision_ack(
                &resp_str,
                desktop_pk_hex,
                entry["approval_id"].as_str(),
                device_id,
                entry["decision"].as_str(),
                entry["payload_sha256"].as_str(),
                entry["expires_at_ms"].as_u64(),
                entry["server_commit_timestamp_ms"].as_u64(),
            )
            .expect_err(&format!(
                "negative golden vector '{neg_key}' MUST fail closed"
            ));
            assert!(
                err.contains(expected_err_substr),
                "negative vector '{neg_key}' rejected with unexpected error '{err}' (expected substring '{expected_err_substr}')"
            );
        }
    }
}
