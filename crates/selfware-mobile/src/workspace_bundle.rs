//! Sovereign Workspace Build -> Scrub -> Zip -> Sign -> Share Packager & Safe Inspector.
//!
//! Pure-Rust, zero-new-dependency packager and central-directory-only safe inspector for
//! sharing encrypted [`WorkspaceScm`] workspaces or explicit file sets over local share
//! sheets or untrusted channels with **`0 B` cloud egress**.
//!
//! # Security Invariants
//! - **Fail-closed exclusion gate**: unconditionally excludes `DENIED_PATHS` (`.env`, `.env.*`,
//!   `*.pem`, `*.key`, `id_rsa`, `id_ed25519`, `pq_root_v2.enc`, `swpq1*`, `swpqs1*`, `.git/`,
//!   `target/`, `build/`, `node_modules/`, ephemeral-only app paths), symlinks, and path
//!   traversal entries (`..`, absolute paths, NUL bytes, backslashes), honestly recording every
//!   excluded path in `receipt.excluded_paths`.
//! - **DLP & Secret Airlock Scan**: scans every included UTF-8 text file via
//!   [`crate::social_airlock::prepare_outbound_share`] plus line-accurate credential/key checks
//!   (`sk-`, `ghp_`, `AKIA`, `swpq1`, `swpqs1`, `-----BEGIN ... PRIVATE KEY-----`, etc.).
//!   In strict mode (`redact_secrets == false`), blocks export with a typed error naming the
//!   exact offending file and 1-based line number. In `redact_secrets == true` mode, scrubs
//!   secrets in-memory before zipping, re-verifies post-scrub cleanliness, and records exact
//!   `redactions_applied`.
//! - **Cryptographic Provenance Manifest (`SELFWARE_MANIFEST.sig.json`)**: binds workspace ID,
//!   head commit ID, sorted file inventory (`size_bytes`, `sha256`, `crc32`), `excluded_paths`,
//!   `cloud_egress_bytes: 0`, `dlp_clean`, and optional NIST FIPS 204 `ML-DSA-65` signature
//!   from [`PqIdentityMaterial`] (`did:swpq1:...`), verified via
//!   [`verify_workspace_zip_manifest`].
//! - **Optional Encrypted Envelope (`SWZIP1`)**: wraps `.zip` bytes in AES-256-GCM authenticated
//!   ciphertext (`SWZIP1` magic + 12-byte CSPRNG nonce + domain-bound AAD) via
//!   [`package_workspace_swzip`] / [`open_workspace_swzip`].
//! - **Safe Inspect-Before-Extract**: [`inspect_workspace_zip`] parses the ZIP Central Directory
//!   without extracting, enforcing zip-bomb ceilings (`max_entries <= 4096`,
//!   `max_total_uncompressed_bytes <= 128 MiB`, `max_compression_ratio <= 100.0`), rejecting
//!   traversal, absolute paths, symlinks, duplicate entries, and executable/installer
//!   extensions (`.exe`, `.apk`, `.ipa`, `.dmg`, `.sh`, `.bat`, etc.), and verifying
//!   `SELFWARE_MANIFEST.sig.json` whenever present.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{SystemTime, UNIX_EPOCH};

use aes_gcm::{
    aead::{Aead, KeyInit, Payload},
    Aes256Gcm, Nonce,
};
use rand::Rng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use zeroize::Zeroizing;

use crate::delegate_coder::DENIED_PATHS as DELEGATE_DENIED_PATHS;
use crate::medical_templates::is_ephemeral_only_app_id;
use crate::pq_identity::{
    verify_pq_signature, PqIdentityMaterial, ML_DSA_65_SIG_BYTES, ML_DSA_65_VK_BYTES,
};
use crate::social_airlock::{
    prepare_outbound_share, strip_image_metadata_bytes, OutboundShareFindingKind,
    OutboundShareRequest, SocialChannel,
};
use crate::workspace_scm::{
    normalize_virtual_path, validate_workspace_id, WorkspaceScm, WorkspaceScmError,
};

/// Filename of the embedded provenance & cryptographic manifest inside workspace ZIP bundles.
pub const MANIFEST_FILENAME: &str = "SELFWARE_MANIFEST.sig.json";

/// Schema version for [`WorkspaceBundleManifest`].
pub const MANIFEST_SCHEMA_VERSION: u32 = 1;

/// NIST FIPS 204 `ML-DSA-65` domain separation context for workspace bundle manifest signing.
pub const MANIFEST_SIGNING_CONTEXT: &str = "selfware-ws-bundle-v1";

/// Binary magic header for AES-256-GCM encrypted `.swzip` workspace archives.
pub const SWZIP_MAGIC: &[u8; 6] = b"SWZIP1";

/// Exact AES-256-GCM nonce length in bytes for `SWZIP1` envelopes.
pub const SWZIP_NONCE_LEN: usize = 12;

/// Maximum permitted AAD label length in bytes for `SWZIP1` envelopes.
pub const SWZIP_MAX_AAD_LEN: usize = 256;

/// Domain-separated AAD prefix bound into every `SWZIP1` AES-256-GCM envelope.
const SWZIP_AAD_PREFIX: &[u8] = b"selfware-mobile:v1:swzip:";

/// Default maximum ZIP entry count permitted during safe inspection.
pub const MAX_ZIP_ENTRIES: usize = 4_096;

/// Default maximum total uncompressed payload bytes permitted during safe inspection (`128 MiB`).
pub const MAX_ZIP_TOTAL_UNCOMPRESSED_BYTES: u64 = 128 * 1024 * 1024;

/// Maximum raw on-disk `.zip` byte size read by [`inspect_workspace_zip_file`] (`128 MiB`).
pub const MAX_ZIP_BYTES: usize = 128 * 1024 * 1024;

/// Default maximum per-entry or aggregate compression ratio permitted during safe inspection.
pub const MAX_ZIP_COMPRESSION_RATIO: f64 = 100.0;

/// Maximum permitted UTF-8 filename length in bytes inside a ZIP entry.
pub const MAX_ZIP_ENTRY_NAME_BYTES: usize = 512;

/// Honest trust state when `SELFWARE_MANIFEST.sig.json` carries a verified `ML-DSA-65` signature
/// pinned against a known expected verifying key and every archive entry matches its manifest SHA-256 and CRC-32.
pub const TRUST_STATE_PQ_VERIFIED_MANIFEST: &str = "pq_verified_manifest";

/// Honest trust state when `SELFWARE_MANIFEST.sig.json` carries a self-consistent `ML-DSA-65` signature,
/// but no pinned `expected_verifying_key` was supplied (`AGENTS.md` Rule 3: never claim pinned PQ trust when unpinned).
pub const TRUST_STATE_SELF_SIGNED_UNPINNED: &str = "self_signed_unpinned";

/// Honest trust state when `SELFWARE_MANIFEST.sig.json` hashes match all files, but no
/// `ML-DSA-65` signature was attached.
pub const TRUST_STATE_HASH_VERIFIED_UNSIGNED: &str = "hash_verified_unsigned";

/// Honest trust state for a structurally safe plain ZIP without `SELFWARE_MANIFEST.sig.json`.
pub const TRUST_STATE_UNVERIFIED_PLAIN_ZIP: &str = "unverified_plain_zip";

/// Canonical denied secret, key, VCS, and build artifact path patterns excluded from bundles.
pub const BUNDLE_DENIED_PATHS: &[&str] = &[
    ".env",
    ".env.*",
    "*.pem",
    "*.key",
    "id_rsa",
    "id_ed25519",
    "id_ecdsa",
    "id_dsa",
    "pq_root_v2.enc",
    "swpq1*",
    "swpqs1*",
    "vault.key",
    "device.key",
    ".git/",
    "target/",
    "build/",
    "node_modules/",
];

/// Executable, installer, and script extensions rejected fail-closed by [`inspect_workspace_zip`].
pub const BLOCKED_EXECUTABLE_EXTENSIONS: &[&str] = &[
    ".exe",
    ".apk",
    ".ipa",
    ".dmg",
    ".sh",
    ".bat",
    ".dll",
    ".so",
    ".dylib",
    ".pkg",
    ".ps1",
    ".cmd",
    ".msi",
    ".com",
    ".scr",
    ".vbs",
    ".appimage",
];

// ZIP specification binary signatures (little-endian).
const ZIP_SIG_LOCAL_FILE_HEADER: u32 = 0x0403_4b50;
const ZIP_SIG_CENTRAL_DIR_HEADER: u32 = 0x0201_4b50;
const ZIP_SIG_EOCD: u32 = 0x0605_4b50;
const ZIP_METHOD_STORE: u16 = 0;
const ZIP_FLAG_UTF8: u16 = 0x0800;
const ZIP_VERSION_20: u16 = 20;
const ZIP_VERSION_MADE_BY_UNIX_20: u16 = (3 << 8) | 20;
const ZIP_UNIX_REGULAR_FILE_ATTRS: u32 = 0o100_644 << 16;
const ZIP_UNIX_MODE_TYPE_MASK: u32 = 0o170_000;
const ZIP_UNIX_MODE_SYMLINK: u32 = 0o120_000;

/// Typed errors returned by workspace bundle packaging, verification, inspection, and `SWZIP1` encryption.
#[derive(Debug, Error)]
pub enum WorkspaceBundleError {
    /// Target `workspace_id` failed identifier validation.
    #[error("invalid workspace_id '{0}'")]
    InvalidWorkspaceId(String),
    /// Underlying [`WorkspaceScm`] read failure.
    #[error("workspace SCM error: {0}")]
    WorkspaceScm(#[from] WorkspaceScmError),
    /// Strict-mode DLP airlock detected secrets in one or more workspace files.
    #[error("DLP airlock blocked bundle export: {} secret finding(s) ({})", violations.len(), format_violation_summary(violations))]
    SecretLeakBlocked {
        /// Exact list of offending files, 1-based line numbers, and secret categories.
        violations: Vec<SecretScanViolation>,
    },
    /// Malformed, truncated, or structurally invalid ZIP archive.
    #[error("invalid ZIP archive: {0}")]
    InvalidZip(String),
    /// Archive exceeded zip-bomb protection ceilings (`max_entries`, uncompressed bytes, or ratio).
    #[error("zip-bomb protection rejected archive: {reason}")]
    ZipBomb {
        /// Specific ceiling violated.
        reason: String,
    },
    /// Archive contained a dangerous path traversal, absolute path, symlink, duplicate, or executable.
    #[error("unsafe ZIP entry '{path}': {reason}")]
    UnsafeZipEntry {
        /// Offending archive entry path.
        path: String,
        /// Specific security reason.
        reason: String,
    },
    /// `SELFWARE_MANIFEST.sig.json` failed schema, hash, inventory, or `ML-DSA-65` signature verification.
    #[error("workspace manifest verification failed: {reason}")]
    ManifestVerificationFailed {
        /// Human-readable verification failure reason.
        reason: String,
    },
    /// Caller supplied an all-zero or weak AES-256-GCM encryption key.
    #[error("weak or all-zero 256-bit encryption key rejected")]
    WeakEncryptionKey,
    /// `SWZIP1` encrypted envelope header, AAD, or AEAD tag validation failed.
    #[error("SWZIP1 encrypted envelope error: {0}")]
    SwzipEnvelopeError(String),
    /// Post-quantum signing or cryptographic primitive error.
    #[error("cryptographic error: {0}")]
    CryptoError(String),
    /// JSON serialization or deserialization failure.
    #[error("JSON codec error: {0}")]
    Json(#[from] serde_json::Error),
}

fn format_violation_summary(violations: &[SecretScanViolation]) -> String {
    violations
        .iter()
        .take(5)
        .map(|v| format!("{}:{} [{}]", v.path, v.line, v.kind))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Single DLP / secret airlock finding pinned to a specific file and 1-based line number.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretScanViolation {
    /// Normalized relative path of the offending file.
    pub path: String,
    /// 1-based line number where the secret pattern occurred (`0` for non-UTF-8 binary payload).
    pub line: usize,
    /// Machine-readable secret category (e.g. `"openai_or_api_sk"`, `"github_token"`, `"aws_access_key"`, `"pq_recovery_key"`, `"pem_private_key"`).
    pub kind: String,
    /// Safe human-readable diagnostic (never echoes raw secret values).
    pub detail: String,
}

/// Detailed exclusion entry recording why a candidate path was withheld from a workspace bundle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExcludedPathRecord {
    /// Original candidate path supplied to the packager.
    pub path: String,
    /// Honest machine-readable exclusion reason.
    pub reason: String,
}

/// Explicit input file entry for [`package_bundle_entries`], including optional symlink metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleInputEntry {
    /// Candidate relative file path inside the workspace.
    pub rel_path: String,
    /// Raw file bytes.
    pub bytes: Vec<u8>,
    /// `true` when the underlying filesystem node is a symbolic link (always excluded fail-closed).
    pub is_symlink: bool,
}

impl BundleInputEntry {
    /// Construct a regular (non-symlink) [`BundleInputEntry`].
    pub fn regular(rel_path: impl Into<String>, bytes: impl Into<Vec<u8>>) -> Self {
        Self {
            rel_path: rel_path.into(),
            bytes: bytes.into(),
            is_symlink: false,
        }
    }

    /// Construct a symlink [`BundleInputEntry`] (always excluded by the fail-closed gate).
    pub fn symlink(rel_path: impl Into<String>) -> Self {
        Self {
            rel_path: rel_path.into(),
            bytes: Vec::new(),
            is_symlink: true,
        }
    }
}

const fn default_true() -> bool {
    true
}

/// Configuration controlling DLP scrubbing, metadata stripping, and manifest emission during packaging.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundlePackageOptions {
    /// When `false` (default, strict mode / `allow_redaction = false`), any detected secret
    /// blocks export with [`WorkspaceBundleError::SecretLeakBlocked`]. When `true`, secrets in
    /// UTF-8 text files are scrubbed in-memory before zipping and counted in `redactions_applied`.
    #[serde(default)]
    pub redact_secrets: bool,
    /// When `true` (default), JPEG and PNG images in the bundle are stripped of EXIF/GPS/XMP/text
    /// chunks via [`strip_image_metadata_bytes`] before zipping.
    #[serde(default = "default_true")]
    pub scrub_image_metadata: bool,
    /// When `true` (default), embeds `SELFWARE_MANIFEST.sig.json` inside the ZIP archive.
    #[serde(default = "default_true")]
    pub include_manifest: bool,
    /// Optional explicit UTC Unix timestamp (seconds) for reproducible builds and tests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at_unix: Option<u64>,
}

impl Default for BundlePackageOptions {
    fn default() -> Self {
        Self::strict()
    }
}

impl BundlePackageOptions {
    /// Construct strict fail-closed options (`redact_secrets = false`, EXIF scrub enabled, manifest enabled).
    pub const fn strict() -> Self {
        Self {
            redact_secrets: false,
            scrub_image_metadata: true,
            include_manifest: true,
            created_at_unix: None,
        }
    }

    /// Construct in-memory secret-redacting options (`redact_secrets = true`, EXIF scrub enabled, manifest enabled).
    pub const fn with_redaction() -> Self {
        Self {
            redact_secrets: true,
            scrub_image_metadata: true,
            include_manifest: true,
            created_at_unix: None,
        }
    }

    /// Returns `true` iff in-memory secret redaction is permitted (`self.redact_secrets`).
    pub const fn allow_redaction(&self) -> bool {
        self.redact_secrets
    }
}

/// Configurable zip-bomb protection ceilings enforced by [`inspect_workspace_zip_with_limits`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ZipInspectionLimits {
    /// Maximum number of entries allowed in the ZIP central directory (default `4_096`).
    pub max_entries: usize,
    /// Maximum total uncompressed bytes across all entries (default `128 MiB`).
    pub max_total_uncompressed_bytes: u64,
    /// Maximum allowed uncompressed-to-compressed ratio per entry or overall (default `100.0`).
    pub max_compression_ratio: f64,
}

impl Default for ZipInspectionLimits {
    fn default() -> Self {
        Self {
            max_entries: MAX_ZIP_ENTRIES,
            max_total_uncompressed_bytes: MAX_ZIP_TOTAL_UNCOMPRESSED_BYTES,
            max_compression_ratio: MAX_ZIP_COMPRESSION_RATIO,
        }
    }
}

/// Single file inventory entry committed inside [`WorkspaceBundleManifest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestFileEntry {
    /// Normalized relative archive path.
    pub path: String,
    /// Exact byte length of the archived file content.
    pub size_bytes: u64,
    /// Lowercase hex `SHA-256` digest of the exact archived file bytes.
    pub sha256: String,
    /// Standard IEEE 802.3 CRC-32 of the archived file bytes.
    pub crc32: u32,
}

/// Optional NIST FIPS 204 `ML-DSA-65` cryptographic signature attached to [`WorkspaceBundleManifest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestPqSignature {
    /// Signature algorithm (`"ML-DSA-65"`).
    pub algorithm: String,
    /// FIPS 204 domain separation context (`"selfware-ws-bundle-v1"`).
    pub context: String,
    /// Public sovereign identity DID (`did:swpq1:<recovery_fingerprint_hex>`).
    pub signer_did: String,
    /// Non-secret 32-hex recovery fingerprint of the signing identity.
    pub signer_fingerprint_hex: String,
    /// Hex-encoded `1,952 B` `ML-DSA-65` verifying key for self-contained offline verification.
    pub verifying_key_hex: String,
    /// Lowercase hex `SHA-256` digest of the verifying key bytes.
    pub verifying_key_sha256: String,
    /// Lowercase hex `SHA-256` digest of the canonical unsigned manifest JSON bytes.
    pub payload_sha256: String,
    /// Hex-encoded `3,309 B` `ML-DSA-65` detached signature over the canonical unsigned manifest JSON bytes.
    pub signature_hex: String,
}

/// Cryptographic provenance manifest embedded as `SELFWARE_MANIFEST.sig.json` inside workspace ZIPs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceBundleManifest {
    /// Manifest schema version (`1`).
    pub schema_version: u32,
    /// Source workspace identifier.
    pub workspace_id: String,
    /// Source HEAD commit SHA-256 identifier, if the workspace has commits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_commit_id: Option<String>,
    /// Active branch name at packaging time, if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_branch: Option<String>,
    /// UTC Unix timestamp (seconds) when the bundle was packaged.
    pub created_at_unix: u64,
    /// Sorted inventory of every workspace file included in the ZIP (excluding the manifest itself).
    pub files: Vec<ManifestFileEntry>,
    /// Sorted list of every candidate path excluded by the fail-closed gate.
    #[serde(default)]
    pub excluded_paths: Vec<String>,
    /// Count of in-memory secret redactions applied before zipping.
    #[serde(default)]
    pub redactions_applied: usize,
    /// Cloud network bytes transmitted during packaging (ALWAYS `0`).
    pub cloud_egress_bytes: u64,
    /// `true` iff the final archived bytes passed post-scrub DLP secret verification cleanly.
    pub dlp_clean: bool,
    /// Optional NIST FIPS 204 `ML-DSA-65` signature over the canonical unsigned manifest JSON.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pq_signature: Option<ManifestPqSignature>,
}

/// Structured audit receipt emitted whenever a workspace ZIP bundle is packaged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundlePackageReceipt {
    /// Source workspace identifier.
    pub workspace_id: String,
    /// Source HEAD commit identifier, if present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_commit_id: Option<String>,
    /// Number of workspace files included in the ZIP (excluding `SELFWARE_MANIFEST.sig.json`).
    pub included_files_count: usize,
    /// Total plaintext payload bytes across included workspace files.
    pub total_payload_bytes: u64,
    /// Total byte length of the emitted `.zip` archive.
    pub zip_bytes_len: usize,
    /// Lowercase hex `SHA-256` digest of the emitted `.zip` archive.
    pub zip_sha256: String,
    /// Sorted list of all paths excluded by the fail-closed gate.
    pub excluded_paths: Vec<String>,
    /// Detailed per-path exclusion reasons.
    pub excluded_details: Vec<ExcludedPathRecord>,
    /// Total number of secret redactions applied in-memory prior to zipping.
    pub redactions_applied: usize,
    /// Detailed list of redacted locations (never contains raw secret values).
    pub redaction_details: Vec<SecretScanViolation>,
    /// Total JPEG/PNG EXIF/GPS/text metadata chunks stripped before zipping.
    pub image_metadata_chunks_stripped: usize,
    /// Confirms final packaged payload passed post-scrub DLP verification cleanly.
    pub dlp_clean: bool,
    /// `true` iff `SELFWARE_MANIFEST.sig.json` carries an `ML-DSA-65` signature.
    pub pq_signed: bool,
    /// Signer DID (`did:swpq1:...`) when `pq_signed == true`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signer_did: Option<String>,
    /// Cloud network bytes transmitted (ALWAYS `0`).
    pub cloud_egress_bytes: u64,
}

/// Output returned by [`package_workspace_zip`], [`package_entries_zip`], and [`package_bundle_entries`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackagedWorkspaceBundle {
    /// Complete standards-compliant ZIP archive bytes (STORE method, IEEE CRC-32).
    pub zip_bytes: Vec<u8>,
    /// Embedded cryptographic provenance manifest.
    pub manifest: WorkspaceBundleManifest,
    /// Detailed packaging and DLP audit receipt.
    pub receipt: BundlePackageReceipt,
}

/// Output returned by [`package_workspace_swzip`] and [`package_entries_swzip`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackagedEncryptedBundle {
    /// Authenticated `SWZIP1` encrypted archive bytes (`SWZIP1` + 12B nonce + AAD + AES-256-GCM ciphertext).
    pub swzip_bytes: Vec<u8>,
    /// Domain-binding AAD label committed in the `SWZIP1` header.
    pub aad_label: String,
    /// Lowercase hex `SHA-256` digest of `swzip_bytes`.
    pub swzip_sha256: String,
    /// Inner workspace provenance manifest sealed inside the encrypted ZIP.
    pub manifest: WorkspaceBundleManifest,
    /// Detailed packaging and DLP audit receipt for the inner ZIP.
    pub receipt: BundlePackageReceipt,
}

/// Metadata for a single ZIP central-directory entry inspected without extraction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ZipEntrySummary {
    /// Validated archive entry path.
    pub path: String,
    /// ZIP compression method (`0` = STORE, `8` = DEFLATE, etc.).
    pub compression_method: u16,
    /// Recorded IEEE 802.3 CRC-32 checksum.
    pub crc32: u32,
    /// Compressed byte size inside archive.
    pub compressed_size: u64,
    /// Declared uncompressed byte size.
    pub uncompressed_size: u64,
    /// Effective `uncompressed_size / compressed_size` ratio (`1.0` for empty/stored entries).
    pub compression_ratio: f64,
    /// Optional Unix permission/file-type mode bits extracted from ZIP external attributes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unix_mode: Option<u32>,
}

/// Verification report emitted by [`verify_workspace_zip_manifest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestVerificationReport {
    /// `true` iff every file hash, CRC-32, inventory completeness check, and present `ML-DSA-65` signature verified.
    pub valid: bool,
    /// Workspace identifier committed in the manifest.
    pub workspace_id: String,
    /// HEAD commit identifier committed in the manifest, if present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_commit_id: Option<String>,
    /// Number of workspace files whose exact archive bytes matched manifest `size_bytes`, `crc32`, and `sha256`.
    pub files_verified: usize,
    /// `true` iff every archive file matched the manifest and zero unlisted files were present.
    pub files_integrity_verified: bool,
    /// Manifest-recorded DLP cleanliness flag.
    pub dlp_clean: bool,
    /// `true` iff an `ML-DSA-65` signature object was present on the manifest.
    pub signature_present: bool,
    /// `true` iff an `ML-DSA-65` signature was present and cryptographically verified over its embedded key.
    pub signature_verified: bool,
    /// `true` ONLY when `expected_verifying_key` was supplied (`Some`) AND `ML-DSA-65` verification
    /// against that exact pinned key succeeded (`false` when unpinned or unsigned).
    pub pq_verified_manifest: bool,
    /// Verified signer DID (`did:swpq1:...`), if signed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signer_did: Option<String>,
    /// Verified signer recovery fingerprint hex, if signed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signer_fingerprint_hex: Option<String>,
    /// Honest verification trust state (`"pq_verified_manifest"`, `"self_signed_unpinned"`, or `"hash_verified_unsigned"`).
    pub trust_state: String,
    /// Cloud network bytes transmitted during offline verification (ALWAYS `0`).
    pub cloud_egress_bytes: u64,
}

/// Safe central-directory inspection report returned by [`inspect_workspace_zip`] and [`inspect_workspace_zip_pinned`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ZipInspectionReport {
    /// Total entries listed in the ZIP central directory.
    pub entry_count: usize,
    /// Sum of compressed sizes across all central-directory entries.
    pub total_compressed_bytes: u64,
    /// Sum of uncompressed sizes across all central-directory entries.
    pub total_uncompressed_bytes: u64,
    /// Highest compression ratio observed on any entry.
    pub max_entry_compression_ratio: f64,
    /// Parsed safe entry summaries.
    pub entries: Vec<ZipEntrySummary>,
    /// `true` iff `SELFWARE_MANIFEST.sig.json` is present in the ZIP.
    pub manifest_present: bool,
    /// `true` ONLY when `expected_verifying_key` was supplied (`Some`) AND `SELFWARE_MANIFEST.sig.json`
    /// verified against that pinned `ML-DSA-65` key (`false` for unpinned `inspect_workspace_zip`).
    pub pq_verified_manifest: bool,
    /// Parsed provenance manifest when present and verified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest: Option<WorkspaceBundleManifest>,
    /// Full manifest & `ML-DSA-65` verification report when `SELFWARE_MANIFEST.sig.json` is present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest_verification: Option<ManifestVerificationReport>,
    /// Honest trust badge (`"pq_verified_manifest"`, `"self_signed_unpinned"`, `"hash_verified_unsigned"`, or `"unverified_plain_zip"`).
    pub trust_state: String,
    /// `true` iff all zip-bomb, path, symlink, executable, and present manifest checks passed.
    pub safe_to_extract: bool,
    /// Cloud network bytes transmitted during offline inspection (ALWAYS `0`).
    pub cloud_egress_bytes: u64,
}

/// Backward-compatible type alias for [`ZipInspectionReport`] returned by [`inspect_workspace_zip_pinned`].
pub type WorkspaceZipInspection = ZipInspectionReport;

/// Decrypted and safely inspected workspace archive returned by [`open_workspace_swzip`].
#[derive(Debug)]
pub struct OpenedSwzipArchive {
    /// Verified AAD label committed in the `SWZIP1` header.
    pub aad_label: String,
    /// Decrypted `.zip` bytes wrapped in [`Zeroizing`] so plaintext is scrubbed from RAM on drop.
    pub zip_bytes: Zeroizing<Vec<u8>>,
    /// Safe central-directory + manifest inspection report executed immediately after decryption.
    pub inspection: ZipInspectionReport,
}

// ---------------------------------------------------------------------------
// Pure-Rust IEEE 802.3 CRC-32 (~25 lines)
// ---------------------------------------------------------------------------

const fn build_crc32_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut i = 0usize;
    while i < 256 {
        let mut crc = i as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = if (crc & 1) != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
}

const CRC32_IEEE_TABLE: [u32; 256] = build_crc32_table();

/// Compute standard IEEE 802.3 CRC-32 checksum over `data` (pure Rust, zero external crates).
pub fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        let idx = ((crc ^ (b as u32)) & 0xFF) as usize;
        crc = (crc >> 8) ^ CRC32_IEEE_TABLE[idx];
    }
    !crc
}

// ---------------------------------------------------------------------------
// Fail-Closed Path Exclusion & Executable Extension Policy
// ---------------------------------------------------------------------------

/// Evaluate whether a candidate path must be excluded from a workspace bundle.
///
/// Returns `Some(reason)` when the path is a symlink, violates confinement (`..`, absolute
/// path, NUL, backslash, control chars), targets a denied secret/key/VCS/build path, targets
/// an ephemeral-only app path, or collides with the reserved manifest filename.
pub fn classify_bundle_path_exclusion(rel_path: &str, is_symlink: bool) -> Option<String> {
    if is_symlink {
        return Some("symlink_excluded".to_string());
    }
    if rel_path.is_empty() {
        return Some("empty_path".to_string());
    }
    if rel_path.contains('\0') {
        return Some("nul_byte_in_path".to_string());
    }
    if rel_path.chars().any(char::is_control) {
        return Some("control_char_in_path".to_string());
    }
    if rel_path.starts_with('/') || rel_path.starts_with('\\') || has_windows_drive_prefix(rel_path)
    {
        return Some("absolute_path_forbidden".to_string());
    }
    if rel_path.contains('\\') {
        return Some("backslash_path_forbidden".to_string());
    }
    if rel_path.ends_with('/') {
        return Some("directory_trailing_slash".to_string());
    }
    if rel_path == MANIFEST_FILENAME {
        return Some("reserved_manifest_filename".to_string());
    }

    for seg in rel_path.split('/') {
        if seg.is_empty() {
            return Some("empty_path_segment".to_string());
        }
        if seg == "." || seg == ".." {
            return Some("path_traversal_forbidden".to_string());
        }
        if seg.contains(':') {
            return Some("forbidden_colon_in_segment".to_string());
        }
        if let Some(reason) = classify_denied_segment(seg) {
            return Some(reason);
        }
    }

    if normalize_virtual_path(rel_path).is_err() {
        return Some("invalid_virtual_path".to_string());
    }

    None
}

fn has_windows_drive_prefix(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

fn classify_denied_segment(seg: &str) -> Option<String> {
    let lower = seg.to_ascii_lowercase();

    // Cross-check delegate_coder::DENIED_PATHS baseline patterns.
    for denied in DELEGATE_DENIED_PATHS {
        if lower == *denied {
            return Some(format!("denied_path:{denied}"));
        }
    }

    if lower == ".env" || lower.starts_with(".env.") || lower.ends_with(".env") {
        return Some("denied_secret_env".to_string());
    }
    if lower.ends_with(".pem")
        || lower.ends_with(".key")
        || lower.ends_with(".p12")
        || lower.ends_with(".pfx")
        || lower.ends_with(".jks")
        || lower.ends_with(".keystore")
    {
        return Some("denied_key_or_cert_file".to_string());
    }
    if matches!(
        lower.as_str(),
        "id_rsa"
            | "id_ed25519"
            | "id_ecdsa"
            | "id_dsa"
            | "vault.key"
            | "device.key"
            | "vault_key"
            | "pq_root_v2.enc"
            | "pq_identity.enc"
    ) || lower.contains("pq_root")
    {
        return Some("denied_private_key_material".to_string());
    }
    if lower.starts_with("swpq1")
        || lower.starts_with("swpqs1")
        || lower.starts_with("swpqsk1")
        || lower.ends_with(".swpq")
    {
        return Some("denied_pq_recovery_key".to_string());
    }
    if matches!(lower.as_str(), ".git" | ".gitconfig" | ".git-credentials") {
        return Some("denied_git_metadata".to_string());
    }
    if matches!(lower.as_str(), "target" | "build" | "node_modules") {
        return Some(format!("denied_build_artifact:{lower}"));
    }
    if is_ephemeral_only_app_id(&lower) || lower.contains("burnable_confidant") {
        return Some("denied_ephemeral_path".to_string());
    }
    None
}

/// Returns `true` when `path` ends with a dangerous executable, installer, or shell script extension.
pub fn is_blocked_executable_extension(path: &str) -> bool {
    let lower = path.trim().to_ascii_lowercase();
    BLOCKED_EXECUTABLE_EXTENSIONS
        .iter()
        .any(|ext| lower.ends_with(ext))
}

// ---------------------------------------------------------------------------
// DLP & Secret Airlock Scanner / In-Memory Scrubber
// ---------------------------------------------------------------------------

/// Scan UTF-8 text content line-by-line for credentials, recovery keys, PEM private keys,
/// and [`crate::social_airlock`] secret findings (BIP-39 seeds, raw private keys, Bearer/API tokens).
pub fn scan_text_for_secrets(path: &str, text: &str) -> Vec<SecretScanViolation> {
    let (_, violations) = scan_or_scrub_text(path, text, false);
    violations
}

/// Scrub detected secrets from UTF-8 text in-memory before packaging, returning the
/// sanitized text and exact violation records (never echoing raw secret bytes).
pub fn scrub_secrets_in_text(path: &str, text: &str) -> (String, Vec<SecretScanViolation>) {
    scan_or_scrub_text(path, text, true)
}

fn scan_or_scrub_text(path: &str, text: &str, scrub: bool) -> (String, Vec<SecretScanViolation>) {
    let mut violations = Vec::new();
    let mut out_lines: Vec<String> = Vec::new();
    let had_trailing_nl = text.ends_with('\n');
    let mut in_pem_private_block = false;

    for (idx, raw_line) in text.lines().enumerate() {
        let line_no = idx + 1;
        let line_lower = raw_line.to_ascii_lowercase();

        // 1. Multi-line PEM private key block handling.
        if in_pem_private_block {
            if line_lower.contains("-----end") && line_lower.contains("private key-----") {
                in_pem_private_block = false;
            }
            if scrub {
                continue;
            }
            continue;
        }
        if line_lower.contains("-----begin") && line_lower.contains("private key-----") {
            violations.push(SecretScanViolation {
                path: path.to_string(),
                line: line_no,
                kind: "pem_private_key".to_string(),
                detail: "PEM private key block detected".to_string(),
            });
            if !line_lower.contains("-----end") {
                in_pem_private_block = true;
            }
            if scrub {
                out_lines.push("[REDACTED_PEM_PRIVATE_KEY]".to_string());
            }
            continue;
        }

        // 2. Token-level credential / API key / PQ recovery key scan & optional scrub.
        let (mut scrubbed_line, line_violations) =
            scan_and_scrub_line_tokens(path, line_no, raw_line, scrub);
        violations.extend(line_violations);

        // 3. Cross-check via crate::social_airlock::prepare_outbound_share for unconditional
        //    secret classes (BIP-39 seeds, raw 64-hex private keys, Solana keypairs, Bearer tokens).
        let airlock_check_input = if scrub {
            scrubbed_line.as_str()
        } else {
            raw_line
        };
        let airlock_receipt = prepare_outbound_share(&OutboundShareRequest {
            text: airlock_check_input.to_string(),
            target_channel: SocialChannel::ShareSheetOnly,
            redact_wallet_addresses: false,
            acknowledge_phi_items: Vec::new(),
            image_bytes_base64: None,
            include_x_deeplink: false,
        });
        let secret_findings: Vec<_> = airlock_receipt
            .findings
            .into_iter()
            .filter(|f| {
                matches!(
                    f.kind,
                    OutboundShareFindingKind::Bip39Mnemonic
                        | OutboundShareFindingKind::HexPrivateKey
                        | OutboundShareFindingKind::BearerOrApiToken
                        | OutboundShareFindingKind::RecoveryKey
                )
            })
            .collect();
        if !secret_findings.is_empty() {
            for finding in &secret_findings {
                violations.push(SecretScanViolation {
                    path: path.to_string(),
                    line: line_no,
                    kind: format!("social_airlock_{}", finding.code),
                    detail: finding.detail.clone(),
                });
            }
            if scrub {
                scrubbed_line = "[REDACTED_SECRET_LINE]".to_string();
            }
        }

        if scrub {
            out_lines.push(scrubbed_line);
        }
    }

    // 4. Whole-file SocialAirlock pass to catch multi-line BIP-39 seeds split across lines.
    let mut result_text = if scrub {
        let mut joined = out_lines.join("\n");
        if had_trailing_nl && !joined.is_empty() {
            joined.push('\n');
        }
        joined
    } else {
        text.to_string()
    };

    let whole_receipt = prepare_outbound_share(&OutboundShareRequest {
        text: result_text.clone(),
        target_channel: SocialChannel::ShareSheetOnly,
        redact_wallet_addresses: false,
        acknowledge_phi_items: Vec::new(),
        image_bytes_base64: None,
        include_x_deeplink: false,
    });
    for finding in whole_receipt.findings {
        if matches!(
            finding.kind,
            OutboundShareFindingKind::Bip39Mnemonic
                | OutboundShareFindingKind::HexPrivateKey
                | OutboundShareFindingKind::BearerOrApiToken
                | OutboundShareFindingKind::RecoveryKey
        ) {
            let already_reported = violations
                .iter()
                .any(|v| v.kind == format!("social_airlock_{}", finding.code));
            if !already_reported {
                violations.push(SecretScanViolation {
                    path: path.to_string(),
                    line: 1,
                    kind: format!("social_airlock_{}", finding.code),
                    detail: finding.detail,
                });
                if scrub && finding.kind == OutboundShareFindingKind::Bip39Mnemonic {
                    result_text = "[REDACTED_SEED_PHRASE_FILE]\n".to_string();
                }
            }
        }
    }

    (result_text, violations)
}

fn scan_and_scrub_line_tokens(
    path: &str,
    line_no: usize,
    line: &str,
    scrub: bool,
) -> (String, Vec<SecretScanViolation>) {
    let mut violations = Vec::new();
    let mut out = if scrub {
        String::with_capacity(line.len())
    } else {
        String::new()
    };

    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;

    while i < len {
        // Partition into token runs separated by common delimiters.
        if is_token_delimiter(bytes[i]) {
            if scrub {
                out.push(bytes[i] as char);
            }
            i += 1;
            continue;
        }
        let start = i;
        while i < len && !is_token_delimiter(bytes[i]) {
            i += 1;
        }
        let token = &line[start..i];
        if let Some((kind, detail)) = classify_secret_token(token) {
            violations.push(SecretScanViolation {
                path: path.to_string(),
                line: line_no,
                kind: kind.to_string(),
                detail: detail.to_string(),
            });
            if scrub {
                out.push_str("[REDACTED_SECRET]");
            }
        } else if scrub {
            out.push_str(token);
        }
    }

    (out, violations)
}

fn is_token_delimiter(b: u8) -> bool {
    b.is_ascii_whitespace()
        || matches!(
            b,
            b'"' | b'\''
                | b','
                | b';'
                | b'='
                | b'('
                | b')'
                | b'['
                | b']'
                | b'{'
                | b'}'
                | b'<'
                | b'>'
                | b'`'
        )
}

fn classify_secret_token(raw_token: &str) -> Option<(&'static str, &'static str)> {
    let tok = raw_token.trim_matches(|c: char| matches!(c, '.' | ':' | '!' | '?'));
    if tok.len() < 12 {
        return None;
    }
    let lower = tok.to_ascii_lowercase();

    // OpenAI / Anthropic / Stripe secret API keys (`sk-`, `sk_live_`, `sk_test_`).
    if (tok.starts_with("sk-") && tok.len() >= 16)
        || (tok.starts_with("sk_live_") && tok.len() >= 18)
        || (tok.starts_with("sk_test_") && tok.len() >= 18)
    {
        return Some(("api_key_sk", "API secret key (sk-*) detected"));
    }

    // GitHub personal access & app tokens (`ghp_`, `gho_`, `ghu_`, `ghs_`, `ghr_`, `github_pat_`).
    if ((tok.starts_with("ghp_")
        || tok.starts_with("gho_")
        || tok.starts_with("ghu_")
        || tok.starts_with("ghs_")
        || tok.starts_with("ghr_"))
        && tok.len() >= 16)
        || (tok.starts_with("github_pat_") && tok.len() >= 24)
    {
        return Some(("github_token", "GitHub access token detected"));
    }

    // AWS Access Key IDs (`AKIA` / `ASIA` + 16 uppercase alphanumeric chars).
    if (tok.starts_with("AKIA") || tok.starts_with("ASIA"))
        && tok.len() == 20
        && tok[4..]
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
    {
        return Some(("aws_access_key", "AWS access key ID (AKIA/ASIA) detected"));
    }

    // Selfware Post-Quantum offline recovery keys & Shamir shares (`swpq1`, `swpqs1`, `swpqsk1`).
    // Exclude public non-secret DID identifiers (`did:swpq1:<32-hex>`).
    if !lower.starts_with("did:swpq1:")
        && (lower.starts_with("swpq1")
            || lower.starts_with("swpqs1")
            || lower.starts_with("swpqsk1"))
        && tok.len() >= 16
    {
        return Some((
            "pq_recovery_key",
            "Selfware post-quantum recovery key or Shamir share (swpq1/swpqs1) detected",
        ));
    }

    // Slack & Google API tokens.
    if (tok.starts_with("xoxb-")
        || tok.starts_with("xoxp-")
        || tok.starts_with("xoxa-")
        || tok.starts_with("xoxr-"))
        && tok.len() >= 20
    {
        return Some(("slack_token", "Slack credential token detected"));
    }
    if tok.starts_with("AIza") && tok.len() >= 35 {
        return Some(("google_api_key", "Google API key (AIza*) detected"));
    }

    // Nostr & BIP-32 extended private keys.
    if lower.starts_with("nsec1") && tok.len() >= 32 {
        return Some(("nostr_private_key", "Nostr nsec1 private key detected"));
    }
    if (lower.starts_with("xprv") || lower.starts_with("zprv") || lower.starts_with("tprv"))
        && tok.len() >= 40
    {
        return Some(("bip32_private_key", "BIP-32 extended private key detected"));
    }

    None
}

fn scan_binary_for_raw_secret_markers(path: &str, bytes: &[u8]) -> Vec<SecretScanViolation> {
    let mut violations = Vec::new();
    let markers: &[(&[u8], &str, &str)] = &[
        (
            b"-----BEGIN PRIVATE KEY-----",
            "pem_private_key",
            "PEM private key header found in binary payload",
        ),
        (
            b"-----BEGIN RSA PRIVATE KEY-----",
            "pem_private_key",
            "RSA PEM private key header found in binary payload",
        ),
        (
            b"-----BEGIN OPENSSH PRIVATE KEY-----",
            "pem_private_key",
            "OpenSSH private key header found in binary payload",
        ),
        (
            b"swpq1",
            "pq_recovery_key",
            "swpq1 recovery key marker found in binary payload",
        ),
        (
            b"swpqs1",
            "pq_recovery_key",
            "swpqs1 Shamir share marker found in binary payload",
        ),
    ];
    for (needle, kind, detail) in markers {
        if bytes.windows(needle.len()).any(|w| w == *needle) {
            // Do not flag non-secret `did:swpq1:` public identifiers.
            if *needle == b"swpq1" && !contains_non_did_swpq1(bytes) {
                continue;
            }
            violations.push(SecretScanViolation {
                path: path.to_string(),
                line: 0,
                kind: (*kind).to_string(),
                detail: (*detail).to_string(),
            });
        }
    }
    violations
}

fn contains_non_did_swpq1(bytes: &[u8]) -> bool {
    let needle = b"swpq1";
    let did_prefix = b"did:";
    for pos in 0..bytes.len().saturating_sub(needle.len() - 1) {
        if &bytes[pos..pos + needle.len()] == needle {
            let preceded_by_did = pos >= did_prefix.len() && &bytes[pos - 4..pos] == did_prefix;
            if !preceded_by_did {
                return true;
            }
        }
    }
    false
}

// ---------------------------------------------------------------------------
// Workspace Packaging APIs (`package_workspace_zip` / `package_entries_zip`)
// ---------------------------------------------------------------------------

/// Package all eligible files from an encrypted [`WorkspaceScm`] workspace into a scrubbed,
/// deterministically ordered, optionally `ML-DSA-65` signed `.zip` bundle (`0 B` cloud egress).
pub fn package_workspace_zip(
    scm: &WorkspaceScm<'_>,
    workspace_id: &str,
    options: &BundlePackageOptions,
    pq_signer: Option<&PqIdentityMaterial>,
) -> Result<PackagedWorkspaceBundle, WorkspaceBundleError> {
    validate_workspace_id(workspace_id)
        .map_err(|_| WorkspaceBundleError::InvalidWorkspaceId(workspace_id.to_string()))?;

    let active_branch = scm.active_branch(workspace_id)?;
    let head_commit_id = scm
        .log(workspace_id)?
        .into_iter()
        .next()
        .map(|entry| entry.commit_id);
    let file_entries = scm.list_files(workspace_id)?;

    let mut inputs = Vec::with_capacity(file_entries.len());
    for entry in file_entries {
        let (_, bytes) = scm.read_file(workspace_id, &entry.path)?;
        inputs.push(BundleInputEntry {
            rel_path: entry.path,
            bytes: bytes.to_vec(),
            is_symlink: false,
        });
    }

    package_bundle_entries(
        workspace_id,
        head_commit_id.as_deref(),
        Some(active_branch.as_str()),
        &inputs,
        options,
        pq_signer,
    )
}

/// Package an explicit slice of `(rel_path, bytes)` entries into a scrubbed, optionally
/// `ML-DSA-65` signed `.zip` workspace bundle (`0 B` cloud egress).
pub fn package_entries_zip(
    workspace_id: &str,
    head_commit_id: Option<&str>,
    entries: &[(&str, &[u8])],
    options: &BundlePackageOptions,
    pq_signer: Option<&PqIdentityMaterial>,
) -> Result<PackagedWorkspaceBundle, WorkspaceBundleError> {
    let inputs: Vec<BundleInputEntry> = entries
        .iter()
        .map(|(path, bytes)| BundleInputEntry {
            rel_path: (*path).to_string(),
            bytes: (*bytes).to_vec(),
            is_symlink: false,
        })
        .collect();
    package_bundle_entries(
        workspace_id,
        head_commit_id,
        None,
        &inputs,
        options,
        pq_signer,
    )
}

/// Package explicit [`BundleInputEntry`] items (including symlink metadata) into a scrubbed,
/// deterministically ordered, optionally `ML-DSA-65` signed `.zip` archive (`0 B` cloud egress).
pub fn package_bundle_entries(
    workspace_id: &str,
    head_commit_id: Option<&str>,
    active_branch: Option<&str>,
    entries: &[BundleInputEntry],
    options: &BundlePackageOptions,
    pq_signer: Option<&PqIdentityMaterial>,
) -> Result<PackagedWorkspaceBundle, WorkspaceBundleError> {
    validate_workspace_id(workspace_id)
        .map_err(|_| WorkspaceBundleError::InvalidWorkspaceId(workspace_id.to_string()))?;

    let mut excluded_details: Vec<ExcludedPathRecord> = Vec::new();
    let mut staged: BTreeMap<String, Vec<u8>> = BTreeMap::new();

    // 1. Fail-closed path & symlink exclusion gate.
    for item in entries {
        if let Some(reason) = classify_bundle_path_exclusion(&item.rel_path, item.is_symlink) {
            excluded_details.push(ExcludedPathRecord {
                path: item.rel_path.clone(),
                reason,
            });
            continue;
        }
        let norm_path = match normalize_virtual_path(&item.rel_path) {
            Ok(p) => p,
            Err(_) => {
                excluded_details.push(ExcludedPathRecord {
                    path: item.rel_path.clone(),
                    reason: "invalid_virtual_path".to_string(),
                });
                continue;
            }
        };
        if is_blocked_executable_extension(&norm_path) {
            excluded_details.push(ExcludedPathRecord {
                path: item.rel_path.clone(),
                reason: "blocked_executable_extension".to_string(),
            });
            continue;
        }
        staged.insert(norm_path, item.bytes.clone());
    }

    excluded_details.sort_by(|a, b| a.path.cmp(&b.path).then_with(|| a.reason.cmp(&b.reason)));
    let excluded_paths: Vec<String> = excluded_details.iter().map(|e| e.path.clone()).collect();

    // 2. DLP & Secret Airlock scan + optional in-memory redaction + image EXIF scrubbing.
    let mut blocking_violations: Vec<SecretScanViolation> = Vec::new();
    let mut redaction_details: Vec<SecretScanViolation> = Vec::new();
    let mut image_metadata_chunks_stripped = 0usize;
    let mut clean_files: BTreeMap<String, Vec<u8>> = BTreeMap::new();

    for (path, raw_bytes) in staged {
        if let Ok(text) = std::str::from_utf8(&raw_bytes) {
            if options.redact_secrets {
                let (scrubbed, applied) = scrub_secrets_in_text(&path, text);
                // Re-verify post-scrub cleanliness so `dlp_clean` is NEVER falsely true.
                let residual = scan_text_for_secrets(&path, &scrubbed);
                if !residual.is_empty() {
                    blocking_violations.extend(residual);
                } else {
                    redaction_details.extend(applied);
                    clean_files.insert(path, scrubbed.into_bytes());
                }
            } else {
                let found = scan_text_for_secrets(&path, text);
                if !found.is_empty() {
                    blocking_violations.extend(found);
                } else {
                    clean_files.insert(path, raw_bytes);
                }
            }
        } else {
            // Binary payload: scan for raw secret markers + optionally strip JPEG/PNG EXIF metadata.
            let bin_violations = scan_binary_for_raw_secret_markers(&path, &raw_bytes);
            if !bin_violations.is_empty() {
                blocking_violations.extend(bin_violations);
                continue;
            }
            let final_bytes = if options.scrub_image_metadata && is_jpeg_or_png_path(&path) {
                match strip_image_metadata_bytes(&raw_bytes) {
                    Ok((scrubbed, stripped)) => {
                        image_metadata_chunks_stripped += stripped;
                        scrubbed
                    }
                    Err(_) => raw_bytes,
                }
            } else {
                raw_bytes
            };
            clean_files.insert(path, final_bytes);
        }
    }

    if !blocking_violations.is_empty() {
        return Err(WorkspaceBundleError::SecretLeakBlocked {
            violations: blocking_violations,
        });
    }

    // 3. Build cryptographic provenance manifest (`SELFWARE_MANIFEST.sig.json`).
    let created_at_unix = options.created_at_unix.unwrap_or_else(current_unix_secs);
    let mut manifest_files = Vec::with_capacity(clean_files.len());
    let mut total_payload_bytes = 0u64;

    for (path, bytes) in &clean_files {
        let size_bytes = bytes.len() as u64;
        total_payload_bytes = total_payload_bytes.saturating_add(size_bytes);
        manifest_files.push(ManifestFileEntry {
            path: path.clone(),
            size_bytes,
            sha256: hex::encode(Sha256::digest(bytes)),
            crc32: crc32_ieee(bytes),
        });
    }

    let redactions_applied = redaction_details.len();
    let mut manifest = WorkspaceBundleManifest {
        schema_version: MANIFEST_SCHEMA_VERSION,
        workspace_id: workspace_id.to_string(),
        head_commit_id: head_commit_id.map(ToString::to_string),
        active_branch: active_branch.map(ToString::to_string),
        created_at_unix,
        files: manifest_files,
        excluded_paths: excluded_paths.clone(),
        redactions_applied,
        cloud_egress_bytes: 0,
        dlp_clean: true,
        pq_signature: None,
    };

    if let Some(signer) = pq_signer {
        let canonical_unsigned = canonical_unsigned_manifest_bytes(&manifest)?;
        let payload_sha256 = hex::encode(Sha256::digest(&canonical_unsigned));
        let proof = signer
            .sign_challenge(&canonical_unsigned, MANIFEST_SIGNING_CONTEXT)
            .map_err(|e| WorkspaceBundleError::CryptoError(e.to_string()))?;
        manifest.pq_signature = Some(ManifestPqSignature {
            algorithm: proof.algorithm,
            context: proof.context,
            signer_did: signer.public().did_swpq1.clone(),
            signer_fingerprint_hex: signer.public().recovery_fingerprint_hex.clone(),
            verifying_key_hex: signer.public().dsa_public_key_hex.clone(),
            verifying_key_sha256: signer.public().dsa_public_key_sha256.clone(),
            payload_sha256,
            signature_hex: proof.signature_hex,
        });
    }

    // 4. Write deterministic pure-Rust stored-entry ZIP archive.
    let mut archive_entries: Vec<(String, Vec<u8>)> = clean_files.into_iter().collect();
    if options.include_manifest {
        let manifest_bytes = serde_json::to_vec_pretty(&manifest)?;
        archive_entries.push((MANIFEST_FILENAME.to_string(), manifest_bytes));
    }
    let zip_bytes = build_stored_zip(&archive_entries, created_at_unix)?;
    let zip_sha256 = hex::encode(Sha256::digest(&zip_bytes));

    let signer_did = manifest.pq_signature.as_ref().map(|s| s.signer_did.clone());
    let receipt = BundlePackageReceipt {
        workspace_id: workspace_id.to_string(),
        head_commit_id: manifest.head_commit_id.clone(),
        included_files_count: manifest.files.len(),
        total_payload_bytes,
        zip_bytes_len: zip_bytes.len(),
        zip_sha256,
        excluded_paths,
        excluded_details,
        redactions_applied,
        redaction_details,
        image_metadata_chunks_stripped,
        dlp_clean: manifest.dlp_clean,
        pq_signed: manifest.pq_signature.is_some(),
        signer_did,
        cloud_egress_bytes: 0,
    };

    Ok(PackagedWorkspaceBundle {
        zip_bytes,
        manifest,
        receipt,
    })
}

fn is_jpeg_or_png_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".jpg") || lower.ends_with(".jpeg") || lower.ends_with(".png")
}

fn canonical_unsigned_manifest_bytes(
    manifest: &WorkspaceBundleManifest,
) -> Result<Vec<u8>, WorkspaceBundleError> {
    let mut unsigned = manifest.clone();
    unsigned.pq_signature = None;
    Ok(serde_json::to_vec(&unsigned)?)
}

// ---------------------------------------------------------------------------
// Pure-Rust ZIP Stored-Entry Writer & Safe Central-Directory Reader
// ---------------------------------------------------------------------------

struct CentralDirWriteEntry {
    name: Vec<u8>,
    crc32: u32,
    size: u32,
    local_header_offset: u32,
}

fn build_stored_zip(
    entries: &[(String, Vec<u8>)],
    unix_secs: u64,
) -> Result<Vec<u8>, WorkspaceBundleError> {
    if entries.len() > MAX_ZIP_ENTRIES {
        return Err(WorkspaceBundleError::ZipBomb {
            reason: format!(
                "entry count {} exceeds limit {}",
                entries.len(),
                MAX_ZIP_ENTRIES
            ),
        });
    }
    let (dos_time, dos_date) = unix_secs_to_dos_datetime(unix_secs);
    let mut out = Vec::new();
    let mut cd_entries = Vec::with_capacity(entries.len());

    for (name, data) in entries {
        let name_bytes = name.as_bytes();
        let name_len = u16::try_from(name_bytes.len()).map_err(|_| {
            WorkspaceBundleError::InvalidZip(format!("entry name '{name}' exceeds 65535 bytes"))
        })?;
        let data_len = u32::try_from(data.len()).map_err(|_| {
            WorkspaceBundleError::InvalidZip(format!(
                "entry '{name}' size {} exceeds 32-bit ZIP limit",
                data.len()
            ))
        })?;
        let local_header_offset = u32::try_from(out.len()).map_err(|_| {
            WorkspaceBundleError::InvalidZip("ZIP archive exceeds 32-bit offset limit".to_string())
        })?;
        let crc = crc32_ieee(data);

        // Local File Header (30 bytes + name).
        out.extend_from_slice(&ZIP_SIG_LOCAL_FILE_HEADER.to_le_bytes());
        out.extend_from_slice(&ZIP_VERSION_20.to_le_bytes());
        out.extend_from_slice(&ZIP_FLAG_UTF8.to_le_bytes());
        out.extend_from_slice(&ZIP_METHOD_STORE.to_le_bytes());
        out.extend_from_slice(&dos_time.to_le_bytes());
        out.extend_from_slice(&dos_date.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&data_len.to_le_bytes());
        out.extend_from_slice(&data_len.to_le_bytes());
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);

        cd_entries.push(CentralDirWriteEntry {
            name: name_bytes.to_vec(),
            crc32: crc,
            size: data_len,
            local_header_offset,
        });
    }

    let cd_offset = u32::try_from(out.len()).map_err(|_| {
        WorkspaceBundleError::InvalidZip("central directory offset exceeds 32-bit limit".into())
    })?;

    for entry in &cd_entries {
        let name_len = entry.name.len() as u16;
        // Central Directory Header (46 bytes + name).
        out.extend_from_slice(&ZIP_SIG_CENTRAL_DIR_HEADER.to_le_bytes());
        out.extend_from_slice(&ZIP_VERSION_MADE_BY_UNIX_20.to_le_bytes());
        out.extend_from_slice(&ZIP_VERSION_20.to_le_bytes());
        out.extend_from_slice(&ZIP_FLAG_UTF8.to_le_bytes());
        out.extend_from_slice(&ZIP_METHOD_STORE.to_le_bytes());
        out.extend_from_slice(&dos_time.to_le_bytes());
        out.extend_from_slice(&dos_date.to_le_bytes());
        out.extend_from_slice(&entry.crc32.to_le_bytes());
        out.extend_from_slice(&entry.size.to_le_bytes());
        out.extend_from_slice(&entry.size.to_le_bytes());
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(&0u16.to_le_bytes()); // comment len
        out.extend_from_slice(&0u16.to_le_bytes()); // disk number start
        out.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
        out.extend_from_slice(&ZIP_UNIX_REGULAR_FILE_ATTRS.to_le_bytes());
        out.extend_from_slice(&entry.local_header_offset.to_le_bytes());
        out.extend_from_slice(&entry.name);
    }

    let cd_size = u32::try_from(out.len() - (cd_offset as usize)).map_err(|_| {
        WorkspaceBundleError::InvalidZip("central directory size exceeds 32-bit limit".into())
    })?;
    let entry_count = u16::try_from(cd_entries.len()).map_err(|_| {
        WorkspaceBundleError::InvalidZip("entry count exceeds 16-bit EOCD limit".into())
    })?;

    // End of Central Directory Record (22 bytes).
    out.extend_from_slice(&ZIP_SIG_EOCD.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // disk num
    out.extend_from_slice(&0u16.to_le_bytes()); // cd start disk
    out.extend_from_slice(&entry_count.to_le_bytes());
    out.extend_from_slice(&entry_count.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // comment len

    Ok(out)
}

#[derive(Debug, Clone)]
struct ParsedCdEntry {
    summary: ZipEntrySummary,
    local_header_offset: usize,
}

fn parse_central_directory(
    zip_bytes: &[u8],
    limits: &ZipInspectionLimits,
) -> Result<(Vec<ParsedCdEntry>, u64, u64, f64), WorkspaceBundleError> {
    if zip_bytes.len() < 22 {
        return Err(WorkspaceBundleError::InvalidZip(
            "archive shorter than 22-byte EOCD record".to_string(),
        ));
    }

    let min_eocd_pos = zip_bytes.len().saturating_sub(22 + 65_535);
    let mut eocd_pos: Option<usize> = None;
    for pos in (min_eocd_pos..=zip_bytes.len() - 22).rev() {
        if read_u32_le(zip_bytes, pos)? == ZIP_SIG_EOCD {
            let comment_len = read_u16_le(zip_bytes, pos + 20)? as usize;
            if pos + 22 + comment_len == zip_bytes.len() {
                eocd_pos = Some(pos);
                break;
            }
        }
    }
    let eocd_pos = eocd_pos.ok_or_else(|| {
        WorkspaceBundleError::InvalidZip("ZIP End-of-Central-Directory record not found".into())
    })?;

    let disk_num = read_u16_le(zip_bytes, eocd_pos + 4)?;
    let cd_start_disk = read_u16_le(zip_bytes, eocd_pos + 6)?;
    let entries_on_disk = read_u16_le(zip_bytes, eocd_pos + 8)? as usize;
    let total_entries = read_u16_le(zip_bytes, eocd_pos + 10)? as usize;
    let cd_size = read_u32_le(zip_bytes, eocd_pos + 12)? as usize;
    let cd_offset = read_u32_le(zip_bytes, eocd_pos + 16)? as usize;

    if disk_num != 0 || cd_start_disk != 0 || entries_on_disk != total_entries {
        return Err(WorkspaceBundleError::InvalidZip(
            "multi-disk ZIP archives are unsupported".to_string(),
        ));
    }
    if total_entries == 0xFFFF || cd_size == 0xFFFF_FFFF || cd_offset == 0xFFFF_FFFF {
        return Err(WorkspaceBundleError::ZipBomb {
            reason: "ZIP64 overflow sentinel rejected (exceeds safe mobile limits)".to_string(),
        });
    }
    if total_entries > limits.max_entries {
        return Err(WorkspaceBundleError::ZipBomb {
            reason: format!(
                "ZIP entry count {total_entries} exceeds max_entries limit {}",
                limits.max_entries
            ),
        });
    }
    let cd_end = cd_offset.checked_add(cd_size).ok_or_else(|| {
        WorkspaceBundleError::InvalidZip("central directory offset overflow".into())
    })?;
    if cd_end > eocd_pos {
        return Err(WorkspaceBundleError::InvalidZip(
            "central directory extends past EOCD record".to_string(),
        ));
    }

    let mut cursor = cd_offset;
    let mut parsed = Vec::with_capacity(total_entries);
    let mut seen_names = BTreeSet::new();
    let mut total_compressed = 0u64;
    let mut total_uncompressed = 0u64;
    let mut max_ratio = 1.0f64;

    for idx in 0..total_entries {
        if cursor + 46 > cd_end {
            return Err(WorkspaceBundleError::InvalidZip(format!(
                "truncated central directory header at entry #{idx}"
            )));
        }
        if read_u32_le(zip_bytes, cursor)? != ZIP_SIG_CENTRAL_DIR_HEADER {
            return Err(WorkspaceBundleError::InvalidZip(format!(
                "invalid central directory signature at entry #{idx}"
            )));
        }
        let version_made_by = read_u16_le(zip_bytes, cursor + 4)?;
        let method = read_u16_le(zip_bytes, cursor + 10)?;
        let crc32 = read_u32_le(zip_bytes, cursor + 16)?;
        let comp_u32 = read_u32_le(zip_bytes, cursor + 20)?;
        let uncomp_u32 = read_u32_le(zip_bytes, cursor + 24)?;
        let name_len = read_u16_le(zip_bytes, cursor + 28)? as usize;
        let extra_len = read_u16_le(zip_bytes, cursor + 30)? as usize;
        let comment_len = read_u16_le(zip_bytes, cursor + 32)? as usize;
        let ext_attrs = read_u32_le(zip_bytes, cursor + 38)?;
        let lfh_offset = read_u32_le(zip_bytes, cursor + 42)? as usize;

        if comp_u32 == 0xFFFF_FFFF || uncomp_u32 == 0xFFFF_FFFF || lfh_offset == 0xFFFF_FFFF {
            return Err(WorkspaceBundleError::ZipBomb {
                reason: "ZIP64 entry sentinel rejected".to_string(),
            });
        }

        let name_start = cursor + 46;
        let name_end = name_start
            .checked_add(name_len)
            .ok_or_else(|| WorkspaceBundleError::InvalidZip("entry name length overflow".into()))?;
        let next_cursor = name_end
            .checked_add(extra_len)
            .and_then(|v| v.checked_add(comment_len))
            .ok_or_else(|| {
                WorkspaceBundleError::InvalidZip("central dir length overflow".into())
            })?;
        if next_cursor > cd_end {
            return Err(WorkspaceBundleError::InvalidZip(format!(
                "central directory entry #{idx} extends past directory end"
            )));
        }
        if name_len == 0 || name_len > MAX_ZIP_ENTRY_NAME_BYTES {
            return Err(WorkspaceBundleError::UnsafeZipEntry {
                path: format!("<entry #{idx}>"),
                reason: format!(
                    "entry name length {name_len} outside 1..={MAX_ZIP_ENTRY_NAME_BYTES}"
                ),
            });
        }
        let name = std::str::from_utf8(&zip_bytes[name_start..name_end])
            .map_err(|_| WorkspaceBundleError::UnsafeZipEntry {
                path: format!("<non-utf8 entry #{idx}>"),
                reason: "entry filename is not valid UTF-8".to_string(),
            })?
            .to_string();

        // Check symlink mode when created on Unix (version_made_by high byte == 3).
        let unix_mode = if (version_made_by >> 8) == 3 {
            Some(ext_attrs >> 16)
        } else {
            None
        };
        if let Some(mode) = unix_mode {
            if (mode & ZIP_UNIX_MODE_TYPE_MASK) == ZIP_UNIX_MODE_SYMLINK {
                return Err(WorkspaceBundleError::UnsafeZipEntry {
                    path: name,
                    reason: "symbolic link entry is forbidden".to_string(),
                });
            }
        }

        // Validate entry path safety (reject `..`, absolute paths, NUL, backslashes, executables, denied secrets).
        validate_inspected_zip_entry_path(&name)?;

        if !seen_names.insert(name.clone()) {
            return Err(WorkspaceBundleError::UnsafeZipEntry {
                path: name,
                reason: "duplicate ZIP entry path (shadowing attack rejected)".to_string(),
            });
        }
        if lfh_offset >= cd_offset {
            return Err(WorkspaceBundleError::InvalidZip(format!(
                "local header offset {lfh_offset} for '{name}' points past central directory"
            )));
        }

        let compressed_size = u64::from(comp_u32);
        let uncompressed_size = u64::from(uncomp_u32);
        total_compressed = total_compressed
            .checked_add(compressed_size)
            .ok_or_else(|| WorkspaceBundleError::ZipBomb {
                reason: "compressed size total overflow".to_string(),
            })?;
        total_uncompressed = total_uncompressed
            .checked_add(uncompressed_size)
            .ok_or_else(|| WorkspaceBundleError::ZipBomb {
                reason: "uncompressed size total overflow".to_string(),
            })?;
        if total_uncompressed > limits.max_total_uncompressed_bytes {
            return Err(WorkspaceBundleError::ZipBomb {
                reason: format!(
                    "total uncompressed size {total_uncompressed} B exceeds {} B limit",
                    limits.max_total_uncompressed_bytes
                ),
            });
        }

        let ratio = if uncompressed_size == 0 {
            1.0
        } else if compressed_size == 0 {
            return Err(WorkspaceBundleError::ZipBomb {
                reason: format!(
                    "entry '{name}' declares {uncompressed_size} B uncompressed with 0 B compressed"
                ),
            });
        } else {
            (uncompressed_size as f64) / (compressed_size as f64)
        };
        if ratio > limits.max_compression_ratio {
            return Err(WorkspaceBundleError::ZipBomb {
                reason: format!(
                    "entry '{name}' compression ratio {ratio:.1}x exceeds {:.1}x limit",
                    limits.max_compression_ratio
                ),
            });
        }
        if ratio > max_ratio {
            max_ratio = ratio;
        }

        parsed.push(ParsedCdEntry {
            summary: ZipEntrySummary {
                path: name,
                compression_method: method,
                crc32,
                compressed_size,
                uncompressed_size,
                compression_ratio: ratio,
                unix_mode,
            },
            local_header_offset: lfh_offset,
        });

        cursor = next_cursor;
    }

    if total_compressed > 0 {
        let aggregate_ratio = (total_uncompressed as f64) / (total_compressed as f64);
        if aggregate_ratio > limits.max_compression_ratio {
            return Err(WorkspaceBundleError::ZipBomb {
                reason: format!(
                    "aggregate compression ratio {aggregate_ratio:.1}x exceeds {:.1}x limit",
                    limits.max_compression_ratio
                ),
            });
        }
    }

    Ok((parsed, total_compressed, total_uncompressed, max_ratio))
}

fn validate_inspected_zip_entry_path(path: &str) -> Result<(), WorkspaceBundleError> {
    if path.is_empty() {
        return Err(WorkspaceBundleError::UnsafeZipEntry {
            path: path.to_string(),
            reason: "empty entry path".to_string(),
        });
    }
    if path.contains('\0') || path.chars().any(char::is_control) {
        return Err(WorkspaceBundleError::UnsafeZipEntry {
            path: path.to_string(),
            reason: "entry path contains NUL or control characters".to_string(),
        });
    }
    if path.starts_with('/') || path.starts_with('\\') || has_windows_drive_prefix(path) {
        return Err(WorkspaceBundleError::UnsafeZipEntry {
            path: path.to_string(),
            reason: "absolute path is forbidden in ZIP archives".to_string(),
        });
    }
    if path.contains('\\') {
        return Err(WorkspaceBundleError::UnsafeZipEntry {
            path: path.to_string(),
            reason: "backslash separator is forbidden in ZIP archives".to_string(),
        });
    }

    let check_path = path.strip_suffix('/').unwrap_or(path);
    for seg in check_path.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return Err(WorkspaceBundleError::UnsafeZipEntry {
                path: path.to_string(),
                reason: "path traversal segment ('..' / '.' / empty) is forbidden".to_string(),
            });
        }
        if seg.contains(':') {
            return Err(WorkspaceBundleError::UnsafeZipEntry {
                path: path.to_string(),
                reason: "colon character is forbidden in ZIP entry path".to_string(),
            });
        }
        if let Some(reason) = classify_denied_segment(seg) {
            return Err(WorkspaceBundleError::UnsafeZipEntry {
                path: path.to_string(),
                reason: format!("denied sensitive path in archive ({reason})"),
            });
        }
    }

    if is_blocked_executable_extension(check_path) {
        return Err(WorkspaceBundleError::UnsafeZipEntry {
            path: path.to_string(),
            reason: "executable, installer, or script file extension is blocked".to_string(),
        });
    }
    Ok(())
}

fn read_stored_entry_payload<'a>(
    zip_bytes: &'a [u8],
    cd_entry: &ParsedCdEntry,
) -> Result<&'a [u8], WorkspaceBundleError> {
    if cd_entry.summary.compression_method != ZIP_METHOD_STORE {
        return Err(WorkspaceBundleError::InvalidZip(format!(
            "entry '{}' uses compression method {} (only stored method 0 supported for in-memory read)",
            cd_entry.summary.path, cd_entry.summary.compression_method
        )));
    }
    let off = cd_entry.local_header_offset;
    if off + 30 > zip_bytes.len() {
        return Err(WorkspaceBundleError::InvalidZip(format!(
            "truncated local file header for '{}'",
            cd_entry.summary.path
        )));
    }
    if read_u32_le(zip_bytes, off)? != ZIP_SIG_LOCAL_FILE_HEADER {
        return Err(WorkspaceBundleError::InvalidZip(format!(
            "invalid local file header signature for '{}'",
            cd_entry.summary.path
        )));
    }
    let lfh_method = read_u16_le(zip_bytes, off + 8)?;
    let lfh_crc = read_u32_le(zip_bytes, off + 14)?;
    let lfh_comp = u64::from(read_u32_le(zip_bytes, off + 18)?);
    let lfh_uncomp = u64::from(read_u32_le(zip_bytes, off + 22)?);
    let lfh_name_len = read_u16_le(zip_bytes, off + 26)? as usize;
    let lfh_extra_len = read_u16_le(zip_bytes, off + 28)? as usize;

    if lfh_method != ZIP_METHOD_STORE {
        return Err(WorkspaceBundleError::InvalidZip(format!(
            "local header compression method mismatch for '{}'",
            cd_entry.summary.path
        )));
    }
    if lfh_comp != cd_entry.summary.compressed_size
        || lfh_uncomp != cd_entry.summary.uncompressed_size
        || lfh_comp != lfh_uncomp
    {
        return Err(WorkspaceBundleError::InvalidZip(format!(
            "local header size mismatch for '{}'",
            cd_entry.summary.path
        )));
    }
    let name_start = off + 30;
    let name_end = name_start
        .checked_add(lfh_name_len)
        .ok_or_else(|| WorkspaceBundleError::InvalidZip("LFH name length overflow".into()))?;
    let data_start = name_end
        .checked_add(lfh_extra_len)
        .ok_or_else(|| WorkspaceBundleError::InvalidZip("LFH extra length overflow".into()))?;
    let data_end = data_start
        .checked_add(cd_entry.summary.uncompressed_size as usize)
        .ok_or_else(|| WorkspaceBundleError::InvalidZip("LFH payload length overflow".into()))?;
    if data_end > zip_bytes.len() {
        return Err(WorkspaceBundleError::InvalidZip(format!(
            "local file data for '{}' extends past archive end",
            cd_entry.summary.path
        )));
    }
    if &zip_bytes[name_start..name_end] != cd_entry.summary.path.as_bytes() {
        return Err(WorkspaceBundleError::InvalidZip(format!(
            "local header filename disagrees with central directory for '{}'",
            cd_entry.summary.path
        )));
    }

    let payload = &zip_bytes[data_start..data_end];
    let computed_crc = crc32_ieee(payload);
    if computed_crc != cd_entry.summary.crc32 || (lfh_crc != 0 && computed_crc != lfh_crc) {
        return Err(WorkspaceBundleError::InvalidZip(format!(
            "CRC-32 mismatch for '{}': expected {:#010x}, computed {:#010x}",
            cd_entry.summary.path, cd_entry.summary.crc32, computed_crc
        )));
    }

    Ok(payload)
}

/// Safely read a single stored entry from a validated ZIP archive in memory without extracting to disk.
pub fn read_stored_zip_entry(
    zip_bytes: &[u8],
    target_path: &str,
) -> Result<Vec<u8>, WorkspaceBundleError> {
    let (entries, _, _, _) = parse_central_directory(zip_bytes, &ZipInspectionLimits::default())?;
    let found = entries
        .iter()
        .find(|e| e.summary.path == target_path)
        .ok_or_else(|| {
            WorkspaceBundleError::InvalidZip(format!("entry '{target_path}' not found in ZIP"))
        })?;
    Ok(read_stored_entry_payload(zip_bytes, found)?.to_vec())
}

// ---------------------------------------------------------------------------
// Safe Inspect-Before-Extract & Manifest Verification
// ---------------------------------------------------------------------------

/// Safely inspect an on-disk `.zip` archive WITHOUT size-check-then-read TOCTOU (`P3`).
///
/// Opens `path` ONCE (with `O_NOFOLLOW | O_CLOEXEC` on Unix), checks `file.metadata()?.len()`
/// and regular-file status on that same open file descriptor, and reads bounded bytes from
/// that same `File` handle via `file.take((MAX_ZIP_BYTES as u64) + 1).read_to_end(&mut buf)`,
/// rejecting if the archive exceeds [`MAX_ZIP_BYTES`] or grows past [`MAX_ZIP_BYTES`] during read.
pub fn inspect_workspace_zip_file(
    path: &std::path::Path,
) -> Result<ZipInspectionReport, WorkspaceBundleError> {
    inspect_workspace_zip_file_with_cap_and_key(path, MAX_ZIP_BYTES, None)
}

/// Safely inspect an on-disk `.zip` archive with a custom byte ceiling and optional pinned
/// `ML-DSA-65` verifying key using a single open `File` descriptor (`P3` TOCTOU-free).
pub fn inspect_workspace_zip_file_with_cap_and_key(
    path: &std::path::Path,
    max_zip_bytes: usize,
    expected_verifying_key: Option<&[u8]>,
) -> Result<ZipInspectionReport, WorkspaceBundleError> {
    use std::io::Read as _;

    #[cfg(unix)]
    let file = {
        use std::os::unix::fs::OpenOptionsExt as _;
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(path)
            .map_err(|e| {
                WorkspaceBundleError::InvalidZip(format!(
                    "refusing to open symlinked or inaccessible zip '{}': {e}",
                    path.display()
                ))
            })?
    };
    #[cfg(not(unix))]
    let file = std::fs::File::open(path).map_err(|e| {
        WorkspaceBundleError::InvalidZip(format!("failed to open zip '{}': {e}", path.display()))
    })?;

    let meta = file.metadata().map_err(|e| {
        WorkspaceBundleError::InvalidZip(format!(
            "cannot stat opened zip fd '{}': {e}",
            path.display()
        ))
    })?;
    if !meta.file_type().is_file() {
        return Err(WorkspaceBundleError::InvalidZip(
            "refusing to inspect non-regular zip file descriptor".to_string(),
        ));
    }
    let max_u64 = max_zip_bytes as u64;
    if meta.len() > max_u64 {
        return Err(WorkspaceBundleError::ZipBomb {
            reason: format!(
                "zip file exceeds max safe inspection size ({} > {} bytes)",
                meta.len(),
                max_zip_bytes
            ),
        });
    }

    let mut buf = Vec::with_capacity((meta.len().min(max_u64)) as usize);
    file.take(max_u64.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|e| {
            WorkspaceBundleError::InvalidZip(format!(
                "failed to read zip '{}': {e}",
                path.display()
            ))
        })?;
    if buf.len() > max_zip_bytes {
        return Err(WorkspaceBundleError::ZipBomb {
            reason: format!(
                "zip file grew past max safe inspection size ({} > {} bytes)",
                buf.len(),
                max_zip_bytes
            ),
        });
    }

    inspect_workspace_zip_with_limits_and_key(
        &buf,
        &ZipInspectionLimits::default(),
        expected_verifying_key,
    )
}

/// Safely inspect a ZIP archive's Central Directory WITHOUT extracting any files to disk (unpinned).
///
/// Enforces default zip-bomb limits (`max_entries <= 4096`, `max_total_uncompressed_bytes <= 128 MiB`,
/// `max_compression_ratio <= 100.0`), rejects path traversal, absolute paths, symlinks, duplicate
/// entries, denied secret paths, and executable extensions (`.exe`, `.apk`, `.ipa`, `.dmg`, `.sh`,
/// `.bat`, etc.), and verifies `SELFWARE_MANIFEST.sig.json` whenever present. Because no pinned
/// `expected_verifying_key` is supplied, signed manifests report `pq_verified_manifest = false` and
/// `trust_state = "self_signed_unpinned"` (`AGENTS.md` Rule 3).
pub fn inspect_workspace_zip(
    zip_bytes: &[u8],
) -> Result<ZipInspectionReport, WorkspaceBundleError> {
    inspect_workspace_zip_with_limits_and_key(zip_bytes, &ZipInspectionLimits::default(), None)
}

/// Safely inspect a ZIP archive's Central Directory while optionally pinning `SELFWARE_MANIFEST.sig.json`
/// verification to an expected `1,952 B` FIPS 204 `ML-DSA-65` verifying key.
///
/// Reports `pq_verified_manifest = true` and `trust_state = "pq_verified_manifest"` ONLY when
/// `expected_verifying_key` is `Some` AND `ML-DSA-65` cryptographic verification against that pinned key succeeds.
pub fn inspect_workspace_zip_pinned(
    zip_bytes: &[u8],
    expected_verifying_key: Option<&[u8]>,
) -> Result<WorkspaceZipInspection, WorkspaceBundleError> {
    inspect_workspace_zip_with_limits_and_key(
        zip_bytes,
        &ZipInspectionLimits::default(),
        expected_verifying_key,
    )
}

/// Safely inspect a ZIP archive using custom [`ZipInspectionLimits`] (unpinned).
pub fn inspect_workspace_zip_with_limits(
    zip_bytes: &[u8],
    limits: &ZipInspectionLimits,
) -> Result<ZipInspectionReport, WorkspaceBundleError> {
    inspect_workspace_zip_with_limits_and_key(zip_bytes, limits, None)
}

/// Safely inspect a ZIP archive using custom [`ZipInspectionLimits`] and an optional pinned `ML-DSA-65` verifying key.
pub fn inspect_workspace_zip_with_limits_and_key(
    zip_bytes: &[u8],
    limits: &ZipInspectionLimits,
    expected_verifying_key: Option<&[u8]>,
) -> Result<ZipInspectionReport, WorkspaceBundleError> {
    let (parsed, total_compressed, total_uncompressed, max_ratio) =
        parse_central_directory(zip_bytes, limits)?;
    let manifest_entry = parsed.iter().find(|e| e.summary.path == MANIFEST_FILENAME);

    let (manifest_present, pq_verified_manifest, manifest, manifest_verification, trust_state) =
        if let Some(m_cd) = manifest_entry {
            let (m, report) =
                verify_manifest_from_parsed(zip_bytes, &parsed, m_cd, expected_verifying_key)?;
            let pq_ok = report.pq_verified_manifest;
            let state = report.trust_state.clone();
            (true, pq_ok, Some(m), Some(report), state)
        } else if expected_verifying_key.is_some() {
            return Err(WorkspaceBundleError::ManifestVerificationFailed {
                reason: format!(
                    "expected pinned ML-DSA-65 manifest, but archive lacks {MANIFEST_FILENAME}"
                ),
            });
        } else {
            (
                false,
                false,
                None,
                None,
                TRUST_STATE_UNVERIFIED_PLAIN_ZIP.to_string(),
            )
        };

    Ok(ZipInspectionReport {
        entry_count: parsed.len(),
        total_compressed_bytes: total_compressed,
        total_uncompressed_bytes: total_uncompressed,
        max_entry_compression_ratio: max_ratio,
        entries: parsed.into_iter().map(|e| e.summary).collect(),
        manifest_present,
        pq_verified_manifest,
        manifest,
        manifest_verification,
        trust_state,
        safe_to_extract: true,
        cloud_egress_bytes: 0,
    })
}

/// Verify `SELFWARE_MANIFEST.sig.json` inside `zip_bytes`, checking every file's byte length,
/// CRC-32, SHA-256, archive inventory completeness, and optional FIPS 204 `ML-DSA-65` signature.
///
/// When `expected_verifying_key` is `Some(vk_bytes)`, verification fails closed unless the
/// manifest carries a valid `ML-DSA-65` signature produced by that exact `1,952 B` verifying key.
pub fn verify_workspace_zip_manifest(
    zip_bytes: &[u8],
    expected_verifying_key: Option<&[u8]>,
) -> Result<ManifestVerificationReport, WorkspaceBundleError> {
    let (parsed, _, _, _) = parse_central_directory(zip_bytes, &ZipInspectionLimits::default())?;
    let m_cd = parsed
        .iter()
        .find(|e| e.summary.path == MANIFEST_FILENAME)
        .ok_or_else(|| WorkspaceBundleError::ManifestVerificationFailed {
            reason: format!("archive does not contain {MANIFEST_FILENAME}"),
        })?;
    let (_, report) =
        verify_manifest_from_parsed(zip_bytes, &parsed, m_cd, expected_verifying_key)?;
    Ok(report)
}

fn verify_manifest_from_parsed(
    zip_bytes: &[u8],
    parsed: &[ParsedCdEntry],
    manifest_cd: &ParsedCdEntry,
    expected_verifying_key: Option<&[u8]>,
) -> Result<(WorkspaceBundleManifest, ManifestVerificationReport), WorkspaceBundleError> {
    let manifest_bytes = read_stored_entry_payload(zip_bytes, manifest_cd)?;
    let manifest: WorkspaceBundleManifest =
        serde_json::from_slice(manifest_bytes).map_err(|e| {
            WorkspaceBundleError::ManifestVerificationFailed {
                reason: format!("malformed {MANIFEST_FILENAME} JSON: {e}"),
            }
        })?;

    if manifest.schema_version != MANIFEST_SCHEMA_VERSION {
        return Err(WorkspaceBundleError::ManifestVerificationFailed {
            reason: format!(
                "unsupported manifest schema_version {}",
                manifest.schema_version
            ),
        });
    }
    validate_workspace_id(&manifest.workspace_id).map_err(|_| {
        WorkspaceBundleError::ManifestVerificationFailed {
            reason: format!("invalid manifest workspace_id '{}'", manifest.workspace_id),
        }
    })?;
    if manifest.cloud_egress_bytes != 0 {
        return Err(WorkspaceBundleError::ManifestVerificationFailed {
            reason: format!(
                "manifest reports non-zero cloud_egress_bytes={}",
                manifest.cloud_egress_bytes
            ),
        });
    }

    // Build lookup of non-manifest entries present in the ZIP.
    let mut zip_entry_map: BTreeMap<&str, &ParsedCdEntry> = BTreeMap::new();
    for entry in parsed {
        if entry.summary.path != MANIFEST_FILENAME {
            zip_entry_map.insert(entry.summary.path.as_str(), entry);
        }
    }

    // Verify exact 1:1 inventory and SHA-256 + CRC-32 + byte-size equality for every file.
    let mut listed_paths = BTreeSet::new();
    for m_file in &manifest.files {
        if !listed_paths.insert(m_file.path.as_str()) {
            return Err(WorkspaceBundleError::ManifestVerificationFailed {
                reason: format!("duplicate file entry '{}' in manifest", m_file.path),
            });
        }
        let cd = zip_entry_map.get(m_file.path.as_str()).ok_or_else(|| {
            WorkspaceBundleError::ManifestVerificationFailed {
                reason: format!("manifest file '{}' missing from ZIP archive", m_file.path),
            }
        })?;
        let data = read_stored_entry_payload(zip_bytes, cd)?;
        if data.len() as u64 != m_file.size_bytes {
            return Err(WorkspaceBundleError::ManifestVerificationFailed {
                reason: format!(
                    "size mismatch for '{}': manifest={} actual={}",
                    m_file.path,
                    m_file.size_bytes,
                    data.len()
                ),
            });
        }
        let actual_crc = crc32_ieee(data);
        if actual_crc != m_file.crc32 {
            return Err(WorkspaceBundleError::ManifestVerificationFailed {
                reason: format!(
                    "CRC-32 mismatch for '{}': manifest={:#010x} actual={:#010x}",
                    m_file.path, m_file.crc32, actual_crc
                ),
            });
        }
        let actual_sha = hex::encode(Sha256::digest(data));
        if actual_sha != m_file.sha256 {
            return Err(WorkspaceBundleError::ManifestVerificationFailed {
                reason: format!(
                    "SHA-256 mismatch for '{}': manifest={} actual={}",
                    m_file.path, m_file.sha256, actual_sha
                ),
            });
        }
    }

    // Reject unlisted smuggled files present in the ZIP but absent from the signed manifest.
    for archive_path in zip_entry_map.keys() {
        if !listed_paths.contains(*archive_path) {
            return Err(WorkspaceBundleError::ManifestVerificationFailed {
                reason: format!(
                    "unlisted archive entry '{archive_path}' not covered by {MANIFEST_FILENAME}"
                ),
            });
        }
    }

    // Verify optional (or required) FIPS 204 ML-DSA-65 signature over canonical unsigned manifest bytes.
    let (signature_present, signature_verified, signer_did, signer_fingerprint_hex) =
        if let Some(sig) = &manifest.pq_signature {
            if sig.algorithm != "ML-DSA-65" || sig.context != MANIFEST_SIGNING_CONTEXT {
                return Err(WorkspaceBundleError::ManifestVerificationFailed {
                    reason: format!(
                        "unexpected signature algorithm '{}' or context '{}'",
                        sig.algorithm, sig.context
                    ),
                });
            }
            let expected_did = format!("did:swpq1:{}", sig.signer_fingerprint_hex);
            if sig.signer_did != expected_did {
                return Err(WorkspaceBundleError::ManifestVerificationFailed {
                    reason: format!(
                        "signer_did '{}' does not match fingerprint '{}'",
                        sig.signer_did, sig.signer_fingerprint_hex
                    ),
                });
            }
            let canonical_unsigned = canonical_unsigned_manifest_bytes(&manifest)?;
            let computed_payload_sha = hex::encode(Sha256::digest(&canonical_unsigned));
            if sig.payload_sha256 != computed_payload_sha {
                return Err(WorkspaceBundleError::ManifestVerificationFailed {
                    reason: "manifest payload_sha256 digest mismatch".to_string(),
                });
            }

            let vk_bytes = hex::decode(&sig.verifying_key_hex).map_err(|_| {
                WorkspaceBundleError::ManifestVerificationFailed {
                    reason: "invalid hex in verifying_key_hex".to_string(),
                }
            })?;
            let sig_bytes = hex::decode(&sig.signature_hex).map_err(|_| {
                WorkspaceBundleError::ManifestVerificationFailed {
                    reason: "invalid hex in signature_hex".to_string(),
                }
            })?;
            if vk_bytes.len() != ML_DSA_65_VK_BYTES || sig_bytes.len() != ML_DSA_65_SIG_BYTES {
                return Err(WorkspaceBundleError::ManifestVerificationFailed {
                    reason: format!(
                        "invalid ML-DSA-65 key/signature length ({} / {})",
                        vk_bytes.len(),
                        sig_bytes.len()
                    ),
                });
            }
            if hex::encode(Sha256::digest(&vk_bytes)) != sig.verifying_key_sha256 {
                return Err(WorkspaceBundleError::ManifestVerificationFailed {
                    reason: "verifying_key_sha256 digest mismatch".to_string(),
                });
            }
            if let Some(expected_vk) = expected_verifying_key {
                if !crate::ed25519_mesh::ct_eq(vk_bytes.as_slice(), expected_vk) {
                    return Err(WorkspaceBundleError::ManifestVerificationFailed {
                        reason: "manifest signed by an unexpected ML-DSA-65 verifying key"
                            .to_string(),
                    });
                }
            }

            let ok = verify_pq_signature(
                &vk_bytes,
                &canonical_unsigned,
                MANIFEST_SIGNING_CONTEXT,
                &sig_bytes,
            )
            .map_err(|e| WorkspaceBundleError::ManifestVerificationFailed {
                reason: e.to_string(),
            })?;
            if !ok {
                return Err(WorkspaceBundleError::ManifestVerificationFailed {
                    reason: "FIPS 204 ML-DSA-65 signature verification failed".to_string(),
                });
            }
            (
                true,
                true,
                Some(sig.signer_did.clone()),
                Some(sig.signer_fingerprint_hex.clone()),
            )
        } else if expected_verifying_key.is_some() {
            return Err(WorkspaceBundleError::ManifestVerificationFailed {
                reason: "expected an ML-DSA-65 signature, but manifest is unsigned".to_string(),
            });
        } else {
            (false, false, None, None)
        };

    let pq_verified_manifest = signature_verified && expected_verifying_key.is_some();
    let trust_state = if pq_verified_manifest {
        TRUST_STATE_PQ_VERIFIED_MANIFEST.to_string()
    } else if signature_verified {
        TRUST_STATE_SELF_SIGNED_UNPINNED.to_string()
    } else {
        TRUST_STATE_HASH_VERIFIED_UNSIGNED.to_string()
    };

    let report = ManifestVerificationReport {
        valid: true,
        workspace_id: manifest.workspace_id.clone(),
        head_commit_id: manifest.head_commit_id.clone(),
        files_verified: manifest.files.len(),
        files_integrity_verified: true,
        dlp_clean: manifest.dlp_clean,
        signature_present,
        signature_verified,
        pq_verified_manifest,
        signer_did,
        signer_fingerprint_hex,
        trust_state,
        cloud_egress_bytes: 0,
    };

    Ok((manifest, report))
}

// ---------------------------------------------------------------------------
// Encrypted SWZIP1 Envelope (`package_workspace_swzip` / `open_workspace_swzip`)
// ---------------------------------------------------------------------------

/// Wrap `.zip` bytes in an authenticated `SWZIP1` AES-256-GCM envelope
/// (`SWZIP1` magic + 12-byte CSPRNG nonce + AAD length/label + ciphertext + 16-byte GCM tag).
pub fn seal_zip_to_swzip(
    zip_bytes: &[u8],
    encryption_key: &[u8; 32],
    aad_label: &str,
) -> Result<Vec<u8>, WorkspaceBundleError> {
    if encryption_key.iter().all(|&b| b == 0) {
        return Err(WorkspaceBundleError::WeakEncryptionKey);
    }
    let label = aad_label.trim();
    if label.is_empty() || label.len() > SWZIP_MAX_AAD_LEN {
        return Err(WorkspaceBundleError::SwzipEnvelopeError(format!(
            "aad_label must be 1..={SWZIP_MAX_AAD_LEN} bytes"
        )));
    }
    let aad_len_u16 = label.len() as u16;
    let aad_bytes = build_swzip_aead_aad(aad_len_u16, label.as_bytes());

    let mut nonce_bytes = [0u8; SWZIP_NONCE_LEN];
    rand::rng().fill_bytes(&mut nonce_bytes);

    let cipher = Aes256Gcm::new(encryption_key.into());
    let ciphertext = cipher
        .encrypt(
            Nonce::from_slice(&nonce_bytes),
            Payload {
                msg: zip_bytes,
                aad: &aad_bytes,
            },
        )
        .map_err(|_| {
            WorkspaceBundleError::SwzipEnvelopeError("AES-256-GCM encryption failed".to_string())
        })?;

    let mut out = Vec::with_capacity(
        SWZIP_MAGIC.len() + SWZIP_NONCE_LEN + 2 + label.len() + ciphertext.len(),
    );
    out.extend_from_slice(SWZIP_MAGIC);
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&aad_len_u16.to_be_bytes());
    out.extend_from_slice(label.as_bytes());
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

/// Package an encrypted [`WorkspaceScm`] workspace into a scrubbed, signed, AES-256-GCM
/// authenticated `SWZIP1` archive ready for untrusted transport (`0 B` cloud egress).
pub fn package_workspace_swzip(
    scm: &WorkspaceScm<'_>,
    workspace_id: &str,
    options: &BundlePackageOptions,
    pq_signer: Option<&PqIdentityMaterial>,
    encryption_key: &[u8; 32],
) -> Result<PackagedEncryptedBundle, WorkspaceBundleError> {
    let packaged = package_workspace_zip(scm, workspace_id, options, pq_signer)?;
    let swzip_bytes = seal_zip_to_swzip(&packaged.zip_bytes, encryption_key, workspace_id)?;
    let swzip_sha256 = hex::encode(Sha256::digest(&swzip_bytes));
    Ok(PackagedEncryptedBundle {
        swzip_bytes,
        aad_label: workspace_id.to_string(),
        swzip_sha256,
        manifest: packaged.manifest,
        receipt: packaged.receipt,
    })
}

/// Package an explicit slice of `(rel_path, bytes)` entries into an AES-256-GCM authenticated
/// `SWZIP1` archive (`0 B` cloud egress).
pub fn package_entries_swzip(
    workspace_id: &str,
    head_commit_id: Option<&str>,
    entries: &[(&str, &[u8])],
    options: &BundlePackageOptions,
    pq_signer: Option<&PqIdentityMaterial>,
    encryption_key: &[u8; 32],
) -> Result<PackagedEncryptedBundle, WorkspaceBundleError> {
    let packaged = package_entries_zip(workspace_id, head_commit_id, entries, options, pq_signer)?;
    let swzip_bytes = seal_zip_to_swzip(&packaged.zip_bytes, encryption_key, workspace_id)?;
    let swzip_sha256 = hex::encode(Sha256::digest(&swzip_bytes));
    Ok(PackagedEncryptedBundle {
        swzip_bytes,
        aad_label: workspace_id.to_string(),
        swzip_sha256,
        manifest: packaged.manifest,
        receipt: packaged.receipt,
    })
}

/// Authenticate, decrypt, and immediately safe-inspect a `SWZIP1` encrypted workspace archive (unpinned).
pub fn open_workspace_swzip(
    swzip_bytes: &[u8],
    encryption_key: &[u8; 32],
    expected_aad_label: Option<&str>,
) -> Result<OpenedSwzipArchive, WorkspaceBundleError> {
    open_workspace_swzip_pinned(swzip_bytes, encryption_key, expected_aad_label, None)
}

/// Authenticate, decrypt, and immediately safe-inspect a `SWZIP1` encrypted workspace archive
/// while optionally pinning `SELFWARE_MANIFEST.sig.json` verification to `expected_verifying_key`.
pub fn open_workspace_swzip_pinned(
    swzip_bytes: &[u8],
    encryption_key: &[u8; 32],
    expected_aad_label: Option<&str>,
    expected_verifying_key: Option<&[u8]>,
) -> Result<OpenedSwzipArchive, WorkspaceBundleError> {
    if encryption_key.iter().all(|&b| b == 0) {
        return Err(WorkspaceBundleError::WeakEncryptionKey);
    }
    let min_len = SWZIP_MAGIC.len() + SWZIP_NONCE_LEN + 2 + 16;
    if swzip_bytes.len() < min_len {
        return Err(WorkspaceBundleError::SwzipEnvelopeError(
            "SWZIP1 payload is truncated".to_string(),
        ));
    }
    if &swzip_bytes[..SWZIP_MAGIC.len()] != SWZIP_MAGIC {
        return Err(WorkspaceBundleError::SwzipEnvelopeError(
            "invalid SWZIP1 magic header".to_string(),
        ));
    }
    let nonce_start = SWZIP_MAGIC.len();
    let nonce_end = nonce_start + SWZIP_NONCE_LEN;
    let nonce = &swzip_bytes[nonce_start..nonce_end];

    let aad_len = u16::from_be_bytes([swzip_bytes[nonce_end], swzip_bytes[nonce_end + 1]]);
    if aad_len == 0 || (aad_len as usize) > SWZIP_MAX_AAD_LEN {
        return Err(WorkspaceBundleError::SwzipEnvelopeError(format!(
            "invalid SWZIP1 AAD length {aad_len}"
        )));
    }
    let aad_start = nonce_end + 2;
    let aad_end = aad_start + (aad_len as usize);
    if aad_end + 16 > swzip_bytes.len() {
        return Err(WorkspaceBundleError::SwzipEnvelopeError(
            "SWZIP1 payload truncated before AES-256-GCM tag".to_string(),
        ));
    }
    let aad_label = std::str::from_utf8(&swzip_bytes[aad_start..aad_end])
        .map_err(|_| {
            WorkspaceBundleError::SwzipEnvelopeError("SWZIP1 AAD label is not valid UTF-8".into())
        })?
        .to_string();

    if let Some(expected) = expected_aad_label {
        if aad_label != expected.trim() {
            return Err(WorkspaceBundleError::SwzipEnvelopeError(format!(
                "SWZIP1 AAD mismatch: expected '{}', found '{aad_label}'",
                expected.trim()
            )));
        }
    }

    let full_aad = build_swzip_aead_aad(aad_len, aad_label.as_bytes());
    let ciphertext = &swzip_bytes[aad_end..];
    let cipher = Aes256Gcm::new(encryption_key.into());
    let plaintext = Zeroizing::new(
        cipher
            .decrypt(
                Nonce::from_slice(nonce),
                Payload {
                    msg: ciphertext,
                    aad: &full_aad,
                },
            )
            .map_err(|_| {
                WorkspaceBundleError::SwzipEnvelopeError(
                    "AES-256-GCM authentication or decryption failed (wrong key or tampered ciphertext)".to_string(),
                )
            })?,
    );

    let inspection = inspect_workspace_zip_pinned(&plaintext, expected_verifying_key)?;
    Ok(OpenedSwzipArchive {
        aad_label,
        zip_bytes: plaintext,
        inspection,
    })
}

fn build_swzip_aead_aad(aad_len: u16, label: &[u8]) -> Vec<u8> {
    let mut aad = Vec::with_capacity(SWZIP_MAGIC.len() + SWZIP_AAD_PREFIX.len() + 2 + label.len());
    aad.extend_from_slice(SWZIP_MAGIC);
    aad.extend_from_slice(SWZIP_AAD_PREFIX);
    aad.extend_from_slice(&aad_len.to_be_bytes());
    aad.extend_from_slice(label);
    aad
}

// ---------------------------------------------------------------------------
// Low-Level Helpers
// ---------------------------------------------------------------------------

fn read_u16_le(bytes: &[u8], offset: usize) -> Result<u16, WorkspaceBundleError> {
    let slice = bytes
        .get(offset..offset + 2)
        .ok_or_else(|| WorkspaceBundleError::InvalidZip("unexpected EOF reading u16".into()))?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32_le(bytes: &[u8], offset: usize) -> Result<u32, WorkspaceBundleError> {
    let slice = bytes
        .get(offset..offset + 4)
        .ok_or_else(|| WorkspaceBundleError::InvalidZip("unexpected EOF reading u32".into()))?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn unix_secs_to_dos_datetime(unix_secs: u64) -> (u16, u16) {
    // Convert Unix seconds into civil UTC date (Howard Hinnant algorithm) clamped to DOS range 1980..=2107.
    let days = (unix_secs / 86_400) as i64;
    let secs_of_day = (unix_secs % 86_400) as u32;
    let hour = (secs_of_day / 3600) as u16;
    let minute = ((secs_of_day % 3600) / 60) as u16;
    let sec_div2 = ((secs_of_day % 60) / 2) as u16;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u32;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let mut year = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u16;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u16;
    if month <= 2 {
        year += 1;
    }

    let dos_year = year.clamp(1980, 2107) as u16 - 1980;
    let dos_time = (hour << 11) | (minute << 5) | sec_div2;
    let dos_date = (dos_year << 9) | (month << 5) | day;
    (dos_time, dos_date)
}

// ---------------------------------------------------------------------------
// Comprehensive Unit Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::EncryptedVault;
    use std::fs;
    use std::path::PathBuf;

    struct BundleTempDir(PathBuf);

    impl BundleTempDir {
        fn new(prefix: &str) -> Self {
            let mut rnd = [0u8; 8];
            rand::rng().fill_bytes(&mut rnd);
            let path = std::env::temp_dir().join(format!(
                "selfware_bundle_test_{prefix}_{}_{}",
                std::process::id(),
                hex::encode(rnd)
            ));
            fs::create_dir_all(&path).expect("create temp dir");
            Self(path)
        }
    }

    impl Drop for BundleTempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Craft a raw ZIP archive with arbitrary filename, sizes, and Unix mode to test security rejections.
    fn craft_raw_single_entry_zip(
        name: &str,
        data: &[u8],
        override_cd_uncomp: Option<u32>,
        override_cd_comp: Option<u32>,
        override_cd_method: Option<u16>,
        unix_mode: u32,
    ) -> Vec<u8> {
        let mut out = Vec::new();
        let name_bytes = name.as_bytes();
        let crc = crc32_ieee(data);
        let real_len = data.len() as u32;

        // LFH
        out.extend_from_slice(&ZIP_SIG_LOCAL_FILE_HEADER.to_le_bytes());
        out.extend_from_slice(&ZIP_VERSION_20.to_le_bytes());
        out.extend_from_slice(&ZIP_FLAG_UTF8.to_le_bytes());
        out.extend_from_slice(&ZIP_METHOD_STORE.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0x5421u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&real_len.to_le_bytes());
        out.extend_from_slice(&real_len.to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);

        let cd_offset = out.len() as u32;
        let cd_method = override_cd_method.unwrap_or(ZIP_METHOD_STORE);
        let cd_comp = override_cd_comp.unwrap_or(real_len);
        let cd_uncomp = override_cd_uncomp.unwrap_or(real_len);

        // CDH
        out.extend_from_slice(&ZIP_SIG_CENTRAL_DIR_HEADER.to_le_bytes());
        out.extend_from_slice(&ZIP_VERSION_MADE_BY_UNIX_20.to_le_bytes());
        out.extend_from_slice(&ZIP_VERSION_20.to_le_bytes());
        out.extend_from_slice(&ZIP_FLAG_UTF8.to_le_bytes());
        out.extend_from_slice(&cd_method.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0x5421u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&cd_comp.to_le_bytes());
        out.extend_from_slice(&cd_uncomp.to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(unix_mode << 16).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(name_bytes);

        let cd_size = (out.len() as u32) - cd_offset;
        // EOCD
        out.extend_from_slice(&ZIP_SIG_EOCD.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn crc32_matches_ieee_standard_test_vector() {
        assert_eq!(crc32_ieee(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32_ieee(b""), 0x0000_0000);
    }

    #[test]
    fn workspace_scm_package_sign_inspect_and_verify_roundtrip() {
        let tmp = BundleTempDir::new("scm_roundtrip");
        let key = EncryptedVault::generate_device_key();
        let vault = EncryptedVault::open_with_zeroizing_key(&tmp.0, key).expect("open vault");
        let scm = WorkspaceScm::new(&vault);
        scm.create_workspace("alpha_app", Some("Demo workspace"))
            .expect("create ws");
        scm.write_utf8_file(
            "alpha_app",
            "src/main.rs",
            "fn main() {\n    println!(\"ok\");\n}\n",
        )
        .expect("write main.rs");
        scm.write_utf8_file(
            "alpha_app",
            "README.md",
            "# Alpha\nSovereign local project.\n",
        )
        .expect("write readme");
        let commit = scm
            .commit("alpha_app", "Initial clean commit")
            .expect("commit");

        let pq_id = PqIdentityMaterial::generate_random().expect("pq id");
        let opts = BundlePackageOptions::strict();
        let packaged = package_workspace_zip(&scm, "alpha_app", &opts, Some(&pq_id))
            .expect("package workspace");

        assert_eq!(packaged.receipt.included_files_count, 2);
        assert_eq!(packaged.receipt.cloud_egress_bytes, 0);
        assert!(packaged.receipt.dlp_clean);
        assert!(packaged.receipt.pq_signed);
        assert_eq!(
            packaged.receipt.signer_did.as_deref(),
            Some(pq_id.public().did_swpq1.as_str())
        );
        assert_eq!(
            packaged.manifest.head_commit_id.as_deref(),
            Some(commit.commit_id.as_str())
        );

        // Unpinned `inspect_workspace_zip` MUST NOT claim `pq_verified_manifest`!
        let inspected = inspect_workspace_zip(&packaged.zip_bytes).expect("inspect zip");
        assert!(inspected.safe_to_extract);
        assert!(inspected.manifest_present);
        assert_eq!(inspected.entry_count, 3); // 2 files + SELFWARE_MANIFEST.sig.json
        assert!(!inspected.pq_verified_manifest);
        assert_eq!(inspected.trust_state, TRUST_STATE_SELF_SIGNED_UNPINNED);
        assert!(
            !inspected
                .manifest_verification
                .as_ref()
                .unwrap()
                .pq_verified_manifest
        );
        assert_eq!(inspected.cloud_egress_bytes, 0);

        // Pinned `inspect_workspace_zip_pinned` and `verify_workspace_zip_manifest` verify against the expected key
        // and earn `pq_verified_manifest: true` + `TRUST_STATE_PQ_VERIFIED_MANIFEST`!
        let vk_bytes = hex::decode(&pq_id.public().dsa_public_key_hex).expect("decode vk");
        let pinned_inspected = inspect_workspace_zip_pinned(&packaged.zip_bytes, Some(&vk_bytes))
            .expect("pinned inspect");
        assert!(pinned_inspected.pq_verified_manifest);
        assert_eq!(
            pinned_inspected.trust_state,
            TRUST_STATE_PQ_VERIFIED_MANIFEST
        );

        let verified = verify_workspace_zip_manifest(&packaged.zip_bytes, Some(&vk_bytes))
            .expect("verify with pinned key");
        assert!(verified.valid);
        assert!(verified.signature_verified);
        assert!(verified.pq_verified_manifest);
        assert_eq!(verified.trust_state, TRUST_STATE_PQ_VERIFIED_MANIFEST);
        assert_eq!(verified.files_verified, 2);

        // Unpinned `verify_workspace_zip_manifest(..., None)` also reports `pq_verified_manifest: false`.
        let unpinned_manifest_rep =
            verify_workspace_zip_manifest(&packaged.zip_bytes, None).expect("unpinned verify");
        assert!(unpinned_manifest_rep.signature_verified);
        assert!(!unpinned_manifest_rep.pq_verified_manifest);
        assert_eq!(
            unpinned_manifest_rep.trust_state,
            TRUST_STATE_SELF_SIGNED_UNPINNED
        );

        // Wrong expected verifying key fails closed on both `verify_workspace_zip_manifest` and `inspect_workspace_zip_pinned`.
        let other_id = PqIdentityMaterial::generate_random().expect("other pq id");
        let other_vk = hex::decode(&other_id.public().dsa_public_key_hex).expect("decode other vk");
        assert!(matches!(
            verify_workspace_zip_manifest(&packaged.zip_bytes, Some(&other_vk)),
            Err(WorkspaceBundleError::ManifestVerificationFailed { .. })
        ));
        assert!(matches!(
            inspect_workspace_zip_pinned(&packaged.zip_bytes, Some(&other_vk)),
            Err(WorkspaceBundleError::ManifestVerificationFailed { .. })
        ));

        // Verify stored entry contents match verbatim.
        let readme = read_stored_zip_entry(&packaged.zip_bytes, "README.md").expect("read readme");
        assert_eq!(readme, b"# Alpha\nSovereign local project.\n");
    }

    #[test]
    fn fail_closed_exclusion_gate_drops_secrets_build_dirs_symlinks_and_traversal() {
        let entries = vec![
            BundleInputEntry::regular(
                "src/lib.rs",
                b"pub fn add(a: i32, b: i32) -> i32 { a + b }\n".to_vec(),
            ),
            BundleInputEntry::regular(".env", b"DB_PASS=secret".to_vec()),
            BundleInputEntry::regular(".env.production", b"API=123".to_vec()),
            BundleInputEntry::regular("certs/server.pem", b"pem".to_vec()),
            BundleInputEntry::regular("keys/tls.key", b"key".to_vec()),
            BundleInputEntry::regular("ssh/id_rsa", b"rsa".to_vec()),
            BundleInputEntry::regular("identity/pq_root_v2.enc", b"root".to_vec()),
            BundleInputEntry::regular("swpq1abcdef1234567890.txt", b"recovery".to_vec()),
            BundleInputEntry::regular(".git/config", b"[core]".to_vec()),
            BundleInputEntry::regular("target/debug/app", b"bin".to_vec()),
            BundleInputEntry::regular("build/output.o", b"obj".to_vec()),
            BundleInputEntry::regular("node_modules/pkg/index.js", b"js".to_vec()),
            BundleInputEntry::regular("../escape.txt", b"evil".to_vec()),
            BundleInputEntry::regular("/etc/passwd", b"root".to_vec()),
            BundleInputEntry::regular("bad\0name.txt", b"nul".to_vec()),
            BundleInputEntry::symlink("src/link.rs"),
        ];

        let packaged = package_bundle_entries(
            "clean_proj",
            None,
            None,
            &entries,
            &BundlePackageOptions::strict(),
            None,
        )
        .expect("package clean subset");

        assert_eq!(packaged.receipt.included_files_count, 1);
        assert_eq!(packaged.manifest.files[0].path, "src/lib.rs");
        assert_eq!(packaged.receipt.excluded_paths.len(), 15);
        assert!(packaged
            .receipt
            .excluded_paths
            .contains(&".env".to_string()));
        assert!(packaged
            .receipt
            .excluded_paths
            .contains(&".env.production".to_string()));
        assert!(packaged
            .receipt
            .excluded_paths
            .contains(&"certs/server.pem".to_string()));
        assert!(packaged
            .receipt
            .excluded_paths
            .contains(&"keys/tls.key".to_string()));
        assert!(packaged
            .receipt
            .excluded_paths
            .contains(&"ssh/id_rsa".to_string()));
        assert!(packaged
            .receipt
            .excluded_paths
            .contains(&"identity/pq_root_v2.enc".to_string()));
        assert!(packaged
            .receipt
            .excluded_paths
            .contains(&"swpq1abcdef1234567890.txt".to_string()));
        assert!(packaged
            .receipt
            .excluded_paths
            .contains(&".git/config".to_string()));
        assert!(packaged
            .receipt
            .excluded_paths
            .contains(&"target/debug/app".to_string()));
        assert!(packaged
            .receipt
            .excluded_paths
            .contains(&"build/output.o".to_string()));
        assert!(packaged
            .receipt
            .excluded_paths
            .contains(&"node_modules/pkg/index.js".to_string()));
        assert!(packaged
            .receipt
            .excluded_paths
            .contains(&"../escape.txt".to_string()));
        assert!(packaged
            .receipt
            .excluded_paths
            .contains(&"/etc/passwd".to_string()));
        assert!(packaged
            .receipt
            .excluded_paths
            .contains(&"bad\0name.txt".to_string()));
        assert!(packaged
            .receipt
            .excluded_paths
            .contains(&"src/link.rs".to_string()));
    }

    #[test]
    fn dlp_strict_mode_blocks_with_file_and_line_and_redact_mode_scrubs_cleanly() {
        let leaky_src = concat!(
            "line one ok\n",
            "const OPENAI: &str = \"sk-proj-1234567890abcdef123456\";\n",
            "const GH: &str = \"ghp_1234567890abcdef1234567890abcd\";\n",
            "const AWS: &str = \"AKIAIOSFODNN7EXAMPLE\";\n",
            "const PQ: &str = \"swpq1qqqqqqqqqqqqqqqqqqqqqqqqqqqq\";\n",
            "const SHARE: &str = \"swpqs1qqqqqqqqqqqqqqqqqqqqqqqqqqq\";\n",
            "-----BEGIN PRIVATE KEY-----\n",
            "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQC\n",
            "-----END PRIVATE KEY-----\n",
            "safe footer\n"
        );

        let err = package_entries_zip(
            "secret_test",
            None,
            &[("src/config.rs", leaky_src.as_bytes())],
            &BundlePackageOptions::strict(),
            None,
        )
        .expect_err("strict mode must block secrets");

        match err {
            WorkspaceBundleError::SecretLeakBlocked { violations } => {
                assert!(violations
                    .iter()
                    .any(|v| v.path == "src/config.rs" && v.line == 2 && v.kind == "api_key_sk"));
                assert!(violations
                    .iter()
                    .any(|v| v.path == "src/config.rs" && v.line == 3 && v.kind == "github_token"));
                assert!(violations.iter().any(|v| v.path == "src/config.rs"
                    && v.line == 4
                    && v.kind == "aws_access_key"));
                assert!(violations.iter().any(|v| v.path == "src/config.rs"
                    && v.line == 5
                    && v.kind == "pq_recovery_key"));
                assert!(violations.iter().any(|v| v.path == "src/config.rs"
                    && v.line == 6
                    && v.kind == "pq_recovery_key"));
                assert!(violations.iter().any(|v| v.path == "src/config.rs"
                    && v.line == 7
                    && v.kind == "pem_private_key"));
            }
            other => panic!("unexpected error variant: {other:?}"),
        }

        // Now run with redact_secrets = true and confirm every secret is scrubbed before zipping.
        let redacted = package_entries_zip(
            "secret_test",
            None,
            &[("src/config.rs", leaky_src.as_bytes())],
            &BundlePackageOptions::with_redaction(),
            None,
        )
        .expect("redacting mode must scrub and succeed");

        assert!(redacted.receipt.dlp_clean);
        assert!(redacted.receipt.redactions_applied >= 6);
        let archived = read_stored_zip_entry(&redacted.zip_bytes, "src/config.rs").expect("read");
        let archived_text = String::from_utf8(archived).expect("utf8");
        assert!(!archived_text.contains("sk-proj-"));
        assert!(!archived_text.contains("ghp_1234"));
        assert!(!archived_text.contains("AKIAIOSFODNN7EXAMPLE"));
        assert!(!archived_text.contains("swpq1qqq"));
        assert!(!archived_text.contains("swpqs1qqq"));
        assert!(!archived_text.contains("BEGIN PRIVATE KEY"));
        assert!(!archived_text.contains("MIIEvQIB"));
        assert!(archived_text.contains("safe footer"));
    }

    #[test]
    fn tampered_zip_payload_or_manifest_fails_verification() {
        let pq_id = PqIdentityMaterial::generate_random().expect("pq id");
        let mut packaged = package_entries_zip(
            "tamper_ws",
            Some("deadbeef"),
            &[("notes.txt", b"original content")],
            &BundlePackageOptions::strict(),
            Some(&pq_id),
        )
        .expect("package");

        // Flip a byte inside the archived `notes.txt` payload in the raw ZIP.
        let needle = b"original content";
        let pos = packaged
            .zip_bytes
            .windows(needle.len())
            .position(|w| w == needle)
            .expect("find payload");
        packaged.zip_bytes[pos] ^= 0x01;

        assert!(inspect_workspace_zip(&packaged.zip_bytes).is_err());
        assert!(verify_workspace_zip_manifest(&packaged.zip_bytes, None).is_err());
    }

    #[test]
    fn swzip1_aes_gcm_envelope_roundtrip_and_tamper_rejection() {
        let pq_id = PqIdentityMaterial::generate_random().expect("pq id");
        let mut key = [0u8; 32];
        rand::rng().fill_bytes(&mut key);

        let sealed = package_entries_swzip(
            "enc_ws",
            Some("commit_1"),
            &[("src/hello.rs", b"pub const X: u32 = 7;\n")],
            &BundlePackageOptions::strict(),
            Some(&pq_id),
            &key,
        )
        .expect("seal swzip");

        assert!(sealed.swzip_bytes.starts_with(SWZIP_MAGIC));

        let opened =
            open_workspace_swzip(&sealed.swzip_bytes, &key, Some("enc_ws")).expect("open swzip");
        assert_eq!(opened.aad_label, "enc_ws");
        assert!(opened.inspection.safe_to_extract);
        assert!(!opened.inspection.pq_verified_manifest);
        assert_eq!(
            opened.inspection.trust_state,
            TRUST_STATE_SELF_SIGNED_UNPINNED
        );

        let vk_bytes = hex::decode(&pq_id.public().dsa_public_key_hex).expect("decode vk");
        let opened_pinned =
            open_workspace_swzip_pinned(&sealed.swzip_bytes, &key, Some("enc_ws"), Some(&vk_bytes))
                .expect("open pinned swzip");
        assert!(opened_pinned.inspection.pq_verified_manifest);
        assert_eq!(
            opened_pinned.inspection.trust_state,
            TRUST_STATE_PQ_VERIFIED_MANIFEST
        );

        // Wrong AAD expectation fails closed.
        assert!(matches!(
            open_workspace_swzip(&sealed.swzip_bytes, &key, Some("other_ws")),
            Err(WorkspaceBundleError::SwzipEnvelopeError(_))
        ));

        // Wrong key fails closed.
        let mut wrong_key = key;
        wrong_key[0] ^= 0xFF;
        assert!(matches!(
            open_workspace_swzip(&sealed.swzip_bytes, &wrong_key, Some("enc_ws")),
            Err(WorkspaceBundleError::SwzipEnvelopeError(_))
        ));

        // All-zero key rejected.
        assert!(matches!(
            open_workspace_swzip(&sealed.swzip_bytes, &[0u8; 32], None),
            Err(WorkspaceBundleError::WeakEncryptionKey)
        ));

        // Ciphertext bit flip rejected by AES-256-GCM tag.
        let mut tampered = sealed.swzip_bytes.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 0x80;
        assert!(matches!(
            open_workspace_swzip(&tampered, &key, Some("enc_ws")),
            Err(WorkspaceBundleError::SwzipEnvelopeError(_))
        ));
    }

    #[test]
    fn inspector_rejects_zip_bombs_traversal_symlinks_and_executables() {
        // 1. High compression ratio zip bomb (> 100x).
        let bomb = craft_raw_single_entry_zip(
            "bomb.txt",
            b"AAAA",
            Some(500_000),
            Some(4),
            Some(8),
            0o100_644,
        );
        assert!(matches!(
            inspect_workspace_zip(&bomb),
            Err(WorkspaceBundleError::ZipBomb { .. })
        ));

        // 2. Total uncompressed bytes > 128 MiB.
        let huge = craft_raw_single_entry_zip(
            "huge.txt",
            b"AAAA",
            Some(200 * 1024 * 1024),
            Some(10 * 1024 * 1024),
            Some(8),
            0o100_644,
        );
        assert!(matches!(
            inspect_workspace_zip(&huge),
            Err(WorkspaceBundleError::ZipBomb { .. })
        ));

        // 3. Path traversal `../evil.txt`.
        let trav = craft_raw_single_entry_zip("../evil.txt", b"hi", None, None, None, 0o100_644);
        assert!(matches!(
            inspect_workspace_zip(&trav),
            Err(WorkspaceBundleError::UnsafeZipEntry { .. })
        ));

        // 4. Absolute path `/etc/hosts`.
        let abs = craft_raw_single_entry_zip("/etc/hosts", b"hi", None, None, None, 0o100_644);
        assert!(matches!(
            inspect_workspace_zip(&abs),
            Err(WorkspaceBundleError::UnsafeZipEntry { .. })
        ));

        // 5. Unix symlink mode `0o120777`.
        let sym =
            craft_raw_single_entry_zip("link.txt", b"/etc/passwd", None, None, None, 0o120_777);
        assert!(matches!(
            inspect_workspace_zip(&sym),
            Err(WorkspaceBundleError::UnsafeZipEntry { .. })
        ));

        // 6. Executable extensions `.exe`, `.apk`, `.ipa`, `.dmg`, `.sh`, `.bat`.
        for bad in ["a.exe", "b.apk", "c.ipa", "d.dmg", "e.sh", "f.bat"] {
            let z = craft_raw_single_entry_zip(bad, b"payload", None, None, None, 0o100_644);
            assert!(
                matches!(
                    inspect_workspace_zip(&z),
                    Err(WorkspaceBundleError::UnsafeZipEntry { .. })
                ),
                "expected executable '{bad}' to be rejected"
            );
        }
    }

    #[test]
    fn inspector_enforces_max_entries_limit() {
        let entries: Vec<(String, Vec<u8>)> = (0..5)
            .map(|i| (format!("f{i}.txt"), b"ok".to_vec()))
            .collect();
        let zip = build_stored_zip(&entries, 1_700_000_000).expect("build zip");
        let tight = ZipInspectionLimits {
            max_entries: 3,
            ..Default::default()
        };
        assert!(matches!(
            inspect_workspace_zip_with_limits(&zip, &tight),
            Err(WorkspaceBundleError::ZipBomb { .. })
        ));
    }

    #[test]
    fn forged_manifest_with_recomputed_hashes_fails_mldsa65_signature_check() {
        let pq_id = PqIdentityMaterial::generate_random().expect("pq id");
        let packaged = package_entries_zip(
            "signed_ws",
            Some("abc123"),
            &[("doc.md", b"Original sovereign text.\n")],
            &BundlePackageOptions::strict(),
            Some(&pq_id),
        )
        .expect("package signed");

        // Attacker swaps `doc.md` AND recomputes its sha256/crc32/payload_sha256 in the manifest
        // without possessing the ML-DSA-65 signing key.
        let evil_bytes = b"Tampered attacker text!\n".to_vec();
        let mut forged_manifest = packaged.manifest.clone();
        forged_manifest.files[0].size_bytes = evil_bytes.len() as u64;
        forged_manifest.files[0].sha256 = hex::encode(Sha256::digest(&evil_bytes));
        forged_manifest.files[0].crc32 = crc32_ieee(&evil_bytes);
        let canonical = canonical_unsigned_manifest_bytes(&forged_manifest).expect("canonical");
        if let Some(ref mut sig) = forged_manifest.pq_signature {
            sig.payload_sha256 = hex::encode(Sha256::digest(&canonical));
        }
        let forged_zip = build_stored_zip(
            &[
                ("doc.md".to_string(), evil_bytes),
                (
                    MANIFEST_FILENAME.to_string(),
                    serde_json::to_vec(&forged_manifest).expect("json"),
                ),
            ],
            1_700_000_000,
        )
        .expect("build forged zip");

        assert!(matches!(
            verify_workspace_zip_manifest(&forged_zip, None),
            Err(WorkspaceBundleError::ManifestVerificationFailed { .. })
        ));
        assert!(matches!(
            inspect_workspace_zip(&forged_zip),
            Err(WorkspaceBundleError::ManifestVerificationFailed { .. })
        ));
    }

    #[test]
    fn unlisted_smuggled_file_and_duplicate_entry_are_rejected() {
        let pq_id = PqIdentityMaterial::generate_random().expect("pq id");
        let packaged = package_entries_zip(
            "smuggle_ws",
            None,
            &[("a.txt", b"hello")],
            &BundlePackageOptions::strict(),
            Some(&pq_id),
        )
        .expect("package");

        let manifest_bytes =
            read_stored_zip_entry(&packaged.zip_bytes, MANIFEST_FILENAME).expect("manifest");
        let smuggled_zip = build_stored_zip(
            &[
                ("a.txt".to_string(), b"hello".to_vec()),
                ("smuggled.txt".to_string(), b"extra".to_vec()),
                (MANIFEST_FILENAME.to_string(), manifest_bytes),
            ],
            1_700_000_000,
        )
        .expect("build smuggled");
        assert!(matches!(
            verify_workspace_zip_manifest(&smuggled_zip, None),
            Err(WorkspaceBundleError::ManifestVerificationFailed { .. })
        ));

        // Duplicate entry path shadowing attack.
        let dup_zip = build_stored_zip(
            &[
                ("a.txt".to_string(), b"first".to_vec()),
                ("a.txt".to_string(), b"second".to_vec()),
            ],
            1_700_000_000,
        )
        .expect("build dup");
        assert!(matches!(
            inspect_workspace_zip(&dup_zip),
            Err(WorkspaceBundleError::UnsafeZipEntry { .. })
        ));
    }

    #[test]
    fn png_text_metadata_is_scrubbed_and_bip39_seed_is_blocked_via_social_airlock() {
        // Minimal valid PNG with IHDR + tEXt metadata chunk + IEND.
        fn make_png_chunk(chunk_type: &[u8; 4], data: &[u8]) -> Vec<u8> {
            let mut chunk = Vec::with_capacity(12 + data.len());
            chunk.extend_from_slice(&(data.len() as u32).to_be_bytes());
            chunk.extend_from_slice(chunk_type);
            chunk.extend_from_slice(data);
            let mut crc_in = Vec::with_capacity(4 + data.len());
            crc_in.extend_from_slice(chunk_type);
            crc_in.extend_from_slice(data);
            chunk.extend_from_slice(&crc32_ieee(&crc_in).to_be_bytes());
            chunk
        }
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend_from_slice(&make_png_chunk(b"IHDR", &[0u8; 13]));
        png.extend_from_slice(&make_png_chunk(b"tEXt", b"GPS\0SecretLocation"));
        png.extend_from_slice(&make_png_chunk(b"IEND", &[]));

        let packaged = package_entries_zip(
            "img_ws",
            None,
            &[("assets/card.png", png.as_slice())],
            &BundlePackageOptions::strict(),
            None,
        )
        .expect("package png");

        assert_eq!(packaged.receipt.image_metadata_chunks_stripped, 1);
        let archived_png =
            read_stored_zip_entry(&packaged.zip_bytes, "assets/card.png").expect("read png");
        assert!(!archived_png.windows(4).any(|w| w == b"tEXt"));

        // Unsigned manifest reports honest `hash_verified_unsigned` trust state.
        let inspected = inspect_workspace_zip(&packaged.zip_bytes).expect("inspect unsigned");
        assert_eq!(inspected.trust_state, TRUST_STATE_HASH_VERIFIED_UNSIGNED);

        // Plain ZIP without manifest reports honest `unverified_plain_zip` trust state.
        let mut no_manifest_opts = BundlePackageOptions::strict();
        no_manifest_opts.include_manifest = false;
        let plain = package_entries_zip(
            "plain_ws",
            None,
            &[("readme.txt", b"hello")],
            &no_manifest_opts,
            None,
        )
        .expect("plain zip");
        let plain_inspected = inspect_workspace_zip(&plain.zip_bytes).expect("inspect plain");
        assert!(!plain_inspected.manifest_present);
        assert_eq!(
            plain_inspected.trust_state,
            TRUST_STATE_UNVERIFIED_PLAIN_ZIP
        );

        // BIP-39 12-word seed phrase blocked in strict mode via SocialAirlock cross-check.
        let seed_note =
            b"abandon ability able about above absent absorb abstract absurd abuse access accident\n";
        assert!(matches!(
            package_entries_zip(
                "seed_ws",
                None,
                &[("notes.txt", seed_note.as_slice())],
                &BundlePackageOptions::strict(),
                None,
            ),
            Err(WorkspaceBundleError::SecretLeakBlocked { .. })
        ));
    }

    #[test]
    fn single_fd_inspect_workspace_zip_file_enforces_cap_and_rejects_symlinks() {
        let dir = BundleTempDir::new("single_fd_zip_inspect");
        let zip_path = dir.0.join("bundle.zip");
        let packaged = package_entries_zip(
            "fd_ws",
            None,
            &[("src/lib.rs", b"pub fn ok() -> bool { true }\n")],
            &BundlePackageOptions::strict(),
            None,
        )
        .expect("package zip");
        std::fs::write(&zip_path, &packaged.zip_bytes).expect("write zip");

        let ok_rep = inspect_workspace_zip_file(&zip_path).expect("single-fd inspect");
        assert!(ok_rep.safe_to_extract);
        assert!(ok_rep.manifest_present);

        // Tighter byte cap than the on-disk file size must reject cleanly on the single open FD.
        let cap_err = inspect_workspace_zip_file_with_cap_and_key(
            &zip_path,
            packaged.zip_bytes.len() - 1,
            None,
        )
        .expect_err("oversized zip must fail closed");
        assert!(matches!(cap_err, WorkspaceBundleError::ZipBomb { .. }));

        #[cfg(unix)]
        {
            let link_path = dir.0.join("symlink_bundle.zip");
            std::os::unix::fs::symlink(&zip_path, &link_path).expect("symlink zip");
            assert!(
                inspect_workspace_zip_file(&link_path).is_err(),
                "O_NOFOLLOW single-FD inspector must reject symlinked zip path"
            );
        }
    }
}
