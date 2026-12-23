//! Zero-Cloud Private-LAN Pinned-TLS Device-to-Device Sync & Distributed Local Offload.
//!
//! Enforces strict zero-WAN (`wan_egress_bytes == 0`) sovereign device-to-device
//! synchronization (Phone <-> Mac <-> iPad) and local LAN hardware/AI offload over
//! server-pinned TLS 1.2/1.3 paired with application-layer `Ed25519` / `ML-DSA-65`
//! envelope signatures and post-quantum hybrid (`ML-KEM-768` + `X25519`) application-layer
//! session-key agreement (never claiming a production client-authenticated hybrid PQ-mTLS
//! TLS handshake).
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
//! - **Server-Pinned TLS 1.2/1.3 + Application-Layer Ed25519 / ML-DSA-65 Signatures + Replay Defense:**
//!   Constant-time SHA-256 server leaf certificate fingerprint pinning, application-layer
//!   `Ed25519` and `ML-DSA-65` envelope/transcript signatures with `ML-KEM-768` + `X25519`
//!   session-key derivation (never claiming a production client-authenticated hybrid PQ-mTLS
//!   TLS handshake), per-peer capability scoping, and strictly monotonic nonces per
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
use zeroize::Zeroizing;

use crate::ed25519_mesh::{
    ed25519_sign, ed25519_verify, is_valid_ed25519_public_key, ED25519_PUBLIC_KEY_LEN,
    ED25519_SIGNATURE_LEN,
};
use crate::pq_identity::verify_pq_signature;

/// Default server-pinned TLS port for paired Selfware Private-LAN nodes.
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

/// NIST FIPS 204 `ML-DSA-65` context string binding a peer's PQ signature to the derived hybrid session ID.
pub const HYBRID_KEM_TRANSCRIPT_DSA_CONTEXT: &str = "selfware-lan-mtls-hybrid-kem-v1";

/// Domain separator for signed Private-LAN `SyncDeltaEnvelope` v2 transcripts.
pub const LAN_SYNC_ENVELOPE_SIG_DOMAIN: &str = "selfware-lan-sync-envelope-v2";

/// Minimum byte length of an AEAD-encrypted chunk payload (`12 B` nonce + `>= 1 B` ciphertext + `16 B` tag).
pub const MIN_AEAD_CIPHERTEXT_BYTES: usize = 29;

/// Typed fail-closed errors returned by the Private-LAN pinned-TLS sync and offload engine.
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
    /// Cryptographic `ML-KEM-768 + X25519` / `ML-DSA-65` hybrid handshake proof failed verification.
    #[error("post-quantum hybrid handshake proof invalid for peer '{peer_id}': {reason}")]
    PqHybridProofInvalid {
        /// Target peer identifier.
        peer_id: String,
        /// Specific cryptographic verification failure.
        reason: String,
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
    /// Sync delta envelope contained zero ciphertext chunks.
    #[error("sync delta envelope must contain at least one encrypted chunk")]
    EmptySyncEnvelope,
    /// Sync delta chunk ciphertext payload was missing, malformed, too short, or mismatched its digest/size.
    #[error("invalid sync delta chunk ciphertext: {reason}")]
    InvalidCiphertextPayload {
        /// Explanation of the ciphertext validation failure.
        reason: String,
    },
    /// Envelope signature was missing, malformed, or failed Ed25519 verification against the pinned peer key.
    #[error("sync delta envelope signature invalid: {reason}")]
    EnvelopeSignatureInvalid {
        /// Explanation of the signature verification failure.
        reason: String,
    },
    /// Claimed `lan_bytes_transferred` did not match the measured decoded ciphertext byte total.
    #[error("sync delta envelope byte count mismatch: claimed {claimed} B, measured {measured} B")]
    ByteCountMismatch {
        /// Caller-supplied byte count on the envelope.
        claimed: u64,
        /// Sum of verified decoded ciphertext chunk byte lengths.
        measured: u64,
    },
}

/// Explicit network transport boundary mode for Private-LAN vs Sovereign Tailnet pairing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LanTransportMode {
    /// Strict Private-LAN-only default (`allow_tailnet = false`, matching
    /// `formal/SovereignLanMeshAndCrdtBounds.lean` `LM1`): permits ONLY RFC-1918 IPv4
    /// (`10/8`, `172.16/12`, `192.168/16`) and explicit loopback (`127/8`, `::1`);
    /// CGNAT `100.64.0.0/10` and all hostnames (including `*.ts.net`) fail closed.
    #[default]
    StrictLanOnly,
    /// Explicit opt-in Sovereign Tailnet mode (`allow_tailnet = true`): permits RFC-1918,
    /// loopback, Tailscale WireGuard CGNAT (`100.64.0.0/10` excluding Alibaba Cloud IMDS
    /// `100.100.100.200`), and validated MagicDNS `*.ts.net` hostnames over pinned `mtls://`
    /// or `https://` while STILL unconditionally blocking public WAN, cloud IMDS
    /// (`169.254.0.0/16`, `fd00:ec2::254`, `100.100.100.200`), IPv4-mapped IPv6 smuggling,
    /// RFC 5737 TEST-NET, multicast/broadcast, non-`.ts.net` hostnames, and cleartext `http://`.
    SovereignTailnet,
}

impl LanTransportMode {
    /// Returns `true` iff explicit Tailscale overlay (`100.64.0.0/10` & `*.ts.net`) is opted in.
    pub const fn allow_tailnet(self) -> bool {
        matches!(self, Self::SovereignTailnet)
    }
}

/// Policy flags governing Private-LAN vs explicit opt-in Sovereign Tailnet peer validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LanTransportPolicy {
    /// Strict LAN-only default is `false`; set `true` only for explicit `SovereignTailnet` opt-in.
    #[serde(default)]
    pub allow_tailnet: bool,
}

impl LanTransportPolicy {
    /// Strict Private-LAN-only policy (`allow_tailnet = false`).
    pub const STRICT_LAN_ONLY: Self = Self {
        allow_tailnet: false,
    };

    /// Explicit opt-in Sovereign Tailnet policy (`allow_tailnet = true`).
    pub const SOVEREIGN_TAILNET: Self = Self {
        allow_tailnet: true,
    };

    /// Constructs a policy from a [`LanTransportMode`].
    pub const fn from_mode(mode: LanTransportMode) -> Self {
        Self {
            allow_tailnet: mode.allow_tailnet(),
        }
    }
}

/// Classification of an explicitly allowed Private-LAN or opt-in Sovereign Tailnet peer host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LanAddrClass {
    /// Strict RFC-1918 private IPv4 (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`).
    Rfc1918Ipv4,
    /// Explicit IPv4 loopback (`127.0.0.0/8`).
    LoopbackIpv4,
    /// Explicit IPv6 loopback (`::1`).
    LoopbackIpv6,
    /// Explicit opt-in Tailscale WireGuard CGNAT IPv4 (`100.64.0.0/10`, excluding `100.100.100.200` IMDS).
    TailscaleCgnatIpv4,
    /// Explicit opt-in Tailscale MagicDNS hostname (`*.ts.net`, pinned TLS required).
    TailscaleMagicDnsHost,
}

/// Canonical, validated Private-LAN (or opt-in Sovereign Tailnet) peer address proven safe against SSRF and WAN egress.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidatedLanAddr {
    /// Parsed canonical IP address (`None` only for validated `TailscaleMagicDnsHost` `*.ts.net` names).
    pub ip: Option<IpAddr>,
    /// Canonical string formatting (`192.168.1.42`, `::1`, `100.64.1.5`, or `mac-studio.tail1234.ts.net`).
    pub canonical_host: String,
    /// Explicit allowlist class.
    pub class: LanAddrClass,
    /// `true` iff `ip` is strictly within RFC-1918 IPv4 space.
    pub is_rfc1918: bool,
    /// `true` iff `ip` is explicit loopback (`127.0.0.0/8` or `::1`).
    pub is_loopback: bool,
    /// `true` iff this address was authorized under explicit opt-in `SovereignTailnet` (`100.64.0.0/10` or `*.ts.net`).
    #[serde(default)]
    pub is_tailnet: bool,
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

/// Validated server-pinned TLS 1.2/1.3 Private-LAN (or opt-in Sovereign Tailnet) peer endpoint
/// authenticated at the application layer via `Ed25519` / `ML-DSA-65` envelope signatures.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanPeerEndpoint {
    /// Transport scheme (`"mtls"` or `"https"`).
    pub scheme: String,
    /// Validated canonical private-LAN or opt-in Tailscale peer address.
    pub validated_addr: ValidatedLanAddr,
    /// Peer pinned-TLS TCP port (`1..=65535`).
    pub port: u16,
    /// Human-readable device label (e.g., `"Mac Studio M3 Ultra"`).
    pub device_label: String,
    /// Whether explicit `SovereignTailnet` (`100.64.0.0/10` + `*.ts.net`) opt-in was granted (`false` by default).
    #[serde(default)]
    pub allow_tailnet: bool,
}

impl LanPeerEndpoint {
    /// Constructs a validated `mtls://` peer endpoint under strict Private-LAN-only mode (`allow_tailnet = false`).
    pub fn new(
        host: &str,
        port: u16,
        device_label: impl Into<String>,
        pairing_opted_in: bool,
    ) -> Result<Self, LanSyncError> {
        Self::new_with_policy(
            host,
            port,
            device_label,
            pairing_opted_in,
            LanTransportPolicy::STRICT_LAN_ONLY,
        )
    }

    /// Constructs a validated `mtls://` peer endpoint with an explicit [`LanTransportPolicy`]
    /// (`allow_tailnet = false` strict LAN default vs `allow_tailnet = true` Sovereign Tailnet opt-in).
    pub fn new_with_policy(
        host: &str,
        port: u16,
        device_label: impl Into<String>,
        pairing_opted_in: bool,
        policy: LanTransportPolicy,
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
        let validated_addr = validate_private_lan_host_with_policy(host, policy)?;
        Ok(Self {
            scheme: "mtls".to_string(),
            validated_addr,
            port,
            device_label: label.trim().to_string(),
            allow_tailnet: policy.allow_tailnet,
        })
    }

    /// Parses and validates a peer URI (`mtls://192.168.1.42:8443`, `https://[::1]:8443`, or bare IP:port)
    /// under strict Private-LAN-only mode (`allow_tailnet = false`).
    ///
    /// Validates the host IP before checking the transport scheme so cloud IMDS / SSRF attempts
    /// over `http://169.254.169.254/...` always surface their primary SSRF rejection cause.
    pub fn parse_uri(
        uri: &str,
        device_label: impl Into<String>,
        pairing_opted_in: bool,
    ) -> Result<Self, LanSyncError> {
        Self::parse_uri_with_policy(
            uri,
            device_label,
            pairing_opted_in,
            LanTransportPolicy::STRICT_LAN_ONLY,
        )
    }

    /// Parses and validates a peer URI using an explicit [`LanTransportMode`] (`StrictLanOnly` or `SovereignTailnet`).
    pub fn parse_uri_with_mode(
        uri: &str,
        device_label: impl Into<String>,
        pairing_opted_in: bool,
        mode: LanTransportMode,
    ) -> Result<Self, LanSyncError> {
        Self::parse_uri_with_policy(
            uri,
            device_label,
            pairing_opted_in,
            LanTransportPolicy::from_mode(mode),
        )
    }

    /// Parses and validates a peer URI using an explicit [`LanTransportPolicy`].
    ///
    /// Non-loopback cleartext `http://` is ALWAYS rejected fail-closed even when `allow_tailnet == true`.
    pub fn parse_uri_with_policy(
        uri: &str,
        device_label: impl Into<String>,
        pairing_opted_in: bool,
        policy: LanTransportPolicy,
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
        let validated_addr = validate_private_lan_host_with_policy(host_part, policy)?;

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
            allow_tailnet: policy.allow_tailnet,
        })
    }

    /// Formats the canonical mTLS/HTTPS URI (`mtls://192.168.1.42:8443`, `mtls://[::1]:8443`, or `https://mac.tail.ts.net:8443`).
    pub fn canonical_uri(&self) -> String {
        match self.validated_addr.ip {
            Some(IpAddr::V4(v4)) => format!("{}://{}:{}", self.scheme, v4, self.port),
            Some(IpAddr::V6(v6)) => format!("{}://[{}]:{}", self.scheme, v6, self.port),
            None => format!(
                "{}://{}:{}",
                self.scheme, self.validated_addr.canonical_host, self.port
            ),
        }
    }
}

/// Validates that `host` is strictly an allowed Private-LAN IP literal (`allow_tailnet = false`):
/// explicit RFC-1918 IPv4 (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`) or
/// explicit loopback (`127.0.0.0/8`, `::1`).
///
/// Unwraps IPv4-mapped IPv6 (`::ffff:a.b.c.d`) and deprecated IPv4-compatible IPv6
/// (`::a.b.c.d`) first so cloud IMDS (`::ffff:169.254.169.254`), RFC 5737 TEST-NET
/// (`::ffff:203.0.113.x`), CGNAT, and WAN smuggling attempts are explicitly diagnosed
/// and rejected fail-closed.
pub fn validate_private_lan_ip(host: &str) -> Result<ValidatedLanAddr, LanSyncError> {
    validate_private_lan_host_with_policy(host, LanTransportPolicy::STRICT_LAN_ONLY)
}

/// Validates `host` against either strict Private-LAN-only (`allow_tailnet = false`) or explicit
/// opt-in `SovereignTailnet` (`allow_tailnet = true`, additionally permitting `100.64.0.0/10`
/// excluding Alibaba Cloud IMDS `100.100.100.200`, and canonical `*.ts.net` MagicDNS hostnames).
pub fn validate_private_lan_host_with_policy(
    host: &str,
    policy: LanTransportPolicy,
) -> Result<ValidatedLanAddr, LanSyncError> {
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
        return classify_ipv6_addr(trimmed, v6, policy);
    }

    if was_bracketed {
        return Err(LanSyncError::MalformedEndpoint {
            reason: "bracketed literal is only valid for IPv6 addresses".to_string(),
        });
    }

    // Check canonical decimal IPv4.
    if let Ok(v4) = Ipv4Addr::from_str(unwrapped) {
        return classify_ipv4_addr(trimmed, v4, policy);
    }

    // Reject non-canonical octal, hex, decimal-integer, or shortened IPv4 obfuscation explicitly.
    if looks_like_obfuscated_numeric_ip(unwrapped) {
        return Err(LanSyncError::MalformedEndpoint {
            reason: format!(
                "non-canonical octal/hex/integer IP obfuscation '{trimmed}' is forbidden"
            ),
        });
    }

    // Explicit opt-in SovereignTailnet permits canonical Tailscale MagicDNS `*.ts.net` hostnames.
    if policy.allow_tailnet && is_valid_tailscale_magic_dns_host(unwrapped) {
        return Ok(ValidatedLanAddr {
            ip: None,
            canonical_host: unwrapped.to_ascii_lowercase(),
            class: LanAddrClass::TailscaleMagicDnsHost,
            is_rfc1918: false,
            is_loopback: false,
            is_tailnet: true,
        });
    }

    // All other DNS hostnames (public domains, `.local`, and `.ts.net` in strict LAN mode) fail closed.
    Err(LanSyncError::PublicWanOrHostnameBlocked {
        host: trimmed.to_string(),
    })
}

/// Classifies an IPv4 address against explicit hard-deny ranges and the allowlist for `policy`.
fn classify_ipv4_addr(
    original_host: &str,
    v4: Ipv4Addr,
    policy: LanTransportPolicy,
) -> Result<ValidatedLanAddr, LanSyncError> {
    if let Some(err) = deny_reason_for_ipv4(original_host, v4, false, policy) {
        return Err(err);
    }
    if is_strict_rfc1918_ipv4(v4) {
        return Ok(ValidatedLanAddr {
            ip: Some(IpAddr::V4(v4)),
            canonical_host: v4.to_string(),
            class: LanAddrClass::Rfc1918Ipv4,
            is_rfc1918: true,
            is_loopback: false,
            is_tailnet: false,
        });
    }
    if is_strict_loopback_ipv4(v4) {
        return Ok(ValidatedLanAddr {
            ip: Some(IpAddr::V4(v4)),
            canonical_host: v4.to_string(),
            class: LanAddrClass::LoopbackIpv4,
            is_rfc1918: false,
            is_loopback: true,
            is_tailnet: false,
        });
    }
    if policy.allow_tailnet && is_tailscale_cgnat_ipv4(v4) {
        return Ok(ValidatedLanAddr {
            ip: Some(IpAddr::V4(v4)),
            canonical_host: v4.to_string(),
            class: LanAddrClass::TailscaleCgnatIpv4,
            is_rfc1918: false,
            is_loopback: false,
            is_tailnet: true,
        });
    }
    Err(LanSyncError::PublicWanOrHostnameBlocked {
        host: original_host.to_string(),
    })
}

/// Classifies an IPv6 address, unwrapping IPv4-mapped / IPv4-compatible forms first.
fn classify_ipv6_addr(
    original_host: &str,
    v6: Ipv6Addr,
    policy: LanTransportPolicy,
) -> Result<ValidatedLanAddr, LanSyncError> {
    if v6 == Ipv6Addr::LOCALHOST {
        return Ok(ValidatedLanAddr {
            ip: Some(IpAddr::V6(v6)),
            canonical_host: "::1".to_string(),
            class: LanAddrClass::LoopbackIpv6,
            is_rfc1918: false,
            is_loopback: true,
            is_tailnet: false,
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
        if let Some(err) = deny_reason_for_ipv4(original_host, mapped_v4, true, policy) {
            return Err(err);
        }
        // Reject even RFC-1918/loopback/Tailscale IPv4-mapped IPv6 literals to eliminate dual-stack parser differentials.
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
        if let Some(err) = deny_reason_for_ipv4(original_host, compat_v4, true, policy) {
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
        if let Some(err) = deny_reason_for_ipv4(original_host, embedded_v4, true, policy) {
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
fn deny_reason_for_ipv4(
    original_host: &str,
    v4: Ipv4Addr,
    via_v6: bool,
    policy: LanTransportPolicy,
) -> Option<LanSyncError> {
    let [a, b, c, d] = v4.octets();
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
        if !policy.allow_tailnet {
            return Some(LanSyncError::CgnatBlocked {
                host: original_host.to_string(),
            });
        }
        // Even in SovereignTailnet mode, Alibaba Cloud IMDS (100.100.100.200) is unconditionally blocked!
        if b == 100 && c == 100 && d == 200 {
            return Some(LanSyncError::CloudMetadataImdsBlocked {
                host: original_host.to_string(),
                range: format!("100.100.100.200/32 (Alibaba Cloud IMDS){suffix}"),
            });
        }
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
    // If embedded in IPv6 and not RFC-1918/loopback (or Tailscale CGNAT when opted in), classify as public WAN directly.
    let allowed_embedded = is_strict_rfc1918_ipv4(v4)
        || is_strict_loopback_ipv4(v4)
        || (policy.allow_tailnet && is_tailscale_cgnat_ipv4(v4));
    if via_v6 && !allowed_embedded {
        return Some(LanSyncError::PublicWanOrHostnameBlocked {
            host: original_host.to_string(),
        });
    }
    None
}

/// Returns `true` strictly for Tailscale CGNAT IPv4 (`100.64.0.0/10`) excluding Alibaba Cloud IMDS (`100.100.100.200`).
const fn is_tailscale_cgnat_ipv4(v4: Ipv4Addr) -> bool {
    let [a, b, c, d] = v4.octets();
    a == 100 && b >= 64 && b <= 127 && !(b == 100 && c == 100 && d == 200)
}

/// Returns `true` iff `host` is a syntactically canonical Tailscale MagicDNS hostname (`*.ts.net`).
fn is_valid_tailscale_magic_dns_host(host: &str) -> bool {
    let lower = host.to_ascii_lowercase();
    if lower.len() > 253
        || !lower.ends_with(".ts.net")
        || lower.starts_with('.')
        || lower.contains("..")
    {
        return false;
    }
    let labels: Vec<&str> = lower.split('.').collect();
    if labels.len() < 3 {
        return false;
    }
    labels.iter().all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    })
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

/// Detects whitespace, ASCII controls, zero-width characters, CGJ, invisible fillers,
/// variation selectors, or Unicode BiDi override scalars.
fn contains_forbidden_control_or_bidi(s: &str) -> bool {
    s.chars().any(|ch| {
        let cp = ch as u32;
        ch.is_control()
            || ch.is_whitespace()
            || matches!(
                cp,
                0x00AD
                    | 0x034F
                    | 0x061C
                    | 0x115F..=0x1160
                    | 0x17B4..=0x17B5
                    | 0x180E
                    | 0x200B..=0x200F
                    | 0x202A..=0x202E
                    | 0x2060..=0x206F
                    | 0x3164
                    | 0xFE00..=0xFE0F
                    | 0xFEFF
                    | 0xFFA0
                    | 0xE0000..=0xE007F
                    | 0xE0100..=0xE01EF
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

fn parse_ed25519_verifying_key_hex(
    raw: &str,
) -> Result<([u8; ED25519_PUBLIC_KEY_LEN], String), LanSyncError> {
    let norm = raw.trim().to_ascii_lowercase();
    if norm.len() != ED25519_PUBLIC_KEY_LEN * 2 || !norm.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(LanSyncError::InvalidTrustPin {
            reason: "peer_signing_pubkey_hex must be 64 hexadecimal characters (32-byte Ed25519 public key)".to_string(),
        });
    }
    let decoded = hex::decode(&norm).map_err(|_| LanSyncError::InvalidTrustPin {
        reason: "peer_signing_pubkey_hex failed hex decoding".to_string(),
    })?;
    let mut pk = [0u8; ED25519_PUBLIC_KEY_LEN];
    pk.copy_from_slice(&decoded);
    if !is_valid_ed25519_public_key(&pk) {
        return Err(LanSyncError::InvalidTrustPin {
            reason: "peer_signing_pubkey_hex is non-canonical or small-order Ed25519 key"
                .to_string(),
        });
    }
    Ok((pk, norm))
}

fn decode_and_verify_chunk_ciphertext(chunk: &SyncDeltaChunk) -> Result<usize, LanSyncError> {
    if chunk.record_id.trim().is_empty() {
        return Err(LanSyncError::InvalidCiphertextPayload {
            reason: "chunk record_id must not be empty".to_string(),
        });
    }
    let ct_hex = chunk.ciphertext_hex.trim();
    if ct_hex.is_empty() {
        return Err(LanSyncError::InvalidCiphertextPayload {
            reason: format!("chunk '{}' is missing ciphertext_hex", chunk.record_id),
        });
    }
    if !ct_hex.len().is_multiple_of(2) || !ct_hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(LanSyncError::InvalidCiphertextPayload {
            reason: format!(
                "chunk '{}' has malformed hex in ciphertext_hex",
                chunk.record_id
            ),
        });
    }
    let decoded = hex::decode(ct_hex).map_err(|_| LanSyncError::InvalidCiphertextPayload {
        reason: format!(
            "chunk '{}' ciphertext_hex failed hex decoding",
            chunk.record_id
        ),
    })?;
    if decoded.len() < MIN_AEAD_CIPHERTEXT_BYTES {
        return Err(LanSyncError::InvalidCiphertextPayload {
            reason: format!(
                "chunk '{}' ciphertext length {} B is shorter than minimum AEAD envelope ({} B)",
                chunk.record_id,
                decoded.len(),
                MIN_AEAD_CIPHERTEXT_BYTES
            ),
        });
    }
    let expected_sha = normalize_sha256_hex(&chunk.ciphertext_sha256, false).map_err(|_| {
        LanSyncError::InvalidCiphertextPayload {
            reason: format!(
                "chunk '{}' has invalid 64-hex ciphertext_sha256",
                chunk.record_id
            ),
        }
    })?;
    let actual_sha = hex::encode(Sha256::digest(&decoded));
    if !constant_time_eq(actual_sha.as_bytes(), expected_sha.as_bytes()) {
        return Err(LanSyncError::InvalidCiphertextPayload {
            reason: format!(
                "chunk '{}' ciphertext_sha256 does not match SHA-256(ciphertext)",
                chunk.record_id
            ),
        });
    }
    if chunk.ciphertext_bytes != decoded.len() as u64 {
        return Err(LanSyncError::InvalidCiphertextPayload {
            reason: format!(
                "chunk '{}' claimed ciphertext_bytes={} does not match actual {} B",
                chunk.record_id,
                chunk.ciphertext_bytes,
                decoded.len()
            ),
        });
    }
    Ok(decoded.len())
}

/// Builds the canonical domain-separated transcript signed by the peer's pinned Ed25519 key
/// for [`SyncDeltaEnvelope`].
pub fn build_sync_envelope_transcript(
    peer_id: &str,
    session_epoch: u64,
    sequence_nonce: u64,
    merkle_root_sha256: &str,
    measured_ciphertext_bytes: u64,
) -> String {
    format!(
        "{LAN_SYNC_ENVELOPE_SIG_DOMAIN}|{}|{session_epoch}|{sequence_nonce}|{}|{measured_ciphertext_bytes}",
        peer_id.trim(),
        merkle_root_sha256.trim().to_ascii_lowercase(),
    )
}

/// Cryptographic proof of an application-layer `ML-KEM-768 + X25519` hybrid key agreement bound
/// to the presented peer X.509 certificate DER and (when pinned) authenticated by `ML-DSA-65`
/// over the derived hybrid session ID.
///
/// # Sealed Proof Invariant
/// All fields and raw-secret constructors are sealed (`#[cfg(test)] pub(crate)`) so external or
/// production callers cannot fabricate a [`VerifiedHybridKemTranscriptProof`] from arbitrary
/// caller-supplied certificate bytes or secret arrays. Proof construction must only be exposed
/// once bound directly inside an authenticated KEM/TLS handshake implementation, and this type is
/// never evidence of a TLS-layer PQ-mTLS handshake.
#[derive(Clone)]
pub struct VerifiedHybridKemTranscriptProof {
    /// Lowercase 64-hex-char SHA-256 fingerprint of the local node's TLS certificate.
    local_cert_sha256: String,
    /// Raw DER-encoded leaf X.509 certificate presented by the peer (`SHA-256` must match `presented_cert_sha256`).
    client_cert_der: Vec<u8>,
    /// Non-zero 32-byte `ML-KEM-768` shared secret (zeroized on drop).
    ml_kem_768_shared_secret: Zeroizing<[u8; 32]>,
    /// Non-zero 32-byte `X25519` shared secret (zeroized on drop).
    x25519_shared_secret: Zeroizing<[u8; 32]>,
    /// Optional `1,952 B` NIST FIPS 204 `ML-DSA-65` verifying key (`SHA-256` checked against `pq_dsa_verifying_key_sha256` when pinned).
    pq_dsa_verifying_key: Option<Vec<u8>>,
    /// Optional `3,309 B` NIST FIPS 204 `ML-DSA-65` signature over the derived hybrid session ID with [`HYBRID_KEM_TRANSCRIPT_DSA_CONTEXT`].
    pq_dsa_signature: Option<Vec<u8>>,
}

impl std::fmt::Debug for VerifiedHybridKemTranscriptProof {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VerifiedHybridKemTranscriptProof")
            .field("local_cert_sha256", &self.local_cert_sha256)
            .field("client_cert_der_len", &self.client_cert_der.len())
            .field("ml_kem_768_shared_secret", &"<redacted-zeroizing>")
            .field("x25519_shared_secret", &"<redacted-zeroizing>")
            .field(
                "has_pq_dsa_verifying_key",
                &self.pq_dsa_verifying_key.is_some(),
            )
            .field("has_pq_dsa_signature", &self.pq_dsa_signature.is_some())
            .finish()
    }
}

impl VerifiedHybridKemTranscriptProof {
    /// Construct a hybrid KEM transcript proof binding `local_cert_sha256`, peer `client_cert_der`,
    /// `ml_kem_768_shared_secret`, and `x25519_shared_secret`.
    ///
    /// Sealed to `#[cfg(test)] pub(crate)` so non-test callers cannot label caller-provided secret
    /// arrays as verified until proof construction is bound inside a live authenticated KEM/TLS
    /// handshake.
    #[cfg(test)]
    pub(crate) fn new(
        local_cert_sha256: impl Into<String>,
        client_cert_der: Vec<u8>,
        ml_kem_768_shared_secret: [u8; 32],
        x25519_shared_secret: [u8; 32],
    ) -> Self {
        Self {
            local_cert_sha256: local_cert_sha256.into(),
            client_cert_der,
            ml_kem_768_shared_secret: Zeroizing::new(ml_kem_768_shared_secret),
            x25519_shared_secret: Zeroizing::new(x25519_shared_secret),
            pq_dsa_verifying_key: None,
            pq_dsa_signature: None,
        }
    }

    /// Attach an `ML-DSA-65` verifying key and signature over the derived hybrid session ID.
    #[cfg(test)]
    pub(crate) fn with_pq_dsa_signature(
        mut self,
        verifying_key: Vec<u8>,
        signature: Vec<u8>,
    ) -> Self {
        self.pq_dsa_verifying_key = Some(verifying_key);
        self.pq_dsa_signature = Some(signature);
        self
    }
}

/// Result of verifying server-pinned TLS 1.2/1.3 certificate pinning + application-layer
/// `ML-KEM-768` + `X25519` / `Ed25519` / `ML-DSA-65` session proof against a [`LanPeerTrustPin`]
/// (not a TLS-layer client-authenticated hybrid PQ-mTLS handshake).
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
    /// Pinned lowercase 64-hex-char SHA-256 fingerprint of the peer's server TLS X.509 certificate.
    pub cert_sha256_pin: String,
    /// Pinned lowercase 64-hex-char canonical Ed25519 public key used to authenticate sync envelopes.
    pub peer_signing_pubkey_hex: String,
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
    /// Creates a validated [`LanPeerTrustPin`] enforcing non-zero SHA-256 pinning, canonical
    /// Ed25519 verifying-key pinning, and non-empty capability scopes.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        peer_id: impl Into<String>,
        device_name: impl Into<String>,
        cert_sha256_pin: &str,
        peer_signing_pubkey_hex: &str,
        pq_hybrid_kem_required: bool,
        allowed_scopes: impl IntoIterator<Item = LanCapabilityScope>,
        paired_at_unix_secs: u64,
        session_epoch: u64,
    ) -> Result<Self, LanSyncError> {
        let peer_id = peer_id.into().trim().to_string();
        if peer_id.is_empty() || peer_id.contains('|') {
            return Err(LanSyncError::InvalidTrustPin {
                reason: "peer_id must not be empty or contain '|'".to_string(),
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
        let (_pk, normalized_signing_pk) =
            parse_ed25519_verifying_key_hex(peer_signing_pubkey_hex)?;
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
            peer_signing_pubkey_hex: normalized_signing_pk,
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

    /// Verifies a peer's presented TLS leaf certificate pin, optional cryptographic
    /// `ML-KEM-768 + X25519` / `ML-DSA-65` hybrid proof, and capability scope.
    ///
    /// Sets `pq_hybrid_verified = true` **ONLY** when `hybrid_proof` is `Some(proof)` and passes:
    /// 1. Non-empty `client_cert_der` whose `SHA-256` matches `presented_cert_sha256` (and pinned `cert_sha256_pin`) in constant time;
    /// 2. Non-zero `ml_kem_768_shared_secret` and non-zero `x25519_shared_secret`, deriving the transcript-bound hybrid session ID;
    /// 3. Whenever `self.pq_dsa_verifying_key_sha256` is pinned (or a PQ DSA key/signature is supplied),
    ///    constant-time `SHA-256(pq_dsa_verifying_key)` match and cryptographic `ML-DSA-65` signature
    ///    verification over the derived hybrid session ID under [`HYBRID_KEM_TRANSCRIPT_DSA_CONTEXT`].
    pub fn verify_handshake_with_hybrid_proof(
        &self,
        presented_cert_sha256: &str,
        hybrid_proof: Option<&VerifiedHybridKemTranscriptProof>,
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

        let pq_hybrid_verified = match hybrid_proof {
            Some(proof) => {
                if proof.client_cert_der.is_empty() {
                    return Err(LanSyncError::PqHybridProofInvalid {
                        peer_id: self.peer_id.clone(),
                        reason: "client_cert_der must not be empty".to_string(),
                    });
                }
                let actual_cert_sha = hex::encode(Sha256::digest(&proof.client_cert_der));
                if !constant_time_eq(actual_cert_sha.as_bytes(), presented_pin.as_bytes()) {
                    return Err(LanSyncError::CertPinMismatch {
                        peer_id: self.peer_id.clone(),
                        expected_prefix: presented_pin[..8].to_string(),
                        presented_prefix: actual_cert_sha[..8].to_string(),
                    });
                }
                let session_id = self.derive_hybrid_session_id(
                    &proof.local_cert_sha256,
                    &proof.ml_kem_768_shared_secret,
                    &proof.x25519_shared_secret,
                )?;
                if let Some(ref pinned_vk_sha_raw) = self.pq_dsa_verifying_key_sha256 {
                    let pinned_vk_sha = normalize_sha256_hex(pinned_vk_sha_raw, true)?;
                    let (Some(ref vk_bytes), Some(ref sig_bytes)) =
                        (&proof.pq_dsa_verifying_key, &proof.pq_dsa_signature)
                    else {
                        return Err(LanSyncError::PqHybridProofInvalid {
                            peer_id: self.peer_id.clone(),
                            reason: "pinned pq_dsa_verifying_key_sha256 requires ML-DSA-65 verifying key and signature".to_string(),
                        });
                    };
                    let actual_vk_sha = hex::encode(Sha256::digest(vk_bytes));
                    if !constant_time_eq(actual_vk_sha.as_bytes(), pinned_vk_sha.as_bytes()) {
                        return Err(LanSyncError::PqHybridProofInvalid {
                            peer_id: self.peer_id.clone(),
                            reason: "ML-DSA-65 verifying key SHA-256 does not match pinned pq_dsa_verifying_key_sha256".to_string(),
                        });
                    }
                    let sig_ok = verify_pq_signature(
                        vk_bytes,
                        session_id.as_bytes(),
                        HYBRID_KEM_TRANSCRIPT_DSA_CONTEXT,
                        sig_bytes,
                    )
                    .map_err(|e| LanSyncError::PqHybridProofInvalid {
                        peer_id: self.peer_id.clone(),
                        reason: format!("ML-DSA-65 verification error: {e}"),
                    })?;
                    if !sig_ok {
                        return Err(LanSyncError::PqHybridProofInvalid {
                            peer_id: self.peer_id.clone(),
                            reason: "ML-DSA-65 signature over derived hybrid session ID is invalid"
                                .to_string(),
                        });
                    }
                } else if proof.pq_dsa_verifying_key.is_some() || proof.pq_dsa_signature.is_some() {
                    let (Some(ref vk_bytes), Some(ref sig_bytes)) =
                        (&proof.pq_dsa_verifying_key, &proof.pq_dsa_signature)
                    else {
                        return Err(LanSyncError::PqHybridProofInvalid {
                            peer_id: self.peer_id.clone(),
                            reason: "incomplete ML-DSA-65 hybrid proof (both verifying key and signature are required)".to_string(),
                        });
                    };
                    let sig_ok = verify_pq_signature(
                        vk_bytes,
                        session_id.as_bytes(),
                        HYBRID_KEM_TRANSCRIPT_DSA_CONTEXT,
                        sig_bytes,
                    )
                    .map_err(|e| LanSyncError::PqHybridProofInvalid {
                        peer_id: self.peer_id.clone(),
                        reason: format!("ML-DSA-65 verification error: {e}"),
                    })?;
                    if !sig_ok {
                        return Err(LanSyncError::PqHybridProofInvalid {
                            peer_id: self.peer_id.clone(),
                            reason: "ML-DSA-65 signature over derived hybrid session ID is invalid"
                                .to_string(),
                        });
                    }
                }
                true
            }
            None => {
                if self.pq_hybrid_kem_required || self.pq_dsa_verifying_key_sha256.is_some() {
                    return Err(LanSyncError::PqHybridRequired {
                        peer_id: self.peer_id.clone(),
                    });
                }
                false
            }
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

    /// Verifies a peer's presented leaf certificate pin and capability scope when no cryptographic
    /// `ML-KEM-768 + X25519` / `ML-DSA-65` hybrid proof is supplied.
    ///
    /// Because a bare caller-supplied boolean `_pq_hybrid_negotiated` carries zero cryptographic
    /// proof (`AGENTS.md` Rule 3):
    /// - If `self.pq_hybrid_kem_required` (or `self.pq_dsa_verifying_key_sha256.is_some()`),
    ///   fails closed with [`LanSyncError::PqHybridRequired`];
    /// - Otherwise ALWAYS sets `pq_hybrid_verified: false` (never echoing an unverified boolean as
    ///   `pq_hybrid_verified: true`).
    pub fn verify_handshake(
        &self,
        presented_cert_sha256: &str,
        _pq_hybrid_negotiated: bool,
        required_scope: LanCapabilityScope,
    ) -> Result<HandshakeVerification, LanSyncError> {
        self.verify_handshake_with_hybrid_proof(presented_cert_sha256, None, required_scope)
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
    /// Lowercase hex-encoded AEAD ciphertext bytes (`>= 29 B`: `12 B` nonce + `>= 1 B` payload + `16 B` tag).
    pub ciphertext_hex: String,
    /// Lowercase 64-hex-char SHA-256 digest of the encrypted payload ciphertext.
    pub ciphertext_sha256: String,
    /// Exact measured ciphertext payload size in bytes.
    pub ciphertext_bytes: u64,
    /// Explicit indicator that this record was blocked from LAN sync due to `L3_BURNABLE`.
    pub sync_blocked_burnable: bool,
}

impl SyncDeltaChunk {
    /// Constructs a validated [`SyncDeltaChunk`] directly from raw AEAD `ciphertext` bytes
    /// (`>= 29 B`: `12 B` nonce + `>= 1 B` encrypted payload + `16 B` tag), computing
    /// `ciphertext_hex`, `ciphertext_sha256`, and measured `ciphertext_bytes`.
    pub fn from_ciphertext(
        record_id: impl Into<String>,
        kind: SyncDeltaKind,
        privacy_tier: RecordPrivacyTier,
        hlc_timestamp_ms: u64,
        ciphertext: &[u8],
    ) -> Result<Self, LanSyncError> {
        let record_id = record_id.into().trim().to_string();
        if record_id.is_empty() {
            return Err(LanSyncError::OffloadPayloadInvalid {
                reason: "record_id must not be empty".to_string(),
            });
        }
        if ciphertext.len() < MIN_AEAD_CIPHERTEXT_BYTES {
            return Err(LanSyncError::InvalidCiphertextPayload {
                reason: format!(
                    "chunk '{record_id}' ciphertext length {} B is shorter than minimum AEAD envelope ({MIN_AEAD_CIPHERTEXT_BYTES} B)",
                    ciphertext.len()
                ),
            });
        }
        let ciphertext_hex = hex::encode(ciphertext);
        let ciphertext_sha256 = hex::encode(Sha256::digest(ciphertext));
        Ok(Self {
            record_id,
            kind,
            privacy_tier,
            hlc_timestamp_ms,
            ciphertext_hex,
            ciphertext_sha256,
            ciphertext_bytes: ciphertext.len() as u64,
            sync_blocked_burnable: !privacy_tier.is_lan_sync_eligible(),
        })
    }

    /// Constructs a validated sync delta chunk from hex-encoded AEAD `ciphertext_hex`, verifying
    /// `ciphertext_sha256 == SHA-256(ciphertext)` and `ciphertext_bytes == ciphertext.len() as u64`.
    pub fn new(
        record_id: impl Into<String>,
        kind: SyncDeltaKind,
        privacy_tier: RecordPrivacyTier,
        hlc_timestamp_ms: u64,
        ciphertext_hex: &str,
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
        let candidate = Self {
            record_id,
            kind,
            privacy_tier,
            hlc_timestamp_ms,
            ciphertext_hex: ciphertext_hex.trim().to_ascii_lowercase(),
            ciphertext_sha256: digest,
            ciphertext_bytes,
            sync_blocked_burnable: !privacy_tier.is_lan_sync_eligible(),
        };
        let _ = decode_and_verify_chunk_ciphertext(&candidate)?;
        Ok(candidate)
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

/// Encrypted vault & Micro-App Merkle/CRDT sync envelope transmitted over Private-LAN
/// server-pinned TLS 1.2/1.3 and authenticated via application-layer `Ed25519` / `ML-DSA-65` signatures.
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
    /// Non-empty encrypted CRDT delta chunks (guaranteed free of `L3Burnable`).
    pub chunks: Vec<SyncDeltaChunk>,
    /// Lowercase 128-hex-char 64-byte Ed25519 signature over [`build_sync_envelope_transcript`].
    pub envelope_signature_hex: String,
    /// Mandatory SHA-256 digest of `envelope_signature_hex` raw 64-byte signature (`Some(sha256_hex(sig))`).
    pub pq_receipt_signature_sha256: Option<String>,
    /// Measured Private-LAN AEAD ciphertext payload byte total across `chunks`.
    pub lan_bytes_transferred: u64,
    /// Internet/WAN cloud egress bytes — MUST equal `0`.
    pub wan_egress_bytes: u64,
    /// Must be `false` on any transmitted envelope (`true` indicates burnable refusal).
    pub sync_blocked_burnable: bool,
}

impl SyncDeltaEnvelope {
    /// Builds and cryptographically signs a verified [`SyncDeltaEnvelope`] using the peer's
    /// 32-byte Ed25519 `signing_secret_key`, refusing empty `chunks`, malformed ciphertexts, or
    /// any [`RecordPrivacyTier::L3Burnable`] chunk.
    pub fn build(
        peer_id: impl Into<String>,
        session_epoch: u64,
        sequence_nonce: u64,
        chunks: Vec<SyncDeltaChunk>,
        signing_secret_key: &[u8; 32],
    ) -> Result<Self, LanSyncError> {
        let peer_id = peer_id.into().trim().to_string();
        if peer_id.is_empty() || peer_id.contains('|') {
            return Err(LanSyncError::InvalidTrustPin {
                reason: "envelope peer_id must not be empty or contain '|'".to_string(),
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
        }
        if chunks.is_empty() {
            return Err(LanSyncError::EmptySyncEnvelope);
        }

        let mut measured_lan_bytes = 0u64;
        for chunk in &chunks {
            let ct_len = decode_and_verify_chunk_ciphertext(chunk)?;
            measured_lan_bytes =
                measured_lan_bytes
                    .checked_add(ct_len as u64)
                    .ok_or_else(|| LanSyncError::InvalidCiphertextPayload {
                        reason: "total measured ciphertext bytes overflowed u64".to_string(),
                    })?;
        }

        let merkle_root_sha256 = compute_merkle_root(&chunks);
        let transcript = build_sync_envelope_transcript(
            &peer_id,
            session_epoch,
            sequence_nonce,
            &merkle_root_sha256,
            measured_lan_bytes,
        );
        let sig_bytes = ed25519_sign(signing_secret_key, transcript.as_bytes());
        let envelope_signature_hex = hex::encode(sig_bytes);
        let sig_sha256 = hex::encode(Sha256::digest(sig_bytes));

        Ok(Self {
            peer_id,
            session_epoch,
            sequence_nonce,
            merkle_root_sha256,
            chunks,
            envelope_signature_hex,
            pq_receipt_signature_sha256: Some(sig_sha256),
            lan_bytes_transferred: measured_lan_bytes,
            wan_egress_bytes: 0,
            sync_blocked_burnable: false,
        })
    }

    /// Verifies an incoming [`SyncDeltaEnvelope`] fail-closed before advancing `replay_guard`.
    ///
    /// Enforces:
    /// 1. `wan_egress_bytes == 0`
    /// 2. Zero `L3Burnable` chunks and `sync_blocked_burnable == false`
    /// 3. Non-empty `chunks`, valid hex AEAD `ciphertext_hex` (`>= 29 B`), constant-time
    ///    `SHA-256(ciphertext)` match, exact `ciphertext_bytes`, and exact measured
    ///    `lan_bytes_transferred`
    /// 4. Constant-time cert pin match + PQ hybrid + `VaultDeltaSync` scope + pinned Ed25519 key
    /// 5. Exact `session_epoch` match and deterministic SHA-256 Merkle root match
    /// 6. Mandatory Ed25519 `envelope_signature_hex` + `pq_receipt_signature_sha256` verification
    ///    over [`build_sync_envelope_transcript`]
    /// 7. Strict monotonic replay-nonce check (advanced ONLY after steps 1–6 succeed)
    ///
    /// Verifies an incoming [`SyncDeltaEnvelope`] without a cryptographic hybrid KEM proof
    /// (`pq_hybrid_verified` is strictly `false`; fails closed with [`LanSyncError::PqHybridRequired`]
    /// when `pin.pq_hybrid_kem_required == true`).
    pub fn verify(
        &self,
        pin: &LanPeerTrustPin,
        presented_cert_sha256: &str,
        _pq_hybrid_negotiated: bool,
        replay_guard: &mut PeerReplayGuard,
    ) -> Result<SyncVerificationReceipt, LanSyncError> {
        self.verify_with_hybrid_proof(pin, presented_cert_sha256, None, replay_guard)
    }

    /// Verifies an incoming [`SyncDeltaEnvelope`] fail-closed with an optional cryptographic
    /// [`VerifiedHybridKemTranscriptProof`] before advancing `replay_guard`.
    pub fn verify_with_hybrid_proof(
        &self,
        pin: &LanPeerTrustPin,
        presented_cert_sha256: &str,
        hybrid_proof: Option<&VerifiedHybridKemTranscriptProof>,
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
        if self.chunks.is_empty() {
            return Err(LanSyncError::EmptySyncEnvelope);
        }

        let mut measured_lan_bytes = 0u64;
        for chunk in &self.chunks {
            let ct_len = decode_and_verify_chunk_ciphertext(chunk)?;
            measured_lan_bytes =
                measured_lan_bytes
                    .checked_add(ct_len as u64)
                    .ok_or_else(|| LanSyncError::InvalidCiphertextPayload {
                        reason: "total measured ciphertext bytes overflowed u64".to_string(),
                    })?;
        }
        if self.lan_bytes_transferred != measured_lan_bytes {
            return Err(LanSyncError::ByteCountMismatch {
                claimed: self.lan_bytes_transferred,
                measured: measured_lan_bytes,
            });
        }

        if self.peer_id.trim().is_empty()
            || self.peer_id.contains('|')
            || self.peer_id != pin.peer_id
        {
            return Err(LanSyncError::InvalidTrustPin {
                reason: format!(
                    "envelope peer_id '{}' does not match trust pin '{}'",
                    self.peer_id, pin.peer_id
                ),
            });
        }
        let (pin_ed25519_pk, _) = parse_ed25519_verifying_key_hex(&pin.peer_signing_pubkey_hex)?;
        let handshake = pin.verify_handshake_with_hybrid_proof(
            presented_cert_sha256,
            hybrid_proof,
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

        let sig_norm = self.envelope_signature_hex.trim().to_ascii_lowercase();
        if sig_norm.len() != ED25519_SIGNATURE_LEN * 2
            || !sig_norm.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(LanSyncError::EnvelopeSignatureInvalid {
                reason: "envelope_signature_hex must be 128 hexadecimal characters (64-byte Ed25519 signature)".to_string(),
            });
        }
        let sig_vec =
            hex::decode(&sig_norm).map_err(|_| LanSyncError::EnvelopeSignatureInvalid {
                reason: "envelope_signature_hex failed hex decoding".to_string(),
            })?;
        let mut sig_bytes = [0u8; ED25519_SIGNATURE_LEN];
        sig_bytes.copy_from_slice(&sig_vec);

        let Some(ref raw_sig_sha) = self.pq_receipt_signature_sha256 else {
            return Err(LanSyncError::EnvelopeSignatureInvalid {
                reason: "pq_receipt_signature_sha256 is required on signed sync envelopes"
                    .to_string(),
            });
        };
        let claimed_sig_sha = normalize_sha256_hex(raw_sig_sha, true).map_err(|_| {
            LanSyncError::EnvelopeSignatureInvalid {
                reason: "pq_receipt_signature_sha256 must be a non-zero 64-hex SHA-256 digest"
                    .to_string(),
            }
        })?;
        let actual_sig_sha = hex::encode(Sha256::digest(sig_bytes));
        if !constant_time_eq(claimed_sig_sha.as_bytes(), actual_sig_sha.as_bytes()) {
            return Err(LanSyncError::EnvelopeSignatureInvalid {
                reason: "pq_receipt_signature_sha256 does not match SHA-256(envelope_signature)"
                    .to_string(),
            });
        }

        let transcript = build_sync_envelope_transcript(
            &self.peer_id,
            self.session_epoch,
            self.sequence_nonce,
            &computed_root,
            measured_lan_bytes,
        );
        if !ed25519_verify(&pin_ed25519_pk, transcript.as_bytes(), &sig_bytes) {
            return Err(LanSyncError::EnvelopeSignatureInvalid {
                reason: "Ed25519 envelope_signature_hex failed verification against pinned peer signing key".to_string(),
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
            lan_bytes_transferred: measured_lan_bytes,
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
    /// Canonical validated RFC-1918 / loopback pinned-TLS URI.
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
    /// Validated Private-LAN server-pinned TLS peer endpoint.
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

    /// Validates all SSRF, privacy-tier, workload, TLS pin, scope, and replay invariants without a
    /// cryptographic hybrid KEM proof (`pq_hybrid_verified` is `false`; fails closed if
    /// `pin.pq_hybrid_kem_required == true`).
    pub fn validate_and_authorize(
        &self,
        pin: &LanPeerTrustPin,
        presented_cert_sha256: &str,
        _pq_hybrid_negotiated: bool,
        replay_guard: &mut PeerReplayGuard,
    ) -> Result<LanOffloadAuthorization, LanSyncError> {
        self.validate_and_authorize_with_hybrid_proof(
            pin,
            presented_cert_sha256,
            None,
            replay_guard,
        )
    }

    /// Validates all SSRF, privacy-tier, workload, TLS pin, optional cryptographic PQ hybrid KEM
    /// proof, scope, and replay invariants.
    ///
    /// Advances `replay_guard` strictly AFTER every other invariant succeeds.
    pub fn validate_and_authorize_with_hybrid_proof(
        &self,
        pin: &LanPeerTrustPin,
        presented_cert_sha256: &str,
        hybrid_proof: Option<&VerifiedHybridKemTranscriptProof>,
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
        // Re-verify endpoint IP/host and transport scheme fail-closed in case of deserialized structs.
        let _ = validate_private_lan_host_with_policy(
            &self.endpoint.validated_addr.canonical_host,
            LanTransportPolicy {
                allow_tailnet: self.endpoint.allow_tailnet,
            },
        )?;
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

        let handshake = pin.verify_handshake_with_hybrid_proof(
            presented_cert_sha256,
            hybrid_proof,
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
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::ed25519_mesh::ed25519_public_key;
    use crate::pq_identity::{encapsulate_ml_kem_768, PqIdentityMaterial};

    const MAC_CERT_DER: &[u8] = b"selfware-test-mac-studio-leaf-x509-der-v1";
    const PIN_LOCAL: &str = "11223344556677889900aabbccddeeff11223344556677889900aabbccddeeff";
    const PIN_WRONG: &str = "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff";
    const SAMPLE_HASH_1: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const SAMPLE_HASH_2: &str = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";
    const MAC_SIGNING_SK: [u8; 32] = [0x42u8; 32];
    const PI_SIGNING_SK: [u8; 32] = [0x53u8; 32];
    const MAC_PQ_ROOT: [u8; 32] = [0x7au8; 32];

    fn mac_cert_pin() -> String {
        hex::encode(Sha256::digest(MAC_CERT_DER))
    }

    fn mac_signing_pk_hex() -> String {
        hex::encode(ed25519_public_key(&MAC_SIGNING_SK))
    }

    fn sample_aead_ciphertext(fill: u8, len: usize) -> Vec<u8> {
        vec![fill; len]
    }

    fn sample_mac_pin_classical(scopes: &[LanCapabilityScope]) -> LanPeerTrustPin {
        LanPeerTrustPin::new(
            "mac-studio-home",
            "Mac Studio M3 Ultra",
            &mac_cert_pin(),
            &mac_signing_pk_hex(),
            false,
            scopes.iter().copied(),
            1_734_000_000,
            1,
        )
        .expect("valid classical sample pin")
    }

    fn sample_mac_pq_pin_and_proof(
        scopes: &[LanCapabilityScope],
    ) -> (LanPeerTrustPin, VerifiedHybridKemTranscriptProof) {
        let pq_id = PqIdentityMaterial::from_root_bytes(Zeroizing::new(MAC_PQ_ROOT))
            .expect("deterministic PQ identity");
        let kem_ek = hex::decode(&pq_id.public().kem_public_key_hex).expect("kem ek");
        let dsa_vk = hex::decode(&pq_id.public().dsa_public_key_hex).expect("dsa vk");
        let (kem_ct, ml_kem_sender_ss) = encapsulate_ml_kem_768(&kem_ek).expect("encapsulate");
        let ml_kem_receiver_ss = pq_id.decapsulate_ml_kem_768(&kem_ct).expect("decapsulate");
        assert_eq!(*ml_kem_sender_ss, *ml_kem_receiver_ss);
        let x25519_ss = [0x9du8; 32];

        let pin = LanPeerTrustPin::new(
            "mac-studio-home",
            "Mac Studio M3 Ultra",
            &mac_cert_pin(),
            &mac_signing_pk_hex(),
            true,
            scopes.iter().copied(),
            1_734_000_000,
            1,
        )
        .expect("valid PQ sample pin")
        .with_pq_dsa_verifying_key_sha256(&pq_id.public().dsa_public_key_sha256)
        .expect("attach ML-DSA-65 pin");

        let sid = pin
            .derive_hybrid_session_id(PIN_LOCAL, &ml_kem_receiver_ss, &x25519_ss)
            .expect("derive hybrid session id");
        let sig_proof = pq_id
            .sign_challenge(sid.as_bytes(), HYBRID_KEM_TRANSCRIPT_DSA_CONTEXT)
            .expect("ML-DSA-65 sign hybrid session id");
        let sig_bytes = hex::decode(&sig_proof.signature_hex).expect("sig bytes");
        let hybrid_proof = VerifiedHybridKemTranscriptProof::new(
            PIN_LOCAL,
            MAC_CERT_DER.to_vec(),
            *ml_kem_receiver_ss,
            x25519_ss,
        )
        .with_pq_dsa_signature(dsa_vk, sig_bytes);
        (pin, hybrid_proof)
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

        // CGJ, Hangul fillers, and variation selectors are rejected in host/URI.
        for smuggled in [
            "192.168.1.42\u{034F}",
            "192.168.1.42\u{115F}",
            "192.168.1.42\u{3164}",
            "192.168.1.42\u{FFA0}",
            "192.168.1.42\u{FE00}",
            "192.168.1.42\u{E0100}",
        ] {
            assert!(matches!(
                validate_private_lan_ip(smuggled),
                Err(LanSyncError::MalformedEndpoint { .. })
            ));
            let uri = format!("mtls://{smuggled}:8443");
            assert!(matches!(
                LanPeerEndpoint::parse_uri(&uri, "Mac", true),
                Err(LanSyncError::MalformedEndpoint { .. })
            ));
        }
    }

    #[test]
    fn cert_pin_mismatch_pq_downgrade_and_scope_denial_fail_closed() {
        let pin_mac = mac_cert_pin();
        let (pin, hybrid_proof) =
            sample_mac_pq_pin_and_proof(&[LanCapabilityScope::VaultDeltaSync]);

        // 1. Valid cryptographic ML-KEM-768 + X25519 + ML-DSA-65 proof succeeds with pq_hybrid_verified == true.
        let ok = pin
            .verify_handshake_with_hybrid_proof(
                &pin_mac,
                Some(&hybrid_proof),
                LanCapabilityScope::VaultDeltaSync,
            )
            .expect("valid pin + cryptographic PQ hybrid proof + scope should pass");
        assert!(ok.cert_pin_verified);
        assert!(ok.pq_hybrid_verified);

        // 2. Bare caller boolean `verify_handshake(..., true, ...)` MUST NEVER satisfy `pq_hybrid_kem_required = true`
        //    nor fabricate `pq_hybrid_verified == true` on a classical (`pq_hybrid_kem_required = false`) pin!
        let unverified_bool_on_pq = pin
            .verify_handshake(&pin_mac, true, LanCapabilityScope::VaultDeltaSync)
            .expect_err("bare boolean true without cryptographic hybrid proof must fail closed");
        assert!(matches!(
            unverified_bool_on_pq,
            LanSyncError::PqHybridRequired { .. }
        ));

        let classical_pin = sample_mac_pin_classical(&[LanCapabilityScope::VaultDeltaSync]);
        let classical_ok = classical_pin
            .verify_handshake(&pin_mac, true, LanCapabilityScope::VaultDeltaSync)
            .expect("classical pin without pq_hybrid_kem_required should pass cert pin check");
        assert!(classical_ok.cert_pin_verified);
        assert!(
            !classical_ok.pq_hybrid_verified,
            "verify_handshake(..., true, ...) must never echo unverified caller boolean as pq_hybrid_verified=true"
        );

        // 3. Cert pin mismatch fails closed (both presented_cert_sha256 and client_cert_der mismatch).
        let mismatch = pin
            .verify_handshake_with_hybrid_proof(
                PIN_WRONG,
                Some(&hybrid_proof),
                LanCapabilityScope::VaultDeltaSync,
            )
            .expect_err("wrong cert pin must fail");
        assert!(matches!(mismatch, LanSyncError::CertPinMismatch { .. }));

        let mut wrong_cert_der_proof = hybrid_proof.clone();
        wrong_cert_der_proof.client_cert_der = b"tampered-client-cert-der".to_vec();
        let der_mismatch = pin
            .verify_handshake_with_hybrid_proof(
                &pin_mac,
                Some(&wrong_cert_der_proof),
                LanCapabilityScope::VaultDeltaSync,
            )
            .expect_err("client_cert_der whose SHA-256 mismatches presented_cert_sha256 must fail");
        assert!(matches!(der_mismatch, LanSyncError::CertPinMismatch { .. }));

        // 4. Missing, wrong-key, or tampered ML-DSA-65 signature over derived hybrid session ID fails closed.
        let mut stripped_dsa_proof = hybrid_proof.clone();
        stripped_dsa_proof.pq_dsa_signature = None;
        assert!(matches!(
            pin.verify_handshake_with_hybrid_proof(
                &pin_mac,
                Some(&stripped_dsa_proof),
                LanCapabilityScope::VaultDeltaSync,
            ),
            Err(LanSyncError::PqHybridProofInvalid { .. })
        ));

        let other_pq = PqIdentityMaterial::from_root_bytes(Zeroizing::new([0x3bu8; 32]))
            .expect("other PQ identity");
        let mut wrong_dsa_vk_proof = hybrid_proof.clone();
        wrong_dsa_vk_proof.pq_dsa_verifying_key =
            Some(hex::decode(&other_pq.public().dsa_public_key_hex).unwrap());
        assert!(matches!(
            pin.verify_handshake_with_hybrid_proof(
                &pin_mac,
                Some(&wrong_dsa_vk_proof),
                LanCapabilityScope::VaultDeltaSync,
            ),
            Err(LanSyncError::PqHybridProofInvalid { .. })
        ));

        let mut tampered_dsa_sig_proof = hybrid_proof.clone();
        if let Some(ref mut sig) = tampered_dsa_sig_proof.pq_dsa_signature {
            sig[0] ^= 0x01;
        }
        assert!(matches!(
            pin.verify_handshake_with_hybrid_proof(
                &pin_mac,
                Some(&tampered_dsa_sig_proof),
                LanCapabilityScope::VaultDeltaSync,
            ),
            Err(LanSyncError::PqHybridProofInvalid { .. })
        ));

        // 5. PQ hybrid downgrade (None proof) fails closed.
        let downgrade = pin
            .verify_handshake_with_hybrid_proof(&pin_mac, None, LanCapabilityScope::VaultDeltaSync)
            .expect_err("PQ downgrade must fail");
        assert!(matches!(downgrade, LanSyncError::PqHybridRequired { .. }));

        // 6. Unauthorized capability scope fails closed.
        let denied = pin
            .verify_handshake_with_hybrid_proof(
                &pin_mac,
                Some(&hybrid_proof),
                LanCapabilityScope::RtlSdrRxStream,
            )
            .expect_err("missing scope must fail");
        assert!(matches!(
            denied,
            LanSyncError::CapabilityScopeDenied {
                required: LanCapabilityScope::RtlSdrRxStream,
                ..
            }
        ));

        // 7. Hybrid session ID & proof reject all-zero shared secrets and are deterministic otherwise.
        let mut zero_kem_proof = hybrid_proof.clone();
        zero_kem_proof.ml_kem_768_shared_secret = Zeroizing::new([0u8; 32]);
        assert_eq!(
            pin.verify_handshake_with_hybrid_proof(
                &pin_mac,
                Some(&zero_kem_proof),
                LanCapabilityScope::VaultDeltaSync,
            )
            .expect_err("zero ML-KEM secret in proof must fail"),
            LanSyncError::WeakSharedSecret
        );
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
        let normal = SyncDeltaChunk::from_ciphertext(
            "workspace/CANONICAL.md",
            SyncDeltaKind::CanonicalMarkdown,
            RecordPrivacyTier::L1PersonalEncrypted,
            1_734_000_100_000,
            &sample_aead_ciphertext(0x11, 64),
        )
        .expect("normal chunk");
        assert!(!normal.sync_blocked_burnable);

        let burnable = SyncDeltaChunk::from_ciphertext(
            "burnable/consult-001",
            SyncDeltaKind::PersonalNote,
            RecordPrivacyTier::L3Burnable,
            1_734_000_100_500,
            &sample_aead_ciphertext(0x22, 96),
        )
        .expect("burnable chunk constructed with block flag");
        assert!(burnable.sync_blocked_burnable);

        // Building an envelope containing L3_BURNABLE MUST fail closed.
        let err = SyncDeltaEnvelope::build(
            "mac-studio-home",
            1,
            1,
            vec![normal.clone(), burnable.clone()],
            &MAC_SIGNING_SK,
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
        let pin_mac = mac_cert_pin();
        let (pin, hybrid_proof) =
            sample_mac_pq_pin_and_proof(&[LanCapabilityScope::VaultDeltaSync]);
        let mut guard = PeerReplayGuard::new();

        let chunk1 = SyncDeltaChunk::from_ciphertext(
            "workspace/CANONICAL.md",
            SyncDeltaKind::CanonicalMarkdown,
            RecordPrivacyTier::L1PersonalEncrypted,
            1_734_000_200_000,
            &sample_aead_ciphertext(0xaa, 128),
        )
        .expect("chunk1");
        let chunk2 = SyncDeltaChunk::from_ciphertext(
            "receipts/pq-0001",
            SyncDeltaKind::PqSignedReceipt,
            RecordPrivacyTier::L1PersonalEncrypted,
            1_734_000_200_100,
            &sample_aead_ciphertext(0xbb, 64),
        )
        .expect("chunk2");

        let env1 = SyncDeltaEnvelope::build(
            "mac-studio-home",
            1,
            1,
            vec![chunk1, chunk2],
            &MAC_SIGNING_SK,
        )
        .expect("valid envelope");
        assert_eq!(env1.wan_egress_bytes, 0);
        assert_eq!(env1.lan_bytes_transferred, 192);

        // Tampered Merkle root MUST fail WITHOUT advancing replay watermark.
        let mut tampered = env1.clone();
        tampered.merkle_root_sha256 = PIN_WRONG.to_string();
        assert!(matches!(
            tampered.verify_with_hybrid_proof(&pin, &pin_mac, Some(&hybrid_proof), &mut guard),
            Err(LanSyncError::MerkleRootMismatch { .. })
        ));
        assert_eq!(guard.last_nonce("mac-studio-home", 1), 0);

        // Non-zero WAN egress MUST fail closed.
        let mut wan_leak = env1.clone();
        wan_leak.wan_egress_bytes = 1;
        assert_eq!(
            wan_leak.verify_with_hybrid_proof(&pin, &pin_mac, Some(&hybrid_proof), &mut guard),
            Err(LanSyncError::WanEgressViolation {
                wan_egress_bytes: 1
            })
        );
        assert_eq!(guard.last_nonce("mac-studio-home", 1), 0);

        // Unverified boolean overload MUST fail closed when PQ hybrid is required.
        assert!(matches!(
            env1.verify(&pin, &pin_mac, true, &mut guard),
            Err(LanSyncError::PqHybridRequired { .. })
        ));
        assert_eq!(guard.last_nonce("mac-studio-home", 1), 0);

        // Valid envelope with cryptographic PQ hybrid proof succeeds and advances watermark to 1.
        let receipt = env1
            .verify_with_hybrid_proof(&pin, &pin_mac, Some(&hybrid_proof), &mut guard)
            .expect("valid envelope should verify");
        assert_eq!(receipt.accepted_nonce, 1);
        assert_eq!(receipt.lan_bytes_transferred, 192);
        assert_eq!(receipt.wan_egress_bytes, 0);
        assert_eq!(receipt.chunk_count, 2);
        assert!(receipt.pq_hybrid_verified);

        // Replaying nonce 1 MUST fail closed.
        let replay = env1
            .verify_with_hybrid_proof(&pin, &pin_mac, Some(&hybrid_proof), &mut guard)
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
            bad_epoch.verify_with_hybrid_proof(&pin, &pin_mac, Some(&hybrid_proof), &mut guard),
            Err(LanSyncError::SessionEpochMismatch { .. })
        ));
    }

    #[test]
    fn sync_envelope_rejects_empty_chunks_tampered_ciphertext_forged_sig_and_faked_byte_count() {
        let pin_mac = mac_cert_pin();
        let pin = sample_mac_pin_classical(&[LanCapabilityScope::VaultDeltaSync]);
        let mut guard = PeerReplayGuard::new();

        // 1. Empty chunks rejected at both build and verify without advancing replay_guard!
        assert_eq!(
            SyncDeltaEnvelope::build("mac-studio-home", 1, 1, Vec::new(), &MAC_SIGNING_SK),
            Err(LanSyncError::EmptySyncEnvelope)
        );
        assert!(SyncDeltaChunk::from_ciphertext(
            "workspace/short",
            SyncDeltaKind::CanonicalMarkdown,
            RecordPrivacyTier::L1PersonalEncrypted,
            1_734_000_200_000,
            &[0x11u8; 28], // < 29 B AEAD minimum
        )
        .is_err());

        let c1 = SyncDeltaChunk::from_ciphertext(
            "workspace/CANONICAL.md",
            SyncDeltaKind::CanonicalMarkdown,
            RecordPrivacyTier::L1PersonalEncrypted,
            1_734_000_200_000,
            &sample_aead_ciphertext(0x3a, 45),
        )
        .expect("valid 45-byte AEAD chunk");
        let c2 = SyncDeltaChunk::from_ciphertext(
            "crm/deal-042",
            SyncDeltaKind::CrmDealRecord,
            RecordPrivacyTier::L1PersonalEncrypted,
            1_734_000_200_050,
            &sample_aead_ciphertext(0x7c, 33),
        )
        .expect("valid 33-byte AEAD chunk");
        let valid_env =
            SyncDeltaEnvelope::build("mac-studio-home", 1, 1, vec![c1, c2], &MAC_SIGNING_SK)
                .expect("valid signed envelope");
        assert_eq!(valid_env.lan_bytes_transferred, 78);

        let mut empty_env = valid_env.clone();
        empty_env.chunks.clear();
        assert_eq!(
            empty_env.verify(&pin, &pin_mac, true, &mut guard),
            Err(LanSyncError::EmptySyncEnvelope)
        );
        assert_eq!(guard.last_nonce("mac-studio-home", 1), 0);

        // Missing or tampered ciphertext_hex fails closed without advancing replay_guard!
        let mut blank_ct = valid_env.clone();
        blank_ct.chunks[0].ciphertext_hex.clear();
        assert!(matches!(
            blank_ct.verify(&pin, &pin_mac, true, &mut guard),
            Err(LanSyncError::InvalidCiphertextPayload { .. })
        ));
        assert_eq!(guard.last_nonce("mac-studio-home", 1), 0);

        let mut flipped_ct = valid_env.clone();
        flipped_ct.chunks[0].ciphertext_hex = hex::encode(sample_aead_ciphertext(0x3b, 45));
        assert!(matches!(
            flipped_ct.verify(&pin, &pin_mac, true, &mut guard),
            Err(LanSyncError::InvalidCiphertextPayload { .. })
        ));
        assert_eq!(guard.last_nonce("mac-studio-home", 1), 0);

        // 2. Missing, blank, wrong-signer, or stripped pq_receipt_signature_sha256 fails closed!
        let mut blank_sig = valid_env.clone();
        blank_sig.envelope_signature_hex.clear();
        assert!(matches!(
            blank_sig.verify(&pin, &pin_mac, true, &mut guard),
            Err(LanSyncError::EnvelopeSignatureInvalid { .. })
        ));
        assert_eq!(guard.last_nonce("mac-studio-home", 1), 0);

        let wrong_signer_env = SyncDeltaEnvelope::build(
            "mac-studio-home",
            1,
            1,
            valid_env.chunks.clone(),
            &PI_SIGNING_SK,
        )
        .expect("signed by unpinned key");
        assert!(matches!(
            wrong_signer_env.verify(&pin, &pin_mac, true, &mut guard),
            Err(LanSyncError::EnvelopeSignatureInvalid { .. })
        ));
        assert_eq!(guard.last_nonce("mac-studio-home", 1), 0);

        let mut missing_sig_sha = valid_env.clone();
        missing_sig_sha.pq_receipt_signature_sha256 = None;
        assert!(matches!(
            missing_sig_sha.verify(&pin, &pin_mac, true, &mut guard),
            Err(LanSyncError::EnvelopeSignatureInvalid { .. })
        ));
        assert_eq!(guard.last_nonce("mac-studio-home", 1), 0);

        // 3. Caller-manipulated lan_bytes_transferred (zeroed or inflated) fails closed!
        for faked_bytes in [0u64, 77, 79, 999_999] {
            let mut faked_env = valid_env.clone();
            faked_env.lan_bytes_transferred = faked_bytes;
            assert_eq!(
                faked_env.verify(&pin, &pin_mac, true, &mut guard),
                Err(LanSyncError::ByteCountMismatch {
                    claimed: faked_bytes,
                    measured: 78,
                })
            );
            assert_eq!(guard.last_nonce("mac-studio-home", 1), 0);
        }

        // 4. Valid signed ciphertext envelope verifies and reports exact measured bytes (78 B)
        //    with honest pq_hybrid_verified == false when verified via boolean overload!
        let receipt = valid_env
            .verify(&pin, &pin_mac, true, &mut guard)
            .expect("valid signed ciphertext envelope must verify");
        assert_eq!(receipt.accepted_nonce, 1);
        assert_eq!(receipt.chunk_count, 2);
        assert_eq!(receipt.lan_bytes_transferred, 78);
        assert_eq!(receipt.wan_egress_bytes, 0);
        assert!(!receipt.pq_hybrid_verified);
        assert_eq!(guard.last_nonce("mac-studio-home", 1), 1);
    }

    #[test]
    fn rtl_sdr_offload_enforces_tx_allowed_false_band_bounds_and_scope() {
        let pin_mac = mac_cert_pin();
        let pi_pin = LanPeerTrustPin::new(
            "attic-pi-sdr",
            "Attic Raspberry Pi RTL-SDR",
            &pin_mac,
            &hex::encode(ed25519_public_key(&PI_SIGNING_SK)),
            true,
            [LanCapabilityScope::RtlSdrRxStream],
            1_734_000_000,
            1,
        )
        .expect("pi pin");
        let pi_proof = VerifiedHybridKemTranscriptProof::new(
            PIN_LOCAL,
            MAC_CERT_DER.to_vec(),
            [0x31u8; 32],
            [0x42u8; 32],
        );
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
            tx_attempt.validate_and_authorize_with_hybrid_proof(
                &pi_pin,
                &pin_mac,
                Some(&pi_proof),
                &mut guard
            ),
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
            bad_freq.validate_and_authorize_with_hybrid_proof(
                &pi_pin,
                &pin_mac,
                Some(&pi_proof),
                &mut guard
            ),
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
            .validate_and_authorize_with_hybrid_proof(
                &pi_pin,
                &pin_mac,
                Some(&pi_proof),
                &mut guard,
            )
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
            ai_on_pi.validate_and_authorize_with_hybrid_proof(
                &pi_pin,
                &pin_mac,
                Some(&pi_proof),
                &mut guard
            ),
            Err(LanSyncError::CapabilityScopeDenied {
                required: LanCapabilityScope::LanModelOffload,
                ..
            })
        ));
    }

    #[test]
    fn ai_lan_offload_supports_whisper_coder_vlm_and_blocks_burnable_inputs() {
        let pin_mac = mac_cert_pin();
        let (mac_pin, hybrid_proof) =
            sample_mac_pq_pin_and_proof(&[LanCapabilityScope::LanModelOffload]);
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
            .validate_and_authorize_with_hybrid_proof(
                &mac_pin,
                &pin_mac,
                Some(&hybrid_proof),
                &mut guard,
            )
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
            burnable_whisper.validate_and_authorize_with_hybrid_proof(
                &mac_pin,
                &pin_mac,
                Some(&hybrid_proof),
                &mut guard
            ),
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
            med_unacked.validate_and_authorize_with_hybrid_proof(
                &mac_pin,
                &pin_mac,
                Some(&hybrid_proof),
                &mut guard
            ),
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
            .validate_and_authorize_with_hybrid_proof(
                &mac_pin,
                &pin_mac,
                Some(&hybrid_proof),
                &mut guard,
            )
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
            .validate_and_authorize_with_hybrid_proof(
                &mac_pin,
                &pin_mac,
                Some(&hybrid_proof),
                &mut guard,
            )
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

        let ct_vec = [0x42u8; 32];
        let chunk = SyncDeltaChunk::from_ciphertext(
            "workspace/CANONICAL.md",
            SyncDeltaKind::CanonicalMarkdown,
            RecordPrivacyTier::L1PersonalEncrypted,
            1_734_000_000_000,
            &ct_vec,
        )
        .expect("chunk");
        assert_eq!(
            chunk.ciphertext_sha256,
            "425ed4e4a36b30ea21b90e21c712c649e8214c29b7eaf68089d1039c6e55384c"
        );
        let root_one = compute_merkle_root(std::slice::from_ref(&chunk));
        let root_two = compute_merkle_root(&[chunk.clone(), chunk.clone()]);
        assert_eq!(
            root_one,
            "5d9c9e842594b9d4e626afb6a7944be9fde7afdcc09d274e337061bc54565cb5"
        );
        assert_eq!(
            root_two,
            "6ddd2852cc07468d159745056636dabcf12e152058631cf71706e07b6ad825b1"
        );
        assert_ne!(root_one, root_two);

        // Cross-language golden Ed25519 envelope signature vector (shared 1:1 with Python tests).
        let env = SyncDeltaEnvelope::build("mac-studio-home", 1, 1, vec![chunk], &MAC_SIGNING_SK)
            .expect("golden signed envelope");
        assert_eq!(
            mac_signing_pk_hex(),
            "2152f8d19b791d24453242e15f2eab6cb7cffa7b6a5ed30097960e069881db12"
        );
        assert_eq!(
            env.envelope_signature_hex,
            "5536260b942f0eb341a36c5df7ee5ba96cef7e814653ad15937f8de676d1979d274cc142282f648e6d58bd5f824fa0f9a9ae26ddaebb3d031c0066a76b2f9306"
        );
        assert_eq!(
            env.pq_receipt_signature_sha256.as_deref(),
            Some("d18fb1451d81f8f5f74e6dbc5d00beb178ae9bb2c68a0848c00dbe627e4bf1ee")
        );
        assert_eq!(env.lan_bytes_transferred, 32);
        let pin_mac = mac_cert_pin();
        let (pin, hybrid_proof) =
            sample_mac_pq_pin_and_proof(&[LanCapabilityScope::VaultDeltaSync]);
        let mut guard = PeerReplayGuard::new();
        let receipt = env
            .verify_with_hybrid_proof(&pin, &pin_mac, Some(&hybrid_proof), &mut guard)
            .expect("golden signed envelope must verify");
        assert_eq!(receipt.lan_bytes_transferred, 32);
        assert!(receipt.pq_hybrid_verified);
    }

    #[test]
    fn strict_lan_default_blocks_tailscale_while_opt_in_sovereign_tailnet_allows_100_64_and_ts_net_only(
    ) {
        // 1. Strict LAN-only default (`allow_tailnet: false`) preserves Lean 4 LM1 air-gap invariant.
        assert!(matches!(
            validate_private_lan_ip("100.64.0.42"),
            Err(LanSyncError::CgnatBlocked { .. })
        ));
        assert!(matches!(
            validate_private_lan_ip("mac-studio.tail1234.ts.net"),
            Err(LanSyncError::PublicWanOrHostnameBlocked { .. })
        ));
        assert!(matches!(
            LanPeerEndpoint::parse_uri("https://100.64.0.42:8443", "Mac Tailnet", true),
            Err(LanSyncError::CgnatBlocked { .. })
        ));
        assert!(matches!(
            LanPeerEndpoint::parse_uri(
                "https://mac-studio.tail1234.ts.net:8443",
                "Mac Tailnet",
                true
            ),
            Err(LanSyncError::PublicWanOrHostnameBlocked { .. })
        ));

        // 2. Explicit opt-in SovereignTailnet (`allow_tailnet: true`) accepts 100.64.0.0/10 & *.ts.net with pinned TLS.
        for ts_ip in ["100.64.0.1", "100.100.100.199", "100.127.255.254"] {
            let valid =
                validate_private_lan_host_with_policy(ts_ip, LanTransportPolicy::SOVEREIGN_TAILNET)
                    .expect("Tailscale CGNAT IP must be accepted in SovereignTailnet mode");
            assert_eq!(valid.class, LanAddrClass::TailscaleCgnatIpv4);
            assert!(valid.is_tailnet);
            assert!(!valid.is_rfc1918);
            assert!(!valid.is_loopback);
            assert!(valid.ip.is_some());
        }

        for ts_host in ["mac-studio.tail1234.ts.net", "BIG-BRAIN.my-tailnet.ts.net"] {
            let valid = validate_private_lan_host_with_policy(
                ts_host,
                LanTransportPolicy::SOVEREIGN_TAILNET,
            )
            .expect("Tailscale MagicDNS host must be accepted in SovereignTailnet mode");
            assert_eq!(valid.class, LanAddrClass::TailscaleMagicDnsHost);
            assert!(valid.is_tailnet);
            assert!(valid.ip.is_none());
            assert_eq!(valid.canonical_host, ts_host.to_ascii_lowercase());
        }

        let ts_ep = LanPeerEndpoint::parse_uri_with_mode(
            "https://mac-studio.tail1234.ts.net:8443",
            "Mac Studio Tailnet",
            true,
            LanTransportMode::SovereignTailnet,
        )
        .expect("HTTPS Tailscale endpoint must succeed in SovereignTailnet mode");
        assert!(ts_ep.allow_tailnet);
        assert_eq!(
            ts_ep.canonical_uri(),
            "https://mac-studio.tail1234.ts.net:8443"
        );

        // 3. Even in SovereignTailnet mode: Alibaba IMDS, AWS IMDS, IPv4-mapped IPv6, public WAN,
        //    non-.ts.net domains, malformed .ts.net names, and cleartext http:// MUST ALL fail closed!
        for imds in [
            "100.100.100.200",
            "::ffff:100.100.100.200",
            "169.254.169.254",
            "::ffff:169.254.169.254",
            "fd00:ec2::254",
        ] {
            let err =
                validate_private_lan_host_with_policy(imds, LanTransportPolicy::SOVEREIGN_TAILNET)
                    .expect_err("IMDS must remain blocked in SovereignTailnet mode");
            assert!(
                matches!(err, LanSyncError::CloudMetadataImdsBlocked { .. }),
                "expected CloudMetadataImdsBlocked for {imds}, got {err:?}"
            );
        }

        assert!(matches!(
            validate_private_lan_host_with_policy(
                "::ffff:100.64.0.1",
                LanTransportPolicy::SOVEREIGN_TAILNET
            ),
            Err(LanSyncError::Ipv4MappedIpv6Blocked { .. })
        ));

        for blocked in [
            "100.63.255.255",
            "100.128.0.0",
            "8.8.8.8",
            "api.openai.com",
            "ts.net",
            ".ts.net",
            "evil.ts.net.attacker.com",
            "bad..node.ts.net",
            "-bad.tail.ts.net",
            "workstation.local",
        ] {
            let err = validate_private_lan_host_with_policy(
                blocked,
                LanTransportPolicy::SOVEREIGN_TAILNET,
            )
            .expect_err("WAN or non-canonical host must remain blocked in SovereignTailnet mode");
            assert!(
                matches!(err, LanSyncError::PublicWanOrHostnameBlocked { .. }),
                "expected PublicWanOrHostnameBlocked for {blocked}, got {err:?}"
            );
        }

        // Cleartext http:// MUST fail closed even in SovereignTailnet mode.
        assert!(matches!(
            LanPeerEndpoint::parse_uri_with_mode(
                "http://100.64.1.20:8443",
                "Tailscale Cleartext",
                true,
                LanTransportMode::SovereignTailnet
            ),
            Err(LanSyncError::InsecureTransportScheme { .. })
        ));
        assert!(matches!(
            LanPeerEndpoint::parse_uri_with_mode(
                "http://mac-studio.tail1234.ts.net:8443",
                "Tailscale Cleartext DNS",
                true,
                LanTransportMode::SovereignTailnet
            ),
            Err(LanSyncError::InsecureTransportScheme { .. })
        ));

        // Tailscale Big-Brain offload authorization succeeds with 0 WAN egress and pinned mTLS.
        let pin_mac = mac_cert_pin();
        let (mac_pin, hybrid_proof) =
            sample_mac_pq_pin_and_proof(&[LanCapabilityScope::LanModelOffload]);
        let mut guard = PeerReplayGuard::default();
        let req = LanOffloadRequest {
            request_id: "req-tailnet-1".to_string(),
            peer_id: "mac-studio-home".to_string(),
            endpoint: ts_ep,
            workload: LanOffloadWorkload::LfmCoderLan {
                model_id: "qwen3-32b-q4".to_string(),
                max_context_tokens: 32_768,
                max_output_tokens: 4_096,
            },
            source_privacy_tier: RecordPrivacyTier::L1PersonalEncrypted,
            session_epoch: 1,
            sequence_nonce: 1,
            payload_sha256: SAMPLE_HASH_1.to_string(),
            lan_payload_bytes: 4_096,
            wan_egress_bytes: 0,
        };
        let auth = req
            .validate_and_authorize_with_hybrid_proof(
                &mac_pin,
                &pin_mac,
                Some(&hybrid_proof),
                &mut guard,
            )
            .expect("SovereignTailnet offload should authorize with pinned mTLS + PQ");
        assert!(auth.pq_hybrid_verified);
        assert_eq!(auth.wan_egress_bytes, 0);
        assert_eq!(
            auth.canonical_endpoint_uri,
            "https://mac-studio.tail1234.ts.net:8443"
        );
    }

    #[test]
    fn sealed_hybrid_kem_proof_redacts_secrets_and_production_none_path_never_fabricates_pq_verified(
    ) {
        let pin_mac = mac_cert_pin();
        let (pq_pin, proof) = sample_mac_pq_pin_and_proof(&[LanCapabilityScope::VaultDeltaSync]);
        let classical_pin = sample_mac_pin_classical(&[LanCapabilityScope::VaultDeltaSync]);

        // Debug representation redacts raw shared secrets while keeping struct fields private.
        let dbg_repr = format!("{proof:?}");
        assert!(dbg_repr.contains("<redacted-zeroizing>"));
        assert!(!dbg_repr.contains(&hex::encode(*proof.ml_kem_768_shared_secret)));

        // Non-test callers can only pass `None` until an authenticated KEM/TLS handshake produces a
        // sealed proof: `pq_hybrid_kem_required = true` fails closed, and `pq_hybrid_kem_required = false`
        // reports `pq_hybrid_verified == false`.
        assert!(matches!(
            pq_pin.verify_handshake_with_hybrid_proof(
                &pin_mac,
                None,
                LanCapabilityScope::VaultDeltaSync,
            ),
            Err(LanSyncError::PqHybridRequired { .. })
        ));
        let classical_res = classical_pin
            .verify_handshake_with_hybrid_proof(&pin_mac, None, LanCapabilityScope::VaultDeltaSync)
            .expect("classical pin without hybrid proof must verify cert pin");
        assert!(classical_res.cert_pin_verified);
        assert!(!classical_res.pq_hybrid_verified);
    }
}
