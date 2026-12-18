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

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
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
use sha2::{Digest, Sha256, Sha384, Sha512};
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

/// Maximum number of active `Pending` remote approval cards allowed simultaneously (`P1 #7`).
pub const MAX_PENDING_APPROVALS: usize = 128;

/// Maximum number of terminal (`Decided` / `Expired` / `Cancelled`) approval cards retained in memory (`P1 #7`).
pub const MAX_RETAINED_TERMINAL_APPROVALS: usize = 256;

/// Default Time-To-Live in milliseconds (5 minutes) for agent-originated remote approval cards.
pub const DEFAULT_APPROVAL_TTL_MS: u64 = 300_000;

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

/// Schema version of `<project_root>/.selfware/mesh_trusted_roots.json`.
pub const MESH_TRUSTED_ROOTS_SCHEMA_VERSION: u32 = 1;

/// Filename of the persisted attestation root & serial revocation store under `<project_root>/.selfware/`.
pub const MESH_TRUSTED_ROOTS_FILENAME: &str = "mesh_trusted_roots.json";
const MESH_TRUSTED_ROOTS_LOCK_FILENAME: &str = ".mesh_trusted_roots.lock";
const MAX_MESH_TRUSTED_ROOTS_FILE_BYTES: u64 = 1024 * 1024;

fn default_mesh_state_schema_version() -> u32 {
    MESH_STATE_SCHEMA_VERSION
}

fn default_mesh_identity_schema_version() -> u32 {
    MESH_IDENTITY_SCHEMA_VERSION
}

fn default_mesh_trusted_roots_schema_version() -> u32 {
    MESH_TRUSTED_ROOTS_SCHEMA_VERSION
}

/// Persisted production platform attestation root store and serial revocation blocklist
/// stored at `<project_root>/.selfware/mesh_trusted_roots.json` (`0600`, `O_NOFOLLOW`, `nlink == 1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersistedMeshTrustedRoots {
    /// Store schema version (`1`).
    #[serde(default = "default_mesh_trusted_roots_schema_version")]
    pub schema_version: u32,
    /// Enrolled `label -> 64-char lowercase hex SHA-256(SubjectPublicKeyInfo DER)` pins.
    #[serde(default)]
    pub trusted_roots_spki_sha256: BTreeMap<String, String>,
    /// Enrolled `label -> 130-char lowercase hex uncompressed NIST P-256 public key` pins.
    #[serde(default)]
    pub trusted_roots_p256_hex: BTreeMap<String, String>,
    /// Enrolled `label -> DER hex X.509 root CA certificate` (enables verifying `x5c` chains omitting root).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub trusted_root_certs_der_hex: BTreeMap<String, String>,
    /// Persisted revocation blocklist of normalized lowercase hex X.509 serial numbers.
    #[serde(default)]
    pub revoked_attestation_serials: BTreeSet<String>,
    /// Optional expected Apple App ID (`<TeamID>.<BundleID>`) enforced against `authData.rpIdHash`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_apple_app_id: Option<String>,
}

impl Default for PersistedMeshTrustedRoots {
    fn default() -> Self {
        Self {
            schema_version: MESH_TRUSTED_ROOTS_SCHEMA_VERSION,
            trusted_roots_spki_sha256: BTreeMap::new(),
            trusted_roots_p256_hex: BTreeMap::new(),
            trusted_root_certs_der_hex: BTreeMap::new(),
            revoked_attestation_serials: BTreeSet::new(),
            expected_apple_app_id: None,
        }
    }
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
    next_pairing_generation: u64,
    #[serde(default)]
    paired_devices: BTreeMap<String, PairedDevice>,
    #[serde(default)]
    trusted_attestation_roots_p256_hex: BTreeMap<String, String>,
    #[serde(default)]
    trusted_attestation_roots_spki_sha256_hex: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    trusted_attestation_root_certs_der_hex: BTreeMap<String, String>,
    #[serde(default)]
    revoked_attestation_serials: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    expected_apple_app_id: Option<String>,
    #[serde(default)]
    highest_consumed_totp_step: Option<u64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    device_pairing_watermarks_ms: BTreeMap<String, u64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pubkey_pairing_watermarks_ms: BTreeMap<String, u64>,
    #[serde(default)]
    vault_slots: Vec<PersistedVaultSlot>,
}

impl Default for PersistedMeshState {
    fn default() -> Self {
        Self {
            schema_version: MESH_STATE_SCHEMA_VERSION,
            state_version: 0,
            next_pairing_generation: 0,
            paired_devices: BTreeMap::new(),
            trusted_attestation_roots_p256_hex: BTreeMap::new(),
            trusted_attestation_roots_spki_sha256_hex: BTreeMap::new(),
            trusted_attestation_root_certs_der_hex: BTreeMap::new(),
            revoked_attestation_serials: BTreeSet::new(),
            expected_apple_app_id: None,
            highest_consumed_totp_step: None,
            device_pairing_watermarks_ms: BTreeMap::new(),
            pubkey_pairing_watermarks_ms: BTreeMap::new(),
            vault_slots: Vec::new(),
        }
    }
}

fn active_workspace_mesh_hubs_registry(
) -> &'static Mutex<HashMap<PathBuf, std::sync::Weak<DeviceMeshHub>>> {
    static REGISTRY: std::sync::OnceLock<Mutex<HashMap<PathBuf, std::sync::Weak<DeviceMeshHub>>>> =
        std::sync::OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

fn normalize_workspace_registry_key(workspace_root: &Path) -> PathBuf {
    fs::canonicalize(workspace_root).unwrap_or_else(|_| workspace_root.to_path_buf())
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
            "toctou_mode": "none",
            "toctou_verified": false,
            "workspace_toctou_verified": false,
            "closure_toctou_verified": false,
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

/// Convert an arbitrary-precision unsigned decimal integer string into minimal big-endian lowercase hex.
pub fn normalize_attestation_serial_decimal(raw_dec: &str) -> Result<String, String> {
    let digits: String = raw_dec
        .trim()
        .chars()
        .filter(|c| !c.is_ascii_whitespace() && *c != '_')
        .collect();
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err("certificate decimal serial must contain only ASCII digits".to_string());
    }
    let mut bytes = vec![0u8];
    for d in digits.bytes() {
        let mut carry = u16::from(d - b'0');
        for b in bytes.iter_mut().rev() {
            let acc = u16::from(*b) * 10 + carry;
            *b = (acc & 0xff) as u8;
            carry = acc >> 8;
        }
        while carry > 0 {
            bytes.insert(0, (carry & 0xff) as u8);
            carry >>= 8;
        }
        if bytes.len() > 64 {
            return Err("certificate serial exceeds 64-byte maximum".to_string());
        }
    }
    let first_nz = bytes
        .iter()
        .position(|&b| b != 0)
        .unwrap_or(bytes.len() - 1);
    Ok(hex::encode(&bytes[first_nz..]))
}

/// Normalize an X.509 certificate serial number string (hex with optional `0x`, `:`, or `-` separators,
/// or explicit decimal prefixed with `dec:`) into canonical lowercase even-length hexadecimal stripped of leading zero pad bytes.
pub fn normalize_attestation_serial_hex(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if let Some(dec_rest) = trimmed
        .strip_prefix("dec:")
        .or_else(|| trimmed.strip_prefix("DEC:"))
    {
        return normalize_attestation_serial_decimal(dec_rest);
    }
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
    let bytes = hex::decode(&compact).map_err(|e| format!("invalid serial hex: {e}"))?;
    if bytes.len() > 64 {
        return Err("certificate serial exceeds 64-byte maximum".to_string());
    }
    let first_nz = bytes
        .iter()
        .position(|&b| b != 0)
        .unwrap_or(bytes.len() - 1);
    Ok(hex::encode(&bytes[first_nz..]))
}

/// Encode bytes using standard RFC 4648 Base64 with `=` padding.
pub fn base64_encode_standard(input: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(input)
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
// Pure-Rust NIST P-384 (`secp384r1`) & RSA PKCS#1 v1.5 Verification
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

fn p384_u384_from_be(bytes: &[u8; 48]) -> [u64; 6] {
    let mut out = [0u64; 6];
    for (i, slot) in out.iter_mut().enumerate() {
        let off = (5 - i) * 8;
        let mut buf = [0u8; 8];
        buf.copy_from_slice(&bytes[off..off + 8]);
        *slot = u64::from_be_bytes(buf);
    }
    out
}

fn p384_u384_to_be(v: [u64; 6]) -> [u8; 48] {
    let mut out = [0u8; 48];
    for (i, &limb) in v.iter().enumerate() {
        let off = (5 - i) * 8;
        out[off..off + 8].copy_from_slice(&limb.to_be_bytes());
    }
    out
}

fn p384_u384_is_zero(a: [u64; 6]) -> bool {
    ct_eq(&p384_u384_to_be(a), &[0u8; 48])
}

fn p384_u384_eq(a: [u64; 6], b: [u64; 6]) -> bool {
    ct_eq(&p384_u384_to_be(a), &p384_u384_to_be(b))
}

fn p384_u384_lt(a: [u64; 6], m: [u64; 6]) -> bool {
    let mut borrow = 0u128;
    for i in 0..6 {
        let lhs = u128::from(a[i]);
        let rhs = u128::from(m[i]) + borrow;
        borrow = u128::from(lhs < rhs);
    }
    borrow == 1
}

fn p384_u384_cond_sub_with_carry(val: [u64; 6], top_carry: u64, m: [u64; 6]) -> [u64; 6] {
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

fn p384_u384_add_mod(a: [u64; 6], b: [u64; 6], m: [u64; 6]) -> [u64; 6] {
    let mut sum = [0u64; 6];
    let mut carry = 0u128;
    for i in 0..6 {
        let t = u128::from(a[i]) + u128::from(b[i]) + carry;
        sum[i] = t as u64;
        carry = t >> 64;
    }
    p384_u384_cond_sub_with_carry(sum, carry as u64, m)
}

fn p384_u384_sub_mod(a: [u64; 6], b: [u64; 6], m: [u64; 6]) -> [u64; 6] {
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

fn p384_u384_mul_mod(a: [u64; 6], b: [u64; 6], m: [u64; 6]) -> [u64; 6] {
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
    let mut rem = p384_u384_cond_sub_with_carry(hi, 0, m);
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
            rem = p384_u384_cond_sub_with_carry(shifted, top_carry, m);
        }
    }
    rem
}

fn p384_u384_pow_mod(base: [u64; 6], exp: [u64; 6], m: [u64; 6]) -> [u64; 6] {
    let mut acc = P384_ONE;
    let mut cur = base;
    for &word in &exp {
        for bit in 0..64 {
            if ((word >> bit) & 1) == 1 {
                acc = p384_u384_mul_mod(acc, cur, m);
            }
            cur = p384_u384_mul_mod(cur, cur, m);
        }
    }
    acc
}

#[derive(Clone, Copy)]
struct P384JacPoint {
    x: [u64; 6],
    y: [u64; 6],
    z: [u64; 6],
    infinity: bool,
}

impl P384JacPoint {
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
    p384_u384_add_mod(a, a, P384_P)
}

fn p384_fp_triple(a: [u64; 6]) -> [u64; 6] {
    p384_u384_add_mod(p384_fp_double(a), a, P384_P)
}

fn p384_jac_double(p: P384JacPoint) -> P384JacPoint {
    if p.infinity || p384_u384_is_zero(p.z) || p384_u384_is_zero(p.y) {
        return P384JacPoint::INFINITY;
    }
    let delta = p384_u384_mul_mod(p.z, p.z, P384_P);
    let gamma = p384_u384_mul_mod(p.y, p.y, P384_P);
    let beta = p384_u384_mul_mod(p.x, gamma, P384_P);
    let x_minus_d = p384_u384_sub_mod(p.x, delta, P384_P);
    let x_plus_d = p384_u384_add_mod(p.x, delta, P384_P);
    let alpha = p384_fp_triple(p384_u384_mul_mod(x_minus_d, x_plus_d, P384_P));

    let four_beta = p384_fp_double(p384_fp_double(beta));
    let eight_beta = p384_fp_double(four_beta);
    let alpha_sq = p384_u384_mul_mod(alpha, alpha, P384_P);
    let x3 = p384_u384_sub_mod(alpha_sq, eight_beta, P384_P);
    let z3 = p384_fp_double(p384_u384_mul_mod(p.y, p.z, P384_P));

    let gamma_sq = p384_u384_mul_mod(gamma, gamma, P384_P);
    let eight_gamma_sq = p384_fp_double(p384_fp_double(p384_fp_double(gamma_sq)));
    let y3 = p384_u384_sub_mod(
        p384_u384_mul_mod(alpha, p384_u384_sub_mod(four_beta, x3, P384_P), P384_P),
        eight_gamma_sq,
        P384_P,
    );
    P384JacPoint {
        x: x3,
        y: y3,
        z: z3,
        infinity: false,
    }
}

fn p384_jac_add(p: P384JacPoint, q: P384JacPoint) -> P384JacPoint {
    if p.infinity || p384_u384_is_zero(p.z) {
        return q;
    }
    if q.infinity || p384_u384_is_zero(q.z) {
        return p;
    }
    let z1_sq = p384_u384_mul_mod(p.z, p.z, P384_P);
    let z2_sq = p384_u384_mul_mod(q.z, q.z, P384_P);
    let u1 = p384_u384_mul_mod(p.x, z2_sq, P384_P);
    let u2 = p384_u384_mul_mod(q.x, z1_sq, P384_P);
    let s1 = p384_u384_mul_mod(p.y, p384_u384_mul_mod(z2_sq, q.z, P384_P), P384_P);
    let s2 = p384_u384_mul_mod(q.y, p384_u384_mul_mod(z1_sq, p.z, P384_P), P384_P);

    if p384_u384_eq(u1, u2) {
        if p384_u384_eq(s1, s2) {
            return p384_jac_double(p);
        }
        return P384JacPoint::INFINITY;
    }

    let h = p384_u384_sub_mod(u2, u1, P384_P);
    let r = p384_u384_sub_mod(s2, s1, P384_P);
    let h_sq = p384_u384_mul_mod(h, h, P384_P);
    let h_cu = p384_u384_mul_mod(h_sq, h, P384_P);
    let v = p384_u384_mul_mod(u1, h_sq, P384_P);

    let r_sq = p384_u384_mul_mod(r, r, P384_P);
    let x3 = p384_u384_sub_mod(
        p384_u384_sub_mod(r_sq, h_cu, P384_P),
        p384_fp_double(v),
        P384_P,
    );
    let y3 = p384_u384_sub_mod(
        p384_u384_mul_mod(r, p384_u384_sub_mod(v, x3, P384_P), P384_P),
        p384_u384_mul_mod(s1, h_cu, P384_P),
        P384_P,
    );
    let z3 = p384_u384_mul_mod(p384_u384_mul_mod(p.z, q.z, P384_P), h, P384_P);
    P384JacPoint {
        x: x3,
        y: y3,
        z: z3,
        infinity: false,
    }
}

fn p384_jac_scalar_mul(scalar: [u64; 6], base: P384JacPoint) -> P384JacPoint {
    let mut acc = P384JacPoint::INFINITY;
    let mut addend = base;
    for &word in &scalar {
        for bit in 0..64 {
            if ((word >> bit) & 1) == 1 {
                acc = p384_jac_add(acc, addend);
            }
            addend = p384_jac_double(addend);
        }
    }
    acc
}

fn p384_jac_to_affine(p: P384JacPoint) -> Option<([u64; 6], [u64; 6])> {
    if p.infinity || p384_u384_is_zero(p.z) {
        return None;
    }
    let z_inv = p384_u384_pow_mod(p.z, P384_P_MINUS_2, P384_P);
    let z_inv2 = p384_u384_mul_mod(z_inv, z_inv, P384_P);
    let z_inv3 = p384_u384_mul_mod(z_inv2, z_inv, P384_P);
    Some((
        p384_u384_mul_mod(p.x, z_inv2, P384_P),
        p384_u384_mul_mod(p.y, z_inv3, P384_P),
    ))
}

fn p384_rhs_from_x(x: [u64; 6]) -> [u64; 6] {
    let x2 = p384_u384_mul_mod(x, x, P384_P);
    let x3 = p384_u384_mul_mod(x2, x, P384_P);
    let three_x = p384_fp_triple(x);
    p384_u384_add_mod(p384_u384_sub_mod(x3, three_x, P384_P), P384_B, P384_P)
}

fn p384_is_on_curve(x: [u64; 6], y: [u64; 6]) -> bool {
    if !p384_u384_lt(x, P384_P) || !p384_u384_lt(y, P384_P) {
        return false;
    }
    let y2 = p384_u384_mul_mod(y, y, P384_P);
    p384_u384_eq(y2, p384_rhs_from_x(x))
}

fn p384_decode_pubkey_point(pubkey: &[u8]) -> Option<P384JacPoint> {
    match pubkey.len() {
        97 if pubkey[0] == 0x04 => {
            let mut xb = [0u8; 48];
            let mut yb = [0u8; 48];
            xb.copy_from_slice(&pubkey[1..49]);
            yb.copy_from_slice(&pubkey[49..97]);
            let x = p384_u384_from_be(&xb);
            let y = p384_u384_from_be(&yb);
            if !p384_is_on_curve(x, y) {
                return None;
            }
            Some(P384JacPoint {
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
            let x = p384_u384_from_be(&xb);
            if !p384_u384_lt(x, P384_P) {
                return None;
            }
            let rhs = p384_rhs_from_x(x);
            let mut y = p384_u384_pow_mod(rhs, P384_P_PLUS_1_DIV_4, P384_P);
            if !p384_u384_eq(p384_u384_mul_mod(y, y, P384_P), rhs) {
                return None;
            }
            if (y[0] & 1) != y_parity {
                if p384_u384_is_zero(y) {
                    return None;
                }
                y = p384_u384_sub_mod(P384_ZERO, y, P384_P);
            }
            if !p384_is_on_curve(x, y) {
                return None;
            }
            Some(P384JacPoint {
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
    let d = Zeroizing::new(p384_u384_from_be(private_scalar_be));
    if p384_u384_is_zero(*d) || !p384_u384_lt(*d, P384_N) {
        return None;
    }
    let pt = p384_jac_scalar_mul(*d, P384JacPoint::GENERATOR);
    let (ax, ay) = p384_jac_to_affine(pt)?;
    let mut out = [0u8; 97];
    out[0] = 0x04;
    out[1..49].copy_from_slice(&p384_u384_to_be(ax));
    out[49..97].copy_from_slice(&p384_u384_to_be(ay));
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
    Some((p384_u384_from_be(&be), rest))
}

fn parse_p384_signature(sig: &[u8]) -> Option<([u64; 6], [u64; 6])> {
    if sig.len() == 96 && sig[0] != 0x30 {
        let mut rb = [0u8; 48];
        let mut sb = [0u8; 48];
        rb.copy_from_slice(&sig[..48]);
        sb.copy_from_slice(&sig[48..96]);
        return Some((p384_u384_from_be(&rb), p384_u384_from_be(&sb)));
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
    if p384_u384_is_zero(r)
        || !p384_u384_lt(r, P384_N)
        || p384_u384_is_zero(s)
        || !p384_u384_lt(s, P384_N)
    {
        return false;
    }
    let mut e_be = [0u8; 48];
    if digest.len() >= 48 {
        e_be.copy_from_slice(&digest[..48]);
    } else {
        e_be[48 - digest.len()..].copy_from_slice(digest);
    }
    let e_mod_n = p384_u384_cond_sub_with_carry(p384_u384_from_be(&e_be), 0, P384_N);
    let w = p384_u384_pow_mod(s, P384_N_MINUS_2, P384_N);
    let u1 = p384_u384_mul_mod(e_mod_n, w, P384_N);
    let u2 = p384_u384_mul_mod(r, w, P384_N);
    let p1 = p384_jac_scalar_mul(u1, P384JacPoint::GENERATOR);
    let p2 = p384_jac_scalar_mul(u2, q);
    let Some((rx, _ry)) = p384_jac_to_affine(p384_jac_add(p1, p2)) else {
        return false;
    };
    let rx_mod_n = p384_u384_cond_sub_with_carry(rx, 0, P384_N);
    p384_u384_eq(rx_mod_n, r)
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

/// Deterministic NIST P-384 `ECDSA-SHA384` signing returning 96-byte `r || s`.
pub fn p384_sign_sha384_deterministic(
    private_scalar_be: &[u8; 48],
    message: &[u8],
) -> Option<[u8; 96]> {
    let x = Zeroizing::new(p384_u384_from_be(private_scalar_be));
    if p384_u384_is_zero(*x) || !p384_u384_lt(*x, P384_N) {
        return None;
    }
    let h1 = sha384_bytes(message);
    let z1 = p384_u384_cond_sub_with_carry(p384_u384_from_be(&h1), 0, P384_N);
    let z1_be = p384_u384_to_be(z1);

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
        let k = Zeroizing::new(p384_u384_cond_sub_with_carry(
            p384_u384_from_be(&kb),
            0,
            P384_N,
        ));
        if !p384_u384_is_zero(*k) && p384_u384_lt(*k, P384_N) {
            if let Some((rx, _ry)) =
                p384_jac_to_affine(p384_jac_scalar_mul(*k, P384JacPoint::GENERATOR))
            {
                let r = p384_u384_cond_sub_with_carry(rx, 0, P384_N);
                if !p384_u384_is_zero(r) {
                    let k_inv = Zeroizing::new(p384_u384_pow_mod(*k, P384_N_MINUS_2, P384_N));
                    let rx_prod = Zeroizing::new(p384_u384_mul_mod(r, *x, P384_N));
                    let sum = Zeroizing::new(p384_u384_add_mod(z1, *rx_prod, P384_N));
                    let s = p384_u384_mul_mod(*k_inv, *sum, P384_N);
                    if !p384_u384_is_zero(s) {
                        let mut sig = [0u8; 96];
                        sig[..48].copy_from_slice(&p384_u384_to_be(r));
                        sig[48..96].copy_from_slice(&p384_u384_to_be(s));
                        return Some(sig);
                    }
                }
            }
        }
    }
    None
}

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
    if !(256..=1024).contains(&k) || modulus_be[0] == 0 || (modulus_be[k - 1] & 1) == 0 {
        return false;
    }
    if k == 256 && (modulus_be[0] & 0x80) == 0 {
        return false;
    }
    if signature.len() != k || exponent_be.is_empty() || exponent_be.len() > k {
        return false;
    }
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
            if body.len() < 13 || body[body.len() - 1] != b'Z' {
                return Err("malformed X.509 UTCTime (expected YYMMDDHHMMSSZ)".to_string());
            }
            let yy = parse_ascii_digits(&body[0..2])? as i32;
            let year = if yy >= 50 { 1900 + yy } else { 2000 + yy };
            (year, &body[2..body.len() - 1])
        }
        0x18 => {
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
                hex::encode(oid)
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

/// Parse an X.509 `SubjectPublicKeyInfo` DER TLV into `(full_spki_tlv_bytes, X509SubjectPublicKey, remaining_bytes)`.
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
            let (ax, ay) = p384_jac_to_affine(pt)
                .ok_or_else(|| "infinity P-384 point in SubjectPublicKeyInfo".to_string())?;
            let mut uncomp = [0u8; 97];
            uncomp[0] = 0x04;
            uncomp[1..49].copy_from_slice(&p384_u384_to_be(ax));
            uncomp[49..97].copy_from_slice(&p384_u384_to_be(ay));
            X509SubjectPublicKey::EcP384(uncomp)
        } else {
            return Err(format!(
                "unsupported EC namedCurve OID {}",
                hex::encode(curve_oid)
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
            hex::encode(alg_oid)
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

    if !cursor.is_empty() && cursor[0] == 0xa0 {
        let (_v_tag, _v_raw, v_body, next) = der_read_tlv(cursor)?;
        let (ver, v_tail) = der_read_small_u32(v_body)?;
        if !v_tail.is_empty() || ver > 2 {
            return Err("invalid X.509 TBSCertificate version".to_string());
        }
        cursor = next;
    }

    let (ser_tag, _ser_raw, ser_body, next) = der_read_tlv(cursor)?;
    if ser_tag != 0x02 || ser_body.is_empty() || ser_body.len() > 65 || (ser_body[0] & 0x80) != 0 {
        return Err("invalid or negative X.509 serialNumber".to_string());
    }
    if ser_body.len() > 1 && ser_body[0] == 0x00 && (ser_body[1] & 0x80) == 0 {
        return Err("non-minimal leading zero in X.509 serialNumber".to_string());
    }
    let serial_hex_raw = hex::encode(ser_body);
    let serial_hex_normalized = normalize_attestation_serial_hex(&serial_hex_raw)?;
    cursor = next;

    let (tbs_sig_alg, next) = parse_sig_alg_sequence(cursor)?;
    if tbs_sig_alg != outer_sig_alg {
        return Err(
            "X.509 TBS signature algorithm mismatches outer signatureAlgorithm".to_string(),
        );
    }
    cursor = next;

    let (iss_tag, issuer_raw, _iss_body, next) = der_read_tlv(cursor)?;
    if iss_tag != 0x30 || issuer_raw.len() <= 2 {
        return Err("X.509 issuer Name must be a non-empty SEQUENCE".to_string());
    }
    cursor = next;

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

    let (sub_tag, subject_raw, _sub_body, next) = der_read_tlv(cursor)?;
    if sub_tag != 0x30 || subject_raw.len() <= 2 {
        return Err("X.509 subject Name must be a non-empty SEQUENCE".to_string());
    }
    cursor = next;

    let (spki_raw, public_key, mut opt_cursor) = parse_x509_spki_der(cursor)?;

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
            let Some(q_point) = p256_decode_pubkey_point(pk) else {
                return false;
            };
            let Some((r, s)) = p256_parse_sig_rs(&child.signature_bytes) else {
                return false;
            };
            let d48 = sha384_bytes(&child.tbs_raw);
            let mut left32 = [0u8; 32];
            left32.copy_from_slice(&d48[..32]);
            let z = p256_u256_cond_sub_with_carry(p256_u256_from_be(&left32), 0, P256_N);
            let w = p256_u256_pow_mod(s, P256_N_MINUS_2, P256_N);
            let u1 = p256_u256_mul_mod(z, w, P256_N);
            let u2 = p256_u256_mul_mod(r, w, P256_N);
            let p1 = p256_jac_scalar_mul(u1, P256JacPoint::GENERATOR);
            let p2 = p256_jac_scalar_mul(u2, q_point);
            let Some((rx, _ry)) = p256_jac_to_affine(p256_jac_add(p1, p2)) else {
                return false;
            };
            p256_u256_eq(p256_u256_cond_sub_with_carry(rx, 0, P256_N), r)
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

/// Policy context for platform hardware attestation verification on [`DeviceMeshHub`].
pub struct AttestationVerificationPolicy<'a> {
    /// Current Unix timestamp in seconds for X.509 `Validity` (`notBefore <= now <= notAfter`).
    pub now_unix_secs: i64,
    /// Enrolled trusted NIST P-256 uncompressed root public keys (`65` bytes each).
    pub trusted_roots_p256: &'a [[u8; 65]],
    /// Enrolled trusted `SHA-256(SubjectPublicKeyInfo DER)` root pins (`32` bytes each).
    pub trusted_roots_spki_sha256: &'a [[u8; 32]],
    /// Optional enrolled trusted X.509 root CA certificates in DER (used when `x5c` omits the root cert).
    pub trusted_root_certs_der: &'a [Vec<u8>],
    /// When `true` (always `true` on `DeviceMeshHub`), fail closed unless the chain terminates at an enrolled root.
    pub require_enrolled_root: bool,
    /// Persisted revocation blocklist of normalized lowercase hex certificate serial numbers.
    pub revoked_serials: &'a BTreeSet<String>,
    /// Optional expected `SHA-256(bundle_or_app_id)` enforced against Apple App Attest `authData.rpIdHash`.
    pub expected_apple_rp_id_hash: Option<[u8; 32]>,
}

/// Detailed verified platform attestation result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedPlatformAttestation {
    /// Canonical attestation format verified (`"p256_root_transcript_v1"`, `"android_key_attestation_x509_v1"`, or `"apple_app_attest_cbor_v1"`).
    pub attestation_format: &'static str,
    /// Canonical hardware key provenance (`"secure_enclave"`, `"strongbox"`, or `"hardware_tee"`).
    pub canonical_provenance: &'static str,
    /// Normalized `65`-byte uncompressed NIST P-256 biometric public key (`0x04 || X || Y`).
    pub biometric_p256_uncompressed: [u8; 65],
    /// Root NIST P-256 uncompressed public key when the root uses P-256 (`None` for P-384 / RSA roots).
    pub root_p256_uncompressed: Option<[u8; 65]>,
    /// `SHA-256` digest of the verified root certificate's `SubjectPublicKeyInfo` DER.
    pub root_spki_sha256: [u8; 32],
    /// Verified normalized certificate serial numbers from leaf `[0]` to root `[last]`.
    pub chain_serials_hex: Vec<String>,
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
) -> Result<(Vec<ParsedX509Cert>, ParsedX509Cert), String> {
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
                if (i as u32) > limit {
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
    Ok((chain, anchor))
}

#[derive(Debug, Clone)]
struct ParsedAndroidKeyDescription {
    attestation_security_level: u8,
    keymaster_security_level: u8,
    attestation_challenge: Vec<u8>,
}

fn parse_android_key_attestation_extension(
    ext_octets: &[u8],
) -> Result<ParsedAndroidKeyDescription, String> {
    let (seq_tag, _raw, seq_body, tail) = der_read_tlv(ext_octets)?;
    if seq_tag != 0x30 || !tail.is_empty() {
        return Err("Android KeyDescription must be a single DER SEQUENCE".to_string());
    }
    let (_attest_ver, cur) = der_read_nonneg_int_bytes(seq_body)?;
    let (attestation_security_level, cur) = der_read_enumerated_u8(cur)?;
    let (_km_ver, cur) = der_read_nonneg_int_bytes(cur)?;
    let (keymaster_security_level, cur) = der_read_enumerated_u8(cur)?;
    let (ch_tag, _ch_raw, ch_val, cur) = der_read_tlv(cur)?;
    if ch_tag != 0x04 {
        return Err("Android KeyDescription attestationChallenge must be OCTET STRING".to_string());
    }
    let (uid_tag, _u_raw, _u_val, cur) = der_read_tlv(cur)?;
    if uid_tag != 0x04 {
        return Err("Android KeyDescription uniqueId must be OCTET STRING".to_string());
    }
    let (sw_tag, _sw_raw, _sw_val, cur) = der_read_tlv(cur)?;
    if sw_tag != 0x30 {
        return Err("Android KeyDescription softwareEnforced must be SEQUENCE".to_string());
    }
    let (hw_tag, _hw_raw, _hw_val, end) = der_read_tlv(cur)?;
    if hw_tag != 0x30 || !end.is_empty() {
        return Err("Android KeyDescription hardwareEnforced must be final SEQUENCE".to_string());
    }
    Ok(ParsedAndroidKeyDescription {
        attestation_security_level,
        keymaster_security_level,
        attestation_challenge: ch_val.to_vec(),
    })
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

#[derive(Debug, Clone)]
enum CborItem {
    #[allow(dead_code)]
    Uint(u64),
    NegInt,
    Bytes(Vec<u8>),
    Text(String),
    Array(Vec<CborItem>),
    Map(Vec<(String, CborItem)>),
    Simple,
}

fn cbor_read_arg(input: &[u8], ai: u8) -> Result<(usize, &[u8]), String> {
    match ai {
        0..=23 => Ok((usize::from(ai), input)),
        24 => {
            if input.is_empty() {
                return Err("truncated 1-byte CBOR length".to_string());
            }
            Ok((usize::from(input[0]), &input[1..]))
        }
        25 => {
            if input.len() < 2 {
                return Err("truncated 2-byte CBOR length".to_string());
            }
            Ok((
                usize::from(u16::from_be_bytes([input[0], input[1]])),
                &input[2..],
            ))
        }
        26 => {
            if input.len() < 4 {
                return Err("truncated 4-byte CBOR length".to_string());
            }
            Ok((
                u32::from_be_bytes([input[0], input[1], input[2], input[3]]) as usize,
                &input[4..],
            ))
        }
        27 => {
            if input.len() < 8 {
                return Err("truncated 8-byte CBOR length".to_string());
            }
            let mut b = [0u8; 8];
            b.copy_from_slice(&input[..8]);
            let v = u64::from_be_bytes(b);
            let u = usize::try_from(v).map_err(|_| "CBOR u64 exceeds usize".to_string())?;
            Ok((u, &input[8..]))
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
    let (arg, mut cur) = cbor_read_arg(&input[1..], ai)?;
    match major {
        0 => Ok((CborItem::Uint(arg as u64), cur)),
        1 => Ok((CborItem::NegInt, cur)),
        2 => {
            if cur.len() < arg || arg > 2 * 1024 * 1024 {
                return Err("CBOR byte string exceeds bounds".to_string());
            }
            let bytes = cur[..arg].to_vec();
            Ok((CborItem::Bytes(bytes), &cur[arg..]))
        }
        3 => {
            if cur.len() < arg || arg > 256 * 1024 {
                return Err("CBOR text string exceeds bounds".to_string());
            }
            let s = std::str::from_utf8(&cur[..arg])
                .map_err(|_| "invalid UTF-8 in CBOR text string".to_string())?
                .to_string();
            Ok((CborItem::Text(s), &cur[arg..]))
        }
        4 => {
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
            if arg > 64 {
                return Err("CBOR map entry count exceeds maximum (64)".to_string());
            }
            let mut entries: Vec<(String, CborItem)> = Vec::with_capacity(arg);
            for _ in 0..arg {
                let (k_item, after_k) = cbor_decode_item(cur, depth + 1)?;
                let CborItem::Text(k_str) = k_item else {
                    return Err("expected text key in App Attest CBOR map".to_string());
                };
                if entries.iter().any(|(ek, _)| ek == &k_str) {
                    return Err(format!("duplicate CBOR map key '{k_str}'"));
                }
                let (v_item, after_v) = cbor_decode_item(after_k, depth + 1)?;
                entries.push((k_str, v_item));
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

fn cbor_map_find<'a>(entries: &'a [(String, CborItem)], key: &str) -> Option<&'a CborItem> {
    entries.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

fn parse_apple_app_attest_cbor(cbor_bytes: &[u8]) -> Result<ParsedAppleAppAttestCbor, String> {
    let (root, tail) = cbor_decode_item(cbor_bytes, 0)?;
    if !tail.is_empty() {
        return Err("trailing bytes after top-level Apple App Attest CBOR map".to_string());
    }
    let CborItem::Map(top_entries) = root else {
        return Err("Apple App Attest CBOR payload must be a map".to_string());
    };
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
    let Some(CborItem::Array(x5c_items)) = cbor_map_find(att_stmt, "x5c") else {
        return Err("Apple App Attest attStmt missing 'x5c' certificate array".to_string());
    };
    if x5c_items.is_empty() {
        return Err("Apple App Attest attStmt.x5c must not be empty".to_string());
    }
    let mut x5c_certs_der = Vec::with_capacity(x5c_items.len());
    for item in x5c_items {
        let CborItem::Bytes(der) = item else {
            return Err("Apple App Attest attStmt.x5c entry must be DER byte string".to_string());
        };
        x5c_certs_der.push(der.clone());
    }
    Ok(ParsedAppleAppAttestCbor {
        x5c_certs_der,
        auth_data: auth_data.clone(),
    })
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

/// Wire envelope for platform hardware-keystore / Secure-Enclave cryptographic attestation
/// submitted during `POST /api/mesh/pair` (`P0 #1`, 1:1 wire-compatible with `selfware_mobile::HardwareBiometricAttestationProof`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareBiometricAttestationEnvelope {
    /// Signature algorithm (`"p256_ecdsa_sha256"` or `"ecdsa_p256_sha256"`).
    #[serde(default = "default_p256_alg", alias = "biometric_key_algorithm")]
    pub algorithm: String,
    /// Hex-encoded hardware biometric NIST P-256 public key (`65B` uncompressed, `33B` compressed, or `91B` SPKI DER).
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
    /// Hex-encoded P-256 `ECDSA-SHA256` signature (ASN.1 DER or `64B` raw `r||s`) by `attestation_root_pubkey_hex`
    /// over [`build_hardware_biometric_attestation_transcript`].
    #[serde(
        default,
        alias = "hardware_attestation_cert_signature_hex",
        alias = "attestation_signature_hex"
    )]
    pub attestation_cert_signature_hex: String,
    /// Hardware key provenance (`"secure_enclave"`, `"strongbox"`, `"hardware_tee"`).
    #[serde(default)]
    pub key_provenance: String,
    /// Attested hardware isolation flag (`true` required).
    #[serde(default = "default_hw_backed_true")]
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
    /// Optional hex challenge nonce bound into Android `attestationChallenge` or Apple `clientData`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub challenge_nonce_hex: Option<String>,
}

impl Default for HardwareBiometricAttestationEnvelope {
    fn default() -> Self {
        Self {
            algorithm: default_p256_alg(),
            biometric_pubkey_hex: String::new(),
            attestation_root_pubkey_hex: String::new(),
            attestation_cert_signature_hex: String::new(),
            key_provenance: String::new(),
            hardware_backed: true,
            attestation_format: None,
            x509_chain_der_hex: Vec::new(),
            app_attest_object_b64: None,
            app_attest_key_id: None,
            app_attest_client_data_json: None,
            challenge_nonce_hex: None,
        }
    }
}

impl HardwareBiometricAttestationEnvelope {
    /// Resolve the effective attestation format slug (`"p256_root_transcript_v1"` when omitted or empty).
    pub fn effective_format(&self) -> &str {
        self.attestation_format
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(ATTESTATION_FORMAT_P256_ROOT_TRANSCRIPT_V1)
    }

    /// Cryptographically verify this attestation envelope against an explicit [`AttestationVerificationPolicy`].
    pub fn verify_for_device_with_policy(
        &self,
        device_id: &str,
        platform: &str,
        policy: &AttestationVerificationPolicy<'_>,
    ) -> Result<VerifiedPlatformAttestation, String> {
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
        let canonical_bio_hex = hex::encode(bio_uncompressed);

        let clean_nonce = match self
            .challenge_nonce_hex
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(n) => {
                let decoded =
                    hex::decode(n).map_err(|e| format!("invalid challenge_nonce_hex: {e}"))?;
                if !(8..=64).contains(&decoded.len()) {
                    return Err("challenge_nonce_hex must decode to 8..=64 bytes".to_string());
                }
                Some(hex::encode(&decoded))
            }
            None => None,
        };

        let fmt_lower = self.effective_format().to_ascii_lowercase();
        match fmt_lower.as_str() {
            ATTESTATION_FORMAT_P256_ROOT_TRANSCRIPT_V1 => {
                let root_raw = hex::decode(self.attestation_root_pubkey_hex.trim())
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
                if policy.require_enrolled_root {
                    let trusted = policy
                        .trusted_roots_p256
                        .iter()
                        .any(|r| ct_eq(r, &root_uncompressed))
                        || policy
                            .trusted_roots_spki_sha256
                            .iter()
                            .any(|pin| ct_eq(pin, &root_spki_sha));
                    if !trusted {
                        return Err(
                            "attestation_root_pubkey_hex is not enrolled in DeviceMeshHub trusted hardware attestation roots"
                                .to_string(),
                        );
                    }
                }

                let cert_sig = hex::decode(self.attestation_cert_signature_hex.trim())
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
                        "P-256 ECDSA-SHA256 signature verification failed for biometric_hardware_attestation"
                            .to_string(),
                    );
                }
                let mut chain_serials = Vec::new();
                for root_der in policy.trusted_root_certs_der {
                    if let Ok(parsed) = parse_x509_der_certificate(root_der) {
                        let matches_spki = ct_eq(&sha256_bytes(&parsed.spki_raw), &root_spki_sha);
                        let matches_p256 = match parsed.public_key {
                            X509SubjectPublicKey::EcP256(ref pk) => ct_eq(pk, &root_uncompressed),
                            _ => false,
                        };
                        if matches_spki || matches_p256 {
                            check_cert_validity_and_revocation(&parsed, 0, policy)?;
                            if !chain_serials.contains(&parsed.serial_hex_normalized) {
                                chain_serials.push(parsed.serial_hex_normalized);
                            }
                        }
                    }
                }
                Ok(VerifiedPlatformAttestation {
                    attestation_format: ATTESTATION_FORMAT_P256_ROOT_TRANSCRIPT_V1,
                    canonical_provenance: canonical_prov,
                    biometric_p256_uncompressed: bio_uncompressed,
                    root_p256_uncompressed: Some(root_uncompressed),
                    root_spki_sha256: root_spki_sha,
                    chain_serials_hex: chain_serials,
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
                    let der = hex::decode(hex_cert.trim())
                        .map_err(|e| format!("invalid hex in x509_chain_der_hex[{idx}]: {e}"))?;
                    chain_der.push(der);
                }
                let (chain, anchor) = verify_x509_chain_against_policy(&chain_der, policy)?;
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

                let candidate_platforms: &[&str] = if plat_lower == "seeker" {
                    &["android", "seeker"]
                } else {
                    &["android"]
                };
                let mut challenge_matched = false;
                for &cand_plat in candidate_platforms {
                    if let Some(ref nonce_hex) = clean_nonce {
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
                    }
                    for cand_bio in [self.biometric_pubkey_hex.as_str(), canonical_bio_hex.as_str()]
                    {
                        let tx = build_platform_biometric_attestation_transcript(
                            device_id,
                            cand_plat,
                            cand_bio,
                            clean_nonce.as_deref(),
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
                        "Android KeyDescription attestationChallenge does not match canonical biometric attestation transcript"
                            .to_string(),
                    );
                }

                let root_p256 = match anchor.public_key {
                    X509SubjectPublicKey::EcP256(pk) => Some(pk),
                    _ => None,
                };
                let mut serials: Vec<String> = chain
                    .iter()
                    .map(|c| c.serial_hex_normalized.clone())
                    .collect();
                if !serials.contains(&anchor.serial_hex_normalized) {
                    serials.push(anchor.serial_hex_normalized.clone());
                }
                Ok(VerifiedPlatformAttestation {
                    attestation_format: ATTESTATION_FORMAT_ANDROID_KEY_X509_V1,
                    canonical_provenance: canonical_prov,
                    biometric_p256_uncompressed: bio_uncompressed,
                    root_p256_uncompressed: root_p256,
                    root_spki_sha256: sha256_bytes(&anchor.spki_raw),
                    chain_serials_hex: serials,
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
                if let Some(ref expected_rp) = policy.expected_apple_rp_id_hash {
                    if !ct_eq(rp_id_hash, expected_rp) {
                        return Err(
                            "Apple App Attest authData rpIdHash mismatches expected bundle/app ID hash"
                                .to_string(),
                        );
                    }
                }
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
                if (parsed_cbor.auth_data[32] & 0x40) != 0 {
                    if parsed_cbor.auth_data.len() < 87 {
                        return Err(
                            "Apple App Attest authData AT flag set but length < 87 bytes"
                                .to_string(),
                        );
                    }
                    let aaguid = &parsed_cbor.auth_data[37..53];
                    if !ct_eq(aaguid, b"appattest\0\0\0\0\0\0\0")
                        && !ct_eq(aaguid, b"appattestdevelop")
                    {
                        return Err(
                            "Apple App Attest authData AAGUID rejected (expected 'appattest' or 'appattestdevelop')"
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
                }

                let cd_json: Value = serde_json::from_str(client_data_raw)
                    .map_err(|e| format!("invalid app_attest_client_data_json: {e}"))?;
                if cd_json.get("simulator").and_then(Value::as_bool) == Some(true)
                    || cd_json
                        .get("environment")
                        .and_then(Value::as_str)
                        .is_some_and(|s| s.eq_ignore_ascii_case("simulator"))
                {
                    return Err(
                        "simulator environment rejected in App Attest clientData".to_string()
                    );
                }
                let cd_dev = cd_json
                    .get("device_id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("");
                if cd_dev != device_id.trim() {
                    return Err("Apple App Attest clientData device_id mismatch".to_string());
                }
                let cd_plat = cd_json
                    .get("platform")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("");
                if !cd_plat.eq_ignore_ascii_case("ios") {
                    return Err("Apple App Attest clientData platform must be 'ios'".to_string());
                }
                let cd_bio = cd_json
                    .get("biometric_pubkey_hex")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        "Apple App Attest clientData missing biometric_pubkey_hex".to_string()
                    })?;
                let cd_bio_bytes = hex::decode(cd_bio.trim())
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
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        "Apple App Attest clientData missing challenge_nonce_hex".to_string()
                    })?;
                let cd_nonce_bytes = hex::decode(cd_nonce_raw.trim()).map_err(|_| {
                    "Apple App Attest clientData challenge_nonce_hex must be valid hex".to_string()
                })?;
                if !(8..=64).contains(&cd_nonce_bytes.len()) {
                    return Err(
                        "Apple App Attest clientData challenge_nonce_hex must be 8..=64 bytes"
                            .to_string(),
                    );
                }
                if let Some(ref top_nonce_hex) = clean_nonce {
                    let cd_nonce_norm = hex::encode(&cd_nonce_bytes);
                    if !ct_eq(cd_nonce_norm.as_bytes(), top_nonce_hex.as_bytes()) {
                        return Err(
                            "Apple App Attest clientData challenge_nonce_hex mismatches challenge_nonce_hex"
                                .to_string(),
                        );
                    }
                }

                let (chain, anchor) =
                    verify_x509_chain_against_policy(&parsed_cbor.x5c_certs_der, policy)?;
                let cred_cert = &chain[0];
                let X509SubjectPublicKey::EcP256(cred_p256) = cred_cert.public_key else {
                    return Err(
                        "Apple App Attest credCert SPKI must be a NIST P-256 public key"
                            .to_string(),
                    );
                };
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
                let mut serials: Vec<String> = chain
                    .iter()
                    .map(|c| c.serial_hex_normalized.clone())
                    .collect();
                if !serials.contains(&anchor.serial_hex_normalized) {
                    serials.push(anchor.serial_hex_normalized.clone());
                }
                Ok(VerifiedPlatformAttestation {
                    attestation_format: ATTESTATION_FORMAT_APPLE_APP_ATTEST_CBOR_V1,
                    canonical_provenance: canonical_prov,
                    biometric_p256_uncompressed: bio_uncompressed,
                    root_p256_uncompressed: root_p256,
                    root_spki_sha256: sha256_bytes(&anchor.spki_raw),
                    chain_serials_hex: serials,
                })
            }
            other => Err(format!(
                "unsupported biometric attestation_format '{other}' (expected '{ATTESTATION_FORMAT_P256_ROOT_TRANSCRIPT_V1}', '{ATTESTATION_FORMAT_ANDROID_KEY_X509_V1}', or '{ATTESTATION_FORMAT_APPLE_APP_ATTEST_CBOR_V1}')"
            )),
        }
    }

    /// Cryptographically verify this attestation envelope for `(device_id, platform)`,
    /// returning `(normalized_bio_p256_65b, root_p256_or_spki_tag_65b, canonical_provenance)`.
    pub fn verify_for_device(
        &self,
        device_id: &str,
        platform: &str,
    ) -> Result<([u8; 65], [u8; 65], &'static str), String> {
        let empty_revoked = BTreeSet::new();
        let policy = AttestationVerificationPolicy {
            now_unix_secs: (now_unix_ms() / 1000) as i64,
            trusted_roots_p256: &[],
            trusted_roots_spki_sha256: &[],
            trusted_root_certs_der: &[],
            require_enrolled_root: false,
            revoked_serials: &empty_revoked,
            expected_apple_rp_id_hash: None,
        };
        let verified = self.verify_for_device_with_policy(device_id, platform, &policy)?;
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
        Ok((
            verified.biometric_p256_uncompressed,
            root_repr,
            verified.canonical_provenance,
        ))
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

const fn default_pairing_generation_one() -> u64 {
    1
}

/// Alias for [`PairedDevice`] matching the `PairedDeviceRecord` nomenclature.
pub type PairedDeviceRecord = PairedDevice;

/// Metadata and pinned Ed25519 identity for a paired mobile device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairedDevice {
    /// Validated mobile device identifier (`[a-zA-Z0-9][a-zA-Z0-9._-]{1,63}`).
    pub device_id: String,
    /// Sanitized human-readable device name.
    pub device_name: String,
    /// Mobile OS / hardware platform label (e.g. `"ios"`, `"android"`, `"seeker"`).
    pub platform: String,
    /// Monotonic pairing generation bumped whenever a device pairs, re-pairs, or is revoked (`P0 #2`).
    #[serde(default = "default_pairing_generation_one")]
    pub pairing_generation: u64,
    /// True when this device record has been revoked (`P0 #2`).
    #[serde(default)]
    pub revoked: bool,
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
    /// Verified platform attestation format (`"p256_root_transcript_v1"`, `"android_key_attestation_x509_v1"`, or `"apple_app_attest_cbor_v1"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub biometric_attestation_format: Option<String>,
    /// Verified platform attestation root P-256 public key hex that signed this device's biometric key (when P-256 root).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub biometric_attestation_root_hex: Option<String>,
    /// Verified platform attestation root `SHA-256(SubjectPublicKeyInfo DER)` hex (`64` chars).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub biometric_attestation_root_spki_sha256_hex: Option<String>,
    /// Verified X.509 certificate chain serial numbers (normalized lowercase hex, leaf..root) captured at pairing time (`P1 #7c`).
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        alias = "attestation_chain_serials"
    )]
    pub biometric_attestation_chain_serials_hex: Vec<String>,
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
    /// Cancelled locally (e.g. local CLI/TUI answered first or agent task cancelled).
    Cancelled,
}

/// Explicit TOCTOU verification scope executed at decision time (`P1 #7b`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalToctouMode {
    /// Multi-target or single-file `O_NOFOLLOW` workspace file baseline verification ran and passed.
    WorkspaceFiles,
    /// Live closure / shell workspace baseline revalidator ran and passed.
    Closure,
    /// No TOCTOU revalidator ran or verification failed.
    #[default]
    None,
}

impl ApprovalToctouMode {
    /// Canonical wire string (`"workspace_files"`, `"closure"`, or `"none"`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::WorkspaceFiles => "workspace_files",
            Self::Closure => "closure",
            Self::None => "none",
        }
    }

    /// Evaluate `(toctou_mode, toctou_verified, workspace_toctou_verified, closure_toctou_verified)`
    /// from the live decision-time TOCTOU revalidator outcomes (`P1 #7b`).
    ///
    /// `toctou_verified` is `true` when and only when a real TOCTOU revalidator
    /// (`workspace_files` OR `closure`) ran and verified clean, and `false` when mode is `"none"`
    /// or verification failed.
    pub const fn evaluate(
        workspace_verified: bool,
        closure_verified: bool,
    ) -> (Self, bool, bool, bool) {
        if workspace_verified {
            (Self::WorkspaceFiles, true, true, closure_verified)
        } else if closure_verified {
            (Self::Closure, true, false, true)
        } else {
            (Self::None, false, false, false)
        }
    }
}

/// Cryptographically verified resolution record attached to a decided approval card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifiedApprovalResolution {
    /// Verified decision (`Deny` or `Once`).
    pub decision: ApprovalDecision,
    /// Paired `device_id` whose pinned transport and biometric Ed25519/P-256 keys signed the decision.
    pub decided_by_device_id: String,
    /// Pairing generation of `decided_by_device_id` when the decision committed (`P1 #7b`).
    #[serde(default)]
    pub decided_by_pairing_generation: u64,
    /// Lowercase hex of the paired device's transport Ed25519 key when the decision committed (`P1 #7b`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub decided_by_ed25519_public_key_hex: String,
    /// Hardware biometric modality cryptographically attested by `biometric_assertion_sig_hex`.
    pub biometric_modality: String,
    /// Lowercase hex of the dedicated hardware-biometric public key.
    pub biometric_public_key_hex: String,
    /// Server-issued challenge nonce signed by the hardware-biometric key.
    pub biometric_challenge_nonce: String,
    /// Lowercase hex of the verified hardware-biometric signature.
    pub biometric_assertion_sig_hex: String,
    /// Client timestamp (ms) bound into the verified transport and biometric signatures.
    #[serde(default)]
    pub client_timestamp_ms: u64,
    /// Authoritative server commit timestamp (ms) captured under the final commit lock (`P0 #3`).
    #[serde(default)]
    pub server_commit_timestamp_ms: u64,
    /// Authoritative server commit timestamp (ms) when the decision committed (`== server_commit_timestamp_ms`).
    pub decided_at_ms: u64,
    /// Exact `SHA-256` payload digest re-computed live at decision time against TOCTOU mutation.
    pub payload_sha256: String,
    /// Explicit TOCTOU verification scope (`"workspace_files"`, `"closure"`, or `"none"`, `P1 #7b`).
    #[serde(default)]
    pub toctou_mode: ApprovalToctouMode,
    /// True iff a real TOCTOU revalidator (`workspace_files` OR `closure`) ran and verified clean (`P1 #7b`).
    pub toctou_verified: bool,
    /// True ONLY when a `WorkspaceFileRevalidator` re-read all workspace target files via `O_NOFOLLOW` under the decision lock (`P1 #7b`).
    #[serde(default)]
    pub workspace_toctou_verified: bool,
    /// True when a live payload closure / shell revalidator verified the payload digest at decision time.
    #[serde(default)]
    pub closure_toctou_verified: bool,
    /// True when the enrolled biometric signature over the server challenge nonce verified.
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
    /// Optional lowercase 64-char `SHA-256` of the canonical JSON tool arguments (`P0 #3`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canonical_args_sha256: Option<String>,
    /// Optional workspace root path associated with this staged approval card (`P0 #3`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_path: Option<String>,
    /// Configured TOCTOU verification mode (`"workspace_files"`, `"closure"`, or `"none"`, `P1 #7b`).
    #[serde(default)]
    pub toctou_mode: ApprovalToctouMode,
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
type PreDispatchRevalidatorFn = Arc<dyn Fn() -> Result<(), String> + Send + Sync>;

fn workspace_approval_dispatch_locks_registry(
) -> &'static Mutex<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>> {
    static LOCKS: std::sync::OnceLock<Mutex<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>>> =
        std::sync::OnceLock::new();
    LOCKS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Return the exclusive per-workspace async mutex serializing remote approval `/decide` commits
/// against pre-dispatch execution-time TOCTOU revalidation and approved tool spawn (`P1 #7a`).
pub fn workspace_approval_dispatch_mutex(workspace_root: &Path) -> Arc<tokio::sync::Mutex<()>> {
    let key = normalize_workspace_registry_key(workspace_root);
    let mut guard = workspace_approval_dispatch_locks_registry()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    Arc::clone(
        guard
            .entry(key)
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))),
    )
}

#[derive(Clone)]
struct CommittedApprovalLease {
    approval_id: String,
    tool_name: String,
    canonical_args_sha256: String,
    workspace_root: PathBuf,
    decided_by_device_id: String,
    decided_by_pairing_generation: u64,
    revalidator: PreDispatchRevalidatorFn,
    expires_at_ms: u64,
    armed_for_dispatch: bool,
}

/// Single-use execution-time TOCTOU lease minted when a remote approval commits `Once` (`P1 #7a`).
///
/// Immediately before executing the approved tool call in `tool_dispatch`, the dispatcher acquires
/// [`Self::acquire_workspace_lock`] and runs [`Self::verify_before_execution`] so any file or
/// directory modified or swapped with a symlink between mobile `/decide` and subprocess spawn fails closed.
pub struct ApprovedExecutionLease {
    hub: Arc<DeviceMeshHub>,
    lease: CommittedApprovalLease,
}

impl ApprovedExecutionLease {
    /// Return the originating `approval_id`.
    pub fn approval_id(&self) -> &str {
        &self.lease.approval_id
    }

    /// Acquire the exclusive per-workspace commit-to-dispatch lock held across pre-dispatch recheck and execution.
    pub async fn acquire_workspace_lock(&self) -> tokio::sync::OwnedMutexGuard<()> {
        workspace_approval_dispatch_mutex(&self.lease.workspace_root)
            .lock_owned()
            .await
    }

    /// Re-verify live device attestation trust AND live `O_NOFOLLOW` target/workspace baseline immediately before execution.
    pub fn verify_before_execution(
        &self,
        tool_name: &str,
        args: &Value,
        workspace_root: &Path,
    ) -> Result<(), String> {
        let now_ms = now_unix_ms();
        if now_ms > self.lease.expires_at_ms {
            self.hub.note_toctou_block();
            return Err(format!(
                "approved execution lease for '{}' ({}) expired before tool dispatch",
                tool_name.trim(),
                self.lease.approval_id
            ));
        }
        if tool_name.trim() != self.lease.tool_name {
            self.hub.note_toctou_block();
            return Err(format!(
                "approved execution lease tool mismatch: approved '{}', dispatching '{}'",
                self.lease.tool_name,
                tool_name.trim()
            ));
        }
        let live_args_sha = sha256_hex(&canonicalize_json_bytes(args));
        if !ct_eq(
            live_args_sha.as_bytes(),
            self.lease.canonical_args_sha256.as_bytes(),
        ) {
            self.hub.note_toctou_block();
            return Err(
                "approved execution lease canonical arguments SHA-256 drifted before dispatch"
                    .to_string(),
            );
        }
        let live_canon_root = match resolve_workspace_root_nofollow(workspace_root) {
            Ok(r) => r,
            Err(e) => {
                self.hub.note_toctou_block();
                return Err(format!("pre-dispatch workspace_root check failed: {e}"));
            }
        };
        if live_canon_root != self.lease.workspace_root {
            self.hub.note_toctou_block();
            return Err(format!(
                "pre-dispatch workspace_root '{}' diverged from approved root '{}'",
                live_canon_root.display(),
                self.lease.workspace_root.display()
            ));
        }

        {
            let mut guard = self
                .hub
                .state
                .lock()
                .map_err(|_| "mesh state lock poisoned".to_string())?;
            let _ = revoke_invalidated_attested_devices_locked(&self.hub.project_root, &mut guard);
            let Some(dev) = guard.paired_devices.get(&self.lease.decided_by_device_id) else {
                guard.toctou_blocks = guard.toctou_blocks.saturating_add(1);
                return Err(
                    "approving paired device was revoked or invalidated before tool dispatch"
                        .to_string(),
                );
            };
            if dev.revoked
                || dev.pairing_generation != self.lease.decided_by_pairing_generation
                || !paired_device_satisfies_live_attestation_trust(&guard, dev)
            {
                guard.toctou_blocks = guard.toctou_blocks.saturating_add(1);
                return Err(
                    "approving paired device pairing_generation or attestation trust invalidated before tool dispatch"
                        .to_string(),
                );
            }
        }

        if let Err(err) = (self.lease.revalidator)() {
            self.hub.note_toctou_block();
            return Err(format!(
                "pre-dispatch execution-time TOCTOU revalidation failed: {err}"
            ));
        }
        Ok(())
    }
}

/// Deterministic baseline state captured via `O_NOFOLLOW` for a workspace write target (`P0 #3`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkspaceTargetBaseline {
    /// Target existed as a regular single-link (`nlink == 1`) non-symlink file with this `SHA-256`.
    Present { sha256_hex: String },
    /// Target was absent (`ErrorKind::NotFound`) under a non-symlink existing ancestor inside `workspace_root`.
    Absent,
}

/// Resolved target path paired with its staging-time [`WorkspaceTargetBaseline`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceTargetEntry {
    /// Resolved target path strictly inside the canonical `workspace_root`.
    pub path: PathBuf,
    /// Baseline presence / `SHA-256` state captured at staging time.
    pub baseline: WorkspaceTargetBaseline,
}

#[derive(Clone)]
enum WorkspaceRevalidatorMode {
    /// Single-file byte-concatenation mode matching [`read_regular_workspace_payload`].
    LegacySinglePayload { target_file: PathBuf },
    /// Multi-target structured baseline mode enforcing `workspace_root` containment, no-symlink
    /// ancestors, `O_NOFOLLOW` regular-file re-hashing for `Present`, and `NotFound` for `Absent`.
    MultiTarget {
        workspace_root: PathBuf,
        targets: Vec<WorkspaceTargetEntry>,
    },
}

#[derive(Clone)]
struct WorkspaceFileRevalidator {
    mode: WorkspaceRevalidatorMode,
    canonical_args: Vec<u8>,
    expected_canonical_args_sha256: String,
}

/// Request parameters for originating an end-to-end tool approval card from [`crate::agent::Agent`] (`P0 #3`).
#[derive(Debug, Clone)]
pub struct AgentToolApprovalRequest<'a> {
    /// Tool name awaiting confirmation (e.g. `"file_multi_edit"`, `"patch_apply"`, `"shell_exec"`).
    pub tool_name: &'a str,
    /// Short bracketed risk label (e.g. `"[writes workspace]"`, `"[runs command]"`).
    pub risk_label: &'a str,
    /// One-line summary of the tool invocation.
    pub summary: &'a str,
    /// Full or bounded diff / argument preview (redacted via `redact_secrets` before staging).
    pub diff_preview: &'a str,
    /// Parsed JSON tool arguments.
    pub args: &'a Value,
    /// Agent workspace root directory against which relative target paths resolve.
    pub workspace_root: &'a Path,
    /// Optional confirmation timeout bounding card TTL.
    pub ttl: Option<Duration>,
}

/// Terminal outcome of awaiting a [`StagedAgentApproval`] (`P0 #3`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StagedApprovalWaitOutcome {
    /// Settled by a verified hardware-biometric `POST /api/mesh/approvals/:id/decide` request.
    Decided {
        answer: PermissionAnswer,
        resolution: Option<Box<VerifiedApprovalResolution>>,
    },
    /// Confirmation timeout or card TTL elapsed without a remote decision.
    TimedOut,
    /// Agent cancellation token tripped or waiter channel closed before decision.
    Cancelled,
}

/// RAII handle for an agent-originated [`PendingApprovalCard`] on [`DeviceMeshHub`] (`P0 #3`).
///
/// Dropping an unsettled [`StagedAgentApproval`] (for example when a local TUI or CLI operator
/// answers first in `tokio::select!`, or the agent task aborts) automatically transitions the
/// pending mesh card to [`ApprovalCardStatus::Cancelled`] and removes its waiter and revalidators.
pub struct StagedAgentApproval {
    hub: Arc<DeviceMeshHub>,
    card: PendingApprovalCard,
    rx: Option<oneshot::Receiver<PermissionAnswer>>,
    settled: bool,
}

impl StagedAgentApproval {
    /// Inspect the staged [`PendingApprovalCard`].
    pub fn card(&self) -> &PendingApprovalCard {
        &self.card
    }

    /// Return the staged card's `approval_id`.
    pub fn approval_id(&self) -> &str {
        &self.card.approval_id
    }

    /// Arm the committed single-use [`ApprovedExecutionLease`] for pre-dispatch verification in `tool_dispatch` (`P1 #7a`).
    pub fn arm_execution_lease_for_dispatch(&self) {
        self.hub
            .arm_committed_execution_lease(&self.card.approval_id);
    }

    /// Explicitly cancel this staged approval card if not yet settled.
    pub fn cancel(mut self) {
        self.settled = true;
        self.rx = None;
        let _ = self.hub.cancel_staged_approval(&self.card.approval_id);
    }

    /// Cancel-safe wait for a verified biometric decision, `cancel_token`, or `timeout` / card expiry.
    pub async fn wait_for_resolution(
        &mut self,
        cancel_token: &std::sync::atomic::AtomicBool,
        timeout: Option<Duration>,
    ) -> StagedApprovalWaitOutcome {
        use std::sync::atomic::Ordering;

        if cancel_token.load(Ordering::Relaxed) {
            self.settled = true;
            self.rx = None;
            let _ = self.hub.cancel_staged_approval(&self.card.approval_id);
            return StagedApprovalWaitOutcome::Cancelled;
        }
        if self.rx.is_none() {
            return StagedApprovalWaitOutcome::Cancelled;
        }

        let card_ttl_rem =
            Duration::from_millis(self.card.expires_at_ms.saturating_sub(now_unix_ms()));
        let effective_wait = match timeout {
            Some(limit) => limit.min(card_ttl_rem),
            None => card_ttl_rem,
        };
        let deadline = tokio::time::Instant::now() + effective_wait;
        let mut poll_tick = tokio::time::interval(Duration::from_millis(25));
        poll_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

        loop {
            let Some(rx_ref) = self.rx.as_mut() else {
                return StagedApprovalWaitOutcome::Cancelled;
            };
            tokio::select! {
                biased;
                res = rx_ref => {
                    self.settled = true;
                    self.rx = None;
                    return match res {
                        Ok(answer) => {
                            let resolution = self
                                .hub
                                .get_approval_card(&self.card.approval_id)
                                .and_then(|c| c.resolution)
                                .map(Box::new);
                            StagedApprovalWaitOutcome::Decided { answer, resolution }
                        }
                        Err(_) => {
                            let status = self
                                .hub
                                .get_approval_card(&self.card.approval_id)
                                .map(|c| c.status);
                            if status == Some(ApprovalCardStatus::Expired) {
                                StagedApprovalWaitOutcome::TimedOut
                            } else {
                                StagedApprovalWaitOutcome::Cancelled
                            }
                        }
                    };
                }
                _ = tokio::time::sleep_until(deadline) => {
                    self.settled = true;
                    self.rx = None;
                    let _ = self.hub.sweep_expired_approvals(now_unix_ms());
                    let _ = self.hub.cancel_staged_approval(&self.card.approval_id);
                    return StagedApprovalWaitOutcome::TimedOut;
                }
                _ = poll_tick.tick() => {
                    if cancel_token.load(Ordering::Relaxed) {
                        self.settled = true;
                        self.rx = None;
                        let _ = self.hub.cancel_staged_approval(&self.card.approval_id);
                        return StagedApprovalWaitOutcome::Cancelled;
                    }
                    let now = now_unix_ms();
                    if now >= self.card.expires_at_ms {
                        self.settled = true;
                        self.rx = None;
                        let _ = self.hub.sweep_expired_approvals(now);
                        return StagedApprovalWaitOutcome::TimedOut;
                    }
                }
            }
        }
    }
}

impl Drop for StagedAgentApproval {
    fn drop(&mut self) {
        if !self.settled {
            let _ = self.hub.cancel_staged_approval(&self.card.approval_id);
        }
    }
}

/// Return `true` when `tool_name` is a structured workspace file-mutating tool requiring
/// live `O_NOFOLLOW` `WorkspaceFileRevalidator` protection (`P0 #3`, `AGENTS.md` Rule 5).
pub fn is_workspace_file_write_tool(tool_name: &str) -> bool {
    matches!(
        tool_name.trim(),
        "file_write"
            | "file_edit"
            | "file_delete"
            | "file_fim_edit"
            | "file_multi_edit"
            | "patch_apply"
            | "knowledge_export"
    )
}

/// Return `true` when an approval card requires a live `O_NOFOLLOW` `WorkspaceFileRevalidator`.
pub fn card_requires_workspace_file_toctou(tool_name: &str, _risk_label: &str) -> bool {
    is_workspace_file_write_tool(tool_name)
}

/// Return `true` when `tool_name` executes a shell command requiring shell target & workspace
/// snapshot baseline extraction and pre-dispatch execution lease revalidation (`P1 #7a`).
pub fn is_shell_execution_tool(tool_name: &str) -> bool {
    matches!(tool_name.trim(), "shell_exec" | "pty_shell" | "bash" | "sh")
}

/// Serialize a JSON [`Value`] into deterministic canonical UTF-8 bytes with sorted object keys.
pub fn canonicalize_json_bytes(value: &Value) -> Vec<u8> {
    fn sort_value(v: &Value) -> Value {
        match v {
            Value::Object(map) => {
                let mut sorted = BTreeMap::new();
                for (k, val) in map {
                    sorted.insert(k.clone(), sort_value(val));
                }
                let mut out = serde_json::Map::with_capacity(sorted.len());
                for (k, val) in sorted {
                    out.insert(k, val);
                }
                Value::Object(out)
            }
            Value::Array(arr) => Value::Array(arr.iter().map(sort_value).collect()),
            other => other.clone(),
        }
    }
    serde_json::to_vec(&sort_value(value)).unwrap_or_default()
}

fn resolve_workspace_root_nofollow(workspace_root: &Path) -> Result<PathBuf, String> {
    if workspace_root.as_os_str().is_empty() {
        return Err("workspace_root must not be empty".to_string());
    }
    validate_no_symlink_ancestors(workspace_root)
        .map_err(|e| format!("unsafe workspace_root '{}': {e}", workspace_root.display()))?;
    let meta = fs::symlink_metadata(workspace_root).map_err(|e| {
        format!(
            "failed stating workspace_root '{}': {e}",
            workspace_root.display()
        )
    })?;
    if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
        return Err(format!(
            "refusing symlinked or non-directory workspace_root '{}'",
            workspace_root.display()
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let _dir_fd = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(workspace_root)
            .map_err(|e| {
                format!(
                    "failed opening workspace_root '{}' with O_NOFOLLOW: {e}",
                    workspace_root.display()
                )
            })?;
    }
    let canon = fs::canonicalize(workspace_root).map_err(|e| {
        format!(
            "failed canonicalizing workspace_root '{}': {e}",
            workspace_root.display()
        )
    })?;
    validate_no_symlink_ancestors(&canon)
        .map_err(|e| format!("unsafe canonical workspace_root '{}': {e}", canon.display()))?;
    Ok(canon)
}

fn strip_workspace_prefix_for_macos<'a>(
    raw_abs: &'a Path,
    workspace_root: &Path,
    canon_root: &Path,
) -> Option<&'a Path> {
    if let Ok(rel) = raw_abs.strip_prefix(canon_root) {
        return Some(rel);
    }
    if let Ok(rel) = raw_abs.strip_prefix(workspace_root) {
        return Some(rel);
    }
    #[cfg(target_os = "macos")]
    {
        for (short, private_full) in [("/var", "/private/var"), ("/tmp", "/private/tmp")] {
            if is_macos_system_root_symlink(Path::new(short)) {
                if let (Ok(raw_tail), Ok(root_tail)) = (
                    raw_abs.strip_prefix(short),
                    canon_root.strip_prefix(private_full),
                ) {
                    if let Ok(rel) = raw_tail.strip_prefix(root_tail) {
                        return Some(rel);
                    }
                }
            }
        }
    }
    None
}

fn resolve_workspace_target_nofollow(
    workspace_root: &Path,
    canon_root: &Path,
    raw_target: &Path,
) -> Result<PathBuf, String> {
    use std::path::Component;

    let raw_str = raw_target.to_string_lossy();
    if raw_str.trim().is_empty() || raw_str.contains('\0') {
        return Err("workspace target path is empty or contains NUL".to_string());
    }
    if raw_target
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err(format!(
            "refusing parent-dir ('..') traversal in target path '{}'",
            raw_target.display()
        ));
    }

    let rel_source = if raw_target.is_absolute() {
        strip_workspace_prefix_for_macos(raw_target, workspace_root, canon_root).ok_or_else(
            || {
                format!(
                    "target path '{}' escapes workspace_root '{}'",
                    raw_target.display(),
                    canon_root.display()
                )
            },
        )?
    } else {
        raw_target
    };

    let mut normal_parts = Vec::new();
    for comp in rel_source.components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(seg) => {
                if seg.is_empty() {
                    return Err(format!(
                        "invalid empty component in target path '{}'",
                        raw_target.display()
                    ));
                }
                normal_parts.push(seg.to_os_string());
            }
            _ => {
                return Err(format!(
                    "disallowed component in target path '{}'",
                    raw_target.display()
                ));
            }
        }
    }
    if normal_parts.is_empty() {
        return Err(format!(
            "target path '{}' resolves to workspace directory root, not a file",
            raw_target.display()
        ));
    }

    let mut cur = canon_root.to_path_buf();
    let mut deepest_existing_dir = canon_root.to_path_buf();
    let mut missing_ancestor = false;
    for seg in &normal_parts[..normal_parts.len() - 1] {
        cur.push(seg);
        if !missing_ancestor {
            match fs::symlink_metadata(&cur) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() {
                        return Err(format!(
                            "refusing symlink ancestor '{}' inside workspace_root",
                            cur.display()
                        ));
                    }
                    if !meta.file_type().is_dir() {
                        return Err(format!(
                            "refusing non-directory ancestor '{}' for target '{}'",
                            cur.display(),
                            raw_target.display()
                        ));
                    }
                    deepest_existing_dir = cur.clone();
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    missing_ancestor = true;
                }
                Err(e) => {
                    return Err(format!(
                        "failed stating ancestor '{}' for target '{}': {e}",
                        cur.display(),
                        raw_target.display()
                    ));
                }
            }
        }
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let _dir_fd = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(&deepest_existing_dir)
            .map_err(|e| {
                format!(
                    "failed opening ancestor directory '{}' with O_NOFOLLOW: {e}",
                    deepest_existing_dir.display()
                )
            })?;
    }

    cur.push(normal_parts.last().expect("non-empty normal_parts"));
    Ok(cur)
}

fn inspect_workspace_target_baseline_nofollow(
    canon_root: &Path,
    target_path: &Path,
) -> Result<WorkspaceTargetBaseline, String> {
    let verified_path = resolve_workspace_target_nofollow(canon_root, canon_root, target_path)?;
    if verified_path != target_path {
        return Err(format!(
            "target path '{}' normalized inconsistently against '{}'",
            target_path.display(),
            canon_root.display()
        ));
    }
    match fs::symlink_metadata(&verified_path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(format!(
                    "workspace_file_mutated_since_staged: refusing symlink target '{}'",
                    verified_path.display()
                ));
            }
            if !meta.file_type().is_file() {
                return Err(format!(
                    "workspace_file_mutated_since_staged: refusing non-regular target '{}'",
                    verified_path.display()
                ));
            }
            let bytes = crate::tools::file::read_regular_single_link_bytes_capped(
                &verified_path,
                64 * 1024 * 1024,
            )
            .map_err(|e| {
                format!(
                    "workspace_file_mutated_since_staged: failed reading regular single-link target '{}': {e}",
                    verified_path.display()
                )
            })?;
            Ok(WorkspaceTargetBaseline::Present {
                sha256_hex: sha256_hex(&bytes),
            })
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(WorkspaceTargetBaseline::Absent),
        Err(e) => Err(format!(
            "failed inspecting workspace target '{}': {e}",
            verified_path.display()
        )),
    }
}

/// Baseline state captured via `O_NOFOLLOW` for an explicit shell operand or redirection target (`P1 #7a`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellTargetBaseline {
    /// Target existed as a regular single-link (`nlink == 1`) non-symlink file with this `SHA-256`.
    RegularFile { sha256_hex: String },
    /// Target existed as a non-symlink directory with this deterministic entry metadata digest.
    Directory { entries_sha256_hex: String },
    /// Target did not exist (`ErrorKind::NotFound`) under non-symlink existing ancestors.
    Absent,
}

/// Resolved shell target path paired with its staging-time [`ShellTargetBaseline`] (`P1 #7a`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellTargetEntry {
    pub path: PathBuf,
    pub baseline: ShellTargetBaseline,
}

/// Non-followed directory listing digest captured for top-level / targeted workspace directories (`P1 #7a`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellDirectorySnapshot {
    pub dir_path: PathBuf,
    pub skip_dot_selfware: bool,
    pub entries_sha256_hex: String,
}

/// Complete shell workspace & target baseline snapshot captured at approval staging time (`P1 #7a`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellWorkspaceSnapshot {
    pub workspace_root: PathBuf,
    pub effective_cwd: PathBuf,
    pub targets: Vec<ShellTargetEntry>,
    pub directories: Vec<ShellDirectorySnapshot>,
}

fn snapshot_directory_entries_nofollow(
    canon_root: &Path,
    dir: &Path,
    skip_dot_selfware: bool,
) -> Result<String, String> {
    if !dir.starts_with(canon_root) {
        return Err(format!(
            "shell directory snapshot '{}' escapes workspace_root '{}'",
            dir.display(),
            canon_root.display()
        ));
    }
    validate_no_symlink_ancestors(dir).map_err(|e| {
        format!(
            "workspace_file_mutated_since_staged: unsafe directory ancestor on '{}': {e}",
            dir.display()
        )
    })?;
    let meta = fs::symlink_metadata(dir).map_err(|e| {
        format!(
            "workspace_file_mutated_since_staged: failed stating directory '{}': {e}",
            dir.display()
        )
    })?;
    if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
        return Err(format!(
            "workspace_file_mutated_since_staged: directory '{}' became symlink or non-directory",
            dir.display()
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let _dir_fd = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(dir)
            .map_err(|e| {
                format!(
                    "workspace_file_mutated_since_staged: failed opening directory '{}' with O_NOFOLLOW: {e}",
                    dir.display()
                )
            })?;
    }

    let read_dir = fs::read_dir(dir).map_err(|e| {
        format!(
            "workspace_file_mutated_since_staged: failed reading directory '{}': {e}",
            dir.display()
        )
    })?;
    let mut rows: Vec<String> = Vec::new();
    for ent_res in read_dir {
        let ent = ent_res.map_err(|e| {
            format!(
                "workspace_file_mutated_since_staged: directory entry error in '{}': {e}",
                dir.display()
            )
        })?;
        let name_os = ent.file_name();
        let name = name_os.to_string_lossy();
        if skip_dot_selfware && name == ".selfware" {
            continue;
        }
        let child_path = ent.path();
        let cmeta = fs::symlink_metadata(&child_path).map_err(|e| {
            format!(
                "workspace_file_mutated_since_staged: failed stating '{}' in '{}': {e}",
                child_path.display(),
                dir.display()
            )
        })?;
        let ft = cmeta.file_type();
        if ft.is_symlink() {
            let link_dst = fs::read_link(&child_path)
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default();
            rows.push(format!("L:{name}->{link_dst}"));
        } else if ft.is_file() {
            let mtime_ns = cmeta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            #[cfg(unix)]
            let (ino, nlink) = {
                use std::os::unix::fs::MetadataExt;
                (cmeta.ino(), cmeta.nlink())
            };
            #[cfg(not(unix))]
            let (ino, nlink) = (0u64, 1u64);
            rows.push(format!(
                "F:{name}:len={}:ino={ino}:nlink={nlink}:mt={mtime_ns}",
                cmeta.len()
            ));
        } else if ft.is_dir() {
            rows.push(format!("D:{name}"));
        } else {
            rows.push(format!("O:{name}"));
        }
    }
    rows.sort();
    Ok(sha256_hex(rows.join("\n").as_bytes()))
}

fn resolve_shell_target_nofollow(
    workspace_root: &Path,
    canon_root: &Path,
    base_dir: &Path,
    raw_target: &Path,
) -> Result<Option<PathBuf>, String> {
    use std::path::Component;

    let raw_str = raw_target.to_string_lossy();
    let trimmed = raw_str.trim();
    if trimmed.is_empty()
        || trimmed == "-"
        || matches!(
            trimmed,
            "/dev/null"
                | "/dev/zero"
                | "/dev/urandom"
                | "/dev/random"
                | "/dev/stdin"
                | "/dev/stdout"
                | "/dev/stderr"
        )
    {
        return Ok(None);
    }
    if raw_str.contains('\0') {
        return Err("shell target path contains NUL byte".to_string());
    }

    let joined = if raw_target.is_absolute() {
        match strip_workspace_prefix_for_macos(raw_target, workspace_root, canon_root) {
            Some(rel) => canon_root.join(rel),
            None => return Ok(None),
        }
    } else {
        base_dir.join(raw_target)
    };

    let rel_to_root = if let Ok(rel) = joined.strip_prefix(canon_root) {
        rel.to_path_buf()
    } else {
        return Err(format!(
            "refusing shell target path '{}' escaping workspace_root '{}'",
            raw_target.display(),
            canon_root.display()
        ));
    };

    let mut clean_parts: Vec<std::ffi::OsString> = Vec::new();
    for comp in rel_to_root.components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(seg) => {
                if !seg.is_empty() {
                    clean_parts.push(seg.to_os_string());
                }
            }
            Component::ParentDir => {
                if clean_parts.pop().is_none() {
                    return Err(format!(
                        "refusing parent-dir ('..') escape outside workspace_root in shell target '{}'",
                        raw_target.display()
                    ));
                }
            }
            _ => {
                return Err(format!(
                    "disallowed path component in shell target '{}'",
                    raw_target.display()
                ));
            }
        }
    }

    if clean_parts.is_empty() {
        return Ok(Some(canon_root.to_path_buf()));
    }
    if clean_parts[0] == ".selfware" {
        return Err(format!(
            "refusing shell target inside protected mesh state directory '{}'",
            raw_target.display()
        ));
    }

    let mut cur = canon_root.to_path_buf();
    let mut deepest_existing = canon_root.to_path_buf();
    let mut missing_ancestor = false;
    for seg in &clean_parts[..clean_parts.len() - 1] {
        cur.push(seg);
        if !missing_ancestor {
            match fs::symlink_metadata(&cur) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() {
                        return Err(format!(
                            "workspace_file_mutated_since_staged: refusing symlink ancestor '{}' on shell target",
                            cur.display()
                        ));
                    }
                    if !meta.file_type().is_dir() {
                        return Err(format!(
                            "workspace_file_mutated_since_staged: refusing non-directory ancestor '{}' on shell target",
                            cur.display()
                        ));
                    }
                    deepest_existing = cur.clone();
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    missing_ancestor = true;
                }
                Err(e) => {
                    return Err(format!(
                        "failed stating shell target ancestor '{}': {e}",
                        cur.display()
                    ));
                }
            }
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let _dir_fd = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(&deepest_existing)
            .map_err(|e| {
                format!(
                    "failed opening shell target ancestor '{}' with O_NOFOLLOW: {e}",
                    deepest_existing.display()
                )
            })?;
    }
    cur.push(clean_parts.last().expect("non-empty clean_parts"));
    Ok(Some(cur))
}

fn inspect_shell_target_baseline_nofollow(
    canon_root: &Path,
    target_path: &Path,
) -> Result<ShellTargetBaseline, String> {
    if target_path == canon_root {
        let digest = snapshot_directory_entries_nofollow(canon_root, canon_root, true)?;
        return Ok(ShellTargetBaseline::Directory {
            entries_sha256_hex: digest,
        });
    }
    let resolved = resolve_shell_target_nofollow(canon_root, canon_root, canon_root, target_path)?
        .ok_or_else(|| {
            format!(
                "shell target '{}' resolved outside workspace_root",
                target_path.display()
            )
        })?;
    if resolved != target_path {
        return Err(format!(
            "shell target '{}' normalized inconsistently",
            target_path.display()
        ));
    }
    match fs::symlink_metadata(&resolved) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(format!(
                    "workspace_file_mutated_since_staged: refusing symlink shell target '{}'",
                    resolved.display()
                ));
            }
            if meta.file_type().is_dir() {
                let digest = snapshot_directory_entries_nofollow(canon_root, &resolved, false)?;
                return Ok(ShellTargetBaseline::Directory {
                    entries_sha256_hex: digest,
                });
            }
            if !meta.file_type().is_file() {
                return Err(format!(
                    "workspace_file_mutated_since_staged: refusing non-regular shell target '{}'",
                    resolved.display()
                ));
            }
            let bytes = crate::tools::file::read_regular_single_link_bytes_capped(
                &resolved,
                64 * 1024 * 1024,
            )
            .map_err(|e| {
                format!(
                    "workspace_file_mutated_since_staged: failed reading regular single-link shell target '{}': {e}",
                    resolved.display()
                )
            })?;
            Ok(ShellTargetBaseline::RegularFile {
                sha256_hex: sha256_hex(&bytes),
            })
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(ShellTargetBaseline::Absent),
        Err(e) => Err(format!(
            "failed inspecting shell target '{}': {e}",
            resolved.display()
        )),
    }
}

#[derive(Debug, Clone)]
enum ShellToken {
    Word(String),
    Separator,
    Redirect(String),
}

fn lex_shell_command_tokens(cmd: &str) -> Vec<ShellToken> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = cmd.chars().collect();
    let mut i = 0usize;

    while i < chars.len() {
        let ch = chars[i];
        if ch == '\n' || ch == ';' {
            tokens.push(ShellToken::Separator);
            i += 1;
            continue;
        }
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        if ch == '#' {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if matches!(ch, '(' | ')') {
            tokens.push(ShellToken::Separator);
            i += 1;
            continue;
        }
        if ch == '|' {
            tokens.push(ShellToken::Separator);
            i += if i + 1 < chars.len() && (chars[i + 1] == '|' || chars[i + 1] == '&') {
                2
            } else {
                1
            };
            continue;
        }
        if ch == '&' {
            if i + 1 < chars.len() && chars[i + 1] == '>' {
                i += 2;
                if i < chars.len() && chars[i] == '>' {
                    i += 1;
                    tokens.push(ShellToken::Redirect("&>>".to_string()));
                } else {
                    tokens.push(ShellToken::Redirect("&>".to_string()));
                }
                continue;
            }
            tokens.push(ShellToken::Separator);
            i += if i + 1 < chars.len() && chars[i + 1] == '&' {
                2
            } else {
                1
            };
            continue;
        }
        if (ch == '1' || ch == '2')
            && i + 1 < chars.len()
            && (chars[i + 1] == '>' || chars[i + 1] == '<')
        {
            let fd = ch;
            let op = chars[i + 1];
            i += 2;
            if i < chars.len() && chars[i] == op {
                i += 1;
                tokens.push(ShellToken::Redirect(format!("{fd}{op}{op}")));
            } else if op == '>' && i < chars.len() && (chars[i] == '|' || chars[i] == '&') {
                let sub = chars[i];
                i += 1;
                tokens.push(ShellToken::Redirect(format!("{fd}>{sub}")));
            } else {
                tokens.push(ShellToken::Redirect(format!("{fd}{op}")));
            }
            continue;
        }
        if ch == '>' || ch == '<' {
            i += 1;
            if i < chars.len() && chars[i] == ch {
                i += 1;
                if ch == '<' && i < chars.len() && chars[i] == '<' {
                    i += 1;
                    tokens.push(ShellToken::Redirect("<<<".to_string()));
                } else {
                    tokens.push(ShellToken::Redirect(format!("{ch}{ch}")));
                }
            } else if ch == '>' && i < chars.len() && (chars[i] == '|' || chars[i] == '&') {
                let sub = chars[i];
                i += 1;
                tokens.push(ShellToken::Redirect(format!(">{sub}")));
            } else if ch == '<' && i < chars.len() && chars[i] == '>' {
                i += 1;
                tokens.push(ShellToken::Redirect("<>".to_string()));
            } else {
                tokens.push(ShellToken::Redirect(ch.to_string()));
            }
            continue;
        }

        let mut word = String::new();
        while i < chars.len() {
            let c = chars[i];
            if c.is_whitespace() || matches!(c, '\n' | ';' | '|' | '&' | '(' | ')' | '>' | '<') {
                break;
            }
            if c == '\'' {
                i += 1;
                while i < chars.len() && chars[i] != '\'' {
                    word.push(chars[i]);
                    i += 1;
                }
                if i < chars.len() && chars[i] == '\'' {
                    i += 1;
                }
            } else if c == '"' {
                i += 1;
                while i < chars.len() && chars[i] != '"' {
                    if chars[i] == '\\'
                        && i + 1 < chars.len()
                        && matches!(chars[i + 1], '"' | '\\' | '$' | '`')
                    {
                        i += 1;
                    }
                    word.push(chars[i]);
                    i += 1;
                }
                if i < chars.len() && chars[i] == '"' {
                    i += 1;
                }
            } else if c == '\\' && i + 1 < chars.len() {
                i += 1;
                word.push(chars[i]);
                i += 1;
            } else {
                word.push(c);
                i += 1;
            }
        }
        tokens.push(ShellToken::Word(word));
    }
    tokens
}

fn is_shell_env_assignment(word: &str) -> bool {
    let Some((lhs, _)) = word.split_once('=') else {
        return false;
    };
    !lhs.is_empty()
        && lhs.bytes().enumerate().all(|(idx, b)| {
            if idx == 0 {
                b.is_ascii_alphabetic() || b == b'_'
            } else {
                b.is_ascii_alphanumeric() || b == b'_'
            }
        })
}

fn token_contains_shell_expansion(word: &str) -> bool {
    word.contains('$') || word.contains('`') || word.contains('*') || word.contains('?')
}

/// Extract explicit path operands, redirection targets, and workspace file tokens for a shell
/// command, plus capture top-level & targeted directory snapshots via `O_NOFOLLOW` (`P1 #7a`).
pub fn capture_shell_workspace_baseline(
    workspace_root: &Path,
    tool_name: &str,
    args: &Value,
    canonical_args: &[u8],
) -> Result<(PathBuf, ShellWorkspaceSnapshot, Vec<u8>), String> {
    let canon_root = resolve_workspace_root_nofollow(workspace_root)?;
    let mut effective_cwd = canon_root.clone();

    if let Some(obj) = args.as_object() {
        if let Some(raw_cwd) = obj
            .get("cwd")
            .or_else(|| obj.get("workdir"))
            .or_else(|| obj.get("working_dir"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if let Some(resolved_dir) = resolve_shell_target_nofollow(
                workspace_root,
                &canon_root,
                &canon_root,
                Path::new(raw_cwd),
            )? {
                let meta = fs::symlink_metadata(&resolved_dir).map_err(|e| {
                    format!("failed stating shell cwd '{}': {e}", resolved_dir.display())
                })?;
                if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                    return Err(format!(
                        "refusing symlinked or non-directory shell cwd '{}'",
                        resolved_dir.display()
                    ));
                }
                effective_cwd = resolved_dir;
            }
        }
    }

    let command_str = args
        .as_object()
        .and_then(|o| o.get("command").or_else(|| o.get("cmd")))
        .and_then(Value::as_str)
        .unwrap_or("");

    let tokens = lex_shell_command_tokens(command_str);
    let mut explicit_raw_targets: Vec<(PathBuf, String)> = Vec::new();
    let mut ambient_raw_candidates: Vec<(PathBuf, String)> = Vec::new();

    let mut cur_cwd = effective_cwd.clone();
    let mut segments: Vec<Vec<ShellToken>> = Vec::new();
    let mut cur_seg = Vec::new();
    for tok in tokens {
        if matches!(tok, ShellToken::Separator) {
            if !cur_seg.is_empty() {
                segments.push(std::mem::take(&mut cur_seg));
            }
        } else {
            cur_seg.push(tok);
        }
    }
    if !cur_seg.is_empty() {
        segments.push(cur_seg);
    }

    for seg in segments {
        let mut words: Vec<String> = Vec::new();
        let mut idx = 0usize;
        while idx < seg.len() {
            match &seg[idx] {
                ShellToken::Redirect(op) => {
                    if idx + 1 < seg.len() {
                        if let ShellToken::Word(target_w) = &seg[idx + 1] {
                            let is_fd_dup = op.ends_with('&')
                                || target_w.starts_with('&')
                                || op == "<<"
                                || op == "<<<";
                            if !is_fd_dup
                                && !target_w.is_empty()
                                && !token_contains_shell_expansion(target_w)
                            {
                                explicit_raw_targets.push((cur_cwd.clone(), target_w.clone()));
                            }
                            idx += 2;
                            continue;
                        }
                    }
                    idx += 1;
                }
                ShellToken::Word(w) => {
                    words.push(w.clone());
                    idx += 1;
                }
                ShellToken::Separator => {
                    idx += 1;
                }
            }
        }

        let mut cmd_idx = 0usize;
        while cmd_idx < words.len() {
            let w = words[cmd_idx].as_str();
            if is_shell_env_assignment(w)
                || matches!(w, "env" | "nohup" | "time" | "command" | "builtin")
            {
                cmd_idx += 1;
                continue;
            }
            if matches!(w, "timeout" | "nice") {
                cmd_idx = (cmd_idx + 2).min(words.len());
                continue;
            }
            break;
        }
        if cmd_idx >= words.len() {
            continue;
        }

        let prog_base = Path::new(&words[cmd_idx])
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(words[cmd_idx].as_str());
        let args_slice = &words[cmd_idx + 1..];

        if prog_base == "cd" {
            if let Some(dir_arg) = args_slice.first() {
                if !dir_arg.is_empty() && dir_arg != "-" && !token_contains_shell_expansion(dir_arg)
                {
                    if let Ok(Some(next_dir)) = resolve_shell_target_nofollow(
                        workspace_root,
                        &canon_root,
                        &cur_cwd,
                        Path::new(dir_arg),
                    ) {
                        cur_cwd = next_dir;
                        effective_cwd = cur_cwd.clone();
                    }
                }
            }
            continue;
        }

        match prog_base {
            "tee" | "rm" | "unlink" | "shred" | "touch" | "mkdir" | "rmdir" | "mkfifo" => {
                let mut after_ddash = false;
                for a in args_slice {
                    if !after_ddash && a == "--" {
                        after_ddash = true;
                        continue;
                    }
                    if !after_ddash && a.starts_with('-') && a.len() > 1 {
                        continue;
                    }
                    if !token_contains_shell_expansion(a) {
                        explicit_raw_targets.push((cur_cwd.clone(), a.clone()));
                    }
                }
            }
            "mv" | "cp" | "install" | "ln" => {
                let mut after_ddash = false;
                let mut j = 0usize;
                while j < args_slice.len() {
                    let a = &args_slice[j];
                    if !after_ddash && a == "--" {
                        after_ddash = true;
                        j += 1;
                        continue;
                    }
                    if !after_ddash
                        && matches!(a.as_str(), "-t" | "--target-directory" | "-S" | "--suffix")
                    {
                        if matches!(a.as_str(), "-t" | "--target-directory")
                            && j + 1 < args_slice.len()
                        {
                            let d = &args_slice[j + 1];
                            if !token_contains_shell_expansion(d) {
                                explicit_raw_targets.push((cur_cwd.clone(), d.clone()));
                            }
                        }
                        j += 2;
                        continue;
                    }
                    if !after_ddash && a.starts_with('-') && a.len() > 1 {
                        if let Some(d) = a.strip_prefix("--target-directory=") {
                            if !token_contains_shell_expansion(d) {
                                explicit_raw_targets.push((cur_cwd.clone(), d.to_string()));
                            }
                        }
                        j += 1;
                        continue;
                    }
                    if !token_contains_shell_expansion(a) {
                        explicit_raw_targets.push((cur_cwd.clone(), a.clone()));
                    }
                    j += 1;
                }
            }
            "sed" => {
                let mut after_ddash = false;
                let mut saw_explicit_script = false;
                let mut positional: Vec<String> = Vec::new();
                let mut j = 0usize;
                while j < args_slice.len() {
                    let a = &args_slice[j];
                    if !after_ddash && a == "--" {
                        after_ddash = true;
                        j += 1;
                        continue;
                    }
                    if !after_ddash && matches!(a.as_str(), "-e" | "--expression") {
                        saw_explicit_script = true;
                        j += 2;
                        continue;
                    }
                    if !after_ddash && matches!(a.as_str(), "-f" | "--file") {
                        saw_explicit_script = true;
                        if j + 1 < args_slice.len()
                            && !token_contains_shell_expansion(&args_slice[j + 1])
                        {
                            explicit_raw_targets.push((cur_cwd.clone(), args_slice[j + 1].clone()));
                        }
                        j += 2;
                        continue;
                    }
                    if !after_ddash && a == "-i" {
                        if j + 1 < args_slice.len() && args_slice[j + 1].is_empty() {
                            j += 2;
                            continue;
                        }
                        j += 1;
                        continue;
                    }
                    if !after_ddash && a.starts_with('-') && a.len() > 1 {
                        if a.starts_with("--expression=") {
                            saw_explicit_script = true;
                        } else if let Some(sf) = a.strip_prefix("--file=") {
                            saw_explicit_script = true;
                            if !token_contains_shell_expansion(sf) {
                                explicit_raw_targets.push((cur_cwd.clone(), sf.to_string()));
                            }
                        }
                        j += 1;
                        continue;
                    }
                    positional.push(a.clone());
                    j += 1;
                }
                let file_operands = if saw_explicit_script {
                    &positional[..]
                } else if positional.len() > 1 {
                    &positional[1..]
                } else {
                    &[]
                };
                for f in file_operands {
                    if !f.is_empty() && !token_contains_shell_expansion(f) {
                        explicit_raw_targets.push((cur_cwd.clone(), f.clone()));
                    }
                }
            }
            "chmod" | "chown" | "chgrp" => {
                let mut after_ddash = false;
                let mut positional: Vec<String> = Vec::new();
                for a in args_slice {
                    if !after_ddash && a == "--" {
                        after_ddash = true;
                        continue;
                    }
                    if !after_ddash && a.starts_with('-') && a.len() > 1 {
                        if let Some(rf) = a.strip_prefix("--reference=") {
                            if !token_contains_shell_expansion(rf) {
                                explicit_raw_targets.push((cur_cwd.clone(), rf.to_string()));
                            }
                        }
                        continue;
                    }
                    positional.push(a.clone());
                }
                for f in positional.into_iter().skip(1) {
                    if !token_contains_shell_expansion(&f) {
                        explicit_raw_targets.push((cur_cwd.clone(), f));
                    }
                }
            }
            "truncate" => {
                let mut after_ddash = false;
                let mut j = 0usize;
                while j < args_slice.len() {
                    let a = &args_slice[j];
                    if !after_ddash && a == "--" {
                        after_ddash = true;
                        j += 1;
                        continue;
                    }
                    if !after_ddash && matches!(a.as_str(), "-s" | "--size" | "-r" | "--reference")
                    {
                        if matches!(a.as_str(), "-r" | "--reference")
                            && j + 1 < args_slice.len()
                            && !token_contains_shell_expansion(&args_slice[j + 1])
                        {
                            explicit_raw_targets.push((cur_cwd.clone(), args_slice[j + 1].clone()));
                        }
                        j += 2;
                        continue;
                    }
                    if !after_ddash && a.starts_with('-') && a.len() > 1 {
                        if let Some(rf) = a.strip_prefix("--reference=") {
                            if !token_contains_shell_expansion(rf) {
                                explicit_raw_targets.push((cur_cwd.clone(), rf.to_string()));
                            }
                        }
                        j += 1;
                        continue;
                    }
                    if !token_contains_shell_expansion(a) {
                        explicit_raw_targets.push((cur_cwd.clone(), a.clone()));
                    }
                    j += 1;
                }
            }
            "dd" => {
                for a in args_slice {
                    if let Some(p) = a.strip_prefix("of=").or_else(|| a.strip_prefix("if=")) {
                        if !p.is_empty() && !token_contains_shell_expansion(p) {
                            explicit_raw_targets.push((cur_cwd.clone(), p.to_string()));
                        }
                    }
                }
            }
            "patch" => {
                let mut after_ddash = false;
                let mut j = 0usize;
                while j < args_slice.len() {
                    let a = &args_slice[j];
                    if !after_ddash && a == "--" {
                        after_ddash = true;
                        j += 1;
                        continue;
                    }
                    if !after_ddash
                        && matches!(
                            a.as_str(),
                            "-i" | "--input" | "-o" | "--output" | "-r" | "--reject-file"
                        )
                    {
                        if j + 1 < args_slice.len()
                            && !token_contains_shell_expansion(&args_slice[j + 1])
                        {
                            explicit_raw_targets.push((cur_cwd.clone(), args_slice[j + 1].clone()));
                        }
                        j += 2;
                        continue;
                    }
                    if !after_ddash
                        && matches!(
                            a.as_str(),
                            "-p" | "--strip" | "-d" | "--directory" | "-F" | "--fuzz"
                        )
                    {
                        if matches!(a.as_str(), "-d" | "--directory")
                            && j + 1 < args_slice.len()
                            && !token_contains_shell_expansion(&args_slice[j + 1])
                        {
                            explicit_raw_targets.push((cur_cwd.clone(), args_slice[j + 1].clone()));
                        }
                        j += 2;
                        continue;
                    }
                    if !after_ddash && a.starts_with('-') && a.len() > 1 {
                        for pfx in ["--input=", "--output=", "--reject-file=", "--directory="] {
                            if let Some(val) = a.strip_prefix(pfx) {
                                if !token_contains_shell_expansion(val) {
                                    explicit_raw_targets.push((cur_cwd.clone(), val.to_string()));
                                }
                            }
                        }
                        j += 1;
                        continue;
                    }
                    if !token_contains_shell_expansion(a) {
                        explicit_raw_targets.push((cur_cwd.clone(), a.clone()));
                    }
                    j += 1;
                }
            }
            _ => {
                for a in &words[cmd_idx..] {
                    if a.starts_with('-') || a.contains("://") || token_contains_shell_expansion(a)
                    {
                        continue;
                    }
                    ambient_raw_candidates.push((cur_cwd.clone(), a.clone()));
                }
            }
        }
    }

    let mut target_paths = BTreeSet::new();
    for (base_dir, raw_tok) in explicit_raw_targets {
        if let Some(resolved) = resolve_shell_target_nofollow(
            workspace_root,
            &canon_root,
            &base_dir,
            Path::new(&raw_tok),
        )? {
            target_paths.insert(resolved);
        }
    }
    for (base_dir, raw_tok) in ambient_raw_candidates {
        let candidate = if Path::new(&raw_tok).is_absolute() {
            PathBuf::from(&raw_tok)
        } else {
            base_dir.join(&raw_tok)
        };
        if fs::symlink_metadata(&candidate).is_ok() {
            if let Some(resolved) = resolve_shell_target_nofollow(
                workspace_root,
                &canon_root,
                &base_dir,
                Path::new(&raw_tok),
            )? {
                target_paths.insert(resolved);
            }
        }
    }

    let mut targets = Vec::with_capacity(target_paths.len());
    let mut dir_set = BTreeSet::new();
    dir_set.insert(canon_root.clone());
    if effective_cwd.starts_with(&canon_root) && fs::symlink_metadata(&effective_cwd).is_ok() {
        dir_set.insert(effective_cwd.clone());
    }

    for tp in target_paths {
        let baseline = inspect_shell_target_baseline_nofollow(&canon_root, &tp)?;
        let mut anc = tp.parent();
        while let Some(p) = anc {
            if !p.starts_with(&canon_root) {
                break;
            }
            if fs::symlink_metadata(p).is_ok() {
                dir_set.insert(p.to_path_buf());
                break;
            }
            anc = p.parent();
        }
        targets.push(ShellTargetEntry { path: tp, baseline });
    }

    let mut directories = Vec::with_capacity(dir_set.len());
    for dir_path in dir_set {
        let skip_dot_selfware = dir_path == canon_root;
        let entries_sha256_hex =
            snapshot_directory_entries_nofollow(&canon_root, &dir_path, skip_dot_selfware)?;
        directories.push(ShellDirectorySnapshot {
            dir_path,
            skip_dot_selfware,
            entries_sha256_hex,
        });
    }

    let snapshot = ShellWorkspaceSnapshot {
        workspace_root: canon_root.clone(),
        effective_cwd,
        targets,
        directories,
    };
    let payload = encode_shell_workspace_approval_payload(&snapshot, tool_name, canonical_args);
    Ok((canon_root, snapshot, payload))
}

fn encode_shell_workspace_approval_payload(
    snapshot: &ShellWorkspaceSnapshot,
    tool_name: &str,
    canonical_args: &[u8],
) -> Vec<u8> {
    let args_sha = sha256_hex(canonical_args);
    let mut out = Vec::with_capacity(
        256 + canonical_args.len() + snapshot.targets.len() * 128 + snapshot.directories.len() * 96,
    );
    out.extend_from_slice(b"selfware-shell-ws-toctou:v2\0");
    out.extend_from_slice(snapshot.workspace_root.to_string_lossy().as_bytes());
    out.push(0);
    out.extend_from_slice(snapshot.effective_cwd.to_string_lossy().as_bytes());
    out.push(0);
    out.extend_from_slice(tool_name.trim().as_bytes());
    out.push(0);
    out.extend_from_slice(args_sha.as_bytes());
    out.push(0);
    out.extend_from_slice(snapshot.targets.len().to_string().as_bytes());
    out.push(0);
    for entry in &snapshot.targets {
        let rel = entry
            .path
            .strip_prefix(&snapshot.workspace_root)
            .unwrap_or(&entry.path)
            .to_string_lossy();
        out.extend_from_slice(rel.as_bytes());
        out.push(0);
        match &entry.baseline {
            ShellTargetBaseline::RegularFile { sha256_hex } => {
                out.extend_from_slice(b"file:");
                out.extend_from_slice(sha256_hex.as_bytes());
            }
            ShellTargetBaseline::Directory { entries_sha256_hex } => {
                out.extend_from_slice(b"dir:");
                out.extend_from_slice(entries_sha256_hex.as_bytes());
            }
            ShellTargetBaseline::Absent => {
                out.extend_from_slice(b"absent");
            }
        }
        out.push(0);
    }
    out.extend_from_slice(snapshot.directories.len().to_string().as_bytes());
    out.push(0);
    for dir_snap in &snapshot.directories {
        let rel = dir_snap
            .dir_path
            .strip_prefix(&snapshot.workspace_root)
            .unwrap_or(&dir_snap.dir_path)
            .to_string_lossy();
        out.extend_from_slice(rel.as_bytes());
        out.push(0);
        out.extend_from_slice(dir_snap.entries_sha256_hex.as_bytes());
        out.push(0);
    }
    out.extend_from_slice(canonical_args);
    out
}

fn verify_shell_workspace_snapshot_live(
    expected: &ShellWorkspaceSnapshot,
    tool_name: &str,
    canonical_args: &[u8],
    expected_args_sha: &str,
) -> Result<String, String> {
    let live_root = resolve_workspace_root_nofollow(&expected.workspace_root)?;
    if live_root != expected.workspace_root {
        return Err(format!(
            "workspace_file_mutated_since_staged: workspace_root '{}' changed since staging",
            expected.workspace_root.display()
        ));
    }
    let live_args_sha = sha256_hex(canonical_args);
    if !ct_eq(live_args_sha.as_bytes(), expected_args_sha.as_bytes()) {
        return Err(
            "workspace_file_mutated_since_staged: canonical shell arguments SHA-256 diverged"
                .to_string(),
        );
    }

    let mut live_targets = Vec::with_capacity(expected.targets.len());
    for exp_target in &expected.targets {
        let live_base = inspect_shell_target_baseline_nofollow(&live_root, &exp_target.path)?;
        match (&exp_target.baseline, &live_base) {
            (
                ShellTargetBaseline::RegularFile { sha256_hex: exp_h },
                ShellTargetBaseline::RegularFile { sha256_hex: cur_h },
            ) => {
                if !ct_eq(cur_h.as_bytes(), exp_h.as_bytes()) {
                    return Err(format!(
                        "workspace_file_mutated_since_staged: shell target '{}' content SHA-256 drifted since approval",
                        exp_target.path.display()
                    ));
                }
            }
            (
                ShellTargetBaseline::Directory {
                    entries_sha256_hex: exp_d,
                },
                ShellTargetBaseline::Directory {
                    entries_sha256_hex: cur_d,
                },
            ) => {
                if !ct_eq(cur_d.as_bytes(), exp_d.as_bytes()) {
                    return Err(format!(
                        "workspace_file_mutated_since_staged: shell target directory '{}' entries changed since approval",
                        exp_target.path.display()
                    ));
                }
            }
            (ShellTargetBaseline::Absent, ShellTargetBaseline::Absent) => {}
            _ => {
                return Err(format!(
                    "workspace_file_mutated_since_staged: shell target '{}' presence or file type changed since approval",
                    exp_target.path.display()
                ));
            }
        }
        live_targets.push(ShellTargetEntry {
            path: exp_target.path.clone(),
            baseline: live_base,
        });
    }

    let mut live_dirs = Vec::with_capacity(expected.directories.len());
    for exp_dir in &expected.directories {
        let cur_digest = snapshot_directory_entries_nofollow(
            &live_root,
            &exp_dir.dir_path,
            exp_dir.skip_dot_selfware,
        )?;
        if !ct_eq(cur_digest.as_bytes(), exp_dir.entries_sha256_hex.as_bytes()) {
            return Err(format!(
                "workspace_file_mutated_since_staged: workspace directory '{}' changed since shell approval",
                exp_dir.dir_path.display()
            ));
        }
        live_dirs.push(ShellDirectorySnapshot {
            dir_path: exp_dir.dir_path.clone(),
            skip_dot_selfware: exp_dir.skip_dot_selfware,
            entries_sha256_hex: cur_digest,
        });
    }

    let live_snap = ShellWorkspaceSnapshot {
        workspace_root: live_root,
        effective_cwd: expected.effective_cwd.clone(),
        targets: live_targets,
        directories: live_dirs,
    };
    let live_payload =
        encode_shell_workspace_approval_payload(&live_snap, tool_name, canonical_args);
    Ok(sha256_hex(&live_payload))
}

/// Extract, validate (`O_NOFOLLOW`, no-symlink ancestors, `workspace_root` containment),
/// and deterministically deduplicate all target paths affected by a workspace-write tool (`P0 #3`, `P0 #5b`).
pub fn extract_workspace_write_targets(
    tool_name: &str,
    args: &Value,
    workspace_root: &Path,
) -> Result<Vec<PathBuf>, String> {
    let canon_root = resolve_workspace_root_nofollow(workspace_root)?;
    let Some(obj) = args.as_object() else {
        return Err(format!(
            "tool '{}' arguments must be a JSON object",
            tool_name.trim()
        ));
    };

    let pick_str =
        |map: &serde_json::Map<String, Value>, keys: &[&str]| -> Result<Option<String>, String> {
            for &k in keys {
                if let Some(val) = map.get(k) {
                    if val.is_null() {
                        continue;
                    }
                    let Some(s) = val.as_str() else {
                        return Err(format!(
                            "argument '{k}' for '{}' must be a string",
                            tool_name.trim()
                        ));
                    };
                    if s.is_empty() || s.trim().is_empty() {
                        return Err(format!(
                            "argument '{k}' for '{}' must not be empty",
                            tool_name.trim()
                        ));
                    }
                    return Ok(Some(s.to_string()));
                }
            }
            Ok(None)
        };

    let mut resolved_set = BTreeSet::new();
    match tool_name.trim() {
        "file_write" | "file_edit" | "file_delete" | "file_fim_edit" => {
            let raw =
                pick_str(obj, &["path", "file_path", "file", "filepath"])?.ok_or_else(|| {
                    format!(
                        "tool '{}' requires a non-empty 'path' argument",
                        tool_name.trim()
                    )
                })?;
            let resolved =
                resolve_workspace_target_nofollow(workspace_root, &canon_root, Path::new(&raw))?;
            resolved_set.insert(resolved);
        }
        "knowledge_export" => {
            let raw = pick_str(obj, &["output_path", "path"])?.ok_or_else(|| {
                "tool 'knowledge_export' requires a non-empty 'output_path' argument".to_string()
            })?;
            let resolved =
                resolve_workspace_target_nofollow(workspace_root, &canon_root, Path::new(&raw))?;
            resolved_set.insert(resolved);
        }
        "pip_freeze" => {
            let raw = pick_str(obj, &["output_file", "output_path", "path"])?.ok_or_else(|| {
                "tool 'pip_freeze' workspace file extraction requires 'output_file'".to_string()
            })?;
            let resolved =
                resolve_workspace_target_nofollow(workspace_root, &canon_root, Path::new(&raw))?;
            resolved_set.insert(resolved);
        }
        "file_multi_edit" => {
            let top_path = pick_str(obj, &["path", "file_path", "file", "filepath"])?;
            let top_resolved = match top_path.as_deref() {
                Some(tp) => Some(resolve_workspace_target_nofollow(
                    workspace_root,
                    &canon_root,
                    Path::new(tp),
                )?),
                None => None,
            };
            let Some(edits_val) = obj.get("edits") else {
                return Err("tool 'file_multi_edit' requires an 'edits' array".to_string());
            };
            let Some(edits_arr) = edits_val.as_array() else {
                return Err("tool 'file_multi_edit' argument 'edits' must be an array".to_string());
            };
            if edits_arr.is_empty() {
                return Err("tool 'file_multi_edit' requires at least one edit item".to_string());
            }
            if let Some(ref tr) = top_resolved {
                resolved_set.insert(tr.clone());
            }
            for (idx, item) in edits_arr.iter().enumerate() {
                let Some(item_obj) = item.as_object() else {
                    return Err(format!(
                        "file_multi_edit edits[{idx}] must be a JSON object"
                    ));
                };
                match pick_str(item_obj, &["path", "file_path", "file", "filepath"])? {
                    Some(item_raw) => {
                        let item_resolved = resolve_workspace_target_nofollow(
                            workspace_root,
                            &canon_root,
                            Path::new(&item_raw),
                        )?;
                        resolved_set.insert(item_resolved);
                    }
                    None => {
                        let Some(ref tr) = top_resolved else {
                            return Err(format!(
                                "file_multi_edit edits[{idx}] is missing 'path' and no top-level 'path' was provided"
                            ));
                        };
                        resolved_set.insert(tr.clone());
                    }
                }
            }
        }
        "patch_apply" => {
            let authoritative = crate::tools::patch_apply::extract_authoritative_patch_targets(
                args,
                workspace_root,
            )
            .map_err(|e| e.to_string())?;
            for target in authoritative {
                let resolved =
                    resolve_workspace_target_nofollow(workspace_root, &canon_root, &target)?;
                resolved_set.insert(resolved);
            }
        }
        other => {
            return Err(format!(
                "unsupported workspace-write tool '{}' for target extraction",
                other
            ));
        }
    }

    if resolved_set.is_empty() {
        return Err(format!(
            "tool '{}' produced zero resolved workspace target files",
            tool_name.trim()
        ));
    }
    Ok(resolved_set.into_iter().collect())
}

fn encode_multi_target_workspace_payload(
    canon_root: &Path,
    entries: &[WorkspaceTargetEntry],
    canonical_args: &[u8],
) -> Vec<u8> {
    let args_sha = sha256_hex(canonical_args);
    let mut out = Vec::with_capacity(256 + canonical_args.len() + entries.len() * 128);
    out.extend_from_slice(b"selfware-ws-multi-toctou:v1\0");
    out.extend_from_slice(args_sha.as_bytes());
    out.push(0);
    out.extend_from_slice(entries.len().to_string().as_bytes());
    out.push(0);
    for entry in entries {
        let rel_display = entry
            .path
            .strip_prefix(canon_root)
            .unwrap_or(&entry.path)
            .to_string_lossy();
        out.extend_from_slice(rel_display.as_bytes());
        out.push(0);
        match &entry.baseline {
            WorkspaceTargetBaseline::Present { sha256_hex } => {
                out.extend_from_slice(b"present:");
                out.extend_from_slice(sha256_hex.as_bytes());
            }
            WorkspaceTargetBaseline::Absent => {
                out.extend_from_slice(b"absent");
            }
        }
        out.push(0);
    }
    out.extend_from_slice(canonical_args);
    out
}

/// Capture `O_NOFOLLOW` baseline state (`Present { sha256_hex }` or `Absent`) for one or more
/// target files under `workspace_root` and produce deterministic canonical payload bytes (`P0 #3`).
pub fn capture_multi_target_workspace_baseline(
    workspace_root: &Path,
    target_files: &[PathBuf],
    canonical_args: &[u8],
) -> Result<(PathBuf, Vec<WorkspaceTargetEntry>, Vec<u8>), String> {
    if target_files.is_empty() {
        return Err("workspace revalidator requires at least one target file".to_string());
    }
    let canon_root = resolve_workspace_root_nofollow(workspace_root)?;
    let mut deduped = BTreeSet::new();
    for raw in target_files {
        let resolved = resolve_workspace_target_nofollow(workspace_root, &canon_root, raw)?;
        deduped.insert(resolved);
    }
    let mut entries = Vec::with_capacity(deduped.len());
    for target in deduped {
        let baseline = inspect_workspace_target_baseline_nofollow(&canon_root, &target)?;
        entries.push(WorkspaceTargetEntry {
            path: target,
            baseline,
        });
    }
    let payload = encode_multi_target_workspace_payload(&canon_root, &entries, canonical_args);
    Ok((canon_root, entries, payload))
}

fn verify_workspace_revalidator_locked(
    ws_reval: &WorkspaceFileRevalidator,
    staged_sha: &str,
) -> Result<(), String> {
    let live_args_sha = sha256_hex(&ws_reval.canonical_args);
    if !ct_eq(
        live_args_sha.as_bytes(),
        ws_reval.expected_canonical_args_sha256.as_bytes(),
    ) {
        return Err(
            "workspace_file_mutated_since_staged: canonical_args SHA-256 diverged".to_string(),
        );
    }

    match &ws_reval.mode {
        WorkspaceRevalidatorMode::LegacySinglePayload { target_file } => {
            if let Some(parent) = target_file.parent() {
                if !parent.as_os_str().is_empty() {
                    validate_no_symlink_ancestors(parent).map_err(|e| {
                        format!(
                            "workspace_file_mutated_since_staged: unsafe ancestor on '{}': {e}",
                            target_file.display()
                        )
                    })?;
                }
            }
            let bytes = read_regular_workspace_payload(target_file, &ws_reval.canonical_args)?;
            let live_sha = sha256_hex(&bytes);
            if !ct_eq(live_sha.as_bytes(), staged_sha.as_bytes()) {
                return Err(
                    "workspace_file_mutated_since_staged: live workspace payload hash diverged from staged approval payload (TOCTOU blocked)"
                        .to_string(),
                );
            }
            Ok(())
        }
        WorkspaceRevalidatorMode::MultiTarget {
            workspace_root,
            targets,
        } => {
            if targets.is_empty() {
                return Err("workspace revalidator has zero targets".to_string());
            }
            let canon_root = resolve_workspace_root_nofollow(workspace_root)?;
            if canon_root != *workspace_root {
                return Err(format!(
                    "workspace_file_mutated_since_staged: workspace_root '{}' changed since staging",
                    workspace_root.display()
                ));
            }
            let mut live_entries = Vec::with_capacity(targets.len());
            for expected in targets {
                let live_baseline =
                    inspect_workspace_target_baseline_nofollow(&canon_root, &expected.path)?;
                match (&expected.baseline, &live_baseline) {
                    (
                        WorkspaceTargetBaseline::Present {
                            sha256_hex: exp_sha,
                        },
                        WorkspaceTargetBaseline::Present {
                            sha256_hex: cur_sha,
                        },
                    ) => {
                        if !ct_eq(cur_sha.as_bytes(), exp_sha.as_bytes()) {
                            return Err(format!(
                                "workspace_file_mutated_since_staged: target '{}' content SHA-256 drifted since staging",
                                expected.path.display()
                            ));
                        }
                    }
                    (WorkspaceTargetBaseline::Absent, WorkspaceTargetBaseline::Absent) => {}
                    (WorkspaceTargetBaseline::Absent, WorkspaceTargetBaseline::Present { .. }) => {
                        return Err(format!(
                            "workspace_file_mutated_since_staged: previously absent target '{}' appeared on disk after staging",
                            expected.path.display()
                        ));
                    }
                    (WorkspaceTargetBaseline::Present { .. }, WorkspaceTargetBaseline::Absent) => {
                        return Err(format!(
                            "workspace_file_mutated_since_staged: target '{}' was deleted after staging",
                            expected.path.display()
                        ));
                    }
                }
                live_entries.push(WorkspaceTargetEntry {
                    path: expected.path.clone(),
                    baseline: live_baseline,
                });
            }
            let live_payload = encode_multi_target_workspace_payload(
                &canon_root,
                &live_entries,
                &ws_reval.canonical_args,
            );
            let live_sha = sha256_hex(&live_payload);
            if !ct_eq(live_sha.as_bytes(), staged_sha.as_bytes()) {
                return Err(
                    "workspace_file_mutated_since_staged: multi-target payload digest diverged from staged approval payload"
                        .to_string(),
                );
            }
            Ok(())
        }
    }
}

fn encode_generic_tool_approval_payload(
    canon_root: &Path,
    tool_name: &str,
    canonical_args: &[u8],
) -> Vec<u8> {
    let args_sha = sha256_hex(canonical_args);
    let mut out = Vec::with_capacity(128 + canonical_args.len());
    out.extend_from_slice(b"selfware-generic-tool-toctou:v1\0");
    out.extend_from_slice(canon_root.to_string_lossy().as_bytes());
    out.push(0);
    out.extend_from_slice(tool_name.trim().as_bytes());
    out.push(0);
    out.extend_from_slice(args_sha.as_bytes());
    out.push(0);
    out.extend_from_slice(canonical_args);
    out
}

fn sweep_expired_approvals_locked(guard: &mut HubState, now_ms: u64) -> usize {
    let mut expired_ids = Vec::new();
    for (id, card) in guard.approvals.iter_mut() {
        if card.status == ApprovalCardStatus::Pending && now_ms >= card.expires_at_ms {
            card.status = ApprovalCardStatus::Expired;
            expired_ids.push(id.clone());
        }
    }
    let newly_expired = expired_ids.len();
    for id in &expired_ids {
        // Dropping `oneshot::Sender` wakes any awaiting receiver immediately (`P1 #7`).
        guard.approval_waiters.remove(id);
        guard.toctou_revalidators.remove(id);
        guard.workspace_file_revalidators.remove(id);
        guard.pre_dispatch_revalidators.remove(id);
        guard.committed_execution_leases.remove(id);
        guard.mutated_payload_hashes.remove(id);
    }

    // Prune any auxiliary entries whose approval card is missing or no longer `Pending`.
    guard.approval_waiters.retain(|id, _| {
        guard
            .approvals
            .get(id)
            .is_some_and(|c| c.status == ApprovalCardStatus::Pending)
    });
    guard.toctou_revalidators.retain(|id, _| {
        guard
            .approvals
            .get(id)
            .is_some_and(|c| c.status == ApprovalCardStatus::Pending)
    });
    guard.workspace_file_revalidators.retain(|id, _| {
        guard
            .approvals
            .get(id)
            .is_some_and(|c| c.status == ApprovalCardStatus::Pending)
    });
    guard.pre_dispatch_revalidators.retain(|id, _| {
        guard
            .approvals
            .get(id)
            .is_some_and(|c| c.status == ApprovalCardStatus::Pending)
    });
    guard
        .committed_execution_leases
        .retain(|_, lease| now_ms <= lease.expires_at_ms);
    guard.mutated_payload_hashes.retain(|id, _| {
        guard
            .approvals
            .get(id)
            .is_some_and(|c| c.status == ApprovalCardStatus::Pending)
    });

    // Bound retained terminal (`Decided` / `Expired` / `Cancelled`) cards FIFO (`P1 #7`).
    let mut terminal_order: Vec<(u64, u64, String)> = guard
        .approvals
        .values()
        .filter(|c| c.status != ApprovalCardStatus::Pending)
        .map(|c| (c.created_at_ms, c.expires_at_ms, c.approval_id.clone()))
        .collect();
    if terminal_order.len() > MAX_RETAINED_TERMINAL_APPROVALS {
        terminal_order.sort();
        let evict_count = terminal_order.len() - MAX_RETAINED_TERMINAL_APPROVALS;
        for (_, _, id) in terminal_order.into_iter().take(evict_count) {
            guard.approvals.remove(&id);
            guard.approval_waiters.remove(&id);
            guard.toctou_revalidators.remove(&id);
            guard.workspace_file_revalidators.remove(&id);
            guard.pre_dispatch_revalidators.remove(&id);
            guard.committed_execution_leases.remove(&id);
            guard.mutated_payload_hashes.remove(&id);
        }
    }

    newly_expired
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

fn is_device_attestation_bound(dev: &PairedDevice) -> bool {
    dev.biometric_hardware_attested
        || dev.biometric_attestation_root_hex.is_some()
        || dev.biometric_attestation_root_spki_sha256_hex.is_some()
        || !dev.biometric_attestation_chain_serials_hex.is_empty()
}

fn paired_device_satisfies_live_attestation_trust(guard: &HubState, dev: &PairedDevice) -> bool {
    if dev.revoked || !dev.biometric_hardware_attested {
        return false;
    }
    let Some(ref raw_p256) = dev.biometric_p256_public_key else {
        return false;
    };
    if p256_normalize_uncompressed_pubkey(raw_p256).is_none() {
        return false;
    }

    let spki_pin_opt = match dev.biometric_attestation_root_spki_sha256_hex.as_deref() {
        Some(h) if !h.trim().is_empty() => match hex_decode_exact::<32>(h.trim()) {
            Ok(pin) if !ct_eq(&pin, &[0u8; 32]) => Some(pin),
            _ => return false,
        },
        _ => None,
    };
    let p256_root_opt = match dev.biometric_attestation_root_hex.as_deref() {
        Some(h) if !h.trim().is_empty() => match hex::decode(h.trim())
            .ok()
            .and_then(|raw| p256_normalize_uncompressed_pubkey(&raw))
        {
            Some(pk) => Some(pk),
            None => return false,
        },
        _ => None,
    };
    if spki_pin_opt.is_none() && p256_root_opt.is_none() {
        // Missing root anchor on persisted/live attested record -> fail closed (`P1 #7c`).
        return false;
    }

    let spki_enrolled = spki_pin_opt.is_some_and(|pin| {
        guard
            .trusted_attestation_roots_spki_sha256
            .values()
            .any(|trusted| ct_eq(trusted, &pin))
    });
    let p256_enrolled = p256_root_opt.is_some_and(|rpk| {
        let derived_spki_sha = sha256_bytes(&p256_spki_der_from_uncompressed(&rpk));
        guard
            .trusted_attestation_roots_p256
            .values()
            .any(|trusted| ct_eq(trusted, &rpk))
            || guard
                .trusted_attestation_roots_spki_sha256
                .values()
                .any(|trusted| ct_eq(trusted, &derived_spki_sha))
    });
    if !spki_enrolled && !p256_enrolled {
        return false;
    }

    let fmt = dev
        .biometric_attestation_format
        .as_deref()
        .map(str::trim)
        .unwrap_or("");
    if matches!(
        fmt,
        ATTESTATION_FORMAT_ANDROID_KEY_X509_V1 | ATTESTATION_FORMAT_APPLE_APP_ATTEST_CBOR_V1
    ) && dev.biometric_attestation_chain_serials_hex.is_empty()
    {
        // X.509 / AppAttest paired device missing persisted chain serials -> fail closed (`P1 #7c`).
        return false;
    }

    for ser in &dev.biometric_attestation_chain_serials_hex {
        let Ok(norm) = normalize_attestation_serial_hex(ser) else {
            return false;
        };
        if guard.revoked_attestation_serials.contains(ser)
            || guard.revoked_attestation_serials.contains(&norm)
        {
            return false;
        }
    }

    for der in guard.trusted_attestation_root_certs_der.values() {
        let Ok(parsed) = parse_x509_der_certificate(der) else {
            continue;
        };
        let matches_spki =
            spki_pin_opt.is_some_and(|pin| ct_eq(&sha256_bytes(&parsed.spki_raw), &pin));
        let matches_p256 = match (&parsed.public_key, p256_root_opt) {
            (X509SubjectPublicKey::EcP256(pk), Some(rpk)) => ct_eq(pk, &rpk),
            _ => false,
        };
        if (matches_spki || matches_p256)
            && (guard
                .revoked_attestation_serials
                .contains(&parsed.serial_hex_normalized)
                || guard
                    .revoked_attestation_serials
                    .contains(&parsed.serial_hex_raw))
        {
            return false;
        }
    }

    true
}

fn cancel_all_pending_approvals_on_trust_invalidation_locked(
    guard: &mut HubState,
    invalidated_device_ids: &[String],
) {
    let mut cancelled_ids = Vec::new();
    for (id, card) in guard.approvals.iter_mut() {
        if card.status == ApprovalCardStatus::Pending {
            card.status = ApprovalCardStatus::Cancelled;
            cancelled_ids.push(id.clone());
        }
    }
    for id in cancelled_ids {
        guard.approval_waiters.remove(&id);
        guard.toctou_revalidators.remove(&id);
        guard.workspace_file_revalidators.remove(&id);
        guard.pre_dispatch_revalidators.remove(&id);
        guard.mutated_payload_hashes.remove(&id);
    }
    guard.committed_execution_leases.retain(|_, lease| {
        !invalidated_device_ids
            .iter()
            .any(|rev_id| rev_id == &lease.decided_by_device_id)
    });
}

fn revoke_invalidated_attested_devices_locked(
    project_root: &Path,
    guard: &mut HubState,
) -> Vec<String> {
    let invalidated: Vec<String> = guard
        .paired_devices
        .iter()
        .filter(|(_, dev)| {
            is_device_attestation_bound(dev)
                && !paired_device_satisfies_live_attestation_trust(guard, dev)
        })
        .map(|(id, _)| id.clone())
        .collect();
    if invalidated.is_empty() {
        return Vec::new();
    }

    let now_ms = now_unix_ms();
    let mut max_prev_gen = guard.next_pairing_generation.max(guard.state_version);
    for dev_id in &invalidated {
        if let Some(removed) = guard.paired_devices.remove(dev_id) {
            max_prev_gen = max_prev_gen.max(removed.pairing_generation);
            let wm = now_ms.max(removed.paired_at_ms);
            guard
                .device_pairing_watermarks_ms
                .entry(dev_id.clone())
                .and_modify(|cur| *cur = (*cur).max(wm))
                .or_insert(wm);
            let pk_hex = removed.public_key_hex.trim().to_ascii_lowercase();
            if !pk_hex.is_empty() {
                guard
                    .pubkey_pairing_watermarks_ms
                    .entry(pk_hex)
                    .and_modify(|cur| *cur = (*cur).max(wm))
                    .or_insert(wm);
            }
        }
    }
    guard.state_version = guard.state_version.saturating_add(1);
    guard.next_pairing_generation = max_prev_gen.saturating_add(1).max(guard.state_version);
    cancel_all_pending_approvals_on_trust_invalidation_locked(guard, &invalidated);

    if guard.persisted_load_error.is_none() {
        let mesh_vault_dir = project_root.join(".selfware").join("mesh_vault");
        let state_path = mesh_vault_dir.join(MESH_STATE_FILENAME);
        if fs::symlink_metadata(&state_path).is_ok() {
            let attest = guard.snapshot_attestation();
            let snapshot = build_persisted_mesh_snapshot(
                guard.state_version,
                guard.next_pairing_generation,
                &guard.paired_devices,
                &attest,
                guard.highest_consumed_totp_step,
                &guard.vault_versions,
                &guard.vault_digests,
            );
            let _ = persist_mesh_state_file(&mesh_vault_dir, &snapshot);
        }
    }

    invalidated
}

#[derive(Clone, Default)]
struct PersistedAttestationSnapshot {
    roots_p256: BTreeMap<String, [u8; 65]>,
    roots_spki_sha256: BTreeMap<String, [u8; 32]>,
    root_certs_der: BTreeMap<String, Vec<u8>>,
    revoked_serials: BTreeSet<String>,
    expected_apple_app_id: Option<String>,
    device_pairing_watermarks_ms: BTreeMap<String, u64>,
    pubkey_pairing_watermarks_ms: BTreeMap<String, u64>,
}

struct HubState {
    lan_mesh_enabled: bool,
    upstream_endpoint: String,
    configured_model: String,
    state_version: u64,
    next_pairing_generation: u64,
    identity_load_error: Option<MeshError>,
    persisted_load_error: Option<String>,
    trusted_roots_load_error: Option<MeshError>,
    paired_devices: BTreeMap<String, PairedDevice>,
    device_pairing_watermarks_ms: BTreeMap<String, u64>,
    pubkey_pairing_watermarks_ms: BTreeMap<String, u64>,
    trusted_attestation_roots_p256: BTreeMap<String, [u8; 65]>,
    trusted_attestation_roots_spki_sha256: BTreeMap<String, [u8; 32]>,
    trusted_attestation_root_certs_der: BTreeMap<String, Vec<u8>>,
    revoked_attestation_serials: BTreeSet<String>,
    expected_apple_app_id: Option<String>,
    disk_backed_root_labels: HashSet<String>,
    in_memory_root_labels: HashSet<String>,
    disk_backed_revoked_serials: HashSet<String>,
    in_memory_revoked_serials: HashSet<String>,
    highest_consumed_totp_step: Option<u64>,
    consumed_totp_steps: HashSet<u64>,
    consumed_totp_order: VecDeque<u64>,
    seen_request_nonces: HashSet<String>,
    seen_nonce_order: VecDeque<String>,
    approvals: BTreeMap<String, PendingApprovalCard>,
    approval_waiters: HashMap<String, oneshot::Sender<PermissionAnswer>>,
    toctou_revalidators: HashMap<String, ToctouRevalidatorFn>,
    workspace_file_revalidators: HashMap<String, WorkspaceFileRevalidator>,
    pre_dispatch_revalidators: HashMap<String, PreDispatchRevalidatorFn>,
    committed_execution_leases: HashMap<String, CommittedApprovalLease>,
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

impl HubState {
    fn snapshot_attestation(&self) -> PersistedAttestationSnapshot {
        PersistedAttestationSnapshot {
            roots_p256: self.trusted_attestation_roots_p256.clone(),
            roots_spki_sha256: self.trusted_attestation_roots_spki_sha256.clone(),
            root_certs_der: self.trusted_attestation_root_certs_der.clone(),
            revoked_serials: self.revoked_attestation_serials.clone(),
            expected_apple_app_id: self.expected_apple_app_id.clone(),
            device_pairing_watermarks_ms: self.device_pairing_watermarks_ms.clone(),
            pubkey_pairing_watermarks_ms: self.pubkey_pairing_watermarks_ms.clone(),
        }
    }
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
        let mut trusted_attestation_roots_spki_sha256 = BTreeMap::new();
        let mut trusted_attestation_root_certs_der = BTreeMap::new();
        for (label, pk_hex) in initial_persisted.trusted_attestation_roots_p256_hex {
            if let Ok(raw) = hex::decode(pk_hex.trim()) {
                if let Some(norm) = p256_normalize_uncompressed_pubkey(&raw) {
                    let spki_der = p256_spki_der_from_uncompressed(&norm);
                    trusted_attestation_roots_spki_sha256
                        .insert(label.clone(), sha256_bytes(&spki_der));
                    trusted_attestation_roots_p256.insert(label, norm);
                }
            }
        }
        for (label, sha_hex) in initial_persisted.trusted_attestation_roots_spki_sha256_hex {
            if let Ok(pin) = hex_decode_exact::<32>(&sha_hex) {
                trusted_attestation_roots_spki_sha256.insert(label, pin);
            }
        }
        for (label, cert_hex) in initial_persisted.trusted_attestation_root_certs_der_hex {
            if let Ok(der) = hex::decode(cert_hex.trim()) {
                if let Ok(parsed) = parse_x509_der_certificate(&der) {
                    trusted_attestation_roots_spki_sha256
                        .insert(label.clone(), sha256_bytes(&parsed.spki_raw));
                    if let X509SubjectPublicKey::EcP256(pk) = parsed.public_key {
                        trusted_attestation_roots_p256.insert(label.clone(), pk);
                    }
                    trusted_attestation_root_certs_der.insert(label, der);
                }
            }
        }
        let mut revoked_attestation_serials = BTreeSet::new();
        for ser in initial_persisted.revoked_attestation_serials {
            if let Ok(norm) = normalize_attestation_serial_hex(&ser) {
                revoked_attestation_serials.insert(norm);
            }
        }
        let mut expected_apple_app_id = initial_persisted
            .expected_apple_app_id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let mut disk_backed_root_labels = HashSet::new();
        let mut disk_backed_revoked_serials = HashSet::new();
        let trusted_roots_load_error = if identity_load_error.is_some() {
            None
        } else {
            match read_persisted_trusted_roots_if_present(&root_path) {
                Ok(Some(disk_roots)) => {
                    for (label, sha_hex) in &disk_roots.trusted_roots_spki_sha256 {
                        if let Ok(pin) = hex_decode_exact::<32>(sha_hex) {
                            trusted_attestation_roots_spki_sha256.insert(label.clone(), pin);
                            disk_backed_root_labels.insert(label.clone());
                        }
                    }
                    for (label, pk_hex) in &disk_roots.trusted_roots_p256_hex {
                        if let Ok(raw) = hex::decode(pk_hex.trim()) {
                            if let Some(norm) = p256_normalize_uncompressed_pubkey(&raw) {
                                let spki_der = p256_spki_der_from_uncompressed(&norm);
                                trusted_attestation_roots_spki_sha256
                                    .insert(label.clone(), sha256_bytes(&spki_der));
                                trusted_attestation_roots_p256.insert(label.clone(), norm);
                                disk_backed_root_labels.insert(label.clone());
                            }
                        }
                    }
                    for (label, cert_hex) in &disk_roots.trusted_root_certs_der_hex {
                        if let Ok(der) = hex::decode(cert_hex.trim()) {
                            if let Ok(parsed) = parse_x509_der_certificate(&der) {
                                trusted_attestation_roots_spki_sha256
                                    .insert(label.clone(), sha256_bytes(&parsed.spki_raw));
                                if let X509SubjectPublicKey::EcP256(pk) = parsed.public_key {
                                    trusted_attestation_roots_p256.insert(label.clone(), pk);
                                }
                                trusted_attestation_root_certs_der.insert(label.clone(), der);
                                disk_backed_root_labels.insert(label.clone());
                            }
                        }
                    }
                    for ser in &disk_roots.revoked_attestation_serials {
                        if let Ok(norm) = normalize_attestation_serial_hex(ser) {
                            revoked_attestation_serials.insert(norm.clone());
                            disk_backed_revoked_serials.insert(norm);
                        }
                    }
                    if let Some(ref app_id) = disk_roots.expected_apple_app_id {
                        let clean = app_id.trim();
                        if !clean.is_empty() {
                            expected_apple_app_id = Some(clean.to_string());
                        }
                    }
                    None
                }
                Ok(None) => None,
                Err(err) => Some(err),
            }
        };

        let max_dev_gen = initial_persisted
            .paired_devices
            .values()
            .map(|d| d.pairing_generation)
            .max()
            .unwrap_or(0);
        let initial_next_pairing_gen = initial_persisted
            .next_pairing_generation
            .max(max_dev_gen)
            .max(initial_persisted.state_version);

        let mut consumed_totp_steps = HashSet::new();
        let mut consumed_totp_order = VecDeque::new();
        if let Some(step) = initial_persisted.highest_consumed_totp_step {
            consumed_totp_steps.insert(step);
            consumed_totp_order.push_back(step);
        }

        let mut device_pairing_watermarks_ms = initial_persisted.device_pairing_watermarks_ms;
        let mut pubkey_pairing_watermarks_ms = initial_persisted.pubkey_pairing_watermarks_ms;
        for (dev_id, dev) in &initial_persisted.paired_devices {
            device_pairing_watermarks_ms
                .entry(dev_id.clone())
                .and_modify(|cur| *cur = (*cur).max(dev.paired_at_ms))
                .or_insert(dev.paired_at_ms);
            if !dev.public_key_hex.trim().is_empty() {
                pubkey_pairing_watermarks_ms
                    .entry(dev.public_key_hex.trim().to_ascii_lowercase())
                    .and_modify(|cur| *cur = (*cur).max(dev.paired_at_ms))
                    .or_insert(dev.paired_at_ms);
            }
        }

        let op_lock = process_mesh_op_lock(&root_path).unwrap_or_else(|_| Arc::new(Mutex::new(())));

        let mut normalized_paired_devices = initial_persisted.paired_devices;
        for dev in normalized_paired_devices.values_mut() {
            let mut norm_serials =
                Vec::with_capacity(dev.biometric_attestation_chain_serials_hex.len());
            let mut serial_err = false;
            for raw_ser in &dev.biometric_attestation_chain_serials_hex {
                match normalize_attestation_serial_hex(raw_ser) {
                    Ok(n) => {
                        if !norm_serials.contains(&n) {
                            norm_serials.push(n);
                        }
                    }
                    Err(_) => {
                        serial_err = true;
                        break;
                    }
                }
            }
            if serial_err {
                dev.revoked = true;
                dev.biometric_hardware_attested = false;
            } else {
                dev.biometric_attestation_chain_serials_hex = norm_serials;
            }
        }

        let mut state = HubState {
            lan_mesh_enabled: true,
            upstream_endpoint: upstream_endpoint.into(),
            configured_model: configured_model.into(),
            state_version: initial_persisted.state_version,
            next_pairing_generation: initial_next_pairing_gen,
            identity_load_error,
            persisted_load_error,
            trusted_roots_load_error,
            paired_devices: normalized_paired_devices,
            device_pairing_watermarks_ms,
            pubkey_pairing_watermarks_ms,
            trusted_attestation_roots_p256,
            trusted_attestation_roots_spki_sha256,
            trusted_attestation_root_certs_der,
            revoked_attestation_serials,
            expected_apple_app_id,
            disk_backed_root_labels,
            in_memory_root_labels: HashSet::new(),
            disk_backed_revoked_serials,
            in_memory_revoked_serials: HashSet::new(),
            highest_consumed_totp_step: initial_persisted.highest_consumed_totp_step,
            consumed_totp_steps,
            consumed_totp_order,
            seen_request_nonces: HashSet::new(),
            seen_nonce_order: VecDeque::new(),
            approvals: BTreeMap::new(),
            approval_waiters: HashMap::new(),
            toctou_revalidators: HashMap::new(),
            workspace_file_revalidators: HashMap::new(),
            pre_dispatch_revalidators: HashMap::new(),
            committed_execution_leases: HashMap::new(),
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
        let _ = revoke_invalidated_attested_devices_locked(&root_path, &mut state);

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
    /// propagating any disk persistence failure BEFORE mutating in-memory state
    /// and bumping `next_pairing_generation` monotonically (`P0 #2`).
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
            let Some(prev_dev) = guard.paired_devices.get(target_id) else {
                return Ok(false);
            };
            let prev_gen = prev_dev.pairing_generation;
            let revoke_watermark_ms = now_unix_ms().max(prev_dev.paired_at_ms);
            let prev_pk_hex = prev_dev.public_key_hex.trim().to_ascii_lowercase();

            let mut next_devices = guard.paired_devices.clone();
            next_devices.remove(target_id);
            let mut next_attest = guard.snapshot_attestation();
            next_attest
                .device_pairing_watermarks_ms
                .entry(target_id.to_string())
                .and_modify(|cur| *cur = (*cur).max(revoke_watermark_ms))
                .or_insert(revoke_watermark_ms);
            if !prev_pk_hex.is_empty() {
                next_attest
                    .pubkey_pairing_watermarks_ms
                    .entry(prev_pk_hex)
                    .and_modify(|cur| *cur = (*cur).max(revoke_watermark_ms))
                    .or_insert(revoke_watermark_ms);
            }
            let next_version = base_version.checked_add(1).ok_or_else(|| {
                MeshError::PersistenceFailed("mesh state_version overflow".to_string())
            })?;
            let next_gen = guard
                .next_pairing_generation
                .max(base_version)
                .max(prev_gen)
                .checked_add(1)
                .ok_or_else(|| {
                    MeshError::PersistenceFailed("pairing_generation overflow".to_string())
                })?;

            // Persist updated mesh_state.json when file-backed (or initialize it) before committing.
            let mesh_root = hub.ensure_mesh_vault_root()?;
            let snapshot = build_persisted_mesh_snapshot(
                next_version,
                next_gen,
                &next_devices,
                &next_attest,
                guard.highest_consumed_totp_step,
                &guard.vault_versions,
                &guard.vault_digests,
            );
            persist_mesh_state_file(&mesh_root, &snapshot)?;

            guard.paired_devices = next_devices;
            guard.device_pairing_watermarks_ms = next_attest.device_pairing_watermarks_ms;
            guard.pubkey_pairing_watermarks_ms = next_attest.pubkey_pairing_watermarks_ms;
            guard.state_version = next_version;
            guard.next_pairing_generation = next_gen;
            Ok(true)
        })
    }

    /// Revoke a paired mobile device by `device_id`, returning `true` if removed and persisted.
    pub fn revoke_device(&self, device_id: &str) -> bool {
        self.try_revoke_device(device_id).unwrap_or(false)
    }

    /// Return the current monotonic pairing generation watermark of this [`DeviceMeshHub`].
    pub fn next_pairing_generation(&self) -> u64 {
        self.state
            .lock()
            .map(|g| g.next_pairing_generation)
            .unwrap_or(0)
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
        let spki_der = p256_spki_der_from_uncompressed(&normalized);
        let spki_sha = sha256_bytes(&spki_der);
        let mut guard = self
            .state
            .lock()
            .map_err(|_| "mesh state lock poisoned".to_string())?;
        guard
            .trusted_attestation_roots_p256
            .insert(label.to_string(), normalized);
        guard
            .trusted_attestation_roots_spki_sha256
            .insert(label.to_string(), spki_sha);
        guard.in_memory_root_labels.insert(label.to_string());
        Ok(normalized)
    }

    /// Enroll a trusted platform hardware attestation root `SubjectPublicKeyInfo` `SHA-256` pin
    /// (`32` raw bytes or `64`-character ASCII hex) on this [`DeviceMeshHub`] (`P0 #1`).
    ///
    /// Supports ECDSA P-256, ECDSA P-384 (e.g. Apple App Attest Root CA), and RSA 2048..8192
    /// (e.g. Google Hardware Attestation Root CA / enterprise MDM roots).
    pub fn register_trusted_attestation_root_spki_sha256(
        &self,
        root_label: &str,
        spki_sha256: impl AsRef<[u8]>,
    ) -> Result<[u8; 32], String> {
        let label = root_label.trim();
        if !validate_slug_id(label, 2, 64) {
            return Err("invalid attestation root label slug".to_string());
        }
        let raw = spki_sha256.as_ref();
        let pin = if raw.len() == 32 {
            let mut arr = [0u8; 32];
            arr.copy_from_slice(raw);
            arr
        } else {
            let as_str = std::str::from_utf8(raw).map_err(|_| {
                "expected 32-byte digest or 64-char ASCII hex SPKI SHA-256".to_string()
            })?;
            hex_decode_exact::<32>(as_str)?
        };
        if ct_eq(&pin, &[0u8; 32]) {
            return Err("all-zero SPKI SHA-256 pin rejected".to_string());
        }
        let mut guard = self
            .state
            .lock()
            .map_err(|_| "mesh state lock poisoned".to_string())?;
        guard
            .trusted_attestation_roots_spki_sha256
            .insert(label.to_string(), pin);
        guard.in_memory_root_labels.insert(label.to_string());
        Ok(pin)
    }

    /// Enroll a trusted X.509 root CA DER certificate on this [`DeviceMeshHub`], registering its
    /// `SubjectPublicKeyInfo` `SHA-256` pin (plus P-256 point when P-256) and storing the DER certificate.
    pub fn register_trusted_attestation_root_cert_der(
        &self,
        root_label: &str,
        cert_der: &[u8],
    ) -> Result<[u8; 32], String> {
        let label = root_label.trim();
        if !validate_slug_id(label, 2, 64) {
            return Err("invalid attestation root label slug".to_string());
        }
        let parsed = parse_x509_der_certificate(cert_der)?;
        if parsed.issuer_raw == parsed.subject_raw
            && !verify_x509_cert_signature(&parsed, &parsed.public_key)
        {
            return Err("X.509 root certificate failed self-signature verification".to_string());
        }
        let spki_sha = sha256_bytes(&parsed.spki_raw);
        let mut guard = self
            .state
            .lock()
            .map_err(|_| "mesh state lock poisoned".to_string())?;
        guard
            .trusted_attestation_roots_spki_sha256
            .insert(label.to_string(), spki_sha);
        if let X509SubjectPublicKey::EcP256(pk) = parsed.public_key {
            guard
                .trusted_attestation_roots_p256
                .insert(label.to_string(), pk);
        }
        guard
            .trusted_attestation_root_certs_der
            .insert(label.to_string(), cert_der.to_vec());
        guard.in_memory_root_labels.insert(label.to_string());
        Ok(spki_sha)
    }

    /// Remove an enrolled trusted attestation root by `root_label`, immediately revoking any
    /// paired devices anchored to that root and cancelling their pending approvals (`P1 #7c`).
    pub fn remove_trusted_attestation_root(&self, root_label: &str) -> Result<bool, String> {
        let label = root_label.trim();
        let mut guard = self
            .state
            .lock()
            .map_err(|_| "mesh state lock poisoned".to_string())?;
        let r1 = guard.trusted_attestation_roots_p256.remove(label).is_some();
        let r2 = guard
            .trusted_attestation_roots_spki_sha256
            .remove(label)
            .is_some();
        let r3 = guard
            .trusted_attestation_root_certs_der
            .remove(label)
            .is_some();
        guard.in_memory_root_labels.remove(label);
        guard.disk_backed_root_labels.remove(label);
        let removed = r1 || r2 || r3;
        if removed {
            let invalidated =
                revoke_invalidated_attested_devices_locked(&self.project_root, &mut guard);
            if invalidated.is_empty() && guard.persisted_load_error.is_none() {
                let mesh_vault_dir = self.project_root.join(".selfware").join("mesh_vault");
                let state_path = mesh_vault_dir.join(MESH_STATE_FILENAME);
                if fs::symlink_metadata(&state_path).is_ok() {
                    guard.state_version = guard.state_version.saturating_add(1);
                    let attest = guard.snapshot_attestation();
                    let snapshot = build_persisted_mesh_snapshot(
                        guard.state_version,
                        guard.next_pairing_generation,
                        &guard.paired_devices,
                        &attest,
                        guard.highest_consumed_totp_step,
                        &guard.vault_versions,
                        &guard.vault_digests,
                    );
                    let _ = persist_mesh_state_file(&mesh_vault_dir, &snapshot);
                }
            }
        }
        Ok(removed)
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

    /// List enrolled trusted hardware attestation `SubjectPublicKeyInfo` `SHA-256` roots (`label -> 64-char hex`).
    pub fn list_trusted_attestation_roots_spki_sha256(&self) -> BTreeMap<String, String> {
        self.state
            .lock()
            .map(|g| {
                g.trusted_attestation_roots_spki_sha256
                    .iter()
                    .map(|(k, v)| (k.clone(), hex::encode(v)))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Add a certificate serial number (hex or `dec:<decimal>`) to `revoked_attestation_serials`,
    /// immediately revoking any paired devices whose attestation chain includes that serial and
    /// cancelling pending approvals (`P1 #7c`).
    pub fn revoke_attestation_serial(&self, serial_hex: &str) -> Result<String, String> {
        let norm = normalize_attestation_serial_hex(serial_hex)?;
        let mut guard = self
            .state
            .lock()
            .map_err(|_| "mesh state lock poisoned".to_string())?;
        guard.revoked_attestation_serials.insert(norm.clone());
        guard.in_memory_revoked_serials.insert(norm.clone());
        let invalidated =
            revoke_invalidated_attested_devices_locked(&self.project_root, &mut guard);
        if invalidated.is_empty() && guard.persisted_load_error.is_none() {
            let mesh_vault_dir = self.project_root.join(".selfware").join("mesh_vault");
            let state_path = mesh_vault_dir.join(MESH_STATE_FILENAME);
            if fs::symlink_metadata(&state_path).is_ok() {
                guard.state_version = guard.state_version.saturating_add(1);
                let attest = guard.snapshot_attestation();
                let snapshot = build_persisted_mesh_snapshot(
                    guard.state_version,
                    guard.next_pairing_generation,
                    &guard.paired_devices,
                    &attest,
                    guard.highest_consumed_totp_step,
                    &guard.vault_versions,
                    &guard.vault_digests,
                );
                let _ = persist_mesh_state_file(&mesh_vault_dir, &snapshot);
            }
        }
        Ok(norm)
    }

    /// Remove a certificate serial number (hex) from `revoked_attestation_serials`.
    pub fn unrevoke_attestation_serial(&self, serial_hex: &str) -> Result<bool, String> {
        let norm = normalize_attestation_serial_hex(serial_hex)?;
        let mut guard = self
            .state
            .lock()
            .map_err(|_| "mesh state lock poisoned".to_string())?;
        guard.in_memory_revoked_serials.remove(&norm);
        guard.disk_backed_revoked_serials.remove(&norm);
        Ok(guard.revoked_attestation_serials.remove(&norm))
    }

    /// Return the sorted set of revoked X.509 attestation certificate serial numbers (normalized lowercase hex).
    pub fn list_revoked_attestation_serials(&self) -> BTreeSet<String> {
        self.state
            .lock()
            .map(|g| g.revoked_attestation_serials.clone())
            .unwrap_or_default()
    }

    /// Configure or clear the expected Apple App ID (`<TeamID>.<BundleID>`) verified against `authData.rpIdHash`.
    pub fn set_expected_apple_app_id(&self, app_id: Option<String>) -> Result<(), String> {
        let cleaned = match app_id {
            Some(raw) => {
                let t = raw.trim().to_string();
                if t.is_empty() {
                    None
                } else if t.len() > 256 || t.chars().any(char::is_control) {
                    return Err("invalid expected_apple_app_id".to_string());
                } else {
                    Some(t)
                }
            }
            None => None,
        };
        let mut guard = self
            .state
            .lock()
            .map_err(|_| "mesh state lock poisoned".to_string())?;
        guard.expected_apple_app_id = cleaned;
        Ok(())
    }

    /// Return the currently configured expected Apple App ID (`<TeamID>.<BundleID>`), if any.
    pub fn expected_apple_app_id(&self) -> Option<String> {
        self.state
            .lock()
            .ok()
            .and_then(|g| g.expected_apple_app_id.clone())
    }

    /// Onboard trusted hardware attestation roots (and optional revoked serials / Apple App ID)
    /// from an X.509 `CERTIFICATE` / `PUBLIC KEY` PEM bundle or a JSON trusted-roots manifest (`P0 #1`).
    pub fn load_trusted_roots_from_pem_or_json(&self, pem_or_json: &str) -> Result<usize, String> {
        self.load_trusted_roots_from_pem_or_json_with_label(pem_or_json, None)
    }

    /// Onboard trusted hardware attestation roots from PEM or JSON using an optional `label_prefix`.
    pub fn load_trusted_roots_from_pem_or_json_with_label(
        &self,
        pem_or_json: &str,
        label_prefix: Option<&str>,
    ) -> Result<usize, String> {
        let parsed = parse_trusted_roots_pem_or_json(pem_or_json, label_prefix)?;
        let mut count = 0usize;
        for (label, cert_hex) in &parsed.trusted_root_certs_der_hex {
            let der = hex::decode(cert_hex)
                .map_err(|e| format!("invalid cert DER hex for '{label}': {e}"))?;
            self.register_trusted_attestation_root_cert_der(label, &der)?;
            count += 1;
        }
        for (label, pk_hex) in &parsed.trusted_roots_p256_hex {
            if parsed.trusted_root_certs_der_hex.contains_key(label) {
                continue;
            }
            let raw =
                hex::decode(pk_hex).map_err(|e| format!("invalid P-256 hex for '{label}': {e}"))?;
            self.register_trusted_attestation_root_p256(label, &raw)?;
            count += 1;
        }
        for (label, sha_hex) in &parsed.trusted_roots_spki_sha256 {
            if parsed.trusted_root_certs_der_hex.contains_key(label)
                || parsed.trusted_roots_p256_hex.contains_key(label)
            {
                continue;
            }
            self.register_trusted_attestation_root_spki_sha256(label, sha_hex)?;
            count += 1;
        }
        for serial in &parsed.revoked_attestation_serials {
            self.revoke_attestation_serial(serial)?;
            count += 1;
        }
        if let Some(app_id) = parsed.expected_apple_app_id {
            self.set_expected_apple_app_id(Some(app_id))?;
            count += 1;
        }
        Ok(count)
    }

    /// Export this hub's current enrolled trusted roots and revoked serials as a [`PersistedMeshTrustedRoots`] value.
    pub fn export_trusted_roots_store(&self) -> Result<PersistedMeshTrustedRoots, MeshError> {
        let guard = self
            .state
            .lock()
            .map_err(|_| MeshError::LockPoisoned("mesh lock poisoned".to_string()))?;
        Ok(PersistedMeshTrustedRoots {
            schema_version: MESH_TRUSTED_ROOTS_SCHEMA_VERSION,
            trusted_roots_spki_sha256: guard
                .trusted_attestation_roots_spki_sha256
                .iter()
                .map(|(k, v)| (k.clone(), hex::encode(v)))
                .collect(),
            trusted_roots_p256_hex: guard
                .trusted_attestation_roots_p256
                .iter()
                .map(|(k, v)| (k.clone(), hex::encode(v)))
                .collect(),
            trusted_root_certs_der_hex: guard
                .trusted_attestation_root_certs_der
                .iter()
                .map(|(k, v)| (k.clone(), hex::encode(v)))
                .collect(),
            revoked_attestation_serials: guard.revoked_attestation_serials.clone(),
            expected_apple_app_id: guard.expected_apple_app_id.clone(),
        })
    }

    /// Durably persist this hub's enrolled trusted roots & revoked serials to
    /// `<project_root>/.selfware/mesh_trusted_roots.json` (`0600`, `O_NOFOLLOW`, `nlink == 1`).
    pub fn save_trusted_roots_to_disk(&self) -> Result<PathBuf, MeshError> {
        let store = self.export_trusted_roots_store()?;
        let path = write_persisted_trusted_roots(&self.project_root, &store)?;
        if let Ok(mut guard) = self.state.lock() {
            guard.trusted_roots_load_error = None;
            guard.disk_backed_root_labels = store
                .trusted_roots_spki_sha256
                .keys()
                .chain(store.trusted_roots_p256_hex.keys())
                .chain(store.trusted_root_certs_der_hex.keys())
                .cloned()
                .collect();
            guard.disk_backed_revoked_serials =
                store.revoked_attestation_serials.into_iter().collect();
        }
        Ok(path)
    }

    /// Refresh `<project_root>/.selfware/mesh_trusted_roots.json` if present on disk, failing closed
    /// on symlink, hardlink, permission (`mode & 0o077 != 0`), or JSON/X.509 corruption.
    pub fn refresh_trusted_roots_from_disk_if_present(&self) -> Result<(), MeshError> {
        let disk_opt = match read_persisted_trusted_roots_if_present(&self.project_root) {
            Ok(opt) => opt,
            Err(err) => {
                if let Ok(mut guard) = self.state.lock() {
                    guard.trusted_roots_load_error = Some(err.clone());
                }
                return Err(err);
            }
        };
        let mut guard = self
            .state
            .lock()
            .map_err(|_| MeshError::LockPoisoned("mesh lock poisoned".to_string()))?;
        guard.trusted_roots_load_error = None;

        // Clear previously disk-loaded labels/serials that are not pinned in memory, then re-apply disk store.
        let prev_disk_labels: Vec<String> = guard.disk_backed_root_labels.drain().collect();
        for lbl in prev_disk_labels {
            if !guard.in_memory_root_labels.contains(&lbl) {
                guard.trusted_attestation_roots_p256.remove(&lbl);
                guard.trusted_attestation_roots_spki_sha256.remove(&lbl);
                guard.trusted_attestation_root_certs_der.remove(&lbl);
            }
        }
        let prev_disk_serials: Vec<String> = guard.disk_backed_revoked_serials.drain().collect();
        for ser in prev_disk_serials {
            if !guard.in_memory_revoked_serials.contains(&ser) {
                guard.revoked_attestation_serials.remove(&ser);
            }
        }

        if let Some(disk_roots) = disk_opt {
            for (label, sha_hex) in &disk_roots.trusted_roots_spki_sha256 {
                let pin = hex_decode_exact::<32>(sha_hex).map_err(|e| {
                    MeshError::PersistenceFailed(format!(
                        "invalid SPKI SHA-256 for '{label}' in {MESH_TRUSTED_ROOTS_FILENAME}: {e}"
                    ))
                })?;
                guard
                    .trusted_attestation_roots_spki_sha256
                    .insert(label.clone(), pin);
                guard.disk_backed_root_labels.insert(label.clone());
            }
            for (label, pk_hex) in &disk_roots.trusted_roots_p256_hex {
                let raw = hex::decode(pk_hex.trim()).map_err(|e| {
                    MeshError::PersistenceFailed(format!(
                        "invalid P-256 hex for '{label}' in {MESH_TRUSTED_ROOTS_FILENAME}: {e}"
                    ))
                })?;
                let norm = p256_normalize_uncompressed_pubkey(&raw).ok_or_else(|| {
                    MeshError::PersistenceFailed(format!(
                        "off-curve P-256 root '{label}' in {MESH_TRUSTED_ROOTS_FILENAME}"
                    ))
                })?;
                let spki_der = p256_spki_der_from_uncompressed(&norm);
                guard
                    .trusted_attestation_roots_spki_sha256
                    .insert(label.clone(), sha256_bytes(&spki_der));
                guard
                    .trusted_attestation_roots_p256
                    .insert(label.clone(), norm);
                guard.disk_backed_root_labels.insert(label.clone());
            }
            for (label, cert_hex) in &disk_roots.trusted_root_certs_der_hex {
                let der = hex::decode(cert_hex.trim()).map_err(|e| {
                    MeshError::PersistenceFailed(format!(
                        "invalid cert DER hex for '{label}' in {MESH_TRUSTED_ROOTS_FILENAME}: {e}"
                    ))
                })?;
                let parsed = parse_x509_der_certificate(&der).map_err(|e| {
                    MeshError::PersistenceFailed(format!(
                        "invalid X.509 cert for '{label}' in {MESH_TRUSTED_ROOTS_FILENAME}: {e}"
                    ))
                })?;
                guard
                    .trusted_attestation_roots_spki_sha256
                    .insert(label.clone(), sha256_bytes(&parsed.spki_raw));
                if let X509SubjectPublicKey::EcP256(pk) = parsed.public_key {
                    guard
                        .trusted_attestation_roots_p256
                        .insert(label.clone(), pk);
                }
                guard
                    .trusted_attestation_root_certs_der
                    .insert(label.clone(), der);
                guard.disk_backed_root_labels.insert(label.clone());
            }
            for ser in &disk_roots.revoked_attestation_serials {
                let norm = normalize_attestation_serial_hex(ser).map_err(|e| {
                    MeshError::PersistenceFailed(format!(
                        "invalid revoked serial in {MESH_TRUSTED_ROOTS_FILENAME}: {e}"
                    ))
                })?;
                guard.revoked_attestation_serials.insert(norm.clone());
                guard.disk_backed_revoked_serials.insert(norm);
            }
            if let Some(app_id) = disk_roots.expected_apple_app_id {
                let t = app_id.trim().to_string();
                if !t.is_empty() {
                    guard.expected_apple_app_id = Some(t);
                }
            }
        }
        let _ = revoke_invalidated_attested_devices_locked(&self.project_root, &mut guard);
        Ok(())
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

    /// Return `true` when LAN mesh operations are enabled, hub identity/state is healthy,
    /// and at least one active (non-revoked), hardware-attested NIST P-256 biometric device
    /// is paired and eligible to settle `POST /api/mesh/approvals/:id/decide` (`P0 #3`).
    pub fn can_originate_remote_approvals(&self) -> bool {
        let Ok(mut guard) = self.state.lock() else {
            return false;
        };
        if !guard.lan_mesh_enabled
            || guard.identity_load_error.is_some()
            || guard.persisted_load_error.is_some()
        {
            return false;
        }
        let _ = revoke_invalidated_attested_devices_locked(&self.project_root, &mut guard);
        guard
            .paired_devices
            .values()
            .any(|d| paired_device_satisfies_live_attestation_trust(&guard, d))
    }

    /// Register a live in-process [`DeviceMeshHub`] serving `workspace_root` so agents and
    /// supervised subagents in that workspace originate approvals on the exact live hub (`Audit-04`).
    pub fn register_active_for_workspace(workspace_root: &Path, hub: &Arc<Self>) {
        if workspace_root.as_os_str().is_empty() {
            return;
        }
        let key = normalize_workspace_registry_key(workspace_root);
        if let Ok(mut map) = active_workspace_mesh_hubs_registry().lock() {
            map.retain(|_, weak| weak.strong_count() > 0);
            map.insert(key, Arc::downgrade(hub));
        }
    }

    /// Construct an `Arc<DeviceMeshHub>` bound to `project_root` and register it in the live
    /// workspace registry.
    pub fn new_for_workspace(
        project_root: impl AsRef<Path>,
        upstream_endpoint: impl Into<String>,
        configured_model: impl Into<String>,
    ) -> Arc<Self> {
        let root_ref = project_root.as_ref();
        let hub = Arc::new(Self::new(root_ref, upstream_endpoint, configured_model));
        Self::register_active_for_workspace(root_ref, &hub);
        hub
    }

    /// Return the live in-process [`DeviceMeshHub`] registered for `workspace_root` (or an
    /// enclosing workspace root when operating inside a git worktree), falling back to
    /// [`Self::from_workspace_if_active`] on disk (`Audit-04`).
    pub fn active_or_persisted_for_workspace(workspace_root: &Path) -> Option<Arc<Self>> {
        if workspace_root.as_os_str().is_empty() {
            return None;
        }
        let canon = normalize_workspace_registry_key(workspace_root);
        if let Ok(mut map) = active_workspace_mesh_hubs_registry().lock() {
            map.retain(|_, weak| weak.strong_count() > 0);
            for ancestor in canon.ancestors() {
                if let Some(weak) = map.get(ancestor) {
                    if let Some(live) = weak.upgrade() {
                        return Some(live);
                    }
                }
            }
        }
        Self::from_workspace_if_active(workspace_root)
    }

    /// Load an existing on-disk workspace [`DeviceMeshHub`] without creating `.selfware/`
    /// directories, returning `Some` only if [`Self::can_originate_remote_approvals`] is `true`.
    pub fn from_workspace_if_active(workspace_root: &Path) -> Option<Arc<Self>> {
        let dot_selfware = workspace_root.join(".selfware");
        let id_path = dot_selfware.join(MESH_IDENTITY_FILENAME);
        let state_path = dot_selfware.join("mesh_vault").join(MESH_STATE_FILENAME);
        if fs::symlink_metadata(&id_path).is_err() || fs::symlink_metadata(&state_path).is_err() {
            return None;
        }
        let hub = Self::new(workspace_root, "", "");
        hub.can_originate_remote_approvals().then(|| Arc::new(hub))
    }

    /// Sweep expired `Pending` approval cards (`now_ms >= card.expires_at_ms`) into
    /// [`ApprovalCardStatus::Expired`], drop their waiters/revalidators so awaiting receivers
    /// wake immediately, and bound retained terminal cards at [`MAX_RETAINED_TERMINAL_APPROVALS`] (`P1 #7`).
    pub fn sweep_expired_approvals(&self, now_ms: u64) -> usize {
        self.state
            .lock()
            .map(|mut guard| sweep_expired_approvals_locked(&mut guard, now_ms))
            .unwrap_or(0)
    }

    /// Cancel an undecided `Pending` approval card and clean up its waiter and revalidators (`P0 #3`).
    pub fn cancel_staged_approval(&self, approval_id: &str) -> bool {
        let id = approval_id.trim();
        let Ok(mut guard) = self.state.lock() else {
            return false;
        };
        guard.approval_waiters.remove(id);
        guard.toctou_revalidators.remove(id);
        guard.workspace_file_revalidators.remove(id);
        guard.pre_dispatch_revalidators.remove(id);
        guard.committed_execution_leases.remove(id);
        guard.mutated_payload_hashes.remove(id);
        let cancelled = if let Some(card) = guard.approvals.get_mut(id) {
            if card.status == ApprovalCardStatus::Pending {
                card.status = ApprovalCardStatus::Cancelled;
                true
            } else {
                false
            }
        } else {
            false
        };
        sweep_expired_approvals_locked(&mut guard, now_unix_ms());
        cancelled
    }

    fn note_toctou_block(&self) {
        if let Ok(mut guard) = self.state.lock() {
            guard.toctou_blocks = guard.toctou_blocks.saturating_add(1);
        }
    }

    fn arm_committed_execution_lease(&self, approval_id: &str) {
        if let Ok(mut guard) = self.state.lock() {
            if let Some(lease) = guard.committed_execution_leases.get_mut(approval_id.trim()) {
                lease.armed_for_dispatch = true;
            }
        }
    }

    /// Consume the single-use armed [`ApprovedExecutionLease`] matching `(tool_name, args, workspace_root)`
    /// right before `tool_dispatch` executes the approved tool call (`P1 #7a`).
    pub fn take_armed_execution_lease_for_call(
        self: &Arc<Self>,
        tool_name: &str,
        args: &Value,
        workspace_root: &Path,
    ) -> Option<ApprovedExecutionLease> {
        let args_sha = sha256_hex(&canonicalize_json_bytes(args));
        let canon_ws = resolve_workspace_root_nofollow(workspace_root)
            .unwrap_or_else(|_| normalize_workspace_registry_key(workspace_root));
        let mut guard = self.state.lock().ok()?;
        let matched_id = guard
            .committed_execution_leases
            .iter()
            .find(|(_, lease)| {
                lease.armed_for_dispatch
                    && lease.tool_name == tool_name.trim()
                    && ct_eq(lease.canonical_args_sha256.as_bytes(), args_sha.as_bytes())
                    && lease.workspace_root == canon_ws
            })
            .map(|(id, _)| id.clone())?;
        let lease = guard.committed_execution_leases.remove(&matched_id)?;
        Some(ApprovedExecutionLease {
            hub: Arc::clone(self),
            lease,
        })
    }

    /// Discard any armed execution lease matching `(tool_name, args)` (e.g. when a `PreToolUse` hook skips execution).
    pub fn discard_armed_execution_lease_for_call(&self, tool_name: &str, args: &Value) {
        let args_sha = sha256_hex(&canonicalize_json_bytes(args));
        if let Ok(mut guard) = self.state.lock() {
            guard.committed_execution_leases.retain(|_, lease| {
                !(lease.armed_for_dispatch
                    && lease.tool_name == tool_name.trim()
                    && ct_eq(lease.canonical_args_sha256.as_bytes(), args_sha.as_bytes()))
            });
        }
    }

    fn stage_approval_internal(
        &self,
        draft: ApprovalCardDraft,
        canonical_args_sha256: Option<String>,
        workspace_path: Option<String>,
        ws_revalidator: Option<WorkspaceFileRevalidator>,
        closure_revalidator: Option<ToctouRevalidatorFn>,
        pre_dispatch_revalidator: Option<PreDispatchRevalidatorFn>,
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

        let ttl_ms = draft.ttl_ms.clamp(5_000, 900_000);
        let payload_sha256 = sha256_hex(&draft.canonical_payload);
        let mut challenge_bytes = [0u8; 16];
        rand::rng().fill_bytes(&mut challenge_bytes);
        let biometric_challenge_nonce = hex::encode(challenge_bytes);

        let initial_toctou_mode = if ws_revalidator.is_some() {
            ApprovalToctouMode::WorkspaceFiles
        } else if closure_revalidator.is_some() {
            ApprovalToctouMode::Closure
        } else {
            ApprovalToctouMode::None
        };

        let (tx, rx) = oneshot::channel();
        let mut guard = self
            .state
            .lock()
            .map_err(|_| "mesh state lock poisoned".to_string())?;
        let max_active_paired_ms = guard
            .paired_devices
            .values()
            .filter(|d| !d.revoked)
            .map(|d| d.paired_at_ms)
            .max()
            .unwrap_or(0);
        let now_ms = now_unix_ms();
        sweep_expired_approvals_locked(&mut guard, now_ms);
        let created_at_ms = now_ms.max(max_active_paired_ms);
        let card = PendingApprovalCard {
            approval_id: approval_id.clone(),
            tool_name: sanitize_display_text(&draft.tool_name, 64),
            risk_label: sanitize_display_text(&draft.risk_label, 48),
            summary: sanitize_display_text(&draft.summary, 240),
            diff_or_preview: draft.diff_or_preview.chars().take(16_384).collect(),
            payload_sha256,
            canonical_args_sha256,
            workspace_path,
            toctou_mode: initial_toctou_mode,
            biometric_challenge_nonce,
            created_at_ms,
            expires_at_ms: created_at_ms.saturating_add(ttl_ms),
            status: ApprovalCardStatus::Pending,
            resolution: None,
        };

        let active_pending = guard
            .approvals
            .iter()
            .filter(|(id, c)| c.status == ApprovalCardStatus::Pending && *id != &approval_id)
            .count();
        if active_pending >= MAX_PENDING_APPROVALS {
            return Err(format!(
                "pending remote approval capacity saturated (max {MAX_PENDING_APPROVALS})"
            ));
        }

        guard.mutated_payload_hashes.remove(&approval_id);
        guard.toctou_revalidators.remove(&approval_id);
        guard.workspace_file_revalidators.remove(&approval_id);
        guard.pre_dispatch_revalidators.remove(&approval_id);
        guard.committed_execution_leases.remove(&approval_id);
        if let Some(ws) = ws_revalidator {
            guard
                .workspace_file_revalidators
                .insert(approval_id.clone(), ws);
        } else if let Some(cl) = closure_revalidator {
            guard.toctou_revalidators.insert(approval_id.clone(), cl);
        }
        if let Some(pre) = pre_dispatch_revalidator {
            guard
                .pre_dispatch_revalidators
                .insert(approval_id.clone(), pre);
        }
        guard.approval_waiters.insert(approval_id.clone(), tx);
        guard.approvals.insert(approval_id, card.clone());
        Ok((card, rx))
    }

    /// Stage a remote [`PendingApprovalCard`] and return a oneshot receiver resolved on `/decide`.
    ///
    /// Note: `POST /api/mesh/approvals/:id/decide` fails closed (`409 approval_toctou_revalidator_missing`)
    /// unless a live decision-time revalidator has been registered via [`Self::stage_approval_with_revalidator`],
    /// [`Self::register_approval_revalidator`], [`Self::register_workspace_file_revalidator`],
    /// [`Self::register_workspace_files_revalidator`], or [`Self::register_toctou_revalidator`].
    pub fn stage_approval_with_waiter(
        &self,
        draft: ApprovalCardDraft,
    ) -> Result<(PendingApprovalCard, oneshot::Receiver<PermissionAnswer>), String> {
        self.stage_approval_internal(draft, None, None, None, None, None)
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
        self.stage_approval_internal(draft, None, None, None, Some(Arc::new(revalidator)), None)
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
            if !guard.workspace_file_revalidators.contains_key(approval_id) {
                if let Some(card) = guard.approvals.get_mut(approval_id) {
                    card.toctou_mode = ApprovalToctouMode::Closure;
                }
            }
        }
    }

    /// Alias for [`Self::register_approval_revalidator`] registering a live generic payload closure revalidator.
    pub fn register_live_payload_revalidator<F>(&self, approval_id: &str, revalidator: F)
    where
        F: Fn() -> Result<String, String> + Send + Sync + 'static,
    {
        self.register_approval_revalidator(approval_id, revalidator);
    }

    /// Register a live TOCTOU revalidator callback returning the current workspace `SHA-256` hex.
    pub fn register_toctou_revalidator<F>(&self, approval_id: &str, revalidator: F)
    where
        F: Fn() -> String + Send + Sync + 'static,
    {
        self.register_approval_revalidator(approval_id, move || Ok(revalidator()));
    }

    /// Register a live single-file workspace TOCTOU revalidator that re-reads and hashes `target_file`
    /// via `O_NOFOLLOW` together with `canonical_args` inside the decision lock right before `Decided`.
    pub fn register_workspace_file_revalidator(
        &self,
        approval_id: &str,
        target_file: impl AsRef<Path>,
        canonical_args: Vec<u8>,
    ) {
        let expected_canonical_args_sha256 = sha256_hex(&canonical_args);
        let ws = WorkspaceFileRevalidator {
            mode: WorkspaceRevalidatorMode::LegacySinglePayload {
                target_file: target_file.as_ref().to_path_buf(),
            },
            canonical_args,
            expected_canonical_args_sha256,
        };
        if let Ok(mut guard) = self.state.lock() {
            guard.toctou_revalidators.remove(approval_id);
            guard
                .workspace_file_revalidators
                .insert(approval_id.to_string(), ws);
            if let Some(card) = guard.approvals.get_mut(approval_id) {
                card.toctou_mode = ApprovalToctouMode::WorkspaceFiles;
            }
        }
    }

    /// Register a live multi-target `O_NOFOLLOW` workspace revalidator (`Present { sha256_hex }` / `Absent`)
    /// under `workspace_root`, returning the captured baseline entries (`P0 #3`).
    pub fn register_workspace_files_revalidator(
        &self,
        approval_id: &str,
        workspace_root: impl AsRef<Path>,
        target_files: &[PathBuf],
        canonical_args: Vec<u8>,
    ) -> Result<Vec<WorkspaceTargetEntry>, String> {
        let (canon_root, entries, _payload) = capture_multi_target_workspace_baseline(
            workspace_root.as_ref(),
            target_files,
            &canonical_args,
        )?;
        let expected_canonical_args_sha256 = sha256_hex(&canonical_args);
        let ws = WorkspaceFileRevalidator {
            mode: WorkspaceRevalidatorMode::MultiTarget {
                workspace_root: canon_root,
                targets: entries.clone(),
            },
            canonical_args,
            expected_canonical_args_sha256,
        };
        let mut guard = self
            .state
            .lock()
            .map_err(|_| "mesh state lock poisoned".to_string())?;
        guard.toctou_revalidators.remove(approval_id);
        guard
            .workspace_file_revalidators
            .insert(approval_id.to_string(), ws);
        if let Some(card) = guard.approvals.get_mut(approval_id) {
            card.toctou_mode = ApprovalToctouMode::WorkspaceFiles;
        }
        Ok(entries)
    }

    /// Originate an end-to-end [`StagedAgentApproval`] from a live [`crate::agent::Agent`] permission
    /// confirmation prompt, atomically attaching multi-target `O_NOFOLLOW` workspace revalidation
    /// for workspace-write tools, shell target & directory snapshot baseline + execution lease for
    /// shell tools (`P1 #7a`), or live workspace+args closure revalidation for non-file tools (`P0 #3`).
    pub fn originate_agent_tool_approval(
        self: &Arc<Self>,
        req: AgentToolApprovalRequest<'_>,
    ) -> Result<StagedAgentApproval, String> {
        Self::register_active_for_workspace(&self.project_root, self);
        self.sweep_expired_approvals(now_unix_ms());

        // P1 #7c: Re-verify live trust-store root membership and chain serial non-revocation at staging preflight!
        if !self.can_originate_remote_approvals() {
            return Err(
                "no active hardware-attested paired device passes live trust-store root and serial verification"
                    .to_string(),
            );
        }

        let canonical_args = canonicalize_json_bytes(req.args);
        let expected_args_sha = sha256_hex(&canonical_args);
        let redacted_summary = crate::safety::redact::redact_secrets(req.summary);
        let redacted_preview = crate::safety::redact::redact_secrets(req.diff_preview);
        let ttl_ms = req
            .ttl
            .map(|d| d.as_millis().min(900_000) as u64)
            .unwrap_or(DEFAULT_APPROVAL_TTL_MS)
            .clamp(5_000, 900_000);

        let tool_trimmed = req.tool_name.trim();
        let pip_freeze_writes_file = tool_trimmed == "pip_freeze"
            && req
                .args
                .as_object()
                .and_then(|o| {
                    o.get("output_file")
                        .or_else(|| o.get("output_path"))
                        .or_else(|| o.get("path"))
                })
                .and_then(Value::as_str)
                .is_some_and(|s| !s.trim().is_empty());

        let (canon_root, canonical_payload, ws_reval, cl_reval, pre_dispatch_reval) =
            if is_workspace_file_write_tool(tool_trimmed) || pip_freeze_writes_file {
                let targets =
                    extract_workspace_write_targets(tool_trimmed, req.args, req.workspace_root)?;
                let (canon_root, entries, payload) = capture_multi_target_workspace_baseline(
                    req.workspace_root,
                    &targets,
                    &canonical_args,
                )?;
                let expected_sha = sha256_hex(&payload);
                let ws = WorkspaceFileRevalidator {
                    mode: WorkspaceRevalidatorMode::MultiTarget {
                        workspace_root: canon_root.clone(),
                        targets: entries,
                    },
                    canonical_args,
                    expected_canonical_args_sha256: expected_args_sha.clone(),
                };
                let ws_for_pre = ws.clone();
                let pre_fn: PreDispatchRevalidatorFn = Arc::new(move || {
                    verify_workspace_revalidator_locked(&ws_for_pre, &expected_sha)
                });
                (canon_root, payload, Some(ws), None, Some(pre_fn))
            } else if is_shell_execution_tool(tool_trimmed) {
                let (canon_root, shell_snap, payload) = capture_shell_workspace_baseline(
                    req.workspace_root,
                    tool_trimmed,
                    req.args,
                    &canonical_args,
                )?;
                let expected_payload_sha = sha256_hex(&payload);
                let snap_for_decide = shell_snap.clone();
                let tool_for_decide = tool_trimmed.to_string();
                let args_for_decide = canonical_args.clone();
                let exp_args_for_decide = expected_args_sha.clone();
                let closure: ToctouRevalidatorFn = Arc::new(move || {
                    verify_shell_workspace_snapshot_live(
                        &snap_for_decide,
                        &tool_for_decide,
                        &args_for_decide,
                        &exp_args_for_decide,
                    )
                });

                let tool_for_pre = tool_trimmed.to_string();
                let args_for_pre = canonical_args;
                let exp_args_for_pre = expected_args_sha.clone();
                let pre_fn: PreDispatchRevalidatorFn = Arc::new(move || {
                    let live_sha = verify_shell_workspace_snapshot_live(
                        &shell_snap,
                        &tool_for_pre,
                        &args_for_pre,
                        &exp_args_for_pre,
                    )?;
                    if !ct_eq(live_sha.as_bytes(), expected_payload_sha.as_bytes()) {
                        return Err("shell workspace baseline digest drifted before shell spawn"
                            .to_string());
                    }
                    Ok(())
                });
                (canon_root, payload, None, Some(closure), Some(pre_fn))
            } else {
                let canon_root = resolve_workspace_root_nofollow(req.workspace_root)?;
                let payload = encode_generic_tool_approval_payload(
                    &canon_root,
                    tool_trimmed,
                    &canonical_args,
                );
                let expected_payload_sha = sha256_hex(&payload);
                let expected_root = canon_root.clone();
                let tool_owned = tool_trimmed.to_string();
                let args_clone = canonical_args;
                let exp_args_sha_clone = expected_args_sha.clone();
                let closure: ToctouRevalidatorFn = Arc::new(move || {
                    let live_root = resolve_workspace_root_nofollow(&expected_root)?;
                    if live_root != expected_root {
                        return Err(format!(
                            "workspace_root '{}' changed since approval was staged",
                            expected_root.display()
                        ));
                    }
                    let live_args_sha = sha256_hex(&args_clone);
                    if !ct_eq(live_args_sha.as_bytes(), exp_args_sha_clone.as_bytes()) {
                        return Err("canonical tool arguments SHA-256 diverged".to_string());
                    }
                    let live_payload =
                        encode_generic_tool_approval_payload(&live_root, &tool_owned, &args_clone);
                    Ok(sha256_hex(&live_payload))
                });
                let closure_for_pre = Arc::clone(&closure);
                let pre_fn: PreDispatchRevalidatorFn = Arc::new(move || {
                    let live_sha = closure_for_pre()?;
                    if !ct_eq(live_sha.as_bytes(), expected_payload_sha.as_bytes()) {
                        return Err(
                            "generic approval payload digest drifted before tool dispatch"
                                .to_string(),
                        );
                    }
                    Ok(())
                });
                (canon_root, payload, None, Some(closure), Some(pre_fn))
            };

        let redacted_ws_path =
            crate::safety::redact::redact_secrets(&canon_root.to_string_lossy()).into_owned();
        let (card, rx) = self.stage_approval_internal(
            ApprovalCardDraft {
                approval_id: String::new(),
                tool_name: tool_trimmed.to_string(),
                risk_label: req.risk_label.to_string(),
                summary: redacted_summary.into_owned(),
                diff_or_preview: redacted_preview.into_owned(),
                canonical_payload,
                ttl_ms,
            },
            Some(expected_args_sha),
            Some(redacted_ws_path),
            ws_reval,
            cl_reval,
            pre_dispatch_reval,
        )?;

        Ok(StagedAgentApproval {
            hub: Arc::clone(self),
            card,
            rx: Some(rx),
            settled: false,
        })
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

    /// Inspect a staged [`PendingApprovalCard`] by `approval_id` (sweeping expired pending cards first).
    pub fn get_approval_card(&self, approval_id: &str) -> Option<PendingApprovalCard> {
        self.state.lock().ok().and_then(|mut guard| {
            sweep_expired_approvals_locked(&mut guard, now_unix_ms());
            guard.approvals.get(approval_id).cloned()
        })
    }

    /// Return a current [`MeshTelemetrySnapshot`] (`cloud_bytes_sent` is strictly `0`).
    pub fn telemetry(&self) -> MeshTelemetrySnapshot {
        match self.state.lock() {
            Ok(mut guard) => {
                sweep_expired_approvals_locked(&mut guard, now_unix_ms());
                MeshTelemetrySnapshot {
                    paired_device_count: guard.paired_devices.len(),
                    cloud_bytes_sent: 0,
                    lan_bytes_received: guard.lan_bytes_received,
                    lan_bytes_sent: guard.lan_bytes_sent,
                    cloud_egress_blocks: guard.cloud_egress_blocks,
                    totp_replay_blocks: guard.totp_replay_blocks,
                    toctou_blocks: guard.toctou_blocks,
                    synced_vault_artifacts: guard.vault_versions.len(),
                }
            }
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

fn sanitize_root_label_slug(
    raw: &str,
    fallback_hex: &str,
    idx: usize,
    total: usize,
) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        let short = &fallback_hex[..fallback_hex.len().min(12)];
        return Ok(format!("pem_root_{short}"));
    }
    let candidate = if total > 1 {
        format!("{trimmed}_{}", idx + 1)
    } else {
        trimmed.to_string()
    };
    if !validate_slug_id(&candidate, 2, 64) {
        return Err(format!("invalid attestation root label slug '{candidate}'"));
    }
    Ok(candidate)
}

/// Parse a PEM bundle (`CERTIFICATE` / `PUBLIC KEY`) or JSON trusted-roots manifest into a
/// validated [`PersistedMeshTrustedRoots`] structure without mutating disk.
pub fn parse_trusted_roots_pem_or_json(
    pem_or_json: &str,
    label_prefix: Option<&str>,
) -> Result<PersistedMeshTrustedRoots, String> {
    let trimmed = pem_or_json.trim();
    if trimmed.is_empty() {
        return Err("empty PEM or JSON trusted roots input".to_string());
    }
    let mut store = PersistedMeshTrustedRoots::default();

    if trimmed.contains("-----BEGIN ") {
        if trimmed.contains("PRIVATE KEY-----") {
            return Err(
                "refusing private key PEM block in trusted attestation root onboarding".to_string(),
            );
        }
        let mut blocks: Vec<(&str, String)> = Vec::new();
        let mut rest = trimmed;
        while let Some(begin_pos) = rest.find("-----BEGIN ") {
            let after_begin = &rest[begin_pos + "-----BEGIN ".len()..];
            let Some(hdr_end) = after_begin.find("-----") else {
                return Err("malformed PEM BEGIN header".to_string());
            };
            let kind = after_begin[..hdr_end].trim();
            let body_start = &after_begin[hdr_end + 5..];
            let end_marker = format!("-----END {kind}-----");
            let Some(end_pos) = body_start.find(&end_marker) else {
                return Err(format!("missing PEM footer '{end_marker}'"));
            };
            let b64_body = body_start[..end_pos].trim().to_string();
            blocks.push((kind, b64_body));
            rest = &body_start[end_pos + end_marker.len()..];
        }
        if blocks.is_empty() {
            return Err("no PEM blocks found".to_string());
        }
        let total = blocks.len();
        let prefix = label_prefix.unwrap_or("");
        for (idx, (kind, b64)) in blocks.into_iter().enumerate() {
            let der = base64_decode_flexible(&b64)
                .map_err(|e| format!("invalid base64 in PEM block[{idx}] ({kind}): {e}"))?;
            match kind {
                "CERTIFICATE" => {
                    let cert = parse_x509_der_certificate(&der)
                        .map_err(|e| format!("invalid X.509 CERTIFICATE PEM block[{idx}]: {e}"))?;
                    if cert.issuer_raw == cert.subject_raw
                        && !verify_x509_cert_signature(&cert, &cert.public_key)
                    {
                        return Err(format!(
                            "X.509 CERTIFICATE PEM block[{idx}] failed self-signature verification"
                        ));
                    }
                    let spki_sha_hex = sha256_hex(&cert.spki_raw);
                    let label = sanitize_root_label_slug(prefix, &spki_sha_hex, idx, total)?;
                    store
                        .trusted_roots_spki_sha256
                        .insert(label.clone(), spki_sha_hex);
                    if let X509SubjectPublicKey::EcP256(pk) = cert.public_key {
                        store
                            .trusted_roots_p256_hex
                            .insert(label.clone(), hex::encode(pk));
                    }
                    store
                        .trusted_root_certs_der_hex
                        .insert(label, hex::encode(&der));
                }
                "PUBLIC KEY" => {
                    let (spki_raw, parsed_pk, tail) = parse_x509_spki_der(&der)
                        .map_err(|e| format!("invalid SPKI PUBLIC KEY PEM block[{idx}]: {e}"))?;
                    if !tail.is_empty() {
                        return Err(format!(
                            "trailing bytes after SPKI PUBLIC KEY PEM block[{idx}]"
                        ));
                    }
                    let spki_sha_hex = sha256_hex(spki_raw);
                    let label = sanitize_root_label_slug(prefix, &spki_sha_hex, idx, total)?;
                    store
                        .trusted_roots_spki_sha256
                        .insert(label.clone(), spki_sha_hex);
                    if let X509SubjectPublicKey::EcP256(pk) = parsed_pk {
                        store.trusted_roots_p256_hex.insert(label, hex::encode(pk));
                    }
                }
                other => {
                    return Err(format!(
                        "unsupported PEM block type '{other}' (expected CERTIFICATE or PUBLIC KEY)"
                    ));
                }
            }
        }
        return Ok(store);
    }

    let val: Value = serde_json::from_str(trimmed)
        .map_err(|e| format!("invalid trusted roots JSON or PEM: {e}"))?;

    fn ingest_entry_obj(
        store: &mut PersistedMeshTrustedRoots,
        label: &str,
        entry: &serde_json::Map<String, Value>,
    ) -> Result<(), String> {
        let lbl = label.trim();
        if !validate_slug_id(lbl, 2, 64) {
            return Err(format!("invalid attestation root label slug '{lbl}'"));
        }
        let mut matched = false;
        if let Some(pem_s) = entry.get("pem").and_then(Value::as_str) {
            let sub = parse_trusted_roots_pem_or_json(pem_s, Some(lbl))?;
            store
                .trusted_roots_spki_sha256
                .extend(sub.trusted_roots_spki_sha256);
            store
                .trusted_roots_p256_hex
                .extend(sub.trusted_roots_p256_hex);
            store
                .trusted_root_certs_der_hex
                .extend(sub.trusted_root_certs_der_hex);
            matched = true;
        }
        if let Some(cert_hex) = entry.get("cert_der_hex").and_then(Value::as_str) {
            let der = hex::decode(cert_hex.trim())
                .map_err(|e| format!("invalid cert_der_hex for '{lbl}': {e}"))?;
            let cert = parse_x509_der_certificate(&der)
                .map_err(|e| format!("invalid X.509 cert_der_hex for '{lbl}': {e}"))?;
            store
                .trusted_roots_spki_sha256
                .insert(lbl.to_string(), sha256_hex(&cert.spki_raw));
            if let X509SubjectPublicKey::EcP256(pk) = cert.public_key {
                store
                    .trusted_roots_p256_hex
                    .insert(lbl.to_string(), hex::encode(pk));
            }
            store
                .trusted_root_certs_der_hex
                .insert(lbl.to_string(), hex::encode(&der));
            matched = true;
        }
        if let Some(p256_hex) = entry
            .get("p256_pubkey_hex")
            .or_else(|| entry.get("pubkey_hex"))
            .and_then(Value::as_str)
        {
            let raw = hex::decode(p256_hex.trim())
                .map_err(|e| format!("invalid p256_pubkey_hex for '{lbl}': {e}"))?;
            let norm = p256_normalize_uncompressed_pubkey(&raw)
                .ok_or_else(|| format!("off-curve P-256 root key for '{lbl}'"))?;
            let spki = p256_spki_der_from_uncompressed(&norm);
            store
                .trusted_roots_spki_sha256
                .insert(lbl.to_string(), sha256_hex(&spki));
            store
                .trusted_roots_p256_hex
                .insert(lbl.to_string(), hex::encode(norm));
            matched = true;
        }
        if let Some(spki_hex) = entry
            .get("spki_sha256")
            .or_else(|| entry.get("spki_sha256_hex"))
            .and_then(Value::as_str)
        {
            let pin = hex_decode_exact::<32>(spki_hex)?;
            if ct_eq(&pin, &[0u8; 32]) {
                return Err(format!("all-zero SPKI SHA-256 rejected for '{lbl}'"));
            }
            store
                .trusted_roots_spki_sha256
                .insert(lbl.to_string(), hex::encode(pin));
            matched = true;
        }
        if !matched {
            return Err(format!(
                "root object '{lbl}' missing pem, cert_der_hex, p256_pubkey_hex, or spki_sha256"
            ));
        }
        Ok(())
    }

    if let Some(arr) = val.as_array() {
        if arr.is_empty() {
            return Err("trusted roots JSON array must not be empty".to_string());
        }
        for (idx, item) in arr.iter().enumerate() {
            let Some(obj) = item.as_object() else {
                return Err(format!("roots[{idx}] must be a JSON object"));
            };
            let lbl = obj
                .get("label")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("roots[{idx}] missing 'label'"))?;
            ingest_entry_obj(&mut store, lbl, obj)?;
        }
        return Ok(store);
    }

    let Some(obj) = val.as_object() else {
        return Err("trusted roots JSON must be an object or array".to_string());
    };
    if let Some(sv) = obj.get("schema_version").and_then(Value::as_u64) {
        if sv != u64::from(MESH_TRUSTED_ROOTS_SCHEMA_VERSION) {
            return Err(format!(
                "unsupported mesh_trusted_roots schema_version {sv} (expected {MESH_TRUSTED_ROOTS_SCHEMA_VERSION})"
            ));
        }
    }
    let mut loaded_any = false;
    if let Some(spki_map) = obj
        .get("trusted_roots_spki_sha256")
        .and_then(Value::as_object)
    {
        for (lbl, v) in spki_map {
            if !validate_slug_id(lbl, 2, 64) {
                return Err(format!("invalid attestation root label slug '{lbl}'"));
            }
            let hex_s = v
                .as_str()
                .ok_or_else(|| format!("trusted_roots_spki_sha256['{lbl}'] must be string"))?;
            let pin = hex_decode_exact::<32>(hex_s)?;
            if ct_eq(&pin, &[0u8; 32]) {
                return Err(format!("all-zero SPKI SHA-256 rejected for '{lbl}'"));
            }
            store
                .trusted_roots_spki_sha256
                .insert(lbl.clone(), hex::encode(pin));
            loaded_any = true;
        }
    }
    if let Some(p256_map) = obj.get("trusted_roots_p256_hex").and_then(Value::as_object) {
        for (lbl, v) in p256_map {
            if !validate_slug_id(lbl, 2, 64) {
                return Err(format!("invalid attestation root label slug '{lbl}'"));
            }
            let hex_s = v
                .as_str()
                .ok_or_else(|| format!("trusted_roots_p256_hex['{lbl}'] must be string"))?;
            let raw = hex::decode(hex_s.trim())
                .map_err(|e| format!("invalid hex in trusted_roots_p256_hex['{lbl}']: {e}"))?;
            let norm = p256_normalize_uncompressed_pubkey(&raw).ok_or_else(|| {
                format!("off-curve P-256 root in trusted_roots_p256_hex['{lbl}']")
            })?;
            let spki = p256_spki_der_from_uncompressed(&norm);
            store
                .trusted_roots_spki_sha256
                .insert(lbl.clone(), sha256_hex(&spki));
            store
                .trusted_roots_p256_hex
                .insert(lbl.clone(), hex::encode(norm));
            loaded_any = true;
        }
    }
    if let Some(certs_map) = obj
        .get("trusted_root_certs_der_hex")
        .and_then(Value::as_object)
    {
        for (lbl, v) in certs_map {
            if !validate_slug_id(lbl, 2, 64) {
                return Err(format!("invalid attestation root label slug '{lbl}'"));
            }
            let hex_s = v
                .as_str()
                .ok_or_else(|| format!("trusted_root_certs_der_hex['{lbl}'] must be string"))?;
            let der = hex::decode(hex_s.trim())
                .map_err(|e| format!("invalid hex in trusted_root_certs_der_hex['{lbl}']: {e}"))?;
            let cert = parse_x509_der_certificate(&der).map_err(|e| {
                format!("invalid X.509 cert in trusted_root_certs_der_hex['{lbl}']: {e}")
            })?;
            store
                .trusted_roots_spki_sha256
                .insert(lbl.clone(), sha256_hex(&cert.spki_raw));
            if let X509SubjectPublicKey::EcP256(pk) = cert.public_key {
                store
                    .trusted_roots_p256_hex
                    .insert(lbl.clone(), hex::encode(pk));
            }
            store
                .trusted_root_certs_der_hex
                .insert(lbl.clone(), hex::encode(&der));
            loaded_any = true;
        }
    }
    if let Some(pem_map) = obj.get("trusted_root_certs_pem").and_then(Value::as_object) {
        for (lbl, v) in pem_map {
            let pem_s = v
                .as_str()
                .ok_or_else(|| format!("trusted_root_certs_pem['{lbl}'] must be string"))?;
            let sub = parse_trusted_roots_pem_or_json(pem_s, Some(lbl))?;
            store
                .trusted_roots_spki_sha256
                .extend(sub.trusted_roots_spki_sha256);
            store
                .trusted_roots_p256_hex
                .extend(sub.trusted_roots_p256_hex);
            store
                .trusted_root_certs_der_hex
                .extend(sub.trusted_root_certs_der_hex);
            loaded_any = true;
        }
    }
    if let Some(roots_arr) = obj.get("roots").and_then(Value::as_array) {
        for (idx, item) in roots_arr.iter().enumerate() {
            let Some(r_obj) = item.as_object() else {
                return Err(format!("roots[{idx}] must be an object"));
            };
            let lbl = r_obj
                .get("label")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("roots[{idx}] missing 'label'"))?;
            ingest_entry_obj(&mut store, lbl, r_obj)?;
            loaded_any = true;
        }
    }
    if let Some(rev_arr) = obj
        .get("revoked_attestation_serials")
        .and_then(Value::as_array)
    {
        for item in rev_arr {
            let s = item.as_str().ok_or_else(|| {
                "revoked_attestation_serials items must be hex strings".to_string()
            })?;
            let norm = normalize_attestation_serial_hex(s)?;
            store.revoked_attestation_serials.insert(norm);
            loaded_any = true;
        }
    }
    if let Some(app_id_val) = obj.get("expected_apple_app_id") {
        if !app_id_val.is_null() {
            let s = app_id_val
                .as_str()
                .ok_or_else(|| "expected_apple_app_id must be a string or null".to_string())?
                .trim();
            if !s.is_empty() {
                if s.len() > 256 || s.chars().any(char::is_control) {
                    return Err("invalid expected_apple_app_id".to_string());
                }
                store.expected_apple_app_id = Some(s.to_string());
                loaded_any = true;
            }
        }
    }
    if !loaded_any
        && !obj.contains_key("trusted_roots_spki_sha256")
        && !obj.contains_key("trusted_roots_p256_hex")
        && !obj.contains_key("revoked_attestation_serials")
    {
        return Err(
            "trusted roots JSON contained no recognized roots or serial fields".to_string(),
        );
    }
    Ok(store)
}

/// Read and validate `<project_root>/.selfware/mesh_trusted_roots.json` via `O_NOFOLLOW` if present.
pub fn read_persisted_trusted_roots_if_present(
    project_root: &Path,
) -> Result<Option<PersistedMeshTrustedRoots>, MeshError> {
    let dot_selfware = project_root.join(".selfware");
    match fs::symlink_metadata(project_root) {
        Ok(sym) => {
            if sym.file_type().is_symlink() || !sym.file_type().is_dir() {
                return Err(MeshError::SafetyRejected {
                    code: "trusted_roots_storage_rejected",
                    detail: format!(
                        "refusing symlinked or non-directory project_root '{}'",
                        project_root.display()
                    ),
                });
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(MeshError::PersistenceFailed(format!(
                "failed inspecting project_root '{}': {e}",
                project_root.display()
            )));
        }
    }
    validate_no_symlink_ancestors(&dot_selfware)?;
    if !check_existing_dir_no_symlink(&dot_selfware)? {
        return Ok(None);
    }
    let roots_path = dot_selfware.join(MESH_TRUSTED_ROOTS_FILENAME);
    match fs::symlink_metadata(&roots_path) {
        Ok(sym) => {
            if sym.file_type().is_symlink() || !sym.file_type().is_file() {
                return Err(MeshError::SafetyRejected {
                    code: "trusted_roots_storage_rejected",
                    detail: format!(
                        "refusing symlinked or non-regular trusted roots store '{}'",
                        roots_path.display()
                    ),
                });
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if sym.nlink() != 1 || sym.uid() != unsafe { libc::geteuid() } {
                    return Err(MeshError::SafetyRejected {
                        code: "trusted_roots_storage_rejected",
                        detail: format!(
                            "refusing hardlinked or foreign-owned trusted roots store '{}'",
                            roots_path.display()
                        ),
                    });
                }
                if (sym.mode() & 0o077) != 0 {
                    return Err(MeshError::SafetyRejected {
                        code: "trusted_roots_permissions_rejected",
                        detail: format!(
                            "refusing group/world-accessible trusted roots store '{}' (mode {:04o}; expected 0600)",
                            roots_path.display(),
                            sym.mode() & 0o777
                        ),
                    });
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(MeshError::PersistenceFailed(format!(
                "failed inspecting trusted roots store '{}': {e}",
                roots_path.display()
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
    let file = opts.open(&roots_path).map_err(|e| {
        MeshError::PersistenceFailed(format!(
            "failed opening trusted roots store '{}': {e}",
            roots_path.display()
        ))
    })?;
    let meta = file.metadata().map_err(|e| {
        MeshError::PersistenceFailed(format!(
            "failed stating trusted roots store '{}': {e}",
            roots_path.display()
        ))
    })?;
    if !meta.file_type().is_file() {
        return Err(MeshError::SafetyRejected {
            code: "trusted_roots_storage_rejected",
            detail: format!(
                "refusing non-regular trusted roots store '{}'",
                roots_path.display()
            ),
        });
    }
    if meta.len() > MAX_MESH_TRUSTED_ROOTS_FILE_BYTES {
        return Err(MeshError::PersistenceFailed(format!(
            "trusted roots store '{}' exceeds {} byte limit",
            roots_path.display(),
            MAX_MESH_TRUSTED_ROOTS_FILE_BYTES
        )));
    }
    let mut buf = Vec::with_capacity(meta.len() as usize);
    file.take(MAX_MESH_TRUSTED_ROOTS_FILE_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|e| {
            MeshError::PersistenceFailed(format!(
                "failed reading trusted roots store '{}': {e}",
                roots_path.display()
            ))
        })?;
    if buf.len() as u64 > MAX_MESH_TRUSTED_ROOTS_FILE_BYTES {
        return Err(MeshError::PersistenceFailed(format!(
            "trusted roots store '{}' grew past {} byte limit",
            roots_path.display(),
            MAX_MESH_TRUSTED_ROOTS_FILE_BYTES
        )));
    }
    let raw_str = std::str::from_utf8(&buf).map_err(|e| {
        MeshError::PersistenceFailed(format!(
            "invalid UTF-8 in trusted roots store '{}': {e}",
            roots_path.display()
        ))
    })?;
    let parsed = parse_trusted_roots_pem_or_json(raw_str, None).map_err(|e| {
        MeshError::PersistenceFailed(format!(
            "corrupt trusted roots store '{}': {e}",
            roots_path.display()
        ))
    })?;
    Ok(Some(parsed))
}

/// Atomically persist `<project_root>/.selfware/mesh_trusted_roots.json` (`0600`, `O_NOFOLLOW`, `nlink == 1`).
pub fn write_persisted_trusted_roots(
    project_root: &Path,
    store: &PersistedMeshTrustedRoots,
) -> Result<PathBuf, MeshError> {
    let dot_selfware = project_root.join(".selfware");
    validate_no_symlink_ancestors(&dot_selfware)?;
    match fs::symlink_metadata(project_root) {
        Ok(sym) => {
            if sym.file_type().is_symlink() || !sym.file_type().is_dir() {
                return Err(MeshError::SafetyRejected {
                    code: "trusted_roots_storage_rejected",
                    detail: format!(
                        "refusing symlinked or non-directory project_root '{}'",
                        project_root.display()
                    ),
                });
            }
        }
        Err(e) => {
            return Err(MeshError::PersistenceFailed(format!(
                "project_root '{}' unavailable: {e}",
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
    let _flock_guard = acquire_mesh_flock_named(&dot_selfware, MESH_TRUSTED_ROOTS_LOCK_FILENAME)?;

    let mut bytes = serde_json::to_vec_pretty(store).map_err(|e| {
        MeshError::PersistenceFailed(format!("failed serializing mesh_trusted_roots.json: {e}"))
    })?;
    bytes.push(b'\n');
    atomic_write_regular_file(&dot_selfware, MESH_TRUSTED_ROOTS_FILENAME, &bytes)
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
    next_pairing_generation: u64,
    paired_devices: &BTreeMap<String, PairedDevice>,
    attest: &PersistedAttestationSnapshot,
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
    let trusted_attestation_roots_p256_hex = attest
        .roots_p256
        .iter()
        .map(|(k, v)| (k.clone(), hex::encode(v)))
        .collect();
    let trusted_attestation_roots_spki_sha256_hex = attest
        .roots_spki_sha256
        .iter()
        .map(|(k, v)| (k.clone(), hex::encode(v)))
        .collect();
    let trusted_attestation_root_certs_der_hex = attest
        .root_certs_der
        .iter()
        .map(|(k, v)| (k.clone(), hex::encode(v)))
        .collect();
    PersistedMeshState {
        schema_version: MESH_STATE_SCHEMA_VERSION,
        state_version,
        next_pairing_generation,
        paired_devices: paired_devices.clone(),
        trusted_attestation_roots_p256_hex,
        trusted_attestation_roots_spki_sha256_hex,
        trusted_attestation_root_certs_der_hex,
        revoked_attestation_serials: attest.revoked_serials.clone(),
        expected_apple_app_id: attest.expected_apple_app_id.clone(),
        highest_consumed_totp_step,
        device_pairing_watermarks_ms: attest.device_pairing_watermarks_ms.clone(),
        pubkey_pairing_watermarks_ms: attest.pubkey_pairing_watermarks_ms.clone(),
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
        for (dev_id, &wm) in &disk.device_pairing_watermarks_ms {
            guard
                .device_pairing_watermarks_ms
                .entry(dev_id.clone())
                .and_modify(|cur| *cur = (*cur).max(wm))
                .or_insert(wm);
        }
        for (pk, &wm) in &disk.pubkey_pairing_watermarks_ms {
            guard
                .pubkey_pairing_watermarks_ms
                .entry(pk.clone())
                .and_modify(|cur| *cur = (*cur).max(wm))
                .or_insert(wm);
        }
        for (dev_id, dev) in &guard.paired_devices {
            guard
                .device_pairing_watermarks_ms
                .entry(dev_id.clone())
                .and_modify(|cur| *cur = (*cur).max(dev.paired_at_ms))
                .or_insert(dev.paired_at_ms);
            if !dev.public_key_hex.trim().is_empty() {
                guard
                    .pubkey_pairing_watermarks_ms
                    .entry(dev.public_key_hex.trim().to_ascii_lowercase())
                    .and_modify(|cur| *cur = (*cur).max(dev.paired_at_ms))
                    .or_insert(dev.paired_at_ms);
            }
        }
        let max_dev_gen = guard
            .paired_devices
            .values()
            .map(|d| d.pairing_generation)
            .max()
            .unwrap_or(0);
        guard.next_pairing_generation = guard
            .next_pairing_generation
            .max(disk.next_pairing_generation)
            .max(max_dev_gen)
            .max(disk.state_version);
        for (label, pk_hex) in &disk.trusted_attestation_roots_p256_hex {
            if let Ok(raw) = hex::decode(pk_hex.trim()) {
                if let Some(norm) = p256_normalize_uncompressed_pubkey(&raw) {
                    let spki_der = p256_spki_der_from_uncompressed(&norm);
                    guard
                        .trusted_attestation_roots_spki_sha256
                        .insert(label.clone(), sha256_bytes(&spki_der));
                    guard
                        .trusted_attestation_roots_p256
                        .insert(label.clone(), norm);
                }
            }
        }
        for (label, sha_hex) in &disk.trusted_attestation_roots_spki_sha256_hex {
            if let Ok(pin) = hex_decode_exact::<32>(sha_hex) {
                guard
                    .trusted_attestation_roots_spki_sha256
                    .insert(label.clone(), pin);
            }
        }
        for (label, cert_hex) in &disk.trusted_attestation_root_certs_der_hex {
            if let Ok(der) = hex::decode(cert_hex.trim()) {
                if let Ok(parsed) = parse_x509_der_certificate(&der) {
                    guard
                        .trusted_attestation_roots_spki_sha256
                        .insert(label.clone(), sha256_bytes(&parsed.spki_raw));
                    if let X509SubjectPublicKey::EcP256(pk) = parsed.public_key {
                        guard
                            .trusted_attestation_roots_p256
                            .insert(label.clone(), pk);
                    }
                    guard
                        .trusted_attestation_root_certs_der
                        .insert(label.clone(), der);
                }
            }
        }
        for ser in &disk.revoked_attestation_serials {
            if let Ok(norm) = normalize_attestation_serial_hex(ser) {
                guard.revoked_attestation_serials.insert(norm);
            }
        }
        if let Some(ref app_id) = disk.expected_apple_app_id {
            let t = app_id.trim();
            if !t.is_empty() {
                guard.expected_apple_app_id = Some(t.to_string());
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
    DeviceMeshHub::register_active_for_workspace(&hub.project_root, &hub);
    mesh_router().with_state(hub)
}

/// Build a standalone `Router` mounting `/api/mesh/*` behind [`enforce_lan_surface_isolation`].
pub fn standalone_router(hub: Arc<DeviceMeshHub>) -> Router {
    DeviceMeshHub::register_active_for_workspace(&hub.project_root, &hub);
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

    // P0 #1: Refresh `<project_root>/.selfware/mesh_trusted_roots.json` (fail closed if corrupt/symlinked)
    // and verify platform hardware biometric attestation envelope against enrolled roots & serial blocklist!
    hub.refresh_trusted_roots_from_disk_if_present()
        .map_err(MeshError::into_api_error)?;

    struct VerifiedPairBiometric {
        legacy_ed25519_pk: Option<[u8; 32]>,
        p256_uncompressed_pk: Option<[u8; 65]>,
        attestation_root_p256: Option<[u8; 65]>,
        attestation_root_spki_sha256: Option<[u8; 32]>,
        attestation_format: Option<String>,
        chain_serials_hex: Vec<String>,
        provenance: Option<String>,
        hardware_attested: bool,
    }

    let pair_bio: VerifiedPairBiometric = if let Some(ref attest_env) =
        body.biometric_hardware_attestation
    {
        let (roots_p256_vec, roots_spki_vec, root_certs_vec, revoked_set, expected_rp_hash) = {
            let guard = hub.state.lock().map_err(|_| {
                mesh_error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "lock_poisoned",
                    "mesh lock poisoned",
                )
            })?;
            if let Some(ref err) = guard.trusted_roots_load_error {
                return Err(err.clone().into_api_error());
            }
            let rp_hash = guard
                .expected_apple_app_id
                .as_deref()
                .map(|id| sha256_bytes(id.trim().as_bytes()));
            (
                guard
                    .trusted_attestation_roots_p256
                    .values()
                    .copied()
                    .collect::<Vec<_>>(),
                guard
                    .trusted_attestation_roots_spki_sha256
                    .values()
                    .copied()
                    .collect::<Vec<_>>(),
                guard
                    .trusted_attestation_root_certs_der
                    .values()
                    .cloned()
                    .collect::<Vec<_>>(),
                guard.revoked_attestation_serials.clone(),
                rp_hash,
            )
        };

        let policy = AttestationVerificationPolicy {
            now_unix_secs: (now_ms / 1000) as i64,
            trusted_roots_p256: &roots_p256_vec,
            trusted_roots_spki_sha256: &roots_spki_vec,
            trusted_root_certs_der: &root_certs_vec,
            require_enrolled_root: true,
            revoked_serials: &revoked_set,
            expected_apple_rp_id_hash: expected_rp_hash,
        };

        let verified = attest_env
            .verify_for_device_with_policy(device_id, &platform, &policy)
            .map_err(|e| {
                mesh_error(
                    StatusCode::FORBIDDEN,
                    "biometric_hardware_attestation_required",
                    e,
                )
            })?;
        let bio_p256 = verified.biometric_p256_uncompressed;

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
            attestation_root_p256: verified.root_p256_uncompressed,
            attestation_root_spki_sha256: Some(verified.root_spki_sha256),
            attestation_format: Some(verified.attestation_format.to_string()),
            chain_serials_hex: verified.chain_serials_hex,
            provenance: Some(verified.canonical_provenance.to_string()),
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
            attestation_root_spki_sha256: None,
            attestation_format: None,
            chain_serials_hex: Vec::new(),
            provenance: None,
            hardware_attested: false,
        }
    } else {
        VerifiedPairBiometric {
            legacy_ed25519_pk: None,
            p256_uncompressed_pk: None,
            attestation_root_p256: None,
            attestation_root_spki_sha256: None,
            attestation_format: None,
            chain_serials_hex: Vec::new(),
            provenance: None,
            hardware_attested: false,
        }
    };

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

                // Re-verify root membership & serial non-revocation inside exclusive lock!
                if pair_bio.hardware_attested {
                    for ser in &pair_bio.chain_serials_hex {
                        if guard.revoked_attestation_serials.contains(ser) {
                            return Err(MeshError::SafetyRejected {
                                code: "biometric_hardware_attestation_required",
                                detail: format!(
                                    "attestation certificate serial '{ser}' is revoked"
                                ),
                            });
                        }
                    }
                    let root_still_trusted = pair_bio
                        .attestation_root_spki_sha256
                        .is_some_and(|pin| {
                            guard
                                .trusted_attestation_roots_spki_sha256
                                .values()
                                .any(|t| ct_eq(t, &pin))
                        })
                        || pair_bio.attestation_root_p256.is_some_and(|rpk| {
                            guard
                                .trusted_attestation_roots_p256
                                .values()
                                .any(|t| ct_eq(t, &rpk))
                        });
                    if !root_still_trusted {
                        return Err(MeshError::SafetyRejected {
                            code: "biometric_hardware_attestation_required",
                            detail: "attestation root is not enrolled in DeviceMeshHub trusted hardware attestation roots".to_string(),
                        });
                    }
                }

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
                let mut effective_bio_fmt = pair_bio.attestation_format.clone();
                let mut effective_bio_root_hex = pair_bio.attestation_root_p256.map(hex::encode);
                let mut effective_bio_root_spki_hex =
                    pair_bio.attestation_root_spki_sha256.map(hex::encode);
                let mut effective_bio_chain_serials = if pair_bio.hardware_attested {
                    pair_bio.chain_serials_hex.clone()
                } else {
                    Vec::new()
                };
                let mut effective_bio_attested = pair_bio.hardware_attested;
                let mut prev_pairing_gen = 0u64;
                if let Some(existing) = guard.paired_devices.get(&device_id_owned) {
                    prev_pairing_gen = existing.pairing_generation;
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
                    if (existing.biometric_p256_public_key.is_some()
                        && pair_bio.legacy_ed25519_pk.is_some())
                        || (existing.biometric_public_key.is_some()
                            && pair_bio.p256_uncompressed_pk.is_some())
                    {
                        return Err(MeshError::Conflict {
                            code: "device_key_pin_mismatch",
                            detail: "device_id is already pinned to a different biometric public key algorithm"
                                .to_string(),
                        });
                    }
                    if !pair_bio.hardware_attested
                        && effective_bio_pk.is_none()
                        && effective_p256_pk.is_none()
                    {
                        effective_bio_pk = existing.biometric_public_key;
                        effective_p256_pk = existing.biometric_p256_public_key.clone();
                        effective_bio_alg = existing.biometric_key_algorithm.clone();
                        effective_bio_prov = existing.biometric_key_provenance.clone();

                        if !existing.revoked && existing.biometric_hardware_attested {
                            let has_valid_p256 = existing
                                .biometric_p256_public_key
                                .as_deref()
                                .and_then(p256_normalize_uncompressed_pubkey)
                                .is_some();
                            let spki_pin_opt = existing
                                .biometric_attestation_root_spki_sha256_hex
                                .as_deref()
                                .and_then(|h| hex_decode_exact::<32>(h).ok());
                            let p256_root_opt = existing
                                .biometric_attestation_root_hex
                                .as_deref()
                                .and_then(|h| hex::decode(h.trim()).ok())
                                .and_then(|raw| p256_normalize_uncompressed_pubkey(&raw));
                            let root_still_enrolled = spki_pin_opt.is_some_and(|pin| {
                                guard
                                    .trusted_attestation_roots_spki_sha256
                                    .values()
                                    .any(|t| ct_eq(t, &pin))
                            }) || p256_root_opt.is_some_and(|rpk| {
                                guard
                                    .trusted_attestation_roots_p256
                                    .values()
                                    .any(|t| ct_eq(t, &rpk))
                            });
                            let chain_serial_revoked = existing
                                .biometric_attestation_chain_serials_hex
                                .iter()
                                .any(|ser| {
                                    guard.revoked_attestation_serials.contains(ser)
                                        || normalize_attestation_serial_hex(ser).is_ok_and(|n| {
                                            guard.revoked_attestation_serials.contains(&n)
                                        })
                                });
                            let root_cert_serial_revoked = guard
                                .trusted_attestation_root_certs_der
                                .values()
                                .filter_map(|der| parse_x509_der_certificate(der).ok())
                                .any(|parsed| {
                                    let matches_spki = spki_pin_opt.is_some_and(|pin| {
                                        ct_eq(&sha256_bytes(&parsed.spki_raw), &pin)
                                    });
                                    let matches_p256 = match (&parsed.public_key, p256_root_opt) {
                                        (X509SubjectPublicKey::EcP256(pk), Some(rpk)) => {
                                            ct_eq(pk, &rpk)
                                        }
                                        _ => false,
                                    };
                                    (matches_spki || matches_p256)
                                        && (guard
                                            .revoked_attestation_serials
                                            .contains(&parsed.serial_hex_normalized)
                                            || guard
                                                .revoked_attestation_serials
                                                .contains(&parsed.serial_hex_raw))
                                });
                            if has_valid_p256
                                && root_still_enrolled
                                && !chain_serial_revoked
                                && !root_cert_serial_revoked
                            {
                                effective_bio_fmt = existing.biometric_attestation_format.clone();
                                effective_bio_root_hex =
                                    existing.biometric_attestation_root_hex.clone();
                                effective_bio_root_spki_hex =
                                    existing.biometric_attestation_root_spki_sha256_hex.clone();
                                effective_bio_chain_serials =
                                    existing.biometric_attestation_chain_serials_hex.clone();
                                effective_bio_attested = true;
                            } else {
                                effective_bio_fmt = None;
                                effective_bio_root_hex = None;
                                effective_bio_root_spki_hex = None;
                                effective_bio_chain_serials = Vec::new();
                                effective_bio_attested = false;
                            }
                        } else {
                            effective_bio_fmt = None;
                            effective_bio_root_hex = None;
                            effective_bio_root_spki_hex = None;
                            effective_bio_chain_serials = Vec::new();
                            effective_bio_attested = false;
                        }
                    }
                }
                let prev_paired_floor_ms = guard
                    .paired_devices
                    .get(&device_id_owned)
                    .map(|d| d.paired_at_ms)
                    .into_iter()
                    .chain(
                        guard
                            .device_pairing_watermarks_ms
                            .get(&device_id_owned)
                            .copied(),
                    )
                    .chain(
                        guard
                            .pubkey_pairing_watermarks_ms
                            .get(&pk_hex_for_pair)
                            .copied(),
                    )
                    .max();
                let effective_paired_at_ms = match prev_paired_floor_ms {
                    Some(prev_ms) => now_unix_ms().max(now_ms).max(prev_ms.saturating_add(1)),
                    None => now_unix_ms().max(now_ms),
                };
                let next_pairing_gen = guard
                    .next_pairing_generation
                    .max(base_version)
                    .max(prev_pairing_gen)
                    .checked_add(1)
                    .ok_or_else(|| {
                        MeshError::PersistenceFailed("pairing_generation overflow".to_string())
                    })?;
                let effective_bio_hex = effective_p256_pk
                    .as_ref()
                    .map(hex::encode)
                    .or_else(|| effective_bio_pk.map(hex::encode));
                let fingerprint_hex = ed25519_fingerprint_hex(&device_pk);
                let record = PairedDevice {
                    device_id: device_id_owned.clone(),
                    device_name,
                    platform,
                    pairing_generation: next_pairing_gen,
                    revoked: false,
                    ed25519_public_key: device_pk,
                    public_key_hex: pk_hex_for_pair.clone(),
                    fingerprint_hex,
                    biometric_public_key: effective_bio_pk,
                    biometric_p256_public_key: effective_p256_pk,
                    biometric_public_key_hex: effective_bio_hex,
                    biometric_key_algorithm: effective_bio_alg,
                    biometric_key_provenance: effective_bio_prov,
                    biometric_attestation_format: effective_bio_fmt,
                    biometric_attestation_root_hex: effective_bio_root_hex,
                    biometric_attestation_root_spki_sha256_hex: effective_bio_root_spki_hex,
                    biometric_attestation_chain_serials_hex: effective_bio_chain_serials,
                    biometric_hardware_attested: effective_bio_attested,
                    paired_at_ms: effective_paired_at_ms,
                    last_seen_ms: effective_paired_at_ms,
                    peer_ip: peer_ip_str,
                };

                let next_version = base_version.checked_add(1).ok_or_else(|| {
                    MeshError::PersistenceFailed("mesh state_version overflow".to_string())
                })?;
                let mut next_devices = guard.paired_devices.clone();
                next_devices.insert(device_id_owned.clone(), record.clone());
                let mut next_attest = guard.snapshot_attestation();
                next_attest
                    .device_pairing_watermarks_ms
                    .entry(device_id_owned.clone())
                    .and_modify(|cur| *cur = (*cur).max(effective_paired_at_ms))
                    .or_insert(effective_paired_at_ms);
                next_attest
                    .pubkey_pairing_watermarks_ms
                    .entry(pk_hex_for_pair)
                    .and_modify(|cur| *cur = (*cur).max(effective_paired_at_ms))
                    .or_insert(effective_paired_at_ms);
                let next_highest_totp = Some(
                    guard
                        .highest_consumed_totp_step
                        .map_or(matched_step, |cur| cur.max(matched_step)),
                );
                let snapshot = build_persisted_mesh_snapshot(
                    next_version,
                    next_pairing_gen,
                    &next_devices,
                    &next_attest,
                    next_highest_totp,
                    &guard.vault_versions,
                    &guard.vault_digests,
                );
                let mesh_root = hub_inner.ensure_mesh_vault_root()?;
                persist_mesh_state_file(&mesh_root, &snapshot)?;

                // Only commit in-memory version, TOTP step, and paired device AFTER disk persistence succeeds!
                commit_consumed_totp_step(&mut guard, matched_step);
                guard.paired_devices = next_devices;
                guard.device_pairing_watermarks_ms = next_attest.device_pairing_watermarks_ms;
                guard.pubkey_pairing_watermarks_ms = next_attest.pubkey_pairing_watermarks_ms;
                guard.state_version = next_version;
                guard.next_pairing_generation = next_pairing_gen;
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
        "pairing_generation": paired.pairing_generation,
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
        let _ = revoke_invalidated_attested_devices_locked(&hub.project_root, &mut guard);
        let Some(device) = guard.paired_devices.get_mut(device_id) else {
            return Err(mesh_error(
                StatusCode::UNAUTHORIZED,
                "unpaired_device",
                "device_id is not paired with this desktop mesh hub",
            ));
        };
        if device.revoked {
            return Err(mesh_error(
                StatusCode::UNAUTHORIZED,
                "unpaired_device",
                "device_id pairing has been revoked",
            ));
        }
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
                next_pairing_gen_for_snap,
                next_devices,
                attest_for_snap,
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
                let _ =
                    revoke_invalidated_attested_devices_locked(&hub_inner.project_root, &mut guard);
                let Some(device) = guard.paired_devices.get(&dev_owned) else {
                    return Err(MeshError::Unauthorized {
                        code: "unpaired_device",
                        detail: "device_id is not paired with this desktop mesh hub".to_string(),
                    });
                };
                if device.revoked {
                    return Err(MeshError::Unauthorized {
                        code: "unpaired_device",
                        detail: "device_id pairing has been revoked".to_string(),
                    });
                }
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
                    guard.next_pairing_generation,
                    next_devices,
                    guard.snapshot_attestation(),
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
                next_pairing_gen_for_snap,
                &next_devices,
                &attest_for_snap,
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
        let _ = revoke_invalidated_attested_devices_locked(&hub.project_root, &mut guard);
        let Some(device) = guard.paired_devices.get_mut(device_id) else {
            return Err(mesh_error(
                StatusCode::UNAUTHORIZED,
                "unpaired_device",
                "device_id is not paired with this desktop mesh hub",
            ));
        };
        if device.revoked {
            return Err(mesh_error(
                StatusCode::UNAUTHORIZED,
                "unpaired_device",
                "device_id pairing has been revoked",
            ));
        }
        if !ed25519_verify(&device.ed25519_public_key, transcript.as_bytes(), &sig) {
            return Err(mesh_error(
                StatusCode::UNAUTHORIZED,
                "invalid_ed25519_signature",
                "Ed25519 signature verification failed for approvals poll",
            ));
        }
        device.last_seen_ms = now_ms;

        sweep_expired_approvals_locked(&mut guard, now_ms);
        guard
            .approvals
            .values()
            .filter(|c| c.status == ApprovalCardStatus::Pending)
            .cloned()
            .collect()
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

    struct CapturedDecisionDeviceSnapshot {
        device_id: String,
        pairing_generation: u64,
        paired_at_ms: u64,
        ed25519_pubkey: [u8; 32],
        biometric_p256_pubkey: [u8; 65],
        biometric_hardware_attested: bool,
        biometric_attestation_root_hex: Option<String>,
        biometric_attestation_root_spki_sha256_hex: Option<String>,
        biometric_attestation_chain_serials_hex: Vec<String>,
    }

    fn ct_opt_attestation_root_eq(a: Option<&str>, b: Option<&str>) -> bool {
        match (a, b) {
            (None, None) => true,
            (Some(lhs), Some(rhs)) => match (hex::decode(lhs.trim()), hex::decode(rhs.trim())) {
                (Ok(lb), Ok(rb)) => ct_eq(&lb, &rb),
                (Err(_), Err(_)) => ct_eq(lhs.as_bytes(), rhs.as_bytes()),
                _ => false,
            },
            _ => false,
        }
    }

    fn build_decided_approval_response_json(
        approval_id: &str,
        res: &VerifiedApprovalResolution,
        idempotent_replay: bool,
    ) -> Value {
        let answer_str = match res.decision.to_permission_answer() {
            PermissionAnswer::Deny => "deny",
            PermissionAnswer::Once => "once",
            _ => unreachable!("ApprovalDecision maps strictly to Deny | Once"),
        };
        json!({
            "status": "decided",
            "idempotent_replay": idempotent_replay,
            "approval_id": approval_id,
            "decision": res.decision.as_canonical_str(),
            "permission_answer": answer_str,
            "payload_sha256": res.payload_sha256,
            "toctou_mode": res.toctou_mode.as_str(),
            "toctou_verified": res.toctou_verified,
            "workspace_toctou_verified": res.workspace_toctou_verified,
            "closure_toctou_verified": res.closure_toctou_verified,
            "biometric_key_signature_valid": res.biometric_key_signature_valid,
            "hardware_attestation_verified": res.biometric_verified,
            "biometric_verified": res.biometric_verified,
            "biometric_pubkey_hex": res.biometric_public_key_hex,
            "biometric_challenge_nonce": res.biometric_challenge_nonce,
            "decided_by_device_id": res.decided_by_device_id,
            "biometric_modality": res.biometric_modality,
            "client_timestamp_ms": res.client_timestamp_ms,
            "server_commit_timestamp_ms": res.server_commit_timestamp_ms,
            "decided_at_ms": res.decided_at_ms,
            "cloud_bytes_sent": 0,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn reconcile_decided_card_idempotently(
        approval_id: &str,
        prev_res: Option<&VerifiedApprovalResolution>,
        device_id: &str,
        live_pairing_generation: u64,
        live_ed25519_pk_hex: &str,
        live_bio_p256_pk_hex: &str,
        supplied_payload_sha256: &str,
        requested_decision: ApprovalDecision,
    ) -> MeshApiResult<Value> {
        let Some(res) = prev_res else {
            return Err(mesh_toctou_error(
                StatusCode::CONFLICT,
                "approval_already_decided",
                "approval card is in Decided state without a verified resolution record",
            ));
        };
        let same_device = res.decided_by_device_id == device_id
            && res.decided_by_pairing_generation == live_pairing_generation
            && ct_eq(
                res.decided_by_ed25519_public_key_hex.as_bytes(),
                live_ed25519_pk_hex.as_bytes(),
            )
            && ct_eq(
                res.biometric_public_key_hex.as_bytes(),
                live_bio_p256_pk_hex.as_bytes(),
            )
            && ct_eq(
                res.payload_sha256.as_bytes(),
                supplied_payload_sha256.as_bytes(),
            );
        if !same_device {
            return Err(mesh_toctou_error(
                StatusCode::CONFLICT,
                "approval_already_decided",
                "approval card has already been decided by another device or pairing generation",
            ));
        }
        if res.decision != requested_decision {
            return Err(mesh_toctou_error(
                StatusCode::CONFLICT,
                "approval_decision_conflict",
                "conflicting decision submitted for an already-decided approval card",
            ));
        }
        Ok(build_decided_approval_response_json(approval_id, res, true))
    }

    struct PreflightCommitContext {
        staged_sha: String,
        card_nonce: String,
        pinned_bio_pk_hex: String,
        bio_sig_hex: String,
        closure_revalidator: Option<ToctouRevalidatorFn>,
        captured_device: CapturedDecisionDeviceSnapshot,
        requires_workspace_toctou: bool,
        card_workspace_path: Option<String>,
    }

    enum PreflightOutcome {
        ReconciledReplay(Value),
        ProceedToCommit(Box<PreflightCommitContext>),
    }

    let preflight = {
        let mut guard = hub.state.lock().map_err(|_| {
            mesh_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "lock_poisoned",
                "mesh lock poisoned",
            )
        })?;
        // P1 #7c: Re-verify live trust-store root membership and chain serial non-revocation at `/decide` preflight!
        let _ = revoke_invalidated_attested_devices_locked(&hub.project_root, &mut guard);
        let (
            transport_pk,
            enrolled_p256_pk,
            bio_hw_attested,
            captured_pairing_gen,
            captured_paired_at_ms,
            captured_att_root_hex,
            captured_att_root_spki_hex,
            captured_att_chain_serials,
        ) = {
            let Some(device) = guard.paired_devices.get_mut(device_id) else {
                return Err(mesh_error(
                    StatusCode::UNAUTHORIZED,
                    "unpaired_device",
                    "device_id is not paired with this desktop mesh hub",
                ));
            };
            if device.revoked {
                return Err(mesh_error(
                    StatusCode::UNAUTHORIZED,
                    "unpaired_device",
                    "device_id pairing has been revoked",
                ));
            }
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
                device.pairing_generation,
                device.paired_at_ms,
                device.biometric_attestation_root_hex.clone(),
                device.biometric_attestation_root_spki_sha256_hex.clone(),
                device.biometric_attestation_chain_serials_hex.clone(),
            )
        };
        guard.lan_bytes_received = guard.lan_bytes_received.saturating_add(req_bytes);

        sweep_expired_approvals_locked(&mut guard, now_ms);

        let (
            card_status,
            card_prev_resolution,
            staged_sha,
            card_nonce,
            card_tool_name,
            card_risk_label,
            card_workspace_path,
        ) = {
            let Some(card) = guard.approvals.get_mut(approval_id) else {
                return Err(mesh_error(
                    StatusCode::NOT_FOUND,
                    "approval_not_found",
                    "unknown approval_id",
                ));
            };
            if card.status == ApprovalCardStatus::Cancelled {
                return Err(mesh_error(
                    StatusCode::GONE,
                    "approval_cancelled",
                    "approval card was cancelled before decision arrived",
                ));
            }
            if card.status != ApprovalCardStatus::Decided
                && (card.status == ApprovalCardStatus::Expired || now_ms >= card.expires_at_ms)
            {
                card.status = ApprovalCardStatus::Expired;
                return Err(mesh_error(
                    StatusCode::GONE,
                    "approval_expired",
                    "approval card expired before decision arrived",
                ));
            }
            if card.created_at_ms < captured_paired_at_ms
                || body.timestamp_ms < captured_paired_at_ms
            {
                guard.toctou_blocks = guard.toctou_blocks.saturating_add(1);
                return Err(mesh_toctou_error(
                    StatusCode::CONFLICT,
                    "approval_stale_pairing_generation",
                    "approval card or signed decision predates current device pairing generation",
                ));
            }
            (
                card.status,
                card.resolution.clone(),
                card.payload_sha256.clone(),
                card.biometric_challenge_nonce.clone(),
                card.tool_name.clone(),
                card.risk_label.clone(),
                card.workspace_path.clone(),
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

        let pinned_bio_pk_hex = hex::encode(pinned_p256);
        let live_ed25519_pk_hex = hex::encode(transport_pk);
        if card_status == ApprovalCardStatus::Decided {
            let replay_payload = reconcile_decided_card_idempotently(
                approval_id,
                card_prev_resolution.as_ref(),
                device_id,
                captured_pairing_gen,
                &live_ed25519_pk_hex,
                &pinned_bio_pk_hex,
                &supplied_sha,
                parsed_decision,
            )?;
            PreflightOutcome::ReconciledReplay(replay_payload)
        } else {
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
            let requires_ws_toctou = has_ws_revalidator
                || card_requires_workspace_file_toctou(&card_tool_name, &card_risk_label);
            if !has_ws_revalidator && closure_revalidator.is_none() {
                guard.toctou_blocks = guard.toctou_blocks.saturating_add(1);
                return Err(mesh_toctou_error(
                    StatusCode::CONFLICT,
                    "approval_toctou_revalidator_missing",
                    "no live decision-time TOCTOU workspace revalidator is registered for this approval card",
                ));
            }
            // P0 #3: Symmetric TOCTOU semantics across BOTH `once` and `deny`: workspace-mutating
            // cards MUST carry a live `O_NOFOLLOW` `WorkspaceFileRevalidator` regardless of decision.
            if requires_ws_toctou && !has_ws_revalidator {
                guard.toctou_blocks = guard.toctou_blocks.saturating_add(1);
                return Err(mesh_toctou_error(
                    StatusCode::CONFLICT,
                    "approval_workspace_toctou_required",
                    "workspace-mutating approval requires a live O_NOFOLLOW WorkspaceFileRevalidator before committing decision",
                ));
            }

            let captured = CapturedDecisionDeviceSnapshot {
                device_id: device_id.to_string(),
                pairing_generation: captured_pairing_gen,
                paired_at_ms: captured_paired_at_ms,
                ed25519_pubkey: transport_pk,
                biometric_p256_pubkey: pinned_p256,
                biometric_hardware_attested: bio_hw_attested,
                biometric_attestation_root_hex: captured_att_root_hex,
                biometric_attestation_root_spki_sha256_hex: captured_att_root_spki_hex,
                biometric_attestation_chain_serials_hex: captured_att_chain_serials,
            };

            PreflightOutcome::ProceedToCommit(Box::new(PreflightCommitContext {
                staged_sha,
                card_nonce,
                pinned_bio_pk_hex,
                bio_sig_hex: hex::encode(bio_sig_bytes),
                closure_revalidator,
                captured_device: captured,
                requires_workspace_toctou: requires_ws_toctou,
                card_workspace_path,
            }))
        }
    };

    let PreflightCommitContext {
        staged_sha,
        card_nonce,
        pinned_bio_pk_hex,
        bio_sig_hex,
        closure_revalidator,
        captured_device,
        requires_workspace_toctou,
        card_workspace_path,
    } = match preflight {
        PreflightOutcome::ReconciledReplay(payload) => {
            let resp_bytes = serde_json::to_vec(&payload)
                .map(|v| v.len() as u64)
                .unwrap_or(0);
            if let Ok(mut guard) = hub.state.lock() {
                guard.lan_bytes_sent = guard.lan_bytes_sent.saturating_add(resp_bytes);
            }
            return Ok(Json(payload));
        }
        PreflightOutcome::ProceedToCommit(ctx) => *ctx,
    };

    // P1 #7a: Serialize `/decide` TOCTOU recheck + commit against pre-dispatch execution recheck
    // under the exclusive per-workspace commit-to-dispatch lock when `workspace_path` is bound.
    let ws_lock_target = card_workspace_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let _ws_commit_guard = match ws_lock_target.as_deref() {
        Some(ws) => Some(workspace_approval_dispatch_mutex(ws).lock_owned().await),
        None => None,
    };

    let had_closure_revalidator = closure_revalidator.is_some();
    let closure_reval_outcome = closure_revalidator.map(|f| f());

    let payload = {
        let mut guard = hub.state.lock().map_err(|_| {
            mesh_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "lock_poisoned",
                "mesh lock poisoned",
            )
        })?;

        // P0 #2: Re-verify under the final commit lock that the paired device is STILL present,
        // NOT revoked, `pairing_generation` is unchanged, keys/root/chain serials are unchanged,
        // and `biometric_hardware_attested == true` before touching card state or releasing `approval_waiters`!
        let Some(live_dev) = guard.paired_devices.get(&captured_device.device_id) else {
            return Err(mesh_toctou_error(
                StatusCode::CONFLICT,
                "device_revoked_or_repaired",
                "paired device was revoked before approval decision could commit",
            ));
        };
        if live_dev.revoked {
            return Err(mesh_toctou_error(
                StatusCode::CONFLICT,
                "device_revoked_or_repaired",
                "paired device was revoked before approval decision could commit",
            ));
        }
        if live_dev.pairing_generation != captured_device.pairing_generation
            || live_dev.paired_at_ms != captured_device.paired_at_ms
            || !ct_eq(
                &live_dev.ed25519_public_key,
                &captured_device.ed25519_pubkey,
            )
            || !live_dev
                .biometric_p256_public_key
                .as_deref()
                .and_then(p256_normalize_uncompressed_pubkey)
                .is_some_and(|pk| ct_eq(&pk, &captured_device.biometric_p256_pubkey))
            || !ct_opt_attestation_root_eq(
                live_dev.biometric_attestation_root_hex.as_deref(),
                captured_device.biometric_attestation_root_hex.as_deref(),
            )
            || !ct_opt_attestation_root_eq(
                live_dev
                    .biometric_attestation_root_spki_sha256_hex
                    .as_deref(),
                captured_device
                    .biometric_attestation_root_spki_sha256_hex
                    .as_deref(),
            )
            || live_dev.biometric_attestation_chain_serials_hex
                != captured_device.biometric_attestation_chain_serials_hex
        {
            return Err(mesh_toctou_error(
                StatusCode::CONFLICT,
                "device_pairing_generation_mismatch",
                "paired device pairing_generation, pinned keys, or attestation root changed concurrently before approval decision could commit",
            ));
        }
        if !live_dev.biometric_hardware_attested || !captured_device.biometric_hardware_attested {
            return Err(mesh_error(
                StatusCode::FORBIDDEN,
                "biometric_hardware_attestation_required",
                "paired device lacks verified platform hardware biometric attestation at commit time",
            ));
        }

        // P1 #7c: Re-verify under the final commit lock against the live trust store that
        // (1) the device's pinned attestation root is STILL enrolled, and
        // (2) NONE of the serials in its attestation chain (root, intermediate, leaf) are revoked!
        if !paired_device_satisfies_live_attestation_trust(&guard, live_dev) {
            let _ = revoke_invalidated_attested_devices_locked(&hub.project_root, &mut guard);
            return Err(mesh_toctou_error(
                StatusCode::CONFLICT,
                "device_revoked_or_repaired",
                "paired device attestation root or certificate serial was revoked before approval decision could commit",
            ));
        }

        let live_dev_paired_at_ms = live_dev.paired_at_ms;
        let live_ed25519_pk_hex = hex::encode(captured_device.ed25519_pubkey);
        let finish_ms = now_unix_ms();
        {
            let Some(card) = guard.approvals.get_mut(approval_id) else {
                return Err(mesh_error(
                    StatusCode::NOT_FOUND,
                    "approval_not_found",
                    "unknown approval_id",
                ));
            };
            if card.status == ApprovalCardStatus::Decided {
                let replay_payload = reconcile_decided_card_idempotently(
                    approval_id,
                    card.resolution.as_ref(),
                    device_id,
                    captured_device.pairing_generation,
                    &live_ed25519_pk_hex,
                    &pinned_bio_pk_hex,
                    &supplied_sha,
                    parsed_decision,
                )?;
                return Ok(Json(replay_payload));
            }
            if card.status == ApprovalCardStatus::Cancelled {
                return Err(mesh_error(
                    StatusCode::GONE,
                    "approval_cancelled",
                    "approval card was cancelled before decision completed",
                ));
            }
            if card.status == ApprovalCardStatus::Expired || finish_ms >= card.expires_at_ms {
                card.status = ApprovalCardStatus::Expired;
                sweep_expired_approvals_locked(&mut guard, finish_ms);
                return Err(mesh_error(
                    StatusCode::GONE,
                    "approval_expired",
                    "approval card expired before decision completed",
                ));
            }
            if card.created_at_ms < live_dev_paired_at_ms
                || body.timestamp_ms < live_dev_paired_at_ms
            {
                guard.toctou_blocks = guard.toctou_blocks.saturating_add(1);
                return Err(mesh_toctou_error(
                    StatusCode::CONFLICT,
                    "approval_stale_pairing_generation",
                    "approval card or signed decision predates current device pairing generation",
                ));
            }
        }

        let mut closure_payload_verified = false;
        if let Some(outcome) = closure_reval_outcome {
            if !guard.toctou_revalidators.contains_key(approval_id)
                && !guard.workspace_file_revalidators.contains_key(approval_id)
            {
                guard.toctou_blocks = guard.toctou_blocks.saturating_add(1);
                return Err(mesh_toctou_error(
                    StatusCode::CONFLICT,
                    "approval_toctou_revalidator_missing",
                    "live TOCTOU revalidator was removed before decision could commit",
                ));
            }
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
                    closure_payload_verified = true;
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

        // Re-read and hash all live workspace targets via `O_NOFOLLOW` INSIDE the final commit lock
        // immediately before transitioning `Decided` and releasing the waiter channel (`P0 #3`).
        let live_workspace_toctou_verified =
            if let Some(ws_reval) = guard.workspace_file_revalidators.get(approval_id) {
                if let Err(err) = verify_workspace_revalidator_locked(ws_reval, &staged_sha) {
                    guard.toctou_blocks = guard.toctou_blocks.saturating_add(1);
                    return Err(mesh_toctou_error(
                        StatusCode::CONFLICT,
                        "approval_workspace_toctou_mismatch",
                        format!("live workspace TOCTOU revalidation failed: {err}"),
                    ));
                }
                true
            } else {
                false
            };

        // Fail closed symmetrically for BOTH `once` and `deny` if workspace TOCTOU verification was
        // required and did not verify, or if neither workspace nor closure revalidation verified (`P0 #3`, `P1 #7b`).
        if requires_workspace_toctou && !live_workspace_toctou_verified {
            guard.toctou_blocks = guard.toctou_blocks.saturating_add(1);
            return Err(mesh_toctou_error(
                StatusCode::CONFLICT,
                "approval_workspace_toctou_required",
                "live O_NOFOLLOW workspace TOCTOU verification failed or missing; refusing approval commit",
            ));
        }
        let (
            resolved_toctou_mode,
            resolved_toctou_verified,
            resolved_ws_toctou_verified,
            resolved_closure_toctou_verified,
        ) = ApprovalToctouMode::evaluate(
            live_workspace_toctou_verified,
            had_closure_revalidator && closure_payload_verified,
        );
        if !resolved_toctou_verified {
            guard.toctou_blocks = guard.toctou_blocks.saturating_add(1);
            return Err(mesh_toctou_error(
                StatusCode::CONFLICT,
                "approval_toctou_revalidator_missing",
                "decision-time TOCTOU verification did not complete; refusing approval commit",
            ));
        }

        let commit_ms = now_unix_ms().max(finish_ms);
        let pre_reval_opt = guard.pre_dispatch_revalidators.remove(approval_id);
        let (card_tool_name, card_args_sha_opt, card_ws_path_opt, card_expires_at_ms) = {
            let Some(card) = guard.approvals.get_mut(approval_id) else {
                return Err(mesh_error(
                    StatusCode::NOT_FOUND,
                    "approval_not_found",
                    "unknown approval_id",
                ));
            };
            if commit_ms >= card.expires_at_ms {
                card.status = ApprovalCardStatus::Expired;
                sweep_expired_approvals_locked(&mut guard, commit_ms);
                return Err(mesh_error(
                    StatusCode::GONE,
                    "approval_expired",
                    "approval card expired before decision completed",
                ));
            }
            (
                card.tool_name.clone(),
                card.canonical_args_sha256.clone(),
                card.workspace_path.clone(),
                card.expires_at_ms,
            )
        };

        let answer = parsed_decision.to_permission_answer();
        let resolution = VerifiedApprovalResolution {
            decision: parsed_decision,
            decided_by_device_id: device_id.to_string(),
            decided_by_pairing_generation: captured_device.pairing_generation,
            decided_by_ed25519_public_key_hex: live_ed25519_pk_hex,
            biometric_modality: modality.clone(),
            biometric_public_key_hex: pinned_bio_pk_hex.clone(),
            biometric_challenge_nonce: card_nonce.clone(),
            biometric_assertion_sig_hex: bio_sig_hex,
            client_timestamp_ms: body.timestamp_ms,
            server_commit_timestamp_ms: commit_ms,
            decided_at_ms: commit_ms,
            payload_sha256: staged_sha.clone(),
            toctou_mode: resolved_toctou_mode,
            toctou_verified: resolved_toctou_verified,
            workspace_toctou_verified: resolved_ws_toctou_verified,
            closure_toctou_verified: resolved_closure_toctou_verified,
            biometric_key_signature_valid: true,
            biometric_verified: true,
            signature_hex: hex::encode(sig),
        };
        if let Some(card) = guard.approvals.get_mut(approval_id) {
            card.toctou_mode = resolved_toctou_mode;
            card.status = ApprovalCardStatus::Decided;
            card.resolution = Some(resolution.clone());
        }
        if parsed_decision == ApprovalDecision::Once {
            if let (Some(pre_reval), Some(args_sha)) = (pre_reval_opt, card_args_sha_opt) {
                let lease_ws_root = card_ws_path_opt
                    .as_deref()
                    .map(Path::new)
                    .and_then(|p| resolve_workspace_root_nofollow(p).ok())
                    .unwrap_or_else(|| normalize_workspace_registry_key(&hub.project_root));
                guard.committed_execution_leases.insert(
                    approval_id.to_string(),
                    CommittedApprovalLease {
                        approval_id: approval_id.to_string(),
                        tool_name: card_tool_name,
                        canonical_args_sha256: args_sha,
                        workspace_root: lease_ws_root,
                        decided_by_device_id: device_id.to_string(),
                        decided_by_pairing_generation: captured_device.pairing_generation,
                        revalidator: pre_reval,
                        expires_at_ms: commit_ms.saturating_add(120_000).max(card_expires_at_ms),
                        armed_for_dispatch: false,
                    },
                );
            }
        }
        guard.toctou_revalidators.remove(approval_id);
        guard.workspace_file_revalidators.remove(approval_id);
        guard.mutated_payload_hashes.remove(approval_id);
        if let Some(tx) = guard.approval_waiters.remove(approval_id) {
            let _ = tx.send(answer);
        }
        sweep_expired_approvals_locked(&mut guard, commit_ms);
        build_decided_approval_response_json(approval_id, &resolution, false)
    };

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
                ..Default::default()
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
        let now_ms = now_unix_ms();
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
        //     reports explicit `toctou_mode == "closure"`, `toctou_verified == true`,
        //     `workspace_toctou_verified == false`, and `closure_toctou_verified == true` (`P1 #7b`).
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
        assert_eq!(cl_body["toctou_mode"], "closure");
        assert_eq!(cl_body["toctou_verified"], true);
        assert_eq!(cl_body["workspace_toctou_verified"], false);
        assert_eq!(cl_body["closure_toctou_verified"], true);
        assert_eq!(cl_body["idempotent_replay"], false);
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

        let now_ms = now_unix_ms();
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

    fn test_der_android_key_desc_ext(
        attest_sec_level: u8,
        keymaster_sec_level: u8,
        challenge: &[u8],
    ) -> Vec<u8> {
        let mut kd = Vec::new();
        kd.extend_from_slice(&test_der_uint(&300u16.to_be_bytes()));
        kd.extend_from_slice(&test_der_tlv(0x0a, &[attest_sec_level]));
        kd.extend_from_slice(&test_der_uint(&300u16.to_be_bytes()));
        kd.extend_from_slice(&test_der_tlv(0x0a, &[keymaster_sec_level]));
        kd.extend_from_slice(&test_der_tlv(0x04, challenge));
        kd.extend_from_slice(&test_der_tlv(0x04, &[]));
        kd.extend_from_slice(&test_der_tlv(0x30, &[]));
        kd.extend_from_slice(&test_der_tlv(0x30, &[]));
        let kd_seq = test_der_tlv(0x30, &kd);
        let mut ext = test_der_tlv(0x06, OID_ANDROID_KEY_ATTESTATION);
        ext.extend_from_slice(&test_der_tlv(0x04, &kd_seq));
        test_der_tlv(0x30, &ext)
    }

    fn test_der_apple_nonce_ext(nonce32: &[u8; 32]) -> Vec<u8> {
        let oct = test_der_tlv(0x04, nonce32);
        let ctx1 = test_der_tlv(0xa1, &oct);
        let seq = test_der_tlv(0x30, &ctx1);
        let mut ext = test_der_tlv(0x06, OID_APPLE_APP_ATTEST_NONCE);
        ext.extend_from_slice(&test_der_tlv(0x04, &seq));
        test_der_tlv(0x30, &ext)
    }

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

            let p1_inv_p2 = Self::modinv_prime(p1, p2);
            let diff12 = Self::sub_mod_be(&s_parts[1], &s_parts[0], p2);
            let h12 = Self::mod_be(&Self::mul_be(&diff12, &p1_inv_p2), p2);
            let x12 = Self::add_be(&s_parts[0], &Self::mul_be(p1, &h12));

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

    fn test_build_signed_pair_request(
        pairing_secret: &[u8; 32],
        transport_seed: &[u8; 32],
        device_id: &str,
        platform: &str,
        ts_ms: u64,
        bio_pk_hex: &str,
        attestation: HardwareBiometricAttestationEnvelope,
    ) -> PairDeviceRequest {
        let transport_pk = ed25519_public_key(transport_seed);
        let transport_pk_hex = hex::encode(transport_pk);
        let totp_code = totp_6digit(pairing_secret, ts_ms, DEFAULT_TOTP_STEP_SECS);
        let tx = build_pair_transcript(device_id, &transport_pk_hex, &totp_code, ts_ms);
        let hmac_hex = hex::encode(hmac_sha256(pairing_secret, tx.as_bytes()));
        let sig_hex = hex::encode(ed25519_sign(transport_seed, tx.as_bytes()));
        let bind_tx =
            build_biometric_key_bind_transcript(device_id, &transport_pk_hex, bio_pk_hex, ts_ms);
        let bind_sig_hex = hex::encode(ed25519_sign(transport_seed, bind_tx.as_bytes()));
        PairDeviceRequest {
            device_id: device_id.to_string(),
            device_name: format!("Test {device_id}"),
            platform: platform.to_string(),
            device_public_key_hex: transport_pk_hex,
            totp_code,
            timestamp_ms: ts_ms,
            hmac_hex,
            device_signature_hex: sig_hex,
            biometric_pubkey_hex: Some(bio_pk_hex.to_string()),
            biometric_key_algorithm: Some(BIOMETRIC_ALG_P256_ECDSA_SHA256.to_string()),
            biometric_key_bind_sig_hex: Some(bind_sig_hex),
            biometric_hardware_attestation: Some(attestation),
        }
    }

    #[tokio::test]
    async fn mesh_pair_verifies_real_android_x509_and_apple_app_attest_cbor_with_disk_roots_and_serial_revocation(
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        let desktop_seed = [0xa1u8; 32];
        let pairing_secret = [0xa2u8; 32];
        let hub = Arc::new(DeviceMeshHub::with_keys(
            dir.path(),
            "http://127.0.0.1:8787/v1",
            "lfm3-1.7b-gsq-1gb",
            desktop_seed,
            pairing_secret,
        ));
        let app = standalone_router(hub.clone());
        let lan_peer: SocketAddr = "192.168.1.99:54000".parse().expect("lan peer");

        // --- Part 1: Android Key Attestation X.509 (RSA Root CA -> P-256 Intermediate -> P-256 Leaf) ---
        let rsa_root = TestMersenneRsaKey::generate();
        let rsa_root_spki = test_der_spki_rsa(&rsa_root.n_be, &rsa_root.e_be);
        let rsa_root_spki_sha = sha256_hex(&rsa_root_spki);
        let rsa_root_cert = test_build_x509_cert_der(
            &[0x11, 0x01],
            "Google Hardware Attestation Root",
            "Google Hardware Attestation Root",
            "20240101000000Z",
            "20360101000000Z",
            &rsa_root_spki,
            &[test_der_basic_constraints_ext(true)],
            TestCertSigner::RsaMersenne(&rsa_root),
        );
        let inter_sk = [0xb1u8; 32];
        let inter_pk = p256_public_key_uncompressed(&inter_sk).expect("inter pk");
        let inter_cert = test_build_x509_cert_der(
            &[0x22, 0x02],
            "Google Hardware Attestation Root",
            "Google StrongBox Intermediate",
            "20240101000000Z",
            "20350101000000Z",
            &p256_spki_der_from_uncompressed(&inter_pk),
            &[test_der_basic_constraints_ext(true)],
            TestCertSigner::RsaMersenne(&rsa_root),
        );

        let seeker_transport = [0xb2u8; 32];
        let seeker_bio_sk = [0xb3u8; 32];
        let seeker_bio_pk = p256_public_key_uncompressed(&seeker_bio_sk).expect("seeker bio pk");
        let seeker_bio_hex = hex::encode(seeker_bio_pk);
        let nonce_hex = "11223344556677889900aabbccddeeff";
        let chal_tx =
            build_android_key_attestation_challenge_transcript("seeker-x509", "android", nonce_hex);
        let chal_sha = sha256_bytes(chal_tx.as_bytes());

        let strongbox_leaf = test_build_x509_cert_der(
            &[0x33, 0xaa],
            "Google StrongBox Intermediate",
            "Seeker StrongBox Key",
            "20250101000000Z",
            "20320101000000Z",
            &p256_spki_der_from_uncompressed(&seeker_bio_pk),
            &[test_der_android_key_desc_ext(2, 2, &chal_sha)],
            TestCertSigner::P256(&inter_sk),
        );

        let valid_android_env = HardwareBiometricAttestationEnvelope {
            algorithm: BIOMETRIC_ALG_P256_ECDSA_SHA256.to_string(),
            biometric_pubkey_hex: seeker_bio_hex.clone(),
            key_provenance: "strongbox".to_string(),
            hardware_backed: true,
            attestation_format: Some(ATTESTATION_FORMAT_ANDROID_KEY_X509_V1.to_string()),
            x509_chain_der_hex: vec![
                hex::encode(&strongbox_leaf),
                hex::encode(&inter_cert),
                hex::encode(&rsa_root_cert),
            ],
            challenge_nonce_hex: Some(nonce_hex.to_string()),
            ..Default::default()
        };

        // 1a. Fail closed when no trusted roots are enrolled!
        let ts0 = now_unix_ms();
        let req_no_root = test_build_signed_pair_request(
            &pairing_secret,
            &seeker_transport,
            "seeker-x509",
            "android",
            ts0,
            &seeker_bio_hex,
            valid_android_env.clone(),
        );
        let (st_no_root, body_no_root) = send_json(
            app.clone(),
            "POST",
            "/api/mesh/pair",
            Some(lan_peer),
            Some(serde_json::to_value(&req_no_root).unwrap()),
        )
        .await;
        assert_eq!(st_no_root, StatusCode::FORBIDDEN, "{body_no_root}");

        // 1b. Enroll RSA root SPKI SHA-256 and verify Software (0), expired, and wrong-challenge chains fail closed!
        hub.register_trusted_attestation_root_spki_sha256(
            "google_hw_attest_rsa_root",
            &rsa_root_spki_sha,
        )
        .expect("register RSA SPKI pin");

        let software_leaf = test_build_x509_cert_der(
            &[0x33, 0xab],
            "Google StrongBox Intermediate",
            "Software Key",
            "20250101000000Z",
            "20320101000000Z",
            &p256_spki_der_from_uncompressed(&seeker_bio_pk),
            &[test_der_android_key_desc_ext(0, 0, &chal_sha)],
            TestCertSigner::P256(&inter_sk),
        );
        let mut sw_env = valid_android_env.clone();
        sw_env.key_provenance = "hardware_tee".to_string();
        sw_env.x509_chain_der_hex[0] = hex::encode(&software_leaf);
        let req_sw = test_build_signed_pair_request(
            &pairing_secret,
            &seeker_transport,
            "seeker-x509",
            "android",
            now_unix_ms(),
            &seeker_bio_hex,
            sw_env,
        );
        let (st_sw, body_sw) = send_json(
            app.clone(),
            "POST",
            "/api/mesh/pair",
            Some(lan_peer),
            Some(serde_json::to_value(&req_sw).unwrap()),
        )
        .await;
        assert_eq!(st_sw, StatusCode::FORBIDDEN, "{body_sw}");

        let expired_leaf = test_build_x509_cert_der(
            &[0x33, 0xac],
            "Google StrongBox Intermediate",
            "Expired Key",
            "20200101000000Z",
            "20210101000000Z",
            &p256_spki_der_from_uncompressed(&seeker_bio_pk),
            &[test_der_android_key_desc_ext(2, 2, &chal_sha)],
            TestCertSigner::P256(&inter_sk),
        );
        let mut exp_env = valid_android_env.clone();
        exp_env.x509_chain_der_hex[0] = hex::encode(&expired_leaf);
        let req_exp = test_build_signed_pair_request(
            &pairing_secret,
            &seeker_transport,
            "seeker-x509",
            "android",
            now_unix_ms(),
            &seeker_bio_hex,
            exp_env,
        );
        let (st_exp, body_exp) = send_json(
            app.clone(),
            "POST",
            "/api/mesh/pair",
            Some(lan_peer),
            Some(serde_json::to_value(&req_exp).unwrap()),
        )
        .await;
        assert_eq!(st_exp, StatusCode::FORBIDDEN, "{body_exp}");

        // 1c. Valid StrongBox X.509 attestation succeeds!
        let req_ok = test_build_signed_pair_request(
            &pairing_secret,
            &seeker_transport,
            "seeker-x509",
            "android",
            now_unix_ms(),
            &seeker_bio_hex,
            valid_android_env.clone(),
        );
        let (st_ok, body_ok) = send_json(
            app.clone(),
            "POST",
            "/api/mesh/pair",
            Some(lan_peer),
            Some(serde_json::to_value(&req_ok).unwrap()),
        )
        .await;
        assert_eq!(st_ok, StatusCode::OK, "{body_ok}");
        assert_eq!(body_ok["biometric_hardware_attested"], true);
        assert_eq!(body_ok["pairing_generation"], 1);

        // 1d. Revoke leaf serial `33aa`, persist to `.selfware/mesh_trusted_roots.json`, and verify re-pair fails closed!
        hub.revoke_attestation_serial("0033AA")
            .expect("revoke serial");
        let saved_roots_path = hub
            .save_trusted_roots_to_disk()
            .expect("persist mesh_trusted_roots.json");
        assert!(saved_roots_path.exists());

        // Advance clock > 30s or use a fresh hub sharing disk state to avoid TOTP step replay collision.
        let hub_reloaded = Arc::new(DeviceMeshHub::with_keys(
            dir.path(),
            "http://127.0.0.1:8787/v1",
            "lfm3-1.7b-gsq-1gb",
            desktop_seed,
            pairing_secret,
        ));
        assert!(hub_reloaded
            .list_revoked_attestation_serials()
            .contains("33aa"));
        let app_reloaded = standalone_router(hub_reloaded.clone());
        let req_revoked = test_build_signed_pair_request(
            &pairing_secret,
            &[0xb9u8; 32],
            "seeker-x509-revoked",
            "android",
            now_unix_ms(),
            &seeker_bio_hex,
            valid_android_env,
        );
        let (st_rev, body_rev) = send_json(
            app_reloaded.clone(),
            "POST",
            "/api/mesh/pair",
            Some(lan_peer),
            Some(serde_json::to_value(&req_revoked).unwrap()),
        )
        .await;
        assert_eq!(st_rev, StatusCode::FORBIDDEN, "{body_rev}");
        assert!(
            body_rev["detail"]
                .as_str()
                .unwrap_or("")
                .contains("revoked"),
            "{body_rev}"
        );

        // --- Part 2: Apple App Attest CBOR onboarded via X.509 PEM bundle ---
        let apple_root_sk = [0xc1u8; 48];
        let apple_root_pk = p384_public_key_uncompressed(&apple_root_sk).expect("p384 root");
        let apple_root_cert = test_build_x509_cert_der(
            &[0x44, 0x01],
            "Apple App Attest Root CA",
            "Apple App Attest Root CA",
            "20230101000000Z",
            "20380101000000Z",
            &test_der_spki_p384(&apple_root_pk),
            &[test_der_basic_constraints_ext(true)],
            TestCertSigner::P384(&apple_root_sk),
        );
        let apple_root_pem = format!(
            "-----BEGIN CERTIFICATE-----\n{}\n-----END CERTIFICATE-----\n",
            base64_encode_standard(&apple_root_cert)
        );
        hub_reloaded
            .load_trusted_roots_from_pem_or_json_with_label(
                &apple_root_pem,
                Some("apple_app_attest_root_g1"),
            )
            .expect("onboard Apple App Attest Root CA PEM");
        let app_id = "TEAM777777.design.selfware.substrate";
        hub_reloaded
            .set_expected_apple_app_id(Some(app_id.to_string()))
            .expect("set expected apple app id");
        hub_reloaded
            .save_trusted_roots_to_disk()
            .expect("save updated roots");

        let apple_inter_sk = [0xc2u8; 48];
        let apple_inter_pk = p384_public_key_uncompressed(&apple_inter_sk).expect("p384 inter");
        let apple_inter_cert = test_build_x509_cert_der(
            &[0x44, 0x02],
            "Apple App Attest Root CA",
            "Apple App Attest CA 1",
            "20240101000000Z",
            "20350101000000Z",
            &test_der_spki_p384(&apple_inter_pk),
            &[test_der_basic_constraints_ext(true)],
            TestCertSigner::P384(&apple_root_sk),
        );
        let cred_sk = [0xc3u8; 32];
        let cred_pk = p256_public_key_uncompressed(&cred_sk).expect("cred pk");
        let key_id_bytes = sha256_bytes(&cred_pk);

        let ios_transport = [0xc4u8; 32];
        let ios_bio_sk = [0xc5u8; 32];
        let ios_bio_pk = p256_public_key_uncompressed(&ios_bio_sk).expect("ios bio pk");
        let ios_bio_hex = hex::encode(ios_bio_pk);
        let ios_nonce = "fedcba9876543210fedcba9876543210";
        let client_data_json = format!(
            "{{\"biometric_pubkey_hex\":\"{ios_bio_hex}\",\"challenge_nonce_hex\":\"{ios_nonce}\",\"device_id\":\"iphone-cbor-01\",\"platform\":\"ios\"}}"
        );

        let mut auth_data = Vec::with_capacity(87);
        auth_data.extend_from_slice(&sha256_bytes(app_id.as_bytes()));
        auth_data.push(0x40);
        auth_data.extend_from_slice(&0u32.to_be_bytes());
        auth_data.extend_from_slice(b"appattest\0\0\0\0\0\0\0");
        auth_data.extend_from_slice(&32u16.to_be_bytes());
        auth_data.extend_from_slice(&key_id_bytes);

        let mut nonce_composite = auth_data.clone();
        nonce_composite.extend_from_slice(&sha256_bytes(client_data_json.as_bytes()));
        let apple_nonce = sha256_bytes(&nonce_composite);

        let cred_cert = test_build_x509_cert_der(
            &[0x44, 0x03],
            "Apple App Attest CA 1",
            "Apple App Attest Credential",
            "20250101000000Z",
            "20320101000000Z",
            &p256_spki_der_from_uncompressed(&cred_pk),
            &[test_der_apple_nonce_ext(&apple_nonce)],
            TestCertSigner::P384(&apple_inter_sk),
        );

        let mut cbor = test_cbor_head(5, 3);
        cbor.extend_from_slice(&test_cbor_text("fmt"));
        cbor.extend_from_slice(&test_cbor_text("apple-appattest"));
        cbor.extend_from_slice(&test_cbor_text("attStmt"));
        cbor.extend_from_slice(&test_cbor_head(5, 1));
        cbor.extend_from_slice(&test_cbor_text("x5c"));
        cbor.extend_from_slice(&test_cbor_head(4, 2));
        cbor.extend_from_slice(&test_cbor_bytes(&cred_cert));
        cbor.extend_from_slice(&test_cbor_bytes(&apple_inter_cert));
        cbor.extend_from_slice(&test_cbor_text("authData"));
        cbor.extend_from_slice(&test_cbor_bytes(&auth_data));

        let ios_env = HardwareBiometricAttestationEnvelope {
            algorithm: BIOMETRIC_ALG_P256_ECDSA_SHA256.to_string(),
            biometric_pubkey_hex: ios_bio_hex.clone(),
            key_provenance: "secure_enclave".to_string(),
            hardware_backed: true,
            attestation_format: Some(ATTESTATION_FORMAT_APPLE_APP_ATTEST_CBOR_V1.to_string()),
            app_attest_object_b64: Some(base64_encode_standard(&cbor)),
            app_attest_key_id: Some(base64_encode_standard(&key_id_bytes)),
            app_attest_client_data_json: Some(client_data_json),
            challenge_nonce_hex: Some(ios_nonce.to_string()),
            ..Default::default()
        };

        // Tampered clientData must fail closed!
        let mut bad_ios_env = ios_env.clone();
        bad_ios_env.challenge_nonce_hex = Some("00000000000000000000000000000000".to_string());
        bad_ios_env.app_attest_client_data_json = Some(format!(
            "{{\"biometric_pubkey_hex\":\"{ios_bio_hex}\",\"challenge_nonce_hex\":\"00000000000000000000000000000000\",\"device_id\":\"iphone-cbor-01\",\"platform\":\"ios\"}}"
        ));
        let hub_ios = Arc::new(DeviceMeshHub::new(
            dir.path(),
            "http://127.0.0.1:8787/v1",
            "lfm3-1.7b-gsq-1gb",
        ));
        let ios_secret = *hub_ios
            .bootstrap_for_endpoint("http://127.0.0.1:7777")
            .shared_secret();
        let app_ios = standalone_router(hub_ios.clone());

        let req_ios_bad = test_build_signed_pair_request(
            &ios_secret,
            &ios_transport,
            "iphone-cbor-01",
            "ios",
            now_unix_ms(),
            &ios_bio_hex,
            bad_ios_env,
        );
        let (st_ios_bad, body_ios_bad) = send_json(
            app_ios.clone(),
            "POST",
            "/api/mesh/pair",
            Some(lan_peer),
            Some(serde_json::to_value(&req_ios_bad).unwrap()),
        )
        .await;
        assert_eq!(st_ios_bad, StatusCode::FORBIDDEN, "{body_ios_bad}");

        // Valid Apple App Attest CBOR succeeds on a fresh hub that auto-loaded `.selfware/mesh_trusted_roots.json`!
        if now_unix_ms() % 30_000 >= 25_000 {
            let wait_ms = 30_050_u64.saturating_sub(now_unix_ms() % 30_000);
            tokio::time::sleep(Duration::from_millis(wait_ms)).await;
        }
        let ios_next_step_ms = (now_unix_ms() / 30_000 + 1) * 30_000 + 1_000;
        let req_ios_ok = test_build_signed_pair_request(
            &ios_secret,
            &ios_transport,
            "iphone-cbor-01",
            "ios",
            ios_next_step_ms,
            &ios_bio_hex,
            ios_env,
        );
        let (st_ios_ok, body_ios_ok) = send_json(
            app_ios,
            "POST",
            "/api/mesh/pair",
            Some(lan_peer),
            Some(serde_json::to_value(&req_ios_ok).unwrap()),
        )
        .await;
        assert_eq!(st_ios_ok, StatusCode::OK, "{body_ios_ok}");
        assert_eq!(body_ios_ok["biometric_hardware_attested"], true);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn decide_approval_rejects_concurrent_revoke_repair_pairing_generation_race_and_unverified_file_toctou(
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        let desktop_seed = [0xd1u8; 32];
        let pairing_secret = [0xd2u8; 32];
        let hub = Arc::new(DeviceMeshHub::with_keys(
            dir.path(),
            "http://127.0.0.1:8787/v1",
            "lfm3-1.7b-gsq-1gb",
            desktop_seed,
            pairing_secret,
        ));
        let root_sk = [0xd3u8; 32];
        let root_pk = p256_public_key_uncompressed(&root_sk).expect("root pk");
        hub.register_trusted_attestation_root_p256("race_root_v1", &root_pk)
            .expect("register root");
        let app = standalone_router(hub.clone());
        let peer: SocketAddr = "192.168.1.77:51000".parse().expect("peer");

        // Pair initial device generation.
        let dev_seed_1 = [0xd4u8; 32];
        let bio_sk_1 = [0xd5u8; 32];
        let bio_pk_1 = p256_public_key_uncompressed(&bio_sk_1).expect("bio pk 1");
        let pair_req_1 = pair_test_device_with_p256_hardware_attestation(
            &pairing_secret,
            &dev_seed_1,
            &root_sk,
            &bio_sk_1,
            "race-phone-01",
            "ios",
            "secure_enclave",
            now_unix_ms(),
        );
        let (p1_st, p1_body) = send_json(
            app.clone(),
            "POST",
            "/api/mesh/pair",
            Some(peer),
            Some(serde_json::to_value(&pair_req_1).unwrap()),
        )
        .await;
        assert_eq!(p1_st, StatusCode::OK, "{p1_body}");
        let gen1 = p1_body["pairing_generation"].as_u64().expect("gen1");
        assert!(gen1 >= 1);

        // --- Case 1: Concurrent revoke while `/decide` is mid-flight inside closure revalidator ---
        let payload_bytes = b"shell_exec:echo safe".to_vec();
        let (card1, mut rx1) = hub
            .stage_approval_with_waiter(ApprovalCardDraft {
                approval_id: "appr_race_revoke_1".to_string(),
                tool_name: "shell_exec".to_string(),
                risk_label: "[runs command]".to_string(),
                summary: "echo safe".to_string(),
                diff_or_preview: "echo safe".to_string(),
                canonical_payload: payload_bytes.clone(),
                ttl_ms: 60_000,
            })
            .expect("stage card1");
        let sha1 = card1.payload_sha256.clone();
        let (entered_tx1, entered_rx1) = std::sync::mpsc::sync_channel::<()>(1);
        let (release_tx1, release_rx1) = std::sync::mpsc::sync_channel::<()>(1);
        let release_rx1 = Arc::new(Mutex::new(release_rx1));
        let sha1_cl = sha1.clone();
        hub.register_toctou_revalidator("appr_race_revoke_1", move || {
            let _ = entered_tx1.send(());
            let _ = release_rx1.lock().unwrap().recv();
            sha1_cl.clone()
        });

        let ts1 = now_unix_ms();
        let sig1 = ed25519_sign(
            &dev_seed_1,
            build_approval_decision_transcript("appr_race_revoke_1", &sha1, "once", ts1, "face_id")
                .as_bytes(),
        );
        let bio_sig1 = sign_p256_biometric_assertion_der_hex(
            &bio_sk_1,
            "race-phone-01",
            "appr_race_revoke_1",
            &card1.biometric_challenge_nonce,
            &sha1,
            "once",
            ts1,
            "face_id",
        );
        let app_task1 = app.clone();
        let decide_fut1 = tokio::spawn(async move {
            send_json(
                app_task1,
                "POST",
                "/api/mesh/approvals/appr_race_revoke_1/decide",
                Some(peer),
                Some(json!({
                    "device_id": "race-phone-01",
                    "payload_sha256": sha1,
                    "decision": "once",
                    "timestamp_ms": ts1,
                    "biometric_modality": "face_id",
                    "signature_hex": hex::encode(sig1),
                    "biometric_key_algorithm": "p256_ecdsa_sha256",
                    "biometric_pubkey_hex": hex::encode(bio_pk_1),
                    "biometric_challenge_nonce": card1.biometric_challenge_nonce,
                    "biometric_assertion_sig_hex": bio_sig1,
                })),
            )
            .await
        });

        tokio::task::spawn_blocking(move || {
            entered_rx1
                .recv_timeout(Duration::from_secs(5))
                .expect("decide entered revalidator");
        })
        .await
        .unwrap();

        // Revoke `race-phone-01` while `/decide` has released the state mutex!
        assert!(hub.revoke_device("race-phone-01"));
        let _ = release_tx1.send(());

        let (dec1_st, dec1_body) = decide_fut1.await.expect("join decide1");
        assert_eq!(dec1_st, StatusCode::CONFLICT, "{dec1_body}");
        assert_eq!(dec1_body["toctou_verified"], false);
        assert!(
            rx1.try_recv().is_err(),
            "revoked device must never release PermissionAnswer::Once"
        );

        // --- Case 2: Concurrent re-pair (bumping `pairing_generation`) while `/decide` is mid-flight ---
        // Use a fresh hub so TOTP window is clean, pair `race-phone-02`, then mid-flight re-pair `race-phone-02`!
        let dir2 = tempfile::tempdir().expect("tempdir2");
        let hub2 = Arc::new(DeviceMeshHub::with_keys(
            dir2.path(),
            "http://127.0.0.1:8787/v1",
            "lfm3-1.7b-gsq-1gb",
            desktop_seed,
            pairing_secret,
        ));
        hub2.register_trusted_attestation_root_p256("race_root_v1", &root_pk)
            .expect("register root2");
        let app2 = standalone_router(hub2.clone());

        // Align away from the tail of a 30s TOTP boundary so `pair_2a` lands deterministically in
        // step `T - 1` (never `T - 2`) and `pair_2b` lands in step `T`.
        if now_unix_ms() % 30_000 >= 25_000 {
            let wait_ms = 30_050_u64.saturating_sub(now_unix_ms() % 30_000);
            tokio::time::sleep(Duration::from_millis(wait_ms)).await;
        }
        let pair_2a_prev_step_ms = (now_unix_ms() / 30_000) * 30_000 - 1_000;
        let pair_2a = pair_test_device_with_p256_hardware_attestation(
            &pairing_secret,
            &dev_seed_1,
            &root_sk,
            &bio_sk_1,
            "race-phone-02",
            "ios",
            "secure_enclave",
            pair_2a_prev_step_ms,
        );
        let (p2a_st, p2a_body) = send_json(
            app2.clone(),
            "POST",
            "/api/mesh/pair",
            Some(peer),
            Some(serde_json::to_value(&pair_2a).unwrap()),
        )
        .await;
        assert_eq!(p2a_st, StatusCode::OK, "{p2a_body}");
        let gen_a = p2a_body["pairing_generation"].as_u64().unwrap();

        let (card2, mut rx2) = hub2
            .stage_approval_with_waiter(ApprovalCardDraft {
                approval_id: "appr_race_repair_2".to_string(),
                tool_name: "shell_exec".to_string(),
                risk_label: "[runs command]".to_string(),
                summary: "echo step2".to_string(),
                diff_or_preview: "echo step2".to_string(),
                canonical_payload: payload_bytes.clone(),
                ttl_ms: 60_000,
            })
            .expect("stage card2");
        let sha2 = card2.payload_sha256.clone();
        let (entered_tx2, entered_rx2) = std::sync::mpsc::sync_channel::<()>(1);
        let (release_tx2, release_rx2) = std::sync::mpsc::sync_channel::<()>(1);
        let release_rx2 = Arc::new(Mutex::new(release_rx2));
        let sha2_cl = sha2.clone();
        hub2.register_toctou_revalidator("appr_race_repair_2", move || {
            let _ = entered_tx2.send(());
            let _ = release_rx2.lock().unwrap().recv();
            sha2_cl.clone()
        });

        let ts2 = now_unix_ms();
        let sig2 = ed25519_sign(
            &dev_seed_1,
            build_approval_decision_transcript("appr_race_repair_2", &sha2, "once", ts2, "face_id")
                .as_bytes(),
        );
        let bio_sig2 = sign_p256_biometric_assertion_der_hex(
            &bio_sk_1,
            "race-phone-02",
            "appr_race_repair_2",
            &card2.biometric_challenge_nonce,
            &sha2,
            "once",
            ts2,
            "face_id",
        );
        let app_task2 = app2.clone();
        let decide_fut2 = tokio::spawn(async move {
            send_json(
                app_task2,
                "POST",
                "/api/mesh/approvals/appr_race_repair_2/decide",
                Some(peer),
                Some(json!({
                    "device_id": "race-phone-02",
                    "payload_sha256": sha2,
                    "decision": "once",
                    "timestamp_ms": ts2,
                    "biometric_modality": "face_id",
                    "signature_hex": hex::encode(sig2),
                    "biometric_key_algorithm": "p256_ecdsa_sha256",
                    "biometric_pubkey_hex": hex::encode(bio_pk_1),
                    "biometric_challenge_nonce": card2.biometric_challenge_nonce,
                    "biometric_assertion_sig_hex": bio_sig2,
                })),
            )
            .await
        });

        tokio::task::spawn_blocking(move || {
            entered_rx2
                .recv_timeout(Duration::from_secs(5))
                .expect("decide2 entered revalidator");
        })
        .await
        .unwrap();

        // Re-pair `race-phone-02` (even with the SAME keys!) while `/decide` is mid-flight, bumping `pairing_generation`!
        let pair_2b = pair_test_device_with_p256_hardware_attestation(
            &pairing_secret,
            &dev_seed_1,
            &root_sk,
            &bio_sk_1,
            "race-phone-02",
            "ios",
            "secure_enclave",
            now_unix_ms(),
        );
        let (p2b_st, p2b_body) = send_json(
            app2.clone(),
            "POST",
            "/api/mesh/pair",
            Some(peer),
            Some(serde_json::to_value(&pair_2b).unwrap()),
        )
        .await;
        assert_eq!(p2b_st, StatusCode::OK, "{p2b_body}");
        let gen_b = p2b_body["pairing_generation"].as_u64().unwrap();
        assert!(gen_b > gen_a, "re-pair must advance pairing_generation");

        let _ = release_tx2.send(());
        let (dec2_st, dec2_body) = decide_fut2.await.expect("join decide2");
        assert_eq!(dec2_st, StatusCode::CONFLICT, "{dec2_body}");
        assert_eq!(dec2_body["error"], "device_pairing_generation_mismatch");
        assert_eq!(dec2_body["toctou_verified"], false);
        assert!(
            rx2.try_recv().is_err(),
            "stale pairing_generation decision must never release PermissionAnswer::Once"
        );

        // --- Case 3: Workspace-writing card without live `WorkspaceFileRevalidator` (`!live_workspace_toctou_verified`) fails closed on `"once"`! ---
        let (card3, mut rx3) = hub2
            .stage_approval_with_waiter(ApprovalCardDraft {
                approval_id: "appr_ws_unverified_3".to_string(),
                tool_name: "file_edit".to_string(),
                risk_label: "[writes workspace]".to_string(),
                summary: "src/lib.rs".to_string(),
                diff_or_preview: "+unsafe {}".to_string(),
                canonical_payload: b"static-unverified-file-payload".to_vec(),
                ttl_ms: 60_000,
            })
            .expect("stage card3");
        let sha3 = card3.payload_sha256.clone();
        let sha3_cl = sha3.clone();
        hub2.register_toctou_revalidator("appr_ws_unverified_3", move || sha3_cl.clone());

        let ts3 = now_unix_ms();
        let sig3 = ed25519_sign(
            &dev_seed_1,
            build_approval_decision_transcript(
                "appr_ws_unverified_3",
                &sha3,
                "once",
                ts3,
                "face_id",
            )
            .as_bytes(),
        );
        let bio_sig3 = sign_p256_biometric_assertion_der_hex(
            &bio_sk_1,
            "race-phone-02",
            "appr_ws_unverified_3",
            &card3.biometric_challenge_nonce,
            &sha3,
            "once",
            ts3,
            "face_id",
        );
        let (dec3_st, dec3_body) = send_json(
            app2,
            "POST",
            "/api/mesh/approvals/appr_ws_unverified_3/decide",
            Some(peer),
            Some(json!({
                "device_id": "race-phone-02",
                "payload_sha256": sha3,
                "decision": "once",
                "timestamp_ms": ts3,
                "biometric_modality": "face_id",
                "signature_hex": hex::encode(sig3),
                "biometric_key_algorithm": "p256_ecdsa_sha256",
                "biometric_pubkey_hex": hex::encode(bio_pk_1),
                "biometric_challenge_nonce": card3.biometric_challenge_nonce,
                "biometric_assertion_sig_hex": bio_sig3,
            })),
        )
        .await;
        assert_eq!(dec3_st, StatusCode::CONFLICT, "{dec3_body}");
        assert_eq!(dec3_body["error"], "approval_workspace_toctou_required");
        assert_eq!(dec3_body["toctou_verified"], false);
        assert!(
            rx3.try_recv().is_err(),
            "workspace-writing card with toctou_verified==false must never release PermissionAnswer::Once"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn decide_approval_rejects_concurrent_revoke_and_repair_same_device_id_with_new_keys_and_attestation_root(
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        let desktop_seed = [0xe1u8; 32];
        let pairing_secret = [0xe2u8; 32];
        let hub = Arc::new(DeviceMeshHub::with_keys(
            dir.path(),
            "http://127.0.0.1:8787/v1",
            "lfm3-1.7b-gsq-1gb",
            desktop_seed,
            pairing_secret,
        ));
        let root_sk_1 = [0xe3u8; 32];
        let root_pk_1 = p256_public_key_uncompressed(&root_sk_1).expect("root pk 1");
        let root_sk_2 = [0xe4u8; 32];
        let root_pk_2 = p256_public_key_uncompressed(&root_sk_2).expect("root pk 2");
        hub.register_trusted_attestation_root_p256("att_root_v1", &root_pk_1)
            .expect("register root v1");
        hub.register_trusted_attestation_root_p256("att_root_v2", &root_pk_2)
            .expect("register root v2");

        let app = standalone_router(hub.clone());
        let peer: SocketAddr = "192.168.1.88:52000".parse().expect("peer");

        // Align away from the tail of a 30s TOTP boundary so initial pair lands in step T-1
        // and concurrent re-pair lands in step T without colliding on TOTP replay defense.
        if now_unix_ms() % 30_000 >= 25_000 {
            let wait_ms = 30_050_u64.saturating_sub(now_unix_ms() % 30_000);
            tokio::time::sleep(Duration::from_millis(wait_ms)).await;
        }
        let pair_prev_step_ms = (now_unix_ms() / 30_000) * 30_000 - 1_000;

        let dev_seed_old = [0xe5u8; 32];
        let bio_sk_old = [0xe6u8; 32];
        let bio_pk_old = p256_public_key_uncompressed(&bio_sk_old).expect("bio pk old");
        let pair_old = pair_test_device_with_p256_hardware_attestation(
            &pairing_secret,
            &dev_seed_old,
            &root_sk_1,
            &bio_sk_old,
            "same-phone-id",
            "ios",
            "secure_enclave",
            pair_prev_step_ms,
        );
        let (p_old_st, p_old_body) = send_json(
            app.clone(),
            "POST",
            "/api/mesh/pair",
            Some(peer),
            Some(serde_json::to_value(&pair_old).unwrap()),
        )
        .await;
        assert_eq!(p_old_st, StatusCode::OK, "{p_old_body}");
        let gen_old = p_old_body["pairing_generation"].as_u64().expect("gen_old");

        // Stage approval card and synchronize inside `closure_revalidator` between initial
        // verification lock and final commit lock.
        let payload_bytes = b"shell_exec:echo critical".to_vec();
        let (card, mut rx) = hub
            .stage_approval_with_waiter(ApprovalCardDraft {
                approval_id: "appr_revoke_repair_same_id".to_string(),
                tool_name: "shell_exec".to_string(),
                risk_label: "[runs command]".to_string(),
                summary: "echo critical".to_string(),
                diff_or_preview: "echo critical".to_string(),
                canonical_payload: payload_bytes.clone(),
                ttl_ms: 60_000,
            })
            .expect("stage card");
        let sha = card.payload_sha256.clone();
        let (entered_tx, entered_rx) = std::sync::mpsc::sync_channel::<()>(1);
        let (release_tx, release_rx) = std::sync::mpsc::sync_channel::<()>(1);
        let release_rx = Arc::new(Mutex::new(release_rx));
        let sha_cl = sha.clone();
        hub.register_toctou_revalidator("appr_revoke_repair_same_id", move || {
            let _ = entered_tx.send(());
            let _ = release_rx.lock().unwrap().recv();
            sha_cl.clone()
        });

        let ts = now_unix_ms();
        let sig = ed25519_sign(
            &dev_seed_old,
            build_approval_decision_transcript(
                "appr_revoke_repair_same_id",
                &sha,
                "once",
                ts,
                "face_id",
            )
            .as_bytes(),
        );
        let bio_sig = sign_p256_biometric_assertion_der_hex(
            &bio_sk_old,
            "same-phone-id",
            "appr_revoke_repair_same_id",
            &card.biometric_challenge_nonce,
            &sha,
            "once",
            ts,
            "face_id",
        );

        let app_for_decide = app.clone();
        let decide_fut = tokio::spawn(async move {
            send_json(
                app_for_decide,
                "POST",
                "/api/mesh/approvals/appr_revoke_repair_same_id/decide",
                Some(peer),
                Some(json!({
                    "device_id": "same-phone-id",
                    "payload_sha256": sha,
                    "decision": "once",
                    "timestamp_ms": ts,
                    "biometric_modality": "face_id",
                    "signature_hex": hex::encode(sig),
                    "biometric_key_algorithm": "p256_ecdsa_sha256",
                    "biometric_pubkey_hex": hex::encode(bio_pk_old),
                    "biometric_challenge_nonce": card.biometric_challenge_nonce,
                    "biometric_assertion_sig_hex": bio_sig,
                })),
            )
            .await
        });

        tokio::task::spawn_blocking(move || {
            entered_rx
                .recv_timeout(Duration::from_secs(5))
                .expect("decide entered closure_revalidator");
        })
        .await
        .unwrap();

        // Concurrently REVOKE `same-phone-id` AND RE-PAIR under the EXACT SAME `device_id`
        // with brand-new Ed25519 key, brand-new biometric P-256 key, brand-new attestation root
        // (`root_sk_2`), and bumped `pairing_generation`!
        assert!(hub.revoke_device("same-phone-id"));

        let dev_seed_new = [0xe7u8; 32];
        let bio_sk_new = [0xe8u8; 32];
        let pair_new = pair_test_device_with_p256_hardware_attestation(
            &pairing_secret,
            &dev_seed_new,
            &root_sk_2,
            &bio_sk_new,
            "same-phone-id",
            "ios",
            "secure_enclave",
            now_unix_ms(),
        );
        let (p_new_st, p_new_body) = send_json(
            app.clone(),
            "POST",
            "/api/mesh/pair",
            Some(peer),
            Some(serde_json::to_value(&pair_new).unwrap()),
        )
        .await;
        assert_eq!(p_new_st, StatusCode::OK, "{p_new_body}");
        let gen_new = p_new_body["pairing_generation"].as_u64().expect("gen_new");
        assert!(
            gen_new > gen_old,
            "revoke + re-pair must bump pairing_generation"
        );

        // Release `closure_revalidator` so `/decide` enters the final commit lock.
        let _ = release_tx.send(());

        let (dec_st, dec_body) = decide_fut.await.expect("join decide");
        assert_eq!(dec_st, StatusCode::CONFLICT, "{dec_body}");
        assert_eq!(dec_body["error"], "device_pairing_generation_mismatch");
        assert_eq!(dec_body["toctou_verified"], false);
        assert!(
            rx.try_recv().is_err(),
            "concurrent revoke + re-pair under same device_id must never release approval_waiters"
        );
        {
            let guard = hub.state.lock().expect("hub lock");
            let staged_card = guard
                .approvals
                .get("appr_revoke_repair_same_id")
                .expect("card still present");
            assert_eq!(
                staged_card.status,
                ApprovalCardStatus::Pending,
                "rejected /decide must never transition card to Decided"
            );
            assert!(staged_card.resolution.is_none());
            assert!(
                guard
                    .approval_waiters
                    .contains_key("appr_revoke_repair_same_id"),
                "rejected /decide must leave approval_waiters intact"
            );
        }

        // Also verify commit-lock attestation-root Some/None parity check independently fails closed
        // (`409 Conflict`) even if pairing_generation and keys are unchanged!
        let (card_att, mut rx_att) = hub
            .stage_approval_with_waiter(ApprovalCardDraft {
                approval_id: "appr_att_root_parity".to_string(),
                tool_name: "shell_exec".to_string(),
                risk_label: "[runs command]".to_string(),
                summary: "echo parity".to_string(),
                diff_or_preview: "echo parity".to_string(),
                canonical_payload: payload_bytes,
                ttl_ms: 60_000,
            })
            .expect("stage card_att");
        let sha_att = card_att.payload_sha256.clone();
        let hub_for_tamper = hub.clone();
        let sha_att_cl = sha_att.clone();
        hub.register_toctou_revalidator("appr_att_root_parity", move || {
            let mut guard = hub_for_tamper.state.lock().unwrap();
            let dev = guard.paired_devices.get_mut("same-phone-id").unwrap();
            dev.biometric_attestation_root_spki_sha256_hex = None;
            sha_att_cl.clone()
        });
        let bio_pk_new = p256_public_key_uncompressed(&bio_sk_new).expect("bio pk new");
        let ts_att = now_unix_ms();
        let sig_att = ed25519_sign(
            &dev_seed_new,
            build_approval_decision_transcript(
                "appr_att_root_parity",
                &sha_att,
                "once",
                ts_att,
                "face_id",
            )
            .as_bytes(),
        );
        let bio_sig_att = sign_p256_biometric_assertion_der_hex(
            &bio_sk_new,
            "same-phone-id",
            "appr_att_root_parity",
            &card_att.biometric_challenge_nonce,
            &sha_att,
            "once",
            ts_att,
            "face_id",
        );
        let (dec_att_st, dec_att_body) = send_json(
            app,
            "POST",
            "/api/mesh/approvals/appr_att_root_parity/decide",
            Some(peer),
            Some(json!({
                "device_id": "same-phone-id",
                "payload_sha256": sha_att,
                "decision": "once",
                "timestamp_ms": ts_att,
                "biometric_modality": "face_id",
                "signature_hex": hex::encode(sig_att),
                "biometric_key_algorithm": "p256_ecdsa_sha256",
                "biometric_pubkey_hex": hex::encode(bio_pk_new),
                "biometric_challenge_nonce": card_att.biometric_challenge_nonce,
                "biometric_assertion_sig_hex": bio_sig_att,
            })),
        )
        .await;
        assert_eq!(dec_att_st, StatusCode::CONFLICT, "{dec_att_body}");
        assert_eq!(dec_att_body["error"], "device_pairing_generation_mismatch");
        assert!(rx_att.try_recv().is_err());
        assert_eq!(
            hub.state
                .lock()
                .unwrap()
                .approvals
                .get("appr_att_root_parity")
                .unwrap()
                .status,
            ApprovalCardStatus::Pending
        );
    }

    #[tokio::test]
    async fn generic_closure_and_workspace_toctou_parity_for_once_and_deny_plus_server_commit_timestamp(
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        let ws_canon = fs::canonicalize(dir.path()).expect("canon ws");
        let desktop_seed = [0x91u8; 32];
        let pairing_secret = [0x92u8; 32];
        let hub = Arc::new(DeviceMeshHub::with_keys(
            &ws_canon,
            "http://127.0.0.1:8787/v1",
            "lfm3-1.7b-gsq-1gb",
            desktop_seed,
            pairing_secret,
        ));
        let root_sk = [0x93u8; 32];
        let root_pk = p256_public_key_uncompressed(&root_sk).expect("root pk");
        hub.register_trusted_attestation_root_p256("parity_root_v1", &root_pk)
            .expect("register root");

        let app = standalone_router(hub.clone());
        let peer: SocketAddr = "192.168.1.91:51000".parse().expect("peer");
        let dev_seed = [0x94u8; 32];
        let bio_sk = [0x95u8; 32];
        let bio_pk = p256_public_key_uncompressed(&bio_sk).expect("bio pk");
        let bio_pk_hex = hex::encode(bio_pk);

        assert!(
            !hub.can_originate_remote_approvals(),
            "hub without paired hardware-attested device must not originate remote approvals"
        );
        let pair_req = pair_test_device_with_p256_hardware_attestation(
            &pairing_secret,
            &dev_seed,
            &root_sk,
            &bio_sk,
            "parity-phone",
            "ios",
            "secure_enclave",
            now_unix_ms(),
        );
        let (p_st, p_body) = send_json(
            app.clone(),
            "POST",
            "/api/mesh/pair",
            Some(peer),
            Some(serde_json::to_value(&pair_req).unwrap()),
        )
        .await;
        assert_eq!(p_st, StatusCode::OK, "{p_body}");
        assert!(hub.can_originate_remote_approvals());

        // 1. Workspace-writing tools (`file_multi_edit`, `patch_apply`) classified properly AND
        //    missing `WorkspaceFileRevalidator` (having only a generic closure revalidator) fails
        //    closed with `409 approval_workspace_toctou_required` symmetrically for BOTH `once` AND `deny`!
        for tool in [
            "file_write",
            "file_edit",
            "file_delete",
            "file_fim_edit",
            "file_multi_edit",
            "patch_apply",
        ] {
            assert!(is_workspace_file_write_tool(tool), "{tool}");
            assert!(
                card_requires_workspace_file_toctou(tool, "[runs command]"),
                "{tool} must require workspace file TOCTOU regardless of risk_label"
            );
        }
        assert!(
            !card_requires_workspace_file_toctou("shell_exec", "[writes workspace]"),
            "shell_exec with redirect display tag uses generic closure revalidator"
        );

        for (idx, (tool_name, decision_str)) in [
            ("file_multi_edit", "once"),
            ("file_multi_edit", "deny"),
            ("patch_apply", "once"),
            ("patch_apply", "deny"),
        ]
        .into_iter()
        .enumerate()
        {
            let card_id = format!("appr_ws_parity_{idx}");
            let (card, mut rx) = hub
                .stage_approval_with_waiter(ApprovalCardDraft {
                    approval_id: card_id.clone(),
                    tool_name: tool_name.to_string(),
                    risk_label: "[writes workspace]".to_string(),
                    summary: format!("{tool_name} test"),
                    diff_or_preview: "+change".to_string(),
                    canonical_payload: b"only-generic-closure".to_vec(),
                    ttl_ms: 60_000,
                })
                .expect("stage");
            let sha = card.payload_sha256.clone();
            let sha_cl = sha.clone();
            hub.register_toctou_revalidator(&card_id, move || sha_cl.clone());

            let ts = now_unix_ms();
            let sig = ed25519_sign(
                &dev_seed,
                build_approval_decision_transcript(&card_id, &sha, decision_str, ts, "face_id")
                    .as_bytes(),
            );
            let bio_sig = sign_p256_biometric_assertion_der_hex(
                &bio_sk,
                "parity-phone",
                &card_id,
                &card.biometric_challenge_nonce,
                &sha,
                decision_str,
                ts,
                "face_id",
            );
            let (st, body) = send_json(
                app.clone(),
                "POST",
                &format!("/api/mesh/approvals/{card_id}/decide"),
                Some(peer),
                Some(json!({
                    "device_id": "parity-phone",
                    "payload_sha256": sha,
                    "decision": decision_str,
                    "timestamp_ms": ts,
                    "biometric_modality": "face_id",
                    "signature_hex": hex::encode(sig),
                    "biometric_pubkey_hex": bio_pk_hex,
                    "biometric_challenge_nonce": card.biometric_challenge_nonce,
                    "biometric_assertion_sig_hex": bio_sig,
                })),
            )
            .await;
            assert_eq!(
                st,
                StatusCode::CONFLICT,
                "expected 409 for {tool_name} / {decision_str}: {body}"
            );
            assert_eq!(body["error"], "approval_workspace_toctou_required");
            assert_eq!(body["toctou_verified"], false);
            assert!(rx.try_recv().is_err());
        }

        // 2. Non-workspace generic-closure cards (`shell_exec`):
        //    - Clean revalidation commits identically for BOTH `once` and `deny`, exposing
        //      `server_commit_timestamp_ms` (authoritative server clock) alongside `client_timestamp_ms`.
        //    - Drifted revalidation fails closed (`409`) identically for BOTH `once` and `deny`.
        for (idx, (decision_str, expected_ans)) in [
            ("once", PermissionAnswer::Once),
            ("deny", PermissionAnswer::Deny),
        ]
        .into_iter()
        .enumerate()
        {
            let args_val = json!({ "command": format!("echo parity-{idx}") });
            let mut staged = hub
                .originate_agent_tool_approval(AgentToolApprovalRequest {
                    tool_name: "shell_exec",
                    risk_label: "[runs command]",
                    summary: "echo parity",
                    diff_preview: "echo parity",
                    args: &args_val,
                    workspace_root: &ws_canon,
                    ttl: Some(Duration::from_secs(60)),
                })
                .expect("originate shell_exec");
            let card = staged.card().clone();
            let before_commit_ms = now_unix_ms();
            let client_ts = before_commit_ms.saturating_add(7_500);
            let sig = ed25519_sign(
                &dev_seed,
                build_approval_decision_transcript(
                    &card.approval_id,
                    &card.payload_sha256,
                    decision_str,
                    client_ts,
                    "face_id",
                )
                .as_bytes(),
            );
            let bio_sig = sign_p256_biometric_assertion_der_hex(
                &bio_sk,
                "parity-phone",
                &card.approval_id,
                &card.biometric_challenge_nonce,
                &card.payload_sha256,
                decision_str,
                client_ts,
                "face_id",
            );
            let (st, body) = send_json(
                app.clone(),
                "POST",
                &format!("/api/mesh/approvals/{}/decide", card.approval_id),
                Some(peer),
                Some(json!({
                    "device_id": "parity-phone",
                    "payload_sha256": card.payload_sha256,
                    "decision": decision_str,
                    "timestamp_ms": client_ts,
                    "biometric_modality": "face_id",
                    "signature_hex": hex::encode(sig),
                    "biometric_pubkey_hex": bio_pk_hex,
                    "biometric_challenge_nonce": card.biometric_challenge_nonce,
                    "biometric_assertion_sig_hex": bio_sig,
                })),
            )
            .await;
            let after_commit_ms = now_unix_ms();
            assert_eq!(st, StatusCode::OK, "{body}");
            assert_eq!(body["decision"], decision_str);
            assert_eq!(body["toctou_mode"], "closure");
            assert_eq!(body["toctou_verified"], true);
            assert_eq!(body["workspace_toctou_verified"], false);
            assert_eq!(body["closure_toctou_verified"], true);
            assert_eq!(body["idempotent_replay"], false);
            assert_eq!(body["client_timestamp_ms"].as_u64(), Some(client_ts));
            let srv_ts = body["server_commit_timestamp_ms"]
                .as_u64()
                .expect("server_commit_timestamp_ms");
            assert!(
                srv_ts >= before_commit_ms && srv_ts <= after_commit_ms,
                "server_commit_timestamp_ms ({srv_ts}) must reflect server commit clock [{before_commit_ms}, {after_commit_ms}], not client_ts ({client_ts})"
            );
            assert_eq!(body["decided_at_ms"].as_u64(), Some(srv_ts));

            let cancel = std::sync::atomic::AtomicBool::new(false);
            match staged
                .wait_for_resolution(&cancel, Some(Duration::from_secs(1)))
                .await
            {
                StagedApprovalWaitOutcome::Decided { answer, resolution } => {
                    assert_eq!(answer, expected_ans);
                    let res = resolution.expect("resolution");
                    assert_eq!(res.client_timestamp_ms, client_ts);
                    assert_eq!(res.server_commit_timestamp_ms, srv_ts);
                    assert_eq!(res.decided_at_ms, srv_ts);
                    assert!(res.closure_toctou_verified);
                }
                other => panic!("expected Decided, got {other:?}"),
            }

            // Drifted generic closure also rejects BOTH `once` and `deny` with `409`.
            let drift_id = format!("appr_cl_drift_{decision_str}");
            let (dcard, mut drx) = hub
                .stage_approval_with_revalidator(
                    ApprovalCardDraft {
                        approval_id: drift_id.clone(),
                        tool_name: "shell_exec".to_string(),
                        risk_label: "[runs command]".to_string(),
                        summary: "echo drift".to_string(),
                        diff_or_preview: "echo drift".to_string(),
                        canonical_payload: b"orig-shell-payload".to_vec(),
                        ttl_ms: 60_000,
                    },
                    || Ok(sha256_hex(b"drifted-shell-payload")),
                )
                .expect("stage drift");
            let dts = now_unix_ms();
            let dsig = ed25519_sign(
                &dev_seed,
                build_approval_decision_transcript(
                    &drift_id,
                    &dcard.payload_sha256,
                    decision_str,
                    dts,
                    "face_id",
                )
                .as_bytes(),
            );
            let dbio = sign_p256_biometric_assertion_der_hex(
                &bio_sk,
                "parity-phone",
                &drift_id,
                &dcard.biometric_challenge_nonce,
                &dcard.payload_sha256,
                decision_str,
                dts,
                "face_id",
            );
            let (dst, dbody) = send_json(
                app.clone(),
                "POST",
                &format!("/api/mesh/approvals/{drift_id}/decide"),
                Some(peer),
                Some(json!({
                    "device_id": "parity-phone",
                    "payload_sha256": dcard.payload_sha256,
                    "decision": decision_str,
                    "timestamp_ms": dts,
                    "biometric_modality": "face_id",
                    "signature_hex": hex::encode(dsig),
                    "biometric_pubkey_hex": bio_pk_hex,
                    "biometric_challenge_nonce": dcard.biometric_challenge_nonce,
                    "biometric_assertion_sig_hex": dbio,
                })),
            )
            .await;
            assert_eq!(dst, StatusCode::CONFLICT, "{dbody}");
            assert_eq!(dbody["error"], "approval_workspace_toctou_mismatch");
            assert!(drx.try_recv().is_err());
        }

        // 3. `Absent` baseline target (creating a new file via `file_write`) fails closed (`409`)
        //    when a file appears at that path after staging, and target extraction rejects traversal/symlinks.
        let new_file_args = json!({
            "path": "brand_new.txt",
            "content": "created safely\n"
        });
        let staged_absent = hub
            .originate_agent_tool_approval(AgentToolApprovalRequest {
                tool_name: "file_write",
                risk_label: "[writes workspace]",
                summary: "brand_new.txt",
                diff_preview: "+created safely",
                args: &new_file_args,
                workspace_root: &ws_canon,
                ttl: Some(Duration::from_secs(60)),
            })
            .expect("originate absent file_write");
        let absent_card = staged_absent.card().clone();
        // Materialize an unexpected file at `brand_new.txt` before `/decide`!
        fs::write(ws_canon.join("brand_new.txt"), b"race-created!\n").expect("write race file");
        let ats = now_unix_ms();
        let asig = ed25519_sign(
            &dev_seed,
            build_approval_decision_transcript(
                &absent_card.approval_id,
                &absent_card.payload_sha256,
                "once",
                ats,
                "face_id",
            )
            .as_bytes(),
        );
        let abio = sign_p256_biometric_assertion_der_hex(
            &bio_sk,
            "parity-phone",
            &absent_card.approval_id,
            &absent_card.biometric_challenge_nonce,
            &absent_card.payload_sha256,
            "once",
            ats,
            "face_id",
        );
        let (ast, abody) = send_json(
            app,
            "POST",
            &format!("/api/mesh/approvals/{}/decide", absent_card.approval_id),
            Some(peer),
            Some(json!({
                "device_id": "parity-phone",
                "payload_sha256": absent_card.payload_sha256,
                "decision": "once",
                "timestamp_ms": ats,
                "biometric_modality": "face_id",
                "signature_hex": hex::encode(asig),
                "biometric_pubkey_hex": bio_pk_hex,
                "biometric_challenge_nonce": absent_card.biometric_challenge_nonce,
                "biometric_assertion_sig_hex": abio,
            })),
        )
        .await;
        assert_eq!(ast, StatusCode::CONFLICT, "{abody}");
        assert_eq!(abody["error"], "approval_workspace_toctou_mismatch");
        assert!(
            abody["detail"]
                .as_str()
                .unwrap_or_default()
                .contains("workspace_file_mutated_since_staged"),
            "{abody}"
        );
        drop(staged_absent);
        assert_eq!(
            hub.get_approval_card(&absent_card.approval_id)
                .map(|c| c.status),
            Some(ApprovalCardStatus::Cancelled)
        );

        // Fail-closed target extraction checks (`..`, absolute escape, zero-target diff, symlink mode 120000).
        assert!(extract_workspace_write_targets(
            "file_multi_edit",
            &json!({ "edits": [{ "path": "../escape.txt", "old_str": "a", "new_str": "b" }] }),
            &ws_canon,
        )
        .is_err());
        assert!(extract_workspace_write_targets(
            "patch_apply",
            &json!({ "diff": "--- a/../escape.txt\n+++ b/../escape.txt\n@@ -1 +1 @@\n-a\n+b\n" }),
            &ws_canon,
        )
        .is_err());
        assert!(extract_workspace_write_targets(
            "patch_apply",
            &json!({ "diff": "diff --git a/link b/link\nnew file mode 120000\n--- /dev/null\n+++ b/link\n@@ -0,0 +1 @@\n+/etc/passwd\n" }),
            &ws_canon,
        )
        .is_err());
    }

    #[tokio::test]
    async fn approval_expiry_sweep_wakes_waiters_cleans_revalidators_and_bounds_pending_and_terminal_cards(
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        let hub = Arc::new(DeviceMeshHub::with_keys(
            dir.path(),
            "http://127.0.0.1:8787/v1",
            "lfm3-1.7b-gsq-1gb",
            [0xa1u8; 32],
            [0xa2u8; 32],
        ));
        let fpath = dir.path().join("sweep_target.txt");
        fs::write(&fpath, b"hello\n").expect("write");

        let (c1, rx1) = hub
            .stage_approval_with_waiter(ApprovalCardDraft {
                approval_id: "appr_exp_ws_1".to_string(),
                tool_name: "file_edit".to_string(),
                risk_label: "[writes workspace]".to_string(),
                summary: "sweep_target.txt".to_string(),
                diff_or_preview: "+world".to_string(),
                canonical_payload: b"p1".to_vec(),
                ttl_ms: 5_000,
            })
            .expect("stage c1");
        hub.register_workspace_file_revalidator("appr_exp_ws_1", &fpath, b"{}".to_vec());
        hub.mark_target_payload_mutated("appr_exp_ws_1", b"mutated");

        let (c2, rx2) = hub
            .stage_approval_with_revalidator(
                ApprovalCardDraft {
                    approval_id: "appr_exp_cl_2".to_string(),
                    tool_name: "shell_exec".to_string(),
                    risk_label: "[runs command]".to_string(),
                    summary: "echo test".to_string(),
                    diff_or_preview: "echo test".to_string(),
                    canonical_payload: b"p2".to_vec(),
                    ttl_ms: 5_000,
                },
                || Ok("00".repeat(32)),
            )
            .expect("stage c2");

        // Sweep past both cards' `expires_at_ms`.
        let swept = hub.sweep_expired_approvals(c1.expires_at_ms.max(c2.expires_at_ms) + 1);
        assert_eq!(swept, 2);

        // Both waiter channels must wake immediately as closed (`Err`) rather than leaking forever!
        assert!(rx1.await.is_err(), "expired waiter 1 must drop sender");
        assert!(rx2.await.is_err(), "expired waiter 2 must drop sender");

        {
            let guard = hub.state.lock().expect("lock");
            assert_eq!(
                guard.approvals.get("appr_exp_ws_1").map(|c| c.status),
                Some(ApprovalCardStatus::Expired)
            );
            assert_eq!(
                guard.approvals.get("appr_exp_cl_2").map(|c| c.status),
                Some(ApprovalCardStatus::Expired)
            );
            assert!(guard.approval_waiters.is_empty());
            assert!(guard.workspace_file_revalidators.is_empty());
            assert!(guard.toctou_revalidators.is_empty());
            assert!(guard.mutated_payload_hashes.is_empty());
        }

        // Fill `MAX_PENDING_APPROVALS` active pending cards and verify card `MAX_PENDING_APPROVALS + 1`
        // fails closed; then cancel/expire one and verify staging succeeds again.
        let mut live_ids = Vec::new();
        for i in 0..MAX_PENDING_APPROVALS {
            let id = format!("appr_cap_{i:04}");
            let (_card, _rx) = hub
                .stage_approval_with_waiter(ApprovalCardDraft {
                    approval_id: id.clone(),
                    tool_name: "shell_exec".to_string(),
                    risk_label: "[runs command]".to_string(),
                    summary: "cap".to_string(),
                    diff_or_preview: "cap".to_string(),
                    canonical_payload: vec![i as u8],
                    ttl_ms: 600_000,
                })
                .expect("stage within pending cap");
            live_ids.push(id);
        }
        let overflow_err = hub
            .stage_approval_with_waiter(ApprovalCardDraft {
                approval_id: "appr_cap_overflow".to_string(),
                tool_name: "shell_exec".to_string(),
                risk_label: "[runs command]".to_string(),
                summary: "overflow".to_string(),
                diff_or_preview: "overflow".to_string(),
                canonical_payload: b"x".to_vec(),
                ttl_ms: 600_000,
            })
            .expect_err("saturated pending cap must fail closed");
        assert!(overflow_err.contains("saturated"), "{overflow_err}");

        // Cancel all `live_ids`, then generate `MAX_RETAINED_TERMINAL_APPROVALS + 40` cancelled
        // terminal cards and verify retained terminal cards stay bounded at `MAX_RETAINED_TERMINAL_APPROVALS`.
        for id in &live_ids {
            assert!(hub.cancel_staged_approval(id));
        }
        for i in 0..(MAX_RETAINED_TERMINAL_APPROVALS + 40) {
            let id = format!("appr_term_{i:04}");
            let (_c, _r) = hub
                .stage_approval_with_waiter(ApprovalCardDraft {
                    approval_id: id.clone(),
                    tool_name: "shell_exec".to_string(),
                    risk_label: "[runs command]".to_string(),
                    summary: "term".to_string(),
                    diff_or_preview: "term".to_string(),
                    canonical_payload: b"t".to_vec(),
                    ttl_ms: 60_000,
                })
                .expect("stage term");
            assert!(hub.cancel_staged_approval(&id));
        }
        {
            let guard = hub.state.lock().expect("lock");
            let terminal_count = guard
                .approvals
                .values()
                .filter(|c| c.status != ApprovalCardStatus::Pending)
                .count();
            assert_eq!(
                terminal_count, MAX_RETAINED_TERMINAL_APPROVALS,
                "retained terminal cards must stay bounded at MAX_RETAINED_TERMINAL_APPROVALS"
            );
            assert!(
                guard.approvals.contains_key(&format!(
                    "appr_term_{:04}",
                    MAX_RETAINED_TERMINAL_APPROVALS + 39
                )),
                "newest terminal card must be retained"
            );
            assert!(
                !guard.approvals.contains_key("appr_exp_ws_1"),
                "oldest terminal card must be evicted FIFO"
            );
        }
    }

    #[tokio::test]
    async fn audit03_and_audit04_pre_revocation_decide_root_removal_vault_path_and_non_file_tools()
    {
        let dir = tempfile::tempdir().expect("tempdir");
        let ws_canon = fs::canonicalize(dir.path()).expect("canon ws");
        let hub = Arc::new(DeviceMeshHub::new(
            &ws_canon,
            "http://127.0.0.1:8787/v1",
            "lfm3-1.7b-gsq-1gb",
        ));
        let pairing_secret = *hub.pairing_secret_bytes();
        let root_sk = [0xa3u8; 32];
        let root_pk = p256_public_key_uncompressed(&root_sk).expect("root pk");
        hub.register_trusted_attestation_root_p256("audit03_root", &root_pk)
            .expect("register root");

        let app = standalone_router(hub.clone());
        let peer: SocketAddr = "192.168.1.99:54100".parse().expect("peer");
        let dev_seed = [0xa4u8; 32];
        let bio_sk = [0xa5u8; 32];
        let bio_pk = p256_public_key_uncompressed(&bio_sk).expect("bio pk");
        let bio_pk_hex = hex::encode(bio_pk);

        // Align outside TOTP step boundary so step-1 and step+0 are both valid in ±1 window.
        let base_now = {
            let cur = now_unix_ms();
            if cur % 30_000 < 2_000 {
                std::thread::sleep(Duration::from_millis(2_100));
                now_unix_ms()
            } else {
                cur
            }
        };

        // 1. Pair device using step - 1 so step 0 remains available for immediate same-ms re-pair!
        let pair_1_ts = base_now.saturating_sub(30_000);
        let mut pair_1 = pair_test_device_with_p256_hardware_attestation(
            &pairing_secret,
            &dev_seed,
            &root_sk,
            &bio_sk,
            "audit03-phone",
            "ios",
            "secure_enclave",
            pair_1_ts,
        );
        // Re-sign pair_1 with fresh timestamp while using step-1 TOTP code.
        let step_minus_1_totp = totp_6digit(&pairing_secret, pair_1_ts, DEFAULT_TOTP_STEP_SECS);
        let dev_pk_hex = pair_1.device_public_key_hex.clone();
        let tx_1 =
            build_pair_transcript("audit03-phone", &dev_pk_hex, &step_minus_1_totp, base_now);
        let bind_1 = build_biometric_key_bind_transcript(
            "audit03-phone",
            &dev_pk_hex,
            &bio_pk_hex,
            base_now,
        );
        pair_1.totp_code = step_minus_1_totp;
        pair_1.timestamp_ms = base_now;
        pair_1.hmac_hex = hex::encode(hmac_sha256(&pairing_secret, tx_1.as_bytes()));
        pair_1.device_signature_hex = hex::encode(ed25519_sign(&dev_seed, tx_1.as_bytes()));
        pair_1.biometric_key_bind_sig_hex =
            Some(hex::encode(ed25519_sign(&dev_seed, bind_1.as_bytes())));

        let (p1_st, p1_body) = send_json(
            app.clone(),
            "POST",
            "/api/mesh/pair",
            Some(peer),
            Some(serde_json::to_value(&pair_1).unwrap()),
        )
        .await;
        assert_eq!(p1_st, StatusCode::OK, "{p1_body}");
        let paired_at_1 = hub.list_paired_devices()[0].paired_at_ms;

        // Audit-03 #3 & Audit-04 #1: `from_workspace_if_active` reads `.selfware/mesh_vault/mesh_state.json`,
        // and `active_or_persisted_for_workspace` returns the live `Arc<DeviceMeshHub>`.
        assert!(ws_canon
            .join(".selfware")
            .join("mesh_vault")
            .join(MESH_STATE_FILENAME)
            .is_file());
        let disk_loaded = DeviceMeshHub::from_workspace_if_active(&ws_canon)
            .expect("from_workspace_if_active must load .selfware/mesh_vault/mesh_state.json");
        assert!(disk_loaded.can_originate_remote_approvals());
        let live_resolved = DeviceMeshHub::active_or_persisted_for_workspace(&ws_canon)
            .expect("active_or_persisted_for_workspace");
        assert!(
            Arc::ptr_eq(&live_resolved, &hub),
            "active_or_persisted_for_workspace must return the live in-process Arc<DeviceMeshHub>"
        );

        // Stage an approval card BEFORE revocation and pre-sign a `/decide` payload!
        let subagent_args = json!({ "prompt": "inspect workspace", "role": "researcher" });
        let pre_staged = hub
            .originate_agent_tool_approval(AgentToolApprovalRequest {
                tool_name: "subagent",
                risk_label: "[writes workspace]",
                summary: "spawn subagent",
                diff_preview: "subagent researcher",
                args: &subagent_args,
                workspace_root: &ws_canon,
                ttl: Some(Duration::from_secs(60)),
            })
            .expect("originate pre-revoke subagent");
        let pre_card = pre_staged.card().clone();
        let pre_sig_ts = pre_card.created_at_ms;
        let pre_ed_sig = ed25519_sign(
            &dev_seed,
            build_approval_decision_transcript(
                &pre_card.approval_id,
                &pre_card.payload_sha256,
                "once",
                pre_sig_ts,
                "face_id",
            )
            .as_bytes(),
        );
        let pre_bio_sig = sign_p256_biometric_assertion_der_hex(
            &bio_sk,
            "audit03-phone",
            &pre_card.approval_id,
            &pre_card.biometric_challenge_nonce,
            &pre_card.payload_sha256,
            "once",
            pre_sig_ts,
            "face_id",
        );

        // Revoke and immediately re-pair with the EXACT SAME transport + biometric keys!
        assert!(hub.try_revoke_device("audit03-phone").expect("revoke"));
        let repair_now = now_unix_ms();
        let pair_2 = pair_test_device_with_p256_hardware_attestation(
            &pairing_secret,
            &dev_seed,
            &root_sk,
            &bio_sk,
            "audit03-phone",
            "ios",
            "secure_enclave",
            repair_now,
        );
        let (p2_st, p2_body) = send_json(
            app.clone(),
            "POST",
            "/api/mesh/pair",
            Some(peer),
            Some(serde_json::to_value(&pair_2).unwrap()),
        )
        .await;
        assert_eq!(p2_st, StatusCode::OK, "{p2_body}");
        let paired_at_2 = hub.list_paired_devices()[0].paired_at_ms;
        assert!(
            paired_at_2 > paired_at_1 && paired_at_2 > pre_card.created_at_ms,
            "paired_at_ms must strictly advance across revoke+re-pair ({paired_at_1} -> {paired_at_2})"
        );

        // Replaying the pre-revocation `/decide` signature after same-key re-pair MUST fail closed
        // with `409 approval_stale_pairing_generation`!
        let (stale_st, stale_body) = send_json(
            app.clone(),
            "POST",
            &format!("/api/mesh/approvals/{}/decide", pre_card.approval_id),
            Some(peer),
            Some(json!({
                "device_id": "audit03-phone",
                "payload_sha256": pre_card.payload_sha256,
                "decision": "once",
                "timestamp_ms": pre_sig_ts,
                "biometric_modality": "face_id",
                "signature_hex": hex::encode(pre_ed_sig),
                "biometric_pubkey_hex": bio_pk_hex,
                "biometric_challenge_nonce": pre_card.biometric_challenge_nonce,
                "biometric_assertion_sig_hex": pre_bio_sig,
            })),
        )
        .await;
        assert_eq!(stale_st, StatusCode::CONFLICT, "{stale_body}");
        assert_eq!(stale_body["error"], "approval_stale_pairing_generation");

        // Audit-04 #3: Originating a new non-file `[writes workspace]` tool (`subagent`) AFTER re-pair
        // settles cleanly with `200 OK` (no `409 approval_workspace_toctou_required`), while a
        // backdated `timestamp_ms < paired_at_2` on the fresh card is ALSO rejected!
        let mut post_staged = hub
            .originate_agent_tool_approval(AgentToolApprovalRequest {
                tool_name: "subagent",
                risk_label: "[writes workspace]",
                summary: "spawn subagent post-repair",
                diff_preview: "subagent coder",
                args: &subagent_args,
                workspace_root: &ws_canon,
                ttl: Some(Duration::from_secs(60)),
            })
            .expect("originate post-repair subagent");
        let post_card = post_staged.card().clone();
        let backdated_ts = paired_at_2.saturating_sub(1);
        let back_ed_sig = ed25519_sign(
            &dev_seed,
            build_approval_decision_transcript(
                &post_card.approval_id,
                &post_card.payload_sha256,
                "once",
                backdated_ts,
                "face_id",
            )
            .as_bytes(),
        );
        let back_bio_sig = sign_p256_biometric_assertion_der_hex(
            &bio_sk,
            "audit03-phone",
            &post_card.approval_id,
            &post_card.biometric_challenge_nonce,
            &post_card.payload_sha256,
            "once",
            backdated_ts,
            "face_id",
        );
        let (bd_st, bd_body) = send_json(
            app.clone(),
            "POST",
            &format!("/api/mesh/approvals/{}/decide", post_card.approval_id),
            Some(peer),
            Some(json!({
                "device_id": "audit03-phone",
                "payload_sha256": post_card.payload_sha256,
                "decision": "once",
                "timestamp_ms": backdated_ts,
                "biometric_modality": "face_id",
                "signature_hex": hex::encode(back_ed_sig),
                "biometric_pubkey_hex": bio_pk_hex,
                "biometric_challenge_nonce": post_card.biometric_challenge_nonce,
                "biometric_assertion_sig_hex": back_bio_sig,
            })),
        )
        .await;
        assert_eq!(bd_st, StatusCode::CONFLICT, "{bd_body}");
        assert_eq!(bd_body["error"], "approval_stale_pairing_generation");

        let fresh_ts = post_card.created_at_ms.max(paired_at_2);
        let fresh_ed_sig = ed25519_sign(
            &dev_seed,
            build_approval_decision_transcript(
                &post_card.approval_id,
                &post_card.payload_sha256,
                "once",
                fresh_ts,
                "face_id",
            )
            .as_bytes(),
        );
        let fresh_bio_sig = sign_p256_biometric_assertion_der_hex(
            &bio_sk,
            "audit03-phone",
            &post_card.approval_id,
            &post_card.biometric_challenge_nonce,
            &post_card.payload_sha256,
            "once",
            fresh_ts,
            "face_id",
        );
        let (ok_st, ok_body) = send_json(
            app.clone(),
            "POST",
            &format!("/api/mesh/approvals/{}/decide", post_card.approval_id),
            Some(peer),
            Some(json!({
                "device_id": "audit03-phone",
                "payload_sha256": post_card.payload_sha256,
                "decision": "once",
                "timestamp_ms": fresh_ts,
                "biometric_modality": "face_id",
                "signature_hex": hex::encode(fresh_ed_sig),
                "biometric_pubkey_hex": bio_pk_hex,
                "biometric_challenge_nonce": post_card.biometric_challenge_nonce,
                "biometric_assertion_sig_hex": fresh_bio_sig,
            })),
        )
        .await;
        assert_eq!(ok_st, StatusCode::OK, "{ok_body}");
        let cancel = std::sync::atomic::AtomicBool::new(false);
        assert!(matches!(
            post_staged
                .wait_for_resolution(&cancel, Some(Duration::from_secs(1)))
                .await,
            StagedApprovalWaitOutcome::Decided {
                answer: PermissionAnswer::Once,
                ..
            }
        ));

        // Audit-03 #2: Remove trusted attestation root and perform an unattested re-pair (step + 1):
        // must downgrade `biometric_hardware_attested = false` and clear root pins!
        assert!(hub
            .remove_trusted_attestation_root("audit03_root")
            .expect("remove root"));
        let step_plus_1_totp = totp_6digit(
            &pairing_secret,
            now_unix_ms().saturating_add(30_000),
            DEFAULT_TOTP_STEP_SECS,
        );
        let unatt_ts = now_unix_ms();
        let unatt_tx =
            build_pair_transcript("audit03-phone", &dev_pk_hex, &step_plus_1_totp, unatt_ts);
        let unatt_req = PairDeviceRequest {
            device_id: "audit03-phone".to_string(),
            device_name: "iPhone 16 Pro".to_string(),
            platform: "ios".to_string(),
            device_public_key_hex: dev_pk_hex,
            totp_code: step_plus_1_totp,
            timestamp_ms: unatt_ts,
            hmac_hex: hex::encode(hmac_sha256(&pairing_secret, unatt_tx.as_bytes())),
            device_signature_hex: hex::encode(ed25519_sign(&dev_seed, unatt_tx.as_bytes())),
            biometric_pubkey_hex: None,
            biometric_key_algorithm: None,
            biometric_key_bind_sig_hex: None,
            biometric_hardware_attestation: None,
        };
        let (p3_st, p3_body) = send_json(
            app,
            "POST",
            "/api/mesh/pair",
            Some(peer),
            Some(serde_json::to_value(&unatt_req).unwrap()),
        )
        .await;
        assert_eq!(p3_st, StatusCode::OK, "{p3_body}");
        let downgraded = &hub.list_paired_devices()[0];
        assert!(
            !downgraded.biometric_hardware_attested,
            "unattested re-pair after root removal must clear biometric_hardware_attested"
        );
        assert!(downgraded.biometric_attestation_root_hex.is_none());
        assert!(downgraded
            .biometric_attestation_root_spki_sha256_hex
            .is_none());
        assert!(!hub.can_originate_remote_approvals());

        // P0 #5b: `patch_apply` explicitly rejects unsupported `workdir` / `working_dir` / `path` / `cwd` / `directory` / `root`,
        // resolves clean unified diffs against `workspace_root`, and `file_write` preserves trailing whitespace in POSIX filenames (`"note.txt "`).
        fs::create_dir_all(ws_canon.join("subdir")).expect("mkdir subdir");
        for forbidden_field in ["workdir", "working_dir", "path", "cwd", "directory", "root"] {
            let mut bad_patch = serde_json::Map::new();
            bad_patch.insert(forbidden_field.to_string(), json!("subdir"));
            bad_patch.insert(
                "diff".to_string(),
                json!("--- a/root_target.rs\n+++ b/root_target.rs\n@@ -1 +1 @@\n-old\n+new\n"),
            );
            assert!(
                extract_workspace_write_targets(
                    "patch_apply",
                    &Value::Object(bad_patch),
                    &ws_canon
                )
                .is_err(),
                "patch_apply must reject unsupported rebasing field '{forbidden_field}'"
            );
        }
        let patch_targets = extract_workspace_write_targets(
            "patch_apply",
            &json!({
                "diff": "--- a/root_target.rs\n+++ b/root_target.rs\n@@ -1 +1 @@\n-old\n+new\n"
            }),
            &ws_canon,
        )
        .expect("patch_apply targets");
        assert_eq!(patch_targets, vec![ws_canon.join("root_target.rs")]);

        let untrimmed_targets = extract_workspace_write_targets(
            "file_write",
            &json!({ "path": "note.txt ", "content": "exact" }),
            &ws_canon,
        )
        .expect("untrimmed path");
        assert_eq!(untrimmed_targets, vec![ws_canon.join("note.txt ")]);
    }

    #[tokio::test]
    async fn p1_7a_shell_baseline_and_execution_lease_blocks_file_modification_and_symlink_swap() {
        let dir = tempfile::tempdir().expect("tempdir");
        let outside_dir = tempfile::tempdir().expect("outside tempdir");
        let outside_secret = outside_dir.path().join("outside_secret.txt");
        fs::write(&outside_secret, b"DO_NOT_TOUCH\n").expect("write outside");

        let ws_canon = fs::canonicalize(dir.path()).expect("canon ws");
        fs::write(ws_canon.join("foo.txt"), b"original-foo\n").expect("write foo.txt");
        fs::write(ws_canon.join("victim.txt"), b"original-victim\n").expect("write victim.txt");
        fs::write(ws_canon.join("clean_src.txt"), b"clean-copy\n").expect("write clean_src.txt");

        let hub = Arc::new(DeviceMeshHub::new(
            &ws_canon,
            "http://127.0.0.1:8787/v1",
            "lfm3-1.7b-gsq-1gb",
        ));
        let pairing_secret = *hub.pairing_secret_bytes();
        let root_sk = [0x61u8; 32];
        let root_pk = p256_public_key_uncompressed(&root_sk).expect("root pk");
        hub.register_trusted_attestation_root_p256("p1_7a_root", &root_pk)
            .expect("register root");

        let app = standalone_router(hub.clone());
        let peer: SocketAddr = "192.168.1.61:52000".parse().expect("peer");
        let dev_seed = [0x62u8; 32];
        let bio_sk = [0x63u8; 32];
        let bio_pk = p256_public_key_uncompressed(&bio_sk).expect("bio pk");
        let bio_pk_hex = hex::encode(bio_pk);

        let pair_req = pair_test_device_with_p256_hardware_attestation(
            &pairing_secret,
            &dev_seed,
            &root_sk,
            &bio_sk,
            "shell-lease-phone",
            "ios",
            "secure_enclave",
            now_unix_ms(),
        );
        let (p_st, p_body) = send_json(
            app.clone(),
            "POST",
            "/api/mesh/pair",
            Some(peer),
            Some(serde_json::to_value(&pair_req).unwrap()),
        )
        .await;
        assert_eq!(p_st, StatusCode::OK, "{p_body}");

        let approve_on_phone = |app_cl: Router, card: PendingApprovalCard| {
            let bpk_hex = bio_pk_hex.clone();
            async move {
                let ts = now_unix_ms().max(card.created_at_ms);
                let ed_sig = ed25519_sign(
                    &dev_seed,
                    build_approval_decision_transcript(
                        &card.approval_id,
                        &card.payload_sha256,
                        "once",
                        ts,
                        "face_id",
                    )
                    .as_bytes(),
                );
                let bio_sig = sign_p256_biometric_assertion_der_hex(
                    &bio_sk,
                    "shell-lease-phone",
                    &card.approval_id,
                    &card.biometric_challenge_nonce,
                    &card.payload_sha256,
                    "once",
                    ts,
                    "face_id",
                );
                send_json(
                    app_cl,
                    "POST",
                    &format!("/api/mesh/approvals/{}/decide", card.approval_id),
                    Some(peer),
                    Some(json!({
                        "device_id": "shell-lease-phone",
                        "payload_sha256": card.payload_sha256,
                        "decision": "once",
                        "timestamp_ms": ts,
                        "biometric_modality": "face_id",
                        "signature_hex": hex::encode(ed_sig),
                        "biometric_pubkey_hex": bpk_hex,
                        "biometric_challenge_nonce": card.biometric_challenge_nonce,
                        "biometric_assertion_sig_hex": bio_sig,
                    })),
                )
                .await
            }
        };

        // Case 1: `sed -i` approved on mobile, then `foo.txt` modified BEFORE execution -> lease blocks!
        let sed_args = json!({ "command": "sed -i 's/original/patched/' foo.txt" });
        let mut staged_sed = hub
            .originate_agent_tool_approval(AgentToolApprovalRequest {
                tool_name: "shell_exec",
                risk_label: "[runs command]",
                summary: "sed -i foo.txt",
                diff_preview: "sed -i 's/original/patched/' foo.txt",
                args: &sed_args,
                workspace_root: &ws_canon,
                ttl: Some(Duration::from_secs(60)),
            })
            .expect("originate sed -i");
        let sed_card = staged_sed.card().clone();
        let (sed_st, sed_body) = approve_on_phone(app.clone(), sed_card).await;
        assert_eq!(sed_st, StatusCode::OK, "{sed_body}");
        let cancel = std::sync::atomic::AtomicBool::new(false);
        assert!(matches!(
            staged_sed
                .wait_for_resolution(&cancel, Some(Duration::from_secs(1)))
                .await,
            StagedApprovalWaitOutcome::Decided {
                answer: PermissionAnswer::Once,
                ..
            }
        ));
        staged_sed.arm_execution_lease_for_dispatch();

        // Modify `foo.txt` between mobile `/decide` commit and pre-dispatch execution recheck!
        fs::write(ws_canon.join("foo.txt"), b"tampered-after-approval!\n").expect("tamper foo.txt");
        let sed_lease = hub
            .take_armed_execution_lease_for_call("shell_exec", &sed_args, &ws_canon)
            .expect("armed sed lease");
        let _ws_guard = sed_lease.acquire_workspace_lock().await;
        let pre_err = sed_lease
            .verify_before_execution("shell_exec", &sed_args, &ws_canon)
            .expect_err("modified foo.txt after approval must fail pre-dispatch TOCTOU check");
        assert!(
            pre_err.contains("TOCTOU") || pre_err.contains("mutated"),
            "{pre_err}"
        );
        drop(_ws_guard);

        // Case 2: Redirection `> out.txt` (Absent baseline) approved, then `out.txt` swapped with symlink!
        #[cfg(unix)]
        {
            let redir_args = json!({ "command": "echo safe > out.txt" });
            let mut staged_redir = hub
                .originate_agent_tool_approval(AgentToolApprovalRequest {
                    tool_name: "shell_exec",
                    risk_label: "[writes workspace]",
                    summary: "echo safe > out.txt",
                    diff_preview: "echo safe > out.txt",
                    args: &redir_args,
                    workspace_root: &ws_canon,
                    ttl: Some(Duration::from_secs(60)),
                })
                .expect("originate redirect");
            let redir_card = staged_redir.card().clone();
            let (rst, rbody) = approve_on_phone(app.clone(), redir_card).await;
            assert_eq!(rst, StatusCode::OK, "{rbody}");
            let _ = staged_redir
                .wait_for_resolution(&cancel, Some(Duration::from_secs(1)))
                .await;
            staged_redir.arm_execution_lease_for_dispatch();

            std::os::unix::fs::symlink(&outside_secret, ws_canon.join("out.txt"))
                .expect("symlink out.txt");
            let redir_lease = hub
                .take_armed_execution_lease_for_call("shell_exec", &redir_args, &ws_canon)
                .expect("armed redirect lease");
            let _ws_guard = redir_lease.acquire_workspace_lock().await;
            let sym_err = redir_lease
                .verify_before_execution("shell_exec", &redir_args, &ws_canon)
                .expect_err("symlink created at Absent redirection target must fail closed");
            assert!(
                sym_err.contains("symlink") || sym_err.contains("TOCTOU"),
                "{sym_err}"
            );
            drop(_ws_guard);
            let _ = fs::remove_file(ws_canon.join("out.txt"));

            // Case 3: `rm victim.txt` approved, then `victim.txt` replaced with a symlink before spawn!
            let rm_args = json!({ "command": "rm victim.txt" });
            let mut staged_rm = hub
                .originate_agent_tool_approval(AgentToolApprovalRequest {
                    tool_name: "shell_exec",
                    risk_label: "[runs command]",
                    summary: "rm victim.txt",
                    diff_preview: "rm victim.txt",
                    args: &rm_args,
                    workspace_root: &ws_canon,
                    ttl: Some(Duration::from_secs(60)),
                })
                .expect("originate rm");
            let rm_card = staged_rm.card().clone();
            let (rm_st, rm_body) = approve_on_phone(app.clone(), rm_card).await;
            assert_eq!(rm_st, StatusCode::OK, "{rm_body}");
            let _ = staged_rm
                .wait_for_resolution(&cancel, Some(Duration::from_secs(1)))
                .await;
            staged_rm.arm_execution_lease_for_dispatch();

            fs::remove_file(ws_canon.join("victim.txt")).expect("rm victim");
            std::os::unix::fs::symlink(&outside_secret, ws_canon.join("victim.txt"))
                .expect("symlink victim");
            let rm_lease = hub
                .take_armed_execution_lease_for_call("shell_exec", &rm_args, &ws_canon)
                .expect("armed rm lease");
            let _ws_guard = rm_lease.acquire_workspace_lock().await;
            assert!(rm_lease
                .verify_before_execution("shell_exec", &rm_args, &ws_canon)
                .is_err());
            drop(_ws_guard);
            let _ = fs::remove_file(ws_canon.join("victim.txt"));
        }

        // Case 4: Unchanged `cp clean_src.txt clean_dst.txt` verifies cleanly under the lease!
        let cp_args = json!({ "command": "cp clean_src.txt clean_dst.txt" });
        let mut staged_cp = hub
            .originate_agent_tool_approval(AgentToolApprovalRequest {
                tool_name: "shell_exec",
                risk_label: "[runs command]",
                summary: "cp clean_src.txt clean_dst.txt",
                diff_preview: "cp clean_src.txt clean_dst.txt",
                args: &cp_args,
                workspace_root: &ws_canon,
                ttl: Some(Duration::from_secs(60)),
            })
            .expect("originate cp");
        let cp_card = staged_cp.card().clone();
        let (cp_st, cp_body) = approve_on_phone(app, cp_card).await;
        assert_eq!(cp_st, StatusCode::OK, "{cp_body}");
        let _ = staged_cp
            .wait_for_resolution(&cancel, Some(Duration::from_secs(1)))
            .await;
        staged_cp.arm_execution_lease_for_dispatch();
        let cp_lease = hub
            .take_armed_execution_lease_for_call("shell_exec", &cp_args, &ws_canon)
            .expect("armed cp lease");
        let _ws_guard = cp_lease.acquire_workspace_lock().await;
        cp_lease
            .verify_before_execution("shell_exec", &cp_args, &ws_canon)
            .expect("unchanged shell baseline must pass pre-dispatch verification");
    }

    #[tokio::test]
    async fn p1_7b_explicit_toctou_modes_and_idempotent_decide_reconciliation() {
        assert_eq!(
            ApprovalToctouMode::evaluate(false, false),
            (ApprovalToctouMode::None, false, false, false)
        );
        assert_eq!(
            ApprovalToctouMode::evaluate(false, true),
            (ApprovalToctouMode::Closure, true, false, true)
        );
        assert_eq!(
            ApprovalToctouMode::evaluate(true, false),
            (ApprovalToctouMode::WorkspaceFiles, true, true, false)
        );

        let dir = tempfile::tempdir().expect("tempdir");
        let ws_canon = fs::canonicalize(dir.path()).expect("canon ws");
        fs::write(ws_canon.join("editable.rs"), b"fn v1() {}\n").expect("write editable.rs");

        let hub = Arc::new(DeviceMeshHub::new(
            &ws_canon,
            "http://127.0.0.1:8787/v1",
            "lfm3-1.7b-gsq-1gb",
        ));
        let pairing_secret = *hub.pairing_secret_bytes();
        let root_sk = [0x71u8; 32];
        let root_pk = p256_public_key_uncompressed(&root_sk).expect("root pk");
        hub.register_trusted_attestation_root_p256("p1_7b_root", &root_pk)
            .expect("register root");

        let app = standalone_router(hub.clone());
        let peer: SocketAddr = "192.168.1.71:52100".parse().expect("peer");

        // Align away from TOTP boundary so phone-1 (step - 1) and phone-2 (step 0) can both pair cleanly.
        let base_now = {
            let cur = now_unix_ms();
            if cur % 30_000 < 2_000 {
                std::thread::sleep(Duration::from_millis(2_100));
                now_unix_ms()
            } else {
                cur
            }
        };

        let dev1_seed = [0x72u8; 32];
        let bio1_sk = [0x73u8; 32];
        let bio1_pk = p256_public_key_uncompressed(&bio1_sk).expect("bio1 pk");
        let bio1_pk_hex = hex::encode(bio1_pk);
        let mut pair1 = pair_test_device_with_p256_hardware_attestation(
            &pairing_secret,
            &dev1_seed,
            &root_sk,
            &bio1_sk,
            "phone-1",
            "ios",
            "secure_enclave",
            base_now.saturating_sub(30_000),
        );
        let step_prev_totp = totp_6digit(
            &pairing_secret,
            base_now.saturating_sub(30_000),
            DEFAULT_TOTP_STEP_SECS,
        );
        let dev1_pk_hex = pair1.device_public_key_hex.clone();
        let tx1 = build_pair_transcript("phone-1", &dev1_pk_hex, &step_prev_totp, base_now);
        let bind1 =
            build_biometric_key_bind_transcript("phone-1", &dev1_pk_hex, &bio1_pk_hex, base_now);
        pair1.totp_code = step_prev_totp;
        pair1.timestamp_ms = base_now;
        pair1.hmac_hex = hex::encode(hmac_sha256(&pairing_secret, tx1.as_bytes()));
        pair1.device_signature_hex = hex::encode(ed25519_sign(&dev1_seed, tx1.as_bytes()));
        pair1.biometric_key_bind_sig_hex =
            Some(hex::encode(ed25519_sign(&dev1_seed, bind1.as_bytes())));
        let (p1_st, p1_body) = send_json(
            app.clone(),
            "POST",
            "/api/mesh/pair",
            Some(peer),
            Some(serde_json::to_value(&pair1).unwrap()),
        )
        .await;
        assert_eq!(p1_st, StatusCode::OK, "{p1_body}");

        let dev2_seed = [0x74u8; 32];
        let bio2_sk = [0x75u8; 32];
        let bio2_pk = p256_public_key_uncompressed(&bio2_sk).expect("bio2 pk");
        let bio2_pk_hex = hex::encode(bio2_pk);
        let pair2 = pair_test_device_with_p256_hardware_attestation(
            &pairing_secret,
            &dev2_seed,
            &root_sk,
            &bio2_sk,
            "phone-2",
            "ios",
            "secure_enclave",
            now_unix_ms(),
        );
        let (p2_st, p2_body) = send_json(
            app.clone(),
            "POST",
            "/api/mesh/pair",
            Some(peer),
            Some(serde_json::to_value(&pair2).unwrap()),
        )
        .await;
        assert_eq!(p2_st, StatusCode::OK, "{p2_body}");

        // 1. `"none"` mode card (no revalidator) advertises `toctou_mode: "none"` and rejects `/decide`
        //    with `toctou_mode: "none"`, `toctou_verified: false`.
        let (none_card, _none_rx) = hub
            .stage_approval_with_waiter(ApprovalCardDraft {
                approval_id: "appr_mode_none".to_string(),
                tool_name: "custom_action".to_string(),
                risk_label: "[runs command]".to_string(),
                summary: "unverified".to_string(),
                diff_or_preview: "unverified".to_string(),
                canonical_payload: b"none-mode-payload".to_vec(),
                ttl_ms: 60_000,
            })
            .expect("stage none card");
        assert_eq!(none_card.toctou_mode, ApprovalToctouMode::None);
        let ts_none = now_unix_ms().max(none_card.created_at_ms);
        let sig_none = ed25519_sign(
            &dev1_seed,
            build_approval_decision_transcript(
                "appr_mode_none",
                &none_card.payload_sha256,
                "once",
                ts_none,
                "face_id",
            )
            .as_bytes(),
        );
        let bio_none = sign_p256_biometric_assertion_der_hex(
            &bio1_sk,
            "phone-1",
            "appr_mode_none",
            &none_card.biometric_challenge_nonce,
            &none_card.payload_sha256,
            "once",
            ts_none,
            "face_id",
        );
        let (none_st, none_body) = send_json(
            app.clone(),
            "POST",
            "/api/mesh/approvals/appr_mode_none/decide",
            Some(peer),
            Some(json!({
                "device_id": "phone-1",
                "payload_sha256": none_card.payload_sha256,
                "decision": "once",
                "timestamp_ms": ts_none,
                "biometric_modality": "face_id",
                "signature_hex": hex::encode(sig_none),
                "biometric_pubkey_hex": bio1_pk_hex,
                "biometric_challenge_nonce": none_card.biometric_challenge_nonce,
                "biometric_assertion_sig_hex": bio_none,
            })),
        )
        .await;
        assert_eq!(none_st, StatusCode::CONFLICT, "{none_body}");
        assert_eq!(none_body["toctou_mode"], "none");
        assert_eq!(none_body["toctou_verified"], false);
        assert_eq!(none_body["workspace_toctou_verified"], false);
        assert_eq!(none_body["closure_toctou_verified"], false);

        // 2. `"workspace_files"` mode card + idempotent `/decide` retry vs conflict / other-device rejection.
        let edit_args = json!({
            "path": "editable.rs",
            "old_str": "fn v1() {}",
            "new_str": "fn v2() {}"
        });
        let staged_ws = hub
            .originate_agent_tool_approval(AgentToolApprovalRequest {
                tool_name: "file_edit",
                risk_label: "[writes workspace]",
                summary: "editable.rs",
                diff_preview: "+fn v2() {}",
                args: &edit_args,
                workspace_root: &ws_canon,
                ttl: Some(Duration::from_secs(60)),
            })
            .expect("originate file_edit");
        let ws_card = staged_ws.card().clone();
        assert_eq!(ws_card.toctou_mode, ApprovalToctouMode::WorkspaceFiles);

        let ts_ws = now_unix_ms().max(ws_card.created_at_ms);
        let sig_ws = ed25519_sign(
            &dev1_seed,
            build_approval_decision_transcript(
                &ws_card.approval_id,
                &ws_card.payload_sha256,
                "once",
                ts_ws,
                "face_id",
            )
            .as_bytes(),
        );
        let bio_ws = sign_p256_biometric_assertion_der_hex(
            &bio1_sk,
            "phone-1",
            &ws_card.approval_id,
            &ws_card.biometric_challenge_nonce,
            &ws_card.payload_sha256,
            "once",
            ts_ws,
            "face_id",
        );
        let first_req_json = json!({
            "device_id": "phone-1",
            "payload_sha256": ws_card.payload_sha256,
            "decision": "once",
            "timestamp_ms": ts_ws,
            "biometric_modality": "face_id",
            "signature_hex": hex::encode(sig_ws),
            "biometric_pubkey_hex": bio1_pk_hex,
            "biometric_challenge_nonce": ws_card.biometric_challenge_nonce,
            "biometric_assertion_sig_hex": bio_ws,
        });
        let (ws_st1, ws_body1) = send_json(
            app.clone(),
            "POST",
            &format!("/api/mesh/approvals/{}/decide", ws_card.approval_id),
            Some(peer),
            Some(first_req_json.clone()),
        )
        .await;
        assert_eq!(ws_st1, StatusCode::OK, "{ws_body1}");
        assert_eq!(ws_body1["idempotent_replay"], false);
        assert_eq!(ws_body1["toctou_mode"], "workspace_files");
        assert_eq!(ws_body1["toctou_verified"], true);
        assert_eq!(ws_body1["workspace_toctou_verified"], true);
        assert_eq!(ws_body1["closure_toctou_verified"], false);
        let orig_commit_ts = ws_body1["server_commit_timestamp_ms"]
            .as_u64()
            .expect("orig_commit_ts");

        // Simulate the approved tool subsequently modifying `editable.rs`, then mobile retrying `/decide`
        // due to a dropped HTTP response!
        fs::write(ws_canon.join("editable.rs"), b"fn v2() {}\n").expect("apply edit");
        std::thread::sleep(Duration::from_millis(5));

        // 2a. Exact duplicate packet retry reconciles idempotently (`200 OK`, `idempotent_replay: true`)!
        let (ws_st2, ws_body2) = send_json(
            app.clone(),
            "POST",
            &format!("/api/mesh/approvals/{}/decide", ws_card.approval_id),
            Some(peer),
            Some(first_req_json),
        )
        .await;
        assert_eq!(ws_st2, StatusCode::OK, "{ws_body2}");
        assert_eq!(ws_body2["idempotent_replay"], true);
        assert_eq!(
            ws_body2["server_commit_timestamp_ms"].as_u64(),
            Some(orig_commit_ts)
        );
        assert_eq!(ws_body2["toctou_mode"], "workspace_files");
        assert_eq!(ws_body2["toctou_verified"], true);
        assert_eq!(ws_body2["workspace_toctou_verified"], true);
        assert_eq!(ws_body2["closure_toctou_verified"], false);

        // 2b. Re-signed retry with a newer timestamp from the same `phone-1` + same decision `"once"` also reconciles!
        let retry_ts = now_unix_ms().max(ts_ws + 10);
        let retry_ed = ed25519_sign(
            &dev1_seed,
            build_approval_decision_transcript(
                &ws_card.approval_id,
                &ws_card.payload_sha256,
                "once",
                retry_ts,
                "face_id",
            )
            .as_bytes(),
        );
        let retry_bio = sign_p256_biometric_assertion_der_hex(
            &bio1_sk,
            "phone-1",
            &ws_card.approval_id,
            &ws_card.biometric_challenge_nonce,
            &ws_card.payload_sha256,
            "once",
            retry_ts,
            "face_id",
        );
        let (ws_st3, ws_body3) = send_json(
            app.clone(),
            "POST",
            &format!("/api/mesh/approvals/{}/decide", ws_card.approval_id),
            Some(peer),
            Some(json!({
                "device_id": "phone-1",
                "payload_sha256": ws_card.payload_sha256,
                "decision": "once",
                "timestamp_ms": retry_ts,
                "biometric_modality": "face_id",
                "signature_hex": hex::encode(retry_ed),
                "biometric_pubkey_hex": bio1_pk_hex,
                "biometric_challenge_nonce": ws_card.biometric_challenge_nonce,
                "biometric_assertion_sig_hex": retry_bio,
            })),
        )
        .await;
        assert_eq!(ws_st3, StatusCode::OK, "{ws_body3}");
        assert_eq!(ws_body3["idempotent_replay"], true);
        assert_eq!(
            ws_body3["server_commit_timestamp_ms"].as_u64(),
            Some(orig_commit_ts)
        );

        // 2c. Conflicting decision (`"deny"` after `"once"`) from the same `phone-1` MUST fail `409 approval_decision_conflict`!
        let conf_ed = ed25519_sign(
            &dev1_seed,
            build_approval_decision_transcript(
                &ws_card.approval_id,
                &ws_card.payload_sha256,
                "deny",
                retry_ts,
                "face_id",
            )
            .as_bytes(),
        );
        let conf_bio = sign_p256_biometric_assertion_der_hex(
            &bio1_sk,
            "phone-1",
            &ws_card.approval_id,
            &ws_card.biometric_challenge_nonce,
            &ws_card.payload_sha256,
            "deny",
            retry_ts,
            "face_id",
        );
        let (conf_st, conf_body) = send_json(
            app.clone(),
            "POST",
            &format!("/api/mesh/approvals/{}/decide", ws_card.approval_id),
            Some(peer),
            Some(json!({
                "device_id": "phone-1",
                "payload_sha256": ws_card.payload_sha256,
                "decision": "deny",
                "timestamp_ms": retry_ts,
                "biometric_modality": "face_id",
                "signature_hex": hex::encode(conf_ed),
                "biometric_pubkey_hex": bio1_pk_hex,
                "biometric_challenge_nonce": ws_card.biometric_challenge_nonce,
                "biometric_assertion_sig_hex": conf_bio,
            })),
        )
        .await;
        assert_eq!(conf_st, StatusCode::CONFLICT, "{conf_body}");
        assert_eq!(conf_body["error"], "approval_decision_conflict");

        // 2d. Same decision (`"once"`) from DIFFERENT paired device `phone-2` MUST fail `409 approval_already_decided`!
        let other_ts = now_unix_ms().max(ws_card.created_at_ms);
        let other_ed = ed25519_sign(
            &dev2_seed,
            build_approval_decision_transcript(
                &ws_card.approval_id,
                &ws_card.payload_sha256,
                "once",
                other_ts,
                "face_id",
            )
            .as_bytes(),
        );
        let other_bio = sign_p256_biometric_assertion_der_hex(
            &bio2_sk,
            "phone-2",
            &ws_card.approval_id,
            &ws_card.biometric_challenge_nonce,
            &ws_card.payload_sha256,
            "once",
            other_ts,
            "face_id",
        );
        let (other_st, other_body) = send_json(
            app.clone(),
            "POST",
            &format!("/api/mesh/approvals/{}/decide", ws_card.approval_id),
            Some(peer),
            Some(json!({
                "device_id": "phone-2",
                "payload_sha256": ws_card.payload_sha256,
                "decision": "once",
                "timestamp_ms": other_ts,
                "biometric_modality": "face_id",
                "signature_hex": hex::encode(other_ed),
                "biometric_pubkey_hex": bio2_pk_hex,
                "biometric_challenge_nonce": ws_card.biometric_challenge_nonce,
                "biometric_assertion_sig_hex": other_bio,
            })),
        )
        .await;
        assert_eq!(other_st, StatusCode::CONFLICT, "{other_body}");
        assert_eq!(other_body["error"], "approval_already_decided");

        // 2e. After revoking `phone-1`, retrying `/decide` MUST fail closed (`401 unpaired_device`)!
        assert!(hub.revoke_device("phone-1"));
        let (rev_st, rev_body) = send_json(
            app,
            "POST",
            &format!("/api/mesh/approvals/{}/decide", ws_card.approval_id),
            Some(peer),
            Some(json!({
                "device_id": "phone-1",
                "payload_sha256": ws_card.payload_sha256,
                "decision": "once",
                "timestamp_ms": retry_ts,
                "biometric_modality": "face_id",
                "signature_hex": hex::encode(retry_ed),
                "biometric_pubkey_hex": bio1_pk_hex,
                "biometric_challenge_nonce": ws_card.biometric_challenge_nonce,
                "biometric_assertion_sig_hex": retry_bio,
            })),
        )
        .await;
        assert_eq!(rev_st, StatusCode::UNAUTHORIZED, "{rev_body}");
        assert_eq!(rev_body["error"], "unpaired_device");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn p1_7c_root_removal_and_chain_serial_revocation_immediately_invalidate_paired_devices_and_inflight_decide(
    ) {
        let peer: SocketAddr = "192.168.1.81:53000".parse().expect("peer");

        // Helper to build a P-256 Root CA -> P-256 Intermediate CA -> P-256 StrongBox Leaf X.509 chain.
        let build_android_chain =
            |device_id: &str, bio_sk: &[u8; 32], root_sk: &[u8; 32], leaf_serial: &[u8]| {
                let root_pk = p256_public_key_uncompressed(root_sk).expect("root pk");
                let root_spki = p256_spki_der_from_uncompressed(&root_pk);
                let root_cert = test_build_x509_cert_der(
                    &[0x10, 0x01],
                    "Selfware Hardware Root CA",
                    "Selfware Hardware Root CA",
                    "20240101000000Z",
                    "20360101000000Z",
                    &root_spki,
                    &[test_der_basic_constraints_ext(true)],
                    TestCertSigner::P256(root_sk),
                );
                let inter_sk = [0x82u8; 32];
                let inter_pk = p256_public_key_uncompressed(&inter_sk).expect("inter pk");
                let inter_cert = test_build_x509_cert_der(
                    &[0x20, 0x42],
                    "Selfware Hardware Root CA",
                    "Selfware StrongBox Intermediate CA",
                    "20240101000000Z",
                    "20350101000000Z",
                    &p256_spki_der_from_uncompressed(&inter_pk),
                    &[test_der_basic_constraints_ext(true)],
                    TestCertSigner::P256(root_sk),
                );
                let bio_pk = p256_public_key_uncompressed(bio_sk).expect("bio pk");
                let bio_hex = hex::encode(bio_pk);
                let nonce_hex = "aabbccddeeff00112233445566778899";
                let chal_tx = build_android_key_attestation_challenge_transcript(
                    device_id, "android", nonce_hex,
                );
                let chal_sha = sha256_bytes(chal_tx.as_bytes());
                let leaf_cert = test_build_x509_cert_der(
                    leaf_serial,
                    "Selfware StrongBox Intermediate CA",
                    "Device StrongBox Biometric Key",
                    "20250101000000Z",
                    "20330101000000Z",
                    &p256_spki_der_from_uncompressed(&bio_pk),
                    &[test_der_android_key_desc_ext(2, 2, &chal_sha)],
                    TestCertSigner::P256(&inter_sk),
                );
                let env = HardwareBiometricAttestationEnvelope {
                    algorithm: BIOMETRIC_ALG_P256_ECDSA_SHA256.to_string(),
                    biometric_pubkey_hex: bio_hex.clone(),
                    key_provenance: "strongbox".to_string(),
                    hardware_backed: true,
                    attestation_format: Some(ATTESTATION_FORMAT_ANDROID_KEY_X509_V1.to_string()),
                    x509_chain_der_hex: vec![
                        hex::encode(&leaf_cert),
                        hex::encode(&inter_cert),
                        hex::encode(&root_cert),
                    ],
                    challenge_nonce_hex: Some(nonce_hex.to_string()),
                    ..Default::default()
                };
                (root_cert, bio_pk, bio_hex, env)
            };

        // --- Part A: Intermediate serial revocation (via decimal string) immediately invalidates paired device,
        //             cancels pending approvals, rejects in-flight `/decide`, and `unrevoke_attestation_serial`
        //             NEVER silently resurrects the revoked pairing! ---
        let dir_a = tempfile::tempdir().expect("dir_a");
        let ws_a = fs::canonicalize(dir_a.path()).expect("canon ws_a");
        let hub_a = Arc::new(DeviceMeshHub::new(
            &ws_a,
            "http://127.0.0.1:8787/v1",
            "lfm3-1.7b-gsq-1gb",
        ));
        let secret_a = *hub_a.pairing_secret_bytes();
        let root_sk_a = [0x81u8; 32];
        let dev_seed_a = [0x83u8; 32];
        let bio_sk_a = [0x84u8; 32];
        // Leaf serial = 0x3099 = 12441 decimal; Intermediate serial = 0x2042 = 8258 decimal; Root serial = 0x1001.
        let (root_cert_a, bio_pk_a, bio_hex_a, env_a) =
            build_android_chain("seeker-p1-7c", &bio_sk_a, &root_sk_a, &[0x30, 0x99]);
        hub_a
            .register_trusted_attestation_root_cert_der("hw_root_a", &root_cert_a)
            .expect("register root cert");
        let app_a = standalone_router(hub_a.clone());

        let pair_req_a = test_build_signed_pair_request(
            &secret_a,
            &dev_seed_a,
            "seeker-p1-7c",
            "android",
            now_unix_ms(),
            &bio_hex_a,
            env_a,
        );
        let (pa_st, pa_body) = send_json(
            app_a.clone(),
            "POST",
            "/api/mesh/pair",
            Some(peer),
            Some(serde_json::to_value(&pair_req_a).unwrap()),
        )
        .await;
        assert_eq!(pa_st, StatusCode::OK, "{pa_body}");

        // Full chain serials (leaf `3099`, intermediate `2042`, root `1001`) and root SPKI pin must be persisted!
        let paired_records = hub_a.list_paired_devices();
        assert_eq!(paired_records.len(), 1);
        assert_eq!(
            paired_records[0].biometric_attestation_chain_serials_hex,
            vec!["3099".to_string(), "2042".to_string(), "1001".to_string()]
        );
        assert!(paired_records[0]
            .biometric_attestation_root_spki_sha256_hex
            .is_some());

        // Stage a pending background approval card AND an in-flight `/decide` card paused inside `closure_revalidator`.
        let (_bg_card, mut bg_rx) = hub_a
            .stage_approval_with_revalidator(
                ApprovalCardDraft {
                    approval_id: "appr_bg_pending".to_string(),
                    tool_name: "shell_exec".to_string(),
                    risk_label: "[runs command]".to_string(),
                    summary: "echo bg".to_string(),
                    diff_or_preview: "echo bg".to_string(),
                    canonical_payload: b"bg-payload".to_vec(),
                    ttl_ms: 60_000,
                },
                || Ok(sha256_hex(b"bg-payload")),
            )
            .expect("stage bg card");

        let (inflight_card, mut inflight_rx) = hub_a
            .stage_approval_with_waiter(ApprovalCardDraft {
                approval_id: "appr_inflight_serial".to_string(),
                tool_name: "shell_exec".to_string(),
                risk_label: "[runs command]".to_string(),
                summary: "echo inflight".to_string(),
                diff_or_preview: "echo inflight".to_string(),
                canonical_payload: b"inflight-serial-payload".to_vec(),
                ttl_ms: 60_000,
            })
            .expect("stage inflight");
        let inflight_sha = inflight_card.payload_sha256.clone();
        let (entered_tx, entered_rx) = std::sync::mpsc::sync_channel::<()>(1);
        let (release_tx, release_rx) = std::sync::mpsc::sync_channel::<()>(1);
        let release_rx = Arc::new(Mutex::new(release_rx));
        let sha_cl = inflight_sha.clone();
        hub_a.register_toctou_revalidator("appr_inflight_serial", move || {
            let _ = entered_tx.send(());
            let _ = release_rx.lock().unwrap().recv();
            sha_cl.clone()
        });

        let ts_in = now_unix_ms().max(inflight_card.created_at_ms);
        let ed_in = ed25519_sign(
            &dev_seed_a,
            build_approval_decision_transcript(
                "appr_inflight_serial",
                &inflight_sha,
                "once",
                ts_in,
                "fingerprint_strongbox",
            )
            .as_bytes(),
        );
        let bio_in = sign_p256_biometric_assertion_der_hex(
            &bio_sk_a,
            "seeker-p1-7c",
            "appr_inflight_serial",
            &inflight_card.biometric_challenge_nonce,
            &inflight_sha,
            "once",
            ts_in,
            "fingerprint_strongbox",
        );
        let app_for_task = app_a.clone();
        let bio_pk_a_hex = hex::encode(bio_pk_a);
        let decide_fut = tokio::spawn(async move {
            send_json(
                app_for_task,
                "POST",
                "/api/mesh/approvals/appr_inflight_serial/decide",
                Some(peer),
                Some(json!({
                    "device_id": "seeker-p1-7c",
                    "payload_sha256": inflight_sha,
                    "decision": "once",
                    "timestamp_ms": ts_in,
                    "biometric_modality": "fingerprint_strongbox",
                    "signature_hex": hex::encode(ed_in),
                    "biometric_pubkey_hex": bio_pk_a_hex,
                    "biometric_challenge_nonce": inflight_card.biometric_challenge_nonce,
                    "biometric_assertion_sig_hex": bio_in,
                })),
            )
            .await
        });

        tokio::task::spawn_blocking(move || {
            entered_rx
                .recv_timeout(Duration::from_secs(5))
                .expect("entered closure_revalidator");
        })
        .await
        .unwrap();

        // Revoke intermediate CA serial `0x2042` using decimal notation (`dec:8258`) while `/decide` is mid-flight!
        let norm_revoked = hub_a
            .revoke_attestation_serial("dec:8258")
            .expect("revoke intermediate serial in decimal");
        assert_eq!(norm_revoked, "2042");
        assert!(
            hub_a.list_paired_devices().is_empty(),
            "revoking intermediate serial must immediately invalidate paired device"
        );
        assert!(!hub_a.can_originate_remote_approvals());
        assert_eq!(
            hub_a.get_approval_card("appr_bg_pending").map(|c| c.status),
            Some(ApprovalCardStatus::Cancelled),
            "pending approvals must be immediately cancelled on serial revocation"
        );
        assert!(bg_rx.try_recv().is_err());

        let _ = release_tx.send(());
        let (in_st, in_body) = decide_fut.await.expect("join inflight decide");
        assert_eq!(in_st, StatusCode::CONFLICT, "{in_body}");
        assert_eq!(in_body["error"], "device_revoked_or_repaired");
        assert!(inflight_rx.try_recv().is_err());

        // Unrevoking `0x2042` MUST NOT silently resurrect the revoked pairing without a fresh `/api/mesh/pair`!
        assert!(hub_a
            .unrevoke_attestation_serial("0x2042")
            .expect("unrevoke"));
        assert!(hub_a.list_paired_devices().is_empty());
        assert!(!hub_a.can_originate_remote_approvals());

        // --- Part B: Root removal immediately invalidates paired device, cancels pending approvals,
        //             and persisted records missing required chain serials fail closed on reload! ---
        let dir_b = tempfile::tempdir().expect("dir_b");
        let ws_b = fs::canonicalize(dir_b.path()).expect("canon ws_b");
        let hub_b = Arc::new(DeviceMeshHub::new(
            &ws_b,
            "http://127.0.0.1:8787/v1",
            "lfm3-1.7b-gsq-1gb",
        ));
        let secret_b = *hub_b.pairing_secret_bytes();
        let (root_cert_b, _bio_pk_b, bio_hex_b, env_b) =
            build_android_chain("seeker-root-rm", &bio_sk_a, &root_sk_a, &[0x44, 0x55]);
        hub_b
            .register_trusted_attestation_root_cert_der("hw_root_b", &root_cert_b)
            .expect("register root_b");
        let app_b = standalone_router(hub_b.clone());

        let pair_req_b = test_build_signed_pair_request(
            &secret_b,
            &dev_seed_a,
            "seeker-root-rm",
            "android",
            now_unix_ms(),
            &bio_hex_b,
            env_b,
        );
        let (pb_st, pb_body) = send_json(
            app_b,
            "POST",
            "/api/mesh/pair",
            Some(peer),
            Some(serde_json::to_value(&pair_req_b).unwrap()),
        )
        .await;
        assert_eq!(pb_st, StatusCode::OK, "{pb_body}");
        assert!(hub_b.can_originate_remote_approvals());

        // Verify reload from disk fails closed if `biometric_attestation_chain_serials_hex` is stripped on an X.509 device!
        let state_file = ws_b
            .join(".selfware")
            .join("mesh_vault")
            .join(MESH_STATE_FILENAME);
        let mut raw_state: Value =
            serde_json::from_slice(&fs::read(&state_file).expect("read state")).expect("parse");
        let orig_state_bytes = fs::read(&state_file).expect("orig state bytes");
        raw_state["paired_devices"]["seeker-root-rm"]["biometric_attestation_chain_serials_hex"] =
            json!([]);
        fs::write(
            &state_file,
            serde_json::to_vec_pretty(&raw_state).expect("ser"),
        )
        .expect("overwrite stripped serials");
        let reloaded_missing_serials = DeviceMeshHub::new(&ws_b, "", "");
        assert!(
            reloaded_missing_serials.list_paired_devices().is_empty()
                && !reloaded_missing_serials.can_originate_remote_approvals(),
            "X.509 attested device missing persisted chain serials must fail closed on load"
        );
        // Restore valid persisted state and test immediate root removal!
        fs::write(&state_file, orig_state_bytes).expect("restore state");

        let (_pending_b, mut rx_b) = hub_b
            .stage_approval_with_revalidator(
                ApprovalCardDraft {
                    approval_id: "appr_root_rm_pending".to_string(),
                    tool_name: "shell_exec".to_string(),
                    risk_label: "[runs command]".to_string(),
                    summary: "echo rm".to_string(),
                    diff_or_preview: "echo rm".to_string(),
                    canonical_payload: b"rm-root-payload".to_vec(),
                    ttl_ms: 60_000,
                },
                || Ok(sha256_hex(b"rm-root-payload")),
            )
            .expect("stage pending_b");

        assert!(hub_b
            .remove_trusted_attestation_root("hw_root_b")
            .expect("remove root_b"));
        assert!(hub_b.list_paired_devices().is_empty());
        assert!(!hub_b.can_originate_remote_approvals());
        assert_eq!(
            hub_b
                .get_approval_card("appr_root_rm_pending")
                .map(|c| c.status),
            Some(ApprovalCardStatus::Cancelled)
        );
        assert!(rx_b.try_recv().is_err());

        // Re-enrolling `hw_root_b` MUST NOT resurrect the invalidated pairing!
        hub_b
            .register_trusted_attestation_root_cert_der("hw_root_b", &root_cert_b)
            .expect("re-register root_b");
        assert!(hub_b.list_paired_devices().is_empty());
        assert!(!hub_b.can_originate_remote_approvals());
    }
}
