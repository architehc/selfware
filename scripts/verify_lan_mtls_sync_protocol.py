#!/usr/bin/env python3
"""Stdlib-only Zero-Cloud Private-LAN mTLS Sync & Distributed Offload Verifier.

Bit-exact Python 3.9+ mirror and protocol auditor for
`crates/selfware-mobile/src/lan_mtls_sync.rs` and
`docs/mobile/PRIVATE_LAN_MTLS_SYNC_AND_OFFLOAD.md`.

Hard security invariants enforced fail-closed:
  1. Explicit positive IP allowlist ONLY (never relies on Python's broad
     `ipaddress.IPv4Address.is_private`, which admits RFC 5737 TEST-NET and,
     in Python 3.9, 169.254.0.0/16 cloud IMDS):
       - Strict RFC-1918 IPv4: 10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16
       - Explicit loopback: 127.0.0.0/8, ::1
  2. Hard deny with structured error codes:
       - 169.254.0.0/16 (AWS/GCP/Azure IMDS), fd00:ec2::254 (AWS IPv6 IMDS)
       - IPv4-mapped IPv6 (::ffff:169.254.169.254, ::ffff:203.0.113.x, ::ffff:8.8.8.8,
         and even ::ffff:192.168.x.x to eliminate dual-stack parser differentials)
       - Deprecated IPv4-compatible IPv6 (::169.254.169.254)
       - IPv6 link-local (fe80::/10, with or without %zone)
       - RFC 5737 TEST-NET (192.0.2.0/24, 198.51.100.0/24, 203.0.113.0/24)
       - CGNAT (100.64.0.0/10, incl. Alibaba IMDS 100.100.100.200)
       - Multicast/broadcast, unspecified/benchmark/reserved/ULA/NAT64/6to4/Teredo
       - All public WAN IPs and DNS hostnames
       - Octal/hex/integer IP obfuscations, userinfo '@', BiDi/control chars, cleartext http://
  3. Constant-time SHA-256 leaf certificate fingerprint pinning (`hmac.compare_digest`),
     mandatory `ML-KEM-768 + X25519` hybrid key agreement, and least-privilege scopes
     (`VaultDeltaSync`, `LanModelOffload`, `RtlSdrRxStream`).
  4. Unconditional `L3_BURNABLE` refusal (`sync_blocked_burnable=True`) and `wan_egress_bytes == 0`.
  5. Strictly monotonic replay-nonce watermark (`PeerReplayGuard`) advanced ONLY after all
     cryptographic, scope, privacy, and Merkle integrity checks pass.
  6. Unconditional `tx_allowed == False` and `24..=1766 MHz` RX bounds on RTL-SDR LAN streams.

Compatible with Python 3.9+ using strictly the Python standard library.
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass
import hashlib
import hmac
import ipaddress
import json
import pathlib
import re
import sys
from typing import Any, Dict, FrozenSet, Iterable, List, Optional, Sequence, Tuple


DEFAULT_LAN_MTLS_PORT = 8443
RTL_SDR_MIN_FREQ_MHZ = 24
RTL_SDR_MAX_FREQ_MHZ = 1766
RTL_SDR_MIN_SAMPLE_RATE_HZ = 225_001
RTL_SDR_MAX_SAMPLE_RATE_HZ = 3_200_000
WHISPER_MAX_AUDIO_SECS = 3600
CODER_MIN_CONTEXT_TOKENS = 128
CODER_MAX_CONTEXT_TOKENS = 131_072
CODER_MAX_OUTPUT_TOKENS = 32_768
VLM_MAX_IMAGE_TILES = 16

UNTRUSTED_SENSOR_QUARANTINE_TAG = "UNTRUSTED_SENSOR_PAYLOAD"
UNTRUSTED_AUDIO_QUARANTINE_TAG = "UNTRUSTED_AUDIO_TRANSCRIPT"

MERKLE_EMPTY_DOMAIN = "selfware:merkle:empty:v1"
MERKLE_LEAF_DOMAIN = "selfware:merkle:leaf:v1:"
MERKLE_NODE_DOMAIN = "selfware:merkle:node:v1:"
HYBRID_SESSION_DOMAIN = "selfware:lan-mtls:v1:ml-kem-768+x25519:"

# Explicit positive CIDR allowlist — NEVER use `ip.is_private`!
RFC1918_IPV4_NETWORKS: Tuple[ipaddress.IPv4Network, ...] = (
    ipaddress.IPv4Network("10.0.0.0/8"),
    ipaddress.IPv4Network("172.16.0.0/12"),
    ipaddress.IPv4Network("192.168.0.0/16"),
)
LOOPBACK_IPV4_NETWORK = ipaddress.IPv4Network("127.0.0.0/8")
LOOPBACK_IPV6_ADDR = ipaddress.IPv6Address("::1")

# Explicit hard-deny CIDR classifications for structured SSRF diagnostics.
IMDS_IPV4_NETWORK = ipaddress.IPv4Network("169.254.0.0/16")
RFC5737_TEST_NETS: Tuple[Tuple[ipaddress.IPv4Network, str], ...] = (
    (ipaddress.IPv4Network("192.0.2.0/24"), "192.0.2.0/24 (TEST-NET-1)"),
    (ipaddress.IPv4Network("198.51.100.0/24"), "198.51.100.0/24 (TEST-NET-2)"),
    (ipaddress.IPv4Network("203.0.113.0/24"), "203.0.113.0/24 (TEST-NET-3)"),
)
CGNAT_IPV4_NETWORK = ipaddress.IPv4Network("100.64.0.0/10")
MULTICAST_IPV4_NETWORK = ipaddress.IPv4Network("224.0.0.0/4")
BROADCAST_IPV4_ADDR = ipaddress.IPv4Address("255.255.255.255")
UNSPECIFIED_IPV4_NETWORK = ipaddress.IPv4Network("0.0.0.0/8")
IETF_PROTOCOL_IPV4_NETWORK = ipaddress.IPv4Network("192.0.0.0/24")
BENCHMARK_IPV4_NETWORK = ipaddress.IPv4Network("198.18.0.0/15")
CLASS_E_RESERVED_IPV4_NETWORK = ipaddress.IPv4Network("240.0.0.0/4")

AWS_IPV6_IMDS_ADDR = ipaddress.IPv6Address("fd00:ec2::254")
IPV6_LINK_LOCAL_NETWORK = ipaddress.IPv6Network("fe80::/10")
IPV6_MULTICAST_NETWORK = ipaddress.IPv6Network("ff00::/8")
IPV6_NAT64_NETWORK = ipaddress.IPv6Network("64:ff9b::/96")
IPV6_6TO4_NETWORK = ipaddress.IPv6Network("2002::/16")
IPV6_TEREDO_NETWORK = ipaddress.IPv6Network("2001::/32")
IPV6_DOC_NETWORK = ipaddress.IPv6Network("2001:db8::/32")
IPV6_ULA_NETWORK = ipaddress.IPv6Network("fc00::/7")

VALID_SCOPES: FrozenSet[str] = frozenset(
    {"VaultDeltaSync", "LanModelOffload", "RtlSdrRxStream"}
)

VALID_PRIVACY_TIERS: FrozenSet[str] = frozenset(
    {
        "L0_PUBLIC_WORKSPACE",
        "L1_PERSONAL_ENCRYPTED",
        "L2_SENSITIVE_CLINICAL_OR_FINANCE",
        "L3_BURNABLE",
    }
)

VALID_DELTA_KINDS: FrozenSet[str] = frozenset(
    {
        "canonical_markdown",
        "crm_deal_record",
        "automation_graph",
        "personal_note",
        "style_pack",
        "pq_signed_receipt",
    }
)

_HEX64_RE = re.compile(r"^[0-9a-f]{64}$")
_PORT_RE = re.compile(r"^[0-9]{1,5}$")
_CANONICAL_IPV4_RE = re.compile(r"^(?:0|[1-9][0-9]{0,2})(?:\.(?:0|[1-9][0-9]{0,2})){3}$")
_INVISIBLE_BIDI_CODEPOINTS = frozenset(
    [0x00AD, 0xFEFF]
    + list(range(0x200B, 0x2010))
    + list(range(0x202A, 0x202F))
    + list(range(0x2066, 0x206A))
    + list(range(0xFE00, 0xFE10))
    + list(range(0xE0000, 0xE0080))
)


class LanSyncError(ValueError):
    """Structured fail-closed error mirroring Rust `LanSyncError`."""

    def __init__(self, code: str, message: str) -> None:
        super().__init__(f"[{code}] {message}")
        self.code = code
        self.message = message


@dataclass(frozen=True)
class ValidatedLanAddr:
    """Canonical validated Private-LAN IP literal (strict RFC-1918 or explicit loopback)."""

    canonical_host: str
    addr_class: str  # "rfc1918_ipv4" | "loopback_ipv4" | "loopback_ipv6"
    is_rfc1918: bool
    is_loopback: bool


@dataclass(frozen=True)
class LanPeerEndpoint:
    """Validated mTLS Private-LAN peer endpoint."""

    scheme: str
    validated_addr: ValidatedLanAddr
    port: int
    device_label: str

    def canonical_uri(self) -> str:
        if self.validated_addr.addr_class == "loopback_ipv6":
            return f"{self.scheme}://[{self.validated_addr.canonical_host}]:{self.port}"
        return f"{self.scheme}://{self.validated_addr.canonical_host}:{self.port}"


@dataclass(frozen=True)
class LanPeerTrustPin:
    """Pinned cryptographic trust anchor for a single Private-LAN peer."""

    peer_id: str
    device_name: str
    cert_sha256_pin: str
    pq_hybrid_kem_required: bool
    allowed_scopes: FrozenSet[str]
    paired_at_unix_secs: int
    session_epoch: int
    pq_dsa_verifying_key_sha256: Optional[str] = None

    @classmethod
    def create(
        cls,
        peer_id: str,
        device_name: str,
        cert_sha256_pin: str,
        pq_hybrid_kem_required: bool,
        allowed_scopes: Iterable[str],
        paired_at_unix_secs: int,
        session_epoch: int,
        pq_dsa_verifying_key_sha256: Optional[str] = None,
    ) -> "LanPeerTrustPin":
        pid = peer_id.strip() if isinstance(peer_id, str) else ""
        if not pid:
            raise LanSyncError("invalid_trust_pin", "peer_id must not be empty")
        dname = device_name.strip() if isinstance(device_name, str) else ""
        if not dname:
            raise LanSyncError("invalid_trust_pin", "device_name must not be empty")
        if session_epoch < 1:
            raise LanSyncError("invalid_trust_pin", "session_epoch must be >= 1")
        norm_pin = normalize_sha256_hex(cert_sha256_pin, reject_all_zero=True)
        norm_dsa = (
            normalize_sha256_hex(pq_dsa_verifying_key_sha256, reject_all_zero=True)
            if pq_dsa_verifying_key_sha256 is not None
            else None
        )
        scopes = frozenset(allowed_scopes)
        if not scopes or not scopes.issubset(VALID_SCOPES):
            raise LanSyncError(
                "invalid_trust_pin",
                f"allowed_scopes must be a non-empty subset of {sorted(VALID_SCOPES)}",
            )
        return cls(
            peer_id=pid,
            device_name=dname,
            cert_sha256_pin=norm_pin,
            pq_hybrid_kem_required=bool(pq_hybrid_kem_required),
            allowed_scopes=scopes,
            paired_at_unix_secs=int(paired_at_unix_secs),
            session_epoch=int(session_epoch),
            pq_dsa_verifying_key_sha256=norm_dsa,
        )

    def verify_handshake(
        self,
        presented_cert_sha256: str,
        pq_hybrid_negotiated: bool,
        required_scope: str,
    ) -> Dict[str, Any]:
        expected_pin = normalize_sha256_hex(self.cert_sha256_pin, reject_all_zero=True)
        presented_pin = normalize_sha256_hex(presented_cert_sha256, reject_all_zero=True)
        if not hmac.compare_digest(expected_pin.encode("ascii"), presented_pin.encode("ascii")):
            raise LanSyncError(
                "cert_pin_mismatch",
                f"mTLS cert pin mismatch for peer '{self.peer_id}' "
                f"(expected {expected_pin[:8]}..., got {presented_pin[:8]}...)",
            )
        if self.pq_hybrid_kem_required and not pq_hybrid_negotiated:
            raise LanSyncError(
                "pq_hybrid_required",
                f"ML-KEM-768 + X25519 hybrid key agreement required for peer '{self.peer_id}'",
            )
        if required_scope not in self.allowed_scopes:
            raise LanSyncError(
                "capability_scope_denied",
                f"peer '{self.peer_id}' lacks required capability scope '{required_scope}'",
            )
        return {
            "peer_id": self.peer_id,
            "session_epoch": self.session_epoch,
            "cert_pin_verified": True,
            "pq_hybrid_verified": bool(pq_hybrid_negotiated),
            "authorized_scope": required_scope,
        }

    def derive_hybrid_session_id(
        self,
        local_cert_sha256: str,
        ml_kem_768_shared_secret: bytes,
        x25519_shared_secret: bytes,
    ) -> str:
        local_pin = normalize_sha256_hex(local_cert_sha256, reject_all_zero=True)
        peer_pin = normalize_sha256_hex(self.cert_sha256_pin, reject_all_zero=True)
        if (
            len(ml_kem_768_shared_secret) != 32
            or len(x25519_shared_secret) != 32
            or ml_kem_768_shared_secret == b"\x00" * 32
            or x25519_shared_secret == b"\x00" * 32
        ):
            raise LanSyncError("weak_shared_secret", "weak or all-zero hybrid KEM shared secret")
        first_pin, second_pin = sorted((local_pin, peer_pin))
        h = hashlib.sha256()
        h.update(HYBRID_SESSION_DOMAIN.encode("utf-8"))
        h.update(first_pin.encode("ascii"))
        h.update(b":")
        h.update(second_pin.encode("ascii"))
        h.update(b":")
        h.update(self.session_epoch.to_bytes(8, "big"))
        h.update(ml_kem_768_shared_secret)
        h.update(x25519_shared_secret)
        return h.hexdigest()


class PeerReplayGuard:
    """Strictly monotonic replay-nonce watermark keyed by `(peer_id, session_epoch)`."""

    def __init__(self) -> None:
        self._watermarks: Dict[Tuple[str, int], int] = {}

    def last_nonce(self, peer_id: str, session_epoch: int) -> int:
        return self._watermarks.get((peer_id, session_epoch), 0)

    def check_and_advance(self, peer_id: str, session_epoch: int, incoming_nonce: int) -> int:
        last = self.last_nonce(peer_id, session_epoch)
        if incoming_nonce <= 0 or incoming_nonce <= last:
            raise LanSyncError(
                "replay_nonce_rejected",
                f"replay or non-monotonic nonce for peer '{peer_id}': "
                f"received {incoming_nonce}, last accepted {last}",
            )
        self._watermarks[(peer_id, session_epoch)] = incoming_nonce
        return incoming_nonce


@dataclass(frozen=True)
class SyncDeltaChunk:
    """Encrypted CRDT delta chunk inside a `SyncDeltaEnvelope`."""

    record_id: str
    kind: str
    privacy_tier: str
    hlc_timestamp_ms: int
    ciphertext_sha256: str
    ciphertext_bytes: int
    sync_blocked_burnable: bool

    @classmethod
    def create(
        cls,
        record_id: str,
        kind: str,
        privacy_tier: str,
        hlc_timestamp_ms: int,
        ciphertext_sha256: str,
        ciphertext_bytes: int,
    ) -> "SyncDeltaChunk":
        rid = record_id.strip() if isinstance(record_id, str) else ""
        if not rid:
            raise LanSyncError("offload_payload_invalid", "record_id must not be empty")
        if kind not in VALID_DELTA_KINDS:
            raise LanSyncError("offload_payload_invalid", f"unknown delta kind '{kind}'")
        if privacy_tier not in VALID_PRIVACY_TIERS:
            raise LanSyncError("offload_payload_invalid", f"unknown privacy_tier '{privacy_tier}'")
        digest = normalize_sha256_hex(ciphertext_sha256, reject_all_zero=False)
        if ciphertext_bytes < 0:
            raise LanSyncError("offload_payload_invalid", "ciphertext_bytes must be >= 0")
        return cls(
            record_id=rid,
            kind=kind,
            privacy_tier=privacy_tier,
            hlc_timestamp_ms=int(hlc_timestamp_ms),
            ciphertext_sha256=digest,
            ciphertext_bytes=int(ciphertext_bytes),
            sync_blocked_burnable=(privacy_tier == "L3_BURNABLE"),
        )


@dataclass(frozen=True)
class SyncDeltaEnvelope:
    """Encrypted Private-LAN vault & Micro-App Merkle/CRDT delta envelope."""

    peer_id: str
    session_epoch: int
    sequence_nonce: int
    merkle_root_sha256: str
    chunks: Tuple[SyncDeltaChunk, ...]
    pq_receipt_signature_sha256: Optional[str]
    lan_bytes_transferred: int
    wan_egress_bytes: int
    sync_blocked_burnable: bool

    @classmethod
    def build(
        cls,
        peer_id: str,
        session_epoch: int,
        sequence_nonce: int,
        chunks: Sequence[SyncDeltaChunk],
        pq_receipt_signature_sha256: Optional[str] = None,
    ) -> "SyncDeltaEnvelope":
        pid = peer_id.strip() if isinstance(peer_id, str) else ""
        if not pid:
            raise LanSyncError("invalid_trust_pin", "envelope peer_id must not be empty")
        if session_epoch < 1:
            raise LanSyncError("session_epoch_mismatch", "session_epoch must be >= 1")
        if sequence_nonce < 1:
            raise LanSyncError("replay_nonce_rejected", "sequence_nonce must be >= 1")
        for chunk in chunks:
            if chunk.privacy_tier == "L3_BURNABLE" or chunk.sync_blocked_burnable:
                raise LanSyncError(
                    "burnable_record_sync_refused",
                    f"L3_BURNABLE record '{chunk.record_id}' is never eligible for LAN sync "
                    "(sync_blocked_burnable=true)",
                )
            normalize_sha256_hex(chunk.ciphertext_sha256, reject_all_zero=False)
        norm_sig = (
            normalize_sha256_hex(pq_receipt_signature_sha256, reject_all_zero=True)
            if pq_receipt_signature_sha256 is not None
            else None
        )
        chunk_tuple = tuple(chunks)
        return cls(
            peer_id=pid,
            session_epoch=int(session_epoch),
            sequence_nonce=int(sequence_nonce),
            merkle_root_sha256=compute_merkle_root(chunk_tuple),
            chunks=chunk_tuple,
            pq_receipt_signature_sha256=norm_sig,
            lan_bytes_transferred=sum(c.ciphertext_bytes for c in chunk_tuple),
            wan_egress_bytes=0,
            sync_blocked_burnable=False,
        )


@dataclass(frozen=True)
class LanOffloadRequest:
    """Request to execute heavy AI offload or RX-only RTL-SDR IQ stream over pinned LAN mTLS."""

    request_id: str
    peer_id: str
    endpoint: LanPeerEndpoint
    workload_kind: str  # WhisperLargeV3Turbo | LfmCoderLan | VisionVlmLan | RtlSdrRxStreamOnly
    workload_params: Dict[str, Any]
    source_privacy_tier: str
    session_epoch: int
    sequence_nonce: int
    payload_sha256: str
    lan_payload_bytes: int
    wan_egress_bytes: int = 0

    def required_scope(self) -> str:
        if self.workload_kind == "RtlSdrRxStreamOnly":
            return "RtlSdrRxStream"
        if self.workload_kind in ("WhisperLargeV3Turbo", "LfmCoderLan", "VisionVlmLan"):
            return "LanModelOffload"
        raise LanSyncError(
            "offload_payload_invalid",
            f"unknown offload workload_kind '{self.workload_kind}'",
        )


def _contains_forbidden_control_or_bidi(text: str) -> bool:
    for ch in text:
        cp = ord(ch)
        if cp < 0x20 or cp == 0x7F or ch.isspace() or cp in _INVISIBLE_BIDI_CODEPOINTS:
            return True
    return False


def _looks_like_obfuscated_numeric_ip(host: str) -> bool:
    lower = host.lower()
    if lower.isdigit():
        return True
    if lower.startswith("0x") and len(lower) > 2 and all(c in "0123456789abcdef" for c in lower[2:]):
        return True
    parts = lower.split(".")
    if 2 <= len(parts) <= 4:
        if all(
            bool(p)
            and (
                p.isdigit()
                or (p.startswith("0x") and len(p) > 2 and all(c in "0123456789abcdef" for c in p[2:]))
            )
            for p in parts
        ):
            return True
    return False


def normalize_sha256_hex(raw: str, reject_all_zero: bool) -> str:
    if not isinstance(raw, str):
        raise LanSyncError("invalid_digest_format", "expected 64-character hex string")
    norm = raw.strip().lower()
    if not _HEX64_RE.fullmatch(norm):
        raise LanSyncError(
            "invalid_digest_format",
            "expected exactly 64 hexadecimal characters (32-byte SHA-256)",
        )
    if reject_all_zero and norm == "0" * 64:
        raise LanSyncError("invalid_digest_format", "all-zero SHA-256 fingerprint pin is forbidden")
    return norm


def _deny_reason_for_ipv4(
    original_host: str, v4: ipaddress.IPv4Address, via_v6: bool
) -> Optional[LanSyncError]:
    suffix = " (via IPv4-embedded IPv6)" if via_v6 else ""

    if v4 in IMDS_IPV4_NETWORK:
        return LanSyncError(
            "cloud_metadata_imds_blocked",
            f"cloud metadata / IMDS address '{original_host}' blocked (169.254.0.0/16{suffix})",
        )
    for net, label in RFC5737_TEST_NETS:
        if v4 in net:
            return LanSyncError(
                "rfc5737_test_net_blocked",
                f"RFC 5737 TEST-NET address '{original_host}' blocked ({label}{suffix})",
            )
    if v4 in CGNAT_IPV4_NETWORK:
        return LanSyncError(
            "cgnat_blocked",
            f"CGNAT address '{original_host}' (100.64.0.0/10{suffix}) is blocked",
        )
    if v4 in MULTICAST_IPV4_NETWORK or v4 == BROADCAST_IPV4_ADDR:
        return LanSyncError(
            "multicast_or_broadcast_blocked",
            f"multicast or broadcast address '{original_host}' is blocked",
        )
    if v4 in UNSPECIFIED_IPV4_NETWORK:
        return LanSyncError(
            "unspecified_or_reserved_blocked",
            f"unspecified IPv4 address '{original_host}' (0.0.0.0/8{suffix}) is blocked",
        )
    if v4 in IETF_PROTOCOL_IPV4_NETWORK:
        return LanSyncError(
            "unspecified_or_reserved_blocked",
            f"IETF protocol assignment address '{original_host}' (192.0.0.0/24{suffix}) is blocked",
        )
    if v4 in BENCHMARK_IPV4_NETWORK:
        return LanSyncError(
            "unspecified_or_reserved_blocked",
            f"RFC 2544 benchmarking address '{original_host}' (198.18.0.0/15{suffix}) is blocked",
        )
    if v4 in CLASS_E_RESERVED_IPV4_NETWORK:
        return LanSyncError(
            "unspecified_or_reserved_blocked",
            f"Class E reserved address '{original_host}' (240.0.0.0/4{suffix}) is blocked",
        )
    if via_v6 and not (any(v4 in net for net in RFC1918_IPV4_NETWORKS) or v4 in LOOPBACK_IPV4_NETWORK):
        return LanSyncError(
            "public_wan_or_hostname_blocked",
            f"public WAN IPv4 embedded in IPv6 '{original_host}' is blocked fail-closed",
        )
    return None


def validate_private_lan_ip(host: str) -> ValidatedLanAddr:
    """Strictly validates a Private-LAN IP literal (explicit RFC-1918 IPv4 or loopback only).

    NEVER relies on Python's `ip.is_private`, which wrongly admits RFC 5737 TEST-NET ranges
    (and, in Python 3.9, 169.254.0.0/16 cloud IMDS).
    """
    if not isinstance(host, str) or not host.strip():
        raise LanSyncError("empty_host", "LAN peer host is empty")
    trimmed = host.strip()
    if _contains_forbidden_control_or_bidi(trimmed):
        raise LanSyncError(
            "malformed_endpoint",
            "host contains whitespace, control, invisible, or BiDi characters",
        )
    if any(ch in trimmed for ch in ("@", "\\", "/", "?", "#")):
        raise LanSyncError(
            "malformed_endpoint",
            "host contains forbidden URI delimiter or userinfo character",
        )

    was_bracketed = False
    if trimmed.startswith("["):
        if not trimmed.endswith("]"):
            raise LanSyncError("malformed_endpoint", "unclosed IPv6 bracket in host")
        unwrapped = trimmed[1:-1]
        if not unwrapped:
            raise LanSyncError("empty_host", "empty bracketed host")
        was_bracketed = True
    else:
        if "[" in trimmed or "]" in trimmed:
            raise LanSyncError("malformed_endpoint", "unexpected bracket in host literal")
        unwrapped = trimmed

    # Catch IPv6 link-local with zone ID (e.g., `fe80::1%en0`) before generic `%` rejection.
    if "%" in unwrapped:
        before_zone = unwrapped.split("%", 1)[0]
        try:
            v6_zone = ipaddress.IPv6Address(before_zone)
        except ValueError:
            v6_zone = None
        if v6_zone is not None and v6_zone in IPV6_LINK_LOCAL_NETWORK:
            raise LanSyncError(
                "ipv6_link_local_blocked",
                f"IPv6 link-local address '{trimmed}' (fe80::/10) is blocked",
            )
        raise LanSyncError(
            "malformed_endpoint",
            "percent-encoding or IPv6 zone identifier is forbidden",
        )

    # Try IPv6 first.
    v6_obj: Optional[ipaddress.IPv6Address] = None
    try:
        v6_obj = ipaddress.IPv6Address(unwrapped)
    except ValueError:
        v6_obj = None

    if v6_obj is not None:
        if v6_obj == LOOPBACK_IPV6_ADDR:
            return ValidatedLanAddr(
                canonical_host="::1",
                addr_class="loopback_ipv6",
                is_rfc1918=False,
                is_loopback=True,
            )
        if v6_obj == ipaddress.IPv6Address("::"):
            raise LanSyncError(
                "unspecified_or_reserved_blocked",
                f"unspecified IPv6 address '{trimmed}' (::) is blocked",
            )
        # 1. Unwrap IPv4-mapped IPv6 (`::ffff:a.b.c.d`) FIRST.
        if v6_obj.ipv4_mapped is not None:
            mapped_v4 = v6_obj.ipv4_mapped
            err = _deny_reason_for_ipv4(trimmed, mapped_v4, via_v6=True)
            if err is not None:
                raise err
            raise LanSyncError(
                "ipv4_mapped_ipv6_blocked",
                f"IPv4-mapped IPv6 literal '{trimmed}' (mapped {mapped_v4}) is blocked; use canonical IPv4",
            )
        # 2. Unwrap deprecated IPv4-compatible IPv6 (`::a.b.c.d`, first 96 bits zero).
        raw_bytes = v6_obj.packed
        if raw_bytes[:12] == b"\x00" * 12:
            compat_v4 = ipaddress.IPv4Address(raw_bytes[12:])
            err = _deny_reason_for_ipv4(trimmed, compat_v4, via_v6=True)
            if err is not None:
                raise err
            raise LanSyncError(
                "unspecified_or_reserved_blocked",
                f"deprecated IPv4-compatible IPv6 address '{trimmed}' is blocked",
            )
        # 3. AWS IPv6 IMDS (`fd00:ec2::254`).
        if v6_obj == AWS_IPV6_IMDS_ADDR:
            raise LanSyncError(
                "cloud_metadata_imds_blocked",
                f"AWS IPv6 IMDS address '{trimmed}' (fd00:ec2::254) is blocked",
            )
        # 4. IPv6 link-local (`fe80::/10`).
        if v6_obj in IPV6_LINK_LOCAL_NETWORK:
            raise LanSyncError(
                "ipv6_link_local_blocked",
                f"IPv6 link-local address '{trimmed}' (fe80::/10) is blocked",
            )
        # 5. IPv6 multicast (`ff00::/8`).
        if v6_obj in IPV6_MULTICAST_NETWORK:
            raise LanSyncError(
                "multicast_or_broadcast_blocked",
                f"IPv6 multicast address '{trimmed}' (ff00::/8) is blocked",
            )
        # 6. NAT64 (`64:ff9b::/96`), 6to4 (`2002::/16`), Teredo (`2001::/32`), doc (`2001:db8::/32`), ULA (`fc00::/7`).
        if v6_obj in IPV6_NAT64_NETWORK:
            embedded_v4 = ipaddress.IPv4Address(raw_bytes[12:])
            err = _deny_reason_for_ipv4(trimmed, embedded_v4, via_v6=True)
            if err is not None:
                raise err
            raise LanSyncError(
                "unspecified_or_reserved_blocked",
                f"NAT64 prefix address '{trimmed}' (64:ff9b::/96) is blocked",
            )
        if v6_obj in IPV6_6TO4_NETWORK:
            raise LanSyncError(
                "unspecified_or_reserved_blocked",
                f"6to4 tunneling address '{trimmed}' (2002::/16) is blocked",
            )
        if v6_obj in IPV6_TEREDO_NETWORK:
            raise LanSyncError(
                "unspecified_or_reserved_blocked",
                f"Teredo tunneling address '{trimmed}' (2001::/32) is blocked",
            )
        if v6_obj in IPV6_DOC_NETWORK:
            raise LanSyncError(
                "unspecified_or_reserved_blocked",
                f"RFC 3849 IPv6 documentation address '{trimmed}' (2001:db8::/32) is blocked",
            )
        if v6_obj in IPV6_ULA_NETWORK:
            raise LanSyncError(
                "unspecified_or_reserved_blocked",
                f"IPv6 ULA address '{trimmed}' (fc00::/7) is not in the strict RFC-1918 + ::1 allowlist",
            )
        raise LanSyncError(
            "public_wan_or_hostname_blocked",
            f"public WAN IPv6 address '{trimmed}' is blocked fail-closed",
        )

    if was_bracketed:
        raise LanSyncError(
            "malformed_endpoint",
            f"bracketed literal '{trimmed}' is only valid for IPv6 addresses",
        )

    # Strict canonical dotted-quad IPv4 check (blocks leading-zero octal before ipaddress parsing).
    if _CANONICAL_IPV4_RE.fullmatch(unwrapped):
        try:
            v4_obj = ipaddress.IPv4Address(unwrapped)
        except ValueError:
            raise LanSyncError(
                "malformed_endpoint",
                f"out-of-range IPv4 octet in '{trimmed}'",
            ) from None
        err = _deny_reason_for_ipv4(trimmed, v4_obj, via_v6=False)
        if err is not None:
            raise err
        if any(v4_obj in net for net in RFC1918_IPV4_NETWORKS):
            return ValidatedLanAddr(
                canonical_host=str(v4_obj),
                addr_class="rfc1918_ipv4",
                is_rfc1918=True,
                is_loopback=False,
            )
        if v4_obj in LOOPBACK_IPV4_NETWORK:
            return ValidatedLanAddr(
                canonical_host=str(v4_obj),
                addr_class="loopback_ipv4",
                is_rfc1918=False,
                is_loopback=True,
            )
        raise LanSyncError(
            "public_wan_or_hostname_blocked",
            f"public WAN IPv4 address '{trimmed}' is blocked fail-closed",
        )

    if _looks_like_obfuscated_numeric_ip(unwrapped):
        raise LanSyncError(
            "malformed_endpoint",
            f"non-canonical octal/hex/integer IP obfuscation '{trimmed}' is forbidden",
        )

    raise LanSyncError(
        "public_wan_or_hostname_blocked",
        f"public WAN IP or hostname '{trimmed}' is blocked fail-closed",
    )


def parse_lan_peer_endpoint(
    uri: str, device_label: str, pairing_opted_in: bool
) -> LanPeerEndpoint:
    """Parses and validates a Private-LAN mTLS peer URI fail-closed."""
    if not pairing_opted_in:
        raise LanSyncError(
            "lan_pairing_disabled",
            "private LAN pairing is disabled; explicit user opt-in is required",
        )
    if not isinstance(uri, str) or not uri.strip():
        raise LanSyncError("empty_host", "LAN peer URI is empty")
    raw = uri.strip()
    if _contains_forbidden_control_or_bidi(raw):
        raise LanSyncError(
            "malformed_endpoint",
            "endpoint contains whitespace, control, invisible, or BiDi characters",
        )

    scheme: Optional[str] = None
    rest = raw
    if "://" in raw:
        scheme_part, rest = raw.split("://", 1)
        scheme = scheme_part.lower()
        if not scheme:
            raise LanSyncError("malformed_endpoint", "empty transport scheme before '://'")

    authority = re.split(r"[/?#]", rest, maxsplit=1)[0]
    if not authority:
        raise LanSyncError("empty_host", "empty host authority")
    if "@" in authority or "\\" in authority or "%" in authority:
        raise LanSyncError(
            "malformed_endpoint",
            "userinfo '@', backslash, or percent-encoding is forbidden in LAN authority",
        )

    port: Optional[int] = None
    if authority.startswith("["):
        close_idx = authority.find("]")
        if close_idx == -1:
            raise LanSyncError("malformed_endpoint", "unclosed IPv6 bracket in URI authority")
        host_part = authority[: close_idx + 1]
        tail = authority[close_idx + 1 :]
        if tail:
            if not tail.startswith(":"):
                raise LanSyncError(
                    "malformed_endpoint", "unexpected trailing characters after bracketed IPv6"
                )
            port = _parse_strict_port(tail[1:])
    else:
        colon_count = authority.count(":")
        if colon_count == 0:
            host_part = authority
        elif colon_count == 1:
            host_part, port_str = authority.split(":", 1)
            port = _parse_strict_port(port_str)
        else:
            host_part = authority

    # Validate host FIRST so IMDS/SSRF over http:// always surfaces primary SSRF cause.
    validated_addr = validate_private_lan_ip(host_part)

    if scheme is None:
        normalized_scheme = "mtls"
    elif scheme in ("mtls", "https"):
        normalized_scheme = scheme
    else:
        raise LanSyncError(
            "insecure_transport_scheme",
            f"insecure or unsupported transport scheme '{scheme}'; mtls:// or https:// is required",
        )

    label = device_label.strip() if isinstance(device_label, str) else ""
    if not label:
        raise LanSyncError("malformed_endpoint", "device_label must not be empty")

    return LanPeerEndpoint(
        scheme=normalized_scheme,
        validated_addr=validated_addr,
        port=port if port is not None else DEFAULT_LAN_MTLS_PORT,
        device_label=label,
    )


def _parse_strict_port(port_str: str) -> int:
    if not _PORT_RE.fullmatch(port_str):
        raise LanSyncError("malformed_endpoint", f"invalid port '{port_str}'")
    val = int(port_str)
    if val < 1 or val > 65535:
        raise LanSyncError("malformed_endpoint", f"port {val} out of range 1..=65535")
    return val


def filter_burnable_records(
    candidates: Sequence[SyncDeltaChunk],
) -> Tuple[List[SyncDeltaChunk], List[Dict[str, Any]]]:
    """Partitions chunks into `(eligible, blocked_burnable_receipts)` with `0 B` burnable sync."""
    eligible: List[SyncDeltaChunk] = []
    blocked: List[Dict[str, Any]] = []
    for chunk in candidates:
        if chunk.privacy_tier == "L3_BURNABLE" or chunk.sync_blocked_burnable:
            blocked.append(
                {
                    "record_id": chunk.record_id,
                    "sync_blocked_burnable": True,
                    "synced_bytes": 0,
                }
            )
        else:
            eligible.append(chunk)
    return eligible, blocked


def compute_merkle_root(chunks: Sequence[SyncDeltaChunk]) -> str:
    """Computes the deterministic SHA-256 binary Merkle root matching Rust bit-for-bit."""
    if not chunks:
        return hashlib.sha256(MERKLE_EMPTY_DOMAIN.encode("utf-8")).hexdigest()

    level: List[str] = []
    for chunk in chunks:
        leaf_payload = (
            f"{MERKLE_LEAF_DOMAIN}{chunk.record_id}|{chunk.kind}|"
            f"{chunk.privacy_tier}|{chunk.hlc_timestamp_ms}|{chunk.ciphertext_sha256.lower()}"
        )
        level.append(hashlib.sha256(leaf_payload.encode("utf-8")).hexdigest())

    while len(level) > 1:
        next_level: List[str] = []
        idx = 0
        while idx < len(level):
            left = level[idx]
            right = level[idx + 1] if idx + 1 < len(level) else left
            node_payload = f"{MERKLE_NODE_DOMAIN}{left}:{right}"
            next_level.append(hashlib.sha256(node_payload.encode("utf-8")).hexdigest())
            idx += 2
        level = next_level

    return level[0]


def verify_sync_delta_envelope(
    envelope: SyncDeltaEnvelope,
    pin: LanPeerTrustPin,
    presented_cert_sha256: str,
    pq_hybrid_negotiated: bool,
    replay_guard: PeerReplayGuard,
) -> Dict[str, Any]:
    """Verifies a `SyncDeltaEnvelope` fail-closed before advancing `replay_guard`."""
    if envelope.wan_egress_bytes != 0:
        raise LanSyncError(
            "wan_egress_violation",
            f"wan_egress_bytes must be 0, got {envelope.wan_egress_bytes}",
        )
    if envelope.sync_blocked_burnable:
        raise LanSyncError(
            "burnable_record_sync_refused",
            f"envelope:{envelope.peer_id}:{envelope.sequence_nonce} flagged sync_blocked_burnable",
        )
    for chunk in envelope.chunks:
        if chunk.privacy_tier == "L3_BURNABLE" or chunk.sync_blocked_burnable:
            raise LanSyncError(
                "burnable_record_sync_refused",
                f"L3_BURNABLE record '{chunk.record_id}' refused from LAN sync",
            )
    if envelope.peer_id != pin.peer_id:
        raise LanSyncError(
            "invalid_trust_pin",
            f"envelope peer_id '{envelope.peer_id}' does not match pin '{pin.peer_id}'",
        )
    handshake = pin.verify_handshake(
        presented_cert_sha256=presented_cert_sha256,
        pq_hybrid_negotiated=pq_hybrid_negotiated,
        required_scope="VaultDeltaSync",
    )
    if envelope.session_epoch != pin.session_epoch:
        raise LanSyncError(
            "session_epoch_mismatch",
            f"session_epoch mismatch for peer '{envelope.peer_id}': "
            f"expected {pin.session_epoch}, received {envelope.session_epoch}",
        )
    computed_root = compute_merkle_root(envelope.chunks)
    expected_root = normalize_sha256_hex(envelope.merkle_root_sha256, reject_all_zero=False)
    if not hmac.compare_digest(expected_root.encode("ascii"), computed_root.encode("ascii")):
        raise LanSyncError(
            "merkle_root_mismatch",
            f"Merkle root mismatch: expected '{expected_root}', computed '{computed_root}'",
        )

    accepted_nonce = replay_guard.check_and_advance(
        envelope.peer_id, envelope.session_epoch, envelope.sequence_nonce
    )
    return {
        "peer_id": envelope.peer_id,
        "session_epoch": envelope.session_epoch,
        "accepted_nonce": accepted_nonce,
        "merkle_root_sha256": computed_root,
        "chunk_count": len(envelope.chunks),
        "lan_bytes_transferred": envelope.lan_bytes_transferred,
        "wan_egress_bytes": 0,
        "pq_hybrid_verified": handshake["pq_hybrid_verified"],
    }


def _validate_offload_workload(kind: str, params: Dict[str, Any]) -> Optional[str]:
    if kind == "WhisperLargeV3Turbo":
        dur = params.get("audio_duration_secs")
        if not isinstance(dur, int) or isinstance(dur, bool) or dur < 1 or dur > WHISPER_MAX_AUDIO_SECS:
            raise LanSyncError(
                "offload_payload_invalid",
                f"WhisperLargeV3Turbo audio_duration_secs must be in 1..={WHISPER_MAX_AUDIO_SECS}",
            )
        return UNTRUSTED_AUDIO_QUARANTINE_TAG

    if kind == "LfmCoderLan":
        model_id = params.get("model_id")
        ctx = params.get("max_context_tokens")
        out = params.get("max_output_tokens")
        if not isinstance(model_id, str) or not model_id.strip():
            raise LanSyncError("offload_payload_invalid", "LfmCoderLan model_id must not be empty")
        if (
            not isinstance(ctx, int)
            or isinstance(ctx, bool)
            or ctx < CODER_MIN_CONTEXT_TOKENS
            or ctx > CODER_MAX_CONTEXT_TOKENS
        ):
            raise LanSyncError(
                "offload_payload_invalid",
                f"LfmCoderLan max_context_tokens must be in {CODER_MIN_CONTEXT_TOKENS}..={CODER_MAX_CONTEXT_TOKENS}",
            )
        if not isinstance(out, int) or isinstance(out, bool) or out < 1 or out > CODER_MAX_OUTPUT_TOKENS:
            raise LanSyncError(
                "offload_payload_invalid",
                f"LfmCoderLan max_output_tokens must be in 1..={CODER_MAX_OUTPUT_TOKENS}",
            )
        return None

    if kind == "VisionVlmLan":
        model_id = params.get("model_id")
        tiles = params.get("image_tile_count")
        ack = params.get("non_diagnostic_disclaimer_ack", False)
        if not isinstance(model_id, str) or not model_id.strip():
            raise LanSyncError("offload_payload_invalid", "VisionVlmLan model_id must not be empty")
        if not isinstance(tiles, int) or isinstance(tiles, bool) or tiles < 1 or tiles > VLM_MAX_IMAGE_TILES:
            raise LanSyncError(
                "offload_payload_invalid",
                f"VisionVlmLan image_tile_count must be in 1..={VLM_MAX_IMAGE_TILES}",
            )
        if "medgemma" in model_id.lower() and ack is not True:
            raise LanSyncError(
                "offload_payload_invalid",
                "MedGemma LAN offload requires explicit HAI-DEF non_diagnostic_disclaimer_ack=True",
            )
        return None

    if kind == "RtlSdrRxStreamOnly":
        tx_allowed = params.get("tx_allowed", True)
        if tx_allowed is not False:
            raise LanSyncError(
                "rtl_sdr_tx_forbidden",
                "RTL-SDR transmit forbidden: tx_allowed must be False unconditionally (RF1)",
            )
        freq = params.get("center_freq_mhz")
        if (
            not isinstance(freq, int)
            or isinstance(freq, bool)
            or freq < RTL_SDR_MIN_FREQ_MHZ
            or freq > RTL_SDR_MAX_FREQ_MHZ
        ):
            raise LanSyncError(
                "rtl_sdr_frequency_out_of_bounds",
                f"RTL-SDR center_freq_mhz {freq!r} out of RX bounds ({RTL_SDR_MIN_FREQ_MHZ}..={RTL_SDR_MAX_FREQ_MHZ} MHz)",
            )
        sr = params.get("sample_rate_hz")
        if (
            not isinstance(sr, int)
            or isinstance(sr, bool)
            or sr < RTL_SDR_MIN_SAMPLE_RATE_HZ
            or sr > RTL_SDR_MAX_SAMPLE_RATE_HZ
        ):
            raise LanSyncError(
                "offload_payload_invalid",
                f"RTL-SDR sample_rate_hz must be in {RTL_SDR_MIN_SAMPLE_RATE_HZ}..={RTL_SDR_MAX_SAMPLE_RATE_HZ}",
            )
        return UNTRUSTED_SENSOR_QUARANTINE_TAG

    raise LanSyncError("offload_payload_invalid", f"unknown offload workload_kind '{kind}'")


def verify_lan_offload_request(
    request: LanOffloadRequest,
    pin: LanPeerTrustPin,
    presented_cert_sha256: str,
    pq_hybrid_negotiated: bool,
    replay_guard: PeerReplayGuard,
) -> Dict[str, Any]:
    """Validates and authorizes a `LanOffloadRequest` fail-closed before advancing `replay_guard`."""
    if not isinstance(request.request_id, str) or not request.request_id.strip():
        raise LanSyncError("offload_payload_invalid", "request_id must not be empty")
    if request.wan_egress_bytes != 0:
        raise LanSyncError(
            "wan_egress_violation",
            f"wan_egress_bytes must be 0, got {request.wan_egress_bytes}",
        )
    if request.source_privacy_tier not in VALID_PRIVACY_TIERS:
        raise LanSyncError(
            "offload_payload_invalid",
            f"unknown source_privacy_tier '{request.source_privacy_tier}'",
        )
    if request.source_privacy_tier == "L3_BURNABLE":
        raise LanSyncError(
            "burnable_record_sync_refused",
            f"L3_BURNABLE request '{request.request_id}' cannot be offloaded off-device",
        )

    # Re-validate endpoint IP + scheme fail-closed.
    validate_private_lan_ip(request.endpoint.validated_addr.canonical_host)
    if request.endpoint.scheme not in ("mtls", "https"):
        raise LanSyncError(
            "insecure_transport_scheme",
            f"insecure scheme '{request.endpoint.scheme}'",
        )
    if request.endpoint.port < 1 or request.endpoint.port > 65535:
        raise LanSyncError("malformed_endpoint", "endpoint port out of range 1..=65535")
    normalize_sha256_hex(request.payload_sha256, reject_all_zero=False)

    quarantine_tag = _validate_offload_workload(request.workload_kind, request.workload_params)

    if request.peer_id != pin.peer_id:
        raise LanSyncError(
            "invalid_trust_pin",
            f"request peer_id '{request.peer_id}' does not match pin '{pin.peer_id}'",
        )

    handshake = pin.verify_handshake(
        presented_cert_sha256=presented_cert_sha256,
        pq_hybrid_negotiated=pq_hybrid_negotiated,
        required_scope=request.required_scope(),
    )

    if request.session_epoch != pin.session_epoch:
        raise LanSyncError(
            "session_epoch_mismatch",
            f"session_epoch mismatch for peer '{request.peer_id}': "
            f"expected {pin.session_epoch}, received {request.session_epoch}",
        )

    accepted_nonce = replay_guard.check_and_advance(
        request.peer_id, request.session_epoch, request.sequence_nonce
    )
    return {
        "request_id": request.request_id,
        "peer_id": request.peer_id,
        "canonical_endpoint_uri": request.endpoint.canonical_uri(),
        "authorized_scope": handshake["authorized_scope"],
        "accepted_nonce": accepted_nonce,
        "tx_allowed": False,
        "wan_egress_bytes": 0,
        "lan_payload_bytes": request.lan_payload_bytes,
        "pq_hybrid_verified": handshake["pq_hybrid_verified"],
        "taint_quarantine_tag": quarantine_tag,
    }


def run_protocol_self_audit(repo_root: Optional[pathlib.Path] = None) -> Dict[str, Any]:
    """Executes canonical positive & negative protocol vectors plus optional repo artifact checks."""
    checks: List[Dict[str, Any]] = []

    def record(name: str, passed: bool, detail: str) -> None:
        checks.append({"check": name, "passed": passed, "detail": detail})

    # 1. RFC-1918 + explicit loopback allowlist
    allowed_ok = True
    for ip in ("10.0.0.1", "172.16.0.1", "172.31.255.254", "192.168.1.42", "127.0.0.1", "::1"):
        try:
            validate_private_lan_ip(ip)
        except LanSyncError:
            allowed_ok = False
    record("rfc1918_and_loopback_allowlist", allowed_ok, "6 canonical RFC-1918/loopback vectors")

    # 2. SSRF / IMDS / RFC 5737 / IPv4-mapped / link-local / CGNAT / WAN hard deny
    denied_vectors = (
        ("169.254.169.254", "cloud_metadata_imds_blocked"),
        ("::ffff:169.254.169.254", "cloud_metadata_imds_blocked"),
        ("fd00:ec2::254", "cloud_metadata_imds_blocked"),
        ("fe80::1", "ipv6_link_local_blocked"),
        ("fe80::1%en0", "ipv6_link_local_blocked"),
        ("192.0.2.1", "rfc5737_test_net_blocked"),
        ("198.51.100.42", "rfc5737_test_net_blocked"),
        ("203.0.113.99", "rfc5737_test_net_blocked"),
        ("100.64.0.1", "cgnat_blocked"),
        ("224.0.0.251", "multicast_or_broadcast_blocked"),
        ("8.8.8.8", "public_wan_or_hostname_blocked"),
        ("api.openai.com", "public_wan_or_hostname_blocked"),
    )
    denied_ok = True
    for host, expected_code in denied_vectors:
        try:
            validate_private_lan_ip(host)
            denied_ok = False
        except LanSyncError as exc:
            if exc.code != expected_code:
                denied_ok = False
    record("ssrf_imds_testnet_wan_hard_deny", denied_ok, f"{len(denied_vectors)} negative vectors")

    # 3. Cert pin mismatch, L3_BURNABLE refusal, replay rejection, RTL-SDR tx_allowed=False
    pin_a = "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90"
    pin_b = "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff"
    h1 = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
    trust_pin = LanPeerTrustPin.create(
        "mac-studio-home",
        "Mac Studio",
        pin_a,
        True,
        ("VaultDeltaSync", "LanModelOffload", "RtlSdrRxStream"),
        1734000000,
        1,
    )
    guard = PeerReplayGuard()

    pin_rejected = False
    try:
        trust_pin.verify_handshake(pin_b, True, "VaultDeltaSync")
    except LanSyncError as exc:
        pin_rejected = exc.code == "cert_pin_mismatch"
    record("cert_pin_mismatch_rejected", pin_rejected, "constant-time SHA-256 mismatch blocked")

    burnable_rejected = False
    try:
        burn_chunk = SyncDeltaChunk.create("burn/1", "personal_note", "L3_BURNABLE", 1000, h1, 128)
        SyncDeltaEnvelope.build("mac-studio-home", 1, 1, [burn_chunk])
    except LanSyncError as exc:
        burnable_rejected = exc.code == "burnable_record_sync_refused"
    record("l3_burnable_sync_refused", burnable_rejected, "sync_blocked_burnable=true enforced")

    normal_chunk = SyncDeltaChunk.create(
        "workspace/CANONICAL.md", "canonical_markdown", "L1_PERSONAL_ENCRYPTED", 1000, h1, 512
    )
    env = SyncDeltaEnvelope.build("mac-studio-home", 1, 1, [normal_chunk])
    receipt = verify_sync_delta_envelope(env, trust_pin, pin_a, True, guard)
    replay_rejected = False
    try:
        verify_sync_delta_envelope(env, trust_pin, pin_a, True, guard)
    except LanSyncError as exc:
        replay_rejected = exc.code == "replay_nonce_rejected"
    record(
        "sync_and_replay_nonce_guard",
        receipt["wan_egress_bytes"] == 0 and replay_rejected,
        f"accepted_nonce={receipt['accepted_nonce']}, duplicate rejected",
    )

    ep = parse_lan_peer_endpoint("mtls://192.168.1.42:8443", "Mac Studio", pairing_opted_in=True)
    tx_rejected = False
    try:
        verify_lan_offload_request(
            LanOffloadRequest(
                request_id="sdr-tx",
                peer_id="mac-studio-home",
                endpoint=ep,
                workload_kind="RtlSdrRxStreamOnly",
                workload_params={"center_freq_mhz": 433, "sample_rate_hz": 1024000, "tx_allowed": True},
                source_privacy_tier="L1_PERSONAL_ENCRYPTED",
                session_epoch=1,
                sequence_nonce=2,
                payload_sha256=h1,
                lan_payload_bytes=256,
                wan_egress_bytes=0,
            ),
            trust_pin,
            pin_a,
            True,
            guard,
        )
    except LanSyncError as exc:
        tx_rejected = exc.code == "rtl_sdr_tx_forbidden"
    record("rtl_sdr_tx_forbidden", tx_rejected, "tx_allowed=True unconditionally blocked")

    # 4. Optional repository artifact parity checks
    if repo_root is not None:
        doc_path = repo_root / "docs/mobile/PRIVATE_LAN_MTLS_SYNC_AND_OFFLOAD.md"
        rs_path = repo_root / "crates/selfware-mobile/src/lan_mtls_sync.rs"
        doc_ok = doc_path.is_file()
        if doc_ok:
            doc_text = doc_path.read_text(encoding="utf-8")
            for required_token in (
                "169.254.0.0/16",
                "::ffff:169.254.169.254",
                "203.0.113.0/24",
                "fe80::/10",
                "100.64.0.0/10",
                "ML-KEM-768",
                "L3_BURNABLE",
                "tx_allowed",
            ):
                if required_token not in doc_text:
                    doc_ok = False
        record("docs_artifact_parity", doc_ok, str(doc_path))

        rs_ok = rs_path.is_file()
        if rs_ok:
            rs_text = rs_path.read_text(encoding="utf-8")
            for required_symbol in (
                "pub struct LanPeerEndpoint",
                "pub fn validate_private_lan_ip",
                "pub struct LanPeerTrustPin",
                "pub struct SyncDeltaEnvelope",
                "pub struct LanOffloadRequest",
                "WhisperLargeV3Turbo",
                "LfmCoderLan",
                "VisionVlmLan",
                "RtlSdrRxStreamOnly",
                "L3Burnable",
            ):
                if required_symbol not in rs_text:
                    rs_ok = False
        record("rust_module_symbol_parity", rs_ok, str(rs_path))

    all_passed = all(c["passed"] for c in checks)
    return {
        "protocol": "selfware-private-lan-mtls-sync-v1",
        "wan_egress_bytes": 0,
        "all_passed": all_passed,
        "checks_passed": sum(1 for c in checks if c["passed"]),
        "checks_total": len(checks),
        "checks": checks,
    }


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Verify Selfware Zero-Cloud Private-LAN mTLS Sync & Offload Protocol."
    )
    parser.add_argument(
        "--self-test",
        action="store_true",
        help="Run built-in protocol vectors and repository artifact parity checks.",
    )
    parser.add_argument(
        "--check-ip",
        type=str,
        default=None,
        help="Validate a single host IP literal against the strict RFC-1918 + loopback airlock.",
    )
    parser.add_argument(
        "--repo-root",
        type=pathlib.Path,
        default=pathlib.Path(__file__).resolve().parent.parent,
        help="Repository root for doc/Rust symbol parity checks during --self-test.",
    )
    parser.add_argument(
        "--json",
        action="store_true",
        help="Emit structured JSON output.",
    )
    args = parser.parse_args(argv)

    if args.check_ip is not None:
        try:
            valid = validate_private_lan_ip(args.check_ip)
            out = {
                "allowed": True,
                "canonical_host": valid.canonical_host,
                "addr_class": valid.addr_class,
                "is_rfc1918": valid.is_rfc1918,
                "is_loopback": valid.is_loopback,
            }
            if args.json:
                print(json.dumps(out, indent=2))
            else:
                print(f"ALLOWED: {valid.canonical_host} ({valid.addr_class})")
            return 0
        except LanSyncError as exc:
            out = {"allowed": False, "code": exc.code, "message": exc.message}
            if args.json:
                print(json.dumps(out, indent=2))
            else:
                print(f"DENIED [{exc.code}]: {exc.message}", file=sys.stderr)
            return 1

    report = run_protocol_self_audit(repo_root=args.repo_root)
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        status = "PASS" if report["all_passed"] else "FAIL"
        print(
            f"[{status}] Private-LAN mTLS Sync Protocol Audit: "
            f"{report['checks_passed']}/{report['checks_total']} checks passed (0 B WAN egress)"
        )
        for item in report["checks"]:
            mark = "OK" if item["passed"] else "FAIL"
            print(f"  - [{mark}] {item['check']}: {item['detail']}")
    return 0 if report["all_passed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
