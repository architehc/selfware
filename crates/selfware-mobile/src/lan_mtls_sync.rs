//! Zero-Cloud Private-LAN mTLS Device-to-Device Sync & Distributed Local Offload.
//!
//! Enforces strict zero-WAN (`wan_egress_bytes == 0`) sovereign device-to-device
//! synchronization (Phone <-> Mac <-> iPad) and local LAN hardware/AI offload over
//! pinned mutual TLS (`mTLS`) with post-quantum hybrid (`ML-KEM-768` + `X25519`)
//! session agreement.
//!
//! # Security Invariants
//! - **Explicit Opt-In & Strict IP Allowlist:** Only explicit RFC-1918 IPv4
//!   (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`) and explicit loopback
//!   (`127.0.0.0/8`, `::1`) are permitted when private LAN pairing is explicitly
//!   opted in.
//! - **Hard SSRF / Smuggling Deny:** Unconditionally blocks `169.254.0.0/16`
//!   (cloud IMDS), `fd00:ec2::254` (AWS IPv6 IMDS), IPv4-mapped IPv6 literals
//!   (unwrapped first to classify `::ffff:169.254.169.254`, `::ffff:203.0.113.x`,
//!   and `::ffff:8.8.8.8`, and rejected fail-closed), IPv6 link-local `fe80::/10`,
//!   RFC 5737 TEST-NET (`192.0.2.0/24`, `198.51.100.0/24`, `203.0.113.0/24`),
//!   CGNAT (`100.64.0.0/10`), multicast/broadcast, unspecified/reserved ranges,
//!   public WAN IPs, hostnames, and non-canonical IP obfuscations.
//! - **mTLS Pinning + PQ Hybrid + Replay Defense:** Constant-time SHA-256 leaf
//!   certificate fingerprint pinning, mandatory `ML-KEM-768` + `X25519` hybrid
//!   negotiation, per-peer capability scoping, and strictly monotonic nonces per
//!   `(peer_id, session_epoch)`.
//! - **`L3_BURNABLE` Non-Syncability:** [`RecordPrivacyTier::L3Burnable`] records
//!   are never eligible for LAN sync or offload (`sync_blocked_burnable = true`).
//! - **RTL-SDR RX-Only Lock:** [`LanOffloadWorkload::RtlSdrRxStreamOnly`] enforces
//!   `tx_allowed == false` and `24..=1766 MHz` unconditionally.

use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::pq_identity::{
    verify_pq_signature, ML_DSA_65_SIG_BYTES, ML_DSA_65_VK_BYTES, ML_KEM_768_CT_BYTES,
};

/// Domain context string bound into FIPS 204 `ML-DSA-65` hybrid handshake proofs.
pub const LAN_PQ_HYBRID_PROOF_CONTEXT: &str = "selfware-lan-mtls-v1:pq-hybrid-proof";

/// Default mTLS port for paired Selfware Private-LAN nodes.
pub const DEFAULT_LAN_MTLS_PORT: u16 = 8443;

/// Minimum allowed RTL-SDR receive frequency in MHz (`RF1` bound).
pub const RTL_SDR_MIN_FREQ_MHZ: u32 = 24;

/// Maximum allowed RTL-SDR receive frequency in MHz (`RF1` bound).
pub const RTL_SDR_MAX_FREQ_MHZ: u32 = 1_766;

/// Minimum supported RTL-SDR IQ sample rate in Hz.
pub const RTL_SDR_MIN_SAMPLE_RATE_HZ: u32 = 225_001;

/// Maximum supported RTL-SDR IQ sample rate in Hz.
pub const RTL_SDR_MAX_SAMPLE_RATE_HZ: u32 = 3_200_000;

/// Maximum allowed audio duration in seconds for LAN `WhisperLargeV3Turbo` offload.
pub const WHISPER_MAX_AUDIO_SECS: u32 = 3_600;

/// Minimum allowed context window tokens for LAN coder offload.
pub const CODER_MIN_CONTEXT_TOKENS: u32 = 128;

/// Maximum allowed context window tokens for LAN coder offload.
pub const CODER_MAX_CONTEXT_TOKENS: u32 = 131_072;

/// Maximum allowed output tokens for LAN coder offload.
pub const CODER_MAX_OUTPUT_TOKENS: u32 = 32_768;

/// Maximum allowed image tile count for LAN vision VLM offload.
pub const VLM_MAX_IMAGE_TILES: u8 = 16;

/// Untrusted sensor quarantine tag applied to decoded LAN RTL-SDR RF payloads (`EXP2`).
pub const UNTRUSTED_SENSOR_QUARANTINE_TAG: &str = "UNTRUSTED_SENSOR_PAYLOAD";

/// Untrusted audio quarantine tag applied to LAN speech transcripts.
pub const UNTRUSTED_AUDIO_QUARANTINE_TAG: &str = "UNTRUSTED_AUDIO_TRANSCRIPT";

/// Domain separator for empty Merkle roots.
const MERKLE_EMPTY_DOMAIN: &str = "selfware:merkle:empty:v1";

/// Domain separator prefix for Merkle leaf hashes.
const MERKLE_LEAF_DOMAIN: &str = "selfware:merkle:leaf:v1:";

/// Domain separator prefix for Merkle internal node hashes.
const MERKLE_NODE_DOMAIN: &str = "selfware:merkle:node:v1:";

/// Domain separator prefix for hybrid `ML-KEM-768 + X25519` session transcripts.
const HYBRID_SESSION_DOMAIN: &str = "selfware:lan-mtls:v1:ml-kem-768+x25519:";

/// Typed fail-closed errors returned by the Private-LAN mTLS sync and offload engine.
#[derive(Debug, Error, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum LanSyncError {
    /// Private LAN pairing is disabled (`PrivacyMode::SovereignDeviceOnly`).
    #[error("private LAN pairing is disabled; explicit user opt-in is required")]
    LanPairingDisabled,
    /// Host or URI input was empty.
    #[error("LAN peer host is empty")]
    EmptyHost,
    /// Endpoint URI, port, or IP literal was syntactically invalid or obfuscated.
    #[error("malformed LAN endpoint: {reason}")]
    MalformedEndpoint {
        /// Human-readable description of the syntax or smuggling rejection.
        reason: String,
    },
    /// Cleartext or unsupported transport scheme was requested.
    #[error(
        "insecure or unsupported transport scheme '{scheme}'; mtls:// or https:// is required"
    )]
    InsecureTransportScheme {
        /// Rejected lowercase transport scheme.
        scheme: String,
    },
    /// Cloud instance metadata / link-local IMDS range was blocked (`169.254.0.0/16`, `fd00:ec2::254`).
    #[error("cloud metadata / IMDS address '{host}' blocked ({range})")]
    CloudMetadataImdsBlocked {
        /// Rejected host literal.
        host: String,
        /// Blocked CIDR or IMDS classification.
        range: String,
    },
    /// IPv6 link-local range (`fe80::/10`) was blocked.
    #[error("IPv6 link-local address '{host}' (fe80::/10) is blocked")]
    Ipv6LinkLocalBlocked {
        /// Rejected host literal.
        host: String,
    },
    /// RFC 5737 documentation / TEST-NET range was blocked (`192.0.2.0/24`, `198.51.100.0/24`, `203.0.113.0/24`).
    #[error("RFC 5737 TEST-NET address '{host}' blocked ({range})")]
    Rfc5737TestNetBlocked {
        /// Rejected host literal.
        host: String,
        /// Specific TEST-NET CIDR block.
        range: String,
    },
    /// Carrier-Grade NAT (`100.64.0.0/10`) range was blocked.
    #[error("CGNAT address '{host}' (100.64.0.0/10) is blocked")]
    CgnatBlocked {
        /// Rejected host literal.
        host: String,
    },
    /// Multicast or broadcast address was blocked.
    #[error("multicast or broadcast address '{host}' is blocked")]
    MulticastOrBroadcastBlocked {
        /// Rejected host literal.
        host: String,
    },
    /// Unspecified, benchmark, reserved, or non-loopback special IPv6 prefix was blocked.
    #[error("unspecified or reserved address '{host}' blocked ({reason})")]
    UnspecifiedOrReservedBlocked {
        /// Rejected host literal.
        host: String,
        /// Specific reserved range explanation.
        reason: String,
    },
    /// IPv4-mapped IPv6 literal (`::ffff:x.x.x.x`) was rejected in favor of canonical IPv4.
    #[error(
        "IPv4-mapped IPv6 literal '{host}' (mapped {mapped_ipv4}) is blocked; use canonical IPv4"
    )]
    Ipv4MappedIpv6Blocked {
        /// Rejected IPv4-mapped IPv6 literal.
        host: String,
        /// Unwrapped IPv4 representation.
        mapped_ipv4: String,
    },
    /// Public WAN IP address or DNS hostname was blocked fail-closed.
    #[error("public WAN IP or hostname '{host}' is blocked fail-closed")]
    PublicWanOrHostnameBlocked {
        /// Rejected host or hostname.
        host: String,
    },
    /// SHA-256 certificate pin or key digest had invalid format or was all-zero.
    #[error("invalid SHA-256 hex digest: {reason}")]
    InvalidDigestFormat {
        /// Explanation of the format failure.
        reason: String,
    },
    /// Peer presented an X.509 certificate whose SHA-256 did not match its trust pin.
    #[error(
        "mTLS certificate pin mismatch for peer '{peer_id}' (expected {expected_prefix}..., got {presented_prefix}...)"
    )]
    CertPinMismatch {
        /// Target peer identifier.
        peer_id: String,
        /// Non-secret 8-char hex prefix of expected pin.
        expected_prefix: String,
        /// Non-secret 8-char hex prefix of presented pin.
        presented_prefix: String,
    },
    /// Peer attempted classical-only TLS when `ML-KEM-768` + `X25519` hybrid KEM is required.
    #[error("post-quantum hybrid ML-KEM-768 + X25519 key agreement required for peer '{peer_id}'")]
    PqHybridRequired {
        /// Target peer identifier.
        peer_id: String,
    },
    /// All-zero or weak cryptographic shared secret was supplied.
    #[error("weak or all-zero hybrid KEM shared secret rejected")]
    WeakSharedSecret,
    /// Peer trust pin does not authorize the requested capability scope.
    #[error("peer '{peer_id}' lacks required capability scope '{required:?}'")]
    CapabilityScopeDenied {
        /// Target peer identifier.
        peer_id: String,
        /// Capability scope required by the operation.
        required: LanCapabilityScope,
    },
    /// Peer trust pin configuration was invalid (e.g., empty peer ID or empty scope set).
    #[error("invalid peer trust pin configuration: {reason}")]
    InvalidTrustPin {
        /// Explanation of the invalid pin field.
        reason: String,
    },
    /// `L3_BURNABLE` record was refused for LAN sync or offload (`sync_blocked_burnable = true`).
    #[error("L3_BURNABLE record '{record_id}' is never eligible for LAN sync or offload (sync_blocked_burnable=true)")]
    BurnableRecordSyncRefused {
        /// Identifier of the burnable record or request.
        record_id: String,
    },
    /// Nonce was zero, duplicated, or regressed relative to the peer's replay watermark.
    #[error(
        "replay or out-of-order nonce rejected for peer '{peer_id}': received {received_nonce}, last accepted {last_nonce}"
    )]
    ReplayNonceRejected {
        /// Peer identifier.
        peer_id: String,
        /// Highest previously accepted monotonic nonce for this peer and epoch.
        last_nonce: u64,
        /// Rejected incoming nonce.
        received_nonce: u64,
    },
    /// Incoming session epoch did not match the pinned peer's active epoch.
    #[error(
        "session epoch mismatch for peer '{peer_id}': expected {expected_epoch}, received {received_epoch}"
    )]
    SessionEpochMismatch {
        /// Peer identifier.
        peer_id: String,
        /// Active session epoch pinned for the peer.
        expected_epoch: u64,
        /// Incoming envelope/request epoch.
        received_epoch: u64,
    },
    /// Envelope or request reported non-zero WAN egress bytes (`wan_egress_bytes != 0`).
    #[error("WAN cloud egress violation: wan_egress_bytes must be 0, got {wan_egress_bytes}")]
    WanEgressViolation {
        /// Reported non-zero WAN bytes.
        wan_egress_bytes: u64,
    },
    /// Computed SHA-256 Merkle root did not match the envelope header.
    #[error("Merkle root mismatch: expected '{expected}', computed '{computed}'")]
    MerkleRootMismatch {
        /// Claimed Merkle root in envelope.
        expected: String,
        /// Deterministically recomputed Merkle root.
        computed: String,
    },
    /// RTL-SDR LAN stream requested transmission (`tx_allowed == true`), violating `RF1`.
    #[error("RTL-SDR transmit forbidden: tx_allowed must be false unconditionally (RF1)")]
    RtlSdrTxForbidden,
    /// RTL-SDR center frequency fell outside the `24..=1766 MHz` RX hardware band.
    #[error("RTL-SDR center frequency {freq_mhz} MHz out of RX bounds (24..=1766 MHz)")]
    RtlSdrFrequencyOutOfBounds {
        /// Rejected center frequency in MHz.
        freq_mhz: u32,
    },
    /// Offload workload parameters failed validation.
    #[error("invalid LAN offload request: {reason}")]
    OffloadPayloadInvalid {
        /// Validation failure explanation.
        reason: String,
    },
}

/// Classification of an explicitly allowed Private-LAN IP address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LanAddrClass {
    /// Strict RFC-1918 private IPv4 (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`).
    Rfc1918Ipv4,
    /// Explicit IPv4 loopback (`127.0.0.0/8`).
    LoopbackIpv4,
    /// Explicit IPv6 loopback (`::1`).
    LoopbackIpv6,
}

/// Canonical, validated Private-LAN IP address proven safe against SSRF and WAN egress.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidatedLanAddr {
    /// Parsed canonical IP address.
    pub ip: IpAddr,
    /// Canonical string formatting (`192.168.1.42` or `::1`).
    pub canonical_host: String,
    /// Explicit allowlist class.
    pub class: LanAddrClass,
    /// `true` iff `ip` is strictly within RFC-1918 IPv4 space.
    pub is_rfc1918: bool,
    /// `true` iff `ip` is explicit loopback (`127.0.0.0/8` or `::1`).
    pub is_loopback: bool,
}

/// Least-privilege per-peer capability scopes granted at pairing time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LanCapabilityScope {
    /// Encrypted vault and Micro-App CRDT/Merkle delta sync (never `L3_BURNABLE`).
    VaultDeltaSync,
    /// Heavy local AI inference offload (`WhisperLargeV3Turbo`, `LfmCoderLan`, `VisionVlmLan`).
    LanModelOffload,
    /// Receive-only RTL-SDR IQ streaming (`24..=1766 MHz`, strictly `tx_allowed == false`).
    RtlSdrRxStream,
}

/// Privacy classification controlling whether a vault record may cross a pinned Private LAN.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordPrivacyTier {
    /// Non-sensitive workspace assets (style packs, layout templates).
    L0PublicWorkspace,
    /// Personal encrypted workspace data (`CANONICAL.md`, CRM deals, automations, notes, PQ receipts).
    L1PersonalEncrypted,
    /// Sensitive encrypted personal finance or saved clinical preparation records (pinned LAN only).
    L2SensitiveClinicalOrFinance,
    /// Ephemeral burnable records (`L3_BURNABLE`) — NEVER eligible for LAN sync or offload.
    #[serde(alias = "L3_BURNABLE")]
    L3Burnable,
}

impl RecordPrivacyTier {
    /// Returns `true` iff records of this tier may be included in pinned Private-LAN sync or offload.
    pub const fn is_lan_sync_eligible(self) -> bool {
        !matches!(self, Self::L3Burnable)
    }

    /// Canonical wire token used inside deterministic Merkle leaf hashing.
    pub const fn canonical_label(self) -> &'static str {
        match self {
            Self::L0PublicWorkspace => "L0_PUBLIC_WORKSPACE",
            Self::L1PersonalEncrypted => "L1_PERSONAL_ENCRYPTED",
            Self::L2SensitiveClinicalOrFinance => "L2_SENSITIVE_CLINICAL_OR_FINANCE",
            Self::L3Burnable => "L3_BURNABLE",
        }
    }
}

/// Kind of encrypted workspace artifact carried inside a [`SyncDeltaChunk`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncDeltaKind {
    /// Sovereign `CANONICAL.md` context document.
    CanonicalMarkdown,
    /// Encrypted CRM deal or contact record.
    CrmDealRecord,
    /// Permanent automation graph manifest (`AUTOMATION.json` / `PIPELINE.md`).
    AutomationGraph,
    /// Encrypted personal note or structured memo.
    PersonalNote,
    /// UI theme / visual style pack.
    StylePack,
    /// Post-quantum `ML-DSA-65` signed audit receipt.
    PqSignedReceipt,
}

impl SyncDeltaKind {
    /// Canonical wire token used inside deterministic Merkle leaf hashing.
    pub const fn canonical_label(self) -> &'static str {
        match self {
            Self::CanonicalMarkdown => "canonical_markdown",
            Self::CrmDealRecord => "crm_deal_record",
            Self::AutomationGraph => "automation_graph",
            Self::PersonalNote => "personal_note",
            Self::StylePack => "style_pack",
            Self::PqSignedReceipt => "pq_signed_receipt",
        }
    }
}

/// Validated mTLS Private-LAN peer endpoint bound strictly to RFC-1918 or loopback.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanPeerEndpoint {
    /// Transport scheme (`"mtls"` or `"https"`).
    pub scheme: String,
    /// Validated canonical private-LAN IP address.
    pub validated_addr: ValidatedLanAddr,
    /// Peer mTLS TCP port (`1..=65535`).
    pub port: u16,
    /// Human-readable device label (e.g., `"Mac Studio M3 Ultra"`).
    pub device_label: String,
}

impl LanPeerEndpoint {
    /// Constructs a validated `mtls://` peer endpoint after verifying opt-in and IP allowlist rules.
    pub fn new(
        host: &str,
        port: u16,
        device_label: impl Into<String>,
        pairing_opted_in: bool,
    ) -> Result<Self, LanSyncError> {
        if !pairing_opted_in {
            return Err(LanSyncError::LanPairingDisabled);
        }
        if port == 0 {
            return Err(LanSyncError::MalformedEndpoint {
                reason: "port must be in 1..=65535".to_string(),
            });
        }
        let label = device_label.into();
        if label.trim().is_empty() {
            return Err(LanSyncError::MalformedEndpoint {
                reason: "device_label must not be empty".to_string(),
            });
        }
        let validated_addr = validate_private_lan_ip(host)?;
        Ok(Self {
            scheme: "mtls".to_string(),
            validated_addr,
            port,
            device_label: label.trim().to_string(),
        })
    }

    /// Parses and validates a peer URI (`mtls://192.168.1.42:8443`, `https://[::1]:8443`, or bare IP:port).
    ///
    /// Validates the host IP before checking the transport scheme so cloud IMDS / SSRF attempts
    /// over `http://169.254.169.254/...` always surface their primary SSRF rejection cause.
    pub fn parse_uri(
        uri: &str,
        device_label: impl Into<String>,
        pairing_opted_in: bool,
    ) -> Result<Self, LanSyncError> {
        if !pairing_opted_in {
            return Err(LanSyncError::LanPairingDisabled);
        }
        let raw = uri.trim();
        if raw.is_empty() {
            return Err(LanSyncError::EmptyHost);
        }
        if contains_forbidden_control_or_bidi(raw) {
            return Err(LanSyncError::MalformedEndpoint {
                reason: "endpoint contains whitespace, control, invisible, or BiDi characters"
                    .to_string(),
            });
        }

        let (scheme, rest) = if let Some((s, r)) = raw.split_once("://") {
            let lower = s.to_ascii_lowercase();
            if lower.is_empty() {
                return Err(LanSyncError::MalformedEndpoint {
                    reason: "empty transport scheme before '://'".to_string(),
                });
            }
            (Some(lower), r)
        } else {
            (None, raw)
        };

        let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let authority = &rest[..authority_end];
        if authority.is_empty() {
            return Err(LanSyncError::EmptyHost);
        }
        if authority.contains('@') || authority.contains('\\') || authority.contains('%') {
            return Err(LanSyncError::MalformedEndpoint {
                reason:
                    "userinfo '@', backslash, or percent-encoding is forbidden in LAN authority"
                        .to_string(),
            });
        }

        let (host_part, port) = split_authority_host_port(authority)?;
        let validated_addr = validate_private_lan_ip(host_part)?;

        let normalized_scheme = match scheme.as_deref() {
            None => "mtls".to_string(),
            Some("mtls") => "mtls".to_string(),
            Some("https") => "https".to_string(),
            Some(other) => {
                return Err(LanSyncError::InsecureTransportScheme {
                    scheme: other.to_string(),
                });
            }
        };

        let label = device_label.into();
        if label.trim().is_empty() {
            return Err(LanSyncError::MalformedEndpoint {
                reason: "device_label must not be empty".to_string(),
            });
        }

        Ok(Self {
            scheme: normalized_scheme,
            validated_addr,
            port: port.unwrap_or(DEFAULT_LAN_MTLS_PORT),
            device_label: label.trim().to_string(),
        })
    }

    /// Formats the canonical mTLS URI (`mtls://192.168.1.42:8443` or `mtls://[::1]:8443`).
    pub fn canonical_uri(&self) -> String {
        match self.validated_addr.ip {
            IpAddr::V4(v4) => format!("{}://{}:{}", self.scheme, v4, self.port),
            IpAddr::V6(v6) => format!("{}://[{}]:{}", self.scheme, v6, self.port),
        }
    }
}

/// Validates that `host` is strictly an allowed Private-LAN IP literal:
/// explicit RFC-1918 IPv4 (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`) or
/// explicit loopback (`127.0.0.0/8`, `::1`).
///
/// Unwraps IPv4-mapped IPv6 (`::ffff:a.b.c.d`) and deprecated IPv4-compatible IPv6
/// (`::a.b.c.d`) first so cloud IMDS (`::ffff:169.254.169.254`), RFC 5737 TEST-NET
/// (`::ffff:203.0.113.x`), CGNAT, and WAN smuggling attempts are explicitly diagnosed
/// and rejected fail-closed.
pub fn validate_private_lan_ip(host: &str) -> Result<ValidatedLanAddr, LanSyncError> {
    let trimmed = host.trim();
    if trimmed.is_empty() {
        return Err(LanSyncError::EmptyHost);
    }
    if contains_forbidden_control_or_bidi(trimmed) {
        return Err(LanSyncError::MalformedEndpoint {
            reason: "host contains whitespace, control, invisible, or BiDi characters".to_string(),
        });
    }
    if trimmed.contains('@')
        || trimmed.contains('\\')
        || trimmed.contains('/')
        || trimmed.contains('?')
        || trimmed.contains('#')
    {
        return Err(LanSyncError::MalformedEndpoint {
            reason: "host contains forbidden URI delimiter or userinfo character".to_string(),
        });
    }

    let (unwrapped, was_bracketed) = if let Some(inner) = trimmed.strip_prefix('[') {
        let Some(content) = inner.strip_suffix(']') else {
            return Err(LanSyncError::MalformedEndpoint {
                reason: "unclosed IPv6 bracket in host".to_string(),
            });
        };
        if content.is_empty() {
            return Err(LanSyncError::EmptyHost);
        }
        (content, true)
    } else {
        if trimmed.contains('[') || trimmed.contains(']') {
            return Err(LanSyncError::MalformedEndpoint {
                reason: "unexpected bracket in host literal".to_string(),
            });
        }
        (trimmed, false)
    };

    // Detect IPv6 link-local with zone ID (e.g. `fe80::1%en0`) before generic `%` rejection.
    if let Some((before_zone, _zone)) = unwrapped.split_once('%') {
        if let Ok(v6) = Ipv6Addr::from_str(before_zone) {
            if is_ipv6_link_local(v6) {
                return Err(LanSyncError::Ipv6LinkLocalBlocked {
                    host: trimmed.to_string(),
                });
            }
        }
        return Err(LanSyncError::MalformedEndpoint {
            reason: "percent-encoding or IPv6 zone identifier is forbidden".to_string(),
        });
    }

    // Check IPv6 first.
    if let Ok(v6) = Ipv6Addr::from_str(unwrapped) {
        return classify_ipv6_addr(trimmed, v6);
    }

    if was_bracketed {
        return Err(LanSyncError::MalformedEndpoint {
            reason: "bracketed literal is only valid for IPv6 addresses".to_string(),
        });
    }

    // Check canonical decimal IPv4.
    if let Ok(v4) = Ipv4Addr::from_str(unwrapped) {
        return classify_ipv4_addr(trimmed, v4);
    }

    // Reject non-canonical octal, hex, decimal-integer, or shortened IPv4 obfuscation explicitly.
    if looks_like_obfuscated_numeric_ip(unwrapped) {
        return Err(LanSyncError::MalformedEndpoint {
            reason: format!(
                "non-canonical octal/hex/integer IP obfuscation '{trimmed}' is forbidden"
            ),
        });
    }

    // All DNS hostnames (public domains, `.local`, `.ts.net`, etc.) are rejected by the strict IP airlock.
    Err(LanSyncError::PublicWanOrHostnameBlocked {
        host: trimmed.to_string(),
    })
}

/// Classifies an IPv4 address against explicit hard-deny ranges and the strict RFC-1918 + loopback allowlist.
fn classify_ipv4_addr(original_host: &str, v4: Ipv4Addr) -> Result<ValidatedLanAddr, LanSyncError> {
    if let Some(err) = deny_reason_for_ipv4(original_host, v4, false) {
        return Err(err);
    }
    if is_strict_rfc1918_ipv4(v4) {
        return Ok(ValidatedLanAddr {
            ip: IpAddr::V4(v4),
            canonical_host: v4.to_string(),
            class: LanAddrClass::Rfc1918Ipv4,
            is_rfc1918: true,
            is_loopback: false,
        });
    }
    if is_strict_loopback_ipv4(v4) {
        return Ok(ValidatedLanAddr {
            ip: IpAddr::V4(v4),
            canonical_host: v4.to_string(),
            class: LanAddrClass::LoopbackIpv4,
            is_rfc1918: false,
            is_loopback: true,
        });
    }
    Err(LanSyncError::PublicWanOrHostnameBlocked {
        host: original_host.to_string(),
    })
}

/// Classifies an IPv6 address, unwrapping IPv4-mapped / IPv4-compatible forms first.
fn classify_ipv6_addr(original_host: &str, v6: Ipv6Addr) -> Result<ValidatedLanAddr, LanSyncError> {
    if v6 == Ipv6Addr::LOCALHOST {
        return Ok(ValidatedLanAddr {
            ip: IpAddr::V6(v6),
            canonical_host: "::1".to_string(),
            class: LanAddrClass::LoopbackIpv6,
            is_rfc1918: false,
            is_loopback: true,
        });
    }
    if v6.is_unspecified() {
        return Err(LanSyncError::UnspecifiedOrReservedBlocked {
            host: original_host.to_string(),
            reason: "unspecified IPv6 address (::)".to_string(),
        });
    }

    // 1. Unwrap IPv4-mapped IPv6 (`::ffff:a.b.c.d`) FIRST so IMDS/TEST-NET/CGNAT/WAN surface explicitly.
    if let Some(mapped_v4) = v6.to_ipv4_mapped() {
        if let Some(err) = deny_reason_for_ipv4(original_host, mapped_v4, true) {
            return Err(err);
        }
        // Reject even RFC-1918/loopback IPv4-mapped IPv6 literals to eliminate dual-stack parser differentials.
        return Err(LanSyncError::Ipv4MappedIpv6Blocked {
            host: original_host.to_string(),
            mapped_ipv4: mapped_v4.to_string(),
        });
    }

    // 2. Unwrap deprecated IPv4-compatible IPv6 (`::a.b.c.d`, segments[0..6] == 0, not `::` or `::1`).
    let segs = v6.segments();
    if segs[0] == 0 && segs[1] == 0 && segs[2] == 0 && segs[3] == 0 && segs[4] == 0 && segs[5] == 0
    {
        let octets = v6.octets();
        let compat_v4 = Ipv4Addr::new(octets[12], octets[13], octets[14], octets[15]);
        if let Some(err) = deny_reason_for_ipv4(original_host, compat_v4, true) {
            return Err(err);
        }
        return Err(LanSyncError::UnspecifiedOrReservedBlocked {
            host: original_host.to_string(),
            reason: "deprecated IPv4-compatible IPv6 address".to_string(),
        });
    }

    // 3. AWS IPv6 IMDS (`fd00:ec2::254`).
    if v6 == Ipv6Addr::new(0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254) {
        return Err(LanSyncError::CloudMetadataImdsBlocked {
            host: original_host.to_string(),
            range: "fd00:ec2::254 (AWS IPv6 IMDS)".to_string(),
        });
    }

    // 4. IPv6 Link-Local (`fe80::/10`).
    if is_ipv6_link_local(v6) {
        return Err(LanSyncError::Ipv6LinkLocalBlocked {
            host: original_host.to_string(),
        });
    }

    // 5. IPv6 Multicast (`ff00::/8`).
    if (segs[0] & 0xff00) == 0xff00 {
        return Err(LanSyncError::MulticastOrBroadcastBlocked {
            host: original_host.to_string(),
        });
    }

    // 6. NAT64 (`64:ff9b::/96`), 6to4 (`2002::/16`), Teredo (`2001:0000::/32`), ULA (`fc00::/7`), doc (`2001:db8::/32`).
    if segs[0] == 0x0064 && segs[1] == 0xff9b && segs[2..6] == [0, 0, 0, 0] {
        let octets = v6.octets();
        let embedded_v4 = Ipv4Addr::new(octets[12], octets[13], octets[14], octets[15]);
        if let Some(err) = deny_reason_for_ipv4(original_host, embedded_v4, true) {
            return Err(err);
        }
        return Err(LanSyncError::UnspecifiedOrReservedBlocked {
            host: original_host.to_string(),
            reason: "NAT64 prefix (64:ff9b::/96) is blocked".to_string(),
        });
    }
    if segs[0] == 0x2002 {
        return Err(LanSyncError::UnspecifiedOrReservedBlocked {
            host: original_host.to_string(),
            reason: "6to4 tunneling prefix (2002::/16) is blocked".to_string(),
        });
    }
    if segs[0] == 0x2001 && segs[1] == 0x0000 {
        return Err(LanSyncError::UnspecifiedOrReservedBlocked {
            host: original_host.to_string(),
            reason: "Teredo tunneling prefix (2001::/32) is blocked".to_string(),
        });
    }
    if segs[0] == 0x2001 && segs[1] == 0x0db8 {
        return Err(LanSyncError::UnspecifiedOrReservedBlocked {
            host: original_host.to_string(),
            reason: "RFC 3849 IPv6 documentation prefix (2001:db8::/32) is blocked".to_string(),
        });
    }
    if (segs[0] & 0xfe00) == 0xfc00 {
        return Err(LanSyncError::UnspecifiedOrReservedBlocked {
            host: original_host.to_string(),
            reason: "IPv6 ULA (fc00::/7) is not in the strict RFC-1918 + ::1 allowlist".to_string(),
        });
    }

    Err(LanSyncError::PublicWanOrHostnameBlocked {
        host: original_host.to_string(),
    })
}

/// Returns a structured deny error for any explicitly blocked IPv4 CIDR range, or `None` if not in a deny list.
fn deny_reason_for_ipv4(original_host: &str, v4: Ipv4Addr, via_v6: bool) -> Option<LanSyncError> {
    let [a, b, c, _] = v4.octets();
    let suffix = if via_v6 {
        " (via IPv4-embedded IPv6)"
    } else {
        ""
    };

    // Cloud IMDS / IPv4 link-local (169.254.0.0/16).
    if a == 169 && b == 254 {
        return Some(LanSyncError::CloudMetadataImdsBlocked {
            host: original_host.to_string(),
            range: format!("169.254.0.0/16{suffix}"),
        });
    }
    // RFC 5737 TEST-NET-1 / TEST-NET-2 / TEST-NET-3.
    if a == 192 && b == 0 && c == 2 {
        return Some(LanSyncError::Rfc5737TestNetBlocked {
            host: original_host.to_string(),
            range: format!("192.0.2.0/24 (TEST-NET-1){suffix}"),
        });
    }
    if a == 198 && b == 51 && c == 100 {
        return Some(LanSyncError::Rfc5737TestNetBlocked {
            host: original_host.to_string(),
            range: format!("198.51.100.0/24 (TEST-NET-2){suffix}"),
        });
    }
    if a == 203 && b == 0 && c == 113 {
        return Some(LanSyncError::Rfc5737TestNetBlocked {
            host: original_host.to_string(),
            range: format!("203.0.113.0/24 (TEST-NET-3){suffix}"),
        });
    }
    // CGNAT / Shared Address Space (100.64.0.0/10 — includes Alibaba IMDS 100.100.100.200).
    if a == 100 && (64..=127).contains(&b) {
        return Some(LanSyncError::CgnatBlocked {
            host: original_host.to_string(),
        });
    }
    // Multicast (224.0.0.0/4) and limited broadcast (255.255.255.255).
    if (224..=239).contains(&a) || v4 == Ipv4Addr::BROADCAST {
        return Some(LanSyncError::MulticastOrBroadcastBlocked {
            host: original_host.to_string(),
        });
    }
    // Unspecified (0.0.0.0/8).
    if a == 0 {
        return Some(LanSyncError::UnspecifiedOrReservedBlocked {
            host: original_host.to_string(),
            reason: format!("unspecified IPv4 range 0.0.0.0/8{suffix}"),
        });
    }
    // IETF protocol assignments (192.0.0.0/24).
    if a == 192 && b == 0 && c == 0 {
        return Some(LanSyncError::UnspecifiedOrReservedBlocked {
            host: original_host.to_string(),
            reason: format!("IETF protocol assignment range 192.0.0.0/24{suffix}"),
        });
    }
    // Benchmarking (198.18.0.0/15).
    if a == 198 && (18..=19).contains(&b) {
        return Some(LanSyncError::UnspecifiedOrReservedBlocked {
            host: original_host.to_string(),
            reason: format!("RFC 2544 benchmarking range 198.18.0.0/15{suffix}"),
        });
    }
    // Future / Class E reserved (240.0.0.0/4).
    if a >= 240 {
        return Some(LanSyncError::UnspecifiedOrReservedBlocked {
            host: original_host.to_string(),
            reason: format!("reserved Class E range 240.0.0.0/4{suffix}"),
        });
    }
    // If embedded in IPv6 and not RFC-1918/loopback, classify as public WAN directly.
    if via_v6 && !is_strict_rfc1918_ipv4(v4) && !is_strict_loopback_ipv4(v4) {
        return Some(LanSyncError::PublicWanOrHostnameBlocked {
            host: original_host.to_string(),
        });
    }
    None
}

/// Returns `true` strictly for RFC-1918 IPv4 (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`).
const fn is_strict_rfc1918_ipv4(v4: Ipv4Addr) -> bool {
    let [a, b, _, _] = v4.octets();
    a == 10 || (a == 172 && b >= 16 && b <= 31) || (a == 192 && b == 168)
}

/// Returns `true` strictly for IPv4 loopback (`127.0.0.0/8`).
const fn is_strict_loopback_ipv4(v4: Ipv4Addr) -> bool {
    v4.octets()[0] == 127
}

/// Returns `true` for IPv6 link-local (`fe80::/10`).
const fn is_ipv6_link_local(v6: Ipv6Addr) -> bool {
    (v6.segments()[0] & 0xffc0) == 0xfe80
}

/// Detects whitespace, ASCII controls, zero-width characters, or Unicode BiDi override scalars.
fn contains_forbidden_control_or_bidi(s: &str) -> bool {
    s.chars().any(|ch| {
        let cp = ch as u32;
        ch.is_control()
            || ch.is_whitespace()
            || matches!(
                cp,
                0x00AD
                    | 0x200B..=0x200F
                    | 0x202A..=0x202E
                    | 0x2066..=0x2069
                    | 0xFE00..=0xFE0F
                    | 0xFEFF
                    | 0xE0000..=0xE007F
            )
    })
}

/// Detects octal, hex, integer, or shortened numeric IPv4 forms (`012.0.0.1`, `0xa9fea9fe`, `2852039166`).
fn looks_like_obfuscated_numeric_ip(host: &str) -> bool {
    let lower = host.to_ascii_lowercase();
    if lower.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    if let Some(hex_body) = lower.strip_prefix("0x") {
        if !hex_body.is_empty() && hex_body.bytes().all(|b| b.is_ascii_hexdigit()) {
            return true;
        }
    }
    let parts: Vec<&str> = lower.split('.').collect();
    (2..=4).contains(&parts.len())
        && parts.iter().all(|part| {
            !part.is_empty()
                && (part.bytes().all(|b| b.is_ascii_digit())
                    || part
                        .strip_prefix("0x")
                        .is_some_and(|h| !h.is_empty() && h.bytes().all(|b| b.is_ascii_hexdigit())))
        })
}

/// Splits an authority string into `(host_or_bracketed_ipv6, Option<port>)`.
fn split_authority_host_port(authority: &str) -> Result<(&str, Option<u16>), LanSyncError> {
    if authority.starts_with('[') {
        let Some(close_idx) = authority.find(']') else {
            return Err(LanSyncError::MalformedEndpoint {
                reason: "unclosed IPv6 bracket in URI authority".to_string(),
            });
        };
        let host_with_brackets = &authority[..=close_idx];
        let tail = &authority[close_idx + 1..];
        if tail.is_empty() {
            return Ok((host_with_brackets, None));
        }
        let Some(port_str) = tail.strip_prefix(':') else {
            return Err(LanSyncError::MalformedEndpoint {
                reason: "unexpected trailing characters after bracketed IPv6".to_string(),
            });
        };
        return Ok((host_with_brackets, Some(parse_strict_port(port_str)?)));
    }

    let colon_count = authority.bytes().filter(|&b| b == b':').count();
    if colon_count == 0 {
        return Ok((authority, None));
    }
    if colon_count == 1 {
        let Some((host, port_str)) = authority.split_once(':') else {
            return Err(LanSyncError::MalformedEndpoint {
                reason: "malformed host:port authority".to_string(),
            });
        };
        return Ok((host, Some(parse_strict_port(port_str)?)));
    }
    // Unbracketed IPv6 literal (no port possible).
    Ok((authority, None))
}

/// Parses a strict base-10 TCP port in `1..=65535`.
fn parse_strict_port(port_str: &str) -> Result<u16, LanSyncError> {
    if port_str.is_empty() || !port_str.bytes().all(|b| b.is_ascii_digit()) {
        return Err(LanSyncError::MalformedEndpoint {
            reason: format!("invalid port '{port_str}'"),
        });
    }
    let port = port_str
        .parse::<u16>()
        .map_err(|_| LanSyncError::MalformedEndpoint {
            reason: format!("port '{port_str}' out of range 1..=65535"),
        })?;
    if port == 0 {
        return Err(LanSyncError::MalformedEndpoint {
            reason: "port 0 is forbidden".to_string(),
        });
    }
    Ok(port)
}

/// Validates and normalizes a 64-hex-char SHA-256 digest (rejecting malformed or all-zero digests).
fn normalize_sha256_hex(raw: &str, reject_all_zero: bool) -> Result<String, LanSyncError> {
    let normalized = raw.trim().to_ascii_lowercase();
    if normalized.len() != 64 || !normalized.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(LanSyncError::InvalidDigestFormat {
            reason: "expected exactly 64 hexadecimal characters (32-byte SHA-256)".to_string(),
        });
    }
    if reject_all_zero && normalized.bytes().all(|b| b == b'0') {
        return Err(LanSyncError::InvalidDigestFormat {
            reason: "all-zero SHA-256 fingerprint pin is forbidden".to_string(),
        });
    }
    Ok(normalized)
}

/// Constant-time equality over equal-length byte slices.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Cryptographic proof material for NIST FIPS 203 `ML-KEM-768` + `X25519` hybrid key agreement
/// authenticated by a NIST FIPS 204 `ML-DSA-65` transcript signature.
#[derive(Debug, Clone, Copy)]
pub struct LanPqHybridProof<'a> {
    /// Raw DER-encoded leaf X.509 certificate of the local node (hashed with SHA-256 into the transcript).
    pub local_cert_der: &'a [u8],
    /// Raw 1088-byte `ML-KEM-768` ciphertext exchanged during the hybrid handshake.
    pub ml_kem_768_ciphertext: &'a [u8],
    /// Non-zero 32-byte `ML-KEM-768` shared secret.
    pub ml_kem_768_shared_secret: &'a [u8; 32],
    /// Non-zero 32-byte `X25519` ECDH shared secret.
    pub x25519_shared_secret: &'a [u8; 32],
    /// Transcript-bound hybrid session ID derived by [`LanPeerTrustPin::derive_hybrid_session_id`].
    pub session_id_sha256: &'a str,
    /// Raw 1952-byte `ML-DSA-65` verifying key of the remote peer.
    pub peer_ml_dsa_65_verifying_key: &'a [u8],
    /// Raw 3309-byte `ML-DSA-65` signature over [`build_pq_hybrid_transcript_challenge`].
    pub peer_ml_dsa_65_signature: &'a [u8],
}

/// Cryptographic proof material for verifying a peer's mTLS leaf certificate and optional PQ hybrid exchange.
#[derive(Debug, Clone, Copy)]
pub struct LanHandshakeProof<'a> {
    /// Raw DER-encoded leaf X.509 certificate presented by the remote peer (hashed via SHA-256).
    pub presented_cert_der: &'a [u8],
    /// Optional cryptographic `ML-KEM-768 + X25519 + ML-DSA-65` hybrid handshake proof.
    pub pq_hybrid_proof: Option<LanPqHybridProof<'a>>,
}

/// Computes the deterministic 32-byte transcript challenge signed with `ML-DSA-65` during a PQ hybrid LAN handshake.
pub fn build_pq_hybrid_transcript_challenge(
    peer_id: &str,
    session_epoch: u64,
    session_id_sha256: &str,
    ml_kem_768_ciphertext: &[u8],
) -> [u8; 32] {
    let ct_digest = Sha256::digest(ml_kem_768_ciphertext);
    let mut hasher = Sha256::new();
    hasher.update(b"selfware:lan-mtls:v1:pq-hybrid-challenge:");
    hasher.update(peer_id.as_bytes());
    hasher.update(b":");
    hasher.update(session_epoch.to_be_bytes());
    hasher.update(b":");
    hasher.update(session_id_sha256.trim().to_ascii_lowercase().as_bytes());
    hasher.update(b":");
    hasher.update(ct_digest);
    let digest = hasher.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

/// Result of a verified mTLS + PQ hybrid handshake against a [`LanPeerTrustPin`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandshakeVerification {
    /// Verified peer identifier.
    pub peer_id: String,
    /// Active pinned session epoch.
    pub session_epoch: u64,
    /// `true` iff the peer's leaf certificate SHA-256 matched the stored pin in constant time.
    pub cert_pin_verified: bool,
    /// `true` iff `ML-KEM-768` + `X25519` hybrid key agreement was negotiated.
    pub pq_hybrid_verified: bool,
    /// Capability scope authorized by this verification.
    pub authorized_scope: LanCapabilityScope,
}

/// Locally pinned cryptographic trust anchor for a single paired Private-LAN peer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanPeerTrustPin {
    /// Stable sovereign identifier of the paired peer (e.g. `"mac-studio-home"`).
    pub peer_id: String,
    /// Human-readable device name shown in the pairing list.
    pub device_name: String,
    /// Pinned lowercase 64-hex-char SHA-256 fingerprint of the peer's mTLS X.509 certificate.
    pub cert_sha256_pin: String,
    /// Whether NIST FIPS 203 `ML-KEM-768` + `X25519` hybrid session agreement is mandatory.
    pub pq_hybrid_kem_required: bool,
    /// Optional pinned lowercase 64-hex-char SHA-256 of the peer's `ML-DSA-65` verifying key.
    pub pq_dsa_verifying_key_sha256: Option<String>,
    /// Explicit least-privilege capability scopes granted to this peer.
    pub allowed_scopes: BTreeSet<LanCapabilityScope>,
    /// Unix timestamp (seconds) when pairing was confirmed via QR + SAS.
    pub paired_at_unix_secs: u64,
    /// Active monotonic session epoch (`>= 1`, incremented on key rotation).
    pub session_epoch: u64,
}

impl LanPeerTrustPin {
    /// Creates a validated [`LanPeerTrustPin`] enforcing non-zero SHA-256 pinning and non-empty scopes.
    pub fn new(
        peer_id: impl Into<String>,
        device_name: impl Into<String>,
        cert_sha256_pin: &str,
        pq_hybrid_kem_required: bool,
        allowed_scopes: impl IntoIterator<Item = LanCapabilityScope>,
        paired_at_unix_secs: u64,
        session_epoch: u64,
    ) -> Result<Self, LanSyncError> {
        let peer_id = peer_id.into().trim().to_string();
        if peer_id.is_empty() {
            return Err(LanSyncError::InvalidTrustPin {
                reason: "peer_id must not be empty".to_string(),
            });
        }
        let device_name = device_name.into().trim().to_string();
        if device_name.is_empty() {
            return Err(LanSyncError::InvalidTrustPin {
                reason: "device_name must not be empty".to_string(),
            });
        }
        if session_epoch == 0 {
            return Err(LanSyncError::InvalidTrustPin {
                reason: "session_epoch must be >= 1".to_string(),
            });
        }
        let normalized_pin = normalize_sha256_hex(cert_sha256_pin, true)?;
        let scopes: BTreeSet<LanCapabilityScope> = allowed_scopes.into_iter().collect();
        if scopes.is_empty() {
            return Err(LanSyncError::InvalidTrustPin {
                reason: "allowed_scopes must contain at least one explicit capability".to_string(),
            });
        }
        Ok(Self {
            peer_id,
            device_name,
            cert_sha256_pin: normalized_pin,
            pq_hybrid_kem_required,
            pq_dsa_verifying_key_sha256: None,
            allowed_scopes: scopes,
            paired_at_unix_secs,
            session_epoch,
        })
    }

    /// Attaches a validated `ML-DSA-65` verifying-key SHA-256 fingerprint to this peer pin.
    pub fn with_pq_dsa_verifying_key_sha256(
        mut self,
        dsa_vk_sha256: &str,
    ) -> Result<Self, LanSyncError> {
        self.pq_dsa_verifying_key_sha256 = Some(normalize_sha256_hex(dsa_vk_sha256, true)?);
        Ok(self)
    }

    /// Legacy caller-boolean handshake check.
    ///
    /// Per `AGENTS.md` Rule 3 (honest status over optimistic success), caller-supplied booleans
    /// and pre-hashed strings without raw certificate DER bytes and PQ cryptographic proof NEVER
    /// produce `cert_pin_verified: true` or `pq_hybrid_verified: true`. When
    /// `self.pq_hybrid_kem_required` is `true`, this unverified path fails closed with
    /// [`LanSyncError::PqHybridRequired`]; use [`Self::verify_handshake_with_proof`] to supply
    /// actual X.509 DER and `ML-KEM-768` + `ML-DSA-65` proof material.
    pub fn verify_handshake(
        &self,
        presented_cert_sha256: &str,
        _pq_hybrid_negotiated: bool,
        required_scope: LanCapabilityScope,
    ) -> Result<HandshakeVerification, LanSyncError> {
        let expected_pin = normalize_sha256_hex(&self.cert_sha256_pin, true)?;
        let presented_pin = normalize_sha256_hex(presented_cert_sha256, true)?;

        if !constant_time_eq(expected_pin.as_bytes(), presented_pin.as_bytes()) {
            return Err(LanSyncError::CertPinMismatch {
                peer_id: self.peer_id.clone(),
                expected_prefix: expected_pin[..8].to_string(),
                presented_prefix: presented_pin[..8].to_string(),
            });
        }
        if self.pq_hybrid_kem_required {
            return Err(LanSyncError::PqHybridRequired {
                peer_id: self.peer_id.clone(),
            });
        }
        if !self.allowed_scopes.contains(&required_scope) {
            return Err(LanSyncError::CapabilityScopeDenied {
                peer_id: self.peer_id.clone(),
                required: required_scope,
            });
        }

        Ok(HandshakeVerification {
            peer_id: self.peer_id.clone(),
            session_epoch: self.session_epoch,
            cert_pin_verified: false,
            pq_hybrid_verified: false,
            authorized_scope: required_scope,
        })
    }

    /// Cryptographically verifies a peer's raw DER mTLS leaf certificate against `self.cert_sha256_pin`,
    /// verifies the `ML-KEM-768 + X25519` transcript digest and `ML-DSA-65` signature when present
    /// (or mandatory under `self.pq_hybrid_kem_required`), and enforces `required_scope`.
    pub fn verify_handshake_with_proof(
        &self,
        proof: &LanHandshakeProof<'_>,
        required_scope: LanCapabilityScope,
    ) -> Result<HandshakeVerification, LanSyncError> {
        let expected_pin = normalize_sha256_hex(&self.cert_sha256_pin, true)?;
        if proof.presented_cert_der.is_empty() {
            return Err(LanSyncError::InvalidDigestFormat {
                reason: "presented_cert_der must not be empty".to_string(),
            });
        }
        let presented_pin = hex::encode(Sha256::digest(proof.presented_cert_der));
        if !constant_time_eq(expected_pin.as_bytes(), presented_pin.as_bytes()) {
            return Err(LanSyncError::CertPinMismatch {
                peer_id: self.peer_id.clone(),
                expected_prefix: expected_pin[..8].to_string(),
                presented_prefix: presented_pin[..8].to_string(),
            });
        }

        let pq_hybrid_verified = if let Some(pq) = &proof.pq_hybrid_proof {
            if pq.local_cert_der.is_empty()
                || pq.ml_kem_768_ciphertext.len() != ML_KEM_768_CT_BYTES
                || pq.ml_kem_768_ciphertext.iter().all(|&b| b == 0)
                || pq.peer_ml_dsa_65_verifying_key.len() != ML_DSA_65_VK_BYTES
                || pq.peer_ml_dsa_65_signature.len() != ML_DSA_65_SIG_BYTES
            {
                return Err(LanSyncError::PqHybridRequired {
                    peer_id: self.peer_id.clone(),
                });
            }
            let local_pin = hex::encode(Sha256::digest(pq.local_cert_der));
            let expected_sid = self.derive_hybrid_session_id(
                &local_pin,
                pq.ml_kem_768_shared_secret,
                pq.x25519_shared_secret,
            )?;
            let claimed_sid = normalize_sha256_hex(pq.session_id_sha256, true)?;
            if !constant_time_eq(expected_sid.as_bytes(), claimed_sid.as_bytes()) {
                return Err(LanSyncError::PqHybridRequired {
                    peer_id: self.peer_id.clone(),
                });
            }
            if let Some(ref pinned_vk_sha) = self.pq_dsa_verifying_key_sha256 {
                let normalized_vk_pin = normalize_sha256_hex(pinned_vk_sha, true)?;
                let actual_vk_sha = hex::encode(Sha256::digest(pq.peer_ml_dsa_65_verifying_key));
                if !constant_time_eq(normalized_vk_pin.as_bytes(), actual_vk_sha.as_bytes()) {
                    return Err(LanSyncError::PqHybridRequired {
                        peer_id: self.peer_id.clone(),
                    });
                }
            }
            let challenge = build_pq_hybrid_transcript_challenge(
                &self.peer_id,
                self.session_epoch,
                &expected_sid,
                pq.ml_kem_768_ciphertext,
            );
            let sig_ok = verify_pq_signature(
                pq.peer_ml_dsa_65_verifying_key,
                &challenge,
                LAN_PQ_HYBRID_PROOF_CONTEXT,
                pq.peer_ml_dsa_65_signature,
            )
            .unwrap_or(false);
            if !sig_ok {
                return Err(LanSyncError::PqHybridRequired {
                    peer_id: self.peer_id.clone(),
                });
            }
            true
        } else {
            if self.pq_hybrid_kem_required {
                return Err(LanSyncError::PqHybridRequired {
                    peer_id: self.peer_id.clone(),
                });
            }
            false
        };

        if !self.allowed_scopes.contains(&required_scope) {
            return Err(LanSyncError::CapabilityScopeDenied {
                peer_id: self.peer_id.clone(),
                required: required_scope,
            });
        }

        Ok(HandshakeVerification {
            peer_id: self.peer_id.clone(),
            session_epoch: self.session_epoch,
            cert_pin_verified: true,
            pq_hybrid_verified,
            authorized_scope: required_scope,
        })
    }

    /// Derives a deterministic, transcript-bound `ML-KEM-768 + X25519` hybrid session identifier.
    ///
    /// Rejects all-zero shared secrets and binds both sorted certificate fingerprints plus
    /// `session_epoch` into the SHA-256 transcript.
    pub fn derive_hybrid_session_id(
        &self,
        local_cert_sha256: &str,
        ml_kem_768_shared_secret: &[u8; 32],
        x25519_shared_secret: &[u8; 32],
    ) -> Result<String, LanSyncError> {
        let local_pin = normalize_sha256_hex(local_cert_sha256, true)?;
        let peer_pin = normalize_sha256_hex(&self.cert_sha256_pin, true)?;
        if ml_kem_768_shared_secret.iter().all(|&b| b == 0)
            || x25519_shared_secret.iter().all(|&b| b == 0)
        {
            return Err(LanSyncError::WeakSharedSecret);
        }

        let (first_pin, second_pin) = if local_pin <= peer_pin {
            (local_pin.as_str(), peer_pin.as_str())
        } else {
            (peer_pin.as_str(), local_pin.as_str())
        };

        let mut hasher = Sha256::new();
        hasher.update(HYBRID_SESSION_DOMAIN.as_bytes());
        hasher.update(first_pin.as_bytes());
        hasher.update(b":");
        hasher.update(second_pin.as_bytes());
        hasher.update(b":");
        hasher.update(self.session_epoch.to_be_bytes());
        hasher.update(ml_kem_768_shared_secret);
        hasher.update(x25519_shared_secret);
        Ok(hex::encode(hasher.finalize()))
    }
}

/// Replay-proof monotonic nonce watermark tracker keyed by `(peer_id, session_epoch)`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerReplayGuard {
    /// Highest accepted `sequence_nonce` per `(peer_id, session_epoch)`.
    watermarks: BTreeMap<(String, u64), u64>,
}

impl PeerReplayGuard {
    /// Creates an empty replay guard.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the last accepted nonce for `(peer_id, session_epoch)` (`0` if none yet).
    pub fn last_nonce(&self, peer_id: &str, session_epoch: u64) -> u64 {
        self.watermarks
            .get(&(peer_id.to_string(), session_epoch))
            .copied()
            .unwrap_or(0)
    }

    /// Validates strictly monotonic progression (`incoming_nonce > last_nonce`) and advances the watermark.
    pub fn check_and_advance(
        &mut self,
        peer_id: &str,
        session_epoch: u64,
        incoming_nonce: u64,
    ) -> Result<u64, LanSyncError> {
        let last = self.last_nonce(peer_id, session_epoch);
        if incoming_nonce == 0 || incoming_nonce <= last {
            return Err(LanSyncError::ReplayNonceRejected {
                peer_id: peer_id.to_string(),
                last_nonce: last,
                received_nonce: incoming_nonce,
            });
        }
        self.watermarks
            .insert((peer_id.to_string(), session_epoch), incoming_nonce);
        Ok(incoming_nonce)
    }
}

/// Single content-addressed encrypted CRDT delta chunk inside a [`SyncDeltaEnvelope`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncDeltaChunk {
    /// Stable record identifier (e.g., `"workspace/CANONICAL.md"` or `"crm/deal-042"`).
    pub record_id: String,
    /// Encrypted workspace artifact kind.
    pub kind: SyncDeltaKind,
    /// Record privacy tier (`L3Burnable` is strictly refused from sync).
    pub privacy_tier: RecordPrivacyTier,
    /// Hybrid Logical Clock timestamp (milliseconds) for deterministic CRDT merge ordering.
    pub hlc_timestamp_ms: u64,
    /// Lowercase 64-hex-char SHA-256 digest of the encrypted payload ciphertext.
    pub ciphertext_sha256: String,
    /// Exact ciphertext payload size in bytes.
    pub ciphertext_bytes: u64,
    /// Explicit indicator that this record was blocked from LAN sync due to `L3_BURNABLE`.
    pub sync_blocked_burnable: bool,
}

impl SyncDeltaChunk {
    /// Constructs a validated sync delta chunk, automatically marking `L3Burnable` with `sync_blocked_burnable = true`.
    pub fn new(
        record_id: impl Into<String>,
        kind: SyncDeltaKind,
        privacy_tier: RecordPrivacyTier,
        hlc_timestamp_ms: u64,
        ciphertext_sha256: &str,
        ciphertext_bytes: u64,
    ) -> Result<Self, LanSyncError> {
        let record_id = record_id.into().trim().to_string();
        if record_id.is_empty() {
            return Err(LanSyncError::OffloadPayloadInvalid {
                reason: "record_id must not be empty".to_string(),
            });
        }
        let digest = normalize_sha256_hex(ciphertext_sha256, false)?;
        Ok(Self {
            record_id,
            kind,
            privacy_tier,
            hlc_timestamp_ms,
            ciphertext_sha256: digest,
            ciphertext_bytes,
            sync_blocked_burnable: !privacy_tier.is_lan_sync_eligible(),
        })
    }
}

/// Auditable receipt emitted when an `L3_BURNABLE` record is excluded from Private-LAN sync.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BurnableSyncBlockReceipt {
    /// Identifier of the excluded `L3_BURNABLE` record.
    pub record_id: String,
    /// Always `true` — proves the record was blocked from leaving the device.
    pub sync_blocked_burnable: bool,
    /// Always `0` — zero bytes synced across LAN or WAN.
    pub synced_bytes: u64,
}

/// Partitions candidate sync chunks into `(eligible_chunks, blocked_burnable_receipts)`.
///
/// Guarantees that zero [`RecordPrivacyTier::L3Burnable`] records enter the Merkle tree
/// or cross the local LAN interface.
pub fn filter_burnable_records(
    candidates: Vec<SyncDeltaChunk>,
) -> (Vec<SyncDeltaChunk>, Vec<BurnableSyncBlockReceipt>) {
    let mut eligible = Vec::new();
    let mut blocked = Vec::new();
    for chunk in candidates {
        if !chunk.privacy_tier.is_lan_sync_eligible() || chunk.sync_blocked_burnable {
            blocked.push(BurnableSyncBlockReceipt {
                record_id: chunk.record_id,
                sync_blocked_burnable: true,
                synced_bytes: 0,
            });
        } else {
            eligible.push(chunk);
        }
    }
    (eligible, blocked)
}

/// Computes the deterministic SHA-256 binary Merkle root over `chunks`.
///
/// Matches `scripts/verify_lan_mtls_sync_protocol.py::compute_merkle_root` bit-for-bit.
pub fn compute_merkle_root(chunks: &[SyncDeltaChunk]) -> String {
    if chunks.is_empty() {
        let mut h = Sha256::new();
        h.update(MERKLE_EMPTY_DOMAIN.as_bytes());
        return hex::encode(h.finalize());
    }

    let mut level: Vec<String> = chunks
        .iter()
        .map(|chunk| {
            let mut h = Sha256::new();
            h.update(MERKLE_LEAF_DOMAIN.as_bytes());
            h.update(chunk.record_id.as_bytes());
            h.update(b"|");
            h.update(chunk.kind.canonical_label().as_bytes());
            h.update(b"|");
            h.update(chunk.privacy_tier.canonical_label().as_bytes());
            h.update(b"|");
            h.update(chunk.hlc_timestamp_ms.to_string().as_bytes());
            h.update(b"|");
            h.update(chunk.ciphertext_sha256.to_ascii_lowercase().as_bytes());
            hex::encode(h.finalize())
        })
        .collect();

    while level.len() > 1 {
        let mut next = Vec::with_capacity(level.len().div_ceil(2));
        let mut idx = 0;
        while idx < level.len() {
            let left = &level[idx];
            let right = if idx + 1 < level.len() {
                &level[idx + 1]
            } else {
                left
            };
            let mut h = Sha256::new();
            h.update(MERKLE_NODE_DOMAIN.as_bytes());
            h.update(left.as_bytes());
            h.update(b":");
            h.update(right.as_bytes());
            next.push(hex::encode(h.finalize()));
            idx += 2;
        }
        level = next;
    }

    level.into_iter().next().unwrap_or_default()
}

/// Verification receipt produced after a [`SyncDeltaEnvelope`] passes every airlock check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncVerificationReceipt {
    /// Verified sender peer ID.
    pub peer_id: String,
    /// Verified session epoch.
    pub session_epoch: u64,
    /// Accepted monotonic sequence nonce.
    pub accepted_nonce: u64,
    /// Verified deterministic SHA-256 Merkle root.
    pub merkle_root_sha256: String,
    /// Count of encrypted chunks accepted for CRDT merge.
    pub chunk_count: usize,
    /// Honest count of Private-LAN bytes transferred.
    pub lan_bytes_transferred: u64,
    /// Strictly `0` — zero internet/WAN cloud egress.
    pub wan_egress_bytes: u64,
    /// `true` iff `ML-KEM-768 + X25519` hybrid session agreement was verified.
    pub pq_hybrid_verified: bool,
}

/// Encrypted vault & Micro-App Merkle/CRDT sync envelope transmitted over Private-LAN mTLS.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncDeltaEnvelope {
    /// Sender peer identifier.
    pub peer_id: String,
    /// Active pinned session epoch (`>= 1`).
    pub session_epoch: u64,
    /// Strictly monotonic replay-proof nonce (`>= 1`).
    pub sequence_nonce: u64,
    /// Deterministic SHA-256 Merkle root over `chunks`.
    pub merkle_root_sha256: String,
    /// Encrypted CRDT delta chunks (guaranteed free of `L3Burnable`).
    pub chunks: Vec<SyncDeltaChunk>,
    /// Optional SHA-256 digest of the `ML-DSA-65` signature over the envelope header.
    pub pq_receipt_signature_sha256: Option<String>,
    /// Honest Private-LAN payload byte count.
    pub lan_bytes_transferred: u64,
    /// Internet/WAN cloud egress bytes — MUST equal `0`.
    pub wan_egress_bytes: u64,
    /// Must be `false` on any transmitted envelope (`true` indicates burnable refusal).
    pub sync_blocked_burnable: bool,
}

impl SyncDeltaEnvelope {
    /// Builds a verified [`SyncDeltaEnvelope`], refusing any [`RecordPrivacyTier::L3Burnable`] chunk.
    pub fn build(
        peer_id: impl Into<String>,
        session_epoch: u64,
        sequence_nonce: u64,
        chunks: Vec<SyncDeltaChunk>,
        pq_receipt_signature_sha256: Option<&str>,
    ) -> Result<Self, LanSyncError> {
        let peer_id = peer_id.into().trim().to_string();
        if peer_id.is_empty() {
            return Err(LanSyncError::InvalidTrustPin {
                reason: "envelope peer_id must not be empty".to_string(),
            });
        }
        if session_epoch == 0 {
            return Err(LanSyncError::SessionEpochMismatch {
                peer_id,
                expected_epoch: 1,
                received_epoch: 0,
            });
        }
        if sequence_nonce == 0 {
            return Err(LanSyncError::ReplayNonceRejected {
                peer_id,
                last_nonce: 0,
                received_nonce: 0,
            });
        }
        for chunk in &chunks {
            if !chunk.privacy_tier.is_lan_sync_eligible() || chunk.sync_blocked_burnable {
                return Err(LanSyncError::BurnableRecordSyncRefused {
                    record_id: chunk.record_id.clone(),
                });
            }
            let _ = normalize_sha256_hex(&chunk.ciphertext_sha256, false)?;
        }

        let normalized_sig = match pq_receipt_signature_sha256 {
            Some(sig) => Some(normalize_sha256_hex(sig, true)?),
            None => None,
        };

        let lan_bytes_transferred = chunks
            .iter()
            .fold(0u64, |acc, c| acc.saturating_add(c.ciphertext_bytes));
        let merkle_root_sha256 = compute_merkle_root(&chunks);

        Ok(Self {
            peer_id,
            session_epoch,
            sequence_nonce,
            merkle_root_sha256,
            chunks,
            pq_receipt_signature_sha256: normalized_sig,
            lan_bytes_transferred,
            wan_egress_bytes: 0,
            sync_blocked_burnable: false,
        })
    }

    /// Verifies an incoming [`SyncDeltaEnvelope`] fail-closed before advancing `replay_guard`.
    ///
    /// Enforces:
    /// 1. `wan_egress_bytes == 0`
    /// 2. Zero `L3Burnable` chunks and `sync_blocked_burnable == false`
    /// 3. Constant-time cert pin match + PQ hybrid + `VaultDeltaSync` scope
    /// 4. Exact `session_epoch` match
    /// 5. Exact deterministic SHA-256 Merkle root match
    /// 6. Strict monotonic replay-nonce check (advanced ONLY after steps 1–5 succeed)
    pub fn verify(
        &self,
        pin: &LanPeerTrustPin,
        presented_cert_sha256: &str,
        pq_hybrid_negotiated: bool,
        replay_guard: &mut PeerReplayGuard,
    ) -> Result<SyncVerificationReceipt, LanSyncError> {
        if self.wan_egress_bytes != 0 {
            return Err(LanSyncError::WanEgressViolation {
                wan_egress_bytes: self.wan_egress_bytes,
            });
        }
        if self.sync_blocked_burnable {
            return Err(LanSyncError::BurnableRecordSyncRefused {
                record_id: format!("envelope:{}:{}", self.peer_id, self.sequence_nonce),
            });
        }
        for chunk in &self.chunks {
            if !chunk.privacy_tier.is_lan_sync_eligible() || chunk.sync_blocked_burnable {
                return Err(LanSyncError::BurnableRecordSyncRefused {
                    record_id: chunk.record_id.clone(),
                });
            }
        }
        if self.peer_id != pin.peer_id {
            return Err(LanSyncError::InvalidTrustPin {
                reason: format!(
                    "envelope peer_id '{}' does not match trust pin '{}'",
                    self.peer_id, pin.peer_id
                ),
            });
        }
        let handshake = pin.verify_handshake(
            presented_cert_sha256,
            pq_hybrid_negotiated,
            LanCapabilityScope::VaultDeltaSync,
        )?;
        if self.session_epoch != pin.session_epoch {
            return Err(LanSyncError::SessionEpochMismatch {
                peer_id: self.peer_id.clone(),
                expected_epoch: pin.session_epoch,
                received_epoch: self.session_epoch,
            });
        }
        let computed_root = compute_merkle_root(&self.chunks);
        let expected_root = normalize_sha256_hex(&self.merkle_root_sha256, false)?;
        if !constant_time_eq(expected_root.as_bytes(), computed_root.as_bytes()) {
            return Err(LanSyncError::MerkleRootMismatch {
                expected: expected_root,
                computed: computed_root,
            });
        }

        let accepted_nonce = replay_guard.check_and_advance(
            &self.peer_id,
            self.session_epoch,
            self.sequence_nonce,
        )?;

        Ok(SyncVerificationReceipt {
            peer_id: self.peer_id.clone(),
            session_epoch: self.session_epoch,
            accepted_nonce,
            merkle_root_sha256: computed_root,
            chunk_count: self.chunks.len(),
            lan_bytes_transferred: self.lan_bytes_transferred,
            wan_egress_bytes: 0,
            pq_hybrid_verified: handshake.pq_hybrid_verified,
        })
    }

    /// Cryptographically verifies an incoming [`SyncDeltaEnvelope`] against raw certificate DER
    /// and `ML-KEM-768 + X25519 + ML-DSA-65` [`LanHandshakeProof`] before advancing `replay_guard`.
    pub fn verify_with_proof(
        &self,
        pin: &LanPeerTrustPin,
        proof: &LanHandshakeProof<'_>,
        replay_guard: &mut PeerReplayGuard,
    ) -> Result<SyncVerificationReceipt, LanSyncError> {
        if self.wan_egress_bytes != 0 {
            return Err(LanSyncError::WanEgressViolation {
                wan_egress_bytes: self.wan_egress_bytes,
            });
        }
        if self.sync_blocked_burnable {
            return Err(LanSyncError::BurnableRecordSyncRefused {
                record_id: format!("envelope:{}:{}", self.peer_id, self.sequence_nonce),
            });
        }
        for chunk in &self.chunks {
            if !chunk.privacy_tier.is_lan_sync_eligible() || chunk.sync_blocked_burnable {
                return Err(LanSyncError::BurnableRecordSyncRefused {
                    record_id: chunk.record_id.clone(),
                });
            }
        }
        if self.peer_id != pin.peer_id {
            return Err(LanSyncError::InvalidTrustPin {
                reason: format!(
                    "envelope peer_id '{}' does not match trust pin '{}'",
                    self.peer_id, pin.peer_id
                ),
            });
        }
        let handshake =
            pin.verify_handshake_with_proof(proof, LanCapabilityScope::VaultDeltaSync)?;
        if self.session_epoch != pin.session_epoch {
            return Err(LanSyncError::SessionEpochMismatch {
                peer_id: self.peer_id.clone(),
                expected_epoch: pin.session_epoch,
                received_epoch: self.session_epoch,
            });
        }
        let computed_root = compute_merkle_root(&self.chunks);
        let expected_root = normalize_sha256_hex(&self.merkle_root_sha256, false)?;
        if !constant_time_eq(expected_root.as_bytes(), computed_root.as_bytes()) {
            return Err(LanSyncError::MerkleRootMismatch {
                expected: expected_root,
                computed: computed_root,
            });
        }

        let accepted_nonce = replay_guard.check_and_advance(
            &self.peer_id,
            self.session_epoch,
            self.sequence_nonce,
        )?;

        Ok(SyncVerificationReceipt {
            peer_id: self.peer_id.clone(),
            session_epoch: self.session_epoch,
            accepted_nonce,
            merkle_root_sha256: computed_root,
            chunk_count: self.chunks.len(),
            lan_bytes_transferred: self.lan_bytes_transferred,
            wan_egress_bytes: 0,
            pq_hybrid_verified: handshake.pq_hybrid_verified,
        })
    }
}

/// Supported Private-LAN hardware and heavy AI offload workloads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "workload", rename_all = "snake_case")]
pub enum LanOffloadWorkload {
    /// Local LAN speech transcription via `Whisper-Large-v3-Turbo` on your Mac/desktop node.
    WhisperLargeV3Turbo {
        /// Bounded audio clip duration in seconds (`1..=3600`).
        audio_duration_secs: u32,
        /// Optional ISO-639-1 language hint (e.g. `"en"`, `"es"`).
        language_hint: Option<String>,
    },
    /// Heavy local coding model offload (e.g. `32B` coder / LFM coder node on Mac Studio).
    LfmCoderLan {
        /// Verified local model identifier (e.g. `"qwen2.5-coder-32b-q4"` or `"lfm-coder-32b"`).
        model_id: String,
        /// Requested context budget (`128..=131072`).
        max_context_tokens: u32,
        /// Requested output generation cap (`1..=32768`).
        max_output_tokens: u32,
    },
    /// Multimodal vision / clinical prep VLM offload (e.g. `MedGemma-E4B` on home Mac).
    VisionVlmLan {
        /// Verified local VLM identifier (e.g. `"medgemma-2-e4b-it-ud-q4-k-xl"`).
        model_id: String,
        /// Number of ROI image tiles (`1..=16`).
        image_tile_count: u8,
        /// Explicit HAI-DEF non-diagnostic acknowledgement (required for `medgemma` models).
        non_diagnostic_disclaimer_ack: bool,
    },
    /// Receive-only USB/LAN RTL-SDR IQ stream (`24..=1766 MHz`, strictly `tx_allowed == false`).
    RtlSdrRxStreamOnly {
        /// Tuned center frequency in MHz (`24..=1766`).
        center_freq_mhz: u32,
        /// IQ sample rate in Hz (`225001..=3200000`).
        sample_rate_hz: u32,
        /// Transmit enable flag — MUST ALWAYS be `false` (`RF1` receive-only invariant).
        tx_allowed: bool,
    },
}

impl LanOffloadWorkload {
    /// Returns the least-privilege [`LanCapabilityScope`] required to execute this workload.
    pub const fn required_scope(&self) -> LanCapabilityScope {
        match self {
            Self::RtlSdrRxStreamOnly { .. } => LanCapabilityScope::RtlSdrRxStream,
            Self::WhisperLargeV3Turbo { .. }
            | Self::LfmCoderLan { .. }
            | Self::VisionVlmLan { .. } => LanCapabilityScope::LanModelOffload,
        }
    }

    /// Returns the mandatory taint quarantine tag for untrusted responses from this workload, if any.
    pub const fn taint_quarantine_tag(&self) -> Option<&'static str> {
        match self {
            Self::RtlSdrRxStreamOnly { .. } => Some(UNTRUSTED_SENSOR_QUARANTINE_TAG),
            Self::WhisperLargeV3Turbo { .. } => Some(UNTRUSTED_AUDIO_QUARANTINE_TAG),
            Self::LfmCoderLan { .. } | Self::VisionVlmLan { .. } => None,
        }
    }

    /// Validates workload-specific safety invariants (`RF1` `tx_allowed == false`, band/token bounds).
    pub fn validate_invariants(&self) -> Result<(), LanSyncError> {
        match self {
            Self::WhisperLargeV3Turbo {
                audio_duration_secs,
                ..
            } => {
                if *audio_duration_secs == 0 || *audio_duration_secs > WHISPER_MAX_AUDIO_SECS {
                    return Err(LanSyncError::OffloadPayloadInvalid {
                        reason: format!(
                            "WhisperLargeV3Turbo audio_duration_secs must be in 1..={WHISPER_MAX_AUDIO_SECS}, got {audio_duration_secs}"
                        ),
                    });
                }
                Ok(())
            }
            Self::LfmCoderLan {
                model_id,
                max_context_tokens,
                max_output_tokens,
            } => {
                if model_id.trim().is_empty() {
                    return Err(LanSyncError::OffloadPayloadInvalid {
                        reason: "LfmCoderLan model_id must not be empty".to_string(),
                    });
                }
                if let Err(q_err) =
                    crate::model_compatibility::enforce_model_execution_not_quarantined(model_id)
                {
                    return Err(LanSyncError::OffloadPayloadInvalid { reason: q_err });
                }
                if !(CODER_MIN_CONTEXT_TOKENS..=CODER_MAX_CONTEXT_TOKENS)
                    .contains(max_context_tokens)
                {
                    return Err(LanSyncError::OffloadPayloadInvalid {
                        reason: format!(
                            "LfmCoderLan max_context_tokens must be in {CODER_MIN_CONTEXT_TOKENS}..={CODER_MAX_CONTEXT_TOKENS}"
                        ),
                    });
                }
                if *max_output_tokens == 0 || *max_output_tokens > CODER_MAX_OUTPUT_TOKENS {
                    return Err(LanSyncError::OffloadPayloadInvalid {
                        reason: format!(
                            "LfmCoderLan max_output_tokens must be in 1..={CODER_MAX_OUTPUT_TOKENS}"
                        ),
                    });
                }
                Ok(())
            }
            Self::VisionVlmLan {
                model_id,
                image_tile_count,
                non_diagnostic_disclaimer_ack,
            } => {
                let trimmed = model_id.trim();
                if trimmed.is_empty() {
                    return Err(LanSyncError::OffloadPayloadInvalid {
                        reason: "VisionVlmLan model_id must not be empty".to_string(),
                    });
                }
                if let Err(q_err) =
                    crate::model_compatibility::enforce_model_execution_not_quarantined(trimmed)
                {
                    return Err(LanSyncError::OffloadPayloadInvalid { reason: q_err });
                }
                if *image_tile_count == 0 || *image_tile_count > VLM_MAX_IMAGE_TILES {
                    return Err(LanSyncError::OffloadPayloadInvalid {
                        reason: format!(
                            "VisionVlmLan image_tile_count must be in 1..={VLM_MAX_IMAGE_TILES}"
                        ),
                    });
                }
                if trimmed.to_ascii_lowercase().contains("medgemma")
                    && !*non_diagnostic_disclaimer_ack
                {
                    return Err(LanSyncError::OffloadPayloadInvalid {
                        reason: "MedGemma LAN offload requires explicit HAI-DEF non_diagnostic_disclaimer_ack=true".to_string(),
                    });
                }
                Ok(())
            }
            Self::RtlSdrRxStreamOnly {
                center_freq_mhz,
                sample_rate_hz,
                tx_allowed,
            } => {
                if *tx_allowed {
                    return Err(LanSyncError::RtlSdrTxForbidden);
                }
                if !(RTL_SDR_MIN_FREQ_MHZ..=RTL_SDR_MAX_FREQ_MHZ).contains(center_freq_mhz) {
                    return Err(LanSyncError::RtlSdrFrequencyOutOfBounds {
                        freq_mhz: *center_freq_mhz,
                    });
                }
                if !(RTL_SDR_MIN_SAMPLE_RATE_HZ..=RTL_SDR_MAX_SAMPLE_RATE_HZ)
                    .contains(sample_rate_hz)
                {
                    return Err(LanSyncError::OffloadPayloadInvalid {
                        reason: format!(
                            "RTL-SDR sample_rate_hz must be in {RTL_SDR_MIN_SAMPLE_RATE_HZ}..={RTL_SDR_MAX_SAMPLE_RATE_HZ}"
                        ),
                    });
                }
                Ok(())
            }
        }
    }
}

/// Verified authorization receipt emitted when a [`LanOffloadRequest`] passes all airlock gates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanOffloadAuthorization {
    /// Authorized request ID.
    pub request_id: String,
    /// Target pinned peer ID.
    pub peer_id: String,
    /// Canonical validated RFC-1918 / loopback mTLS URI.
    pub canonical_endpoint_uri: String,
    /// Authorized capability scope.
    pub authorized_scope: LanCapabilityScope,
    /// Accepted monotonic replay nonce.
    pub accepted_nonce: u64,
    /// Always `false` — proves RF transmission is disabled.
    pub tx_allowed: bool,
    /// Strictly `0` — zero WAN/cloud egress.
    pub wan_egress_bytes: u64,
    /// Honest count of Private-LAN payload bytes authorized.
    pub lan_payload_bytes: u64,
    /// `true` iff `ML-KEM-768 + X25519` hybrid key agreement was verified.
    pub pq_hybrid_verified: bool,
    /// Mandatory quarantine wrapper tag for untrusted returned payloads, if applicable.
    pub taint_quarantine_tag: Option<String>,
}

/// Request to offload AI inference or stream RX-only RTL-SDR IQ from a pinned Private-LAN peer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanOffloadRequest {
    /// Unique request identifier.
    pub request_id: String,
    /// Target peer identifier matching a stored [`LanPeerTrustPin`].
    pub peer_id: String,
    /// Validated Private-LAN mTLS peer endpoint.
    pub endpoint: LanPeerEndpoint,
    /// Specific offload workload and its safety invariants.
    pub workload: LanOffloadWorkload,
    /// Privacy tier of the input payload (`L3Burnable` is strictly refused off-device).
    pub source_privacy_tier: RecordPrivacyTier,
    /// Active pinned session epoch (`>= 1`).
    pub session_epoch: u64,
    /// Strictly monotonic replay-proof sequence nonce (`>= 1`).
    pub sequence_nonce: u64,
    /// Lowercase 64-hex-char SHA-256 digest of the encrypted request payload.
    pub payload_sha256: String,
    /// Honest Private-LAN payload size in bytes.
    pub lan_payload_bytes: u64,
    /// Internet/WAN cloud egress bytes — MUST equal `0`.
    pub wan_egress_bytes: u64,
}

impl LanOffloadRequest {
    /// Returns the required [`LanCapabilityScope`] for this offload request.
    pub const fn required_scope(&self) -> LanCapabilityScope {
        self.workload.required_scope()
    }

    /// Validates all SSRF, privacy-tier, workload, mTLS pin, PQ hybrid, scope, and replay invariants.
    ///
    /// Advances `replay_guard` strictly AFTER every other invariant succeeds.
    pub fn validate_and_authorize(
        &self,
        pin: &LanPeerTrustPin,
        presented_cert_sha256: &str,
        pq_hybrid_negotiated: bool,
        replay_guard: &mut PeerReplayGuard,
    ) -> Result<LanOffloadAuthorization, LanSyncError> {
        if self.request_id.trim().is_empty() {
            return Err(LanSyncError::OffloadPayloadInvalid {
                reason: "request_id must not be empty".to_string(),
            });
        }
        if self.wan_egress_bytes != 0 {
            return Err(LanSyncError::WanEgressViolation {
                wan_egress_bytes: self.wan_egress_bytes,
            });
        }
        if !self.source_privacy_tier.is_lan_sync_eligible() {
            return Err(LanSyncError::BurnableRecordSyncRefused {
                record_id: self.request_id.clone(),
            });
        }
        // Re-verify endpoint IP and transport scheme fail-closed in case of deserialized structs.
        let _ = validate_private_lan_ip(&self.endpoint.validated_addr.canonical_host)?;
        if self.endpoint.scheme != "mtls" && self.endpoint.scheme != "https" {
            return Err(LanSyncError::InsecureTransportScheme {
                scheme: self.endpoint.scheme.clone(),
            });
        }
        if self.endpoint.port == 0 {
            return Err(LanSyncError::MalformedEndpoint {
                reason: "endpoint port must be in 1..=65535".to_string(),
            });
        }
        let _ = normalize_sha256_hex(&self.payload_sha256, false)?;

        // Enforce workload invariants (`tx_allowed == false` on RTL-SDR, frequency bounds, etc.).
        self.workload.validate_invariants()?;

        if self.peer_id != pin.peer_id {
            return Err(LanSyncError::InvalidTrustPin {
                reason: format!(
                    "request peer_id '{}' does not match trust pin '{}'",
                    self.peer_id, pin.peer_id
                ),
            });
        }

        let handshake = pin.verify_handshake(
            presented_cert_sha256,
            pq_hybrid_negotiated,
            self.required_scope(),
        )?;

        if self.session_epoch != pin.session_epoch {
            return Err(LanSyncError::SessionEpochMismatch {
                peer_id: self.peer_id.clone(),
                expected_epoch: pin.session_epoch,
                received_epoch: self.session_epoch,
            });
        }

        let accepted_nonce = replay_guard.check_and_advance(
            &self.peer_id,
            self.session_epoch,
            self.sequence_nonce,
        )?;

        Ok(LanOffloadAuthorization {
            request_id: self.request_id.clone(),
            peer_id: self.peer_id.clone(),
            canonical_endpoint_uri: self.endpoint.canonical_uri(),
            authorized_scope: handshake.authorized_scope,
            accepted_nonce,
            tx_allowed: false,
            wan_egress_bytes: 0,
            lan_payload_bytes: self.lan_payload_bytes,
            pq_hybrid_verified: handshake.pq_hybrid_verified,
            taint_quarantine_tag: self.workload.taint_quarantine_tag().map(str::to_string),
        })
    }

    /// Cryptographically validates all SSRF, privacy-tier, workload, raw X.509 DER pin,
    /// `ML-KEM-768 + X25519 + ML-DSA-65` hybrid proof, scope, and replay invariants.
    pub fn validate_and_authorize_with_proof(
        &self,
        pin: &LanPeerTrustPin,
        proof: &LanHandshakeProof<'_>,
        replay_guard: &mut PeerReplayGuard,
    ) -> Result<LanOffloadAuthorization, LanSyncError> {
        if self.request_id.trim().is_empty() {
            return Err(LanSyncError::OffloadPayloadInvalid {
                reason: "request_id must not be empty".to_string(),
            });
        }
        if self.wan_egress_bytes != 0 {
            return Err(LanSyncError::WanEgressViolation {
                wan_egress_bytes: self.wan_egress_bytes,
            });
        }
        if !self.source_privacy_tier.is_lan_sync_eligible() {
            return Err(LanSyncError::BurnableRecordSyncRefused {
                record_id: self.request_id.clone(),
            });
        }
        let _ = validate_private_lan_ip(&self.endpoint.validated_addr.canonical_host)?;
        if self.endpoint.scheme != "mtls" && self.endpoint.scheme != "https" {
            return Err(LanSyncError::InsecureTransportScheme {
                scheme: self.endpoint.scheme.clone(),
            });
        }
        if self.endpoint.port == 0 {
            return Err(LanSyncError::MalformedEndpoint {
                reason: "endpoint port must be in 1..=65535".to_string(),
            });
        }
        let _ = normalize_sha256_hex(&self.payload_sha256, false)?;
        self.workload.validate_invariants()?;

        if self.peer_id != pin.peer_id {
            return Err(LanSyncError::InvalidTrustPin {
                reason: format!(
                    "request peer_id '{}' does not match trust pin '{}'",
                    self.peer_id, pin.peer_id
                ),
            });
        }

        let handshake = pin.verify_handshake_with_proof(proof, self.required_scope())?;

        if self.session_epoch != pin.session_epoch {
            return Err(LanSyncError::SessionEpochMismatch {
                peer_id: self.peer_id.clone(),
                expected_epoch: pin.session_epoch,
                received_epoch: self.session_epoch,
            });
        }

        let accepted_nonce = replay_guard.check_and_advance(
            &self.peer_id,
            self.session_epoch,
            self.sequence_nonce,
        )?;

        Ok(LanOffloadAuthorization {
            request_id: self.request_id.clone(),
            peer_id: self.peer_id.clone(),
            canonical_endpoint_uri: self.endpoint.canonical_uri(),
            authorized_scope: handshake.authorized_scope,
            accepted_nonce,
            tx_allowed: false,
            wan_egress_bytes: 0,
            lan_payload_bytes: self.lan_payload_bytes,
            pq_hybrid_verified: handshake.pq_hybrid_verified,
            taint_quarantine_tag: self.workload.taint_quarantine_tag().map(str::to_string),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pq_identity::{encapsulate_ml_kem_768, PqIdentityMaterial};

    const CERT_MAC_DER: &[u8] = b"\x30\x82\x01\x0aselfware-mac-studio-mtls-leaf-cert-der-v1";
    const CERT_LOCAL_DER: &[u8] = b"\x30\x82\x01\x0aselfware-phone-local-mtls-leaf-cert-der-v1";
    const CERT_WRONG_DER: &[u8] = b"\x30\x82\x01\x0aselfware-attacker-rogue-leaf-cert-der-v1";
    const PIN_LOCAL: &str = "11223344556677889900aabbccddeeff11223344556677889900aabbccddeeff";
    const PIN_WRONG: &str = "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff";
    const SAMPLE_HASH_1: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const SAMPLE_HASH_2: &str = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";

    struct OwnedHandshakeProofFixture {
        presented_cert_der: Vec<u8>,
        local_cert_der: Vec<u8>,
        ml_kem_768_ciphertext: Vec<u8>,
        ml_kem_768_shared_secret: [u8; 32],
        x25519_shared_secret: [u8; 32],
        session_id_sha256: String,
        peer_ml_dsa_65_verifying_key: Vec<u8>,
        peer_ml_dsa_65_signature: Vec<u8>,
    }

    impl OwnedHandshakeProofFixture {
        fn build_for_pin(pin: &LanPeerTrustPin, presented_cert_der: &[u8]) -> Self {
            let peer_pq = PqIdentityMaterial::generate_random().expect("generate peer PQ identity");
            let ek_bytes =
                hex::decode(&peer_pq.public().kem_public_key_hex).expect("decode ML-KEM-768 EK");
            let (ct, ss_enc) = encapsulate_ml_kem_768(&ek_bytes).expect("encapsulate ML-KEM-768");
            let ss_dec = peer_pq
                .decapsulate_ml_kem_768(&ct)
                .expect("decapsulate ML-KEM-768");
            assert_eq!(ss_enc.as_slice(), ss_dec.as_slice());

            let mut ml_kem_768_shared_secret = [0u8; 32];
            ml_kem_768_shared_secret.copy_from_slice(ss_enc.as_slice());
            let x25519_shared_secret = [0x5Au8; 32];
            let local_pin = hex::encode(Sha256::digest(CERT_LOCAL_DER));
            let session_id_sha256 = pin
                .derive_hybrid_session_id(
                    &local_pin,
                    &ml_kem_768_shared_secret,
                    &x25519_shared_secret,
                )
                .expect("derive hybrid session id");
            let challenge = build_pq_hybrid_transcript_challenge(
                &pin.peer_id,
                pin.session_epoch,
                &session_id_sha256,
                &ct,
            );
            let sig_bundle = peer_pq
                .sign_challenge(&challenge, LAN_PQ_HYBRID_PROOF_CONTEXT)
                .expect("sign PQ hybrid transcript");
            let peer_ml_dsa_65_verifying_key =
                hex::decode(&sig_bundle.verifying_key_hex).expect("decode ML-DSA-65 VK");
            let peer_ml_dsa_65_signature =
                hex::decode(&sig_bundle.signature_hex).expect("decode ML-DSA-65 signature");

            Self {
                presented_cert_der: presented_cert_der.to_vec(),
                local_cert_der: CERT_LOCAL_DER.to_vec(),
                ml_kem_768_ciphertext: ct,
                ml_kem_768_shared_secret,
                x25519_shared_secret,
                session_id_sha256,
                peer_ml_dsa_65_verifying_key,
                peer_ml_dsa_65_signature,
            }
        }

        fn as_proof(&self) -> LanHandshakeProof<'_> {
            LanHandshakeProof {
                presented_cert_der: &self.presented_cert_der,
                pq_hybrid_proof: Some(LanPqHybridProof {
                    local_cert_der: &self.local_cert_der,
                    ml_kem_768_ciphertext: &self.ml_kem_768_ciphertext,
                    ml_kem_768_shared_secret: &self.ml_kem_768_shared_secret,
                    x25519_shared_secret: &self.x25519_shared_secret,
                    session_id_sha256: &self.session_id_sha256,
                    peer_ml_dsa_65_verifying_key: &self.peer_ml_dsa_65_verifying_key,
                    peer_ml_dsa_65_signature: &self.peer_ml_dsa_65_signature,
                }),
            }
        }
    }

    fn cert_mac_pin_hex() -> String {
        hex::encode(Sha256::digest(CERT_MAC_DER))
    }

    fn sample_mac_pin(scopes: &[LanCapabilityScope]) -> LanPeerTrustPin {
        let pin_hex = cert_mac_pin_hex();
        LanPeerTrustPin::new(
            "mac-studio-home",
            "Mac Studio M3 Ultra",
            &pin_hex,
            true,
            scopes.iter().copied(),
            1_734_000_000,
            1,
        )
        .expect("valid sample pin")
    }

    #[test]
    fn allowlist_accepts_strict_rfc1918_and_explicit_loopback() {
        for rfc1918 in [
            "10.0.0.1",
            "10.255.255.254",
            "172.16.0.1",
            "172.31.255.254",
            "192.168.0.1",
            "192.168.1.42",
        ] {
            let valid = validate_private_lan_ip(rfc1918).expect("RFC-1918 should be accepted");
            assert_eq!(valid.class, LanAddrClass::Rfc1918Ipv4);
            assert!(valid.is_rfc1918);
            assert!(!valid.is_loopback);
        }

        for v4_loop in ["127.0.0.1", "127.0.0.42", "127.255.255.254"] {
            let valid = validate_private_lan_ip(v4_loop).expect("IPv4 loopback should be accepted");
            assert_eq!(valid.class, LanAddrClass::LoopbackIpv4);
            assert!(valid.is_loopback);
            assert!(!valid.is_rfc1918);
        }

        for v6_loop in ["::1", "[::1]", "0:0:0:0:0:0:0:1"] {
            let valid = validate_private_lan_ip(v6_loop).expect("IPv6 loopback should be accepted");
            assert_eq!(valid.class, LanAddrClass::LoopbackIpv6);
            assert_eq!(valid.canonical_host, "::1");
            assert!(valid.is_loopback);
        }
    }

    #[test]
    fn boundary_addresses_outside_rfc1918_are_rejected() {
        for outside in [
            "172.15.255.255",
            "172.32.0.0",
            "192.167.255.255",
            "192.169.0.1",
            "11.0.0.1",
            "9.255.255.254",
        ] {
            let err = validate_private_lan_ip(outside).expect_err("must reject non-RFC-1918");
            assert!(
                matches!(err, LanSyncError::PublicWanOrHostnameBlocked { .. }),
                "expected PublicWanOrHostnameBlocked for {outside}, got {err:?}"
            );
        }
    }

    #[test]
    fn hard_denies_imds_ipv4_mapped_link_local_testnet_cgnat_multicast_wan() {
        // Cloud IMDS IPv4 + IPv4-mapped IPv6 + AWS IPv6 IMDS + deprecated IPv4-compatible.
        for imds in [
            "169.254.169.254",
            "169.254.0.1",
            "::ffff:169.254.169.254",
            "[::ffff:169.254.169.254]",
            "::ffff:a9fe:a9fe",
            "::169.254.169.254",
            "fd00:ec2::254",
            "[fd00:ec2::254]",
            "64:ff9b::169.254.169.254",
        ] {
            let err = validate_private_lan_ip(imds).expect_err("must block IMDS");
            assert!(
                matches!(err, LanSyncError::CloudMetadataImdsBlocked { .. }),
                "expected CloudMetadataImdsBlocked for {imds}, got {err:?}"
            );
        }

        // IPv6 link-local (with and without zone ID).
        for ll in ["fe80::1", "[fe80::1]", "fe80::1%en0", "febf::dead:beef"] {
            let err = validate_private_lan_ip(ll).expect_err("must block IPv6 link-local");
            assert!(
                matches!(err, LanSyncError::Ipv6LinkLocalBlocked { .. }),
                "expected Ipv6LinkLocalBlocked for {ll}, got {err:?}"
            );
        }

        // RFC 5737 TEST-NET-1/2/3 (including IPv4-mapped IPv6).
        for tn in [
            "192.0.2.1",
            "198.51.100.42",
            "203.0.113.99",
            "::ffff:203.0.113.10",
            "::ffff:192.0.2.5",
        ] {
            let err = validate_private_lan_ip(tn).expect_err("must block RFC 5737 TEST-NET");
            assert!(
                matches!(err, LanSyncError::Rfc5737TestNetBlocked { .. }),
                "expected Rfc5737TestNetBlocked for {tn}, got {err:?}"
            );
        }

        // CGNAT (100.64.0.0/10, including Alibaba IMDS 100.100.100.200).
        for cg in ["100.64.0.1", "100.100.100.200", "::ffff:100.64.0.1"] {
            let err = validate_private_lan_ip(cg).expect_err("must block CGNAT");
            assert!(
                matches!(err, LanSyncError::CgnatBlocked { .. }),
                "expected CGNAT block for {cg}, got {err:?}"
            );
        }

        // Multicast & broadcast.
        for mc in [
            "224.0.0.251",
            "239.255.255.250",
            "255.255.255.255",
            "ff02::1",
        ] {
            let err = validate_private_lan_ip(mc).expect_err("must block multicast/broadcast");
            assert!(
                matches!(err, LanSyncError::MulticastOrBroadcastBlocked { .. }),
                "expected multicast block for {mc}, got {err:?}"
            );
        }

        // Even RFC-1918 IPv4-mapped IPv6 is rejected to enforce canonical IPv4 on the wire.
        let mapped_rfc1918 =
            validate_private_lan_ip("::ffff:192.168.1.50").expect_err("must block ::ffff:rfc1918");
        assert!(matches!(
            mapped_rfc1918,
            LanSyncError::Ipv4MappedIpv6Blocked { .. }
        ));

        // Public WAN IPs and hostnames.
        for wan in [
            "8.8.8.8",
            "1.1.1.1",
            "::ffff:8.8.8.8",
            "2606:4700:4700::1111",
            "api.openai.com",
            "mac-studio.local",
        ] {
            let err = validate_private_lan_ip(wan).expect_err("must block WAN/hostname");
            assert!(
                matches!(err, LanSyncError::PublicWanOrHostnameBlocked { .. }),
                "expected PublicWanOrHostnameBlocked for {wan}, got {err:?}"
            );
        }
    }

    #[test]
    fn rejects_obfuscated_ips_smuggling_cleartext_and_opt_out() {
        for obf in ["012.0.0.1", "0xa9fea9fe", "2852039166", "192.168.1"] {
            let err = validate_private_lan_ip(obf).expect_err("must block obfuscated IP");
            assert!(matches!(err, LanSyncError::MalformedEndpoint { .. }));
        }

        // Opt-out default fails closed.
        let disabled = LanPeerEndpoint::new("192.168.1.42", 8443, "Mac", false)
            .expect_err("opt-out must reject");
        assert_eq!(disabled, LanSyncError::LanPairingDisabled);

        // Cleartext HTTP rejected even for RFC-1918.
        let cleartext = LanPeerEndpoint::parse_uri("http://192.168.1.42:8443", "Mac", true)
            .expect_err("http must reject");
        assert!(matches!(
            cleartext,
            LanSyncError::InsecureTransportScheme { .. }
        ));

        // Userinfo spoofing rejected.
        let userinfo =
            LanPeerEndpoint::parse_uri("mtls://192.168.1.10@169.254.169.254:8443", "Spoof", true)
                .expect_err("userinfo must reject");
        assert!(matches!(userinfo, LanSyncError::MalformedEndpoint { .. }));

        // IMDS over HTTP reports IMDS as primary cause.
        let imds_http =
            LanPeerEndpoint::parse_uri("http://169.254.169.254/latest/meta-data/", "Imds", true)
                .expect_err("IMDS over http must fail");
        assert!(matches!(
            imds_http,
            LanSyncError::CloudMetadataImdsBlocked { .. }
        ));
    }

    #[test]
    fn cert_pin_mismatch_pq_downgrade_and_scope_denial_fail_closed() {
        let pin = sample_mac_pin(&[LanCapabilityScope::VaultDeltaSync]);
        let fixture = OwnedHandshakeProofFixture::build_for_pin(&pin, CERT_MAC_DER);
        let proof = fixture.as_proof();

        // Valid cryptographic handshake proof succeeds with honest true badges.
        let ok = pin
            .verify_handshake_with_proof(&proof, LanCapabilityScope::VaultDeltaSync)
            .expect("valid DER cert + ML-KEM-768 + ML-DSA-65 proof + scope should pass");
        assert!(ok.cert_pin_verified);
        assert!(ok.pq_hybrid_verified);

        // Unverified caller boolean (`pq_hybrid_negotiated = true` without proof) MUST NOT spoof
        // `cert_pin_verified: true` or `pq_hybrid_verified: true`; rejects fail-closed when PQ is required.
        let mac_pin_hex = cert_mac_pin_hex();
        let spoofed_bool = pin
            .verify_handshake(&mac_pin_hex, true, LanCapabilityScope::VaultDeltaSync)
            .expect_err("caller boolean without PQ proof must reject when pq_hybrid_kem_required");
        assert!(matches!(
            spoofed_bool,
            LanSyncError::PqHybridRequired { .. }
        ));

        // Even when `pq_hybrid_kem_required == false`, caller-boolean `verify_handshake` honestly
        // reports `cert_pin_verified: false` and `pq_hybrid_verified: false` without raw proof material.
        let optional_pq_pin = LanPeerTrustPin::new(
            "mac-studio-home",
            "Mac Studio M3 Ultra",
            &mac_pin_hex,
            false,
            [LanCapabilityScope::VaultDeltaSync],
            1_734_000_000,
            1,
        )
        .expect("optional PQ pin");
        let unverified_status = optional_pq_pin
            .verify_handshake(&mac_pin_hex, true, LanCapabilityScope::VaultDeltaSync)
            .expect("optional PQ legacy call allowed with honest false flags");
        assert!(!unverified_status.cert_pin_verified);
        assert!(!unverified_status.pq_hybrid_verified);

        // Raw DER cert pin mismatch fails closed.
        let wrong_cert_proof = LanHandshakeProof {
            presented_cert_der: CERT_WRONG_DER,
            pq_hybrid_proof: proof.pq_hybrid_proof,
        };
        let mismatch = pin
            .verify_handshake_with_proof(&wrong_cert_proof, LanCapabilityScope::VaultDeltaSync)
            .expect_err("wrong DER cert pin must fail");
        assert!(matches!(mismatch, LanSyncError::CertPinMismatch { .. }));

        // PQ hybrid downgrade (`pq_hybrid_proof: None`) fails closed.
        let no_pq_proof = LanHandshakeProof {
            presented_cert_der: CERT_MAC_DER,
            pq_hybrid_proof: None,
        };
        let downgrade = pin
            .verify_handshake_with_proof(&no_pq_proof, LanCapabilityScope::VaultDeltaSync)
            .expect_err("PQ downgrade must fail");
        assert!(matches!(downgrade, LanSyncError::PqHybridRequired { .. }));

        // Tampered ML-DSA-65 signature in PQ proof fails closed.
        let mut tampered_sig = fixture.peer_ml_dsa_65_signature.clone();
        tampered_sig[0] ^= 0xFF;
        let bad_sig_proof = LanHandshakeProof {
            presented_cert_der: CERT_MAC_DER,
            pq_hybrid_proof: Some(LanPqHybridProof {
                peer_ml_dsa_65_signature: &tampered_sig,
                ..proof.pq_hybrid_proof.unwrap()
            }),
        };
        assert!(matches!(
            pin.verify_handshake_with_proof(&bad_sig_proof, LanCapabilityScope::VaultDeltaSync),
            Err(LanSyncError::PqHybridRequired { .. })
        ));

        // Pinned ML-DSA-65 verifying key SHA-256 mismatch fails closed; exact match succeeds.
        let vk_sha = hex::encode(Sha256::digest(&fixture.peer_ml_dsa_65_verifying_key));
        let pinned_vk_peer = pin
            .clone()
            .with_pq_dsa_verifying_key_sha256(&vk_sha)
            .expect("attach pinned ML-DSA-65 VK sha256");
        let pinned_ok = pinned_vk_peer
            .verify_handshake_with_proof(&proof, LanCapabilityScope::VaultDeltaSync)
            .expect("matching ML-DSA-65 VK pin should pass");
        assert!(pinned_ok.cert_pin_verified && pinned_ok.pq_hybrid_verified);

        let wrong_vk_peer = pin
            .clone()
            .with_pq_dsa_verifying_key_sha256(PIN_WRONG)
            .expect("attach wrong ML-DSA-65 VK sha256");
        assert!(matches!(
            wrong_vk_peer.verify_handshake_with_proof(&proof, LanCapabilityScope::VaultDeltaSync),
            Err(LanSyncError::PqHybridRequired { .. })
        ));

        // Unauthorized capability scope fails closed.
        let denied = pin
            .verify_handshake_with_proof(&proof, LanCapabilityScope::RtlSdrRxStream)
            .expect_err("missing scope must fail");
        assert!(matches!(
            denied,
            LanSyncError::CapabilityScopeDenied {
                required: LanCapabilityScope::RtlSdrRxStream,
                ..
            }
        ));

        // Hybrid session ID rejects all-zero shared secrets and is deterministic otherwise.
        assert_eq!(
            pin.derive_hybrid_session_id(PIN_LOCAL, &[0u8; 32], &[7u8; 32])
                .expect_err("zero ML-KEM secret must fail"),
            LanSyncError::WeakSharedSecret
        );
        let sid_a = pin
            .derive_hybrid_session_id(PIN_LOCAL, &[3u8; 32], &[9u8; 32])
            .expect("valid hybrid session id");
        let sid_b = pin
            .derive_hybrid_session_id(PIN_LOCAL, &[3u8; 32], &[9u8; 32])
            .expect("deterministic hybrid session id");
        assert_eq!(sid_a.len(), 64);
        assert_eq!(sid_a, sid_b);
    }

    #[test]
    fn l3_burnable_records_are_unconditionally_refused_and_partitioned() {
        let normal = SyncDeltaChunk::new(
            "workspace/CANONICAL.md",
            SyncDeltaKind::CanonicalMarkdown,
            RecordPrivacyTier::L1PersonalEncrypted,
            1_734_000_100_000,
            SAMPLE_HASH_1,
            2_048,
        )
        .expect("normal chunk");
        assert!(!normal.sync_blocked_burnable);

        let burnable = SyncDeltaChunk::new(
            "burnable/consult-001",
            SyncDeltaKind::PersonalNote,
            RecordPrivacyTier::L3Burnable,
            1_734_000_100_500,
            SAMPLE_HASH_2,
            4_096,
        )
        .expect("burnable chunk constructed with block flag");
        assert!(burnable.sync_blocked_burnable);

        // Building an envelope containing L3_BURNABLE MUST fail closed.
        let err = SyncDeltaEnvelope::build(
            "mac-studio-home",
            1,
            1,
            vec![normal.clone(), burnable.clone()],
            None,
        )
        .expect_err("L3_BURNABLE must be refused from sync envelope");
        assert_eq!(
            err,
            LanSyncError::BurnableRecordSyncRefused {
                record_id: "burnable/consult-001".to_string()
            }
        );

        // Partition helper strips L3_BURNABLE cleanly with honest 0 B receipt.
        let (eligible, blocked) = filter_burnable_records(vec![normal, burnable]);
        assert_eq!(eligible.len(), 1);
        assert_eq!(blocked.len(), 1);
        assert!(blocked[0].sync_blocked_burnable);
        assert_eq!(blocked[0].synced_bytes, 0);
        assert_eq!(blocked[0].record_id, "burnable/consult-001");
    }

    #[test]
    fn sync_envelope_verifies_merkle_monotonic_nonces_and_zero_wan_egress() {
        let pin = sample_mac_pin(&[LanCapabilityScope::VaultDeltaSync]);
        let fixture = OwnedHandshakeProofFixture::build_for_pin(&pin, CERT_MAC_DER);
        let proof = fixture.as_proof();
        let mut guard = PeerReplayGuard::new();

        let chunk1 = SyncDeltaChunk::new(
            "workspace/CANONICAL.md",
            SyncDeltaKind::CanonicalMarkdown,
            RecordPrivacyTier::L1PersonalEncrypted,
            1_734_000_200_000,
            SAMPLE_HASH_1,
            1_024,
        )
        .expect("chunk1");
        let chunk2 = SyncDeltaChunk::new(
            "receipts/pq-0001",
            SyncDeltaKind::PqSignedReceipt,
            RecordPrivacyTier::L1PersonalEncrypted,
            1_734_000_200_100,
            SAMPLE_HASH_2,
            512,
        )
        .expect("chunk2");

        let env1 = SyncDeltaEnvelope::build("mac-studio-home", 1, 1, vec![chunk1, chunk2], None)
            .expect("valid envelope");
        assert_eq!(env1.wan_egress_bytes, 0);
        assert_eq!(env1.lan_bytes_transferred, 1_536);

        // Tampered Merkle root MUST fail WITHOUT advancing replay watermark.
        let mut tampered = env1.clone();
        tampered.merkle_root_sha256 = PIN_WRONG.to_string();
        assert!(matches!(
            tampered.verify_with_proof(&pin, &proof, &mut guard),
            Err(LanSyncError::MerkleRootMismatch { .. })
        ));
        assert_eq!(guard.last_nonce("mac-studio-home", 1), 0);

        // Non-zero WAN egress MUST fail closed.
        let mut wan_leak = env1.clone();
        wan_leak.wan_egress_bytes = 1;
        assert_eq!(
            wan_leak.verify_with_proof(&pin, &proof, &mut guard),
            Err(LanSyncError::WanEgressViolation {
                wan_egress_bytes: 1
            })
        );
        assert_eq!(guard.last_nonce("mac-studio-home", 1), 0);

        // Unverified caller boolean `verify(..., true, ...)` MUST fail closed without advancing watermark.
        let mac_pin_hex = cert_mac_pin_hex();
        assert!(matches!(
            env1.verify(&pin, &mac_pin_hex, true, &mut guard),
            Err(LanSyncError::PqHybridRequired { .. })
        ));
        assert_eq!(guard.last_nonce("mac-studio-home", 1), 0);

        // Valid envelope with cryptographic proof succeeds and advances watermark to 1.
        let receipt = env1
            .verify_with_proof(&pin, &proof, &mut guard)
            .expect("valid envelope should verify");
        assert_eq!(receipt.accepted_nonce, 1);
        assert_eq!(receipt.wan_egress_bytes, 0);
        assert_eq!(receipt.chunk_count, 2);
        assert!(receipt.pq_hybrid_verified);

        // Replaying nonce 1 MUST fail closed.
        let replay = env1
            .verify_with_proof(&pin, &proof, &mut guard)
            .expect_err("replayed nonce must fail");
        assert_eq!(
            replay,
            LanSyncError::ReplayNonceRejected {
                peer_id: "mac-studio-home".to_string(),
                last_nonce: 1,
                received_nonce: 1,
            }
        );

        // Session epoch mismatch fails closed.
        let mut bad_epoch = env1.clone();
        bad_epoch.session_epoch = 2;
        bad_epoch.sequence_nonce = 2;
        assert!(matches!(
            bad_epoch.verify_with_proof(&pin, &proof, &mut guard),
            Err(LanSyncError::SessionEpochMismatch { .. })
        ));
    }

    #[test]
    fn rtl_sdr_offload_enforces_tx_allowed_false_band_bounds_and_scope() {
        let mac_pin_hex = cert_mac_pin_hex();
        let pi_pin = LanPeerTrustPin::new(
            "attic-pi-sdr",
            "Attic Raspberry Pi RTL-SDR",
            &mac_pin_hex,
            true,
            [LanCapabilityScope::RtlSdrRxStream],
            1_734_000_000,
            1,
        )
        .expect("pi pin");
        let fixture = OwnedHandshakeProofFixture::build_for_pin(&pi_pin, CERT_MAC_DER);
        let proof = fixture.as_proof();
        let ep = LanPeerEndpoint::parse_uri("mtls://10.0.0.25:8443", "Attic Pi", true)
            .expect("valid RFC-1918 endpoint");
        let mut guard = PeerReplayGuard::new();

        // Attempting TX MUST fail closed with RtlSdrTxForbidden without advancing watermark.
        let tx_attempt = LanOffloadRequest {
            request_id: "req-sdr-tx".to_string(),
            peer_id: "attic-pi-sdr".to_string(),
            endpoint: ep.clone(),
            workload: LanOffloadWorkload::RtlSdrRxStreamOnly {
                center_freq_mhz: 433,
                sample_rate_hz: 1_024_000,
                tx_allowed: true,
            },
            source_privacy_tier: RecordPrivacyTier::L1PersonalEncrypted,
            session_epoch: 1,
            sequence_nonce: 1,
            payload_sha256: SAMPLE_HASH_1.to_string(),
            lan_payload_bytes: 256,
            wan_egress_bytes: 0,
        };
        assert_eq!(
            tx_attempt.validate_and_authorize_with_proof(&pi_pin, &proof, &mut guard),
            Err(LanSyncError::RtlSdrTxForbidden)
        );
        assert_eq!(guard.last_nonce("attic-pi-sdr", 1), 0);

        // Out-of-band frequency fails closed.
        let bad_freq = LanOffloadRequest {
            workload: LanOffloadWorkload::RtlSdrRxStreamOnly {
                center_freq_mhz: 2_450,
                sample_rate_hz: 1_024_000,
                tx_allowed: false,
            },
            ..tx_attempt.clone()
        };
        assert_eq!(
            bad_freq.validate_and_authorize_with_proof(&pi_pin, &proof, &mut guard),
            Err(LanSyncError::RtlSdrFrequencyOutOfBounds { freq_mhz: 2_450 })
        );

        // Valid RX-only RTL-SDR request succeeds with quarantine tag & 0 B WAN.
        let valid_rx = LanOffloadRequest {
            request_id: "req-sdr-rx-1090".to_string(),
            workload: LanOffloadWorkload::RtlSdrRxStreamOnly {
                center_freq_mhz: 1_090,
                sample_rate_hz: 2_000_000,
                tx_allowed: false,
            },
            ..tx_attempt
        };
        let auth = valid_rx
            .validate_and_authorize_with_proof(&pi_pin, &proof, &mut guard)
            .expect("valid RX-only RTL-SDR request should pass");
        assert!(!auth.tx_allowed);
        assert!(auth.pq_hybrid_verified);
        assert_eq!(auth.wan_egress_bytes, 0);
        assert_eq!(
            auth.taint_quarantine_tag.as_deref(),
            Some(UNTRUSTED_SENSOR_QUARANTINE_TAG)
        );

        // Attic Pi cannot run AI offload (scope isolation).
        let ai_on_pi = LanOffloadRequest {
            request_id: "req-ai-wrong-peer".to_string(),
            peer_id: "attic-pi-sdr".to_string(),
            endpoint: ep,
            workload: LanOffloadWorkload::LfmCoderLan {
                model_id: "qwen2.5-coder-32b-q4".to_string(),
                max_context_tokens: 16_384,
                max_output_tokens: 2_048,
            },
            source_privacy_tier: RecordPrivacyTier::L1PersonalEncrypted,
            session_epoch: 1,
            sequence_nonce: 2,
            payload_sha256: SAMPLE_HASH_2.to_string(),
            lan_payload_bytes: 1_024,
            wan_egress_bytes: 0,
        };
        assert!(matches!(
            ai_on_pi.validate_and_authorize_with_proof(&pi_pin, &proof, &mut guard),
            Err(LanSyncError::CapabilityScopeDenied {
                required: LanCapabilityScope::LanModelOffload,
                ..
            })
        ));
    }

    #[test]
    fn ai_lan_offload_supports_whisper_coder_vlm_and_blocks_burnable_inputs() {
        let mac_pin = sample_mac_pin(&[LanCapabilityScope::LanModelOffload]);
        let fixture = OwnedHandshakeProofFixture::build_for_pin(&mac_pin, CERT_MAC_DER);
        let proof = fixture.as_proof();
        let ep = LanPeerEndpoint::parse_uri("mtls://192.168.1.42:8443", "Mac Studio", true)
            .expect("valid Mac endpoint");
        let mut guard = PeerReplayGuard::new();

        // Whisper-Large-v3-Turbo offload succeeds and tags transcript quarantine.
        let whisper_req = LanOffloadRequest {
            request_id: "req-whisper-1".to_string(),
            peer_id: "mac-studio-home".to_string(),
            endpoint: ep.clone(),
            workload: LanOffloadWorkload::WhisperLargeV3Turbo {
                audio_duration_secs: 45,
                language_hint: Some("en".to_string()),
            },
            source_privacy_tier: RecordPrivacyTier::L1PersonalEncrypted,
            session_epoch: 1,
            sequence_nonce: 1,
            payload_sha256: SAMPLE_HASH_1.to_string(),
            lan_payload_bytes: 720_000,
            wan_egress_bytes: 0,
        };
        let w_auth = whisper_req
            .validate_and_authorize_with_proof(&mac_pin, &proof, &mut guard)
            .expect("whisper offload should pass");
        assert!(w_auth.pq_hybrid_verified);
        assert_eq!(
            w_auth.taint_quarantine_tag.as_deref(),
            Some(UNTRUSTED_AUDIO_QUARANTINE_TAG)
        );
        assert_eq!(w_auth.wan_egress_bytes, 0);

        // Burnable audio MUST NEVER be offloaded even to own Mac.
        let burnable_whisper = LanOffloadRequest {
            request_id: "req-whisper-burn".to_string(),
            source_privacy_tier: RecordPrivacyTier::L3Burnable,
            sequence_nonce: 2,
            ..whisper_req
        };
        assert_eq!(
            burnable_whisper.validate_and_authorize_with_proof(&mac_pin, &proof, &mut guard),
            Err(LanSyncError::BurnableRecordSyncRefused {
                record_id: "req-whisper-burn".to_string()
            })
        );

        // MedGemma VisionVlmLan requires non_diagnostic_disclaimer_ack=true.
        let med_unacked = LanOffloadRequest {
            request_id: "req-medgemma-1".to_string(),
            peer_id: "mac-studio-home".to_string(),
            endpoint: ep.clone(),
            workload: LanOffloadWorkload::VisionVlmLan {
                model_id: "medgemma-2-e4b-it-ud-q4-k-xl".to_string(),
                image_tile_count: 2,
                non_diagnostic_disclaimer_ack: false,
            },
            source_privacy_tier: RecordPrivacyTier::L2SensitiveClinicalOrFinance,
            session_epoch: 1,
            sequence_nonce: 2,
            payload_sha256: SAMPLE_HASH_2.to_string(),
            lan_payload_bytes: 512_000,
            wan_egress_bytes: 0,
        };
        assert!(matches!(
            med_unacked.validate_and_authorize_with_proof(&mac_pin, &proof, &mut guard),
            Err(LanSyncError::OffloadPayloadInvalid { .. })
        ));

        let med_acked = LanOffloadRequest {
            workload: LanOffloadWorkload::VisionVlmLan {
                model_id: "medgemma-2-e4b-it-ud-q4-k-xl".to_string(),
                image_tile_count: 2,
                non_diagnostic_disclaimer_ack: true,
            },
            ..med_unacked
        };
        let v_auth = med_acked
            .validate_and_authorize_with_proof(&mac_pin, &proof, &mut guard)
            .expect("acked medgemma offload should pass");
        assert_eq!(v_auth.accepted_nonce, 2);
        assert_eq!(v_auth.wan_egress_bytes, 0);

        // 32B coding offload + serde JSON roundtrip.
        let coder_req = LanOffloadRequest {
            request_id: "req-coder-32b".to_string(),
            peer_id: "mac-studio-home".to_string(),
            endpoint: ep,
            workload: LanOffloadWorkload::LfmCoderLan {
                model_id: "qwen2.5-coder-32b-q4".to_string(),
                max_context_tokens: 32_768,
                max_output_tokens: 4_096,
            },
            source_privacy_tier: RecordPrivacyTier::L1PersonalEncrypted,
            session_epoch: 1,
            sequence_nonce: 3,
            payload_sha256: SAMPLE_HASH_1.to_string(),
            lan_payload_bytes: 16_384,
            wan_egress_bytes: 0,
        };
        let encoded = serde_json::to_string(&coder_req).expect("serialize request");
        let decoded: LanOffloadRequest =
            serde_json::from_str(&encoded).expect("deserialize request");
        assert_eq!(decoded, coder_req);
        let c_auth = decoded
            .validate_and_authorize_with_proof(&mac_pin, &proof, &mut guard)
            .expect("coder offload should pass");
        assert_eq!(c_auth.accepted_nonce, 3);
    }

    #[test]
    fn canonical_merkle_root_matches_cross_language_vector() {
        let empty_root = compute_merkle_root(&[]);
        assert_eq!(
            empty_root,
            "cf8681b60baec65b1010beedf8914ec57e5d41bedc28451c2aab92357614dbae"
        );

        let chunk = SyncDeltaChunk::new(
            "workspace/CANONICAL.md",
            SyncDeltaKind::CanonicalMarkdown,
            RecordPrivacyTier::L1PersonalEncrypted,
            1_734_000_000_000,
            SAMPLE_HASH_1,
            1_024,
        )
        .expect("chunk");
        let root_one = compute_merkle_root(std::slice::from_ref(&chunk));
        let root_two = compute_merkle_root(&[chunk.clone(), chunk]);
        assert_eq!(
            root_one,
            "69a0cd42262d5c02e214f738f9f74001d3c92b7127884b62030ee2ffd4e8dbbf"
        );
        assert_eq!(
            root_two,
            "27bdf3385ca3b442e92b0f4f1a1b7344d80ba2328894035c49eb2db557ab1d92"
        );
        assert_ne!(root_one, root_two);
    }

    #[test]
    fn lan_offload_refuses_quarantined_lfm3_ouro_stock_and_nanbeige_models() {
        for bad in [
            "lfm3-1.7b-gsq-iq4_xs_rco",
            "lfm3-1.7b-gsq-1gb",
            "lfm3-omni-2b-looped-latent-v2.1-i1-iq4_xs",
            "ouro-1.4b-thinking-q4_k_m-stock-base",
            "nanbeige4.3-3b-qat-hawq",
        ] {
            let w = LanOffloadWorkload::LfmCoderLan {
                model_id: bad.to_string(),
                max_context_tokens: 4_096,
                max_output_tokens: 512,
            };
            assert!(
                w.validate_invariants().is_err(),
                "expected LAN coder offload to reject quarantined {bad}"
            );
        }
    }
}
