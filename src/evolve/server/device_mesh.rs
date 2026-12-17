//! Sovereign Zero-Cloud Device Mesh Hub (`device_mesh`).
//!
//! Provides the desktop-side Axum state and handlers for private LAN / USB /
//! Tailscale pairing with `selfware-mobile`, using pure-Rust RFC 2104 `HMAC-SHA256`,
//! RFC 6238 6-digit `TOTP-SHA256`, and RFC 8032 `Ed25519` over `GF(2^255 - 19)`:
//! - `POST /api/mesh/pair`: `HMAC` + `TOTP` (with replay defense) + `Ed25519` public-key pin
//! - `POST /api/mesh/offload`: `Ed25519`-signed inference offload failing closed with
//!   `503 cloud_upstream_blocked` unless desktop upstream is `SovereignLoopback` or
//!   `PrivateLanCompute` (`cloud_bytes_sent == 0` invariant)
//! - `POST /api/mesh/vault/sync`: opaque `SWMV\x01` encrypted delta storage (`SHA-256`
//!   verified, `O_NOFOLLOW`, `0o600`) under `.selfware/mesh_vault/`
//! - `GET /api/mesh/approvals` & `POST /api/mesh/approvals/:id/decide`: TOCTOU-checked
//!   biometric-backed remote tool approval mapping strictly to `PermissionAnswer::{Deny, Once}`
//!   (never remote `EnableYolo`)

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::{
    extract::{ConnectInfo, DefaultBodyLimit, Path as AxumPath, Request, State},
    http::{HeaderMap, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use rand::Rng;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256, Sha512};
use tokio::sync::oneshot;
use zeroize::{Zeroize, Zeroizing};

use crate::boot::endpoint_scout::{classify_endpoint_privacy_tier, PrivacyTier};
use crate::safety::PermissionAnswer;

/// Default RFC 6238 TOTP step duration in seconds.
pub const DEFAULT_TOTP_STEP_SECS: u64 = 30;

/// Default allowed TOTP clock-skew steps (`±1` step).
pub const DEFAULT_TOTP_SKEW_STEPS: u64 = 1;

/// Maximum permitted timestamp clock skew on signed mesh requests (`±90` seconds).
pub const MAX_MESH_CLOCK_SKEW_MS: u64 = 90_000;

/// Maximum HTTP request body size accepted on `/api/mesh/*` routes (8 MiB).
pub const MAX_MESH_BODY_BYTES: usize = 8 * 1024 * 1024;

/// Maximum raw `SWMV\x01` encrypted vault delta size accepted per sync (4 MiB).
pub const MAX_SYNC_BLOB_BYTES: usize = 4 * 1024 * 1024;

/// Minimum valid `SWMV\x01` AES-256-GCM blob length (`4` magic + `1` ver + `12` nonce + `16` tag).
pub const MIN_SWMV_BLOB_BYTES: usize = 33;

/// Expected 5-byte magic + format-version prefix of encrypted mobile vault artifacts.
pub const SWMV_V1_HEADER: &[u8; 5] = b"SWMV\x01";

/// Canonical URI prefix for Selfware Sovereign Mesh QR pairing links.
pub const MESH_PAIRING_URI_PREFIX: &str = "selfware://mesh/pair?";

/// Header carrying the paired `device_id` on authenticated `GET /api/mesh/approvals` requests.
pub const HEADER_MESH_DEVICE: &str = "x-selfware-mesh-device";

/// Header carrying the Unix millisecond timestamp on `GET /api/mesh/approvals` requests.
pub const HEADER_MESH_TIMESTAMP: &str = "x-selfware-mesh-ts";

/// Header carrying the hex Ed25519 signature on `GET /api/mesh/approvals` requests.
pub const HEADER_MESH_SIGNATURE: &str = "x-selfware-mesh-sig";

/// Closed allowlist of hardware-backed biometric modalities accepted for remote approval.
pub const ALLOWED_BIOMETRIC_MODALITIES: &[&str] = &[
    "face_id",
    "touch_id",
    "optic_id",
    "biometric_strong",
    "fingerprint",
    "fingerprint_strongbox",
    "seed_vault_biometric",
];

type MeshApiError = (StatusCode, Json<Value>);
type MeshApiResult<T> = Result<T, MeshApiError>;

/// Typed error for serialized mesh pairing and vault state persistence operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MeshError {
    /// Safety invariant violation (symlink, hardlink, non-regular file, or invalid slug).
    SafetyRejected { code: &'static str, detail: String },
    /// Monotonic version regression (`incoming < committed` for vault slot or mesh state).
    VersionRegression { code: &'static str, detail: String },
    /// Replay or key-pin conflict (`totp_replay_rejected`, `device_key_pin_mismatch`).
    Conflict { code: &'static str, detail: String },
    /// Unpaired device or invalid signature.
    Unauthorized { code: &'static str, detail: String },
    /// Disk persistence, serialization, corruption, or advisory flock failure (`HTTP 500`).
    PersistenceFailed(String),
    /// In-process lock poisoned (`HTTP 500`).
    LockPoisoned(String),
}

impl MeshError {
    /// Map this typed error to its HTTP status code.
    pub const fn status_code(&self) -> StatusCode {
        match self {
            Self::SafetyRejected { .. } => StatusCode::FORBIDDEN,
            Self::VersionRegression { .. } | Self::Conflict { .. } => StatusCode::CONFLICT,
            Self::Unauthorized { .. } => StatusCode::UNAUTHORIZED,
            Self::PersistenceFailed(_) | Self::LockPoisoned(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    /// Map this typed error to its canonical wire error code.
    pub const fn error_code(&self) -> &'static str {
        match self {
            Self::SafetyRejected { code, .. }
            | Self::VersionRegression { code, .. }
            | Self::Conflict { code, .. }
            | Self::Unauthorized { code, .. } => code,
            Self::PersistenceFailed(_) => "mesh_persistence_failed",
            Self::LockPoisoned(_) => "lock_poisoned",
        }
    }

    /// Borrow the human-readable failure detail.
    pub fn detail(&self) -> &str {
        match self {
            Self::SafetyRejected { detail, .. }
            | Self::VersionRegression { detail, .. }
            | Self::Conflict { detail, .. }
            | Self::Unauthorized { detail, .. }
            | Self::PersistenceFailed(detail)
            | Self::LockPoisoned(detail) => detail.as_str(),
        }
    }

    fn into_api_error(self) -> MeshApiError {
        let status = self.status_code();
        let code = self.error_code();
        match self {
            Self::SafetyRejected { detail, .. }
            | Self::VersionRegression { detail, .. }
            | Self::Conflict { detail, .. }
            | Self::Unauthorized { detail, .. }
            | Self::PersistenceFailed(detail)
            | Self::LockPoisoned(detail) => mesh_error(status, code, detail),
        }
    }
}

impl fmt::Display for MeshError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.error_code(), self.detail())
    }
}

impl std::error::Error for MeshError {}

const MESH_STATE_SCHEMA_VERSION: u32 = 1;
const MESH_STATE_FILENAME: &str = "mesh_state.json";
const MESH_LOCK_FILENAME: &str = ".mesh_state.lock";
const MAX_MESH_STATE_FILE_BYTES: u64 = 4 * 1024 * 1024;

const MESH_IDENTITY_SCHEMA_VERSION: u32 = 1;
const MESH_IDENTITY_FILENAME: &str = "mesh_hub_identity.json";
const MESH_IDENTITY_LOCK_FILENAME: &str = ".mesh_hub_identity.lock";
const MAX_MESH_IDENTITY_FILE_BYTES: u64 = 16 * 1024;

fn default_mesh_state_schema_version() -> u32 {
    MESH_STATE_SCHEMA_VERSION
}

fn default_mesh_identity_schema_version() -> u32 {
    MESH_IDENTITY_SCHEMA_VERSION
}

#[derive(Serialize, Deserialize)]
struct PersistedMeshHubIdentityWire {
    #[serde(default = "default_mesh_identity_schema_version")]
    schema_version: u32,
    hub_id: String,
    hub_ed25519_seed_hex: String,
    pairing_secret_hex: String,
    created_at_ms: u64,
}

impl Drop for PersistedMeshHubIdentityWire {
    fn drop(&mut self) {
        self.hub_ed25519_seed_hex.zeroize();
        self.pairing_secret_hex.zeroize();
    }
}

struct LoadedMeshHubIdentity {
    hub_id: String,
    desktop_seed: Zeroizing<[u8; 32]>,
    pairing_secret: Zeroizing<[u8; 32]>,
    #[allow(dead_code)]
    created_at_ms: u64,
}

fn hex_nibble_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn hex_decode_exact_zeroizing<const N: usize>(raw: &str) -> Result<Zeroizing<[u8; N]>, String> {
    let trimmed = raw.trim().as_bytes();
    if trimmed.len() != N * 2 {
        return Err(format!(
            "expected {} hex chars ({N} bytes), got {}",
            N * 2,
            trimmed.len()
        ));
    }
    let mut out = Zeroizing::new([0u8; N]);
    for (idx, slot) in out.iter_mut().enumerate() {
        let hi = hex_nibble_val(trimmed[idx * 2])
            .ok_or_else(|| format!("invalid hex byte at offset {}", idx * 2))?;
        let lo = hex_nibble_val(trimmed[idx * 2 + 1])
            .ok_or_else(|| format!("invalid hex byte at offset {}", idx * 2 + 1))?;
        *slot = (hi << 4) | lo;
    }
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct PersistedVaultSlot {
    device_id: String,
    app_id: String,
    artifact_kind: String,
    version: u64,
    #[serde(default)]
    blob_sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PersistedMeshState {
    #[serde(default = "default_mesh_state_schema_version")]
    schema_version: u32,
    state_version: u64,
    #[serde(default)]
    paired_devices: BTreeMap<String, PairedDevice>,
    #[serde(default)]
    trusted_attestation_roots_p256_hex: BTreeMap<String, String>,
    #[serde(default)]
    highest_consumed_totp_step: Option<u64>,
    #[serde(default)]
    vault_slots: Vec<PersistedVaultSlot>,
}

impl Default for PersistedMeshState {
    fn default() -> Self {
        Self {
            schema_version: MESH_STATE_SCHEMA_VERSION,
            state_version: 0,
            paired_devices: BTreeMap::new(),
            trusted_attestation_roots_p256_hex: BTreeMap::new(),
            highest_consumed_totp_step: None,
            vault_slots: Vec::new(),
        }
    }
}

fn process_mesh_op_lock(project_root: &Path) -> Result<Arc<Mutex<()>>, MeshError> {
    static LOCKS: std::sync::OnceLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> =
        std::sync::OnceLock::new();
    let registry = LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let key = fs::canonicalize(project_root).unwrap_or_else(|_| project_root.to_path_buf());
    let mut map = registry
        .lock()
        .map_err(|_| MeshError::LockPoisoned("mesh process lock registry poisoned".to_string()))?;
    Ok(Arc::clone(
        map.entry(key).or_insert_with(|| Arc::new(Mutex::new(()))),
    ))
}

fn mesh_error(status: StatusCode, code: &str, detail: impl Into<String>) -> MeshApiError {
    (
        status,
        Json(json!({
            "error": code,
            "detail": detail.into(),
            "cloud_bytes_sent": 0,
        })),
    )
}

fn mesh_toctou_error(status: StatusCode, code: &str, detail: impl Into<String>) -> MeshApiError {
    (
        status,
        Json(json!({
            "error": code,
            "detail": detail.into(),
            "toctou_verified": false,
            "cloud_bytes_sent": 0,
        })),
    )
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u128::from(u64::MAX)) as u64
}

/// Compare two byte slices in constant time with respect to their contents.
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

/// Compute the 32-byte `SHA-256` digest of `data`.
pub fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    out.copy_from_slice(&Sha256::digest(data));
    out
}

/// Compute the 64-character lowercase hexadecimal `SHA-256` digest of `data`.
pub fn sha256_hex(data: &[u8]) -> String {
    hex::encode(sha256_bytes(data))
}

/// Decode an ASCII hexadecimal string into an exact `[u8; N]` byte array.
pub fn hex_decode_exact<const N: usize>(raw: &str) -> Result<[u8; N], String> {
    let trimmed = raw.trim();
    if trimmed.len() != N * 2 {
        return Err(format!(
            "expected {} hex chars ({N} bytes), got {}",
            N * 2,
            trimmed.len()
        ));
    }
    let decoded = hex::decode(trimmed).map_err(|e| format!("invalid hex: {e}"))?;
    let mut out = [0u8; N];
    out.copy_from_slice(&decoded);
    Ok(out)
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
pub fn totp_6digit(secret: &[u8], unix_ms: u64, step_secs: u64) -> String {
    let step = step_secs.max(1);
    let counter = (unix_ms / 1000) / step;
    totp_6digit_for_counter(secret, counter)
}

/// Verify an RFC 6238 6-digit `TOTP-SHA256` `code` within `±skew_steps`, returning the matched step.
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
        if ct_eq(expected.as_bytes(), candidate.as_bytes())
            && matched.is_none_or(|prev| counter.abs_diff(center) < prev.abs_diff(center))
        {
            matched = Some(counter);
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

/// Build the canonical transcript signed by the desktop hub in `POST /api/mesh/pair` responses.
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

/// Build the canonical transcript signed by a paired device's transport Ed25519 key
/// during `POST /api/mesh/pair` to enroll its dedicated hardware-biometric Ed25519 public key.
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
/// Ed25519 key (Secure Enclave / StrongBox) over the server-issued `biometric_challenge_nonce`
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
// Pure-Rust NIST P-256 (`secp256r1`) ECDSA-SHA256 & Hardware Attestation (`P0 #1`)
// ============================================================================

/// Canonical algorithm identifier for hardware-backed NIST P-256 `ECDSA-SHA256` biometric keys.
pub const BIOMETRIC_ALG_P256_ECDSA_SHA256: &str = "p256_ecdsa_sha256";

const P256_SPKI_UNCOMPRESSED_PREFIX: [u8; 26] = [
    0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a,
    0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
];

const P256_ZERO: [u64; 4] = [0, 0, 0, 0];
const P256_ONE: [u64; 4] = [1, 0, 0, 0];

const P256_P: [u64; 4] = [
    0xffff_ffff_ffff_ffff,
    0x0000_0000_ffff_ffff,
    0x0000_0000_0000_0000,
    0xffff_ffff_0000_0001,
];
const P256_P_MINUS_2: [u64; 4] = [
    0xffff_ffff_ffff_fffd,
    0x0000_0000_ffff_ffff,
    0x0000_0000_0000_0000,
    0xffff_ffff_0000_0001,
];
const P256_P_PLUS_1_DIV_4: [u64; 4] = [
    0x0000_0000_0000_0000,
    0x0000_0000_4000_0000,
    0x4000_0000_0000_0000,
    0x3fff_ffff_c000_0000,
];
const P256_B: [u64; 4] = [
    0x3bce_3c3e_27d2_604b,
    0x651d_06b0_cc53_b0f6,
    0xb3eb_bd55_7698_86bc,
    0x5ac6_35d8_aa3a_93e7,
];
const P256_N: [u64; 4] = [
    0xf3b9_cac2_fc63_2551,
    0xbce6_faad_a717_9e84,
    0xffff_ffff_ffff_ffff,
    0xffff_ffff_0000_0000,
];
const P256_N_MINUS_2: [u64; 4] = [
    0xf3b9_cac2_fc63_254f,
    0xbce6_faad_a717_9e84,
    0xffff_ffff_ffff_ffff,
    0xffff_ffff_0000_0000,
];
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

/// Normalize a platform hardware key provenance claim (`"secure_enclave"`, `"strongbox"`,
/// `"hardware_tee"`, or platform-suffixed variants) into its canonical provenance tag,
/// returning `None` for any software, simulator, migrated, or unattested key origin.
pub fn canonicalize_hardware_key_provenance(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "secure_enclave" | "secure_enclave_hardware" => Some("secure_enclave"),
        "strongbox" | "strongbox_hardware" => Some("strongbox"),
        "hardware_tee" | "tee_hardware" => Some("hardware_tee"),
        _ => None,
    }
}

/// Return `true` iff `raw` identifies NIST P-256 `ECDSA-SHA256`.
pub fn is_supported_p256_biometric_algorithm(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "p256_ecdsa_sha256" | "ecdsa_p256_sha256"
    )
}

fn p256_u256_from_be(bytes: &[u8; 32]) -> [u64; 4] {
    let mut out = [0u64; 4];
    for (i, slot) in out.iter_mut().enumerate() {
        let off = (3 - i) * 8;
        let mut buf = [0u8; 8];
        buf.copy_from_slice(&bytes[off..off + 8]);
        *slot = u64::from_be_bytes(buf);
    }
    out
}

fn p256_u256_to_be(v: [u64; 4]) -> [u8; 32] {
    let mut out = [0u8; 32];
    for (i, &limb) in v.iter().enumerate() {
        let off = (3 - i) * 8;
        out[off..off + 8].copy_from_slice(&limb.to_be_bytes());
    }
    out
}

fn p256_u256_is_zero(a: [u64; 4]) -> bool {
    (a[0] | a[1] | a[2] | a[3]) == 0
}

fn p256_u256_eq(a: [u64; 4], b: [u64; 4]) -> bool {
    ((a[0] ^ b[0]) | (a[1] ^ b[1]) | (a[2] ^ b[2]) | (a[3] ^ b[3])) == 0
}

fn p256_u256_lt(a: [u64; 4], b: [u64; 4]) -> bool {
    for i in (0..4).rev() {
        if a[i] < b[i] {
            return true;
        }
        if a[i] > b[i] {
            return false;
        }
    }
    false
}

fn p256_u256_cond_sub_with_carry(val: [u64; 4], carry: u64, m: [u64; 4]) -> [u64; 4] {
    let mut diff = [0u64; 4];
    let mut borrow = 0u128;
    for i in 0..4 {
        let lhs = u128::from(val[i]);
        let rhs = u128::from(m[i]) + borrow;
        diff[i] = lhs.wrapping_sub(rhs) as u64;
        borrow = u128::from(lhs < rhs);
    }
    let underflow = u64::from(carry == 0 && borrow != 0);
    let keep_val_mask = 0u64.wrapping_sub(underflow);
    [
        diff[0] ^ (keep_val_mask & (val[0] ^ diff[0])),
        diff[1] ^ (keep_val_mask & (val[1] ^ diff[1])),
        diff[2] ^ (keep_val_mask & (val[2] ^ diff[2])),
        diff[3] ^ (keep_val_mask & (val[3] ^ diff[3])),
    ]
}

fn p256_u256_add_mod(a: [u64; 4], b: [u64; 4], m: [u64; 4]) -> [u64; 4] {
    let mut sum = [0u64; 4];
    let mut carry = 0u128;
    for i in 0..4 {
        let t = u128::from(a[i]) + u128::from(b[i]) + carry;
        sum[i] = t as u64;
        carry = t >> 64;
    }
    p256_u256_cond_sub_with_carry(sum, carry as u64, m)
}

fn p256_u256_sub_mod(a: [u64; 4], b: [u64; 4], m: [u64; 4]) -> [u64; 4] {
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

fn p256_u256_mul_mod(a: [u64; 4], b: [u64; 4], m: [u64; 4]) -> [u64; 4] {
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
    let mut rem = p256_u256_cond_sub_with_carry(hi, 0, m);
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
            rem = p256_u256_cond_sub_with_carry(shifted, top_carry, m);
        }
    }
    rem
}

fn p256_u256_pow_mod(mut base: [u64; 4], exp: [u64; 4], m: [u64; 4]) -> [u64; 4] {
    let mut acc = P256_ONE;
    for &word in &exp {
        for bit in 0..64 {
            if ((word >> bit) & 1) == 1 {
                acc = p256_u256_mul_mod(acc, base, m);
            }
            base = p256_u256_mul_mod(base, base, m);
        }
    }
    acc
}

#[derive(Clone, Copy)]
struct P256JacPoint {
    x: [u64; 4],
    y: [u64; 4],
    z: [u64; 4],
    infinity: bool,
}

impl P256JacPoint {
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
    p256_u256_add_mod(a, a, P256_P)
}

fn p256_fp_triple(a: [u64; 4]) -> [u64; 4] {
    p256_u256_add_mod(p256_fp_double(a), a, P256_P)
}

fn p256_jac_double(p: P256JacPoint) -> P256JacPoint {
    if p.infinity || p256_u256_is_zero(p.z) || p256_u256_is_zero(p.y) {
        return P256JacPoint::INFINITY;
    }
    let delta = p256_u256_mul_mod(p.z, p.z, P256_P);
    let gamma = p256_u256_mul_mod(p.y, p.y, P256_P);
    let beta = p256_u256_mul_mod(p.x, gamma, P256_P);
    let x_minus_d = p256_u256_sub_mod(p.x, delta, P256_P);
    let x_plus_d = p256_u256_add_mod(p.x, delta, P256_P);
    let alpha = p256_fp_triple(p256_u256_mul_mod(x_minus_d, x_plus_d, P256_P));

    let four_beta = p256_fp_double(p256_fp_double(beta));
    let eight_beta = p256_fp_double(four_beta);
    let alpha_sq = p256_u256_mul_mod(alpha, alpha, P256_P);
    let x3 = p256_u256_sub_mod(alpha_sq, eight_beta, P256_P);
    let z3 = p256_fp_double(p256_u256_mul_mod(p.y, p.z, P256_P));

    let gamma_sq = p256_u256_mul_mod(gamma, gamma, P256_P);
    let eight_gamma_sq = p256_fp_double(p256_fp_double(p256_fp_double(gamma_sq)));
    let y3 = p256_u256_sub_mod(
        p256_u256_mul_mod(alpha, p256_u256_sub_mod(four_beta, x3, P256_P), P256_P),
        eight_gamma_sq,
        P256_P,
    );
    P256JacPoint {
        x: x3,
        y: y3,
        z: z3,
        infinity: false,
    }
}

fn p256_jac_add(p: P256JacPoint, q: P256JacPoint) -> P256JacPoint {
    if p.infinity || p256_u256_is_zero(p.z) {
        return q;
    }
    if q.infinity || p256_u256_is_zero(q.z) {
        return p;
    }
    let z1_sq = p256_u256_mul_mod(p.z, p.z, P256_P);
    let z2_sq = p256_u256_mul_mod(q.z, q.z, P256_P);
    let u1 = p256_u256_mul_mod(p.x, z2_sq, P256_P);
    let u2 = p256_u256_mul_mod(q.x, z1_sq, P256_P);
    let s1 = p256_u256_mul_mod(p.y, p256_u256_mul_mod(z2_sq, q.z, P256_P), P256_P);
    let s2 = p256_u256_mul_mod(q.y, p256_u256_mul_mod(z1_sq, p.z, P256_P), P256_P);

    if p256_u256_eq(u1, u2) {
        if p256_u256_eq(s1, s2) {
            return p256_jac_double(p);
        }
        return P256JacPoint::INFINITY;
    }

    let h = p256_u256_sub_mod(u2, u1, P256_P);
    let r = p256_u256_sub_mod(s2, s1, P256_P);
    let h_sq = p256_u256_mul_mod(h, h, P256_P);
    let h_cu = p256_u256_mul_mod(h_sq, h, P256_P);
    let v = p256_u256_mul_mod(u1, h_sq, P256_P);
    let r_sq = p256_u256_mul_mod(r, r, P256_P);
    let x3 = p256_u256_sub_mod(
        p256_u256_sub_mod(r_sq, h_cu, P256_P),
        p256_fp_double(v),
        P256_P,
    );
    let y3 = p256_u256_sub_mod(
        p256_u256_mul_mod(r, p256_u256_sub_mod(v, x3, P256_P), P256_P),
        p256_u256_mul_mod(s1, h_cu, P256_P),
        P256_P,
    );
    let z3 = p256_u256_mul_mod(p256_u256_mul_mod(p.z, q.z, P256_P), h, P256_P);
    P256JacPoint {
        x: x3,
        y: y3,
        z: z3,
        infinity: false,
    }
}

fn p256_jac_scalar_mul(scalar: [u64; 4], base: P256JacPoint) -> P256JacPoint {
    let mut acc = P256JacPoint::INFINITY;
    let mut addend = base;
    for &word in &scalar {
        for bit in 0..64 {
            if ((word >> bit) & 1) == 1 {
                acc = p256_jac_add(acc, addend);
            }
            addend = p256_jac_double(addend);
        }
    }
    acc
}

fn p256_jac_to_affine(p: P256JacPoint) -> Option<([u64; 4], [u64; 4])> {
    if p.infinity || p256_u256_is_zero(p.z) {
        return None;
    }
    let z_inv = p256_u256_pow_mod(p.z, P256_P_MINUS_2, P256_P);
    let z_inv2 = p256_u256_mul_mod(z_inv, z_inv, P256_P);
    let z_inv3 = p256_u256_mul_mod(z_inv2, z_inv, P256_P);
    Some((
        p256_u256_mul_mod(p.x, z_inv2, P256_P),
        p256_u256_mul_mod(p.y, z_inv3, P256_P),
    ))
}

fn p256_rhs_from_x(x: [u64; 4]) -> [u64; 4] {
    let x2 = p256_u256_mul_mod(x, x, P256_P);
    let x3 = p256_u256_mul_mod(x2, x, P256_P);
    let three_x = p256_fp_triple(x);
    p256_u256_add_mod(p256_u256_sub_mod(x3, three_x, P256_P), P256_B, P256_P)
}

fn p256_decode_pubkey_point(pubkey: &[u8]) -> Option<P256JacPoint> {
    let sec1 = if pubkey.len() == 91 && pubkey.starts_with(&P256_SPKI_UNCOMPRESSED_PREFIX) {
        &pubkey[26..]
    } else {
        pubkey
    };
    match sec1.len() {
        65 => {
            if sec1[0] != 0x04 {
                return None;
            }
            let mut xb = [0u8; 32];
            let mut yb = [0u8; 32];
            xb.copy_from_slice(&sec1[1..33]);
            yb.copy_from_slice(&sec1[33..65]);
            let x = p256_u256_from_be(&xb);
            let y = p256_u256_from_be(&yb);
            if !p256_u256_lt(x, P256_P) || !p256_u256_lt(y, P256_P) {
                return None;
            }
            let y2 = p256_u256_mul_mod(y, y, P256_P);
            if !p256_u256_eq(y2, p256_rhs_from_x(x)) {
                return None;
            }
            Some(P256JacPoint {
                x,
                y,
                z: P256_ONE,
                infinity: false,
            })
        }
        33 => {
            let tag = sec1[0];
            if tag != 0x02 && tag != 0x03 {
                return None;
            }
            let mut xb = [0u8; 32];
            xb.copy_from_slice(&sec1[1..33]);
            let x = p256_u256_from_be(&xb);
            if !p256_u256_lt(x, P256_P) {
                return None;
            }
            let rhs = p256_rhs_from_x(x);
            let mut y = p256_u256_pow_mod(rhs, P256_P_PLUS_1_DIV_4, P256_P);
            if !p256_u256_eq(p256_u256_mul_mod(y, y, P256_P), rhs) {
                return None;
            }
            let want_odd = (tag & 1) == 1;
            let is_odd = (y[0] & 1) == 1;
            if is_odd != want_odd {
                y = p256_u256_sub_mod(P256_ZERO, y, P256_P);
            }
            Some(P256JacPoint {
                x,
                y,
                z: P256_ONE,
                infinity: false,
            })
        }
        _ => None,
    }
}

/// Normalize a valid SEC 1 uncompressed (`65B`), compressed (`33B`), or SPKI DER (`91B`)
/// NIST P-256 public key into canonical `65`-byte uncompressed `0x04 || X || Y` form.
pub fn p256_normalize_uncompressed_pubkey(pubkey: &[u8]) -> Option<[u8; 65]> {
    let pt = p256_decode_pubkey_point(pubkey)?;
    let (ax, ay) = p256_jac_to_affine(pt)?;
    let mut out = [0u8; 65];
    out[0] = 0x04;
    out[1..33].copy_from_slice(&p256_u256_to_be(ax));
    out[33..65].copy_from_slice(&p256_u256_to_be(ay));
    Some(out)
}

/// Derive the `65`-byte uncompressed SEC 1 NIST P-256 public key (`0x04 || X || Y`) from a
/// `32`-byte big-endian private scalar (`1 <= d < n`).
pub fn p256_public_key_uncompressed(private_scalar_be: &[u8; 32]) -> Option<[u8; 65]> {
    let d = Zeroizing::new(p256_u256_from_be(private_scalar_be));
    if p256_u256_is_zero(*d) || !p256_u256_lt(*d, P256_N) {
        return None;
    }
    let pt = p256_jac_scalar_mul(*d, P256JacPoint::GENERATOR);
    let (ax, ay) = p256_jac_to_affine(pt)?;
    let mut out = [0u8; 65];
    out[0] = 0x04;
    out[1..33].copy_from_slice(&p256_u256_to_be(ax));
    out[33..65].copy_from_slice(&p256_u256_to_be(ay));
    Some(out)
}

fn p256_parse_der_integer_32(input: &[u8]) -> Option<([u8; 32], &[u8])> {
    if input.len() < 3 || input[0] != 0x02 {
        return None;
    }
    let len = input[1] as usize;
    if len == 0 || len > 33 || (len & 0x80) != 0 || input.len() < 2 + len {
        return None;
    }
    let body = &input[2..2 + len];
    let rest = &input[2 + len..];
    if (body[0] & 0x80) != 0 {
        return None;
    }
    if body.len() > 1 && body[0] == 0x00 && (body[1] & 0x80) == 0 {
        return None;
    }
    let stripped = if body[0] == 0x00 { &body[1..] } else { body };
    if stripped.is_empty() || stripped.len() > 32 {
        return None;
    }
    let mut out = [0u8; 32];
    out[32 - stripped.len()..].copy_from_slice(stripped);
    Some((out, rest))
}

fn p256_parse_sig_rs(sig: &[u8]) -> Option<([u64; 4], [u64; 4])> {
    let (rb, sb) = if sig.len() == 64 && sig[0] != 0x30 {
        let mut r = [0u8; 32];
        let mut s = [0u8; 32];
        r.copy_from_slice(&sig[..32]);
        s.copy_from_slice(&sig[32..64]);
        (r, s)
    } else {
        if sig.len() < 8 || sig[0] != 0x30 {
            return None;
        }
        let seq_len = sig[1] as usize;
        if (seq_len & 0x80) != 0 || sig.len() != 2 + seq_len {
            return None;
        }
        let (r, rem) = p256_parse_der_integer_32(&sig[2..])?;
        let (s, tail) = p256_parse_der_integer_32(rem)?;
        if !tail.is_empty() {
            return None;
        }
        (r, s)
    };
    let r = p256_u256_from_be(&rb);
    let s = p256_u256_from_be(&sb);
    if p256_u256_is_zero(r)
        || p256_u256_is_zero(s)
        || !p256_u256_lt(r, P256_N)
        || !p256_u256_lt(s, P256_N)
    {
        return None;
    }
    Some((r, s))
}

/// Verify a NIST P-256 (`secp256r1`) `ECDSA-SHA256` signature (ASN.1 DER or `64`-byte raw `r || s`)
/// over `message` against an uncompressed (`65B`), compressed (`33B`), or SPKI DER (`91B`) public key.
pub fn p256_verify_sha256(
    uncompressed_or_compressed_pubkey: &[u8],
    message: &[u8],
    der_or_raw_r_s_sig: &[u8],
) -> bool {
    let Some(q_point) = p256_decode_pubkey_point(uncompressed_or_compressed_pubkey) else {
        return false;
    };
    let Some((r, s)) = p256_parse_sig_rs(der_or_raw_r_s_sig) else {
        return false;
    };
    let digest = sha256_bytes(message);
    let z = p256_u256_cond_sub_with_carry(p256_u256_from_be(&digest), 0, P256_N);
    let w = p256_u256_pow_mod(s, P256_N_MINUS_2, P256_N);
    let u1 = p256_u256_mul_mod(z, w, P256_N);
    let u2 = p256_u256_mul_mod(r, w, P256_N);

    let p1 = p256_jac_scalar_mul(u1, P256JacPoint::GENERATOR);
    let p2 = p256_jac_scalar_mul(u2, q_point);
    let sum = p256_jac_add(p1, p2);
    let Some((rx, _ry)) = p256_jac_to_affine(sum) else {
        return false;
    };
    let v = p256_u256_cond_sub_with_carry(rx, 0, P256_N);
    p256_u256_eq(v, r)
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
    let x = Zeroizing::new(p256_u256_from_be(private_scalar_be));
    if p256_u256_is_zero(*x) || !p256_u256_lt(*x, P256_N) {
        return None;
    }
    let h1 = sha256_bytes(message);
    let z1 = p256_u256_cond_sub_with_carry(p256_u256_from_be(&h1), 0, P256_N);
    let x_octets = Zeroizing::new(p256_u256_to_be(*x));
    let h1_octets = p256_u256_to_be(z1);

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
        let k = Zeroizing::new(p256_u256_from_be(&v));
        if !p256_u256_is_zero(*k) && p256_u256_lt(*k, P256_N) {
            let r_pt = p256_jac_scalar_mul(*k, P256JacPoint::GENERATOR);
            if let Some((rx, _ry)) = p256_jac_to_affine(r_pt) {
                let r = p256_u256_cond_sub_with_carry(rx, 0, P256_N);
                if !p256_u256_is_zero(r) {
                    let k_inv = Zeroizing::new(p256_u256_pow_mod(*k, P256_N_MINUS_2, P256_N));
                    let rx_prod = Zeroizing::new(p256_u256_mul_mod(r, *x, P256_N));
                    let sum = Zeroizing::new(p256_u256_add_mod(z1, *rx_prod, P256_N));
                    let s = p256_u256_mul_mod(*k_inv, *sum, P256_N);
                    if !p256_u256_is_zero(s) {
                        let mut sig = [0u8; 64];
                        sig[..32].copy_from_slice(&p256_u256_to_be(r));
                        sig[32..64].copy_from_slice(&p256_u256_to_be(s));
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

fn default_p256_alg() -> String {
    BIOMETRIC_ALG_P256_ECDSA_SHA256.to_string()
}

const fn default_hw_backed_true() -> bool {
    true
}

/// Build the canonical hardware attestation transcript signed by a platform hardware attestation
/// root key (`attestation_root_pubkey_hex`) binding `(device_id, platform, biometric_pubkey_hex, hardware_backed=true)`.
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

/// Wire envelope for platform hardware-keystore / Secure-Enclave cryptographic attestation
/// submitted during `POST /api/mesh/pair` (`P0 #1`, 1:1 wire-compatible with `selfware_mobile::HardwareBiometricAttestationProof`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareBiometricAttestationEnvelope {
    /// Signature algorithm (`"p256_ecdsa_sha256"` or `"ecdsa_p256_sha256"`).
    #[serde(default = "default_p256_alg", alias = "biometric_key_algorithm")]
    pub algorithm: String,
    /// Hex-encoded hardware biometric NIST P-256 public key (`65B` uncompressed, `33B` compressed, or `91B` SPKI DER).
    #[serde(
        alias = "biometric_p256_pubkey_hex",
        alias = "p256_public_key_hex",
        alias = "biometric_p256_spki_hex"
    )]
    pub biometric_pubkey_hex: String,
    /// Hex-encoded P-256 public key of the enrolled/pinned platform hardware attestation root.
    #[serde(alias = "hardware_attestation_root_pubkey_hex")]
    pub attestation_root_pubkey_hex: String,
    /// Hex-encoded P-256 `ECDSA-SHA256` signature (ASN.1 DER or `64B` raw `r||s`) by `attestation_root_pubkey_hex`
    /// over [`build_hardware_biometric_attestation_transcript`].
    #[serde(
        alias = "hardware_attestation_cert_signature_hex",
        alias = "attestation_signature_hex"
    )]
    pub attestation_cert_signature_hex: String,
    /// Hardware key provenance (`"secure_enclave"`, `"strongbox"`, `"hardware_tee"`).
    pub key_provenance: String,
    /// Attested hardware isolation flag (`true` required).
    #[serde(default = "default_hw_backed_true")]
    pub hardware_backed: bool,
}

impl HardwareBiometricAttestationEnvelope {
    /// Cryptographically verify this attestation envelope for `(device_id, platform)`,
    /// returning `(normalized_bio_p256_65b, normalized_root_p256_65b, canonical_provenance)`.
    pub fn verify_for_device(
        &self,
        device_id: &str,
        platform: &str,
    ) -> Result<([u8; 65], [u8; 65], &'static str), String> {
        if !self.hardware_backed {
            return Err(
                "biometric_hardware_attestation requires hardware_backed == true".to_string(),
            );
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
        let bio_raw = hex::decode(self.biometric_pubkey_hex.trim())
            .map_err(|e| format!("invalid biometric_pubkey_hex: {e}"))?;
        let bio_uncompressed = p256_normalize_uncompressed_pubkey(&bio_raw).ok_or_else(|| {
            "biometric_pubkey_hex is not a valid NIST P-256 curve point".to_string()
        })?;

        let root_raw = hex::decode(self.attestation_root_pubkey_hex.trim())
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

        let cert_sig = hex::decode(self.attestation_cert_signature_hex.trim())
            .map_err(|e| format!("invalid attestation_cert_signature_hex: {e}"))?;
        let tx_supplied = build_hardware_biometric_attestation_transcript(
            device_id,
            platform,
            &self.biometric_pubkey_hex,
            true,
        );
        let canonical_bio_hex = hex::encode(bio_uncompressed);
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
                "P-256 ECDSA-SHA256 signature verification failed for biometric_hardware_attestation"
                    .to_string(),
            );
        }
        Ok((bio_uncompressed, root_uncompressed, canonical_prov))
    }
}

fn is_imds_ipv4(ip: Ipv4Addr) -> bool {
    ip.is_link_local() || ip == Ipv4Addr::new(100, 100, 100, 200)
}

fn is_allowed_ipv4(ip: Ipv4Addr) -> bool {
    if ip.is_unspecified() || ip.is_broadcast() || ip.is_multicast() || is_imds_ipv4(ip) {
        return false;
    }
    if ip.is_loopback() {
        return true;
    }
    let [a, b, _, _] = ip.octets();
    a == 10
        || (a == 172 && (16..=31).contains(&b))
        || (a == 192 && b == 168)
        || (a == 100 && (64..=127).contains(&b))
}

/// Return `true` iff `ip` belongs to the sovereign device mesh boundary:
/// loopback (`127.0.0.0/8`, `::1`), RFC1918 (`10.0.0.0/8`, `172.16.0.0/12`,
/// `192.168.0.0/16`), Tailscale CGNAT (`100.64.0.0/10` excluding `100.100.100.200`),
/// or IPv6 ULA (`fc00::/7` excluding `fd00:ec2::254`).
///
/// Explicitly rejects `169.254.0.0/16` link-local/IMDS, `fe80::/10`, unspecified,
/// multicast, and all public internet IPs.
pub fn is_allowed_mesh_peer_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_allowed_ipv4(v4),
        IpAddr::V6(v6) => {
            if v6.is_unspecified() || v6.is_multicast() {
                return false;
            }
            if v6 == Ipv6Addr::new(0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254) {
                return false;
            }
            if v6.is_loopback() {
                return true;
            }
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_allowed_ipv4(mapped);
            }
            let seg0 = v6.segments()[0];
            if (seg0 & 0xffc0) == 0xfe80 {
                return false;
            }
            // Reject legacy IPv4-compatible `::a.b.c.d` forms outside `::1`.
            if v6.segments()[..6] == [0, 0, 0, 0, 0, 0] {
                return false;
            }
            (seg0 & 0xfe00) == 0xfc00
        }
    }
}

/// Return `true` when `ip` is IPv4 or IPv6 loopback (including `::ffff:127.0.0.0/8`).
pub fn is_loopback_peer_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => {
            v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
    }
}

/// Return `true` iff `path` is a canonical `/api/mesh/*` URI path free of traversal tokens.
pub fn is_mesh_api_path(path: &str) -> bool {
    if !path.starts_with("/api/mesh/") {
        return false;
    }
    let lower = path.to_ascii_lowercase();
    if path.contains('\\')
        || path.contains('\0')
        || lower.contains("%2e")
        || lower.contains("%2f")
        || lower.contains("%5c")
    {
        return false;
    }
    path.split('/').all(|seg| seg != "..")
}

/// Axum middleware isolating non-loopback LAN/Tailscale peers strictly to `/api/mesh/*`
/// and blocking IMDS or public peer IPs on all routes.
pub async fn enforce_lan_surface_isolation(request: Request, next: Next) -> Response {
    if let Some(peer_ip) = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ci| ci.0.ip())
    {
        if !is_loopback_peer_ip(peer_ip) {
            if !is_allowed_mesh_peer_ip(peer_ip) {
                return mesh_error(
                    StatusCode::FORBIDDEN,
                    "disallowed_mesh_peer_ip",
                    "peer IP is outside sovereign loopback/RFC1918/Tailscale-CGNAT/ULA boundary",
                )
                .into_response();
            }
            if !is_mesh_api_path(request.uri().path()) {
                return mesh_error(
                    StatusCode::FORBIDDEN,
                    "lan_surface_isolated",
                    "non-loopback mesh peers are isolated strictly to /api/mesh/* endpoints",
                )
                .into_response();
            }
        }
    }
    next.run(request).await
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

/// Desktop bootstrap material for QR / URI pairing (`selfware mobile pair [--qr]`).
#[derive(Clone)]
pub struct MeshBootstrap {
    /// Pairing protocol version (`1`).
    pub version: u32,
    /// Persistent desktop hub identifier (`hub_<32-hex>`).
    pub hub_id: String,
    /// Desktop mesh HTTP(S) base endpoint URL.
    pub endpoint: String,
    /// Desktop node's 32-byte Ed25519 public key.
    pub desktop_public_key: [u8; 32],
    /// Lowercase 64-character hex of `desktop_public_key`.
    pub desktop_public_key_hex: String,
    /// Lowercase 64-character `SHA-256` fingerprint of `desktop_public_key`.
    pub fingerprint_hex: String,
    /// RFC 6238 TOTP step size in seconds (`30`).
    pub totp_step_secs: u64,
    shared_secret: Zeroizing<[u8; 32]>,
}

impl fmt::Debug for MeshBootstrap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MeshBootstrap")
            .field("version", &self.version)
            .field("hub_id", &self.hub_id)
            .field("endpoint", &self.endpoint)
            .field("desktop_public_key_hex", &self.desktop_public_key_hex)
            .field("fingerprint_hex", &self.fingerprint_hex)
            .field("totp_step_secs", &self.totp_step_secs)
            .field("shared_secret", &"<redacted-zeroizing-32B>")
            .finish()
    }
}

impl MeshBootstrap {
    /// Borrow the 32-byte shared pairing secret (`HMAC-SHA256` + `TOTP`).
    pub fn shared_secret(&self) -> &[u8; 32] {
        &self.shared_secret
    }

    /// Format the `selfware://mesh/pair?v=1&ep=...&pk=...&sec=...&fp=...` QR pairing URI.
    pub fn pairing_uri(&self) -> Zeroizing<String> {
        let ep_enc = percent_encode_query_component(self.endpoint.trim_end_matches('/'));
        let sec_hex = Zeroizing::new(hex::encode(*self.shared_secret));
        Zeroizing::new(format!(
            "{MESH_PAIRING_URI_PREFIX}v={}&ep={ep_enc}&pk={}&sec={}&fp={}",
            self.version, self.desktop_public_key_hex, &*sec_hex, self.fingerprint_hex
        ))
    }

    /// Compute the current 6-digit `TOTP-SHA256` pairing code at `unix_ms`.
    pub fn totp_code_at(&self, unix_ms: u64) -> String {
        totp_6digit(&*self.shared_secret, unix_ms, self.totp_step_secs)
    }
}

/// Metadata and pinned Ed25519 identity for a paired mobile device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairedDevice {
    /// Validated mobile device identifier (`[a-zA-Z0-9][a-zA-Z0-9._-]{1,63}`).
    pub device_id: String,
    /// Sanitized human-readable device name.
    pub device_name: String,
    /// Mobile OS / hardware platform label (e.g. `"ios"`, `"android"`, `"seeker"`).
    pub platform: String,
    /// Pinned 32-byte Ed25519 verifying key.
    pub ed25519_public_key: [u8; 32],
    /// Lowercase 64-character hex of `ed25519_public_key`.
    pub public_key_hex: String,
    /// Lowercase 64-character `SHA-256` fingerprint of `ed25519_public_key`.
    pub fingerprint_hex: String,
    /// Dedicated hardware-keystore / Secure-Enclave biometric Ed25519 public key (legacy/unattested).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub biometric_public_key: Option<[u8; 32]>,
    /// Dedicated hardware-attested NIST P-256 (`secp256r1`) `65`-byte uncompressed biometric public key (`04 || X || Y`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub biometric_p256_public_key: Option<Vec<u8>>,
    /// Lowercase hex of the enrolled biometric public key (`130`-char hex for P-256 `65B` uncompressed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub biometric_public_key_hex: Option<String>,
    /// Enrolled biometric signature algorithm (`"p256_ecdsa_sha256"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub biometric_key_algorithm: Option<String>,
    /// Verified hardware key provenance (`"secure_enclave"`, `"strongbox"`, or `"hardware_tee"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub biometric_key_provenance: Option<String>,
    /// Verified platform attestation root P-256 public key hex that signed this device's biometric key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub biometric_attestation_root_hex: Option<String>,
    /// True ONLY when the biometric P-256 public key passed cryptographic verification against an enrolled trusted hardware attestation root (`P0 #1`).
    #[serde(default)]
    pub biometric_hardware_attested: bool,
    /// Unix timestamp in milliseconds when initial pairing completed.
    pub paired_at_ms: u64,
    /// Unix timestamp in milliseconds of the last verified signed request.
    pub last_seen_ms: u64,
    /// Optional peer IP address recorded during pairing.
    pub peer_ip: Option<String>,
}

/// Remote mobile approval decision, strictly bounded to `Deny` or `Once` (never `EnableYolo`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDecision {
    /// Reject execution of the staged tool call.
    #[serde(alias = "Deny", alias = "reject")]
    Deny,
    /// Approve a single execution (`PermissionAnswer::Once`).
    #[serde(alias = "Once", alias = "approve_once")]
    Once,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DecisionParseError {
    ForbiddenEscalation,
    InvalidDecision,
}

impl ApprovalDecision {
    /// Return the canonical lowercase string included in Ed25519 decision transcripts.
    pub const fn as_canonical_str(self) -> &'static str {
        match self {
            Self::Deny => "deny",
            Self::Once => "once",
        }
    }

    /// Map strictly to [`PermissionAnswer::Deny`] or [`PermissionAnswer::Once`].
    pub const fn to_permission_answer(self) -> PermissionAnswer {
        match self {
            Self::Deny => PermissionAnswer::Deny,
            Self::Once => PermissionAnswer::Once,
        }
    }

    fn parse_wire(raw: &str) -> Result<Self, DecisionParseError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "deny" | "reject" => Ok(Self::Deny),
            "once" | "approve_once" => Ok(Self::Once),
            "enable_yolo" | "yolo" | "always" | "always_tool" | "shell_rule" => {
                Err(DecisionParseError::ForbiddenEscalation)
            }
            _ => Err(DecisionParseError::InvalidDecision),
        }
    }
}

/// Lifecycle state of a [`PendingApprovalCard`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalCardStatus {
    /// Waiting for biometric-signed decision from a paired device.
    Pending,
    /// Cryptographically decided (`Deny` or `Once`).
    Decided,
    /// Expired past `expires_at_ms` without a decision.
    Expired,
}

/// Cryptographically verified resolution record attached to a decided approval card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifiedApprovalResolution {
    /// Verified decision (`Deny` or `Once`).
    pub decision: ApprovalDecision,
    /// Paired `device_id` whose pinned transport and biometric Ed25519 keys signed the decision.
    pub decided_by_device_id: String,
    /// Hardware biometric modality cryptographically attested by `biometric_assertion_sig_hex`.
    pub biometric_modality: String,
    /// Lowercase 64-character hex of the dedicated hardware-biometric Ed25519 public key.
    pub biometric_public_key_hex: String,
    /// Server-issued challenge nonce signed by the hardware-biometric Ed25519 key.
    pub biometric_challenge_nonce: String,
    /// Lowercase 128-character hex of the verified 64-byte hardware-biometric Ed25519 signature.
    pub biometric_assertion_sig_hex: String,
    /// Client timestamp (ms) bound into the verified signatures.
    pub decided_at_ms: u64,
    /// Exact `SHA-256` payload digest re-computed live at decision time against TOCTOU mutation.
    pub payload_sha256: String,
    /// True ONLY when a `WorkspaceFileRevalidator` re-read the workspace file via `O_NOFOLLOW` under the decision lock.
    pub toctou_verified: bool,
    /// True when the enrolled biometric Ed25519 signature over the server challenge nonce verified.
    #[serde(default)]
    pub biometric_key_signature_valid: bool,
    /// True ONLY when both `biometric_key_signature_valid` AND platform hardware-keystore attestation are verified.
    #[serde(default)]
    pub biometric_verified: bool,
    /// Lowercase 128-character hex of the verified 64-byte transport Ed25519 signature.
    pub signature_hex: String,
}

/// Staged desktop action awaiting remote biometric approval on a paired mobile device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingApprovalCard {
    /// Unique approval card identifier (`[a-zA-Z0-9_-]{4,64}`).
    pub approval_id: String,
    /// Tool name awaiting confirmation (e.g. `"shell_exec"`, `"file_edit"`).
    pub tool_name: String,
    /// Short bracketed risk classification (e.g. `"[writes workspace]"`).
    pub risk_label: String,
    /// Sanitized one-line summary of the proposed action.
    pub summary: String,
    /// Bounded sanitized diff or command preview rendered on the mobile screen.
    pub diff_or_preview: String,
    /// Lowercase 64-char `SHA-256` of the canonical target state + tool arguments at staging.
    pub payload_sha256: String,
    /// Server-issued 32-char lowercase hex challenge nonce required in the hardware-biometric assertion.
    pub biometric_challenge_nonce: String,
    /// Unix millisecond creation timestamp.
    pub created_at_ms: u64,
    /// Unix millisecond expiration deadline.
    pub expires_at_ms: u64,
    /// Current card status.
    pub status: ApprovalCardStatus,
    /// Populated once a valid biometric-signed decision is recorded.
    pub resolution: Option<VerifiedApprovalResolution>,
}

/// Input draft for staging a new [`PendingApprovalCard`] on [`DeviceMeshHub`].
#[derive(Debug, Clone)]
pub struct ApprovalCardDraft {
    /// Unique approval ID (or empty to auto-generate a random 32-hex ID).
    pub approval_id: String,
    /// Tool name awaiting confirmation.
    pub tool_name: String,
    /// Risk label (`"[runs command]"`, `"[writes workspace]"`, etc.).
    pub risk_label: String,
    /// Sanitized summary line.
    pub summary: String,
    /// Bounded diff or argument preview.
    pub diff_or_preview: String,
    /// Canonical payload bytes hashed with `SHA-256` for TOCTOU verification.
    pub canonical_payload: Vec<u8>,
    /// Time-to-live in milliseconds (clamped to `5_000..=900_000`).
    pub ttl_ms: u64,
}

/// Auditable privacy and mesh telemetry snapshot (`cloud_bytes_sent` is strictly `0`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeshTelemetrySnapshot {
    /// Number of currently paired mobile devices.
    pub paired_device_count: usize,
    /// Total bytes sent to cloud upstreams via mesh offload (ALWAYS `0`).
    pub cloud_bytes_sent: u64,
    /// Measured request bytes received over private LAN / loopback mesh endpoints.
    pub lan_bytes_received: u64,
    /// Measured response bytes transmitted over private LAN / loopback mesh endpoints.
    pub lan_bytes_sent: u64,
    /// Count of offload attempts blocked because desktop upstream was non-LAN/cloud.
    pub cloud_egress_blocks: u64,
    /// Count of pairing attempts blocked by TOTP step replay protection.
    pub totp_replay_blocks: u64,
    /// Count of remote approval decisions blocked due to TOCTOU payload hash drift.
    pub toctou_blocks: u64,
    /// Count of stored opaque `SWMV\x01` vault artifacts.
    pub synced_vault_artifacts: usize,
}

/// Wire request body for `POST /api/mesh/pair`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairDeviceRequest {
    /// Mobile device identifier (`[a-zA-Z0-9][a-zA-Z0-9._-]{1,63}`).
    pub device_id: String,
    /// Human-readable device label.
    pub device_name: String,
    /// Mobile OS / hardware platform (`"ios"`, `"android"`, `"seeker"`).
    pub platform: String,
    /// 64-char hex 32-byte Ed25519 public key generated inside mobile Secure Enclave/StrongBox.
    pub device_public_key_hex: String,
    /// 6-digit RFC 6238 `TOTP-SHA256` code.
    pub totp_code: String,
    /// Client Unix millisecond timestamp.
    pub timestamp_ms: u64,
    /// 64-char hex `HMAC-SHA256(shared_secret, pair_transcript)`.
    pub hmac_hex: String,
    /// 128-char hex 64-byte Ed25519 signature over `pair_transcript`.
    pub device_signature_hex: String,
    /// Optional hex dedicated hardware-biometric public key (`65B` uncompressed P-256 or legacy `32B`, distinct from `device_public_key_hex`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub biometric_pubkey_hex: Option<String>,
    /// Optional biometric signature algorithm (`"p256_ecdsa_sha256"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub biometric_key_algorithm: Option<String>,
    /// Optional 128-char hex Ed25519 signature by `device_public_key_hex` over `build_biometric_key_bind_transcript(...)`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub biometric_key_bind_sig_hex: Option<String>,
    /// Optional cryptographic platform hardware-keystore / Secure-Enclave P-256 attestation envelope (`P0 #1`).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        alias = "hardware_attestation"
    )]
    pub biometric_hardware_attestation: Option<HardwareBiometricAttestationEnvelope>,
}

/// Wire request body for `POST /api/mesh/offload`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeshOffloadRequest {
    /// Paired `device_id`.
    pub device_id: String,
    /// Unique request nonce (`[a-zA-Z0-9_-]{8,64}`) guarding against replay.
    pub request_id: String,
    /// Client Unix millisecond timestamp.
    pub timestamp_ms: u64,
    /// Optional local model override; defaults to desktop's configured local model.
    #[serde(default)]
    pub model: Option<String>,
    /// Optional system prompt.
    #[serde(default)]
    pub system_prompt: Option<String>,
    /// User / builder prompt to evaluate on the desktop sovereign compute node.
    pub prompt: String,
    /// Optional max completion tokens (`1..=4096`).
    #[serde(default)]
    pub max_tokens: Option<usize>,
    /// Optional sampling temperature (`0.0..=2.0`).
    #[serde(default)]
    pub temperature: Option<f32>,
    /// 128-char hex 64-byte Ed25519 signature over `build_offload_transcript(...)`.
    pub signature_hex: String,
}

/// Output produced by a sovereign local/LAN inference backend for `POST /api/mesh/offload`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OffloadInferenceOutput {
    /// Assistant completion text.
    pub content: String,
    /// Local model identifier that served the completion.
    pub model: String,
    /// Measured prompt token count.
    pub prompt_tokens: usize,
    /// Measured completion token count.
    pub completion_tokens: usize,
}

/// Wire request body for `POST /api/mesh/vault/sync`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeshVaultSyncRequest {
    /// Paired `device_id`.
    pub device_id: String,
    /// Validated Micro-App identifier (`[a-z0-9][a-z0-9_-]{1,62}`).
    pub app_id: String,
    /// Vault artifact slot (`"bundle"`, `"data"`, or `"snapshot_v<N>"`).
    pub artifact_kind: String,
    /// Monotonically non-decreasing artifact version.
    pub version: u64,
    /// Hex-encoded opaque `SWMV\x01` AES-256-GCM ciphertext blob.
    pub blob_hex: String,
    /// Lowercase 64-char `SHA-256` digest of the raw decoded `SWMV\x01` blob bytes.
    pub blob_sha256: String,
    /// Client Unix millisecond timestamp.
    pub timestamp_ms: u64,
    /// 128-char hex Ed25519 signature over `build_vault_sync_transcript(...)`.
    pub signature_hex: String,
}

/// Wire request body for `POST /api/mesh/approvals/:id/decide`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecideApprovalRequest {
    /// Paired `device_id` submitting the decision.
    pub device_id: String,
    /// `SHA-256` payload digest presented on the phone screen during biometric prompt.
    pub payload_sha256: String,
    /// Requested decision (`"deny"` or `"once"`; `"enable_yolo"` is rejected `403`).
    pub decision: String,
    /// Client Unix millisecond timestamp.
    pub timestamp_ms: u64,
    /// Hardware biometric modality (`"face_id"`, `"touch_id"`, `"biometric_strong"`, etc.).
    pub biometric_modality: String,
    /// 128-char hex Ed25519 signature over `approval_id:payload_sha256:decision:ts:biometric_modality`.
    pub signature_hex: String,
    /// Optional hex dedicated hardware-biometric public key (must match device's enrolled P-256 biometric key and differ from transport key).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        alias = "biometric_p256_pubkey_hex"
    )]
    pub biometric_pubkey_hex: Option<String>,
    /// Optional biometric signature algorithm (`"p256_ecdsa_sha256"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub biometric_key_algorithm: Option<String>,
    /// Server-issued challenge nonce from `PendingApprovalCard.biometric_challenge_nonce`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub biometric_challenge_nonce: Option<String>,
    /// Hex NIST P-256 `ECDSA-SHA256` signature (ASN.1 DER or `64B` raw `r||s`) by the hardware-biometric key over `build_biometric_assertion_transcript(...)`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        alias = "biometric_p256_sig_der_hex",
        alias = "biometric_assertion_p256_sig_hex"
    )]
    pub biometric_assertion_sig_hex: Option<String>,
}

type LocalOffloadFn =
    Arc<dyn Fn(&MeshOffloadRequest) -> Result<OffloadInferenceOutput, String> + Send + Sync>;
type ToctouRevalidatorFn = Arc<dyn Fn() -> Result<String, String> + Send + Sync>;

#[derive(Clone)]
struct WorkspaceFileRevalidator {
    target_file: PathBuf,
    canonical_args: Vec<u8>,
}

/// Read regular single-link workspace target bytes via `O_NOFOLLOW` combined with
/// `canonical_args` for live TOCTOU staging and locked decision-time re-hashing.
pub fn read_regular_workspace_payload(
    target_file: &Path,
    canonical_args: &[u8],
) -> Result<Vec<u8>, String> {
    let mut file_bytes =
        crate::tools::file::read_regular_single_link_bytes_capped(target_file, 64 * 1024 * 1024)
            .map_err(|e| {
                format!(
                    "failed to read regular workspace target {}: {e}",
                    target_file.display()
                )
            })?;
    file_bytes.push(0);
    file_bytes.extend_from_slice(canonical_args);
    Ok(file_bytes)
}

fn validate_slug_id(raw: &str, min_len: usize, max_len: usize) -> bool {
    let bytes = raw.as_bytes();
    if bytes.len() < min_len || bytes.len() > max_len {
        return false;
    }
    if !bytes[0].is_ascii_alphanumeric() {
        return false;
    }
    bytes
        .iter()
        .all(|&b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        && !raw.contains("..")
}

fn validate_app_slug(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    (2..=63).contains(&bytes.len())
        && (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
        && bytes
            .iter()
            .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
}

fn validate_artifact_kind(raw: &str) -> bool {
    if matches!(raw, "bundle" | "data" | "snapshot") {
        return true;
    }
    raw.strip_prefix("snapshot_v").is_some_and(|ver| {
        !ver.is_empty() && ver.len() <= 12 && ver.bytes().all(|b| b.is_ascii_digit())
    })
}

fn sanitize_display_text(raw: &str, max_chars: usize) -> String {
    raw.chars()
        .filter(|c| !c.is_control())
        .take(max_chars)
        .collect::<String>()
        .trim()
        .to_string()
}

struct HubState {
    lan_mesh_enabled: bool,
    upstream_endpoint: String,
    configured_model: String,
    state_version: u64,
    identity_load_error: Option<MeshError>,
    persisted_load_error: Option<String>,
    paired_devices: BTreeMap<String, PairedDevice>,
    trusted_attestation_roots_p256: BTreeMap<String, [u8; 65]>,
    highest_consumed_totp_step: Option<u64>,
    consumed_totp_steps: HashSet<u64>,
    consumed_totp_order: VecDeque<u64>,
    seen_request_nonces: HashSet<String>,
    seen_nonce_order: VecDeque<String>,
    approvals: BTreeMap<String, PendingApprovalCard>,
    approval_waiters: HashMap<String, oneshot::Sender<PermissionAnswer>>,
    toctou_revalidators: HashMap<String, ToctouRevalidatorFn>,
    workspace_file_revalidators: HashMap<String, WorkspaceFileRevalidator>,
    mutated_payload_hashes: HashMap<String, String>,
    vault_versions: BTreeMap<(String, String, String), u64>,
    vault_digests: BTreeMap<(String, String, String), String>,
    lan_bytes_received: u64,
    lan_bytes_sent: u64,
    cloud_egress_blocks: u64,
    totp_replay_blocks: u64,
    toctou_blocks: u64,
    local_offload_handler: Option<LocalOffloadFn>,
}

struct HubIdentityMaterial {
    hub_id: String,
    desktop_seed: Zeroizing<[u8; 32]>,
    desktop_public_key: [u8; 32],
    pairing_secret: Zeroizing<[u8; 32]>,
}

impl HubIdentityMaterial {
    fn new(hub_id: String, desktop_seed: [u8; 32], pairing_secret: [u8; 32]) -> Self {
        let desktop_public_key = ed25519_public_key(&desktop_seed);
        Self {
            hub_id,
            desktop_seed: Zeroizing::new(desktop_seed),
            desktop_public_key,
            pairing_secret: Zeroizing::new(pairing_secret),
        }
    }

    fn random_ephemeral() -> Self {
        let mut seed = Zeroizing::new([0u8; 32]);
        let mut secret = Zeroizing::new([0u8; 32]);
        let mut hub_rnd = [0u8; 16];
        rand::rng().fill_bytes(&mut *seed);
        rand::rng().fill_bytes(&mut *secret);
        rand::rng().fill_bytes(&mut hub_rnd);
        if secret.iter().all(|&b| b == 0) {
            secret[0] = 0x5a;
        }
        let hub_id = format!("hub_{}", hex::encode(hub_rnd));
        Self::new(hub_id, *seed, *secret)
    }
}

/// Thread-safe Sovereign Device Mesh Hub managing pairing, zero-cloud offload,
/// opaque `SWMV\x01` encrypted vault delta storage, and TOCTOU-checked remote approvals.
#[derive(Clone)]
pub struct DeviceMeshHub {
    project_root: PathBuf,
    identity: Arc<std::sync::OnceLock<HubIdentityMaterial>>,
    http_client: Client,
    op_lock: Arc<Mutex<()>>,
    state: Arc<Mutex<HubState>>,
}

impl fmt::Debug for DeviceMeshHub {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut ds = f.debug_struct("DeviceMeshHub");
        ds.field("project_root", &self.project_root);
        if let Some(id) = self.identity.get() {
            ds.field("hub_id", &id.hub_id)
                .field("desktop_public_key", &hex::encode(id.desktop_public_key));
        } else {
            ds.field("hub_id", &"<lazy-uninitialized>");
        }
        ds.field("desktop_seed", &"<redacted-zeroizing-32B>")
            .field("pairing_secret", &"<redacted-zeroizing-32B>")
            .finish()
    }
}

impl DeviceMeshHub {
    /// Load the workspace's persistent owner-only bootstrap identity from
    /// `<project_root>/.selfware/mesh_hub_identity.json` (or atomically create it with
    /// mode `0600`, `O_NOFOLLOW`, `nlink == 1` under `<project_root>/.selfware` `0700`
    /// when `project_root` is an existing safe non-symlink directory).
    ///
    /// Fails closed (`MeshError::SafetyRejected` / `MeshError::PersistenceFailed`) if any
    /// ancestor is a symlink, or if `mesh_hub_identity.json` is symlinked, hardlinked,
    /// group/world-accessible (`mode & 0o077 != 0`), or corrupt.
    pub fn load_or_create(
        project_root: impl AsRef<Path>,
        upstream_endpoint: impl Into<String>,
        configured_model: impl Into<String>,
    ) -> Result<Self, MeshError> {
        let root_ref = project_root.as_ref();
        let loaded = load_or_create_persisted_hub_identity(root_ref)?;
        Ok(Self::with_identity_internal(
            root_ref,
            upstream_endpoint,
            configured_model,
            Some(HubIdentityMaterial::new(
                loaded.hub_id,
                *loaded.desktop_seed,
                *loaded.pairing_secret,
            )),
            None,
        ))
    }

    /// Create or load a [`DeviceMeshHub`] for `project_root`.
    ///
    /// When `<project_root>/.selfware/mesh_hub_identity.json` already exists on disk,
    /// loads and validates it immediately (`0600`, `O_NOFOLLOW`, `nlink == 1`); otherwise
    /// defers creating `<project_root>/.selfware/mesh_hub_identity.json` until the first
    /// mesh operation so starting `EvolveServer` on a clean repository never creates an
    /// unsolicited `.selfware/` directory while still sharing identical bootstrap identity
    /// with `selfware mobile pair [--qr]` in every startup order.
    pub fn new(
        project_root: impl AsRef<Path>,
        upstream_endpoint: impl Into<String>,
        configured_model: impl Into<String>,
    ) -> Self {
        let root_ref = project_root.as_ref();
        let dot_selfware = root_ref.join(".selfware");
        match validate_no_symlink_ancestors(&dot_selfware) {
            Ok(()) => match fs::symlink_metadata(root_ref) {
                Ok(sym) if !sym.file_type().is_symlink() && sym.file_type().is_dir() => {
                    let id_file = dot_selfware.join(MESH_IDENTITY_FILENAME);
                    let dot_meta = fs::symlink_metadata(&dot_selfware);
                    if let Ok(dm) = &dot_meta {
                        if dm.file_type().is_symlink() || !dm.file_type().is_dir() {
                            return Self::ephemeral_with_identity_error(
                                root_ref,
                                upstream_endpoint,
                                configured_model,
                                Some(MeshError::SafetyRejected {
                                    code: "identity_storage_rejected",
                                    detail: format!(
                                        "refusing symlinked or non-directory mesh state root '{}'",
                                        dot_selfware.display()
                                    ),
                                }),
                            );
                        }
                    }
                    if fs::symlink_metadata(&id_file).is_ok() {
                        match load_or_create_persisted_hub_identity(root_ref) {
                            Ok(loaded) => Self::with_identity_internal(
                                root_ref,
                                upstream_endpoint,
                                configured_model,
                                Some(HubIdentityMaterial::new(
                                    loaded.hub_id,
                                    *loaded.desktop_seed,
                                    *loaded.pairing_secret,
                                )),
                                None,
                            ),
                            Err(err) => Self::ephemeral_with_identity_error(
                                root_ref,
                                upstream_endpoint,
                                configured_model,
                                Some(err),
                            ),
                        }
                    } else {
                        Self::with_identity_internal(
                            root_ref,
                            upstream_endpoint,
                            configured_model,
                            None,
                            None,
                        )
                    }
                }
                Ok(_) => Self::ephemeral_with_identity_error(
                    root_ref,
                    upstream_endpoint,
                    configured_model,
                    Some(MeshError::SafetyRejected {
                        code: "identity_storage_rejected",
                        detail: format!(
                            "refusing symlinked or non-directory mesh project_root '{}'",
                            root_ref.display()
                        ),
                    }),
                ),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    Self::ephemeral_with_identity_error(
                        root_ref,
                        upstream_endpoint,
                        configured_model,
                        None,
                    )
                }
                Err(e) => Self::ephemeral_with_identity_error(
                    root_ref,
                    upstream_endpoint,
                    configured_model,
                    Some(MeshError::PersistenceFailed(format!(
                        "failed inspecting mesh project_root '{}': {e}",
                        root_ref.display()
                    ))),
                ),
            },
            Err(safety_err) => Self::ephemeral_with_identity_error(
                root_ref,
                upstream_endpoint,
                configured_model,
                Some(safety_err),
            ),
        }
    }

    fn ephemeral_with_identity_error(
        project_root: &Path,
        upstream_endpoint: impl Into<String>,
        configured_model: impl Into<String>,
        identity_error: Option<MeshError>,
    ) -> Self {
        Self::with_identity_internal(
            project_root,
            upstream_endpoint,
            configured_model,
            Some(HubIdentityMaterial::random_ephemeral()),
            identity_error,
        )
    }

    /// Create a [`DeviceMeshHub`] from explicit 32-byte Ed25519 seed and pairing secret.
    pub fn with_keys(
        project_root: impl AsRef<Path>,
        upstream_endpoint: impl Into<String>,
        configured_model: impl Into<String>,
        desktop_seed: [u8; 32],
        pairing_secret: [u8; 32],
    ) -> Self {
        let desktop_public_key = ed25519_public_key(&desktop_seed);
        let hub_id = format!(
            "hub_{}",
            &ed25519_fingerprint_hex(&desktop_public_key)[..32]
        );
        Self::with_identity_internal(
            project_root,
            upstream_endpoint,
            configured_model,
            Some(HubIdentityMaterial::new(
                hub_id,
                desktop_seed,
                pairing_secret,
            )),
            None,
        )
    }

    fn with_identity_internal(
        project_root: impl AsRef<Path>,
        upstream_endpoint: impl Into<String>,
        configured_model: impl Into<String>,
        initial_identity: Option<HubIdentityMaterial>,
        identity_load_error: Option<MeshError>,
    ) -> Self {
        let http_client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(45))
            .build()
            .unwrap_or_else(|_| Client::new());

        let root_path = project_root.as_ref().to_path_buf();
        let (initial_persisted, persisted_load_error) = if identity_load_error.is_some() {
            (PersistedMeshState::default(), None)
        } else {
            match read_persisted_mesh_state_if_present(&root_path) {
                Ok(Some(loaded)) => (loaded, None),
                Ok(None) => (PersistedMeshState::default(), None),
                Err(err) => (PersistedMeshState::default(), Some(err.to_string())),
            }
        };

        let mut vault_versions = BTreeMap::new();
        let mut vault_digests = BTreeMap::new();
        for slot in initial_persisted.vault_slots {
            let key = (slot.device_id, slot.app_id, slot.artifact_kind);
            vault_versions.insert(key.clone(), slot.version);
            if !slot.blob_sha256.is_empty() {
                vault_digests.insert(key, slot.blob_sha256);
            }
        }
        let mut trusted_attestation_roots_p256 = BTreeMap::new();
        for (label, pk_hex) in initial_persisted.trusted_attestation_roots_p256_hex {
            if let Ok(raw) = hex::decode(pk_hex.trim()) {
                if let Some(norm) = p256_normalize_uncompressed_pubkey(&raw) {
                    trusted_attestation_roots_p256.insert(label, norm);
                }
            }
        }
        let mut consumed_totp_steps = HashSet::new();
        let mut consumed_totp_order = VecDeque::new();
        if let Some(step) = initial_persisted.highest_consumed_totp_step {
            consumed_totp_steps.insert(step);
            consumed_totp_order.push_back(step);
        }

        let op_lock = process_mesh_op_lock(&root_path).unwrap_or_else(|_| Arc::new(Mutex::new(())));

        let state = HubState {
            lan_mesh_enabled: true,
            upstream_endpoint: upstream_endpoint.into(),
            configured_model: configured_model.into(),
            state_version: initial_persisted.state_version,
            identity_load_error,
            persisted_load_error,
            paired_devices: initial_persisted.paired_devices,
            trusted_attestation_roots_p256,
            highest_consumed_totp_step: initial_persisted.highest_consumed_totp_step,
            consumed_totp_steps,
            consumed_totp_order,
            seen_request_nonces: HashSet::new(),
            seen_nonce_order: VecDeque::new(),
            approvals: BTreeMap::new(),
            approval_waiters: HashMap::new(),
            toctou_revalidators: HashMap::new(),
            workspace_file_revalidators: HashMap::new(),
            mutated_payload_hashes: HashMap::new(),
            vault_versions,
            vault_digests,
            lan_bytes_received: 0,
            lan_bytes_sent: 0,
            cloud_egress_blocks: 0,
            totp_replay_blocks: 0,
            toctou_blocks: 0,
            local_offload_handler: None,
        };

        let identity = std::sync::OnceLock::new();
        if let Some(mat) = initial_identity {
            let _ = identity.set(mat);
        }

        Self {
            project_root: root_path,
            identity: Arc::new(identity),
            http_client,
            op_lock,
            state: Arc::new(Mutex::new(state)),
        }
    }

    fn resolve_identity(&self) -> &HubIdentityMaterial {
        self.identity.get_or_init(|| {
            let has_prior_err = self
                .state
                .lock()
                .ok()
                .and_then(|g| g.identity_load_error.clone())
                .is_some();
            if !has_prior_err {
                let dot_selfware = self.project_root.join(".selfware");
                let res = validate_no_symlink_ancestors(&dot_selfware).and_then(|()| {
                    match fs::symlink_metadata(&self.project_root) {
                        Ok(sym) if !sym.file_type().is_symlink() && sym.file_type().is_dir() => {
                            load_or_create_persisted_hub_identity(&self.project_root).map(Some)
                        }
                        Ok(_) => Err(MeshError::SafetyRejected {
                            code: "identity_storage_rejected",
                            detail: format!(
                                "refusing symlinked or non-directory mesh project_root '{}'",
                                self.project_root.display()
                            ),
                        }),
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                        Err(e) => Err(MeshError::PersistenceFailed(format!(
                            "failed inspecting mesh project_root '{}': {e}",
                            self.project_root.display()
                        ))),
                    }
                });
                match res {
                    Ok(Some(loaded)) => {
                        return HubIdentityMaterial::new(
                            loaded.hub_id,
                            *loaded.desktop_seed,
                            *loaded.pairing_secret,
                        );
                    }
                    Ok(None) => {}
                    Err(err) => {
                        if let Ok(mut guard) = self.state.lock() {
                            if guard.identity_load_error.is_none() {
                                guard.identity_load_error = Some(err);
                            }
                        }
                    }
                }
            }
            HubIdentityMaterial::random_ephemeral()
        })
    }

    pub(crate) fn desktop_seed_bytes(&self) -> &[u8; 32] {
        &self.resolve_identity().desktop_seed
    }

    pub(crate) fn pairing_secret_bytes(&self) -> &[u8; 32] {
        &self.resolve_identity().pairing_secret
    }

    /// Return the desktop hub's persistent identifier (`hub_<32-hex>`).
    pub fn hub_id(&self) -> &str {
        self.resolve_identity().hub_id.as_str()
    }

    /// Validate that the hub's persistent bootstrap identity loaded cleanly without
    /// symlink, permission (`0600`), hardlink, or corruption violations.
    pub fn check_identity_health(&self) -> Result<(), MeshError> {
        let _ = self.resolve_identity();
        let guard = self
            .state
            .lock()
            .map_err(|_| MeshError::LockPoisoned("mesh lock poisoned".to_string()))?;
        if let Some(ref err) = guard.identity_load_error {
            return Err(err.clone());
        }
        Ok(())
    }

    /// Return the desktop node's 32-byte Ed25519 public key.
    pub fn desktop_public_key(&self) -> [u8; 32] {
        self.resolve_identity().desktop_public_key
    }

    /// Return the lowercase 64-character hex of the desktop Ed25519 public key.
    pub fn desktop_public_key_hex(&self) -> String {
        hex::encode(self.desktop_public_key())
    }

    /// Return the lowercase 64-character `SHA-256` fingerprint of the desktop public key.
    pub fn desktop_fingerprint_hex(&self) -> String {
        ed25519_fingerprint_hex(&self.desktop_public_key())
    }

    /// Enable or disable private LAN / USB mesh endpoints at runtime.
    pub fn set_lan_mesh_enabled(&self, enabled: bool) {
        if let Ok(mut guard) = self.state.lock() {
            guard.lan_mesh_enabled = enabled;
        }
    }

    /// Return whether private LAN / USB mesh operations are enabled.
    pub fn is_lan_mesh_enabled(&self) -> bool {
        self.state
            .lock()
            .map(|guard| guard.lan_mesh_enabled)
            .unwrap_or(false)
    }
}

impl DeviceMeshHub {
    /// Update the configured desktop LLM upstream endpoint URL inspected by offload privacy gates.
    pub fn set_upstream_endpoint(&self, endpoint: impl Into<String>) {
        if let Ok(mut guard) = self.state.lock() {
            guard.upstream_endpoint = endpoint.into();
        }
    }

    /// Return the currently configured desktop LLM upstream endpoint URL.
    pub fn upstream_endpoint(&self) -> String {
        self.state
            .lock()
            .map(|guard| guard.upstream_endpoint.clone())
            .unwrap_or_default()
    }

    /// Install an optional in-process sovereign inference callback for `POST /api/mesh/offload`.
    pub fn set_local_offload_handler<F>(&self, handler: F)
    where
        F: Fn(&MeshOffloadRequest) -> Result<OffloadInferenceOutput, String>
            + Send
            + Sync
            + 'static,
    {
        if let Ok(mut guard) = self.state.lock() {
            guard.local_offload_handler = Some(Arc::new(handler));
        }
    }

    /// Build [`MeshBootstrap`] QR/URI pairing metadata for `mesh_listen_endpoint`.
    pub fn bootstrap_for_endpoint(&self, mesh_listen_endpoint: &str) -> MeshBootstrap {
        let id = self.resolve_identity();
        MeshBootstrap {
            version: 1,
            hub_id: id.hub_id.clone(),
            endpoint: mesh_listen_endpoint
                .trim()
                .trim_end_matches('/')
                .to_string(),
            desktop_public_key: id.desktop_public_key,
            desktop_public_key_hex: hex::encode(id.desktop_public_key),
            fingerprint_hex: ed25519_fingerprint_hex(&id.desktop_public_key),
            totp_step_secs: DEFAULT_TOTP_STEP_SECS,
            shared_secret: id.pairing_secret.clone(),
        }
    }

    /// List all paired mobile devices in deterministic sorted `device_id` order.
    pub fn list_paired_devices(&self) -> Vec<PairedDevice> {
        self.state
            .lock()
            .map(|guard| guard.paired_devices.values().cloned().collect())
            .unwrap_or_default()
    }

    /// Return the current committed monotonic mesh pairing/vault state version.
    pub fn state_version(&self) -> u64 {
        self.state
            .lock()
            .map(|guard| guard.state_version)
            .unwrap_or(0)
    }

    /// Return the committed monotonic version for a `(device_id, app_id, artifact_kind)` vault slot.
    pub fn vault_version(&self, device_id: &str, app_id: &str, artifact_kind: &str) -> Option<u64> {
        let key = (
            device_id.trim().to_string(),
            app_id.trim().to_string(),
            artifact_kind.trim().to_string(),
        );
        self.state
            .lock()
            .ok()
            .and_then(|guard| guard.vault_versions.get(&key).copied())
    }

    /// Revoke a paired mobile device under the serialized mesh persistence lock,
    /// propagating any disk persistence failure BEFORE mutating in-memory state.
    pub fn try_revoke_device(&self, device_id: &str) -> Result<bool, MeshError> {
        self.check_identity_health()?;
        let target_id = device_id.trim();
        self.with_exclusive_mesh_op(false, |hub, disk_opt| {
            let mut guard = hub
                .state
                .lock()
                .map_err(|_| MeshError::LockPoisoned("mesh lock poisoned".to_string()))?;
            if let Some(ref load_err) = guard.persisted_load_error {
                return Err(MeshError::PersistenceFailed(format!(
                    "refusing to mutate mesh state while on-disk {MESH_STATE_FILENAME} is corrupt: {load_err}"
                )));
            }
            let base_version = reconcile_monotonic_disk_state(&mut guard, disk_opt)?;
            if !guard.paired_devices.contains_key(target_id) {
                return Ok(false);
            }

            let mut next_devices = guard.paired_devices.clone();
            next_devices.remove(target_id);
            let next_version = base_version.checked_add(1).ok_or_else(|| {
                MeshError::PersistenceFailed("mesh state_version overflow".to_string())
            })?;

            // Persist updated mesh_state.json when file-backed (or initialize it) before committing.
            let mesh_root = hub.ensure_mesh_vault_root()?;
            let snapshot = build_persisted_mesh_snapshot(
                next_version,
                &next_devices,
                &guard.trusted_attestation_roots_p256,
                guard.highest_consumed_totp_step,
                &guard.vault_versions,
                &guard.vault_digests,
            );
            persist_mesh_state_file(&mesh_root, &snapshot)?;

            guard.paired_devices = next_devices;
            guard.state_version = next_version;
            Ok(true)
        })
    }

    /// Revoke a paired mobile device by `device_id`, returning `true` if removed and persisted.
    pub fn revoke_device(&self, device_id: &str) -> bool {
        self.try_revoke_device(device_id).unwrap_or(false)
    }

    /// Enroll a trusted platform hardware attestation root NIST P-256 public key (`65B` uncompressed,
    /// `33B` compressed, or `91B` SPKI DER) on this [`DeviceMeshHub`] (`P0 #1`).
    ///
    /// Mobile devices pairing with a [`HardwareBiometricAttestationEnvelope`] signed by one of the
    /// hub's registered trusted roots earn `biometric_hardware_attested = true` and are authorized
    /// to sign `POST /api/mesh/approvals/:id/decide`.
    pub fn register_trusted_attestation_root_p256(
        &self,
        root_label: &str,
        root_pubkey: &[u8],
    ) -> Result<[u8; 65], String> {
        let label = root_label.trim();
        if !validate_slug_id(label, 2, 64) {
            return Err("invalid attestation root label slug".to_string());
        }
        let normalized = p256_normalize_uncompressed_pubkey(root_pubkey)
            .ok_or_else(|| "invalid NIST P-256 attestation root public key".to_string())?;
        let mut guard = self
            .state
            .lock()
            .map_err(|_| "mesh state lock poisoned".to_string())?;
        guard
            .trusted_attestation_roots_p256
            .insert(label.to_string(), normalized);
        Ok(normalized)
    }

    /// List enrolled trusted hardware attestation P-256 roots (`label -> 130-char uncompressed hex`).
    pub fn list_trusted_attestation_roots_p256(&self) -> BTreeMap<String, String> {
        self.state
            .lock()
            .map(|g| {
                g.trusted_attestation_roots_p256
                    .iter()
                    .map(|(k, v)| (k.clone(), hex::encode(v)))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Unverified manual attestation override helper.
    ///
    /// Always fails closed (`false`, resetting `biometric_hardware_attested = false`) when invoked
    /// without a cryptographically verified [`HardwareBiometricAttestationEnvelope`] signed by a
    /// registered trusted P-256 hardware attestation root (`P0 #1`).
    pub fn mark_paired_device_biometric_hardware_attested(
        &self,
        device_id: &str,
        _expected_biometric_pubkey: &[u8; 32],
    ) -> bool {
        if let Ok(mut guard) = self.state.lock() {
            if let Some(dev) = guard.paired_devices.get_mut(device_id.trim()) {
                dev.biometric_hardware_attested = false;
            }
        }
        false
    }

    /// Stage a remote [`PendingApprovalCard`] and return a oneshot receiver resolved on `/decide`.
    ///
    /// Note: `POST /api/mesh/approvals/:id/decide` fails closed (`409 approval_toctou_revalidator_missing`)
    /// unless a live decision-time revalidator has been registered via [`Self::stage_approval_with_revalidator`],
    /// [`Self::register_approval_revalidator`], [`Self::register_workspace_file_revalidator`], or
    /// [`Self::register_toctou_revalidator`].
    pub fn stage_approval_with_waiter(
        &self,
        draft: ApprovalCardDraft,
    ) -> Result<(PendingApprovalCard, oneshot::Receiver<PermissionAnswer>), String> {
        let approval_id = if draft.approval_id.trim().is_empty() {
            let mut rnd = [0u8; 16];
            rand::rng().fill_bytes(&mut rnd);
            format!("appr_{}", hex::encode(rnd))
        } else {
            let id = draft.approval_id.trim().to_string();
            if !validate_slug_id(&id, 4, 64) || id.contains(':') {
                return Err("invalid approval_id slug".to_string());
            }
            id
        };

        let created_at_ms = now_unix_ms();
        let ttl_ms = draft.ttl_ms.clamp(5_000, 900_000);
        let payload_sha256 = sha256_hex(&draft.canonical_payload);
        let mut challenge_bytes = [0u8; 16];
        rand::rng().fill_bytes(&mut challenge_bytes);
        let biometric_challenge_nonce = hex::encode(challenge_bytes);
        let card = PendingApprovalCard {
            approval_id: approval_id.clone(),
            tool_name: sanitize_display_text(&draft.tool_name, 64),
            risk_label: sanitize_display_text(&draft.risk_label, 48),
            summary: sanitize_display_text(&draft.summary, 240),
            diff_or_preview: draft.diff_or_preview.chars().take(16_384).collect(),
            payload_sha256,
            biometric_challenge_nonce,
            created_at_ms,
            expires_at_ms: created_at_ms.saturating_add(ttl_ms),
            status: ApprovalCardStatus::Pending,
            resolution: None,
        };

        let (tx, rx) = oneshot::channel();
        let mut guard = self
            .state
            .lock()
            .map_err(|_| "mesh state lock poisoned".to_string())?;
        guard.mutated_payload_hashes.remove(&approval_id);
        guard.toctou_revalidators.remove(&approval_id);
        guard.workspace_file_revalidators.remove(&approval_id);
        guard.approval_waiters.insert(approval_id.clone(), tx);
        guard.approvals.insert(approval_id, card.clone());
        Ok((card, rx))
    }

    /// Stage a remote [`PendingApprovalCard`] paired with a live decision-time TOCTOU revalidator callback.
    pub fn stage_approval_with_revalidator<F>(
        &self,
        draft: ApprovalCardDraft,
        revalidator: F,
    ) -> Result<(PendingApprovalCard, oneshot::Receiver<PermissionAnswer>), String>
    where
        F: Fn() -> Result<String, String> + Send + Sync + 'static,
    {
        let (card, rx) = self.stage_approval_with_waiter(draft)?;
        self.register_approval_revalidator(&card.approval_id, revalidator);
        Ok((card, rx))
    }

    /// Register a fallible live TOCTOU revalidator callback returning the current workspace `SHA-256` hex at decision time.
    pub fn register_approval_revalidator<F>(&self, approval_id: &str, revalidator: F)
    where
        F: Fn() -> Result<String, String> + Send + Sync + 'static,
    {
        if let Ok(mut guard) = self.state.lock() {
            guard
                .toctou_revalidators
                .insert(approval_id.to_string(), Arc::new(revalidator));
        }
    }

    /// Register a live TOCTOU revalidator callback returning the current workspace `SHA-256` hex.
    pub fn register_toctou_revalidator<F>(&self, approval_id: &str, revalidator: F)
    where
        F: Fn() -> String + Send + Sync + 'static,
    {
        self.register_approval_revalidator(approval_id, move || Ok(revalidator()));
    }

    /// Register a live workspace file TOCTOU revalidator that re-reads and hashes `target_file`
    /// via `O_NOFOLLOW` together with `canonical_args` inside the decision lock right before `Decided`.
    pub fn register_workspace_file_revalidator(
        &self,
        approval_id: &str,
        target_file: impl AsRef<Path>,
        canonical_args: Vec<u8>,
    ) {
        let ws = WorkspaceFileRevalidator {
            target_file: target_file.as_ref().to_path_buf(),
            canonical_args,
        };
        if let Ok(mut guard) = self.state.lock() {
            guard.toctou_revalidators.remove(approval_id);
            guard
                .workspace_file_revalidators
                .insert(approval_id.to_string(), ws);
        }
    }

    /// Record that the workspace payload backing `approval_id` mutated after staging (TOCTOU drift).
    pub fn mark_target_payload_mutated(&self, approval_id: &str, new_payload_bytes: &[u8]) {
        let new_hash = sha256_hex(new_payload_bytes);
        if let Ok(mut guard) = self.state.lock() {
            guard
                .mutated_payload_hashes
                .insert(approval_id.to_string(), new_hash);
        }
    }

    /// Inspect a staged [`PendingApprovalCard`] by `approval_id`.
    pub fn get_approval_card(&self, approval_id: &str) -> Option<PendingApprovalCard> {
        self.state
            .lock()
            .ok()
            .and_then(|guard| guard.approvals.get(approval_id).cloned())
    }

    /// Return a current [`MeshTelemetrySnapshot`] (`cloud_bytes_sent` is strictly `0`).
    pub fn telemetry(&self) -> MeshTelemetrySnapshot {
        match self.state.lock() {
            Ok(guard) => MeshTelemetrySnapshot {
                paired_device_count: guard.paired_devices.len(),
                cloud_bytes_sent: 0,
                lan_bytes_received: guard.lan_bytes_received,
                lan_bytes_sent: guard.lan_bytes_sent,
                cloud_egress_blocks: guard.cloud_egress_blocks,
                totp_replay_blocks: guard.totp_replay_blocks,
                toctou_blocks: guard.toctou_blocks,
                synced_vault_artifacts: guard.vault_versions.len(),
            },
            Err(_) => MeshTelemetrySnapshot {
                paired_device_count: 0,
                cloud_bytes_sent: 0,
                lan_bytes_received: 0,
                lan_bytes_sent: 0,
                cloud_egress_blocks: 0,
                totp_replay_blocks: 0,
                toctou_blocks: 0,
                synced_vault_artifacts: 0,
            },
        }
    }
}

fn is_macos_system_root_symlink(path: &Path) -> bool {
    #[cfg(target_os = "macos")]
    {
        (path == Path::new("/var")
            && fs::read_link(path).ok().as_deref() == Some(Path::new("private/var")))
            || (path == Path::new("/tmp")
                && fs::read_link(path).ok().as_deref() == Some(Path::new("private/tmp")))
            || (path == Path::new("/etc")
                && fs::read_link(path).ok().as_deref() == Some(Path::new("private/etc")))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        false
    }
}

fn inspect_mesh_ancestor_candidate(candidate: &Path, is_leaf: bool) -> Result<(), MeshError> {
    match fs::symlink_metadata(candidate) {
        Ok(sym) => {
            if sym.file_type().is_symlink() {
                if !is_leaf && is_macos_system_root_symlink(candidate) {
                    let resolved = fs::metadata(candidate).map_err(|e| {
                        MeshError::PersistenceFailed(format!(
                            "failed stating system root '{}': {e}",
                            candidate.display()
                        ))
                    })?;
                    if resolved.is_dir() {
                        return Ok(());
                    }
                }
                return Err(MeshError::SafetyRejected {
                    code: "vault_storage_rejected",
                    detail: format!(
                        "refusing symlinked mesh directory or ancestor '{}'",
                        candidate.display()
                    ),
                });
            }
            if !sym.file_type().is_dir() {
                return Err(MeshError::SafetyRejected {
                    code: "vault_storage_rejected",
                    detail: format!(
                        "refusing non-directory mesh path or ancestor '{}'",
                        candidate.display()
                    ),
                });
            }
            Ok(())
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(MeshError::PersistenceFailed(format!(
            "failed inspecting mesh path '{}': {err}",
            candidate.display()
        ))),
    }
}

/// Validate every prefix component and existing ancestor of `target` against symlinks
/// (allowing macOS `/tmp`, `/var`, `/etc` -> `private/{tmp,var,etc}` firmlinks on non-leaf ancestors).
fn validate_no_symlink_ancestors(target: &Path) -> Result<(), MeshError> {
    use std::path::Component;

    if target.as_os_str().is_empty() {
        return Err(MeshError::SafetyRejected {
            code: "vault_storage_rejected",
            detail: "mesh directory path must not be empty".to_string(),
        });
    }
    if target
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err(MeshError::SafetyRejected {
            code: "vault_storage_rejected",
            detail: format!(
                "refusing parent-dir ('..') traversal in mesh path '{}'",
                target.display()
            ),
        });
    }

    if !target.is_absolute() {
        let rel_comps: Vec<_> = target
            .components()
            .filter(|c| !matches!(c, Component::CurDir))
            .collect();
        let mut rel_cur = PathBuf::new();
        for (idx, comp) in rel_comps.iter().enumerate() {
            rel_cur.push(comp.as_os_str());
            if rel_cur.as_os_str().is_empty() || rel_cur.as_os_str() == "." {
                continue;
            }
            inspect_mesh_ancestor_candidate(&rel_cur, idx + 1 == rel_comps.len())?;
        }
    }

    let abs = if target.is_absolute() {
        target.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|e| {
                MeshError::PersistenceFailed(format!("failed resolving current_dir: {e}"))
            })?
            .join(target)
    };

    let abs_comps: Vec<_> = abs
        .components()
        .filter(|c| !matches!(c, Component::CurDir))
        .collect();
    let mut cur = PathBuf::new();
    for (idx, comp) in abs_comps.iter().enumerate() {
        cur.push(comp.as_os_str());
        if cur.as_os_str().is_empty() || matches!(comp, Component::Prefix(_) | Component::RootDir) {
            continue;
        }
        inspect_mesh_ancestor_candidate(&cur, idx + 1 == abs_comps.len())?;
    }
    Ok(())
}

fn ensure_no_symlink_dir(path: &Path) -> Result<(), MeshError> {
    validate_no_symlink_ancestors(path)?;
    match fs::symlink_metadata(path) {
        Ok(sym) => {
            if sym.file_type().is_symlink() || !sym.file_type().is_dir() {
                return Err(MeshError::SafetyRejected {
                    code: "vault_storage_rejected",
                    detail: format!(
                        "refusing symlinked or non-directory mesh vault path '{}'",
                        path.display()
                    ),
                });
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir_all(path).map_err(|e| {
                MeshError::PersistenceFailed(format!("failed to create '{}': {e}", path.display()))
            })?;
            validate_no_symlink_ancestors(path)?;
            let sym = fs::symlink_metadata(path).map_err(|e| {
                MeshError::PersistenceFailed(format!("failed to stat '{}': {e}", path.display()))
            })?;
            if sym.file_type().is_symlink() || !sym.file_type().is_dir() {
                return Err(MeshError::SafetyRejected {
                    code: "vault_storage_rejected",
                    detail: format!(
                        "refusing symlinked or non-directory mesh vault path '{}'",
                        path.display()
                    ),
                });
            }
        }
        Err(err) => {
            return Err(MeshError::PersistenceFailed(format!(
                "failed to inspect '{}': {err}",
                path.display()
            )));
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
        let dir_fd = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(path)
            .map_err(|e| {
                if e.raw_os_error() == Some(libc::ELOOP) {
                    MeshError::SafetyRejected {
                        code: "vault_storage_rejected",
                        detail: format!("refusing symlinked mesh directory '{}'", path.display()),
                    }
                } else {
                    MeshError::PersistenceFailed(format!(
                        "failed opening mesh directory '{}': {e}",
                        path.display()
                    ))
                }
            })?;
        let dir_meta = dir_fd.metadata().map_err(|e| {
            MeshError::PersistenceFailed(format!(
                "failed stating mesh directory '{}': {e}",
                path.display()
            ))
        })?;
        if dir_meta.uid() != unsafe { libc::geteuid() } {
            return Err(MeshError::SafetyRejected {
                code: "vault_storage_rejected",
                detail: format!(
                    "refusing mesh directory '{}' not owned by current user",
                    path.display()
                ),
            });
        }
        dir_fd
            .set_permissions(fs::Permissions::from_mode(0o700))
            .map_err(|e| {
                MeshError::PersistenceFailed(format!(
                    "failed to chmod 0700 '{}': {e}",
                    path.display()
                ))
            })?;
    }
    Ok(())
}

fn atomic_write_regular_file(
    dir: &Path,
    filename: &str,
    blob: &[u8],
) -> Result<PathBuf, MeshError> {
    let final_path = dir.join(filename);
    match fs::symlink_metadata(&final_path) {
        Ok(sym) => {
            if sym.file_type().is_symlink() || !sym.file_type().is_file() {
                return Err(MeshError::SafetyRejected {
                    code: "vault_storage_rejected",
                    detail: format!(
                        "refusing to overwrite symlinked or non-regular mesh file '{}'",
                        final_path.display()
                    ),
                });
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if sym.nlink() != 1 {
                    return Err(MeshError::SafetyRejected {
                        code: "vault_storage_rejected",
                        detail: format!(
                            "refusing to overwrite hardlinked mesh file '{}' (nlink={})",
                            final_path.display(),
                            sym.nlink()
                        ),
                    });
                }
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            return Err(MeshError::PersistenceFailed(format!(
                "failed to inspect mesh destination '{}': {err}",
                final_path.display()
            )));
        }
    }

    let mut rnd = [0u8; 8];
    rand::rng().fill_bytes(&mut rnd);
    let tmp_path = dir.join(format!(".{filename}.{}.tmp", hex::encode(rnd)));

    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600)
            .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW);
    }

    let mut file = opts.open(&tmp_path).map_err(|e| {
        MeshError::PersistenceFailed(format!(
            "failed to create temp mesh file '{}': {e}",
            tmp_path.display()
        ))
    })?;
    if let Err(err) = file.write_all(blob).and_then(|()| file.sync_all()) {
        let _ = fs::remove_file(&tmp_path);
        return Err(MeshError::PersistenceFailed(format!(
            "failed writing temp mesh file '{}': {err}",
            tmp_path.display()
        )));
    }
    drop(file);

    if let Err(err) = fs::rename(&tmp_path, &final_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(MeshError::PersistenceFailed(format!(
            "failed renaming temp mesh file into '{}': {err}",
            final_path.display()
        )));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&final_path, fs::Permissions::from_mode(0o600)).map_err(|e| {
            MeshError::PersistenceFailed(format!(
                "failed setting 0600 permissions on '{}': {e}",
                final_path.display()
            ))
        })?;
        if let Ok(dir_fd) = fs::File::open(dir) {
            dir_fd.sync_all().map_err(|e| {
                MeshError::PersistenceFailed(format!(
                    "failed syncing mesh directory '{}': {e}",
                    dir.display()
                ))
            })?;
        }
    }
    Ok(final_path)
}

fn atomic_write_swmv_file(dir: &Path, filename: &str, blob: &[u8]) -> Result<PathBuf, MeshError> {
    atomic_write_regular_file(dir, filename, blob)
}

fn check_existing_dir_no_symlink(path: &Path) -> Result<bool, MeshError> {
    match fs::symlink_metadata(path) {
        Ok(sym) => {
            if sym.file_type().is_symlink() || !sym.file_type().is_dir() {
                return Err(MeshError::SafetyRejected {
                    code: "vault_storage_rejected",
                    detail: format!(
                        "refusing symlinked or non-directory mesh vault path '{}'",
                        path.display()
                    ),
                });
            }
            Ok(true)
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(MeshError::PersistenceFailed(format!(
            "failed inspecting '{}': {err}",
            path.display()
        ))),
    }
}

fn read_persisted_mesh_state_if_present(
    project_root: &Path,
) -> Result<Option<PersistedMeshState>, MeshError> {
    let dot_selfware = project_root.join(".selfware");
    if !check_existing_dir_no_symlink(&dot_selfware)? {
        return Ok(None);
    }
    let mesh_vault = dot_selfware.join("mesh_vault");
    if !check_existing_dir_no_symlink(&mesh_vault)? {
        return Ok(None);
    }
    read_persisted_mesh_state_from_dir(&mesh_vault)
}

fn read_persisted_mesh_state_from_dir(
    mesh_vault_dir: &Path,
) -> Result<Option<PersistedMeshState>, MeshError> {
    let state_path = mesh_vault_dir.join(MESH_STATE_FILENAME);
    match fs::symlink_metadata(&state_path) {
        Ok(sym) => {
            if sym.file_type().is_symlink() || !sym.file_type().is_file() {
                return Err(MeshError::SafetyRejected {
                    code: "vault_storage_rejected",
                    detail: format!(
                        "refusing symlinked or non-regular mesh state '{}'",
                        state_path.display()
                    ),
                });
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if sym.nlink() != 1 {
                    return Err(MeshError::SafetyRejected {
                        code: "vault_storage_rejected",
                        detail: format!(
                            "refusing hardlinked mesh state '{}' (nlink={})",
                            state_path.display(),
                            sym.nlink()
                        ),
                    });
                }
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => {
            return Err(MeshError::PersistenceFailed(format!(
                "failed inspecting mesh state '{}': {err}",
                state_path.display()
            )));
        }
    }

    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW);
    }
    let file = opts.open(&state_path).map_err(|e| {
        MeshError::PersistenceFailed(format!(
            "failed opening mesh state '{}': {e}",
            state_path.display()
        ))
    })?;
    let meta = file.metadata().map_err(|e| {
        MeshError::PersistenceFailed(format!(
            "failed stating mesh state '{}': {e}",
            state_path.display()
        ))
    })?;
    if !meta.file_type().is_file() {
        return Err(MeshError::SafetyRejected {
            code: "vault_storage_rejected",
            detail: format!("refusing non-regular mesh state '{}'", state_path.display()),
        });
    }
    if meta.len() > MAX_MESH_STATE_FILE_BYTES {
        return Err(MeshError::PersistenceFailed(format!(
            "mesh state '{}' exceeds {} byte limit",
            state_path.display(),
            MAX_MESH_STATE_FILE_BYTES
        )));
    }
    let mut buf = Vec::with_capacity(meta.len() as usize);
    file.take(MAX_MESH_STATE_FILE_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|e| {
            MeshError::PersistenceFailed(format!(
                "failed reading mesh state '{}': {e}",
                state_path.display()
            ))
        })?;
    if buf.len() as u64 > MAX_MESH_STATE_FILE_BYTES {
        return Err(MeshError::PersistenceFailed(format!(
            "mesh state '{}' grew past {} byte limit",
            state_path.display(),
            MAX_MESH_STATE_FILE_BYTES
        )));
    }
    let parsed: PersistedMeshState = serde_json::from_slice(&buf).map_err(|e| {
        MeshError::PersistenceFailed(format!(
            "corrupt JSON in mesh state '{}': {e}",
            state_path.display()
        ))
    })?;
    if parsed.schema_version != MESH_STATE_SCHEMA_VERSION {
        return Err(MeshError::PersistenceFailed(format!(
            "unsupported mesh state schema_version {} in '{}' (expected {})",
            parsed.schema_version,
            state_path.display(),
            MESH_STATE_SCHEMA_VERSION
        )));
    }
    Ok(Some(parsed))
}

fn persist_mesh_state_file(
    mesh_vault_dir: &Path,
    state: &PersistedMeshState,
) -> Result<(), MeshError> {
    let mut bytes = serde_json::to_vec_pretty(state)
        .map_err(|e| MeshError::PersistenceFailed(format!("failed serializing mesh state: {e}")))?;
    bytes.push(b'\n');
    atomic_write_regular_file(mesh_vault_dir, MESH_STATE_FILENAME, &bytes)?;
    Ok(())
}

fn build_persisted_mesh_snapshot(
    state_version: u64,
    paired_devices: &BTreeMap<String, PairedDevice>,
    trusted_roots: &BTreeMap<String, [u8; 65]>,
    highest_consumed_totp_step: Option<u64>,
    vault_versions: &BTreeMap<(String, String, String), u64>,
    vault_digests: &BTreeMap<(String, String, String), String>,
) -> PersistedMeshState {
    let vault_slots = vault_versions
        .iter()
        .map(|((dev, app, kind), &ver)| PersistedVaultSlot {
            device_id: dev.clone(),
            app_id: app.clone(),
            artifact_kind: kind.clone(),
            version: ver,
            blob_sha256: vault_digests
                .get(&(dev.clone(), app.clone(), kind.clone()))
                .cloned()
                .unwrap_or_default(),
        })
        .collect();
    let trusted_attestation_roots_p256_hex = trusted_roots
        .iter()
        .map(|(k, v)| (k.clone(), hex::encode(v)))
        .collect();
    PersistedMeshState {
        schema_version: MESH_STATE_SCHEMA_VERSION,
        state_version,
        paired_devices: paired_devices.clone(),
        trusted_attestation_roots_p256_hex,
        highest_consumed_totp_step,
        vault_slots,
    }
}

fn reconcile_monotonic_disk_state(
    guard: &mut HubState,
    disk_opt: Option<&PersistedMeshState>,
) -> Result<u64, MeshError> {
    let Some(disk) = disk_opt else {
        return Ok(guard.state_version);
    };
    if disk.state_version < guard.state_version {
        return Err(MeshError::VersionRegression {
            code: "mesh_state_version_regression",
            detail: format!(
                "on-disk mesh state_version {} < committed in-memory state_version {}",
                disk.state_version, guard.state_version
            ),
        });
    }
    for slot in &disk.vault_slots {
        let key = (
            slot.device_id.clone(),
            slot.app_id.clone(),
            slot.artifact_kind.clone(),
        );
        if let Some(&in_mem_ver) = guard.vault_versions.get(&key) {
            if slot.version < in_mem_ver {
                return Err(MeshError::VersionRegression {
                    code: "vault_version_regression",
                    detail: format!(
                        "on-disk vault slot {}:{}:{} version {} < committed in-memory version {}",
                        slot.device_id, slot.app_id, slot.artifact_kind, slot.version, in_mem_ver
                    ),
                });
            }
        }
    }

    // Advance in-memory view if another locked writer on the same workspace committed a newer generation.
    if disk.state_version > guard.state_version {
        guard.paired_devices = disk.paired_devices.clone();
        for (label, pk_hex) in &disk.trusted_attestation_roots_p256_hex {
            if let Ok(raw) = hex::decode(pk_hex.trim()) {
                if let Some(norm) = p256_normalize_uncompressed_pubkey(&raw) {
                    guard
                        .trusted_attestation_roots_p256
                        .insert(label.clone(), norm);
                }
            }
        }
        if let Some(disk_step) = disk.highest_consumed_totp_step {
            let next_highest = guard
                .highest_consumed_totp_step
                .map_or(disk_step, |cur| cur.max(disk_step));
            guard.highest_consumed_totp_step = Some(next_highest);
            guard.consumed_totp_steps.insert(disk_step);
            guard.consumed_totp_order.push_back(disk_step);
        }
        for slot in &disk.vault_slots {
            let key = (
                slot.device_id.clone(),
                slot.app_id.clone(),
                slot.artifact_kind.clone(),
            );
            guard.vault_versions.insert(key.clone(), slot.version);
            if !slot.blob_sha256.is_empty() {
                guard.vault_digests.insert(key, slot.blob_sha256.clone());
            }
        }
        guard.state_version = disk.state_version;
    }
    Ok(guard.state_version)
}

#[cfg(unix)]
struct MeshFlockGuard {
    file: fs::File,
}

#[cfg(unix)]
impl Drop for MeshFlockGuard {
    fn drop(&mut self) {
        use std::os::fd::AsRawFd;
        unsafe {
            let _ = libc::flock(self.file.as_raw_fd(), libc::LOCK_UN);
        }
    }
}

#[cfg(unix)]
fn acquire_mesh_flock(mesh_vault_dir: &Path) -> Result<MeshFlockGuard, MeshError> {
    acquire_mesh_flock_named(mesh_vault_dir, MESH_LOCK_FILENAME)
}

#[cfg(unix)]
fn acquire_mesh_flock_named(
    lock_dir: &Path,
    lock_filename: &str,
) -> Result<MeshFlockGuard, MeshError> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

    let lock_path = lock_dir.join(lock_filename);
    if let Ok(sym) = fs::symlink_metadata(&lock_path) {
        if sym.file_type().is_symlink() || !sym.file_type().is_file() {
            return Err(MeshError::SafetyRejected {
                code: "vault_storage_rejected",
                detail: format!(
                    "refusing symlinked or non-regular mesh lock file '{}'",
                    lock_path.display()
                ),
            });
        }
        if sym.nlink() != 1 {
            return Err(MeshError::SafetyRejected {
                code: "vault_storage_rejected",
                detail: format!(
                    "refusing hardlinked mesh lock file '{}' (nlink={})",
                    lock_path.display(),
                    sym.nlink()
                ),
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
    let file = opts.open(&lock_path).map_err(|e| {
        if e.raw_os_error() == Some(libc::ELOOP) {
            MeshError::SafetyRejected {
                code: "vault_storage_rejected",
                detail: format!(
                    "refusing symlinked mesh lock file '{}'",
                    lock_path.display()
                ),
            }
        } else {
            MeshError::PersistenceFailed(format!(
                "failed opening mesh lock file '{}': {e}",
                lock_path.display()
            ))
        }
    })?;
    let meta = file.metadata().map_err(|e| {
        MeshError::PersistenceFailed(format!(
            "failed stating mesh lock file '{}': {e}",
            lock_path.display()
        ))
    })?;
    if !meta.file_type().is_file() || meta.nlink() != 1 || meta.uid() != unsafe { libc::geteuid() }
    {
        return Err(MeshError::SafetyRejected {
            code: "vault_storage_rejected",
            detail: format!(
                "refusing non-regular, foreign-owned, or hardlinked mesh lock file '{}'",
                lock_path.display()
            ),
        });
    }
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
    if rc != 0 {
        let err = std::io::Error::last_os_error();
        return Err(MeshError::PersistenceFailed(format!(
            "flock(LOCK_EX) failed on '{}': {err}",
            lock_path.display()
        )));
    }
    Ok(MeshFlockGuard { file })
}

fn verify_and_open_owner_only_identity_file(identity_path: &Path) -> Result<fs::File, MeshError> {
    let sym = fs::symlink_metadata(identity_path).map_err(|e| {
        MeshError::PersistenceFailed(format!(
            "failed inspecting mesh hub identity '{}': {e}",
            identity_path.display()
        ))
    })?;
    if sym.file_type().is_symlink() || !sym.file_type().is_file() {
        return Err(MeshError::SafetyRejected {
            code: "identity_storage_rejected",
            detail: format!(
                "refusing symlinked or non-regular mesh hub identity '{}'",
                identity_path.display()
            ),
        });
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if sym.nlink() != 1 {
            return Err(MeshError::SafetyRejected {
                code: "identity_storage_rejected",
                detail: format!(
                    "refusing hardlinked mesh hub identity '{}' (nlink={})",
                    identity_path.display(),
                    sym.nlink()
                ),
            });
        }
        if sym.uid() != unsafe { libc::geteuid() } {
            return Err(MeshError::SafetyRejected {
                code: "identity_storage_rejected",
                detail: format!(
                    "refusing foreign-owned mesh hub identity '{}'",
                    identity_path.display()
                ),
            });
        }
        if (sym.mode() & 0o077) != 0 {
            return Err(MeshError::SafetyRejected {
                code: "identity_permissions_rejected",
                detail: format!(
                    "refusing group/world-accessible mesh hub identity '{}' (mode {:04o}; expected owner-only 0600)",
                    identity_path.display(),
                    sym.mode() & 0o777
                ),
            });
        }
    }

    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW);
    }
    let file = opts.open(identity_path).map_err(|e| {
        #[cfg(unix)]
        if e.raw_os_error() == Some(libc::ELOOP) {
            return MeshError::SafetyRejected {
                code: "identity_storage_rejected",
                detail: format!(
                    "refusing symlinked mesh hub identity '{}'",
                    identity_path.display()
                ),
            };
        }
        MeshError::PersistenceFailed(format!(
            "failed opening mesh hub identity '{}': {e}",
            identity_path.display()
        ))
    })?;
    let meta = file.metadata().map_err(|e| {
        MeshError::PersistenceFailed(format!(
            "failed stating mesh hub identity '{}': {e}",
            identity_path.display()
        ))
    })?;
    if !meta.file_type().is_file() {
        return Err(MeshError::SafetyRejected {
            code: "identity_storage_rejected",
            detail: format!(
                "refusing non-regular mesh hub identity '{}'",
                identity_path.display()
            ),
        });
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1 || meta.uid() != unsafe { libc::geteuid() } {
            return Err(MeshError::SafetyRejected {
                code: "identity_storage_rejected",
                detail: format!(
                    "refusing hardlinked or foreign-owned mesh hub identity '{}'",
                    identity_path.display()
                ),
            });
        }
        if (meta.mode() & 0o077) != 0 {
            return Err(MeshError::SafetyRejected {
                code: "identity_permissions_rejected",
                detail: format!(
                    "refusing group/world-accessible mesh hub identity '{}' (mode {:04o}; expected owner-only 0600)",
                    identity_path.display(),
                    meta.mode() & 0o777
                ),
            });
        }
    }
    if meta.len() > MAX_MESH_IDENTITY_FILE_BYTES {
        return Err(MeshError::PersistenceFailed(format!(
            "mesh hub identity '{}' exceeds {} byte limit",
            identity_path.display(),
            MAX_MESH_IDENTITY_FILE_BYTES
        )));
    }
    Ok(file)
}

fn read_existing_persisted_hub_identity(
    identity_path: &Path,
) -> Result<LoadedMeshHubIdentity, MeshError> {
    let file = verify_and_open_owner_only_identity_file(identity_path)?;
    let mut raw_buf = Zeroizing::new(Vec::with_capacity(512));
    file.take(MAX_MESH_IDENTITY_FILE_BYTES + 1)
        .read_to_end(&mut raw_buf)
        .map_err(|e| {
            MeshError::PersistenceFailed(format!(
                "failed reading mesh hub identity '{}': {e}",
                identity_path.display()
            ))
        })?;
    if raw_buf.len() as u64 > MAX_MESH_IDENTITY_FILE_BYTES {
        return Err(MeshError::PersistenceFailed(format!(
            "mesh hub identity '{}' grew past {} byte limit",
            identity_path.display(),
            MAX_MESH_IDENTITY_FILE_BYTES
        )));
    }
    let parsed: PersistedMeshHubIdentityWire = serde_json::from_slice(&raw_buf).map_err(|e| {
        MeshError::PersistenceFailed(format!(
            "corrupt JSON in mesh hub identity '{}': {e}",
            identity_path.display()
        ))
    })?;
    if parsed.schema_version != MESH_IDENTITY_SCHEMA_VERSION {
        return Err(MeshError::PersistenceFailed(format!(
            "unsupported mesh hub identity schema_version {} in '{}' (expected {})",
            parsed.schema_version,
            identity_path.display(),
            MESH_IDENTITY_SCHEMA_VERSION
        )));
    }
    let hub_id = parsed.hub_id.trim().to_string();
    if !validate_slug_id(&hub_id, 4, 64) || hub_id.contains(':') {
        return Err(MeshError::PersistenceFailed(format!(
            "invalid hub_id slug in mesh hub identity '{}'",
            identity_path.display()
        )));
    }
    let desktop_seed =
        hex_decode_exact_zeroizing::<32>(&parsed.hub_ed25519_seed_hex).map_err(|e| {
            MeshError::PersistenceFailed(format!(
                "invalid hub_ed25519_seed_hex in '{}': {e}",
                identity_path.display()
            ))
        })?;
    let pairing_secret =
        hex_decode_exact_zeroizing::<32>(&parsed.pairing_secret_hex).map_err(|e| {
            MeshError::PersistenceFailed(format!(
                "invalid pairing_secret_hex in '{}': {e}",
                identity_path.display()
            ))
        })?;
    if pairing_secret.iter().all(|&b| b == 0) {
        return Err(MeshError::PersistenceFailed(format!(
            "all-zero pairing_secret_hex rejected in '{}'",
            identity_path.display()
        )));
    }
    let pk = ed25519_public_key(&desktop_seed);
    if !is_valid_ed25519_public_key(&pk) {
        return Err(MeshError::PersistenceFailed(format!(
            "derived Ed25519 public key in '{}' failed curve validation",
            identity_path.display()
        )));
    }
    Ok(LoadedMeshHubIdentity {
        hub_id,
        desktop_seed,
        pairing_secret,
        created_at_ms: parsed.created_at_ms,
    })
}

fn load_or_create_persisted_hub_identity(
    project_root: &Path,
) -> Result<LoadedMeshHubIdentity, MeshError> {
    let dot_selfware = project_root.join(".selfware");
    validate_no_symlink_ancestors(&dot_selfware)?;
    match fs::symlink_metadata(project_root) {
        Ok(sym) => {
            if sym.file_type().is_symlink() || !sym.file_type().is_dir() {
                return Err(MeshError::SafetyRejected {
                    code: "identity_storage_rejected",
                    detail: format!(
                        "refusing symlinked or non-directory mesh project_root '{}'",
                        project_root.display()
                    ),
                });
            }
        }
        Err(e) => {
            return Err(MeshError::PersistenceFailed(format!(
                "mesh project_root '{}' is unavailable: {e}",
                project_root.display()
            )));
        }
    }

    let proc_lock = process_mesh_op_lock(project_root)?;
    let _proc_guard = proc_lock
        .lock()
        .map_err(|_| MeshError::LockPoisoned("mesh operation lock poisoned".to_string()))?;

    ensure_no_symlink_dir(&dot_selfware)?;
    #[cfg(unix)]
    let _flock_guard = acquire_mesh_flock_named(&dot_selfware, MESH_IDENTITY_LOCK_FILENAME)?;

    let identity_path = dot_selfware.join(MESH_IDENTITY_FILENAME);
    match fs::symlink_metadata(&identity_path) {
        Ok(_) => return read_existing_persisted_hub_identity(&identity_path),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(MeshError::PersistenceFailed(format!(
                "failed inspecting mesh hub identity '{}': {e}",
                identity_path.display()
            )));
        }
    }

    let mut hub_rnd = [0u8; 16];
    let mut desktop_seed = Zeroizing::new([0u8; 32]);
    let mut pairing_secret = Zeroizing::new([0u8; 32]);
    rand::rng().fill_bytes(&mut hub_rnd);
    rand::rng().fill_bytes(&mut *desktop_seed);
    rand::rng().fill_bytes(&mut *pairing_secret);
    if pairing_secret.iter().all(|&b| b == 0) {
        pairing_secret[0] = 0x5a;
    }
    let hub_id = format!("hub_{}", hex::encode(hub_rnd));
    let created_at_ms = now_unix_ms();
    let wire = PersistedMeshHubIdentityWire {
        schema_version: MESH_IDENTITY_SCHEMA_VERSION,
        hub_id: hub_id.clone(),
        hub_ed25519_seed_hex: hex::encode(*desktop_seed),
        pairing_secret_hex: hex::encode(*pairing_secret),
        created_at_ms,
    };
    let mut serialized = Zeroizing::new(serde_json::to_vec_pretty(&wire).map_err(|e| {
        MeshError::PersistenceFailed(format!("failed serializing mesh hub identity: {e}"))
    })?);
    serialized.push(b'\n');

    atomic_write_regular_file(&dot_selfware, MESH_IDENTITY_FILENAME, &serialized)?;
    // Verify durable owner-only read-back via O_NOFOLLOW + fstat before returning.
    let _verified_fd = verify_and_open_owner_only_identity_file(&identity_path)?;

    Ok(LoadedMeshHubIdentity {
        hub_id,
        desktop_seed,
        pairing_secret,
        created_at_ms,
    })
}

impl DeviceMeshHub {
    fn ensure_mesh_vault_root(&self) -> Result<PathBuf, MeshError> {
        let dot_selfware = self.project_root.join(".selfware");
        ensure_no_symlink_dir(&dot_selfware)?;
        let mesh_vault = dot_selfware.join("mesh_vault");
        ensure_no_symlink_dir(&mesh_vault)?;
        Ok(mesh_vault)
    }

    fn device_vault_dir(&self, device_id: &str) -> Result<PathBuf, MeshError> {
        if !validate_slug_id(device_id, 2, 64) {
            return Err(MeshError::SafetyRejected {
                code: "invalid_vault_identifiers",
                detail: "invalid device_id".to_string(),
            });
        }
        let mesh_vault = self.ensure_mesh_vault_root()?;
        let device_dir = mesh_vault.join(device_id);
        ensure_no_symlink_dir(&device_dir)?;
        Ok(device_dir)
    }

    /// Execute a serialized mesh read-modify-write operation under the in-process
    /// operation mutex and (when `.selfware/mesh_vault` exists or `ensure_root` is true)
    /// an exclusive Unix advisory `flock(LOCK_EX)` on `.selfware/mesh_vault/.mesh_state.lock`.
    fn with_exclusive_mesh_op<T, F>(&self, ensure_root: bool, f: F) -> Result<T, MeshError>
    where
        F: FnOnce(&Self, Option<&PersistedMeshState>) -> Result<T, MeshError>,
    {
        let _proc_guard = self
            .op_lock
            .lock()
            .map_err(|_| MeshError::LockPoisoned("mesh operation lock poisoned".to_string()))?;

        let mesh_root_opt = if ensure_root {
            Some(self.ensure_mesh_vault_root()?)
        } else {
            let dot_selfware = self.project_root.join(".selfware");
            if check_existing_dir_no_symlink(&dot_selfware)? {
                let mesh_vault = dot_selfware.join("mesh_vault");
                if check_existing_dir_no_symlink(&mesh_vault)? {
                    Some(mesh_vault)
                } else {
                    None
                }
            } else {
                None
            }
        };

        #[cfg(unix)]
        let _flock_guard = match mesh_root_opt.as_deref() {
            Some(dir) => Some(acquire_mesh_flock(dir)?),
            None => None,
        };

        let disk_state = match mesh_root_opt.as_deref() {
            Some(dir) => read_persisted_mesh_state_from_dir(dir)?,
            None => None,
        };

        f(self, disk_state.as_ref())
    }

    /// Read back a stored opaque `SWMV\x01` encrypted vault delta using `O_NOFOLLOW`.
    pub fn read_synced_vault_blob(
        &self,
        device_id: &str,
        app_id: &str,
        artifact_kind: &str,
    ) -> Result<Vec<u8>, String> {
        if !validate_slug_id(device_id, 2, 64)
            || !validate_app_slug(app_id)
            || !validate_artifact_kind(artifact_kind)
        {
            return Err("invalid vault identifier".to_string());
        }
        let path = self
            .project_root
            .join(".selfware")
            .join("mesh_vault")
            .join(device_id)
            .join(format!("{app_id}__{artifact_kind}.swmv"));
        let sym = fs::symlink_metadata(&path).map_err(|e| format!("vault blob missing: {e}"))?;
        if !sym.file_type().is_file() {
            return Err("refusing symlinked or non-regular mesh vault blob".to_string());
        }

        let mut opts = OpenOptions::new();
        opts.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW);
        }
        let mut file = opts
            .open(&path)
            .map_err(|e| format!("failed opening mesh vault blob: {e}"))?;
        let meta = file.metadata().map_err(|e| e.to_string())?;
        if meta.len() < MIN_SWMV_BLOB_BYTES as u64 || meta.len() > MAX_SYNC_BLOB_BYTES as u64 {
            return Err("stored mesh vault blob out of valid SWMV size bounds".to_string());
        }
        let mut buf = Vec::with_capacity(meta.len() as usize);
        file.read_to_end(&mut buf).map_err(|e| e.to_string())?;
        if &buf[..5] != SWMV_V1_HEADER {
            return Err("stored mesh vault blob failed SWMV\\x01 header check".to_string());
        }
        Ok(buf)
    }
}

struct MaybePeerIp(Option<IpAddr>);

#[axum::async_trait]
impl<S> axum::extract::FromRequestParts<S> for MaybePeerIp
where
    S: Send + Sync,
{
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        _state: &S,
    ) -> Result<Self, Self::Rejection> {
        let ip = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|ci| ci.0.ip());
        Ok(Self(ip))
    }
}

fn verify_peer_ip_allowed(peer: Option<IpAddr>) -> MeshApiResult<()> {
    if let Some(ip) = peer {
        if !is_allowed_mesh_peer_ip(ip) {
            return Err(mesh_error(
                StatusCode::FORBIDDEN,
                "disallowed_mesh_peer_ip",
                "peer IP is outside sovereign loopback/RFC1918/Tailscale-CGNAT/ULA boundary",
            ));
        }
    }
    Ok(())
}

fn verify_timestamp_fresh(timestamp_ms: u64, now_ms: u64) -> MeshApiResult<()> {
    if timestamp_ms.abs_diff(now_ms) > MAX_MESH_CLOCK_SKEW_MS {
        return Err(mesh_error(
            StatusCode::UNAUTHORIZED,
            "expired_or_skewed_timestamp",
            "signed mesh request timestamp exceeded ±90s freshness window",
        ));
    }
    Ok(())
}

fn is_totp_step_already_consumed(guard: &HubState, step: u64) -> bool {
    guard.consumed_totp_steps.contains(&step)
        || guard
            .highest_consumed_totp_step
            .is_some_and(|highest| step <= highest)
}

fn commit_consumed_totp_step(guard: &mut HubState, step: u64) {
    guard.highest_consumed_totp_step = Some(
        guard
            .highest_consumed_totp_step
            .map_or(step, |cur| cur.max(step)),
    );
    guard.consumed_totp_steps.insert(step);
    guard.consumed_totp_order.push_back(step);
    while guard.consumed_totp_order.len() > 512 {
        if let Some(old) = guard.consumed_totp_order.pop_front() {
            guard.consumed_totp_steps.remove(&old);
        }
    }
}

fn record_request_nonce_once(guard: &mut HubState, key: String) -> bool {
    if !guard.seen_request_nonces.insert(key.clone()) {
        return false;
    }
    guard.seen_nonce_order.push_back(key);
    while guard.seen_nonce_order.len() > 2048 {
        if let Some(old) = guard.seen_nonce_order.pop_front() {
            guard.seen_request_nonces.remove(&old);
        }
    }
    true
}

/// Build the stateful Axum sub-router (`Router<Arc<DeviceMeshHub>>`) for `/api/mesh/*`.
pub fn mesh_router() -> Router<Arc<DeviceMeshHub>> {
    Router::new()
        .route("/api/mesh/pair", post(pair_handler))
        .route("/api/mesh/offload", post(offload_handler))
        .route("/api/mesh/vault/sync", post(vault_sync_handler))
        .route("/api/mesh/approvals", get(list_approvals_handler))
        .route(
            "/api/mesh/approvals/:id/decide",
            post(decide_approval_handler),
        )
        .layer(DefaultBodyLimit::max(MAX_MESH_BODY_BYTES))
}

/// Bind `hub` into a polymorphic `Router<S>` suitable for merging into `EvolveServer::router`.
pub fn routes<S>(hub: Arc<DeviceMeshHub>) -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    mesh_router().with_state(hub)
}

/// Build a standalone `Router` mounting `/api/mesh/*` behind [`enforce_lan_surface_isolation`].
pub fn standalone_router(hub: Arc<DeviceMeshHub>) -> Router {
    mesh_router()
        .with_state(hub)
        .layer(middleware::from_fn(enforce_lan_surface_isolation))
}

fn privacy_tier_slug(tier: PrivacyTier) -> &'static str {
    match tier {
        PrivacyTier::SovereignLoopback => "sovereign_loopback",
        PrivacyTier::PrivateLanCompute => "private_lan_compute",
        PrivacyTier::TunneledCompute => "tunneled_compute",
        PrivacyTier::HuggingFaceProvider => "huggingface_provider",
        PrivacyTier::ExternalCloud => "external_cloud",
    }
}

async fn pair_handler(
    State(hub): State<Arc<DeviceMeshHub>>,
    MaybePeerIp(peer_ip): MaybePeerIp,
    Json(body): Json<PairDeviceRequest>,
) -> MeshApiResult<Json<Value>> {
    verify_peer_ip_allowed(peer_ip)?;
    hub.check_identity_health()
        .map_err(MeshError::into_api_error)?;
    if !hub.is_lan_mesh_enabled() {
        return Err(mesh_error(
            StatusCode::FORBIDDEN,
            "mesh_pairing_disabled",
            "LAN/USB mesh pairing is not enabled on this desktop server",
        ));
    }
    let now_ms = now_unix_ms();
    verify_timestamp_fresh(body.timestamp_ms, now_ms)?;

    let device_id = body.device_id.trim();
    if !validate_slug_id(device_id, 2, 64) || device_id.contains(':') {
        return Err(mesh_error(
            StatusCode::BAD_REQUEST,
            "invalid_device_id",
            "device_id must be 2..=64 ASCII slug characters without colons",
        ));
    }
    let device_name = sanitize_display_text(&body.device_name, 128);
    let platform = sanitize_display_text(&body.platform, 32);
    if device_name.is_empty() || platform.is_empty() {
        return Err(mesh_error(
            StatusCode::BAD_REQUEST,
            "invalid_device_metadata",
            "device_name and platform must be non-empty",
        ));
    }

    let device_pk = hex_decode_exact::<32>(&body.device_public_key_hex)
        .map_err(|e| mesh_error(StatusCode::BAD_REQUEST, "invalid_public_key_hex", e))?;
    if !is_valid_ed25519_public_key(&device_pk) {
        return Err(mesh_error(
            StatusCode::BAD_REQUEST,
            "invalid_ed25519_public_key",
            "device Ed25519 public key is non-canonical or small-order",
        ));
    }
    let pk_hex = hex::encode(device_pk);
    let totp_trimmed = body.totp_code.trim();
    let transcript = build_pair_transcript(device_id, &pk_hex, totp_trimmed, body.timestamp_ms);

    let supplied_hmac = hex_decode_exact::<32>(&body.hmac_hex)
        .map_err(|e| mesh_error(StatusCode::UNAUTHORIZED, "invalid_pairing_hmac", e))?;
    let expected_hmac = hmac_sha256(hub.pairing_secret_bytes(), transcript.as_bytes());
    if !ct_eq(&supplied_hmac, &expected_hmac) {
        return Err(mesh_error(
            StatusCode::UNAUTHORIZED,
            "invalid_pairing_hmac",
            "HMAC-SHA256 verification failed against shared pairing secret",
        ));
    }

    let Some(matched_step) = verify_totp_window(
        hub.pairing_secret_bytes(),
        totp_trimmed,
        now_ms,
        DEFAULT_TOTP_STEP_SECS,
        DEFAULT_TOTP_SKEW_STEPS,
    ) else {
        return Err(mesh_error(
            StatusCode::UNAUTHORIZED,
            "invalid_totp_code",
            "6-digit TOTP verification failed within ±1 step window",
        ));
    };

    let device_sig = hex_decode_exact::<64>(&body.device_signature_hex)
        .map_err(|e| mesh_error(StatusCode::UNAUTHORIZED, "invalid_ed25519_signature", e))?;
    if !ed25519_verify(&device_pk, transcript.as_bytes(), &device_sig) {
        return Err(mesh_error(
            StatusCode::UNAUTHORIZED,
            "invalid_ed25519_signature",
            "device Ed25519 proof-of-possession signature failed verification",
        ));
    }

    // P0 #1: Verify cryptographic P-256 hardware biometric attestation envelope when supplied,
    // or record unattested legacy biometric keys with `biometric_hardware_attested = false`!
    struct VerifiedPairBiometric {
        legacy_ed25519_pk: Option<[u8; 32]>,
        p256_uncompressed_pk: Option<[u8; 65]>,
        attestation_root_p256: Option<[u8; 65]>,
        provenance: Option<String>,
        hardware_attested: bool,
    }

    let pair_bio: VerifiedPairBiometric = if let Some(ref attest_env) =
        body.biometric_hardware_attestation
    {
        let (bio_p256, root_p256, canonical_prov) = attest_env
            .verify_for_device(device_id, &platform)
            .map_err(|e| {
                mesh_error(
                    StatusCode::FORBIDDEN,
                    "biometric_hardware_attestation_required",
                    e,
                )
            })?;

        if let Some(raw_top_bio) = body
            .biometric_pubkey_hex
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let top_bytes = hex::decode(raw_top_bio).map_err(|e| {
                mesh_error(
                    StatusCode::FORBIDDEN,
                    "biometric_hardware_attestation_required",
                    format!("invalid biometric_pubkey_hex: {e}"),
                )
            })?;
            let top_norm = p256_normalize_uncompressed_pubkey(&top_bytes).ok_or_else(|| {
                mesh_error(
                    StatusCode::FORBIDDEN,
                    "biometric_hardware_attestation_required",
                    "biometric_pubkey_hex is not a valid NIST P-256 public key",
                )
            })?;
            if !ct_eq(&top_norm, &bio_p256) {
                return Err(mesh_error(
                    StatusCode::FORBIDDEN,
                    "biometric_hardware_attestation_required",
                    "biometric_pubkey_hex disagrees with biometric_hardware_attestation",
                ));
            }
        }

        let bind_sig_raw = body
            .biometric_key_bind_sig_hex
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                mesh_error(
                    StatusCode::FORBIDDEN,
                    "biometric_hardware_attestation_required",
                    "missing biometric_key_bind_sig_hex proving transport binding of hardware P-256 biometric key",
                )
            })?;
        let bind_sig = hex_decode_exact::<64>(bind_sig_raw).map_err(|e| {
            mesh_error(
                StatusCode::FORBIDDEN,
                "biometric_hardware_attestation_required",
                e,
            )
        })?;
        let canonical_bio_hex = hex::encode(bio_p256);
        let bind_tx_canonical = build_biometric_key_bind_transcript(
            device_id,
            &pk_hex,
            &canonical_bio_hex,
            body.timestamp_ms,
        );
        let supplied_bio_str = body
            .biometric_pubkey_hex
            .as_deref()
            .unwrap_or(&attest_env.biometric_pubkey_hex);
        let bind_tx_supplied = build_biometric_key_bind_transcript(
            device_id,
            &pk_hex,
            supplied_bio_str,
            body.timestamp_ms,
        );
        if !ed25519_verify(&device_pk, bind_tx_canonical.as_bytes(), &bind_sig)
            && !ed25519_verify(&device_pk, bind_tx_supplied.as_bytes(), &bind_sig)
        {
            return Err(mesh_error(
                StatusCode::FORBIDDEN,
                "biometric_hardware_attestation_required",
                "biometric_key_bind_sig_hex verification failed against device transport Ed25519 key",
            ));
        }

        VerifiedPairBiometric {
            legacy_ed25519_pk: None,
            p256_uncompressed_pk: Some(bio_p256),
            attestation_root_p256: Some(root_p256),
            provenance: Some(canonical_prov.to_string()),
            hardware_attested: true,
        }
    } else if let Some(raw_bio_hex) = body
        .biometric_pubkey_hex
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        // Unattested P-256 biometric keys without `biometric_hardware_attestation` are rejected fail-closed!
        if raw_bio_hex.len() != 64 {
            return Err(mesh_error(
                StatusCode::FORBIDDEN,
                "biometric_hardware_attestation_required",
                "unattested P-256 biometric_pubkey_hex rejected: biometric_hardware_attestation proof is required",
            ));
        }
        let bio_pk = hex_decode_exact::<32>(raw_bio_hex).map_err(|e| {
            mesh_error(StatusCode::FORBIDDEN, "biometric_attestation_unverified", e)
        })?;
        if !is_valid_ed25519_public_key(&bio_pk) {
            return Err(mesh_error(
                StatusCode::FORBIDDEN,
                "biometric_attestation_unverified",
                "biometric Ed25519 public key is non-canonical or small-order",
            ));
        }
        if ct_eq(&bio_pk, &device_pk) {
            return Err(mesh_error(
                StatusCode::FORBIDDEN,
                "biometric_attestation_unverified",
                "biometric_pubkey_hex must be a dedicated hardware-biometric key distinct from the device transport key",
            ));
        }
        let bind_sig_raw = body
            .biometric_key_bind_sig_hex
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                mesh_error(
                    StatusCode::FORBIDDEN,
                    "biometric_attestation_unverified",
                    "missing biometric_key_bind_sig_hex proving transport binding of biometric_pubkey_hex",
                )
            })?;
        let bind_sig = hex_decode_exact::<64>(bind_sig_raw).map_err(|e| {
            mesh_error(StatusCode::FORBIDDEN, "biometric_attestation_unverified", e)
        })?;
        let bio_pk_hex = hex::encode(bio_pk);
        let bind_tx =
            build_biometric_key_bind_transcript(device_id, &pk_hex, &bio_pk_hex, body.timestamp_ms);
        if !ed25519_verify(&device_pk, bind_tx.as_bytes(), &bind_sig) {
            return Err(mesh_error(
                StatusCode::FORBIDDEN,
                "biometric_attestation_unverified",
                "biometric_key_bind_sig_hex verification failed against device Ed25519 key",
            ));
        }
        VerifiedPairBiometric {
            legacy_ed25519_pk: Some(bio_pk),
            p256_uncompressed_pk: None,
            attestation_root_p256: None,
            provenance: None,
            hardware_attested: false,
        }
    } else {
        VerifiedPairBiometric {
            legacy_ed25519_pk: None,
            p256_uncompressed_pk: None,
            attestation_root_p256: None,
            provenance: None,
            hardware_attested: false,
        }
    };

    // Enforce trusted hardware attestation root membership BEFORE persisting pairing!
    if let Some(root_p256) = pair_bio.attestation_root_p256 {
        let root_trusted = {
            let guard = hub.state.lock().map_err(|_| {
                mesh_error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "lock_poisoned",
                    "mesh lock poisoned",
                )
            })?;
            guard
                .trusted_attestation_roots_p256
                .values()
                .any(|trusted| ct_eq(trusted, &root_p256))
        };
        if !root_trusted {
            return Err(mesh_error(
                StatusCode::FORBIDDEN,
                "biometric_hardware_attestation_required",
                "attestation_root_pubkey_hex is not enrolled in DeviceMeshHub trusted hardware attestation roots",
            ));
        }
    }

    let req_bytes = serde_json::to_vec(&body)
        .map(|v| v.len() as u64)
        .unwrap_or(0);
    let hub_for_pair = hub.clone();
    let device_id_owned = device_id.to_string();
    let pk_hex_for_pair = pk_hex.clone();
    let peer_ip_str = peer_ip.map(|ip| ip.to_string());
    let (paired, upstream_tier, committed_state_version) =
        tokio::task::spawn_blocking(move || -> Result<(PairedDevice, PrivacyTier, u64), MeshError> {
            hub_for_pair.with_exclusive_mesh_op(true, |hub_inner, disk_opt| {
                let mut guard = hub_inner
                    .state
                    .lock()
                    .map_err(|_| MeshError::LockPoisoned("mesh lock poisoned".to_string()))?;
                if let Some(ref load_err) = guard.persisted_load_error {
                    return Err(MeshError::PersistenceFailed(format!(
                        "refusing to pair while on-disk {MESH_STATE_FILENAME} is corrupt: {load_err}"
                    )));
                }
                let base_version = reconcile_monotonic_disk_state(&mut guard, disk_opt)?;
                if is_totp_step_already_consumed(&guard, matched_step) {
                    guard.totp_replay_blocks = guard.totp_replay_blocks.saturating_add(1);
                    return Err(MeshError::Conflict {
                        code: "totp_replay_rejected",
                        detail: "TOTP time-step was already consumed; wait for the next 30s TOTP window".to_string(),
                    });
                }
                let mut effective_bio_pk = pair_bio.legacy_ed25519_pk;
                let mut effective_p256_pk = pair_bio.p256_uncompressed_pk.map(|k| k.to_vec());
                let mut effective_bio_alg = pair_bio
                    .p256_uncompressed_pk
                    .map(|_| BIOMETRIC_ALG_P256_ECDSA_SHA256.to_string());
                let mut effective_bio_prov = pair_bio.provenance.clone();
                let mut effective_bio_root_hex = pair_bio.attestation_root_p256.map(hex::encode);
                let mut effective_bio_attested = pair_bio.hardware_attested;
                if let Some(existing) = guard.paired_devices.get(&device_id_owned) {
                    if !ct_eq(&existing.ed25519_public_key, &device_pk) {
                        return Err(MeshError::Conflict {
                            code: "device_key_pin_mismatch",
                            detail: "device_id is already pinned to a different Ed25519 public key"
                                .to_string(),
                        });
                    }
                    if existing
                        .biometric_public_key
                        .zip(pair_bio.legacy_ed25519_pk)
                        .is_some_and(|(prev_bio, new_bio)| !ct_eq(&prev_bio, &new_bio))
                    {
                        return Err(MeshError::Conflict {
                            code: "device_key_pin_mismatch",
                            detail: "device_id is already pinned to a different biometric Ed25519 public key"
                                .to_string(),
                        });
                    }
                    if let (Some(ref prev_p256), Some(ref new_p256)) = (
                        &existing.biometric_p256_public_key,
                        &pair_bio.p256_uncompressed_pk,
                    ) {
                        if !ct_eq(prev_p256.as_slice(), new_p256) {
                            return Err(MeshError::Conflict {
                                code: "device_key_pin_mismatch",
                                detail: "device_id is already pinned to a different hardware P-256 biometric key"
                                    .to_string(),
                            });
                        }
                    }
                    if effective_bio_pk.is_none() && effective_p256_pk.is_none() {
                        effective_bio_pk = existing.biometric_public_key;
                        effective_p256_pk = existing.biometric_p256_public_key.clone();
                        effective_bio_alg = existing.biometric_key_algorithm.clone();
                        effective_bio_prov = existing.biometric_key_provenance.clone();
                        effective_bio_root_hex = existing.biometric_attestation_root_hex.clone();
                        effective_bio_attested = existing.biometric_hardware_attested;
                    }
                }
                let effective_bio_hex = effective_p256_pk
                    .as_ref()
                    .map(hex::encode)
                    .or_else(|| effective_bio_pk.map(hex::encode));
                let fingerprint_hex = ed25519_fingerprint_hex(&device_pk);
                let record = PairedDevice {
                    device_id: device_id_owned.clone(),
                    device_name,
                    platform,
                    ed25519_public_key: device_pk,
                    public_key_hex: pk_hex_for_pair,
                    fingerprint_hex,
                    biometric_public_key: effective_bio_pk,
                    biometric_p256_public_key: effective_p256_pk,
                    biometric_public_key_hex: effective_bio_hex,
                    biometric_key_algorithm: effective_bio_alg,
                    biometric_key_provenance: effective_bio_prov,
                    biometric_attestation_root_hex: effective_bio_root_hex,
                    biometric_hardware_attested: effective_bio_attested,
                    paired_at_ms: now_ms,
                    last_seen_ms: now_ms,
                    peer_ip: peer_ip_str,
                };

                let next_version = base_version.checked_add(1).ok_or_else(|| {
                    MeshError::PersistenceFailed("mesh state_version overflow".to_string())
                })?;
                let mut next_devices = guard.paired_devices.clone();
                next_devices.insert(device_id_owned.clone(), record.clone());
                let next_highest_totp = Some(
                    guard
                        .highest_consumed_totp_step
                        .map_or(matched_step, |cur| cur.max(matched_step)),
                );
                let snapshot = build_persisted_mesh_snapshot(
                    next_version,
                    &next_devices,
                    &guard.trusted_attestation_roots_p256,
                    next_highest_totp,
                    &guard.vault_versions,
                    &guard.vault_digests,
                );
                let mesh_root = hub_inner.ensure_mesh_vault_root()?;
                persist_mesh_state_file(&mesh_root, &snapshot)?;

                // Only commit in-memory version, TOTP step, and paired device AFTER disk persistence succeeds!
                commit_consumed_totp_step(&mut guard, matched_step);
                guard.paired_devices = next_devices;
                guard.state_version = next_version;
                guard.lan_bytes_received = guard.lan_bytes_received.saturating_add(req_bytes);
                let tier = classify_endpoint_privacy_tier(&guard.upstream_endpoint);
                Ok((record, tier, next_version))
            })
        })
        .await
        .map_err(|_| {
            mesh_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "mesh_persistence_failed",
                "mesh pairing persistence worker failed",
            )
        })?
        .map_err(MeshError::into_api_error)?;

    let ack_msg = build_paired_ack_transcript(&paired.device_id, &pk_hex, body.timestamp_ms);
    let desktop_sig = ed25519_sign(hub.desktop_seed_bytes(), ack_msg.as_bytes());
    let payload = json!({
        "status": "paired",
        "hub_id": hub.hub_id(),
        "device_id": paired.device_id,
        "device_fingerprint_hex": paired.fingerprint_hex,
        "desktop_public_key_hex": hub.desktop_public_key_hex(),
        "desktop_fingerprint_hex": hub.desktop_fingerprint_hex(),
        "desktop_signature_hex": hex::encode(desktop_sig),
        "upstream_privacy_tier": privacy_tier_slug(upstream_tier),
        "biometric_hardware_attested": paired.biometric_hardware_attested,
        "state_version": committed_state_version,
        "cloud_bytes_sent": 0,
    });
    let resp_bytes = serde_json::to_vec(&payload)
        .map(|v| v.len() as u64)
        .unwrap_or(0);
    if let Ok(mut guard) = hub.state.lock() {
        guard.lan_bytes_sent = guard.lan_bytes_sent.saturating_add(resp_bytes);
    }
    Ok(Json(payload))
}

/// Compute the canonical `SHA-256` prompt digest bound into `POST /api/mesh/offload` signatures.
pub fn compute_offload_prompt_sha256(system_prompt: Option<&str>, prompt: &str) -> String {
    let sys = system_prompt.unwrap_or("");
    let mut hasher = Sha256::new();
    hasher.update(sys.as_bytes());
    hasher.update(b"\n");
    hasher.update(prompt.as_bytes());
    hex::encode(hasher.finalize())
}

async fn forward_sovereign_chat_completion(
    client: &Client,
    upstream_base: &str,
    model: &str,
    req: &MeshOffloadRequest,
) -> MeshApiResult<OffloadInferenceOutput> {
    let base_tier = classify_endpoint_privacy_tier(upstream_base);
    if !matches!(
        base_tier,
        PrivacyTier::SovereignLoopback | PrivacyTier::PrivateLanCompute
    ) {
        return Err(mesh_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "cloud_upstream_blocked",
            "Desktop upstream endpoint is not SovereignLoopback or PrivateLanCompute",
        ));
    }

    let chat_url = format!("{}/chat/completions", upstream_base.trim_end_matches('/'));
    let final_tier = classify_endpoint_privacy_tier(&chat_url);
    if !matches!(
        final_tier,
        PrivacyTier::SovereignLoopback | PrivacyTier::PrivateLanCompute
    ) {
        return Err(mesh_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "cloud_upstream_blocked",
            "Constructed completions URL failed sovereign loopback/LAN classification",
        ));
    }

    let mut messages = Vec::with_capacity(2);
    if let Some(sys) = req
        .system_prompt
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        messages.push(json!({"role": "system", "content": sys}));
    }
    messages.push(json!({"role": "user", "content": req.prompt}));

    let max_tokens = req.max_tokens.unwrap_or(1024).clamp(1, 4096);
    let temperature = req.temperature.unwrap_or(0.2).clamp(0.0, 2.0);
    let wire_body = json!({
        "model": model,
        "messages": messages,
        "max_tokens": max_tokens,
        "temperature": temperature,
        "stream": false,
    });

    let resp = client
        .post(&chat_url)
        .json(&wire_body)
        .send()
        .await
        .map_err(|_| {
            mesh_error(
                StatusCode::BAD_GATEWAY,
                "sovereign_upstream_unreachable",
                "Local/LAN inference backend did not respond",
            )
        })?;
    if !resp.status().is_success() {
        return Err(mesh_error(
            StatusCode::BAD_GATEWAY,
            "sovereign_upstream_error",
            format!(
                "Local/LAN inference backend returned HTTP {}",
                resp.status().as_u16()
            ),
        ));
    }
    let parsed: Value = resp.json().await.map_err(|_| {
        mesh_error(
            StatusCode::BAD_GATEWAY,
            "sovereign_upstream_invalid_json",
            "Local/LAN inference backend returned malformed JSON",
        )
    })?;
    let content = parsed["choices"][0]["message"]["content"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let served_model = parsed["model"].as_str().unwrap_or(model).to_string();
    let prompt_tokens = parsed["usage"]["prompt_tokens"].as_u64().unwrap_or(0) as usize;
    let completion_tokens = parsed["usage"]["completion_tokens"].as_u64().unwrap_or(0) as usize;
    Ok(OffloadInferenceOutput {
        content,
        model: served_model,
        prompt_tokens,
        completion_tokens,
    })
}

async fn offload_handler(
    State(hub): State<Arc<DeviceMeshHub>>,
    MaybePeerIp(peer_ip): MaybePeerIp,
    Json(body): Json<MeshOffloadRequest>,
) -> MeshApiResult<Json<Value>> {
    verify_peer_ip_allowed(peer_ip)?;
    hub.check_identity_health()
        .map_err(MeshError::into_api_error)?;
    if !hub.is_lan_mesh_enabled() {
        return Err(mesh_error(
            StatusCode::FORBIDDEN,
            "mesh_pairing_disabled",
            "LAN/USB mesh offload is disabled on this desktop server",
        ));
    }
    let now_ms = now_unix_ms();
    verify_timestamp_fresh(body.timestamp_ms, now_ms)?;

    let device_id = body.device_id.trim();
    let request_id = body.request_id.trim();
    if !validate_slug_id(device_id, 2, 64) || !validate_slug_id(request_id, 8, 64) {
        return Err(mesh_error(
            StatusCode::BAD_REQUEST,
            "invalid_offload_identifiers",
            "device_id and request_id must be valid ASCII slugs",
        ));
    }
    if body.prompt.trim().is_empty() || body.prompt.len() > 65_536 {
        return Err(mesh_error(
            StatusCode::BAD_REQUEST,
            "invalid_offload_prompt",
            "prompt must be non-empty and at most 65536 bytes",
        ));
    }

    let sig = hex_decode_exact::<64>(&body.signature_hex)
        .map_err(|e| mesh_error(StatusCode::UNAUTHORIZED, "invalid_ed25519_signature", e))?;
    let prompt_sha = compute_offload_prompt_sha256(body.system_prompt.as_deref(), &body.prompt);
    let transcript =
        build_offload_transcript(device_id, request_id, body.timestamp_ms, &prompt_sha);
    let req_bytes = serde_json::to_vec(&body)
        .map(|v| v.len() as u64)
        .unwrap_or(0);

    let (upstream_ep, model_name, tier, local_handler) = {
        let mut guard = hub.state.lock().map_err(|_| {
            mesh_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "lock_poisoned",
                "mesh lock poisoned",
            )
        })?;
        let Some(device) = guard.paired_devices.get_mut(device_id) else {
            return Err(mesh_error(
                StatusCode::UNAUTHORIZED,
                "unpaired_device",
                "device_id is not paired with this desktop mesh hub",
            ));
        };
        if !ed25519_verify(&device.ed25519_public_key, transcript.as_bytes(), &sig) {
            return Err(mesh_error(
                StatusCode::UNAUTHORIZED,
                "invalid_ed25519_signature",
                "Ed25519 signature verification failed for offload request",
            ));
        }
        device.last_seen_ms = now_ms;

        if !record_request_nonce_once(&mut guard, format!("offload:{device_id}:{request_id}")) {
            return Err(mesh_error(
                StatusCode::CONFLICT,
                "replay_detected",
                "offload request_id was already processed",
            ));
        }
        guard.lan_bytes_received = guard.lan_bytes_received.saturating_add(req_bytes);

        let tier = classify_endpoint_privacy_tier(&guard.upstream_endpoint);
        if !matches!(
            tier,
            PrivacyTier::SovereignLoopback | PrivacyTier::PrivateLanCompute
        ) {
            guard.cloud_egress_blocks = guard.cloud_egress_blocks.saturating_add(1);
            return Err((
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({
                    "error": "cloud_upstream_blocked",
                    "privacy_tier": privacy_tier_slug(tier),
                    "cloud_bytes_sent": 0,
                    "detail": "Desktop upstream endpoint is not SovereignLoopback or PrivateLanCompute; refusing mobile offload",
                })),
            ));
        }

        let effective_model = body
            .model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(guard.configured_model.as_str())
            .to_string();
        (
            guard.upstream_endpoint.clone(),
            effective_model,
            tier,
            guard.local_offload_handler.clone(),
        )
    };

    let output = if let Some(handler) = local_handler {
        handler(&body)
            .map_err(|e| mesh_error(StatusCode::BAD_GATEWAY, "sovereign_inference_failed", e))?
    } else {
        forward_sovereign_chat_completion(&hub.http_client, &upstream_ep, &model_name, &body)
            .await?
    };

    let content_sha = sha256_hex(output.content.as_bytes());
    let resp_transcript =
        format!("selfware-mesh-offload-resp:v1:{device_id}:{request_id}:{content_sha}");
    let desktop_sig = ed25519_sign(hub.desktop_seed_bytes(), resp_transcript.as_bytes());
    let payload = json!({
        "status": "ok",
        "request_id": request_id,
        "model": output.model,
        "content": output.content,
        "content_sha256": content_sha,
        "prompt_tokens": output.prompt_tokens,
        "completion_tokens": output.completion_tokens,
        "privacy_tier": privacy_tier_slug(tier),
        "cloud_bytes_sent": 0,
        "desktop_signature_hex": hex::encode(desktop_sig),
    });
    let resp_bytes = serde_json::to_vec(&payload)
        .map(|v| v.len() as u64)
        .unwrap_or(0);
    if let Ok(mut guard) = hub.state.lock() {
        guard.lan_bytes_sent = guard.lan_bytes_sent.saturating_add(resp_bytes);
    }
    Ok(Json(payload))
}

async fn vault_sync_handler(
    State(hub): State<Arc<DeviceMeshHub>>,
    MaybePeerIp(peer_ip): MaybePeerIp,
    Json(body): Json<MeshVaultSyncRequest>,
) -> MeshApiResult<Json<Value>> {
    verify_peer_ip_allowed(peer_ip)?;
    hub.check_identity_health()
        .map_err(MeshError::into_api_error)?;
    if !hub.is_lan_mesh_enabled() {
        return Err(mesh_error(
            StatusCode::FORBIDDEN,
            "mesh_pairing_disabled",
            "LAN/USB mesh vault sync is disabled on this desktop server",
        ));
    }
    let now_ms = now_unix_ms();
    verify_timestamp_fresh(body.timestamp_ms, now_ms)?;

    let device_id = body.device_id.trim();
    let app_id = body.app_id.trim();
    let artifact_kind = body.artifact_kind.trim();
    if !validate_slug_id(device_id, 2, 64)
        || !validate_app_slug(app_id)
        || !validate_artifact_kind(artifact_kind)
    {
        return Err(mesh_error(
            StatusCode::BAD_REQUEST,
            "invalid_vault_identifiers",
            "device_id, app_id, or artifact_kind failed strict slug validation",
        ));
    }

    let blob_bytes = hex::decode(body.blob_hex.trim()).map_err(|e| {
        mesh_error(
            StatusCode::BAD_REQUEST,
            "invalid_blob_hex",
            format!("invalid hex: {e}"),
        )
    })?;
    if !(MIN_SWMV_BLOB_BYTES..=MAX_SYNC_BLOB_BYTES).contains(&blob_bytes.len()) {
        return Err(mesh_error(
            StatusCode::BAD_REQUEST,
            "invalid_swmv_size",
            format!("SWMV blob size {} outside allowed bounds", blob_bytes.len()),
        ));
    }
    if &blob_bytes[..5] != SWMV_V1_HEADER {
        return Err(mesh_error(
            StatusCode::BAD_REQUEST,
            "invalid_swmv_magic",
            "vault delta must begin with exact SWMV\\x01 encrypted envelope header",
        ));
    }

    let actual_sha = sha256_hex(&blob_bytes);
    let supplied_sha = body.blob_sha256.trim().to_ascii_lowercase();
    if !ct_eq(actual_sha.as_bytes(), supplied_sha.as_bytes()) {
        return Err(mesh_error(
            StatusCode::BAD_REQUEST,
            "blob_sha256_mismatch",
            "SWMV\\x01 blob SHA-256 digest does not match declared blob_sha256",
        ));
    }

    let sig = hex_decode_exact::<64>(&body.signature_hex)
        .map_err(|e| mesh_error(StatusCode::UNAUTHORIZED, "invalid_ed25519_signature", e))?;
    let transcript = build_vault_sync_transcript(
        device_id,
        app_id,
        artifact_kind,
        body.version,
        &actual_sha,
        body.timestamp_ms,
    );
    let req_bytes = serde_json::to_vec(&body)
        .map(|v| v.len() as u64)
        .unwrap_or(0);
    let slot_key = (
        device_id.to_string(),
        app_id.to_string(),
        artifact_kind.to_string(),
    );

    let stored_len = blob_bytes.len();
    let hub_for_io = hub.clone();
    let dev_owned = device_id.to_string();
    let filename = format!("{app_id}__{artifact_kind}.swmv");
    let transcript_owned = transcript.clone();
    let actual_sha_for_io = actual_sha.clone();
    let incoming_version = body.version;

    // Serialize read-verify-persist-commit under the operation-level lock (`op_lock` + `flock(LOCK_EX)`),
    // verifying monotonic version BEFORE writing and committing in-memory version bumps ONLY after
    // both the `.swmv` artifact and `mesh_state.json` have been durably persisted!
    let committed_state_version = tokio::task::spawn_blocking(move || -> Result<u64, MeshError> {
        hub_for_io.with_exclusive_mesh_op(false, |hub_inner, disk_opt| {
            let (
                base_version,
                next_devices,
                trusted_roots_for_snap,
                highest_totp,
                mut next_versions,
                mut next_digests,
            ) = {
                let mut guard = hub_inner
                    .state
                    .lock()
                    .map_err(|_| MeshError::LockPoisoned("mesh lock poisoned".to_string()))?;
                if let Some(ref load_err) = guard.persisted_load_error {
                    return Err(MeshError::PersistenceFailed(format!(
                        "refusing vault sync while on-disk {MESH_STATE_FILENAME} is corrupt: {load_err}"
                    )));
                }
                let base_version = reconcile_monotonic_disk_state(&mut guard, disk_opt)?;
                let Some(device) = guard.paired_devices.get(&dev_owned) else {
                    return Err(MeshError::Unauthorized {
                        code: "unpaired_device",
                        detail: "device_id is not paired with this desktop mesh hub".to_string(),
                    });
                };
                if !ed25519_verify(
                    &device.ed25519_public_key,
                    transcript_owned.as_bytes(),
                    &sig,
                ) {
                    return Err(MeshError::Unauthorized {
                        code: "invalid_ed25519_signature",
                        detail: "Ed25519 signature verification failed for vault sync".to_string(),
                    });
                }
                if let Some(&existing_ver) = guard.vault_versions.get(&slot_key) {
                    if incoming_version < existing_ver {
                        return Err(MeshError::VersionRegression {
                            code: "vault_version_regression",
                            detail: format!(
                                "incoming version {incoming_version} < stored version {existing_ver}"
                            ),
                        });
                    }
                    if incoming_version == existing_ver {
                        if let Some(existing_sha) = guard.vault_digests.get(&slot_key) {
                            if !existing_sha.is_empty()
                                && !ct_eq(
                                    existing_sha.as_bytes(),
                                    actual_sha_for_io.as_bytes(),
                                )
                            {
                                return Err(MeshError::VersionRegression {
                                    code: "vault_version_regression",
                                    detail: format!(
                                        "incoming version {incoming_version} conflicts with already-committed digest at version {existing_ver}"
                                    ),
                                });
                            }
                        }
                    }
                }
                let mut next_devices = guard.paired_devices.clone();
                if let Some(dev_mut) = next_devices.get_mut(&dev_owned) {
                    dev_mut.last_seen_ms = now_ms;
                }
                (
                    base_version,
                    next_devices,
                    guard.trusted_attestation_roots_p256.clone(),
                    guard.highest_consumed_totp_step,
                    guard.vault_versions.clone(),
                    guard.vault_digests.clone(),
                )
            };

            let mesh_root = hub_inner.ensure_mesh_vault_root()?;
            #[cfg(unix)]
            let _created_root_flock = if disk_opt.is_none() {
                Some(acquire_mesh_flock(&mesh_root)?)
            } else {
                None
            };

            let dir = hub_inner.device_vault_dir(&dev_owned)?;
            let target_swmv = dir.join(&filename);
            let prior_swmv_bytes = fs::read(&target_swmv).ok();

            atomic_write_swmv_file(&dir, &filename, &blob_bytes)?;

            let next_state_version = base_version.checked_add(1).ok_or_else(|| {
                MeshError::PersistenceFailed("mesh state_version overflow".to_string())
            })?;
            next_versions.insert(slot_key.clone(), incoming_version);
            next_digests.insert(slot_key.clone(), actual_sha_for_io.clone());
            let snapshot = build_persisted_mesh_snapshot(
                next_state_version,
                &next_devices,
                &trusted_roots_for_snap,
                highest_totp,
                &next_versions,
                &next_digests,
            );
            if let Err(err) = persist_mesh_state_file(&mesh_root, &snapshot) {
                // Roll back the `.swmv` blob so on-disk artifact and committed state_version never diverge.
                match prior_swmv_bytes {
                    Some(prev) => {
                        let _ = atomic_write_swmv_file(&dir, &filename, &prev);
                    }
                    None => {
                        let _ = fs::remove_file(&target_swmv);
                    }
                }
                return Err(err);
            }

            let mut guard = hub_inner
                .state
                .lock()
                .map_err(|_| MeshError::LockPoisoned("mesh lock poisoned".to_string()))?;
            if let Some(dev_mut) = guard.paired_devices.get_mut(&dev_owned) {
                dev_mut.last_seen_ms = now_ms;
            }
            guard.vault_versions.insert(slot_key, incoming_version);
            guard.vault_digests = next_digests;
            guard.state_version = next_state_version;
            guard.lan_bytes_received = guard.lan_bytes_received.saturating_add(req_bytes);
            Ok(next_state_version)
        })
    })
    .await
    .map_err(|_| {
        mesh_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "mesh_persistence_failed",
            "vault write task failed",
        )
    })?
    .map_err(MeshError::into_api_error)?;

    let ack = format!(
        "selfware-mesh-vault-ack:v1:{device_id}:{app_id}:{artifact_kind}:{}:{actual_sha}",
        body.version
    );
    let desktop_sig = ed25519_sign(hub.desktop_seed_bytes(), ack.as_bytes());
    let payload = json!({
        "status": "synced",
        "device_id": device_id,
        "app_id": app_id,
        "artifact_kind": artifact_kind,
        "version": body.version,
        "state_version": committed_state_version,
        "stored_bytes": stored_len,
        "blob_sha256": actual_sha,
        "cloud_bytes_sent": 0,
        "desktop_signature_hex": hex::encode(desktop_sig),
    });
    let resp_bytes = serde_json::to_vec(&payload)
        .map(|v| v.len() as u64)
        .unwrap_or(0);
    if let Ok(mut guard) = hub.state.lock() {
        guard.lan_bytes_sent = guard.lan_bytes_sent.saturating_add(resp_bytes);
    }
    Ok(Json(payload))
}

async fn list_approvals_handler(
    State(hub): State<Arc<DeviceMeshHub>>,
    MaybePeerIp(peer_ip): MaybePeerIp,
    headers: HeaderMap,
) -> MeshApiResult<Json<Value>> {
    verify_peer_ip_allowed(peer_ip)?;
    hub.check_identity_health()
        .map_err(MeshError::into_api_error)?;
    if !hub.is_lan_mesh_enabled() {
        return Err(mesh_error(
            StatusCode::FORBIDDEN,
            "mesh_pairing_disabled",
            "LAN/USB mesh approvals polling is disabled on this desktop server",
        ));
    }

    let device_id = headers
        .get(HEADER_MESH_DEVICE)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| validate_slug_id(s, 2, 64))
        .ok_or_else(|| {
            mesh_error(
                StatusCode::UNAUTHORIZED,
                "missing_mesh_auth_headers",
                "missing or invalid x-selfware-mesh-device header",
            )
        })?;
    let ts_ms = headers
        .get(HEADER_MESH_TIMESTAMP)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
        .ok_or_else(|| {
            mesh_error(
                StatusCode::UNAUTHORIZED,
                "missing_mesh_auth_headers",
                "missing or invalid x-selfware-mesh-ts header",
            )
        })?;
    let sig_raw = headers
        .get(HEADER_MESH_SIGNATURE)
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| {
            mesh_error(
                StatusCode::UNAUTHORIZED,
                "missing_mesh_auth_headers",
                "missing x-selfware-mesh-sig header",
            )
        })?;

    let now_ms = now_unix_ms();
    verify_timestamp_fresh(ts_ms, now_ms)?;
    let sig = hex_decode_exact::<64>(sig_raw)
        .map_err(|e| mesh_error(StatusCode::UNAUTHORIZED, "invalid_ed25519_signature", e))?;
    let transcript = build_poll_approvals_transcript(device_id, ts_ms);

    let pending: Vec<PendingApprovalCard> = {
        let mut guard = hub.state.lock().map_err(|_| {
            mesh_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "lock_poisoned",
                "mesh lock poisoned",
            )
        })?;
        let Some(device) = guard.paired_devices.get_mut(device_id) else {
            return Err(mesh_error(
                StatusCode::UNAUTHORIZED,
                "unpaired_device",
                "device_id is not paired with this desktop mesh hub",
            ));
        };
        if !ed25519_verify(&device.ed25519_public_key, transcript.as_bytes(), &sig) {
            return Err(mesh_error(
                StatusCode::UNAUTHORIZED,
                "invalid_ed25519_signature",
                "Ed25519 signature verification failed for approvals poll",
            ));
        }
        device.last_seen_ms = now_ms;

        let mut cards = Vec::new();
        for card in guard.approvals.values_mut() {
            if card.status == ApprovalCardStatus::Pending && now_ms > card.expires_at_ms {
                card.status = ApprovalCardStatus::Expired;
            }
            if card.status == ApprovalCardStatus::Pending {
                cards.push(card.clone());
            }
        }
        cards
    };

    let payload = json!({
        "approvals": pending,
        "count": pending.len(),
        "cloud_bytes_sent": 0,
    });
    let resp_bytes = serde_json::to_vec(&payload)
        .map(|v| v.len() as u64)
        .unwrap_or(0);
    if let Ok(mut guard) = hub.state.lock() {
        guard.lan_bytes_sent = guard.lan_bytes_sent.saturating_add(resp_bytes);
    }
    Ok(Json(payload))
}

async fn decide_approval_handler(
    State(hub): State<Arc<DeviceMeshHub>>,
    MaybePeerIp(peer_ip): MaybePeerIp,
    AxumPath(approval_id): AxumPath<String>,
    Json(body): Json<DecideApprovalRequest>,
) -> MeshApiResult<Json<Value>> {
    verify_peer_ip_allowed(peer_ip)?;
    hub.check_identity_health()
        .map_err(MeshError::into_api_error)?;
    if !hub.is_lan_mesh_enabled() {
        return Err(mesh_error(
            StatusCode::FORBIDDEN,
            "mesh_pairing_disabled",
            "LAN/USB mesh remote approval is disabled on this desktop server",
        ));
    }
    let approval_id = approval_id.trim();
    if !validate_slug_id(approval_id, 4, 64) || approval_id.contains(':') {
        return Err(mesh_error(
            StatusCode::BAD_REQUEST,
            "invalid_approval_id",
            "approval_id must be 4..=64 ASCII slug characters without colons",
        ));
    }

    let now_ms = now_unix_ms();
    verify_timestamp_fresh(body.timestamp_ms, now_ms)?;
    let parsed_decision = match ApprovalDecision::parse_wire(&body.decision) {
        Ok(d) => d,
        Err(DecisionParseError::ForbiddenEscalation) => {
            return Err(mesh_error(
                StatusCode::FORBIDDEN,
                "remote_yolo_forbidden",
                "remote approvals map strictly to 'deny' or 'once'; YOLO/session grants are forbidden",
            ));
        }
        Err(DecisionParseError::InvalidDecision) => {
            return Err(mesh_error(
                StatusCode::BAD_REQUEST,
                "invalid_decision",
                "decision must be 'deny' or 'once'",
            ));
        }
    };

    let modality = body.biometric_modality.trim().to_ascii_lowercase();
    if !ALLOWED_BIOMETRIC_MODALITIES.contains(&modality.as_str()) {
        return Err(mesh_error(
            StatusCode::FORBIDDEN,
            "biometric_modality_rejected",
            "remote approval requires a hardware biometric modality (FaceID/TouchID/StrongBox)",
        ));
    }

    let device_id = body.device_id.trim();
    let supplied_sha = body.payload_sha256.trim().to_ascii_lowercase();
    let sig = hex_decode_exact::<64>(&body.signature_hex)
        .map_err(|e| mesh_error(StatusCode::UNAUTHORIZED, "invalid_ed25519_signature", e))?;
    let transcript = build_approval_decision_transcript(
        approval_id,
        &supplied_sha,
        parsed_decision.as_canonical_str(),
        body.timestamp_ms,
        &modality,
    );
    let req_bytes = serde_json::to_vec(&body)
        .map(|v| v.len() as u64)
        .unwrap_or(0);

    let (staged_sha, card_nonce, pinned_bio_pk_hex, bio_sig_hex, closure_revalidator) = {
        let mut guard = hub.state.lock().map_err(|_| {
            mesh_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "lock_poisoned",
                "mesh lock poisoned",
            )
        })?;
        let (transport_pk, enrolled_p256_pk, bio_hw_attested) = {
            let Some(device) = guard.paired_devices.get_mut(device_id) else {
                return Err(mesh_error(
                    StatusCode::UNAUTHORIZED,
                    "unpaired_device",
                    "device_id is not paired with this desktop mesh hub",
                ));
            };
            if !ed25519_verify(&device.ed25519_public_key, transcript.as_bytes(), &sig) {
                return Err(mesh_error(
                    StatusCode::UNAUTHORIZED,
                    "invalid_ed25519_signature",
                    "Ed25519 signature verification failed for remote approval decision",
                ));
            }
            device.last_seen_ms = now_ms;
            (
                device.ed25519_public_key,
                device.biometric_p256_public_key.clone(),
                device.biometric_hardware_attested,
            )
        };
        guard.lan_bytes_received = guard.lan_bytes_received.saturating_add(req_bytes);

        let (staged_sha, card_nonce) = {
            let Some(card) = guard.approvals.get_mut(approval_id) else {
                return Err(mesh_error(
                    StatusCode::NOT_FOUND,
                    "approval_not_found",
                    "unknown approval_id",
                ));
            };
            if card.status == ApprovalCardStatus::Decided {
                return Err(mesh_error(
                    StatusCode::CONFLICT,
                    "approval_already_decided",
                    "approval card has already been decided",
                ));
            }
            if card.status == ApprovalCardStatus::Expired || now_ms > card.expires_at_ms {
                card.status = ApprovalCardStatus::Expired;
                return Err(mesh_error(
                    StatusCode::GONE,
                    "approval_expired",
                    "approval card expired before decision arrived",
                ));
            }
            (
                card.payload_sha256.clone(),
                card.biometric_challenge_nonce.clone(),
            )
        };

        if !ct_eq(supplied_sha.as_bytes(), staged_sha.as_bytes()) {
            guard.toctou_blocks = guard.toctou_blocks.saturating_add(1);
            return Err(mesh_toctou_error(
                StatusCode::CONFLICT,
                "approval_payload_toctou_mismatch",
                "signed payload_sha256 does not match staged approval payload",
            ));
        }

        // Check basic assertion presence, transport-key reuse, and challenge nonce first.
        if let Some(raw_supplied_bpk) = body
            .biometric_pubkey_hex
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if raw_supplied_bpk.len() == 64 {
                if let Ok(ed_cand) = hex_decode_exact::<32>(raw_supplied_bpk) {
                    if ct_eq(&ed_cand, &transport_pk) {
                        return Err(mesh_error(
                            StatusCode::FORBIDDEN,
                            "biometric_attestation_unverified",
                            "biometric_pubkey_hex must not reuse the device transport Ed25519 public key",
                        ));
                    }
                }
            }
        }
        let bio_sig_raw = body
            .biometric_assertion_sig_hex
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                mesh_error(
                    StatusCode::FORBIDDEN,
                    "biometric_attestation_unverified",
                    "missing biometric_assertion_sig_hex hardware-biometric signature",
                )
            })?;
        let supplied_nonce = body
            .biometric_challenge_nonce
            .as_deref()
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                mesh_error(
                    StatusCode::FORBIDDEN,
                    "biometric_attestation_unverified",
                    "missing server-issued biometric_challenge_nonce",
                )
            })?;
        if !ct_eq(supplied_nonce.as_bytes(), card_nonce.as_bytes()) {
            return Err(mesh_error(
                StatusCode::FORBIDDEN,
                "biometric_attestation_unverified",
                "biometric_challenge_nonce does not match staged approval card challenge",
            ));
        }

        // CRITICAL DESKTOP GATE (`P0 #1`):
        // Reject with `403 Forbidden ("biometric_hardware_attestation_required")` whenever the paired
        // device lacks verified platform hardware attestation — NEVER transition `card.status = Decided`
        // or release `approval_waiters`!
        if !bio_hw_attested {
            return Err(mesh_error(
                StatusCode::FORBIDDEN,
                "biometric_hardware_attestation_required",
                "paired device biometric key lacks verified platform hardware attestation; remote approval release forbidden",
            ));
        }
        let Some(pinned_p256_vec) = enrolled_p256_pk else {
            return Err(mesh_error(
                StatusCode::FORBIDDEN,
                "biometric_hardware_attestation_required",
                "paired device has no enrolled hardware-attested NIST P-256 biometric public key",
            ));
        };
        let Some(pinned_p256) = p256_normalize_uncompressed_pubkey(&pinned_p256_vec) else {
            return Err(mesh_error(
                StatusCode::FORBIDDEN,
                "biometric_hardware_attestation_required",
                "enrolled biometric P-256 public key is invalid",
            ));
        };

        if let Some(raw_supplied_bpk) = body
            .biometric_pubkey_hex
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let supplied_bytes = hex::decode(raw_supplied_bpk).map_err(|e| {
                mesh_error(
                    StatusCode::FORBIDDEN,
                    "biometric_attestation_unverified",
                    e.to_string(),
                )
            })?;
            let supplied_norm =
                p256_normalize_uncompressed_pubkey(&supplied_bytes).ok_or_else(|| {
                    mesh_error(
                        StatusCode::FORBIDDEN,
                        "biometric_attestation_unverified",
                        "biometric_pubkey_hex is not a valid NIST P-256 public key",
                    )
                })?;
            if !ct_eq(&supplied_norm, &pinned_p256) {
                return Err(mesh_error(
                    StatusCode::FORBIDDEN,
                    "biometric_attestation_unverified",
                    "biometric_pubkey_hex does not match paired device's enrolled hardware P-256 biometric key",
                ));
            }
        }

        let bio_sig_bytes = hex::decode(bio_sig_raw).map_err(|e| {
            mesh_error(
                StatusCode::FORBIDDEN,
                "biometric_attestation_unverified",
                format!("invalid hex in biometric_assertion_sig_hex: {e}"),
            )
        })?;
        let bio_transcript = build_biometric_assertion_transcript(
            device_id,
            approval_id,
            &card_nonce,
            &staged_sha,
            parsed_decision.as_canonical_str(),
            body.timestamp_ms,
            &modality,
        );
        if !p256_verify_sha256(&pinned_p256, bio_transcript.as_bytes(), &bio_sig_bytes) {
            return Err(mesh_error(
                StatusCode::FORBIDDEN,
                "biometric_attestation_unverified",
                "NIST P-256 ECDSA-SHA256 signature verification failed against paired device hardware biometric key",
            ));
        }

        if guard
            .mutated_payload_hashes
            .get(approval_id)
            .is_some_and(|mutated| !ct_eq(mutated.as_bytes(), staged_sha.as_bytes()))
        {
            guard.toctou_blocks = guard.toctou_blocks.saturating_add(1);
            return Err(mesh_toctou_error(
                StatusCode::CONFLICT,
                "approval_workspace_toctou_mismatch",
                "underlying workspace payload mutated after approval card was staged (TOCTOU blocked)",
            ));
        }

        let has_ws_revalidator = guard.workspace_file_revalidators.contains_key(approval_id);
        let closure_revalidator = guard.toctou_revalidators.get(approval_id).cloned();
        if !has_ws_revalidator && closure_revalidator.is_none() {
            guard.toctou_blocks = guard.toctou_blocks.saturating_add(1);
            return Err(mesh_toctou_error(
                StatusCode::CONFLICT,
                "approval_toctou_revalidator_missing",
                "no live decision-time TOCTOU workspace revalidator is registered for this approval card",
            ));
        }

        (
            staged_sha,
            card_nonce,
            hex::encode(pinned_p256),
            hex::encode(bio_sig_bytes),
            closure_revalidator,
        )
    };

    // Optional generic closure revalidator runs outside the state mutex (does NOT earn `toctou_verified: true`
    // unless a `WorkspaceFileRevalidator` also re-hashes the live workspace file via `O_NOFOLLOW` under the decision lock).
    let closure_reval_outcome = closure_revalidator.map(|f| f());

    let (permission_answer, verified_sha, live_workspace_toctou_verified) = {
        let mut guard = hub.state.lock().map_err(|_| {
            mesh_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "lock_poisoned",
                "mesh lock poisoned",
            )
        })?;
        if let Some(outcome) = closure_reval_outcome {
            match outcome {
                Ok(live_raw) => {
                    let live_sha = live_raw.trim().to_ascii_lowercase();
                    if !ct_eq(live_sha.as_bytes(), staged_sha.as_bytes()) {
                        guard.toctou_blocks = guard.toctou_blocks.saturating_add(1);
                        return Err(mesh_toctou_error(
                            StatusCode::CONFLICT,
                            "approval_workspace_toctou_mismatch",
                            "live workspace payload hash diverged from staged approval payload (TOCTOU blocked)",
                        ));
                    }
                }
                Err(err) => {
                    guard.toctou_blocks = guard.toctou_blocks.saturating_add(1);
                    return Err(mesh_toctou_error(
                        StatusCode::CONFLICT,
                        "approval_workspace_toctou_mismatch",
                        format!("live workspace TOCTOU revalidation failed: {err}"),
                    ));
                }
            }
        }
        if guard
            .mutated_payload_hashes
            .get(approval_id)
            .is_some_and(|mutated| !ct_eq(mutated.as_bytes(), staged_sha.as_bytes()))
        {
            guard.toctou_blocks = guard.toctou_blocks.saturating_add(1);
            return Err(mesh_toctou_error(
                StatusCode::CONFLICT,
                "approval_workspace_toctou_mismatch",
                "underlying workspace payload mutated after approval card was staged (TOCTOU blocked)",
            ));
        }

        // Re-read and hash the live workspace file via `O_NOFOLLOW` INSIDE the same decision lock
        // immediately before transitioning `Decided` and releasing the waiter channel.
        let live_workspace_toctou_verified = if let Some(ws_reval) =
            guard.workspace_file_revalidators.get(approval_id)
        {
            let bytes = match read_regular_workspace_payload(
                &ws_reval.target_file,
                &ws_reval.canonical_args,
            ) {
                Ok(b) => b,
                Err(err) => {
                    guard.toctou_blocks = guard.toctou_blocks.saturating_add(1);
                    return Err(mesh_toctou_error(
                        StatusCode::CONFLICT,
                        "approval_workspace_toctou_mismatch",
                        format!("live workspace TOCTOU revalidation failed: {err}"),
                    ));
                }
            };
            let live_sha = sha256_hex(&bytes);
            if !ct_eq(live_sha.as_bytes(), staged_sha.as_bytes()) {
                guard.toctou_blocks = guard.toctou_blocks.saturating_add(1);
                return Err(mesh_toctou_error(
                        StatusCode::CONFLICT,
                        "approval_workspace_toctou_mismatch",
                        "live workspace payload hash diverged from staged approval payload (TOCTOU blocked)",
                    ));
            }
            true
        } else {
            false
        };

        // Re-verify under the final commit lock that the paired device is STILL present and
        // `biometric_hardware_attested == true` before marking `Decided` or releasing `approval_waiters`!
        let still_attested = guard
            .paired_devices
            .get(device_id)
            .is_some_and(|d| d.biometric_hardware_attested);
        if !still_attested {
            return Err(mesh_error(
                StatusCode::FORBIDDEN,
                "biometric_hardware_attestation_required",
                "paired device lacks verified platform hardware biometric attestation at commit time",
            ));
        }

        let finish_ms = now_unix_ms();
        let Some(card) = guard.approvals.get_mut(approval_id) else {
            return Err(mesh_error(
                StatusCode::NOT_FOUND,
                "approval_not_found",
                "unknown approval_id",
            ));
        };
        if card.status == ApprovalCardStatus::Decided {
            return Err(mesh_error(
                StatusCode::CONFLICT,
                "approval_already_decided",
                "approval card has already been decided",
            ));
        }
        if card.status == ApprovalCardStatus::Expired || finish_ms > card.expires_at_ms {
            card.status = ApprovalCardStatus::Expired;
            return Err(mesh_error(
                StatusCode::GONE,
                "approval_expired",
                "approval card expired before decision completed",
            ));
        }

        let answer = parsed_decision.to_permission_answer();
        card.status = ApprovalCardStatus::Decided;
        card.resolution = Some(VerifiedApprovalResolution {
            decision: parsed_decision,
            decided_by_device_id: device_id.to_string(),
            biometric_modality: modality.clone(),
            biometric_public_key_hex: pinned_bio_pk_hex.clone(),
            biometric_challenge_nonce: card_nonce.clone(),
            biometric_assertion_sig_hex: bio_sig_hex,
            decided_at_ms: body.timestamp_ms,
            payload_sha256: staged_sha.clone(),
            toctou_verified: live_workspace_toctou_verified,
            biometric_key_signature_valid: true,
            biometric_verified: true,
            signature_hex: hex::encode(sig),
        });
        guard.toctou_revalidators.remove(approval_id);
        guard.workspace_file_revalidators.remove(approval_id);
        if let Some(tx) = guard.approval_waiters.remove(approval_id) {
            let _ = tx.send(answer);
        }
        (answer, staged_sha, live_workspace_toctou_verified)
    };

    let answer_str = match permission_answer {
        PermissionAnswer::Deny => "deny",
        PermissionAnswer::Once => "once",
        _ => unreachable!("ApprovalDecision maps strictly to Deny | Once"),
    };
    let payload = json!({
        "status": "decided",
        "approval_id": approval_id,
        "decision": parsed_decision.as_canonical_str(),
        "permission_answer": answer_str,
        "payload_sha256": verified_sha,
        "toctou_verified": live_workspace_toctou_verified,
        "biometric_key_signature_valid": true,
        "hardware_attestation_verified": true,
        "biometric_verified": true,
        "biometric_pubkey_hex": pinned_bio_pk_hex,
        "biometric_challenge_nonce": card_nonce,
        "decided_by_device_id": device_id,
        "biometric_modality": modality,
        "cloud_bytes_sent": 0,
    });
    let resp_bytes = serde_json::to_vec(&payload)
        .map(|v| v.len() as u64)
        .unwrap_or(0);
    if let Ok(mut guard) = hub.state.lock() {
        guard.lan_bytes_sent = guard.lan_bytes_sent.saturating_add(resp_bytes);
    }
    Ok(Json(payload))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use tower::ServiceExt;

    async fn send_json(
        app: Router,
        method: &str,
        uri: &str,
        peer: Option<SocketAddr>,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut builder = axum::http::Request::builder().method(method).uri(uri);
        if body.is_some() {
            builder = builder.header("content-type", "application/json");
        }
        let raw_body = body
            .map(|v| Body::from(serde_json::to_vec(&v).expect("json body")))
            .unwrap_or_else(Body::empty);
        let mut req = builder.body(raw_body).expect("build request");
        if let Some(addr) = peer {
            req.extensions_mut().insert(ConnectInfo(addr));
        }
        let resp = app.oneshot(req).await.expect("oneshot");
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), MAX_MESH_BODY_BYTES)
            .await
            .expect("read body");
        let json_val: Value = serde_json::from_slice(&bytes).unwrap_or_else(|_| json!({}));
        (status, json_val)
    }

    fn pair_test_device(
        secret: &[u8; 32],
        device_seed: &[u8; 32],
        device_id: &str,
        ts_ms: u64,
    ) -> PairDeviceRequest {
        pair_test_device_with_biometric(secret, device_seed, None, device_id, ts_ms)
    }

    fn pair_test_device_with_biometric(
        secret: &[u8; 32],
        device_seed: &[u8; 32],
        biometric_seed: Option<&[u8; 32]>,
        device_id: &str,
        ts_ms: u64,
    ) -> PairDeviceRequest {
        let device_pk = ed25519_public_key(device_seed);
        let pk_hex = hex::encode(device_pk);
        let totp = totp_6digit(secret, ts_ms, DEFAULT_TOTP_STEP_SECS);
        let transcript = build_pair_transcript(device_id, &pk_hex, &totp, ts_ms);
        let mac = hmac_sha256(secret, transcript.as_bytes());
        let sig = ed25519_sign(device_seed, transcript.as_bytes());
        let (biometric_pubkey_hex, biometric_key_bind_sig_hex) = match biometric_seed {
            Some(bseed) => {
                let bio_pk_hex = hex::encode(ed25519_public_key(bseed));
                let bind_tx =
                    build_biometric_key_bind_transcript(device_id, &pk_hex, &bio_pk_hex, ts_ms);
                let bind_sig = hex::encode(ed25519_sign(device_seed, bind_tx.as_bytes()));
                (Some(bio_pk_hex), Some(bind_sig))
            }
            None => (None, None),
        };
        PairDeviceRequest {
            device_id: device_id.to_string(),
            device_name: "Solana Seeker".to_string(),
            platform: "seeker".to_string(),
            device_public_key_hex: pk_hex,
            totp_code: totp,
            timestamp_ms: ts_ms,
            hmac_hex: hex::encode(mac),
            device_signature_hex: hex::encode(sig),
            biometric_pubkey_hex,
            biometric_key_algorithm: None,
            biometric_key_bind_sig_hex,
            biometric_hardware_attestation: None,
        }
    }

    fn pair_test_device_with_p256_hardware_attestation(
        secret: &[u8; 32],
        device_seed: &[u8; 32],
        hw_root_sk: &[u8; 32],
        hw_bio_sk: &[u8; 32],
        device_id: &str,
        platform: &str,
        provenance: &str,
        ts_ms: u64,
    ) -> PairDeviceRequest {
        let device_pk = ed25519_public_key(device_seed);
        let pk_hex = hex::encode(device_pk);
        let totp = totp_6digit(secret, ts_ms, DEFAULT_TOTP_STEP_SECS);
        let transcript = build_pair_transcript(device_id, &pk_hex, &totp, ts_ms);
        let mac = hmac_sha256(secret, transcript.as_bytes());
        let sig = ed25519_sign(device_seed, transcript.as_bytes());

        let bio_p256_pk =
            p256_public_key_uncompressed(hw_bio_sk).expect("valid hardware P-256 biometric key");
        let bio_p256_hex = hex::encode(bio_p256_pk);
        let root_p256_pk =
            p256_public_key_uncompressed(hw_root_sk).expect("valid hardware P-256 root key");
        let root_p256_hex = hex::encode(root_p256_pk);

        let attest_tx = build_hardware_biometric_attestation_transcript(
            device_id,
            platform,
            &bio_p256_hex,
            true,
        );
        let attest_sig_raw =
            p256_sign_sha256_rfc6979(hw_root_sk, attest_tx.as_bytes()).expect("sign attestation");
        let attest_sig_der_hex = hex::encode(p256_encode_der_signature(&attest_sig_raw));

        let bind_tx = build_biometric_key_bind_transcript(device_id, &pk_hex, &bio_p256_hex, ts_ms);
        let bind_sig = hex::encode(ed25519_sign(device_seed, bind_tx.as_bytes()));

        PairDeviceRequest {
            device_id: device_id.to_string(),
            device_name: "Hardware Attested Device".to_string(),
            platform: platform.to_string(),
            device_public_key_hex: pk_hex,
            totp_code: totp,
            timestamp_ms: ts_ms,
            hmac_hex: hex::encode(mac),
            device_signature_hex: hex::encode(sig),
            biometric_pubkey_hex: Some(bio_p256_hex.clone()),
            biometric_key_algorithm: Some(BIOMETRIC_ALG_P256_ECDSA_SHA256.to_string()),
            biometric_key_bind_sig_hex: Some(bind_sig),
            biometric_hardware_attestation: Some(HardwareBiometricAttestationEnvelope {
                algorithm: BIOMETRIC_ALG_P256_ECDSA_SHA256.to_string(),
                biometric_pubkey_hex: bio_p256_hex,
                attestation_root_pubkey_hex: root_p256_hex,
                attestation_cert_signature_hex: attest_sig_der_hex,
                key_provenance: provenance.to_string(),
                hardware_backed: true,
            }),
        }
    }

    fn sign_p256_biometric_assertion_der_hex(
        hw_bio_sk: &[u8; 32],
        device_id: &str,
        approval_id: &str,
        nonce: &str,
        payload_sha256: &str,
        decision: &str,
        ts_ms: u64,
        modality: &str,
    ) -> String {
        let tx = build_biometric_assertion_transcript(
            device_id,
            approval_id,
            nonce,
            payload_sha256,
            decision,
            ts_ms,
            modality,
        );
        let raw = p256_sign_sha256_rfc6979(hw_bio_sk, tx.as_bytes()).expect("P-256 sign assertion");
        hex::encode(p256_encode_der_signature(&raw))
    }

    #[test]
    fn rfc_8032_test_vectors_and_peer_ip_boundary() {
        let sk1 = hex_decode_exact::<32>(
            "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60",
        )
        .expect("sk1");
        let pk1 = ed25519_public_key(&sk1);
        assert_eq!(
            hex::encode(pk1),
            "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a"
        );
        let sig1 = ed25519_sign(&sk1, b"");
        assert_eq!(
            hex::encode(sig1),
            "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b"
        );
        assert!(ed25519_verify(&pk1, b"", &sig1));

        let sk2 = hex_decode_exact::<32>(
            "4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb",
        )
        .expect("sk2");
        let pk2 = ed25519_public_key(&sk2);
        let sig2 = ed25519_sign(&sk2, &[0x72]);
        assert_eq!(
            hex::encode(sig2),
            "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00"
        );
        assert!(ed25519_verify(&pk2, &[0x72], &sig2));

        // Official RFC 6979 Appendix A.2.5 NIST P-256 + SHA-256 vector ("sample").
        let p256_x = hex_decode_exact::<32>(
            "C9AFA9D845BA75166B5C215767B1D6934E50C3DB36E89B127B8A622B120F6721",
        )
        .expect("p256_x");
        let p256_pub = p256_public_key_uncompressed(&p256_x).expect("p256_pub");
        assert_eq!(
            hex::encode(&p256_pub[1..33]),
            "60fed4ba255a9d31c961eb74c6356d68c049b8923b61fa6ce669622e60f29fb6"
        );
        assert_eq!(
            hex::encode(&p256_pub[33..65]),
            "7903fe1008b8bc99a41ae9e95628bc64f2f1b20c2d7e9f5177a3c294d4462299"
        );
        let p256_sig = p256_sign_sha256_rfc6979(&p256_x, b"sample").expect("p256_sig");
        assert_eq!(
            hex::encode(p256_sig),
            "efd48b2aacb6a8fd1140dd9cd45e81d69d2c877b56aaf991c34d0ea84eaf3716f7cb1c942d657c41d436c7a1b6e29f65f3e900dbb9aff4064dc4ab2f843acda8"
        );
        assert!(p256_verify_sha256(&p256_pub, b"sample", &p256_sig));
        assert!(p256_verify_sha256(
            &p256_pub,
            b"sample",
            &p256_encode_der_signature(&p256_sig)
        ));

        // Allowed mesh peers: loopback, RFC1918, Tailscale CGNAT, IPv6 ULA.
        for ok_ip in [
            "127.0.0.1",
            "::1",
            "10.0.4.12",
            "172.16.10.3",
            "192.168.1.42",
            "100.64.12.9",
            "fd12:3456:789a::1",
            "::ffff:192.168.1.42",
        ] {
            assert!(
                is_allowed_mesh_peer_ip(ok_ip.parse().expect("ip")),
                "expected allowed mesh peer: {ok_ip}"
            );
        }

        // Rejected peers: IMDS (AWS/GCP/Azure/Alibaba/IPv6), link-local, and public IPs.
        for bad_ip in [
            "169.254.169.254",
            "169.254.0.10",
            "100.100.100.200",
            "fd00:ec2::254",
            "fe80::1",
            "::ffff:169.254.169.254",
            "8.8.8.8",
            "1.1.1.1",
            "172.32.0.1",
            "2001:4860:4860::8888",
        ] {
            assert!(
                !is_allowed_mesh_peer_ip(bad_ip.parse().expect("ip")),
                "expected blocked non-mesh peer: {bad_ip}"
            );
        }
    }

    #[tokio::test]
    async fn pairing_totp_replay_defense_surface_isolation_and_cloud_offload_503() {
        let dir = tempfile::tempdir().expect("tempdir");
        let desktop_seed = [0x21u8; 32];
        let secret = [0x77u8; 32];
        let hub = Arc::new(DeviceMeshHub::with_keys(
            dir.path(),
            "https://api.openai.com/v1",
            "gpt-cloud",
            desktop_seed,
            secret,
        ));
        let app = routes(hub.clone())
            .route(
                "/api/workspace",
                get(|| async { Json(json!({"ok": true})) }),
            )
            .layer(middleware::from_fn(enforce_lan_surface_isolation));

        let now_ms = now_unix_ms();
        let dev_seed = [0x33u8; 32];
        let pair_req = pair_test_device(&secret, &dev_seed, "seeker-01", now_ms);

        // 1. IMDS & public peer IPs are rejected 403 before pairing runs.
        let (imds_status, imds_body) = send_json(
            app.clone(),
            "POST",
            "/api/mesh/pair",
            Some("169.254.169.254:51234".parse().expect("addr")),
            Some(serde_json::to_value(&pair_req).expect("val")),
        )
        .await;
        assert_eq!(imds_status, StatusCode::FORBIDDEN);
        assert_eq!(imds_body["error"], "disallowed_mesh_peer_ip");

        let (pub_status, _) = send_json(
            app.clone(),
            "POST",
            "/api/mesh/pair",
            Some("8.8.8.8:44321".parse().expect("addr")),
            Some(serde_json::to_value(&pair_req).expect("val")),
        )
        .await;
        assert_eq!(pub_status, StatusCode::FORBIDDEN);

        // 2. Allowed LAN peer is blocked from non-/api/mesh/* routes (surface isolation).
        let lan_peer: SocketAddr = "192.168.1.42:55100".parse().expect("lan");
        let (iso_status, iso_body) =
            send_json(app.clone(), "GET", "/api/workspace", Some(lan_peer), None).await;
        assert_eq!(iso_status, StatusCode::FORBIDDEN);
        assert_eq!(iso_body["error"], "lan_surface_isolated");

        // 3. Valid LAN pairing succeeds, and replaying the same TOTP step fails closed 409.
        let (pair_status, pair_body) = send_json(
            app.clone(),
            "POST",
            "/api/mesh/pair",
            Some(lan_peer),
            Some(serde_json::to_value(&pair_req).expect("val")),
        )
        .await;
        assert_eq!(pair_status, StatusCode::OK, "{pair_body}");
        assert_eq!(pair_body["status"], "paired");

        let (replay_status, replay_body) = send_json(
            app.clone(),
            "POST",
            "/api/mesh/pair",
            Some(lan_peer),
            Some(serde_json::to_value(&pair_req).expect("val")),
        )
        .await;
        assert_eq!(replay_status, StatusCode::CONFLICT, "{replay_body}");
        assert_eq!(replay_body["error"], "totp_replay_rejected");

        // 4. Offload fails closed 503 when desktop upstream is cloud (`cloud_bytes_sent == 0`).
        let prompt = "Synthesize daily hydration micro-app";
        let prompt_sha = compute_offload_prompt_sha256(None, prompt);
        let offload_ts = now_unix_ms();
        let offload_sig = ed25519_sign(
            &dev_seed,
            build_offload_transcript("seeker-01", "req_cloud_0001", offload_ts, &prompt_sha)
                .as_bytes(),
        );
        let offload_req = MeshOffloadRequest {
            device_id: "seeker-01".to_string(),
            request_id: "req_cloud_0001".to_string(),
            timestamp_ms: offload_ts,
            model: None,
            system_prompt: None,
            prompt: prompt.to_string(),
            max_tokens: Some(256),
            temperature: Some(0.1),
            signature_hex: hex::encode(offload_sig),
        };
        let (off_status, off_body) = send_json(
            app.clone(),
            "POST",
            "/api/mesh/offload",
            Some(lan_peer),
            Some(serde_json::to_value(&offload_req).expect("val")),
        )
        .await;
        assert_eq!(off_status, StatusCode::SERVICE_UNAVAILABLE, "{off_body}");
        assert_eq!(off_body["error"], "cloud_upstream_blocked");
        assert_eq!(off_body["cloud_bytes_sent"], 0);

        // 5. Switching desktop upstream to SovereignLoopback allows signed local offload.
        hub.set_upstream_endpoint("http://127.0.0.1:8787/v1");
        hub.set_local_offload_handler(|req| {
            Ok(OffloadInferenceOutput {
                content: format!("local-result:{}", req.prompt.len()),
                model: "lfm3-1.7b-gsq-1gb".to_string(),
                prompt_tokens: 18,
                completion_tokens: 12,
            })
        });
        let local_sig = ed25519_sign(
            &dev_seed,
            build_offload_transcript("seeker-01", "req_local_0002", offload_ts, &prompt_sha)
                .as_bytes(),
        );
        let mut local_req = offload_req;
        local_req.request_id = "req_local_0002".to_string();
        local_req.signature_hex = hex::encode(local_sig);
        let (ok_status, ok_body) = send_json(
            app,
            "POST",
            "/api/mesh/offload",
            Some(lan_peer),
            Some(serde_json::to_value(&local_req).expect("val")),
        )
        .await;
        assert_eq!(ok_status, StatusCode::OK, "{ok_body}");
        assert_eq!(ok_body["privacy_tier"], "sovereign_loopback");
        assert_eq!(ok_body["cloud_bytes_sent"], 0);
        assert_eq!(hub.telemetry().cloud_bytes_sent, 0);
        assert_eq!(hub.telemetry().cloud_egress_blocks, 1);
        assert_eq!(hub.telemetry().totp_replay_blocks, 1);
    }

    #[tokio::test]
    async fn swmv_vault_sync_and_toctou_checked_remote_approval() {
        let dir = tempfile::tempdir().expect("tempdir");
        let secret = [0x99u8; 32];
        let hub = Arc::new(DeviceMeshHub::with_keys(
            dir.path(),
            "http://127.0.0.1:8787/v1",
            "lfm3-1.7b-gsq-1gb",
            [0x44u8; 32],
            secret,
        ));
        let app = standalone_router(hub.clone());
        let dev_seed = [0x55u8; 32];
        let bio_seed = [0x66u8; 32];
        let hw_root_sk = [0x71u8; 32];
        let hw_root_pk = p256_public_key_uncompressed(&hw_root_sk).expect("hw_root_pk");
        let hw_bio_sk = [0x72u8; 32];
        let hw_bio_pk = p256_public_key_uncompressed(&hw_bio_sk).expect("hw_bio_pk");
        let bio_pk_hex = hex::encode(hw_bio_pk);
        let dev_pk_hex = hex::encode(ed25519_public_key(&dev_seed));
        let now_ms = now_unix_ms();

        // Pairing that reuses the device transport key as biometric_pubkey_hex must fail closed (403).
        let bad_reuse_pair = pair_test_device_with_biometric(
            &secret,
            &dev_seed,
            Some(&dev_seed),
            "iphone-16",
            now_ms,
        );
        let (reuse_pair_st, reuse_pair_body) = send_json(
            app.clone(),
            "POST",
            "/api/mesh/pair",
            None,
            Some(serde_json::to_value(&bad_reuse_pair).expect("val")),
        )
        .await;
        assert_eq!(reuse_pair_st, StatusCode::FORBIDDEN, "{reuse_pair_body}");
        assert_eq!(reuse_pair_body["error"], "biometric_attestation_unverified");

        // Pairing with a P-256 hardware attestation envelope BEFORE its root is registered must fail closed (403).
        let pair_req = pair_test_device_with_p256_hardware_attestation(
            &secret,
            &dev_seed,
            &hw_root_sk,
            &hw_bio_sk,
            "iphone-16",
            "ios",
            "secure_enclave",
            now_ms,
        );
        let (untrusted_root_st, untrusted_root_body) = send_json(
            app.clone(),
            "POST",
            "/api/mesh/pair",
            None,
            Some(serde_json::to_value(&pair_req).expect("val")),
        )
        .await;
        assert_eq!(
            untrusted_root_st,
            StatusCode::FORBIDDEN,
            "{untrusted_root_body}"
        );
        assert_eq!(
            untrusted_root_body["error"],
            "biometric_hardware_attestation_required"
        );

        // Enroll trusted platform P-256 hardware attestation root (`P0 #1`, `AGENTS.md` Rule 2 documented security hardening)
        // and pair `"iphone-16"` with verified hardware attestation (`biometric_hardware_attested == true`).
        hub.register_trusted_attestation_root_p256("apple_se_root_v1", &hw_root_pk)
            .expect("enroll trusted P-256 hardware attestation root");
        let (p_status, p_resp_body) = send_json(
            app.clone(),
            "POST",
            "/api/mesh/pair",
            None,
            Some(serde_json::to_value(&pair_req).expect("val")),
        )
        .await;
        assert_eq!(p_status, StatusCode::OK, "{p_resp_body}");
        assert_eq!(p_resp_body["biometric_hardware_attested"], true);

        // 1. SWMV\x01 encrypted vault delta sync rejects non-SWMV magic and persists 0o600 blob.
        let mut bad_blob = vec![0xaa; 48];
        bad_blob[..5].copy_from_slice(b"BAD!\x01");
        let bad_sha = sha256_hex(&bad_blob);
        let bad_sig = ed25519_sign(
            &dev_seed,
            build_vault_sync_transcript("iphone-16", "med_tracker", "bundle", 1, &bad_sha, now_ms)
                .as_bytes(),
        );
        let (bad_st, bad_body) = send_json(
            app.clone(),
            "POST",
            "/api/mesh/vault/sync",
            None,
            Some(json!({
                "device_id": "iphone-16",
                "app_id": "med_tracker",
                "artifact_kind": "bundle",
                "version": 1,
                "blob_hex": hex::encode(&bad_blob),
                "blob_sha256": bad_sha,
                "timestamp_ms": now_ms,
                "signature_hex": hex::encode(bad_sig),
            })),
        )
        .await;
        assert_eq!(bad_st, StatusCode::BAD_REQUEST);
        assert_eq!(bad_body["error"], "invalid_swmv_magic");

        let mut swmv_blob = Vec::from(SWMV_V1_HEADER.as_slice());
        swmv_blob.extend_from_slice(&[0x5cu8; 40]);
        let swmv_sha = sha256_hex(&swmv_blob);
        let swmv_sig = ed25519_sign(
            &dev_seed,
            build_vault_sync_transcript("iphone-16", "med_tracker", "bundle", 1, &swmv_sha, now_ms)
                .as_bytes(),
        );
        let (sync_st, sync_body) = send_json(
            app.clone(),
            "POST",
            "/api/mesh/vault/sync",
            None,
            Some(json!({
                "device_id": "iphone-16",
                "app_id": "med_tracker",
                "artifact_kind": "bundle",
                "version": 1,
                "blob_hex": hex::encode(&swmv_blob),
                "blob_sha256": swmv_sha,
                "timestamp_ms": now_ms,
                "signature_hex": hex::encode(swmv_sig),
            })),
        )
        .await;
        assert_eq!(sync_st, StatusCode::OK, "{sync_body}");
        assert_eq!(
            hub.read_synced_vault_blob("iphone-16", "med_tracker", "bundle")
                .expect("read back"),
            swmv_blob
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let fpath = dir
                .path()
                .join(".selfware/mesh_vault/iphone-16/med_tracker__bundle.swmv");
            let mode = fs::metadata(fpath).expect("meta").permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        // 2. TOCTOU-checked remote approval + GET /api/mesh/approvals + EnableYolo rejection.
        let (card1, _rx1) = hub
            .stage_approval_with_waiter(ApprovalCardDraft {
                approval_id: "appr_toctou_1".to_string(),
                tool_name: "file_edit".to_string(),
                risk_label: "[writes workspace]".to_string(),
                summary: "src/main.rs +2 -1".to_string(),
                diff_or_preview: "+safe_call();".to_string(),
                canonical_payload: b"original-file-hash-and-args".to_vec(),
                ttl_ms: 60_000,
            })
            .expect("stage card1");

        let poll_sig = ed25519_sign(
            &dev_seed,
            build_poll_approvals_transcript("iphone-16", now_ms).as_bytes(),
        );
        let poll_req = axum::http::Request::builder()
            .method("GET")
            .uri("/api/mesh/approvals")
            .header(HEADER_MESH_DEVICE, "iphone-16")
            .header(HEADER_MESH_TIMESTAMP, now_ms.to_string())
            .header(HEADER_MESH_SIGNATURE, hex::encode(poll_sig))
            .body(Body::empty())
            .expect("poll req");
        let poll_resp = app.clone().oneshot(poll_req).await.expect("poll oneshot");
        assert_eq!(poll_resp.status(), StatusCode::OK);
        let poll_bytes = axum::body::to_bytes(poll_resp.into_body(), MAX_MESH_BODY_BYTES)
            .await
            .expect("poll bytes");
        let poll_json: Value = serde_json::from_slice(&poll_bytes).expect("poll json");
        assert_eq!(poll_json["count"], 1);
        assert_eq!(poll_json["approvals"][0]["approval_id"], "appr_toctou_1");
        assert_eq!(
            poll_json["approvals"][0]["biometric_challenge_nonce"],
            card1.biometric_challenge_nonce
        );

        // 2a. Staging WITHOUT a live revalidator fails closed (409 approval_toctou_revalidator_missing).
        let card1_transport_sig = ed25519_sign(
            &dev_seed,
            build_approval_decision_transcript(
                "appr_toctou_1",
                &card1.payload_sha256,
                "once",
                now_ms,
                "face_id",
            )
            .as_bytes(),
        );
        let card1_bio_sig_hex = sign_p256_biometric_assertion_der_hex(
            &hw_bio_sk,
            "iphone-16",
            "appr_toctou_1",
            &card1.biometric_challenge_nonce,
            &card1.payload_sha256,
            "once",
            now_ms,
            "face_id",
        );
        let (miss_st, miss_body) = send_json(
            app.clone(),
            "POST",
            "/api/mesh/approvals/appr_toctou_1/decide",
            None,
            Some(json!({
                "device_id": "iphone-16",
                "payload_sha256": card1.payload_sha256,
                "decision": "once",
                "timestamp_ms": now_ms,
                "biometric_modality": "face_id",
                "signature_hex": hex::encode(card1_transport_sig),
                "biometric_pubkey_hex": bio_pk_hex,
                "biometric_challenge_nonce": card1.biometric_challenge_nonce,
                "biometric_assertion_sig_hex": card1_bio_sig_hex,
            })),
        )
        .await;
        assert_eq!(miss_st, StatusCode::CONFLICT, "{miss_body}");
        assert_eq!(miss_body["error"], "approval_toctou_revalidator_missing");
        assert_eq!(miss_body["toctou_verified"], false);

        // 2b. Explicit mutation recorded via mark_target_payload_mutated also fails closed (409).
        hub.mark_target_payload_mutated("appr_toctou_1", b"mutated-file-after-stage");
        let (toc_st, toc_body) = send_json(
            app.clone(),
            "POST",
            "/api/mesh/approvals/appr_toctou_1/decide",
            None,
            Some(json!({
                "device_id": "iphone-16",
                "payload_sha256": card1.payload_sha256,
                "decision": "once",
                "timestamp_ms": now_ms,
                "biometric_modality": "face_id",
                "signature_hex": hex::encode(card1_transport_sig),
                "biometric_pubkey_hex": bio_pk_hex,
                "biometric_challenge_nonce": card1.biometric_challenge_nonce,
                "biometric_assertion_sig_hex": card1_bio_sig_hex,
            })),
        )
        .await;
        assert_eq!(toc_st, StatusCode::CONFLICT, "{toc_body}");
        assert_eq!(toc_body["error"], "approval_workspace_toctou_mismatch");
        assert_eq!(toc_body["toctou_verified"], false);

        // 3. Stage card2 WITH a real live workspace file TOCTOU revalidator.
        let target_file = dir.path().join("target_clean.rs");
        fs::write(&target_file, b"fn main() { old_call(); }\n").expect("write target_file");
        let canonical_args = b"{\"tool\":\"file_edit\",\"replace\":\"safe_call\"}".to_vec();
        let initial_payload =
            read_regular_workspace_payload(&target_file, &canonical_args).expect("initial payload");
        let (card2, rx2) = hub
            .stage_approval_with_waiter(ApprovalCardDraft {
                approval_id: "appr_clean_2".to_string(),
                tool_name: "file_edit".to_string(),
                risk_label: "[writes workspace]".to_string(),
                summary: "target_clean.rs +1 -1".to_string(),
                diff_or_preview: "+safe_call();".to_string(),
                canonical_payload: initial_payload,
                ttl_ms: 60_000,
            })
            .expect("stage card2");
        hub.register_workspace_file_revalidator("appr_clean_2", &target_file, canonical_args);

        // 3a. Remote EnableYolo escalation is permanently forbidden (403).
        let (yolo_st, yolo_body) = send_json(
            app.clone(),
            "POST",
            "/api/mesh/approvals/appr_clean_2/decide",
            None,
            Some(json!({
                "device_id": "iphone-16",
                "payload_sha256": card2.payload_sha256,
                "decision": "enable_yolo",
                "timestamp_ms": now_ms,
                "biometric_modality": "face_id",
                "signature_hex": "00".repeat(64),
            })),
        )
        .await;
        assert_eq!(yolo_st, StatusCode::FORBIDDEN);
        assert_eq!(yolo_body["error"], "remote_yolo_forbidden");

        let clean_sig = ed25519_sign(
            &dev_seed,
            build_approval_decision_transcript(
                "appr_clean_2",
                &card2.payload_sha256,
                "once",
                now_ms,
                "face_id",
            )
            .as_bytes(),
        );

        // 3b. Bare `"biometric_modality": "face_id"` without cryptographic assertion is rejected 403.
        let (bare_st, bare_body) = send_json(
            app.clone(),
            "POST",
            "/api/mesh/approvals/appr_clean_2/decide",
            None,
            Some(json!({
                "device_id": "iphone-16",
                "payload_sha256": card2.payload_sha256,
                "decision": "once",
                "timestamp_ms": now_ms,
                "biometric_modality": "face_id",
                "signature_hex": hex::encode(clean_sig),
            })),
        )
        .await;
        assert_eq!(bare_st, StatusCode::FORBIDDEN, "{bare_body}");
        assert_eq!(bare_body["error"], "biometric_attestation_unverified");

        // 3c. Reusing the transport Ed25519 key for biometric assertion is rejected 403.
        let transport_reuse_bio_sig = ed25519_sign(
            &dev_seed,
            build_biometric_assertion_transcript(
                "iphone-16",
                "appr_clean_2",
                &card2.biometric_challenge_nonce,
                &card2.payload_sha256,
                "once",
                now_ms,
                "face_id",
            )
            .as_bytes(),
        );
        let (reuse_st, reuse_body) = send_json(
            app.clone(),
            "POST",
            "/api/mesh/approvals/appr_clean_2/decide",
            None,
            Some(json!({
                "device_id": "iphone-16",
                "payload_sha256": card2.payload_sha256,
                "decision": "once",
                "timestamp_ms": now_ms,
                "biometric_modality": "face_id",
                "signature_hex": hex::encode(clean_sig),
                "biometric_pubkey_hex": dev_pk_hex,
                "biometric_challenge_nonce": card2.biometric_challenge_nonce,
                "biometric_assertion_sig_hex": hex::encode(transport_reuse_bio_sig),
            })),
        )
        .await;
        assert_eq!(reuse_st, StatusCode::FORBIDDEN, "{reuse_body}");
        assert_eq!(reuse_body["error"], "biometric_attestation_unverified");

        // 3d. Forged / wrong biometric_challenge_nonce is rejected 403.
        let wrong_nonce_bio_sig = ed25519_sign(
            &bio_seed,
            build_biometric_assertion_transcript(
                "iphone-16",
                "appr_clean_2",
                "00000000000000000000000000000000",
                &card2.payload_sha256,
                "once",
                now_ms,
                "face_id",
            )
            .as_bytes(),
        );
        let (nonce_st, nonce_body) = send_json(
            app.clone(),
            "POST",
            "/api/mesh/approvals/appr_clean_2/decide",
            None,
            Some(json!({
                "device_id": "iphone-16",
                "payload_sha256": card2.payload_sha256,
                "decision": "once",
                "timestamp_ms": now_ms,
                "biometric_modality": "face_id",
                "signature_hex": hex::encode(clean_sig),
                "biometric_pubkey_hex": bio_pk_hex,
                "biometric_challenge_nonce": "00000000000000000000000000000000",
                "biometric_assertion_sig_hex": hex::encode(wrong_nonce_bio_sig),
            })),
        )
        .await;
        assert_eq!(nonce_st, StatusCode::FORBIDDEN, "{nonce_body}");
        assert_eq!(nonce_body["error"], "biometric_attestation_unverified");

        // 3e. Valid NIST P-256 hardware-biometric assertion over server-issued challenge + unchanged live workspace file succeeds (200 OK).
        let valid_bio_sig_hex = sign_p256_biometric_assertion_der_hex(
            &hw_bio_sk,
            "iphone-16",
            "appr_clean_2",
            &card2.biometric_challenge_nonce,
            &card2.payload_sha256,
            "once",
            now_ms,
            "face_id",
        );
        let (dec_st, dec_body) = send_json(
            app.clone(),
            "POST",
            "/api/mesh/approvals/appr_clean_2/decide",
            None,
            Some(json!({
                "device_id": "iphone-16",
                "payload_sha256": card2.payload_sha256,
                "decision": "once",
                "timestamp_ms": now_ms,
                "biometric_modality": "face_id",
                "signature_hex": hex::encode(clean_sig),
                "biometric_pubkey_hex": bio_pk_hex,
                "biometric_challenge_nonce": card2.biometric_challenge_nonce,
                "biometric_assertion_sig_hex": valid_bio_sig_hex,
            })),
        )
        .await;
        assert_eq!(dec_st, StatusCode::OK, "{dec_body}");
        assert_eq!(dec_body["permission_answer"], "once");
        assert_eq!(dec_body["toctou_verified"], true);
        assert_eq!(dec_body["biometric_key_signature_valid"], true);
        assert_eq!(dec_body["hardware_attestation_verified"], true);
        assert_eq!(dec_body["biometric_verified"], true);
        assert_eq!(rx2.await.expect("waiter"), PermissionAnswer::Once);

        // 3f. Generic static closure revalidator WITHOUT `register_workspace_file_revalidator`
        //     keeps `toctou_verified == false`, while hardware-attested device still verifies biometrics.
        let (card_closure, rx_closure) = hub
            .stage_approval_with_waiter(ApprovalCardDraft {
                approval_id: "appr_closure_4".to_string(),
                tool_name: "shell_exec".to_string(),
                risk_label: "[runs command]".to_string(),
                summary: "cargo test".to_string(),
                diff_or_preview: "cargo test".to_string(),
                canonical_payload: b"static-command-bytes".to_vec(),
                ttl_ms: 60_000,
            })
            .expect("stage card_closure");
        let static_sha = card_closure.payload_sha256.clone();
        hub.register_toctou_revalidator("appr_closure_4", move || static_sha.clone());
        let closure_transport_sig = ed25519_sign(
            &dev_seed,
            build_approval_decision_transcript(
                "appr_closure_4",
                &card_closure.payload_sha256,
                "once",
                now_ms,
                "face_id",
            )
            .as_bytes(),
        );
        let closure_bio_sig_hex = sign_p256_biometric_assertion_der_hex(
            &hw_bio_sk,
            "iphone-16",
            "appr_closure_4",
            &card_closure.biometric_challenge_nonce,
            &card_closure.payload_sha256,
            "once",
            now_ms,
            "face_id",
        );
        let (cl_st, cl_body) = send_json(
            app.clone(),
            "POST",
            "/api/mesh/approvals/appr_closure_4/decide",
            None,
            Some(json!({
                "device_id": "iphone-16",
                "payload_sha256": card_closure.payload_sha256,
                "decision": "once",
                "timestamp_ms": now_ms,
                "biometric_modality": "face_id",
                "signature_hex": hex::encode(closure_transport_sig),
                "biometric_pubkey_hex": bio_pk_hex,
                "biometric_challenge_nonce": card_closure.biometric_challenge_nonce,
                "biometric_assertion_sig_hex": closure_bio_sig_hex,
            })),
        )
        .await;
        assert_eq!(cl_st, StatusCode::OK, "{cl_body}");
        assert_eq!(cl_body["toctou_verified"], false);
        assert_eq!(cl_body["biometric_key_signature_valid"], true);
        assert_eq!(cl_body["hardware_attestation_verified"], true);
        assert_eq!(cl_body["biometric_verified"], true);
        assert_eq!(rx_closure.await.expect("waiter"), PermissionAnswer::Once);

        // 3g. CRITICAL DESKTOP GATE (`P0 #1`, `AGENTS.md` Rule 2 documented security hardening):
        //     `mark_paired_device_biometric_hardware_attested` continues returning `false` without
        //     a cryptographic attestation proof, AND an unattested paired device (`biometric_hardware_attested == false`)
        //     attempting `POST /api/mesh/approvals/:id/decide` is REJECTED with `403 biometric_hardware_attestation_required`
        //     and NEVER releases the `approval_waiters` channel!
        let unattested_dev_seed = [0x57u8; 32];
        let next_step_ms = now_ms + 30_000;
        let unattested_pair = pair_test_device_with_biometric(
            &secret,
            &unattested_dev_seed,
            Some(&bio_seed),
            "unattested-phone",
            next_step_ms,
        );
        let (up_st, up_body) = send_json(
            app.clone(),
            "POST",
            "/api/mesh/pair",
            None,
            Some(serde_json::to_value(&unattested_pair).expect("val")),
        )
        .await;
        assert_eq!(up_st, StatusCode::OK, "{up_body}");
        assert_eq!(up_body["biometric_hardware_attested"], false);
        assert!(!hub.mark_paired_device_biometric_hardware_attested(
            "unattested-phone",
            &ed25519_public_key(&bio_seed)
        ));

        let (card_unattested, mut rx_unattested) = hub
            .stage_approval_with_waiter(ApprovalCardDraft {
                approval_id: "appr_unattested_5".to_string(),
                tool_name: "shell_exec".to_string(),
                risk_label: "[runs command]".to_string(),
                summary: "rm -rf build".to_string(),
                diff_or_preview: "rm -rf build".to_string(),
                canonical_payload: b"unattested-command-bytes".to_vec(),
                ttl_ms: 60_000,
            })
            .expect("stage card_unattested");
        let unattested_sha = card_unattested.payload_sha256.clone();
        hub.register_toctou_revalidator("appr_unattested_5", move || unattested_sha.clone());
        let unattested_transport_sig = ed25519_sign(
            &unattested_dev_seed,
            build_approval_decision_transcript(
                "appr_unattested_5",
                &card_unattested.payload_sha256,
                "once",
                now_ms,
                "face_id",
            )
            .as_bytes(),
        );
        let unattested_ed_bio_sig = ed25519_sign(
            &bio_seed,
            build_biometric_assertion_transcript(
                "unattested-phone",
                "appr_unattested_5",
                &card_unattested.biometric_challenge_nonce,
                &card_unattested.payload_sha256,
                "once",
                now_ms,
                "face_id",
            )
            .as_bytes(),
        );
        let (unatt_st, unatt_body) = send_json(
            app.clone(),
            "POST",
            "/api/mesh/approvals/appr_unattested_5/decide",
            None,
            Some(json!({
                "device_id": "unattested-phone",
                "payload_sha256": card_unattested.payload_sha256,
                "decision": "once",
                "timestamp_ms": now_ms,
                "biometric_modality": "face_id",
                "signature_hex": hex::encode(unattested_transport_sig),
                "biometric_pubkey_hex": hex::encode(ed25519_public_key(&bio_seed)),
                "biometric_challenge_nonce": card_unattested.biometric_challenge_nonce,
                "biometric_assertion_sig_hex": hex::encode(unattested_ed_bio_sig),
            })),
        )
        .await;
        assert_eq!(unatt_st, StatusCode::FORBIDDEN, "{unatt_body}");
        assert_eq!(
            unatt_body["error"],
            "biometric_hardware_attestation_required"
        );
        assert!(
            matches!(
                rx_unattested.try_recv(),
                Err(tokio::sync::oneshot::error::TryRecvError::Empty)
            ),
            "unattested paired device MUST NEVER release approval_waiters!"
        );

        // 4. Live workspace file mutated on disk AFTER staging fails closed at decision time (409).
        let mutated_file = dir.path().join("target_mutated.rs");
        fs::write(&mutated_file, b"fn main() { v1(); }\n").expect("write v1");
        let args_v3 = b"{\"tool\":\"file_edit\"}".to_vec();
        let v1_payload =
            read_regular_workspace_payload(&mutated_file, &args_v3).expect("v1 payload");
        let (card3, _rx3) = hub
            .stage_approval_with_waiter(ApprovalCardDraft {
                approval_id: "appr_disk_drift_3".to_string(),
                tool_name: "file_edit".to_string(),
                risk_label: "[writes workspace]".to_string(),
                summary: "target_mutated.rs".to_string(),
                diff_or_preview: "+v2();".to_string(),
                canonical_payload: v1_payload,
                ttl_ms: 60_000,
            })
            .expect("stage card3");
        hub.register_workspace_file_revalidator("appr_disk_drift_3", &mutated_file, args_v3);

        // Mutate the file directly on disk without calling mark_target_payload_mutated.
        fs::write(&mutated_file, b"fn main() { concurrent_tamper(); }\n").expect("tamper disk");

        let drift_transport_sig = ed25519_sign(
            &dev_seed,
            build_approval_decision_transcript(
                "appr_disk_drift_3",
                &card3.payload_sha256,
                "once",
                now_ms,
                "face_id",
            )
            .as_bytes(),
        );
        let drift_bio_sig_hex = sign_p256_biometric_assertion_der_hex(
            &hw_bio_sk,
            "iphone-16",
            "appr_disk_drift_3",
            &card3.biometric_challenge_nonce,
            &card3.payload_sha256,
            "once",
            now_ms,
            "face_id",
        );
        let (drift_st, drift_body) = send_json(
            app,
            "POST",
            "/api/mesh/approvals/appr_disk_drift_3/decide",
            None,
            Some(json!({
                "device_id": "iphone-16",
                "payload_sha256": card3.payload_sha256,
                "decision": "once",
                "timestamp_ms": now_ms,
                "biometric_modality": "face_id",
                "signature_hex": hex::encode(drift_transport_sig),
                "biometric_pubkey_hex": bio_pk_hex,
                "biometric_challenge_nonce": card3.biometric_challenge_nonce,
                "biometric_assertion_sig_hex": drift_bio_sig_hex,
            })),
        )
        .await;
        assert_eq!(drift_st, StatusCode::CONFLICT, "{drift_body}");
        assert_eq!(drift_body["error"], "approval_workspace_toctou_mismatch");
        assert_eq!(drift_body["toctou_verified"], false);
    }

    #[tokio::test]
    async fn concurrent_vault_sync_serializes_monotonically_and_persistence_errors_do_not_bump_versions(
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        let secret = [0x42u8; 32];
        let hub = Arc::new(DeviceMeshHub::with_keys(
            dir.path(),
            "http://127.0.0.1:8787/v1",
            "lfm3-1.7b-gsq-1gb",
            [0x11u8; 32],
            secret,
        ));
        let app = standalone_router(hub.clone());
        let dev_seed = [0x22u8; 32];
        let now_ms = now_unix_ms();

        let pair_req = pair_test_device(&secret, &dev_seed, "seeker-sync", now_ms);
        let (p_st, p_body) = send_json(
            app.clone(),
            "POST",
            "/api/mesh/pair",
            None,
            Some(serde_json::to_value(&pair_req).expect("pair json")),
        )
        .await;
        assert_eq!(p_st, StatusCode::OK, "{p_body}");
        assert_eq!(hub.state_version(), 1);

        // 1. Fire 8 concurrent vault sync requests for the same slot (versions 1..=8 out of order).
        //    Serialized read-modify-write must never let a lower version overwrite a higher version,
        //    and final committed version + on-disk blob must match the maximum accepted version.
        let mut handles = Vec::new();
        let mut blob_by_ver = BTreeMap::new();
        for ver in [4u64, 1, 7, 3, 8, 2, 6, 5] {
            let mut blob = Vec::from(SWMV_V1_HEADER.as_slice());
            blob.extend_from_slice(&[ver as u8; 40]);
            let sha = sha256_hex(&blob);
            blob_by_ver.insert(ver, blob.clone());
            let sig = ed25519_sign(
                &dev_seed,
                build_vault_sync_transcript(
                    "seeker-sync",
                    "journal_app",
                    "data",
                    ver,
                    &sha,
                    now_ms,
                )
                .as_bytes(),
            );
            let app_clone = app.clone();
            handles.push(tokio::spawn(async move {
                send_json(
                    app_clone,
                    "POST",
                    "/api/mesh/vault/sync",
                    None,
                    Some(json!({
                        "device_id": "seeker-sync",
                        "app_id": "journal_app",
                        "artifact_kind": "data",
                        "version": ver,
                        "blob_hex": hex::encode(blob),
                        "blob_sha256": sha,
                        "timestamp_ms": now_ms,
                        "signature_hex": hex::encode(sig),
                    })),
                )
                .await
            }));
        }

        let mut ok_count = 0usize;
        for handle in handles {
            let (st, body) = handle.await.expect("join sync task");
            assert!(
                st == StatusCode::OK || st == StatusCode::CONFLICT,
                "unexpected status {st}: {body}"
            );
            if st == StatusCode::OK {
                ok_count += 1;
            } else {
                assert_eq!(body["error"], "vault_version_regression");
            }
        }
        assert!(ok_count >= 1, "at least version 8 must commit");
        assert_eq!(
            hub.vault_version("seeker-sync", "journal_app", "data"),
            Some(8)
        );
        assert_eq!(
            hub.read_synced_vault_blob("seeker-sync", "journal_app", "data")
                .expect("read winning blob"),
            blob_by_ver[&8]
        );

        // Reloading a second DeviceMeshHub from the same project_root recovers persisted versions & pairing.
        let reloaded_hub = DeviceMeshHub::with_keys(
            dir.path(),
            "http://127.0.0.1:8787/v1",
            "lfm3-1.7b-gsq-1gb",
            [0x11u8; 32],
            secret,
        );
        assert_eq!(reloaded_hub.state_version(), hub.state_version());
        assert_eq!(
            reloaded_hub.vault_version("seeker-sync", "journal_app", "data"),
            Some(8)
        );
        assert_eq!(reloaded_hub.list_paired_devices().len(), 1);

        // 2. Simulate an I/O persistence failure (read-only device vault dir, when non-root)
        //    OR corrupt mesh_state.json: HTTP 500 `mesh_persistence_failed` is returned AND
        //    in-memory `vault_version` / `state_version` / `try_revoke_device` do NOT commit!
        let pre_fail_state_ver = hub.state_version();
        let state_file = dir.path().join(".selfware/mesh_vault/mesh_state.json");
        let saved_state_bytes = fs::read(&state_file).expect("read mesh_state.json");
        fs::write(&state_file, b"{corrupt-mesh-state-json").expect("corrupt mesh_state.json");

        let mut v9_blob = Vec::from(SWMV_V1_HEADER.as_slice());
        v9_blob.extend_from_slice(&[9u8; 40]);
        let v9_sha = sha256_hex(&v9_blob);
        let v9_sig = ed25519_sign(
            &dev_seed,
            build_vault_sync_transcript("seeker-sync", "journal_app", "data", 9, &v9_sha, now_ms)
                .as_bytes(),
        );
        let (fail_st, fail_body) = send_json(
            app.clone(),
            "POST",
            "/api/mesh/vault/sync",
            None,
            Some(json!({
                "device_id": "seeker-sync",
                "app_id": "journal_app",
                "artifact_kind": "data",
                "version": 9,
                "blob_hex": hex::encode(&v9_blob),
                "blob_sha256": v9_sha,
                "timestamp_ms": now_ms,
                "signature_hex": hex::encode(v9_sig),
            })),
        )
        .await;
        assert_eq!(fail_st, StatusCode::INTERNAL_SERVER_ERROR, "{fail_body}");
        assert_eq!(fail_body["error"], "mesh_persistence_failed");
        assert_eq!(hub.state_version(), pre_fail_state_ver);
        assert_eq!(
            hub.vault_version("seeker-sync", "journal_app", "data"),
            Some(8)
        );
        assert_eq!(
            hub.read_synced_vault_blob("seeker-sync", "journal_app", "data")
                .expect("v8 blob preserved"),
            blob_by_ver[&8]
        );

        let revoke_err = hub
            .try_revoke_device("seeker-sync")
            .expect_err("revoke must fail closed while mesh_state.json is corrupt");
        assert_eq!(revoke_err.status_code(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(hub.list_paired_devices().len(), 1);
        assert_eq!(hub.state_version(), pre_fail_state_ver);

        // Restore valid `mesh_state.json` and confirm version 9 commits cleanly afterwards.
        fs::write(&state_file, &saved_state_bytes).expect("restore mesh_state.json");
        let (ok9_st, ok9_body) = send_json(
            app,
            "POST",
            "/api/mesh/vault/sync",
            None,
            Some(json!({
                "device_id": "seeker-sync",
                "app_id": "journal_app",
                "artifact_kind": "data",
                "version": 9,
                "blob_hex": hex::encode(&v9_blob),
                "blob_sha256": v9_sha,
                "timestamp_ms": now_ms,
                "signature_hex": hex::encode(v9_sig),
            })),
        )
        .await;
        assert_eq!(ok9_st, StatusCode::OK, "{ok9_body}");
        assert_eq!(
            hub.vault_version("seeker-sync", "journal_app", "data"),
            Some(9)
        );
        assert_eq!(hub.state_version(), pre_fail_state_ver + 1);
    }

    #[tokio::test]
    async fn cross_process_qr_pairing_bundle_authenticates_against_independent_server_hub_and_enforces_owner_only_identity(
    ) {
        let dir = tempfile::tempdir().expect("tempdir");

        // Process A (`selfware mobile pair --qr`): generates QR pairing URI + TOTP bundle
        // and persists `<workspace>/.selfware/mesh_hub_identity.json` (0600, O_NOFOLLOW, nlink=1).
        let bundle_a = crate::cli::mobile_cmd::build_sovereign_mesh_pairing_bundle_for_project(
            dir.path(),
            Some("http://192.168.1.42:7777"),
            true,
        )
        .expect("Process A QR pairing bundle");
        assert_eq!(bundle_a["ok"], json!(true));
        let hub_id_a = bundle_a["hub_id"].as_str().expect("hub_id").to_string();
        let pk_hex_a = bundle_a["desktop_public_key_hex"]
            .as_str()
            .expect("desktop_public_key_hex")
            .to_string();
        let fp_hex_a = bundle_a["fingerprint_hex"]
            .as_str()
            .expect("fingerprint_hex")
            .to_string();
        let pairing_uri = bundle_a["pairing_uri"]
            .as_str()
            .expect("pairing_uri")
            .to_string();
        assert!(bundle_a["ascii_qr"]
            .as_str()
            .is_some_and(|s| s.contains('█')));

        #[cfg(unix)]
        {
            use std::os::unix::fs::{MetadataExt, PermissionsExt};
            let dot_sw_meta =
                fs::symlink_metadata(dir.path().join(".selfware")).expect(".selfware");
            assert!(!dot_sw_meta.file_type().is_symlink() && dot_sw_meta.file_type().is_dir());
            assert_eq!(dot_sw_meta.permissions().mode() & 0o777, 0o700);

            let id_meta = fs::symlink_metadata(dir.path().join(".selfware/mesh_hub_identity.json"))
                .expect("mesh_hub_identity.json");
            assert!(!id_meta.file_type().is_symlink() && id_meta.file_type().is_file());
            assert_eq!(id_meta.permissions().mode() & 0o777, 0o600);
            assert_eq!(id_meta.nlink(), 1);
        }

        // Parse QR pairing URI exactly as a mobile client does (`selfware://mesh/pair?v=1&ep=...&pk=...&sec=...&fp=...`).
        let parsed_uri = url::Url::parse(&pairing_uri).expect("parse pairing URI");
        let query_map: HashMap<String, String> = parsed_uri.query_pairs().into_owned().collect();
        assert_eq!(
            query_map.get("pk").map(String::as_str),
            Some(pk_hex_a.as_str())
        );
        assert_eq!(
            query_map.get("fp").map(String::as_str),
            Some(fp_hex_a.as_str())
        );
        let qr_desktop_pk = hex_decode_exact::<32>(&pk_hex_a).expect("decode QR pk");
        let qr_secret =
            hex_decode_exact::<32>(query_map.get("sec").expect("QR shared secret in URI"))
                .expect("decode QR shared secret");

        // Process B (`EvolveServer::new` -> `DeviceMeshHub::new(&project_root, ...)`):
        // independently constructed on the same workspace directory.
        let hub_b = Arc::new(DeviceMeshHub::new(
            dir.path(),
            "http://127.0.0.1:8787/v1",
            "lfm3-1.7b-gsq-1gb",
        ));
        assert_eq!(hub_b.hub_id(), hub_id_a);
        assert_eq!(hub_b.desktop_public_key_hex(), pk_hex_a);
        assert_eq!(hub_b.desktop_fingerprint_hex(), fp_hex_a);

        // Mobile Ed25519 client pairs against Process B using ONLY Process A's QR bundle!
        let app_b = standalone_router(hub_b.clone());
        let dev_seed = [0x61u8; 32];
        let bio_seed = [0x62u8; 32];
        let now_ms = now_unix_ms();
        let pair_req = pair_test_device_with_biometric(
            &qr_secret,
            &dev_seed,
            Some(&bio_seed),
            "seeker-prod-e2e",
            now_ms,
        );
        let lan_peer: SocketAddr = "192.168.1.55:54123".parse().expect("lan peer");
        let (pair_st, pair_body) = send_json(
            app_b.clone(),
            "POST",
            "/api/mesh/pair",
            Some(lan_peer),
            Some(serde_json::to_value(&pair_req).expect("pair json")),
        )
        .await;
        assert_eq!(pair_st, StatusCode::OK, "{pair_body}");
        assert_eq!(pair_body["status"], "paired");
        assert_eq!(pair_body["hub_id"], hub_id_a);
        assert_eq!(pair_body["desktop_public_key_hex"], pk_hex_a);
        assert_eq!(pair_body["cloud_bytes_sent"], 0);

        // Mobile client cryptographically verifies Process B's Ed25519 ack signature against Process A's QR-pinned public key.
        let ack_tx = build_paired_ack_transcript(
            "seeker-prod-e2e",
            &pair_req.device_public_key_hex,
            pair_req.timestamp_ms,
        );
        let server_ack_sig = hex_decode_exact::<64>(
            pair_body["desktop_signature_hex"]
                .as_str()
                .expect("desktop_signature_hex"),
        )
        .expect("decode ack sig");
        assert!(
            ed25519_verify(&qr_desktop_pk, ack_tx.as_bytes(), &server_ack_sig),
            "Process B ack signature must verify against Process A QR-pinned Ed25519 public key"
        );

        // Fail-closed permission, symlink, and hardlink checks on `mesh_hub_identity.json` (Unix).
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            let id_path = dir.path().join(".selfware/mesh_hub_identity.json");

            // 1. Group-readable (0640) or world-readable (0644) identity file MUST fail closed.
            for bad_mode in [0o640, 0o644] {
                fs::set_permissions(&id_path, fs::Permissions::from_mode(bad_mode))
                    .expect("chmod bad_mode");
                let err = DeviceMeshHub::load_or_create(
                    dir.path(),
                    "http://127.0.0.1:8787/v1",
                    "lfm3-1.7b-gsq-1gb",
                )
                .expect_err("world/group-readable mesh_hub_identity.json must be rejected");
                assert_eq!(err.status_code(), StatusCode::FORBIDDEN);
                assert_eq!(err.error_code(), "identity_permissions_rejected");
                assert!(
                    crate::cli::mobile_cmd::build_sovereign_mesh_pairing_bundle_for_project(
                        dir.path(),
                        None,
                        false
                    )
                    .is_err()
                );

                // Even `DeviceMeshHub::new` fails closed on `/api/mesh/pair`!
                let bad_hub = Arc::new(DeviceMeshHub::new(
                    dir.path(),
                    "http://127.0.0.1:8787/v1",
                    "lfm3-1.7b-gsq-1gb",
                ));
                let (bad_st, bad_body) = send_json(
                    standalone_router(bad_hub),
                    "POST",
                    "/api/mesh/pair",
                    Some(lan_peer),
                    Some(serde_json::to_value(&pair_req).expect("pair json")),
                )
                .await;
                assert_eq!(bad_st, StatusCode::FORBIDDEN, "{bad_body}");
                assert_eq!(bad_body["error"], "identity_permissions_rejected");
            }

            // Restore 0600 and confirm load_or_create succeeds again with the same hub_id.
            fs::set_permissions(&id_path, fs::Permissions::from_mode(0o600)).expect("restore 0600");
            let restored = DeviceMeshHub::load_or_create(
                dir.path(),
                "http://127.0.0.1:8787/v1",
                "lfm3-1.7b-gsq-1gb",
            )
            .expect("restored 0600");
            assert_eq!(restored.hub_id(), hub_id_a);

            // 2. Hardlinked `mesh_hub_identity.json` (nlink == 2) MUST fail closed.
            let hl_path = dir.path().join("hardlinked_identity.json");
            fs::hard_link(&id_path, &hl_path).expect("hard_link");
            let hl_err = DeviceMeshHub::load_or_create(
                dir.path(),
                "http://127.0.0.1:8787/v1",
                "lfm3-1.7b-gsq-1gb",
            )
            .expect_err("hardlinked mesh_hub_identity.json must fail closed");
            assert_eq!(hl_err.status_code(), StatusCode::FORBIDDEN);
            fs::remove_file(&hl_path).expect("unlink hardlink");

            // 3. Symlinked `mesh_hub_identity.json` and symlinked ancestor MUST fail closed.
            let sym_ws = tempfile::tempdir().expect("sym_ws");
            fs::create_dir_all(sym_ws.path().join(".selfware")).expect("mkdir .selfware");
            fs::set_permissions(
                sym_ws.path().join(".selfware"),
                fs::Permissions::from_mode(0o700),
            )
            .expect("chmod 0700");
            std::os::unix::fs::symlink(
                &id_path,
                sym_ws.path().join(".selfware/mesh_hub_identity.json"),
            )
            .expect("symlink identity");
            let sym_id_err = DeviceMeshHub::load_or_create(
                sym_ws.path(),
                "http://127.0.0.1:8787/v1",
                "lfm3-1.7b-gsq-1gb",
            )
            .expect_err("symlinked mesh_hub_identity.json must fail closed");
            assert_eq!(sym_id_err.status_code(), StatusCode::FORBIDDEN);

            let anc_outer = tempfile::tempdir().expect("anc_outer");
            let real_proj = anc_outer.path().join("real_proj");
            fs::create_dir_all(&real_proj).expect("mkdir real_proj");
            let link_anc = anc_outer.path().join("symlink_proj");
            std::os::unix::fs::symlink(&real_proj, &link_anc).expect("symlink ancestor");
            let anc_err = DeviceMeshHub::load_or_create(
                &link_anc,
                "http://127.0.0.1:8787/v1",
                "lfm3-1.7b-gsq-1gb",
            )
            .expect_err("symlinked ancestor project_root must fail closed");
            assert_eq!(anc_err.status_code(), StatusCode::FORBIDDEN);
        }
    }

    /// `P0 #3` End-to-End Integration Test:
    /// QR Pair (`POST /api/mesh/pair` with P-256 `HardwareBiometricAttestationEnvelope`) ->
    /// Verify Desktop Ed25519 Ack (`selfware-mesh-paired-ack:v1:...`) ->
    /// Signed Poll (`GET /api/mesh/approvals` decoding `{ approvals, count, cloud_bytes_sent: 0 }`) ->
    /// Hardware-Approved Decision (`POST /api/mesh/approvals/:id/decide` with fresh P-256 `ECDSA-SHA256`
    /// signature over `biometric_challenge_nonce`) -> Releases live `approval_waiters` with `PermissionAnswer::Once`.
    #[tokio::test]
    async fn end_to_end_qr_pair_ack_signed_poll_and_p256_hardware_attested_remote_approval_releases_waiter(
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        let qr_bundle = crate::cli::mobile_cmd::build_sovereign_mesh_pairing_bundle_for_project(
            dir.path(),
            Some("http://192.168.1.42:7777"),
            false,
        )
        .expect("generate QR pairing bundle");
        let pairing_uri = qr_bundle["pairing_uri"].as_str().expect("pairing_uri");
        let parsed_uri = url::Url::parse(pairing_uri).expect("parse QR URI");
        let q: HashMap<String, String> = parsed_uri.query_pairs().into_owned().collect();
        let qr_desktop_pk = hex_decode_exact::<32>(q.get("pk").expect("pk")).expect("32B pk");
        let qr_secret = hex_decode_exact::<32>(q.get("sec").expect("sec")).expect("32B sec");
        let qr_fp = q.get("fp").expect("fp");
        assert!(ed25519_fingerprint_hex(&qr_desktop_pk).starts_with(qr_fp));

        let hub = Arc::new(DeviceMeshHub::new(
            dir.path(),
            "http://127.0.0.1:8787/v1",
            "lfm3-1.7b-gsq-1gb",
        ));
        let hw_root_sk = [0x91u8; 32];
        let hw_root_pk = p256_public_key_uncompressed(&hw_root_sk).expect("hw_root_pk");
        hub.register_trusted_attestation_root_p256("strongbox_root_v1", &hw_root_pk)
            .expect("register StrongBox hardware attestation root");

        let app = standalone_router(hub.clone());
        let lan_peer: SocketAddr = "192.168.1.88:53210".parse().expect("lan peer");

        // 1. Mobile constructs attested `POST /api/mesh/pair` handshake (matching `sw_mobile_pair_lan_node` 1:1).
        let mobile_transport_seed = [0x92u8; 32];
        let hw_bio_sk = [0x93u8; 32];
        let hw_bio_pk = p256_public_key_uncompressed(&hw_bio_sk).expect("hw_bio_pk");
        let pair_ts_ms = now_unix_ms();
        let pair_req = pair_test_device_with_p256_hardware_attestation(
            &qr_secret,
            &mobile_transport_seed,
            &hw_root_sk,
            &hw_bio_sk,
            "seeker-e2e-p0",
            "android",
            "strongbox",
            pair_ts_ms,
        );
        let (pair_st, pair_ack) = send_json(
            app.clone(),
            "POST",
            "/api/mesh/pair",
            Some(lan_peer),
            Some(serde_json::to_value(&pair_req).expect("pair json")),
        )
        .await;
        assert_eq!(pair_st, StatusCode::OK, "{pair_ack}");
        assert_eq!(pair_ack["status"], "paired");
        assert_eq!(pair_ack["biometric_hardware_attested"], true);
        assert_eq!(pair_ack["cloud_bytes_sent"], 0);

        // 2. Mobile verifies `desktop_signature_hex` over `selfware-mesh-paired-ack:v1:{device_id}:{pk_lower}:{timestamp_ms}`
        //    (matching `sw_mobile_record_network_outcome` 1:1).
        let ack_tx = build_paired_ack_transcript(
            "seeker-e2e-p0",
            &pair_req.device_public_key_hex,
            pair_req.timestamp_ms,
        );
        let desktop_ack_sig = hex_decode_exact::<64>(
            pair_ack["desktop_signature_hex"]
                .as_str()
                .expect("desktop_signature_hex"),
        )
        .expect("64B desktop sig");
        assert!(ed25519_verify(
            &qr_desktop_pk,
            ack_tx.as_bytes(),
            &desktop_ack_sig
        ));

        // 3. Desktop stages a live `O_NOFOLLOW`-revalidated workspace approval card.
        let ws_target = dir.path().join("deploy_patch.rs");
        fs::write(&ws_target, b"pub fn gate() -> bool { true }\n").expect("write target");
        let tool_args = b"{\"tool\":\"file_edit\",\"path\":\"deploy_patch.rs\"}".to_vec();
        let canonical_payload =
            read_regular_workspace_payload(&ws_target, &tool_args).expect("read payload");
        let (_staged_card, waiter_rx) = hub
            .stage_approval_with_waiter(ApprovalCardDraft {
                approval_id: "appr_e2e_p0_01".to_string(),
                tool_name: "file_edit".to_string(),
                risk_label: "[writes workspace]".to_string(),
                summary: "deploy_patch.rs".to_string(),
                diff_or_preview: "+pub fn gate() -> bool { true }".to_string(),
                canonical_payload,
                ttl_ms: 60_000,
            })
            .expect("stage approval");
        hub.register_workspace_file_revalidator("appr_e2e_p0_01", &ws_target, tool_args);

        // 4. Mobile signs `GET /api/mesh/approvals` headers (matching `sw_mobile_sign_mesh_poll_headers` 1:1)
        //    and decodes `{ approvals, count, cloud_bytes_sent: 0 }`.
        let poll_ts_ms = now_unix_ms();
        let poll_sig = ed25519_sign(
            &mobile_transport_seed,
            build_poll_approvals_transcript("seeker-e2e-p0", poll_ts_ms).as_bytes(),
        );
        let mut poll_http_req = axum::http::Request::builder()
            .method("GET")
            .uri("/api/mesh/approvals")
            .header(HEADER_MESH_DEVICE, "seeker-e2e-p0")
            .header(HEADER_MESH_TIMESTAMP, poll_ts_ms.to_string())
            .header(HEADER_MESH_SIGNATURE, hex::encode(poll_sig))
            .body(Body::empty())
            .expect("build poll request");
        poll_http_req.extensions_mut().insert(ConnectInfo(lan_peer));

        let poll_resp = app
            .clone()
            .oneshot(poll_http_req)
            .await
            .expect("poll oneshot");
        assert_eq!(poll_resp.status(), StatusCode::OK);
        let poll_bytes = axum::body::to_bytes(poll_resp.into_body(), MAX_MESH_BODY_BYTES)
            .await
            .expect("poll body");
        let poll_envelope: Value = serde_json::from_slice(&poll_bytes).expect("decode poll JSON");
        assert_eq!(poll_envelope["count"], 1);
        assert_eq!(poll_envelope["cloud_bytes_sent"], 0);
        let polled_card = &poll_envelope["approvals"][0];
        let polled_id = polled_card["approval_id"].as_str().expect("approval_id");
        let polled_sha = polled_card["payload_sha256"]
            .as_str()
            .expect("payload_sha256");
        let polled_nonce = polled_card["biometric_challenge_nonce"]
            .as_str()
            .expect("biometric_challenge_nonce");
        assert_eq!(polled_id, "appr_e2e_p0_01");

        // 5. Mobile signs TOCTOU-bound decision with vaulted Ed25519 transport key + fresh hardware P-256
        //    `ECDSA-SHA256` biometric assertion over `polled_nonce` (matching `sw_mobile_decide_remote_approval` 1:1).
        let decide_ts_ms = now_unix_ms();
        let transport_decision_sig = ed25519_sign(
            &mobile_transport_seed,
            build_approval_decision_transcript(
                polled_id,
                polled_sha,
                "once",
                decide_ts_ms,
                "fingerprint_strongbox",
            )
            .as_bytes(),
        );
        let p256_assertion_der_hex = sign_p256_biometric_assertion_der_hex(
            &hw_bio_sk,
            "seeker-e2e-p0",
            polled_id,
            polled_nonce,
            polled_sha,
            "once",
            decide_ts_ms,
            "fingerprint_strongbox",
        );

        let (dec_st, dec_ack) = send_json(
            app.clone(),
            "POST",
            &format!("/api/mesh/approvals/{polled_id}/decide"),
            Some(lan_peer),
            Some(json!({
                "device_id": "seeker-e2e-p0",
                "payload_sha256": polled_sha,
                "decision": "once",
                "timestamp_ms": decide_ts_ms,
                "biometric_modality": "fingerprint_strongbox",
                "signature_hex": hex::encode(transport_decision_sig),
                "biometric_key_algorithm": "p256_ecdsa_sha256",
                "biometric_pubkey_hex": hex::encode(hw_bio_pk),
                "biometric_challenge_nonce": polled_nonce,
                "biometric_assertion_sig_hex": p256_assertion_der_hex,
            })),
        )
        .await;
        assert_eq!(dec_st, StatusCode::OK, "{dec_ack}");
        assert_eq!(dec_ack["status"], "decided");
        assert_eq!(dec_ack["decision"], "once");
        assert_eq!(dec_ack["permission_answer"], "once");
        assert_eq!(dec_ack["toctou_verified"], true);
        assert_eq!(dec_ack["biometric_key_signature_valid"], true);
        assert_eq!(dec_ack["hardware_attestation_verified"], true);
        assert_eq!(dec_ack["biometric_verified"], true);
        assert_eq!(dec_ack["cloud_bytes_sent"], 0);
        assert_eq!(
            waiter_rx.await.expect("approval waiter released"),
            PermissionAnswer::Once
        );
        assert_eq!(hub.telemetry().cloud_bytes_sent, 0);
    }
}
