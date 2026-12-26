//! Forensic evaluation evidence, UTF-8 byte-exact fixture verification, PowerShell
//! mojibake detection, dual immutable raw/normalized evidence writing, and same-host
//! reference timing baseline comparison (`P2.2` & `P2.3`).
//!
//! These primitives prevent three classes of evaluation misattribution observed in the
//! Windows deep dive:
//! 1. **Harness encoding corruption (`P2.2`)**: UTF-8 prompts or CLI arguments decoded
//!    through Windows CP437 / CP1252 or prefixed with a UTF-8 BOM (`\u{FEFF}`) before
//!    reaching the model, producing mojibake (`ΓÇö`, `â€”`, `Ã©`, `\u{FFFD}`) that must
//!    be classified as [`FixtureEncodingError::MojibakeDetected`] rather than blamed on
//!    model weights.
//! 2. **Evidence clobbering (`P2.3`)**: Raw wire HTTP responses and normalized post-hoc
//!    evaluations are written as two separate, append-only timestamped files
//!    (`raw_response_<timestamp_utc>_<nonce>.json` and
//!    `normalized_evaluation_<timestamp_utc>_<nonce>.json`) linked by cryptographic
//!    SHA-256 digests, refusing to overwrite existing captures.
//! 3. **Cross-host false timing regressions (`P2.3`)**: Reference prefill/decode/post-tool
//!    baselines for Bonsai Prism and upstream Inkling are pinned to a canonical
//!    `host_fingerprint` and `backend`, refusing cross-host or zero-token comparisons.

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::api::types::ToolCall;

/// Schema identifier for raw wire response evidence files.
pub const RAW_EVIDENCE_SCHEMA_VERSION: &str = "selfware.forensic.raw_response.v1";

/// Schema identifier for normalized evaluation evidence files.
pub const NORMALIZED_EVIDENCE_SCHEMA_VERSION: &str = "selfware.forensic.normalized_evaluation.v1";

/// Known mojibake patterns caused by UTF-8 multi-byte sequences decoded through legacy
/// Windows console/ANSI codepages (CP437 / CP850 / Windows-1252 / ISO-8859-1) or lossy
/// replacement decoding.
const KNOWN_MOJIBAKE_SIGNATURES: &[(&str, &str, &str)] = &[
    // UTF-8 punctuation (`E2 80 xx`) decoded as CP437 (PowerShell console default):
    ("ΓÇö", "—", "UTF-8 em-dash decoded as CP437"),
    ("ΓÇô", "–", "UTF-8 en-dash decoded as CP437"),
    ("ΓÇ£", "“", "UTF-8 left double quote decoded as CP437"),
    ("ΓÇ¥", "”", "UTF-8 right double quote decoded as CP437"),
    ("ΓÇÖ", "’", "UTF-8 right single quote decoded as CP437"),
    ("ΓÇ˜", "‘", "UTF-8 left single quote decoded as CP437"),
    ("ΓÇª", "…", "UTF-8 ellipsis decoded as CP437"),
    ("ΓÇó", "•", "UTF-8 bullet decoded as CP437"),
    ("ΓåÆ", "→", "UTF-8 right arrow decoded as CP437"),
    // UTF-8 punctuation (`E2 80 xx`) decoded as Windows-1252:
    ("â€”", "—", "UTF-8 em-dash decoded as Windows-1252"),
    ("â€“", "–", "UTF-8 en-dash decoded as Windows-1252"),
    (
        "â€™",
        "’",
        "UTF-8 right single quote decoded as Windows-1252",
    ),
    (
        "â€˜",
        "‘",
        "UTF-8 left single quote decoded as Windows-1252",
    ),
    (
        "â€œ",
        "“",
        "UTF-8 left double quote decoded as Windows-1252",
    ),
    (
        "â€\u{009d}",
        "”",
        "UTF-8 right double quote decoded as Windows-1252",
    ),
    ("â€¦", "…", "UTF-8 ellipsis decoded as Windows-1252"),
    ("â€¢", "•", "UTF-8 bullet decoded as Windows-1252"),
    ("â†’", "→", "UTF-8 right arrow decoded as Windows-1252"),
    // UTF-8 Latin-1 supplements (`C3 xx` / `C2 A0`) decoded as Windows-1252 / ISO-8859-1:
    (
        "Ã©",
        "é",
        "UTF-8 Latin letter e-acute decoded as Windows-1252",
    ),
    (
        "Ã¨",
        "è",
        "UTF-8 Latin letter e-grave decoded as Windows-1252",
    ),
    (
        "Ãª",
        "ê",
        "UTF-8 Latin letter e-circumflex decoded as Windows-1252",
    ),
    (
        "Ã¢",
        "â",
        "UTF-8 Latin letter a-circumflex decoded as Windows-1252",
    ),
    (
        "Ã´",
        "ô",
        "UTF-8 Latin letter o-circumflex decoded as Windows-1252",
    ),
    (
        "Ã¼",
        "ü",
        "UTF-8 Latin letter u-diaeresis decoded as Windows-1252",
    ),
    (
        "Ã¶",
        "ö",
        "UTF-8 Latin letter o-diaeresis decoded as Windows-1252",
    ),
    (
        "Ã¤",
        "ä",
        "UTF-8 Latin letter a-diaeresis decoded as Windows-1252",
    ),
    (
        "Ã±",
        "ñ",
        "UTF-8 Latin letter n-tilde decoded as Windows-1252",
    ),
    (
        "\u{00c2}\u{00a0}",
        "\u{00a0}",
        "UTF-8 NBSP decoded as Latin-1/Windows-1252",
    ),
    // Lossy replacement character (`EF BF BD`):
    (
        "\u{fffd}",
        "<valid UTF-8 scalar>",
        "Unicode replacement character U+FFFD from lossy decode",
    ),
];

/// Compute lowercase hexadecimal SHA-256 of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

/// Typed encoding verification error for prompt fixtures, CLI arguments, and harness captures.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FixtureEncodingError {
    /// Raw byte buffer is not valid UTF-8.
    #[error("fixture contains invalid UTF-8 at byte offset {valid_up_to}")]
    InvalidUtf8 {
        valid_up_to: usize,
        error_len: Option<usize>,
    },
    /// UTF-8 Byte Order Mark (`EF BB BF` / `U+FEFF`) was present in the fixture.
    #[error(
        "UTF-8 BOM (U+FEFF) detected at byte offset {byte_offset}; save fixtures as BOM-free UTF-8"
    )]
    Utf8BomDetected { byte_offset: usize },
    /// Known CP1252/CP437/lossy mojibake sequence detected in decoded text.
    #[error(
        "mojibake sequence `{pattern}` (expected `{expected_glyph}`, {encoding_hint}) detected at byte offset {byte_offset}"
    )]
    MojibakeDetected {
        pattern: String,
        expected_glyph: String,
        byte_offset: usize,
        encoding_hint: String,
    },
    /// Underlying filesystem error while loading a fixture from disk.
    #[error("failed to read fixture `{path}`: {message}")]
    Io { path: String, message: String },
}

/// Inspect a UTF-8 string for BOM (`\u{FEFF}`) or Windows CP1252/CP437/lossy mojibake.
///
/// Flagging harness encoding corruption here prevents blaming model weights for broken
/// PowerShell/console argument encoding.
pub fn detect_encoding_corruption(text: &str) -> Result<(), FixtureEncodingError> {
    if let Some(byte_offset) = text.find('\u{feff}') {
        return Err(FixtureEncodingError::Utf8BomDetected { byte_offset });
    }

    let mut earliest: Option<(usize, &str, &str, &str)> = None;
    for &(pattern, expected, hint) in KNOWN_MOJIBAKE_SIGNATURES {
        if let Some(pos) = text.find(pattern) {
            if earliest.is_none_or(|(best_pos, _, _, _)| pos < best_pos) {
                earliest = Some((pos, pattern, expected, hint));
            }
        }
    }

    if let Some((byte_offset, pattern, expected_glyph, encoding_hint)) = earliest {
        return Err(FixtureEncodingError::MojibakeDetected {
            pattern: pattern.to_string(),
            expected_glyph: expected_glyph.to_string(),
            byte_offset,
            encoding_hint: encoding_hint.to_string(),
        });
    }

    Ok(())
}

/// Byte-exact verified UTF-8 prompt/fixture with pinned byte length and SHA-256 (`P2.2`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifiedUtf8Fixture {
    content: String,
    pub byte_len: usize,
    pub utf8_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_label: Option<String>,
}

impl VerifiedUtf8Fixture {
    /// Verify that `bytes` is strict, BOM-free, mojibake-free UTF-8 and compute its
    /// exact byte length and SHA-256 digest.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, FixtureEncodingError> {
        if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
            return Err(FixtureEncodingError::Utf8BomDetected { byte_offset: 0 });
        }
        let text = std::str::from_utf8(bytes).map_err(|err| FixtureEncodingError::InvalidUtf8 {
            valid_up_to: err.valid_up_to(),
            error_len: err.error_len(),
        })?;
        detect_encoding_corruption(text)?;
        Ok(Self {
            content: text.to_owned(),
            byte_len: bytes.len(),
            utf8_sha256: sha256_hex(bytes),
            source_label: None,
        })
    }

    /// Verify a `&str` CLI argument, prompt, or harness capture and compute its digest.
    pub fn from_str_checked(text: &str) -> Result<Self, FixtureEncodingError> {
        Self::from_bytes(text.as_bytes())
    }

    /// Load and verify a fixture file from disk byte-for-byte without CRLF/BOM coercion.
    pub fn from_path(path: &Path) -> Result<Self, FixtureEncodingError> {
        let bytes = std::fs::read(path).map_err(|e| FixtureEncodingError::Io {
            path: path.display().to_string(),
            message: e.to_string(),
        })?;
        let mut verified = Self::from_bytes(&bytes)?;
        verified.source_label = Some(path.display().to_string());
        Ok(verified)
    }

    /// Attach a human-readable source label to this fixture.
    pub fn with_source_label(mut self, label: impl Into<String>) -> Self {
        self.source_label = Some(label.into());
        self
    }

    /// Verified UTF-8 content slice.
    pub fn as_str(&self) -> &str {
        &self.content
    }

    /// Exact UTF-8 bytes of this fixture.
    pub fn as_bytes(&self) -> &[u8] {
        self.content.as_bytes()
    }

    /// Returns `true` iff `observed` has the exact byte length and SHA-256 of this fixture.
    pub fn verify_matches_bytes(&self, observed: &[u8]) -> bool {
        observed.len() == self.byte_len && sha256_hex(observed) == self.utf8_sha256
    }
}

/// Honest evaluation verdict separating model outcomes from harness/backend defects (`Rule 3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContractVerdict {
    /// Model output satisfied the evaluation contract.
    Pass,
    /// Model output ran on a healthy harness/backend and violated the contract.
    Fail,
    /// Harness input/encoding/schema was invalid (e.g. mojibake or redacted schema types).
    HarnessInvalid,
    /// Backend returned an unusable completion (e.g. HTTP 200 with 0 completion tokens or HTTP 422).
    BackendUnusable,
}

/// Raw wire HTTP response capture prior to any normalization or tool-call extraction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawWireCapture {
    pub endpoint_label: String,
    pub model_id: String,
    pub backend: String,
    pub http_status: u16,
    pub headers: BTreeMap<String, String>,
    pub wire_body: Vec<u8>,
    pub raw_usage: Option<serde_json::Value>,
}

/// Serialized record written to `raw_response_<timestamp_utc>_<nonce>.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawWireEvidenceRecord {
    pub schema_version: String,
    pub captured_at_utc: String,
    pub timestamp_slug: String,
    pub nonce: String,
    pub endpoint_label: String,
    pub model_id: String,
    pub backend: String,
    pub http_status: u16,
    pub headers: BTreeMap<String, String>,
    /// Exact UTF-8 text of the wire body when valid UTF-8 (`None` only for binary/non-UTF-8 payloads).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wire_body_utf8: Option<String>,
    /// Base64 of the untouched wire bytes (always populated when `wire_body_utf8` is `None`,
    /// and populated for exact binary round-tripping).
    pub wire_body_base64: String,
    pub wire_body_byte_len: usize,
    pub wire_body_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_usage: Option<serde_json::Value>,
}

/// Input fields for the normalized evaluation artifact paired with a [`RawWireCapture`].
#[derive(Debug, Clone)]
pub struct NormalizedEvaluationInput {
    pub parsed_tool_calls: Vec<ToolCall>,
    pub visible_content: String,
    pub separated_reasoning: Option<String>,
    pub contract_verdict: ContractVerdict,
    pub verdict_reasons: Vec<String>,
    pub fixture_utf8_sha256: Option<String>,
}

/// Serialized record written to `normalized_evaluation_<timestamp_utc>_<nonce>.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NormalizedEvaluationRecord {
    pub schema_version: String,
    pub evaluated_at_utc: String,
    pub timestamp_slug: String,
    pub nonce: String,
    /// Relative filename of the immutable `raw_response_<timestamp_utc>_<nonce>.json` sibling.
    pub raw_evidence_filename: String,
    /// SHA-256 of the exact serialized `raw_response_<timestamp_utc>_<nonce>.json` file on disk.
    pub raw_evidence_file_sha256: String,
    /// SHA-256 of the untouched HTTP wire body bytes inside the raw capture.
    pub wire_body_sha256: String,
    pub parsed_tool_calls: Vec<ToolCall>,
    pub visible_content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub separated_reasoning: Option<String>,
    pub contract_verdict: ContractVerdict,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub verdict_reasons: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixture_utf8_sha256: Option<String>,
}

/// Receipt returned after durably writing a paired raw + normalized forensic evidence bundle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DualEvidenceReceipt {
    pub raw_path: PathBuf,
    pub normalized_path: PathBuf,
    pub timestamp_utc: String,
    pub nonce: String,
    pub raw_file_sha256: String,
    pub normalized_file_sha256: String,
    pub wire_body_sha256: String,
}

/// Errors raised when writing or verifying immutable forensic evidence pairs.
#[derive(Debug, thiserror::Error)]
pub enum ForensicEvidenceError {
    #[error("evidence nonce `{0}` must be non-empty ASCII alphanumeric, `-`, or `_`")]
    InvalidNonce(String),
    #[error("refusing to write evidence into symlinked directory `{0}`")]
    SymlinkDirectoryRefused(PathBuf),
    #[error("refusing to overwrite existing evidence file `{0}`")]
    EvidenceAlreadyExists(PathBuf),
    #[error("I/O error on `{path}`: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("JSON serialization error: {0}")]
    Serialization(#[from] serde_json::Error),
    #[error(
        "evidence integrity mismatch: normalized record expected {field}={expected}, found {actual}"
    )]
    IntegrityMismatch {
        field: &'static str,
        expected: String,
        actual: String,
    },
}

fn validate_nonce(nonce: &str) -> Result<(), ForensicEvidenceError> {
    if nonce.is_empty()
        || nonce.len() > 64
        || !nonce
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(ForensicEvidenceError::InvalidNonce(nonce.to_string()));
    }
    Ok(())
}

/// Format a `DateTime<Utc>` into a filesystem-safe UTC timestamp slug (`YYYYMMDDTHHMMSS_fffZ`).
pub fn format_utc_timestamp_slug(ts: DateTime<Utc>) -> String {
    ts.format("%Y%m%dT%H%M%S_%3fZ").to_string()
}

fn scrub_evidence_headers(headers: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    headers
        .iter()
        .map(|(k, v)| {
            let safe_v = if crate::safety::redact::is_non_secret_standard_header(k) {
                crate::safety::redact::redact_secrets(v).into_owned()
            } else if crate::safety::redact::classify_sensitive_key_kind(k, false).is_some() {
                "[REDACTED]".to_string()
            } else {
                crate::safety::redact::redact_secrets(v).into_owned()
            };
            (k.clone(), safe_v)
        })
        .collect()
}

fn write_exclusive_file(path: &Path, bytes: &[u8]) -> Result<(), ForensicEvidenceError> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    let mut file = opts.open(path).map_err(|err| {
        if err.kind() == std::io::ErrorKind::AlreadyExists {
            ForensicEvidenceError::EvidenceAlreadyExists(path.to_path_buf())
        } else {
            ForensicEvidenceError::Io {
                path: path.to_path_buf(),
                source: err,
            }
        }
    })?;
    file.write_all(bytes)
        .map_err(|source| ForensicEvidenceError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    file.sync_all()
        .map_err(|source| ForensicEvidenceError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    Ok(())
}

/// Write `raw_response_<timestamp_utc>_<nonce>.json` and
/// `normalized_evaluation_<timestamp_utc>_<nonce>.json` using the current UTC wall clock
/// and a freshly generated UUIDv4 nonce.
pub fn write_dual_timestamped_evidence(
    dir: &Path,
    raw: &RawWireCapture,
    normalized: &NormalizedEvaluationInput,
) -> Result<DualEvidenceReceipt, ForensicEvidenceError> {
    let nonce = uuid::Uuid::new_v4().simple().to_string();
    write_dual_timestamped_evidence_at(dir, Utc::now(), &nonce, raw, normalized)
}

/// Deterministic clock/nonce entry point for writing paired immutable raw + normalized
/// evidence files (`raw_response_<timestamp_utc>_<nonce>.json` and
/// `normalized_evaluation_<timestamp_utc>_<nonce>.json`).
///
/// Never overwrites an existing file (`create_new(true)`).
pub fn write_dual_timestamped_evidence_at(
    dir: &Path,
    timestamp: DateTime<Utc>,
    nonce: &str,
    raw: &RawWireCapture,
    normalized: &NormalizedEvaluationInput,
) -> Result<DualEvidenceReceipt, ForensicEvidenceError> {
    validate_nonce(nonce)?;

    if let Ok(meta) = std::fs::symlink_metadata(dir) {
        if meta.file_type().is_symlink() {
            return Err(ForensicEvidenceError::SymlinkDirectoryRefused(
                dir.to_path_buf(),
            ));
        }
    } else {
        std::fs::create_dir_all(dir).map_err(|source| ForensicEvidenceError::Io {
            path: dir.to_path_buf(),
            source,
        })?;
    }
    let dir_meta = std::fs::symlink_metadata(dir).map_err(|source| ForensicEvidenceError::Io {
        path: dir.to_path_buf(),
        source,
    })?;
    if dir_meta.file_type().is_symlink() {
        return Err(ForensicEvidenceError::SymlinkDirectoryRefused(
            dir.to_path_buf(),
        ));
    }

    let ts_slug = format_utc_timestamp_slug(timestamp);
    let ts_rfc3339 = timestamp.to_rfc3339();
    let raw_filename = format!("raw_response_{ts_slug}_{nonce}.json");
    let normalized_filename = format!("normalized_evaluation_{ts_slug}_{nonce}.json");

    let raw_path = dir.join(&raw_filename);
    let normalized_path = dir.join(&normalized_filename);

    // Pre-flight check so neither file is partially created when the sibling already exists.
    if std::fs::symlink_metadata(&raw_path).is_ok() {
        return Err(ForensicEvidenceError::EvidenceAlreadyExists(raw_path));
    }
    if std::fs::symlink_metadata(&normalized_path).is_ok() {
        return Err(ForensicEvidenceError::EvidenceAlreadyExists(
            normalized_path,
        ));
    }

    let wire_body_sha256 = sha256_hex(&raw.wire_body);
    let wire_body_utf8 = std::str::from_utf8(&raw.wire_body).ok().map(str::to_owned);
    let wire_body_base64 = base64::engine::general_purpose::STANDARD.encode(&raw.wire_body);

    let raw_record = RawWireEvidenceRecord {
        schema_version: RAW_EVIDENCE_SCHEMA_VERSION.to_string(),
        captured_at_utc: ts_rfc3339.clone(),
        timestamp_slug: ts_slug.clone(),
        nonce: nonce.to_string(),
        endpoint_label: raw.endpoint_label.clone(),
        model_id: raw.model_id.clone(),
        backend: raw.backend.clone(),
        http_status: raw.http_status,
        headers: scrub_evidence_headers(&raw.headers),
        wire_body_utf8,
        wire_body_base64,
        wire_body_byte_len: raw.wire_body.len(),
        wire_body_sha256: wire_body_sha256.clone(),
        raw_usage: raw.raw_usage.clone(),
    };

    let mut raw_bytes = serde_json::to_vec_pretty(&raw_record)?;
    raw_bytes.push(b'\n');
    let raw_file_sha256 = sha256_hex(&raw_bytes);

    let normalized_record = NormalizedEvaluationRecord {
        schema_version: NORMALIZED_EVIDENCE_SCHEMA_VERSION.to_string(),
        evaluated_at_utc: ts_rfc3339,
        timestamp_slug: ts_slug.clone(),
        nonce: nonce.to_string(),
        raw_evidence_filename: raw_filename,
        raw_evidence_file_sha256: raw_file_sha256.clone(),
        wire_body_sha256: wire_body_sha256.clone(),
        parsed_tool_calls: normalized.parsed_tool_calls.clone(),
        visible_content: normalized.visible_content.clone(),
        separated_reasoning: normalized.separated_reasoning.clone(),
        contract_verdict: normalized.contract_verdict,
        verdict_reasons: normalized.verdict_reasons.clone(),
        fixture_utf8_sha256: normalized.fixture_utf8_sha256.clone(),
    };

    let mut normalized_bytes = serde_json::to_vec_pretty(&normalized_record)?;
    normalized_bytes.push(b'\n');
    let normalized_file_sha256 = sha256_hex(&normalized_bytes);

    write_exclusive_file(&raw_path, &raw_bytes)?;
    if let Err(err) = write_exclusive_file(&normalized_path, &normalized_bytes) {
        let _ = std::fs::remove_file(&raw_path);
        return Err(err);
    }

    Ok(DualEvidenceReceipt {
        raw_path,
        normalized_path,
        timestamp_utc: ts_slug,
        nonce: nonce.to_string(),
        raw_file_sha256,
        normalized_file_sha256,
        wire_body_sha256,
    })
}

/// Cryptographically verify that `normalized_path` points to `raw_path`, that `raw_path`'s
/// on-disk SHA-256 matches `raw_evidence_file_sha256`, and that the decoded wire body bytes
/// inside `raw_path` hash to `wire_body_sha256`.
pub fn verify_dual_evidence_pair(
    raw_path: &Path,
    normalized_path: &Path,
) -> Result<(RawWireEvidenceRecord, NormalizedEvaluationRecord), ForensicEvidenceError> {
    let raw_file_bytes = std::fs::read(raw_path).map_err(|source| ForensicEvidenceError::Io {
        path: raw_path.to_path_buf(),
        source,
    })?;
    let norm_file_bytes =
        std::fs::read(normalized_path).map_err(|source| ForensicEvidenceError::Io {
            path: normalized_path.to_path_buf(),
            source,
        })?;

    let raw_record: RawWireEvidenceRecord = serde_json::from_slice(&raw_file_bytes)?;
    let norm_record: NormalizedEvaluationRecord = serde_json::from_slice(&norm_file_bytes)?;

    let actual_raw_file_sha = sha256_hex(&raw_file_bytes);
    if norm_record.raw_evidence_file_sha256 != actual_raw_file_sha {
        return Err(ForensicEvidenceError::IntegrityMismatch {
            field: "raw_evidence_file_sha256",
            expected: norm_record.raw_evidence_file_sha256,
            actual: actual_raw_file_sha,
        });
    }

    let actual_raw_name = raw_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_string();
    if norm_record.raw_evidence_filename != actual_raw_name {
        return Err(ForensicEvidenceError::IntegrityMismatch {
            field: "raw_evidence_filename",
            expected: norm_record.raw_evidence_filename,
            actual: actual_raw_name,
        });
    }

    let decoded_wire = base64::engine::general_purpose::STANDARD
        .decode(&raw_record.wire_body_base64)
        .map_err(|e| ForensicEvidenceError::IntegrityMismatch {
            field: "wire_body_base64",
            expected: "valid base64".to_string(),
            actual: e.to_string(),
        })?;
    let actual_wire_sha = sha256_hex(&decoded_wire);
    if raw_record.wire_body_sha256 != actual_wire_sha {
        return Err(ForensicEvidenceError::IntegrityMismatch {
            field: "raw_record.wire_body_sha256",
            expected: raw_record.wire_body_sha256,
            actual: actual_wire_sha,
        });
    }
    if norm_record.wire_body_sha256 != actual_wire_sha {
        return Err(ForensicEvidenceError::IntegrityMismatch {
            field: "norm_record.wire_body_sha256",
            expected: norm_record.wire_body_sha256,
            actual: actual_wire_sha,
        });
    }

    Ok((raw_record, norm_record))
}

/// Reference runtime identity for same-host timing comparisons (`P2.3`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReferenceRuntimeKind {
    BonsaiPrism,
    UpstreamInkling,
    SelfwareInProcess,
    Custom(String),
}

/// Measured phase timings (prefill, decode, optional post-tool round-trip) for one runtime.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PhaseTimingStats {
    pub prefill_ms: f64,
    pub decode_ms: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post_tool_ms: Option<f64>,
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
}

impl PhaseTimingStats {
    /// Validate that timings are finite, positive, and backed by non-zero token generation
    /// (rejecting CUDA HTTP 200 zero-token empties).
    pub fn validate_usable(&self) -> Result<(), String> {
        if self.completion_tokens == 0 {
            return Err("completion_tokens == 0 (unusable empty generation)".to_string());
        }
        if self.prompt_tokens == 0 {
            return Err("prompt_tokens == 0".to_string());
        }
        if !self.prefill_ms.is_finite() || self.prefill_ms <= 0.0 {
            return Err(format!(
                "prefill_ms must be finite and > 0, got {}",
                self.prefill_ms
            ));
        }
        if !self.decode_ms.is_finite() || self.decode_ms <= 0.0 {
            return Err(format!(
                "decode_ms must be finite and > 0, got {}",
                self.decode_ms
            ));
        }
        if let Some(pt) = self.post_tool_ms {
            if !pt.is_finite() || pt <= 0.0 {
                return Err(format!("post_tool_ms must be finite and > 0, got {pt}"));
            }
        }
        Ok(())
    }

    /// Measured prefill throughput in tokens/sec.
    pub fn prefill_tokens_per_sec(&self) -> Option<f64> {
        (self.prefill_ms.is_finite() && self.prefill_ms > 0.0)
            .then_some((self.prompt_tokens as f64) / (self.prefill_ms / 1000.0))
    }

    /// Measured decode throughput in tokens/sec.
    pub fn decode_tokens_per_sec(&self) -> Option<f64> {
        (self.decode_ms.is_finite() && self.decode_ms > 0.0 && self.completion_tokens > 0)
            .then_some((self.completion_tokens as f64) / (self.decode_ms / 1000.0))
    }
}

/// Compute a canonical `host_fingerprint` pinning OS, CPU, GPU, driver version, and RAM MiB.
pub fn compute_host_fingerprint(
    os: &str,
    cpu_model: &str,
    gpu_model: &str,
    driver_version: &str,
    total_ram_mib: u64,
) -> String {
    let canonical = format!(
        "os={}|cpu={}|gpu={}|driver={}|ram_mib={}",
        os.trim().to_ascii_lowercase(),
        cpu_model.trim().to_ascii_lowercase(),
        gpu_model.trim().to_ascii_lowercase(),
        driver_version.trim().to_ascii_lowercase(),
        total_ram_mib
    );
    format!("hostfp-{}", &sha256_hex(canonical.as_bytes())[..24])
}

/// Reference timing baselines for Bonsai Prism and upstream Inkling pinned to a specific host.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HostTimingBaseline {
    pub host_fingerprint: String,
    pub host_description: String,
    pub backend: String,
    pub model_id: String,
    pub recorded_at_utc: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bonsai_prism: Option<PhaseTimingStats>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_inkling: Option<PhaseTimingStats>,
}

/// Errors refusing invalid or cross-host timing regression comparisons.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TimingComparisonError {
    #[error("host_fingerprint must not be empty")]
    EmptyHostFingerprint,
    #[error(
        "refusing cross-host timing comparison: baseline host `{baseline_host_fingerprint}` != candidate host `{candidate_host_fingerprint}`"
    )]
    CrossHostComparisonRefused {
        baseline_host_fingerprint: String,
        candidate_host_fingerprint: String,
    },
    #[error(
        "refusing cross-backend timing comparison: baseline backend `{baseline_backend}` != candidate backend `{candidate_backend}`"
    )]
    BackendMismatch {
        baseline_backend: String,
        candidate_backend: String,
    },
    #[error("baseline contains neither Bonsai Prism nor upstream Inkling reference timings")]
    MissingReferenceRuntimes,
    #[error("unusable timing measurement ({role}): {reason}")]
    UnusableMeasurement { role: String, reason: String },
    #[error("max_allowed_slowdown_ratio must be finite and >= 1.0")]
    InvalidSlowdownThreshold,
}

/// Per-reference-runtime comparison delta and regression verdict.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuntimeDeltaSummary {
    pub reference_runtime: ReferenceRuntimeKind,
    pub prefill_ratio: f64,
    pub decode_ratio: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post_tool_ratio: Option<f64>,
    pub prefill_delta_ms: f64,
    pub decode_delta_ms: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post_tool_delta_ms: Option<f64>,
    pub regressed: bool,
}

/// Structured same-host comparison report against Bonsai Prism and upstream Inkling (`P2.3`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimingComparisonReport {
    pub host_fingerprint: String,
    pub backend: String,
    pub model_id: String,
    pub max_allowed_slowdown_ratio: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vs_bonsai_prism: Option<RuntimeDeltaSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vs_upstream_inkling: Option<RuntimeDeltaSummary>,
    pub overall_regressed: bool,
}

impl HostTimingBaseline {
    fn compare_one(
        reference_runtime: ReferenceRuntimeKind,
        reference: &PhaseTimingStats,
        candidate: &PhaseTimingStats,
        max_ratio: f64,
    ) -> Result<RuntimeDeltaSummary, TimingComparisonError> {
        reference.validate_usable().map_err(|reason| {
            TimingComparisonError::UnusableMeasurement {
                role: format!("reference:{reference_runtime:?}"),
                reason,
            }
        })?;
        let prefill_ratio = candidate.prefill_ms / reference.prefill_ms;
        let decode_ratio = candidate.decode_ms / reference.decode_ms;
        let (post_tool_ratio, post_tool_delta_ms) =
            match (candidate.post_tool_ms, reference.post_tool_ms) {
                (Some(c), Some(r)) => (Some(c / r), Some(c - r)),
                _ => (None, None),
            };
        let regressed = prefill_ratio > max_ratio
            || decode_ratio > max_ratio
            || post_tool_ratio.is_some_and(|r| r > max_ratio);

        Ok(RuntimeDeltaSummary {
            reference_runtime,
            prefill_ratio,
            decode_ratio,
            post_tool_ratio,
            prefill_delta_ms: candidate.prefill_ms - reference.prefill_ms,
            decode_delta_ms: candidate.decode_ms - reference.decode_ms,
            post_tool_delta_ms,
            regressed,
        })
    }

    /// Compare a candidate measurement against this host's Bonsai Prism and/or upstream
    /// Inkling baselines, strictly refusing cross-host, cross-backend, or 0-token claims.
    pub fn compare_candidate(
        &self,
        candidate_host_fingerprint: &str,
        candidate_backend: &str,
        candidate: &PhaseTimingStats,
        max_allowed_slowdown_ratio: f64,
    ) -> Result<TimingComparisonReport, TimingComparisonError> {
        let base_fp = self.host_fingerprint.trim();
        let cand_fp = candidate_host_fingerprint.trim();
        if base_fp.is_empty() || cand_fp.is_empty() {
            return Err(TimingComparisonError::EmptyHostFingerprint);
        }
        if base_fp != cand_fp {
            return Err(TimingComparisonError::CrossHostComparisonRefused {
                baseline_host_fingerprint: base_fp.to_string(),
                candidate_host_fingerprint: cand_fp.to_string(),
            });
        }

        let base_backend = self.backend.trim().to_ascii_lowercase();
        let cand_backend = candidate_backend.trim().to_ascii_lowercase();
        if base_backend != cand_backend {
            return Err(TimingComparisonError::BackendMismatch {
                baseline_backend: self.backend.trim().to_string(),
                candidate_backend: candidate_backend.trim().to_string(),
            });
        }

        if !max_allowed_slowdown_ratio.is_finite() || max_allowed_slowdown_ratio < 1.0 {
            return Err(TimingComparisonError::InvalidSlowdownThreshold);
        }

        if self.bonsai_prism.is_none() && self.upstream_inkling.is_none() {
            return Err(TimingComparisonError::MissingReferenceRuntimes);
        }

        candidate.validate_usable().map_err(|reason| {
            TimingComparisonError::UnusableMeasurement {
                role: "candidate".to_string(),
                reason,
            }
        })?;

        let vs_bonsai_prism = self
            .bonsai_prism
            .as_ref()
            .map(|r| {
                Self::compare_one(
                    ReferenceRuntimeKind::BonsaiPrism,
                    r,
                    candidate,
                    max_allowed_slowdown_ratio,
                )
            })
            .transpose()?;

        let vs_upstream_inkling = self
            .upstream_inkling
            .as_ref()
            .map(|r| {
                Self::compare_one(
                    ReferenceRuntimeKind::UpstreamInkling,
                    r,
                    candidate,
                    max_allowed_slowdown_ratio,
                )
            })
            .transpose()?;

        let overall_regressed = vs_bonsai_prism.as_ref().is_some_and(|s| s.regressed)
            || vs_upstream_inkling.as_ref().is_some_and(|s| s.regressed);

        Ok(TimingComparisonReport {
            host_fingerprint: base_fp.to_string(),
            backend: base_backend,
            model_id: self.model_id.clone(),
            max_allowed_slowdown_ratio,
            vs_bonsai_prism,
            vs_upstream_inkling,
            overall_regressed,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::types::ToolFunction;
    use chrono::TimeZone;

    #[test]
    fn verified_utf8_fixture_preserves_clean_unicode_and_hashes_exact_bytes() {
        let prompt =
            "Diagnose endpoint — Paris, France – café (“strict” UTF-8, 21 °C, light rain).\n";
        let fixture = VerifiedUtf8Fixture::from_bytes(prompt.as_bytes()).expect("clean UTF-8");
        assert_eq!(fixture.as_str(), prompt);
        assert_eq!(fixture.byte_len, prompt.len());
        assert_eq!(fixture.utf8_sha256, sha256_hex(prompt.as_bytes()));
        assert!(fixture.verify_matches_bytes(prompt.as_bytes()));
        assert!(!fixture.verify_matches_bytes(b"tampered"));

        let dir = tempfile::tempdir().unwrap();
        let file_path = dir.path().join("prompt.txt");
        std::fs::write(&file_path, prompt.as_bytes()).unwrap();
        let loaded = VerifiedUtf8Fixture::from_path(&file_path).unwrap();
        assert_eq!(loaded.utf8_sha256, fixture.utf8_sha256);
        assert_eq!(loaded.byte_len, fixture.byte_len);
    }

    #[test]
    fn verified_utf8_fixture_rejects_bom_invalid_utf8_and_powershell_mojibake() {
        // 1. UTF-8 BOM prefix (`EF BB BF`) and embedded `\u{FEFF}`:
        let mut with_bom = vec![0xEF, 0xBB, 0xBF];
        with_bom.extend_from_slice(b"Read README.md");
        assert_eq!(
            VerifiedUtf8Fixture::from_bytes(&with_bom),
            Err(FixtureEncodingError::Utf8BomDetected { byte_offset: 0 })
        );
        assert_eq!(
            VerifiedUtf8Fixture::from_str_checked("hello \u{feff}world"),
            Err(FixtureEncodingError::Utf8BomDetected { byte_offset: 6 })
        );

        // 2. Invalid raw UTF-8 byte sequence:
        let bad_bytes = &[b'o', b'k', 0xFF, 0xFE];
        assert!(matches!(
            VerifiedUtf8Fixture::from_bytes(bad_bytes),
            Err(FixtureEncodingError::InvalidUtf8 { valid_up_to: 2, .. })
        ));

        // 3. Classic CP437 / CP1252 / lossy replacement mojibake sequences:
        for (corrupted, expected_pattern, expected_glyph) in [
            ("endpoint ΓÇö status", "ΓÇö", "—"),
            ("range 10ΓÇô20", "ΓÇô", "–"),
            ("quote ΓÇ£okΓÇ¥", "ΓÇ£", "“"),
            ("close quote ΓÇ¥", "ΓÇ¥", "”"),
            ("dash â€” broken", "â€”", "—"),
            ("ndash â€“ broken", "â€“", "–"),
            ("apostrophe â€™s", "â€™", "’"),
            ("cafÃ©", "Ã©", "é"),
            ("lossy \u{fffd} char", "\u{fffd}", "<valid UTF-8 scalar>"),
        ] {
            let err = VerifiedUtf8Fixture::from_str_checked(corrupted)
                .expect_err(&format!("expected mojibake rejection for `{corrupted}`"));
            match err {
                FixtureEncodingError::MojibakeDetected {
                    pattern,
                    expected_glyph: glyph,
                    ..
                } => {
                    assert_eq!(pattern, expected_pattern);
                    assert_eq!(glyph, expected_glyph);
                }
                other => panic!("unexpected error variant for `{corrupted}`: {other:?}"),
            }
        }
    }

    #[test]
    fn dual_timestamped_evidence_writes_immutable_linked_files_and_refuses_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let ts = Utc.with_ymd_and_hms(2026, 12, 25, 18, 30, 45).unwrap();
        let wire_json =
            br#"{"id":"cmpl-1","choices":[{"message":{"role":"assistant","content":"<think>plan</think>391"}}],"usage":{"prompt_tokens":18,"completion_tokens":7,"total_tokens":25}}"#;

        let mut headers = BTreeMap::new();
        headers.insert("content-type".to_string(), "application/json".to_string());
        headers.insert(
            "authorization".to_string(),
            concat!("Bearer sk-", "live-ShouldNotPersistInEvidence123456").to_string(),
        );

        let raw = RawWireCapture {
            endpoint_label: "local-vulkan-8081".to_string(),
            model_id: "lfm3-slq".to_string(),
            backend: "vulkan".to_string(),
            http_status: 200,
            headers,
            wire_body: wire_json.to_vec(),
            raw_usage: Some(serde_json::json!({
                "prompt_tokens": 18,
                "completion_tokens": 7,
                "total_tokens": 25
            })),
        };

        let normalized = NormalizedEvaluationInput {
            parsed_tool_calls: vec![ToolCall {
                id: "call_1".to_string(),
                call_type: "function".to_string(),
                function: ToolFunction {
                    name: "file_read".to_string(),
                    arguments: r#"{"path":"README.md"}"#.to_string(),
                },
            }],
            visible_content: "391".to_string(),
            separated_reasoning: Some("plan".to_string()),
            contract_verdict: ContractVerdict::Pass,
            verdict_reasons: vec!["scalar extracted cleanly".to_string()],
            fixture_utf8_sha256: Some(sha256_hex(b"Reply with only 17 * 23.")),
        };

        let receipt =
            write_dual_timestamped_evidence_at(dir.path(), ts, "run01", &raw, &normalized)
                .expect("write dual evidence");

        assert!(receipt
            .raw_path
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("raw_response_20261225T183045_000Z_run01.json"));
        assert!(receipt
            .normalized_path
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("normalized_evaluation_20261225T183045_000Z_run01.json"));
        assert_ne!(receipt.raw_path, receipt.normalized_path);

        let (loaded_raw, loaded_norm) =
            verify_dual_evidence_pair(&receipt.raw_path, &receipt.normalized_path)
                .expect("pair integrity");
        assert_eq!(
            loaded_raw.wire_body_utf8.as_deref(),
            Some(std::str::from_utf8(wire_json).unwrap())
        );
        assert_eq!(loaded_raw.headers["authorization"], "[REDACTED]");
        assert_eq!(loaded_raw.headers["content-type"], "application/json");
        assert_eq!(loaded_norm.visible_content, "391");
        assert_eq!(loaded_norm.separated_reasoning.as_deref(), Some("plan"));
        assert_eq!(loaded_norm.contract_verdict, ContractVerdict::Pass);

        // Second write with identical timestamp + nonce MUST fail closed without clobbering!
        let err = write_dual_timestamped_evidence_at(dir.path(), ts, "run01", &raw, &normalized)
            .expect_err("must refuse overwrite");
        assert!(matches!(
            err,
            ForensicEvidenceError::EvidenceAlreadyExists(_)
        ));

        // Original files remain untouched and still verify.
        verify_dual_evidence_pair(&receipt.raw_path, &receipt.normalized_path)
            .expect("original files intact after refused overwrite");
    }

    #[test]
    fn same_host_timing_baseline_compares_bonsai_and_inkling_and_refuses_cross_host_or_zero_tokens()
    {
        let host_win = compute_host_fingerprint(
            "Windows 11 24H2",
            "AMD Ryzen 9 9950X",
            "NVIDIA GeForce RTX 5090",
            "572.16",
            65536,
        );
        let host_mac = compute_host_fingerprint(
            "macOS 15.3",
            "Apple M4 Max",
            "Apple M4 Max GPU",
            "Metal-3",
            131072,
        );
        assert_ne!(host_win, host_mac);

        let baseline = HostTimingBaseline {
            host_fingerprint: host_win.clone(),
            host_description: "Windows workstation".to_string(),
            backend: "vulkan".to_string(),
            model_id: "lfm3-slq-q4".to_string(),
            recorded_at_utc: "2026-12-25T18:00:00Z".to_string(),
            bonsai_prism: Some(PhaseTimingStats {
                prefill_ms: 120.0,
                decode_ms: 300.0,
                post_tool_ms: Some(150.0),
                prompt_tokens: 512,
                completion_tokens: 64,
            }),
            upstream_inkling: Some(PhaseTimingStats {
                prefill_ms: 110.0,
                decode_ms: 280.0,
                post_tool_ms: Some(140.0),
                prompt_tokens: 512,
                completion_tokens: 64,
            }),
        };

        let healthy_candidate = PhaseTimingStats {
            prefill_ms: 126.0,
            decode_ms: 315.0,
            post_tool_ms: Some(155.0),
            prompt_tokens: 512,
            completion_tokens: 64,
        };

        let report = baseline
            .compare_candidate(&host_win, "vulkan", &healthy_candidate, 1.20)
            .expect("same-host comparison");
        assert!(!report.overall_regressed);
        assert!(report.vs_bonsai_prism.as_ref().unwrap().decode_ratio < 1.10);
        assert!(report.vs_upstream_inkling.as_ref().unwrap().decode_ratio < 1.15);

        // Regressed candidate on same host is flagged accurately.
        let slow_candidate = PhaseTimingStats {
            prefill_ms: 130.0,
            decode_ms: 450.0,
            post_tool_ms: Some(160.0),
            prompt_tokens: 512,
            completion_tokens: 64,
        };
        let slow_report = baseline
            .compare_candidate(&host_win, "vulkan", &slow_candidate, 1.20)
            .expect("same-host slow comparison");
        assert!(slow_report.overall_regressed);
        assert!(slow_report.vs_bonsai_prism.unwrap().regressed);

        // Cross-host comparison is strictly refused!
        assert!(matches!(
            baseline.compare_candidate(&host_mac, "vulkan", &healthy_candidate, 1.20),
            Err(TimingComparisonError::CrossHostComparisonRefused { .. })
        ));

        // Cross-backend comparison is strictly refused!
        assert!(matches!(
            baseline.compare_candidate(&host_win, "cuda", &healthy_candidate, 1.20),
            Err(TimingComparisonError::BackendMismatch { .. })
        ));

        // CUDA 0-token completion is strictly refused as unusable!
        let cuda_zero_tok = PhaseTimingStats {
            prefill_ms: 25.0,
            decode_ms: 1.0,
            post_tool_ms: None,
            prompt_tokens: 512,
            completion_tokens: 0,
        };
        assert!(matches!(
            baseline.compare_candidate(&host_win, "vulkan", &cuda_zero_tok, 1.20),
            Err(TimingComparisonError::UnusableMeasurement { .. })
        ));
    }
}
