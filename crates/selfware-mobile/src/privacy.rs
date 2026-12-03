//! Sovereign Air-Gap Privacy Engine for `selfware-mobile`.
//!
//! Enforces strict zero-cloud egress by default (`PrivacyMode::SovereignDeviceOnly`),
//! tracks every blocked outbound attempt in [`PrivacyLedger`], verifies pinned SHA-256
//! HuggingFace model weights, and mirrors Selfware's SSRF / host-spoofing hardening
//! when optional private LAN pairing is explicitly enabled.

use std::fs::{self, OpenOptions};
use std::io::Read;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::path::Path;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use tracing::warn;

/// Network egress policy for the mobile runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrivacyMode {
    /// Strict air-gap default: zero cloud inference, zero remote Micro-App fetches,
    /// `cloud_bytes_sent` is strictly `0`. Only explicit user-initiated downloads of
    /// pinned SHA-256 HuggingFace model artifacts are permitted.
    #[default]
    #[serde(alias = "SovereignDeviceOnly")]
    SovereignDeviceOnly,
    /// Optional user-enabled mode allowing inference and pairing against verified
    /// RFC1918 / loopback / Tailscale `.ts.net` private LAN compute nodes only.
    /// Public cloud hosts and spoofed URLs remain strictly blocked.
    #[serde(alias = "AllowPrivateLanPairing")]
    AllowPrivateLanPairing,
}

impl PrivacyMode {
    /// Convert a C-ABI numeric discriminant into a [`PrivacyMode`].
    pub const fn from_ffi_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::SovereignDeviceOnly),
            1 => Some(Self::AllowPrivateLanPairing),
            _ => None,
        }
    }

    /// Convert this mode into its C-ABI numeric discriminant.
    pub const fn to_ffi_code(self) -> u8 {
        match self {
            Self::SovereignDeviceOnly => 0,
            Self::AllowPrivateLanPairing => 1,
        }
    }
}

/// Purpose of a requested outbound network operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EgressPurpose {
    /// Model inference request to an HTTP endpoint.
    Inference,
    /// Attempt to fetch a remote Micro-App bundle or UI definition (always forbidden).
    MicroAppFetch,
    /// Explicit user-initiated download of a pinned SHA-256 GGUF model from HuggingFace.
    VerifiedModelDownload,
    /// Pairing handshake or health probe against a user's private LAN Selfware node.
    LanPairing,
}

/// Physical control and privacy classification of an endpoint URL.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EndpointPrivacyTier {
    /// On-device loopback (`127.0.0.1`, `[::1]`, exact `localhost`).
    SovereignLoopback,
    /// Private LAN / Tailscale compute (RFC1918, CGNAT `100.64.0.0/10`, IPv6 ULA
    /// `fc00::/7`, `.local`, `.lan`, `.ts.net`).
    PrivateLanCompute,
    /// Official HuggingFace Hub (`huggingface.co`).
    HuggingFaceHub,
    /// Public cloud, untrusted host, tunnel, or malformed/spoofed URL.
    ExternalCloud,
}

/// Pinned mobile model artifact metadata verified by exact HTTPS URL and SHA-256 digest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PinnedModelArtifact {
    /// Canonical Selfware model identifier.
    pub model_id: &'static str,
    /// Quantization format (e.g., `UD-Q6_K_XL`, `IQ4_XS_RCO`).
    pub quant_format: &'static str,
    /// Exact pinned HTTPS download URL on `huggingface.co`.
    pub url: &'static str,
    /// Expected lowercase hex SHA-256 digest of the GGUF artifact.
    pub sha256: &'static str,
    /// Expected exact size in bytes.
    pub size_bytes: u64,
    /// Default KV-cache precision on mobile (`RotatedQ4_0`).
    pub kv_precision: &'static str,
}

/// Exact pinned HuggingFace model artifacts approved for explicit user download.
///
/// Digests and URLs mirror Selfware's verified boot model catalog (`src/boot/model.rs`).
pub const PINNED_MOBILE_MODELS: &[PinnedModelArtifact] = &[
    PinnedModelArtifact {
        model_id: "functiongemma-270m-it",
        quant_format: "UD-Q6_K_XL",
        url: "https://huggingface.co/unsloth/functiongemma-270m-it-GGUF/resolve/main/functiongemma-270m-it-UD-Q6_K_XL.gguf",
        sha256: "906f29fc5343b33a8d7d5ccd7433a82d8d3cefe61893825ca0e504c402add759",
        size_bytes: 286_162_144,
        kv_precision: "RotatedQ4_0",
    },
    PinnedModelArtifact {
        model_id: "lfm3-1.7b-gsq-1gb",
        quant_format: "IQ4_XS_RCO",
        url: "https://huggingface.co/kaitchup/LFM3-1.7B-GSQ-GGUF/resolve/main/LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf",
        sha256: "e606ed8376b95afc09553f424560fb33e47ca95ae0caaedb33073f9b2ad4129f",
        size_bytes: 999_984_736,
        kv_precision: "RotatedQ4_0",
    },
    PinnedModelArtifact {
        model_id: "lfm3-1.7b-gsq-slq",
        quant_format: "Q6_K_SLQ",
        url: "https://huggingface.co/kaitchup/LFM3-1.7B-GSQ-GGUF/resolve/main/LFM3-1.7B-GSQ-Q6_K_SLQ.gguf",
        sha256: "9541a534e5b88e0b9bd180b885b16bb1fd3e252e40a0c6aef95f858c1b2e9506",
        size_bytes: 1_587_721_664,
        kv_precision: "RotatedQ4_0",
    },
    PinnedModelArtifact {
        model_id: "ternary-bonsai-2.5-27b-ptq1",
        quant_format: "PTQ1_0",
        url: "https://huggingface.co/prism-ml/Ternary-Bonsai-2.5-27B-GGUF/resolve/main/Ternary-Bonsai-2.5-27B-PTQ1_0.gguf",
        sha256: "929560ec9d37cf3cadd4b00cc87b51c570082a628dd830b4692dc0b2ed18dbbe",
        size_bytes: 5_993_834_848,
        kv_precision: "RotatedQ4_0",
    },
];

/// Look up a pinned mobile model artifact by `model_id`.
pub fn find_pinned_model(model_id: &str) -> Option<&'static PinnedModelArtifact> {
    PINNED_MOBILE_MODELS.iter().find(|m| m.model_id == model_id)
}

/// Look up a pinned mobile model artifact by exact download URL.
pub fn find_pinned_model_by_url(url: &str) -> Option<&'static PinnedModelArtifact> {
    PINNED_MOBILE_MODELS.iter().find(|m| m.url == url)
}

/// Verification record for an on-device model shown in the Privacy Ledger UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifiedModelBadge {
    /// Canonical model identifier (e.g., `functiongemma-270m-it`, `lfm3-1.7b-gsq-1gb`).
    pub model_id: String,
    /// Quantization format (e.g., `UD-Q6_K_XL`, `IQ4_XS_RCO`).
    pub quant_format: String,
    /// Whether the local GGUF artifact passed cryptographic SHA-256 verification.
    pub sha256_verified: bool,
    /// Verified artifact size in bytes.
    pub size_bytes: u64,
    /// Active KV-cache precision (e.g., `RotatedQ4_0`).
    pub kv_precision: String,
}

/// Typed errors returned by the Sovereign Air-Gap Privacy Engine.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum PrivacyError {
    /// Outbound URL was syntactically invalid, used a disallowed scheme, or contained
    /// unsafe authority components (userinfo, percent-encoding, backslashes).
    #[error("air-gap blocked malformed or unsafe endpoint URL: {reason}")]
    MalformedOrUnsafeEndpoint {
        /// Human-readable reason the URL failed strict authority validation.
        reason: String,
    },
    /// Air-Gap Hard Lock (`SovereignDeviceOnly`) rejected an outbound inference,
    /// LAN pairing, or remote Micro-App fetch request.
    #[error("air-gap hard lock blocked {purpose:?} egress in SovereignDeviceOnly mode")]
    AirGapBlocked {
        /// The blocked egress purpose.
        purpose: EgressPurpose,
    },
    /// Remote Micro-App fetching is unconditionally forbidden (App Store 2.5.2 compliance).
    #[error("remote Micro-App fetch is permanently forbidden under all privacy modes")]
    MicroAppFetchForbidden,
    /// Model download URL was not an exact pinned HTTPS SHA-256 HuggingFace artifact.
    #[error("model download blocked: URL is not an exact pinned SHA-256 HuggingFace artifact")]
    UnpinnedModelDownload,
    /// Private LAN pairing mode rejected a public cloud or spoofed endpoint.
    #[error("private LAN pairing blocked non-LAN endpoint classified as {tier:?}")]
    PublicHostBlocked {
        /// The rejected classification tier.
        tier: EndpointPrivacyTier,
    },
    /// Attempted to record LAN egress while strictly air-gapped.
    #[error("cannot record LAN egress bytes while in SovereignDeviceOnly mode")]
    LanEgressDisabled,
    /// Model verification failed because the model ID is not in the pinned catalog.
    #[error("unknown pinned model id: {model_id}")]
    UnknownPinnedModel {
        /// Unrecognized model identifier.
        model_id: String,
    },
    /// Model verification failed due to byte size or SHA-256 mismatch.
    #[error("SHA-256 verification failed for {model_id}: expected {expected}, got {actual}")]
    ChecksumMismatch {
        /// Model identifier whose digest failed verification.
        model_id: String,
        /// Expected pinned SHA-256 digest.
        expected: String,
        /// Observed SHA-256 digest.
        actual: String,
    },
    /// Model verification failed to read the local artifact file.
    #[error("failed to read model artifact for {model_id}: {reason}")]
    ArtifactReadError {
        /// Model identifier being verified.
        model_id: String,
        /// Underlying I/O error description.
        reason: String,
    },
}

/// Auditable privacy state exposed to SwiftUI / Jetpack Compose and the C-ABI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrivacyLedger {
    /// Active privacy mode (`SovereignDeviceOnly` by default).
    pub privacy_mode: PrivacyMode,
    /// Total bytes transmitted to external cloud hosts (ALWAYS `0` in `SovereignDeviceOnly`).
    pub cloud_bytes_sent: u64,
    /// Total bytes transmitted to user-paired private LAN nodes.
    pub lan_bytes_sent: u64,
    /// Enforces on-device speech recognition / TTS only (`true` by default).
    pub on_device_voice_only: bool,
    /// Cryptographically verified on-device models registered on this device.
    pub verified_models: Vec<VerifiedModelBadge>,
    /// Cumulative count of outbound network requests blocked by the Air-Gap Hard Lock.
    pub egress_blocks: u64,
}

impl Default for PrivacyLedger {
    fn default() -> Self {
        Self::new(PrivacyMode::SovereignDeviceOnly)
    }
}

impl PrivacyLedger {
    /// Construct a new [`PrivacyLedger`] with zero cloud/LAN telemetry and
    /// `on_device_voice_only = true`.
    pub fn new(privacy_mode: PrivacyMode) -> Self {
        Self {
            privacy_mode,
            cloud_bytes_sent: 0,
            lan_bytes_sent: 0,
            on_device_voice_only: true,
            verified_models: Vec::new(),
            egress_blocks: 0,
        }
    }

    /// Returns `true` when operating in strict `SovereignDeviceOnly` mode with zero cloud egress.
    pub fn is_airgapped(&self) -> bool {
        self.privacy_mode == PrivacyMode::SovereignDeviceOnly && self.cloud_bytes_sent == 0
    }

    /// Update the active [`PrivacyMode`].
    pub fn set_privacy_mode(&mut self, mode: PrivacyMode) {
        self.privacy_mode = mode;
    }

    /// Register or update a [`VerifiedModelBadge`] in the ledger.
    pub fn register_verified_model(&mut self, badge: VerifiedModelBadge) {
        if let Some(existing) = self
            .verified_models
            .iter_mut()
            .find(|m| m.model_id == badge.model_id)
        {
            *existing = badge;
        } else {
            self.verified_models.push(badge);
        }
    }

    /// Record bytes transmitted to an authorized private LAN node.
    ///
    /// Fails closed in `SovereignDeviceOnly` mode and increments `egress_blocks`.
    pub fn record_lan_egress(&mut self, bytes: u64) -> Result<(), PrivacyError> {
        if self.privacy_mode != PrivacyMode::AllowPrivateLanPairing {
            self.egress_blocks = self.egress_blocks.saturating_add(1);
            return Err(PrivacyError::LanEgressDisabled);
        }
        self.lan_bytes_sent = self.lan_bytes_sent.saturating_add(bytes);
        Ok(())
    }

    /// Authorize or block an outbound network request against the Sovereign Air-Gap policy.
    ///
    /// Every denied request increments `self.egress_blocks` before returning a typed
    /// [`PrivacyError`].
    pub fn authorize_network_egress(
        &mut self,
        endpoint_url: &str,
        purpose: EgressPurpose,
    ) -> Result<(), PrivacyError> {
        let trimmed = endpoint_url.trim();
        let parsed = match parse_strict_http_url(trimmed) {
            Ok(p) => p,
            Err(reason) => {
                self.egress_blocks = self.egress_blocks.saturating_add(1);
                warn!(purpose = ?purpose, reason = %reason, "air-gap blocked malformed endpoint");
                return Err(PrivacyError::MalformedOrUnsafeEndpoint { reason });
            }
        };

        // Remote Micro-App fetching is unconditionally forbidden under every mode
        // (App Store Guideline 2.5.2 & zero remote-bundle execution policy).
        if purpose == EgressPurpose::MicroAppFetch {
            self.egress_blocks = self.egress_blocks.saturating_add(1);
            warn!("air-gap blocked forbidden MicroAppFetch egress");
            return Err(PrivacyError::MicroAppFetchForbidden);
        }

        if purpose == EgressPurpose::VerifiedModelDownload {
            if parsed.scheme == "https"
                && parsed.port.is_none()
                && parsed.tier == EndpointPrivacyTier::HuggingFaceHub
                && parsed.normalized_host == "huggingface.co"
                && !trimmed.contains('?')
                && !trimmed.contains('#')
                && !trimmed.contains("..")
                && find_pinned_model_by_url(trimmed).is_some()
            {
                return Ok(());
            }
            self.egress_blocks = self.egress_blocks.saturating_add(1);
            warn!("air-gap blocked unpinned or non-HTTPS model download");
            return Err(PrivacyError::UnpinnedModelDownload);
        }

        match self.privacy_mode {
            PrivacyMode::SovereignDeviceOnly => {
                self.egress_blocks = self.egress_blocks.saturating_add(1);
                warn!(purpose = ?purpose, "air-gap hard lock blocked outbound egress");
                Err(PrivacyError::AirGapBlocked { purpose })
            }
            PrivacyMode::AllowPrivateLanPairing => match parsed.tier {
                EndpointPrivacyTier::SovereignLoopback | EndpointPrivacyTier::PrivateLanCompute => {
                    Ok(())
                }
                other => {
                    self.egress_blocks = self.egress_blocks.saturating_add(1);
                    warn!(purpose = ?purpose, tier = ?other, "private LAN pairing blocked non-LAN host");
                    Err(PrivacyError::PublicHostBlocked { tier: other })
                }
            },
        }
    }
}

/// Cryptographically verify in-memory model bytes against a pinned SHA-256 artifact.
pub fn verify_model_artifact_bytes(
    model_id: &str,
    bytes: &[u8],
) -> Result<VerifiedModelBadge, PrivacyError> {
    let spec = find_pinned_model(model_id).ok_or_else(|| PrivacyError::UnknownPinnedModel {
        model_id: model_id.to_string(),
    })?;
    let actual = hex::encode(Sha256::digest(bytes));
    if actual != spec.sha256 || bytes.len() as u64 != spec.size_bytes {
        return Err(PrivacyError::ChecksumMismatch {
            model_id: model_id.to_string(),
            expected: spec.sha256.to_string(),
            actual,
        });
    }
    Ok(VerifiedModelBadge {
        model_id: spec.model_id.to_string(),
        quant_format: spec.quant_format.to_string(),
        sha256_verified: true,
        size_bytes: spec.size_bytes,
        kv_precision: spec.kv_precision.to_string(),
    })
}

/// Stream-verify a local GGUF model file against a pinned SHA-256 artifact without
/// loading the entire file into RAM.
///
/// Rejects symlinks and non-regular files (`O_NOFOLLOW` on Unix + `symlink_metadata`),
/// performs a fast byte-size check before streaming, and verifies the exact SHA-256 digest.
pub fn verify_model_file(model_id: &str, path: &Path) -> Result<VerifiedModelBadge, PrivacyError> {
    let spec = find_pinned_model(model_id).ok_or_else(|| PrivacyError::UnknownPinnedModel {
        model_id: model_id.to_string(),
    })?;

    let sym_meta = fs::symlink_metadata(path).map_err(|e| PrivacyError::ArtifactReadError {
        model_id: model_id.to_string(),
        reason: e.to_string(),
    })?;
    if !sym_meta.file_type().is_file() {
        return Err(PrivacyError::ArtifactReadError {
            model_id: model_id.to_string(),
            reason: "refusing to load symlinked or non-regular model artifact".to_string(),
        });
    }

    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW);
    }
    let mut file = opts
        .open(path)
        .map_err(|e| PrivacyError::ArtifactReadError {
            model_id: model_id.to_string(),
            reason: e.to_string(),
        })?;

    let meta = file
        .metadata()
        .map_err(|e| PrivacyError::ArtifactReadError {
            model_id: model_id.to_string(),
            reason: e.to_string(),
        })?;
    if !meta.file_type().is_file() {
        return Err(PrivacyError::ArtifactReadError {
            model_id: model_id.to_string(),
            reason: "refusing to load non-regular model artifact".to_string(),
        });
    }
    if meta.len() != spec.size_bytes {
        return Err(PrivacyError::ChecksumMismatch {
            model_id: model_id.to_string(),
            expected: format!("{} ({} bytes)", spec.sha256, spec.size_bytes),
            actual: format!("size mismatch ({} bytes)", meta.len()),
        });
    }

    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut total_bytes: u64 = 0;
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| PrivacyError::ArtifactReadError {
                model_id: model_id.to_string(),
                reason: e.to_string(),
            })?;
        if n == 0 {
            break;
        }
        total_bytes = total_bytes.saturating_add(n as u64);
        hasher.update(&buf[..n]);
    }
    let actual = hex::encode(hasher.finalize());
    if actual != spec.sha256 || total_bytes != spec.size_bytes {
        return Err(PrivacyError::ChecksumMismatch {
            model_id: model_id.to_string(),
            expected: spec.sha256.to_string(),
            actual,
        });
    }
    Ok(VerifiedModelBadge {
        model_id: spec.model_id.to_string(),
        quant_format: spec.quant_format.to_string(),
        sha256_verified: true,
        size_bytes: spec.size_bytes,
        kv_precision: spec.kv_precision.to_string(),
    })
}

/// Classify an endpoint URL by physical control and privacy tier, failing closed
/// to [`EndpointPrivacyTier::ExternalCloud`] on any malformed or spoofed URL.
pub fn classify_endpoint_privacy_tier(endpoint_url: &str) -> EndpointPrivacyTier {
    match parse_strict_http_url(endpoint_url.trim()) {
        Ok(parsed) => parsed.tier,
        Err(_) => EndpointPrivacyTier::ExternalCloud,
    }
}

#[derive(Debug, Clone)]
struct ParsedEndpoint {
    scheme: String,
    normalized_host: String,
    port: Option<u16>,
    tier: EndpointPrivacyTier,
}

fn is_private_or_cgnat_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, _, _] = ip.octets();
    a == 10
        || (a == 172 && (16..=31).contains(&b))
        || (a == 192 && b == 168)
        || (a == 100 && (64..=127).contains(&b))
}

fn domain_matches_registrable(host: &str, registrable: &str) -> bool {
    host == registrable
        || (host.len() > registrable.len()
            && host.ends_with(registrable)
            && host.as_bytes()[host.len() - registrable.len() - 1] == b'.')
}

fn domain_has_suffix_label(host: &str, suffix_with_dot: &str) -> bool {
    host.len() > suffix_with_dot.len() && host.ends_with(suffix_with_dot)
}

fn is_non_canonical_numeric_ip_label(label: &str) -> bool {
    if label.is_empty() {
        return false;
    }
    if label.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    if let Some(rest) = label.strip_prefix("0x") {
        return !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_hexdigit());
    }
    false
}

fn parse_strict_port(port_str: &str) -> Result<u16, String> {
    if port_str.is_empty() || !port_str.bytes().all(|b| b.is_ascii_digit()) {
        return Err("invalid port syntax".to_string());
    }
    let port = port_str
        .parse::<u16>()
        .map_err(|_| "port out of range".to_string())?;
    if port == 0 {
        return Err("port 0 is not allowed".to_string());
    }
    Ok(port)
}

fn parse_strict_http_url(raw: &str) -> Result<ParsedEndpoint, String> {
    if raw.is_empty() {
        return Err("empty URL".to_string());
    }
    if raw
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return Err("URL contains whitespace, control characters, or backslashes".to_string());
    }

    let Some((scheme_raw, remainder)) = raw.split_once("://") else {
        return Err("missing scheme separator".to_string());
    };
    let scheme = scheme_raw.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Err(format!("unsupported URL scheme '{scheme}'"));
    }

    let authority_end = remainder.find(['/', '?', '#']).unwrap_or(remainder.len());
    let authority = &remainder[..authority_end];
    if authority.is_empty() {
        return Err("empty URL authority".to_string());
    }
    if authority.contains('@') {
        return Err("embedded URL credentials/userinfo are forbidden".to_string());
    }
    if authority.contains('%') {
        return Err("percent-encoding in URL authority is forbidden".to_string());
    }

    // Bracketed IPv6 literal.
    if let Some(after_open) = authority.strip_prefix('[') {
        let Some((ip_str, rest)) = after_open.split_once(']') else {
            return Err("unclosed IPv6 literal bracket".to_string());
        };
        let port = if rest.is_empty() {
            None
        } else if let Some(port_str) = rest.strip_prefix(':') {
            Some(parse_strict_port(port_str)?)
        } else {
            return Err("unexpected trailing characters after IPv6 literal".to_string());
        };
        let ip = Ipv6Addr::from_str(ip_str).map_err(|_| "invalid IPv6 literal".to_string())?;
        let tier = if ip.is_loopback() {
            EndpointPrivacyTier::SovereignLoopback
        } else if let Some(v4) = ip.to_ipv4_mapped() {
            if v4.is_loopback() {
                EndpointPrivacyTier::SovereignLoopback
            } else if is_private_or_cgnat_ipv4(v4) {
                EndpointPrivacyTier::PrivateLanCompute
            } else {
                EndpointPrivacyTier::ExternalCloud
            }
        } else if (ip.segments()[0] & 0xfe00) == 0xfc00 {
            EndpointPrivacyTier::PrivateLanCompute
        } else {
            EndpointPrivacyTier::ExternalCloud
        };
        return Ok(ParsedEndpoint {
            scheme,
            normalized_host: format!("[{ip}]"),
            port,
            tier,
        });
    }

    if authority.contains('[') || authority.contains(']') {
        return Err("unexpected bracket in non-IPv6 authority".to_string());
    }

    let (host_raw, port) = if let Some((h, p)) = authority.split_once(':') {
        if p.contains(':') {
            return Err("unbracketed IPv6 or multiple colons in authority".to_string());
        }
        (h, Some(parse_strict_port(p)?))
    } else {
        (authority, None)
    };

    if host_raw.is_empty() {
        return Err("empty host".to_string());
    }

    // Strict canonical IPv4 literal check (rejects octal/hex/shortened IPv4).
    if let Ok(ipv4) = Ipv4Addr::from_str(host_raw) {
        let tier = if ipv4.is_loopback() {
            EndpointPrivacyTier::SovereignLoopback
        } else if is_private_or_cgnat_ipv4(ipv4) {
            EndpointPrivacyTier::PrivateLanCompute
        } else {
            EndpointPrivacyTier::ExternalCloud
        };
        return Ok(ParsedEndpoint {
            scheme,
            normalized_host: ipv4.to_string(),
            port,
            tier,
        });
    }

    // Validate DNS hostname strictly.
    let lowered = host_raw.to_ascii_lowercase();
    let host = lowered.strip_suffix('.').unwrap_or(&lowered);
    if host.is_empty() || host.len() > 253 {
        return Err("invalid DNS host length".to_string());
    }

    let labels: Vec<&str> = host.split('.').collect();
    for label in &labels {
        if label.is_empty()
            || label.len() > 63
            || label.starts_with('-')
            || label.ends_with('-')
            || !label
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err("invalid DNS label in host".to_string());
        }
    }

    // Reject non-canonical numeric/octal/hex IP obfuscations (e.g. `0x7f000001`,
    // `2130706433`, `0177.0.0.1`, `127.1`).
    if labels.iter().all(|l| is_non_canonical_numeric_ip_label(l)) {
        return Err("non-canonical numeric IP literal is forbidden".to_string());
    }

    let tier = if host == "localhost" {
        EndpointPrivacyTier::SovereignLoopback
    } else if domain_has_suffix_label(host, ".local")
        || domain_has_suffix_label(host, ".lan")
        || domain_has_suffix_label(host, ".ts.net")
    {
        EndpointPrivacyTier::PrivateLanCompute
    } else if domain_matches_registrable(host, "huggingface.co") {
        EndpointPrivacyTier::HuggingFaceHub
    } else {
        EndpointPrivacyTier::ExternalCloud
    };

    Ok(ParsedEndpoint {
        scheme,
        normalized_host: host.to_string(),
        port,
        tier,
    })
}
