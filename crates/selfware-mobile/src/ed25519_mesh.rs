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

use std::fmt;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256, Sha512};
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

const fn default_hardware_backed_true() -> bool {
    true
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

/// Platform hardware-keystore / Secure-Enclave cryptographic attestation proof
/// binding a non-exportable NIST P-256 (`secp256r1`) biometric public key to `(device_id, platform)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareBiometricAttestationProof {
    /// Signature algorithm (`"p256_ecdsa_sha256"`).
    #[serde(default = "default_p256_algorithm", alias = "biometric_key_algorithm")]
    pub algorithm: String,
    /// Hex-encoded hardware biometric P-256 public key (`65`-byte uncompressed `04||X||Y`, `33`-byte compressed, or `91`-byte SPKI DER).
    #[serde(
        alias = "biometric_p256_pubkey_hex",
        alias = "p256_public_key_hex",
        alias = "biometric_p256_spki_hex"
    )]
    pub biometric_pubkey_hex: String,
    /// Hex-encoded P-256 public key of the enrolled/pinned platform hardware attestation root.
    #[serde(alias = "hardware_attestation_root_pubkey_hex")]
    pub attestation_root_pubkey_hex: String,
    /// Hex-encoded P-256 `ECDSA-SHA256` signature (ASN.1 DER or 64-byte raw `r||s`) by `attestation_root_pubkey_hex`
    /// over [`build_hardware_biometric_attestation_transcript`].
    #[serde(
        alias = "hardware_attestation_cert_signature_hex",
        alias = "attestation_signature_hex"
    )]
    pub attestation_cert_signature_hex: String,
    /// Hardware key provenance (`"secure_enclave"` | `"strongbox"` | `"hardware_tee"`).
    pub key_provenance: String,
    /// Hardware attestation statement confirming hardware-backed key isolation (`true` required).
    #[serde(default = "default_hardware_backed_true")]
    pub hardware_backed: bool,
}

impl HardwareBiometricAttestationProof {
    /// Return the canonical hardware key provenance (`"secure_enclave"`, `"strongbox"`, or `"hardware_tee"`).
    pub fn canonical_provenance(&self) -> Option<&'static str> {
        canonicalize_hardware_key_provenance(&self.key_provenance)
    }

    /// Cryptographically verify this hardware biometric attestation proof for `(device_id, platform)`,
    /// returning the normalized `65`-byte uncompressed biometric P-256 public key and root P-256 public key.
    pub fn verify_for_device(
        &self,
        device_id: &str,
        platform: &str,
    ) -> Result<([u8; 65], [u8; 65]), String> {
        if !self.hardware_backed {
            return Err("hardware_attestation requires hardware_backed == true".to_string());
        }
        if !is_supported_p256_biometric_algorithm(&self.algorithm) {
            return Err(format!(
                "unsupported biometric attestation algorithm '{}' (expected '{BIOMETRIC_ALG_P256_ECDSA_SHA256}')",
                self.algorithm
            ));
        }
        if canonicalize_hardware_key_provenance(&self.key_provenance).is_none() {
            return Err(format!(
                "disallowed biometric key_provenance '{}' (expected secure_enclave, strongbox, or hardware_tee)",
                self.key_provenance
            ));
        }
        let bio_raw = hex_decode(&self.biometric_pubkey_hex)
            .map_err(|e| format!("invalid biometric_pubkey_hex: {e}"))?;
        let bio_uncompressed = p256_normalize_uncompressed_pubkey(&bio_raw).ok_or_else(|| {
            "biometric_pubkey_hex is not a valid NIST P-256 curve point".to_string()
        })?;

        let root_raw = hex_decode(&self.attestation_root_pubkey_hex)
            .map_err(|e| format!("invalid attestation_root_pubkey_hex: {e}"))?;
        let root_uncompressed = p256_normalize_uncompressed_pubkey(&root_raw).ok_or_else(|| {
            "attestation_root_pubkey_hex is not a valid NIST P-256 curve point".to_string()
        })?;
        if ct_eq(&bio_uncompressed, &root_uncompressed) {
            return Err(
                "self-signed biometric key rejected: attestation_root_pubkey_hex must differ from biometric_pubkey_hex"
                    .to_string(),
            );
        }

        let cert_sig = hex_decode(&self.attestation_cert_signature_hex)
            .map_err(|e| format!("invalid attestation_cert_signature_hex: {e}"))?;

        let tx_supplied = build_hardware_biometric_attestation_transcript(
            device_id,
            platform,
            &self.biometric_pubkey_hex,
            true,
        );
        let canonical_bio_hex = hex_encode(&bio_uncompressed);
        let tx_canonical = build_hardware_biometric_attestation_transcript(
            device_id,
            platform,
            &canonical_bio_hex,
            true,
        );
        let sig_ok = p256_verify_sha256(&root_uncompressed, tx_supplied.as_bytes(), &cert_sig)
            || p256_verify_sha256(&root_uncompressed, tx_canonical.as_bytes(), &cert_sig);
        if !sig_ok {
            return Err(
                "P-256 ECDSA-SHA256 signature verification failed for hardware biometric attestation"
                    .to_string(),
            );
        }
        Ok((bio_uncompressed, root_uncompressed))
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
            self.version, &*sec_hex, self.fingerprint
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
mod tests {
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

        // HardwareBiometricAttestationProof positive & negative checks
        let root_sk = [0x37u8; 32];
        let root_pk = p256_public_key_uncompressed(&root_sk).expect("root pk");
        let bio_pk_hex = hex_encode(&pk_comp);
        let attest_tx =
            build_hardware_biometric_attestation_transcript("iphone-16", "ios", &bio_pk_hex, true);
        let attest_sig = p256_encode_der_signature(
            &p256_sign_sha256_rfc6979(&root_sk, attest_tx.as_bytes()).expect("sign attest"),
        );
        let proof = HardwareBiometricAttestationProof {
            algorithm: BIOMETRIC_ALG_P256_ECDSA_SHA256.to_string(),
            biometric_pubkey_hex: bio_pk_hex.clone(),
            attestation_root_pubkey_hex: hex_encode(&root_pk),
            attestation_cert_signature_hex: hex_encode(&attest_sig),
            key_provenance: "secure_enclave".to_string(),
            hardware_backed: true,
        };
        let (norm_bio, norm_root) = proof
            .verify_for_device("iphone-16", "ios")
            .expect("valid hardware attestation");
        assert_eq!(norm_bio, pk_uncomp);
        assert_eq!(norm_root, root_pk);

        // Wrong device_id, software provenance, or self-signed biometric key must fail closed.
        assert!(proof.verify_for_device("other-phone", "ios").is_err());
        let mut software_proof = proof.clone();
        software_proof.key_provenance = "software_keystore".to_string();
        assert!(software_proof
            .verify_for_device("iphone-16", "ios")
            .is_err());
    }
}
